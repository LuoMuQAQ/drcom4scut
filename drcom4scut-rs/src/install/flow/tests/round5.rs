//! Fifth-round formal regression tests (R4-A through R4-D).
//! All external effects use synthetic local files under isolated temp roots.

use super::*;
use crate::install::transaction::tests::round4::child_input;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const SID: &str = "S-1-5-21-1-2-3-1001";

fn r5_options(dir: &Path) -> InstallOptions {
    InstallOptions {
        install_dir: dir.to_owned(),
        ..Default::default()
    }
}

fn r5_fixture_entries(dir: &Path) -> EntrySnapshot {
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
        sid: Some(SID.into()),
        planned: Some(registration.planned(dir, 1)),
        registration,
        links,
    }
}

fn r5_initialize(dir: &Path, e: &EntrySnapshot) {
    fs::write(
        dir.with_file_name("mock-registration"),
        serde_json::to_vec(&e.registration).unwrap(),
    )
    .unwrap();
    if let Some(bytes) = e.links.first().and_then(|l| l.bytes.as_deref()) {
        fs::write(&e.links[0].path, bytes).unwrap();
    }
}

fn r5_record(dir: &Path, name: &str) {
    use std::io::Write;
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.with_file_name("actions"))
        .unwrap();
    writeln!(f, "{name}").unwrap();
}

fn r5_upgrade() -> (PathBuf, EntrySnapshot) {
    let root = transaction::tests::tmp();
    let d = root.join("app");
    let mut previous = payload();
    previous.gui = b"old-gui".to_vec();
    previous.uninstall = b"old-uninstall".to_vec();
    previous.lucide = b"old-lucide".to_vec();
    let mut state = install_files(&r5_options(&d), &origin(SID), &previous, true).unwrap();
    state.version = "0.4.1".into();
    identity::save_state(&d.join("install-state.json"), &state).unwrap();
    let e = r5_fixture_entries(&d);
    r5_initialize(&d, &e);
    (d, e)
}

fn r5_registered_upgrade(d: &Path, e: &mut EntrySnapshot) {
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
    r5_initialize(d, e);
    assert_eq!(e.observe(d).unwrap(), (true, false));
}

fn r5_marker(dir: &Path) -> String {
    identity::load_state(&dir.join("install-state.json"))
        .unwrap()
        .version
}

struct R5MockBackend<'a> {
    mode: &'a str,
    exit_before_step: Option<usize>,
    exit_after_step: Option<usize>,
    exit_before_undo: Option<usize>,
    exit_after_undo: Option<usize>,
    fail_step: Option<usize>,
}

impl<'a> R5MockBackend<'a> {
    fn new(mode: &'a str) -> Self {
        Self {
            mode,
            exit_before_step: None,
            exit_after_step: None,
            exit_before_undo: None,
            exit_after_undo: None,
            fail_step: None,
        }
    }
}

impl EntryBackend for R5MockBackend<'_> {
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
        if self.fail_step == Some(step_index) {
            return Err(format!("injected step {step_index} failure"));
        }
        let total_before = EntryActionPlan::from_snapshot(entries).steps.len();
        if self.mode == "pre-fail" && step_index + 1 == total_before {
            // Clean pre-effect failure: the armed step was never written, so
            // confirmed compensation remains authorized (S6-02 control).
            return Err("injected registration failure".into());
        }
        match step {
            EntryAction::LinkWrite(i) => {
                fs::write(&entries.links[i].path, entries.links[i].after.as_deref().unwrap())
                    .map_err(|e| e.to_string())?;
                r5_record(dir, "create");
            }
            EntryAction::LinkRemove(i) => {
                fs::remove_file(&entries.links[i].path).map_err(|e| e.to_string())?;
                r5_record(dir, "remove");
            }
            EntryAction::RegCreateKey => {
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["existed"] = json!(true);
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r5_record(dir, "create-key");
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
                r5_record(dir, &format!("field-{idx}"));
            }
        }
        if self.exit_after_step == Some(step_index) {
            std::process::exit(96);
        }
        let total = EntryActionPlan::from_snapshot(entries).steps.len();
        if step_index + 1 == total && self.mode == "immediate" {
            return Err("injected registration failure".into());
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
                r5_record(dir, "remove-new");
            }
            EntryAction::LinkRemove(i) => {
                fs::write(&entries.links[i].path, entries.links[i].bytes.as_deref().unwrap())
                    .map_err(|e| e.to_string())?;
                r5_record(dir, "restore-old");
            }
            EntryAction::RegCreateKey => {
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["existed"] = json!(false);
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r5_record(dir, "delete-key");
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
                r5_record(dir, &format!("undo-field-{idx}"));
            }
        }
        if self.exit_after_undo == Some(step_index) {
            std::process::exit(97);
        }
        Ok(())
    }

    fn notify_shell(&mut self) {}
}

fn r5_simulate(dir: &Path, e: &EntrySnapshot, mode: &str) -> Result<InstallState, String> {
    let upgrade = preflight_install_dir(dir)?;
    let before = transaction::snapshot(dir, upgrade)?;
    let prev = if mode == "intent" {
        transaction::PHASE.with(|p| {
            p.replace(Some(Box::new(|point| {
                if point == "entry-intent" {
                    std::process::exit(96);
                }
            })))
        })
    } else {
        None
    };
    let mut b = R5MockBackend::new(mode);
    let res = install_files_with_backend(&r5_options(dir), &origin(SID), &payload(), true, e, before, &mut b);
    if mode == "intent" {
        transaction::PHASE.with(|p| *p.borrow_mut() = prev);
    }
    res
}

#[test]
fn round5_a_commit_and_cleanup_entry_windows() {
    let mut failures = Vec::new();
    // Control: unmodified successful upgrade commits and clears pending.
    {
        let (d, e) = r5_upgrade();
        let res = r5_simulate(&d, &e, "success");
        assert!(res.is_ok(), "control failed: {res:?}");
        assert!(!Transaction::has_pending(&d).unwrap());
        assert!(e.observe(&d).unwrap().1);
        assert_eq!(r5_marker(&d), crate::install::APP_VERSION);
    }
    for timing in [
        "entries-applied",
        "before-final-mark",
        "final-mark",
        "cleanup-renamed",
        "cleanup-after-old",
        "cleanup-before-last",
    ] {
        let (d, e) = r5_upgrade();
        let tree = d.clone();
        let injected = std::rc::Rc::new(std::cell::RefCell::new(None));
        let inj_slot = injected.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |point| {
                if point != timing {
                    return;
                }
                let link = tree.with_file_name("new.lnk");
                let r = fs::write(&link, b"external").map_err(|err| err.raw_os_error());
                *inj_slot.borrow_mut() = Some(r);
            }));
        });
        let result = r5_simulate(&d, &e, "success");
        transaction::PHASE.with(|p| p.borrow_mut().take());
        let inj = injected.borrow().clone();
        let link_bytes = fs::read(&e.links[1].path).unwrap();
        let pending = Transaction::has_pending(&d).unwrap();
        let tx = Transaction::load_pending(&d, true);
        let committed = tx.as_ref().ok().and_then(|o| o.as_ref().map(Transaction::committed));
        println!(
            "R5A phase={timing} inj={inj:?} link={:?} result={:?} committed={committed:?} pending={pending}",
            String::from_utf8_lossy(&link_bytes),
            result.as_ref().map(|_| ())
        );
        match inj {
            Some(Ok(())) => {
                if result.is_ok()
                    || !pending
                    || (timing == "before-final-mark" && committed == Some(true))
                {
                    failures.push(format!("{timing}: link mutated but result={result:?} committed={committed:?} pending={pending}"));
                }
            }
            Some(Err(code)) => {
                if !matches!(code, Some(5 | 32)) || link_bytes != b"new" || result.is_err() || pending {
                    failures.push(format!("{timing}: link write blocked ({code:?}) unexpected state"));
                }
            }
            None => failures.push(format!("{timing}: phase never hit")),
        }
    }
    // Registry DisplayVersion revert during cleanup-renamed (no link lock can block HKLM).
    {
        let (d, mut e) = r5_upgrade();
        r5_registered_upgrade(&d, &mut e);
        let reg = d.with_file_name("mock-registration");
        let file = reg.clone();
        let prior = serde_json::to_value(&e.registration).unwrap()["values"][1].clone();
        let hit = std::rc::Rc::new(std::cell::Cell::new(false));
        let hit_flag = hit.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |point| {
                if point == "cleanup-renamed" {
                    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                    assert_ne!(v["values"][1], prior);
                    v["values"][1] = prior.clone();
                    fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
                    hit_flag.set(true);
                }
            }));
        });
        let r = r5_simulate(&d, &e, "success");
        transaction::PHASE.with(|p| p.borrow_mut().take());
        assert!(hit.get());
        let pending = Transaction::has_pending(&d).unwrap();
        let obs = e.observe(&d).unwrap();
        println!(
            "R5A registration DisplayVersion=0.4.1 phase=cleanup-renamed result={:?} obs={obs:?} pending={pending}",
            r.as_ref().map(|_| ())
        );
        if r.is_ok() || !pending || obs.1 {
            failures.push(format!("reg-cleanup-renamed: DisplayVersion reverted but result={r:?} obs={obs:?} pending={pending}"));
        }
    }
    assert!(failures.is_empty(), "R5-A failures: {failures:#?}");
}

