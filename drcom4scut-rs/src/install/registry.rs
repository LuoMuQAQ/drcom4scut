//! HKLM 卸载注册（64 位视图）。Publisher 使用产品显示名，不冒用其他厂商。

use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyExW, RegGetValueW, RegSetValueExW, HKEY,
    HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY,
};

use super::sid::wide;
use super::{APP_DISPLAY_NAME, APP_VERSION, GUI_EXE_NAME, UNINSTALL_EXE_NAME};
use serde::{Deserialize, Serialize};

pub const UNINSTALL_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\drcom4scutGUI";

const FIELDS: &[&str] = &[
    "DisplayName",
    "DisplayVersion",
    "Publisher",
    "InstallLocation",
    "InstallDate",
    "DisplayIcon",
    "UninstallString",
    "QuietUninstallString",
    "EstimatedSize",
    "VersionMajor",
    "VersionMinor",
    "NoModify",
    "NoRepair",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RegistrationSnapshot {
    existed: bool,
    values: Vec<Option<(u32, Vec<u8>)>>,
}

impl RegistrationSnapshot {
    pub(super) fn values(&self) -> &[Option<(u32, Vec<u8>)>] {
        &self.values
    }

    pub(super) fn existed(&self) -> bool {
        self.existed
    }

    pub(super) fn validate_recovery(&self) -> Result<(), String> {
        if self.values.len() != FIELDS.len()
            || (!self.existed && self.values.iter().any(Option::is_some))
            || self
                .values
                .iter()
                .flatten()
                .any(|(_, bytes)| bytes.len() > 65536)
        {
            return Err("卸载登记恢复清单无效".into());
        }
        Ok(())
    }

    pub fn capture(dir: &Path) -> Result<Self, String> {
        Self::capture_at(HKEY_LOCAL_MACHINE, UNINSTALL_SUBKEY, dir)
    }

    #[cfg_attr(test, allow(dead_code))]
    pub(super) fn current(dir: &Path) -> Result<Self, String> {
        Self::read_at(HKEY_LOCAL_MACHINE, UNINSTALL_SUBKEY, dir, false)
    }

    // Retain fields that this transaction will not write, including Publisher.
    pub(super) fn planned(&self, dir: &Path, size: u32) -> Self {
        let mut next = self.clone();
        next.existed = true;
        let (major, minor) = version_parts();
        for (field, value) in FIELDS.iter().zip(&mut next.values) {
            let text = match *field {
                "DisplayName" => APP_DISPLAY_NAME.to_owned(),
                "DisplayVersion" => APP_VERSION.to_owned(),
                "InstallLocation" => install_location(dir),
                "InstallDate" => install_date(),
                "DisplayIcon" => display_icon(dir),
                "UninstallString" => uninstall_string(dir),
                "QuietUninstallString" => format!("{} --quiet", uninstall_string(dir)),
                "Publisher" => continue,
                _ => {
                    let number = match *field {
                        "EstimatedSize" => size.max(1),
                        "VersionMajor" => major,
                        "VersionMinor" => minor,
                        "NoModify" | "NoRepair" => 1,
                        _ => unreachable!(),
                    };
                    *value = Some((REG_DWORD.0, number.to_le_bytes().to_vec()));
                    continue;
                }
            };
            *value = Some((
                REG_SZ.0,
                text.encode_utf16()
                    .chain(Some(0))
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            ));
        }
        next
    }

    pub(super) fn validate_plan(&self, dir: &Path, next: &Self, size: u32) -> Result<(), String> {
        self.validate_recovery()?;
        next.validate_recovery()?;
        // Recovery before staging the two executables cannot recompute their
        // size, but cannot authorize entry writes either.
        let size = if size == 0 {
            let Some((ty, bytes)) = &next.values[8] else {
                return Err("登记大小缺失".into());
            };
            if *ty != REG_DWORD.0 {
                return Err("登记大小类型不匹配".into());
            }
            u32::from_le_bytes(bytes.as_slice().try_into().map_err(|_| "登记大小无效")?)
        } else {
            size
        };
        let mut expected = self.planned(dir, size);
        let index = FIELDS.iter().position(|x| *x == "InstallDate").unwrap();
        // The date was frozen once. A restart might be on a different day.
        let Some((kind, date)) = &next.values[index] else {
            return Err("登记日期缺失".into());
        };
        if *kind != REG_SZ.0
            || date.len() != 18
            || date[16..] != [0, 0]
            || !date[..16]
                .chunks_exact(2)
                .all(|p| p[0].is_ascii_digit() && p[1] == 0)
        {
            return Err("登记日期无效".into());
        }
        expected.values[index].clone_from(&next.values[index]);
        if next != &expected {
            return Err("预期卸载登记值与安装计划不符".into());
        }
        Ok(())
    }

    pub(super) fn check_transition(&self, next: &Self, actual: &Self) -> Result<(), String> {
        self.validate_recovery()?;
        next.validate_recovery()?;
        actual.validate_recovery()?;
        if (self.existed && !actual.existed)
            || self
                .values
                .iter()
                .zip(&next.values)
                .zip(&actual.values)
                .any(|((old, new), value)| value != old && value != new)
        {
            return Err("卸载登记出现未知值、类型或删除，已停止恢复".into());
        }
        Ok(())
    }

    fn capture_at(root: HKEY, subkey: &str, dir: &Path) -> Result<Self, String> {
        Self::read_at(root, subkey, dir, true)
    }

    fn read_at(root: HKEY, subkey: &str, dir: &Path, strict: bool) -> Result<Self, String> {
        use windows::Win32::System::Registry::*;
        enforce_single_install(dir, read_location(root, subkey)?.as_deref())?;
        let sub = wide(subkey);
        let mut key = HKEY::default();
        let result = unsafe {
            RegOpenKeyExW(
                root,
                PCWSTR(sub.as_ptr()),
                None,
                KEY_READ | KEY_WOW64_64KEY,
                &mut key,
            )
        };
        if result == WIN32_ERROR(2) {
            return Ok(Self {
                existed: false,
                values: vec![None; FIELDS.len()],
            });
        }
        if result != ERROR_SUCCESS {
            return Err(format!("无法预检卸载登记（{}）", result.0));
        }
        let values = (|| {
            if strict && read_location(root, subkey)?.is_none() {
                return Err("既有卸载登记缺少安装位置".into());
            }
            FIELDS
                .iter()
                .map(|name| {
                    let name = wide(name);
                    let mut kind = REG_VALUE_TYPE::default();
                    let mut size = 0;
                    let status = unsafe {
                        RegQueryValueExW(
                            key,
                            PCWSTR(name.as_ptr()),
                            None,
                            Some(&mut kind),
                            None,
                            Some(&mut size),
                        )
                    };
                    if status == WIN32_ERROR(2) {
                        return Ok(None);
                    }
                    if status != ERROR_SUCCESS || size > 65536 {
                        return Err("无法读取卸载登记原值".into());
                    }
                    let mut bytes = vec![0u8; size as usize];
                    let status = unsafe {
                        RegQueryValueExW(
                            key,
                            PCWSTR(name.as_ptr()),
                            None,
                            Some(&mut kind),
                            Some(bytes.as_mut_ptr()),
                            Some(&mut size),
                        )
                    };
                    if status != ERROR_SUCCESS {
                        return Err("卸载登记原值已变化".into());
                    }
                    bytes.truncate(size as usize);
                    Ok(Some((kind.0, bytes)))
                })
                .collect::<Result<Vec<_>, String>>()
        })();
        unsafe {
            let _ = RegCloseKey(key);
        }
        Ok(Self {
            existed: true,
            values: values?,
        })
    }

    pub fn restore(&self, dir: &Path) -> Result<(), String> {
        self.restore_at(HKEY_LOCAL_MACHINE, UNINSTALL_SUBKEY, dir)
    }

    /// Recreate a previously detached uninstall key when a cross-directory
    /// migration rolls back before committing the new location.
    pub(super) fn restore_detached(&self, dir: &Path) -> Result<(), String> {
        self.restore_detached_at(HKEY_LOCAL_MACHINE, UNINSTALL_SUBKEY, dir)
    }

    fn restore_detached_at(&self, root: HKEY, subkey: &str, dir: &Path) -> Result<(), String> {
        self.validate_recovery()?;
        if !self.existed {
            return Ok(());
        }
        enforce_single_install(dir, read_location(root, subkey)?.as_deref())?;
        let current = Self::read_at(root, subkey, dir, false)?;
        if &current == self {
            return Ok(());
        }
        if current.existed {
            return self.restore_at(root, subkey, dir);
        }
        use windows::Win32::System::Registry::*;
        let sub = wide(subkey);
        let mut key = HKEY::default();
        let status = unsafe {
            RegCreateKeyExW(
                root,
                PCWSTR(sub.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
                None,
                &mut key,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("无法重建旧卸载登记（{}）", status.0));
        }
        let result = (|| {
            for (name, value) in FIELDS.iter().zip(&self.values) {
                let Some((kind, bytes)) = value else {
                    continue;
                };
                let name_w = wide(name);
                let status = unsafe {
                    RegSetValueExW(
                        key,
                        PCWSTR(name_w.as_ptr()),
                        None,
                        REG_VALUE_TYPE(*kind),
                        Some(bytes),
                    )
                };
                if status != ERROR_SUCCESS {
                    return Err(format!("重建旧卸载登记字段 {name} 失败（{}）", status.0));
                }
            }
            Ok(())
        })();
        unsafe {
            let _ = RegCloseKey(key);
        }
        result?;
        if Self::read_at(root, subkey, dir, false)? != *self {
            return Err("重建旧卸载登记后核验不一致".into());
        }
        super::shortcuts::notify_shell();
        Ok(())
    }

    fn restore_at(&self, root: HKEY, subkey: &str, dir: &Path) -> Result<(), String> {
        self.validate_recovery()?;
        let current = Self::read_at(root, subkey, dir, false)?;
        if &current == self {
            return Ok(());
        }
        use windows::Win32::System::Registry::*;
        enforce_single_install(dir, read_location(root, subkey)?.as_deref())?;
        let sub = wide(subkey);
        let mut key = HKEY::default();
        let status = unsafe {
            RegOpenKeyExW(
                root,
                PCWSTR(sub.as_ptr()),
                None,
                KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
                &mut key,
            )
        };
        if status == WIN32_ERROR(2) && !self.existed {
            return Ok(());
        }
        if status != ERROR_SUCCESS {
            return Err(format!("无法恢复卸载登记（{}）", status.0));
        }
        let result = (|| {
            for ((name, value), actual) in
                FIELDS.iter().zip(&self.values).zip(&current.values).rev()
            {
                if value == actual {
                    continue;
                }
                let name = wide(name);
                let status = unsafe {
                    match value {
                        Some((kind, bytes)) => RegSetValueExW(
                            key,
                            PCWSTR(name.as_ptr()),
                            None,
                            REG_VALUE_TYPE(*kind),
                            Some(bytes),
                        ),
                        None => RegDeleteValueW(key, PCWSTR(name.as_ptr())),
                    }
                };
                if status != ERROR_SUCCESS && !(value.is_none() && status == WIN32_ERROR(2)) {
                    return Err(format!("恢复卸载登记值失败（{}）", status.0));
                }
            }
            let mut subkeys = 0;
            let mut values = 0;
            let status = unsafe {
                RegQueryInfoKeyW(
                    key,
                    None,
                    None,
                    None,
                    Some(&mut subkeys),
                    None,
                    None,
                    Some(&mut values),
                    None,
                    None,
                    None,
                    None,
                )
            };
            Ok(!self.existed && status == ERROR_SUCCESS && subkeys == 0 && values == 0)
        })();
        unsafe {
            let _ = RegCloseKey(key);
        }
        if result? {
            let status =
                unsafe { RegDeleteKeyExW(root, PCWSTR(sub.as_ptr()), KEY_WOW64_64KEY.0, None) };
            if status != ERROR_SUCCESS {
                return Err(format!("无法清理新建空登记（{}）", status.0));
            }
        }
        Ok(())
    }
}

pub fn uninstall_string(install_dir: &Path) -> String {
    format!("\"{}\"", install_dir.join(UNINSTALL_EXE_NAME).display())
}

pub fn display_icon(install_dir: &Path) -> String {
    install_dir
        .join(GUI_EXE_NAME)
        .to_string_lossy()
        .into_owned()
}

fn version_parts() -> (u32, u32) {
    let mut it = APP_VERSION.split('.');
    let major = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor)
}

fn install_location(install_dir: &Path) -> String {
    let mut s = install_dir.to_string_lossy().into_owned();
    if !s.ends_with('\\') {
        s.push('\\');
    }
    s
}

fn install_date() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    format!("{:04}{:02}{:02}", st.wYear, st.wMonth, st.wDay)
}

