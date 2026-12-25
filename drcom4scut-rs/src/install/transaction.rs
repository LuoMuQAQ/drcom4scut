//! Same-volume file transaction. Unverified legacy backups are never adopted.

mod lifecycle;
use lifecycle::{RollbackPlan, LEGACY_WITNESS_FILE};
pub(in crate::install) use lifecycle::{
    EntryExpectation, EntryGuards, EntryObserver, EntryState, EntryStatePhase, RollbackItemState,
};
use super::{identity, validate};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const MANAGED_FILES: &[&str] = &[
    "drcom4scutGUI.exe",
    "uninstall.exe",
    "licenses/NOTICE.txt",
    "licenses/GPL-3.0.txt",
    "licenses/lucide-LICENSE",
    "install-state.json",
];
const PREFIX: &str = ".tidelink-transaction-";
const PREPARING: &str = ".tidelink-preparing-";
const CLEANING: &str = ".tidelink-cleaning-";
const CLEANING_COMMITTED: &str = ".tidelink-cleaning-committed-";
const CLEANING_ROLLED_BACK: &str = ".tidelink-cleaning-rolled-back-";

#[cfg(test)]
thread_local! {
    pub(super) static BEFORE_COMMIT: std::cell::RefCell<Option<Box<dyn FnOnce(&Path)>>> =
        std::cell::RefCell::new(None);
    pub(super) static BEFORE_REPLACE: std::cell::RefCell<Option<Box<dyn Fn(&Path, &str)>>> =
        std::cell::RefCell::new(None);
    pub(super) static PHASE: std::cell::RefCell<Option<Box<dyn Fn(&str)>>> = std::cell::RefCell::new(None);
}

#[cfg(test)]
pub(super) fn test_phase(phase: &str) {
    PHASE.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook(phase);
        }
    });
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Journal {
    #[serde(default)]
    format: u32,
    transaction_id: String,
    install_dir: PathBuf,
    version: String,
    previous: Option<identity::InstallState>,
    next: Option<identity::InstallState>,
    data_sid: Option<String>,
    entries_started: bool,
    root_created: bool,
    root_before_dacl: Option<String>,
    changes: Vec<Change>,
    created_dirs: Vec<PathBuf>,
    committed: bool,
    #[serde(default)]
    rolled_back: bool,
    #[serde(default)]
    entries_completed: bool,
    #[serde(default)]
    files_started: bool,
    #[serde(default)]
    manifest: Vec<ExpectedFile>,
    #[serde(default)]
    before: Vec<Option<FileEvidence>>,
    #[serde(default)]
    owned: BTreeMap<String, ObjectId>,
    #[serde(default)]
    directory_ids: BTreeMap<PathBuf, ObjectId>,
    #[serde(default)]
    entries_hash: Option<String>,
    #[serde(default)]
    entries_restored: bool,
    #[serde(default)]
    root_id: Option<ObjectId>,
    #[serde(default)]
    licenses_before: Option<ObjectId>,
    #[serde(default)]
    upgrade_dacl: Option<String>,
    #[serde(default)]
    old_dacls: Vec<Option<String>>,
    #[serde(default)]
    staging_id: Option<ObjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seal_id: Option<ObjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal_entries: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    target_acls: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_state_id: Option<ObjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_state_hash: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    entry_seq: u64,
    /// Legacy (<3) compatibility continuity: evidence of legacy-state.json and
    /// the identity of the original journal this witness was bound to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_witness: Option<FileEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_origin_journal: Option<ObjectId>,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ExpectedFile {
    relative: String,
    len: u64,
    hash: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Change {
    relative: String,
    old_hash: Option<String>,
    new_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(in crate::install) struct ObjectId {
    volume: u32,
    index: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct FileEvidence {
    id: ObjectId,
    len: u64,
    hash: String,
}

pub(in crate::install) fn object_id(file: &std::fs::File) -> Result<ObjectId, String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|e| e.to_string())?;
    if info.dwFileAttributes & 0x400 != 0 {
        return Err("事务对象为重解析点".into());
    }
    Ok(ObjectId {
        volume: info.dwVolumeSerialNumber,
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    })
}

fn path_id(path: &Path) -> Result<Option<ObjectId>, String> {
    use std::os::windows::fs::OpenOptionsExt;
    check_path(path)?;
    match std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(0x02200000)
        .open(path)
    {
        Ok(file) => object_id(&file).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("无法核验对象 {}：{e}", path.display())),
    }
}

pub(in crate::install) fn path_object_id(path: &Path) -> Result<Option<ObjectId>, String> {
    path_id(path)
}

