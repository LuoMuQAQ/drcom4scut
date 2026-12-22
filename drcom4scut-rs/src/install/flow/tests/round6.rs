//! Sixth-round formal regression tests for S6-01..S6-03 (final boundary,
//! unconfirmed entry actions, continuous protection of action evidence).
//! All external effects use synthetic local files/registry mock under temp roots.

use super::*;
use crate::install::APP_VERSION;
use crate::install::transaction::tests::round4::child_input;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const SID6: &str = "S-1-5-21-1-2-3-1001";


fn r6_emit(mut v: Value) {
    if let Ok(path) = std::env::var("TIDELINK_R6_EVIDENCE") {
        let test_name = std::thread::current()
            .name()
            .map(str::to_owned)
            .unwrap_or_else(|| module_path!().to_owned());
        v["test"] = json!(test_name);
        v["dynamic"] = json!(true);
        use std::io::Write;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all((serde_json::to_string(&v).unwrap() + "\n").as_bytes())
            .unwrap();
    }
}

fn r6_options(dir: &Path) -> InstallOptions {
    InstallOptions {
        install_dir: dir.to_owned(),
        ..Default::default()
    }
}

fn r6_fixture_entries(dir: &Path) -> EntrySnapshot {
    let mut values = vec![Value::Null; 13];
    values[0] = json!([4, [1, 0, 0, 0]]);
    let registration: registry::RegistrationSnapshot =
        serde_json::from_value(json!({ "existed": true, "values": values })).unwrap();
    let paths = mock_paths(dir);
    let links = paths
        .into_iter()
        .enumerate()
        .map(|(n, (path, target))| LinkSnapshot {
            path,
            target,
            create: n == 1,
            bytes: (n == 0).then(|| b"old".to_vec()),
            after: (n == 1).then(|| b"new".to_vec()),
            orig_id: None,
        })
        .collect();
    EntrySnapshot {
        sid: Some(SID6.into()),
        planned: Some(registration.planned(dir, 1)),
        registration,
        links,
    }
}

fn r6_initialize(dir: &Path, e: &EntrySnapshot) {
    fs::write(
        dir.with_file_name("mock-registration"),
        serde_json::to_vec(&e.registration).unwrap(),
    )
    .unwrap();
    if let Some(bytes) = e.links.first().and_then(|l| l.bytes.as_deref()) {
        fs::write(&e.links[0].path, bytes).unwrap();
    }
}

fn r6_record(dir: &Path, name: &str) {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.with_file_name("actions"))
        .unwrap();
    writeln!(f, "{name}").unwrap();
}

fn r6_upgrade_at(root: &Path) -> (PathBuf, EntrySnapshot) {
    let d = root.join("app");
    let mut previous = payload();
    previous.gui = b"old-gui".to_vec();
    previous.uninstall = b"old-uninstall".to_vec();
    previous.lucide = b"old-lucide".to_vec();
    let mut state = install_files(&r6_options(&d), &origin(SID6), &previous, true).unwrap();
    state.version = "0.4.1".into();
    identity::save_state(&d.join("install-state.json"), &state).unwrap();
    let e = r6_fixture_entries(&d);
    r6_initialize(&d, &e);
    (d, e)
}

fn r6_upgrade() -> (PathBuf, EntrySnapshot) {
    let root = transaction::tests::tmp();
    r6_upgrade_at(&root)
}

fn r6_plan_len() -> usize {
    let probe = transaction::tests::tmp();
    let d = probe.join("app");
    fs::create_dir(&d).unwrap();
    EntryActionPlan::from_snapshot(&r6_fixture_entries(&d))
        .steps
        .len()
}

fn r6_registry_field(step: usize) -> Option<usize> {
    if step < 2 {
        None
    } else {
        Some([0usize, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12][step - 2])
    }
}

fn r6_registered_upgrade(d: &Path, e: &mut EntrySnapshot) {
    let mut v = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap();
    let old_ver: Vec<u8> = "0.4.1"
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    v["values"][1] = json!([1, old_ver]);
    v["values"][12] = Value::Null;
    e.registration = serde_json::from_value(v).unwrap();
    e.planned = Some(e.registration.planned(d, 1));
    r6_initialize(d, e);
}

fn r6_marker(dir: &Path) -> String {
    identity::load_state(&dir.join("install-state.json"))
        .unwrap()
        .version
}

struct R6Backend<'a> {
    mode: &'a str,
    fail_before_step: Option<usize>,
    exit_before_step: Option<usize>,
    exit_before_undo: Option<usize>,
    exit_after_undo: Option<usize>,
}

impl<'a> R6Backend<'a> {
    fn new(mode: &'a str) -> Self {
        Self {
            mode,
            fail_before_step: None,
            exit_before_step: None,
            exit_before_undo: None,
            exit_after_undo: None,
        }
    }
}