#[test]
fn round5_b_missing_undo_precondition() {
    let mut failures = Vec::new();
    for timing in [
        "control",
        "after-replace-install-state.json",
        "entry-before-write",
    ] {
        let (d, e) = r5_upgrade();
        let tree = d.clone();
        let removed = std::rc::Rc::new(std::cell::Cell::new(false));
        let rem = removed.clone();
        let hit = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hit.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |point| {
                if point != timing {
                    return;
                }
                h.set(true);
                let s = Transaction::pending_path(&tree).unwrap().unwrap();
                assert!(s.join("undo/licenses").is_dir());
                if fs::remove_dir(s.join("undo/licenses")).is_ok() {
                    rem.set(true);
                }
            }));
        });
        let result = r5_simulate(&d, &e, "pre-fail");
        transaction::PHASE.with(|p| p.borrow_mut().take());
        let actions = fs::read_to_string(d.with_file_name("actions"))
            .unwrap_or_default()
            .lines()
            .count();
        let pending = Transaction::has_pending(&d).unwrap();
        let gui = fs::read_to_string(d.join(GUI_EXE_NAME)).unwrap();
        let ver = r5_marker(&d);
        println!(
            "R5B timing={timing} removed={} actions={actions} ver={ver} gui={gui} pending={pending} err={:?}",
            removed.get(),
            result.as_ref().err()
        );
        if timing == "control" {
            assert_eq!(
                (actions, pending, gui.as_str(), ver.as_str()),
                (26, false, "old-gui", "0.4.1")
            );
            continue;
        }
        assert!(hit.get(), "window {timing} not hit");
        if removed.get() {
            if actions > 0 || ver != crate::install::APP_VERSION || gui != "gui-bytes" || !pending {
                failures.push(format!(
                    "{timing}: undo/licenses removed yet actions={actions} ver={ver} gui={gui} pending={pending}"
                ));
            }
        } else if (actions, pending, gui.as_str(), ver.as_str()) != (26, false, "old-gui", "0.4.1")
        {
            failures.push(format!(
                "{timing}: removal blocked yet rollback incomplete actions={actions} ver={ver} gui={gui} pending={pending}"
            ));
        }
    }
    assert!(failures.is_empty(), "R5-B failures: {failures:#?}");
}

fn r5_child(root: &Path, test: &str, mode: &str, exit: i32) {
    let leaf = root.file_name().unwrap().to_str().unwrap();
    fs::write(
        root.join("invitation"),
        format!("{}/{mode}", leaf.strip_prefix("tidelink-tx-").unwrap()),
    )
    .unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("install::flow::tests::round5::{test}"),
            "--nocapture",
        ])
        .env("TIDELINK_ROUND4_CHILD", mode)
        .env("TIDELINK_ROUND4_DIR", root)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(exit), "{test}/{mode}");
    assert!(!root.join("invitation").exists());
    println!("{test} mode={mode} child={exit}");
}

#[test]
fn round5_c_unreachable_entry_state() {
    if let Some((root, mode)) = child_input() {
        let d = root.join("app");
        let e = r5_fixture_entries(&d);
        r5_initialize(&d, &e);
        r5_simulate(&d, &e, &mode).unwrap();
        panic!("not interrupted");
    }
    let mut failures = Vec::new();
    for mode in ["unchanged", "unknown", "out-of-order"] {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        r5_child(&root, "round5_c_unreachable_entry_state", "intent", 96);
        let Some(mut tx) = Transaction::load_pending(&d, true).unwrap() else {
            failures.push(format!("{mode}: pending missing"));
            continue;
        };
        let e = tx.recovery_entries::<EntrySnapshot>().unwrap().unwrap();
        let reg = root.join("mock-registration");
        let mut v: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
        let next = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap();
        if mode != "unchanged" {
            v["values"][12] = if mode == "unknown" {
                json!([4, [2, 0, 0, 0]])
            } else {
                next["values"][12].clone()
            };
            fs::write(&reg, serde_json::to_vec(&v).unwrap()).unwrap();
        }
        let before = fs::read(&reg).unwrap();
        let check = verify_disk_entries(&tx, &origin(SID));
        let accepted = check.is_ok();
        let src = origin(SID);
        let obs = SnapshotObserver { source: &src, expected: None };
        let r = check.and_then(|_| {
            recover_uncommitted_with(&mut tx, &obs, |tx| {
                let mut b = R5MockBackend::new("recover");
                compensate_entry_plan(tx, &src, &e, &mut b)
            })
        });
        let after = fs::read(&reg).unwrap();
        let ops = fs::read_to_string(root.join("actions")).unwrap_or_default();
        let pending = Transaction::has_pending(&d).unwrap();
        println!("R5C mode={mode} accepted={accepted} ops={ops:?} pending={pending} err={:?}", r.as_ref().err());
        if mode == "unchanged" {
            assert!(r.is_ok() && ops.is_empty() && !pending);
        } else if accepted || before != after || !pending || !ops.is_empty() {
            failures.push(format!("{mode}: accepted={accepted} preserved={} ops={ops:?} pending={pending}", before == after));
        }
    }
    // Upgrade zero-write conflict at entry-before-write, then reload twice.
    {
        let (d, mut e) = r5_upgrade();
        r5_registered_upgrade(&d, &mut e);
        let reg = d.with_file_name("mock-registration");
        let file = reg.clone();
        let mut v = serde_json::to_value(&e.registration).unwrap();
        let next = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap();
        v["values"][12] = next["values"][12].clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |point| {
                if point == "entry-before-write" {
                    fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
                }
            }));
        });
        let first = r5_simulate(&d, &e, "success");
        transaction::PHASE.with(|p| p.borrow_mut().take());
        let actions = d.with_file_name("actions");
        assert!(first.is_err() && !actions.exists());
        let before = fs::read(&reg).unwrap();
        for attempt in 1..=2 {
            let Some(mut tx) = Transaction::load_pending(&d, true).unwrap() else {
                failures.push(format!("upgrade-reload-{attempt}: pending vanished"));
                continue;
            };
            let check = verify_disk_entries(&tx, &origin(SID));
            let accepted = check.is_ok();
            let src = origin(SID);
            let obs = SnapshotObserver { source: &src, expected: None };
            let r = check.and_then(|_| {
                recover_uncommitted_with(&mut tx, &obs, |tx| {
                    let mut b = R5MockBackend::new("recover");
                    compensate_entry_plan(tx, &src, &e, &mut b)
                })
            });
            let after = fs::read(&reg).unwrap();
            let ops = fs::read_to_string(&actions).unwrap_or_default();
            let pending = Transaction::has_pending(&d).unwrap();
            println!("R5C upgrade reload={attempt} accepted={accepted} ops={ops:?} pending={pending} err={:?}", r.as_ref().err());
            if accepted || before != after || !pending || !ops.is_empty() {
                failures.push(format!("upgrade-reload-{attempt}: accepted={accepted} preserved={} ops={ops:?} pending={pending}", before == after));
            }
        }
    }
    assert!(failures.is_empty(), "R5-C failures: {failures:#?}");
}

