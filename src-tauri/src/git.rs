//! App-side half of the git module: the `AppState` git caches, the commands
//! that invalidate them, and the Tauri wrappers over [`tuic_git::git`]. The
//! domain functions are re-exported so `crate::git::*` paths are unchanged.

use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(feature = "desktop")]
use tauri::State;

pub(crate) use tuic_git::git::*;

use crate::git_cli::{finish_failed_git_operation_after_abort, git_cmd};
use crate::git_graph::GraphNode;
use crate::git_reads::git_reads;
use crate::state::{AppState, GitCache};

// --- Coalesced git-cache load helpers (Step 1) ---
//
// `moka` collapses concurrent identical loads for one key to a single
// computation (the headline fix for the `repo-changed` fan-out). Loaders are
// blocking git work, so they run on the blocking pool; the cache TTL/bound is
// configured on the cache itself. Read-only callers share the cached `Arc`;
// callers that build an owned result can clone at that boundary.

/// Coalesced + cached blocking load for a fallible compute. Only `Ok` is cached.
async fn cached_try_shared<T, F>(cache: GitCache<T>, key: String, f: F) -> Result<Arc<T>, String>
where
    T: Send + Sync + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tokio::task::spawn_blocking(move || cache.try_get_with(key, || f().map(Arc::new)))
        .await
        .map_err(|e| format!("spawn_blocking error: {e}"))?
        .map_err(|e: Arc<String>| (*e).clone())
}

/// Cached repo info for synchronous callers (MCP handlers, etc.).
pub(crate) fn get_repo_info_cached(state: &AppState, path: &str) -> Arc<RepoInfo> {
    state
        .git_cache
        .repo_info
        .get_with(path.to_owned(), || Arc::new(get_repo_info_impl(path)))
}

/// Get git repository info for a path (cached, 5s TTL)
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn get_repo_info(
    state: State<'_, Arc<AppState>>,
    path: String,
) -> Result<Arc<RepoInfo>, String> {
    let state = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || get_repo_info_cached(&state, &path))
        .await
        .map_err(|e| format!("spawn_blocking error: {e}"))
}

/// Rename a branch and carry its label along. The one rename path for the
/// Tauri command and the HTTP route; the main branch is never renamed.
pub(crate) fn rename_branch_with_label(
    path: &str,
    old_name: &str,
    new_name: &str,
) -> Result<(), String> {
    if tuic_git::git::check_is_main_branch(old_name.to_string()) {
        return Err(format!("Cannot rename the main branch '{old_name}'"));
    }
    rename_branch_impl(path, old_name, new_name)?;
    if let Err(e) = crate::config::move_branch_label(path, old_name, new_name) {
        tracing::warn!("Branch renamed but its label could not be moved: {e}");
    }
    Ok(())
}

/// Rename a git branch (Tauri command with cache invalidation)
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn rename_branch(
    state: State<'_, Arc<AppState>>,
    path: String,
    old_name: String,
    new_name: String,
) -> Result<(), String> {
    let state_arc = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        rename_branch_with_label(&path, &old_name, &new_name)?;
        state_arc.invalidate_repo_caches(&path);
        Ok(())
    })
    .await
    .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

/// Create a git branch (Tauri command with cache invalidation)
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn create_branch(
    state: State<'_, Arc<AppState>>,
    path: String,
    name: String,
    start_point: Option<String>,
    checkout: bool,
) -> Result<(), String> {
    let state_arc = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        create_branch_impl(&path, &name, start_point.as_deref(), checkout)?;
        state_arc.invalidate_repo_caches(&path);
        Ok(())
    })
    .await
    .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

/// Core logic for updating a branch from its stored base ref (rebase or merge).
///
/// Reads `branch.<name>.tuicommander-base` from git config, fetches if remote,
/// then applies the chosen strategy. On conflict, aborts and returns error.
/// Blocking — callers wrap in `spawn_blocking`.
pub(crate) fn update_from_base_impl(
    state: &Arc<AppState>,
    path: &str,
    branch_name: &str,
    strategy: Option<&str>,
) -> Result<String, String> {
    let repo_path = PathBuf::from(path);
    let strategy = strategy.unwrap_or("rebase");

    // Read stored base, fall back to default branch
    let base = crate::worktree::get_branch_base(path, branch_name).unwrap_or_else(|| {
        crate::worktree::get_remote_default_branch(path).unwrap_or_else(|_| "main".to_string())
    });

    // Fetch if remote
    crate::worktree::fetch_if_remote(path, &base)?;

    // Apply strategy
    match strategy {
        "rebase" => match git_cmd(&repo_path).args(["rebase", &base]).run() {
            Ok(_) => Ok(format!("Rebased {branch_name} onto {base}")),
            Err(crate::git_cli::GitError::NonZeroExit { stderr, .. }) => {
                let message = finish_failed_git_operation_after_abort(
                    &repo_path,
                    "rebase",
                    "Rebase failed",
                    stderr,
                );
                state.invalidate_repo_caches(path);
                Err(message)
            }
            Err(e) => Err(format!("Rebase error: {e}")),
        },
        "merge" => {
            match git_cmd(&repo_path)
                .args(["merge", &base, "--no-edit"])
                .args([crate::git_cli::requested_merge_ff_policy(&repo_path)])
                .run()
            {
                Ok(_) => Ok(format!("Merged {base} into {branch_name}")),
                Err(crate::git_cli::GitError::NonZeroExit { stderr, .. }) => {
                    let message = finish_failed_git_operation_after_abort(
                        &repo_path,
                        "merge",
                        "Merge failed",
                        stderr,
                    );
                    state.invalidate_repo_caches(path);
                    Err(message)
                }
                Err(e) => Err(format!("Merge error: {e}")),
            }
        }
        _ => Err(format!(
            "Unknown strategy: {strategy}. Use 'rebase' or 'merge'."
        )),
    }
}

/// Update a branch from its stored base ref (Tauri command).
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn update_from_base(
    state: State<'_, Arc<AppState>>,
    path: String,
    branch_name: String,
    strategy: Option<String>,
) -> Result<String, String> {
    let state_arc = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        update_from_base_impl(&state_arc, &path, &branch_name, strategy.as_deref())
    })
    .await
    .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

/// Delete a git branch (Tauri command with cache invalidation)
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn delete_branch(
    state: State<'_, Arc<AppState>>,
    path: String,
    name: String,
    force: bool,
) -> Result<DeleteBranchResult, String> {
    let state_arc = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let result = delete_branch_impl(&path, &name, force)?;
        state_arc.invalidate_repo_caches(&path);
        Ok(result)
    })
    .await
    .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

/// Tauri command: get branches merged into the main branch (cached, 5s TTL)
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn get_merged_branches(
    state: State<'_, Arc<AppState>>,
    path: String,
) -> Result<Arc<Vec<String>>, String> {
    merged_branches_cached(&state, path).await
}

#[cfg(feature = "desktop")]
pub(crate) async fn merged_branches_cached(
    state: &AppState,
    path: String,
) -> Result<Arc<Vec<String>>, String> {
    let p = path.clone();
    cached_try_shared(state.git_cache.merged_branches.clone(), path, move || {
        get_merged_branches_impl(Path::new(&p))
    })
    .await
}

/// Lightweight structural snapshot: worktree paths + merged branches.
/// Returns fast (two git subprocesses, no per-worktree diff stats).
#[derive(Serialize)]
pub(crate) struct RepoStructure {
    #[serde(flatten)]
    inventory: Arc<crate::worktree::WorktreeInventory>,
    merged_branches: Arc<Vec<String>>,
    cleanup_keeps: HashMap<String, bool>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    archive_refusals: HashMap<String, String>,
}