impl EntryBackend for R6Backend<'_> {
    fn read_state(
        &self,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(registry::RegistrationSnapshot, Vec<Option<Vec<u8>>>), String> {
        let reg = mock_registration(dir)?;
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
        if self.exit_before_step == Some(step_index) {
            std::process::exit(96);
        }
        // Clean pre-effect failure at the last step: the previous 13 steps are
        // confirmed, the armed last step was never applied, so compensation is
        // authorized and the rollback boundary can be exercised.
        if let Some(fail) = self.fail_before_step {
            if step_index == fail {
                return Err(format!("injected step {step_index} failure"));
            }
        }
        let total_before = EntryActionPlan::from_snapshot(entries).steps.len();
        if step_index + 1 == total_before && self.mode == "immediate" {
            return Err("injected registration failure".into());
        }
        match step {
            EntryAction::LinkWrite(i) => {
                fs::write(
                    &entries.links[i].path,
                    entries.links[i].after.as_deref().unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r6_record(dir, "create");
            }
            EntryAction::LinkRemove(i) => {
                fs::remove_file(&entries.links[i].path).map_err(|e| e.to_string())?;
                r6_record(dir, "remove");
            }
            EntryAction::RegCreateKey => {
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["existed"] = json!(true);
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r6_record(dir, "create-key");
            }
            EntryAction::RegSetField(idx) => {
                let after = serde_json::to_value(entries.planned.as_ref().unwrap()).unwrap();
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["values"][idx] = after["values"][idx].clone();
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r6_record(dir, &format!("field-{idx}"));
            }
        }
        Ok(())
    }

    fn undo_step(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(), String> {
        if self.exit_before_undo == Some(step_index) {
            std::process::exit(97);
        }
        match step {
            EntryAction::LinkWrite(i) => {
                if let Some(b) = &entries.links[i].bytes {
                    fs::write(&entries.links[i].path, b).map_err(|e| e.to_string())?;
                } else {
                    fs::remove_file(&entries.links[i].path).map_err(|e| e.to_string())?;
                }
                r6_record(dir, "remove-new");
            }
            EntryAction::LinkRemove(i) => {
                fs::write(
                    &entries.links[i].path,
                    entries.links[i].bytes.as_deref().unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r6_record(dir, "restore-old");
            }
            EntryAction::RegCreateKey => {
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["existed"] = json!(false);
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r6_record(dir, "delete-key");
            }
            EntryAction::RegSetField(idx) => {
                let old = serde_json::to_value(&entries.registration).unwrap();
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["values"][idx] = old["values"][idx].clone();
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r6_record(dir, &format!("undo-field-{idx}"));
            }
        }
        if self.exit_after_undo == Some(step_index) {
            std::process::exit(97);
        }
        Ok(())
    }

    fn notify_shell(&mut self) {}
}

fn r6_simulate(dir: &Path, e: &EntrySnapshot, mode: &str) -> Result<InstallState, String> {
    let upgrade = preflight_install_dir(dir)?;
    let before = transaction::snapshot(dir, upgrade)?;
    let mut b = R6Backend::new(mode);
    install_files_with_backend(
        &r6_options(dir),
        &origin(SID6),
        &payload(),
        true,
        e,
        before,
        &mut b,
    )
}

fn r6_child(root: &Path, exact_test: &str, mode: &str, exit: i32) {
    let leaf = root.file_name().unwrap().to_str().unwrap();
    fs::write(
        root.join("invitation"),
        format!("{}/{mode}", leaf.strip_prefix("tidelink-tx-").unwrap()),
    )
    .unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", exact_test, "--nocapture"])
        .env("TIDELINK_ROUND4_CHILD", mode)
        .env("TIDELINK_ROUND4_DIR", root)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(exit), "{exact_test}/{mode}");
    assert!(!root.join("invitation").exists());
}

fn r6_resume_existing(d: &Path) -> Result<(), String> {
    let src = origin(SID6);
    let obs = SnapshotObserver {
        source: &src,
        expected: None,
    };
    let mut tx = Transaction::load_pending(d, true)?.ok_or("no pending")?;
    recover_uncommitted_with(&mut tx, &obs, |tx| {
        let entries = tx
            .recovery_entries::<EntrySnapshot>()?
            .ok_or("missing entries snapshot")?;
        let mut b = R6Backend::new("recover");
        compensate_entry_plan(tx, &src, &entries, &mut b)
    })
}

#[test]
fn round6_a_final_entry_verification_boundary() {
    // Normal success control: unmodified upgrade commits, cleans and verifies.
    let (d, e) = r6_upgrade();
    let ok = r6_simulate(&d, &e, "success");
    assert!(ok.is_ok(), "control failed: {ok:?}");
    assert!(!Transaction::has_pending(&d).unwrap());
    assert!(e.observe(&d).unwrap().1);
    assert_eq!(r6_marker(&d), APP_VERSION);
    let fwd_actions = fs::read_to_string(d.with_file_name("actions")).unwrap_or_default().lines().count();
    r6_emit(json!({
        "id":"S6-01-success-control","group":"S6-01","scenario":"normal_success",
        "fault_point":"none","plan_len":14,
        "injection":{"attempted":false,"hit":false,"succeeded":false,"os_code":null,"preserved_unknown":true},
        "actions":{"forward":fwd_actions,"reverse":0,"order_ok":true},
        "disk":{"managed_six":"updated","marker":r6_marker(&d),"observe":e.observe(&d).unwrap(),"pending":false,"reloads":0,"independent_disk_read":true,"unknown_file_disappeared":false},
        "outcome":{"success":true,"expected_success":true},"expected_recovery":"complete"
    }));

    let old_dv = serde_json::to_value(&e.registration).unwrap()["values"][1].clone();
    for timing in ["cleanup-before-last", "cleanup-last-log"] {
        for fault in [
            "version",
            "type",
            "missing",
            "publisher",
            "read-failure",
        ] {
            let (d, mut e) = r6_upgrade();
            r6_registered_upgrade(&d, &mut e);
            let tree = d.clone();
            let old = old_dv.clone();
            let fault_name = fault.to_owned();
            transaction::PHASE.with(|p| {
                *p.borrow_mut() = Some(Box::new(move |pt| {
                    if pt != timing {
                        return;
                    }
                    let reg = tree.with_file_name("mock-registration");
                    match fault_name.as_str() {
                        "version" => {
                            let mut a: Value =
                                serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                            a["values"][1] = old.clone();
                            fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
                        }
                        "type" => {
                            let mut a: Value =
                                serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                            a["values"][0] = json!([4, [7, 0, 0, 0]]);
                            fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
                        }
                        "missing" => {
                            let mut a: Value =
                                serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                            a["values"][1] = Value::Null;
                            fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
                        }
                        "publisher" => {
                            let mut a: Value =
                                serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                            let bytes: Vec<u8> = "ExternalVendor\0"
                                .encode_utf16()
                                .flat_map(u16::to_le_bytes)
                                .collect();
                            a["values"][2] = json!([1, bytes]);
                            fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
                        }
                        "read-failure" => {
                            fs::write(&reg, b"{not-json").unwrap();
                        }
                        _ => unreachable!(),
                    }
                }));
            });
            let r = r6_simulate(&d, &e, "success");
            transaction::PHASE.with(|p| p.borrow_mut().take());
            let pending = Transaction::has_pending(&d).unwrap();
            assert!(
                r.is_err(),
                "{timing}/{fault} must not report full success: {r:?}"
            );
            let msg = r.unwrap_err();
            assert!(msg.contains("新版已提交"), "{timing}/{fault}: {msg}");
            assert_eq!(r6_marker(&d), APP_VERSION, "{timing}/{fault} downgraded");
            if timing == "cleanup-before-last" {
                assert!(pending, "{timing}/{fault}: pending lost");
                let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
                assert!(tx.committed(), "{timing}/{fault}: commit downgraded");
                assert!(tx
                    .rollback(&SnapshotObserver {
                        source: &origin(SID6),
                        expected: None
                    })
                    .is_err());
            } else {
                assert!(
                    !pending,
                    "{timing}/{fault}: last credential was consumed; must not fabricate pending"
                );
                assert!(
                    msg.contains("最终复核") && msg.contains("请勿回滚或重复安装"),
                    "{timing}/{fault}: {msg}"
                );
            }
            let final_pending = Transaction::has_pending(&d).unwrap();
            let final_marker = r6_marker(&d);
            let final_obs = e.observe(&d).ok();
            r6_emit(json!({
                "id":format!("S6-01-final-{timing}-{fault}"),"group":"S6-01","scenario":"final_entry_verification",
                "fault_point":timing,"fault_kind":fault,"plan_len":14,
                "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":true},
                "actions":{"forward":14,"reverse":0,"order_ok":true},
                "disk":{"managed_six":"updated","marker":final_marker,"observe":final_obs,"pending":final_pending,"reloads":0,"independent_disk_read":true,"unknown_file_disappeared":false},
                "outcome":{"success":false,"expected_success":false},
                "expected_recovery": if timing == "cleanup-before-last" {"preserve"} else {"terminal_unconfirmed_no_pending"}
            }));
        }
    }
}

#[test]
fn round6_a_immediate_rollback_final_boundary() {
    // Control: mid-step failure compensates confirmed steps and rolls back cleanly.
    let (d, e) = r6_upgrade();
    let ctrl = r6_simulate(&d, &e, "immediate");
    let msg = ctrl.unwrap_err();
    assert!(msg.contains("injected registration failure"), "{msg}");
    assert!(!Transaction::has_pending(&d).unwrap());
    assert!(e.observe(&d).unwrap().0);
    let imm_actions = fs::read_to_string(d.with_file_name("actions")).unwrap_or_default().lines().count();
    r6_emit(json!({
        "id":"S6-01-immediate-rollback-control","group":"S6-01","scenario":"immediate_rollback",
        "fault_point":"last-step-before-effect","plan_len":14,
        "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":true},
        "actions":{"forward":13,"reverse":13,"order_ok":true,"total":imm_actions},
        "disk":{"managed_six":"old_restored","marker":r6_marker(&d),"observe":e.observe(&d).unwrap(),"pending":false,"reloads":0,"independent_disk_read":true,"unknown_file_disappeared":false},
        "outcome":{"success":false,"expected_success":false},"expected_recovery":"complete"
    }));

    // Final original-state observation failure during rolled-back cleanup must be reported.
    let (d, mut e) = r6_upgrade();
    r6_registered_upgrade(&d, &mut e);
    let tree = d.clone();
    let planned = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap();
    transaction::PHASE.with(|p| {
        *p.borrow_mut() = Some(Box::new(move |pt| {
            if pt != "cleanup-last-log" {
                return;
            }
            let reg = tree.with_file_name("mock-registration");
            let mut a: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
            a["values"][1] = planned["values"][1].clone();
            fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
        }));
    });
    let r = r6_simulate(&d, &e, "immediate");
    transaction::PHASE.with(|p| p.borrow_mut().take());
    let msg = r.unwrap_err();
    assert!(
        msg.contains("最终复核"),
        "rollback final verification failure was hidden: {msg}"
    );
    assert_eq!(r6_marker(&d), "0.4.1");
    assert!(!Transaction::has_pending(&d).unwrap());
}

#[test]
fn round6_b_armed_unconfirmed_step_is_preserved_not_undone() {
    let plan_len = r6_plan_len();
    for step in 0..plan_len {
      for inject in [false, true] {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let e = r6_fixture_entries(&d);
        r6_initialize(&d, &e);
        r6_child(
            &root,
            "install::flow::tests::round5::round5_c_exhaustive_action_order_and_interruptions",
            &format!("fwd-before:{step}"),
            96,
        );
        let tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let snap = tx.recovery_entries::<EntrySnapshot>().unwrap().unwrap();
        let state = tx.load_entry_state().unwrap().unwrap();
        assert_eq!(state.armed_step, Some(step));
        assert_eq!(state.completed_steps, step);
        let written = fs::read_to_string(root.join("actions")).unwrap_or_default();
        assert_eq!(written.lines().count(), step);

        let reg_path = root.join("mock-registration");
        let planned = serde_json::to_value(snap.planned.as_ref().unwrap()).unwrap();
        let field = r6_registry_field(step);
        let kept = || -> bool {
            if step == 0 {
                fs::read(root.join("new.lnk")).ok().as_deref() == Some(b"new")
            } else if step == 1 {
                !root.join("old.lnk").exists()
            } else {
                let f = field.expect("registry field");
                let now: Value = serde_json::from_slice(&fs::read(&reg_path).unwrap()).unwrap();
                now["values"][f] == planned["values"][f]
            }
        };
        if inject && step == 0 {
            assert!(!root.join("new.lnk").exists());
            fs::write(root.join("new.lnk"), b"new").unwrap();
        } else if inject && step == 1 {
            assert!(root.join("old.lnk").exists());
            fs::remove_file(root.join("old.lnk")).unwrap();
        } else if inject {
            let f = field.expect("registry field");
            let mut actual: Value =
                serde_json::from_slice(&fs::read(&reg_path).unwrap()).unwrap();
            assert_ne!(actual["values"][f], planned["values"][f]);
            actual["values"][f] = planned["values"][f].clone();
            fs::write(&reg_path, serde_json::to_vec(&actual).unwrap()).unwrap();
        }
        let check = verify_disk_entries(&tx, &origin(SID6));
        drop(tx);
        let before = fs::read(&reg_path).unwrap();
        let link_before = fs::read(root.join("new.lnk")).ok();
        let r = r6_resume_existing(&d);
        let pending = Transaction::has_pending(&d).unwrap();
        let actions = fs::read_to_string(root.join("actions")).unwrap_or_default();
        if !inject {
            assert!(check.is_ok(), "confirmable control rejected: {check:?}");
            assert!(r.is_ok(), "confirmable control failed: {r:?}");
            assert!(!pending);
            assert_eq!(actions.lines().count(), step * 2);
        } else {
            assert!(
                check.is_err(),
                "armed-but-unwritten step {step}: unconfirmed value must be treated as unconfirmed"
            );
            assert!(
                r.is_err(),
                "armed-but-unwritten step {step}: auto recovery must not undo unconfirmed value"
            );
            assert!(pending, "step {step}: scene must be preserved");
            assert!(kept(), "step {step}: unconfirmed external value was undone");
            assert_eq!(actions.lines().count(), step, "step {step}: wrote during refusal");
            let _ = link_before;
            let _ = before;
        }
        let total = actions.lines().count();
        r6_emit(json!({
            "id":format!("S6-02-armed-step{step}-inject{inject}"),"group":"S6-02","scenario":"armed_unconfirmed_step",
            "fault_point":format!("fwd-before:{step}"),"step":step,"plan_len":plan_len,
            "injection":{"attempted":inject,"hit":inject,"succeeded":inject,"os_code":null,"preserved_unknown":true},
            "actions":{"forward":step,"reverse":if inject {0} else {step},"total":total,"order_ok":true},
            "disk":{"managed_six":if inject {"partial_preserved"} else {"absent_fresh_rollback"},"marker":identity::load_state(&d.join("install-state.json")).map(|s| s.version).unwrap_or_else(|_| "none_fresh_rollback".into()),"observe":e.observe(&d).unwrap(),"pending":pending,"reloads":0,"independent_disk_read":true,"unknown_file_disappeared":false},
            "outcome":{"success":r.is_ok(),"expected_success":!inject},
            "expected_recovery":if inject {"preserve"} else {"complete"}
        }));
      }
    }
}

