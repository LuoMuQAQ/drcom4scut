//! Seventh-round transaction-layer regression tests (format 0/2/3/4/unknown & LegacyWitness).

use super::*;
use crate::install::{driver, identity::InstallState, APP_VERSION};
use serde_json::json;
use std::fs;
use std::path::Path;

const SID7: &str = "S-1-5-21-1-2-3-1001";

fn state_for(dest: &Path, version: &str) -> InstallState {
    let mut s = InstallState::new_for_test(dest, SID7);
    s.version = version.into();
    s
}

#[test]
fn round7_unknown_format_and_empty_residue_strictness() {
    // Unknown format 5 and 99 must always be rejected and preserved.
    for fmt in [5u32, 99] {
        let d = tmp();
        let id = identity::new_install_id();
        let stage = d.join(format!("{PREFIX}{id}"));
        fs::create_dir(&stage).unwrap();
        let j = json!({
            "format": fmt,
            "transactionId": id,
            "installDir": d,
            "version": APP_VERSION,
            "previous": null,
            "next": null,
            "dataSid": null,
            "entriesStarted": false,
            "rootCreated": false,
            "rootBeforeDacl": null,
            "changes": [],
            "createdDirs": [],
            "committed": false
        });
        fs::write(stage.join("journal.json"), serde_json::to_vec(&j).unwrap()).unwrap();
        assert!(Transaction::load_pending(&d, true).is_err(), "format={fmt} accepted");
        assert!(Transaction::has_pending(&d).unwrap());
    }

    // Strict empty cleaning residue: truly empty directory IS empty residue;
    // directory containing legacy-state.json or any stray file is NOT.
    let d = tmp();
    let id = identity::new_install_id();
    let stage = d.join(format!("{CLEANING_ROLLED_BACK}{id}"));
    fs::create_dir(&stage).unwrap();
    let tx = Transaction::load_pending(&d, true).unwrap().unwrap();
    assert!(tx.is_empty_residue());
    assert!(!tx.committed_record_consumed());
    drop(tx);

    // Format-0 minimal record is never empty residue.
    let d0 = tmp();
    let id0 = identity::new_install_id();
    let s0 = d0.join(format!("{PREFIX}{id0}"));
    fs::create_dir(&s0).unwrap();
    let j0 = json!({
        "format": 0,
        "transactionId": id0,
        "installDir": d0,
        "version": APP_VERSION,
        "previous": null,
        "next": null,
        "dataSid": null,
        "entriesStarted": false,
        "rootCreated": false,
        "rootBeforeDacl": null,
        "changes": [],
        "createdDirs": [],
        "committed": false
    });
    fs::write(s0.join("journal.json"), serde_json::to_vec(&j0).unwrap()).unwrap();
    let tx0 = Transaction::load_pending(&d0, true).unwrap().unwrap();
    assert!(!tx0.is_empty_residue());
    assert!(tx0.cleanup_only());

    // Format-2 full rolled-back -> interrupt at cleanup-last-log -> sole
    // legacy-state.json carries data_sid/manifest/outcome and is NOT empty residue.
    let root = tmp();
    let d2 = root.join("app");
    fs::create_dir_all(&d2).unwrap();
    let id2 = identity::new_install_id();
    let s2 = d2.join(format!("{PREFIX}{id2}"));
    fs::create_dir(&s2).unwrap();
    let prev = state_for(&d2, "0.4.1");
    let next = state_for(&d2, APP_VERSION);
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
        let target = d2.join(rel);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, &old_bytes).unwrap();
        let bak = s2.join("old").join(rel);
        fs::create_dir_all(bak.parent().unwrap()).unwrap();
        fs::write(&bak, &old_bytes).unwrap();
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
    fs::write(s2.join("entries.json"), br#"["original"]"#).unwrap();
    let j2 = json!({
        "format": 2,
        "transactionId": id2,
        "installDir": d2,
        "version": APP_VERSION,
        "previous": prev,
        "next": next,
        "dataSid": SID7,
        "entriesStarted": true,
        "rootCreated": false,
        "rootBeforeDacl": null,
        "changes": changes,
        "createdDirs": [],
        "committed": false,
        "rolledBack": true,
        "entriesCompleted": false,
        "filesStarted": true,
        "manifest": manifest
    });
    fs::write(s2.join("journal.json"), serde_json::to_vec_pretty(&j2).unwrap()).unwrap();
    PHASE.with(|p| {
        *p.borrow_mut() = Some(Box::new(|pt| {
            if pt == "cleanup-last-log" {
                panic!("stop at last log");
            }
        }));
    });
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut tx = Transaction::load_pending(&d2, true).unwrap().unwrap();
        tx.rollback(&EmptyTestObserver)
    }));
    PHASE.with(|p| p.borrow_mut().take());
    let loaded = Transaction::load_pending(&d2, true).unwrap().unwrap();
    assert!(!loaded.is_empty_residue(), "sole legacy-state.json must not be empty residue");
    assert_eq!(loaded.journal.data_sid.as_deref(), Some(SID7), "sole witness lost data_sid");
    assert_eq!(loaded.journal.manifest.len(), MANAGED_FILES.len(), "sole witness lost manifest");
}
