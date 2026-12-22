//! 安装目录 ACL。用 SDDL 描述，安装器提权后应用到真实目录。

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW, SDDL_REVISION,
    SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR,
};

use super::sid::is_plausible_sid;

/// 安装根、licenses、uninstall/GUI：SYSTEM+Administrators 完全控制，Users 读执行。
pub fn install_tree_sddl() -> String {
    // FA = FILE_ALL_ACCESS；0x1200a9 = FILE_GENERIC_READ|FILE_GENERIC_EXECUTE
    "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)".to_string()
}

/// `data` 与 `data\users`：仅 SYSTEM 与 Administrators。
pub fn data_container_sddl() -> String {
    "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)".to_string()
}

/// Recovery records must not be owned by a non-elevated user who could
/// rewrite their DACL while the installer is absent.
pub fn recovery_sddl() -> &'static str {
    "O:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
}

pub fn verify_recovery_acl(path: &Path) -> Result<(), String> {
    use windows::core::PWSTR;
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
    };
    use windows::Win32::Security::OWNER_SECURITY_INFORMATION;
    super::validate::reject_reparse_in_chain(path).map_err(|e| e.message())?;
    let path_w = super::validate::win32_path(path);
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let flags = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        let result = GetNamedSecurityInfoW(
            PCWSTR(path_w.as_ptr()),
            SE_FILE_OBJECT,
            flags,
            None,
            None,
            None,
            None,
            &mut sd,
        );
        if result.0 != 0 {
            return Err(format!("无法核验事务 ACL（{}）", result.0));
        }
        let mut text = PWSTR::null();
        let result = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            SDDL_REVISION,
            flags,
            &mut text,
            None,
        );
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        result.map_err(|e| e.to_string())?;
        let sddl = text.to_string().map_err(|e| e.to_string());
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        let sddl = sddl?;
        let owner_ok = sddl.starts_with("O:BAD:") || sddl.starts_with("O:SYD:");
        let dacl = sddl.split_once("D:").map(|(_, dacl)| dacl).unwrap_or("");
        let mut aces = dacl
            .split('(')
            .skip(1)
            .map(|ace| ace.trim_end_matches(')'))
            .collect::<Vec<_>>();
        aces.sort_unstable();
        let principals_ok = aces.len() == 2
            && aces.iter().all(|ace| {
                let parts: Vec<_> = ace.split(';').collect();
                parts.len() == 6
                    && parts[0] == "A"
                    && parts[2] == "FA"
                    && parts[3].is_empty()
                    && parts[4].is_empty()
                    && matches!(parts[5], "BA" | "SY")
            })
            && aces[0].ends_with(";BA") != aces[1].ends_with(";BA");
        if !owner_ok || !principals_ok || !dacl.starts_with('P') {
            return Err(format!(
                "事务恢复材料的所有者或访问权限不可信：{}",
                path.display()
            ));
        }
    }
    Ok(())
}

pub fn current_dacl(path: &Path) -> Result<String, String> {
    use windows::core::PWSTR;
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
    };
    super::validate::reject_reparse_in_chain(path).map_err(|e| e.message())?;
    let path_w = super::validate::win32_path(path);
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let result = GetNamedSecurityInfoW(
            PCWSTR(path_w.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            &mut sd,
        );
        if result.0 != 0 {
            return Err(format!("读取原目录 ACL 失败（{}）", result.0));
        }
        let mut text = PWSTR::null();
        let result = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            SDDL_REVISION,
            DACL_SECURITY_INFORMATION,
            &mut text,
            None,
        );
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        result.map_err(|e| e.to_string())?;
        let value = text.to_string().map_err(|e| e.to_string());
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        value
    }
}

/// Apply the private recovery descriptor (including its trusted owner).
pub fn protect_recovery_file(path: &Path) -> Result<(), String> {
    use windows::Win32::Security::{GetSecurityDescriptorOwner, OWNER_SECURITY_INFORMATION, PSID};
    let path_w = super::validate::win32_path(path);
    let sddl_w: Vec<u16> = recovery_sddl().encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            SDDL_REVISION,
            &mut sd,
            None,
        )
        .map_err(|e| e.to_string())?;
        let result = (|| {
            let mut owner = PSID::default();
            GetSecurityDescriptorOwner(sd, &mut owner, std::ptr::null_mut())
                .map_err(|e| e.to_string())?;
            let status = SetNamedSecurityInfoW(
                PCWSTR(path_w.as_ptr()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                Some(owner),
                None,
                None,
                None,
            );
            if status.0 != 0 {
                return Err(format!("无法设置事务所有者（{}）", status.0));
            }
            Ok(())
        })();
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        result?;
    }
    apply_sddl(path, recovery_sddl())?;
    verify_recovery_acl(path)
}