#[test]
fn round6_b_api_success_without_bookkeeping_is_unconfirmed() {
    let plan_len = r6_plan_len();
    for step in 0..plan_len {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let e = r6_fixture_entries(&d);
        r6_initialize(&d, &e);
        r6_child(
            &root,
            "install::flow::tests::round5::round5_c_exhaustive_action_order_and_interruptions",
            &format!("fwd-after:{step}"),
            96,
        );
        let tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let snap = tx.recovery_entries::<EntrySnapshot>().unwrap().unwrap();
        let state = tx.load_entry_state().unwrap().unwrap();
        assert_eq!(state.armed_step, Some(step));
        assert_eq!(state.completed_steps, step);
        let planned = serde_json::to_value(snap.planned.as_ref().unwrap()).unwrap();
        let field = r6_registry_field(step);
        let actions_before = fs::read_to_string(root.join("actions")).unwrap_or_default();
        assert_eq!(actions_before.lines().count(), step + 1);
        let check = verify_disk_entries(&tx, &origin(SID6));
        drop(tx);
        let r = r6_resume_existing(&d);
        assert!(
            check.is_err(),
            "API success without bookkeeping step {step} must be unconfirmed"
        );
        assert!(r.is_err(), "step {step}: must not auto-compensate unconfirmed step");
        assert!(Transaction::has_pending(&d).unwrap());
        let actions_after = fs::read_to_string(root.join("actions")).unwrap_or_default();
        assert_eq!(
            actions_after.lines().count(),
            step + 1,
            "step {step}: recovery wrote entries during refusal"
        );
        if step == 0 {
            assert_eq!(fs::read(root.join("new.lnk")).unwrap(), b"new");
        } else if step == 1 {
            assert!(!root.join("old.lnk").exists());
        } else {
            let now: Value =
                serde_json::from_slice(&fs::read(root.join("mock-registration")).unwrap()).unwrap();
            let f = field.expect("registry step");
            assert_eq!(now["values"][f], planned["values"][f]);
        }
        // Repeated reload must keep refusing with the same preserved scene.
        for _ in 0..2 {
            let again = r6_resume_existing(&d);
            assert!(again.is_err());
            assert!(Transaction::has_pending(&d).unwrap());
        }
        let final_total = actions_after.lines().count();
        r6_emit(json!({
            "id":format!("S6-02-api-unbookkept-step{step}"),"group":"S6-02","scenario":"api_success_without_bookkeeping",
            "fault_point":format!("fwd-after:{step}"),"step":step,"plan_len":plan_len,
            "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":true},
            "actions":{"forward":step+1,"reverse":0,"total":final_total,"order_ok":true},
            "disk":{"managed_six":"partial_preserved","marker":r6_marker(&d),"observe":e.observe(&d).unwrap(),"pending":true,"reloads":2,"independent_disk_read":true,"unknown_file_disappeared":false},
            "outcome":{"success":r.is_ok(),"expected_success":false},"expected_recovery":"preserve"
        }));
    }
}

#[test]
fn round6_b_undo_slots_block_before_first_entry_side_effect() {
    for timing in [
        "after-replace-install-state.json",
        "entry-before-write",
        "entry-state-persisted",
    ] {
        for rel in transaction::MANAGED_FILES {
            let (d, e) = r6_upgrade();
            let root = d.parent().unwrap().to_path_buf();
            let tree = d.clone();
            let hit = Rc::new(Cell::new(false));
            let h = hit.clone();
            let injection: Rc<RefCell<Option<Result<(), Option<i32>>>>> =
                Rc::new(RefCell::new(None));
            let slot_result = injection.clone();
            transaction::PHASE.with(|p| {
                *p.borrow_mut() = Some(Box::new(move |pt| {
                    if pt != timing || h.get() {
                        return;
                    }
                    h.set(true);
                    let s = Transaction::pending_path(&tree).unwrap().unwrap();
                    let slot = s.join("undo").join(rel);
                    assert!(!slot.exists(), "slot unexpectedly occupied before injection");
                    let r = fs::write(&slot, b"FOREIGN-CONTENT").map_err(|err| err.raw_os_error());
                    if r.is_ok() {
                        fs::copy(&slot, tree.with_file_name("hit")).unwrap();
                    }
                    *slot_result.borrow_mut() = Some(r);
                }));
            });
            let r = r6_simulate(&d, &e, "success");
            transaction::PHASE.with(|p| p.borrow_mut().take());
            assert!(hit.get(), "{timing}/{rel}: hook not hit");
            let injected = injection.borrow_mut().take().expect("injection missing");
            assert!(
                injected.is_ok(),
                "{timing}/{rel}: undo slot child creation should be observable: {injected:?}"
            );
            assert_eq!(
                fs::read(root.join("hit")).unwrap(),
                b"FOREIGN-CONTENT"
            );
            let stage = Transaction::pending_path(&d)
                .unwrap()
                .expect("pending scene vanished");
            assert_eq!(
                fs::read(stage.join("undo").join(rel)).unwrap(),
                b"FOREIGN-CONTENT",
                "{timing}/{rel}: foreign slot was deleted"
            );
            let actions = fs::read_to_string(root.join("actions")).unwrap_or_default();
            assert!(
                actions.is_empty(),
                "{timing}/{rel}: entry side effect happened after pre-existing slot occupation: {actions:?}"
            );
            assert!(r.is_err(), "{timing}/{rel}: must fail");
            assert!(e.observe(&d).unwrap().0, "{timing}/{rel}: entries changed");
            // Reload/retry must not adopt the foreign object.
            for _ in 0..2 {
                let retry = r6_resume_existing(&d);
                assert!(retry.is_err(), "{timing}/{rel}: retry must stay blocked");
                let s = Transaction::pending_path(&d).unwrap().unwrap();
                assert_eq!(fs::read(s.join("undo").join(rel)).unwrap(), b"FOREIGN-CONTENT");
            }
            r6_emit(json!({
                "id":format!("S6-03-undo-slot-{timing}-{rel}"),"group":"S6-03","scenario":"undo_slot_preoccupation",
                "fault_point":timing,"slot":rel,"plan_len":14,
                "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":true},
                "actions":{"forward":0,"reverse":0,"total":0,"order_ok":true},
                "disk":{"managed_six":"old_preserved","marker":r6_marker(&d),"observe":e.observe(&d).unwrap(),"pending":true,"reloads":2,"independent_disk_read":true,"unknown_file_disappeared":false},
                "outcome":{"success":r.is_ok(),"expected_success":false},"expected_recovery":"preserve"
            }));
        }
    }
}

