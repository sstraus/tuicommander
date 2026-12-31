//! App-side half of the worktree module: config-driven directory and archive
//! script resolution, the removal paths that notify `AppState`, and the Tauri
//! wrappers over [`tuic_git::worktree`]. The domain functions are re-exported
//! so `crate::worktree::*` paths are unchanged.

use dashmap::mapref::entry::Entry;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
#[cfg(feature = "desktop")]
use tauri::State;
use tuic_ipc::paths::CanonicalPath as _;

pub(crate) use tuic_git::worktree::*;

use crate::provider_gateway::contracts::Origin;

/// Call only on a blocking thread; the domain callback stays synchronous.
pub(crate) fn pr_proof(
    state: Arc<AppState>,
    rt: tokio::runtime::Handle,
) -> impl Fn(&Path, &str, &str) -> bool {
    move |repo, branch, tip| {
        preflight_pr_proof(&PR_PROOFS, repo, branch, tip, || {
            proof_lookup(&state, repo, branch, tip, || {
                rt.block_on(query_merged_github_pr(
                    &state,
                    repo,
                    branch,
                    tip,
                    Origin::interactive("worktree.removal_preflight"),
                ))
            })
        })
    }
}

/// Capture the runtime before a domain wrapper fans out to scoped OS threads.
fn merged_github_pr_proves_tip(state: &Arc<AppState>) -> impl Fn(&Path, &str, &str) -> bool {
    let proof = tokio::runtime::Handle::try_current()
        .ok()
        .map(|rt| pr_proof(Arc::clone(state), rt));
    move |repo, branch, tip| proof.as_ref().is_some_and(|proof| proof(repo, branch, tip))
}

/// How long a failed lookup is not retried.
const FAILED_PR_LOOKUP_TTL: Duration = Duration::from_secs(60);

static FAILED_PR_LOOKUPS: std::sync::LazyLock<moka::sync::Cache<(PathBuf, String, String), ()>> =
    std::sync::LazyLock::new(|| {
        moka::sync::Cache::builder()
            .max_capacity(1024)
            .time_to_live(FAILED_PR_LOOKUP_TTL)
            .build()
    });

/// How long the sidebar refresh trusts a GitHub answer for one branch tip.
/// Domain cache, not a gateway entry: the key is a branch tip and the value a
/// derived verdict ("a merged PR proves this tip"), which no HTTP response or write tag maps to.
const PR_PROOF_TTL: Duration = Duration::from_secs(300);

/// A merged PR at this exact tip stays merged, so a positive outlives the
/// 10-minute re-inspection of the auto-archive sweep.
const MERGED_PR_PROOF_TTL: Duration = Duration::from_secs(24 * 60 * 60);

fn pr_proof_ttl(proven: bool) -> Duration {
    if proven {
        MERGED_PR_PROOF_TTL
    } else {
        PR_PROOF_TTL
    }
}

struct PrProofExpiry;

impl moka::Expiry<(PathBuf, String, String), bool> for PrProofExpiry {
    fn expire_after_create(
        &self,
        _: &(PathBuf, String, String),
        proven: &bool,
        _: std::time::Instant,
    ) -> Option<Duration> {
        Some(pr_proof_ttl(*proven))
    }

    fn expire_after_update(
        &self,
        _: &(PathBuf, String, String),
        proven: &bool,
        _: std::time::Instant,
        _: Option<Duration>,
    ) -> Option<Duration> {
        Some(pr_proof_ttl(*proven))
    }
}

static PR_PROOFS: std::sync::LazyLock<moka::sync::Cache<(PathBuf, String, String), bool>> =
    std::sync::LazyLock::new(|| {
        moka::sync::Cache::builder()
            .max_capacity(1024)
            .expire_after(PrProofExpiry)
            .build()
    });

/// Listing must not wait for GitHub behind the native CLI response deadline.
/// A miss is unproven; normal monitoring may populate this same definitive cache.
pub(crate) fn merged_github_pr_proves_tip_cached(repo: &Path, branch: &str, tip: &str) -> bool {
    PR_PROOFS
        .get(&(repo.to_path_buf(), branch.to_owned(), tip.to_owned()))
        .unwrap_or(false)
}

/// Sidebar monitoring variant: every repository refresh asked GitHub about every
/// unmerged branch (one paginated GraphQL lookup each), many times a minute under agent
/// writes. A definitive answer is reused for `pr_proof_ttl`; a failed lookup is
/// not retried for `FAILED_PR_LOOKUP_TTL`. Removal preflights reuse only a positive answer
/// (`preflight_pr_proof`).
pub(crate) fn merged_github_pr_proves_tip_monitoring(
    state: &Arc<AppState>,
    repo: &Path,
    branch: &str,
    tip: &str,
) -> bool {
    cached_pr_proof(&PR_PROOFS, &FAILED_PR_LOOKUPS, repo, branch, tip, || {
        proof_lookup(state, repo, branch, tip, || {
            let rt = tokio::runtime::Handle::try_current().ok()?;
            rt.block_on(query_merged_github_pr(
                state,
                repo,
                branch,
                tip,
                Origin::background("worktree.monitoring"),
            ))
        })
    })
}

/// The poller already holds every PR it polled; ask GitHub only on a miss.
fn proof_lookup(
    state: &AppState,
    repo: &Path,
    branch: &str,
    tip: &str,
    network: impl FnOnce() -> Option<bool>,
) -> Option<bool> {
    let known_merged = repo.to_str().is_some_and(|repo| {
        state
            .github
            .poller
            .lock()
            .as_ref()
            .is_some_and(|poller| poller.merged_pr_proves_tip(repo, branch, tip))
    });
    if known_merged { Some(true) } else { network() }
}

/// Removal preflight: only a positive answer is reused. A merged PR at this tip
/// stays merged; a negative or a failure is asked fresh, because the PR may have
/// merged since.
fn preflight_pr_proof(
    cache: &moka::sync::Cache<(PathBuf, String, String), bool>,
    repo: &Path,
    branch: &str,
    tip: &str,
    lookup: impl FnOnce() -> Option<bool>,
) -> bool {
    let key = (repo.to_path_buf(), branch.to_owned(), tip.to_owned());
    if cache.get(&key) == Some(true) {
        return true;
    }
    let proven = lookup() == Some(true);
    if proven {
        cache.insert(key, true);
    }
    proven
}

fn cached_pr_proof(
    cache: &moka::sync::Cache<(PathBuf, String, String), bool>,
    failures: &moka::sync::Cache<(PathBuf, String, String), ()>,
    repo: &Path,
    branch: &str,
    tip: &str,
    lookup: impl FnOnce() -> Option<bool>,
) -> bool {
    let key = (repo.to_path_buf(), branch.to_owned(), tip.to_owned());
    if let Some(answer) = cache.get(&key) {
        return answer;
    }
    if failures.contains_key(&key) {
        return false;
    }
    match lookup() {
        Some(answer) => {
            cache.insert(key, answer);
            answer
        }
        None => {
            failures.insert(key, ());
            false
        }
    }
}

/// `None` when GitHub could not be asked or did not answer.
async fn query_merged_github_pr(
    state: &AppState,
    repo: &Path,
    branch: &str,
    tip: &str,
    origin: Origin,
) -> Option<bool> {
    let api = crate::github_pr_api::RepoApi::resolve(state, repo.to_str()?, origin)
        .await
        .ok()?;
    let variables = serde_json::json!({"owner":api.owner, "name":api.repo, "branch":branch});
    query_merged_github_pr_with(&api, variables, repo, branch, tip).await
}

async fn query_merged_github_pr_with(
    api: &impl crate::github_pr_api::PrApi,
    variables: serde_json::Value,
    repo: &Path,
    branch: &str,
    tip: &str,
) -> Option<bool> {
    let query = r#"query($owner: String!, $name: String!, $branch: String!, $endCursor: String) {
      repository(owner: $owner, name: $name) {
        pullRequests(first: 100, after: $endCursor, headRefName: $branch, states: [MERGED]) {
          nodes { number state headRefName headRefOid }
          pageInfo { hasNextPage endCursor }
        }
      }
    }"#;
    const MAX_PAGES: usize = 100;
    let pages = crate::github_pr_api::graphql_pages(
        api,
        query,
        variables,
        "/data/repository/pullRequests",
        MAX_PAGES,
    )
    .await
    .ok()?;
    let pages = serde_json::Value::Array(pages);
    Some(tuic_git::worktree::merged_pr_proof_from_pages(
        repo, branch, tip, &pages,
    ))
}

