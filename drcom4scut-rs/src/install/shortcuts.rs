//! 桌面与开始菜单快捷方式（IShellLink）。

use std::path::{Path, PathBuf};

use windows::core::{Interface, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

use super::{APP_DISPLAY_NAME, GUI_EXE_NAME};

pub fn shortcut_name() -> String {
    format!("{APP_DISPLAY_NAME}.lnk")
}

pub fn uninstall_shortcut_name() -> String {
    format!("卸载 {APP_DISPLAY_NAME}.lnk")
}

pub fn create_shortcut(
    link_path: &Path,
    target: &Path,
    workdir: &Path,
    args: &str,
) -> Result<(), String> {
    super::validate::reject_reparse_in_chain(link_path).map_err(|e| e.message())?;
    if link_path.exists() && !matches_target(link_path, target)? {
        return Err(format!("快捷方式名称已被占用：{}", link_path.display()));
    }
    let bytes = planned_bytes(target, workdir, args)?;
    if let Some(parent) = link_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    restore_bytes(link_path, target, &bytes)?;
    unsafe {
        let out_w = os_wide(link_path);
        use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_CREATE, SHCNF_PATHW};
        SHChangeNotify(SHCNE_CREATE, SHCNF_PATHW, Some(out_w.as_ptr().cast()), None);
    }
    Ok(())
}

// Serialize once, without touching a user's desktop or Start menu. The same
// bytes are the planned effect, the actual write and the recovery witness.
pub(super) fn planned_bytes(target: &Path, workdir: &Path, args: &str) -> Result<Vec<u8>, String> {
    use windows::Win32::System::Com::IPersistStream;
    use windows::Win32::UI::Shell::{IStream_Read, IStream_Reset, IStream_Size, SHCreateMemStream};
    unsafe {
        // S_OK / S_FALSE both increment the COM refcount; RPC_E_CHANGED_MODE does not.
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        struct Com(bool);
        impl Drop for Com {
            fn drop(&mut self) {
                if self.0 {
                    unsafe {
                        CoUninitialize();
                    }
                }
            }
        }
        let _com = Com(initialized);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("创建快捷方式对象失败：{e}"))?;
        let target_w: Vec<u16> = os_wide(target);
        let dir_w: Vec<u16> = os_wide(workdir);
        link.SetPath(PCWSTR(target_w.as_ptr()))
            .map_err(|e| format!("SetPath：{e}"))?;
        link.SetWorkingDirectory(PCWSTR(dir_w.as_ptr()))
            .map_err(|e| format!("SetWorkingDirectory：{e}"))?;
        let _ = link.SetIconLocation(PCWSTR(target_w.as_ptr()), 0);
        if !args.is_empty() {
            let args_w: Vec<u16> = args.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = link.SetArguments(PCWSTR(args_w.as_ptr()));
        }
        let desc: Vec<u16> = APP_DISPLAY_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let _ = link.SetDescription(PCWSTR(desc.as_ptr()));
        let persist: IPersistStream = link.cast().map_err(|e| e.to_string())?;
        let stream = SHCreateMemStream(None).ok_or("无法创建快捷方式内存流")?;
        persist.Save(&stream, true).map_err(|e| e.to_string())?;
        let size = IStream_Size(&stream).map_err(|e| e.to_string())?;
        if !(1..=1024 * 1024).contains(&size) {
            return Err("快捷方式内容过长或为空".into());
        }
        let mut bytes = vec![0; size as usize];
        IStream_Reset(&stream).map_err(|e| e.to_string())?;
        IStream_Read(&stream, bytes.as_mut_ptr().cast(), size as u32).map_err(|e| e.to_string())?;
        Ok(bytes)
    }
}

fn replace_link(from: &Path, to: &Path, expected: &Path) -> Result<(), String> {
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    super::validate::reject_reparse_in_chain(from).map_err(|e| e.message())?;
    super::validate::reject_reparse_in_chain(to).map_err(|e| e.message())?;
    let flags = if to.exists() {
        if !matches_target(to, expected)? {
            return Err(format!("快捷方式目标已变化：{}", to.display()));
        }
        MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
    } else {
        MOVEFILE_WRITE_THROUGH
    };
    unsafe {
        MoveFileExW(
            PCWSTR(super::validate::win32_path(from).as_ptr()),
            PCWSTR(super::validate::win32_path(to).as_ptr()),
            flags,
        )
        .map_err(|e| e.to_string())
    }
}

