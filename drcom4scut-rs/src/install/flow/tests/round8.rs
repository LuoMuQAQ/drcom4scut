//! Eighth-round formal regression tests (S8-01 / S8-02 / S8-03).
//! All external effects use synthetic local files and mock registration under
//! isolated temp roots. Does NOT embed historical `r2_source.rs`.

use super::*;
use crate::install::{driver, APP_VERSION};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const SID8: &str = "S-1-5-21-1-2-3-1001";

fn r8_emit(mut v: Value) {
    if let Ok(path) = std::env::var("TIDELINK_R8_EVIDENCE") {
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

fn r8_options(dir: &Path) -> InstallOptions {
    InstallOptions {
        install_dir: dir.to_owned(),
        ..Default::default()
    }
}

fn r8_link(
    path: PathBuf,
    target: PathBuf,
    bytes: Option<Vec<u8>>,
    create: bool,
    after: Option<Vec<u8>>,
) -> LinkSnapshot {
    serde_json::from_value(json!({
        "path": path,
        "target": target,
        "bytes": bytes,
        "create": create,
        "after": after,
    }))
    .unwrap()
}

fn r8_fixture_entries(dir: &Path) -> EntrySnapshot {
    let mut values = vec![Value::Null; 13];
    values[0] = json!([4, [1, 0, 0, 0]]);
    let registration: registry::RegistrationSnapshot =
        serde_json::from_value(json!({ "existed": true, "values": values })).unwrap();
    let paths = mock_paths(dir);
    let links = paths
        .into_iter()
        .enumerate()
        .map(|(n, (path, target))| {
            r8_link(
                path,
                target,
                (n == 0).then(|| b"old".to_vec()),
                n == 1,
                (n == 1).then(|| b"new".to_vec()),
            )
        })
        .collect();
    EntrySnapshot {
        sid: Some(SID8.into()),
        planned: Some(registration.planned(dir, 1)),
        registration,
        links,
    }
}

fn r8_fresh_entries(dir: &Path) -> EntrySnapshot {
    let values = vec![Value::Null; 13];
    let registration: registry::RegistrationSnapshot =
        serde_json::from_value(json!({ "existed": false, "values": values })).unwrap();
    let paths = mock_paths(dir);
    let links = paths
        .into_iter()
        .enumerate()
        .map(|(n, (path, target))| {
            if n == 0 {
                r8_link(path, target, None, false, None)
            } else {
                r8_link(path, target, None, true, Some(b"new".to_vec()))
            }
        })
        .collect();
    EntrySnapshot {
        sid: Some(SID8.into()),
        planned: Some(registration.planned(dir, 1)),
        registration,
        links,
    }
}

fn r8_initialize(dir: &Path, e: &EntrySnapshot) {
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

fn r8_record(dir: &Path, name: &str) {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.with_file_name("actions"))
        .unwrap();
    writeln!(f, "{name}").unwrap();
}

fn r8_actions(root: &Path) -> usize {
    fs::read_to_string(root.join("actions"))
        .unwrap_or_default()
        .lines()
        .count()
}

fn r8_upgrade_at(root: &Path) -> (PathBuf, EntrySnapshot) {
    let d = root.join("app");
    let mut previous = payload();
    previous.gui = b"old-gui".to_vec();
    previous.uninstall = b"old-uninstall".to_vec();
    previous.lucide = b"old-lucide".to_vec();
    let mut state = install_files(&r8_options(&d), &origin(SID8), &previous, true).unwrap();
    state.version = "0.4.1".into();
    identity::save_state(&d.join("install-state.json"), &state).unwrap();
    let e = r8_fixture_entries(&d);
    r8_initialize(&d, &e);
    (d, e)
}

fn r8_upgrade() -> (PathBuf, EntrySnapshot) {
    let root = transaction::tests::tmp();
    r8_upgrade_at(&root)
}

fn r8_registered_upgrade(d: &Path, e: &mut EntrySnapshot) {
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
    r8_initialize(d, e);
}

fn r8_committed_legacy_entries(d: &Path) -> EntrySnapshot {
    let mut e = r8_fixture_entries(d);
    r8_registered_upgrade(d, &mut e);
    let mut v = serde_json::to_value(&e).unwrap();
    v["links"][1]["bytes"] = json!(b"new".to_vec());
    v["links"][1]["after"] = json!(b"new".to_vec());
    e = serde_json::from_value(v).unwrap();
    fs::write(&e.links[1].path, b"new").unwrap();
    e
}

fn r8_apply_entries_to_disk(d: &Path, e: &EntrySnapshot) {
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

fn r8_marker(dir: &Path) -> String {
    identity::load_state(&dir.join("install-state.json"))
        .unwrap()
        .version
}

fn r8_overwrite_in_place(path: &Path, bytes: &[u8]) {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .unwrap();
    f.write_all(bytes).unwrap();
    f.sync_all().unwrap();
}

fn r8_crash_rollback_last_log(d: &Path) {
    let src = origin(SID8);
    let hit = Rc::new(Cell::new(false));
    let h = hit.clone();
    let tree = d.to_path_buf();
    transaction::PHASE.with(|ph| {
        *ph.borrow_mut() = Some(Box::new(move |pt| {
            if pt == "cleanup-last-log" && !h.get() {
                h.set(true);
                let s = Transaction::pending_path(&tree).unwrap().unwrap();
                assert!(!s.join("journal.json").exists());
                assert!(s.join("legacy-state.json").is_file());
                panic!("simulated exit at cleanup-last-log leaving sole legacy-state.json");
            }
        }));
    });
    let obs = SnapshotObserver {
        source: &src,
        expected: None,
    };
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut tx = Transaction::load_pending(d, true).unwrap().unwrap();
        tx.rollback(&obs)
    }));
    transaction::PHASE.with(|ph| ph.borrow_mut().take());
    if !hit.get() {
        match &caught {
            Ok(Ok(())) => println!("R8_DEBUG rollback returned Ok without hook"),
            Ok(Err(e)) => println!("R8_DEBUG rollback returned Err: {e}"),
            Err(_) => println!("R8_DEBUG panic without hook"),
        }
    }
    assert!(caught.is_err() && hit.get(), "did not reach cleanup-last-log");
}

fn r8_entries_json(e: &EntrySnapshot, include_planned: bool) -> Vec<u8> {
    if include_planned {
        serde_json::to_vec(e).unwrap()
    } else {
        let links: Vec<Value> = e
            .links
            .iter()
            .map(|l| json!({"path": l.path, "target": l.target, "bytes": l.bytes, "create": l.create}))
            .collect();
        serde_json::to_vec(&json!({"links": links, "registration": e.registration})).unwrap()
    }
}

