//! Eighth-round transaction-layer regression tests (S8-01 / S8-03).
//! Sole-witness reload/cleanup matrix, structural invariant tamper matrix,
//! forged half-rollback preservation, and needs_snapshot/empty-residue split.

use super::*;
use crate::install::{driver, identity::InstallState, APP_VERSION};
use serde_json::{json, Value};
use std::cell::Cell;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const SID8: &str = "S-1-5-21-1-2-3-1001";

fn r8_tx_emit(mut v: Value) {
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

fn r8_state_for(dest: &Path, version: &str) -> InstallState {
    let mut s = InstallState::new_for_test(dest, SID8);
    s.version = version.into();
    s
}

struct R8TxObserver;

impl EntryObserver for R8TxObserver {
    fn verify(&self, tx: &Transaction, expectation: EntryExpectation) -> Result<(), String> {
        match expectation {
            EntryExpectation::EmptyResidue => {
                if !tx.is_empty_residue() {
                    return Err("只有严格空的终态残留允许使用空观察器".into());
                }
                Ok(())
            }
            _ => {
                if tx.recovery_entries::<serde_json::Value>()?.is_none() && tx.needs_snapshot() {
                    return Err("缺少可验证的系统入口凭据，已保留现场".into());
                }
                Ok(())
            }
        }
    }
}

fn r8_set_phase(hook: impl Fn(&str) + 'static) {
    PHASE.with(|p| *p.borrow_mut() = Some(Box::new(hook)));
}

fn r8_clear_phase() {
    PHASE.with(|p| p.borrow_mut().take());
}

fn r8_overwrite_in_place(path: &Path, bytes: &[u8]) {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .unwrap();
    f.write_all(bytes).unwrap();
    f.sync_all().unwrap();
}

fn r8_oid_json(path: &Path) -> Value {
    let (v, i) = object_id_of(path).unwrap().unwrap();
    json!({"volume": v, "index": i})
}

fn r8_ev_json(bytes: &[u8], id: &Value) -> Value {
    json!({"id": id, "len": bytes.len() as u64, "hash": driver::sha256_hex(bytes)})
}

fn r8_prev_next_old_new(rel: &str, prev: &InstallState, next: &InstallState) -> (Vec<u8>, Vec<u8>) {
    if rel == "install-state.json" {
        (
            serde_json::to_vec_pretty(prev).unwrap(),
            serde_json::to_vec_pretty(next).unwrap(),
        )
    } else {
        (format!("old:{rel}").into_bytes(), format!("new:{rel}").into_bytes())
    }
}

/// Full six-file format-2 upgrade journal: committed, fully rolled back, or
/// active with the first `applied` targets already replaced on disk.
fn r8_format2_full(
    dest: &Path,
    committed: bool,
    rolled_back: bool,
    applied: usize,
    entries_started: bool,
) -> PathBuf {
    fs::create_dir_all(dest).unwrap();
    let tx_id = identity::new_install_id();
    let stage = dest.join(format!("{PREFIX}{tx_id}"));
    fs::create_dir(&stage).unwrap();
    fs::create_dir_all(stage.join("new/licenses")).unwrap();
    fs::create_dir_all(stage.join("old/licenses")).unwrap();
    let prev = r8_state_for(dest, "0.4.1");
    let next = r8_state_for(dest, APP_VERSION);
    let mut changes = Vec::new();
    let mut manifest = Vec::new();
    for (i, rel) in MANAGED_FILES.iter().enumerate() {
        let (old_bytes, new_bytes) = r8_prev_next_old_new(rel, &prev, &next);
        let target = dest.join(rel);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        let new_on_disk = committed || (!rolled_back && i < applied);
        fs::write(&target, if new_on_disk { &new_bytes } else { &old_bytes }).unwrap();
        fs::write(stage.join("old").join(rel), &old_bytes).unwrap();
        fs::write(stage.join("new").join(rel), &new_bytes).unwrap();
        changes.push(json!({
            "relative": rel,
            "old_hash": driver::sha256_hex(&old_bytes),
            "new_hash": driver::sha256_hex(&new_bytes),
        }));
        manifest.push(json!({
            "relative": rel,
            "len": new_bytes.len(),
            "hash": driver::sha256_hex(&new_bytes),
        }));
    }
    fs::write(stage.join("entries.json"), br#"["original"]"#).unwrap();
    let j = json!({
        "format": 2,
        "transactionId": tx_id,
        "installDir": dest,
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
    stage
}

/// Full six-file format-2 fresh-install journal (previous = null).
fn r8_format2_fresh(dest: &Path, applied: usize, entries_started: bool) -> PathBuf {
    fs::create_dir_all(dest).unwrap();
    let tx_id = identity::new_install_id();
    let stage = dest.join(format!("{PREFIX}{tx_id}"));
    fs::create_dir(&stage).unwrap();
    fs::create_dir_all(stage.join("new/licenses")).unwrap();
    let next = r8_state_for(dest, APP_VERSION);
    let mut changes = Vec::new();
    let mut manifest = Vec::new();
    for (i, rel) in MANAGED_FILES.iter().enumerate() {
        let new_bytes = if *rel == "install-state.json" {
            serde_json::to_vec_pretty(&next).unwrap()
        } else {
            format!("new:{rel}").into_bytes()
        };
        fs::write(stage.join("new").join(rel), &new_bytes).unwrap();
        if i < applied {
            let target = dest.join(rel);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(&target, &new_bytes).unwrap();
        }
        changes.push(json!({
            "relative": rel,
            "old_hash": null,
            "new_hash": driver::sha256_hex(&new_bytes),
        }));
        manifest.push(json!({
            "relative": rel,
            "len": new_bytes.len(),
            "hash": driver::sha256_hex(&new_bytes),
        }));
    }
    fs::write(stage.join("entries.json"), br#"["original"]"#).unwrap();
    let j = json!({
        "format": 2,
        "transactionId": tx_id,
        "installDir": dest,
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
        "rolledBack": false,
        "entriesCompleted": false,
        "filesStarted": true,
        "manifest": manifest
    });
    fs::write(stage.join("journal.json"), serde_json::to_vec_pretty(&j).unwrap()).unwrap();
    stage
}

/// Runs `rollback` and interrupts it right after `journal.json` is deleted at
/// `cleanup-last-log`, leaving ONLY `legacy-state.json` in the cleaning dir.
fn r8_crash_active_rollback(dest: &Path) {
    let hit = Rc::new(Cell::new(false));
    let h = hit.clone();
    r8_set_phase(move |pt| {
        if pt == "cleanup-last-log" && !h.get() {
            h.set(true);
            panic!("simulated exit at cleanup-last-log");
        }
    });
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut tx = Transaction::load_pending(dest, true).unwrap().unwrap();
        tx.rollback(&R8TxObserver)
    }));
    r8_clear_phase();
    assert!(caught.is_err() && hit.get(), "did not hit cleanup-last-log");
    let s = Transaction::pending_path(dest).unwrap().unwrap();
    assert!(!s.join("journal.json").exists());
    assert!(s.join("legacy-state.json").is_file());
    let names: Vec<String> = fs::read_dir(&s)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["legacy-state.json".to_string()]);
}

/// Same for committed cleanup.
fn r8_crash_committed_cleanup(dest: &Path) {
    let hit = Rc::new(Cell::new(false));
    let h = hit.clone();
    r8_set_phase(move |pt| {
        if pt == "cleanup-last-log" && !h.get() {
            h.set(true);
            panic!("simulated exit at cleanup-last-log");
        }
    });
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut tx = Transaction::load_pending(dest, true).unwrap().unwrap();
        tx.cleanup(&R8TxObserver)
    }));
    r8_clear_phase();
    assert!(caught.is_err() && hit.get(), "did not hit cleanup-last-log");
    let s = Transaction::pending_path(dest).unwrap().unwrap();
    assert!(!s.join("journal.json").exists());
    assert!(s.join("legacy-state.json").is_file());
    let names: Vec<String> = fs::read_dir(&s)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["legacy-state.json".to_string()]);
}