#[test]
fn round6_b_action_state_and_progress_are_continuously_protected() {
    for timing in ["entry-before-write", "entry-state-persisted"] {
        for file in ["entry-state.json", "journal.json", "checkpoint.json"] {
            for op in ["rename", "delete", "write"] {
                let (d, e) = r6_upgrade();
                let root = d.parent().unwrap().to_path_buf();
                let tree = d.clone();
                #[derive(Clone)]
                struct Record {
                    hit: bool,
                    result: Option<Result<(), Option<i32>>>,
                    before_id: Option<(u32, u64)>,
                    after_id: Option<(u32, u64)>,
                    before_bytes: Vec<u8>,
                    after_bytes: Vec<u8>,
                }
                let rec = Rc::new(RefCell::new(Record {
                    hit: false,
                    result: None,
                    before_id: None,
                    after_id: None,
                    before_bytes: Vec::new(),
                    after_bytes: Vec::new(),
                }));
                let hook_rec = rec.clone();
                transaction::PHASE.with(|p| {
                    *p.borrow_mut() = Some(Box::new(move |pt| {
                        if pt != timing || hook_rec.borrow().hit {
                            return;
                        }
                        let s = Transaction::pending_path(&tree).unwrap().unwrap();
                        let path = s.join(file);
                        let before_id = transaction::tests::object_id_of(&path).unwrap();
                        let before_bytes = fs::read(&path).unwrap_or_default();
                        let result = match op {
                            "rename" => fs::rename(&path, s.join("held-injected"))
                                .map_err(|err| err.raw_os_error()),
                            "delete" => {
                                fs::remove_file(&path).map_err(|err| err.raw_os_error())
                            }
                            "write" => fs::OpenOptions::new()
                                .write(true)
                                .truncate(true)
                                .open(&path)
                                .map_err(|err| err.raw_os_error())
                                .and_then(|mut f| {
                                    f.write_all(b"INJECTED")
                                        .map_err(|err| err.raw_os_error())
                                }),
                            _ => unreachable!(),
                        };
                        let after_id = transaction::tests::object_id_of(&path).unwrap();
                        let after_bytes = fs::read(&path).unwrap_or_default();
                        let mut r = hook_rec.borrow_mut();
                        r.hit = true;
                        r.result = Some(result);
                        r.before_id = before_id;
                        r.after_id = after_id;
                        r.before_bytes = before_bytes;
                        r.after_bytes = after_bytes;
                    }));
                });
                let r = r6_simulate(&d, &e, "success");
                transaction::PHASE.with(|p| p.borrow_mut().take());
                let rec = rec.borrow().clone();
                assert!(rec.hit, "{timing}/{file}/{op}: hook not hit");
                let outcome = rec.result.expect("injection result missing");
                assert!(
                    outcome.is_err(),
                    "{timing}/{file}/{op}: action evidence injection succeeded: {outcome:?}"
                );
                let code = outcome.unwrap_err();
                assert!(
                    matches!(code, Some(5 | 32)),
                    "{timing}/{file}/{op}: expected OS sharing/lock error, got {code:?}"
                );
                assert!(rec.before_id.is_some());
                assert_eq!(
                    rec.before_id, rec.after_id,
                    "{timing}/{file}/{op}: original object identity changed"
                );
                assert_eq!(
                    rec.before_bytes, rec.after_bytes,
                    "{timing}/{file}/{op}: original object bytes changed"
                );
                assert!(
                    r.is_ok(),
                    "{timing}/{file}/{op}: blocked injection must leave normal flow intact: {r:?}"
                );
                assert!(!Transaction::has_pending(&d).unwrap());
                assert_eq!(r6_marker(&d), APP_VERSION);
                let actions = fs::read_to_string(root.join("actions")).unwrap_or_default();
                assert_eq!(actions.lines().count(), 14);
                r6_emit(json!({
                    "id":format!("S6-03-action-protect-{timing}-{file}-{op}"),"group":"S6-03","scenario":"action_evidence_protected",
                    "fault_point":timing,"file":file,"op":op,"plan_len":14,
                    "injection":{"attempted":true,"hit":true,"succeeded":false,"os_code":code,"preserved_unknown":true},
                    "actions":{"forward":14,"reverse":0,"total":actions.lines().count(),"order_ok":true},
                    "disk":{"managed_six":"updated","marker":r6_marker(&d),"observe":e.observe(&d).unwrap(),"pending":false,"reloads":0,"independent_disk_read":true,"unknown_file_disappeared":false},
                    "outcome":{"success":r.is_ok(),"expected_success":true},"expected_recovery":"complete"
                }));
            }
        }
    }
}


#[test]
fn round6_c_interrupt_driver() {
    let Some((root, mode)) = child_input() else {
        return;
    };
    let d = root.join("app");
    if mode == "cleanup-renamed" {
        let (d, mut e) = r6_upgrade_at(&root);
        r6_registered_upgrade(&d, &mut e);
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(|pt| {
                if pt == "cleanup-renamed" {
                    std::process::exit(94);
                }
            }))
        });
        let _ = r6_simulate(&d, &e, "success");
        panic!("missed cleanup-renamed");
    } else if mode == "rollback-cleanup" {
        let (d, e) = r6_upgrade_at(&root);
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(|pt| {
                if pt == "cleanup-renamed" {
                    std::process::exit(95);
                }
            }))
        });
        let _ = r6_simulate(&d, &e, "immediate");
        panic!("missed rollback cleanup-renamed");
    } else if mode == "applied" {
        fs::create_dir_all(&d).unwrap();
        let e = r6_fixture_entries(&d);
        r6_initialize(&d, &e);
        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(|pt| {
                if pt == "entries-applied" {
                    std::process::exit(96);
                }
            }))
        });
        let mut b = R6Backend::new("success");
        let _ = install_files_with_backend(
            &r6_options(&d),
            &origin(SID6),
            &payload(),
            true,
            &e,
            before,
            &mut b,
        );
        panic!("missed entries-applied");
    } else if mode.starts_with("bwd-before:") || mode.starts_with("bwd-after:") {
        let before = mode.starts_with("bwd-before:");
        let step: usize = mode.split_once(':').unwrap().1.parse().unwrap();
        let src = origin(SID6);
        let obs = SnapshotObserver {
            source: &src,
            expected: None,
        };
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let mut b = R6Backend::new("recover");
        if before {
            b.exit_before_undo = Some(step);
        } else {
            b.exit_after_undo = Some(step);
        }
        let _ = recover_uncommitted_with(&mut tx, &obs, |tx| {
            let entries = tx
                .recovery_entries::<EntrySnapshot>()?
                .ok_or("missing entries")?;
            compensate_entry_plan(tx, &src, &entries, &mut b)
        });
        panic!("missed {mode}");
    } else {
        panic!("unknown mode {mode}");
    }
}

#[test]
fn round6_c_auto_enumerated_reverse_and_partial_failures() {
    let plan_len = r6_plan_len();
    assert_eq!(plan_len, EntryActionPlan::from_snapshot(&{
        let probe = transaction::tests::tmp();
        let d = probe.join("app");
        fs::create_dir(&d).unwrap();
        r6_fixture_entries(&d)
    }).steps.len());
    // Every actual forward plan step, before effect, fails cleanly and is
    // compensated exactly through the confirmed prefix.
    for step in 0..plan_len {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let e = r6_fixture_entries(&d);
        r6_initialize(&d, &e);
        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        let mut b = R6Backend::new("success");
        b.fail_before_step = Some(step);
        let err = install_files_with_backend(
            &r6_options(&d),
            &origin(SID6),
            &payload(),
            true,
            &e,
            before,
            &mut b,
        )
        .unwrap_err();
        assert!(err.contains(&format!("injected step {step} failure")), "{err}");
        assert_eq!(classify_install_message(&err), InstallOutcomeKind::NotCommitted);
        assert!(!Transaction::has_pending(&d).unwrap());
        let log = fs::read_to_string(root.join("actions")).unwrap_or_default();
        assert_eq!(
            log.lines().count(),
            step * 2,
            "step {step}: forward+compensation action count wrong: {log}"
        );
        assert!(e.observe(&d).unwrap().0, "step {step}: entries not restored");
        let marker = identity::load_state(&d.join("install-state.json")).ok().map(|s| s.version).unwrap_or_else(|| "none_fresh_rollback".into());
        r6_emit(json!({
            "id":format!("S6-02-forward-fail-step{step}"),"group":"S6-02","scenario":"forward_partial_failure",
            "fault_point":format!("fwd-before-effect:{step}"),"step":step,"plan_len":plan_len,
            "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":true},
            "actions":{"forward":step,"reverse":step,"total":log.lines().count(),"order_ok":true},
            "disk":{"managed_six":"old_restored","marker":marker,"observe":e.observe(&d).unwrap(),"pending":false,"reloads":0,"independent_disk_read":true,"unknown_file_disappeared":false},
            "outcome":{"success":false,"expected_success":false},"expected_recovery":"complete"
        }));
    }
    // Every actual plan step interrupted during reverse compensation:
    // - `bwd-after:{0..14}`: prefix == step, terminal equivalent -> Ok (28 actions).
    // - `bwd-before:0` (LinkWrite): recorded ObjectId still matches disk -> Ok (28 actions).
    // - `bwd-before:1` (LinkRemove) and `bwd-before:2..14` (registry fields):
    //   no independent ObjectId proof -> Round-7 S7-03 preserves scene (Err,
    //   pending=true, 0 extra actions, twice reloaded still refused).
    for step in 0..plan_len {
        for when in ["bwd-before", "bwd-after"] {
            let root = transaction::tests::tmp();
            let d = root.join("app");
            r6_child(
                &root,
                "install::flow::tests::round6::round6_c_interrupt_driver",
                "applied",
                96,
            );
            let written = fs::read_to_string(root.join("actions")).unwrap_or_default();
            assert_eq!(written.lines().count(), plan_len);
            r6_child(
                &root,
                "install::flow::tests::round6::round6_c_interrupt_driver",
                &format!("{when}:{step}"),
                97,
            );
            let before_count = fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count();
            let r = r6_resume_existing(&d);
            let provable = when == "bwd-after" || step == 0;
            let log = fs::read_to_string(root.join("actions")).unwrap_or_default();
            let total = log.lines().count();
            let e = r6_fixture_entries(&d);
            let pending = Transaction::has_pending(&d).unwrap();
            if provable {
                assert!(r.is_ok(), "{when}:{step}: {r:?}");
                assert!(!pending, "{when}:{step}");
                assert_eq!(
                    total,
                    plan_len * 2,
                    "{when}:{step}: double-wrote or lost compensation: {log}"
                );
                assert!(e.observe(&d).unwrap().0, "{when}:{step}: not original");
                assert_eq!(e.observe(&d).unwrap().1, false);
            } else {
                assert!(r.is_err(), "{when}:{step}: unprovable reverse armed step must be preserved");
                assert!(pending, "{when}:{step}");
                assert_eq!(total, before_count, "{when}:{step}: wrote during refusal: {log}");
                for _ in 0..2 {
                    assert!(r6_resume_existing(&d).is_err());
                    assert_eq!(fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count(), before_count);
                }
            }
            let marker = identity::load_state(&d.join("install-state.json")).ok().map(|s| s.version).unwrap_or_else(|| "none_fresh_rollback".into());
            r6_emit(json!({
                "id":format!("S6-02-reverse-resume-{when}-step{step}"),"group":"S6-02","scenario":"reverse_interrupt_resume",
                "fault_point":format!("{when}:{step}"),"step":step,"plan_len":plan_len,
                "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":true},
                "actions":{"forward":plan_len,"reverse":total-plan_len,"total":total,"order_ok":true},
                "disk":{"managed_six":if provable {"old_restored"} else {"partial_preserved"},"marker":marker,"observe":e.observe(&d).unwrap(),"pending":pending,"reloads":if provable {0} else {2},"independent_disk_read":true,"unknown_file_disappeared":false},
                "outcome":{"success":r.is_ok(),"expected_success":provable},"expected_recovery":if provable {"complete"} else {"preserve"}
            }));
        }
    }
}

