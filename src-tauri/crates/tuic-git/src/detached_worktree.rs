//! Actions on a linked checkout that has no branch (a detached HEAD).
//!
//! Such a checkout has no workspace identity, so the branch-workspace removal
//! path cannot reach it. The path must be a current detached checkout of the
//! repository, so a crafted path cannot reach another folder.

use crate::git::validate_branch_name;
use crate::git_cli::git_cmd;
use crate::worktree::{DetachedWorktree, get_worktree_inventory_raw};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tuic_core::path_spelling::portable_spelling;
#[cfg(test)]
use tuic_ipc::paths::CanonicalPath as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetachedWorktreeAction {
    /// Create `branch` at the checkout's commit and check it out there.
    Reattach,
    /// Remove the checkout. With `branch`, first save its commit in that branch.
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum DetachedWorktreeOutcome {
    Reattached,
    Removed,
    /// Nothing was removed: no branch, remote branch or tag contains `head`, so
    /// removal would leave the commit reachable only through the reflog.
    HeadNotOnAnyRef {
        head: String,
    },
}

pub fn resolve_detached_worktree(
    repo_path: &str,
    worktree_path: &str,
    action: DetachedWorktreeAction,
    branch: Option<&str>,
    allow_unreferenced_head: bool,
) -> Result<DetachedWorktreeOutcome, String> {
    let checkout = find_detached(repo_path, worktree_path)?;
    let repo = Path::new(repo_path);
    if let Some(name) = branch {
        validate_branch_name(name)?;
    }
    match action {
        DetachedWorktreeAction::Reattach => {
            let name = branch.ok_or("A branch name is required to reattach")?;
            git_cmd(Path::new(&checkout.path))
                .args(["checkout", "-b", name])
                .run()
                .map_err(|e| format!("git checkout -b failed: {e}"))?;
            Ok(DetachedWorktreeOutcome::Reattached)
        }
        DetachedWorktreeAction::Remove => {
            if let Some(name) = branch {
                git_cmd(repo)
                    .args(["branch", name, &checkout.head])
                    .run()
                    .map_err(|e| format!("git branch failed: {e}"))?;
            } else if !allow_unreferenced_head && !head_on_any_ref(repo, &checkout.head)? {
                return Ok(DetachedWorktreeOutcome::HeadNotOnAnyRef {
                    head: checkout.head,
                });
            }
            // No force: Git refuses a checkout with modified or untracked files.
            git_cmd(repo)
                .args(["worktree", "remove", "--", &checkout.path])
                .run()
                .map_err(|e| format!("Git refused removal: {e}"))?;
            Ok(DetachedWorktreeOutcome::Removed)
        }
    }
}

fn find_detached(repo_path: &str, worktree_path: &str) -> Result<DetachedWorktree, String> {
    let wanted = portable_spelling(worktree_path);
    get_worktree_inventory_raw(repo_path, None)?
        .detached_worktrees
        .into_iter()
        .find(|d| portable_spelling(&d.path) == wanted)
        .ok_or_else(|| format!("'{worktree_path}' is not a detached checkout of '{repo_path}'"))
}

fn head_on_any_ref(repo: &Path, head: &str) -> Result<bool, String> {
    let out = git_cmd(repo)
        .args([
            "for-each-ref",
            "--count=1",
            "--format=%(refname)",
            "--contains",
            head,
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ])
        .run()
        .map_err(|e| format!("git for-each-ref failed: {e}"))?;
    Ok(!out.stdout.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::setup_test_repo_at;
    use std::fs;
    use std::path::PathBuf;
    use tempfile::TempDir;

    struct Fixture {
        // Field order is drop order: the repo goes before the folder holding it.
        _repo: TempDir,
        _outer: TempDir,
        repo: PathBuf,
        outer: PathBuf,
    }

    /// A repository with room beside it for linked checkouts.
    fn fixture() -> Fixture {
        let outer = TempDir::new().unwrap();
        // Git's own spelling: on Windows `canonicalize` is a `\\?\` path, which
        // `git worktree add` cannot create directories under.
        let outer_path = PathBuf::from(tuic_core::path_spelling::portable_spelling(
            &outer.path().canonical_path().unwrap().to_string_lossy(),
        ));
        let repo = setup_test_repo_at(TempDir::new_in(&outer_path).unwrap());
        Fixture {
            repo: repo.path().to_path_buf(),
            outer: outer_path,
            _repo: repo,
            _outer: outer,
        }
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        git_cmd(dir)
            .args(args)
            .run()
            .expect("git")
            .stdout
            .trim()
            .to_string()
    }

    fn detached(f: &Fixture, name: &str) -> PathBuf {
        let path = f.outer.join(name);
        git(
            &f.repo,
            &[
                "worktree",
                "add",
                "--detach",
                &path.to_string_lossy(),
                "HEAD",
            ],
        );
        path
    }

    /// A detached checkout holding one commit that no ref contains.
    fn detached_with_unreferenced_commit(f: &Fixture, name: &str) -> (PathBuf, String) {
        let path = detached(f, name);
        fs::write(path.join("merge.txt"), "integration result").unwrap();
        git(&path, &["add", "."]);
        git(&path, &["commit", "-m", "integration"]);
        let head = git(&path, &["rev-parse", "HEAD"]);
        (path, head)
    }

    fn run(
        f: &Fixture,
        path: &Path,
        action: DetachedWorktreeAction,
        branch: Option<&str>,
        allow: bool,
    ) -> Result<DetachedWorktreeOutcome, String> {
        resolve_detached_worktree(
            &f.repo.to_string_lossy(),
            &path.to_string_lossy(),
            action,
            branch,
            allow,
        )
    }

    fn inventory(f: &Fixture) -> crate::worktree::WorktreeInventory {
        get_worktree_inventory_raw(&f.repo.to_string_lossy(), None).unwrap()
    }

    // Catches: a removal that silently drops the only copy of a commit.
    #[test]
    fn removal_refuses_a_commit_on_no_ref_until_saved_in_a_branch() {
        let f = fixture();
        let (path, head) = detached_with_unreferenced_commit(&f, "integ");

        let refused = run(&f, &path, DetachedWorktreeAction::Remove, None, false).unwrap();
        assert_eq!(
            refused,
            DetachedWorktreeOutcome::HeadNotOnAnyRef { head: head.clone() }
        );
        assert!(path.exists(), "nothing is removed before confirmation");

        let removed = run(
            &f,
            &path,
            DetachedWorktreeAction::Remove,
            Some("saved-integ"),
            false,
        );
        assert_eq!(removed, Ok(DetachedWorktreeOutcome::Removed));
        assert!(!path.exists());
        assert_eq!(git(&f.repo, &["rev-parse", "saved-integ"]), head);
        assert_eq!(
            inventory(&f).detached_worktrees,
            Vec::<DetachedWorktree>::new()
        );
    }

    // Catches: a removal that asks about a commit a branch already holds, or that
    // ignores the explicit "remove anyway" choice.
    #[test]
    fn removal_proceeds_when_the_commit_is_on_a_branch_or_explicitly_allowed() {
        let f = fixture();
        let referenced = detached(&f, "referenced");
        let (unreferenced, _) = detached_with_unreferenced_commit(&f, "unreferenced");

        for (path, allow) in [(&referenced, false), (&unreferenced, true)] {
            let outcome = run(&f, path, DetachedWorktreeAction::Remove, None, allow);
            assert_eq!(outcome, Ok(DetachedWorktreeOutcome::Removed));
            assert!(!path.exists());
        }
    }

    // Catches: a checkout with uncommitted work deleted by the removal.
    #[test]
    fn removal_keeps_a_checkout_with_uncommitted_files() {
        let f = fixture();
        let path = detached(&f, "dirty");
        fs::write(path.join("scratch.txt"), "unsaved").unwrap();

        assert!(run(&f, &path, DetachedWorktreeAction::Remove, None, true).is_err());
        assert!(path.join("scratch.txt").exists());
    }

    // Catches: reattach that leaves the checkout detached, and a path that is not
    // a detached checkout (the main checkout) reaching the action.
    #[test]
    fn reattach_turns_the_checkout_into_a_branch_workspace_and_rejects_other_paths() {
        let f = fixture();
        let (path, head) = detached_with_unreferenced_commit(&f, "integ");

        assert!(run(&f, &f.repo, DetachedWorktreeAction::Remove, None, true).is_err());
        assert!(f.repo.exists());

        let outcome = run(
            &f,
            &path,
            DetachedWorktreeAction::Reattach,
            Some("integ"),
            false,
        );
        assert_eq!(outcome, Ok(DetachedWorktreeOutcome::Reattached));
        assert_eq!(git(&path, &["symbolic-ref", "--short", "HEAD"]), "integ");
        assert_eq!(git(&f.repo, &["rev-parse", "integ"]), head);
        let inv = inventory(&f);
        assert_eq!(inv.detached_worktrees, Vec::<DetachedWorktree>::new());
        assert!(inv.worktree_paths.contains_key("integ"));
    }
}