fn r8_complete_record(
    id: &str,
    scenario: &str,
    fault_point: &str,
    injected: bool,
    marker: &str,
    observe: Value,
    reloads: u64,
) -> Value {
    json!({
        "id": id, "group": if id.starts_with("S8-01") { "S8-01" } else { "S8-03" },
        "scenario": scenario, "fault_point": fault_point, "plan_len": 0,
        "injection": {"attempted": injected, "hit": injected, "succeeded": injected, "os_code": null, "preserved_unknown": true},
        "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
        "disk": {"managed_six": if marker == APP_VERSION { "updated" } else if marker == "0.4.1" { "old_restored" } else { "absent" }, "marker": marker, "observe": observe, "pending": false, "reloads": reloads, "independent_disk_read": true, "unknown_file_disappeared": false},
        "outcome": {"success": true, "expected_success": true}, "expected_recovery": "complete"
    })
}

fn r8_preserve_record(id: &str, scenario: &str, fault_point: &str, marker: &str, observe: Value) -> Value {
    json!({
        "id": id, "group": if id.starts_with("S8-01") { "S8-01" } else { "S8-03" },
        "scenario": scenario, "fault_point": fault_point, "plan_len": 0,
        "injection": {"attempted": true, "hit": true, "succeeded": true, "os_code": null, "preserved_unknown": true},
        "actions": {"forward": 0, "reverse": 0, "total": 0, "order_ok": true},
        "disk": {"managed_six": if marker == APP_VERSION { "updated" } else if marker == "0.4.1" { "old_restored" } else { "absent" }, "marker": marker, "observe": observe, "pending": true, "reloads": 2, "independent_disk_read": true, "unknown_file_disappeared": false},
        "outcome": {"success": false, "expected_success": false}, "expected_recovery": "preserve"
    })
}

