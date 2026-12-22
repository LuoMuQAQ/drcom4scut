//! Fifth-round transaction-layer regression tests (B5-02..07, D5-02..07, X5-04..05).
//! Pure local filesystem fixtures; zero real registry/shortcut/driver/GUI side effects.

use super::*;
use crate::install::{driver, identity::InstallState, APP_VERSION, GUI_EXE_NAME};
use std::fs;
use std::os::windows::fs::OpenOptionsExt;

const SID: &str = "S-1-5-21-1-2-3-1001";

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
            &format!("install::transaction::tests::round5::{test}"),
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

fn r5_phase(hook: impl Fn(&str) + 'static) {
    PHASE.with(|p| *p.borrow_mut() = Some(Box::new(hook)));
}

fn r5_reset() {
    PHASE.with(|p| p.borrow_mut().take());
}

fn r5_applied(dest: &Path) -> Transaction {
    let mut tx = round3_old_tree(dest);
    tx.save_entries(&["original"]).unwrap();
    tx.commit().unwrap();
    tx
}

fn r5_finish(tx: &mut Transaction) {
    tx.start_entries(0).unwrap();
    tx.mark_entry_written(0).unwrap();
    tx.complete_entries(&EmptyTestObserver).unwrap();
    tx.finish(&EmptyTestObserver).unwrap();
}

fn r5_reupgrade(dest: &Path) -> Transaction {
    let mut old = identity::load_state(&dest.join("install-state.json")).unwrap();
    old.version = "0.4.1".into();
    identity::save_state(&dest.join("install-state.json"), &old).unwrap();
    let mut next = old.clone();
    next.version = APP_VERSION.into();
    let mut tx = Transaction::begin(dest, true, Some(old), next, SID, true).unwrap();
    stage_all(&mut tx);
    tx.save_entries(&["original"]).unwrap();
    tx.commit().unwrap();
    tx
}

