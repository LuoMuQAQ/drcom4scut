//! Format 4 lifecycle, unified entry observation/action state, rollback
//! capability preflight, and verified legacy cleanup inventory.
use super::super::driver::sha256_hex;
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;

pub(super) const SEALS: [&str; 4] = ["ready.seal", "intent.seal", "committed.seal", "rolled.seal"];
pub(super) const ENTRY_STATE_FILE: &str = "entry-state.json";
pub(super) const ENTRY_STATE_NEXT: &str = "entry-state.next";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::install) enum EntryExpectation {
    Original,
    Updated,
    /// Resolve direction strictly from verified disk phase (never from entry equality).
    Terminal,
    /// Strictly an empty cleanup residue where no journal or snapshot remains.
    EmptyResidue,
}

pub(in crate::install) trait EntryObserver {
    fn verify(&self, tx: &Transaction, expectation: EntryExpectation) -> Result<(), String>;
    fn pin_links(&self, _tx: &Transaction) -> Result<Vec<File>, String> {
        Ok(Vec::new())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(in crate::install) enum EntryStatePhase {
    ArmedNone,
    Writing,
    Written,
    Compensating,
    Restored,
    ConflictUnwritten,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::install) struct EntryState {
    pub format: u32,
    pub transaction_id: String,
    pub staging_id: ObjectId,
    pub seal_id: ObjectId,
    pub plan_hash: String,
    pub entries_hash: String,
    pub step_count: usize,
    pub seq: u64,
    pub phase: EntryStatePhase,
    pub armed_step: Option<usize>,
    pub completed_steps: usize,
    pub undo_armed_step: Option<usize>,
    pub undo_completed: usize,
    pub conflict_reason: Option<String>,
    /// ObjectIds captured when this transaction wrote shortcuts (keyed by link index).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub link_ids: BTreeMap<usize, ObjectId>,
}

pub(in crate::install) struct EntryGuards {
    #[allow(dead_code)]
    pub material: Vec<File>,
    pub progress: Vec<File>,
}

impl EntryGuards {
    pub(in crate::install) fn release_progress(&mut self) {
        self.progress.clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::install) enum RollbackItemState {
    NotApplied,
    DisplacedOnly,
    AppliedNew,
    UndoStaged,
    Restored,
}

#[derive(Debug, Clone)]
pub(in crate::install) struct RollbackPlan {
    pub items: Vec<RollbackItemState>,
    pub need_undo_root: bool,
    pub need_undo_licenses: bool,
    pub need_target_licenses: bool,
    pub move_sources: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub(super) struct LegacyInventory {
    pub files: BTreeMap<String, (ObjectId, String)>,
    pub dirs: BTreeMap<String, ObjectId>,
    pub staging_id: ObjectId,
    pub root_id: ObjectId,
}

pub(super) const LEGACY_WITNESS_FILE: &str = "legacy-state.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct LegacyWitness {
    pub format: u32,
    pub transaction_id: String,
    pub install_dir: PathBuf,
    pub staging_id: ObjectId,
    pub root_id: ObjectId,
    pub journal_id: ObjectId,
    pub journal: FileEvidence,
    pub files: BTreeMap<String, FileEvidence>,
    pub dirs: BTreeMap<String, ObjectId>,
    pub entries: Option<LegacyEntries>,
    pub targets: Vec<LegacyTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_sid: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manifest: Vec<ExpectedFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<identity::InstallState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<identity::InstallState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entries_started: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entries_completed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_started: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolled_back: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct LegacyEntries {
    pub evidence: FileEvidence,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct LegacyTarget {
    pub relative: String,
    pub changed: bool,
    pub old_hash: Option<String>,
    pub new_hash: Option<String>,
    pub adopted: Option<FileEvidence>,
    pub state: LegacyTargetState,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum LegacyTargetState {
    Unchanged,
    Original,
    AppliedNew,
    Absent,
}

#[derive(Debug, Clone)]
pub(super) struct LegacyContinuity {
    pub witness: LegacyWitness,
    pub witness_ev: FileEvidence,
    pub journal_ev: FileEvidence,
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Structural self-consistency invariants for a sole-witness recovery
/// (`journal.json` absent; only `legacy-state.json` remains).
pub(super) fn validate_sole_witness_structure(
    w: &LegacyWitness,
    is_committed: bool,
    dest: &Path,
) -> Result<(), String> {
    if w.format != 1 || w.journal_id != w.journal.id {
        return Err("旧格式兼容见证日志身份不一致，已保留现场".into());
    }
    if w.targets.len() != MANAGED_FILES.len()
        || w.targets
            .iter()
            .zip(MANAGED_FILES)
            .any(|(t, rel)| t.relative != *rel)
    {
        return Err("旧格式兼容见证目标清单不完整或顺序无效，已保留现场".into());
    }
    if is_committed {
        if w.committed != Some(true) || w.rolled_back == Some(true) {
            return Err("旧格式兼容见证终态与清理目录前缀冲突，已保留现场".into());
        }
    } else if w.committed != Some(false) || !matches!(w.rolled_back, Some(true) | Some(false)) {
        return Err("旧格式兼容见证终态与清理目录前缀冲突，已保留现场".into());
    }
    for (i, t) in w.targets.iter().enumerate() {
        let rel = MANAGED_FILES[i];
        if t.changed && t.state == LegacyTargetState::Unchanged {
            return Err(format!("旧格式兼容见证变更目标状态无效：{rel}，已保留现场"));
        }
        if !t.changed && t.state != LegacyTargetState::Unchanged {
            return Err(format!("旧格式兼容见证未变更目标状态无效：{rel}，已保留现场"));
        }
    }
    if is_committed {
        if w.next.is_none()
            || w.files_started != Some(true)
            || w.entries_started != Some(true)
            || w.entries_completed != Some(true)
        {
            return Err("旧格式兼容见证已提交进度标志不完整，已保留现场".into());
        }
        for t in &w.targets {
            let Some(new_hash) = t.new_hash.as_deref() else {
                return Err(format!(
                    "旧格式兼容见证已提交目标缺少新摘要：{}，已保留现场",
                    t.relative
                ));
            };
            if !t.changed
                || !is_sha256_hex(new_hash)
                || t.state == LegacyTargetState::Absent
                || !t.adopted.as_ref().is_some_and(|a| a.hash == new_hash)
            {
                return Err(format!(
                    "旧格式兼容见证已提交目标摘要或对象证据无效：{}，已保留现场",
                    t.relative
                ));
            }
            if t.old_hash.is_some() != w.previous.is_some()
                || t.old_hash.as_deref().is_some_and(|h| !is_sha256_hex(h))
            {
                return Err(format!(
                    "旧格式兼容见证已提交目标旧摘要无效：{}，已保留现场",
                    t.relative
                ));
            }
        }
    } else {
        if w.previous.is_none() && w.targets.iter().any(|t| t.old_hash.is_some()) {
            return Err("旧格式兼容见证新装回滚包含未知旧摘要，已保留现场".into());
        }
        for t in &w.targets {
            if t.changed {
                let Some(new_hash) = t.new_hash.as_deref() else {
                    return Err(format!(
                        "旧格式兼容见证变更目标缺少新摘要：{}，已保留现场",
                        t.relative
                    ));
                };
                if !is_sha256_hex(new_hash)
                    || t.old_hash.as_deref().is_some_and(|h| !is_sha256_hex(h))
                {
                    return Err(format!(
                        "旧格式兼容见证目标摘要无效：{}，已保留现场",
                        t.relative
                    ));
                }
            }
        }
        if w.files_started == Some(false)
            && (w.entries_started == Some(true) || w.targets.iter().any(|t| t.changed))
        {
            return Err("旧格式兼容见证未进入文件阶段却包含变更或入口进度，已保留现场".into());
        }
    }
    if w.manifest.is_empty() {
        if is_committed || w.files_started == Some(true) {
            return Err("旧格式兼容见证缺少载荷清单，已保留现场".into());
        }
    } else if w.manifest.len() != MANAGED_FILES.len() {
        return Err("旧格式兼容见证载荷清单长度无效，已保留现场".into());
    } else {
        for (expected, rel) in w.manifest.iter().zip(MANAGED_FILES) {
            if expected.relative != *rel || !is_sha256_hex(&expected.hash) {
                return Err("旧格式兼容见证载荷清单无效，已保留现场".into());
            }
        }
    }
    if let Some(entries) = &w.entries {
        if super::super::driver::sha256_hex(&entries.bytes) != entries.evidence.hash
            || entries.bytes.len() as u64 != entries.evidence.len
        {
            return Err("旧格式兼容见证入口快照证据不一致，已保留现场".into());
        }
    }
    let active = is_committed
        || w.files_started == Some(true)
        || w.entries_started == Some(true)
        || w.targets.iter().any(|t| t.changed);
    if active {
        if !w
            .data_sid
            .as_deref()
            .is_some_and(super::super::sid::is_plausible_sid)
        {
            return Err("旧格式兼容见证用户身份无效，已保留现场".into());
        }
        if w.entries.is_none() {
            return Err("旧格式兼容见证缺少入口快照，已保留现场".into());
        }
    }
    let next = w
        .next
        .as_ref()
        .ok_or("旧格式兼容见证缺少预期安装身份，已保留现场")?;
    super::super::identity::validate_state(next)?;
    if !super::super::identity::state_matches_dir(next, dest)
        || next.version != super::super::APP_VERSION
        || next.state_version != super::super::identity::STATE_VERSION
        || !super::super::sid::is_plausible_sid(&next.origin_sid)
    {
        return Err("旧格式兼容见证预期身份不一致，已保留现场".into());
    }
    if let Some(prev) = &w.previous {
        super::super::identity::validate_state(prev)?;
        if !super::super::identity::state_matches_dir(prev, dest)
            || prev.install_id != next.install_id
            || prev.origin_sid != next.origin_sid
        {
            return Err("旧格式兼容见证安装身份不一致，已保留现场".into());
        }
    }
    Ok(())
}

/// Disk-terminal verification for all six witness targets (including
/// `changed == false` unchanged targets) plus fresh-root cleanliness.
pub(super) fn verify_sole_witness_disk(
    dest: &Path,
    staging: &Path,
    w: &LegacyWitness,
    committed: bool,
) -> Result<(), String> {
    for t in &w.targets {
        let path = dest.join(&t.relative);
        if t.changed {
            if committed {
                let new_hash = t
                    .new_hash
                    .as_deref()
                    .ok_or_else(|| format!("旧格式单见证已提交目标缺少摘要：{}，已保留现场", t.relative))?;
                let ev = evidence(&path)?.ok_or_else(|| {
                    format!("旧格式单见证已提交目标缺失：{}，已保留现场", t.relative)
                })?;
                if ev.hash != new_hash {
                    return Err(format!(
                        "旧格式单见证已提交目标内容不符：{}，已保留现场",
                        t.relative
                    ));
                }
                let adopted = t.adopted.as_ref().ok_or_else(|| {
                    format!(
                        "旧格式单见证已提交目标缺少对象证据：{}，已保留现场",
                        t.relative
                    )
                })?;
                if &ev != adopted {
                    return Err(format!(
                        "旧格式单见证已提交目标对象身份不一致：{}，已保留现场",
                        t.relative
                    ));
                }
            } else {
                match &t.old_hash {
                    None => {
                        if evidence(&path)?.is_some() {
                            return Err(format!(
                                "旧格式单见证回滚终态仍存在新装目标：{}，已保留现场",
                                t.relative
                            ));
                        }
                    }
                    Some(old_hash) => {
                        let ev = evidence(&path)?.ok_or_else(|| {
                            format!("旧格式单见证回滚终态目标缺失：{}，已保留现场", t.relative)
                        })?;
                        if &ev.hash != old_hash {
                            return Err(format!(
                                "旧格式单见证回滚终态目标内容不符：{}，已保留现场",
                                t.relative
                            ));
                        }
                        let expected_id = match t.state {
                            LegacyTargetState::Original => t
                                .adopted
                                .as_ref()
                                .ok_or_else(|| {
                                    format!(
                                        "旧格式单见证回滚目标缺少原对象证据：{}，已保留现场",
                                        t.relative
                                    )
                                })?
                                .id
                                .clone(),
                            LegacyTargetState::AppliedNew | LegacyTargetState::Absent => w
                                .files
                                .get(&format!("old/{}", t.relative))
                                .ok_or_else(|| {
                                    format!(
                                        "旧格式单见证回滚缺少旧副本证据：{}，已保留现场",
                                        t.relative
                                    )
                                })?
                                .id
                                .clone(),
                            LegacyTargetState::Unchanged => {
                                return Err(format!(
                                    "旧格式单见证变更目标状态无效：{}，已保留现场",
                                    t.relative
                                ))
                            }
                        };
                        if ev.id != expected_id {
                            return Err(format!(
                                "旧格式单见证回滚终态目标对象身份不符：{}，已保留现场",
                                t.relative
                            ));
                        }
                    }
                }
            }
        } else {
            let actual = evidence(&path)?;
            if actual != t.adopted {
                return Err(format!(
                    "旧格式单见证终态未变更目标证据冲突：{}，已保留现场",
                    t.relative
                ));
            }
        }
    }
    if !committed && w.previous.is_none() {
        check_path(dest)?;
        for entry in fs::read_dir(dest).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            check_path(&path)?;
            if path == staging {
                continue;
            }
            // Existing empty directories (e.g. licenses created by a previous
            // step) contain no user data and are left untouched; any file or
            // unknown non-empty object blocks cleanup and preserves evidence.
            let ty = entry.file_type().map_err(|e| e.to_string())?;
            if !ty.is_dir() || !empty_dirs_only(&path)? {
                return Err(format!(
                    "旧格式单见证新装回滚终态根目录出现其他对象，已保留现场：{}",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

fn empty_dirs_only(path: &Path) -> Result<bool, String> {
    for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let child = entry.path();
        check_path(&child)?;
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        if !ty.is_dir() || !empty_dirs_only(&child)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn pin(path: &Path, dir: bool, id: Option<&ObjectId>) -> Result<File, String> {
    check_path(path)?;
    let f = fs::OpenOptions::new()
        .read(true)
        // Allow child creation/rename via the directory, never its deletion.
        .share_mode(if dir { 3 } else { 1 })
        .custom_flags(0x02200000)
        .open(path)
        .map_err(|e| {
            format!(
                "无法保护 {}：{e}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        })?;
    let actual = object_id(&f)?;
    if id.is_some_and(|v| v != &actual) || f.metadata().map_err(|e| e.to_string())?.is_dir() != dir
    {
        return Err("保护对象的身份或类型改变，已停止操作".into());
    }
    Ok(f)
}

fn probe_movable(path: &Path) -> Result<(), String> {
    check_path(path)?;
    let f = fs::OpenOptions::new()
        .access_mode(0x10000) // DELETE
        .share_mode(7)
        .custom_flags(0x00200000)
        .open(path)
        .map_err(|e| format!("待移动对象被占用或不可访问 {}：{e}", path.display()))?;
    if f.metadata().map_err(|e| e.to_string())?.is_dir() {
        return Err(format!("待移动对象类型冲突（目录）：{}", path.display()));
    }
    drop(f);
    Ok(())
}

fn verify_absent_slot(path: &Path, label: &str) -> Result<(), String> {
    check_path(path)?;
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(format!("目标槽位已被占用，拒绝覆盖：{label}")),
        Err(e) => Err(format!("无法核验目标槽位 {label}：{e}")),
    }
}

impl Transaction {
    pub(super) fn pin_progress_pair(&self) -> Result<Vec<File>, String> {
        let mut pins = Vec::new();
        for name in ["journal.json", "checkpoint.json"] {
            pins.push(pin(
                &self.staging.join(name),
                false,
                Some(
                    self.journal
                        .owned
                        .get(name)
                        .ok_or_else(|| format!("缺少进度记录归属：{name}"))?,
                ),
            )?);
        }
        Ok(pins)
    }

    pub(super) fn pin_intent_seal(&self) -> Result<File, String> {
        pin(
            &self.staging.join("intent.seal"),
            false,
            Some(self.journal.seal_id.as_ref().ok_or("缺少 intent.seal 归属")?),
        )
    }

    /// Continuous protection for the current entry-action evidence: the dual
    /// progress pair plus the published entry-state.json. Pins are acquired
    /// before any test/observation window and re-acquired after every
    /// verified state publication.
    pub(super) fn pin_entry_evidence(&self) -> Result<Vec<File>, String> {
        let mut pins = self.pin_progress_pair()?;
        if let Some(id) = &self.journal.entry_state_id {
            pins.push(pin(
                &self.staging.join(ENTRY_STATE_FILE),
                false,
                Some(id),
            )?);
        } else if path_id(&self.staging.join(ENTRY_STATE_FILE))?.is_some() {
            return Err("存在未登记的入口动作记录 entry-state.json，已保留".into());
        }
        Ok(pins)
    }

    fn check_step_pins_held(&self) -> Result<(), String> {
        if self.journal.format != 4 {
            return Ok(());
        }
        let mut expected = vec![
            self.journal
                .owned
                .get("journal.json")
                .ok_or("缺少进度记录归属：journal.json")?
                .clone(),
            self.journal
                .owned
                .get("checkpoint.json")
                .ok_or("缺少进度记录归属：checkpoint.json")?
                .clone(),
        ];
        if let Some(es_id) = &self.journal.entry_state_id {
            expected.push(es_id.clone());
        }
        if self.step_pins.len() != expected.len() {
            return Err("动作证据持续保护句柄未就绪，已停止操作".into());
        }
        for (handle, exp) in self.step_pins.iter().zip(&expected) {
            if object_id(handle)? != *exp {
                return Err("动作证据持续保护句柄身份不匹配，已停止操作".into());
            }
        }
        Ok(())
    }

    pub(in crate::install) fn ensure_step_pins(&mut self) -> Result<(), String> {
        if self.journal.format != 4 {
            return Ok(());
        }
        if self.check_step_pins_held().is_err() {
            self.step_pins.clear();
            self.step_pins = self.pin_entry_evidence()?;
            self.check_step_pins_held()?;
        }
        Ok(())
    }

    /// Revalidate complete recovery capability and current entry evidence
    /// while protected handles are held, immediately before an entry action.
    pub(in crate::install) fn verify_step_preconditions(
        &self,
        phase: EntryStatePhase,
        armed: Option<usize>,
        undo_armed: Option<usize>,
    ) -> Result<(), String> {
        self.check_step_pins_held()?;
        self.verify_recovery()?;
        let es = self
            .load_entry_state()?
            .ok_or("缺少入口动作记录 entry-state.json，已保留")?;
        if es.phase != phase || es.armed_step != armed || es.undo_armed_step != undo_armed {
            return Err("入口动作记录与即将执行的步骤不一致，已停止操作".into());
        }
        let plan = self.build_rollback_plan()?;
        if !plan
            .items
            .iter()
            .all(|s| *s == RollbackItemState::AppliedNew)
        {
            return Err("入口执行前回滚能力不完整，已停止操作".into());
        }
        // NOTE: source movability is intentionally not re-probed here: the
        // entry guards deliberately hold FILE_SHARE_READ pins on our own
        // swap/target objects to prevent substitution while actions run.
        // build_rollback_plan above already verifies undo-slot absence, owned
        // undo directories and complete identity/evidence for every item.
        Ok(())
    }

    pub(super) fn cleaning(&self) -> bool {
        self.staging
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with(CLEANING))
    }

    pub(in crate::install) fn is_empty_residue(&self) -> bool {
        self.residue
            && self.journal.format != 0
            && self.legacy.is_none()
            && !self.staging.join("journal.json").exists()
            && !self.staging.join(LEGACY_WITNESS_FILE).exists()
            && check_tree(&self.staging, &[]).is_ok()
    }

    pub(super) fn seal_name(&self) -> Option<&'static str> {
        let j = &self.journal;
        if j.format != 4 {
            return None;
        }
        if j.committed {
            Some("committed.seal")
        } else if j.rolled_back {
            Some("rolled.seal")
        } else if j.entries_started {
            Some("intent.seal")
        } else if j.files_started {
            Some("ready.seal")
        } else {
            None
        }
    }

    fn seal_bytes(&self) -> Result<Vec<u8>, String> {
        let j = &self.journal;
        serde_json::to_vec(&serde_json::json!({
            "format":4,"transactionId":j.transaction_id,"root":j.install_dir,
            "rootId":j.root_id,"stagingId":j.staging_id,"id":j.seal_id,
            "plan":sha256_hex(&self.plan_bytes()?),"entries":j.entries_hash
        }))
        .map_err(|e| e.to_string())
    }

    pub(super) fn create_seal(&mut self, name: &str) -> Result<(), String> {
        let temp = self.staging.join("phase.next");
        let mut f = new_recovery_file(&temp, self.skip_acl)?;
        self.journal.seal_id = Some(object_id(&f)?);
        #[cfg(test)]
        test_phase("seal-created");
        let bytes = self.seal_bytes()?;
        f.write_all(&bytes[..1]).map_err(|e| e.to_string())?;
        #[cfg(test)]
        test_phase("seal-partial");
        f.write_all(&bytes[1..])
            .and_then(|_| f.sync_all())
            .map_err(|e| e.to_string())?;
        drop(f);
        #[cfg(test)]
        test_phase("seal-synced");
        self.move_seal("phase.next", name)?;
        #[cfg(test)]
        test_phase("seal-ready");
        Ok(())
    }

    fn check_seal_file(&self, name: &str) -> Result<(), String> {
        let path = self.staging.join(name);
        let f = pin(&path, false, self.journal.seal_id.as_ref())?;
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&path)?;
        }
        if self.journal.seal_id.is_none()
            || fs::read(&path).map_err(|e| e.to_string())? != self.seal_bytes()?
        {
            return Err(format!("阶段凭据损坏或不属于本事务：{name}"));
        }
        drop(f);
        Ok(())
    }

    pub(super) fn move_seal(&self, from: &str, to: &str) -> Result<(), String> {
        self.check_seal_file(from)?;
        move_unoccupied(&self.staging.join(from), &self.staging.join(to))
            .map_err(|e| format!("阶段发布失败 {from} → {to}：{e}"))?;
        self.check_seal_file(to)
    }

    // ---- Entry action execution state (format 4, R4-C) ----

    pub(super) fn create_entry_state(&mut self, step_count: usize) -> Result<(), String> {
        if self.journal.format != 4 {
            return Ok(());
        }
        let j = &self.journal;
        let staging_id = j.staging_id.clone().ok_or("缺少事务目录 ID")?;
        let seal_id = j.seal_id.clone().ok_or("缺少阶段凭据 ID")?;
        let entries_hash = j.entries_hash.clone().ok_or("缺少入口快照摘要")?;
        let plan_hash = sha256_hex(&self.plan_bytes()?);
        let state = EntryState {
            format: 4,
            transaction_id: j.transaction_id.clone(),
            staging_id,
            seal_id,
            plan_hash,
            entries_hash,
            step_count,
            seq: 0,
            phase: EntryStatePhase::ArmedNone,
            armed_step: None,
            completed_steps: 0,
            undo_armed_step: None,
            undo_completed: 0,
            conflict_reason: None,
            link_ids: BTreeMap::new(),
        };
        let bytes = serde_json::to_vec(&state).map_err(|e| e.to_string())?;
        let path = self.staging.join(ENTRY_STATE_FILE);
        let id = durable_write(&path, &bytes, self.skip_acl)?;
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&path)?;
        }
        self.journal.entry_state_id = Some(id.clone());
        self.journal.entry_state_hash = Some(sha256_hex(&bytes));
        self.journal.entry_seq = 0;
        self.journal.owned.insert(ENTRY_STATE_FILE.into(), id);
        Ok(())
    }

    pub(in crate::install) fn load_entry_state(&self) -> Result<Option<EntryState>, String> {
        if self.journal.format != 4 {
            return Ok(None);
        }
        let path = self.staging.join(ENTRY_STATE_FILE);
        let exists = path_id(&path)?;
        let Some(expected_id) = &self.journal.entry_state_id else {
            if exists.is_some() {
                return Err("存在未登记的入口动作记录 entry-state.json，已保留".into());
            }
            return Ok(None);
        };
        let Some(actual_id) = exists else {
            if self.cleaning() && (self.journal.committed || self.journal.rolled_back) {
                return Ok(None);
            }
            return Err("缺少入口动作记录 entry-state.json，已保留现场".into());
        };
        if &actual_id != expected_id
            || self.journal.owned.get(ENTRY_STATE_FILE) != Some(expected_id)
        {
            return Err("入口动作记录 entry-state.json 身份不符，已保留".into());
        }
        let _lock = pin(&path, false, Some(expected_id))?;
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&path)?;
        }
        let bytes = fs::read(&path).map_err(|e| format!("无法读取入口动作记录：{e}"))?;
        let actual_hash = sha256_hex(&bytes);
        if self.journal.entry_state_hash.as_deref() != Some(actual_hash.as_str()) {
            return Err("入口动作记录摘要与进度不符，已保留现场".into());
        }
        let state: EntryState =
            serde_json::from_slice(&bytes).map_err(|e| format!("入口动作记录损坏：{e}"))?;
        let plan_hash = sha256_hex(&self.plan_bytes()?);
        if state.format != 4
            || state.transaction_id != self.journal.transaction_id
            || Some(&state.staging_id) != self.journal.staging_id.as_ref()
            || Some(&state.seal_id) != self.journal.seal_id.as_ref()
            || state.plan_hash != plan_hash
            || Some(&state.entries_hash) != self.journal.entries_hash.as_ref()
            || state.seq != self.journal.entry_seq
            || state.completed_steps > state.step_count
            || state.undo_completed > state.step_count
            || state.armed_step.is_some_and(|s| s >= state.step_count)
            || state.undo_armed_step.is_some_and(|s| s >= state.step_count)
        {
            return Err("入口动作记录与事务不匹配，已保留现场".into());
        }
        Ok(Some(state))
    }

    pub(super) fn verify_entry_state_file(&self) -> Result<(), String> {
        if self.journal.format != 4 {
            if path_id(&self.staging.join(ENTRY_STATE_FILE))?.is_some()
                || path_id(&self.staging.join(ENTRY_STATE_NEXT))?.is_some()
            {
                return Err("旧格式事务包含未知 entry-state 文件，已保留".into());
            }
            return Ok(());
        }
        if path_id(&self.staging.join(ENTRY_STATE_NEXT))?.is_some() {
            return Err("存在未确认的入口动作临时文件 entry-state.next，已保留".into());
        }
        let _ = self.load_entry_state()?;
        Ok(())
    }

    fn update_entry_state(&mut self, mut next: EntryState) -> Result<(), String> {
        // Release our own evidence handles before any verified replacement.
        self.step_pins.clear();
        if self.journal.format != 4 || self.cleanup_only() {
            return Err("入口动作记录阶段无效".into());
        }
        let old_id = self
            .journal
            .entry_state_id
            .clone()
            .ok_or("缺少原入口动作记录 ID")?;
        let old_hash = self
            .journal
            .entry_state_hash
            .clone()
            .ok_or("缺少原入口动作记录摘要")?;
        if next.seq != self.journal.entry_seq + 1 {
            return Err("入口动作序号必须严格递增".into());
        }
        let path = self.staging.join(ENTRY_STATE_FILE);
        let temp = self.staging.join(ENTRY_STATE_NEXT);
        let bytes = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        let new_id = durable_write(&temp, &bytes, self.skip_acl)?;
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&temp)?;
        }
        let new_hash = sha256_hex(&bytes);
        // Replace old entry-state.json strictly by verified handle, then bind
        // the new ObjectId/hash/seq into both journal.json and checkpoint.json.
        delete_verified_strict(&path, Some(&old_id), Some(&old_hash), false, true)?;
        #[cfg(test)]
        test_phase("entry-state-old-removed");
        move_unoccupied(&temp, &path).map_err(|e| format!("发布入口动作记录失败：{e}"))?;
        if path_id(&path)?.as_ref() != Some(&new_id) {
            return Err("入口动作记录发布后身份变化".into());
        }
        #[cfg(test)]
        test_phase("entry-state-replaced");
        next.seq = self.journal.entry_seq + 1;
        self.journal.entry_state_id = Some(new_id.clone());
        self.journal.entry_state_hash = Some(new_hash);
        self.journal.entry_seq = next.seq;
        self.journal.owned.insert(ENTRY_STATE_FILE.into(), new_id);
        self.persist()?;
        // Handoff complete: re-acquire protection on the new evidence before
        // exposing the published state to any observer/test window.
        self.step_pins = self.pin_entry_evidence()?;
        self.verify_recovery()?;
        // Re-read through the hash/ID verifier before exposing the published
        // action record to any further step or test handoff window.
        let _ = self.load_entry_state()?;
        #[cfg(test)]
        test_phase("entry-state-persisted");
        Ok(())
    }

    pub(in crate::install) fn arm_entry_step(&mut self, step: usize, completed: usize) -> Result<(), String> {
        let mut s = self.load_entry_state()?.ok_or("缺少入口动作记录")?;
        if step != completed
            || step >= s.step_count
            || !matches!(s.phase, EntryStatePhase::ArmedNone | EntryStatePhase::Writing)
        {
            return Err("入口正向动作授权状态无效".into());
        }
        s.seq += 1;
        s.phase = EntryStatePhase::Writing;
        s.armed_step = Some(step);
        s.completed_steps = completed;
        s.undo_armed_step = None;
        s.undo_completed = 0;
        self.update_entry_state(s)
    }

    #[allow(dead_code)]
    pub(in crate::install) fn complete_entry_step(&mut self, step: usize) -> Result<(), String> {
        self.complete_entry_step_with_link(step, None)
    }

    pub(in crate::install) fn complete_entry_step_with_link(
        &mut self,
        step: usize,
        link_id: Option<(usize, ObjectId)>,
    ) -> Result<(), String> {
        let mut s = self.load_entry_state()?.ok_or("缺少入口动作记录")?;
        if s.phase != EntryStatePhase::Writing || s.armed_step != Some(step) || s.completed_steps != step {
            return Err("入口正向动作完成状态无效".into());
        }
        if let Some((idx, id)) = link_id {
            s.link_ids.insert(idx, id);
        }
        s.seq += 1;
        s.completed_steps = step + 1;
        s.armed_step = None;
        s.phase = if s.completed_steps == s.step_count {
            EntryStatePhase::Written
        } else {
            EntryStatePhase::Writing
        };
        self.update_entry_state(s)
    }

    pub(in crate::install) fn mark_entry_written(&mut self, step_count: usize) -> Result<(), String> {
        let mut s = self.load_entry_state()?.ok_or("缺少入口动作记录")?;
        if s.step_count != step_count || s.completed_steps != step_count || s.armed_step.is_some() {
            return Err("入口未全部完成，无法标记已写入".into());
        }
        if s.phase == EntryStatePhase::Written {
            return Ok(());
        }
        if s.phase != EntryStatePhase::ArmedNone || step_count != 0 {
            return Err("入口阶段与已完成步数不符".into());
        }
        s.seq += 1;
        s.phase = EntryStatePhase::Written;
        self.update_entry_state(s)
    }

    pub(in crate::install) fn mark_entry_conflict_unwritten(&mut self, reason: &str) -> Result<(), String> {
        let mut s = self.load_entry_state()?.ok_or("缺少入口动作记录")?;
        if s.phase == EntryStatePhase::ConflictUnwritten {
            return Ok(());
        }
        if s.phase != EntryStatePhase::ArmedNone || s.armed_step.is_some() || s.completed_steps != 0 {
            return Err("已有入口写入记录，不能标记为未写冲突".into());
        }
        s.seq += 1;
        s.phase = EntryStatePhase::ConflictUnwritten;
        s.conflict_reason = Some(reason.to_owned());
        self.update_entry_state(s)
    }

    pub(in crate::install) fn start_entry_compensation(&mut self, current_prefix: usize) -> Result<(), String> {
        let mut s = self.load_entry_state()?.ok_or("缺少入口动作记录")?;
        match s.phase {
            EntryStatePhase::Compensating => {
                let remaining = s.step_count - s.undo_completed;
                if let Some(armed) = s.undo_armed_step {
                    if armed + 1 == remaining && current_prefix == armed {
                        // Process exited after undo_step(armed) succeeded and before
                        // complete_undo_step(armed) was persisted.
                        return self.complete_undo_step(armed);
                    }
                    if armed + 1 == remaining && current_prefix == remaining {
                        // Process exited after arm_undo_step(armed) and before undo_step
                        // took effect; caller already proved safety (ObjectId match).
                        // Re-acquire continuous step_pins before returning.
                        return self.ensure_step_pins();
                    }
                    return Err("入口补偿游标与当前实际前缀冲突，已停止恢复".into());
                }
                if current_prefix == remaining {
                    self.ensure_step_pins()
                } else {
                    Err("入口补偿前缀与当前记录不符，已停止恢复".into())
                }
            }
            EntryStatePhase::Writing | EntryStatePhase::Written => {
                if current_prefix > s.step_count {
                    return Err("补偿前缀超出计划步数".into());
                }
                s.seq += 1;
                s.phase = EntryStatePhase::Compensating;
                s.armed_step = None;
                s.undo_armed_step = None;
                s.undo_completed = s.step_count - current_prefix;
                self.update_entry_state(s)
            }
            _ => Err("未写或冲突状态禁止进入入口补偿".into()),
        }
    }

    pub(in crate::install) fn arm_undo_step(&mut self, step: usize) -> Result<(), String> {
        let mut s = self.load_entry_state()?.ok_or("缺少入口动作记录")?;
        if s.phase != EntryStatePhase::Compensating || step + 1 + s.undo_completed != s.step_count {
            return Err("入口补偿步骤授权顺序无效".into());
        }
        if s.undo_armed_step == Some(step) {
            return self.ensure_step_pins();
        }
        if s.undo_armed_step.is_some() {
            return Err("已有未完成的入口补偿步骤，拒绝覆盖游标".into());
        }
        s.seq += 1;
        s.undo_armed_step = Some(step);
        self.update_entry_state(s)
    }

    pub(in crate::install) fn complete_undo_step(&mut self, step: usize) -> Result<(), String> {
        let mut s = self.load_entry_state()?.ok_or("缺少入口动作记录")?;
        if s.phase != EntryStatePhase::Compensating || s.undo_armed_step != Some(step) {
            return Err("入口补偿完成顺序无效".into());
        }
        s.seq += 1;
        s.undo_armed_step = None;
        s.undo_completed += 1;
        if s.undo_completed == s.step_count {
            s.phase = EntryStatePhase::Restored;
            s.completed_steps = 0;
        }
        self.update_entry_state(s)
    }

    pub(super) fn mark_entry_restored_state(&mut self) -> Result<(), String> {
        if self.journal.format != 4 {
            return Ok(());
        }
        let Some(mut s) = self.load_entry_state()? else {
            return Ok(());
        };
        if s.phase == EntryStatePhase::Restored {
            return Ok(());
        }
        if s.phase == EntryStatePhase::ConflictUnwritten {
            return Err("未写冲突现场禁止标记入口已恢复".into());
        }
        if s.phase == EntryStatePhase::ArmedNone && s.armed_step.is_none() && s.completed_steps == 0
        {
            s.seq += 1;
            s.phase = EntryStatePhase::Restored;
            s.undo_armed_step = None;
            s.undo_completed = 0;
            return self.update_entry_state(s);
        }
        if s.phase == EntryStatePhase::Writing
            && s.completed_steps == 0
            && s.armed_step == Some(0)
        {
            // Process exited after arming step 0 and before any OS write took effect;
            // caller already verified actual entries are still Original (prefix 0).
            s.seq += 1;
            s.phase = EntryStatePhase::Restored;
            s.armed_step = None;
            s.undo_armed_step = None;
            s.undo_completed = 0;
            return self.update_entry_state(s);
        }
        if s.phase == EntryStatePhase::Compensating
            && s.undo_armed_step.is_none()
            && s.undo_completed == s.step_count
        {
            s.seq += 1;
            s.phase = EntryStatePhase::Restored;
            s.completed_steps = 0;
            return self.update_entry_state(s);
        }
        // Only if step_count == 0 and Written (e.g. identical repair rolled back before commit)
        if s.phase == EntryStatePhase::Written && s.step_count == 0 {
            s.seq += 1;
            s.phase = EntryStatePhase::Restored;
            return self.update_entry_state(s);
        }
        Err("入口动作尚未全部恢复，拒绝标记为已恢复".into())
    }

    pub(super) fn verify_phase(&self) -> Result<(), String> {
        let j = &self.journal;
        if j.format != 4 {
            return Ok(());
        }
        let expected = self.seal_name();
        if expected.is_some() != j.seal_id.is_some()
            || (j.entries_restored && (!j.entries_started || j.committed))
        {
            return Err("事务阶段与入口状态冲突".into());
        }
        for name in SEALS {
            if path_id(&self.staging.join(name))?.is_some() {
                if Some(name) != expected {
                    return Err(format!("进度与独立阶段冲突：{name}；已保留材料"));
                }
                self.check_seal_file(name)?;
            } else if Some(name) == expected && !self.cleaning() {
                return Err(format!("缺少阶段凭据 {name}，请保留材料"));
            }
        }
        if path_id(&self.staging.join("journal.json"))?.is_none() && !self.cleaning() {
            return Err("活动事务缺少 journal.json".into());
        }
        if let Some(bytes) = &j.terminal_entries {
            if !(j.committed || j.rolled_back) || Some(sha256_hex(bytes)) != j.entries_hash {
                return Err("终态入口凭据与计划不一致".into());
            }
        }
        if j.entries_hash.is_some()
            && (!self.cleaning() || j.terminal_entries.is_none())
            && hash_file(&self.staging.join("entries.json"))? != j.entries_hash
        {
            return Err("缺少可核验的系统入口恢复副本 entries.json".into());
        }
        self.verify_entry_state_file()?;
        Ok(())
    }

    pub(super) fn consume_seal(&self) -> Result<(), String> {
        if let Some(name) = self.seal_name() {
            self.verify_phase()?;
            delete_verified_strict(
                &self.staging.join(name),
                self.journal.seal_id.as_ref(),
                Some(&sha256_hex(&self.seal_bytes()?)),
                false,
                false,
            )?;
        }
        Ok(())
    }

    pub(super) fn retain_entries(&mut self) -> Result<(), String> {
        if self.journal.format >= 3 && self.journal.entries_hash.is_some() {
            let path = self.staging.join("entries.json");
            self.verify_owned_if_present(&path)?;
            if !self.skip_acl {
                super::super::acl::verify_recovery_acl(&path)?;
            }
            let bytes = fs::read(&path)
                .map_err(|e| format!("无法核验 entries.json：{e}"))?;
            if Some(sha256_hex(&bytes)) != self.journal.entries_hash {
                return Err("入口备份内容已改变".into());
            }
            self.journal.terminal_entries = Some(bytes);
        }
        Ok(())
    }

    pub(super) fn require_owned_dir(&self, rel: &str) -> Result<ObjectId, String> {
        let path = self.staging.join(rel);
        let expected = self
            .journal
            .owned
            .get(rel)
            .ok_or_else(|| format!("回滚必需目录缺少创建记录：{rel}"))?;
        let Some(actual) = path_id(&path)? else {
            return Err(format!("回滚必需目录缺失：{rel}"));
        };
        if &actual != expected {
            return Err(format!("回滚必需目录对象身份已改变：{rel}"));
        }
        if !fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .is_dir()
        {
            return Err(format!("回滚必需目录类型冲突：{rel}"));
        }
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&path)?;
        }
        Ok(actual)
    }

    /// Read-only complete rollback capability check across all 6 managed items (format >= 3).
    pub(in crate::install) fn build_rollback_plan(&self) -> Result<RollbackPlan, String> {
        let j = &self.journal;
        if j.format < 3 {
            return Ok(RollbackPlan {
                items: Vec::new(),
                need_undo_root: false,
                need_undo_licenses: false,
                need_target_licenses: false,
                move_sources: Vec::new(),
            });
        }
        if j.before.len() != MANAGED_FILES.len() || j.old_dacls.len() != MANAGED_FILES.len() {
            return Err("事务完整前态缺失或不匹配".into());
        }
        let mut items = Vec::with_capacity(MANAGED_FILES.len());
        let mut need_undo_root = false;
        let mut need_undo_licenses = false;
        let mut need_target_licenses = false;
        let mut move_sources = Vec::new();
        for (i, rel) in MANAGED_FILES.iter().enumerate() {
            let old = j.before[i].as_ref();
            let change = j.changes.get(i);
            let target = self.dest.join(rel);
            let swap = self.staging.join("swap").join(rel);
            let old_bak = self.staging.join("old").join(rel);
            let undo = self.staging.join("undo").join(rel);
            let is_license = rel.starts_with("licenses/");
            let target_ev = evidence(&target)?;
            let swap_ev = evidence(&swap)?;
            let undo_ev = evidence(&undo)?;
            let new_matches = |ev: &FileEvidence| {
                j.owned.get(&format!("new/{rel}")) == Some(&ev.id)
                    && j.manifest
                        .get(i)
                        .is_some_and(|m| m.hash == ev.hash && m.len == ev.len)
            };
            let check_old_copy = || -> Result<(), String> {
                if let Some(old_ev) = old {
                    let expected_id = j
                        .owned
                        .get(&format!("old/{rel}"))
                        .ok_or_else(|| format!("缺少旧副本归属记录：old/{rel}"))?;
                    let bak_ev = evidence(&old_bak)?
                        .ok_or_else(|| format!("缺少旧副本：old/{rel}"))?;
                    if &bak_ev.id != expected_id || bak_ev.hash != old_ev.hash || bak_ev.len != old_ev.len {
                        return Err(format!("旧副本无法核验：old/{rel}"));
                    }
                    if !self.skip_acl {
                        super::super::acl::verify_recovery_acl(&old_bak)?;
                    }
                }
                Ok(())
            };
            let state = match (target_ev.as_ref(), swap_ev.as_ref(), undo_ev.as_ref()) {
                (t, None, None) if t == old => {
                    if old.is_some() {
                        self.verify_old_dacl(&target, i)?;
                    }
                    RollbackItemState::NotApplied
                }
                (None, Some(s), None) if old.is_some() && Some(s) == old && change.is_some() => {
                    check_old_copy()?;
                    self.verify_old_dacl(&swap, i)?;
                    if is_license {
                        need_target_licenses = true;
                    }
                    move_sources.push(swap);
                    RollbackItemState::DisplacedOnly
                }
                (Some(t), s, None) if change.is_some() && new_matches(t) => {
                    if old.is_some() {
                        if s != old {
                            return Err(format!("缺少可核验的实际旧对象：swap/{rel}"));
                        }
                        check_old_copy()?;
                        self.verify_old_dacl(&swap, i)?;
                        move_sources.push(swap);
                        if is_license {
                            need_target_licenses = true;
                        }
                    } else if s.is_some() {
                        return Err(format!("新装出现未知 swap 对象：{rel}"));
                    }
                    if is_license {
                        need_undo_licenses = true;
                    } else {
                        need_undo_root = true;
                    }
                    move_sources.push(target.clone());
                    RollbackItemState::AppliedNew
                }
                (None, s, Some(u)) if change.is_some() && new_matches(u) => {
                    if old.is_some() {
                        if s != old {
                            return Err(format!("缺少可核验的实际旧对象：swap/{rel}"));
                        }
                        check_old_copy()?;
                        self.verify_old_dacl(&swap, i)?;
                        if is_license {
                            need_target_licenses = true;
                        }
                        move_sources.push(swap);
                    } else if s.is_some() {
                        return Err(format!("新装出现未知 swap 对象：{rel}"));
                    }
                    RollbackItemState::UndoStaged
                }
                (t, None, Some(u)) if t == old && change.is_some() && new_matches(u) => {
                    if old.is_some() {
                        self.verify_old_dacl(&target, i)?;
                    }
                    RollbackItemState::Restored
                }
                _ => {
                    return Err(format!("逆向恢复状态冲突：{rel}，已保留全部现场"));
                }
            };
            // Ensure undo slot itself is strictly absent (not a file/dir/reparse) when we need it.
            if state == RollbackItemState::AppliedNew {
                verify_absent_slot(&undo, &format!("undo/{rel}"))?;
            }
            if state == RollbackItemState::DisplacedOnly {
                verify_absent_slot(&target, rel)?;
            }
            items.push(state);
        }
        // Validate required undo directories exist, match owned ObjectIds, are directories, and pass ACL.
        if need_undo_root || need_undo_licenses {
            let _ = self.require_owned_dir("undo")?;
        }
        if need_undo_licenses {
            let _ = self.require_owned_dir("undo/licenses")?;
        }
        if need_target_licenses {
            let lic = self.dest.join("licenses");
            let expected = j
                .licenses_before
                .as_ref()
                .or_else(|| j.directory_ids.get(Path::new("licenses")));
            if path_id(&lic)?.as_ref() != expected || expected.is_none() {
                return Err("目标许可目录缺失或对象身份不符，无法回滚".into());
            }
        }
        Ok(RollbackPlan {
            items,
            need_undo_root,
            need_undo_licenses,
            need_target_licenses,
            move_sources,
        })
    }

    pub(in crate::install) fn pin_rollback_dirs(&self, plan: &RollbackPlan) -> Result<Vec<File>, String> {
        let j = &self.journal;
        let mut pins = Vec::new();
        if j.format < 3 {
            let (root_id, staging_id) = if let Some(cont) = &self.legacy {
                (Some(&cont.witness.root_id), Some(&cont.witness.staging_id))
            } else {
                (j.root_id.as_ref(), j.staging_id.as_ref())
            };
            pins.push(pin(&self.dest, true, root_id)?);
            pins.push(pin(&self.staging, true, staging_id)?);
            if let Some(cont) = &self.legacy {
                for dir in ["old", "old/licenses", "undo", "undo/licenses"] {
                    let path = self.staging.join(dir);
                    if path_id(&path)?.is_some() {
                        let id = cont
                            .witness
                            .dirs
                            .get(dir)
                            .ok_or_else(|| format!("回滚保护缺少见证目录授权：{dir}"))?;
                        pins.push(pin(&path, true, Some(id))?);
                    }
                }
            } else {
                for dir in ["old", "old/licenses", "undo", "undo/licenses"] {
                    let path = self.staging.join(dir);
                    if path_id(&path)?.is_some() {
                        // Legacy records never had owned directory fields; the
                        // witness is created before any mutation if needed.
                        pins.push(pin(&path, true, None)?);
                    }
                }
            }
            for src in &plan.move_sources {
                probe_movable(src)?;
            }
            return Ok(pins);
        }
        pins.push(pin(&self.dest, true, j.root_id.as_ref())?);
        pins.push(pin(&self.staging, true, j.staging_id.as_ref())?);
        if plan.need_target_licenses {
            let expected = j
                .licenses_before
                .as_ref()
                .or_else(|| j.directory_ids.get(Path::new("licenses")));
            pins.push(pin(&self.dest.join("licenses"), true, expected)?);
        }
        if j.previous.is_some() {
            for dir in ["old", "old/licenses", "swap", "swap/licenses"] {
                if path_id(&self.staging.join(dir))?.is_some() {
                    pins.push(pin(
                        &self.staging.join(dir),
                        true,
                        Some(
                            j.owned
                                .get(dir)
                                .ok_or_else(|| format!("回滚保护缺少目录归属：{dir}"))?,
                        ),
                    )?);
                }
            }
        }
        if plan.need_undo_root || plan.need_undo_licenses {
            let id = self.require_owned_dir("undo")?;
            pins.push(pin(&self.staging.join("undo"), true, Some(&id))?);
        }
        if plan.need_undo_licenses {
            let id = self.require_owned_dir("undo/licenses")?;
            pins.push(pin(&self.staging.join("undo/licenses"), true, Some(&id))?);
        }
        // Probe all source files for rename/delete shareability before moving anything.
        for src in &plan.move_sources {
            probe_movable(src)?;
        }
        Ok(pins)
    }

    // All present targets are held with FILE_SHARE_READ only. Full verification
    // runs while those handles hold paths stable, before consuming any backup.
    pub(super) fn protect_targets(&self) -> Result<Vec<File>, String> {
        let j = &self.journal;
        let mut locks = vec![pin(&self.dest, true, j.root_id.as_ref())?];
        let licenses = self.dest.join("licenses");
        if path_id(&licenses)?.is_some() {
            locks.push(pin(
                &licenses,
                true,
                j.licenses_before
                    .as_ref()
                    .or_else(|| j.directory_ids.get(Path::new("licenses"))),
            )?);
        }
        for (i, rel) in MANAGED_FILES.iter().enumerate() {
            let path = self.dest.join(rel);
            if j.rolled_back && j.previous.is_none() {
                if path_id(&path)?.is_some() {
                    return Err(format!("新装回滚终态出现陌生目标：{rel}"));
                }
                continue;
            }
            let id = if j.rolled_back {
                j.before.get(i).and_then(Option::as_ref).map(|f| &f.id)
            } else {
                j.owned.get(&format!("new/{rel}"))
            };
            locks.push(pin(&path, false, id)?);
            if j.format < 3 && j.rolled_back {
                let old = j.changes.get(i).ok_or("旧事务缺少旧目标摘要")?;
                if old.relative != *rel || hash_file(&path)? != old.old_hash {
                    return Err(format!("旧目标无法核验：{rel}"));
                }
            }
        }
        Ok(locks)
    }

    // ---- Sole-witness structural + disk-terminal invariants (Round 8) ----

    /// Every present target is held with FILE_SHARE_READ only for the duration
    /// of sole-witness verification and deletion. Supports partial change sets
    /// (0..=6 changed targets) directly from the immutable witness ledger.
    pub(super) fn protect_sole_witness_targets(
        &self,
        cont: &LegacyContinuity,
    ) -> Result<Vec<File>, String> {
        let w = &cont.witness;
        let committed = self.journal.committed;
        let mut pins = Vec::new();
        pins.push(pin(&self.dest, true, Some(&w.root_id))?);
        for t in &w.targets {
            let path = self.dest.join(&t.relative);
            if t.changed && committed {
                let adopted = t.adopted.as_ref().ok_or_else(|| {
                    format!(
                        "旧格式单见证已提交目标缺少对象证据：{}，已保留现场",
                        t.relative
                    )
                })?;
                pins.push(pin(&path, false, Some(&adopted.id))?);
            } else if t.changed {
                match &t.old_hash {
                    None => {
                        if path_id(&path)?.is_some() {
                            return Err(format!(
                                "旧格式单见证回滚终态仍存在新装目标：{}，已保留现场",
                                t.relative
                            ));
                        }
                    }
                    Some(_) => {
                        let expected_id = match t.state {
                            LegacyTargetState::Original => t
                                .adopted
                                .as_ref()
                                .ok_or_else(|| {
                                    format!(
                                        "旧格式单见证回滚目标缺少原对象证据：{}，已保留现场",
                                        t.relative
                                    )
                                })?
                                .id
                                .clone(),
                            LegacyTargetState::AppliedNew | LegacyTargetState::Absent => w
                                .files
                                .get(&format!("old/{}", t.relative))
                                .ok_or_else(|| {
                                    format!(
                                        "旧格式单见证回滚缺少旧副本证据：{}，已保留现场",
                                        t.relative
                                    )
                                })?
                                .id
                                .clone(),
                            LegacyTargetState::Unchanged => {
                                return Err(format!(
                                    "旧格式单见证变更目标状态无效：{}，已保留现场",
                                    t.relative
                                ))
                            }
                        };
                        pins.push(pin(&path, false, Some(&expected_id))?);
                    }
                }
            } else if let Some(adopted) = &t.adopted {
                pins.push(pin(&path, false, Some(&adopted.id))?);
            } else if path_id(&path)?.is_some() {
                return Err(format!(
                    "旧格式单见证未变更目标出现陌生对象：{}，已保留现场",
                    t.relative
                ));
            }
        }
        Ok(pins)
    }

    pub(super) fn verify_absence(&self) -> Result<(), String> {
        if self.journal.rolled_back && self.journal.previous.is_none() && !self.residue {
            for entry in fs::read_dir(&self.dest).map_err(|e| e.to_string())? {
                if entry.map_err(|e| e.to_string())?.path() != self.staging {
                    return Err("新装回滚终态出现其他对象，已停止清理".into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn protect_entry_material(&self) -> Result<Vec<File>, String> {
        let j = &self.journal;
        // R4-B: Preflight complete rollback plan and probe movability BEFORE
        // acquiring FILE_SHARE_READ pins on our own swap/target files!
        let rollback_plan = self.build_rollback_plan()?;
        if !rollback_plan
            .items
            .iter()
            .all(|s| *s == RollbackItemState::AppliedNew)
        {
            return Err("入口授权前六项文件尚未处于完整已应用状态".into());
        }
        for src in &rollback_plan.move_sources {
            probe_movable(src)?;
        }
        let mut files = self.protect_targets()?;
        files.push(pin(&self.staging, true, j.staging_id.as_ref())?);
        for key in ["plan.json", "entries.json"] {
            files.push(pin(
                &self.staging.join(key),
                false,
                Some(
                    j.owned
                        .get(key)
                        .ok_or_else(|| format!("入口授权缺少 {key} 归属"))?,
                ),
            )?);
        }
        for folder in ["old", "swap"] {
            if j.previous.is_some() {
                for dir in [folder.to_string(), format!("{folder}/licenses")] {
                    files.push(pin(
                        &self.staging.join(&dir),
                        true,
                        Some(
                            j.owned
                                .get(&dir)
                                .ok_or_else(|| format!("入口授权缺少 {dir}"))?,
                        ),
                    )?);
                }
            }
            for (i, rel) in MANAGED_FILES.iter().enumerate() {
                let key = format!("{folder}/{rel}");
                let path = self.staging.join(&key);
                if let Some(old) = j.before.get(i).and_then(Option::as_ref) {
                    let id = if folder == "old" {
                        j.owned.get(&key)
                    } else {
                        Some(&old.id)
                    };
                    files.push(
                        pin(
                            &path,
                            false,
                            Some(id.ok_or_else(|| format!("入口授权缺少 {key}"))?),
                        )
                        .map_err(|e| format!("入口授权 {key}：{e}"))?,
                    );
                } else if path_id(&path)?.is_some() {
                    return Err(format!("新装出现未知材料 {key}"));
                }
            }
        }
        // R4-B: Require and pin undo + undo/licenses BEFORE authorizing entry writes.
        let undo_root_id = self.require_owned_dir("undo")?;
        files.push(pin(&self.staging.join("undo"), true, Some(&undo_root_id))?);
        let undo_lic_id = self.require_owned_dir("undo/licenses")?;
        files.push(pin(
            &self.staging.join("undo/licenses"),
            true,
            Some(&undo_lic_id),
        )?);
        for rel in MANAGED_FILES {
            verify_absent_slot(&self.staging.join("undo").join(rel), &format!("undo/{rel}"))?;
        }
        self.verify_applied()?;
        self.verify_recovery()?;
        Ok(files)
    }

    // ---- Legacy (< 3) immutable compatibility witness (Round 6) ----

    /// Attach and validate an existing immutable witness when loading a
    /// legacy record. Untouched records (no witness file) remain admissible;
    /// binding fields without a witness or any witness mismatch are preserved.
    pub(super) fn attach_legacy_continuity(&mut self) -> Result<(), String> {
        if self.journal.format >= 3 || self.residue {
            return Ok(());
        }
        let wpath = self.staging.join(LEGACY_WITNESS_FILE);
        let primary = self.staging.join("journal.json");
        let primary_ev = evidence(&primary)?.ok_or("旧事务缺少 journal.json")?;
        if &serde_json::from_slice::<Journal>(&std::fs::read(&primary).map_err(|e| e.to_string())?)
            .map_err(|e| format!("旧事务记录损坏：{e}"))?
            != &self.journal
        {
            return Err("旧事务记录内容与内存状态不符".into());
        }
        let Some(wev) = evidence(&wpath)? else {
            if self.journal.legacy_witness.is_some()
                || self.journal.legacy_origin_journal.is_some()
            {
                return Err("旧格式事务缺少兼容见证记录，已保留现场".into());
            }
            return Ok(());
        };
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&wpath)?;
        }
        let wbytes = fs::read(&wpath).map_err(|e| e.to_string())?;
        let witness: LegacyWitness = serde_json::from_slice(&wbytes)
            .map_err(|e| format!("旧格式兼容见证损坏：{e}"))?;
        if witness.format != 1
            || witness.transaction_id != self.journal.transaction_id
            || super::super::identity::normalize_for_compare(&witness.install_dir)
                != super::super::identity::normalize_for_compare(&self.dest)
            || path_id(&self.staging)? != Some(witness.staging_id.clone())
            || path_id(&self.dest)? != Some(witness.root_id.clone())
        {
            return Err("旧格式兼容见证与事务目录不匹配，已保留现场".into());
        }
        if super::super::driver::sha256_hex(&wbytes) != wev.hash
            || wbytes.len() as u64 != wev.len
        {
            return Err("旧格式兼容见证证据不一致，已保留现场".into());
        }
        match (
            &self.journal.legacy_witness,
            &self.journal.legacy_origin_journal,
        ) {
            (None, None) => {
                if primary_ev != witness.journal {
                    return Err("旧格式事务记录与兼容见证初始绑定不符，已保留现场".into());
                }
            }
            (Some(ev), Some(origin)) => {
                if ev != &wev || origin != &witness.journal.id || primary_ev.id == witness.journal.id
                {
                    return Err("旧格式事务记录与兼容见证绑定无效，已保留现场".into());
                }
            }
            _ => return Err("旧格式事务兼容见证绑定不完整，已保留现场".into()),
        }
        self.legacy = Some(LegacyContinuity {
            witness,
            witness_ev: wev,
            journal_ev: primary_ev,
        });
        let cont = self.legacy.as_ref().unwrap();
        self.verify_legacy_continuity(cont)
    }

    /// Validate the immutable legacy compatibility witness, its ACL/binding,
    /// the staging inventory (allowing only consumed/absent witness objects and
    /// owned undo slots) and the legal per-target rollback states.
    pub(super) fn verify_legacy_continuity(
        &self,
        cont: &LegacyContinuity,
    ) -> Result<(), String> {
        let w = &cont.witness;
        if w.format != 1
            || w.journal_id != w.journal.id
            || w.transaction_id != self.journal.transaction_id
            || super::super::identity::normalize_for_compare(&w.install_dir)
                != super::super::identity::normalize_for_compare(&self.dest)
            || path_id(&self.staging)? != Some(w.staging_id.clone())
            || path_id(&self.dest)? != Some(w.root_id.clone())
        {
            return Err("旧格式兼容见证与事务目录不匹配，已保留现场".into());
        }
        let wpath = self.staging.join(LEGACY_WITNESS_FILE);
        let wev = evidence(&wpath)?.ok_or("旧格式兼容见证记录已缺失，已保留现场")?;
        if wev != cont.witness_ev {
            return Err("旧格式兼容见证记录内容或身份已变化，已保留现场".into());
        }
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&wpath)?;
        }
        let wbytes = fs::read(&wpath).map_err(|e| e.to_string())?;
        if super::super::driver::sha256_hex(&wbytes) != cont.witness_ev.hash
            || wbytes.len() as u64 != cont.witness_ev.len
            || serde_json::from_slice::<LegacyWitness>(&wbytes).map_err(|e| e.to_string())? != *w
        {
            return Err("旧格式兼容见证记录内容与内存不一致，已保留现场".into());
        }
        let primary = self.staging.join("journal.json");
        let pev = evidence(&primary)?.ok_or("旧格式事务缺少 journal.json")?;
        if pev != cont.journal_ev {
            return Err("旧格式事务记录在恢复期间被替换或修改，已保留现场".into());
        }
        let fields = (&self.journal.legacy_witness, &self.journal.legacy_origin_journal);
        match fields {
            (None, None) => {
                if pev != w.journal {
                    return Err("旧格式事务记录缺少兼容见证绑定，已保留现场".into());
                }
            }
            (Some(ev), Some(origin)) => {
                if ev != &cont.witness_ev || origin != &w.journal.id {
                    return Err("旧格式事务记录与兼容见证绑定不一致，已保留现场".into());
                }
                if pev != w.journal && pev.id == w.journal.id {
                    return Err("旧格式事务记录发布对象身份异常，已保留现场".into());
                }
            }
            _ => return Err("旧格式事务兼容见证绑定不完整，已保留现场".into()),
        }
        if w.targets.len() != MANAGED_FILES.len() {
            return Err("旧格式兼容见证目标清单不完整，已保留现场".into());
        }
        for (i, rel) in MANAGED_FILES.iter().enumerate() {
            let t = &w.targets[i];
            if t.relative != *rel {
                return Err("旧格式兼容见证目标顺序无效，已保留现场".into());
            }
            let change = self.journal.changes.iter().find(|c| c.relative == *rel);
            match change {
                Some(c) => {
                    if !t.changed
                        || t.old_hash != c.old_hash
                        || t.new_hash.as_deref() != Some(c.new_hash.as_str())
                    {
                        return Err(format!("旧格式兼容见证与事务变更不一致：{rel}"));
                    }
                }
                None => {
                    if t.changed {
                        return Err(format!("旧格式兼容见证包含记录外变更：{rel}"));
                    }
                }
            }
        }
        self.walk_legacy_witness(&self.staging, "", cont)?;
        for (i, rel) in MANAGED_FILES.iter().enumerate() {
            let t = &w.targets[i];
            let target = self.dest.join(rel);
            let actual = evidence(&target)?;
            let undo_ev = evidence(&self.staging.join("undo").join(rel))?;
            let backup = w.files.get(&format!("old/{rel}")).cloned();
            let cleanup_or_terminal =
                self.journal.rolled_back || self.journal.committed || self.cleaning();
            let ok = match t.state {
                LegacyTargetState::Unchanged => undo_ev.is_none() && actual == t.adopted,
                LegacyTargetState::Original => {
                    t.adopted.is_some() && undo_ev.is_none() && actual == t.adopted
                }
                LegacyTargetState::AppliedNew => {
                    let adopted = t
                        .adopted
                        .as_ref()
                        .ok_or_else(|| format!("旧格式见证缺少已应用目标证据：{rel}"))?;
                    if undo_ev.as_ref().is_some_and(|u| u != adopted) {
                        return Err(format!("旧格式撤销槽位出现外部对象：undo/{rel}"));
                    }
                    if actual.as_ref() == Some(adopted) && undo_ev.is_none() {
                        true
                    } else if actual.is_none() && undo_ev.as_ref() == Some(adopted) {
                        true
                    } else if t.old_hash.is_some()
                        && backup.as_ref().is_some_and(|b| actual.as_ref() == Some(b))
                    {
                        true
                    } else {
                        t.old_hash.is_none()
                            && actual.is_none()
                            && undo_ev.is_none()
                            && cleanup_or_terminal
                    }
                }
                LegacyTargetState::Absent => {
                    let mut ok = actual.is_none() && undo_ev.is_none();
                    if t.old_hash.is_some() {
                        if let Some(b) = &backup {
                            if actual.as_ref() == Some(b) && undo_ev.is_none() {
                                ok = true;
                            }
                        }
                    }
                    ok
                }
            };
            if !ok {
                return Err(format!("旧格式目标与兼容见证状态冲突：{rel}，已保留现场"));
            }
        }
        Ok(())
    }

    fn walk_legacy_witness(
        &self,
        base: &Path,
        rel_prefix: &str,
        cont: &LegacyContinuity,
    ) -> Result<(), String> {
        let w = &cont.witness;
        check_path(base)?;
        for entry in fs::read_dir(base).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            check_path(&path)?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "旧格式事务文件名无效")?;
            let rel = if rel_prefix.is_empty() {
                name
            } else {
                format!("{rel_prefix}/{name}")
            };
            let ty = entry.file_type().map_err(|e| e.to_string())?;
            if ty.is_file() {
                if rel == "journal.json" {
                    if evidence(&path)? != Some(cont.journal_ev.clone()) {
                        return Err("旧格式事务记录与兼容见证状态不符，已保留现场".into());
                    }
                } else if rel == LEGACY_WITNESS_FILE {
                    if evidence(&path)? != Some(cont.witness_ev.clone()) {
                        return Err("旧格式兼容见证文件身份已变化，已保留现场".into());
                    }
                } else if let Some(expected) = w.files.get(&rel) {
                    let ev = evidence(&path)?.ok_or("旧格式事务对象已消失")?;
                    if &ev != expected {
                        return Err(format!(
                            "旧格式对象身份或内容与兼容见证不符，已保留：{rel}"
                        ));
                    }
                    if !self.skip_acl && (rel.starts_with("old/") || rel == "entries.json") {
                        super::super::acl::verify_recovery_acl(&path)?;
                    }
                } else if let Some(rel_t) = rel.strip_prefix("undo/") {
                    let idx = MANAGED_FILES
                        .iter()
                        .position(|r| *r == rel_t)
                        .ok_or_else(|| format!("旧格式撤销槽位名称无效：{rel}"))?;
                    let t = &w.targets[idx];
                    if !(t.changed && t.state == LegacyTargetState::AppliedNew) {
                        return Err(format!("旧格式发现未授权的撤销对象，已保留：{rel}"));
                    }
                    let adopted = t
                        .adopted
                        .as_ref()
                        .ok_or_else(|| format!("旧格式撤销对象缺少见证证据：{rel}"))?;
                    if evidence(&path)?.as_ref() != Some(adopted) {
                        return Err(format!("旧格式撤销对象与见证不符，已保留：{rel}"));
                    }
                    if !w.dirs.contains_key("undo")
                        || (rel_t.starts_with("licenses/") && !w.dirs.contains_key("undo/licenses"))
                    {
                        return Err(format!("旧格式撤销目录缺少见证授权：{rel}"));
                    }
                } else {
                    return Err(format!("旧格式兼容恢复发现未授权对象，已保留：{rel}"));
                }
            } else if ty.is_dir() {
                let Some(expected) = w.dirs.get(&rel) else {
                    return Err(format!("旧格式兼容恢复发现未授权目录，已保留：{rel}"));
                };
                if path_id(&path)? != Some(expected.clone()) {
                    return Err(format!("旧格式事务目录身份与见证不符，已保留：{rel}"));
                }
                self.walk_legacy_witness(&path, &rel, cont)?;
            } else {
                return Err(format!("旧格式兼容恢复发现未知类型对象，已保留：{rel}"));
            }
        }
        Ok(())
    }

    fn validate_legacy_member(
        &self,
        folder: &str,
        rel: &str,
        key: &str,
        ev: &FileEvidence,
    ) -> Result<(), String> {
        let j = &self.journal;
        if folder == "new" {
            let expected = j
                .manifest
                .iter()
                .find(|m| m.relative == rel)
                .map(|m| m.hash.as_str())
                .or_else(|| {
                    j.changes
                        .iter()
                        .find(|c| c.relative == rel)
                        .map(|c| c.new_hash.as_str())
                });
            if expected != Some(ev.hash.as_str()) {
                return Err(format!("旧格式事务暂存文件无法核验：{key}，已保留"));
            }
        } else {
            if !j
                .changes
                .iter()
                .any(|c| c.relative == rel && c.old_hash.as_deref() == Some(ev.hash.as_str()))
            {
                return Err(format!("旧格式事务备份文件无法核验：{key}，已保留"));
            }
            if !self.skip_acl {
                super::super::acl::verify_recovery_acl(&self.staging.join(key))?;
            }
        }
        Ok(())
    }

    fn collect_legacy_folder(
        &self,
        folder_path: &Path,
        folder: &str,
        files: &mut BTreeMap<String, FileEvidence>,
        dirs: &mut BTreeMap<String, ObjectId>,
    ) -> Result<(), String> {
        for entry in fs::read_dir(folder_path).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            check_path(&path)?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "旧格式事务文件名无效")?;
            let ty = entry.file_type().map_err(|e| e.to_string())?;
            if name == "licenses" && ty.is_dir() {
                let id = path_id(&path)?.ok_or("旧格式事务目录已消失")?;
                if dirs.insert(format!("{folder}/licenses"), id).is_some() {
                    return Err(format!("旧格式事务目录重复：{folder}/licenses"));
                }
                for child in fs::read_dir(&path).map_err(|e| e.to_string())? {
                    let child = child.map_err(|e| e.to_string())?;
                    let cpath = child.path();
                    check_path(&cpath)?;
                    let cname = child
                        .file_name()
                        .into_string()
                        .map_err(|_| "旧格式事务文件名无效")?;
                    let rel = format!("licenses/{cname}");
                    if !MANAGED_FILES.contains(&rel.as_str())
                        || !child.file_type().map_err(|e| e.to_string())?.is_file()
                    {
                        return Err(format!(
                            "旧格式事务目录含未授权对象：{folder}/{rel}，已保留"
                        ));
                    }
                    let key = format!("{folder}/{rel}");
                    let ev = evidence(&cpath)?.ok_or("旧格式事务文件已消失")?;
                    self.validate_legacy_member(folder, &rel, &key, &ev)?;
                    if files.insert(key.clone(), ev).is_some() {
                        return Err(format!("旧格式事务对象重复：{key}"));
                    }
                }
                continue;
            }
            if !ty.is_file() || !MANAGED_FILES.contains(&name.as_str()) {
                return Err(format!(
                    "旧格式事务目录含未授权对象：{folder}/{name}，已保留"
                ));
            }
            let key = format!("{folder}/{name}");
            let ev = evidence(&path)?.ok_or("旧格式事务文件已消失")?;
            self.validate_legacy_member(folder, &name, &key, &ev)?;
            if files.insert(key.clone(), ev).is_some() {
                return Err(format!("旧格式事务对象重复：{key}"));
            }
        }
        Ok(())
    }