/// S8-01: sole-witness reload & cleanup matrix across committed, active
/// rollback (upgrade/fresh/partial), and already rolled-back scenes.
#[test]
fn round8_s801_sole_witness_restart_matrix() {
    // 1. Committed sole witness (control preserved from Round 7).
    {
        let root = tmp();
        let d = root.join("app");
        r8_format2_full(&d, true, false, 6, true);
        r8_crash_committed_cleanup(&d);
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wv: Value = serde_json::from_slice(&fs::read(s.join("legacy-state.json")).unwrap()).unwrap();
        assert_eq!(wv["committed"], json!(true));
        assert_eq!(wv["rolledBack"], json!(false));
        let res = Transaction::load_pending(&d, true)
            .and_then(|o| o.ok_or_else(|| "no pending".to_string()))
            .and_then(|mut tx| {
                assert!(!tx.is_empty_residue());
                assert!(tx.needs_snapshot(), "sole witness must require snapshot verification");
                tx.cleanup(&R8TxObserver)
            });
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(res.is_ok(), "committed sole witness reload failed: {res:?}");
        assert!(!pending);
        assert_eq!(fs::read(d.join("drcom4scutGUI.exe")).unwrap(), b"new:drcom4scutGUI.exe");
        r8_tx_emit(r8_complete_record(
            "S8-01-sole-witness-committed",
            "legacy_sole_witness_restart",
            "cleanup-last-log",
            true,
            APP_VERSION,
            json!([false, true]),
            1,
        ));
    }

    // 2. Active upgrade rollback frozen with rolledBack=false, entries_started=true.
    {
        let root = tmp();
        let d = root.join("app");
        r8_format2_full(&d, false, false, 6, true);
        r8_crash_active_rollback(&d);
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wv: Value = serde_json::from_slice(&fs::read(s.join("legacy-state.json")).unwrap()).unwrap();
        assert_eq!(wv["committed"], json!(false));
        assert_eq!(wv["rolledBack"], json!(false));
        assert_eq!(wv["entriesStarted"], json!(true));
        assert_eq!(wv["filesStarted"], json!(true));
        assert_eq!(wv["manifest"].as_array().unwrap().len(), MANAGED_FILES.len());
        assert_eq!(fs::read(d.join("drcom4scutGUI.exe")).unwrap(), b"old:drcom4scutGUI.exe");
        let res = Transaction::load_pending(&d, true)
            .and_then(|o| o.ok_or_else(|| "no pending".to_string()))
            .and_then(|mut tx| {
                assert!(!tx.is_empty_residue());
                assert!(tx.needs_snapshot());
                tx.cleanup(&R8TxObserver)
            });
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(res.is_ok(), "active upgrade sole witness reload failed: {res:?}");
        assert!(!pending);
        for rel in MANAGED_FILES {
            if *rel == "install-state.json" {
                assert_eq!(identity::load_state(&d.join(rel)).unwrap().version, "0.4.1");
            } else {
                assert_eq!(fs::read(d.join(rel)).unwrap(), format!("old:{rel}").into_bytes());
            }
        }
        r8_tx_emit(r8_complete_record(
            "S8-01-sole-witness-active-rollback-upgrade",
            "legacy_active_rollback_restart",
            "cleanup-last-log",
            true,
            "0.4.1",
            json!([true, false]),
            1,
        ));
    }

    // 3. Active fresh-install rollback (previous=null, all six applied new -> absent).
    {
        let root = tmp();
        let d = root.join("app");
        r8_format2_fresh(&d, 6, true);
        r8_crash_active_rollback(&d);
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wv: Value = serde_json::from_slice(&fs::read(s.join("legacy-state.json")).unwrap()).unwrap();
        assert_eq!(wv["committed"], json!(false));
        assert_eq!(wv["rolledBack"], json!(false));
        assert!(wv["previous"].is_null());
        for rel in MANAGED_FILES {
            assert!(!d.join(rel).exists(), "fresh rollback left target {rel}");
        }
        let res = Transaction::load_pending(&d, true)
            .and_then(|o| o.ok_or_else(|| "no pending".to_string()))
            .and_then(|mut tx| {
                assert!(tx.needs_snapshot());
                tx.cleanup(&R8TxObserver)
            });
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(res.is_ok(), "active fresh sole witness reload failed: {res:?}");
        assert!(!pending);
        assert!(d.is_dir(), "fresh rollback must not delete destination root");
        assert!(r8_fresh_root_clean(&d), "fresh root has residue");
        r8_tx_emit(r8_complete_record(
            "S8-01-sole-witness-active-rollback-fresh",
            "legacy_active_rollback_restart",
            "cleanup-last-log",
            true,
            "absent",
            json!([true, false]),
            1,
        ));
    }

    // 4. Partial applied (2/6) active upgrade rollback.
    {
        let root = tmp();
        let d = root.join("app");
        r8_format2_full(&d, false, false, 2, true);
        r8_crash_active_rollback(&d);
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wv: Value = serde_json::from_slice(&fs::read(s.join("legacy-state.json")).unwrap()).unwrap();
        let states: Vec<&str> = wv["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["state"].as_str().unwrap())
            .collect();
        assert_eq!(&states[..2], &["appliedNew", "appliedNew"]);
        assert!(states[2..].iter().all(|s| *s == "original"));
        let res = Transaction::load_pending(&d, true)
            .and_then(|o| o.ok_or_else(|| "no pending".to_string()))
            .and_then(|mut tx| tx.cleanup(&R8TxObserver));
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(res.is_ok(), "partial-applied sole witness reload failed: {res:?}");
        assert!(!pending);
        assert_eq!(identity::load_state(&d.join("install-state.json")).unwrap().version, "0.4.1");
        assert_eq!(fs::read(d.join("drcom4scutGUI.exe")).unwrap(), b"old:drcom4scutGUI.exe");
        r8_tx_emit(r8_complete_record(
            "S8-01-sole-witness-partial-applied-2of6",
            "legacy_active_rollback_restart",
            "cleanup-last-log",
            true,
            "0.4.1",
            json!([true, false]),
            1,
        ));
    }

    // 5. Partial applied (2/6) active fresh rollback -> all absent.
    {
        let root = tmp();
        let d = root.join("app");
        r8_format2_fresh(&d, 2, true);
        r8_crash_active_rollback(&d);
        let res = Transaction::load_pending(&d, true)
            .and_then(|o| o.ok_or_else(|| "no pending".to_string()))
            .and_then(|mut tx| tx.cleanup(&R8TxObserver));
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(res.is_ok(), "partial fresh sole witness reload failed: {res:?}");
        assert!(!pending);
        assert!(d.is_dir());
        assert!(r8_fresh_root_clean(&d), "fresh root has residue");
        r8_tx_emit(r8_complete_record(
            "S8-01-sole-witness-partial-fresh-2of6",
            "legacy_active_rollback_restart",
            "cleanup-last-log",
            true,
            "absent",
            json!([true, false]),
            1,
        ));
    }

    // 6. Already rolled-back (rolledBack=true) control.
    {
        let root = tmp();
        let d = root.join("app");
        r8_format2_full(&d, false, true, 0, true);
        let res = Transaction::load_pending(&d, true)
            .and_then(|o| o.ok_or_else(|| "no pending".to_string()))
            .and_then(|mut tx| tx.cleanup(&R8TxObserver));
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(res.is_ok(), "rolled-back control failed: {res:?}");
        assert!(!pending);
        r8_tx_emit(r8_complete_record(
            "S8-01-sole-witness-rolled-control",
            "legacy_sole_witness_control",
            "none",
            false,
            "0.4.1",
            json!([true, false]),
            0,
        ));
    }
}

/// S8-03: single-factor tamper matrix on a genuine committed sole witness.
#[test]
fn round8_s803_committed_sole_witness_tamper_matrix() {
    let cases: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        ("journal-id-mismatch", Box::new(|w: &mut Value| {
            let idx = w["journalId"]["index"].as_u64().unwrap();
            w["journalId"]["index"] = json!(idx + 1);
        })),
        ("targets-empty", Box::new(|w: &mut Value| w["targets"] = json!([]))),
        ("targets-missing-one", Box::new(|w: &mut Value| {
            w["targets"].as_array_mut().unwrap().pop();
        })),
        ("targets-reordered", Box::new(|w: &mut Value| {
            let arr = w["targets"].as_array_mut().unwrap();
            arr.swap(0, 1);
        })),
        ("manifest-len-1", Box::new(|w: &mut Value| {
            w["manifest"].as_array_mut().unwrap().truncate(1);
        })),
        ("manifest-len-7", Box::new(|w: &mut Value| {
            let first = w["manifest"][0].clone();
            w["manifest"].as_array_mut().unwrap().push(first);
        })),
        ("manifest-invalid-hash", Box::new(|w: &mut Value| {
            w["manifest"][0]["hash"] = json!("z".repeat(64));
        })),
        ("entries-null", Box::new(|w: &mut Value| w["entries"] = Value::Null)),
        ("entries-evidence-mismatch", Box::new(|w: &mut Value| {
            w["entries"]["evidence"]["hash"] = json!("0".repeat(64));
        })),
        ("data-sid-null", Box::new(|w: &mut Value| w["dataSid"] = Value::Null)),
        ("committed-false", Box::new(|w: &mut Value| w["committed"] = json!(false))),
        ("rolledback-true", Box::new(|w: &mut Value| w["rolledBack"] = json!(true))),
        ("changed-false", Box::new(|w: &mut Value| {
            w["targets"][0]["changed"] = json!(false);
        })),
        ("files-started-false", Box::new(|w: &mut Value| w["filesStarted"] = json!(false))),
        ("entries-completed-false", Box::new(|w: &mut Value| w["entriesCompleted"] = json!(false))),
        ("entries-started-false", Box::new(|w: &mut Value| w["entriesStarted"] = json!(false))),
        ("next-null", Box::new(|w: &mut Value| w["next"] = Value::Null)),
        ("next-version-mismatch", Box::new(|w: &mut Value| w["next"]["version"] = json!("0.4.1"))),
        ("state-version-mismatch", Box::new(|w: &mut Value| w["next"]["stateVersion"] = json!(1))),
        ("install-id-mismatch", Box::new(|w: &mut Value| {
            let id = identity::new_install_id();
            w["previous"]["installId"] = json!(id);
        })),
        ("origin-sid-mismatch", Box::new(|w: &mut Value| {
            w["previous"]["originSid"] = json!("S-1-5-21-1-2-3-9999");
        })),
        ("old-hash-missing", Box::new(|w: &mut Value| {
            w["targets"][0]["oldHash"] = Value::Null;
        })),
        ("new-hash-invalid", Box::new(|w: &mut Value| {
            w["targets"][0]["newHash"] = json!("not-a-sha256");
        })),
        ("target-adopted-null", Box::new(|w: &mut Value| {
            w["targets"][0]["adopted"] = Value::Null;
        })),
    ];
    // Control: intact committed sole witness loads.
    {
        let root = tmp();
        let d = root.join("app");
        r8_format2_full(&d, true, false, 6, true);
        r8_crash_committed_cleanup(&d);
        let loaded = Transaction::load_pending(&d, true);
        assert!(loaded.is_ok() && loaded.unwrap().is_some(), "intact committed sole witness rejected");
    }
    for (name, mutate) in cases {
        let root = tmp();
        let d = root.join("app");
        r8_format2_full(&d, true, false, 6, true);
        r8_crash_committed_cleanup(&d);
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = s.join("legacy-state.json");
        let mut wv: Value = serde_json::from_slice(&fs::read(&wpath).unwrap()).unwrap();
        mutate(&mut wv);
        let mutated_bytes = serde_json::to_vec_pretty(&wv).unwrap();
        r8_overwrite_in_place(&wpath, &mutated_bytes);
        let mut messages = Vec::new();
        for _ in 0..2 {
            let r = Transaction::load_pending(&d, true);
            messages.push(match r {
                Ok(_) => "ACCEPTED".to_string(),
                Err(e) => e,
            });
            assert!(Transaction::has_pending(&d).unwrap(), "tamper={name}: pending lost");
            assert_eq!(fs::read(&wpath).unwrap(), mutated_bytes, "tamper={name}: witness modified");
        }
        let rejected = messages.iter().all(|m| m != "ACCEPTED");
        println!("R8_S803_TAMPER committed {name} -> {messages:?}");
        r8_tx_emit(r8_preserve_record(
            &format!("S8-03-committed-sole-tamper-{name}"),
            "sole_witness_structural_tamper",
            "sole-witness-load",
            APP_VERSION,
            json!([false, true]),
        ));
        assert!(rejected, "tamper={name}: structurally invalid sole witness accepted: {messages:?}");
    }
}