pub(super) fn read_link_target_from_bytes(bytes: &[u8]) -> Result<PathBuf, String> {
    use windows::Win32::System::Com::IPersistStream;
    use windows::Win32::UI::Shell::SHCreateMemStream;
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        struct Com(bool);
        impl Drop for Com {
            fn drop(&mut self) {
                if self.0 {
                    unsafe {
                        CoUninitialize();
                    }
                }
            }
        }
        let _com = Com(initialized);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
        let persist: IPersistStream = link.cast().map_err(|e| e.to_string())?;
        let stream = SHCreateMemStream(Some(bytes)).ok_or("无法创建快捷方式内存流")?;
        persist
            .Load(&stream)
            .map_err(|e| format!("无法解析快捷方式流：{e}"))?;
        let mut target = [0u16; 32768];
        link.GetPath(
            &mut target,
            std::ptr::null_mut(),
            windows::Win32::UI::Shell::SLGP_RAWPATH.0 as u32,
        )
        .map_err(|e| e.to_string())?;
        let end = target.iter().position(|&c| c == 0).unwrap_or(target.len());
        Ok(PathBuf::from(String::from_utf16_lossy(&target[..end])))
    }
}

fn long_path_existing(path: &Path) -> Option<PathBuf> {
    use windows::Win32::Storage::FileSystem::GetLongPathNameW;
    let wide = os_wide(path);
    let len = unsafe { GetLongPathNameW(PCWSTR(wide.as_ptr()), None) };
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    let written = unsafe { GetLongPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buf)) };
    if written == 0 || written as usize >= buf.len() {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(
        &buf[..written as usize],
    )))
}

/// Expand Windows 8.3 short components (e.g. `RUNNER~1` -> `runneradmin`) on
/// the longest existing ancestor without resolving reparse points.
fn canonical_long_path(path: &Path) -> PathBuf {
    if let Some(long) = long_path_existing(path) {
        return long;
    }
    let mut tail = Vec::new();
    let mut cur = path;
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
        if let Some(mut long) = long_path_existing(cur) {
            for part in tail.into_iter().rev() {
                long.push(part);
            }
            return long;
        }
    }
    path.to_path_buf()
}

fn target_paths_match(actual: &Path, expected: &Path) -> bool {
    let actual = canonical_long_path(actual);
    let expected = canonical_long_path(expected);
    super::identity::normalize_for_compare(&actual)
        == super::identity::normalize_for_compare(&expected)
}

pub(super) fn matches_target_bytes(bytes: &[u8], expected: &Path) -> Result<bool, String> {
    let target = read_link_target_from_bytes(bytes)?;
    Ok(target_paths_match(&target, expected))
}