fn evidence(path: &Path) -> Result<Option<FileEvidence>, String> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    check_path(path)?;
    let mut file = match std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x00200000)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("无法核验文件 {}：{e}", path.display())),
    };
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err(format!("目标路径不是常规文件：{}", path.display()));
    }
    let id = object_id(&file)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(Some(FileEvidence {
        id,
        len: bytes.len() as u64,
        hash: super::driver::sha256_hex(&bytes),
    }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct InstallSnapshot {
    files: Vec<Option<FileEvidence>>,
    root: Option<ObjectId>,
    licenses: Option<ObjectId>,
    dacl: Option<String>,
    file_dacls: Vec<Option<String>>,
    licenses_acl: Option<String>,
}

impl InstallSnapshot {
    pub(super) fn root_existed(&self) -> bool {
        self.root.is_some()
    }
}

pub(super) fn snapshot(dest: &Path, upgrade: bool) -> Result<InstallSnapshot, String> {
    let files = MANAGED_FILES
        .iter()
        .map(|rel| {
            let value = evidence(&dest.join(rel))?;
            if value.is_some() != upgrade {
                return Err(format!(
                    "安装前态不完整或目标已占用：{rel}；请重新确认目录及匹配版本文件"
                ));
            }
            Ok(value)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let root = path_id(dest)?;
    let dacl = if root.is_some() {
        Some(super::acl::current_dacl(dest)?)
    } else {
        None
    };
    let file_dacls = MANAGED_FILES
        .iter()
        .map(|rel| {
            if upgrade {
                super::acl::current_dacl(&dest.join(rel)).map(Some)
            } else {
                Ok(None)
            }
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(InstallSnapshot {
        files,
        root,
        licenses: path_id(&dest.join("licenses"))?,
        licenses_acl: if upgrade {
            Some(super::acl::current_dacl(&dest.join("licenses"))?)
        } else {
            None
        },
        dacl,
        file_dacls,
    })
}

pub struct Transaction {
    pub dest: PathBuf,
    staging: PathBuf,
    journal: Journal,
    skip_acl: bool,
    residue: bool,
    commit_uncertain: bool,
    /// Protection handles for the current entry-action evidence
    /// (journal.json/checkpoint.json/entry-state.json). Held continuously
    /// between publication and the next action; released only for our own
    /// verified state transition or terminal cleanup.
    step_pins: Vec<std::fs::File>,
    /// Immutable legacy compatibility witness and current journal evidence.
    legacy: Option<lifecycle::LegacyContinuity>,
    /// Digest of the last durably published progress pair (format >= 3).
    progress_hash: Option<String>,
}

fn check_path(path: &Path) -> Result<(), String> {
    validate::reject_reparse_in_chain(path).map_err(|e| e.message())
}

fn hash_file(path: &Path) -> Result<Option<String>, String> {
    check_path(path)?;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => std::fs::read(path)
            .map(|bytes| Some(super::driver::sha256_hex(&bytes)))
            .map_err(|e| format!("无法读取 {}：{e}", path.display())),
        Ok(_) => Err(format!("文件路径类型冲突：{}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("无法检查 {}：{e}", path.display())),
    }
}

fn new_recovery_file(path: &Path, skip_acl: bool) -> Result<std::fs::File, String> {
    if skip_acl {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| format!("无法创建 {}：{e}", path.display()))
    } else {
        super::acl::create_new_recovery_file(path)
    }
}

fn durable_write(path: &Path, bytes: &[u8], skip_acl: bool) -> Result<ObjectId, String> {
    let mut file = new_recovery_file(path, skip_acl)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    object_id(&file)
}

impl Transaction {
    pub(super) fn pending_path(dest: &Path) -> Result<Option<PathBuf>, String> {
        let entries = match std::fs::read_dir(dest) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let mut pending = None;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            if [PREFIX, PREPARING, CLEANING].iter().any(|prefix| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .starts_with(prefix)
            }) {
                if pending.is_some() {
                    return Err("发现多个安装事务，无法安全恢复".into());
                }
                pending = Some(entry.path());
            }
        }
        Ok(pending)
    }

    pub fn reject_pending(dest: &Path) -> Result<(), String> {
        if let Some(pending) = Self::pending_path(dest)? {
            return Err(format!(
                "有未处理的安装事务，请保留材料并用同版 Setup 继续恢复或清理：{}",
                pending.display()
            ));
        }
        Ok(())
    }

    pub fn begin(
        dest: &Path,
        skip_acl: bool,
        previous: Option<identity::InstallState>,
        next: identity::InstallState,
        sid: &str,
        root_existed: bool,
    ) -> Result<Self, String> {
        let before = snapshot(dest, previous.is_some())?;
        Self::begin_frozen(dest, skip_acl, previous, next, sid, root_existed, before)
    }

    pub(super) fn begin_frozen(
        dest: &Path,
        skip_acl: bool,
        previous: Option<identity::InstallState>,
        next: identity::InstallState,
        sid: &str,
        root_existed: bool,
        before: InstallSnapshot,
    ) -> Result<Self, String> {
        Self::reject_pending(dest)?;
        check_path(dest)?;
        let now = snapshot(dest, previous.is_some())?;
        if now.files != before.files
            || now.licenses != before.licenses
            || now.file_dacls != before.file_dacls
            || now.licenses_acl != before.licenses_acl
            || (root_existed && (now.root != before.root || now.dacl != before.dacl))
        {
            return Err("安装前态已改变，请重新确认".into());
        }
        identity::validate_state(&next)?;
        if !identity::state_matches_dir(&next, dest)
            || next.version != super::APP_VERSION
            || next.state_version != identity::STATE_VERSION
            || !super::sid::is_plausible_sid(sid)
            || !super::sid::is_plausible_sid(&next.origin_sid)
        {
            return Err("预期安装身份无效".into());
        }
        if let Some(old) = &previous {
            identity::validate_state(old)?;
            if !identity::state_matches_dir(old, dest)
                || old.install_id != next.install_id
                || old.origin_sid != next.origin_sid
                || !root_existed
            {
                return Err("原安装身份与事务不匹配".into());
            }
        }
        let id = identity::new_install_id();
        let root_before_dacl = if previous.is_none() && root_existed && !skip_acl {
            before.dacl.clone()
        } else {
            None
        };
        let upgrade_dacl = if previous.is_some() && !skip_acl {
            before.dacl.clone()
        } else {
            None
        };
        let staging = dest.join(format!("{PREPARING}{id}"));
        if skip_acl {
            std::fs::create_dir(&staging).map_err(|e| e.to_string())?;
        } else {
            super::acl::create_new_secure_dir(&staging, super::acl::recovery_sddl())?;
            if let Err(error) = super::acl::verify_recovery_acl(&staging) {
                let _ = remove_dir(&staging);
                return Err(error);
            }
        }
        let staging_id = path_id(&staging)?.ok_or("事务准备目录已消失")?;
        #[cfg(test)]
        test_phase("prepare-created");
        let mut tx = Self {
            dest: dest.to_path_buf(),
            staging,
            journal: Journal {
                format: 4,
                transaction_id: id,
                install_dir: dest.to_path_buf(),
                version: super::APP_VERSION.into(),
                changes: Vec::new(),
                previous,
                next: Some(next),
                data_sid: Some(sid.into()),
                entries_started: false,
                root_created: !root_existed,
                root_before_dacl,
                created_dirs: Vec::new(),
                committed: false,
                rolled_back: false,
                entries_completed: false,
                files_started: false,
                manifest: Vec::new(),
                before: before.files,
                owned: BTreeMap::new(),
                directory_ids: BTreeMap::new(),
                entries_hash: None,
                entries_restored: false,
                root_id: now.root,
                licenses_before: before.licenses,
                upgrade_dacl,
                old_dacls: before.file_dacls,
                staging_id: Some(staging_id),
                seal_id: None,
                terminal_entries: None,
                target_acls: before
                    .licenses_acl
                    .into_iter()
                    .map(|d| ("licenses".to_owned(), d))
                    .collect(),
                entry_state_id: None,
                entry_state_hash: None,
                entry_seq: 0,
                legacy_witness: None,
                legacy_origin_journal: None,
            },
            skip_acl,
            residue: false,
            commit_uncertain: false,
            step_pins: Vec::new(),
            legacy: None,
            progress_hash: None,
        };
        if let Err(error) = tx.persist() {
            return Err(format!("初始化事务失败：{error}；准备材料已保留供重试"));
        }
        let active = dest.join(format!("{PREFIX}{}", tx.journal.transaction_id));
        move_unoccupied(&tx.staging, &active).map_err(|e| format!("发布安装事务失败：{e}"))?;
        tx.staging = active;
        #[cfg(test)]
        test_phase("active");
        Ok(tx)
    }

    fn persist(&mut self) -> Result<(), String> {
        self.step_pins.clear();
        if self.journal.format >= 3 && path_id(&self.staging)? != self.journal.staging_id {
            return Err("事务目录对象已变化，已保留现场".into());
        }
        if self.journal.format < 3 && !self.residue {
            return self.persist_legacy();
        }
        let next = self.staging.join("journal.next");
        check_path(&next)?;
        let checkpoint = self.staging.join("checkpoint.json");
        let checkpoint_next = self.staging.join("checkpoint.next");
        let primary = self.staging.join("journal.json");
        // A previously published but older valid journal is not sufficient
        // evidence of the phase. The independent checkpoint must agree.
        let old_ids = [
            self.journal.owned.get("journal.json").cloned(),
            self.journal.owned.get("checkpoint.json").cloned(),
        ];
        let old_hash = if self.journal.format >= 3 {
            if path_id(&primary)? != old_ids[0] || path_id(&checkpoint)? != old_ids[1] {
                return Err("事务记录对象归属异常，已保留材料".into());
            }
            if old_ids[0].is_some() {
                if !self.skip_acl {
                    super::acl::verify_recovery_acl(&primary)?;
                    super::acl::verify_recovery_acl(&checkpoint)?;
                }
                let bytes = std::fs::read(&checkpoint).map_err(|e| e.to_string())?;
                if bytes != std::fs::read(&primary).map_err(|e| e.to_string())? {
                    return Err("事务日志与阶段凭据冲突，已保留材料".into());
                }
                Some(super::driver::sha256_hex(&bytes))
            } else {
                None
            }
        } else {
            None
        };
        if let Some(expected) = &self.progress_hash {
            if old_hash.as_ref() != Some(expected) {
                return Err("事务日志内容在交接窗口被修改，已保留现场".into());
            }
        }
        let mut journal_file = new_recovery_file(&next, self.skip_acl)?;
        #[cfg(test)]
        test_phase("primary-created");
        let mut checkpoint_file = if self.journal.format >= 3 {
            let first = object_id(&journal_file)?;
            let file = match new_recovery_file(&checkpoint_next, self.skip_acl) {
                Ok(file) => file,
                Err(error) => {
                    drop(journal_file);
                    // Only the first exclusive create succeeded.
                    if path_id(&self.staging)? == self.journal.staging_id {
                        delete_verified(
                            &next,
                            Some(&first),
                            Some(&super::driver::sha256_hex(&[])),
                            false,
                        )?;
                    }
                    return Err(error);
                }
            };
            #[cfg(test)]
            test_phase("checkpoint-created");
            self.journal
                .owned
                .insert("journal.json".into(), object_id(&journal_file)?);
            self.journal
                .owned
                .insert("checkpoint.json".into(), object_id(&file)?);
            Some(file)
        } else {
            None
        };
        let bytes = serde_json::to_vec_pretty(&self.journal).map_err(|e| e.to_string())?;
        #[cfg(test)]
        if self
            .staging
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(PREPARING))
        {
            journal_file
                .write_all(&bytes[..1])
                .map_err(|e| e.to_string())?;
            test_phase("primary-partial");
            std::io::Seek::rewind(&mut journal_file).map_err(|e| e.to_string())?;
        }
        journal_file
            .write_all(&bytes)
            .and_then(|_| journal_file.sync_all())
            .map_err(|e| e.to_string())?;
        drop(journal_file);
        #[cfg(test)]
        if self
            .staging
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(PREPARING))
        {
            test_phase("prepare-written");
        }
        if !self.skip_acl {
            super::acl::verify_recovery_acl(&next)?;
        }
        if let Some(mut file) = checkpoint_file.take() {
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|e| e.to_string())?;
            drop(file);
            if !self.skip_acl {
                super::acl::verify_recovery_acl(&checkpoint_next)?;
            }
            if path_id(&checkpoint_next)?.as_ref() != self.journal.owned.get("checkpoint.json")
                || path_id(&next)?.as_ref() != self.journal.owned.get("journal.json")
            {
                return Err("日志临时对象已变化，已保留材料".into());
            }
            #[cfg(test)]
            test_phase("prepare-synced");
            // The other copy remains durable during each publication. A
            // crash between publications is a conflict, never a guessed phase.
            delete_verified(&checkpoint, old_ids[1].as_ref(), old_hash.as_deref(), false)?;
            move_unoccupied(&checkpoint_next, &checkpoint).map_err(|e| e.to_string())?;
            #[cfg(test)]
            test_phase("between-logs");
            delete_verified(&primary, old_ids[0].as_ref(), old_hash.as_deref(), false)?;
            move_unoccupied(&next, &primary).map_err(|e| e.to_string())?;
        } else {
            replace_file(&next, &primary).map_err(|e| e.to_string())?;
        }
        if self.journal.format >= 3 {
            self.progress_hash = Some(super::driver::sha256_hex(&bytes));
        }
        #[cfg(test)]
        if self
            .staging
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(PREPARING))
        {
            test_phase("prepare-persisted");
        }
        Ok(())
    }

    pub fn save_entries(&mut self, entries: &impl Serialize) -> Result<(), String> {
        if self.journal.files_started || self.journal.entries_hash.is_some() || self.cleanup_only() {
            return Err("入口快照阶段无效".into());
        }
        // A pre-existing .next prevents recording ownership. Fail before
        // creating another recovery object that could not be attributed.
        self.verify_staging_tree()?;
        let path = self.staging.join("entries.json");
        let bytes = serde_json::to_vec(entries).map_err(|e| e.to_string())?;
        let id = durable_write(&path, &bytes, self.skip_acl)?;
        if !self.skip_acl {
            super::acl::verify_recovery_acl(&path)?;
        }
        self.journal.entries_hash = Some(super::driver::sha256_hex(&bytes));
        self.record_owned(&path, id)
    }

    pub fn prepare_new_root(&mut self) -> Result<(), String> {
        if !self.skip_acl {
            super::acl::apply_install_tree(&self.dest)?;
            self.journal
                .target_acls
                .insert(".".into(), super::acl::current_dacl(&self.dest)?);
            self.persist()?;
        }
        Ok(())
    }

    pub fn load_pending(dest: &Path, skip_acl: bool) -> Result<Option<Self>, String> {
        let Some(staging) = Self::pending_path(dest)? else {
            return Ok(None);
        };
        check_path(&staging)?;
        let name = staging
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("事务目录名称无效")?;
        let (prefix, id) = [PREFIX, PREPARING, CLEANING_COMMITTED, CLEANING_ROLLED_BACK]
            .iter()
            .find_map(|p| name.strip_prefix(p).map(|id| (*p, id)))
            .ok_or("事务目录名称无效")?;
        let id = id.to_owned();
        if id.len() != 36
            || !id.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
        {
            return Err("事务目录 ID 无效，已保留现场".into());
        }
        let primary = staging.join("journal.json");
        let checkpoint = staging.join("checkpoint.json");
        let path = if prefix == PREPARING && path_id(&primary)?.is_none() {
            staging.join("journal.next")
        } else if path_id(&primary)?.is_none()
            && prefix.starts_with(CLEANING)
            && path_id(&checkpoint)?.is_some()
        {
            checkpoint.clone()
        } else {
            primary.clone()
        };
        check_path(&path)?;
        if !skip_acl {
            super::acl::verify_recovery_acl(&staging)?;
        }
        let journal_exists = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => true,
            Ok(_) => return Err(format!("事务记录类型无效：{}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(format!("无法核验事务记录：{error}")),
        };
        if !journal_exists && path_id(&staging.join("journal.next"))?.is_some() {
            return Err("旧格式日志发布未完成（仅剩 journal.next），已保留现场".into());
        }
        if (prefix == CLEANING_COMMITTED || prefix == CLEANING_ROLLED_BACK) && !journal_exists {
            let wpath = staging.join(LEGACY_WITNESS_FILE);
            if let Some(wev) = evidence(&wpath)? {
                if !skip_acl {
                    super::acl::verify_recovery_acl(&wpath)?;
                }
                let wbytes = std::fs::read(&wpath).map_err(|e| e.to_string())?;
                let witness: lifecycle::LegacyWitness =
                    serde_json::from_slice(&wbytes).map_err(|e| format!("旧格式兼容见证损坏：{e}"))?;
                if witness.format != 1
                    || witness.transaction_id != id
                    || identity::normalize_for_compare(dest)
                        != identity::normalize_for_compare(&witness.install_dir)
                    || path_id(&staging)? != Some(witness.staging_id.clone())
                    || path_id(dest)? != Some(witness.root_id.clone())
                {
                    return Err("旧格式兼容见证与清理目录不匹配，已保留现场".into());
                }
                if super::driver::sha256_hex(&wbytes) != wev.hash
                    || wbytes.len() as u64 != wev.len
                    || wev.id != path_id(&wpath)?.ok_or("旧格式兼容见证已消失")?
                {
                    return Err("旧格式兼容见证证据不一致，已保留现场".into());
                }
                let is_committed = prefix == CLEANING_COMMITTED;
                if let Some(sid) = witness.data_sid.as_deref() {
                    if !super::sid::is_plausible_sid(sid) {
                        return Err("旧格式兼容见证用户身份无效，已保留现场".into());
                    }
                }
                lifecycle::validate_sole_witness_structure(&witness, is_committed, dest)?;
                check_tree(&staging, &[LEGACY_WITNESS_FILE])?;
                lifecycle::verify_sole_witness_disk(dest, &staging, &witness, is_committed)?;
                let changes = witness
                    .targets
                    .iter()
                    .filter(|t| t.changed)
                    .map(|t| {
                        Ok(Change {
                            relative: t.relative.clone(),
                            old_hash: t.old_hash.clone(),
                            new_hash: t
                                .new_hash
                                .clone()
                                .ok_or("旧格式兼容见证目标缺少新摘要，已保留现场")?,
                        })
                    })
                    .collect::<Result<Vec<_>, &str>>()?;
                return Ok(Some(Self {
                    dest: dest.to_path_buf(),
                    staging,
                    skip_acl,
                    residue: true,
                    commit_uncertain: false,
                    step_pins: Vec::new(),
                    progress_hash: None,
                    legacy: Some(lifecycle::LegacyContinuity {
                        witness: witness.clone(),
                        witness_ev: wev,
                        journal_ev: witness.journal,
                    }),
                    journal: Journal {
                        format: 2,
                        transaction_id: id.into(),
                        install_dir: dest.to_path_buf(),
                        version: super::APP_VERSION.into(),
                        previous: witness.previous,
                        next: witness.next,
                        data_sid: witness.data_sid,
                        entries_started: witness
                            .entries_started
                            .unwrap_or(witness.entries.is_some()),
                        root_created: false,
                        root_before_dacl: None,
                        changes,
                        created_dirs: Vec::new(),
                        committed: is_committed,
                        rolled_back: !is_committed,
                        entries_completed: witness.entries_completed.unwrap_or(is_committed),
                        files_started: witness.files_started.unwrap_or(true),
                        manifest: witness.manifest,
                        before: Vec::new(),
                        owned: BTreeMap::new(),
                        directory_ids: BTreeMap::new(),
                        entries_hash: None,
                        entries_restored: false,
                        root_id: Some(witness.root_id),
                        licenses_before: None,
                        upgrade_dacl: None,
                        old_dacls: Vec::new(),
                        staging_id: Some(witness.staging_id),
                        seal_id: None,
                        terminal_entries: None,
                        target_acls: BTreeMap::new(),
                        entry_state_id: None,
                        entry_state_hash: None,
                        entry_seq: 0,
                        legacy_witness: None,
                        legacy_origin_journal: None,
                    },
                }));
            }
        }
        // An unpublished directory has never touched application files. An
        // empty cleanup directory has already lost its last recovery record.
        // Both require a trusted private directory and a strict content check.
        if prefix != PREFIX && !journal_exists {
            check_tree(&staging, &[])?;
            return Ok(Some(Self {
                dest: dest.to_path_buf(),
                staging: staging.clone(),
                skip_acl,
                residue: true,
                commit_uncertain: false,
                step_pins: Vec::new(),
                legacy: None,
                progress_hash: None,
                journal: Journal {
                    format: 2,
                    transaction_id: id.into(),
                    install_dir: dest.to_path_buf(),
                    version: super::APP_VERSION.into(),
                    previous: None,
                    next: None,
                    data_sid: None,
                    entries_started: false,
                    root_created: false,
                    root_before_dacl: None,
                    changes: Vec::new(),
                    created_dirs: Vec::new(),
                    committed: prefix == CLEANING_COMMITTED,
                    rolled_back: prefix == CLEANING_ROLLED_BACK,
                    entries_completed: false,
                    files_started: false,
                    manifest: Vec::new(),
                    before: Vec::new(),
                    owned: BTreeMap::new(),
                    directory_ids: BTreeMap::new(),
                    entries_hash: None,
                    entries_restored: false,
                    root_id: path_id(dest)?,
                    licenses_before: None,
                    upgrade_dacl: None,
                    old_dacls: Vec::new(),
                    staging_id: path_id(&staging)?,
                    seal_id: None,
                    terminal_entries: None,
                    target_acls: BTreeMap::new(),
                    entry_state_id: None,
                    entry_state_hash: None,
                    entry_seq: 0,
                    legacy_witness: None,
                    legacy_origin_journal: None,
                },
            }));
        }
        if !skip_acl {
            super::acl::verify_recovery_acl(&path)?;
        }
        let journal: Journal = serde_json::from_slice(
            &std::fs::read(&path).map_err(|e| e.to_string())?,
        )
        .map_err(|e| {
            format!(
                "事务记录损坏 {:?}：{e}",
                path.file_name().unwrap_or_default()
            )
        })?;
        if !identity::valid_install_id(&journal.transaction_id)
            || id != journal.transaction_id
            || identity::normalize_for_compare(dest)
                != identity::normalize_for_compare(&journal.install_dir)
            || journal.version != super::APP_VERSION
            || !matches!(journal.format, 0 | 2 | 3 | 4)
            || (journal.committed && journal.rolled_back)
            || (journal.format >= 2
                && journal.committed
                && (!journal.entries_started || !journal.entries_completed))
            || (journal.entries_completed && !journal.entries_started)
            || (journal.format >= 2
                && !journal.files_started
                && (!journal.changes.is_empty() || journal.entries_started))
            || (prefix == CLEANING_COMMITTED && !journal.committed)
            || (prefix == CLEANING_ROLLED_BACK && !journal.rolled_back && journal.next.is_some())
        {
            return Err("事务记录与目录或安装器版本不匹配".into());
        }
        if prefix == PREPARING && journal.format < 3 {
            return Err("旧准备记录缺少对象身份，请保留材料并使用匹配的维护工具".into());
        }
        if journal.format >= 3 && prefix != PREPARING {
            if path_id(&staging)? != journal.staging_id {
                return Err("事务目录对象与记录不匹配".into());
            }
            if !skip_acl {
                super::acl::verify_recovery_acl(&checkpoint)?;
            }
            if std::fs::read(&checkpoint).map_err(|e| format!("缺少阶段凭据：{e}"))?
                != std::fs::read(&path).map_err(|e| e.to_string())?
                || staging.join("checkpoint.next").exists()
                || staging.join("journal.next").exists()
            {
                return Err("事务日志与阶段凭据冲突或写入未完成，已保留材料".into());
            }
        } else if journal.format < 3
            && (checkpoint.exists() || staging.join("checkpoint.next").exists())
        {
            return Err("旧格式日志与新版阶段凭据冲突，已保留材料".into());
        }
        if journal.format == 0
            && journal.next.is_none()
            && journal.previous.is_none()
            && journal.data_sid.is_none()
            && !journal.entries_started
            && !journal.committed
            && !journal.root_created
            && journal.root_before_dacl.is_none()
            && journal.changes.is_empty()
            && journal.created_dirs.is_empty()
        {
            check_tree(&staging, &["journal.json"])?;
            return Ok(Some(Self {
                dest: dest.to_path_buf(),
                staging,
                journal,
                skip_acl,
                residue: true,
                commit_uncertain: false,
                step_pins: Vec::new(),
                legacy: None,
                progress_hash: None,
            }));
        }
        let next = journal.next.as_ref().ok_or("事务缺少预期安装身份")?;
        identity::validate_state(next)?;
        if !identity::state_matches_dir(next, dest)
            || next.version != journal.version
            || next.state_version != identity::STATE_VERSION
            || !super::sid::is_plausible_sid(&next.origin_sid)
        {
            return Err("事务预期身份不匹配".into());
        }
        if let Some(previous) = &journal.previous {
            identity::validate_state(previous)?;
            if !identity::state_matches_dir(previous, dest)
                || previous.install_id != next.install_id
                || previous.origin_sid != next.origin_sid
            {
                return Err("事务旧安装身份不匹配".into());
            }
            if journal.root_created || journal.root_before_dacl.is_some() {
                return Err("升级事务不能改变安装根目录权限".into());
            }
        }
        let sid = journal
            .data_sid
            .as_deref()
            .filter(|sid| super::sid::is_plausible_sid(sid))
            .ok_or("事务用户目录身份无效")?;
        let user = PathBuf::from("data/users").join(sid);
        let allowed_dirs = [
            PathBuf::from("licenses"),
            PathBuf::from("data"),
            PathBuf::from("data/users"),
            user.clone(),
            user.join("config"),
            user.join("logs"),
        ];
        if journal
            .created_dirs
            .iter()
            .any(|relative| !allowed_dirs.contains(relative))
            || journal
                .created_dirs
                .iter()
                .enumerate()
                .any(|(i, dir)| journal.created_dirs[..i].contains(dir))
        {
            return Err("事务目录清单无效".into());
        }
        let mut previous_index = None;
        for change in &journal.changes {
            let index = MANAGED_FILES
                .iter()
                .position(|rel| *rel == change.relative)
                .ok_or("事务文件清单无效")?;
            if previous_index.is_some_and(|last| last >= index) {
                return Err("事务文件顺序或数量无效".into());
            }
            previous_index = Some(index);
            if journal.format >= 3 {
                continue;
            }
            let actual = hash_file(&dest.join(&change.relative))?;
            if journal.rolled_back {
                if actual != change.old_hash {
                    return Err(format!("已恢复目标内容已改变：{}", change.relative));
                }
            } else if journal.committed {
                if actual.as_ref() != Some(&change.new_hash) {
                    return Err("已提交文件内容不匹配，已保留事务材料".into());
                }
            } else if actual.is_some()
                && actual != change.old_hash
                && actual.as_ref() != Some(&change.new_hash)
            {
                return Err("安装文件内容已经改变，无法安全恢复".into());
            }
            if !journal.committed
                && !journal.rolled_back
                && actual != change.old_hash
                && change.old_hash.is_some()
            {
                let backup = staging.join("old").join(&change.relative);
                if !skip_acl {
                    super::acl::verify_recovery_acl(&backup)?;
                }
                if hash_file(&backup)? != change.old_hash {
                    return Err("事务备份无法核验".into());
                }
            }
        }
        if journal.committed && journal.changes.len() != MANAGED_FILES.len() {
            return Err("已提交事务文件清单不完整".into());
        }
        if journal.previous.is_none()
            && journal
                .changes
                .iter()
                .any(|change| change.old_hash.is_some())
        {
            return Err("新装事务包含未知旧文件，无法安全恢复".into());
        }
        let mut tx = Self {
            dest: dest.to_path_buf(),
            staging,
            journal,
            skip_acl,
            residue: prefix == PREPARING,
            commit_uncertain: false,
            step_pins: Vec::new(),
            legacy: None,
            progress_hash: None,
        };
        if tx.journal.format >= 3 && !tx.residue {
            let cp = tx.staging.join("checkpoint.json");
            if let Ok(bytes) = std::fs::read(&cp) {
                tx.progress_hash = Some(super::driver::sha256_hex(&bytes));
            }
        }
        if tx.journal.format < 3 {
            tx.attach_legacy_continuity()?;
        }
        if tx.residue {
            if tx.journal.entries_started
                || tx.journal.files_started
                || tx.journal.committed
                || tx.journal.rolled_back
                || !tx.journal.changes.is_empty()
                || !tx.journal.created_dirs.is_empty()
            {
                return Err("准备事务含有正式变更，已保留现场".into());
            }
            tx.prepare_members()?;
            return Ok(Some(tx));
        }
        if tx.journal.committed {
            tx.verify_applied()?;
        }
        if tx.journal.format >= 2 && tx.journal.files_started {
            tx.verify_manifest()?;
            for (change, expected) in tx.journal.changes.iter().zip(&tx.journal.manifest) {
                if change.relative != expected.relative || change.new_hash != expected.hash {
                    return Err("事务变更与预期载荷清单不匹配".into());
                }
            }
        }
        if !tx
            .journal
            .changes
            .iter()
            .any(|c| c.relative == "install-state.json")
        {
            let marker = tx.dest.join("install-state.json");
            if marker.exists() != tx.journal.previous.is_some()
                || (marker.exists()
                    && identity::load_state(&marker).ok().as_ref() != tx.journal.previous.as_ref())
            {
                return Err("原安装身份与事务记录不匹配".into());
            }
        }
        tx.verify_recovery()?;
        Ok(Some(tx))
    }

    pub(super) fn check_entry_owner(&self, sid: &str) -> Result<(), String> {
        if self.journal.data_sid.as_deref() != Some(sid) {
            return Err("恢复入口需要原用户，已保留材料".into());
        }
        Ok(())
    }
    pub(super) fn registration_size(&self) -> u32 {
        if self.journal.manifest.len() < 2 {
            return 0;
        }
        ((self
            .journal
            .manifest
            .iter()
            .take(2)
            .map(|f| f.len)
            .sum::<u64>()
            / 1024) as u32)
            .max(1)
    }
    pub(super) fn modern(&self) -> bool {
        self.journal.format == 4
    }
    pub(super) fn needs_snapshot(&self) -> bool {
        let active = self.journal.files_started
            || !self.journal.changes.is_empty()
            || self.journal.entries_started
            || self.journal.committed;
        if self.legacy.is_some() {
            return active;
        }
        !self.residue && active
    }
    pub(super) fn ambiguous_legacy(&self) -> bool {
        !self.modern()
            && !self.cleanup_only()
            && self.journal.changes.len() == MANAGED_FILES.len()
            && self
                .journal
                .previous
                .as_ref()
                .is_some_and(|s| s.version == self.journal.version)
    }

    pub fn committed(&self) -> bool {
        !self.commit_uncertain && self.journal.committed
    }
    pub fn commit_uncertain(&self) -> bool {
        self.commit_uncertain
    }
    pub fn committed_record_consumed(&self) -> bool {
        self.journal.committed && self.is_empty_residue()
    }
    pub(super) fn entries_started(&self) -> bool {
        self.journal.entries_started && !self.journal.rolled_back && !self.journal.entries_restored
    }
    pub(super) fn entries_completed(&self) -> bool {
        self.journal.entries_completed
    }
    pub(super) fn cleanup_only(&self) -> bool {
        self.residue || self.journal.rolled_back || self.journal.committed
    }
    pub(super) fn previous_state(&self) -> Option<&identity::InstallState> {
        self.journal.previous.as_ref()
    }
    pub fn has_pending(dest: &Path) -> Result<bool, String> {
        Ok(Self::pending_path(dest)?.is_some())
    }

    pub(super) fn start_entries(&mut self, step_count: usize) -> Result<EntryGuards, String> {
        if self.journal.format != 4 || self.journal.entries_started || self.cleanup_only() {
            return Err("系统入口步骤状态无效".into());
        }
        let mut material = self.protect_entry_material()?;
        #[cfg(test)]
        test_phase("entry-verified");
        // Create entry-state.json (ArmedNone) BEFORE moving ready.seal -> intent.seal
        // so even a crash mid-publish leaves evidence that round-4 readers reject.
        self.create_entry_state(step_count)?;
        self.move_seal("ready.seal", "intent.seal")?;
        material.push(self.pin_intent_seal()?);
        self.journal.entries_started = true;
        self.persist()?;
        #[cfg(test)]
        test_phase("entry-intent");
        self.verify_recovery()?;
        // Hold the complete current action evidence continuously: progress
        // pair + entry-state.json. The pins survive every test/observation
        // window and are only handed off inside update_entry_state.
        self.step_pins = self.pin_entry_evidence()?;
        self.verify_recovery()?;
        #[cfg(test)]
        test_phase("entry-before-write");
        Ok(EntryGuards { material, progress: Vec::new() })
    }

    pub(super) fn complete_entries(&mut self, entries: &dyn EntryObserver) -> Result<(), String> {
        if !self.journal.entries_started || self.journal.entries_completed {
            return Err("系统入口步骤状态无效".into());
        }
        entries.verify(self, EntryExpectation::Updated)?;
        if self.journal.format == 4 {
            if let Some(es) = self.load_entry_state()? {
                if es.phase != EntryStatePhase::Written
                    || es.completed_steps != es.step_count
                    || es.armed_step.is_some()
                {
                    return Err("入口动作尚未全部核实完成，拒绝标记 complete_entries".into());
                }
            }
        }
        self.journal.entries_completed = true;
        self.persist()
    }

    pub fn recovery_entries<T: serde::de::DeserializeOwned>(&self) -> Result<Option<T>, String> {
        let path = self.staging.join("entries.json");
        check_path(&path)?;
        let j = &self.journal;
        let bytes = if path_id(&path)?.is_some() {
            if !self.skip_acl {
                super::acl::verify_recovery_acl(&path)?;
            }
            if self.journal.format >= 3 {
                self.verify_owned_if_present(&path)?;
            }
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            if !self.modern() {
                if let Some(cont) = &self.legacy {
                    if let Some(entries) = &cont.witness.entries {
                        if super::driver::sha256_hex(&bytes) != entries.evidence.hash
                            || bytes.len() as u64 != entries.evidence.len
                        {
                            return Err("旧格式入口快照与兼容见证不符，已保留现场".into());
                        }
                    }
                }
            }
            bytes
        } else if self.journal.format >= 3 && self.cleaning() && (j.committed || j.rolled_back) {
            // During terminal cleanup (formats 3 and 4) entries.json is consumed
            // after retaining terminal_entries inside journal.json/checkpoint.json.
            // Recheck the terminal copy against the frozen hash.
            let Some(bytes) = &j.terminal_entries else {
                return Ok(None);
            };
            bytes.clone()
        } else if !self.modern()
            && self.cleaning()
            && (j.committed || j.rolled_back)
            && self.legacy.is_some()
        {
            // Legacy cleanup keeps the immutable witness snapshot as the
            // terminal entry credential after entries.json itself is consumed.
            let Some(entries) = self
                .legacy
                .as_ref()
                .and_then(|cont| cont.witness.entries.as_ref())
            else {
                return Ok(None);
            };
            if super::driver::sha256_hex(&entries.bytes) != entries.evidence.hash
                || entries.bytes.len() as u64 != entries.evidence.len
            {
                return Err("旧格式兼容见证中的入口快照证据不一致".into());
            }
            entries.bytes.clone()
        } else {
            return Ok(None);
        };
        if self.journal.format >= 3 && j.entries_hash.is_some() && Some(super::driver::sha256_hex(&bytes)) != j.entries_hash {
            return Err("终态或活动入口凭据与冻结摘要不符".into());
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| e.to_string())
    }

    pub(super) fn mark_entries_restored(
        &mut self,
        entries: &dyn EntryObserver,
    ) -> Result<(), String> {
        entries.verify(self, EntryExpectation::Original)?;
        self.mark_entry_restored_state()?;
        if self.journal.format < 3 {
            self.ensure_legacy_witness(true)?;
        }
        self.journal.entries_restored = true;
        self.persist()
    }

    pub fn record_created_dir(&mut self, path: &Path) -> Result<(), String> {
        let relative = path.strip_prefix(&self.dest).map_err(|e| e.to_string())?;
        self.journal.created_dirs.push(relative.to_path_buf());
        self.persist()?;
        #[cfg(test)]
        test_phase("directory-recorded");
        Ok(())
    }

    pub fn confirm_created_dir(&mut self, path: &Path) -> Result<(), String> {
        let relative = path.strip_prefix(&self.dest).map_err(|e| e.to_string())?;
        let id = path_id(path)?.ok_or("新建目录已消失")?;
        self.journal
            .directory_ids
            .insert(relative.to_path_buf(), id);
        self.persist()
    }

    fn record_owned(&mut self, path: &Path, id: ObjectId) -> Result<(), String> {
        let rel = path
            .strip_prefix(&self.staging)
            .map_err(|e| e.to_string())?;
        if path_id(path)?.as_ref() != Some(&id) {
            return Err(format!("本次创建对象已变化：{}", path.display()));
        }
        self.journal
            .owned
            .insert(rel.to_string_lossy().replace('\\', "/"), id);
        self.persist()
    }

    pub fn stage_file(&mut self, rel: &str, bytes: &[u8]) -> Result<(), String> {
        if !MANAGED_FILES.contains(&rel)
            || self.journal.files_started
            || !self.journal.changes.is_empty()
            || self.journal.manifest.iter().any(|e| e.relative == rel)
        {
            return Err("不允许的安装文件路径".into());
        }
        let staged = self.staging.join("new").join(rel);
        check_path(&staged)?;
        self.ensure_private_parent(&staged)?;
        let id = durable_write(&staged, bytes, self.skip_acl)?;
        if !self.skip_acl {
            super::acl::apply_install_tree(&staged)?;
            if self.journal.previous.is_none() {
                self.journal
                    .target_acls
                    .insert(rel.into(), super::acl::current_dacl(&staged)?);
            }
        }
        self.journal.manifest.push(ExpectedFile {
            relative: rel.into(),
            len: bytes.len() as u64,
            hash: super::driver::sha256_hex(bytes),
        });
        self.record_owned(&staged, id)
    }

    fn ensure_private_parent(&mut self, file: &Path) -> Result<(), String> {
        let parent = file.parent().ok_or("事务路径缺少父目录")?;
        let relative = parent
            .strip_prefix(&self.staging)
            .map_err(|e| e.to_string())?;
        let mut path = self.staging.clone();
        for component in relative.components() {
            path.push(component);
            check_path(&path)?;
            if !path.exists() {
                if self.skip_acl {
                    std::fs::create_dir(&path).map_err(|e| e.to_string())?;
                } else {
                    super::acl::create_new_secure_dir(&path, super::acl::recovery_sddl())?;
                }
                let id = path_id(&path)?.ok_or("本次创建目录已消失")?;
                self.record_owned(&path, id)?;
            } else if self.journal.format >= 3 {
                self.verify_owned_if_present(&path)?;
            }
            if !path.is_dir() {
                return Err(format!("事务父目录类型冲突：{}", path.display()));
            }
            if !self.skip_acl {
                super::acl::verify_recovery_acl(&path)?;
            }
        }
        Ok(())
    }

    fn verify_manifest(&self) -> Result<(), String> {
        if self.journal.manifest.len() != MANAGED_FILES.len() {
            return Err("预期安装文件清单不完整".into());
        }
        for (expected, rel) in self.journal.manifest.iter().zip(MANAGED_FILES) {
            if expected.relative != *rel
                || expected.hash.len() != 64
                || !expected.hash.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(format!("预期安装文件清单无效：{rel}"));
            }
        }
        Ok(())
    }

    fn plan_bytes(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(&serde_json::json!({
            "format": self.journal.format,
            "transactionId": self.journal.transaction_id,
            "installDir": self.journal.install_dir,
            "previous": self.journal.previous,
            "next": self.journal.next,
            "dataSid": self.journal.data_sid,
            "rootCreated": self.journal.root_created,
            "rootBeforeDacl": self.journal.root_before_dacl,
            "rootId": self.journal.root_id,
            "stagingId": self.journal.staging_id,
            "licensesBefore": self.journal.licenses_before,
            "upgradeDacl": self.journal.upgrade_dacl,
            "oldDacls": self.journal.old_dacls,
            "before": self.journal.before,
            "manifest": self.journal.manifest,
            "entriesHash": self.journal.entries_hash,
        }))
        .map_err(|e| e.to_string())
    }

    fn verify_expected(&self, root: &Path, index: usize) -> Result<(), String> {
        let expected = &self.journal.manifest[index];
        let path = root.join(&expected.relative);
        if hash_file(&path)?.as_ref() != Some(&expected.hash)
            || std::fs::metadata(&path).map_err(|e| e.to_string())?.len() != expected.len
        {
            return Err(format!("安装载荷缺失或内容不符：{}", expected.relative));
        }
        if expected.relative == "install-state.json"
            && identity::load_state(&path)?
                != *self.journal.next.as_ref().ok_or("缺少预期安装身份")?
        {
            return Err("install-state.json 与预期安装身份不符".into());
        }
        Ok(())
    }

    fn verify_applied(&self) -> Result<(), String> {
        if self.modern() && !self.skip_acl {
            for rel in [".", "licenses"]
                .into_iter()
                .chain(MANAGED_FILES.iter().copied())
            {
                if self.journal.previous.is_some() && rel != "licenses" {
                    continue;
                }
                let path = if rel == "." {
                    self.dest.clone()
                } else {
                    self.dest.join(rel)
                };
                if self.journal.target_acls.get(rel) != Some(&super::acl::current_dacl(&path)?) {
                    return Err(format!("正式目标权限改变：{rel}"));
                }
            }
        }
        if self.journal.changes.len() != MANAGED_FILES.len() {
            return Err("实际安装文件清单不完整".into());
        }
        if self.journal.format >= 2 {
            self.verify_manifest()?;
        }
        for (index, (change, rel)) in self.journal.changes.iter().zip(MANAGED_FILES).enumerate() {
            if change.relative != *rel
                || hash_file(&self.dest.join(rel))?.as_ref() != Some(&change.new_hash)
            {
                return Err(format!("实际安装文件内容不符：{rel}"));
            }
            if self.journal.format >= 2 {
                self.verify_expected(&self.dest, index)?;
            }
            if self.journal.format >= 3
                && path_id(&self.dest.join(rel))?.as_ref()
                    != self.journal.owned.get(&format!("new/{rel}"))
            {
                return Err(format!("新版目标对象归属不符：{rel}"));
            }
            if self.journal.format >= 3 {
                self.verify_old_dacl(&self.dest.join(rel), index)?;
            }
        }
        if identity::load_state(&self.dest.join("install-state.json"))?
            != *self.journal.next.as_ref().ok_or("缺少预期安装身份")?
        {
            return Err("实际安装身份不符".into());
        }
        Ok(())
    }

    /// Apply files, with identity last. The recovery copies remain until all
    /// registration steps have succeeded and finish() marks the commit.
    pub fn commit(&mut self) -> Result<(), String> {
        #[cfg(test)]
        BEFORE_COMMIT.with(|hook| {
            if let Some(hook) = hook.borrow_mut().take() {
                hook(&self.staging);
            }
        });
        if self.journal.files_started || !self.journal.changes.is_empty() || self.cleanup_only() {
            return Err("事务已应用或已结束".into());
        }
        // Bare unit fixtures model an explicitly empty external backend.
        #[cfg(test)]
        if self.skip_acl && self.journal.entries_hash.is_none() {
            self.save_entries(&Vec::<String>::new())?;
        }
        if self.journal.entries_hash.is_none() {
            return Err("未冻结系统入口，无法应用安装文件".into());
        }
        self.verify_manifest()?;
        self.verify_staging_tree()?;
        for (index, rel) in MANAGED_FILES.iter().enumerate() {
            self.verify_expected(&self.staging.join("new"), index)?;
            if evidence(&self.dest.join(rel))? != self.journal.before[index] {
                return Err(format!(
                    "预检后安装目标已经改变：{rel}；缺少的旧文件不能凭空恢复"
                ));
            }
            self.verify_old_dacl(&self.dest.join(rel), index)?;
        }
        if self.journal.previous.is_some()
            && identity::load_state(&self.dest.join("install-state.json"))
                .ok()
                .as_ref()
                != self.journal.previous.as_ref()
        {
            return Err("原 install-state.json 在预检后改变".into());
        }
        for rel in MANAGED_FILES {
            self.ensure_private_parent(&self.staging.join("undo").join(rel))?;
        }
        let plan = self.staging.join("plan.json");
        let plan_id = durable_write(&plan, &self.plan_bytes()?, self.skip_acl)?;
        self.record_owned(&plan, plan_id)?;
        self.create_seal("ready.seal")?;
        self.journal.files_started = true;
        self.persist()?;
        for (index, rel) in MANAGED_FILES.iter().enumerate() {
            let from = self.staging.join("new").join(rel);
            self.verify_expected(&self.staging.join("new"), index)?;
            let new_hash = self.journal.manifest[index].hash.clone();
            let to = self.dest.join(rel);
            let old = self.journal.before[index].clone();
            let old_hash = old.as_ref().map(|file| file.hash.clone());
            if evidence(&to)? != old {
                return Err(format!("预检后安装目标已经改变：{rel}"));
            }
            if let Some(parent) = to.parent() {
                if !parent.exists() {
                    self.record_created_dir(parent)?;
                    if self.skip_acl {
                        std::fs::create_dir(parent).map_err(|e| e.to_string())?;
                    } else {
                        super::acl::create_new_secure_dir(
                            parent,
                            &super::acl::install_tree_sddl(),
                        )?;
                    }
                    if !self.skip_acl && parent == self.dest.join("licenses") {
                        self.journal
                            .target_acls
                            .insert("licenses".into(), super::acl::current_dacl(parent)?);
                    }
                    self.confirm_created_dir(parent)?;
                }
            }
            if old_hash.is_some() {
                let bak = self.staging.join("old").join(rel);
                check_path(&bak)?;
                self.ensure_private_parent(&bak)?;
                let id = durable_write(
                    &bak,
                    &std::fs::read(&to).map_err(|e| e.to_string())?,
                    self.skip_acl,
                )?;
                if !self.skip_acl {
                    super::acl::verify_recovery_acl(&bak)?;
                }
                if hash_file(&bak)? != old_hash {
                    return Err("备份内容已变化，已停止安装".into());
                }
                self.record_owned(&bak, id)?;
                #[cfg(test)]
                test_phase(&format!("backup-complete-{rel}"));
            }
            self.journal.changes.push(Change {
                relative: (*rel).into(),
                old_hash: old_hash.clone(),
                new_hash,
            });
            self.persist()?;
            if hash_file(&to)? != old_hash {
                return Err("安装目标已变化，已停止安装".into());
            }
            #[cfg(test)]
            BEFORE_REPLACE.with(|hook| {
                if let Some(hook) = hook.borrow().as_ref() {
                    hook(&self.staging, rel);
                }
            });
            self.verify_expected(&self.staging.join("new"), index)?;
            // Reserve a private, no-overwrite destination for the actual
            // object removed from the install tree. Keep the separate copy.
            let displaced = self.staging.join("swap").join(rel);
            let mut post_move_dacl: Option<String> = None;
            if old.is_some() {
                self.ensure_private_parent(&displaced)?;
                if !self.skip_acl {
                    self.verify_old_dacl(&to, index)?;
                    let dacl = self.journal.old_dacls[index]
                        .as_deref()
                        .ok_or("原目标 DACL 缺失")?;
                    if super::acl::is_protected_dacl(dacl) {
                        super::acl::apply_sddl(&from, dacl)?;
                    } else {
                        // Unprotected/inheriting DACLs (e.g. 0.4.1 licenses/* with
                        // D:AI(A;ID;...)) must be applied after moving `from` into
                        // its real target parent; applying while inside staging/new
                        // recomputes inheritance from the SY+BA-only recovery parent
                        // and strips BU read access. In transit `from` keeps the safe
                        // protected install_tree_sddl() applied during stage_file().
                        post_move_dacl = Some(dacl.to_string());
                    }
                }
            }
            #[cfg(test)]
            test_phase(&format!("before-replace-{rel}"));
            if evidence(&to)? != old {
                return Err(format!("替换前安装目标已经改变：{rel}"));
            }
            self.verify_owned_if_present(&from)?;
            #[cfg(test)]
            test_phase(&format!("after-target-check-{rel}"));
            if old.is_some() {
                move_unoccupied(&to, &displaced)
                    .map_err(|e| format!("保全实际旧目标 {rel} 失败：{e}"))?;
                if evidence(&displaced)? != old {
                    let _ = move_unoccupied(&displaced, &to);
                    return Err(format!(
                        "实际换出的对象已变化：{rel}，请核查原处或事务 swap 目录"
                    ));
                }
                self.verify_old_dacl(&displaced, index)?;
            }
            move_unoccupied(&from, &to).map_err(|e| format!("提交 {rel} 失败：{e}"))?;
            if let Some(dacl) = post_move_dacl {
                let expected_id = self
                    .journal
                    .owned
                    .get(&format!("new/{rel}"))
                    .ok_or_else(|| format!("缺少新版目标归属记录：{rel}"))?;
                let _pin = pin_for_dacl_update(&to, expected_id)?;
                super::acl::apply_sddl(&to, &dacl)?;
                self.verify_old_dacl(&to, index)?;
            }
            #[cfg(test)]
            test_phase(&format!("after-replace-{rel}"));
        }
        self.verify_applied()
    }

    pub(super) fn finish(&mut self, entries: &dyn EntryObserver) -> Result<(), String> {
        if self.cleanup_only() || !self.journal.entries_started || !self.journal.entries_completed {
            return Err("事务尚未完成入口步骤或已结束".into());
        }
        self.verify_applied()?;
        self.verify_recovery()?;
        let _guards = self.protect_entry_material()?;
        let _link_pins = entries.pin_links(self)?;
        self.retain_entries()?;
        #[cfg(test)]
        test_phase("before-final-mark");
        // R4-A: Freshly re-read actual registry + links right before the sole
        // commit point (intent.seal -> committed.seal). A conflict here leaves
        // intent.seal untouched and commit_uncertain=false.
        entries.verify(self, EntryExpectation::Updated)?;
        // The only commit point is publication of the independent seal.
        // On any error from here the caller must reopen the entire disk state.
        self.commit_uncertain = true;
        self.move_seal("intent.seal", "committed.seal")?;
        #[cfg(test)]
        test_phase("decision-renamed");
        self.journal.committed = true;
        self.persist()?;
        self.verify_recovery()?;
        // If entries drifted during decision-renamed -> persist, stay uncertain
        // (committed.seal is already published; never roll back).
        entries.verify(self, EntryExpectation::Updated)?;
        self.commit_uncertain = false;
        #[cfg(test)]
        test_phase("final-mark");
        Ok(())
    }

    /// Restore only bytes that still match this transaction's recorded change.
    /// A failed rollback leaves the journal and all old copies for recovery.
    pub(super) fn rollback(&mut self, entries: &dyn EntryObserver) -> Result<(), String> {
        self.step_pins.clear();
        if self.journal.committed {
            return Err("事务已提交，不能回滚".into());
        }
        if self.commit_uncertain {
            return Err("提交状态无法确认，已保留恢复材料".into());
        }
        if self.residue || self.journal.rolled_back {
            return self.cleanup(entries);
        }
        if self.journal.format < 3 {
            self.ensure_legacy_witness(true)?;
        }
        self.rollback_files()?;
        if let Some(sddl) = &self.journal.root_before_dacl {
            check_path(&self.dest)?;
            super::acl::apply_sddl(&self.dest, sddl)?;
            if super::acl::current_dacl(&self.dest)? != *sddl {
                return Err("恢复原安装目录权限后核验失败，已保留材料".into());
            }
        }
        if self.journal.format >= 3 {
            self.verify_recovery()?;
            if self.journal.entries_hash.is_some() && self.journal.terminal_entries.is_none() {
                self.retain_entries()?;
            }
        }
        if self.journal.format == 4 {
            if let Some(from) = self.seal_name() {
                self.move_seal(from, "rolled.seal")?;
            } else {
                self.create_seal("rolled.seal")?;
            }
        }
        self.journal.rolled_back = true;
        self.persist()?;
        #[cfg(test)]
        test_phase("rollback-marked");
        self.cleanup(entries)
    }

    pub(super) fn rollback_files(&mut self) -> Result<(), String> {
        if self.journal.committed {
            return Err("事务已提交，不能回滚".into());
        }
        if self.journal.rolled_back || self.residue {
            return Ok(());
        }
        self.verify_recovery()?;
        if self.journal.format >= 3 {
            let plan = self.build_rollback_plan()?;
            let _dir_pins = self.pin_rollback_dirs(&plan)?;
            self.rollback_frozen_files(&plan)?;
        } else {
            self.rollback_legacy_files()?;
        }
        for relative in self.journal.created_dirs.iter().rev() {
            let path = self.dest.join(relative);
            check_path(&path)?;
            if self.journal.format >= 3 {
                if let Some(id) = path_id(&path)? {
                    if self.journal.directory_ids.get(relative) != Some(&id) {
                        return Err(format!("新建目录归属不能核验，已保留：{}", path.display()));
                    }
                    if self.journal.previous.is_some()
                        && std::fs::read_dir(&path)
                            .map_err(|e| e.to_string())?
                            .next()
                            .is_some()
                    {
                        continue;
                    }
                    delete_verified(&path, Some(&id), None, true)?;
                }
                continue;
            }
            match std::fs::remove_dir(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                // On upgrade, new user data is allowed to survive recovery.
                // For a failed fresh install, an occupied root cannot be
                // treated as retryable with no recovery record remaining.
                Err(error)
                    if error.kind() == std::io::ErrorKind::DirectoryNotEmpty
                        && self.journal.previous.is_some() => {}
                Err(error) => {
                    return Err(format!(
                        "无法恢复新建目录 {}：{error}；已保留事务材料",
                        path.display()
                    ))
                }
            }
        }
        Ok(())
    }

    fn rollback_frozen_files(&self, plan: &RollbackPlan) -> Result<(), String> {
        for (index, rel) in MANAGED_FILES.iter().enumerate().rev() {
            let target = self.dest.join(rel);
            let old = &self.journal.before[index];
            match plan.items[index] {
                RollbackItemState::NotApplied | RollbackItemState::Restored => continue,
                RollbackItemState::AppliedNew => {
                    let actual = evidence(&target)?.ok_or_else(|| format!("恢复前目标已消失：{rel}"))?;
                    if self.journal.owned.get(&format!("new/{rel}")) != Some(&actual.id)
                        || self
                            .journal
                            .manifest
                            .get(index)
                            .is_none_or(|file| file.hash != actual.hash || file.len != actual.len)
                    {
                        return Err(format!("恢复前目标已被其他对象改变：{rel}"));
                    }
                    let undo = self.staging.join("undo").join(rel);
                    let undo_parent = if rel.starts_with("licenses/") {
                        "undo/licenses"
                    } else {
                        "undo"
                    };
                    let _ = self.require_owned_dir(undo_parent)?;
                    #[cfg(test)]
                    test_phase(&format!("rollback-before-move-{rel}"));
                    move_unoccupied(&target, &undo)
                        .map_err(|e| format!("保全待恢复目标 {rel}：{e}"))?;
                    if evidence(&undo)?.as_ref() != Some(&actual) {
                        let _ = move_unoccupied(&undo, &target);
                        return Err(format!("恢复时目标已改变：{rel}，已保留材料"));
                    }
                }
                RollbackItemState::DisplacedOnly | RollbackItemState::UndoStaged => {}
            }
            if old.is_some() {
                let displaced = self.staging.join("swap").join(rel);
                if &evidence(&displaced)? != old {
                    return Err(format!("缺少可核验的实际旧对象：{rel}"));
                }
                move_unoccupied(&displaced, &target)
                    .map_err(|e| format!("恢复 {rel} 失败：{e}"))?;
            }
            #[cfg(test)]
            test_phase(&format!("rollback-after-{rel}"));
        }
        for (index, rel) in MANAGED_FILES.iter().enumerate() {
            if evidence(&self.dest.join(rel))? != self.journal.before[index] {
                return Err(format!("恢复后前态不一致：{rel}"));
            }
            if self.journal.before[index].is_some() {
                self.verify_old_dacl(&self.dest.join(rel), index)?;
            }
        }
        Ok(())
    }

    fn verify_owned_if_present(&self, path: &Path) -> Result<(), String> {
        let relative = path
            .strip_prefix(&self.staging)
            .map_err(|e| e.to_string())?;
        let key = relative.to_string_lossy().replace('\\', "/");
        let Some(id) = path_id(path)? else {
            return Ok(());
        };
        if self.journal.owned.get(&key) != Some(&id) {
            return Err(format!("事务对象归属不明，已保留：{}", path.display()));
        }
        Ok(())
    }

    fn verify_old_dacl(&self, path: &Path, index: usize) -> Result<(), String> {
        if !self.skip_acl {
            if let Some(expected) = self
                .journal
                .old_dacls
                .get(index)
                .and_then(|value| value.as_ref())
            {
                if super::acl::current_dacl(path)? != *expected {
                    return Err(format!("安装文件权限已变化，已保留：{}", path.display()));
                }
            }
        }
        Ok(())
    }

    fn cleanup_member(&self, folder: &str, rel: &str, index: usize) -> Result<(), String> {
        let path = self.staging.join(folder).join(rel);
        if self.journal.format < 3 {
            return Err("旧格式成员必须经由 LegacyInventory 严格句柄删除".into());
        }
        let old = self.journal.before.get(index).and_then(|old| old.as_ref());
        let key = format!("{folder}/{rel}");
        let (id, hash) = match folder {
            "swap" => (old.map(|file| &file.id), old.map(|file| file.hash.as_str())),
            "undo" => (
                self.journal.owned.get(&format!("new/{rel}")),
                self.journal
                    .manifest
                    .get(index)
                    .map(|file| file.hash.as_str()),
            ),
            "old" => (
                self.journal.owned.get(&key),
                old.map(|file| file.hash.as_str()),
            ),
            _ => (self.journal.owned.get(&key), None),
        };
        if !self.skip_acl && folder == "old" && path.exists() {
            super::acl::verify_recovery_acl(&path)?;
        }
        delete_verified(&path, id, hash, false)
    }

    /// Validate all paths before any compensation (including system entries).
    pub fn verify_recovery(&self) -> Result<(), String> {
        if self.residue {
            return Ok(());
        }
        if self.journal.format < 3 {
            if let Some(cont) = &self.legacy {
                self.verify_legacy_continuity(cont)?;
                if !self.journal.rolled_back && !self.journal.committed {
                    for relative in &self.journal.created_dirs {
                        if self.dest.join(relative).exists() {
                            return Err(format!(
                                "旧格式事务无法核验新建目录归属：{}",
                                relative.display()
                            ));
                        }
                    }
                }
                return Ok(());
            }
        }
        self.verify_staging_tree()?;
        if self.journal.format < 3 {
            // Legacy records lack a frozen baseline. Unrecorded targets must
            // still have their unconsumed staged source; an unrecorded backup
            // or missing source can mean that a valid older journal was loaded.
            // A real R2 upgrade records each change just before replacing it,
            // so an interrupted upgrade can legitimately carry a prefix of
            // changes with the complete staged manifest. Such an active (or
            // already rolled back) format-2 record may freeze the unrecorded
            // targets as unchanged during rollback only when every unrecorded
            // target still exists. A target whose old bytes equal the planned
            // new bytes is indistinguishable but byte-identical either way.
            let legacy_partial_upgrade = self.journal.format == 2
                && self.journal.previous.is_some()
                && self.journal.files_started
                && !self.journal.committed
                && self.journal.manifest.len() == MANAGED_FILES.len()
                && self
                    .journal
                    .manifest
                    .iter()
                    .zip(MANAGED_FILES)
                    .all(|(m, rel)| {
                        m.relative == *rel
                            && m.hash.len() == 64
                            && m.hash.bytes().all(|b| b.is_ascii_hexdigit())
                    });
            for rel in MANAGED_FILES {
                if self.journal.changes.iter().any(|c| c.relative == *rel) {
                    continue;
                }
                let actual = hash_file(&self.dest.join(rel))?;
                if self.journal.previous.is_some()
                    && (self.journal.files_started || !self.journal.changes.is_empty())
                {
                    if !legacy_partial_upgrade || actual.is_none() {
                        return Err(format!(
                            "旧格式升级缺少未记录目标的原始摘要：{rel}；无法证明整棵旧安装树"
                        ));
                    }
                }
                if self.journal.previous.is_some() != actual.is_some()
                    || ((self.journal.files_started || !self.journal.changes.is_empty())
                        && hash_file(&self.staging.join("new").join(rel))?.is_none())
                {
                    return Err(format!("旧格式事务无法解释未记录的目标：{rel}"));
                }
            }
            if !self.skip_acl
                && self.journal.entries_started
                && !self.journal.rolled_back
                && !self.journal.entries_restored
                && !self
                    .staging
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(CLEANING))
                && !self.staging.join("entries.json").is_file()
            {
                return Err("旧格式活动事务缺少系统入口恢复副本".into());
            }
            if !self.journal.rolled_back && !self.journal.committed {
                for relative in &self.journal.created_dirs {
                    if self.dest.join(relative).exists() {
                        return Err(format!(
                            "旧格式事务无法核验新建目录归属：{}",
                            relative.display()
                        ));
                    }
                }
            }
            return Ok(());
        }
        if self.journal.before.len() != MANAGED_FILES.len()
            || self.journal.old_dacls.len() != MANAGED_FILES.len()
            || self
                .journal
                .before
                .iter()
                .any(|old| old.is_some() != self.journal.previous.is_some())
        {
            return Err("事务完整前态缺失或不匹配".into());
        }
        if path_id(&self.staging)? != self.journal.staging_id {
            return Err("事务目录对象已变化，已保留材料".into());
        }
        if path_id(&self.dest)? != self.journal.root_id
            || (self.journal.licenses_before.is_some()
                && path_id(&self.dest.join("licenses"))? != self.journal.licenses_before)
        {
            return Err("安装根或原许可目录对象已变更，已保留材料".into());
        }
        if let Some(dacl) = &self.journal.upgrade_dacl {
            if super::acl::current_dacl(&self.dest)? != *dacl {
                return Err("原安装目录权限已变更，已保留材料".into());
            }
        }
        for relative in &self.journal.created_dirs {
            let path = self.dest.join(relative);
            if let Some(id) = path_id(&path)? {
                if self.journal.directory_ids.get(relative) != Some(&id) {
                    return Err(format!("新建目录归属不能核验，已保留：{}", path.display()));
                }
            }
        }
        if self.modern()
            && !self.skip_acl
            && self.journal.previous.is_some()
            && self.journal.target_acls.get("licenses")
                != Some(&super::acl::current_dacl(&self.dest.join("licenses"))?)
        {
            return Err("原许可目录权限改变，已保留事务".into());
        }
        if self.journal.previous.is_none() && !self.journal.committed {
            // A fresh install began in an empty root. Do not consume the
            // recovery record if unrelated data appeared in that root or in
            // one of the directories this transaction planned to create.
            let mut dirs = vec![PathBuf::new()];
            dirs.extend(self.journal.created_dirs.iter().cloned());
            for dir in dirs {
                let full = self.dest.join(&dir);
                if !full.exists() {
                    continue;
                }
                for entry in std::fs::read_dir(&full).map_err(|e| e.to_string())? {
                    let entry = entry.map_err(|e| e.to_string())?;
                    let relative = dir.join(entry.file_name());
                    if entry.path() == self.staging
                        || self.journal.created_dirs.contains(&relative)
                        || MANAGED_FILES.iter().any(|rel| Path::new(rel) == relative)
                    {
                        continue;
                    }
                    return Err(format!(
                        "新装目录出现非事务对象，已保留：{}",
                        entry.path().display()
                    ));
                }
            }
        }
        let primary = self.staging.join("journal.json");
        let checkpoint = self.staging.join("checkpoint.json");
        let disk = std::fs::read(&checkpoint).map_err(|e| format!("缺少阶段凭据：{e}"))?;
        if primary.exists() && std::fs::read(&primary).map_err(|e| e.to_string())? != disk {
            return Err("事务日志与阶段凭据冲突，已保留材料".into());
        }
        if serde_json::from_slice::<Journal>(&disk).map_err(|e| e.to_string())? != self.journal {
            return Err("内存事务阶段与已同步记录不一致，已保留材料".into());
        }
        if !self.skip_acl {
            super::acl::verify_recovery_acl(&self.staging)?;
            super::acl::verify_recovery_acl(&checkpoint)?;
            if primary.exists() {
                super::acl::verify_recovery_acl(&primary)?;
            }
        }
        if self.journal.entries_started
            && !self.journal.entries_restored
            && !self.journal.rolled_back
            && !self
                .staging
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(CLEANING))
            && (self.journal.entries_hash.is_some() || !self.skip_acl)
            && hash_file(&self.staging.join("entries.json"))? != self.journal.entries_hash
        {
            return Err("缺少可核验的系统入口恢复副本".into());
        }
        for (i, rel) in MANAGED_FILES.iter().enumerate() {
            let old = &self.journal.before[i];
            let target = evidence(&self.dest.join(rel))?;
            let change = self.journal.changes.get(i);
            if let Some(change) = change {
                if change.relative != *rel
                    || change.old_hash.as_ref() != old.as_ref().map(|f| &f.hash)
                {
                    return Err(format!("事务变更与冻结前态不符：{rel}"));
                }
            }
            if self.journal.committed {
                continue; // verify_applied validates every committed target.
            }
            if &target == old {
                if target.is_some() {
                    self.verify_old_dacl(&self.dest.join(rel), i)?;
                }
                continue;
            }
            if self.journal.rolled_back || change.is_none() {
                return Err(format!("未记录或已恢复的目标发生变化：{rel}；请保留现场"));
            }
            if let Some(target) = &target {
                if self.journal.owned.get(&format!("new/{rel}")) != Some(&target.id)
                    || self
                        .journal
                        .manifest
                        .get(i)
                        .is_none_or(|file| file.hash != target.hash || file.len != target.len)
                {
                    return Err(format!("目标已被其他对象改变：{rel}；已停止恢复"));
                }
            }
            if old.is_some()
                && (&evidence(&self.staging.join("swap").join(rel))? != old
                    || hash_file(&self.staging.join("old").join(rel))?.as_ref()
                        != old.as_ref().map(|file| &file.hash))
            {
                return Err(format!(
                    "实际旧对象或预备副本不能共同核验：{rel}；请保留现有材料"
                ));
            }
        }
        Ok(())
    }

    /// Path whitelist and object ownership are independent: a failed exclusive
    /// create never grants permission to consume an existing object.
    fn verify_staging_tree(&self) -> Result<(), String> {
        if self.journal.format < 3 {
            if let Some(cont) = &self.legacy {
                return self.verify_legacy_continuity(cont);
            }
        }
        let mut allowed = vec!["journal.json".to_string()];
        let folders = if self.journal.format >= 3 {
            if self.journal.format == 4 {
                allowed.extend(lifecycle::SEALS.map(str::to_string));
                allowed.push(lifecycle::ENTRY_STATE_FILE.into());
            }
            allowed.extend([
                "journal.next".into(),
                "entries.json".into(),
                "checkpoint.json".into(),
                "plan.json".into(),
            ]);
            &["new", "old", "swap", "undo"][..]
        } else if self.journal.files_started || self.journal.format == 0 {
            if self.journal.entries_started
                || self.journal.files_started
                || self.journal.entries_hash.is_some()
            {
                allowed.push("entries.json".into());
            }
            if self.staging.join("journal.next").exists() && !self.residue {
                return Err("旧格式事务含未确认的日志临时文件，已保留".into());
            }
            if self.staging.join("restore.tmp").exists() {
                return Err("旧格式事务含未确认的恢复临时文件，已保留".into());
            }
            &["new", "old"][..]
        } else {
            if self.journal.entries_started || self.journal.entries_hash.is_some() {
                allowed.push("entries.json".into());
            }
            if self.staging.join("journal.next").exists() && !self.residue {
                return Err("旧格式事务含未确认的日志临时文件，已保留".into());
            }
            if self.staging.join("restore.tmp").exists() {
                return Err("旧格式事务含未确认的恢复临时文件，已保留".into());
            }
            &["new"][..]
        };
        for folder in folders {
            for rel in MANAGED_FILES {
                allowed.push(format!("{folder}/{rel}"));
            }
        }
        check_tree(
            &self.staging,
            &allowed.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
        if self.journal.format >= 3 {
            if self.staging.join("journal.next").exists()
                || self.staging.join("checkpoint.next").exists()
            {
                return Err("存在未确认的日志临时对象，已保留".into());
            }
            if let Some(bytes) = &self.journal.terminal_entries {
                if !(self.journal.committed || self.journal.rolled_back)
                    || Some(super::driver::sha256_hex(bytes)) != self.journal.entries_hash
                {
                    return Err("终态入口凭据与计划不一致".into());
                }
            }
            self.verify_phase()?;
            let entries = self.staging.join("entries.json");
            self.verify_owned_if_present(&self.staging.join("journal.json"))?;
            self.verify_owned_if_present(&self.staging.join("checkpoint.json"))?;
            self.verify_owned_if_present(&entries)?;
            if entries.exists() && !self.skip_acl {
                super::acl::verify_recovery_acl(&entries)?;
            }
            if entries.exists() && hash_file(&entries)? != self.journal.entries_hash {
                return Err("系统入口备份内容变化，已保留".into());
            }
            let plan = self.staging.join("plan.json");
            self.verify_owned_if_present(&plan)?;
            if plan.exists() {
                if !self.skip_acl {
                    super::acl::verify_recovery_acl(&plan)?;
                }
                if std::fs::read(&plan).map_err(|e| e.to_string())? != self.plan_bytes()? {
                    return Err("事务不可变清单与记录冲突，已保留".into());
                }
            } else if self.journal.files_started
                && !self
                    .staging
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(CLEANING))
            {
                return Err("事务缺少不可变文件清单，已保留材料".into());
            }
            for folder in folders {
                let dir = self.staging.join(folder);
                self.verify_owned_if_present(&dir)?;
                self.verify_owned_if_present(&dir.join("licenses"))?;
                if !self.skip_acl {
                    for path in [&dir, &dir.join("licenses")] {
                        if path.exists() {
                            super::acl::verify_recovery_acl(path)?;
                        }
                    }
                }
                for (i, rel) in MANAGED_FILES.iter().enumerate() {
                    let path = dir.join(rel);
                    if !path.exists() {
                        continue;
                    }
                    match *folder {
                        "swap" => {
                            if self.journal.changes.get(i).is_none()
                                || evidence(&path)? != self.journal.before.get(i).cloned().flatten()
                            {
                                return Err(format!("实际换出对象无法核验：{rel}"));
                            }
                            self.verify_old_dacl(&path, i)?;
                        }
                        "undo" => {
                            let actual = evidence(&path)?.ok_or("恢复对象已消失")?;
                            if self.journal.changes.get(i).is_none()
                                || self.journal.owned.get(&format!("new/{rel}")) != Some(&actual.id)
                                || self
                                    .journal
                                    .manifest
                                    .get(i)
                                    .is_none_or(|f| f.hash != actual.hash)
                            {
                                return Err(format!("逆向换出对象无法核验：{rel}"));
                            }
                        }
                        _ => {
                            self.verify_owned_if_present(&path)?;
                            if *folder == "old"
                                && hash_file(&path)?.as_ref()
                                    != self
                                        .journal
                                        .before
                                        .get(i)
                                        .and_then(|old| old.as_ref())
                                        .map(|file| &file.hash)
                            {
                                return Err(format!("原文件备份内容变化：{rel}"));
                            }
                        }
                    }
                    if !self.skip_acl && *folder == "old" {
                        super::acl::verify_recovery_acl(&path)?;
                    }
                }
            }
        } else {
            for rel in MANAGED_FILES {
                let staged = self.staging.join("new").join(rel);
                if let Some(hash) = hash_file(&staged)? {
                    let expected = self
                        .journal
                        .manifest
                        .iter()
                        .find(|file| file.relative == *rel)
                        .map(|file| &file.hash)
                        .or_else(|| {
                            self.journal
                                .changes
                                .iter()
                                .find(|change| change.relative == *rel)
                                .map(|change| &change.new_hash)
                        });
                    if expected != Some(&hash) {
                        return Err(format!("旧格式事务含无法核验的暂存对象：{rel}，已保留"));
                    }
                }
                let backup = self.staging.join("old").join(rel);
                if let Some(hash) = hash_file(&backup)? {
                    if !self
                        .journal
                        .changes
                        .iter()
                        .any(|c| c.relative == *rel && c.old_hash.as_ref() == Some(&hash))
                    {
                        return Err(format!("旧格式事务含未记录的备份：{rel}，已保留"));
                    }
                }
            }
            if path_id(&self.staging.join("journal.next"))?.is_some() {
                return Err("旧格式日志临时文件归属不明，已保留".into());
            }
            if self.staging.join("restore.tmp").exists() {
                return Err("旧格式事务含未确认的恢复临时文件，已保留".into());
            }
        }
        Ok(())
    }

    pub(super) fn cleanup(&mut self, entries: &dyn EntryObserver) -> Result<(), String> {
        self.step_pins.clear();
        if !self.cleanup_only() {
            return Err("事务尚未提交或恢复".into());
        }
        if self.residue {
            if self
                .staging
                .file_name()
                .is_some_and(|s| s.to_string_lossy().starts_with(PREPARING))
            {
                return self.discard_preparation();
            }
            if self.journal.format < 3 {
                if let Some(cont) = self.legacy.clone() {
                    check_tree(&self.staging, &[LEGACY_WITNESS_FILE])?;
                    let wpath = self.staging.join(LEGACY_WITNESS_FILE);
                    let guards = self.protect_sole_witness_targets(&cont)?;
                    let link_pins = entries.pin_links(self)?;
                    let ev = evidence(&wpath)?.ok_or("旧格式兼容见证已缺失，已保留现场")?;
                    if ev != cont.witness_ev {
                        return Err("旧格式兼容见证证据变化，已保留现场".into());
                    }
                    if !self.skip_acl {
                        super::acl::verify_recovery_acl(&wpath)?;
                    }
                    lifecycle::verify_sole_witness_disk(
                        &self.dest,
                        &self.staging,
                        &cont.witness,
                        self.journal.committed,
                    )?;
                    entries.verify(self, EntryExpectation::Terminal)?;
                    #[cfg(test)]
                    test_phase("cleanup-before-witness-removed");
                    let result = delete_verified_strict(
                        &wpath,
                        Some(&cont.witness_ev.id),
                        Some(&cont.witness_ev.hash),
                        false,
                        true,
                    )
                    .and_then(|_| check_tree(&self.staging, &[]))
                    .and_then(|_| {
                        delete_verified_strict(
                            &self.staging,
                            Some(&cont.witness.staging_id),
                            None,
                            true,
                            true,
                        )
                    });
                    drop(link_pins);
                    drop(guards);
                    return result;
                }
            }
            check_tree(&self.staging, &["journal.json"])?;
            if self.journal.format == 0 {
                let staging_id = path_id(&self.staging)?.ok_or("旧空事务目录已消失")?;
                let file = self.staging.join("journal.json");
                let saved = evidence(&file)?.ok_or("旧空事务记录已消失")?;
                if serde_json::from_slice::<Journal>(
                    &std::fs::read(&file).map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?
                    != self.journal
                {
                    return Err("旧空事务记录已更改".into());
                }
                #[cfg(test)]
                test_phase("cleanup-before-last");
                check_tree(&self.staging, &["journal.json"])?;
                delete_verified_strict(&file, Some(&saved.id), Some(&saved.hash), false, true)?;
                check_tree(&self.staging, &[])?;
                return delete_verified_strict(&self.staging, Some(&staging_id), None, true, true);
            }
            entries.verify(self, EntryExpectation::EmptyResidue)?;
            check_tree(&self.staging, &[])?;
            return delete_verified_strict(
                &self.staging,
                self.journal.staging_id.as_ref(),
                None,
                true,
                true,
            );
        }
        let link_pins = entries.pin_links(self)?;
        if self.journal.format < 3 {
            self.ensure_legacy_witness(false)?;
            if self.journal.legacy_witness.is_none() {
                self.persist_legacy()?;
            }
            self.verify_recovery()?;
            entries.verify(self, EntryExpectation::Terminal)?;
            let cont = self.legacy.clone().ok_or("缺少旧格式兼容见证")?;
            let guards = self.protect_sole_witness_targets(&cont)?;
            let inv = self.legacy_inventory_from_witness(&cont)?;
            let prefix = if self.journal.committed {
                CLEANING_COMMITTED
            } else {
                CLEANING_ROLLED_BACK
            };
            let cleaning = self
                .dest
                .join(format!("{prefix}{}", self.journal.transaction_id));
            if self.staging != cleaning {
                move_unoccupied_cleanup(&self.staging, &cleaning)
                    .map_err(|e| format!("事务已结束，清理待重试：{e}"))?;
                self.staging = cleaning;
                #[cfg(test)]
                test_phase("cleanup-renamed");
            }
            let mut consumed_files = std::collections::BTreeSet::new();
            let mut consumed_dirs = std::collections::BTreeSet::new();
            self.verify_legacy_remaining(&inv, &consumed_files, &consumed_dirs)?;
            entries.verify(self, EntryExpectation::Terminal)?;
            for folder in ["new", "old", "swap", "undo"] {
                self.verify_legacy_remaining(&inv, &consumed_files, &consumed_dirs)?;
                entries.verify(self, EntryExpectation::Terminal)?;
                for rel in MANAGED_FILES {
                    let key = format!("{folder}/{rel}");
                    if inv.files.contains_key(&key) {
                        self.verify_legacy_remaining(&inv, &consumed_files, &consumed_dirs)?;
                        let path = self.staging.join(&key);
                        if path_id(&path)?.is_some() {
                            let (id, hash) = inv.files.get(&key).ok_or("旧格式清理清单缺失")?;
                            delete_verified_strict(&path, Some(id), Some(hash), false, true)?;
                        }
                        consumed_files.insert(key);
                    }
                }
                for dir_key in [format!("{folder}/licenses"), folder.to_string()] {
                    if let Some(id) = inv.dirs.get(&dir_key) {
                        self.verify_legacy_remaining(&inv, &consumed_files, &consumed_dirs)?;
                        let path = self.staging.join(&dir_key);
                        if path_id(&path)?.is_some() {
                            delete_verified_strict(&path, Some(id), None, true, true)?;
                        }
                        consumed_dirs.insert(dir_key);
                    }
                }
                #[cfg(test)]
                if folder == "old" {
                    test_phase("cleanup-after-old");
                }
            }
            if inv.files.contains_key("entries.json") {
                self.verify_legacy_remaining(&inv, &consumed_files, &consumed_dirs)?;
                entries.verify(self, EntryExpectation::Terminal)?;
                let path = self.staging.join("entries.json");
                if path_id(&path)?.is_some() {
                    let (id, hash) = inv.files.get("entries.json").ok_or("旧格式入口快照缺失")?;
                    delete_verified_strict(&path, Some(id), Some(hash), false, true)?;
                }
                consumed_files.insert("entries.json".into());
                #[cfg(test)]
                test_phase("cleanup-entries-removed");
            }
            #[cfg(test)]
            test_phase("cleanup-before-last");
            self.verify_legacy_remaining(&inv, &consumed_files, &consumed_dirs)?;
            entries.verify(self, EntryExpectation::Terminal)?;
            let (jid, jhash) = inv
                .files
                .get("journal.json")
                .ok_or("旧格式清理缺少已核验的 journal.json")?;
            delete_verified_strict(
                &self.staging.join("journal.json"),
                Some(jid),
                Some(jhash),
                false,
                true,
            )?;
            consumed_files.insert("journal.json".into());
            #[cfg(test)]
            test_phase("cleanup-last-log");
            self.verify_legacy_remaining(&inv, &consumed_files, &consumed_dirs)?;
            entries.verify(self, EntryExpectation::Terminal)?;
            let (wid, whash) = inv
                .files
                .get(LEGACY_WITNESS_FILE)
                .ok_or("旧格式清理缺少兼容见证记录")?;
            delete_verified_strict(
                &self.staging.join(LEGACY_WITNESS_FILE),
                Some(wid),
                Some(whash),
                false,
                true,
            )?;
            consumed_files.insert(LEGACY_WITNESS_FILE.into());
            self.verify_legacy_remaining(&inv, &consumed_files, &consumed_dirs)?;
            entries.verify(self, EntryExpectation::Terminal)?;
            delete_verified_strict(&self.staging, Some(&inv.staging_id), None, true, true)?;
            drop(link_pins);
            drop(guards);
            return Ok(());
        }
        let guards = self.protect_targets()?;
        self.verify_recovery()?;
        entries.verify(self, EntryExpectation::Terminal)?;
        if self.journal.committed {
            self.verify_applied()?;
        }
        self.verify_absence()?;
        if self.journal.format == 3
            && self.journal.entries_hash.is_some()
            && self.journal.terminal_entries.is_none()
        {
            if !self.staging.join("journal.json").exists()
                || !self.staging.join("checkpoint.json").exists()
            {
                return Err("格式 3 清理缺少完整双进度或终态入口凭据，已保留现场".into());
            }
            self.retain_entries()?;
            self.persist()?;
        }
        let prefix = if self.journal.committed {
            CLEANING_COMMITTED
        } else {
            CLEANING_ROLLED_BACK
        };
        let cleaning = self
            .dest
            .join(format!("{prefix}{}", self.journal.transaction_id));
        if self.staging != cleaning {
            move_unoccupied_cleanup(&self.staging, &cleaning)
                .map_err(|e| format!("事务已结束，清理待重试：{e}"))?;
            self.staging = cleaning;
            #[cfg(test)]
            test_phase("cleanup-renamed");
        }
        self.verify_recovery()?;
        entries.verify(self, EntryExpectation::Terminal)?;
        for folder in ["new", "old", "swap", "undo"] {
            self.verify_absence()?;
            entries.verify(self, EntryExpectation::Terminal)?;
            let root = self.staging.join(folder);
            for (index, rel) in MANAGED_FILES.iter().enumerate() {
                self.verify_absence()?;
                self.cleanup_member(folder, rel, index)?;
            }
            delete_verified(
                &root.join("licenses"),
                self.journal.owned.get(&format!("{folder}/licenses")),
                None,
                true,
            )?;
            delete_verified(&root, self.journal.owned.get(folder), None, true)?;
            #[cfg(test)]
            if folder == "old" {
                test_phase("cleanup-after-old");
                self.verify_absence()?;
                entries.verify(self, EntryExpectation::Terminal)?;
            }
        }
        self.verify_absence()?;
        entries.verify(self, EntryExpectation::Terminal)?;
        let mut remaining: Vec<&str> = vec![
            "plan.json",
            "journal.json",
            "checkpoint.json",
            "entries.json",
        ];
        if self.journal.format == 4 {
            remaining.extend(lifecycle::SEALS);
            remaining.push(lifecycle::ENTRY_STATE_FILE);
        }
        self.verify_modern_remaining(&remaining)?;
        self.consume_seal()?;
        if self.journal.format == 4 {
            remaining.retain(|n| !lifecycle::SEALS.contains(n));
        }
        for name in [
            lifecycle::ENTRY_STATE_FILE,
            "entries.json",
            "plan.json",
            "journal.json",
            "checkpoint.json",
        ] {
            if name == lifecycle::ENTRY_STATE_FILE && self.journal.format != 4 {
                continue;
            }
            #[cfg(test)]
            if name == "checkpoint.json" {
                test_phase("cleanup-before-last");
            }
            self.verify_absence()?;
            self.verify_modern_remaining(&remaining)?;
            // Re-verify real registry + links before consuming each final record;
            // after entries.json is removed, EntryObserver uses journal.terminal_entries.
            entries.verify(self, EntryExpectation::Terminal)?;
            let path = self.staging.join(name);
            if name == lifecycle::ENTRY_STATE_FILE {
                if let Some(es_id) = self.journal.entry_state_id.as_ref() {
                    delete_verified_strict(
                        &path,
                        Some(es_id),
                        self.journal.entry_state_hash.as_deref(),
                        false,
                        false,
                    )?;
                } else if path_id(&path)?.is_some() {
                    return Err("发现未登记的 entry-state.json，已保留".into());
                }
            } else if name == "entries.json" {
                delete_verified_strict(
                    &path,
                    self.journal.owned.get(name),
                    self.journal.entries_hash.as_deref(),
                    false,
                    false,
                )?;
            } else if name == "plan.json" {
                let expected = super::driver::sha256_hex(&self.plan_bytes()?);
                delete_verified_strict(&path, self.journal.owned.get(name), Some(&expected), false, false)?;
            } else {
                let expected = super::driver::sha256_hex(
                    &serde_json::to_vec_pretty(&self.journal).map_err(|e| e.to_string())?,
                );
                delete_verified_strict(&path, self.journal.owned.get(name), Some(&expected), false, false)?;
            }
            remaining.retain(|n| *n != name);
            #[cfg(test)]
            if name == "entries.json" {
                test_phase("cleanup-entries-removed");
            }
            #[cfg(test)]
            if name == "checkpoint.json" {
                test_phase("cleanup-last-log");
            }
        }
        check_tree(&self.staging, &[])?;
        delete_verified_strict(&self.staging, self.journal.staging_id.as_ref(), None, true, true)?;
        drop(link_pins);
        drop(guards);
        if self.journal.root_created && self.journal.rolled_back && self.journal.format >= 3 {
            delete_verified_strict(&self.dest, self.journal.root_id.as_ref(), None, true, true)?;
        }
        Ok(())
    }
}