fn r5_write_format2(dest: &Path, files_started: bool, entries_started: bool, rolled_back: bool) -> (PathBuf, String) {
    let tx_id = identity::new_install_id();
    let next = InstallState::new_for_test(dest, SID);
    let stage = dest.join(format!("{PREFIX}{tx_id}"));
    fs::create_dir(&stage).unwrap();
    let j = serde_json::json!({
        "format": 2,
        "transactionId": tx_id,
        "installDir": dest,
        "version": APP_VERSION,
        "previous": null,
        "next": next,
        "dataSid": SID,
        "entriesStarted": entries_started,
        "rootCreated": false,
        "rootBeforeDacl": null,
        "changes": [],
        "createdDirs": [],
        "committed": false,
        "rolledBack": rolled_back,
        "entriesCompleted": false,
        "filesStarted": files_started,
        "manifest": if files_started {
            serde_json::json!(MANAGED_FILES.iter().map(|r| {
                let bytes = if *r == "install-state.json" {
                    serde_json::to_vec(&next).unwrap()
                } else {
                    b"new".to_vec()
                };
                serde_json::json!({
                    "relative": r,
                    "len": bytes.len(),
                    "hash": driver::sha256_hex(&bytes),
                })
            }).collect::<Vec<_>>())
        } else {
            serde_json::json!([])
        }
    });
    fs::write(stage.join("journal.json"), serde_json::to_vec_pretty(&j).unwrap()).unwrap();
    if files_started {
        for rel in MANAGED_FILES {
            let p = stage.join("new").join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            let bytes = if *rel == "install-state.json" {
                serde_json::to_vec(&next).unwrap()
            } else {
                b"new".to_vec()
            };
            fs::write(p, bytes).unwrap();
        }
    }
    if entries_started {
        fs::write(stage.join("entries.json"), br#"["original"]"#).unwrap();
    }
    (stage, tx_id)
}

/// B5-02: undo and undo/licenses missing, wrong ID, file, junction, locked.
#[test]
fn round5_b_undo_directory_anomalies() {
    for target in ["undo", "undo/licenses"] {
        for fault in ["missing", "wrong-id", "file", "junction", "locked"] {
            let root = tmp();
            let d = root.join("app");
            fs::create_dir(&d).unwrap();
            let external = root.join("external");
            fs::create_dir(&external).unwrap();
            fs::write(external.join("sentinel"), b"keep").unwrap();
            let mut tx = r5_applied(&d);
            let victim = tx.staging.join(target);
            let saved = root.join("saved-undo");
            fs::rename(&victim, &saved).unwrap();
            let lock = match fault {
                "missing" => None,
                "wrong-id" => {
                    fs::create_dir(&victim).unwrap();
                    None
                }
                "file" => {
                    fs::write(&victim, b"not-a-dir").unwrap();
                    None
                }
                "junction" => {
                    use std::os::windows::process::CommandExt;
                    // Create junction at a short name if needed (cmd mklink /J doesn't accept very long paths),
                    // or use a short path inside root and rename it into place!
                    let short_j = root.join("j");
                    let out = std::process::Command::new("cmd.exe")
                        .args(["/d", "/c", "mklink", "/J"])
                        .arg(&short_j)
                        .arg(&external)
                        .creation_flags(0x08000000)
                        .output()
                        .unwrap();
                    assert!(
                        out.status.success(),
                        "mklink failed: {}",
                        String::from_utf8_lossy(&out.stderr)
                    );
                    fs::rename(&short_j, &victim).unwrap();
                    None
                }
                "locked" => {
                    fs::rename(&saved, &victim).unwrap();
                    let target_file = d.join(MANAGED_FILES[5]);
                    Some(
                        fs::OpenOptions::new()
                            .read(true)
                            .share_mode(1) // blocks delete/rename of target file!
                            .open(&target_file)
                            .unwrap(),
                    )
                }
                _ => unreachable!(),
            };
            // Before start_entries: must refuse!
            assert!(
                tx.start_entries(0).is_err(),
                "B5-02 start_entries allowed {target}/{fault}"
            );
            assert!(!tx.entries_started());
            // Before rollback: must refuse BEFORE flipping install-state.json!
            assert!(
                tx.rollback(&EmptyTestObserver).is_err(),
                "B5-02 rollback allowed {target}/{fault}"
            );
            assert_eq!(
                identity::load_state(&d.join("install-state.json"))
                    .unwrap()
                    .version,
                APP_VERSION,
                "B5-02 flipped identity on {target}/{fault}"
            );
            assert_eq!(fs::read(external.join("sentinel")).unwrap(), b"keep");
            drop(lock);
            // Restore original object and verify recovery succeeds cleanly.
            match fault {
                "wrong-id" => {
                    fs::remove_dir(&victim).unwrap();
                    fs::rename(&saved, &victim).unwrap();
                }
                "file" => {
                    fs::remove_file(&victim).unwrap();
                    fs::rename(&saved, &victim).unwrap();
                }
                "junction" => {
                    fs::remove_dir(&victim).unwrap();
                    fs::rename(&saved, &victim).unwrap();
                }
                "missing" => {
                    fs::rename(&saved, &victim).unwrap();
                }
                "locked" => {}
                _ => unreachable!(),
            }
            Transaction::load_pending(&d, true)
                .unwrap()
                .unwrap()
                .rollback(&EmptyTestObserver)
                .unwrap();
            assert_eq!(
                identity::load_state(&d.join("install-state.json"))
                    .unwrap()
                    .version,
                "0.4.1"
            );
            assert!(!Transaction::has_pending(&d).unwrap());
            println!("B5-02 {target}/{fault} blocked pre-flip and recovered");
        }
    }
}

/// B5-03: All 6 undo slots occupied by foreign file, same-bytes wrong ID, directory, and race.
#[test]
fn round5_b_undo_slot_collisions_and_race() {
    for rel in MANAGED_FILES {
        for fault in ["foreign", "same-bytes-id", "directory", "race"] {
            let root = tmp();
            let d = root.join("app");
            fs::create_dir(&d).unwrap();
            let mut tx = r5_applied(&d);
            let slot = tx.staging.join("undo").join(rel);
            let expected_new = fs::read(d.join(rel)).unwrap();
            if fault != "race" {
                match fault {
                    "foreign" => fs::write(&slot, b"foreign-undo").unwrap(),
                    "same-bytes-id" => fs::write(&slot, &expected_new).unwrap(),
                    "directory" => fs::create_dir(&slot).unwrap(),
                    _ => unreachable!(),
                }
                assert!(tx.start_entries(0).is_err(), "B5-03 start_entries {rel}/{fault}");
                assert!(tx.rollback(&EmptyTestObserver).is_err(), "B5-03 rollback {rel}/{fault}");
                // Identity must remain current version when any slot fails preflight.
                assert_eq!(
                    identity::load_state(&d.join("install-state.json"))
                        .unwrap()
                        .version,
                    APP_VERSION
                );
                if fault == "directory" {
                    assert!(slot.is_dir());
                    fs::remove_dir(&slot).unwrap();
                } else {
                    let expect = if fault == "foreign" { b"foreign-undo".as_slice() } else { expected_new.as_slice() };
                    assert_eq!(fs::read(&slot).unwrap(), expect);
                    fs::remove_file(&slot).unwrap();
                }
            } else {
                let s = slot.clone();
                let hook_rel = *rel;
                r5_phase(move |p| {
                    if p == format!("rollback-before-move-{hook_rel}") {
                        fs::write(&s, b"race-foreign").unwrap();
                    }
                });
                let err = tx.rollback(&EmptyTestObserver).unwrap_err();
                r5_reset();
                assert!(Transaction::has_pending(&d).unwrap(), "B5-03 race {rel}: {err}");
                assert_eq!(fs::read(&slot).unwrap(), b"race-foreign");
                assert_eq!(fs::read(d.join(rel)).unwrap(), expected_new);
                fs::remove_file(&slot).unwrap();
            }
            // Retry completes cleanly and handles already-staged UndoStaged/Restored items.
            Transaction::load_pending(&d, true)
                .unwrap()
                .unwrap()
                .rollback(&EmptyTestObserver)
                .unwrap();
            assert_eq!(
                identity::load_state(&d.join("install-state.json"))
                    .unwrap()
                    .version,
                "0.4.1"
            );
            assert!(!Transaction::has_pending(&d).unwrap());
            println!("B5-03 {rel}/{fault} safe");
        }
    }
}

/// B5-05: Mid-rollback crashes across all 6 items (upgrade + fresh install) resume idempotently.
#[test]
fn round5_b_reverse_interruption_matrix() {
    if let Some((root, mode)) = round4::child_input() {
        let d = root.join("app");
        let (kind, point) = mode.split_once('|').unwrap();
        let point = point.to_owned();
        let mut tx = if kind == "fresh" {
            fs::create_dir(&d).unwrap();
            let mut t = begin(&d);
            stage_all(&mut t);
            t.save_entries(&["original"]).unwrap();
            t.commit().unwrap();
            t
        } else {
            fs::create_dir(&d).unwrap();
            r5_applied(&d)
        };
        r5_phase(move |p| {
            if p == point {
                std::process::exit(91);
            }
        });
        tx.rollback(&EmptyTestObserver).unwrap();
        panic!("missed {mode}");
    }
    for kind in ["upgrade", "fresh"] {
        for rel in MANAGED_FILES {
            for prefix in ["rollback-before-move-", "rollback-after-"] {
                let root = tmp();
                let mode = format!("{kind}|{prefix}{rel}");
                r5_child(&root, "round5_b_reverse_interruption_matrix", &mode, 91);
                let d = root.join("app");
                let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
                tx.rollback(&EmptyTestObserver).unwrap();
                assert!(!Transaction::has_pending(&d).unwrap());
                if kind == "upgrade" {
                    assert_eq!(
                        identity::load_state(&d.join("install-state.json"))
                            .unwrap()
                            .version,
                        "0.4.1"
                    );
                    assert_eq!(fs::read_to_string(d.join(GUI_EXE_NAME)).unwrap(), format!("old:{GUI_EXE_NAME}"));
                } else {
                    for f in MANAGED_FILES {
                        assert!(!d.join(f).exists(), "B5-05 fresh leftover {f}");
                    }
                }
            }
        }
    }
    println!("B5-05 24 upgrade/fresh mid-rollback crash recoveries passed");
}

/// B5-06: Historical half-rollback (0.4.1 identity, new GUI, missing undo/licenses).
#[test]
fn round5_b_historical_half_rollback_recovery() {
    let root = tmp();
    let d = root.join("app");
    fs::create_dir(&d).unwrap();
    fs::write(d.join("personal.txt"), b"user-data").unwrap();
    let mut tx = r5_applied(&d);
    let saved_undo_lic = root.join("orig-undo-licenses");
    let id_rel = MANAGED_FILES[5];
    fs::rename(d.join(id_rel), tx.staging.join("undo").join(id_rel)).unwrap();
    fs::rename(tx.staging.join("swap").join(id_rel), d.join(id_rel)).unwrap();
    fs::rename(tx.staging.join("undo/licenses"), &saved_undo_lic).unwrap();
    assert_eq!(identity::load_state(&d.join(id_rel)).unwrap().version, "0.4.1");
    assert_eq!(fs::read(d.join(GUI_EXE_NAME)).unwrap(), b"new");
    drop(tx);

    // (a) Still missing -> blocked
    assert!(Transaction::load_pending(&d, true)
        .and_then(|t| t.unwrap().rollback(&EmptyTestObserver))
        .is_err());
    assert!(Transaction::has_pending(&d).unwrap());
    assert_eq!(fs::read(d.join(GUI_EXE_NAME)).unwrap(), b"new");

    // (b) Newly created same-name undo/licenses -> blocked (different ObjectId)
    let fake = Transaction::pending_path(&d).unwrap().unwrap().join("undo/licenses");
    fs::create_dir(&fake).unwrap();
    assert!(Transaction::load_pending(&d, true)
        .and_then(|t| t.unwrap().rollback(&EmptyTestObserver))
        .is_err());
    assert!(Transaction::has_pending(&d).unwrap());
    fs::remove_dir(&fake).unwrap();

    // (c) Original undo/licenses object restored -> completes cleanly!
    fs::rename(&saved_undo_lic, &fake).unwrap();
    Transaction::load_pending(&d, true)
        .unwrap()
        .unwrap()
        .rollback(&EmptyTestObserver)
        .unwrap();
    assert!(!Transaction::has_pending(&d).unwrap());
    assert_eq!(identity::load_state(&d.join(id_rel)).unwrap().version, "0.4.1");
    assert_eq!(fs::read_to_string(d.join(GUI_EXE_NAME)).unwrap(), format!("old:{GUI_EXE_NAME}"));
    assert_eq!(fs::read(d.join("personal.txt")).unwrap(), b"user-data");
    println!("B5-06 missing/fake/original undo/licenses verified");
}

/// B5-07: Partial apply (before licenses/* touched) doesn't demand undo/licenses, plus repair cycles.
#[test]
fn round5_b_partial_apply_and_repair_cycles() {
    let root = tmp();
    let d = root.join("app");
    fs::create_dir(&d).unwrap();
    let mut tx = round3_old_tree(&d);
    tx.save_entries(&["original"]).unwrap();
    BEFORE_REPLACE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(|staging, rel| {
            if rel == "uninstall.exe" {
                let _ = fs::remove_file(staging.join("new").join(rel));
            }
        }));
    });
    assert!(tx.commit().is_err());
    BEFORE_REPLACE.with(|hook| hook.borrow_mut().take());
    // licenses/* were never moved; removing empty undo/licenses must NOT block rollback of GUI only.
    fs::remove_dir(tx.staging.join("undo/licenses")).unwrap();
    tx.rollback(&EmptyTestObserver).unwrap();
    assert!(!Transaction::has_pending(&d).unwrap());
    assert_eq!(
        fs::read_to_string(d.join(GUI_EXE_NAME)).unwrap(),
        format!("old:{GUI_EXE_NAME}")
    );
    // Two consecutive full upgrade/repair cycles succeed cleanly with no leaked handles.
    for _ in 0..2 {
        let mut next = r5_reupgrade(&d);
        r5_finish(&mut next);
        next.cleanup(&EmptyTestObserver).unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
    }
    println!("B5-07 partial apply without undo/licenses + repeat repairs passed");
}