/// Per-worktree diff stats + last-commit timestamps.
/// Working-tree monitoring plus one batched last-commit read.
#[derive(Clone, Serialize)]
pub(crate) struct RepoDiffStats {
    diff_stats: HashMap<String, DiffStats>,
    last_commit_ts: HashMap<String, Option<i64>>,
    /// Authoritative lifecycle state keyed by opaque workspace id. Path-keyed
    /// diff_stats remains for existing clients; a path cannot identify one row.
    workspace_statuses: HashMap<String, crate::worktree::WorkspaceLifecycleStatus>,
}

/// Aggregate repo snapshot returned by `get_repo_summary`.
/// Collapses the N+2 IPC storm (get_worktree_paths + get_merged_branches + N×get_diff_stats)
/// into a single round-trip.
#[derive(Serialize)]
pub(crate) struct RepoSummary {
    #[serde(flatten)]
    structure: RepoStructure,
    #[serde(flatten)]
    stats: Arc<RepoDiffStats>,
}

/// The repo's workspace-id→checkout map, shared across every phase of a refresh.
///
/// Progressive loading calls `get_repo_structure` then `get_repo_diff_stats` for
/// one bump and both need this map, so reading it per call forked
/// `git worktree list` twice for the same answer. `git_cache.worktree_paths` is
/// invalidated by `invalidate_repo_caches` — which the repo watcher runs before
/// every `repo-changed` — and by `notify_worktree_removed`, so a cache hit can
/// only ever be from the current refresh.
async fn cached_worktree_paths(
    state: &AppState,
    repo_path: String,
) -> Result<Arc<crate::worktree::WorktreeInventory>, String> {
    let p = repo_path.clone();
    let worktrees_dir = state.worktrees_dir.clone();
    cached_try_shared(
        state.git_cache.worktree_paths.clone(),
        repo_path,
        move || {
            let pool = crate::worktree::archive_pool_for_repo(Path::new(&p), &worktrees_dir);
            git_reads().worktree_inventory(Path::new(&p), Some(&pool))
        },
    )
    .await
    .map_err(|e| format!("get_worktree_paths failed: {e}"))
}

/// Core implementation of get_repo_summary, callable from both Tauri command and HTTP route.
/// Shares the progressive loading caches, including their single-flight loaders.
pub(crate) async fn get_repo_summary_impl(
    state: &Arc<AppState>,
    repo_path: String,
) -> Result<RepoSummary, String> {
    let structure = get_repo_structure_impl(state, repo_path.clone()).await?;
    let stats = get_repo_diff_stats_impl(state, repo_path).await?;
    Ok(RepoSummary { structure, stats })
}

/// Single IPC replacement for the N+2 calls in refreshAllBranchStats.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn get_repo_summary(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
) -> Result<RepoSummary, String> {
    get_repo_summary_impl(&state, repo_path).await
}

/// Fast structural snapshot: worktree paths + merged branches only.
/// Used by progressive loading Phase 1 — returns before expensive diff stats.
pub(crate) async fn get_repo_structure_impl(
    state: &AppState,
    repo_path: String,
) -> Result<RepoStructure, String> {
    // Bound monitoring across repositories; the cache coalesces concurrent reads.
    let _permit = state.monitoring_git_permit().await;
    let inventory = cached_worktree_paths(state, repo_path.clone()).await?;
    // The sidebar reads the merged flag of its own workspaces. Phase 2 reuses
    // these verdicts from the monitoring cache, so no other branch is classified.
    let workspace_branches: Vec<String> = inventory
        .worktree_paths
        .values()
        .map(|workspace| workspace.branch.clone())
        .collect();
    let mb_path = repo_path.clone();
    let repo_path_for_keeps = repo_path.clone();
    let merged_branches = cached_try_shared(
        state.git_cache.workspace_merged_branches.clone(),
        repo_path,
        move || get_merged_workspace_branches_impl(Path::new(&mb_path), &workspace_branches),
    )
    .await?;
    let keep_inventory = inventory.clone();
    let refusals = state.archive_refusals.clone();
    let (cleanup_keeps, archive_refusals) = tokio::task::spawn_blocking(move || {
        let mut keeps = HashMap::new();
        let mut details = HashMap::new();
        for (id, workspace) in &keep_inventory.worktree_paths {
            let kept =
                crate::worktree_policy::is_human_kept(&repo_path_for_keeps, &workspace.path)?;
            keeps.insert(id.clone(), kept);
            if !kept
                && let Some(detail) = refusals.for_checkout(
                    Path::new(&repo_path_for_keeps),
                    id,
                    Path::new(&workspace.path),
                )
            {
                details.insert(id.clone(), detail);
            }
        }
        Ok::<_, String>((keeps, details))
    })
    .await
    .map_err(|error| error.to_string())??;
    Ok(RepoStructure {
        inventory,
        merged_branches,
        cleanup_keeps,
        archive_refusals,
    })
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn get_repo_structure(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
) -> Result<RepoStructure, String> {
    get_repo_structure_impl(&state, repo_path).await
}

/// Per-worktree diff stats + last-commit timestamps.
/// Used by progressive loading Phase 2 — runs after structure is already displayed.
pub(crate) async fn get_repo_diff_stats_impl(
    state: &Arc<AppState>,
    repo_path: String,
) -> Result<Arc<RepoDiffStats>, String> {
    // Bound monitoring across repositories; the cache coalesces concurrent reads.
    let _permit = state.monitoring_git_permit().await;
    // Need worktree paths to know which directories to diff. Phase 1
    // (`get_repo_structure`) of this same refresh already read them.
    let inventory = cached_worktree_paths(state, repo_path.clone()).await?;
    let path = repo_path.clone();
    let proof_state = Arc::clone(state);
    cached_try_shared(
        state.git_cache.repo_diff_stats.clone(),
        repo_path,
        move || {
            let mut diff_stats = HashMap::new();
            let mut workspace_statuses = HashMap::new();
            let worktree_paths = &inventory.worktree_paths;
            let branches: Vec<_> = worktree_paths.values().map(|w| w.branch.clone()).collect();
            let ref_keys = tuic_git::worktree::monitoring_ref_keys(Path::new(&path), &branches);
            for (id, workspace) in worktree_paths {
                let (diff, dirty) =
                    crate::monitoring_status::CACHE.read(Path::new(&workspace.path));
                diff_stats.insert(workspace.path.clone(), diff);
                workspace_statuses.insert(
                    id.clone(),
                    tuic_git::worktree::inspect_workspace_monitoring_with_status(
                        Path::new(&path),
                        workspace,
                        ref_keys.as_ref().map_err(String::as_str).and_then(|keys| {
                            keys.get(&workspace.branch)
                                .map(String::as_str)
                                .ok_or("missing monitoring ref key")
                        }),
                        dirty,
                        |repo, branch, tip| {
                            crate::worktree::merged_github_pr_proves_tip_monitoring(
                                &proof_state,
                                repo,
                                branch,
                                tip,
                            )
                        },
                    ),
                );
            }
            let branches: Vec<_> = worktree_paths.values().map(|w| w.branch.clone()).collect();
            Ok(RepoDiffStats {
                diff_stats,
                last_commit_ts: get_last_commit_timestamps(Path::new(&path), &branches),
                workspace_statuses,
            })
        },
    )
    .await
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn get_repo_diff_stats(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
) -> Result<Arc<RepoDiffStats>, String> {
    get_repo_diff_stats_impl(&state, repo_path).await
}

/// Get rich branch details for a repository (cached, 5s TTL).
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn get_branches_detail(
    state: State<'_, Arc<AppState>>,
    path: String,
) -> Result<Arc<Vec<BranchDetail>>, String> {
    branches_detail_cached(&state, path).await
}

/// HTTP/remote-safe cached read shared with the Tauri command above (no Tauri `State`).
pub(crate) async fn branches_detail_cached(
    state: &Arc<AppState>,
    path: String,
) -> Result<Arc<Vec<BranchDetail>>, String> {
    #[cfg(all(test, target_os = "macos"))]
    let probe = state
        .git_cache
        .fanout_probe
        .as_ref()
        .filter(|probe| probe.matches(&path))
        .cloned();
    #[cfg(all(test, target_os = "macos"))]
    if let Some(probe) = &probe {
        probe.branch_details.record_request();
    }
    let p = path.clone();
    cached_try_shared(state.git_cache.branches_detail.clone(), path, move || {
        #[cfg(all(test, target_os = "macos"))]
        if let Some(probe) = &probe {
            probe.branch_details.record_load();
        }
        git_reads().branches_detail(Path::new(&p))
    })
    .await
}

/// Result of a background git command execution
#[derive(Clone, Serialize)]
pub(crate) struct GitCommandResult {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

/// Ensure the SSH askpass helper script exists in the config directory.
/// Returns the path to the script. The script shows a native GUI dialog
/// so SSH can prompt for passphrases without a TTY.
pub(crate) fn ensure_askpass_script() -> Option<PathBuf> {
    let dir = crate::config::config_dir();
    let script_path = dir.join("ssh-askpass");

    if script_path.exists() {
        return Some(script_path);
    }

    #[cfg(target_os = "macos")]
    let content = r#"#!/bin/bash
# TUICommander SSH askpass helper — shows a native macOS dialog
exec osascript -e "display dialog \"$1\" default answer \"\" with hidden answer with title \"SSH Authentication\"" -e 'text returned of result'
"#;

    #[cfg(target_os = "linux")]
    let content = r#"#!/bin/bash
# TUICommander SSH askpass helper — tries zenity, then kdialog
if command -v zenity >/dev/null 2>&1; then
    exec zenity --password --title="SSH Authentication" --text="$1"
elif command -v kdialog >/dev/null 2>&1; then
    exec kdialog --password "$1" --title "SSH Authentication"
else
    exit 1
fi
"#;

    #[cfg(target_os = "windows")]
    let content = r#"@echo off
REM TUICommander SSH askpass — not supported on Windows without a helper
exit /b 1
"#;

    if let Err(e) = fs::write(&script_path, content) {
        tracing::error!(source = "git", "Failed to write askpass script: {e}");
        return None;
    }

    // Make executable on Unix
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755));
    }

    Some(script_path)
}

