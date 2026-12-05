//! Removing a checkout while keeping its branch when integration is unproven.

use super::*;
use std::fs;
use tuic_git::test_fixtures::{setup_test_repo, worktree_with};

// Catches: a clean, session-free checkout squash-merged with review edits (no
// patch or PR proof) keeps Delete off with no other way out, and the dialog
// claims its commits would be lost although keeping the branch loses nothing.
#[test]
fn archive_checklist_removes_folder_keeping_branch_after_edited_squash() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let repo = setup_test_repo();
    let worktree = worktree_with(repo.path(), "squash-edited", false);
    for name in ["one.txt", "two.txt"] {
        fs::write(worktree.join(name), name).unwrap();
        git_cmd(&worktree).args(["add", name]).run().unwrap();
        git_cmd(&worktree)
            .args(["commit", "-m", name])
            .run()
            .unwrap();
    }
    // The squash landed with review edits, so no content proof matches.
    for (name, content) in [("one.txt", "one, edited in review"), ("two.txt", "two.txt")] {
        fs::write(repo.path().join(name), content).unwrap();
    }
    git_cmd(repo.path()).args(["add", "."]).run().unwrap();
    git_cmd(repo.path())
        .args(["commit", "-m", "feat: squash squash-edited with edits"])
        .run()
        .unwrap();
    let tip = git_cmd(repo.path())
        .args(["rev-parse", "refs/heads/squash-edited"])
        .run()
        .unwrap()
        .stdout;
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let repo_path = repo.path().to_string_lossy().into_owned();
    let remove = |delete_branch: bool| {
        remove_worktree_with_presence_confirmation(
            &state,
            &repo_path,
            "squash-edited",
            delete_branch,
            None,
            false,
            false,
            None,
            false,
            true,
        )
    };

    // Uncommitted work still blocks the folder removal.
    fs::write(worktree.join("draft.txt"), "draft").unwrap();
    let dirty = inspect_worktree_removal(&state, repo.path(), "squash-edited");
    assert!(
        !dirty.archive_checklist.can_remove_keeping_branch,
        "{dirty:?}"
    );
    assert!(remove(false).is_err(), "removed a checkout holding a draft");
    assert!(worktree.join("draft.txt").exists());
    fs::remove_file(worktree.join("draft.txt")).unwrap();

    let preview = inspect_worktree_removal(&state, repo.path(), "squash-edited");
    let checklist = &preview.archive_checklist;
    assert!(!checklist.can_delete, "{preview:?}");
    assert!(checklist.can_remove_keeping_branch, "{preview:?}");
    assert_eq!(
        checklist.remove_explanation,
        "removes the folder only. The local branch squash-edited and its 2 commits are kept, so nothing is lost."
    );
    assert!(
        !checklist.delete_explanation.contains("lose"),
        "{}",
        checklist.delete_explanation
    );
    assert!(
        remove(true).is_err(),
        "deleted an unproven branch without integration proof"
    );
    remove(false).unwrap();
    assert!(!worktree.exists());
    assert_eq!(
        git_cmd(repo.path())
            .args(["rev-parse", "refs/heads/squash-edited"])
            .run()
            .unwrap()
            .stdout,
        tip,
        "the branch keeps every commit"
    );
}
