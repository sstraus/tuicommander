//! Real Git boundaries for the shared cleanup policy.
use super::*;
use crate::git_cli::git_cmd;
use tuic_git::test_fixtures::{base_branch_of, setup_test_repo, worktree_with};

// Catches: a sweep inspection taken before an edit overwrites the human Keep taken after it.
#[test]
fn stale_automatic_lease_cannot_replace_a_current_human_keep() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let checkout = worktree_with(repo.path(), "kept-feature", true);
    let (stale, _) = worktree::dirty_fingerprint_at(&checkout).unwrap();
    std::fs::write(checkout.join("new-untracked-file"), "new contents").unwrap();
    let state = crate::state::tests_support::make_test_app_state();
    let repo_path = repo.path().to_str().unwrap();
    let workspace = worktree::resolve_any_workspace(repo.path(), "kept-feature").unwrap();
    let path = workspace.path.as_str();
    assert!(workspace_cleanup_keep_impl(&state, repo_path, "kept-feature", Some(true)).unwrap());

    keep(repo_path, path, Some(&stale), REINSPECT_MS, false).unwrap();

    assert!(is_human_kept(repo_path, path).unwrap());
}

fn merged_archive_candidate(repo: &Path) -> std::path::PathBuf {
    let checkout = worktree_with(repo, "kept-feature", true);
    merge_candidate(repo, "kept-feature", &checkout);
    checkout
}

fn merge_candidate(repo: &Path, branch: &str, checkout: &Path) {
    let admin = git_cmd(checkout)
        .args(["rev-parse", "--absolute-git-dir"])
        .run()
        .unwrap()
        .stdout;
    for file in ["gitdir", "tuic-allocation"] {
        let marker = Path::new(admin.trim()).join(file);
        let handle = match std::fs::OpenOptions::new().write(true).open(marker) {
            Ok(handle) => handle,
            // Domain fixtures use Git's creation-age fallback; only app allocations add this marker.
            Err(error)
                if file == "tuic-allocation" && error.kind() == std::io::ErrorKind::NotFound =>
            {
                continue;
            }
            Err(error) => panic!("open allocation age file {file}: {error}"),
        };
        handle
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::SystemTime::now() - Duration::from_secs(301)),
            )
            .unwrap();
    }
    worktree::guard_recent_allocation(repo, checkout)
        .expect("fixture must pass the real allocation-age gate");
    git_cmd(repo)
        .args(["merge", branch, "--no-edit"])
        .run()
        .unwrap();
}