/// Git subcommands that can block on something off this machine, so every one
/// of them runs under [`crate::git_cli::FETCH_TIMEOUT`].
///
/// Audit of the shared allowlist (`ALLOWED_GIT_SUBCOMMANDS` in this module), which is what a browser or remote client can
/// reach: `fetch`, `pull` and `push` always contact a remote. `remote` does for
/// `update` and `prune`, and is bounded whole because its local forms
/// (`remote -v`, `remote add`) return in milliseconds, so a deadline can only
/// ever fire on the network ones. The other eleven — `stash`, `log`, `diff`,
/// `show`, `branch`, `tag`, `merge`, `rebase`, `cherry-pick`, `status`,
/// `rev-parse` — read and write only the local object store. A slow one is slow
/// because the repo is big, not because a host stopped answering, and killing
/// it would abort work that was going to finish.
const NETWORK_GIT_SUBCOMMANDS: &[&str] = &["fetch", "pull", "push", "remote"];

/// Whether `args` names a subcommand that talks to a remote.
pub(crate) fn is_network_git_subcommand(args: &[String]) -> bool {
    args.first()
        .is_some_and(|sub| NETWORK_GIT_SUBCOMMANDS.contains(&sub.as_str()))
}

/// Allowed git subcommands for the HTTP endpoint.
/// GitPanel and sidebar operations supported by both transports.
pub(crate) const ALLOWED_GIT_SUBCOMMANDS: &[&str] = &[
    "fetch",
    "pull",
    "push",
    "stash",
    "log",
    "diff",
    "show",
    "branch",
    "tag",
    "merge",
    "rebase",
    "cherry-pick",
    "remote",
    "status",
    "rev-parse",
];

/// Check a caller's argv before Git starts.
///
/// `args[0]` must be an allowlisted subcommand, so no global option (`-c`,
/// `--exec-path`, `-C`) can precede it. After it, normal Git options pass: the
/// caller is authenticated and every argument stays one argv entry. The one
/// refusal is generic `branch` deletion, which would bypass the dedicated
/// owner (`delete_branch_impl` archives the tip and refuses a checked-out
/// branch), and so is any forced overwrite of an existing branch. The scan
/// does not stop at `--`: Git can read `--` as an option value
/// (`branch --format -- -D x`).
pub(crate) fn validate_git_command_args(args: &[String]) -> Result<(), String> {
    let subcommand = args.first().map(String::as_str).unwrap_or("");
    if !ALLOWED_GIT_SUBCOMMANDS.contains(&subcommand) {
        return Err(format!("Git subcommand \"{subcommand}\" is not allowed"));
    }
    if subcommand == "branch"
        && let Some(arg) = args[1..].iter().find(|arg| is_branch_delete_option(arg))
    {
        return Err(format!(
            "Git option \"{arg}\" can delete or overwrite a branch; use the branch deletion action instead"
        ));
    }
    Ok(())
}

/// Whether `arg` selects `git branch` deletion or a forced overwrite: `--delete`
/// or `--force` or any prefix Git accepts as an abbreviation, or a short-option
/// cluster holding `d`, `D`, `M`, `C` or `f`.
/// A cluster whose `d` is really an attached option value (`-uorigin/dev`) is
/// refused too; that errs on the safe side.
fn is_branch_delete_option(arg: &str) -> bool {
    if let Some(long) = arg.strip_prefix("--") {
        let name = long.split('=').next().unwrap_or_default();
        !name.is_empty()
            && ["delete", "force"]
                .iter()
                .any(|long| long.starts_with(name))
    } else if let Some(short) = arg.strip_prefix('-') {
        short.contains(['d', 'D', 'M', 'C', 'f'])
    } else {
        false
    }
}

/// Run an allowlisted UI git command to completion, blocking the calling thread.
///
/// Shared by the Tauri command below and the `/repo/run-git` HTTP handler so the
/// two transports cannot drift: same deadline, same askpass wiring, same result
/// shape. A git-level failure — including a killed network command — is a
/// `GitCommandResult` with `success: false`, never an `Err`; callers inspect
/// `success` and `stderr`.
pub(crate) fn run_git_command_blocking(
    state: &Arc<AppState>,
    path: &str,
    args: &[String],
) -> GitCommandResult {
    if let Err(stderr) = validate_git_command_args(args) {
        return GitCommandResult {
            success: false,
            stdout: String::new(),
            stderr,
            exit_code: -1,
        };
    }
    let repo_path = PathBuf::from(path);
    let args_str: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let mut builder = git_cmd(&repo_path).args(&args_str);

    // A network subcommand is the only one that can park this thread forever —
    // a credential helper on a prompt, a half-open connection, a wedged mount.
    if is_network_git_subcommand(args) {
        builder = builder.timeout(crate::git_cli::FETCH_TIMEOUT);
    }

    // Enable GUI-based SSH authentication so passphrase-protected keys work
    // without a TTY. SSH_ASKPASS_REQUIRE=prefer tells SSH to use the askpass
    // program even when stdin looks like it could be a terminal.
    if let Some(ref askpass_path) = ensure_askpass_script() {
        let askpass_str = askpass_path.to_string_lossy();
        builder = builder
            .env("SSH_ASKPASS", &askpass_str)
            .env("SSH_ASKPASS_REQUIRE", "prefer")
            .env("DISPLAY", ":0"); // Required on Linux for SSH_ASKPASS
    }

    match builder.run_raw() {
        Ok(o) => {
            let success = o.status.success();
            if success {
                state.invalidate_repo_caches(path);
            }
            GitCommandResult {
                success,
                stdout: String::from_utf8_lossy(&o.stdout).to_string(),
                stderr: String::from_utf8_lossy(&o.stderr).to_string(),
                exit_code: o.status.code().unwrap_or(-1),
            }
        }
        Err(e) => GitCommandResult {
            success: false,
            stdout: String::new(),
            stderr: format!("Failed to execute git: {e}"),
            exit_code: -1,
        },
    }
}

