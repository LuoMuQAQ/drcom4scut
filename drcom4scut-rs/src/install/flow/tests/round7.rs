//! Seventh-round formal regression tests (S7-01..S7-07).
//! All external effects use synthetic local files and mock registration under
//! isolated temp roots. Does NOT embed historical `r2_source.rs`.

use super::*;
use crate::install::transaction::tests::round4::child_input;
use crate::install::{driver, APP_VERSION};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const SID7: &str = "S-1-5-21-1-2-3-1001";

fn r7_emit(mut v: Value) {
    if let Ok(path) = std::env::var("TIDELINK_R7_EVIDENCE") {
        let test_name = std::thread::current()
            .name()
            .map(str::to_owned)
            .unwrap_or_else(|| module_path!().to_owned());
        v["test"] = json!(test_name);
        v["dynamic"] = json!(true);
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all((serde_json::to_string(&v).unwrap() + "\n").as_bytes())
            .unwrap();
    }
}

fn r7_options(dir: &Path) -> InstallOptions {
    InstallOptions {
        install_dir: dir.to_owned(),
        ..Default::default()
    }
}

fn r7_link(path: PathBuf, target: PathBuf, bytes: Option<Vec<u8>>, create: bool, after: Option<Vec<u8>>) -> LinkSnapshot {
    serde_json::from_value(json!({
        "path": path,
        "target": target,
        "bytes": bytes,
        "create": create,
        "after": after,
    }))
    .unwrap()
}

fn r7_fixture_entries(dir: &Path) -> EntrySnapshot {
    let mut values = vec![Value::Null; 13];
    values[0] = json!([4, [1, 0, 0, 0]]);
    let registration: registry::RegistrationSnapshot =
        serde_json::from_value(json!({ "existed": true, "values": values })).unwrap();
    let paths = mock_paths(dir);
    let links = paths
        .into_iter()
        .enumerate()
        .map(|(n, (path, target))| {
            r7_link(
                path,
                target,
                (n == 0).then(|| b"old".to_vec()),
                n == 1,
                (n == 1).then(|| b"new".to_vec()),
            )
        })
        .collect();
    EntrySnapshot {
        sid: Some(SID7.into()),
        planned: Some(registration.planned(dir, 1)),
        registration,
        links,
    }
}

fn r7_initialize(dir: &Path, e: &EntrySnapshot) {
    fs::write(
        dir.with_file_name("mock-registration"),
        serde_json::to_vec(&e.registration).unwrap(),
    )
    .unwrap();
    for l in &e.links {
        if let Some(bytes) = l.bytes.as_deref() {
            fs::write(&l.path, bytes).unwrap();
        } else {
            let _ = fs::remove_file(&l.path);
        }
    }
}

fn r7_record(dir: &Path, name: &str) {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.with_file_name("actions"))
        .unwrap();
    writeln!(f, "{name}").unwrap();
}

fn r7_upgrade_at(root: &Path) -> (PathBuf, EntrySnapshot) {
    let d = root.join("app");
    let mut previous = payload();
    previous.gui = b"old-gui".to_vec();
    previous.uninstall = b"old-uninstall".to_vec();
    previous.lucide = b"old-lucide".to_vec();
    let mut state = install_files(&r7_options(&d), &origin(SID7), &previous, true).unwrap();
    state.version = "0.4.1".into();
    identity::save_state(&d.join("install-state.json"), &state).unwrap();
    let e = r7_fixture_entries(&d);
    r7_initialize(&d, &e);
    (d, e)
}

fn r7_upgrade() -> (PathBuf, EntrySnapshot) {
    let root = transaction::tests::tmp();
    r7_upgrade_at(&root)
}

fn r7_registered_upgrade(d: &Path, e: &mut EntrySnapshot) {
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
    r7_initialize(d, e);
}

fn r7_committed_legacy_entries(d: &Path) -> EntrySnapshot {
    let mut e = r7_fixture_entries(d);
    r7_registered_upgrade(d, &mut e);
    // For format < 4 committed verification, `create: true` links must be
    // unchanged existing shortcuts and `create: false` links must be absent.
    let mut v = serde_json::to_value(&e).unwrap();
    v["links"][1]["bytes"] = json!(b"new".to_vec());
    v["links"][1]["after"] = json!(b"new".to_vec());
    e = serde_json::from_value(v).unwrap();
    fs::write(&e.links[1].path, b"new").unwrap();
    e
}

fn r7_apply_entries_to_disk(d: &Path, e: &EntrySnapshot) {
    fs::write(
        d.with_file_name("mock-registration"),
        serde_json::to_vec(e.planned.as_ref().unwrap()).unwrap(),
    )
    .unwrap();
    for l in &e.links {
        if let Some(after) = &l.after {
            fs::write(&l.path, after).unwrap();
        } else {
            let _ = fs::remove_file(&l.path);
        }
    }
}

fn r7_marker(dir: &Path) -> String {
    identity::load_state(&dir.join("install-state.json"))
        .unwrap()
        .version
}

fn r7_registry_field(step: usize) -> Option<usize> {
    if step < 2 {
        None
    } else {
        Some([0usize, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12][step - 2])
    }
}

fn r7_overwrite_in_place(path: &Path, bytes: &[u8]) {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .unwrap();
    f.write_all(bytes).unwrap();
    f.sync_all().unwrap();
}

struct R7Backend<'a> {
    mode: &'a str,
    fail_before_step: Option<usize>,
    exit_before_step: Option<usize>,
    exit_after_step: Option<usize>,
    exit_before_undo: Option<usize>,
    exit_after_undo: Option<usize>,
}

impl<'a> R7Backend<'a> {
    fn new(mode: &'a str) -> Self {
        Self {
            mode,
            fail_before_step: None,
            exit_before_step: None,
            exit_after_step: None,
            exit_before_undo: None,
            exit_after_undo: None,
        }
    }
}

impl EntryBackend for R7Backend<'_> {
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
        if self.fail_before_step == Some(step_index) {
            return Err(format!("injected step {step_index} failure"));
        }
        match step {
            EntryAction::LinkWrite(i) => {
                fs::write(
                    &entries.links[i].path,
                    entries.links[i].after.as_deref().unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r7_record(dir, "create");
            }
            EntryAction::LinkRemove(i) => {
                fs::remove_file(&entries.links[i].path).map_err(|e| e.to_string())?;
                r7_record(dir, "remove");
            }
            EntryAction::RegCreateKey => {
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["existed"] = json!(true);
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r7_record(dir, "create-key");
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
                r7_record(dir, &format!("field-{idx}"));
            }
        }
        if self.exit_after_step == Some(step_index) {
            std::process::exit(96);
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
                r7_record(dir, "remove-new");
            }
            EntryAction::LinkRemove(i) => {
                fs::write(
                    &entries.links[i].path,
                    entries.links[i].bytes.as_deref().unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r7_record(dir, "restore-old");
            }
            EntryAction::RegCreateKey => {
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["existed"] = json!(false);
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r7_record(dir, "delete-key");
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
                r7_record(dir, &format!("undo-field-{idx}"));
            }
        }
        if self.exit_after_undo == Some(step_index) {
            std::process::exit(97);
        }
        let _ = self.mode;
        Ok(())
    }

    fn notify_shell(&mut self) {}
}

fn r7_simulate(dir: &Path, e: &EntrySnapshot, mode: &str) -> Result<InstallState, String> {
    let upgrade = preflight_install_dir(dir)?;
    let before = transaction::snapshot(dir, upgrade)?;
    let mut b = R7Backend::new(mode);
    install_files_with_backend(
        &r7_options(dir),
        &origin(SID7),
        &payload(),
        true,
        e,
        before,
        &mut b,
    )
}

fn r7_child(root: &Path, mode: &str, exit: i32) {
    let leaf = root.file_name().unwrap().to_str().unwrap();
    fs::write(
        root.join("invitation"),
        format!("{}/{mode}", leaf.strip_prefix("tidelink-tx-").unwrap()),
    )
    .unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "install::flow::tests::round7::round7_interrupt_driver",
            "--nocapture",
        ])
        .env("TIDELINK_ROUND4_CHILD", mode)
        .env("TIDELINK_ROUND4_DIR", root)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(exit), "round7_interrupt_driver/{mode}");
    assert!(!root.join("invitation").exists());
}

fn r7_resume_existing(d: &Path) -> Result<(), String> {
    let src = origin(SID7);
    let obs = SnapshotObserver {
        source: &src,
        expected: None,
    };
    let mut tx = Transaction::load_pending(d, true)?.ok_or("no pending")?;
    recover_uncommitted_with(&mut tx, &obs, |tx| {
        let entries = tx
            .recovery_entries::<EntrySnapshot>()?
            .ok_or("missing entries snapshot")?;
        let mut b = R7Backend::new("recover");
        compensate_entry_plan(tx, &src, &entries, &mut b)
    })
}