// Catches: archive ignores a Keep committed by the owner of the Git lock
// while the archive is past preflight and waiting to take that lock.
#[test]
fn automatic_archive_honors_keep_committed_before_it_acquires_git_lock() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let checkout = merged_archive_candidate(repo.path());
    let repo_path = repo.path().to_str().unwrap();
    let workspace = worktree::resolve_any_workspace(repo.path(), "kept-feature").unwrap();
    // SQLite keys are exact strings; use the archive inventory's Git spelling,
    // not the native PathBuf returned by worktree creation on Windows.
    let checkout_path = workspace.path.as_str();
    let (fingerprint, _) = worktree::dirty_fingerprint_at(Path::new(checkout_path)).unwrap();
    let other_repo = setup_test_repo();
    worktree_with(other_repo.path(), "other", false);
    let other_repo_path = other_repo.path().to_str().unwrap();
    let other_policy = crate::state::tests_support::make_test_app_state();
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    // Model an archive script calling a standby with the Git lock held. Drop
    // the lock before asserting so even a blocking regression can terminate.
    std::thread::scope(|scope| {
        let lock = worktree::allocation_guard(repo.path()).unwrap();
        let (done, waiting) = std::sync::mpsc::channel();
        let state = &state;
        scope.spawn(move || {
            let attempts = [true, false].map(|kept| {
                workspace_cleanup_keep_impl(state, repo_path, "kept-feature", Some(kept))
            });
            let _ = done.send(attempts);
        });
        let results = waiting.recv_timeout(Duration::from_secs(30));
        drop(lock);
        for result in results.expect("Keep and reset must not wait for the Git lock") {
            assert_eq!(
                result.unwrap_err(),
                "Worktree operation in progress; retry Keep after it finishes"
            );
        }
    });
    assert!(!is_kept(repo_path, checkout_path).unwrap());
    let lock = worktree::allocation_guard(repo.path()).unwrap();
    let (ready, waiting) = std::sync::mpsc::channel();
    let archive = || {
        worktree::finalize_merged_worktree_impl_with_confirmation(
            &state,
            repo_path.to_owned(),
            "kept-feature".into(),
            worktree::ARCHIVE_AND_DROP_BRANCH.into(),
            false,
            None,
        )
    };
    std::thread::scope(|scope| {
        let pending = scope.spawn(|| {
            worktree::BEFORE_AUTOMATIC_ARCHIVE.with(|hook| hook.set(Some(ready)));
            archive()
        });
        let preflight = waiting.recv_timeout(Duration::from_secs(30));
        // A second repository must not wait behind this archive's Git-lock wait.
        let (other_done, other_waiting) = std::sync::mpsc::channel();
        scope.spawn(move || {
            let result =
                workspace_cleanup_keep_impl(&other_policy, other_repo_path, "other", Some(true));
            let _ = other_done.send(result);
        });
        let other_kept = other_waiting.recv_timeout(Duration::from_secs(30));
        // A separate process has its own policy lock. This handle owns the
        // real Git lock and commits the same durable Keep row.
        let kept = write_keep(repo_path, checkout_path, Some(&fingerprint), KEEP_MS, true);
        drop(lock);
        preflight.expect("archive must reach the Git lock boundary");
        assert!(
            other_kept
                .expect("unrelated Keep must not wait for archive")
                .unwrap()
        );
        kept.unwrap();
        let error = pending
            .join()
            .unwrap()
            .err()
            .expect("Keep must refuse archive");
        assert_eq!(error, "Worktree kept by the shared cleanup policy");
        assert!(
            checkout.is_dir(),
            "a refused archive must not move the checkout"
        );
    });
    assert!(!workspace_cleanup_keep_impl(&state, repo_path, "kept-feature", Some(false)).unwrap());
    assert_eq!(archive().unwrap().action, "archived");
    assert!(
        !checkout.exists(),
        "reset must permit archiving the same checkout"
    );
}

// Catches: a pending Keep writes an unconditional lease after the original
// checkout moves, or protects a new checkout subsequently created at its path.
#[test]
fn pending_keep_rejects_moved_and_replaced_checkout() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let repo_path = repo.path().to_str().unwrap();
    let checkout = worktree_with(repo.path(), "kept-feature", false);
    let workspace = worktree::resolve_any_workspace(repo.path(), "kept-feature").unwrap();
    let intended = KeepCheckout::new(workspace.path).unwrap();
    let moved = checkout.with_file_name("moved-checkout");
    {
        let _allocation = worktree::allocation_guard(repo.path()).unwrap();
        git_cmd(repo.path())
            .args(["worktree", "move", &intended.path, moved.to_str().unwrap()])
            .run()
            .unwrap();
    }
    let changed = "Checkout changed or moved; refresh before changing Keep";
    assert_eq!(
        intended.set(repo_path, "kept-feature", true).unwrap_err(),
        changed
    );
    assert!(!is_kept(repo_path, &intended.path).unwrap());
    git_cmd(&moved)
        .args(["checkout", "--detach"])
        .run()
        .unwrap();
    git_cmd(repo.path())
        .args(["worktree", "add", &intended.path, "kept-feature"])
        .run()
        .unwrap();
    assert_eq!(
        intended.set(repo_path, "kept-feature", true).unwrap_err(),
        changed
    );
    assert!(!is_kept(repo_path, &intended.path).unwrap());
}

