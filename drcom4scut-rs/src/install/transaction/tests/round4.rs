use super::*;
use std::cell::Cell;
use std::fs;
use std::rc::Rc;

const CHILD: &str = "TIDELINK_ROUND4_CHILD";
pub(in crate::install) fn child_input() -> Option<(PathBuf, String)> {
    let mode = std::env::var(CHILD).ok()?;
    let base = std::env::temp_dir();
    let dir = PathBuf::from(std::env::var_os("TIDELINK_ROUND4_DIR").unwrap());
    assert!(base.is_absolute() && base.parent().is_some());
    let leaf = dir.strip_prefix(&base).unwrap();
    assert_eq!(leaf.components().count(), 1);
    let nonce = leaf.to_str().unwrap().strip_prefix("tidelink-tx-").unwrap();
    assert!(identity::valid_install_id(nonce));
    check_path(&dir).unwrap();
    assert_eq!(
        dir.canonicalize().unwrap().parent(),
        Some(base.canonicalize().unwrap().as_path())
    );
    let ticket = dir.join("invitation");
    check_path(&ticket).unwrap();
    assert_eq!(
        fs::read_to_string(&ticket).unwrap(),
        format!("{nonce}/{mode}")
    );
    fs::remove_file(ticket).unwrap();
    Some((dir, mode))
}
pub(in crate::install) fn child(root: &Path, test: &str, mode: &str, exit: i32) {
    let leaf = root.file_name().unwrap().to_str().unwrap();
    fs::write(
        root.join("invitation"),
        format!("{}/{mode}", leaf.strip_prefix("tidelink-tx-").unwrap()),
    )
    .unwrap();
    let module = if matches!(
        test,
        "round4_stateful_entries" | "round4_consumed_entry_restart"
    ) {
        "flow"
    } else {
        "transaction"
    };
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("install::{module}::tests::round4::{test}"),
            "--nocapture",
        ])
        .env(CHILD, mode)
        .env("TIDELINK_ROUND4_DIR", root)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(exit), "{mode}");
    assert!(!root.join("invitation").exists());
    println!("{test} mode={mode} child={exit}");
}

fn applied(dest: &Path) -> Transaction {
    let mut tx = round3_old_tree(dest);
    tx.save_entries(&["original"]).unwrap();
    tx.commit().unwrap();
    tx
}
fn finish(tx: &mut Transaction) {
    tx.start_entries(0).unwrap();
    tx.mark_entry_written(0).unwrap();
    tx.complete_entries(&EmptyTestObserver).unwrap();
    tx.finish(&EmptyTestObserver).unwrap();
}
fn installed(d: &Path) -> Vec<Option<FileEvidence>> {
    MANAGED_FILES
        .iter()
        .map(|f| evidence(&d.join(f)).unwrap())
        .collect()
}
fn phase(hook: impl Fn(&str) + 'static) {
    PHASE.with(|p| *p.borrow_mut() = Some(Box::new(hook)));
}
fn reset() {
    PHASE.with(|p| p.borrow_mut().take());
}