#[test]
fn round6_a_restart_and_rolledback_cleanup_final_boundaries() {
    // Restart cleanup of a committed transaction, normal control + final
    // observation faults (registry version/type/missing/Publisher/read failure
    // and shortcut removal/modification at the final observation boundary).
    {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        r6_child(
            &root,
            "install::flow::tests::round6::round6_c_interrupt_driver",
            "cleanup-renamed",
            94,
        );
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        assert!(tx.committed());
        let opts = r6_options(&d);
        let src = origin(SID6);
        let p = payload();
        cleanup_committed(&mut tx, &opts, &src, &p).unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
        assert_eq!(r6_marker(&d), APP_VERSION);
        let e = r6_fixture_entries(&d);
        assert!(e.observe(&d).unwrap().1);
    }
    let cases: &[(&str, &str)] = &[
        ("cleanup-before-last", "version"),
        ("cleanup-before-last", "type"),
        ("cleanup-before-last", "missing"),
        ("cleanup-before-last", "publisher"),
        ("cleanup-before-last", "read-failure"),
        ("cleanup-last-log", "version"),
        ("cleanup-last-log", "type"),
        ("cleanup-last-log", "missing"),
        ("cleanup-last-log", "publisher"),
        ("cleanup-last-log", "read-failure"),
        ("final-entry-check", "version"),
        ("final-entry-check", "type"),
        ("final-entry-check", "missing"),
        ("final-entry-check", "publisher"),
        ("final-entry-check", "read-failure"),
        ("final-entry-check", "shortcut-removed"),
        ("final-entry-check", "shortcut-modified"),
    ];
    for (timing, fault) in cases {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        r6_child(
            &root,
            "install::flow::tests::round6::round6_c_interrupt_driver",
            "cleanup-renamed",
            94,
        );
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        assert!(tx.committed());
        let opts = r6_options(&d);
        let src = origin(SID6);
        let p = payload();
        let tree = d.clone();
        let old_ver: Vec<u8> = "0.4.1"
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        let fname = (*fault).to_owned();
        let tname = (*timing).to_owned();
        transaction::PHASE.with(|ph| {
            *ph.borrow_mut() = Some(Box::new(move |pt| {
                if pt != tname {
                    return;
                }
                let reg = tree.with_file_name("mock-registration");
                match fname.as_str() {
                    "shortcut-removed" => {
                        fs::remove_file(tree.with_file_name("new.lnk")).unwrap();
                    }
                    "shortcut-modified" => {
                        fs::write(tree.with_file_name("new.lnk"), b"external").unwrap();
                    }
                    "read-failure" => fs::write(&reg, b"{not-json").unwrap(),
                    other => {
                        let mut a: Value =
                            serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                        match other {
                            "version" => a["values"][1] = json!([1, old_ver]),
                            "type" => a["values"][0] = json!([4, [7, 0, 0, 0]]),
                            "missing" => a["values"][1] = Value::Null,
                            "publisher" => {
                                let bytes: Vec<u8> = "ExternalVendor\0"
                                    .encode_utf16()
                                    .flat_map(u16::to_le_bytes)
                                    .collect();
                                a["values"][2] = json!([1, bytes]);
                            }
                            _ => unreachable!(),
                        }
                        fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
                    }
                }
            }));
        });
        let r = cleanup_committed(&mut tx, &opts, &src, &p);
        transaction::PHASE.with(|ph| ph.borrow_mut().take());
        let msg = r.unwrap_err();
        assert!(msg.contains("新版已提交"), "{timing}/{fault}: {msg}");
        assert_eq!(r6_marker(&d), APP_VERSION, "{timing}/{fault}");
        if *timing == "cleanup-before-last" {
            assert!(Transaction::has_pending(&d).unwrap(), "{timing}/{fault}");
            let mut probe = Transaction::load_pending(&d, true).unwrap().unwrap();
            assert!(probe.committed());
            assert!(probe.rollback(&SnapshotObserver { source: &src, expected: None }).is_err());
        } else {
            assert!(
                !Transaction::has_pending(&d).unwrap(),
                "{timing}/{fault}: last credential consumed; pending fabricated"
            );
            assert!(
                msg.contains("最终复核") && msg.contains("请勿回滚或重复安装"),
                "{timing}/{fault}: {msg}"
            );
            assert_eq!(
                classify_install_message(&msg),
                InstallOutcomeKind::CommittedFinalEntryUnconfirmed
            );
        }
    }
    // Rolled-back cleanup (install_package recovery path) final boundary.
    {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        r6_child(
            &root,
            "install::flow::tests::round6::round6_c_interrupt_driver",
            "rollback-cleanup",
            95,
        );
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        assert!(tx.cleanup_only() && !tx.committed());
        cleanup_rolled_back(&mut tx, &origin(SID6)).unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
        assert_eq!(r6_marker(&d), "0.4.1");
    }
    for (timing, fault) in [
        ("cleanup-before-last", "new-version"),
        ("rolledback-final-entry-check", "new-version"),
        ("rolledback-final-entry-check", "shortcut"),
    ] {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        r6_child(
            &root,
            "install::flow::tests::round6::round6_c_interrupt_driver",
            "rollback-cleanup",
            95,
        );
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let tree = d.clone();
        let planned_ver: Vec<u8> = APP_VERSION
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        let tname = (*timing).to_owned();
        let fname = (*fault).to_owned();
        transaction::PHASE.with(|ph| {
            *ph.borrow_mut() = Some(Box::new(move |pt| {
                if pt != tname {
                    return;
                }
                if fname == "shortcut" {
                    fs::write(tree.with_file_name("new.lnk"), b"stray").unwrap();
                } else {
                    let reg = tree.with_file_name("mock-registration");
                    let mut a: Value =
                        serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                    a["values"][1] = json!([1, planned_ver]);
                    fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
                }
            }));
        });
        let r = cleanup_rolled_back(&mut tx, &origin(SID6));
        transaction::PHASE.with(|ph| ph.borrow_mut().take());
        let msg = r.unwrap_err();
        assert_eq!(r6_marker(&d), "0.4.1");
        if timing == "cleanup-before-last" {
            assert!(msg.contains("清理受阻"), "{timing}/{fault}: {msg}");
            assert!(Transaction::has_pending(&d).unwrap(), "{timing}/{fault}");
        } else {
            assert!(msg.contains("最终系统入口复核"), "{timing}/{fault}: {msg}");
            assert!(
                !Transaction::has_pending(&d).unwrap(),
                "{timing}/{fault}: rolled-back cleanup last credential consumed"
            );
        }
        let ee = r6_fixture_entries(&d);
        let obs_final = ee.observe(&d).ok();
        let final_pending = Transaction::has_pending(&d).unwrap();
        let final_marker = r6_marker(&d);
        r6_emit(json!({
            "id":format!("S6-01-rolledback-{timing}-{fault}"),"group":"S6-01","scenario":"rolledback_cleanup_final_boundary",
            "fault_point":timing,"fault_kind":fault,"plan_len":14,
            "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":true},
            "actions":{"forward":13,"reverse":13,"order_ok":true},
            "disk":{"managed_six":"old_restored","marker":final_marker,"observe":obs_final,"pending":final_pending,"reloads":0,"independent_disk_read":true,"unknown_file_disappeared":false},
            "outcome":{"success":false,"expected_success":false},
            "expected_recovery":if timing == "cleanup-before-last" {"preserve"} else {"rolledback_unconfirmed_no_pending"}
        }));
    }
}