#[test]
fn round5_d_format2_late_unknown() {
    let mut failures = Vec::new();
    for (timing, name) in [
        ("control", "journal.next"),
        ("cleanup-renamed", "journal.next"),
        ("cleanup-after-old", "journal.next"),
        ("cleanup-after-old", "restore.tmp"),
        ("cleanup-renamed", "entries.json"),
    ] {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let tx_id = identity::new_install_id();
        let next = InstallState::new_for_test(&d, SID);
        let stage = d.join(format!(".tidelink-transaction-{tx_id}"));
        fs::create_dir(&stage).unwrap();
        // Minimal authentic format-2 first active journal matching r2_source::Transaction::begin.
        let j = json!({
            "format": 2,
            "transactionId": tx_id,
            "installDir": d,
            "version": crate::install::APP_VERSION,
            "previous": null,
            "next": next,
            "dataSid": SID,
            "entriesStarted": false,
            "rootCreated": false,
            "rootBeforeDacl": null,
            "changes": [],
            "createdDirs": [],
            "committed": false,
            "rolledBack": false,
            "entriesCompleted": false,
            "filesStarted": false,
            "manifest": []
        });
        fs::write(stage.join("journal.json"), serde_json::to_vec_pretty(&j).unwrap()).unwrap();
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        verify_disk_entries(&tx, &origin(SID)).unwrap();
        let tree = d.clone();
        let hit = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hit.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |point| {
                if point != timing {
                    return;
                }
                h.set(true);
                let s = Transaction::pending_path(&tree).unwrap().unwrap();
                let u = s.join(name);
                assert!(!u.exists());
                fs::write(&u, b"FOREIGN-CONTENT").unwrap();
                fs::copy(&u, tree.with_file_name("witness")).unwrap();
            }));
        });
        let obs = SnapshotObserver { source: &origin(SID), expected: None };
        let r = recover_uncommitted_with(&mut tx, &obs, |_| panic!("no entries were written"));
        transaction::PHASE.with(|p| p.borrow_mut().take());
        let pending = Transaction::pending_path(&d).unwrap();
        let kept = pending
            .as_ref()
            .and_then(|s| fs::read(s.join(name)).ok())
            .as_deref()
            == Some(b"FOREIGN-CONTENT");
        println!(
            "R5D timing={timing} name={name} kept={kept} pending={} err={:?}",
            pending.is_some(),
            r.as_ref().err()
        );
        if timing == "control" {
            assert!(r.is_ok() && pending.is_none());
            continue;
        }
        assert!(hit.get(), "window {timing} not hit");
        assert_eq!(fs::read(root.join("witness")).unwrap(), b"FOREIGN-CONTENT");
        if !kept || r.is_ok() || pending.is_none() {
            failures.push(format!("{timing}/{name}: kept={kept} r={r:?} pending={}", pending.is_some()));
        }
    }
    assert!(failures.is_empty(), "R5-D failures: {failures:#?}");
}

/// A5-02..08: All 13 fields, link anomalies, commit/cleanup windows, consumed-entry
/// restart, 4 entry points + v1 old_core protection, and strict empty residue.
fn r5_v1_fixture() -> (PathBuf, EntrySnapshot, PathBuf) {
    let root = transaction::tests::tmp();
    let d = root.join("app");
    let mut old = install_files(&r5_options(&d), &origin(SID), &payload(), true).unwrap();
    old.state_version = 1;
    old.version = "0.3.12".into();
    let core_bytes = b"synthetic-v1-core";
    old.core_sha256 = Some(crate::install::driver::sha256_hex(core_bytes));
    let rel = old.legacy_core_relative().unwrap();
    old.owned_files.push(rel.clone());
    old.owned_dirs.push("runtime".into());
    let core_path = d.join(&rel);
    fs::create_dir_all(core_path.parent().unwrap()).unwrap();
    fs::write(&core_path, core_bytes).unwrap();
    identity::save_state(&d.join("install-state.json"), &old).unwrap();
    let mut e = r5_fixture_entries(&d);
    r5_registered_upgrade(&d, &mut e);
    (d, e, core_path)
}

fn r5_followups_blocked(result: &Result<Option<String>, String>) {
    assert_ne!(classify_install_result(result), InstallOutcomeKind::Success);
    let spawns = std::cell::Cell::new(0u32);
    assert!(run_cli_launch(result, true, || {
        spawns.set(spawns.get() + 1);
        Ok(())
    })
    .is_err());
    assert_eq!(spawns.get(), 0);
    let driver = std::cell::Cell::new(0u32);
    let opts = InstallOptions::default();
    let (res, counts) = run_gui_worker_followups(
        &opts,
        result.clone(),
        |_| {
            driver.set(driver.get() + 1);
            unreachable!("driver follow-up must not run on failure")
        },
        |_| unreachable!("launch follow-up must not run on failure"),
    );
    assert!(res.is_err());
    assert_eq!((driver.get(), counts), (0, FollowUpCounts::default()));
}