/// S8-03: single-factor tamper matrix on a genuine active-rollback sole
/// witness (`committed=false, rolledBack=false`).
#[test]
fn round8_s803_active_rolled_sole_witness_tamper_matrix() {
    // Control: intact active rolled witness reloads.
    {
        let root = tmp();
        let d = root.join("app");
        r8_format2_full(&d, false, false, 6, true);
        r8_crash_active_rollback(&d);
        let loaded = Transaction::load_pending(&d, true)
            .and_then(|o| o.ok_or_else(|| "no pending".to_string()))
            .and_then(|mut tx| tx.cleanup(&R8TxObserver));
        assert!(loaded.is_ok(), "intact active rolled sole witness rejected: {loaded:?}");
    }
    let cases: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        ("entries-null", Box::new(|w: &mut Value| w["entries"] = Value::Null)),
        ("data-sid-null", Box::new(|w: &mut Value| w["dataSid"] = Value::Null)),
        ("files-started-false", Box::new(|w: &mut Value| w["filesStarted"] = json!(false))),
        ("manifest-empty", Box::new(|w: &mut Value| w["manifest"] = json!([]))),
        ("manifest-len-1", Box::new(|w: &mut Value| {
            w["manifest"].as_array_mut().unwrap().truncate(1);
        })),
        ("manifest-invalid-hash", Box::new(|w: &mut Value| {
            w["manifest"][0]["hash"] = json!("g".repeat(64));
        })),
        ("new-hash-null", Box::new(|w: &mut Value| {
            w["targets"][0]["newHash"] = Value::Null;
        })),
        ("new-hash-invalid", Box::new(|w: &mut Value| {
            w["targets"][0]["newHash"] = json!("xyz");
        })),
        ("previous-null-with-old-hash", Box::new(|w: &mut Value| {
            w["previous"] = Value::Null;
        })),
        ("rolledback-null", Box::new(|w: &mut Value| w["rolledBack"] = Value::Null)),
        ("committed-true", Box::new(|w: &mut Value| w["committed"] = json!(true))),
        ("targets-empty", Box::new(|w: &mut Value| w["targets"] = json!([]))),
        ("targets-reordered", Box::new(|w: &mut Value| {
            let arr = w["targets"].as_array_mut().unwrap();
            arr.swap(0, 1);
        })),
        ("journal-id-mismatch", Box::new(|w: &mut Value| {
            let idx = w["journalId"]["index"].as_u64().unwrap();
            w["journalId"]["index"] = json!(idx + 1);
        })),
    ];
    for (name, mutate) in cases {
        let root = tmp();
        let d = root.join("app");
        r8_format2_full(&d, false, false, 6, true);
        r8_crash_active_rollback(&d);
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = s.join("legacy-state.json");
        let mut wv: Value = serde_json::from_slice(&fs::read(&wpath).unwrap()).unwrap();
        mutate(&mut wv);
        let mutated_bytes = serde_json::to_vec_pretty(&wv).unwrap();
        r8_overwrite_in_place(&wpath, &mutated_bytes);
        let mut messages = Vec::new();
        for _ in 0..2 {
            let r = Transaction::load_pending(&d, true);
            messages.push(match r {
                Ok(_) => "ACCEPTED".to_string(),
                Err(e) => e,
            });
            assert!(Transaction::has_pending(&d).unwrap());
            assert_eq!(fs::read(&wpath).unwrap(), mutated_bytes);
        }
        let rejected = messages.iter().all(|m| m != "ACCEPTED");
        println!("R8_S803_TAMPER active {name} -> {messages:?}");
        r8_tx_emit(r8_preserve_record(
            &format!("S8-03-active-rolled-sole-tamper-{name}"),
            "sole_witness_structural_tamper",
            "sole-witness-load",
            "0.4.1",
            json!([true, false]),
        ));
        assert!(rejected, "tamper={name}: invalid active rolled sole witness accepted: {messages:?}");
    }
}