#[cfg(test)]
#[allow(dead_code)]
pub(super) fn write_planned(
    original: &RegistrationSnapshot,
    planned: &RegistrationSnapshot,
    dir: &Path,
) -> Result<(), String> {
    if RegistrationSnapshot::current(dir)? != *original {
        return Err("登记原值已变化".into());
    }
    let sub = wide(UNINSTALL_SUBKEY);
    unsafe {
        let mut key = HKEY::default();
        let err = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sub.as_ptr()),
            None,
            windows::core::PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE | KEY_WOW64_64KEY,
            None,
            &mut key,
            None,
        );
        if err != ERROR_SUCCESS {
            return Err(format!("无法写入卸载注册表（{}）。", err.0));
        }
        let result = (|| {
            use windows::Win32::System::Registry::REG_VALUE_TYPE;
            for ((name, before), after) in FIELDS.iter().zip(&original.values).zip(&planned.values)
            {
                if before == after {
                    continue;
                }
                let (kind, data) = after.as_ref().ok_or("登记计划不能删除字段")?;
                let status = RegSetValueExW(
                    key,
                    PCWSTR(wide(name).as_ptr()),
                    None,
                    REG_VALUE_TYPE(*kind),
                    Some(data),
                );
                if status != ERROR_SUCCESS {
                    return Err(format!("无法写入卸载登记 {name}（{}）", status.0));
                }
            }
            Ok(())
        })();
        let _ = RegCloseKey(key);
        result?;
    }
    super::shortcuts::notify_shell();
    Ok(())
}

