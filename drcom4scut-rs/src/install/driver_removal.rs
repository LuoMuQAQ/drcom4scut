//! Opt-in handoff to a registered, signed capture driver's own uninstall wizard.
//! Never delete shared services, DLLs or driver packages ourselves.

use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CaptureDriver {
    Npcap,
    WinPcap,
}

impl CaptureDriver {
    pub fn name(self) -> &'static str {
        match self {
            Self::Npcap => "Npcap",
            Self::WinPcap => "WinPcap",
        }
    }

    pub fn detected() -> Option<Self> {
        [Self::Npcap, Self::WinPcap]
            .into_iter()
            .find(|d| d.registered_path().is_some())
    }

    fn registered_path(self) -> Option<PathBuf> {
        use super::knownfolder::{program_files, program_files_x86};
        let roots = [program_files(), program_files_x86()];
        for suffix in ["Inst", ""] {
            let key = format!(
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{}{suffix}",
                self.name()
            );
            let key = key.encode_utf16().chain([0]).collect::<Vec<_>>();
            for view in [RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY] {
                let mut buf = [0u16; 2048];
                let mut bytes = std::mem::size_of_val(&buf) as u32;
                let result = unsafe {
                    RegGetValueW(
                        HKEY_LOCAL_MACHINE,
                        PCWSTR(key.as_ptr()),
                        w!("UninstallString"),
                        RRF_RT_REG_SZ | view,
                        None,
                        Some(buf.as_mut_ptr().cast()),
                        Some(&mut bytes),
                    )
                };
                if result != ERROR_SUCCESS {
                    continue;
                }
                let Some(raw) = buf
                    .get(..bytes as usize / 2)
                    .and_then(|v| v.strip_suffix(&[0]))
                else {
                    continue;
                };
                let Ok(value) = String::from_utf16(raw) else {
                    continue;
                };
                for root in roots.iter().flatten() {
                    let path = root.join(self.name()).join("uninstall.exe");
                    if matches_registration(&value, &path)
                        && super::validate::reject_reparse_in_chain(&path).is_ok()
                        && path.is_file()
                    {
                        return Some(path);
                    }
                }
            }
        }
        None
    }

    fn accepts_signer(self, name: &str) -> bool {
        let publishers: &[&str] = match self {
            Self::Npcap => &["Nmap Software LLC", "Insecure.Com LLC", "Nmap Project"],
            Self::WinPcap => &["Riverbed Technology, Inc.", "CACE Technologies, Inc."],
        };
        publishers.iter().any(|p| name.eq_ignore_ascii_case(p))
    }

    fn lock_verified(self, path: &Path) -> Result<std::fs::File, String> {
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(path)
            .map_err(|e| format!("无法读取卸载程序：{e}"))?;
        let signer = super::driver::verified_signer(path)?;
        if !signer.is_some_and(|s| self.accepts_signer(&s)) {
            return Err("无法确认卸载程序的发布者。".into());
        }
        Ok(lock)
    }

    pub fn launch_wizard(self) -> Result<(), String> {
        // Resolve only the driver named on the confirmation page, even if the
        // registrations changed while the client was being removed.
        let path = self
            .registered_path()
            .ok_or("未找到受支持的官方卸载程序。")?;
        let lock = self.lock_verified(&path)?;
        let mut cmd = Command::new(&path);
        cmd.current_dir(path.parent().ok_or("卸载程序路径无效。")?);
        if self == Self::Npcap {
            cmd.arg("/no_kill=yes");
        }
        let mut child = cmd.spawn().map_err(|e| format!("无法打开卸载向导：{e}"))?;
        drop(lock);
        let status = child.wait().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("驱动卸载已取消或未完成。".into());
        }
        Ok(())
    }
}

// Treat the registry value only as a match against a fixed path, never a command line.
fn matches_registration(value: &str, expected: &Path) -> bool {
    let value = value.trim();
    let path = value
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(value);
    expected
        .to_str()
        .is_some_and(|s| s.eq_ignore_ascii_case(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_matching_driver_and_fixed_executable_are_accepted() {
        let path = Path::new(r"C:\Program Files\Npcap\uninstall.exe");
        assert!(matches_registration(
            r#""C:\Program Files\Npcap\Uninstall.exe""#,
            path
        ));
        assert!(matches_registration(path.to_str().unwrap(), path));
        for other in [
            r"C:\Temp\uninstall.exe",
            r#""C:\Program Files\Npcap\uninstall.exe" /S"#,
            r"C:\Program Files\WinPcap\uninstall.exe",
            r"C:\Program Files\Npcap\..\uninstall.exe",
        ] {
            assert!(!matches_registration(other, path));
        }
        assert!(CaptureDriver::Npcap.accepts_signer("Nmap Software LLC"));
        assert!(!CaptureDriver::WinPcap.accepts_signer("Nmap Software LLC"));
        assert!(!CaptureDriver::Npcap.accepts_signer("Nmap Software LLC (other)"));
        assert!(!CaptureDriver::Npcap.accepts_signer("Authenticode-verified"));
    }

    #[test]
    #[ignore = "read-only local driver registration and Authenticode check"]
    fn verify_local_driver_without_launching() {
        let driver = CaptureDriver::detected().expect("no registered capture driver");
        let path = driver.registered_path().unwrap();
        let _lock = driver.lock_verified(&path).unwrap();
        println!("Verified {} at {}", driver.name(), path.display());
    }
}