#[test]
fn round4_committed_replay() {
    let logs = ["journal.json", "checkpoint.json"];
    if let Some((root, _)) = child_input() {
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let mut tx = applied(&d);
        for name in logs {
            fs::hard_link(tx.staging.join(name), root.join(name)).unwrap();
            fs::copy(root.join(name), root.join(format!("early-{name}"))).unwrap();
        }
        tx.start_entries(0).unwrap();
        fs::write(root.join("entry"), "updated").unwrap();
        tx.mark_entry_written(0).unwrap();
        tx.complete_entries(&EmptyTestObserver).unwrap();
        tx.finish(&EmptyTestObserver).unwrap();
        assert!(Transaction::load_pending(&d, true)
            .unwrap()
            .unwrap()
            .committed());
        std::process::exit(89);
    }
    for mode in ["latest", "journal", "checkpoint", "bytes", "both"] {
        let root = tmp();
        let d = root.join("app");
        fs::write(root.join("personal"), "keep").unwrap();
        child(&root, "round4_committed_replay", mode, 89);
        let current = installed(&d);
        let active = Transaction::load_pending(&d, true).unwrap().unwrap();
        assert!(active.committed());
        for (n, name) in logs.into_iter().enumerate() {
            let live = active.staging.join(name);
            let early = root.join(name);
            fs::copy(&live, root.join(format!("final-{name}"))).unwrap();
            println!(
                "{mode} {name} tx={} early={:?} final={:?} evidence={}",
                active.journal.transaction_id,
                evidence(&early),
                evidence(&live),
                root.display()
            );
            match mode {
                "latest" => continue,
                "journal" if n == 1 => continue,
                "checkpoint" if n == 0 => continue,
                "bytes" => fs::write(live, fs::read(early).unwrap()).unwrap(),
                _ => {
                    fs::rename(&live, root.join(format!("held-{name}"))).unwrap();
                    fs::rename(early, live).unwrap();
                }
            }
        }
        for _ in 0..2 {
            let result = Transaction::load_pending(&d, true).and_then(|tx| match tx {
                Some(mut tx) if tx.committed() => tx.cleanup(&EmptyTestObserver),
                Some(mut tx) if !tx.entries_started() => tx.rollback(&EmptyTestObserver),
                Some(_) => panic!("unexpected compensation"),
                None => Ok(()),
            });
            println!(
                "mode={mode} result={result:?} callbacks=0 pending={} version={}",
                Transaction::has_pending(&d).unwrap(),
                identity::load_state(&d.join("install-state.json"))
                    .unwrap()
                    .version
            );
            assert_eq!(installed(&d), current);
            assert_eq!(fs::read(root.join("personal")).unwrap(), b"keep");
            assert_eq!(fs::read(root.join("entry")).unwrap(), b"updated");
            assert_eq!(result.is_ok(), mode == "latest");
            assert_eq!(Transaction::has_pending(&d).unwrap(), mode != "latest");
        }
    }
}

#[test]
fn round4_long_cleanup_restart() {
    let dest = |root: &Path| {
        let piece = "中文 空格😀";
        let n = 200 - root.join(piece).as_os_str().encode_wide().count();
        root.join(format!("{piece}{}", "界".repeat(n)))
    };
    use std::os::windows::ffi::OsStrExt;
    if let Some((root, mode)) = child_input() {
        let d = dest(&root);
        fs::create_dir(&d).unwrap();
        let mut tx = applied(&d);
        phase(|p| {
            if p == "cleanup-renamed" {
                std::process::exit(90)
            }
        });
        if mode == "commit" {
            finish(&mut tx);
            tx.cleanup(&EmptyTestObserver).unwrap()
        } else {
            tx.rollback(&EmptyTestObserver).unwrap()
        }
        panic!("missing cleanup");
    }
    for mode in ["commit", "rollback"] {
        let root = tmp();
        child(&root, "round4_long_cleanup_restart", mode, 90);
        let d = dest(&root);
        assert_eq!(d.as_os_str().encode_wide().count(), 200);
        let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
        let committed = mode == "commit";
        assert!(tx.cleanup_only() && tx.committed() == committed);
        let longest = tx
            .staging
            .join(if committed { "swap" } else { "undo" })
            .join(MANAGED_FILES[4]);
        assert!(longest.is_file());
        println!(
            "K05 {mode} longest={} stage={:?}",
            longest.as_os_str().encode_wide().count(),
            fs::read_dir(&tx.staging)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect::<Vec<_>>()
        );
        tx.cleanup(&EmptyTestObserver).unwrap();
        for rel in &MANAGED_FILES[..5] {
            assert_eq!(
                fs::read_to_string(d.join(rel)).unwrap(),
                if committed {
                    "new".into()
                } else {
                    format!("old:{rel}")
                }
            );
        }
        assert_eq!(
            identity::load_state(&d.join(MANAGED_FILES[5]))
                .unwrap()
                .version,
            if committed { crate::install::APP_VERSION } else { "0.4.1" }
        );
        assert!(!Transaction::has_pending(&d).unwrap());
    }
}