pub(crate) fn inspect_workspace_lifecycle(
    state: &Arc<AppState>,
    base_repo: &Path,
    workspace_id: &str,
) -> WorkspaceLifecycleStatus {
    tuic_git::worktree::inspect_workspace_lifecycle_with_pr(
        base_repo,
        workspace_id,
        merged_github_pr_proves_tip(state),
    )
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct WorktreeRemovalPreview {
    #[serde(flatten)]
    pub lifecycle: WorkspaceLifecycleStatus,
    pub untracked_files: Option<usize>,
    pub copied_files: Vec<tuic_git::copy_provenance::CopyInventoryEntry>,
    pub live_sessions: Vec<WorktreeLiveSession>,
    pub warnings: Vec<String>,
    pub archive_checklist: ArchiveChecklist,
    pub cleanup_decision: crate::worktree_policy::CleanupDecision,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ArchiveChecklist {
    pub checks: Vec<ArchiveCheck>,
    pub checkout_path: Option<String>,
    pub repo_path: String,
    pub repo_name: String,
    pub workspace_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dirty_entries: Option<Vec<tuic_git::git::ChangedFile>>,
    pub files_more: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outside_commits: Option<Vec<WorkspaceOutsideCommit>>,
    pub commits_more: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessions: Option<Vec<WorktreeLiveSession>>,
    pub can_delete: bool,
    /// Clean, session-free checkout whose commits lack integration proof: the
    /// folder can go while the local branch keeps every commit.
    pub can_remove_keeping_branch: bool,
    pub archive_explanation: String,
    pub delete_explanation: String,
    /// Empty unless `can_remove_keeping_branch`.
    pub remove_explanation: String,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ArchiveCheck {
    pub kind: &'static str,
    pub passed: bool,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct WorktreeLiveSession {
    pub session_id: String,
    pub name: String,
    #[serde(skip)]
    closable_pty: bool,
}

/// Durable tabs still own their checkout even though their PTY has ended.
fn suspended_users_in(checkout: &Path) -> Result<Vec<WorktreeLiveSession>, String> {
    let root = checkout
        .canonicalize_verbatim()
        .unwrap_or_else(|_| checkout.to_path_buf());
    Ok(crate::suspended_sessions::list()?
        .into_values()
        .filter(|record| {
            std::iter::once(Path::new(&record.cwd))
                .chain(
                    record
                        .worktree
                        .as_ref()
                        .map(|worktree| worktree.path.as_path()),
                )
                .any(|path| {
                    path.canonicalize_verbatim()
                        .unwrap_or_else(|_| path.to_path_buf())
                        .starts_with(&root)
                })
        })
        .map(|record| WorktreeLiveSession {
            session_id: record.tuic_session.clone(),
            closable_pty: false,
            name: format!(
                "Suspended tab: {}",
                record.name.as_deref().unwrap_or(&record.tuic_session)
            ),
        })
        .collect())
}

/// Suspended tabs cannot be terminated by a live-session confirmation.
fn guard_suspended_users(checkout: &Path) -> Result<(), String> {
    let users = suspended_users_in(checkout)?;
    if users.is_empty() {
        Ok(())
    } else {
        Err(live_session_reason(&users))
    }
}

pub(crate) fn guard_suspended_workspace(repo: &Path, workspace_id: &str) -> Result<(), String> {
    if let Ok(workspace) = resolve_any_workspace(repo, workspace_id) {
        guard_suspended_users(Path::new(&workspace.path))?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn live_process_cwd(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(target_os = "macos")]
fn live_process_cwd(pid: u32) -> Option<PathBuf> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: the PID is the PTY child, and the buffer matches the selected flavor.
    let read = unsafe {
        libc::proc_pidinfo(
            pid.try_into().ok()?,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if read != size {
        return None;
    }
    // SAFETY: proc_pidinfo wrote a complete vnode path record into the buffer.
    let info = unsafe { info.assume_init() };
    let path: Vec<u8> = info
        .pvi_cdir
        .vip_path
        .into_iter()
        .flatten()
        .take_while(|byte| *byte != 0)
        .map(|byte| byte as u8)
        .collect();
    (!path.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(&path)))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn live_process_cwd(_pid: u32) -> Option<PathBuf> {
    // DEFERRED (2026-12-07) — live child cwd probing is not implemented here.
    // Continue to protect declared worktrees and the stored launch directory.
    None
}

/// Live sessions and durable suspended tabs inside `checkout`. The one source of
/// "who is working in this checkout" for every removal guard.
pub(crate) fn live_sessions_in(state: &AppState, checkout: &Path) -> Vec<WorktreeLiveSession> {
    let root = checkout
        .canonicalize_verbatim()
        .unwrap_or_else(|_| checkout.to_path_buf());
    let mut live_sessions = Vec::new();
    for entry in &state.session_maps.sessions {
        let session = entry.value().lock();
        let in_checkout = |path: &Path| {
            path.canonicalize_verbatim()
                .unwrap_or_else(|_| path.to_path_buf())
                .starts_with(&root)
        };
        let cwd_matches = session
            .cwd
            .as_deref()
            .is_some_and(|cwd| in_checkout(Path::new(cwd)))
            || session
                ._child
                .process_id()
                .and_then(live_process_cwd)
                .is_some_and(|cwd| in_checkout(&cwd));
        let declared_here = session
            .worktree
            .as_ref()
            .is_some_and(|worktree| in_checkout(&worktree.path));
        if cwd_matches || declared_here {
            live_sessions.push(WorktreeLiveSession {
                session_id: entry.key().clone(),
                closable_pty: cwd_matches,
                name: session
                    .display_name
                    .clone()
                    .unwrap_or_else(|| entry.key().clone()),
            });
        }
    }
    match suspended_users_in(checkout) {
        Ok(users) => live_sessions.extend(users),
        Err(error) => {
            // Unknown durable ownership must veto allocation and automatic cleanup.
            tracing::error!(%error, "Cannot inspect suspended checkout users");
            live_sessions.push(WorktreeLiveSession {
                session_id: "suspended-storage-unavailable".into(),
                closable_pty: false,
                name: format!("Suspended tabs unavailable: {error}"),
            });
        }
    }
    live_sessions.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    live_sessions
}

fn archive_count_noun(count: usize, singular: &'static str, plural: &'static str) -> &'static str {
    if count == 1 { singular } else { plural }
}

pub(crate) fn inspect_worktree_removal(
    state: &Arc<AppState>,
    repo_path: &Path,
    workspace_id: &str,
) -> WorktreeRemovalPreview {
    let lifecycle = inspect_workspace_lifecycle(state, repo_path, workspace_id);
    let workspace = tuic_git::worktree::resolve_removable_workspace(repo_path, workspace_id).ok();
    let worktree_path = workspace
        .as_ref()
        .map(|workspace| PathBuf::from(&workspace.path));
    // A squash or rebase merge integrates the changes without the commits.
    let content_proof = workspace
        .as_ref()
        .and_then(|workspace| lifecycle.content_integration_proof(repo_path, &workspace.branch))
        .map(str::to_owned);
    let untracked_files = worktree_path.as_ref().and_then(|path| {
        git_cmd(path)
            .args([
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ])
            .run()
            .ok()
            .map(|output| {
                output
                    .stdout
                    .lines()
                    .filter(|line| line.starts_with("??"))
                    .count()
            })
    });
    let live_sessions = worktree_path
        .as_deref()
        .map(|path| live_sessions_in(state, path))
        .unwrap_or_default();
    let mut warnings = Vec::new();
    let copied_files = match worktree_path
        .as_deref()
        .map(tuic_git::copy_provenance::inventory)
        .transpose()
    {
        Ok(inventory) => inventory.unwrap_or_default(),
        Err(error) => {
            warnings.push(format!(
                "Copy inventory unavailable: {error}; no copy exemption is trusted"
            ));
            Vec::new()
        }
    };
    let uncertain = copied_files
        .iter()
        .filter(|entry| entry.classification == "uncertain-no-copy-proof")
        .count();
    if uncertain > 0 {
        warnings.push(format!("{uncertain} untracked files have no copy-time proof; their origin is uncertain and automatic cleanup is blocked"));
    }
    match lifecycle.commit_status {
        WorkspaceCommitStatus::InSync => {
            warnings.push("This branch has nothing of its own, not merged work".to_string())
        }
        WorkspaceCommitStatus::Merged => {
            warnings.push("This branch's commits are in the default branch".to_string())
        }
        WorkspaceCommitStatus::Unmerged => {
            warnings.push("This branch has unmerged commits".to_string())
        }
        WorkspaceCommitStatus::UnrelatedHistory => warnings.push(
            "This branch has unrelated history: no common ancestor with the default branch"
                .to_string(),
        ),
        WorkspaceCommitStatus::PushedUnmerged => {
            warnings.push("This branch is not merged, but all its commits are pushed".to_string())
        }
        WorkspaceCommitStatus::Unknown => {
            warnings.push("Branch history could not be verified".to_string())
        }
    }
    if let Some(total) = lifecycle.dirty_files.filter(|total| *total > 0) {
        let untracked = untracked_files.unwrap_or(0);
        warnings.push(format!(
            "{total} uncommitted {}, including {untracked} untracked {}",
            archive_count_noun(total, "file", "files"),
            archive_count_noun(untracked, "file", "files")
        ));
    }
    warnings.extend(
        live_sessions
            .iter()
            .map(|session| format!("Live session: {}", session.name)),
    );
    let commits = workspace_commits_outside_default(repo_path, workspace_id);
    let dirty = lifecycle.dirty_files;
    let integrated = matches!(
        lifecycle.commit_status,
        WorkspaceCommitStatus::Merged | WorkspaceCommitStatus::InSync
    );
    // Commits outside the default branch whose changes are already in it.
    let squashed = content_proof
        .is_some()
        .then(|| commits.as_ref().ok().filter(|(_, count)| *count > 0))
        .flatten()
        .cloned();
    let commits_passed =
        integrated && (squashed.is_some() || commits.as_ref().is_ok_and(|(_, count)| *count == 0));
    let sessions_unknown = live_sessions
        .iter()
        .any(|session| session.session_id == "suspended-storage-unavailable");
    let mut checks = vec![
        ArchiveCheck {
            kind: "files",
            passed: dirty == Some(0),
            label: match dirty {
                Some(0) => "No uncommitted changes".into(),
                Some(count) => format!(
                    "{count} uncommitted {}{}",
                    archive_count_noun(count, "file", "files"),
                    match untracked_files {
                        Some(n) if n > 0 => format!(" ({n} untracked)"),
                        _ => String::new(),
                    }
                ),
                None => "Uncommitted changes could not be checked".into(),
            },
        },
        ArchiveCheck {
            kind: "commits",
            passed: commits_passed,
            label: match (&commits, &squashed) {
                (_, Some((base, _))) => format!("All changes are in {base} (squash merge)"),
                (Ok((base, 0)), _) if integrated => format!("All commits are in {base}"),
                (Ok((base, count)), _) if *count > 0 => format!(
                    "{count} {} not in {base}",
                    archive_count_noun(*count, "commit", "commits")
                ),
                _ => "Branch integration could not be verified".into(),
            },
        },
        ArchiveCheck {
            kind: "sessions",
            passed: live_sessions.is_empty(),
            label: if sessions_unknown {
                "Open terminals or agents could not be checked".into()
            } else if live_sessions.is_empty() {
                "No terminal or agent open here".into()
            } else {
                format!(
                    "{} {} open here",
                    live_sessions.len(),
                    archive_count_noun(
                        live_sessions.len(),
                        "terminal or agent",
                        "terminals or agents"
                    )
                )
            },
        },
    ];
    // Submodule-only commits and unknown inspections must never disappear behind
    // the three primary checks, even when the parent checkout looks clean.
    for entry in &lifecycle.submodule_unpushed_commits {
        checks.push(ArchiveCheck {
            kind: "submodule",
            passed: false,
            label: format!(
                "{}: {} {} not on a remote-tracking branch",
                entry.path,
                entry.count,
                archive_count_noun(entry.count, "commit", "commits")
            ),
        });
    }
    let removable_checkout =
        lifecycle.removal_safety == WorkspaceRemovalSafety::Safe && !lifecycle.missing_checkout;
    let can_delete = removable_checkout
        && dirty == Some(0)
        && commits_passed
        && lifecycle.submodule_unpushed_commits.is_empty()
        && live_sessions.iter().all(|session| session.closable_pty);
    // Keeping the branch keeps every commit, so only work outside the commits
    // (changes, sessions, submodule commits) can be lost by removing the folder.
    let can_remove_keeping_branch = !can_delete
        && removable_checkout
        && workspace.is_some()
        && dirty == Some(0)
        && live_sessions.is_empty()
        && lifecycle.submodule_unpushed_commits.is_empty();
    let unproven = match &commits {
        Ok((base, count)) if *count > 0 => {
            format!(
                "{count} {} not proven to be in {base}",
                archive_count_noun(*count, "commit is", "commits are")
            )
        }
        _ => "branch integration is not proven".into(),
    };
    let remove_explanation = match &workspace {
        Some(workspace) if can_remove_keeping_branch => {
            let kept = match &commits {
                Ok((_, count)) if *count > 0 => format!(
                    "its {count} {}",
                    archive_count_noun(*count, "commit", "commits")
                ),
                _ => "all its commits".into(),
            };
            format!(
                "removes the folder only. The local branch {} and {kept} are kept, so nothing is lost.",
                workspace.branch
            )
        }
        _ => String::new(),
    };
    let mut losses = Vec::new();
    if let Some(count) = dirty.filter(|count| *count > 0) {
        losses.push(format!(
            "{count} uncommitted {}",
            archive_count_noun(count, "file", "files")
        ));
    }
    if let Ok((_, count)) = &commits
        && *count > 0
        && squashed.is_none()
    {
        losses.push(format!(
            "{count} {}",
            archive_count_noun(*count, "commit", "commits")
        ));
    }
    let mut delete_explanation = if can_remove_keeping_branch {
        format!("{unproven}, so the branch is not deleted.")
    } else if let (true, Some((base, count))) = (can_delete, &squashed) {
        format!(
            "removes the folder and the local branch. Its {count} {} changes are already in {base}.",
            archive_count_noun(
                *count,
                "commit is not kept, but its",
                "commits are not kept, but their"
            )
        )
    } else if can_delete {
        if live_sessions.is_empty() {
            "removes the folder and the local branch. Nothing is lost.".into()
        } else {
            "removes the folder and the local branch.".into()
        }
    } else if !losses.is_empty() {
        format!(
            "you would lose {}.{}",
            losses.join(" and "),
            if sessions_unknown {
                " Open terminals or agents could not be checked.".into()
            } else if live_sessions.is_empty() {
                String::new()
            } else {
                format!(
                    " {} open {} would also be interrupted.",
                    live_sessions.len(),
                    archive_count_noun(
                        live_sessions.len(),
                        "terminal or agent",
                        "terminals or agents"
                    )
                )
            }
        )
    } else if sessions_unknown {
        "open terminals or agents could not be checked. Review workspace safety before deleting."
            .into()
    } else if !live_sessions.is_empty() {
        format!(
            "{} open {} would be interrupted.",
            live_sessions.len(),
            archive_count_noun(
                live_sessions.len(),
                "terminal or agent",
                "terminals or agents"
            )
        )
    } else {
        "workspace safety could not be verified. Review the failed checks.".into()
    };
    if can_delete && !live_sessions.is_empty() {
        delete_explanation.push_str(&format!(
            " Delete closes {} before removing the workspace.",
            if live_sessions.len() == 1 {
                "the open terminal or agent".into()
            } else {
                format!("all {} open terminals or agents", live_sessions.len())
            }
        ));
    }
    // Reuse the Git panel sources; HEAD includes staged and unstaged work, while
    // the working-tree source contributes untracked files without duplicating paths.
    let dirty_entries = if dirty == Some(0) {
        Some(Vec::new())
    } else {
        worktree_path.as_ref().and_then(|path| {
            let path = path.to_string_lossy().into_owned();
            let mut files =
                tuic_git::git::get_changed_files_blocking(path.clone(), Some("head".into()))
                    .ok()?;
            files.extend(
                tuic_git::git::get_changed_files_blocking(path, None)
                    .ok()?
                    .into_iter()
                    .filter(|file| file.status == "?"),
            );
            files.truncate(50);
            Some(files)
        })
    };
    let files_more = dirty
        .zip(dirty_entries.as_ref().map(Vec::len))
        .filter(|(total, shown)| total > shown)
        .map(|(total, shown)| {
            let count = total - shown;
            format!(
                "+{count} more {} — open in Git panel",
                archive_count_noun(count, "file", "files")
            )
        })
        .unwrap_or_default();
    let outside_commits = match &commits {
        Ok((_, 0)) => Some(Vec::new()),
        Ok(_) => workspace_outside_commit_summaries(repo_path, workspace_id).ok(),
        Err(_) => None,
    };
    let commits_more = commits
        .as_ref()
        .ok()
        .zip(outside_commits.as_ref())
        .filter(|((_, total), shown)| *total > shown.len())
        .map(|((_, total), shown)| {
            let count = total - shown.len();
            format!(
                "+{count} more {} — open in Git panel",
                archive_count_noun(count, "commit", "commits")
            )
        })
        .unwrap_or_default();
    let archive_checklist = ArchiveChecklist {
        checkout_path: workspace.as_ref().map(|workspace| workspace.path.clone()),
        repo_path: repo_path.to_string_lossy().into_owned(),
        repo_name: repo_path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        workspace_id: workspace_id.into(),
        dirty_entries,
        files_more,
        outside_commits,
        commits_more,
        sessions: (!sessions_unknown).then(|| live_sessions.clone()),
        checks,
        can_delete,
        can_remove_keeping_branch,
        remove_explanation,
        archive_explanation: if can_delete {
            "Moves the folder to __archived/ for reuse. The branch and all files stay."
        } else {
            "Moves the folder to __archived/. The branch, commits and uncommitted files stay as they are."
        }
        .into(),
        delete_explanation,
    };
    let cleanup_decision =
        crate::worktree_policy::cleanup_decision(&lifecycle, untracked_files, &live_sessions);
    WorktreeRemovalPreview {
        lifecycle,
        untracked_files,
        copied_files,
        live_sessions,
        warnings,
        archive_checklist,
        cleanup_decision,
    }
}

pub(crate) fn retain_finished_checkout(
    state: &Arc<AppState>,
    repo_path: &str,
    workspace_id: &str,
    delete_branch: bool,
    archive_script: Option<&str>,
    force: bool,
    safe_checkout_stamp: Option<&str>,
) -> Result<Option<RemoveWorktreeOutcome>, String> {
    if force || !delete_branch {
        return Ok(None);
    }
    let repo = Path::new(repo_path);
    guard_suspended_workspace(repo, workspace_id)?;
    let status = inspect_workspace_lifecycle(state, repo, workspace_id);
    if status.dirty_files != Some(0)
        || !status.submodule_unpushed_commits.is_empty()
        || !matches!(
            status.commit_status,
            WorkspaceCommitStatus::Merged | WorkspaceCommitStatus::InSync
        )
    {
        return Ok(None);
    }
    // A pooled checkout is already recycled; removal takes it from here.
    let Ok(workspace) = resolve_any_workspace(repo, workspace_id) else {
        return Ok(None);
    };
    let users = live_sessions_in(state, Path::new(&workspace.path));
    if !users.is_empty() {
        return Err(live_session_reason(&users));
    }
    if operation_head_branch(&workspace.path).is_some() {
        return Err("Cannot recycle a checkout during a Git operation".into());
    }
    if let Some(expected) = safe_checkout_stamp {
        archive_worktree_confirmed(repo, workspace_id, archive_script, expected, |checkout| {
            let users = live_sessions_in(state, checkout);
            if users.is_empty() {
                Ok(())
            } else {
                Err(live_session_reason(&users))
            }
        })?;
    } else {
        archive_worktree(repo, workspace_id, archive_script)?;
    }
    Ok(Some(RemoveWorktreeOutcome {
        branch_delete_warning: None,
        removal_rule: "recyclable".into(),
        branch: workspace.branch,
    }))
}

#[expect(
    clippy::too_many_arguments,
    reason = "flat safety-confirmation contract plus account state"
)]
pub(crate) fn remove_worktree_by_workspace_id_with_confirmation(
    state: &Arc<AppState>,
    repo_path: &str,
    workspace_id: &str,
    delete_branch: bool,
    archive_script: Option<&str>,
    force: bool,
    override_lock: bool,
    expected_fingerprint: Option<&str>,
) -> Result<RemoveWorktreeOutcome, String> {
    guard_suspended_workspace(Path::new(repo_path), workspace_id)?;
    if expected_fingerprint.is_none()
        && let Some(outcome) = retain_finished_checkout(
            state,
            repo_path,
            workspace_id,
            delete_branch,
            archive_script,
            force,
            None,
        )?
    {
        return Ok(outcome);
    }
    tuic_git::worktree::remove_worktree_by_workspace_id_with_confirmation_and_pr(
        repo_path,
        workspace_id,
        delete_branch,
        archive_script,
        force,
        override_lock,
        expected_fingerprint,
        merged_github_pr_proves_tip(state),
    )
}

// Keep the independently supplied boundary fields explicit; grouping changes this contract.
#[expect(
    clippy::too_many_arguments,
    reason = "flat IPC safety-confirmation contract"
)]
pub(crate) fn remove_worktree_with_presence_confirmation(
    state: &Arc<AppState>,
    repo_path: &str,
    workspace_id: &str,
    delete_branch: bool,
    archive_script: Option<&str>,
    force: bool,
    override_lock: bool,
    expected_fingerprint: Option<&str>,
    confirm_missing_checkout: bool,
    permanent_delete: bool,
) -> Result<RemoveWorktreeOutcome, String> {
    guard_suspended_workspace(Path::new(repo_path), workspace_id)?;
    if permanent_delete {
        // Delete is not force removal: a stale dialog must never discard new work
        // or close an agent before the ownership check can see it.
        // Without branch deletion it removes only the folder: the branch keeps
        // every commit, so integration proof is not required, cleanliness is.
        // DEFERRED (2026-12-02) — session admission and cwd changes are not
        // serialized with Git removal. This is a fresh check, not an atomic guard.
        let preview = inspect_worktree_removal(state, Path::new(repo_path), workspace_id);
        let checklist = &preview.archive_checklist;
        let allowed = if delete_branch {
            checklist.can_delete
        } else {
            checklist.can_delete || checklist.can_remove_keeping_branch
        };
        if force
            || override_lock
            || confirm_missing_checkout
            || !allowed
            || !preview.live_sessions.is_empty()
        {
            return Err(if delete_branch {
                "Cannot delete workspace: it must be clean, integrated and have no live sessions; review its current state"
            } else {
                "Cannot remove workspace: it must be clean and have no live sessions or unpushed submodule commits; review its current state"
            }
            .into());
        }
    }
    if !permanent_delete
        && expected_fingerprint.is_none()
        && !confirm_missing_checkout
        && let Some(outcome) = retain_finished_checkout(
            state,
            repo_path,
            workspace_id,
            delete_branch,
            archive_script,
            force,
            None,
        )?
    {
        return Ok(outcome);
    }
    tuic_git::worktree::remove_worktree_by_workspace_id_with_missing_confirmation_and_pr(
        repo_path,
        workspace_id,
        delete_branch,
        archive_script,
        force,
        override_lock,
        expected_fingerprint,
        Some(confirm_missing_checkout),
        merged_github_pr_proves_tip(state),
    )
}

pub(crate) fn branch_integration(
    state: &Arc<AppState>,
    repo: &Path,
    branch: &str,
) -> Result<BranchIntegration, String> {
    tuic_git::worktree::branch_integration_with_pr(repo, branch, merged_github_pr_proves_tip(state))
}

pub(crate) fn branch_integrations(
    state: &Arc<AppState>,
    repo: &Path,
) -> Result<Vec<BranchIntegration>, String> {
    tuic_git::worktree::branch_integrations_with_pr(repo, merged_github_pr_proves_tip(state))
}

pub(crate) fn delete_integrated_local_branch(
    state: &Arc<AppState>,
    repo_path: &str,
    branch_name: &str,
) -> Result<tuic_git::worktree::DeletedBranch, String> {
    tuic_git::worktree::delete_integrated_local_branch_with_pr(
        repo_path,
        branch_name,
        merged_github_pr_proves_tip(state),
    )
}

pub fn spawn_background_warm(
    source: PathBuf,
    destination: PathBuf,
    token: u64,
    warm: impl FnOnce(&Path, &Path) -> tuic_git::cow::WarmingReport + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    tokio::task::spawn_blocking(move || {
        tuic_git::worktree::finish_background_warm_blocking(source, destination, token, warm)
    })
}

use crate::git_cli::{finish_failed_git_operation_after_abort, git_cmd};
use crate::state::AppState;

/// Shared host-side retention policy: callers cannot supply a deletion threshold.
pub(crate) fn sweep_archive_retention_impl(
    state: &AppState,
    repo_path: &str,
) -> Result<ArchiveRetentionReport, String> {
    let repos = crate::config::load_repo_settings();
    let local = crate::config::load_repo_local_config_from_path(Path::new(repo_path));
    let days = repos
        .repos
        .get(repo_path)
        .and_then(|entry| entry.archive_retention_days)
        .or_else(|| local.and_then(|entry| entry.archive_retention_days))
        .unwrap_or_else(|| crate::config::load_repo_defaults().archive_retention_days);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs();
    let report = sweep_archived_worktrees(Path::new(repo_path), days, now, |path| {
        live_sessions_in(state, path).is_empty()
    })?;
    if !report.deleted.is_empty() {
        state.invalidate_repo_caches(repo_path);
    }
    Ok(report)
}

/// Resolve the effective archive_script for a repo from the three-tier config:
/// per-repo settings → repo-local .tuic.json → global defaults.
/// Returns None if no script is configured at any level.
pub(crate) fn resolve_archive_script(repo_path: &str) -> Option<String> {
    // 1. Per-repo app settings (highest priority)
    let repo_settings = crate::config::load_repo_settings();
    if let Some(entry) = repo_settings.repos.get(repo_path)
        && let Some(ref script) = entry.archive_script
        && !script.is_empty()
    {
        return Some(script.clone());
    }
    // .tuic.json scripts intentionally skipped — executing repo-committed
    // scripts without TOFU prompt is unsafe. Re-add when trust-on-first-use
    // confirmation is implemented.
    // 2. Global repo defaults (lowest priority)
    let defaults = crate::config::load_repo_defaults();
    if !defaults.archive_script.is_empty() {
        return Some(defaults.archive_script);
    }
    None
}

/// Resolve the worktree base directory for a given repo + storage strategy.
///
/// - `Sibling`: `{repo_parent}/{repo_name}__wt/`
/// - `AppDir`: `{app_config_dir}/worktrees/{repo_name}/`
/// - `InsideRepo`: `{repo_path}/.worktrees/`
/// - `ClaudeCodeDefault`: `{repo_path}/.claude/worktrees/`
pub(crate) fn resolve_worktree_dir(
    repo_path: &Path,
    strategy: &crate::config::WorktreeStorage,
    app_worktrees_dir: &Path,
) -> PathBuf {
    use crate::config::WorktreeStorage;
    match strategy {
        WorktreeStorage::Sibling => {
            let repo_name = repo_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "repo".to_string());
            let parent = repo_path.parent().unwrap_or(repo_path);
            parent.join(format!("{repo_name}__wt"))
        }
        WorktreeStorage::AppDir => {
            let repo_name = repo_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "repo".to_string());
            app_worktrees_dir.join(repo_name)
        }
        WorktreeStorage::InsideRepo => repo_path.join(".worktrees"),
        WorktreeStorage::ClaudeCodeDefault => repo_path.join(".claude").join("worktrees"),
    }
}

/// Resolve the effective worktree directory for a repo by loading config from disk.
/// Per-repo `worktree_storage` overrides the global default from repo-defaults.
pub(crate) fn resolve_worktree_dir_for_repo(repo_path: &Path, app_worktrees_dir: &Path) -> PathBuf {
    let repo_path_str = repo_path.to_string_lossy();
    let repo_settings = crate::config::load_repo_settings();
    let strategy = repo_settings
        .repos
        .get(repo_path_str.as_ref())
        .or_else(|| {
            let key = tuic_core::path_spelling::portable_spelling(&repo_path_str);
            repo_settings.repos.iter().find_map(|(path, entry)| {
                (tuic_core::path_spelling::portable_spelling(path) == key).then_some(entry)
            })
        })
        .and_then(|entry| entry.worktree_storage.clone())
        .unwrap_or_else(|| crate::config::load_repo_defaults().worktree_storage);
    resolve_worktree_dir(repo_path, &strategy, app_worktrees_dir)
}

/// Shared allocation adapter for IPC and HTTP/MCP. Finished checkouts never
/// bypass the live-session guard, including descendants of the checkout root.
pub(crate) fn allocate_workspace(
    state: &Arc<AppState>,
    directory: &Path,
    config: &WorktreeConfig,
    base_ref: Option<&str>,
) -> Result<(CreatedWorkspace, Option<serde_json::Value>), String> {
    allocate_workspace_with_creator(state, directory, config, base_ref, None)
}

pub(crate) fn allocate_workspace_with_creator(
    state: &Arc<AppState>,
    directory: &Path,
    config: &WorktreeConfig,
    base_ref: Option<&str>,
    creator_session: Option<&str>,
) -> Result<(CreatedWorkspace, Option<serde_json::Value>), String> {
    let (workspace, recycled) = create_workspace_recycling_with_creator(
        directory,
        config,
        base_ref,
        |path| live_sessions_in(state, path).is_empty(),
        creator_session,
    )?;
    let rename = recycled.as_ref().map(|old| {
        serde_json::json!({
            "old_path": old.path, "new_path": workspace.path.to_string_lossy()
        })
    });
    if let Some(old) = recycled {
        state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
            repo_path: config.base_repo.clone(),
            workspace_id: workspace_id_of_worktree(&old.branch),
            branch: old.branch,
        });
    }
    Ok((workspace, rename))
}

/// Read the allocation commit before setup scripts or callers can change HEAD.
pub(crate) fn workspace_base_commit(path: &Path) -> Result<String, String> {
    git_cmd(path)
        .args(["rev-parse", "--verify", "HEAD^{commit}"])
        .run()
        .map(|out| out.stdout.trim().to_owned())
        .map_err(|error| format!("Cannot read worktree base commit: {error}"))
}

/// Create a linked worktree without a PTY session.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn create_worktree(
    state: State<'_, Arc<AppState>>,
    base_repo: String,
    branch_name: String,
    create_branch: Option<bool>,
    base_ref: Option<String>,
) -> Result<serde_json::Value, String> {
    let config = WorktreeConfig {
        task_name: branch_name.clone(),
        base_repo: base_repo.clone(),
        branch: Some(branch_name),
        create_branch: create_branch.unwrap_or(true),
    };
    let worktrees_dir =
        resolve_worktree_dir_for_repo(Path::new(&config.base_repo), &state.worktrees_dir);
    let allocation_state = Arc::clone(&state);
    let (workspace, recycled, base_commit) = tokio::task::spawn_blocking(move || {
        let (workspace, recycled) = allocate_workspace(
            &allocation_state,
            &worktrees_dir,
            &config,
            base_ref.as_deref(),
        )?;
        let base_commit = workspace_base_commit(&workspace.path)?;
        Ok::<_, String>((workspace, recycled, base_commit))
    })
    .await
    .map_err(|error| format!("Task panic: {error}"))??;

    let token = begin_warm(&workspace.path);
    if recycled.is_some() {
        finish_warm(
            &workspace.path,
            token,
            serde_json::json!({"status": "done"}),
        );
    } else {
        spawn_background_warm(
            PathBuf::from(&base_repo),
            workspace.path.clone(),
            token,
            crate::cow::warm_worktree,
        );
    }
    state.invalidate_repo_caches(&base_repo);
    let mut response = ipc_worktree_response(&workspace, &base_repo);
    response["base_commit"] = serde_json::json!(base_commit);
    response["worktree_rename"] = serde_json::json!(recycled);
    Ok(response)
}

/// Get worktrees directory path.
/// When `repo_path` is provided, resolves the effective storage strategy for the repo.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn get_worktrees_dir(
    state: State<'_, Arc<AppState>>,
    repo_path: Option<String>,
) -> String {
    match repo_path {
        Some(rp) => resolve_worktree_dir_for_repo(Path::new(&rp), &state.worktrees_dir)
            .to_string_lossy()
            .to_string(),
        None => state.worktrees_dir.to_string_lossy().to_string(),
    }
}

/// Branch labels are branch-keyed, so a removed worktree drops the label only
/// when the branch itself is gone. Recycling and `delete_branch=false` keep it.
pub(crate) fn drop_label_of_deleted_branch(repo_path: &str, outcome: &RemoveWorktreeOutcome) {
    let branch_survives = git_cmd(Path::new(repo_path))
        .args([
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{}", outcome.branch),
        ])
        .run()
        .is_ok();
    if !branch_survives {
        crate::config::remove_branch_label(repo_path, &outcome.branch);
    }
}

/// Remove one workspace's checkout by workspace id (Tauri command with cache invalidation)
///
/// `delete_branch` defaults to `false` with force and `true` otherwise.
#[cfg(feature = "desktop")]
#[tauri::command]
// Keep the independently supplied boundary fields explicit; grouping changes this contract.
#[expect(
    clippy::too_many_arguments,
    reason = "flat IPC safety-confirmation contract"
)]
pub(crate) async fn remove_worktree(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    workspace_id: String,
    delete_branch: Option<bool>,
    force: Option<bool>,
    override_lock: Option<bool>,
    expected_fingerprint: Option<String>,
    confirm_missing_checkout: Option<bool>,
    permanent_delete: Option<bool>,
) -> Result<RemoveWorktreeOutcome, String> {
    let force = force.unwrap_or(false);
    let confirm_missing_checkout = confirm_missing_checkout.unwrap_or(false);
    if force && expected_fingerprint.is_none() && !confirm_missing_checkout {
        return Err(
            "force requires expected_fingerprint from the confirmed lifecycle status".into(),
        );
    }
    let delete_branch = delete_branch.unwrap_or(!force);
    let override_lock = override_lock.unwrap_or(false);
    tracing::info!(
        source = "worktree",
        workspace_id = %workspace_id,
        repo = %repo_path,
        delete_branch = %delete_branch,
        force = %force,
        "remove_worktree command: invoked"
    );
    let script = resolve_archive_script(&repo_path);
    let repo_path_clone = repo_path.clone();
    let workspace_id_clone = workspace_id.clone();
    let proof_state = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        remove_worktree_with_presence_confirmation(
            &proof_state,
            &repo_path_clone,
            &workspace_id_clone,
            delete_branch,
            script.as_deref(),
            force,
            override_lock,
            expected_fingerprint.as_deref(),
            confirm_missing_checkout,
            permanent_delete.unwrap_or(false),
        )
    })
    .await
    .map_err(|e| format!("Task panic: {e}"))?;

    match result {
        Ok(outcome) => {
            tracing::info!(source = "worktree", workspace_id = %workspace_id, "remove_worktree command: SUCCESS — invalidating caches");
            drop_label_of_deleted_branch(&repo_path, &outcome);
            state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
                repo_path: repo_path.clone(),
                workspace_id: workspace_id.clone(),
                branch: outcome.branch.clone(),
            });
            Ok(outcome)
        }
        Err(e) => {
            tracing::error!(source = "worktree", workspace_id = %workspace_id, "remove_worktree command: FAILED — {e}");
            Err(e)
        }
    }
}

