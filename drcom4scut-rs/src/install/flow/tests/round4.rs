use super::*;
use crate::install::transaction::tests::round4::{child, child_input};
use serde_json::{json, Value};
use std::fs;

const SID: &str = "S-1-5-21-1-2-3-1001";

fn fixture_entries(dir: &Path) -> EntrySnapshot {
    let mut values = vec![Value::Null; 13];
    values[0] = json!([4, [1, 0, 0, 0]]);
    let registration: registry::RegistrationSnapshot =
        serde_json::from_value(json!({"existed":true,"values":values})).unwrap();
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
fn initialize(dir: &Path, e: &EntrySnapshot) {
    fs::write(
        dir.with_file_name("mock-registration"),
        serde_json::to_vec(&e.registration).unwrap(),
    )
    .unwrap();
    fs::write(&e.links[0].path, b"old").unwrap();
}
fn record(dir: &Path, name: &str) {
    use std::io::Write;
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.with_file_name("actions"))
        .unwrap();
    writeln!(f, "{name}").unwrap();
}
fn compensate(dir: &Path, e: &EntrySnapshot) -> Result<(), String> {
    if e.observe(dir)?.0 {
        return Ok(());
    }
    let old = serde_json::to_value(&e.registration).unwrap();
    let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
    for idx in 0..13 {
        if old["values"][idx] != current["values"][idx] {
            current["values"][idx] = old["values"][idx].clone();
            fs::write(
                dir.with_file_name("mock-registration"),
                serde_json::to_vec(&current).unwrap(),
            )
            .unwrap();
            record(dir, &format!("undo-field-{idx}"));
        }
    }
    for l in &e.links {
        if l.read()? != l.bytes {
            if let Some(b) = &l.bytes {
                fs::write(&l.path, b).unwrap();
                record(dir, "restore-old")
            } else {
                fs::remove_file(&l.path).unwrap();
                record(dir, "remove-new")
            }
        }
    }
    assert!(e.observe(dir)?.0);
    Ok(())
}
fn options(dir: &Path) -> InstallOptions {
    InstallOptions {
        install_dir: dir.to_owned(),
        ..Default::default()
    }
}
struct MockBackend<'a> {
    dir: &'a Path,
    mode: &'a str,
    exit_at_intent: bool,
}

impl EntryBackend for MockBackend<'_> {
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
        let _ = self.exit_at_intent;
        let total_before = EntryActionPlan::from_snapshot(entries).steps.len();
        if self.mode == "pre-fail" && step_index + 1 == total_before {
            // Clean pre-effect failure for normal rollback/repair control.
            return Err("injected registration failure".into());
        }
        match step {
            EntryAction::LinkWrite(i) => {
                fs::write(&entries.links[i].path, entries.links[i].after.as_deref().unwrap())
                    .map_err(|e| e.to_string())?;
                record(dir, "create");
                if self.mode == "create" {
                    std::process::exit(96);
                }
            }
            EntryAction::LinkRemove(i) => {
                fs::remove_file(&entries.links[i].path).map_err(|e| e.to_string())?;
                record(dir, "remove");
                if self.mode == "delete" {
                    std::process::exit(96);
                }
            }
            EntryAction::RegCreateKey => {
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["existed"] = json!(true);
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                record(dir, "create-key");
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
                record(dir, &format!("field-{idx}"));
                if self.mode == "partial" {
                    std::process::exit(96);
                }
            }
        }
        let _ = step_index;
        let total = EntryActionPlan::from_snapshot(entries).steps.len();
        if step_index + 1 == total {
            if self.mode == "immediate" {
                return Err("injected registration failure".into());
            }
            if self.mode != "success" {
                std::process::exit(96);
            }
        }
        Ok(())
    }
    fn undo_step(
        &mut self,
        _step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(), String> {
        match step {
            EntryAction::LinkWrite(i) => {
                if let Some(b) = &entries.links[i].bytes {
                    fs::write(&entries.links[i].path, b).map_err(|e| e.to_string())?;
                } else {
                    fs::remove_file(&entries.links[i].path).map_err(|e| e.to_string())?;
                }
                record(dir, "remove-new");
            }
            EntryAction::LinkRemove(i) => {
                fs::write(&entries.links[i].path, entries.links[i].bytes.as_deref().unwrap())
                    .map_err(|e| e.to_string())?;
                record(dir, "restore-old");
            }
            EntryAction::RegCreateKey => {
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["existed"] = json!(false);
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                record(dir, "delete-key");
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
                record(dir, &format!("undo-field-{idx}"));
            }
        }
        Ok(())
    }
    fn notify_shell(&mut self) {}
}