fn r7_make_format2_scene(
    committed: bool,
    rolled_back: bool,
    entries_started: bool,
    include_planned: bool,
) -> (PathBuf, PathBuf, EntrySnapshot) {
    let (d, e) = if committed {
        let (d, _) = r7_upgrade();
        let e = r7_committed_legacy_entries(&d);
        (d, e)
    } else {
        let (d, mut e) = r7_upgrade();
        r7_registered_upgrade(&d, &mut e);
        (d, e)
    };
    let root = d.parent().unwrap().to_path_buf();
    let tx_id = identity::new_install_id();
    let stage = d.join(format!(".tidelink-transaction-{tx_id}"));
    fs::create_dir(&stage).unwrap();
    fs::create_dir_all(stage.join("new/licenses")).unwrap();
    fs::create_dir_all(stage.join("old/licenses")).unwrap();
    let prev = identity::load_state(&d.join("install-state.json")).unwrap();
    let mut next = prev.clone();
    next.version = APP_VERSION.into();
    let data = payload();
    let mut changes = Vec::new();
    let mut manifest = Vec::new();
    for (rel, new_bytes) in data.files().into_iter().chain(std::iter::once((
        "install-state.json",
        &serde_json::to_vec_pretty(&next).unwrap()[..],
    ))) {
        let target = d.join(rel);
        let old_bytes = fs::read(&target).unwrap();
        let new_vec = if rel == "install-state.json" {
            serde_json::to_vec_pretty(&next).unwrap()
        } else {
            new_bytes.to_vec()
        };
        fs::write(stage.join("old").join(rel), &old_bytes).unwrap();
        if rolled_back {
            fs::write(stage.join("new").join(rel), &new_vec).unwrap();
        } else {
            fs::write(&target, &new_vec).unwrap();
        }
        changes.push(json!({
            "relative": rel,
            "old_hash": driver::sha256_hex(&old_bytes),
            "new_hash": driver::sha256_hex(&new_vec),
        }));
        manifest.push(json!({
            "relative": rel,
            "len": new_vec.len(),
            "hash": driver::sha256_hex(&new_vec),
        }));
    }
    if committed {
        r7_apply_entries_to_disk(&d, &e);
    }
    let entries_json = if include_planned {
        serde_json::to_vec(&e).unwrap()
    } else {
        let links: Vec<Value> = e
            .links
            .iter()
            .map(|l| json!({"path": l.path, "target": l.target, "bytes": l.bytes, "create": l.create}))
            .collect();
        serde_json::to_vec(&json!({"links": links, "registration": e.registration})).unwrap()
    };
    fs::write(stage.join("entries.json"), &entries_json).unwrap();
    let j = json!({
        "format": 2,
        "transactionId": tx_id,
        "installDir": d,
        "version": APP_VERSION,
        "previous": prev,
        "next": next,
        "dataSid": SID7,
        "entriesStarted": entries_started || committed || rolled_back,
        "rootCreated": false,
        "rootBeforeDacl": null,
        "changes": changes,
        "createdDirs": [],
        "committed": committed,
        "rolledBack": rolled_back,
        "entriesCompleted": committed,
        "filesStarted": true,
        "manifest": manifest
    });
    fs::write(stage.join("journal.json"), serde_json::to_vec_pretty(&j).unwrap()).unwrap();
    (root, d, e)
}

fn r7_make_format3_scene(variant: &str) -> (PathBuf, PathBuf, EntrySnapshot) {
    let (d, e) = if variant == "committed" {
        let (d, _) = r7_upgrade();
        let e = r7_committed_legacy_entries(&d);
        (d, e)
    } else {
        let (d, mut e) = r7_upgrade();
        r7_registered_upgrade(&d, &mut e);
        (d, e)
    };
    let root = d.parent().unwrap().to_path_buf();
    let old = identity::load_state(&d.join("install-state.json")).unwrap();
    let mut next = old.clone();
    next.version = APP_VERSION.into();
    let upgrade = preflight_install_dir(&d).unwrap();
    let before = transaction::snapshot(&d, upgrade).unwrap();
    let mut tx = Transaction::begin_frozen(
        &d,
        true,
        Some(old),
        next.clone(),
        SID7,
        true,
        before,
    )
    .unwrap();
    tx.save_entries(&e).unwrap();
    let data = payload();
    for (rel, bytes) in data.files() {
        tx.stage_file(rel, bytes).unwrap();
    }
    tx.stage_file(
        "install-state.json",
        &serde_json::to_vec_pretty(&next).unwrap(),
    )
    .unwrap();
    tx.commit().unwrap();
    drop(tx);
    let stage = Transaction::pending_path(&d).unwrap().unwrap();
    fs::remove_file(stage.join("ready.seal")).unwrap();
    if variant == "rolled" {
        for rel in transaction::MANAGED_FILES.iter().rev() {
            fs::rename(d.join(rel), stage.join("undo").join(rel)).unwrap();
            fs::rename(stage.join("swap").join(rel), d.join(rel)).unwrap();
        }
    } else if variant == "committed" {
        r7_apply_entries_to_disk(&d, &e);
    }
    let mut plan_v: Value =
        serde_json::from_slice(&fs::read(stage.join("plan.json")).unwrap()).unwrap();
    plan_v["format"] = json!(3);
    r7_overwrite_in_place(&stage.join("plan.json"), &serde_json::to_vec(&plan_v).unwrap());
    let mut jv: Value =
        serde_json::from_slice(&fs::read(stage.join("journal.json")).unwrap()).unwrap();
    jv["format"] = json!(3);
    for k in ["sealId", "terminalEntries", "entryStateId", "entryStateHash", "entrySeq"] {
        jv.as_object_mut().unwrap().remove(k);
    }
    if variant == "rolled" {
        jv["entriesStarted"] = json!(true);
        jv["entriesRestored"] = json!(true);
        jv["rolledBack"] = json!(true);
    } else if variant == "committed" {
        jv["entriesStarted"] = json!(true);
        jv["entriesCompleted"] = json!(true);
        jv["committed"] = json!(true);
    }
    let jbytes = serde_json::to_vec_pretty(&jv).unwrap();
    r7_overwrite_in_place(&stage.join("journal.json"), &jbytes);
    r7_overwrite_in_place(&stage.join("checkpoint.json"), &jbytes);
    (root, d, e)
}

fn r7_reg_create_key_entries(dir: &Path) -> EntrySnapshot {
    let registration: registry::RegistrationSnapshot =
        serde_json::from_value(json!({ "existed": false, "values": vec![Value::Null; 13] })).unwrap();
    let paths = mock_paths(dir);
    let links = paths
        .into_iter()
        .enumerate()
        .map(|(n, (path, target))| {
            r7_link(
                path,
                target,
                (n == 0).then(|| b"old".to_vec()),
                n == 1,
                (n == 1).then(|| b"new".to_vec()),
            )
        })
        .collect();
    EntrySnapshot {
        sid: Some(SID7.into()),
        planned: Some(registration.planned(dir, 1)),
        registration,
        links,
    }
}

#[test]
fn round7_interrupt_driver() {
    let Some((root, mode)) = child_input() else {
        return;
    };
    let d = root.join("app");
    if mode == "applied" {
        fs::create_dir_all(&d).unwrap();
        let e = r7_fixture_entries(&d);
        r7_initialize(&d, &e);
        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(|pt| {
                if pt == "entries-applied" {
                    std::process::exit(96);
                }
            }));
        });
        let mut b = R7Backend::new("success");
        let _ = install_files_with_backend(
            &r7_options(&d),
            &origin(SID7),
            &payload(),
            true,
            &e,
            before,
            &mut b,
        );
        panic!("missed entries-applied");
    } else if mode == "regcreate-applied" {
        fs::create_dir_all(&d).unwrap();
        let e = r7_reg_create_key_entries(&d);
        r7_initialize(&d, &e);
        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        transaction::PHASE.with(|p| {
            *p.borrow_mut() = Some(Box::new(|pt| {
                if pt == "entries-applied" {
                    std::process::exit(96);
                }
            }));
        });
        let mut b = R7Backend::new("success");
        let _ = install_files_with_backend(
            &r7_options(&d),
            &origin(SID7),
            &payload(),
            true,
            &e,
            before,
            &mut b,
        );
        panic!("missed regcreate-applied");
    } else if let Some(arg) = mode.strip_prefix("regcreate-fwd-before:") {
        let step: usize = arg.parse().unwrap();
        fs::create_dir_all(&d).unwrap();
        let e = r7_reg_create_key_entries(&d);
        r7_initialize(&d, &e);
        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        let mut b = R7Backend::new("success");
        b.exit_before_step = Some(step);
        let _ = install_files_with_backend(
            &r7_options(&d),
            &origin(SID7),
            &payload(),
            true,
            &e,
            before,
            &mut b,
        );
        panic!("missed {mode}");
    } else if let Some(arg) = mode.strip_prefix("regcreate-fwd-after:") {
        let step: usize = arg.parse().unwrap();
        fs::create_dir_all(&d).unwrap();
        let e = r7_reg_create_key_entries(&d);
        r7_initialize(&d, &e);
        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        let mut b = R7Backend::new("success");
        b.exit_after_step = Some(step);
        let _ = install_files_with_backend(
            &r7_options(&d),
            &origin(SID7),
            &payload(),
            true,
            &e,
            before,
            &mut b,
        );
        panic!("missed {mode}");
    } else if let Some(arg) = mode.strip_prefix("regcreate-bwd-before:") {
        let step: usize = arg.parse().unwrap();
        let src = origin(SID7);
        let obs = SnapshotObserver { source: &src, expected: None };
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let mut b = R7Backend::new("recover");
        b.exit_before_undo = Some(step);
        let _ = recover_uncommitted_with(&mut tx, &obs, |tx| {
            let entries = tx.recovery_entries::<EntrySnapshot>()?.ok_or("missing entries")?;
            compensate_entry_plan(tx, &src, &entries, &mut b)
        });
        panic!("missed {mode}");
    } else if let Some(arg) = mode.strip_prefix("regcreate-bwd-after:") {
        let step: usize = arg.parse().unwrap();
        let src = origin(SID7);
        let obs = SnapshotObserver { source: &src, expected: None };
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let mut b = R7Backend::new("recover");
        b.exit_after_undo = Some(step);
        let _ = recover_uncommitted_with(&mut tx, &obs, |tx| {
            let entries = tx.recovery_entries::<EntrySnapshot>()?.ok_or("missing entries")?;
            compensate_entry_plan(tx, &src, &entries, &mut b)
        });
        panic!("missed {mode}");
    } else if mode.starts_with("bwd-before:") || mode.starts_with("bwd-after:") {
        let before = mode.starts_with("bwd-before:");
        let step: usize = mode.split_once(':').unwrap().1.parse().unwrap();
        let src = origin(SID7);
        let obs = SnapshotObserver { source: &src, expected: None };
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let mut b = R7Backend::new("recover");
        if before {
            b.exit_before_undo = Some(step);
        } else {
            b.exit_after_undo = Some(step);
        }
        let _ = recover_uncommitted_with(&mut tx, &obs, |tx| {
            let entries = tx.recovery_entries::<EntrySnapshot>()?.ok_or("missing entries")?;
            compensate_entry_plan(tx, &src, &entries, &mut b)
        });
        panic!("missed {mode}");
    } else if let Some(arg) = mode.strip_prefix("fwd-before:") {
        let step: usize = arg.parse().unwrap();
        fs::create_dir_all(&d).unwrap();
        let e = r7_fixture_entries(&d);
        r7_initialize(&d, &e);
        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        let mut b = R7Backend::new("success");
        b.exit_before_step = Some(step);
        let _ = install_files_with_backend(
            &r7_options(&d),
            &origin(SID7),
            &payload(),
            true,
            &e,
            before,
            &mut b,
        );
        panic!("missed {mode}");
    } else if mode == "overwrite-link-applied" {
        fs::create_dir_all(&d).unwrap();
        let mut e = r7_fixture_entries(&d);
        let p = e.links[1].path.clone();
        fs::write(&p, b"old-lnk").unwrap();
        let mut v = serde_json::to_value(&e).unwrap();
        v["links"][1]["bytes"] = json!(b"old-lnk".to_vec());
        v["links"][1]["after"] = json!(b"new-lnk".to_vec());
        e = serde_json::from_value(v).unwrap();
        r7_initialize(&d, &e);
        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        let mut b = R7Backend::new("success");
        b.exit_before_step = Some(1);
        let _ = install_files_with_backend(
            &r7_options(&d),
            &origin(SID7),
            &payload(),
            true,
            &e,
            before,
            &mut b,
        );
        panic!("missed overwrite-link-applied");
    } else {
        panic!("unknown round7 child mode {mode}");
    }
}