    fn collect_legacy_initial(
        &self,
    ) -> Result<
        (
            BTreeMap<String, FileEvidence>,
            BTreeMap<String, ObjectId>,
            Option<LegacyEntries>,
        ),
        String,
    > {
        let j = &self.journal;
        let mut files = BTreeMap::new();
        let mut dirs = BTreeMap::new();
        let primary = self.staging.join("journal.json");
        let pev = evidence(&primary)?.ok_or("旧事务缺少 journal.json")?;
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&primary)?;
        }
        files.insert("journal.json".into(), pev);
        let mut entries_snapshot = None;
        for entry in fs::read_dir(&self.staging).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            check_path(&path)?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "事务文件名无效")?;
            let ty = entry.file_type().map_err(|e| e.to_string())?;
            match name.as_str() {
                "journal.json" => {
                    if !ty.is_file() {
                        return Err("旧事务记录类型无效".into());
                    }
                }
                "entries.json" => {
                    if !ty.is_file()
                        || !(j.entries_started || j.files_started || j.entries_hash.is_some())
                    {
                        return Err("旧格式事务不含入口快照证据，拒绝认领 entries.json".into());
                    }
                    let ev = evidence(&path)?.ok_or("旧格式入口快照已消失")?;
                    if j.entries_hash.as_ref().is_some_and(|h| h != &ev.hash) {
                        return Err("旧格式入口快照内容与记录不符，已保留".into());
                    }
                    if !self.skip_acl {
                        super::super::acl::verify_recovery_acl(&path)?;
                    }
                    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
                    if super::super::driver::sha256_hex(&bytes) != ev.hash
                        || bytes.len() as u64 != ev.len
                    {
                        return Err("旧格式入口快照证据不稳定，已保留".into());
                    }
                    files.insert("entries.json".into(), ev.clone());
                    entries_snapshot = Some(LegacyEntries {
                        evidence: ev,
                        bytes,
                    });
                }
                "new" | "old" => {
                    if name == "old" && !(j.files_started || j.format == 0) {
                        return Err("旧格式事务含未授权目录：old".into());
                    }
                    if !ty.is_dir() {
                        return Err(format!("旧格式事务目录类型冲突：{name}"));
                    }
                    let id = path_id(&path)?.ok_or("旧格式事务目录已消失")?;
                    dirs.insert(name.clone(), id);
                    self.collect_legacy_folder(&path, &name, &mut files, &mut dirs)?;
                }
                _ => {
                    return Err(format!("旧格式事务含未授权对象，已保留：{name}"));
                }
            }
        }
        Ok((files, dirs, entries_snapshot))
    }

    /// Create the immutable legacy compatibility witness before ANY mutation
    /// (persist / rollback / cleanup). Reuses an already-validated witness.
    pub(super) fn ensure_legacy_witness(&mut self, prepare_rollback: bool) -> Result<(), String> {
        if self.residue || self.journal.format >= 3 {
            return Ok(());
        }
        if self.legacy.is_some() {
            self.verify_recovery()?;
            return Ok(());
        }
        let wpath = self.staging.join(LEGACY_WITNESS_FILE);
        if path_id(&wpath)?.is_some() {
            return Err("存在未绑定的旧格式兼容见证记录，已保留现场".into());
        }
        self.verify_staging_tree()?;
        let primary = self.staging.join("journal.json");
        let primary_ev = evidence(&primary)?.ok_or("旧事务缺少 journal.json")?;
        let parsed: Journal = serde_json::from_slice(
            &fs::read(&primary).map_err(|e| e.to_string())?,
        )
        .map_err(|e| format!("旧事务记录损坏：{e}"))?;
        if &parsed != &self.journal {
            return Err("旧事务记录内容与内存状态不符".into());
        }
        let staging_id = path_id(&self.staging)?.ok_or("旧事务目录已消失")?;
        let root_id = path_id(&self.dest)?.ok_or("安装根目录已消失")?;
        let (files, mut dirs, entries) = self.collect_legacy_initial()?;
        let mut targets = Vec::with_capacity(MANAGED_FILES.len());
        for rel in MANAGED_FILES {
            let change = self.journal.changes.iter().find(|c| c.relative == *rel);
            let adopted = evidence(&self.dest.join(rel))?;
            let target = if let Some(change) = change {
                let old_hash = change.old_hash.clone();
                let new_hash = Some(change.new_hash.clone());
                let state = match &adopted {
                    None => LegacyTargetState::Absent,
                    Some(ev) => {
                        if old_hash.as_deref() == Some(ev.hash.as_str()) {
                            LegacyTargetState::Original
                        } else if ev.hash == change.new_hash {
                            LegacyTargetState::AppliedNew
                        } else {
                            return Err(format!(
                                "旧格式目标内容无法证明归属：{rel}，已保留现场"
                            ));
                        }
                    }
                };
                LegacyTarget {
                    relative: (*rel).into(),
                    changed: true,
                    old_hash,
                    new_hash,
                    adopted: adopted.clone(),
                    state,
                }
            } else {
                LegacyTarget {
                    relative: (*rel).into(),
                    changed: false,
                    old_hash: None,
                    new_hash: None,
                    adopted: adopted.clone(),
                    state: LegacyTargetState::Unchanged,
                }
            };
            targets.push(target);
        }
        let any_applied = prepare_rollback
            && targets
                .iter()
                .any(|t| t.changed && t.state == LegacyTargetState::AppliedNew);
        let any_licenses = prepare_rollback
            && targets.iter().any(|t| {
                t.changed
                    && t.state == LegacyTargetState::AppliedNew
                    && t.relative.starts_with("licenses/")
            });
        let mut created: Vec<(PathBuf, ObjectId)> = Vec::new();
        let skip_acl = self.skip_acl;
        let build = (|| -> Result<(FileEvidence, LegacyWitness), String> {
            if any_applied {
                for (key, needed) in [("undo", true), ("undo/licenses", any_licenses)] {
                    if !needed {
                        continue;
                    }
                    let path = self.staging.join(key);
                    check_path(&path)?;
                    if path.exists() {
                        return Err(format!(
                            "旧格式回滚目录已存在，无法证明归属，已保留现场：{key}"
                        ));
                    }
                    if skip_acl {
                        fs::create_dir(&path).map_err(|e| e.to_string())?;
                    } else {
                        super::super::acl::create_new_secure_dir(
                            &path,
                            super::super::acl::recovery_sddl(),
                        )?;
                        super::super::acl::verify_recovery_acl(&path)?;
                    }
                    let id = path_id(&path)?.ok_or("新建旧格式回滚目录已消失")?;
                    dirs.insert(key.to_string(), id.clone());
                    created.push((path, id));
                }
            }
            let witness = LegacyWitness {
                format: 1,
                transaction_id: self.journal.transaction_id.clone(),
                install_dir: self.dest.clone(),
                staging_id: staging_id.clone(),
                root_id: root_id.clone(),
                journal_id: primary_ev.id.clone(),
                journal: primary_ev.clone(),
                files: files.clone(),
                dirs: dirs.clone(),
                entries: entries.clone(),
                targets: targets.clone(),
                data_sid: self.journal.data_sid.clone(),
                manifest: self
                    .journal
                    .manifest
                    .iter()
                    .map(|m| ExpectedFile {
                        relative: m.relative.clone(),
                        len: m.len,
                        hash: m.hash.clone(),
                    })
                    .collect(),
                previous: self.journal.previous.clone(),
                next: self.journal.next.clone(),
                entries_started: Some(self.journal.entries_started),
                entries_completed: Some(self.journal.entries_completed),
                files_started: Some(self.journal.files_started),
                committed: Some(self.journal.committed),
                rolled_back: Some(self.journal.rolled_back),
            };
            let bytes = serde_json::to_vec_pretty(&witness).map_err(|e| e.to_string())?;
            let mut file = new_recovery_file(&wpath, skip_acl)?;
            let wid = object_id(&file)?;
            if let Err(error) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
                drop(file);
                let _ = delete_verified(&wpath, Some(&wid), None, false);
                return Err(format!("旧格式兼容见证写入失败：{error}"));
            }
            drop(file);
            if !skip_acl {
                if let Err(error) = super::super::acl::verify_recovery_acl(&wpath) {
                    let _ = delete_verified(&wpath, Some(&wid), None, false);
                    return Err(error);
                }
            }
            let ev = evidence(&wpath)?.ok_or("旧格式兼容见证写入后消失")?;
            if ev.id != wid
                || ev.len != bytes.len() as u64
                || ev.hash != super::super::driver::sha256_hex(&bytes)
            {
                let _ = delete_verified(&wpath, Some(&wid), None, false);
                return Err("旧格式兼容见证发布后核验失败，已保留现场".into());
            }
            Ok((ev, witness))
        })();
        match build {
            Ok((ev, witness)) => {
                self.legacy = Some(LegacyContinuity {
                    witness,
                    witness_ev: ev,
                    journal_ev: primary_ev,
                });
                #[cfg(test)]
                test_phase("legacy-witness-created");
                Ok(())
            }
            Err(error) => {
                for (path, id) in created.into_iter().rev() {
                    let _ = delete_verified(&path, Some(&id), None, true);
                }
                Err(error)
            }
        }
    }

    /// Publish a legacy journal without ever replacing an existing object in
    /// place. The witness binds the original journal identity and hash; a
    /// foreign/changed primary stops the publish before deletion.
    pub(super) fn persist_legacy(&mut self) -> Result<(), String> {
        let prepare_rollback = !self.journal.committed && !self.journal.rolled_back;
        self.ensure_legacy_witness(prepare_rollback)?;
        self.verify_recovery()?;
        let (wev, origin, cur_ev) = {
            let cont = self.legacy.as_ref().ok_or("缺少旧格式兼容见证")?;
            (
                cont.witness_ev.clone(),
                cont.witness.journal.id.clone(),
                cont.journal_ev.clone(),
            )
        };
        self.journal.legacy_witness = Some(wev);
        self.journal.legacy_origin_journal = Some(origin);
        let bytes = serde_json::to_vec_pretty(&self.journal).map_err(|e| e.to_string())?;
        let next = self.staging.join("journal.next");
        let primary = self.staging.join("journal.json");
        check_path(&next)?;
        if path_id(&next)?.is_some() {
            return Err("旧格式日志临时文件已存在，拒绝覆盖，已保留现场".into());
        }
        let mut file = new_recovery_file(&next, self.skip_acl)?;
        let next_id = object_id(&file)?;
        #[cfg(test)]
        test_phase("primary-created");
        if let Err(error) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
            drop(file);
            return Err(format!("旧格式日志写入失败，已保留现场：{error}"));
        }
        drop(file);
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&next)?;
        }
        let next_ev = evidence(&next)?.ok_or("旧格式日志临时文件写入后消失")?;
        if next_ev.id != next_id
            || next_ev.len != bytes.len() as u64
            || next_ev.hash != super::super::driver::sha256_hex(&bytes)
        {
            return Err("旧格式日志临时文件核验失败，已保留现场".into());
        }
        let disk_ev = evidence(&primary)?.ok_or("旧格式主日志缺失，已保留现场")?;
        if disk_ev != cur_ev {
            return Err("旧格式主日志在发布期间被替换或修改，已保留现场".into());
        }
        delete_verified_strict(
            &primary,
            Some(&cur_ev.id),
            Some(&cur_ev.hash),
            false,
            true,
        )?;
        #[cfg(test)]
        test_phase("legacy-primary-removed");
        move_unoccupied(&next, &primary)
            .map_err(|e| format!("旧格式日志发布失败，已保留现场：{e}"))?;
        let published = evidence(&primary)?.ok_or("旧格式主日志发布后消失")?;
        if published != next_ev {
            return Err("旧格式日志发布后核验失败，已保留现场".into());
        }
        self.legacy.as_mut().unwrap().journal_ev = published;
        #[cfg(test)]
        test_phase("legacy-persist-published");
        self.verify_recovery()?;
        Ok(())
    }

    pub(super) fn legacy_inventory_from_witness(
        &self,
        cont: &LegacyContinuity,
    ) -> Result<LegacyInventory, String> {
        let w = &cont.witness;
        let mut files = BTreeMap::new();
        for (key, ev) in &w.files {
            files.insert(key.clone(), (ev.id.clone(), ev.hash.clone()));
        }
        files.insert(
            "journal.json".into(),
            (cont.journal_ev.id.clone(), cont.journal_ev.hash.clone()),
        );
        files.insert(
            LEGACY_WITNESS_FILE.into(),
            (cont.witness_ev.id.clone(), cont.witness_ev.hash.clone()),
        );
        for t in &w.targets {
            if t.changed && t.state == LegacyTargetState::AppliedNew {
                let undo = self.staging.join("undo").join(&t.relative);
                if let Some(ev) = evidence(&undo)? {
                    let adopted = t
                        .adopted
                        .as_ref()
                        .ok_or_else(|| format!("旧格式撤销对象缺少见证：{}", t.relative))?;
                    if &ev != adopted {
                        return Err(format!("旧格式撤销对象与见证不符：undo/{}", t.relative));
                    }
                    files.insert(format!("undo/{}", t.relative), (ev.id, ev.hash));
                }
            }
        }
        Ok(LegacyInventory {
            files,
            dirs: w.dirs.clone(),
            staging_id: w.staging_id.clone(),
            root_id: w.root_id.clone(),
        })
    }

    pub(super) fn build_legacy_inventory(&self) -> Result<LegacyInventory, String> {
        let cont = self
            .legacy
            .as_ref()
            .ok_or("缺少旧格式兼容见证，拒绝建立清理清单")?;
        let inv = self.legacy_inventory_from_witness(cont)?;
        self.verify_legacy_remaining(&inv, &BTreeSet::new(), &BTreeSet::new())?;
        Ok(inv)
    }

    fn verify_legacy_undo_dir(&self, rel: &str, w: &LegacyWitness) -> Result<(), String> {
        let keys: &[&str] = if rel.starts_with("licenses/") {
            &["undo", "undo/licenses"]
        } else {
            &["undo"]
        };
        for key in keys {
            let expected = w
                .dirs
                .get(*key)
                .ok_or_else(|| format!("缺少兼容见证授权的回滚目录：{key}"))?;
            let path = self.staging.join(key);
            if path_id(&path)?.as_ref() != Some(expected) {
                return Err(format!("回滚目录身份与兼容见证不符：{key}"));
            }
            if !fs::symlink_metadata(&path)
                .map_err(|e| e.to_string())?
                .is_dir()
            {
                return Err(format!("回滚目录类型冲突：{key}"));
            }
            if !self.skip_acl {
                super::super::acl::verify_recovery_acl(&path)?;
            }
        }
        Ok(())
    }

    /// Legacy rollback from the immutable witness: preflight ALL items before
    /// any move, then move target -> undo/<rel> (unoccupied) and old/<rel> ->
    /// target (unoccupied). Never uses REPLACE_EXISTING or restore.tmp.
    pub(super) fn rollback_legacy_files(&mut self) -> Result<(), String> {
        self.ensure_legacy_witness(true)?;
        self.verify_recovery()?;
        let cont = self.legacy.clone().ok_or("缺少旧格式兼容见证")?;
        let w = &cont.witness;
        enum LegacyAction {
            MoveTargetThenBackup(FileEvidence, Option<FileEvidence>),
            MoveBackup(FileEvidence),
        }
        let mut actions: Vec<(usize, LegacyAction)> = Vec::new();
        for (i, rel) in MANAGED_FILES.iter().enumerate().rev() {
            let t = &w.targets[i];
            if !t.changed {
                continue;
            }
            let target = self.dest.join(rel);
            let undo = self.staging.join("undo").join(rel);
            let backup_key = format!("old/{rel}");
            let backup_ev = w.files.get(&backup_key).cloned();
            let actual = evidence(&target)?;
            let undo_ev = evidence(&undo)?;
            match t.state {
                LegacyTargetState::Original => continue,
                LegacyTargetState::Unchanged => continue,
                LegacyTargetState::AppliedNew => {
                    let adopted = t
                        .adopted
                        .clone()
                        .ok_or_else(|| format!("旧格式目标缺少见证证据：{rel}"))?;
                    if let (Some(old_hash), Some(backup)) = (&t.old_hash, &backup_ev) {
                        if actual.as_ref() == Some(backup) && &backup.hash == old_hash {
                            continue;
                        }
                    }
                    if t.old_hash.is_none() && actual.is_none() {
                        continue;
                    }
                    if t.old_hash.is_some() {
                        let backup = backup_ev
                            .clone()
                            .ok_or_else(|| format!("缺少可核验的旧副本：old/{rel}"))?;
                        if t.old_hash.as_deref() != Some(backup.hash.as_str()) {
                            return Err(format!("旧副本摘要与事务记录不符：old/{rel}"));
                        }
                        let backup_path = self.staging.join(&backup_key);
                        let disk_backup = evidence(&backup_path)?
                            .ok_or_else(|| format!("缺少可核验的旧副本：old/{rel}"))?;
                        if disk_backup != backup {
                            return Err(format!("旧副本身份或内容已变化：old/{rel}"));
                        }
                        if actual.as_ref() == Some(&adopted) && undo_ev.is_none() {
                            if path_id(&undo)?.is_some() {
                                return Err(format!("目标槽位已被占用，拒绝覆盖：undo/{rel}"));
                            }
                            self.verify_legacy_undo_dir(rel, w)?;
                            probe_movable(&target)?;
                            probe_movable(&backup_path)?;
                            actions.push((
                                i,
                                LegacyAction::MoveTargetThenBackup(
                                    adopted.clone(),
                                    Some(backup),
                                ),
                            ));
                        } else if actual.is_none() && undo_ev.as_ref() == Some(&adopted) {
                            if path_id(&target)?.is_some() {
                                return Err(format!("恢复目标槽位已被占用：{rel}"));
                            }
                            probe_movable(&backup_path)?;
                            actions.push((i, LegacyAction::MoveBackup(backup)));
                        } else {
                            return Err(format!("逆向恢复状态冲突：{rel}，已保留全部现场"));
                        }
                    } else {
                        if actual.as_ref() != Some(&adopted) || undo_ev.is_some() {
                            return Err(format!("逆向恢复状态冲突：{rel}，已保留全部现场"));
                        }
                        if path_id(&undo)?.is_some() {
                            return Err(format!("目标槽位已被占用，拒绝覆盖：undo/{rel}"));
                        }
                        self.verify_legacy_undo_dir(rel, w)?;
                        probe_movable(&target)?;
                        actions.push((i, LegacyAction::MoveTargetThenBackup(adopted, None)));
                    }
                }
                LegacyTargetState::Absent => {
                    if let (Some(old_hash), Some(backup)) = (&t.old_hash, &backup_ev) {
                        if &backup.hash != old_hash {
                            return Err(format!("旧副本摘要与事务记录不符：old/{rel}"));
                        }
                        let backup_path = self.staging.join(&backup_key);
                        let disk_backup = evidence(&backup_path)?
                            .ok_or_else(|| format!("缺少可核验的旧副本：old/{rel}"))?;
                        if disk_backup != *backup {
                            return Err(format!("旧副本身份或内容已变化：old/{rel}"));
                        }
                        if actual.is_none() && undo_ev.is_none() {
                            if path_id(&target)?.is_some() {
                                return Err(format!("恢复目标槽位已被占用：{rel}"));
                            }
                            probe_movable(&backup_path)?;
                            actions.push((i, LegacyAction::MoveBackup(backup.clone())));
                        } else if actual.as_ref() == Some(backup) && undo_ev.is_none() {
                            continue;
                        } else {
                            return Err(format!("逆向恢复状态冲突：{rel}，已保留全部现场"));
                        }
                    } else if t.old_hash.is_none() && actual.is_none() && undo_ev.is_none() {
                        continue;
                    } else {
                        return Err(format!("逆向恢复状态冲突：{rel}，已保留全部现场"));
                    }
                }
            }
        }
        for (i, action) in actions {
            let rel = MANAGED_FILES[i];
            let target = self.dest.join(rel);
            let undo = self.staging.join("undo").join(rel);
            let backup_path = self.staging.join("old").join(rel);
            match action {
                LegacyAction::MoveTargetThenBackup(expected, backup) => {
                    #[cfg(test)]
                    test_phase(&format!("rollback-before-move-{rel}"));
                    self.verify_legacy_undo_dir(rel, w)?;
                    let actual = evidence(&target)?
                        .ok_or_else(|| format!("恢复前目标已消失：{rel}"))?;
                    if actual != expected || evidence(&undo)?.is_some() {
                        return Err(format!("恢复前目标或撤销槽位已改变：{rel}，已保留现场"));
                    }
                    move_unoccupied(&target, &undo)
                        .map_err(|e| format!("保全待恢复目标 {rel}：{e}"))?;
                    if evidence(&undo)?.as_ref() != Some(&expected) {
                        return Err(format!("恢复换出对象核验失败：{rel}，已保留现场"));
                    }
                    #[cfg(test)]
                    test_phase(&format!("rollback-target-displaced-{rel}"));
                    if let Some(backup) = backup {
                        let bev = evidence(&backup_path)?
                            .ok_or_else(|| format!("恢复前旧副本已消失：old/{rel}"))?;
                        if bev != backup {
                            return Err(format!("旧副本在恢复前发生变化：old/{rel}"));
                        }
                        if path_id(&target)?.is_some() {
                            return Err(format!("恢复目标槽位出现未知对象：{rel}"));
                        }
                        move_unoccupied(&backup_path, &target)
                            .map_err(|e| format!("恢复 {rel} 失败：{e}"))?;
                        if evidence(&target)?.as_ref() != Some(&backup) {
                            return Err(format!("恢复后目标核验失败：{rel}"));
                        }
                    }
                }
                LegacyAction::MoveBackup(backup) => {
                    #[cfg(test)]
                    test_phase(&format!("rollback-before-move-{rel}"));
                    let bev = evidence(&backup_path)?
                        .ok_or_else(|| format!("恢复前旧副本已消失：old/{rel}"))?;
                    if bev != backup {
                        return Err(format!("旧副本在恢复前发生变化：old/{rel}"));
                    }
                    if path_id(&target)?.is_some() {
                        return Err(format!("恢复目标槽位出现未知对象：{rel}"));
                    }
                    move_unoccupied(&backup_path, &target)
                        .map_err(|e| format!("恢复 {rel} 失败：{e}"))?;
                    if evidence(&target)?.as_ref() != Some(&backup) {
                        return Err(format!("恢复后目标核验失败：{rel}"));
                    }
                }
            }
            #[cfg(test)]
            test_phase(&format!("rollback-after-{rel}"));
        }
        for (i, rel) in MANAGED_FILES.iter().enumerate() {
            let t = &w.targets[i];
            if !t.changed {
                continue;
            }
            let actual = evidence(&self.dest.join(rel))?;
            match (&t.old_hash, &actual) {
                (Some(old_hash), Some(ev)) if &ev.hash == old_hash => {}
                (None, None) => {}
                _ => return Err(format!("恢复后前态不一致：{rel}")),
            }
        }
        Ok(())
    }

    pub(super) fn verify_legacy_remaining(
        &self,
        inv: &LegacyInventory,
        consumed_files: &BTreeSet<String>,
        consumed_dirs: &BTreeSet<String>,
    ) -> Result<(), String> {
        if path_id(&self.staging)?.as_ref() != Some(&inv.staging_id)
            || path_id(&self.dest)?.as_ref() != Some(&inv.root_id)
        {
            return Err("旧事务目录或根目录身份在清理期间变化，已保留".into());
        }
        fn walk(
            base: &Path,
            rel_prefix: &str,
            inv: &LegacyInventory,
            consumed_files: &BTreeSet<String>,
            consumed_dirs: &BTreeSet<String>,
        ) -> Result<(), String> {
            check_path(base)?;
            for entry in fs::read_dir(base).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let path = entry.path();
                check_path(&path)?;
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "事务文件名无效")?;
                let rel = if rel_prefix.is_empty() {
                    name
                } else {
                    format!("{rel_prefix}/{name}")
                };
                let ty = entry.file_type().map_err(|e| e.to_string())?;
                if ty.is_file() {
                    let Some((expected_id, expected_hash)) = inv.files.get(&rel) else {
                        return Err(format!("旧格式清理发现未授权对象，已保留：{rel}"));
                    };
                    if consumed_files.contains(&rel) {
                        return Err(format!("已消费旧格式位置出现新对象，已保留：{rel}"));
                    }
                    let ev = evidence(&path)?.ok_or("旧格式清理对象已消失")?;
                    if &ev.id != expected_id || &ev.hash != expected_hash {
                        return Err(format!(
                            "旧格式对象身份或内容在清理期间被替换，已保留：{rel}"
                        ));
                    }
                } else if ty.is_dir() {
                    let Some(expected_id) = inv.dirs.get(&rel) else {
                        return Err(format!("旧格式清理发现未授权目录，已保留：{rel}"));
                    };
                    if consumed_dirs.contains(&rel) {
                        return Err(format!("已消费旧格式目录位置出现新对象，已保留：{rel}"));
                    }
                    if path_id(&path)?.as_ref() != Some(expected_id) {
                        return Err(format!("旧格式目录身份在清理期间被替换，已保留：{rel}"));
                    }
                    walk(&path, &rel, inv, consumed_files, consumed_dirs)?;
                } else {
                    return Err(format!("旧格式清理发现未知类型对象，已保留：{rel}"));
                }
            }
            Ok(())
        }
        walk(&self.staging, "", inv, consumed_files, consumed_dirs)
    }

    pub(super) fn verify_modern_remaining(&self, allowed_files: &[&str]) -> Result<(), String> {
        check_tree(&self.staging, allowed_files)
    }

    // Validate the entire unpublished set before deleting anything. A complete
    // first write records both IDs, including a still-empty checkpoint.
    pub(super) fn prepare_members(&self) -> Result<Vec<(PathBuf, ObjectId, String)>, String> {
        let j = &self.journal;
        let names = [
            "checkpoint.next",
            "checkpoint.json",
            "journal.next",
            "journal.json",
        ];
        check_tree(&self.staging, &names)?;
        if path_id(&self.staging)? != j.staging_id || path_id(&self.dest)? != j.root_id {
            return Err("准备区目录身份已改变".into());
        }
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&self.staging)?;
        }
        let expected = serde_json::to_vec_pretty(j).map_err(|e| e.to_string())?;
        let mut out = vec![];
        let mut keys = std::collections::HashSet::new();
        for name in names {
            let path = self.staging.join(name);
            let Some(id) = path_id(&path)? else { continue };
            let key = name.replace(".next", ".json");
            if !keys.insert(key.clone()) || j.owned.get(&key) != Some(&id) {
                return Err(format!("准备文件无创建凭据：{name}，已保留"));
            }
            let _lock = pin(&path, false, Some(&id))?;
            if !self.skip_acl {
                super::super::acl::verify_recovery_acl(&path)?;
            }
            let bytes = fs::read(&path).map_err(|e| format!("{name}：{e}"))?;
            if bytes != expected
                && !(name == "checkpoint.next"
                    && bytes.is_empty()
                    && self.staging.join("journal.next").is_file())
            {
                return Err(format!("准备文件不完整：{name}"));
            }
            out.push((path, id, sha256_hex(&bytes)));
        }
        Ok(out)
    }

    pub(super) fn discard_preparation(&self) -> Result<(), String> {
        let _root = pin(&self.dest, true, self.journal.root_id.as_ref())?;
        let stage = pin(&self.staging, true, self.journal.staging_id.as_ref())?;
        for (path, id, digest) in self.prepare_members()? {
            delete_verified_strict(&path, Some(&id), Some(&digest), false, true)?;
        }
        check_tree(&self.staging, &[])?;
        drop(stage);
        delete_verified_strict(&self.staging, self.journal.staging_id.as_ref(), None, true, true)
    }
}