pub(super) fn field_count() -> usize {
    FIELDS.len()
}

#[allow(dead_code)]
pub(super) fn field_name(index: usize) -> &'static str {
    FIELDS[index]
}

fn read_single_value(key: HKEY, name: &str) -> Result<Option<(u32, Vec<u8>)>, String> {
    use windows::Win32::System::Registry::{RegQueryValueExW, REG_VALUE_TYPE};
    let name_w = wide(name);
    let mut kind = REG_VALUE_TYPE::default();
    let mut size = 0;
    let status = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut kind),
            None,
            Some(&mut size),
        )
    };
    if status == WIN32_ERROR(2) {
        return Ok(None);
    }
    if status != ERROR_SUCCESS || size > 65536 {
        return Err(format!("无法读取卸载登记值 {name}（{}）", status.0));
    }
    let mut bytes = vec![0u8; size as usize];
    let status = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut kind),
            Some(bytes.as_mut_ptr()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("卸载登记值 {name} 读取期间变化（{}）", status.0));
    }
    bytes.truncate(size as usize);
    Ok(Some((kind.0, bytes)))
}

pub(super) fn create_key_checked(dir: &Path) -> Result<(), String> {
    use windows::Win32::System::Registry::{
        RegQueryInfoKeyW, KEY_READ, REG_CREATE_KEY_DISPOSITION, REG_CREATED_NEW_KEY,
    };
    enforce_single_install(
        dir,
        read_location(HKEY_LOCAL_MACHINE, UNINSTALL_SUBKEY)?.as_deref(),
    )?;
    let sub = wide(UNINSTALL_SUBKEY);
    let mut key = HKEY::default();
    let mut disposition = REG_CREATE_KEY_DISPOSITION::default();
    let err = unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sub.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
            None,
            &mut key,
            Some(&mut disposition),
        )
    };
    if err != ERROR_SUCCESS {
        return Err(format!("无法创建卸载登记键（{}）。", err.0));
    }
    let mut subkeys = 0;
    let mut values = 0;
    let info = unsafe {
        RegQueryInfoKeyW(
            key,
            None,
            None,
            None,
            Some(&mut subkeys),
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        )
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    if disposition != REG_CREATED_NEW_KEY || info != ERROR_SUCCESS || subkeys != 0 || values != 0 {
        return Err("卸载登记键创建前已存在或包含未知内容".into());
    }
    Ok(())
}