fn simulate(dir: &Path, e: &EntrySnapshot, mode: &str) -> Result<InstallState, String> {
    let upgrade = preflight_install_dir(dir)?;
    let before = transaction::snapshot(dir, upgrade)?;
    let prev_hook = if mode == "intent" {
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
    let mut backend = MockBackend {
        dir,
        mode,
        exit_at_intent: mode == "intent",
    };
    let res = install_files_with_backend(&options(dir), &origin(SID), &payload(), true, e, before, &mut backend);
    if mode == "intent" {
        transaction::PHASE.with(|p| *p.borrow_mut() = prev_hook);
    }
    res
}
#[test]
fn round4_stateful_entries() {
    if let Some((root, mode)) = child_input() {
        let dir = root.join("app");
        if mode == "again" {
            let mut tx = Transaction::load_pending(&dir, true).unwrap().unwrap();
            let e = tx.recovery_entries::<EntrySnapshot>().unwrap().unwrap();
            let before = fs::read_to_string(root.join("actions")).unwrap_or_default();
            assert!(
                verify_disk_entries(&tx, &origin(SID)).is_err(),
                "S6-02: API-applied unbookkept last step must stay unconfirmed across processes"
            );
            let mut b = MockBackend { dir: &dir, mode: "again", exit_at_intent: false };
            let refused = compensate_entry_plan(&mut tx, &origin(SID), &e, &mut b);
            assert!(
                refused.is_err(),
                "S6-02: cross-process compensation must refuse unconfirmed last step: {refused:?}"
            );
            assert!(Transaction::has_pending(&dir).unwrap());
            assert_eq!(fs::read_to_string(root.join("actions")).unwrap_or_default(), before);
            println!("J03 again repeated refusal actions={}", before.lines().count());
            std::process::exit(97);
        }
        let e = fixture_entries(&dir);
        initialize(&dir, &e);
        simulate(&dir, &e, &mode).unwrap();
        panic!("not interrupted");
    }
    for mode in [
        "intent",
        "create",
        "delete",
        "partial",
        "written",
        "again",
        "foreign",
        "type",
        "immediate",
    ] {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let e = fixture_entries(&d);
        if mode == "immediate" {
            initialize(&d, &e);
            let err = simulate(&d, &e, mode).unwrap_err();
            assert!(err.contains("injected registration failure"), "{err}");
            assert!(err.contains("入口步骤处于未确认状态"), "{err}");
            let log = fs::read_to_string(root.join("actions")).unwrap_or_default();
            assert_eq!(log.lines().count(), 14, "S6-02 immediate unconfirmed was undone: {log}");
            assert!(Transaction::has_pending(&d).unwrap());
            assert_eq!(e.observe(&d).unwrap(), (false, true));
            assert!(d.join(GUI_EXE_NAME).exists());
            for _ in 0..2 {
                let again = Transaction::load_pending(&d, true).unwrap().unwrap();
                assert!(verify_disk_entries(&again, &origin(SID)).is_err());
                assert_eq!(fs::read_to_string(root.join("actions")).unwrap_or_default(), log);
            }
            println!("E05 immediate preserved unconfirmed actions=14");
            continue;
        } else {
            child(
                &root,
                "round4_stateful_entries",
                if mode == "again" { "written" } else { mode },
                96,
            );
            let actions = root.join("actions");
            if mode == "again" {
                child(&root, "round4_stateful_entries", "again", 97);
            }
            if mode == "foreign" {
                fs::write(&e.links[1].path, b"third-party").unwrap();
            }
            if mode == "type" {
                let mut changed = serde_json::to_value(mock_registration(&d).unwrap()).unwrap();
                changed["values"][0][0] = json!(3);
                fs::write(
                    root.join("mock-registration"),
                    serde_json::to_vec(&changed).unwrap(),
                )
                .unwrap();
            }
            let prior = fs::read(&actions).unwrap_or_default();
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            if matches!(mode, "foreign" | "type") {
                for _ in 0..2 {
                    assert!(verify_disk_entries(&tx, &origin(SID)).is_err());
                    assert!(Transaction::reject_pending(&d).is_err());
                }
                assert_eq!(fs::read(&actions).unwrap(), prior);
                assert!(d.join(GUI_EXE_NAME).exists());
                println!(
                    "J03 {mode} preserved actions={}",
                    String::from_utf8(prior).unwrap().lines().count()
                );
                continue;
            }
            if matches!(mode, "create" | "delete" | "partial" | "written" | "again") {
                // S6-02: child exited after the OS entry write but before the
                // matching bookkeeping record. The next planned prefix is
                // indistinguishable from an external equal-value write, so
                // automatic compensation is forbidden and the scene is kept.
                let expected = match mode {
                    "create" => 1,
                    "delete" => 2,
                    "partial" => 3,
                    _ => 14,
                };
                let prior_text = String::from_utf8(prior.clone()).unwrap();
                assert_eq!(prior_text.lines().count(), expected, "{mode}: prior actions");
                for _ in 0..2 {
                    let mut again = Transaction::load_pending(&d, true).unwrap().unwrap();
                    assert!(
                        verify_disk_entries(&again, &origin(SID)).is_err(),
                        "S6-02 {mode}: unconfirmed action accepted on reload"
                    );
                    let src = origin(SID);
                    let obs = SnapshotObserver { source: &src, expected: None };
                    let refused = recover_uncommitted_with(&mut again, &obs, |tx| {
                        let disk = tx.recovery_entries::<EntrySnapshot>()?.unwrap();
                        let mut b = MockBackend { dir: &d, mode: "recover", exit_at_intent: false };
                        compensate_entry_plan(tx, &src, &disk, &mut b)
                    });
                    assert!(
                        refused.is_err(),
                        "S6-02 {mode}: reload auto-compensated unconfirmed entry action"
                    );
                }
                assert_eq!(fs::read(&actions).unwrap(), prior);
                assert!(Transaction::has_pending(&d).unwrap());
                assert!(d.join(GUI_EXE_NAME).exists(), "S6-02 {mode}: committed files vanished");
                println!("J03 {mode} preserved actions={expected} (S6-02 unconfirmed)");
                continue;
            }
            verify_disk_entries(&tx, &origin(SID)).unwrap();
            let src = origin(SID);
            let obs = SnapshotObserver { source: &src, expected: None };
            recover_uncommitted_with(&mut tx, &obs, |tx| {
                let disk = tx.recovery_entries::<EntrySnapshot>()?.unwrap();
                let mut b = MockBackend { dir: &d, mode: "recover", exit_at_intent: false };
                compensate_entry_plan(tx, &src, &disk, &mut b)
            })
            .unwrap();
            if mode == "again" || mode == "intent" {
                assert_eq!(fs::read(&actions).unwrap_or_default(), prior);
            }
        }
        assert!(e.observe(&d).unwrap().0);
        assert!(!Transaction::has_pending(&d).unwrap() && !d.join(GUI_EXE_NAME).exists());
        let log = fs::read_to_string(root.join("actions")).unwrap_or_default();
        let actions = log.lines().collect::<Vec<_>>();
        let count = match mode {
            "intent" => 0,
            "create" => 1,
            "delete" => 2,
            "partial" => 3,
            _ => 14,
        };
        assert_eq!(actions.len(), count * 2);
        assert_eq!(
            actions
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            count * 2
        );
        println!("E05 {mode} actions={actions:?}");
    }
    // Equivalent/stronger normal recovery + repair control after the S6-02
    // expectation update: clean pre-effect failure before the last step keeps
    // 13 confirmed forward actions, rolls back 13 in reverse, and repairs id.
    {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let e = fixture_entries(&d);
        initialize(&d, &e);
        let refused = simulate(&d, &e, "pre-fail");
        let msg = refused.unwrap_err();
        assert!(msg.contains("injected registration failure"), "{msg}");
        let log = fs::read_to_string(root.join("actions")).unwrap_or_default();
        assert_eq!(log.lines().count(), 26, "pre-fail clean rollback control: {log}");
        assert!(e.observe(&d).unwrap().0);
        assert!(!Transaction::has_pending(&d).unwrap());
        assert!(!d.join(GUI_EXE_NAME).exists());
        let state = simulate(&d, &e, "success").unwrap();
        let repair = install_files(&options(&d), &origin(SID), &payload(), true).unwrap();
        assert_eq!(state.install_id, repair.install_id);
        println!("E05 pre-fail clean rollback control actions=26 repair_id_ok");
    }
}

#[test]
fn round4_invalid_entries_before_write() {
    for fault in [
        "sid",
        "path",
        "target",
        "limit",
        "fields",
        "type",
        "capture",
        "structure",
        "snapshot",
        "duplicate",
    ] {
        let root = tmp("r4-entry");
        let dir = root.join("app");
        let mut e = fixture_entries(&dir);
        initialize(&dir, &e);
        match fault {
            "sid" => e.sid = Some("S-1-5-21-1-2-3-1002".into()),
            "path" => e.links[0].path = root.join("other.lnk"),
            "target" => e.links[0].target = dir.join("foreign.exe"),
            "limit" => e.links[0].bytes = Some(vec![1; 1024 * 1024 + 1]),
            "fields" => {
                e.registration =
                    serde_json::from_value(json!({"existed":true,"values":[]})).unwrap()
            }
            "type" => fs::write(
                dir.with_file_name("mock-registration"),
                serde_json::to_vec(&e.planned).unwrap(),
            )
            .unwrap(),
            "capture" => fs::remove_file(dir.with_file_name("mock-registration")).unwrap(),
            "structure" => {
                assert!(serde_json::from_str::<EntrySnapshot>(r#"{"links":false}"#).is_err());
                continue;
            }
            "snapshot" => e.planned = None,
            _ => e.links[0].path = e.links[1].path.clone(),
        }
        let err = simulate(&dir, &e, "success").unwrap_err();
        assert!(!root.join("actions").exists() && !dir.exists());
        println!("E03 {fault} refused before registration {err}");
    }
}

#[test]
fn round4_entry_guards_span_first_write() {
    let root = tmp("entry-window");
    let d = root.join("app");
    install_files(&options(&d), &origin(SID), &payload(), true).unwrap();
    let e = fixture_entries(&d);
    initialize(&d, &e);
    let tree = d.clone();
    let hits = std::rc::Rc::new(std::cell::Cell::new(0));
    let hit = hits.clone();
    transaction::PHASE.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move |point| {
            if !["entry-verified", "entry-intent", "entry-before-write"].contains(&point) {
                return;
            }
            let s = transaction::Transaction::pending_path(&tree)
                .unwrap()
                .unwrap();
            for f in [
                "plan.json",
                "entries.json",
                "old/uninstall.exe",
                "swap/uninstall.exe",
            ] {
                let path = s.join(f);
                let before = fs::read(&path).unwrap();
                for result in [fs::remove_file(&path), fs::write(&path, b"bad")] {
                    let code = result.unwrap_err().raw_os_error().unwrap();
                    assert!(matches!(code, 32 | 5));
                    hit.set(hit.get() + 1);
                    println!("E04 {point} {f} refusal={code}");
                }
                assert_eq!(fs::read(path).unwrap(), before);
            }
        }))
    });
    simulate(&d, &e, "success").unwrap();
    transaction::PHASE.with(|p| p.borrow_mut().take());
    assert_eq!(hits.get(), 24);
    assert!(e.observe(&d).unwrap().1);
    assert!(!Transaction::has_pending(&d).unwrap());
}

