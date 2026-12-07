//! Real Git boundaries for the shared cleanup policy.
use super::*;
use crate::git_cli::git_cmd;
use tuic_git::test_fixtures::{base_branch_of, setup_test_repo, worktree_with};

// Catches: a client-local Keep allows the backend archive clock or another view
// to remove the same checkout after refresh or daemon-state reconstruction.
#[test]
fn keep_survives_refresh_and_archive_tick_in_every_view() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let checkout = worktree_with(repo.path(), "kept-feature", true);
    let admin = git_cmd(&checkout)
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
    worktree::guard_recent_allocation(repo.path(), &checkout)
        .expect("fixture must pass the real allocation-age gate");
    git_cmd(repo.path())
        .args(["merge", "kept-feature", "--no-edit"])
        .run()
        .unwrap();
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

// Catches: expiry, fingerprint invalidation or a temporary auto hold silently
// replacing a human Keep instead of all clients reading the same durable row.
#[test]
fn changed_or_expired_checkout_releases_only_its_own_keep() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let one = worktree_with(repo.path(), "one", false);
    let two = worktree_with(repo.path(), "two", false);
    let repo_path = repo.path().to_string_lossy().into_owned();
    let paths = [
        one.to_string_lossy().into_owned(),
        two.to_string_lossy().into_owned(),
    ];
    keep_pending(&repo_path, &paths).unwrap();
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

// Catches: a former caller bypasses the common sequence, or local deletion
// cascades into removing an explicitly unchecked worktree step.
#[test]
fn post_merge_cleanup_preserves_unchecked_worktree_and_reports_each_step() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    for source in ["app", "pr-detail", "sidebar"] {
        let repo = setup_test_repo();
        let checkout = worktree_with(repo.path(), source, true);
        git_cmd(repo.path())
            .args(["merge", source, "--no-edit"])
            .run()
            .unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let reports = post_merge_cleanup_impl(
            &state,
            CleanupRequest {
                repo_path: repo.path().to_string_lossy().into_owned(),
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