pub(super) fn set_field_checked(
    dir: &Path,
    index: usize,
    expected_old: Option<&(u32, Vec<u8>)>,
    new_val: &(u32, Vec<u8>),
) -> Result<(), String> {
    use windows::Win32::System::Registry::{RegOpenKeyExW, KEY_READ, REG_VALUE_TYPE};
    let name = FIELDS[index];
    enforce_single_install(
        dir,
        read_location(HKEY_LOCAL_MACHINE, UNINSTALL_SUBKEY)?.as_deref(),
    )?;
    let sub = wide(UNINSTALL_SUBKEY);
    let mut key = HKEY::default();
    let err = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sub.as_ptr()),
            None,
            KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
            &mut key,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(format!("无法打开卸载登记键写入 {name}（{}）", err.0));
    }
    let res = (|| {
        let actual = read_single_value(key, name)?;
        if actual.as_ref() != expected_old {
            return Err(format!("卸载登记字段 {name} 写入前已变化"));
        }
        let status = unsafe {
            RegSetValueExW(
                key,
                PCWSTR(wide(name).as_ptr()),
                None,
                REG_VALUE_TYPE(new_val.0),
                Some(&new_val.1),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("无法写入卸载登记 {name}（{}）", status.0));
        }
        let verify = read_single_value(key, name)?;
        if verify.as_ref() != Some(new_val) {
            return Err(format!("卸载登记字段 {name} 写入后核验失败"));
        }
        Ok(())
    })();
    unsafe {
        let _ = RegCloseKey(key);
    }
    res
}