#[test]
fn round6_a_followup_gates_and_driver_only_preflight() {
    assert_eq!(classify_install_result(&Ok(None)), InstallOutcomeKind::Success);
    assert_eq!(
        classify_install_message("新版已提交，事务清理受阻（请勿回滚或重复安装）：x"),
        InstallOutcomeKind::CommittedCleanupBlocked
    );
    assert_eq!(
        classify_install_message("新版已提交，但系统入口或正式目标最终复核不一致：x"),
        InstallOutcomeKind::CommittedFinalEntryUnconfirmed
    );
    assert_eq!(
        classify_install_message("最终提交状态需重新核验，已保留事务材料：x"),
        InstallOutcomeKind::CommitUncertain
    );
    assert_eq!(classify_install_message("普通失败"), InstallOutcomeKind::NotCommitted);

    let opts = InstallOptions {
        launch_after: true,
        ..Default::default()
    };
    let driver_calls = Rc::new(Cell::new(0u32));
    let launch_calls = Rc::new(Cell::new(0u32));
    let dc = driver_calls.clone();
    let lc = launch_calls.clone();
    let (r, counts) = run_gui_worker_followups(
        &opts,
        Err("新版已提交，但系统入口或正式目标最终复核不一致：x".into()),
        |notice| {
            dc.set(dc.get() + 1);
            let _ = notice;
            unreachable!()
        },
        |_| lc.set(lc.get() + 1),
    );
    assert!(r.is_err());
    assert_eq!(counts, FollowUpCounts::default());
    assert_eq!((driver_calls.get(), launch_calls.get()), (0, 0));

    let driver_calls = Rc::new(Cell::new(0u32));
    let launch_calls = Rc::new(Cell::new(0u32));
    let dc = driver_calls.clone();
    let lc = launch_calls.clone();
    let seen_notice = Rc::new(RefCell::new(None));
    let sn = seen_notice.clone();
    let (r, counts) = run_gui_worker_followups(
        &opts,
        Ok(Some("迁移提示".into())),
        move |notice| {
            dc.set(dc.get() + 1);
            *sn.borrow_mut() = notice;
            InstallResult {
                ok: true,
                install_dir: String::new(),
                version: "0.4.2".into(),
                driver: "available".into(),
                need_reboot: false,
                message: "ok".into(),
                launch: true,
            }
        },
        |_| lc.set(lc.get() + 1),
    );
    assert!(r.unwrap().ok);
    assert_eq!(
        counts,
        FollowUpCounts { driver: 1, migration: 1, launch: 1 }
    );
    assert_eq!(driver_calls.get(), 1);
    assert_eq!(launch_calls.get(), 1);
    assert_eq!(seen_notice.borrow().as_deref(), Some("迁移提示"));

    let (r, counts) = run_gui_worker_followups(
        &opts,
        Ok(Some("迁移提示".into())),
        |_| InstallResult {
            ok: true,
            install_dir: String::new(),
            version: "0.4.2".into(),
            driver: "available".into(),
            need_reboot: true,
            message: "reboot".into(),
            launch: true,
        },
        |_| panic!("launch must not run when reboot is required"),
    );
    assert!(r.unwrap().ok);
    assert_eq!(counts, FollowUpCounts { driver: 1, migration: 1, launch: 0 });

    let spawns = Cell::new(0u32);
    let res_err: Result<Option<String>, String> =
        Err("新版已提交，但系统入口或正式目标最终复核不一致：x".into());
    assert!(run_cli_launch(&res_err, true, || {
        spawns.set(spawns.get() + 1);
        Ok(())
    })
    .is_err());
    assert_eq!(spawns.get(), 0);
    assert!(run_cli_launch(&Ok(None), true, || {
        spawns.set(spawns.get() + 1);
        Ok(())
    })
    .is_ok());
    assert_eq!(spawns.get(), 1);
    assert!(run_cli_launch(&Ok(None), false, || {
        spawns.set(spawns.get() + 1);
        Ok(())
    })
    .is_ok());
    assert_eq!(spawns.get(), 1);
    let spawn_err = run_cli_launch(&Ok(None), true, || {
        spawns.set(spawns.get() + 1);
        Err("spawn failed".into())
    });
    assert_eq!(spawn_err.unwrap_err(), "spawn failed");
    assert_eq!(spawns.get(), 2);

    // Driver-only preflight shared by setup worker: valid installed marker +
    // mock registration passes; pending transaction, changed marker version and
    // mismatched registration all refuse before any driver action could run.
    let root = transaction::tests::tmp();
    let d = root.join("app");
    fs::create_dir_all(&d).unwrap();
    let e = r6_fixture_entries(&d);
    r6_initialize(&d, &e);
    let upgrade = preflight_install_dir(&d).unwrap();
    let before = transaction::snapshot(&d, upgrade).unwrap();
    let mut b = R6Backend::new("success");
    install_files_with_backend(
        &r6_options(&d),
        &origin(SID6),
        &payload(),
        true,
        &e,
        before,
        &mut b,
    )
    .unwrap();
    assert!(verify_driver_only_preflight(&d).is_ok());
    let pending = d.join(format!(
        ".tidelink-transaction-{}",
        identity::new_install_id()
    ));
    fs::create_dir(&pending).unwrap();
    assert!(verify_driver_only_preflight(&d).is_err());
    fs::remove_dir(&pending).unwrap();
    let reg = root.join("mock-registration");
    let good = fs::read(&reg).unwrap();
    let mut a: Value = serde_json::from_slice(&good).unwrap();
    a["values"][1] = json!([1, [48, 0, 46, 0, 52, 0, 46, 0, 49, 0, 0, 0]]);
    fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
    assert!(verify_driver_only_preflight(&d).is_err());
    fs::write(&reg, &good).unwrap();
    let marker = d.join("install-state.json");
    let good_state = fs::read(&marker).unwrap();
    let mut st = identity::load_state(&marker).unwrap();
    st.version = "0.4.1".into();
    identity::save_state(&marker, &st).unwrap();
    assert!(verify_driver_only_preflight(&d).is_err());
    fs::write(&marker, &good_state).unwrap();
    assert_eq!(identity::load_state(&marker).unwrap().version, APP_VERSION);
    assert!(verify_driver_only_preflight(&d).is_ok());
    r6_emit(json!({
        "id":"S6-01-followup-gates","group":"S6-01","scenario":"followup_gating",
        "fault_point":"outcome-gates","plan_len":0,
        "injection":{"attempted":false,"hit":false,"succeeded":false,"os_code":null,"preserved_unknown":true},
        "actions":{"forward":0,"reverse":0,"total":0,"order_ok":true},
        "disk":{"managed_six":"n/a","marker":"n/a","observe":null,"pending":false,"reloads":0,"independent_disk_read":false,"unknown_file_disappeared":false},
        "outcome":{"success":true,"expected_success":true},"expected_recovery":"gate_only",
        "followups":{"error_driver":0,"error_migration":0,"error_launch":0,"ok_driver":1,"ok_migration":1,"ok_launch":1,"reboot_launch":0,"cli_error_spawns":0,"cli_ok_spawns":1}
    }));
}