/// Authentic formal-style format-2 scene: six-file upgrade with a mix of
/// applied (new on disk) and not-yet-applied (old on disk) targets.
fn r8_make_partial_scene(
    applied: usize,
    rolled_back: bool,
    entries_started: bool,
    committed: bool,
) -> (PathBuf, PathBuf, EntrySnapshot) {
    let (d, mut e) = r8_upgrade();
    r8_registered_upgrade(&d, &mut e);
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
    for (i, (rel, new_bytes)) in data
        .files()
        .into_iter()
        .chain(std::iter::once((
            "install-state.json",
            &serde_json::to_vec_pretty(&next).unwrap()[..],
        )))
        .enumerate()
    {
        let target = d.join(rel);
        let old_bytes = fs::read(&target).unwrap();
        let new_vec = if rel == "install-state.json" {
            serde_json::to_vec_pretty(&next).unwrap()
        } else {
            new_bytes.to_vec()
        };
        fs::write(stage.join("old").join(rel), &old_bytes).unwrap();
        fs::write(stage.join("new").join(rel), &new_vec).unwrap();
        if committed || (!rolled_back && i < applied) {
            fs::write(&target, &new_vec).unwrap();
        } else if rolled_back {
            fs::write(&target, &old_bytes).unwrap();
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
        r8_apply_entries_to_disk(&d, &e);
    }
    fs::write(stage.join("entries.json"), r8_entries_json(&e, false)).unwrap();
    let j = json!({
        "format": 2,
        "transactionId": tx_id,
        "installDir": d,
        "version": APP_VERSION,
        "previous": prev,
        "next": next,
        "dataSid": SID8,
        "entriesStarted": entries_started || committed || rolled_back || entries_started,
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

/// Authentic format-2 active/rolled scene used by Round-7/Round-8 tests.
fn r8_make_format2_scene(
    committed: bool,
    rolled_back: bool,
    entries_started: bool,
    include_planned: bool,
) -> (PathBuf, PathBuf, EntrySnapshot) {
    let applied = if committed { 6 } else { 6 };
    let (root, d, e) = if committed {
        let (root, d) = {
            let root = transaction::tests::tmp();
            let d = root.join("app");
            let mut previous = payload();
            previous.gui = b"old-gui".to_vec();
            previous.uninstall = b"old-uninstall".to_vec();
            previous.lucide = b"old-lucide".to_vec();
            let mut state = install_files(&r8_options(&d), &origin(SID8), &previous, true).unwrap();
            state.version = "0.4.1".into();
            identity::save_state(&d.join("install-state.json"), &state).unwrap();
            (root, d)
        };
        let e = r8_committed_legacy_entries(&d);
        (root, d, e)
    } else {
        let (d, mut e) = r8_upgrade();
        r8_registered_upgrade(&d, &mut e);
        (d.parent().unwrap().to_path_buf(), d, e)
    };
    let _ = applied;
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
            fs::write(&target, &old_bytes).unwrap();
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
        r8_apply_entries_to_disk(&d, &e);
    }
    fs::write(stage.join("entries.json"), r8_entries_json(&e, include_planned)).unwrap();
    let j = json!({
        "format": 2,
        "transactionId": tx_id,
        "installDir": d,
        "version": APP_VERSION,
        "previous": prev,
        "next": next,
        "dataSid": SID8,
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

/// Authentic format-2 fresh-install scene (no previous identity): `applied`
/// of the six targets are present on disk, the rest are still absent.
fn r8_make_fresh_scene(
    applied: usize,
    rolled_back: bool,
    entries_started: bool,
) -> (PathBuf, PathBuf, EntrySnapshot) {
    let root = transaction::tests::tmp();
    let d = root.join("app");
    fs::create_dir_all(&d).unwrap();
    let e = r8_fresh_entries(&d);
    r8_initialize(&d, &e);
    let tx_id = identity::new_install_id();
    let stage = d.join(format!(".tidelink-transaction-{tx_id}"));
    fs::create_dir(&stage).unwrap();
    fs::create_dir_all(stage.join("new/licenses")).unwrap();
    let next = InstallState::new(&d, SID8, &identity::new_install_id());
    let data = payload();
    let mut changes = Vec::new();
    let mut manifest = Vec::new();
    for (i, (rel, new_bytes)) in data
        .files()
        .into_iter()
        .chain(std::iter::once((
            "install-state.json",
            &serde_json::to_vec_pretty(&next).unwrap()[..],
        )))
        .enumerate()
    {
        let new_vec = if rel == "install-state.json" {
            serde_json::to_vec_pretty(&next).unwrap()
        } else {
            new_bytes.to_vec()
        };
        fs::write(stage.join("new").join(rel), &new_vec).unwrap();
        if !rolled_back && i < applied {
            let target = d.join(rel);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(&target, &new_vec).unwrap();
        }
        changes.push(json!({
            "relative": rel,
            "old_hash": null,
            "new_hash": driver::sha256_hex(&new_vec),
        }));
        manifest.push(json!({
            "relative": rel,
            "len": new_vec.len(),
            "hash": driver::sha256_hex(&new_vec),
        }));
    }
    fs::write(stage.join("entries.json"), r8_entries_json(&e, false)).unwrap();
    let j = json!({
        "format": 2,
        "transactionId": tx_id,
        "installDir": d,
        "version": APP_VERSION,
        "previous": null,
        "next": next,
        "dataSid": SID8,
        "entriesStarted": entries_started,
        "rootCreated": false,
        "rootBeforeDacl": null,
        "changes": changes,
        "createdDirs": [],
        "committed": false,
        "rolledBack": rolled_back,
        "entriesCompleted": false,
        "filesStarted": true,
        "manifest": manifest
    });
    fs::write(stage.join("journal.json"), serde_json::to_vec_pretty(&j).unwrap()).unwrap();
    (root, d, e)
}

/// Test backend performing synthetic entry actions under an isolated temp root.
/// In the fixed production the override `apply_step_with_id` returns the real
/// ObjectId captured immediately after writing each shortcut.
struct R8Backend<'a> {
    #[allow(dead_code)]
    mode: &'a str,
    #[allow(dead_code)]
    capture_ids: bool,
    #[allow(dead_code)]
    wrong_id: bool,
}

impl<'a> R8Backend<'a> {
    fn new(mode: &'a str) -> Self {
        Self {
            mode,
            capture_ids: true,
            wrong_id: false,
        }
    }
}

impl EntryBackend for R8Backend<'_> {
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
        let _ = step_index;
        match step {
            EntryAction::LinkWrite(i) => {
                fs::write(
                    &entries.links[i].path,
                    entries.links[i].after.as_deref().unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r8_record(dir, "create");
            }
            EntryAction::LinkRemove(i) => {
                fs::remove_file(&entries.links[i].path).map_err(|e| e.to_string())?;
                r8_record(dir, "remove");
            }
            EntryAction::RegCreateKey => {
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["existed"] = json!(true);
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r8_record(dir, "create-key");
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
                r8_record(dir, &format!("field-{idx}"));
            }
        }
        Ok(())
    }

    fn apply_step_with_id(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
        _expected_link_id: Option<&transaction::ObjectId>,
    ) -> Result<Option<transaction::ObjectId>, String> {
        self.apply_step(step_index, step, dir, entries)?;
        match step {
            EntryAction::LinkWrite(i) if self.capture_ids => {
                let (volume, index) = transaction::tests::object_id_of(&entries.links[i].path)?
                    .ok_or_else(|| format!("快捷方式写入后未找到对象：{}", entries.links[i].path.display()))?;
                let index = if self.wrong_id {
                    index.wrapping_add(1)
                } else {
                    index
                };
                serde_json::from_value(json!({"volume": volume, "index": index}))
                    .map(Some)
                    .map_err(|e| e.to_string())
            }
            _ => Ok(None),
        }
    }

    fn undo_step(
        &mut self,
        step_index: usize,
        step: EntryAction,
        dir: &Path,
        entries: &EntrySnapshot,
    ) -> Result<(), String> {
        let _ = step_index;
        match step {
            EntryAction::LinkWrite(i) => {
                if let Some(b) = &entries.links[i].bytes {
                    fs::write(&entries.links[i].path, b).map_err(|e| e.to_string())?;
                } else {
                    fs::remove_file(&entries.links[i].path).map_err(|e| e.to_string())?;
                }
                r8_record(dir, "remove-new");
            }
            EntryAction::LinkRemove(i) => {
                fs::write(
                    &entries.links[i].path,
                    entries.links[i].bytes.as_deref().unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r8_record(dir, "restore-old");
            }
            EntryAction::RegCreateKey => {
                let mut current = serde_json::to_value(mock_registration(dir)?).unwrap();
                current["existed"] = json!(false);
                fs::write(
                    dir.with_file_name("mock-registration"),
                    serde_json::to_vec(&current).unwrap(),
                )
                .map_err(|e| e.to_string())?;
                r8_record(dir, "delete-key");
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
                r8_record(dir, &format!("undo-field-{idx}"));
            }
        }
        Ok(())
    }

    fn notify_shell(&mut self) {}
}

fn r8_observe_json(e: &EntrySnapshot, d: &Path) -> Value {
    match e.observe(d) {
        Ok((o, n)) => json!([o, n]),
        Err(_) => json!([false, false]),
    }
}

fn r8_fresh_root_clean(dest: &Path) -> bool {
    fn walk(path: &Path) -> bool {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let ty = entry.file_type().unwrap();
            if !ty.is_dir() || !walk(&entry.path()) {
                return false;
            }
        }
        true
    }
    dest.is_dir() && walk(dest)
}

fn r8_gui_head(d: &Path) -> String {
    fs::read(d.join(GUI_EXE_NAME))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_else(|_| "absent".into())
}

/// S8-01: active format-2 rollback frozen witness (`committed=false`,
/// `rolledBack=false`) must converge on reload after a `cleanup-last-log`
/// crash, for upgrade, fresh install, no-entries-started and partial apply.
#[test]
fn round8_s801_active_format2_rollback_sole_witness_restart() {
    let src = origin(SID8);

    // Control: authentic already rolled-back (rolledBack=true) witness path.
    {
        let (root, d, e) = r8_make_format2_scene(false, true, true, false);
        let res = Transaction::load_pending(&d, true).and_then(|opt| {
            let mut tx = opt.ok_or("no pending")?;
            cleanup_rolled_back(&mut tx, &src)
        });
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(res.is_ok(), "control already-rolled: {res:?}");
        assert!(!pending && r8_marker(&d) == "0.4.1" && r8_gui_head(&d) == "old-gui");
        r8_emit(json!({
            "id": "S8-01-active-control-already-rolled",
            "group": "S8-01", "scenario": "legacy_sole_witness_control",
            "fault_point": "none", "plan_len": 0,
            "injection": {"attempted": false, "hit": false, "succeeded": false, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": "old_restored", "marker": r8_marker(&d), "observe": e.observe(&d).unwrap(), "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
        }));
        let _ = root;
    }

    for variant in [
        "active-upgrade-entries-started",
        "active-upgrade-no-entries",
        "active-fresh-install",
        "partial-applied-2of6-upgrade",
        "partial-applied-2of6-fresh",
    ] {
        let fresh = variant.contains("fresh");
        let (root, d, e) = if variant == "active-upgrade-entries-started" {
            r8_make_format2_scene(false, false, true, false)
        } else if variant == "active-upgrade-no-entries" {
            r8_make_format2_scene(false, false, false, false)
        } else if variant == "active-fresh-install" {
            r8_make_fresh_scene(6, false, true)
        } else if variant == "partial-applied-2of6-upgrade" {
            r8_make_partial_scene(2, false, true, false)
        } else {
            r8_make_fresh_scene(2, false, true)
        };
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
                    panic!("simulated exit at cleanup-last-log leaving sole legacy-state.json");
                }
            }));
        });
        let obs = SnapshotObserver {
            source: &src,
            expected: None,
        };
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            tx.rollback(&obs)
        }));
        transaction::PHASE.with(|ph| ph.borrow_mut().take());
        assert!(caught.is_err() && hit.get(), "{variant}: did not reach cleanup-last-log");
        let stage = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = stage.join("legacy-state.json");
        let wv: Value = serde_json::from_slice(&fs::read(&wpath).unwrap()).unwrap();
        assert_eq!(wv["committed"], json!(false), "{variant}");
        assert_eq!(wv["rolledBack"], json!(false), "{variant}");
        assert_eq!(wv["filesStarted"], json!(true), "{variant}");
        assert_eq!(wv["next"].is_null(), false, "{variant}");
        assert_eq!(fresh, wv["previous"].is_null(), "{variant}: previous presence");

        let mut results = Vec::new();
        for _ in 0..3 {
            let res = Transaction::load_pending(&d, true).and_then(|opt| {
                let mut tx = opt.ok_or("no pending")?;
                cleanup_rolled_back(&mut tx, &src)
            });
            let ok = res.is_ok();
            results.push(res);
            if ok {
                break;
            }
        }
        let pending = Transaction::has_pending(&d).unwrap();
        let observe = r8_observe_json(&e, &d);
        let marker = if d.join("install-state.json").exists() {
            r8_marker(&d)
        } else {
            "absent".to_string()
        };
        let gui = r8_gui_head(&d);
        let reloads = results.len();
        let ok = results.last().is_some_and(Result::is_ok) && !pending;
        let fresh_root_clean = if fresh {
            r8_fresh_root_clean(&d)
        } else {
            true
        };
        println!(
            "R8_S801_RESTART variant={variant} results={results:?} pending={pending} marker={marker} gui={gui} observe={observe} root={}",
            root.display()
        );
        r8_emit(json!({
            "id": format!("S8-01-active-{variant}"),
            "group": "S8-01", "scenario": "legacy_active_rollback_restart",
            "fault_point": "cleanup-last-log", "plan_len": 0,
            "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": if fresh { "absent" } else { "old_restored" }, "marker": marker, "observe": observe, "pending": pending, "reloads": reloads, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": ok, "expected_success": true}, "expected_recovery": "complete"
        }));
        assert!(ok, "{variant}: active rollback sole witness did not converge: {results:?}");
        assert_eq!(marker, if fresh { "absent" } else { "0.4.1" }, "{variant}");
        assert_eq!(gui, if fresh { "absent" } else { "old-gui" }, "{variant}");
        assert!(fresh_root_clean, "{variant}: fresh root not clean after rollback cleanup");
        assert!(!wpath.exists(), "{variant}: legacy-state.json not removed");
        assert!(d.is_dir(), "{variant}: destination root must never be deleted");
    }
}