pub(super) fn restore_field_checked(
    dir: &Path,
    index: usize,
    expected_new: Option<&(u32, Vec<u8>)>,
    old_val: Option<&(u32, Vec<u8>)>,
) -> Result<(), String> {
    use windows::Win32::System::Registry::{
        RegDeleteValueW, RegOpenKeyExW, KEY_READ, REG_VALUE_TYPE,
    };
    let name = FIELDS[index];
    enforce_single_install(
        dir,
        read_location(HKEY_LOCAL_MACHINE, UNINSTALL_SUBKEY)?.as_deref(),
    )?;
    let sub = wide(UNINSTALL_SUBKEY);
    let mut key = HKEY::default();
    let err = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sub.as_ptr()),
            None,
            KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
            &mut key,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(format!("无法打开卸载登记键恢复 {name}（{}）", err.0));
    }
    let res = (|| {
        let actual = read_single_value(key, name)?;
        if actual.as_ref() != expected_new {
            return Err(format!("卸载登记字段 {name} 恢复前已变化"));
        }
        let name_w = wide(name);
        let status = unsafe {
            match old_val {
                Some((kind, bytes)) => RegSetValueExW(
                    key,
                    PCWSTR(name_w.as_ptr()),
                    None,
                    REG_VALUE_TYPE(*kind),
                    Some(bytes),
                ),
                None => RegDeleteValueW(key, PCWSTR(name_w.as_ptr())),
            }
        };
        if status != ERROR_SUCCESS {
            return Err(format!("无法恢复卸载登记 {name}（{}）", status.0));
        }
        let verify = read_single_value(key, name)?;
        if verify.as_ref() != old_val {
            return Err(format!("卸载登记字段 {name} 恢复后核验失败"));
        }
        Ok(())
    })();
    unsafe {
        let _ = RegCloseKey(key);
    }
    res
}