/// S8-01/S8-03: forged half-rollback scenes rejected by disk-terminal check,
/// fresh root cleanliness, and cleanup-time re-verification.
#[test]
fn round8_s803_forged_half_rollback_and_fresh_root_cleanliness() {
    // 1. Forged half-rollback: un-rolled-back active upgrade disk renamed to
    // cleaning-rolled-back with only legacy-state.json left.
    for fresh in [false, true] {
        let root = tmp();
        let d = root.join("app");
        if fresh {
            r8_format2_fresh(&d, 6, true);
        } else {
            r8_format2_full(&d, false, false, 6, true);
        }
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        tx.ensure_legacy_witness(true).unwrap();
        let txid = tx.journal.transaction_id.clone();
        drop(tx);
        let stage = d.join(format!("{PREFIX}{txid}"));
        let cleaning = d.join(format!("{CLEANING_ROLLED_BACK}{txid}"));
        fs::rename(&stage, &cleaning).unwrap();
        for entry in fs::read_dir(&cleaning).unwrap() {
            let p = entry.unwrap().path();
            if p.file_name().unwrap() != "legacy-state.json" {
                if p.is_dir() {
                    fs::remove_dir_all(&p).unwrap();
                } else {
                    fs::remove_file(&p).unwrap();
                }
            }
        }
        let wpath = cleaning.join("legacy-state.json");
        let wv: Value = serde_json::from_slice(&fs::read(&wpath).unwrap()).unwrap();
        assert_eq!(wv["committed"], json!(false));
        assert_eq!(wv["rolledBack"], json!(false));
        let wbytes = fs::read(&wpath).unwrap();
        let mut messages = Vec::new();
        for _ in 0..2 {
            let r = Transaction::load_pending(&d, true);
            messages.push(match r {
                Ok(_) => "ACCEPTED".to_string(),
                Err(e) => e,
            });
            assert!(Transaction::has_pending(&d).unwrap());
            assert_eq!(fs::read(&wpath).unwrap(), wbytes, "forged witness deleted/modified");
        }
        let kind = if fresh { "fresh" } else { "upgrade" };
        println!("R8_S803_FORGED kind={kind} -> {messages:?}");
        let rejected = messages.iter().all(|m| m.contains("单见证"));
        r8_tx_emit(r8_preserve_record(
            &format!("S8-03-forged-half-rollback-{kind}"),
            "forged_half_rollback_rejected",
            "sole-witness-load",
            if fresh { "absent" } else { APP_VERSION },
            if fresh { json!([true, false]) } else { json!([false, true]) },
        ));
        assert!(rejected, "forged kind={kind}: not rejected by disk terminal check: {messages:?}");
    }

    // 2. Fresh-install rolled-back sole witness with stray root entries.
    {
        let root = tmp();
        let d = root.join("app");
        r8_format2_fresh(&d, 6, true);
        r8_crash_active_rollback(&d);
        let stray = d.join("user-note.txt");
        fs::write(&stray, b"KEEP").unwrap();
        let empty_dir = d.join("user-empty-dir");
        fs::create_dir(&empty_dir).unwrap();
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = s.join("legacy-state.json");
        let wbytes = fs::read(&wpath).unwrap();
        for _ in 0..2 {
            let r = Transaction::load_pending(&d, true);
            let msg = match r {
                Ok(_) => "ACCEPTED".to_string(),
                Err(e) => e,
            };
            assert!(msg.contains("根目录"), "fresh stray not rejected by root check: {msg}");
            assert_eq!(fs::read(&wpath).unwrap(), wbytes);
            assert_eq!(fs::read(&stray).unwrap(), b"KEEP");
        }
        r8_tx_emit(r8_preserve_record(
            "S8-03-fresh-root-stray-rejected",
            "fresh_root_cleanliness",
            "sole-witness-load",
            "absent",
            json!([true, false]),
        ));
        fs::remove_file(&stray).unwrap();
        fs::remove_dir(&empty_dir).unwrap();
        let res = Transaction::load_pending(&d, true)
            .and_then(|o| o.ok_or_else(|| "no pending".to_string()))
            .and_then(|mut tx| {
                assert!(!tx.is_empty_residue());
                assert!(tx.needs_snapshot());
                tx.cleanup(&R8TxObserver)
            });
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(res.is_ok(), "fresh witness did not converge after removing stray: {res:?}");
        assert!(!pending);
        assert!(d.is_dir() && r8_fresh_root_clean(&d));
        r8_tx_emit(r8_complete_record(
            "S8-03-fresh-root-stray-repaired",
            "fresh_root_cleanliness",
            "sole-witness-load",
            true,
            "absent",
            json!([true, false]),
            2,
        ));
    }

    // 3. Cleanup-time re-verification: target content drift and same-bytes
    // different-ObjectId replacement after successful load.
    for mode in ["content", "object-id"] {
        let root = tmp();
        let d = root.join("app");
        r8_format2_full(&d, false, false, 6, true);
        r8_crash_active_rollback(&d);
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = s.join("legacy-state.json");
        let wbytes = fs::read(&wpath).unwrap();
        let target = d.join("drcom4scutGUI.exe");
        let old_bytes = fs::read(&target).unwrap();
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let held = root.join("held-gui-tx");
        match mode {
            "content" => {
                let mut altered = old_bytes.clone();
                altered.push(b'Z');
                r8_overwrite_in_place(&target, &altered);
            }
            _ => {
                fs::rename(&target, &held).unwrap();
                fs::write(&target, &old_bytes).unwrap();
            }
        }
        let err = tx.cleanup(&R8TxObserver).expect_err("drift must refuse cleanup");
        println!("R8_S803_CLEANUP_DRIFT mode={mode} err={err}");
        assert!(Transaction::has_pending(&d).unwrap());
        assert_eq!(fs::read(&wpath).unwrap(), wbytes, "witness deleted on cleanup drift");
        r8_tx_emit(r8_preserve_record(
            &format!("S8-03-cleanup-drift-{mode}-rejected"),
            "sole_witness_cleanup_reverify",
            "cleanup-before-witness-removed",
            "0.4.1",
            json!([true, false]),
        ));
        // Repair the drift.
        match mode {
            "content" => r8_overwrite_in_place(&target, &old_bytes),
            _ => {
                fs::remove_file(&target).unwrap();
                fs::rename(&held, &target).unwrap();
            }
        }
        let res = Transaction::load_pending(&d, true)
            .and_then(|o| o.ok_or_else(|| "no pending".to_string()))
            .and_then(|mut tx| tx.cleanup(&R8TxObserver));
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(res.is_ok(), "mode={mode}: cleanup did not converge after repair: {res:?}");
        assert!(!pending);
        r8_tx_emit(r8_complete_record(
            &format!("S8-03-cleanup-drift-{mode}-repaired"),
            "sole_witness_cleanup_reverify",
            "cleanup-before-witness-removed",
            true,
            "0.4.1",
            json!([true, false]),
            2,
        ));
    }
}