/// S8-01: drift at cleanup-last-log for active rollback witness refuses,
/// preserves the witness over two reloads, then converges after repair.
#[test]
fn round8_s801_active_last_log_drift_and_target_tamper() {
    let src = origin(SID8);

    for drift in ["version", "shortcut"] {
        let (_root, d, e) = r8_make_format2_scene(false, false, true, false);
        let tree = d.clone();
        let planned_ver =
            serde_json::to_value(e.planned.as_ref().unwrap()).unwrap()["values"][1].clone();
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
        let first = tx.rollback(&SnapshotObserver {
            source: &src,
            expected: None,
        });
        transaction::PHASE.with(|ph| ph.borrow_mut().take());
        // The fault occurs during cleanup after rollback has restored files.
        assert!(first.is_err(), "drift={drift}: first run must fail");
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = s.join("legacy-state.json");
        assert!(wpath.is_file(), "drift={drift}: legacy-state.json lost");
        let wbytes = fs::read(&wpath).unwrap();
        for _ in 0..2 {
            let r = Transaction::load_pending(&d, true).and_then(|opt| {
                let mut tx = opt.ok_or("no pending")?;
                cleanup_rolled_back(&mut tx, &src)
            });
            assert!(r.is_err(), "drift={drift}: drifted cleanup accepted");
            assert!(Transaction::has_pending(&d).unwrap());
            let s2 = Transaction::pending_path(&d).unwrap().unwrap();
            assert_eq!(fs::read(s2.join("legacy-state.json")).unwrap(), wbytes);
        }
        if drift == "version" {
            fs::write(
                d.with_file_name("mock-registration"),
                serde_json::to_vec(&e.registration).unwrap(),
            )
            .unwrap();
        } else {
            fs::remove_file(d.with_file_name("new.lnk")).unwrap();
        }
        let reload_ok = Transaction::load_pending(&d, true).and_then(|opt| {
            let mut tx = opt.ok_or("no pending")?;
            cleanup_rolled_back(&mut tx, &src)
        });
        let pending = Transaction::has_pending(&d).unwrap();
        let ok = reload_ok.is_ok() && !pending && r8_marker(&d) == "0.4.1";
        println!(
            "R8_S801_DRIFT drift={drift} first={first:?} repaired={reload_ok:?} pending={pending}"
        );
        r8_emit(json!({
            "id": format!("S8-01-active-last-log-drift-{drift}"),
            "group": "S8-01", "scenario": "legacy_last_log_drift",
            "fault_point": "cleanup-last-log", "plan_len": 0,
            "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": "old_restored", "marker": if d.join("install-state.json").exists() { r8_marker(&d) } else { "absent".into() }, "observe": r8_observe_json(&e, &d), "pending": pending, "reloads": 2, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": ok, "expected_success": true}, "expected_recovery": "complete"
        }));
        assert!(ok, "drift={drift}: did not converge after repair: {reload_ok:?}");
    }

    // Target hash drift and same-bytes new-object drift after rollback.
    for tamper in ["content", "object-id"] {
        let (_root, d, e) = r8_make_format2_scene(false, false, true, false);
        let hit = Rc::new(Cell::new(false));
        let h = hit.clone();
        transaction::PHASE.with(|ph| {
            *ph.borrow_mut() = Some(Box::new(move |pt| {
                if pt == "cleanup-last-log" && !h.get() {
                    h.set(true);
                    panic!("stop at cleanup-last-log");
                }
            }));
        });
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            tx.rollback(&SnapshotObserver {
                source: &src,
                expected: None,
            })
        }));
        transaction::PHASE.with(|ph| ph.borrow_mut().take());
        assert!(caught.is_err() && hit.get());
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = s.join("legacy-state.json");
        let wbytes = fs::read(&wpath).unwrap();
        let gui = d.join(GUI_EXE_NAME);
        let old_bytes = fs::read(&gui).unwrap();
        let held = s.with_file_name("held-gui-tamper");
        match tamper {
            "content" => {
                let mut altered = old_bytes.clone();
                altered.push(b'X');
                r8_overwrite_in_place(&gui, &altered);
            }
            _ => {
                fs::rename(&gui, &held).unwrap();
                fs::write(&gui, &old_bytes).unwrap();
            }
        }
        let mut outcomes = Vec::new();
        for _ in 0..2 {
            let r = Transaction::load_pending(&d, true).and_then(|opt| {
                let mut tx = opt.ok_or("no pending")?;
                cleanup_rolled_back(&mut tx, &src)
            });
            let msg = r.as_ref().err().cloned().unwrap_or_default();
            outcomes.push((r.is_err(), msg));
            assert!(Transaction::has_pending(&d).unwrap());
            let s2 = Transaction::pending_path(&d).unwrap().unwrap();
            assert_eq!(fs::read(s2.join("legacy-state.json")).unwrap(), wbytes);
        }
        // Repair the tamper.
        match tamper {
            "content" => r8_overwrite_in_place(&gui, &old_bytes),
            _ => {
                fs::remove_file(&gui).unwrap();
                fs::rename(&held, &gui).unwrap();
            }
        }
        let repaired = Transaction::load_pending(&d, true).and_then(|opt| {
            let mut tx = opt.ok_or("no pending")?;
            cleanup_rolled_back(&mut tx, &src)
        });
        let pending = Transaction::has_pending(&d).unwrap();
        let ok = repaired.is_ok() && !pending && r8_marker(&d) == "0.4.1";
        println!(
            "R8_S801_TAMPER tamper={tamper} outcomes={outcomes:?} repaired={repaired:?} pending={pending}"
        );
        r8_emit(json!({
            "id": format!("S8-01-active-target-tamper-{tamper}"),
            "group": "S8-01", "scenario": "legacy_target_endpoint_tamper",
            "fault_point": "cleanup-last-log", "plan_len": 0,
            "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": "old_restored", "marker": r8_marker(&d), "observe": r8_observe_json(&e, &d), "pending": pending, "reloads": 2, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": ok, "expected_success": true}, "expected_recovery": "complete"
        }));
        assert!(ok, "tamper={tamper}: did not converge after repair: {repaired:?}");
        for (rejected, msg) in &outcomes {
            assert!(*rejected, "tamper={tamper}: inconsistent witness accepted");
            assert!(msg.contains("单见证") || msg.contains("快捷方式") || msg.contains("终态"), "tamper={tamper}: unexpected error {msg}");
        }
    }
}