#[test]
fn round4_consumed_entry_restart() {
    if let Some((root, mode)) = child_input() {
        let dir = root.join("app");
        let e = fixture_entries(&dir);
        initialize(&dir, &e);
        transaction::PHASE.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(|point| {
                if point == "cleanup-before-last" {
                    std::process::exit(98);
                }
            }))
        });
        let result = simulate(&dir, &e, &mode);
        if mode == "immediate" {
            let err = result.unwrap_err();
            assert!(err.contains("injected registration failure"), "{err}");
            assert!(err.contains("入口步骤处于未确认状态"), "{err}");
            assert!(Transaction::has_pending(&dir).unwrap());
            let actions = fs::read_to_string(root.join("actions")).unwrap_or_default();
            assert_eq!(actions.lines().count(), 14, "unconfirmed immediate must not undo: {actions}");
            println!("E05 immediate preserved unconfirmed actions=14");
            std::process::exit(99);
        }
        panic!("missed cleanup-before-last: {result:?}");
    }
    for mode in ["success", "pre-fail"] {
        let root = transaction::tests::tmp();
        let dir = root.join("app");
        fs::create_dir(&dir).unwrap();
        child(&root, "round4_consumed_entry_restart", mode, 98);
        let actions = fs::read(root.join("actions")).unwrap();
        let stage = Transaction::pending_path(&dir).unwrap().unwrap();
        assert!(stage.join("checkpoint.json").is_file());
        assert_eq!(fs::read_dir(&stage).unwrap().count(), 1);
        let tx = Transaction::load_pending(&dir, true).unwrap().unwrap();
        assert_eq!(tx.committed(), mode == "success");
        verify_disk_entries(&tx, &origin(SID)).unwrap();
        let link = dir.with_file_name(if tx.committed() { "new.lnk" } else { "old.lnk" });
        let bytes = fs::read(&link).unwrap();
        fs::write(&link, b"other").unwrap();
        let tx = Transaction::load_pending(&dir, true).unwrap().unwrap();
        assert!(verify_disk_entries(&tx, &origin(SID)).is_err());
        assert_eq!(fs::read(&link).unwrap(), b"other");
        assert!(stage.join("checkpoint.json").is_file());
        fs::write(&link, bytes).unwrap();
        let mut tx = Transaction::load_pending(&dir, true).unwrap().unwrap();
        verify_disk_entries(&tx, &origin(SID)).unwrap();
        let src = origin(SID);
        let obs = SnapshotObserver { source: &src, expected: None };
        tx.cleanup(&obs).unwrap();
        assert_eq!(fs::read(root.join("actions")).unwrap(), actions);
        assert_eq!(dir.join(GUI_EXE_NAME).exists(), mode == "success");
        assert!(!Transaction::has_pending(&dir).unwrap());
        println!("E05 {mode} checkpoint-only restart, foreign blocked, no repeat writes");
    }
    // S6-02 expected update: post-write API error on the last step is
    // unconfirmed (prefix 14 while armed/completed 13) and must be preserved,
    // not auto-undone or cleaned. Verify across a fresh child process.
    {
        let root = transaction::tests::tmp();
        let dir = root.join("app");
        fs::create_dir(&dir).unwrap();
        child(&root, "round4_consumed_entry_restart", "immediate", 99);
        let actions = fs::read_to_string(root.join("actions")).unwrap_or_default();
        assert_eq!(actions.lines().count(), 14, "unconfirmed immediate was undone");
        assert!(Transaction::has_pending(&dir).unwrap());
        let tx = Transaction::load_pending(&dir, true).unwrap().unwrap();
        assert!(!tx.committed());
        assert!(verify_disk_entries(&tx, &origin(SID)).is_err());
        assert!(dir.join(GUI_EXE_NAME).exists());
        assert!(dir.with_file_name("new.lnk").exists());
        for _ in 0..2 {
            let again = Transaction::load_pending(&dir, true).unwrap().unwrap();
            assert!(verify_disk_entries(&again, &origin(SID)).is_err());
            assert_eq!(fs::read_to_string(root.join("actions")).unwrap_or_default(), actions);
        }
        println!("E05 immediate preserved unconfirmed actions=14 reloads_refused=2");
    }
}