/// D5-02, D5-03, D5-04, D5-05, D5-07: Legacy format 0/2/3/4 cleanup inventory and tamper checks.
#[test]
fn round5_d_legacy_inventory_matrix() {
    // Format 0 empty record: normal clean vs late journal.next / entries.json vs modified journal.json.
    for case in ["control", "journal.next", "entries.json", "mutated"] {
        let d = tmp();
        let tx_id = identity::new_install_id();
        let stage = d.join(format!("{PREFIX}{tx_id}"));
        fs::create_dir(&stage).unwrap();
        let j = serde_json::json!({
            "format": 0,
            "transactionId": tx_id,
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
        fs::write(stage.join("journal.json"), serde_json::to_vec_pretty(&j).unwrap()).unwrap();
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        if case == "control" {
            tx.cleanup(&EmptyTestObserver).unwrap();
            assert!(!Transaction::has_pending(&d).unwrap());
        } else if case == "mutated" {
            let mut m = j;
            m["rootCreated"] = serde_json::json!(true);
            fs::write(stage.join("journal.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
            assert!(tx.cleanup(&EmptyTestObserver).is_err());
            assert!(Transaction::has_pending(&d).unwrap());
        } else {
            let s = stage.clone();
            let c = case.to_owned();
            r5_phase(move |pt| {
                if pt == "cleanup-before-last" {
                    let _ = fs::write(s.join(&c), b"FOREIGN");
                }
            });
            let r = tx.cleanup(&EmptyTestObserver);
            r5_reset();
            assert!(r.is_err(), "D5-02 format-0 {case}: {r:?}");
            let cur = Transaction::pending_path(&d).unwrap().unwrap();
            assert_eq!(fs::read(cur.join(case)).unwrap(), b"FOREIGN");
        }
    }

    // D5-03: Format 2 late fixed names across all cleanup points.
    for name in [
        "journal.next",
        "restore.tmp",
        "entries.json",
        "checkpoint.json",
        "plan.json",
        "entry-state.json",
        "new/drcom4scutGUI.exe",
        "old/uninstall.exe",
    ] {
        for timing in ["cleanup-renamed", "cleanup-after-old", "cleanup-before-last"] {
            let d = tmp();
            let (_, _tx_id) = r5_write_format2(&d, false, false, false);
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            let tree = d.clone();
            let nm = name.to_owned();
            r5_phase(move |pt| {
                if pt != timing {
                    return;
                }
                let s = Transaction::pending_path(&tree).unwrap().unwrap();
                let u = s.join(&nm);
                fs::create_dir_all(u.parent().unwrap()).unwrap();
                fs::write(&u, b"FOREIGN-CONTENT").unwrap();
            });
            let r = tx.rollback(&EmptyTestObserver);
            r5_reset();
            assert!(r.is_err(), "D5-03 {timing}/{name} succeeded!");
            let s = Transaction::pending_path(&d).unwrap().unwrap();
            assert_eq!(fs::read(s.join(name)).unwrap(), b"FOREIGN-CONTENT");
            // D5-05: Reload twice while foreign stays -> still blocked, never adopted!
            for _ in 0..2 {
                assert!(Transaction::load_pending(&d, true).and_then(|t| t.unwrap().rollback(&EmptyTestObserver)).is_err());
                assert_eq!(fs::read(s.join(name)).unwrap(), b"FOREIGN-CONTENT");
            }
            // Remove foreign -> cleans up cleanly!
            fs::remove_file(s.join(name)).unwrap();
            if name.contains('/') {
                let _ = fs::remove_dir(s.join(name.split('/').next().unwrap()));
            }
            Transaction::load_pending(&d, true)
                .unwrap()
                .unwrap()
                .rollback(&EmptyTestObserver)
                .unwrap();
            assert!(!Transaction::has_pending(&d).unwrap());
        }
    }

    // D5-04: Already-authorized format-2 staged member mutated / swapped / hardlinked / locked.
    for fault in ["content", "swap-id", "hardlink", "locked"] {
        let root = tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let (stage, _) = r5_write_format2(&d, true, true, false);
        let member = stage.join("new/drcom4scutGUI.exe");
        let original = fs::read(&member).unwrap();
        let ext = root.join("external-hardlink");
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let lock = match fault {
            "content" => {
                fs::write(&member, b"tam").unwrap();
                None
            }
            "swap-id" => {
                // Swap AFTER build_legacy_inventory() binds the original ObjectId (at cleanup-renamed)!
                let d_hook = d.clone();
                let saved = root.join("saved");
                let orig = original.clone();
                r5_phase(move |pt| {
                    if pt == "cleanup-renamed" {
                        let s = Transaction::pending_path(&d_hook).unwrap().unwrap();
                        let m = s.join("new/drcom4scutGUI.exe");
                        fs::rename(&m, &saved).unwrap();
                        fs::write(&m, &orig).unwrap();
                    }
                });
                None
            }
            "hardlink" => {
                fs::hard_link(&member, &ext).unwrap();
                None
            }
            "locked" => Some(
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(&member)
                    .unwrap(),
            ),
            _ => unreachable!(),
        };
        if fault == "hardlink" {
            // Valid original ID + content cleans only the transaction link; external hardlink keeps bytes!
            tx.rollback(&EmptyTestObserver).unwrap();
            assert_eq!(fs::read(&ext).unwrap(), original);
            assert!(!Transaction::has_pending(&d).unwrap());
        } else {
            let res = tx.rollback(&EmptyTestObserver);
            r5_reset();
            assert!(res.is_err(), "D5-04 {fault}: {res:?}");
            assert!(Transaction::has_pending(&d).unwrap());
            drop(lock);
            let cur_stage = Transaction::pending_path(&d).unwrap().unwrap();
            let cur_member = cur_stage.join("new/drcom4scutGUI.exe");
            if fault == "content" || fault == "swap-id" {
                assert!(cur_member.exists());
            } else {
                Transaction::load_pending(&d, true)
                    .unwrap()
                    .unwrap()
                    .rollback(&EmptyTestObserver)
                    .unwrap();
                assert!(!Transaction::has_pending(&d).unwrap());
            }
        }
    }

    // D5-07: Pre-existing restore.tmp is never overwritten; format 4 late foreign before last log;
    // multiple pending directories; unknown format 99.
    {
        let d = tmp();
        let (stage, _) = r5_write_format2(&d, true, true, false);
        fs::write(stage.join("restore.tmp"), b"PREEXISTING").unwrap();
        assert!(Transaction::load_pending(&d, true).is_err());
        assert_eq!(fs::read(stage.join("restore.tmp")).unwrap(), b"PREEXISTING");
    }
    {
        let d = tmp();
        let mut tx = r5_applied(&d);
        r5_finish(&mut tx);
        let tree = d.clone();
        r5_phase(move |p| {
            if p == "cleanup-before-last" {
                let s = Transaction::pending_path(&tree).unwrap().unwrap();
                fs::write(s.join("late-unknown.txt"), b"KEEP").unwrap();
            }
        });
        let err = tx.cleanup(&EmptyTestObserver).unwrap_err();
        r5_reset();
        let s = Transaction::pending_path(&d).unwrap().unwrap();
        assert!(s.join("checkpoint.json").is_file(), "last log deleted before late check: {err}");
        assert_eq!(fs::read(s.join("late-unknown.txt")).unwrap(), b"KEEP");
        fs::remove_file(s.join("late-unknown.txt")).unwrap();
        Transaction::load_pending(&d, true)
            .unwrap()
            .unwrap()
            .cleanup(&EmptyTestObserver)
            .unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
    }
    {
        let d = tmp();
        let s1 = d.join(format!("{PREFIX}{}", identity::new_install_id()));
        let s2 = d.join(format!("{PREFIX}{}", identity::new_install_id()));
        fs::create_dir(&s1).unwrap();
        fs::create_dir(&s2).unwrap();
        assert!(Transaction::load_pending(&d, true).is_err());
        assert!(Transaction::reject_pending(&d).is_err());
    }
    {
        let d = tmp();
        let id = identity::new_install_id();
        let s = d.join(format!("{PREFIX}{id}"));
        fs::create_dir(&s).unwrap();
        fs::write(
            s.join("journal.json"),
            serde_json::to_vec(&serde_json::json!({
                "format": 99,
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
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(Transaction::load_pending(&d, true).is_err());
    }
    println!("D5-02..07 legacy inventory, tamper, hardlink, restore.tmp, multiple pending, format 99 passed");
}

/// X5-04 & X5-05: 200 UTF-16 root with entry-state.json length check + clean handle release + repair.
#[test]
fn round5_x_long_root_entry_state_and_handles() {
    use std::os::windows::ffi::OsStrExt;
    let dest = |root: &Path| {
        let piece = "中文 空格😀";
        let n = 200 - root.join(piece).as_os_str().encode_wide().count();
        root.join(format!("{piece}{}", "界".repeat(n)))
    };
    if let Some((root, mode)) = round4::child_input() {
        let d = dest(&root);
        fs::create_dir(&d).unwrap();
        let mut tx = r5_applied(&d);
        r5_phase(|p| {
            if p == "cleanup-renamed" {
                std::process::exit(90);
            }
        });
        if mode == "commit" {
            r5_finish(&mut tx);
            tx.cleanup(&EmptyTestObserver).unwrap();
        } else {
            tx.rollback(&EmptyTestObserver).unwrap();
        }
        panic!("missed cleanup-renamed");
    }
    for mode in ["commit", "rollback"] {
        let root = tmp();
        r5_child(&root, "round5_x_long_root_entry_state_and_handles", mode, 90);
        let d = dest(&root);
        assert_eq!(d.as_os_str().encode_wide().count(), 200);
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let entry_state_path = tx.staging.join(lifecycle::ENTRY_STATE_FILE);
        if mode == "commit" {
            assert!(entry_state_path.is_file());
            let es_len = entry_state_path.as_os_str().encode_wide().count();
            assert!(es_len < 297, "entry-state path too long: {es_len}");
            println!("X5-05 commit entry-state len={es_len}");
        }
        let longest = tx
            .staging
            .join(if mode == "commit" { "swap" } else { "undo" })
            .join(MANAGED_FILES[4]);
        println!(
            "X5-05 {mode} longest={} ({})",
            longest.as_os_str().encode_wide().count(),
            longest.file_name().unwrap().to_string_lossy()
        );
        tx.cleanup(&EmptyTestObserver).unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
        // Verify zero leaked handles by renaming the root and renaming it back.
        let moved = root.join("renamed-after-cleanup");
        fs::rename(&d, &moved).unwrap();
        fs::rename(&moved, &d).unwrap();
        // Repeat two more repairs cleanly.
        for _ in 0..2 {
            let mut next = r5_reupgrade(&d);
            r5_finish(&mut next);
            next.cleanup(&EmptyTestObserver).unwrap();
        }
    }
}