#[test]
fn round4_cleanup_protects_uninstaller() {
    let mut lost = 0;
    for committed in [false, true] {
        for point in ["control", "early", "cleanup-renamed"] {
            let d = tmp();
            let mut tx = applied(&d);
            if committed {
                finish(&mut tx);
            }
            let file = d.join("uninstall.exe");
            let expected = if committed {
                evidence(&file).unwrap()
            } else {
                tx.journal.before[1].clone()
            };
            let hit = Rc::new(Cell::new(None));
            let inject = {
                let hit = hit.clone();
                let file = file.clone();
                move || {
                    hit.set(Some(
                        fs::remove_file(&file)
                            .err()
                            .map(|e| e.raw_os_error().unwrap()),
                    ))
                }
            };
            if committed && point == "early" {
                inject()
            } else {
                phase(move |p| {
                    if point == p || (point == "early" && p == "rollback-marked") {
                        inject()
                    }
                });
            }
            let result = if committed {
                tx.cleanup(&EmptyTestObserver)
            } else {
                tx.rollback(&EmptyTestObserver)
            };
            reset();
            let backup = tx.staging.join("old/uninstall.exe").is_file();
            let pending = Transaction::has_pending(&d).unwrap();
            println!(
                "{committed} {point} injection={:?} result={result:?} pending={pending} backup={backup}",
                hit.get()
            );
            match hit.get() {
                Some(None) => {
                    if result.is_ok() || !backup || !pending {
                        lost += 1
                    }
                }
                x => {
                    if point != "control" {
                        assert!(matches!(x, Some(Some(32 | 5))));
                    }
                    assert_eq!(evidence(&file).unwrap(), expected);
                    assert!(result.is_ok() && !pending);
                }
            }
        }
    }
    assert_eq!(lost, 0);
}

#[test]
fn round4_preparation_collision() {
    let mut lost = 0;
    for name in ["journal.next", "checkpoint.next"] {
        let d = tmp();
        let hook = d.clone();
        phase(move |p| {
            if p == "prepare-created" {
                fs::write(
                    Transaction::pending_path(&hook)
                        .unwrap()
                        .unwrap()
                        .join(name),
                    b"FOREIGN-CONTENT",
                )
                .unwrap();
            }
        });
        let sid = "S-1-5-21-1-2-3-1001";
        let error = Transaction::begin(
            &d,
            true,
            None,
            identity::InstallState::new_for_test(&d, sid),
            sid,
            true,
        )
        .err()
        .unwrap();
        reset();
        assert!(
            error.contains("os error 80") || error.contains("os error 183"),
            "{error}"
        );
        let victim = Transaction::pending_path(&d).unwrap().unwrap().join(name);
        let before = evidence(&victim).unwrap().unwrap();
        let result = Transaction::load_pending(&d, true).and_then(|tx| tx.unwrap().cleanup(&EmptyTestObserver));
        println!(
            "{name} {error} {result:?} before={before:?} after={:?}",
            evidence(&victim)
        );
        if result.is_ok() || evidence(&victim).unwrap() != Some(before.clone()) {
            lost += 1;
        } else {
            child(&d, "round4_prepare_ownership", "reload", 93);
            assert_eq!(evidence(&victim).unwrap(), Some(before));
            fs::remove_file(victim).unwrap();
            Transaction::load_pending(&d, true)
                .unwrap()
                .unwrap()
                .cleanup(&EmptyTestObserver)
                .unwrap();
            begin(&d).rollback(&EmptyTestObserver).unwrap();
        }
    }
    assert_eq!(lost, 0);
}

#[test]
fn round4_entry_materials() {
    let mut unexpected = 0;
    for victim in [
        "control",
        "plan.json",
        "entries.json",
        "old/uninstall.exe",
        "swap/uninstall.exe",
    ] {
        let d = tmp();
        let mut tx = applied(&d);
        if victim != "control" {
            fs::remove_file(tx.staging.join(victim)).unwrap();
        }
        let mut writes = 0;
        let result = tx.start_entries(0).and_then(|guards| {
            writes += 1;
            fs::write(d.join("entry-stub"), "updated").unwrap();
            drop(guards);
            tx.mark_entry_written(0)?;
            tx.complete_entries(&EmptyTestObserver)?;
            tx.finish(&EmptyTestObserver)
        });
        let reload = Transaction::load_pending(&d, true).map(|x| x.unwrap().committed());
        println!("{victim} writes={writes} result={result:?} reload={reload:?}");
        if victim == "control" {
            assert!(result.is_ok() && writes == 1 && reload == Ok(true));
            tx.cleanup(&EmptyTestObserver).unwrap();
        } else {
            unexpected += writes;
            assert!(result.is_err() && reload.is_err());
        }
    }
    assert_eq!(unexpected, 0);
}