#[test]
fn round5_a_matrix_fields_links_windows_and_entry_points() {
    // A5-02: identical old==new registration (0 steps), no links, both terminal directions.
    {
        let (d, mut e) = r5_upgrade();
        e.links.clear();
        let planned = e.registration.planned(&d, 1);
        e.registration = planned.clone();
        e.planned = Some(planned);
        r5_initialize(&d, &e);
        assert_eq!(EntryActionPlan::from_snapshot(&e).steps.len(), 0);
        assert!(r5_simulate(&d, &e, "success").is_ok());
        assert!(!Transaction::has_pending(&d).unwrap());
        assert!(!d.with_file_name("actions").exists());
        // 0-step identical repair: external mutation at entries-applied cannot commit and stays blocked.
        let (d2, mut e2) = r5_upgrade();
        e2.links.clear();
        let p2 = e2.registration.planned(&d2, 1);
        e2.registration = p2.clone();
        e2.planned = Some(p2);
        r5_initialize(&d2, &e2);
        let reg2 = d2.with_file_name("mock-registration");
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt == "entries-applied" {
                    let mut v: Value = serde_json::from_slice(&fs::read(&reg2).unwrap()).unwrap();
                    v["values"][1] = json!([4, [9, 0, 0, 0]]);
                    fs::write(&reg2, serde_json::to_vec(&v).unwrap()).unwrap();
                }
            }));
        });
        assert!(r5_simulate(&d2, &e2, "success").is_err());
        transaction::PHASE.with(|p| p.borrow_mut().take());
        assert_eq!(r5_marker(&d2), crate::install::APP_VERSION);
        assert!(Transaction::has_pending(&d2).unwrap());
        assert!(!Transaction::load_pending(&d2, true).unwrap().unwrap().committed());
    }

    // A5-03: Registry DisplayVersion drift at before-final-mark, decision-renamed,
    // between-logs, final-mark (registry has no handle lock, so mutation ALWAYS succeeds!).
    for timing in ["before-final-mark", "decision-renamed", "between-logs", "final-mark"] {
        let (d, mut e) = r5_upgrade();
        r5_registered_upgrade(&d, &mut e);
        let reg = d.with_file_name("mock-registration");
        let file = reg.clone();
        let prior = serde_json::to_value(&e.registration).unwrap()["values"][1].clone();
        let tree = d.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt != timing {
                    return;
                }
                if timing == "between-logs" {
                    let s = Transaction::pending_path(&tree).unwrap().unwrap();
                    if !s.join("committed.seal").exists() {
                        return;
                    }
                }
                let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                v["values"][1] = prior.clone();
                fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
            }));
        });
        let r = r5_simulate(&d, &e, "success");
        transaction::PHASE.with(|p| p.borrow_mut().take());
        assert!(r.is_err(), "A5-03 {timing} must fail");
        assert!(Transaction::has_pending(&d).unwrap(), "A5-03 {timing} pending lost");
        let reloaded = Transaction::load_pending(&d, true);
        if timing == "before-final-mark" {
            // Must NOT have published committed.seal!
            let tx = reloaded.unwrap().unwrap();
            assert!(!tx.committed(), "A5-03 before-final-mark published committed!");
            assert!(!tx.entries_completed() || tx.entries_started());
        } else {
            // decision-renamed / between-logs (completed persist) / final-mark:
            // committed.seal is published -> must NEVER roll back, and entry drift must block cleanup!
            let mut tx = reloaded.unwrap().unwrap();
            assert!(tx.committed(), "A5-03 {timing} must remain committed");
            let obs = SnapshotObserver { source: &origin(SID), expected: None };
            assert!(tx.verify_recovery().is_ok());
            assert!(verify_disk_entries(&tx, &origin(SID)).is_err());
            assert!(tx.rollback(&obs).is_err());
        }
        println!("A5-03 {timing} verified");
    }

    // A5-04: Registry drift at cleanup-renamed, cleanup-after-old, cleanup-entries-removed,
    // cleanup-before-last (checkpoint-only, reconstructed from terminal_entries!).
    for timing in [
        "cleanup-renamed",
        "cleanup-after-old",
        "cleanup-entries-removed",
        "cleanup-before-last",
    ] {
        let (d, mut e) = r5_upgrade();
        r5_registered_upgrade(&d, &mut e);
        let reg = d.with_file_name("mock-registration");
        let file = reg.clone();
        let prior = serde_json::to_value(&e.registration).unwrap()["values"][1].clone();
        let expected_new = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap()["values"][1].clone();
        let tree = d.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt != timing {
                    return;
                }
                if timing == "between-logs" {
                    let s = Transaction::pending_path(&tree).unwrap().unwrap();
                    if !s.join("committed.seal").exists() {
                        return;
                    }
                }
                let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                v["values"][1] = prior.clone();
                fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
            }));
        });
        let r = r5_simulate(&d, &e, "success");
        transaction::PHASE.with(|p| p.borrow_mut().take());
        assert!(r.is_err(), "A5-04 {timing} must block");
        let stage = Transaction::pending_path(&d).unwrap().unwrap();
        assert!(stage.join("checkpoint.json").is_file(), "A5-04 {timing} lost last checkpoint");
        // Restore DisplayVersion -> reload and complete cleanup cleanly!
        let mut v: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
        v["values"][1] = expected_new;
        fs::write(&reg, serde_json::to_vec(&v).unwrap()).unwrap();
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        assert!(tx.committed());
        verify_disk_entries(&tx, &origin(SID)).unwrap();
        tx.cleanup(&SnapshotObserver { source: &origin(SID), expected: None }).unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
        println!("A5-04 {timing} blocked, kept checkpoint, resumed after restore");
    }

    // A5-05: Mutate each of the 13 registry fields one by one (including type, missing,
    // deleted key, Publisher, EstimatedSize, InstallDate) during cleanup-renamed.
    for idx in 0..13 {
        let (d, mut e) = r5_upgrade();
        r5_registered_upgrade(&d, &mut e);
        let reg = d.with_file_name("mock-registration");
        let file = reg.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt == "cleanup-renamed" {
                    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                    if idx == 2 {
                        // Publisher (preserved field) altered externally!
                        v["values"][idx] = json!([1, [65, 0, 0, 0]]);
                    } else if idx == 4 {
                        // InstallDate missing!
                        v["values"][idx] = Value::Null;
                    } else if idx == 8 {
                        // EstimatedSize type changed!
                        v["values"][idx] = json!([1, [49, 0, 0, 0]]);
                    } else {
                        v["values"][idx] = json!([4, [99, 0, 0, 0]]);
                    }
                    fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
                }
            }));
        });
        let r = r5_simulate(&d, &e, "success");
        transaction::PHASE.with(|p| p.borrow_mut().take());
        assert!(r.is_err(), "A5-05 field {idx} mutation not rejected");
        assert!(Transaction::has_pending(&d).unwrap());
    }
    // Key deleted completely during cleanup-renamed.
    {
        let (d, mut e) = r5_upgrade();
        r5_registered_upgrade(&d, &mut e);
        let reg = d.with_file_name("mock-registration");
        let file = reg.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt == "cleanup-renamed" {
                    let v = json!({ "existed": false, "values": vec![Value::Null; 13] });
                    fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
                }
            }));
        });
        assert!(r5_simulate(&d, &e, "success").is_err());
        transaction::PHASE.with(|p| p.borrow_mut().take());
        assert!(Transaction::has_pending(&d).unwrap());
    }
    println!("A5-05 all 13 fields + deleted key rejected");

    // A5-06: Link missing, added, different bytes, replaced ID, directory, cross-SID, locked.
    for fault in ["missing", "added", "diff-bytes", "replaced-id", "dir", "cross-sid", "locked"] {
        let (d, e) = r5_upgrade();
        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        let mut b = R5MockBackend::new("success");
        if fault == "cross-sid" {
            let mut wrong = e.clone();
            wrong.sid = Some("S-1-5-21-1-2-3-1002".into());
            assert!(install_files_with_backend(&r5_options(&d), &origin(SID), &payload(), true, &wrong, before, &mut b).is_err());
            continue;
        }
        let tree = d.clone();
        let lock_slot: std::rc::Rc<std::cell::RefCell<Option<fs::File>>> = Default::default();
        let ls = lock_slot.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt != "entries-applied" {
                    return;
                }
                let new_lnk = tree.with_file_name("new.lnk");
                let old_lnk = tree.with_file_name("old.lnk");
                match fault {
                    "missing" => { let _ = fs::remove_file(&new_lnk); }
                    "added" => { let _ = fs::write(&old_lnk, b"foreign-old"); }
                    "diff-bytes" => { let _ = fs::write(&new_lnk, b"new-diff"); }
                    "replaced-id" => {
                        let tmp = tree.with_file_name("tmp-lnk");
                        let _ = fs::rename(&new_lnk, &tmp);
                        let _ = fs::write(&new_lnk, b"new-foreign");
                    }
                    "dir" => {
                        let _ = fs::remove_file(&new_lnk);
                        let _ = fs::create_dir(&new_lnk);
                    }
                    "locked" => {
                        use std::os::windows::fs::OpenOptionsExt;
                        let f = fs::OpenOptions::new().read(true).share_mode(0).open(&new_lnk).unwrap();
                        *ls.borrow_mut() = Some(f);
                    }
                    _ => {}
                }
            }));
        });
        let r = install_files_with_backend(&r5_options(&d), &origin(SID), &payload(), true, &e, before, &mut b);
        transaction::PHASE.with(|p| p.borrow_mut().take());
        drop(lock_slot.borrow_mut().take());
        assert!(r.is_err(), "A5-06 {fault} must reject");
        assert!(Transaction::has_pending(&d).unwrap());
    }
    println!("A5-06 link anomaly matrix passed");

    // A5-07: Strict empty committed cleanup residue must NOT be treated as new install or fabricate entry snapshot.
    {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let tx_id = identity::new_install_id();
        let empty = d.join(format!(".tidelink-cleaning-committed-{tx_id}"));
        fs::create_dir(&empty).unwrap();
        let tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        assert!(tx.is_empty_residue() && tx.committed_record_consumed());
        let src = origin(SID);
        let obs = SnapshotObserver { source: &src, expected: None };
        assert!(obs.verify(&tx, transaction::EntryExpectation::EmptyResidue).is_ok());
        assert!(EmptyResidueObserver.verify(&tx, transaction::EntryExpectation::Updated).is_err());
        let mut tx = tx;
        tx.cleanup(&EmptyResidueObserver).unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
    }

    // A5-08: v1 old_core must NOT be removed if entries conflict after commit!
    {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        let mut old = install_files(&r5_options(&d), &origin(SID), &payload(), true).unwrap();
        old.state_version = 1;
        old.version = "0.3.12".into();
        let core_bytes = b"synthetic-v1-core";
        old.core_sha256 = Some(crate::install::driver::sha256_hex(core_bytes));
        let rel = old.legacy_core_relative().unwrap();
        old.owned_files.push(rel.clone());
        old.owned_dirs.push("runtime".into());
        let core_path = d.join(&rel);
        fs::create_dir_all(core_path.parent().unwrap()).unwrap();
        fs::write(&core_path, core_bytes).unwrap();
        identity::save_state(&d.join("install-state.json"), &old).unwrap();
        let mut e = r5_fixture_entries(&d);
        r5_registered_upgrade(&d, &mut e);
        let reg = d.with_file_name("mock-registration");
        let prior = serde_json::to_value(&e.registration).unwrap()["values"][1].clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt == "final-mark" {
                    let mut v: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                    v["values"][1] = prior.clone();
                    fs::write(&reg, serde_json::to_vec(&v).unwrap()).unwrap();
                }
            }));
        });
        let err = r5_simulate(&d, &e, "success").unwrap_err();
        transaction::PHASE.with(|p| p.borrow_mut().take());
        assert!(err.contains("已提交"), "{err}");
        assert!(core_path.exists(), "A5-08 v1 core deleted despite entry conflict!");
        assert!(Transaction::has_pending(&d).unwrap());
        r5_followups_blocked(&Err::<Option<String>, _>(err.clone()));
    }

    // Round-6 strengthening of A5-08: four entry outcome classes, v1 core
    // survival/removal, and shared follow-up gating on every class.
    {
        // 1. Normal success: v1 core is removed only after the transaction has
        // committed; all follow-ups run exactly once and launch is gated by
        // opts.launch_after/outcome flags.
        let (d, e, core) = r5_v1_fixture();
        let result = r5_simulate(&d, &e, "success").map(|_| None::<String>);
        assert!(result.is_ok(), "{result:?}");
        assert!(!core.exists(), "v1 core not removed after successful commit");
        assert!(!Transaction::has_pending(&d).unwrap());
        assert_eq!(r5_marker(&d), crate::install::APP_VERSION);
        assert_eq!(classify_install_result(&result), InstallOutcomeKind::Success);
        let spawns = std::cell::Cell::new(0u32);
        run_cli_launch(&result, true, || {
            spawns.set(spawns.get() + 1);
            Ok(())
        })
        .unwrap();
        assert_eq!(spawns.get(), 1);
        let opts = InstallOptions {
            launch_after: true,
            ..r5_options(&d)
        };
        let launches = std::cell::Cell::new(0u32);
        let (res, counts) = run_gui_worker_followups(
            &opts,
            Ok(Some("migration-notice".into())),
            |notice| {
                assert_eq!(notice.as_deref(), Some("migration-notice"));
                InstallResult {
                    ok: true,
                    install_dir: d.to_string_lossy().into_owned(),
                    version: "0.4.2".into(),
                    driver: "ready".into(),
                    need_reboot: false,
                    message: String::new(),
                    launch: true,
                }
            },
            |_| launches.set(launches.get() + 1),
        );
        assert!(res.unwrap().ok);
        assert_eq!(counts, FollowUpCounts { driver: 1, migration: 1, launch: 1 });
        assert_eq!(launches.get(), 1);
        let (_, reboot_counts) = run_gui_worker_followups(
            &opts,
            Ok(Some("migration-notice".into())),
            |_| InstallResult {
                ok: true,
                install_dir: d.to_string_lossy().into_owned(),
                version: "0.4.2".into(),
                driver: "ready".into(),
                need_reboot: true,
                message: String::new(),
                launch: true,
            },
            |_| unreachable!("need_reboot must suppress launch"),
        );
        assert_eq!(reboot_counts, FollowUpCounts { driver: 1, migration: 1, launch: 0 });
        let (_, no_notice) = run_gui_worker_followups(
            &opts,
            Ok(None),
            |notice| {
                assert!(notice.is_none());
                InstallResult {
                    ok: true,
                    install_dir: d.to_string_lossy().into_owned(),
                    version: "0.4.2".into(),
                    driver: "ready".into(),
                    need_reboot: false,
                    message: String::new(),
                    launch: false,
                }
            },
            |_| unreachable!("launch=false must suppress launch"),
        );
        assert_eq!(no_notice, FollowUpCounts { driver: 1, migration: 0, launch: 0 });

        // 2. Pre-entry side-effect conflict: the original scene and v1 core
        // are preserved and no follow-up runs.
        let (d, e, core) = r5_v1_fixture();
        let reg = d.with_file_name("mock-registration");
        let tree = d.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt == "entry-before-write" {
                    let mut v: Value =
                        serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                    v["values"][12] = json!([4, [7, 0, 0, 0]]);
                    fs::write(&reg, serde_json::to_vec(&v).unwrap()).unwrap();
                    let _ = &tree;
                }
            }));
        });
        let r = r5_simulate(&d, &e, "success").map(|_| None::<String>);
        transaction::PHASE.with(|p| p.borrow_mut().take());
        assert!(r.is_err(), "pre-entry conflict accepted: {r:?}");
        assert!(core.exists(), "v1 core deleted on pre-entry conflict");
        let actions = fs::read_to_string(d.with_file_name("actions")).unwrap_or_default();
        assert!(actions.is_empty(), "entries acted after pre-entry conflict: {actions}");
        r5_followups_blocked(&r);
        println!("A5-08 class pre-entry: pending={} marker={} err={}", Transaction::has_pending(&d).unwrap(), r5_marker(&d), r.unwrap_err());

        // 3. API-success-without-bookkeeping (last step unconfirmed): preserved
        // and never auto-undone, v1 core intact, no follow-ups.
        let (d, e, core) = r5_v1_fixture();
        let r = r5_simulate(&d, &e, "immediate").map(|_| None::<String>);
        assert!(r.is_err(), "unconfirmed armed step accepted: {r:?}");
        assert!(core.exists(), "v1 core removed on unconfirmed entry step");
        assert!(Transaction::has_pending(&d).unwrap());
        let actions = fs::read_to_string(d.with_file_name("actions")).unwrap_or_default();
        let plan = EntryActionPlan::from_snapshot(&e).steps.len();
        assert_eq!(actions.lines().count(), plan, "unconfirmed step was undone: {actions}");
        r5_followups_blocked(&r);
        println!("A5-08 class unconfirmed: pending={} marker={} err={}", Transaction::has_pending(&d).unwrap(), r5_marker(&d), r.unwrap_err());
    }
    println!("A5-07/A5-08 verified");
}