// Catches: a client-local Keep allows the backend archive clock or another view
// to remove the same checkout after refresh or daemon-state reconstruction.
#[test]
fn keep_survives_refresh_and_archive_tick_in_every_view() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let checkout = merged_archive_candidate(repo.path());
    let repo_path = repo.path().to_string_lossy().into_owned();
    let mut settings = crate::config::RepoSettingsMap::default();
    settings.repos.insert(
        repo_path.clone(),
        crate::config::RepoSettingsEntry {
            path: repo_path.clone(),
            auto_archive_merged: Some(true),
            ..Default::default()
        },
    );
    crate::config::save_repo_settings(Default::default(), settings).unwrap();
    let first = Arc::new(crate::state::tests_support::make_test_app_state());
    assert!(workspace_cleanup_keep_impl(&first, &repo_path, "kept-feature", Some(true)).unwrap());
    let second = Arc::new(crate::state::tests_support::make_test_app_state());
    archive_tick(&second, &repo_path).unwrap();
    assert!(
        checkout.exists(),
        "a backend tick removed a client-kept checkout"
    );
    assert!(workspace_cleanup_keep_impl(&second, &repo_path, "kept-feature", None).unwrap());
    assert!(guard_automatic_delete(&repo_path, "kept-feature").is_err());
    let refresh = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(crate::git::get_repo_structure_impl(
            &second,
            repo_path.clone(),
        ))
        .unwrap();
    let refresh = serde_json::to_value(refresh).unwrap();
    assert_eq!(refresh["cleanup_keeps"]["kept-feature"], true);
    assert!(refresh["worktree_paths"]["kept-feature"].is_object());
    assert!(
        worktree::finalize_merged_worktree_impl_with_confirmation(
            &second,
            repo_path.clone(),
            "kept-feature".into(),
            worktree::ARCHIVE_AND_DROP_BRANCH.into(),
            false,
            None
        )
        .is_err()
    );
    // Prove the tick is enabled, rather than passing because the sweep did nothing.
    workspace_cleanup_keep_impl(&second, &repo_path, "kept-feature", Some(false)).unwrap();
    archive_tick(&second, &repo_path).unwrap();
    assert!(
        !checkout.exists(),
        "reset must make a merged checkout eligible again"
    );
}

// Catches: a real archive hook refusal disappearing from the lifecycle read,
// leaking into the durable Keep table, or being retried on every tick.
#[test]
fn automatic_archive_projects_a_transient_refusal_without_persisting_it() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let checkout = merged_archive_candidate(repo.path());
    let repo_path = repo.path().to_str().unwrap();
    let mut settings = crate::config::RepoSettingsMap::default();
    settings.repos.insert(
        repo_path.to_owned(),
        crate::config::RepoSettingsEntry {
            path: repo_path.to_owned(),
            auto_archive_merged: Some(true),
            archive_script: Some("exit 23".into()),
            ..Default::default()
        },
    );
    crate::config::save_repo_settings(Default::default(), settings.clone()).unwrap();
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let id = "kept-feature";
    assert!(
        worktree::workspace_lifecycle_for_client(&state, repo.path(), id)
            .cleanup_decision
            .eligible
    );
    archive_tick(&state, repo_path).unwrap();
    assert!(checkout.exists());
    let displayed =
        worktree::workspace_lifecycle_for_client(&state, repo.path(), id).cleanup_decision;
    assert_eq!(displayed.reason, "archive-refused");
    let structure = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(crate::git::get_repo_structure_impl(
            &state,
            repo_path.to_owned(),
        ))
        .unwrap();
    let sidebar = serde_json::to_value(structure).unwrap();
    assert_eq!(sidebar["archive_refusals"][id], displayed.detail);
    assert_eq!(sidebar["cleanup_keeps"][id], false);
    assert!(
        displayed.detail.contains("Archive script failed"),
        "{}",
        displayed.detail
    );
    let rows: i64 = connection()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM worktree_cleanup_keeps", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, 0);

    // Keep auto-archive enabled, but let the next actual attempt succeed.
    let mut fixed = settings.clone();
    fixed.repos.get_mut(repo_path).unwrap().archive_script = None;
    crate::config::save_repo_settings(settings, fixed).unwrap();
    archive_tick(&state, repo_path).unwrap();
    assert!(checkout.exists(), "same scheduler honors transient backoff");
    let fresh = Arc::new(crate::state::tests_support::make_test_app_state());
    assert!(
        worktree::workspace_lifecycle_for_client(&fresh, repo.path(), id)
            .cleanup_decision
            .eligible
    );
    archive_tick(&fresh, repo_path).unwrap();
    assert!(
        !checkout.exists(),
        "fresh scheduler must not inherit the hold"
    );
}