#[test]
fn round4_decision_identity_and_replay() {
    for point in ["preapply", "applied", "intent", "completed", "committed"] {
        let root = tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let mut tx = round3_old_tree(&d);
        tx.save_entries(&["original"]).unwrap();
        let logs = ["journal.json", "checkpoint.json"];
        let retain = |tx: &Transaction| {
            for name in logs {
                fs::hard_link(tx.staging.join(name), root.join(name)).unwrap();
            }
        };
        if point == "preapply" {
            retain(&tx);
        }
        tx.commit().unwrap();
        if point == "applied" {
            retain(&tx);
        }
        tx.start_entries(0).unwrap();
        if point == "intent" {
            retain(&tx);
        }
        tx.mark_entry_written(0).unwrap();
        tx.complete_entries(&EmptyTestObserver).unwrap();
        if point == "completed" {
            retain(&tx);
        }
        tx.finish(&EmptyTestObserver).unwrap();
        let before = installed(&d);
        let outcome = tx.staging.join("committed.seal");
        let check = || {
            for _ in 0..2 {
                assert!(Transaction::load_pending(&d, true).is_err());
                assert_eq!(installed(&d), before);
                assert!(tx.staging.join("old/uninstall.exe").is_file());
            }
        };
        if point == "committed" {
            let kept = root.join("outcome");
            fs::rename(&outcome, &kept).unwrap();
            check();
            fs::copy(&kept, &outcome).unwrap();
            check();
            fs::remove_file(&outcome).unwrap();
            fs::rename(&kept, &outcome).unwrap();
            let bytes = fs::read(&outcome).unwrap();
            fs::write(&outcome, b"{").unwrap();
            check();
            let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            v["transactionId"] = identity::new_install_id().into();
            fs::write(&outcome, serde_json::to_vec(&v).unwrap()).unwrap();
            check();
            fs::write(&outcome, bytes).unwrap();
            let conflict = tx.staging.join("rolled.seal");
            fs::copy(&outcome, &conflict).unwrap();
            check();
            fs::remove_file(conflict).unwrap();
        } else {
            for mode in ["journal.json", "checkpoint.json", "both", "bytes"] {
                for name in logs {
                    let live = tx.staging.join(name);
                    let latest = root.join(format!("last-{name}"));
                    if mode == "bytes" {
                        fs::copy(&live, latest).unwrap();
                        fs::write(&live, fs::read(root.join(name)).unwrap()).unwrap();
                    } else if mode == name || mode == "both" {
                        fs::rename(&live, latest).unwrap();
                        fs::hard_link(root.join(name), live).unwrap();
                    }
                }
                check();
                for name in logs {
                    let live = tx.staging.join(name);
                    let latest = root.join(format!("last-{name}"));
                    if mode == "bytes" {
                        fs::write(live, fs::read(latest).unwrap()).unwrap();
                    } else if mode == name || mode == "both" {
                        fs::remove_file(&live).unwrap();
                        fs::rename(latest, live).unwrap();
                    }
                }
                println!("J02 {point} {mode} repeated refusal");
            }
        }
        Transaction::load_pending(&d, true)
            .unwrap()
            .unwrap()
            .cleanup(&EmptyTestObserver)
            .unwrap();
    }
}