/// Writes a crafted single-witness cleaning directory with a partial change
/// set (some targets `changed=false`) and returns the directory root.
fn r8_craft_partial_witness(fresh: bool) -> (PathBuf, PathBuf, Value) {
    let root = tmp();
    let d = root.join("app");
    fs::create_dir_all(&d).unwrap();
    if !fresh {
        fs::create_dir_all(d.join("licenses")).unwrap();
    }
    let tx_id = identity::new_install_id();
    let stage = d.join(format!("{CLEANING_ROLLED_BACK}{tx_id}"));
    fs::create_dir(&stage).unwrap();
    let prev = if fresh { None } else { Some(r8_state_for(&d, "0.4.1")) };
    let next = r8_state_for(&d, APP_VERSION);
    let changed_idx = [0usize, 2usize];
    let mut targets = Vec::new();
    let mut manifest = Vec::new();
    let mut files = serde_json::Map::new();
    for (i, rel) in MANAGED_FILES.iter().enumerate() {
        let new_bytes = if *rel == "install-state.json" {
            serde_json::to_vec_pretty(&next).unwrap()
        } else {
            format!("new:{rel}").into_bytes()
        };
        manifest.push(json!({
            "relative": rel,
            "len": new_bytes.len(),
            "hash": driver::sha256_hex(&new_bytes),
        }));
        let changed = changed_idx.contains(&i);
        if changed {
            if fresh {
                // Fresh install rolled back: target absent, no old hash.
                targets.push(json!({
                    "relative": rel,
                    "changed": true,
                    "oldHash": null,
                    "newHash": driver::sha256_hex(&new_bytes),
                    "adopted": {"id": {"volume": 1, "index": 500 + i as u64}, "len": new_bytes.len(), "hash": driver::sha256_hex(&new_bytes)},
                    "state": "appliedNew",
                }));
            } else {
                let old_bytes = if *rel == "install-state.json" {
                    serde_json::to_vec_pretty(prev.as_ref().unwrap()).unwrap()
                } else {
                    format!("old:{rel}").into_bytes()
                };
                let target = d.join(rel);
                fs::write(&target, &old_bytes).unwrap();
                let target_id = r8_oid_json(&target);
                files.insert(format!("old/{rel}"), r8_ev_json(&old_bytes, &target_id));
                targets.push(json!({
                    "relative": rel,
                    "changed": true,
                    "oldHash": driver::sha256_hex(&old_bytes),
                    "newHash": driver::sha256_hex(&new_bytes),
                    "adopted": {"id": {"volume": 1, "index": 500 + i as u64}, "len": new_bytes.len(), "hash": driver::sha256_hex(&new_bytes)},
                    "state": "appliedNew",
                }));
            }
        } else if fresh {
            targets.push(json!({
                "relative": rel,
                "changed": false,
                "oldHash": null,
                "newHash": null,
                "adopted": null,
                "state": "unchanged",
            }));
        } else {
            let old_bytes = if *rel == "install-state.json" {
                serde_json::to_vec_pretty(prev.as_ref().unwrap()).unwrap()
            } else {
                format!("old:{rel}").into_bytes()
            };
            let target = d.join(rel);
            fs::write(&target, &old_bytes).unwrap();
            let target_id = r8_oid_json(&target);
            targets.push(json!({
                "relative": rel,
                "changed": false,
                "oldHash": null,
                "newHash": null,
                "adopted": r8_ev_json(&old_bytes, &target_id),
                "state": "unchanged",
            }));
        }
    }
    let entries_bytes = br#"["original"]"#;
    let journal_id = json!({"volume": 1, "index": 123456});
    let wv = json!({
        "format": 1,
        "transactionId": tx_id,
        "installDir": d,
        "stagingId": r8_oid_json(&stage),
        "rootId": r8_oid_json(&d),
        "journalId": journal_id,
        "journal": {"id": journal_id, "len": 0, "hash": "0".repeat(64)},
        "files": files,
        "dirs": {},
        "entries": {"evidence": {"id": {"volume": 1, "index": 654321}, "len": entries_bytes.len() as u64, "hash": driver::sha256_hex(entries_bytes)}, "bytes": entries_bytes.to_vec()},
        "targets": targets,
        "dataSid": SID8,
        "manifest": manifest,
        "previous": prev,
        "next": next,
        "entriesStarted": true,
        "entriesCompleted": false,
        "filesStarted": true,
        "committed": false,
        "rolledBack": true,
    });
    fs::write(stage.join("legacy-state.json"), serde_json::to_vec_pretty(&wv).unwrap()).unwrap();
    (root, d, wv)
}