/// Tauri command: delete a local branch.
///
/// `keep_worktree` (optional, default `false`): when `true`, preserves the
/// linked worktree directory by detaching its HEAD before removing the branch
/// ref. Used by the post-merge cleanup dialog when the user unchecks the
/// "Archive/Delete worktree" step.
///
/// Async + `spawn_blocking` because the body runs `git branch -d` and may
/// remove a whole worktree directory. A plain `fn` command runs inline on the
/// IPC thread — the macOS main thread — so it froze the WebView for the length
/// of the delete. Its HTTP twin already offloaded; see
/// `docs/backend/command-threading.md`.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn delete_local_branch(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    branch_name: String,
    workspace_id: String,
    keep_worktree: Option<bool>,
    automatic: Option<bool>,
) -> Result<(), String> {
    let keep_worktree = keep_worktree.unwrap_or(false);
    {
        let repo_path = repo_path.clone();
        let branch_name = branch_name.clone();
        let workspace_id = workspace_id.clone();
        tokio::task::spawn_blocking(move || {
            let policy = automatic
                .unwrap_or(false)
                .then(|| crate::worktree_policy::policy_lock(&repo_path));
            let _policy_guard = policy.as_ref().map(|lock| lock.lock());
            if automatic.unwrap_or(false) {
                crate::worktree_policy::guard_automatic_delete(&repo_path, &workspace_id)?;
            }
            guard_suspended_workspace(Path::new(&repo_path), &workspace_id)?;
            delete_local_branch_impl(&repo_path, &branch_name, &workspace_id, keep_worktree)
        })
        .await
        .map_err(|e| format!("Task panic: {e}"))??;
    }
    if keep_worktree {
        state.invalidate_repo_caches(&repo_path);
    } else {
        // The workspace's checkout went with the branch — the sidebar row must go too.
        // `delete_local_branch_impl` refuses when the branch and the id disagree,
        // so by here `branch_name` is this workspace's own branch.
        state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
            repo_path: repo_path.clone(),
            workspace_id: workspace_id.clone(),
            branch: branch_name.clone(),
        });
    }
    Ok(())
}

#[cfg(test)]
pub(crate) static ARCHIVE_POOL_READS: std::sync::LazyLock<
    dashmap::DashMap<PathBuf, std::sync::Arc<std::sync::atomic::AtomicUsize>>,
> = std::sync::LazyLock::new(dashmap::DashMap::new);

/// Resolve TUIC's configured recycling pool against the canonical main checkout.
pub(crate) fn archive_pool_for_repo(repo_path: &Path, app_worktrees_dir: &Path) -> PathBuf {
    #[cfg(test)]
    if let Some(reads) = ARCHIVE_POOL_READS.get(repo_path) {
        reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    let root = tuic_git::git::canonical_repo_root(repo_path);
    resolve_worktree_dir_for_repo(&root, app_worktrees_dir).join("__archived")
}

/// Shared cached inventory for synchronous callers (MCP handlers, etc.).
pub(crate) fn get_worktree_paths_cached(
    state: &crate::state::AppState,
    repo_path: &str,
) -> Result<std::sync::Arc<WorktreeInventory>, String> {
    let p = repo_path.to_string();
    state
        .git_cache
        .worktree_paths
        .try_get_with(repo_path.to_string(), || {
            let pool = archive_pool_for_repo(Path::new(&p), &state.worktrees_dir);
            crate::git_reads::git_reads()
                .worktree_inventory(Path::new(&p), Some(&pool))
                .map(std::sync::Arc::new)
        })
        .map_err(|error| format!("Worktree discovery failed: {error}"))
}

/// Remove an orphan checkout by path after the shared guard. Both the desktop
/// command and the MCP `worktree_remove` call this.
pub(crate) fn remove_orphan_checkout(
    state: &AppState,
    repo_path: &str,
    worktree_path: &str,
    safe_only: bool,
    confirmed_sessions: &[String],
    expected_fingerprint: Option<&str>,
) -> Result<(), String> {
    remove_orphan_checkout_impl(
        state,
        repo_path,
        worktree_path,
        safe_only,
        confirmed_sessions,
        expected_fingerprint,
        safe_only,
    )
}

pub(crate) fn remove_orphan_checkout_explicit(
    state: &AppState,
    repo_path: &str,
    worktree_path: &str,
) -> Result<(), String> {
    remove_orphan_checkout_impl(state, repo_path, worktree_path, true, &[], None, false)
}

fn remove_orphan_checkout_impl(
    state: &AppState,
    repo_path: &str,
    worktree_path: &str,
    safe_only: bool,
    confirmed_sessions: &[String],
    expected_fingerprint: Option<&str>,
    automatic: bool,
) -> Result<(), String> {
    let policy = crate::worktree_policy::policy_lock(repo_path);
    let _policy_guard = policy.lock();
    validate_worktree_path(repo_path, worktree_path)?;
    orphan_removal_guard(
        state,
        repo_path,
        worktree_path,
        safe_only,
        confirmed_sessions,
    )?;
    let _allocation = if automatic {
        let guard = allocation_guard(Path::new(repo_path))?;
        guard_recent_allocation(Path::new(repo_path), Path::new(worktree_path))?;
        orphan_removal_guard(
            state,
            repo_path,
            worktree_path,
            safe_only,
            confirmed_sessions,
        )?;
        Some(guard)
    } else {
        None
    };

    let path = PathBuf::from(worktree_path);
    let worktree = WorktreeInfo {
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| worktree_path.to_string()),
        path,
        branch: None,
        base_repo: PathBuf::from(repo_path),
    };
    tuic_git::worktree::remove_orphan_worktree_internal(
        &worktree,
        if safe_only {
            None
        } else {
            expected_fingerprint
        },
    )?;
    state.invalidate_repo_caches(repo_path);
    Ok(())
}

/// Remove an orphan worktree by its filesystem path (detached HEAD — no branch to look up).
///
/// Safety: `worktree_path` is validated against the repo's actual worktree list to prevent
/// arbitrary directory deletion via a crafted path. Safety checks, git subprocesses,
/// and recursive deletion run on the blocking pool, not the desktop IPC thread.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn remove_orphan_worktree(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    worktree_path: String,
    safe_only: Option<bool>,
    confirmed_sessions: Option<Vec<String>>,
    expected_fingerprint: Option<String>,
) -> Result<(), String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        remove_orphan_checkout(
            &state,
            &repo_path,
            &worktree_path,
            safe_only.unwrap_or(false),
            &confirmed_sessions.unwrap_or_default(),
            expected_fingerprint.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("Task panic: {e}"))?
}

/// Repair or prune one unavailable worktree registration shown as a sidebar diagnostic.
/// The path must be a current diagnostic; prune never deletes files.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn resolve_worktree_diagnostic_cmd(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    worktree_path: String,
    action: WorktreeDiagnosticAction,
) -> Result<(), String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        resolve_worktree_diagnostic(&repo_path, &worktree_path, action)?;
        state.invalidate_repo_caches(&repo_path);
        Ok(())
    })
    .await
    .map_err(|e| format!("Task panic: {e}"))?
}

/// Reattach (create a branch in) or remove one detached checkout shown in the sidebar.
/// The path must be a current detached checkout of the repository.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn resolve_detached_worktree_cmd(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    worktree_path: String,
    action: tuic_git::detached_worktree::DetachedWorktreeAction,
    branch: Option<String>,
    allow_unreferenced_head: Option<bool>,
) -> Result<tuic_git::detached_worktree::DetachedWorktreeOutcome, String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let outcome = tuic_git::detached_worktree::resolve_detached_worktree(
            &repo_path,
            &worktree_path,
            action,
            branch.as_deref(),
            allow_unreferenced_head.unwrap_or(false),
        )?;
        state.invalidate_repo_caches(&repo_path);
        Ok(outcome)
    })
    .await
    .map_err(|e| format!("Task panic: {e}"))?
}

/// Result of switching the main worktree to a different branch.
#[derive(Clone, Serialize)]
pub(crate) struct SwitchBranchResult {
    pub(crate) success: bool,
    /// True if changes were auto-stashed before checkout
    pub(crate) stashed: bool,
    pub(crate) previous_branch: String,
    pub(crate) new_branch: String,
}

/// Switch the main worktree to a different branch.
///
/// Runs `git checkout` directly (no PTY involvement) so it's safe even when
/// terminals have editors or processes running — the caller is responsible
/// for checking terminal busy-state before invoking this.
///
/// When `stash` is true, performs `git stash push` before checkout and
/// does NOT auto-pop (the user can pop manually).
/// When `force` is true, passes `--force` to discard uncommitted changes.
/// Core logic for switching the checked-out branch. Blocking — callers wrap in
/// `spawn_blocking` when on an async runtime.
pub(crate) fn switch_branch_impl(
    state: &Arc<AppState>,
    repo_path: String,
    branch_name: String,
    force: bool,
    stash: bool,
) -> Result<SwitchBranchResult, String> {
    let base_repo = PathBuf::from(&repo_path);

    // `git checkout <ref>` has no end-of-options `--` form that keeps <ref> a
    // branch (post-`--` args become pathspecs), so validate instead — a name
    // beginning with `-` would otherwise be parsed as an option.
    crate::git::validate_branch_name(&branch_name)?;

    // Read current branch before switching
    let previous_branch = crate::git::read_branch_from_head(&base_repo).unwrap_or_default();

    if previous_branch == branch_name {
        return Ok(SwitchBranchResult {
            success: true,
            stashed: false,
            previous_branch: previous_branch.clone(),
            new_branch: previous_branch,
        });
    }

    // Check for uncommitted changes (unless force or stash)
    if !force && !stash {
        let status_out = git_cmd(&base_repo)
            .args(["status", "--porcelain"])
            .run()
            .map_err(|e| format!("Failed to check working tree status: {e}"))?;
        if !status_out.stdout.trim().is_empty() {
            return Err("dirty".to_string());
        }
    }

    // Stash if requested
    let did_stash = if stash {
        let stash_msg = format!("auto-stash before switching to {branch_name}");
        let stash_out = git_cmd(&base_repo)
            .args(["stash", "push", "-m", &stash_msg])
            .run()
            .map_err(|e| {
                crate::git_locks::describe_stale_lock(&base_repo)
                    .unwrap_or_else(|| format!("Stash failed: {e}"))
            })?;

        // "No local changes to save" means nothing was stashed
        !stash_out.stdout.contains("No local changes to save")
    } else {
        false
    };

    // Checkout
    let mut args = vec!["checkout"];
    if force {
        args.push("--force");
    }
    args.push(&branch_name);

    if let Err(e) = git_cmd(&base_repo).args(&args).run() {
        let reason = crate::git_locks::describe_stale_lock(&base_repo)
            .unwrap_or_else(|| format!("Checkout failed: {e}"));
        // The changes were stashed for the switch that did not happen: give them
        // back instead of leaving a clean tree and a forgotten stash entry.
        let note = if !did_stash {
            ""
        } else if git_cmd(&base_repo).args(["stash", "pop"]).run().is_ok() {
            " (your stashed changes were restored)"
        } else {
            " (your changes are still in the stash: run `git stash pop`)"
        };
        return Err(format!("{reason}{note}"));
    }

    state.invalidate_repo_caches(&repo_path);

    Ok(SwitchBranchResult {
        success: true,
        stashed: did_stash,
        previous_branch,
        new_branch: branch_name,
    })
}

/// Switch the checked-out branch (Tauri command).
///
/// Async + `spawn_blocking`: a checkout stashes, rewrites the working tree and
/// can wait on an index lock. Inline on the IPC thread that is a frozen WebView
/// for the whole operation — see `docs/backend/command-threading.md`.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn switch_branch(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    branch_name: String,
    force: bool,
    stash: bool,
) -> Result<SwitchBranchResult, String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        switch_branch_impl(&state, repo_path, branch_name, force, stash)
    })
    .await
    .map_err(|e| format!("Task panic: {e}"))?
}

/// Create a local branch tracking a remote branch and switch to it.
/// Equivalent to `git checkout -b <branch> origin/<branch>`.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn checkout_remote_branch(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    branch_name: String,
) -> Result<(), String> {
    let base_repo = PathBuf::from(&repo_path);
    let remote_ref = format!("origin/{branch_name}");

    git_cmd(&base_repo)
        .args(["checkout", "-b", &branch_name, &remote_ref])
        .run()
        .map_err(|e| format!("Checkout failed: {e}"))?;

    state.invalidate_repo_caches(&repo_path);
    Ok(())
}

/// Complete a pending merge by archiving or deleting the worktree.
///
/// Called after `merge_and_archive_worktree` returns `action: "pending"` (ask mode),
/// and by the auto-archive-merged sweep, which has no user in the loop at all. The
/// merge has already succeeded; this only handles the worktree cleanup.
///
/// `force` is the user's confirmation that a dirty worktree may be destroyed.
/// Without it, a worktree that is not known to be clean is left untouched and the
/// caller gets `needs_confirmation` — the same contract
/// `merge_and_archive_worktree_impl` uses, through the same gate.
///
/// Blocking — callers wrap in `spawn_blocking` when on an async runtime.
#[cfg(test)]
pub(crate) fn finalize_merged_worktree_impl(
    state: &Arc<AppState>,
    repo_path: String,
    workspace_id: String,
    action: String,
    force: bool,
) -> Result<MergeArchiveResult, String> {
    finalize_merged_worktree_impl_with_confirmation(
        state,
        repo_path,
        workspace_id,
        action,
        force,
        None,
    )
}

/// Both one-click merge cleanup and post-merge finalization use this review
/// gate. Before the merge, an unmerged commit is expected; afterwards, only
/// merged work may be cleaned up without an explicit confirmation.
fn cleanup_needs_lifecycle_confirmation(
    state: &Arc<AppState>,
    repo_path: &Path,
    workspace_id: &str,
    action: &str,
    force: bool,
    dirt: &WorktreeDirtiness,
    require_merged: bool,
) -> bool {
    if cleanup_needs_confirmation(action, force, dirt) {
        return true;
    }
    if force || (action != "archive" && action != ARCHIVE_AND_DROP_BRANCH && action != "delete") {
        return false;
    }
    let preview = inspect_worktree_removal(state, repo_path, workspace_id);
    preview.lifecycle.removal_safety != WorkspaceRemovalSafety::Safe
        || !preview.live_sessions.is_empty()
        || preview.lifecycle.commit_status == WorkspaceCommitStatus::Unknown
        || (require_merged && preview.lifecycle.commit_status != WorkspaceCommitStatus::Merged)
}

/// An agent peer that created a worktree through MCP owns it until it exits: its
/// processes can run there from any cwd, so only the creator removes it while alive.
/// Two file reads and a map lookup; the archive clock asks this before any git command.
pub(crate) fn live_creator_refusal(state: &AppState, checkout: &Path) -> Option<String> {
    let creator = tuic_git::worktree::worktree_creator_session(checkout)?;
    state.live_pty_for_peer(&creator)?;
    Some(format!(
        "Automatic cleanup waits for creator session {creator} to exit"
    ))
}

fn guard_live_creator(state: &AppState, repo: &Path, workspace_id: &str) -> Result<(), String> {
    let workspace = resolve_workspace(repo, workspace_id)?;
    live_creator_refusal(state, Path::new(&workspace.path)).map_or(Ok(()), Err)
}

/// Archive the checkout and drop its branch (recovery ref kept). Only the
/// unattended merged-worktree sweep asks for it; plain "archive" keeps the branch.
pub(crate) const ARCHIVE_AND_DROP_BRANCH: &str = "archive_and_drop_branch";

#[cfg(test)]
thread_local! {
    pub(crate) static BEFORE_AUTOMATIC_ARCHIVE: std::cell::Cell<Option<std::sync::mpsc::Sender<()>>> =
        const { std::cell::Cell::new(None) };
}

pub(crate) fn finalize_merged_worktree_impl_with_confirmation(
    state: &Arc<AppState>,
    repo_path: String,
    workspace_id: String,
    action: String,
    force: bool,
    expected_fingerprint: Option<&str>,
) -> Result<MergeArchiveResult, String> {
    let policy = (action == ARCHIVE_AND_DROP_BRANCH)
        .then(|| crate::worktree_policy::policy_lock(&repo_path));
    let _policy_guard = policy.as_ref().map(|lock| lock.lock());
    let script = resolve_archive_script(&repo_path);
    let base_repo = std::path::PathBuf::from(&repo_path);
    guard_suspended_workspace(&base_repo, &workspace_id)?;
    if let Some(expected) = expected_fingerprint {
        let workspace = resolve_any_workspace(&base_repo, &workspace_id)?;
        if dirty_fingerprint_at(Path::new(&workspace.path))?.0 != expected {
            return Err(
                "Worktree state changed since confirmation; review it before cleanup".into(),
            );
        }
    }

    let dirt = worktree_dirtiness(&base_repo, &workspace_id);
    if cleanup_needs_lifecycle_confirmation(
        state,
        &base_repo,
        &workspace_id,
        &action,
        force,
        &dirt,
        true,
    ) {
        return Ok(MergeArchiveResult {
            merged: true, // The merge itself already happened; only cleanup stopped.
            action: "needs_confirmation".to_string(),
            archive_path: None,
            commits_ahead: 0,
            worktree_dirty: dirt.is_dirty(),
            branch_delete_warning: None,
        });
    }

    match action.as_str() {
        "archive" | ARCHIVE_AND_DROP_BRANCH => {
            // Same merged test as the badge and the checklist; read before the move.
            let outside =
                tuic_git::worktree::workspace_commits_outside_default(&base_repo, &workspace_id);
            // Read the branch off the record BEFORE the directory moves: archiving
            // takes the worktree out of `git worktree list`, after which the id
            // resolves to nothing and the removal event would have no branch to
            // show. Resolution here is also still safe to fail — nothing has been
            // mutated yet.
            let branch = resolve_workspace(&base_repo, &workspace_id)?.branch;
            // A squash merge leaves the commits outside the default branch, but
            // the archive keeps a recovery ref at the tip either way.
            let integrated = outside.as_ref().is_ok_and(|(_, count)| *count == 0)
                || (action == ARCHIVE_AND_DROP_BRANCH
                    && inspect_workspace_lifecycle(state, &base_repo, &workspace_id)
                        .content_integration_proof(&base_repo, &branch)
                        .is_some());
            let archive_path = if action == ARCHIVE_AND_DROP_BRANCH {
                guard_live_creator(state, &base_repo, &workspace_id)?;
                #[cfg(test)]
                BEFORE_AUTOMATIC_ARCHIVE.with(|hook| {
                    if let Some(ready) = hook.take() {
                        ready.send(()).unwrap();
                    }
                });
                archive_worktree_automatic(&base_repo, &workspace_id, script.as_deref(), |path| {
                    if crate::worktree_policy::is_kept(&repo_path, path)? {
                        return Err("Worktree kept by the shared cleanup policy".into());
                    }
                    Ok(())
                })?
            } else {
                archive_worktree(&base_repo, &workspace_id, script.as_deref())?
            };
            let branch_delete_warning = if action == ARCHIVE_AND_DROP_BRANCH && integrated {
                tuic_git::worktree::retire_archived_branch(
                    &base_repo,
                    Path::new(&archive_path),
                    &branch,
                )
                .err()
            } else {
                None
            };
            // Archiving moves the worktree out of the repo — as far as the sidebar
            // is concerned the row is gone, same as a delete.
            state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
                repo_path: repo_path.clone(),
                workspace_id: workspace_id.clone(),
                branch,
            });
            Ok(MergeArchiveResult {
                merged: true,
                action: "archived".to_string(),
                archive_path: Some(archive_path),
                // The merge already happened in the "pending" call that preceded
                // this one; its pre-flight numbers were reported there.
                commits_ahead: 0,
                worktree_dirty: dirt.is_dirty(),
                branch_delete_warning,
            })
        }
        "delete" => {
            let outcome = remove_worktree_by_workspace_id_with_confirmation(
                state,
                &repo_path,
                &workspace_id,
                true,
                script.as_deref(),
                force,
                false,
                expected_fingerprint,
            )?;
            state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
                repo_path: repo_path.clone(),
                workspace_id: workspace_id.clone(),
                branch: outcome.branch,
            });
            Ok(MergeArchiveResult {
                merged: true,
                action: "deleted".to_string(),
                archive_path: None,
                commits_ahead: 0,
                worktree_dirty: dirt.is_dirty(),
                branch_delete_warning: outcome.branch_delete_warning,
            })
        }
        _ => Err(format!(
            "Unknown action '{action}': expected 'archive' or 'delete'"
        )),
    }
}