#[test]
fn round4_publication_interruptions() {
    if let Some((root, point)) = child_input() {
        let d = root.join("app");
        if point == "again" {
            let mut tx = Transaction::load_pending(&d, true).unwrap().unwrap();
            phase(|p| {
                if p == "cleanup-before-last" {
                    std::process::exit(95)
                }
            });
            tx.cleanup(&EmptyTestObserver).unwrap();
            panic!("retry missed");
        }
        fs::create_dir(&d).unwrap();
        let mut tx = round3_old_tree(&d);
        tx.save_entries(&["original"]).unwrap();
        let hook = point.clone();
        let arm = move || {
            phase(move |p| {
                if p == hook {
                    std::process::exit(94)
                }
            })
        };
        if point.starts_with("seal-") {
            arm();
            tx.commit().unwrap();
        } else {
            tx.commit().unwrap();
            tx.start_entries(0).unwrap();
            tx.mark_entry_written(0).unwrap();
            tx.complete_entries(&EmptyTestObserver).unwrap();
            arm();
            tx.finish(&EmptyTestObserver).unwrap();
            tx.cleanup(&EmptyTestObserver).unwrap();
        }
        panic!("point missed");
    }
    for p in [
        "seal-created",
        "seal-partial",
        "seal-synced",
        "seal-ready",
        "before-final-mark",
        "decision-renamed",
        "between-logs",
        "final-mark",
        "cleanup-after-old",
    ] {
        let root = tmp();
        let d = root.join("app");
        child(&root, "round4_publication_interruptions", p, 94);
        let result = Transaction::load_pending(&d, true);
        if p == "before-final-mark" {
            let mut tx = result.unwrap().unwrap();
            assert!(!tx.committed());
            tx.mark_entries_restored(&EmptyTestObserver).unwrap();
            tx.rollback(&EmptyTestObserver).unwrap();
            assert_eq!(
                identity::load_state(&d.join(MANAGED_FILES[5]))
                    .unwrap()
                    .version,
                "0.4.1"
            );
        } else if matches!(p, "final-mark" | "cleanup-after-old") {
            assert!(result.unwrap().unwrap().committed());
            if p == "cleanup-after-old" {
                child(&root, "round4_publication_interruptions", "again", 95);
            }
            Transaction::load_pending(&d, true)
                .unwrap()
                .unwrap()
                .cleanup(&EmptyTestObserver)
                .unwrap();
            assert_eq!(
                identity::load_state(&d.join(MANAGED_FILES[5]))
                    .unwrap()
                    .version,
                crate::install::APP_VERSION
            );
            assert!(!Transaction::has_pending(&d).unwrap());
        } else {
            assert!(
                result.is_err() && Transaction::load_pending(&d, true).is_err(),
                "{p}"
            );
            assert!(Transaction::has_pending(&d).unwrap());
            let version = identity::load_state(&d.join(MANAGED_FILES[5]))
                .unwrap()
                .version;
            assert_eq!(
                version,
                if p.starts_with("seal-") {
                    "0.4.1"
                } else {
                    crate::install::APP_VERSION
                }
            );
        }
    }
}

#[test]
fn round4_terminal_handles_and_retry() {
    use std::os::windows::fs::OpenOptionsExt;
    for commit in [true, false] {
        let root = tmp();
        let d = root.join("tree");
        fs::create_dir(&d).unwrap();
        let mut tx = applied(&d);
        if commit {
            finish(&mut tx);
        }
        let hits = Rc::new(Cell::new(0));
        let hit = hits.clone();
        let tree = d.clone();
        phase(move |p| {
            if ![
                "cleanup-renamed",
                "cleanup-after-old",
                "cleanup-before-last",
            ]
            .contains(&p)
            {
                return;
            }
            hit.set(hit.get() + 1);
            for rel in MANAGED_FILES {
                let target = tree.join(rel);
                let before = evidence(&target).unwrap();
                let replacement = root.join("same");
                fs::copy(&target, &replacement).unwrap();
                let errors = [
                    fs::write(&target, b"external"),
                    fs::remove_file(&target),
                    fs::rename(&replacement, &target),
                ];
                let codes = errors.map(|r| r.unwrap_err().raw_os_error().unwrap());
                println!("K02 {p} {rel} write/delete/replace={codes:?}");
                assert!(codes.iter().all(|e| matches!(e, 5 | 32)));
                assert_eq!(before, evidence(&target).unwrap());
            }
            for path in [&tree, &tree.join("licenses")] {
                let code = fs::rename(path, root.join("moved"))
                    .unwrap_err()
                    .raw_os_error()
                    .unwrap();
                assert!(matches!(code, 5 | 32));
                println!("{p} directory denied={code}");
            }
        });
        if commit {
            tx.cleanup(&EmptyTestObserver).unwrap();
        } else {
            tx.rollback(&EmptyTestObserver).unwrap();
        }
        reset();
        assert_eq!(hits.get(), 3);
    }
    for mode in ["incompatible", "readonly", "locked-copy"] {
        let d = tmp();
        let mut tx = applied(&d);
        finish(&mut tx);
        let target = d.join(MANAGED_FILES[5]);
        let backup = tx.staging.join("old/uninstall.exe");
        let lock = match mode {
            "incompatible" => Some(
                fs::OpenOptions::new()
                    .write(true)
                    .share_mode(7)
                    .open(&target)
                    .unwrap(),
            ),
            "readonly" => {
                let mut perms = fs::metadata(&backup).unwrap().permissions();
                perms.set_readonly(true);
                fs::set_permissions(&backup, perms).unwrap();
                None
            }
            _ => Some(
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(&backup)
                    .unwrap(),
            ),
        };
        let err = tx.cleanup(&EmptyTestObserver).unwrap_err();
        assert!(Transaction::has_pending(&d).unwrap());
        println!("K03 {mode} {err}");
        if mode == "incompatible" {
            for rel in MANAGED_FILES {
                assert!(tx.staging.join("old").join(rel).is_file());
            }
        }
        drop(lock);
        if mode == "readonly" {
            let file = tx.staging.join("old/uninstall.exe");
            let mut perms = fs::metadata(&file).unwrap().permissions();
            perms.set_readonly(false);
            fs::set_permissions(file, perms).unwrap();
        }
        Transaction::load_pending(&d, true)
            .unwrap()
            .unwrap()
            .cleanup(&EmptyTestObserver)
            .unwrap();
        assert!(!Transaction::has_pending(&d).unwrap());
    }
}