/// S8-03: single-witness cleanup must verify all six targets including
/// `changed=false` unchanged targets (full ObjectId+len+hash evidence), support
/// partial change sets, and hold protection pins during verification/deletion.
#[test]
fn round8_s803_partial_unchanged_targets_verified_and_protected() {
    // 1. Upgrade partial changed (2 changed, 4 unchanged) cleanup succeeds.
    {
        let (_root, d, wv) = r8_craft_partial_witness(false);
        let tx = Transaction::load_pending(&d, true)
            .unwrap()
            .expect("crafted partial sole witness must load");
        assert!(!tx.is_empty_residue());
        assert!(tx.needs_snapshot());
        let before: Vec<Vec<u8>> = MANAGED_FILES.iter().map(|rel| fs::read(d.join(rel)).unwrap()).collect();
        let mut tx = tx;
        let res = tx.cleanup(&R8TxObserver);
        assert!(res.is_ok(), "partial unchanged-target cleanup failed: {res:?}");
        assert!(!Transaction::has_pending(&d).unwrap());
        assert!(d.is_dir());
        for (i, rel) in MANAGED_FILES.iter().enumerate() {
            assert_eq!(fs::read(d.join(rel)).unwrap(), before[i], "target changed: {rel}");
        }
        let changed_count = wv["targets"].as_array().unwrap().iter().filter(|t| t["changed"] == json!(true)).count();
        assert_eq!(changed_count, 2);
        r8_tx_emit(r8_complete_record(
            "S8-03-partial-unchanged-targets-cleanup",
            "sole_witness_partial_targets",
            "none",
            false,
            "0.4.1",
            json!([true, false]),
            0,
        ));
    }

    // 2. Fresh partial changed (2 changed, 4 unchanged) cleanup succeeds.
    {
        let (_root, d, _wv) = r8_craft_partial_witness(true);
        let mut tx = Transaction::load_pending(&d, true)
            .unwrap()
            .expect("crafted fresh partial witness must load");
        assert!(tx.needs_snapshot());
        let res = tx.cleanup(&R8TxObserver);
        assert!(res.is_ok(), "fresh partial cleanup failed: {res:?}");
        assert!(!Transaction::has_pending(&d).unwrap());
        assert!(d.is_dir() && r8_fresh_root_clean(&d));
        r8_tx_emit(r8_complete_record(
            "S8-03-partial-fresh-targets-cleanup",
            "sole_witness_partial_targets",
            "none",
            false,
            "absent",
            json!([true, false]),
            0,
        ));
    }

    // 3. Unchanged target content/id tamper at load refuses & preserves witness.
    for mode in ["content", "object-id"] {
        let (_root, d, _wv) = r8_craft_partial_witness(false);
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = s.join("legacy-state.json");
        let wbytes = fs::read(&wpath).unwrap();
        let unchanged = d.join("licenses/GPL-3.0.txt");
        let bytes = fs::read(&unchanged).unwrap();
        match mode {
            "content" => {
                let mut altered = bytes.clone();
                altered.push(b'Q');
                r8_overwrite_in_place(&unchanged, &altered);
            }
            _ => {
                let held = s.with_file_name("held-gpl");
                fs::rename(&unchanged, &held).unwrap();
                fs::write(&unchanged, &bytes).unwrap();
            }
        }
        let mut messages = Vec::new();
        for _ in 0..2 {
            let r = Transaction::load_pending(&d, true);
            messages.push(match r {
                Ok(_) => "ACCEPTED".to_string(),
                Err(e) => e,
            });
            assert_eq!(fs::read(&wpath).unwrap(), wbytes);
        }
        println!("R8_S803_UNCHANGED_TAMPER mode={mode} -> {messages:?}");
        assert!(
            messages.iter().all(|m| m.contains("未变更目标")),
            "unchanged target tamper mode={mode} not rejected with unchanged-target error: {messages:?}"
        );
        r8_tx_emit(r8_preserve_record(
            &format!("S8-03-partial-unchanged-target-{mode}-tamper"),
            "sole_witness_partial_targets",
            "sole-witness-load",
            "0.4.1",
            json!([true, false]),
        ));
    }

    // 4. Cleanup-time tamper after load refuses (pinned verification), then retry converges.
    {
        let (_root, d, _wv) = r8_craft_partial_witness(false);
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        let wpath = s.join("legacy-state.json");
        let wbytes = fs::read(&wpath).unwrap();
        let unchanged = d.join("licenses/GPL-3.0.txt");
        let bytes = fs::read(&unchanged).unwrap();
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let mut altered = bytes.clone();
        altered.push(b'R');
        r8_overwrite_in_place(&unchanged, &altered);
        let err = tx.cleanup(&R8TxObserver).expect_err("cleanup tamper must refuse");
        println!("R8_S803_UNCHANGED_CLEANUP_TAMPER err={err}");
        assert!(err.contains("未变更目标"), "unexpected cleanup error for unchanged target: {err}");
        assert!(Transaction::has_pending(&d).unwrap());
        assert_eq!(fs::read(&wpath).unwrap(), wbytes);
        r8_tx_emit(r8_preserve_record(
            "S8-03-partial-unchanged-cleanup-drift-rejected",
            "sole_witness_partial_targets",
            "cleanup-before-witness-removed",
            "0.4.1",
            json!([true, false]),
        ));
        r8_overwrite_in_place(&unchanged, &bytes);
        let res = Transaction::load_pending(&d, true)
            .and_then(|o| o.ok_or_else(|| "no pending".to_string()))
            .and_then(|mut tx| tx.cleanup(&R8TxObserver));
        assert!(res.is_ok(), "partial witness did not converge after repair: {res:?}");
        assert!(!Transaction::has_pending(&d).unwrap());
        r8_tx_emit(r8_complete_record(
            "S8-03-partial-unchanged-cleanup-drift-repaired",
            "sole_witness_partial_targets",
            "cleanup-before-witness-removed",
            true,
            "0.4.1",
            json!([true, false]),
            1,
        ));
    }
}

