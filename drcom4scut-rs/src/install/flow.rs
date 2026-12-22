//! 安装与卸载编排。文件事务可在临时目录实测；驱动/注册表走可注入接口。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::acl;
use super::driver::DriverHost;
use super::identity::{self, new_install_id, InstallState};
use super::knownfolder;
use super::origin::Origin;
use super::process;
use super::registry;
use super::shortcuts;
use super::transaction::{self, EntryObserver, Transaction};
use super::validate::{self, PathReject};
use super::{GUI_EXE_NAME, UNINSTALL_EXE_NAME};

#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub install_dir: PathBuf,
    pub desktop_shortcut: bool,
    pub start_menu_shortcut: bool,
    pub launch_after: bool,
    pub oem_silent_npcap: Option<PathBuf>,
    pub oem_sha256: Option<String>,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self {
            install_dir: PathBuf::from(format!(
                r"C:\Program Files\{}",
                super::DEFAULT_INSTALL_DIR_NAME
            )),
            desktop_shortcut: true,
            start_menu_shortcut: true,
            launch_after: true,
            oem_silent_npcap: None,
            oem_sha256: None,
        }
    }
}

/// Choose the default installation directory for GUI and CLI setup.
/// Fresh installs default to `default_dir` (`Program Files\TideLink`).
/// Existing installations still using the legacy `drcom4scutGUI` folder name
/// default to a sibling `TideLink` directory so they migrate cleanly, while
/// custom directory names stay in place unless explicitly changed.
pub fn resolve_initial_install_dir(registered: Option<&Path>, default_dir: &Path) -> PathBuf {
    let Some(existing) = registered else {
        return default_dir.to_path_buf();
    };
    let clean = validate::logical_normalize(&existing.to_string_lossy())
        .unwrap_or_else(|_| existing.to_path_buf());
    if clean
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(super::LEGACY_INSTALL_DIR_NAME))
    {
        return clean.with_file_name(super::DEFAULT_INSTALL_DIR_NAME);
    }
    clean
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub ok: bool,
    pub install_dir: String,
    pub version: String,
    pub driver: String,
    pub need_reboot: bool,
    pub message: String,
    pub launch: bool,
}

#[derive(Clone)]
pub struct Payload {
    pub gui: Vec<u8>,
    pub uninstall: Vec<u8>,
    pub notice: Vec<u8>,
    pub gpl: Vec<u8>,
    pub lucide: Vec<u8>,
}