/// Finalize a pending merge by archiving/deleting the worktree (Tauri command).
///
/// Async + `spawn_blocking`: archiving moves a directory and deleting removes
/// one, both unbounded. `finalize_merged_worktree_http` already offloaded, so
/// the same work froze the WebView over IPC and not over HTTP — the drift
/// `docs/backend/command-threading.md` exists to prevent.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn finalize_merged_worktree(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    workspace_id: String,
    action: String,
    force: Option<bool>,
    expected_fingerprint: Option<String>,
) -> Result<MergeArchiveResult, String> {
    if force.unwrap_or(false) && expected_fingerprint.is_none() {
        return Err(
            "force requires expected_fingerprint from the confirmed lifecycle status".into(),
        );
    }
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        finalize_merged_worktree_impl_with_confirmation(
            &state,
            repo_path,
            workspace_id,
            action,
            force.unwrap_or(false),
            expected_fingerprint.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("Task panic: {e}"))?
}

/// Merge a worktree branch into a target branch, then archive or delete the worktree.
///
/// Steps:
/// 1. `git checkout <target_branch>` (in the base repo)
/// 2. `git merge <source_branch>` (in the base repo)
/// 3. Based on `after_merge`: archive (move dir) or delete (remove worktree + branch)
///
/// Blocking — callers wrap in `spawn_blocking` when on an async runtime.
#[cfg(test)]
pub(crate) fn merge_and_archive_worktree_impl(
    state: &Arc<AppState>,
    repo_path: String,
    branch_name: String,
    workspace_id: String,
    target_branch: String,
    after_merge: String,
    force: bool,
) -> Result<MergeArchiveResult, String> {
    merge_and_archive_worktree_impl_with_confirmation(
        state,
        repo_path,
        branch_name,
        workspace_id,
        target_branch,
        after_merge,
        force,
        None,
    )
}

// Keep the independently supplied boundary fields explicit; grouping changes this contract.
#[expect(
    clippy::too_many_arguments,
    reason = "flat IPC safety-confirmation contract"
)]
pub(crate) fn merge_and_archive_worktree_impl_with_confirmation(
    state: &Arc<AppState>,
    repo_path: String,
    branch_name: String,
    workspace_id: String,
    target_branch: String,
    after_merge: String,
    force: bool,
    expected_fingerprint: Option<&str>,
) -> Result<MergeArchiveResult, String> {
    // Both names reach `git checkout` / `git merge` as bare arguments: a leading
    // `-` would parse as an option (`-f` discards the base checkout's edits).
    crate::git::validate_branch_name(&target_branch)?;
    crate::git::validate_branch_name(&branch_name)?;
    let script = resolve_archive_script(&repo_path);
    let base_repo = PathBuf::from(&repo_path);
    if after_merge == "archive" || after_merge == "delete" {
        guard_suspended_workspace(&base_repo, &workspace_id)?;
    }
    if let Some(expected) = expected_fingerprint {
        let workspace = resolve_any_workspace(&base_repo, &workspace_id)?;
        if dirty_fingerprint_at(Path::new(&workspace.path))?.0 != expected {
            return Err(
                "Worktree state changed since confirmation; review it before cleanup".into(),
            );
        }
    }

    // 0. Pre-flight: would the cleanup take uncommitted work with it? Both
    //    "archive" and "delete" end in `git worktree remove --force`, so any
    //    worktree not known to be clean must be confirmed first — whether or not
    //    the branch carries commits. `commits_ahead` is reported alongside so the
    //    dialog can also say that an empty branch's merge would be a no-op.
    let preflight = merge_preflight(&repo_path, &branch_name, &workspace_id, &target_branch);
    if cleanup_needs_lifecycle_confirmation(
        state,
        &base_repo,
        &workspace_id,
        &after_merge,
        force,
        &preflight.worktree_dirty,
        false,
    ) {
        return Ok(MergeArchiveResult {
            merged: false,
            action: "needs_confirmation".to_string(),
            archive_path: None,
            commits_ahead: preflight.commits_ahead,
            worktree_dirty: preflight.worktree_dirty.is_dirty(),
            branch_delete_warning: None,
        });
    }

    // 1. Ensure we're on the target branch in the base repo
    git_cmd(&base_repo)
        .args(["checkout", &target_branch])
        .run()
        .map_err(|e| {
            crate::git_locks::describe_stale_lock(&base_repo)
                .unwrap_or_else(|| format!("Failed to checkout {target_branch}: {e}"))
        })?;

    // 2. Apply the explicit UI merge policy, not a second parser for mergeOptions.
    if let Err(e) = git_cmd(&base_repo)
        .args(["merge", &branch_name, "--no-edit"])
        .args([crate::git_cli::requested_merge_ff_policy(&base_repo)])
        .run()
    {
        return Err(finish_failed_git_operation_after_abort(
            &base_repo,
            "merge",
            "Merge failed",
            e,
        ));
    }

    // 3. Handle the worktree based on after_merge setting
    let MergePreflight {
        commits_ahead,
        worktree_dirty,
    } = preflight;
    let worktree_dirty = worktree_dirty.is_dirty();
    match after_merge.as_str() {
        "archive" => {
            // Before the move, for the same reason as in `finalize_merged_worktree_impl`:
            // an archived worktree no longer resolves by id. `branch_name` is the
            // merge subject the caller named, which is not necessarily what this
            // workspace has checked out — the record is.
            let branch = resolve_workspace(&base_repo, &workspace_id)?.branch;
            let archive_path = archive_worktree(&base_repo, &workspace_id, script.as_deref())?;
            // Archiving moves the worktree out of the repo — as far as the sidebar
            // is concerned the row is gone, same as a delete.
            state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
                repo_path: repo_path.clone(),
                workspace_id: workspace_id.clone(),
                branch,
            });
            Ok(MergeArchiveResult {
                merged: true,
                action: "archived".to_string(),
                archive_path: Some(archive_path),
                commits_ahead,
                worktree_dirty,
                branch_delete_warning: None,
            })
        }
        "delete" => {
            let outcome = remove_worktree_by_workspace_id_with_confirmation(
                state,
                &repo_path,
                &workspace_id,
                true,
                script.as_deref(),
                force,
                false,
                expected_fingerprint,
            )?;
            state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
                repo_path: repo_path.clone(),
                workspace_id: workspace_id.clone(),
                branch: outcome.branch,
            });
            Ok(MergeArchiveResult {
                merged: true,
                action: "deleted".to_string(),
                archive_path: None,
                commits_ahead,
                worktree_dirty,
                branch_delete_warning: outcome.branch_delete_warning,
            })
        }
        _ => {
            // "ask" — merge succeeded, let frontend decide what to do next
            state.invalidate_repo_caches(&repo_path);
            Ok(MergeArchiveResult {
                merged: true,
                action: "pending".to_string(),
                archive_path: None,
                commits_ahead,
                worktree_dirty,
                branch_delete_warning: None,
            })
        }
    }
}

/// Merge a worktree branch into a target branch, then archive/delete (Tauri command).
///
/// `force` skips the pre-flight guard that refuses to clean up a branch carrying no
/// commits while its worktree is dirty. The frontend sets it after the user confirms.
#[cfg(feature = "desktop")]
#[tauri::command]
// Keep the independently supplied boundary fields explicit; grouping changes this contract.
#[expect(
    clippy::too_many_arguments,
    reason = "flat IPC safety-confirmation contract"
)]
pub(crate) async fn merge_and_archive_worktree(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    branch_name: String,
    workspace_id: String,
    target_branch: String,
    after_merge: String,
    force: Option<bool>,
    expected_fingerprint: Option<String>,
) -> Result<MergeArchiveResult, String> {
    if force.unwrap_or(false) && expected_fingerprint.is_none() {
        return Err(
            "force requires expected_fingerprint from the confirmed lifecycle status".into(),
        );
    }
    let state = Arc::clone(&state);
    tokio::task::spawn_blocking(move || {
        merge_and_archive_worktree_impl_with_confirmation(
            &state,
            repo_path,
            branch_name,
            workspace_id,
            target_branch,
            after_merge,
            force.unwrap_or(false),
            expected_fingerprint.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("Task panic: {e}"))?
}

pub(crate) fn workspace_lifecycle_for_client(
    state: &Arc<AppState>,
    repo: &Path,
    workspace_id: &str,
) -> WorktreeRemovalPreview {
    let mut preview = inspect_worktree_removal(state, repo, workspace_id);
    state
        .archive_refusals
        .project(repo, workspace_id, &mut preview);
    preview
}

// --- Tauri wrappers over tuic_git::worktree ---

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn check_worktree_dirty(
    repo_path: String,
    workspace_id: String,
) -> Result<bool, String> {
    tuic_git::worktree::check_worktree_dirty(repo_path, workspace_id)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn get_workspace_lifecycle(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    workspace_id: String,
) -> Result<WorktreeRemovalPreview, String> {
    let state = Arc::clone(&state);
    tokio::task::spawn_blocking(move || {
        Ok(workspace_lifecycle_for_client(
            &state,
            Path::new(&repo_path),
            &workspace_id,
        ))
    })
    .await
    .map_err(|e| format!("workspace lifecycle task failed: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) fn get_worktree_paths(
    repo_path: String,
) -> Result<HashMap<String, WorkspaceWorktree>, String> {
    // Do not expose the Git registration between allocation and durable creator publication.
    let _publication = allocation_guard(Path::new(&repo_path))?;
    let pool = archive_pool_for_repo(
        Path::new(&repo_path),
        &crate::config::config_dir().join("worktrees"),
    );
    let mut inventory = tuic_git::worktree::get_worktree_inventory_raw(&repo_path, Some(&pool))?;
    attach_warm_statuses(&mut inventory.worktree_paths);
    Ok(inventory.worktree_paths)
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn detect_orphan_worktrees(repo_path: String) -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(move || {
        tuic_git::worktree::detect_orphan_worktrees_blocking(repo_path)
    })
    .await
    .map_err(|e| format!("orphan worktree detection task failed: {e}"))?
}

/// A detached checkout's removal verdict, plus the sessions working in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct OrphanCleanupReview {
    #[serde(flatten)]
    pub assessment: tuic_git::worktree::OrphanCleanupAssessment,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub live_sessions: Vec<WorktreeLiveSession>,
}

fn live_session_reason(sessions: &[WorktreeLiveSession]) -> String {
    let names: Vec<&str> = sessions.iter().map(|s| s.name.as_str()).collect();
    format!("live session: {}", names.join(", "))
}

/// Git safety plus the session registry: an orphan checkout a session still
/// works in is never safe to remove without a human review. A checkout that
/// is already gone holds no work, so its stale sessions do not block.
pub(crate) fn orphan_cleanup_safety_with_sessions(
    state: &AppState,
    repo_path: &str,
    worktree_path: &str,
) -> Result<(), String> {
    tuic_git::worktree::orphan_cleanup_safety(repo_path, worktree_path)?;
    let path = Path::new(worktree_path);
    if !path.exists() {
        return Ok(());
    }
    let live = live_sessions_in(state, path);
    if live.is_empty() {
        Ok(())
    } else {
        Err(live_session_reason(&live))
    }
}

/// The removal guard both transports share. A safe-only removal needs the full
/// verdict. A review-confirmed one (`safe_only` false) needs no sessions beyond
/// those the user saw in the dialog: one that started since was never reviewed.
pub(crate) fn orphan_removal_guard(
    state: &AppState,
    repo_path: &str,
    worktree_path: &str,
    safe_only: bool,
    confirmed_sessions: &[String],
) -> Result<(), String> {
    if crate::worktree_policy::is_kept(repo_path, worktree_path)? {
        return Err("Worktree kept by the shared cleanup policy".into());
    }
    guard_suspended_users(Path::new(worktree_path))?;
    if safe_only {
        return orphan_cleanup_safety_with_sessions(state, repo_path, worktree_path);
    }
    let path = Path::new(worktree_path);
    if !path.exists() {
        return Ok(());
    }
    let unseen: Vec<WorktreeLiveSession> = live_sessions_in(state, path)
        .into_iter()
        .filter(|session| !confirmed_sessions.contains(&session.session_id))
        .collect();
    if unseen.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{}; not part of the confirmed removal",
            live_session_reason(&unseen)
        ))
    }
}

pub(crate) fn assess_orphan_cleanup_with_sessions(
    state: &AppState,
    repo_path: &str,
) -> Result<Vec<OrphanCleanupReview>, String> {
    let mut assessments = Vec::new();
    for entry in tuic_git::worktree::assess_orphan_worktrees(repo_path)? {
        if !crate::worktree_policy::is_kept(repo_path, &entry.path)? {
            assessments.push(entry);
        }
    }
    Ok(assessments
        .into_iter()
        .map(|mut assessment| {
            let live_sessions = if Path::new(&assessment.path).exists() {
                live_sessions_in(state, Path::new(&assessment.path))
            } else {
                Vec::new()
            };
            if !live_sessions.is_empty() {
                assessment.safe = false;
                let live = live_session_reason(&live_sessions);
                assessment.reason = Some(match assessment.reason.take() {
                    Some(reason) => format!("{reason}; {live}"),
                    None => live,
                });
            }
            OrphanCleanupReview {
                assessment,
                live_sessions,
            }
        })
        .collect())
}

pub(crate) async fn assess_orphan_cleanup_internal(
    state: Arc<AppState>,
    repo_path: String,
) -> Result<Vec<OrphanCleanupReview>, String> {
    tokio::task::spawn_blocking(move || assess_orphan_cleanup_with_sessions(&state, &repo_path))
        .await
        .map_err(|error| format!("orphan cleanup assessment task failed: {error}"))?
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn assess_orphan_cleanup(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
) -> Result<Vec<OrphanCleanupReview>, String> {
    assess_orphan_cleanup_internal(state.inner().clone(), repo_path).await
}

#[derive(Clone)]
pub(crate) struct PendingOrphanCleanup {
    generation: String,
    paths: Vec<String>,
    checkouts: Arc<[crate::worktree_policy::KeepCheckout]>,
    answer: Option<bool>,
    keeping: bool,
    /// The dialog has ended. A Keep stays readable for other clients that still
    /// show it, but nothing is left to answer.
    settled: bool,
}

pub(crate) fn begin_orphan_cleanup_internal(
    state: &AppState,
    repo_path: &str,
    paths: Vec<String>,
) -> Result<String, String> {
    let paths: Vec<_> = paths
        .iter()
        .map(|path| tuic_core::path_spelling::portable_spelling(path))
        .collect();
    let current = tuic_git::worktree::assess_orphan_worktrees(repo_path)?;
    if paths.is_empty()
        || paths.iter().any(|path| {
            !current
                .iter()
                .any(|entry| tuic_core::path_spelling::portable_spelling(&entry.path) == *path)
        })
    {
        return Err("Pending cleanup must list current orphan worktrees".into());
    }
    if paths
        .iter()
        .any(|path| crate::worktree_policy::is_kept(repo_path, path).unwrap_or(true))
    {
        return Err("Worktree kept by the shared cleanup policy".into());
    }
    let checkouts = paths
        .iter()
        .cloned()
        .map(crate::worktree_policy::KeepCheckout::new)
        .collect::<Result<Arc<[_]>, _>>()?;
    let entry = state.pending_orphan_cleanup.entry(repo_path.to_owned());
    if let Entry::Occupied(current) = &entry
        && (!current.get().settled || current.get().keeping)
    {
        return if current.get().paths == paths {
            Ok(current.get().generation.clone())
        } else {
            Err("A different orphan cleanup is already pending".into())
        };
    }
    let generation = uuid::Uuid::new_v4().to_string();
    entry.insert(PendingOrphanCleanup {
        generation: generation.clone(),
        paths,
        checkouts,
        answer: None,
        keeping: false,
        settled: false,
    });
    Ok(generation)
}

pub(crate) fn answer_orphan_cleanup_internal(
    state: &AppState,
    repo_path: &str,
    remove: bool,
) -> Result<(), String> {
    let pending = state
        .pending_orphan_cleanup
        .get(repo_path)
        .filter(|entry| !entry.settled)
        .ok_or("No pending orphan cleanup for this repository")?
        .value()
        .clone();
    if remove {
        for path in &pending.paths {
            orphan_cleanup_safety_with_sessions(state, repo_path, path)?;
        }
    }
    if !remove {
        return keep_pending_orphan_cleanup(state, repo_path, &pending.generation, false);
    }
    let mut current = orphan_cleanup_entry(state, repo_path, &pending.generation)?;
    if current.get().settled || current.get().answer.is_some() {
        return Err("Orphan cleanup already has an answer or is closed".into());
    }
    current.get_mut().answer = Some(true);
    Ok(())
}

fn orphan_cleanup_entry<'a>(
    state: &'a AppState,
    repo_path: &str,
    generation: &str,
) -> Result<dashmap::mapref::entry::OccupiedEntry<'a, String, PendingOrphanCleanup>, String> {
    match state.pending_orphan_cleanup.entry(repo_path.to_owned()) {
        Entry::Occupied(entry) if entry.get().generation == generation => {
            if entry.get().keeping {
                return Err("Keep is already in progress; retry after it finishes".into());
            }
            Ok(entry)
        }
        _ => Err("Orphan cleanup review changed; refresh to review again".into()),
    }
}

fn keep_pending_orphan_cleanup(
    state: &AppState,
    repo_path: &str,
    generation: &str,
    settle: bool,
) -> Result<(), String> {
    let checkouts = {
        let mut current = orphan_cleanup_entry(state, repo_path, generation)?;
        let entry = current.get_mut();
        if !settle && (entry.settled || entry.answer.is_some()) {
            return Err("Orphan cleanup already has an answer".into());
        }
        if entry.answer == Some(false) {
            entry.settled |= settle;
            return Ok(());
        }
        entry.keeping = true;
        Arc::clone(&entry.checkouts)
    };
    // Reserve the review, not its map shard, while validating and writing Keep.
    let result = crate::worktree_policy::keep_detached_checkouts(repo_path, &checkouts);
    let Entry::Occupied(mut current) = state.pending_orphan_cleanup.entry(repo_path.to_owned())
    else {
        return Err("Orphan cleanup review changed; refresh to review again".into());
    };
    if current.get().generation != generation {
        return Err("Orphan cleanup review changed; refresh to review again".into());
    }
    match result {
        Ok(()) => {
            let entry = current.get_mut();
            entry.keeping = false;
            entry.answer = Some(false);
            entry.settled = settle;
            Ok(())
        }
        Err(error) => {
            if matches!(error, crate::worktree_policy::KeepError::Stale) {
                current.remove();
            } else {
                let entry = current.get_mut();
                entry.keeping = false;
                // A failed human dismissal stays retryable, but must not block
                // a fresh review when the set of orphan paths changes.
                entry.settled |= settle;
            }
            Err(error.into())
        }
    }
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn begin_orphan_cleanup(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    paths: Vec<String>,
) -> Result<String, String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || begin_orphan_cleanup_internal(&state, &repo_path, paths))
        .await
        .map_err(|error| format!("orphan cleanup registration task failed: {error}"))?
}