// Catches: expiry, fingerprint invalidation or a temporary auto hold silently
// replacing a human Keep instead of all clients reading the same durable row.
#[test]
fn changed_or_expired_checkout_releases_only_its_own_keep() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let one = worktree_with(repo.path(), "one", false);
    worktree_with(repo.path(), "two", false);
    let repo_path = repo.path().to_string_lossy().into_owned();
    let paths = ["one", "two"].map(|id| {
        let workspace = worktree::resolve_any_workspace(repo.path(), id).unwrap();
        let checkout = KeepCheckout::new(workspace.path).unwrap();
        checkout.set(&repo_path, id, true).unwrap();
        checkout.path
    });
    let fingerprint = worktree::dirty_fingerprint_at(&one).unwrap().0;
    keep(
        &repo_path,
        &paths[0],
        Some(&fingerprint),
        REINSPECT_MS,
        false,
    )
    .unwrap();
    assert!(is_human_kept(&repo_path, &paths[0]).unwrap());
    std::fs::write(one.join("changed.txt"), "new work").unwrap();
    assert!(!is_kept(&repo_path, &paths[0]).unwrap());
    assert!(is_kept(&repo_path, &paths[1]).unwrap());
    connection()
        .unwrap()
        .execute("UPDATE worktree_cleanup_keeps SET expires_ms = 0", [])
        .unwrap();
    assert!(!is_kept(&repo_path, &paths[1]).unwrap());
}

// Catches: expiry, or an unconditional Keep, holding the archive/allocation
// lock across a Git status and submodule scan that cannot affect the result.
#[test]
fn expired_and_unconditional_leases_skip_git_fingerprinting() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let repo_path = repo.path().to_str().unwrap();
    let path = repo_path;
    let fingerprint = worktree::dirty_fingerprint_at(repo.path()).unwrap().0;
    for (fingerprint, expired, kept, scanned) in [
        (None, false, true, false),
        (Some(fingerprint.as_str()), true, false, false),
        (Some(fingerprint.as_str()), false, true, true),
    ] {
        keep(repo_path, path, fingerprint, KEEP_MS, true).unwrap();
        if expired {
            connection()
                .unwrap()
                .execute("UPDATE worktree_cleanup_keeps SET expires_ms = 0", [])
                .unwrap();
        }
        worktree::take_lifecycle_timings();
        assert_eq!(is_kept(repo_path, path).unwrap(), kept);
        assert_eq!(
            !worktree::take_lifecycle_timings().is_empty(),
            scanned,
            "fingerprint={fingerprint:?}, expired={expired}"
        );
    }
}

