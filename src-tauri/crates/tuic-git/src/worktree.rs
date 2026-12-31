use crate::git_cli::{FETCH_TIMEOUT, git_cmd};
use crate::git_reads::git_reads;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
use tuic_ipc::paths::CanonicalPath as _;

/// Represents a git worktree
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub name: String,
    pub path: PathBuf,
    pub branch: Option<String>,
    pub base_repo: PathBuf,
}

type WarmEntry = (u64, serde_json::Value, Arc<std::sync::Mutex<()>>);
static WARM_STATES: LazyLock<dashmap::DashMap<String, WarmEntry>> =
    LazyLock::new(dashmap::DashMap::new);
static NEXT_WARM_TOKEN: AtomicU64 = AtomicU64::new(1);

fn warm_key(path: &Path) -> String {
    let parent = path.parent().unwrap_or(path);
    tuic_ipc::paths::canonicalize_verbatim(parent)
        .unwrap_or_else(|_| parent.to_path_buf())
        .join(path.file_name().unwrap_or_default())
        .to_string_lossy()
        .into_owned()
}

pub fn begin_warm(path: &Path) -> u64 {
    let token = NEXT_WARM_TOKEN.fetch_add(1, Ordering::Relaxed);
    WARM_STATES.insert(
        warm_key(path),
        (
            token,
            serde_json::json!({"status": "pending"}),
            Arc::new(std::sync::Mutex::new(())),
        ),
    );
    token
}

pub fn finish_warm(path: &Path, token: u64, status: serde_json::Value) {
    if let Some(mut current) = WARM_STATES.get_mut(&warm_key(path))
        && current.0 == token
    {
        current.1 = status;
    }
}

pub fn clear_warm(path: &Path) {
    WARM_STATES.remove(&warm_key(path));
}

pub fn warm_lock(path: &Path) -> Option<Arc<std::sync::Mutex<()>>> {
    WARM_STATES
        .get(&warm_key(path))
        .map(|state| Arc::clone(&state.2))
}

pub fn warm_token_is_current(path: &Path, token: u64) -> bool {
    WARM_STATES
        .get(&warm_key(path))
        .is_some_and(|state| state.0 == token)
}

#[cfg(test)]
pub fn spawn_background_warm(
    source: PathBuf,
    destination: PathBuf,
    token: u64,
    warm: impl FnOnce(&Path, &Path) -> crate::cow::WarmingReport + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    tokio::task::spawn_blocking(move || {
        finish_background_warm_blocking(source, destination, token, warm)
    })
}

/// Complete a warm task after the app adapter schedules it on a blocking pool.
pub fn finish_background_warm_blocking(
    source: PathBuf,
    destination: PathBuf,
    token: u64,
    warm: impl FnOnce(&Path, &Path) -> crate::cow::WarmingReport + Send + 'static,
) {
    let Some(lock) = warm_lock(&destination) else {
        return;
    };
    let _guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !warm_token_is_current(&destination, token) {
        return;
    }
    let report = warm(&source, &destination);
    let status = if report.warnings.is_empty() {
        serde_json::json!({"status": "done"})
    } else {
        serde_json::json!({"status": "failed", "reason": report.warnings.join("; ")})
    };
    finish_warm(&destination, token, status);
    for warning in report.warnings {
        tracing::warn!(source = "worktree", worktree = %destination.display(), "background warm failed: {warning}");
    }
}

pub fn warm_status(path: &Path) -> serde_json::Value {
    WARM_STATES
        .get(&warm_key(path))
        .map(|state| state.1.clone())
        .unwrap_or_else(|| serde_json::json!({"status": "done"}))
}

/// Classification of a failed `git worktree add` based on its stderr, used to
/// decide how `create_worktree_internal` should recover.
///
/// Git emits several distinct "already exists" failures from `worktree add` and
/// they require different handling — a single `contains("already exists")` guard
/// conflates them and can swallow a hard failure as success.
#[derive(Debug, PartialEq, Eq)]
enum WorktreeAddFailure {
    /// The destination PATH (or registered worktree) already exists / is already
    /// checked out / already used by another worktree. A real worktree directory
    /// may genuinely exist here → caller may treat it as idempotent, but MUST
    /// verify the directory is present before returning Ok.
    PathExists,
    /// A branch with the requested name already exists, so `-b <branch>` failed.
    /// No worktree directory was created → caller must recover (retry without
    /// `-b` to check the existing branch out into a new worktree).
    BranchExists,
    /// Any other failure → propagate as an error.
    Other,
}

/// Classify a `git worktree add` failure from its stderr. Pure function so the
/// branching logic can be unit-tested without invoking real git.
fn classify_worktree_add_failure(stderr: &str) -> WorktreeAddFailure {
    // Branch collision: git says e.g. "fatal: a branch named 'X' already exists".
    // Check this FIRST — it also contains "already exists", so the broader
    // path-exists check below would otherwise misclassify it.
    if stderr.contains("a branch named") && stderr.contains("already exists") {
        return WorktreeAddFailure::BranchExists;
    }
    // Path / worktree already present: "'<path>' already exists",
    // "is already checked out", "already used by worktree".
    if stderr.contains("already exists")
        || stderr.contains("already checked out")
        || stderr.contains("already used by worktree")
    {
        return WorktreeAddFailure::PathExists;
    }
    WorktreeAddFailure::Other
}

// `find_worktree_path_for_branch` was deleted with #726-5ac7. It returned the
// FIRST porcelain block carrying a branch, which is the whole bug: with two
// workspaces on one branch every caller silently got the wrong directory. Its
// replacement is `resolve_workspace`, keyed by workspace id. Do not reintroduce
// a branch-keyed path lookup — resolve an id and read `.branch` off the record.

#[derive(Clone, Serialize, Deserialize)]
pub struct WorktreeConfig {
    pub task_name: String,
    pub base_repo: String,
    pub branch: Option<String>,
    pub create_branch: bool,
}

#[derive(Clone, Serialize)]
pub struct WorktreeResult {
    pub session_id: String,
    pub worktree_path: String,
    pub branch: Option<String>,
}

/// Directory name for a task, refusing names that would resolve to the worktrees
/// root itself (empty, or sanitizing to nothing): that root has no `.git`, so
/// stale-directory cleanup would delete every linked checkout under it.
fn worktree_dir_name(task_name: &str) -> Result<String, String> {
    let name = sanitize_name(task_name);
    if name.is_empty() || name.chars().all(|c| c == '-') {
        return Err(format!("Invalid worktree name '{task_name}'"));
    }
    Ok(name)
}

/// Sanitize task name for use as directory name
pub fn sanitize_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .to_lowercase()
}

/// Create a git worktree for a task.
///
/// `base_ref` optionally specifies the starting commit/branch for new worktrees
/// (e.g., "main" or "origin/develop"). When `None`, git uses HEAD.
pub fn create_worktree_internal(
    worktrees_dir: &Path,
    config: &WorktreeConfig,
    base_ref: Option<&str>,
) -> Result<WorktreeInfo, String> {
    // Resolve before any filesystem or ref mutation, including branch-collision
    // recovery. The original ref below retains Git's upstream-tracking behavior.
    let resolved_base = if config.create_branch {
        base_ref
            .map(|base| {
                fetch_if_remote(&config.base_repo, base)?;
                git_cmd(Path::new(&config.base_repo))
                    .args([
                        "rev-parse",
                        "--verify",
                        "--end-of-options",
                        &format!("{base}^{{commit}}"),
                    ])
                    .run()
                    .map(|out| out.stdout.trim().to_owned())
                    .map_err(|error| format!("Cannot resolve worktree base '{base}': {error}"))
            })
            .transpose()?
    } else {
        None
    };
    let worktree_name = worktree_dir_name(&config.task_name)?;
    let worktree_path = worktrees_dir.join(&worktree_name);

    // Check if worktree already exists (idempotent return — stale cleanup is caller's responsibility).
    // Detached HEAD (actual_branch == None) is NOT treated as stale: it's a transient state during
    // rebase/bisect/`git checkout <sha>` on a worktree we created. Forcing cleanup there would
    // destroy an agent's in-progress work.
    if worktree_path.exists() {
        if !worktree_path.join(".git").exists() {
            return Err(format!(
                "{STALE_DIR_PREFIX} directory '{}' is not a Git checkout",
                worktree_path.display()
            ));
        }
        let actual_branch = crate::git::read_branch_from_head(&worktree_path);
        if let Some(ref expected) = config.branch
            && let Some(ref actual) = actual_branch
            && actual.as_str() != expected.as_str()
        {
            return Err(format!(
                "{STALE_DIR_PREFIX} directory '{}' is checked out on branch '{}', not '{}'",
                worktree_path.display(),
                actual,
                expected,
            ));
        }
        // Fall back to config.branch when actual_branch is None (detached HEAD):
        // the worktree was created for `config.branch`, the detach is transient, and
        // the JS layer's `BranchState` keys on `result.branch: string` — returning
        // `null` would corrupt the store. The branch field reflects logical
        // ownership, not the live HEAD state.
        return Ok(WorktreeInfo {
            name: worktree_name,
            path: worktree_path,
            branch: actual_branch.or_else(|| config.branch.clone()),
            base_repo: PathBuf::from(&config.base_repo),
        });
    }

    // Ensure worktrees directory exists
    std::fs::create_dir_all(worktrees_dir)
        .map_err(|e| format!("Failed to create worktrees directory: {e}"))?;

    // Build git worktree add command
    let base_repo_path = PathBuf::from(&config.base_repo);
    // Git rewrites separators internally; a verbatim Windows prefix would
    // become //?/ and be rejected as an invalid destination.
    let wt_path_str = tuic_core::path_spelling::portable_spelling(&worktree_path.to_string_lossy());
    // --quiet suppresses git's own checkout progress lines ("Updating files: X% (N/M)")
    // that would otherwise appear in the controlling terminal. Hooks still run normally.
    let mut args: Vec<String> = vec!["worktree".into(), "add".into(), "--quiet".into()];

    if config.create_branch
        && let Some(ref branch) = config.branch
    {
        args.push("-b".into());
        args.push(branch.clone());
    }

    // End-of-options guard: the branch/start-point below is attacker-influenced
    // (e.g. a PR head_ref), so `--` forces git to treat it as a ref, not an option.
    args.push("--".into());
    args.push(wt_path_str.clone());

    if let Some(ref branch) = config.branch
        && !config.create_branch
    {
        args.push(branch.clone());
    }

    // Append base_ref as start-point when creating a new branch
    if config.create_branch
        && let Some(start_point) = base_ref
    {
        args.push(start_point.to_owned());
    }

    let args_str: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match git_cmd(&base_repo_path).args(&args_str).run() {
        Ok(_) => {}
        Err(crate::git_cli::GitError::NonZeroExit { ref stderr, .. }) => {
            match classify_worktree_add_failure(stderr) {
                WorktreeAddFailure::BranchExists => {
                    // `-b <branch>` failed because the branch already exists, but
                    // NO worktree was created. The user intent ("give me a worktree
                    // for this branch") is still satisfiable: retry without `-b` to
                    // check the existing branch out into a fresh worktree. Only
                    // reachable when create_branch && branch is Some (that's the
                    // only way `-b` was passed), so `branch` is guaranteed present.
                    let branch = config
                        .branch
                        .as_ref()
                        .expect("BranchExists implies -b was passed, so branch is Some");
                    // Reusing a branch is not permission to ignore an explicit
                    // start point. Never reset an existing branch to satisfy it.
                    if let Some(expected) = &resolved_base {
                        let actual = rev_at(&base_repo_path, &format!("refs/heads/{branch}"))?;
                        if &actual != expected {
                            return Err(format!(
                                "Existing branch '{branch}' is at {actual}, not requested base {expected}"
                            ));
                        }
                    }
                    let retry_args = [
                        "worktree",
                        "add",
                        "--quiet",
                        "--",
                        &wt_path_str,
                        branch.as_str(),
                    ];
                    if let Err(e) = git_cmd(&base_repo_path).args(retry_args).run() {
                        return Err(format!(
                            "Git worktree failed: branch '{branch}' already exists and could not be checked out into a new worktree: {e}"
                        ));
                    }
                    // Retry creates the dir at config.branch — fall through to the
                    // success return below.
                }
                WorktreeAddFailure::PathExists => {
                    // A path/worktree already exists. Defensive fail-loud: only treat
                    // this as idempotent if the directory is genuinely present on disk.
                    if !worktree_path.exists() {
                        return Err(format!(
                            "Git worktree failed: git reported '{}' already exists but no worktree directory is present: {stderr}",
                            worktree_path.display(),
                        ));
                    }
                    let actual_branch = crate::git::read_branch_from_head(&worktree_path);
                    // Mirror the earlier idempotent-path STALE_DIR check: only treat a
                    // KNOWN-mismatched branch as stale. Detached HEAD (None) is preserved
                    // as transient state. Use the same STALE_DIR_PREFIX so the recovery
                    // path in `create_worktree` (background cleanup + retry) handles it.
                    if let Some(ref expected) = config.branch
                        && let Some(ref actual) = actual_branch
                        && actual.as_str() != expected.as_str()
                    {
                        return Err(format!(
                            "{STALE_DIR_PREFIX} directory '{}' already exists and is checked out on branch '{}', not '{}'",
                            worktree_path.display(),
                            actual,
                            expected,
                        ));
                    }
                    return Ok(WorktreeInfo {
                        name: worktree_name,
                        path: worktree_path,
                        branch: actual_branch.or_else(|| config.branch.clone()),
                        base_repo: PathBuf::from(&config.base_repo),
                    });
                }
                WorktreeAddFailure::Other => {
                    return Err(crate::git_locks::describe_stale_lock(&base_repo_path)
                        .unwrap_or_else(|| {
                            format!("Git worktree failed: git exited with: {stderr}")
                        }));
                }
            }
        }
        Err(e) => {
            return Err(crate::git_locks::describe_stale_lock(&base_repo_path)
                .unwrap_or_else(|| format!("Git worktree failed: {e}")));
        }
    }

    // Persist the base ref in git config for "Update from base" support
    if let Some(ref branch) = config.branch
        && let Some(start_point) = base_ref
    {
        let _ = set_branch_base(&config.base_repo, branch, start_point);
    }

    Ok(WorktreeInfo {
        name: worktree_name,
        path: worktree_path,
        branch: config.branch.clone(),
        base_repo: PathBuf::from(&config.base_repo),
    })
}

/// Error prefix returned when a worktree is git-locked and `force` is false.
/// The JS layer checks for this prefix to show a confirmation dialog before retrying.
pub const LOCKED_WORKTREE_PREFIX: &str = "worktree_locked:";

/// Error prefix returned when trying to `git worktree remove` the main working tree.
/// The JS layer treats this as a non-fatal condition and does NOT remove the branch
/// from the store (to avoid resurrection on the next refresh).
pub const MAIN_WORKTREE_PREFIX: &str = "worktree_is_main:";

/// Error prefix returned when a worktree directory exists but is checked out on a
/// different branch than requested. The Tauri command's stale-recovery path matches
/// this prefix to trigger background cleanup + recreate. Centralised here so callers
/// don't drift on the literal string.
pub const STALE_DIR_PREFIX: &str = "STALE_DIR:";

/// Remove only an unregistered stale directory without a Git checkout.
/// Registered worktrees and orphan Git repositories are preserved, even when clean.
pub fn cleanup_stale_worktree_dir(base_repo: &str, stale_path: &Path) -> Result<(), String> {
    let listed = git_cmd(Path::new(base_repo))
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|error| format!("Cannot verify stale directory registration: {error}"))?;
    if parse_worktree_entries(&listed.stdout)
        .iter()
        .any(|entry| warm_key(Path::new(&entry.path)) == warm_key(stale_path))
        || stale_path.join(".git").exists()
    {
        return Err(format!(
            "Cannot clean stale directory '{}': registered worktree or Git checkout",
            stale_path.display()
        ));
    }

    if stale_path.exists()
        && let Err(e) = std::fs::remove_dir_all(stale_path)
    {
        return Err(format!(
            "stale dir cleanup failed for '{}': {e}",
            stale_path.display()
        ));
    }

    if stale_path.exists() {
        return Err(format!(
            "stale dir '{}' still present after cleanup",
            stale_path.display()
        ));
    }
    Ok(())
}

/// Synchronous create-with-STALE_DIR-recovery for non-Tauri callers (MCP HTTP routes,
/// `create_session_with_worktree`, etc.). Tries `create_worktree_internal`; on a
/// STALE_DIR error, runs `cleanup_stale_worktree_dir` and retries once. The retry's
/// result is returned as-is — a second STALE_DIR (e.g. TOCTOU with another caller)
/// surfaces to the caller rather than looping.
pub fn create_worktree_with_stale_recovery(
    worktrees_dir: &Path,
    config: &WorktreeConfig,
    base_ref: Option<&str>,
) -> Result<WorktreeInfo, String> {
    match create_worktree_internal(worktrees_dir, config, base_ref) {
        Ok(wt) => Ok(wt),
        Err(ref e) if e.starts_with(STALE_DIR_PREFIX) => {
            let stale_path = worktrees_dir.join(worktree_dir_name(&config.task_name)?);
            tracing::warn!(
                source = "worktree",
                stale = %stale_path.display(),
                "create_worktree_with_stale_recovery: STALE_DIR detected, cleaning up + retrying"
            );
            cleanup_stale_worktree_dir(&config.base_repo, &stale_path)?;
            create_worktree_internal(worktrees_dir, config, base_ref)
        }
        Err(e) => Err(e),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceCommitStatus {
    Unmerged,
    /// No default-branch candidate shares a commit ancestor with this branch.
    UnrelatedHistory,
    /// Not merged, but every commit exists on the branch's own remote-tracking
    /// ref, so deleting the local branch loses nothing.
    PushedUnmerged,
    /// HEAD is the default branch's tip: this workspace has no commits of its
    /// own, so it was never merged. Kept apart from `Merged` because both
    /// satisfy `merge-base --is-ancestor` and only one of them describes a
    /// history that happened.
    InSync,
    Merged,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRemovalSafety {
    Safe,
    RequiresForce,
    Unknown,
}

/// One backend-authored answer for every UI that explains or removes a
/// workspace. Optional fields mean inspection failed; unknown is never zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspaceLifecycleStatus {
    /// Count of staged, unstaged and untracked changes. Ignored files are not
    /// counted; removal also deletes those files, including warmed caches.
    pub dirty_files: Option<usize>,
    /// The registration exists but its checkout directory has disappeared.
    pub missing_checkout: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dirty_fingerprint: Option<String>,
    pub submodule_unpushed_commits: Vec<SubmoduleUnpushedCommits>,
    pub commit_status: WorkspaceCommitStatus,
    /// Which rule proved the verdict (`ancestry`, `github_pr`, ...). Absent when unproven.
    #[serde(rename = "proof_source", skip_serializing_if = "Option::is_none")]
    merge_proof: Option<String>,
    /// Exact branch tip the verdict was computed for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip: Option<String>,
    /// Exact integration base commit the tip was compared against.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    pub removal_safety: WorkspaceRemovalSafety,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubmoduleUnpushedCommits {
    pub path: String,
    pub count: usize,
}

fn rev_at(path: &Path, spec: &str) -> Result<String, String> {
    git_cmd(path)
        .args(["rev-parse", spec])
        .run()
        .map(|out| out.stdout.trim().to_string())
        .map_err(|e| format!("could not resolve {spec}: {e}"))
}

/// Resolve one revision inside this process. The merge classifier runs once per
/// local branch, so a `git rev-parse` there costs one exec (and one Defender scan
/// of the git binary) per branch and per restart (#3021-3a69).
fn quick_id(repo: &Path, spec: &str) -> Result<gix::ObjectId, String> {
    crate::git_reads::cached_repo(repo)?
        .rev_parse_single(spec)
        .map(|id| id.detach())
        .map_err(|e| format!("could not resolve {spec}: {e}"))
}

fn quick_rev(repo: &Path, spec: &str) -> Result<String, String> {
    quick_id(repo, spec).map(|id| id.to_string())
}

/// Commit of the checkout's HEAD, read without a git process.
pub fn checkout_tip(checkout: &Path) -> Result<String, String> {
    quick_rev(checkout, "HEAD")
}

fn quick_commit(repo: &Path, spec: &str) -> Result<gix::ObjectId, String> {
    quick_id(repo, &format!("{spec}^{{commit}}"))
}

/// Best merge base of two commits, `None` for unrelated histories.
fn quick_merge_base(
    repo: &Path,
    one: gix::ObjectId,
    two: gix::ObjectId,
) -> Result<Option<gix::ObjectId>, String> {
    crate::git_reads::cached_repo(repo)?
        .merge_base(one, two)
        .map(|base| base.map(|id| id.detach()))
        .map_err(|error| format!("could not inspect branch merge base: {error}"))
}

/// Reflog messages of a local branch, oldest first (creation entry first).
/// An absent or expired log is an empty list, as `git reflog show` prints nothing.
fn branch_reflog_messages(repo: &Path, branch: &str) -> Result<Vec<String>, String> {
    use gix::bstr::ByteSlice;
    let grepo = crate::git_reads::cached_repo(repo)?;
    let Some(reference) = grepo
        .try_find_reference(format!("refs/heads/{branch}").as_str())
        .map_err(|error| format!("could not inspect branch history: {error}"))?
    else {
        return Ok(Vec::new());
    };
    let mut platform = reference.log_iter();
    let Some(lines) = platform
        .all()
        .map_err(|error| format!("could not inspect branch history: {error}"))?
    else {
        return Ok(Vec::new());
    };
    lines
        .map(|line| {
            line.map(|line| line.message.to_str_lossy().into_owned())
                .map_err(|error| format!("could not inspect branch history: {error}"))
        })
        .collect()
}

pub fn dirty_files_at(path: &Path) -> Result<usize, String> {
    let status = git_cmd(path)
        .args([
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ])
        .run()
        .map_err(|e| format!("could not check the workspace for uncommitted changes: {e}"))?;
    crate::copy_provenance::inspect(path, &status.stdout).map(|(count, _)| count)
}

pub fn dirty_fingerprint_at(
    path: &Path,
) -> Result<(String, Vec<SubmoduleUnpushedCommits>), String> {
    let (_, fingerprint, modules, _) = workspace_safety_at(path)?;
    Ok((fingerprint, modules))
}

/// Read one fresh snapshot for the count, fingerprint and checkout HEAD.
fn workspace_safety_at(
    path: &Path,
) -> Result<(usize, String, Vec<SubmoduleUnpushedCommits>, String), String> {
    let status = git_cmd(path)
        .args([
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ])
        .run()
        .map_err(|e| format!("could not fingerprint worktree status: {e}"))?;
    #[cfg(any(test, feature = "test-support"))]
    let started = std::time::Instant::now();
    // `git submodule` starts a shell even when the index has no gitlinks.
    // Forty concurrent empty scans dominate Windows listing latency. Inspect
    // the live index first; missing .gitmodules alone is not proof of no links.
    let index = git_cmd(path)
        .args(["ls-files", "--stage", "-z"])
        .run()
        .map_err(|e| format!("could not inspect submodule index: {e}"))?;
    let submodules = if index
        .stdout
        .split('\0')
        .any(|entry| entry.starts_with("160000 "))
    {
        git_cmd(path)
            .args(["submodule", "status", "--recursive"])
            .run()
            .map_err(|e| format!("could not fingerprint submodules: {e}"))?
            .stdout
    } else {
        String::new()
    };
    #[cfg(any(test, feature = "test-support"))]
    LIFECYCLE_TIMINGS.with(|timings| {
        timings
            .borrow_mut()
            .push(("submodule status".into(), started.elapsed()))
    });
    let (dirty_files, copies) = crate::copy_provenance::inspect(path, &status.stdout)?;
    let ignored = git_cmd(path)
        .args([
            "status",
            "--porcelain",
            "-z",
            "--ignored=matching",
            "--untracked-files=normal",
        ])
        .run()
        .map_err(|e| format!("could not fingerprint ignored paths: {e}"))?;
    let mut digest = Sha256::new();
    // Git collapses ignored directories. New entries inside an already-ignored directory
    // and edits to dirty contents are not detected; removal remains non-atomic.
    for entry in ignored
        .stdout
        .split('\0')
        .filter(|entry| entry.starts_with("!! "))
    {
        digest.update(entry.as_bytes());
        digest.update([0]);
    }
    digest.update(serde_json::to_vec(&copies).map_err(|e| e.to_string())?);
    digest.update(status.stdout.as_bytes());
    digest.update([0]);
    let tip = rev_at(path, "HEAD")?;
    digest.update(tip.as_bytes());
    digest.update([0]);
    digest.update(submodules.as_bytes());
    let mut unpushed = Vec::new();
    for line in submodules.lines() {
        if !matches!(line.chars().next(), Some(' ' | '+')) {
            continue;
        }
        let (_, description) = line[1..]
            .split_once(' ')
            .ok_or_else(|| format!("Cannot parse submodule status: {line}"))?;
        let submodule_path = description
            .rsplit_once(" (")
            .map_or(description, |(path, _)| path);
        let module = path.join(submodule_path);
        let refs = git_cmd(&module)
            .args(["for-each-ref", "--format=%(refname) %(objectname)"])
            .run()
            .map_err(|e| format!("Cannot inspect submodule {submodule_path}: {e}"))?;
        digest.update(refs.stdout.as_bytes());
        let mut count_cmd =
            git_cmd(&module).args(["rev-list", "--count", "HEAD", "--all", "--not", "--remotes"]);
        if let Some((objects, tips)) = local_origin_tips(&module) {
            digest.update(tips.join("\n").as_bytes());
            count_cmd = count_cmd
                .args(&tips)
                .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &objects);
        }
        let count = count_cmd
            .run()
            .map_err(|e| format!("Cannot count submodule commits in {submodule_path}: {e}"))?
            .stdout
            .trim()
            .parse()
            .map_err(|e| format!("Cannot parse submodule commit count in {submodule_path}: {e}"))?;
        if count > 0 {
            unpushed.push(SubmoduleUnpushedCommits {
                path: submodule_path.into(),
                count,
            });
        }
    }
    Ok((dirty_files, hex::encode(digest.finalize()), unpushed, tip))
}

/// The object directory and branch tips of a submodule's origin, when that
/// origin is a local repository.
///
/// A worktree clones each submodule from the parent checkout, so its
/// remote-tracking refs are the parent's local branches, which lag a detached
/// parent HEAD after a submodule bump. A commit on any branch or
/// remote-tracking ref of the origin survives the removal of this clone.
/// `None` keeps the stricter count against the copied refs.
fn local_origin_tips(module: &Path) -> Option<(String, Vec<String>)> {
    let url = git_cmd(module)
        .args(["config", "-z", "--get", "remote.origin.url"])
        .run_bytes_with_input(b"")
        .ok()?;
    let url = url.strip_suffix(b"\0")?;
    #[cfg(unix)]
    let origin = {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(url))
    };
    #[cfg(not(unix))]
    let origin = Path::new(std::str::from_utf8(url).ok()?);
    if !origin.is_absolute() || !origin.is_dir() {
        return None;
    }
    let objects = git_cmd(origin)
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "objects",
        ])
        .run_bytes_with_input(b"")
        .ok()?;
    let objects = quote_git_alternate(objects.strip_suffix(b"\n")?);
    let tips = git_cmd(origin)
        .args([
            "for-each-ref",
            "--format=%(objectname)",
            "refs/heads",
            "refs/remotes",
        ])
        .run()
        .ok()?;
    let mut tips: Vec<String> = tips.stdout.lines().map(str::to_owned).collect();
    tips.sort();
    tips.dedup();
    Some((objects, tips))
}

/// Git splits unquoted alternate directories at `:` (Unix) or `;` (Windows).
/// Always quote the whole entry and use Git's three-digit octal byte escapes.
fn quote_git_alternate(path: &[u8]) -> String {
    let mut quoted = String::with_capacity(path.len() + 2);
    quoted.push('"');
    for &byte in path {
        match byte {
            b'"' | b'\\' => {
                quoted.push('\\');
                quoted.push(char::from(byte));
            }
            b' '..=b'~' => quoted.push(char::from(byte)),
            _ => write!(quoted, "\\{byte:03o}").unwrap(),
        }
    }
    quoted.push('"');
    quoted
}

fn initialized_main_submodule(base_repo: &Path, destination: &Path) -> bool {
    if !destination.join(".git").exists() {
        return false;
    }
    let (Ok(module_root), Ok(superproject_root), Ok(module_gitdir), Ok(base_gitdir)) = (
        rev_at(destination, "--show-toplevel"),
        rev_at(destination, "--show-superproject-working-tree"),
        rev_at(destination, "--absolute-git-dir"),
        rev_at(base_repo, "--absolute-git-dir"),
    ) else {
        return false;
    };
    let (
        Ok(module_root),
        Ok(destination),
        Ok(superproject_root),
        Ok(base_repo),
        Ok(module_gitdir),
        Ok(base_gitdir),
    ) = (
        Path::new(&module_root).canonicalize_verbatim(),
        destination.canonicalize_verbatim(),
        Path::new(&superproject_root).canonicalize_verbatim(),
        base_repo.canonicalize_verbatim(),
        Path::new(&module_gitdir).canonicalize_verbatim(),
        Path::new(&base_gitdir).canonicalize_verbatim(),
    )
    else {
        return false;
    };
    // Git can report the expected worktree and superproject even when this
    // submodule's .git file points back to the superproject object store.
    module_root == destination && superproject_root == base_repo && module_gitdir != base_gitdir
}

/// One path component of a preserved ref. A SHA-256 digest keeps it at 64 bytes
/// however long the checkout path, submodule path or ref name is (a git ref
/// component is capped at 255 bytes by the filesystem). Nothing decodes these
/// components, so refs written under the old hex-of-input scheme stay reachable
/// through the `refs/tuic/preserved` prefix unchanged.
fn preserved_ref_component(input: &[u8]) -> String {
    hex::encode(Sha256::digest(input))
}

fn preserve_submodule_refs(
    base_repo: &Path,
    worktree: &Path,
    submodule_path: &str,
) -> Result<(), String> {
    let source = worktree.join(submodule_path);
    let destination = base_repo.join(submodule_path);
    let source_gitdir = rev_at(&source, "--absolute-git-dir")?;
    // Without an initialized module repository in the main checkout there is
    // nowhere durable to move the objects. Refuse rather than delete their only copy.
    if !initialized_main_submodule(base_repo, &destination) {
        return Err(format!(
            "Cannot remove worktree: main checkout has no repository for submodule {submodule_path}"
        ));
    }
    let refs = git_cmd(&source)
        .args(["for-each-ref", "--format=%(refname) %(objectname)"])
        .run()
        .map_err(|e| format!("Cannot inspect submodule refs in {submodule_path}: {e}"))?;
    let mut tips = vec![("HEAD".to_string(), rev_at(&source, "HEAD")?)];
    for line in refs.stdout.lines() {
        let (name, oid) = line
            .split_once(' ')
            .ok_or_else(|| format!("Cannot parse submodule ref in {submodule_path}: {line}"))?;
        tips.push((name.to_string(), oid.to_string()));
    }
    let reflog = git_cmd(&source)
        .args(["reflog", "show", "--all", "--format=%H"])
        .run()
        .map_err(|e| format!("Cannot inspect submodule reflog in {submodule_path}: {e}"))?;
    for oid in reflog.stdout.lines() {
        tips.push((format!("reflog/{oid}"), oid.to_string()));
    }
    let namespace = format!(
        "refs/tuic/preserved/{}/{}/{}/",
        preserved_ref_component(worktree.to_string_lossy().as_bytes()),
        preserved_ref_component(submodule_path.as_bytes()),
        uuid::Uuid::new_v4().simple()
    );
    let mut args = vec![
        "fetch".to_string(),
        "--no-tags".to_string(),
        "--no-recurse-submodules".to_string(),
        "--no-write-fetch-head".to_string(),
        source_gitdir,
    ];
    for (name, oid) in tips {
        args.push(format!(
            "{oid}:{}{}",
            namespace,
            preserved_ref_component(name.as_bytes())
        ));
    }
    git_cmd(&destination)
        .args(&args)
        .timeout(Duration::from_secs(60))
        .run()
        .map_err(|e| format!("Cannot preserve submodule refs in {submodule_path}: {e}"))?;
    Ok(())
}

fn submodule_admin_dir_at(
    worktree: &Path,
    worktree_gitdir: &Path,
    relative_path: &Path,
) -> Result<PathBuf, String> {
    let mut owner = worktree.to_path_buf();
    let mut admin = worktree_gitdir.to_path_buf();
    let mut remaining = relative_path;
    loop {
        let declarations = git_cmd(&owner)
            .args([
                "config",
                "--file",
                ".gitmodules",
                "--get-regexp",
                r"^submodule\..*\.path$",
            ])
            .run()
            .map_err(|e| format!("Cannot resolve submodule {relative_path:?} name: {e}"))?;
        let matched = declarations
            .stdout
            .lines()
            .filter_map(|line| {
                let (key, declared_path) = line.split_once(char::is_whitespace)?;
                let name = key.strip_prefix("submodule.")?.strip_suffix(".path")?;
                let declared_path = Path::new(declared_path.trim());
                if name.is_empty()
                    || !Path::new(name)
                        .components()
                        .all(|component| matches!(component, Component::Normal(_)))
                    || !declared_path
                        .components()
                        .all(|component| matches!(component, Component::Normal(_)))
                {
                    return None;
                }
                let rest = remaining.strip_prefix(declared_path).ok()?;
                Some((name, declared_path, rest))
            })
            .max_by_key(|(_, declared_path, _)| declared_path.components().count())
            .ok_or_else(|| format!("Cannot resolve submodule {relative_path:?} name"))?;
        admin = admin.join("modules").join(matched.0);
        if matched.2.as_os_str().is_empty() {
            return Ok(admin);
        }
        owner = owner.join(matched.1);
        remaining = matched.2;
    }
}

fn verify_submodules_at(path: &Path, base_repo: &Path, force: bool) -> Result<(), String> {
    let output = git_cmd(path)
        .args(["submodule", "status", "--recursive"])
        .run()
        .map_err(|e| format!("Cannot verify submodules before removal: {e}"))?;
    let admin_gitdir = rev_at(path, "--absolute-git-dir")?;
    for line in output.stdout.lines() {
        let state = line.chars().next().ok_or("Empty submodule status line")?;
        let (_, description) = line[1..]
            .split_once(' ')
            .ok_or_else(|| format!("Cannot parse submodule status before removal: {line}"))?;
        let submodule_path = description
            .rsplit_once(" (")
            .map_or(description, |(path, _)| path);
        if state == '-' {
            if path.join(submodule_path).join(".git").exists()
                || submodule_admin_dir_at(
                    path,
                    Path::new(&admin_gitdir),
                    Path::new(submodule_path),
                )?
                .exists()
            {
                return Err(format!(
                    "Cannot remove worktree: uninitialized submodule {submodule_path} still has Git state"
                ));
            }
            continue;
        }
        if state == 'U' || (state == '+' && !force) || (state != ' ' && state != '+') {
            return Err(format!(
                "Cannot remove worktree: submodule {submodule_path} is conflicted or has a different commit"
            ));
        }
        preserve_submodule_refs(base_repo, path, submodule_path)?;
    }
    Ok(())
}

pub fn inspect_workspace_lifecycle(
    base_repo: &Path,
    workspace_id: &str,
) -> WorkspaceLifecycleStatus {
    inspect_workspace_lifecycle_with_pr(base_repo, workspace_id, |_, _, _| false)
}

fn is_ancestor(repo: &Path, ancestor: &str, descendant: &str) -> Result<bool, String> {
    let compare = || -> Result<bool, String> {
        let ancestor = quick_commit(repo, ancestor)?;
        let descendant = quick_commit(repo, descendant)?;
        Ok(quick_merge_base(repo, ancestor, descendant)? == Some(ancestor))
    };
    compare().map_err(|error| format!("could not compare commits: {error}"))
}

/// GitHub records the PR head even when squash merging did not preserve its
/// commit IDs on the default branch. A local tip is safe only if that recorded
/// head contains it; matching a branch name alone is never enough.
pub fn merged_pr_proof_from_pages(
    repo: &Path,
    branch: &str,
    tip: &str,
    pages: &serde_json::Value,
) -> bool {
    let Some(pages) = pages.as_array() else {
        return false;
    };
    if pages
        .iter()
        .any(|page| page.get("errors").is_some_and(|errors| !errors.is_null()))
    {
        return false;
    }
    for page in pages {
        let Some(nodes) = page
            .pointer("/data/repository/pullRequests/nodes")
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        for pr in nodes {
            if pr["state"].as_str() != Some("MERGED") || pr["headRefName"].as_str() != Some(branch)
            {
                continue;
            }
            let Some(sha) = pr["headRefOid"].as_str() else {
                continue;
            };
            if !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                continue;
            }
            let Some(number) = pr["number"].as_u64().filter(|number| *number > 0) else {
                continue;
            };
            let commit = format!("{sha}^{{commit}}");
            if git_cmd(repo)
                .args(["cat-file", "-e", &commit])
                .run_silent()
                .is_none()
            {
                let refspec = format!("refs/pull/{number}/head");
                if git_cmd(repo)
                    .timeout(Duration::from_secs(30))
                    .args(["fetch", "--no-tags", "origin", &refspec])
                    .run_silent()
                    .is_none()
                    || git_cmd(repo)
                        .args(["cat-file", "-e", &commit])
                        .run_silent()
                        .is_none()
                {
                    continue;
                }
            }
            if is_ancestor(repo, tip, sha) == Ok(true) {
                return true;
            }
        }
    }
    false
}

/// Refs a branch is compared against: the default branch's upstream, which the
/// local default branch routinely trails, and the local default branch itself
/// (it may hold merges not yet pushed). Missing refs are skipped.
fn integration_bases(repo: &Path, default_branch: &str) -> Vec<String> {
    // A fully qualified default (see `get_remote_default_branch`) is already exact.
    if default_branch.starts_with("refs/") {
        return Some(default_branch.to_string())
            .filter(|base| quick_commit(repo, base).is_ok())
            .into_iter()
            .collect();
    }
    let local_ref = format!("refs/heads/{default_branch}");
    let upstream = crate::git_reads::cached_repo(repo).ok().and_then(|grepo| {
        use gix::bstr::ByteSlice;
        let name = gix::refs::FullName::try_from(local_ref.as_str()).ok()?;
        grepo
            .branch_remote_tracking_ref_name(name.as_ref(), gix::remote::Direction::Fetch)?
            .ok()
            .map(|upstream| upstream.as_bstr().to_str_lossy().into_owned())
    });
    let mut bases = Vec::new();
    for base in upstream.into_iter().chain([
        format!("refs/remotes/origin/{default_branch}"),
        format!("refs/heads/{default_branch}"),
        format!("refs/remotes/{default_branch}"),
    ]) {
        if !bases.contains(&base) && quick_commit(repo, &base).is_ok() {
            bases.push(base);
        }
    }
    bases
}

/// Human-readable form of `integration_bases`, for messages.
fn describe_bases(bases: &[String]) -> String {
    bases
        .iter()
        .map(|base| {
            base.strip_prefix("refs/heads/")
                .or_else(|| base.strip_prefix("refs/remotes/"))
                .unwrap_or(base)
        })
        .collect::<Vec<_>>()
        .join(" and ")
}

/// Commits of `tip` that neither a default integration base nor the repository's
/// checked-out HEAD holds. HEAD counts because `classify_branch_merge` calls a tip
/// merged when HEAD contains it, so the badge and every checklist or archive record
/// must read the same integration set (#2897-ebfc).
fn commits_outside_integration(repo: &Path, tip: &str, bases: &[String]) -> Result<usize, String> {
    if is_ancestor(repo, tip, "HEAD")? {
        return Ok(0);
    }
    commits_outside_bases(repo, tip, bases)
}

fn commits_outside_bases(repo: &Path, tip: &str, bases: &[String]) -> Result<usize, String> {
    let mut args = vec!["rev-list", "--count", tip, "--not"];
    args.extend(bases.iter().map(String::as_str));
    git_cmd(repo)
        .args(args)
        .run()
        .map_err(|error| error.to_string())?
        .stdout
        .trim()
        .parse()
        .map_err(|error: std::num::ParseIntError| error.to_string())
}

/// Count commits absent from the default integration refs, naming the exact refs checked.
/// Unlike a merge verdict, this deliberately does not treat squash-equivalent commits
/// as ancestors: the archive checklist promises that the commits themselves are kept.
pub fn workspace_commits_outside_default(
    repo: &Path,
    workspace_id: &str,
) -> Result<(String, usize), String> {
    let workspace = resolve_removable_workspace(repo, workspace_id)?;
    let default = get_remote_default_branch(&repo.to_string_lossy())?;
    let bases = integration_bases(repo, &default);
    if bases.is_empty() {
        return Err(format!("default branch '{default}' was not found"));
    }
    let tip = rev_at(Path::new(&workspace.path), "HEAD")?;
    let count = commits_outside_integration(repo, &tip, &bases)?;
    Ok((describe_bases(&bases), count))
}

/// Read-only archive review, using exactly the integration refs of the checklist count.
#[derive(Debug, Clone, serde::Serialize)]
pub struct WorkspaceOutsideCommit {
    pub hash: String,
    pub subject: String,
    pub author_date: String,
    pub pushed: Option<bool>,
}

pub fn workspace_outside_commit_summaries(
    repo: &Path,
    workspace_id: &str,
) -> Result<Vec<WorkspaceOutsideCommit>, String> {
    let workspace = resolve_removable_workspace(repo, workspace_id)?;
    let default = get_remote_default_branch(&repo.to_string_lossy())?;
    let bases = integration_bases(repo, &default);
    if bases.is_empty() {
        return Err(format!("default branch '{default}' was not found"));
    }
    let tip = rev_at(Path::new(&workspace.path), "HEAD")?;
    if is_ancestor(repo, &tip, "HEAD")? {
        return Ok(Vec::new());
    }
    let unpushed = git_cmd(repo)
        .args(["rev-list", &tip, "--not", "--remotes"])
        .run()
        .ok()
        .map(|out| {
            out.stdout
                .lines()
                .map(str::to_owned)
                .collect::<std::collections::HashSet<_>>()
        });
    let mut args = vec!["log", "-n", "20", "--format=%H%x00%s%x00%aI", &tip, "--not"];
    args.extend(bases.iter().map(String::as_str));
    let output = git_cmd(repo)
        .args(args)
        .run()
        .map_err(|error| error.to_string())?;
    output
        .stdout
        .lines()
        .map(|line| {
            let fields = line.split('\0').collect::<Vec<_>>();
            if fields.len() != 3 {
                return Err("Cannot read archive commit summary".into());
            }
            Ok(WorkspaceOutsideCommit {
                hash: fields[0].into(),
                subject: fields[1].into(),
                author_date: fields[2].into(),
                pushed: unpushed.as_ref().map(|hashes| !hashes.contains(fields[0])),
            })
        })
        .collect()
}

/// Strict trunk reachability for batch cleanup. The main checkout's current HEAD
/// can prove the sidebar badge, but it may itself be on a non-trunk branch.
pub fn commits_outside_trunk(repo: &Path, tip: &str) -> Result<usize, String> {
    let default = get_remote_default_branch(&repo.to_string_lossy())?;
    let bases = integration_bases(repo, &default);
    if bases.is_empty() {
        return Err(format!("default branch '{default}' was not found"));
    }
    commits_outside_bases(repo, tip, &bases)
}

fn is_ancestor_of_any(repo: &Path, tip: &str, bases: &[String]) -> Result<bool, String> {
    for base in bases {
        if is_ancestor(repo, tip, base)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Why a branch classification did not finish: a heuristic still waits for a
/// Git fact, or a real failure.
enum ClassifyError {
    Pending,
    Failed(String),
}

impl From<String> for ClassifyError {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

type Classified<T> = Result<T, ClassifyError>;

/// Remote-tracking refs by name with their commits, and every commit they reach.
type RemoteRefs = (
    Vec<(String, gix::ObjectId)>,
    std::collections::HashSet<gix::ObjectId>,
);

/// A content heuristic that may wait for further Git facts.
type ContentCheck = fn(&Path, &str, &str, &mut HeuristicFacts) -> Classified<bool>;

/// Git facts that the content heuristics read from the git CLI (patch ids,
/// merge-tree and zero-context patches). A heuristic first asks for every fact it
/// needs; the classification driver then fetches each kind with one git process
/// for all pending branches and classifies again. The process count therefore
/// does not grow with the branch count (#3024-58fe). In-process reads that recur
/// for many branches (changed paths, subjects) are kept here too.
#[derive(Default)]
struct HeuristicFacts {
    /// `(target, tip)` to the merged tree of a clean `merge-tree`, `None` otherwise.
    merge_trees: HashMap<(String, String), Option<String>>,
    /// Stable patch id per commit; empty for a commit without changes, which
    /// `git cherry` also counts as equivalent to another empty commit.
    patch_ids: HashMap<gix::ObjectId, String>,
    /// `(commit, from)` to its zero-context patch; `from` absent means its parent.
    zero_context: HashMap<(String, Option<String>), String>,
    wanted_merges: std::collections::BTreeSet<(String, String)>,
    wanted_patch_ids: std::collections::BTreeSet<gix::ObjectId>,
    wanted_zero_context: std::collections::BTreeSet<(String, Option<String>)>,
    /// `(target, tip)` to the branch commits and whether `git cherry` marks them `-`.
    cherries: HashMap<(String, String), Vec<(gix::ObjectId, bool)>>,
    changed_paths: HashMap<gix::ObjectId, Vec<u8>>,
    summaries: HashMap<gix::ObjectId, String>,
    /// Remote-tracking refs by name with their commits, and every commit they reach.
    remote_refs: Option<RemoteRefs>,
}

impl HeuristicFacts {
    /// The merged tree of `(target, tip)`, `None` when the merge is not clean;
    /// `Pending` until a fetch has answered for the pair.
    fn merge_tree(&mut self, target: &str, tip: &str) -> Classified<Option<String>> {
        let key = (target.to_owned(), tip.to_owned());
        match self.merge_trees.get(&key) {
            Some(tree) => Ok(tree.clone()),
            None => {
                self.wanted_merges.insert(key);
                Err(ClassifyError::Pending)
            }
        }
    }

    fn zero_context(&mut self, commit: &str, from: Option<&str>) -> Option<String> {
        let key = (commit.to_owned(), from.map(str::to_owned));
        let known = self.zero_context.get(&key).cloned();
        if known.is_none() {
            self.wanted_zero_context.insert(key);
        }
        known
    }

    /// Paths a commit changes against its first parent, as one comparable key.
    fn changed_paths(
        &mut self,
        grepo: &gix::Repository,
        commit: gix::ObjectId,
    ) -> Result<Vec<u8>, String> {
        if let Some(paths) = self.changed_paths.get(&commit) {
            return Ok(paths.clone());
        }
        let found = grepo.find_commit(commit).map_err(|e| e.to_string())?;
        let parent = found.parent_ids().next().map(|id| id.detach());
        let tree = found.tree_id().map_err(|e| e.to_string())?.detach();
        let parent_tree = parent
            .map(|parent| quick_tree_of(grepo, parent))
            .transpose()?;
        let mut paths: Vec<Vec<u8>> = tree_changes(grepo, parent_tree, tree)?
            .into_iter()
            .map(|change| change.path)
            .collect();
        paths.sort();
        let key = paths.join(&0u8);
        self.changed_paths.insert(commit, key.clone());
        Ok(key)
    }

    fn summary(
        &mut self,
        grepo: &gix::Repository,
        commit: gix::ObjectId,
    ) -> Result<String, String> {
        if let Some(summary) = self.summaries.get(&commit) {
            return Ok(summary.clone());
        }
        let error = |e: &dyn std::fmt::Display| format!("could not inspect commit subject: {e}");
        let found = grepo.find_commit(commit).map_err(|e| error(&e))?;
        let summary = found
            .message()
            .map_err(|e| error(&e))?
            .summary()
            .to_string();
        self.summaries.insert(commit, summary.clone());
        Ok(summary)
    }

    /// `git cherry target tip`: the branch's non-merge commits, `true` where a
    /// non-merge commit of `tip..target` has the same patch id. Patch ids are
    /// compared only between commits that change the same paths, because a patch
    /// id covers the file names (`None` while ids are missing).
    fn cherry(
        &mut self,
        repo: &Path,
        target: &str,
        tip: &str,
    ) -> Result<Option<Vec<(gix::ObjectId, bool)>>, String> {
        let key = (target.to_owned(), tip.to_owned());
        if let Some(cherry) = self.cherries.get(&key) {
            return Ok(Some(cherry.clone()));
        }
        let grepo = crate::git_reads::cached_repo(repo)?;
        let (target_id, tip_id) = (quick_commit(repo, target)?, quick_commit(repo, tip)?);
        let own = commit_range(&grepo, tip_id, target_id)?;
        let own: Vec<_> = own
            .into_iter()
            .filter(|(_, merge)| !merge)
            .map(|(id, _)| id)
            .collect();
        let mut own_paths = std::collections::HashSet::new();
        for commit in &own {
            own_paths.insert(self.changed_paths(&grepo, *commit)?);
        }
        let mut upstream = Vec::new();
        for (commit, merge) in commit_range(&grepo, target_id, tip_id)? {
            if !merge && own_paths.contains(&self.changed_paths(&grepo, commit)?) {
                upstream.push(commit);
            }
        }
        let missing: Vec<_> = own
            .iter()
            .chain(&upstream)
            .filter(|commit| !self.patch_ids.contains_key(*commit))
            .copied()
            .collect();
        if !missing.is_empty() {
            self.wanted_patch_ids.extend(missing);
            return Ok(None);
        }
        let upstream_ids: std::collections::HashSet<&String> = upstream
            .iter()
            .map(|commit| &self.patch_ids[commit])
            .collect();
        let cherry: Vec<_> = own
            .iter()
            .map(|commit| (*commit, upstream_ids.contains(&self.patch_ids[commit])))
            .collect();
        self.cherries.insert(key, cherry.clone());
        Ok(Some(cherry))
    }

    /// First remote-tracking ref (by name, as `for-each-ref --contains` lists
    /// them) whose history holds `tip`.
    fn containing_remote_ref(&mut self, repo: &Path, tip: &str) -> Result<Option<String>, String> {
        use gix::bstr::ByteSlice;
        let grepo = crate::git_reads::cached_repo(repo)?;
        if self.remote_refs.is_none() {
            let error =
                |e: &dyn std::fmt::Display| format!("could not inspect remote containment: {e}");
            let mut refs = Vec::new();
            let platform = grepo.references().map_err(|e| error(&e))?;
            for reference in platform.prefixed("refs/remotes/").map_err(|e| error(&e))? {
                let mut reference = reference.map_err(|e| error(&e))?;
                let name = reference.name().as_bstr().to_str_lossy().into_owned();
                if let Ok(commit) = reference.peel_to_commit() {
                    refs.push((name, commit.id));
                }
            }
            refs.sort();
            let mut reachable = std::collections::HashSet::new();
            if !refs.is_empty() {
                for info in grepo
                    .rev_walk(refs.iter().map(|(_, id)| *id))
                    .all()
                    .map_err(|e| error(&e))?
                {
                    reachable.insert(info.map_err(|e| error(&e))?.id);
                }
            }
            self.remote_refs = Some((refs, reachable));
        }
        let (refs, reachable) = self.remote_refs.as_ref().expect("remote refs loaded above");
        let tip = quick_commit(repo, tip)?;
        if !reachable.contains(&tip) {
            return Ok(None);
        }
        for (name, id) in refs {
            if quick_merge_base(repo, tip, *id)? == Some(tip) {
                return Ok(Some(name.clone()));
            }
        }
        Ok(None)
    }

    /// Run one git process per wanted fact kind. `false` when nothing was wanted.
    fn fetch(&mut self, repo: &Path) -> Result<bool, String> {
        let merges = std::mem::take(&mut self.wanted_merges);
        let patch_ids = std::mem::take(&mut self.wanted_patch_ids);
        let patches = std::mem::take(&mut self.wanted_zero_context);
        if merges.is_empty() && patch_ids.is_empty() && patches.is_empty() {
            return Ok(false);
        }
        if !merges.is_empty() {
            // `merge-tree --stdin` (git 2.54 and 2.56) segfaults on the merge after
            // a submodule merge it has to resolve, and the crash loses every
            // result. Such a pair runs alone; the others share one process.
            let (alone, shared): (Vec<_>, Vec<_>) = merges
                .into_iter()
                .partition(|(target, tip)| merges_submodule(repo, target, tip).unwrap_or(true));
            for group in alone.into_iter().map(|pair| vec![pair]).chain([shared]) {
                // An unexpected failure costs one process per pair rather than
                // proofs: a failed single merge-tree proves no merge, as before.
                let trees = merge_tree_batch(repo, &group).unwrap_or_else(|| {
                    group
                        .iter()
                        .map(|pair| {
                            merge_tree_batch(repo, std::slice::from_ref(pair))
                                .and_then(|trees| trees.into_iter().next())
                                .flatten()
                        })
                        .collect()
                });
                for (key, tree) in group.into_iter().zip(trees) {
                    self.merge_trees.insert(key, tree);
                }
            }
        }
        if !patch_ids.is_empty() {
            let input = patch_ids.iter().fold(String::new(), |mut input, commit| {
                let _ = writeln!(input, "{commit}");
                input
            });
            let diff = git_cmd(repo)
                .args([
                    "diff-tree",
                    "--stdin",
                    "-r",
                    "-p",
                    "--root",
                    "--no-renames",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--full-index",
                ])
                // Raw bytes: a lossy UTF-8 copy would give distinct Latin-1 or
                // binary edits the same patch id.
                .run_bytes_with_input(input.as_bytes())
                .map_err(|error| format!("could not compare patches: {error}"))?;
            let listed = git_cmd(repo)
                .args(["patch-id", "--stable"])
                .run_bytes_with_input(&diff)
                .map_err(|error| format!("could not compare patches: {error}"))?;
            let listed = String::from_utf8_lossy(&listed);
            let ids: HashMap<&str, &str> = listed
                .lines()
                .filter_map(|line| line.split_once(' '))
                .map(|(patch_id, commit)| (commit, patch_id))
                .collect();
            for commit in patch_ids {
                let id = ids
                    .get(commit.to_string().as_str())
                    .copied()
                    .unwrap_or_default();
                self.patch_ids.insert(commit, id.to_owned());
            }
        }
        if !patches.is_empty() {
            let patches: Vec<_> = patches.into_iter().collect();
            let input: String = patches
                .iter()
                .map(|(commit, from)| match from {
                    Some(from) => format!("{commit} {from}\n"),
                    None => format!("{commit}\n"),
                })
                .collect();
            // A line "<commit> <from>" diffs <from> against <commit>. Each result
            // starts with the line's first id; diff lines never are a bare id.
            let output = git_cmd(repo)
                .args([
                    "-c",
                    "core.quotePath=true",
                    "diff-tree",
                    "--stdin",
                    "--always",
                    "-r",
                    "-p",
                    "--root",
                    "--no-renames",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--unified=0",
                ])
                .run_with_input(&input)
                .map_err(|error| format!("could not inspect patches: {error}"))?
                .stdout;
            let mut lines = output.lines().peekable();
            for (index, key) in patches.iter().enumerate() {
                if lines.next() != Some(key.0.as_str()) {
                    return Err(format!("could not inspect patches: no diff for {}", key.0));
                }
                let next = patches.get(index + 1).map(|next| next.0.as_str());
                let mut text = String::new();
                while let Some(line) = lines.next_if(|line| Some(*line) != next) {
                    text.push_str(line);
                    text.push('\n');
                }
                self.zero_context.insert(key.clone(), text);
            }
        }
        Ok(true)
    }
}

/// Merged trees of `(target, tip)` pairs from one `merge-tree --stdin` process,
/// `None` when it fails or answers for fewer pairs.
fn merge_tree_batch(repo: &Path, pairs: &[(String, String)]) -> Option<Vec<Option<String>>> {
    if pairs.is_empty() {
        return Some(Vec::new());
    }
    let input = pairs
        .iter()
        .fold(String::new(), |mut input, (target, tip)| {
            let _ = writeln!(input, "{target} {tip}");
            input
        });
    let trees = git_cmd(repo)
        .args([
            "merge-tree",
            "--write-tree",
            "--no-messages",
            "--name-only",
            "--stdin",
        ])
        .run_with_input(&input)
        .ok()
        .map(|output| parse_merge_tree_batch(&output.stdout))?;
    (trees.len() == pairs.len()).then_some(trees)
}

/// True when merging `tip` into `target` must merge a submodule pointer: the
/// branch moved it and the target holds a third commit for it.
fn merges_submodule(repo: &Path, target: &str, tip: &str) -> Result<bool, String> {
    let grepo = crate::git_reads::cached_repo(repo)?;
    let (target, tip) = (quick_commit(repo, target)?, quick_commit(repo, tip)?);
    let Some(fork) = quick_merge_base(repo, target, tip)? else {
        return Ok(false);
    };
    let target_tree = grepo
        .find_tree(quick_tree_of(&grepo, target)?)
        .map_err(|e| e.to_string())?;
    for change in tree_changes(
        &grepo,
        Some(quick_tree_of(&grepo, fork)?),
        quick_tree_of(&grepo, tip)?,
    )? {
        let gitlink =
            |mode: gix::objs::tree::EntryMode| mode.kind() == gix::objs::tree::EntryKind::Commit;
        if !gitlink(change.mode) && !change.previous.is_some_and(gitlink) {
            continue;
        }
        let ours = target_tree
            .lookup_entry(change.path.split(|byte| *byte == b'/'))
            .map_err(|e| e.to_string())?
            .map(|entry| entry.object_id());
        if ours != change.previous_id && ours != change.id {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `merge-tree --stdin` records: status, tree, conflicted names, empty field.
/// Clean merges (status 1) yield their tree.
fn parse_merge_tree_batch(stdout: &str) -> Vec<Option<String>> {
    let mut fields = stdout.split('\0');
    let mut trees = Vec::new();
    while let Some(status) = fields.next().filter(|status| !status.is_empty()) {
        let tree = fields.next().unwrap_or_default();
        for name in fields.by_ref() {
            if name.is_empty() {
                break;
            }
        }
        trees.push((status == "1").then(|| tree.to_owned()));
    }
    trees
}

fn quick_tree_of(grepo: &gix::Repository, commit: gix::ObjectId) -> Result<gix::ObjectId, String> {
    grepo
        .find_commit(commit)
        .map_err(|e| e.to_string())?
        .tree_id()
        .map(|id| id.detach())
        .map_err(|e| e.to_string())
}

/// Changed blobs, links and submodules between two trees, without renames.
fn tree_changes(
    grepo: &gix::Repository,
    old: Option<gix::ObjectId>,
    new: gix::ObjectId,
) -> Result<Vec<TreeChange>, String> {
    let tree = |id: Option<gix::ObjectId>| -> Result<gix::Tree<'_>, String> {
        match id {
            Some(id) => grepo.find_tree(id).map_err(|e| e.to_string()),
            None => Ok(grepo.empty_tree()),
        }
    };
    let (old, new) = (tree(old)?, tree(Some(new))?);
    let mut recorder = gix::diff::tree::Recorder::default();
    gix::diff::tree(
        gix::objs::TreeRefIter::from_bytes(&old.data, old.id.kind()),
        gix::objs::TreeRefIter::from_bytes(&new.data, new.id.kind()),
        &mut gix::diff::tree::State::default(),
        &grepo.objects,
        &mut recorder,
    )
    .map_err(|e| format!("could not inspect changed paths: {e}"))?;
    use gix::diff::tree::recorder::Change;
    Ok(recorder
        .records
        .into_iter()
        .filter_map(|change| match change {
            Change::Addition {
                entry_mode,
                oid,
                path,
                ..
            } => (!entry_mode.is_tree()).then_some(TreeChange {
                status: 'A',
                mode: entry_mode,
                previous: None,
                id: Some(oid),
                previous_id: None,
                path: path.into(),
            }),
            Change::Deletion {
                entry_mode,
                oid,
                path,
                ..
            } => (!entry_mode.is_tree()).then_some(TreeChange {
                status: 'D',
                mode: entry_mode,
                previous: None,
                id: None,
                previous_id: Some(oid),
                path: path.into(),
            }),
            Change::Modification {
                previous_entry_mode,
                previous_oid,
                entry_mode,
                oid,
                path,
                ..
            } => (!entry_mode.is_tree() || !previous_entry_mode.is_tree()).then_some(TreeChange {
                status: 'M',
                mode: entry_mode,
                previous: Some(previous_entry_mode),
                id: Some(oid),
                previous_id: Some(previous_oid),
                path: path.into(),
            }),
        })
        .collect())
}

struct TreeChange {
    status: char,
    mode: gix::objs::tree::EntryMode,
    previous: Option<gix::objs::tree::EntryMode>,
    /// Entry after the change, `None` when deleted.
    id: Option<gix::ObjectId>,
    /// Entry before the change, `None` when added.
    previous_id: Option<gix::ObjectId>,
    path: Vec<u8>,
}

/// Commits reachable from `tip` but not from `hidden` (`git rev-list hidden..tip`),
/// each with whether it is a merge.
fn commit_range(
    grepo: &gix::Repository,
    tip: gix::ObjectId,
    hidden: gix::ObjectId,
) -> Result<Vec<(gix::ObjectId, bool)>, String> {
    grepo
        .rev_walk([tip])
        .with_hidden([hidden])
        .all()
        .map_err(|e| format!("could not walk commits: {e}"))?
        .map(|info| {
            info.map(|info| (info.id, info.parent_ids.len() > 1))
                .map_err(|e| format!("could not walk commits: {e}"))
        })
        .collect()
}

fn has_merges(repo: &Path, target: &str, tip: &str) -> Result<bool, String> {
    let grepo = crate::git_reads::cached_repo(repo)?;
    Ok(commit_range(
        &grepo,
        quick_commit(repo, tip)?,
        quick_commit(repo, target)?,
    )?
    .iter()
    .any(|(_, merge)| *merge))
}

fn classify_branch_merge(
    repo: &Path,
    branch: &str,
    tip: &str,
    default_branch: &str,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> Result<MonitoringMerge, String> {
    classify_branch_merges(
        repo,
        &[(branch.to_owned(), tip.to_owned())],
        default_branch,
        pr_proves_tip,
    )
    .pop()
    .expect("one verdict per branch")
}

/// Classify `(branch, tip)` pairs together: every round lets each pending branch
/// ask for the Git facts its heuristics need, then fetches them all at once.
fn classify_branch_merges(
    repo: &Path,
    branches: &[(String, String)],
    default_branch: &str,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> Vec<Result<MonitoringMerge, String>> {
    let bases = integration_bases(repo, default_branch);
    let mut facts = HeuristicFacts::default();
    let mut verdicts: Vec<Option<Result<MonitoringMerge, String>>> =
        branches.iter().map(|_| None).collect();
    loop {
        for ((branch, tip), verdict) in branches.iter().zip(verdicts.iter_mut()) {
            if verdict.is_some() {
                continue;
            }
            match decide_branch_merge(
                repo,
                branch,
                tip,
                default_branch,
                &bases,
                &mut facts,
                &pr_proves_tip,
            ) {
                Ok(merge) => *verdict = Some(Ok(merge)),
                Err(ClassifyError::Failed(error)) => *verdict = Some(Err(error)),
                Err(ClassifyError::Pending) => {}
            }
        }
        if verdicts.iter().all(Option::is_some) {
            break;
        }
        let error = match facts.fetch(repo) {
            Ok(true) => continue,
            Ok(false) => "merge classification waits for no Git fact".to_owned(),
            Err(error) => error,
        };
        for verdict in verdicts.iter_mut().filter(|verdict| verdict.is_none()) {
            *verdict = Some(Err(error.clone()));
        }
    }
    verdicts.into_iter().flatten().collect()
}

fn decide_branch_merge(
    repo: &Path,
    branch: &str,
    tip: &str,
    default_branch: &str,
    bases: &[String],
    facts: &mut HeuristicFacts,
    pr_proves_tip: &impl Fn(&Path, &str, &str) -> bool,
) -> Classified<MonitoringMerge> {
    if bases.is_empty() {
        return Err(format!("default branch '{default_branch}' was not found").into());
    }
    let merged = is_ancestor_of_any(repo, tip, bases)?;
    // An unrelated root is a known graph state, even when reflogs expired.
    if !merged && !shares_history_with_any(repo, bases, tip)? {
        return Ok((WorkspaceCommitStatus::UnrelatedHistory, None));
    }
    // Ancestry alone cannot distinguish own commits from a branch that merely
    // followed the default branch. The branch reflog records both its source
    // and how its ref moved after creation.
    let messages = branch_reflog_messages(repo, branch)?;
    // Reflogs can expire or be disabled. Without origin history, neither an
    // untouched branch nor completed work can be inferred from ancestry alone.
    let Some((creation_message, entries)) = messages.split_first() else {
        return Ok((WorkspaceCommitStatus::Unknown, None));
    };
    let source = creation_message.strip_prefix("branch: Created from ");
    let from_default = source.is_some_and(|source| {
        source == "HEAD"
            || source == default_branch
            || source == format!("refs/heads/{default_branch}")
            || (entries.is_empty() && source == tip)
    });
    let pull_upstream_is_default = entries.iter().any(|entry| entry == "pull: Fast-forward")
        && crate::git_reads::cached_repo(repo)
            .ok()
            .and_then(|grepo| {
                grepo
                    .config_snapshot()
                    .string(&format!("branch.{branch}.merge"))
                    .map(|value| value.to_string())
            })
            .is_some_and(|merge| merge.trim() == format!("refs/heads/{default_branch}"));
    let follows_default = entries.iter().all(|message| {
        message == &format!("merge {default_branch}: Fast-forward")
            || message == &format!("reset: moving to {default_branch}")
            || message == &format!("reset: moving to origin/{default_branch}")
            || message
                .strip_prefix("reset: moving to ")
                .is_some_and(|target| {
                    // Git logs the target as typed, often abbreviated (4+ hex digits).
                    (4..=64).contains(&target.len())
                        && target.bytes().all(|byte| byte.is_ascii_hexdigit())
                        && is_ancestor_of_any(repo, target, bases).unwrap_or(false)
                })
            || (message.starts_with("pull ")
                && message.ends_with(&format!(" {default_branch}: Fast-forward")))
            || (message == "pull: Fast-forward" && pull_upstream_is_default)
            || (message.starts_with("rebase (finish): refs/heads/")
                && message.contains(&format!("refs/heads/{branch} onto ")))
    });
    if merged && from_default && follows_default {
        return Ok((WorkspaceCommitStatus::InSync, None));
    }
    if merged {
        return Ok((WorkspaceCommitStatus::Merged, Some("ancestry".into())));
    }
    if is_ancestor(repo, tip, "HEAD")? {
        return Ok((
            WorkspaceCommitStatus::Merged,
            Some("integration_ancestry".into()),
        ));
    }
    // Only a branch that no cheap ancestry proof settles needs the content
    // heuristics, which read Git facts fetched for all branches at once.
    let integration = match integrated_in_defaults(repo, bases, tip, facts)? {
        DefaultIntegration::Unrelated => {
            return Ok((WorkspaceCommitStatus::UnrelatedHistory, None));
        }
        DefaultIntegration::Related(proof) => proof,
    };
    if let Some(proof) = integration {
        let proof = if proof == "content_superset" && pr_proves_tip(repo, branch, tip) {
            "github_pr"
        } else {
            proof
        };
        Ok((WorkspaceCommitStatus::Merged, Some(proof.into())))
    } else if pr_proves_tip(repo, branch, tip) {
        Ok((WorkspaceCommitStatus::Merged, Some("github_pr".into())))
    } else if let Some(remote) = facts.containing_remote_ref(repo, tip)? {
        Ok((WorkspaceCommitStatus::PushedUnmerged, Some(remote)))
    } else {
        Ok((WorkspaceCommitStatus::Unmerged, None))
    }
}

/// True when the tip shares a commit with at least one integration base.
fn shares_history_with_any(repo: &Path, bases: &[String], tip: &str) -> Result<bool, String> {
    let tip = quick_commit(repo, tip)?;
    for base in bases {
        if quick_merge_base(repo, quick_commit(repo, base)?, tip)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

enum DefaultIntegration {
    Unrelated,
    Related(Option<&'static str>),
}

/// Subjects alone never prove integration. Squash messages corroborate a
/// structural no-op; context-free twins and content require a recovery ref.
fn integrated_in_defaults(
    repo: &Path,
    bases: &[String],
    tip: &str,
    facts: &mut HeuristicFacts,
) -> Classified<DefaultIntegration> {
    let tip_id = quick_commit(repo, tip)?;
    let tip_tree = quick_id(repo, &format!("{tip_id}^{{tree}}"))?;
    let mut content_targets = Vec::new();
    let mut related = false;
    for base in bases {
        let target = quick_rev(repo, &format!("{base}^{{commit}}"))?;
        // Unrelated histories have no fork delta and cannot prove content
        // integration. A fresh empty start commit also produces a no-op merge,
        // but nothing was integrated: content heuristics require a delta from
        // the fork. Ancestry and verified PR evidence are handled by the caller.
        let Some(fork) = quick_merge_base(repo, quick_commit(repo, &target)?, tip_id)? else {
            continue;
        };
        related = true;
        if quick_id(repo, &format!("{fork}^{{tree}}"))? != tip_tree {
            content_targets.push(target);
        }
    }
    // Ask for the patch ids and merges of every target before deciding, so one
    // fetch serves the whole first round.
    let mut pending = false;
    for target in &content_targets {
        if !has_merges(repo, target, tip)? {
            pending |= facts.cherry(repo, target, tip)?.is_none();
        }
        pending |= facts.merge_tree(target, tip).is_err();
    }
    if pending {
        return Err(ClassifyError::Pending);
    }
    for target in &content_targets {
        if patches_integrated_in(repo, target, tip, facts)? {
            return Ok(DefaultIntegration::Related(Some("patch_equivalence")));
        }
        let merged = facts.merge_tree(target, tip)?;
        let target_tree = quick_rev(repo, &format!("{target}^{{tree}}"))?;
        if merged.as_deref() == Some(target_tree.as_str()) {
            let grepo = crate::git_reads::cached_repo(repo)?;
            let (target_id, own) = (quick_commit(repo, target)?, tip_id);
            let mut subjects = Vec::new();
            for (commit, _) in commit_range(&grepo, own, target_id)? {
                subjects.push(facts.summary(&grepo, commit)?);
            }
            let mut messages = Vec::new();
            for (commit, _) in commit_range(&grepo, target_id, own)? {
                let message = grepo
                    .find_commit(commit)
                    .map_err(|e| format!("could not inspect squash messages: {e}"))?;
                let raw = message
                    .message_raw()
                    .map_err(|e| format!("could not inspect squash messages: {e}"))?;
                messages.push(String::from_utf8_lossy(raw).into_owned());
            }
            let squash = subjects.iter().any(|subject| !subject.trim().is_empty())
                && messages.iter().any(|message| {
                    subjects.iter().all(|subject| {
                        message.lines().any(|line| {
                            line.trim().strip_prefix("* ").unwrap_or(line.trim()) == subject
                        })
                    })
                });
            return Ok(DefaultIntegration::Related(Some(if squash {
                "squash_message"
            } else {
                "noop_merge"
            })));
        }
    }
    // Twins and content superset read further facts. Ask for all of them before
    // settling; a later check's answer counts only once every earlier one is known.
    let mut pending = false;
    for target in &content_targets {
        let checks: [ContentCheck; 2] = [same_subject_twins, content_superset];
        for check in checks {
            match check(repo, target, tip, facts) {
                Ok(true) if !pending => {
                    return Ok(DefaultIntegration::Related(Some("content_superset")));
                }
                Err(ClassifyError::Failed(error)) if !pending => {
                    return Err(ClassifyError::Failed(error));
                }
                Err(ClassifyError::Pending) => pending = true,
                _ => {}
            }
        }
    }
    if pending {
        return Err(ClassifyError::Pending);
    }
    Ok(if related {
        DefaultIntegration::Related(None)
    } else {
        DefaultIntegration::Unrelated
    })
}

/// The audit's "twin 0" rule: every unique non-merge commit must have a
/// same-subject twin with exactly the same path, mode, added and removed lines.
/// Only hunk coordinates and unchanged context are ignored. This is still a
/// content heuristic, and must never authorize deletion without an archive.
fn same_subject_twins(
    repo: &Path,
    target: &str,
    tip: &str,
    facts: &mut HeuristicFacts,
) -> Classified<bool> {
    if has_merges(repo, target, tip)? {
        return Ok(false);
    }
    let cherry = facts
        .cherry(repo, target, tip)?
        .ok_or(ClassifyError::Pending)?;
    let grepo = crate::git_reads::cached_repo(repo)?;
    let (target_id, tip_id) = (quick_commit(repo, target)?, quick_commit(repo, tip)?);
    let mut twins = Vec::new();
    for (commit, merge) in commit_range(&grepo, target_id, tip_id)? {
        if !merge {
            twins.push((commit, facts.summary(&grepo, commit)?));
        }
    }
    // Ask for every patch the rule compares before comparing any.
    let mut unique = Vec::new();
    let mut pending = false;
    for (commit, _) in cherry.iter().filter(|(_, equivalent)| !equivalent) {
        let subject = facts.summary(&grepo, *commit)?;
        let subject = subject.trim().to_owned();
        let candidates: Vec<String> = twins
            .iter()
            .filter(|(_, twin_subject)| *twin_subject == subject)
            .map(|(twin, _)| twin.to_string())
            .collect();
        pending |= facts.zero_context(&commit.to_string(), None).is_none();
        for twin in &candidates {
            pending |= facts.zero_context(twin, None).is_none();
        }
        unique.push((commit.to_string(), candidates));
    }
    if pending {
        return Err(ClassifyError::Pending);
    }
    let mut found = false;
    for (commit, candidates) in unique {
        let patch = facts
            .zero_context(&commit, None)
            .ok_or(ClassifyError::Pending)?;
        let Some(patch) = context_free_patch(&patch) else {
            return Ok(false);
        };
        let mut matched = false;
        for twin in candidates {
            let twin = facts
                .zero_context(&twin, None)
                .ok_or(ClassifyError::Pending)?;
            if context_free_patch(&twin).as_ref() == Some(&patch) {
                matched = true;
                break;
            }
        }
        if !matched {
            return Ok(false);
        }
        found = true;
    }
    Ok(found)
}

/// Path, mode and changed lines of a zero-context patch, `None` for binary files.
fn context_free_patch(diff: &str) -> Option<Vec<String>> {
    let mut patch = Vec::new();
    let mut in_hunk = false;
    for line in diff.lines() {
        if line.starts_with("Binary files ") {
            return None;
        }
        if line.starts_with("diff --git ") {
            in_hunk = false;
            patch.push(line.to_owned());
        } else if line.starts_with("@@ ") {
            in_hunk = true;
        } else if (in_hunk && (line.starts_with(['+', '-', '\\'])))
            || line.starts_with("old mode ")
            || line.starts_with("new mode ")
            || line.starts_with("new file mode ")
            || line.starts_with("deleted file mode ")
        {
            patch.push(line.to_owned());
        }
    }
    Some(patch)
}

/// A conservative heuristic for revised twins from the branch audit. Require
/// 100% of added lines, with multiplicity, in the same regular file on target.
/// Deletions, mode changes, binary files and unrelated histories are not guessed.
fn content_superset(
    repo: &Path,
    target: &str,
    tip: &str,
    facts: &mut HeuristicFacts,
) -> Classified<bool> {
    use gix::objs::tree::EntryKind;
    let grepo = crate::git_reads::cached_repo(repo)?;
    let (target_id, tip_id) = (quick_commit(repo, target)?, quick_commit(repo, tip)?);
    let Some(base) = quick_merge_base(repo, target_id, tip_id)? else {
        return Ok(false);
    };
    let changes = tree_changes(
        &grepo,
        Some(quick_tree_of(&grepo, base)?),
        quick_tree_of(&grepo, tip_id)?,
    )?;
    let target_tree = grepo
        .find_tree(quick_tree_of(&grepo, target_id)?)
        .map_err(|e| e.to_string())?;
    let mut targets = Vec::new();
    for change in &changes {
        let regular = matches!(
            change.mode.kind(),
            EntryKind::Blob | EntryKind::BlobExecutable
        );
        let entry = target_tree
            .lookup_entry(change.path.split(|byte| *byte == b'/'))
            .map_err(|e| format!("could not read integrated content: {e}"))?;
        let target_kind = entry.as_ref().map(|entry| entry.mode().kind());
        if !matches!(change.status, 'A' | 'M')
            || !regular
            || target_kind != Some(change.mode.kind())
            || change
                .previous
                .is_some_and(|previous| previous.kind() != change.mode.kind())
        {
            return Ok(false);
        }
        let entry = entry.expect("kind compared above");
        let content = entry
            .object()
            .map_err(|e| format!("could not read integrated content: {e}"))?;
        targets.push((
            change.path.clone(),
            String::from_utf8_lossy(&content.data).into_owned(),
        ));
    }
    let diff = facts
        .zero_context(&tip_id.to_string(), Some(&base.to_string()))
        .ok_or(ClassifyError::Pending)?;
    let Some(additions) = added_lines_by_path(&diff) else {
        return Ok(false);
    };
    let mut found = false;
    for (path, content) in &targets {
        let mut remaining = HashMap::<&str, usize>::new();
        for line in content.lines() {
            *remaining.entry(line).or_default() += 1;
        }
        for added in additions.get(path).into_iter().flatten() {
            let count = remaining.entry(added).or_default();
            if *count == 0 {
                return Ok(false);
            }
            *count -= 1;
            found |= !added.trim().is_empty();
        }
    }
    Ok(found)
}

/// Added lines of a zero-context patch per file path. `None` when any file is
/// binary, lacks a final newline or loses a line.
fn added_lines_by_path(diff: &str) -> Option<HashMap<Vec<u8>, Vec<&str>>> {
    let mut files: HashMap<Vec<u8>, Vec<&str>> = HashMap::new();
    let mut path: Option<Vec<u8>> = None;
    let mut in_hunk = false;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            (path, in_hunk) = (None, false);
        } else if line.starts_with("Binary files ") || line.starts_with("\\ No newline") {
            return None;
        } else if line.starts_with("@@ ") {
            in_hunk = true;
        } else if !in_hunk {
            if let Some(name) = line.strip_prefix("+++ ") {
                let name = unquote_diff_path(name.strip_suffix('\t').unwrap_or(name));
                path = Some(name.strip_prefix(b"b/").unwrap_or(&name).to_vec());
            }
        } else if line.starts_with('-') {
            return None;
        } else if let Some(added) = line.strip_prefix('+') {
            files.entry(path.clone()?).or_default().push(added);
        }
    }
    Some(files)
}

/// Undo Git's C-style quoting of a path in a patch header.
fn unquote_diff_path(name: &str) -> Vec<u8> {
    let Some(quoted) = name
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'))
    else {
        return name.as_bytes().to_vec();
    };
    let bytes = quoted.as_bytes();
    let mut path = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        index += 1;
        if byte != b'\\' || index == bytes.len() {
            path.push(byte);
            continue;
        }
        let escaped = bytes[index];
        index += 1;
        path.push(match escaped {
            b'a' => 7,
            b'b' => 8,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 11,
            b'f' => 12,
            b'r' => b'\r',
            b'0'..=b'7' if index + 1 < bytes.len() => {
                let octal = &quoted[index - 1..index + 2];
                index += 2;
                u8::from_str_radix(octal, 8).unwrap_or(escaped)
            }
            other => other,
        });
    }
    path
}

/// `git cherry` marks every branch commit `-`: an upstream commit carries the
/// same patch. Merge commits and their resolution changes are not covered.
fn patches_integrated_in(
    repo: &Path,
    target: &str,
    tip: &str,
    facts: &mut HeuristicFacts,
) -> Classified<bool> {
    if has_merges(repo, target, tip)? {
        return Ok(false);
    }
    let cherry = facts
        .cherry(repo, target, tip)?
        .ok_or(ClassifyError::Pending)?;
    Ok(cherry.iter().all(|(_, equivalent)| *equivalent))
}

type MonitoringSignature = Option<(std::time::SystemTime, u64)>;

fn monitoring_signature(path: &Path) -> MonitoringSignature {
    #[cfg(test)]
    MONITORING_SIGNATURE_READS.with(|reads| reads.set(reads.get() + 1));
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

#[derive(Clone)]
struct MonitoringFile {
    signature: MonitoringSignature,
    digest: Vec<u8>,
    symbolic: Option<String>,
}

#[derive(Default)]
struct MonitoringRefs {
    packed: MonitoringSignature,
    initialized: bool,
    watching: bool,
    watch_registered: bool,
    verify_files: bool,
    changed_paths: std::collections::HashSet<PathBuf>,
    targets: std::collections::BTreeMap<String, (String, Option<String>)>,
    loose: HashMap<PathBuf, MonitoringSignature>,
    directories: HashMap<PathBuf, (MonitoringSignature, Vec<(PathBuf, bool)>)>,
    files: HashMap<PathBuf, MonitoringFile>,
}

// The mutex single-flights snapshots for this checkout, including standalone
// callers outside the app's repository diff cache. Values retain hashes, not logs.
static MONITORING_REFS: LazyLock<
    moka::sync::Cache<PathBuf, Arc<std::sync::Mutex<MonitoringRefs>>>,
> = LazyLock::new(|| moka::sync::Cache::builder().max_capacity(64).build());

/// Enable path-driven snapshots only after the app has armed its Git watches.
/// Watch failures and stop transitions restore signature validation.
pub fn set_monitoring_watch_active(repo: &Path, active: bool) {
    let cache = MONITORING_REFS.get_with(repo.to_path_buf(), || {
        Arc::new(std::sync::Mutex::new(MonitoringRefs::default()))
    });
    if let Ok(mut snapshot) = cache.lock() {
        snapshot.watch_registered = active;
        // Some backends return from watch() before the stream is armed. Keep
        // signature validation until a delivered event proves it is live.
        snapshot.watching = false;
        snapshot.initialized = false;
        snapshot.verify_files = true;
    }
}

/// Feed the existing repository watcher; never start a second recursive watcher.
/// The snapshot lock serializes updates with refresh: events arriving during a
/// refresh remain pending for the next coalesced refresh, not cleared mid-read.
pub fn monitoring_paths_changed(repo: &Path, paths: &[PathBuf]) {
    let Some(cache) = MONITORING_REFS.get(repo) else {
        return;
    };
    if let Ok(mut snapshot) = cache.lock() {
        let git = repo.join(".git");
        let paths: Vec<_> = paths
            .iter()
            .filter(|path| {
                *path == &git
                    || *path == &git.join("HEAD")
                    || *path == &git.join("config")
                    || *path == &git.join("packed-refs")
                    || path.starts_with(git.join("refs"))
                    || path.starts_with(git.join("logs/refs/heads"))
            })
            .cloned()
            .collect();
        if paths.is_empty() {
            return;
        }
        if snapshot.watch_registered && !snapshot.watching {
            snapshot.watching = true;
            snapshot.initialized = false;
            snapshot.verify_files = true;
        }
        if snapshot.changed_paths.len().saturating_add(paths.len()) > 4096 {
            snapshot.initialized = false;
            snapshot.verify_files = true;
            snapshot.changed_paths.clear();
        } else {
            snapshot.changed_paths.extend(paths);
        }
    }
}

impl MonitoringRefs {
    fn read_file(&mut self, path: &Path, required: bool) -> Result<MonitoringFile, String> {
        if self.watching
            && !self.verify_files
            && !self.changed_paths.contains(path)
            && let Some(file) = self.files.get(path)
        {
            return Ok(file.clone());
        }
        let signature = monitoring_signature(path);
        if let Some(file) = self.files.get(path)
            && file.signature == signature
        {
            return Ok(file.clone());
        }
        #[cfg(test)]
        if required {
            MONITORING_COMMON_READS.with(|reads| reads.set(reads.get() + 1));
        } else {
            MONITORING_LOG_READS.with(|reads| reads.set(reads.get() + 1));
        }
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if !required && error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.to_string()),
        };
        let file = MonitoringFile {
            signature,
            digest: Sha256::digest(&bytes).to_vec(),
            symbolic: bytes
                .strip_prefix(b"ref: ")
                .map(|name| String::from_utf8_lossy(name).trim().to_owned()),
        };
        // A concurrent write must be checked again, not cached as a new generation.
        if monitoring_signature(path) == signature {
            self.files.insert(path.to_path_buf(), file.clone());
        } else {
            self.files.remove(path);
        }
        Ok(file)
    }

    fn loose_files(&mut self, dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
        let signature = monitoring_signature(dir);
        let cached = self
            .directories
            .get(dir)
            .filter(|(old, _)| *old == signature);
        let entries = if let Some((_, entries)) = cached {
            entries.clone()
        } else {
            let entries = match std::fs::read_dir(dir) {
                Ok(entries) => entries
                    .map(|entry| {
                        let entry = entry?;
                        Ok::<_, std::io::Error>((entry.path(), entry.file_type()?.is_dir()))
                    })
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| error.to_string())?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(error) => return Err(error.to_string()),
            };
            self.directories
                .insert(dir.to_path_buf(), (signature, entries.clone()));
            entries
        };
        for (path, is_dir) in entries {
            if is_dir {
                self.loose_files(&path, files)?;
            } else if path.extension().is_none_or(|extension| extension != "lock") {
                files.push(path);
            }
        }
        Ok(())
    }

    fn refresh(&mut self, repo: &gix::Repository) -> Result<(), String> {
        use gix::bstr::ByteSlice;
        if self.watching && self.initialized {
            let common = repo.common_dir();
            let refs = common.join("refs");
            let broad = self.changed_paths.iter().any(|path| {
                path == common
                    || path == &common.join("packed-refs")
                    || (path.starts_with(&refs)
                        && (path.is_dir()
                            || self.targets.keys().any(|name| {
                                common.join(name).starts_with(path) && common.join(name) != *path
                            })))
            });
            if !broad {
                let paths: Vec<_> = self
                    .changed_paths
                    .iter()
                    .filter(|path| {
                        path.starts_with(&refs)
                            && path.extension().is_none_or(|extension| extension != "lock")
                    })
                    .cloned()
                    .collect();
                for path in paths {
                    let name = path
                        .strip_prefix(common)
                        .map_err(|e| e.to_string())?
                        .components()
                        .map(|part| part.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/");
                    match repo
                        .try_find_reference(name.as_str())
                        .map_err(|e| e.to_string())?
                    {
                        Some(reference) => {
                            self.targets
                                .insert(name.clone(), monitoring_target(&reference));
                        }
                        None => {
                            self.targets.remove(&name);
                        }
                    }
                    if let Some(branch) = name.strip_prefix("refs/heads/") {
                        self.changed_paths
                            .insert(common.join("logs/refs/heads").join(branch));
                    }
                }
                return Ok(());
            }
            self.verify_files = true;
        }
        let packed = monitoring_signature(&repo.common_dir().join("packed-refs"));
        let full = !self.initialized || packed != self.packed;
        // Sample loose-file generations before reading targets. A write racing
        // the snapshot then differs on the next refresh instead of being sealed
        // into the cache with a newer signature than the value it describes.
        let mut files = Vec::new();
        self.loose_files(&repo.common_dir().join("refs"), &mut files)?;
        let mut loose = HashMap::new();
        for path in &files {
            loose.insert(path.clone(), monitoring_signature(path));
        }
        if full {
            let references = repo.references().map_err(|error| error.to_string())?;
            #[cfg(test)]
            MONITORING_REF_ENUMERATIONS.with(|reads| reads.set(reads.get() + 1));
            let mut targets = std::collections::BTreeMap::new();
            for reference in references.all().map_err(|error| error.to_string())? {
                let reference = reference.map_err(|error| error.to_string())?;
                targets.insert(
                    reference.name().as_bstr().to_str_lossy().into_owned(),
                    monitoring_target(&reference),
                );
            }
            self.targets = targets;
        }
        if !full {
            let paths: std::collections::HashSet<_> =
                loose.keys().chain(self.loose.keys()).collect();
            for path in paths {
                if self.loose.get(path) == loose.get(path) {
                    continue;
                }
                let name = path
                    .strip_prefix(repo.common_dir())
                    .map_err(|e| e.to_string())?
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                match repo
                    .try_find_reference(name.as_str())
                    .map_err(|e| e.to_string())?
                {
                    Some(reference) => {
                        self.targets.insert(name, monitoring_target(&reference));
                    }
                    None => {
                        self.targets.remove(&name);
                    }
                }
            }
        }
        self.loose = loose;
        self.packed = packed;
        self.initialized = true;
        Ok(())
    }
}

fn monitoring_target(reference: &gix::Reference<'_>) -> (String, Option<String>) {
    use gix::bstr::ByteSlice;
    let symbolic = match reference.target() {
        gix::refs::TargetRef::Symbolic(target) => {
            Some(target.as_bstr().to_str_lossy().into_owned())
        }
        gix::refs::TargetRef::Object(_) => None,
    };
    (format!("{:?}", reference.target()), symbolic)
}

/// Reuse unchanged ref and reflog pieces across sidebar refreshes. Metadata
/// signatures also cover standalone callers that do not own an app watcher.
pub fn monitoring_ref_keys(
    repo: &Path,
    branches: &[String],
) -> Result<HashMap<String, String>, String> {
    if branches.is_empty() {
        return Ok(HashMap::new());
    }
    let grepo = crate::git_reads::cached_repo(repo)?;
    let cache = MONITORING_REFS.get_with(repo.to_path_buf(), || {
        Arc::new(std::sync::Mutex::new(MonitoringRefs::default()))
    });
    let mut snapshot = cache.lock().map_err(|error| error.to_string())?;
    if let Err(error) = snapshot.refresh(&grepo) {
        *snapshot = MonitoringRefs::default();
        return Err(error);
    }
    let head = snapshot.read_file(&grepo.git_dir().join("HEAD"), true)?;
    let config = snapshot.read_file(&grepo.common_dir().join("config"), true)?;
    let mut common = Sha256::new();
    // Any remote can prove containment; keep all remote dependencies without
    // reopening their files on every local commit.
    for (name, (target, _)) in &snapshot.targets {
        if name.starts_with("refs/remotes/") {
            common.update(format!("{name}={target}\0").as_bytes());
        }
    }
    let origin_default = snapshot
        .targets
        .get("refs/remotes/origin/HEAD")
        .and_then(|(_, symbolic)| symbolic.as_deref())
        .and_then(|name| name.strip_prefix("refs/remotes/origin/"));
    let mut defaults = vec!["main", "master"];
    defaults.extend(origin_default);
    defaults.sort_unstable();
    defaults.dedup();
    for branch in defaults {
        let name = format!("refs/heads/{branch}");
        common.update(format!("{name}={:?}\0", snapshot.targets.get(&name)).as_bytes());
    }
    common.update(head.digest);
    // Resolve symbolic HEAD from the shared snapshot, not another ref-store read.
    let mut symbolic = head.symbolic.as_deref();
    for _ in 0..16 {
        let Some(name) = symbolic else { break };
        let target = snapshot.targets.get(name);
        common.update(format!("{name}={target:?}\0").as_bytes());
        symbolic = target.and_then(|(_, next)| next.as_deref());
    }
    common.update(config.digest);
    let mut keys = HashMap::new();
    for branch in branches {
        let mut digest = common.clone();
        let name = format!("refs/heads/{branch}");
        digest.update(format!("{name}={:?}\0", snapshot.targets.get(&name)).as_bytes());
        let log = snapshot.read_file(
            &grepo.common_dir().join("logs/refs/heads").join(branch),
            false,
        )?;
        digest.update(log.digest);
        keys.insert(branch.clone(), hex::encode(digest.finalize()));
    }
    snapshot.changed_paths.clear();
    snapshot.verify_files = false;
    Ok(keys)
}

#[cfg(test)]
thread_local! {
    static MONITORING_COMMON_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static MONITORING_REF_ENUMERATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static MONITORING_LOG_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static MONITORING_SIGNATURE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Standalone callers get the same dependency set as a batched sidebar refresh.
pub fn monitoring_ref_key(repo: &Path, branch: &str) -> Result<String, String> {
    monitoring_ref_keys(repo, &[branch.to_owned()])?
        .remove(branch)
        .ok_or_else(|| "missing monitoring ref key".to_string())
}

type MonitoringMerge = (WorkspaceCommitStatus, Option<String>);
/// Merge verdict, branch tip and integration base it was computed against.
type MonitoringVerdict = (MonitoringMerge, String, Option<String>);
type MonitoringLocalMerge = MonitoringVerdict;
static MONITORING_MERGES: LazyLock<
    moka::sync::Cache<(PathBuf, String, String), MonitoringLocalMerge>,
> = LazyLock::new(|| {
    // One entry per local branch of every monitored repository. Below the branch
    // count, LRU eviction recomputes branches whose refs never moved (about 1170
    // branches in three repositories on 2026-11-04, each miss 8+ git processes).
    moka::sync::Cache::builder().max_capacity(16_384).build()
});

/// Default branch per repository for monitoring reads only. Resolving it starts
/// several git processes (`worktree list`, `rev-parse` per candidate), and a
/// monitoring refresh used to repeat that once per branch. The default branch
/// changes only when a remote HEAD moves, so a short reuse window is enough.
/// Destructive preflights call `get_remote_default_branch` directly.
static MONITORING_DEFAULTS: LazyLock<moka::sync::Cache<PathBuf, String>> = LazyLock::new(|| {
    moka::sync::Cache::builder()
        .max_capacity(256)
        .time_to_live(std::time::Duration::from_secs(10))
        .build()
});

/// Monitoring verdicts of `(branch, ref key)` pairs without PR proof. Cache
/// misses are classified together, so their content heuristics share one set of
/// git processes (#3024-58fe).
pub(crate) fn monitoring_branch_merges(
    repo: &Path,
    branches: &[(String, String)],
) -> Result<Vec<MonitoringVerdict>, String> {
    let key = |(branch, ref_key): &(String, String)| {
        (repo.to_path_buf(), branch.clone(), ref_key.clone())
    };
    let mut verdicts: Vec<_> = branches
        .iter()
        .map(|branch| MONITORING_MERGES.get(&key(branch)))
        .collect();
    let missing: Vec<usize> = (0..branches.len())
        .filter(|&i| verdicts[i].is_none())
        .collect();
    if !missing.is_empty() {
        let default = MONITORING_DEFAULTS
            .try_get_with(repo.to_path_buf(), || {
                get_remote_default_branch(&repo.to_string_lossy())
            })
            .map_err(|e: Arc<String>| (*e).clone())?;
        let tips = missing
            .iter()
            .map(|&i| {
                let branch = &branches[i].0;
                Ok((
                    branch.clone(),
                    quick_rev(repo, &format!("refs/heads/{branch}"))?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let merges = classify_branch_merges(repo, &tips, &default, |_, _, _| false);
        // The base moves with the same refs the key covers, so it is cached with the verdict.
        let base = integration_base_oid(repo, &default);
        for ((index, (_, tip)), merge) in missing.into_iter().zip(tips).zip(merges) {
            let verdict = (merge?, tip, base.clone());
            MONITORING_MERGES.insert(key(&branches[index]), verdict.clone());
            verdicts[index] = Some(verdict);
        }
    }
    Ok(verdicts.into_iter().flatten().collect())
}

/// Cache only monitoring reads. Destructive preflights still classify freshly.
/// A semantic ref key rather than TTL means file saves never run cherry/merge-tree.
pub(crate) fn monitoring_branch_merge(
    repo: &Path,
    branch: &str,
    ref_key: &str,
    with_pr: bool,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> Result<MonitoringVerdict, String> {
    let (local, tip, base) =
        monitoring_branch_merges(repo, &[(branch.to_owned(), ref_key.to_owned())])?
            .pop()
            .expect("one verdict per branch");
    // PR state changes independently of local refs. Reapply its current proof
    // on the caller's existing refresh lifecycle, never cache it with local Git.
    if with_pr
        && (matches!(
            local.0,
            WorkspaceCommitStatus::Unmerged | WorkspaceCommitStatus::PushedUnmerged
        ) || local.1.as_deref() == Some("content_superset"))
        && pr_proves_tip(repo, branch, &tip)
    {
        Ok((
            (WorkspaceCommitStatus::Merged, Some("github_pr".into())),
            tip,
            base,
        ))
    } else {
        Ok((local, tip, base))
    }
}

/// The sidebar needs dirty/merged badges, not the removal fingerprint and
/// recursive submodule recovery inventory. These are computed by the fresh
/// lifecycle preflight only. The repository diff cache coalesces concurrent refreshes.
pub fn inspect_workspace_monitoring_with_pr(
    base_repo: &Path,
    workspace: &WorkspaceWorktree,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> WorkspaceLifecycleStatus {
    let key = monitoring_ref_key(base_repo, &workspace.branch);
    inspect_workspace_monitoring_with_key(
        base_repo,
        workspace,
        key.as_deref().map_err(String::as_str),
        pr_proves_tip,
    )
}

/// Consume the shared snapshot instead of reopening its ref store per workspace.
pub fn inspect_workspace_monitoring_with_key(
    base_repo: &Path,
    workspace: &WorkspaceWorktree,
    ref_key: Result<&str, &str>,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> WorkspaceLifecycleStatus {
    let path = Path::new(&workspace.path);
    let dirty = crate::git_reads::GixGitReads::dirty_files(path)
        .map(Ok)
        .unwrap_or_else(|| dirty_files_at(path));
    inspect_workspace_monitoring_with_status(base_repo, workspace, ref_key, dirty, pr_proves_tip)
}

/// Monitoring alone may supply a shared status result; removal preflights stay fresh.
pub fn inspect_workspace_monitoring_with_status(
    base_repo: &Path,
    workspace: &WorkspaceWorktree,
    ref_key: Result<&str, &str>,
    dirty: Result<usize, String>,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> WorkspaceLifecycleStatus {
    let result = (|| -> Result<WorkspaceLifecycleStatus, String> {
        let dirty_files = dirty?;
        let ref_key = ref_key.map_err(str::to_owned)?;
        let ((commit_status, merge_proof), tip, base) =
            monitoring_branch_merge(base_repo, &workspace.branch, ref_key, true, pr_proves_tip)?;
        Ok(WorkspaceLifecycleStatus {
            dirty_files: Some(dirty_files),
            missing_checkout: false,
            dirty_fingerprint: None,
            submodule_unpushed_commits: Vec::new(),
            commit_status,
            merge_proof,
            tip: Some(tip),
            base,
            removal_safety: if dirty_files > 0 {
                WorkspaceRemovalSafety::RequiresForce
            } else {
                WorkspaceRemovalSafety::Safe
            },
            error: None,
        })
    })();
    result.unwrap_or_else(|error| WorkspaceLifecycleStatus {
        dirty_files: None,
        missing_checkout: false,
        dirty_fingerprint: None,
        submodule_unpushed_commits: Vec::new(),
        commit_status: WorkspaceCommitStatus::Unknown,
        merge_proof: None,
        tip: None,
        base: None,
        removal_safety: WorkspaceRemovalSafety::Unknown,
        error: Some(error),
    })
}

pub fn inspect_workspace_lifecycle_with_pr(
    base_repo: &Path,
    workspace_id: &str,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> WorkspaceLifecycleStatus {
    inspect_workspace_lifecycle_resolved_with_pr(
        base_repo,
        resolve_removable_workspace(base_repo, workspace_id),
        false,
        pr_proves_tip,
    )
}

/// Listing already owns the inventory. Reuse unchanged integration proofs, but
/// always read fresh checkout safety fields; removal preflights never use this cache.
pub fn inspect_workspace_listing_with_pr(
    base_repo: &Path,
    workspace: &WorkspaceWorktree,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> WorkspaceLifecycleStatus {
    inspect_workspace_lifecycle_resolved_with_pr(
        base_repo,
        Ok(workspace.clone()),
        true,
        pr_proves_tip,
    )
}

/// Commit the default branch's integration base resolves to now, recorded next
/// to the verdict so a consumer can tell which base the proof was computed against.
fn integration_base_oid(base_repo: &Path, default: &str) -> Option<String> {
    let base = integration_bases(base_repo, default).into_iter().next()?;
    quick_rev(base_repo, &format!("{base}^{{commit}}")).ok()
}

fn lifecycle_branch_merge(
    base_repo: &Path,
    branch: &str,
    tip: &str,
    monitoring: bool,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> Result<MonitoringVerdict, String> {
    // During rebase the checkout HEAD may differ from its branch ref. The
    // monitoring cache classifies the ref, so retain fresh HEAD classification
    // in that case rather than changing the lifecycle verdict.
    let branch_matches_head = monitoring
        && crate::git_reads::cached_repo(base_repo)
            .ok()
            .and_then(|repo| {
                repo.rev_parse_single(format!("refs/heads/{branch}").as_str())
                    .ok()
                    .map(|id| id == tip)
            })
            .unwrap_or(false);
    if branch_matches_head {
        let ref_key = monitoring_ref_key(base_repo, branch)?;
        monitoring_branch_merge(base_repo, branch, &ref_key, true, pr_proves_tip)
    } else {
        let default = get_remote_default_branch(&base_repo.to_string_lossy())?;
        let merge = classify_branch_merge(base_repo, branch, tip, &default, pr_proves_tip)?;
        Ok((
            merge,
            tip.to_owned(),
            integration_base_oid(base_repo, &default),
        ))
    }
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static LIFECYCLE_TIMINGS: std::cell::RefCell<Vec<(String, Duration)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(any(test, feature = "test-support"))]
pub fn take_lifecycle_timings() -> Vec<(String, Duration)> {
    LIFECYCLE_TIMINGS.with(|timings| std::mem::take(&mut *timings.borrow_mut()))
}

fn inspect_workspace_lifecycle_resolved_with_pr(
    base_repo: &Path,
    workspace: Result<WorkspaceWorktree, String>,
    monitoring: bool,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> WorkspaceLifecycleStatus {
    let inspected = (|| -> Result<WorkspaceLifecycleStatus, String> {
        let workspace = workspace?;
        if !Path::new(&workspace.path).exists() {
            let tip = rev_at(base_repo, &format!("refs/heads/{}", workspace.branch))?;
            let ((commit_status, merge_proof), tip, base) = lifecycle_branch_merge(
                base_repo,
                &workspace.branch,
                &tip,
                monitoring,
                pr_proves_tip,
            )?;
            return Ok(WorkspaceLifecycleStatus {
                dirty_files: None,
                missing_checkout: true,
                dirty_fingerprint: None,
                submodule_unpushed_commits: Vec::new(),
                commit_status,
                merge_proof,
                tip: Some(tip),
                base,
                removal_safety: WorkspaceRemovalSafety::RequiresForce,
                error: None,
            });
        }
        let (dirty_files, dirty_fingerprint, submodule_unpushed_commits, tip) =
            workspace_safety_at(Path::new(&workspace.path))?;
        let dirty = dirty_files > 0;
        let ((commit_status, merge_proof), _, base) = lifecycle_branch_merge(
            base_repo,
            &workspace.branch,
            &tip,
            monitoring,
            pr_proves_tip,
        )?;
        Ok(WorkspaceLifecycleStatus {
            dirty_files: Some(dirty_files),
            missing_checkout: false,
            dirty_fingerprint: Some(dirty_fingerprint),
            submodule_unpushed_commits,
            commit_status,
            merge_proof,
            tip: Some(tip),
            base,
            removal_safety: if dirty {
                WorkspaceRemovalSafety::RequiresForce
            } else {
                WorkspaceRemovalSafety::Safe
            },
            error: None,
        })
    })();

    inspected.unwrap_or_else(|error| WorkspaceLifecycleStatus {
        dirty_files: None,
        missing_checkout: false,
        dirty_fingerprint: None,
        submodule_unpushed_commits: Vec::new(),
        commit_status: WorkspaceCommitStatus::Unknown,
        merge_proof: None,
        tip: None,
        base: None,
        removal_safety: WorkspaceRemovalSafety::Unknown,
        error: Some(error),
    })
}

/// Resolve a workspace id through git's linked-worktree list.
pub fn resolve_any_workspace(
    base_repo: &Path,
    workspace_id: &str,
) -> Result<WorkspaceWorktree, String> {
    let workspace = resolve_inventory_workspace(base_repo, workspace_id)?;
    if is_archived_checkout(Path::new(&workspace.path)) {
        return Err(format!(
            "No workspace found for id '{workspace_id}' in '{}'",
            base_repo.display()
        ));
    }
    Ok(workspace)
}

/// Resolve fresh discovery inventory, including pooled checkouts, for removal.
/// Sidebar discovery and preflight must not rebuild identity from porcelain:
/// Git expands symbolic branch refs there, unlike the checkout's own HEAD.
pub fn resolve_removable_workspace(
    base_repo: &Path,
    workspace_id: &str,
) -> Result<WorkspaceWorktree, String> {
    resolve_inventory_workspace(base_repo, workspace_id)
        .or_else(|_| resolve_missing_registered_workspace(base_repo, workspace_id))
}

fn resolve_inventory_workspace(
    base_repo: &Path,
    workspace_id: &str,
) -> Result<WorkspaceWorktree, String> {
    let mut inventory = git_reads()
        .worktree_inventory(base_repo, None)
        .map_err(|error| format!("git worktree list failed: {error}"))?;
    if let Some(mut workspace) = inventory.worktree_paths.remove(workspace_id) {
        workspace.warm_artifacts = None;
        return Ok(workspace);
    }
    Err(format!(
        "No workspace found for id '{workspace_id}' in '{}'",
        base_repo.display()
    ))
}

/// Removal alone may resolve a registered checkout whose directory disappeared.
/// The normal workspace listing deliberately hides these stale entries.
fn resolve_missing_registered_workspace(
    base_repo: &Path,
    workspace_id: &str,
) -> Result<WorkspaceWorktree, String> {
    let listed = git_cmd(base_repo)
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|error| format!("git worktree list failed: {error}"))?;
    for entry in parse_worktree_entries(&listed.stdout) {
        let Some(branch) = entry.branch else { continue };
        let path = PathBuf::from(&entry.path);
        if workspace_id_of_worktree(&branch) == workspace_id
            && !path.exists()
            && registered_worktree_admin_dir(base_repo, &path)?.is_some()
        {
            return Ok(WorkspaceWorktree {
                branch,
                path: entry.path,
                kind: WorkspaceKind::Worktree,
                creator_session: worktree_creator_session(&path),
                warm_artifacts: None,
                lifecycle_status: None,
            });
        }
    }
    Err(format!(
        "No workspace found for id '{workspace_id}' in '{}'",
        base_repo.display()
    ))
}

/// A workspace, however it was built.
///
/// One type for both mechanisms on purpose: the caller asked for a workspace,
/// and everything downstream — the sidebar row, publish, remove — needs to know
/// which one it got rather than infer it from the directory's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceKind {
    Worktree,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedWorkspace {
    /// The linked worktree id. It currently equals the branch name.
    pub workspace_id: String,
    pub path: PathBuf,
    pub branch: String,
    pub kind: WorkspaceKind,
    /// Failures encountered while warming ignored build directories.
    pub warnings: Vec<String>,
    /// Git-ignored build directories clonefiled in from the parent so a linked
    /// worktree starts warm.
    pub warmed_directories: usize,
}

impl CreatedWorkspace {
    pub fn instruction_payload_pending(&self) -> serde_json::Value {
        let mut payload = self.instruction_payload();
        payload["warm_artifacts"]["status"] = serde_json::json!("pending");
        payload["warm_artifacts"]["note"] = serde_json::json!(
            "Build inputs are still being copied. Check this workspace's warm_artifacts.status with get_worktree_paths(repo_path) or GET /worktrees/paths?path=<repo_path>. Wait for done or failed before installing dependencies or building here."
        );
        payload
    }

    /// What the caller needs to know to USE this workspace, at the moment it
    /// can act on it.
    ///
    /// Boss ruled out every enforcement layer — no deny hooks, no shell
    /// override, no PATH shim — so this response is the only instruction
    /// channel there is. It states the things a model would otherwise get
    /// wrong by reflex, with their consequences, rather than in a preamble read
    /// 200k tokens ago:
    ///
    /// - inherited work in progress is not the model's own bug,
    /// - the warm artifacts are already there, so setting up is not a build,
    /// - and, for a clone, that the parent cannot see this branch — the failure
    ///   is silent, because `git merge` in the parent finds a same-named ref
    ///   and merges the WRONG one.
    pub fn instruction_payload(&self) -> serde_json::Value {
        let warm = crate::cow::warm_artifacts(&self.path);
        let warm_state = if WARM_STATES.contains_key(&warm_key(&self.path)) {
            warm_status(&self.path)
        } else if self.warnings.is_empty() {
            serde_json::json!({"status": "done"})
        } else {
            serde_json::json!({"status": "failed", "reason": self.warnings.join("; ")})
        };
        let isolation = "This is a linked worktree: refs and objects are shared with the parent \
            repository, so your commits are visible there immediately."
            .to_string();

        let setup = if warm.is_empty() {
            "No build output came with this workspace.".to_string()
        } else {
            "These came with the workspace at near-zero cost. Do NOT run an install or a full build \
             to \"set up\" — they are already warm. Run one only if a lockfile or a dependency \
             actually changed."
                .to_string()
        };

        serde_json::json!({
            "workspace_id": self.workspace_id,
            "path": self.path.to_string_lossy(),
            "branch": self.branch,
            "kind": self.kind,
            "warnings": self.warnings,
            "state": {
                "carried_over": 0,
                "note": "Tracked changes are not carried over: this workspace starts from a clean checkout.",
            },
            "warm_artifacts": {
                "status": warm_state["status"],
                "reason": warm_state.get("reason"),
                "present": warm,
                "warmed_directories": self.warmed_directories,
                "note": setup,
            },
            "isolation": isolation,
        })
    }
}

/// Durable allocation state lives in Git's per-checkout administration directory,
/// outside the source tree and independent of session discovery.
fn allocation_marker(base_repo: &Path, checkout: &Path) -> Result<PathBuf, String> {
    registered_worktree_admin_dir(base_repo, checkout)?
        .map(|admin| admin.join("tuic-allocation"))
        .ok_or_else(|| "Cannot reserve an unregistered checkout".into())
}

pub fn reserve_worktree(base_repo: &Path, checkout: &Path) -> Result<(), String> {
    write_allocation(base_repo, checkout, "reserved")
}

/// Refuse unattended cleanup during the first five minutes of an allocation.
/// The marker is rewritten on reuse, unlike the checkout directory's birth time.
/// Call while holding `allocation_guard` until the cleanup effect is complete.
/// A checkout TUIC never allocated (plain `git worktree add`, e.g. an agent's own
/// worktree) has no marker; its age is the `gitdir` file Git writes at creation.
pub fn guard_recent_allocation(base_repo: &Path, checkout: &Path) -> Result<(), String> {
    let marker = allocation_marker(base_repo, checkout)?;
    let metadata = match std::fs::metadata(&marker) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::metadata(marker.with_file_name("gitdir"))
        }
        other => other,
    }
    .map_err(|error| format!("Cannot verify allocation age for automatic cleanup: {error}"))?;
    let modified = metadata
        .modified()
        .map_err(|error| format!("Cannot read allocation age for automatic cleanup: {error}"))?;
    let age = modified
        .elapsed()
        .map_err(|error| format!("Allocation timestamp is in the future: {error}"))?;
    if age < std::time::Duration::from_secs(300) {
        return Err("Automatic cleanup waits five minutes after allocation".into());
    }
    Ok(())
}

fn write_allocation(base_repo: &Path, checkout: &Path, state: &str) -> Result<(), String> {
    let marker = allocation_marker(base_repo, checkout)?;
    let mut file = tempfile::NamedTempFile::new_in(marker.parent().unwrap())
        .map_err(|error| format!("Cannot create allocation marker: {error}"))?;
    use std::io::Write;
    file.write_all(state.as_bytes())
        .and_then(|()| file.as_file().sync_all())
        .map_err(|error| format!("Cannot write allocation marker: {error}"))?;
    file.persist(marker)
        .map_err(|error| format!("Cannot publish allocation marker: {error}"))?;
    Ok(())
}

/// Explicit archive/removal is the completion source; an ancestor tip alone is not.
pub fn finish_worktree(base_repo: &Path, checkout: &Path) -> Result<(), String> {
    write_allocation(base_repo, checkout, "finished")
}

/// Serialize create/recycle across processes; dropping the file releases the lock.
pub fn allocation_guard(base_repo: &Path) -> Result<std::fs::File, String> {
    let file = open_allocation_lock(base_repo)?;
    file.lock()
        .map_err(|error| format!("Cannot acquire worktree allocation lock: {error}"))?;
    Ok(file)
}

/// Keep cannot wait for an archive script that may call back into Keep.
pub fn try_allocation_guard(base_repo: &Path) -> Result<std::fs::File, String> {
    let file = open_allocation_lock(base_repo)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            Err("Worktree operation in progress; retry Keep after it finishes".into())
        }
        Err(std::fs::TryLockError::Error(error)) => {
            Err(format!("Cannot acquire worktree allocation lock: {error}"))
        }
    }
}

fn open_allocation_lock(base_repo: &Path) -> Result<std::fs::File, String> {
    let common = rev_at(base_repo, "--git-common-dir")?;
    let lock = base_repo.join(common).join("tuic-allocation-lock");
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock)
        .map_err(|error| {
            format!(
                "Cannot open worktree allocation lock {}: {error}",
                lock.display()
            )
        })
}

/// At the domain boundary the app supplies authoritative live-session exclusion.
/// Completed checkouts are reused only after fresh Git safety evidence passes.
pub fn create_workspace_recycling(
    worktrees_dir: &Path,
    config: &WorktreeConfig,
    base_ref: Option<&str>,
    available: impl Fn(&Path) -> bool,
) -> Result<(CreatedWorkspace, Option<WorkspaceWorktree>), String> {
    create_workspace_recycling_with_creator(worktrees_dir, config, base_ref, available, None)
}

/// Persist provenance under the same lock that publishes an allocation to API inventory.
pub fn create_workspace_recycling_with_creator(
    worktrees_dir: &Path,
    config: &WorktreeConfig,
    base_ref: Option<&str>,
    available: impl Fn(&Path) -> bool,
    creator_session: Option<&str>,
) -> Result<(CreatedWorkspace, Option<WorkspaceWorktree>), String> {
    let repo = Path::new(&config.base_repo);
    let _allocation = allocation_guard(repo)?;
    let result = create_workspace_recycling_locked(worktrees_dir, config, base_ref, available)?;
    let admin = registered_worktree_admin_dir(repo, &result.0.path)?
        .ok_or("Cannot record creator for unregistered checkout")?;
    let marker = admin.join("tuic-creator-session.json");
    let mut file = tempfile::NamedTempFile::new_in(&admin)
        .map_err(|error| format!("Cannot create creator marker: {error}"))?;
    use std::io::Write;
    file.write_all(serde_json::to_string(&creator_session).unwrap().as_bytes())
        .and_then(|()| file.as_file().sync_all())
        .map_err(|error| format!("Cannot write creator marker: {error}"))?;
    file.persist(marker)
        .map_err(|error| format!("Cannot publish creator marker: {error}"))?;
    Ok(result)
}

/// Missing markers identify legacy or externally created worktrees explicitly.
pub fn worktree_creator_session(checkout: &Path) -> Option<String> {
    let admin = crate::git::resolve_git_dir(checkout)?;
    serde_json::from_slice(&std::fs::read(admin.join("tuic-creator-session.json")).ok()?).ok()?
}

fn create_workspace_recycling_locked(
    worktrees_dir: &Path,
    config: &WorktreeConfig,
    base_ref: Option<&str>,
    available: impl Fn(&Path) -> bool,
) -> Result<(CreatedWorkspace, Option<WorkspaceWorktree>), String> {
    let repo = Path::new(&config.base_repo);
    let branch = config
        .branch
        .clone()
        .unwrap_or_else(|| sanitize_name(&config.task_name));
    ensure_branch_has_no_workspace(repo, &branch)?;
    let destination = worktrees_dir.join(worktree_dir_name(&config.task_name)?);
    if let Some(restored) =
        restore_archived_checkout(repo, &branch, &destination, worktrees_dir, &available)?
    {
        return Ok((restored, None));
    }
    // An existing destination or ref keeps the established creation semantics.
    if config.create_branch
        && !destination.exists()
        && rev_at(repo, &format!("refs/heads/{branch}")).is_err()
    {
        let listed = git_cmd(repo)
            .args(["worktree", "list", "--porcelain"])
            .run()
            .map_err(|error| format!("Cannot list recycling candidates: {error}"))?;
        for entry in parse_worktree_entries(&listed.stdout) {
            let Some(old_branch) = entry.branch else {
                continue;
            };
            let old_path = PathBuf::from(&entry.path);
            let Ok(marker) = allocation_marker(repo, &old_path) else {
                continue;
            };
            if std::fs::read_to_string(&marker).ok().as_deref() != Some("finished")
                || !available(&old_path)
                || has_operation_in_progress(&entry.path)
                || marker.parent().unwrap().join("locked").exists()
                || warm_status(&old_path)["status"] == "pending"
            {
                continue;
            }
            // Copy proof permits cleanup, not reuse: recycling keeps the admin
            // directory and would carry the old allocation's receipt forward.
            let clean = git_cmd(&old_path)
                .args([
                    "status",
                    "--porcelain",
                    "-z",
                    "--untracked-files=all",
                    "--ignore-submodules=none",
                ])
                .run()
                .is_ok_and(|status| status.stdout.is_empty());
            let submodules_safe =
                dirty_fingerprint_at(&old_path).is_ok_and(|(_, modules)| modules.is_empty());
            // The explicit finished marker permits recycling an empty checkout;
            // that is allocation consent, not evidence of branch integration.
            let integrated = branch_integration_with_pr(repo, &old_branch, |_, _, _| false)
                .is_ok_and(|proof| {
                    proof.integrated || proof.commit_status == WorkspaceCommitStatus::InSync
                });
            if !clean
                || !submodules_safe
                || !integrated
                || rev_at(&old_path, "HEAD").ok()
                    != rev_at(repo, &format!("refs/heads/{old_branch}")).ok()
            {
                continue;
            }
            let start = base_ref.unwrap_or("HEAD");
            fetch_if_remote(&config.base_repo, start)?;
            // The switch runs inside the old checkout, so resolve the ref here in the base repo.
            let start_point = rev_at(repo, start)?;
            // Reserve before touching Git or paths; failures cannot expose it to another caller.
            std::fs::create_dir_all(worktrees_dir)
                .map_err(|error| format!("Cannot create checkout parent: {error}"))?;
            reserve_worktree(repo, &old_path)?;
            let mut detached = false;
            let mut switched = false;
            let previous_base = get_branch_base(&config.base_repo, &branch);
            let recycled = (|| -> Result<(), String> {
                move_registered_checkout(repo, &old_path, &destination)?;
                // Create the branch from HEAD, as a plain checkout does: a SHA start point
                // records "Created from <sha>", which the merge classifier cannot tell from
                // a branch that carries its own work, so the sweep would archive it.
                git_cmd(&destination)
                    .args(["switch", "--detach", &start_point])
                    .run()
                    .map_err(|error| format!("Cannot detach recycled checkout: {error}"))?;
                detached = true;
                git_cmd(&destination)
                    .args(["switch", "-c", &branch])
                    .run()
                    .map_err(|error| format!("Cannot switch recycled checkout: {error}"))?;
                switched = true;
                git_cmd(&destination)
                    .args(["clean", "-fd"])
                    .run()
                    .map_err(|error| format!("Cannot clean recycled source: {error}"))?;
                if let Some(base) = base_ref {
                    set_branch_base(&config.base_repo, &branch, base)?;
                }
                record_worktree_rename(repo, &entry.path, &destination.to_string_lossy())
            })();
            if let Err(error) = recycled {
                let rollback = (|| -> Result<(), String> {
                    if destination.exists() {
                        move_registered_checkout(repo, &destination, &old_path)?;
                    }
                    if detached {
                        git_cmd(&old_path)
                            .args(["switch", &old_branch])
                            .run()
                            .map_err(|error| format!("Cannot restore recycled branch: {error}"))?;
                    }
                    if switched {
                        git_cmd(repo)
                            .args(["branch", "-D", &branch])
                            .run()
                            .map_err(|error| format!("Cannot remove recycled branch: {error}"))?;
                        if let Some(base) = previous_base {
                            set_branch_base(&config.base_repo, &branch, &base)?;
                        }
                    }
                    finish_worktree(repo, &old_path)
                })();
                return Err(format!(
                    "Cannot recycle checkout: {error}; rollback: {rollback:?}"
                ));
            }
            let old = WorkspaceWorktree {
                branch: old_branch,
                path: entry.path,
                kind: WorkspaceKind::Worktree,
                creator_session: worktree_creator_session(&old_path),
                warm_artifacts: None,
                lifecycle_status: None,
            };
            clear_warm(&old_path);
            // The slot no longer holds the old branch. Drop it through the same proof
            // as branch deletion; a refused proof keeps the branch. A branch that is
            // the new branch's recorded base stays, so the base remains resolvable.
            if base_ref.map(|base| base.strip_prefix("refs/heads/").unwrap_or(base))
                != Some(old.branch.as_str())
                && let Err(error) = delete_integrated_local_branch(&config.base_repo, &old.branch)
            {
                tracing::info!(source = "worktree", branch = %old.branch, "recycled branch kept: {error}");
            }
            let warnings = initialize_submodules(repo, &destination);
            return Ok((
                CreatedWorkspace {
                    workspace_id: workspace_id_of_worktree(&branch),
                    path: destination,
                    branch,
                    kind: WorkspaceKind::Worktree,
                    warnings,
                    warmed_directories: 0,
                },
                Some(old),
            ));
        }
    }
    let workspace = create_workspace_unwarmed(worktrees_dir, config, base_ref)?;
    Ok((workspace, None))
}

/// A branch archived under `__archived/` still has its checkout in the pool, so
/// `git worktree add` refuses the branch ("already used by worktree"). Move that
/// slot back to a normal destination instead: the branch keeps its commits and
/// working files, and the archive record no longer describes it.
fn restore_archived_checkout(
    repo: &Path,
    branch: &str,
    destination: &Path,
    worktrees_dir: &Path,
    available: &impl Fn(&Path) -> bool,
) -> Result<Option<CreatedWorkspace>, String> {
    if destination.exists() {
        return Ok(None);
    }
    let listed = git_cmd(repo)
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|error| format!("Cannot list archived checkouts: {error}"))?;
    let Some(entry) = parse_worktree_entries(&listed.stdout)
        .into_iter()
        .find(|entry| {
            entry.branch.as_deref() == Some(branch) && is_archived_checkout(Path::new(&entry.path))
        })
    else {
        return Ok(None);
    };
    let archived = PathBuf::from(&entry.path);
    let Some(admin) = registered_worktree_admin_dir(repo, &archived)? else {
        return Ok(None);
    };
    if !archived.exists()
        || admin.join("locked").exists()
        || has_operation_in_progress(&entry.path)
        || !available(&archived)
    {
        return Ok(None);
    }
    std::fs::create_dir_all(worktrees_dir)
        .map_err(|error| format!("Cannot create checkout parent: {error}"))?;
    move_registered_checkout(repo, &archived, destination)?;
    // The slot is live again: a stale record would let the retention sweep see it as an archive.
    match std::fs::remove_file(admin.join("tuic-archive.json")) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("Cannot clear archive record: {error}"));
        }
        _ => {}
    }
    reserve_worktree(repo, destination)?;
    record_worktree_rename(repo, &entry.path, &destination.to_string_lossy())?;
    clear_warm(&archived);
    let warnings = initialize_submodules(repo, destination);
    Ok(Some(CreatedWorkspace {
        workspace_id: workspace_id_of_worktree(branch),
        path: destination.to_path_buf(),
        branch: branch.to_string(),
        kind: WorkspaceKind::Worktree,
        warnings,
        warmed_directories: 0,
    }))
}

fn record_worktree_rename(repo: &Path, old: &str, new: &str) -> Result<(), String> {
    let common = repo.join(rev_at(repo, "--git-common-dir")?);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(common.join("tuic-worktree-renames.jsonl"))
        .map_err(|error| format!("Cannot open checkout rename journal: {error}"))?;
    use std::io::Write;
    // Serialize before appending: Display writes JSON a fragment at a time,
    // allowing parallel archive/recycle workers to interleave their records.
    let line = format!("{}\n", serde_json::json!({"old": old, "new": new}));
    file.write_all(line.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("Cannot record checkout rename: {error}"))
}

/// Create the registered worktree and its required local inputs, but defer the
/// expensive cache warm to the caller.
pub fn create_workspace_unwarmed(
    worktrees_dir: &Path,
    config: &WorktreeConfig,
    base_ref: Option<&str>,
) -> Result<CreatedWorkspace, String> {
    let src = PathBuf::from(&config.base_repo);
    let branch = config
        .branch
        .clone()
        .unwrap_or_else(|| sanitize_name(&config.task_name));
    ensure_branch_has_no_workspace(&src, &branch)?;
    let worktree = create_worktree_with_stale_recovery(worktrees_dir, config, base_ref)?;
    reserve_worktree(&src, &worktree.path)?;
    let branch = worktree.branch.unwrap_or(branch);
    let mut warnings = link_shared_stores(&src, &worktree.path);
    warnings.extend(initialize_submodules(&src, &worktree.path));
    Ok(CreatedWorkspace {
        workspace_id: workspace_id_of_worktree(&branch),
        path: worktree.path,
        branch,
        kind: WorkspaceKind::Worktree,
        warnings,
        warmed_directories: 0,
    })
}

/// `create_workspace` with warming injected for deterministic tests.
#[cfg(test)]
pub fn create_workspace_with(
    worktrees_dir: &Path,
    config: &WorktreeConfig,
    base_ref: Option<&str>,
    warm: impl Fn(&Path, &Path) -> crate::cow::WarmingReport,
) -> Result<CreatedWorkspace, String> {
    let mut workspace = create_workspace_unwarmed(worktrees_dir, config, base_ref)?;
    let src = PathBuf::from(&config.base_repo);

    // DEFERRED (2026-09-13): carrying the parent's tracked changes was dropped
    // with independent COW workspace creation. If reinstated, pipe
    // `git diff HEAD` in the parent to `git apply` in this linked worktree.
    let warming = warm(&src, &workspace.path);
    workspace.warnings.extend(warming.warnings);
    workspace.warmed_directories = warming.warmed;
    Ok(workspace)
}

const SHARED_WORKTREE_STORES: [&str; 3] = ["stories", "plans", "ideas"];

fn link_shared_stores(src: &Path, dest: &Path) -> Vec<String> {
    let mut warnings = Vec::new();
    for store in SHARED_WORKTREE_STORES {
        let source = src.join(store);
        if !source.is_dir() {
            continue;
        }
        let target = dest.join(store);
        if std::fs::symlink_metadata(&target).is_ok() {
            warnings.push(format!(
                "could not link shared store '{store}': '{}' already exists",
                target.display()
            ));
            continue;
        }
        if let Err(error) = ignore_shared_store_link(src, dest, store) {
            warnings.push(format!("could not link shared store '{store}': {error}"));
            continue;
        }
        #[cfg(unix)]
        let result = std::os::unix::fs::symlink(&source, &target);
        #[cfg(windows)]
        let result = std::os::windows::fs::symlink_dir(&source, &target);
        #[cfg(not(any(unix, windows)))]
        let result: std::io::Result<()> = Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "directory symlinks are unsupported",
        ));
        if let Err(error) = result {
            warnings.push(format!("could not link shared store '{store}': {error}"));
        }
    }
    warnings
}

/// Common excludes affect the main checkout too. Only extend an existing
/// directory ignore to cover its symlink; never hide a previously visible store.
fn ignore_shared_store_link(src: &Path, dest: &Path, store: &str) -> Result<(), String> {
    let main = crate::git::canonical_repo_root(src);
    git_cmd(&main)
        .args(["check-ignore", "-q", "--", store])
        .run()
        .map_err(|_| "store is not ignored in the main checkout".to_string())?;
    if git_cmd(dest)
        .args(["check-ignore", "-q", "--", store])
        .run()
        .is_ok()
    {
        return Ok(());
    }
    let exclude = src
        .join(rev_at(src, "--git-common-dir")?)
        .join("info/exclude");
    // Append one complete record so concurrent worktree creation cannot
    // overwrite another creator's excludes. A duplicate pattern is harmless.
    use std::io::Write;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&exclude)
        .and_then(|mut file| file.write_all(format!("\n/{store}\n").as_bytes()))
        .map_err(|error| format!("could not exclude the shared link: {error}"))?;
    // A branch-local negation has precedence over info/exclude. Do not create
    // an untracked link if that checkout deliberately exposes the store.
    git_cmd(dest)
        .args(["check-ignore", "-q", "--", store])
        .run()
        .map(|_| ())
        .map_err(|error| format!("shared link is not ignored in the worktree: {error}"))
}

fn initialize_submodules(src: &Path, dest: &Path) -> Vec<String> {
    initialize_submodules_with_allowed_protocol(src, dest, None)
}

/// `allowed_protocol`, when set, is granted only to the remote-fallback `git
/// submodule update` subprocess via [`GitCmd::env`] rather than the process
/// environment, so a caller (a test, say) can unlock a single transport
/// (e.g. `ext`) without leaking `GIT_ALLOW_PROTOCOL` into anything else
/// running concurrently in the same process.
fn initialize_submodules_with_allowed_protocol(
    src: &Path,
    dest: &Path,
    allowed_protocol: Option<&str>,
) -> Vec<String> {
    if !src.join(".gitmodules").is_file() {
        return Vec::new();
    }
    let Ok(listed) = git_cmd(src)
        .args([
            "config",
            "--file",
            ".gitmodules",
            "--get-regexp",
            r"^submodule\..*\.path$",
        ])
        .run()
    else {
        return vec!["could not read submodule declarations".into()];
    };
    listed.stdout.lines().filter_map(|line| {
        let (key, path) = line.split_once(char::is_whitespace)?;
        let name = key.strip_prefix("submodule.")?.strip_suffix(".path")?;
        let url_key = format!("submodule.{name}.url");
        let local = git_cmd(dest).args(["config", &url_key, &src.join(path).to_string_lossy()]).run().and_then(|_| git_cmd(dest).args(["-c", "protocol.file.allow=always", "submodule", "update", "--init", "--", path]).run());
        if local.is_ok() { return None; }
        let local_error = local.expect_err("failed above");
        let _ = git_cmd(dest).args(["config", "--unset", &url_key]).run();
        let mut update = git_cmd(dest).args(["submodule", "update", "--init", "--", path]).timeout(FETCH_TIMEOUT);
        if let Some(protocol) = allowed_protocol {
            update = update.env("GIT_ALLOW_PROTOCOL", protocol);
        }
        match git_cmd(dest).args(["submodule", "sync", "--", path]).run().and_then(|_| update.run()) {
            Ok(_) => Some(format!("submodule '{path}' could not use the parent checkout ({local_error}); initialized from its configured remote instead")),
            Err(remote_error) => Some(format!("could not initialize submodule '{path}' from the parent checkout ({local_error}) or its configured remote ({remote_error})")),
        }
    }).collect()
}

/// A branch can belong to only one linked worktree.
fn ensure_branch_has_no_workspace(base_repo: &Path, branch: &str) -> Result<(), String> {
    let listed = git_cmd(base_repo)
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|error| format!("git worktree list failed: {error}"))?;
    match map_worktree_workspace_paths(&listed.stdout)
        .into_iter()
        .find(|(_, workspace)| workspace.branch == branch)
    {
        Some((workspace_id, workspace)) => Err(format!(
            "branch '{branch}' already belongs to linked worktree '{workspace_id}' at '{}'; reuse that worktree",
            workspace.path
        )),
        None => Ok(()),
    }
}
/// Remove a detached orphan after the caller's removal guard. Missing checkout
/// registrations require explicit confirmation; automatic safety rejects them.
pub fn remove_orphan_worktree_internal(
    worktree: &WorktreeInfo,
    expected_fingerprint: Option<&str>,
) -> Result<(), String> {
    refuse_temporary_orphan(&worktree.path)?;
    let missing = !path_entry_exists(&worktree.path)?;
    remove_worktree_internal_with_lock(
        worktree,
        missing || expected_fingerprint.is_some(),
        false,
        expected_fingerprint,
        None,
    )
}

pub fn remove_worktree_internal(worktree: &WorktreeInfo, force: bool) -> Result<(), String> {
    remove_worktree_internal_with_lock(worktree, force, false, None, None)
}

pub(crate) fn registered_worktree_admin_dir(
    base_repo: &Path,
    path: &Path,
) -> Result<Option<PathBuf>, String> {
    let admin_root = base_repo
        .join(rev_at(base_repo, "--git-common-dir")?)
        .join("worktrees");
    let entries = match std::fs::read_dir(&admin_root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Cannot inspect worktree registrations: {error}")),
    };
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("Cannot inspect worktree registration: {error}"))?;
        let gitdir = match std::fs::read_to_string(entry.path().join("gitdir")) {
            Ok(gitdir) => gitdir,
            Err(_) => continue,
        };
        if Path::new(gitdir.trim()).parent().map(warm_key).as_deref() == Some(&warm_key(path)) {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

fn preserve_missing_worktree_modules(
    base_repo: &Path,
    worktree: &Path,
    admin: &Path,
) -> Result<(), String> {
    fn visit(
        base_repo: &Path,
        worktree: &Path,
        path: &Path,
        owner: &Path,
        names: &mut Vec<String>,
    ) -> Result<(), String> {
        if !path.is_dir() {
            return Ok(());
        }
        let is_repo = path.join("HEAD").is_file() && path.join("objects").is_dir();
        if is_repo {
            let name = names.join("/");
            let mapping = git_cmd(owner)
                .args([
                    "config",
                    "--file",
                    ".gitmodules",
                    "--get-all",
                    &format!("submodule.{name}.path"),
                ])
                .run()
                .map_err(|error| {
                    format!(
                        "Cannot resolve missing worktree submodule {name} path from .gitmodules: {error}"
                    )
                })?;
            let paths = mapping.stdout.lines().collect::<Vec<_>>();
            let [relative] = paths.as_slice() else {
                return Err(format!(
                    "Cannot resolve missing worktree submodule {name}: expected one .gitmodules path"
                ));
            };
            if relative.is_empty()
                || tuic_core::path_spelling::is_absolute_on_any_platform(relative)
                || !Path::new(relative)
                    .components()
                    .all(|component| matches!(component, Component::Normal(_)))
            {
                return Err(format!(
                    "Cannot resolve missing worktree submodule {name}: invalid .gitmodules path {relative:?}"
                ));
            }
            let destination = owner.join(relative);
            if !initialized_main_submodule(owner, &destination) {
                return Err(format!(
                    "Cannot preserve missing worktree submodule {relative}: main module is not initialized"
                ));
            }
            let refs = git_cmd(base_repo)
                .args([
                    "--git-dir",
                    &path.to_string_lossy(),
                    "--work-tree",
                    &base_repo.to_string_lossy(),
                    "for-each-ref",
                    "--format=%(refname) %(objectname)",
                ])
                .run()
                .map_err(|e| format!("Cannot inspect missing submodule {relative}: {e}"))?;
            let head = git_cmd(base_repo)
                .args([
                    "--git-dir",
                    &path.to_string_lossy(),
                    "--work-tree",
                    &base_repo.to_string_lossy(),
                    "rev-parse",
                    "HEAD",
                ])
                .run()
                .map_err(|e| format!("Cannot inspect missing submodule HEAD {relative}: {e}"))?;
            let reflog = git_cmd(base_repo)
                .args([
                    "--git-dir",
                    &path.to_string_lossy(),
                    "--work-tree",
                    &base_repo.to_string_lossy(),
                    "reflog",
                    "show",
                    "--all",
                    "--format=%H",
                ])
                .run()
                .map_err(|e| format!("Cannot inspect missing submodule reflog {relative}: {e}"))?;
            // A deleted checkout leaves core.worktree pointing at a path that no
            // longer exists. Bundle from its gitdir with an explicit live worktree
            // so upload-pack never tries to chdir into the vanished checkout.
            let bundle = tempfile::Builder::new()
                .prefix("tuic-module-")
                .suffix(".bundle")
                .tempfile_in(rev_at(base_repo, "--absolute-git-dir")?)
                .map_err(|e| format!("Cannot stage missing submodule refs: {e}"))?;
            git_cmd(base_repo)
                .args([
                    "--git-dir",
                    &path.to_string_lossy(),
                    "--work-tree",
                    &base_repo.to_string_lossy(),
                    "bundle",
                    "create",
                    &bundle.path().to_string_lossy(),
                    "HEAD",
                    "--all",
                    "--reflog",
                ])
                .run()
                .map_err(|e| format!("Cannot bundle missing submodule {relative}: {e}"))?;
            let namespace = format!(
                "refs/tuic/preserved/{}/{}/{}/",
                preserved_ref_component(worktree.to_string_lossy().as_bytes()),
                preserved_ref_component(relative.as_bytes()),
                uuid::Uuid::new_v4().simple()
            );
            let mut args = vec![
                "fetch".to_string(),
                "--no-tags".to_string(),
                "--no-recurse-submodules".to_string(),
                "--no-write-fetch-head".to_string(),
                bundle.path().to_string_lossy().into_owned(),
                format!(
                    "{}:{}{}",
                    head.stdout.trim(),
                    namespace,
                    preserved_ref_component(b"HEAD")
                ),
            ];
            for line in refs.stdout.lines() {
                let (name, oid) = line
                    .split_once(' ')
                    .ok_or_else(|| format!("Cannot parse submodule ref: {line}"))?;
                args.push(format!(
                    "{oid}:{}{}",
                    namespace,
                    preserved_ref_component(name.as_bytes())
                ));
            }
            for oid in reflog.stdout.lines() {
                args.push(format!(
                    "{oid}:{}{}",
                    namespace,
                    preserved_ref_component(format!("reflog/{oid}").as_bytes())
                ));
            }
            git_cmd(&destination)
                .args(&args)
                .timeout(Duration::from_secs(60))
                .run()
                .map_err(|e| format!("Cannot preserve missing submodule {relative}: {e}"))?;
            // Nested modules have their own declarations and admin namespace.
            // Never interpret Git's objects/refs/logs directories as module names.
            return visit(
                base_repo,
                worktree,
                &path.join("modules"),
                &destination,
                &mut Vec::new(),
            );
        }
        for entry in std::fs::read_dir(path)
            .map_err(|e| format!("Cannot inspect module admin directory: {e}"))?
        {
            let entry = entry.map_err(|e| format!("Cannot inspect module admin entry: {e}"))?;
            if !entry.path().is_dir() {
                continue;
            }
            names.push(entry.file_name().to_string_lossy().into_owned());
            visit(base_repo, worktree, &entry.path(), owner, names)?;
            names.pop();
        }
        Ok(())
    }
    visit(
        base_repo,
        worktree,
        &admin.join("modules"),
        base_repo,
        &mut Vec::new(),
    )
}

fn path_entry_exists(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("Cannot inspect {}: {error}", path.display())),
    }
}

fn finish_unregistered_worktree_removal(worktree: &WorktreeInfo) -> Result<(), String> {
    if registered_worktree_admin_dir(&worktree.base_repo, &worktree.path)?.is_some()
        || path_entry_exists(&worktree.path.join(".git"))?
    {
        return Err("Cannot finish removal: worktree is still registered".into());
    }
    // Once Git has removed its registration, no later warm may recreate the
    // checkout. A failed cleanup reports the actual remaining path to callers.
    clear_warm(&worktree.path);
    if path_entry_exists(&worktree.path)? {
        std::fs::remove_dir_all(&worktree.path).map_err(|error| {
            format!(
                "Worktree has no Git registration but its directory remains at {}: {error}",
                worktree.path.display()
            )
        })?;
    }
    Ok(())
}

fn remove_worktree_internal_with_lock(
    worktree: &WorktreeInfo,
    force: bool,
    override_lock: bool,
    expected_fingerprint: Option<&str>,
    expected_missing_checkout: Option<bool>,
) -> Result<(), String> {
    // A copy already in flight must finish before Git can remove its destination.
    // If removal wins, the queued copy sees the cleared token and never starts.
    let warm_lock = warm_lock(&worktree.path);
    let _warm_guard = warm_lock.as_ref().map(|lock| {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    });
    let wt_path_str = worktree.path.to_string_lossy().to_string();
    tracing::info!(
        source = "worktree",
        branch = %worktree.name,
        path = %wt_path_str,
        force = %force,
        "remove_worktree_internal: start"
    );

    if warm_key(&worktree.path) == warm_key(&worktree.base_repo) {
        return Err(format!(
            "{MAIN_WORKTREE_PREFIX}cannot remove the main worktree"
        ));
    }
    if let Some(expected_missing) = expected_missing_checkout
        && expected_missing == path_entry_exists(&worktree.path)?
    {
        return Err(
            "Worktree presence changed since confirmation; review it before removal".into(),
        );
    }
    let admin = registered_worktree_admin_dir(&worktree.base_repo, &worktree.path)?;
    if !path_entry_exists(&worktree.path)? {
        if let Some(admin) = admin {
            if admin.join("locked").exists() && !override_lock {
                return Err(format!(
                    "{LOCKED_WORKTREE_PREFIX}missing worktree is locked"
                ));
            }
            if !force {
                return Err(
                    "Cannot remove missing worktree registration without force confirmation".into(),
                );
            }
            preserve_missing_worktree_modules(&worktree.base_repo, &worktree.path, &admin)?;
            let force_args: &[&str] = if override_lock {
                &["worktree", "remove", "--force", "--force"]
            } else {
                &["worktree", "remove", "--force"]
            };
            git_cmd(&worktree.base_repo)
                .args(
                    force_args
                        .iter()
                        .copied()
                        .chain(std::iter::once(wt_path_str.as_str())),
                )
                .run()
                .map_err(|e| format!("Cannot remove missing worktree registration: {e}"))?;
            if admin.exists() {
                return Err("Cannot prune missing worktree registration".into());
            }
        }
        clear_warm(&worktree.path);
        return Ok(());
    }
    if admin.is_none() {
        // Only a warm token proves that TUIC previously created this checkout.
        // Without one, this could be an unrelated directory at the same path.
        if warm_lock.is_none() {
            return Err(format!(
                "Worktree directory remains without Git registration at {}; refusing unverified cleanup",
                worktree.path.display()
            ));
        }
        return finish_unregistered_worktree_removal(worktree);
    }
    if has_operation_in_progress(&wt_path_str) {
        return Err("Cannot remove worktree: a Git operation is in progress".into());
    }
    let head_ref = git_cmd(&worktree.path)
        .args(["symbolic-ref", "-q", "HEAD"])
        .run_raw()
        .map_err(|error| format!("Cannot inspect worktree HEAD: {error}"))?;
    match head_ref.status.code() {
        Some(0) => {}
        Some(1) => {
            if !detached_head_has_durable_ref(&worktree.base_repo, &worktree.path)? {
                return Err(
                    "Cannot remove worktree: detached HEAD commit has no durable ref".into(),
                );
            }
        }
        code => {
            return Err(format!(
                "Cannot inspect worktree HEAD (git exit {code:?}): {}",
                String::from_utf8_lossy(&head_ref.stderr).trim()
            ));
        }
    }

    let before = if admin.is_some() {
        Some(dirty_fingerprint_at(&worktree.path)?.0)
    } else {
        None
    };

    if !force && dirty_files_at(&worktree.path)? != 0 {
        return Err("Cannot remove worktree: the worktree has uncommitted changes".into());
    }
    if !force {
        reject_index_flagged_files(&worktree.path)?;
    }
    if admin.is_some() {
        verify_submodules_at(&worktree.path, &worktree.base_repo, force)?;
    }
    if let Some(before) = before {
        let after = dirty_fingerprint_at(&worktree.path)?.0;
        if before != after {
            return Err(
                "Worktree state changed while preserving submodules; review it before removal"
                    .into(),
            );
        }
        if !force && dirty_files_at(&worktree.path)? != 0 {
            return Err("Cannot remove worktree: the worktree gained uncommitted changes".into());
        }
    }
    if let Some(expected) = expected_fingerprint {
        let (current, _) = dirty_fingerprint_at(&worktree.path)?;
        if current != expected {
            return Err(
                "Worktree state changed since confirmation; review it before removal".into(),
            );
        }
    }

    // Git requires one --force even for clean populated submodules. The caller
    // proves cleanliness first; a second --force would also override a lock.
    let force_args: &[&str] = if override_lock {
        &["worktree", "remove", "--force", "--force"]
    } else {
        &["worktree", "remove", "--force"]
    };

    // Git may delete tracked files before a sealed ignored directory stops it.
    // Make only this checkout removable while its registration is still intact.
    crate::cow::restore_owner_write(&worktree.path).map_err(|error| {
        format!(
            "Cannot prepare worktree {} for removal: {error}",
            worktree.path.display()
        )
    })?;

    match git_cmd(&worktree.base_repo)
        .args(
            force_args
                .iter()
                .chain(std::iter::once(&wt_path_str.as_str())),
        )
        .run()
    {
        Ok(_) => {
            tracing::info!(source = "worktree", branch = %worktree.name, force = %force, "git worktree remove: OK");
        }
        Err(crate::git_cli::GitError::NonZeroExit { ref stderr, .. })
            if stderr.contains("not a working tree") || stderr.contains("No such file") =>
        {
            tracing::info!(
                source = "worktree",
                branch = %worktree.name,
                "git worktree remove: worktree already gone (treating as success)"
            );
        }
        Err(crate::git_cli::GitError::NonZeroExit { ref stderr, .. })
            if stderr.contains("locked working tree")
                || stderr.contains("cannot remove a locked") =>
        {
            // A lock is independent of permission to discard dirty files.
            tracing::warn!(
                source = "worktree",
                branch = %worktree.name,
                stderr = %stderr,
                "git worktree remove: locked — returning error for JS confirmation prompt"
            );
            return Err(format!("{LOCKED_WORKTREE_PREFIX}{stderr}"));
        }
        Err(crate::git_cli::GitError::NonZeroExit { ref stderr, .. })
            if stderr.contains("is a main working tree") =>
        {
            // The branch is checked out in the main repo directory, not a linked
            // worktree. `git worktree remove` is not the right tool here.
            // Return a distinctive prefix so the JS layer can show a clear message
            // and NOT remove the branch from the store (avoiding resurrection).
            tracing::warn!(
                source = "worktree",
                branch = %worktree.name,
                "git worktree remove: branch is in main worktree, cannot remove"
            );
            return Err(format!("{MAIN_WORKTREE_PREFIX}{stderr}"));
        }
        Err(e) => {
            tracing::error!(source = "worktree", branch = %worktree.name, "git worktree remove FAILED: {e}");
            if registered_worktree_admin_dir(&worktree.base_repo, &worktree.path)?.is_none()
                && !path_entry_exists(&worktree.path.join(".git"))?
            {
                tracing::warn!(
                    source = "worktree",
                    branch = %worktree.name,
                    "Git removed the registration before failing; finishing directory cleanup"
                );
                return finish_unregistered_worktree_removal(worktree);
            }
            return Err(crate::git_locks::describe_stale_lock(&worktree.base_repo)
                .unwrap_or_else(|| format!("Git worktree remove failed: {e}")));
        }
    }

    if path_entry_exists(&worktree.path)? {
        tracing::warn!(
            source = "worktree",
            branch = %worktree.name,
            path = %wt_path_str,
            "directory still exists after git worktree remove — finishing cleanup"
        );
    }
    finish_unregistered_worktree_removal(worktree)?;

    tracing::info!(source = "worktree", branch = %worktree.name, "remove_worktree_internal: done");
    Ok(())
}

/// Adjective + sci-fi character worktree name generator
pub fn generate_worktree_name(existing: &[String]) -> String {
    let adjectives = [
        "brave", "calm", "dark", "eager", "fair", "glad", "happy", "keen", "lush", "mild", "neat",
        "proud", "quick", "rare", "safe", "tall", "vast", "warm", "wise", "bold", "cool", "deep",
        "fast", "gold", "huge", "iron", "jade", "kind", "lean", "mint", "nova", "open", "pale",
        "red", "slim", "tidy", "ultra", "vivid", "wild", "zen",
    ];

    let names = [
        "neo",
        "ripley",
        "deckard",
        "morpheus",
        "trinity",
        "cypher",
        "nexus",
        "cortex",
        "tron",
        "hal",
        "skynet",
        "muad",
        "atreides",
        "harkonnen",
        "seldon",
        "daneel",
        "solaris",
        "neuro",
        "winter",
        "armitage",
        "molly",
        "case",
        "hiro",
        "kovacs",
        "takeshi",
        "quell",
        "pris",
        "batty",
        "zhora",
        "gaff",
        "tyrell",
        "gibson",
        "asimov",
        "vance",
        "rama",
        "ender",
        "bean",
        "valentine",
        "petra",
        "revan",
    ];

    // Simple PRNG using current time
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();

    for attempt in 0..100u128 {
        let adj_idx =
            ((seed.wrapping_add(attempt.wrapping_mul(7))) % adjectives.len() as u128) as usize;
        let name_idx = ((seed.wrapping_add(attempt.wrapping_mul(13)).wrapping_add(3))
            % names.len() as u128) as usize;
        let num = ((seed.wrapping_add(attempt.wrapping_mul(31))) % 1000) as u16;
        let name = format!("{}-{}-{:03}", adjectives[adj_idx], names[name_idx], num);
        if !existing.contains(&name) {
            return name;
        }
    }

    // Fallback
    format!("worktree-{}", seed % 10000)
}

/// Generate a hybrid branch name for the quick-clone flow.
///
/// Format: `{source_branch}--{random_name}` (e.g., `feat-auth--brave-neo-042`).
/// The double-dash separator makes it easy to parse the source branch later.
/// Checks collision against `existing` list and regenerates random part if needed.
pub fn generate_clone_branch_name(source_branch: &str, existing: &[String]) -> String {
    let sanitized = sanitize_name(source_branch);
    for _ in 0..100 {
        let random_part = generate_worktree_name(existing);
        let name = format!("{sanitized}--{random_part}");
        if !existing.contains(&name) {
            return name;
        }
    }
    // Fallback with timestamp
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("{sanitized}--wt-{}", ts % 100000)
}

pub fn ipc_worktree_response(workspace: &CreatedWorkspace, base_repo: &str) -> serde_json::Value {
    serde_json::json!({
        "status": "ok",
        "name": workspace.path.file_name().map(|name| name.to_string_lossy().to_string()),
        "path": workspace.path.to_string_lossy(),
        "workspace_id": workspace.workspace_id,
        "branch": workspace.branch,
        "base_repo": base_repo,
        "kind": workspace.kind,
        "creator_session": worktree_creator_session(&workspace.path),
        "instructions": workspace.instruction_payload_pending(),
    })
}
/// Core logic for removing one workspace's checkout, addressed by workspace id.
///
/// When `delete_branch` is true, also deletes the local branch after removing
/// the worktree directory. When false, the branch is preserved.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RemoveWorktreeOutcome {
    pub branch_delete_warning: Option<String>,
    pub removal_rule: String,
    /// Branch the removed workspace was on, read off the record before removal.
    /// Callers need it for branch-keyed follow-up work (config labels, logs) and
    /// cannot re-resolve it: the id stops resolving the moment the worktree is
    /// gone, and it is not the branch to begin with once ids are minted.
    pub branch: String,
}

pub fn remove_worktree_by_workspace_id(
    repo_path: &str,
    workspace_id: &str,
    delete_branch: bool,
    archive_script: Option<&str>,
    force: bool,
) -> Result<RemoveWorktreeOutcome, String> {
    remove_worktree_by_workspace_id_with_lock(
        repo_path,
        workspace_id,
        delete_branch,
        archive_script,
        force,
        false,
    )
}

pub fn remove_worktree_by_workspace_id_with_lock(
    repo_path: &str,
    workspace_id: &str,
    delete_branch: bool,
    archive_script: Option<&str>,
    force: bool,
    override_lock: bool,
) -> Result<RemoveWorktreeOutcome, String> {
    remove_worktree_by_workspace_id_with_confirmation(
        repo_path,
        workspace_id,
        delete_branch,
        archive_script,
        force,
        override_lock,
        None,
    )
}

pub fn remove_worktree_by_workspace_id_with_confirmation(
    repo_path: &str,
    workspace_id: &str,
    delete_branch: bool,
    archive_script: Option<&str>,
    force: bool,
    override_lock: bool,
    expected_fingerprint: Option<&str>,
) -> Result<RemoveWorktreeOutcome, String> {
    remove_worktree_by_workspace_id_with_confirmation_and_pr(
        repo_path,
        workspace_id,
        delete_branch,
        archive_script,
        force,
        override_lock,
        expected_fingerprint,
        |_, _, _| false,
    )
}

// The flat removal boundary keeps each independently confirmed safety input explicit.
// A parameter-count warning here does not justify changing the caller contract.
#[expect(
    clippy::too_many_arguments,
    reason = "explicit removal confirmation boundary"
)]
pub fn remove_worktree_by_workspace_id_with_confirmation_and_pr(
    repo_path: &str,
    workspace_id: &str,
    delete_branch: bool,
    archive_script: Option<&str>,
    force: bool,
    override_lock: bool,
    expected_fingerprint: Option<&str>,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> Result<RemoveWorktreeOutcome, String> {
    remove_worktree_by_workspace_id_with_missing_confirmation_and_pr(
        repo_path,
        workspace_id,
        delete_branch,
        archive_script,
        force,
        override_lock,
        expected_fingerprint,
        None,
        pr_proves_tip,
    )
}

/// Transport-facing variant: `Some(true)` confirms a missing checkout, while
/// `Some(false)` requires a live checkout and a fingerprint for force removal.
// The flat removal boundary keeps each independently confirmed safety input explicit.
// A parameter-count warning here does not justify changing the caller contract.
#[expect(
    clippy::too_many_arguments,
    reason = "explicit removal confirmation boundary"
)]
pub fn remove_worktree_by_workspace_id_with_missing_confirmation_and_pr(
    repo_path: &str,
    workspace_id: &str,
    delete_branch: bool,
    archive_script: Option<&str>,
    force: bool,
    override_lock: bool,
    expected_fingerprint: Option<&str>,
    expected_missing_checkout: Option<bool>,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> Result<RemoveWorktreeOutcome, String> {
    let base_repo = PathBuf::from(repo_path);
    let mut branch_delete_warning = None;
    let mut removal_rule = if force { "force" } else { "kept_branch" }.to_string();

    tracing::info!(
        source = "worktree",
        workspace_id = %workspace_id,
        delete_branch = %delete_branch,
        "remove_worktree_by_workspace_id: start"
    );

    let workspace = resolve_removable_workspace(&base_repo, workspace_id).inspect_err(|_| {
        tracing::error!(
            source = "worktree",
            workspace_id = %workspace_id,
            "remove_worktree_by_workspace_id: no workspace found for id"
        );
    })?;
    // The branch to delete comes off the resolved record instead of duplicating
    // the workspace-id representation at the call site.
    let branch_name = workspace.branch.as_str();
    let worktree_path = PathBuf::from(&workspace.path);
    let missing_checkout = !path_entry_exists(&worktree_path)?;
    if let Some(expected_missing) = expected_missing_checkout {
        if expected_missing != missing_checkout {
            return Err(
                "Worktree presence changed since confirmation; review it before removal".into(),
            );
        }
        if force && !missing_checkout && expected_fingerprint.is_none() {
            return Err(
                "force requires expected_fingerprint from the confirmed lifecycle status".into(),
            );
        }
    }

    // Force permits discarding dirty files, but never detached commits or a
    // lock. Branch deletion still needs its own proof in either mode.
    let branch_ref = format!("refs/heads/{branch_name}");
    let expected_branch_oid = rev_at(&base_repo, &branch_ref)?;
    let lifecycle = inspect_workspace_lifecycle_with_pr(&base_repo, workspace_id, pr_proves_tip);
    if force
        && let Some(expected) = expected_fingerprint
        && lifecycle.dirty_fingerprint.as_deref() != Some(expected)
    {
        return Err("Worktree state changed since confirmation; review it before removal".into());
    }
    if !force && lifecycle.dirty_files != Some(0) {
        return Err(lifecycle.error.clone().unwrap_or_else(|| {
            format!("Cannot remove {branch_name}: the worktree has uncommitted changes")
        }));
    }
    if has_operation_in_progress(&workspace.path) {
        return Err(format!(
            "Cannot remove {branch_name}: a Git operation is in progress"
        ));
    }
    if !missing_checkout && rev_at(&worktree_path, "HEAD")? != expected_branch_oid {
        return Err(format!(
            "Cannot remove {branch_name}: worktree HEAD differs from its branch tip"
        ));
    }
    if delete_branch {
        let branch_proof = (|| -> Result<String, String> {
            match lifecycle.commit_status {
                WorkspaceCommitStatus::UnrelatedHistory => Err(format!(
                    "Cannot remove {branch_name}: branch has unrelated history; remove the worktree while keeping the branch"
                )),
                WorkspaceCommitStatus::Unmerged => {
                    let default_branch = get_remote_default_branch(repo_path)?;
                    let bases = integration_bases(&base_repo, &default_branch);
                    Err(format!(
                        "Cannot remove {branch_name}: branch has unmerged commits (compared against {}). Merge it first, or remove the worktree while keeping the branch.",
                        describe_bases(&bases)
                    ))
                }
                WorkspaceCommitStatus::PushedUnmerged => lifecycle
                    .merge_proof
                    .clone()
                    .ok_or_else(|| format!("Cannot verify remote commits for {branch_name}")),
                WorkspaceCommitStatus::Unknown => {
                    Err(lifecycle.error.clone().unwrap_or_else(|| {
                        format!("Cannot verify whether {branch_name} can be safely removed")
                    }))
                }
                WorkspaceCommitStatus::InSync => Ok("in_sync".into()),
                WorkspaceCommitStatus::Merged => {
                    let proof = lifecycle
                        .merge_proof
                        .clone()
                        .ok_or_else(|| format!("Cannot verify merged commits for {branch_name}"))?;
                    require_integration_archive(
                        &base_repo,
                        branch_name,
                        &expected_branch_oid,
                        &proof,
                    )?;
                    Ok(proof)
                }
            }
        })();
        match branch_proof {
            Ok(rule) => removal_rule = rule,
            Err(error) if force => branch_delete_warning = Some(error),
            Err(error) => return Err(error),
        }
    }

    tracing::info!(
        source = "worktree",
        workspace_id = %workspace_id,
        branch = %branch_name,
        path = %worktree_path.display(),
        "remove_worktree_by_workspace_id: worktree path resolved"
    );

    // Run archive/cleanup script before deletion (if configured)
    if let Some(script) = archive_script
        && !missing_checkout
        && !script.is_empty()
    {
        run_script_in_dir(script, &worktree_path)
            .map_err(|e| format!("Archive script failed: {e}"))?;
    }

    // Remove the worktree
    let worktree = WorktreeInfo {
        name: workspace_id.to_string(),
        path: worktree_path,
        branch: Some(branch_name.to_string()),
        base_repo,
    };

    remove_worktree_internal_with_lock(
        &worktree,
        force,
        override_lock,
        expected_fingerprint,
        expected_missing_checkout,
    )?;

    // Compare-and-delete prevents an archive hook or another process from
    // advancing the branch after the safety proof. Never dereference a symbolic
    // branch here: removing its workspace must preserve the alias target.
    if delete_branch && branch_delete_warning.is_none() {
        let deleted = require_integration_archive(
            &worktree.base_repo,
            branch_name,
            &expected_branch_oid,
            &removal_rule,
        )
        .and_then(|()| {
            if lifecycle.commit_status == WorkspaceCommitStatus::PushedUnmerged {
                removal_rule = crate::git_ref_transaction::delete_remote_contained_branch(
                    &worktree.base_repo,
                    branch_name,
                    &expected_branch_oid,
                )?;
                return Ok(());
            }
            git_cmd(&worktree.base_repo)
                .args([
                    "update-ref",
                    "--no-deref",
                    "-d",
                    &format!("refs/heads/{branch_name}"),
                    &expected_branch_oid,
                ])
                .run()
                .map(|_| ())
                .map_err(|error| error.to_string())
        });
        match deleted {
            Ok(_) => tracing::info!(
                source = "worktree",
                branch = %branch_name,
                "git branch delete: OK"
            ),
            Err(e) => {
                let warning = format!("Branch {branch_name} changed or could not be deleted: {e}");
                tracing::warn!(
                    source = "worktree",
                    branch = %branch_name,
                    "git branch delete failed (branch ref preserved): {e}"
                );
                branch_delete_warning = Some(warning);
            }
        }
    }

    tracing::info!(
        source = "worktree",
        workspace_id = %workspace_id,
        branch = %branch_name,
        "remove_worktree_by_workspace_id: done"
    );
    Ok(RemoveWorktreeOutcome {
        branch_delete_warning,
        removal_rule,
        branch: branch_name.to_string(),
    })
}

/// Check whether a workspace's working directory has uncommitted changes.
///
/// Resolves the workspace by id and runs `git status --porcelain` in its
/// directory. If the id resolves to no checkout (bare local ref), returns
/// `false` — there's nothing to be dirty.
pub fn check_worktree_dirty(repo_path: String, workspace_id: String) -> Result<bool, String> {
    match worktree_dirtiness(Path::new(&repo_path), &workspace_id) {
        WorktreeDirtiness::Clean => Ok(false),
        WorktreeDirtiness::Dirty => Ok(true),
        // An unanswered question is an error here, never a "no". Callers that
        // gate a destructive action on this must see the failure.
        WorktreeDirtiness::Unknown(reason) => Err(reason),
    }
}

/// Return the same workspace lifecycle verdict used by repository refresh and
/// removal confirmation. This is intentionally a fresh read: a cached sidebar
/// badge is explanation, not authorization for a destructive action.
#[cfg(test)]
pub async fn get_workspace_lifecycle(
    repo_path: String,
    workspace_id: String,
) -> Result<WorkspaceLifecycleStatus, String> {
    tokio::task::spawn_blocking(move || {
        Ok(inspect_workspace_lifecycle(
            Path::new(&repo_path),
            &workspace_id,
        ))
    })
    .await
    .map_err(|e| format!("workspace lifecycle task failed: {e}"))?
}

/// Delete a local branch, disposing of the workspace `workspace_id` names.
///
/// Two different objects, two parameters: `branch_name` is the ref to delete,
/// `workspace_id` is the checkout holding it. They are the same string only
/// under the identity migration, and the id must never be parsed back into a
/// branch — so the branch always comes from the caller or the resolved record,
/// never from the id.
///
/// When the id resolves to a checkout, behaviour depends on `keep_worktree`:
/// - `false` (default): remove the worktree directory together with the branch
///   ref via `remove_worktree_by_workspace_id`.
/// - `true`: detach the worktree HEAD (so the branch ref is no longer checked
///   out anywhere), then delete the branch ref with `git branch -d`. The
///   worktree directory and its files are preserved.
///
/// When it resolves to nothing the branch is a bare ref, and only the ref goes.
///
/// Safety: refuses to delete the repository's default branch, and refuses when
/// the resolved workspace is on a different branch than the one asked for —
/// that mismatch means the caller's id and branch disagree, and guessing which
/// one it meant is how the wrong ref gets deleted.
/// Uses `git branch -d` (safe delete) which fails if the branch has unmerged commits.
pub fn delete_local_branch_impl(
    repo_path: &str,
    branch_name: &str,
    workspace_id: &str,
    keep_worktree: bool,
) -> Result<(), String> {
    // Refuse to delete the default branch
    let default_branch = get_remote_default_branch(repo_path)?;
    if branch_name == default_branch {
        return Err(format!("Refusing to delete default branch '{branch_name}'"));
    }

    let base_repo = PathBuf::from(repo_path);

    // Resolve the checkout by id. `None` is a bare branch, not an error.
    let workspace = git_cmd(&base_repo)
        .args(["worktree", "list", "--porcelain"])
        .run_silent()
        .and_then(|o| map_worktree_workspace_paths(&o.stdout).remove(workspace_id));

    if let Some(ref ws) = workspace
        && ws.branch != branch_name
    {
        return Err(format!(
            "Workspace '{workspace_id}' is on branch '{}', not '{branch_name}' — refusing to delete",
            ws.branch
        ));
    }
    let worktree_path = workspace.map(|ws| PathBuf::from(ws.path));

    match (worktree_path, keep_worktree) {
        (Some(wt_path), true) => {
            // Detach the worktree HEAD so `git branch -d` will accept the
            // branch as deletable while leaving the worktree files on disk.
            git_cmd(&wt_path)
                .args(["checkout", "--detach"])
                .run()
                .map_err(|e| {
                    format!(
                        "git checkout --detach in worktree {} failed: {e}",
                        wt_path.display()
                    )
                })?;
            if let Err(e) = git_cmd(&base_repo)
                .args(["branch", "-d", "--", branch_name])
                .run()
            {
                // The branch still exists: put the worktree back on it so later
                // commits do not land on a detached HEAD that belongs to no branch.
                let restored = git_cmd(&wt_path)
                    .args(["checkout", branch_name, "--"])
                    .run()
                    .is_ok();
                let note = if restored {
                    "the worktree stays on the branch"
                } else {
                    "the worktree is left on a detached HEAD"
                };
                return Err(format!("git branch -d {branch_name} failed ({note}): {e}"));
            }
        }
        (Some(_), false) => {
            // Remove worktree + branch in one go
            remove_worktree_by_workspace_id(repo_path, workspace_id, true, None, false)?;
        }
        (None, _) => {
            // Bare branch — no worktree to consider
            git_cmd(&base_repo)
                .args(["branch", "-d", "--", branch_name])
                .run()
                .map_err(|e| format!("git branch -d {branch_name} failed: {e}"))?;
        }
    }

    Ok(())
}

/// Ref under which the coordinator preserves a retired branch tip.
pub fn archive_ref_name(branch_name: &str) -> String {
    format!("refs/archive/{branch_name}")
}

/// Shared creation/lookup candidates: legacy branch refs, then a flat fallback
/// outside refs/archive so a retained parent ref cannot block a nested branch.
fn archive_refs_for_tip(branch: &str, tip: &str) -> [String; 3] {
    let primary = archive_ref_name(branch);
    let suffixed = format!("{primary}-{}", tip.get(..7).unwrap_or(tip));
    let digest = hex::encode(Sha256::digest(format!("{branch}\0{tip}").as_bytes()));
    let flat = format!("refs/tuic-archive/{digest}");
    [primary, suffixed, flat]
}

/// Preserve a force-deleted branch tip without replacing an earlier archive.
pub(crate) fn delete_local_branch_with_archive(repo: &Path, branch: &str) -> Result<(), String> {
    git_cmd(repo)
        .args(["check-ref-format", "--branch", branch])
        .run()
        .map_err(|error| format!("Invalid local branch name '{branch}': {error}"))?;
    let listed = git_cmd(repo)
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|error| format!("Cannot verify branch checkouts: {error}"))?;
    if parse_worktree_entries(&listed.stdout)
        .iter()
        .any(|entry| entry.branch.as_deref() == Some(branch))
    {
        return Err(format!(
            "Cannot delete '{branch}': checked out in a worktree"
        ));
    }
    let branch_ref = format!("refs/heads/{branch}");
    let tip = rev_at(repo, &branch_ref)?;
    preserve_archive_tip(repo, branch, &tip)?;
    git_cmd(repo)
        .args(["update-ref", "--no-deref", "-d", &branch_ref, &tip])
        .run()
        .map_err(|error| {
            format!("Cannot delete '{branch}': local ref moved or deletion failed: {error}")
        })?;
    Ok(())
}

fn preserve_archive_tip(repo: &Path, branch: &str, tip: &str) -> Result<(), String> {
    // A reused branch name collides with the earlier archive. The tip's short
    // SHA names a second archive, so earlier work is never replaced and the new
    // tip is still preserved.
    let archives = archive_refs_for_tip(branch, tip);
    if archive_ref_at_tip(repo, branch, tip).is_none() {
        let mut failure = String::new();
        let created = archives.iter().any(|archive| {
            // An empty old value means the archive must not exist.
            match git_cmd(repo).args(["update-ref", archive, tip, ""]).run() {
                Ok(_) => true,
                Err(error) => {
                    failure = error.to_string();
                    false
                }
            }
        });
        if !created {
            return Err(format!(
                "Cannot preserve '{branch}' at {}: {failure}",
                archives.join(" or ")
            ));
        }
    }
    Ok(())
}

/// The archive ref that points at exactly `tip`: the branch's work is
/// preserved. An archive taken before later commits does not qualify.
fn archive_ref_at_tip(repo: &Path, branch_name: &str, tip: &str) -> Option<String> {
    archive_refs_for_tip(branch_name, tip)
        .into_iter()
        .find(|archive| rev_at(repo, archive).is_ok_and(|archived| archived == tip))
}

fn archived_at_tip(repo: &Path, branch_name: &str, tip: &str) -> bool {
    archive_ref_at_tip(repo, branch_name, tip).is_some()
}

fn require_integration_archive(
    repo: &Path,
    branch: &str,
    tip: &str,
    proof: &str,
) -> Result<(), String> {
    if proof == "content_superset" && !archived_at_tip(repo, branch, tip) {
        return Err(format!(
            "Cannot delete '{branch}': content_superset requires {} at the current tip",
            archive_ref_name(branch)
        ));
    }
    Ok(())
}

impl WorkspaceLifecycleStatus {
    /// The content proof when the branch's changes reached the default branch
    /// while its own commits did not (squash or rebase merge). Branch deletion
    /// accepts exactly these proofs; ancestry proofs are excluded because their
    /// commits are already counted as integrated.
    pub fn content_integration_proof(&self, repo: &Path, branch: &str) -> Option<&str> {
        let proof = self.merge_proof.as_deref()?;
        let tip = self.tip.as_deref()?;
        (self.commit_status == WorkspaceCommitStatus::Merged
            && !matches!(proof, "ancestry" | "integration_ancestry")
            && require_integration_archive(repo, branch, tip, proof).is_ok())
        .then_some(proof)
    }
}

#[derive(Debug, Serialize)]
pub struct BranchIntegration {
    pub branch: String,
    pub tip: String,
    pub default_branch: String,
    pub commit_status: WorkspaceCommitStatus,
    pub integrated: bool,
    pub proof: Option<String>,
    pub archive_required: bool,
    pub archived: bool,
    pub archive_ref: String,
    pub worktree_paths: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The query and lifecycle/delete consumers share classify_branch_merge.
pub fn branch_integration_with_pr(
    repo: &Path,
    branch: &str,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> Result<BranchIntegration, String> {
    if branch.is_empty()
        || git_cmd(repo)
            .args(["check-ref-format", "--branch", branch])
            .run_silent()
            .is_none()
    {
        return Err(format!("Invalid local branch name '{branch}'"));
    }
    let tip = rev_at(repo, &format!("refs/heads/{branch}"))?;
    let default_branch = get_remote_default_branch(&repo.to_string_lossy())?;
    let (commit_status, proof, error) =
        match classify_branch_merge(repo, branch, &tip, &default_branch, pr_proves_tip) {
            Ok((status, proof)) => (status, proof, None),
            Err(error) => (WorkspaceCommitStatus::Unknown, None, Some(error)),
        };
    let listed = git_cmd(repo)
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|error| format!("Cannot list branch checkouts: {error}"))?;
    let archive_ref = archive_ref_at_tip(repo, branch, &tip);
    Ok(BranchIntegration {
        branch: branch.into(),
        archived: archive_ref.is_some(),
        archive_ref: archive_ref.unwrap_or_else(|| archive_ref_name(branch)),
        tip,
        default_branch,
        integrated: commit_status == WorkspaceCommitStatus::Merged,
        commit_status,
        archive_required: proof.as_deref() == Some("content_superset"),
        proof,
        worktree_paths: parse_worktree_entries(&listed.stdout)
            .into_iter()
            .filter(|entry| entry.branch.as_deref() == Some(branch))
            .map(|entry| entry.path)
            .collect(),
        error,
    })
}

/// Branches classified at once. Each one may wait on a GitHub lookup, so a
/// sequential listing of dozens of unmerged branches outlasts the MCP timeout.
const BRANCH_INTEGRATION_WORKERS: usize = 6;

pub fn branch_integrations_with_pr(
    repo: &Path,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool + Sync,
) -> Result<Vec<BranchIntegration>, String> {
    let listed = git_cmd(repo)
        .args(["for-each-ref", "--format=%(refname:strip=2)", "refs/heads/"])
        .run()
        .map_err(|error| format!("Cannot list branches: {error}"))?;
    let branches: Vec<&str> = listed.stdout.lines().collect();
    let next = AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::with_capacity(branches.len()));
    std::thread::scope(|scope| {
        for _ in 0..BRANCH_INTEGRATION_WORKERS.min(branches.len()) {
            scope.spawn(|| {
                while let Some(branch) = branches.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = branch_integration_with_pr(repo, branch, &pr_proves_tip);
                    results
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((branch, result));
                }
            });
        }
    });
    let mut results = results
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    results.sort_by_key(|(branch, _)| branches.iter().position(|listed| listed == *branch));
    results.into_iter().map(|(_, result)| result).collect()
}

/// Evidence captured by branch deletion before the local ref disappears.
#[derive(Debug)]
pub struct DeletedBranch {
    pub proof: String,
    pub archive_ref: Option<String>,
}

/// A linked checkout is never detached or removed by this operation.
pub fn delete_integrated_local_branch(
    repo_path: &str,
    branch_name: &str,
) -> Result<DeletedBranch, String> {
    delete_integrated_local_branch_with_pr(repo_path, branch_name, |_, _, _| false)
}

pub fn delete_integrated_local_branch_with_pr(
    repo_path: &str,
    branch_name: &str,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> Result<DeletedBranch, String> {
    delete_integrated_local_branch_inner(repo_path, branch_name, None, pr_proves_tip)
}

/// Resume an authorized retirement without accepting a branch that moved since
/// the owning workflow captured its archive and source receipt.
pub fn delete_integrated_local_branch_at_tip(
    repo_path: &str,
    branch_name: &str,
    expected_tip: &str,
) -> Result<DeletedBranch, String> {
    delete_integrated_local_branch_inner(repo_path, branch_name, Some(expected_tip), |_, _, _| {
        false
    })
}

fn delete_integrated_local_branch_inner(
    repo_path: &str,
    branch_name: &str,
    expected_tip: Option<&str>,
    pr_proves_tip: impl Fn(&Path, &str, &str) -> bool,
) -> Result<DeletedBranch, String> {
    let repo = Path::new(repo_path);
    if branch_name.is_empty()
        || git_cmd(repo)
            .args(["check-ref-format", "--branch", branch_name])
            .run_silent()
            .is_none()
    {
        return Err(format!("Invalid local branch name '{branch_name}'"));
    }
    let default_branch = get_remote_default_branch(repo_path)?;
    let current_branch = git_cmd(repo)
        .args(["symbolic-ref", "--quiet", "--short", "HEAD"])
        .run()
        .map_err(|error| format!("Cannot determine the current integration branch: {error}"))?
        .stdout
        .trim()
        .to_string();
    if branch_name == current_branch {
        return Err(format!(
            "Cannot delete current integration branch '{branch_name}'"
        ));
    }
    if branch_name == default_branch {
        return Err(format!("Cannot delete default branch '{branch_name}'"));
    }
    let listed = git_cmd(repo)
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|error| format!("Cannot verify branch checkouts: {error}"))?;
    if parse_worktree_entries(&listed.stdout)
        .iter()
        .any(|entry| entry.branch.as_deref() == Some(branch_name))
    {
        return Err(format!(
            "Cannot delete '{branch_name}': checked out in a worktree"
        ));
    }
    let branch_ref = format!("refs/heads/{branch_name}");
    let tip = rev_at(repo, &branch_ref)
        .map_err(|_| format!("Local branch '{branch_name}' does not exist"))?;
    if expected_tip.is_some_and(|expected| expected != tip) {
        return Err(format!(
            "Cannot delete '{branch_name}': local ref moved from the expected tip"
        ));
    }
    let (status, merge_proof) =
        classify_branch_merge(repo, branch_name, &tip, &default_branch, pr_proves_tip)?;
    let proof = match status {
        WorkspaceCommitStatus::InSync => "in_sync".to_string(),
        WorkspaceCommitStatus::Merged => merge_proof
            .ok_or_else(|| format!("Cannot verify merged commits for '{branch_name}'"))?,
        WorkspaceCommitStatus::UnrelatedHistory => {
            if archived_at_tip(repo, branch_name, &tip) {
                "archived".to_string()
            } else {
                return Err(format!(
                    "Cannot delete '{branch_name}': unrelated history requires an archive at the current tip"
                ));
            }
        }
        WorkspaceCommitStatus::Unmerged => {
            if archived_at_tip(repo, branch_name, &tip) {
                "archived".to_string()
            } else {
                return Err(format!(
                    "Cannot delete '{branch_name}': unmerged commits are not in the default branch (compared against {})",
                    describe_bases(&integration_bases(repo, &default_branch))
                ));
            }
        }
        WorkspaceCommitStatus::PushedUnmerged if archived_at_tip(repo, branch_name, &tip) => {
            "archived".to_string()
        }
        WorkspaceCommitStatus::PushedUnmerged => {
            return Err(format!(
                "Cannot delete '{branch_name}': it is pushed but not merged into the default branch"
            ));
        }
        WorkspaceCommitStatus::Unknown => {
            return Err(format!("Cannot verify merged commits for '{branch_name}'"));
        }
    };
    require_integration_archive(repo, branch_name, &tip, &proof)?;
    let archive_ref = archive_ref_at_tip(repo, branch_name, &tip);
    if proof == "archived" && archive_ref.is_none() {
        return Err(format!(
            "Cannot delete '{branch_name}': archive no longer holds the captured tip"
        ));
    }
    git_cmd(repo)
        .args(["update-ref", "--no-deref", "-d", &branch_ref, &tip])
        .run()
        .map_err(|error| {
            format!("Cannot delete '{branch_name}': local ref moved or deletion failed: {error}")
        })?;
    Ok(DeletedBranch { proof, archive_ref })
}

/// One block of `git worktree list --porcelain` output.
pub(crate) struct WorktreeEntry {
    pub(crate) path: String,
    pub(crate) head: String,
    /// Branch from the `branch refs/heads/...` line — absent while HEAD is detached.
    pub(crate) branch: Option<String>,
    pub(crate) detached: bool,
    /// Bare main metadata must remain in registration order, but is not a checkout.
    pub(crate) bare: bool,
}

pub(crate) fn parse_worktree_entries(porcelain: &str) -> Vec<WorktreeEntry> {
    let mut entries = Vec::new();

    let nul = porcelain.contains('\0');
    for block in porcelain.split(if nul { "\0\0" } else { "\n\n" }) {
        let block = if nul { block } else { block.trim() };
        if block.is_empty() {
            continue;
        }

        let mut path: Option<String> = None;
        let mut branch: Option<String> = None;
        let mut detached = false;
        let mut bare = false;
        let mut head = String::new();

        for line in block.split(if nul { '\0' } else { '\n' }) {
            if let Some(p) = line.strip_prefix("worktree ") {
                path = Some(p.to_string());
            } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
                branch = Some(b.to_string());
            } else if let Some(oid) = line.strip_prefix("HEAD ") {
                head = oid.to_string();
            } else if line == "detached" {
                detached = true;
            } else if line == "bare" {
                bare = true;
            }
        }

        if let Some(path) = path {
            entries.push(WorktreeEntry {
                path,
                head,
                branch,
                detached,
                bare,
            });
        }
    }

    entries
}

/// Marker files git writes into a worktree's admin dir while a multi-step operation is in
/// flight. Rebase and bisect detach HEAD, so `git worktree list --porcelain` emits no branch
/// line and the worktree reads as dead to anything keyed on that line (GH #112).
const IN_PROGRESS_MARKERS: [&str; 6] = [
    "rebase-merge",
    "rebase-apply",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "BISECT_LOG",
];

/// Resolve a checkout's admin directory, including a relative gitdir file or the
/// main checkout's .git directory. Unavailable directories return None.
fn worktree_admin_dir(worktree_path: &str) -> Option<PathBuf> {
    crate::git::resolve_git_dir(Path::new(worktree_path))
}

/// True when the worktree is in the middle of a rebase / merge / cherry-pick / revert / bisect.
fn has_operation_in_progress(worktree_path: &str) -> bool {
    let Some(admin) = worktree_admin_dir(worktree_path) else {
        return false;
    };
    IN_PROGRESS_MARKERS
        .iter()
        .any(|marker| admin.join(marker).exists())
}

/// The same registration inode is used by every TUIC host, independently of
/// profile/standby status and the spelling of the checkout path.
pub const CHECKOUT_OCCUPIED: &str =
    "A terminal or agent is open in this checkout, or it is being archived";

fn checkout_lease(admin: &Path, exclusive: bool) -> Result<std::fs::File, String> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(admin.join("tuic-checkout-use.lock"))
        .map_err(|error| format!("Cannot open checkout ownership lease: {error}"))?;
    let result = if exclusive {
        file.try_lock()
    } else {
        file.try_lock_shared()
    };
    match result {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) if exclusive => Err(CHECKOUT_OCCUPIED.into()),
        Err(std::fs::TryLockError::WouldBlock) => Err("Checkout is being archived".into()),
        Err(error) => Err(format!("Cannot establish checkout ownership: {error}")),
    }
}

/// Acquire before starting a terminal/attachment and hold until it closes.
pub fn claim_checkout_use(cwd: &Path) -> Result<Option<std::fs::File>, String> {
    let cwd = cwd.canonicalize_verbatim().map_err(|error| {
        format!(
            "Working directory {} is unavailable: {error}",
            cwd.display()
        )
    })?;
    for path in cwd.ancestors() {
        if let Some(admin) = crate::git::resolve_git_dir(path)
            && admin.join("commondir").is_file()
        {
            let lease = checkout_lease(&admin, false)?;
            // A move may have completed after we resolved the registration,
            // but before we got its lock. Never spawn at the old location.
            if crate::git::resolve_git_dir(path).as_deref() != Some(&admin) || !cwd.is_dir() {
                return Err("Checkout moved before the session could start".into());
            }
            return Ok(Some(lease));
        }
    }
    if !cwd.is_dir() {
        return Err("Working directory moved before the session could start".into());
    }
    Ok(None)
}

/// A freshness stamp, not an authorization credential. Bind the Git proof to
/// this repository, canonical checkout path and registration incarnation.
pub fn safe_checkout_stamp(repo: &Path, path: &str, fingerprint: &str) -> Result<String, String> {
    let admin = registered_worktree_admin_dir(repo, Path::new(path))?
        .ok_or("Missing linked worktree registration")?;
    let mut stamp = Sha256::new();
    for path in [repo, Path::new(path), admin.as_path()] {
        let canonical = path
            .canonicalize_verbatim()
            .map_err(|error| error.to_string())?;
        stamp.update(canonical.as_os_str().as_encoded_bytes());
        stamp.update([0]);
    }
    let registration = admin
        .join("gitdir")
        .metadata()
        .map_err(|error| error.to_string())?;
    if let Ok(created) = registration.created().or_else(|_| registration.modified()) {
        stamp.update(format!("{created:?}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        stamp.update(registration.dev().to_le_bytes());
        stamp.update(registration.ino().to_le_bytes());
    }
    stamp.update(fingerprint);
    Ok(hex::encode(stamp.finalize()))
}

/// A preview must not offer a checkout owned by another host either. Release
/// this probe immediately; the effect takes its own lease through the move.
pub fn safe_checkout_preview_guard(repo: &Path, path: &str) -> Result<(), String> {
    linked_checkout_removal_blocker(repo, path)?;
    let admin = registered_worktree_admin_dir(repo, Path::new(path))?
        .ok_or("Missing linked worktree registration")?;
    checkout_lease(&admin, true).map(drop)
}

/// Reject linked checkouts that cannot be removed without overriding Git's safeguards.
fn linked_checkout_removal_blocker(repo: &Path, path: &str) -> Result<(), String> {
    let admin = registered_worktree_admin_dir(repo, Path::new(path))?
        .ok_or("Missing linked worktree registration")?;
    if admin.join("locked").exists() {
        return Err("Git worktree is locked".into());
    }
    if has_operation_in_progress(path) {
        return Err("A Git operation is in progress".into());
    }
    reject_index_flagged_files(Path::new(path))
}

/// Branch a detached worktree was on before the in-flight operation started. Git records it in
/// `head-name` for both rebase backends; merge/cherry-pick/revert never detach, so they have no
/// equivalent (and need none). Bisect records the original name in `BISECT_START`;
/// accept it only if Git resolves it as an existing local branch, never as an OID.
///
/// **Stays path-addressed on purpose (#726-5ac7).** Story 726 asked for this to
/// take a `workspace_id` alongside `worktree_dirtiness` and `check_worktree_dirty`,
/// and that is not implementable: this function is an *input* to id resolution,
/// not a consumer of it. `map_worktree_workspace_paths` calls it to recover the
/// branch of a detached worktree while it is building the id-keyed map, so
/// resolving an id here would need the map that this call is helping construct.
/// It reads git's state files at a directory, which is what it is addressed by.
/// The gix backend's other call site passes a path for the same reason.
pub fn operation_head_branch(worktree_path: &str) -> Option<String> {
    let admin = worktree_admin_dir(worktree_path)?;
    for backend in ["rebase-merge", "rebase-apply"] {
        let head_name = std::fs::read_to_string(admin.join(backend).join("head-name")).ok();
        if let Some(branch) = head_name
            .as_deref()
            .and_then(|s| s.trim().strip_prefix("refs/heads/"))
        {
            return Some(branch.to_string());
        }
    }
    let start = std::fs::read_to_string(admin.join("BISECT_START")).ok()?;
    let branch = start
        .trim()
        .strip_prefix("refs/heads/")
        .unwrap_or(start.trim());
    let repo = gix::open(worktree_path).ok()?;
    repo.find_reference(&format!("refs/heads/{branch}")).ok()?;
    Some(branch.to_string())
}

/// One workspace's checkout, resolved by opaque workspace id.
///
/// `branch` remains ordinary data even though linked worktree ids currently
/// use the branch name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceWorktree {
    /// What is checked out here. Ordinary data: never a key, never parsed out of
    /// the id.
    pub branch: String,
    pub path: String,
    pub kind: WorkspaceKind,
    /// Stable TUIC peer identity; null for legacy or unbound allocations.
    #[serde(default)]
    pub creator_session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub warm_artifacts: Option<serde_json::Value>,
    /// Merge/dirty/removal verdict, attached by callers that already paid for
    /// `inspect_workspace_lifecycle` per worktree (e.g. the MCP worktree_list
    /// action). Absent, not merely `None`, for callers that never compute it.
    #[serde(skip_serializing_if = "Option::is_none", default, skip_deserializing)]
    pub lifecycle_status: Option<WorkspaceLifecycleStatus>,
}

/// Discovery inventory keeps detached checkouts outside branch-addressed workspaces.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeInventory {
    pub worktree_paths: HashMap<String, WorkspaceWorktree>,
    pub detached_worktrees: Vec<DetachedWorktree>,
    #[serde(default)]
    pub worktree_diagnostics: Vec<WorktreeDiagnostic>,
}

/// Non-selectable registrations that cannot safely use the existing branch workspace id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeDiagnostic {
    pub path: String,
    pub branch: Option<String>,
    pub state: WorktreeDiagnosticState,
    pub guidance: String,
    /// The checkout folder still exists, so `git worktree repair` can relink it.
    /// False means only the stale registration is left, which can be pruned.
    #[serde(default)]
    pub checkout_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeDiagnosticState {
    Missing,
    DuplicateBranch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetachedWorktreeState {
    Detached,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetachedWorktree {
    pub path: String,
    pub head: String,
    pub short_head: String,
    pub directory_name: String,
    pub state: DetachedWorktreeState,
}

/// The adapter supplies the configured TUIC pool; a basename alone is not ownership.
pub(crate) fn checkout_inventory(
    entries: impl IntoIterator<Item = WorktreeEntry>,
    archive_pool: Option<&Path>,
) -> WorktreeInventory {
    let mut inventory = WorktreeInventory::default();
    // A pooled duplicate cannot displace the live row when removal reads inventory
    // without the sidebar's configured pool filter. Both views use this ordering.
    let mut entries: Vec<_> = entries.into_iter().collect();
    entries.sort_by(|a, b| {
        is_archived_checkout(Path::new(&a.path))
            .cmp(&is_archived_checkout(Path::new(&b.path)))
            .then_with(|| a.path.cmp(&b.path))
    });
    let pool = archive_pool
        .map(|p| tuic_ipc::paths::canonicalize_verbatim(p).unwrap_or_else(|_| p.to_path_buf()));
    for entry in entries {
        // Bare metadata is a registration anchor, not an unavailable checkout.
        if entry.bare {
            continue;
        }
        let path = Path::new(&entry.path);
        let parent = path
            .parent()
            .map(|p| tuic_ipc::paths::canonicalize_verbatim(p).unwrap_or_else(|_| p.to_path_buf()));
        // Archive writes beside the checkout, which may be external or belong
        // to an earlier storage setting. Its durable completion marker proves
        // ownership; the __archived basename alone does not.
        if pool.is_some()
            && (parent == pool
                || (is_archived_checkout(path)
                    && crate::git::resolve_git_dir(path)
                        .and_then(|admin| {
                            std::fs::read_to_string(admin.join("tuic-allocation")).ok()
                        })
                        .as_deref()
                        == Some("finished")))
        {
            continue;
        }
        let checkout_present = path.is_dir();
        if !checkout_present || crate::git::resolve_git_dir(path).is_none() {
            inventory.worktree_diagnostics.push(WorktreeDiagnostic {
                path: entry.path,
                branch: entry.branch,
                state: WorktreeDiagnosticState::Missing,
                checkout_present,
                guidance: "Checkout unavailable or registration broken. Restore the checkout or run git worktree repair from its new location. Review git worktree list --porcelain before manually pruning a deleted registration.".to_string(),
            });
            continue;
        }
        if let Some(branch) = entry.branch.or_else(|| operation_head_branch(&entry.path)) {
            if inventory
                .worktree_paths
                .contains_key(&workspace_id_of_worktree(&branch))
            {
                inventory.worktree_diagnostics.push(WorktreeDiagnostic {
                    path: entry.path,
                    branch: Some(branch),
                    state: WorktreeDiagnosticState::DuplicateBranch,
                    checkout_present: true,
                    guidance: "Another checkout uses this branch workspace. Use a distinct branch to select this checkout independently; no checkout was removed.".to_string(),
                });
                continue;
            }
            inventory.worktree_paths.insert(
                workspace_id_of_worktree(&branch),
                WorkspaceWorktree {
                    branch,
                    creator_session: worktree_creator_session(Path::new(&entry.path)),
                    path: entry.path,
                    kind: WorkspaceKind::Worktree,
                    warm_artifacts: None,
                    lifecycle_status: None,
                },
            );
        } else if entry.detached {
            inventory.detached_worktrees.push(DetachedWorktree {
                directory_name: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                short_head: entry.head.chars().take(7).collect(),
                path: entry.path,
                head: entry.head,
                state: DetachedWorktreeState::Detached,
            });
        }
    }
    inventory
        .detached_worktrees
        .sort_by(|a, b| a.path.cmp(&b.path));
    inventory
        .worktree_diagnostics
        .sort_by(|a, b| a.path.cmp(&b.path));
    inventory
}

pub fn get_worktree_inventory_raw(
    repo_path: &str,
    archive_pool: Option<&Path>,
) -> Result<WorktreeInventory, String> {
    let output = git_cmd(Path::new(repo_path))
        .args(["worktree", "list", "--porcelain", "-z"])
        .run()
        .map_err(|error| format!("git worktree list failed: {error}"))?;
    Ok(checkout_inventory(
        parse_worktree_entries(&output.stdout),
        archive_pool,
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeDiagnosticAction {
    /// Relink a present checkout with `git worktree repair <path>`.
    Repair,
    /// Drop the registration of a checkout folder that is gone. Never deletes files.
    Prune,
}

/// Fix one `Missing` worktree diagnostic. The path must be a current diagnostic of
/// the repository, so a crafted path cannot reach another checkout.
pub fn resolve_worktree_diagnostic(
    repo_path: &str,
    worktree_path: &str,
    action: WorktreeDiagnosticAction,
) -> Result<(), String> {
    let find = || -> Result<Option<WorktreeDiagnostic>, String> {
        Ok(get_worktree_inventory_raw(repo_path, None)?
            .worktree_diagnostics
            .into_iter()
            .find(|d| {
                d.state == WorktreeDiagnosticState::Missing
                    && tuic_core::path_spelling::portable_spelling(&d.path)
                        == tuic_core::path_spelling::portable_spelling(worktree_path)
            }))
    };
    let diagnostic = find()?.ok_or_else(|| {
        format!("'{worktree_path}' is not an unavailable worktree registration of '{repo_path}'")
    })?;
    let path = PathBuf::from(&diagnostic.path);
    match action {
        WorktreeDiagnosticAction::Repair => {
            if !diagnostic.checkout_present {
                return Err(
                    "The checkout folder is missing; prune the registration instead".into(),
                );
            }
            git_cmd(Path::new(repo_path))
                .args(["worktree", "repair", &diagnostic.path])
                .run()
                .map_err(|e| format!("git worktree repair failed: {e}"))?;
            if find()?.is_some() {
                return Err(format!(
                    "git worktree repair could not restore '{}'",
                    diagnostic.path
                ));
            }
            Ok(())
        }
        WorktreeDiagnosticAction::Prune => {
            if path_entry_exists(&path)? {
                return Err("The checkout folder exists; repair it instead of pruning".into());
            }
            remove_worktree_internal(
                &WorktreeInfo {
                    name: path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| diagnostic.path.clone()),
                    path,
                    branch: diagnostic.branch,
                    base_repo: PathBuf::from(repo_path),
                },
                true,
            )
        }
    }
}

/// The workspace id a freshly created **git worktree** gets.
///
/// The one place allowed to produce an id from a branch, and only because the
/// identity migration defines it that way: a linked worktree keeps
/// `workspace_id == branch` so nothing persisted moves. Reading it in the other
/// direction is the forbidden move — `resolve_workspace` looks an id up, it
/// never parses one.
///
pub fn workspace_id_of_worktree(branch: &str) -> String {
    branch.to_string()
}

/// Map workspace id -> its checkout. A worktree detached by an in-progress rebase keeps its
/// row: its pre-rebase branch is recovered from git's own state files, so the sidebar entry
/// survives and its terminals are not closed mid-conflict-resolution.
///
/// For a **git worktree** the id is the branch name, because the plan's identity
/// migration is exactly that: existing entries keep `workspace_id = branch`, so
/// no persisted key moves and no id is invented for data that already works.
/// This is not a placeholder — it is the migration.
fn map_worktree_workspace_paths(porcelain: &str) -> HashMap<String, WorkspaceWorktree> {
    map_checkouts(porcelain, false)
}

/// Whether a checkout sits in the recycling pool: directly inside `__archived/`.
pub(crate) fn is_archived_checkout(path: &Path) -> bool {
    path.parent().and_then(Path::file_name) == Some(std::ffi::OsStr::new("__archived"))
}

fn map_checkouts(porcelain: &str, archived: bool) -> HashMap<String, WorkspaceWorktree> {
    let mut result = HashMap::new();

    let mut entries = parse_worktree_entries(porcelain);
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    for entry in entries {
        let branch = match entry.branch {
            Some(branch) => Some(branch),
            None => operation_head_branch(&entry.path),
        };
        // Skip entries whose directory no longer exists (double safety after prune)
        if let Some(branch) = branch
            && crate::git::resolve_git_dir(Path::new(&entry.path)).is_some()
            && is_archived_checkout(Path::new(&entry.path)) == archived
        {
            result
                .entry(workspace_id_of_worktree(&branch))
                .or_insert_with(|| WorkspaceWorktree {
                    branch,
                    path: entry.path.clone(),
                    kind: WorkspaceKind::Worktree,
                    creator_session: worktree_creator_session(Path::new(&entry.path)),
                    warm_artifacts: None,
                    lifecycle_status: None,
                });
        }
    }

    result
}

/// Get every linked workspace of a repository.
pub fn get_worktree_paths(repo_path: String) -> Result<HashMap<String, WorkspaceWorktree>, String> {
    let mut paths = get_worktree_paths_raw(&repo_path)?;
    attach_warm_statuses(&mut paths);
    Ok(paths)
}

pub fn get_worktree_paths_raw(
    repo_path: &str,
) -> Result<HashMap<String, WorkspaceWorktree>, String> {
    let base_repo = PathBuf::from(&repo_path);
    let output = git_cmd(&base_repo)
        .args(["worktree", "list", "--porcelain", "-z"])
        .run()
        .map_err(|error| format!("git worktree list failed: {error}"))?;
    Ok(map_worktree_workspace_paths(&output.stdout))
}

pub fn attach_warm_statuses<S: std::hash::BuildHasher>(
    paths: &mut HashMap<String, WorkspaceWorktree, S>,
) {
    for workspace in paths.values_mut() {
        workspace.warm_artifacts = Some(warm_status(Path::new(&workspace.path)));
    }
}
/// Resolve one workspace by its opaque id.
///
/// This is the single lookup every id-taking operation goes through — removal,
/// dirtiness, branch deletion. Resolving by *branch* instead is the #726-5ac7
/// bug: a branch label and a workspace id answer different questions, and an
/// id-taking operation must not silently select a checkout by its branch.
///
/// Returns the record, so callers that need the branch (deleting the ref,
/// logging) read it off the value rather than assuming it equals the id.
pub fn resolve_workspace(
    base_repo: &Path,
    workspace_id: &str,
) -> Result<WorkspaceWorktree, String> {
    resolve_any_workspace(base_repo, workspace_id)
}

/// Parse `git worktree list --porcelain` output and return paths of linked worktrees that are in
/// detached HEAD state (i.e. their branch has been deleted). The main worktree (first entry) is
/// always skipped — it can't be removed without removing the repo itself. A worktree detached by
/// an in-progress operation is not an orphan: its branch is coming back when the rebase ends.
fn parse_orphan_worktrees(porcelain: &str) -> Vec<String> {
    parse_worktree_entries(porcelain)
        .into_iter()
        .skip(1)
        .filter(|e| e.detached && e.branch.is_none() && !has_operation_in_progress(&e.path))
        .map(|e| e.path)
        .collect()
}

/// Detect orphan worktrees: linked worktrees present on the filesystem but in detached HEAD
/// state (i.e. their branch has been deleted). Returns a list of worktree directory paths.
#[cfg(test)]
pub async fn detect_orphan_worktrees(repo_path: String) -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(move || detect_orphan_worktrees_blocking(repo_path))
        .await
        .map_err(|e| format!("orphan worktree detection task failed: {e}"))?
}

/// Validate an isolated branch checkout for launching work, without granting
/// permission to remove it as a detached orphan.
pub fn validate_branch_worktree_path(repo_path: &str, worktree_path: &str) -> Result<(), String> {
    let path = Path::new(worktree_path);
    if !path.is_absolute() {
        return Err("worktree_path must be an absolute path".into());
    }
    let canonical = path
        .canonicalize_verbatim()
        .map_err(|error| format!("resolve worktree: {error}"))?;
    let repo = Path::new(repo_path)
        .canonicalize_verbatim()
        .map_err(|error| format!("resolve repository: {error}"))?;
    if canonical == repo {
        return Err("worktree must be an isolated branch checkout".into());
    }
    let registered = get_worktree_paths_raw(repo_path)?;
    if !registered.values().any(|worktree| {
        Path::new(&worktree.path)
            .canonicalize_verbatim()
            .is_ok_and(|registered| registered == canonical)
    }) {
        return Err("worktree is not a registered branch checkout".into());
    }
    if has_operation_in_progress(&canonical.to_string_lossy()) {
        return Err("Cannot launch in worktree: a Git operation is in progress".into());
    }
    Ok(())
}

/// Validate that `worktree_path` is a detached orphan of the given repo, not a
/// main or branch checkout or one with a Git operation in progress.
pub fn validate_worktree_path(repo_path: &str, worktree_path: &str) -> Result<(), String> {
    let path = PathBuf::from(worktree_path);
    if !path.is_absolute() {
        return Err("worktree_path must be an absolute path".to_string());
    }

    let out = git_cmd(Path::new(repo_path))
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|e| format!("git worktree list failed: {e}"))?;

    let entry = parse_worktree_entries(&out.stdout)
        .into_iter()
        .find(|entry| {
            tuic_core::path_spelling::portable_spelling(&entry.path)
                == tuic_core::path_spelling::portable_spelling(worktree_path)
        })
        .ok_or_else(|| {
            format!(
                "Refused: '{}' is not a known worktree of '{}'",
                worktree_path, repo_path
            )
        })?;
    if has_operation_in_progress(worktree_path) {
        return Err("Cannot remove orphan worktree: a Git operation is in progress".into());
    }
    if !entry.detached || entry.branch.is_some() {
        return Err("Cannot remove orphan worktree: checkout is not detached".into());
    }

    refuse_temporary_orphan(&path)?;

    Ok(())
}

/// Generate a worktree name (Story 063)
pub fn generate_worktree_name_cmd(existing_names: Vec<String>) -> String {
    generate_worktree_name(&existing_names)
}

/// Generate a hybrid clone branch name: `{sanitized_source}--{random_name}`
pub fn generate_clone_branch_name_cmd(
    source_branch: String,
    existing_names: Vec<String>,
) -> String {
    generate_clone_branch_name(&source_branch, &existing_names)
}

/// List local branch names for a repository (excludes HEAD and remote-only refs)
pub fn list_local_branches(repo_path: String) -> Result<Vec<String>, String> {
    let out = git_cmd(Path::new(&repo_path))
        .args(["branch", "--format=%(refname:short)"])
        .run()
        .map_err(|e| format!("git branch failed: {e}"))?;

    let branches: Vec<String> = out
        .stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    Ok(branches)
}

/// The branch `refs/remotes/<remote>/HEAD` points at, if that symref exists.
///
/// Strips the exact `refs/remotes/<remote>/` prefix rather than splitting on
/// `/`, because remote names may themselves contain slashes (`my/fork`) and so
/// may branch names (`release/1.x`).
fn remote_head_branch(repo: &Path, remote: &str) -> Option<String> {
    let out = git_cmd(repo)
        .args(["symbolic-ref", &format!("refs/remotes/{remote}/HEAD")])
        .run_silent()?;
    out.stdout
        .trim()
        .strip_prefix(&format!("refs/remotes/{remote}/"))
        .filter(|b| !b.is_empty())
        .map(str::to_string)
}

/// Resolve a verified integration branch without network access.
/// Prefer the main checkout's configured base, main/master, a remote's HEAD
/// (`origin`, then the main checkout's tracked remote, then every other remote
/// in `git remote` order), then the main checkout's attached HEAD (never a
/// linked checkout's HEAD).
pub fn get_remote_default_branch(repo_path: &str) -> Result<String, String> {
    let repo = Path::new(repo_path);
    let verified = |branch: &str| -> Option<String> {
        for prefix in ["refs/heads/", "refs/remotes/"] {
            let reference = if branch.starts_with("refs/") {
                branch.to_string()
            } else {
                format!("{prefix}{branch}")
            };
            if rev_at(repo, &format!("{reference}^{{commit}}")).is_ok() {
                if let Some(short) = reference.strip_prefix("refs/remotes/") {
                    // git resolves a short name through refs/<name>,
                    // refs/tags/<name>, refs/heads/<name> and only then
                    // refs/remotes/<name>, so any of those literally named
                    // `<remote>/<branch>` would shadow the remote ref. Peel to
                    // any object: a tag of a tree or blob shadows it just the
                    // same, while `rev-parse` without a peel also accepts a file
                    // of that path in the working tree.
                    // Keep the qualified name then; `integration_bases`,
                    // `list_base_ref_options` and `fetch_if_remote` accept it.
                    if ["refs/", "refs/heads/", "refs/tags/"]
                        .iter()
                        .any(|p| rev_at(repo, &format!("{p}{short}^{{object}}")).is_ok())
                    {
                        return Some(reference);
                    }
                    return Some(short.to_string());
                }
                return Some(
                    reference
                        .strip_prefix("refs/heads/")
                        .unwrap_or(&reference)
                        .to_string(),
                );
            }
        }
        None
    };
    // A local branch of the same name only stands in for `<remote>/<branch>`
    // when it is that remote branch's own checkout. For a non-origin remote,
    // `integration_bases` cannot see `<remote>/<branch>` once handed a bare
    // name, so an unrelated local `develop` would silently replace the history
    // the remote's HEAD points at. `origin` keeps local-first: `integration_bases`
    // checks `origin/<branch>` itself.
    let local_tracks = |remote: &str, branch: &str| -> bool {
        let cfg = |key: &str| {
            git_cmd(repo)
                .args(["config", "--get", &format!("branch.{branch}.{key}")])
                .run_silent()
                .map(|o| o.stdout.trim().to_string())
        };
        cfg("remote").as_deref() == Some(remote)
            && cfg("merge").as_deref() == Some(&format!("refs/heads/{branch}"))
    };
    let from_remote = |remote: &str| -> Option<String> {
        let branch = remote_head_branch(repo, remote)?;
        let remote_ref = verified(&format!("refs/remotes/{remote}/{branch}"));
        if remote != "origin" && !local_tracks(remote, &branch) {
            return remote_ref;
        }
        verified(&format!("refs/heads/{branch}")).or(remote_ref)
    };
    let worktrees = git_cmd(repo)
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|error| format!("Cannot resolve default branch: {error}"))?;
    let main_branch = parse_worktree_entries(&worktrees.stdout)
        .into_iter()
        .next()
        .and_then(|entry| entry.branch);
    if let Some(branch) = main_branch.as_deref()
        && let Some(base) = get_branch_base(repo_path, branch)
        && let Some(reference) = verified(&base)
    {
        return Ok(reference);
    }
    for branch in ["main", "master"] {
        if rev_at(repo, &format!("refs/heads/{branch}^{{commit}}")).is_ok() {
            return Ok(branch.to_string());
        }
    }
    if let Some(reference) = from_remote("origin") {
        return Ok(reference);
    }

    // The default branch is a repo-level answer: read the MAIN checkout's
    // branch, not whichever linked worktree the caller happened to pass.
    let tracked_remote = main_branch
        .clone()
        .and_then(|b| {
            git_cmd(repo)
                .args(["config", "--get", &format!("branch.{b}.remote")])
                .run_silent()
        })
        .map(|o| o.stdout.trim().to_string())
        // "." means "the local repo", not a remote.
        .filter(|r| !r.is_empty() && r != ".");
    if let Some(remote) = tracked_remote.as_deref()
        && remote != "origin"
        && let Some(reference) = from_remote(remote)
    {
        return Ok(reference);
    }

    let remotes = git_cmd(repo).args(["remote"]).run_silent();
    for remote in remotes
        .iter()
        .flat_map(|o| o.stdout.lines())
        .map(str::trim)
        .filter(|r| !r.is_empty() && *r != "origin" && Some(*r) != tracked_remote.as_deref())
    {
        if let Some(reference) = from_remote(remote) {
            return Ok(reference);
        }
    }

    if let Some(reference) = main_branch.as_deref().and_then(verified) {
        return Ok(reference);
    }
    Err("Cannot resolve default branch: no valid configured base, main/master, remote HEAD, or attached main checkout branch. Attach the main checkout to a branch or configure its branch.<name>.tuicommander-base.".to_string())
}

/// Fetch a remote ref if the ref name is a remote tracking branch (e.g. "origin/main").
/// Local refs are a no-op. Returns Ok(()) on success or if the ref is local.
pub fn fetch_if_remote(repo_path: &str, ref_name: &str) -> Result<(), String> {
    let ref_name = ref_name.strip_prefix("refs/remotes/").unwrap_or(ref_name);
    // A "/" alone does NOT mean remote — local branches routinely contain slashes
    // (e.g. "POC-0001/merge-radar", "feature/foo"). Only fetch when the ref actually
    // resolves as a remote-tracking ref under refs/remotes/.
    let is_remote_ref = git_cmd(Path::new(repo_path))
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/remotes/{ref_name}"),
        ])
        .run_silent()
        .is_some();
    if !is_remote_ref {
        return Ok(());
    }
    if let Some((remote, branch)) = split_remote_ref(repo_path, ref_name) {
        git_cmd(Path::new(repo_path))
            .timeout(FETCH_TIMEOUT)
            .args(["fetch", &remote, &branch])
            .run()
            .map_err(|e| format!("Failed to fetch {ref_name}: {e}"))?;
    }
    Ok(())
}

/// Split `<remote>/<branch>` against the configured remotes. Both halves may contain slashes (`my/fork` + `release/1.x`), so
/// splitting on the first `/` would fetch the wrong remote.
fn split_remote_ref(repo_path: &str, ref_name: &str) -> Option<(String, String)> {
    let remotes = git_cmd(Path::new(repo_path))
        .args(["remote"])
        .run_silent()?;
    let mut candidates = remotes
        .stdout
        .lines()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .filter_map(|r| {
            let branch = ref_name.strip_prefix(r)?.strip_prefix('/')?;
            (!branch.is_empty()).then(|| (r.to_string(), branch.to_string()))
        });
    let first = candidates.next()?;
    // Remotes `my` and `my/fork` both own `refs/remotes/my/fork/release/1.x`
    // (branch `fork/release/1.x` vs `release/1.x`). Guessing could fetch the
    // wrong remote over the tracking ref, so refuse to split.
    if candidates.next().is_some() {
        tracing::warn!(
            source = "worktree",
            "remote ref {ref_name} matches several configured remotes; not fetching"
        );
        return None;
    }
    Some(first)
}

/// Persist the base ref for a branch in git config.
/// Stored as `branch.<name>.tuicommander-base` in `.git/config`.
pub fn set_branch_base(repo_path: &str, branch_name: &str, base_ref: &str) -> Result<(), String> {
    let key = format!("branch.{branch_name}.tuicommander-base");
    git_cmd(Path::new(repo_path))
        .args(["config", &key, base_ref])
        .run()
        .map_err(|e| format!("Failed to set branch base: {e}"))?;
    Ok(())
}

/// Read the stored base ref for a branch from git config.
/// Returns None if not set.
pub fn get_branch_base(repo_path: &str, branch_name: &str) -> Option<String> {
    let key = format!("branch.{branch_name}.tuicommander-base");
    git_cmd(Path::new(repo_path))
        .args(["config", &key])
        .run_silent()
        .map(|out| out.stdout.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Read every branch's stored base ref in a single git subprocess.
///
/// Returns a map of branch name -> base ref, parsed from the
/// `branch.<name>.tuicommander-base` config entries. Empty when none are set
/// or the lookup fails. Replaces N sequential per-branch `git config` calls in
/// `apply_base_ahead_behind_and_sort`.
pub fn get_branch_bases(repo_path: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let Some(out) = git_cmd(Path::new(repo_path))
        .args(["config", "--get-regexp", r"^branch\..*\.tuicommander-base$"])
        .run_silent()
    else {
        return map;
    };
    for line in out.stdout.lines() {
        // Each line: `branch.<name>.tuicommander-base <base-ref>`. The key and
        // value are whitespace-separated; the branch name is the middle of the
        // key (may contain dots, so anchor on both prefix and suffix).
        let Some((key, value)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if let Some(name) = key
            .strip_prefix("branch.")
            .and_then(|k| k.strip_suffix(".tuicommander-base"))
        {
            map.insert(name.to_string(), value.to_string());
        }
    }
    map
}

/// A base ref option with metadata for grouped dropdown display.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaseRefOption {
    pub name: String,
    /// "local" or "remote"
    pub kind: String,
    /// Whether this is the default branch (e.g. main/master)
    pub is_default: bool,
}

/// List available base ref options for branch/worktree creation.
///
/// Returns structured refs: default branch first (flagged), then local branches,
/// then remote tracking branches. Filters out origin/HEAD and deduplicates
/// where a local branch has the same name as its remote tracking branch.
pub fn list_base_ref_options(repo_path: String) -> Result<Vec<BaseRefOption>, String> {
    let default_branch = get_remote_default_branch(&repo_path)?;
    let repo = Path::new(&repo_path);

    // Get all refs (local + remote) in one git call
    let out = git_cmd(repo)
        .args([
            "for-each-ref",
            "--format=%(refname:short)\t%(refname)",
            "refs/heads/",
            "refs/remotes/",
        ])
        .run()
        .map_err(|e| format!("git for-each-ref failed: {e}"))?;

    let mut local_refs: Vec<BaseRefOption> = Vec::new();
    let mut remote_refs: Vec<BaseRefOption> = Vec::new();
    let mut local_names: std::collections::HashSet<String> = std::collections::HashSet::new();

    for line in out.stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        let parts: Vec<&str> = line.splitn(2, '\t').collect();
        if parts.len() != 2 {
            continue;
        }

        let short_name = parts[0].to_string();
        let full_ref = parts[1];

        if full_ref.starts_with("refs/heads/") {
            local_names.insert(short_name.clone());
            if short_name != default_branch && full_ref != default_branch {
                local_refs.push(BaseRefOption {
                    name: short_name,
                    kind: "local".to_string(),
                    is_default: false,
                });
            }
        } else if full_ref.starts_with("refs/remotes/") {
            // Skip a remote's HEAD symref. Judge by the FULL refname: git's
            // %(refname:short) collapses refs/remotes/<remote>/HEAD to just the
            // remote name ("origin"), so a short-name `/HEAD` check never matches.
            if full_ref.ends_with("/HEAD") {
                continue;
            }
            if short_name == default_branch || full_ref == default_branch {
                continue;
            }
            remote_refs.push(BaseRefOption {
                name: short_name,
                kind: "remote".to_string(),
                is_default: false,
            });
        }
    }

    // Sort alphabetically within each group
    local_refs.sort_by(|a, b| a.name.cmp(&b.name));
    remote_refs.sort_by(|a, b| a.name.cmp(&b.name));

    // Build result: default first, then local, then remote
    let mut result = Vec::with_capacity(1 + local_refs.len() + remote_refs.len());
    result.push(BaseRefOption {
        kind: if local_names.contains(&default_branch) {
            "local"
        } else {
            "remote"
        }
        .to_string(),
        name: default_branch,
        is_default: true,
    });
    result.extend(local_refs);
    result.extend(remote_refs);

    Ok(result)
}

/// Result of a merge-and-archive operation
#[derive(Clone, Serialize)]
pub struct MergeArchiveResult {
    /// Whether the merge succeeded
    pub merged: bool,
    /// What happened to the worktree (archived / deleted / pending user choice /
    /// needs_confirmation — nothing was touched, the caller must confirm)
    pub action: String,
    /// Path to archived directory (if archived)
    pub archive_path: Option<String>,
    /// Commits the branch had that the target did not, measured BEFORE the merge.
    /// 0 means the merge was a no-op ("Already up to date") — the worktree is about
    /// to disappear from the sidebar without contributing anything.
    pub commits_ahead: usize,
    /// Whether the worktree had uncommitted changes at pre-flight time.
    pub worktree_dirty: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_delete_warning: Option<String>,
}

/// Whether a branch's worktree holds uncommitted work.
///
/// Tri-state on purpose. "We could not tell" is not the same answer as "clean",
/// and when the answer gates an irreversible delete it must not collapse into it.
pub enum WorktreeDirtiness {
    /// The worktree exists and `git status` reported nothing, or the branch has
    /// no worktree at all — either way there is no uncommitted work to lose.
    Clean,
    /// `git status` reported uncommitted work.
    Dirty,
    /// A git command failed, so the question is unanswered. Carries the reason.
    Unknown(String),
}

impl WorktreeDirtiness {
    /// True only when git actually reported uncommitted work.
    pub fn is_dirty(&self) -> bool {
        matches!(self, WorktreeDirtiness::Dirty)
    }

    /// True unless the worktree is known to be clean. An irreversible cleanup
    /// needs a positive answer, and silence is not one.
    fn blocks_cleanup(&self) -> bool {
        !matches!(self, WorktreeDirtiness::Clean)
    }
}

/// Ask git whether the workspace `workspace_id` names has uncommitted work.
///
/// Addressed by id, not branch: this answer gates an irreversible cleanup, so
/// it must inspect the exact checkout the caller intends to remove (#726-5ac7).
///
/// The three outcomes are kept apart deliberately: an id with no checkout has
/// nothing to lose (Clean), while a git command that failed tells us nothing
/// (Unknown). Folding the second into the first is what let a dirty worktree be
/// force-removed on a transient git error.
pub fn worktree_dirtiness(base_repo: &Path, workspace_id: &str) -> WorktreeDirtiness {
    let path = match resolve_any_workspace(base_repo, workspace_id) {
        Ok(workspace) => PathBuf::from(workspace.path),
        Err(error) if error.starts_with("No workspace found") => return WorktreeDirtiness::Clean,
        Err(error) => return WorktreeDirtiness::Unknown(error),
    };

    match dirty_files_at(&path) {
        Ok(0) => WorktreeDirtiness::Clean,
        Ok(_) => WorktreeDirtiness::Dirty,
        Err(e) => WorktreeDirtiness::Unknown(e),
    }
}

/// Shared dirty-state gate for destructive worktree cleanup.
///
/// Both entry points — `merge_and_archive_worktree_impl` and
/// `finalize_merged_worktree_impl` — call this, so the two cleanup paths cannot
/// drift apart on dirtiness. The app layer also checks lifecycle and live
/// sessions before automatic cleanup. `force` records the user's confirmation.
pub fn cleanup_needs_confirmation(action: &str, force: bool, dirt: &WorktreeDirtiness) -> bool {
    let cleans_up = action == "archive" || action == "delete";
    if !cleans_up || force {
        return false;
    }
    if let WorktreeDirtiness::Unknown(reason) = dirt {
        tracing::warn!(
            source = "worktree",
            "Cleanup blocked: could not confirm the worktree is clean ({reason})"
        );
    }
    dirt.blocks_cleanup()
}

/// What the pre-flight learned about a worktree branch before we merge it.
pub struct MergePreflight {
    pub commits_ahead: usize,
    pub worktree_dirty: WorktreeDirtiness,
}

/// Count commits on `branch` that `target` does not have, and check whether the
/// workspace `workspace_id` names has uncommitted changes.
///
/// Two keys because there are two questions: the commit count is about a *branch*
/// and the dirty check is about one exact *checkout*. Conflating them can inspect
/// a different path than the caller intends to clean up.
///
/// This is what tells a real merge apart from an "Already up to date" no-op. Both
/// succeed as far as `git merge` is concerned, but only one of them justifies
/// making the worktree row disappear.
///
/// A failing rev-list is not fatal — the merge was asked for and deserves to run,
/// so the count falls back to 0. The dirty check is different: it gates a delete,
/// so its failure is reported as Unknown rather than swallowed. See
/// `cleanup_needs_confirmation`.
pub fn merge_preflight(
    repo_path: &str,
    branch_name: &str,
    workspace_id: &str,
    target_branch: &str,
) -> MergePreflight {
    let base_repo = Path::new(repo_path);
    let commits_ahead = git_cmd(base_repo)
        .args([
            "rev-list",
            "--count",
            &format!("{target_branch}..{branch_name}"),
        ])
        .run()
        .ok()
        .and_then(|out| out.stdout.trim().parse::<usize>().ok())
        .unwrap_or(0);

    MergePreflight {
        commits_ahead,
        worktree_dirty: worktree_dirtiness(base_repo, workspace_id),
    }
}

/// Archive a worktree: move its directory to `{worktrees_dir}/__archived/{branch_name}/`
/// and repair its Git registration so the archived checkout stays usable.
///
/// If `archive_script` is provided (non-empty), it runs in the worktree directory
/// before archiving. A non-zero exit code aborts the operation.
/// Pick a non-colliding archive destination under `archive_dir` for `sanitized`.
///
/// Returns `archive_dir/sanitized` when free, otherwise the first free
/// `sanitized-2`, `sanitized-3`, … so archiving the same branch twice never
/// clobbers a prior archive. Single-user local tool: a find-first-free-suffix
/// loop is fine, no TOCTOU hardening needed.
fn free_archive_dest(archive_dir: &Path, sanitized: &str) -> PathBuf {
    let base = archive_dir.join(sanitized);
    if !base.exists() {
        return base;
    }
    let mut counter = 2;
    loop {
        let candidate = archive_dir.join(format!("{sanitized}-{counter}"));
        if !candidate.exists() {
            return candidate;
        }
        counter += 1;
    }
}

fn repair_archived_submodules(
    base_repo: &Path,
    worktree: &Path,
    modules: &[(String, String)],
) -> Result<(), String> {
    for (relative, gitdir) in modules {
        let module = worktree.join(relative);
        std::fs::write(module.join(".git"), format!("gitdir: {gitdir}\n"))
            .map_err(|error| format!("Cannot repair submodule {relative} gitfile: {error}"))?;
        git_cmd(base_repo)
            .args([
                "config",
                "--file",
                &Path::new(gitdir).join("config").to_string_lossy(),
                "core.worktree",
                &module.to_string_lossy(),
            ])
            .run()
            .map_err(|error| format!("Cannot repair submodule {relative} worktree: {error}"))?;
    }
    Ok(())
}

fn move_registered_checkout(
    base_repo: &Path,
    old: &Path,
    destination: &Path,
) -> Result<(), String> {
    let submodules = git_cmd(old)
        .args(["submodule", "status", "--recursive"])
        .run()
        .map_err(|error| format!("Cannot inspect submodules before archive: {error}"))?;
    // A module repository inside the checkout (an embedded clone) moves with it and
    // needs no repair; only gitdirs outside it hold the old path.
    let checkout = tuic_ipc::paths::canonicalize_verbatim(old)
        .map_err(|error| format!("Cannot resolve checkout before archive: {error}"))?;
    let mut module_gitdirs = Vec::new();
    for line in submodules.stdout.lines() {
        if line.starts_with('-') {
            continue;
        }
        let (_, description) = line[1..]
            .split_once(' ')
            .ok_or_else(|| format!("Cannot parse submodule status before archive: {line}"))?;
        let relative = description
            .rsplit_once(" (")
            .map_or(description, |(path, _)| path);
        let gitdir = rev_at(&old.join(relative), "--absolute-git-dir")?;
        // Both sides canonical: git prints `C:/…` where canonicalize gives `\\?\C:\…`.
        let inside = tuic_ipc::paths::canonicalize_verbatim(&gitdir)
            .is_ok_and(|dir| dir.starts_with(&checkout));
        if !inside {
            module_gitdirs.push((relative.to_string(), gitdir));
        }
    }
    std::fs::rename(old, destination)
        .map_err(|e| format!("Failed to move worktree to archive: {e}"))?;
    let repaired = (|| -> Result<(), String> {
        git_cmd(base_repo)
            .args(["worktree", "repair", &destination.to_string_lossy()])
            .run()
            .map_err(|error| format!("Cannot repair archived worktree: {error}"))?;
        repair_archived_submodules(base_repo, destination, &module_gitdirs)
    })();
    if let Err(error) = repaired {
        let rollback = (|| -> Result<(), String> {
            std::fs::rename(destination, old)
                .map_err(|error| format!("Cannot move checkout back: {error}"))?;
            git_cmd(base_repo)
                .args(["worktree", "repair", &old.to_string_lossy()])
                .run()
                .map_err(|error| format!("Cannot restore worktree registration: {error}"))?;
            repair_archived_submodules(base_repo, old, &module_gitdirs)
        })();
        return Err(format!(
            "Failed to repair archived worktree: {error}; rollback: {rollback:?}"
        ));
    }
    Ok(())
}

pub fn archive_worktree(
    base_repo: &Path,
    workspace_id: &str,
    archive_script: Option<&str>,
) -> Result<String, String> {
    archive_worktree_at(
        base_repo,
        workspace_id,
        archive_script,
        archive_clock_seconds,
    )
}

fn archive_clock_seconds() -> Result<u64, String> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_secs())
        .map_err(|error| error.to_string())
}

#[derive(Debug, Serialize, Deserialize)]
struct ArchiveRecord {
    archived_at: u64,
    path: PathBuf,
    branch: String,
    tip: String,
    /// Why the checkout was parked with work the default branch lacks. Absent for merged branches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unmerged_commits: Option<usize>,
}

/// Commits of `tip` that no default-branch base holds. `None` when the default branch
/// or the count cannot be read: the record then simply says nothing.
fn unmerged_commit_count(repo: &Path, tip: &str) -> Option<usize> {
    let default_branch = get_remote_default_branch(&repo.to_string_lossy()).ok()?;
    let bases = integration_bases(repo, &default_branch);
    if bases.is_empty() {
        return None;
    }
    commits_outside_integration(repo, tip, &bases).ok()
}

/// After a merged, clean checkout was archived, drop its branch so the sidebar and
/// branch lists stop carrying finished work. The archive recovery ref at the exact
/// tip is the safety net; without it, or with any other checkout still on the
/// branch, nothing is deleted. The parked checkout is detached first because Git
/// cannot leave a deleted branch checked out.
pub fn retire_archived_branch(
    repo: &Path,
    archived_path: &Path,
    branch: &str,
) -> Result<(), String> {
    if !is_archived_checkout(archived_path) {
        return Err("checkout is not archived".into());
    }
    let tip = rev_at(repo, &format!("refs/heads/{branch}"))?;
    if rev_at(archived_path, "HEAD")? != tip || !archived_at_tip(repo, branch, &tip) {
        return Err(format!("'{branch}' has no recovery ref at its current tip"));
    }
    let listed = git_cmd(repo)
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|error| format!("Cannot list branch checkouts: {error}"))?;
    let archived =
        tuic_ipc::paths::canonicalize_verbatim(archived_path).map_err(|error| error.to_string())?;
    if parse_worktree_entries(&listed.stdout).iter().any(|entry| {
        entry.branch.as_deref() == Some(branch)
            && tuic_ipc::paths::canonicalize_verbatim(&entry.path)
                .ok()
                .as_deref()
                != Some(archived.as_path())
    }) {
        return Err(format!("'{branch}' is checked out elsewhere"));
    }
    git_cmd(archived_path)
        .args(["checkout", "--detach", &tip])
        .run()
        .map_err(|error| format!("Cannot detach archived checkout: {error}"))?;
    git_cmd(repo)
        .args([
            "update-ref",
            "--no-deref",
            "-d",
            &format!("refs/heads/{branch}"),
            &tip,
        ])
        .run()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn archive_worktree_at(
    base_repo: &Path,
    workspace_id: &str,
    archive_script: Option<&str>,
    clock: impl FnOnce() -> Result<u64, String>,
) -> Result<String, String> {
    archive_worktree_at_impl(
        base_repo,
        workspace_id,
        archive_script,
        clock,
        |_| Ok(()),
        None,
        None::<fn(&Path) -> Result<(), String>>,
    )
}

/// Run the caller's policy check under the allocation lock, on the checkout to move.
pub fn archive_worktree_automatic(
    base_repo: &Path,
    workspace_id: &str,
    archive_script: Option<&str>,
    check_policy: impl FnOnce(&str) -> Result<(), String>,
) -> Result<String, String> {
    archive_worktree_at_impl(
        base_repo,
        workspace_id,
        archive_script,
        archive_clock_seconds,
        |path| {
            check_policy(path)?;
            guard_recent_allocation(base_repo, Path::new(path))
        },
        None,
        Some(|_: &Path| Ok(())),
    )
}

/// Use the recycling path, bound to the checkout inspected by the caller.
pub fn archive_worktree_confirmed(
    repo: &Path,
    workspace_id: &str,
    archive_script: Option<&str>,
    stamp: &str,
    check_occupancy: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<String, String> {
    archive_worktree_at_impl(
        repo,
        workspace_id,
        archive_script,
        archive_clock_seconds,
        |_| Ok(()),
        Some(stamp),
        Some(check_occupancy),
    )
}

fn archive_worktree_at_impl(
    base_repo: &Path,
    workspace_id: &str,
    archive_script: Option<&str>,
    clock: impl FnOnce() -> Result<u64, String>,
    preflight: impl FnOnce(&str) -> Result<(), String>,
    stamp: Option<&str>,
    check_occupancy: Option<impl FnOnce(&Path) -> Result<(), String>>,
) -> Result<String, String> {
    let _allocation_guard = allocation_guard(base_repo)?;
    // Resolve the checkout by id — the archive directory name is derived from the
    // record's branch, so a same-branch sibling can never be the one moved away.
    let workspace = resolve_workspace(base_repo, workspace_id)?;
    preflight(&workspace.path)?;
    let wt_path = PathBuf::from(&workspace.path);
    let lock = warm_lock(&wt_path);
    let _warm_guard = lock.as_ref().map(|lock| {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    });
    let admin = registered_worktree_admin_dir(base_repo, &wt_path)?
        .ok_or("Cannot archive worktree: its Git registration is missing")?;
    if admin.join("locked").exists() {
        return Err(format!("{LOCKED_WORKTREE_PREFIX}worktree is locked"));
    }
    if !wt_path.exists() {
        return Err("Cannot archive worktree: checkout directory is missing".into());
    }
    // Checked for every caller, and before the archive script runs: moving a
    // checkout mid-rebase or mid-merge leaves the operation stranded in it.
    if has_operation_in_progress(&workspace.path) {
        return Err(
            "Cannot archive worktree: a Git operation is in progress. Finish or abort it first."
                .into(),
        );
    }

    let _exclusive = check_occupancy
        .is_some()
        .then(|| checkout_lease(&admin, true))
        .transpose()?;
    let check_stamp = || -> Result<(), String> {
        if let Some(expected) = stamp {
            linked_checkout_removal_blocker(base_repo, &workspace.path)?;
            let fingerprint = dirty_fingerprint_at(&wt_path)?.0;
            if safe_checkout_stamp(base_repo, &workspace.path, &fingerprint)? != expected {
                return Err("Checkout changed since confirmation".into());
            }
        }
        Ok(())
    };
    check_stamp()?;
    // Run archive script before archiving (if configured).
    if let Some(script) = archive_script
        && !script.is_empty()
    {
        run_script_in_dir(script, &wt_path).map_err(|e| format!("Archive script failed: {e}"))?;
    }
    let parent_dir = wt_path.parent().ok_or("Worktree has no parent directory")?;
    let archive_dir = parent_dir.join("__archived");
    std::fs::create_dir_all(&archive_dir)
        .map_err(|error| format!("Cannot create archive directory: {error}"))?;
    let archive_dest = free_archive_dest(&archive_dir, &sanitize_name(&workspace.branch));
    let marker = admin.join("tuic-allocation");
    let previous_allocation = match std::fs::read(&marker) {
        Ok(state) => Some(state),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("Cannot read allocation marker: {error}")),
    };
    check_stamp()?;
    if stamp.is_some() && commits_outside_trunk(base_repo, &rev_at(&wt_path, "HEAD")?)? != 0 {
        return Err("Checkout has commits not on trunk".into());
    }
    if let Some(check_occupancy) = check_occupancy {
        check_occupancy(&wt_path)?;
    }
    move_registered_checkout(base_repo, &wt_path, &archive_dest)?;
    let archived = (|| -> Result<(), String> {
        let tip = rev_at(&archive_dest, "HEAD")?;
        preserve_archive_tip(base_repo, &workspace.branch, &tip)?;
        let unmerged_commits = unmerged_commit_count(base_repo, &tip).filter(|count| *count > 0);
        let record = ArchiveRecord {
            archived_at: clock()?,
            path: tuic_ipc::paths::canonicalize_verbatim(&archive_dest)
                .map_err(|error| error.to_string())?,
            branch: workspace.branch.clone(),
            tip,
            reason: unmerged_commits.map(|_| "recycled with unmerged commits".to_string()),
            unmerged_commits,
        };
        std::fs::write(
            admin.join("tuic-archive.json"),
            serde_json::to_vec(&record).map_err(|error| error.to_string())?,
        )
        .map_err(|error| format!("Cannot record archive time: {error}"))?;
        finish_worktree(base_repo, &archive_dest)?;
        record_worktree_rename(base_repo, &workspace.path, &archive_dest.to_string_lossy())
    })();
    if let Err(error) = archived {
        let rollback = (|| -> Result<(), String> {
            move_registered_checkout(base_repo, &archive_dest, &wt_path)?;
            match previous_allocation {
                Some(state) => std::fs::write(&marker, state),
                None => match std::fs::remove_file(&marker) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    result => result,
                },
            }
            .map_err(|error| format!("Cannot restore allocation marker: {error}"))
        })();
        return Err(format!(
            "Cannot archive checkout: {error}; rollback: {rollback:?}"
        ));
    }
    clear_warm(&wt_path);

    Ok(archive_dest.to_string_lossy().to_string())
}

/// Status and non-force removal both overlook local edits hidden by skip-worktree
/// or assume-unchanged, so every removal guard asks the index directly.
pub(crate) fn reject_index_flagged_files(path: &Path) -> Result<(), String> {
    let index = git_cmd(path)
        .args(["ls-files", "-v", "-z"])
        .run()
        .map_err(|error| format!("Cannot inspect checkout index: {error}"))?;
    // A flagged path absent from disk (sparse checkout) hides nothing to lose.
    if index.stdout.split('\0').any(|entry| {
        entry
            .as_bytes()
            .first()
            .is_some_and(|tag| *tag == b'S' || tag.is_ascii_lowercase())
            && entry
                .get(2..)
                .is_some_and(|file| path.join(file).symlink_metadata().is_ok())
    }) {
        return Err(
            "index flags hide possible uncommitted files (skip-worktree or assume-unchanged)"
                .into(),
        );
    }
    Ok(())
}

/// Directory names whose Git-ignored content is regenerable build output, matched
/// at any depth. The retention sweep deletes an expired archive only when every
/// ignored path is under one of them, is an unmodified copy-on-write clone or
/// is identical to the same path in the main checkout: any other ignored file (`.env.local`, a local database, local configuration)
/// keeps the archive (Boss, 2026-11-29).
pub(crate) const REGENERABLE_BUILD_DIRS: [&str; 5] =
    ["target", "node_modules", "dist", "build", ".tmp"];

/// A trailing slash marks a directory: a file that only shares a build
/// directory's name is not build output.
fn is_regenerable_build_path(ignored: &str) -> bool {
    let directories = ignored.rsplit_once('/').map_or("", |(dirs, _)| dirs);
    directories
        .split('/')
        .any(|name| REGENERABLE_BUILD_DIRS.contains(&name))
}

/// A link to a shared store of the main checkout holds no data of its own.
fn is_shared_store_link(checkout: &Path, ignored: &str) -> bool {
    let name = ignored.trim_end_matches('/');
    SHARED_WORKTREE_STORES.contains(&name)
        && std::fs::symlink_metadata(checkout.join(name))
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
}

/// Sorted Git-ignored paths of a checkout that no build regenerates. Git
/// collapses a fully ignored directory into one entry.
pub(crate) fn non_build_ignored_paths(checkout: &Path) -> Result<Vec<String>, String> {
    let status = git_cmd(checkout)
        .args(["status", "--porcelain", "-z", "--ignored=matching"])
        .run()
        .map_err(|error| format!("Cannot inspect ignored files: {error}"))?;
    let mut paths: Vec<String> = status
        .stdout
        .split('\0')
        .filter_map(|entry| entry.strip_prefix("!! "))
        .filter(|ignored| !is_regenerable_build_path(ignored))
        .filter(|ignored| !is_shared_store_link(checkout, ignored))
        .map(str::to_owned)
        .collect();
    paths.sort();
    Ok(paths)
}

/// The main checkout of a parsed `git worktree list`. Git derives it from the
/// common directory and lists it first. `None` for a bare repository.
pub(crate) fn main_checkout(entries: &[WorktreeEntry]) -> Option<PathBuf> {
    entries
        .first()
        .filter(|entry| !entry.bare)
        .map(|entry| PathBuf::from(&entry.path))
}

/// What removing the ignored path `ignored` of `checkout` would lose, with the
/// same path in the main checkout as the content counterpart.
pub(crate) fn ignored_own_data(
    checkout: &Path,
    main: Option<&Path>,
    ignored: &str,
) -> crate::cow_shared::OwnData {
    let counterpart = main.map(|main| main.join(ignored));
    crate::cow_shared::own_data(&checkout.join(ignored), counterpart.as_deref())
}

/// The first of `paths` (relative to `checkout`) that holds data of its own, so
/// that removing it may lose data. Plain files go first: one filesystem query
/// each, while an unmodified cloned directory must be walked to its end.
fn first_unique_ignored<'a>(
    checkout: &Path,
    main: Option<&Path>,
    paths: &'a [String],
) -> Option<&'a String> {
    let (directories, files): (Vec<&String>, Vec<&String>) =
        paths.iter().partition(|path| path.ends_with('/'));
    files
        .into_iter()
        .chain(directories)
        .find(|path| ignored_own_data(checkout, main, path) == crate::cow_shared::OwnData::Unique)
}

/// Presentation-ready outcome shared by IPC and HTTP, including each retained reason.
#[derive(Debug, Default, Serialize)]
pub struct ArchiveRetentionReport {
    pub deleted: Vec<String>,
    pub kept: Vec<String>,
}

/// Delete only explicitly recorded completed archives. The clock and availability
/// port let the app protect live sessions and tests drive the actual Git lifecycle.
pub fn sweep_archived_worktrees(
    base_repo: &Path,
    retention_days: u32,
    now: u64,
    available: impl Fn(&Path) -> bool,
) -> Result<ArchiveRetentionReport, String> {
    let mut report = ArchiveRetentionReport::default();
    if retention_days == 0 {
        return Ok(report);
    }
    let _allocation_guard = allocation_guard(base_repo)?;
    let listed = git_cmd(base_repo)
        .args(["worktree", "list", "--porcelain", "-z"])
        .run()
        .map_err(|error| error.to_string())?;
    let entries = parse_worktree_entries(&listed.stdout);
    let main = main_checkout(&entries);
    for entry in entries {
        let path = Path::new(&entry.path);
        if entry.bare || !is_archived_checkout(path) {
            continue;
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let outcome = (|| -> Result<bool, String> {
            let admin = registered_worktree_admin_dir(base_repo, path)?
                .ok_or("Git registration unavailable")?;
            let record: ArchiveRecord = std::fs::read(admin.join("tuic-archive.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .ok_or("archive time is not recorded; keep legacy archive")?;
            let canonical =
                tuic_ipc::paths::canonicalize_verbatim(path).map_err(|error| error.to_string())?;
            if canonical != record.path
                || !is_archived_checkout(&canonical)
                || std::fs::read_to_string(admin.join("tuic-allocation"))
                    .ok()
                    .as_deref()
                    != Some("finished")
            {
                return Err("archive ownership changed".into());
            }
            if now
                .checked_sub(record.archived_at)
                .is_none_or(|age| age < u64::from(retention_days) * 86400)
            {
                return Ok(false);
            }
            if admin.join("locked").exists() {
                return Err("worktree is locked".into());
            }
            if !available(path) {
                return Err("live session uses this archive".into());
            }
            reject_index_flagged_files(path)?;
            let status = git_cmd(path)
                .args([
                    "status",
                    "--porcelain",
                    "--untracked-files=all",
                    "--ignore-submodules=none",
                ])
                .run()
                .map_err(|error| format!("Cannot inspect archived files: {error}"))?;
            if !status.stdout.trim().is_empty() {
                // DEFERRED (2026-10-29) — archive records preserve commits, not dirty
                // file snapshots. Never treat a branch-tip ref as file recovery.
                return Err("uncommitted files have no archive-time recovery ref".into());
            }
            // A non-force `git worktree remove` deletes every ignored file, so only
            // regenerable build output, unmodified copy-on-write clones (they
            // share every block) and files the main checkout holds byte for byte
            // may go without a person confirming it.
            let non_build = non_build_ignored_paths(path)?;
            if let Some(unique) = first_unique_ignored(path, main.as_deref(), &non_build) {
                return Err(format!(
                    "ignored files are not build output, unmodified clones or identical to the main checkout: {unique}"
                ));
            }
            if rev_at(path, "HEAD")? != record.tip
                || !archived_at_tip(base_repo, &record.branch, &record.tip)
            {
                return Err("checkout tip or recovery ref changed".into());
            }
            // No force: Git rechecks dirtiness, locks and submodules at removal.
            git_cmd(base_repo)
                .args(["worktree", "remove", "--", &entry.path])
                .run()
                .map_err(|error| format!("Git refused removal: {error}"))?;
            Ok(true)
        })();
        match outcome {
            Ok(true) => report.deleted.push(name),
            Ok(false) => {}
            Err(reason) => report.kept.push(format!("{name}: {reason}")),
        }
    }
    report.deleted.sort();
    report.kept.sort();
    Ok(report)
}

/// Deadline for a user-supplied worktree script.
///
/// These are the user's own scripts — `pnpm install`, `cargo build`, a cleanup
/// hook — so the deadline is not there to bound how long a build may take. It is
/// there for the script that will never finish: one reading a stdin it can never
/// be given (`background_command` leaves no window to type into, which is what
/// issue #7 reported), or waiting on a lock nobody will release. Fifteen minutes
/// sits above any plausible cold-cache install-and-build, so no real setup dies
/// on it.
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(900);

/// Keep cmd.exe's PATH below its environment-value limit, with the first
/// spelling of each directory retained. Callers put the resolved Git dir first.
#[cfg(any(windows, test))]
fn windows_hook_path(path: &str) -> String {
    let normalized = path.replace('/', "\\");
    let mut seen = std::collections::HashSet::new();
    let mut dirs = Vec::new();
    let mut length = 0;
    for dir in normalized.split(';') {
        if !seen.insert(dir.trim_end_matches('\\').to_lowercase()) {
            continue;
        }
        let added = dir.encode_utf16().count() + usize::from(!dirs.is_empty());
        // cmd silently drops an inherited environment value over 8191 units.
        // Keep whole directories in precedence order, never a partial last path.
        if length + added > 8191 {
            break;
        }
        length += added;
        dirs.push(dir);
    }
    dirs.join(";")
}

#[cfg(test)]
thread_local! {
    static SHELL_SCRIPT_DIAGNOSTICS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(all(test, windows))]
thread_local! {
    static SHELL_SCRIPT_CONTEXT: std::cell::RefCell<Option<(std::ffi::OsString, PathBuf)>> = const { std::cell::RefCell::new(None) };
}

/// Git Bash exposes Git for Windows' internal binary ahead of its launcher.
/// Keep the selected installation, but enter it through its environment wrapper.
#[cfg(windows)]
fn windows_git_launcher(git: String) -> String {
    let binary = Path::new(&git);
    let Some(bin) = binary.parent() else {
        return git;
    };
    let Some(runtime) = bin.parent() else {
        return git;
    };
    if bin.file_name().is_some_and(|name| {
        name.to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("bin"))
    }) && runtime.file_name().is_some_and(|name| {
        name.to_str().is_some_and(|name| {
            name.eq_ignore_ascii_case("ucrt64") || name.eq_ignore_ascii_case("mingw64")
        })
    }) && let Some(installation) = runtime.parent()
    {
        let launcher = installation.join("cmd").join("git.exe");
        if launcher.is_file() {
            return launcher.to_string_lossy().into_owned();
        }
    }
    git
}

/// Run `script` through the platform shell in `cwd`, killing it at `timeout`.
///
/// Both callers pass [`SCRIPT_TIMEOUT`]; the parameter is what lets a test drive
/// the kill path without waiting a quarter of an hour for it.
fn run_shell_script(
    script: &str,
    cwd: &Path,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    let (shell, flag) = if cfg!(target_os = "windows") {
        ("cmd", "/C")
    } else {
        ("sh", "-c")
    };

    let mut cmd = tuic_ipc::process::background_command(shell);
    cmd.arg(flag).arg(script).current_dir(cwd);
    let path = tuic_core::cli::enriched_path();
    #[cfg(windows)]
    let path = tuic_core::cli::which_cli("git")
        .or_else(|| {
            // Windows shell PATH lookup can miss the inherited Git installation.
            // The filesystem fallback must include the executable extension.
            let git = tuic_core::cli::resolve_cli("git.exe");
            Path::new(&git).is_absolute().then_some(git)
        })
        .map(windows_git_launcher)
        .and_then(|git| {
            Path::new(&git)
                .parent()
                .map(|dir| format!("{};{path}", dir.display()))
        })
        .unwrap_or(path);
    #[cfg(windows)]
    let path = windows_hook_path(&path);
    cmd.env("PATH", path);
    #[cfg(test)]
    let invocation = format!(
        "argv={:?} {:?}; cwd={:?}",
        cmd.get_program(),
        cmd.get_args().collect::<Vec<_>>(),
        cmd.get_current_dir()
    );
    #[cfg(all(test, windows))]
    SHELL_SCRIPT_CONTEXT.with(|context| {
        *context.borrow_mut() = cmd
            .get_envs()
            .find(|(key, _)| *key == "PATH")
            .and_then(|(_, value)| value)
            .map(|path| (path.to_os_string(), cwd.to_path_buf()));
    });
    let result = crate::git_cli::output_with_deadline_tree(&mut cmd, timeout);
    #[cfg(test)]
    SHELL_SCRIPT_DIAGNOSTICS.with(|diagnostics| {
        diagnostics.borrow_mut().push(match &result {
            Ok(output) => format!(
                "{invocation}; status={:?}; stdout={:?}; stderr={:?}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
            Err(error) => format!("{invocation}; execution error={error:?}"),
        });
    });
    result.map_err(|e| match e {
        crate::git_cli::GitError::TimedOut { after } => format!(
            "Script timed out after {:.0}s and was killed",
            after.as_secs_f64()
        ),
        e => format!("Failed to execute script: {e}"),
    })
}

/// Run a shell script in a directory and return an error if it exits non-zero.
///
/// Used by archive/delete operations to run cleanup scripts before the operation.
fn run_script_in_dir(script: &str, cwd: &Path) -> Result<(), String> {
    let output = run_shell_script(script, cwd, SCRIPT_TIMEOUT)?;

    let exit_code = output.status.code().unwrap_or(-1);
    if exit_code != 0 {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Script failed with exit code {exit_code}: {stderr}"
        ));
    }
    Ok(())
}

/// Run a shell script in a given directory and return exit code + output.
///
/// Used to execute setup/run scripts after worktree creation.
/// The script is passed to `sh -c` (Unix) or `cmd /C` (Windows).
pub fn run_setup_script(script: String, cwd: String) -> Result<serde_json::Value, String> {
    let cwd = tuic_core::cli::expand_tilde(&cwd);
    let cwd_path = Path::new(&cwd);
    if !cwd_path.exists() {
        return Err(format!("Working directory does not exist: {cwd}"));
    }

    let output = run_shell_script(&script, cwd_path, SCRIPT_TIMEOUT)?;

    Ok(serde_json::json!({
        "exit_code": output.status.code().unwrap_or(-1),
        "stdout": String::from_utf8_lossy(&output.stdout),
        "stderr": String::from_utf8_lossy(&output.stderr),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::{
        base_branch_of, dirty_worktree_with, setup_test_repo, worktree_with,
    };
    use std::fs;

    use tempfile::TempDir;
    use tuic_test_support::{fail_with_stderr_script, print_file_script, touch_script};

    // Catches: serde Display splits parallel appends into interleaved JSON fragments.
    #[test]
    fn concurrent_rename_journal_records_remain_complete_2475() {
        let fixture = setup_test_repo();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for writer in 0..2 {
                let barrier = &barrier;
                let repo = fixture.path();
                scope.spawn(move || {
                    for record in 0..32 {
                        barrier.wait();
                        record_worktree_rename(
                            repo,
                            &format!("old/{writer}/{record}/quoted\"\nλ"),
                            &format!("new/{writer}/{record}/back\\slash"),
                        )
                        .unwrap();
                    }
                });
            }
        });
        let journal =
            fs::read_to_string(fixture.path().join(".git/tuic-worktree-renames.jsonl")).unwrap();
        let mut actual = std::collections::BTreeSet::new();
        for (index, line) in journal.lines().enumerate() {
            let value: serde_json::Value = serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("journal line {index}: {error}: {line}"));
            assert_eq!(value.as_object().unwrap().len(), 2);
            assert!(
                actual.insert((
                    value["old"].as_str().unwrap().to_owned(),
                    value["new"].as_str().unwrap().to_owned(),
                )),
                "duplicate journal record"
            );
        }
        let expected: std::collections::BTreeSet<_> = (0..2)
            .flat_map(|writer| {
                (0..32).map(move |record| {
                    (
                        format!("old/{writer}/{record}/quoted\"\nλ"),
                        format!("new/{writer}/{record}/back\\slash"),
                    )
                })
            })
            .collect();
        assert_eq!(actual, expected, "lost or altered journal records");
        assert!(journal.ends_with('\n'));
    }

    // Catches: an empty start commit is called merged by no-op/patch heuristics.
    #[test]
    fn empty_start_commit_is_not_merge_evidence_2475() {
        let mut failures = Vec::new();
        for advance_default in [false, true] {
            let (_temp, repo, _) = workspace_fixture();
            let wt = add_worktree(&repo, "fresh-empty");
            git_cmd(&wt)
                .args(["commit", "--allow-empty", "-m", "start agent work"])
                .run()
                .unwrap();
            if advance_default {
                commit_file(&repo, "later.txt", "unrelated default work\n");
            }
            let verdict =
                branch_integration_with_pr(&repo, "fresh-empty", |_, _, _| false).unwrap();
            let lifecycle = inspect_workspace_lifecycle(&repo, "fresh-empty");
            let merged = crate::git::get_merged_branches_impl(&repo).unwrap();
            if verdict.integrated
                || lifecycle.commit_status != WorkspaceCommitStatus::Unmerged
                || merged.iter().any(|branch| branch == "fresh-empty")
            {
                failures.push(format!("advance_default={advance_default}: {verdict:?}; {lifecycle:?}; merged={merged:?}"));
            }
            assert!(wt.exists());
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    // Catches: one unrelated branch aborts the entire merged-branch inventory.
    #[test]
    fn unrelated_history_does_not_abort_merged_branch_inventory_2569() {
        for same_tree in [true, false] {
            let (_temp, repo, _) = workspace_fixture();
            let default = git_cmd(&repo)
                .args(["branch", "--show-current"])
                .run()
                .unwrap()
                .stdout;
            let tree = rev_at(&repo, "HEAD^{tree}").unwrap();
            let root = git_cmd(&repo)
                .args(["commit-tree", &tree, "-m", "unrelated root"])
                .run()
                .unwrap()
                .stdout;
            git_cmd(&repo)
                .args(["branch", "--create-reflog", "unrelated", root.trim()])
                .run()
                .unwrap();
            if !same_tree {
                commit_file(&repo, "default-only.txt", "default content\n");
            }
            let related = add_worktree(&repo, "integrated-related");
            commit_file(&related, "related.txt", "real integrated work\n");
            git_cmd(&repo)
                .args(["merge", "--ff-only", "integrated-related"])
                .run()
                .unwrap();
            // Advance default so the real merged branch is not a same-tip branch.
            commit_file(&repo, "later.txt", "later default work\n");
            let verdict = branch_integration_with_pr(&repo, "unrelated", |_, _, _| false)
                .expect("unrelated history is a valid unmerged branch");
            assert!(!verdict.integrated, "same_tree={same_tree}: {verdict:?}");
            assert_eq!(
                verdict.commit_status,
                WorkspaceCommitStatus::UnrelatedHistory
            );
            let merged = crate::git::get_merged_branches_impl(&repo).unwrap();
            assert!(
                merged.contains(&"integrated-related".to_owned()),
                "{merged:?}"
            );
            assert!(!merged.contains(&"unrelated".to_owned()), "{merged:?}");
            assert_eq!(
                git_cmd(&repo)
                    .args(["branch", "--show-current"])
                    .run()
                    .unwrap()
                    .stdout,
                default
            );
        }
    }

    // Catches: unrelated roots remain generic/unknown, PR refresh fabricates
    // integration, or removing their checkout loses an unarchived branch tip.
    #[test]
    fn unrelated_history_is_explicit_and_preserves_branch_tips_2611() {
        for (same_tree, expire_reflog) in [(true, false), (false, false), (true, true)] {
            let (_temp, repo, _) = workspace_fixture();
            let tree = rev_at(&repo, "HEAD^{tree}").unwrap();
            let root = git_cmd(&repo)
                .args(["commit-tree", &tree, "-m", "independent history"])
                .run()
                .unwrap()
                .stdout;
            git_cmd(&repo)
                .args(["branch", "--create-reflog", "unrelated", root.trim()])
                .run()
                .unwrap();
            if !same_tree {
                commit_file(&repo, "default.txt", "default work\n");
            }
            let wt = repo.parent().unwrap().join("unrelated");
            git_cmd(&repo)
                .args(["worktree", "add", &wt.to_string_lossy(), "unrelated"])
                .run()
                .unwrap();
            if expire_reflog {
                git_cmd(&repo)
                    .args(["reflog", "expire", "--expire=all", "refs/heads/unrelated"])
                    .run()
                    .unwrap();
            }
            let query = branch_integration_with_pr(&repo, "unrelated", |_, _, _| true).unwrap();
            assert_eq!(query.commit_status, WorkspaceCommitStatus::UnrelatedHistory);
            assert!(!query.integrated);
            assert!(query.error.is_none(), "{query:?}");
            let workspace = resolve_removable_workspace(&repo, "unrelated").unwrap();
            for _ in 0..2 {
                let status =
                    inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| true);
                assert_eq!(
                    status.commit_status,
                    WorkspaceCommitStatus::UnrelatedHistory
                );
                assert!(status.error.is_none(), "{status:?}");
            }
            assert_eq!(
                inspect_workspace_lifecycle(&repo, "unrelated").commit_status,
                WorkspaceCommitStatus::UnrelatedHistory
            );
            let error = remove_worktree_by_workspace_id(
                &repo.to_string_lossy(),
                "unrelated",
                true,
                None,
                false,
            )
            .unwrap_err();
            assert!(error.contains("unrelated history"), "{error}");
            assert!(wt.exists());
            assert_eq!(rev_at(&repo, "refs/heads/unrelated").unwrap(), root.trim());
            git_cmd(&repo)
                .args(["worktree", "remove", &wt.to_string_lossy()])
                .run()
                .unwrap();
            assert!(delete_integrated_local_branch(&repo.to_string_lossy(), "unrelated").is_err());
            preserve_archive_tip(&repo, "unrelated", root.trim()).unwrap();
            let deleted =
                delete_integrated_local_branch(&repo.to_string_lossy(), "unrelated").unwrap();
            assert_eq!(deleted.proof, "archived");
            assert!(deleted.archive_ref.is_some());
        }
    }

    // Catches: handling absent merge bases also hides invalid-ref failures.
    #[test]
    fn unrelated_history_handling_preserves_invalid_ref_errors_2569() {
        let (_temp, repo, _) = workspace_fixture();
        assert!(matches!(
            integrated_in_defaults(
                &repo,
                &["HEAD".into()],
                "not-a-ref",
                &mut HeuristicFacts::default()
            ),
            Err(ClassifyError::Failed(_))
        ));
    }

    // Catches: protecting empty-start branches also hides real ancestry/PR proof.
    #[test]
    fn integrated_empty_commit_still_has_positive_merge_evidence_2475() {
        for proof in ["ancestry", "github_pr"] {
            let (_temp, repo, _) = workspace_fixture();
            let wt = add_worktree(&repo, "integrated-empty");
            git_cmd(&wt)
                .args(["commit", "--allow-empty", "-m", "start agent work"])
                .run()
                .unwrap();
            if proof == "ancestry" {
                git_cmd(&repo)
                    .args(["merge", "--ff-only", "integrated-empty"])
                    .run()
                    .unwrap();
            }
            let verdict = branch_integration_with_pr(&repo, "integrated-empty", |_, _, _| {
                proof == "github_pr"
            })
            .unwrap();
            assert!(verdict.integrated, "{proof}: {verdict:?}");
            assert_eq!(verdict.proof.as_deref(), Some(proof));
        }
    }

    // Catches: bare metadata becomes a missing checkout, including through a linked base.
    #[test]
    fn bare_main_entry_has_no_missing_checkout_diagnostic() {
        use crate::git_reads::{CliGitReads, GitReads, GixGitReads};
        let mut failures = Vec::new();
        for bare in [true, false] {
            let root = TempDir::new_in(tuic_test_support::test_temp_root()).unwrap();
            let seed = setup_test_repo();
            let base = if bare {
                let path = root.path().join("metadata.git");
                git_cmd(seed.path())
                    .args([
                        "clone",
                        "--bare",
                        &seed.path().to_string_lossy(),
                        &path.to_string_lossy(),
                    ])
                    .run()
                    .unwrap();
                path
            } else {
                seed.path().to_path_buf()
            };
            let live = root.path().join("live");
            let missing = root.path().join("missing");
            for (branch, path) in [("live", &live), ("missing", &missing)] {
                git_cmd(&base)
                    .args(["worktree", "add", "-b", branch, &path.to_string_lossy()])
                    .run()
                    .unwrap();
            }
            fs::remove_dir_all(&missing).unwrap();
            // Git records a checkout's physical path. `missing` no longer exists, so it cannot be
            // canonicalized itself; canonicalize its parent instead, or a symlinked TMPDIR
            // (macOS `/var` -> `/private/var`, a sandbox's `/tmp/<id>`) reads as a different path.
            let missing_spelling = tuic_core::path_spelling::portable_spelling(
                &root
                    .path()
                    .canonical_path()
                    .unwrap()
                    .join("missing")
                    .to_string_lossy(),
            );
            let live_spelling = tuic_core::path_spelling::portable_spelling(
                &live.canonical_path().unwrap().to_string_lossy(),
            );
            for from in [&base, &live] {
                for (backend, reader) in [
                    ("cli", &CliGitReads as &dyn GitReads),
                    ("gix", &GixGitReads::new() as &dyn GitReads),
                ] {
                    let inventory = reader.worktree_inventory(from, None).unwrap();
                    let valid = inventory.worktree_diagnostics.len() == 1
                        && inventory.worktree_diagnostics[0].path == missing_spelling
                        && inventory.worktree_diagnostics[0].state
                            == WorktreeDiagnosticState::Missing
                        && inventory.worktree_paths.len() == if bare { 1 } else { 2 }
                        && inventory
                            .worktree_paths
                            .get("live")
                            .is_some_and(|row| row.path == live_spelling)
                        && inventory.detached_worktrees.is_empty();
                    if !valid {
                        failures.push(format!(
                            "bare={bare}, from={}, {backend}: {inventory:?}",
                            from.display()
                        ));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    // Catches: sidebar discovery and removal disagree about a Git-created checkout identity.
    #[test]
    fn sidebar_removal_identity_2334_candidate_states() {
        use crate::git_reads::{GitReads, GixGitReads};
        let mut failures = Vec::new();
        for state in [
            "normal",
            "detached",
            "renamed",
            "deleted",
            "other_branch",
            "locked",
            "missing",
            "bare",
            "linked_base",
            "symbolic_branch",
        ] {
            let root = tempfile::tempdir().unwrap();
            let repo = setup_test_repo();
            let mut base = repo.path().to_path_buf();
            if state == "bare" {
                base = root.path().join("bare.git");
                git_cmd(repo.path())
                    .args([
                        "clone",
                        "--bare",
                        &repo.path().to_string_lossy(),
                        &base.to_string_lossy(),
                    ])
                    .run()
                    .unwrap();
            }
            let checkout = root.path().join("different-directory");
            git_cmd(&base)
                .args([
                    "worktree",
                    "add",
                    "-b",
                    "feature",
                    &checkout.to_string_lossy(),
                ])
                .run()
                .unwrap();
            match state {
                "detached" => {
                    git_cmd(&checkout)
                        .args(["checkout", "--detach"])
                        .run()
                        .unwrap();
                }
                "renamed" => {
                    git_cmd(&checkout)
                        .args(["branch", "-m", "renamed"])
                        .run()
                        .unwrap();
                }
                "deleted" => {
                    git_cmd(&base)
                        .args(["update-ref", "-d", "refs/heads/feature"])
                        .run()
                        .unwrap();
                }
                "other_branch" => {
                    git_cmd(&checkout)
                        .args(["checkout", "-b", "other"])
                        .run()
                        .unwrap();
                }
                "locked" => {
                    git_cmd(&base)
                        .args(["worktree", "lock", &checkout.to_string_lossy()])
                        .run()
                        .unwrap();
                }
                "missing" => {
                    fs::remove_dir_all(&checkout).unwrap();
                }
                "linked_base" => {
                    base = checkout.clone();
                }
                "symbolic_branch" => {
                    let target = base_branch_of(&base);
                    git_cmd(&base)
                        .args([
                            "symbolic-ref",
                            "refs/heads/feature",
                            &format!("refs/heads/{target}"),
                        ])
                        .run()
                        .unwrap();
                }
                _ => {}
            }
            let inventory = GixGitReads::new().worktree_inventory(&base, None).unwrap();
            let listed = inventory.worktree_paths.iter().find(|(_, row)| {
                row.path
                    == tuic_core::path_spelling::portable_spelling(
                        &checkout
                            .canonical_path()
                            .unwrap_or(checkout.clone())
                            .to_string_lossy(),
                    )
            });
            if matches!(state, "detached" | "missing") {
                assert!(
                    listed.is_none(),
                    "{state} must not be a selectable workspace"
                );
                if state == "detached" {
                    assert_eq!(inventory.detached_worktrees.len(), 1);
                } else {
                    assert_eq!(inventory.worktree_diagnostics.len(), 1);
                }
            } else {
                let (id, row) =
                    listed.unwrap_or_else(|| panic!("{state}: checkout not listed: {inventory:?}"));
                let resolved = resolve_removable_workspace(&base, id);
                if resolved.as_ref().ok() != Some(row) {
                    failures.push(format!(
                        "{state}: listed id={id}, row={row:?}, removal={resolved:?}"
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    // Catches: a symlinked base selects a different checkout for removal than discovery.
    #[cfg(unix)]
    #[test]
    fn sidebar_removal_identity_2334_symlinked_base() {
        use crate::git_reads::{GitReads, GixGitReads};
        let repo = setup_test_repo();
        let linked = worktree_with(repo.path(), "feature", false);
        let root = tempfile::tempdir().unwrap();
        let alias = root.path().join("repo-link");
        std::os::unix::fs::symlink(repo.path(), &alias).unwrap();
        let inventory = GixGitReads::new().worktree_inventory(&alias, None).unwrap();
        let row = &inventory.worktree_paths["feature"];
        assert_eq!(
            Path::new(&row.path).canonical_path().unwrap(),
            linked.canonical_path().unwrap()
        );
        assert_eq!(
            resolve_removable_workspace(&alias, "feature").unwrap(),
            *row
        );
    }

    // Catches: resolving a symbolic workspace succeeds but branch deletion follows its alias
    // and deletes the main branch instead of just the requested branch ref.
    #[test]
    fn sidebar_removal_identity_2334_symbolic_removal_preserves_target() {
        let repo = setup_test_repo();
        let branch = base_branch_of(repo.path());
        let tip = rev_at(repo.path(), "HEAD").unwrap();
        let checkout = worktree_with(repo.path(), "feature-alias", false);
        git_cmd(repo.path())
            .args([
                "symbolic-ref",
                "refs/heads/feature-alias",
                &format!("refs/heads/{branch}"),
            ])
            .run()
            .unwrap();
        let status = inspect_workspace_lifecycle(repo.path(), "feature-alias");
        assert_eq!(status.dirty_files, Some(0), "{status:?}");
        let outcome = remove_worktree_by_workspace_id(
            &repo.path().to_string_lossy(),
            "feature-alias",
            true,
            None,
            false,
        )
        .unwrap();
        assert_eq!(outcome.branch, "feature-alias");
        assert_eq!(outcome.branch_delete_warning, None);
        assert!(!checkout.exists());
        assert_eq!(
            rev_at(repo.path(), &format!("refs/heads/{branch}")).unwrap(),
            tip
        );
        assert!(
            git_cmd(repo.path())
                .args(["symbolic-ref", "-q", "refs/heads/feature-alias"])
                .run()
                .is_err()
        );
    }

    // Catches: the remote-containment transaction deletes an alias target rather than its workspace ref.
    #[test]
    fn sidebar_removal_identity_2334_remote_symbolic_removal_preserves_target() {
        let repo = setup_test_repo();
        let checkout = worktree_with(repo.path(), "remote-alias", true);
        let tip = rev_at(&checkout, "HEAD").unwrap();
        git_cmd(repo.path())
            .args(["branch", "target", &tip])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args([
                "symbolic-ref",
                "refs/heads/remote-alias",
                "refs/heads/target",
            ])
            .run()
            .unwrap();
        let _origin = add_origin(repo.path());
        git_cmd(repo.path())
            .args(["push", "origin", "target"])
            .run()
            .unwrap();
        let status = inspect_workspace_lifecycle(repo.path(), "remote-alias");
        assert_eq!(
            status.commit_status,
            WorkspaceCommitStatus::PushedUnmerged,
            "{status:?}"
        );
        let outcome = remove_worktree_by_workspace_id(
            &repo.path().to_string_lossy(),
            "remote-alias",
            true,
            None,
            false,
        )
        .unwrap();
        assert_eq!(outcome.branch_delete_warning, None);
        assert!(!checkout.exists());
        assert_eq!(rev_at(repo.path(), "refs/heads/target").unwrap(), tip);
        assert!(
            git_cmd(repo.path())
                .args(["symbolic-ref", "-q", "refs/heads/remote-alias"])
                .run()
                .is_err()
        );
    }

    // Catches: the removal inventory selects a pooled duplicate hidden by sidebar discovery.
    #[test]
    fn sidebar_removal_identity_2334_archived_duplicate_selects_live() {
        use crate::git_reads::{GitReads, GixGitReads};
        let repo = setup_test_repo();
        let root = tempfile::tempdir().unwrap();
        let pool = root.path().join("a/__archived");
        let archived = pool.join("parked");
        let live = root.path().join("z/live");
        git_cmd(repo.path())
            .args([
                "worktree",
                "add",
                "-b",
                "duplicate",
                &archived.to_string_lossy(),
            ])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args([
                "worktree",
                "add",
                "--force",
                &live.to_string_lossy(),
                "duplicate",
            ])
            .run()
            .unwrap();
        let sidebar = GixGitReads::new()
            .worktree_inventory(repo.path(), Some(&pool))
            .unwrap();
        assert_eq!(
            Path::new(&sidebar.worktree_paths["duplicate"].path)
                .canonical_path()
                .unwrap(),
            live.canonical_path().unwrap()
        );
        assert_eq!(
            resolve_removable_workspace(repo.path(), "duplicate").unwrap(),
            sidebar.worktree_paths["duplicate"]
        );
    }

    // Catches: a failed rename journal strands a recycled checkout at an unpublished path.
    #[test]
    fn recycling_journal_failure_restores_the_original_checkout() {
        let repo = setup_test_repo();
        let directory = tempfile::tempdir().unwrap();
        let first = create_workspace_unwarmed(
            directory.path(),
            &recycle_config(repo.path(), "first"),
            None,
        )
        .unwrap();
        finish_worktree(repo.path(), &first.path).unwrap();
        // An unopenable journal deterministically models an append I/O failure.
        std::fs::create_dir(repo.path().join(".git/tuic-worktree-renames.jsonl")).unwrap();
        let result = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "second"),
            None,
            |_| true,
        );
        assert!(result.is_err(), "journal failure must be reported");
        assert!(
            first.path.exists(),
            "failed recycle left the original checkout path missing"
        );
        assert_eq!(
            get_worktree_paths_raw(&repo.path().to_string_lossy()).unwrap()["first"].path,
            tuic_core::path_spelling::portable_spelling(&first.path.to_string_lossy())
        );
        assert!(!directory.path().join("second").exists());
        assert_eq!(
            git_cmd(&first.path)
                .args(["branch", "--show-current"])
                .run()
                .unwrap()
                .stdout
                .trim(),
            "first"
        );
        assert!(rev_at(repo.path(), "refs/heads/second").is_err());
        assert_eq!(
            get_branch_base(&repo.path().to_string_lossy(), "second"),
            None
        );
        assert_eq!(
            std::fs::read_to_string(allocation_marker(repo.path(), &first.path).unwrap()).unwrap(),
            "finished"
        );
    }

    // Catches: a bare Git entry with neither a branch nor detached marker is accepted as an orphan.
    #[test]
    fn orphan_validation_refuses_a_bare_repository_entry() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let bare = repo.parent().unwrap().join("bare.git");
        git_cmd(&repo)
            .args([
                "clone",
                "--bare",
                &repo.to_string_lossy(),
                &bare.to_string_lossy(),
            ])
            .run()
            .unwrap();
        let porcelain = git_cmd(&bare)
            .args(["worktree", "list", "--porcelain"])
            .run()
            .unwrap();
        assert!(
            porcelain.stdout.lines().any(|line| line == "bare"),
            "{}",
            porcelain.stdout
        );
        let error =
            validate_worktree_path(&bare.to_string_lossy(), &bare.to_string_lossy()).unwrap_err();
        assert!(error.contains("not detached"), "{error}");
        git_cmd(&bare)
            .args(["cat-file", "-e", "HEAD"])
            .run()
            .unwrap();
    }

    // Catches: an unreadable allocation marker is treated as absent and the checkout is moved.
    #[test]
    fn archive_refuses_an_allocation_marker_that_is_a_directory() {
        // DEFERRED (2026-10-20) — rollback remove_file failures need a deterministic real filesystem reproducer; this covers the initial read refusal only.
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "marker-directory");
        let marker = allocation_marker(&repo, &path).unwrap();
        assert!(!marker.exists());
        fs::create_dir(&marker).unwrap();
        let error = archive_worktree(&repo, "marker-directory", None).unwrap_err();
        assert!(error.contains("Cannot read allocation marker"), "{error}");
        assert!(path.join(".git").exists());
        assert_eq!(
            get_worktree_paths_raw(&repo.to_string_lossy()).unwrap()["marker-directory"].path,
            tuic_core::path_spelling::portable_spelling(&path.to_string_lossy())
        );
    }

    // Catches: a valid dirty-file confirmation is inverted or force is reinterpreted as non-force.
    #[test]
    fn confirmed_force_removal_discards_only_the_confirmed_dirty_checkout() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "confirmed-dirty");
        fs::write(path.join("untracked.txt"), "confirmed discard\n").unwrap();
        let lifecycle = inspect_workspace_lifecycle(&repo, "confirmed-dirty");
        assert_eq!(lifecycle.dirty_files, Some(1));
        remove_worktree_by_workspace_id_with_missing_confirmation_and_pr(
            &repo.to_string_lossy(),
            "confirmed-dirty",
            false,
            None,
            true,
            false,
            lifecycle.dirty_fingerprint.as_deref(),
            Some(false),
            |_, _, _| false,
        )
        .unwrap();
        assert!(!path.exists());
        assert!(rev_at(&repo, "refs/heads/confirmed-dirty").is_ok());
    }

    // Catches: the final removal boundary accepts a stale fingerprint or refuses an unchanged one.
    #[test]
    fn removal_boundary_rechecks_the_confirmed_fingerprint() {
        for changed in [false, true] {
            let (_temp, repo, _workspaces) = workspace_fixture();
            let path = add_worktree(&repo, "boundary-fingerprint");
            let confirmed = dirty_fingerprint_at(&path).unwrap().0;
            if changed {
                fs::write(path.join("new.txt"), "not confirmed\n").unwrap();
            }
            let worktree = WorktreeInfo {
                name: "boundary-fingerprint".into(),
                path: path.clone(),
                branch: Some("boundary-fingerprint".into()),
                base_repo: repo,
            };
            let result = remove_worktree_internal_with_lock(
                &worktree,
                true,
                false,
                Some(&confirmed),
                Some(false),
            );
            if changed {
                let error = result.unwrap_err();
                assert!(error.contains("changed since confirmation"), "{error}");
                assert_eq!(
                    fs::read_to_string(path.join("new.txt")).unwrap(),
                    "not confirmed\n"
                );
            } else {
                result.unwrap();
                assert!(!path.exists());
            }
        }
    }

    // Catches: generic Git deletion errors are reported as lock/main-worktree errors or cleanup success.
    #[cfg(unix)]
    #[test]
    fn removal_keeps_a_generic_admin_permission_failure_distinct_from_confirmation_errors() {
        // DEFERRED (2026-10-20) — late unregister/delete races and alternate Git error wording remain mutation survivors; do not synthesize stderr to claim coverage.
        use std::os::unix::fs::PermissionsExt;
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "admin-permissions");
        let admin = registered_worktree_admin_dir(&repo, &path)
            .unwrap()
            .unwrap();
        let worktree = WorktreeInfo {
            name: "admin-permissions".into(),
            path: path.clone(),
            branch: Some("admin-permissions".into()),
            base_repo: repo.clone(),
        };
        let original = fs::metadata(&admin).unwrap().permissions();
        fs::set_permissions(&admin, fs::Permissions::from_mode(0o500)).unwrap();
        let result = remove_worktree_internal(&worktree, true);
        fs::set_permissions(&admin, original).unwrap();
        let error = result.unwrap_err();
        assert!(error.starts_with("Git worktree remove failed:"), "{error}");
        assert!(
            admin.exists(),
            "Git failure must not silently prune the registration"
        );
    }

    // Catches: force incorrectly refuses a changed submodule HEAD before preserving its local-only commit.
    #[test]
    fn forced_removal_preserves_a_changed_submodule_head() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let path = add_worktree(&repo, "ignored-submodule-dirt");
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = path.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "only-here.txt", "preserve this commit\n");
        let oid = rev_at(&module, "HEAD").unwrap();
        let status = git_cmd(&path).args(["submodule", "status"]).run().unwrap();
        assert!(status.stdout.starts_with('+'), "{}", status.stdout);
        let worktree = WorktreeInfo {
            name: "ignored-submodule-dirt".into(),
            path: path.clone(),
            branch: Some("ignored-submodule-dirt".into()),
            base_repo: repo.clone(),
        };
        remove_worktree_internal(&worktree, true).unwrap();
        assert!(!path.exists());
        git_cmd(&repo.join("modules/local"))
            .args(["cat-file", "-e", &oid])
            .run()
            .unwrap();
        let refs = git_cmd(&repo.join("modules/local"))
            .args([
                "for-each-ref",
                "--format=%(refname)",
                "--points-at",
                &oid,
                "refs/tuic/preserved",
            ])
            .run()
            .unwrap();
        assert_ne!(refs.stdout.trim(), "");
    }

    // Catches: archive errors leave the sidebar and registry pointing at a moved checkout.
    #[test]
    fn archive_journal_failure_restores_the_original_checkout() {
        let repo = setup_test_repo();
        let directory = tempfile::tempdir().unwrap();
        let first = create_workspace_unwarmed(
            directory.path(),
            &recycle_config(repo.path(), "first"),
            None,
        )
        .unwrap();
        std::fs::create_dir(repo.path().join(".git/tuic-worktree-renames.jsonl")).unwrap();
        let result = archive_worktree(repo.path(), "first", None);
        assert!(result.is_err(), "journal failure must be reported");
        assert!(
            first.path.exists(),
            "failed archive left the original checkout path missing"
        );
        assert_eq!(
            get_worktree_paths_raw(&repo.path().to_string_lossy()).unwrap()["first"].path,
            tuic_core::path_spelling::portable_spelling(&first.path.to_string_lossy())
        );
        assert_eq!(
            std::fs::read_to_string(allocation_marker(repo.path(), &first.path).unwrap()).unwrap(),
            "reserved"
        );
    }

    // Catches: overlapping agent spawns fail merely because another allocation is running.
    #[test]
    fn overlapping_workspace_creates_both_return_distinct_checkouts() {
        let repo = setup_test_repo();
        let directory = tempfile::tempdir().unwrap();
        let first = create_workspace_unwarmed(
            directory.path(),
            &recycle_config(repo.path(), "first"),
            None,
        )
        .unwrap();
        finish_worktree(repo.path(), &first.path).unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let second_config = recycle_config(repo.path(), "second");
        let third_config = recycle_config(repo.path(), "third");
        let directory_path = directory.path();
        std::thread::scope(|scope| {
            let second = scope.spawn(move || {
                create_workspace_recycling(directory_path, &second_config, None, |_| {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    true
                })
            });
            entered_rx.recv().unwrap();
            scope.spawn(move || {
                result_tx
                    .send(create_workspace_recycling(
                        directory_path,
                        &third_config,
                        None,
                        |_| true,
                    ))
                    .unwrap();
            });
            // This budget only releases our coordination gate; expiry never fails the test.
            let early = result_rx.recv_timeout(Duration::from_millis(100));
            release_tx.send(()).unwrap();
            let third = early.unwrap_or_else(|_| result_rx.recv().unwrap());
            let second = second.join().unwrap().unwrap().0;
            let third = third
                .expect("overlapping creation must not fail on the allocation lock")
                .0;
            assert_ne!(second.path, third.path);
            assert!(second.path.exists());
            assert!(third.path.exists());
        });
    }

    // Catches: reservations scan a linked base's private admin dir instead of common registrations.
    #[test]
    fn allocation_registration_2692_reserves_from_normal_bare_and_linked_bases() {
        let root = tempfile::tempdir_in(tuic_test_support::test_temp_root()).unwrap();
        let repo =
            crate::test_fixtures::setup_test_repo_at(tempfile::tempdir_in(root.path()).unwrap());
        let bare = root.path().join("bare.git");
        git_cmd(root.path())
            .args([
                "clone",
                "--bare",
                &repo.path().to_string_lossy(),
                &bare.to_string_lossy(),
            ])
            .run()
            .unwrap();
        let linked = worktree_with(repo.path(), "linked-base", false);
        for (kind, base) in [
            ("normal", repo.path()),
            ("bare", bare.as_path()),
            ("linked", linked.as_path()),
        ] {
            let workspace = create_workspace_unwarmed(
                &root.path().join(kind),
                &recycle_config(base, &format!("task-{kind}")),
                None,
            )
            .unwrap_or_else(|error| panic!("{kind} base: {error}"));
            // Ask the created checkout itself, independently of the registration scanner.
            let admin = PathBuf::from(rev_at(&workspace.path, "--absolute-git-dir").unwrap());
            assert_eq!(
                fs::read_to_string(admin.join("tuic-allocation")).unwrap(),
                "reserved",
                "{kind}"
            );
            finish_worktree(base, &workspace.path).unwrap();
            assert_eq!(
                fs::read_to_string(admin.join("tuic-allocation")).unwrap(),
                "finished",
                "{kind}"
            );
        }
    }

    // Catches: common-dir discovery accepts a checkout owned by another repository or no repository.
    #[test]
    fn allocation_registration_2692_rejects_foreign_and_unregistered_checkouts() {
        let root = tempfile::tempdir_in(tuic_test_support::test_temp_root()).unwrap();
        let repo =
            crate::test_fixtures::setup_test_repo_at(tempfile::tempdir_in(root.path()).unwrap());
        let foreign_repo =
            crate::test_fixtures::setup_test_repo_at(tempfile::tempdir_in(root.path()).unwrap());
        let linked = worktree_with(repo.path(), "linked-base", false);
        let foreign = worktree_with(foreign_repo.path(), "foreign", false);
        let unregistered = root.path().join("unregistered");
        fs::create_dir(&unregistered).unwrap();
        for base in [repo.path(), linked.as_path()] {
            for checkout in [&foreign, &unregistered] {
                assert_eq!(
                    reserve_worktree(base, checkout).unwrap_err(),
                    "Cannot reserve an unregistered checkout"
                );
            }
        }
        let foreign_admin = PathBuf::from(rev_at(&foreign, "--absolute-git-dir").unwrap());
        assert!(!foreign_admin.join("tuic-allocation").exists());
        assert!(fs::read_dir(&unregistered).unwrap().next().is_none());
    }

    fn recycle_config(repo: &Path, branch: &str) -> WorktreeConfig {
        WorktreeConfig {
            task_name: branch.into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some(branch.into()),
            create_branch: true,
        }
    }

    // Catches: a fresh ancestor branch recycled before its caller starts a session.
    #[test]
    fn recycling_reserved_fresh_ancestor_is_not_finished() {
        let repo = setup_test_repo();
        let directory = tempfile::tempdir().unwrap();
        let tip = rev_at(repo.path(), "HEAD").unwrap();
        let (first, _) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "first"),
            Some(&tip),
            |_| true,
        )
        .unwrap();
        let (second, reused) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "second"),
            Some(&tip),
            |_| true,
        )
        .unwrap();
        assert!(reused.is_none());
        assert!(first.path.exists());
        assert_ne!(first.path, second.path);
        assert_eq!(
            std::fs::read_to_string(allocation_marker(repo.path(), &first.path).unwrap()).unwrap(),
            "reserved"
        );
    }

    // Catches: an unmerged branch parked in __archived keeps the branch checked out,
    // so a new worktree for it fails with git 128 "already used by worktree".
    #[test]
    fn unmerged_branch_archived_slot_is_reused_for_its_branch() {
        for create_branch in [true, false] {
            let repo = setup_test_repo();
            let directory = tempfile::tempdir().unwrap();
            let mut config = recycle_config(repo.path(), "feat-parked");
            let (first, _) =
                create_workspace_recycling(directory.path(), &config, None, |_| true).unwrap();
            std::fs::write(first.path.join("work"), "keep").unwrap();
            git_cmd(&first.path).args(["add", "work"]).run().unwrap();
            git_cmd(&first.path)
                .args(["commit", "-m", "work"])
                .run()
                .unwrap();
            let tip = rev_at(&first.path, "HEAD").unwrap();
            let archived =
                PathBuf::from(archive_worktree(repo.path(), &first.workspace_id, None).unwrap());
            assert!(is_archived_checkout(&archived));

            config.create_branch = create_branch;
            let (again, old) =
                create_workspace_recycling(directory.path(), &config, None, |_| true).unwrap();

            assert!(old.is_none());
            assert_eq!(again.branch, "feat-parked");
            assert!(!is_archived_checkout(&again.path));
            assert!(!archived.exists(), "the archive slot moved out");
            assert_eq!(rev_at(&again.path, "HEAD").unwrap(), tip);
            assert_eq!(
                get_worktree_paths_raw(&config.base_repo)
                    .unwrap()
                    .get(&again.workspace_id)
                    .map(|workspace| workspace.path.clone()),
                // Git prints `C:/…` on Windows; the checkout path is `C:\…`.
                Some(tuic_core::path_spelling::portable_spelling(
                    &again.path.to_string_lossy()
                ))
            );
            assert_eq!(
                std::fs::read_to_string(allocation_marker(repo.path(), &again.path).unwrap())
                    .unwrap(),
                "reserved"
            );
        }
    }

    // Catches: archiving a branch with commits beyond the default branch leaves no
    // record of why, and a merged branch wrongly gets an unmerged reason.
    #[test]
    fn archive_record_says_why_when_branch_has_unmerged_commits() {
        let repo = setup_test_repo();
        let directory = tempfile::tempdir().unwrap();
        let record_of = |archived: &Path| -> serde_json::Value {
            let admin = registered_worktree_admin_dir(repo.path(), archived)
                .unwrap()
                .unwrap();
            serde_json::from_slice(&std::fs::read(admin.join("tuic-archive.json")).unwrap())
                .unwrap()
        };
        let (merged, _) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "feat-merged"),
            None,
            |_| true,
        )
        .unwrap();
        let archived =
            PathBuf::from(archive_worktree(repo.path(), &merged.workspace_id, None).unwrap());
        assert!(record_of(&archived).get("reason").is_none());

        let (parked, _) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "feat-unmerged"),
            None,
            |_| true,
        )
        .unwrap();
        for name in ["one", "two"] {
            std::fs::write(parked.path.join(name), name).unwrap();
            git_cmd(&parked.path).args(["add", name]).run().unwrap();
            git_cmd(&parked.path)
                .args(["commit", "-m", name])
                .run()
                .unwrap();
        }
        let archived =
            PathBuf::from(archive_worktree(repo.path(), &parked.workspace_id, None).unwrap());
        let record = record_of(&archived);
        assert_eq!(record["reason"], "recycled with unmerged commits");
        assert_eq!(record["unmerged_commits"], 2);
        assert_eq!(record["branch"], "feat-unmerged");
    }

    // Catches: dirty, unmerged, locked or live finished worktrees recycled despite safety evidence.
    #[test]
    fn recycling_dirty_unmerged_locked_or_live_checkout_is_never_selected() {
        for scenario in ["dirty", "unmerged", "locked", "live"] {
            let repo = setup_test_repo();
            let directory = tempfile::tempdir().unwrap();
            let (first, _) = create_workspace_recycling(
                directory.path(),
                &recycle_config(repo.path(), "first"),
                None,
                |_| true,
            )
            .unwrap();
            finish_worktree(repo.path(), &first.path).unwrap();
            match scenario {
                "dirty" => std::fs::write(first.path.join("scratch"), "keep").unwrap(),
                "unmerged" => {
                    std::fs::write(first.path.join("work"), "keep").unwrap();
                    git_cmd(&first.path).args(["add", "work"]).run().unwrap();
                    git_cmd(&first.path)
                        .args(["commit", "-m", "work"])
                        .run()
                        .unwrap();
                }
                "locked" => {
                    git_cmd(repo.path())
                        .args(["worktree", "lock", &first.path.to_string_lossy()])
                        .run()
                        .unwrap();
                }
                _ => {}
            }
            let (_, reused) = create_workspace_recycling(
                directory.path(),
                &recycle_config(repo.path(), "second"),
                None,
                |_| scenario != "live",
            )
            .unwrap();
            assert!(reused.is_none(), "{scenario}");
            assert!(first.path.exists(), "{scenario}");
        }
    }

    // Catches: stale Git paths after rename, discarded ignored artifacts, or double allocation of a recycled checkout.
    #[test]
    fn recycling_finished_checkout_keeps_artifacts_and_removes_stale_paths() {
        let repo = setup_test_repo();
        std::fs::write(repo.path().join(".gitignore"), "cache/\n").unwrap();
        git_cmd(repo.path())
            .args(["add", ".gitignore"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["commit", "-m", "ignore cache"])
            .run()
            .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let (first, _) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "first"),
            None,
            |_| true,
        )
        .unwrap();
        std::fs::create_dir(first.path.join("cache")).unwrap();
        std::fs::write(first.path.join("cache/artifact"), "retained").unwrap();
        let archived = archive_worktree(repo.path(), "first", None).unwrap();
        let (second, reused) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "second"),
            None,
            |_| true,
        )
        .unwrap();
        assert_eq!(
            reused.unwrap().path,
            tuic_core::path_spelling::portable_spelling(&archived)
        );
        assert!(!first.path.exists());
        assert!(!Path::new(&archived).exists());
        assert_eq!(
            std::fs::read_to_string(second.path.join("cache/artifact")).unwrap(),
            "retained"
        );
        let paths = get_worktree_paths_raw(&repo.path().to_string_lossy()).unwrap();
        assert!(!paths.contains_key("first"));
        assert_eq!(
            paths["second"].path,
            tuic_core::path_spelling::portable_spelling(&second.path.to_string_lossy())
        );
        assert_eq!(
            rev_at(&second.path, "HEAD").unwrap(),
            rev_at(repo.path(), "HEAD").unwrap()
        );
        let (_, reused_again) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "third"),
            None,
            |_| true,
        )
        .unwrap();
        assert!(reused_again.is_none());
    }

    // Catches: an unattended archive removes a newly allocated checkout before its agent starts.
    #[test]
    fn automatic_archive_waits_for_allocation_age_but_explicit_archive_does_not() {
        let repo = setup_test_repo();
        let directory = tempfile::tempdir().unwrap();
        let (first, _) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "first"),
            None,
            |_| true,
        )
        .unwrap();
        assert!(archive_worktree_automatic(repo.path(), "first", None, |_| Ok(())).is_err());
        assert!(first.path.exists());
        archive_worktree(repo.path(), "first", None).unwrap();

        let (second, reused) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "second"),
            None,
            |_| true,
        )
        .unwrap();
        assert!(reused.is_some());
        assert!(archive_worktree_automatic(repo.path(), "second", None, |_| Ok(())).is_err());
        assert!(second.path.exists());

        let marker = allocation_marker(repo.path(), &second.path).unwrap();
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(marker)
            .unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(301);
        file.set_times(std::fs::FileTimes::new().set_modified(old))
            .unwrap();
        // Windows refuses to replace a file another handle still has open.
        drop(file);
        let archived = archive_worktree_automatic(repo.path(), "second", None, |_| Ok(())).unwrap();
        assert!(Path::new(&archived).exists());
        assert!(!second.path.exists());
    }

    // Catches: an automatic archive that read the allocation age before a concurrent
    // reallocation finished, removing the checkout its new agent was about to use.
    #[test]
    fn automatic_archive_waiting_on_a_reallocation_sees_the_fresh_marker() {
        let repo = setup_test_repo();
        let directory = tempfile::tempdir().unwrap();
        let (workspace, _) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "shared"),
            None,
            |_| true,
        )
        .unwrap();
        let marker = allocation_marker(repo.path(), &workspace.path).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(301);
        let age = |when| {
            std::fs::OpenOptions::new()
                .write(true)
                .open(&marker)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(when))
                .unwrap()
        };
        age(old);

        let lock = allocation_guard(repo.path()).unwrap();
        let base = repo.path().to_path_buf();
        let archive = std::thread::spawn(move || {
            archive_worktree_automatic(&base, "shared", None, |_| Ok(()))
        });
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(
            !archive.is_finished(),
            "archive must wait for the allocation lock"
        );
        reserve_worktree(repo.path(), &workspace.path).unwrap();
        drop(lock);

        let error = archive.join().unwrap().unwrap_err();
        assert!(error.contains("five minutes"), "{error}");
        assert!(workspace.path.exists());
    }

    // Catches: recycle creates the branch from a SHA, so the reflog says "Created from <sha>"
    // and the classifier reads the fresh branch as Merged and the auto-archive sweep drops it.
    #[test]
    fn recycled_branch_at_default_tip_is_in_sync() {
        let repo = setup_test_repo();
        let directory = tempfile::tempdir().unwrap();
        let (first, _) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "first"),
            None,
            |_| true,
        )
        .unwrap();
        finish_worktree(repo.path(), &first.path).unwrap();
        archive_worktree(repo.path(), "first", None).unwrap();
        let (second, reused) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "second"),
            None,
            |_| true,
        )
        .unwrap();
        assert!(reused.is_some(), "slot was not recycled");
        let proof = branch_integration_with_pr(repo.path(), "second", |_, _, _| false).unwrap();
        assert_eq!(proof.commit_status, WorkspaceCommitStatus::InSync);
        assert!(!proof.integrated);
        assert!(second.path.exists());
    }

    // Catches: recycling switches the slot with `switch -c` and leaves the integrated old
    // branch behind (merged branches pile up), or deletes a branch the recycle still needs.
    #[test]
    fn recycling_deletes_the_old_branch_only_when_proven_integrated() {
        // (how the work reaches the default branch, empty for never; base_ref; old branch survives)
        let cases: [(&[&str], Option<&str>, bool); 4] = [
            (&["merge", "--no-ff", "--no-edit", "first"], None, false),
            (&["cherry-pick", "first"], None, false),
            (
                &["merge", "--no-ff", "--no-edit", "first"],
                Some("first"),
                true,
            ),
            (&[], None, true),
        ];
        for (integrate, base_ref, kept) in cases {
            let repo = setup_test_repo();
            let directory = tempfile::tempdir().unwrap();
            let (first, _) = create_workspace_recycling(
                directory.path(),
                &recycle_config(repo.path(), "first"),
                None,
                |_| true,
            )
            .unwrap();
            std::fs::write(first.path.join("work"), "done").unwrap();
            git_cmd(&first.path).args(["add", "work"]).run().unwrap();
            git_cmd(&first.path)
                .args(["commit", "-m", "work"])
                .run()
                .unwrap();
            let tip = rev_at(&first.path, "HEAD").unwrap();
            if !integrate.is_empty() {
                git_cmd(repo.path()).args(integrate).run().unwrap();
            }
            finish_worktree(repo.path(), &first.path).unwrap();
            let (_, reused) = create_workspace_recycling(
                directory.path(),
                &recycle_config(repo.path(), "second"),
                base_ref,
                |_| true,
            )
            .unwrap();
            assert_eq!(reused.is_some(), !integrate.is_empty(), "{integrate:?}");
            assert_eq!(
                rev_at(repo.path(), "refs/heads/first").ok(),
                kept.then(|| tip.clone()),
                "{integrate:?} base={base_ref:?}"
            );
        }
    }

    /// Recycle an integrated, finished checkout while the repository HEAD has moved on.
    /// Returns (repo HEAD, old checkout HEAD, new branch tip, recorded branch base).
    fn recycle_after_repo_head_advances(
        base_ref: Option<&str>,
    ) -> (String, String, String, Option<String>) {
        let repo = setup_test_repo();
        let directory = tempfile::tempdir().unwrap();
        let (first, _) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "first"),
            None,
            |_| true,
        )
        .unwrap();
        finish_worktree(repo.path(), &first.path).unwrap();
        let old_head = rev_at(&first.path, "HEAD").unwrap();
        std::fs::write(repo.path().join("advance"), "x").unwrap();
        git_cmd(repo.path()).args(["add", "advance"]).run().unwrap();
        git_cmd(repo.path())
            .args(["commit", "-m", "advance"])
            .run()
            .unwrap();
        let repo_head = rev_at(repo.path(), "HEAD").unwrap();
        let (second, reused) = create_workspace_recycling(
            directory.path(),
            &recycle_config(repo.path(), "second"),
            base_ref,
            |_| true,
        )
        .unwrap();
        assert!(reused.is_some(), "the finished checkout must be recycled");
        let recorded = get_branch_base(&repo.path().to_string_lossy(), "second");
        (
            repo_head,
            old_head,
            rev_at(&second.path, "HEAD").unwrap(),
            recorded,
        )
    }

    // Catches: recycled create bases the new branch on the recycled checkout's HEAD instead of the repository HEAD.
    #[test]
    fn recycling_without_base_ref_branches_from_repository_head() {
        let (repo_head, old_head, tip, recorded) = recycle_after_repo_head_advances(None);
        assert_ne!(repo_head, old_head);
        assert_eq!(tip, repo_head);
        // The non-recycled path records no base when none was given.
        assert_eq!(recorded, None);
    }

    // Catches: the default-start fix overriding an explicit base_ref.
    #[test]
    fn recycling_with_base_ref_still_branches_from_it() {
        let (repo_head, old_head, tip, recorded) = recycle_after_repo_head_advances(Some("first"));
        assert_ne!(repo_head, old_head);
        assert_eq!(tip, old_head);
        assert_eq!(recorded.as_deref(), Some("first"));
    }

    // Catches: a relative base_ref resolved inside the recycled checkout (invalid there) instead of the base repo.
    #[test]
    fn recycling_relative_base_ref_resolves_in_the_base_repository() {
        let (repo_head, old_head, tip, recorded) = recycle_after_repo_head_advances(Some("HEAD~1"));
        assert_ne!(repo_head, old_head);
        assert_eq!(tip, old_head);
        assert_eq!(recorded.as_deref(), Some("HEAD~1"));
    }

    // Catches: cmd dropping an oversized duplicated PATH and losing Git lookup.
    #[test]
    fn windows_hook_path_keeps_git_first_and_bounds_long_duplicate_paths() {
        let git = r"C:\Program Files\Git\cmd";
        let repeated = r"c:/program files/git/cmd/;C:\Windows\System32";
        let path = format!("{git};{}", vec![repeated; 400].join(";"));
        assert!(path.encode_utf16().count() > 8191);
        assert_eq!(
            windows_hook_path(&path),
            format!(r"{git};C:\Windows\System32")
        );
    }

    // Catches: deduplication changing precedence or dropping distinct tool dirs.
    #[test]
    fn windows_hook_path_preserves_unique_directory_order() {
        assert_eq!(
            windows_hook_path(r"C:/Git/cmd;C:/Tools;D:\Tools;c:\TOOLS\"),
            r"C:\Git\cmd;C:\Tools;D:\Tools"
        );
    }

    // Catches: a long unique PATH exceeding cmd's limit or cutting a UTF-16 path.
    #[test]
    fn windows_hook_path_bounds_unique_entries_without_splitting_directories() {
        let first = format!(r"C:\{}", "界".repeat(8187));
        let path = format!(r"{first};D:\🦀;E:\Tools");
        assert_eq!(windows_hook_path(&path), first);
        assert!(windows_hook_path(&path).encode_utf16().count() <= 8191);
    }

    // Catches: lossy-name recovery deleting another branch's dirty or clean registered checkout.
    #[test]
    fn stale_recovery_preserves_registered_name_collisions_and_detached_head() {
        for (first, second, dirty) in [("feat/x", "feat-x", true), ("Feat.X", "feat-x", false)] {
            let repo = setup_test_repo();
            let dir = repo.path().join("worktrees");
            let mut config = WorktreeConfig {
                task_name: first.to_owned(),
                base_repo: repo.path().to_string_lossy().into_owned(),
                branch: Some(first.to_owned()),
                create_branch: true,
            };
            let original =
                create_worktree_with_stale_recovery(&dir, &config, None).expect("first worktree");
            if dirty {
                fs::write(original.path.join("uncommitted.txt"), "keep me").expect("write");
            }
            config.task_name = second.to_owned();
            config.branch = Some(second.to_owned());
            assert!(
                create_worktree_with_stale_recovery(&dir, &config, None).is_err(),
                "{first} collides with {second}"
            );
            assert_eq!(
                crate::git::read_branch_from_head(&original.path).as_deref(),
                Some(first)
            );
            if dirty {
                assert_eq!(
                    fs::read_to_string(original.path.join("uncommitted.txt")).expect("preserved"),
                    "keep me"
                );
            }
            git_cmd(&original.path)
                .args(["checkout", "--detach"])
                .run()
                .expect("detach");
            create_worktree_with_stale_recovery(&dir, &config, None)
                .expect("detached checkout preserved");
            assert!(original.path.join(".git").is_file());
            assert!(crate::git::read_branch_from_head(&original.path).is_none());
            assert!(cleanup_stale_worktree_dir(&config.base_repo, &original.path).is_err());
        }
    }

    // Catches: mistaking a non-Git orphan directory for an existing detached checkout.
    #[test]
    fn stale_recovery_recreates_plain_orphan_directory() {
        let repo = setup_test_repo();
        let dir = repo.path().join("worktrees");
        let orphan = dir.join("orphan");
        fs::create_dir_all(&orphan).expect("orphan dir");
        let config = WorktreeConfig {
            task_name: "orphan".to_owned(),
            base_repo: repo.path().to_string_lossy().into_owned(),
            branch: Some("orphan".to_owned()),
            create_branch: true,
        };
        let recovered =
            create_worktree_with_stale_recovery(&dir, &config, None).expect("recover orphan");
        assert!(recovered.path.join(".git").is_file());
        assert_eq!(
            crate::git::read_branch_from_head(&recovered.path).as_deref(),
            Some("orphan")
        );
    }

    // Catches: recovery replacing a non-stale Git error with a cleanup error.
    #[test]
    fn non_stale_creation_failure_preserves_git_error_1437() {
        let repo = setup_test_repo();
        assert!(
            repo.path().canonical_path().unwrap().starts_with(
                tuic_test_support::test_temp_root()
                    .canonical_path()
                    .unwrap()
            )
        );
        let config = WorktreeConfig {
            task_name: "invalid-base".into(),
            base_repo: repo.path().to_string_lossy().into_owned(),
            branch: Some("invalid-base".into()),
            create_branch: true,
        };
        let error = create_worktree_with_stale_recovery(
            &repo.path().join("worktrees"),
            &config,
            Some("missing-ref-1437"),
        )
        .unwrap_err();
        assert!(error.contains("missing-ref-1437"), "{error}");
        assert!(!error.contains("cleanup"), "{error}");
        assert!(!repo.path().join("worktrees/invalid-base").exists());
    }

    // Catches: stale cleanup returning success without deleting the orphan's contents.
    #[test]
    fn stale_cleanup_removes_directory_and_contents_1437() {
        let repo = setup_test_repo();
        assert!(
            repo.path().canonical_path().unwrap().starts_with(
                tuic_test_support::test_temp_root()
                    .canonical_path()
                    .unwrap()
            )
        );
        let stale = repo.path().join("stale/nested");
        fs::create_dir_all(&stale).unwrap();
        fs::write(stale.join("old.txt"), "stale artifact").unwrap();
        let stale = stale.parent().unwrap();
        cleanup_stale_worktree_dir(&repo.path().to_string_lossy(), stale).unwrap();
        assert!(!stale.exists());
    }

    // Catches: a zero unpushed-commit count being reported as outstanding submodule work.
    #[test]
    fn clean_submodule_has_no_unpushed_commits_1437() {
        let (_temp, repo, _) = workspace_fixture();
        assert!(
            repo.as_path().canonical_path().unwrap().starts_with(
                tuic_test_support::test_temp_root()
                    .canonical_path()
                    .unwrap()
            )
        );
        add_populated_submodule(&repo);
        let path = add_worktree(&repo, "zero-unpushed");
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let status = inspect_workspace_lifecycle(&repo, "zero-unpushed");
        assert_eq!(status.removal_safety, WorkspaceRemovalSafety::Safe);
        assert!(status.submodule_unpushed_commits.is_empty(), "{status:?}");
    }

    // Catches: an unsafe module name OR checkout path being accepted when the other is valid.
    // This admin-path confinement invariant has no observable alternate public result:
    // git submodule status itself rejects malformed declarations before removal reaches it.
    #[test]
    fn unsafe_submodule_declarations_cannot_escape_admin_root_1437() {
        let repo = setup_test_repo();
        assert!(
            repo.path().canonical_path().unwrap().starts_with(
                tuic_test_support::test_temp_root()
                    .canonical_path()
                    .unwrap()
            )
        );
        let admin = repo.path().join(".git");
        for (name, path) in [("../outside", "module"), ("module", "../outside")] {
            git_cmd(repo.path())
                .args([
                    "config",
                    "--file",
                    ".gitmodules",
                    &format!("submodule.{name}.path"),
                    path,
                ])
                .run()
                .unwrap();
            assert!(submodule_admin_dir_at(repo.path(), &admin, Path::new(path)).is_err());
            fs::remove_file(repo.path().join(".gitmodules")).unwrap();
        }
    }

    #[test]
    fn empty_task_name_never_targets_the_worktrees_root() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");
        let linked = worktrees_dir.join("keep-me");
        std::fs::create_dir_all(&linked).unwrap();
        std::fs::write(linked.join("work.txt"), "unsaved").unwrap();

        for (task_name, branch) in [("", None), ("", Some("")), ("///", None)] {
            let config = WorktreeConfig {
                task_name: task_name.to_string(),
                base_repo: repo.path().to_string_lossy().to_string(),
                branch: branch.map(str::to_string),
                create_branch: true,
            };
            let err = create_worktree_with_stale_recovery(&worktrees_dir, &config, None)
                .expect_err("empty name must be rejected");
            assert!(!err.starts_with(STALE_DIR_PREFIX), "{err}");
            assert!(
                linked.join("work.txt").exists(),
                "checkout deleted for {task_name:?}"
            );
        }
    }

    #[test]
    fn force_delete_of_a_symbolic_branch_ref_keeps_its_target() {
        let repo = setup_test_repo();
        let main = git_cmd(repo.path())
            .args(["symbolic-ref", "--short", "HEAD"])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_string();
        git_cmd(repo.path())
            .args(["checkout", "-q", "--detach"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args([
                "symbolic-ref",
                "refs/heads/alias",
                &format!("refs/heads/{main}"),
            ])
            .run()
            .unwrap();

        let _ = delete_local_branch_with_archive(repo.path(), "alias");

        git_cmd(repo.path())
            .args(["rev-parse", "--verify", &format!("refs/heads/{main}")])
            .run()
            .expect("target branch must survive deleting the alias");
    }

    #[test]
    fn test_sanitize_name() {
        assert_eq!(sanitize_name("my-task"), "my-task");
        assert_eq!(sanitize_name("My Task Name"), "my-task-name");
        assert_eq!(sanitize_name("task/with/slashes"), "task-with-slashes");
        assert_eq!(
            sanitize_name("task_with_underscores"),
            "task_with_underscores"
        );
        assert_eq!(sanitize_name("UPPERCASE"), "uppercase");
        assert_eq!(sanitize_name("special!@#chars"), "special---chars");
    }

    #[test]
    fn test_create_worktree() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "test-task".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: None,
            create_branch: false,
        };

        let result = create_worktree_internal(&worktrees_dir, &config, None);
        assert!(result.is_ok(), "Failed to create worktree: {:?}", result);

        let worktree = result.unwrap();
        assert_eq!(worktree.name, "test-task");
        assert!(worktree.path.exists(), "Worktree path should exist");
    }

    #[test]
    fn test_create_worktree_with_new_branch() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "feature-branch-task".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("feature/new-feature".to_string()),
            create_branch: true,
        };

        let result = create_worktree_internal(&worktrees_dir, &config, None);
        assert!(
            result.is_ok(),
            "Failed to create worktree with branch: {:?}",
            result
        );

        let worktree = result.unwrap();
        assert_eq!(worktree.branch, Some("feature/new-feature".to_string()));
    }

    /// Regression (story 120-797d): a branch/ref beginning with `-` — e.g. an
    /// attacker-chosen PR head_ref like `--upload-pack=...` — must reach
    /// `git worktree add` as DATA, never be parsed as a git OPTION. The `--`
    /// end-of-options guard turns an injection attempt into a plain
    /// "invalid reference" failure instead of "unknown option".
    #[test]
    fn test_create_worktree_dash_ref_treated_as_data() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "dash-ref-task".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            // Checkout of an existing ref (create_branch = false) whose name looks
            // like a git option — the classic argument-injection payload.
            branch: Some("--upload-pack=touch /tmp/pwned".to_string()),
            create_branch: false,
        };

        let result = create_worktree_internal(&worktrees_dir, &config, None);
        let err = result.expect_err("worktree add on a nonexistent dash-ref must fail");

        // Without `--`, git parses it as an option ("unknown option"/"unknown switch").
        // With the guard, git resolves it as a ref and fails "invalid reference".
        assert!(
            !err.contains("unknown option") && !err.contains("unknown switch"),
            "dash-prefixed ref was parsed as a git OPTION, not data: {err}"
        );
        assert!(
            err.contains("invalid reference"),
            "expected git to reject the ref as data (invalid reference), got: {err}"
        );
    }

    #[test]
    fn test_create_worktree_idempotent() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "idempotent-task".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: None,
            create_branch: false,
        };

        // Create twice - should not fail
        let result1 = create_worktree_internal(&worktrees_dir, &config, None);
        assert!(result1.is_ok());

        let result2 = create_worktree_internal(&worktrees_dir, &config, None);
        assert!(result2.is_ok(), "Second create should succeed (idempotent)");

        // Both should return same path
        assert_eq!(result1.unwrap().path, result2.unwrap().path);
    }

    #[test]
    fn test_create_worktree_stale_dir_returns_stale_error() {
        // Scenario: directory exists but is checked out on a DIFFERENT branch
        // than the one requested → create_worktree_internal must return STALE_DIR error.
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        // Create branch-a worktree first
        let config_a = WorktreeConfig {
            task_name: "shared-name".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("branch-a".to_string()),
            create_branch: true,
        };
        create_worktree_internal(&worktrees_dir, &config_a, None)
            .expect("Failed to create branch-a worktree");

        // Now attempt to create at same path but with branch-b → should be STALE_DIR
        let config_b = WorktreeConfig {
            task_name: "shared-name".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("branch-b".to_string()),
            create_branch: true,
        };
        let result = create_worktree_internal(&worktrees_dir, &config_b, None);

        assert!(result.is_err(), "expected STALE_DIR error, got Ok");
        let err = result.unwrap_err();
        assert!(
            err.starts_with("STALE_DIR:"),
            "expected STALE_DIR prefix, got: {err}"
        );
        assert!(
            err.contains("branch-a"),
            "expected actual branch 'branch-a' in error: {err}"
        );
        assert!(
            err.contains("branch-b"),
            "expected expected branch 'branch-b' in error: {err}"
        );
    }

    #[test]
    fn test_create_worktree_same_branch_is_idempotent() {
        // Scenario: directory exists with the SAME branch → should succeed (idempotent)
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "same-task".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("feature/x".to_string()),
            create_branch: true,
        };
        let first = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("First create should succeed");

        // Second call with same branch should succeed and return same path with actual branch
        let second = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Second create should succeed (idempotent same-branch)");

        assert_eq!(first.path, second.path);
        assert_eq!(second.branch, Some("feature/x".to_string()));
    }

    #[test]
    fn test_classify_worktree_add_failure() {
        // Branch collision must win over the broad "already exists" substring.
        assert_eq!(
            classify_worktree_add_failure("fatal: a branch named 'feature/x' already exists"),
            WorktreeAddFailure::BranchExists
        );
        // Path already exists.
        assert_eq!(
            classify_worktree_add_failure("fatal: '/tmp/wt/foo' already exists"),
            WorktreeAddFailure::PathExists
        );
        // Already checked out by another worktree.
        assert_eq!(
            classify_worktree_add_failure(
                "fatal: 'feature/x' is already checked out at '/tmp/wt/foo'"
            ),
            WorktreeAddFailure::PathExists
        );
        // Already used by worktree.
        assert_eq!(
            classify_worktree_add_failure(
                "fatal: '/tmp/wt/foo' is already used by worktree at '/tmp/wt/bar'"
            ),
            WorktreeAddFailure::PathExists
        );
        // Unrelated failure.
        assert_eq!(
            classify_worktree_add_failure("fatal: invalid reference: nope"),
            WorktreeAddFailure::Other
        );
    }

    #[test]
    fn test_create_worktree_orphan_branch_no_worktree_recovers() {
        // The confirmed bug: a branch exists but has NO linked worktree (left over
        // after worktree_remove with delete_branch=false). A fresh create for that
        // branch hits "a branch named 'X' already exists". The fix must NOT swallow
        // this as a phantom Ok — it must either produce a REAL worktree or Err,
        // but never return Ok with a non-existent path.
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        // 1. Create branch B with a worktree.
        let config = WorktreeConfig {
            task_name: "orphan-task".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("orphan-branch".to_string()),
            create_branch: true,
        };
        let wt = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("First create should succeed");

        // 2. Remove the worktree but PRESERVE the branch (delete_branch=false path).
        remove_worktree_internal(&wt, true).expect("remove should succeed");
        assert!(
            !wt.path.exists(),
            "worktree dir should be gone after removal"
        );
        // Branch still exists (we never deleted it).

        // 3. Create again for the same branch → `-b` fails "branch already exists".
        let result = create_worktree_internal(&worktrees_dir, &config, None);

        // Invariant: never Ok with a missing path.
        match result {
            Ok(info) => {
                assert!(
                    info.path.exists(),
                    "create returned Ok but worktree path does not exist: {}",
                    info.path.display()
                );
                // It must be a REAL linked worktree checked out on the branch.
                assert_eq!(
                    crate::git::read_branch_from_head(&info.path).as_deref(),
                    Some("orphan-branch"),
                    "recovered worktree should be on the existing branch"
                );
            }
            Err(e) => {
                // Failing loud is acceptable; silently-Ok-with-no-dir is not.
                assert!(!e.is_empty(), "error must carry git stderr context");
            }
        }
    }

    #[test]
    fn test_create_worktree_detached_head_is_not_stale() {
        // Scenario: worktree exists for `feature/x` but its HEAD is detached
        // (mid-rebase, bisect, or `git checkout <sha>`). A subsequent
        // create_worktree_internal call with the same branch must NOT return
        // STALE_DIR and destroy the in-progress work.
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "agent-task".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("feature/x".to_string()),
            create_branch: true,
        };
        let wt = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");

        // Detach HEAD inside the worktree (simulates rebase/bisect)
        git_cmd(&wt.path)
            .args(["checkout", "--detach"])
            .run()
            .expect("detach failed");

        let result = create_worktree_internal(&worktrees_dir, &config, None);
        assert!(
            result.is_ok(),
            "Detached HEAD must not trigger STALE_DIR: {result:?}"
        );
        let returned = result.unwrap();
        assert_eq!(returned.path, wt.path);
        // Detached HEAD is NOT stale; branch field falls back to the logical
        // owner (config.branch) so the JS layer's `string`-typed contract holds
        // even when the worktree's HEAD is transiently detached.
        assert_eq!(
            returned.branch,
            Some("feature/x".to_string()),
            "branch should fall back to config.branch on detached HEAD, got {:?}",
            returned.branch
        );
    }

    // Catches (2867-4336): the index-flag guard treating sparse-checkout's skip-worktree
    // entries (files absent from disk, nothing to lose) as hidden edits, so every
    // clean worktree of a sparse repo is refused non-force removal forever.
    #[test]
    fn non_force_removal_accepts_a_clean_sparse_checkout() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");
        let config = WorktreeConfig {
            task_name: "sparse-clean".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: None,
            create_branch: false,
        };
        let worktree = create_worktree_internal(&worktrees_dir, &config, None).unwrap();
        git_cmd(&worktree.path)
            .args([
                "sparse-checkout",
                "set",
                "--no-cone",
                "/nothing-matches-this",
            ])
            .run()
            .unwrap();
        assert!(!worktree.path.join("README.md").exists());

        let result = remove_worktree_internal(&worktree, false);
        assert!(result.is_ok(), "{result:?}");
        assert!(!worktree.path.exists());
    }

    #[test]
    fn test_remove_worktree() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "to-be-removed".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: None,
            create_branch: false,
        };

        let worktree = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");

        assert!(
            worktree.path.exists(),
            "Worktree should exist before removal"
        );

        let result = remove_worktree_internal(&worktree, false);
        assert!(result.is_ok(), "Failed to remove worktree: {:?}", result);

        assert!(
            !worktree.path.exists(),
            "Worktree path should not exist after removal"
        );
    }

    #[test]
    fn interrupted_git_removal_clears_the_owned_checkout_without_deleting_its_branch() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "interrupted-removal");
        let worktree = WorktreeInfo {
            name: "interrupted-removal".into(),
            path: path.clone(),
            branch: Some("interrupted-removal".into()),
            base_repo: repo.clone(),
        };
        begin_warm(&path);

        // Reproduce the persisted state observed after Git reported
        // "Directory not empty": registration is gone, but checkout files remain.
        git_cmd(&repo)
            .args(["worktree", "remove", &path.to_string_lossy()])
            .run()
            .unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("remaining-tracked-file"), "old checkout\n").unwrap();

        remove_worktree_internal(&worktree, false).unwrap();
        assert!(
            !path.exists(),
            "an interrupted removal must not leave an orphan"
        );
        assert!(
            git_cmd(&repo)
                .args(["show-ref", "--verify", "refs/heads/interrupted-removal"])
                .run()
                .is_ok(),
            "directory cleanup alone must keep the branch ref"
        );
    }

    #[test]
    fn interrupted_removal_does_not_delete_a_new_checkout_at_the_same_path() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "replacement-checkout");
        let worktree = WorktreeInfo {
            name: "replacement-checkout".into(),
            path: path.clone(),
            branch: Some("replacement-checkout".into()),
            base_repo: repo.clone(),
        };
        begin_warm(&path);
        git_cmd(&repo)
            .args(["worktree", "remove", &path.to_string_lossy()])
            .run()
            .unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join(".git"), "replacement marker\n").unwrap();
        fs::write(path.join("keep.txt"), "new checkout\n").unwrap();

        assert!(remove_worktree_internal(&worktree, false).is_err());
        assert_eq!(
            fs::read_to_string(path.join("keep.txt")).unwrap(),
            "new checkout\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn interrupted_removal_reports_a_broken_link_at_the_checkout_path() {
        use std::os::unix::fs::symlink;

        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "broken-link-removal");
        let worktree = WorktreeInfo {
            name: "broken-link-removal".into(),
            path: path.clone(),
            branch: Some("broken-link-removal".into()),
            base_repo: repo.clone(),
        };
        begin_warm(&path);
        git_cmd(&repo)
            .args(["worktree", "remove", &path.to_string_lossy()])
            .run()
            .unwrap();
        symlink(repo.join("target-does-not-exist"), &path).unwrap();

        let result = remove_worktree_internal(&worktree, false);
        assert!(
            result.is_err() || fs::symlink_metadata(&path).is_err(),
            "a successful removal must not leave a broken link at the checkout path"
        );
    }

    #[cfg(unix)]
    #[test]
    fn removing_a_worktree_with_a_sealed_ignored_tree_never_leaves_a_partial_checkout() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let (temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "sealed-build-removal");
        commit_file(&path, ".gitignore", "target/\n");
        let sealed = path.join("target/build/evidence");
        fs::create_dir_all(&sealed).unwrap();
        fs::write(sealed.join("result.txt"), "sealed evidence\n").unwrap();
        fs::set_permissions(&sealed, fs::Permissions::from_mode(0o555)).unwrap();
        let outside = temp.path().join("outside-sealed.txt");
        fs::write(&outside, "outside evidence\n").unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o444)).unwrap();
        symlink(&outside, path.join("target/build/outside-link")).unwrap();
        let worktree = WorktreeInfo {
            name: "sealed-build-removal".into(),
            path: path.clone(),
            branch: Some("sealed-build-removal".into()),
            base_repo: repo.clone(),
        };

        let result = remove_worktree_internal(&worktree, false);
        let registered = registered_worktree_admin_dir(&repo, &path)
            .unwrap()
            .is_some();
        if sealed.exists() {
            fs::set_permissions(&sealed, fs::Permissions::from_mode(0o755)).unwrap();
        }

        assert!(result.is_ok(), "sealed worktree removal failed: {result:?}");
        assert!(!path.exists(), "successful removal left a worktree remnant");
        assert!(!registered, "successful removal left Git registration");
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside evidence\n");
        assert_eq!(
            fs::metadata(&outside).unwrap().permissions().mode() & 0o777,
            0o444
        );
    }

    #[cfg(unix)]
    #[test]
    fn removing_a_worktree_with_an_unsearchable_ignored_directory_restores_access_before_descent() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let (temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "unsearchable-build-removal");
        commit_file(&path, ".gitignore", "target/\n");
        let blocked = path.join("target/repo/x");
        fs::create_dir_all(blocked.join("nested")).unwrap();
        fs::write(blocked.join("nested/result.txt"), "ignored output\n").unwrap();
        let outside = temp.path().join("outside-store");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep.txt"), "external evidence\n").unwrap();
        fs::set_permissions(outside.join("keep.txt"), fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o555)).unwrap();
        symlink(&outside, blocked.join("store-link")).unwrap();
        symlink(outside.join("missing"), blocked.join("dangling-link")).unwrap();
        // Recorded from the live failed checkout: repo/x is uid-owned mode 0644.
        fs::set_permissions(&blocked, fs::Permissions::from_mode(0o644)).unwrap();
        let worktree = WorktreeInfo {
            name: "unsearchable-build-removal".into(),
            path: path.clone(),
            branch: Some("unsearchable-build-removal".into()),
            base_repo: repo.clone(),
        };

        let result = remove_worktree_internal(&worktree, false);
        let outside_mode = fs::metadata(&outside).unwrap().permissions().mode() & 0o777;
        let file_mode = fs::metadata(outside.join("keep.txt"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        // Restore only fixture paths so a failed assertion cannot strand scratch data.
        if blocked.exists() {
            fs::set_permissions(&blocked, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(outside.join("keep.txt"), fs::Permissions::from_mode(0o644)).unwrap();

        assert!(
            result.is_ok(),
            "unsearchable worktree removal failed: {result:?}"
        );
        assert!(!path.exists(), "successful removal left a checkout remnant");
        assert!(
            registered_worktree_admin_dir(&repo, &path)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            outside_mode, 0o555,
            "removal chmodded a symlink target directory"
        );
        assert_eq!(file_mode, 0o444, "removal chmodded an external store file");
        assert_eq!(
            fs::read_to_string(outside.join("keep.txt")).unwrap(),
            "external evidence\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn removing_a_worktree_with_read_only_build_evidence_deletes_every_file_itview_067() {
        use std::os::unix::fs::PermissionsExt;

        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "readonly-evidence-removal");
        commit_file(&path, ".gitignore", "target/\n");
        // The shape a warm copy of agent2 target/ leaves: dr-xr-xr-x directories
        // holding r--r--r-- files, one directory nested inside another.
        let outer = path.join("target/exact/run");
        let inner = outer.join("nested");
        fs::create_dir_all(&inner).unwrap();
        for dir in [&outer, &inner] {
            fs::write(dir.join("evidence.txt"), "evidence\n").unwrap();
            fs::set_permissions(dir.join("evidence.txt"), fs::Permissions::from_mode(0o444))
                .unwrap();
        }
        fs::set_permissions(&inner, fs::Permissions::from_mode(0o555)).unwrap();
        fs::set_permissions(&outer, fs::Permissions::from_mode(0o555)).unwrap();
        let worktree = WorktreeInfo {
            name: "readonly-evidence-removal".into(),
            path: path.clone(),
            branch: Some("readonly-evidence-removal".into()),
            base_repo: repo.clone(),
        };

        let result = remove_worktree_internal(&worktree, false);
        let registered = registered_worktree_admin_dir(&repo, &path)
            .unwrap()
            .is_some();
        // Leave the tree deletable if the assertions below fail.
        for dir in [&inner, &outer] {
            if dir.exists() {
                fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }

        assert!(
            result.is_ok(),
            "read-only worktree removal failed: {result:?}"
        );
        assert!(!path.exists(), "removal left a worktree remnant");
        assert!(!registered, "removal left Git registration");
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_ignored_tree_refuses_removal_before_git_unregisters_it() {
        use std::os::unix::fs::PermissionsExt;

        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "unreadable-build-removal");
        commit_file(&path, ".gitignore", "target/\n");
        let unreadable = path.join("target/build/evidence");
        fs::create_dir_all(&unreadable).unwrap();
        fs::write(unreadable.join("result.txt"), "keep me\n").unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        let worktree = WorktreeInfo {
            name: "unreadable-build-removal".into(),
            path: path.clone(),
            branch: Some("unreadable-build-removal".into()),
            base_repo: repo.clone(),
        };

        let result = remove_worktree_internal(&worktree, false);
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o700)).unwrap();

        let error = result.expect_err("unreadable build output must refuse removal");
        assert!(
            error.contains(&path.to_string_lossy().to_string()),
            "{error}"
        );
        assert!(path.exists(), "refusal must retain the checkout");
        assert!(
            registered_worktree_admin_dir(&repo, &path)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            fs::read_to_string(unreadable.join("result.txt")).unwrap(),
            "keep me\n"
        );
    }

    #[test]
    fn test_remove_nonexistent_worktree() {
        let repo = setup_test_repo();

        let worktree = WorktreeInfo {
            name: "nonexistent".to_string(),
            path: repo.path().join("worktrees").join("nonexistent"),
            branch: None,
            base_repo: repo.path().to_path_buf(),
        };

        // Should not error when removing non-existent worktree
        let result = remove_worktree_internal(&worktree, false);
        assert!(
            result.is_ok(),
            "Removing nonexistent worktree should succeed"
        );
    }

    #[test]
    fn removing_one_worktree_keeps_another_missing_worktree_module_registration() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let missing = add_worktree(&repo, "missing-neighbor");
        let removed = add_worktree(&repo, "removed-neighbor");
        git_cmd(&missing)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = missing.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "neighbor-only.txt", "neighbor commit\n");
        let oid = rev_at(&module, "HEAD").unwrap();
        let module_gitdir = PathBuf::from(rev_at(&module, "--absolute-git-dir").unwrap());
        assert!(module_gitdir.exists());
        let admin = registered_worktree_admin_dir(&repo, &missing)
            .unwrap()
            .unwrap();
        fs::remove_dir_all(&missing).unwrap();
        let worktree = WorktreeInfo {
            name: "removed-neighbor".into(),
            path: removed,
            branch: Some("removed-neighbor".into()),
            base_repo: repo,
        };
        remove_worktree_internal(&worktree, false).unwrap();
        assert!(
            admin.exists(),
            "unrelated missing worktree registration was pruned"
        );
        assert!(
            module_gitdir.exists(),
            "unpreserved module gitdir was pruned"
        );
        assert!(
            git_cmd(&worktree.base_repo)
                .args([
                    "--git-dir",
                    &module_gitdir.to_string_lossy(),
                    "--work-tree",
                    &worktree.base_repo.to_string_lossy(),
                    "cat-file",
                    "-e",
                    &oid,
                ])
                .run()
                .is_ok(),
            "module-only commit was lost"
        );
    }

    #[test]
    fn refused_dirty_removal_preserves_pending_warm_token() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "dirty-pending-warm");
        let token = begin_warm(&path);
        fs::write(path.join("dirty.txt"), "uncommitted\n").unwrap();
        let worktree = WorktreeInfo {
            name: "dirty-pending-warm".into(),
            path: path.clone(),
            branch: Some("dirty-pending-warm".into()),
            base_repo: repo,
        };
        let error = remove_worktree_internal(&worktree, false).unwrap_err();
        assert!(error.contains("uncommitted changes"), "{error}");
        assert!(path.exists());
        assert!(warm_token_is_current(&path, token));
        clear_warm(&path);
    }

    #[test]
    fn test_remove_locked_worktree_without_force_returns_locked_error() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "locked-branch".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: None,
            create_branch: false,
        };

        let worktree = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");

        // Lock the worktree simulating an active agent
        tuic_ipc::process::background_command("git")
            .current_dir(repo.path())
            .args([
                "worktree",
                "lock",
                "--reason",
                "claude agent test-lock",
                worktree.path.to_str().unwrap(),
            ])
            .output()
            .expect("git worktree lock failed");

        let result = remove_worktree_internal(&worktree, false);
        assert!(
            result.is_err(),
            "Should fail on locked worktree without force"
        );
        let err = result.unwrap_err();
        assert!(
            err.starts_with(LOCKED_WORKTREE_PREFIX),
            "Error should start with LOCKED_WORKTREE_PREFIX, got: {err}"
        );
        assert!(
            worktree.path.exists(),
            "Worktree directory should still exist after failed removal"
        );
    }

    #[test]
    fn test_remove_locked_worktree_with_force_still_refuses_lock() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "locked-branch-force".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: None,
            create_branch: false,
        };

        let worktree = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");

        // Lock the worktree
        tuic_ipc::process::background_command("git")
            .current_dir(repo.path())
            .args([
                "worktree",
                "lock",
                "--reason",
                "claude agent force-test",
                worktree.path.to_str().unwrap(),
            ])
            .output()
            .expect("git worktree lock failed");

        let error = remove_worktree_internal(&worktree, true).unwrap_err();
        assert!(error.starts_with(LOCKED_WORKTREE_PREFIX), "{error}");
        assert!(worktree.path.exists());
    }

    #[test]
    fn explicit_lock_override_removes_a_locked_clean_worktree() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "locked-override");
        git_cmd(&repo)
            .args(["worktree", "lock", &path.to_string_lossy()])
            .run()
            .unwrap();

        let outcome = remove_worktree_by_workspace_id_with_lock(
            &repo.to_string_lossy(),
            "locked-override",
            true,
            None,
            false,
            true,
        )
        .unwrap();

        assert!(!path.exists());
        assert!(outcome.branch_delete_warning.is_none());
    }

    #[test]
    fn test_remove_main_worktree_returns_main_prefix_error() {
        let repo = setup_test_repo();

        // The main worktree IS the repo path itself — git refuses to remove it
        let main_worktree = WorktreeInfo {
            name: "main".to_string(),
            path: repo.path().to_path_buf(),
            branch: Some("main".to_string()),
            base_repo: repo.path().to_path_buf(),
        };

        let result = remove_worktree_internal(&main_worktree, false);
        assert!(result.is_err(), "Removing main worktree should fail");
        let err = result.unwrap_err();
        assert!(
            err.starts_with(MAIN_WORKTREE_PREFIX),
            "Error should start with MAIN_WORKTREE_PREFIX, got: {err}"
        );
    }

    #[test]
    fn test_remove_worktree_by_workspace_id_safe_delete_preserves_unmerged_worktree() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "feat-unmerged".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("feat-unmerged".to_string()),
            create_branch: true,
        };
        let wt = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");

        // Add an unmerged commit on the branch
        std::fs::write(wt.path.join("new.txt"), "unmerged work").unwrap();
        git_cmd(&wt.path).args(["add", "."]).run().unwrap();
        git_cmd(&wt.path)
            .args(["commit", "-m", "unmerged change"])
            .run()
            .unwrap();

        let error = remove_worktree_by_workspace_id(
            repo.path().to_str().unwrap(),
            "feat-unmerged",
            true,
            None,
            false,
        )
        .expect_err("unmerged branch must block removal before touching the worktree");
        assert!(error.contains("unmerged"), "{error}");
        assert!(wt.path.exists(), "worktree dir must be preserved");

        let branches = git_cmd(repo.path())
            .args(["branch", "--list", "feat-unmerged"])
            .run()
            .unwrap();
        assert!(
            branches.stdout.contains("feat-unmerged"),
            "branch ref should survive safe delete on unmerged branch (got: {})",
            branches.stdout
        );
    }

    #[test]
    fn force_removal_keeps_an_unmerged_branch_with_a_warning() {
        // Force may discard checkout changes, but it does not grant permission
        // to delete commits that have not reached the default branch.
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "feat-force".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("feat-force".to_string()),
            create_branch: true,
        };
        let wt = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");

        std::fs::write(wt.path.join("new.txt"), "unmerged work").unwrap();
        git_cmd(&wt.path).args(["add", "."]).run().unwrap();
        git_cmd(&wt.path)
            .args(["commit", "-m", "unmerged change"])
            .run()
            .unwrap();

        let res = remove_worktree_by_workspace_id(
            repo.path().to_str().unwrap(),
            "feat-force",
            true,
            None,
            true,
        );
        let outcome = res.expect("force remove should succeed");
        assert!(
            outcome
                .branch_delete_warning
                .as_deref()
                .is_some_and(|w| w.contains("unmerged")),
            "{outcome:?}"
        );

        let branches = git_cmd(repo.path())
            .args(["branch", "--list", "feat-force"])
            .run()
            .unwrap();
        assert!(
            branches.stdout.contains("feat-force"),
            "unmerged branch ref must survive (got: {})",
            branches.stdout
        );
    }

    #[test]
    fn test_worktree_name_with_special_characters() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "Fix bug #123: Add feature!".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: None,
            create_branch: false,
        };

        let result = create_worktree_internal(&worktrees_dir, &config, None);
        assert!(result.is_ok());

        let worktree = result.unwrap();
        assert_eq!(worktree.name, "fix-bug--123--add-feature-");
        assert!(worktree.path.exists());
    }

    #[test]
    fn generate_clone_branch_name_includes_source() {
        let existing: Vec<String> = vec![];
        let name = generate_clone_branch_name("feat/auth-flow", &existing);
        assert!(
            name.starts_with("feat-auth-flow--"),
            "Name should start with sanitized source branch: {name}"
        );
        // Should contain a random part after the double-dash
        let parts: Vec<&str> = name.splitn(2, "--").collect();
        assert_eq!(parts.len(), 2, "Should have source--random format: {name}");
        assert!(!parts[1].is_empty(), "Random part should not be empty");
    }

    #[test]
    fn generate_clone_branch_name_avoids_collisions() {
        // Pre-populate with one name and verify a different one is generated
        let first = generate_clone_branch_name("main", &[]);
        let second = generate_clone_branch_name("main", std::slice::from_ref(&first));
        assert_ne!(first, second, "Should generate unique names");
    }

    /// Catches a hard-coded main ref turning clean, integrated worktrees Unknown.
    #[test]
    fn worktree_lifecycle_without_main_uses_main_checkout_branch() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        git_cmd(&repo)
            .args(["branch", "-m", "feat/macos-mvp"])
            .run()
            .unwrap();
        let worktree = add_worktree(&repo, "worktree-agent-completed");
        commit_file(&worktree, "feature.txt", "completed work\n");
        git_cmd(&repo)
            .args(["merge", "--ff-only", "worktree-agent-completed"])
            .run()
            .unwrap();

        let status = inspect_workspace_lifecycle(&repo, "worktree-agent-completed");
        assert_eq!(
            status.commit_status,
            WorkspaceCommitStatus::Merged,
            "{status:?}"
        );
        assert_eq!(status.removal_safety, WorkspaceRemovalSafety::Safe);
        assert_eq!(status.error, None);
        // Calling from a linked checkout must not pick its own HEAD as the base.
        assert_eq!(
            get_remote_default_branch(&worktree.to_string_lossy()).unwrap(),
            "feat/macos-mvp"
        );
    }

    /// Catches a stale main branch hiding work already integrated into the configured trunk.
    #[test]
    fn worktree_lifecycle_stale_main_must_not_override_configured_develop() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo)
            .args(["branch", "-m", "develop"])
            .run()
            .unwrap();
        git_cmd(&repo).args(["branch", "main"]).run().unwrap();
        git_cmd(&repo)
            .args(["checkout", "-b", "feature/session"])
            .run()
            .unwrap();
        set_branch_base(&repo.to_string_lossy(), "feature/session", "develop").unwrap();
        let worktree = add_worktree(&repo, "feature/integrated");
        commit_file(&worktree, "feature.txt", "completed work\n");
        git_cmd(&repo)
            .args(["branch", "-f", "develop", "feature/integrated"])
            .run()
            .unwrap();

        let status = inspect_workspace_lifecycle(&repo, "feature/integrated");
        assert_eq!(
            status.commit_status,
            WorkspaceCommitStatus::Merged,
            "integrated into configured develop, not stale main: {status:?}"
        );
    }

    /// Catches remote HEAD overriding the conventional trunk without explicit configuration.
    #[test]
    fn default_branch_prefers_main_then_master_before_remote_head() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-m", "main"]).run().unwrap();
        git_cmd(&repo).args(["branch", "master"]).run().unwrap();
        git_cmd(&repo)
            .args(["branch", "integration"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["update-ref", "refs/remotes/origin/trunk", "HEAD"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args([
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/trunk",
            ])
            .run()
            .unwrap();
        assert_eq!(
            get_remote_default_branch(&repo.to_string_lossy()).unwrap(),
            "main"
        );
        git_cmd(&repo)
            .args(["branch", "-m", "feature"])
            .run()
            .unwrap();
        assert_eq!(
            get_remote_default_branch(&repo.to_string_lossy()).unwrap(),
            "master"
        );
        git_cmd(&repo)
            .args(["branch", "-D", "master"])
            .run()
            .unwrap();
        assert_eq!(
            get_remote_default_branch(&repo.to_string_lossy()).unwrap(),
            "origin/trunk"
        );
    }

    /// Catches remote HEAD overriding an explicitly configured integration base.
    #[test]
    fn default_branch_prefers_verified_main_checkout_configured_base() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo)
            .args(["branch", "-m", "feature/base"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["branch", "integration"])
            .run()
            .unwrap();
        set_branch_base(&repo.to_string_lossy(), "feature/base", "integration").unwrap();
        assert_eq!(
            get_remote_default_branch(&repo.to_string_lossy()).unwrap(),
            "integration"
        );
        git_cmd(&repo)
            .args(["update-ref", "refs/remotes/origin/trunk", "HEAD"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args([
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/trunk",
            ])
            .run()
            .unwrap();
        assert_eq!(
            get_remote_default_branch(&repo.to_string_lossy()).unwrap(),
            "integration"
        );
        let options = list_base_ref_options(repo.to_string_lossy().into_owned()).unwrap();
        assert_eq!(options[0].name, "integration");
        assert_eq!(options[0].kind, "local");
        assert_eq!(
            options
                .iter()
                .filter(|item| item.name == "origin/trunk")
                .count(),
            1
        );
        assert_ne!(
            integration_bases(&repo, "origin/trunk"),
            [] as [std::string::String; 0]
        );
    }

    /// Catches stale configuration hiding a valid master branch.
    #[test]
    fn default_branch_skips_missing_origin_and_configured_refs() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo)
            .args(["branch", "-m", "master"])
            .run()
            .unwrap();
        set_branch_base(&repo.to_string_lossy(), "master", "gone").unwrap();
        git_cmd(&repo)
            .args([
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/gone",
            ])
            .run()
            .unwrap();
        assert_eq!(
            get_remote_default_branch(&repo.to_string_lossy()).unwrap(),
            "master"
        );
    }

    /// Catches detached main checkout falling back to an unrelated linked HEAD.
    #[test]
    fn default_branch_without_attached_main_checkout_returns_reason() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo)
            .args(["branch", "-m", "feat/macos-mvp"])
            .run()
            .unwrap();
        let linked = add_worktree(&repo, "agent-unmerged");
        git_cmd(&repo).args(["checkout", "--detach"]).run().unwrap();
        let error = get_remote_default_branch(&linked.to_string_lossy()).unwrap_err();
        assert!(error.contains("attached main checkout branch"), "{error}");
        let status = inspect_workspace_lifecycle(&repo, "agent-unmerged");
        assert_eq!(status.removal_safety, WorkspaceRemovalSafety::Unknown);
        assert_eq!(status.error.as_deref(), Some(error.as_str()));
    }

    /// Catches rejecting a committed master when origin/HEAD is absent.
    #[test]
    fn default_branch_master_without_remote_head() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo)
            .args(["branch", "-M", "master"])
            .run()
            .unwrap();
        assert!(
            git_cmd(&repo)
                .args(["symbolic-ref", "refs/remotes/origin/HEAD"])
                .run_silent()
                .is_none()
        );
        assert_eq!(
            get_remote_default_branch(&repo.to_string_lossy()).unwrap(),
            "master"
        );
    }

    #[test]
    fn get_remote_default_branch_from_test_repo() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();
        // Test repo has no remote, so should fall back to checking local branches.
        // git init creates "master" or "main" depending on config.
        let result = get_remote_default_branch(&repo_path);
        assert!(result.is_ok());
        let branch = result.unwrap();
        // Should be "main" or "master" (depends on git version default)
        assert!(
            branch == "main" || branch == "master",
            "Expected main or master, got: {branch}"
        );
    }

    // --- get_remote_default_branch with non-origin remotes ---

    /// A repo (on a `main` branch with a `develop` branch) acting as the source
    /// for remotes. Returns (source, clone) where the clone has no remotes
    /// besides what each test adds.
    fn remote_source() -> TempDir {
        let src = setup_test_repo();
        git_cmd(src.path())
            .args(["branch", "-M", "main"])
            .run()
            .unwrap();
        git_cmd(src.path())
            .args(["branch", "develop"])
            .run()
            .unwrap();
        src
    }

    /// A test repo whose only local branch is `work`. Upstream resolves a local
    /// `main`/`master` before any remote HEAD, so the remote-HEAD tests need a
    /// repo with neither for the remote lookup to be reached at all.
    fn trunkless_repo() -> TempDir {
        let repo = setup_test_repo();
        git_cmd(repo.path())
            .args(["branch", "-m", "work"])
            .run()
            .unwrap();
        repo
    }

    /// Add `name` as a remote of `repo` pointing at `src`, fetch it, and (when
    /// `head` is given) point `refs/remotes/<name>/HEAD` at that branch.
    fn add_remote(repo: &Path, src: &Path, name: &str, head: Option<&str>) {
        git_cmd(repo)
            .args(["remote", "add", name, &src.to_string_lossy()])
            .run()
            .unwrap();
        git_cmd(repo).args(["fetch", name]).run().unwrap();
        match head {
            Some(head) => git_cmd(repo)
                .args(["remote", "set-head", name, head])
                .run()
                .unwrap(),
            // Newer git sets `<remote>/HEAD` itself on fetch; drop it so
            // "remote without HEAD" is really that.
            None => git_cmd(repo)
                .args(["remote", "set-head", name, "-d"])
                .run()
                .unwrap(),
        };
    }

    #[test]
    fn remote_default_branch_reads_a_remote_not_named_origin() {
        let src = remote_source();
        let repo = trunkless_repo();
        add_remote(repo.path(), src.path(), "upstream", Some("develop"));
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        assert_eq!(got, "upstream/develop");
    }

    #[test]
    fn remote_default_branch_prefers_a_local_trunk_over_a_non_origin_remote_head() {
        let src = remote_source();
        // A local main/master wins over any remote HEAD, as it does for origin
        // (`default_branch_prefers_main_then_master_before_remote_head`).
        let repo = setup_test_repo();
        let trunk = base_branch_of(repo.path());
        assert!(trunk == "main" || trunk == "master", "{trunk}");
        add_remote(repo.path(), src.path(), "upstream", Some("develop"));
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        assert_eq!(got, trunk);
    }

    #[test]
    fn remote_default_branch_prefers_origin_over_other_remotes() {
        let src = remote_source();
        let repo = trunkless_repo();
        add_remote(repo.path(), src.path(), "upstream", Some("develop"));
        add_remote(repo.path(), src.path(), "origin", Some("main"));
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        // origin/HEAD -> main wins over upstream/HEAD -> develop. There is no
        // local `main`, so the answer is origin's remote-tracking ref.
        assert_eq!(got, "origin/main");
    }

    #[test]
    fn remote_default_branch_skips_an_origin_without_head() {
        let src = remote_source();
        let repo = trunkless_repo();
        add_remote(repo.path(), src.path(), "origin", None);
        add_remote(repo.path(), src.path(), "upstream", Some("develop"));
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        assert_eq!(got, "upstream/develop");
    }

    #[test]
    fn remote_default_branch_prefers_the_current_branchs_remote() {
        let src = remote_source();
        let repo = trunkless_repo();
        let base = base_branch_of(repo.path());
        // `aaa` sorts first in `git remote`, but the branch tracks `zzz`.
        add_remote(repo.path(), src.path(), "aaa", Some("main"));
        add_remote(repo.path(), src.path(), "zzz", Some("develop"));
        git_cmd(repo.path())
            .args(["config", &format!("branch.{base}.remote"), "zzz"])
            .run()
            .unwrap();
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        assert_eq!(got, "zzz/develop");
    }

    #[test]
    fn remote_default_branch_handles_slashes_in_remote_and_branch_names() {
        let src = remote_source();
        git_cmd(src.path())
            .args(["branch", "release/1.x"])
            .run()
            .unwrap();
        let repo = trunkless_repo();
        add_remote(repo.path(), src.path(), "my/fork", Some("release/1.x"));
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        assert_eq!(got, "my/fork/release/1.x");
    }

    #[test]
    fn remote_default_branch_ignores_an_unrelated_local_branch_of_a_non_origin_remote() {
        let src = remote_source();
        let repo = trunkless_repo();
        add_remote(repo.path(), src.path(), "upstream", Some("develop"));
        // A local `develop` that has nothing to do with upstream/develop.
        git_cmd(repo.path())
            .args(["branch", "develop"])
            .run()
            .unwrap();
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        assert_eq!(got, "upstream/develop");
        // integration_bases can only see the remote history through that name.
        assert!(
            integration_bases(repo.path(), &got).contains(&"refs/remotes/upstream/develop".into())
        );
    }

    #[test]
    fn remote_default_branch_stays_qualified_when_a_local_branch_shadows_the_short_name() {
        let src = remote_source();
        let repo = trunkless_repo();
        add_remote(repo.path(), src.path(), "upstream", Some("develop"));
        // A local branch literally named `upstream/develop`: git resolves the
        // short name to it before refs/remotes/upstream/develop.
        git_cmd(repo.path())
            .args(["branch", "upstream/develop"])
            .run()
            .unwrap();
        let path = repo.path().to_string_lossy().into_owned();
        let got = get_remote_default_branch(&path).unwrap();
        assert_eq!(got, "refs/remotes/upstream/develop");
        assert_eq!(
            integration_bases(repo.path(), &got),
            vec!["refs/remotes/upstream/develop".to_string()]
        );
        let options = list_base_ref_options(path).unwrap();
        assert_eq!(options[0].name, got);
        assert!(options[0].is_default);
        assert_eq!(
            options
                .iter()
                .filter(|o| o.name.ends_with("upstream/develop"))
                .count(),
            2,
            "the shadowing local branch stays listed separately: {options:?}"
        );
    }

    #[test]
    fn remote_default_branch_stays_qualified_when_a_tag_shadows_the_short_name() {
        let src = remote_source();
        let repo = trunkless_repo();
        add_remote(repo.path(), src.path(), "upstream", Some("develop"));
        // A tag literally named `upstream/develop` wins over
        // refs/remotes/upstream/develop for the short name.
        git_cmd(repo.path())
            .args(["tag", "upstream/develop"])
            .run()
            .unwrap();
        let path = repo.path().to_string_lossy().into_owned();
        let got = get_remote_default_branch(&path).unwrap();
        assert_eq!(got, "refs/remotes/upstream/develop");
        assert_eq!(
            integration_bases(repo.path(), &got),
            vec!["refs/remotes/upstream/develop".to_string()]
        );
        let options = list_base_ref_options(path).unwrap();
        assert_eq!(options[0].name, got);
        assert!(options[0].is_default);
    }

    #[test]
    fn remote_default_branch_stays_qualified_when_a_non_commit_tag_shadows_the_short_name() {
        let src = remote_source();
        let repo = trunkless_repo();
        add_remote(repo.path(), src.path(), "upstream", Some("develop"));
        // A tag pointing at a tree never peels to a commit, but still wins
        // name resolution over refs/remotes/upstream/develop.
        git_cmd(repo.path())
            .args(["tag", "upstream/develop", "HEAD^{tree}"])
            .run()
            .unwrap();
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        assert_eq!(got, "refs/remotes/upstream/develop");
    }

    #[test]
    fn remote_default_branch_stays_qualified_when_a_top_level_ref_shadows_the_short_name() {
        let src = remote_source();
        let repo = trunkless_repo();
        add_remote(repo.path(), src.path(), "upstream", Some("develop"));
        // refs/upstream/develop outranks refs/remotes/upstream/develop.
        git_cmd(repo.path())
            .args(["update-ref", "refs/upstream/develop", "HEAD"])
            .run()
            .unwrap();
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        assert_eq!(got, "refs/remotes/upstream/develop");
    }

    #[test]
    fn remote_default_branch_keeps_a_local_branch_that_tracks_the_remote_branch() {
        let src = remote_source();
        let repo = trunkless_repo();
        add_remote(repo.path(), src.path(), "upstream", Some("develop"));
        git_cmd(repo.path())
            .args(["branch", "--track", "develop", "upstream/develop"])
            .run()
            .unwrap();
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        assert_eq!(got, "develop");
    }

    #[test]
    fn remote_default_branch_is_the_same_from_a_linked_worktree() {
        let src = remote_source();
        let repo = trunkless_repo();
        let base = base_branch_of(repo.path());
        // `aaa` sorts first in `git remote`, but the main checkout tracks `zzz`.
        add_remote(repo.path(), src.path(), "aaa", Some("main"));
        add_remote(repo.path(), src.path(), "zzz", Some("develop"));
        git_cmd(repo.path())
            .args(["config", &format!("branch.{base}.remote"), "zzz"])
            .run()
            .unwrap();
        let linked_parent = TempDir::new().unwrap();
        let linked = linked_parent.path().join("linked");
        git_cmd(repo.path())
            .args([
                "worktree",
                "add",
                "-b",
                "linked-branch",
                &linked.to_string_lossy(),
            ])
            .run()
            .unwrap();
        let from_main = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        let from_linked = get_remote_default_branch(&linked.to_string_lossy()).unwrap();
        assert_eq!(from_main, "zzz/develop");
        assert_eq!(from_linked, from_main);
    }

    #[test]
    fn remote_default_branch_falls_back_locally_without_remotes() {
        let repo = setup_test_repo();
        git_cmd(repo.path())
            .args(["branch", "-M", "master"])
            .run()
            .unwrap();
        let got = get_remote_default_branch(&repo.path().to_string_lossy()).unwrap();
        assert_eq!(got, "master");
    }

    #[test]
    fn list_base_ref_options_returns_default_first() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();

        // Create a second branch
        git_cmd(repo.path())
            .args(["branch", "feature-x"])
            .run()
            .expect("Failed to create branch");

        let refs = list_base_ref_options(repo_path).unwrap();
        assert!(refs.len() >= 2, "Expected at least 2 refs, got: {refs:?}");
        // First entry should be the default branch (main or master), flagged is_default
        assert!(
            refs[0].name == "main" || refs[0].name == "master",
            "First ref should be default branch, got: {}",
            refs[0].name
        );
        assert!(refs[0].is_default, "First ref should have is_default=true");
        assert_eq!(refs[0].kind, "local");
        // feature-x should be in the list
        let names: Vec<&str> = refs.iter().map(|r| r.name.as_str()).collect();
        assert!(
            names.contains(&"feature-x"),
            "feature-x not found in {names:?}"
        );
        // No duplicate names
        let unique: std::collections::HashSet<&str> = names.iter().copied().collect();
        assert_eq!(unique.len(), refs.len(), "Duplicate refs found: {names:?}");
    }

    // --- merge pre-flight ---
    //
    // The whole point: `git merge` succeeds identically for a branch carrying 7
    // commits and for one carrying none ("Already up to date"), and in both cases
    // the worktree row then disappears from the sidebar. Only the pre-flight can
    // tell the user which of the two just happened.

    #[test]
    fn merge_preflight_counts_commits_the_target_is_missing() {
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        worktree_with(repo.path(), "feat-ahead", true);

        let pf = merge_preflight(
            &repo.path().to_string_lossy(),
            "feat-ahead",
            "feat-ahead",
            &base,
        );
        assert_eq!(pf.commits_ahead, 1, "one commit the base branch lacks");
        assert!(
            matches!(pf.worktree_dirty, WorktreeDirtiness::Clean),
            "everything was committed"
        );
    }

    #[test]
    fn merge_preflight_reports_zero_for_a_branch_with_nothing_to_merge() {
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        worktree_with(repo.path(), "feat-empty", false);

        let pf = merge_preflight(
            &repo.path().to_string_lossy(),
            "feat-empty",
            "feat-empty",
            &base,
        );
        assert_eq!(
            pf.commits_ahead, 0,
            "branch was cut from base and never committed — merging it is a no-op"
        );
    }

    #[test]
    fn merge_preflight_sees_uncommitted_work_in_the_worktree() {
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        let wt = worktree_with(repo.path(), "feat-dirty", false);
        fs::write(wt.join("scratch.txt"), "not committed yet").expect("write");

        let pf = merge_preflight(
            &repo.path().to_string_lossy(),
            "feat-dirty",
            "feat-dirty",
            &base,
        );
        assert_eq!(pf.commits_ahead, 0);
        assert!(
            matches!(pf.worktree_dirty, WorktreeDirtiness::Dirty),
            "an untracked file still counts as work that archiving would sweep away"
        );
    }

    #[test]
    fn merge_preflight_is_clean_for_an_already_merged_branch() {
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        worktree_with(repo.path(), "feat-merged", true);
        git_cmd(repo.path())
            .args(["merge", "feat-merged", "--no-edit"])
            .run()
            .expect("merge");

        let pf = merge_preflight(
            &repo.path().to_string_lossy(),
            "feat-merged",
            "feat-merged",
            &base,
        );
        assert_eq!(
            pf.commits_ahead, 0,
            "already merged — the target has everything"
        );
    }

    #[test]
    fn merge_preflight_falls_back_to_unknown_for_a_branch_that_does_not_exist() {
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        // rev-list fails on an unknown ref; the pre-flight must not panic or block
        // the merge — it is a guard rail, not a gate.
        let pf = merge_preflight(
            &repo.path().to_string_lossy(),
            "no-such-branch",
            "no-such-branch",
            &base,
        );
        assert_eq!(pf.commits_ahead, 0);
        assert!(
            matches!(pf.worktree_dirty, WorktreeDirtiness::Clean),
            "no worktree at all means there is no uncommitted work to lose"
        );
    }

    #[test]
    fn an_unanswered_dirty_check_blocks_the_cleanup() {
        // Failing open here is what let a transient git error wipe a worktree.
        let unknown = WorktreeDirtiness::Unknown("git exploded".to_string());
        assert!(cleanup_needs_confirmation("archive", false, &unknown));
        assert!(cleanup_needs_confirmation("delete", false, &unknown));
        assert!(
            !unknown.is_dirty(),
            "reported as not-known-dirty: the field must not claim more than git said"
        );
    }

    #[test]
    fn the_gate_only_guards_the_destructive_actions() {
        let dirty = WorktreeDirtiness::Dirty;
        assert!(cleanup_needs_confirmation("archive", false, &dirty));
        assert!(cleanup_needs_confirmation("delete", false, &dirty));
        // "ask" and anything else remove nothing, so there is nothing to confirm.
        assert!(!cleanup_needs_confirmation("ask", false, &dirty));
        assert!(!cleanup_needs_confirmation("keep", false, &dirty));
        // force is the confirmation itself.
        assert!(!cleanup_needs_confirmation("delete", true, &dirty));
        assert!(!cleanup_needs_confirmation(
            "archive",
            false,
            &WorktreeDirtiness::Clean
        ));
    }

    // Catches: status and non-force removal both overlooking skip-worktree/assume-unchanged local edits.
    #[test]
    fn archive_retention_keeps_local_edits_hidden_by_skip_worktree() {
        for flag in ["--skip-worktree", "--assume-unchanged"] {
            let repo = setup_test_repo();
            let checkout =
                crate::test_fixtures::worktree_with(repo.path(), "retention-hidden-edits", false);
            git_cmd(&checkout)
                .args(["update-index", flag, "README.md"])
                .run()
                .unwrap();
            fs::write(checkout.join("README.md"), "precious local configuration").unwrap();
            let archived = PathBuf::from(
                archive_worktree_at(repo.path(), "retention-hidden-edits", None, || Ok(100))
                    .unwrap(),
            );

            let report = sweep_archived_worktrees(repo.path(), 1, 86500, |_| true).unwrap();

            assert!(
                report.deleted.is_empty(),
                "locally modified checkout was deleted: {report:?}"
            );
            assert!(
                report
                    .kept
                    .iter()
                    .any(|reason| reason.contains("index flags"))
            );
            assert_eq!(
                fs::read_to_string(archived.join("README.md")).unwrap(),
                "precious local configuration"
            );
        }
    }

    // Catches: a retained parent archive ref preventing archival of a later nested branch.
    #[test]
    fn archive_worktree_accepts_branch_nested_under_a_previous_archive_ref() {
        let repo = setup_test_repo();
        crate::test_fixtures::worktree_with(repo.path(), "retention-parent", false);
        let previous = PathBuf::from(
            archive_worktree_at(repo.path(), "retention-parent", None, || Ok(100)).unwrap(),
        );
        git_cmd(&previous)
            .args(["switch", "--detach"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["branch", "-D", "retention-parent"])
            .run()
            .unwrap();
        let child =
            crate::test_fixtures::worktree_with(repo.path(), "retention-parent/child", true);
        let tip = rev_at(&child, "HEAD").unwrap();

        let result = archive_worktree_at(repo.path(), "retention-parent/child", None, || Ok(200));

        assert!(
            result.is_ok(),
            "previous parent archive blocks child archival: {result:?}"
        );
        let archived = PathBuf::from(result.unwrap());
        assert_eq!(rev_at(&archived, "HEAD").unwrap(), tip);
        assert!(archived_at_tip(repo.path(), "retention-parent/child", &tip));
        sweep_archived_worktrees(repo.path(), 1, 86600, |_| true).unwrap();
        assert!(
            !archived.exists(),
            "flat recovery ref was not recognized by retention"
        );
        assert!(archived_at_tip(repo.path(), "retention-parent/child", &tip));
    }

    fn listed_worktree_contains_path(listed: &str, path: &Path) -> bool {
        // Normalize separators even on Unix so Windows regression cases run on every host.
        let path = PathBuf::from(path.to_string_lossy().replace('\\', "/"));
        parse_worktree_entries(listed)
            .iter()
            .any(|entry| Path::new(&entry.path.replace('\\', "/")) == path)
    }

    // Catches: separator mismatches and substring matches hiding wrong retention results.
    #[test]
    fn worktree_listing_membership_matches_complete_paths_across_separators() {
        let listed = "worktree C:/a/b\nHEAD abc\nbranch refs/heads/only-in-branch\n\n\
                      worktree /unix/archive-longer\nHEAD def\ndetached\n\n";
        for (path, expected) in [
            (r"C:\a\b", true),
            ("C:/a/b", true),
            ("C:/a", false),
            ("/unix/archive", false),
            ("/unix/archive-longer", true),
            ("only-in-branch", false),
            ("C:/missing", false),
        ] {
            assert_eq!(
                listed_worktree_contains_path(listed, Path::new(path)),
                expected,
                "membership for {path:?}"
            );
        }
    }

    // Catches: early expiry, mtime-based age, losing archive refs, and dirty-file loss.
    #[test]
    fn archive_retention_honors_age_and_keeps_unrecoverable_dirty_files() {
        let repo = setup_test_repo();
        let make = |branch: &str| {
            create_worktree_internal(
                &repo.path().join("worktrees"),
                &WorktreeConfig {
                    task_name: branch.into(),
                    base_repo: repo.path().to_string_lossy().into_owned(),
                    branch: Some(branch.into()),
                    create_branch: true,
                },
                None,
            )
            .unwrap()
        };
        let clean = make("retention-clean");
        let tip = rev_at(&clean.path, "HEAD").unwrap();
        let clean = PathBuf::from(
            archive_worktree_at(repo.path(), "retention-clean", None, || Ok(100)).unwrap(),
        );
        let dirty = make("retention-dirty");
        fs::write(dirty.path.join("precious.txt"), "uncommitted work").unwrap();
        let dirty = PathBuf::from(
            archive_worktree_at(repo.path(), "retention-dirty", None, || Ok(100)).unwrap(),
        );
        // A later directory write must not reset the recorded archive age.
        fs::create_dir(clean.join("later-empty-directory")).unwrap();
        assert_eq!(
            sweep_archived_worktrees(repo.path(), 0, 999999, |_| true)
                .unwrap()
                .deleted,
            Vec::<String>::new()
        );
        assert_eq!(
            sweep_archived_worktrees(repo.path(), 1, 99, |_| true)
                .unwrap()
                .deleted,
            Vec::<String>::new()
        );
        assert_eq!(
            sweep_archived_worktrees(repo.path(), 1, 86499, |_| true)
                .unwrap()
                .deleted,
            Vec::<String>::new()
        );
        assert!(clean.exists());
        let report = sweep_archived_worktrees(repo.path(), 1, 86500, |_| true).unwrap();
        assert_eq!(report.deleted, vec!["retention-clean"]);
        assert!(
            report
                .kept
                .iter()
                .any(|entry| entry.contains("retention-dirty") && entry.contains("recovery"))
        );
        assert!(!clean.exists());
        assert_eq!(
            fs::read_to_string(dirty.join("precious.txt")).unwrap(),
            "uncommitted work"
        );
        assert_eq!(
            rev_at(repo.path(), "refs/archive/retention-clean").unwrap(),
            tip
        );
        let listed = git_cmd(repo.path())
            .args(["worktree", "list", "--porcelain"])
            .run()
            .unwrap()
            .stdout;
        assert!(!listed_worktree_contains_path(&listed, &clean));
        assert!(listed_worktree_contains_path(&listed, &dirty));
    }

    // Catches: the sweep keeps an expired archive forever because its only
    // leftovers are ignored build output (target/, node_modules/), while an
    // untracked file beside that output must still keep its archive.
    #[test]
    fn archive_retention_removes_archives_holding_only_ignored_build_output() {
        let repo = setup_test_repo();
        fs::write(repo.path().join(".gitignore"), "target/\nnode_modules/\n").unwrap();
        git_cmd(repo.path())
            .args(["add", ".gitignore"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["commit", "-m", "ignore build output"])
            .run()
            .unwrap();
        let archive_with_build_output = |branch: &str, untracked: bool| {
            let created = create_worktree_internal(
                &repo.path().join("worktrees"),
                &WorktreeConfig {
                    task_name: branch.into(),
                    base_repo: repo.path().to_string_lossy().into_owned(),
                    branch: Some(branch.into()),
                    create_branch: true,
                },
                None,
            )
            .unwrap();
            for dir in ["target/debug", "node_modules/pkg"] {
                fs::create_dir_all(created.path.join(dir)).unwrap();
                fs::write(created.path.join(dir).join("artifact"), "regenerable").unwrap();
            }
            if untracked {
                fs::write(created.path.join("notes.txt"), "not ignored").unwrap();
            }
            let tip = rev_at(&created.path, "HEAD").unwrap();
            let archived =
                PathBuf::from(archive_worktree_at(repo.path(), branch, None, || Ok(100)).unwrap());
            (archived, tip)
        };
        let (build, tip) = archive_with_build_output("retention-build", false);
        let (untracked, _) = archive_with_build_output("retention-build-notes", true);

        let report = sweep_archived_worktrees(repo.path(), 1, 86500, |_| true).unwrap();

        assert_eq!(report.deleted, vec!["retention-build"], "{report:?}");
        assert!(!build.exists());
        assert_eq!(
            rev_at(repo.path(), "refs/heads/retention-build").unwrap(),
            tip,
            "the sweep removes the checkout, never the branch"
        );
        assert!(
            report
                .kept
                .iter()
                .any(|entry| entry.starts_with("retention-build-notes:")),
            "{report:?}"
        );
        assert_eq!(
            fs::read_to_string(untracked.join("notes.txt")).unwrap(),
            "not ignored"
        );
    }

    // Catches: the sweep deletes an ignored file that no build regenerates
    // (.env.local, a local database) with an expired archive, or keeps an
    // archive for build output nested in a package or for a shared-store link.
    #[test]
    fn archive_retention_keeps_archives_holding_ignored_files_that_are_not_build_output() {
        let repo = setup_test_repo();
        fs::write(
            repo.path().join(".gitignore"),
            "target/\nnode_modules/\ndist/\n.env.local\n*.sqlite\nstories\n",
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
        fs::create_dir(repo.path().join("stories")).unwrap();
        let archive_with = |branch: &str, files: &[&str]| {
            let created = create_worktree_internal(
                &repo.path().join("worktrees"),
                &WorktreeConfig {
                    task_name: branch.into(),
                    base_repo: repo.path().to_string_lossy().into_owned(),
                    branch: Some(branch.into()),
                    create_branch: true,
                },
                None,
            )
            .unwrap();
            for file in files {
                let file = created.path.join(file);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, "content").unwrap();
            }
            #[cfg(unix)]
            std::os::unix::fs::symlink(repo.path().join("stories"), created.path.join("stories"))
                .unwrap();
            PathBuf::from(archive_worktree_at(repo.path(), branch, None, || Ok(100)).unwrap())
        };
        let build = archive_with(
            "retention-build-only",
            &[
                "target/debug/artifact",
                "node_modules/pkg/index.js",
                "packages/app/dist/bundle.js",
            ],
        );
        let local = archive_with(
            "retention-local-files",
            &["target/debug/artifact", ".env.local", "data/cache.sqlite"],
        );

        let report = sweep_archived_worktrees(repo.path(), 1, 86500, |_| true).unwrap();

        assert_eq!(report.deleted, vec!["retention-build-only"], "{report:?}");
        assert!(!build.exists());
        assert_eq!(
            report.kept,
            vec![
                "retention-local-files: ignored files are not build output, unmodified clones or identical to the main checkout: .env.local"
            ]
        );
        assert_eq!(
            fs::read_to_string(local.join(".env.local")).unwrap(),
            "content"
        );
        assert!(local.join("data/cache.sqlite").exists());
    }

    // Catches: a file that only shares a build directory's name passes as build
    // output.
    #[test]
    fn archive_retention_names_the_first_ignored_files_that_are_not_build_output() {
        assert!(is_regenerable_build_path("target/"));
        assert!(is_regenerable_build_path("packages/app/.tmp/run.log"));
        assert!(!is_regenerable_build_path("build"));
        assert!(!is_regenerable_build_path("config/target.json"));
    }

    // Catches: an expired archive with only cloned or identical ignored data
    // being kept, or a modified clone or copy being deleted.
    #[test]
    fn archive_retention_removes_unmodified_clones_and_keeps_modified_ones() {
        use crate::cow_shared::tests::{clone_like_warming, payload};
        let repo = setup_test_repo();
        fs::write(repo.path().join(".gitignore"), ".mdkb/\n").unwrap();
        git_cmd(repo.path())
            .args(["add", ".gitignore"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["commit", "-m", "ignore the local index"])
            .run()
            .unwrap();
        fs::create_dir(repo.path().join(".mdkb")).unwrap();
        let original = payload();
        let change = b"changed";
        fs::write(repo.path().join(".mdkb/index.bin"), &original).unwrap();
        let archive_with_clone = |branch: &str, modify: bool| {
            let created = create_worktree_internal(
                &repo.path().join("worktrees"),
                &WorktreeConfig {
                    task_name: branch.into(),
                    base_repo: repo.path().to_string_lossy().into_owned(),
                    branch: Some(branch.into()),
                    create_branch: true,
                },
                None,
            )
            .unwrap();
            clone_like_warming(&repo.path().join(".mdkb"), &created.path.join(".mdkb"));
            if modify {
                let index = created.path.join(".mdkb/index.bin");
                let mut file = fs::OpenOptions::new().write(true).open(index).unwrap();
                std::io::Write::write_all(&mut file, change).unwrap();
                file.sync_all().unwrap();
            }
            PathBuf::from(archive_worktree_at(repo.path(), branch, None, || Ok(100)).unwrap())
        };
        let unmodified = archive_with_clone("retention-clone", false);
        let modified = archive_with_clone("retention-clone-modified", true);

        let report = sweep_archived_worktrees(repo.path(), 1, 86500, |_| true).unwrap();

        let modified_kept = "retention-clone-modified: ignored files are not build output, unmodified clones or identical to the main checkout: .mdkb/";
        assert_eq!(report.deleted, vec!["retention-clone"], "{report:?}");
        assert!(!unmodified.exists());
        assert_eq!(report.kept, vec![modified_kept]);
        assert_eq!(
            fs::read(repo.path().join(".mdkb/index.bin")).unwrap(),
            original
        );
        let mut expected = original;
        expected[..change.len()].copy_from_slice(change);
        assert_eq!(
            fs::read(modified.join(".mdkb/index.bin")).unwrap(),
            expected
        );
    }

    type IgnoredFile<'a> = (&'a str, &'a [u8]);

    /// A repository that ignores `.env.local` and `local.db`, with `.env.local`
    /// present in the main checkout, and an archiver that writes plain (non-clone)
    /// ignored files into a new worktree before archiving it.
    fn repo_with_ignored_env(
        main_env: &[u8],
    ) -> (TempDir, impl Fn(&str, &[IgnoredFile<'_>]) -> PathBuf) {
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
        fs::write(repo.path().join(".env.local"), main_env).unwrap();
        let base = repo.path().to_path_buf();
        let archive_with = move |branch: &str, files: &[(&str, &[u8])]| {
            let created = create_worktree_internal(
                &base.join("worktrees"),
                &WorktreeConfig {
                    task_name: branch.into(),
                    base_repo: base.to_string_lossy().into_owned(),
                    branch: Some(branch.into()),
                    create_branch: true,
                },
                None,
            )
            .unwrap();
            for (name, bytes) in files {
                // Not `fs::copy`: on macOS it clones.
                fs::write(created.path.join(name), bytes).unwrap();
            }
            PathBuf::from(archive_worktree_at(&base, branch, None, || Ok(100)).unwrap())
        };
        (repo, archive_with)
    }

    // Catches: an expired archive kept although its only ignored file outside
    // build output is a plain copy, byte for byte the file the main checkout holds.
    #[test]
    fn archive_retention_removes_plain_copies_identical_to_the_main_checkout() {
        let payload = crate::cow_shared::tests::payload();
        let (repo, archive_with) = repo_with_ignored_env(&payload);
        let identical = archive_with("retention-identical", &[(".env.local", &payload)]);

        let report = sweep_archived_worktrees(repo.path(), 1, 86500, |_| true).unwrap();

        assert_eq!(report.deleted, vec!["retention-identical"], "{report:?}");
        assert!(!identical.exists());
        assert_eq!(fs::read(repo.path().join(".env.local")).unwrap(), payload);
    }

    // Catches: an ignored file deleted because it has the size of the main
    // checkout's file (one byte differs), or because its path is ignored in main
    // although main holds no such file.
    #[test]
    fn archive_retention_keeps_ignored_files_that_differ_from_or_miss_in_the_main_checkout() {
        let payload = crate::cow_shared::tests::payload();
        let (repo, archive_with) = repo_with_ignored_env(&payload);
        let mut one_byte_off = payload.clone();
        *one_byte_off.last_mut().unwrap() ^= 0x01;
        let differing = archive_with("retention-differing", &[(".env.local", &one_byte_off)]);
        let missing = archive_with(
            "retention-missing-in-main",
            &[(".env.local", &payload), ("local.db", &payload)],
        );

        let report = sweep_archived_worktrees(repo.path(), 1, 86500, |_| true).unwrap();

        assert!(report.deleted.is_empty(), "{report:?}");
        let reason = "ignored files are not build output, unmodified clones or identical to the main checkout";
        assert_eq!(
            report.kept,
            vec![
                format!("retention-differing: {reason}: .env.local"),
                format!("retention-missing-in-main: {reason}: local.db"),
            ]
        );
        assert_eq!(
            fs::read(differing.join(".env.local")).unwrap(),
            one_byte_off
        );
        assert_eq!(fs::read(missing.join("local.db")).unwrap(), payload);
    }

    // Catches: deleting legacy archives, active/locked archives, or a live checkout.
    #[test]
    fn archive_retention_requires_recorded_ownership_and_availability() {
        let repo = setup_test_repo();
        let make = |branch: &str| {
            create_worktree_internal(
                &repo.path().join("worktrees"),
                &WorktreeConfig {
                    task_name: branch.into(),
                    base_repo: repo.path().to_string_lossy().into_owned(),
                    branch: Some(branch.into()),
                    create_branch: true,
                },
                None,
            )
            .unwrap()
        };
        let live = make("retention-live");
        for branch in ["retention-legacy", "retention-active", "retention-locked"] {
            make(branch);
            let path = archive_worktree_at(repo.path(), branch, None, || Ok(100)).unwrap();
            if branch == "retention-legacy" {
                let admin = registered_worktree_admin_dir(repo.path(), Path::new(&path))
                    .unwrap()
                    .unwrap();
                fs::remove_file(admin.join("tuic-archive.json")).unwrap();
            }
            if branch == "retention-locked" {
                git_cmd(repo.path())
                    .args(["worktree", "lock", &path])
                    .run()
                    .unwrap();
            }
        }
        let report = sweep_archived_worktrees(repo.path(), 1, 86500, |path| {
            !path.ends_with("retention-active")
        })
        .unwrap();
        assert_eq!(report.deleted, Vec::<String>::new());
        assert!(live.path.exists());
        for reason in ["archive time", "live session", "locked"] {
            assert!(
                report.kept.iter().any(|entry| entry.contains(reason)),
                "{report:?}: {reason}"
            );
        }
    }

    #[test]
    fn archive_worktree_refuses_a_checkout_mid_rebase() {
        let repo = setup_test_repo();
        let config = WorktreeConfig {
            task_name: "mid-rebase".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("mid-rebase".to_string()),
            create_branch: true,
        };
        let wt = create_worktree_internal(&repo.path().join("worktrees"), &config, None)
            .expect("create worktree");
        let admin = worktree_admin_dir(&wt.path.to_string_lossy()).expect("admin dir");
        let state = admin.join("rebase-merge");
        fs::create_dir_all(&state).expect("rebase state");
        fs::write(state.join("head-name"), "refs/heads/mid-rebase\n").expect("head name");

        let error = archive_worktree(repo.path(), "mid-rebase", Some("echo ran > ran.txt"))
            .expect_err("a mid-rebase checkout must stay put");

        assert!(error.contains("Git operation is in progress"), "{error}");
        assert!(wt.path.exists(), "the checkout was moved");
        assert!(!wt.path.join("ran.txt").exists(), "the archive script ran");
    }

    #[test]
    fn archive_worktree_moves_directory() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();
        let worktrees_dir = repo.path().join("worktrees");

        // Create a worktree with a branch
        let config = WorktreeConfig {
            task_name: "feat-archive-test".to_string(),
            base_repo: repo_path.clone(),
            branch: Some("feat-archive-test".to_string()),
            create_branch: true,
        };
        let wt = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");
        assert!(wt.path.exists(), "Worktree should exist");

        // Make a commit on the feature branch so merge has something to do
        fs::write(wt.path.join("feature.txt"), "feature work").expect("write feature");
        git_cmd(&wt.path).args(["add", "."]).run().expect("git add");
        git_cmd(&wt.path)
            .args(["commit", "-m", "feat: add feature"])
            .run()
            .expect("git commit");
        let head = rev_at(&wt.path, "HEAD").unwrap();
        let reflog = git_cmd(&wt.path)
            .args(["reflog", "show", "--format=%H", "-1", "HEAD"])
            .run()
            .unwrap()
            .stdout;

        // Archive the worktree
        let result = archive_worktree(repo.path(), "feat-archive-test", None);
        assert!(result.is_ok(), "Archive should succeed: {:?}", result);

        let archive_path = PathBuf::from(result.unwrap());
        // The worktree should no longer exist at original location
        assert!(!wt.path.exists(), "Original worktree path should be gone");
        assert!(archive_path.exists());
        assert_eq!(rev_at(&archive_path, "HEAD").unwrap(), head);
        assert_eq!(
            git_cmd(&archive_path)
                .args(["reflog", "show", "--format=%H", "-1", "HEAD"])
                .run()
                .unwrap()
                .stdout,
            reflog
        );
        assert!(
            !get_worktree_paths_raw(&repo_path)
                .unwrap()
                .contains_key("feat-archive-test")
        );
        git_cmd(repo.path())
            .args(["worktree", "prune", "--expire", "now"])
            .run()
            .unwrap();
        assert_eq!(rev_at(&archive_path, "HEAD").unwrap(), head);
    }

    #[test]
    fn archive_refuses_a_locked_worktree_without_touching_it() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "archive-locked");
        git_cmd(&repo)
            .args(["worktree", "lock", &path.to_string_lossy()])
            .run()
            .unwrap();
        let admin = registered_worktree_admin_dir(&repo, &path)
            .unwrap()
            .expect("worktree registration");

        let error = archive_worktree(&repo, "archive-locked", None).unwrap_err();
        assert!(error.starts_with(LOCKED_WORKTREE_PREFIX), "{error}");
        assert!(path.exists());
        assert!(admin.join("locked").exists());
        assert!(!path.parent().unwrap().join("__archived").exists());
    }

    #[test]
    fn archiving_a_worktree_preserves_a_missing_neighbors_module_only_commit() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let missing = add_worktree(&repo, "missing-archive-neighbor");
        let archived = add_worktree(&repo, "archived-neighbor");
        git_cmd(&missing)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = missing.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "neighbor-only.txt", "neighbor commit\n");
        let oid = rev_at(&module, "HEAD").unwrap();
        let module_gitdir = PathBuf::from(rev_at(&module, "--absolute-git-dir").unwrap());
        let admin = registered_worktree_admin_dir(&repo, &missing)
            .unwrap()
            .expect("missing neighbor registration");
        assert!(module_gitdir.exists());
        assert!(
            git_cmd(&repo.join("modules/local"))
                .args(["cat-file", "-e", &oid])
                .run()
                .is_err(),
            "commit must exist only in the missing neighbor's module"
        );
        fs::remove_dir_all(&missing).unwrap();

        let destination = archive_worktree(&repo, "archived-neighbor", None).unwrap();
        assert!(Path::new(&destination).exists());
        assert!(!archived.exists());
        assert!(admin.exists(), "archive pruned the unrelated registration");
        assert!(
            module_gitdir.exists(),
            "archive pruned the module repository"
        );
        git_cmd(&repo)
            .args([
                "--git-dir",
                &module_gitdir.to_string_lossy(),
                "--work-tree",
                &repo.to_string_lossy(),
                "cat-file",
                "-e",
                &oid,
            ])
            .run()
            .expect("module-only commit remains reachable after archive");
    }

    #[test]
    fn archived_submodule_keeps_its_local_commit_and_ref() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let path = add_worktree(&repo, "archive-module");
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = path.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "local-only.txt", "local commit\n");
        let local_oid = rev_at(&module, "HEAD").unwrap();
        let module_reflog = git_cmd(&module)
            .args(["reflog", "show", "--format=%H", "-1", "HEAD"])
            .run()
            .unwrap()
            .stdout;
        git_cmd(&module)
            .args(["branch", "local-archive-ref", &local_oid])
            .run()
            .unwrap();

        let archived = PathBuf::from(archive_worktree(&repo, "archive-module", None).unwrap());
        let archived_module = archived.join("modules/local");
        assert_eq!(rev_at(&archived_module, "HEAD").unwrap(), local_oid);
        assert_eq!(
            git_cmd(&archived_module)
                .args(["reflog", "show", "--format=%H", "-1", "HEAD"])
                .run()
                .unwrap()
                .stdout,
            module_reflog
        );
        assert!(
            git_cmd(&archived_module)
                .args(["status", "--porcelain"])
                .run()
                .is_ok()
        );
        assert!(
            git_cmd(&archived_module)
                .args(["cat-file", "-e", &local_oid])
                .run()
                .is_ok()
        );
        assert!(
            git_cmd(&archived_module)
                .args(["for-each-ref", "--points-at", &local_oid])
                .run()
                .unwrap()
                .stdout
                .lines()
                .next()
                .is_some()
        );
    }

    #[test]
    fn archive_moves_a_submodule_whose_repository_is_embedded_in_the_checkout() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let path = add_worktree(&repo, "embedded-module");
        let module = path.join("modules/local");
        let _ = fs::remove_dir_all(&module);
        git_cmd(&path)
            .args([
                "clone",
                "--quiet",
                &repo
                    .parent()
                    .unwrap()
                    .join("module-source")
                    .to_string_lossy(),
                "modules/local",
            ])
            .run()
            .unwrap();
        assert!(
            module.join(".git").is_dir(),
            "fixture needs an embedded repository"
        );
        let oid = rev_at(&module, "HEAD").unwrap();

        let archived = PathBuf::from(archive_worktree(&repo, "embedded-module", None).unwrap());

        assert!(!path.exists(), "archive left the checkout in place");
        let archived_module = archived.join("modules/local");
        assert!(archived_module.join(".git").is_dir());
        assert_eq!(rev_at(&archived_module, "HEAD").unwrap(), oid);
    }

    #[test]
    fn remove_worktree_by_workspace_id_deletes_branch_when_true() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();
        let worktrees_dir = repo.path().join("worktrees");

        // Create a worktree with a new branch
        let config = WorktreeConfig {
            task_name: "feat-delete-branch".to_string(),
            base_repo: repo_path.clone(),
            branch: Some("feat-delete-branch".to_string()),
            create_branch: true,
        };
        create_worktree_internal(&worktrees_dir, &config, None).expect("Failed to create worktree");

        // Remove with delete_branch=true
        let outcome =
            remove_worktree_by_workspace_id(&repo_path, "feat-delete-branch", true, None, false)
                .expect("Failed to remove worktree");
        assert_eq!(outcome.removal_rule, "in_sync");

        // Branch should be gone
        let out = git_cmd(repo.path())
            .args(["branch", "--list", "feat-delete-branch"])
            .run()
            .expect("Failed to list branches");
        assert!(
            out.stdout.trim().is_empty(),
            "Branch should be deleted when delete_branch=true, but found: {}",
            out.stdout
        );
    }

    #[test]
    fn remove_worktree_by_workspace_id_keeps_branch_when_false() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();
        let worktrees_dir = repo.path().join("worktrees");

        // Create a worktree with a new branch
        let config = WorktreeConfig {
            task_name: "feat-keep-branch".to_string(),
            base_repo: repo_path.clone(),
            branch: Some("feat-keep-branch".to_string()),
            create_branch: true,
        };
        create_worktree_internal(&worktrees_dir, &config, None).expect("Failed to create worktree");

        // Remove with delete_branch=false
        remove_worktree_by_workspace_id(&repo_path, "feat-keep-branch", false, None, false)
            .expect("Failed to remove worktree");

        // Branch should still exist
        let out = git_cmd(repo.path())
            .args(["branch", "--list", "feat-keep-branch"])
            .run()
            .expect("Failed to list branches");
        assert!(
            !out.stdout.trim().is_empty(),
            "Branch should be preserved when delete_branch=false"
        );
    }

    #[test]
    fn parse_orphan_worktrees_detects_detached_linked_worktrees() {
        let porcelain = "\
worktree /repo/main
HEAD abc123
branch refs/heads/main

worktree /wt/feat-auth
HEAD def456
branch refs/heads/feat-auth

worktree /wt/orphan
HEAD deadbeef
detached

";
        let orphans = super::parse_orphan_worktrees(porcelain);
        assert_eq!(orphans, vec!["/wt/orphan"]);
    }

    #[test]
    fn parse_orphan_worktrees_ignores_main_worktree_even_if_detached() {
        let porcelain = "\
worktree /repo/main
HEAD abc123
detached

worktree /wt/also-detached
HEAD deadbeef
detached

";
        // Main worktree (first) is always skipped; only the second shows up
        let orphans = super::parse_orphan_worktrees(porcelain);
        assert_eq!(orphans, vec!["/wt/also-detached"]);
    }

    #[test]
    fn parse_orphan_worktrees_returns_empty_when_all_have_branches() {
        let porcelain = "\
worktree /repo/main
HEAD abc123
branch refs/heads/main

worktree /wt/feat
HEAD def456
branch refs/heads/feat

";
        let orphans = super::parse_orphan_worktrees(porcelain);
        assert_eq!(orphans, [] as [std::string::String; 0]);
    }

    #[tokio::test]
    async fn detect_orphan_worktrees_runs_as_async_command() {
        let repo = TempDir::new().expect("temp repo");
        let status = tuic_ipc::process::background_command("git")
            .args(["init", "--quiet"])
            .arg(repo.path())
            .status()
            .expect("run git init");
        assert!(status.success());

        let orphans = super::detect_orphan_worktrees(repo.path().display().to_string())
            .await
            .expect("detect orphan worktrees");

        assert_eq!(orphans, [] as [std::string::String; 0]);
    }

    /// Build a linked-worktree fixture: `<root>/wt` with a `.git` file pointing at
    /// `<root>/admin`, plus whichever in-progress marker files the test needs.
    fn linked_worktree_fixture(root: &Path, markers: &[(&str, &str)]) -> String {
        let wt = root.join("wt");
        let admin = root.join("admin");
        std::fs::create_dir_all(&wt).expect("worktree dir");
        std::fs::create_dir_all(&admin).expect("admin dir");
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", admin.display()))
            .expect("gitdir file");
        for (rel, contents) in markers {
            let target = admin.join(rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("marker parent");
            }
            std::fs::write(target, contents).expect("marker file");
        }
        wt.to_string_lossy().into_owned()
    }

    fn detached_porcelain(wt_path: &str) -> String {
        format!(
            "worktree /repo/main\nHEAD abc123\nbranch refs/heads/main\n\nworktree {wt_path}\nHEAD deadbeef\ndetached\n\n"
        )
    }

    /// Two workspaces may share a branch (#726-5ac7), so a lookup keyed on the
    /// branch cannot say WHICH one you asked for. Resolution is by opaque
    /// workspace id, and the branch travels as a field on the value.
    ///
    /// For a git worktree the id is the branch. Keeping the id explicit avoids
    /// coupling callers to that representation.
    #[test]
    fn workspace_paths_are_keyed_by_id_and_carry_the_branch() {
        // A real repository: the mapper requires resolvable Git metadata before
        // making a checkout selectable.
        let dir = setup_test_repo();
        let wt = dir.path().to_string_lossy().into_owned();
        let porcelain = format!("worktree {wt}\nHEAD abc123\nbranch refs/heads/main\n\n");

        let map = super::map_worktree_workspace_paths(&porcelain);

        let entry = map.get("main").expect("resolvable by workspace id");
        assert_eq!(entry.path, wt);
        assert_eq!(
            entry.branch, "main",
            "branch survives as data, not as the key"
        );
        assert_eq!(entry.kind, crate::worktree::WorkspaceKind::Worktree);
    }

    #[test]
    fn branch_already_owned_by_a_linked_checkout_is_refused() {
        let repo = setup_test_repo();
        let branch = git_cmd(repo.path())
            .args(["branch", "--show-current"])
            .run()
            .expect("current branch")
            .stdout;

        let error = super::ensure_branch_has_no_workspace(repo.path(), branch.trim())
            .expect_err("main checkout already owns its branch");
        assert!(
            error.contains("already belongs to linked worktree"),
            "{error}"
        );
        assert!(error.contains("reuse that worktree"), "{error}");
    }

    /// Resolution remains keyed by workspace id while the branch travels as
    /// data on the record. The load-bearing case is the detached worktree:
    /// mid-rebase git emits no `branch refs/heads/…` line at
    /// all, so a scan for that line could not find it by branch under any
    /// argument. The id-keyed mapper recovers the branch from git's own
    /// `head-name` and keys on it, so the workspace stays resolvable — which is
    /// what stops the sidebar row vanishing and its terminals being closed
    /// mid-conflict-resolution.
    #[test]
    fn resolution_by_workspace_id_returns_that_workspace_not_a_branch_match() {
        let repo = setup_test_repo();
        let alpha = worktree_with(repo.path(), "feat-alpha", false);
        let beta = worktree_with(repo.path(), "feat-beta", false);

        let resolved_alpha =
            super::resolve_workspace(repo.path(), "feat-alpha").expect("alpha resolves");
        let resolved_beta =
            super::resolve_workspace(repo.path(), "feat-beta").expect("beta resolves");
        assert_eq!(
            tuic_ipc::paths::canonical_path(&resolved_alpha.path).expect("canonical alpha"),
            tuic_ipc::paths::canonical_path(&alpha).expect("canonical alpha dir"),
        );
        assert_eq!(
            tuic_ipc::paths::canonical_path(&resolved_beta.path).expect("canonical beta"),
            tuic_ipc::paths::canonical_path(&beta).expect("canonical beta dir"),
        );
        assert_ne!(
            resolved_alpha.path, resolved_beta.path,
            "each id must land on its own directory"
        );

        // An id is opaque: a directory path is not one, and must not resolve.
        assert!(
            super::resolve_workspace(repo.path(), &alpha.to_string_lossy()).is_err(),
            "a path is not a workspace id"
        );
        assert!(
            super::resolve_workspace(repo.path(), "no-such-workspace").is_err(),
            "an unknown id is an error, not a silent first-match"
        );
    }

    /// Criterion: removing one workspace leaves the other resolvable and on disk.
    #[test]
    fn removing_one_workspace_leaves_its_sibling_resolvable_and_on_disk() {
        let repo = setup_test_repo();
        let doomed = worktree_with(repo.path(), "feat-doomed", false);
        let survivor = worktree_with(repo.path(), "feat-survivor", false);

        let outcome = super::remove_worktree_by_workspace_id(
            &repo.path().to_string_lossy(),
            "feat-doomed",
            true,
            None,
            false,
        )
        .expect("removal by id");
        assert_eq!(
            outcome.branch, "feat-doomed",
            "the outcome reports the branch it read off the record"
        );

        assert!(!doomed.exists(), "the targeted worktree is gone");
        assert!(survivor.exists(), "the sibling is untouched on disk");
        let still_there =
            super::resolve_workspace(repo.path(), "feat-survivor").expect("sibling resolves");
        assert_eq!(
            tuic_ipc::paths::canonical_path(&still_there.path).expect("canonical"),
            tuic_ipc::paths::canonical_path(&survivor).expect("canonical"),
        );
        assert!(
            super::resolve_workspace(repo.path(), "feat-doomed").is_err(),
            "the removed id stops resolving"
        );
    }

    /// Criterion: `worktree_dirtiness` and `check_worktree_dirty` answer about
    /// the workspace they were asked about.
    ///
    /// This is the one that gates an irreversible cleanup, so it must never
    /// report one workspace clean because another workspace is clean.
    #[test]
    fn dirtiness_answers_about_the_workspace_it_was_asked_about() {
        let repo = setup_test_repo();
        let dirty = dirty_worktree_with(repo.path(), "feat-dirty-one", false);
        worktree_with(repo.path(), "feat-clean-one", false);
        assert!(dirty.join("scratch.txt").exists(), "fixture is dirty");

        assert!(
            super::worktree_dirtiness(repo.path(), "feat-dirty-one").is_dirty(),
            "the dirty workspace reports dirty"
        );
        assert!(
            !super::worktree_dirtiness(repo.path(), "feat-clean-one").is_dirty(),
            "the clean sibling is not tainted by it"
        );

        let repo_str = repo.path().to_string_lossy().into_owned();
        assert_eq!(
            check_worktree_dirty(repo_str.clone(), "feat-dirty-one".to_string()),
            Ok(true)
        );
        assert_eq!(
            check_worktree_dirty(repo_str.clone(), "feat-clean-one".to_string()),
            Ok(false)
        );
        // An id with no checkout has nothing to lose — Clean, not an error.
        assert_eq!(
            check_worktree_dirty(repo_str, "no-such-workspace".to_string()),
            Ok(false)
        );
    }

    /// Criterion: `delete_local_branch_impl` refuses when its id and branch name
    /// disagree, instead of guessing which one the caller meant.
    #[test]
    fn delete_local_branch_refuses_an_id_branch_mismatch() {
        let repo = setup_test_repo();
        let keeper = worktree_with(repo.path(), "feat-keeper", false);
        worktree_with(repo.path(), "feat-other", false);
        let repo_str = repo.path().to_string_lossy().into_owned();

        let err = delete_local_branch_impl(&repo_str, "feat-other", "feat-keeper", false)
            .expect_err("mismatched id and branch must be refused");
        assert!(
            err.contains("feat-keeper") && err.contains("feat-other"),
            "the refusal must name both, got: {err}"
        );
        assert!(
            keeper.exists(),
            "nothing was destroyed while the request was ambiguous"
        );
        let branches = git_cmd(repo.path())
            .args(["branch", "--list", "feat-other"])
            .run()
            .expect("branch list");
        assert!(
            branches.stdout.contains("feat-other"),
            "the branch the caller named still exists"
        );
    }

    #[test]
    fn worktree_mid_rebase_is_not_orphan_and_keeps_its_branch() {
        let dir = TempDir::new().expect("temp dir");
        let wt = linked_worktree_fixture(
            dir.path(),
            &[("rebase-merge/head-name", "refs/heads/feat-auth\n")],
        );
        let porcelain = detached_porcelain(&wt);

        assert_eq!(
            super::parse_orphan_worktrees(&porcelain),
            [] as [std::string::String; 0]
        );
        assert_eq!(
            super::map_worktree_workspace_paths(&porcelain)
                .get("feat-auth")
                .map(|w| &w.path),
            Some(&wt)
        );
    }

    #[test]
    fn worktree_mid_rebase_apply_is_not_orphan_and_keeps_its_branch() {
        let dir = TempDir::new().expect("temp dir");
        let wt = linked_worktree_fixture(
            dir.path(),
            &[("rebase-apply/head-name", "refs/heads/feat-am\n")],
        );
        let porcelain = detached_porcelain(&wt);

        assert_eq!(
            super::parse_orphan_worktrees(&porcelain),
            [] as [std::string::String; 0]
        );
        assert_eq!(
            super::map_worktree_workspace_paths(&porcelain)
                .get("feat-am")
                .map(|w| &w.path),
            Some(&wt)
        );
    }

    #[test]
    fn interrupted_merge_and_cherry_pick_are_not_orphans() {
        // Merge and cherry-pick never detach HEAD, but a worktree that is BOTH detached and
        // mid-operation (e.g. a cherry-pick started from a detached HEAD) must not be archived.
        for marker in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "BISECT_LOG",
        ] {
            let dir = TempDir::new().expect("temp dir");
            let wt = linked_worktree_fixture(dir.path(), &[(marker, "deadbeef\n")]);
            assert!(
                super::parse_orphan_worktrees(&detached_porcelain(&wt)).is_empty(),
                "{marker} should suppress the orphan verdict"
            );
        }
    }

    #[test]
    fn genuinely_orphaned_worktree_is_still_reported() {
        let dir = TempDir::new().expect("temp dir");
        // Same fixture, no in-progress marker: the branch really is gone.
        let wt = linked_worktree_fixture(dir.path(), &[]);
        let porcelain = detached_porcelain(&wt);

        assert_eq!(super::parse_orphan_worktrees(&porcelain), vec![wt.clone()]);
        assert!(
            !super::map_worktree_workspace_paths(&porcelain)
                .values()
                .any(|w| w.path == wt)
        );
    }

    #[test]
    fn delete_local_branch_removes_bare_branch() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();

        // Create a branch from current HEAD
        git_cmd(repo.path())
            .args(["branch", "feat-to-delete"])
            .run()
            .expect("Failed to create branch");

        // Verify it exists
        let branches = list_local_branches(repo_path.clone()).unwrap();
        assert!(branches.contains(&"feat-to-delete".to_string()));

        // Delete it
        let result =
            delete_local_branch_impl(&repo_path, "feat-to-delete", "feat-to-delete", false);
        assert!(
            result.is_ok(),
            "delete_local_branch_impl failed: {:?}",
            result
        );

        // Verify it's gone
        let branches = list_local_branches(repo_path).unwrap();
        assert!(!branches.contains(&"feat-to-delete".to_string()));
    }

    #[test]
    fn delete_local_branch_refuses_default_branch() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();

        let default_branch = get_remote_default_branch(&repo_path).unwrap();
        let result = delete_local_branch_impl(&repo_path, &default_branch, &default_branch, false);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .contains("Refusing to delete default branch")
        );
    }

    #[test]
    fn delete_local_branch_with_worktree() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();
        let worktrees_dir = repo.path().join("worktrees");

        // Create a worktree with a new branch
        let config = WorktreeConfig {
            task_name: "wt-to-delete".to_string(),
            base_repo: repo_path.clone(),
            branch: None,
            create_branch: false,
        };
        let wt = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");

        // Verify worktree exists
        assert!(wt.path.exists());

        // Delete via delete_local_branch_impl (default cascade: keep_worktree = false)
        let result = delete_local_branch_impl(&repo_path, &wt.name, &wt.name, false);
        assert!(
            result.is_ok(),
            "delete_local_branch_impl failed: {:?}",
            result
        );

        // Worktree directory should be removed
        assert!(!wt.path.exists(), "Worktree directory should be gone");
    }

    /// Regression test for the "Keep worktree" bug.
    ///
    /// PostMergeCleanupDialog lets the user uncheck the "Archive/Delete worktree"
    /// step (intent: keep the worktree on disk) while leaving the "Delete local
    /// branch" step checked. With `keep_worktree = true`, `delete_local_branch_impl`
    /// must detach the worktree HEAD and remove only the branch ref, leaving the
    /// worktree directory and its files intact.
    #[test]
    fn delete_local_branch_should_preserve_worktree_when_user_keeps_it() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "wt-keep".to_string(),
            base_repo: repo_path.clone(),
            branch: None,
            create_branch: false,
        };
        let wt = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");
        assert!(wt.path.exists(), "precondition: worktree should exist");

        // Simulates PostMergeCleanupDialog flow with the worktree step
        // unchecked but delete-local checked. `keep_worktree = true` must
        // detach the worktree HEAD and remove only the branch ref.
        let result = delete_local_branch_impl(&repo_path, &wt.name, &wt.name, true);
        assert!(
            result.is_ok(),
            "delete_local_branch_impl with keep_worktree=true failed: {:?}",
            result
        );

        assert!(
            wt.path.exists(),
            "Worktree directory was deleted despite keep_worktree=true"
        );

        // Branch ref must be gone
        let branches = list_local_branches(repo_path).unwrap();
        assert!(
            !branches.contains(&wt.name),
            "Branch ref should have been deleted"
        );
    }

    // Catches: a refused `branch -d` leaving the kept worktree on a detached HEAD.
    #[test]
    fn refused_branch_delete_with_kept_worktree_reattaches_the_branch() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();
        let wt_path = crate::test_fixtures::worktree_with(repo.path(), "feat-unmerged", true);
        // Upstream without the branch's commits makes `branch -d` refuse.
        git_cmd(repo.path())
            .args(["branch", "--set-upstream-to=main", "feat-unmerged"])
            .run()
            .or_else(|_| {
                git_cmd(repo.path())
                    .args(["branch", "--set-upstream-to=master", "feat-unmerged"])
                    .run()
            })
            .expect("set upstream");

        let err = delete_local_branch_impl(&repo_path, "feat-unmerged", "feat-unmerged", true)
            .expect_err("branch -d must refuse an unmerged branch");

        assert!(err.contains("stays on the branch"), "{err}");
        let head = git_cmd(&wt_path)
            .args(["symbolic-ref", "--short", "HEAD"])
            .run()
            .expect("worktree HEAD must still be on a branch");
        assert_eq!(head.stdout.trim(), "feat-unmerged");
    }

    // --- list_local_branches tests ---
    // Previously only exercised incidentally as a setup/assertion helper inside the
    // delete_local_branch_* tests above; these cover it directly.

    #[test]
    fn list_local_branches_returns_current_branch_only_in_fresh_repo() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();

        let branches = list_local_branches(repo_path).expect("list_local_branches should succeed");

        assert_eq!(
            branches.len(),
            1,
            "a fresh repo with one commit should have exactly one branch, got: {branches:?}"
        );
    }

    #[test]
    fn list_local_branches_returns_all_branches() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();

        git_cmd(repo.path())
            .args(["branch", "feature-a"])
            .run()
            .expect("create feature-a");
        git_cmd(repo.path())
            .args(["branch", "feature-b"])
            .run()
            .expect("create feature-b");

        let branches = list_local_branches(repo_path).expect("list_local_branches should succeed");

        assert_eq!(
            branches.len(),
            3,
            "expected 3 local branches, got: {branches:?}"
        );
        assert!(branches.contains(&"feature-a".to_string()));
        assert!(branches.contains(&"feature-b".to_string()));
    }

    #[test]
    fn list_local_branches_handles_branch_names_with_slashes() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();

        git_cmd(repo.path())
            .args(["branch", "feature/nested-name"])
            .run()
            .expect("create feature/nested-name");

        let branches = list_local_branches(repo_path).expect("list_local_branches should succeed");

        assert!(
            branches.contains(&"feature/nested-name".to_string()),
            "branch name containing a slash should round-trip correctly, got: {branches:?}"
        );
    }

    #[test]
    fn check_worktree_dirty_clean_worktree() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "clean-wt".to_string(),
            base_repo: repo_path.clone(),
            branch: None,
            create_branch: false,
        };
        let wt = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");

        let dirty = check_worktree_dirty(repo_path, wt.name);
        assert!(dirty.is_ok());
        assert!(!dirty.unwrap(), "Clean worktree should not be dirty");
    }

    #[test]
    fn check_worktree_dirty_with_uncommitted_changes() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();
        let worktrees_dir = repo.path().join("worktrees");

        let config = WorktreeConfig {
            task_name: "dirty-wt".to_string(),
            base_repo: repo_path.clone(),
            branch: None,
            create_branch: false,
        };
        let wt = create_worktree_internal(&worktrees_dir, &config, None)
            .expect("Failed to create worktree");

        // Add an uncommitted file in the worktree
        fs::write(wt.path.join("dirty.txt"), "uncommitted").expect("Failed to write dirty file");

        let dirty = check_worktree_dirty(repo_path, wt.name);
        assert!(dirty.is_ok());
        assert!(
            dirty.unwrap(),
            "Worktree with uncommitted changes should be dirty"
        );
    }

    #[test]
    fn check_worktree_dirty_no_worktree() {
        let repo = setup_test_repo();
        let repo_path = repo.path().to_string_lossy().to_string();

        // Create a branch without a worktree
        git_cmd(repo.path())
            .args(["branch", "bare-branch"])
            .run()
            .expect("Failed to create branch");

        let dirty = check_worktree_dirty(repo_path, "bare-branch".to_string());
        assert!(dirty.is_ok());
        assert!(
            !dirty.unwrap(),
            "Branch without worktree should not be dirty"
        );
    }

    #[test]
    fn run_setup_script_success() {
        let dir = TempDir::new().expect("temp dir");
        let cwd = dir.path().to_string_lossy().to_string();

        let result = run_setup_script("echo hello".to_string(), cwd).expect("should succeed");
        assert_eq!(result["exit_code"], 0);
        assert_eq!(result["stdout"].as_str().unwrap().trim(), "hello");
        assert_eq!(result["stderr"].as_str().unwrap(), "");
    }

    /// A setup script that never finishes must be killed at its deadline, and
    /// the caller must be told so rather than getting a plausible-looking
    /// exit code. `sleep` stands in for the real cases: a script blocked on a
    /// stdin it can never be given, or on a lock nobody releases.
    #[cfg(unix)]
    #[test]
    fn run_shell_script_gives_up_at_the_deadline() {
        let dir = TempDir::new().expect("temp dir");

        let started = std::time::Instant::now();
        let err = run_shell_script("sleep 30", dir.path(), Duration::from_millis(300))
            .expect_err("a script that never finishes must fail");
        let waited = started.elapsed();

        assert!(
            err.contains("timed out"),
            "expected a timeout error, got: {err}"
        );
        assert!(
            waited < Duration::from_secs(5),
            "must not wait for the script; waited {waited:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_shell_script_timeout_kills_what_the_script_started() {
        let dir = TempDir::new().expect("temp dir");
        let pid_file = dir.path().join("child.pid");
        let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());

        run_shell_script(&script, dir.path(), Duration::from_secs(1))
            .expect_err("the script outlives its deadline");

        let pid: u32 = fs::read_to_string(&pid_file)
            .expect("the child wrote its pid")
            .trim()
            .parse()
            .expect("a pid");
        let gone_by = std::time::Instant::now() + Duration::from_secs(5);
        while tuic_core::process_info::is_alive(pid) && std::time::Instant::now() < gone_by {
            std::thread::sleep(Duration::from_millis(20));
        }
        let alive = tuic_core::process_info::is_alive(pid);
        if alive {
            tuic_core::process_info::kill(pid);
        }
        assert!(!alive, "the script's child survived the timeout");
    }

    #[cfg(unix)]
    #[test]
    fn run_shell_script_timeout_gives_the_scripts_children_time_to_clean_up() {
        let dir = TempDir::new().expect("temp dir");
        // The outer shell dies on SIGTERM at once; the inner one needs a moment.
        let script =
            r#"sh -c 'trap "sleep 0.3; echo done > marker; exit" TERM; sleep 30 & wait' & wait"#;

        run_shell_script(script, dir.path(), Duration::from_secs(1))
            .expect_err("the script outlives its deadline");

        assert!(
            dir.path().join("marker").exists(),
            "the child was killed before its TERM handler finished"
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_shell_script_returns_while_a_background_job_holds_its_output() {
        let dir = TempDir::new().expect("temp dir");
        let started = std::time::Instant::now();

        let out = run_shell_script("sleep 8 & echo done", dir.path(), Duration::from_secs(30))
            .expect("the script itself finished");

        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "done");
        assert!(started.elapsed() < Duration::from_secs(6));
    }

    /// The control: a script that finishes inside its deadline is not truncated.
    #[test]
    fn run_shell_script_keeps_output_of_a_script_that_finishes_in_time() {
        let dir = TempDir::new().expect("temp dir");

        let out = run_shell_script("echo alive", dir.path(), Duration::from_secs(30))
            .expect("a fast script must succeed");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "alive");
    }

    #[test]
    fn run_setup_script_failure() {
        let dir = TempDir::new().expect("temp dir");
        let cwd = dir.path().to_string_lossy().to_string();

        let result = run_setup_script("exit 42".to_string(), cwd)
            .expect("should return result even on non-zero exit");
        assert_eq!(result["exit_code"], 42);
    }

    #[test]
    fn run_setup_script_captures_stderr() {
        let dir = TempDir::new().expect("temp dir");
        let cwd = dir.path().to_string_lossy().to_string();

        let result = run_setup_script(fail_with_stderr_script("oops", 1), cwd)
            .expect("should return result");
        assert_eq!(result["exit_code"], 1);
        assert_eq!(result["stderr"].as_str().unwrap().trim(), "oops");
    }

    #[test]
    fn run_setup_script_invalid_cwd() {
        let result = run_setup_script("echo hi".to_string(), "/nonexistent/path/xyz".to_string());
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("does not exist"));
    }

    #[test]
    fn run_setup_script_runs_in_cwd() {
        let dir = TempDir::new().expect("temp dir");
        fs::write(dir.path().join("marker.txt"), "found").expect("write marker");
        let cwd = dir.path().to_string_lossy().to_string();

        let result =
            run_setup_script(print_file_script("marker.txt"), cwd).expect("should succeed");
        assert_eq!(result["exit_code"], 0);
        assert_eq!(result["stdout"].as_str().unwrap().trim(), "found");
    }

    #[test]
    fn run_script_in_dir_succeeds_with_zero_exit() {
        let dir = TempDir::new().expect("temp dir");
        let result = run_script_in_dir("echo hello", dir.path());
        assert!(result.is_ok());
    }

    #[test]
    fn run_script_in_dir_fails_with_nonzero_exit() {
        let dir = TempDir::new().expect("temp dir");
        let result = run_script_in_dir("exit 1", dir.path());
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("exit code 1"));
    }

    #[test]
    fn run_script_in_dir_runs_in_correct_directory() {
        let dir = TempDir::new().expect("temp dir");
        fs::write(dir.path().join("test-file.txt"), "content").expect("write");
        let result = run_script_in_dir(&print_file_script("test-file.txt"), dir.path());
        assert!(result.is_ok());
    }

    #[test]
    fn archive_worktree_runs_archive_script_before_archiving() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");
        let config = WorktreeConfig {
            task_name: "archive-script-test".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: None,
            create_branch: false,
        };
        let _wt = create_worktree_internal(&worktrees_dir, &config, None).expect("create worktree");
        // Script creates a marker file inside the worktree dir; archive should still succeed
        let marker = worktrees_dir.join("archive-marker.txt");
        let script = touch_script(&marker.display().to_string());
        let result = archive_worktree(repo.path(), "archive-script-test", Some(&script));
        assert!(
            result.is_ok(),
            "archive with script should succeed: {:?}",
            result
        );
    }

    #[test]
    fn archive_worktree_blocks_on_failed_script() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");
        let config = WorktreeConfig {
            task_name: "archive-block-test".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: None,
            create_branch: false,
        };
        let wt = create_worktree_internal(&worktrees_dir, &config, None).expect("create worktree");
        // Script exits non-zero — archive should be blocked
        let result = archive_worktree(repo.path(), "archive-block-test", Some("exit 1"));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Archive script failed"));
        // Worktree should still exist (not archived)
        assert!(
            wt.path.exists(),
            "worktree should still exist after failed script"
        );
    }

    #[test]
    fn archive_worktree_skips_empty_script() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");
        let config = WorktreeConfig {
            task_name: "archive-noscript-test".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: None,
            create_branch: false,
        };
        create_worktree_internal(&worktrees_dir, &config, None).expect("create worktree");
        // None script — should proceed normally
        let result = archive_worktree(repo.path(), "archive-noscript-test", None);
        assert!(
            result.is_ok(),
            "archive without script should succeed: {:?}",
            result
        );
    }

    #[test]
    fn free_archive_dest_avoids_clobbering_prior_archives() {
        // The anti-clobber guarantee for archive_worktree: archiving the same
        // branch name again must land on a fresh suffix, never overwrite.
        let tmp = tempfile::tempdir().expect("tempdir");
        let archive_dir = tmp.path().join("__archived");
        fs::create_dir_all(&archive_dir).expect("mkdir archive");

        // No prior archive → base name.
        assert_eq!(
            free_archive_dest(&archive_dir, "dup-branch"),
            archive_dir.join("dup-branch")
        );

        // Prior archive at base name → first free suffix, base left untouched.
        let base = archive_dir.join("dup-branch");
        fs::create_dir_all(&base).expect("mkdir base");
        fs::write(base.join("marker.txt"), "first").expect("write marker");
        assert_eq!(
            free_archive_dest(&archive_dir, "dup-branch"),
            archive_dir.join("dup-branch-2")
        );

        // Base and -2 taken → skips to -3.
        fs::create_dir_all(archive_dir.join("dup-branch-2")).expect("mkdir -2");
        assert_eq!(
            free_archive_dest(&archive_dir, "dup-branch"),
            archive_dir.join("dup-branch-3")
        );

        // Original archive contents are never removed by the picker.
        assert_eq!(
            fs::read_to_string(base.join("marker.txt")).expect("read marker"),
            "first"
        );
    }

    #[test]
    fn test_set_and_get_branch_base() {
        let repo = setup_test_repo();
        let path = repo.path().to_string_lossy().to_string();

        // Initially no base set
        let base = get_branch_base(&path, "main");
        assert!(
            base.is_none(),
            "expected no base initially, got: {:?}",
            base
        );

        // Set a base
        set_branch_base(&path, "main", "develop").unwrap();
        let base = get_branch_base(&path, "main");
        assert_eq!(base, Some("develop".to_string()));

        // Overwrite
        set_branch_base(&path, "main", "origin/main").unwrap();
        let base = get_branch_base(&path, "main");
        assert_eq!(base, Some("origin/main".to_string()));
    }

    #[test]
    fn test_get_branch_bases_batches_all_entries() {
        let repo = setup_test_repo();
        let path = repo.path().to_string_lossy().to_string();

        // No bases set yet -> empty map.
        assert!(get_branch_bases(&path).is_empty());

        // Set bases for several branches (names include a dot and a slash to
        // exercise the prefix/suffix anchoring of the key parser).
        set_branch_base(&path, "main", "develop").unwrap();
        set_branch_base(&path, "feature.x", "main").unwrap();
        set_branch_base(&path, "team/feat", "origin/main").unwrap();

        let bases = get_branch_bases(&path);
        assert_eq!(bases.len(), 3, "expected all 3 bases, got: {bases:?}");
        assert_eq!(bases.get("main").map(String::as_str), Some("develop"));
        assert_eq!(bases.get("feature.x").map(String::as_str), Some("main"));
        assert_eq!(
            bases.get("team/feat").map(String::as_str),
            Some("origin/main")
        );

        // Batch result matches the per-branch reader byte-for-byte.
        for (name, base) in &bases {
            assert_eq!(get_branch_base(&path, name).as_ref(), Some(base));
        }
    }

    // Catches public command wrappers returning an empty/constant name or
    // ignoring an existing collision instead of a valid new branch name.
    #[test]
    fn public_name_commands_return_valid_noncolliding_names_1450() {
        let existing = vec!["xyzzy".to_string()];
        let name = generate_worktree_name_cmd(existing.clone());
        assert_ne!(name, "");
        assert!(!existing.contains(&name));
        assert!(name.rsplit('-').next().unwrap().parse::<u16>().unwrap() < 1000);
        let clone = generate_clone_branch_name_cmd("feat/auth".into(), existing);
        assert!(clone.starts_with("feat-auth--"), "{clone}");
        let repo = setup_test_repo();
        assert!(
            repo.path().canonical_path().unwrap().starts_with(
                tuic_test_support::test_temp_root()
                    .canonical_path()
                    .unwrap()
            )
        );
        for generated in [name, clone] {
            git_cmd(repo.path())
                .args(["check-ref-format", "--branch", &generated])
                .run()
                .unwrap();
        }
    }

    // Catches splitting origin/main at the slash itself or dropping its fetch:
    // the caller must observe a new upstream commit, not the stale tracking tip.
    #[test]
    fn fetch_remote_refreshes_the_requested_tracking_ref_1450() {
        let (_temp, repo, _) = workspace_fixture();
        assert!(
            repo.as_path().canonical_path().unwrap().starts_with(
                tuic_test_support::test_temp_root()
                    .canonical_path()
                    .unwrap()
            )
        );
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let origin = add_origin(&repo);
        let old = rev_at(&repo, "refs/remotes/origin/main").unwrap();
        let writer = repo.parent().unwrap().join("writer");
        git_cmd(repo.parent().unwrap())
            .args([
                "clone",
                "--branch",
                "main",
                &origin.to_string_lossy(),
                &writer.to_string_lossy(),
            ])
            .run()
            .unwrap();
        git_cmd(&writer)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&writer)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(
            &writer,
            "remote.txt",
            "new upstream
",
        );
        git_cmd(&writer)
            .args(["push", "origin", "main"])
            .run()
            .unwrap();
        let expected = rev_at(&writer, "HEAD").unwrap();
        assert_ne!(old, expected);
        fetch_if_remote(&repo.to_string_lossy(), "origin/main").unwrap();
        assert_eq!(rev_at(&repo, "refs/remotes/origin/main").unwrap(), expected);
    }

    #[test]
    fn fetch_if_remote_handles_a_remote_name_containing_a_slash() {
        let src = setup_test_repo();
        git_cmd(src.path())
            .args(["checkout", "-b", "release/1.x"])
            .run()
            .unwrap();
        let repo = setup_test_repo();
        git_cmd(repo.path())
            .args(["remote", "add", "my/fork", &src.path().to_string_lossy()])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["fetch", "my/fork"])
            .run()
            .unwrap();
        commit_file(src.path(), "next.txt", "next\n");
        let expected = rev_at(src.path(), "HEAD").unwrap();
        fetch_if_remote(&repo.path().to_string_lossy(), "my/fork/release/1.x").unwrap();
        assert_eq!(
            rev_at(repo.path(), "refs/remotes/my/fork/release/1.x").unwrap(),
            expected
        );
    }

    #[test]
    fn fetch_if_remote_does_not_guess_between_overlapping_remote_names() {
        let src = setup_test_repo();
        git_cmd(src.path())
            .args(["checkout", "-b", "release/1.x"])
            .run()
            .unwrap();
        let repo = setup_test_repo();
        let url = src.path().to_string_lossy().into_owned();
        git_cmd(repo.path())
            .args(["remote", "add", "my/fork", &url])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["fetch", "my/fork"])
            .run()
            .unwrap();
        // `my` could equally own refs/remotes/my/fork/release/1.x. `git remote
        // add` refuses the overlap, but a hand-edited config can express it.
        git_cmd(repo.path())
            .args(["config", "remote.my.url", &url])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args([
                "config",
                "remote.my.fetch",
                "+refs/heads/*:refs/remotes/my/*",
            ])
            .run()
            .unwrap();
        let old = rev_at(repo.path(), "refs/remotes/my/fork/release/1.x").unwrap();
        commit_file(src.path(), "next.txt", "next\n");
        fetch_if_remote(&repo.path().to_string_lossy(), "my/fork/release/1.x").unwrap();
        assert_eq!(
            rev_at(repo.path(), "refs/remotes/my/fork/release/1.x").unwrap(),
            old,
            "an ambiguous remote/branch split must not fetch"
        );
    }

    #[test]
    fn test_fetch_remote_ref_for_local_is_noop() {
        let repo = setup_test_repo();
        let path = repo.path().to_string_lossy().to_string();

        // A local ref like "main" should not trigger a fetch (no-op)
        let result = fetch_if_remote(&path, "main");
        assert!(result.is_ok(), "local ref should not fail: {:?}", result);
    }

    #[test]
    fn test_fetch_local_branch_with_slash_is_noop() {
        let repo = setup_test_repo();
        let path = repo.path().to_string_lossy().to_string();

        // A local branch name can legitimately contain a slash (e.g. Jira-style
        // "POC-0001/merge-radar"). It must NOT be mistaken for a remote ref and
        // fetched — otherwise git treats "POC-0001" as a remote and fails.
        git_cmd(repo.path())
            .args(["branch", "POC-0001/merge-radar"])
            .run()
            .expect("Failed to create slashed local branch");

        let result = fetch_if_remote(&path, "POC-0001/merge-radar");
        assert!(
            result.is_ok(),
            "slashed local branch should be a no-op, not a failed fetch: {:?}",
            result
        );
    }

    /// A fetch that never answers must be killed at its deadline, not waited on.
    ///
    /// The remote is an `ext::` transport helper that only sleeps, so the hang
    /// is deterministic and needs no network — and, like a real credential
    /// helper, the sleeper is a grandchild holding git's pipes open, which is
    /// the case `output_with_deadline` refuses to join on.
    ///
    /// Unix only: the helper is `sleep`.
    #[cfg(unix)]
    #[test]
    fn fetch_if_remote_gives_up_at_the_deadline() {
        let repo = setup_test_repo();
        let path = repo.path().to_string_lossy().to_string();

        git_cmd(repo.path())
            .args(["remote", "add", "origin", "ext::sleep 45"])
            .run()
            .expect("add the hanging remote");
        // git refuses the ext transport unless the repo opts in.
        git_cmd(repo.path())
            .args(["config", "protocol.ext.allow", "always"])
            .run()
            .expect("allow the ext transport");
        // fetch_if_remote only fetches a ref that resolves under refs/remotes/.
        git_cmd(repo.path())
            .args(["update-ref", "refs/remotes/origin/main", "HEAD"])
            .run()
            .expect("create the remote-tracking ref");

        // Zombies owned by this process BEFORE the fetch. Under `cargo nextest`
        // this is always empty — one process per test — but under `cargo test`
        // every test in the binary is a thread of the SAME process, so other
        // tests' unreaped children are counted too. Comparing against a
        // baseline instead of against zero is what makes the assertion below
        // mean "this fetch leaked a zombie" under either runner.
        let zombies_before = own_zombie_pids();

        // Off-thread behind a hard receive deadline: an unwired timeout means
        // the call never returns, and this must report that rather than hang
        // the suite on it.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(fetch_if_remote(&path, "origin/main"));
        });
        let result = rx
            .recv_timeout(FETCH_TIMEOUT + std::time::Duration::from_secs(30))
            .expect("fetch_if_remote must return — its deadline is not wired");

        let err = result.expect_err("a fetch that never answers must fail");
        assert!(
            err.contains("timed out"),
            "expected a timeout error, got: {err}"
        );

        // The killed git must be reaped, not left as a zombie of this process.
        let leaked: Vec<u32> = own_zombie_pids()
            .into_iter()
            .filter(|pid| !zombies_before.contains(pid))
            .collect();
        assert!(
            leaked.is_empty(),
            "the timed-out git was left as a zombie child: {leaked:?}"
        );
    }

    /// PIDs of this process's children currently in the zombie state.
    ///
    /// Returns pids rather than a count so a caller can diff two samples: a
    /// count would report "2 before, 2 after" as unchanged even if one child
    /// had been reaped and a different one leaked in the same window.
    ///
    /// Unix-only, like its caller: the zombie state is POSIX, and without the
    /// gate this is dead code the Windows job warns about. Read natively
    /// (`tuic_core::process_info`), never by exec'ing `ps`: sandboxed hosts
    /// refuse to run the setuid `ps`, which used to fail this test there.
    #[cfg(unix)]
    fn own_zombie_pids() -> Vec<u32> {
        tuic_core::process_info::zombie_children(std::process::id())
            .expect("list this process's zombie children")
    }

    /// End-to-end companion to `test_fetch_local_branch_with_slash_is_noop`:
    /// the user-facing "Create Branch from <slashed local branch>" flow reaches
    /// `fetch_if_remote` through `create_worktree_internal`'s start-point, so the
    /// no-op must hold at the caller too — not just in the helper.
    #[test]
    fn test_create_worktree_from_slashed_local_start_point_succeeds() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        git_cmd(repo.path())
            .args(["branch", "POC-0001/merge-radar"])
            .run()
            .expect("Failed to create slashed local branch");

        let config = WorktreeConfig {
            task_name: "from-slashed-base".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("POC-0002/derived".to_string()),
            create_branch: true,
        };

        let result =
            create_worktree_internal(&worktrees_dir, &config, Some("POC-0001/merge-radar"));
        assert!(
            result.is_ok(),
            "slashed local start-point must not be fetched as a remote: {:?}",
            result
        );
        assert_eq!(
            result.unwrap().branch,
            Some("POC-0002/derived".to_string()),
            "new branch should be created from the slashed local base"
        );
    }

    /// Get the current branch name in a test repo (could be main or master)
    fn current_branch(repo: &TempDir) -> String {
        let out = git_cmd(repo.path())
            .args(["branch", "--show-current"])
            .run()
            .expect("Failed to get current branch");
        out.stdout.trim().to_string()
    }

    #[test]
    fn test_create_branch_persists_base_ref() {
        let repo = setup_test_repo();
        let path = repo.path().to_string_lossy().to_string();
        let default_branch = current_branch(&repo);

        // Create branch with a start_point
        crate::git::create_branch_impl(&path, "feature-x", Some(&default_branch), false).unwrap();

        // Base ref should be persisted
        let base = get_branch_base(&path, "feature-x");
        assert_eq!(base, Some(default_branch));
    }

    #[test]
    fn test_create_worktree_persists_base_ref() {
        let repo = setup_test_repo();
        let default_branch = current_branch(&repo);
        let worktrees_dir = repo.path().join("worktrees");
        let config = WorktreeConfig {
            task_name: "persist-base-test".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("persist-base-test".to_string()),
            create_branch: true,
        };
        create_worktree_internal(&worktrees_dir, &config, Some(&default_branch)).unwrap();

        let base = get_branch_base(&repo.path().to_string_lossy(), "persist-base-test");
        assert_eq!(base, Some(default_branch));
    }

    /// A `post-checkout` hook script kept in the build directory and rewritten
    /// only when its content is wrong, so every run execs the *same* inode.
    ///
    /// macOS scans each never-before-seen executable inode on its first exec.
    /// Two independent effects stack, and measuring only one of them misleads
    /// (both of us did, from opposite directions, before pairing the samples).
    ///
    /// 1. A **persistent** penalty on `/var/folders/…/T` — `$TMPDIR`, which is
    ///    exactly where `TempDir` lands. Paired alternating samples, fresh inode
    ///    each time, 2026-09-06: `$TMPDIR` 0.685s / 0.359s against `/tmp` 0.250s
    ///    / 0.233s and `~/Gits/.tmp` 0.263s / 0.238s in the same seconds.
    /// 2. An **episodic** scanner backlog that lifts the floor everywhere for
    ///    minutes at a time, and amplifies (1) enormously while it lasts: the
    ///    same pairing during a backlog gave `$TMPDIR` 191-393s against `/tmp`
    ///    1.9-4.5s. A 120s+ outlier is what first surfaced this test.
    ///
    /// How the two combine is NOT settled: a plain multiplicative model predicts
    /// ~9s for `$TMPDIR` under the backlog above and 393s was measured, so the
    /// interaction looks superlinear — which would mean the penalty is worst
    /// exactly when the suite is busiest. Pinning that down costs 400-second
    /// samples and changes no remedy, so it is left open on purpose.
    ///
    /// So a single timing sample proves nothing, and neither variable is worth
    /// chasing. What is stable is the caching: a re-exec of an already-scanned
    /// inode is ~0.01s, and the cache is keyed on the *inode*, so a symlink to a
    /// warm script is free while a byte-identical copy is not. Minting a hook
    /// into a fresh `TempDir` per run re-rolls both dice every run; pointing at
    /// one stable file removes the exec from the lottery under either model.
    #[cfg(unix)]
    fn shared_post_checkout_hook() -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        const BODY: &[u8] = b"#!/bin/sh\ntouch .hook-ran\n";

        // with-test-tmp.sh removes each run's temp root. Keep the executable
        // in its stable parent so later runs reuse the scanned inode.
        let dir = tuic_test_support::test_temp_root()
            .parent()
            .expect("test temp root has a parent")
            .join("tuic-git/test-hooks");
        fs::create_dir_all(&dir).expect("create shared hook dir");
        let hook = dir.join("post-checkout");

        if fs::read(&hook).ok().as_deref() != Some(BODY) {
            // Stage and rename so a concurrent run can never exec a partial file.
            let staged = dir.join(format!("post-checkout.{}.tmp", std::process::id()));
            fs::write(&staged, BODY).expect("write shared hook");
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))
                .expect("chmod shared hook");
            fs::rename(&staged, &hook).expect("install shared hook");
        }
        hook
    }

    // Verify that post-checkout hooks still run after `git worktree add --quiet`.
    // --quiet only suppresses git's own checkout progress lines, not hooks.
    #[test]
    #[cfg(unix)]
    fn test_create_worktree_runs_post_checkout_hook() {
        let repo = setup_test_repo();
        let worktrees_dir = repo.path().join("worktrees");

        // Symlink rather than copy: git resolves it and execs the shared inode,
        // so the hook still installs at the canonical path real users use, with
        // no per-run exec scan. See `shared_post_checkout_hook`.
        let hooks_dir = repo.path().join(".git/hooks");
        fs::create_dir_all(&hooks_dir).unwrap();
        std::os::unix::fs::symlink(shared_post_checkout_hook(), hooks_dir.join("post-checkout"))
            .unwrap();

        let config = WorktreeConfig {
            task_name: "hook-run-test".to_string(),
            base_repo: repo.path().to_string_lossy().to_string(),
            branch: Some("hook-run-test".to_string()),
            create_branch: true,
        };
        create_worktree_internal(&worktrees_dir, &config, None).unwrap();

        let worktree_path = worktrees_dir.join("hook-run-test");
        assert!(
            worktree_path.join(".hook-ran").exists(),
            "post-checkout hook did not run — --quiet must not suppress hooks"
        );
    }

    #[test]
    fn test_list_base_ref_options_returns_structured_refs() {
        let repo = setup_test_repo();
        let path = repo.path().to_string_lossy().to_string();

        // Create extra local branches
        git_cmd(repo.path())
            .args(["branch", "feature-a"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["branch", "feature-b"])
            .run()
            .unwrap();

        let refs = list_base_ref_options(path).unwrap();

        // Should have at least the default + 2 feature branches
        assert!(
            refs.len() >= 3,
            "expected at least 3 refs, got {}",
            refs.len()
        );

        // First ref should be the default branch, flagged is_default
        let default_ref = &refs[0];
        assert!(
            default_ref.is_default,
            "first ref should be the default branch"
        );
        assert_eq!(default_ref.kind, "local");

        // All refs should have non-empty names
        for r in &refs {
            assert!(!r.name.is_empty(), "ref name should not be empty");
            assert!(
                r.kind == "local" || r.kind == "remote",
                "kind should be local or remote"
            );
        }

        // feature-a and feature-b should be present as local
        let names: Vec<&str> = refs.iter().map(|r| r.name.as_str()).collect();
        assert!(names.contains(&"feature-a"), "feature-a should be in refs");
        assert!(names.contains(&"feature-b"), "feature-b should be in refs");

        // No origin/HEAD should appear
        assert!(
            !names.contains(&"origin/HEAD"),
            "origin/HEAD should be filtered out"
        );
    }

    #[test]
    fn test_list_base_ref_options_includes_remote_refs() {
        let repo = setup_test_repo();
        let path_str = repo.path().to_string_lossy().to_string();

        // Create a bare remote and push to it to get remote tracking refs
        let remote_dir = TempDir::new().unwrap();
        git_cmd(remote_dir.path())
            .args(["init", "--bare"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args([
                "remote",
                "add",
                "origin",
                &remote_dir.path().to_string_lossy(),
            ])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["push", "-u", "origin", "main"])
            .run()
            .or_else(|_| {
                git_cmd(repo.path())
                    .args(["push", "-u", "origin", "master"])
                    .run()
            })
            .unwrap();

        // Create a remote-only branch
        git_cmd(repo.path())
            .args(["branch", "remote-only"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["push", "origin", "remote-only"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["branch", "-D", "remote-only"])
            .run()
            .unwrap();

        // Fetch so we have remote tracking refs
        git_cmd(repo.path())
            .args(["fetch", "origin"])
            .run()
            .unwrap();

        let refs = list_base_ref_options(path_str).unwrap();

        // Should include remote refs
        let remote_refs: Vec<&BaseRefOption> = refs.iter().filter(|r| r.kind == "remote").collect();
        assert!(
            !remote_refs.is_empty(),
            "should include remote refs, got: {:?}",
            refs
        );

        // origin/remote-only should appear as remote
        let names: Vec<&str> = refs.iter().map(|r| r.name.as_str()).collect();
        assert!(
            names.contains(&"origin/remote-only"),
            "origin/remote-only should be in refs, got: {:?}",
            names
        );
    }

    #[test]
    fn list_base_ref_options_skips_remote_head_symrefs_in_a_real_clone() {
        let repo = setup_test_repo();
        let bare = tempfile::tempdir().unwrap();
        git_cmd(bare.path())
            .args(["clone", "--bare", &repo.path().to_string_lossy(), "."])
            .run()
            .unwrap();
        let work = tempfile::tempdir().unwrap();
        let w = work.path();
        git_cmd(w)
            .args(["clone", &bare.path().to_string_lossy(), "."])
            .run()
            .unwrap();
        for name in ["upstream", "nohead"] {
            git_cmd(w)
                .args(["remote", "add", name, &bare.path().to_string_lossy()])
                .run()
                .unwrap();
            git_cmd(w).args(["fetch", name]).run().unwrap();
            git_cmd(w)
                .args(["remote", "set-head", name, "-a"])
                .run()
                .unwrap();
        }
        // A remote with no HEAD symref at all.
        git_cmd(w)
            .args(["remote", "set-head", "nohead", "-d"])
            .run()
            .unwrap();
        // A local branch whose name looks like a remote ref.
        git_cmd(w)
            .args(["branch", "origin-like/feature"])
            .run()
            .unwrap();
        git_cmd(w).args(["branch", "feature/HEAD"]).run().unwrap();

        let refs = list_base_ref_options(w.to_string_lossy().into_owned()).unwrap();
        let names: Vec<&str> = refs.iter().map(|r| r.name.as_str()).collect();
        for phantom in ["origin", "upstream", "nohead"] {
            assert!(
                !names.contains(&phantom),
                "phantom {phantom} leaked: {names:?}"
            );
        }
        assert!(
            names.contains(&"upstream/main") || names.contains(&"upstream/master"),
            "{names:?}"
        );
        assert!(names.contains(&"origin-like/feature"));
        assert!(
            refs.iter()
                .any(|r| r.name == "feature/HEAD" && r.kind == "local"),
            "{names:?}"
        );
    }

    // ── linked workspace creation and warming ─────────────────────────────

    fn workspace_fixture() -> (TempDir, PathBuf, PathBuf) {
        workspace_fixture_at(TempDir::new().expect("temp dir"))
    }

    fn orphan_workspace_fixture() -> (TempDir, PathBuf, PathBuf) {
        workspace_fixture_at(
            TempDir::new_in(tuic_test_support::non_temporary_fixture_root())
                .expect("non-temporary worktree fixture"),
        )
    }

    fn workspace_fixture_at(temp: TempDir) -> (TempDir, PathBuf, PathBuf) {
        let repo = temp.path().join("repo");
        let workspaces = temp.path().join("repo__wt");
        fs::create_dir_all(&repo).expect("repo dir");
        git_cmd(&repo).args(["init"]).run().expect("git init");
        git_cmd(&repo)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .expect("git email");
        git_cmd(&repo)
            .args(["config", "user.name", "Test"])
            .run()
            .expect("git name");
        fs::write(repo.join("README.md"), "base\n").expect("tracked file");
        git_cmd(&repo).args(["add", "."]).run().expect("git add");
        git_cmd(&repo)
            .args(["commit", "-m", "initial"])
            .run()
            .expect("git commit");
        (temp, repo, workspaces)
    }

    #[test]
    fn create_workspace_always_returns_a_linked_worktree() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let config = WorktreeConfig {
            task_name: "feature".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("feature".into()),
            create_branch: true,
        };
        let created = create_workspace_with(&workspaces, &config, None, |_, _| {
            crate::cow::WarmingReport::default()
        })
        .expect("linked workspace");

        assert_eq!(created.kind, WorkspaceKind::Worktree);
        assert_eq!(created.workspace_id, "feature");
        assert!(created.path.join(".git").is_file());
    }

    #[test]
    fn create_workspace_reports_best_effort_warming() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let config = WorktreeConfig {
            task_name: "warm".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("warm".into()),
            create_branch: true,
        };
        let created = create_workspace_with(&workspaces, &config, None, |_, _| {
            crate::cow::WarmingReport {
                warmed: 2,
                warnings: vec!["one cache stayed cold".into()],
            }
        })
        .expect("linked workspace");

        assert_eq!(created.warmed_directories, 2);
        assert_eq!(created.warnings, vec!["one cache stayed cold"]);
    }

    #[cfg(unix)]
    #[test]
    fn removing_a_workspace_unlinks_shared_stores_without_touching_the_parent() {
        let (_temp, repo, workspaces) = workspace_fixture();
        fs::write(repo.join(".gitignore"), "stories\nplans\nideas\n").unwrap();
        git_cmd(&repo).args(["add", ".gitignore"]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "ignore stores"])
            .run()
            .unwrap();
        fs::create_dir(repo.join("stories")).unwrap();
        fs::write(repo.join("stories").join("keep.md"), "parent story").unwrap();
        let config = WorktreeConfig {
            task_name: "shared-remove".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("shared-remove".into()),
            create_branch: true,
        };
        let created = create_workspace_with(&workspaces, &config, None, |_, _| {
            crate::cow::WarmingReport::default()
        })
        .expect("linked workspace");
        assert!(
            fs::symlink_metadata(created.path.join("stories"))
                .unwrap()
                .file_type()
                .is_symlink()
        );

        remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "shared-remove",
            false,
            None,
            false,
        )
        .expect("an ignored store link must not make the workspace dirty");

        assert!(!created.path.exists(), "workspace directory removed");
        assert_eq!(
            fs::read_to_string(repo.join("stories").join("keep.md")).unwrap(),
            "parent story"
        );
    }

    #[cfg(unix)]
    #[test]
    fn create_workspace_links_existing_shared_stores_to_the_parent() {
        let (_temp, repo, workspaces) = workspace_fixture();
        fs::write(repo.join(".gitignore"), "stories\n").unwrap();
        git_cmd(&repo).args(["add", ".gitignore"]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "ignore shared store"])
            .run()
            .unwrap();
        fs::create_dir(repo.join("stories")).unwrap();
        fs::write(repo.join("stories/active.md"), "shared").unwrap();
        let config = WorktreeConfig {
            task_name: "shared-stores".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("shared-stores".into()),
            create_branch: true,
        };

        let created = create_workspace_with(&workspaces, &config, None, |_, _| {
            crate::cow::WarmingReport::default()
        })
        .expect("linked workspace");

        assert!(
            fs::symlink_metadata(created.path.join("stories"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            tuic_ipc::paths::canonical_path(created.path.join("stories/active.md")).unwrap(),
            tuic_ipc::paths::canonical_path(repo.join("stories/active.md")).unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn shared_store_directory_ignores_do_not_leave_symlink_dirt() {
        let (_temp, repo, workspaces) = workspace_fixture();
        fs::write(repo.join(".gitignore"), "stories/\nplans/\nideas/\n").unwrap();
        git_cmd(&repo).args(["add", ".gitignore"]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "ignore stores"])
            .run()
            .unwrap();
        for store in SHARED_WORKTREE_STORES {
            fs::create_dir(repo.join(store)).unwrap();
            fs::write(repo.join(store).join("active.md"), "shared").unwrap();
        }
        let config = WorktreeConfig {
            task_name: "shared-ignore".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("shared-ignore".into()),
            create_branch: true,
        };
        let created = create_workspace_unwarmed(&workspaces, &config, None).unwrap();
        assert!(created.warnings.is_empty(), "{:?}", created.warnings);
        for store in SHARED_WORKTREE_STORES {
            assert!(
                fs::symlink_metadata(created.path.join(store))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
        }
        assert_eq!(
            git_cmd(&created.path)
                .args(["status", "--porcelain"])
                .run()
                .unwrap()
                .stdout,
            ""
        );
        // Repeated linking must not duplicate excludes or replace an existing link.
        let exclude = repo.join(".git/info/exclude");
        let before = fs::read(&exclude).unwrap();
        assert_eq!(link_shared_stores(&repo, &created.path).len(), 3);
        assert_eq!(fs::read(exclude).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn shared_store_unignored_main_files_stay_visible_without_dirty_links() {
        let (_temp, repo, workspaces) = workspace_fixture();
        fs::create_dir(repo.join("stories")).unwrap();
        fs::write(repo.join("stories/active.md"), "real untracked story").unwrap();
        let config = WorktreeConfig {
            task_name: "unignored-store".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("unignored-store".into()),
            create_branch: true,
        };
        let created = create_workspace_unwarmed(&workspaces, &config, None).unwrap();
        assert_eq!(
            git_cmd(&repo)
                .args(["status", "--porcelain", "--untracked-files=all"])
                .run()
                .unwrap()
                .stdout,
            "?? stories/active.md\n"
        );
        assert_eq!(
            git_cmd(&created.path)
                .args(["status", "--porcelain"])
                .run()
                .unwrap()
                .stdout,
            ""
        );
        assert!(!created.path.join("stories").exists());
        assert_eq!(created.warnings.len(), 1);
        assert!(created.warnings[0].contains("not ignored"));
    }

    #[cfg(unix)]
    #[test]
    fn shared_store_worktree_negation_does_not_create_untracked_link() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let config = WorktreeConfig {
            task_name: "negated-store".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("negated-store".into()),
            create_branch: true,
        };
        let created = create_workspace_unwarmed(&workspaces, &config, None).unwrap();
        fs::write(repo.join(".gitignore"), "stories/\n").unwrap();
        fs::create_dir(repo.join("stories")).unwrap();
        fs::write(created.path.join(".gitignore"), "!stories\n").unwrap();
        let warnings = link_shared_stores(&repo, &created.path);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("not ignored in the worktree"));
        assert!(!created.path.join("stories").exists());
    }

    #[cfg(unix)]
    #[test]
    fn shared_store_existing_checkout_files_are_not_replaced() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let config = WorktreeConfig {
            task_name: "existing-store".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("existing-store".into()),
            create_branch: true,
        };
        let created = create_workspace_unwarmed(&workspaces, &config, None).unwrap();
        fs::create_dir(repo.join("stories")).unwrap();
        fs::create_dir(created.path.join("stories")).unwrap();
        fs::write(created.path.join("stories/local.md"), "keep").unwrap();
        assert!(link_shared_stores(&repo, &created.path)[0].contains("already exists"));
        assert_eq!(
            fs::read_to_string(created.path.join("stories/local.md")).unwrap(),
            "keep"
        );
        assert!(
            !fs::symlink_metadata(created.path.join("stories"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn create_workspace_initializes_submodules_from_the_parent_checkout() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let module = repo.parent().unwrap().join("module");
        fs::create_dir(&module).unwrap();
        git_cmd(&module).args(["init"]).run().unwrap();
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        fs::write(module.join("sidecar.txt"), "local object").unwrap();
        git_cmd(&module).args(["add", "."]).run().unwrap();
        git_cmd(&module)
            .args(["commit", "-m", "module"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                &module.to_string_lossy(),
                "modules/local",
            ])
            .run()
            .unwrap();
        git_cmd(&repo).args(["add", "."]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "submodule"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args([
                "config",
                "--file",
                ".gitmodules",
                "submodule.modules/local.url",
                "/missing/remote",
            ])
            .run()
            .unwrap();
        git_cmd(&repo).args(["add", ".gitmodules"]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "unavailable remote"])
            .run()
            .unwrap();

        let config = WorktreeConfig {
            task_name: "local-submodule".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("local-submodule".into()),
            create_branch: true,
        };
        let created = create_workspace_with(&workspaces, &config, None, |_, _| {
            crate::cow::WarmingReport::default()
        })
        .unwrap();

        assert!(created.warnings.is_empty(), "{:#?}", created.warnings);
        assert_eq!(
            fs::read_to_string(created.path.join("modules/local/sidecar.txt")).unwrap(),
            "local object"
        );
    }

    #[test]
    fn create_workspace_reports_an_unavailable_submodule_as_a_warning() {
        let (_temp, repo, workspaces) = workspace_fixture();
        fs::write(
            repo.join(".gitmodules"),
            "[submodule \"missing\"]\n\tpath = modules/missing\n\turl = /missing/remote\n",
        )
        .unwrap();
        git_cmd(&repo)
            .args([
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,1111111111111111111111111111111111111111,modules/missing",
            ])
            .run()
            .unwrap();
        git_cmd(&repo).args(["add", ".gitmodules"]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "missing submodule"])
            .run()
            .unwrap();
        let config = WorktreeConfig {
            task_name: "missing-submodule".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("missing-submodule".into()),
            create_branch: true,
        };

        let created = create_workspace_with(&workspaces, &config, None, |_, _| {
            crate::cow::WarmingReport::default()
        })
        .unwrap();

        assert!(
            created.warnings.iter().any(|warning| {
                warning.contains("modules/missing") && warning.contains("could not initialize")
            }),
            "warnings: {:?}",
            created.warnings
        );
    }

    #[cfg(unix)]
    #[test]
    fn submodule_remote_fallback_gives_up_at_its_deadline() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        fs::write(
            repo.join(".gitmodules"),
            "[submodule \"hanging\"]\n\tpath = modules/hanging\n\turl = ext::sleep 12\n",
        )
        .unwrap();
        git_cmd(&repo)
            .args([
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,1111111111111111111111111111111111111111,modules/hanging",
            ])
            .run()
            .unwrap();
        git_cmd(&repo).args(["add", ".gitmodules"]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "hanging submodule"])
            .run()
            .unwrap();
        let worktree = add_worktree(&repo, "submodule-timeout");
        let (tx, rx) = std::sync::mpsc::channel();
        let source = repo.clone();
        std::thread::spawn(move || {
            // Git's submodule child refuses `ext` even when the repository
            // config allows it, so the opt-in is granted on this call's own
            // subprocess (see `initialize_submodules_with_allowed_protocol`)
            // rather than the process environment.
            let warnings =
                initialize_submodules_with_allowed_protocol(&source, &worktree, Some("ext"));
            let _ = tx.send(warnings);
        });
        let warnings = rx
            .recv_timeout(FETCH_TIMEOUT + Duration::from_secs(30))
            .expect("submodule fallback must return within its deadline");
        assert!(
            warnings.iter().any(|warning| warning.contains("timed out")),
            "{warnings:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn submodule_remote_fallback_does_not_block_concurrent_file_transport() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        fs::write(
            repo.join(".gitmodules"),
            "[submodule \"hanging\"]\n\tpath = modules/hanging\n\turl = ext::sleep 12\n",
        )
        .unwrap();
        git_cmd(&repo)
            .args([
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,1111111111111111111111111111111111111111,modules/hanging",
            ])
            .run()
            .unwrap();
        git_cmd(&repo).args(["add", ".gitmodules"]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "hanging submodule"])
            .run()
            .unwrap();
        let worktree = add_worktree(&repo, "submodule-isolation");
        let source = repo.clone();
        let done = Arc::new(AtomicU64::new(0));
        let done_writer = Arc::clone(&done);
        let fallback = std::thread::spawn(move || {
            let warnings =
                initialize_submodules_with_allowed_protocol(&source, &worktree, Some("ext"));
            done_writer.store(1, Ordering::SeqCst);
            warnings
        });

        // While the fallback subprocess is granted `ext` for its own submodule
        // update, hammer an unrelated file-protocol git call from this thread.
        // It must never observe the override: it is scoped to the fallback's
        // own subprocess, not leaked into the process environment.
        let mut failures = Vec::new();
        while done.load(Ordering::SeqCst) == 0 {
            if let Err(error) = git_cmd(&repo)
                .args([
                    "-c",
                    "protocol.file.allow=always",
                    "ls-remote",
                    &repo.to_string_lossy(),
                ])
                .run()
            {
                failures.push(error.to_string());
            }
        }

        fallback
            .join()
            .expect("submodule fallback thread must not panic");

        assert!(
            failures.is_empty(),
            "an ext-only override for one submodule fallback must not block concurrent file-protocol git calls: {failures:?}"
        );
    }

    #[test]
    fn pending_warm_instructions_do_not_claim_the_workspace_is_cold() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let config = WorktreeConfig {
            task_name: "pending-warm".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("pending-warm".into()),
            create_branch: true,
        };
        let workspace = create_workspace_unwarmed(&workspaces, &config, None).unwrap();

        let instructions = workspace.instruction_payload_pending();

        assert_eq!(instructions["warm_artifacts"]["status"], "pending");
        let note = instructions["warm_artifacts"]["note"].as_str().unwrap();
        assert!(note.contains("GET /worktrees/paths"), "{note}");
        assert!(!note.contains("No build output"), "{note}");
        assert!(!note.contains("build to set up"), "{note}");
    }

    #[test]
    fn ipc_create_response_reports_pending_warm_state() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let config = WorktreeConfig {
            task_name: "ipc-pending".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("ipc-pending".into()),
            create_branch: true,
        };
        let workspace = create_workspace_unwarmed(&workspaces, &config, None).unwrap();
        let response = ipc_worktree_response(&workspace, &repo.to_string_lossy());
        assert_eq!(
            response["instructions"]["warm_artifacts"]["status"],
            "pending"
        );
    }

    #[test]
    fn instructions_report_failed_warming() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let config = WorktreeConfig {
            task_name: "failed-warm".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("failed-warm".into()),
            create_branch: true,
        };
        let mut workspace = create_workspace_unwarmed(&workspaces, &config, None).unwrap();
        workspace.warnings.push("copy failed".into());
        let payload = workspace.instruction_payload();
        assert_eq!(payload["warm_artifacts"]["status"], "failed");
        assert!(
            payload["warm_artifacts"]["reason"]
                .as_str()
                .unwrap()
                .contains("copy failed")
        );
    }

    #[test]
    fn workspace_payload_states_linked_isolation_and_clean_tracked_state() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let config = WorktreeConfig {
            task_name: "payload".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("payload".into()),
            create_branch: true,
        };
        let created = create_workspace_with(&workspaces, &config, None, |_, _| {
            crate::cow::WarmingReport::default()
        })
        .expect("linked workspace");
        let payload = created.instruction_payload();

        assert_eq!(payload["kind"], "worktree");
        assert_eq!(payload["state"]["carried_over"], 0);
        assert!(
            payload["isolation"]
                .as_str()
                .unwrap()
                .contains("linked worktree")
        );
        assert_eq!(payload["warm_artifacts"]["warmed_directories"], 0);
    }

    /// Add a linked worktree on a new branch and return its path.
    fn add_worktree(repo: &Path, branch: &str) -> PathBuf {
        let path = repo.parent().expect("parent").join(branch);
        git_cmd(repo)
            .args([
                "worktree",
                "add",
                "-b",
                branch,
                &path.to_string_lossy(),
                "HEAD",
            ])
            .run()
            .expect("git worktree add");
        path
    }

    fn add_populated_submodule(repo: &Path) {
        let module = repo.parent().unwrap().join("module-source");
        fs::create_dir(&module).unwrap();
        git_cmd(&module).args(["init"]).run().unwrap();
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "module.txt", "committed module content\n");
        git_cmd(repo)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                &module.to_string_lossy(),
                "modules/local",
            ])
            .run()
            .unwrap();
        git_cmd(repo).args(["add", "."]).run().unwrap();
        git_cmd(repo)
            .args(["commit", "-m", "add submodule"])
            .run()
            .unwrap();
    }

    #[test]
    fn clean_populated_submodule_allows_non_force_removal() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let worktree = add_worktree(&repo, "clean-module");
        git_cmd(&worktree)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();

        remove_worktree_by_workspace_id(&repo.to_string_lossy(), "clean-module", true, None, false)
            .expect("a clean populated submodule can be safely removed");
        assert!(!worktree.exists());
    }

    #[test]
    fn merged_submodule_commit_survives_non_force_worktree_removal() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let worktree = add_worktree(&repo, "module-commit");
        git_cmd(&worktree)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = worktree.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "local-only.txt", "only in this worktree\n");
        let submodule_oid = rev_at(&module, "HEAD").unwrap();
        git_cmd(&worktree)
            .args(["add", "modules/local"])
            .run()
            .unwrap();
        git_cmd(&worktree)
            .args(["commit", "-m", "advance gitlink"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args([
                "merge",
                "--no-ff",
                "module-commit",
                "-m",
                "merge module commit",
            ])
            .run()
            .unwrap();
        assert_eq!(dirty_files_at(&worktree).unwrap(), 0);
        assert!(
            git_cmd(&worktree)
                .args(["submodule", "status"])
                .run()
                .unwrap()
                .stdout
                .starts_with(' ')
        );
        assert!(
            git_cmd(&repo.join("modules/local"))
                .args(["cat-file", "-e", &submodule_oid])
                .run()
                .is_err()
        );

        remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "module-commit",
            true,
            None,
            false,
        )
        .unwrap();
        assert!(
            git_cmd(&repo.join("modules/local"))
                .args(["cat-file", "-e", &submodule_oid])
                .run()
                .is_ok(),
            "removal must preserve the submodule object in the main module repository"
        );
    }

    #[test]
    fn clean_submodule_local_branch_and_stash_survive_removal() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let worktree = add_worktree(&repo, "module-refs");
        git_cmd(&worktree)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = worktree.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        let original = rev_at(&module, "HEAD").unwrap();
        git_cmd(&module)
            .args(["switch", "-c", "local-only"])
            .run()
            .unwrap();
        commit_file(&module, "local-ref.txt", "local ref\n");
        let local_oid = rev_at(&module, "HEAD").unwrap();
        git_cmd(&module)
            .args(["checkout", "--detach", &original])
            .run()
            .unwrap();
        fs::write(module.join("module.txt"), "stash-only\n").unwrap();
        git_cmd(&module)
            .args(["stash", "push", "-m", "test stash"])
            .run()
            .unwrap();
        let stash_oid = rev_at(&module, "refs/stash").unwrap();
        assert_eq!(dirty_files_at(&worktree).unwrap(), 0);

        remove_worktree_by_workspace_id(&repo.to_string_lossy(), "module-refs", true, None, false)
            .unwrap();
        let main_module = repo.join("modules/local");
        for oid in [local_oid, stash_oid] {
            assert!(
                git_cmd(&main_module)
                    .args(["cat-file", "-e", &oid])
                    .run()
                    .is_ok(),
                "lost submodule ref object {oid}"
            );
        }
    }

    #[test]
    fn uninitialized_submodule_does_not_block_non_force_removal() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let worktree = add_worktree(&repo, "uninitialized-module");
        assert!(
            git_cmd(&worktree)
                .args(["submodule", "status"])
                .run()
                .unwrap()
                .stdout
                .starts_with('-')
        );
        remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "uninitialized-module",
            true,
            None,
            false,
        )
        .unwrap();
        assert!(!worktree.exists());
    }

    #[test]
    fn preservation_succeeds_when_the_worktree_path_is_long() {
        // Catches a ref component that grows with the checkout path: the old
        // hex-of-path scheme doubled a 130-byte dir name past the 255-byte limit.
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let short_worktree = add_worktree(&repo, "long-path-module");
        let worktree = repo.parent().unwrap().join("w".repeat(130));
        git_cmd(&short_worktree)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        // Initialize before moving: Git for Windows cannot clone a submodule
        // through its fixed-size $GIT_DIR buffer at this depth.
        let gitdir = rev_at(&short_worktree.join("modules/local"), "--absolute-git-dir").unwrap();
        fs::rename(&short_worktree, &worktree).unwrap();
        git_cmd(&repo)
            .args(["worktree", "repair", &worktree.to_string_lossy()])
            .run()
            .unwrap();
        repair_archived_submodules(&repo, &worktree, &[("modules/local".into(), gitdir)]).unwrap();
        let head = rev_at(&worktree.join("modules/local"), "HEAD").unwrap();
        preserve_submodule_refs(&repo, &worktree, "modules/local").unwrap();
        let refs = git_cmd(&repo.join("modules/local"))
            .args([
                "for-each-ref",
                "--format=%(refname)",
                "--points-at",
                &head,
                "refs/tuic/preserved",
            ])
            .run()
            .unwrap();
        assert_ne!(refs.stdout.trim(), "");
        assert!(
            refs.stdout
                .lines()
                .all(|r| r.split('/').all(|c| c.len() <= 255))
        );
    }

    #[test]
    fn repeated_preservation_keeps_refs_for_both_submodule_heads() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let worktree = add_worktree(&repo, "repeat-module");
        git_cmd(&worktree)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = worktree.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "first.txt", "first\n");
        let first = rev_at(&module, "HEAD").unwrap();
        preserve_submodule_refs(&repo, &worktree, "modules/local").unwrap();
        commit_file(&module, "second.txt", "second\n");
        let second = rev_at(&module, "HEAD").unwrap();
        preserve_submodule_refs(&repo, &worktree, "modules/local").unwrap();
        for oid in [&first, &second] {
            let refs = git_cmd(&repo.join("modules/local"))
                .args([
                    "for-each-ref",
                    "--format=%(refname)",
                    "--points-at",
                    oid,
                    "refs/tuic/preserved",
                ])
                .run()
                .unwrap();
            assert!(
                !refs.stdout.trim().is_empty(),
                "{oid} lost its preservation ref"
            );
        }
    }

    #[test]
    fn removal_preserves_submodule_stash_history_and_reflog_only_commit() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let path = add_worktree(&repo, "module-reflog-history");
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = path.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        for index in 1..=2 {
            fs::write(module.join("module.txt"), format!("stash {index}\n")).unwrap();
            git_cmd(&module)
                .args(["stash", "push", "-m", &format!("stash {index}")])
                .run()
                .unwrap();
        }
        let stashes = git_cmd(&module)
            .args(["stash", "list", "--format=%H"])
            .run()
            .unwrap()
            .stdout
            .lines()
            .map(str::to_string)
            .collect::<Vec<_>>();
        assert_eq!(stashes.len(), 2);
        commit_file(&module, "reflog-only.txt", "detached local commit\n");
        let reflog_only = rev_at(&module, "HEAD").unwrap();
        git_cmd(&module)
            .args(["reset", "--hard", "HEAD~1"])
            .run()
            .unwrap();
        assert_ne!(rev_at(&module, "HEAD").unwrap(), reflog_only);

        let worktree = WorktreeInfo {
            name: "module-reflog-history".into(),
            path: path.clone(),
            branch: Some("module-reflog-history".into()),
            base_repo: repo.clone(),
        };
        remove_worktree_internal(&worktree, false).unwrap();
        assert!(!path.exists());
        let destination = repo.join("modules/local");
        for oid in stashes.iter().chain(std::iter::once(&reflog_only)) {
            git_cmd(&destination)
                .args(["cat-file", "-e", oid])
                .run()
                .expect("removed module commit remains available");
            let refs = git_cmd(&destination)
                .args([
                    "for-each-ref",
                    "--format=%(refname)",
                    "--points-at",
                    oid,
                    "refs/tuic/preserved",
                ])
                .run()
                .unwrap();
            assert!(!refs.stdout.trim().is_empty(), "{oid} has no durable ref");
        }
    }

    #[test]
    fn preservation_refuses_uninitialized_main_module_without_writing_superproject_refs() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let path = add_worktree(&repo, "main-module-deinitialized");
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["submodule", "deinit", "--force", "modules/local"])
            .run()
            .unwrap();
        assert!(!repo.join("modules/local/.git").exists());
        let error = preserve_submodule_refs(&repo, &path, "modules/local").unwrap_err();
        assert!(error.contains("main checkout has no repository"), "{error}");
        assert!(path.exists());
        assert_eq!(
            git_cmd(&repo)
                .args(["for-each-ref", "--format=%(refname)", "refs/tuic/preserved"])
                .run()
                .unwrap()
                .stdout
                .trim(),
            ""
        );
    }

    #[test]
    fn removal_refuses_deinitialized_named_submodule_with_local_commit() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let source = repo.parent().unwrap().join("named-module-source");
        fs::create_dir(&source).unwrap();
        git_cmd(&source).args(["init"]).run().unwrap();
        git_cmd(&source)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&source)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&source, "module.txt", "base commit\n");
        git_cmd(&repo)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "--name",
                "git-module-name",
                &source.to_string_lossy(),
                "modules/checkout-path",
            ])
            .run()
            .unwrap();
        git_cmd(&repo).args(["add", "."]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "add named submodule"])
            .run()
            .unwrap();

        let path = add_worktree(&repo, "deinitialized-named-module");
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = path.join("modules/checkout-path");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "local-only.txt", "local commit\n");
        let oid = rev_at(&module, "HEAD").unwrap();
        let module_gitdir = PathBuf::from(rev_at(&module, "--absolute-git-dir").unwrap());
        git_cmd(&path)
            .args(["submodule", "deinit", "--force", "modules/checkout-path"])
            .run()
            .unwrap();
        assert!(!module.join(".git").exists());
        assert!(module_gitdir.exists(), "deinit retained module Git admin");

        let worktree = WorktreeInfo {
            name: "deinitialized-named-module".into(),
            path: path.clone(),
            branch: Some("deinitialized-named-module".into()),
            base_repo: repo,
        };
        let error = remove_worktree_internal(&worktree, false).unwrap_err();
        assert!(error.contains("uninitialized submodule"), "{error}");
        assert!(path.exists(), "refusal keeps the source worktree");
        assert!(module_gitdir.exists(), "refusal keeps the module Git store");
        git_cmd(&worktree.base_repo)
            .args([
                "--git-dir",
                &module_gitdir.to_string_lossy(),
                "cat-file",
                "-e",
                &oid,
            ])
            .run()
            .expect("local-only commit remains recoverable");
    }

    #[test]
    fn removal_refuses_deinitialized_nested_named_submodule() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let leaf = repo.parent().unwrap().join("nested-leaf-source");
        fs::create_dir(&leaf).unwrap();
        git_cmd(&leaf).args(["init"]).run().unwrap();
        git_cmd(&leaf)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&leaf)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&leaf, "leaf.txt", "base leaf\n");
        let outer = repo.parent().unwrap().join("nested-outer-source");
        fs::create_dir(&outer).unwrap();
        git_cmd(&outer).args(["init"]).run().unwrap();
        git_cmd(&outer)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&outer)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&outer, "outer.txt", "base outer\n");
        git_cmd(&outer)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "--name",
                "nested-git-name",
                &leaf.to_string_lossy(),
                "nested/checkout-path",
            ])
            .run()
            .unwrap();
        git_cmd(&outer).args(["add", "."]).run().unwrap();
        git_cmd(&outer)
            .args(["commit", "-m", "add leaf"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "--name",
                "outer-git-name",
                &outer.to_string_lossy(),
                "modules/outer-path",
            ])
            .run()
            .unwrap();
        git_cmd(&repo).args(["add", "."]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "add outer"])
            .run()
            .unwrap();

        let path = add_worktree(&repo, "deinitialized-nested-module");
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
                "--recursive",
            ])
            .run()
            .unwrap();
        let outer_module = path.join("modules/outer-path");
        let nested = outer_module.join("nested/checkout-path");
        git_cmd(&nested)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&nested)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&nested, "local-only.txt", "nested local commit\n");
        let oid = rev_at(&nested, "HEAD").unwrap();
        let nested_gitdir = PathBuf::from(rev_at(&nested, "--absolute-git-dir").unwrap());
        git_cmd(&outer_module)
            .args(["submodule", "deinit", "--force", "nested/checkout-path"])
            .run()
            .unwrap();
        assert!(nested_gitdir.exists());
        let worktree = WorktreeInfo {
            name: "deinitialized-nested-module".into(),
            path: path.clone(),
            branch: Some("deinitialized-nested-module".into()),
            base_repo: repo,
        };
        let error = remove_worktree_internal(&worktree, false).unwrap_err();
        assert!(error.contains("uninitialized submodule"), "{error}");
        assert!(path.exists());
        git_cmd(&worktree.base_repo)
            .args([
                "--git-dir",
                &nested_gitdir.to_string_lossy(),
                "cat-file",
                "-e",
                &oid,
            ])
            .run()
            .expect("nested local-only commit remains recoverable");
    }

    #[test]
    fn preservation_refuses_a_main_module_gitfile_pointing_at_the_superproject() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let path = add_worktree(&repo, "wrong-main-module-gitdir");
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = path.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "module-only.txt", "module-only commit\n");
        let oid = rev_at(&module, "HEAD").unwrap();
        git_cmd(&repo)
            .args(["submodule", "deinit", "--force", "modules/local"])
            .run()
            .unwrap();
        let destination = repo.join("modules/local");
        fs::write(
            destination.join(".git"),
            format!("gitdir: {}\n", repo.join(".git").display()),
        )
        .unwrap();
        let reported = rev_at(&destination, "--absolute-git-dir").unwrap();
        #[cfg(unix)]
        let expected = format!("{}/.git", repo.canonical_path().unwrap().display());
        #[cfg(windows)]
        let expected = format!("{}/.git", repo.display().to_string().replace('\\', "/"));
        assert_eq!(reported, expected);
        assert_eq!(
            Path::new(&reported).canonical_path().unwrap(),
            repo.join(".git").canonical_path().unwrap()
        );

        let error = preserve_submodule_refs(&repo, &path, "modules/local").unwrap_err();
        assert!(error.contains("main checkout has no repository"), "{error}");
        let worktree = WorktreeInfo {
            name: "wrong-main-module-gitdir".into(),
            path: path.clone(),
            branch: Some("wrong-main-module-gitdir".into()),
            base_repo: repo.clone(),
        };
        let removal_error = remove_worktree_internal(&worktree, true).unwrap_err();
        assert!(
            removal_error.contains("main checkout has no repository")
                || removal_error.contains("uninitialized submodule"),
            "{removal_error}"
        );
        assert!(path.exists(), "the source worktree must remain available");
        assert!(
            git_cmd(&repo).args(["cat-file", "-e", &oid]).run().is_err(),
            "the module-only commit must not be fetched into the superproject"
        );
    }

    // Catches: an absent or malformed declaration falls back to an unrelated admin-name path.
    #[test]
    fn missing_checkout_refuses_missing_or_malformed_submodule_path_mapping() {
        for mapping in [
            None,
            Some(""),
            Some("../outside"),
            Some("/outside"),
            Some(r"C:\outside"),
        ] {
            let (_temp, repo, _workspaces) = workspace_fixture();
            add_populated_submodule(&repo);
            let path = add_worktree(&repo, "invalid-missing-module");
            git_cmd(&path)
                .args([
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "update",
                    "--init",
                ])
                .run()
                .unwrap();
            let module = path.join("modules/local");
            let module_gitdir = PathBuf::from(rev_at(&module, "--absolute-git-dir").unwrap());
            let oid = rev_at(&module, "HEAD").unwrap();
            let admin = registered_worktree_admin_dir(&repo, &path)
                .unwrap()
                .unwrap();
            let worktree = WorktreeInfo {
                name: "invalid-missing-module".into(),
                path: path.clone(),
                branch: Some("invalid-missing-module".into()),
                base_repo: repo.clone(),
            };
            fs::remove_dir_all(&path).unwrap();
            if let Some(mapping) = mapping {
                git_cmd(&repo)
                    .args([
                        "config",
                        "--file",
                        ".gitmodules",
                        "submodule.modules/local.path",
                        mapping,
                    ])
                    .run()
                    .unwrap();
            } else {
                fs::remove_file(repo.join(".gitmodules")).unwrap();
            }
            let error = remove_worktree_internal(&worktree, true).unwrap_err();
            assert!(
                error.contains("Cannot resolve missing worktree submodule")
                    && error.contains(".gitmodules"),
                "{mapping:?}: {error}"
            );
            assert!(
                admin.is_dir(),
                "{mapping:?}: refusal must retain registration"
            );
            git_cmd(&repo)
                .args([
                    "--git-dir",
                    &module_gitdir.to_string_lossy(),
                    "--work-tree",
                    &repo.to_string_lossy(),
                    "cat-file",
                    "-e",
                    &oid,
                ])
                .run()
                .expect("refusal must retain source module objects");
        }
    }

    // Catches: nested module names are resolved against the root instead of their owning module.
    #[test]
    fn missing_checkout_preserves_nested_named_module_objects() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let leaf = repo.parent().unwrap().join("nested-leaf-source");
        fs::create_dir(&leaf).unwrap();
        git_cmd(&leaf).args(["init"]).run().unwrap();
        git_cmd(&leaf)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&leaf)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&leaf, "leaf.txt", "base leaf\n");
        let outer = repo.parent().unwrap().join("nested-outer-source");
        fs::create_dir(&outer).unwrap();
        git_cmd(&outer).args(["init"]).run().unwrap();
        git_cmd(&outer)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&outer)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&outer, "outer.txt", "base outer\n");
        git_cmd(&outer)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "--name",
                "nested-git-name",
                &leaf.to_string_lossy(),
                "nested/checkout-path",
            ])
            .run()
            .unwrap();
        git_cmd(&outer).args(["add", "."]).run().unwrap();
        git_cmd(&outer)
            .args(["commit", "-m", "add leaf"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "--name",
                "outer-git-name",
                &outer.to_string_lossy(),
                "modules/outer-path",
            ])
            .run()
            .unwrap();
        git_cmd(&repo).args(["add", "."]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "add outer"])
            .run()
            .unwrap();

        let path = add_worktree(&repo, "missing-nested-module");
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
                "--recursive",
            ])
            .run()
            .unwrap();
        let outer_module = path.join("modules/outer-path");
        let nested = outer_module.join("nested/checkout-path");
        git_cmd(&nested)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&nested)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&nested, "local-only.txt", "nested local commit\n");
        let oid = rev_at(&nested, "HEAD").unwrap();
        let nested_gitdir = PathBuf::from(rev_at(&nested, "--absolute-git-dir").unwrap());
        git_cmd(&repo)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
                "--recursive",
            ])
            .run()
            .unwrap();
        let destination = repo.join("modules/outer-path/nested/checkout-path");
        assert!(
            git_cmd(&destination)
                .args(["cat-file", "-e", &oid])
                .run()
                .is_err()
        );
        let admin = registered_worktree_admin_dir(&repo, &path)
            .unwrap()
            .unwrap();
        let worktree = WorktreeInfo {
            name: "missing-nested-module".into(),
            path: path.clone(),
            branch: Some("missing-nested-module".into()),
            base_repo: repo.clone(),
        };
        fs::remove_dir_all(&path).unwrap();
        remove_worktree_internal(&worktree, true).unwrap();
        assert!(!admin.exists());
        assert!(!nested_gitdir.exists());
        git_cmd(&destination)
            .args(["cat-file", "-e", &oid])
            .run()
            .unwrap();
        let refs = git_cmd(&destination)
            .args([
                "for-each-ref",
                "--format=%(refname)",
                "--points-at",
                &oid,
                "refs/tuic/preserved",
            ])
            .run()
            .unwrap();
        assert!(
            !refs.stdout.trim().is_empty(),
            "nested module-only commit needs a durable ref"
        );
    }

    // Catches: missing-checkout cleanup treats a submodule admin name as its checkout path.
    #[test]
    fn missing_checkout_preserves_named_submodule_before_pruning() {
        // Catches: an admin-name container called objects is mistaken for a Git repository.
        for module_name in ["git-module-name", "bucket/objects/git-module-name"] {
            let (_temp, repo, _workspaces) = workspace_fixture();
            let source = repo.parent().unwrap().join("named-missing-module-source");
            fs::create_dir(&source).unwrap();
            git_cmd(&source).args(["init"]).run().unwrap();
            git_cmd(&source)
                .args(["config", "user.email", "test@test.com"])
                .run()
                .unwrap();
            git_cmd(&source)
                .args(["config", "user.name", "Test"])
                .run()
                .unwrap();
            commit_file(&source, "module.txt", "base commit\n");
            git_cmd(&repo)
                .args([
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "add",
                    "--name",
                    module_name,
                    &source.to_string_lossy(),
                    "modules/checkout-path",
                ])
                .run()
                .unwrap();
            git_cmd(&repo).args(["add", "."]).run().unwrap();
            git_cmd(&repo)
                .args(["commit", "-m", "add named submodule"])
                .run()
                .unwrap();
            let path = add_worktree(&repo, "missing-named-module");
            git_cmd(&path)
                .args([
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "update",
                    "--init",
                ])
                .run()
                .unwrap();
            let module = path.join("modules/checkout-path");
            git_cmd(&module)
                .args(["config", "user.email", "test@test.com"])
                .run()
                .unwrap();
            git_cmd(&module)
                .args(["config", "user.name", "Test"])
                .run()
                .unwrap();
            commit_file(&module, "local-only.txt", "worktree-only commit\n");
            let local_oid = rev_at(&module, "HEAD").unwrap();
            let module_gitdir = PathBuf::from(rev_at(&module, "--absolute-git-dir").unwrap());
            assert_eq!(module_gitdir.file_name().unwrap(), "git-module-name");
            let destination = repo.join("modules/checkout-path");
            assert!(initialized_main_submodule(&repo, &destination));
            assert!(!repo.join("git-module-name").exists());
            assert!(
                git_cmd(&destination)
                    .args(["cat-file", "-e", &local_oid])
                    .run()
                    .is_err()
            );
            let worktree = WorktreeInfo {
                name: "missing-named-module".into(),
                path: path.clone(),
                branch: Some("missing-named-module".into()),
                base_repo: repo.clone(),
            };
            let admin = registered_worktree_admin_dir(&repo, &path)
                .unwrap()
                .unwrap();
            fs::remove_dir_all(&path).unwrap();
            assert!(module_gitdir.is_dir());
            remove_worktree_internal(&worktree, true).expect(
                "initialized named destination must receive the missing checkout's objects",
            );
            assert!(
                !admin.exists(),
                "successful preservation permits registration pruning"
            );
            git_cmd(&destination)
                .args(["cat-file", "-e", &local_oid])
                .run()
                .unwrap();
            let refs = git_cmd(&destination)
                .args([
                    "for-each-ref",
                    "--format=%(refname)",
                    "--points-at",
                    &local_oid,
                    "refs/tuic/preserved",
                ])
                .run()
                .unwrap();
            assert!(
                !refs.stdout.trim().is_empty(),
                "the local-only commit needs a durable ref"
            );
        }
    }

    #[test]
    fn missing_worktree_directory_preserves_its_submodule_refs_before_pruning() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let worktree_path = add_worktree(&repo, "missing-module");
        git_cmd(&worktree_path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = worktree_path.join("modules/local");
        let module_gitdir = rev_at(&module, "--absolute-git-dir").unwrap();
        assert!(Path::new(&module_gitdir).exists());
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "local-only.txt", "local commit\n");
        let local_oid = rev_at(&module, "HEAD").unwrap();
        for index in 1..=2 {
            fs::write(module.join("local-only.txt"), format!("stash {index}\n")).unwrap();
            git_cmd(&module)
                .args(["stash", "push", "-m", &format!("stash {index}")])
                .run()
                .unwrap();
        }
        let stashes = git_cmd(&module)
            .args(["stash", "list", "--format=%H"])
            .run()
            .unwrap()
            .stdout
            .lines()
            .map(str::to_string)
            .collect::<Vec<_>>();
        assert_eq!(stashes.len(), 2);
        commit_file(&module, "reflog-only.txt", "later commit\n");
        let reflog_only = rev_at(&module, "HEAD").unwrap();
        git_cmd(&module)
            .args(["reset", "--hard", "HEAD~1"])
            .run()
            .unwrap();
        assert!(
            git_cmd(&repo.join("modules/local"))
                .args(["cat-file", "-e", &local_oid])
                .run()
                .is_err()
        );
        fs::remove_dir_all(&worktree_path).unwrap();
        let worktree = WorktreeInfo {
            name: "missing-module".into(),
            path: worktree_path,
            branch: Some("missing-module".into()),
            base_repo: repo.clone(),
        };
        let admin = registered_worktree_admin_dir(&repo, &worktree.path)
            .unwrap()
            .expect("missing checkout remains registered");
        let error = remove_worktree_internal(&worktree, false).unwrap_err();
        assert!(error.contains("force"), "{error}");
        assert!(admin.exists(), "refusal must retain the registration");
        assert!(
            Path::new(&module_gitdir).exists(),
            "refusal must retain module objects"
        );
        remove_worktree_internal(&worktree, true).unwrap();
        assert!(!admin.exists());
        assert!(!Path::new(&module_gitdir).exists());
        assert!(
            git_cmd(&repo.join("modules/local"))
                .args(["cat-file", "-e", &local_oid])
                .run()
                .is_ok()
        );
        let refs = git_cmd(&repo.join("modules/local"))
            .args([
                "for-each-ref",
                "--format=%(refname)",
                "--points-at",
                &local_oid,
                "refs/tuic/preserved",
            ])
            .run()
            .unwrap();
        assert!(
            !refs.stdout.trim().is_empty(),
            "local commit needs a durable ref"
        );
        for oid in stashes.iter().chain(std::iter::once(&reflog_only)) {
            git_cmd(&repo.join("modules/local"))
                .args(["cat-file", "-e", oid])
                .run()
                .expect("missing worktree's reflog object remains available");
            let refs = git_cmd(&repo.join("modules/local"))
                .args([
                    "for-each-ref",
                    "--format=%(refname)",
                    "--points-at",
                    oid,
                    "refs/tuic/preserved",
                ])
                .run()
                .unwrap();
            assert!(!refs.stdout.trim().is_empty(), "{oid} has no durable ref");
        }
    }

    #[test]
    fn missing_registered_checkout_requires_force_through_workspace_removal() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "missing-force");
        fs::remove_dir_all(&path).unwrap();
        let admin = registered_worktree_admin_dir(&repo, &path)
            .unwrap()
            .expect("missing checkout remains registered");

        let error = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "missing-force",
            false,
            None,
            false,
        )
        .unwrap_err();
        assert!(
            admin.exists(),
            "non-force removal must retain the registration: {error}"
        );

        remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "missing-force",
            false,
            None,
            true,
        )
        .unwrap();
        assert!(
            !admin.exists(),
            "confirmed removal must prune the registration"
        );
    }

    #[test]
    fn missing_registered_checkout_has_a_confirmable_lifecycle() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "missing-preflight");
        fs::remove_dir_all(&path).unwrap();

        let status = inspect_workspace_lifecycle(&repo, "missing-preflight");
        assert_eq!(status.removal_safety, WorkspaceRemovalSafety::RequiresForce);
        assert_eq!(status.dirty_files, None);
        assert_eq!(status.dirty_fingerprint, None);
        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
        assert!(resolve_any_workspace(&repo, "missing-preflight").is_err());
        assert!(!inspect_workspace_lifecycle(&repo, "not-registered").missing_checkout);
    }

    // Catches: repair run in the wrong directory, or a stale diagnostic left after repair.
    #[test]
    fn repair_relinks_a_checkout_whose_gitdir_pointer_is_dead() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let broken = add_worktree(&repo, "broken-link");
        let neighbor = add_worktree(&repo, "healthy-neighbor");
        fs::write(
            broken.join(".git"),
            "gitdir: /nonexistent/.git/worktrees/broken-link\n",
        )
        .unwrap();
        let repo_name = repo.to_string_lossy();
        let diagnostics = || {
            get_worktree_inventory_raw(&repo_name, None)
                .unwrap()
                .worktree_diagnostics
        };
        assert_eq!(diagnostics().len(), 1);
        assert!(diagnostics()[0].checkout_present);

        let refused = resolve_worktree_diagnostic(
            &repo_name,
            &neighbor.to_string_lossy(),
            WorktreeDiagnosticAction::Repair,
        );
        assert!(refused.is_err(), "a healthy checkout is not a diagnostic");
        let wrong_action = resolve_worktree_diagnostic(
            &repo_name,
            &broken.to_string_lossy(),
            WorktreeDiagnosticAction::Prune,
        );
        assert!(wrong_action.is_err() && broken.exists());

        resolve_worktree_diagnostic(
            &repo_name,
            &broken.to_string_lossy(),
            WorktreeDiagnosticAction::Repair,
        )
        .unwrap();
        assert!(diagnostics().is_empty(), "{:?}", diagnostics());
        assert!(broken.join("README.md").exists());
    }

    // Catches: prune that deletes files, or that drops a neighbor's registration.
    #[test]
    fn prune_drops_only_the_registration_of_a_deleted_checkout() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let gone = add_worktree(&repo, "gone-folder");
        let live = add_worktree(&repo, "live-neighbor-2");
        fs::remove_dir_all(&gone).unwrap();
        let repo_name = repo.to_string_lossy();
        assert!(
            !get_worktree_inventory_raw(&repo_name, None)
                .unwrap()
                .worktree_diagnostics[0]
                .checkout_present
        );
        assert!(
            resolve_worktree_diagnostic(
                &repo_name,
                &gone.to_string_lossy(),
                WorktreeDiagnosticAction::Repair
            )
            .is_err()
        );
        resolve_worktree_diagnostic(
            &repo_name,
            &gone.to_string_lossy(),
            WorktreeDiagnosticAction::Prune,
        )
        .unwrap();
        let inventory = get_worktree_inventory_raw(&repo_name, None).unwrap();
        assert_eq!(inventory.worktree_diagnostics, vec![]);
        assert!(live.exists() && inventory.worktree_paths.contains_key("live-neighbor-2"));
    }

    #[test]
    fn missing_checkout_confirmation_prunes_only_the_confirmed_registration() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let missing = add_worktree(&repo, "missing-confirmed");
        let live = add_worktree(&repo, "live-neighbor");
        fs::remove_dir_all(&missing).unwrap();
        let repo_name = repo.to_string_lossy();

        let wrong_presence = remove_worktree_by_workspace_id_with_missing_confirmation_and_pr(
            &repo_name,
            "live-neighbor",
            false,
            None,
            true,
            false,
            None,
            Some(true),
            |_, _, _| false,
        )
        .unwrap_err();
        assert!(
            wrong_presence.contains("presence changed"),
            "{wrong_presence}"
        );
        assert!(live.exists());

        let outcome = remove_worktree_by_workspace_id_with_missing_confirmation_and_pr(
            &repo_name,
            "missing-confirmed",
            false,
            None,
            true,
            false,
            None,
            Some(true),
            |_, _, _| false,
        )
        .unwrap();
        assert_eq!(outcome.branch, "missing-confirmed");
        assert!(
            registered_worktree_admin_dir(&repo, &missing)
                .unwrap()
                .is_none()
        );
        assert!(live.exists());
    }

    #[test]
    fn live_checkout_force_still_requires_its_fingerprint() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let live = add_worktree(&repo, "live-fingerprint");
        fs::write(live.join("uncommitted.txt"), "keep me\n").unwrap();

        let error = remove_worktree_by_workspace_id_with_missing_confirmation_and_pr(
            &repo.to_string_lossy(),
            "live-fingerprint",
            false,
            None,
            true,
            false,
            None,
            Some(false),
            |_, _, _| false,
        )
        .unwrap_err();
        assert!(error.contains("expected_fingerprint"), "{error}");
        assert_eq!(
            fs::read_to_string(live.join("uncommitted.txt")).unwrap(),
            "keep me\n"
        );
    }

    #[test]
    fn missing_checkout_cleanup_does_not_require_its_deleted_archive_script_directory() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let missing = add_worktree(&repo, "missing-with-script");
        fs::remove_dir_all(&missing).unwrap();

        remove_worktree_by_workspace_id_with_missing_confirmation_and_pr(
            &repo.to_string_lossy(),
            "missing-with-script",
            false,
            Some("printf 'would run only in a live checkout'"),
            true,
            false,
            None,
            Some(true),
            |_, _, _| false,
        )
        .unwrap();
        assert!(
            registered_worktree_admin_dir(&repo, &missing)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn missing_locked_checkout_requires_a_separate_lock_override() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "missing-locked");
        git_cmd(&repo)
            .args(["worktree", "lock", &path.to_string_lossy()])
            .run()
            .unwrap();
        fs::remove_dir_all(&path).unwrap();
        let admin = registered_worktree_admin_dir(&repo, &path)
            .unwrap()
            .expect("locked checkout remains registered");

        let error = remove_worktree_by_workspace_id_with_lock(
            &repo.to_string_lossy(),
            "missing-locked",
            false,
            None,
            true,
            false,
        )
        .unwrap_err();
        assert!(error.starts_with(LOCKED_WORKTREE_PREFIX), "{error}");
        assert!(admin.exists(), "lock refusal must retain the registration");

        remove_worktree_by_workspace_id_with_lock(
            &repo.to_string_lossy(),
            "missing-locked",
            false,
            None,
            true,
            true,
        )
        .unwrap();
        assert!(!admin.exists(), "lock override must prune the registration");
    }

    #[test]
    fn force_refuses_when_the_confirmed_worktree_state_changes() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "stale-confirmation");
        fs::write(worktree.join("first.txt"), "first\n").unwrap();
        let confirmed = inspect_workspace_lifecycle(&repo, "stale-confirmation")
            .dirty_fingerprint
            .unwrap();
        fs::write(worktree.join("second.txt"), "second\n").unwrap();

        let error = remove_worktree_by_workspace_id_with_confirmation(
            &repo.to_string_lossy(),
            "stale-confirmation",
            false,
            None,
            true,
            false,
            Some(&confirmed),
        )
        .unwrap_err();
        assert!(error.contains("changed since confirmation"), "{error}");
        assert!(worktree.join("first.txt").exists());
        assert!(worktree.join("second.txt").exists());
    }

    #[test]
    fn force_refuses_new_submodule_commit_even_when_dirty_file_count_is_unchanged() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let worktree = add_worktree(&repo, "stale-module");
        git_cmd(&worktree)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = worktree.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "first.txt", "first\n");
        let confirmed = inspect_workspace_lifecycle(&repo, "stale-module");
        assert_eq!(confirmed.dirty_files, Some(1));
        assert!(
            confirmed
                .submodule_unpushed_commits
                .iter()
                .any(|entry| entry.path == "modules/local" && entry.count > 0)
        );
        commit_file(&module, "second.txt", "second\n");
        assert_eq!(dirty_files_at(&worktree).unwrap(), 1);

        let error = remove_worktree_by_workspace_id_with_confirmation(
            &repo.to_string_lossy(),
            "stale-module",
            false,
            None,
            true,
            false,
            confirmed.dirty_fingerprint.as_deref(),
        )
        .unwrap_err();
        assert!(error.contains("changed since confirmation"), "{error}");
        assert!(worktree.exists());
    }

    #[test]
    fn submodule_commits_held_by_the_parent_checkout_are_not_reported_unpushed() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        // After a submodule bump the parent's module sits on a detached, pushed
        // commit ahead of its local branch.
        let parent_module = repo.join("modules/local");
        for (key, value) in [("user.email", "test@test.com"), ("user.name", "Test")] {
            git_cmd(&parent_module)
                .args(["config", key, value])
                .run()
                .unwrap();
        }
        git_cmd(&parent_module)
            .args(["checkout", "--detach"])
            .run()
            .unwrap();
        commit_file(&parent_module, "bump.txt", "bump\n");
        git_cmd(&parent_module)
            .args([
                "-c",
                "protocol.file.allow=always",
                "push",
                "origin",
                "HEAD:refs/heads/published",
            ])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["commit", "-am", "bump submodule"])
            .run()
            .unwrap();
        let worktree = add_worktree(&repo, "bumped-module");
        assert_eq!(
            initialize_submodules_with_allowed_protocol(&repo, &worktree, None),
            Vec::<String>::new()
        );

        let status = inspect_workspace_lifecycle(&repo, "bumped-module");
        assert!(status.submodule_unpushed_commits.is_empty(), "{status:?}");
    }

    #[test]
    fn submodule_counts_commits_with_a_quoted_local_origin_alternate() {
        let temp = TempDir::new_in(tuic_test_support::test_temp_root()).unwrap();
        let (temp, repo, _) = workspace_fixture_at(temp);
        add_populated_submodule(&repo);
        let worktree = add_worktree(&repo, "quoted-module-origin");
        assert_eq!(
            initialize_submodules_with_allowed_protocol(&repo, &worktree, None),
            Vec::<String>::new()
        );
        let module = worktree.join("modules/local");
        let commit = |checkout: &Path, message: &str| {
            git_cmd(checkout)
                .args([
                    "-c",
                    "user.email=test@test.com",
                    "-c",
                    "user.name=Test",
                    "commit",
                    "--allow-empty",
                    "-m",
                    message,
                ])
                .run()
                .unwrap();
        };
        git_cmd(&module)
            .args(["checkout", "-b", "published"])
            .run()
            .unwrap();
        commit(&module, "published submodule commit");
        let origin = temp.path().join(if cfg!(windows) {
            "origin; has space é"
        } else {
            "origin: has space é, quote\", slash\\, tab\t and \x1b"
        });
        git_cmd(temp.path())
            .args(["clone", "--no-local"])
            .args([&module, &origin])
            .run()
            .unwrap();
        commit(&origin, "origin advanced after clone");
        let tip = rev_at(&origin, "HEAD").unwrap();
        assert!(
            git_cmd(&module)
                .args(["cat-file", "-e", &tip])
                .run()
                .is_err()
        );
        git_cmd(&module)
            .args(["remote", "set-url", "origin"])
            .args([&origin])
            .run()
            .unwrap();

        // The local commit is published, but proving it requires walking the
        // origin-only tip through a single alternate, not a split path list.
        let (_, _, unpushed, _) = workspace_safety_at(&worktree).unwrap();
        assert!(unpushed.is_empty(), "{unpushed:?}");
    }

    #[test]
    fn local_submodule_commit_blocks_non_force_removal_and_keeps_gitdir() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_populated_submodule(&repo);
        let worktree = add_worktree(&repo, "modified-module");
        git_cmd(&worktree)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let module = worktree.join("modules/local");
        git_cmd(&module)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&module)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        commit_file(&module, "local.txt", "only in this checkout\n");
        let gitdir = fs::read_to_string(module.join(".git")).unwrap();
        let gitdir = gitdir.trim().strip_prefix("gitdir: ").unwrap();
        let gitdir = module.join(gitdir);
        assert!(gitdir.exists());

        let error = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "modified-module",
            true,
            None,
            false,
        )
        .unwrap_err();
        assert!(
            error.contains("uncommitted") || error.contains("submodule"),
            "{error}"
        );
        assert!(worktree.exists());
        assert!(gitdir.exists(), "local-only commit must stay reachable");
    }

    /// A merged branch whose checkout was archived (still on its branch).
    fn archived_merged_branch(branch: &str) -> (TempDir, PathBuf, PathBuf) {
        let (temp, repo, _) = workspace_fixture();
        let worktree = add_worktree(&repo, branch);
        commit_file(&worktree, "feature.txt", "feature\n");
        commit_file(&repo, "main.txt", "main\n");
        git_cmd(&repo)
            .args(["merge", "--no-ff", "-m", "merge", branch])
            .run()
            .expect("merge");
        let archived = archive_worktree(&repo, branch, None).expect("archive");
        (temp, repo, PathBuf::from(archived))
    }

    fn branch_exists(repo: &Path, branch: &str) -> bool {
        !git_cmd(repo)
            .args(["branch", "--list", branch])
            .run()
            .expect("branch list")
            .stdout
            .trim()
            .is_empty()
    }

    // Catches: archived checkouts invisible to workspace lookup, so Remove on a
    // recycled Merged branch answers "No workspace found" and nothing can delete it.
    #[test]
    fn removing_a_merged_branch_recycled_into_archive_removes_checkout_and_branch() {
        let (_temp, repo, archived) = archived_merged_branch("feat-agent-vm");
        assert!(archived.exists());

        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "feat-agent-vm",
            true,
            None,
            false,
        )
        .expect("a pooled checkout is removable by its branch id");

        assert_eq!(outcome.branch, "feat-agent-vm");
        assert!(!archived.exists(), "archived checkout removed");
        assert!(!branch_exists(&repo, "feat-agent-vm"), "branch removed");
    }

    // Catches: removal of a pooled checkout skipping the dirty and unmerged guards.
    #[test]
    fn pooled_checkout_keeps_dirty_and_unmerged_guards() {
        let (_temp, repo, archived) = archived_merged_branch("feat-dirty");
        fs::write(archived.join("scratch.txt"), "precious\n").unwrap();
        let error = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "feat-dirty",
            true,
            None,
            false,
        )
        .unwrap_err();
        assert!(error.contains("uncommitted"), "{error}");
        assert!(archived.join("scratch.txt").exists());

        let (_temp, repo, _) = workspace_fixture();
        let worktree = add_worktree(&repo, "feat-unmerged");
        commit_file(&worktree, "only-here.txt", "x\n");
        let archived = PathBuf::from(archive_worktree(&repo, "feat-unmerged", None).unwrap());
        let error = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "feat-unmerged",
            true,
            None,
            false,
        )
        .unwrap_err();
        assert!(error.contains("unmerged"), "{error}");
        assert!(archived.exists());
        assert!(branch_exists(&repo, "feat-unmerged"));
    }

    // Catches: a recycled branch still listed by the CLI worktree parser (parity with the gix adapter).
    #[test]
    fn worktree_listing_hides_branches_parked_in_archive() {
        let (_temp, repo, _) = archived_merged_branch("feat-parked");

        assert!(
            !get_worktree_paths_raw(&repo.to_string_lossy())
                .unwrap()
                .contains_key("feat-parked")
        );
    }

    // Catches: the sidebar reads workspaces through the routed (gix) adapter,
    // which lists `__archived/` checkouts that the CLI parser skips, so a
    // recycled branch stays a sidebar row (Phase 2 lifecycle marks it Merged).
    #[test]
    fn routed_workspace_listing_hides_checkouts_parked_in_archive() {
        let (_temp, repo, archived) = archived_merged_branch("feat-pooled-row");
        assert!(archived.exists());

        let listed = crate::git_reads::git_reads().worktree_paths(&repo).unwrap();

        assert!(!listed.contains_key("feat-pooled-row"), "{listed:#?}");
    }

    // Catches: hiding pooled branches from the merged list also makes the Git
    // panel report a merged branch as unmerged.
    #[test]
    fn git_panel_still_reports_a_pooled_merged_branch_as_merged() {
        let (_temp, repo, _) = archived_merged_branch("feat-pooled-panel");

        // The panel lists the branch from `branches_detail` and marks it from
        // the separately loaded merged set (#2777-1579).
        let branches = crate::git_reads::git_reads()
            .branches_detail(&repo)
            .unwrap();
        assert!(
            branches
                .iter()
                .any(|b| b.name == "feat-pooled-panel" && !b.is_remote),
            "{branches:#?}"
        );
        let merged = crate::git::get_merged_branches_impl(&repo).unwrap();
        assert!(
            merged.iter().any(|b| b == "feat-pooled-panel"),
            "{merged:?}"
        );
    }

    fn commit_file(dir: &Path, name: &str, body: &str) {
        fs::write(dir.join(name), body).expect("write file");
        git_cmd(dir).args(["add", "."]).run().expect("git add");
        git_cmd(dir)
            .args(["commit", "-m", name])
            .run()
            .expect("git commit");
    }

    // Catches: a checkout HEAD changes after inventory, but listing reuses the
    // branch-ref proof and reports that different checkout tip as unmerged.
    #[test]
    fn listing_lifecycle_does_not_reuse_branch_proof_for_detached_head() {
        let (_temp, repo, _) = workspace_fixture();
        let base = rev_at(&repo, "HEAD").unwrap();
        let checkout = add_worktree(&repo, "listing-head");
        commit_file(&checkout, "feature.txt", "own commit\n");
        let workspace = resolve_workspace(&repo, "listing-head").unwrap();
        let before = inspect_workspace_listing_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(before.commit_status, WorkspaceCommitStatus::Unmerged);
        git_cmd(&checkout)
            .args(["checkout", "--detach", &base])
            .run()
            .unwrap();
        let after = inspect_workspace_listing_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(after.commit_status, WorkspaceCommitStatus::Merged);
        assert_ne!(before.dirty_fingerprint, after.dirty_fingerprint);
    }

    /// Repository with `count` local branches of each class, built by Git itself.
    /// Returns the default branch and the names the proof classifier must call
    /// merged. `heuristic` adds the classes that need content evidence
    /// (unmerged, pushed-unmerged, squash-merged, revised twin on default).
    fn repo_with_branch_classes(count: usize, heuristic: bool) -> (TempDir, PathBuf, Vec<String>) {
        let (temp, repo, _) = workspace_fixture();
        let default = git_cmd(&repo)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_owned();
        let git = |args: &[&str]| {
            git_cmd(&repo).args(args).run().expect("git fixture step");
        };
        let mut merged = Vec::new();
        for i in 0..count {
            let name = format!("merged-{i}");
            git(&["checkout", "-q", "-b", &name]);
            commit_file(
                &repo,
                &format!("{name}.txt"),
                "integrated by fast-forward\n",
            );
            git(&["checkout", "-q", &default]);
            git(&["merge", "-q", "--ff-only", &name]);
            merged.push(name);

            git(&["branch", &format!("insync-{i}")]);

            let name = format!("unrelated-{i}");
            git(&["checkout", "-q", "--orphan", &name]);
            git(&["rm", "-rf", "-q", "."]);
            commit_file(&repo, &format!("{name}.txt"), "separate root\n");
            git(&["checkout", "-q", "-f", &default]);

            if !heuristic {
                continue;
            }
            let name = format!("unmerged-{i}");
            git(&["checkout", "-q", "-b", &name, &default]);
            commit_file(&repo, &format!("{name}.txt"), "own work\n");
            git(&["checkout", "-q", &default]);

            let name = format!("pushed-{i}");
            git(&["checkout", "-q", "-b", &name, &default]);
            commit_file(&repo, &format!("{name}.txt"), "pushed work\n");
            git(&["update-ref", &format!("refs/remotes/origin/{name}"), "HEAD"]);
            git(&["checkout", "-q", &default]);

            let name = format!("squash-{i}");
            git(&["checkout", "-q", "-b", &name, &default]);
            commit_file(&repo, &format!("{name}.txt"), "squashed work\n");
            git(&["checkout", "-q", &default]);
            git(&["merge", "-q", "--squash", &name]);
            git(&["commit", "-q", "-m", &format!("{name} (squash)")]);
            merged.push(name);

            let name = format!("superset-{i}");
            git(&["checkout", "-q", "-b", &name, &default]);
            commit_file(&repo, &format!("{name}.txt"), "revised twin\n");
            git(&["checkout", "-q", &default]);
            commit_file(&repo, &format!("{name}.txt"), "revised twin\n");
            merged.push(name);
        }
        commit_file(&repo, "later.txt", "advance default\n");
        merged.sort();
        (temp, repo, merged)
    }

    fn sorted(mut names: Vec<String>) -> Vec<String> {
        names.sort();
        names
    }

    fn cold_merged_listing_spawns(count: usize, heuristic: bool) -> usize {
        let (_temp, repo, expected) = repo_with_branch_classes(count, heuristic);
        crate::git_cli::take_command_counts();
        let merged = sorted(crate::git::get_merged_branches_impl(&repo).unwrap());
        let spawns = crate::git_cli::take_command_counts();
        assert_eq!(merged, expected);
        spawns.values().sum()
    }

    // Catches: the cold merged-branch listing running one or more git processes per
    // local branch for ancestry, reflog and base resolution. Defender scanned the
    // git binary 9,898 times in 95 s after a restart over 1,450 branches (#3021-3a69).
    #[test]
    fn cold_merged_listing_spawns_do_not_grow_with_the_branch_count() {
        let few = cold_merged_listing_spawns(2, false);
        let many = cold_merged_listing_spawns(8, false);
        assert_eq!(
            few, many,
            "git spawns grew from {few} (6 branches) to {many} (24 branches)"
        );
    }

    // Catches: the content heuristics (cherry, merge-tree, twin patches, content
    // superset, remote containment) running git once or more per unmerged, pushed,
    // squash or superset branch: about 10 processes each, 1,850 for the Git panel
    // listing of a repository with 189 such branches (#3024-58fe).
    #[test]
    fn heuristic_merged_listing_spawns_do_not_grow_with_the_branch_count() {
        let few = cold_merged_listing_spawns(2, true);
        let many = cold_merged_listing_spawns(8, true);
        assert_eq!(
            few, many,
            "git spawns grew from {few} (14 branches) to {many} (56 branches)"
        );
    }

    // Catches: one failing pair in the shared merge-tree process (here an unrelated
    // history, which Git refuses to merge) dropping the proofs of every other pair.
    #[test]
    fn merge_tree_batch_failure_keeps_the_other_merges() {
        let (_temp, repo, _) = repo_with_branch_classes(1, true);
        let rev = |spec: &str| quick_rev(&repo, spec).unwrap();
        let target = rev("HEAD");
        let superset = rev("refs/heads/superset-0");
        let unrelated = rev("refs/heads/unrelated-0");
        let mut facts = HeuristicFacts::default();
        assert!(matches!(
            facts.merge_tree(&target, &unrelated),
            Err(ClassifyError::Pending)
        ));
        assert!(matches!(
            facts.merge_tree(&target, &superset),
            Err(ClassifyError::Pending)
        ));
        assert!(facts.fetch(&repo).unwrap());
        assert!(matches!(
            facts.merge_tree(&target, &superset),
            Ok(Some(tree)) if tree == rev("HEAD^{tree}")
        ));
        assert!(matches!(facts.merge_tree(&target, &unrelated), Ok(None)));
    }

    // Catches: the patch-id comparison reading the diff through a lossy UTF-8
    // string, so two Latin-1 edits that differ only in a non-UTF-8 byte get the
    // same patch id and the branch reads as merged, where `git cherry` says `+`.
    #[test]
    fn merged_listing_keeps_a_branch_whose_patch_differs_only_in_non_utf8_bytes() {
        let (_temp, repo, _) = repo_with_branch_classes(0, true);
        let git = |args: &[&str]| {
            git_cmd(&repo).args(args).run().expect("git fixture step");
        };
        let default = git_cmd(&repo)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_owned();
        let commit_bytes = |body: &[u8], message: &str| {
            fs::write(repo.join("latin.txt"), body).unwrap();
            git(&["add", "latin.txt"]);
            git(&["commit", "-q", "-m", message]);
        };
        // Both sides replace a line, so only the patch comparison can decide.
        commit_bytes(b"caf\xe0\n", "latin base");
        git(&["checkout", "-q", "-b", "latin", &default]);
        commit_bytes(b"caf\xe8\n", "branch edit");
        git(&["checkout", "-q", &default]);
        commit_bytes(b"caf\xe9\n", "default edit");
        let cherry = git_cmd(&repo)
            .args(["cherry", &default, "latin"])
            .run()
            .unwrap()
            .stdout;
        assert!(cherry.starts_with("+ "), "git cherry: {cherry}");
        let merged = crate::git::get_merged_branches_impl(&repo).unwrap();
        assert!(
            !merged.contains(&"latin".to_owned()),
            "branch with a distinct Latin-1 patch listed as merged: {merged:?}"
        );
    }

    fn cold_workspace_listing_spawns(count: usize) -> usize {
        let (_temp, repo, _) = repo_with_branch_classes(count, true);
        // One workspace needs the content heuristics, one is plainly unmerged.
        let workspaces = ["squash-0".to_owned(), "unmerged-0".to_owned()];
        crate::git_cli::take_command_counts();
        let merged = crate::git::get_merged_workspace_branches_impl(&repo, &workspaces).unwrap();
        let spawns = crate::git_cli::take_command_counts();
        assert_eq!(merged, vec!["squash-0"]);
        spawns.values().sum()
    }

    // Catches: the startup structure snapshot classifying branches that have no
    // workspace; their content heuristics (cherry, merge-tree, log, diff) cost
    // several git processes each and ran for every local branch (#3021-3a69).
    #[test]
    fn cold_workspace_merge_listing_spawns_do_not_grow_with_the_branch_count() {
        let few = cold_workspace_listing_spawns(2);
        let many = cold_workspace_listing_spawns(8);
        assert_eq!(
            few, many,
            "git spawns grew from {few} (14 branches) to {many} (56 branches)"
        );
    }

    // Catches: the in-process upstream lookup naming a different base than Git's
    // `%(upstream)` when the fetch refspec maps to a non-default remote name.
    #[test]
    fn integration_bases_use_the_upstream_git_reports() {
        let (_temp, repo, _) = workspace_fixture();
        let default = git_cmd(&repo)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_owned();
        let git = |args: &[&str]| {
            git_cmd(&repo).args(args).run().unwrap();
        };
        git(&["remote", "add", "up", "https://example.invalid/repo.git"]);
        git(&["config", &format!("branch.{default}.remote"), "up"]);
        git(&[
            "config",
            &format!("branch.{default}.merge"),
            &format!("refs/heads/{default}"),
        ]);
        git(&["update-ref", &format!("refs/remotes/up/{default}"), "HEAD"]);
        let expected = git_cmd(&repo)
            .args([
                "for-each-ref",
                "--format=%(upstream)",
                &format!("refs/heads/{default}"),
            ])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_owned();
        assert_eq!(expected, format!("refs/remotes/up/{default}"));
        assert_eq!(
            integration_bases(&repo, &default),
            vec![expected, format!("refs/heads/{default}")]
        );
    }

    // Catches: the in-process ancestry check disagreeing with `git merge-base
    // --is-ancestor` on equal commits, a descendant, a diverged tip and a bad revision.
    #[test]
    fn ancestry_checks_agree_with_git() {
        let (_temp, repo, _) = repo_with_branch_classes(1, true);
        for (ancestor, descendant) in [
            ("merged-0", "merged-0"),
            ("merged-0", "HEAD"),
            ("HEAD", "merged-0"),
            ("unmerged-0", "HEAD"),
            ("unrelated-0", "HEAD"),
            ("HEAD", "unrelated-0"),
        ] {
            let expected = git_cmd(&repo)
                .args(["merge-base", "--is-ancestor", ancestor, descendant])
                .run_raw()
                .unwrap()
                .status
                .code()
                == Some(0);
            assert_eq!(
                is_ancestor(&repo, ancestor, descendant),
                Ok(expected),
                "{ancestor} -> {descendant}"
            );
        }
        assert!(is_ancestor(&repo, "no-such-branch", "HEAD").is_err());
    }

    // Catches: one expired branch reflog aborts the repository's merged-branch
    // listing, hiding unrelated branches on every structure refresh.
    #[test]
    fn empty_branch_reflog_does_not_abort_repository_merge_listing() {
        let (_temp, repo, _) = workspace_fixture();
        add_worktree(&repo, "expired");
        let completed = add_worktree(&repo, "completed");
        commit_file(&completed, "completed.txt", "integrated work\n");
        git_cmd(&repo)
            .args(["merge", "--ff-only", "completed"])
            .run()
            .unwrap();
        commit_file(&repo, "later.txt", "advance default\n");
        git_cmd(&repo)
            .args(["reflog", "expire", "--expire=all", "refs/heads/expired"])
            .run()
            .unwrap();
        assert_eq!(
            git_cmd(&repo)
                .args(["reflog", "show", "refs/heads/expired"])
                .run()
                .unwrap()
                .stdout,
            ""
        );

        for _ in 0..2 {
            let merged = crate::git::get_merged_branches_impl(&repo)
                .expect("an expired branch history must not fail repository structure");
            assert_eq!(merged, vec!["completed"]);
            let integration = branch_integration_with_pr(&repo, "expired", |_, _, _| false)
                .expect("branch still exists");
            assert_eq!(integration.commit_status, WorkspaceCommitStatus::Unknown);
            assert!(!integration.integrated);
            assert!(integration.proof.is_none());
            assert!(integration.error.is_none());
        }
    }

    // Catches: treating absent origin history as an untouched or merged branch
    // authorizes deletion, including a branch at exactly the default tip.
    #[test]
    fn missing_branch_reflog_never_proves_safe_deletion() {
        for advance_default in [false, true] {
            let (_temp, repo, _) = workspace_fixture();
            git_cmd(&repo).args(["branch", "no-history"]).run().unwrap();
            git_cmd(&repo)
                .args(["reflog", "expire", "--expire=all", "refs/heads/no-history"])
                .run()
                .unwrap();
            fs::remove_file(repo.join(".git/logs/refs/heads/no-history")).unwrap();
            if advance_default {
                commit_file(&repo, "later.txt", "advance default\n");
            }

            let integration =
                branch_integration_with_pr(&repo, "no-history", |_, _, _| false).unwrap();
            assert_eq!(integration.commit_status, WorkspaceCommitStatus::Unknown);
            assert!(integration.error.is_none());
            assert!(!integration.integrated);
            assert!(integration.proof.is_none());
            let error =
                delete_integrated_local_branch(&repo.to_string_lossy(), "no-history").unwrap_err();
            assert!(error.contains("Cannot verify merged commits"), "{error}");
            assert!(rev_at(&repo, "refs/heads/no-history").is_ok());
        }
    }

    /// A branch sitting exactly on the default branch's tip never merged
    /// anything: it has no commits of its own. `--is-ancestor` is satisfied
    /// here and by a genuinely merged branch alike, and reporting both as
    /// merged told Boss that a worktree holding 429 uncommitted lines had
    /// nothing to lose.
    #[test]
    fn a_workspace_on_the_default_tip_is_in_sync_not_merged() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_worktree(&repo, "untouched");

        let status = inspect_workspace_lifecycle(&repo, "untouched");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
        assert_eq!(status.dirty_files, Some(0));
        assert_eq!(status.removal_safety, WorkspaceRemovalSafety::Safe);
    }

    // Catches: an explicit SHA for the default tip marks a new branch as merged.
    #[test]
    fn a_workspace_created_from_default_tip_sha_is_in_sync() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let tip = rev_at(&repo, "HEAD").unwrap();
        let config = WorktreeConfig {
            task_name: "sha-origin".into(),
            base_repo: repo.to_string_lossy().into_owned(),
            branch: Some("sha-origin".into()),
            create_branch: true,
        };
        let workspace = create_workspace_unwarmed(&workspaces, &config, Some(&tip)).unwrap();
        let status = inspect_workspace_lifecycle(&repo, "sha-origin");
        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
        assert_eq!(status.dirty_files, Some(0));
        commit_file(&repo, "default-advanced.txt", "new default work\n");
        assert_eq!(
            inspect_workspace_lifecycle(&repo, "sha-origin").commit_status,
            WorkspaceCommitStatus::InSync
        );
        assert!(workspace.path.exists());
    }

    // Catches: a shared HEAD/config read is repeated once per workspace on every refresh.
    #[test]
    fn monitoring_refresh_reads_shared_files_once_not_per_worktree() {
        let (_temp, repo, _) = workspace_fixture();
        let branches: Vec<_> = (0..8).map(|i| format!("bounded-{i}")).collect();
        for branch in &branches {
            add_worktree(&repo, branch);
        }
        let before = monitoring_ref_keys(&repo, &branches).unwrap();
        let checkout = resolve_any_workspace(&repo, &branches[0]).unwrap();
        commit_file(Path::new(&checkout.path), "bounded.txt", "one change\n");
        MONITORING_COMMON_READS.with(|reads| reads.set(0));
        let after = monitoring_ref_keys(&repo, &branches).unwrap();
        let reads = MONITORING_COMMON_READS.with(std::cell::Cell::get);
        assert_ne!(before[&branches[0]], after[&branches[0]]);
        for branch in &branches[1..] {
            assert_eq!(before[branch], after[branch]);
        }
        assert!(
            reads <= 2,
            "shared HEAD/config file opens after one commit: {reads}; limit 2, independent of 8 worktrees"
        );
    }

    // Catches: one commit enumerates every ref and reopens every sibling reflog.
    #[test]
    fn monitoring_one_commit_reads_only_changed_ref_and_history() {
        let (_temp, repo, _) = workspace_fixture();
        // Recent Git versions can pack refs during commit's auto-maintenance.
        // This case measures one loose-ref update; packed-ref invalidation is
        // covered by monitoring_shared_snapshot_keeps_integration_dependencies_current.
        git_cmd(&repo)
            .args(["config", "maintenance.auto", "false"])
            .run()
            .expect("disable unrelated automatic ref packing");
        let branches: Vec<_> = (0..16).map(|i| format!("incremental-{i}")).collect();
        for branch in &branches {
            add_worktree(&repo, branch);
        }
        let before = monitoring_ref_keys(&repo, &branches).unwrap();
        let checkout = resolve_any_workspace(&repo, &branches[0]).unwrap();
        commit_file(Path::new(&checkout.path), "incremental.txt", "one change\n");
        MONITORING_COMMON_READS.with(|reads| reads.set(0));
        MONITORING_REF_ENUMERATIONS.with(|reads| reads.set(0));
        MONITORING_LOG_READS.with(|reads| reads.set(0));
        let after = monitoring_ref_keys(&repo, &branches).unwrap();
        assert_ne!(before[&branches[0]], after[&branches[0]]);
        for branch in &branches[1..] {
            assert_eq!(before[branch], after[branch]);
        }
        let common = MONITORING_COMMON_READS.with(std::cell::Cell::get);
        let enumerations = MONITORING_REF_ENUMERATIONS.with(std::cell::Cell::get);
        let logs = MONITORING_LOG_READS.with(std::cell::Cell::get);
        assert!(
            common == 0 && enumerations == 0 && logs <= 1,
            "one commit: {common} unchanged common reads, {enumerations} full ref enumerations, {logs} reflog reads; expected 0, 0, at most 1"
        );
    }

    // Catches: a branch-only event stats sibling refs/logs or forgets its own reflog.
    #[test]
    fn monitoring_path_update_does_not_probe_sibling_signatures() {
        let (_temp, repo, _) = workspace_fixture();
        let branches: Vec<_> = (0..16).map(|i| format!("event-{i}")).collect();
        for branch in &branches {
            add_worktree(&repo, branch);
        }
        set_monitoring_watch_active(&repo, true);
        monitoring_paths_changed(&repo, &[repo.join(".git")]);
        let before = monitoring_ref_keys(&repo, &branches).unwrap();
        let checkout = resolve_any_workspace(&repo, &branches[0]).unwrap();
        commit_file(Path::new(&checkout.path), "event.txt", "changed\n");
        // The adapter receives a real Git ref path, not a synthesized file format.
        monitoring_paths_changed(&repo, &[repo.join(".git/refs/heads").join(&branches[0])]);
        MONITORING_SIGNATURE_READS.with(|reads| reads.set(0));
        let after = monitoring_ref_keys(&repo, &branches).unwrap();
        assert_ne!(before[&branches[0]], after[&branches[0]]);
        for branch in &branches[1..] {
            assert_eq!(before[branch], after[branch]);
        }
        let signatures = MONITORING_SIGNATURE_READS.with(std::cell::Cell::get);
        assert!(
            signatures <= 2,
            "changed-branch reflog signatures: {signatures}; sibling signatures must not be probed"
        );
        // A failed/stopped watcher must not seal the cached generation forever.
        set_monitoring_watch_active(&repo, false);
        commit_file(Path::new(&checkout.path), "event.txt", "changed again\n");
        let fallback = monitoring_ref_keys(&repo, &branches).unwrap();
        assert_ne!(after[&branches[0]], fallback[&branches[0]]);
    }

    // Catches: batching misses packed refs, a moved remote, or the integration HEAD.
    #[test]
    fn monitoring_shared_snapshot_keeps_integration_dependencies_current() {
        let (_temp, repo, _) = workspace_fixture();
        let checkout = add_worktree(&repo, "snapshot-feature");
        commit_file(&checkout, "feature.txt", "own work\n");
        let branches = vec!["snapshot-feature".to_owned()];
        let key = || {
            monitoring_ref_keys(&repo, &branches)
                .unwrap()
                .remove(&branches[0])
                .unwrap()
        };
        let workspace = resolve_any_workspace(&repo, "snapshot-feature").unwrap();
        let status = || {
            inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false).commit_status
        };
        let initial = key();
        assert_eq!(status(), WorkspaceCommitStatus::Unmerged);
        git_cmd(&repo)
            .args(["pack-refs", "--all", "--prune"])
            .run()
            .unwrap();
        assert_eq!(
            initial,
            key(),
            "packing unchanged refs must not change semantic keys"
        );
        git_cmd(&repo)
            .args([
                "update-ref",
                "refs/remotes/other/topic",
                "refs/heads/snapshot-feature",
            ])
            .run()
            .unwrap();
        let remote = key();
        assert_eq!(status(), WorkspaceCommitStatus::PushedUnmerged);
        assert_ne!(
            initial, remote,
            "a remote containment proof must invalidate the key"
        );
        commit_file(&repo, "default.txt", "main moved\n");
        git_cmd(&repo)
            .args([
                "merge",
                "--no-ff",
                "snapshot-feature",
                "-m",
                "integrate feature",
            ])
            .run()
            .unwrap();
        let main = key();
        assert_eq!(status(), WorkspaceCommitStatus::Merged);
        assert_ne!(
            remote, main,
            "main checkout ancestry must invalidate the key"
        );
        git_cmd(&repo)
            .args(["config", "tuic.test", "changed"])
            .run()
            .unwrap();
        assert_ne!(main, key(), "configuration must invalidate the key");
        assert_eq!(status(), WorkspaceCommitStatus::Merged);
        assert!(monitoring_ref_keys(&repo, &[]).unwrap().is_empty());
    }

    // Catches: a transient PR proof-provider failure permanently poisons the merged badge.
    #[test]
    fn critic_gitpoll_pr_lookup_recovery_refreshes_merged_badge_without_ref_move() {
        let (_temp, repo, _) = workspace_fixture();
        let branch = "critic-pr-recovery";
        let path = add_worktree(&repo, branch);
        commit_file(&path, "feature.txt", "own work\n");
        commit_file(&repo, "default.txt", "unrelated default work\n");
        let workspace = resolve_any_workspace(&repo, branch).unwrap();
        let key = monitoring_ref_key(&repo, branch).unwrap();
        let first = inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(first.commit_status, WorkspaceCommitStatus::Unmerged);
        // The existing proof-provider boundary uses false for both no proof and lookup failure.
        // No fake GitHub payload is involved: the provider is now able to prove this tip.
        let fresh = inspect_workspace_lifecycle_with_pr(&repo, branch, |_, _, _| true);
        assert_eq!(fresh.commit_status, WorkspaceCommitStatus::Merged);
        assert_eq!(fresh.merge_proof.as_deref(), Some("github_pr"));
        let next_key = monitoring_ref_key(&repo, branch).unwrap();
        assert_eq!(key, next_key);
        let recovered = inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| true);
        assert_eq!(recovered.commit_status, WorkspaceCommitStatus::Merged);
        assert_eq!(recovered.merge_proof.as_deref(), Some("github_pr"));
    }

    // Catches: deduplicating by pathname collapses separate staged-deletion and untracked rows.
    #[test]
    fn critic_gitpoll_cached_removal_keeps_porcelain_dirty_badge_count() {
        let (_temp, repo, _) = workspace_fixture();
        let branch = "critic-index-removal";
        let path = add_worktree(&repo, branch);
        let workspace = resolve_any_workspace(&repo, branch).unwrap();
        git_cmd(&path)
            .args(["rm", "--cached", "README.md"])
            .run()
            .unwrap();
        let porcelain = git_cmd(&path)
            .args([
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ])
            .run()
            .unwrap()
            .stdout;
        assert!(porcelain.lines().any(|line| line == "D  README.md"));
        assert!(porcelain.lines().any(|line| line == "?? README.md"));
        let status = inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(status.dirty_files, Some(2));
        assert_eq!(status.removal_safety, WorkspaceRemovalSafety::RequiresForce);
    }

    // Catches: removal trusting a cached clean badge after an initialized submodule is edited.
    #[test]
    fn critic_gitpoll_removal_rechecks_submodule_after_clean_monitoring() {
        let (_temp, repo, _) = workspace_fixture();
        add_populated_submodule(&repo);
        let branch = "critic-submodule-dirty";
        let path = add_worktree(&repo, branch);
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let workspace = resolve_any_workspace(&repo, branch).unwrap();
        let clean = inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(clean.dirty_files, Some(0));
        fs::write(
            path.join("modules/local/module.txt"),
            "unsaved module work\n",
        )
        .unwrap();
        let dirty = inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(dirty.dirty_files, Some(1));
        let removal =
            remove_worktree_by_workspace_id(&repo.to_string_lossy(), branch, true, None, false);
        let error = removal.expect_err("removal must refuse newly dirty submodule state");
        assert!(
            error.contains("uncommitted changes"),
            "unexpected refusal: {error}"
        );
        assert_eq!(
            fs::read_to_string(path.join("modules/local/module.txt")).unwrap(),
            "unsaved module work\n",
        );
    }

    // Catches file-save fan-out re-running destructive preflight and integration
    // commands. Compare old and monitoring paths with identical real repositories.
    #[test]
    fn monitoring_gitpoll_eleven_writers_do_not_spawn_integration_processes() {
        let (_temp, repo, _) = workspace_fixture();
        let mut workspaces = Vec::new();
        for i in 0..11 {
            let branch = format!("writer-{i}");
            let path = add_worktree(&repo, &branch);
            commit_file(&path, &format!("feature-{i}.txt"), "own commit\n");
            workspaces.push(WorkspaceWorktree {
                branch,
                path: path.to_string_lossy().into_owned(),
                kind: WorkspaceKind::Worktree,
                creator_session: None,
                warm_artifacts: None,
                lifecycle_status: None,
            });
        }
        commit_file(&repo, "default.txt", "default advanced\n");
        let ref_keys: Vec<_> = workspaces
            .iter()
            .map(|w| monitoring_ref_key(&repo, &w.branch).unwrap())
            .collect();
        for workspace in &workspaces {
            inspect_workspace_monitoring_with_pr(&repo, workspace, |_, _, _| false);
        }
        crate::git::get_merged_branches_impl(&repo).unwrap();
        crate::git_cli::take_command_counts();
        for round in 0..3 {
            for workspace in &workspaces {
                std::fs::write(
                    Path::new(&workspace.path).join("active.txt"),
                    format!("{round}"),
                )
                .unwrap();
                let status = inspect_workspace_lifecycle(&repo, &workspace.branch);
                assert_eq!(status.dirty_files, Some(1));
            }
        }
        let before = crate::git_cli::take_command_counts();
        for round in 0..3 {
            for workspace in &workspaces {
                std::fs::write(
                    Path::new(&workspace.path).join("active.txt"),
                    format!("after {round}"),
                )
                .unwrap();
                assert_eq!(
                    monitoring_ref_key(&repo, &workspace.branch).unwrap(),
                    ref_keys[workspaces
                        .iter()
                        .position(|w| w.branch == workspace.branch)
                        .unwrap()]
                );
                let status =
                    inspect_workspace_monitoring_with_pr(&repo, workspace, |_, _, _| false);
                assert_eq!(status.dirty_files, Some(1));
                assert_eq!(status.commit_status, WorkspaceCommitStatus::Unmerged);
                assert!(status.dirty_fingerprint.is_none());
                crate::git_reads::git_reads().diff_stats(Path::new(&workspace.path), None);
            }
            assert_eq!(
                crate::git::get_merged_branches_impl(&repo).unwrap(),
                [] as [std::string::String; 0]
            );
        }
        let after = crate::git_cli::take_command_counts();
        eprintln!("1491: 11 writers x 3 refreshes; before={before:?}; after={after:?}");
        // The uncached check ran the patch-id comparison, so `after` proves the cache.
        assert!(before.get("patch-id").copied().unwrap_or_default() > 0);
        // Two porcelain reads per lifecycle check since #2926-2a6b added the ignored-path fingerprint.
        assert_eq!(before.get("status"), Some(&66));
        assert!(
            after.is_empty(),
            "file saves must spawn no Git CLI reads: {after:?}"
        );
    }

    // Catches the repo-wide ref key: one agent commit in any worktree re-ran the whole
    // integration classifier (cherry, merge-tree, reflog) for every sibling branch.
    #[test]
    fn monitoring_gitpoll_commit_in_one_branch_does_not_reclassify_siblings() {
        let (_temp, repo, _) = workspace_fixture();
        let mut workspaces = Vec::new();
        for name in ["sibling-a", "sibling-b"] {
            let path = add_worktree(&repo, name);
            commit_file(&path, &format!("{name}.txt"), "own commit\n");
            workspaces.push((path, resolve_any_workspace(&repo, name).unwrap()));
        }
        commit_file(&repo, "default.txt", "default advanced\n");
        for (_, workspace) in &workspaces {
            inspect_workspace_monitoring_with_pr(&repo, workspace, |_, _, _| false);
        }
        let key_a = monitoring_ref_key(&repo, "sibling-a").unwrap();
        let key_b = monitoring_ref_key(&repo, "sibling-b").unwrap();
        commit_file(&workspaces[1].0, "more.txt", "second commit\n");
        crate::git_cli::take_command_counts();
        let a = inspect_workspace_monitoring_with_pr(&repo, &workspaces[0].1, |_, _, _| false);
        let sibling_spawns = crate::git_cli::take_command_counts();
        assert_eq!(a.commit_status, WorkspaceCommitStatus::Unmerged);
        assert_eq!(monitoring_ref_key(&repo, "sibling-a").unwrap(), key_a);
        assert!(
            sibling_spawns.is_empty(),
            "a commit in sibling-b re-ran Git for sibling-a: {sibling_spawns:?}"
        );
        assert_ne!(monitoring_ref_key(&repo, "sibling-b").unwrap(), key_b);
        inspect_workspace_monitoring_with_pr(&repo, &workspaces[1].1, |_, _, _| false);
        assert!(
            !crate::git_cli::take_command_counts().is_empty(),
            "the branch that moved must be reclassified"
        );
    }

    // Catches cached unmerged badges surviving a main ref movement.
    #[test]
    fn monitoring_gitpoll_merge_refreshes_on_ref_move_and_keeps_dirty_badge() {
        let (_temp, repo, _) = workspace_fixture();
        let branch = "monitor-merge";
        let path = add_worktree(&repo, branch);
        commit_file(&path, "feature.txt", "own commit\n");
        commit_file(&repo, "default.txt", "default advanced\n");
        let workspace = resolve_any_workspace(&repo, branch).unwrap();
        let key = monitoring_ref_key(&repo, branch).unwrap();
        assert_eq!(
            inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false).commit_status,
            WorkspaceCommitStatus::Unmerged
        );
        git_cmd(&repo)
            .args(["merge", "--no-ff", branch, "--no-edit"])
            .run()
            .unwrap();
        std::fs::write(path.join("dirty.txt"), "keep me").unwrap();
        let next = monitoring_ref_key(&repo, branch).unwrap();
        assert_ne!(key, next);
        let status = inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
        assert_eq!(status.dirty_files, Some(1));
        assert_eq!(status.removal_safety, WorkspaceRemovalSafety::RequiresForce);
        assert!(
            crate::git::get_merged_branches_impl(&repo)
                .unwrap()
                .contains(&branch.to_string())
        );
    }

    // Catches double counting MM, stale dirty counts, rename and CLI fallback drift.
    #[test]
    fn monitoring_gitpoll_dirty_paths_match_fresh_porcelain() {
        let (_temp, repo, _) = workspace_fixture();
        let path = add_worktree(&repo, "monitor-dirty");
        let workspace = resolve_any_workspace(&repo, "monitor-dirty").unwrap();
        std::fs::write(path.join("README.md"), "staged\n").unwrap();
        git_cmd(&path).args(["add", "README.md"]).run().unwrap();
        std::fs::write(path.join("README.md"), "staged and modified\n").unwrap();
        std::fs::create_dir_all(path.join("nested")).unwrap();
        std::fs::write(path.join("nested/a.txt"), "untracked").unwrap();
        std::fs::write(path.join("nested/b.txt"), "untracked").unwrap();
        let read = || inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(read().dirty_files, Some(dirty_files_at(&path).unwrap()));
        assert_eq!(read().dirty_files, Some(3));
        git_cmd(&path)
            .args(["reset", "--hard", "HEAD"])
            .run()
            .unwrap();
        git_cmd(&path).args(["clean", "-fd"]).run().unwrap();
        git_cmd(&path)
            .args(["mv", "README.md", "renamed.md"])
            .run()
            .unwrap();
        assert_eq!(read().dirty_files, Some(dirty_files_at(&path).unwrap()));
        git_cmd(&path)
            .args(["reset", "--hard", "HEAD"])
            .run()
            .unwrap();
        assert_eq!(read().dirty_files, Some(0));
        // Force the established sparse-checkout fallback; no invented Git output.
        git_cmd(&path)
            .args(["config", "core.sparseCheckout", "true"])
            .run()
            .unwrap();
        std::fs::write(path.join("fallback.txt"), "dirty").unwrap();
        assert_eq!(read().dirty_files, Some(dirty_files_at(&path).unwrap()));
    }

    /// A branch created at an older main tip has no work of its own even after
    /// main advances. Its removal can still be confirmed explicitly.
    #[test]
    fn a_workspace_behind_the_default_tip_without_own_commits_is_in_sync() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "trails");
        commit_file(&repo, "moved-on.txt", "default branch advanced\n");

        let status = inspect_workspace_lifecycle(&repo, "trails");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
        assert_eq!(status.dirty_files, Some(0));
        assert!(worktree.exists());
        let outcome =
            remove_worktree_by_workspace_id(&repo.to_string_lossy(), "trails", true, None, false)
                .unwrap();
        assert_eq!(outcome.removal_rule, "in_sync");
    }

    // RED: lifecycle_status_names_exact_tip_base_and_proof_source — catches: a merged verdict
    // that carries no tip/base, so a consumer cannot tell which commits the proof covered.
    #[test]
    fn lifecycle_status_names_exact_tip_base_and_proof_source() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "proof-ids");
        commit_file(&worktree, "feature.txt", "completed work\n");
        git_cmd(&repo)
            .args(["merge", "proof-ids", "--no-edit"])
            .run()
            .unwrap();
        let tip = rev_at(&worktree, "HEAD").unwrap();
        let base = rev_at(&repo, "HEAD").unwrap();

        let status = inspect_workspace_lifecycle(&repo, "proof-ids");
        let wire = serde_json::to_value(&status).unwrap();

        assert_eq!(status.tip.as_deref(), Some(tip.as_str()));
        assert_eq!(status.base.as_deref(), Some(base.as_str()));
        assert_eq!(wire["proof_source"], "ancestry");
        assert_eq!(wire["tip"], tip);
        assert_eq!(wire["base"], base);
    }

    #[test]
    fn a_branch_with_own_commits_merged_into_main_remains_eligible_for_cleanup() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "completed-feature");
        commit_file(&worktree, "feature.txt", "completed work\n");
        git_cmd(&repo)
            .args(["merge", "completed-feature", "--no-edit"])
            .run()
            .unwrap();
        commit_file(&repo, "later.txt", "main advanced\n");

        let status = inspect_workspace_lifecycle(&repo, "completed-feature");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
        assert_eq!(status.merge_proof.as_deref(), Some("ancestry"));
        assert!(worktree.exists());
    }

    #[test]
    fn fast_forward_merge_of_own_commits_is_merged_even_at_the_default_tip() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "fast-forwarded");
        commit_file(&worktree, "feature.txt", "completed work\n");
        git_cmd(&repo)
            .args(["merge", "--ff-only", "fast-forwarded"])
            .run()
            .unwrap();

        let status = inspect_workspace_lifecycle(&repo, "fast-forwarded");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
    }

    // Catches: a reset to a default-branch ancestor by SHA being treated as completed work.
    #[test]
    fn branch_reset_to_default_ancestor_by_sha_stays_in_sync() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let ancestor = quick_commit(&repo, "HEAD").unwrap().to_string();
        commit_file(&repo, "new.txt", "main moved\n");
        let worktree = add_worktree(&repo, "reset-ancestor");
        git_cmd(&worktree)
            .args(["reset", "--hard", &ancestor])
            .run()
            .unwrap();
        let status = inspect_workspace_lifecycle(&repo, "reset-ancestor");
        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
    }

    // Catches: only a full 40/64-hex SHA being accepted, while Git records the reset
    // target as typed (`reset: moving to 80ad624a8` in the 2026-11-23 incident).
    #[test]
    fn branch_reset_to_default_ancestor_by_short_sha_stays_in_sync() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let ancestor = quick_commit(&repo, "HEAD").unwrap().to_string();
        commit_file(&repo, "new.txt", "main moved\n");
        let worktree = add_worktree(&repo, "reset-short");
        git_cmd(&worktree)
            .args(["reset", "--hard", &ancestor[..9]])
            .run()
            .unwrap();
        let status = inspect_workspace_lifecycle(&repo, "reset-short");
        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
    }

    // Catches: a reset to the remote default branch being treated as completed work.
    #[test]
    fn branch_reset_to_origin_default_stays_in_sync() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        git_cmd(&repo)
            .args(["remote", "add", "origin", &repo.to_string_lossy()])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["fetch", "origin", &base_branch_of(&repo)])
            .run()
            .unwrap();
        commit_file(&repo, "new.txt", "main moved\n");
        let worktree = add_worktree(&repo, "reset-origin");
        git_cmd(&worktree)
            .args([
                "reset",
                "--hard",
                &format!("origin/{}", base_branch_of(&repo)),
            ])
            .run()
            .unwrap();
        let status = inspect_workspace_lifecycle(&repo, "reset-origin");
        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
    }

    #[test]
    fn branch_fast_forwarded_to_new_main_without_own_commits_stays_in_sync() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "following-main");
        commit_file(&repo, "new.txt", "main moved\n");
        git_cmd(&worktree)
            .args(["merge", "--ff-only", &base_branch_of(&repo)])
            .run()
            .unwrap();

        let status = inspect_workspace_lifecycle(&repo, "following-main");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
    }

    #[test]
    fn branch_pulled_to_new_main_without_own_commits_stays_in_sync() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "pulling-main");
        commit_file(&repo, "new.txt", "main moved\n");
        git_cmd(&worktree)
            .args([
                "pull",
                "--ff-only",
                &repo.to_string_lossy(),
                &base_branch_of(&repo),
            ])
            .run()
            .unwrap();

        let status = inspect_workspace_lifecycle(&repo, "pulling-main");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
    }

    #[test]
    fn branch_tracking_main_and_pulled_without_own_commits_stays_in_sync() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "tracking-main");
        git_cmd(&repo)
            .args(["remote", "add", "origin", &repo.to_string_lossy()])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["fetch", "origin", &base_branch_of(&repo)])
            .run()
            .unwrap();
        git_cmd(&worktree)
            .args([
                "branch",
                "--set-upstream-to",
                &format!("origin/{}", base_branch_of(&repo)),
            ])
            .run()
            .unwrap();
        commit_file(&repo, "new.txt", "main moved\n");
        git_cmd(&worktree).args(["pull"]).run().unwrap();

        let status = inspect_workspace_lifecycle(&repo, "tracking-main");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
    }

    #[test]
    fn branch_pulled_from_non_default_upstream_is_merged_after_integration() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let source = add_worktree(&repo, "source-work");
        commit_file(&source, "feature.txt", "source work\n");
        let tracking = add_worktree(&repo, "tracking-source");
        git_cmd(&repo)
            .args(["remote", "add", "origin", &repo.to_string_lossy()])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["fetch", "origin", "source-work"])
            .run()
            .unwrap();
        git_cmd(&tracking)
            .args(["branch", "--set-upstream-to", "origin/source-work"])
            .run()
            .unwrap();
        git_cmd(&tracking).args(["pull"]).run().unwrap();
        git_cmd(&repo)
            .args(["merge", "--ff-only", "source-work"])
            .run()
            .unwrap();

        let status = inspect_workspace_lifecycle(&repo, "tracking-source");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
    }

    #[test]
    fn branch_rebased_to_new_main_without_own_commits_stays_in_sync() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "rebasing-main");
        commit_file(&repo, "new.txt", "main moved\n");
        git_cmd(&worktree)
            .args(["rebase", &base_branch_of(&repo)])
            .run()
            .unwrap();

        let status = inspect_workspace_lifecycle(&repo, "rebasing-main");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
    }

    #[test]
    fn branch_created_from_non_default_commits_is_merged_even_without_later_edits() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let source = add_worktree(&repo, "source-branch");
        commit_file(&source, "source.txt", "source work\n");
        let derived = workspaces.join("derived");
        fs::create_dir_all(&workspaces).unwrap();
        git_cmd(&repo)
            .args([
                "worktree",
                "add",
                "-b",
                "derived",
                &derived.to_string_lossy(),
                "source-branch",
            ])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["merge", "--ff-only", "source-branch"])
            .run()
            .unwrap();

        let status = inspect_workspace_lifecycle(&repo, "derived");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
    }

    #[test]
    fn a_workspace_with_its_own_commit_is_unmerged() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "diverged");
        commit_file(&worktree, "own.txt", "only here\n");

        let status = inspect_workspace_lifecycle(&repo, "diverged");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Unmerged);
        assert_eq!(status.removal_safety, WorkspaceRemovalSafety::Safe);
    }

    #[test]
    fn a_squashed_pr_with_a_merge_commit_needs_github_proof() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let worktree = add_worktree(&repo, "pr-squashed");
        commit_file(&worktree, "feature.txt", "feature\n");
        commit_file(&repo, "base.txt", "base changed\n");
        git_cmd(&worktree)
            .args(["merge", "--no-ff", "main", "--no-edit"])
            .run()
            .unwrap();
        let local_tip = rev_at(&worktree, "HEAD").unwrap();
        commit_file(&worktree, "pr-extra.txt", "included in PR\n");
        let pr_head = rev_at(&worktree, "HEAD").unwrap();
        git_cmd(&worktree)
            .args(["reset", "--hard", &local_tip])
            .run()
            .unwrap();
        // The squash on the default branch need not preserve the PR's patches.
        commit_file(&repo, "squashed.txt", "squash result\n");
        let api = serde_json::json!([{"data": {"repository": {"pullRequests": {"nodes": [{
            "number": 42,
            "state": "MERGED",
            "headRefName": "pr-squashed",
            "headRefOid": pr_head
        }]}}}}]);

        let status = inspect_workspace_lifecycle_with_pr_fixture(&repo, "pr-squashed", &api);

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
        let outcome = remove_worktree_by_workspace_id_with_confirmation_and_pr(
            &repo.to_string_lossy(),
            "pr-squashed",
            true,
            None,
            false,
            false,
            None,
            |repo, branch, tip| merged_pr_proof_from_pages(repo, branch, tip, &api),
        )
        .unwrap();
        assert_eq!(outcome.removal_rule, "github_pr");
        assert!(!worktree.exists());
    }

    #[test]
    fn a_branch_contained_in_the_checked_out_integration_branch_is_merged() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        git_cmd(&repo)
            .args([
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["checkout", "-b", "integration"])
            .run()
            .unwrap();
        let worktree = add_worktree(&repo, "integrated-feature");
        commit_file(&worktree, "feature.txt", "feature\n");
        git_cmd(&repo)
            .args(["merge", "integrated-feature", "--no-edit"])
            .run()
            .unwrap();
        commit_file(&repo, "later.txt", "integration advanced\n");

        let status = inspect_workspace_lifecycle(&repo, "integrated-feature");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "integrated-feature",
            true,
            None,
            false,
        )
        .unwrap();
        assert_eq!(outcome.removal_rule, "integration_ancestry");
    }

    fn inspect_workspace_lifecycle_with_pr_fixture(
        repo: &Path,
        workspace_id: &str,
        api: &serde_json::Value,
    ) -> WorkspaceLifecycleStatus {
        inspect_workspace_lifecycle_with_pr(repo, workspace_id, |repo, branch, tip| {
            merged_pr_proof_from_pages(repo, branch, tip, api)
        })
    }

    #[test]
    fn github_pr_proof_rejects_open_closed_and_stale_heads() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "pr-safety");
        let base = rev_at(&repo, "HEAD").unwrap();
        commit_file(&worktree, "feature.txt", "feature\n");
        let tip = rev_at(&worktree, "HEAD").unwrap();
        for (name, state, head_branch, head_sha) in [
            ("open", "OPEN", "pr-safety", tip.as_str()),
            ("closed", "CLOSED", "pr-safety", tip.as_str()),
            ("wrong branch", "MERGED", "other-branch", tip.as_str()),
            ("tip ahead", "MERGED", "pr-safety", base.as_str()),
        ] {
            let api = serde_json::json!([{"data": {"repository": {"pullRequests": {"nodes": [{
                "number": 42,
                "state": state,
                "headRefName": head_branch,
                "headRefOid": head_sha
            }]}}}}]);
            let status = inspect_workspace_lifecycle_with_pr_fixture(&repo, "pr-safety", &api);
            assert_eq!(
                status.commit_status,
                WorkspaceCommitStatus::Unmerged,
                "{name}"
            );
        }
        assert!(worktree.exists());
    }

    #[test]
    fn github_pr_proof_rejects_a_partial_graphql_error() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "pr-error");
        commit_file(&worktree, "feature.txt", "feature\n");
        let tip = rev_at(&worktree, "HEAD").unwrap();
        let api = serde_json::json!([{
            "errors": [{"message": "partial response"}],
            "data": {"repository": {"pullRequests": {"nodes": [{
                "number": 42,
                "state": "MERGED",
                "headRefName": "pr-error",
                "headRefOid": tip
            }]}}}
        }]);

        let status = inspect_workspace_lifecycle_with_pr_fixture(&repo, "pr-error", &api);
        assert_eq!(status.commit_status, WorkspaceCommitStatus::Unmerged);
    }

    #[test]
    fn github_pr_proof_fetches_the_head_and_checks_the_api_sha() {
        let (temp, repo, _workspaces) = workspace_fixture();
        let remote = temp.path().join("remote.git");
        git_cmd(temp.path())
            .args(["init", "--bare", remote.to_str().unwrap()])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["remote", "add", "origin", remote.to_str().unwrap()])
            .run()
            .unwrap();
        let worktree = add_worktree(&repo, "pr-fetch");
        commit_file(&worktree, "feature.txt", "feature\n");
        git_cmd(&worktree)
            .args(["push", "origin", "HEAD:refs/heads/pr-source"])
            .run()
            .unwrap();
        let upstream = temp.path().join("upstream");
        git_cmd(temp.path())
            .args([
                "clone",
                remote.to_str().unwrap(),
                upstream.to_str().unwrap(),
            ])
            .run()
            .unwrap();
        git_cmd(&upstream)
            .args(["config", "user.email", "test@test.com"])
            .run()
            .unwrap();
        git_cmd(&upstream)
            .args(["config", "user.name", "Test"])
            .run()
            .unwrap();
        git_cmd(&upstream)
            .args(["checkout", "-b", "pr-head", "origin/pr-source"])
            .run()
            .unwrap();
        commit_file(&upstream, "extra.txt", "PR advanced\n");
        let head = rev_at(&upstream, "HEAD").unwrap();
        git_cmd(&upstream)
            .args(["push", "origin", "HEAD:refs/pull/42/head"])
            .run()
            .unwrap();
        assert!(
            git_cmd(&repo)
                .args(["cat-file", "-e", &format!("{head}^{{commit}}")])
                .run_silent()
                .is_none()
        );
        let api = |sha: &str| {
            serde_json::json!([{"data": {"repository": {"pullRequests": {"nodes": [{
                "number": 42,
                "state": "MERGED",
                "headRefName": "pr-fetch",
                "headRefOid": sha
            }]}}}}])
        };

        let status = inspect_workspace_lifecycle_with_pr_fixture(&repo, "pr-fetch", &api(&head));
        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
        assert_eq!(status.merge_proof.as_deref(), Some("github_pr"));
        commit_file(&upstream, "not-in-pr.txt", "newer\n");
        let stale_api_head = rev_at(&upstream, "HEAD").unwrap();
        let status =
            inspect_workspace_lifecycle_with_pr_fixture(&repo, "pr-fetch", &api(&stale_api_head));
        assert_eq!(status.commit_status, WorkspaceCommitStatus::PushedUnmerged);
        assert_eq!(
            status.merge_proof.as_deref(),
            Some("refs/remotes/origin/pr-source")
        );
    }

    // Audit cases: wiz POC-00168/170 landed together in squash 4a190ec8;
    // tuic backup/worktree-v4 has revised twins; parked WIP has unique files.
    fn integration_1295_fixture(message: bool, unique: bool) -> (TempDir, PathBuf, PathBuf) {
        let (temp, repo, _) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let wt = add_worktree(&repo, "audit-1295");
        commit_file(&wt, "first.txt", "first landed change\n");
        commit_file(&wt, "second.txt", "second landed change\n");
        fs::write(repo.join("first.txt"), "first landed change\n").unwrap();
        fs::write(repo.join("second.txt"), "second landed change\n").unwrap();
        git_cmd(&repo).args(["add", "."]).run().unwrap();
        git_cmd(&repo)
            .args([
                "commit",
                "-m",
                if message {
                    "release squash\n\nfirst.txt\nsecond.txt"
                } else {
                    "revised implementation"
                },
            ])
            .run()
            .unwrap();
        if unique {
            commit_file(&wt, "unique.txt", "unlanded work\n");
        }
        (temp, repo, wt)
    }

    #[test]
    fn content_heuristic_rejects_partial_binary_and_deleted_changes_1295() {
        let mut failures = Vec::new();
        for (name, branch, target) in [
            ("partial", "rule A\nrule B\nunique\n", "rule B\nrule A\n"),
            ("duplicate", "rule A\nrule A\nrule B\n", "rule B\nrule A\n"),
            ("binary", "rule A\0rule B\n", "rule B\0rule A\n"),
            ("no-newline", "rule A\nrule B", "rule B\nrule A\n"),
        ] {
            let (_temp, repo, _) = workspace_fixture();
            git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
            let wt = add_worktree(&repo, name);
            commit_file(&wt, "rules.txt", branch);
            commit_file(&repo, "rules.txt", target);
            if branch_integration_with_pr(&repo, name, |_, _, _| false)
                .unwrap()
                .integrated
            {
                failures.push(name);
            }
        }
        // Audit WIP: removing a base file is unique work even when added lines exist.
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let wt = add_worktree(&repo, "deleted-1295");
        fs::remove_file(wt.join("README.md")).unwrap();
        commit_file(&wt, "rules.txt", "rule A\nrule B\n");
        commit_file(&repo, "rules.txt", "rule B\nrule A\n");
        if branch_integration_with_pr(&repo, "deleted-1295", |_, _, _| false)
            .unwrap()
            .integrated
        {
            failures.push("deleted");
        }
        assert!(
            failures.is_empty(),
            "false integration proofs: {failures:?}"
        );
    }

    #[test]
    fn literal_path_content_proof_preserves_tip_after_worktree_removal_1295() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let wt = add_worktree(&repo, "literal-1295");
        // Brackets are legal across platforms. Do not interpret them as a glob.
        let name = "[literal].txt";
        commit_file(&wt, name, "rule A\n++literal\nrule B\n");
        commit_file(&repo, name, "rule B\nrule A\n++literal\nextra\n");
        let query = branch_integration_with_pr(&repo, "literal-1295", |_, _, _| false).unwrap();
        assert_eq!(query.proof.as_deref(), Some("content_superset"));
        #[cfg(unix)]
        let expected = format!(
            "{}/literal-1295",
            _temp.path().canonical_path().unwrap().display()
        );
        #[cfg(windows)]
        let expected = format!(
            "{}/literal-1295",
            _temp.path().display().to_string().replace('\\', "/")
        );
        assert_eq!(query.worktree_paths, vec![expected]);
        assert_eq!(
            Path::new(&query.worktree_paths[0])
                .canonical_path()
                .unwrap(),
            wt.canonical_path().unwrap()
        );
        git_cmd(&repo)
            .args(["update-ref", &query.archive_ref, &query.tip])
            .run()
            .unwrap();
        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "literal-1295",
            true,
            None,
            false,
        )
        .unwrap();
        assert_eq!(outcome.removal_rule, "content_superset");
        assert!(!wt.exists());
        assert!(rev_at(&repo, "refs/heads/literal-1295").is_err());
        assert_eq!(rev_at(&repo, &query.archive_ref).unwrap(), query.tip);
    }

    /// Catches: a tip archived at the tip-suffixed ref (reused branch name) reading
    /// "not archived", which blocks the content-proof deletion of preserved work.
    #[test]
    fn tip_archived_at_the_suffixed_ref_counts_as_archived_1462() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let wt = add_worktree(&repo, "suffixed-1462");
        let name = "[literal].txt";
        commit_file(&wt, name, "rule A\n++literal\nrule B\n");
        commit_file(&repo, name, "rule B\nrule A\n++literal\nextra\n");
        let query = branch_integration_with_pr(&repo, "suffixed-1462", |_, _, _| false).unwrap();
        assert_eq!(query.proof.as_deref(), Some("content_superset"));
        assert!(!query.archived);
        let suffixed = format!("{}-{}", query.archive_ref, &query.tip[..7]);
        git_cmd(&repo)
            .args(["update-ref", &suffixed, &query.tip])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["worktree", "remove", "--force", &wt.to_string_lossy()])
            .run()
            .unwrap();
        let after = branch_integration_with_pr(&repo, "suffixed-1462", |_, _, _| false).unwrap();
        assert!(after.archived);
        assert_eq!(after.archive_ref, suffixed);
        assert_eq!(
            delete_integrated_local_branch(&repo.to_string_lossy(), "suffixed-1462")
                .unwrap()
                .proof
                .as_str(),
            "content_superset"
        );
        assert!(rev_at(&repo, "refs/heads/suffixed-1462").is_err());
    }

    /// Catches a branch filter that lists checkouts of other branches: those
    /// paths feed removal and archive decisions.
    #[test]
    fn worktree_paths_list_only_checkouts_of_the_queried_branch_1327() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let wt_a = add_worktree(&repo, "alpha-1327");
        let wt_b = add_worktree(&repo, "beta-1327");
        for (branch, own) in [("alpha-1327", &wt_a), ("beta-1327", &wt_b)] {
            let query = branch_integration_with_pr(&repo, branch, |_, _, _| false).unwrap();
            #[cfg(unix)]
            let expected = format!(
                "{}/{branch}",
                _temp.path().canonical_path().unwrap().display()
            );
            #[cfg(windows)]
            let expected = format!(
                "{}/{branch}",
                _temp.path().display().to_string().replace('\\', "/")
            );
            assert_eq!(query.worktree_paths, vec![expected]);
            assert_eq!(
                Path::new(&query.worktree_paths[0])
                    .canonical_path()
                    .unwrap(),
                own.canonical_path().unwrap()
            );
        }
    }

    #[test]
    fn branch_panel_and_safe_ui_delete_use_squash_proof_1295() {
        let (_temp, repo, wt) = integration_1295_fixture(true, false);
        let merged = crate::git::get_merged_branches_impl(&repo).unwrap();
        assert!(merged.contains(&"audit-1295".into()), "{merged:?}");
        git_cmd(&repo)
            .args(["worktree", "remove", &wt.to_string_lossy()])
            .run()
            .unwrap();
        assert!(
            crate::git::delete_branch_impl(&repo.to_string_lossy(), "audit-1295", false)
                .unwrap()
                .deleted
        );
        assert!(rev_at(&repo, "refs/heads/audit-1295").is_err());
    }

    #[test]
    fn diff_header_like_unique_lines_are_not_ignored_1295() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let wt = add_worktree(&repo, "header-lines-1295");
        commit_file(&wt, "rules.txt", "rule A\nrule B\n++unique unlanded line\n");
        commit_file(&repo, "rules.txt", "rule B\nrule A\nextra rule\n");
        let query =
            branch_integration_with_pr(&repo, "header-lines-1295", |_, _, _| false).unwrap();
        assert!(!query.integrated, "{query:?}");
        assert!(
            remove_worktree_by_workspace_id(
                &repo.to_string_lossy(),
                "header-lines-1295",
                true,
                None,
                false
            )
            .is_err()
        );
        assert!(wt.exists());
    }

    #[test]
    fn archive_hook_cannot_remove_content_proof_recovery_ref_1295() {
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let wt = add_worktree(&repo, "hook-1295");
        commit_file(&wt, "rules.txt", "rule A\nrule B\n");
        commit_file(&repo, "rules.txt", "rule B\nrule A\nextra rule\n");
        let tip = rev_at(&repo, "refs/heads/hook-1295").unwrap();
        git_cmd(&repo)
            .args(["update-ref", "refs/archive/hook-1295", &tip])
            .run()
            .unwrap();
        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "hook-1295",
            true,
            Some("git update-ref -d refs/archive/hook-1295"),
            false,
        )
        .unwrap();
        assert!(outcome.branch_delete_warning.is_some(), "{outcome:?}");
        assert_eq!(rev_at(&repo, "refs/heads/hook-1295").unwrap(), tip);
    }

    #[test]
    fn audited_same_subject_twin_survives_later_refactoring_1295() {
        // Reduced c6585c43e -> main twin from backup/worktree-v4-466eb71a.
        // The audit compares added/deleted lines of same-subject commits,
        // not just whether those lines still exist after main refactors.
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        commit_file(&repo, "warm.rs", "old context\nold warmth\nlast context\n");
        let wt = add_worktree(&repo, "twin-1295");
        let subject = "fix(worktree): report pending warmth and serialize setup (closes #920-9947)";
        commit_file(
            &wt,
            "warm.rs",
            "old context\nuse std::sync::LazyLock;\nstatic NEXT_WARM_TOKEN: AtomicU64 = AtomicU64::new(1);\nlast context\n",
        );
        git_cmd(&wt)
            .args(["commit", "--amend", "-m", subject])
            .run()
            .unwrap();
        commit_file(
            &repo,
            "warm.rs",
            "new context\nold warmth\nchanged context\n",
        );
        commit_file(
            &repo,
            "warm.rs",
            "new context\nuse std::sync::LazyLock;\nstatic NEXT_WARM_TOKEN: AtomicU64 = AtomicU64::new(1);\nchanged context\n",
        );
        git_cmd(&repo)
            .args(["commit", "--amend", "-m", subject])
            .run()
            .unwrap();
        commit_file(
            &repo,
            "warm.rs",
            "new context\nstatic NEXT_WARM_TOKEN: AtomicU64 = AtomicU64::new(1);\nuse std::sync::LazyLock;\nchanged context\n",
        );
        let query = branch_integration_with_pr(&repo, "twin-1295", |_, _, _| false).unwrap();
        assert_eq!(
            query.proof.as_deref(),
            Some("content_superset"),
            "{query:?}"
        );
        assert!(query.archive_required);
        assert!(
            remove_worktree_by_workspace_id(
                &repo.to_string_lossy(),
                "twin-1295",
                true,
                None,
                false
            )
            .is_err()
        );
        assert!(wt.exists());
    }

    #[test]
    fn content_superset_requires_current_archive_before_deletion_1295() {
        // Audit: revised worktree twins have the same additions in new context.
        let (_temp, repo, _) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let wt = add_worktree(&repo, "content-1295");
        commit_file(&wt, "rules.txt", "rule A\nrule B\n");
        commit_file(&repo, "rules.txt", "rule B\nrule A\nextra rule\n");
        let tip = rev_at(&repo, "refs/heads/content-1295").unwrap();
        let status = inspect_workspace_lifecycle(&repo, "content-1295");
        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
        assert_eq!(status.merge_proof.as_deref(), Some("content_superset"));
        assert!(
            remove_worktree_by_workspace_id(
                &repo.to_string_lossy(),
                "content-1295",
                true,
                None,
                false
            )
            .is_err()
        );
        assert!(wt.exists());
        git_cmd(&repo)
            .args(["worktree", "remove", &wt.to_string_lossy()])
            .run()
            .unwrap();
        assert!(delete_integrated_local_branch(&repo.to_string_lossy(), "content-1295").is_err());
        assert_eq!(rev_at(&repo, "refs/heads/content-1295").unwrap(), tip);
        git_cmd(&repo)
            .args(["update-ref", "refs/archive/content-1295", "main"])
            .run()
            .unwrap();
        assert!(delete_integrated_local_branch(&repo.to_string_lossy(), "content-1295").is_err());
        assert_eq!(rev_at(&repo, "refs/heads/content-1295").unwrap(), tip);
        git_cmd(&repo)
            .args(["update-ref", "refs/archive/content-1295", &tip])
            .run()
            .unwrap();
        assert_eq!(
            delete_integrated_local_branch(&repo.to_string_lossy(), "content-1295")
                .unwrap()
                .proof
                .as_str(),
            "content_superset"
        );
        assert_eq!(rev_at(&repo, "refs/archive/content-1295").unwrap(), tip);
    }

    #[test]
    fn github_squash_message_bullets_report_the_real_audit_proof_1295() {
        // Verbatim excerpt of wiz 4a190ec8, PR #189 from the audit.
        let (_temp, repo, wt) = integration_1295_fixture(false, false);
        git_cmd(&wt)
            .args([
                "commit",
                "--amend",
                "-m",
                "fix(hud): add Opus 4.7 to pricing table (#343-d76a)",
            ])
            .run()
            .unwrap();
        // A one-subject release still corroborates the structural no-op proof.
        git_cmd(&repo).args(["commit", "--amend", "-m", "Poc 00170/wiz 5.0 pre (#189)\n\n* first.txt\n\n* fix(hud): add Opus 4.7 to pricing table (#343-d76a)"]).run().unwrap();
        let query = branch_integration_with_pr(&repo, "audit-1295", |_, _, _| false).unwrap();
        assert_eq!(query.proof.as_deref(), Some("squash_message"));
    }

    #[test]
    fn branch_integrations_look_up_pull_requests_concurrently_in_listing_order_1295() {
        // Catches: a sequential listing pays every GitHub lookup in turn, so a
        // repo with dozens of unmerged branches outlasts the MCP timeout.
        let (_temp, repo, _wt) = integration_1295_fixture(true, true);
        for n in 0..8 {
            git_cmd(&repo)
                .args(["branch", &format!("extra-1295-{n}"), "audit-1295"])
                .run()
                .unwrap();
        }
        let in_flight = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let listed = branch_integrations_with_pr(&repo, |_, _, _| {
            let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            // Hold this lookup open until a second one overlaps it, instead of a fixed
            // sleep: under a loaded full-suite run a 100 ms sleep can end before the next
            // worker thread is even scheduled, and "ran one at a time" then reads as a
            // sequential listing. The bound only matters when the listing really is
            // sequential (then every lookup waits it out and the assertion below fails).
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while peak.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            in_flight.fetch_sub(1, Ordering::SeqCst);
            false
        })
        .unwrap();
        assert!(
            peak.load(Ordering::SeqCst) > 1,
            "pull request lookups ran one at a time"
        );
        let expected = git_cmd(&repo)
            .args(["for-each-ref", "--format=%(refname:strip=2)", "refs/heads/"])
            .run()
            .unwrap()
            .stdout;
        assert_eq!(
            listed
                .iter()
                .map(|entry| entry.branch.as_str())
                .collect::<Vec<_>>(),
            expected.lines().collect::<Vec<_>>()
        );
    }

    fn add_extra_branches_1295(repo: &Path, count: usize) {
        for n in 0..count {
            git_cmd(repo)
                .args(["branch", &format!("extra-1295-{n:02}"), "audit-1295"])
                .run()
                .unwrap();
        }
    }

    fn listed_branches_1295(repo: &Path) -> Vec<String> {
        git_cmd(repo)
            .args(["for-each-ref", "--format=%(refname:strip=2)", "refs/heads/"])
            .run()
            .unwrap()
            .stdout
            .lines()
            .map(String::from)
            .collect()
    }

    #[test]
    fn branch_integrations_never_exceed_the_worker_bound_and_look_up_each_branch_once_1295() {
        // Catches: one thread per branch (unbounded fan-out hammers `gh` and trips
        // its rate limit), and a worker index race that skips or repeats a branch.
        let (_temp, repo, _wt) = integration_1295_fixture(true, true);
        add_extra_branches_1295(&repo, 18);
        let in_flight = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let calls = std::sync::Mutex::new(Vec::<String>::new());
        let listed = branch_integrations_with_pr(&repo, |_, branch, _| {
            let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            calls.lock().unwrap().push(branch.to_string());
            std::thread::sleep(Duration::from_millis(60));
            in_flight.fetch_sub(1, Ordering::SeqCst);
            false
        })
        .unwrap();
        assert!(
            peak.load(Ordering::SeqCst) <= BRANCH_INTEGRATION_WORKERS,
            "more than {BRANCH_INTEGRATION_WORKERS} lookups in flight: {}",
            peak.load(Ordering::SeqCst)
        );
        let mut calls = calls.into_inner().unwrap();
        calls.sort();
        let mut deduped = calls.clone();
        deduped.dedup();
        assert_eq!(calls, deduped, "a branch was looked up more than once");
        for n in 0..18 {
            assert!(
                calls.contains(&format!("extra-1295-{n:02}")),
                "extra-1295-{n:02} was never looked up"
            );
        }
        assert_eq!(listed.len(), listed_branches_1295(&repo).len());
    }

    #[test]
    fn branch_integrations_keep_listing_order_when_later_branches_finish_first_1295() {
        // Catches: results returned in completion order instead of listing order
        // (earlier-listed branches are made the slowest here).
        let (_temp, repo, _wt) = integration_1295_fixture(true, true);
        add_extra_branches_1295(&repo, 12);
        let expected = listed_branches_1295(&repo);
        let total = expected.len() as u64;
        let listed = branch_integrations_with_pr(&repo, |_, branch, _| {
            let index = expected.iter().position(|b| b == branch).unwrap() as u64;
            std::thread::sleep(Duration::from_millis((total - index) * 25));
            false
        })
        .unwrap();
        assert_eq!(
            listed.iter().map(|e| e.branch.clone()).collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn branch_integrations_attach_each_lookup_result_to_its_own_branch_1295() {
        // Catches: a result paired with a neighbouring branch after the concurrent
        // collect-and-sort (only extra-1295-05 is proven by a pull request).
        let (_temp, repo, _wt) = integration_1295_fixture(true, true);
        add_extra_branches_1295(&repo, 10);
        let listed = branch_integrations_with_pr(&repo, |_, branch, _| {
            std::thread::sleep(Duration::from_millis(20));
            branch == "extra-1295-05"
        })
        .unwrap();
        for entry in &listed {
            assert_eq!(
                entry.proof.as_deref() == Some("github_pr"),
                entry.branch == "extra-1295-05",
                "wrong pull request proof on {}",
                entry.branch
            );
            assert_eq!(
                entry.tip,
                rev_at(&repo, &format!("refs/heads/{}", entry.branch)).unwrap()
            );
        }
    }

    #[test]
    fn squash_merged_branch_is_integrated_1295() {
        let (_temp, repo, wt) = integration_1295_fixture(true, false);
        let status = inspect_workspace_lifecycle(&repo, "audit-1295");
        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
        assert_eq!(status.merge_proof.as_deref(), Some("squash_message"));
        git_cmd(&repo)
            .args(["worktree", "remove", &wt.to_string_lossy()])
            .run()
            .unwrap();
        assert_eq!(
            delete_integrated_local_branch(&repo.to_string_lossy(), "audit-1295")
                .unwrap()
                .proof
                .as_str(),
            "squash_message"
        );
        assert!(rev_at(&repo, "refs/heads/audit-1295").is_err());
    }

    #[test]
    fn noop_merge_branch_is_integrated_1295() {
        let (_temp, repo, wt) = integration_1295_fixture(false, false);
        let status = inspect_workspace_lifecycle(&repo, "audit-1295");
        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
        assert_eq!(status.merge_proof.as_deref(), Some("noop_merge"));
        git_cmd(&repo)
            .args(["worktree", "remove", &wt.to_string_lossy()])
            .run()
            .unwrap();
        assert_eq!(
            delete_integrated_local_branch(&repo.to_string_lossy(), "audit-1295")
                .unwrap()
                .proof
                .as_str(),
            "noop_merge"
        );
        assert!(rev_at(&repo, "refs/heads/audit-1295").is_err());
    }

    #[test]
    fn branch_with_unique_lines_is_not_integrated_1295() {
        let (_temp, repo, wt) = integration_1295_fixture(true, true);
        let tip = rev_at(&repo, "refs/heads/audit-1295").unwrap();
        assert_eq!(
            inspect_workspace_lifecycle(&repo, "audit-1295").commit_status,
            WorkspaceCommitStatus::Unmerged
        );
        git_cmd(&repo)
            .args(["worktree", "remove", &wt.to_string_lossy()])
            .run()
            .unwrap();
        assert!(delete_integrated_local_branch(&repo.to_string_lossy(), "audit-1295").is_err());
        assert_eq!(rev_at(&repo, "refs/heads/audit-1295").unwrap(), tip);
    }

    #[test]
    fn squash_merged_clean_workspace_is_removed_by_patch_equivalence() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        let worktree = add_worktree(&repo, "squashed");
        git_cmd(&repo)
            .args(["update-ref", "refs/remotes/origin/main", "HEAD"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args([
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ])
            .run()
            .unwrap();
        commit_file(&worktree, "same.txt", "same patch\n");
        fs::write(repo.join("same.txt"), "same patch\n").unwrap();
        git_cmd(&repo).args(["add", "same.txt"]).run().unwrap();
        git_cmd(&repo)
            .args(["commit", "-m", "squash equivalent"])
            .run()
            .unwrap();
        assert_ne!(
            git_cmd(&repo)
                .args(["rev-parse", "main"])
                .run()
                .unwrap()
                .stdout,
            git_cmd(&repo)
                .args(["rev-parse", "origin/main"])
                .run()
                .unwrap()
                .stdout,
            "the squash commit must exist only on local main"
        );

        let outcome =
            remove_worktree_by_workspace_id(&repo.to_string_lossy(), "squashed", true, None, false)
                .unwrap();

        assert_eq!(outcome.removal_rule, "patch_equivalence");
        assert!(!worktree.exists());
        assert!(
            git_cmd(&repo)
                .args(["show-ref", "--verify", "refs/heads/squashed"])
                .run_silent()
                .is_none()
        );
    }

    #[test]
    fn rebase_merged_clean_workspace_is_removed_by_patch_equivalence() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "rebased");
        commit_file(&worktree, "same.txt", "same patch\n");
        commit_file(&repo, "advance.txt", "advance\n");
        git_cmd(&repo)
            .args(["cherry-pick", "rebased"])
            .run()
            .unwrap();

        let outcome =
            remove_worktree_by_workspace_id(&repo.to_string_lossy(), "rebased", true, None, false)
                .unwrap();

        assert_eq!(outcome.removal_rule, "patch_equivalence");
        assert!(!worktree.exists());
    }

    #[test]
    fn branch_delete_and_worktree_remove_reject_a_patch_only_on_current_nondefault_branch() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        git_cmd(&repo).args(["branch", "-M", "main"]).run().unwrap();
        git_cmd(&repo)
            .args(["update-ref", "refs/remotes/origin/main", "HEAD"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args([
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ])
            .run()
            .unwrap();
        let worktree = add_worktree(&repo, "feature");
        commit_file(&worktree, "feature.txt", "unique patch\n");
        git_cmd(&repo)
            .args(["checkout", "-b", "integration"])
            .run()
            .unwrap();
        commit_file(&repo, "integration.txt", "integration-only advance\n");
        git_cmd(&repo)
            .args(["cherry-pick", "feature"])
            .run()
            .unwrap();

        let remove_error =
            remove_worktree_by_workspace_id(&repo.to_string_lossy(), "feature", true, None, false)
                .unwrap_err();
        assert!(remove_error.contains("unmerged commits"), "{remove_error}");

        remove_worktree_by_workspace_id(&repo.to_string_lossy(), "feature", false, None, false)
            .unwrap();
        let delete_error =
            delete_integrated_local_branch(&repo.to_string_lossy(), "feature").unwrap_err();
        assert!(delete_error.contains("unmerged commits"), "{delete_error}");
        assert!(
            git_cmd(&repo)
                .args(["show-ref", "--verify", "refs/heads/feature"])
                .run()
                .is_ok(),
            "branch must remain after both safety refusals"
        );
    }

    #[test]
    fn unique_patch_still_refuses_non_force_removal() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "unique-patch");
        commit_file(&worktree, "unique.txt", "only on the worktree\n");

        let error = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "unique-patch",
            true,
            None,
            false,
        )
        .unwrap_err();

        assert!(error.contains("unmerged commits"), "{error}");
        assert!(worktree.exists());
    }

    #[test]
    fn non_force_removal_preserves_dirty_work_in_every_commit_state() {
        for (name, advance_main, delete_branch) in [
            ("dirty-in-sync", false, true),
            ("dirty-merged", true, true),
            ("dirty-keep-branch", false, false),
        ] {
            let (_temp, repo, _workspaces) = workspace_fixture();
            let worktree = add_worktree(&repo, name);
            if advance_main {
                commit_file(&repo, "main-only.txt", "advanced\n");
            }
            fs::write(worktree.join("untracked.txt"), "keep me\n").unwrap();
            let error = remove_worktree_by_workspace_id(
                &repo.to_string_lossy(),
                name,
                delete_branch,
                None,
                false,
            )
            .unwrap_err();
            assert!(error.contains("uncommitted changes"), "{name}: {error}");
            assert_eq!(
                fs::read_to_string(worktree.join("untracked.txt")).unwrap(),
                "keep me\n"
            );
        }
    }

    #[test]
    fn non_force_patch_equivalence_preserves_dirty_work() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "dirty-squash");
        commit_file(&worktree, "same.txt", "same patch\n");
        commit_file(&repo, "same.txt", "same patch\n");
        git_cmd(&repo)
            .args(["commit", "--amend", "-m", "squash equivalent"])
            .run()
            .unwrap();
        fs::write(worktree.join("untracked.txt"), "keep me\n").unwrap();
        let error = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "dirty-squash",
            true,
            None,
            false,
        )
        .unwrap_err();
        assert!(error.contains("uncommitted changes"), "{error}");
        assert!(worktree.join("untracked.txt").exists());
    }

    #[test]
    fn archive_that_advances_branch_keeps_its_new_commit() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "late-commit");
        commit_file(&worktree, "same.txt", "same patch\n");
        commit_file(&repo, "same.txt", "same patch\n");
        git_cmd(&repo)
            .args(["commit", "--amend", "-m", "squash equivalent"])
            .run()
            .unwrap();
        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "late-commit",
            true,
            Some("git commit --allow-empty -m late-commit"),
            false,
        )
        .unwrap();
        assert!(
            outcome
                .branch_delete_warning
                .as_deref()
                .is_some_and(|warning| warning.contains("changed")),
            "{:?}",
            outcome.branch_delete_warning
        );
        assert!(
            git_cmd(&repo)
                .args(["show-ref", "--verify", "refs/heads/late-commit"])
                .run()
                .is_ok()
        );
    }

    #[test]
    fn forced_removal_still_compares_the_branch_tip_before_deleting() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "force-late-commit");
        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "force-late-commit",
            true,
            Some("git commit --allow-empty -m late-commit"),
            true,
        )
        .unwrap();
        assert!(!worktree.exists());
        assert!(
            outcome
                .branch_delete_warning
                .as_deref()
                .is_some_and(|warning| warning.contains("changed")),
            "{outcome:?}"
        );
        assert!(
            git_cmd(&repo)
                .args(["show-ref", "--verify", "refs/heads/force-late-commit"])
                .run()
                .is_ok()
        );
    }

    #[test]
    fn non_force_removal_refuses_an_in_progress_git_operation() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "mid-merge");
        let admin = worktree_admin_dir(&worktree.to_string_lossy()).unwrap();
        fs::write(admin.join("MERGE_HEAD"), rev_at(&repo, "HEAD").unwrap()).unwrap();
        let error = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "mid-merge",
            true,
            None,
            false,
        )
        .unwrap_err();
        assert!(error.contains("operation is in progress"), "{error}");
        assert!(worktree.exists());
    }

    #[test]
    fn force_cannot_discard_a_detached_head_commit() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "detached-work");
        git_cmd(&worktree)
            .args(["checkout", "--detach"])
            .run()
            .unwrap();
        commit_file(&worktree, "detached.txt", "only at detached HEAD\n");
        let detached_oid = rev_at(&worktree, "HEAD").unwrap();

        let error = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "detached-work",
            true,
            None,
            true,
        )
        .unwrap_err();
        // A plain detached checkout has no branch-keyed workspace id, so the
        // request fails before the branch-tip comparison can run.
        assert!(error.contains("No workspace found"), "{error}");
        assert!(worktree.exists());
        assert_eq!(rev_at(&worktree, "HEAD").unwrap(), detached_oid);
    }

    // Catches: applying Windows separator rewriting on Unix authorizes a
    // different checkout when a registered directory contains a literal backslash.
    #[cfg(unix)]
    #[test]
    fn orphan_validation_does_not_alias_literal_backslash_to_a_separator() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let parent = repo.parent().unwrap();
        let registered = parent.join(r"literal\checkout");
        git_cmd(&repo)
            .args([
                "worktree",
                "add",
                "--detach",
                &registered.to_string_lossy(),
                "HEAD",
            ])
            .run()
            .unwrap();
        let different = parent.join("literal").join("checkout");
        fs::create_dir_all(&different).unwrap();
        fs::write(different.join("keep.txt"), "unregistered user work\n").unwrap();

        validate_worktree_path(&repo.to_string_lossy(), &registered.to_string_lossy()).unwrap();
        let error = validate_worktree_path(&repo.to_string_lossy(), &different.to_string_lossy())
            .unwrap_err();
        assert!(error.contains("not a known worktree"), "{error}");
        assert_eq!(
            fs::read_to_string(different.join("keep.txt")).unwrap(),
            "unregistered user work\n"
        );
    }

    #[test]
    fn orphan_removal_refuses_a_detached_commit_without_a_durable_ref() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let path = add_worktree(&repo, "orphan-only-head");
        git_cmd(&path).args(["checkout", "--detach"]).run().unwrap();
        commit_file(&path, "detached.txt", "only at detached HEAD\n");
        let oid = rev_at(&path, "HEAD").unwrap();
        let worktree = WorktreeInfo {
            name: "orphan-only-head".into(),
            path: path.clone(),
            branch: None,
            base_repo: repo.clone(),
        };

        validate_worktree_path(&repo.to_string_lossy(), &path.to_string_lossy()).unwrap();
        let error = remove_worktree_internal(&worktree, false).unwrap_err();
        assert!(error.contains("detached"), "{error}");
        assert!(path.exists());
        assert_eq!(rev_at(&path, "HEAD").unwrap(), oid);
    }

    // Catches: worktree changes masking the commit that blocks removal, or a tag
    // being ignored when deciding whether the commit is protected.
    #[test]
    fn orphan_assessment_explains_unreferenced_head_even_with_local_changes() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let path = add_worktree(&repo, "orphan-review-head");
        git_cmd(&path).args(["checkout", "--detach"]).run().unwrap();
        commit_file(&path, "detached.txt", "only at detached HEAD\n");
        let assess = || {
            assess_orphan_worktrees(&repo.to_string_lossy())
                .unwrap()
                .into_iter()
                .find(|row| Path::new(&row.path) == path)
                .unwrap()
        };
        assert!(assess().reason.unwrap().contains("no Git reference"));

        fs::write(path.join("detached.txt"), "unsaved change\n").unwrap();
        let dirty = assess();
        assert!(!dirty.safe);
        let reason = dirty.reason.unwrap();
        assert!(reason.contains("no Git reference"), "{reason}");
        assert!(reason.contains("uncommitted changes"), "{reason}");

        git_cmd(&path).args(["tag", "rescue-head"]).run().unwrap();
        let protected = assess();
        assert!(!protected.safe);
        assert_eq!(protected.reason.as_deref(), Some("uncommitted changes"));
    }

    #[test]
    fn orphan_removal_accepts_a_detached_head_reachable_from_a_ref() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let path = add_worktree(&repo, "orphan-reachable");
        git_cmd(&path).args(["checkout", "--detach"]).run().unwrap();
        let detached_oid = rev_at(&path, "HEAD").unwrap();
        commit_file(&repo, "later.txt", "main moved ahead\n");
        assert_ne!(rev_at(&repo, "HEAD").unwrap(), detached_oid);
        let worktree = WorktreeInfo {
            name: "orphan-reachable".into(),
            path: path.clone(),
            branch: None,
            base_repo: repo.clone(),
        };

        validate_worktree_path(&repo.to_string_lossy(), &path.to_string_lossy()).unwrap();
        remove_worktree_internal(&worktree, false).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn orphan_removal_refuses_an_in_progress_operation() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let path = add_worktree(&repo, "orphan-mid-operation");
        git_cmd(&path).args(["checkout", "--detach"]).run().unwrap();
        let admin = worktree_admin_dir(&path.to_string_lossy()).unwrap();
        fs::write(admin.join("MERGE_HEAD"), rev_at(&repo, "HEAD").unwrap()).unwrap();

        let error =
            validate_worktree_path(&repo.to_string_lossy(), &path.to_string_lossy()).unwrap_err();
        assert!(error.contains("operation"), "{error}");
        let worktree = WorktreeInfo {
            name: "orphan-mid-operation".into(),
            path: path.clone(),
            branch: None,
            base_repo: repo.clone(),
        };
        let error = remove_worktree_internal(&worktree, false).unwrap_err();
        assert!(error.contains("operation"), "{error}");
        assert!(path.exists());
    }

    // Catches: launch validation accepts the main checkout or a directory from another repository.
    #[test]
    fn branch_worktree_validation_rejects_main_foreign_and_unregistered_paths() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "launch-branch");
        let (_foreign_temp, foreign_repo, _) = workspace_fixture();
        let foreign = add_worktree(&foreign_repo, "foreign-launch");
        let unknown = repo.parent().unwrap().join("unregistered");
        fs::create_dir(&unknown).unwrap();
        let validate = |path: &Path| {
            validate_branch_worktree_path(&repo.to_string_lossy(), &path.to_string_lossy())
        };
        validate(&path).unwrap();
        assert!(validate(&repo).unwrap_err().contains("isolated"));
        for path in [&foreign, &unknown] {
            assert!(validate(path).unwrap_err().contains("not a registered"));
        }
        assert!(
            validate(Path::new("relative"))
                .unwrap_err()
                .contains("absolute")
        );
    }

    // Catches: replacing the orphan guard lets workflow launch interrupt an unfinished Git operation.
    #[test]
    fn branch_worktree_validation_rejects_operations_and_detached_orphans() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "launch-operation");
        let admin = worktree_admin_dir(&path.to_string_lossy()).unwrap();
        fs::write(admin.join("MERGE_HEAD"), rev_at(&repo, "HEAD").unwrap()).unwrap();
        let error = validate_branch_worktree_path(&repo.to_string_lossy(), &path.to_string_lossy())
            .unwrap_err();
        assert!(error.contains("operation"), "{error}");
        fs::remove_file(admin.join("MERGE_HEAD")).unwrap();
        git_cmd(&path).args(["checkout", "--detach"]).run().unwrap();
        let error = validate_branch_worktree_path(&repo.to_string_lossy(), &path.to_string_lossy())
            .unwrap_err();
        assert!(error.contains("not a registered"), "{error}");
        assert!(path.exists());
    }

    // Catches: separator normalization authorizes a different directory on Unix.
    #[cfg(unix)]
    #[test]
    fn branch_worktree_validation_preserves_literal_backslash_paths() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let parent = repo.parent().unwrap();
        let registered = parent.join(r"launch\checkout");
        git_cmd(&repo)
            .args([
                "worktree",
                "add",
                "-b",
                "literal-launch",
                &registered.to_string_lossy(),
            ])
            .run()
            .unwrap();
        let other = parent.join("launch").join("checkout");
        fs::create_dir_all(&other).unwrap();
        validate_branch_worktree_path(&repo.to_string_lossy(), &registered.to_string_lossy())
            .unwrap();
        assert!(
            validate_branch_worktree_path(&repo.to_string_lossy(), &other.to_string_lossy())
                .is_err()
        );
    }

    #[test]
    fn orphan_removal_refuses_an_attached_worktree_path() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let path = add_worktree(&repo, "not-an-orphan");

        let error =
            validate_worktree_path(&repo.to_string_lossy(), &path.to_string_lossy()).unwrap_err();
        assert!(error.contains("not detached"), "{error}");
        assert!(path.exists());
    }

    // Catches: scratch checkouts being offered for cleanup merely because HEAD is detached.
    #[test]
    fn temporary_detached_worktrees_are_never_orphan_candidates() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let scratch = tempfile::Builder::new()
            .prefix("orphan-scratch-")
            .tempdir_in(tuic_test_support::test_temp_root())
            .unwrap();
        let path = scratch.path().join("review");
        git_cmd(&repo)
            .args([
                "worktree",
                "add",
                "--detach",
                &path.to_string_lossy(),
                "HEAD",
            ])
            .run()
            .unwrap();
        let worktree = WorktreeInfo {
            name: "review".into(),
            path: path.clone(),
            branch: None,
            base_repo: repo.clone(),
        };
        for state in ["clean", "dirty", "missing"] {
            match state {
                "dirty" => {
                    fs::write(path.join("agent-notes.txt"), "agent is still writing\n").unwrap()
                }
                "missing" => fs::remove_dir_all(&path).unwrap(),
                _ => {}
            }
            assert!(
                detect_orphan_worktrees_blocking(repo.to_string_lossy().into_owned())
                    .unwrap()
                    .is_empty(),
                "{state}: temporary detached checkout must never be offered as an orphan"
            );
            assert!(
                assess_orphan_worktrees(&repo.to_string_lossy())
                    .unwrap()
                    .is_empty(),
                "{state}"
            );
            let error = remove_orphan_worktree_internal(&worktree, None).unwrap_err();
            assert!(error.contains("temporary directory"), "{state}: {error}");
            let error = validate_worktree_path(&repo.to_string_lossy(), &path.to_string_lossy())
                .unwrap_err();
            assert!(error.contains("temporary directory"), "{state}: {error}");
            if state == "dirty" {
                assert_eq!(
                    fs::read_to_string(path.join("agent-notes.txt")).unwrap(),
                    "agent is still writing\n"
                );
            }
            let listed = git_cmd(&repo)
                .args(["worktree", "list", "--porcelain"])
                .run()
                .unwrap();
            assert!(
                listed
                    .stdout
                    .contains(&tuic_core::path_spelling::portable_spelling(
                        &path.to_string_lossy()
                    )),
                "{state}: registration must remain"
            );
        }
    }

    // Catches: string-prefix matching protects permanent siblings and misses temp aliases.
    #[test]
    fn temporary_orphan_roots_match_components_and_resolve_missing_symlink_children() {
        use tuic_core::temp_paths::is_under_temp_roots;
        let fixture = TempDir::new_in(tuic_test_support::test_temp_root()).unwrap();
        let root = fixture.path().join("scratch");
        fs::create_dir(&root).unwrap();
        let roots = vec![root.clone()];
        for (path, expected) in [
            (root.clone(), true),
            (root.join("missing/review"), true),
            (fixture.path().join("scratch-other/review"), false),
            (root.join("../persistent/review"), false),
        ] {
            assert_eq!(
                is_under_temp_roots(&path, &roots),
                expected,
                "{}",
                path.display()
            );
        }
        #[cfg(unix)]
        {
            let alias = fixture.path().join("alias");
            std::os::unix::fs::symlink(&root, &alias).unwrap();
            assert!(is_under_temp_roots(&alias.join("missing/review"), &roots));
            assert!(is_under_temp_roots(&root.join("missing"), &[alias]));
        }
    }

    // Catches: the app's configured temp directory hiding standard OS roots, or a
    // home-relative scratch root returning.
    #[test]
    fn temporary_orphan_roots_are_the_standard_os_locations() {
        use tuic_core::temp_paths::is_temporary_path;
        assert!(is_temporary_path(&std::env::temp_dir().join("review")));
        let system_roots = [
            "/tmp",
            "/private/tmp",
            "/var/folders",
            "/private/var/folders",
        ];
        if cfg!(unix) {
            for root in system_roots {
                assert!(
                    is_temporary_path(&Path::new(root).join("tuic-review/missing")),
                    "{root}"
                );
            }
        }
        // Every root is the OS temp dir, a temp variable or a fixed system
        // root: nothing home-relative (the old `~/Gits/.tmp`) comes back.
        let configured: Vec<PathBuf> = std::iter::once(std::env::temp_dir())
            .chain(
                ["TMPDIR", "TMP", "TEMP"]
                    .into_iter()
                    .filter_map(std::env::var_os)
                    .map(PathBuf::from),
            )
            .collect();
        for root in tuic_core::temp_paths::recognized_temp_roots() {
            assert!(
                configured.contains(&root)
                    || (cfg!(unix) && system_roots.iter().any(|fixed| root == Path::new(fixed))),
                "unexpected temp root {}",
                root.display()
            );
        }
    }

    // Catches: a detached HEAD being mistaken for a deleted active branch.
    #[test]
    fn active_detached_checkout_is_not_an_orphan() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let path = add_worktree(&repo, "active-detached");
        commit_file(&path, "active.txt", "recent branch work\n");
        git_cmd(&path).args(["checkout", "--detach"]).run().unwrap();
        assert_eq!(
            rev_at(&path, "HEAD").unwrap(),
            rev_at(&repo, "active-detached").unwrap()
        );
        assert_eq!(
            detect_orphan_worktrees_blocking(repo.to_string_lossy().into_owned()).unwrap(),
            [] as [std::string::String; 0]
        );
        assert!(path.exists());
        fs::write(path.join("unsaved.txt"), "work in progress\n").unwrap();
        assert_eq!(
            assess_orphan_worktrees(&repo.to_string_lossy()).unwrap(),
            [] as [OrphanCleanupAssessment; 0]
        );
        git_cmd(&repo)
            .args(["branch", "-D", "active-detached"])
            .run()
            .unwrap();
        let orphan = assess_orphan_worktrees(&repo.to_string_lossy()).unwrap();
        assert_eq!(
            orphan.len(),
            1,
            "deleted branch remains an orphan candidate"
        );
        assert!(!orphan[0].safe, "uncommitted work still prevents removal");
    }

    // Catches: equality with the default tip masquerading as positive merge proof.
    #[test]
    fn fresh_branch_without_commits_is_not_integrated() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        // Resolve the actual branch through Git, independent of the host default.
        let main = git_cmd(&repo)
            .args(["symbolic-ref", "--short", "HEAD"])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_string();
        git_cmd(&repo)
            .args([
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                &format!("refs/remotes/origin/{main}"),
            ])
            .run()
            .unwrap();
        let path = add_worktree(&repo, "fresh-active");
        let verdict = branch_integration_with_pr(&repo, "fresh-active", |_, _, _| false).unwrap();
        assert!(!verdict.integrated, "{verdict:?}");
        assert!(verdict.proof.is_none());
        assert!(path.exists());
    }

    // Catches: Keep cannot distinguish unchanged edits from new checkout state.
    #[test]
    fn orphan_assessment_fingerprint_follows_the_checkout_state() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let path = add_worktree(&repo, "orphan-fingerprint");
        git_cmd(&path).args(["checkout", "--detach"]).run().unwrap();
        git_cmd(&repo)
            .args(["branch", "-D", "orphan-fingerprint"])
            .run()
            .unwrap();
        let fingerprint = |repo: &Path| {
            assess_orphan_worktrees(&repo.to_string_lossy())
                .unwrap()
                .into_iter()
                .find(|entry| entry.path.ends_with("orphan-fingerprint"))
                .expect("the orphan is listed")
        };

        let clean = fingerprint(&repo);
        assert!(clean.safe, "{clean:?}");
        fs::write(path.join("note.txt"), "one\n").unwrap();
        let dirty = fingerprint(&repo);
        assert!(!dirty.safe, "{dirty:?}");
        assert_eq!(
            dirty,
            fingerprint(&repo),
            "unchanged edits keep the fingerprint"
        );
        fs::write(path.join("second.txt"), "x\n").unwrap();
        let grown = fingerprint(&repo);

        assert!(clean.dirty_fingerprint.is_some());
        assert_ne!(clean.dirty_fingerprint, dirty.dirty_fingerprint);
        assert_ne!(dirty.dirty_fingerprint, grown.dirty_fingerprint);
    }

    /// The directory was moved away but git still lists the worktree. Spawning
    /// git in the missing cwd used to surface as "Failed to spawn git".
    #[test]
    fn orphan_whose_directory_is_gone_requires_explicit_removal_to_drop_entry() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let path = add_worktree(&repo, "orphan-moved-away");
        git_cmd(&path).args(["checkout", "--detach"]).run().unwrap();
        git_cmd(&repo)
            .args(["branch", "-D", "orphan-moved-away"])
            .run()
            .unwrap();
        fs::remove_dir_all(&path).unwrap();

        let assessments = assess_orphan_worktrees(&repo.to_string_lossy()).unwrap();

        assert!(
            !assessments
                .iter()
                .any(|entry| entry.path.ends_with("orphan-moved-away")),
            "unavailable registrations must stay out of automatic cleanup"
        );
        let reason =
            orphan_cleanup_safety(&repo.to_string_lossy(), &path.to_string_lossy()).unwrap_err();
        assert!(reason.contains("git worktree repair"), "{reason}");
        assert!(!reason.contains("spawn"), "{reason}");

        let worktree = WorktreeInfo {
            name: "orphan-moved-away".into(),
            path: path.clone(),
            branch: None,
            base_repo: repo.clone(),
        };
        remove_orphan_worktree_internal(&worktree, None).unwrap();
        let listed = git_cmd(&repo)
            .args(["worktree", "list", "--porcelain"])
            .run()
            .unwrap()
            .stdout;
        assert!(!listed.contains("orphan-moved-away"), "{listed}");
    }

    #[tokio::test]
    async fn queued_warm_cannot_recreate_a_removed_worktree() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "cancelled-warm");
        let token = begin_warm(&path);
        let worktree = WorktreeInfo {
            name: "cancelled-warm".into(),
            path: path.clone(),
            branch: Some("cancelled-warm".into()),
            base_repo: repo.clone(),
        };
        remove_worktree_internal(&worktree, false).unwrap();
        let task = spawn_background_warm(repo, path.clone(), token, |_, destination| {
            fs::create_dir_all(destination).unwrap();
            crate::cow::WarmingReport::default()
        });
        task.await.unwrap();
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn archive_waits_for_active_warm_and_cancels_queued_warm() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "archive-warm");
        let token = begin_warm(&path);
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let active = spawn_background_warm(repo.clone(), path.clone(), token, move |_, dest| {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            fs::create_dir_all(dest.join("warm-cache")).unwrap();
            crate::cow::WarmingReport::default()
        });
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        let repo_for_archive = repo.clone();
        let archive = tokio::task::spawn_blocking(move || {
            archive_worktree(&repo_for_archive, "archive-warm", None)
        });
        // Before the guard, archive completes while the copy is held and the
        // copy later recreates the old checkout path. With the guard it waits.
        for _ in 0..100 {
            if archive.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        release_tx.send(()).unwrap();
        active.await.unwrap();
        let archived = archive.await.unwrap().unwrap();
        assert!(!path.exists(), "warm recreated {}", path.display());
        assert!(Path::new(&archived).join("warm-cache").exists());
        assert!(!warm_token_is_current(&path, token));
    }

    #[test]
    fn a_unique_merge_resolution_is_not_hidden_by_git_cherry() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        commit_file(&repo, "base.txt", "base\n");
        let worktree = add_worktree(&repo, "merge-resolution");
        commit_file(&repo, "advance.txt", "advance\n");
        let default_branch = get_remote_default_branch(&repo.to_string_lossy()).unwrap();
        git_cmd(&worktree)
            .args(["merge", "--no-ff", &default_branch, "-m", "merge upstream"])
            .run()
            .unwrap();
        fs::write(worktree.join("resolution.txt"), "only in the merge\n").unwrap();
        git_cmd(&worktree)
            .args(["add", "resolution.txt"])
            .run()
            .unwrap();
        git_cmd(&worktree)
            .args(["commit", "--amend", "--no-edit"])
            .run()
            .unwrap();
        let cherry = git_cmd(&repo)
            .args(["cherry", &default_branch, "merge-resolution"])
            .run()
            .unwrap();
        assert!(cherry.stdout.trim().is_empty(), "{}", cherry.stdout);

        let error = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "merge-resolution",
            true,
            None,
            false,
        )
        .unwrap_err();

        assert!(error.contains("unmerged commits"), "{error}");
        assert!(worktree.exists());
    }

    #[test]
    fn removing_a_worktree_clears_its_warm_state() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "warm-removal");
        let old_token = begin_warm(&worktree);
        assert_eq!(warm_status(&worktree)["status"], "pending");
        let listed = get_worktree_paths(repo.to_string_lossy().into_owned()).unwrap();
        assert_eq!(
            listed["warm-removal"].warm_artifacts.as_ref().unwrap()["status"],
            "pending"
        );

        remove_worktree_by_workspace_id(&repo.to_string_lossy(), "warm-removal", true, None, false)
            .unwrap();

        assert!(!WARM_STATES.contains_key(&warm_key(&worktree)));
        assert_eq!(warm_status(&worktree)["status"], "done");
        let new_token = begin_warm(&worktree);
        finish_warm(
            &worktree,
            old_token,
            serde_json::json!({"status": "failed"}),
        );
        assert_eq!(warm_status(&worktree)["status"], "pending");
        finish_warm(&worktree, new_token, serde_json::json!({"status": "done"}));
        clear_warm(&worktree);
    }

    #[test]
    fn warm_states_remain_isolated_between_workspace_paths() {
        let temp = TempDir::new().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        let first_token = begin_warm(&first);
        let second_token = begin_warm(&second);

        finish_warm(&first, first_token, serde_json::json!({"status": "done"}));
        assert_eq!(warm_status(&first)["status"], "done");
        assert_eq!(warm_status(&second)["status"], "pending");

        finish_warm(
            &second,
            second_token,
            serde_json::json!({"status": "failed", "reason": "copy failed"}),
        );
        assert_eq!(warm_status(&first)["status"], "done");
        assert_eq!(warm_status(&second)["status"], "failed");
        clear_warm(&first);
        clear_warm(&second);
    }

    #[cfg(unix)]
    #[test]
    fn removal_clears_pending_warm_even_when_leftover_path_cleanup_fails() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "warm-cleanup-failure");
        let token = begin_warm(&path);
        assert_eq!(warm_status(&path)["status"], "pending");

        // Git has already unregistered the checkout. A protected directory at
        // the old path makes recursive cleanup fail, but the pending state
        // must still be removed before a later checkout can inherit it.
        git_cmd(&repo)
            .args(["worktree", "remove", &path.to_string_lossy()])
            .run()
            .unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("protected"), "x").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o500)).unwrap();
        let worktree = WorktreeInfo {
            name: "warm-cleanup-failure".into(),
            path: path.clone(),
            branch: Some("warm-cleanup-failure".into()),
            base_repo: repo,
        };
        let error = remove_worktree_internal(&worktree, true).unwrap_err();
        assert!(!warm_token_is_current(&path, token), "{error}");
        assert!(
            error.contains(&path.to_string_lossy().to_string()),
            "{error}"
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn unknown_directory_is_not_removed_without_a_warm_token() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let path = workspaces.join("unrelated-directory");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("keep.txt"), "unrelated\n").unwrap();
        let worktree = WorktreeInfo {
            name: "unrelated-directory".into(),
            path: path.clone(),
            branch: None,
            base_repo: repo,
        };

        assert!(remove_worktree_internal(&worktree, true).is_err());
        assert_eq!(
            fs::read_to_string(path.join("keep.txt")).unwrap(),
            "unrelated\n"
        );
    }

    /// Dirtiness is orthogonal to the commit verdict, and that is exactly why
    /// the verdict must never be read as "nothing would be lost": the removal
    /// discards these files, and no commit check can see them.
    #[test]
    fn uncommitted_files_make_removal_unsafe_whatever_the_commit_verdict_says() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "dirty-and-in-sync");
        fs::write(worktree.join("untracked.txt"), "not committed\n").expect("untracked file");
        fs::write(worktree.join("README.md"), "edited\n").expect("modified file");

        let status = inspect_workspace_lifecycle(&repo, "dirty-and-in-sync");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::InSync);
        // The count, not a flag: both files are lost by a removal, and one
        // tracked edit plus one untracked file must read as two.
        assert_eq!(status.dirty_files, Some(2));
        assert_eq!(status.removal_safety, WorkspaceRemovalSafety::RequiresForce);
    }

    #[test]
    fn an_unresolvable_workspace_reports_unknown_with_the_reason() {
        let (_temp, repo, _workspaces) = workspace_fixture();

        let status = inspect_workspace_lifecycle(&repo, "never-created");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Unknown);
        assert_eq!(status.dirty_files, None);
        assert_eq!(status.removal_safety, WorkspaceRemovalSafety::Unknown);
        assert!(
            status
                .error
                .as_deref()
                .is_some_and(|e| e.contains("never-created")),
            "the reason must name the workspace: {:?}",
            status.error
        );
    }

    #[test]
    fn resolving_a_workspace_preserves_git_failure() {
        let temp = TempDir::new().unwrap();
        fs::write(temp.path().join(".git"), "gitdir: missing-git-dir\n").unwrap();
        let error = resolve_any_workspace(temp.path(), "missing").unwrap_err();
        assert!(error.contains("git worktree list failed"), "{error}");
        assert!(!error.contains("No workspace found"), "{error}");
    }

    // Catches: sibling fixtures reuse origin.git and reject independent branch tips.
    #[test]
    fn add_origin_isolates_sibling_repositories_2549() {
        let root = TempDir::new_in(tuic_test_support::test_temp_root()).unwrap();
        let mut origins: Vec<(PathBuf, String, String)> = Vec::new();
        let mut repositories = Vec::new();
        for index in 0..3 {
            let repo =
                crate::test_fixtures::setup_test_repo_at(TempDir::new_in(root.path()).unwrap());
            commit_file(repo.path(), "distinct.txt", &format!("fixture {index}\n"));
            let branch = base_branch_of(repo.path());
            let tip = rev_at(repo.path(), "HEAD").unwrap();
            let origin = add_origin(repo.path());
            assert!(origin.starts_with(root.path()));
            for (previous_origin, previous_branch, previous_tip) in &origins {
                assert_eq!(
                    rev_at(previous_origin, previous_branch).unwrap(),
                    *previous_tip,
                    "a sibling fixture changed an existing origin"
                );
            }
            assert_eq!(rev_at(&origin, &branch).unwrap(), tip);
            origins.push((origin, branch, tip));
            // Retain both repositories and origins until every sibling has pushed.
            repositories.push(repo);
        }
    }

    /// A bare origin holding the repo's default branch, fetched so
    /// `origin/<default>` exists locally.
    fn add_origin(repo: &Path) -> PathBuf {
        // Direct-temp repositories share a parent. Keep the remote inside this
        // fixture's Git directory so independent fixtures cannot reuse its refs.
        let origin = repo.join(".git").join("test-origin.git");
        git_cmd(repo.parent().unwrap())
            .args(["init", "--bare", &origin.to_string_lossy()])
            .run()
            .unwrap();
        git_cmd(repo)
            .args(["remote", "add", "origin", &origin.to_string_lossy()])
            .run()
            .unwrap();
        git_cmd(repo)
            .args(["push", "origin", &base_branch_of(repo)])
            .run()
            .unwrap();
        git_cmd(repo).args(["fetch", "origin"]).run().unwrap();
        origin
    }

    #[cfg(windows)]
    fn failed_cleanup_fetch_probe(repo: &Path, tip: &str) -> Vec<String> {
        let Some((path, worktree)) = SHELL_SCRIPT_CONTEXT.with(|context| context.borrow().clone())
        else {
            return vec!["cleanup PATH was not captured; differential probe skipped".into()];
        };
        let git = std::env::split_paths(&path)
            .map(|dir| dir.join("git.exe"))
            .find(|git| git.is_file())
            .unwrap_or_else(|| PathBuf::from("git"));
        if let Ok(destination) = std::env::var("TUIC_WINDOWS_GIT_PROBE_PATH") {
            std::fs::write(
                destination,
                serde_json::to_vec(&path.to_string_lossy()).unwrap(),
            )
            .unwrap();
        }
        let mut diagnostics = vec![format!("same cleanup PATH={path:?}; direct git={git:?}")];
        for mode in ["direct", "shell", "launcher", "no-optional-locks"] {
            let shell = mode == "shell";
            // Give both probes the same stale ref. The original failure is
            // already latched, so these fixture-only writes cannot hide it.
            let reset = git_cmd(repo)
                .timeout(Duration::from_secs(10))
                .args(["update-ref", "refs/remotes/origin/integration", tip])
                .run();
            diagnostics.push(format!("shell={shell}; reset stale proof={reset:?}"));
            if reset.is_err() {
                continue;
            }
            let mut command = if shell {
                let mut command = tuic_ipc::process::background_command("cmd");
                command.args(["/C", "git fetch --prune origin"]);
                command
            } else {
                let program = if mode == "launcher" {
                    PathBuf::from(tuic_core::cli::resolve_cli("git.exe"))
                } else {
                    git.clone()
                };
                let mut command = tuic_ipc::process::background_command(program);
                if mode == "no-optional-locks" {
                    command.arg("--no-optional-locks");
                }
                command.args(["fetch", "--prune", "origin"]);
                command
            };
            command.current_dir(&worktree).env("PATH", &path);
            let invocation = format!(
                "argv={:?} {:?}; cwd={:?}",
                command.get_program(),
                command.get_args().collect::<Vec<_>>(),
                command.get_current_dir()
            );
            diagnostics.push(
                match crate::git_cli::output_with_deadline(&mut command, Duration::from_secs(10)) {
                    Ok(output) => format!(
                        "{invocation}; exit_code={:?}; status={:?}; stdout={:?}; stderr={:?}",
                        output.status.code(),
                        output.status,
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    ),
                    Err(error) => format!("{invocation}; execution error={error:?}"),
                },
            );
        }
        diagnostics
    }

    // Catches: cleanup fetch prunes the sole remote proof, but deletion still drops local work.
    #[test]
    fn removal_keeps_local_branch_when_cleanup_prunes_its_remote_proof() {
        #[cfg(windows)]
        {
            // Catches: choosing another installation, or rewriting a custom Git path.
            let selected = tempfile::tempdir().unwrap();
            let launcher = selected.path().join("cmd").join("git.exe");
            for runtime in ["ucrt64", "mingw64"] {
                let internal = selected.path().join(runtime).join("bin").join("git.exe");
                let internal = internal.to_string_lossy().into_owned();
                if !launcher.exists() {
                    assert_eq!(windows_git_launcher(internal.clone()), internal);
                    fs::create_dir_all(launcher.parent().unwrap()).unwrap();
                    fs::write(&launcher, b"not executed").unwrap();
                }
                assert_eq!(windows_git_launcher(internal), launcher.to_string_lossy());
            }
            let custom = selected
                .path()
                .join("custom")
                .join("git.exe")
                .to_string_lossy()
                .into_owned();
            assert_eq!(windows_git_launcher(custom.clone()), custom);
        }
        SHELL_SCRIPT_DIAGNOSTICS.with(|diagnostics| diagnostics.borrow_mut().clear());
        let (_temp, repo, _) = workspace_fixture();
        let origin = add_origin(&repo);
        let worktree = add_worktree(&repo, "pruned-proof");
        commit_file(&worktree, "unique.txt", "preserve this commit\n");
        git_cmd(&worktree)
            .args(["push", "origin", "HEAD:integration"])
            .run()
            .unwrap();
        let tip = rev_at(&repo, "refs/heads/pruned-proof").unwrap();
        // Another checkout deleted the remote branch; the local tracking ref is still stale.
        git_cmd(&origin)
            .args(["update-ref", "-d", "refs/heads/integration"])
            .run()
            .unwrap();
        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "pruned-proof",
            true,
            Some("git fetch --prune origin"),
            false,
        );
        let proof_was_pruned = rev_at(&repo, "refs/remotes/origin/integration").is_err();
        #[cfg(windows)]
        let differential = (!proof_was_pruned).then(|| failed_cleanup_fetch_probe(&repo, &tip));
        #[cfg(not(windows))]
        let differential: Option<Vec<String>> = None;
        assert!(
            proof_was_pruned,
            "tracking ref survived cleanup; outcome={outcome:?}; hook diagnostics={:?}; differential={differential:?}",
            SHELL_SCRIPT_DIAGNOSTICS.with(|diagnostics| diagnostics.borrow().clone())
        );
        assert_eq!(
            rev_at(&repo, "refs/heads/pruned-proof").ok(),
            Some(tip),
            "cleanup removed the remote proof: local work must survive; outcome={outcome:?}"
        );
        let outcome = outcome.unwrap();
        assert!(outcome.branch_delete_warning.is_some());
        assert!(!worktree.exists());
    }

    // Catches: fetch replaces the sole proof after recheck but before local ref deletion commits.
    #[test]
    #[cfg(unix)]
    fn removal_keeps_local_branch_when_fetch_replaces_proof_during_ref_deletion() {
        use std::os::unix::fs::PermissionsExt;

        let (_temp, repo, worktree) = remote_contained_fixture();
        let tip = rev_at(&repo, "refs/heads/remote-contained").unwrap();
        let base = rev_at(&repo, &base_branch_of(&repo)).unwrap();
        let origin = git_cmd(&repo)
            .args(["remote", "get-url", "origin"])
            .run()
            .unwrap();
        git_cmd(Path::new(origin.stdout.trim()))
            .args(["update-ref", "refs/heads/integration", &base])
            .run()
            .unwrap();
        // Git invokes this after locking the deletion ref, before committing it.
        // Run a real fetch here to deterministically order the concurrent writer.
        let hook = repo.join(".git/hooks/reference-transaction");
        fs::write(
            &hook,
            "#!/bin/sh\n[ \"$1\" = prepared ] || exit 0\nwhile read -r old new ref; do\n  if [ \"$ref\" = refs/heads/remote-contained ]; then\n    git fetch --force origin >/dev/null 2>&1 || exit 1\n  fi\ndone\n",
        )
        .unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();

        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "remote-contained",
            true,
            None,
            false,
        );
        assert_eq!(
            rev_at(&repo, "refs/heads/remote-contained").ok(),
            Some(tip),
            "fetch attempted to replace the sole proof: local work must survive; outcome={outcome:?}"
        );
        assert!(outcome.unwrap().branch_delete_warning.is_some());
        assert!(!worktree.exists());
    }

    fn remote_contained_fixture() -> (TempDir, PathBuf, PathBuf) {
        let (temp, repo, _workspaces) = workspace_fixture();
        add_origin(&repo);
        let worktree = add_worktree(&repo, "remote-contained");
        commit_file(&worktree, "feature.txt", "saved remotely\n");
        git_cmd(&worktree)
            .args(["push", "origin", "HEAD:integration"])
            .run()
            .unwrap();
        git_cmd(&repo).args(["fetch", "origin"]).run().unwrap();
        (temp, repo, worktree)
    }

    // Catches: lifecycle and sidebar refusing commits saved under another remote branch.
    #[test]
    fn remote_contained_without_upstream_has_one_verdict() {
        let (_temp, repo, _) = remote_contained_fixture();
        let status = inspect_workspace_lifecycle(&repo, "remote-contained");
        assert_eq!(status.commit_status, WorkspaceCommitStatus::PushedUnmerged);
        let query = branch_integration_with_pr(&repo, "remote-contained", |_, _, _| false).unwrap();
        assert_eq!(query.commit_status, status.commit_status);
        assert_eq!(
            query.proof.as_deref(),
            Some("refs/remotes/origin/integration")
        );
        let workspace = resolve_removable_workspace(&repo, "remote-contained").unwrap();
        let monitoring = inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(monitoring.commit_status, status.commit_status);
    }

    // Catches: removal refusing safe work instead of naming its containing ref.
    #[test]
    fn remote_contained_without_upstream_removes_with_proof() {
        let (_temp, repo, worktree) = remote_contained_fixture();
        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "remote-contained",
            true,
            None,
            false,
        )
        .unwrap();
        assert_eq!(outcome.removal_rule, "refs/remotes/origin/integration");
        assert!(!worktree.exists());
        assert!(rev_at(&repo, "refs/heads/remote-contained").is_err());
        assert!(rev_at(&repo, "refs/remotes/origin/integration").is_ok());
    }

    // Catches: containment being restricted to origin or requiring an exact tip match.
    #[test]
    fn remote_contained_by_non_origin_descendant_is_safe() {
        let (_temp, repo, worktree) = remote_contained_fixture();
        git_cmd(&repo)
            .args(["remote", "rename", "origin", "backup"])
            .run()
            .unwrap();
        commit_file(&worktree, "later.txt", "later remote work\n");
        git_cmd(&worktree)
            .args(["push", "backup", "HEAD:integration"])
            .run()
            .unwrap();
        git_cmd(&worktree)
            .args(["reset", "--hard", "HEAD~1"])
            .run()
            .unwrap();
        let query = branch_integration_with_pr(&repo, "remote-contained", |_, _, _| false).unwrap();
        assert_eq!(query.commit_status, WorkspaceCommitStatus::PushedUnmerged);
        assert_eq!(
            query.proof.as_deref(),
            Some("refs/remotes/backup/integration")
        );
    }

    // Catches: a fetch leaving the sidebar's cached unmerged verdict stale.
    #[test]
    fn remote_contained_fetch_invalidates_monitoring_key() {
        let (_temp, repo, _) = remote_contained_fixture();
        git_cmd(&repo)
            .args(["update-ref", "-d", "refs/remotes/origin/integration"])
            .run()
            .unwrap();
        let workspace = resolve_removable_workspace(&repo, "remote-contained").unwrap();
        let before = inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(before.commit_status, WorkspaceCommitStatus::Unmerged);
        git_cmd(&repo).args(["fetch", "origin"]).run().unwrap();
        let after = inspect_workspace_monitoring_with_pr(&repo, &workspace, |_, _, _| false);
        assert_eq!(after.commit_status, WorkspaceCommitStatus::PushedUnmerged);
        assert_eq!(
            after.merge_proof.as_deref(),
            Some("refs/remotes/origin/integration")
        );
    }

    /// Local main is stale (10 behind origin/main in the field); the branch
    /// was merged upstream. Comparing only the local default branch called it
    /// unmerged and refused removal.
    #[test]
    fn branch_merged_into_upstream_default_while_local_default_is_stale_is_merged() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_origin(&repo);
        let worktree = add_worktree(&repo, "landed-upstream");
        commit_file(&worktree, "feature.txt", "landed work\n");
        let main = base_branch_of(&repo);
        git_cmd(&worktree)
            .args(["push", "origin", &format!("landed-upstream:{main}")])
            .run()
            .unwrap();
        git_cmd(&repo).args(["fetch", "origin"]).run().unwrap();

        let status = inspect_workspace_lifecycle(&repo, "landed-upstream");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "landed-upstream",
            true,
            None,
            false,
        )
        .unwrap();
        assert_eq!(outcome.removal_rule, "ancestry");
        assert!(!worktree.exists());
    }

    // Catches: a non-origin tracking upstream being lost when local main is stale.
    #[test]
    fn branch_merged_into_non_origin_tracking_default_is_removable() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_origin(&repo);
        git_cmd(&repo)
            .args(["remote", "rename", "origin", "upstream"])
            .run()
            .unwrap();
        let main = base_branch_of(&repo);
        git_cmd(&repo)
            .args(["config", &format!("branch.{main}.remote"), "upstream"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args([
                "config",
                &format!("branch.{main}.merge"),
                &format!("refs/heads/{main}"),
            ])
            .run()
            .unwrap();
        let worktree = add_worktree(&repo, "landed-non-origin");
        commit_file(&worktree, "feature.txt", "landed work\n");
        let main = base_branch_of(&repo);
        git_cmd(&worktree)
            .args(["push", "upstream", &format!("landed-non-origin:{main}")])
            .run()
            .unwrap();
        git_cmd(&repo).args(["fetch", "upstream"]).run().unwrap();

        let status = inspect_workspace_lifecycle(&repo, "landed-non-origin");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "landed-non-origin",
            true,
            None,
            false,
        )
        .unwrap();
        assert_eq!(outcome.removal_rule, "ancestry");
        assert!(!worktree.exists());
    }

    /// Every commit is on origin/<branch>: deleting the local ref loses
    /// nothing, so removal must not be refused as data loss.
    #[test]
    fn branch_fully_pushed_to_its_own_remote_is_pushed_unmerged_and_removable() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_origin(&repo);
        let worktree = add_worktree(&repo, "pushed-only");
        commit_file(&worktree, "feature.txt", "pushed work\n");
        git_cmd(&worktree)
            .args(["push", "origin", "pushed-only"])
            .run()
            .unwrap();
        git_cmd(&repo).args(["fetch", "origin"]).run().unwrap();

        let status = inspect_workspace_lifecycle(&repo, "pushed-only");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::PushedUnmerged);
        let outcome = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "pushed-only",
            true,
            None,
            false,
        )
        .unwrap();
        assert_eq!(outcome.removal_rule, "refs/remotes/origin/pushed-only");
        assert!(!worktree.exists());
        let remaining = git_cmd(&repo)
            .args(["branch", "--list", "pushed-only"])
            .run()
            .unwrap()
            .stdout;
        assert!(remaining.trim().is_empty(), "{remaining}");
        git_cmd(&repo)
            .args(["cat-file", "-e", "refs/remotes/origin/pushed-only"])
            .run()
            .expect("the pushed commits stay reachable");
    }

    #[test]
    fn branch_with_a_commit_missing_from_its_remote_stays_unmerged_and_refused() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_origin(&repo);
        let worktree = add_worktree(&repo, "half-pushed");
        commit_file(&worktree, "one.txt", "pushed\n");
        git_cmd(&worktree)
            .args(["push", "origin", "half-pushed"])
            .run()
            .unwrap();
        git_cmd(&repo).args(["fetch", "origin"]).run().unwrap();
        commit_file(&worktree, "two.txt", "local only\n");

        let status = inspect_workspace_lifecycle(&repo, "half-pushed");
        assert_eq!(status.commit_status, WorkspaceCommitStatus::Unmerged);

        let error = remove_worktree_by_workspace_id(
            &repo.to_string_lossy(),
            "half-pushed",
            true,
            None,
            false,
        )
        .unwrap_err();
        assert!(error.contains("unmerged"), "{error}");
        assert!(worktree.exists());
    }

    #[test]
    fn unmerged_refusal_names_every_base_it_compared() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        add_origin(&repo);
        let worktree = add_worktree(&repo, "unshared");
        commit_file(&worktree, "feature.txt", "local only\n");
        let main = base_branch_of(&repo);

        let error =
            remove_worktree_by_workspace_id(&repo.to_string_lossy(), "unshared", true, None, false)
                .unwrap_err();

        assert!(error.contains(&format!("origin/{main}")), "{error}");
        assert!(error.contains(&format!("and {main}")), "{error}");
    }

    /// The serialized spellings are the contract the sidebar's label table
    /// reads; renaming a variant silently turns a badge into dead code.
    #[test]
    fn commit_status_serializes_as_the_frontend_spells_it() {
        let spellings = [
            (WorkspaceCommitStatus::Unmerged, "unmerged"),
            (WorkspaceCommitStatus::UnrelatedHistory, "unrelated_history"),
            (WorkspaceCommitStatus::PushedUnmerged, "pushed_unmerged"),
            (WorkspaceCommitStatus::InSync, "in_sync"),
            (WorkspaceCommitStatus::Merged, "merged"),
            (WorkspaceCommitStatus::Unknown, "unknown"),
        ];
        for (status, expected) in spellings {
            assert_eq!(serde_json::to_value(status).expect("serialize"), expected);
        }
    }

    fn pr_pages(number: u64, branch: &str, head: &str) -> serde_json::Value {
        serde_json::json!([{"data": {"repository": {"pullRequests": {"nodes": [{
            "number": number,
            "state": "MERGED",
            "headRefName": branch,
            "headRefOid": head
        }]}}}}])
    }

    #[test]
    fn a_pr_proof_accepts_only_a_full_length_head_sha() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let tip = rev_at(&repo, "HEAD").unwrap();

        assert!(merged_pr_proof_from_pages(
            &repo,
            "feature",
            &tip,
            &pr_pages(7, "feature", &tip)
        ));
        // An abbreviation resolves to the same commit but is not what the API
        // records; it must never count as the recorded head.
        assert!(!merged_pr_proof_from_pages(
            &repo,
            "feature",
            &tip,
            &pr_pages(7, "feature", &tip[..12])
        ));
    }

    #[test]
    fn a_pr_proof_needs_a_positive_pr_number() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let tip = rev_at(&repo, "HEAD").unwrap();

        assert!(!merged_pr_proof_from_pages(
            &repo,
            "feature",
            &tip,
            &pr_pages(0, "feature", &tip)
        ));
    }

    #[test]
    fn a_branch_created_from_the_default_branch_by_name_is_in_sync() {
        let (_temp, repo, workspaces) = workspace_fixture();
        let default_branch = base_branch_of(&repo);
        fs::create_dir_all(&workspaces).unwrap();
        for (name, start) in [
            ("from-short-name", default_branch.clone()),
            ("from-full-ref", format!("refs/heads/{default_branch}")),
        ] {
            let path = workspaces.join(name);
            git_cmd(&repo)
                .args([
                    "worktree",
                    "add",
                    "-b",
                    name,
                    &path.to_string_lossy(),
                    &start,
                ])
                .run()
                .unwrap();

            let status = inspect_workspace_lifecycle(&repo, name);

            assert_eq!(
                status.commit_status,
                WorkspaceCommitStatus::InSync,
                "{name}"
            );
        }
    }

    #[test]
    fn a_pull_of_another_branch_by_name_is_not_following_the_default() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let source = add_worktree(&repo, "pull-source");
        commit_file(&source, "feature.txt", "source work\n");
        let puller = add_worktree(&repo, "puller");
        git_cmd(&puller)
            .args(["pull", "--ff-only", &repo.to_string_lossy(), "pull-source"])
            .run()
            .unwrap();
        git_cmd(&repo)
            .args(["merge", "--ff-only", "pull-source"])
            .run()
            .unwrap();

        let status = inspect_workspace_lifecycle(&repo, "puller");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
    }

    #[test]
    fn a_rebase_entry_naming_another_branch_is_not_following_the_default() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let worktree = add_worktree(&repo, "rebased-elsewhere");
        commit_file(&worktree, "own.txt", "own work\n");
        git_cmd(&repo)
            .args(["merge", "--ff-only", "rebased-elsewhere"])
            .run()
            .unwrap();
        let tip = rev_at(&worktree, "HEAD").unwrap();
        let log = git_cmd(&repo)
            .args(["rev-parse", "--git-common-dir"])
            .run()
            .unwrap()
            .stdout;
        let log = repo
            .join(log.trim())
            .join("logs/refs/heads/rebased-elsewhere");
        let mut entries = fs::read_to_string(&log).unwrap();
        entries.push_str(&format!(
            "{tip} {tip} Test <test@test.com> 0 +0000\trebase (finish): refs/heads/another-branch onto {tip}\n"
        ));
        fs::write(&log, entries).unwrap();

        let status = inspect_workspace_lifecycle(&repo, "rebased-elsewhere");

        assert_eq!(status.commit_status, WorkspaceCommitStatus::Merged);
    }

    #[test]
    fn a_bare_pull_follows_the_default_only_when_the_default_is_its_upstream() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let default_branch = base_branch_of(&repo);
        let source = add_worktree(&repo, "pull-source");
        let from_default = add_worktree(&repo, "pulls-default");
        let from_other = add_worktree(&repo, "pulls-other");
        commit_file(&source, "feature.txt", "source work\n");
        git_cmd(&repo)
            .args(["merge", "--ff-only", "pull-source"])
            .run()
            .unwrap();
        for (worktree, name, upstream) in [
            (&from_default, "pulls-default", default_branch.as_str()),
            (&from_other, "pulls-other", "pull-source"),
        ] {
            git_cmd(&repo)
                .args(["config", &format!("branch.{name}.remote"), "."])
                .run()
                .unwrap();
            git_cmd(&repo)
                .args([
                    "config",
                    &format!("branch.{name}.merge"),
                    &format!("refs/heads/{upstream}"),
                ])
                .run()
                .unwrap();
            git_cmd(worktree)
                .args(["-c", "pull.rebase=false", "pull"])
                .run()
                .unwrap();
        }

        assert_eq!(
            inspect_workspace_lifecycle(&repo, "pulls-default").commit_status,
            WorkspaceCommitStatus::InSync
        );
        assert_eq!(
            inspect_workspace_lifecycle(&repo, "pulls-other").commit_status,
            WorkspaceCommitStatus::Merged
        );
    }

    #[test]
    fn a_forced_removal_discards_a_dirty_registered_worktree() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "dirty-forced");
        fs::write(path.join("scratch.txt"), "unsaved\n").unwrap();

        remove_worktree_by_workspace_id(&repo.to_string_lossy(), "dirty-forced", false, None, true)
            .unwrap();

        assert!(!path.exists());
    }

    #[test]
    fn a_removal_checks_the_confirmed_fingerprint_against_the_live_state() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "fingerprinted");
        fs::write(path.join("scratch.txt"), "unsaved\n").unwrap();
        let info = WorktreeInfo {
            name: "fingerprinted".into(),
            path: path.clone(),
            branch: Some("fingerprinted".into()),
            base_repo: repo.clone(),
        };
        let fingerprint = dirty_fingerprint_at(&path).unwrap().0;

        let error = remove_worktree_internal_with_lock(&info, true, false, Some("stale"), None)
            .unwrap_err();
        assert!(
            error.contains("state changed since confirmation"),
            "{error}"
        );
        assert!(path.exists());

        remove_worktree_internal_with_lock(&info, true, false, Some(&fingerprint), None).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_forced_id_removal_needs_the_confirmed_fingerprint_to_match() {
        let (_temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "confirmed");
        fs::write(path.join("scratch.txt"), "unsaved\n").unwrap();
        let fingerprint = inspect_workspace_lifecycle(&repo, "confirmed")
            .dirty_fingerprint
            .unwrap();

        let error = remove_worktree_by_workspace_id_with_confirmation(
            &repo.to_string_lossy(),
            "confirmed",
            false,
            None,
            true,
            false,
            Some("stale"),
        )
        .unwrap_err();
        assert!(
            error.contains("state changed since confirmation"),
            "{error}"
        );
        assert!(path.exists());

        remove_worktree_by_workspace_id_with_confirmation(
            &repo.to_string_lossy(),
            "confirmed",
            false,
            None,
            true,
            false,
            Some(&fingerprint),
        )
        .unwrap();
        assert!(!path.exists());
    }

    /// Runs `remove` with `blocked` made read-only, restoring it afterwards.
    /// `None` when the permission cannot be withheld (running as root).
    #[cfg(unix)]
    fn removal_with_blocked_dir(blocked: &Path, info: &WorktreeInfo) -> Option<Result<(), String>> {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(blocked, fs::Permissions::from_mode(0o555)).unwrap();
        let writable = fs::write(blocked.join("probe"), "").is_ok();
        let result = remove_worktree_internal(info, true);
        fs::set_permissions(blocked, fs::Permissions::from_mode(0o755)).unwrap();
        (!writable).then_some(result)
    }

    #[cfg(unix)]
    #[test]
    fn a_failure_after_git_dropped_the_registration_finishes_the_cleanup_attempt() {
        let (temp, repo, _workspaces) = workspace_fixture();
        let path = add_worktree(&repo, "parent-readonly");
        let info = WorktreeInfo {
            name: "parent-readonly".into(),
            path,
            branch: Some("parent-readonly".into()),
            base_repo: repo.clone(),
        };

        // Git deletes the checkout's contents and registration, then cannot
        // remove the checkout directory from its read-only parent.
        let Some(result) = removal_with_blocked_dir(temp.path(), &info) else {
            return;
        };

        let error = result.unwrap_err();
        assert!(!error.starts_with(LOCKED_WORKTREE_PREFIX), "{error}");
        assert!(!error.starts_with(MAIN_WORKTREE_PREFIX), "{error}");
        assert!(
            error.starts_with("Worktree has no Git registration but its directory remains"),
            "{error}"
        );
    }

    #[test]
    fn deleting_a_branch_with_an_invalid_name_is_refused_as_invalid() {
        let (_temp, repo, _workspaces) = workspace_fixture();

        for name in ["has space", "bad..name", ""] {
            let error = delete_integrated_local_branch(&repo.to_string_lossy(), name).unwrap_err();
            assert!(
                error.starts_with("Invalid local branch name"),
                "{name}: {error}"
            );
        }
    }

    #[test]
    fn dirtiness_of_an_unreadable_repository_is_unknown_not_clean() {
        let temp = TempDir::new().unwrap();

        assert!(matches!(
            worktree_dirtiness(&temp.path().join("missing"), "anything"),
            WorktreeDirtiness::Unknown(_)
        ));
    }

    fn orphan_entry(repo: &Path, name: &str) -> OrphanCleanupAssessment {
        assess_orphan_worktrees(&repo.to_string_lossy())
            .unwrap()
            .into_iter()
            .find(|entry| entry.path.ends_with(name))
            .unwrap_or_else(|| panic!("{name} is listed as an orphan"))
    }

    fn detached_orphan(repo: &Path, name: &str) -> PathBuf {
        let path = add_worktree(repo, name);
        git_cmd(&path).args(["checkout", "--detach"]).run().unwrap();
        git_cmd(repo).args(["branch", "-D", name]).run().unwrap();
        path
    }

    // Catches (critic-1367): any form of unsaved work that `git status` reports being
    // missed by the safety verdict, so ask mode now removes it without a dialog.
    #[test]
    fn orphan_assessment_is_unsafe_for_every_kind_of_unsaved_work() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let staged = detached_orphan(&repo, "orphan-staged");
        fs::write(staged.join("new.txt"), "x\n").unwrap();
        git_cmd(&staged).args(["add", "new.txt"]).run().unwrap();
        let edited = detached_orphan(&repo, "orphan-edited");
        fs::write(edited.join("README.md"), "changed\n").unwrap();
        let deleted = detached_orphan(&repo, "orphan-deleted");
        fs::remove_file(deleted.join("README.md")).unwrap();
        let untracked = detached_orphan(&repo, "orphan-untracked");
        fs::write(untracked.join("scratch.txt"), "x\n").unwrap();
        detached_orphan(&repo, "orphan-clean");

        for name in [
            "orphan-staged",
            "orphan-edited",
            "orphan-deleted",
            "orphan-untracked",
        ] {
            let entry = orphan_entry(&repo, name);
            assert!(!entry.safe, "{name} holds unsaved work: {entry:?}");
            assert!(entry.dirty_fingerprint.is_some(), "{name}: {entry:?}");
        }
        assert!(orphan_entry(&repo, "orphan-clean").safe);
    }

    // Catches (2867-4336): local edits hidden by skip-worktree/assume-unchanged being
    // invisible to `git status`, so an orphan holding them is judged safe and removed
    // by `git worktree remove --force` (the archive sweep already guards this).
    #[test]
    fn orphan_with_edits_hidden_by_index_flags_is_unsafe_and_never_removed() {
        for flag in ["--skip-worktree", "--assume-unchanged"] {
            let (_temp, repo, _workspaces) = orphan_workspace_fixture();
            let path = detached_orphan(&repo, "orphan-hidden");
            git_cmd(&path)
                .args(["update-index", flag, "README.md"])
                .run()
                .unwrap();
            fs::write(path.join("README.md"), "precious local configuration").unwrap();

            let entry = orphan_entry(&repo, "orphan-hidden");
            assert!(!entry.safe, "{flag}: {entry:?}");
            let worktree = WorktreeInfo {
                name: "orphan-hidden".into(),
                path: path.clone(),
                branch: None,
                base_repo: repo.clone(),
            };
            let error = remove_orphan_worktree_internal(&worktree, None).unwrap_err();
            assert!(error.contains("index flags"), "{flag}: {error}");
            assert_eq!(
                fs::read_to_string(path.join("README.md")).unwrap(),
                "precious local configuration"
            );
        }
    }

    // Catches (critic-1367): a fingerprint built from `status` alone, so a Keep on a
    // clean checkout survives it being moved to another commit.
    #[test]
    fn orphan_assessment_fingerprint_changes_when_a_clean_checkout_moves_head() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        commit_file(&repo, "second.txt", "two\n");
        let path = detached_orphan(&repo, "orphan-moves");

        let before = orphan_entry(&repo, "orphan-moves");
        assert_eq!(
            before.dirty_fingerprint,
            orphan_entry(&repo, "orphan-moves").dirty_fingerprint,
            "an untouched checkout keeps its fingerprint"
        );
        git_cmd(&path)
            .args(["checkout", "--detach", "HEAD~1"])
            .run()
            .unwrap();
        let after = orphan_entry(&repo, "orphan-moves");

        assert!(before.safe && after.safe, "{before:?} {after:?}");
        assert_ne!(before.dirty_fingerprint, after.dirty_fingerprint);
    }

    // Catches: a vanished checkout entering the fingerprint-based cleanup/Keep flow
    // instead of remaining a repair diagnostic.
    #[test]
    fn orphan_whose_directory_is_gone_stays_out_of_fingerprint_cleanup() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let path = detached_orphan(&repo, "orphan-vanished");
        fs::remove_dir_all(&path).unwrap();

        let assessments = assess_orphan_worktrees(&repo.to_string_lossy()).unwrap();
        assert!(!assessments.iter().any(|entry| entry.path
            == tuic_core::path_spelling::portable_spelling(&path.to_string_lossy())));
        let inventory = get_worktree_inventory_raw(&repo.to_string_lossy(), None).unwrap();
        assert!(inventory.worktree_diagnostics.iter().any(|entry| entry.path
            == tuic_core::path_spelling::portable_spelling(&path.to_string_lossy())));
    }

    // Catches (critic-1367): the fingerprint being skipped when the verdict is "unsafe"
    // for a reason other than dirt, so such an orphan can never be remembered as kept;
    // and a verdict that does not follow the branch that later protects its HEAD.
    #[test]
    fn clean_orphan_with_an_unreachable_head_is_unsafe_with_a_fingerprint_until_a_branch_holds_it()
    {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        let path = detached_orphan(&repo, "orphan-unreachable");
        commit_file(&path, "only-here.txt", "x\n");

        let before = orphan_entry(&repo, "orphan-unreachable");
        assert!(!before.safe, "{before:?}");
        assert!(
            before
                .reason
                .as_deref()
                .unwrap_or_default()
                .contains("unreachable"),
            "{before:?}"
        );
        assert!(before.dirty_fingerprint.is_some(), "{before:?}");

        let head = rev_at(&path, "HEAD").unwrap();
        git_cmd(&repo)
            .args(["branch", "rescue", &head])
            .run()
            .unwrap();
        assert_eq!(
            assess_orphan_worktrees(&repo.to_string_lossy()).unwrap(),
            [] as [OrphanCleanupAssessment; 0]
        );
        assert!(
            path.exists(),
            "a new rescue branch keeps the checkout out of cleanup"
        );
    }

    // Catches (critic-1367): uncommitted edits inside a submodule being invisible to the
    // verdict and the fingerprint, so a populated submodule's work is removed unasked.
    #[test]
    fn orphan_assessment_sees_edits_inside_a_populated_submodule() {
        let (_temp, repo, _workspaces) = orphan_workspace_fixture();
        add_populated_submodule(&repo);
        let path = detached_orphan(&repo, "orphan-module");
        git_cmd(&path)
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ])
            .run()
            .unwrap();
        let clean = orphan_entry(&repo, "orphan-module");
        assert!(clean.safe, "{clean:?}");

        fs::write(path.join("modules/local/module.txt"), "edited in module\n").unwrap();
        let edited = orphan_entry(&repo, "orphan-module");

        assert!(!edited.safe, "{edited:?}");
        assert_ne!(clean.dirty_fingerprint, edited.dirty_fingerprint);
    }
}

/// Temporary detached checkouts belong to their creator, not orphan cleanup.
fn refuse_temporary_orphan(path: &Path) -> Result<(), String> {
    if tuic_core::temp_paths::is_temporary_path(path) {
        return Err("Cannot remove orphan worktree: checkout is in a temporary directory".into());
    }
    Ok(())
}

/// Blocking orphan scan; scheduling belongs to the app adapter.
pub fn detect_orphan_worktrees_blocking(repo_path: String) -> Result<Vec<String>, String> {
    let base_repo = PathBuf::from(&repo_path);
    let out = git_cmd(&base_repo)
        .args(["worktree", "list", "--porcelain"])
        .run()
        .map_err(|e| format!("git worktree list failed: {e}"))?;
    let mut default_branch = None;
    let mut orphans = Vec::new();
    let temp_roots = tuic_core::temp_paths::recognized_temp_roots();
    let fixture_roots = tuic_core::temp_paths::persistent_fixture_roots();
    for path in parse_orphan_worktrees(&out.stdout) {
        if tuic_core::temp_paths::is_temporary_path_in(Path::new(&path), &temp_roots, fixture_roots)
        {
            continue;
        }
        // Detached describes HEAD, not branch lifetime. A non-default branch
        // at this tip is evidence that the checkout still holds active work.
        // Missing directories can only have their stale registration removed.
        if Path::new(&path).exists() {
            let head = rev_at(Path::new(&path), "HEAD")?;
            let default_branch = match default_branch.as_ref() {
                Some(branch) => branch,
                None => default_branch.insert(get_remote_default_branch(&repo_path)?),
            };
            if non_default_local_branch_at_head(&repo_path, &head, default_branch)? {
                continue;
            }
        }
        orphans.push(path);
    }
    Ok(orphans)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OrphanCleanupAssessment {
    pub path: String,
    pub safe: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Same fingerprint `worktree_lifecycle` reports (status + HEAD + submodules).
    /// A remembered Keep holds only while it is unchanged. None when the
    /// checkout is gone or cannot be inspected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dirty_fingerprint: Option<String>,
}

pub(crate) fn detached_head_has_durable_ref(repo: &Path, worktree: &Path) -> Result<bool, String> {
    let head = rev_at(worktree, "HEAD")?;
    let containing = git_cmd(repo)
        .args([
            "for-each-ref",
            &format!("--contains={head}"),
            "--count=1",
            "--format=%(refname)",
        ])
        .run()
        .map_err(|error| format!("Cannot check detached HEAD reachability: {error}"))?;
    Ok(!containing.stdout.trim().is_empty())
}

/// Assess each current detached worktree. Only a clean checkout whose HEAD is
/// reachable from a local or remote branch may be removed automatically.
pub fn assess_orphan_worktrees(repo_path: &str) -> Result<Vec<OrphanCleanupAssessment>, String> {
    detect_orphan_worktrees_blocking(repo_path.to_string()).map(|paths| {
        paths
            .into_iter()
            // An unavailable registration belongs to repair diagnostics, not the
            // automatic sweep (including Ask mode's countdown confirmation).
            .filter(|path| Path::new(path).is_dir())
            .map(|path| {
                let dirty_fingerprint = dirty_fingerprint_at(Path::new(&path))
                    .ok()
                    .map(|(fingerprint, _)| fingerprint);
                match orphan_cleanup_safety(repo_path, &path) {
                    Ok(()) => OrphanCleanupAssessment {
                        reason: None,
                        path,
                        safe: true,
                        dirty_fingerprint,
                    },
                    Err(reason) => {
                        let reason = match detached_head_has_durable_ref(Path::new(repo_path), Path::new(&path)) {
                            Ok(false) => format!(
                                "Cannot remove: no Git reference preserves this checkout's HEAD commit. Create a branch or tag for the commit before retrying. Also detected: {reason}"
                            ),
                            _ => reason,
                        };
                        OrphanCleanupAssessment {
                            path,
                            safe: false,
                            reason: Some(reason),
                            dirty_fingerprint,
                        }
                    },
                }
            })
            .collect()
    })
}

fn non_default_local_branch_at_head(
    repo_path: &str,
    head: &str,
    default_branch: &str,
) -> Result<bool, String> {
    let branches = git_cmd(Path::new(repo_path))
        .args([
            "for-each-ref",
            &format!("--points-at={head}"),
            "--format=%(refname)",
            "refs/heads/",
        ])
        .run()
        .map_err(|error| format!("Cannot inspect detached checkout branches: {error}"))?;
    let default_ref = format!("refs/heads/{default_branch}");
    Ok(branches.stdout.lines().any(|branch| branch != default_ref))
}

pub fn orphan_cleanup_safety(repo_path: &str, worktree_path: &str) -> Result<(), String> {
    validate_worktree_path(repo_path, worktree_path)?;
    let worktree = Path::new(worktree_path);
    // Recheck at the automatic-removal boundary: the directory may have moved
    // after assessment. Only an explicit removal may discard its registration.
    if !worktree.is_dir() {
        return Err("checkout unavailable; restore it or run git worktree repair; explicit removal is required to discard its registration".into());
    }
    let status = git_cmd(worktree)
        .args([
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ])
        .run()
        .map_err(|error| format!("Cannot inspect worktree changes: {error}"))?;
    if status.stdout.lines().any(|line| line.starts_with("??")) {
        return Err("untracked files".into());
    }
    if !status.stdout.trim().is_empty() {
        return Err("uncommitted changes".into());
    }

    reject_index_flagged_files(worktree)?;

    let head = rev_at(worktree, "HEAD")?;
    let default_branch = get_remote_default_branch(repo_path)?;
    if non_default_local_branch_at_head(repo_path, &head, &default_branch)? {
        return Err("HEAD is the tip of a non-default local branch".into());
    }
    let containing = git_cmd(Path::new(repo_path))
        .args([
            "for-each-ref",
            &format!("--contains={head}"),
            "--count=1",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ])
        .run()
        .map_err(|error| format!("Cannot inspect branch reachability: {error}"))?;
    if containing.stdout.trim().is_empty() {
        return Err("HEAD has commits unreachable from any branch".into());
    }
    Ok(())
}