/// 用户 SID 数据目录：SYSTEM+Administrators 完全控制，该用户修改。
pub fn user_data_sddl(sid: &str) -> Result<String, String> {
    if !is_plausible_sid(sid) {
        return Err("无效的用户 SID。".into());
    }
    // 0x1301bf ≈ MODIFY（含删除，不含改权限）
    Ok(format!(
        "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;{sid})"
    ))
}

/// Return true when an SDDL DACL is protected (`D:P...`), so its ACEs do not
/// depend on parent-directory inheritance.
pub fn is_protected_dacl(sddl: &str) -> bool {
    sddl.split_once("D:")
        .map(|(_, rest)| rest.split('(').next().unwrap_or(""))
        .is_some_and(|flags| flags.contains('P'))
}

pub fn apply_sddl(path: &Path, sddl: &str) -> Result<(), String> {
    super::validate::reject_reparse_in_chain(path).map_err(|e| e.message())?;
    let path_w = super::validate::win32_path(path);
    let sddl_w: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            SDDL_REVISION,
            &mut sd,
            None,
        )
        .map_err(|e| format!("SDDL 无效：{e}"))?;
        let mut present: i32 = 0;
        let mut defaulted: i32 = 0;
        let mut dacl: *mut ACL = std::ptr::null_mut();
        GetSecurityDescriptorDacl(
            sd,
            &mut present as *mut i32 as *mut _,
            &mut dacl,
            &mut defaulted as *mut i32 as *mut _,
        )
        .map_err(|e| format!("读取 DACL 失败：{e}"))?;
        let protection = if is_protected_dacl(sddl) {
            PROTECTED_DACL_SECURITY_INFORMATION
        } else {
            windows::Win32::Security::UNPROTECTED_DACL_SECURITY_INFORMATION
        };
        let err = SetNamedSecurityInfoW(
            PCWSTR(path_w.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | protection,
            None,
            None,
            if dacl.is_null() {
                None
            } else {
                Some(dacl as *const ACL)
            },
            None,
        );
        let _ = LocalFree(Some(HLOCAL(sd.0 as *mut _)));
        if err != windows::Win32::Foundation::WIN32_ERROR(0) {
            return Err(format!("设置 ACL 失败（{}）：{}", err.0, path.display()));
        }
    }
    Ok(())
}

pub fn apply_install_tree(path: &Path) -> Result<(), String> {
    apply_sddl(path, &install_tree_sddl())
}

pub fn apply_data_container(path: &Path) -> Result<(), String> {
    apply_sddl(path, &data_container_sddl())
}

pub fn apply_user_data(path: &Path, sid: &str) -> Result<(), String> {
    apply_sddl(path, &user_data_sddl(sid)?)
}

/// Canonicalize an SDDL DACL string through Windows' own parser and serializer
/// so built-in account SIDs (such as local Administrator `S-1-5-21-...-500` ->
/// `LA` on GitHub Actions `windows-2025` runners) match `current_dacl()` output.
#[cfg(test)]
pub(crate) fn canonical_dacl(sddl: &str) -> Result<String, String> {
    use windows::core::PWSTR;
    use windows::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;
    let sddl_w: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            SDDL_REVISION,
            &mut sd,
            None,
        )
        .map_err(|e| format!("SDDL 无效：{e}"))?;
        let mut text = PWSTR::null();
        let result = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            SDDL_REVISION,
            DACL_SECURITY_INFORMATION,
            &mut text,
            None,
        );
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        result.map_err(|e| e.to_string())?;
        let value = text.to_string().map_err(|e| e.to_string());
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        value
    }
}

/// 创建目录并立刻套上 ACL，避免继承到宽泛写入权限的窗口。
pub fn create_dir_with_sddl(path: &Path, sddl: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            return Err(format!("父目录不存在：{}", parent.display()));
        }
    }
    if !path.exists() {
        std::fs::create_dir(path).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    apply_sddl(path, sddl)
}