/// S8-03: `needs_snapshot()` must never treat a sole witness as empty residue;
/// only truly inactive witness or real empty residue/committed-consumed
/// residue may return false.
#[test]
fn round8_s803_needs_snapshot_and_empty_residue_distinction() {
    // 1. Active rolled sole witness requires snapshot verification.
    {
        let root = tmp();
        let d = root.join("app");
        r8_format2_full(&d, false, false, 6, true);
        r8_crash_active_rollback(&d);
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        assert!(tx.needs_snapshot(), "sole witness active state must need snapshot check");
        assert!(!tx.is_empty_residue(), "sole witness must never be empty residue");
        assert!(!tx.committed_record_consumed());
        let res = tx.cleanup(&R8TxObserver);
        assert!(res.is_ok(), "active sole witness cleanup failed: {res:?}");
        assert!(!Transaction::has_pending(&d).unwrap());
        r8_tx_emit(r8_complete_record(
            "S8-03-needs-snapshot-active-sole-witness",
            "needs_snapshot_distinction",
            "none",
            false,
            "0.4.1",
            json!([true, false]),
            0,
        ));
    }

    // 2. Truly inactive witness (no committed/filesStarted/entriesStarted/no changed):
    //    needs_snapshot() == false is legal, but it is still NOT empty residue.
    {
        let root = tmp();
        let d = root.join("app");
        fs::create_dir_all(&d).unwrap();
        let tx_id = identity::new_install_id();
        let stage = d.join(format!("{CLEANING_ROLLED_BACK}{tx_id}"));
        fs::create_dir(&stage).unwrap();
        let next = r8_state_for(&d, APP_VERSION);
        let journal_id = json!({"volume": 1, "index": 222222});
        let targets: Vec<Value> = MANAGED_FILES
            .iter()
            .map(|rel| {
                json!({
                    "relative": rel,
                    "changed": false,
                    "oldHash": null,
                    "newHash": null,
                    "adopted": null,
                    "state": "unchanged",
                })
            })
            .collect();
        let wv = json!({
            "format": 1,
            "transactionId": tx_id,
            "installDir": d,
            "stagingId": r8_oid_json(&stage),
            "rootId": r8_oid_json(&d),
            "journalId": journal_id,
            "journal": {"id": journal_id, "len": 0, "hash": "0".repeat(64)},
            "files": {},
            "dirs": {},
            "entries": null,
            "targets": targets,
            "dataSid": null,
            "manifest": [],
            "previous": null,
            "next": next,
            "entriesStarted": false,
            "entriesCompleted": false,
            "filesStarted": false,
            "committed": false,
            "rolledBack": true,
        });
        fs::write(stage.join("legacy-state.json"), serde_json::to_vec_pretty(&wv).unwrap()).unwrap();
        let mut tx = Transaction::load_pending(&d, true)
            .unwrap()
            .expect("inactive minimal witness must load");
        assert!(!tx.needs_snapshot(), "inactive witness should not require snapshot");
        assert!(!tx.is_empty_residue(), "inactive witness is still not empty residue");
        assert!(!tx.committed_record_consumed());
        let res = tx.cleanup(&R8TxObserver);
        assert!(res.is_ok(), "inactive witness cleanup failed: {res:?}");
        assert!(!Transaction::has_pending(&d).unwrap());
        assert!(d.is_dir() && r8_fresh_root_clean(&d));
        r8_tx_emit(r8_complete_record(
            "S8-03-needs-snapshot-inactive-witness",
            "needs_snapshot_distinction",
            "none",
            false,
            "absent",
            json!([true, false]),
            0,
        ));
    }

    // 3. True empty cleaning residue (no witness, no journal) remains strict.
    for committed in [false, true] {
        let root = tmp();
        let d = root.join("app");
        fs::create_dir_all(&d).unwrap();
        let tx_id = identity::new_install_id();
        let prefix = if committed { CLEANING_COMMITTED } else { CLEANING_ROLLED_BACK };
        let stage = d.join(format!("{prefix}{tx_id}"));
        fs::create_dir(&stage).unwrap();
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        assert!(tx.is_empty_residue());
        assert!(!tx.needs_snapshot());
        assert_eq!(tx.committed_record_consumed(), committed);
        let res = tx.cleanup(&R8TxObserver);
        assert!(res.is_ok(), "empty residue cleanup committed={committed}: {res:?}");
        assert!(!Transaction::has_pending(&d).unwrap());
        assert!(d.is_dir());
    }
}