pub(super) fn delete_empty_key_checked(dir: &Path) -> Result<(), String> {
    use windows::Win32::System::Registry::{RegOpenKeyExW, RegQueryInfoKeyW, KEY_READ};
    enforce_single_install(
        dir,
        read_location(HKEY_LOCAL_MACHINE, UNINSTALL_SUBKEY)?.as_deref(),
    )?;
    let sub = wide(UNINSTALL_SUBKEY);
    let mut key = HKEY::default();
    let err = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sub.as_ptr()),
            None,
            KEY_READ | KEY_WOW64_64KEY,
            &mut key,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(format!("无法核验待清理卸载登记键（{}）", err.0));
    }
    let mut subkeys = 0;
    let mut values = 0;
    let status = unsafe {
        RegQueryInfoKeyW(
            key,
            None,
            None,
            None,
            Some(&mut subkeys),
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        )
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    if status != ERROR_SUCCESS || subkeys != 0 || values != 0 {
        return Err("新建卸载登记键包含非本事务项，已保留".into());
    }
    let del = unsafe {
        RegDeleteKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sub.as_ptr()),
            KEY_WOW64_64KEY.0,
            None,
        )
    };
    if del != ERROR_SUCCESS {
        return Err(format!("无法清理新建空登记（{}）", del.0));
    }
    Ok(())
}