/// Run an allowlisted UI git command in the background (no PTY, no terminal).
/// Used by the sidebar Git Quick Actions (pull, push, fetch, stash).
/// Async so network operations (pull/push/fetch) don't block the IPC thread.
/// Sets SSH_ASKPASS so passphrase prompts show a native GUI dialog.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn run_git_command(
    state: State<'_, Arc<AppState>>,
    path: String,
    args: Vec<String>,
) -> Result<GitCommandResult, String> {
    let state_arc = state.inner().clone();

    tokio::task::spawn_blocking(move || run_git_command_blocking(&state_arc, &path, &args))
        .await
        .map_err(|e| format!("Git command task failed: {e}"))
}

// --- Tauri wrappers over tuic_git::git ---

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_remote_url(path: String) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_remote_url_blocking(path))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_branch_base(
    path: String,
    branch_name: String,
) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_branch_base_blocking(path, branch_name))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_recent_commits(
    path: String,
    count: Option<u32>,
) -> Result<Vec<RecentCommit>, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_recent_commits_blocking(path, count))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_git_diff(path: String, scope: Option<String>) -> Result<String, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_git_diff_blocking(path, scope))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_diff_stats(
    path: String,
    scope: Option<String>,
) -> Result<DiffStats, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_diff_stats_blocking(path, scope))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_changed_files(
    path: String,
    scope: Option<String>,
) -> Result<Vec<ChangedFile>, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_changed_files_blocking(path, scope))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_file_diff(
    path: String,
    file: String,
    scope: Option<String>,
    untracked: Option<bool>,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        tuic_git::git::get_file_diff_blocking(path, file, scope, untracked)
    })
    .await
    .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_gutter_changes(
    path: String,
    file: String,
    scope: Option<String>,
) -> Result<Vec<GutterChange>, String> {
    tokio::task::spawn_blocking(move || {
        tuic_git::git::get_gutter_changes_blocking(path, file, scope)
    })
    .await
    .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) fn get_initials(name: String) -> String {
    tuic_git::git::get_initials(name)
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) fn check_is_main_branch(branch: String) -> bool {
    tuic_git::git::check_is_main_branch(branch)
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_git_branches(path: String) -> Result<Vec<serde_json::Value>, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_git_branches_blocking(path))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_recent_branches(
    path: String,
    limit: Option<usize>,
) -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_recent_branches_blocking(path, limit))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

async fn compute_working_tree_status(path: String) -> Result<WorkingTreeStatus, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::compute_working_tree_status_blocking(path))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}
/// In-flight `get_working_tree_status` computations, keyed by repo path.
///
/// Deliberately NOT a TTL cache. ChangesTab stages a file and refetches
/// immediately; any retained value would answer that with pre-mutation state.
/// Single-flight collapses only callers that genuinely overlap, so it can never
/// return anything staler than a read started right now.
/// Keyed by repo path *and* working-tree generation: joining is only safe
/// between reads of the same generation. A read requested after a stage or a
/// discard must not be answered by a read that started before it.
/// Repo path plus the working-tree generation it was read at.
type WtStatusKey = (String, u64);
type WtStatusPublisher = tokio::sync::broadcast::Sender<Result<WorkingTreeStatus, String>>;

static WT_STATUS_IN_FLIGHT: std::sync::LazyLock<dashmap::DashMap<WtStatusKey, WtStatusPublisher>> =
    std::sync::LazyLock::new(dashmap::DashMap::new);

/// Either this call leads the read for its generation, or it waits for the one
/// already running.
enum Flight {
    Lead(WtStatusLeader),
    Follow(tokio::sync::broadcast::Receiver<Result<WorkingTreeStatus, String>>),
}

/// Join the read in flight for the current generation of `path`, or become its
/// leader.
fn enter_flight(path: &str) -> Flight {
    use dashmap::mapref::entry::Entry;

    let key: WtStatusKey = (path.to_string(), tuic_git::git::working_tree_epoch(path));
    // Subscribing happens under the entry lock and the leader publishes before
    // its guard removes the entry, so a follower cannot miss the value.
    match WT_STATUS_IN_FLIGHT.entry(key.clone()) {
        Entry::Occupied(e) => Flight::Follow(e.get().subscribe()),
        Entry::Vacant(e) => {
            e.insert(tokio::sync::broadcast::channel(1).0);
            Flight::Lead(WtStatusLeader(key))
        }
    }
}

/// Retires the in-flight entry when the leader finishes **or is cancelled**.
///
/// Cancellation is real: the HTTP route awaits this inside an axum handler, and
/// a client disconnect drops that future. Without this guard the entry would
/// outlive the leader and every later caller for the repo would wait on a
/// computation that no longer exists. Dropping the sender instead wakes
/// followers with `Closed`, which they answer by computing themselves.
struct WtStatusLeader(WtStatusKey);