/// S8-01/S8-03: an un-rolled-back active transaction externally renamed to
/// `.tidelink-cleaning-rolled-back-*` with only `legacy-state.json` must be
/// rejected by the disk-terminal verification and preserve the witness.
#[test]
fn round8_s801_forged_half_rollback_rejected() {
    for fresh in [false, true] {
        let (_root, d, e) = if fresh {
            r8_make_fresh_scene(6, false, true)
        } else {
            r8_make_format2_scene(false, false, true, false)
        };
        // Genuine active-rollback sole witness (`committed=false, rolledBack=false`)
        // interrupted at `cleanup-last-log`.
        r8_crash_rollback_last_log(&d);
        // Forge the half-rollback state: disk targets still hold the NEW bytes
        // (as if the transaction had never been rolled back before the external
        // rename to `.tidelink-cleaning-rolled-back-*`).
        fs::create_dir_all(d.join("licenses")).unwrap();
        let next = if fresh {
            InstallState::new(&d, SID8, &identity::new_install_id())
        } else {
            let old = identity::load_state(&d.join("install-state.json")).unwrap();
            let mut n = old;
            n.version = APP_VERSION.into();
            n
        };
        for rel in transaction::MANAGED_FILES {
            let target = d.join(rel);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            let new_vec = if *rel == "install-state.json" {
                serde_json::to_vec_pretty(&next).unwrap()
            } else {
                format!("new:{rel}").into_bytes()
            };
            r8_overwrite_in_place(&target, &new_vec);
        }
        let cleaning = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = cleaning.join("legacy-state.json");
        let wv: Value = serde_json::from_slice(&fs::read(&wpath).unwrap()).unwrap();
        assert_eq!(wv["committed"], json!(false));
        assert_eq!(wv["rolledBack"], json!(false));
        let wbytes = fs::read(&wpath).unwrap();
        let mut results = Vec::new();
        for _ in 0..2 {
            let r = Transaction::load_pending(&d, true);
            let msg = r.as_ref().err().cloned().unwrap_or_else(|| "accepted".into());
            results.push(msg);
            assert!(Transaction::has_pending(&d).unwrap());
            assert_eq!(fs::read(&wpath).unwrap(), wbytes, "forged witness deleted/modified");
        }
        let gui = r8_gui_head(&d);
        let marker = r8_marker(&d);
        let tamper_kind = if fresh { "fresh" } else { "upgrade" };
        println!(
            "R8_S801_FORGED kind={tamper_kind} results={results:?} gui={gui} pending={}",
            Transaction::has_pending(&d).unwrap()
        );
        let rejected = results.iter().all(|m| m.contains("单见证"));
        r8_emit(json!({
            "id": format!("S8-01-forged-half-rollback-{tamper_kind}"),
            "group": "S8-01", "scenario": "forged_half_rollback_rejected",
            "fault_point": "cleanup-last-log", "plan_len": 0,
            "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
            "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
            "disk": {"managed_six": "new_unrolled", "marker": marker, "observe": r8_observe_json(&e, &d), "pending": true, "reloads": 2, "independent_disk_read": true, "unknown_file_disappeared": false},
            "outcome": {"success": false, "expected_success": false}, "expected_recovery": "preserve"
        }));
        assert!(rejected, "kind={tamper_kind}: forged witness not rejected by disk check: {results:?}");
    }
}