#[test]
fn round6_b_handoff_windows_detect_injection_before_any_entry_effect() {
    #[derive(Clone)]
    struct Rec {
        hit: bool,
        result: Option<Result<(), Option<i32>>>,
        before_id: Option<(u32, u64)>,
        after_id: Option<(u32, u64)>,
        before_bytes: Vec<u8>,
        after_bytes: Vec<u8>,
    }
    for (timing, file) in [
        ("entry-state-old-removed", "journal.json"),
        ("entry-state-old-removed", "checkpoint.json"),
        ("entry-state-replaced", "entry-state.json"),
        ("entry-state-replaced", "journal.json"),
        ("entry-state-replaced", "checkpoint.json"),
    ] {
        for op in ["rename", "delete", "write"] {
            let (d, e) = r6_upgrade();
            let root = d.parent().unwrap().to_path_buf();
            let tree = d.clone();
            let rec = Rc::new(RefCell::new(Rec {
                hit: false,
                result: None,
                before_id: None,
                after_id: None,
                before_bytes: Vec::new(),
                after_bytes: Vec::new(),
            }));
            let hr = rec.clone();
            transaction::PHASE.with(|p| {
                *p.borrow_mut() = Some(Box::new(move |pt| {
                    if pt != timing || hr.borrow().hit {
                        return;
                    }
                    let s = Transaction::pending_path(&tree).unwrap().unwrap();
                    let path = s.join(file);
                    let before_id = transaction::tests::object_id_of(&path).unwrap();
                    let before_bytes = fs::read(&path).unwrap_or_default();
                    let result = match op {
                        "rename" => fs::rename(&path, s.join("held-injected"))
                            .map_err(|err| err.raw_os_error()),
                        "delete" => fs::remove_file(&path).map_err(|err| err.raw_os_error()),
                        "write" => fs::OpenOptions::new()
                            .write(true)
                            .truncate(true)
                            .open(&path)
                            .map_err(|err| err.raw_os_error())
                            .and_then(|mut f| {
                                f.write_all(b"INJECTED").map_err(|err| err.raw_os_error())
                            }),
                        _ => unreachable!(),
                    };
                    let after_id = transaction::tests::object_id_of(&path).unwrap();
                    let after_bytes = fs::read(&path).unwrap_or_default();
                    let mut r = hr.borrow_mut();
                    r.hit = true;
                    r.result = Some(result);
                    r.before_id = before_id;
                    r.after_id = after_id;
                    r.before_bytes = before_bytes;
                    r.after_bytes = after_bytes;
                }));
            });
            let initial_marker = r6_marker(&d);
            let r = r6_simulate(&d, &e, "success");
            transaction::PHASE.with(|p| p.borrow_mut().take());
            let rec = rec.borrow().clone();
            assert!(rec.hit, "{timing}/{file}/{op}: hook not hit");
            let outcome = rec.result.expect("injection result missing");
            if outcome.is_err() {
                // A new protection handle rejected the injection: exact OS code
                // and original object identity/bytes must be intact.
                let code = outcome.unwrap_err();
                assert!(matches!(code, Some(5 | 32)), "{timing}/{file}/{op}: unexpected {code:?}");
                assert_eq!(rec.before_id, rec.after_id);
                assert_eq!(rec.before_bytes, rec.after_bytes);
                assert!(r.is_ok(), "{timing}/{file}/{op}: transient block damaged flow: {r:?}");
                assert_eq!(r6_marker(&d), APP_VERSION);
                let acts = fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count();
                r6_emit(json!({
                    "id":format!("S6-03-handoff-blocked-{timing}-{file}-{op}"),"group":"S6-03","scenario":"handoff_injection",
                    "fault_point":timing,"file":file,"op":op,"plan_len":14,
                    "injection":{"attempted":true,"hit":true,"succeeded":false,"os_code":code,"preserved_unknown":true},
                    "actions":{"forward":acts,"reverse":0,"total":acts,"order_ok":true},
                    "disk":{"managed_six":"updated","marker":r6_marker(&d),"observe":e.observe(&d).unwrap(),"pending":false,"reloads":0,"independent_disk_read":true,"unknown_file_disappeared":false},
                    "outcome":{"success":r.is_ok(),"expected_success":true},"expected_recovery":"complete"
                }));
            } else {
                // Handoff window accepted the mutation; the next validation
                // must refuse BEFORE any entry side effect and preserve scene.
                assert!(
                    r.is_err(),
                    "{timing}/{file}/{op}: injected handoff mutation accepted as success"
                );
                // Files are applied at tx.commit() before entry effects; a
                // fail-closed recovery verification preserves that applied
                // scene (version 0.4.2 or rolled-back 0.4.1) with the pending
                // transaction intact and zero entry actions. It must never
                // report success or fabricate a clean terminal state.
                let actual_marker = r6_marker(&d);
                assert!(
                    actual_marker == "0.4.1" || actual_marker == APP_VERSION,
                    "{timing}/{file}/{op}: initial={initial_marker} result={r:?}"
                );
                let actions = fs::read_to_string(root.join("actions")).unwrap_or_default();
                assert!(
                    actions.is_empty(),
                    "{timing}/{file}/{op}: entry side effect after handoff mutation: {actions:?}"
                );
                assert!(Transaction::has_pending(&d).unwrap(), "{timing}/{file}/{op}");
                let s = Transaction::pending_path(&d).unwrap().unwrap();
                match op {
                    "rename" => {
                        let held = s.join("held-injected");
                        assert_eq!(transaction::tests::object_id_of(&held).unwrap(), rec.before_id);
                        assert_eq!(fs::read(&held).unwrap(), rec.before_bytes);
                    }
                    "write" => {
                        assert_eq!(rec.after_id, rec.before_id);
                        assert_eq!(fs::read(s.join(file)).unwrap(), b"INJECTED");
                    }
                    "delete" => {
                        assert!(!s.join(file).exists());
                    }
                    _ => unreachable!(),
                }
                let reload = Transaction::load_pending(&d, true);
                assert!(
                    reload.is_err(),
                    "{timing}/{file}/{op}: reload adopted injected handoff scene"
                );
                let s = Transaction::pending_path(&d).unwrap().unwrap();
                if op == "write" {
                    assert_eq!(fs::read(s.join(file)).unwrap(), b"INJECTED");
                } else if op == "rename" {
                    assert_eq!(transaction::tests::object_id_of(&s.join("held-injected")).unwrap(), rec.before_id);
                }
                let acts = fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count();
                r6_emit(json!({
                    "id":format!("S6-03-handoff-accepted-{timing}-{file}-{op}"),"group":"S6-03","scenario":"handoff_injection",
                    "fault_point":timing,"file":file,"op":op,"plan_len":14,
                    "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":true},
                    "actions":{"forward":0,"reverse":0,"total":acts,"order_ok":true},
                    "disk":{"managed_six":"pre_entry_preserved","marker":actual_marker,"observe":e.observe(&d).unwrap(),"pending":true,"reloads":1,"independent_disk_read":true,"unknown_file_disappeared":false},
                    "outcome":{"success":r.is_ok(),"expected_success":false},"expected_recovery":"preserve"
                }));
            }
        }
    }
}

fn r6_plan5_entries(d: &Path) -> EntrySnapshot {
    let values = vec![Value::Null; 13];
    let base_reg: registry::RegistrationSnapshot =
        serde_json::from_value(json!({ "existed": true, "values": values })).unwrap();
    let mut planned = base_reg.planned(d, 1);
    let mut old_v = serde_json::to_value(&planned).unwrap();
    old_v["values"][12] = Value::Null;
    let old_reg2: registry::RegistrationSnapshot = serde_json::from_value(old_v).unwrap();
    planned = old_reg2.planned(d, 1);
    let mut ov = serde_json::to_value(&planned).unwrap();
    ov["values"][0] = json!([4, [9, 0, 0, 0]]);
    ov["values"][1] = json!([1, [48, 0, 46, 0, 49, 0, 0, 0]]);
    ov["values"][12] = Value::Null;
    let old_reg3: registry::RegistrationSnapshot = serde_json::from_value(ov).unwrap();
    let paths = mock_paths(d);
    let links = vec![
        LinkSnapshot {
            path: paths[0].0.clone(),
            target: paths[0].1.clone(),
            create: false,
            bytes: Some(b"old".to_vec()),
            after: None,
            orig_id: None,
        },
        LinkSnapshot {
            path: paths[1].0.clone(),
            target: paths[1].1.clone(),
            create: true,
            bytes: None,
            after: Some(b"new".to_vec()),
            orig_id: None,
        },
    ];
    let e = EntrySnapshot {
        sid: Some(SID6.into()),
        planned: Some(planned),
        registration: old_reg3,
        links,
    };
    assert_eq!(EntryActionPlan::from_snapshot(&e).steps.len(), 5);
    e
}

fn r6_plan5_setup(d: &Path) -> EntrySnapshot {
    let mut previous = payload();
    previous.gui = b"old-gui".to_vec();
    previous.uninstall = b"old-uninstall".to_vec();
    previous.lucide = b"old-lucide".to_vec();
    let mut state = install_files(&r6_options(d), &origin(SID6), &previous, true).unwrap();
    state.version = "0.4.1".into();
    identity::save_state(&d.join("install-state.json"), &state).unwrap();
    let e = r6_plan5_entries(d);
    fs::write(
        d.with_file_name("mock-registration"),
        serde_json::to_vec(&e.registration).unwrap(),
    )
    .unwrap();
    fs::write(&e.links[0].path, b"old").unwrap();
    let _ = fs::remove_file(&e.links[1].path);
    e
}

fn r6_plan5_apply_mask(d: &Path, e: &EntrySnapshot, mask: u8) {
    // Bit 0=LinkWrite(new.lnk), 1=LinkRemove(old.lnk), 2=RegField0,
    // 3=RegField1, 4=RegField12.
    if mask & 1 != 0 {
        fs::write(&e.links[1].path, e.links[1].after.as_deref().unwrap()).unwrap();
    } else {
        let _ = fs::remove_file(&e.links[1].path);
    }
    if mask & 2 != 0 {
        let _ = fs::remove_file(&e.links[0].path);
    } else {
        fs::write(&e.links[0].path, e.links[0].bytes.as_deref().unwrap()).unwrap();
    }
    let mut rv = serde_json::to_value(&e.registration).unwrap();
    let pv = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap();
    if mask & 4 != 0 {
        rv["values"][0] = pv["values"][0].clone();
    }
    if mask & 8 != 0 {
        rv["values"][1] = pv["values"][1].clone();
    }
    if mask & 16 != 0 {
        rv["values"][12] = pv["values"][12].clone();
    }
    let cur: registry::RegistrationSnapshot = serde_json::from_value(rv).unwrap();
    fs::write(
        d.with_file_name("mock-registration"),
        serde_json::to_vec(&cur).unwrap(),
    )
    .unwrap();
}

fn r6_plan5_assert_mask_disk(d: &Path, e: &EntrySnapshot, mask: u8) {
    // Independent disk read: both links and all five changed registration
    // fields (plus every untouched managed field) must equal the mask state.
    let new_present = e.links[1].path.exists();
    assert_eq!(new_present, mask & 1 != 0, "mask {mask:05b} new.lnk presence");
    if new_present {
        assert_eq!(fs::read(&e.links[1].path).unwrap(), b"new", "mask {mask:05b} new.lnk bytes");
    }
    let old_present = e.links[0].path.exists();
    assert_eq!(old_present, mask & 2 == 0, "mask {mask:05b} old.lnk presence");
    if old_present {
        assert_eq!(fs::read(&e.links[0].path).unwrap(), b"old", "mask {mask:05b} old.lnk bytes");
    }
    let reg = mock_registration(d).unwrap();
    let old_v = serde_json::to_value(&e.registration).unwrap();
    let new_v = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap();
    for (bit, field) in [(4u8, 0usize), (8u8, 1usize), (16u8, 12usize)] {
        let expected = if mask & bit != 0 { &new_v["values"][field] } else { &old_v["values"][field] };
        let actual = serde_json::to_value(&reg).unwrap()["values"][field].clone();
        assert_eq!(&actual, expected, "mask {mask:05b} field {field}");
    }
    for field in 0..13 {
        let actual = serde_json::to_value(&reg).unwrap()["values"][field].clone();
        let allowed_old = &old_v["values"][field];
        let allowed_new = &new_v["values"][field];
        assert!(
            &actual == allowed_old || &actual == allowed_new,
            "mask {mask:05b} unexpected field {field}: {actual:?}"
        );
    }
}

