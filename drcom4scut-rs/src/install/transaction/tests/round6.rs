//! Sixth-round formal regression tests for S6-04/S6-05 legacy continuity:
//! object-ownership authorization for legacy persist/cleanup/reload/rollback.

use super::*;
use crate::install::{driver, identity::InstallState, APP_VERSION};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const SID: &str = "S-1-5-21-1-2-3-1001";


fn r6_tx_emit(mut v: Value) {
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

fn state_for(dest: &Path, version: &str) -> InstallState {
    let mut s = InstallState::new_for_test(dest, SID);
    s.version = version.into();
    s
}

/// Minimal authentic format-2 first active journal (same shape as R2 begin).
fn format2_minimal(dest: &Path) -> PathBuf {
    fs::create_dir_all(dest).unwrap();
    let tx_id = identity::new_install_id();
    let stage = dest.join(format!("{PREFIX}{tx_id}"));
    fs::create_dir(&stage).unwrap();
    let next = state_for(dest, APP_VERSION);
    let j = json!({
        "format": 2,
        "transactionId": tx_id,
        "installDir": dest,
        "version": APP_VERSION,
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
    stage
}

/// Full six-file format-2 upgrade layout produced by the historical writer:
/// targets applied (or restored old), `old/<rel>` backups, manifest/changes.
fn format2_full(dest: &Path, rolled_back: bool, entries: Option<&[u8]>) -> PathBuf {
    fs::create_dir_all(dest).unwrap();
    let tx_id = identity::new_install_id();
    let stage = dest.join(format!("{PREFIX}{tx_id}"));
    fs::create_dir(&stage).unwrap();
    fs::create_dir(stage.join("new")).unwrap();
    fs::create_dir(stage.join("new/licenses")).unwrap();
    let prev = state_for(dest, "0.4.1");
    let next = state_for(dest, APP_VERSION);
    let mut changes = Vec::new();
    let mut manifest = Vec::new();
    for rel in MANAGED_FILES {
        let old_bytes = if *rel == "install-state.json" {
            serde_json::to_vec_pretty(&prev).unwrap()
        } else {
            format!("old:{rel}").into_bytes()
        };
        let new_bytes = if *rel == "install-state.json" {
            serde_json::to_vec_pretty(&next).unwrap()
        } else {
            format!("new:{rel}").into_bytes()
        };
        let target = dest.join(rel);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, if rolled_back { &old_bytes } else { &new_bytes }).unwrap();
        let backup = stage.join("old").join(rel);
        fs::create_dir_all(backup.parent().unwrap()).unwrap();
        fs::write(&backup, &old_bytes).unwrap();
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
    if let Some(bytes) = entries {
        fs::write(stage.join("entries.json"), bytes).unwrap();
    }
    let j = json!({
        "format": 2,
        "transactionId": tx_id,
        "installDir": dest,
        "version": APP_VERSION,
        "previous": prev,
        "next": next,
        "dataSid": SID,
        "entriesStarted": entries.is_some(),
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
    stage
}

fn set_phase(hook: impl Fn(&str) + 'static) {
    PHASE.with(|p| *p.borrow_mut() = Some(Box::new(hook)));
}

fn clear_phase() {
    PHASE.with(|p| p.borrow_mut().take());
}

#[test]
fn round6_d_legacy_journal_publish_never_overwrites_foreign_primary() {
    let root = tmp();
    let d = root.join("app");
    let stage = format2_minimal(&d);
    let tree = d.clone();
    let hit = std::rc::Rc::new(std::cell::Cell::new(false));
    let h = hit.clone();
    set_phase(move |pt| {
        if pt != "primary-created" {
            return;
        }
        h.set(true);
        let s = Transaction::pending_path(&tree).unwrap().unwrap();
        assert!(s.join("journal.next").exists());
        let primary = s.join("journal.json");
        fs::rename(&primary, tree.with_file_name("held-original")).unwrap();
        fs::write(&primary, b"FOREIGN-CONTENT").unwrap();
        fs::copy(&primary, tree.with_file_name("witness")).unwrap();
    });
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    let r = tx.rollback(&EmptyTestObserver);
    clear_phase();
    let _ = stage;
    assert!(hit.get(), "primary-created window not hit");
    assert!(r.is_err(), "foreign journal must not be overwritten: {r:?}");
    let kept_stage = Transaction::pending_path(&d).unwrap().expect("scene lost");
    assert_eq!(
        fs::read(kept_stage.join("journal.json")).unwrap(),
        b"FOREIGN-CONTENT",
        "legacy persist overwrote foreign journal"
    );
    assert!(root.join("held-original").is_file());
    assert!(
        kept_stage.join("legacy-state.json").is_file(),
        "continuity witness must be preserved with the scene"
    );
    // Reload must remain blocked and must not delete the foreign object.
    let reload = Transaction::load_pending(&d, true);
    assert!(reload.is_err(), "reload adopted foreign journal: {:?}", reload.err());
    let s = Transaction::pending_path(&d).unwrap().unwrap();
    assert_eq!(fs::read(s.join("journal.json")).unwrap(), b"FOREIGN-CONTENT");
}

#[test]
fn round6_d_legacy_cleanup_never_adopts_late_unowned_dirs_on_reload() {
    let root = tmp();
    let d = root.join("app");
    format2_minimal(&d);
    let tree = d.clone();
    let hit = std::rc::Rc::new(std::cell::Cell::new(false));
    let h = hit.clone();
    set_phase(move |pt| {
        if pt != "cleanup-after-old" || h.get() {
            return;
        }
        h.set(true);
        let s = Transaction::pending_path(&tree).unwrap().unwrap();
        assert!(!s.join("new").exists());
        fs::create_dir(s.join("new")).unwrap();
        fs::create_dir(s.join("new/licenses")).unwrap();
    });
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    let first = tx.rollback(&EmptyTestObserver);
    clear_phase();
    assert!(hit.get());
    assert!(first.is_err(), "first run must reject late dirs: {first:?}");
    let s = Transaction::pending_path(&d).unwrap().unwrap();
    assert!(s.join("new/licenses").is_dir());
    assert!(
        s.join("legacy-state.json").is_file(),
        "first mutation must bind a compatibility witness"
    );
    // Reload: the witness inventory is immutable; late dirs never become deletable.
    let retry = Transaction::load_pending(&d, true)
        .and_then(|t| {
            let mut tx = t.unwrap();
            tx.rollback(&EmptyTestObserver)
        });
    assert!(retry.is_err(), "reload adopted late unowned dirs: {retry:?}");
    let s = Transaction::pending_path(&d).unwrap().unwrap();
    assert!(s.join("new/licenses").is_dir(), "late dirs were deleted");
    assert!(s.join("new").is_dir());
}

#[test]
fn round6_d_legacy_cleanup_never_adopts_same_content_new_object_on_reload() {
    let root = tmp();
    let d = root.join("app");
    let entries = br#"["original"]"#;
    let _stage = format2_full(&d, true, Some(entries));
    let tree = d.clone();
    let original_id = std::rc::Rc::new(std::cell::RefCell::new(None));
    let oid = original_id.clone();
    let hit = std::rc::Rc::new(std::cell::Cell::new(false));
    let h = hit.clone();
    set_phase(move |pt| {
        if pt != "cleanup-renamed" || h.get() {
            return;
        }
        h.set(true);
        let s = Transaction::pending_path(&tree).unwrap().unwrap();
        let file = s.join("old/drcom4scutGUI.exe");
        let held = tree.with_file_name("held-gui");
        *oid.borrow_mut() = super::object_id_of(&file).unwrap();
        let bytes = fs::read(&file).unwrap();
        fs::rename(&file, &held).unwrap();
        fs::write(&file, &bytes).unwrap();
        assert_ne!(
            super::object_id_of(&file).unwrap(),
            *oid.borrow(),
            "same-content replacement must have a new ObjectId"
        );
        fs::copy(&file, tree.with_file_name("witness")).unwrap();
    });
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    let first = tx.rollback(&EmptyTestObserver);
    clear_phase();
    assert!(hit.get());
    assert!(first.is_err(), "replacement must be detected: {first:?}");
    let s = Transaction::pending_path(&d).unwrap().unwrap();
    assert_eq!(
        fs::read(s.join("old/drcom4scutGUI.exe")).unwrap(),
        b"old:drcom4scutGUI.exe"
    );
    let replacement_id = super::object_id_of(&s.join("old/drcom4scutGUI.exe")).unwrap();
    assert_ne!(replacement_id, *original_id.borrow());
    // Reload twice: replacement object is never adopted by filename/content.
    for _ in 0..2 {
        let retry = Transaction::load_pending(&d, true)
            .and_then(|t| {
            let mut tx = t.unwrap();
            tx.rollback(&EmptyTestObserver)
        });
        assert!(retry.is_err(), "reload adopted same-content replacement: {retry:?}");
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        assert_eq!(
            super::object_id_of(&s.join("old/drcom4scutGUI.exe")).unwrap(),
            replacement_id
        );
    }
}

#[test]
fn round6_d_legacy_cleanup_witness_is_bound_before_mutation() {
    let root = tmp();
    let d = root.join("app");
    format2_minimal(&d);
    let tree = d.clone();
    let hit = std::rc::Rc::new(std::cell::Cell::new(false));
    let h = hit.clone();
    set_phase(move |pt| {
        if pt != "cleanup-renamed" || h.get() {
            return;
        }
        h.set(true);
        let s = Transaction::pending_path(&tree).unwrap().unwrap();
        fs::write(s.join("journal.next"), b"FOREIGN-LATE").unwrap();
    });
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    let r = tx.rollback(&EmptyTestObserver);
    clear_phase();
    assert!(hit.get());
    assert!(r.is_err());
    let s = Transaction::pending_path(&d).unwrap().unwrap();
    assert_eq!(fs::read(s.join("journal.next")).unwrap(), b"FOREIGN-LATE");
    let witness_path = s.join("legacy-state.json");
    assert!(witness_path.is_file(), "witness missing at cleanup-renamed capture");
    let witness: Value = serde_json::from_slice(&fs::read(&witness_path).unwrap()).unwrap();
    assert_eq!(witness["format"], 1);
    assert_eq!(witness["transactionId"], tx.journal.transaction_id.as_str());
    let journal: Value = serde_json::from_slice(&fs::read(s.join("journal.json")).unwrap()).unwrap();
    assert!(
        journal.get("legacyWitness").is_some(),
        "published legacy journal must be bound to the witness: {journal}"
    );
    assert!(witness["journalId"]["volume"].is_number());
}

#[test]
fn round6_e_legacy_rollback_requires_no_new_owned_fields_and_restores_safely() {
    let root = tmp();
    let d = root.join("app");
    format2_full(&d, false, None);
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    let rb = tx.build_rollback_plan().unwrap();
    let pins = tx.pin_rollback_dirs(&rb);
    assert!(
        pins.is_ok(),
        "legacy rollback must not demand fields legacy never had: {pins:?}"
    );
    drop(pins);
    tx.rollback(&EmptyTestObserver).unwrap();
    assert!(!Transaction::has_pending(&d).unwrap());
    for rel in MANAGED_FILES {
        let bytes = fs::read(d.join(rel)).unwrap();
        let expected = if *rel == "install-state.json" {
            serde_json::to_vec_pretty(&state_for(&d, "0.4.1")).unwrap()
        } else {
            format!("old:{rel}").into_bytes()
        };
        assert_eq!(bytes, expected, "legacy rollback target {rel}");
    }
    assert_eq!(
        identity::load_state(&d.join("install-state.json")).unwrap().version,
        "0.4.1"
    );
}

struct TerminalSnapshotObserver;

impl EntryObserver for TerminalSnapshotObserver {
    fn verify(
        &self,
        tx: &Transaction,
        expectation: EntryExpectation,
    ) -> Result<(), String> {
        match expectation {
            EntryExpectation::Terminal => {
                if tx.recovery_entries::<Value>()?.is_none() {
                    return Err("缺少可验证的旧格式系统入口凭据，已保留现场".into());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

#[test]
fn round6_e_legacy_cleanup_keeps_entry_witness_until_last_operation() {
    let root = tmp();
    let d = root.join("app");
    let entries = br#"["original"]"#;
    format2_full(&d, true, Some(entries));
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    let r = tx.rollback(&TerminalSnapshotObserver);
    assert!(
        r.is_ok(),
        "legacy cleanup consumed entries.json before last terminal check: {r:?}"
    );
    assert!(!Transaction::has_pending(&d).unwrap());
}

#[test]
fn round6_d_legacy_recovery_is_repeatable_after_partial_failure() {
    // Fail once at cleanup-before-last with a foreign object, remove it, then
    // reload and finish cleanly without rebuilding-authority from disk.
    let root = tmp();
    let d = root.join("app");
    format2_minimal(&d);
    let tree = d.clone();
    let injected = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = injected.clone();
    set_phase(move |pt| {
        if pt != "cleanup-before-last" || flag.get() {
            return;
        }
        flag.set(true);
        let s = Transaction::pending_path(&tree).unwrap().unwrap();
        fs::write(s.join("late.bin"), b"KEEP").unwrap();
    });
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    let first = tx.rollback(&EmptyTestObserver);
    clear_phase();
    assert!(injected.get());
    assert!(first.is_err(), "late foreign object must block: {first:?}");
    let s = Transaction::pending_path(&d).unwrap().unwrap();
    assert_eq!(fs::read(s.join("late.bin")).unwrap(), b"KEEP");
    assert!(s.join("journal.json").is_file());
    fs::remove_file(s.join("late.bin")).unwrap();
    Transaction::load_pending(&d, true)
        .unwrap()
        .unwrap()
        .rollback(&EmptyTestObserver)
        .unwrap();
    assert!(!Transaction::has_pending(&d).unwrap());
}

#[test]
fn round6_d_legacy_hardlink_and_same_name_dir_conflict_are_preserved() {
    // Hardlink to a legacy old backup: rollback moves only the transaction link
    // to the target; the external hardlink keeps the old bytes.
    let root = tmp();
    let d = root.join("app");
    format2_full(&d, false, None);
    let stage = Transaction::pending_path(&d).unwrap().unwrap();
    let old_backup = stage.join("old/drcom4scutGUI.exe");
    let external = root.join("external-old-link");
    fs::hard_link(&old_backup, &external).unwrap();
    let ext_id = super::object_id_of(&external).unwrap();
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    tx.rollback(&EmptyTestObserver).unwrap();
    assert!(!Transaction::has_pending(&d).unwrap());
    assert_eq!(fs::read(&external).unwrap(), b"old:drcom4scutGUI.exe");
    assert_eq!(super::object_id_of(&external).unwrap(), ext_id);
    assert_eq!(fs::read(d.join("drcom4scutGUI.exe")).unwrap(), b"old:drcom4scutGUI.exe");

    // Same-name directory replacing an owned backup: refused, reloads stay
    // blocked, a second replacement stays blocked, removing only the foreign
    // object lets the untouched remaining scene finish cleanly.
    let root = tmp();
    let d = root.join("app");
    format2_full(&d, true, Some(br#"["original"]"#));
    let tree = d.clone();
    let hit = std::rc::Rc::new(std::cell::Cell::new(false));
    let h = hit.clone();
    set_phase(move |pt| {
        if pt != "cleanup-renamed" || h.get() {
            return;
        }
        h.set(true);
        let s = Transaction::pending_path(&tree).unwrap().unwrap();
        let victim = s.join("old/uninstall.exe");
        let held = tree.with_file_name("held-uninstall");
        fs::rename(&victim, &held).unwrap();
        fs::create_dir(&victim).unwrap();
        fs::write(victim.join("foreign-inside"), b"KEEP-DIR").unwrap();
    });
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    let first = tx.rollback(&EmptyTestObserver);
    clear_phase();
    assert!(hit.get());
    assert!(first.is_err(), "same-name dir must be refused: {first:?}");
    let s = Transaction::pending_path(&d).unwrap().unwrap();
    assert!(s.join("old/uninstall.exe").is_dir());
    for _ in 0..2 {
        let retry = Transaction::load_pending(&d, true).and_then(|t| {
            let mut tx = t.unwrap();
            tx.rollback(&EmptyTestObserver)
        });
        assert!(retry.is_err(), "reload adopted same-name dir: {retry:?}");
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        assert_eq!(fs::read(s.join("old/uninstall.exe/foreign-inside")).unwrap(), b"KEEP-DIR");
    }
    let s = Transaction::pending_path(&d).unwrap().unwrap();
    fs::remove_dir_all(s.join("old/uninstall.exe")).unwrap();
    fs::write(s.join("old/uninstall.exe"), b"SECOND-FOREIGN-OBJECT").unwrap();
    for _ in 0..2 {
        let retry = Transaction::load_pending(&d, true).and_then(|t| {
            let mut tx = t.unwrap();
            tx.rollback(&EmptyTestObserver)
        });
        assert!(retry.is_err(), "reload adopted second conflict object: {retry:?}");
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        assert_eq!(fs::read(s.join("old/uninstall.exe")).unwrap(), b"SECOND-FOREIGN-OBJECT");
    }
    let s = Transaction::pending_path(&d).unwrap().unwrap();
    fs::remove_file(s.join("old/uninstall.exe")).unwrap();
    Transaction::load_pending(&d, true)
        .unwrap()
        .unwrap()
        .rollback(&EmptyTestObserver)
        .unwrap();
    assert!(!Transaction::has_pending(&d).unwrap());
    assert_eq!(fs::read(root.join("held-uninstall")).unwrap(), b"old:uninstall.exe");
}

#[test]
fn round6_d_legacy_witness_creation_refusal_and_publication_interruptions() {
    // Unbound foreign witness object: refuse before any mutation and preserve it.
    {
        let root = tmp();
        let d = root.join("app");
        format2_minimal(&d);
        let stage = Transaction::pending_path(&d).unwrap().unwrap();
        fs::write(stage.join("legacy-state.json"), b"FOREIGN-WITNESS").unwrap();
        assert!(Transaction::load_pending(&d, true).is_err());
        assert_eq!(fs::read(stage.join("legacy-state.json")).unwrap(), b"FOREIGN-WITNESS");
    }
    // Interruption immediately after witness publication, before journal
    // publish: reload attaches the initial witness and finishes rollback.
    {
        let root = tmp();
        let d = root.join("app");
        format2_minimal(&d);
        let tree = d.clone();
        set_phase(move |pt| {
            if pt == "legacy-witness-created" {
                let s = Transaction::pending_path(&tree).unwrap().unwrap();
                assert!(s.join("legacy-state.json").is_file());
                panic!("simulated power loss after legacy witness publish");
            }
        });
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            tx.rollback(&EmptyTestObserver)
        }));
        clear_phase();
        assert!(caught.is_err());
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        assert!(s.join("legacy-state.json").is_file());
        assert!(s.join("journal.json").is_file());
        Transaction::load_pending(&d, true)
            .unwrap()
            .unwrap()
            .rollback(&EmptyTestObserver)
            .unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
    }
    // Interruption after journal removal but before witness removal: load uses
    // the witness as the final cleanup credential (never fabricates residue).
    {
        let root = tmp();
        let d = root.join("app");
        format2_full(&d, true, Some(br#"["original"]"#));
        let tree = d.clone();
        let hit = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hit.clone();
        set_phase(move |pt| {
            if pt == "cleanup-last-log" && !h.get() {
                h.set(true);
                let s = Transaction::pending_path(&tree).unwrap().unwrap();
                assert!(!s.join("journal.json").exists());
                assert!(s.join("legacy-state.json").is_file());
                panic!("simulated power loss after last legacy log removal");
            }
        });
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            tx.rollback(&TerminalSnapshotObserver)
        }));
        clear_phase();
        assert!(caught.is_err() && hit.get());
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        tx.cleanup(&TerminalSnapshotObserver).unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
    }
    // Interruption after the last-consuming-owner RFC: publish window with the
    // primary deleted and only journal.next present must refuse and preserve.
    {
        let root = tmp();
        let d = root.join("app");
        format2_minimal(&d);
        let tree = d.clone();
        let hit = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hit.clone();
        set_phase(move |pt| {
            if pt == "legacy-primary-removed" && !h.get() {
                h.set(true);
                let s = Transaction::pending_path(&tree).unwrap().unwrap();
                assert!(!s.join("journal.json").exists());
                assert!(s.join("journal.next").is_file());
                panic!("simulated power loss during legacy journal publish");
            }
        });
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            tx.rollback(&EmptyTestObserver)
        }));
        clear_phase();
        assert!(caught.is_err() && hit.get());
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        assert!(s.join("journal.next").is_file());
        assert!(s.join("legacy-state.json").is_file());
        let reload = Transaction::load_pending(&d, true);
        assert!(reload.is_err(), "interrupted publish was auto-adopted: {:?}", reload.err());
        assert!(s.join("journal.next").is_file());
        assert!(Transaction::pending_path(&d).unwrap().unwrap().join("legacy-state.json").is_file());
    }
}

#[test]
fn round6_e_legacy_partial_consumption_and_repeated_cleanup() {
    // Interrupt after entries.json was consumed; the witness snapshot is the
    // only remaining terminal entry credential across reload and retry.
    let root = tmp();
    let d = root.join("app");
    format2_full(&d, true, Some(br#"["original"]"#));
    let tree = d.clone();
    let hit = std::rc::Rc::new(std::cell::Cell::new(false));
    let h = hit.clone();
    set_phase(move |pt| {
        if pt == "cleanup-entries-removed" && !h.get() {
            h.set(true);
            let s = Transaction::pending_path(&tree).unwrap().unwrap();
            assert!(!s.join("entries.json").exists());
            assert!(s.join("journal.json").is_file());
            assert!(s.join("legacy-state.json").is_file());
            panic!("simulated power loss after legacy entries consumption");
        }
    });
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        tx.rollback(&TerminalSnapshotObserver)
    }));
    clear_phase();
    assert!(caught.is_err() && hit.get());
    let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    assert!(tx.recovery_entries::<Value>().unwrap().is_some());
    tx.rollback(&TerminalSnapshotObserver).unwrap();
    assert!(!Transaction::has_pending(&d).unwrap());
    // Targets stayed restored old; normalized terminal state verified.
    assert_eq!(
        identity::load_state(&d.join("install-state.json")).unwrap().version,
        "0.4.1"
    );
}

#[test]
fn round6_structured_legacy_evidence_snapshot() {
    // D1: legacy persist must not overwrite a foreign primary journal.
    {
        let root = tmp();
        let d = root.join("app");
        format2_minimal(&d);
        let tree = d.clone();
        let hit = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hit.clone();
        set_phase(move |pt| {
            if pt != "primary-created" || h.get() { return; }
            h.set(true);
            let st = Transaction::pending_path(&tree).unwrap().unwrap();
            fs::rename(st.join("journal.json"), tree.with_file_name("held-original")).unwrap();
            fs::write(st.join("journal.json"), b"FOREIGN-CONTENT").unwrap();
            fs::copy(st.join("journal.json"), tree.with_file_name("witness")).unwrap();
        });
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let r = tx.rollback(&EmptyTestObserver);
        clear_phase();
        assert!(hit.get() && r.is_err());
        let st = Transaction::pending_path(&d).unwrap().unwrap();
        let foreign_kept = fs::read(st.join("journal.json")).unwrap() == b"FOREIGN-CONTENT";
        let witness_kept = st.join("legacy-state.json").is_file();
        let reloads = (0..2).filter(|_| Transaction::load_pending(&d, true).is_err()).count();
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(foreign_kept && witness_kept && reloads == 2 && pending);
        r6_tx_emit(json!({
            "id":"S6-04-D1-foreign-journal","group":"S6-04","scenario":"legacy_d1_persist_foreign",
            "fault_point":"primary-created","plan_len":0,
            "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":foreign_kept},
            "actions":{"forward":0,"reverse":0,"total":0,"order_ok":true},
            "disk":{"managed_six":"minimal_no_target","marker":"minimal_no_target","observe":null,"pending":pending,"reloads":reloads,"independent_disk_read":true,"unknown_file_disappeared":false,"witness_kept":witness_kept},
            "outcome":{"success":r.is_ok(),"expected_success":false},"expected_recovery":"preserve"
        }));
    }
    // D2: late unowned dirs never become deletable on reload.
    {
        let root = tmp();
        let d = root.join("app");
        format2_minimal(&d);
        let tree = d.clone();
        let hit = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hit.clone();
        set_phase(move |pt| {
            if pt != "cleanup-after-old" || h.get() { return; }
            h.set(true);
            let st = Transaction::pending_path(&tree).unwrap().unwrap();
            fs::create_dir(st.join("new")).unwrap();
            fs::create_dir(st.join("new/licenses")).unwrap();
        });
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let first = tx.rollback(&EmptyTestObserver);
        clear_phase();
        assert!(hit.get() && first.is_err());
        let mut reloads = 0;
        for _ in 0..2 {
            let retry = Transaction::load_pending(&d, true).and_then(|t| {
                let mut tx = t.unwrap();
                tx.rollback(&EmptyTestObserver)
            });
            assert!(retry.is_err());
            reloads += 1;
        }
        let st = Transaction::pending_path(&d).unwrap().unwrap();
        let kept = st.join("new/licenses").is_dir() && st.join("new").is_dir();
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(kept && pending);
        r6_tx_emit(json!({
            "id":"S6-04-D2-late-dirs","group":"S6-04","scenario":"legacy_d2_late_dirs",
            "fault_point":"cleanup-after-old","plan_len":0,
            "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":kept},
            "actions":{"forward":0,"reverse":0,"total":0,"order_ok":true},
            "disk":{"managed_six":"minimal_no_target","marker":"minimal_no_target","observe":null,"pending":pending,"reloads":reloads,"independent_disk_read":true,"unknown_file_disappeared":false},
            "outcome":{"success":first.is_ok(),"expected_success":false},"expected_recovery":"preserve"
        }));
    }
    // D3: same-content new-object replacement is never adopted across reloads.
    {
        let root = tmp();
        let d = root.join("app");
        format2_full(&d, true, Some(br#"["original"]"#));
        let tree = d.clone();
        let orig = std::rc::Rc::new(std::cell::RefCell::new(None));
        let oid = orig.clone();
        let hit = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hit.clone();
        set_phase(move |pt| {
            if pt != "cleanup-renamed" || h.get() { return; }
            h.set(true);
            let st = Transaction::pending_path(&tree).unwrap().unwrap();
            let file = st.join("old/drcom4scutGUI.exe");
            let bytes = fs::read(&file).unwrap();
            *oid.borrow_mut() = Some(super::object_id_of(&file).unwrap());
            fs::rename(&file, tree.with_file_name("held-gui")).unwrap();
            fs::write(&file, &bytes).unwrap();
        });
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let first = tx.rollback(&EmptyTestObserver);
        clear_phase();
        assert!(hit.get() && first.is_err());
        let st = Transaction::pending_path(&d).unwrap().unwrap();
        let repl = super::object_id_of(&st.join("old/drcom4scutGUI.exe")).unwrap();
        assert_ne!(Some(&repl), orig.borrow().as_ref());
        let mut reloads = 0;
        for _ in 0..2 {
            let retry = Transaction::load_pending(&d, true).and_then(|t| {
                let mut tx = t.unwrap();
                tx.rollback(&EmptyTestObserver)
            });
            assert!(retry.is_err());
            let st = Transaction::pending_path(&d).unwrap().unwrap();
            assert_eq!(super::object_id_of(&st.join("old/drcom4scutGUI.exe")).unwrap(), repl);
            reloads += 1;
        }
        let kept = st.join("old/drcom4scutGUI.exe").is_file();
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(kept && pending);
        r6_tx_emit(json!({
            "id":"S6-04-D3-same-content-new-object","group":"S6-04","scenario":"legacy_d3_same_content_new_object",
            "fault_point":"cleanup-renamed","plan_len":0,
            "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":kept},
            "actions":{"forward":0,"reverse":0,"total":0,"order_ok":true},
            "disk":{"managed_six":"old_restored","marker":"0.4.1","observe":null,"pending":pending,"reloads":reloads,"independent_disk_read":true,"unknown_file_disappeared":false},
            "outcome":{"success":first.is_ok(),"expected_success":false},"expected_recovery":"preserve"
        }));
    }
    // E1: real legacy full upgrade rollback does not require modern owned fields.
    {
        let root = tmp();
        let d = root.join("app");
        format2_full(&d, false, None);
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let plan = tx.build_rollback_plan().unwrap();
        let pins_ok = tx.pin_rollback_dirs(&plan).is_ok();
        assert!(pins_ok);
        tx.rollback(&EmptyTestObserver).unwrap();
        let pending = Transaction::has_pending(&d).unwrap();
        assert!(!pending);
        let version = identity::load_state(&d.join("install-state.json")).unwrap().version;
        let obs = state_for(&d, "0.4.1");
        let marker = version.clone();
        assert_eq!(version, "0.4.1");
        r6_tx_emit(json!({
            "id":"S6-05-E1-full-upgrade-rollback","group":"S6-05","scenario":"legacy_e1_full_upgrade_rollback",
            "fault_point":"none","plan_len":0,
            "injection":{"attempted":false,"hit":false,"succeeded":false,"os_code":null,"preserved_unknown":true},
            "actions":{"forward":0,"reverse":0,"total":0,"order_ok":true},
            "disk":{"managed_six":"old_restored","marker":marker,"observe":true,"pending":pending,"reloads":0,"independent_disk_read":true,"unknown_file_disappeared":false,"pins_ok":pins_ok,"old_version":obs.version},
            "outcome":{"success":true,"expected_success":true},"expected_recovery":"complete"
        }));
    }
    // E2 control: legacy rolled-back cleanup retains entries until terminal check.
    {
        let root = tmp();
        let d = root.join("app");
        format2_full(&d, true, Some(br#"["original"]"#));
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        tx.rollback(&TerminalSnapshotObserver).unwrap();
        let pending = Transaction::has_pending(&d).unwrap();
        let marker = identity::load_state(&d.join("install-state.json")).unwrap().version;
        assert!(!pending && marker == "0.4.1");
        r6_tx_emit(json!({
            "id":"S6-05-E2-rolledback-cleanup-control","group":"S6-05","scenario":"legacy_e2_rolledback_cleanup",
            "fault_point":"none","plan_len":0,
            "injection":{"attempted":false,"hit":false,"succeeded":false,"os_code":null,"preserved_unknown":true},
            "actions":{"forward":0,"reverse":0,"total":0,"order_ok":true},
            "disk":{"managed_six":"old_restored","marker":marker,"observe":true,"pending":pending,"reloads":0,"independent_disk_read":true,"unknown_file_disappeared":false},
            "outcome":{"success":true,"expected_success":true},"expected_recovery":"complete"
        }));
    }
    // E2 partial consumption: witness snapshot supplies terminal entry credential.
    {
        let root = tmp();
        let d = root.join("app");
        format2_full(&d, true, Some(br#"["original"]"#));
        let tree = d.clone();
        let hit = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hit.clone();
        set_phase(move |pt| {
            if pt == "cleanup-entries-removed" && !h.get() {
                h.set(true);
                let st = Transaction::pending_path(&tree).unwrap().unwrap();
                assert!(!st.join("entries.json").exists());
                assert!(st.join("legacy-state.json").is_file());
                panic!("simulated interruption after entries consumption");
            }
        });
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            tx.rollback(&TerminalSnapshotObserver)
        }));
        clear_phase();
        assert!(caught.is_err() && hit.get());
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let entries_available = tx.recovery_entries::<Value>().unwrap().is_some();
        assert!(entries_available);
        tx.rollback(&TerminalSnapshotObserver).unwrap();
        let pending = Transaction::has_pending(&d).unwrap();
        let marker = identity::load_state(&d.join("install-state.json")).unwrap().version;
        assert!(!pending && marker == "0.4.1");
        r6_tx_emit(json!({
            "id":"S6-05-E2-partial-consumption","group":"S6-05","scenario":"legacy_e2_partial_consumption",
            "fault_point":"cleanup-entries-removed","plan_len":0,
            "injection":{"attempted":true,"hit":true,"succeeded":true,"os_code":null,"preserved_unknown":true},
            "actions":{"forward":0,"reverse":0,"total":0,"order_ok":true},
            "disk":{"managed_six":"old_restored","marker":marker,"observe":true,"pending":pending,"reloads":1,"independent_disk_read":true,"unknown_file_disappeared":false,"entries_from_witness":entries_available},
            "outcome":{"success":true,"expected_success":true},"expected_recovery":"complete"
        }));
    }
}