// Catches: a former caller bypasses the common sequence, or local deletion
// cascades into removing an explicitly unchecked worktree step.
#[test]
fn post_merge_cleanup_preserves_unchecked_worktree_and_reports_each_step() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    // Unchanged fingerprints need no second write. A checkout hook that changes
    // the fingerprint must be reflected in the durable Keep.
    connection()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER reject_second_keep BEFORE UPDATE ON worktree_cleanup_keeps
             WHEN OLD.fingerprint IS NEW.fingerprint
             BEGIN SELECT RAISE(FAIL, 'second Keep write refused'); END;",
        )
        .unwrap();
    for source in ["app", "pr-detail", "sidebar"] {
        let repo = setup_test_repo();
        let checkout = worktree_with(repo.path(), source, true);
        git_cmd(repo.path())
            .args(["merge", source, "--no-edit"])
            .run()
            .unwrap();
        #[cfg(unix)]
        let with_hook = source == "sidebar";
        #[cfg(unix)]
        if with_hook {
            use std::os::unix::fs::PermissionsExt;
            let hooks = repo.path().join(".git/hooks");
            std::fs::create_dir_all(&hooks).unwrap();
            git_cmd(repo.path())
                .args(["config", "core.hooksPath", hooks.to_str().unwrap()])
                .run()
                .unwrap();
            let hook = hooks.join("post-checkout");
            std::fs::write(
                &hook,
                "#!/bin/sh\nprintf generated > generated-by-checkout\n",
            )
            .unwrap();
            std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let repo_path = repo.path().to_str().unwrap();
        let workspace = worktree::resolve_any_workspace(repo.path(), source).unwrap();
        let reports = post_merge_cleanup_impl(
            &state,
            CleanupRequest {
                repo_path: repo_path.into(),
                workspace_id: source.into(),
                branch_name: source.into(),
                base_branch: base_branch_of(repo.path()),
                steps: vec![CleanupStep::Switch, CleanupStep::DeleteLocal],
                keep_worktree: true,
                is_cross_repository: false,
                worktree_action: None,
                worktree_dirty: false,
                worktree_fingerprint: None,
                unstash: false,
            },
        )
        .unwrap();
        assert_eq!(
            reports.iter().map(|report| &report.id).collect::<Vec<_>>(),
            [&CleanupStep::Switch, &CleanupStep::DeleteLocal],
            "{source}"
        );
        assert!(
            reports.iter().all(|report| report.error.is_none()),
            "{source}: {reports:?}"
        );
        assert!(
            checkout.join("work.txt").is_file(),
            "{source}: the unchecked worktree was removed"
        );
        #[cfg(unix)]
        if with_hook {
            assert!(checkout.join("generated-by-checkout").is_file());
        }
        assert!(is_human_kept(repo_path, &workspace.path).unwrap());
        assert!(
            git_cmd(repo.path())
                .args(["show-ref", "--verify", &format!("refs/heads/{source}")])
                .run()
                .is_err()
        );
        assert!(
            git_cmd(&checkout)
                .args(["symbolic-ref", "-q", "HEAD"])
                .run()
                .is_err()
        );
    }
}

// Catches: a failed first step still deletes the local branch, or a fork PR
// attempts to delete a same-named branch from the base repository's origin.
#[test]
fn post_merge_cleanup_stops_before_later_mutations_and_skips_fork_remote_delete() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let checkout = worktree_with(repo.path(), "still-here", true);
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let request = |steps, is_cross_repository| CleanupRequest {
        repo_path: repo.path().to_string_lossy().into_owned(),
        workspace_id: "still-here".into(),
        branch_name: "still-here".into(),
        base_branch: "missing-base".into(),
        steps,
        keep_worktree: false,
        is_cross_repository,
        worktree_action: None,
        worktree_dirty: false,
        worktree_fingerprint: None,
        unstash: false,
    };
    let reports = post_merge_cleanup_impl(
        &state,
        request(vec![CleanupStep::Switch, CleanupStep::DeleteLocal], false),
    )
    .unwrap();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].error.is_some());
    assert!(checkout.join("work.txt").is_file());
    assert!(
        post_merge_cleanup_impl(&state, request(vec![CleanupStep::DeleteRemote], true))
            .unwrap()
            .is_empty()
    );
}

