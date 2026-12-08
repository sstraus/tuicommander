//! Backend-owned Keep leases, unattended cleanup timing and post-merge steps.
use crate::{AppState, worktree};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{Arc, LazyLock},
    time::Duration,
};

static POLICY_LOCK: LazyLock<parking_lot::Mutex<()>> =
    LazyLock::new(|| parking_lot::Mutex::new(()));

// DEFERRED (2026-12-06) — one profile cleanup owner removes duplicate schedulers,
// but Keep requests handled by a standby still bypass this process-local mutex
// (SXC-9, story 3363-9b79); cross-process Keep/archive ordering remains separate.
/// Serialize Keep changes with unattended effects in this host. A choice made
/// before an archive starts must win, including while its preflight is running.
pub(crate) fn lock() -> parking_lot::MutexGuard<'static, ()> {
    POLICY_LOCK.lock()
}

pub(crate) const SCHEMA: &str = "CREATE TABLE worktree_cleanup_keeps (
    repo_path TEXT NOT NULL, checkout_path TEXT NOT NULL, fingerprint TEXT,
    expires_ms INTEGER NOT NULL, human_keep INTEGER NOT NULL, PRIMARY KEY (repo_path, checkout_path)
);";
const KEEP_MS: i64 = 24 * 60 * 60 * 1000;
const REINSPECT_MS: i64 = 10 * 60 * 1000;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The only durable Keep owner. Expired and changed-checkout leases are removed
/// on access; the scheduler also expires records even when their repo is closed.
fn connection() -> Result<rusqlite::Connection, String> {
    crate::db::open_with(
        &crate::db::path(crate::db::TUIC_DB),
        &crate::db::TUIC_SCHEMA,
    )
    .map_err(|error| error.to_string())
}