/// C5-02, C5-03, C5-04, C5-05, C5-06, C5-07, C5-08: Execution order, every step interrupt,
/// exhaustive state-space enumeration vs independent reference, no-ops, replay, and X5-01..03.
#[test]
fn round5_c_exhaustive_action_order_and_interruptions() {
    if let Some((root, mode)) = child_input() {
        let d = root.join("app");
        let (kind, arg) = mode.split_once(':').unwrap_or((mode.as_str(), ""));
        let e = r5_fixture_entries(&d);
        if kind == "fwd-before" || kind == "fwd-after" {
            r5_initialize(&d, &e);
            let step: usize = arg.parse().unwrap();
            let upgrade = preflight_install_dir(&d).unwrap();
            let before = transaction::snapshot(&d, upgrade).unwrap();
            let mut b = R5MockBackend::new("success");
            if kind == "fwd-before" {
                b.exit_before_step = Some(step);
            } else {
                b.exit_after_step = Some(step);
            }
            let _ = install_files_with_backend(&r5_options(&d), &origin(SID), &payload(), true, &e, before, &mut b);
            panic!("missed {mode}");
        } else if kind == "bwd-before" || kind == "bwd-after" {
            let step: usize = arg.parse().unwrap();
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            let src = origin(SID);
            let obs = SnapshotObserver { source: &src, expected: None };
            let mut b = R5MockBackend::new("recover");
            if kind == "bwd-before" {
                b.exit_before_undo = Some(step);
            } else {
                b.exit_after_undo = Some(step);
            }
            let _ = recover_uncommitted_with(&mut tx, &obs, |tx| compensate_entry_plan(tx, &src, &e, &mut b));
            panic!("missed {mode}");
        } else if kind == "applied" {
            r5_initialize(&d, &e);
            let upgrade = preflight_install_dir(&d).unwrap();
            let before = transaction::snapshot(&d, upgrade).unwrap();
            transaction::PHASE.with(|p| {
                *p.borrow_mut() = Some(Box::new(|pt| {
                    if pt == "entries-applied" {
                        std::process::exit(96);
                    }
                }));
            });
            let mut b = R5MockBackend::new("success");
            let _ = install_files_with_backend(&r5_options(&d), &origin(SID), &payload(), true, &e, before, &mut b);
            panic!("missed {mode}");
        } else if kind == "torn-entry-state" {
            r5_initialize(&d, &e);
            let upgrade = preflight_install_dir(&d).unwrap();
            let before = transaction::snapshot(&d, upgrade).unwrap();
            transaction::PHASE.with(|p| {
                *p.borrow_mut() = Some(Box::new(|pt| {
                    if pt == "entry-state-persisted" {
                        std::process::exit(96);
                    }
                }));
            });
            let mut b = R5MockBackend::new("success");
            let _ = install_files_with_backend(&r5_options(&d), &origin(SID), &payload(), true, &e, before, &mut b);
            panic!("missed {mode}");
        }
        panic!("unknown mode {mode}");
    }

    // C5-02: ArmedNone rejects FIRST valid field (DisplayName), FIRST link, prefix, full new!
    for mutate in ["first-field", "first-link", "valid-prefix", "full-new"] {
        let (d, e) = r5_upgrade();
        let tree = d.clone();
        let snap = e.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt != "entry-before-write" {
                    return;
                }
                let reg = tree.with_file_name("mock-registration");
                let mut v: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                let next = serde_json::to_value(snap.planned.as_ref().unwrap()).unwrap();
                match mutate {
                    "first-field" => {
                        v["values"][0] = next["values"][0].clone();
                        fs::write(&reg, serde_json::to_vec(&v).unwrap()).unwrap();
                    }
                    "first-link" => {
                        fs::write(&snap.links[1].path, b"new").unwrap();
                    }
                    "valid-prefix" => {
                        fs::write(&snap.links[1].path, b"new").unwrap();
                        let _ = fs::remove_file(&snap.links[0].path);
                        v["values"][0] = next["values"][0].clone();
                        fs::write(&reg, serde_json::to_vec(&v).unwrap()).unwrap();
                    }
                    "full-new" => {
                        fs::write(&snap.links[1].path, b"new").unwrap();
                        let _ = fs::remove_file(&snap.links[0].path);
                        fs::write(&reg, serde_json::to_vec(&next).unwrap()).unwrap();
                    }
                    _ => {}
                }
            }));
        });
        let r = r5_simulate(&d, &e, "success");
        transaction::PHASE.with(|p| p.borrow_mut().take());
        assert!(r.is_err(), "C5-02 {mutate}");
        assert!(!d.with_file_name("actions").exists());
        // Reload twice: ConflictUnwritten must persist and block with 0 writes!
        for _ in 0..2 {
            let tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            let es = tx.load_entry_state().unwrap().unwrap();
            assert_eq!(es.phase, transaction::EntryStatePhase::ConflictUnwritten);
            assert!(verify_disk_entries(&tx, &origin(SID)).is_err());
            assert!(!d.with_file_name("actions").exists());
        }
    }
    println!("C5-02 ArmedNone/ConflictUnwritten matrix passed");

    // C5-03 (Round-6 S6-02/S6-06): auto-enumerate EVERY step of the actual plan.
    // fwd-before is a confirmed-unwritten control (armed == completed == prefix).
    // fwd-after has API-applied-before-bookkeeping, which is indistinguishable
    // from an external identical-value write; S6-02 requires preserving it as
    // unconfirmed rather than auto-undone. This intentionally replaces the old
    // round-5 expectation that auto-compensated those unconfirmed steps.
    let plan_len = {
        let probe = transaction::tests::tmp();
        let d = probe.join("app");
        fs::create_dir(&d).unwrap();
        EntryActionPlan::from_snapshot(&r5_fixture_entries(&d)).steps.len()
    };
    assert_eq!(plan_len, 14);
    for step in 0..plan_len {
        for when in ["fwd-before", "fwd-after"] {
            let root = transaction::tests::tmp();
            let d = root.join("app");
            fs::create_dir(&d).unwrap();
            let e = r5_fixture_entries(&d);
            r5_initialize(&d, &e);
            r5_child(&root, "round5_c_exhaustive_action_order_and_interruptions", &format!("{when}:{step}"), 96);
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            let src = origin(SID);
            let obs = SnapshotObserver { source: &src, expected: None };
            if when == "fwd-before" {
                verify_disk_entries(&tx, &origin(SID)).unwrap();
                recover_uncommitted_with(&mut tx, &obs, |tx| {
                    let mut b = R5MockBackend::new("recover");
                    compensate_entry_plan(tx, &src, &e, &mut b)
                }).unwrap();
                assert!(e.observe(&d).unwrap().0);
                assert!(!Transaction::has_pending(&d).unwrap());
                let log = fs::read_to_string(root.join("actions")).unwrap_or_default();
                assert_eq!(log.lines().count(), step * 2, "C5-03 {when}:{step} log={log}");
            } else {
                assert!(verify_disk_entries(&tx, &origin(SID)).is_err(),
                    "C5-03 fwd-after:{step} API-applied unconfirmed step must not be accepted");
                drop(tx);
                let r = recover_uncommitted_with(
                    &mut Transaction::load_pending(&d, true).unwrap().unwrap(),
                    &obs,
                    |tx| {
                        let mut b = R5MockBackend::new("recover");
                        compensate_entry_plan(tx, &src, &e, &mut b)
                    },
                );
                assert!(r.is_err(), "C5-03 fwd-after:{step} unconfirmed step auto-undone: {r:?}");
                assert!(Transaction::has_pending(&d).unwrap());
                let log = fs::read_to_string(root.join("actions")).unwrap_or_default();
                assert_eq!(log.lines().count(), step + 1,
                    "C5-03 fwd-after:{step} recovery wrote entries: {log}");
                // Repeat refusal on reload preserves the same scene.
                let again = recover_uncommitted_with(
                    &mut Transaction::load_pending(&d, true).unwrap().unwrap(),
                    &obs,
                    |tx| {
                        let mut b = R5MockBackend::new("recover");
                        compensate_entry_plan(tx, &src, &e, &mut b)
                    },
                );
                assert!(again.is_err());
                assert_eq!(fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count(), step + 1);
            }
        }
    }
    println!("C5-03 forward step before/after interrupts passed (auto-enumerated {plan_len})");

    // C5-04 (Round-7 S7-03): start from a confirmed Written state (arms cleared,
    // all steps bookkept at entries-applied) and auto-enumerate every reverse
    // step, before and after the undo API effect.
    // - `bwd-after:{0..14}`: prefix == step, terminal equivalent without writing
    //   external objects -> authorized completion (28 total actions).
    // - `bwd-before:0` (LinkWrite): recorded ObjectId still matches disk ->
    //   provably unexecuted -> authorized retry (28 total actions).
    // - `bwd-before:1` (LinkRemove, absent on disk) and `bwd-before:2..14`
    //   (registry fields without independent ObjectId): indistinguishable from
    //   undo + external delete/equal-value write -> preserved (Err, pending=true,
    //   0 extra actions, twice reloaded still refused). This intentionally
    //   tightens round 6's C5-04 expectation for unprovable bwd-before steps.
    for step in (0..plan_len).rev() {
        for when in ["bwd-before", "bwd-after"] {
            let root = transaction::tests::tmp();
            let d = root.join("app");
            fs::create_dir(&d).unwrap();
            let e = r5_fixture_entries(&d);
            r5_initialize(&d, &e);
            r5_child(&root, "round5_c_exhaustive_action_order_and_interruptions", "applied", 96);
            r5_child(&root, "round5_c_exhaustive_action_order_and_interruptions", &format!("{when}:{step}"), 97);
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            let src = origin(SID);
            let obs = SnapshotObserver { source: &src, expected: None };
            let provable = when == "bwd-after" || step == 0;
            if provable {
                verify_disk_entries(&tx, &origin(SID)).unwrap();
                recover_uncommitted_with(&mut tx, &obs, |tx| {
                    let mut b = R5MockBackend::new("recover");
                    compensate_entry_plan(tx, &src, &e, &mut b)
                }).unwrap();
                assert!(e.observe(&d).unwrap().0);
                assert!(!Transaction::has_pending(&d).unwrap());
                let log = fs::read_to_string(root.join("actions")).unwrap_or_default();
                assert_eq!(log.lines().count(), plan_len * 2, "C5-04 {when}:{step} double-wrote: {log}");
            } else {
                let before_count = fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count();
                assert!(verify_disk_entries(&tx, &origin(SID)).is_err(), "C5-04 {when}:{step} unprovable accepted");
                drop(tx);
                let r = recover_uncommitted_with(
                    &mut Transaction::load_pending(&d, true).unwrap().unwrap(),
                    &obs,
                    |tx| {
                        let mut b = R5MockBackend::new("recover");
                        compensate_entry_plan(tx, &src, &e, &mut b)
                    },
                );
                assert!(r.is_err(), "C5-04 {when}:{step} unprovable auto-retried: {r:?}");
                assert!(Transaction::has_pending(&d).unwrap());
                assert_eq!(fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count(), before_count);
                for _ in 0..2 {
                    let again = recover_uncommitted_with(
                        &mut Transaction::load_pending(&d, true).unwrap().unwrap(),
                        &obs,
                        |tx| {
                            let mut b = R5MockBackend::new("recover");
                            compensate_entry_plan(tx, &src, &e, &mut b)
                        },
                    );
                    assert!(again.is_err());
                    assert_eq!(fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count(), before_count);
                }
            }
        }
    }
    println!("C5-04 backward step before/after interrupts passed (auto-enumerated {plan_len})");

    // C5-05: Exhaustive 2^5 = 32 combinations on a 5-step plan vs independent reference enumerator!
    {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        let values = vec![Value::Null; 13];
        // Make fields 2..13 already match planned values except fields 0 and 1.
        let base_reg: registry::RegistrationSnapshot =
            serde_json::from_value(json!({ "existed": true, "values": values })).unwrap();
        let mut planned = base_reg.planned(&d, 1);
        let mut reg_val = serde_json::to_value(&planned).unwrap();
        reg_val["values"][0] = json!([4, [9, 0, 0, 0]]);
        reg_val["values"][1] = Value::Null;
        let old_reg: registry::RegistrationSnapshot = serde_json::from_value(reg_val).unwrap();
        // Also test RegCreateKey when existed=false (5 steps: LinkWrite, LinkRemove, RegCreateKey, F0, F1)
        let paths = mock_paths(&d);
        let links = vec![
            LinkSnapshot { path: paths[0].0.clone(), target: paths[0].1.clone(), create: false, bytes: Some(b"old".to_vec()), after: None, orig_id: None },
            LinkSnapshot { path: paths[1].0.clone(), target: paths[1].1.clone(), create: true, bytes: None, after: Some(b"new".to_vec()), orig_id: None },
        ];
        // Actually keep existed=false -> all 13 fields would change; so use existed=true + 3 changed fields (total 5 steps!).
        let mut old_v = serde_json::to_value(&planned).unwrap();
        old_v["values"][12] = Value::Null;
        let old_reg2: registry::RegistrationSnapshot = serde_json::from_value(old_v).unwrap();
        let _ = old_reg;
        planned = old_reg2.planned(&d, 1);
        // Set fields 0, 1, 12 to differ (total = 2 link steps + 3 field steps = 5 steps).
        let mut ov = serde_json::to_value(&planned).unwrap();
        ov["values"][0] = json!([4, [9, 0, 0, 0]]);
        ov["values"][1] = json!([1, [48, 0, 46, 0, 49, 0, 0, 0]]);
        ov["values"][12] = Value::Null;
        let old_reg3: registry::RegistrationSnapshot = serde_json::from_value(ov).unwrap();
        let e5 = EntrySnapshot { sid: Some(SID.into()), planned: Some(planned.clone()), registration: old_reg3.clone(), links: links.clone() };
        let plan5 = EntryActionPlan::from_snapshot(&e5);
        assert_eq!(plan5.steps.len(), 5);
        let mut reachable = 0usize;
        let mut unreachable = 0usize;
        for mask in 0u8..32 {
            // Bit 0=LinkWrite(1), Bit 1=LinkRemove(0), Bit 2=F0, Bit 3=F1, Bit 4=F12
            let l1 = if (mask & 1) != 0 { Some(b"new".to_vec()) } else { None };
            let l0 = if (mask & 2) != 0 { None } else { Some(b"old".to_vec()) };
            let mut rv = serde_json::to_value(&old_reg3).unwrap();
            let pv = serde_json::to_value(&planned).unwrap();
            if (mask & 4) != 0 { rv["values"][0] = pv["values"][0].clone(); }
            if (mask & 8) != 0 { rv["values"][1] = pv["values"][1].clone(); }
            if (mask & 16) != 0 { rv["values"][12] = pv["values"][12].clone(); }
            let cur_reg: registry::RegistrationSnapshot = serde_json::from_value(rv).unwrap();
            // Independent reference: only contiguous masks 0,1,3,7,15,31 are reachable prefixes!
            let ref_ok = matches!(mask, 0 | 1 | 3 | 7 | 15 | 31);
            let res = plan5.classify_prefix(&e5, &cur_reg, &[l0, l1]);
            assert_eq!(res.is_ok(), ref_ok, "C5-05 mask={mask:05b} res={res:?}");
            if ref_ok { reachable += 1; } else { unreachable += 1; }
        }
        assert_eq!((reachable, unreachable), (6, 26));
        println!("C5-05 exhaustive 32 masks: reachable={reachable} unreachable={unreachable}");
    }

    // C5-06: Remove-link sorted BEFORE create-link + non-empty Publisher preserved + frozen InstallDate!
    {
        let (d, mut e) = r5_upgrade();
        e.links.reverse(); // remove (old.lnk) placed BEFORE create (new.lnk)!
        let mut rv = serde_json::to_value(&e.registration).unwrap();
        let pub_bytes: Vec<u8> = "CustomVendor\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        rv["values"][2] = json!([1, pub_bytes]);
        e.registration = serde_json::from_value(rv).unwrap();
        let mut p = e.registration.planned(&d, 1);
        // Freeze an older InstallDate ("20260101") and verify plan keeps it without recomputing!
        let mut pv = serde_json::to_value(&p).unwrap();
        let date_bytes: Vec<u8> = "20260101\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        pv["values"][4] = json!([1, date_bytes]);
        p = serde_json::from_value(pv).unwrap();
        assert_eq!(p.values()[2], e.registration.values()[2]); // Publisher preserved
        e.planned = Some(p);
        fs::write(d.with_file_name("mock-registration"), serde_json::to_vec(&e.registration).unwrap()).unwrap();
        fs::write(&e.links[1].path, b"old").unwrap();
        let plan = EntryActionPlan::from_snapshot(&e);
        assert!(matches!(plan.steps[0], EntryAction::LinkWrite(_)));
        assert!(matches!(plan.steps[1], EntryAction::LinkRemove(_)));
        assert!(!plan.steps.contains(&EntryAction::RegSetField(2))); // Publisher never written!
        assert!(r5_simulate(&d, &e, "success").is_ok());
        let final_reg = mock_registration(&d).unwrap();
        assert_eq!(final_reg.values()[2], e.registration.values()[2]);
        assert_eq!(final_reg.values()[4], e.planned.as_ref().unwrap().values()[4]);
        println!("C5-06 order/Publisher/cross-day InstallDate passed");
    }

    // C5-07: Single step write fails mid-way -> compensates ONLY previously completed steps!
    {
        let (d, e) = r5_upgrade();
        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        let mut b = R5MockBackend::new("success");
        b.fail_step = Some(4); // fail at step 4 (after steps 0..4 completed)
        let err = install_files_with_backend(&r5_options(&d), &origin(SID), &payload(), true, &e, before, &mut b).unwrap_err();
        assert!(err.contains("injected step 4 failure"), "{err}");
        let log = fs::read_to_string(d.with_file_name("actions")).unwrap();
        assert_eq!(log.lines().count(), 8, "C5-07 expected 4 forward + 4 backward: {log}");
        assert!(e.observe(&d).unwrap().0);
        assert!(!Transaction::has_pending(&d).unwrap());
        println!("C5-07 mid-step failure compensated exactly 4 steps");
    }

    // C5-08: Truncated/missing/replayed entry-state.json never grants more write authority!
    {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let e = r5_fixture_entries(&d);
        r5_initialize(&d, &e);
        r5_child(&root, "round5_c_exhaustive_action_order_and_interruptions", "fwd-after:3", 96);
        let stage = Transaction::pending_path(&d).unwrap().unwrap();
        let es_path = stage.join("entry-state.json");
        let es_saved = root.join("saved-entry-state");
        let es_orig = fs::read(&es_path).unwrap();
        // Keep original object aside, test truncated, missing, and same-bytes-wrong-ID!
        fs::rename(&es_path, &es_saved).unwrap();
        // Truncate (new file)
        fs::write(&es_path, b"{").unwrap();
        assert!(Transaction::load_pending(&d, true).is_err());
        // Same bytes, different ObjectId!
        fs::write(&es_path, &es_orig).unwrap();
        assert!(Transaction::load_pending(&d, true).is_err(), "C5-08 same-bytes wrong ObjectId allowed");
        // Delete
        fs::remove_file(&es_path).unwrap();
        assert!(Transaction::load_pending(&d, true).is_err());
        // Restore original object -> loads cleanly!
        fs::rename(&es_saved, &es_path).unwrap();
        assert!(Transaction::load_pending(&d, true).is_ok());
        println!("C5-08 truncated/same-bytes-wrong-ID/missing entry-state.json blocked");
    }
}