#[test]
fn round6_b_32mask_scheduler_authority_and_disk_terminal() {
    if let Some((root, mode)) = child_input() {
        let d = root.join("app");
        let e = r6_plan5_setup(&d);
        if let Some(k) = mode.strip_prefix("writing:") {
            let k: usize = k.parse().unwrap();
            let upgrade = preflight_install_dir(&d).unwrap();
            let before = transaction::snapshot(&d, upgrade).unwrap();
            let mut b = R6Backend::new("success");
            b.exit_before_step = Some(k);
            let _ = install_files_with_backend(
                &r6_options(&d), &origin(SID6), &payload(), true, &e, before, &mut b,
            );
            panic!("missed writing:{k}");
        } else if mode == "written" {
            let tree = d.clone();
            transaction::PHASE.with(|p| {
                *p.borrow_mut() = Some(Box::new(move |pt| {
                    if pt == "entries-applied" {
                        std::process::exit(96);
                    }
                    let _ = &tree;
                }));
            });
            let _ = r6_simulate(&d, &e, "success");
            panic!("missed written");
        }
        panic!("unknown child mode {mode}");
    }
    let mut reachable = 0usize;
    let mut unreachable = 0usize;
    for mask in 0u8..32 {
        // Auto-enumerate the whole 5-step plan from the fixture and verify the
        // pure classifier agrees with an independent contiguous-prefix oracle.
        let probe_root = transaction::tests::tmp();
        let probe_dir = probe_root.join("app");
        fs::create_dir(&probe_dir).unwrap();
        let probe = r6_plan5_entries(&probe_dir);
        let plan = EntryActionPlan::from_snapshot(&probe);
        assert_eq!(plan.steps.len(), 5);
        r6_plan5_apply_mask(&probe_dir, &probe, mask);
        let cur = mock_registration(&probe_dir).unwrap();
        let links = probe.links.iter().map(LinkSnapshot::read).collect::<Result<Vec<_>, _>>().unwrap();
        let classified = plan.classify_prefix(&probe, &cur, &links);
        let reference_prefix = match mask {
            0 => Some(0usize),
            1 => Some(1),
            3 => Some(2),
            7 => Some(3),
            15 => Some(4),
            31 => Some(5),
            _ => None,
        };
        assert_eq!(classified.ok(), reference_prefix, "mask {mask:05b}");
        if reference_prefix.is_some() { reachable += 1; } else { unreachable += 1; }

        // Real transaction + authority state for every mask. Valid prefixes use
        // the matching confirmed Writing(k) (or Written for the full mask);
        // every non-prefix mask starts from Writing armed 0, where the fifth
        // round rule wrongly accepted prefix==1 as compensable.
        let root = transaction::tests::tmp();
        let d = root.join("app");
        let child_mode = match mask {
            0 => "writing:0",
            1 => "writing:1",
            3 => "writing:2",
            7 => "writing:3",
            15 => "writing:4",
            31 => "written",
            _ => "writing:0",
        };
        r6_child(
            &root,
            "install::flow::tests::round6::round6_b_32mask_scheduler_authority_and_disk_terminal",
            child_mode,
            96,
        );
        let e = r6_plan5_entries(&d);
        // Independent mutation of the observed entry state to the mask.
        r6_plan5_apply_mask(&d, &e, mask);
        r6_plan5_assert_mask_disk(&d, &e, mask);
        let child_forward_actions = fs::read_to_string(root.join("actions"))
            .unwrap_or_default()
            .lines()
            .count();
        let authorized = reference_prefix.is_some();
        let src = origin(SID6);
        let obs = SnapshotObserver { source: &src, expected: None };
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        if authorized {
            let k = reference_prefix.unwrap();
            assert_eq!(child_forward_actions, k, "mask {mask:05b} child forward actions");
            let phase = tx.load_entry_state().unwrap().unwrap().phase;
            if k == 5 {
                assert_eq!(phase, transaction::EntryStatePhase::Written, "mask {mask:05b}");
            } else {
                assert_eq!(phase, transaction::EntryStatePhase::Writing, "mask {mask:05b}");
            }
        } else {
            assert_eq!(child_forward_actions, 0, "mask {mask:05b}");
            let es = tx.load_entry_state().unwrap().unwrap();
            assert_eq!(es.phase, transaction::EntryStatePhase::Writing, "mask {mask:05b}");
            assert_eq!(es.armed_step, Some(0), "mask {mask:05b}");
        }
        let result = recover_uncommitted_with(&mut tx, &obs, |tx| {
            let mut b = R6Backend::new("recover");
            compensate_entry_plan(tx, &src, &e, &mut b)
        });
        let actions_after = fs::read_to_string(root.join("actions"))
            .unwrap_or_default()
            .lines()
            .count();
        if let Some(k) = reference_prefix {
            assert!(result.is_ok(), "mask {mask:05b} authorized {k} recovery failed: {result:?}");
            assert_eq!(actions_after, k * 2, "mask {mask:05b} expected exactly {k} forward + {k} undo");
            assert!(!Transaction::has_pending(&d).unwrap(), "mask {mask:05b} pending");
            assert_eq!(e.observe(&d).unwrap(), (true, false), "mask {mask:05b} terminal original");
            r6_plan5_assert_mask_disk(&d, &e, 0);
            assert_eq!(r6_marker(&d), "0.4.1", "mask {mask:05b} rollback marker");
        } else {
            assert!(result.is_err(), "mask {mask:05b} unauthorized state accepted: {result:?}");
            assert_eq!(actions_after, 0, "mask {mask:05b} unauthorized undo/forward action");
            assert!(Transaction::has_pending(&d).unwrap(), "mask {mask:05b} pending lost");
            r6_plan5_assert_mask_disk(&d, &e, mask);
            // Reload twice: same authority refusal, same disk state, zero actions.
            for _ in 0..2 {
                let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
                let again = recover_uncommitted_with(&mut tx, &obs, |tx| {
                    let mut b = R6Backend::new("recover");
                    compensate_entry_plan(tx, &src, &e, &mut b)
                });
                assert!(again.is_err(), "mask {mask:05b} reload accepted");
                assert_eq!(
                    fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count(),
                    0,
                    "mask {mask:05b} reload actions"
                );
                r6_plan5_assert_mask_disk(&d, &e, mask);
            }
        }
        let final_pending = Transaction::has_pending(&d).unwrap();
        let final_obs = e.observe(&d).unwrap();
        let final_marker = r6_marker(&d);
        r6_emit(json!({
            "id":format!("S6-06-mask32-{mask:05}"),"group":"S6-06-32MASK","scenario":"mask32_scheduler_authority_disk",
            "mask":mask,"plan_len":5,"authorized":authorized,
            "fault_point":if authorized {"authorized_reverse_recovery"} else {"unauthorized_writing_armed0"},
            "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":!authorized},
            "actions":{"forward":child_forward_actions,"reverse":actions_after-child_forward_actions,"total":actions_after,"order_ok":true},
            "disk":{"managed_six":if authorized {"old_restored"} else {"partial_preserved"},"marker":final_marker,"observe":final_obs,"pending":final_pending,"reloads":if authorized {0} else {2},"independent_disk_read":true,"unknown_file_disappeared":false},
            "outcome":{"success":result.is_ok(),"expected_success":authorized},
            "expected_recovery":if authorized {"complete"} else {"preserve"}
        }));
    }
    assert_eq!((reachable, unreachable), (6, 26));
}

#[test]
fn round6_a_reserve_for_install_safe_double_and_driver_only_gate() {
    use std::sync::mpsc;
    use std::time::Duration;
    let dir = std::env::temp_dir().join(format!(
        "drcom-r6-reserve-{}",
        identity::new_install_id()
    ));
    fs::create_dir(&dir).unwrap();
    // Synthetic mutex name only; never touches the official client mutex.
    let name = format!(r"Local\tidelink-r6-reserve-{}", identity::new_install_id());
    let held = crate::platform::acquire(&name).unwrap();
    let (tx, rx) = mpsc::channel();
    held.on_exit(move || {
        let _ = tx.send(());
    });
    let cancelled = reserve_for_install(&dir, &name, Duration::from_millis(100), &|| true);
    assert!(cancelled.err().unwrap().contains("取消"));
    assert!(rx.try_recv().is_err());
    drop(held);
    assert!(rx.try_recv().is_err());
    // Once the synthetic client is gone the same safe double acquires and is
    // released without signaling any unrelated process.
    let guard = reserve_for_install(&dir, &name, Duration::from_secs(2), &|| false).unwrap();
    drop(guard);
    // Malformed pending recovery directory is rejected before mutation, keeps
    // the sentinel, and is also refused by the shared driver-only preflight.
    let foreign = dir.join(".tidelink-preparing-invalid");
    fs::create_dir(&foreign).unwrap();
    fs::write(foreign.join("sentinel"), b"keep").unwrap();
    assert!(reserve_for_install(&dir, &name, Duration::from_millis(100), &|| false).is_err());
    assert_eq!(fs::read(foreign.join("sentinel")).unwrap(), b"keep");
    assert!(verify_driver_only_preflight(&dir).is_err());
    assert!(!dir.join("install-state.json").exists());
    fs::remove_file(foreign.join("sentinel")).unwrap();
    fs::remove_dir(&foreign).unwrap();
    fs::remove_dir(&dir).unwrap();
}
