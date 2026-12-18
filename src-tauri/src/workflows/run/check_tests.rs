//! Pinned check receipts and owned process trees of native verification.
use super::check::*;

#[test]
fn tuic_check_receipt_binds_a_clean_commit_and_reports_failures() {
    let repo = tempfile::tempdir().expect("repo");
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.name", "Workflow Test"],
        vec!["config", "user.email", "workflow@example.test"],
    ] {
        assert!(
            tuic_ipc::process::background_command("git")
                .args(args)
                .current_dir(repo.path())
                .status()
                .expect("git setup")
                .success()
        );
    }
    std::fs::write(repo.path().join("file.txt"), "first\n").expect("file");
    assert!(
        tuic_ipc::process::background_command("git")
            .args(["add", "file.txt"])
            .current_dir(repo.path())
            .status()
            .expect("add")
            .success()
    );
    assert!(
        tuic_ipc::process::background_command("git")
            .args(["commit", "-qm", "initial"])
            .current_dir(repo.path())
            .status()
            .expect("commit")
            .success()
    );
    let check = crate::workflows::CheckDefinition {
        id: "head".into(),
        argv: vec!["git".into(), "rev-parse".into(), "HEAD".into()],
        timeout_secs: 10,
    };
    let receipt =
        execute_run_check(&check, repo.path(), repo.path(), "receipt-test", false).expect("check");
    assert_eq!(receipt.exit_code, 0);
    assert_eq!(receipt.argv, check.argv);
    assert_eq!(receipt.commit.len(), 40);
    assert_eq!(receipt.tree.len(), 40);
    let failed = crate::workflows::CheckDefinition {
        id: "bad".into(),
        argv: vec!["git".into(), "rev-parse".into(), "missing-ref".into()],
        timeout_secs: 10,
    };
    assert_ne!(
        execute_run_check(&failed, repo.path(), repo.path(), "receipt-test", false)
            .expect("failed check receipt")
            .exit_code,
        0
    );
    std::fs::write(repo.path().join("file.txt"), "changed\n").expect("edit");
    assert!(
        execute_run_check(&check, repo.path(), repo.path(), "receipt-test", false)
            .expect_err("dirty worktree")
            .contains("clean")
    );
}

#[cfg(unix)]
#[test]
fn timed_out_pinned_check_stops_its_descendants() {
    assert_check_tree_stops(false);
}

#[cfg(unix)]
#[test]
fn cancelled_pinned_check_stops_descendants_and_fences_late_workers() {
    // catches: cancellation stops the run projection but leaves checks alive,
    // or a worker finishes its Git setup and spawns after cancellation.
    assert_check_tree_stops(true);
}

#[cfg(unix)]
fn assert_check_tree_stops(cancel: bool) {
    let repo = tempfile::tempdir().expect("repo");
    let pid_dir = tempfile::tempdir().expect("pid dir");
    let pid_file = pid_dir.path().join("worker.pid");
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.name", "Workflow Test"],
        vec!["config", "user.email", "workflow@example.test"],
        vec!["commit", "-q", "--allow-empty", "-m", "initial"],
    ] {
        assert!(
            tuic_ipc::process::background_command("git")
                .args(args)
                .current_dir(repo.path())
                .status()
                .expect("git setup")
                .success()
        );
    }
    // A runner that forks a long-lived worker and waits for it, like a
    // test runner with a child pool; killing only the shell leaves the worker.
    let check = crate::workflows::CheckDefinition {
        id: "pool".into(),
        argv: vec![
            "sh".into(),
            "-c".into(),
            format!("sleep 60 & echo $! > {}; wait", pid_file.display()),
        ],
        timeout_secs: if cancel { 60 } else { 1 },
    };
    if cancel {
        let repo_path = repo.path().to_owned();
        let db_path = pid_dir.path().join("runs.sqlite3");
        let worker_check = check.clone();
        let worker_db = db_path.clone();
        let worker = std::thread::spawn(move || {
            execute_run_check(
                &worker_check,
                &repo_path,
                &worker_db,
                "cancelled-run",
                false,
            )
        });
        // Setup is not the behavior deadline; nextest bounds a stuck setup.
        while !pid_file.exists() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        cancel_checks(&db_path, "cancelled-run");
        assert!(
            worker
                .join()
                .expect("check worker")
                .unwrap_err()
                .contains("cancelled")
        );
        assert!(
            execute_run_check(&check, repo.path(), &db_path, "cancelled-run", false)
                .unwrap_err()
                .contains("cancelled")
        );
    } else {
        let receipt = execute_run_check(&check, repo.path(), repo.path(), "receipt-test", false)
            .expect("timed out receipt");
        assert_eq!(receipt.exit_code, -1);
    }
    let worker: libc::pid_t = std::fs::read_to_string(&pid_file)
        .expect("worker pid")
        .trim()
        .parse()
        .expect("pid");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    // SAFETY: signal 0 only probes for existence.
    while unsafe { libc::kill(worker, 0) } == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "descendant {worker} outlived the timed-out check"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