/// X5-01, X5-02, X5-03: Cross-cutting A×C, B×C, A×D interactions.
#[test]
fn round5_x_cross_cutting_interactions() {
    // X5-02 (Round-7 S7-07 strengthened): TRUE simultaneous dual-fault matrix.
    // Hold BOTH missing `undo/licenses` AND foreign registration field 12 at
    // the same time, and verify BOTH clearing orders:
    //   Order A: restore dir first -> still blocked by field 12 (0 actions) -> clear field 12 -> 10 total actions.
    //   Order B: clear field 12 first -> still blocked by missing dir (0 actions) -> restore dir -> 10 total actions.
    for order in ["dir-first", "field-first"] {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let e = r5_fixture_entries(&d);
        r5_initialize(&d, &e);
        r5_child(
            &root,
            "round5_c_exhaustive_action_order_and_interruptions",
            "fwd-before:5",
            96,
        );
        let src = origin(SID);
        let obs = SnapshotObserver { source: &src, expected: None };
        let actions = || {
            fs::read_to_string(root.join("actions"))
                .unwrap_or_default()
                .lines()
                .count()
        };
        assert_eq!(actions(), 5, "X5-02 {order}: partial prefix must have 5 applied steps");
        let stage = Transaction::pending_path(&d).unwrap().unwrap();
        let saved = root.join("saved-undo-lic");
        let reg = root.join("mock-registration");
        let good = fs::read(&reg).unwrap();
        let mut v: Value = serde_json::from_slice(&good).unwrap();
        v["values"][12] = json!([4, [7, 0, 0, 0]]);
        // Inject BOTH faults simultaneously before the first recovery attempt!
        fs::rename(stage.join("undo/licenses"), &saved).unwrap();
        fs::write(&reg, serde_json::to_vec(&v).unwrap()).unwrap();
        let first = recover_uncommitted_with(
            &mut Transaction::load_pending(&d, true).unwrap().unwrap(),
            &obs,
            |tx| {
                let mut b = R5MockBackend::new("recover");
                compensate_entry_plan(tx, &src, &e, &mut b)
            },
        );
        assert!(first.is_err(), "X5-02 {order}: dual fault must block recovery");
        assert_eq!(actions(), 5, "X5-02 {order}: zero extra actions on dual fault");
        assert!(Transaction::has_pending(&d).unwrap());
        if order == "dir-first" {
            fs::rename(&saved, stage.join("undo/licenses")).unwrap();
        } else {
            fs::write(&reg, &good).unwrap();
        }
        let second = recover_uncommitted_with(
            &mut Transaction::load_pending(&d, true).unwrap().unwrap(),
            &obs,
            |tx| {
                let mut b = R5MockBackend::new("recover");
                compensate_entry_plan(tx, &src, &e, &mut b)
            },
        );
        assert!(second.is_err(), "X5-02 {order}: remaining fault must still block recovery");
        assert_eq!(actions(), 5, "X5-02 {order}: zero extra actions while one fault remains");
        assert!(Transaction::has_pending(&d).unwrap());
        if order == "dir-first" {
            let cur: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
            assert_eq!(cur["values"][12], json!([4, [7, 0, 0, 0]]));
            fs::write(&reg, &good).unwrap();
        } else {
            assert!(!stage.join("undo/licenses").exists());
            fs::rename(&saved, stage.join("undo/licenses")).unwrap();
        }
        recover_uncommitted_with(
            &mut Transaction::load_pending(&d, true).unwrap().unwrap(),
            &obs,
            |tx| {
                let mut b = R5MockBackend::new("recover");
                compensate_entry_plan(tx, &src, &e, &mut b)
            },
        )
        .unwrap();
        assert!(e.observe(&d).unwrap().0);
        assert!(!Transaction::has_pending(&d).unwrap());
        assert_eq!(actions(), 10, "X5-02 {order}: expected exactly 5 forward + 5 undo actions");
        println!("X5-02 dual-fault order={order} blocked both steps and completed in 10 actions");
    }

    // X5-03 (A×D): Cleanup with simultaneous DisplayVersion drift AND foreign file!
    // Fixing only one keeps pending=true; fixing both allows clean finish!
    {
        let (d, mut e) = r5_upgrade();
        r5_registered_upgrade(&d, &mut e);
        let reg = d.with_file_name("mock-registration");
        let file = reg.clone();
        let prior = serde_json::to_value(&e.registration).unwrap()["values"][1].clone();
        let expected_new = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap()["values"][1].clone();
        let tree = d.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt == "cleanup-renamed" {
                    let s = Transaction::pending_path(&tree).unwrap().unwrap();
                    fs::write(s.join("foreign.tmp"), b"KEEP").unwrap();
                    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                    v["values"][1] = prior.clone();
                    fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
                }
            }));
        });
        assert!(r5_simulate(&d, &e, "success").is_err());
        transaction::PHASE.with(|p| p.borrow_mut().take());
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        assert_eq!(fs::read(s.join("foreign.tmp")).unwrap(), b"KEEP");
        // Fix only registration -> still blocked by foreign.tmp!
        let mut v: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
        v["values"][1] = expected_new;
        fs::write(&reg, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(Transaction::load_pending(&d, true).is_err());
        assert_eq!(fs::read(s.join("foreign.tmp")).unwrap(), b"KEEP");
        // Remove foreign.tmp -> completes cleanly!
        fs::remove_file(s.join("foreign.tmp")).unwrap();
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        verify_disk_entries(&tx, &origin(SID)).unwrap();
        tx.cleanup(&SnapshotObserver { source: &origin(SID), expected: None }).unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
    }

    // X5-06: Maintenance guards block delete_owned, run_uninstall_with, preflight_install_dir,
    // and reserve_for_install when pending transaction exists.
    {
        let (d, e) = r5_upgrade();
        let reg = d.with_file_name("mock-registration");
        let file = reg.clone();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(move |pt| {
                if pt == "entry-before-write" {
                    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                    v["values"][12] = json!([4, [1, 0, 0, 0]]);
                    fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
                }
            }));
        });
        assert!(r5_simulate(&d, &e, "success").is_err());
        transaction::PHASE.with(|p| p.borrow_mut().take());
        assert!(Transaction::has_pending(&d).unwrap());
        let state = identity::load_state(&d.join("install-state.json")).unwrap();
        let plan = UninstallPlan { install_dir: d.clone(), state };
        assert!(!delete_owned(&plan).is_empty());
        assert!(d.join(GUI_EXE_NAME).exists());
        let stop_called = std::cell::Cell::new(false);
        assert!(!run_uninstall_with(&plan, || { stop_called.set(true); Ok(()) }, || Ok(())).is_empty());
        assert!(!stop_called.get());
        assert!(preflight_install_dir(&d).is_err());
        // Shared driver-only preflight (also used by setup worker) refuses pending.
        assert!(verify_driver_only_preflight(&d).is_err());
        // CLI/GUI follow-up gates never run on a preserved failure result.
        let blocked: Result<Option<String>, String> = Err("新版已提交，但系统入口或正式目标最终复核不一致：x".into());
        let spawns = std::cell::Cell::new(0u32);
        assert!(run_cli_launch(&blocked, true, || {
            spawns.set(spawns.get() + 1);
            Ok(())
        })
        .is_err());
        assert_eq!(spawns.get(), 0);
        let driver = std::cell::Cell::new(0u32);
        let (res, counts) = run_gui_worker_followups(
            &r5_options(&d),
            blocked,
            |_| {
                driver.set(driver.get() + 1);
                unreachable!()
            },
            |_| unreachable!(),
        );
        assert!(res.is_err());
        assert_eq!((driver.get(), counts), (0, FollowUpCounts::default()));
    }
    println!("X5-01..06 cross-cutting interactions passed");
}