/// Write bytes atomically only when the current file matches expected_old
/// (and expected_old_id when supplied), or does not exist when expected_old is
/// None. Holds a read-only share lock while checking identity/bytes/target;
/// verifies exact ObjectId and bytes again after move.
pub(super) fn replace_link_if_identity(
    path: &Path,
    expected_target: &Path,
    expected_old: Option<&[u8]>,
    expected_old_id: Option<&super::transaction::ObjectId>,
    new_bytes: &[u8],
) -> Result<super::transaction::ObjectId, String> {
    use std::io::{Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    super::validate::reject_reparse_in_chain(path).map_err(|e| e.message())?;
    let temporary = path.with_file_name(format!(
        ".tidelink-{}.lnk",
        super::identity::new_install_id()
    ));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    let new_id = super::transaction::object_id(&file)?;
    let result = file
        .write_all(new_bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string());
    drop(file);
    let result = result.and_then(|_| {
        if !matches_target_bytes(new_bytes, expected_target)? {
            return Err("备份快捷方式目标不匹配".into());
        }
        let flags = if let Some(old) = expected_old {
            let mut pin = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .custom_flags(0x00200000)
                .open(path)
                .map_err(|e| format!("无法锁定待替换快捷方式：{e}"))?;
            let meta = pin.metadata().map_err(|e| e.to_string())?;
            if !meta.is_file() {
                return Err("快捷方式路径类型冲突".into());
            }
            let actual_id = super::transaction::object_id(&pin)?;
            if expected_old_id.is_some_and(|exp| exp != &actual_id) {
                return Err("快捷方式对象身份已变化（同字节不同对象），拒绝替换".into());
            }
            let mut actual = Vec::new();
            pin.read_to_end(&mut actual).map_err(|e| e.to_string())?;
            if actual != old || !matches_target_bytes(&actual, expected_target)? {
                return Err("快捷方式原值或目标已变化，已停止替换".into());
            }
            drop(pin);
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
        } else {
            MOVEFILE_WRITE_THROUGH
        };
        unsafe {
            MoveFileExW(
                PCWSTR(super::validate::win32_path(&temporary).as_ptr()),
                PCWSTR(super::validate::win32_path(path).as_ptr()),
                flags,
            )
            .map_err(|e| format!("替换快捷方式失败：{e}"))?;
        }
        let mut after_file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .custom_flags(0x00200000)
            .open(path)
            .map_err(|e| format!("快捷方式写入后核验失败：{e}"))?;
        if !after_file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("快捷方式替换后路径类型冲突".into());
        }
        let after_id = super::transaction::object_id(&after_file)?;
        if after_id != new_id {
            return Err("快捷方式替换后对象身份发生变化".into());
        }
        let mut after = Vec::new();
        after_file
            .read_to_end(&mut after)
            .map_err(|e| format!("快捷方式写入后核验失败：{e}"))?;
        if after != new_bytes || !matches_target_bytes(&after, expected_target)? {
            return Err("快捷方式替换后内容或目标发生变化".into());
        }
        Ok(new_id)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[allow(dead_code)]
pub(super) fn replace_link_if_bytes(
    path: &Path,
    expected_target: &Path,
    expected_old: Option<&[u8]>,
    new_bytes: &[u8],
) -> Result<(), String> {
    replace_link_if_identity(path, expected_target, expected_old, None, new_bytes).map(|_| ())
}

/// Remove a shortcut through the exact handle whose ObjectId (when supplied),
/// raw bytes and stored target were verified (share_mode=0 + FileDispositionInfo,
/// zero TOCTOU gap).
pub(super) fn remove_if_identity(
    path: &Path,
    expected_target: &Path,
    expected_old: &[u8],
    expected_id: Option<&super::transaction::ObjectId>,
) -> Result<(), String> {
    use std::io::Read;
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };
    super::validate::reject_reparse_in_chain(path).map_err(|e| e.message())?;
    let mut file = std::fs::OpenOptions::new()
        .access_mode(0x80000000 | 0x10000) // GENERIC_READ | DELETE
        .share_mode(0)
        .custom_flags(0x00200000) // FILE_FLAG_OPEN_REPARSE_POINT
        .open(path)
        .map_err(|e| format!("无法独占核验并删除快捷方式：{e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("快捷方式路径类型冲突".into());
    }
    let actual_id = super::transaction::object_id(&file)?;
    if expected_id.is_some_and(|exp| exp != &actual_id) {
        return Err("快捷方式对象身份已变化（同字节不同对象），拒绝删除".into());
    }
    let mut actual = Vec::new();
    file.read_to_end(&mut actual).map_err(|e| e.to_string())?;
    if actual != expected_old || !matches_target_bytes(&actual, expected_target)? {
        return Err("快捷方式内容或目标已变化，拒绝删除".into());
    }
    let info = FILE_DISPOSITION_INFO {
        DeleteFile: true.into(),
    };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&info) as u32,
        )
        .map_err(|e| format!("删除快捷方式失败：{e}"))
    }
}

#[allow(dead_code)]
pub(super) fn remove_if_bytes(
    path: &Path,
    expected_target: &Path,
    expected_old: &[u8],
) -> Result<(), String> {
    remove_if_identity(path, expected_target, expected_old, None)
}