// Walk only the fixed transaction tree. Unknown objects must be detected
// before removing any recovery material, including nested objects.
fn check_tree(root: &Path, allowed: &[&str]) -> Result<(), String> {
    check_path(root)?;
    for entry in std::fs::read_dir(root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        check_path(&path)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "事务文件名无效")?;
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        if ty.is_file() && allowed.contains(&name.as_str()) {
            continue;
        }
        let prefix = format!("{name}/");
        let children: Vec<_> = allowed
            .iter()
            .filter_map(|p| p.strip_prefix(&prefix))
            .collect();
        if ty.is_dir() && !children.is_empty() {
            check_tree(&path, &children)?;
            continue;
        }
        return Err(format!("事务目录包含未知对象，已保留：{}", path.display()));
    }
    Ok(())
}

// Dead name-based remove_file intentionally removed; all recovery deletions use delete_verified_strict.

#[cfg(test)]
pub(in crate::install) struct EmptyTestObserver;

#[cfg(test)]
impl EntryObserver for EmptyTestObserver {
    fn verify(&self, _tx: &Transaction, _expectation: EntryExpectation) -> Result<(), String> {
        Ok(())
    }
}

/// Delete through the same verified handle; a name reused after verification
/// cannot redirect deletion. No other writer or rename is shared by the handle.
fn delete_verified(
    path: &Path,
    id: Option<&ObjectId>,
    hash: Option<&str>,
    directory: bool,
) -> Result<(), String> {
    delete_verified_strict(path, id, hash, directory, false)
}

