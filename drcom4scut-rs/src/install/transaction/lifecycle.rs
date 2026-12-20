//! Format 4 lifecycle, unified entry observation/action state, rollback
//! capability preflight, and verified legacy cleanup inventory.
use super::super::driver::sha256_hex;
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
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

    pub(super) fn cleaning(&self) -> bool {
        self.staging
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with(CLEANING))
    }

    pub(in crate::install) fn is_empty_residue(&self) -> bool {
        self.residue && self.journal.format != 0 && !self.staging.join("journal.json").exists()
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
        move_unoccupied(&temp, &path).map_err(|e| format!("发布入口动作记录失败：{e}"))?;
        if path_id(&path)?.as_ref() != Some(&new_id) {
            return Err("入口动作记录发布后身份变化".into());
        }
        next.seq = self.journal.entry_seq + 1;
        self.journal.entry_state_id = Some(new_id.clone());
        self.journal.entry_state_hash = Some(new_hash);
        self.journal.entry_seq = next.seq;
        self.journal.owned.insert(ENTRY_STATE_FILE.into(), new_id);
        self.persist()?;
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

    pub(in crate::install) fn complete_entry_step(&mut self, step: usize) -> Result<(), String> {
        let mut s = self.load_entry_state()?.ok_or("缺少入口动作记录")?;
        if s.phase != EntryStatePhase::Writing || s.armed_step != Some(step) || s.completed_steps != step {
            return Err("入口正向动作完成状态无效".into());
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
                        // took effect; keep armed and allow re-executing step armed.
                        return Ok(());
                    }
                    return Err("入口补偿游标与当前实际前缀冲突，已停止恢复".into());
                }
                if current_prefix == remaining {
                    Ok(())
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
            return Ok(());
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
        if self.journal.format == 4 && self.journal.entries_hash.is_some() {
            let bytes = fs::read(self.staging.join("entries.json"))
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

    // ---- Legacy (< 3) ownership inventory (R4-D) ----

    pub(super) fn build_legacy_inventory(&self) -> Result<LegacyInventory, String> {
        let j = &self.journal;
        let staging_id = path_id(&self.staging)?.ok_or("旧事务目录已消失")?;
        let root_id = path_id(&self.dest)?.ok_or("安装根目录已消失")?;
        let mut files = BTreeMap::new();
        let mut dirs = BTreeMap::new();

        // Walk the exact staging tree and accept only files that ALREADY exist
        // AND can be authenticated for this format < 3 record right now.
        // journal.next, restore.tmp, checkpoint.json, plan.json are NEVER authorized.
        let primary = self.staging.join("journal.json");
        let primary_ev = evidence(&primary)?.ok_or("旧事务缺少 journal.json")?;
        if !self.skip_acl {
            super::super::acl::verify_recovery_acl(&primary)?;
        }
        let parsed: Journal = serde_json::from_slice(&fs::read(&primary).map_err(|e| e.to_string())?)
            .map_err(|e| format!("旧事务记录损坏：{e}"))?;
        if &parsed != j {
            return Err("旧事务记录内容与内存状态不符".into());
        }
        files.insert("journal.json".into(), (primary_ev.id, primary_ev.hash));

        let entries_path = self.staging.join("entries.json");
        if let Some(ev) = evidence(&entries_path)? {
            if !(j.entries_started || j.files_started || j.entries_hash.is_some()) {
                return Err("旧格式事务不含入口快照证据，拒绝认领或删除 entries.json".into());
            }
            if !self.skip_acl {
                super::super::acl::verify_recovery_acl(&entries_path)?;
            }
            files.insert("entries.json".into(), (ev.id, ev.hash));
        }

        let allowed_folders: &[&str] = if j.files_started || j.format == 0 {
            &["new", "old"]
        } else {
            &["new"]
        };
        for folder in allowed_folders {
            let fdir = self.staging.join(folder);
            if let Some(id) = path_id(&fdir)? {
                if !fs::symlink_metadata(&fdir)
                    .map_err(|e| e.to_string())?
                    .is_dir()
                {
                    return Err(format!("旧格式事务目录类型冲突：{folder}"));
                }
                dirs.insert((*folder).into(), id);
                let ldir = fdir.join("licenses");
                if let Some(lid) = path_id(&ldir)? {
                    if !fs::symlink_metadata(&ldir)
                        .map_err(|e| e.to_string())?
                        .is_dir()
                    {
                        return Err(format!("旧格式事务子目录类型冲突：{folder}/licenses"));
                    }
                    dirs.insert(format!("{folder}/licenses"), lid);
                }
            }
            for rel in MANAGED_FILES {
                let key = format!("{folder}/{rel}");
                let path = self.staging.join(&key);
                let Some(ev) = evidence(&path)? else {
                    continue;
                };
                match *folder {
                    "new" => {
                        let expected = j
                            .manifest
                            .iter()
                            .find(|m| m.relative == *rel)
                            .map(|m| m.hash.as_str())
                            .or_else(|| {
                                j.changes
                                    .iter()
                                    .find(|c| c.relative == *rel)
                                    .map(|c| c.new_hash.as_str())
                            });
                        if expected != Some(ev.hash.as_str()) {
                            return Err(format!("旧格式事务暂存文件无法核验：{key}，已保留"));
                        }
                    }
                    "old" => {
                        if !j
                            .changes
                            .iter()
                            .any(|c| c.relative == *rel && c.old_hash.as_deref() == Some(ev.hash.as_str()))
                        {
                            return Err(format!("旧格式事务备份文件无法核验：{key}，已保留"));
                        }
                        if !self.skip_acl {
                            super::super::acl::verify_recovery_acl(&path)?;
                        }
                    }
                    _ => unreachable!(),
                }
                files.insert(key, (ev.id, ev.hash));
            }
        }
        let inv = LegacyInventory {
            files,
            dirs,
            staging_id,
            root_id,
        };
        // Ensure zero unexpected items currently exist anywhere under staging.
        self.verify_legacy_remaining(&inv, &BTreeSet::new(), &BTreeSet::new())?;
        Ok(inv)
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
                    let Some((expected_id, _)) = inv.files.get(&rel) else {
                        return Err(format!("旧格式清理发现未授权对象，已保留：{rel}"));
                    };
                    if consumed_files.contains(&rel) {
                        return Err(format!("已消费旧格式位置出现新对象，已保留：{rel}"));
                    }
                    if path_id(&path)?.as_ref() != Some(expected_id) {
                        return Err(format!("旧格式对象身份在清理期间被替换，已保留：{rel}"));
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