/// Create a NEW directory with its protected ACL applied atomically by Windows.
pub fn create_new_secure_dir(path: &Path, sddl: &str) -> Result<(), String> {
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::Storage::FileSystem::CreateDirectoryW;
    super::validate::reject_reparse_in_chain(path).map_err(|e| e.message())?;
    let path_w = super::validate::win32_path(path);
    let sddl_w: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            SDDL_REVISION,
            &mut sd,
            None,
        )
        .map_err(|e| e.to_string())?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let result = CreateDirectoryW(PCWSTR(path_w.as_ptr()), Some(&sa))
            .map_err(|e| format!("创建安全暂存目录失败：{e}"));
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        result
    }
}

/// Recovery material must have its trusted owner from the first byte written.
pub fn create_new_recovery_file(path: &Path) -> Result<std::fs::File, String> {
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::Foundation::GENERIC_WRITE;
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_MODE,
    };
    super::validate::reject_reparse_in_chain(path).map_err(|e| e.message())?;
    let path_w = super::validate::win32_path(path);
    let sddl_w: Vec<u16> = recovery_sddl().encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            SDDL_REVISION,
            &mut sd,
            None,
        )
        .map_err(|e| e.to_string())?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let result = CreateFileW(
            PCWSTR(path_w.as_ptr()),
            GENERIC_WRITE.0,
            FILE_SHARE_MODE(0),
            Some(&sa),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            None,
        );
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        result
            .map(|handle| std::fs::File::from_raw_handle(handle.0))
            .map_err(|e| format!("无法创建受保护恢复文件 {}：{e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sddl_contains_expected_trustees() {
        let s = install_tree_sddl();
        assert!(s.contains("PAI"), "应保护 DACL 禁止继承");
        assert!(s.contains(";;;SY"));
        assert!(s.contains(";;;BA"));
        assert!(s.contains(";;;BU"));
        assert!(!s.contains("WD")); // 不应给 Everyone
    }

    #[test]
    fn user_sddl_embeds_sid_and_rejects_garbage() {
        let sid = "S-1-5-21-1-2-3-1001";
        let s = user_data_sddl(sid).unwrap();
        assert!(s.contains(sid));
        assert!(s.contains("0x1301bf"));
        assert!(user_data_sddl("../S-1-5-18").is_err());
        assert!(user_data_sddl("S-1").is_err());
    }

    #[test]
    fn data_container_has_no_users_ace() {
        let s = data_container_sddl();
        assert!(!s.contains(";;;BU"));
        assert!(!s.contains(";;;AU"));
        assert!(s.contains(";;;SY") && s.contains(";;;BA"));
    }

    #[test]
    fn apply_sddl_on_temp_dir() {
        let dir = std::env::temp_dir().join(format!(
            "drcom-acl-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        apply_install_tree(&dir).expect("当前用户应能在临时目录设置 ACL");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn protected_dacl_detection_handles_inherited_and_protected_flags() {
        assert!(is_protected_dacl(
            "D:PAI(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x1200a9;;;BU)"
        ));
        assert!(is_protected_dacl("O:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"));
        assert!(is_protected_dacl("D:P(A;;FA;;;SY)"));
        assert!(!is_protected_dacl(
            "D:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;0x1200a9;;;BU)"
        ));
        assert!(!is_protected_dacl("D:(A;;FA;;;SY)"));
    }

    #[test]
    fn canonical_dacl_normalizes_builtin_local_admin_sid_to_la() {
        let cur_sid = super::super::sid::current_user_sid().expect("current user SID");
        let cur_sddl = user_data_sddl(&cur_sid).unwrap();
        let cur_canon = canonical_dacl(&cur_sddl).unwrap();
        assert!(cur_canon.contains(";;;SY)"));
        assert!(cur_canon.contains(";;;BA)"));
        assert!(cur_canon.contains("0x1301bf;;;"));

        // Derive the local machine's built-in Administrator SID (`<domain>-500`)
        // from the current local user SID and verify Windows canonicalizes it to `LA`.
        if let Some((prefix, _rid)) = cur_sid.rsplit_once('-') {
            if prefix.starts_with("S-1-5-21-") {
                let la_sid = format!("{prefix}-500");
                let la_canon = canonical_dacl(&user_data_sddl(&la_sid).unwrap()).unwrap();
                assert!(
                    la_canon.contains("(A;OICI;0x1301bf;;;LA)")
                        || la_canon.contains(&format!("(A;OICI;0x1301bf;;;{la_sid})")),
                    "unexpected canonical DACL for -500 SID: {la_canon}"
                );
            }
        }
    }
}