fn read_location(root: HKEY, subkey: &str) -> Result<Option<PathBuf>, String> {
    let sub = wide(subkey);
    let value = wide("InstallLocation");
    let mut buffer = vec![0u16; 32768];
    let mut bytes = (buffer.len() * 2) as u32;
    let err = unsafe {
        RegGetValueW(
            root,
            PCWSTR(sub.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if err == WIN32_ERROR(2) {
        return Ok(None);
    }
    if err != ERROR_SUCCESS {
        return Err(format!("读取既有安装位置失败（{}）。", err.0));
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let text = String::from_utf16(&buffer[..end]).map_err(|e| e.to_string())?;
    if text.trim().is_empty() {
        return Err("已有卸载登记缺少安装位置，请先修复登记。".into());
    }
    Ok(Some(PathBuf::from(text)))
}

pub fn registered_install_dir() -> Result<Option<PathBuf>, String> {
    read_location(HKEY_LOCAL_MACHINE, UNINSTALL_SUBKEY)
}

pub fn verify_registration(dir: &Path) -> Result<(), String> {
    let snapshot = RegistrationSnapshot::capture(dir)?;
    verify_registration_snapshot(&snapshot, dir)
}

/// Verify the fixed uninstall registration fields against an observed snapshot.
/// The production path captures the snapshot from HKLM; tests inject the
/// synthetic snapshot without touching the real registry.
pub(crate) fn verify_registration_snapshot(
    snapshot: &RegistrationSnapshot,
    dir: &Path,
) -> Result<(), String> {
    for (name, expected) in [
        ("DisplayName", APP_DISPLAY_NAME.to_string()),
        ("DisplayVersion", APP_VERSION.to_string()),
        ("InstallLocation", install_location(dir)),
        ("DisplayIcon", display_icon(dir)),
        ("UninstallString", uninstall_string(dir)),
    ] {
        let index = FIELDS.iter().position(|field| *field == name).unwrap();
        let bytes: Vec<u8> = expected
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        if snapshot.values[index].as_ref() != Some(&(REG_SZ.0, bytes)) {
            return Err(format!("卸载登记核验失败：{name}"));
        }
    }
    Ok(())
}

pub fn enforce_single_install(target: &Path, registered: Option<&Path>) -> Result<(), String> {
    if let Some(existing) = registered {
        if super::identity::normalize_for_compare(existing)
            != super::identity::normalize_for_compare(target)
        {
            return Err(format!(
                "已登记安装在 {}。请在原目录升级或先完成卸载，再更换目录。",
                existing.display()
            ));
        }
    }
    Ok(())
}

fn delete_if_ours(root: HKEY, subkey: &str, install_dir: &Path) -> Result<(), String> {
    let existing = read_location(root, subkey)?;
    if !existing.as_deref().is_some_and(|p| {
        super::identity::normalize_for_compare(p)
            == super::identity::normalize_for_compare(install_dir)
    }) {
        return Ok(());
    }
    let sub = wide(subkey);
    // Delete one leaf atomically. Never partially erase a key with RegDeleteTree.
    let err = unsafe { RegDeleteKeyExW(root, PCWSTR(sub.as_ptr()), KEY_WOW64_64KEY.0, None) };
    if err != ERROR_SUCCESS && err != WIN32_ERROR(2) {
        return Err(format!("删除卸载注册表失败（{}）。", err.0));
    }
    Ok(())
}

pub fn delete_uninstall_key_if_ours(install_dir: &Path) -> Result<(), String> {
    delete_if_ours(HKEY_LOCAL_MACHINE, UNINSTALL_SUBKEY, install_dir)?;
    super::shortcuts::notify_shell();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn single_install_policy_and_conditional_registration_deletion() {
        use windows::Win32::System::Registry::HKEY_CURRENT_USER;
        let subkey = format!(
            r"Software\drcom4scut-test-{}",
            super::super::identity::new_install_id()
        );
        let a = Path::new(r"C:\Test Apps\A");
        let b = Path::new(r"C:\Test Apps\B");
        assert!(enforce_single_install(a, None).is_ok());
        assert!(enforce_single_install(a, Some(a)).is_ok());
        assert!(enforce_single_install(b, Some(a)).is_err());
        let sub = wide(&subkey);
        unsafe {
            let mut key = HKEY::default();
            assert_eq!(
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(sub.as_ptr()),
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE | KEY_WOW64_64KEY,
                    None,
                    &mut key,
                    None
                ),
                ERROR_SUCCESS
            );
            let name = wide("InstallLocation");
            let bytes: Vec<u8> = install_location(b)
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes)
                .collect();
            assert_eq!(
                RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&bytes)),
                ERROR_SUCCESS
            );
            let _ = RegCloseKey(key);
        }
        delete_if_ours(HKEY_CURRENT_USER, &subkey, a).unwrap();
        assert_eq!(
            read_location(HKEY_CURRENT_USER, &subkey).unwrap(),
            Some(PathBuf::from(install_location(b)))
        );
        delete_if_ours(HKEY_CURRENT_USER, &subkey, b).unwrap();
        assert!(read_location(HKEY_CURRENT_USER, &subkey).unwrap().is_none());
    }

    #[test]
    fn uninstall_string_is_quoted() {
        let dir = PathBuf::from(r"C:\Program Files\drcom4scutGUI");
        let s = uninstall_string(&dir);
        assert_eq!(s, r#""C:\Program Files\drcom4scutGUI\uninstall.exe""#);
        assert_eq!(
            display_icon(&dir),
            r"C:\Program Files\drcom4scutGUI\drcom4scutGUI.exe"
        );
        assert_eq!(install_location(&dir), r"C:\Program Files\drcom4scutGUI\");
        assert_eq!(version_parts(), (0, 4));
    }

    #[test]
    fn partial_registry_write_restores_original_types_and_preserves_other_values() {
        use windows::Win32::System::Registry::*;
        let name = format!(
            r"Software\TideLink-test-{}",
            super::super::identity::new_install_id()
        );
        let dir = Path::new(r"C:\Synthetic TideLink");
        let sub = wide(&name);
        unsafe {
            let mut key = HKEY::default();
            assert_eq!(
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(sub.as_ptr()),
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
                    None,
                    &mut key,
                    None
                ),
                ERROR_SUCCESS
            );
            let location: Vec<u8> = install_location(dir)
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes)
                .collect();
            for (field, kind, data) in [
                ("InstallLocation", REG_SZ, location.as_slice()),
                ("DisplayName", REG_BINARY, b"old bytes".as_slice()),
                ("other", REG_BINARY, b"keep".as_slice()),
            ] {
                assert_eq!(
                    RegSetValueExW(key, PCWSTR(wide(field).as_ptr()), None, kind, Some(data)),
                    ERROR_SUCCESS
                );
            }
            let snapshot = RegistrationSnapshot::capture_at(HKEY_CURRENT_USER, &name, dir).unwrap();
            assert_eq!(
                RegSetValueExW(
                    key,
                    PCWSTR(wide("DisplayName").as_ptr()),
                    None,
                    REG_SZ,
                    Some(&[0, 0])
                ),
                ERROR_SUCCESS
            );
            assert_eq!(
                RegSetValueExW(
                    key,
                    PCWSTR(wide("DisplayVersion").as_ptr()),
                    None,
                    REG_DWORD,
                    Some(&1u32.to_le_bytes())
                ),
                ERROR_SUCCESS
            );
            snapshot.restore_at(HKEY_CURRENT_USER, &name, dir).unwrap();
            let current = RegistrationSnapshot::capture_at(HKEY_CURRENT_USER, &name, dir).unwrap();
            assert_eq!(snapshot.values, current.values);
            let mut other = [0u8; 4];
            let mut size = 4;
            assert_eq!(
                RegGetValueW(
                    key,
                    PCWSTR::null(),
                    PCWSTR(wide("other").as_ptr()),
                    RRF_RT_REG_BINARY,
                    None,
                    Some(other.as_mut_ptr().cast()),
                    Some(&mut size)
                ),
                ERROR_SUCCESS
            );
            assert_eq!(&other, b"keep");
            let _ = RegCloseKey(key);
            assert_eq!(
                RegDeleteKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(sub.as_ptr()),
                    KEY_WOW64_64KEY.0,
                    None
                ),
                ERROR_SUCCESS
            );
        }
    }

    #[test]
    fn restore_detached_recreates_deleted_registration_and_respects_other_install() {
        use windows::Win32::System::Registry::*;
        let name = format!(
            r"Software\TideLink-detached-test-{}",
            super::super::identity::new_install_id()
        );
        let dir = Path::new(r"C:\Synthetic Legacy");
        let other = Path::new(r"C:\Synthetic Other");
        let sub = wide(&name);
        let original = unsafe {
            let mut key = HKEY::default();
            assert_eq!(
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(sub.as_ptr()),
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
                    None,
                    &mut key,
                    None
                ),
                ERROR_SUCCESS
            );
            let location: Vec<u8> = install_location(dir)
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes)
                .collect();
            let display: Vec<u8> = "TideLink"
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes)
                .collect();
            for (field, kind, data) in [
                ("InstallLocation", REG_SZ, location.as_slice()),
                ("DisplayName", REG_SZ, display.as_slice()),
                ("NoModify", REG_DWORD, &1u32.to_le_bytes()[..]),
            ] {
                assert_eq!(
                    RegSetValueExW(key, PCWSTR(wide(field).as_ptr()), None, kind, Some(data)),
                    ERROR_SUCCESS
                );
            }
            let _ = RegCloseKey(key);
            RegistrationSnapshot::capture_at(HKEY_CURRENT_USER, &name, dir).unwrap()
        };
        delete_if_ours(HKEY_CURRENT_USER, &name, dir).unwrap();
        assert!(read_location(HKEY_CURRENT_USER, &name).unwrap().is_none());
        original
            .restore_detached_at(HKEY_CURRENT_USER, &name, dir)
            .unwrap();
        assert_eq!(
            RegistrationSnapshot::capture_at(HKEY_CURRENT_USER, &name, dir).unwrap(),
            original
        );
        // Refuses to overwrite a key already belonging to another directory.
        assert!(original
            .restore_detached_at(HKEY_CURRENT_USER, &name, other)
            .is_err());
        delete_if_ours(HKEY_CURRENT_USER, &name, dir).unwrap();
    }
}