#[test]
fn round4_new_root_absence() {
    for existed in [true, false] {
        for outsider in ["none", "directory", "target"] {
            let root = tmp();
            let d = root.join("empty");
            fs::create_dir(&d).unwrap();
            let sid = "S-1-5-21-1-2-3-1001";
            let mut tx = Transaction::begin(
                &d,
                true,
                None,
                identity::InstallState::new_for_test(&d, sid),
                sid,
                existed,
            )
            .unwrap();
            stage_all(&mut tx);
            tx.commit().unwrap();
            let path = d.join(if outsider == "directory" {
                "foreign"
            } else {
                "uninstall.exe"
            });
            let f = path.clone();
            phase(move |p| {
                if p == "cleanup-renamed" {
                    match outsider {
                        "directory" => fs::create_dir(&f).unwrap(),
                        "target" => fs::write(&f, "keep").unwrap(),
                        _ => (),
                    }
                }
            });
            let result = tx.rollback(&EmptyTestObserver);
            reset();
            println!("K04 existed={existed} outsider={outsider} result={result:?}");
            if outsider != "none" {
                assert!(result.is_err() && Transaction::has_pending(&d).unwrap());
                if outsider == "directory" {
                    fs::remove_dir(path).unwrap()
                } else {
                    assert_eq!(fs::read(&path).unwrap(), b"keep");
                    fs::remove_file(path).unwrap()
                }
                Transaction::load_pending(&d, true)
                    .unwrap()
                    .unwrap()
                    .cleanup(&EmptyTestObserver)
                    .unwrap();
            } else {
                result.unwrap();
            }
            assert_eq!(d.exists(), existed);
            assert!(!Transaction::has_pending(&d).unwrap());
        }
    }
}

#[test]
fn round4_entry_evidence_matrix() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tmp();
    let mut tx = applied(&d);
    for folder in ["old", "swap"] {
        for rel in MANAGED_FILES {
            let f = tx.staging.join(folder).join(rel);
            let actual = fs::read(&f).unwrap();
            let kept = d.join("kept");
            let mut changed = actual.clone();
            changed[0] ^= 1;
            fs::write(&f, changed).unwrap();
            assert!(tx.start_entries(0).is_err());
            fs::write(&f, &actual).unwrap();
            fs::rename(&f, &kept).unwrap();
            assert!(tx.start_entries(0).is_err());
            fs::write(&f, &actual).unwrap();
            assert!(tx.start_entries(0).is_err());
            fs::remove_file(&f).unwrap();
            fs::rename(&kept, &f).unwrap();
            assert!(!tx.entries_started());
            println!("E02 {folder}/{rel} changed/missing/foreign-ID blocked");
        }
    }
    for name in [
        "entries.json",
        "plan.json",
        "journal.json",
        "checkpoint.json",
    ] {
        let f = tx.staging.join(name);
        let bytes = fs::read(&f).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&f)
            .unwrap();
        assert!(tx.start_entries(0).is_err());
        drop(lock);
        fs::write(&f, b"{").unwrap();
        assert!(tx.start_entries(0).is_err());
        fs::write(&f, bytes).unwrap();
        assert!(!tx.entries_started());
    }
    finish(&mut tx);
    tx.cleanup(&EmptyTestObserver).unwrap();
}