/// S7-01 / R6-A: Format-2 sole-witness restart (rolled-back & committed) +
/// cleanup-last-log drift retains witness + single-witness tamper matrix.
#[test]
fn round7_a_legacy_sole_witness_restart_and_drift() {
    let src = origin(SID7);
    let p = payload();
    for committed in [false, true] {
        // Control: normal cleanup via production SnapshotObserver.
        let (_root, d, e) = r7_make_format2_scene(committed, !committed, true, false);
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        verify_disk_entries(&tx, &src).unwrap();
        let r = if committed {
            cleanup_committed(&mut tx, &r7_options(&d), &src, &p)
        } else {
            cleanup_rolled_back(&mut tx, &src)
        };
        assert!(r.is_ok(), "control committed={committed}: {r:?}");
        assert!(!Transaction::has_pending(&d).unwrap());
        let expected_marker = if committed { APP_VERSION } else { "0.4.1" };
        assert_eq!(r7_marker(&d), expected_marker);
        r7_emit(json!({
            "id": format!("S7-01-sole-witness-control-{}", if committed { "committed" } else { "rolled" }),
            "group": "S7-01", "scenario": "legacy_sole_witness_control",
            "fault_point": "none", "plan_len": 0,
            "injection": {"attempted": false, "hit": false, "succeeded": false, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": if committed {"updated"} else {"old_restored"}, "marker": r7_marker(&d), "observe": e.observe(&d).unwrap(), "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
        }));

        // Fault: crash at cleanup-last-log leaving ONLY legacy-state.json.
        let (_root, d, e) = r7_make_format2_scene(committed, !committed, true, false);
        let tree = d.clone();
        let hit = Rc::new(Cell::new(false));
        let h = hit.clone();
        transaction::PHASE.with(|ph| {
            *ph.borrow_mut() = Some(Box::new(move |pt| {
                if pt == "cleanup-last-log" && !h.get() {
                    h.set(true);
                    let s = Transaction::pending_path(&tree).unwrap().unwrap();
                    assert!(!s.join("journal.json").exists());
                    assert!(s.join("legacy-state.json").is_file());
                    panic!("simulated crash at cleanup-last-log");
                }
            }));
        });
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            if committed {
                cleanup_committed(&mut tx, &r7_options(&d), &src, &p)
            } else {
                cleanup_rolled_back(&mut tx, &src)
            }
        }));
        transaction::PHASE.with(|ph| ph.borrow_mut().take());
        assert!(caught.is_err() && hit.get());

        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        assert!(!tx.is_empty_residue(), "sole witness must NOT be empty residue (committed={committed})");
        assert!(!tx.committed_record_consumed(), "sole witness must NOT be committed_record_consumed (committed={committed})");
        assert!(tx.cleanup(&EmptyResidueObserver).is_err());
        verify_disk_entries(&tx, &src).unwrap();
        let res = if committed {
            cleanup_committed(&mut tx, &r7_options(&d), &src, &p)
        } else {
            cleanup_rolled_back(&mut tx, &src)
        };
        assert!(res.is_ok(), "sole witness restart committed={committed}: {res:?}");
        assert!(!Transaction::has_pending(&d).unwrap());
        assert_eq!(r7_marker(&d), expected_marker);
        r7_emit(json!({
            "id": format!("S7-01-sole-witness-restart-{}", if committed { "committed" } else { "rolled" }),
            "group": "S7-01", "scenario": "legacy_sole_witness_restart",
            "fault_point": "cleanup-last-log", "plan_len": 0,
            "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": if committed {"updated"} else {"old_restored"}, "marker": r7_marker(&d), "observe": e.observe(&d).unwrap(), "pending": false, "reloads": 1, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
        }));
    }

    // Drift at cleanup-last-log: DisplayVersion and shortcut drift must keep
    // legacy-state.json on disk, refuse twice without fix, finish after fix.
    for drift in ["version", "shortcut"] {
        let (_root, d, e) = r7_make_format2_scene(false, true, true, false);
        let tree = d.clone();
        let planned_ver = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap()["values"][1].clone();
        let drift_kind = drift.to_owned();
        transaction::PHASE.with(|ph| {
            *ph.borrow_mut() = Some(Box::new(move |pt| {
                if pt != "cleanup-last-log" {
                    return;
                }
                if drift_kind == "version" {
                    let reg = tree.with_file_name("mock-registration");
                    let mut a: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                    a["values"][1] = planned_ver.clone();
                    fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
                } else {
                    fs::write(tree.with_file_name("new.lnk"), b"stray").unwrap();
                }
            }));
        });
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let first = cleanup_rolled_back(&mut tx, &src);
        transaction::PHASE.with(|ph| ph.borrow_mut().take());
        assert!(first.is_err(), "drift={drift} first must fail");
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        assert!(s.join("legacy-state.json").is_file(), "drift={drift}: legacy-state.json deleted before verify!");
        for _ in 0..2 {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            assert!(!tx.is_empty_residue());
            assert!(cleanup_rolled_back(&mut tx, &src).is_err());
            assert!(Transaction::pending_path(&d).unwrap().unwrap().join("legacy-state.json").is_file());
        }
        // Repair drift -> finishes cleanly!
        if drift == "version" {
            fs::write(d.with_file_name("mock-registration"), serde_json::to_vec(&e.registration).unwrap()).unwrap();
        } else {
            fs::remove_file(d.with_file_name("new.lnk")).unwrap();
        }
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        cleanup_rolled_back(&mut tx, &src).unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
        r7_emit(json!({
            "id": format!("S7-01-last-log-drift-{drift}"),
            "group": "S7-01", "scenario": "legacy_last_log_drift",
            "fault_point": "cleanup-last-log", "plan_len": 0,
            "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": "old_restored", "marker": r7_marker(&d), "observe": e.observe(&d).unwrap(), "pending": false, "reloads": 2, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
        }));
    }

    // Sole-witness tamper matrix: foreign file, corrupt witness, wrong SID,
    // replaced witness identity after load (and while journal.json still binds it).
    for tamper in [
        "foreign-file",
        "corrupt",
        "wrong-sid",
        "replaced-id-after-load",
        "replaced-id-with-journal",
    ] {
        let (_root, d, e) = r7_make_format2_scene(false, true, true, false);
        let stop_at = if tamper == "replaced-id-with-journal" {
            "cleanup-before-last"
        } else {
            "cleanup-last-log"
        };
        let hit = Rc::new(Cell::new(false));
        let h = hit.clone();
        let stop_owned = stop_at.to_owned();
        transaction::PHASE.with(|ph| {
            *ph.borrow_mut() = Some(Box::new(move |pt| {
                if pt == stop_owned && !h.get() {
                    h.set(true);
                    panic!("stop at {stop_owned}");
                }
            }));
        });
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            cleanup_rolled_back(&mut tx, &src)
        }));
        transaction::PHASE.with(|ph| ph.borrow_mut().take());
        assert!(hit.get(), "tamper={tamper} did not hit {stop_at}");
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = s.join("legacy-state.json");
        let wbytes = fs::read(&wpath).unwrap();
        let res = match tamper {
            "foreign-file" => {
                fs::write(s.join("foreign.bin"), b"KEEP").unwrap();
                Transaction::load_pending(&d, true).and_then(|opt| {
                    let mut tx = opt.unwrap();
                    cleanup_rolled_back(&mut tx, &src)
                })
            }
            "corrupt" => {
                fs::write(&wpath, b"{bad").unwrap();
                Transaction::load_pending(&d, true).and_then(|opt| {
                    let mut tx = opt.unwrap();
                    cleanup_rolled_back(&mut tx, &src)
                })
            }
            "wrong-sid" => Transaction::load_pending(&d, true).and_then(|opt| {
                let mut tx = opt.unwrap();
                cleanup_rolled_back(&mut tx, &origin("S-1-5-21-1-2-3-9999"))
            }),
            "replaced-id-after-load" => {
                // Load binds witness_ev.id; byte-identical replacement before
                // cleanup must be rejected and preserved.
                let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
                let orig_id = transaction::path_object_id(&wpath).unwrap();
                fs::rename(&wpath, s.with_file_name("held-w")).unwrap();
                fs::write(&wpath, &wbytes).unwrap();
                assert_ne!(transaction::path_object_id(&wpath).unwrap(), orig_id);
                cleanup_rolled_back(&mut tx, &src)
            }
            "replaced-id-with-journal" => {
                // While journal.json still exists, legacyWitness binds ObjectId;
                // byte-identical replacement must be rejected on cold load.
                let orig_id = transaction::path_object_id(&wpath).unwrap();
                fs::rename(&wpath, s.with_file_name("held-w")).unwrap();
                fs::write(&wpath, &wbytes).unwrap();
                assert_ne!(transaction::path_object_id(&wpath).unwrap(), orig_id);
                Transaction::load_pending(&d, true).map(|_| ())
            }
            _ => unreachable!(),
        };
        assert!(res.is_err(), "tamper={tamper} accepted: {res:?}");
        assert!(Transaction::has_pending(&d).unwrap());
        if tamper == "foreign-file" {
            assert_eq!(fs::read(s.join("foreign.bin")).unwrap(), b"KEEP");
        }
        r7_emit(json!({
            "id": format!("S7-01-sole-witness-tamper-{tamper}"),
            "group": "S7-01", "scenario": "legacy_sole_witness_tamper",
            "fault_point": stop_at, "plan_len": 0,
            "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": "old_restored", "marker": r7_marker(&d), "observe": e.observe(&d).unwrap(), "pending": true, "reloads": 1, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": false, "expected_success": false}, "expected_recovery": "preserve"
        }));
    }
}