const TRANSIENT_CLEANUP_BACKOFF_MS: &[u64] = &[25, 50, 100, 150, 200];

/// Hold a target file against deletion or rename (`share_mode = READ|WRITE`,
/// denying `DELETE`) while updating its DACL under its real parent directory.
fn pin_for_dacl_update(path: &Path, expected: &ObjectId) -> Result<std::fs::File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    check_path(path)?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .custom_flags(0x02200000)
        .open(path)
        .map_err(|e| format!("无法锁定目标权限更新 {}：{e}", path.display()))?;
    if &object_id(&file)? != expected || file.metadata().map_err(|e| e.to_string())?.is_dir() {
        return Err(format!("设置权限前目标对象已变化：{}", path.display()));
    }
    Ok(file)
}

fn delete_verified_strict(
    path: &Path,
    id: Option<&ObjectId>,
    hash: Option<&str>,
    directory: bool,
    require_present: bool,
) -> Result<(), String> {
    use std::io::Read;
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::Foundation::{ERROR_DIR_NOT_EMPTY, ERROR_SHARING_VIOLATION, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };
    for attempt in 0..=TRANSIENT_CLEANUP_BACKOFF_MS.len() {
        check_path(path)?;
        let mut file = match std::fs::OpenOptions::new()
            .access_mode(0x10000 | if directory { 0 } else { 0x80000000 })
            .share_mode(1)
            .custom_flags(0x02200000)
            .open(path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !require_present => return Ok(()),
            Err(e)
                if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32)
                    && attempt < TRANSIENT_CLEANUP_BACKOFF_MS.len() =>
            {
                std::thread::sleep(std::time::Duration::from_millis(
                    TRANSIENT_CLEANUP_BACKOFF_MS[attempt],
                ));
                continue;
            }
            Err(e) => return Err(format!("无法清理 {}：{e}", path.display())),
        };
        if id != Some(&object_id(&file)?)
            || file.metadata().map_err(|e| e.to_string())?.is_dir() != directory
        {
            return Err(format!("清理对象归属已改变，已保留：{}", path.display()));
        }
        if let Some(expected) = hash {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            if super::driver::sha256_hex(&bytes) != expected {
                return Err(format!("清理对象内容已改变，已保留：{}", path.display()));
            }
        }
        let info = FILE_DISPOSITION_INFO {
            DeleteFile: true.into(),
        };
        match unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileDispositionInfo,
                (&info as *const FILE_DISPOSITION_INFO).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        } {
            Ok(()) => return Ok(()),
            Err(e)
                if directory
                    && e.code() == ERROR_DIR_NOT_EMPTY.to_hresult()
                    && attempt < TRANSIENT_CLEANUP_BACKOFF_MS.len() =>
            {
                drop(file);
                std::thread::sleep(std::time::Duration::from_millis(
                    TRANSIENT_CLEANUP_BACKOFF_MS[attempt],
                ));
                continue;
            }
            Err(e) => return Err(format!("无法清理 {}：{e}", path.display())),
        }
    }
    unreachable!()
}