#[test]
fn round4_prepare_ownership() {
    if let Some((d, mode)) = child_input() {
        if mode == "reload" {
            assert!(Transaction::load_pending(&d, true).is_err());
            std::process::exit(93);
        }
        phase(move |p| {
            if mode == p {
                std::process::exit(92)
            }
        });
        let _ = begin(&d);
        panic!("missed checkpoint");
    }
    for point in [
        "prepare-created",
        "primary-created",
        "checkpoint-created",
        "primary-partial",
        "prepare-written",
        "prepare-synced",
        "between-logs",
        "prepare-persisted",
        "active",
    ] {
        let d = tmp();
        child(&d, "round4_prepare_ownership", point, 92);
        let result = Transaction::load_pending(&d, true).and_then(|t| t.unwrap().rollback(&EmptyTestObserver));
        println!("P03 {point} result={result:?}");
        let blocked = matches!(
            point,
            "primary-created" | "checkpoint-created" | "primary-partial"
        );
        assert_eq!(result.is_err(), blocked);
        assert_eq!(Transaction::has_pending(&d).unwrap(), blocked);
        assert!(installed(&d).iter().all(Option::is_none));
    }
    for name in ["checkpoint.next", "journal.next"] {
        for fault in [
            "empty",
            "partial",
            "directory",
            "different-object",
            "locked",
        ] {
            let d = tmp();
            child(&d, "round4_prepare_ownership", "prepare-synced", 92);
            let s = Transaction::pending_path(&d).unwrap().unwrap();
            let f = s.join(name);
            let kept = d.join("saved");
            fs::rename(&f, &kept).unwrap();
            let lock = match fault {
                "empty" => {
                    fs::write(&f, b"").unwrap();
                    None
                }
                "partial" => {
                    fs::write(&f, b"{").unwrap();
                    None
                }
                "directory" => {
                    fs::create_dir(&f).unwrap();
                    None
                }
                "locked" => {
                    use std::os::windows::fs::OpenOptionsExt;
                    fs::copy(&kept, &f).unwrap();
                    Some(
                        fs::OpenOptions::new()
                            .read(true)
                            .share_mode(0)
                            .open(&f)
                            .unwrap(),
                    )
                }
                _ => {
                    fs::copy(&kept, &f).unwrap();
                    None
                }
            };
            for _ in 0..2 {
                assert!(Transaction::load_pending(&d, true).is_err());
                assert!(s.is_dir() && f.exists() && kept.is_file());
            }
            drop(lock);
            if fault == "directory" {
                fs::remove_dir(&f).unwrap()
            } else {
                fs::remove_file(&f).unwrap()
            }
            fs::rename(&kept, &f).unwrap();
            Transaction::load_pending(&d, true)
                .unwrap()
                .unwrap()
                .cleanup(&EmptyTestObserver)
                .unwrap();
            assert!(!Transaction::has_pending(&d).unwrap());
        }
    }
}

