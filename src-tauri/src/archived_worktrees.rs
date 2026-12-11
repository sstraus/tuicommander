//! Host side of the explicit "Remove archived worktrees" action: the live-session
//! port and cache invalidation around the domain in `tuic_git::archived_worktrees`.

use crate::state::AppState;
use crate::worktree::live_sessions_in;
use std::path::Path;
#[cfg(feature = "desktop")]
use std::sync::Arc;
#[cfg(feature = "desktop")]
use tauri::State;

/// Every checkout parked in `__archived/` with size, status and removal blocker.
pub(crate) fn list_archived_worktrees_impl(
    state: &AppState,
    repo_path: &str,
) -> Result<Vec<tuic_git::archived_worktrees::ArchivedCheckout>, String> {
    tuic_git::archived_worktrees::list_archived_worktrees(Path::new(repo_path), |path| {
        live_sessions_in(state, path).is_empty()
    })
}

/// Remove the confirmed archived checkouts, keeping every branch and archive ref.
pub(crate) fn remove_archived_worktrees_impl(
    state: &AppState,
    repo_path: &str,
    paths: &[String],
) -> Result<tuic_git::archived_worktrees::ArchivedRemovalReport, String> {
    let report = tuic_git::archived_worktrees::remove_archived_worktrees(
        Path::new(repo_path),
        paths,
        |path| live_sessions_in(state, path).is_empty(),
    )?;
    if !report.removed.is_empty() {
        state.invalidate_repo_caches(repo_path);
    }
    Ok(report)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn list_archived_worktrees(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
) -> Result<Vec<tuic_git::archived_worktrees::ArchivedCheckout>, String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || list_archived_worktrees_impl(&state, &repo_path))
        .await
        .map_err(|error| format!("Task panic: {error}"))?
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn remove_archived_worktrees(
    state: State<'_, Arc<AppState>>,
    repo_path: String,
    paths: Vec<String>,
) -> Result<tuic_git::archived_worktrees::ArchivedRemovalReport, String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || remove_archived_worktrees_impl(&state, &repo_path, &paths))
        .await
        .map_err(|error| format!("Task panic: {error}"))?
}
