//! Compatibility guard for independently running pre-0.4 clients.
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

pub fn same_name_running() -> bool {
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return true;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                if process_name_matches(&entry.szExeFile) {
                    found = true;
                    break;
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

fn process_name_matches(name: &[u16]) -> bool {
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..len]).eq_ignore_ascii_case("drcom4scut.exe")
}

#[cfg(test)]
#[test]
fn legacy_name_matches_only_the_old_core() {
    assert!(process_name_matches(
        &"DRCOM4SCUT.EXE\0".encode_utf16().collect::<Vec<_>>()
    ));
    assert!(!process_name_matches(
        &"drcom4scutGUI.exe\0".encode_utf16().collect::<Vec<_>>()
    ));
}