/// Contract: a merged worktree that waits for its creator session costs nothing while
/// nothing changes, and goes as soon as the creator exits.
/// Catches: the storm of 2026-12-29 (3957), where each refusal made every worktree of
/// the repository be inspected again.
#[test]
fn a_wait_for_the_creator_session_starts_no_git_in_the_checkouts() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let count = 2;
    let merged: Vec<_> = (0..count)
        .map(|n| worktree_with(repo.path(), &format!("merged-{n}"), true))
        .collect();
    let active = worktree_with(repo.path(), "active", true);
    std::fs::write(active.join("active.txt"), "own work").unwrap();
    git_cmd(&active).args(["add", "."]).run().unwrap();
    git_cmd(&active)
        .args(["commit", "-m", "feat: own work"])
        .run()
        .unwrap();
    for (n, checkout) in merged.iter().enumerate() {
        merge_candidate(repo.path(), &format!("merged-{n}"), checkout);
        let admin = tuic_git::git::resolve_git_dir(checkout).unwrap();
        std::fs::write(admin.join("tuic-creator-session.json"), "\"creator\"").unwrap();
    }
    let repo_path = repo.path().to_str().unwrap();
    let mut settings = crate::config::RepoSettingsMap::default();
    settings.repos.insert(
        repo_path.to_owned(),
        crate::config::RepoSettingsEntry {
            path: repo_path.to_owned(),
            auto_archive_merged: Some(true),
            ..Default::default()
        },
    );
    crate::config::save_repo_settings(Default::default(), settings).unwrap();
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    crate::state::tests_support::insert_dummy_session(&state, "creator");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let main_checkout = repo.path().canonicalize_verbatim().unwrap();
    let paths: Vec<_> = worktree::get_worktree_paths(repo_path.to_owned())
        .unwrap()
        .into_values()
        .filter(|workspace| {
            Path::new(&workspace.path).canonicalize_verbatim().unwrap() != main_checkout
        })
        .map(|workspace| std::path::PathBuf::from(workspace.path))
        .collect();
    assert_eq!(paths.len(), count + 1);
    let mut events = state.event_bus.subscribe();
    let mut step = |run: &dyn Fn()| {
        let forks = || -> usize { paths.iter().map(|p| crate::git_cli::git_cmd_forks(p)).sum() };
        let before = forks();
        run();
        let after = forks();
        let mut changes = 0;
        while let Ok(event) = events.try_recv() {
            changes += usize::from(matches!(event, crate::state::AppEvent::RepoChanged { .. }));
        }
        (after - before, changes)
    };
    let tick = || archive_tick(&state, repo_path).unwrap();
    let sidebar = || {
        state.invalidate_repo_caches_from_watch(repo_path);
        let structure = runtime
            .block_on(crate::git::get_repo_structure_impl(
                &state,
                repo_path.to_owned(),
            ))
            .unwrap();
        let shown = serde_json::to_value(structure).unwrap();
        for n in 0..count {
            assert_eq!(
                shown["archive_refusals"][format!("merged-{n}")],
                "Automatic cleanup waits for creator session creator to exit"
            );
        }
        assert_eq!(shown["archive_refusals"]["active"], serde_json::Value::Null);
    };
    assert_eq!(step(&tick), (0, 1), "one change for all new waits");
    assert_eq!(step(&tick), (0, 0), "an unchanged wait");
    assert_eq!(step(&sidebar), (0, 0), "a refresh of the sidebar");
    assert!(merged.iter().all(|checkout| checkout.exists()));

    state.session_maps.sessions.remove("creator");
    tick();
    assert!(
        merged.iter().all(|checkout| !checkout.exists()),
        "the creator exited"
    );
    assert!(active.exists());
}