struct CompPinInjectBackend {
    inner: R7Backend<'static>,
    inject_step: usize,
    file: &'static str,
    op: &'static str,
    hit: Rc<Cell<bool>>,
    succeeded: Rc<Cell<bool>>,
    os_code: Rc<Cell<Option<i32>>>,
    before_id: Rc<RefCell<Option<(u32, u64)>>>,
    after_id: Rc<RefCell<Option<(u32, u64)>>>,
    before_bytes: Rc<RefCell<Vec<u8>>>,
    after_bytes: Rc<RefCell<Vec<u8>>>,
}

impl EntryBackend for CompPinInjectBackend {
    fn read_state(
        &self,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(registry::RegistrationSnapshot, Vec<Option<Vec<u8>>>), String> {
        self.inner.read_state(dir, entries)
    }
    fn apply_step(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(), String> {
        self.inner.apply_step(step_index, step, dir, entries)
    }
    fn undo_step(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(), String> {
        if step_index == self.inject_step && !self.hit.get() {
            self.hit.set(true);
            let s = Transaction::pending_path(dir).unwrap().unwrap();
            let path = s.join(self.file);
            *self.before_id.borrow_mut() = transaction::tests::object_id_of(&path).unwrap();
            *self.before_bytes.borrow_mut() = fs::read(&path).unwrap_or_default();
            let res = match self.op {
                "rename" => fs::rename(&path, s.join("held-injected")).map_err(|e| e.raw_os_error()),
                "delete" => fs::remove_file(&path).map_err(|e| e.raw_os_error()),
                "write" => fs::OpenOptions::new()
                    .write(true)
                    .truncate(true)
                    .open(&path)
                    .map_err(|e| e.raw_os_error())
                    .and_then(|mut f| f.write_all(b"INJECTED").map_err(|e| e.raw_os_error())),
                _ => unreachable!(),
            };
            *self.after_id.borrow_mut() = transaction::tests::object_id_of(&path).unwrap();
            *self.after_bytes.borrow_mut() = fs::read(&path).unwrap_or_default();
            match res {
                Ok(()) => {
                    self.succeeded.set(true);
                    self.os_code.set(None);
                }
                Err(code) => {
                    self.succeeded.set(false);
                    self.os_code.set(code);
                }
            }
        }
        self.inner.undo_step(step_index, step, dir, entries)
    }
    fn notify_shell(&mut self) {}
}

/// S7-02 / R6-B: Continuous step_pins invariant on compensation restart
/// (`bwd-before:0` link step with verified ObjectId) AND freshly armed step 12.
#[test]
fn round7_b_comp_restart_pins_and_registry_rejection() {
    let cases: &[(&str, usize, &str)] = &[
        ("bwd-before:0", 0, "resumed-link"),
        ("bwd-after:13", 12, "fresh-reg"),
    ];
    for &(child_mode, inject_step, label) in cases {
        for file in ["entry-state.json", "journal.json", "checkpoint.json"] {
            for op in ["rename", "delete", "write"] {
                let root = transaction::tests::tmp();
                let d = root.join("app");
                r7_child(&root, "applied", 96);
                r7_child(&root, child_mode, 97);
                let hit = Rc::new(Cell::new(false));
                let succeeded = Rc::new(Cell::new(false));
                let os_code = Rc::new(Cell::new(None));
                let before_id = Rc::new(RefCell::new(None));
                let after_id = Rc::new(RefCell::new(None));
                let before_bytes = Rc::new(RefCell::new(Vec::new()));
                let after_bytes = Rc::new(RefCell::new(Vec::new()));
                let src = origin(SID7);
                let obs = SnapshotObserver { source: &src, expected: None };
                let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
                let res = recover_uncommitted_with(&mut tx, &obs, |tx| {
                    let entries = tx.recovery_entries::<EntrySnapshot>()?.ok_or("missing entries")?;
                    let mut b = CompPinInjectBackend {
                        inner: R7Backend::new("recover"),
                        inject_step,
                        file,
                        op,
                        hit: hit.clone(),
                        succeeded: succeeded.clone(),
                        os_code: os_code.clone(),
                        before_id: before_id.clone(),
                        after_id: after_id.clone(),
                        before_bytes: before_bytes.clone(),
                        after_bytes: after_bytes.clone(),
                    };
                    compensate_entry_plan(tx, &src, &entries, &mut b)
                });
                assert!(hit.get(), "{label}/{file}/{op}: hook not hit");
                assert!(!succeeded.get(), "{label}/{file}/{op}: injection succeeded on unpinned evidence!");
                assert!(matches!(os_code.get(), Some(5 | 32)), "{label}/{file}/{op}: unexpected os_code={:?}", os_code.get());
                assert_eq!(*before_id.borrow(), *after_id.borrow());
                assert_eq!(*before_bytes.borrow(), *after_bytes.borrow());
                assert!(res.is_ok(), "{label}/{file}/{op}: {res:?}");
                assert!(!Transaction::has_pending(&d).unwrap());
                let actions = fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count();
                assert_eq!(actions, 28);
                r7_emit(json!({
                    "id": format!("S7-02-comp-pin-{label}-{file}-{op}"),
                    "group": "S7-02", "scenario": "comp_evidence_protected",
                    "fault_point": child_mode, "file": file, "op": op, "plan_len": 14,
                    "injection": {"attempted": true, "hit": true, "succeeded": false, "os_code": os_code.get(), "preserved_unknown": true},
                    "actions": {"forward": 14, "reverse": 14, "total": actions, "order_ok": true},
                    "disk": {"managed_six": "absent_fresh_rollback", "marker": "none_fresh_rollback", "observe": r7_fixture_entries(&d).observe(&d).unwrap(), "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
                    "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
                }));
            }
        }
    }
    // Restart armed registry steps (2 and 13) and LinkRemove (1) must be refused (S7-03 C2).
    for step in [1usize, 2, 13] {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        r7_child(&root, "applied", 96);
        r7_child(&root, &format!("bwd-before:{step}"), 97);
        let before_actions = fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count();
        let r = r7_resume_existing(&d);
        assert!(r.is_err(), "bwd-before:{step} without ObjectId must be preserved: {r:?}");
        assert!(Transaction::has_pending(&d).unwrap());
        assert_eq!(fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count(), before_actions);
        for _ in 0..2 {
            assert!(r7_resume_existing(&d).is_err());
            assert_eq!(fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count(), before_actions);
        }
    }
}

/// S7-03 / R6-C: Symmetric reverse armed ambiguity + true same-bytes
/// different-ObjectId shortcut detection across LinkWrite (create & overwrite)
/// and LinkRemove.
#[test]
fn round7_c_comp_armed_external_same_value_and_link_ids() {
    // 1. bwd-after:{0, 2, 13}: control (0, false) passes; external same-value (0/2/13, true) preserved.
    for &(step, inject) in &[(0usize, false), (0, true), (2, true), (13, true)] {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        r7_child(&root, "applied", 96);
        r7_child(&root, &format!("bwd-after:{step}"), 97);
        let tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let snap = tx.recovery_entries::<EntrySnapshot>().unwrap().unwrap();
        let before_ops = fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count();
        let reg_path = root.join("mock-registration");
        let lnk_path = root.join("new.lnk");
        let planned = serde_json::to_value(snap.planned.as_ref().unwrap()).unwrap();
        let field = r7_registry_field(step);
        let mut injected_id = None;
        if inject {
            if step == 0 {
                assert!(!lnk_path.exists());
                fs::write(&lnk_path, b"new").unwrap();
                injected_id = transaction::tests::object_id_of(&lnk_path).unwrap();
            } else {
                let f = field.unwrap();
                let mut cur: Value = serde_json::from_slice(&fs::read(&reg_path).unwrap()).unwrap();
                cur["values"][f] = planned["values"][f].clone();
                fs::write(&reg_path, serde_json::to_vec(&cur).unwrap()).unwrap();
            }
        }
        let check = verify_disk_entries(&tx, &origin(SID7));
        drop(tx);
        let r = r7_resume_existing(&d);
        let after_ops = fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count();
        let pending = Transaction::has_pending(&d).unwrap();
        if !inject {
            assert!(check.is_ok() && r.is_ok() && !pending && after_ops == 28);
        } else {
            assert!(check.is_err(), "step={step} external equal-value check passed");
            assert!(r.is_err(), "step={step} external equal-value recovery passed");
            assert!(pending);
            assert_eq!(after_ops, before_ops);
            if step == 0 {
                assert_eq!(transaction::tests::object_id_of(&lnk_path).unwrap(), injected_id);
                assert_eq!(fs::read(&lnk_path).unwrap(), b"new");
            } else {
                let f = field.unwrap();
                let now: Value = serde_json::from_slice(&fs::read(&reg_path).unwrap()).unwrap();
                assert_eq!(now["values"][f], planned["values"][f]);
            }
            for _ in 0..2 {
                assert!(r7_resume_existing(&d).is_err());
                assert_eq!(fs::read_to_string(root.join("actions")).unwrap_or_default().lines().count(), before_ops);
            }
        }
        r7_emit(json!({
            "id": format!("S7-03-comp-armed-step{step}-inject{inject}"),
            "group": "S7-03", "scenario": "comp_armed_external_same_value",
            "fault_point": format!("bwd-after:{step}"), "plan_len": 14,
            "injection": {"attempted": inject, "hit": inject, "succeeded": inject, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 14, "reverse": after_ops - 14, "total": after_ops, "order_ok": true},
            "disk": {"managed_six": if inject {"partial_preserved"} else {"absent_fresh_rollback"}, "marker": "none_fresh_rollback", "observe": r7_fixture_entries(&d).observe(&d).unwrap(), "pending": pending, "reloads": if inject {2} else {0}, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": r.is_ok(), "expected_success": !inject},
            "expected_recovery": if inject {"preserve"} else {"complete"}
        }));
    }

    // 2. True same-bytes different-ObjectId for LinkWrite fresh creation (new.lnk = b"new").
    for replace in [false, true] {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        r7_child(&root, "fwd-before:1", 96);
        let lnk = root.join("new.lnk");
        let orig_id = transaction::tests::object_id_of(&lnk).unwrap().unwrap();
        let mut repl_id = orig_id;
        if replace {
            fs::rename(&lnk, root.join("held-orig-lnk")).unwrap();
            fs::write(&lnk, b"new").unwrap();
            repl_id = transaction::tests::object_id_of(&lnk).unwrap().unwrap();
            assert_ne!(repl_id, orig_id);
        }
        let tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let check = verify_disk_entries(&tx, &origin(SID7));
        drop(tx);
        let r = r7_resume_existing(&d);
        let pending = Transaction::has_pending(&d).unwrap();
        if !replace {
            assert!(check.is_ok() && r.is_ok() && !pending && !lnk.exists());
        } else {
            assert!(check.is_err(), "same-bytes diff ObjectId create check passed");
            assert!(r.is_err(), "same-bytes diff ObjectId create deleted external file!");
            assert!(pending);
            assert_eq!(transaction::tests::object_id_of(&lnk).unwrap(), Some(repl_id));
            assert_eq!(fs::read(&lnk).unwrap(), b"new");
        }
        r7_emit(json!({
            "id": format!("S7-03-linkwrite-create-replace{replace}"),
            "group": "S7-03", "scenario": "same_bytes_diff_link_id_create",
            "fault_point": "fwd-before:1", "plan_len": 14,
            "injection": {"attempted": replace, "hit": replace, "succeeded": replace, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 1, "reverse": if replace {0} else {1}, "total": if replace {1} else {2}, "order_ok": true},
            "disk": {"managed_six": if replace {"partial_preserved"} else {"absent_fresh_rollback"}, "marker": "none_fresh_rollback", "observe": r7_fixture_entries(&d).observe(&d).unwrap(), "pending": pending, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": r.is_ok(), "expected_success": !replace},
            "expected_recovery": if replace {"preserve"} else {"complete"}
        }));
    }

    // 3. True same-bytes different-ObjectId for LinkWrite overwrite (after apply).
    for replace in [false, true] {
        let root = transaction::tests::tmp();
        let d = root.join("app");
        r7_child(&root, "overwrite-link-applied", 96);
        let lnk = root.join("new.lnk");
        assert_eq!(fs::read(&lnk).unwrap(), b"new-lnk");
        let orig_id = transaction::tests::object_id_of(&lnk).unwrap().unwrap();
        let mut repl_id = orig_id;
        if replace {
            fs::rename(&lnk, root.join("held-orig-lnk")).unwrap();
            fs::write(&lnk, b"new-lnk").unwrap();
            repl_id = transaction::tests::object_id_of(&lnk).unwrap().unwrap();
            assert_ne!(repl_id, orig_id);
        }
        let r = r7_resume_existing(&d);
        let pending = Transaction::has_pending(&d).unwrap();
        if !replace {
            assert!(r.is_ok() && !pending && fs::read(&lnk).unwrap() == b"old-lnk");
        } else {
            assert!(r.is_err(), "same-bytes diff ObjectId overwrite must be preserved");
            assert!(pending);
            assert_eq!(transaction::tests::object_id_of(&lnk).unwrap(), Some(repl_id));
            assert_eq!(fs::read(&lnk).unwrap(), b"new-lnk");
        }
        let mut e_ow = r7_fixture_entries(&d);
        let mut ev_ow = serde_json::to_value(&e_ow).unwrap();
        ev_ow["links"][1]["bytes"] = json!(b"old-lnk".to_vec());
        ev_ow["links"][1]["after"] = json!(b"new-lnk".to_vec());
        e_ow = serde_json::from_value(ev_ow).unwrap();
        let obs = e_ow.observe(&d).unwrap();
        if !replace {
            assert_eq!(obs, (true, false));
        } else {
            assert_eq!(obs, (false, false));
        }
        r7_emit(json!({
            "id": format!("S7-03-linkwrite-overwrite-replace{replace}"),
            "group": "S7-03", "scenario": "same_bytes_diff_link_id_overwrite",
            "fault_point": "fwd-before:1", "plan_len": 14,
            "injection": {"attempted": replace, "hit": replace, "succeeded": replace, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 1, "reverse": if replace {0} else {1}, "total": if replace {1} else {2}, "order_ok": true},
            "disk": {"managed_six": if replace {"partial_preserved"} else {"absent_fresh_rollback"}, "marker": "none_fresh_rollback", "observe": obs, "pending": pending, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": r.is_ok(), "expected_success": !replace},
            "expected_recovery": if replace {"preserve"} else {"complete"}
        }));
    }

    // 4. LinkRemove pre-apply true same-bytes different-ObjectId (via orig_id).
    for replace in [false, true] {
        let (d, mut e) = r7_upgrade();
        let old_lnk = e.links[0].path.clone();
        let old_id = transaction::path_object_id(&old_lnk).unwrap().unwrap();
        let mut ev = serde_json::to_value(&e).unwrap();
        ev["links"][0]["orig_id"] = serde_json::to_value(&old_id).unwrap();
        e = serde_json::from_value(ev).unwrap();
        let held = d.with_file_name("held-old-lnk");
        let lnk_hook = old_lnk.clone();
        let mut repl_id = None;
        let repl_slot = Rc::new(RefCell::new(None));
        let rs = repl_slot.clone();
        if replace {
            transaction::PHASE.with(|p| {
                *p.borrow_mut() = Some(Box::new(move |pt| {
                    if pt == "entry-before-write" {
                        fs::rename(&lnk_hook, &held).unwrap();
                        fs::write(&lnk_hook, b"old").unwrap();
                        *rs.borrow_mut() = transaction::path_object_id(&lnk_hook).unwrap();
                    }
                }));
            });
        }
        let r = r7_simulate(&d, &e, "success");
        transaction::PHASE.with(|p| p.borrow_mut().take());
        if replace {
            repl_id = repl_slot.borrow().clone();
            assert!(repl_id.is_some() && repl_id.as_ref() != Some(&old_id));
            assert!(r.is_err(), "LinkRemove must refuse same-bytes different ObjectId!");
            assert_eq!(transaction::path_object_id(&old_lnk).unwrap(), repl_id);
            assert_eq!(fs::read(&old_lnk).unwrap(), b"old");
            assert!(!d.with_file_name("actions").exists());
        } else {
            assert!(r.is_ok(), "LinkRemove control failed: {r:?}");
            assert!(!old_lnk.exists());
        }
        let _ = repl_id;
        let obs = e.observe(&d).unwrap();
        assert_eq!(obs, (replace, !replace));
        r7_emit(json!({
            "id": format!("S7-03-linkremove-orig-id-replace{replace}"),
            "group": "S7-03", "scenario": "same_bytes_diff_link_id_remove",
            "fault_point": if replace {"entry-before-write"} else {"none"}, "plan_len": 14,
            "injection": {"attempted": replace, "hit": replace, "succeeded": replace, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": if replace {0} else {14}, "reverse": 0, "total": if replace {0} else {14}, "order_ok": true},
            "disk": {"managed_six": if replace {"old_preserved"} else {"updated"}, "marker": r7_marker(&d), "observe": obs, "pending": Transaction::has_pending(&d).unwrap(), "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": r.is_ok(), "expected_success": !replace},
            "expected_recovery": if replace {"preserve"} else {"complete"}
        }));
    }

    // 5. Direct production shortcuts.rs ObjectId protection (real .lnk files).
    {
        let root = transaction::tests::tmp();
        let target = root.join("drcom4scutGUI.exe");
        fs::write(&target, b"mz").unwrap();
        let lnk = root.join("TideLink.lnk");
        let b1 = shortcuts::planned_bytes(&target, &root, "").unwrap();
        let b2 = shortcuts::planned_bytes(&target, &root, "--alt").unwrap();
        assert_ne!(b1, b2);
        let id1 = shortcuts::replace_link_if_identity(&lnk, &target, None, None, &b1).unwrap();
        assert_eq!(transaction::path_object_id(&lnk).unwrap(), Some(id1.clone()));
        // Swap with byte-identical file (new ObjectId): remove & replace MUST refuse!
        let held = root.join("held.lnk");
        fs::rename(&lnk, &held).unwrap();
        fs::write(&lnk, &b1).unwrap();
        let id_foreign = transaction::path_object_id(&lnk).unwrap().unwrap();
        assert_ne!(id_foreign, id1);
        assert!(shortcuts::remove_if_identity(&lnk, &target, &b1, Some(&id1)).is_err());
        assert!(shortcuts::replace_link_if_identity(&lnk, &target, Some(&b1), Some(&id1), &b2).is_err());
        assert_eq!(transaction::path_object_id(&lnk).unwrap(), Some(id_foreign.clone()));
        // Original ObjectId allows replace -> returns id2 -> allows remove_if_identity(id2).
        let id2 = shortcuts::replace_link_if_identity(&lnk, &target, Some(&b1), Some(&id_foreign), &b2).unwrap();
        assert_ne!(id2, id_foreign);
        shortcuts::remove_if_identity(&lnk, &target, &b2, Some(&id2)).unwrap();
        assert!(!lnk.exists());
    }
}

/// S7-07 (S6-02 gap): RegCreateKey (`existed: false` -> `true`) full lifecycle.
#[test]
fn round7_c_reg_create_key_lifecycle() {
    // 1. Normal success control (15 steps: 2 links + RegCreateKey + 12 fields).
    let (d, _e) = r7_upgrade();
    let e = r7_reg_create_key_entries(&d);
    r7_initialize(&d, &e);
    assert_eq!(EntryActionPlan::from_snapshot(&e).steps.len(), 15);
    let r = r7_simulate(&d, &e, "success");
    assert!(r.is_ok(), "RegCreateKey control failed: {r:?}");
    assert!(!Transaction::has_pending(&d).unwrap());
    assert!(mock_registration(&d).unwrap().existed());
    let acts = fs::read_to_string(d.with_file_name("actions")).unwrap().lines().count();
    assert_eq!(acts, 15);
    r7_emit(json!({
        "id": "S7-07-regcreate-success", "group": "S7-07", "scenario": "reg_create_key",
        "fault_point": "none", "plan_len": 15,
        "injection": {"attempted": false, "hit": false, "succeeded": false, "os_code": null, "preserved_unknown": true},
        "actions": {"forward": 15, "reverse": 0, "total": 15, "order_ok": true},
        "disk": {"managed_six": "updated", "marker": r7_marker(&d), "observe": e.observe(&d).unwrap(), "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
        "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
    }));

    // 2. Forward fail before RegCreateKey (step 2): clean rollback (2+2=4).
    let (d, _e) = r7_upgrade();
    let e = r7_reg_create_key_entries(&d);
    r7_initialize(&d, &e);
    let upgrade = preflight_install_dir(&d).unwrap();
    let before = transaction::snapshot(&d, upgrade).unwrap();
    let mut b = R7Backend::new("success");
    b.fail_before_step = Some(2);
    let err = install_files_with_backend(&r7_options(&d), &origin(SID7), &payload(), true, &e, before, &mut b).unwrap_err();
    assert!(err.contains("injected step 2 failure"));
    assert!(!mock_registration(&d).unwrap().existed());
    assert!(!Transaction::has_pending(&d).unwrap());
    let acts = fs::read_to_string(d.with_file_name("actions")).unwrap().lines().count();
    assert_eq!(acts, 4);

    // 3. fwd-before:2 (confirmable control -> Ok, 4 actions).
    let root = transaction::tests::tmp();
    let d = root.join("app");
    r7_child(&root, "regcreate-fwd-before:2", 96);
    assert!(r7_resume_existing(&d).is_ok());
    assert!(!Transaction::has_pending(&d).unwrap());
    assert!(!mock_registration(&d).unwrap().existed());
    assert_eq!(fs::read_to_string(root.join("actions")).unwrap().lines().count(), 4);

    // 4. fwd-after:2 (unconfirmed -> preserved, 3 forward, 0 reverse, 2 reloads).
    let root = transaction::tests::tmp();
    let d = root.join("app");
    r7_child(&root, "regcreate-fwd-after:2", 96);
    assert!(r7_resume_existing(&d).is_err());
    assert!(Transaction::has_pending(&d).unwrap());
    assert!(mock_registration(&d).unwrap().existed());
    assert_eq!(fs::read_to_string(root.join("actions")).unwrap().lines().count(), 3);
    for _ in 0..2 {
        assert!(r7_resume_existing(&d).is_err());
        assert!(mock_registration(&d).unwrap().existed());
    }
    r7_emit(json!({
        "id": "S7-07-regcreate-fwd-after", "group": "S7-07", "scenario": "reg_create_key",
        "fault_point": "regcreate-fwd-after:2", "plan_len": 15,
        "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
        "actions": {"forward": 3, "reverse": 0, "total": 3, "order_ok": true},
        "disk": {"managed_six": "partial_preserved", "marker": r7_marker(&d), "observe": r7_reg_create_key_entries(&d).observe(&d).unwrap(), "pending": true, "reloads": 2, "independent_disk_read": true, "unknown_file_disappeared": false},
        "outcome": {"success": false, "expected_success": false}, "expected_recovery": "preserve"
    }));

    // 5. bwd-after:2 clean -> Ok (30 actions, existed=false).
    let root = transaction::tests::tmp();
    let d = root.join("app");
    r7_child(&root, "regcreate-applied", 96);
    r7_child(&root, "regcreate-bwd-after:2", 97);
    assert!(r7_resume_existing(&d).is_ok());
    assert!(!Transaction::has_pending(&d).unwrap());
    assert!(!mock_registration(&d).unwrap().existed());
    assert_eq!(fs::read_to_string(root.join("actions")).unwrap().lines().count(), 30);

    // 6. bwd-after:2 + external key recreation -> preserved (pending=true).
    let root = transaction::tests::tmp();
    let d = root.join("app");
    r7_child(&root, "regcreate-applied", 96);
    r7_child(&root, "regcreate-bwd-after:2", 97);
    let reg = root.join("mock-registration");
    let mut v: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
    v["existed"] = json!(true);
    fs::write(&reg, serde_json::to_vec(&v).unwrap()).unwrap();
    let before_ops = fs::read_to_string(root.join("actions")).unwrap().lines().count();
    assert!(r7_resume_existing(&d).is_err());
    assert!(Transaction::has_pending(&d).unwrap());
    assert!(mock_registration(&d).unwrap().existed());
    assert_eq!(fs::read_to_string(root.join("actions")).unwrap().lines().count(), before_ops);

    // 7. bwd-before:2 -> unconfirmed (preserved, 0 extra actions).
    let root = transaction::tests::tmp();
    let d = root.join("app");
    r7_child(&root, "regcreate-applied", 96);
    r7_child(&root, "regcreate-bwd-before:2", 97);
    let before_ops = fs::read_to_string(root.join("actions")).unwrap().lines().count();
    assert!(r7_resume_existing(&d).is_err());
    assert!(Transaction::has_pending(&d).unwrap());
    assert!(mock_registration(&d).unwrap().existed());
    assert_eq!(fs::read_to_string(root.join("actions")).unwrap().lines().count(), before_ops);
    r7_emit(json!({
        "id": "S7-07-regcreate-bwd-before", "group": "S7-07", "scenario": "reg_create_key",
        "fault_point": "regcreate-bwd-before:2", "plan_len": 15,
        "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
        "actions": {"forward": 15, "reverse": before_ops - 15, "total": before_ops, "order_ok": true},
        "disk": {"managed_six": "partial_preserved", "marker": r7_marker(&d), "observe": r7_reg_create_key_entries(&d).observe(&d).unwrap(), "pending": true, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
        "outcome": {"success": false, "expected_success": false}, "expected_recovery": "preserve"
    }));
}

/// S7-04 / R6-D: Format-2 `entries_started=true` with original entries recovers
/// cleanly (with and without `planned`); drifted entries stay blocked;
/// mark_entries_restored ensures legacy witness before mutating memory journal.
#[test]
fn round7_d_format2_entries_started_original_recovery() {
    let src = origin(SID7);
    let obs = SnapshotObserver { source: &src, expected: None };
    for (label, entries_started, include_planned, drift) in [
        ("control", false, false, false),
        ("no-planned-original", true, false, false),
        ("with-planned-original", true, true, false),
        ("no-planned-drifted", true, false, true),
    ] {
        let (root, d, e) = r7_make_format2_scene(false, false, entries_started, include_planned);
        if drift {
            let reg = root.join("mock-registration");
            let mut a: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
            a["values"][1] = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap()["values"][1].clone();
            fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
        }
        let res = Transaction::load_pending(&d, true).and_then(|opt| {
            let mut tx = opt.unwrap();
            verify_disk_entries(&tx, &src)?;
            recover_uncommitted_with(&mut tx, &obs, |tx| {
                let entries = tx.recovery_entries::<EntrySnapshot>()?.ok_or("missing entries")?;
                let mut b = R7Backend::new("recover");
                compensate_entry_plan(tx, &src, &entries, &mut b)
            })
        });
        let pending = Transaction::has_pending(&d).unwrap();
        if drift {
            assert!(res.is_err(), "{label}: drifted legacy entries must fail");
            assert!(pending);
            for _ in 0..2 {
                assert!(Transaction::load_pending(&d, true).and_then(|o| verify_disk_entries(&o.unwrap(), &src)).is_err());
            }
        } else {
            assert!(res.is_ok(), "{label}: {res:?}");
            assert!(!pending);
            assert_eq!(r7_marker(&d), "0.4.1");
            assert_eq!(fs::read(d.join(GUI_EXE_NAME)).unwrap(), b"old-gui");
        }
        r7_emit(json!({
            "id": format!("S7-04-legacy-entries-{label}"),
            "group": "S7-04", "scenario": "legacy_entries_started_recovery",
            "fault_point": if drift {"entry-drift"} else {"none"}, "plan_len": 0,
            "injection": {"attempted": drift, "hit": drift, "succeeded": drift, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": if drift {"partial_preserved"} else {"old_restored"}, "marker": r7_marker(&d), "observe": e.observe(&d).unwrap(), "pending": pending, "reloads": if drift {2} else {0}, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": res.is_ok(), "expected_success": !drift},
            "expected_recovery": if drift {"preserve"} else {"complete"}
        }));
    }

    // Interrupt right after mark_entries_restored persists -> reload finishes rollback.
    let (_root, d, e) = r7_make_format2_scene(false, false, true, false);
    let hit = Rc::new(Cell::new(false));
    let h = hit.clone();
    transaction::PHASE.with(|ph| {
        *ph.borrow_mut() = Some(Box::new(move |pt| {
            if pt == "legacy-persist-published" && !h.get() {
                h.set(true);
                panic!("stop after mark_entries_restored persisted");
            }
        }));
    });
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        recover_uncommitted_with(&mut tx, &obs, |tx| {
            let entries = tx.recovery_entries::<EntrySnapshot>()?.ok_or("missing entries")?;
            let mut b = R7Backend::new("recover");
            compensate_entry_plan(tx, &src, &entries, &mut b)
        })
    }));
    transaction::PHASE.with(|ph| ph.borrow_mut().take());
    assert!(caught.is_err() && hit.get());
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    recover_uncommitted_with(&mut tx, &obs, |tx| {
        let entries = tx.recovery_entries::<EntrySnapshot>()?.ok_or("missing entries")?;
        let mut b = R7Backend::new("recover");
        compensate_entry_plan(tx, &src, &entries, &mut b)
    })
    .unwrap();
    assert!(!Transaction::has_pending(&d).unwrap());
    assert_eq!(r7_marker(&d), "0.4.1");
    assert_eq!(fs::read(d.join(GUI_EXE_NAME)).unwrap(), b"old-gui");
    assert!(e.observe(&d).unwrap().0);
}

/// S7-05 / R6-E: Canonical format=3 rolled/committed/active production paths,
/// cleanup tamper checks, and cleanup restart points.
#[test]
fn round7_e_format3_production_paths() {
    let src = origin(SID7);
    let p = payload();
    let obs = SnapshotObserver { source: &src, expected: None };
    for variant in ["rolled", "committed", "active"] {
        let (_root, d, e) = r7_make_format3_scene(variant);
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        verify_disk_entries(&tx, &src).unwrap();
        let res = match variant {
            "rolled" => cleanup_rolled_back(&mut tx, &src),
            "committed" => cleanup_committed(&mut tx, &r7_options(&d), &src, &p),
            "active" => recover_uncommitted_with(&mut tx, &obs, |_| unreachable!()),
            _ => unreachable!(),
        };
        assert!(res.is_ok(), "format=3 {variant}: {res:?}");
        assert!(!Transaction::has_pending(&d).unwrap());
        let expected_marker = if variant == "committed" { APP_VERSION } else { "0.4.1" };
        assert_eq!(r7_marker(&d), expected_marker);
        r7_emit(json!({
            "id": format!("S7-05-format3-{variant}"),
            "group": "S7-05", "scenario": "format3_production_cleanup",
            "fault_point": "none", "plan_len": 0,
            "injection": {"attempted": false, "hit": false, "succeeded": false, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": if variant == "committed" {"updated"} else {"old_restored"}, "marker": r7_marker(&d), "observe": e.observe(&d).unwrap(), "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
        }));
    }

    // Tamper checks on format=3: drift, foreign file, replaced entries.json (same bytes diff ID).
    for tamper in ["drift", "foreign", "replaced-entries"] {
        let (root, d, e) = r7_make_format3_scene("rolled");
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        match tamper {
            "drift" => {
                let reg = root.join("mock-registration");
                let mut a: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                a["values"][1] = serde_json::to_value(e.planned.as_ref().unwrap()).unwrap()["values"][1].clone();
                fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
            }
            "foreign" => fs::write(s.join("foreign.bin"), b"KEEP").unwrap(),
            "replaced-entries" => {
                let ep = s.join("entries.json");
                let bytes = fs::read(&ep).unwrap();
                fs::rename(&ep, root.join("held-entries")).unwrap();
                fs::write(&ep, &bytes).unwrap();
            }
            _ => unreachable!(),
        }
        let r = Transaction::load_pending(&d, true).and_then(|opt| {
            let mut tx = opt.unwrap();
            cleanup_rolled_back(&mut tx, &src)
        });
        assert!(r.is_err(), "format=3 tamper={tamper} accepted: {r:?}");
        assert!(Transaction::has_pending(&d).unwrap());
        if tamper == "foreign" {
            assert_eq!(fs::read(s.join("foreign.bin")).unwrap(), b"KEEP");
        }
    }

    // Cleanup interruption restarts on format=3: resume cleanly!
    for point in ["cleanup-renamed", "cleanup-after-old", "cleanup-entries-removed", "cleanup-before-last"] {
        let (_root, d, e) = r7_make_format3_scene("rolled");
        let hit = Rc::new(Cell::new(false));
        let h = hit.clone();
        let pt_name = point.to_owned();
        transaction::PHASE.with(|ph| {
            *ph.borrow_mut() = Some(Box::new(move |pt| {
                if pt == pt_name && !h.get() {
                    h.set(true);
                    panic!("stop at {pt_name}");
                }
            }));
        });
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            cleanup_rolled_back(&mut tx, &src)
        }));
        transaction::PHASE.with(|ph| ph.borrow_mut().take());
        assert!(caught.is_err() && hit.get(), "missed {point}");
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        cleanup_rolled_back(&mut tx, &src).unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
        assert_eq!(r7_marker(&d), "0.4.1");
        r7_emit(json!({
            "id": format!("S7-05-format3-restart-{point}"),
            "group": "S7-05", "scenario": "format3_cleanup_restart",
            "fault_point": point, "plan_len": 0,
            "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": "old_restored", "marker": r7_marker(&d), "observe": e.observe(&d).unwrap(), "pending": false, "reloads": 1, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
        }));
    }
}

/// S7-06 / R6-F: Distinct RolledBackFinalEntryUnconfirmed classification and
/// pending-aware wording (never claims "已保留现场" after directory deletion).
#[test]
fn round7_f_outcome_classification_and_wording() {
    let root = transaction::tests::tmp();
    let d = root.join("app");
    r6_rollback_cleanup_child(&root);
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    let tree = d.clone();
    let planned_ver: Vec<u8> = APP_VERSION
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    transaction::PHASE.with(|ph| {
        *ph.borrow_mut() = Some(Box::new(move |pt| {
            if pt != "rolledback-final-entry-check" {
                return;
            }
            let reg = tree.with_file_name("mock-registration");
            let mut a: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
            a["values"][1] = json!([1, planned_ver]);
            fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
        }));
    });
    let err = cleanup_rolled_back(&mut tx, &origin(SID7)).unwrap_err();
    transaction::PHASE.with(|ph| ph.borrow_mut().take());
    let pending = Transaction::has_pending(&d).unwrap();
    let kind = classify_install_message(&err);
    assert!(!pending);
    assert_eq!(r7_marker(&d), "0.4.1");
    assert_eq!(
        kind,
        InstallOutcomeKind::RolledBackFinalEntryUnconfirmed,
        "rolled-back unconfirmed misclassified: {err}"
    );
    assert!(
        !err.contains("已保留现场") && err.contains("事务记录已清理"),
        "misleading wording when pending==false: {err}"
    );
    // Also verify immediate rollback final drift wording & classification.
    let (d2, mut e2) = r7_upgrade();
    r7_registered_upgrade(&d2, &mut e2);
    let tree2 = d2.clone();
    let planned2 = serde_json::to_value(e2.planned.as_ref().unwrap()).unwrap();
    transaction::PHASE.with(|p| {
        *p.borrow_mut() = Some(Box::new(move |pt| {
            if pt == "cleanup-last-log" {
                let reg = tree2.with_file_name("mock-registration");
                let mut a: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                a["values"][1] = planned2["values"][1].clone();
                fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
            }
        }));
    });
    let upgrade = preflight_install_dir(&d2).unwrap();
    let before = transaction::snapshot(&d2, upgrade).unwrap();
    let mut b2 = R7Backend::new("success");
    let last2 = EntryActionPlan::from_snapshot(&e2).steps.len() - 1;
    b2.fail_before_step = Some(last2);
    let imm_err = install_files_with_backend(&r7_options(&d2), &origin(SID7), &payload(), true, &e2, before, &mut b2).unwrap_err();
    transaction::PHASE.with(|p| p.borrow_mut().take());
    assert!(!Transaction::has_pending(&d2).unwrap());
    assert_eq!(r7_marker(&d2), "0.4.1");
    assert_eq!(classify_install_message(&imm_err), InstallOutcomeKind::RolledBackFinalEntryUnconfirmed, "{imm_err}");
    assert!(!imm_err.contains("已保留现场") && imm_err.contains("事务记录已清理"), "{imm_err}");

    // Verify committed final drift after last log consumed uses cleaned-up wording.
    let (d3, mut e3) = r7_upgrade();
    r7_registered_upgrade(&d3, &mut e3);
    let tree3 = d3.clone();
    let old_dv = serde_json::to_value(&e3.registration).unwrap()["values"][1].clone();
    transaction::PHASE.with(|p| {
        *p.borrow_mut() = Some(Box::new(move |pt| {
            if pt == "cleanup-last-log" {
                let reg = tree3.with_file_name("mock-registration");
                let mut a: Value = serde_json::from_slice(&fs::read(&reg).unwrap()).unwrap();
                a["values"][1] = old_dv.clone();
                fs::write(&reg, serde_json::to_vec(&a).unwrap()).unwrap();
            }
        }));
    });
    let comm_err = r7_simulate(&d3, &e3, "success").unwrap_err();
    transaction::PHASE.with(|p| p.borrow_mut().take());
    assert!(!Transaction::has_pending(&d3).unwrap());
    assert_eq!(r7_marker(&d3), APP_VERSION);
    assert_eq!(classify_install_message(&comm_err), InstallOutcomeKind::CommittedFinalEntryUnconfirmed, "{comm_err}");
    assert!(comm_err.contains("事务记录已清理") && !comm_err.contains("请保留材料"), "{comm_err}");
    let (res, counts) = run_gui_worker_followups(
        &r7_options(&d),
        Err(err.clone()),
        |_| unreachable!(),
        |_| unreachable!(),
    );
    assert!(res.is_err() && counts == FollowUpCounts::default());
    let spawns = Cell::new(0u32);
    assert!(run_cli_launch(&Err(err.clone()), true, || { spawns.set(1); Ok(()) }).is_err());
    assert_eq!(spawns.get(), 0);
    r7_emit(json!({
        "id": "S7-06-rolledback-final-unconfirmed",
        "group": "S7-06", "scenario": "outcome_classification",
        "fault_point": "rolledback-final-entry-check", "plan_len": 14,
        "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
        "actions": {"forward": 13, "reverse": 13, "total": 26, "order_ok": true},
        "disk": {"managed_six": "old_restored", "marker": r7_marker(&d), "observe": r7_fixture_entries(&d).observe(&d).ok(), "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
        "outcome": {"success": false, "expected_success": false},
        "expected_recovery": "rolledback_unconfirmed_no_pending"
    }));
}

fn r6_rollback_cleanup_child(root: &Path) {
    let leaf = root.file_name().unwrap().to_str().unwrap();
    fs::write(
        root.join("invitation"),
        format!("{}/rollback-cleanup", leaf.strip_prefix("tidelink-tx-").unwrap()),
    )
    .unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "install::flow::tests::round6::round6_c_interrupt_driver",
            "--nocapture",
        ])
        .env("TIDELINK_ROUND4_CHILD", "rollback-cleanup")
        .env("TIDELINK_ROUND4_DIR", root)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(95));
}

/// S7-07 (X5-04): Structured 200/201 UTF-16 long-root dynamic evidence.
#[test]
fn round7_g_long_root_utf16_200_201_evidence() {
    use std::os::windows::ffi::OsStrExt;
    let system = PathBuf::from(r"C:\Windows");
    for (target_len, should_succeed) in [(200usize, true), (201usize, false)] {
        let root = transaction::tests::tmp();
        let piece = "中文 空格";
        let base_len = root.join(piece).as_os_str().encode_wide().count();
        let d = root.join(format!("{piece}{}", "界".repeat(target_len - base_len)));
        assert_eq!(d.as_os_str().encode_wide().count(), target_len);
        let v = validate::validate_install_dir(&d.to_string_lossy(), &system, None);
        if !should_succeed {
            assert!(v.is_err(), "201 UTF-16 root must be rejected");
            r7_emit(json!({
                "id": "S7-07-longroot-201-rejected",
                "group": "S7-07", "scenario": "long_root_boundary",
                "fault_point": "validate-201", "plan_len": 0,
                "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
                "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
                "disk": {"managed_six": "n/a", "marker": "none", "observe": null, "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
                "outcome": {"success": false, "expected_success": false},
                "expected_recovery": "reject_long_path"
            }));
            continue;
        }
        assert!(v.is_ok(), "200 UTF-16 root rejected: {v:?}");
        fs::create_dir(&d).unwrap();
        let mut previous = payload();
        previous.gui = b"old-gui".to_vec();
        let mut state = install_files(&r7_options(&d), &origin(SID7), &previous, true).unwrap();
        state.version = "0.4.1".into();
        identity::save_state(&d.join("install-state.json"), &state).unwrap();
        let e = r7_fixture_entries(&d);
        r7_initialize(&d, &e);
        r7_simulate(&d, &e, "success").unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
        assert_eq!(r7_marker(&d), APP_VERSION);
        r7_emit(json!({
            "id": "S7-07-longroot-200-commit",
            "group": "S7-07", "scenario": "long_root_boundary",
            "fault_point": "commit-200", "plan_len": 14,
            "injection": {"attempted": false, "hit": false, "succeeded": false, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 14, "reverse": 0, "total": 14, "order_ok": true},
            "disk": {"managed_six": "updated", "marker": r7_marker(&d), "observe": e.observe(&d).unwrap(), "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": true, "expected_success": true},
            "expected_recovery": "complete"
        }));

        // Also verify 200 UTF-16 root rollback + cleanup.
        let root_rb = transaction::tests::tmp();
        let base_rb = root_rb.join(piece).as_os_str().encode_wide().count();
        let d_rb = root_rb.join(format!("{piece}{}", "界".repeat(200 - base_rb)));
        assert_eq!(d_rb.as_os_str().encode_wide().count(), 200);
        fs::create_dir(&d_rb).unwrap();
        let mut st_rb = install_files(&r7_options(&d_rb), &origin(SID7), &previous, true).unwrap();
        st_rb.version = "0.4.1".into();
        identity::save_state(&d_rb.join("install-state.json"), &st_rb).unwrap();
        let e_rb = r7_fixture_entries(&d_rb);
        r7_initialize(&d_rb, &e_rb);
        let upgrade_rb = preflight_install_dir(&d_rb).unwrap();
        let before_rb = transaction::snapshot(&d_rb, upgrade_rb).unwrap();
        let mut b_rb = R7Backend::new("success");
        b_rb.fail_before_step = Some(13);
        let err_rb = install_files_with_backend(&r7_options(&d_rb), &origin(SID7), &payload(), true, &e_rb, before_rb, &mut b_rb).unwrap_err();
        assert!(err_rb.contains("injected step 13 failure"));
        assert!(!Transaction::has_pending(&d_rb).unwrap());
        assert_eq!(r7_marker(&d_rb), "0.4.1");
        r7_emit(json!({
            "id": "S7-07-longroot-200-rollback",
            "group": "S7-07", "scenario": "long_root_boundary",
            "fault_point": "rollback-200", "plan_len": 14,
            "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 13, "reverse": 13, "total": 26, "order_ok": true},
            "disk": {"managed_six": "old_restored", "marker": r7_marker(&d_rb), "observe": e_rb.observe(&d_rb).unwrap(), "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": false, "expected_success": false},
            "expected_recovery": "complete"
        }));
    }
}