pub fn restore_bytes(path: &Path, expected: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let temporary = path.with_file_name(format!(
        ".tidelink-{}.lnk",
        super::identity::new_install_id()
    ));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    let result = file
        .write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string());
    drop(file);
    let result = result.and_then(|_| {
        if !matches_target(&temporary, expected)? {
            return Err("备份快捷方式目标不匹配".into());
        }
        replace_link(&temporary, path, expected)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

pub fn notify_shell() {
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

fn os_wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn desktop_link_path(desktop: &Path) -> PathBuf {
    desktop.join(shortcut_name())
}

pub fn start_menu_dir(programs: &Path) -> PathBuf {
    programs.join("drcom4scutGUI")
}

pub fn start_menu_gui_link(programs: &Path) -> PathBuf {
    start_menu_dir(programs).join(shortcut_name())
}

pub fn start_menu_uninstall_link(programs: &Path) -> PathBuf {
    start_menu_dir(programs).join(uninstall_shortcut_name())
}

/// Direct Start Menu item, so Windows 11 “All apps” lists it without opening a folder.
pub fn programs_gui_link(programs: &Path) -> PathBuf {
    programs.join(shortcut_name())
}

pub fn programs_uninstall_link(programs: &Path) -> PathBuf {
    programs.join(uninstall_shortcut_name())
}

pub fn gui_target(install_dir: &Path) -> PathBuf {
    install_dir.join(GUI_EXE_NAME)
}

pub fn quoted_target(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

pub fn remove_if_exists(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// Read the stored target without resolving, searching for, or launching it.
pub fn remove_if_target(path: &Path, expected: &Path) -> Result<(), String> {
    if matches_target(path, expected)? {
        std::fs::remove_file(path).map_err(|e| format!("删除快捷方式失败：{e}"))?;
    }
    Ok(())
}

pub fn matches_target(path: &Path, expected: &Path) -> Result<bool, String> {
    super::validate::reject_reparse_in_chain(path).map_err(|e| e.message())?;
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.to_string()),
        Ok(_) => {}
    }
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| -> Result<bool, String> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| e.to_string())?;
            let persist: IPersistFile = link.cast().map_err(|e| e.to_string())?;
            persist
                .Load(
                    PCWSTR(os_wide(path).as_ptr()),
                    windows::Win32::System::Com::STGM_READ,
                )
                .map_err(|e| format!("无法核验快捷方式 {}：{e}", path.display()))?;
            let mut target = [0u16; 32768];
            link.GetPath(
                &mut target,
                std::ptr::null_mut(),
                windows::Win32::UI::Shell::SLGP_RAWPATH.0 as u32,
            )
            .map_err(|e| e.to_string())?;
            let end = target.iter().position(|&c| c == 0).unwrap_or(target.len());
            let target = PathBuf::from(String::from_utf16_lossy(&target[..end]));
            Ok(target_paths_match(&target, expected))
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_quoting() {
        assert!(shortcut_name().ends_with(".lnk"));
        assert!(quoted_target(Path::new(
            r"C:\Program Files\drcom4scutGUI\drcom4scutGUI.exe"
        ))
        .starts_with('\"'));
        let programs = Path::new(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs");
        assert_eq!(
            start_menu_gui_link(programs).parent().unwrap(),
            start_menu_dir(programs)
        );
        assert_eq!(programs_gui_link(programs).parent().unwrap(), programs);
        assert_eq!(
            programs_uninstall_link(programs).file_name().unwrap(),
            std::ffi::OsStr::new("卸载 TideLink.lnk")
        );
    }

    #[test]
    fn create_and_remove_shortcut_in_temp() {
        let dir = std::env::temp_dir().join(format!(
            "drcom-lnk-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("drcom4scutGUI.exe");
        std::fs::write(&target, b"mz").unwrap();
        let link = dir.join("校园网认证客户端.lnk");
        create_shortcut(&link, &target, &dir, "").expect("应能创建快捷方式");
        assert!(link.is_file());
        remove_if_target(&link, &dir.join("other.exe")).unwrap();
        assert!(
            link.exists(),
            "another install must not remove this shortcut"
        );
        std::fs::remove_file(&target).unwrap();
        remove_if_target(&link, &target).unwrap();
        assert!(
            !link.exists(),
            "stored target must work even after payload deletion"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn short_and_long_paths_match_for_existing_and_deleted_targets() {
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;
        let dir = std::env::temp_dir().join(format!(
            "drcom-long-shortcut-dir-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let target_long = dir.join("drcom4scutGUI.exe");
        std::fs::write(&target_long, b"mz").unwrap();
        let wide_dir = os_wide(&dir);
        let len = unsafe { GetShortPathNameW(PCWSTR(wide_dir.as_ptr()), None) };
        let short_dir = if len > 0 {
            let mut buf = vec![0u16; len as usize];
            let written = unsafe { GetShortPathNameW(PCWSTR(wide_dir.as_ptr()), Some(&mut buf)) };
            if written > 0 && (written as usize) < buf.len() {
                PathBuf::from(String::from_utf16_lossy(&buf[..written as usize]))
            } else {
                dir.clone()
            }
        } else {
            dir.clone()
        };
        let target_short = short_dir.join("drcom4scutGUI.exe");
        let link = short_dir.join("TideLink.lnk");
        create_shortcut(&link, &target_short, &short_dir, "").unwrap();
        assert!(matches_target(&link, &target_short).unwrap());
        assert!(matches_target(&link, &target_long).unwrap());
        std::fs::remove_file(&target_long).unwrap();
        assert!(matches_target(&link, &target_short).unwrap());
        assert!(matches_target(&link, &target_long).unwrap());
        remove_if_target(&link, &target_short).unwrap();
        assert!(!link.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