/// Contract: an idle repository starts fewer than 10 git processes per minute, whatever
/// the number of its worktrees, and a change in one worktree is read there only.
/// Catches: every cause of the idle storm seen three times (2098, 2099, 3957).
#[test]
fn an_idle_repository_with_100_worktrees_starts_almost_no_git() {
    const MERGED: usize = 10;
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let module = setup_test_repo();
    let holder = setup_test_repo();
    let repo = holder.path().canonicalize_verbatim().unwrap();
    let git = |args: &[&str]| git_cmd(&repo).args(args).run().unwrap();
    let source = module.path().to_str().unwrap();
    let allow = "protocol.file.allow=always";
    git(&["-c", allow, "submodule", "add", source, "plugins"]);
    git(&["commit", "-m", "chore: add the submodule"]);
    let merged: Vec<_> = (0..MERGED)
        .map(|n| worktree_with(&repo, &format!("merged-{n}"), true))
        .collect();
    for n in MERGED..100 {
        let (branch, path) = (format!("open-{n}"), format!("worktrees/open-{n}"));
        git(&["worktree", "add", "-b", &branch, &path]);
    }
    for (n, checkout) in merged.iter().enumerate() {
        merge_candidate(&repo, &format!("merged-{n}"), checkout);
        // Half wait for a live creator, half are merged but not clean.
        if n % 2 == 0 {
            let admin = tuic_git::git::resolve_git_dir(checkout).unwrap();
            std::fs::write(admin.join("tuic-creator-session.json"), "\"creator\"").unwrap();
        } else {
            std::fs::write(checkout.join("left.txt"), "left over").unwrap();
        }
    }
    let repo_path = repo.to_str().unwrap();
    let mut settings = crate::config::RepoSettingsMap::default();
    settings.repos.insert(
        repo_path.to_owned(),
        crate::config::RepoSettingsEntry {
            path: repo_path.to_owned(),
            auto_archive_merged: Some(true),
            ..Default::default()
        },
    );
    crate::config::save_repo_settings(Default::default(), settings).unwrap();
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    crate::state::tests_support::insert_dummy_session(&state, "creator");
    let paths: Vec<_> = worktree::get_worktree_paths(repo_path.to_owned())
        .unwrap()
        .into_values()
        .map(|workspace| std::path::PathBuf::from(workspace.path))
        .collect();
    assert_eq!(paths.len(), 101, "100 worktrees and the main checkout");
    let cache = &crate::monitoring_status::CACHE;
    for path in &paths {
        cache.set_watching(&repo, path, true);
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let clock = || {
        archive_tick(&state, repo_path).unwrap();
        worktree::sweep_archive_retention_impl(&state, repo_path).unwrap();
    };
    let refresh = || {
        state.invalidate_repo_caches_from_watch(repo_path);
        let summary = crate::git::get_repo_summary_impl(&state, repo_path.to_owned());
        serde_json::to_value(runtime.block_on(summary).unwrap()).unwrap()
    };
    let starts = |run: &dyn Fn()| -> Vec<(std::path::PathBuf, usize)> {
        let forks = || paths.iter().map(|path| crate::git_cli::git_cmd_forks(path));
        let before: Vec<_> = forks().collect();
        run();
        let changed = paths.iter().cloned().zip(forks().zip(before));
        changed
            .map(|(path, (after, before))| (path, after - before))
            .filter(|(_, count)| *count > 0)
            .collect()
    };
    let total = |starts: &[(std::path::PathBuf, usize)]| starts.iter().map(|s| s.1).sum::<usize>();
    clock();
    refresh();

    let minute = starts(&clock);
    let read = starts(&|| drop(refresh()));
    assert!(total(&minute) + total(&read) < 10, "{minute:?} {read:?}");

    let target = repo.join("worktrees/open-50");
    let edited = paths
        .iter()
        .find(|path| path.canonicalize_verbatim().unwrap() == target)
        .unwrap()
        .clone();
    std::fs::write(edited.join("new.txt"), "new").unwrap();
    let event = notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::File));
    cache.event(&repo, &event.add_path(edited.join("new.txt")));
    let after_edit = starts(&|| {
        let shown = refresh();
        assert_eq!(shown["workspace_statuses"]["open-50"]["dirty_files"], 1);
        assert_eq!(shown["workspace_statuses"]["open-51"]["dirty_files"], 0);
    });
    assert!(after_edit.iter().any(|(path, _)| *path == edited));
    assert!(total(&after_edit) < 10, "{after_edit:?}");
}
