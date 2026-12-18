//! The explicit "Remove archived worktrees" action.
//!
//! Lists every checkout parked in `__archived/` with its size and Git status,
//! then removes the confirmed ones while keeping every branch and archive ref.
//! Ignored files do not block removal. The listing names the ones that are not
//! regenerable build output (`.env.local`, a local database), so the user sees
//! them before the confirmation, and names unmodified copy-on-write clones and
//! files identical to the main checkout apart, because they hold no data of
//! their own. Tracked or untracked changes, locks, live
//! sessions, hidden index flags and detached commits on no ref block removal.

use crate::cow_shared::OwnData;
use crate::git_cli::git_cmd;
use crate::worktree::{
    allocation_guard, detached_head_has_durable_ref, ignored_own_data, is_archived_checkout,
    main_checkout, non_build_ignored_paths, parse_worktree_entries, registered_worktree_admin_dir,
    reject_index_flagged_files,
};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Status lines shown per checkout; the totals keep counting past the cap.
const STATUS_LINES_SHOWN: usize = 20;

#[derive(Debug, Clone, Serialize)]
pub struct ArchivedCheckout {
    pub path: String,
    pub name: String,
    /// `None` for a detached checkout (its branch was retired to an archive ref).
    pub branch: Option<String>,
    /// Apparent size of every file in the checkout, symlinks not followed.
    pub size_bytes: u64,
    /// `git status --short --ignored` lines, at most [`STATUS_LINES_SHOWN`].
    pub status: Vec<String>,
    /// Tracked or untracked changes: any of these blocks removal.
    pub changed_entries: usize,
    /// Ignored entries, build output or not: removed with the checkout.
    pub ignored_entries: usize,
    /// Ignored paths that no build regenerates and that hold data of their own
    /// (`.env.local`, a local database), at most [`STATUS_LINES_SHOWN`]. Removal
    /// deletes them: show them first.
    pub non_build_ignored: Vec<String>,
    /// Count of those paths before the cap.
    pub non_build_ignored_entries: usize,
    /// Ignored paths outside build output that are unmodified copy-on-write
    /// clones: they share every block, so removal loses no data. At most
    /// [`STATUS_LINES_SHOWN`].
    pub cow_clone_ignored: Vec<String>,
    /// Count of those paths before the cap.
    pub cow_clone_ignored_entries: usize,
    /// Ignored paths outside build output that own their blocks but are byte for
    /// byte the same path in the main checkout (every file below a directory is
    /// that or an unmodified clone). At most [`STATUS_LINES_SHOWN`].
    pub identical_to_main_ignored: Vec<String>,
    /// Count of those paths before the cap.
    pub identical_to_main_ignored_entries: usize,
    /// Why removal would refuse this checkout now; `None` when it can go.
    pub blocked: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArchivedRemovalFailure {
    pub path: String,
    pub error: String,
}

#[derive(Debug, Default, Serialize)]
pub struct ArchivedRemovalReport {
    pub removed: Vec<String>,
    pub failed: Vec<ArchivedRemovalFailure>,
}

struct Listed {
    path: String,
    branch: Option<String>,
    detached: bool,
}

/// The main checkout (`None` for a bare repository) and every archived checkout.
fn archived_entries(base_repo: &Path) -> Result<(Option<PathBuf>, Vec<Listed>), String> {
    let listed = git_cmd(base_repo)
        .args(["worktree", "list", "--porcelain", "-z"])
        .run()
        .map_err(|error| format!("Cannot list worktrees: {error}"))?;
    let entries = parse_worktree_entries(&listed.stdout);
    let main = main_checkout(&entries);
    let archived = entries
        .into_iter()
        .filter(|entry| !entry.bare && is_archived_checkout(Path::new(&entry.path)))
        .map(|entry| Listed {
            path: entry.path,
            branch: entry.branch,
            detached: entry.detached,
        })
        .collect();
    Ok((main, archived))
}

fn status_lines(path: &Path) -> Result<Vec<String>, String> {
    let status = git_cmd(path)
        .args([
            "status",
            "--porcelain",
            "--ignored=matching",
            "--ignore-submodules=none",
        ])
        .run()
        .map_err(|error| format!("Cannot inspect archived files: {error}"))?;
    Ok(status
        .stdout
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

fn is_ignored_line(line: &str) -> bool {
    line.starts_with("!!")
}

fn directory_size(path: &Path) -> u64 {
    let mut total = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(metadata) = entry.path().symlink_metadata() else {
                continue;
            };
            if metadata.is_dir() {
                pending.push(entry.path());
            } else {
                total += metadata.len();
            }
        }
    }
    total
}

/// Every reason this archived checkout must stay. Shared by the listing and the
/// removal, so what the user confirmed is rechecked at removal time.
fn removal_blocker(
    base_repo: &Path,
    entry: &Listed,
    changed: usize,
    available: &impl Fn(&Path) -> bool,
) -> Result<(), String> {
    let path = Path::new(&entry.path);
    let admin =
        registered_worktree_admin_dir(base_repo, path)?.ok_or("Git registration unavailable")?;
    if admin.join("locked").exists() {
        return Err("worktree is locked".into());
    }
    if !available(path) {
        return Err("a terminal, agent or suspended tab uses this checkout".into());
    }
    if changed > 0 {
        return Err(format!("{changed} uncommitted changes"));
    }
    reject_index_flagged_files(path)?;
    if entry.detached && !detached_head_has_durable_ref(base_repo, path)? {
        return Err("detached commit is on no branch or archive ref".into());
    }
    Ok(())
}

/// Every archived checkout of the repository with size and status.
pub fn list_archived_worktrees(
    base_repo: &Path,
    available: impl Fn(&Path) -> bool,
) -> Result<Vec<ArchivedCheckout>, String> {
    let mut checkouts = Vec::new();
    let (main, entries) = archived_entries(base_repo)?;
    for entry in entries {
        let path = Path::new(&entry.path);
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let inspected = status_lines(path)
            .and_then(|lines| non_build_ignored_paths(path).map(|non_build| (lines, non_build)));
        let (status, non_build, blocked) = match inspected {
            Ok((lines, non_build)) => {
                let changed = lines.iter().filter(|line| !is_ignored_line(line)).count();
                let blocked = removal_blocker(base_repo, &entry, changed, &available).err();
                (lines, non_build, blocked)
            }
            Err(error) => (Vec::new(), Vec::new(), Some(error)),
        };
        let ignored_entries = status.iter().filter(|line| is_ignored_line(line)).count();
        // Each walk stops at its first unique file.
        let (mut unique, mut clones, mut identical) = (Vec::new(), Vec::new(), Vec::new());
        for ignored in non_build {
            match ignored_own_data(path, main.as_deref(), &ignored) {
                OwnData::Unique => unique.push(ignored),
                OwnData::SharedBlocks => clones.push(ignored),
                OwnData::IdenticalCopy => identical.push(ignored),
            }
        }
        checkouts.push(ArchivedCheckout {
            non_build_ignored_entries: unique.len(),
            non_build_ignored: unique.into_iter().take(STATUS_LINES_SHOWN).collect(),
            cow_clone_ignored_entries: clones.len(),
            cow_clone_ignored: clones.into_iter().take(STATUS_LINES_SHOWN).collect(),
            identical_to_main_ignored_entries: identical.len(),
            identical_to_main_ignored: identical.into_iter().take(STATUS_LINES_SHOWN).collect(),
            size_bytes: directory_size(path),
            changed_entries: status.len() - ignored_entries,
            ignored_entries,
            status: status.into_iter().take(STATUS_LINES_SHOWN).collect(),
            blocked,
            branch: entry.branch,
            name,
            path: entry.path,
        });
    }
    checkouts.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(checkouts)
}

/// Remove the confirmed archived checkouts. Branches and archive refs stay.
/// A path that is no longer an archived checkout of this repository, or that
/// gained a blocker since the listing, is reported and kept.
pub fn remove_archived_worktrees(
    base_repo: &Path,
    paths: &[String],
    available: impl Fn(&Path) -> bool,
) -> Result<ArchivedRemovalReport, String> {
    let _allocation_guard = allocation_guard(base_repo)?;
    let (_, entries) = archived_entries(base_repo)?;
    let mut report = ArchivedRemovalReport::default();
    for requested in paths {
        let outcome = (|| -> Result<(), String> {
            let entry = entries
                .iter()
                .find(|entry| same_path(&entry.path, requested))
                .ok_or("not an archived checkout of this repository")?;
            let changed = status_lines(Path::new(&entry.path))?
                .iter()
                .filter(|line| !is_ignored_line(line))
                .count();
            removal_blocker(base_repo, entry, changed, &available)?;
            // No force: Git rechecks changes, locks and submodules at removal.
            // Ignored files never block a non-force removal.
            git_cmd(base_repo)
                .args(["worktree", "remove", "--", &entry.path])
                .run()
                .map(|_| ())
                .map_err(|error| format!("Git refused removal: {error}"))
        })();
        match outcome {
            Ok(()) => report.removed.push(requested.clone()),
            Err(error) => report.failed.push(ArchivedRemovalFailure {
                path: requested.clone(),
                error,
            }),
        }
    }
    Ok(report)
}

fn same_path(listed: &str, requested: &str) -> bool {
    listed == requested
        || matches!(
            (tuic_ipc::paths::canonicalize_verbatim(listed), tuic_ipc::paths::canonicalize_verbatim(requested)),
            (Ok(a), Ok(b)) if a == b
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::setup_test_repo;
    use crate::worktree::{WorktreeConfig, archive_worktree, create_worktree_internal};
    use std::fs;

    fn archived(repo: &Path, branch: &str, build: &dyn Fn(&Path)) -> String {
        let created = create_worktree_internal(
            &repo.join("worktrees"),
            &WorktreeConfig {
                task_name: branch.into(),
                base_repo: repo.to_string_lossy().into_owned(),
                branch: Some(branch.into()),
                create_branch: true,
            },
            None,
        )
        .unwrap();
        build(&created.path);
        archive_worktree(repo, branch, None).unwrap()
    }

    fn branch_exists(repo: &Path, branch: &str) -> bool {
        git_cmd(repo)
            .args(["show-ref", "--verify", &format!("refs/heads/{branch}")])
            .run()
            .is_ok()
    }

    // Catches: the explicit action lists archives without size/status, removes a
    // checkout holding uncommitted work or a live session, deletes the branch,
    // or reports a refused path as removed.
    #[test]
    fn remove_archived_worktrees_keeps_branches_and_reports_refusals() {
        let repo = setup_test_repo();
        fs::write(repo.path().join(".gitignore"), "target/\n").unwrap();
        git_cmd(repo.path())
            .args(["add", ".gitignore"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["commit", "-m", "ignore build output"])
            .run()
            .unwrap();
        let build = |path: &Path| {
            fs::create_dir_all(path.join("target")).unwrap();
            fs::write(path.join("target/artifact.bin"), vec![0u8; 4096]).unwrap();
        };
        let clean = archived(repo.path(), "archived-build", &build);
        let dirty = archived(repo.path(), "archived-notes", &|path| {
            build(path);
            fs::write(path.join("notes.txt"), "keep me").unwrap();
        });
        let live = archived(repo.path(), "archived-live", &build);
        let in_use = |path: &Path| !path.ends_with("archived-live");

        let listed = list_archived_worktrees(repo.path(), in_use).unwrap();
        let by_name = |name: &str| listed.iter().find(|entry| entry.name == name).unwrap();
        let build_entry = by_name("archived-build");
        assert!(build_entry.size_bytes >= 4096, "{build_entry:?}");
        assert_eq!(build_entry.status, vec!["!! target/"]);
        assert_eq!(build_entry.ignored_entries, 1);
        assert_eq!(build_entry.blocked, None);
        assert_eq!(build_entry.branch.as_deref(), Some("archived-build"));
        let notes = by_name("archived-notes");
        assert!(
            notes.status.contains(&"?? notes.txt".to_string()),
            "{notes:?}"
        );
        assert_eq!(notes.blocked.as_deref(), Some("1 uncommitted changes"));
        assert!(by_name("archived-live").blocked.is_some());

        let outside = repo.path().join("worktrees").to_string_lossy().into_owned();
        let report = remove_archived_worktrees(
            repo.path(),
            &[clean.clone(), dirty.clone(), live.clone(), outside.clone()],
            in_use,
        )
        .unwrap();

        assert_eq!(report.removed, vec![clean.clone()]);
        let failed: Vec<&str> = report.failed.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            failed,
            vec![dirty.as_str(), live.as_str(), outside.as_str()]
        );
        assert!(!Path::new(&clean).exists());
        assert_eq!(
            fs::read_to_string(Path::new(&dirty).join("notes.txt")).unwrap(),
            "keep me"
        );
        assert!(Path::new(&live).exists());
        for branch in ["archived-build", "archived-notes", "archived-live"] {
            assert!(branch_exists(repo.path(), branch), "{branch} was deleted");
        }
    }

    // Catches: the listing hides an ignored file that no build regenerates
    // (.env.local) behind build output, so the user confirms its deletion blind.
    #[test]
    fn list_archived_worktrees_names_ignored_files_that_are_not_build_output() {
        let repo = setup_test_repo();
        fs::write(
            repo.path().join(".gitignore"),
            "target/\nnode_modules/\n.env.local\n*.sqlite\n",
        )
        .unwrap();
        git_cmd(repo.path())
            .args(["add", ".gitignore"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["commit", "-m", "ignore build output and local files"])
            .run()
            .unwrap();
        let local = archived(repo.path(), "archived-local", &|path| {
            for dir in ["target", "web/node_modules", "data"] {
                fs::create_dir_all(path.join(dir)).unwrap();
            }
            fs::write(path.join("target/artifact.bin"), "build").unwrap();
            fs::write(path.join("web/node_modules/index.js"), "build").unwrap();
            fs::write(path.join(".env.local"), "SECRET=1").unwrap();
            fs::write(path.join("data/cache.sqlite"), "rows").unwrap();
        });
        archived(repo.path(), "archived-build", &|path| {
            fs::create_dir_all(path.join("target")).unwrap();
            fs::write(path.join("target/artifact.bin"), "build").unwrap();
        });

        let listed = list_archived_worktrees(repo.path(), |_| true).unwrap();

        let by_name = |name: &str| listed.iter().find(|entry| entry.name == name).unwrap();
        let entry = by_name("archived-local");
        assert_eq!(
            entry.non_build_ignored,
            vec![".env.local", "data/cache.sqlite"]
        );
        assert_eq!(entry.non_build_ignored_entries, 2);
        assert_eq!(entry.ignored_entries, 4);
        assert_eq!(entry.blocked, None, "the explicit action still removes it");
        assert_eq!(
            by_name("archived-build").non_build_ignored,
            Vec::<String>::new()
        );

        let report =
            remove_archived_worktrees(repo.path(), std::slice::from_ref(&local), |_| true).unwrap();
        assert_eq!(report.removed, vec![local]);
    }

    // Catches: the listing lumps clones or identical copies with ignored files
    // that hold their own data, or fails to distinguish clones from copies.
    #[test]
    fn list_archived_worktrees_marks_unmodified_clones_apart_from_unique_files() {
        use crate::cow_shared::tests::{clone_like_warming, payload};
        let repo = setup_test_repo();
        fs::write(repo.path().join(".gitignore"), ".mdkb/\n.env.local\n").unwrap();
        git_cmd(repo.path())
            .args(["add", ".gitignore"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["commit", "-m", "ignore local files"])
            .run()
            .unwrap();
        fs::create_dir(repo.path().join(".mdkb")).unwrap();
        fs::write(repo.path().join(".mdkb/index.bin"), payload()).unwrap();
        let cloned = std::cell::Cell::new(true);
        archived(repo.path(), "archived-clone", &|path| {
            cloned.set(clone_like_warming(
                &repo.path().join(".mdkb"),
                &path.join(".mdkb"),
            ));
            fs::write(path.join(".env.local"), "SECRET=1").unwrap();
        });

        let listed = list_archived_worktrees(repo.path(), |_| true).unwrap();

        let entry = &listed[0];
        assert_eq!(entry.non_build_ignored, vec![".env.local"]);
        assert_eq!(entry.non_build_ignored_entries, 1);
        if cloned.get() {
            assert_eq!(entry.cow_clone_ignored, vec![".mdkb/"]);
            assert_eq!(entry.cow_clone_ignored_entries, 1);
            assert_eq!(entry.identical_to_main_ignored, Vec::<String>::new());
            assert_eq!(entry.identical_to_main_ignored_entries, 0);
        } else {
            assert_eq!(entry.cow_clone_ignored, Vec::<String>::new());
            assert_eq!(entry.cow_clone_ignored_entries, 0);
            assert_eq!(entry.identical_to_main_ignored, vec![".mdkb/"]);
            assert_eq!(entry.identical_to_main_ignored_entries, 1);
        }
    }
    // Catches: a plain copy identical to the main checkout listed as holding its
    // own data, or a file that differs from main listed as identical.
    #[test]
    fn list_archived_worktrees_marks_files_identical_to_main_apart_from_unique_files() {
        let repo = setup_test_repo();
        fs::write(repo.path().join(".gitignore"), ".env.local\nlocal.db\n").unwrap();
        git_cmd(repo.path())
            .args(["add", ".gitignore"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["commit", "-m", "ignore local files"])
            .run()
            .unwrap();
        let payload = crate::cow_shared::tests::payload();
        fs::write(repo.path().join(".env.local"), &payload).unwrap();
        fs::write(repo.path().join("local.db"), "main rows").unwrap();
        archived(repo.path(), "archived-identical", &|path| {
            // Not `fs::copy`: on macOS it clones.
            fs::write(path.join(".env.local"), &payload).unwrap();
            fs::write(path.join("local.db"), "more rows").unwrap();
        });

        let listed = list_archived_worktrees(repo.path(), |_| true).unwrap();

        let entry = &listed[0];
        assert_eq!(entry.identical_to_main_ignored, vec![".env.local"]);
        assert_eq!(entry.identical_to_main_ignored_entries, 1);
        assert_eq!(entry.non_build_ignored, vec!["local.db"]);
        assert_eq!(entry.non_build_ignored_entries, 1);
        assert_eq!(entry.cow_clone_ignored, Vec::<String>::new());
    }
}