// Catches: a rerun starting while the original attempt's process group survived a TUIC
// kill (the group has its own id), or an unreadable or stale record blocking a rerun
// forever. A live group refuses; a gone group and an absent record both prove it gone.
#[cfg(unix)]
#[test]
fn original_process_gone_refuses_a_surviving_group_and_accepts_a_gone_one() {
    use std::os::unix::process::CommandExt;
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let db = dir.path().join("runs.sqlite3");
    assert_eq!(original_process_gone(&db, "run:script:abc"), Ok(()));
    let mut child = tuic_ipc::process::background_command("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    let record = dir.path().join("runs.processes").join("run_script_abc");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, child.id().to_string()).unwrap();
    let refused = original_process_gone(&db, "run:script:abc").unwrap_err();
    assert!(refused.contains("may still be running"), "{refused}");
    assert!(record.exists(), "a refused proof keeps the record");
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(original_process_gone(&db, "run:script:abc"), Ok(()));
    assert!(!record.exists(), "a proven-gone group drops its record");
    std::fs::write(&record, "not a pid").unwrap();
    assert!(original_process_gone(&db, "run:script:abc").is_err());
}

// Catches: the failing check's reason is lost, output leaks supported secrets,
// or enabling capture changes status/artifact semantics or grows receipts without a bound.
#[cfg(unix)]
#[test]
fn failing_check_reason_is_retained_bounded_and_redacted_without_rerun() {
    let repo = tempfile::tempdir().expect("repo");
    let evidence = tempfile::tempdir().expect("invocation evidence");
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.name", "Workflow Test"],
        vec!["config", "user.email", "workflow@example.test"],
        vec!["commit", "-q", "--allow-empty", "-m", "initial"],
    ] {
        assert!(
            tuic_ipc::process::background_command("git")
                .args(args)
                .current_dir(repo.path())
                .status()
                .expect("git setup")
                .success()
        );
    }
    let commit = git_output(repo.path(), &["rev-parse", "HEAD"]).unwrap();
    let tree = git_output(repo.path(), &["rev-parse", "HEAD^{tree}"]).unwrap();
    let ref_name = git_output(repo.path(), &["symbolic-ref", "HEAD"]).unwrap();
    let invocation = evidence.path().join("invocations");
    let cases = [
        (
            "failed",
            "printf 'check context\\n'; printf 'AssertionError: missing checklist concept finish\\nAPI_TOKEN=fixture-secret-value\\n' >&2; exit 7",
            7,
        ),
        ("passed", "printf 'verified\\n'; printf 'warning\\n' >&2", 0),
        // Output precedes the hang, so the timeout is the behavior bound, not a setup deadline.
        (
            "timeout",
            "printf 'before timeout\\n'; printf 'timeout context\\n' >&2; while :; do sleep 1; done",
            -1,
        ),
        (
            "unicode",
            "i=0; while [ $i -lt 6000 ]; do printf '界'; i=$((i+1)); done; printf 'stderr remains separate\\n' >&2",
            0,
        ),
        // The secret straddles the receipt's 16 KiB bound: redact before truncating.
        (
            "redaction-boundary",
            "head -c 16380 /dev/zero | tr '\\000' x; printf 'ghp_abcdefghijklmnopqrstuvwxyzABCDEFGHIJ\\n'",
            0,
        ),
        // Pipe readers must keep draining after 1 MiB, and must not expose partial secrets.
        (
            "capture-boundary",
            "printf '%s\\n' '-----BEGIN PRIVATE KEY-----'; head -c 1100000 /dev/zero | tr '\\000' x; head -c 1100000 /dev/zero | tr '\\000' y >&2",
            0,
        ),
    ];
    for (index, (id, script, exit)) in cases.into_iter().enumerate() {
        let script_path = evidence.path().join(format!("{id}.sh"));
        std::fs::write(
            &script_path,
            format!("printf 'invoked\\n' >> \"$1\"; {script}"),
        )
        .unwrap();
        let check = crate::workflows::CheckDefinition {
            id: id.into(),
            argv: vec![
                "sh".into(),
                script_path.to_string_lossy().into_owned(),
                invocation.to_string_lossy().into_owned(),
            ],
            timeout_secs: if id == "timeout" { 1 } else { 10 },
        };
        let receipt = execute_run_check(&check, repo.path(), evidence.path(), id, false)
            .unwrap_or_else(|error| panic!("{id}: {error}"));
        assert_eq!(receipt.exit_code, exit, "{id}");
        assert_eq!(
            (&receipt.commit, &receipt.tree, &receipt.ref_name),
            (&commit, &tree, &ref_name),
            "{id}"
        );
        assert_eq!(receipt.argv, check.argv, "{id}");
        assert_eq!(
            std::fs::read_to_string(&invocation)
                .unwrap()
                .lines()
                .count(),
            index + 1,
            "{id}: no diagnostic rerun"
        );
        let diagnostics = receipt.diagnostics.as_ref().expect("captured diagnostics");
        assert!(diagnostics.stdout.len() <= 16_384, "{id}: stdout bound");
        assert!(diagnostics.stderr.len() <= 16_384, "{id}: stderr bound");
        match id {
            "failed" => {
                assert_eq!(diagnostics.stdout, "check context\n");
                assert_eq!(
                    diagnostics.stderr,
                    "AssertionError: missing checklist concept finish\nAPI_TOKEN=[REDACTED]\n"
                );
                assert!(!diagnostics.stdout_truncated && !diagnostics.stderr_truncated);
            }
            "passed" => {
                assert_eq!(diagnostics.stdout, "verified\n");
                assert_eq!(diagnostics.stderr, "warning\n");
                assert!(!diagnostics.stdout_truncated && !diagnostics.stderr_truncated);
            }
            "timeout" => {
                assert_eq!(diagnostics.stdout, "before timeout\n");
                assert_eq!(diagnostics.stderr, "timeout context\n");
            }
            "unicode" => {
                assert_eq!(diagnostics.stdout, "界".repeat(5461));
                assert_eq!(diagnostics.stderr, "stderr remains separate\n");
                assert!(diagnostics.stdout_truncated && !diagnostics.stderr_truncated);
            }
            "redaction-boundary" => {
                assert_eq!(diagnostics.stdout, format!("{}[RED", "x".repeat(16380)));
                assert!(diagnostics.stdout_truncated);
                assert!(!diagnostics.stdout.contains("ghp_"));
            }
            "capture-boundary" => {
                assert_eq!(
                    diagnostics.stdout,
                    "[output omitted: capture limit reached]"
                );
                assert_eq!(
                    diagnostics.stderr,
                    "[output omitted: capture limit reached]"
                );
                assert!(diagnostics.stdout_truncated && diagnostics.stderr_truncated);
            }
            _ => unreachable!(),
        }
        let encoded = serde_json::to_value(&receipt).unwrap();
        assert_eq!(encoded["diagnostics"]["stdout"], diagnostics.stdout);
        assert_eq!(
            encoded["diagnostics"]["stderrTruncated"],
            diagnostics.stderr_truncated
        );
        assert!(!encoded.to_string().contains("fixture-secret-value"));
        assert_eq!(
            serde_json::from_value::<CheckReceipt>(encoded.clone()).unwrap(),
            receipt
        );
        // Existing retained receipts remain readable after upgrading.
        let mut old = encoded;
        old.as_object_mut().unwrap().remove("diagnostics");
        assert!(
            serde_json::from_value::<CheckReceipt>(old)
                .unwrap()
                .diagnostics
                .is_none()
        );
    }
}