pub(crate) fn pending_orphan_cleanup_answer_internal(
    state: &AppState,
    repo_path: &str,
    generation: &str,
) -> Result<Option<bool>, String> {
    state
        .pending_orphan_cleanup
        .get(repo_path)
        .filter(|entry| entry.generation == generation)
        .map(|entry| entry.answer)
        .ok_or_else(|| "Orphan cleanup review changed; refresh to review again".into())
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn pending_orphan_cleanup_answer(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    generation: String,
) -> Result<Option<bool>, String> {
    pending_orphan_cleanup_answer_internal(&state, &repo_path, &generation)
}

pub(crate) fn clear_orphan_cleanup_internal(
    state: &AppState,
    repo_path: &str,
    generation: &str,
    kept: bool,
) -> Result<(), String> {
    if kept {
        return keep_pending_orphan_cleanup(state, repo_path, generation, true);
    }
    let current = orphan_cleanup_entry(state, repo_path, generation)?;
    if current.get().settled || current.get().answer == Some(false) {
        return Err("Orphan cleanup no longer permits removal; refresh to review again".into());
    }
    current.remove();
    Ok(())
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn clear_orphan_cleanup(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    generation: String,
    kept: bool,
) -> Result<(), String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        clear_orphan_cleanup_internal(&state, &repo_path, &generation, kept)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn generate_worktree_name_cmd(existing_names: Vec<String>) -> String {
    tuic_git::worktree::generate_worktree_name_cmd(existing_names)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn generate_clone_branch_name_cmd(
    source_branch: String,
    existing_names: Vec<String>,
) -> String {
    tuic_git::worktree::generate_clone_branch_name_cmd(source_branch, existing_names)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn list_local_branches(repo_path: String) -> Result<Vec<String>, String> {
    tuic_git::worktree::list_local_branches(repo_path)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn list_base_ref_options(repo_path: String) -> Result<Vec<BaseRefOption>, String> {
    tuic_git::worktree::list_base_ref_options(repo_path)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn run_setup_script(script: String, cwd: String) -> Result<serde_json::Value, String> {
    tuic_git::worktree::run_setup_script(script, cwd)
}

#[cfg(test)]
#[path = "worktree_keep_branch_removal_tests.rs"]
mod keep_branch_removal_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorktreeStorage;
    use std::fs;
    use tempfile::TempDir;
    use tuic_git::test_fixtures::{
        base_branch_of, dirty_worktree_with, setup_test_repo, worktree_with,
    };

    fn setup_orphan_repo() -> TempDir {
        tuic_git::test_fixtures::setup_test_repo_at(
            TempDir::new_in(tuic_test_support::non_temporary_fixture_root()).unwrap(),
        )
    }

    // Catches: a cached proof for another branch/tip (or a miss) invents merged status.
    #[test]
    fn listing_pr_proof_requires_matching_definitive_cached_answer() {
        let repo = tempfile::tempdir().unwrap();
        let path = repo.path();
        assert!(!merged_github_pr_proves_tip_cached(path, "branch", "tip"));
        PR_PROOFS.insert((path.to_path_buf(), "branch".into(), "tip".into()), true);
        assert!(merged_github_pr_proves_tip_cached(path, "branch", "tip"));
        assert!(!merged_github_pr_proves_tip_cached(path, "other", "tip"));
        assert!(!merged_github_pr_proves_tip_cached(
            path, "branch", "new-tip"
        ));
        PR_PROOFS.insert((path.to_path_buf(), "branch".into(), "tip".into()), false);
        assert!(!merged_github_pr_proves_tip_cached(path, "branch", "tip"));
    }

    // Catches: every sidebar refresh re-running `gh api graphql` per unmerged branch
    // once answered definitively; the 60 s failure window is `failed_lookup_is_cached_briefly`.
    #[test]
    fn pr_proof_monitoring_reuses_definitive_answers_1491() {
        let cache = moka::sync::Cache::builder().max_capacity(8).build();
        let failures = moka::sync::Cache::builder().max_capacity(8).build();
        let repo = Path::new("/repo");
        let calls = std::cell::Cell::new(0);
        let ask = |tip: &str, answer: Option<bool>| {
            cached_pr_proof(&cache, &failures, repo, "branch", tip, || {
                calls.set(calls.get() + 1);
                answer
            })
        };
        assert!(ask("tip", Some(true)));
        assert!(ask("tip", None));
        assert_eq!(calls.get(), 1, "the answer was reused");
        assert!(!ask("newer-tip", Some(false)));
        assert_eq!(calls.get(), 2);
    }

    // Catches accepting an empty or unregistered orphan list after weakening
    // the validation OR: neither request may create an actionable dialog.
    #[test]
    fn cleanup_rejects_empty_and_unknown_paths_1488() {
        let repo = setup_test_repo();
        assert!(
            repo.path().canonical_path().unwrap().starts_with(
                tuic_test_support::test_temp_root()
                    .canonical_path()
                    .unwrap()
            )
        );
        let state = crate::state::tests_support::make_test_app_state();
        let path = repo.path().to_string_lossy();
        for paths in [
            vec![],
            vec![repo.path().join("unknown").to_string_lossy().into_owned()],
        ] {
            assert!(begin_orphan_cleanup_internal(&state, &path, paths).is_err());
            assert!(state.pending_orphan_cleanup.get(path.as_ref()).is_none());
        }
    }

    // Catches replacing a client's answer because the paths are unchanged:
    // answer.is_some alone must forbid a second answer.
    #[test]
    fn cleanup_cannot_overwrite_an_existing_answer_1488() {
        let state = crate::state::tests_support::make_test_app_state();
        let repo = setup_test_repo();
        let repo_path = repo.path().to_str().unwrap();
        pending_cleanup(&state, repo_path);
        answer_orphan_cleanup_internal(&state, repo_path, false).unwrap();
        assert!(answer_orphan_cleanup_internal(&state, repo_path, false).is_err());
        assert_eq!(pending_answer(&state, repo_path), Some(false));
    }

    fn pending_cleanup(state: &AppState, repo: &str) -> String {
        let checkout = Path::new(repo).join("orphan");
        if !checkout.is_dir() {
            crate::git_cli::git_cmd(Path::new(repo))
                .args(["worktree", "add", "--detach", checkout.to_str().unwrap()])
                .run()
                .unwrap();
        }
        let path = crate::git_reads::git_reads()
            .worktree_inventory(Path::new(repo), None)
            .unwrap()
            .detached_worktrees
            .into_iter()
            .find(|worktree| worktree.directory_name == "orphan")
            .unwrap()
            .path;
        let checkouts =
            Arc::from([crate::worktree_policy::KeepCheckout::new(path.clone()).unwrap()]);
        let generation = uuid::Uuid::new_v4().to_string();
        state.pending_orphan_cleanup.insert(
            repo.to_string(),
            PendingOrphanCleanup {
                generation: generation.clone(),
                paths: vec![path],
                checkouts,
                answer: None,
                keeping: false,
                settled: false,
            },
        );
        generation
    }

    // Catches: writing the first lease before rejecting the replaced second
    // checkout, or keeping its stale identity when a fresh dialog opens.
    #[test]
    fn orphan_keep_rejects_entire_stale_set_and_allows_fresh_review() {
        let config = TempDir::new_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        for clear in [true, false] {
            let repo = setup_orphan_repo();
            let state = crate::state::tests_support::make_test_app_state();
            let repo_path = repo.path().to_str().unwrap();
            let root = repo.path().canonical_path().unwrap();
            let git = |args: &[&str]| git_cmd(repo.path()).args(args).run().unwrap();
            let paths = ["first", "second"].map(|name| {
                let path = root.join(name);
                let path = tuic_core::path_spelling::portable_spelling(path.to_str().unwrap());
                git(&["worktree", "add", "--detach", &path]);
                path
            });
            let apply = |generation: &str| {
                if clear {
                    clear_orphan_cleanup_internal(&state, repo_path, generation, true)
                } else {
                    answer_orphan_cleanup_internal(&state, repo_path, false)
                }
            };
            let generation =
                begin_orphan_cleanup_internal(&state, repo_path, paths.to_vec()).unwrap();
            let moved = root.join("moved-second");
            git(&["worktree", "move", &paths[1], moved.to_str().unwrap()]);
            git(&["worktree", "add", "--detach", &paths[1]]);
            assert_eq!(
                apply(&generation).unwrap_err(),
                "Checkout changed or moved; refresh before changing Keep"
            );
            assert_eq!(pending_answer(&state, repo_path), None);
            for path in &paths {
                assert!(!crate::worktree_policy::is_kept(repo_path, path).unwrap());
            }
            let fresh = begin_orphan_cleanup_internal(&state, repo_path, paths.to_vec()).unwrap();
            assert_ne!(generation, fresh);
            for kept in [true, false] {
                assert!(
                    clear_orphan_cleanup_internal(&state, repo_path, &generation, kept).is_err()
                );
            }
            assert!(
                pending_orphan_cleanup_answer_internal(&state, repo_path, &generation).is_err()
            );
            assert_eq!(
                pending_orphan_cleanup_answer_internal(&state, repo_path, &fresh).unwrap(),
                None
            );
            for path in &paths {
                assert!(!crate::worktree_policy::is_kept(repo_path, path).unwrap());
            }
            apply(&fresh).unwrap();
            assert_eq!(pending_answer(&state, repo_path), Some(false));
            for path in &paths {
                assert!(crate::worktree_policy::is_human_kept(repo_path, path).unwrap());
            }
        }
    }

    // Catches a failed human Keep dropping the reviewed generation under allocation contention.
    #[test]
    fn orphan_keep_can_retry_after_allocation_contention() {
        let config = TempDir::new_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let repo = setup_orphan_repo();
        let repo_path = repo.path().to_str().unwrap();
        let state = crate::state::tests_support::make_test_app_state();
        let checkout = repo.path().join("orphan");
        git_cmd(repo.path())
            .args(["worktree", "add", "--detach", checkout.to_str().unwrap()])
            .run()
            .unwrap();
        let path = tuic_core::path_spelling::portable_spelling(
            checkout.canonical_path().unwrap().to_str().unwrap(),
        );
        let generation =
            begin_orphan_cleanup_internal(&state, repo_path, vec![path.clone()]).unwrap();
        let allocation = allocation_guard(repo.path()).unwrap();

        let error =
            clear_orphan_cleanup_internal(&state, repo_path, &generation, true).unwrap_err();
        assert!(error.contains("in progress"), "{error}");
        assert_eq!(
            pending_orphan_cleanup_answer_internal(&state, repo_path, &generation).unwrap(),
            None
        );
        assert!(!crate::worktree_policy::is_kept(repo_path, &path).unwrap());

        drop(allocation);
        clear_orphan_cleanup_internal(&state, repo_path, &generation, true).unwrap();
        assert_eq!(
            pending_orphan_cleanup_answer_internal(&state, repo_path, &generation).unwrap(),
            Some(false)
        );
        assert!(crate::worktree_policy::is_human_kept(repo_path, &path).unwrap());
    }

    fn pending_answer(state: &AppState, repo: &str) -> Option<bool> {
        state
            .pending_orphan_cleanup
            .get(repo)
            .and_then(|entry| entry.answer)
    }

    // Catches: clear deleting the entry after a Keep, so a second client that shows the
    // same dialog polls null, keeps counting down and removes the worktree (1289-27f8).
    #[test]
    fn clearing_a_kept_cleanup_leaves_the_keep_visible_to_other_clients() {
        let state = crate::state::tests_support::make_test_app_state();
        let repo = setup_test_repo();
        let repo_path = repo.path().to_str().unwrap();
        let generation = pending_cleanup(&state, repo_path);

        clear_orphan_cleanup_internal(&state, repo_path, &generation, true).unwrap();

        assert_eq!(pending_answer(&state, repo_path), Some(false));
    }

    // Catches: a Keep left on the shared entry turning every later answer into
    // "changed while it was being answered", so an agent could never remove the
    // orphan that had since become clean (orphan-dialog-repeats).
    #[test]
    fn answering_a_dialog_that_was_already_kept_reports_nothing_pending() {
        let state = crate::state::tests_support::make_test_app_state();
        let repo = setup_test_repo();
        let repo_path = repo.path().to_str().unwrap();
        let generation = pending_cleanup(&state, repo_path);
        clear_orphan_cleanup_internal(&state, repo_path, &generation, true).unwrap();

        let error = answer_orphan_cleanup_internal(&state, repo_path, true).unwrap_err();

        assert_eq!(error, "No pending orphan cleanup for this repository");
        assert_eq!(pending_answer(&state, repo_path), Some(false));
    }

    // Catches: a non-Keep clear leaving a stale entry behind that answers later dialogs.
    #[test]
    fn clearing_a_finished_cleanup_removes_the_entry() {
        let state = crate::state::tests_support::make_test_app_state();
        let repo = setup_test_repo();
        let repo_path = repo.path().to_str().unwrap();
        let generation = pending_cleanup(&state, repo_path);

        clear_orphan_cleanup_internal(&state, repo_path, &generation, false).unwrap();

        assert!(state.pending_orphan_cleanup.get(repo_path).is_none());
    }

    // Attack: a Keep for a dialog nobody registered must not invent a pending entry.
    #[test]
    fn keeping_without_a_pending_cleanup_creates_nothing() {
        let state = crate::state::tests_support::make_test_app_state();

        assert!(clear_orphan_cleanup_internal(&state, "/repo", "missing", true).is_err());

        assert!(state.pending_orphan_cleanup.get("/repo").is_none());
    }

    // Attack: two clients both end in Keep; the second must not flip the answer back.
    #[test]
    fn keeping_twice_stays_kept() {
        let state = crate::state::tests_support::make_test_app_state();
        let repo = setup_test_repo();
        let repo_path = repo.path().to_str().unwrap();
        let generation = pending_cleanup(&state, repo_path);

        clear_orphan_cleanup_internal(&state, repo_path, &generation, true).unwrap();
        clear_orphan_cleanup_internal(&state, repo_path, &generation, true).unwrap();

        assert_eq!(pending_answer(&state, repo_path), Some(false));
    }

    // Attack: a kept entry is per repo and a new dialog starts unanswered again.
    #[test]
    fn keep_does_not_leak_to_another_repo_or_to_the_next_dialog() {
        let state = crate::state::tests_support::make_test_app_state();
        let repo = setup_test_repo();
        let repo_path = repo.path().to_str().unwrap();
        let generation = pending_cleanup(&state, repo_path);
        let other = setup_test_repo();
        let other_path = other.path().to_str().unwrap();
        pending_cleanup(&state, other_path);
        clear_orphan_cleanup_internal(&state, repo_path, &generation, true).unwrap();
        assert_eq!(pending_answer(&state, other_path), None);

        pending_cleanup(&state, repo_path); // what begin_orphan_cleanup does for a new dialog

        assert_eq!(pending_answer(&state, repo_path), None);
    }

    #[cfg(unix)]
    #[test]
    fn removal_preview_names_live_nested_session_and_counts_untracked_work() {
        let repo = setup_test_repo();
        assert!(
            repo.path().canonical_path().unwrap().starts_with(
                tuic_test_support::test_temp_root()
                    .canonical_path()
                    .unwrap()
            )
        );
        let worktree = worktree_with(repo.path(), "active-work", false);
        fs::create_dir_all(worktree.join("nested")).expect("nested cwd");
        fs::write(worktree.join("README.md"), "changed").expect("modified file");
        fs::write(worktree.join("new-a.txt"), "a").expect("first untracked file");
        fs::write(worktree.join("new-b.txt"), "b").expect("second untracked file");
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        crate::state::tests_support::insert_dummy_session(&state, "pty-active");
        crate::state::tests_support::set_session_cwd(
            &state,
            "pty-active",
            &worktree.join("nested").to_string_lossy(),
        );
        state
            .session_maps
            .sessions
            .get("pty-active")
            .unwrap()
            .lock()
            .display_name = Some("Codex: gate work".to_string());
        crate::state::tests_support::insert_dummy_session(&state, "pty-other");
        crate::state::tests_support::set_session_cwd(
            &state,
            "pty-other",
            &repo.path().to_string_lossy(),
        );

        let preview = inspect_worktree_removal(&state, repo.path(), "active-work");

        assert_eq!(preview.lifecycle.dirty_files, Some(3));
        assert_eq!(preview.untracked_files, Some(2));
        assert_eq!(
            preview.live_sessions,
            vec![WorktreeLiveSession {
                session_id: "pty-active".to_string(),
                name: "Codex: gate work".to_string(),
                closable_pty: true,
            }]
        );
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("Codex: gate work"))
        );
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("2 untracked"))
        );
    }

    // Catches: the IPC/HTTP removal preview loses the explicit graph verdict
    // or authorizes deleting an orphan history that has not been archived.
    #[test]
    fn unrelated_history_removal_preview_is_explicit_2611() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let repo = setup_test_repo();
        let worktree = worktree_with(repo.path(), "unrelated-preview", false);
        let tree = git_cmd(repo.path())
            .args(["rev-parse", "HEAD^{tree}"])
            .run()
            .unwrap()
            .stdout;
        let root = git_cmd(repo.path())
            .args(["commit-tree", tree.trim(), "-m", "independent root"])
            .run()
            .unwrap()
            .stdout;
        git_cmd(&worktree)
            .args(["reset", "--hard", root.trim()])
            .run()
            .unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let preview = inspect_worktree_removal(&state, repo.path(), "unrelated-preview");
        assert_eq!(
            preview.lifecycle.commit_status,
            WorkspaceCommitStatus::UnrelatedHistory
        );
        assert!(preview.lifecycle.error.is_none(), "{preview:?}");
        assert!(!preview.archive_checklist.can_delete, "{preview:?}");
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("unrelated history")
                    && warning.contains("no common ancestor")),
            "{preview:?}"
        );
    }

    // Catches: an open PTY blocks the dialog or the backend deletes before it closes.
    #[test]
    fn archive_checklist_warns_for_live_pty_but_delete_requires_it_closed() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let repo = setup_test_repo();
        let worktree = worktree_with(repo.path(), "live-delete", false);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        crate::state::tests_support::insert_dummy_session(&state, "pty-reviewed");
        crate::state::tests_support::set_session_cwd(
            &state,
            "pty-reviewed",
            &worktree.to_string_lossy(),
        );

        let preview = inspect_worktree_removal(&state, repo.path(), "live-delete");
        assert!(preview.archive_checklist.can_delete, "{preview:?}");
        assert!(
            preview
                .archive_checklist
                .delete_explanation
                .contains("Delete closes the open terminal or agent")
        );
        let remove = || {
            remove_worktree_with_presence_confirmation(
                &state,
                &repo.path().to_string_lossy(),
                "live-delete",
                true,
                None,
                false,
                false,
                None,
                false,
                true,
            )
        };
        assert!(remove().is_err());
        assert!(worktree.exists());
        state.session_maps.sessions.remove("pty-reviewed");
        remove().unwrap();
        assert!(!worktree.exists());
    }

    // Catches: singular Delete consequences retaining plural commit/session nouns while checklist rows are correct.
    #[test]
    fn archive_checklist_count_copy_matches_real_git_and_session_counts() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let repo = setup_test_repo();
        let worktree = worktree_with(repo.path(), "count-copy", false);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let base = base_branch_of(repo.path());
        let expected = [
            (
                "1 uncommitted file (1 untracked)",
                format!("1 commit not in {base}"),
                "1 terminal or agent open here",
                "you would lose 1 uncommitted file and 1 commit. 1 open terminal or agent would also be interrupted.",
            ),
            (
                "2 uncommitted files (2 untracked)",
                format!("2 commits not in {base}"),
                "2 terminals or agents open here",
                "you would lose 2 uncommitted files and 2 commits. 2 open terminals or agents would also be interrupted.",
            ),
        ];
        for (index, (files, commits, sessions, consequence)) in expected.into_iter().enumerate() {
            let committed = format!("committed-{index}.txt");
            fs::write(worktree.join(&committed), "committed content").unwrap();
            git_cmd(&worktree).args(["add", &committed]).run().unwrap();
            git_cmd(&worktree)
                .args(["commit", "-m", "Add content"])
                .run()
                .unwrap();
            fs::write(
                worktree.join(format!("dirty-{index}.txt")),
                "keep this file",
            )
            .unwrap();
            let session_id = format!("count-copy-{index}");
            crate::state::tests_support::insert_dummy_session(&state, &session_id);
            crate::state::tests_support::set_session_cwd(
                &state,
                &session_id,
                &worktree.to_string_lossy(),
            );

            let preview = inspect_worktree_removal(&state, repo.path(), "count-copy");
            let checklist = &preview.archive_checklist;
            assert_eq!(
                checklist
                    .checks
                    .iter()
                    .map(|check| check.label.as_str())
                    .collect::<Vec<_>>(),
                vec![files, commits.as_str(), sessions]
            );
            assert_eq!(checklist.delete_explanation, consequence);
        }
    }

    // Catches: the archive checklist hides dirty files/unmerged commits or allows stale Delete.
    #[test]
    fn archive_checklist_counts_real_git_work_and_delete_rechecks_it() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let repo = setup_test_repo();
        let worktree = worktree_with(repo.path(), "checklist-work", false);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let safe = inspect_worktree_removal(&state, repo.path(), "checklist-work");
        assert!(safe.archive_checklist.can_delete, "{safe:?}");
        assert!(
            safe.archive_checklist
                .checks
                .iter()
                .all(|check| check.passed)
        );
        for name in ["one.txt", "two.txt"] {
            fs::write(worktree.join(name), name).unwrap();
            git_cmd(&worktree).args(["add", name]).run().unwrap();
            git_cmd(&worktree)
                .args(["commit", "-m", name])
                .run()
                .unwrap();
        }
        for name in ["a.txt", "b.txt", "c.txt"] {
            fs::write(worktree.join(name), "keep this change").unwrap();
        }
        let unsafe_state = inspect_worktree_removal(&state, repo.path(), "checklist-work");
        let checklist = &unsafe_state.archive_checklist;
        assert!(!checklist.can_delete);
        assert!(!checklist.checks[0].passed);
        assert_eq!(
            checklist.checks[0].label,
            "3 uncommitted files (3 untracked)"
        );
        assert!(!checklist.checks[1].passed);
        assert!(checklist.checks[1].label.starts_with("2 commits not in "));
        assert!(checklist.checks[2].passed);
        assert_eq!(
            checklist.delete_explanation,
            "you would lose 3 uncommitted files and 2 commits."
        );
        let deleted = remove_worktree_with_presence_confirmation(
            &state,
            &repo.path().to_string_lossy(),
            "checklist-work",
            true,
            None,
            false,
            false,
            None,
            false,
            true,
        );
        assert!(deleted.is_err(), "stale safe dialog authorized deletion");
        let archived = finalize_merged_worktree_impl_with_confirmation(
            &state,
            repo.path().to_string_lossy().into_owned(),
            "checklist-work".into(),
            "archive".into(),
            true,
            unsafe_state.lifecycle.dirty_fingerprint.as_deref(),
        )
        .unwrap();
        let archived_path = PathBuf::from(archived.archive_path.unwrap());
        assert_eq!(archived.action, "archived");
        for name in ["a.txt", "b.txt", "c.txt"] {
            assert_eq!(
                fs::read_to_string(archived_path.join(name)).unwrap(),
                "keep this change"
            );
        }
        assert!(
            git_cmd(repo.path())
                .args(["show-ref", "--verify", "refs/heads/checklist-work"])
                .run()
                .is_ok()
        );
    }

    // Catches: a squash-merged branch keeps "N commits not in main" and blocks Delete,
    // although the delete gate accepts its content proof.
    #[test]
    fn archive_checklist_allows_delete_after_squash_merge() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let repo = setup_test_repo();
        let worktree = worktree_with(repo.path(), "checklist-squash", false);
        for name in ["one.txt", "two.txt"] {
            fs::write(worktree.join(name), name).unwrap();
            git_cmd(&worktree).args(["add", name]).run().unwrap();
            git_cmd(&worktree)
                .args(["commit", "-m", name])
                .run()
                .unwrap();
        }
        git_cmd(repo.path())
            .args(["merge", "--squash", "checklist-squash"])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["commit", "-m", "feat: squash checklist-squash"])
            .run()
            .unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let preview = inspect_worktree_removal(&state, repo.path(), "checklist-squash");
        let checklist = &preview.archive_checklist;
        assert!(checklist.can_delete, "{preview:?}");
        assert!(checklist.checks[1].passed);
        assert!(
            checklist.checks[1].label.ends_with("(squash merge)"),
            "{preview:?}"
        );
        assert!(
            checklist
                .delete_explanation
                .contains("Its 2 commits are not kept, but their changes are already in "),
            "{preview:?}"
        );
        remove_worktree_with_presence_confirmation(
            &state,
            &repo.path().to_string_lossy(),
            "checklist-squash",
            true,
            None,
            false,
            false,
            preview.lifecycle.dirty_fingerprint.as_deref(),
            false,
            true,
        )
        .unwrap();
        assert!(!worktree.exists());
        assert!(
            git_cmd(repo.path())
                .args(["show-ref", "--verify", "refs/heads/checklist-squash"])
                .run()
                .is_err()
        );
    }

    #[test]
    fn resolve_worktree_dir_sibling() {
        let repo = Path::new("/home/user/dev/myrepo");
        let app_dir = Path::new("/app/worktrees");
        let result = resolve_worktree_dir(repo, &WorktreeStorage::Sibling, app_dir);
        assert_eq!(result, PathBuf::from("/home/user/dev/myrepo__wt"));
    }

    #[test]
    fn resolve_worktree_dir_app_dir() {
        let repo = Path::new("/home/user/dev/myrepo");
        let app_dir = Path::new("/app/worktrees");
        let result = resolve_worktree_dir(repo, &WorktreeStorage::AppDir, app_dir);
        assert_eq!(result, PathBuf::from("/app/worktrees/myrepo"));
    }

    #[test]
    fn resolve_worktree_dir_inside_repo() {
        let repo = Path::new("/home/user/dev/myrepo");
        let app_dir = Path::new("/app/worktrees");
        let result = resolve_worktree_dir(repo, &WorktreeStorage::InsideRepo, app_dir);
        assert_eq!(result, PathBuf::from("/home/user/dev/myrepo/.worktrees"));
    }

    #[test]
    fn resolve_worktree_dir_sibling_with_dots_in_name() {
        let repo = Path::new("/home/user/dev/my.project.name");
        let app_dir = Path::new("/app/worktrees");
        let result = resolve_worktree_dir(repo, &WorktreeStorage::Sibling, app_dir);
        assert_eq!(result, PathBuf::from("/home/user/dev/my.project.name__wt"));
    }

    // --- the destructive-cleanup gate ---
    //
    // Both "archive" and "delete" end in `git worktree remove --force`, which
    // deletes uncommitted work without a word. Every path to that call must pass
    // `cleanup_needs_confirmation` first. These tests exercise the two entry
    // points end to end on a real repo, because the bug they cover was not in
    // the gate — it was in a caller that never reached it.

    /// An isolated config dir, so `resolve_archive_script` reads an empty config
    /// instead of the developer's real one and cannot run a live archive script.
    fn isolated_config() -> (TempDir, impl Drop) {
        let dir = TempDir::new().expect("config dir");
        let guard = crate::config::set_config_dir_override(dir.path().to_path_buf());
        (dir, guard)
    }

    // Catches: durable suspended cwd/placement bypassing destructive checkout consumers.
    fn suspended_checkout_consumer(consumer: &str) {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let checkout = worktree_with(repo.path(), "suspended-work", true);
        fs::create_dir(checkout.join("nested")).unwrap();
        git_cmd(repo.path())
            .args(["merge", "suspended-work", "--no-edit"])
            .run()
            .unwrap();
        let record = crate::suspended_sessions::SuspendedSession {
            tuic_session: "sleeping-tab".into(),
            session_id: "old-pty".into(),
            cwd: checkout.join("nested").to_string_lossy().into_owned(),
            name: Some("Sleeping agent".into()),
            ..Default::default()
        };
        crate::config::ConfigFile::new("suspended-sessions.json")
            .save(&std::collections::BTreeMap::from([(
                "sleeping-tab".to_string(),
                record,
            )]))
            .unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let repo_path = repo.path().to_string_lossy().into_owned();
        match consumer {
            "preview" => {
                let preview = inspect_worktree_removal(&state, repo.path(), "suspended-work");
                assert!(
                    preview
                        .live_sessions
                        .iter()
                        .any(|user| user.name.contains("Sleeping agent"))
                );
            }
            "finish" | "forced-remove" => {
                let result = remove_worktree_by_workspace_id_with_confirmation(
                    &state,
                    &repo_path,
                    "suspended-work",
                    true,
                    None,
                    consumer == "forced-remove",
                    false,
                    None,
                );
                assert!(
                    result
                        .expect_err("suspended user must veto cleanup")
                        .contains("Sleeping agent")
                );
            }
            "allocate" => {
                tuic_git::worktree::finish_worktree(repo.path(), &checkout).unwrap();
                let config = WorktreeConfig {
                    task_name: "replacement".into(),
                    base_repo: repo_path.clone(),
                    branch: Some("replacement".into()),
                    create_branch: true,
                };
                let (_, renamed) =
                    allocate_workspace(&state, checkout.parent().unwrap(), &config, None).unwrap();
                assert!(renamed.is_none(), "suspended checkout was recycled");
            }
            "finalize" => {
                let result = finalize_merged_worktree_impl(
                    &state,
                    repo_path,
                    "suspended-work".into(),
                    "archive".into(),
                    true,
                );
                assert!(
                    result
                        .err()
                        .expect("suspended user must veto cleanup")
                        .contains("Sleeping agent")
                );
            }
            "merge" => {
                let result = merge_and_archive_worktree_impl(
                    &state,
                    repo_path,
                    "suspended-work".into(),
                    "suspended-work".into(),
                    base_branch_of(repo.path()),
                    "archive".into(),
                    true,
                );
                assert!(
                    result
                        .err()
                        .expect("suspended user must veto cleanup")
                        .contains("Sleeping agent")
                );
            }
            "orphan" => {
                let error = orphan_removal_guard(
                    &state,
                    &repo_path,
                    &checkout.to_string_lossy(),
                    false,
                    &["sleeping-tab".into()],
                )
                .unwrap_err();
                assert!(error.contains("Sleeping agent"));
            }
            _ => unreachable!(),
        }
        assert!(
            checkout.exists(),
            "{consumer} removed the suspended checkout"
        );
        assert!(
            crate::suspended_sessions::list()
                .unwrap()
                .contains_key("sleeping-tab")
        );
    }

    // Catches: placement-only suspended ownership missed when the shell cwd is elsewhere,
    // prefix siblings overmatched, or unreadable durable state treated as no users.
    #[test]
    fn suspended_checkout_placement_boundaries_and_unreadable_state() {
        let (cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let checkout = worktree_with(repo.path(), "placement", false);
        let sibling = worktree_with(repo.path(), "placement-sibling", false);
        let record = crate::suspended_sessions::SuspendedSession {
            tuic_session: "placed-tab".into(),
            cwd: repo.path().to_string_lossy().into_owned(),
            worktree: Some(WorktreeInfo {
                name: "placement".into(),
                path: checkout.clone(),
                branch: Some("placement".into()),
                base_repo: repo.path().into(),
            }),
            ..Default::default()
        };
        crate::config::ConfigFile::new("suspended-sessions.json")
            .save(&std::collections::BTreeMap::from([(
                "placed-tab".to_string(),
                record,
            )]))
            .unwrap();
        let state = crate::state::tests_support::make_test_app_state();
        assert_eq!(
            live_sessions_in(&state, &checkout)[0].session_id,
            "placed-tab"
        );
        assert_eq!(
            live_sessions_in(&state, &sibling),
            [] as [crate::worktree::WorktreeLiveSession; 0]
        );
        assert!(guard_suspended_workspace(repo.path(), "placement-sibling").is_ok());
        fs::write(cfg.path().join("suspended-sessions.json"), "not json").unwrap();
        assert!(guard_suspended_workspace(repo.path(), "placement").is_err());
        assert_ne!(
            live_sessions_in(&state, &checkout),
            [] as [crate::worktree::WorktreeLiveSession; 0]
        );
        assert_eq!(
            fs::read_to_string(cfg.path().join("suspended-sessions.json")).unwrap(),
            "not json"
        );
    }

    macro_rules! suspended_checkout_test {
        ($name:ident, $consumer:literal) => {
            #[test]
            fn $name() {
                suspended_checkout_consumer($consumer);
            }
        };
    }
    suspended_checkout_test!(suspended_checkout_preview_names_the_tab, "preview");
    suspended_checkout_test!(suspended_checkout_finish_refuses_the_tab, "finish");
    suspended_checkout_test!(
        suspended_checkout_forced_removal_refuses_the_tab,
        "forced-remove"
    );
    suspended_checkout_test!(suspended_checkout_allocation_skips_the_tab, "allocate");
    suspended_checkout_test!(suspended_checkout_finalize_refuses_the_tab, "finalize");
    suspended_checkout_test!(suspended_checkout_merge_refuses_the_tab, "merge");
    suspended_checkout_test!(
        suspended_checkout_orphan_confirmation_cannot_forget_the_tab,
        "orphan"
    );

    #[test]
    fn merge_and_archive_asks_before_destroying_a_dirty_worktree_with_commits() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        let wt = dirty_worktree_with(repo.path(), "feat-dirty-ahead", true);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let res = merge_and_archive_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "feat-dirty-ahead".to_string(),
            "feat-dirty-ahead".to_string(),
            base,
            "archive".to_string(),
            false,
        )
        .expect("pre-flight returns a result, not an error");

        assert_eq!(res.action, "needs_confirmation");
        assert!(!res.merged, "nothing ran — not even the merge");
        assert_eq!(res.commits_ahead, 1, "the dialog says what would be merged");
        assert!(res.worktree_dirty);
        assert!(
            wt.join("scratch.txt").exists(),
            "the uncommitted file is still there"
        );
    }

    // Catches: a `-f` target reaching `git checkout` as an option and discarding
    // the base checkout's uncommitted edits (review #121, story 3202-fdeb).
    #[test]
    fn merge_and_archive_rejects_an_option_shaped_target_branch() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        worktree_with(repo.path(), "feat-opt-target", true);
        fs::write(repo.path().join("README.md"), "# uncommitted edit").unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let res = merge_and_archive_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "feat-opt-target".to_string(),
            "feat-opt-target".to_string(),
            "-f".to_string(),
            "archive".to_string(),
            false,
        );

        assert!(res.is_err(), "an option-shaped target must be refused");
        assert_eq!(
            fs::read_to_string(repo.path().join("README.md")).unwrap(),
            "# uncommitted edit",
            "the base checkout's edit survived"
        );
    }

    #[test]
    fn merge_and_archive_proceeds_once_the_user_confirms() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        let wt = dirty_worktree_with(repo.path(), "feat-confirmed", true);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let res = merge_and_archive_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "feat-confirmed".to_string(),
            "feat-confirmed".to_string(),
            base,
            "archive".to_string(),
            true,
        )
        .expect("archive");

        assert_eq!(res.action, "archived");
        assert!(res.merged);
        assert!(!wt.exists(), "the worktree left its old place");
        // Archiving is the non-destructive choice, so the work must survive the
        // move. Removing the worktree before the rename used to delete it.
        let archived = PathBuf::from(res.archive_path.expect("archive path"));
        assert!(
            archived.join("scratch.txt").exists(),
            "uncommitted work moved to the archive instead of being deleted"
        );
    }

    #[test]
    fn merge_and_archive_does_not_ask_about_a_clean_worktree() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        worktree_with(repo.path(), "feat-clean", true);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let res = merge_and_archive_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "feat-clean".to_string(),
            "feat-clean".to_string(),
            base,
            "archive".to_string(),
            false,
        )
        .expect("archive");

        assert_eq!(res.action, "archived", "nothing to lose, nothing to ask");
        assert!(!res.worktree_dirty);
    }

    // --- merge-and-archive vs. a hostile `merge.ff` config ---

    /// Merge `branch` into the base repo through merge-and-archive, with
    /// `merge.ff` set repo-locally to `ff` and (optionally) the base branch
    /// advanced past the worktree branch's fork point. Returns the repo, the
    /// worktree branch tip, and the parent count of the base branch's HEAD.
    fn merge_archive_with_ff_config(
        ff: &str,
        diverge: bool,
        options: Option<&str>,
    ) -> (TempDir, String, usize) {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        worktree_with(repo.path(), "feat-ffcfg", true);
        if diverge {
            fs::write(repo.path().join("base-only.txt"), "moved on").unwrap();
            git_cmd(repo.path()).args(["add", "."]).run().unwrap();
            git_cmd(repo.path())
                .args(["commit", "-m", "base moves on"])
                .run()
                .unwrap();
        }
        git_cmd(repo.path())
            .args(["config", "merge.ff", ff])
            .run()
            .unwrap();
        if let Some(options) = options {
            git_cmd(repo.path())
                .args(["config", &format!("branch.{base}.mergeOptions"), options])
                .run()
                .unwrap();
        }
        let tip = git_cmd(repo.path())
            .args(["rev-parse", "feat-ffcfg"])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_string();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let res = merge_and_archive_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "feat-ffcfg".to_string(),
            "feat-ffcfg".to_string(),
            base,
            "archive".to_string(),
            false,
        )
        .unwrap_or_else(|e| panic!("merge.ff={ff} diverge={diverge}: {e}"));
        assert!(res.merged, "merge.ff={ff} diverge={diverge}");

        let parents = git_cmd(repo.path())
            .args(["rev-list", "--parents", "-n", "1", "HEAD"])
            .run()
            .unwrap()
            .stdout
            .split_whitespace()
            .count()
            - 1;
        (repo, tip, parents)
    }

    // Catches: a flag-shaped commit message being mistaken for fast-forward policy.
    #[test]
    fn merge_and_archive_preserves_merge_commit_with_flag_like_message() {
        let (_repo, _tip, parents) =
            merge_archive_with_ff_config("false", false, Some("-m --ff-only"));
        assert_eq!(parents, 2, "a message is not a fast-forward policy flag");
    }

    #[test]
    fn merge_and_archive_merges_a_diverged_target_under_merge_ff_only() {
        let (repo, _tip, parents) = merge_archive_with_ff_config("only", true, None);
        assert_eq!(parents, 2, "a diverged target gets a merge commit");
        assert!(repo.path().join("work.txt").exists());
        assert!(repo.path().join("base-only.txt").exists());
    }

    #[test]
    fn merge_and_archive_still_fast_forwards_under_merge_ff_only() {
        let (repo, tip, parents) = merge_archive_with_ff_config("only", false, None);
        assert_eq!(parents, 1, "ff-able merge stays a fast-forward");
        let head = git_cmd(repo.path())
            .args(["rev-parse", "HEAD"])
            .run()
            .unwrap()
            .stdout;
        assert_eq!(head.trim(), tip);
    }

    #[test]
    fn merge_and_archive_keeps_a_merge_commit_under_merge_ff_false() {
        let (_repo, _tip, parents) = merge_archive_with_ff_config("false", false, None);
        assert_eq!(parents, 2, "merge.ff=false users still get a merge commit");
    }

    #[test]
    fn merge_and_archive_fast_forwards_by_default() {
        let (_repo, tip, parents) = merge_archive_with_ff_config("true", false, None);
        assert_eq!(parents, 1);
        assert_ne!(tip, "");
    }

    #[test]
    #[cfg(unix)]
    fn one_click_cleanup_keeps_a_clean_worktree_with_a_live_agent() {
        let (_cfg, _guard) = isolated_config();
        for action in ["archive", "delete"] {
            let repo = setup_test_repo();
            let worktree = worktree_with(repo.path(), "active-feature", true);
            let original_head = git_cmd(repo.path())
                .args(["rev-parse", "HEAD"])
                .run()
                .unwrap()
                .stdout;
            let state = Arc::new(crate::state::tests_support::make_test_app_state());
            crate::state::tests_support::insert_dummy_session(&state, "active-agent");
            crate::state::tests_support::set_session_cwd(
                &state,
                "active-agent",
                &worktree.to_string_lossy(),
            );

            let result = merge_and_archive_worktree_impl(
                &state,
                repo.path().to_string_lossy().into_owned(),
                "active-feature".into(),
                "active-feature".into(),
                base_branch_of(repo.path()),
                action.into(),
                false,
            )
            .unwrap();

            assert_eq!(result.action, "needs_confirmation", "{action}");
            assert!(
                !result.merged,
                "{action} must wait for approval before merging"
            );
            assert_eq!(
                git_cmd(repo.path())
                    .args(["rev-parse", "HEAD"])
                    .run()
                    .unwrap()
                    .stdout,
                original_head
            );
            assert!(worktree.exists(), "{action} must leave the checkout intact");

            let fingerprint = inspect_worktree_removal(&state, repo.path(), "active-feature")
                .lifecycle
                .dirty_fingerprint
                .expect("confirmed checkout fingerprint");
            let confirmed = merge_and_archive_worktree_impl_with_confirmation(
                &state,
                repo.path().to_string_lossy().into_owned(),
                "active-feature".into(),
                "active-feature".into(),
                base_branch_of(repo.path()),
                action.into(),
                true,
                Some(&fingerprint),
            )
            .unwrap();
            assert_eq!(
                confirmed.action,
                if action == "archive" {
                    "archived"
                } else {
                    "deleted"
                }
            );
            assert!(!worktree.exists(), "{action} proceeds after confirmation");
        }
    }

    #[test]
    fn merge_and_archive_in_ask_mode_never_blocks() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        let wt = dirty_worktree_with(repo.path(), "feat-ask", true);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let res = merge_and_archive_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "feat-ask".to_string(),
            "feat-ask".to_string(),
            base,
            "ask".to_string(),
            false,
        )
        .expect("merge");

        // "ask" destroys nothing — it merges and hands the cleanup decision to the
        // dialog, which asks for itself. Blocking here would deadlock the flow.
        assert_eq!(res.action, "pending");
        assert!(res.merged);
        assert!(res.worktree_dirty, "the dialog needs to know");
        assert!(wt.join("scratch.txt").exists());
    }

    // Catches: the sweep archiving an MCP-created checkout while its creator peer is alive,
    // e.g. a cargo job the creator started from the main checkout (#3163-d93b).
    #[test]
    fn sweep_keeps_merged_worktree_while_its_creator_peer_lives() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let git = |args: &[&str]| {
            git_cmd(repo.path())
                .args(args.iter().copied())
                .run()
                .unwrap();
        };
        git(&["checkout", "-b", "feat/geo"]);
        fs::write(repo.path().join("geo.txt"), "geo").unwrap();
        git(&["add", "geo.txt"]);
        git(&["commit", "-m", "geo work"]);
        let storage = TempDir::new().unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let config = WorktreeConfig {
            task_name: "owned".into(),
            base_repo: repo.path().to_string_lossy().into_owned(),
            branch: Some("owned".into()),
            create_branch: true,
        };
        let (created, _) =
            allocate_workspace_with_creator(&state, storage.path(), &config, None, Some("creator"))
                .unwrap();
        backdate_worktree_creation(repo.path(), "owned");
        // The creator works from the main checkout, never from inside the worktree.
        crate::state::tests_support::insert_dummy_session(&state, "creator");
        crate::state::tests_support::set_session_cwd(
            &state,
            "creator",
            &repo.path().to_string_lossy(),
        );
        let finalize = || {
            finalize_merged_worktree_impl(
                &state,
                repo.path().to_string_lossy().into_owned(),
                "owned".into(),
                ARCHIVE_AND_DROP_BRANCH.into(),
                false,
            )
        };
        let Err(error) = finalize() else {
            panic!("a live creator must stop automatic archive");
        };
        assert!(error.contains("creator"), "{error}");
        assert!(created.path.exists());
        assert!(branch_exists(repo.path(), "owned"));

        // Once the creator exits, the merged checkout is ordinary cleanup again.
        state.session_maps.sessions.remove("creator");
        assert_eq!(finalize().expect("finalize").action, "archived");
        assert!(!created.path.exists());
    }

    // Catches: the sweep archiving a merged checkout whose live owner's cwd is elsewhere,
    // once the five-minute allocation guard has expired.
    #[test]
    fn sweep_keeps_merged_worktree_owned_by_a_live_session() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let agent = checked_out_feature_with_agent(repo.path(), "o1");
        backdate_worktree_creation(repo.path(), "agent-o1");
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        crate::state::tests_support::insert_dummy_session(&state, "owner");
        {
            let entry = state.session_maps.sessions.get("owner").unwrap();
            let mut session = entry.lock();
            session.cwd = Some(repo.path().to_string_lossy().into_owned());
            session.worktree = Some(WorktreeInfo {
                name: "agent-o1".into(),
                path: agent.clone(),
                branch: Some("worktree-agent-o1".into()),
                base_repo: repo.path().into(),
            });
        }
        let result = finalize_merged_worktree_impl(
            &state,
            repo.path().to_string_lossy().into_owned(),
            "worktree-agent-o1".into(),
            ARCHIVE_AND_DROP_BRANCH.into(),
            false,
        )
        .expect("finalize");
        assert_eq!(result.action, "needs_confirmation");
        assert!(agent.exists());
        assert!(branch_exists(repo.path(), "worktree-agent-o1"));
    }

    #[test]
    fn finalize_refuses_to_destroy_a_dirty_worktree() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let wt = dirty_worktree_with(repo.path(), "feat-finalize-dirty", true);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        // This is the path the auto-archive sweep takes, with nobody watching.
        let res = finalize_merged_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "feat-finalize-dirty".to_string(),
            "delete".to_string(),
            false,
        )
        .expect("guard returns a result");

        assert_eq!(res.action, "needs_confirmation");
        assert!(res.worktree_dirty);
        assert!(wt.join("scratch.txt").exists(), "still on disk, untouched");
    }

    /// The smartmem shape: the main checkout sits on a feature branch the default
    /// branch lacks, and a Claude Code agent worktree is cut from it with no commit
    /// of its own. Returns the agent checkout path.
    fn checked_out_feature_with_agent(repo: &Path, id: &str) -> PathBuf {
        let git = |args: &[&str]| {
            git_cmd(repo).args(args.iter().copied()).run().unwrap();
        };
        if rev_at_head_branch(repo) != "feat/geo" {
            git(&["checkout", "-b", "feat/geo"]);
            fs::write(repo.join("geo.txt"), "geo").unwrap();
            git(&["add", "geo.txt"]);
            git(&["commit", "-m", "geo work"]);
        }
        let agents = repo.join(".claude/worktrees");
        fs::create_dir_all(&agents).unwrap();
        let agent = agents.join(format!("agent-{id}"));
        git(&[
            "worktree",
            "add",
            "-b",
            &format!("worktree-agent-{id}"),
            agent.to_str().unwrap(),
        ]);
        agent
    }

    fn rev_at_head_branch(repo: &Path) -> String {
        git_cmd(repo)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_string()
    }

    fn branch_exists(repo: &Path, branch: &str) -> bool {
        !git_cmd(repo)
            .args(["branch", "--list", branch])
            .run()
            .unwrap()
            .stdout
            .trim()
            .is_empty()
    }

    /// Catches: the unattended sweep archiving a merged, clean agent worktree but
    /// leaving its branch behind forever, or deleting it without a recovery ref.
    /// Age a plain `git worktree add` checkout past the five-minute cleanup grace.
    fn backdate_worktree_creation(repo: &Path, admin_name: &str) {
        let admin = repo.join(".git/worktrees").join(admin_name);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(301);
        // A TUIC allocation marker, when present, decides the age instead of gitdir.
        for file in ["gitdir", "tuic-allocation"] {
            let Ok(handle) = fs::OpenOptions::new().write(true).open(admin.join(file)) else {
                continue;
            };
            handle
                .set_times(fs::FileTimes::new().set_modified(old))
                .unwrap();
        }
    }

    // Catches: the sweep archiving an agent's own fresh worktree (no TUIC marker) before it starts.
    #[test]
    fn sweep_keeps_a_fresh_worktree_tuic_did_not_allocate() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let agent = checked_out_feature_with_agent(repo.path(), "f1");
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let Err(error) = finalize_merged_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "worktree-agent-f1".to_string(),
            ARCHIVE_AND_DROP_BRANCH.to_string(),
            false,
        ) else {
            panic!("a fresh worktree was archived");
        };
        assert!(error.contains("five minutes"), "{error}");
        assert!(agent.exists());
        assert!(branch_exists(repo.path(), "worktree-agent-f1"));
    }

    // A local close must not erase the other host's claim, even though its PTY
    // is absent from the scheduler host's session map. Neither closed PTY may
    // leave the otherwise eligible checkout stuck forever.
    #[cfg(unix)]
    #[tokio::test]
    async fn automatic_archive_waits_for_a_pty_on_another_host() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let checkout = checked_out_feature_with_agent(repo.path(), "shared-pty");
        backdate_worktree_creation(repo.path(), "agent-shared-pty");
        let desktop = Arc::new(crate::state::tests_support::make_test_app_state());
        let headless = Arc::new(crate::state::tests_support::make_test_app_state());
        let spawn = |state: &Arc<AppState>| {
            let (shell, _) = tuic_test_support::host_shell();
            crate::mcp_http::session::spawn_pty_session(
                state.clone(),
                shell.into(),
                Some(checkout.to_string_lossy().into_owned()),
                24,
                80,
                None,
                Default::default(),
            )
            .expect("open real PTY in shared worktree")
        };
        let desktop_pty = spawn(&desktop);
        let headless_pty = spawn(&headless);
        assert!(crate::pty::kill_pty_core(&desktop, &desktop_pty));
        assert!(!desktop.session_maps.sessions.contains_key(&headless_pty));
        let archive = || {
            finalize_merged_worktree_impl(
                &desktop,
                repo.path().to_string_lossy().into_owned(),
                "worktree-agent-shared-pty".into(),
                ARCHIVE_AND_DROP_BRANCH.into(),
                false,
            )
        };
        let blocked = archive();
        let stayed = checkout.is_dir();
        assert!(crate::pty::kill_pty_core(&headless, &headless_pty));
        assert!(
            stayed,
            "automatic archive moved the checkout while the headless PTY was live"
        );
        assert_eq!(blocked.err().as_deref(), Some(CHECKOUT_OCCUPIED));
        let archived = archive().expect("closed PTYs no longer block a safe archive");
        assert_eq!(archived.action, "archived");
        assert!(!checkout.exists());
    }

    #[test]
    fn sweep_drops_branch_of_merged_clean_agent_worktree_keeping_recovery_ref() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let _agent = checked_out_feature_with_agent(repo.path(), "b1");
        backdate_worktree_creation(repo.path(), "agent-b1");
        let tip = git_cmd(repo.path())
            .args(["rev-parse", "worktree-agent-b1"])
            .run()
            .unwrap()
            .stdout
            .trim()
            .to_string();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let result = finalize_merged_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "worktree-agent-b1".to_string(),
            ARCHIVE_AND_DROP_BRANCH.to_string(),
            false,
        )
        .expect("finalize");

        assert_eq!(
            result.action, "archived",
            "warning: {:?}",
            result.branch_delete_warning
        );
        assert!(!branch_exists(repo.path(), "worktree-agent-b1"));
        let recovery = git_cmd(repo.path())
            .args(["rev-parse", "refs/archive/worktree-agent-b1"])
            .run()
            .unwrap()
            .stdout;
        assert_eq!(recovery.trim(), tip, "tip stays recoverable");
        assert!(
            result
                .archive_path
                .is_some_and(|path| Path::new(&path).exists())
        );
    }

    /// Catches: the branch of a dirty, locked or unmerged agent worktree being
    /// deleted by the sweep. Each case keeps its checkout and its branch.
    #[test]
    fn sweep_keeps_branch_of_dirty_locked_and_unmerged_agent_worktrees() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let dirty = checked_out_feature_with_agent(repo.path(), "c1");
        fs::write(dirty.join("scratch.txt"), "wip").unwrap();
        let locked = checked_out_feature_with_agent(repo.path(), "c2");
        git_cmd(repo.path())
            .args(["worktree", "lock", locked.to_str().unwrap()])
            .run()
            .unwrap();
        let unmerged = checked_out_feature_with_agent(repo.path(), "c3");
        fs::write(unmerged.join("own.txt"), "own").unwrap();
        git_cmd(&unmerged).args(["add", "own.txt"]).run().unwrap();
        git_cmd(&unmerged)
            .args(["commit", "-m", "own work"])
            .run()
            .unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        for id in ["c1", "c2", "c3"] {
            backdate_worktree_creation(repo.path(), &format!("agent-{id}"));
        }
        for id in ["c1", "c2", "c3"] {
            let outcome = finalize_merged_worktree_impl(
                &state,
                repo.path().to_string_lossy().to_string(),
                format!("worktree-agent-{id}"),
                ARCHIVE_AND_DROP_BRANCH.to_string(),
                false,
            );
            assert!(
                outcome
                    .as_ref()
                    .map_or(true, |r| r.action == "needs_confirmation"),
                "{id} was archived: {:?}",
                outcome.as_ref().map(|r| &r.action)
            );
            assert!(
                branch_exists(repo.path(), &format!("worktree-agent-{id}")),
                "{id} branch"
            );
        }
        assert!(dirty.exists() && locked.exists() && unmerged.exists());
    }

    /// Catches: the Merged badge and the cleanup disagreeing. A Claude Code agent
    /// branch with nothing of its own, cut from a checked-out feature branch that
    /// the default branch lacks, shows Merged (it is an ancestor of the checkout's
    /// HEAD) yet the removal checklist and archive record counted its commits
    /// against the default branch only. One verdict: whatever the badge calls
    /// merged, cleanup treats as merged.
    #[test]
    fn badge_merged_agent_worktree_is_cleaned_with_its_branch() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        let _agent = checked_out_feature_with_agent(repo.path(), "a1");
        let badge = tuic_git::git::get_merged_branches_impl(repo.path()).unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let verdict = inspect_worktree_removal(&state, repo.path(), "worktree-agent-a1");
        assert!(
            badge.contains(&"worktree-agent-a1".to_string()),
            "badge must call it merged (base {base}); got {badge:?}"
        );
        assert!(
            verdict.archive_checklist.can_delete,
            "cleanup disagrees with badge: {:?}",
            verdict.archive_checklist
        );
        let archived = tuic_git::worktree::archive_worktree(repo.path(), "worktree-agent-a1", None)
            .expect("archive");
        let record = git_cmd(repo.path())
            .args(["worktree", "list", "--porcelain"])
            .run()
            .unwrap()
            .stdout;
        assert!(record.contains("__archived"), "archived at {archived}");
        let admin = repo
            .path()
            .join(".git/worktrees/agent-a1/tuic-archive.json");
        let record = fs::read_to_string(&admin).expect("archive record");
        assert!(
            !record.contains("unmerged"),
            "archive record calls merged work unmerged: {record}"
        );
    }

    #[test]
    fn finalize_deletes_once_the_user_confirms() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        let wt = dirty_worktree_with(repo.path(), "feat-finalize-forced", true);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        // Finalize always follows the "ask" merge, as in the dialog flow. Without
        // it the branch keeps unmerged commits, and removal rightly refuses to
        // strand them before the confirmation is ever consulted.
        let pending = merge_and_archive_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "feat-finalize-forced".to_string(),
            "feat-finalize-forced".to_string(),
            base,
            "ask".to_string(),
            false,
        )
        .expect("merge");
        assert_eq!(pending.action, "pending");

        let res = finalize_merged_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "feat-finalize-forced".to_string(),
            "delete".to_string(),
            true,
        )
        .expect("delete");

        assert_eq!(res.action, "deleted");
        assert!(!wt.exists(), "the user asked for it");
    }

    #[test]
    fn forced_finalize_reports_that_an_unmerged_branch_was_kept() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let worktree = worktree_with(repo.path(), "feat-finalize-unmerged", true);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let result = finalize_merged_worktree_impl(
            &state,
            repo.path().to_string_lossy().into_owned(),
            "feat-finalize-unmerged".into(),
            "delete".into(),
            true,
        )
        .unwrap();

        assert_eq!(result.action, "deleted");
        assert!(!worktree.exists());
        let payload = serde_json::to_value(result).unwrap();
        assert!(
            payload["branch_delete_warning"]
                .as_str()
                .is_some_and(|w| w.contains("unmerged")),
            "{payload}"
        );
        assert!(
            git_cmd(repo.path())
                .args(["show-ref", "--verify", "refs/heads/feat-finalize-unmerged"])
                .run()
                .is_ok()
        );
    }

    // Catches: a failed checkout after an auto-stash leaving a clean tree and a hidden stash.
    #[test]
    fn failed_checkout_after_stash_restores_the_changes() {
        let repo = setup_test_repo();
        let root = repo.path();
        let path = root.to_string_lossy().to_string();
        std::fs::write(root.join("tracked.txt"), "v1").unwrap();
        git_cmd(root).args(["add", "."]).run().unwrap();
        git_cmd(root)
            .args(["commit", "-m", "tracked"])
            .run()
            .unwrap();
        let base = crate::git::read_branch_from_head(root).unwrap();
        git_cmd(root)
            .args(["checkout", "-b", "other"])
            .run()
            .unwrap();
        std::fs::write(root.join("clash.txt"), "from other").unwrap();
        git_cmd(root).args(["add", "."]).run().unwrap();
        git_cmd(root).args(["commit", "-m", "clash"]).run().unwrap();
        git_cmd(root).args(["checkout", &base]).run().unwrap();
        // An untracked file the checkout would overwrite makes it fail after the stash.
        std::fs::write(root.join("clash.txt"), "untracked").unwrap();
        std::fs::write(root.join("tracked.txt"), "v2 edited").unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let Err(err) = switch_branch_impl(&state, path, "other".into(), false, true) else {
            panic!("checkout must fail on the untracked clash");
        };

        assert!(err.contains("restored"), "{err}");
        assert_eq!(
            std::fs::read_to_string(root.join("tracked.txt")).unwrap(),
            "v2 edited"
        );
        let stashes = git_cmd(root).args(["stash", "list"]).run().unwrap();
        assert!(stashes.stdout.trim().is_empty(), "stash left behind");
    }

    // Catches: label dropped on every removal regardless of branch survival (#2147-d735).
    #[test]
    fn recycling_a_clean_worktree_keeps_its_branch_label() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let path = repo.path().to_string_lossy().to_string();
        worktree_with(repo.path(), "feat-keep-label", true);
        git_cmd(repo.path())
            .args(["merge", "feat-keep-label", "--no-edit"])
            .run()
            .expect("merge");
        crate::config::save_repo_settings(Default::default(), {
            let mut map = crate::config::RepoSettingsMap::default();
            map.repos.insert(
                path.clone(),
                crate::config::RepoSettingsEntry {
                    path: path.clone(),
                    ..Default::default()
                },
            );
            map
        })
        .expect("seed settings");
        crate::config::set_branch_label(
            path.clone(),
            "feat-keep-label".into(),
            Some("Keep".into()),
        )
        .expect("seed label");
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let outcome = remove_worktree_with_presence_confirmation(
            &state,
            &path,
            "feat-keep-label",
            true,
            None,
            false,
            false,
            None,
            false,
            false,
        )
        .expect("recycle");
        drop_label_of_deleted_branch(&path, &outcome);

        assert_eq!(outcome.removal_rule, "recyclable");
        assert!(
            git_cmd(repo.path())
                .args(["show-ref", "--verify", "refs/heads/feat-keep-label"])
                .run()
                .is_ok(),
            "recycling keeps the branch"
        );
        assert_eq!(
            crate::config::load_repo_settings().repos[&path]
                .branch_labels
                .get("feat-keep-label"),
            Some(&"Keep".to_string())
        );
    }

    // Catches: a real branch deletion leaving a stale label behind.
    #[test]
    fn a_removal_that_deleted_the_branch_drops_its_label() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let path = repo.path().to_string_lossy().to_string();
        crate::config::save_repo_settings(Default::default(), {
            let mut map = crate::config::RepoSettingsMap::default();
            map.repos.insert(
                path.clone(),
                crate::config::RepoSettingsEntry {
                    path: path.clone(),
                    ..Default::default()
                },
            );
            map
        })
        .expect("seed settings");
        crate::config::set_branch_label(path.clone(), "gone".into(), Some("Gone".into()))
            .expect("seed label");
        let outcome = RemoveWorktreeOutcome {
            branch_delete_warning: None,
            removal_rule: "in_sync".into(),
            branch: "gone".into(),
        };

        drop_label_of_deleted_branch(&path, &outcome);

        assert!(
            crate::config::load_repo_settings().repos[&path]
                .branch_labels
                .is_empty()
        );
    }

    #[test]
    fn finalize_leaves_a_clean_worktree_to_the_sweep() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        worktree_with(repo.path(), "feat-finalize-clean", true);
        git_cmd(repo.path())
            .args(["merge", "feat-finalize-clean", "--no-edit"])
            .run()
            .expect("merge before finalizing cleanup");
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let res = finalize_merged_worktree_impl(
            &state,
            repo.path().to_string_lossy().to_string(),
            "feat-finalize-clean".to_string(),
            "archive".to_string(),
            false,
        )
        .expect("archive");

        assert_eq!(res.action, "archived", "no confirmation needed");
    }

    #[test]
    fn automatic_archive_keeps_a_clean_untouched_worktree() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let worktree = worktree_with(repo.path(), "untouched-archive", false);
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let result = finalize_merged_worktree_impl(
            &state,
            repo.path().to_string_lossy().into_owned(),
            "untouched-archive".into(),
            "archive".into(),
            false,
        )
        .expect("unsafe automatic cleanup returns a review result");

        assert_eq!(result.action, "needs_confirmation");
        assert!(worktree.exists());
    }

    #[test]
    #[cfg(unix)]
    fn automatic_archive_keeps_a_merged_worktree_with_a_live_session() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let worktree = worktree_with(repo.path(), "active-archive", true);
        git_cmd(repo.path())
            .args(["merge", "active-archive", "--no-edit"])
            .run()
            .expect("merge before finalizing cleanup");
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        crate::state::tests_support::insert_dummy_session(&state, "active-agent");
        crate::state::tests_support::set_session_cwd(
            &state,
            "active-agent",
            &worktree.to_string_lossy(),
        );

        let result = finalize_merged_worktree_impl(
            &state,
            repo.path().to_string_lossy().into_owned(),
            "active-archive".into(),
            "archive".into(),
            false,
        )
        .expect("unsafe automatic cleanup returns a review result");

        assert_eq!(result.action, "needs_confirmation");
        assert!(worktree.exists());
    }

    #[test]
    fn automatic_archive_leaves_a_locked_worktree_untouched() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let worktree = worktree_with(repo.path(), "feat-archive-locked", true);
        git_cmd(repo.path())
            .args(["merge", "feat-archive-locked", "--no-edit"])
            .run()
            .expect("merge before finalizing cleanup");
        git_cmd(repo.path())
            .args(["worktree", "lock", &worktree.to_string_lossy()])
            .run()
            .unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());

        let error = finalize_merged_worktree_impl(
            &state,
            repo.path().to_string_lossy().into_owned(),
            "feat-archive-locked".into(),
            "archive".into(),
            false,
        )
        .err()
        .expect("locked checkout must not be archived");

        assert!(error.starts_with(tuic_git::worktree::LOCKED_WORKTREE_PREFIX));
        assert!(worktree.exists());
        let listed = git_cmd(repo.path())
            .args(["worktree", "list", "--porcelain"])
            .run()
            .unwrap()
            .stdout;
        #[cfg(unix)]
        let expected = format!(
            "{}/worktrees/feat-archive-locked",
            repo.path().canonical_path().unwrap().display()
        );
        #[cfg(windows)]
        let expected = format!(
            "{}/worktrees/feat-archive-locked",
            repo.path().display().to_string().replace('\\', "/")
        );
        assert!(listed.contains(&expected));
        assert!(
            listed
                .lines()
                .filter_map(|line| line.strip_prefix("worktree "))
                .any(|path| {
                    Path::new(path).canonical_path().unwrap() == worktree.canonical_path().unwrap()
                })
        );
    }

    #[test]
    fn resolve_worktree_dir_sibling_strategy() {
        use crate::config::WorktreeStorage;
        let repo = PathBuf::from("/home/user/dev/myrepo");
        let app_dir = PathBuf::from("/home/user/.config/tuic/worktrees");
        assert_eq!(
            resolve_worktree_dir(&repo, &WorktreeStorage::Sibling, &app_dir),
            PathBuf::from("/home/user/dev/myrepo__wt")
        );
    }

    #[test]
    fn resolve_worktree_dir_appdir_strategy() {
        use crate::config::WorktreeStorage;
        let repo = PathBuf::from("/home/user/dev/myrepo");
        let app_dir = PathBuf::from("/home/user/.config/tuic/worktrees");
        assert_eq!(
            resolve_worktree_dir(&repo, &WorktreeStorage::AppDir, &app_dir),
            PathBuf::from("/home/user/.config/tuic/worktrees/myrepo")
        );
    }

    #[test]
    fn resolve_worktree_dir_inside_repo_strategy() {
        use crate::config::WorktreeStorage;
        let repo = PathBuf::from("/home/user/dev/myrepo");
        let app_dir = PathBuf::from("/home/user/.config/tuic/worktrees");
        assert_eq!(
            resolve_worktree_dir(&repo, &WorktreeStorage::InsideRepo, &app_dir),
            PathBuf::from("/home/user/dev/myrepo/.worktrees")
        );
    }

    #[test]
    fn resolve_worktree_dir_claude_code_default_strategy() {
        use crate::config::WorktreeStorage;
        let repo = PathBuf::from("/home/user/dev/myrepo");
        let app_dir = PathBuf::from("/home/user/.config/tuic/worktrees");
        assert_eq!(
            resolve_worktree_dir(&repo, &WorktreeStorage::ClaudeCodeDefault, &app_dir),
            PathBuf::from("/home/user/dev/myrepo/.claude/worktrees")
        );
    }

    #[test]
    fn merge_cleanup_entry_points_refuse_stale_force_confirmation() {
        let (_cfg, _guard) = isolated_config();
        let repo = setup_test_repo();
        let base = base_branch_of(repo.path());
        let worktree = dirty_worktree_with(repo.path(), "stale-merge-cleanup", false);
        let confirmed = dirty_fingerprint_at(&worktree).unwrap().0;
        fs::write(worktree.join("after-confirmation.txt"), "new work\n").unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let repo_path = repo.path().to_string_lossy().to_string();

        let finalize_error = finalize_merged_worktree_impl_with_confirmation(
            &state,
            repo_path.clone(),
            "stale-merge-cleanup".into(),
            "delete".into(),
            true,
            Some(&confirmed),
        )
        .err()
        .expect("stale confirmation must be rejected");
        assert!(
            finalize_error.contains("changed since confirmation"),
            "{finalize_error}"
        );

        let merge_error = merge_and_archive_worktree_impl_with_confirmation(
            &state,
            repo_path,
            "stale-merge-cleanup".into(),
            "stale-merge-cleanup".into(),
            base,
            "archive".into(),
            true,
            Some(&confirmed),
        )
        .err()
        .expect("stale confirmation must be rejected");
        assert!(
            merge_error.contains("changed since confirmation"),
            "{merge_error}"
        );
        assert!(worktree.join("after-confirmation.txt").exists());
    }
    #[cfg(unix)]
    mod orphan_removal_guard_critic {
        use super::*;

        use super::setup_orphan_repo as setup_test_repo;
        use crate::state::tests_support::{insert_dummy_session, set_session_cwd};

        fn detached(repo: &Path, name: &str) -> PathBuf {
            let path = repo.join(name);
            let out = tuic_ipc::process::background_command("git")
                .current_dir(repo)
                .args(["worktree", "add", "--detach"])
                .arg(&path)
                .arg("HEAD")
                .output()
                .expect("run git");
            assert!(out.status.success(), "{out:?}");
            path
        }

        fn guard(
            state: &AppState,
            repo: &Path,
            checkout: &Path,
            confirmed: &[&str],
        ) -> Result<(), String> {
            let confirmed: Vec<String> = confirmed.iter().map(|s| s.to_string()).collect();
            orphan_removal_guard(
                state,
                &repo.to_string_lossy(),
                &checkout.to_string_lossy(),
                false,
                &confirmed,
            )
        }

        // Catches: a session in a subdirectory of the checkout escaping the unreviewed-session
        // check on the confirmed path (exact cwd match instead of prefix).
        #[test]
        fn refuses_an_unreviewed_session_in_a_subdirectory() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "linked");
            fs::create_dir_all(linked.join("sub/deeper")).unwrap();
            let state = crate::state::tests_support::make_test_app_state();
            insert_dummy_session(&state, "agent");
            set_session_cwd(
                &state,
                "agent",
                &linked.join("sub/deeper").to_string_lossy(),
            );

            assert!(guard(&state, repo.path(), &linked, &[]).is_err());
            guard(&state, repo.path(), &linked, &["agent"]).expect("reviewed");
        }

        // Catches: a session in a sibling checkout whose name shares a string prefix
        // ("linked" vs "linked-2") being counted as inside this checkout.
        #[test]
        fn a_sibling_with_a_shared_name_prefix_is_not_unreviewed() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "linked");
            let sibling = detached(repo.path(), "linked-2");
            let state = crate::state::tests_support::make_test_app_state();
            insert_dummy_session(&state, "agent");
            set_session_cwd(&state, "agent", &sibling.to_string_lossy());

            guard(&state, repo.path(), &linked, &[]).expect("sibling is outside");
        }

        // Catches: the refusal text hiding which session was not reviewed, so the caller cannot
        // act on a 400.
        #[test]
        fn the_refusal_names_the_unreviewed_session_and_not_the_reviewed_one() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "linked");
            let state = crate::state::tests_support::make_test_app_state();
            for (id, name) in [("seen", "Seen Agent"), ("late", "Late Agent")] {
                insert_dummy_session(&state, id);
                set_session_cwd(&state, id, &linked.to_string_lossy());
                state
                    .session_maps
                    .sessions
                    .get(id)
                    .unwrap()
                    .lock()
                    .display_name = Some(name.to_string());
            }

            let error = guard(&state, repo.path(), &linked, &["seen"]).unwrap_err();

            assert!(error.contains("Late Agent"), "{error}");
            assert!(!error.contains("Seen Agent"), "{error}");
        }

        // Catches: an already-removed checkout with stale sessions still refusing the
        // confirmed removal (idempotent retry must succeed).
        #[test]
        fn a_missing_checkout_never_blocks() {
            let repo = setup_test_repo();
            let gone = repo.path().join("gone");
            let state = crate::state::tests_support::make_test_app_state();
            insert_dummy_session(&state, "agent");
            set_session_cwd(&state, "agent", &gone.to_string_lossy());

            guard(&state, repo.path(), &gone, &[]).expect("nothing left to protect");
        }
    }
    #[cfg(unix)]
    mod orphan_session_guard {
        use super::*;

        use super::setup_orphan_repo as setup_test_repo;
        use crate::state::tests_support::{insert_dummy_session, set_session_cwd};

        fn detached(repo: &Path, name: &str) -> PathBuf {
            let path = repo.join(name);
            let out = tuic_ipc::process::background_command("git")
                .current_dir(repo)
                .args(["worktree", "add", "--detach"])
                .arg(&path)
                .arg("HEAD")
                .output()
                .expect("run git");
            assert!(out.status.success(), "{out:?}");
            path
        }

        fn guard(state: &AppState, repo: &Path, checkout: &Path) -> Result<(), String> {
            orphan_cleanup_safety_with_sessions(
                state,
                &repo.to_string_lossy(),
                &checkout.to_string_lossy(),
            )
        }

        // Catches: automatic orphan cleanup removes a recent allocation, or the grace blocks an explicit request.
        #[test]
        fn recent_orphan_survives_automatic_cleanup_but_explicit_removal_works() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "recent-detached");
            reserve_worktree(repo.path(), &linked).unwrap();
            let state = crate::state::tests_support::make_test_app_state();
            let repo_path = repo.path().to_string_lossy();
            let linked_path = linked.to_string_lossy();
            let error = remove_orphan_checkout(&state, &repo_path, &linked_path, true, &[], None)
                .unwrap_err();
            assert!(error.contains("five minutes"), "{error}");
            assert!(linked.exists());
            remove_orphan_checkout_explicit(&state, &repo_path, &linked_path).unwrap();
            assert!(!linked.exists());
        }

        // Catches: confirmed removal bypassing the temp exclusion used by automatic cleanup.
        #[test]
        fn temporary_orphan_removal_refuses_automatic_and_confirmed_requests() {
            let repo = tuic_git::test_fixtures::setup_test_repo();
            let linked = detached(repo.path(), "temporary-checkout");
            let state = crate::state::tests_support::make_test_app_state();
            for safe_only in [true, false] {
                let error = remove_orphan_checkout(
                    &state,
                    &repo.path().to_string_lossy(),
                    &linked.to_string_lossy(),
                    safe_only,
                    &[],
                    None,
                )
                .unwrap_err();
                assert!(
                    error.contains("temporary directory"),
                    "{safe_only}: {error}"
                );
                assert!(linked.join("README.md").exists());
            }
        }

        // Catches: missing detached registrations being marked safe and auto-pruned before repair.
        #[test]
        fn missing_detached_registrations_require_explicit_cleanup() {
            let repo = setup_test_repo();
            let deleted = detached(repo.path(), "deleted-detached");
            let moved = detached(repo.path(), "moved-detached");
            fs::remove_dir_all(&deleted).unwrap();
            fs::rename(&moved, repo.path().join("new-location")).unwrap();
            let state = crate::state::tests_support::make_test_app_state();
            let repo_path = repo.path().to_string_lossy();
            let assessments = assess_orphan_cleanup_with_sessions(&state, &repo_path).unwrap();
            // Transport fixture captured from real Git state, consumed by the refresh-coordinator test.
            let inventory =
                tuic_git::worktree::get_worktree_inventory_raw(&repo_path, None).unwrap();
            println!(
                "2157_MISSING_ORPHAN_ASSESSMENTS={}",
                serde_json::json!({"diagnostics": inventory.worktree_diagnostics, "assessments": assessments})
            );
            assert_eq!(
                inventory.worktree_diagnostics.len(),
                2,
                "repair diagnostics must remain visible"
            );
            assert!(
                assessments.is_empty(),
                "unavailable registrations entered automatic cleanup: {assessments:?}"
            );
            for path in [&deleted, &moved] {
                assert!(
                    remove_orphan_checkout(
                        &state,
                        &repo_path,
                        &path.to_string_lossy(),
                        true,
                        &[],
                        None
                    )
                    .is_err(),
                    "automatic guard removed an unavailable registration"
                );
                remove_orphan_checkout(
                    &state,
                    &repo_path,
                    &path.to_string_lossy(),
                    false,
                    &[],
                    None,
                )
                .expect("explicit removal remains available");
            }
            assert_eq!(
                assess_orphan_cleanup_with_sessions(&state, &repo_path).unwrap(),
                [] as [OrphanCleanupReview; 0]
            );

            // A checkout may disappear after a safe assessment; the automatic guard must recheck.
            let late = detached(repo.path(), "vanishes-after-assessment");
            assert!(
                assess_orphan_cleanup_with_sessions(&state, &repo_path)
                    .unwrap()
                    .iter()
                    .any(|entry| entry.assessment.safe)
            );
            fs::remove_dir_all(&late).unwrap();
            assert!(
                remove_orphan_checkout(
                    &state,
                    &repo_path,
                    &late.to_string_lossy(),
                    true,
                    &[],
                    None
                )
                .is_err()
            );
            remove_orphan_checkout(
                &state,
                &repo_path,
                &late.to_string_lossy(),
                false,
                &[],
                None,
            )
            .unwrap();
        }

        // Catches: confirmed dirty orphans reaching git without force.
        #[test]
        fn confirmed_dirty_orphan_is_removed_2926() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "dirty-confirmed");
            fs::write(linked.join("untracked"), "reviewed").unwrap();
            let state = crate::state::tests_support::make_test_app_state();
            let fingerprint = tuic_git::worktree::dirty_fingerprint_at(&linked).unwrap().0;
            remove_orphan_checkout(
                &state,
                &repo.path().to_string_lossy(),
                &linked.to_string_lossy(),
                false,
                &[],
                Some(&fingerprint),
            )
            .expect("confirmed dirty checkout must be removed");
            assert!(!linked.exists());
        }

        // Catches: a stale confirmation deleting a checkout with newly added work.
        #[test]
        fn confirmed_dirty_orphan_rejects_new_changes_2926() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "dirty-changed");
            fs::write(linked.join("reviewed"), "reviewed").unwrap();
            let fingerprint = tuic_git::worktree::dirty_fingerprint_at(&linked).unwrap().0;
            fs::write(linked.join("new"), "new work").unwrap();
            let state = crate::state::tests_support::make_test_app_state();
            assert!(
                remove_orphan_checkout(
                    &state,
                    &repo.path().to_string_lossy(),
                    &linked.to_string_lossy(),
                    false,
                    &[],
                    Some(&fingerprint)
                )
                .is_err()
            );
            assert_eq!(fs::read_to_string(linked.join("new")).unwrap(), "new work");
            assert!(
                remove_orphan_checkout(
                    &state,
                    &repo.path().to_string_lossy(),
                    &linked.to_string_lossy(),
                    true,
                    &[],
                    None
                )
                .is_err()
            );
        }

        // Catches: new ignored entries being deleted after review without changing the fingerprint.
        #[test]
        fn confirmed_orphan_rejects_new_ignored_entry_2926() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "ignored-new");
            fs::write(linked.join(".gitignore"), "ignored*\n").unwrap();
            let fingerprint = tuic_git::worktree::dirty_fingerprint_at(&linked).unwrap().0;
            fs::write(linked.join("ignored-new"), "new work").unwrap();
            let state = crate::state::tests_support::make_test_app_state();
            let result = remove_orphan_checkout(
                &state,
                &repo.path().to_string_lossy(),
                &linked.to_string_lossy(),
                false,
                &[],
                Some(&fingerprint),
            );
            assert!(result.is_err(), "new ignored file must prevent removal");
            assert!(linked.join("ignored-new").exists());
        }

        // Catches: automatic cleanup deleting a checkout rescued by a branch after discovery.
        #[test]
        fn automatic_orphan_removal_rechecks_a_branch_restored_after_discovery() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "rescued-checkout");
            let state = crate::state::tests_support::make_test_app_state();
            let before =
                assess_orphan_cleanup_with_sessions(&state, &repo.path().to_string_lossy())
                    .unwrap();
            assert!(
                before.iter().any(|row| {
                    Path::new(&row.assessment.path) == linked && row.assessment.safe
                })
            );
            let rescue = tuic_ipc::process::background_command("git")
                .current_dir(&linked)
                .args(["branch", "rescued-active", "HEAD"])
                .output()
                .unwrap();
            assert!(rescue.status.success(), "{rescue:?}");
            assert_eq!(
                assess_orphan_cleanup_with_sessions(&state, &repo.path().to_string_lossy(),)
                    .unwrap(),
                [] as [crate::worktree::OrphanCleanupReview; 0]
            );

            let result = remove_orphan_checkout(
                &state,
                &repo.path().to_string_lossy(),
                &linked.to_string_lossy(),
                true,
                &[],
                None,
            );
            assert!(
                result.is_err(),
                "rescued active checkout was removed: {result:?}"
            );
            assert!(linked.exists(), "rescued active checkout must survive");
        }

        // Catches: an equality or exact-match cwd test, so an agent whose shell sits
        // in a subdirectory of the checkout is not seen and its checkout is removed.
        #[test]
        fn refuses_a_session_working_in_a_subdirectory_of_the_checkout() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "linked");
            fs::create_dir(linked.join("src")).unwrap();
            let state = crate::state::tests_support::make_test_app_state();
            insert_dummy_session(&state, "agent");
            set_session_cwd(&state, "agent", &linked.join("src").to_string_lossy());

            let error = guard(&state, repo.path(), &linked).expect_err("live session");
            assert!(error.contains("live session"), "{error}");
        }

        // Catches: a string-prefix cwd test, so a session in `wt-2` blocks the
        // cleanup of `wt` for ever (or, inverted, `wt` hides a session of `wt-2`).
        #[test]
        fn ignores_a_sibling_directory_whose_name_extends_the_checkout_name() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "wt");
            let sibling = repo.path().join("wt-2");
            fs::create_dir(&sibling).unwrap();
            let state = crate::state::tests_support::make_test_app_state();
            insert_dummy_session(&state, "agent");
            set_session_cwd(&state, "agent", &sibling.to_string_lossy());

            guard(&state, repo.path(), &linked)
                .expect("sibling session is not inside the checkout");
        }

        // Catches: comparing raw cwd text, so a session that entered the checkout
        // through a symlink is invisible to the guard.
        #[test]
        fn refuses_a_session_whose_cwd_reaches_the_checkout_through_a_symlink() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "linked");
            let alias = repo.path().join("alias");
            std::os::unix::fs::symlink(&linked, &alias).unwrap();
            let state = crate::state::tests_support::make_test_app_state();
            insert_dummy_session(&state, "agent");
            set_session_cwd(&state, "agent", &alias.to_string_lossy());

            assert!(guard(&state, repo.path(), &linked).is_err());
        }

        // Catches: reading only `cwd`, so a session created for a worktree but with
        // no OSC 7 cwd report yet does not protect that worktree.
        #[test]
        fn falls_back_to_the_session_worktree_when_the_cwd_is_unknown() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "linked");
            let state = crate::state::tests_support::make_test_app_state();
            insert_dummy_session(&state, "agent");
            state
                .session_maps
                .sessions
                .get("agent")
                .unwrap()
                .lock()
                .worktree = Some(WorktreeInfo {
                name: "linked".into(),
                path: linked.clone(),
                branch: None,
                base_repo: repo.path().to_path_buf(),
            });

            assert!(guard(&state, repo.path(), &linked).is_err());
        }

        // Catches: treating a session with no location as "inside everything", which
        // would block every orphan cleanup while any such session exists.
        #[test]
        fn a_session_with_no_cwd_and_no_worktree_blocks_nothing() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "linked");
            let state = crate::state::tests_support::make_test_app_state();
            insert_dummy_session(&state, "agent");

            guard(&state, repo.path(), &linked).expect("no location, no claim on the checkout");
        }

        // Catches: a dead session left in the registry blocking the cleanup for
        // ever — the exit path must drop it from what the guard reads.
        #[test]
        fn a_session_that_exited_no_longer_blocks_the_cleanup() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "linked");
            let state = Arc::new(crate::state::tests_support::make_test_app_state());
            insert_dummy_session(&state, "agent");
            set_session_cwd(&state, "agent", &linked.to_string_lossy());
            assert!(guard(&state, repo.path(), &linked).is_err());

            crate::pty::mark_session_exited("agent", &state);

            guard(&state, repo.path(), &linked).expect("exited session is gone");
        }

        // Catches: one live session flipping the verdict of every orphan in the
        // repo (a shared flag instead of a per-checkout check).
        #[test]
        fn assessment_marks_only_the_orphan_a_session_works_in() {
            let repo = setup_test_repo();
            let idle = detached(repo.path(), "idle");
            let busy = detached(repo.path(), "busy");
            let state = crate::state::tests_support::make_test_app_state();
            insert_dummy_session(&state, "agent");
            set_session_cwd(&state, "agent", &busy.to_string_lossy());

            let rows = assess_orphan_cleanup_with_sessions(&state, &repo.path().to_string_lossy())
                .unwrap();

            let row_of = |dir: &Path| {
                rows.iter()
                    .find(|row| Path::new(&row.assessment.path).ends_with(dir.file_name().unwrap()))
                    .expect("orphan listed")
            };
            assert!(row_of(&idle).assessment.safe);
            assert_eq!(
                row_of(&idle).live_sessions,
                [] as [crate::worktree::WorktreeLiveSession; 0]
            );
            assert!(!row_of(&busy).assessment.safe);
            assert_eq!(row_of(&busy).live_sessions.len(), 1);
        }

        // Catches: the live-session reason overwriting the git reason, so a dirty
        // checkout with a session in it hides the uncommitted work from the dialog.
        #[test]
        fn assessment_keeps_the_git_reason_next_to_the_live_session() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "linked");
            fs::write(linked.join("scratch.txt"), "unsaved").unwrap();
            let git_reason =
                tuic_git::worktree::assess_orphan_worktrees(&repo.path().to_string_lossy())
                    .unwrap()
                    .remove(0)
                    .reason
                    .expect("untracked file is unsafe");
            let state = crate::state::tests_support::make_test_app_state();
            insert_dummy_session(&state, "agent");
            set_session_cwd(&state, "agent", &linked.to_string_lossy());

            let rows = assess_orphan_cleanup_with_sessions(&state, &repo.path().to_string_lossy())
                .unwrap();

            let reason = rows[0].assessment.reason.clone().unwrap();
            assert!(reason.contains(&git_reason), "{reason}");
            assert!(reason.contains("live session"), "{reason}");
        }
    }

    mod orphan_keep_settled_critic {
        use super::*;

        use super::setup_orphan_repo as setup_test_repo;

        fn detached(repo: &Path, name: &str) -> PathBuf {
            let path = repo.join(name);
            let out = tuic_ipc::process::background_command("git")
                .current_dir(repo)
                .args(["worktree", "add", "--detach"])
                .arg(&path)
                .arg("HEAD")
                .output()
                .expect("run git");
            assert!(out.status.success(), "{out:?}");
            path
        }

        // Catches (critic-1367): the settled filter applied only to a "remove" answer, so a
        // "keep" answer after a Keep still reports "changed while it was being answered".
        #[test]
        fn a_keep_answer_after_a_keep_reports_nothing_pending() {
            let state = crate::state::tests_support::make_test_app_state();
            let repo = setup_test_repo();
            let repo_path = repo.path().to_str().unwrap();
            let generation = pending_cleanup(&state, repo_path);
            clear_orphan_cleanup_internal(&state, repo_path, &generation, true).unwrap();

            let error = answer_orphan_cleanup_internal(&state, repo_path, false).unwrap_err();

            assert_eq!(error, "No pending orphan cleanup for this repository");
        }

        // Catches (critic-1367): a new dialog inheriting the settled flag (or the old
        // Keep) from the entry it replaces, so after one Keep every later dialog is
        // unanswerable by agents and closes at once on the stale Keep.
        #[test]
        fn a_second_client_cannot_replace_a_kept_dialog() {
            let repo = setup_test_repo();
            let linked = detached(repo.path(), "linked");
            let repo_path = repo.path().to_string_lossy().to_string();
            let paths = vec![linked.to_string_lossy().to_string()];
            let state = crate::state::tests_support::make_test_app_state();
            let generation =
                begin_orphan_cleanup_internal(&state, &repo_path, paths.clone()).unwrap();
            clear_orphan_cleanup_internal(&state, &repo_path, &generation, true).unwrap();

            assert!(begin_orphan_cleanup_internal(&state, &repo_path, paths).is_err());
            assert_eq!(pending_answer(&state, &repo_path), Some(false));
        }

        // Catches (critic-1367): a confirmed removal that settles the entry like a Keep, or
        // a Keep on a repo with no dialog creating a phantom entry that a later "remove"
        // answer would then trip over.
        #[test]
        fn clearing_without_a_dialog_leaves_nothing_to_answer() {
            let state = crate::state::tests_support::make_test_app_state();

            assert!(clear_orphan_cleanup_internal(&state, "/repo", "missing", true).is_err());
            assert!(clear_orphan_cleanup_internal(&state, "/repo", "missing", false).is_err());

            let error = answer_orphan_cleanup_internal(&state, "/repo", true).unwrap_err();
            assert_eq!(error, "No pending orphan cleanup for this repository");
            assert_eq!(pending_answer(&state, "/repo"), None);
        }
    }
}

#[cfg(test)]
#[path = "worktree_pr_proof_tests.rs"]
mod pr_proof_tests;
