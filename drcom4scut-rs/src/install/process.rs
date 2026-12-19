//! 安装时通过当前会话的单实例协议请求下线。文件占用检查只匹配已验证的安装路径。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

use crate::install::identity::normalize_for_compare;
use crate::platform;

pub fn pids_with_image(expected: &Path) -> Vec<u32> {
    let want = normalize_for_compare(expected);
    let mut out = Vec::new();
    unsafe {
        let snap = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            Ok(h) => h,
            Err(_) => return out,
        };
        let mut entry = PROCESSENTRY32W::default();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                if let Some(path) = image_path(entry.th32ProcessID) {
                    if normalize_for_compare(&path) == want {
                        out.push(entry.th32ProcessID);
                    }
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

fn image_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..size as usize],
        )))
    }
}

pub fn wait_pids_exit(pids: &[u32], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let alive: Vec<u32> = pids.iter().copied().filter(|pid| pid_alive(*pid)).collect();
        if alive.is_empty() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn pid_alive(pid: u32) -> bool {
    unsafe {
        let handle = match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(h) => h,
            Err(_) => return false,
        };
        let wait = WaitForSingleObject(handle, 0);
        let _ = CloseHandle(handle);
        wait != WAIT_OBJECT_0
    }
}

/// 请求本产品 GUI 退出（具名事件，由 GUI 转为完整退出流程）。
pub fn request_gui_exit() {
    let _ = platform::signal_exit();
}

/// 仅当映像路径仍等于 expected 时才终止，避免误杀同名进程。
pub fn terminate_if_image(pid: u32, expected: &Path) -> bool {
    let Some(path) = image_path(pid) else {
        return false;
    };
    if normalize_for_compare(&path) != normalize_for_compare(expected) {
        return false;
    }
    unsafe {
        let handle = match OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        ) {
            Ok(h) => h,
            Err(_) => return false,
        };
        let ok = TerminateProcess(handle, 0).is_ok();
        let _ = CloseHandle(handle);
        ok
    }
}

/// Portable and versioned GUIs share the local singleton even when no installed
/// image exists. Wait for the owner to finish its own shutdown and keep the slot
/// until the installer has committed the files and registered the installation.
pub(super) fn reserve_client(
    instance: &str,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<platform::Guard, String> {
    let mut requested = false;
    loop {
        if cancelled() {
            return Err("安装已取消。".into());
        }
        match platform::acquire(instance) {
            Ok(guard) => return Ok(guard),
            Err(platform::AlreadyRunning::InstanceRunning) => {}
            Err(platform::AlreadyRunning::Win32(e)) => {
                return Err(format!("无法确认客户端运行状态，请退出客户端后重试。{e}"));
            }
        }
        // An older GUI can own the mutex before it publishes the exit event.
        // Retry opening the event, but signal it only once.
        if !requested {
            requested = platform::Guard::wake_other(&platform::exit_event_name(instance));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("客户端仍在运行，请从托盘退出客户端后重试安装。".into());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(50)));
    }
}

pub fn stop_owned(install_dir: &Path, timeout: Duration) -> Result<(), String> {
    wait_owned(install_dir, Instant::now() + timeout, true)
}

pub(super) fn wait_owned(
    install_dir: &Path,
    deadline: Instant,
    request_exit: bool,
) -> Result<(), String> {
    let marker = install_dir.join("install-state.json");
    if !marker.exists() {
        return super::validate::reject_foreign_occupied(install_dir).map_err(|e| e.message());
    }
    super::validate::reject_reparse_in_chain(&marker).map_err(|e| e.message())?;
    let state = super::identity::load_state(&marker)?;
    if !super::identity::state_matches_dir(&state, install_dir) {
        return Err("安装身份与目录不一致".into());
    }
    let gui = install_dir.join(super::GUI_EXE_NAME);
    super::validate::reject_reparse_in_chain(&gui).map_err(|e| e.message())?;
    let gui_pids = pids_with_image(&gui);
    if request_exit && !gui_pids.is_empty() {
        request_gui_exit();
    }
    if !wait_pids_exit(&gui_pids, deadline.saturating_duration_since(Instant::now())) {
        return Err("客户端仍在等待认证资源释放，请稍后重试。".into());
    }
    if let Some(core) = state.verified_legacy_core(install_dir) {
        let pids = pids_with_image(&core);
        if !wait_pids_exit(&pids, deadline.saturating_duration_since(Instant::now())) {
            return Err("旧版认证核心尚未退出，请关闭后重试。".into());
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_process_image_roundtrip() {
        let me = std::env::current_exe().unwrap();
        let pids = pids_with_image(&me);
        assert!(
            pids.contains(&std::process::id()),
            "应能按映像路径找到自身，pids={pids:?}"
        );
    }

    #[test]
    fn terminate_if_image_rejects_mismatch() {
        let ok = terminate_if_image(std::process::id(), Path::new(r"C:\not\this.exe"));
        assert!(!ok);
    }
}