fn remove_dir(path: &Path) -> Result<(), String> {
    check_path(path)?;
    match std::fs::remove_dir(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("无法清理 {}：{e}", path.display())),
    }
}

fn replace_file(from: &Path, to: &Path) -> windows::core::Result<()> {
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let from = validate::win32_path(from);
    let to = validate::win32_path(to);
    unsafe {
        MoveFileExW(
            windows::core::PCWSTR(from.as_ptr()),
            windows::core::PCWSTR(to.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
}

fn move_unoccupied(from: &Path, to: &Path) -> windows::core::Result<()> {
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
    let from = validate::win32_path(from);
    let to = validate::win32_path(to);
    unsafe {
        // No replace flag: an object created after the preflight is foreign.
        MoveFileExW(
            windows::core::PCWSTR(from.as_ptr()),
            windows::core::PCWSTR(to.as_ptr()),
            MOVEFILE_WRITE_THROUGH,
        )
    }
}

/// Rename a terminal staging directory to its cleaning name with bounded backoff
/// only for transient sharing/access locks (on NTFS, an open handle on the
/// directory returns `ERROR_SHARING_VIOLATION`, while an antivirus scan handle
/// on a descendant PE file returns `ERROR_ACCESS_DENIED`). Never overwrites an
/// occupied destination (`ERROR_ALREADY_EXISTS` fails immediately).
fn move_unoccupied_cleanup(from: &Path, to: &Path) -> Result<(), String> {
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    for attempt in 0..=TRANSIENT_CLEANUP_BACKOFF_MS.len() {
        check_path(from)?;
        check_path(to)?;
        match move_unoccupied(from, to) {
            Ok(()) => return Ok(()),
            Err(e)
                if (e.code() == ERROR_SHARING_VIOLATION.to_hresult()
                    || e.code() == ERROR_ACCESS_DENIED.to_hresult())
                    && attempt < TRANSIENT_CLEANUP_BACKOFF_MS.len() =>
            {
                std::thread::sleep(std::time::Duration::from_millis(
                    TRANSIENT_CLEANUP_BACKOFF_MS[attempt],
                ));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    unreachable!()
}

pub fn remove_empty_owned_dirs(dest: &Path, dirs: &[String]) {
    for d in dirs.iter().rev() {
        let p = dest.join(d);
        if p.is_dir() {
            let _ = std::fs::remove_dir(p);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    pub(in crate::install) mod round4;
    pub(in crate::install) mod round5;
    pub(in crate::install) mod round6;
    pub(in crate::install) mod round7;
    pub(in crate::install) mod round8;
    use super::*;

    pub(in crate::install) fn object_id_of(path: &Path) -> Result<Option<(u32, u64)>, String> {
        Ok(path_id(path)?.map(|o| (o.volume, o.index)))
    }

    pub(in crate::install) fn tmp() -> PathBuf {
        let path = std::env::temp_dir().join(format!("tidelink-tx-{}", identity::new_install_id()));
        std::fs::create_dir(&path).unwrap();
        path
    }

    fn begin(dest: &Path) -> Transaction {
        let sid = "S-1-5-21-1-2-3-1001";
        let previous = identity::load_state(&dest.join("install-state.json")).ok();
        let next = previous
            .clone()
            .unwrap_or_else(|| identity::InstallState::new_for_test(dest, sid));
        Transaction::begin(dest, true, previous, next, sid, true).unwrap()
    }

    fn stage_all(tx: &mut Transaction) {
        for rel in MANAGED_FILES {
            let bytes = if *rel == "install-state.json" {
                serde_json::to_vec(tx.journal.next.as_ref().unwrap()).unwrap()
            } else {
                b"new".to_vec()
            };
            tx.stage_file(rel, &bytes).unwrap();
        }
    }

    fn round3_old_tree(dest: &Path) -> Transaction {
        let sid = "S-1-5-21-1-2-3-1001";
        let mut old = identity::InstallState::new_for_test(dest, sid);
        old.version = "0.4.1".into();
        std::fs::create_dir(dest.join("licenses")).unwrap();
        for rel in &MANAGED_FILES[..5] {
            std::fs::write(dest.join(rel), format!("old:{rel}")).unwrap();
        }
        identity::save_state(&dest.join("install-state.json"), &old).unwrap();
        let mut next = old.clone();
        next.version = super::super::APP_VERSION.into();
        let mut tx = Transaction::begin(dest, true, Some(old), next, sid, true).unwrap();
        stage_all(&mut tx);
        tx
    }

    #[test]
    fn round3_prior_checkpoint_preserves_complete_tree_or_material() {
        const ROOT: &str = "TIDELINK_ROUND3_CHECKPOINT_ROOT";
        if let Some(root) = std::env::var_os(ROOT) {
            let root = PathBuf::from(root);
            let dest = root.join("install");
            std::fs::create_dir(&dest).unwrap();
            let mut tx = round3_old_tree(&dest);
            std::fs::write(dest.join("personal.txt"), b"keep").unwrap();
            BEFORE_REPLACE.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move |stage, rel| {
                    if rel == MANAGED_FILES[0] {
                        std::fs::copy(stage.join("journal.json"), root.join("earlier.json"))
                            .unwrap();
                    }
                }))
            });
            PHASE.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(|phase| {
                    if phase == "after-replace-uninstall.exe" {
                        std::process::exit(86);
                    }
                }))
            });
            tx.commit().unwrap();
            panic!("checkpoint not reached");
        }
        for rewind in [false, true] {
            let root = tmp();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "install::transaction::tests::round3_prior_checkpoint_preserves_complete_tree_or_material"])
                .env(ROOT, &root).status().unwrap();
            assert_eq!(status.code(), Some(86));
            let dest = root.join("install");
            let stage = Transaction::pending_path(&dest).unwrap().unwrap();
            let journal = stage.join("journal.json");
            std::fs::copy(&journal, root.join("latest.json")).unwrap();
            let backup = stage.join("old/uninstall.exe");
            assert_eq!(std::fs::read(&backup).unwrap(), b"old:uninstall.exe");
            if rewind {
                std::fs::copy(root.join("earlier.json"), &journal).unwrap();
            }
            let result =
                Transaction::load_pending(&dest, true).and_then(|tx| tx.unwrap().rollback(&EmptyTestObserver));
            if result.is_ok() {
                for rel in &MANAGED_FILES[..5] {
                    assert_eq!(
                        std::fs::read(dest.join(rel)).unwrap(),
                        format!("old:{rel}").as_bytes(),
                        "{rel}"
                    );
                }
                assert_eq!(
                    identity::load_state(&dest.join("install-state.json"))
                        .unwrap()
                        .version,
                    "0.4.1"
                );
                assert!(!Transaction::has_pending(&dest).unwrap());
            } else {
                assert!(rewind, "latest checkpoint failed: {result:?}");
                assert_eq!(std::fs::read(&backup).unwrap(), b"old:uninstall.exe");
                assert!(Transaction::has_pending(&dest).unwrap());
                assert!(Transaction::load_pending(&dest, true).is_err());
            }
            assert_eq!(std::fs::read(dest.join("personal.txt")).unwrap(), b"keep");
        }
    }

    #[test]
    fn round3_foreign_backup_survives_failed_creation() {
        for relative in MANAGED_FILES {
            for identical in [false, true] {
                let dest = tmp();
                let mut tx = round3_old_tree(&dest);
                let bytes = if identical {
                    std::fs::read(dest.join(relative)).unwrap()
                } else {
                    b"foreign".to_vec()
                };
                let injected = bytes.clone();
                let inject = move |stage: &Path| {
                    let path = stage.join("old").join(relative);
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(path, &injected).unwrap();
                };
                if *relative == MANAGED_FILES[0] {
                    BEFORE_COMMIT.with(|hook| *hook.borrow_mut() = Some(Box::new(inject)));
                } else {
                    BEFORE_REPLACE.with(|hook| {
                        *hook.borrow_mut() = Some(Box::new(move |stage, rel| {
                            if rel == MANAGED_FILES[0] {
                                inject(stage);
                            }
                        }))
                    });
                }
                assert!(tx.commit().is_err(), "{relative}");
                BEFORE_REPLACE.with(|hook| hook.borrow_mut().take());
                let backup = tx.staging.join("old").join(relative);
                assert!(tx.rollback(&EmptyTestObserver).is_err());
                assert_eq!(std::fs::read(&backup).unwrap(), bytes);
                assert!(Transaction::has_pending(&dest).unwrap());
                assert!(Transaction::load_pending(&dest, true).is_err());
                // Remove only the test's deliberate foreign object and, if
                // necessary, the empty directory this injection created.
                std::fs::remove_file(&backup).unwrap();
                if *relative == MANAGED_FILES[0] || relative.starts_with("licenses/") {
                    std::fs::remove_dir(backup.parent().unwrap()).unwrap();
                }
                Transaction::load_pending(&dest, true)
                    .unwrap()
                    .unwrap()
                    .rollback(&EmptyTestObserver)
                    .unwrap();
                assert!(!Transaction::has_pending(&dest).unwrap());
                println!("foreign backup {relative} identical={identical}: verified");
            }
        }
    }

    #[test]
    fn round3_last_replacement_window_preserves_external_write() {
        let dest = tmp();
        let mut tx = round3_old_tree(&dest);
        let target = dest.join("uninstall.exe");
        let changed = target.clone();
        PHASE.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |phase| {
                if phase == "before-replace-uninstall.exe" {
                    std::fs::write(&changed, b"external-change").unwrap();
                }
            }))
        });
        let result = tx.commit();
        PHASE.with(|hook| hook.borrow_mut().take());
        assert!(result.is_err());
        assert!(tx.rollback(&EmptyTestObserver).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"external-change");
        assert_eq!(
            std::fs::read(tx.staging.join("old/uninstall.exe")).unwrap(),
            b"old:uninstall.exe"
        );
    }

    #[test]
    fn round3_actual_displaced_and_inverse_move_detect_late_writes() {
        for rel in [MANAGED_FILES[0], MANAGED_FILES[1], MANAGED_FILES[5]] {
            for reverse in [false, true] {
                let dest = tmp();
                let mut tx = round3_old_tree(&dest);
                if reverse {
                    tx.commit().unwrap();
                }
                let target = dest.join(rel);
                let changed = target.clone();
                let phase = if reverse {
                    format!("rollback-before-move-{rel}")
                } else {
                    format!("after-target-check-{rel}")
                };
                PHASE.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move |actual| {
                        if actual == phase {
                            std::fs::write(&changed, b"late-writer").unwrap();
                        }
                    }))
                });
                let result = if reverse { tx.rollback(&EmptyTestObserver) } else { tx.commit() };
                PHASE.with(|hook| hook.borrow_mut().take());
                assert!(result.is_err(), "{rel} reverse={reverse}");
                assert_eq!(std::fs::read(&target).unwrap(), b"late-writer");
                assert!(tx.staging.join("old").join(rel).is_file());
                assert!(tx.rollback(&EmptyTestObserver).is_err());
                assert!(Transaction::load_pending(&dest, true).is_err());
            }
        }
    }

    #[test]
    fn round3_owned_backup_replacement_and_directory_intent_are_not_deletion_rights() {
        let dest = tmp();
        let mut tx = round3_old_tree(&dest);
        tx.commit().unwrap();
        let backup = tx.staging.join("old/uninstall.exe");
        // A byte-identical object with a different file ID must survive cleanup.
        let displaced = dest.join("original-backup");
        std::fs::rename(&backup, &displaced).unwrap();
        std::fs::copy(&displaced, &backup).unwrap();
        assert!(tx.rollback(&EmptyTestObserver).is_err());
        assert!(Transaction::load_pending(&dest, true).is_err());
        assert_eq!(std::fs::read(&backup).unwrap(), b"old:uninstall.exe");
        std::fs::remove_file(&backup).unwrap();
        std::fs::rename(displaced, backup).unwrap();
        Transaction::load_pending(&dest, true)
            .unwrap()
            .unwrap()
            .rollback(&EmptyTestObserver)
            .unwrap();

        let dest = tmp();
        let mut tx = begin(&dest);
        let data = dest.join("data");
        tx.record_created_dir(&data).unwrap();
        std::fs::create_dir(&data).unwrap(); // a competing creator owns it
        assert!(tx.rollback(&EmptyTestObserver).is_err());
        assert!(data.is_dir());
        assert!(Transaction::load_pending(&dest, true).is_err());
        std::fs::remove_dir(&data).unwrap();
        Transaction::load_pending(&dest, true)
            .unwrap()
            .unwrap()
            .rollback(&EmptyTestObserver)
            .unwrap();
        assert!(!Transaction::has_pending(&dest).unwrap());
    }

    #[test]
    fn round3_legacy_partial_records_recover_or_block_unexplained_backups() {
        for format in [0, 2] {
            for foreign in [false, true] {
                let dest = tmp();
                let mut tx = round3_old_tree(&dest);
                std::fs::remove_file(tx.staging.join("checkpoint.json")).unwrap();
                tx.journal.format = format;
                tx.journal.before.clear();
                tx.journal.owned.clear();
                tx.journal.root_id = None;
                tx.journal.licenses_before = None;
                tx.journal.files_started = format == 2;
                // Neither old format freezes the original bytes of an
                // unrecorded upgrade target. Full records can be recovered;
                // opaque partial upgrade tails cannot prove a complete tree.
                let applied = if !foreign {
                    MANAGED_FILES
                } else {
                    &MANAGED_FILES[..1]
                };
                std::fs::create_dir_all(tx.staging.join("old/licenses")).unwrap();
                for rel in applied {
                    let target = dest.join(rel);
                    let old_hash = hash_file(&target).unwrap();
                    let new_hash = hash_file(&tx.staging.join("new").join(rel))
                        .unwrap()
                        .unwrap();
                    std::fs::copy(&target, tx.staging.join("old").join(rel)).unwrap();
                    tx.journal.changes.push(Change {
                        relative: (*rel).into(),
                        old_hash,
                        new_hash,
                    });
                    replace_file(&tx.staging.join("new").join(rel), &target).unwrap();
                }
                if format == 0 {
                    tx.journal.manifest.clear();
                }
                // Round-6 legacy persist binds a compatibility witness before
                // mutation and refuses unexplained inventory; these white-box
                // fixtures write the historical on-disk record directly.
                let journal_path = tx.staging.join("journal.json");
                std::fs::write(
                    &journal_path,
                    serde_json::to_vec_pretty(&tx.journal).unwrap(),
                )
                .unwrap();
                let mut record: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&journal_path).unwrap()).unwrap();
                for field in [
                    "before",
                    "owned",
                    "directoryIds",
                    "entriesHash",
                    "entriesRestored",
                    "rootId",
                    "licensesBefore",
                    "upgradeDacl",
                    "oldDacls",
                    "stagingId",
                ] {
                    record.as_object_mut().unwrap().remove(field);
                }
                if format == 0 {
                    for field in [
                        "format",
                        "filesStarted",
                        "manifest",
                        "entriesCompleted",
                        "rolledBack",
                    ] {
                        record.as_object_mut().unwrap().remove(field);
                    }
                }
                std::fs::write(journal_path, serde_json::to_vec(&record).unwrap()).unwrap();
                let unknown = tx.staging.join("old/uninstall.exe");
                if foreign {
                    std::fs::write(&unknown, b"unexplained-backup").unwrap();
                }
                let result =
                    Transaction::load_pending(&dest, true).and_then(|tx| tx.unwrap().rollback(&EmptyTestObserver));
                if foreign {
                    assert!(result.is_err());
                    assert_eq!(std::fs::read(unknown).unwrap(), b"unexplained-backup");
                    assert_eq!(std::fs::read(dest.join(MANAGED_FILES[0])).unwrap(), b"new");
                } else {
                    assert!(result.is_ok(), "legacy format {format}: {result:?}");
                    for rel in &MANAGED_FILES[..5] {
                        assert_eq!(
                            std::fs::read(dest.join(rel)).unwrap(),
                            format!("old:{rel}").as_bytes()
                        );
                    }
                    assert!(!Transaction::has_pending(&dest).unwrap());
                }
            }
        }
    }

    #[test]
    fn round3_legacy_fresh_partial_with_manifest_has_known_absent_prestate() {
        for format in [0, 2] {
            let dest = tmp();
            let mut tx = begin(&dest);
            stage_all(&mut tx);
            std::fs::remove_file(tx.staging.join("checkpoint.json")).unwrap();
            tx.journal.format = format;
            tx.journal.before.clear();
            tx.journal.owned.clear();
            tx.journal.files_started = format == 2;
            let rel = MANAGED_FILES[0];
            let from = tx.staging.join("new").join(rel);
            let hash = hash_file(&from).unwrap().unwrap();
            tx.journal.changes.push(Change {
                relative: rel.into(),
                old_hash: None,
                new_hash: hash,
            });
            if format == 0 {
                tx.journal.manifest.clear();
            }
            std::fs::write(
                tx.staging.join("journal.json"),
                serde_json::to_vec_pretty(&tx.journal).unwrap(),
            )
            .unwrap();
            move_unoccupied(&from, &dest.join(rel)).unwrap();
            let result =
                Transaction::load_pending(&dest, true).and_then(|tx| tx.unwrap().rollback(&EmptyTestObserver));
            if format == 2 {
                assert!(result.is_ok(), "{result:?}");
                assert!(!Transaction::has_pending(&dest).unwrap());
                assert!(MANAGED_FILES.iter().all(|rel| !dest.join(rel).exists()));
            } else {
                assert!(result.is_err());
                assert_eq!(std::fs::read(dest.join(rel)).unwrap(), b"new");
                assert!(Transaction::has_pending(&dest).unwrap());
            }
        }
    }

    #[test]
    fn round3_checkpoint_matrix_all_six_targets() {
        const ROOT: &str = "TIDELINK_ROUND3_MATRIX_ROOT";
        const PHASE_NAME: &str = "TIDELINK_ROUND3_MATRIX_PHASE";
        let sid = "S-1-5-21-1-2-3-1001";
        if let Some(root) = std::env::var_os(ROOT) {
            let root = PathBuf::from(root);
            let dest = root.join("install");
            let previous = identity::load_state(&dest.join("install-state.json")).ok();
            let mut next = previous
                .clone()
                .unwrap_or_else(|| identity::InstallState::new_for_test(&dest, sid));
            next.version = super::super::APP_VERSION.into();
            let mut tx = Transaction::begin(&dest, true, previous, next, sid, true).unwrap();
            stage_all(&mut tx);
            std::fs::copy(tx.staging.join("journal.json"), root.join("earlier.json")).unwrap();
            let phase = std::env::var(PHASE_NAME).unwrap();
            PHASE.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move |actual| {
                    if actual == phase {
                        std::process::exit(86);
                    }
                }))
            });
            tx.commit().unwrap();
            panic!("matrix phase not reached");
        }
        for mode in ["fresh", "upgrade", "same-version"] {
            for rel in MANAGED_FILES {
                for boundary in ["before", "after"] {
                    for rewind in [false, true] {
                        let root = tmp();
                        let dest = root.join("install");
                        std::fs::create_dir(&dest).unwrap();
                        if mode != "fresh" {
                            let mut old = identity::InstallState::new_for_test(&dest, sid);
                            if mode == "upgrade" {
                                old.version = "0.4.1".into();
                            }
                            std::fs::create_dir(dest.join("licenses")).unwrap();
                            for rel in &MANAGED_FILES[..5] {
                                let bytes = if mode == "same-version" {
                                    b"new".as_slice()
                                } else {
                                    b"old".as_slice()
                                };
                                std::fs::write(dest.join(rel), bytes).unwrap();
                            }
                            identity::save_state(&dest.join("install-state.json"), &old).unwrap();
                            std::fs::write(dest.join("personal.txt"), b"preserve").unwrap();
                        }
                        let before: Vec<_> = MANAGED_FILES
                            .iter()
                            .map(|rel| std::fs::read(dest.join(rel)).ok())
                            .collect();
                        let phase = format!("{boundary}-replace-{rel}");
                        let status = std::process::Command::new(std::env::current_exe().unwrap())
                            .args(["--exact", "install::transaction::tests::round3_checkpoint_matrix_all_six_targets"])
                            .env(ROOT, &root).env(PHASE_NAME, &phase).status().unwrap();
                        assert_eq!(status.code(), Some(86), "{mode} {phase}");
                        let stage = Transaction::pending_path(&dest).unwrap().unwrap();
                        std::fs::copy(stage.join("journal.json"), root.join("latest.json"))
                            .unwrap();
                        if rewind {
                            let current: Vec<_> = MANAGED_FILES
                                .iter()
                                .map(|rel| std::fs::read(dest.join(rel)).ok())
                                .collect();
                            std::fs::copy(root.join("earlier.json"), stage.join("journal.json"))
                                .unwrap();
                            for _ in 0..2 {
                                assert!(
                                    Transaction::load_pending(&dest, true).is_err(),
                                    "{mode} {phase}"
                                );
                            }
                            for (rel, bytes) in MANAGED_FILES.iter().zip(current) {
                                assert_eq!(std::fs::read(dest.join(rel)).ok(), bytes);
                            }
                            for rel in MANAGED_FILES {
                                if let Ok(bytes) = std::fs::read(stage.join("old").join(rel)) {
                                    let index =
                                        MANAGED_FILES.iter().position(|r| r == rel).unwrap();
                                    assert_eq!(Some(bytes), before[index]);
                                }
                            }
                            assert!(Transaction::has_pending(&dest).unwrap());
                        } else {
                            Transaction::load_pending(&dest, true)
                                .unwrap()
                                .unwrap()
                                .rollback(&EmptyTestObserver)
                                .unwrap();
                            for (rel, bytes) in MANAGED_FILES.iter().zip(before) {
                                assert_eq!(
                                    std::fs::read(dest.join(rel)).ok(),
                                    bytes,
                                    "{mode} {phase}: {rel}"
                                );
                            }
                            assert!(!Transaction::has_pending(&dest).unwrap());
                        }
                        if mode != "fresh" {
                            assert_eq!(
                                std::fs::read(dest.join("personal.txt")).unwrap(),
                                b"preserve"
                            );
                        }
                        println!("{mode} {phase} rewind={rewind}: verified");
                    }
                }
            }
        }
    }

    #[test]
    fn round3_terminal_checkpoint_conflicts_and_partial_next_are_non_destructive() {
        const ROOT: &str = "TIDELINK_ROUND3_TERMINAL_ROOT";
        const TERMINAL: &str = "TIDELINK_ROUND3_TERMINAL_PHASE";
        if let Some(root) = std::env::var_os(ROOT) {
            let root = PathBuf::from(root);
            let dest = root.join("install");
            std::fs::create_dir(&dest).unwrap();
            let mut tx = round3_old_tree(&dest);
            tx.save_entries(&vec!["synthetic-entry"]).unwrap();
            tx.commit().unwrap();
            std::fs::copy(tx.staging.join("journal.json"), root.join("earlier.json")).unwrap();
            tx.start_entries(0).unwrap();
            tx.mark_entry_written(0).unwrap();
            tx.complete_entries(&EmptyTestObserver).unwrap();
            let phase = std::env::var(TERMINAL).unwrap();
            let rollback = phase == "rollback-marked";
            PHASE.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move |actual| {
                    if actual == phase {
                        std::process::exit(88);
                    }
                }))
            });
            if rollback {
                tx.mark_entries_restored(&EmptyTestObserver).unwrap();
                tx.rollback(&EmptyTestObserver).unwrap();
            } else {
                tx.finish(&EmptyTestObserver).unwrap();
                tx.cleanup(&EmptyTestObserver).unwrap();
            }
            panic!("terminal phase not reached");
        }
        for phase in [
            "before-final-mark",
            "final-mark",
            "rollback-marked",
            "cleanup-renamed",
            "cleanup-entries-removed",
        ] {
            for fault in ["latest", "rewind", "partial-next"] {
                let root = tmp();
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "install::transaction::tests::round3_terminal_checkpoint_conflicts_and_partial_next_are_non_destructive"])
                    .env(ROOT, &root).env(TERMINAL, phase).status().unwrap();
                assert_eq!(status.code(), Some(88), "{phase}");
                let dest = root.join("install");
                let stage = Transaction::pending_path(&dest).unwrap().unwrap();
                std::fs::copy(stage.join("journal.json"), root.join("latest.json")).unwrap();
                let files: Vec<_> = MANAGED_FILES
                    .iter()
                    .map(|rel| std::fs::read(dest.join(rel)).unwrap())
                    .collect();
                let backups: Vec<_> = MANAGED_FILES
                    .iter()
                    .map(|rel| std::fs::read(stage.join("old").join(rel)).ok())
                    .collect();
                if fault == "rewind" {
                    std::fs::copy(root.join("earlier.json"), stage.join("journal.json")).unwrap();
                }
                if fault == "partial-next" {
                    std::fs::write(stage.join("journal.next"), b"{\"format\":").unwrap();
                }
                if fault == "latest" {
                    let mut tx = Transaction::load_pending(&dest, true).unwrap().unwrap();
                    if tx.cleanup_only() {
                        tx.cleanup(&EmptyTestObserver).unwrap();
                    } else {
                        tx.mark_entries_restored(&EmptyTestObserver).unwrap();
                        tx.rollback(&EmptyTestObserver).unwrap();
                    }
                    assert!(!Transaction::has_pending(&dest).unwrap());
                    let version = if matches!(phase, "before-final-mark" | "rollback-marked") {
                        "0.4.1"
                    } else {
                        super::super::APP_VERSION
                    };
                    assert_eq!(
                        identity::load_state(&dest.join("install-state.json"))
                            .unwrap()
                            .version,
                        version
                    );
                } else {
                    for _ in 0..2 {
                        assert!(
                            Transaction::load_pending(&dest, true).is_err(),
                            "{phase} {fault}"
                        );
                    }
                    for ((rel, bytes), backup) in MANAGED_FILES.iter().zip(files).zip(backups) {
                        assert_eq!(std::fs::read(dest.join(rel)).unwrap(), bytes);
                        assert_eq!(std::fs::read(stage.join("old").join(rel)).ok(), backup);
                    }
                }
                println!("terminal {phase} {fault}: verified");
            }
        }
    }

    #[test]
    fn round3_fresh_root_unrelated_file_does_not_consume_recovery() {
        let dest = tmp();
        let mut tx = begin(&dest);
        stage_all(&mut tx);
        let stranger = dest.join("personal.txt");
        std::fs::write(&stranger, b"keep").unwrap();
        assert!(tx.rollback(&EmptyTestObserver).is_err());
        assert_eq!(std::fs::read(&stranger).unwrap(), b"keep");
        assert!(Transaction::has_pending(&dest).unwrap());
        std::fs::remove_file(&stranger).unwrap();
        Transaction::load_pending(&dest, true)
            .unwrap()
            .unwrap()
            .rollback(&EmptyTestObserver)
            .unwrap();
        assert!(!Transaction::has_pending(&dest).unwrap());
    }

    #[test]
    fn round2_restart_matrix_preparation_and_cleanup() {
        const ROOT: &str = "TIDELINK_ROUND2_MATRIX_ROOT";
        const PHASE_NAME: &str = "TIDELINK_ROUND2_MATRIX_PHASE";
        const COMMITTED: &str = "TIDELINK_ROUND2_MATRIX_COMMITTED";
        if let Some(root) = std::env::var_os(ROOT) {
            let dest = PathBuf::from(root);
            let phase = std::env::var(PHASE_NAME).unwrap();
            let committed = std::env::var(COMMITTED).unwrap() == "true";
            let hook_root = dest.clone();
            PHASE.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move |actual| {
                    if phase == "prepare-partial" && actual == "prepare-created" {
                        let staging = Transaction::pending_path(&hook_root).unwrap().unwrap();
                        std::fs::write(staging.join("journal.next"), b"{\"format\":").unwrap();
                        std::process::exit(79);
                    }
                    if actual == phase {
                        std::process::exit(79);
                    }
                }))
            });
            let mut tx = begin(&dest);
            stage_all(&mut tx);
            for dir in [
                dest.join("data"),
                dest.join("data/users"),
                dest.join("data/users/S-1-5-21-1-2-3-1001"),
            ] {
                if !dir.exists() {
                    tx.record_created_dir(&dir).unwrap();
                    std::fs::create_dir(&dir).unwrap();
                    tx.confirm_created_dir(&dir).unwrap();
                    test_phase("user-dir-created");
                }
            }
            tx.save_entries(&vec!["synthetic-entry"]).unwrap();
            tx.commit().unwrap();
            tx.start_entries(0).unwrap();
            tx.mark_entry_written(0).unwrap();
            tx.complete_entries(&EmptyTestObserver).unwrap();
            if committed {
                tx.finish(&EmptyTestObserver).unwrap();
                tx.cleanup(&EmptyTestObserver).unwrap();
            } else {
                tx.rollback(&EmptyTestObserver).unwrap();
            }
            panic!("fault phase was not reached");
        }
        for (phase, committed, expected_new) in [
            ("prepare-created", false, false),
            ("prepare-partial", false, false),
            ("prepare-written", false, false),
            ("prepare-persisted", false, false),
            ("active", false, false),
            ("before-final-mark", true, false),
            ("directory-recorded", false, false),
            ("user-dir-created", false, false),
            ("before-replace-drcom4scutGUI.exe", false, false),
            ("after-replace-drcom4scutGUI.exe", false, false),
            ("before-replace-licenses/lucide-LICENSE", false, false),
            ("after-replace-licenses/lucide-LICENSE", false, false),
            ("before-replace-install-state.json", false, false),
            ("after-replace-install-state.json", false, false),
            ("backup-complete-drcom4scutGUI.exe", false, false),
            ("final-mark", true, true),
            ("rollback-after-uninstall.exe", false, false),
            ("rollback-after-drcom4scutGUI.exe", false, false),
            ("rollback-marked", false, false),
            ("cleanup-renamed", false, false),
            ("cleanup-entries-removed", false, false),
            ("cleanup-last-log", false, false),
            ("cleanup-renamed", true, true),
            ("cleanup-entries-removed", true, true),
            ("cleanup-last-log", true, true),
        ] {
            for upgrade in [false, true] {
                if phase.starts_with("backup-complete") && !upgrade {
                    continue;
                }
                let dest = tmp();
                if upgrade {
                    let mut tx = begin(&dest);
                    stage_all(&mut tx);
                    tx.commit().unwrap();
                    tx.start_entries(0).unwrap();
                    tx.mark_entry_written(0).unwrap();
                    tx.complete_entries(&EmptyTestObserver).unwrap();
                    tx.finish(&EmptyTestObserver).unwrap();
                    tx.cleanup(&EmptyTestObserver).unwrap();
                    std::fs::write(dest.join("drcom4scutGUI.exe"), b"old").unwrap();
                    std::fs::write(dest.join("uninstall.exe"), b"old-uninstaller").unwrap();
                    std::fs::write(dest.join("third-party.txt"), b"keep").unwrap();
                }
                let before: Vec<_> = MANAGED_FILES
                    .iter()
                    .map(|r| std::fs::read(dest.join(r)).ok())
                    .collect();
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "install::transaction::tests::round2_restart_matrix_preparation_and_cleanup"])
                    .env(ROOT, &dest).env(PHASE_NAME, phase).env(COMMITTED, committed.to_string()).status().unwrap();
                assert_eq!(status.code(), Some(79), "{phase}, upgrade={upgrade}");
                if phase == "prepare-partial" {
                    // The old fixture injected an unowned fragment, not a write
                    // by persist(). A real interrupted pair is tested separately.
                    let fragment = Transaction::pending_path(&dest)
                        .unwrap()
                        .unwrap()
                        .join("journal.next");
                    assert!(Transaction::load_pending(&dest, true).is_err());
                    assert_eq!(std::fs::read(&fragment).unwrap(), b"{\"format\":");
                    std::fs::remove_file(fragment).unwrap();
                }
                let mut tx = Transaction::load_pending(&dest, true)
                    .unwrap()
                    .expect(phase);
                if tx.cleanup_only() {
                    tx.cleanup(&EmptyTestObserver).unwrap();
                } else {
                    tx.rollback(&EmptyTestObserver).unwrap();
                }
                if expected_new {
                    assert_eq!(
                        std::fs::read(dest.join("drcom4scutGUI.exe")).unwrap(),
                        b"new"
                    );
                    assert!(identity::load_state(&dest.join("install-state.json")).is_ok());
                } else {
                    for (rel, bytes) in MANAGED_FILES.iter().zip(before) {
                        assert_eq!(std::fs::read(dest.join(rel)).ok(), bytes, "{phase}: {rel}");
                    }
                }
                if upgrade {
                    assert_eq!(
                        std::fs::read(dest.join("third-party.txt")).unwrap(),
                        b"keep"
                    );
                }
                assert!(Transaction::load_pending(&dest, true).unwrap().is_none());
                for _ in 0..2 {
                    let mut retry = begin(&dest);
                    stage_all(&mut retry);
                    retry.commit().unwrap();
                    retry.start_entries(0).unwrap();
                    retry.mark_entry_written(0).unwrap();
                    retry.complete_entries(&EmptyTestObserver).unwrap();
                    retry.finish(&EmptyTestObserver).unwrap();
                    retry.cleanup(&EmptyTestObserver).unwrap();
                }
                std::fs::remove_dir_all(dest).unwrap();
            }
        }
    }

    #[test]
    fn round2_finish_requires_complete_files_and_entries() {
        let dest = tmp();
        let mut tx = begin(&dest);
        assert!(tx.finish(&EmptyTestObserver).is_err());
        stage_all(&mut tx);
        tx.commit().unwrap();
        assert!(tx.finish(&EmptyTestObserver).is_err());
        tx.start_entries(0).unwrap();
        assert!(tx.finish(&EmptyTestObserver).is_err());
        tx.mark_entry_written(0).unwrap();
        tx.complete_entries(&EmptyTestObserver).unwrap();
        tx.finish(&EmptyTestObserver).unwrap();
        assert!(tx.finish(&EmptyTestObserver).is_err());
        tx.cleanup(&EmptyTestObserver).unwrap();
        std::fs::remove_dir_all(dest).unwrap();

        let dest = tmp();
        let mut partial = begin(&dest);
        stage_all(&mut partial);
        BEFORE_REPLACE.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(|staging, rel| {
                if rel == "uninstall.exe" {
                    std::fs::remove_file(staging.join("new").join(rel)).unwrap();
                }
            }))
        });
        assert!(partial.commit().unwrap_err().contains("uninstall.exe"));
        BEFORE_REPLACE.with(|hook| hook.borrow_mut().take());
        assert!(dest.join("drcom4scutGUI.exe").is_file());
        assert!(partial.finish(&EmptyTestObserver).is_err());
        let mut disk = Transaction::load_pending(&dest, true).unwrap().unwrap();
        assert!(!disk.committed());
        disk.rollback(&EmptyTestObserver).unwrap();
        assert!(std::fs::read_dir(&dest).unwrap().next().is_none());
        std::fs::remove_dir(dest).unwrap();
    }

    #[test]
    fn round2_cleanup_locked_record_is_retryable_without_rollback() {
        use std::os::windows::fs::OpenOptionsExt;
        let dest = tmp();
        let mut tx = begin(&dest);
        stage_all(&mut tx);
        tx.commit().unwrap();
        tx.start_entries(0).unwrap();
        tx.mark_entry_written(0).unwrap();
        tx.complete_entries(&EmptyTestObserver).unwrap();
        tx.finish(&EmptyTestObserver).unwrap();
        // Allow directory rename, then deny deletion of the final record.
        let staging = tx.staging.clone();
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(staging.join("journal.json"))
            .unwrap();
        assert!(tx.cleanup(&EmptyTestObserver).is_err());
        drop(locked);
        let mut restored = Transaction::load_pending(&dest, true).unwrap().unwrap();
        assert!(restored.committed());
        assert!(restored.rollback(&EmptyTestObserver).is_err());
        restored.cleanup(&EmptyTestObserver).unwrap();
        assert!(!Transaction::has_pending(&dest).unwrap());
        assert_eq!(
            std::fs::read(dest.join("drcom4scutGUI.exe")).unwrap(),
            b"new"
        );
        std::fs::remove_dir_all(dest).unwrap();
    }

    #[test]
    fn round2_locked_backup_and_conflicting_logs_preserve_recovery() {
        use std::os::windows::fs::OpenOptionsExt;
        let dest = tmp();
        let mut initial = begin(&dest);
        stage_all(&mut initial);
        initial.commit().unwrap();
        initial.start_entries(0).unwrap();
        initial.mark_entry_written(0).unwrap();
        initial.complete_entries(&EmptyTestObserver).unwrap();
        initial.finish(&EmptyTestObserver).unwrap();
        initial.cleanup(&EmptyTestObserver).unwrap();
        std::fs::write(dest.join("drcom4scutGUI.exe"), b"old").unwrap();
        let mut tx = begin(&dest);
        stage_all(&mut tx);
        tx.commit().unwrap();
        let backup = tx.staging.join("old/drcom4scutGUI.exe");
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&backup)
            .unwrap();
        assert!(tx.rollback(&EmptyTestObserver).is_err());
        assert!(tx.staging.join("journal.json").is_file());
        drop(lock);
        let foreign = dest.join(format!("{PREPARING}{}", identity::new_install_id()));
        std::fs::create_dir(&foreign).unwrap();
        std::fs::write(foreign.join("sentinel"), b"keep").unwrap();
        assert!(Transaction::load_pending(&dest, true).is_err());
        assert_eq!(std::fs::read(foreign.join("sentinel")).unwrap(), b"keep");
        std::fs::remove_file(foreign.join("sentinel")).unwrap();
        std::fs::remove_dir(foreign).unwrap();
        let journal_path = tx.staging.join("journal.json");
        let original = std::fs::read(&journal_path).unwrap();
        for fault in ["corrupt", "format", "identity"] {
            let bytes = if fault == "corrupt" {
                b"{".to_vec()
            } else {
                let mut record: serde_json::Value = serde_json::from_slice(&original).unwrap();
                if fault == "format" {
                    record["format"] = 999.into();
                } else {
                    record["next"]["installId"] = "foreign".into();
                }
                serde_json::to_vec(&record).unwrap()
            };
            std::fs::write(&journal_path, bytes).unwrap();
            assert!(Transaction::load_pending(&dest, true).is_err(), "{fault}");
            assert_eq!(std::fs::read(&backup).unwrap(), b"old");
        }
        std::fs::write(journal_path, original).unwrap();
        Transaction::load_pending(&dest, true)
            .unwrap()
            .unwrap()
            .rollback(&EmptyTestObserver)
            .unwrap();
        assert_eq!(
            std::fs::read(dest.join("drcom4scutGUI.exe")).unwrap(),
            b"old"
        );
        assert!(!Transaction::has_pending(&dest).unwrap());
        std::fs::remove_dir_all(dest).unwrap();
    }

    #[test]
    fn round2_legacy_empty_preparation_and_unknown_tree() {
        let dest = tmp();
        let mut tx = begin(&dest);
        tx.journal.format = 0;
        tx.journal.next = None;
        tx.journal.data_sid = None;
        tx.journal.before.clear();
        // Construct the actual legacy format; a format-0 record alongside a
        // format-3 checkpoint is deliberately a conflict.
        std::fs::remove_file(tx.staging.join("checkpoint.json")).unwrap();
        // Synthetic format-0 fixture: write the canonical minimal primary
        // record directly as the historical writer did. A format-0 empty
        // residue has no compatibility witness; persist() is the modern
        // path and is not used to fabricate legacy format-0 trees.
        std::fs::write(
            tx.staging.join("journal.json"),
            serde_json::to_vec_pretty(&tx.journal).unwrap(),
        )
        .unwrap();
        std::fs::write(tx.staging.join("journal.next"), b"partial second record").unwrap();
        let unknown = tx.staging.join("sentinel.txt");
        std::fs::write(&unknown, b"keep").unwrap();
        assert!(Transaction::load_pending(&dest, true).is_err());
        assert_eq!(std::fs::read(&unknown).unwrap(), b"keep");
        std::fs::remove_file(unknown).unwrap();
        assert!(Transaction::load_pending(&dest, true).is_err());
        let foreign = tx.staging.join("journal.next");
        assert_eq!(std::fs::read(&foreign).unwrap(), b"partial second record");
        std::fs::remove_file(foreign).unwrap();
        let mut recovery = Transaction::load_pending(&dest, true).unwrap().unwrap();
        assert!(recovery.cleanup_only());
        recovery.cleanup(&EmptyTestObserver).unwrap();
        assert!(Transaction::load_pending(&dest, true).unwrap().is_none());
        begin(&dest).rollback(&EmptyTestObserver).unwrap();
        std::fs::remove_dir(dest).unwrap();
    }

    #[test]
    fn round2_rollback_keeps_material_when_new_root_has_unexpected_data() {
        use std::os::windows::fs::OpenOptionsExt;
        let dest = tmp();
        let mut tx = begin(&dest);
        let data = dest.join("data");
        tx.record_created_dir(&data).unwrap();
        std::fs::create_dir(&data).unwrap();
        tx.confirm_created_dir(&data).unwrap();
        let personal = data.join("personal.txt");
        std::fs::write(&personal, b"keep").unwrap();
        assert!(
            tx.rollback(&EmptyTestObserver).is_err(),
            "rollback must not consume its journal while the new root is occupied"
        );
        assert!(Transaction::has_pending(&dest).unwrap());
        assert_eq!(std::fs::read(&personal).unwrap(), b"keep");
        std::fs::remove_file(personal).unwrap();
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .custom_flags(0x02000000)
            .open(&data)
            .unwrap();
        assert!(
            tx.rollback(&EmptyTestObserver).is_err(),
            "occupied directory must retain recovery material"
        );
        assert!(Transaction::has_pending(&dest).unwrap());
        drop(locked);
        Transaction::load_pending(&dest, true)
            .unwrap()
            .unwrap()
            .rollback(&EmptyTestObserver)
            .unwrap();
        assert!(std::fs::read_dir(&dest).unwrap().next().is_none());
        std::fs::remove_dir(dest).unwrap();
    }

    #[test]
    fn round2_transaction_tree_junction_is_rejected_without_touching_target() {
        use std::os::windows::process::CommandExt;
        let dest = tmp();
        let outside = tmp();
        let sentinel = outside.join("keep.txt");
        std::fs::write(&sentinel, b"keep").unwrap();
        let mut tx = begin(&dest);
        stage_all(&mut tx);
        let junction = tx.staging.join("new").join("foreign-junction");
        let result = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&outside)
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(Transaction::load_pending(&dest, true).is_err());
        assert!(tx.commit().is_err());
        assert!(tx.rollback(&EmptyTestObserver).is_err());
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep");
        assert!(!dest.join("drcom4scutGUI.exe").exists());
        std::fs::remove_dir(&junction).unwrap();
        Transaction::load_pending(&dest, true)
            .unwrap()
            .unwrap()
            .rollback(&EmptyTestObserver)
            .unwrap();
        assert!(!Transaction::has_pending(&dest).unwrap());
        std::fs::remove_file(sentinel).unwrap();
        std::fs::remove_dir(outside).unwrap();
        std::fs::remove_dir(dest).unwrap();
    }

    #[test]
    fn round2_initial_record_is_recoverable_after_process_exit() {
        const ROOT: &str = "TIDELINK_ROUND2_INITIAL_TEST_ROOT";
        if let Some(root) = std::env::var_os(ROOT) {
            let dest = Path::new(&root);
            let existed = dest.exists();
            if !existed {
                std::fs::create_dir(dest).unwrap();
            }
            let sid = "S-1-5-21-1-2-3-1001";
            let next = identity::InstallState::new_for_test(dest, sid);
            let _tx = Transaction::begin(dest, true, None, next, sid, existed).unwrap();
            std::process::exit(78);
        }
        for existed in [true, false] {
            let parent = tmp();
            let dest = parent.join("install");
            if existed {
                std::fs::create_dir(&dest).unwrap();
            }
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "install::transaction::tests::round2_initial_record_is_recoverable_after_process_exit"])
                .env(ROOT, &dest).status().unwrap();
            assert_eq!(status.code(), Some(78));
            Transaction::load_pending(&dest, true)
                .unwrap()
                .unwrap()
                .rollback(&EmptyTestObserver)
                .unwrap();
            assert!(!Transaction::has_pending(&dest).unwrap());
            assert_eq!(dest.exists(), existed);
            std::fs::create_dir_all(&dest).unwrap();
            for _ in 0..2 {
                begin(&dest).rollback(&EmptyTestObserver).unwrap();
            }
            std::fs::remove_dir(dest).unwrap();
            std::fs::remove_dir(parent).unwrap();
        }
    }

    #[test]
    fn second_transaction_cannot_replace_live_staging() {
        let dest = tmp();
        let mut tx = begin(&dest);
        tx.stage_file("drcom4scutGUI.exe", b"first").unwrap();
        assert!(Transaction::reject_pending(&dest).is_err());
        tx.rollback(&EmptyTestObserver).unwrap();
        std::fs::remove_dir(dest).unwrap();
    }

    #[test]
    fn applied_upgrade_can_be_rolled_back_until_final_commit() {
        let dest = tmp();
        std::fs::create_dir(dest.join("licenses")).unwrap();
        for rel in &MANAGED_FILES[..5] {
            std::fs::write(dest.join(rel), b"old").unwrap();
        }
        std::fs::write(dest.join("drcom4scutGUI.exe"), b"old").unwrap();
        identity::save_state(
            &dest.join("install-state.json"),
            &identity::InstallState::new_for_test(&dest, "S-1-5-21-1-2-3-1001"),
        )
        .unwrap();
        let mut tx = begin(&dest);
        stage_all(&mut tx);
        tx.commit().unwrap();
        assert_eq!(
            std::fs::read(dest.join("drcom4scutGUI.exe")).unwrap(),
            b"new"
        );
        tx.rollback(&EmptyTestObserver).unwrap();
        assert_eq!(
            std::fs::read(dest.join("drcom4scutGUI.exe")).unwrap(),
            b"old"
        );
        assert_eq!(std::fs::read(dest.join("uninstall.exe")).unwrap(), b"old");
        std::fs::remove_dir_all(dest).unwrap();
    }

    #[test]
    fn committed_upgrade_cannot_roll_back_and_keeps_user_data() {
        let dest = tmp();
        std::fs::create_dir(dest.join("licenses")).unwrap();
        for rel in &MANAGED_FILES[..5] {
            std::fs::write(dest.join(rel), b"old").unwrap();
        }
        std::fs::write(dest.join("drcom4scutGUI.exe"), b"old").unwrap();
        identity::save_state(
            &dest.join("install-state.json"),
            &identity::InstallState::new_for_test(&dest, "S-1-5-21-1-2-3-1001"),
        )
        .unwrap();
        std::fs::create_dir(dest.join("data")).unwrap();
        std::fs::write(dest.join("data/personal"), b"keep").unwrap();
        let mut tx = begin(&dest);
        assert!(tx.stage_file("data/personal", b"other").is_err());
        stage_all(&mut tx);
        tx.commit().unwrap();
        tx.start_entries(0).unwrap();
        tx.mark_entry_written(0).unwrap();
        tx.complete_entries(&EmptyTestObserver).unwrap();
        tx.finish(&EmptyTestObserver).unwrap();
        assert!(tx.rollback(&EmptyTestObserver).is_err());
        tx.cleanup(&EmptyTestObserver).unwrap();
        assert_eq!(std::fs::read(dest.join("data/personal")).unwrap(), b"keep");
        std::fs::remove_dir_all(dest).unwrap();
    }

    #[test]
    fn pin_for_dacl_update_restores_inherited_dacl_under_target_parent() {
        use crate::install::acl;
        use std::os::windows::fs::OpenOptionsExt;
        let root = tmp();
        let target_dir = root.join("licenses");
        let private_dir = root.join("private_licenses");
        std::fs::create_dir(&target_dir).unwrap();
        std::fs::create_dir(&private_dir).unwrap();
        acl::apply_install_tree(&target_dir).unwrap();
        acl::apply_sddl(&private_dir, acl::data_container_sddl().as_str()).unwrap();

        let target = target_dir.join("NOTICE.txt");
        std::fs::write(&target, b"old-notice").unwrap();
        let orig_dacl = acl::current_dacl(&target).unwrap();
        assert!(
            !acl::is_protected_dacl(&orig_dacl),
            "file created inside OICI folder should inherit unprotected DACL: {orig_dacl}"
        );
        assert!(orig_dacl.contains(";;;BU"), "expected inherited BU ACE: {orig_dacl}");

        let staged = private_dir.join("NOTICE.txt");
        std::fs::write(&staged, b"new-notice").unwrap();
        acl::apply_install_tree(&staged).unwrap();
        let staged_id = path_id(&staged).unwrap().unwrap();
        std::fs::remove_file(&target).unwrap();
        move_unoccupied(&staged, &target).unwrap();

        let guard = pin_for_dacl_update(&target, &staged_id).unwrap();
        // While pinned, delete/rename must be denied.
        let del_try = std::fs::OpenOptions::new()
            .access_mode(0x10000)
            .share_mode(7)
            .open(&target);
        assert!(del_try.is_err(), "pin_for_dacl_update must deny DELETE access");

        // Applying inherited DACL under target_dir while pinned must succeed and match orig_dacl.
        acl::apply_sddl(&target, &orig_dacl).unwrap();
        assert_eq!(acl::current_dacl(&target).unwrap(), orig_dacl);
        drop(guard);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn real_acl_upgrade_preserves_inherited_license_dacls_and_rollback_cleans_up() {
        use crate::install::{acl, sid as install_sid};
        if !install_sid::is_elevated() {
            // Setting O:BA recovery owner requires an elevated process.
            return;
        }
        let sid = "S-1-5-21-1-2-3-1001";
        let setup_v041_tree = |dest: &Path| {
            acl::apply_install_tree(dest).unwrap();
            let lic = dest.join("licenses");
            std::fs::create_dir(&lic).unwrap();
            acl::apply_install_tree(&lic).unwrap();
            for rel in ["drcom4scutGUI.exe", "uninstall.exe"] {
                let p = dest.join(rel);
                std::fs::write(&p, b"old-bin").unwrap();
                acl::apply_install_tree(&p).unwrap();
            }
            for rel in [
                "licenses/NOTICE.txt",
                "licenses/GPL-3.0.txt",
                "licenses/lucide-LICENSE",
            ] {
                // Created normally under licenses/ so they carry inherited D:AI(A;ID;...BU)
                // exactly like real 0.4.1 installations.
                std::fs::write(dest.join(rel), b"old-lic").unwrap();
            }
            let st_path = dest.join("install-state.json");
            identity::save_state(&st_path, &identity::InstallState::new_for_test(dest, sid))
                .unwrap();
            acl::apply_install_tree(&st_path).unwrap();
        };

        // 1. Full real-ACL upgrade commit + cleanup.
        {
            let dest = tmp();
            setup_v041_tree(&dest);
            let orig_notice_dacl = acl::current_dacl(&dest.join("licenses/NOTICE.txt")).unwrap();
            assert!(!acl::is_protected_dacl(&orig_notice_dacl));
            assert!(orig_notice_dacl.contains(";;;BU"));
            let orig_gui_dacl = acl::current_dacl(&dest.join("drcom4scutGUI.exe")).unwrap();
            assert!(acl::is_protected_dacl(&orig_gui_dacl));

            let before = snapshot(&dest, true).unwrap();
            let prev = identity::load_state(&dest.join("install-state.json")).unwrap();
            let mut next = prev.clone();
            next.version = crate::install::APP_VERSION.into();
            let mut tx = Transaction::begin_frozen(
                &dest,
                false,
                Some(prev),
                next.clone(),
                sid,
                true,
                before,
            )
            .unwrap();
            tx.save_entries(&Vec::<String>::new()).unwrap();
            for rel in &MANAGED_FILES[..5] {
                tx.stage_file(rel, b"new-042").unwrap();
            }
            tx.stage_file(
                "install-state.json",
                &serde_json::to_vec_pretty(&next).unwrap(),
            )
            .unwrap();
            tx.commit().unwrap();
            tx.start_entries(0).unwrap();
            tx.mark_entry_written(0).unwrap();
            tx.complete_entries(&EmptyTestObserver).unwrap();
            tx.finish(&EmptyTestObserver).unwrap();
            tx.cleanup(&EmptyTestObserver).unwrap();

            assert_eq!(std::fs::read(dest.join("licenses/NOTICE.txt")).unwrap(), b"new-042");
            assert_eq!(
                acl::current_dacl(&dest.join("licenses/NOTICE.txt")).unwrap(),
                orig_notice_dacl
            );
            assert_eq!(
                acl::current_dacl(&dest.join("drcom4scutGUI.exe")).unwrap(),
                orig_gui_dacl
            );
            assert!(Transaction::pending_path(&dest).unwrap().is_none());
            std::fs::remove_dir_all(dest).unwrap();
        }

        // 2. Full real-ACL upgrade rollback + cleanup.
        {
            let dest = tmp();
            setup_v041_tree(&dest);
            let orig_notice_dacl = acl::current_dacl(&dest.join("licenses/NOTICE.txt")).unwrap();
            let before = snapshot(&dest, true).unwrap();
            let prev = identity::load_state(&dest.join("install-state.json")).unwrap();
            let mut next = prev.clone();
            next.version = crate::install::APP_VERSION.into();
            let mut tx = Transaction::begin_frozen(
                &dest,
                false,
                Some(prev),
                next.clone(),
                sid,
                true,
                before,
            )
            .unwrap();
            tx.save_entries(&Vec::<String>::new()).unwrap();
            for rel in &MANAGED_FILES[..5] {
                tx.stage_file(rel, b"new-042").unwrap();
            }
            tx.stage_file(
                "install-state.json",
                &serde_json::to_vec_pretty(&next).unwrap(),
            )
            .unwrap();
            tx.commit().unwrap();
            tx.rollback(&EmptyTestObserver).unwrap();

            assert_eq!(std::fs::read(dest.join("licenses/NOTICE.txt")).unwrap(), b"old-lic");
            assert_eq!(
                acl::current_dacl(&dest.join("licenses/NOTICE.txt")).unwrap(),
                orig_notice_dacl
            );
            assert!(Transaction::pending_path(&dest).unwrap().is_none());
            std::fs::remove_dir_all(dest).unwrap();
        }
    }

    #[test]
    fn cleanup_retries_transient_sharing_violation_and_rejects_permanent_lock() {
        use std::os::windows::fs::OpenOptionsExt;
        // 1. Transient lock released after 80 ms must recover cleanly.
        {
            let dest = tmp();
            std::fs::create_dir(dest.join("licenses")).unwrap();
            for rel in &MANAGED_FILES[..5] {
                std::fs::write(dest.join(rel), b"old").unwrap();
            }
            identity::save_state(
                &dest.join("install-state.json"),
                &identity::InstallState::new_for_test(&dest, "S-1-5-21-1-2-3-1001"),
            )
            .unwrap();
            let mut tx = begin(&dest);
            stage_all(&mut tx);
            tx.commit().unwrap();
            tx.start_entries(0).unwrap();
            tx.mark_entry_written(0).unwrap();
            tx.complete_entries(&EmptyTestObserver).unwrap();
            tx.finish(&EmptyTestObserver).unwrap();

            let locked_path = tx.staging.join("old/drcom4scutGUI.exe");
            let lock = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&locked_path)
                .unwrap();
            let releaser = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(80));
                drop(lock);
            });
            tx.cleanup(&EmptyTestObserver).unwrap();
            releaser.join().unwrap();
            assert!(Transaction::pending_path(&dest).unwrap().is_none());
            std::fs::remove_dir_all(dest).unwrap();
        }

        // 2. Permanent lock must still fail and preserve staging directory.
        {
            let dest = tmp();
            std::fs::create_dir(dest.join("licenses")).unwrap();
            for rel in &MANAGED_FILES[..5] {
                std::fs::write(dest.join(rel), b"old").unwrap();
            }
            identity::save_state(
                &dest.join("install-state.json"),
                &identity::InstallState::new_for_test(&dest, "S-1-5-21-1-2-3-1001"),
            )
            .unwrap();
            let mut tx = begin(&dest);
            stage_all(&mut tx);
            tx.commit().unwrap();
            tx.start_entries(0).unwrap();
            tx.mark_entry_written(0).unwrap();
            tx.complete_entries(&EmptyTestObserver).unwrap();
            tx.finish(&EmptyTestObserver).unwrap();

            let locked_path = tx.staging.join("old/drcom4scutGUI.exe");
            let lock = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&locked_path)
                .unwrap();
            let err = tx.cleanup(&EmptyTestObserver).unwrap_err();
            assert!(
                err.contains("事务已结束，清理待重试"),
                "expected sharing violation error, got: {err}"
            );
            drop(lock);
            assert!(Transaction::pending_path(&dest).unwrap().is_some());
            std::fs::remove_dir_all(dest).unwrap();
        }
    }
}