#[test]
fn round4_mixed_preparation_and_stage_conflicts() {
    for mode in ["swap", "old", "junction", "seal"] {
        let root = tmp();
        let d = root.join("app");
        fs::create_dir(&d).unwrap();
        let tree = d.clone();
        let external = root.join("external");
        fs::create_dir(&external).unwrap();
        fs::write(external.join("keep"), b"safe").unwrap();
        let other = external.clone();
        if mode == "swap" {
            phase(move |p| {
                if p == "prepare-created" {
                    let s = Transaction::pending_path(&tree).unwrap().unwrap();
                    fs::rename(&s, other.join("original")).unwrap();
                    fs::create_dir(&s).unwrap();
                    fs::write(s.join("checkpoint.next"), b"foreign").unwrap();
                }
            });
            let sid = "S-1-5-21-1-2-3-1001";
            let result = Transaction::begin(
                &d,
                true,
                None,
                identity::InstallState::new_for_test(&d, sid),
                sid,
                true,
            );
            reset();
            assert!(result.is_err());
            let s = Transaction::pending_path(&d).unwrap().unwrap();
            assert!(Transaction::load_pending(&d, true).is_err());
            assert_eq!(fs::read(s.join("checkpoint.next")).unwrap(), b"foreign");
        } else if mode == "junction" {
            use std::os::windows::process::CommandExt;
            let s = d.join(format!("{PREPARING}{}", identity::new_install_id()));
            fs::create_dir(&s).unwrap();
            let target = s.join("journal.next");
            let out = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&target)
                .arg(&external)
                .creation_flags(0x08000000)
                .output()
                .unwrap();
            assert!(out.status.success());
            assert!(Transaction::load_pending(&d, true).is_err());
            fs::remove_dir(target).unwrap();
        } else {
            let mut tx = round3_old_tree(&d);
            let file = tx.staging.join(if mode == "old" {
                "journal.next"
            } else {
                "phase.next"
            });
            fs::write(&file, b"foreign").unwrap();
            assert!(tx.commit().is_err());
            assert!(Transaction::load_pending(&d, true).is_err());
            assert_eq!(fs::read(&file).unwrap(), b"foreign");
            fs::remove_file(&file).unwrap();
            Transaction::load_pending(&d, true)
                .unwrap()
                .unwrap()
                .rollback(&EmptyTestObserver)
                .unwrap();
        }
        assert_eq!(fs::read(external.join("keep")).unwrap(), b"safe");
        println!("P04 {mode} foreign preserved");
    }
}

#[test]
fn round4_fresh_identical_and_v1_materials() {
    let sid = "S-1-5-21-1-2-3-1001";
    for mode in ["fresh", "same", "v1"] {
        let d = tmp();
        let mut tx = if mode == "fresh" {
            begin(&d)
        } else {
            let mut first = begin(&d);
            stage_all(&mut first);
            first.commit().unwrap();
            finish(&mut first);
            first.cleanup(&EmptyTestObserver).unwrap();
            let next = identity::load_state(&d.join(MANAGED_FILES[5])).unwrap();
            let mut old = next.clone();
            if mode == "v1" {
                old.version = "0.3.12".into();
                old.state_version = 1;
                old.core_sha256 = Some(crate::install::driver::sha256_hex(b"old core"));
                old.owned_files.push(old.legacy_core_relative().unwrap());
                old.owned_dirs.push("runtime".into());
                identity::save_state(&d.join(MANAGED_FILES[5]), &old).unwrap();
            }
            Transaction::begin(&d, true, Some(old), next, sid, true).unwrap()
        };
        stage_all(&mut tx);
        tx.save_entries(&["same"]).unwrap();
        tx.commit().unwrap();
        for dir in ["old", "swap"] {
            let parent = tx.staging.join(dir);
            if mode == "fresh" {
                fs::create_dir(&parent).unwrap();
                fs::write(parent.join("uninstall.exe"), b"other").unwrap();
                assert!(tx.start_entries(0).is_err());
                assert!(!tx.entries_started());
                fs::remove_file(parent.join("uninstall.exe")).unwrap();
                fs::remove_dir(parent).unwrap();
            } else {
                for rel in MANAGED_FILES {
                    let path = parent.join(rel);
                    let bytes = fs::read(&path).unwrap();
                    let mut changed = bytes.clone();
                    changed[0] ^= 1;
                    fs::write(&path, changed).unwrap();
                    assert!(tx.start_entries(0).is_err());
                    fs::write(&path, &bytes).unwrap();
                    let saved = d.join("saved");
                    fs::rename(&path, &saved).unwrap();
                    assert!(tx.start_entries(0).is_err());
                    fs::write(&path, bytes).unwrap();
                    assert!(tx.start_entries(0).is_err());
                    fs::remove_file(&path).unwrap();
                    fs::rename(saved, path).unwrap();
                    assert!(!tx.entries_started());
                }
            }
        }
        finish(&mut tx);
        tx.cleanup(&EmptyTestObserver).unwrap();
        println!("E02 {mode} rejected anomalies and passed control");
    }
}