impl Payload {
    fn files(&self) -> [(&'static str, &[u8]); 5] {
        [
            (GUI_EXE_NAME, &self.gui),
            (UNINSTALL_EXE_NAME, &self.uninstall),
            ("licenses/NOTICE.txt", &self.notice),
            ("licenses/GPL-3.0.txt", &self.gpl),
            ("licenses/lucide-LICENSE", &self.lucide),
        ]
    }
}

pub fn default_payload() -> Result<Payload, String> {
    #[cfg(embed_payload)]
    {
        Ok(Payload {
            gui: include_bytes!(env!("DRCOM_GUI_EXE")).to_vec(),
            uninstall: include_bytes!(env!("DRCOM_UNINSTALL_EXE")).to_vec(),
            notice: include_bytes!("../../resources/licenses/NOTICE.txt").to_vec(),
            gpl: include_bytes!("../../resources/licenses/GPL-3.0.txt").to_vec(),
            lucide: include_bytes!("../../resources/lucide-LICENSE").to_vec(),
        })
    }
    #[cfg(not(embed_payload))]
    {
        Err("安装器未嵌入 GUI 负载。请使用 publish-setup.ps1 构建。".into())
    }
}

pub fn validate_options(
    opts: &InstallOptions,
    system_root: &Path,
    program_files_x86: Option<&Path>,
) -> Result<PathBuf, PathReject> {
    let dir = validate::validate_install_dir(
        &opts.install_dir.to_string_lossy(),
        system_root,
        program_files_x86,
    )?;
    let pending = if super::sid::is_elevated() {
        Transaction::load_pending(&dir, false)
            .map_err(PathReject::RecoveryRequired)?
            .is_some()
    } else {
        // The unelevated configuration window can route a candidate to the
        // elevated worker; only the worker may authenticate and apply a journal.
        Transaction::has_pending(&dir).map_err(PathReject::RecoveryRequired)?
    };
    if !pending {
        validate::reject_foreign_occupied(&dir)?;
    }
    Ok(dir)
}

/// Read-only checks must run before asking a working client to disconnect.
fn preflight_install_dir(dir: &Path) -> Result<bool, String> {
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    validate::validate_install_dir(&dir.to_string_lossy(), &system, None)
        .map_err(|e| e.message())?;
    Transaction::reject_pending(dir)?;
    validate::reject_reparse_in_chain(&dir.join("install-state.json")).map_err(|e| e.message())?;
    validate::reject_foreign_occupied(dir).map_err(|e| e.message())?;
    let upgrade = validate::is_our_install(dir);
    if upgrade {
        let plan = plan_uninstall(&dir.join(UNINSTALL_EXE_NAME))?;
        preflight_owned(&plan)?;
        for rel in plan
            .state
            .owned_files
            .iter()
            .filter(|rel| !rel.starts_with("runtime/"))
        {
            if !dir.join(rel).is_file() {
                return Err(format!(
                    "安装不完整：{rel}。请先核查是否有匹配版本的恢复文件。"
                ));
            }
        }
    }
    Ok(upgrade)
}

/// Validate first; an unmarked nonempty directory is never cleaned automatically.
pub fn prepare_install_dir(dir: &Path) -> Result<(), String> {
    preflight_install_dir(dir)?;
    Ok(())
}

fn validate_payload(payload: &Payload) -> Result<(), String> {
    if !super::pe::is_amd64_pe(&payload.gui)
        || !super::pe::is_amd64_pe(&payload.uninstall)
        || payload.notice.is_empty()
        || payload.gpl.is_empty()
        || payload.lucide.is_empty()
    {
        return Err("安装包负载损坏或架构不匹配，请重新取得安装包。".into());
    }
    Ok(())
}

fn verify_registered_install(dir: &Path) -> Result<(), String> {
    if !registry::registered_install_dir()?
        .as_deref()
        .is_some_and(|registered| {
            identity::normalize_for_compare(registered) == identity::normalize_for_compare(dir)
        })
    {
        return Err("安装身份与系统卸载登记无法共同核验。请先恢复匹配版本的登记和文件。".into());
    }
    Ok(())
}

fn verify_upgrade_payload(dir: &Path) -> Result<(), String> {
    validate::reject_reparse_in_chain(&dir.join("install-state.json")).map_err(|e| e.message())?;
    if !validate::is_our_install(dir) {
        return Ok(());
    }
    verify_registered_install(dir)?;
    for name in [GUI_EXE_NAME, UNINSTALL_EXE_NAME] {
        let path = dir.join(name);
        validate::reject_reparse_in_chain(&path).map_err(|e| e.message())?;
        let bytes = std::fs::read(&path).map_err(|e| format!("无法核验旧安装文件 {name}：{e}"))?;
        if !super::pe::is_amd64_pe(&bytes) {
            return Err(format!("旧安装文件无效：{name}"));
        }
    }
    Ok(())
}

fn prepare_user_data(tx: &mut Transaction, sid: &str, skip_acl: bool) -> Result<(), String> {
    let user_acl = acl::user_data_sddl(sid)?;
    let container_acl = acl::data_container_sddl();
    let data = tx.dest.join("data");
    let users = data.join("users");
    let user = users.join(sid);
    // The config directory is sufficient for user_data_ready. The GUI writes
    // .ready as the user, so a failed install leaves no marker in user data.
    for (path, sddl) in [
        (data, Some(&container_acl)),
        (users, Some(&container_acl)),
        (user.clone(), Some(&user_acl)),
        (user.join("config"), None),
        (user.join("logs"), None),
    ] {
        validate::reject_reparse_in_chain(&path).map_err(|e| e.message())?;
        let acl = sddl.filter(|_| !skip_acl);
        if path.is_dir() {
            continue;
        }
        // Write ahead of creation, so a process exit cannot leave an
        // unrecorded directory. Only empty directories are removed on rollback.
        tx.record_created_dir(&path)?;
        if let Some(sddl) = acl {
            acl::create_new_secure_dir(&path, sddl)?;
        } else {
            std::fs::create_dir(&path).map_err(|e| e.to_string())?;
        }
        tx.confirm_created_dir(&path)?;
    }
    Ok(())
}

pub fn install_files(
    opts: &InstallOptions,
    origin: &Origin,
    payload: &Payload,
    skip_acl: bool,
) -> Result<InstallState, String> {
    install_files_with(opts, origin, payload, skip_acl, None, || Ok(()), || Ok(()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryAction {
    LinkWrite(usize),
    LinkRemove(usize),
    RegCreateKey,
    RegSetField(usize),
}

#[derive(Debug, Clone)]
struct EntryActionPlan {
    steps: Vec<EntryAction>,
}

impl EntryActionPlan {
    fn from_snapshot(entries: &EntrySnapshot) -> Self {
        let mut steps = Vec::new();
        for (i, link) in entries.links.iter().enumerate() {
            if link.create && link.bytes != link.after {
                steps.push(EntryAction::LinkWrite(i));
            }
        }
        for (i, link) in entries.links.iter().enumerate() {
            if !link.create && link.bytes != link.after {
                steps.push(EntryAction::LinkRemove(i));
            }
        }
        if let Some(planned) = &entries.planned {
            let changed: Vec<usize> = (0..registry::field_count())
                .filter(|&idx| entries.registration.values()[idx] != planned.values()[idx])
                .collect();
            if !entries.registration.existed() && planned.existed() {
                steps.push(EntryAction::RegCreateKey);
            }
            for idx in changed {
                steps.push(EntryAction::RegSetField(idx));
            }
        }
        Self { steps }
    }

    fn classify_prefix(
        &self,
        entries: &EntrySnapshot,
        actual_reg: &registry::RegistrationSnapshot,
        actual_links: &[Option<Vec<u8>>],
    ) -> Result<usize, String> {
        let planned = entries
            .planned
            .as_ref()
            .ok_or("系统入口缺少预期登记计划")?;
        if actual_links.len() != entries.links.len() {
            return Err("快捷方式观察数量不匹配，已保留现场".into());
        }
        entries.registration.check_transition(planned, actual_reg)?;
        for (link, now) in entries.links.iter().zip(actual_links) {
            if now != &link.bytes && now != &link.after {
                return Err("快捷方式出现未知改写，已保留现场".into());
            }
        }
        let mut first_old = None;
        for (idx, step) in self.steps.iter().enumerate() {
            let is_new = match *step {
                EntryAction::LinkWrite(i) | EntryAction::LinkRemove(i) => {
                    actual_links[i] == entries.links[i].after
                }
                EntryAction::RegCreateKey => actual_reg.existed(),
                EntryAction::RegSetField(f) => actual_reg.values()[f] == planned.values()[f],
            };
            if is_new {
                if first_old.is_some() {
                    return Err(
                        "系统入口状态不符合既定执行顺序（疑似外部乱序或局部写入），已保留现场"
                            .into(),
                    );
                }
            } else if first_old.is_none() {
                first_old = Some(idx);
            }
        }
        Ok(first_old.unwrap_or(self.steps.len()))
    }
}

trait EntryBackend {
    fn read_state(
        &self,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(registry::RegistrationSnapshot, Vec<Option<Vec<u8>>>), String>;
    fn apply_step(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(), String>;
    fn apply_step_with_id(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
        _expected_link_id: Option<&transaction::ObjectId>,
    ) -> Result<Option<transaction::ObjectId>, String> {
        self.apply_step(step_index, step, dir, entries).map(|_| None)
    }
    fn undo_step(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(), String>;
    fn undo_step_with_id(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
        _expected_link_id: Option<&transaction::ObjectId>,
    ) -> Result<(), String> {
        self.undo_step(step_index, step, dir, entries)
    }
    fn notify_shell(&mut self);
}

struct RealEntryBackend;

impl EntryBackend for RealEntryBackend {
    fn read_state(
        &self,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(registry::RegistrationSnapshot, Vec<Option<Vec<u8>>>), String> {
        let reg = read_current_registration(dir)?;
        let links = entries
            .links
            .iter()
            .map(LinkSnapshot::read)
            .collect::<Result<Vec<_>, _>>()?;
        Ok((reg, links))
    }

    fn apply_step(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(), String> {
        self.apply_step_with_id(step_index, step, dir, entries, None)
            .map(|_| ())
    }

    fn apply_step_with_id(
        &mut self,
        _step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
        expected_link_id: Option<&transaction::ObjectId>,
    ) -> Result<Option<transaction::ObjectId>, String> {
        match step {
            EntryAction::LinkWrite(i) => {
                let link = &entries.links[i];
                let new_bytes = link.after.as_deref().ok_or("缺少预期快捷方式字节")?;
                std::fs::create_dir_all(link.path.parent().ok_or("快捷方式目录缺失")?)
                    .map_err(|e| e.to_string())?;
                shortcuts::replace_link_if_identity(
                    &link.path,
                    &link.target,
                    link.bytes.as_deref(),
                    expected_link_id,
                    new_bytes,
                )
                .map(Some)
            }
            EntryAction::LinkRemove(i) => {
                let link = &entries.links[i];
                let old_bytes = link.bytes.as_deref().ok_or("待移除快捷方式缺少原字节")?;
                shortcuts::remove_if_identity(&link.path, &link.target, old_bytes, expected_link_id)
                    .map(|_| None)
            }
            EntryAction::RegCreateKey => registry::create_key_checked(dir).map(|_| None),
            EntryAction::RegSetField(f) => {
                let planned = entries.planned.as_ref().ok_or("缺少登记计划")?;
                let new_val = planned.values()[f]
                    .as_ref()
                    .ok_or("登记计划不能删除字段")?;
                registry::set_field_checked(
                    dir,
                    f,
                    entries.registration.values()[f].as_ref(),
                    new_val,
                )
                .map(|_| None)
            }
        }
    }

    fn undo_step(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(), String> {
        self.undo_step_with_id(step_index, step, dir, entries, None)
    }

    fn undo_step_with_id(
        &mut self,
        _step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
        expected_link_id: Option<&transaction::ObjectId>,
    ) -> Result<(), String> {
        match step {
            EntryAction::LinkWrite(i) => {
                let link = &entries.links[i];
                let new_bytes = link.after.as_deref().ok_or("缺少预期快捷方式字节")?;
                if let Some(old_bytes) = link.bytes.as_deref() {
                    shortcuts::replace_link_if_identity(
                        &link.path,
                        &link.target,
                        Some(new_bytes),
                        expected_link_id,
                        old_bytes,
                    )
                    .map(|_| ())
                } else {
                    shortcuts::remove_if_identity(
                        &link.path,
                        &link.target,
                        new_bytes,
                        expected_link_id,
                    )
                }
            }
            EntryAction::LinkRemove(i) => {
                let link = &entries.links[i];
                let old_bytes = link.bytes.as_deref().ok_or("缺少原快捷方式字节")?;
                shortcuts::replace_link_if_identity(&link.path, &link.target, None, None, old_bytes)
                    .map(|_| ())
            }
            EntryAction::RegCreateKey => registry::delete_empty_key_checked(dir),
            EntryAction::RegSetField(f) => {
                let planned = entries.planned.as_ref().ok_or("缺少登记计划")?;
                registry::restore_field_checked(
                    dir,
                    f,
                    planned.values()[f].as_ref(),
                    entries.registration.values()[f].as_ref(),
                )
            }
        }
    }

    fn notify_shell(&mut self) {
        shortcuts::notify_shell();
    }
}

fn read_current_registration(dir: &Path) -> Result<registry::RegistrationSnapshot, String> {
    #[cfg(test)]
    {
        tests::mock_registration(dir)
    }
    #[cfg(not(test))]
    {
        registry::RegistrationSnapshot::current(dir)
    }
}

struct SnapshotObserver<'a> {
    source: &'a Origin,
    expected: Option<&'a EntrySnapshot>,
}

impl SnapshotObserver<'_> {
    fn resolve(&self, tx: &Transaction) -> Result<Option<EntrySnapshot>, String> {
        if let Some(e) = self.expected {
            // Confirm serialized witness on disk matches the caller's expected snapshot
            // whenever entries.json or terminal_entries exists.
            if let Some(disk) = tx.recovery_entries::<EntrySnapshot>()? {
                if serde_json::to_vec(&disk).map_err(|e| e.to_string())?
                    != serde_json::to_vec(e).map_err(|e| e.to_string())?
                {
                    return Err("入口快照与磁盘凭据不符，已保留现场".into());
                }
            }
            return Ok(Some(e.clone()));
        }
        tx.recovery_entries::<EntrySnapshot>()
    }
}

impl transaction::EntryObserver for SnapshotObserver<'_> {
    fn verify(
        &self,
        tx: &Transaction,
        expectation: transaction::EntryExpectation,
    ) -> Result<(), String> {
        match expectation {
            transaction::EntryExpectation::EmptyResidue => {
                if !tx.is_empty_residue() {
                    return Err("非空清理残留不允许跳过系统入口核验".into());
                }
                Ok(())
            }
            transaction::EntryExpectation::Original => {
                let Some(entries) = self.resolve(tx)? else {
                    if tx.needs_snapshot() {
                        return Err("缺少可验证的系统入口凭据，已保留现场".into());
                    }
                    return Ok(());
                };
                tx.check_entry_owner(&self.source.sid)?;
                entries.validate_recovery(
                    &tx.dest,
                    self.source,
                    tx.registration_size(),
                    tx.modern(),
                )?;
                let (old, _) = entries.observe(&tx.dest)?;
                if !old || tx.ambiguous_legacy() {
                    return Err("系统入口非原态，已保留事务材料".into());
                }
                Ok(())
            }
            transaction::EntryExpectation::Updated => {
                let Some(entries) = self.resolve(tx)? else {
                    if tx.needs_snapshot() {
                        return Err("缺少可验证的系统入口凭据，已保留现场".into());
                    }
                    return Ok(());
                };
                tx.check_entry_owner(&self.source.sid)?;
                entries.validate_recovery(
                    &tx.dest,
                    self.source,
                    tx.registration_size(),
                    tx.modern(),
                )?;
                let (_, new) = entries.observe(&tx.dest)?;
                if !new {
                    return Err("系统入口终态已偏离计划，已保留事务材料".into());
                }
                if tx.modern() {
                    if let Some(es) = tx.load_entry_state()? {
                        let plan = EntryActionPlan::from_snapshot(&entries);
                        let (_links, link_ids) = read_link_ids(&entries)?;
                        check_written_link_ids(
                            &plan,
                            &entries,
                            &link_ids,
                            &es,
                            plan.steps.len(),
                            true,
                        )?;
                    }
                }
                Ok(())
            }
            transaction::EntryExpectation::Terminal => {
                verify_disk_entries_with(tx, self.source, self.expected)
            }
        }
    }

    fn pin_links(&self, tx: &Transaction) -> Result<Vec<std::fs::File>, String> {
        use std::os::windows::fs::OpenOptionsExt;
        let Ok(Some(entries)) = self.resolve(tx) else {
            return Ok(Vec::new());
        };
        let mut pins = Vec::new();
        for link in &entries.links {
            validate::reject_reparse_in_chain(&link.path).map_err(|e| e.message())?;
            match std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1) // FILE_SHARE_READ only: blocks write/delete/replace
                .custom_flags(0x00200000)
                .open(&link.path)
            {
                Ok(f) => {
                    if !f.metadata().map_err(|e| e.to_string())?.is_file() {
                        return Err("快捷方式路径类型冲突，已保留现场".into());
                    }
                    pins.push(f);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if let Some(parent) = link.path.parent() {
                        if parent.is_dir() {
                            validate::reject_reparse_in_chain(parent).map_err(|e| e.message())?;
                            if let Ok(d) = std::fs::OpenOptions::new()
                                .read(true)
                                .share_mode(3)
                                .custom_flags(0x02200000)
                                .open(parent)
                            {
                                pins.push(d);
                            }
                        }
                    }
                }
                Err(e) => return Err(format!("无法保护快捷方式 {}：{e}", link.path.display())),
            }
        }
        Ok(pins)
    }
}

struct EmptyResidueObserver;

impl transaction::EntryObserver for EmptyResidueObserver {
    fn verify(
        &self,
        tx: &Transaction,
        expectation: transaction::EntryExpectation,
    ) -> Result<(), String> {
        if expectation == transaction::EntryExpectation::EmptyResidue && tx.is_empty_residue() {
            return Ok(());
        }
        Err("只有严格空的终态残留允许使用空观察器".into())
    }
}

fn read_link_ids(
    entries: &EntrySnapshot,
) -> Result<(Vec<Option<Vec<u8>>>, Vec<Option<transaction::ObjectId>>), String> {
    let mut bytes = Vec::with_capacity(entries.links.len());
    let mut ids = Vec::with_capacity(entries.links.len());
    for link in &entries.links {
        match link.read_with_id()? {
            Some((b, id)) => {
                bytes.push(Some(b));
                ids.push(Some(id));
            }
            None => {
                bytes.push(None);
                ids.push(None);
            }
        }
    }
    Ok((bytes, ids))
}

fn check_written_link_ids(
    plan: &EntryActionPlan,
    entries: &EntrySnapshot,
    actual_ids: &[Option<transaction::ObjectId>],
    es: &transaction::EntryState,
    prefix: usize,
    require_recorded: bool,
) -> Result<(), String> {
    for &idx in es.link_ids.keys() {
        if idx >= entries.links.len() {
            return Err("入口动作记录包含无效快捷方式索引，已保留现场".into());
        }
    }
    for (step_idx, step) in plan.steps.iter().take(prefix).enumerate() {
        if let EntryAction::LinkWrite(i) = *step {
            match es.link_ids.get(&i) {
                Some(expected_id) => {
                    if actual_ids.get(i).and_then(Option::as_ref) != Some(expected_id) {
                        return Err(format!(
                            "快捷方式对象身份已变化（同字节不同对象，步骤 {step_idx}），禁止自动撤销并保留现场"
                        ));
                    }
                }
                None if require_recorded => {
                    return Err(format!(
                        "缺少本事务创建快捷方式的对象身份记录（步骤 {step_idx}），禁止自动撤销并保留现场"
                    ));
                }
                None => {}
            }
        }
    }
    Ok(())
}

fn check_untouched_link_orig_ids(
    plan: &EntryActionPlan,
    entries: &EntrySnapshot,
    actual_ids: &[Option<transaction::ObjectId>],
    prefix: usize,
) -> Result<(), String> {
    for (step_idx, step) in plan.steps.iter().enumerate().skip(prefix) {
        let i = match *step {
            EntryAction::LinkRemove(i) => i,
            EntryAction::LinkWrite(i) if entries.links[i].bytes.is_some() => i,
            _ => continue,
        };
        if let Some(orig_id) = entries.links[i].orig_id.as_ref() {
            if actual_ids.get(i).and_then(Option::as_ref) != Some(orig_id) {
                return Err(format!(
                    "既有快捷方式对象身份已变化（步骤 {step_idx}），已保留现场"
                ));
            }
        }
    }
    Ok(())
}

fn verify_entry_prefix_authorized(
    tx: &Transaction,
    entries: &EntrySnapshot,
    actual_reg: &registry::RegistrationSnapshot,
    actual_links: &[Option<Vec<u8>>],
    actual_link_ids: &[Option<transaction::ObjectId>],
) -> Result<usize, String> {
    if !tx.modern() {
        // S7-04 / R6-D: Legacy format-2/3 entries.json may omit `planned`.
        // When actual entries are provably original and not ambiguous, confirm
        // 0 writes without demanding format-4 `planned` or `entry-state.json`.
        let (old, _) = entries.observe(&tx.dest)?;
        if !old || tx.ambiguous_legacy() {
            return Err("历史格式事务系统入口非原态或证据不足，拒绝自动补偿并保留现场".into());
        }
        return Ok(0);
    }
    let plan = EntryActionPlan::from_snapshot(entries);
    let prefix = plan.classify_prefix(entries, actual_reg, actual_links)?;
    if !tx.entries_started() {
        if prefix != 0 {
            return Err("未授权写入阶段入口非原态，已保留现场".into());
        }
        check_untouched_link_orig_ids(&plan, entries, actual_link_ids, 0)?;
        return Ok(0);
    }
    let Some(es) = tx.load_entry_state()? else {
        // Legacy format-4 intent without entry-state.json: cannot prove who wrote
        // any non-original field, so only original state is authorized.
        if prefix != 0 {
            return Err("缺少入口动作执行证据，拒绝自动补偿非原态入口".into());
        }
        return Ok(0);
    };
    if es.step_count != plan.steps.len() {
        return Err("入口动作记录步数与冻结计划不符，已保留现场".into());
    }
    match es.phase {
        transaction::EntryStatePhase::ConflictUnwritten => Err(format!(
            "已记录入口未写冲突，永久保留现场：{}",
            es.conflict_reason.as_deref().unwrap_or("未知外来改动")
        )),
        transaction::EntryStatePhase::ArmedNone => {
            if prefix != 0 {
                return Err(
                    "尚未调用任何入口写入但入口已偏离原态（疑似外来改动），禁止自动补偿".into(),
                );
            }
            check_untouched_link_orig_ids(&plan, entries, actual_link_ids, 0)?;
            Ok(0)
        }
        transaction::EntryStatePhase::Writing => {
            let valid = if let Some(armed) = es.armed_step {
                // S6-02: `armed_step` records intent only. If the next planned
                // value already appears (prefix == armed + 1), this process's
                // API success without bookkeeping is indistinguishable from an
                // external write of the same legal value. Confirmed prior steps
                // remain recoverable (prefix == armed); the unconfirmed step is
                // preserved and never auto-undone.
                armed == es.completed_steps && prefix == armed
            } else {
                prefix == es.completed_steps
            };
            if !valid {
                return Err(
                    "入口步骤处于未确认状态（已武装的步骤结果不明，无法区分本事务写入与外部相同合法值），禁止自动撤销并保留现场".into(),
                );
            }
            check_written_link_ids(&plan, entries, actual_link_ids, &es, prefix, true)?;
            check_untouched_link_orig_ids(&plan, entries, actual_link_ids, prefix)?;
            Ok(prefix)
        }
        transaction::EntryStatePhase::Written => {
            if prefix != es.step_count {
                return Err("入口记录为已全部写入，但实际入口不匹配完整新态".into());
            }
            check_written_link_ids(&plan, entries, actual_link_ids, &es, prefix, true)?;
            Ok(prefix)
        }
        transaction::EntryStatePhase::Compensating => {
            let remaining = es.step_count - es.undo_completed;
            if let Some(armed) = es.undo_armed_step {
                if armed + 1 != remaining {
                    return Err("入口实际状态与已记录的补偿进度冲突，已停止恢复".into());
                }
                if prefix == armed {
                    // Undo succeeded before bookkeeping, or external actor
                    // restored the same old value: terminal equivalent without
                    // writing external objects.
                    check_written_link_ids(&plan, entries, actual_link_ids, &es, prefix, true)?;
                    return Ok(prefix);
                }
                if prefix == remaining {
                    // S7-03 / R6-C: Symmetric with forward Writing{armed}.
                    // Only a LinkWrite whose on-disk ObjectId still equals the
                    // ObjectId recorded by this transaction proves undo_step
                    // never ran. Registry fields/keys and absent LinkRemove
                    // targets have no ObjectId proof and must be preserved.
                    let provable_link = match plan.steps[armed] {
                        EntryAction::LinkWrite(i) => {
                            es.link_ids.get(&i).is_some()
                                && actual_link_ids.get(i).and_then(Option::as_ref)
                                    == es.link_ids.get(&i)
                        }
                        EntryAction::LinkRemove(_)
                        | EntryAction::RegCreateKey
                        | EntryAction::RegSetField(_) => false,
                    };
                    if !provable_link {
                        return Err(
                            "逆向补偿步骤处于未确认状态（无法区分未执行与外部同值写入/删除），禁止自动重试并保留现场".into(),
                        );
                    }
                    check_written_link_ids(&plan, entries, actual_link_ids, &es, prefix, true)?;
                    return Ok(prefix);
                }
                return Err("入口实际状态与已记录的补偿进度冲突，已停止恢复".into());
            }
            if prefix != remaining {
                return Err("入口实际状态与已记录的补偿进度冲突，已停止恢复".into());
            }
            check_written_link_ids(&plan, entries, actual_link_ids, &es, prefix, true)?;
            Ok(prefix)
        }
        transaction::EntryStatePhase::Restored => {
            if prefix != 0 {
                return Err("入口记录为已恢复，但实际入口非原态，已保留现场".into());
            }
            Ok(0)
        }
    }
}

fn execute_entry_plan(
    tx: &mut Transaction,
    entries: &EntrySnapshot,
    backend: &mut dyn EntryBackend,
    guards: &mut transaction::EntryGuards,
) -> Result<(), String> {
    let plan = EntryActionPlan::from_snapshot(entries);
    guards.release_progress();
    for (idx, step) in plan.steps.iter().enumerate() {
        let (reg, _links) = backend.read_state(&tx.dest, entries)?;
        let (links, link_ids) = read_link_ids(entries)?;
        let prefix = match plan.classify_prefix(entries, &reg, &links) {
            Ok(p) => p,
            Err(e) => {
                if idx == 0 {
                    let _ = tx.mark_entry_conflict_unwritten(&e);
                }
                return Err(e);
            }
        };
        if prefix != idx {
            let msg = if idx == 0 {
                "系统入口预检后发生变化，已停止登记".to_owned()
            } else {
                format!("系统入口在步骤 {idx} 前发生变化，已停止登记")
            };
            if idx == 0 {
                let _ = tx.mark_entry_conflict_unwritten(&msg);
            }
            return Err(msg);
        }
        if let Err(e) = check_untouched_link_orig_ids(&plan, entries, &link_ids, idx) {
            if idx == 0 {
                let _ = tx.mark_entry_conflict_unwritten(&e);
            }
            return Err(e);
        }
        if idx > 0 {
            let es = tx
                .load_entry_state()?
                .ok_or("缺少入口动作记录 entry-state.json")?;
            check_written_link_ids(&plan, entries, &link_ids, &es, idx, true)?;
        }
        let expected_link_id = match *step {
            EntryAction::LinkRemove(i) => entries.links[i].orig_id.as_ref(),
            EntryAction::LinkWrite(i) if entries.links[i].bytes.is_some() => {
                entries.links[i].orig_id.as_ref()
            }
            _ => None,
        };
        tx.arm_entry_step(idx, idx)?;
        // S6-03/S7-02: while the freshly published action evidence is pinned,
        // revalidate full rollback capability and undo-slot ownership right
        // before any real entry side effect.
        tx.verify_step_preconditions(
            transaction::EntryStatePhase::Writing,
            Some(idx),
            None,
        )?;
        let returned_id =
            backend.apply_step_with_id(idx, *step, &tx.dest, entries, expected_link_id)?;
        let (reg_after, _links_after) = backend.read_state(&tx.dest, entries)?;
        let (links_after, link_ids_after) = read_link_ids(entries)?;
        if plan.classify_prefix(entries, &reg_after, &links_after)? != idx + 1 {
            return Err(format!("系统入口步骤 {idx} 写入后核验失败"));
        }
        let written_link_id = match *step {
            EntryAction::LinkWrite(i) => {
                let captured = link_ids_after
                    .get(i)
                    .and_then(Clone::clone)
                    .ok_or_else(|| format!("快捷方式写入后未能捕获对象身份：{i}"))?;
                if let Some(created_id) = returned_id {
                    if created_id != captured {
                        return Err(format!(
                            "快捷方式写入返回对象身份与磁盘捕获不一致（步骤 {idx}），拒绝记账并保留现场"
                        ));
                    }
                }
                Some((i, captured))
            }
            _ => None,
        };
        tx.complete_entry_step_with_link(idx, written_link_id)?;
    }
    let (reg_end, links_end) = backend.read_state(&tx.dest, entries)?;
    if plan.classify_prefix(entries, &reg_end, &links_end)? != plan.steps.len()
        || !entries.observe(&tx.dest)?.1
    {
        return Err("系统入口写入不完整".into());
    }
    {
        let (_links_end, link_ids_end) = read_link_ids(entries)?;
        let es_end = tx
            .load_entry_state()?
            .ok_or("缺少入口动作记录 entry-state.json")?;
        check_written_link_ids(
            &plan,
            entries,
            &link_ids_end,
            &es_end,
            plan.steps.len(),
            true,
        )?;
    }
    tx.mark_entry_written(plan.steps.len())?;
    backend.notify_shell();
    Ok(())
}

fn compensate_entry_plan(
    tx: &mut Transaction,
    source: &Origin,
    entries: &EntrySnapshot,
    backend: &mut dyn EntryBackend,
) -> Result<(), String> {
    // R4-B: Confirm complete rollback capability & lock undo dirs BEFORE touching entries.
    tx.verify_recovery()?;
    let rb_plan = tx.build_rollback_plan()?;
    let _dir_pins = tx.pin_rollback_dirs(&rb_plan)?;
    entries.validate_recovery(&tx.dest, source, tx.registration_size(), tx.modern())?;
    let (reg, _links) = backend.read_state(&tx.dest, entries)?;
    let (links, link_ids) = read_link_ids(entries)?;
    let prefix = match verify_entry_prefix_authorized(tx, entries, &reg, &links, &link_ids) {
        Ok(p) => p,
        Err(e) => {
            if let Ok(Some(es)) = tx.load_entry_state() {
                if es.phase == transaction::EntryStatePhase::ArmedNone {
                    let _ = tx.mark_entry_conflict_unwritten(&e);
                }
            }
            return Err(e);
        }
    };
    if prefix == 0 {
        if let Ok(Some(es)) = tx.load_entry_state() {
            if es.phase == transaction::EntryStatePhase::Compensating {
                tx.start_entry_compensation(0)?;
            }
        }
        return Ok(());
    }
    let plan = EntryActionPlan::from_snapshot(entries);
    tx.start_entry_compensation(prefix)?;
    for idx in (0..prefix).rev() {
        let (cur_reg, _cur_links) = backend.read_state(&tx.dest, entries)?;
        let (cur_links, cur_link_ids) = read_link_ids(entries)?;
        if plan.classify_prefix(entries, &cur_reg, &cur_links)? != idx + 1 {
            return Err(format!("入口补偿步骤 {idx} 前现场发生变化，已停止恢复"));
        }
        let expected_link_id = if let EntryAction::LinkWrite(i) = plan.steps[idx] {
            let es = tx
                .load_entry_state()?
                .ok_or("缺少入口动作记录 entry-state.json")?;
            let expected = es
                .link_ids
                .get(&i)
                .cloned()
                .ok_or("缺少本事务创建快捷方式的对象身份记录，拒绝删除")?;
            if cur_link_ids.get(i).and_then(Option::as_ref) != Some(&expected) {
                return Err(format!(
                    "快捷方式对象身份已变化（同字节不同对象，步骤 {idx}），拒绝自动撤销"
                ));
            }
            Some(expected)
        } else {
            None
        };
        tx.arm_undo_step(idx)?;
        tx.verify_step_preconditions(
            transaction::EntryStatePhase::Compensating,
            None,
            Some(idx),
        )?;
        backend.undo_step_with_id(
            idx,
            plan.steps[idx],
            &tx.dest,
            entries,
            expected_link_id.as_ref(),
        )?;
        let (after_reg, after_links) = backend.read_state(&tx.dest, entries)?;
        if plan.classify_prefix(entries, &after_reg, &after_links)? != idx {
            return Err(format!("入口补偿步骤 {idx} 后核验失败"));
        }
        tx.complete_undo_step(idx)?;
    }
    if !entries.observe(&tx.dest)?.0 {
        return Err("入口补偿后未恢复原值，已保留事务".into());
    }
    backend.notify_shell();
    Ok(())
}

fn install_files_with(
    opts: &InstallOptions,
    origin: &Origin,
    payload: &Payload,
    skip_acl: bool,
    entries: Option<&EntrySnapshot>,
    apply_entries: impl FnOnce() -> Result<(), String>,
    restore_entries: impl FnOnce() -> Result<(), String>,
) -> Result<InstallState, String> {
    let upgrade = preflight_install_dir(&opts.install_dir)?;
    let before = transaction::snapshot(&opts.install_dir, upgrade)?;
    install_files_frozen(
        opts,
        origin,
        payload,
        skip_acl,
        entries,
        before,
        apply_entries,
        restore_entries,
    )
}

#[cfg(test)]
fn install_files_with_backend(
    opts: &InstallOptions,
    origin: &Origin,
    payload: &Payload,
    skip_acl: bool,
    entries: &EntrySnapshot,
    before: transaction::InstallSnapshot,
    backend: &mut dyn EntryBackend,
) -> Result<InstallState, String> {
    install_files_with_backend_inherited(opts, origin, payload, skip_acl, entries, before, backend, None)
}

#[allow(clippy::too_many_arguments)]
fn install_files_with_backend_inherited(
    opts: &InstallOptions,
    origin: &Origin,
    payload: &Payload,
    skip_acl: bool,
    entries: &EntrySnapshot,
    before: transaction::InstallSnapshot,
    backend: &mut dyn EntryBackend,
    inherited_identity: Option<(&str, &str)>,
) -> Result<InstallState, String> {
    install_files_frozen_inner(
        opts,
        origin,
        payload,
        skip_acl,
        Some(entries),
        before,
        Some(backend),
        inherited_identity,
        || Ok(()),
        || Ok(()),
    )
}

fn install_files_frozen(
    opts: &InstallOptions,
    origin: &Origin,
    payload: &Payload,
    skip_acl: bool,
    entries: Option<&EntrySnapshot>,
    before: transaction::InstallSnapshot,
    apply_entries: impl FnOnce() -> Result<(), String>,
    restore_entries: impl FnOnce() -> Result<(), String>,
) -> Result<InstallState, String> {
    install_files_frozen_inner(
        opts,
        origin,
        payload,
        skip_acl,
        entries,
        before,
        None,
        None,
        apply_entries,
        restore_entries,
    )
}

#[allow(clippy::too_many_arguments)]
fn install_files_frozen_inner(
    opts: &InstallOptions,
    origin: &Origin,
    payload: &Payload,
    skip_acl: bool,
    entries: Option<&EntrySnapshot>,
    before: transaction::InstallSnapshot,
    mut backend: Option<&mut dyn EntryBackend>,
    inherited_identity: Option<(&str, &str)>,
    apply_entries: impl FnOnce() -> Result<(), String>,
    restore_entries: impl FnOnce() -> Result<(), String>,
) -> Result<InstallState, String> {
    let dir = &opts.install_dir;
    if let Some(entries) = entries {
        entries.validate_recovery(dir, origin, estimate(payload), true)?;
        if !entries.observe(dir)?.0 {
            return Err("系统入口已改变，请重新确认".into());
        }
    } else if !cfg!(test) || !skip_acl {
        return Err("安装必须冻结完整的系统入口".into());
    }
    prepare_install_dir(dir)?;
    if !skip_acl {
        validate_payload(payload)?;
        verify_upgrade_payload(dir)?;
    }
    let previous = identity::load_state(&dir.join("install-state.json")).ok();
    let old_core = previous.as_ref().and_then(|s| s.verified_legacy_core(dir));
    let root_existed = before.root_existed();
    if !root_existed {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("无法创建安装目录父路径：{e}"))?;
        }
        std::fs::create_dir(dir).map_err(|e| format!("无法独占创建安装目录：{e}"))?;
    }

    let mut state = InstallState::new(dir, &origin.sid, &new_install_id());
    if let Some(previous) = &previous {
        state.install_id.clone_from(&previous.install_id);
        state.origin_sid.clone_from(&previous.origin_sid);
    } else if let Some((install_id, origin_sid)) = inherited_identity {
        state.install_id = install_id.to_owned();
        state.origin_sid = origin_sid.to_owned();
    }
    state.desktop_shortcut = opts.desktop_shortcut;
    state.start_menu_shortcut = opts.start_menu_shortcut;
    let mut tx = Transaction::begin_frozen(
        dir,
        skip_acl,
        previous.clone(),
        state.clone(),
        &origin.sid,
        root_existed,
        before,
    )?;
    let snapshot_observer = SnapshotObserver {
        source: origin,
        expected: entries,
    };
    #[cfg(test)]
    let observer: &dyn EntryObserver = if entries.is_none() && skip_acl {
        &transaction::EmptyTestObserver
    } else {
        &snapshot_observer
    };
    #[cfg(not(test))]
    let observer: &dyn EntryObserver = &snapshot_observer;
    let mut legacy_entries_started = false;
    let result = (|| {
        if previous.is_none() {
            tx.prepare_new_root()?;
        }
        if let Some(entries) = entries {
            tx.save_entries(entries)?;
        }
        for (rel, bytes) in payload.files() {
            tx.stage_file(rel, bytes)?;
        }
        tx.stage_file(
            "install-state.json",
            &serde_json::to_vec_pretty(&state).map_err(|e| e.to_string())?,
        )?;
        prepare_user_data(&mut tx, &origin.sid, skip_acl)?;
        tx.commit()?;
        let verify_original = || -> Result<(), String> {
            if let Some(entries) = entries {
                if !entries.observe(dir)?.0 {
                    return Err("系统入口预检后发生变化，已停止登记".into());
                }
            }
            Ok(())
        };
        verify_original()?;
        let step_count = entries
            .map(|e| EntryActionPlan::from_snapshot(e).steps.len())
            .unwrap_or(0);
        let mut guards = tx.start_entries(step_count)?;
        if let Some(entries) = entries {
            let disk = tx
                .recovery_entries::<EntrySnapshot>()?
                .ok_or("入口快照丢失")?;
            disk.validate_recovery(dir, origin, estimate(payload), true)?;
            if serde_json::to_vec(&disk).map_err(|e| e.to_string())?
                != serde_json::to_vec(entries).map_err(|e| e.to_string())?
            {
                return Err("入口快照与原始预检不符".into());
            }
        }
        if let Err(e) = verify_original() {
            guards.release_progress();
            if entries.is_some() {
                let _ = tx.mark_entry_conflict_unwritten(&e);
            }
            return Err(e);
        }
        if let (Some(entries), Some(b)) = (entries, backend.as_deref_mut()) {
            execute_entry_plan(&mut tx, entries, b, &mut guards)?;
            drop(guards);
        } else {
            legacy_entries_started = true;
            let apply_res = apply_entries();
            drop(guards);
            apply_res?;
            if let Some(entries) = entries {
                if !entries.observe(dir)?.1 {
                    return Err("系统入口写入不完整".into());
                }
            }
            let _ = tx.mark_entry_written(step_count);
        }
        #[cfg(test)]
        transaction::test_phase("entries-applied");
        if let Some(entries) = entries {
            if !entries.observe(dir)?.1 {
                return Err("系统入口写入不完整".into());
            }
        }
        tx.complete_entries(observer)?;
        tx.finish(observer)
    })();
    if let Err(e) = result {
        if tx.committed() || tx.commit_uncertain() {
            return Err(format!("最终提交状态需重新核验，已保留事务材料：{e}"));
        }
        if tx.entries_completed() && backend.is_none() && entries.is_some() {
            return Err(format!(
                "入口步骤已完成但提交前发现偏离，已保留事务材料：{e}"
            ));
        }
        tx.verify_recovery()
            .map_err(|conflict| format!("{e}；状态不一致，已保留事务：{conflict}"))?;
        // R4-B: Preflight complete rollback capability BEFORE any compensation or file move.
        let rb_plan = tx
            .build_rollback_plan()
            .map_err(|rb| format!("{e}；回滚预检未通过，已保留现场：{rb}"))?;
        let dir_pins = tx
            .pin_rollback_dirs(&rb_plan)
            .map_err(|rb| format!("{e}；回滚保护未就绪，已保留现场：{rb}"))?;
        if let (Some(entries), Some(b)) = (entries, backend.as_deref_mut()) {
            drop(dir_pins);
            if tx.entries_started() {
                compensate_entry_plan(&mut tx, origin, entries, b)
                    .map_err(|restore| format!("{e}；系统登记恢复失败：{restore}。已保留事务材料。"))?;
                tx.mark_entries_restored(observer)?;
            }
        } else {
            let original = match entries {
                Some(snapshot) => snapshot.observe(dir)?.0,
                None => false,
            };
            if !legacy_entries_started && entries.is_some() && !original {
                if tx.entries_started() {
                    let _ = tx.mark_entry_conflict_unwritten(&e);
                }
                return Err(format!("{e}；系统入口非原态，已保留事务"));
            }
            if legacy_entries_started && !original {
                if let Err(restore) = restore_entries() {
                    return Err(format!(
                        "{e}；系统登记恢复失败：{restore}。已保留事务材料。"
                    ));
                }
                if let Some(snapshot) = entries {
                    if !snapshot.observe(dir)?.0 {
                        return Err("入口补偿后未恢复原值，已保留事务".into());
                    }
                }
            }
            if tx.entries_started() {
                tx.mark_entries_restored(observer)?;
            }
            drop(dir_pins);
        }
        tx.rollback(observer)
            .map_err(|rollback| format!("{e}；回滚失败：{rollback}"))?;
        observer
            .verify(&tx, transaction::EntryExpectation::Terminal)
            .map_err(|verify| {
                let note = final_entry_status_note(&tx.dest);
                format!("{e}；已回滚，但系统入口最终复核不一致（{note}）：{verify}")
            })?;
        return Err(e);
    }
    if let Some(entries) = entries {
        if !entries.observe(dir)?.1 {
            return Err("新版已提交，入口终态改变，已保留事务".into());
        }
    }
    // A v1 core is removed only after the v2 payload and marker are committed.
    if let Some(path) = old_core {
        if previous
            .as_ref()
            .and_then(|s| s.verified_legacy_core(dir))
            .as_ref()
            == Some(&path)
        {
            if let Err(error) = std::fs::remove_file(&path) {
                return Err(format!("新版已提交，旧核心清理未完成，已保留事务：{error}"));
            } else {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::remove_dir(parent);
                }
                let _ = std::fs::remove_dir(dir.join("runtime"));
            }
        }
    }
    tx.cleanup(observer)
        .map_err(|e| format!("新版已提交，事务清理受阻（请勿回滚或重复安装）：{e}"))?;
    #[cfg(test)]
    transaction::test_phase("final-entry-check");
    // S6-01 final success boundary: before returning full success, re-observe
    // managed registration, shortcuts and required formal targets using the
    // still-trusted in-memory frozen entry snapshot.
    observer
        .verify(&tx, transaction::EntryExpectation::Updated)
        .and_then(|_| verify_committed_formal_targets(dir, Some(&state), payload))
        .map_err(|error| committed_final_error_for(dir, error))?;
    Ok(state)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkSnapshot {
    path: PathBuf,
    target: PathBuf,
    bytes: Option<Vec<u8>>,
    create: bool,
    #[serde(default)]
    after: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    orig_id: Option<transaction::ObjectId>,
}

impl LinkSnapshot {
    fn read_with_id(&self) -> Result<Option<(Vec<u8>, transaction::ObjectId)>, String> {
        use std::io::Read;
        use std::os::windows::fs::OpenOptionsExt;
        validate::reject_reparse_in_chain(&self.path).map_err(|e| e.message())?;
        let mut file = match std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .custom_flags(0x00200000)
            .open(&self.path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("无法核验快捷方式：{e}")),
        };
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("快捷方式路径类型冲突，已保留现场".into());
        }
        let id = transaction::object_id(&file)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        #[cfg(not(test))]
        if !shortcuts::matches_target_bytes(&bytes, &self.target)? {
            return Err("快捷方式指向其他程序，已停止恢复".into());
        }
        Ok(Some((bytes, id)))
    }

    fn read(&self) -> Result<Option<Vec<u8>>, String> {
        Ok(self.read_with_id()?.map(|(bytes, _)| bytes))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntrySnapshot {
    #[serde(default)]
    sid: Option<String>,
    #[serde(default)]
    planned: Option<registry::RegistrationSnapshot>,
    links: Vec<LinkSnapshot>,
    registration: registry::RegistrationSnapshot,
}

impl EntrySnapshot {
    fn capture(opts: &InstallOptions, source: &Origin) -> Result<Self, String> {
        let registration = registry::RegistrationSnapshot::capture(&opts.install_dir)?;
        let mut links = Vec::new();
        let user_desktop = knownfolder::origin_desktop(source);
        let user_programs = knownfolder::origin_programs(source);
        let create = shortcut_creations(opts, user_desktop.clone(), user_programs.clone())?;
        for (path, target) in
            all_shortcut_paths(&opts.install_dir, user_desktop.ok(), user_programs.ok())
        {
            let wanted = create.iter().any(|(p, _)| {
                identity::normalize_for_compare(p) == identity::normalize_for_compare(&path)
            });
            validate::reject_reparse_in_chain(&path).map_err(|e| e.message())?;
            if wanted || path.exists() {
                use std::os::windows::ffi::OsStrExt;
                let temporary =
                    path.with_file_name(".tidelink-00000000-0000-0000-0000-000000000000.lnk");
                if [path.as_path(), temporary.as_path(), target.as_path()]
                    .iter()
                    .any(|p| p.as_os_str().encode_wide().count() >= 260)
                {
                    return Err(format!(
                        "快捷方式路径超出 Windows Shell 支持预算：{}",
                        path.display()
                    ));
                }
            }
            let (bytes, orig_id) = if path.exists() {
                if !shortcuts::matches_target(&path, &target)? {
                    if wanted {
                        return Err(format!("快捷方式名称已被占用：{}", path.display()));
                    }
                    continue;
                }
                let probe = LinkSnapshot {
                    path: path.clone(),
                    target: target.clone(),
                    bytes: None,
                    create: wanted,
                    after: None,
                    orig_id: None,
                };
                match probe.read_with_id()? {
                    Some((b, id)) => (Some(b), Some(id)),
                    None if wanted => (None, None),
                    None => continue,
                }
            } else if wanted {
                (None, None)
            } else {
                continue;
            };
            links.push(LinkSnapshot {
                path,
                target,
                bytes,
                create: wanted,
                after: None,
                orig_id,
            });
        }
        Ok(Self {
            links,
            sid: None,
            planned: None,
            registration,
        })
    }

    fn freeze(&mut self, dir: &Path, payload: &Payload, sid: &str) -> Result<(), String> {
        self.sid = Some(sid.to_owned());
        self.planned = Some(self.registration.planned(dir, estimate(payload)));
        for link in &mut self.links {
            if link.create {
                link.after = Some(shortcuts::planned_bytes(&link.target, dir, "")?);
            }
        }
        Ok(())
    }

    fn apply_links(&self, dir: &Path) -> Result<(), String> {
        for link in self
            .links
            .iter()
            .filter(|l| l.create)
            .chain(self.links.iter().filter(|l| !l.create))
        {
            if link.read()? != link.bytes {
                return Err("快捷方式预检后改变，已停止登记".into());
            }
            if link.bytes == link.after {
                continue;
            }
            if let Some(bytes) = &link.after {
                std::fs::create_dir_all(link.path.parent().ok_or("快捷方式目录缺失")?)
                    .map_err(|e| e.to_string())?;
                shortcuts::restore_bytes(&link.path, &link.target, bytes)?;
            } else {
                shortcuts::remove_if_target(&link.path, &link.target)?;
            }
            if link.read()? != link.after {
                return Err("快捷方式写入后核验失败".into());
            }
        }
        self.observe(dir)?;
        shortcuts::notify_shell();
        Ok(())
    }

    // Compare ALL fields and links before the first compensation. A read
    // failure is not evidence of a partially applied registration.
    fn observe(&self, dir: &Path) -> Result<(bool, bool), String> {
        #[cfg(test)]
        let current = tests::mock_registration(dir)?;
        #[cfg(not(test))]
        let current = registry::RegistrationSnapshot::current(dir)?;
        let mut original = current == self.registration;
        let mut updated = self.planned.as_ref() == Some(&current);
        if let Some(next) = &self.planned {
            self.registration.check_transition(next, &current)?;
        }
        for link in &self.links {
            let now = link.read()?;
            let old = now == link.bytes;
            let new = now == link.after;
            if !old && !new {
                return Err("快捷方式出现未知改写，已保留现场".into());
            }
            original &= old;
            updated &= new;
        }
        Ok((original, updated))
    }

    fn restore(&self, dir: &Path) -> Result<(), String> {
        if self.observe(dir)?.0 {
            return Ok(());
        }
        if self.planned.is_none() {
            return Err("旧事务缺少预期入口字节，请保留现场并用匹配工具核查".into());
        }
        self.registration.restore(dir)?;
        for link in self.links.iter().rev() {
            let actual = link.read()?;
            if actual == link.bytes {
                continue;
            }
            if actual != link.after {
                return Err("快捷方式在恢复期间发生变化".into());
            }
            if let Some(bytes) = &link.bytes {
                shortcuts::restore_bytes(&link.path, &link.target, bytes)?;
            } else {
                shortcuts::remove_if_target(&link.path, &link.target)?;
            }
        }
        if !self.observe(dir)?.0 {
            return Err("系统入口恢复后原始值核验失败".into());
        }
        Ok(())
    }

    fn validate_recovery(
        &self,
        dir: &Path,
        source: &Origin,
        size: u32,
        modern: bool,
    ) -> Result<(), String> {
        #[cfg(not(test))]
        let allowed = all_shortcut_paths(
            dir,
            knownfolder::origin_desktop(source).ok(),
            knownfolder::origin_programs(source).ok(),
        );
        #[cfg(test)]
        let allowed = tests::mock_paths(dir);
        if modern {
            if self.sid.as_deref() != Some(&source.sid) {
                return Err("系统入口属于其他用户，已停止操作".into());
            }
            self.registration.validate_plan(
                dir,
                self.planned.as_ref().ok_or("系统入口缺少预期登记")?,
                size,
            )?;
        }
        let mut seen = std::collections::HashSet::new();
        for link in &self.links {
            let key = identity::normalize_for_compare(&link.path);
            if !seen.insert(key.clone())
                || !allowed.iter().any(|(path, target)| {
                    identity::normalize_for_compare(path) == key
                        && identity::normalize_for_compare(target)
                            == identity::normalize_for_compare(&link.target)
                })
                || (modern && link.create != link.after.is_some())
                || (link.bytes.is_none() && link.orig_id.is_some())
                || [&link.bytes, &link.after].iter().any(|b| {
                    b.as_ref()
                        .is_some_and(|bytes| bytes.is_empty() || bytes.len() > 1024 * 1024)
                })
            {
                return Err("事务快捷方式恢复清单无效或不属于当前用户".into());
            }
            validate::reject_reparse_in_chain(&link.path).map_err(|e| e.message())?;
        }
        self.registration.validate_recovery()
    }
}

fn shortcut_creations(
    opts: &InstallOptions,
    user_desktop: Result<PathBuf, String>,
    user_programs: Result<PathBuf, String>,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut links = Vec::new();
    if opts.desktop_shortcut {
        let desk = knownfolder::public_desktop()
            .or(user_desktop)
            .map_err(|e| format!("无法定位桌面文件夹：{e}"))?;
        links.push((
            shortcuts::desktop_link_path(&desk),
            opts.install_dir.join(GUI_EXE_NAME),
        ));
    }
    if opts.start_menu_shortcut {
        let prog = knownfolder::common_programs()
            .or(user_programs)
            .map_err(|e| format!("无法定位开始菜单文件夹：{e}"))?;
        links.push((
            shortcuts::programs_gui_link(&prog),
            opts.install_dir.join(GUI_EXE_NAME),
        ));
        links.push((
            shortcuts::programs_uninstall_link(&prog),
            opts.install_dir.join(UNINSTALL_EXE_NAME),
        ));
    }
    Ok(links)
}

fn all_shortcut_paths(
    dir: &Path,
    user_desktop: Option<PathBuf>,
    user_programs: Option<PathBuf>,
) -> Vec<(PathBuf, PathBuf)> {
    let gui = dir.join(GUI_EXE_NAME);
    let uninstall = dir.join(UNINSTALL_EXE_NAME);
    let mut links = Vec::new();
    for desktop in [knownfolder::public_desktop().ok(), user_desktop]
        .into_iter()
        .flatten()
    {
        for name in [shortcuts::shortcut_name(), "校园网认证客户端.lnk".into()] {
            links.push((desktop.join(name), gui.clone()));
        }
    }
    for programs in [knownfolder::common_programs().ok(), user_programs]
        .into_iter()
        .flatten()
    {
        for folder in [programs.clone(), shortcuts::start_menu_dir(&programs)] {
            for name in [shortcuts::shortcut_name(), "校园网认证客户端.lnk".into()] {
                links.push((folder.join(name), gui.clone()));
            }
            for name in [
                shortcuts::uninstall_shortcut_name(),
                "卸载 校园网认证客户端.lnk".into(),
            ] {
                links.push((folder.join(name), uninstall.clone()));
            }
        }
    }
    links.sort_by_key(|(path, _)| identity::normalize_for_compare(path));
    links.dedup_by(|a, b| {
        identity::normalize_for_compare(&a.0) == identity::normalize_for_compare(&b.0)
    });
    links
}

pub fn create_shortcuts(opts: &InstallOptions) -> Result<(), String> {
    for (path, target) in shortcut_creations(
        opts,
        knownfolder::user_desktop(),
        knownfolder::user_programs(),
    )? {
        shortcuts::create_shortcut(&path, &target, &opts.install_dir, "")?;
        if !shortcuts::matches_target(&path, &target)? {
            return Err("快捷方式创建后核验失败".into());
        }
    }
    shortcuts::notify_shell();
    Ok(())
}

fn estimate(payload: &Payload) -> u32 {
    (((payload.gui.len() + payload.uninstall.len()) / 1024) as u32).max(1)
}

fn reserve_for_install(
    dir: &Path,
    instance: &str,
    timeout: std::time::Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<crate::platform::Guard, String> {
    let pending = Transaction::load_pending(dir, false)?;
    let before = if pending.is_none() {
        Some(transaction::snapshot(dir, preflight_install_dir(dir)?)?)
    } else {
        None
    };
    let deadline = std::time::Instant::now() + timeout;
    let client = process::reserve_client(instance, deadline, cancelled)?;
    // The mutex can be released just before the GUI image is unmapped. Also
    // check the installed files, without signaling our own reservation.
    if pending.is_some() && !dir.join("install-state.json").exists() {
        let gui = dir.join(GUI_EXE_NAME);
        if !process::wait_pids_exit(
            &process::pids_with_image(&gui),
            deadline.saturating_duration_since(std::time::Instant::now()),
        ) {
            return Err("客户端仍在运行，请稍后重试恢复。".into());
        }
    } else {
        process::wait_owned(dir, deadline, false)?;
    }
    if let Some(before) = before {
        if transaction::snapshot(dir, preflight_install_dir(dir)?)? != before {
            return Err("客户端退出期间安装前态已改变，请重新确认".into());
        }
    }
    Ok(client)
}

fn recover_uncommitted_with(
    tx: &mut Transaction,
    observer: &dyn transaction::EntryObserver,
    restore_entries: impl FnOnce(&mut Transaction) -> Result<(), String>,
) -> Result<(), String> {
    tx.verify_recovery()?;
    // R4-B: Validate full rollback capability and pin undo dirs BEFORE entry compensation.
    let rb_plan = tx.build_rollback_plan()?;
    let dir_pins = tx.pin_rollback_dirs(&rb_plan)?;
    if tx.entries_started() {
        drop(dir_pins);
        restore_entries(tx)?;
        tx.mark_entries_restored(observer)?;
    } else {
        drop(dir_pins);
    }
    tx.rollback(observer)?;
    observer
        .verify(tx, transaction::EntryExpectation::Terminal)
        .map_err(|e| {
            let note = final_entry_status_note(&tx.dest);
            format!("已回滚，但最终系统入口复核不一致（{note}）：{e}")
        })?;
    Ok(())
}

#[cfg(test)]
fn recover_uncommitted(
    tx: &mut Transaction,
    restore_entries: impl FnOnce(&Transaction) -> Result<(), String>,
) -> Result<(), String> {
    // Only for legacy test helpers that use raw Vec<Option<Vec<u8>>> snapshots.
    let obs = transaction::EmptyTestObserver;
    recover_uncommitted_with(tx, &obs, |tx| restore_entries(tx))
}

// Run this read-only check even when a stale progress record claims
// registration never began. No files may be reversed on that claim alone.
fn verify_disk_entries(tx: &Transaction, source: &Origin) -> Result<(), String> {
    verify_disk_entries_with(tx, source, None)
}

fn verify_disk_entries_with(
    tx: &Transaction,
    source: &Origin,
    expected: Option<&EntrySnapshot>,
) -> Result<(), String> {
    let entries = if let Some(e) = expected {
        if let Some(disk) = tx.recovery_entries::<EntrySnapshot>()? {
            if serde_json::to_vec(&disk).map_err(|e| e.to_string())?
                != serde_json::to_vec(e).map_err(|e| e.to_string())?
            {
                return Err("入口快照与磁盘凭据不符，已保留现场".into());
            }
        }
        e.clone()
    } else {
        let Some(e) = tx.recovery_entries::<EntrySnapshot>()? else {
            if tx.needs_snapshot() {
                return Err("缺少可验证的系统入口凭据，已保留现场".into());
            }
            return Ok(());
        };
        e
    };
    tx.check_entry_owner(&source.sid)?;
    entries.validate_recovery(&tx.dest, source, tx.registration_size(), tx.modern())?;
    let (old, new) = entries.observe(&tx.dest)?;
    let valid = if tx.committed() {
        if tx.modern() {
            if new {
                if let Some(es) = tx.load_entry_state()? {
                    let plan = EntryActionPlan::from_snapshot(&entries);
                    let (_links, link_ids) = read_link_ids(&entries)?;
                    check_written_link_ids(
                        &plan,
                        &entries,
                        &link_ids,
                        &es,
                        plan.steps.len(),
                        false,
                    )?;
                }
                true
            } else {
                false
            }
        } else {
            // Old journals never froze the new link bytes. Only unchanged
            // links or a proven removal can be accepted on this path.
            let reg = read_current_registration(&tx.dest)?;
            entries
                .registration
                .validate_plan(&tx.dest, &reg, tx.registration_size())?;
            entries.links.iter().all(|l| {
                if l.create {
                    l.bytes.is_some() && l.read().is_ok_and(|b| b == l.bytes)
                } else {
                    l.read().is_ok_and(|b| b.is_none())
                }
            })
        }
    } else if !tx.entries_started() || !tx.modern() {
        old && !tx.ambiguous_legacy()
    } else {
        // R4-C / S7-03: For format-4 active intent, verify strict prefix,
        // entry-state.json evidence and recorded shortcut ObjectIds.
        let reg = read_current_registration(&tx.dest)?;
        let (links, link_ids) = read_link_ids(&entries)?;
        verify_entry_prefix_authorized(tx, &entries, &reg, &links, &link_ids)?;
        true
    };
    if !valid {
        return Err("入口与事务阶段不一致或旧证据不足，请保留材料并使用匹配的维护工具核查".into());
    }
    Ok(())
}

fn verify_final_registration(dir: &Path) -> Result<(), String> {
    #[cfg(test)]
    {
        let snapshot = tests::mock_registration(dir)?;
        registry::verify_registration_snapshot(&snapshot, dir)
    }
    #[cfg(not(test))]
    {
        registry::verify_registration(dir)
    }
}

fn final_entry_status_note(dir: &Path) -> &'static str {
    if Transaction::has_pending(dir).unwrap_or(true) {
        "已保留现场"
    } else {
        "事务记录已清理，请核查系统入口状态"
    }
}

fn committed_final_error_for(dir: &Path, error: String) -> String {
    if Transaction::has_pending(dir).unwrap_or(true) {
        format!(
            "新版已提交，但系统入口或正式目标最终复核不一致（请勿回滚或重复安装，请保留材料并核查）：{error}"
        )
    } else {
        format!(
            "新版已提交，但系统入口或正式目标最终复核不一致（事务记录已清理，请勿回滚或重复安装，请核查系统入口状态）：{error}"
        )
    }
}

fn verify_committed_formal_targets(
    dir: &Path,
    expected_state: Option<&InstallState>,
    payload: &Payload,
) -> Result<(), String> {
    let marker = dir.join("install-state.json");
    validate::reject_reparse_in_chain(&marker).map_err(|e| e.message())?;
    let disk = identity::load_state(&marker)?;
    if disk.state_version != identity::STATE_VERSION
        || disk.version != super::APP_VERSION
        || !identity::state_matches_dir(&disk, dir)
    {
        return Err("已提交安装身份不匹配".into());
    }
    if let Some(expected) = expected_state {
        if disk != *expected {
            return Err("install-state.json 与本次提交身份不一致".into());
        }
    }
    for (rel, expected) in payload.files() {
        let path = dir.join(rel);
        validate::reject_reparse_in_chain(&path).map_err(|e| e.message())?;
        let actual = std::fs::read(&path).map_err(|e| format!("无法读取正式文件 {rel}：{e}"))?;
        if actual != expected {
            return Err(format!("正式文件内容不一致：{rel}"));
        }
    }
    Ok(())
}

/// Final observation boundary after terminal cleanup: verify managed
/// registration, frozen entry witness (when available) and formal targets.
fn final_committed_disk_check(
    tx: &Transaction,
    source: &Origin,
    dir: &Path,
    payload: &Payload,
    expected_state: Option<&InstallState>,
) -> Result<(), String> {
    verify_disk_entries(tx, source)?;
    verify_final_registration(dir)?;
    verify_committed_formal_targets(dir, expected_state, payload)
}

fn cleanup_rolled_back(tx: &mut Transaction, source: &Origin) -> Result<(), String> {
    let observer = SnapshotObserver {
        source,
        expected: None,
    };
    tx.cleanup(&observer)
        .map_err(|e| format!("上一次安装事务已回滚，清理受阻（请保留材料）：{e}"))?;
    #[cfg(test)]
    transaction::test_phase("rolledback-final-entry-check");
    observer
        .verify(tx, transaction::EntryExpectation::Terminal)
        .map_err(|e| {
            let note = final_entry_status_note(&tx.dest);
            format!("已回滚，但最终系统入口复核不一致（{note}）：{e}")
        })?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOutcomeKind {
    /// Full verified success (`Ok` only after final entry/target re-observation).
    Success,
    /// Not committed: normal failure, rolled-back cleanup, or preserved failure scene.
    NotCommitted,
    /// Committed but terminal cleanup is blocked and materials are kept.
    CommittedCleanupBlocked,
    /// Committed and cleaned up (or records consumed), but the final entry/target
    /// observation is inconsistent or unreadable; no pending material is fabricated.
    CommittedFinalEntryUnconfirmed,
    /// Rolled back (never committed), but final entry re-observation failed.
    RolledBackFinalEntryUnconfirmed,
    /// Commit decision cannot be confirmed; materials are preserved for inspection.
    CommitUncertain,
}

/// Classify the externally visible result. Only `Ok` is a full verified
/// success; every Err with an unconfirmed/committed-attention message must skip
/// driver, migration and launch follow-ups.
pub fn classify_install_result(result: &Result<Option<String>, String>) -> InstallOutcomeKind {
    match result {
        Ok(_) => InstallOutcomeKind::Success,
        Err(message) => classify_install_message(message),
    }
}

pub fn classify_install_message(message: &str) -> InstallOutcomeKind {
    if message.starts_with("新版已提交，但系统入口")
        || message.starts_with("新版已提交，但最终系统入口")
    {
        InstallOutcomeKind::CommittedFinalEntryUnconfirmed
    } else if message.starts_with("已回滚，但最终系统入口复核不一致")
        || message.starts_with("已回滚，但系统入口最终复核不一致")
        || message.contains("；已回滚，但最终系统入口复核不一致")
        || message.contains("；已回滚，但系统入口最终复核不一致")
    {
        InstallOutcomeKind::RolledBackFinalEntryUnconfirmed
    } else if message.starts_with("最终提交状态需重新核验") {
        InstallOutcomeKind::CommitUncertain
    } else if message.starts_with("新版已提交") || message.starts_with("上一次安装已提交") {
        InstallOutcomeKind::CommittedCleanupBlocked
    } else {
        InstallOutcomeKind::NotCommitted
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FollowUpCounts {
    pub driver: u32,
    pub migration: u32,
    pub launch: u32,
}

/// Shared GUI-worker follow-up gate. Only a fully verified `Ok` install result
/// may invoke driver detection, deliver a migration notice or enable launch.
pub fn run_gui_worker_followups<D, L>(
    opts: &InstallOptions,
    result: Result<Option<String>, String>,
    mut driver: D,
    mut launch: L,
) -> (Result<InstallResult, String>, FollowUpCounts)
where
    D: FnMut(Option<String>) -> InstallResult,
    L: FnMut(&InstallResult),
{
    let mut counts = FollowUpCounts::default();
    let notice = match result {
        Ok(notice) => notice,
        Err(error) => return (Err(error), counts),
    };
    if notice.is_some() {
        counts.migration += 1;
    }
    let outcome = driver(notice);
    counts.driver += 1;
    if outcome.ok && outcome.launch && !outcome.need_reboot && opts.launch_after {
        launch(&outcome);
        counts.launch += 1;
    }
    (Ok(outcome), counts)
}

/// CLI follow-up gate for the optional background client launch.
pub fn run_cli_launch(
    result: &Result<Option<String>, String>,
    launch_requested: bool,
    spawn: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if let Err(error) = result {
        return Err(error.clone());
    }
    if launch_requested {
        spawn()?;
    }
    Ok(())
}

/// Shared driver-only preflight used by the elevated GUI worker.
pub fn verify_driver_only_preflight(install_dir: &Path) -> Result<(), String> {
    transaction::Transaction::reject_pending(install_dir)?;
    let state = identity::load_state(&install_dir.join("install-state.json"))?;
    if !identity::state_matches_dir(&state, install_dir)
        || state.version != super::APP_VERSION
        || state.state_version != identity::STATE_VERSION
    {
        return Err("安装位置已改变，请重新运行安装器。".into());
    }
    verify_final_registration(install_dir)
}

fn cleanup_committed(
    tx: &mut Transaction,
    opts: &InstallOptions,
    source: &Origin,
    payload: &Payload,
) -> Result<(), String> {
    if tx.committed_record_consumed() {
        // The last journal was removed only after full verification. An empty
        // committed cleanup directory cannot fabricate a full entry snapshot.
        let marker = opts.install_dir.join("install-state.json");
        validate::reject_reparse_in_chain(&marker).map_err(|e| e.message())?;
        let expected_state = identity::load_state(&marker)?;
        if expected_state.state_version != identity::STATE_VERSION
            || expected_state.version != super::APP_VERSION
            || !identity::state_matches_dir(&expected_state, &opts.install_dir)
        {
            return Err("已提交安装身份不匹配，保留清理记录".into());
        }
        verify_final_registration(&opts.install_dir)?;
        verify_committed_formal_targets(
            &opts.install_dir,
            Some(&expected_state),
            payload,
        )?;
        tx.cleanup(&EmptyResidueObserver)
            .map_err(|e| format!("新版已提交，空清理残留移除待重试：{e}"))?;
        // Final observation boundary even when the last credential was
        // already consumed: never fabricate pending material.
        final_committed_disk_check(
            tx,
            source,
            &opts.install_dir,
            payload,
            Some(&expected_state),
        )
        .map_err(|error| committed_final_error_for(&opts.install_dir, error))?;
        return Ok(());
    }
    let observer = SnapshotObserver {
        source,
        expected: None,
    };
    verify_disk_entries(tx, source)?;
    verify_final_registration(&opts.install_dir)?;
    let marker = opts.install_dir.join("install-state.json");
    let expected_state = identity::load_state(&marker)?;
    let _link_pins = observer.pin_links(tx)?;
    // Re-check all fields before touching a verified v1 legacy core.
    verify_final_registration(&opts.install_dir)?;
    if let Some(core) = tx
        .previous_state()
        .and_then(|old| old.verified_legacy_core(&opts.install_dir))
    {
        verify_disk_entries(tx, source)?;
        std::fs::remove_file(&core).map_err(|e| format!("新版已提交，旧核心清理待重试：{e}"))?;
        if let Some(parent) = core.parent() {
            let _ = std::fs::remove_dir(parent);
        }
        let _ = std::fs::remove_dir(opts.install_dir.join("runtime"));
    }
    drop(_link_pins);
    tx.cleanup(&observer)
        .map_err(|e| format!("新版已提交，事务清理受阻（请勿回滚或重复安装）：{e}"))?;
    #[cfg(test)]
    transaction::test_phase("final-entry-check");
    // S6-01: re-observe using the frozen/terminal entry witness and formal
    // targets after the final cleanup log was consumed, before reporting success.
    final_committed_disk_check(
        tx,
        source,
        &opts.install_dir,
        payload,
        Some(&expected_state),
    )
    .map_err(|error| committed_final_error_for(&opts.install_dir, error))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LegacySource {
    dir: PathBuf,
    from_registry: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct DataMigrationSummary {
    migrated_sids: Vec<String>,
    copied_files: usize,
    skipped_existing: usize,
    has_unmanaged_entries: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct LegacyCleanupReport {
    removed_dir: bool,
    preserved_extra_files: bool,
    leftover: Vec<String>,
    data_warning: Option<String>,
}

struct LegacyShortcutBackup {
    path: PathBuf,
    target: PathBuf,
    bytes: Vec<u8>,
}

struct LegacyEntryBackup {
    old_dir: PathBuf,
    registration: Option<registry::RegistrationSnapshot>,
    shortcuts: Vec<LegacyShortcutBackup>,
}

struct PreparedLegacyMigration {
    source: LegacySource,
    plan: Option<UninstallPlan>,
    backup: LegacyEntryBackup,
    had_autostart: bool,
}

const LEGACY_CLEANUP_RETRY_MS: &[u64] = &[5, 15, 30, 50, 75, 100, 125, 125];

fn is_transient_legacy_lock(err: &std::io::Error) -> bool {
    matches!(err.raw_os_error(), Some(5 | 32 | 145))
}

fn remove_file_retry(path: &Path) -> std::io::Result<()> {
    for (idx, delay) in LEGACY_CLEANUP_RETRY_MS.iter().enumerate() {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) if is_transient_legacy_lock(&e) => {
                std::thread::sleep(std::time::Duration::from_millis(*delay));
                if idx + 1 == LEGACY_CLEANUP_RETRY_MS.len() {
                    return std::fs::remove_file(path);
                }
            }
            Err(e) => return Err(e),
        }
    }
    std::fs::remove_file(path)
}

fn remove_dir_retry(path: &Path) -> std::io::Result<()> {
    for (idx, delay) in LEGACY_CLEANUP_RETRY_MS.iter().enumerate() {
        match std::fs::remove_dir(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) if is_transient_legacy_lock(&e) => {
                std::thread::sleep(std::time::Duration::from_millis(*delay));
                if idx + 1 == LEGACY_CLEANUP_RETRY_MS.len() {
                    return std::fs::remove_dir(path);
                }
            }
            Err(e) => return Err(e),
        }
    }
    std::fs::remove_dir(path)
}

fn remove_tree_retry(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    validate::reject_reparse_tree(path)?;
    for entry in std::fs::read_dir(path).map_err(|e| format!("无法遍历 {}：{e}", path.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let child = entry.path();
        if validate::is_reparse_point(&child) {
            return Err(format!("重解析点未删除：{}", child.display()));
        }
        let meta = std::fs::symlink_metadata(&child).map_err(|e| e.to_string())?;
        if meta.is_dir() {
            remove_tree_retry(&child)?;
        } else {
            remove_file_retry(&child)
                .map_err(|e| format!("无法删除 {}：{e}", child.display()))?;
        }
    }
    remove_dir_retry(path).map_err(|e| format!("无法删除目录 {}：{e}", path.display()))
}

fn remove_empty_dir_retry(dir: &Path) -> bool {
    if !dir.exists() {
        return true;
    }
    leave_install_dir(dir);
    if remove_dir_retry(dir).is_ok() || !dir.exists() {
        return true;
    }
    leave_install_dir(dir);
    remove_dir_retry(dir).is_ok() || !dir.exists()
}

fn detect_legacy_source(
    target_dir: &Path,
    registered: Option<&Path>,
    legacy_default: Option<&Path>,
) -> Option<LegacySource> {
    let target_norm = identity::normalize_for_compare(target_dir);
    if let Some(existing) = registered {
        let clean = validate::logical_normalize(&existing.to_string_lossy())
            .unwrap_or_else(|_| existing.to_path_buf());
        if identity::normalize_for_compare(&clean) != target_norm {
            return Some(LegacySource {
                dir: clean,
                from_registry: true,
            });
        }
    }
    if let Some(legacy) = legacy_default {
        let clean = validate::logical_normalize(&legacy.to_string_lossy())
            .unwrap_or_else(|_| legacy.to_path_buf());
        if identity::normalize_for_compare(&clean) != target_norm
            && clean.exists()
            && validate::is_our_install(&clean)
        {
            return Some(LegacySource {
                dir: clean,
                from_registry: false,
            });
        }
    }
    None
}

fn preflight_legacy_source(
    target_dir: &Path,
    legacy: &LegacySource,
) -> Result<Option<UninstallPlan>, String> {
    if validate::is_under(target_dir, &legacy.dir) || validate::is_under(&legacy.dir, target_dir) {
        return Err("新安装目录不能与旧安装目录重叠或嵌套，请选择其他目录。".into());
    }
    if legacy.from_registry && validate::is_our_install(target_dir) {
        return Err(
            "目标目录已存在未登记的本产品安装，无法直接从旧目录迁移，请先核查。".into(),
        );
    }
    validate::reject_reparse_in_chain(&legacy.dir).map_err(|e| e.message())?;
    if !legacy.dir.exists() {
        return Ok(None);
    }
    if !legacy.dir.is_dir() {
        return Err(format!(
            "旧安装路径不是目录，无法自动清理：{}",
            legacy.dir.display()
        ));
    }
    Transaction::reject_pending(&legacy.dir)?;
    let empty = std::fs::read_dir(&legacy.dir)
        .map_err(|e| format!("无法检查旧安装目录 {}：{e}", legacy.dir.display()))?
        .next()
        .is_none();
    if empty {
        return Ok(None);
    }
    let plan = plan_uninstall(&legacy.dir.join(UNINSTALL_EXE_NAME)).map_err(|e| {
        format!(
            "旧安装目录 {} 无法通过身份核验，已停止自动清理：{e}",
            legacy.dir.display()
        )
    })?;
    preflight_owned(&plan)?;
    Ok(Some(plan))
}

fn all_legacy_shortcut_paths(old_dir: &Path, source: &Origin) -> Vec<(PathBuf, PathBuf)> {
    let mut links = all_shortcut_paths(
        old_dir,
        knownfolder::origin_desktop(source).ok(),
        knownfolder::origin_programs(source).ok(),
    );
    links.extend(all_shortcut_paths(
        old_dir,
        knownfolder::user_desktop().ok(),
        knownfolder::user_programs().ok(),
    ));
    links.sort_by_key(|(path, _)| identity::normalize_for_compare(path));
    links.dedup_by(|a, b| {
        identity::normalize_for_compare(&a.0) == identity::normalize_for_compare(&b.0)
    });
    links
}

fn preflight_migration_shortcuts(
    opts: &InstallOptions,
    source: &Origin,
    old_dir: &Path,
) -> Result<(), String> {
    let create = shortcut_creations(
        opts,
        knownfolder::origin_desktop(source),
        knownfolder::origin_programs(source),
    )?;
    for (path, new_target) in create {
        validate::reject_reparse_in_chain(&path).map_err(|e| e.message())?;
        use std::os::windows::ffi::OsStrExt;
        let temporary = path.with_file_name(".tidelink-00000000-0000-0000-0000-000000000000.lnk");
        if [path.as_path(), temporary.as_path(), new_target.as_path()]
            .iter()
            .any(|p| p.as_os_str().encode_wide().count() >= 260)
        {
            return Err(format!(
                "快捷方式路径超出 Windows Shell 支持预算：{}",
                path.display()
            ));
        }
        if path.exists() {
            let matches_new = shortcuts::matches_target(&path, &new_target)?;
            let matches_old = new_target
                .file_name()
                .map(|file| old_dir.join(file))
                .map(|old_target| shortcuts::matches_target(&path, &old_target))
                .transpose()?
                .unwrap_or(false);
            if !matches_new && !matches_old {
                return Err(format!("快捷方式名称已被占用：{}", path.display()));
            }
        }
    }
    Ok(())
}

impl LegacyEntryBackup {
    fn capture(old_dir: &Path, from_registry: bool, source: &Origin) -> Result<Self, String> {
        let registration = if from_registry {
            let snap = registry::RegistrationSnapshot::capture(old_dir)?;
            snap.existed().then_some(snap)
        } else {
            None
        };
        let mut shortcuts = Vec::new();
        for (path, target) in all_legacy_shortcut_paths(old_dir, source) {
            validate::reject_reparse_in_chain(&path).map_err(|e| e.message())?;
            if path.exists() && shortcuts::matches_target(&path, &target)? {
                let bytes = std::fs::read(&path)
                    .map_err(|e| format!("无法备份旧快捷方式 {}：{e}", path.display()))?;
                shortcuts.push(LegacyShortcutBackup {
                    path,
                    target,
                    bytes,
                });
            }
        }
        Ok(Self {
            old_dir: old_dir.to_path_buf(),
            registration,
            shortcuts,
        })
    }

    fn detach(&self) -> Result<(), String> {
        let mut removed: Vec<usize> = Vec::new();
        for (idx, item) in self.shortcuts.iter().enumerate() {
            if let Err(err) = shortcuts::remove_if_target(&item.path, &item.target) {
                for prev in removed.into_iter().rev() {
                    let s = &self.shortcuts[prev];
                    if let Some(parent) = s.path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = shortcuts::restore_bytes(&s.path, &s.target, &s.bytes);
                }
                return Err(format!("清理旧版快捷方式失败：{err}"));
            }
            removed.push(idx);
        }
        if self.registration.is_some() {
            if let Err(err) = registry::delete_uninstall_key_if_ours(&self.old_dir) {
                for prev in removed.into_iter().rev() {
                    let s = &self.shortcuts[prev];
                    if let Some(parent) = s.path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = shortcuts::restore_bytes(&s.path, &s.target, &s.bytes);
                }
                return Err(format!("清理旧版卸载登记失败：{err}"));
            }
        }
        if !removed.is_empty() || self.registration.is_some() {
            shortcuts::notify_shell();
        }
        Ok(())
    }

    fn restore(&self) -> Result<(), String> {
        let mut errors = Vec::new();
        if let Some(reg) = &self.registration {
            if let Err(e) = reg.restore_detached(&self.old_dir) {
                errors.push(e);
            }
        }
        for item in &self.shortcuts {
            if let Some(parent) = item.path.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    errors.push(format!("恢复旧快捷方式目录失败：{e}"));
                    continue;
                }
            }
            if let Err(e) = shortcuts::restore_bytes(&item.path, &item.target, &item.bytes) {
                errors.push(format!("恢复旧快捷方式 {} 失败：{e}", item.path.display()));
            }
        }
        shortcuts::notify_shell();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("；"))
        }
    }
}

fn copy_file_verified(src: &Path, dst: &Path) -> Result<bool, String> {
    use std::io::Write;
    validate::reject_reparse_in_chain(src).map_err(|e| e.message())?;
    validate::reject_reparse_in_chain(dst).map_err(|e| e.message())?;
    if dst.exists() {
        return Ok(false);
    }
    let bytes =
        std::fs::read(src).map_err(|e| format!("无法读取旧数据文件 {}：{e}", src.display()))?;
    let expected_hash = super::driver::sha256_hex(&bytes);
    let temp = dst.with_file_name(format!(".tidelink-migrate-{}", new_install_id()));
    let write_res = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(|e| format!("无法创建迁移临时文件 {}：{e}", temp.display()))?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| format!("写入迁移数据失败：{e}"))?;
        drop(file);
        std::fs::rename(&temp, dst)
            .map_err(|e| format!("提交迁移文件 {} 失败：{e}", dst.display()))?;
        let read_back =
            std::fs::read(dst).map_err(|e| format!("核验迁移文件 {} 失败：{e}", dst.display()))?;
        if super::driver::sha256_hex(&read_back) != expected_hash {
            let _ = std::fs::remove_file(dst);
            return Err(format!("迁移文件哈希核验不一致：{}", dst.display()));
        }
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    write_res?;
    Ok(true)
}

fn copy_tree_verified(
    src_dir: &Path,
    dst_dir: &Path,
    summary: &mut DataMigrationSummary,
) -> Result<(), String> {
    validate::reject_reparse_in_chain(src_dir).map_err(|e| e.message())?;
    validate::reject_reparse_in_chain(dst_dir).map_err(|e| e.message())?;
    for entry in std::fs::read_dir(src_dir)
        .map_err(|e| format!("无法读取旧数据目录 {}：{e}", src_dir.display()))?
    {
        let entry = entry.map_err(|e| e.to_string())?;
        let src_path = entry.path();
        if validate::is_reparse_point(&src_path) {
            return Err(format!("旧数据包含重解析点，已拒绝：{}", src_path.display()));
        }
        let meta = std::fs::symlink_metadata(&src_path).map_err(|e| e.to_string())?;
        let dst_path = dst_dir.join(entry.file_name());
        if meta.is_dir() {
            validate::reject_reparse_in_chain(&dst_path).map_err(|e| e.message())?;
            if !dst_path.exists() {
                std::fs::create_dir(&dst_path)
                    .map_err(|e| format!("无法创建数据目录 {}：{e}", dst_path.display()))?;
            } else if !dst_path.is_dir() {
                return Err(format!("目标数据路径类型冲突：{}", dst_path.display()));
            }
            copy_tree_verified(&src_path, &dst_path, summary)?;
        } else if meta.is_file() {
            if copy_file_verified(&src_path, &dst_path)? {
                summary.copied_files += 1;
            } else {
                summary.skipped_existing += 1;
            }
        } else {
            summary.has_unmanaged_entries = true;
        }
    }
    Ok(())
}

fn migrate_legacy_install_data(
    old_dir: &Path,
    new_dir: &Path,
    skip_acl: bool,
) -> Result<DataMigrationSummary, String> {
    let old_data = old_dir.join("data");
    validate::reject_reparse_tree(&old_data)?;
    if !old_data.exists() {
        return Ok(DataMigrationSummary::default());
    }
    if !old_data.is_dir() {
        return Err("旧版 data 路径不是目录，已保留旧版数据。".into());
    }
    let container_acl = acl::data_container_sddl();
    let new_data = new_dir.join("data");
    let new_users = new_data.join("users");
    for path in [&new_data, &new_users] {
        validate::reject_reparse_in_chain(path).map_err(|e| e.message())?;
        if !path.exists() {
            if skip_acl {
                std::fs::create_dir(path)
                    .map_err(|e| format!("无法创建数据目录 {}：{e}", path.display()))?;
            } else {
                acl::create_new_secure_dir(path, &container_acl)?;
            }
        } else if !path.is_dir() {
            return Err(format!("目标数据路径类型冲突：{}", path.display()));
        }
    }
    let mut summary = DataMigrationSummary::default();
    for entry in std::fs::read_dir(&old_data)
        .map_err(|e| format!("无法读取旧版数据目录 {}：{e}", old_data.display()))?
    {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_name().eq_ignore_ascii_case("users") {
            summary.has_unmanaged_entries = true;
        }
    }
    let old_users = old_data.join("users");
    if old_users.exists() {
        if !old_users.is_dir() {
            return Err("旧版 data\\users 路径不是目录，已保留旧版数据。".into());
        }
        for entry in std::fs::read_dir(&old_users)
            .map_err(|e| format!("无法读取旧版用户目录 {}：{e}", old_users.display()))?
        {
            let entry = entry.map_err(|e| e.to_string())?;
            let src_user = entry.path();
            if validate::is_reparse_point(&src_user) {
                return Err(format!("旧用户目录为重解析点，已拒绝：{}", src_user.display()));
            }
            let meta = std::fs::symlink_metadata(&src_user).map_err(|e| e.to_string())?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !meta.is_dir() || !super::sid::is_plausible_sid(&name) {
                summary.has_unmanaged_entries = true;
                continue;
            }
            let dst_user = new_users.join(&name);
            validate::reject_reparse_in_chain(&dst_user).map_err(|e| e.message())?;
            if !dst_user.exists() {
                if skip_acl {
                    std::fs::create_dir(&dst_user)
                        .map_err(|e| format!("无法创建用户目录 {}：{e}", dst_user.display()))?;
                } else {
                    acl::create_new_secure_dir(&dst_user, &acl::user_data_sddl(&name)?)?;
                }
            } else if !dst_user.is_dir() {
                return Err(format!("目标用户目录路径类型冲突：{}", dst_user.display()));
            }
            copy_tree_verified(&src_user, &dst_user, &mut summary)?;
            summary.migrated_sids.push(name);
        }
    }
    Ok(summary)
}

fn cleanup_legacy_install_dir(
    old_dir: &Path,
    old_plan: Option<&UninstallPlan>,
    data_migration: Result<&DataMigrationSummary, &str>,
    source: &Origin,
) -> LegacyCleanupReport {
    let mut report = LegacyCleanupReport::default();
    if let Err(err) = data_migration {
        report.data_warning = Some(format!(
            "旧版用户配置迁移未完成，已保留旧目录数据（{}）：{err}",
            old_dir.join("data").display()
        ));
    }
    if let Some(plan) = old_plan {
        if let Err(e) = Transaction::reject_pending(old_dir).and_then(|_| preflight_owned(plan)) {
            report.leftover.push(e);
            return report;
        }
        let remove_owned = |path: PathBuf, leftover: &mut Vec<String>| {
            if validate::is_reparse_point(&path) {
                push_reparse(leftover, &path);
                return;
            }
            if path.exists() {
                if let Err(e) = remove_file_retry(&path) {
                    leftover.push(format!("{}（{e}）", path.display()));
                }
            }
        };
        remove_owned(old_dir.join(GUI_EXE_NAME), &mut report.leftover);
        if let Some(core) = plan.state.verified_legacy_core(old_dir) {
            remove_owned(core.clone(), &mut report.leftover);
            if let Some(parent) = core.parent() {
                let _ = remove_dir_retry(parent);
            }
            let _ = remove_dir_retry(&old_dir.join("runtime"));
        } else if let Some(rel) = plan.state.legacy_core_relative() {
            let path = old_dir.join(rel);
            if path.exists() {
                report
                    .leftover
                    .push(format!("旧核心文件哈希不符，未删除：{}", path.display()));
            }
        }
        for file in [
            "licenses/NOTICE.txt",
            "licenses/GPL-3.0.txt",
            "licenses/lucide-LICENSE",
        ] {
            remove_owned(old_dir.join(file), &mut report.leftover);
        }
        let _ = remove_dir_retry(&old_dir.join("licenses"));
        if let Ok(summary) = data_migration {
            for sid in &summary.migrated_sids {
                if let Err(e) = remove_tree_retry(&old_dir.join("data").join("users").join(sid)) {
                    report.leftover.push(e);
                }
            }
            let _ = remove_dir_retry(&old_dir.join("data").join("users"));
            let _ = remove_dir_retry(&old_dir.join("data"));
            if summary.has_unmanaged_entries && old_dir.join("data").exists() {
                report.preserved_extra_files = true;
            }
        }
        if report.leftover.is_empty() && report.data_warning.is_none() {
            remove_owned(old_dir.join(UNINSTALL_EXE_NAME), &mut report.leftover);
            remove_owned(old_dir.join("install-state.json"), &mut report.leftover);
        }
    }
    for programs in [
        knownfolder::common_programs().ok(),
        knownfolder::origin_programs(source).ok(),
        knownfolder::user_programs().ok(),
    ]
    .into_iter()
    .flatten()
    {
        let directory = shortcuts::start_menu_dir(&programs);
        if directory.is_dir() && validate::reject_reparse_in_chain(&directory).is_ok() {
            let _ = remove_dir_retry(&directory);
        }
    }
    if old_dir.exists() {
        if remove_empty_dir_retry(old_dir) {
            report.removed_dir = true;
        } else if report.leftover.is_empty() && report.data_warning.is_none() {
            report.preserved_extra_files = true;
        }
    } else {
        report.removed_dir = true;
    }
    report
}

/// Shared file/registration transaction for the GUI worker and terminal installer.
/// Callers hold the maintenance lock and validate the selected directory first.
pub fn install_package(
    opts: &InstallOptions,
    source: &Origin,
    payload: &Payload,
    report: &mut dyn FnMut(u32, &str),
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<String>, String> {
    if cancelled() {
        return Err("安装已取消。".into());
    }
    validate_payload(payload)?;
    // No live client needs to be stopped to discard a preparation or to
    // remove already-consumed recovery copies. The caller holds maintenance.
    let mut frozen = None;
    let mut legacy_migration: Option<PreparedLegacyMigration> = None;
    if let Some(mut tx) = Transaction::load_pending(&opts.install_dir, false)? {
        if tx.committed() {
            cleanup_committed(&mut tx, opts, source, payload)?;
            return Err("上一次安装已提交且清理完成，请重新打开安装器以确认选项。".into());
        }
        if tx.is_empty_residue() {
            tx.cleanup(&EmptyResidueObserver)?;
            return Err("上一次安装事务已恢复，请重新打开安装器以确认目录和安装选项。".into());
        }
        verify_disk_entries(&tx, source)?;
        if tx.cleanup_only() {
            cleanup_rolled_back(&mut tx, source)?;
            return Err("上一次安装事务已恢复，请重新打开安装器以确认目录和安装选项。".into());
        }
    } else {
        let registered = registry::registered_install_dir()?;
        let legacy_default = knownfolder::legacy_default_install_dir().ok();
        if let Some(legacy_src) = detect_legacy_source(
            &opts.install_dir,
            registered.as_deref(),
            legacy_default.as_deref(),
        ) {
            let plan = preflight_legacy_source(&opts.install_dir, &legacy_src)?;
            let upgrade = preflight_install_dir(&opts.install_dir)?;
            let before = transaction::snapshot(&opts.install_dir, upgrade)?;
            if !legacy_src.from_registry {
                verify_upgrade_payload(&opts.install_dir)?;
            }
            preflight_migration_shortcuts(opts, source, &legacy_src.dir)?;
            let backup =
                LegacyEntryBackup::capture(&legacy_src.dir, legacy_src.from_registry, source)?;
            let had_autostart = scheduled_task_targets_us(&legacy_src.dir);
            legacy_migration = Some(PreparedLegacyMigration {
                source: legacy_src,
                plan,
                backup,
                had_autostart,
            });
            frozen = Some((before, None));
        } else {
            let upgrade = preflight_install_dir(&opts.install_dir)?;
            let before = transaction::snapshot(&opts.install_dir, upgrade)?;
            verify_upgrade_payload(&opts.install_dir)?;
            frozen = Some((before, Some(EntrySnapshot::capture(opts, source)?)));
        }
    }
    report(10, "正在等待客户端下线并退出…");
    let _client = reserve_for_install(
        &opts.install_dir,
        crate::platform::MUTEX_NAME,
        std::time::Duration::from_secs(8),
        cancelled,
    )?;
    if let Some(mig) = &legacy_migration {
        if mig.plan.is_some() {
            process::wait_owned(
                &mig.source.dir,
                std::time::Instant::now() + std::time::Duration::from_secs(8),
                false,
            )?;
        }
    }
    if cancelled() {
        return Err("安装已取消。".into());
    }
    if let Some(mut tx) = Transaction::load_pending(&opts.install_dir, false)? {
        report(16, "正在恢复上一次安装事务…");
        if tx.committed() {
            cleanup_committed(&mut tx, opts, source, payload)?;
        } else if tx.is_empty_residue() {
            tx.cleanup(&EmptyResidueObserver)?;
        } else {
            verify_disk_entries(&tx, source)?;
            let observer = SnapshotObserver {
                source,
                expected: None,
            };
            recover_uncommitted_with(&mut tx, &observer, |tx| {
                let entries = tx
                    .recovery_entries::<EntrySnapshot>()?
                    .ok_or("事务缺少系统入口备份")?;
                let mut backend = RealEntryBackend;
                compensate_entry_plan(tx, source, &entries, &mut backend)
            })?;
        }
        return Err("上一次安装事务已恢复，请重新打开安装器以确认目录和安装选项。".into());
    }
    report(16, "正在核验旧安装…");
    let legacy_path = identity::load_state(&opts.install_dir.join("install-state.json"))
        .ok()
        .and_then(|s| s.legacy_core_relative())
        .map(|rel| opts.install_dir.join(rel));
    let (before, pre_entries) = frozen.ok_or("事务状态已变化，请重新确认")?;
    let mut detached_legacy = false;
    if let Some(mig) = &mut legacy_migration {
        // Re-verify the legacy directory after the client exits and before detaching entries.
        mig.plan = preflight_legacy_source(&opts.install_dir, &mig.source)?;
        report(20, "正在迁移旧版安装入口…");
        mig.backup.detach()?;
        detached_legacy = true;
    }
    report(25, "正在安装 TideLink…");
    let inherited_identity = legacy_migration.as_ref().and_then(|mig| {
        mig.plan
            .as_ref()
            .map(|p| (p.state.install_id.as_str(), p.state.origin_sid.as_str()))
    });
    let entries_and_install = (|| -> Result<EntrySnapshot, String> {
        let mut entries = if let Some(pre) = pre_entries {
            if serde_json::to_vec(&pre).map_err(|e| e.to_string())?
                != serde_json::to_vec(&EntrySnapshot::capture(opts, source)?)
                    .map_err(|e| e.to_string())?
            {
                return Err("系统入口在预检后发生变化，请重新确认".into());
            }
            pre
        } else {
            EntrySnapshot::capture(opts, source)?
        };
        entries.freeze(&opts.install_dir, payload, &source.sid)?;
        report(58, "正在创建快捷方式和卸载入口…");
        let mut backend = RealEntryBackend;
        install_files_with_backend_inherited(
            opts,
            source,
            payload,
            false,
            &entries,
            before,
            &mut backend,
            inherited_identity,
        )?;
        Ok(entries)
    })();
    let entries = match entries_and_install {
        Ok(entries) => entries,
        Err(mut err) => {
            if detached_legacy
                && classify_install_message(&err) == InstallOutcomeKind::NotCommitted
            {
                if let Some(mig) = &legacy_migration {
                    if let Err(restore_err) = mig.backup.restore() {
                        err.push_str(&format!("；恢复旧版安装入口失败：{restore_err}"));
                    }
                }
            }
            return Err(err);
        }
    };
    for programs in [
        knownfolder::common_programs(),
        knownfolder::origin_programs(source),
    ]
    .into_iter()
    .flatten()
    {
        let directory = shortcuts::start_menu_dir(&programs);
        if entries
            .links
            .iter()
            .any(|link| !link.create && link.path.parent() == Some(directory.as_path()))
            && validate::reject_reparse_in_chain(&directory).is_ok()
        {
            let _ = std::fs::remove_dir(directory);
        }
    }
    let old_core_notice = legacy_path
        .filter(|p| p.exists())
        .map(|p| format!("旧核心文件未确认归属或仍被占用，已保留：{}", p.display()));
    let old_backups: Vec<_> = super::transaction::MANAGED_FILES
        .iter()
        .filter_map(|rel| {
            let path = Path::new(rel).with_extension("bak-upgrade");
            opts.install_dir
                .join(&path)
                .exists()
                .then(|| path.to_string_lossy().into_owned())
        })
        .collect();
    let mut notices = old_core_notice.into_iter().collect::<Vec<_>>();
    if !old_backups.is_empty() {
        notices.push(format!(
            "无事务记录的旧备份已保留：{}",
            old_backups.join("、")
        ));
    }
    if let Some(mig) = &legacy_migration {
        report(64, "正在迁移旧版配置并清理旧目录…");
        let data_result = migrate_legacy_install_data(&mig.source.dir, &opts.install_dir, false);
        if mig.had_autostart {
            if let Err(e) =
                crate::platform::install(&opts.install_dir.join(GUI_EXE_NAME).to_string_lossy())
            {
                notices.push(format!(
                    "已迁移到新目录，但更新开机自启任务失败，请在客户端设置中重新开启：{e}"
                ));
            }
        }
        let cleanup = cleanup_legacy_install_dir(
            &mig.source.dir,
            mig.plan.as_ref(),
            data_result.as_ref().map_err(String::as_str),
            source,
        );
        if let Some(warning) = cleanup.data_warning {
            notices.push(warning);
        } else if !cleanup.leftover.is_empty() {
            notices.push(format!(
                "已安装到新目录，旧版目录部分文件未清理：{}",
                cleanup.leftover.join("；")
            ));
        } else if cleanup.preserved_extra_files {
            notices.push(format!(
                "已从旧目录迁移配置并清理旧程序文件；旧目录含其他非本程序文件已保留：{}",
                mig.source.dir.display()
            ));
        } else {
            notices.push(format!(
                "已自动迁移配置并清理旧版目录：{}",
                mig.source.dir.display()
            ));
        }
    }
    // S6-01 final return boundary for GUI/CLI callers: re-observe with the
    // still-trusted frozen entry snapshot and formal targets immediately
    // before reporting success. A failure is reported as committed-attention
    // and must not launch the client or run driver follow-ups.
    let final_check = (|| -> Result<(), String> {
        entries.validate_recovery(
            &opts.install_dir,
            source,
            estimate(payload),
            true,
        )?;
        let (_, new) = entries.observe(&opts.install_dir)?;
        if !new {
            return Err("系统入口不再是完整新态".into());
        }
        verify_final_registration(&opts.install_dir)?;
        verify_committed_formal_targets(&opts.install_dir, None, payload)
    })();
    if let Err(error) = final_check {
        return Err(committed_final_error_for(&opts.install_dir, error));
    }
    Ok((!notices.is_empty()).then(|| notices.join("\n")))
}

pub fn run_driver_step<H: DriverHost>(
    host: &H,
    opts: &InstallOptions,
    cache: &Path,
) -> (String, bool, String) {
    super::driver_flow::ensure_driver(host, opts, cache, &mut |_| {}, &|| false)
}
pub fn scheduled_task_targets_us(install_dir: &Path) -> bool {
    let gui = install_dir.join(GUI_EXE_NAME);
    let needle = crate::install::identity::normalize_for_compare(&gui);
    let out = query_task_xml();
    crate::install::identity::normalize_for_compare(Path::new(&out)).contains(&needle)
        || out.to_ascii_lowercase().contains(&needle)
}

fn query_task_xml() -> String {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;
    let output = std::process::Command::new("schtasks.exe")
        .args([
            "/Query",
            "/TN",
            crate::platform::TASK_NAME,
            "/FO",
            "LIST",
            "/V",
        ])
        .creation_flags(CREATE_NO_WINDOW.0)
        .output();
    match output {
        Ok(o) => crate::platform::decode_task_output(&o.stdout),
        Err(_) => String::new(),
    }
}

pub fn remove_startup_if_ours(install_dir: &Path) -> Result<(), String> {
    if scheduled_task_targets_us(install_dir) {
        crate::platform::remove()?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct UninstallPlan {
    pub install_dir: PathBuf,
    pub state: InstallState,
}

pub fn plan_uninstall(uninstall_exe: &Path) -> Result<UninstallPlan, String> {
    let dir = uninstall_exe
        .parent()
        .ok_or("无法确定安装目录。")?
        .to_path_buf();
    validate::reject_reparse_in_chain(&dir).map_err(|e| e.message())?;
    validate::reject_reparse_in_chain(&dir.join("install-state.json")).map_err(|e| e.message())?;
    let state = identity::load_state(&dir.join("install-state.json"))?;
    if !identity::state_matches_dir(&state, &dir) {
        return Err("安装身份与卸载器所在目录不一致，已停止。".into());
    }
    Ok(UninstallPlan {
        install_dir: dir,
        state,
    })
}

fn push_reparse(leftover: &mut Vec<String>, p: &Path) {
    leftover.push(format!("重解析点未删除：{}", p.display()));
}

fn remove_file_owned(p: PathBuf, leftover: &mut Vec<String>) {
    if crate::install::validate::is_reparse_point(&p) {
        push_reparse(leftover, &p);
        return;
    }
    if p.exists() && std::fs::remove_file(&p).is_err() {
        leftover.push(p.display().to_string());
    }
}

fn remove_tree_owned(p: PathBuf, leftover: &mut Vec<String>) {
    if !p.exists() {
        return;
    }
    if crate::install::validate::is_reparse_point(&p) {
        push_reparse(leftover, &p);
        return;
    }
    if std::fs::remove_dir_all(&p).is_err() {
        leftover.push(p.display().to_string());
    }
}

/// Revalidate even for plans assembled by a caller, and before the first deletion.
fn preflight_owned(plan: &UninstallPlan) -> Result<(), String> {
    identity::validate_state(&plan.state)?;
    if !identity::state_matches_dir(&plan.state, &plan.install_dir) {
        return Err("安装身份与目录不一致。".into());
    }
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    validate::validate_install_dir(&plan.install_dir.to_string_lossy(), &system, None)
        .map_err(|e| e.message())?;
    validate::reject_reparse_in_chain(&plan.install_dir.join("install-state.json"))
        .map_err(|e| e.message())?;
    let current = identity::load_state(&plan.install_dir.join("install-state.json"))?;
    if current != plan.state || !identity::state_matches_dir(&current, &plan.install_dir) {
        return Err("安装身份已经改变，请重新启动安装或卸载。".into());
    }
    for name in [
        GUI_EXE_NAME,
        UNINSTALL_EXE_NAME,
        "install-state.json",
        "data",
    ] {
        validate::reject_reparse_tree(&plan.install_dir.join(name))?;
    }
    if let Some(path) = plan.state.legacy_core_relative() {
        validate::reject_reparse_in_chain(&plan.install_dir.join(path)).map_err(|e| e.message())?;
    }
    for rel in &plan.state.owned_files {
        let path = plan.install_dir.join(rel);
        validate::reject_reparse_in_chain(&path).map_err(|e| e.message())?;
        if path.exists() && !path.is_file() {
            return Err(format!("受管文件路径类型冲突：{}", path.display()));
        }
        let backup = path.with_extension("bak-upgrade");
        validate::reject_reparse_in_chain(&backup).map_err(|e| e.message())?;
    }
    for name in ["licenses", "data"] {
        let path = plan.install_dir.join(name);
        if path.exists() && !path.is_dir() {
            return Err(format!("受管目录路径类型冲突：{}", path.display()));
        }
    }
    Ok(())
}

/// Payload only. Keep the uninstaller and marker until finalization succeeds.
pub fn delete_owned(plan: &UninstallPlan) -> Vec<String> {
    if let Err(e) = Transaction::reject_pending(&plan.install_dir) {
        return vec![e];
    }
    if let Err(e) = preflight_owned(plan) {
        return vec![e];
    }
    let mut leftover = Vec::new();
    let dir = &plan.install_dir;
    remove_file_owned(dir.join(GUI_EXE_NAME), &mut leftover);
    if let Some(core) = plan.state.verified_legacy_core(dir) {
        remove_file_owned(core.clone(), &mut leftover);
        if let Some(parent) = core.parent() {
            let _ = std::fs::remove_dir(parent);
        }
        let _ = std::fs::remove_dir(dir.join("runtime"));
    } else if let Some(relative) = plan.state.legacy_core_relative() {
        let path = dir.join(relative);
        if path.exists() {
            leftover.push(format!("旧核心文件哈希不符，未删除：{}", path.display()));
        }
    }
    for file in [
        "licenses/NOTICE.txt",
        "licenses/GPL-3.0.txt",
        "licenses/lucide-LICENSE",
    ] {
        remove_file_owned(dir.join(file), &mut leftover);
    }
    let _ = std::fs::remove_dir(dir.join("licenses"));
    remove_tree_owned(dir.join("data"), &mut leftover);
    // Unjournaled legacy backup/cache names are not evidence of ownership.
    leftover
}

pub fn remove_shortcuts(state: &InstallState) -> Result<(), String> {
    let dir = Path::new(&state.install_dir);
    let same_user = super::sid::current_user_sid().as_deref() == Some(&state.origin_sid);
    let desk = same_user
        .then(|| knownfolder::user_desktop().ok())
        .flatten();
    let programs = same_user
        .then(|| knownfolder::user_programs().ok())
        .flatten();
    for (link, target) in all_shortcut_paths(dir, desk, programs.clone()) {
        shortcuts::remove_if_target(&link, &target)?;
    }
    for prog in [knownfolder::common_programs().ok(), programs]
        .into_iter()
        .flatten()
    {
        let _ = std::fs::remove_dir(shortcuts::start_menu_dir(&prog));
    }
    shortcuts::notify_shell();
    Ok(())
}

/// Keep recovery bytes until the final (atomic) registration deletion succeeds.
fn finalize_with(
    plan: &UninstallPlan,
    cleanup_entries: impl FnOnce() -> Result<(), String>,
    delete_registration: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    preflight_owned(plan)?;
    let paths = [
        plan.install_dir.join(UNINSTALL_EXE_NAME),
        plan.install_dir.join("install-state.json"),
    ];
    let copies = paths
        .iter()
        .map(std::fs::read)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("无法保留卸载恢复文件：{e}"))?;
    cleanup_entries()?;
    let mut removed = Vec::new();
    let result = (|| {
        for (i, p) in paths.iter().enumerate() {
            std::fs::remove_file(p).map_err(|e| format!("无法删除 {}：{e}", p.display()))?;
            removed.push(i);
        }
        delete_registration()
    })();
    if let Err(mut error) = result {
        for i in removed {
            if let Err(e) = std::fs::write(&paths[i], &copies[i]) {
                error.push_str(&format!("；恢复 {} 失败：{e}", paths[i].display()));
            }
        }
        return Err(error);
    }
    let _ = remove_empty_install_dir(&plan.install_dir);
    Ok(())
}

pub fn finish_uninstall(plan: &UninstallPlan, leftover: &[String]) -> Result<(), String> {
    if !leftover.is_empty() {
        return Err("文件清理未完成，已保留卸载入口，请关闭占用后重试。".into());
    }
    finalize_with(
        plan,
        || {
            remove_shortcuts(&plan.state)?;
            remove_startup_if_ours(&plan.install_dir)?;
            Ok(())
        },
        || registry::delete_uninstall_key_if_ours(&plan.install_dir),
    )
}

pub fn run_uninstall(plan: &UninstallPlan) -> Vec<String> {
    if let Err(error) = verify_registered_install(&plan.install_dir) {
        return vec![error];
    }
    run_uninstall_with(
        plan,
        || super::process::stop_owned(&plan.install_dir, std::time::Duration::from_secs(10)),
        || finish_uninstall(plan, &[]),
    )
}
fn run_uninstall_with(
    plan: &UninstallPlan,
    stop: impl FnOnce() -> Result<(), String>,
    finalize: impl FnOnce() -> Result<(), String>,
) -> Vec<String> {
    if let Err(e) = Transaction::reject_pending(&plan.install_dir) {
        return vec![e];
    }
    if let Err(e) = preflight_owned(plan) {
        return vec![e];
    }
    if let Err(e) = stop() {
        return vec![e];
    }
    let mut leftover = delete_owned(plan);
    if leftover.is_empty() {
        if let Err(e) = finalize() {
            leftover.push(e);
        }
    }
    leftover
}

fn cwd_is_inside(dir: &Path) -> bool {
    let Ok(cwd) = std::env::current_dir() else {
        return false;
    };
    validate::is_under(&cwd, dir)
}

/// 进程工作目录若还在安装路径内，Windows 删不掉该空目录。
pub fn leave_install_dir(dir: &Path) {
    if !cwd_is_inside(dir) {
        return;
    }
    let fallback = std::env::temp_dir();
    if std::env::set_current_dir(&fallback).is_err() || cwd_is_inside(dir) {
        let _ = std::env::set_current_dir("\\");
    }
}

pub fn remove_empty_install_dir(dir: &Path) -> bool {
    if !dir.exists() {
        return true;
    }
    leave_install_dir(dir);
    if std::fs::remove_dir(dir).is_ok() || !dir.exists() {
        return true;
    }
    leave_install_dir(dir);
    std::fs::remove_dir(dir).is_ok() || !dir.exists()
}

#[cfg(test)]
mod tests {
    mod round4;
    mod round5;
    mod round6;
    mod round7;
    mod round8;
    use super::*;
    use crate::install::origin::Origin;

    pub(super) fn mock_paths(dir: &Path) -> Vec<(PathBuf, PathBuf)> {
        ["old.lnk", "new.lnk"]
            .into_iter()
            .map(|name| (dir.with_file_name(name), dir.join(GUI_EXE_NAME)))
            .collect()
    }

    pub(super) fn mock_registration(dir: &Path) -> Result<registry::RegistrationSnapshot, String> {
        serde_json::from_slice(
            &std::fs::read(dir.with_file_name("mock-registration")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())
    }

    fn tmp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "drcom-flow-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn payload() -> Payload {
        Payload {
            gui: b"gui-bytes".to_vec(),
            uninstall: b"uninst-bytes".to_vec(),
            notice: b"notice".to_vec(),
            gpl: b"gpl".to_vec(),
            lucide: b"lucide".to_vec(),
        }
    }

    #[test]
    fn round2_payload_manifest_matches_v2_owned_files() {
        let dest = tmp("manifest");
        let state = InstallState::new(&dest, "S-1-5-21-1-2-3-1001", &new_install_id());
        let p = payload();
        let mut paths: Vec<_> = p.files().iter().map(|(rel, _)| *rel).collect();
        paths.push("install-state.json");
        assert_eq!(paths, super::super::transaction::MANAGED_FILES);
        assert_eq!(paths.len(), state.owned_files.len());
        assert!(paths.iter().all(|path| state
            .owned_files
            .iter()
            .any(|owned| owned.as_str() == *path)));
        std::fs::remove_dir(dest).unwrap();
    }

    fn origin(sid: &str) -> Origin {
        Origin {
            sid: sid.into(),
            nonce: "0123456789abcdef0123456789abcdef".into(),
            parent_pid: 1,
            user_name: "t".into(),
        }
    }

    fn fixture(tag: &str) -> UninstallPlan {
        let dest = tmp(tag);
        let opts = InstallOptions {
            install_dir: dest.clone(),
            ..Default::default()
        };
        let state = install_files(&opts, &origin("S-1-5-21-1-2-3-1001"), &payload(), true).unwrap();
        UninstallPlan {
            install_dir: dest,
            state,
        }
    }

    #[test]
    fn round3_upgrade_preflight_freezes_all_targets() {
        use super::super::transaction::{BEFORE_COMMIT, BEFORE_REPLACE, MANAGED_FILES};
        for rel in MANAGED_FILES {
            for fault in [
                "missing",
                "different",
                "same-length",
                "different-object",
                "preference",
            ] {
                if fault == "preference" && *rel != "install-state.json" {
                    continue;
                }
                let plan = fixture("r3-frozen");
                let dest = plan.install_dir;
                let mut old = plan.state.clone();
                old.version = "0.4.1".into();
                identity::save_state(&dest.join("install-state.json"), &old).unwrap();
                let opts = InstallOptions {
                    install_dir: dest.clone(),
                    ..Default::default()
                };
                let before: Vec<_> = MANAGED_FILES
                    .iter()
                    .map(|rel| std::fs::read(dest.join(rel)).unwrap())
                    .collect();
                let target = dest.join(rel);
                let original = std::fs::read(&target).unwrap();
                let external = target.with_extension("r3-original");
                let expected = match fault {
                    "missing" => None,
                    "different" => Some(b"external-change".to_vec()),
                    "same-length" => {
                        let mut bytes = original.clone();
                        bytes[0] ^= 1;
                        Some(bytes)
                    }
                    "different-object" => Some(original.clone()),
                    "preference" => {
                        old.desktop_shortcut = !old.desktop_shortcut;
                        Some(serde_json::to_vec_pretty(&old).unwrap())
                    }
                    _ => unreachable!(),
                };
                let replacement = expected.clone();
                let retained = external.clone();
                BEFORE_COMMIT.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move |_| {
                        if fault == "different-object" {
                            std::fs::rename(&target, retained).unwrap();
                        }
                        match replacement {
                            Some(bytes) => std::fs::write(&target, bytes).unwrap(),
                            None => std::fs::remove_file(&target).unwrap(),
                        }
                    }))
                });
                let count = std::rc::Rc::new(std::cell::Cell::new(0));
                let counter = count.clone();
                BEFORE_REPLACE.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move |_, _| counter.set(counter.get() + 1)))
                });
                let result = install_files_with(
                    &opts,
                    &origin(&plan.state.origin_sid),
                    &payload(),
                    true,
                    None,
                    || panic!("entries called for changed {rel}"),
                    || Ok(()),
                );
                BEFORE_REPLACE.with(|hook| hook.borrow_mut().take());
                assert!(result.is_err(), "{rel}, fault={fault}");
                assert_eq!(count.get(), 0, "{rel}");
                if fault == "different-object" {
                    assert_eq!(std::fs::read(external).unwrap(), original);
                }
                for (path, bytes) in MANAGED_FILES.iter().zip(before) {
                    let expected = if path == rel {
                        expected.clone()
                    } else {
                        Some(bytes)
                    };
                    assert_eq!(
                        std::fs::read(dest.join(path)).ok(),
                        expected,
                        "{rel}: {path}"
                    );
                }
                println!("upgrade preflight {rel} fault={fault}: verified");
            }
        }
    }

    #[test]
    fn round3_accepted_long_roots_complete_file_flow() {
        for len in [
            165, 170, 174, 175, 176, 178, 179, 180, 185, 186, 190, 195, 198, 199, 200,
        ] {
            let parent = tmp("r3-path");
            let dest =
                parent.join("t".repeat(len - parent.to_string_lossy().encode_utf16().count() - 1));
            let opts = InstallOptions {
                install_dir: dest.clone(),
                ..Default::default()
            };
            let source = origin("S-1-5-21-1-2-3-1001");
            assert!(validate::validate_install_dir(
                &dest.to_string_lossy(),
                Path::new(r"C:\Windows"),
                None
            )
            .is_ok());
            for _ in 0..2 {
                let installed = install_files(&opts, &source, &payload(), true);
                assert!(installed.is_ok(), "length {len}: {installed:?}");
                assert!(!Transaction::has_pending(&dest).unwrap());
                assert!(identity::load_state(&dest.join("install-state.json")).is_ok());
            }
            std::fs::remove_dir_all(parent).unwrap();
        }
    }

    #[test]
    fn round3_utf16_path_boundaries_and_long_upgrade_rollback() {
        let parent = tmp("r3-utf16");
        let length = parent.to_string_lossy().encode_utf16().count();
        let prefix = "中文 空格😀";
        let suffix = "界".repeat(200 - length - 1 - prefix.encode_utf16().count());
        let dest = parent.join(format!("{prefix}{suffix}"));
        let opts = InstallOptions {
            install_dir: dest.clone(),
            ..Default::default()
        };
        let source = origin("S-1-5-21-1-2-3-1001");
        assert_eq!(dest.to_string_lossy().encode_utf16().count(), 200);
        assert!(dest.to_string_lossy().len() > 200);
        let mut old = install_files(&opts, &source, &payload(), true).unwrap();
        old.version = "0.3.12".into();
        old.state_version = 1;
        let core = b"synthetic-v1-core";
        old.core_sha256 = Some(super::super::driver::sha256_hex(core));
        let relative = old.legacy_core_relative().unwrap();
        old.owned_files.push(relative.clone());
        old.owned_dirs.push("runtime".into());
        let legacy = dest.join(relative);
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(&legacy, core).unwrap();
        let marker = dest.join("install-state.json");
        identity::save_state(&marker, &old).unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&marker)
            .unwrap();
        assert!(install_files(&opts, &source, &payload(), true).is_err());
        drop(lock);
        assert_eq!(identity::load_state(&marker).unwrap(), old);
        assert_eq!(std::fs::read(&legacy).unwrap(), core);
        if let Some(mut tx) = Transaction::load_pending(&dest, true).unwrap() {
            tx.rollback(&transaction::EmptyTestObserver).unwrap();
        }
        let upgraded = install_files(&opts, &source, &payload(), true).unwrap();
        assert_eq!(upgraded.install_id, old.install_id);
        assert_eq!(upgraded.origin_sid, old.origin_sid);
        assert!(!legacy.exists());
        assert!(install_files(&opts, &source, &payload(), true).is_ok());
        let over = parent.join(format!("{prefix}{suffix}x"));
        let long_opts = InstallOptions {
            install_dir: over.clone(),
            ..Default::default()
        };
        assert!(install_files(&long_opts, &source, &payload(), true).is_err());
        assert!(!over.exists());
        let name = format!(r"Local\tidelink-r3-path-{}", new_install_id());
        let client = crate::platform::acquire(&name).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        client.on_exit(move || {
            let _ = tx.send(());
        });
        assert!(
            reserve_for_install(&over, &name, std::time::Duration::from_millis(100), &|| {
                false
            })
            .is_err()
        );
        assert!(rx
            .recv_timeout(std::time::Duration::from_millis(100))
            .is_err());
        drop(client);
        let plan = plan_uninstall(&dest.join(UNINSTALL_EXE_NAME)).unwrap();
        assert!(delete_owned(&plan).is_empty());
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn round3_entry_stale_checkpoint_blocks_before_compensation() {
        const ROOT: &str = "TIDELINK_ROUND3_FLOW_ENTRY_ROOT";
        let sid = "S-1-5-21-1-2-3-1001";
        if let Some(root) = std::env::var_os(ROOT) {
            let root = PathBuf::from(root);
            let opts = InstallOptions {
                install_dir: root.join("install"),
                ..Default::default()
            };
            let checkpoint = root.join("earlier.json");
            super::super::transaction::BEFORE_REPLACE.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move |stage, rel| {
                    if rel == "install-state.json" {
                        std::fs::copy(stage.join("journal.json"), &checkpoint).unwrap();
                    }
                }))
            });
            let replacement = Payload {
                gui: b"new-gui".to_vec(),
                uninstall: b"new-uninstall".to_vec(),
                ..payload()
            };
            install_files_with(
                &opts,
                &origin(sid),
                &replacement,
                true,
                None,
                || {
                    std::fs::write(root.join("system-entry"), b"REG_SZ:partial-new").unwrap();
                    std::process::exit(87);
                },
                || panic!("child must exit first"),
            )
            .unwrap();
            panic!("entry fault not reached");
        }
        for rewind in [false, true] {
            let root = tmp("r3-entry");
            let dest = root.join("install");
            let opts = InstallOptions {
                install_dir: dest.clone(),
                ..Default::default()
            };
            let old = install_files(&opts, &origin(sid), &payload(), true).unwrap();
            std::fs::write(root.join("system-entry"), b"REG_DWORD:old").unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "install::flow::tests::round3_entry_stale_checkpoint_blocks_before_compensation"])
                .env(ROOT, &root).status().unwrap();
            assert_eq!(status.code(), Some(87));
            let stage = std::fs::read_dir(&dest)
                .unwrap()
                .flatten()
                .find(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with(".tidelink-transaction-")
                })
                .unwrap()
                .path();
            std::fs::copy(stage.join("journal.json"), root.join("latest.json")).unwrap();
            if rewind {
                std::fs::copy(root.join("earlier.json"), stage.join("journal.json")).unwrap();
            }
            let count = std::cell::Cell::new(0);
            let result = Transaction::load_pending(&dest, true).and_then(|tx| {
                recover_uncommitted(&mut tx.unwrap(), |_| {
                    count.set(count.get() + 1);
                    std::fs::write(root.join("system-entry"), b"REG_DWORD:old").unwrap();
                    Ok(())
                })
            });
            if rewind {
                assert!(result.is_err());
                assert_eq!(count.get(), 0);
                assert_eq!(
                    std::fs::read(root.join("system-entry")).unwrap(),
                    b"REG_SZ:partial-new"
                );
                assert_eq!(
                    std::fs::read(stage.join("old/uninstall.exe")).unwrap(),
                    b"uninst-bytes"
                );
            } else {
                assert!(result.is_ok(), "{result:?}");
                assert_eq!(count.get(), 1);
                assert_eq!(
                    std::fs::read(root.join("system-entry")).unwrap(),
                    b"REG_DWORD:old"
                );
                assert_eq!(
                    identity::load_state(&dest.join("install-state.json")).unwrap(),
                    old
                );
                assert!(!Transaction::has_pending(&dest).unwrap());
            }
        }
    }

    #[test]
    fn round2_missing_staged_file_never_applies_entries() {
        for upgrade in [true, false] {
            for rel in super::super::transaction::MANAGED_FILES {
                let dest = tmp("missing-stage");
                let opts = InstallOptions {
                    install_dir: dest.clone(),
                    ..Default::default()
                };
                let source = origin("S-1-5-21-1-2-3-1001");
                if upgrade {
                    let mut old = install_files(&opts, &source, &payload(), true).unwrap();
                    old.version = "0.4.1".into();
                    old.desktop_shortcut = false;
                    identity::save_state(&dest.join("install-state.json"), &old).unwrap();
                    std::fs::write(
                        dest.join("data/users")
                            .join(&source.sid)
                            .join("settings.v1.dat"),
                        b"dpapi-sentinel",
                    )
                    .unwrap();
                    std::fs::write(dest.join("personal.txt"), b"keep").unwrap();
                }
                let before: Vec<_> = super::super::transaction::MANAGED_FILES
                    .iter()
                    .map(|p| std::fs::read(dest.join(p)).ok())
                    .collect();
                let mut new = payload();
                for bytes in [
                    &mut new.gui,
                    &mut new.uninstall,
                    &mut new.notice,
                    &mut new.gpl,
                    &mut new.lucide,
                ] {
                    bytes.push(42);
                }
                super::super::transaction::BEFORE_COMMIT.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move |staging| {
                        std::fs::remove_file(staging.join("new").join(rel)).unwrap();
                    }));
                });
                let replacements = std::rc::Rc::new(std::cell::Cell::new(0));
                let replacement_count = replacements.clone();
                super::super::transaction::BEFORE_REPLACE.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move |_, _| {
                        replacement_count.set(replacement_count.get() + 1)
                    }));
                });
                let calls = std::cell::Cell::new(0);
                let result = install_files_with(
                    &opts,
                    &source,
                    &new,
                    true,
                    None,
                    || {
                        calls.set(calls.get() + 1);
                        Ok(())
                    },
                    || Ok(()),
                );
                super::super::transaction::BEFORE_REPLACE.with(|hook| hook.borrow_mut().take());
                assert!(
                    result.is_err(),
                    "missing {rel}, upgrade={upgrade}: {result:?}"
                );
                assert_eq!(calls.get(), 0);
                assert_eq!(replacements.get(), 0);
                for (p, bytes) in super::super::transaction::MANAGED_FILES.iter().zip(before) {
                    assert_eq!(std::fs::read(dest.join(p)).ok(), bytes, "{p}");
                }
                assert!(!Transaction::has_pending(&dest).unwrap());
                if upgrade {
                    assert_eq!(
                        std::fs::read(
                            dest.join("data/users")
                                .join(&source.sid)
                                .join("settings.v1.dat")
                        )
                        .unwrap(),
                        b"dpapi-sentinel"
                    );
                    assert_eq!(std::fs::read(dest.join("personal.txt")).unwrap(), b"keep");
                }
                std::fs::remove_dir_all(dest).unwrap();
            }
        }
    }

    #[test]
    fn round2_stage_corruption_and_late_missing_file_roll_back() {
        use super::super::transaction::{BEFORE_COMMIT, BEFORE_REPLACE, MANAGED_FILES};
        for upgrade in [false, true] {
            for fault in [
                "same-length",
                "identity",
                "directory",
                "extra",
                "extra-old",
                "late-second",
                "late-last",
            ] {
                let dest = tmp("stage-corruption");
                let opts = InstallOptions {
                    install_dir: dest.clone(),
                    ..Default::default()
                };
                let source = origin("S-1-5-21-1-2-3-1001");
                if upgrade {
                    install_files(&opts, &source, &payload(), true).unwrap();
                }
                let before: Vec<_> = MANAGED_FILES
                    .iter()
                    .map(|p| std::fs::read(dest.join(p)).ok())
                    .collect();
                let replacement = Payload {
                    gui: b"new-gui".to_vec(),
                    ..payload()
                };
                if fault.starts_with("late-") {
                    BEFORE_REPLACE.with(|hook| {
                        *hook.borrow_mut() = Some(Box::new(move |staging, rel| {
                            if (fault == "late-second" && rel == UNINSTALL_EXE_NAME)
                                || (fault == "late-last" && rel == "install-state.json")
                            {
                                std::fs::remove_file(staging.join("new").join(rel)).unwrap();
                            }
                        }))
                    });
                } else {
                    BEFORE_COMMIT.with(|hook| {
                        *hook.borrow_mut() = Some(Box::new(move |staging| {
                            let new = staging.join("new");
                            match fault {
                                "same-length" => {
                                    std::fs::write(new.join(GUI_EXE_NAME), b"bad-gui").unwrap()
                                }
                                "identity" => {
                                    let path = new.join("install-state.json");
                                    let mut state = identity::load_state(&path).unwrap();
                                    state.origin_sid = "S-1-5-21-2-3-4-1002".into();
                                    identity::save_state(&path, &state).unwrap();
                                }
                                "directory" => {
                                    let path = new.join(UNINSTALL_EXE_NAME);
                                    std::fs::remove_file(&path).unwrap();
                                    std::fs::create_dir(path).unwrap();
                                }
                                "extra" => {
                                    std::fs::write(new.join("third-party.txt"), b"keep").unwrap()
                                }
                                "extra-old" => {
                                    let old = staging.join("old");
                                    std::fs::create_dir(&old).unwrap();
                                    std::fs::write(old.join(GUI_EXE_NAME), b"foreign-backup")
                                        .unwrap();
                                }
                                _ => unreachable!(),
                            }
                        }))
                    });
                }
                let result = install_files_with(
                    &opts,
                    &source,
                    &replacement,
                    true,
                    None,
                    || panic!("entries ran for {fault}"),
                    || Ok(()),
                );
                BEFORE_REPLACE.with(|hook| hook.borrow_mut().take());
                assert!(result.is_err(), "{fault}");
                for (p, bytes) in MANAGED_FILES.iter().zip(before) {
                    assert_eq!(std::fs::read(dest.join(p)).ok(), bytes, "{fault}: {p}");
                }
                if matches!(fault, "extra" | "extra-old" | "directory") {
                    assert!(Transaction::has_pending(&dest).unwrap());
                    let staging = std::fs::read_dir(&dest)
                        .unwrap()
                        .flatten()
                        .find(|e| e.file_name().to_string_lossy().starts_with(".tidelink-"))
                        .unwrap()
                        .path();
                    if fault == "extra" {
                        assert_eq!(
                            std::fs::read(staging.join("new/third-party.txt")).unwrap(),
                            b"keep"
                        );
                    } else if fault == "extra-old" {
                        assert_eq!(
                            std::fs::read(staging.join("old").join(GUI_EXE_NAME)).unwrap(),
                            b"foreign-backup"
                        );
                    } else {
                        assert!(staging.join("new/uninstall.exe").is_dir());
                    }
                } else {
                    assert!(!Transaction::has_pending(&dest).unwrap());
                }
                std::fs::remove_dir_all(dest).unwrap();
            }
        }
    }

    #[test]
    fn round2_target_changed_after_entries_never_commits() {
        for foreign in [false, true] {
            let plan = fixture("after-entries");
            let dest = &plan.install_dir;
            let opts = InstallOptions {
                install_dir: dest.clone(),
                ..Default::default()
            };
            let source = origin(&plan.state.origin_sid);
            let before: Vec<_> = super::super::transaction::MANAGED_FILES
                .iter()
                .map(|p| std::fs::read(dest.join(p)).unwrap())
                .collect();
            let compensated = std::cell::Cell::new(0);
            let replacement = Payload {
                gui: b"new-gui".to_vec(),
                ..payload()
            };
            // The callback itself is now protected. Preserve the original
            // post-entry failure by injecting immediately after guard release.
            let target = dest.join(GUI_EXE_NAME);
            transaction::PHASE.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move |p| {
                    if p == "entries-applied" {
                        if foreign {
                            std::fs::write(&target, b"third-party").unwrap();
                        } else {
                            std::fs::remove_file(&target).unwrap();
                        }
                    }
                }))
            });
            let result = install_files_with(
                &opts,
                &source,
                &replacement,
                true,
                None,
                || Ok(()),
                || {
                    compensated.set(compensated.get() + 1);
                    Ok(())
                },
            );
            assert!(result.is_err());
            transaction::PHASE.with(|slot| slot.borrow_mut().take());
            assert_eq!(compensated.get(), usize::from(!foreign));
            assert_eq!(Transaction::has_pending(dest).unwrap(), foreign);
            for (p, bytes) in super::super::transaction::MANAGED_FILES.iter().zip(before) {
                let expected = if foreign && *p == GUI_EXE_NAME {
                    b"third-party".to_vec()
                } else if foreign && *p == "install-state.json" {
                    // The whole tree was left at the fault point, including
                    // the as-yet-uncompensated new identity.
                    serde_json::to_vec_pretty(&plan.state).unwrap()
                } else {
                    bytes
                };
                assert_eq!(std::fs::read(dest.join(p)).unwrap(), expected);
            }
            std::fs::remove_dir_all(dest).unwrap();
        }
    }

    #[test]
    fn round2_entry_interruption_restores_across_processes() {
        const ROOT: &str = "TIDELINK_ROUND2_ENTRY_ROOT";
        const PHASE: &str = "TIDELINK_ROUND2_ENTRY_PHASE";
        let sid = "S-1-5-21-1-2-3-1001";
        if let Some(root) = std::env::var_os(ROOT) {
            let root = PathBuf::from(root);
            let dest = root.join("install");
            let system = root.join("system");
            let previous = identity::load_state(&dest.join("install-state.json")).ok();
            let mut next = previous
                .clone()
                .unwrap_or_else(|| InstallState::new(&dest, sid, &new_install_id()));
            next.version = super::super::APP_VERSION.into();
            let mut tx =
                Transaction::begin(&dest, true, previous, next.clone(), sid, true).unwrap();
            let names = ["old-link", "new-link", "registration"];
            let snapshot: Vec<Option<Vec<u8>>> = names
                .iter()
                .map(|p| std::fs::read(system.join(p)).ok())
                .collect();
            tx.save_entries(&snapshot).unwrap();
            for rel in super::super::transaction::MANAGED_FILES {
                let bytes = if *rel == "install-state.json" {
                    serde_json::to_vec(&next).unwrap()
                } else {
                    b"new-payload".to_vec()
                };
                tx.stage_file(rel, &bytes).unwrap();
            }
            tx.commit().unwrap();
            tx.start_entries(0).unwrap();
            let phase = std::env::var(PHASE).unwrap();
            if phase == "started" {
                std::process::exit(80);
            }
            std::fs::write(system.join("new-link"), b"synthetic new link target").unwrap();
            if phase == "created" {
                std::process::exit(80);
            }
            if system.join("old-link").exists() {
                std::fs::remove_file(system.join("old-link")).unwrap();
            }
            if phase == "removed" {
                std::process::exit(80);
            }
            std::fs::write(
                system.join("registration"),
                b"REG_SZ:new-version;old-other-field",
            )
            .unwrap();
            if phase == "partial-registration" {
                std::process::exit(80);
            }
            panic!("entry fault not reached");
        }
        for upgrade in [false, true] {
            for phase in ["started", "created", "removed", "partial-registration"] {
                let root = tmp("entry-restart");
                let dest = root.join("install");
                let system = root.join("system");
                std::fs::create_dir(&dest).unwrap();
                std::fs::create_dir(&system).unwrap();
                let opts = InstallOptions {
                    install_dir: dest.clone(),
                    ..Default::default()
                };
                if upgrade {
                    install_files(&opts, &origin(sid), &payload(), true).unwrap();
                    std::fs::write(system.join("old-link"), b"synthetic old target and bytes")
                        .unwrap();
                    std::fs::write(
                        system.join("registration"),
                        b"REG_DWORD:old-version;old-other-field",
                    )
                    .unwrap();
                    std::fs::write(
                        dest.join("data/users").join(sid).join("settings.v1.dat"),
                        b"dpapi-sentinel",
                    )
                    .unwrap();
                }
                let names = ["old-link", "new-link", "registration"];
                let before: Vec<_> = names
                    .iter()
                    .map(|n| std::fs::read(system.join(n)).ok())
                    .collect();
                let old_files: Vec<_> = super::super::transaction::MANAGED_FILES
                    .iter()
                    .map(|n| std::fs::read(dest.join(n)).ok())
                    .collect();
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "install::flow::tests::round2_entry_interruption_restores_across_processes",
                    ])
                    .env(ROOT, &root)
                    .env(PHASE, phase)
                    .status()
                    .unwrap();
                assert_eq!(status.code(), Some(80));
                let mut tx = Transaction::load_pending(&dest, true).unwrap().unwrap();
                let calls = std::cell::Cell::new(0);
                recover_uncommitted(&mut tx, |tx| {
                    calls.set(calls.get() + 1);
                    let snapshot: Vec<Option<Vec<u8>>> = tx.recovery_entries()?.unwrap();
                    for (name, value) in names.iter().zip(snapshot) {
                        let path = system.join(name);
                        if let Some(bytes) = value {
                            std::fs::write(path, bytes).unwrap();
                        } else if path.exists() {
                            std::fs::remove_file(path).unwrap();
                        }
                    }
                    Ok(())
                })
                .unwrap();
                assert_eq!(calls.get(), 1);
                for (n, bytes) in names.iter().zip(before) {
                    assert_eq!(std::fs::read(system.join(n)).ok(), bytes);
                }
                for (n, bytes) in super::super::transaction::MANAGED_FILES
                    .iter()
                    .zip(old_files)
                {
                    assert_eq!(std::fs::read(dest.join(n)).ok(), bytes);
                }
                if upgrade {
                    assert_eq!(
                        std::fs::read(dest.join("data/users").join(sid).join("settings.v1.dat"))
                            .unwrap(),
                        b"dpapi-sentinel"
                    );
                }
                assert!(Transaction::load_pending(&dest, true).unwrap().is_none());
                install_files(&opts, &origin(sid), &payload(), true).unwrap();
                std::fs::remove_dir_all(root).unwrap();
            }
        }
    }
    #[test]
    fn failed_first_install_leaves_an_empty_retryable_directory() {
        let dest = tmp("retry");
        let source = origin("S-1-5-21-1-2-3-1001");
        let next = InstallState::new(&dest, &source.sid, &new_install_id());
        let mut tx =
            Transaction::begin(&dest, true, None, next.clone(), &source.sid, true).unwrap();
        for rel in super::super::transaction::MANAGED_FILES {
            let bytes = if *rel == "install-state.json" {
                serde_json::to_vec(&next).unwrap()
            } else {
                b"payload".to_vec()
            };
            tx.stage_file(rel, &bytes).unwrap();
        }
        prepare_user_data(&mut tx, &source.sid, true).unwrap();
        let conflict = dest.join("install-state.json");
        std::fs::create_dir(&conflict).unwrap();
        assert!(tx.commit().unwrap_err().contains("install-state.json"));
        assert!(tx.rollback(&transaction::EmptyTestObserver).is_err());
        assert!(Transaction::has_pending(&dest).unwrap());
        std::fs::remove_dir(conflict).unwrap();
        Transaction::load_pending(&dest, true)
            .unwrap()
            .unwrap()
            .rollback(&transaction::EmptyTestObserver)
            .unwrap();
        assert!(std::fs::read_dir(&dest).unwrap().next().is_none());
        let opts = InstallOptions {
            install_dir: dest.clone(),
            ..Default::default()
        };
        install_files(&opts, &source, &payload(), true).unwrap();
        assert!(dest
            .join("data/users")
            .join(source.sid)
            .join("config")
            .is_dir());
        std::fs::remove_dir_all(dest).unwrap();
    }

    #[test]
    fn install_waits_for_portable_client_even_when_target_has_no_running_gui() {
        use std::sync::mpsc;
        use std::time::Duration;

        for upgrade in [false, true] {
            let dir = tmp("portable-client");
            if upgrade {
                let opts = InstallOptions {
                    install_dir: dir.clone(),
                    ..Default::default()
                };
                install_files(&opts, &origin("S-1-5-21-9"), &payload(), true).unwrap();
            }
            let name = format!(r"Local\drcom-install-test-{}", new_install_id());
            let client = crate::platform::acquire(&name).unwrap();
            let (tx, rx) = mpsc::channel();
            client.on_exit(move || {
                let _ = tx.send(());
            });
            let target = dir.clone();
            let (acquired, ready) = mpsc::channel();
            let (release, finish) = mpsc::channel();
            let instance = name.clone();
            let worker = std::thread::spawn(move || {
                let _guard =
                    reserve_for_install(&target, &instance, Duration::from_secs(4), &|| false)
                        .unwrap();
                acquired.send(()).unwrap();
                finish.recv_timeout(Duration::from_secs(4)).unwrap();
            });
            rx.recv_timeout(Duration::from_secs(2))
                .expect("missing portable exit request");
            assert!(
                ready.try_recv().is_err(),
                "installer did not wait for shutdown"
            );
            drop(client);
            ready.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(matches!(
                crate::platform::acquire(&name),
                Err(crate::platform::AlreadyRunning::InstanceRunning)
            ));
            release.send(()).unwrap();
            worker.join().unwrap();
            assert!(crate::platform::acquire(&name).is_ok());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn install_refuses_an_unresponsive_portable_client_and_invalid_targets() {
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = tmp("busy-client");
        let name = format!(r"Local\drcom-install-test-{}", new_install_id());
        let client = crate::platform::acquire(&name).unwrap();
        let (tx, rx) = mpsc::channel();
        client.on_exit(move || {
            let _ = tx.send(());
        });
        let reserve = |cancelled: bool| {
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        reserve_for_install(&dir, &name, Duration::from_millis(150), &|| cancelled)
                            .err()
                    })
                    .join()
                    .unwrap()
            })
        };
        let other = dir.join("unrelated.txt");
        std::fs::write(&other, b"preserve").unwrap();
        assert!(reserve(false).is_some());
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        std::fs::remove_file(other).unwrap();
        let foreign = dir.join(".tidelink-preparing-invalid");
        std::fs::create_dir(&foreign).unwrap();
        std::fs::write(foreign.join("sentinel"), b"keep").unwrap();
        assert!(reserve(false).is_some());
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        assert_eq!(std::fs::read(foreign.join("sentinel")).unwrap(), b"keep");
        std::fs::remove_file(foreign.join("sentinel")).unwrap();
        std::fs::remove_dir(foreign).unwrap();
        assert!(reserve(true).unwrap().contains("取消"));
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        assert!(reserve(false).unwrap().contains("仍在运行"));
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
        drop(client);
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn cancelled_shared_install_does_not_write_files_or_report_progress() {
        let dest = tmp("cancelled-shared-install");
        let marker = dest.join("keep.txt");
        std::fs::write(&marker, b"personal").unwrap();
        let opts = InstallOptions {
            install_dir: dest.clone(),
            ..Default::default()
        };
        let result = install_package(
            &opts,
            &origin("S-1-5-21-1-2-3-1001"),
            &payload(),
            &mut |_, _| panic!("cancelled install reported progress"),
            &|| true,
        );
        assert!(result.unwrap_err().contains("取消"));
        assert_eq!(std::fs::read(&marker).unwrap(), b"personal");
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 1);
        std::fs::remove_dir_all(dest).unwrap();
    }

    #[test]
    fn unmarked_data_and_invalid_marker_never_deleted() {
        let dest = tmp("foreign-data");
        std::fs::create_dir(dest.join("data")).unwrap();
        std::fs::write(dest.join("data/document.txt"), b"personal").unwrap();
        for extra in [None, Some("notes.txt"), Some("install-state.json")] {
            if let Some(name) = extra {
                std::fs::write(dest.join(name), b"invalid").unwrap();
            }
            assert!(prepare_install_dir(&dest).is_err());
            assert_eq!(
                std::fs::read(dest.join("data/document.txt")).unwrap(),
                b"personal"
            );
        }
        std::fs::remove_dir_all(dest).unwrap();
    }
    #[test]
    fn crafted_lists_cannot_escape_and_fail_before_deletion() {
        let mut plan = fixture("traversal");
        let outside = tmp("outside");
        let file = outside.join("keep.txt");
        std::fs::write(&file, b"keep").unwrap();
        for bad in [
            "../outside.txt".to_string(),
            file.to_string_lossy().into_owned(),
            "data/../../outside".into(),
            "data:stream".into(),
            "data\\..\\outside".into(),
            "data.".into(),
        ] {
            for directory in [false, true] {
                let mut state = plan.state.clone();
                if directory {
                    state.owned_dirs.push(bad.clone());
                } else {
                    state.owned_files.push(bad.clone());
                }
                identity::save_state(&plan.install_dir.join("install-state.json"), &state).unwrap();
                assert!(plan_uninstall(&plan.install_dir.join(UNINSTALL_EXE_NAME)).is_err());
                let original = std::mem::replace(&mut plan.state, state);
                assert!(!delete_owned(&plan).is_empty());
                plan.state = original;
                assert!(plan.install_dir.join(GUI_EXE_NAME).exists());
                assert_eq!(std::fs::read(&file).unwrap(), b"keep");
            }
        }
        std::fs::remove_dir_all(plan.install_dir).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }
    #[test]
    fn locked_payload_and_stop_failure_keep_retry_identity() {
        use std::os::windows::fs::OpenOptionsExt;
        let plan = fixture("locked");
        assert!(!run_uninstall_with(
            &plan,
            || Err("stop failed".into()),
            || panic!("must not finalize")
        )
        .is_empty());
        assert!(plan.install_dir.join(GUI_EXE_NAME).exists());
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(plan.install_dir.join(GUI_EXE_NAME))
            .unwrap();
        assert!(!run_uninstall_with(&plan, || Ok(()), || panic!("must not finalize")).is_empty());
        assert!(plan_uninstall(&plan.install_dir.join(UNINSTALL_EXE_NAME)).is_ok());
        assert!(plan.install_dir.join(UNINSTALL_EXE_NAME).is_file());
        drop(locked);
        assert!(delete_owned(&plan).is_empty());
        finalize_with(&plan, || Ok(()), || Ok(())).unwrap();
        assert!(!plan.install_dir.exists());
    }
    #[test]
    fn finalization_errors_preserve_recovery_and_registration_order() {
        use std::os::windows::fs::OpenOptionsExt;
        let plan = fixture("finalize");
        assert!(delete_owned(&plan).is_empty());
        assert!(finalize_with(
            &plan,
            || Err("entry failure".into()),
            || panic!("registration must remain")
        )
        .is_err());
        assert!(plan_uninstall(&plan.install_dir.join(UNINSTALL_EXE_NAME)).is_ok());
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(plan.install_dir.join("install-state.json"))
            .unwrap();
        assert!(finalize_with(&plan, || Ok(()), || panic!("registration must remain")).is_err());
        assert!(plan.install_dir.join(UNINSTALL_EXE_NAME).is_file());
        drop(locked);
        assert!(finalize_with(&plan, || Ok(()), || Err("registry failure".into())).is_err());
        assert!(plan_uninstall(&plan.install_dir.join(UNINSTALL_EXE_NAME)).is_ok());
        assert_eq!(
            std::fs::read(plan.install_dir.join(UNINSTALL_EXE_NAME)).unwrap(),
            payload().uninstall
        );
        finalize_with(&plan, || Ok(()), || Ok(())).unwrap();
        assert!(!plan.install_dir.exists());
    }
    #[test]
    fn nested_junction_rejected_before_any_payload_deletion() {
        use std::os::windows::process::CommandExt;
        let plan = fixture("junction");
        let outside = tmp("junction-target");
        std::fs::write(outside.join("personal.txt"), b"keep").unwrap();
        let link = plan.install_dir.join("data").join("junction");
        let output = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!delete_owned(&plan).is_empty());
        assert!(plan.install_dir.join(GUI_EXE_NAME).is_file());
        assert!(outside.join("personal.txt").is_file());
        assert!(prepare_install_dir(&plan.install_dir).is_err());
        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir_all(plan.install_dir).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn install_then_uninstall_keeps_strangers() {
        let dest = tmp("iu");
        let mut opts = InstallOptions::default();
        opts.install_dir = dest.clone();
        let state = install_files(&opts, &origin("S-1-5-21-1-2-3-1001"), &payload(), true).unwrap();
        assert!(dest.join(GUI_EXE_NAME).is_file());
        assert!(!dest.join("runtime").exists());
        assert_eq!(state.state_version, 2);
        std::fs::write(dest.join("user-notes.txt"), b"keep me").unwrap();
        let plan = UninstallPlan {
            install_dir: dest.clone(),
            state,
        };
        let leftover = delete_owned(&plan);
        assert!(dest.join("user-notes.txt").is_file(), "陌生文件必须保留");
        assert!(!dest.join(GUI_EXE_NAME).exists());
        assert!(!dest.join("runtime").exists(), "runtime 树必须整棵删除");
        assert!(!dest.join("licenses").exists());
        assert!(!dest.join("data").exists());
        assert!(leftover.is_empty() || leftover.iter().all(|s| !s.contains("user-notes")));
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn uninstall_preserves_unverified_backups_and_cache() {
        let dest = tmp("junk");
        let mut opts = InstallOptions::default();
        opts.install_dir = dest.clone();
        let o = origin("S-1-5-21-1-2-3-1001");
        let state = install_files(&opts, &o, &payload(), true).unwrap();
        std::fs::write(dest.join("drcom4scutGUI.bak-upgrade"), b"old-gui").unwrap();
        std::fs::write(dest.join("uninstall.bak-upgrade"), b"old-un").unwrap();
        let hash_dir = dest.join("runtime").join("third-party");
        std::fs::create_dir_all(&hash_dir).unwrap();
        std::fs::write(hash_dir.join("drcom4scut.bak-upgrade"), b"old-core").unwrap();
        let cache = dest.join(".npcap-setup-deadbeef");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("npcap-1.88.exe"), b"npcap").unwrap();
        std::fs::create_dir_all(dest.join(".install-staging")).unwrap();
        let logs = dest.join("data").join("users").join(&o.sid).join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("latest.log"), b"log").unwrap();
        std::fs::write(dest.join("keep-me.txt"), b"stranger").unwrap();
        std::fs::write(dest.join("personal.bak-upgrade"), b"stranger").unwrap();
        let leftover = delete_owned(&UninstallPlan {
            install_dir: dest.clone(),
            state,
        });
        assert!(leftover.is_empty(), "{leftover:?}");
        assert!(dest
            .join("runtime/third-party/drcom4scut.bak-upgrade")
            .exists());
        assert!(!dest.join("licenses").exists());
        assert!(!dest.join("data").exists());
        assert!(dest.join("drcom4scutGUI.bak-upgrade").exists());
        assert!(dest.join("uninstall.bak-upgrade").exists());
        assert!(dest.join(".npcap-setup-deadbeef").exists());
        assert!(dest.join(".install-staging").exists());
        assert!(dest.join("keep-me.txt").is_file());
        assert!(dest.join("personal.bak-upgrade").is_file());
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn prepare_install_dir_preserves_unmarked_contents() {
        let dest = tmp("prep");
        std::fs::create_dir_all(dest.join("runtime").join("abc")).unwrap();
        std::fs::write(
            dest.join("runtime").join("abc").join("drcom4scut.exe"),
            b"core",
        )
        .unwrap();
        std::fs::write(dest.join("uninstall.exe"), b"un").unwrap();
        std::fs::write(dest.join("drcom4scutGUI.bak-upgrade"), b"old").unwrap();
        std::fs::create_dir_all(dest.join(".npcap-setup-x")).unwrap();
        std::fs::write(dest.join("notes.txt"), b"keep").unwrap();
        assert!(!validate::looks_like_our_residue(&dest));
        let err = prepare_install_dir(&dest).unwrap_err();
        assert!(err.contains("其他应用文件"), "{err}");
        assert!(dest.join("runtime").exists());
        assert!(dest.join("uninstall.exe").exists());
        assert!(dest.join("drcom4scutGUI.bak-upgrade").exists());
        assert!(dest.join(".npcap-setup-x").exists());
        assert_eq!(std::fs::read(dest.join("notes.txt")).unwrap(), b"keep");
        std::fs::remove_file(dest.join("notes.txt")).unwrap();
        assert!(prepare_install_dir(&dest).is_err());
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn empty_install_dir_is_removed_even_if_cwd_is_inside() {
        let dest = tmp("cwdun");
        let prev = std::env::current_dir().unwrap();
        struct Restore(PathBuf);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = std::env::set_current_dir(&self.0);
            }
        }
        let _restore = Restore(prev);
        std::env::set_current_dir(&dest).unwrap();
        assert!(remove_empty_install_dir(&dest));
        assert!(!dest.exists());
    }

    #[test]
    fn upgrade_keeps_user_data() {
        let dest = tmp("up");
        let mut opts = InstallOptions::default();
        opts.install_dir = dest.clone();
        let o = origin("S-1-5-21-9");
        install_files(&opts, &o, &payload(), true).unwrap();
        let data = dest
            .join("data")
            .join("users")
            .join(&o.sid)
            .join("settings.v1.dat");
        std::fs::create_dir_all(data.parent().unwrap()).unwrap();
        std::fs::write(&data, b"user-secret").unwrap();
        let mut p2 = payload();
        p2.gui = b"gui-v2".to_vec();
        install_files(&opts, &o, &p2, true).unwrap();
        assert_eq!(std::fs::read(&data).unwrap(), b"user-secret");
        assert_eq!(std::fs::read(dest.join(GUI_EXE_NAME)).unwrap(), b"gui-v2");
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn legacy_backups_do_not_block_repeated_upgrade() {
        let plan = fixture("legacy-backups");
        let opts = InstallOptions {
            install_dir: plan.install_dir.clone(),
            ..Default::default()
        };
        let source = origin(&plan.state.origin_sid);
        for rel in &plan.state.owned_files {
            let backup = plan.install_dir.join(rel).with_extension("bak-upgrade");
            std::fs::copy(plan.install_dir.join(rel), &backup).unwrap();
        }
        for _ in 0..2 {
            let next = install_files(&opts, &source, &payload(), true).unwrap();
            assert_eq!(next.install_id, plan.state.install_id);
        }
        for rel in &plan.state.owned_files {
            assert!(plan
                .install_dir
                .join(rel)
                .with_extension("bak-upgrade")
                .is_file());
        }
        std::fs::remove_dir_all(plan.install_dir).unwrap();
    }

    #[test]
    fn backup_named_directories_are_never_deleted() {
        let plan = fixture("backup-directory");
        let opts = InstallOptions {
            install_dir: plan.install_dir.clone(),
            ..Default::default()
        };
        let source = origin(&plan.state.origin_sid);
        let paths: Vec<_> = plan
            .state
            .owned_files
            .iter()
            .map(|rel| {
                plan.install_dir
                    .join(rel)
                    .with_extension("bak-upgrade")
                    .join("not-a-backup.txt")
            })
            .collect();
        for path in &paths {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"personal").unwrap();
        }
        install_files(&opts, &source, &payload(), true).unwrap();
        for path in &paths {
            assert_eq!(std::fs::read(path).unwrap(), b"personal");
        }
        assert!(delete_owned(&plan).is_empty());
        for path in &paths {
            assert_eq!(std::fs::read(path).unwrap(), b"personal");
        }
        std::fs::remove_dir_all(plan.install_dir).unwrap();
    }

    #[test]
    fn registration_failure_rolls_back_identity_and_all_payloads() {
        let plan = fixture("registration-rollback");
        let opts = InstallOptions {
            install_dir: plan.install_dir.clone(),
            ..Default::default()
        };
        let source = origin(&plan.state.origin_sid);
        let old: Vec<_> = plan
            .state
            .owned_files
            .iter()
            .map(|rel| std::fs::read(plan.install_dir.join(rel)).unwrap())
            .collect();
        let mut replacement = payload();
        replacement.gui = b"new-gui".to_vec();
        replacement.uninstall = b"new-uninstall".to_vec();
        replacement.notice = b"new-notice".to_vec();
        let restored = std::cell::Cell::new(false);
        assert!(install_files_with(
            &opts,
            &source,
            &replacement,
            true,
            None,
            || Err("injected registration failure".into()),
            || {
                restored.set(true);
                Ok(())
            }
        )
        .is_err());
        assert!(restored.get());
        for (rel, before) in plan.state.owned_files.iter().zip(&old) {
            assert_eq!(&std::fs::read(plan.install_dir.join(rel)).unwrap(), before);
        }
        Transaction::reject_pending(&plan.install_dir).unwrap();
        std::fs::remove_dir_all(plan.install_dir).unwrap();
    }

    #[test]
    fn restart_from_disk_rolls_back_uncommitted_or_cleans_committed_files() {
        for committed in [false, true] {
            let plan = fixture("disk-recovery");
            let mut next = plan.state.clone();
            next.desktop_shortcut = !next.desktop_shortcut;
            let mut tx = Transaction::begin(
                &plan.install_dir,
                true,
                Some(plan.state.clone()),
                next.clone(),
                &next.origin_sid,
                true,
            )
            .unwrap();
            for rel in super::super::transaction::MANAGED_FILES {
                let bytes = if *rel == "install-state.json" {
                    serde_json::to_vec(&next).unwrap()
                } else {
                    b"new-payload".to_vec()
                };
                tx.stage_file(rel, &bytes).unwrap();
            }
            tx.commit().unwrap();
            if committed {
                tx.start_entries(0).unwrap();
                tx.mark_entry_written(0).unwrap();
                tx.complete_entries(&transaction::EmptyTestObserver).unwrap();
                tx.finish(&transaction::EmptyTestObserver).unwrap();
            }
            drop(tx);
            let mut restored = Transaction::load_pending(&plan.install_dir, true)
                .unwrap()
                .unwrap();
            assert_eq!(restored.committed(), committed);
            if committed {
                restored.cleanup(&transaction::EmptyTestObserver).unwrap();
            } else {
                restored.rollback(&transaction::EmptyTestObserver).unwrap();
            }
            let expected = if committed { next } else { plan.state };
            assert_eq!(
                identity::load_state(&plan.install_dir.join("install-state.json")).unwrap(),
                expected
            );
            Transaction::reject_pending(&plan.install_dir).unwrap();
            std::fs::remove_dir_all(plan.install_dir).unwrap();
        }
    }

    #[test]
    fn fresh_install_interruption_is_recoverable_in_another_process() {
        const CHILD_ROOT: &str = "TIDELINK_TRANSACTION_TEST_CHILD";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            let dest = PathBuf::from(root);
            let sid = "S-1-5-21-1-2-3-1001";
            let state = InstallState::new(&dest, sid, &new_install_id());
            let mut tx = Transaction::begin(&dest, true, None, state.clone(), sid, true).unwrap();
            for rel in super::super::transaction::MANAGED_FILES {
                let bytes = if *rel == "install-state.json" {
                    serde_json::to_vec(&state).unwrap()
                } else {
                    b"interrupted new install".to_vec()
                };
                tx.stage_file(rel, &bytes).unwrap();
            }
            prepare_user_data(&mut tx, sid, true).unwrap();
            super::super::transaction::BEFORE_REPLACE.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(|_, rel| {
                    if rel == "install-state.json" {
                        std::process::exit(77);
                    }
                }));
            });
            tx.commit().unwrap();
            // Simulate a process ending before the identity and commit record.
            panic!("identity interruption not reached");
        }
        let dest = tmp("child-recovery");
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "install::flow::tests::fresh_install_interruption_is_recoverable_in_another_process", "--test-threads=1"])
            .env(CHILD_ROOT, &dest).status().unwrap();
        assert_eq!(child.code(), Some(77));
        assert!(dest.join(GUI_EXE_NAME).exists());
        assert!(!dest.join("install-state.json").exists());
        let mut recovery = Transaction::load_pending(&dest, true).unwrap().unwrap();
        recovery.rollback(&transaction::EmptyTestObserver).unwrap();
        assert!(std::fs::read_dir(&dest).unwrap().next().is_none());
        let opts = InstallOptions {
            install_dir: dest.clone(),
            ..Default::default()
        };
        install_files(&opts, &origin("S-1-5-21-1-2-3-1001"), &payload(), true).unwrap();
        std::fs::remove_dir_all(dest).unwrap();
    }

    #[test]
    fn v1_upgrade_commits_v2_and_removes_only_verified_old_core() {
        let dest = tmp("v1-migration");
        let opts = InstallOptions {
            install_dir: dest.clone(),
            ..Default::default()
        };
        let o = origin("S-1-5-21-9");
        let mut old = install_files(&opts, &o, &payload(), true).unwrap();
        old.state_version = 1;
        old.version = "0.3.12".into();
        let bytes = b"synthetic legacy image";
        old.core_sha256 = Some(super::super::driver::sha256_hex(bytes));
        let relative = old.legacy_core_relative().unwrap();
        old.owned_files.insert(3, relative.clone());
        old.owned_dirs.insert(0, "runtime".into());
        let legacy = dest.join(relative);
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(&legacy, bytes).unwrap();
        let stranger = dest.join("runtime/unknown/drcom4scut.exe");
        std::fs::create_dir_all(stranger.parent().unwrap()).unwrap();
        std::fs::write(&stranger, b"unowned").unwrap();
        let marker = dest.join("install-state.json");
        identity::save_state(&marker, &old).unwrap();
        assert_eq!(identity::load_state(&marker).unwrap(), old);
        assert_eq!(
            crate::paths::detect_context_from(&dest, &o.sid).kind,
            crate::paths::AppModeKind::Installed
        );
        let data = dest.join("data/users").join(&o.sid).join("settings.v1.dat");
        std::fs::write(&data, b"synthetic DPAPI bytes").unwrap();
        // An occupied identity file must roll all changed payloads back.
        use std::os::windows::fs::OpenOptionsExt;
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&marker)
            .unwrap();
        let mut replacement = payload();
        replacement.gui = b"replacement".to_vec();
        assert!(install_files(&opts, &o, &replacement, true).is_err());
        drop(locked);
        assert_eq!(identity::load_state(&marker).unwrap(), old);
        assert_eq!(
            std::fs::read(dest.join(GUI_EXE_NAME)).unwrap(),
            payload().gui
        );
        assert!(legacy.exists());
        let state = install_files(&opts, &o, &replacement, true).unwrap();
        assert_eq!(state.state_version, 2);
        assert_eq!(state.install_id, old.install_id);
        assert!(!std::fs::read_to_string(&marker)
            .unwrap()
            .contains("coreSha256"));
        assert_eq!(std::fs::read(&data).unwrap(), b"synthetic DPAPI bytes");
        assert!(!legacy.exists());
        assert!(stranger.exists());
        assert!(delete_owned(&UninstallPlan {
            install_dir: dest.clone(),
            state
        })
        .is_empty());
        assert!(stranger.exists());
        std::fs::remove_dir_all(dest).unwrap();
    }

    #[test]
    fn plan_uninstall_rejects_mismatched_state() {
        let dest = tmp("badplan");
        std::fs::write(
            dest.join("install-state.json"),
            br#"{"productId":"drcom4scutGUI","stateVersion":1,"installId":"x","version":"3.4.0","installDir":"C:\\Other","originSid":"S-1-5-18","coreSha256":"aa"}"#,
        )
        .unwrap();
        let exe = dest.join("uninstall.exe");
        std::fs::write(&exe, b"x").unwrap();
        assert!(plan_uninstall(&exe).is_err());
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn driver_skip_when_available() {
        use crate::install::driver::{DllProbe, DriverHost};
        use crate::install::pe::IMAGE_FILE_MACHINE_AMD64;
        struct H;
        impl DriverHost for H {
            fn system_root(&self) -> PathBuf {
                PathBuf::from(r"C:\Windows")
            }
            fn registry_present(&self) -> bool {
                true
            }
            fn probe_dll(&self, path: &Path) -> DllProbe {
                if path.ends_with("Packet.dll") {
                    DllProbe {
                        path: path.to_path_buf(),
                        exists: true,
                        is_file: true,
                        under_system32: true,
                        machine: Some(IMAGE_FILE_MACHINE_AMD64),
                        loaded: true,
                        has_packet_exports: true,
                    }
                } else {
                    DllProbe {
                        path: path.to_path_buf(),
                        exists: false,
                        is_file: false,
                        under_system32: false,
                        machine: None,
                        loaded: false,
                        has_packet_exports: false,
                    }
                }
            }
            fn download(&self, _: &str, _: &Path) -> Result<(), String> {
                panic!("不应下载");
            }
            fn authenticode_publisher(&self, _: &Path) -> Result<String, String> {
                panic!("不应验签");
            }
            fn run_installer(&self, _: &Path, _: &[String]) -> Result<i32, String> {
                panic!("不应安装驱动");
            }
        }
        let opts = InstallOptions::default();
        let (k, reboot, _) = run_driver_step(&H, &opts, Path::new("."));
        assert_eq!(k, "available");
        assert!(!reboot);
    }

    #[test]
    fn backend_commit_failure_before_entries_drops_dir_pins_and_cleans_up_staging() {
        use std::os::windows::fs::OpenOptionsExt;
        struct NoopBackend;
        impl EntryBackend for NoopBackend {
            fn read_state(
                &self,
                dir: &Path,
                entries: &EntrySnapshot,
            ) -> Result<(registry::RegistrationSnapshot, Vec<Option<Vec<u8>>>), String> {
                let reg = mock_registration(dir)?;
                let mut links = Vec::with_capacity(entries.links.len());
                for link in &entries.links {
                    links.push(link.read()?);
                }
                Ok((reg, links))
            }
            fn apply_step(
                &mut self,
                _: usize,
                _: EntryAction,
                _: &Path,
                _: &EntrySnapshot,
            ) -> Result<(), String> {
                panic!("commit 失败前不应写入系统入口")
            }
            fn undo_step(
                &mut self,
                _: usize,
                _: EntryAction,
                _: &Path,
                _: &EntrySnapshot,
            ) -> Result<(), String> {
                panic!("入口未开始前不应补偿系统入口")
            }
            fn notify_shell(&mut self) {}
        }

        let root = tmp("pre-entry-rollback");
        let dir = root.join("install");
        std::fs::create_dir_all(dir.join("licenses")).unwrap();
        let origin = origin("S-1-5-21-1-2-3-1001");
        let v1_payload = Payload {
            gui: b"v1-gui".to_vec(),
            uninstall: b"v1-uninst".to_vec(),
            notice: b"v1-notice".to_vec(),
            gpl: b"v1-gpl".to_vec(),
            lucide: b"v1-lucide".to_vec(),
        };
        for (rel, bytes) in v1_payload.files() {
            std::fs::write(dir.join(rel), bytes).unwrap();
        }
        let mut st = InstallState::new(&dir, &origin.sid, "id-1");
        st.version = "0.4.1".into();
        identity::save_state(&dir.join("install-state.json"), &st).unwrap();

        let registration: registry::RegistrationSnapshot = serde_json::from_value(
            serde_json::json!({ "existed": true, "values": [ [4, [1, 0, 0, 0]], null, null, null, null, null, null, null, null, null, null, null, null ] }),
        )
        .unwrap();
        let links = mock_paths(&dir)
            .into_iter()
            .enumerate()
            .map(|(n, (path, target))| {
                serde_json::from_value::<LinkSnapshot>(serde_json::json!({
                    "path": path,
                    "target": target,
                    "bytes": if n == 0 { Some(b"old".to_vec()) } else { None },
                    "create": n == 1,
                    "after": if n == 1 { Some(b"new".to_vec()) } else { None },
                }))
                .unwrap()
            })
            .collect::<Vec<_>>();
        let entries = EntrySnapshot {
            sid: Some(origin.sid.clone()),
            planned: Some(registration.planned(&dir, 1)),
            registration,
            links,
        };
        std::fs::write(
            dir.with_file_name("mock-registration"),
            serde_json::to_vec(&entries.registration).unwrap(),
        )
        .unwrap();
        for l in &entries.links {
            if let Some(bytes) = l.bytes.as_deref() {
                std::fs::write(&l.path, bytes).unwrap();
            }
        }

        let v2_payload = Payload {
            gui: b"v2-gui".to_vec(),
            uninstall: b"v2-uninst".to_vec(),
            notice: b"v2-notice".to_vec(),
            gpl: b"v2-gpl".to_vec(),
            lucide: b"v2-lucide".to_vec(),
        };
        let opts = InstallOptions {
            install_dir: dir.clone(),
            ..Default::default()
        };
        let before = transaction::snapshot(&dir, true).unwrap();
        // Hold a non-delete-shared handle on licenses/NOTICE.txt only during commit()
        // so moving it to swap fails after items 0 and 1 were applied.
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(dir.join("licenses/NOTICE.txt"))
            .unwrap();
        let mut backend = NoopBackend;
        let err = install_files_with_backend(
            &opts,
            &origin,
            &v2_payload,
            true,
            &entries,
            before,
            &mut backend,
        )
        .unwrap_err();
        drop(lock);

        assert!(
            err.contains("保全实际旧目标 licenses/NOTICE.txt 失败"),
            "unexpected error: {err}"
        );
        assert!(
            !err.contains("回滚失败") && !err.contains("清理待重试"),
            "dir_pins self-lock must not occur during pre-entry rollback: {err}"
        );
        assert_eq!(std::fs::read(dir.join("drcom4scutGUI.exe")).unwrap(), b"v1-gui");
        assert_eq!(std::fs::read(dir.join("uninstall.exe")).unwrap(), b"v1-uninst");
        assert_eq!(
            std::fs::read(dir.join("licenses/NOTICE.txt")).unwrap(),
            b"v1-notice"
        );
        assert!(
            Transaction::pending_path(&dir).unwrap().is_none(),
            "rolled-back staging directory must be completely cleaned up"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    fn seed_legacy_install(dir: &Path, origin_sid: &str, install_id: &str, v1_core: bool) -> InstallState {
        std::fs::create_dir_all(dir.join("licenses")).unwrap();
        std::fs::write(dir.join(GUI_EXE_NAME), b"old-gui").unwrap();
        std::fs::write(dir.join(UNINSTALL_EXE_NAME), b"old-uninst").unwrap();
        std::fs::write(dir.join("licenses/NOTICE.txt"), b"old-notice").unwrap();
        std::fs::write(dir.join("licenses/GPL-3.0.txt"), b"old-gpl").unwrap();
        std::fs::write(dir.join("licenses/lucide-LICENSE"), b"old-lucide").unwrap();
        let mut state = InstallState::new(dir, origin_sid, install_id);
        state.version = "0.4.1".into();
        if v1_core {
            let core_bytes = b"old-v1-core";
            let hash = super::super::driver::sha256_hex(core_bytes);
            state.state_version = 1;
            state.core_sha256 = Some(hash.clone());
            state.owned_files.push(format!("runtime/{hash}/drcom4scut.exe"));
            state.owned_dirs.push("runtime".into());
            std::fs::create_dir_all(dir.join("runtime").join(&hash)).unwrap();
            std::fs::write(dir.join("runtime").join(&hash).join("drcom4scut.exe"), core_bytes)
                .unwrap();
        }
        identity::save_state(&dir.join("install-state.json"), &state).unwrap();
        state
    }

    #[test]
    fn legacy_default_dir_resolution_switches_to_new_product_folder() {
        let default = PathBuf::from(r"C:\Program Files\TideLink");
        assert_eq!(
            InstallOptions::default().install_dir,
            PathBuf::from(r"C:\Program Files\TideLink")
        );
        assert_eq!(resolve_initial_install_dir(None, &default), default);
        assert_eq!(
            resolve_initial_install_dir(Some(Path::new(r"C:\Program Files\drcom4scutGUI\")), &default),
            PathBuf::from(r"C:\Program Files\TideLink")
        );
        assert_eq!(
            resolve_initial_install_dir(Some(Path::new(r"D:\Apps\DRCOM4SCUTGUI")), &default),
            PathBuf::from(r"D:\Apps\TideLink")
        );
        assert_eq!(
            resolve_initial_install_dir(Some(Path::new(r"C:\Program Files\TideLink\")), &default),
            PathBuf::from(r"C:\Program Files\TideLink")
        );
        assert_eq!(
            resolve_initial_install_dir(Some(Path::new(r"D:\Campus Client\")), &default),
            PathBuf::from(r"D:\Campus Client")
        );
    }

    #[test]
    fn legacy_detection_and_preflight_enforce_identity_and_non_overlap() {
        let root = tmp("legacy-detect");
        let old_dir = root.join("drcom4scutGUI");
        let new_dir = root.join("TideLink");
        let sid = super::super::sid::current_user_sid().unwrap_or_else(|| "S-1-5-21-1-2-3-1001".into());

        // Unmarked legacy directory is ignored when unregistered.
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::write(old_dir.join("foreign.txt"), b"keep").unwrap();
        assert_eq!(detect_legacy_source(&new_dir, None, Some(&old_dir)), None);

        // Registered directory pointing to unmarked non-empty folder fails preflight.
        let from_reg = detect_legacy_source(&new_dir, Some(&old_dir), Some(&old_dir)).unwrap();
        assert!(from_reg.from_registry);
        assert!(preflight_legacy_source(&new_dir, &from_reg).is_err());

        // Stale registered directory that no longer exists is accepted with plan=None.
        let missing = root.join("deleted-old");
        let stale = detect_legacy_source(&new_dir, Some(&missing), None).unwrap();
        assert!(preflight_legacy_source(&new_dir, &stale).unwrap().is_none());

        // Valid legacy installation is detected even when unregistered, and nested targets are rejected.
        std::fs::remove_file(old_dir.join("foreign.txt")).unwrap();
        seed_legacy_install(&old_dir, &sid, "legacy-id-1", false);
        let orphan = detect_legacy_source(&new_dir, None, Some(&old_dir)).unwrap();
        assert!(!orphan.from_registry);
        assert!(preflight_legacy_source(&new_dir, &orphan).unwrap().is_some());
        assert!(preflight_legacy_source(&old_dir.join("TideLink"), &orphan)
            .unwrap_err()
            .contains("重叠或嵌套"));

        // Pending transaction inside legacy dir blocks migration.
        std::fs::create_dir_all(old_dir.join(".tidelink-transaction-abc")).unwrap();
        assert!(preflight_legacy_source(&new_dir, &orphan).is_err());
        std::fs::remove_dir(old_dir.join(".tidelink-transaction-abc")).unwrap();

        // When registry points to old_dir and target already has an unmarked/separate install, refuse.
        seed_legacy_install(&new_dir, &sid, "other-id", false);
        assert!(preflight_legacy_source(&new_dir, &from_reg)
            .unwrap_err()
            .contains("未登记的本产品安装"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_data_migration_and_cleanup_preserve_user_data_and_extra_files() {
        let root = tmp("legacy-migrate");
        let old_dir = root.join("drcom4scutGUI");
        let new_dir = root.join("TideLink");
        let sid = super::super::sid::current_user_sid()
            .unwrap_or_else(|| "S-1-5-21-1-2-3-1001".into());
        let origin = origin(&sid);
        let other_sid = "S-1-5-21-9-8-7-1002";
        seed_legacy_install(&old_dir, &origin.sid, "legacy-id-2", true);
        std::fs::create_dir_all(&new_dir).unwrap();

        // Seed two SID user trees plus one extra non-SID file in data/ and one extra file in old_dir/.
        let u1 = old_dir.join("data/users").join(&origin.sid);
        let u2 = old_dir.join("data/users").join(other_sid);
        std::fs::create_dir_all(u1.join("config")).unwrap();
        std::fs::create_dir_all(u1.join("logs")).unwrap();
        std::fs::create_dir_all(u2.join("config")).unwrap();
        std::fs::write(u1.join("settings.v1.dat"), b"dpapi-blob-u1").unwrap();
        std::fs::write(u1.join("config/config.yml"), b"device: eth0\n").unwrap();
        std::fs::write(u1.join("logs/app.log"), b"log-1").unwrap();
        std::fs::write(u1.join(".ready"), b"drcom4scutGUI").unwrap();
        std::fs::write(u2.join("settings.v1.dat"), b"dpapi-blob-u2").unwrap();
        std::fs::write(old_dir.join("data/custom-note.txt"), b"do-not-delete").unwrap();
        std::fs::write(old_dir.join("my-extra.txt"), b"keep-me").unwrap();

        // Pre-populate one file in new_dir to verify existing files are never overwritten.
        let new_u1 = new_dir.join("data/users").join(&origin.sid);
        std::fs::create_dir_all(new_u1.join("logs")).unwrap();
        std::fs::write(new_u1.join("logs/app.log"), b"newer-log").unwrap();

        // Migrate with real ACLs (skip_acl = false) for current SID and skip_acl = true for synthetic SID check:
        // Use skip_acl = true here because other_sid is synthetic and not a real local account SID.
        let summary = migrate_legacy_install_data(&old_dir, &new_dir, true).unwrap();
        assert_eq!(summary.migrated_sids.len(), 2);
        assert_eq!(summary.copied_files, 4);
        assert_eq!(summary.skipped_existing, 1);
        assert!(summary.has_unmanaged_entries);
        assert_eq!(std::fs::read(new_u1.join("settings.v1.dat")).unwrap(), b"dpapi-blob-u1");
        assert_eq!(std::fs::read(new_u1.join("config/config.yml")).unwrap(), b"device: eth0\n");
        assert_eq!(std::fs::read(new_u1.join("logs/app.log")).unwrap(), b"newer-log");
        assert_eq!(
            std::fs::read(new_dir.join("data/users").join(other_sid).join("settings.v1.dat"))
                .unwrap(),
            b"dpapi-blob-u2"
        );

        let plan = plan_uninstall(&old_dir.join(UNINSTALL_EXE_NAME)).unwrap();
        let report = cleanup_legacy_install_dir(&old_dir, Some(&plan), Ok(&summary), &origin);
        assert!(report.leftover.is_empty(), "leftover: {:?}", report.leftover);
        assert!(report.preserved_extra_files);
        assert!(!report.removed_dir);
        assert!(!old_dir.join(GUI_EXE_NAME).exists());
        assert!(!old_dir.join(UNINSTALL_EXE_NAME).exists());
        assert!(!old_dir.join("install-state.json").exists());
        assert!(!old_dir.join("licenses").exists());
        assert!(!old_dir.join("runtime").exists());
        assert!(!old_dir.join("data/users").exists());
        assert_eq!(
            std::fs::read(old_dir.join("data/custom-note.txt")).unwrap(),
            b"do-not-delete"
        );
        assert_eq!(std::fs::read(old_dir.join("my-extra.txt")).unwrap(), b"keep-me");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_cleanup_removes_clean_old_dir_completely_and_real_acl_data_migration_works() {
        let root = tmp("legacy-clean-full");
        let old_dir = root.join("drcom4scutGUI");
        let new_dir = root.join("TideLink");
        let sid = super::super::sid::current_user_sid()
            .unwrap_or_else(|| "S-1-5-21-1-2-3-1001".into());
        let origin = origin(&sid);
        let old_state = seed_legacy_install(&old_dir, &origin.sid, "keep-install-id-99", false);
        let old_user = old_dir.join("data/users").join(&origin.sid);
        std::fs::create_dir_all(old_user.join("config")).unwrap();
        std::fs::write(old_user.join("settings.v1.dat"), b"real-sid-settings").unwrap();
        std::fs::write(old_user.join("config/config.yml"), b"device: ''\n").unwrap();

        // Install into new_dir preserving inherited identity from old_state.
        let opts = InstallOptions {
            install_dir: new_dir.clone(),
            ..Default::default()
        };
        let payload = payload();
        let before = transaction::snapshot(&new_dir, false).unwrap();
        let registration: registry::RegistrationSnapshot = serde_json::from_value(
            serde_json::json!({ "existed": false, "values": [null, null, null, null, null, null, null, null, null, null, null, null, null] }),
        )
        .unwrap();
        let entries = EntrySnapshot {
            sid: Some(origin.sid.clone()),
            planned: Some(registration.planned(&new_dir, estimate(&payload))),
            registration,
            links: Vec::new(),
        };
        std::fs::write(
            new_dir.with_file_name("mock-registration"),
            serde_json::to_vec(&entries.registration).unwrap(),
        )
        .unwrap();
        struct MemRegBackend;
        impl EntryBackend for MemRegBackend {
            fn read_state(
                &self,
                dir: &Path,
                _: &EntrySnapshot,
            ) -> Result<(registry::RegistrationSnapshot, Vec<Option<Vec<u8>>>), String> {
                Ok((mock_registration(dir)?, Vec::new()))
            }
            fn apply_step(
                &mut self,
                _: usize,
                step: EntryAction,
                dir: &Path,
                entries: &EntrySnapshot,
            ) -> Result<(), String> {
                let mut reg = mock_registration(dir)?;
                let mut v = serde_json::to_value(&reg).unwrap();
                match step {
                    EntryAction::RegCreateKey => v["existed"] = serde_json::json!(true),
                    EntryAction::RegSetField(f) => {
                        let planned = serde_json::to_value(entries.planned.as_ref().unwrap()).unwrap();
                        v["values"][f] = planned["values"][f].clone();
                    }
                    _ => {}
                }
                reg = serde_json::from_value(v).unwrap();
                std::fs::write(dir.with_file_name("mock-registration"), serde_json::to_vec(&reg).unwrap())
                    .unwrap();
                Ok(())
            }
            fn undo_step(
                &mut self,
                _: usize,
                _: EntryAction,
                _: &Path,
                _: &EntrySnapshot,
            ) -> Result<(), String> {
                Ok(())
            }
            fn notify_shell(&mut self) {}
        }
        let mut backend = MemRegBackend;
        let new_state = install_files_with_backend_inherited(
            &opts,
            &origin,
            &payload,
            true,
            &entries,
            before,
            &mut backend,
            Some((&old_state.install_id, &old_state.origin_sid)),
        )
        .unwrap();
        assert_eq!(new_state.install_id, "keep-install-id-99");
        assert_eq!(new_state.origin_sid, old_state.origin_sid);
        assert!(identity::state_matches_dir(&new_state, &new_dir));

        // Remove the skip_acl=true data dir created above so migrate_legacy_install_data
        // exercises real SDDL creation (`data_container_sddl` + `user_data_sddl`).
        std::fs::remove_dir_all(new_dir.join("data")).unwrap();
        let summary = migrate_legacy_install_data(&old_dir, &new_dir, false).unwrap();
        assert_eq!(summary.migrated_sids, vec![origin.sid.clone()]);
        assert_eq!(summary.copied_files, 2);
        assert!(!summary.has_unmanaged_entries);
        let new_user = new_dir.join("data/users").join(&origin.sid);
        assert_eq!(std::fs::read(new_user.join("settings.v1.dat")).unwrap(), b"real-sid-settings");
        let actual_dacl = acl::current_dacl(&new_user).unwrap();
        let expected_dacl = acl::canonical_dacl(&acl::user_data_sddl(&origin.sid).unwrap()).unwrap();
        assert!(
            acl::is_protected_dacl(&actual_dacl),
            "migrated user dir DACL must be protected: {actual_dacl}"
        );
        let actual_aces = actual_dacl.find('(').map(|i| &actual_dacl[i..]);
        let expected_aces = expected_dacl.find('(').map(|i| &expected_dacl[i..]);
        assert_eq!(
            actual_aces, expected_aces,
            "migrated user dir ACEs mismatch (origin.sid={})",
            origin.sid
        );

        // Clean old directory: must be completely removed.
        let plan = plan_uninstall(&old_dir.join(UNINSTALL_EXE_NAME)).unwrap();
        let report = cleanup_legacy_install_dir(&old_dir, Some(&plan), Ok(&summary), &origin);
        assert!(report.removed_dir, "report: {report:?}");
        assert!(report.leftover.is_empty());
        assert!(!report.preserved_extra_files);
        assert!(!old_dir.exists(), "legacy folder should be completely removed");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_shortcut_backup_detaches_and_restores_cleanly() {
        let root = tmp("legacy-shortcut-backup");
        let old_dir = root.join("drcom4scutGUI");
        std::fs::create_dir_all(&old_dir).unwrap();
        let target = old_dir.join(GUI_EXE_NAME);
        std::fs::write(&target, b"mz").unwrap();
        let link = root.join("TideLink.lnk");
        shortcuts::create_shortcut(&link, &target, &old_dir, "").unwrap();
        let bytes = std::fs::read(&link).unwrap();

        let backup = LegacyEntryBackup {
            old_dir: old_dir.clone(),
            registration: None,
            shortcuts: vec![LegacyShortcutBackup {
                path: link.clone(),
                target: target.clone(),
                bytes: bytes.clone(),
            }],
        };
        backup.detach().unwrap();
        assert!(!link.exists(), "old shortcut must be detached");
        backup.restore().unwrap();
        assert_eq!(std::fs::read(&link).unwrap(), bytes);
        assert!(shortcuts::matches_target(&link, &target).unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }
}