impl Drop for WtStatusLeader {
    fn drop(&mut self) {
        WT_STATUS_IN_FLIGHT.remove(&self.0);
    }
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_working_tree_status(path: String) -> Result<WorkingTreeStatus, String> {
    let guard = match enter_flight(&path) {
        Flight::Lead(guard) => guard,
        Flight::Follow(mut rx) => {
            return match rx.recv().await {
                Ok(result) => result,
                // Leader cancelled before publishing — do the work ourselves
                // rather than surfacing an error the caller cannot act on.
                Err(_) => compute_working_tree_status(path).await,
            };
        }
    };

    let result = compute_working_tree_status(path.clone()).await;
    if let Some(tx) = WT_STATUS_IN_FLIGHT.get(&guard.0) {
        // Errs only when nobody is listening, which is the common case.
        let _ = tx.send(result.clone());
    }
    drop(guard);
    result
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_stage_files(path: String, files: Vec<String>) -> Result<(), String> {
    tokio::task::spawn_blocking(move || tuic_git::git::git_stage_files_blocking(path, files))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_unstage_files(path: String, files: Vec<String>) -> Result<(), String> {
    tokio::task::spawn_blocking(move || tuic_git::git::git_unstage_files_blocking(path, files))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_discard_files(path: String, files: Vec<String>) -> Result<(), String> {
    tokio::task::spawn_blocking(move || tuic_git::git::git_discard_files_blocking(path, files))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_apply_reverse_patch(
    path: String,
    patch: String,
    scope: Option<String>,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        tuic_git::git::git_apply_reverse_patch_blocking(path, patch, scope)
    })
    .await
    .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_commit(
    path: String,
    message: String,
    amend: Option<bool>,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::git_commit_blocking(path, message, amend))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_commit_log(
    path: String,
    count: Option<u32>,
    after: Option<String>,
) -> Result<Vec<CommitLogEntry>, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_commit_log_blocking(path, count, after))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_stash_list(path: String) -> Result<Vec<StashEntry>, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_stash_list_blocking(path))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_stash_apply(path: String, stash_ref: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || tuic_git::git::git_stash_apply_blocking(path, stash_ref))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_stash_pop(path: String, stash_ref: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || tuic_git::git::git_stash_pop_blocking(path, stash_ref))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_stash_drop(path: String, stash_ref: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || tuic_git::git::git_stash_drop_blocking(path, stash_ref))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_stash_show(path: String, stash_ref: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::git_stash_show_blocking(path, stash_ref))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_stash_facts(
    path: String,
    stash_ref: String,
) -> Result<tuic_git::stash_check::StashFacts, String> {
    tokio::task::spawn_blocking(move || {
        tuic_git::stash_check::stash_facts_blocking(path, stash_ref)
    })
    .await
    .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn git_stash_check_drop(
    path: String,
    stash_ref: String,
    hash: String,
    verdict: String,
) -> Result<tuic_git::stash_check::StashCheckOutcome, String> {
    tokio::task::spawn_blocking(move || {
        tuic_git::stash_check::stash_check_drop_blocking(path, stash_ref, hash, verdict)
    })
    .await
    .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_file_history(
    path: String,
    file: String,
    count: Option<u32>,
    after: Option<String>,
) -> Result<Vec<CommitLogEntry>, String> {
    tokio::task::spawn_blocking(move || {
        tuic_git::git::get_file_history_blocking(path, file, count, after)
    })
    .await
    .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_file_blame(path: String, file: String) -> Result<Vec<BlameLine>, String> {
    tokio::task::spawn_blocking(move || tuic_git::git::get_file_blame_blocking(path, file))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_commit_graph(
    path: String,
    count: Option<u32>,
) -> Result<Vec<GraphNode>, String> {
    tokio::task::spawn_blocking(move || tuic_git::git_graph::get_commit_graph_blocking(path, count))
        .await
        .map_err(|e| format!("spawn_blocking join error: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use tuic_git::test_fixtures::setup_test_repo_with_commit;

    /// Catches: async and synchronous cache hits still canonicalize/load archive settings.
    #[tokio::test]
    async fn cached_worktree_inventory_does_not_reload_archive_pool() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (_dir, path) = setup_test_repo_with_commit();
        let repo = path.to_string_lossy().into_owned();
        let state = crate::state::tests_support::make_test_app_state();
        let reads = Arc::new(AtomicUsize::new(0));
        crate::worktree::ARCHIVE_POOL_READS.insert(path.clone(), reads.clone());
        let mut counts = Vec::new();
        for async_first in [true, false] {
            state.git_cache.worktree_paths.invalidate_all();
            reads.store(0, Ordering::SeqCst);
            if async_first {
                cached_worktree_paths(&state, repo.clone()).await.unwrap();
            } else {
                crate::worktree::get_worktree_paths_cached(&state, &repo).unwrap();
            }
            let inventory = cached_worktree_paths(&state, repo.clone()).await.unwrap();
            let sync = crate::worktree::get_worktree_paths_cached(&state, &repo).unwrap();
            assert!(Arc::ptr_eq(&inventory, &sync));
            counts.push(reads.load(Ordering::SeqCst));
        }
        crate::worktree::ARCHIVE_POOL_READS.remove(&path);
        assert_eq!(counts, [1, 1], "only the cold loader may resolve the pool");
    }

    /// Catches: storage saves leave a pool-filtered inventory stale, or no-op saves evict it.
    #[tokio::test]
    #[serial_test::serial]
    async fn cached_worktree_inventory_tracks_storage_changes() {
        use crate::config::{RepoSettingsEntry, RepoSettingsMap, WorktreeStorage};
        let (_dir, path) = setup_test_repo_with_commit();
        let repo = path.to_string_lossy().into_owned();
        let config_dir = tempfile::tempdir().unwrap();
        let _guard = crate::config::set_config_dir_override(config_dir.path().to_path_buf());
        let checkout = path.join(".worktrees/__archived/pooled");
        git_cmd(&path)
            .args([
                "worktree",
                "add",
                "-b",
                "pooled",
                checkout.to_str().unwrap(),
            ])
            .run()
            .unwrap();
        let state = crate::state::tests_support::make_test_app_state();
        let initial = cached_worktree_paths(&state, repo.clone()).await.unwrap();
        assert!(initial.worktree_paths.contains_key("pooled"));
        let cached = state.git_cache.worktree_paths.get(&repo).unwrap();

        // Saving unrelated settings must not force Git/config work on the next hit.
        let base = crate::config::load_repo_defaults();
        let mut defaults = base.clone();
        defaults.setup_script = "echo setup".into();
        crate::config::save_repo_defaults(base, defaults).unwrap();
        crate::settings_changes::publish_change(&state, "repo_defaults", true);
        assert!(Arc::ptr_eq(
            &cached,
            &state.git_cache.worktree_paths.get(&repo).unwrap()
        ));

        let base = crate::config::load_repo_defaults();
        let mut defaults = base.clone();
        defaults.worktree_storage = WorktreeStorage::InsideRepo;
        crate::config::save_repo_defaults(base, defaults).unwrap();
        crate::settings_changes::publish_change(&state, "repo_defaults", true);
        assert!(
            !crate::worktree::get_worktree_paths_cached(&state, &repo)
                .unwrap()
                .worktree_paths
                .contains_key("pooled")
        );
        assert!(
            !cached_worktree_paths(&state, repo.clone())
                .await
                .unwrap()
                .worktree_paths
                .contains_key("pooled")
        );

        let settings = RepoSettingsMap {
            repos: HashMap::from([(
                repo.clone(),
                RepoSettingsEntry {
                    path: repo.clone(),
                    worktree_storage: Some(WorktreeStorage::Sibling),
                    ..Default::default()
                },
            )]),
        };
        crate::config::save_repo_settings(Default::default(), settings.clone()).unwrap();
        crate::settings_changes::publish_change(&state, "repositories", true);
        assert!(
            cached_worktree_paths(&state, repo.clone())
                .await
                .unwrap()
                .worktree_paths
                .contains_key("pooled")
        );
        let cached = state.git_cache.worktree_paths.get(&repo).unwrap();
        crate::config::save_repo_settings(settings.clone(), settings.clone()).unwrap();
        crate::settings_changes::publish_change(&state, "repositories", true);
        assert!(Arc::ptr_eq(
            &cached,
            &state.git_cache.worktree_paths.get(&repo).unwrap()
        ));

        crate::config::save_repo_settings(settings, Default::default()).unwrap();
        crate::settings_changes::publish_change(&state, "repositories", true);
        assert!(
            !crate::worktree::get_worktree_paths_cached(&state, &repo)
                .unwrap()
                .worktree_paths
                .contains_key("pooled")
        );
    }

    fn labelled_repo(branch: &str) -> (tempfile::TempDir, String, tempfile::TempDir) {
        let (dir, path) = setup_test_repo_with_commit();
        let repo = path.to_string_lossy().to_string();
        git_cmd(&path)
            .args(["branch", branch])
            .run()
            .expect("branch");
        let config = tempfile::TempDir::new().expect("config dir");
        (dir, repo, config)
    }

    fn seed_label(repo: &str, branch: &str, label: &str) {
        let mut map = crate::config::RepoSettingsMap::default();
        map.repos.insert(
            repo.to_string(),
            crate::config::RepoSettingsEntry {
                path: repo.to_string(),
                ..Default::default()
            },
        );
        crate::config::save_repo_settings(Default::default(), map).expect("seed settings");
        crate::config::set_branch_label(repo.to_string(), branch.to_string(), Some(label.into()))
            .expect("seed label");
    }

    fn labels(repo: &str) -> HashMap<String, String> {
        crate::config::load_repo_settings().repos[repo]
            .branch_labels
            .clone()
    }

    /// B15: the label stayed under the old name and vanished from the renamed row.
    #[test]
    #[serial_test::serial]
    fn renaming_a_branch_moves_its_label() {
        let (_dir, repo, config) = labelled_repo("feat/a");
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        seed_label(&repo, "feat/a", "X");

        rename_branch_with_label(&repo, "feat/a", "feat/a2").expect("rename");

        assert_eq!(
            labels(&repo),
            HashMap::from([("feat/a2".into(), "X".into())])
        );
    }

    /// C3: the toolbar path renamed `main`; the sidebar refuses it.
    #[test]
    #[serial_test::serial]
    fn the_main_branch_is_not_renamed() {
        let (_dir, repo, config) = labelled_repo("feat/a");
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let main = tuic_git::test_fixtures::base_branch_of(Path::new(&repo));

        let err = rename_branch_with_label(&repo, &main, "trunk").expect_err("must refuse");

        assert!(err.contains("main branch"), "{err}");
        assert!(
            git_cmd(Path::new(&repo))
                .args(["rev-parse", "--verify", &main])
                .run()
                .is_ok(),
            "the branch must still exist"
        );
    }

    /// Catches a Gix discovery failure poisoning the shared inventory cache with an empty success.
    #[test]
    fn discovery_2157_error_does_not_cache_empty_inventory() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir
            .path()
            .join("not-a-repository")
            .to_string_lossy()
            .into_owned();
        let state = crate::state::tests_support::make_test_app_state();
        let error = crate::worktree::get_worktree_paths_cached(&state, &repo).unwrap_err();
        assert!(error.contains("Worktree discovery failed"), "{error}");
        assert!(
            state.git_cache.worktree_paths.get(&repo).is_none(),
            "discovery error was cached as an empty success"
        );
        std::fs::create_dir_all(&repo).unwrap();
        git_cmd(Path::new(&repo))
            .args(["init", "-b", "recovered"])
            .run()
            .unwrap();
        let recovered = crate::worktree::get_worktree_paths_cached(&state, &repo).unwrap();
        assert!(
            recovered.worktree_paths.contains_key("recovered"),
            "retry after repository repair must not reuse an empty inventory"
        );
    }

    /// Catches cache/DTO boundaries discarding duplicate and missing-registration diagnostics.
    #[tokio::test]
    async fn discovery_2157_structure_and_summary_keep_diagnostics() {
        let (_dir, path) = setup_test_repo_with_commit();
        let linked = tempfile::tempdir().unwrap();
        let branch = git_cmd(&path)
            .args(["branch", "--show-current"])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_string();
        let duplicate = linked.path().join("duplicate");
        git_cmd(&path)
            .args([
                "worktree",
                "add",
                "--force",
                duplicate.to_str().unwrap(),
                &branch,
            ])
            .run()
            .unwrap();
        let missing = linked.path().join("missing");
        git_cmd(&path)
            .args([
                "worktree",
                "add",
                "-b",
                "missing-work",
                missing.to_str().unwrap(),
            ])
            .run()
            .unwrap();
        std::fs::remove_dir_all(&missing).unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let repo = path.to_string_lossy().into_owned();
        let structure = get_repo_structure_impl(&state, repo.clone()).await.unwrap();
        assert_eq!(structure.inventory.worktree_diagnostics.len(), 2);
        assert!(
            structure
                .inventory
                .worktree_diagnostics
                .iter()
                .any(
                    |row| row.state == crate::worktree::WorktreeDiagnosticState::Missing
                        && Path::new(&row.path) == missing
                )
        );
        assert!(
            structure
                .inventory
                .worktree_diagnostics
                .iter()
                .any(|row| row.state == crate::worktree::WorktreeDiagnosticState::DuplicateBranch)
        );
        let summary = get_repo_summary_impl(&state, repo).await.unwrap();
        assert_eq!(
            summary.structure.inventory.worktree_diagnostics,
            structure.inventory.worktree_diagnostics
        );
    }

    /// Catches dropping detached inventory at the cached structure/summary boundary.
    #[tokio::test]
    async fn discovery_2156_structure_and_summary_keep_detached_metadata() {
        let (_dir, path) = setup_test_repo_with_commit();
        let linked = tempfile::tempdir().unwrap();
        let checkout = linked.path().join("detached-visible");
        git_cmd(&path)
            .args(["worktree", "add", "--detach", checkout.to_str().unwrap()])
            .run()
            .unwrap();
        let expected_head = git_cmd(&checkout)
            .args(["rev-parse", "HEAD"])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_string();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let repo = path.to_string_lossy().into_owned();
        let structure = get_repo_structure_impl(&state, repo.clone()).await.unwrap();
        assert_eq!(structure.inventory.detached_worktrees.len(), 1);
        assert_eq!(
            structure.inventory.detached_worktrees[0].head,
            expected_head
        );
        assert_eq!(
            structure.inventory.detached_worktrees[0].directory_name,
            "detached-visible"
        );
        assert!(
            !structure
                .inventory
                .worktree_paths
                .values()
                .any(|w| Path::new(&w.path) == checkout)
        );
        let summary = get_repo_summary_impl(&state, repo).await.unwrap();
        assert_eq!(
            summary.structure.inventory.detached_worktrees,
            structure.inventory.detached_worktrees
        );
        let wire = serde_json::to_value(&structure).unwrap();
        let object = wire.as_object().unwrap();
        // inventory (3 flattened fields) + merged_branches + cleanup_keeps (3282-afeb).
        assert_eq!(object.len(), 5);
        assert!(wire["worktree_paths"].is_object());
        assert!(wire["cleanup_keeps"].is_object());
        assert_eq!(wire["detached_worktrees"][0]["head"], expected_head);
        assert_eq!(
            wire["detached_worktrees"][0]["directory_name"],
            "detached-visible"
        );
        assert_eq!(wire["worktree_diagnostics"], serde_json::json!([]));
        assert!(wire["merged_branches"].is_array());
    }

    async fn check_external_removal(via_git: bool) {
        let scratch = tempfile::tempdir().unwrap();
        // The test temp root is already physical; canonicalize would add a verbatim
        // prefix on Windows, under which `git worktree add` cannot create directories.
        let root = scratch.path().to_path_buf();
        let path = root.join("repo");
        std::fs::create_dir(&path).unwrap();
        let git = |args: &[&str]| git_cmd(&path).args(args).run().unwrap();
        git(&["init", "-b", "main"]);
        git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "--no-gpg-sign",
            "-m",
            "seed",
        ]);
        for branch in ["gone", "survivor"] {
            git(&[
                "worktree",
                "add",
                "-b",
                branch,
                root.join(branch).to_str().unwrap(),
            ]);
        }
        let repo = path.to_string_lossy().into_owned();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let initial = get_repo_structure_impl(&state, repo.clone()).await.unwrap();
        let gone = &initial.inventory.worktree_paths["gone"].path;
        let mut events = state.event_bus.subscribe();
        crate::repo_watcher::start_watching(&repo, &state).unwrap();
        assert!(get_repo_info_cached(&state, gone).is_git_repo);
        if via_git {
            git(&["worktree", "remove", gone]);
        } else {
            std::fs::remove_dir_all(gone).unwrap();
        }
        let changed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let crate::state::AppEvent::RepoChanged { repo_path, kind } =
                    events.recv().await.unwrap()
                    && repo_path == repo
                {
                    break kind;
                }
            }
        })
        .await;
        crate::repo_watcher::stop_watching(&repo, &state);
        assert_eq!(
            changed.unwrap(),
            crate::repo_watcher::RepoChangeKind::GitState
        );
        assert!(
            !get_repo_info_cached(&state, gone).is_git_repo,
            "stale checkout probe"
        );
        let fresh = get_repo_structure_impl(&state, repo).await.unwrap();
        assert!(!fresh.inventory.worktree_paths.contains_key("gone"));
        assert!(fresh.inventory.worktree_paths.contains_key("survivor"));
        assert_eq!(
            fresh.inventory.worktree_diagnostics.len(),
            usize::from(!via_git)
        );
    }

    #[tokio::test]
    async fn external_worktree_git_remove_refreshes_inventory_and_checkout_probe() {
        check_external_removal(true).await;
    }

    #[tokio::test]
    async fn external_worktree_folder_deletion_keeps_missing_registration_diagnostic() {
        check_external_removal(false).await;
    }

    /// Catches a sibling branch switch leaving the cached sidebar on the old
    /// branch when its ref survives and unrelated prunable registrations remain.
    #[tokio::test]
    async fn sidebar_2351_switch_with_retained_ref_and_prunable_checkouts() {
        let run_git = |cwd: &Path, args: &[&str]| git_cmd(cwd).args(args).run().unwrap().stdout;
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("work/agent2");
        std::fs::create_dir_all(&path).unwrap();
        run_git(&path, &["init", "-b", "main"]);
        run_git(&path, &["config", "user.name", "Test"]);
        run_git(&path, &["config", "user.email", "test@example.com"]);
        run_git(&path, &["config", "commit.gpgsign", "false"]);
        run_git(&path, &["commit", "--allow-empty", "-m", "seed"]);
        // Recorded from Roberto's complete porcelain. Relocate absolute roots
        // and synthesize objects while preserving names, shared HEAD groups,
        // lock reason, external checkouts, nesting and missing registrations.
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "fixtures/worktrees/2351-roberto-topology.json"
        ))
        .unwrap();
        let entries = fixture["entries"].as_array().unwrap();
        let old = fixture["old_branch"].as_str().unwrap();
        let new = fixture["switched_branch"].as_str().unwrap();
        let mut heads = HashMap::new();
        for source in std::iter::once(fixture["old_head"].as_str().unwrap())
            .chain(entries.iter().map(|entry| entry["head"].as_str().unwrap()))
        {
            heads.entry(source).or_insert_with(|| {
                run_git(
                    &path,
                    &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", source],
                )
                .trim()
                .to_string()
            });
        }
        run_git(
            &path,
            &[
                "reset",
                "--hard",
                &heads[entries[0]["head"].as_str().unwrap()],
            ],
        );
        run_git(
            &path,
            &["branch", old, &heads[fixture["old_head"].as_str().unwrap()]],
        );
        for entry in entries.iter().skip(1) {
            let checkout = scratch.path().join(entry["path"].as_str().unwrap());
            std::fs::create_dir_all(checkout.parent().unwrap()).unwrap();
            let checkout_str = checkout.to_str().unwrap();
            let head = &heads[entry["head"].as_str().unwrap()];
            if let Some(branch) = entry["branch"].as_str() {
                run_git(&path, &["branch", branch, head]);
                let initial_branch = if branch == new { old } else { branch };
                run_git(&path, &["worktree", "add", checkout_str, initial_branch]);
            } else {
                run_git(&path, &["worktree", "add", "--detach", checkout_str, head]);
            }
            if let Some(reason) = entry["locked"].as_str() {
                run_git(
                    &path,
                    &["worktree", "lock", "--reason", reason, checkout_str],
                );
            }
            if entry["prunable"].as_bool().unwrap() {
                std::fs::remove_dir_all(checkout).unwrap();
            }
        }
        let checkout = scratch.path().join("work/agent2__wt/poc-00001-slack-flap");
        let porcelain = run_git(&path, &["worktree", "list", "--porcelain"]);
        assert_eq!(
            porcelain.matches("worktree ").count(),
            entries.len(),
            "{porcelain}"
        );
        assert_eq!(porcelain.matches("prunable ").count(), 4, "{porcelain}");
        assert!(
            porcelain
                .contains("locked User requested endpoint-risk WIP preservation and later rework")
        );
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let repo = path.to_string_lossy().into_owned();
        let initial = get_repo_structure_impl(&state, repo.clone()).await.unwrap();
        assert!(initial.inventory.worktree_paths.contains_key(old));
        assert_eq!(initial.inventory.worktree_diagnostics.len(), 4);
        let mut events = state.event_bus.subscribe();
        crate::repo_watcher::start_watching(&repo, &state).unwrap();
        // Both refs already exist at the same commit. Repeating the switch
        // primes the main-checkout fingerprint, then proves a sibling HEAD
        // event bypasses it without a ref creation or main-checkout change.
        let refreshed = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            let mut fresh = initial;
            for branch in [new, old, new] {
                run_git(&checkout, &["switch", branch]);
                loop {
                    if let Ok(crate::state::AppEvent::RepoChanged { repo_path, .. }) =
                        events.recv().await
                        && repo_path == repo
                    {
                        fresh = get_repo_structure_impl(&state, repo.clone()).await.unwrap();
                        if fresh.inventory.worktree_paths.contains_key(branch) {
                            break;
                        }
                    }
                }
            }
            fresh
        })
        .await;
        crate::repo_watcher::stop_watching(&repo, &state);
        let fresh = refreshed.expect("branch switch must invalidate the cached sidebar inventory");
        assert!(!fresh.inventory.worktree_paths.contains_key(old));
        assert_eq!(fresh.inventory.worktree_paths[new].branch, new);
        assert_eq!(
            Path::new(&fresh.inventory.worktree_paths[new].path),
            checkout
        );
        assert_eq!(fresh.inventory.worktree_diagnostics.len(), 4);
        assert_eq!(fresh.inventory.worktree_paths.len(), 8);
        assert_eq!(fresh.inventory.detached_worktrees.len(), 7);
        for entry in entries {
            if let Some(branch) = entry["branch"].as_str() {
                assert_eq!(
                    Path::new(&fresh.inventory.worktree_paths[branch].path),
                    scratch.path().join(entry["path"].as_str().unwrap())
                );
            }
        }

        assert!(tuic_git::worktree::resolve_removable_workspace(&path, old).is_err());
        tuic_git::worktree::remove_worktree_by_workspace_id(&repo, new, false, None, false)
            .expect("the current sidebar row must be removable");
        assert!(!checkout.exists());
        assert_ne!(
            run_git(&path, &["for-each-ref", &format!("refs/heads/{old}")]),
            ""
        );
    }

    /// Progressive loading splits one refresh into `get_repo_structure` (phase 1)
    /// then `get_repo_diff_stats` (phase 2), and both need the branch→path map.
    /// Each was forking `git worktree list` for itself, so every repo-changed
    /// bump paid for the same read twice — while `git_cache.worktree_paths`,
    /// invalidated by exactly that event, sat unused by both.
    #[tokio::test]
    async fn repo_structure_and_diff_stats_share_one_worktree_paths_read() {
        let (_dir, path) = setup_test_repo_with_commit();
        let repo = path.to_string_lossy().to_string();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let structure = get_repo_structure_impl(&state, repo.clone())
            .await
            .expect("structure");
        assert!(
            !structure.inventory.worktree_paths.is_empty(),
            "phase 1 must read the worktree paths"
        );

        // Poisoning the shared entry makes reuse observable: a phase 2 that forks
        // git again would report the repo's real branch, never this sentinel.
        state.git_cache.worktree_paths.insert(
            repo.clone(),
            Arc::new(crate::worktree::WorktreeInventory {
                worktree_paths: HashMap::from([(
                    "sentinel-id".to_string(),
                    crate::worktree::WorkspaceWorktree {
                        creator_session: None,
                        branch: "sentinel-branch".to_string(),
                        path: repo.clone(),
                        kind: crate::worktree::WorkspaceKind::Worktree,
                        warm_artifacts: None,
                        lifecycle_status: None,
                    },
                )]),
                detached_worktrees: Vec::new(),
                worktree_diagnostics: Vec::new(),
            }),
        );

        let stats = get_repo_diff_stats_impl(&state, repo.clone())
            .await
            .expect("diff stats");
        assert!(
            stats.last_commit_ts.contains_key("sentinel-branch"),
            "phase 2 must reuse phase 1's worktree paths, got {:?}",
            stats.last_commit_ts.keys().collect::<Vec<_>>()
        );
    }
    /// Catches the startup structure snapshot classifying every local branch: it
    /// must flag a merged workspace branch and leave other branches to the Git
    /// panel's own `get_merged_branches` call (#3021-3a69).
    #[tokio::test]
    async fn repo_structure_reports_merged_state_for_workspace_branches_only() {
        let (_dir, path) = setup_test_repo_with_commit();
        let git = |args: &[&str]| {
            git_cmd(&path).args(args).run().unwrap();
        };
        for branch in ["merged-workspace", "merged-elsewhere"] {
            git(&["branch", branch]);
        }
        std::fs::write(path.join("advance.txt"), "default moves on\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "advance"]);
        for branch in ["merged-workspace", "merged-elsewhere"] {
            git(&["checkout", "-q", branch]);
            std::fs::write(path.join(format!("{branch}.txt")), "own\n").unwrap();
            git(&["add", "."]);
            git(&["commit", "-q", "-m", branch]);
            git(&["checkout", "-q", "-"]);
            git(&["merge", "-q", "--no-edit", "--no-ff", branch]);
        }
        let linked = tempfile::tempdir().unwrap();
        git(&[
            "worktree",
            "add",
            linked.path().join("ws").to_str().unwrap(),
            "merged-workspace",
        ]);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let repo = path.to_string_lossy().into_owned();

        let structure = get_repo_structure_impl(&state, repo.clone()).await.unwrap();
        let cached = state
            .git_cache
            .workspace_merged_branches
            .get(&repo)
            .unwrap();
        let summary = get_repo_summary_impl(&state, repo.clone()).await.unwrap();
        let inventory = state.git_cache.worktree_paths.get(&repo).unwrap();
        let stats = state.git_cache.repo_diff_stats.get(&repo).unwrap();
        assert!(Arc::ptr_eq(&inventory, &structure.inventory));
        assert!(Arc::ptr_eq(&inventory, &summary.structure.inventory));
        assert!(Arc::ptr_eq(&stats, &summary.stats));
        assert!(Arc::ptr_eq(&cached, &structure.merged_branches));
        assert!(Arc::ptr_eq(&cached, &summary.structure.merged_branches));
        let expected = serde_json::json!(["merged-workspace"]);
        assert_eq!(
            serde_json::to_value(structure).unwrap()["merged_branches"],
            expected
        );
        assert_eq!(
            serde_json::to_value(summary).unwrap()["merged_branches"],
            expected
        );
        let mut all = get_merged_branches_impl(&path).unwrap();
        all.sort();
        assert_eq!(all, vec!["merged-elsewhere", "merged-workspace"]);
    }

    /// `update_from_base` with the merge strategy must merge a diverged base even
    /// when `merge.ff=only` and the checked-out branch's `mergeOptions` say
    /// `--ff-only`: the explicit `--ff` it forwards is the last word.
    #[test]
    fn update_from_base_merge_succeeds_on_diverged_history_under_ff_only() {
        let (_dir, path) = setup_test_repo_with_commit();
        let repo = path.to_string_lossy().to_string();
        let git = |args: &[&str]| {
            git_cmd(&path).args(args).run().unwrap();
        };
        git(&["branch", "-M", "main"]);
        git(&["checkout", "-b", "feat"]);
        std::fs::write(path.join("feat.txt"), "feat").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "feat work"]);
        git(&["checkout", "main"]);
        std::fs::write(path.join("main.txt"), "main").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "main moves on"]);
        git(&["checkout", "feat"]);
        git(&["config", "branch.feat.tuicommander-base", "main"]);
        git(&["config", "merge.ff", "only"]);
        git(&["config", "branch.feat.mergeOptions", "--ff-only"]);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let msg = update_from_base_impl(&state, &repo, "feat", Some("merge"))
            .unwrap_or_else(|e| panic!("diverged merge under --ff-only: {e}"));
        assert_eq!(msg, "Merged main into feat");
        assert!(path.join("main.txt").exists());
        assert!(path.join("feat.txt").exists());
        let parents = git_cmd(&path)
            .args(["rev-list", "--parents", "-n", "1", "HEAD"])
            .run()
            .unwrap()
            .stdout
            .split_whitespace()
            .count()
            - 1;
        assert_eq!(parents, 2, "a diverged merge makes a merge commit");
    }

    // Catches a cached sidebar dirty badge surviving watcher invalidation.
    #[tokio::test]
    async fn monitoring_gitpoll_diff_cache_refreshes_dirty_badges_after_invalidation() {
        let (_dir, path) = setup_test_repo_with_commit();
        let repo = path.to_string_lossy().to_string();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let first = get_repo_diff_stats_impl(&state, repo.clone())
            .await
            .unwrap();
        assert_eq!(
            first.workspace_statuses.len(),
            1,
            "fixture has one workspace"
        );
        assert!(
            first
                .workspace_statuses
                .values()
                .all(|status| status.dirty_files == Some(0))
        );
        std::fs::write(path.join("new-untracked.txt"), "dirty").unwrap();
        state.invalidate_repo_caches(&repo);
        let (a, b) = tokio::join!(
            get_repo_diff_stats_impl(&state, repo.clone()),
            get_repo_diff_stats_impl(&state, repo.clone()),
        );
        for stats in [a.unwrap(), b.unwrap()] {
            assert_eq!(
                stats.workspace_statuses.keys().collect::<Vec<_>>(),
                first.workspace_statuses.keys().collect::<Vec<_>>(),
                "refresh must preserve the fixture workspace"
            );
            assert!(
                stats
                    .workspace_statuses
                    .values()
                    .all(|status| status.dirty_files == Some(1))
            );
        }
    }

    // Catches: a policy edit that rejects an argument vector the frontend still sends
    // (every `run_git_command` caller in src/, inventoried in story 1460-9ed8), or that
    // admits a global option before the subcommand or a generic branch deletion.
    #[test]
    fn git_option_policy_accepts_every_frontend_argument_vector_and_rejects_global_options() {
        let vec_of = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        for accepted in [
            vec!["pull"],
            vec!["pull", "--ff-only"],
            vec!["push"],
            vec!["push", "-u", "origin", "feature/x"],
            vec!["push", "origin", "--delete", "feature/x"],
            vec!["fetch", "--all"],
            vec!["fetch", "origin", "feature/x"],
            vec!["stash"],
            vec!["stash", "push"],
            vec!["stash", "pop"],
            vec!["merge", "origin/feature"],
            vec!["rebase", "origin/feature"],
            vec!["status", "--porcelain"],
            vec!["diff", "--name-status", "main...feature"],
            vec!["push", "--force-with-lease", "origin", "main"],
            vec!["pull", "--rebase"],
            vec!["stash", "push", "-m", "x"],
            vec!["branch", "--list", "-v"],
            vec!["branch", "-m", "old", "new"],
            vec!["tag", "-d", "v1"],
        ] {
            assert_eq!(
                validate_git_command_args(&vec_of(&accepted)),
                Ok(()),
                "{accepted:?}"
            );
        }
        for rejected in [
            vec!["branch", "-D", "main"],
            vec!["branch", "--delete=main"],
            vec!["branch", "-r", "--d", "origin/x"],
            vec!["branch", "--format", "--", "-D", "x"],
            vec!["branch", "-M", "a", "b"],
            vec!["branch", "-C", "a", "b"],
            vec!["branch", "-m", "--force", "a", "b"],
            vec!["branch", "-m", "--fo", "a", "b"],
            vec!["branch", "-f", "x", "main"],
            vec!["-c", "core.pager=x", "status"],
            vec!["--exec-path=x", "status"],
            vec!["-C", "..", "status"],
            vec!["worktree", "remove", "x"],
            vec![],
        ] {
            assert!(
                validate_git_command_args(&vec_of(&rejected)).is_err(),
                "{rejected:?}"
            );
        }
    }
}