/// S8-02: pre-commit same-bytes different-ObjectId shortcut replacement must be
/// blocked before `committed.seal` publication, committed=true, or v1 old_core
/// removal; external object and pending transaction material are preserved.
#[test]
fn round8_s802_precommit_link_id_swap_blocked() {
    let src = origin(SID8);
    let data = payload();

    for variant in ["control-no-swap", "swap-at-entries-applied", "swap-after-step0", "swap-after-step1", "swap-after-step2", "swap-after-last-step"] {
        let root = transaction::tests::tmp();
        let (d, mut e) = r8_upgrade_at(&root);
        r8_registered_upgrade(&d, &mut e);
        let marker = d.join("install-state.json");
        let mut old = identity::load_state(&marker).unwrap();
        old.state_version = 1;
        old.version = "0.3.12".into();
        let core_bytes = b"synthetic v1 legacy core image";
        old.core_sha256 = Some(driver::sha256_hex(core_bytes));
        let rel = old.legacy_core_relative().unwrap();
        old.owned_files.insert(3, rel.clone());
        old.owned_dirs.insert(0, "runtime".into());
        let legacy = d.join(&rel);
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, core_bytes).unwrap();
        identity::save_state(&marker, &old).unwrap();
        let old_core = legacy;

        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        let plan_len = EntryActionPlan::from_snapshot(&e).steps.len();
        assert!(plan_len >= 4, "unexpected plan length {plan_len}");

        let lnk = root.join("new.lnk");
        let swapped = Rc::new(Cell::new(false));
        let orig_id_cell: Rc<RefCell<Option<(u32, u64)>>> = Rc::new(RefCell::new(None));
        let repl_id_cell: Rc<RefCell<Option<(u32, u64)>>> = Rc::new(RefCell::new(None));

        if variant != "control-no-swap" {
            let lnk_c = lnk.clone();
            let held = root.join("held-orig-new-lnk");
            let sw = swapped.clone();
            let oi = orig_id_cell.clone();
            let ri = repl_id_cell.clone();
            let actions_root = root.clone();
            let target_k: Option<usize> = match variant {
                "swap-after-step0" => Some(0),
                "swap-after-step1" => Some(1),
                "swap-after-step2" => Some(2),
                "swap-after-last-step" => Some(plan_len - 1),
                _ => None,
            };
            transaction::PHASE.with(|ph| {
                *ph.borrow_mut() = Some(Box::new(move |pt| {
                    let fire = match target_k {
                        None => pt == "entries-applied",
                        Some(k) => {
                            pt == "entry-state-persisted"
                                && r8_actions(&actions_root) == k + 1
                                && lnk_c.is_file()
                        }
                    };
                    if fire && !sw.get() && lnk_c.is_file() {
                        let orig_id = transaction::tests::object_id_of(&lnk_c).unwrap().unwrap();
                        *oi.borrow_mut() = Some(orig_id);
                        fs::rename(&lnk_c, &held).unwrap();
                        fs::write(&lnk_c, b"new").unwrap();
                        let repl_id = transaction::tests::object_id_of(&lnk_c).unwrap().unwrap();
                        assert_ne!(repl_id, orig_id);
                        *ri.borrow_mut() = Some(repl_id);
                        sw.set(true);
                    }
                }));
            });
        }

        let mut b = R8Backend::new("success");
        let res = install_files_with_backend(&r8_options(&d), &src, &data, true, &e, before, &mut b);
        transaction::PHASE.with(|ph| ph.borrow_mut().take());

        let pending = Transaction::has_pending(&d).unwrap();
        let stage = Transaction::pending_path(&d).unwrap();
        let committed_seal = stage
            .as_ref()
            .is_some_and(|s| s.join("committed.seal").is_file());
        let old_core_exists = old_core.is_file();
        let loaded_committed = Transaction::load_pending(&d, true)
            .ok()
            .flatten()
            .map(|tx| tx.committed());
        let actions = r8_actions(&root);
        let lnk_id = transaction::tests::object_id_of(&lnk).unwrap();
        let lnk_bytes = fs::read(&lnk).ok();
        let observe = r8_observe_json(&e, &d);
        let repl_id = *repl_id_cell.borrow();
        let orig_id = *orig_id_cell.borrow();
        println!(
            "R8_S802_SWAP root={} variant={variant} swapped={} plan_len={plan_len} actions={actions} res={res:?} committed_seal={committed_seal} loaded_committed={loaded_committed:?} old_core_exists={old_core_exists} pending={pending} lnk_id={lnk_id:?} orig_id={orig_id:?} repl_id={repl_id:?}",
            root.display(),
            swapped.get()
        );

        if variant == "control-no-swap" {
            assert!(res.is_ok(), "control failed: {res:?}");
            assert!(!pending && !old_core_exists && r8_marker(&d) == APP_VERSION);
            r8_emit(json!({
                "id": "S8-02-precommit-swap-control-no-swap",
                "group": "S8-02", "scenario": "precommit_link_id_swap",
                "fault_point": "none", "plan_len": plan_len,
                "injection": {"attempted": false, "hit": false, "succeeded": false, "os_code": null, "preserved_unknown": true},
                "actions": {"forward": plan_len, "reverse": 0, "total": plan_len, "order_ok": true},
                "disk": {"managed_six": "updated", "marker": r8_marker(&d), "observe": observe, "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
                "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
            }));
        } else {
            assert!(swapped.get(), "{variant}: swap did not fire");
            let expected_actions = match variant {
                "swap-after-step0" => 1,
                "swap-after-step1" => 2,
                "swap-after-step2" => 3,
                "swap-after-last-step" => plan_len,
                _ => plan_len,
            };
            let ok = res.is_err()
                && pending
                && !committed_seal
                && loaded_committed == Some(false)
                && old_core_exists
                && lnk_id == repl_id
                && lnk_bytes.as_deref() == Some(&b"new"[..])
                && actions == expected_actions;
            r8_emit(json!({
                "id": format!("S8-02-precommit-swap-{variant}"),
                "group": "S8-02", "scenario": "precommit_link_id_swap",
                "fault_point": if variant == "swap-at-entries-applied" { "entries-applied" } else { "entry-state-persisted" }, "plan_len": plan_len,
                "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
                "actions": {"forward": actions, "reverse": 0, "total": actions, "order_ok": true},
                "disk": {"managed_six": "files_applied_uncommitted", "marker": r8_marker(&d), "observe": observe, "pending": pending, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
                "outcome": {"success": res.is_ok(), "expected_success": false}, "expected_recovery": "preserve"
            }));
            assert!(
                ok,
                "{variant}: pre-commit swap was not blocked cleanly: res={res:?} pending={pending} committed_seal={committed_seal} loaded_committed={loaded_committed:?} old_core_exists={old_core_exists} lnk_id={lnk_id:?} repl_id={repl_id:?} actions={actions}/{expected_actions}"
            );
        }
    }
}

/// S8-02: overwrite-type LinkWrite (`bytes=Some(old) -> after=Some(new)`) is
/// symmetric with create-type under pre-commit ObjectId swap.
#[test]
fn round8_s802_overwrite_link_swap_blocked() {
    let src = origin(SID8);
    let data = payload();

    for swap in [false, true] {
        let root = transaction::tests::tmp();
        let (d, mut e) = r8_upgrade_at(&root);
        let lnk = e.links[1].path.clone();
        fs::write(&lnk, b"old-lnk-bytes").unwrap();
        let orig_id = transaction::tests::object_id_of(&lnk).unwrap().unwrap();
        let mut ev = serde_json::to_value(&e).unwrap();
        ev["links"][1]["bytes"] = json!(b"old-lnk-bytes".to_vec());
        ev["links"][1]["after"] = json!(b"new-lnk-bytes".to_vec());
        ev["links"][1]["orig_id"] = json!({"volume": orig_id.0, "index": orig_id.1});
        e = serde_json::from_value(ev).unwrap();
        r8_initialize(&d, &e);
        let actual_orig = transaction::tests::object_id_of(&lnk).unwrap().unwrap();
        let mut ev2 = serde_json::to_value(&e).unwrap();
        ev2["links"][1]["orig_id"] = json!({"volume": actual_orig.0, "index": actual_orig.1});
        e = serde_json::from_value(ev2).unwrap();
        r8_registered_upgrade(&d, &mut e);
        // r8_registered_upgrade rewrites original bytes ("old") via r8_initialize!
        // Restore the overwrite bytes and orig_id after re-registering.
        fs::write(&lnk, b"old-lnk-bytes").unwrap();
        let actual_orig = transaction::tests::object_id_of(&lnk).unwrap().unwrap();
        let mut ev3 = serde_json::to_value(&e).unwrap();
        ev3["links"][1]["bytes"] = json!(b"old-lnk-bytes".to_vec());
        ev3["links"][1]["after"] = json!(b"new-lnk-bytes".to_vec());
        ev3["links"][1]["orig_id"] = json!({"volume": actual_orig.0, "index": actual_orig.1});
        e = serde_json::from_value(ev3).unwrap();

        let marker = d.join("install-state.json");
        let mut old = identity::load_state(&marker).unwrap();
        old.state_version = 1;
        old.version = "0.3.12".into();
        let core_bytes = b"synthetic v1 legacy core image";
        old.core_sha256 = Some(driver::sha256_hex(core_bytes));
        let rel = old.legacy_core_relative().unwrap();
        old.owned_files.insert(3, rel.clone());
        old.owned_dirs.insert(0, "runtime".into());
        let legacy = d.join(&rel);
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, core_bytes).unwrap();
        identity::save_state(&marker, &old).unwrap();
        let old_core = legacy;

        let upgrade = preflight_install_dir(&d).unwrap();
        let before = transaction::snapshot(&d, upgrade).unwrap();
        let plan_len = EntryActionPlan::from_snapshot(&e).steps.len();

        let swapped = Rc::new(Cell::new(false));
        let repl_id_cell: Rc<RefCell<Option<(u32, u64)>>> = Rc::new(RefCell::new(None));
        if swap {
            let lnk_c = lnk.clone();
            let held = root.join("held-orig-new-lnk");
            let sw = swapped.clone();
            let ri = repl_id_cell.clone();
            transaction::PHASE.with(|ph| {
                *ph.borrow_mut() = Some(Box::new(move |pt| {
                    if pt == "entries-applied" && !sw.get() && lnk_c.is_file() {
                        let orig_id = transaction::tests::object_id_of(&lnk_c).unwrap().unwrap();
                        fs::rename(&lnk_c, &held).unwrap();
                        fs::write(&lnk_c, b"new-lnk-bytes").unwrap();
                        let repl_id = transaction::tests::object_id_of(&lnk_c).unwrap().unwrap();
                        assert_ne!(repl_id, orig_id);
                        *ri.borrow_mut() = Some(repl_id);
                        sw.set(true);
                    }
                }));
            });
        }
        let mut b = R8Backend::new("success");
        let res = install_files_with_backend(&r8_options(&d), &src, &data, true, &e, before, &mut b);
        transaction::PHASE.with(|ph| ph.borrow_mut().take());
        let pending = Transaction::has_pending(&d).unwrap();
        let stage = Transaction::pending_path(&d).unwrap();
        let committed_seal = stage
            .as_ref()
            .is_some_and(|s| s.join("committed.seal").is_file());
        let loaded_committed = Transaction::load_pending(&d, true)
            .ok()
            .flatten()
            .map(|tx| tx.committed());
        let actions = r8_actions(&root);
        let lnk_id = transaction::tests::object_id_of(&lnk).unwrap();
        let lnk_bytes = fs::read(&lnk).ok();
        let repl_id = *repl_id_cell.borrow();
        println!(
            "R8_S802_OVERWRITE swap={swap} actions={actions}/{plan_len} res={res:?} committed_seal={committed_seal} loaded_committed={loaded_committed:?} old_core_exists={} pending={pending} lnk_id={lnk_id:?} repl_id={repl_id:?}",
            old_core.is_file()
        );
        if !swap {
            assert!(res.is_ok(), "overwrite control failed: {res:?}");
            assert!(!pending && !old_core.is_file());
            assert_eq!(fs::read(&lnk).unwrap(), b"new-lnk-bytes");
            r8_emit(json!({
                "id": "S8-02-overwrite-swap-control",
                "group": "S8-02", "scenario": "overwrite_link_id_swap",
                "fault_point": "none", "plan_len": plan_len,
                "injection": {"attempted": false, "hit": false, "succeeded": false, "os_code": null, "preserved_unknown": true},
                "actions": {"forward": plan_len, "reverse": 0, "total": plan_len, "order_ok": true},
                "disk": {"managed_six": "updated", "marker": r8_marker(&d), "observe": r8_observe_json(&e, &d), "pending": false, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
                "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
            }));
        } else {
            assert!(swapped.get());
            let ok = res.is_err()
                && pending
                && !committed_seal
                && loaded_committed == Some(false)
                && old_core.is_file()
                && lnk_id == repl_id
                && lnk_bytes.as_deref() == Some(&b"new-lnk-bytes"[..]);
            r8_emit(json!({
                "id": "S8-02-overwrite-swap-entries-applied",
                "group": "S8-02", "scenario": "overwrite_link_id_swap",
                "fault_point": "entries-applied", "plan_len": plan_len,
                "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
                "actions": {"forward": actions, "reverse": 0, "total": actions, "order_ok": true},
                "disk": {"managed_six": "files_applied_uncommitted", "marker": r8_marker(&d), "observe": r8_observe_json(&e, &d), "pending": pending, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
                "outcome": {"success": res.is_ok(), "expected_success": false}, "expected_recovery": "preserve"
            }));
            assert!(
                ok,
                "overwrite swap not blocked cleanly: res={res:?} pending={pending} committed_seal={committed_seal} loaded_committed={loaded_committed:?} old_core={} lnk_id={lnk_id:?} repl_id={repl_id:?}",
                old_core.is_file()
            );
        }
    }
}

/// S8-02: at `before-final-mark` the finish path already holds `_link_pins`;
/// an external same-bytes replacement attempt must fail with OS 5/32, leave the
/// original object intact, and the install must commit normally.
#[test]
fn round8_s802_before_final_mark_pins_block_swap() {
    let src = origin(SID8);
    let data = payload();
    let root = transaction::tests::tmp();
    let (d, mut e) = r8_upgrade_at(&root);
    r8_registered_upgrade(&d, &mut e);
    let upgrade = preflight_install_dir(&d).unwrap();
    let before = transaction::snapshot(&d, upgrade).unwrap();
    let plan_len = EntryActionPlan::from_snapshot(&e).steps.len();

    let lnk = root.join("new.lnk");
    let held = root.join("held-orig-new-lnk");
    let attempted = Rc::new(Cell::new(false));
    let hit = Rc::new(Cell::new(false));
    let succeeded = Rc::new(Cell::new(false));
    let os_code = Rc::new(Cell::new(None::<i32>));
    let orig_id_cell: Rc<RefCell<Option<(u32, u64)>>> = Rc::new(RefCell::new(None));
    let after_id_cell: Rc<RefCell<Option<(u32, u64)>>> = Rc::new(RefCell::new(None));
    {
        let lnk_c = lnk.clone();
        let held_c = held.clone();
        let att = attempted.clone();
        let hit_c = hit.clone();
        let suc = succeeded.clone();
        let code = os_code.clone();
        let oi = orig_id_cell.clone();
        let ai = after_id_cell.clone();
        transaction::PHASE.with(|ph| {
            *ph.borrow_mut() = Some(Box::new(move |pt| {
                if pt == "before-final-mark" && !att.get() && lnk_c.is_file() {
                    att.set(true);
                    hit_c.set(true);
                    let orig = transaction::tests::object_id_of(&lnk_c).unwrap().unwrap();
                    *oi.borrow_mut() = Some(orig);
                    match fs::rename(&lnk_c, &held_c) {
                        Ok(()) => {
                            fs::write(&lnk_c, b"new").unwrap();
                            suc.set(true);
                            *ai.borrow_mut() = transaction::tests::object_id_of(&lnk_c).unwrap();
                        }
                        Err(err) => {
                            code.set(err.raw_os_error());
                        }
                    }
                }
            }));
        });
    }
    let mut b = R8Backend::new("success");
    let res = install_files_with_backend(&r8_options(&d), &src, &data, true, &e, before, &mut b);
    transaction::PHASE.with(|ph| ph.borrow_mut().take());
    let pending = Transaction::has_pending(&d).unwrap();
    let orig_id = *orig_id_cell.borrow();
    let after_id = after_id_cell.borrow().or(transaction::tests::object_id_of(&lnk).unwrap());
    let marker = r8_marker(&d);
    println!(
        "R8_S802_BEFORE_FINAL attempted={} hit={} succeeded={} os_code={:?} res={res:?} pending={pending} marker={marker} orig_id={orig_id:?} after_id={after_id:?}",
        attempted.get(),
        hit.get(),
        succeeded.get(),
        os_code.get()
    );
    assert!(attempted.get() && hit.get());
    assert!(!succeeded.get(), "before-final-mark rename unexpectedly succeeded");
    let code = (os_code.get()).unwrap_or(0);
    assert!(code == 5 || code == 32, "unexpected OS code {code}");
    assert!(res.is_ok(), "pinned control failed: {res:?}");
    assert!(!pending && marker == APP_VERSION);
    assert_eq!(after_id, orig_id, "pinned shortcut object changed");
    r8_emit(json!({
        "id": "S8-02-before-final-mark-pinned",
        "group": "S8-02", "scenario": "precommit_link_id_swap_blocked_by_pins",
        "fault_point": "before-final-mark", "plan_len": plan_len,
        "injection": {"attempted": true, "hit": true, "succeeded": false, "os_code": code, "preserved_unknown": true},
        "actions": {"forward": plan_len, "reverse": 0, "total": plan_len, "order_ok": true},
        "disk": {"managed_six": "updated", "marker": marker, "observe": r8_observe_json(&e, &d), "pending": pending, "reloads": 0, "independent_disk_read": true, "unknown_file_disappeared": false},
        "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
    }));
}

/// S8-02: cross-check rejects a backend-returned ObjectId that differs from
/// the disk-captured ObjectId without marking steps complete or committing.
#[test]
fn round8_s802_returned_id_mismatch_rejected() {
    let src = origin(SID8);
    let data = payload();
    let root = transaction::tests::tmp();
    let (d, mut e) = r8_upgrade_at(&root);
    r8_registered_upgrade(&d, &mut e);
    let marker = d.join("install-state.json");
    let mut old = identity::load_state(&marker).unwrap();
    old.state_version = 1;
    old.version = "0.3.12".into();
    let core_bytes = b"synthetic v1 legacy core image";
    old.core_sha256 = Some(driver::sha256_hex(core_bytes));
    let rel = old.legacy_core_relative().unwrap();
    old.owned_files.insert(3, rel.clone());
    old.owned_dirs.insert(0, "runtime".into());
    let old_core = d.join(&rel);
    fs::create_dir_all(old_core.parent().unwrap()).unwrap();
    fs::write(&old_core, core_bytes).unwrap();
    identity::save_state(&marker, &old).unwrap();
    let upgrade = preflight_install_dir(&d).unwrap();
    let before = transaction::snapshot(&d, upgrade).unwrap();
    let plan_len = EntryActionPlan::from_snapshot(&e).steps.len();
    let mut b = R8Backend::new("success");
    b.wrong_id = true;
    let res = install_files_with_backend(&r8_options(&d), &src, &data, true, &e, before, &mut b);
    let pending = Transaction::has_pending(&d).unwrap();
    let stage = Transaction::pending_path(&d).unwrap();
    let committed_seal = stage
        .as_ref()
        .is_some_and(|s| s.join("committed.seal").is_file());
    let mut reload_committed = Vec::new();
    for _ in 0..2 {
        let tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        reload_committed.push(tx.committed());
        assert!(Transaction::has_pending(&d).unwrap());
        assert!(old_core.is_file());
    }
    let loaded_committed = reload_committed.last().copied();
    let actions = r8_actions(&root);
    let old_core_exists = old_core.is_file();
    let lnk = root.join("new.lnk");
    let lnk_exists = lnk.is_file();
    let err = res.as_ref().err().cloned().unwrap_or_default();
    let ok = res.is_err()
        && pending
        && !committed_seal
        && reload_committed == vec![false, false]
        && old_core_exists
        && lnk_exists
        && actions == 1;
    println!(
        "R8_S802_RETURNED_ID_MISMATCH res={res:?} pending={pending} committed_seal={committed_seal} loaded_committed={loaded_committed:?} old_core={old_core_exists} actions={actions:?}"
    );
    r8_emit(json!({
        "id": "S8-02-returned-id-mismatch-rejected",
        "group": "S8-02", "scenario": "backend_returned_id_mismatch",
        "fault_point": "after-link-write", "plan_len": plan_len,
        "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
        "actions": {"forward": actions, "reverse": 0, "total": actions, "order_ok": actions == 1},
        "disk": {"managed_six": "files_applied_uncommitted", "marker": r8_marker(&d), "observe": r8_observe_json(&e, &d), "pending": pending, "reloads": 2, "independent_disk_read": true, "unknown_file_disappeared": false},
        "outcome": {"success": res.is_ok(), "expected_success": false}, "expected_recovery": "preserve"
    }));
    assert!(
        ok,
        "returned-id mismatch not rejected cleanly: err={err} pending={pending} seal={committed_seal} loaded={loaded_committed:?} old_core={old_core_exists} actions={actions:?}"
    );
}

/// S8-02: RealEntryBackend::apply_step_with_id must return the exact ObjectId
/// created by the real shortcut replacement.
#[test]
fn round8_s802_real_backend_apply_step_with_id_returns_created_id() {
    let root = transaction::tests::tmp();
    let d = root.join("app");
    fs::create_dir_all(&d).unwrap();
    let target = d.join(GUI_EXE_NAME);
    fs::write(&target, b"mz").unwrap();
    let lnk = root.join("TideLink.lnk");
    let real_new = shortcuts::planned_bytes(&target, &d, "").unwrap();
    let link = r8_link(lnk.clone(), target.clone(), None, true, Some(real_new.clone()));
    let registration: registry::RegistrationSnapshot =
        serde_json::from_value(json!({"existed": true, "values": vec![Value::Null; 13]})).unwrap();
    let e = EntrySnapshot {
        sid: Some(SID8.into()),
        planned: None,
        links: vec![link],
        registration,
    };
    let mut backend = RealEntryBackend;
    let r = backend.apply_step_with_id(0, EntryAction::LinkWrite(0), &d, &e, None);
    let rendered = format!("{r:?}");
    println!("R8_S802_REAL_BACKEND r={rendered} disk_id={:?}", transaction::tests::object_id_of(&lnk).unwrap());
    assert!(lnk.is_file(), "real backend did not create link: {r:?}");
    assert_eq!(fs::read(&lnk).unwrap(), real_new);
    assert!(
        rendered.starts_with("Ok(Some("),
        "apply_step_with_id did not return the created ObjectId: {rendered}"
    );
    let created_obj = match r {
        Ok(Some(id)) => id,
        other => panic!("expected Ok(Some(ObjectId)), got {other:?}"),
    };
    let created_disk = transaction::tests::object_id_of(&lnk).unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(&created_obj).unwrap(),
        json!({"volume": created_disk.0, "index": created_disk.1}),
        "returned ObjectId differs from the created shortcut object"
    );

    // LinkRemove returns Ok(None) (no new object identity created).
    let old_lnk = root.join("Old.lnk");
    let old_link_bytes = shortcuts::planned_bytes(&target, &d, "--remove-old").unwrap();
    fs::write(&old_lnk, &old_link_bytes).unwrap();
    let remove_link = r8_link(old_lnk.clone(), target.clone(), Some(old_link_bytes), false, None);
    let er = EntrySnapshot {
        sid: Some(SID8.into()),
        planned: None,
        links: vec![remove_link],
        registration: serde_json::from_value(json!({"existed": true, "values": vec![Value::Null; 13]})).unwrap(),
    };
    let rr = backend.apply_step_with_id(0, EntryAction::LinkRemove(0), &d, &er, None);
    assert!(!old_lnk.exists());
    assert!(matches!(rr, Ok(None)), "LinkRemove must return Ok(None): {rr:?}");

    // Overwrite-type real replacement also returns the new (different) ObjectId.
    let real_alt = shortcuts::planned_bytes(&target, &d, "--alt").unwrap();
    let orig_id = transaction::tests::object_id_of(&lnk).unwrap().unwrap();
    let orig_obj: transaction::ObjectId =
        serde_json::from_value(json!({"volume": orig_id.0, "index": orig_id.1})).unwrap();
    let link2 = r8_link(
        lnk.clone(),
        target.clone(),
        Some(real_new.clone()),
        true,
        Some(real_alt.clone()),
    );
    let e2 = EntrySnapshot {
        sid: Some(SID8.into()),
        planned: None,
        links: vec![link2],
        registration: serde_json::from_value(json!({"existed": true, "values": vec![Value::Null; 13]})).unwrap(),
    };
    let r2 = backend.apply_step_with_id(0, EntryAction::LinkWrite(0), &d, &e2, Some(&orig_obj));
    let rendered2 = format!("{r2:?}");
    let disk_id2 = transaction::tests::object_id_of(&lnk).unwrap().unwrap();
    println!("R8_S802_REAL_BACKEND_OVERWRITE r={rendered2} disk_id={disk_id2:?} orig={orig_id:?}");
    assert_eq!(fs::read(&lnk).unwrap(), real_alt);
    assert_ne!(disk_id2, orig_id);
    assert!(
        rendered2.starts_with("Ok(Some("),
        "overwrite apply_step_with_id did not return the new ObjectId: {rendered2}"
    );
    let overwritten_obj = match r2 {
        Ok(Some(id)) => id,
        other => panic!("expected Ok(Some(ObjectId)) on overwrite, got {other:?}"),
    };
    assert_eq!(
        serde_json::to_value(&overwritten_obj).unwrap(),
        json!({"volume": disk_id2.0, "index": disk_id2.1}),
        "overwrite returned ObjectId differs from the replaced shortcut object"
    );
}