pub(crate) fn keep(
    repo: &str,
    path: &str,
    fingerprint: Option<&str>,
    duration_ms: i64,
    human: bool,
) -> Result<(), String> {
    let _guard = lock();
    let conn = connection()?;
    conn.execute(
        "DELETE FROM worktree_cleanup_keeps WHERE expires_ms <= ?1",
        [now_ms()],
    )
    .map_err(|error| error.to_string())?;
    conn.execute("INSERT INTO worktree_cleanup_keeps VALUES (?1, ?2, ?3, ?4, ?5)
        ON CONFLICT(repo_path, checkout_path) DO UPDATE SET fingerprint = ?3, expires_ms = CASE WHEN fingerprint IS ?3 THEN MAX(expires_ms, ?4) ELSE ?4 END, human_keep = CASE WHEN fingerprint IS ?3 THEN MAX(human_keep, ?5) ELSE ?5 END",
        params![repo, path, fingerprint, now_ms() + duration_ms, human])
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) fn is_kept(repo: &str, path: &str) -> Result<bool, String> {
    let conn = connection()?;
    let lease = conn
        .query_row(
            "SELECT fingerprint, expires_ms FROM worktree_cleanup_keeps
        WHERE repo_path = ?1 AND checkout_path = ?2",
            params![repo, path],
            |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some((fingerprint, expires)) = lease else {
        return Ok(false);
    };
    // Unknown state does not revoke a human Keep. A known, changed state does.
    let current = worktree::dirty_fingerprint_at(Path::new(path))
        .ok()
        .map(|value| value.0);
    if expires > now_ms() && (fingerprint.is_none() || current.is_none() || current == fingerprint)
    {
        return Ok(true);
    }
    conn.execute(
        "DELETE FROM worktree_cleanup_keeps WHERE repo_path = ?1 AND checkout_path = ?2 AND fingerprint IS ?3 AND expires_ms = ?4",
        params![repo, path, fingerprint, expires],
    )
    .map_err(|error| error.to_string())?;
    Ok(false)
}

pub(crate) fn is_human_kept(repo: &str, path: &str) -> Result<bool, String> {
    if !is_kept(repo, path)? {
        return Ok(false);
    }
    connection()?.query_row("SELECT human_keep FROM worktree_cleanup_keeps WHERE repo_path = ?1 AND checkout_path = ?2", params![repo, path], |row| row.get::<_, bool>(0)).optional().map(|value| value.unwrap_or(false)).map_err(|error| error.to_string())
}

/// The automatic-delete transport calls this immediately before Git mutation.
pub(crate) fn guard_automatic_delete(repo: &str, workspace_id: &str) -> Result<(), String> {
    if let Ok(workspace) = worktree::resolve_any_workspace(Path::new(repo), workspace_id)
        && is_kept(repo, &workspace.path)?
    {
        return Err("Worktree kept by the shared cleanup policy".into());
    }
    Ok(())
}

pub(crate) fn keep_pending(repo: &str, paths: &[String]) -> Result<(), String> {
    for path in paths {
        let fingerprint = worktree::dirty_fingerprint_at(Path::new(path))
            .ok()
            .map(|value| value.0);
        keep(repo, path, fingerprint.as_deref(), KEEP_MS, true)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CleanupDecision {
    pub eligible: bool,
    pub reason: &'static str,
    pub detail: String,
}

/// One eligibility verdict for unattended cleanup and every client's display.
pub(crate) fn cleanup_decision(
    status: &worktree::WorkspaceLifecycleStatus,
    untracked: Option<usize>,
    live: &[worktree::WorktreeLiveSession],
) -> CleanupDecision {
    let (eligible, reason, detail) = if status.error.is_some()
        || status.commit_status == worktree::WorkspaceCommitStatus::Unknown
    {
        (
            false,
            "uncertain",
            status
                .error
                .clone()
                .unwrap_or_else(|| "completion proof is unknown".into()),
        )
    } else if status.commit_status != worktree::WorkspaceCommitStatus::Merged {
        (false, "unmerged", "work is not integrated".into())
    } else if status.removal_safety != worktree::WorkspaceRemovalSafety::Safe
        || status.dirty_files != Some(0)
        || untracked != Some(0)
        || status.missing_checkout
        || !live.is_empty()
        || !status.submodule_unpushed_commits.is_empty()
    {
        (false, "safety-blocked", "removal needs review".into())
    } else if status.tip.is_none() || status.base.is_none() || status.dirty_fingerprint.is_none() {
        (
            false,
            "uncertain",
            "completion proof cannot bind the checkout state".into(),
        )
    } else {
        (true, "merged", "merged and safe to archive".into())
    };
    CleanupDecision {
        eligible,
        reason,
        detail,
    }
}

/// Called by the backend clock, never by a client refresh. Each candidate gets
/// at most two attempts and each attempt obtains a fresh proof and fingerprint.
pub(crate) fn archive_tick(state: &Arc<AppState>, repo: &str) -> Result<(), String> {
    let settings = crate::config::load_repo_settings();
    let local = crate::config::load_repo_local_config_from_path(Path::new(repo));
    let enabled = settings
        .repos
        .get(repo)
        .and_then(|entry| entry.auto_archive_merged)
        .or_else(|| local.and_then(|entry| entry.auto_archive_merged))
        .unwrap_or_else(|| crate::config::load_repo_defaults().auto_archive_merged);
    if !enabled {
        return Ok(());
    }
    for (id, workspace) in worktree::get_worktree_paths(repo.to_owned())? {
        if workspace.path == repo || is_kept(repo, &workspace.path)? {
            continue;
        }
        let mut proven_tip = None;
        for attempt in 0..2 {
            // DEFERRED (2026-12-06) — inspection sees only this process's live
            // PTYs. A standby-hosted session is not covered by selecting one
            // cleanup owner (SXC-7, story 3363-9b79).
            let preview = worktree::inspect_worktree_removal(state, Path::new(repo), &id);
            let status = &preview.lifecycle;
            if !preview.cleanup_decision.eligible
                || proven_tip
                    .as_ref()
                    .is_some_and(|tip| Some(tip) != status.tip.as_ref())
            {
                keep(
                    repo,
                    &workspace.path,
                    status.dirty_fingerprint.as_deref(),
                    REINSPECT_MS,
                    false,
                )?;
                break;
            }
            proven_tip = status.tip.clone();
            // A Keep from another client during inspection wins over this tick.
            if is_kept(repo, &workspace.path)? {
                break;
            }
            match worktree::finalize_merged_worktree_impl_with_confirmation(
                state,
                repo.to_owned(),
                id.clone(),
                worktree::ARCHIVE_AND_DROP_BRANCH.to_owned(),
                false,
                status.dirty_fingerprint.as_deref(),
            ) {
                Ok(result) if result.action != "needs_confirmation" => break,
                Ok(_) => {
                    keep(
                        repo,
                        &workspace.path,
                        status.dirty_fingerprint.as_deref(),
                        REINSPECT_MS,
                        false,
                    )?;
                    break;
                }
                Err(error) if attempt == 1 => {
                    tracing::warn!(repo, workspace = id, %error, "Automatic archive kept worktree");
                    keep(
                        repo,
                        &workspace.path,
                        status.dirty_fingerprint.as_deref(),
                        REINSPECT_MS,
                        false,
                    )?;
                }
                Err(_) => {}
            }
        }
    }
    Ok(())
}

pub(crate) fn spawn_cleanup_scheduler(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut clock = tokio::time::interval(Duration::from_secs(60));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            clock.tick().await;
            let state = state.clone();
            if let Err(error) = tokio::task::spawn_blocking(move || {
                if let Ok(conn) = connection() {
                    let _ = conn.execute(
                        "DELETE FROM worktree_cleanup_keeps WHERE expires_ms <= ?1",
                        [now_ms()],
                    );
                }
                let repos: Vec<String> = state
                    .repo_watchers
                    .iter()
                    .map(|entry| entry.key().clone())
                    .collect();
                for repo in repos {
                    if let Err(error) = archive_tick(&state, &repo) {
                        tracing::warn!(repo, %error, "Worktree archive tick failed");
                    }
                    if let Err(error) = worktree::sweep_archive_retention_impl(&state, &repo) {
                        tracing::warn!(repo, %error, "Archive retention tick failed");
                    }
                }
            })
            .await
            {
                tracing::warn!(%error, "Worktree cleanup scheduler failed");
            }
        }
    });
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CleanupStep {
    Worktree,
    Switch,
    Pull,
    DeleteLocal,
    DeleteRemote,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CleanupRequest {
    pub repo_path: String,
    pub workspace_id: String,
    pub branch_name: String,
    pub base_branch: String,
    pub steps: Vec<CleanupStep>,
    #[serde(default)]
    pub keep_worktree: bool,
    #[serde(default)]
    pub is_cross_repository: bool,
    pub worktree_action: Option<String>,
    #[serde(default)]
    pub worktree_dirty: bool,
    pub worktree_fingerprint: Option<String>,
    #[serde(default)]
    pub unstash: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StepReport {
    pub id: CleanupStep,
    pub error: Option<String>,
    pub note: Option<String>,
}

/// A typed, sequential command. Stop at the first failure; never report later
/// destructive steps as successful when a preceding step did not complete.
pub(crate) fn post_merge_cleanup_impl(
    state: &Arc<AppState>,
    request: CleanupRequest,
) -> Result<Vec<StepReport>, String> {
    crate::git::validate_branch_name(&request.branch_name)?;
    crate::git::validate_branch_name(&request.base_branch)?;
    let repo = Path::new(&request.repo_path);
    let kept_path = if request.keep_worktree {
        worktree::resolve_any_workspace(repo, &request.workspace_id)
            .ok()
            .filter(|workspace| workspace.branch == request.branch_name)
            .map(|workspace| workspace.path)
    } else {
        None
    };
    if let Some(path) = &kept_path {
        keep_pending(&request.repo_path, std::slice::from_ref(path))?;
    }
    let mut reports = Vec::new();
    let mut branch_warning = None;
    for step in &request.steps {
        if *step == CleanupStep::DeleteRemote && request.is_cross_repository {
            continue;
        }
        let mut note = None;
        let result = (|| -> Result<(), String> {
            match step {
                CleanupStep::Worktree => {
                    if let Some(action) = &request.worktree_action {
                        if !matches!(action.as_str(), "archive" | "delete") {
                            return Err("Invalid cleanup action".into());
                        }
                        if request.worktree_dirty && request.worktree_fingerprint.is_none() {
                            return Err("force requires expectedFingerprint from the confirmed lifecycle status".into());
                        }
                        let result = worktree::finalize_merged_worktree_impl_with_confirmation(
                            state,
                            request.repo_path.clone(),
                            request.workspace_id.clone(),
                            action.clone(),
                            request.worktree_dirty,
                            request.worktree_fingerprint.as_deref(),
                        )?;
                        if result.action == "needs_confirmation" {
                            return Err("Worktree state changed since confirmation; review it before cleanup".into());
                        }
                        branch_warning = result.branch_delete_warning;
                        note = branch_warning
                            .as_ref()
                            .map(|reason| format!("Branch kept: {reason}"));
                    }
                }
                CleanupStep::Switch => {
                    worktree::switch_branch_impl(
                        state,
                        request.repo_path.clone(),
                        request.base_branch.clone(),
                        false,
                        true,
                    )?;
                    if request.unstash {
                        crate::git_cli::git_cmd(repo).args(["stash", "pop"]).run()?;
                    }
                }
                CleanupStep::Pull => {
                    crate::git_cli::git_cmd(repo)
                        .timeout(crate::git_cli::FETCH_TIMEOUT)
                        .args(["pull", "--ff-only"])
                        .run()?;
                }
                CleanupStep::DeleteLocal => {
                    if branch_warning.is_some() {
                        return Err("Branch kept because worktree cleanup could not prove it safe to delete".into());
                    }
                    // Query the ref, not an English Git error message. A previous cleanup may already have removed it.
                    let probe = crate::git_cli::git_cmd(repo)
                        .args([
                            "show-ref",
                            "--verify",
                            "--quiet",
                            &format!("refs/heads/{}", request.branch_name),
                        ])
                        .run_raw()?;
                    let exists = match probe.status.code() {
                        Some(0) => true,
                        Some(1) => false,
                        _ => {
                            return Err(format!(
                                "Cannot inspect local branch: {}",
                                String::from_utf8_lossy(&probe.stderr)
                            ));
                        }
                    };
                    if exists {
                        if request.branch_name
                            == worktree::get_remote_default_branch(&request.repo_path)?
                        {
                            return Err("Refusing to delete the default branch".into());
                        }
                        if let Ok(workspace) =
                            worktree::resolve_any_workspace(repo, &request.workspace_id)
                        {
                            if workspace.branch != request.branch_name {
                                return Err("Workspace branch changed before cleanup".into());
                            }
                            worktree::guard_suspended_workspace(repo, &request.workspace_id)?;
                            for session in
                                worktree::live_sessions_in(state, Path::new(&workspace.path))
                            {
                                let _ =
                                    crate::pty::close_pty_core(state, &session.session_id, false);
                            }
                        }
                        worktree::delete_local_branch_impl(
                            &request.repo_path,
                            &request.branch_name,
                            &request.workspace_id,
                            request.keep_worktree,
                        )?;
                        if request.keep_worktree {
                            if let Some(path) = &kept_path {
                                keep_pending(&request.repo_path, std::slice::from_ref(path))?;
                            }
                            note = Some("Worktree kept — HEAD is now detached".into());
                        } else {
                            state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
                                repo_path: request.repo_path.clone(),
                                workspace_id: request.workspace_id.clone(),
                                branch: request.branch_name.clone(),
                            });
                        }
                    }
                }
                CleanupStep::DeleteRemote => {
                    let remote = crate::git_cli::git_cmd(repo)
                        .timeout(crate::git_cli::FETCH_TIMEOUT)
                        .args([
                            "ls-remote",
                            "--heads",
                            "origin",
                            &format!("refs/heads/{}", request.branch_name),
                        ])
                        .run()?;
                    if !remote.stdout.trim().is_empty() {
                        crate::git_cli::git_cmd(repo)
                            .timeout(crate::git_cli::FETCH_TIMEOUT)
                            .args(["push", "origin", "--delete", &request.branch_name])
                            .run()?;
                    }
                }
            }
            Ok(())
        })();
        let failed = result.is_err();
        reports.push(StepReport {
            id: step.clone(),
            error: result.err(),
            note,
        });
        if failed {
            break;
        }
    }
    state.invalidate_repo_caches(&request.repo_path);
    Ok(reports)
}

pub(crate) async fn post_merge_cleanup_internal(
    state: Arc<AppState>,
    request: CleanupRequest,
) -> Result<Vec<StepReport>, String> {
    tokio::task::spawn_blocking(move || post_merge_cleanup_impl(&state, request))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn post_merge_cleanup(
    state: tauri::State<'_, Arc<AppState>>,
    request: CleanupRequest,
) -> Result<Vec<StepReport>, String> {
    post_merge_cleanup_internal(state.inner().clone(), request).await
}

/// Read or change the shared lease. Clients hold only a render projection.
pub(crate) fn workspace_cleanup_keep_impl(
    state: &AppState,
    repo_path: &str,
    workspace_id: &str,
    kept: Option<bool>,
) -> Result<bool, String> {
    let workspace = worktree::resolve_any_workspace(Path::new(repo_path), workspace_id)?;
    if let Some(kept) = kept {
        if kept {
            keep_pending(repo_path, std::slice::from_ref(&workspace.path))?;
        } else {
            let _guard = lock();
            connection()?.execute("DELETE FROM worktree_cleanup_keeps WHERE repo_path = ?1 AND checkout_path = ?2", params![repo_path, workspace.path]).map_err(|error| error.to_string())?;
        }
        state.invalidate_repo_caches(repo_path);
        let _ = state.event_bus.send(crate::state::AppEvent::RepoChanged {
            repo_path: repo_path.to_owned(),
            kind: crate::repo_watcher::RepoChangeKind::GitState,
        });
        #[cfg(feature = "desktop")]
        if let Some(handle) = state.app_handle.read().as_ref() {
            use tauri::Emitter;
            let _ = handle.emit(
                "repo-changed",
                serde_json::json!({"repo_path": repo_path, "kind": "git-state"}),
            );
        }
    }
    is_kept(repo_path, &workspace.path)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn workspace_cleanup_keep(
    state: tauri::State<'_, Arc<AppState>>,
    repo_path: String,
    workspace_id: String,
    kept: Option<bool>,
) -> Result<bool, String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        workspace_cleanup_keep_impl(&state, &repo_path, &workspace_id, kept)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
#[path = "worktree_policy_tests.rs"]
mod tests;
