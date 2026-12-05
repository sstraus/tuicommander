use crate::AppState;
use crate::pty::resolve_shell;
use std::net::SocketAddr;
use std::sync::Arc;
#[cfg(feature = "desktop")]
use tauri::Emitter;

use super::mcp_transport::insert_optional_value;
use super::mcp_transport::run_blocking_handler;
use super::mcp_transport::to_json_or_error;
use super::mcp_transport_catalogue::DEBUG_ACTIONS;
use super::mcp_transport_catalogue::REMOTE_ACTIONS;
use super::mcp_transport_catalogue::REPO_ACTIONS;
use super::mcp_transport_catalogue::UI_ACTIONS;
#[cfg(feature = "dictation")]
use super::mcp_transport_catalogue::VOICE_ACTIONS;
use super::mcp_transport_catalogue::validate_mcp_repo_path;
use super::mcp_transport_peer::PEER_IDENTITY_BIND_LOCK;
use super::mcp_transport_session_agent::require_action;
use super::mcp_transport_session_agent::require_path;

#[cfg(test)]
pub(super) static WORKTREE_LIST_TIMINGS: std::sync::LazyLock<
    dashmap::DashMap<String, Vec<(String, std::time::Duration)>>,
> = std::sync::LazyLock::new(dashmap::DashMap::new);

pub(super) async fn handle_remote_update(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> serde_json::Value {
    let action = match require_action(args, "remote", REMOTE_ACTIONS) {
        Ok(action) => action,
        Err(error) => return error,
    };
    let Some(id) = args["connection_id"].as_str().filter(|id| !id.is_empty()) else {
        return serde_json::json!({"error": "remote action requires connection_id"});
    };
    let result = match action {
        "preview" => crate::remote_update::prepare(state, id).await,
        "update" => {
            let Some(count) = args["confirmed_sessions"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
            else {
                return serde_json::json!({"error": "remote update requires confirmed_sessions"});
            };
            let Some(digest) = args["expected_sha256"].as_str() else {
                return serde_json::json!({"error": "remote update requires expected_sha256"});
            };
            crate::remote_update::update_and_restart(state, id, count, digest).await
        }
        _ => {
            return serde_json::json!({"error": format!("Unknown remote action {action}. Available: {REMOTE_ACTIONS}")});
        }
    };
    match result {
        Ok(preview) => to_json_or_error(preview),
        Err(error) => serde_json::json!({"error": error}),
    }
}

/// The spelling under which `repo add` stores a repository path.
fn registered_spelling(path: &str) -> std::io::Result<String> {
    let canonical = std::fs::canonicalize(path)?;
    Ok(tuic_core::path_spelling::portable_spelling(
        &canonical.to_string_lossy(),
    ))
}

pub(super) async fn handle_github(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> serde_json::Value {
    let action = match require_action(args, "repo", REPO_ACTIONS) {
        Ok(a) => a,
        Err(e) => return e,
    };
    match action {
        "status" => {
            // Cross-repo aggregate (or the one repo named by `path`): for each workspace repo, return branch/ahead/behind/open PRs
            // Reads from poller cache to avoid fan-out API calls
            let repo_data = crate::config::load_repositories();
            let repo_order = repo_data
                .get("repoOrder")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            // Same spelling `repo add` stores, so a trailing slash or symlink still matches.
            // An unresolvable path keeps its raw spelling and is reported as unregistered.
            let requested = args["path"]
                .as_str()
                .map(|raw| registered_spelling(raw).unwrap_or_else(|_| raw.to_string()));
            let requested = requested.as_deref();
            if let Some(requested) = requested
                && !repo_order.iter().any(|p| p.as_str() == Some(requested))
            {
                let given = args["path"].as_str().unwrap_or(requested);
                return serde_json::json!({"error": format!(
                    "Path '{given}' is not a registered repository. Use repo action=list to see registered paths."
                )});
            }
            let mut results: Vec<serde_json::Value> = Vec::new();
            for path_val in &repo_order {
                let Some(path) = path_val.as_str() else {
                    continue;
                };
                if requested.is_some_and(|requested| requested != path) {
                    continue;
                }
                let info = crate::git::get_repo_info_cached(state, path);
                if !info.is_git_repo {
                    continue;
                }
                let gh = crate::github::get_github_status_cached(state, path);
                let (open_prs, failing_ci) =
                    state
                        .git_cache
                        .github_status
                        .get(path)
                        .map_or((0, 0), |prs| {
                            (
                                prs.len(),
                                prs.iter().filter(|p| p.checks.failed > 0).count(),
                            )
                        });
                results.push(serde_json::json!({
                    "path": path,
                    "branch": info.branch,
                    "status": info.status,
                    "ahead": gh.ahead,
                    "behind": gh.behind,
                    "open_prs": open_prs,
                    "failing_ci": failing_ci,
                }));
            }
            serde_json::json!(results)
        }
        other => serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'repo'. Available: {}", other, REPO_ACTIONS
        )}),
    }
}

/// Create a PTY session in the given directory, returning the session ID.
/// Reuses the same setup as `session action=create` but with fixed defaults.
fn create_session_in_dir(state: &Arc<AppState>, cwd: &str) -> Result<String, String> {
    let shell = resolve_shell(None);
    super::session::spawn_pty_session(
        state.clone(),
        shell,
        Some(cwd.to_string()),
        24,
        80,
        None,
        super::session::RequestedIdentity::default(),
    )
    .map_err(|(_, body)| {
        body.0
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("spawn failed")
            .to_string()
    })
}

pub(super) fn worktree_remove_success_response(
    branch_delete_warning: Option<String>,
    removal_rule: &str,
) -> serde_json::Value {
    let mut response = serde_json::json!({"ok": true, "removal_rule": removal_rule});
    insert_optional_value(
        response
            .as_object_mut()
            .expect("worktree remove response is an object"),
        "branch_delete_warning",
        branch_delete_warning.map(serde_json::Value::String),
    );
    response
}

/// A detached checkout has no branch to name: it is removed by its own path,
/// under the same safety verdict as the orphan sweep.
async fn remove_detached_checkout(
    state: &Arc<AppState>,
    repo_path: String,
    worktree_path: String,
    force: bool,
    expected_fingerprint: Option<String>,
) -> serde_json::Value {
    // Agent requests cannot establish that the owner confirmed a dirty checkout.
    let _ = (force, expected_fingerprint);
    let state = state.clone();
    match tokio::task::spawn_blocking(move || {
        crate::worktree::remove_orphan_checkout_explicit(&state, &repo_path, &worktree_path)
    })
    .await
    {
        Ok(Ok(())) => serde_json::json!({"ok": true}),
        Ok(Err(error)) => serde_json::json!({"error": error}),
        Err(error) => {
            serde_json::json!({"error": format!("orphan removal task failed: {error}")})
        }
    }
}

#[cfg(test)]
pub(super) async fn handle_worktree(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    is_claude_code: bool,
) -> serde_json::Value {
    handle_worktree_with_caller(state, args, is_claude_code, None).await
}

async fn handle_worktree_with_caller(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    is_claude_code: bool,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let action = match require_action(args, "repo", REPO_ACTIONS) {
        Ok(a) => a,
        Err(e) => return e,
    };
    match action {
        "branch_integrations" | "branch_integration" => {
            let path = match require_path(args, action) {
                Ok(path) => path,
                Err(error) => return error,
            };
            if let Err(error) = validate_mcp_repo_path(&path) {
                return error;
            }
            let single = action == "branch_integration";
            let branch = args["branch"].as_str().map(str::to_owned);
            if single && branch.is_none() {
                return serde_json::json!({"error":"Action 'branch_integration' requires 'branch' parameter"});
            }
            let proof_state = Arc::clone(state);
            match tokio::task::spawn_blocking(move || {
                let repo = std::path::Path::new(&path);
                if let Some(branch) = branch.filter(|_| single) {
                    crate::worktree::branch_integration(&proof_state, repo, &branch)
                        .map(to_json_or_error)
                } else {
                    crate::worktree::branch_integrations(&proof_state, repo).map(to_json_or_error)
                }
            })
            .await
            {
                Ok(Ok(result)) => result,
                Ok(Err(error)) => serde_json::json!({"error":error}),
                Err(error) => {
                    serde_json::json!({"error":format!("branch integration task failed: {error}")})
                }
            }
        }
        "worktree_list" => {
            let path = match require_path(args, "worktree_list") {
                Ok(p) => p,
                Err(e) => return e,
            };
            if let Err(e) = validate_mcp_repo_path(&path) {
                return e;
            }
            #[cfg(test)]
            let inventory_started = std::time::Instant::now();
            let inventory_path = path.clone();
            let mut wts = match tokio::task::spawn_blocking(move || {
                crate::worktree::get_worktree_paths(inventory_path)
            })
            .await
            {
                Ok(Ok(wts)) => wts,
                Ok(Err(error)) => return serde_json::json!({"error": error}),
                Err(error) => {
                    return serde_json::json!({"error": format!("worktree inventory task failed: {error}")});
                }
            };
            #[cfg(test)]
            WORKTREE_LIST_TIMINGS
                .entry(path.clone())
                .or_default()
                .push(("inventory".into(), inventory_started.elapsed()));
            // Keep full, fresh checkout safety fields, but share the sidebar's
            // ref-keyed merge proofs instead of rerunning every integration read.
            // GitHub evidence is cache-only here; monitoring fills it separately.
            let mut lifecycle_handles = Vec::with_capacity(wts.len());
            for (workspace_id, workspace) in &wts {
                let workspace_id = workspace_id.clone();
                let workspace = workspace.clone();
                let base_repo = path.clone();
                #[cfg(test)]
                let queued = std::time::Instant::now();
                lifecycle_handles.push(tokio::task::spawn_blocking(move || {
                    #[cfg(test)]
                    let started = std::time::Instant::now();
                    #[cfg(test)]
                    let _ = tuic_git::worktree::take_lifecycle_timings();
                    let lifecycle = tuic_git::worktree::inspect_workspace_listing_with_pr(
                        std::path::Path::new(&base_repo),
                        &workspace,
                        crate::worktree::merged_github_pr_proves_tip_cached,
                    );
                    #[cfg(test)]
                    WORKTREE_LIST_TIMINGS
                        .entry(base_repo.clone())
                        .or_default()
                        .extend([
                            (
                                format!("{workspace_id}: queue"),
                                started.duration_since(queued),
                            ),
                            (
                                format!("{workspace_id}: inspect {:?}", workspace.path),
                                started.elapsed(),
                            ),
                        ]);
                    #[cfg(test)]
                    WORKTREE_LIST_TIMINGS
                        .entry(base_repo.clone())
                        .or_default()
                        .extend(
                            tuic_git::worktree::take_lifecycle_timings()
                                .into_iter()
                                .map(|(stage, elapsed)| {
                                    (format!("{workspace_id}: {stage}"), elapsed)
                                }),
                        );
                    (workspace_id, lifecycle)
                }));
            }
            for handle in lifecycle_handles {
                match handle.await {
                    Ok((workspace_id, lifecycle)) => {
                        if let Some(workspace) = wts.get_mut(&workspace_id) {
                            workspace.lifecycle_status = Some(lifecycle);
                        }
                    }
                    Err(error) => {
                        return serde_json::json!({
                            "error": format!("worktree lifecycle task failed: {error}")
                        });
                    }
                }
            }
            to_json_or_error(wts)
        }
        "worktree_lifecycle" => {
            let path = match require_path(args, "worktree_lifecycle") {
                Ok(path) => path,
                Err(error) => return error,
            };
            if let Err(error) = validate_mcp_repo_path(&path) {
                return error;
            }
            let workspace_id = match args["branch"].as_str() {
                Some(id) => id.to_owned(),
                None => {
                    return serde_json::json!({"error": "Action 'worktree_lifecycle' requires 'branch' parameter"});
                }
            };
            let state = Arc::clone(state);
            match tokio::task::spawn_blocking(move || {
                crate::worktree::inspect_worktree_removal(
                    &state,
                    std::path::Path::new(&path),
                    &workspace_id,
                )
            })
            .await
            {
                Ok(preview) => to_json_or_error(preview),
                Err(error) => {
                    serde_json::json!({"error": format!("worktree lifecycle task failed: {error}")})
                }
            }
        }
        "worktree_create" => {
            let path = match require_path(args, "worktree_create") {
                Ok(p) => p,
                Err(e) => return e,
            };
            if let Err(e) = validate_mcp_repo_path(&path) {
                return e;
            }
            let branch = args["branch"].as_str().map(|s| s.to_string());
            let base_ref = args["base_ref"].as_str().map(|s| s.to_string());

            // Generate a branch name if not specified
            let branch_name = branch.unwrap_or_else(|| {
                let existing: Vec<String> = match crate::worktree::get_worktree_paths(path.clone())
                {
                    // Branch names, so read the records — the keys are workspace ids.
                    Ok(wts) => wts.into_values().map(|w| w.branch).collect(),
                    Err(e) => {
                        tracing::warn!("Failed to list worktrees for name generation: {e}");
                        vec![]
                    }
                };
                crate::worktree::generate_worktree_name(&existing)
            });

            match super::worktree_routes::create_worktree_shared(
                state,
                super::worktree_routes::CreateWorktreeOptions {
                    base_repo: path.clone(),
                    branch_name,
                    base_ref,
                    creator_session: resolve_mcp_origin_pty(state, mcp_session_id),
                    spawn_session: args["spawn_session"].as_bool().unwrap_or(false),
                    creator_peer: resolve_mcp_origin_session(state, mcp_session_id),
                    create_branch: true,
                },
            )
            .await
            {
                Ok(created) => {
                    let wt_path = created.path;
                    let branch_name = created.branch;
                    let mut response = serde_json::json!({
                        "worktree_path": &wt_path,
                        // The id `action=worktree_remove` asks for.
                        "workspace_id": &created.workspace_id,
                        "branch": &branch_name,
                        "base_commit": &created.base_commit,
                        "creator_session": &created.creator_session,
                        // The same value the HTTP route returns, not a second
                        // rendering of it: one payload, two carriers, so the two
                        // transports cannot describe the same workspace
                        // differently (#734-ca73).
                        "instructions": &created.instructions,
                        "worktree_rename": &created.instructions["worktree_rename"],
                    });
                    // Optionally spawn a PTY session in the new worktree
                    if args["spawn_session"].as_bool().unwrap_or(false) {
                        match create_session_in_dir(state, &wt_path) {
                            Ok(sid) => {
                                response["session_id"] = serde_json::json!(sid);
                            }
                            Err(e) => {
                                response["session_error"] = serde_json::json!(e);
                            }
                        }
                    }
                    if let Some(setup_script) = created.setup_script {
                        response["setup_script"] = setup_script;
                    }
                    if let Some(setup_script_error) = created.setup_script_error {
                        response["setup_script_error"] = setup_script_error;
                    }
                    // Add structured hint for Claude Code clients to spawn a subagent in the worktree
                    if is_claude_code {
                        // Sanitize branch name to prevent prompt injection via backticks/newlines
                        let safe_branch = branch_name.replace('`', "'").replace('\n', " ");
                        response["cc_agent_hint"] = serde_json::json!({
                            "worktree_path": wt_path,
                            "suggested_prompt": format!(
                                "Work in the worktree at `{}`. Use absolute paths for ALL file operations \
                                (Read, Edit, Glob, Grep). For git commands, use `cd {} && git ...`. \
                                The branch is `{}`.",
                                wt_path, wt_path, safe_branch,
                            )
                        });
                    }
                    response
                }
                Err((_status, body)) => body.0,
            }
        }
        "worktree_remove" => {
            let path = match require_path(args, "worktree_remove") {
                Ok(p) => p,
                Err(e) => return e,
            };
            if let Err(e) = validate_mcp_repo_path(&path) {
                return e;
            }
            if let Some(worktree_path) = args["worktree_path"].as_str() {
                return remove_detached_checkout(
                    state,
                    path,
                    worktree_path.to_owned(),
                    args["force"].as_bool().unwrap_or(false),
                    args["expected_fingerprint"].as_str().map(str::to_owned),
                )
                .await;
            }
            let workspace_id = match args["branch"].as_str() {
                Some(b) => b.to_string(),
                None => {
                    return serde_json::json!({"error": "Action 'worktree_remove' requires 'branch' parameter"});
                }
            };
            let force = args["force"].as_bool().unwrap_or(false);
            let delete_branch = args["delete_branch"].as_bool().unwrap_or(!force);
            let override_lock = args["override_lock"].as_bool().unwrap_or(false);
            let expected_fingerprint = args["expected_fingerprint"].as_str().map(str::to_owned);
            if force && expected_fingerprint.is_none() {
                return serde_json::json!({"error": "force requires expected_fingerprint from worktree_lifecycle after user confirmation"});
            }
            let path_for_remove = path.clone();
            let workspace_id_for_remove = workspace_id.clone();
            let preview_state = Arc::clone(state);
            let result = tokio::task::spawn_blocking(move || {
                let warnings = crate::worktree::inspect_worktree_removal(
                    &preview_state,
                    std::path::Path::new(&path_for_remove),
                    &workspace_id_for_remove,
                )
                .warnings;
                let archive = crate::worktree::resolve_archive_script(&path_for_remove);
                let outcome = crate::worktree::remove_worktree_by_workspace_id_with_confirmation(
                    &preview_state,
                    &path_for_remove,
                    &workspace_id_for_remove,
                    delete_branch,
                    archive.as_deref(),
                    force,
                    override_lock,
                    expected_fingerprint.as_deref(),
                )?;
                Ok::<_, String>((outcome, warnings))
            })
            .await;
            match result {
                Ok(Ok((outcome, warnings))) => {
                    state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
                        repo_path: path.clone(),
                        workspace_id: workspace_id.clone(),
                        branch: outcome.branch,
                    });
                    let mut response = worktree_remove_success_response(
                        outcome.branch_delete_warning,
                        &outcome.removal_rule,
                    );
                    response["warnings"] = serde_json::json!(warnings);
                    response
                }
                Ok(Err(e)) => serde_json::json!({"error": e}),
                Err(e) => serde_json::json!({
                    "error": format!("worktree removal task failed to complete: {e}")
                }),
            }
        }
        "archived_list" | "archived_remove" => {
            let path = match require_path(args, action) {
                Ok(path) => path,
                Err(error) => return error,
            };
            if let Err(error) = validate_mcp_repo_path(&path) {
                return error;
            }
            let remove = action == "archived_remove";
            let only = args["worktree_path"].as_str().map(str::to_owned);
            let state = state.clone();
            match tokio::task::spawn_blocking(move || {
                if !remove {
                    return crate::archived_worktrees::list_archived_worktrees_impl(&state, &path)
                        .map(to_json_or_error);
                }
                let paths = match only {
                    Some(one) => vec![one],
                    None => crate::archived_worktrees::list_archived_worktrees_impl(&state, &path)?
                        .into_iter()
                        .map(|checkout| checkout.path)
                        .collect(),
                };
                crate::archived_worktrees::remove_archived_worktrees_impl(&state, &path, &paths)
                    .map(to_json_or_error)
            })
            .await
            {
                Ok(Ok(value)) => value,
                Ok(Err(error)) => serde_json::json!({"error": error}),
                Err(error) => {
                    serde_json::json!({"error": format!("archived worktree task failed: {error}")})
                }
            }
        }
        "orphan_cleanup_answer" => {
            let path = match require_path(args, "orphan_cleanup_answer") {
                Ok(path) => path,
                Err(error) => return error,
            };
            if let Err(error) = validate_mcp_repo_path(&path) {
                return error;
            }
            let remove = match args["decision"].as_str() {
                Some("remove") => true,
                Some("keep") => false,
                _ => return serde_json::json!({"error": "decision must be remove or keep"}),
            };
            let state = state.clone();
            match tokio::task::spawn_blocking(move || {
                crate::worktree::answer_orphan_cleanup_internal(&state, &path, remove)
            })
            .await
            {
                Ok(Ok(())) => serde_json::json!({"ok": true}),
                Ok(Err(error)) => serde_json::json!({"error": error}),
                Err(error) => {
                    serde_json::json!({"error": format!("orphan cleanup answer task failed: {error}")})
                }
            }
        }
        "branch_delete" => {
            let path = match require_path(args, "branch_delete") {
                Ok(path) => path,
                Err(error) => return error,
            };
            if let Err(error) = validate_mcp_repo_path(&path) {
                return error;
            }
            let Some(branch) = args["branch"].as_str().map(str::to_owned) else {
                return serde_json::json!({"error":"Action 'branch_delete' requires 'branch' parameter"});
            };
            let proof_state = Arc::clone(state);
            match tokio::task::spawn_blocking(move || {
                crate::worktree::delete_integrated_local_branch(&proof_state, &path, &branch)
            })
            .await
            {
                Ok(Ok(deleted)) if deleted.proof == "archived" => serde_json::json!({
                    "ok":true,
                    "proof":deleted.proof,
                    "archive_ref":deleted.archive_ref
                }),
                Ok(Ok(deleted)) => serde_json::json!({"ok":true,"proof":deleted.proof}),
                Ok(Err(error)) => serde_json::json!({"error":error}),
                Err(error) => {
                    serde_json::json!({"error":format!("branch deletion task failed: {error}")})
                }
            }
        }
        other => serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'repo'. Available: {}", other, REPO_ACTIONS
        )}),
    }
}

fn handle_debug(state: &Arc<AppState>, args: &serde_json::Value) -> serde_json::Value {
    let action = match require_action(args, "debug", DEBUG_ACTIONS) {
        Ok(a) => a,
        Err(e) => return e,
    };
    match action {
        "agent_detection" => {
            let session_ids: Vec<String> = if let Some(sid) = args["session_id"].as_str() {
                vec![sid.to_string()]
            } else {
                state
                    .session_maps
                    .sessions
                    .iter()
                    .map(|e| e.key().clone())
                    .collect()
            };
            let results: Vec<serde_json::Value> = session_ids.iter().map(|sid| {
                let entry = match state.session_maps.sessions.get(sid) {
                    Some(e) => e,
                    None => return serde_json::json!({ "error": "session not found", "session_id": sid }),
                };
                let session = entry.value().lock();
                #[cfg(not(windows))]
                {
                    let raw_fd = session.master.as_raw_fd();
                    let pgid = session.master.process_group_leader();
                    let name = pgid.and_then(|p| crate::pty::process_name_from_pid(p as u32));
                    let classified = name.as_deref().and_then(crate::pty::classify_agent);
                    serde_json::json!({
                        "session_id": sid,
                        "master_raw_fd": raw_fd,
                        "process_group_leader": pgid,
                        "process_name": name,
                        "classified_agent": classified,
                        "child_pid": session._child.process_id(),
                    })
                }
                #[cfg(windows)]
                {
                    let child_pid = session._child.process_id();
                    let leaf = child_pid.and_then(crate::pty::deepest_descendant_pid);
                    let name = leaf.and_then(crate::pty::process_name_from_pid);
                    let classified = name.as_deref().and_then(crate::pty::classify_agent);
                    serde_json::json!({
                        "session_id": sid,
                        "child_pid": child_pid,
                        "leaf_pid": leaf,
                        "process_name": name,
                        "classified_agent": classified,
                    })
                }
            }).collect();
            serde_json::json!(results)
        }
        "logs" => {
            let level_filter = args["level"].as_str();
            let source_filter = args["source"].as_str();
            let limit = args["limit"].as_u64().unwrap_or(50) as usize;
            let buf = state.log_buffer.lock();
            let all = buf.get_entries(0);
            let filtered: Vec<_> = all
                .into_iter()
                .filter(|e| level_filter.is_none_or(|l| e.level == l))
                .filter(|e| source_filter.is_none_or(|s| e.source == s))
                .collect();
            let start = filtered.len().saturating_sub(limit);
            serde_json::json!(filtered[start..])
        }
        "sessions" => {
            let sessions: Vec<serde_json::Value> = state
                .session_maps
                .sessions
                .iter()
                .map(|entry| {
                    let sid = entry.key().clone();
                    let session = entry.value().lock();
                    #[cfg(not(windows))]
                    let pgid = session.master.process_group_leader();
                    #[cfg(windows)]
                    let pgid = session._child.process_id();
                    #[cfg(not(windows))]
                    let process_name =
                        pgid.and_then(|p| crate::pty::process_name_from_pid(p as u32));
                    #[cfg(windows)]
                    let process_name = pgid.and_then(crate::pty::process_name_from_pid);
                    serde_json::json!({
                        "session_id": sid,
                        "cwd": session.cwd,
                        "child_pid": session._child.process_id(),
                        "foreground_pgid": pgid,
                        "foreground_process": process_name,
                    })
                })
                .collect();
            serde_json::json!(sessions)
        }
        "invoke_js" => {
            // invoke_js executes arbitrary JS in the WebView — it is served only by
            // handle_debug_unified, which shares the HTTP route's evaluation guard.
            serde_json::json!({"error": "invoke_js must be called via the debug tool"})
        }
        other => serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'debug'. Available: {}", other, DEBUG_ACTIONS
        )}),
    }
}

/// Bound for one read from a connected daemon; a stalled host cannot hold the list.
const REMOTE_REPO_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// GET one repository route from the daemon that owns `connection_id`.
async fn remote_repo_get(
    state: &AppState,
    connection_id: &str,
    route: &str,
    repo_path: &str,
) -> Result<serde_json::Value, String> {
    let base = state
        .remote
        .base_url(connection_id)
        .ok_or("remote connection is not connected")?;
    let mut url = reqwest::Url::parse(&base).map_err(|error| error.to_string())?;
    url.set_path(route);
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("path", repo_path);
        if let Some(token) = state.remote.token(connection_id) {
            query.append_pair("token", &token);
        }
    }
    // The URL carries the owner token as `?token=`: never echo it.
    let response = state
        .remote
        .http_client()
        .get(url)
        .timeout(REMOTE_REPO_READ_TIMEOUT)
        .send()
        .await
        .map_err(|error| error.without_url().to_string())?;
    let status = response.status();
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|error| error.without_url().to_string())?;
    if !status.is_success() {
        return Err(body["error"]
            .as_str()
            .map_or_else(|| format!("HTTP {status}"), str::to_owned));
    }
    Ok(body)
}

/// A repository registered under a remote connection lives on that host. Local
/// git cannot see its path, so the owning daemon answers for its row.
async fn remote_repo_row(
    state: &AppState,
    connection_id: &str,
    path: &str,
    mut entry: serde_json::Value,
) -> serde_json::Value {
    let (info, worktrees) = tokio::join!(
        remote_repo_get(state, connection_id, "/repo/info", path),
        remote_repo_get(state, connection_id, "/worktrees/paths", path),
    );
    match info {
        Ok(info) => {
            if entry["name"].as_str().is_none_or(str::is_empty) {
                entry["name"] = info["name"].clone();
            }
            entry["branch"] = info["branch"].clone();
            entry["status"] = info["status"].clone();
            entry["is_git_repo"] = info["is_git_repo"].clone();
        }
        Err(error) => {
            entry["status"] = serde_json::json!("unavailable");
            entry["remote_error"] = serde_json::json!(error);
            return entry;
        }
    }
    match worktrees {
        Ok(map) if map.as_object().is_some_and(|map| !map.is_empty()) => {
            entry["worktrees"] = map;
        }
        Ok(_) => {}
        Err(error) => entry["worktree_error"] = serde_json::json!(error),
    }
    entry
}

/// Rows for `repo action=list`, in `repoOrder`. Remote rows are read from their
/// daemons concurrently; local rows from the local git caches.
pub(super) async fn repo_list_rows(
    state: &AppState,
    repo_data: &serde_json::Value,
) -> Vec<serde_json::Value> {
    let repos = repo_data
        .get("repos")
        .cloned()
        .unwrap_or(serde_json::json!({}));
    let repo_order = repo_data
        .get("repoOrder")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut repo_group: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    if let Some(groups_obj) = repo_data.get("groups").and_then(|g| g.as_object()) {
        for group in groups_obj.values() {
            let group_name = group["name"].as_str().unwrap_or("").to_string();
            for path in group["repoOrder"].as_array().into_iter().flatten() {
                if let Some(path) = path.as_str() {
                    repo_group.insert(path.to_string(), group_name.clone());
                }
            }
        }
    }

    let mut results: Vec<serde_json::Value> = Vec::new();
    let mut remote_rows = Vec::new();
    for path in repo_order.iter().filter_map(|p| p.as_str()) {
        let repo_entry = repos.get(path);
        let display_name = repo_entry
            .and_then(|r| r["displayName"].as_str())
            .unwrap_or("");
        let mut entry = serde_json::json!({ "path": path });
        if let Some(group_name) = repo_group.get(path) {
            entry["group"] = serde_json::json!(group_name);
        }
        super::mcp_transport_catalogue::tag_repo_connection(&mut entry, repo_entry);
        if let Some(connection_id) = entry["connection_id"].as_str().map(str::to_owned) {
            entry["name"] = serde_json::json!(display_name);
            remote_rows.push((results.len(), connection_id, path.to_owned()));
            results.push(entry);
            continue;
        }

        let info = crate::git::get_repo_info_cached(state, path);
        entry["name"] = serde_json::json!(if display_name.is_empty() {
            &info.name
        } else {
            display_name
        });
        entry["branch"] = serde_json::json!(info.branch);
        entry["status"] = serde_json::json!(info.status);
        entry["is_git_repo"] = serde_json::json!(info.is_git_repo);
        // Include ahead/behind for git repos with remotes
        if info.is_git_repo {
            let gh = crate::github::get_github_status_cached(state, path);
            if gh.has_remote {
                entry["ahead"] = serde_json::json!(gh.ahead);
                entry["behind"] = serde_json::json!(gh.behind);
            }
        }
        match crate::worktree::get_worktree_paths_cached(state, path) {
            Ok(inventory) if !inventory.worktree_paths.is_empty() => {
                entry["worktrees"] = to_json_or_error(&inventory.worktree_paths)
            }
            Err(error) => entry["worktree_error"] = serde_json::json!(error),
            _ => {}
        }
        results.push(entry);
    }

    let filled = futures_util::future::join_all(remote_rows.into_iter().map(
        |(index, connection_id, path)| {
            let entry = results[index].clone();
            async move {
                (
                    index,
                    remote_repo_row(state, &connection_id, &path, entry).await,
                )
            }
        },
    ))
    .await;
    for (index, entry) in filled {
        results[index] = entry;
    }
    results
}

async fn handle_repo_listing(state: &Arc<AppState>, args: &serde_json::Value) -> serde_json::Value {
    let action = match require_action(args, "repo", REPO_ACTIONS) {
        Ok(a) => a,
        Err(e) => return e,
    };
    match action {
        "list" => {
            let repo_data = crate::config::load_repositories();
            serde_json::json!(repo_list_rows(state, &repo_data).await)
        }
        "active" => {
            let repo_data = crate::config::load_repositories();
            let active_path = match repo_data.get("activeRepoPath").and_then(|v| v.as_str()) {
                Some(p) => p.to_string(),
                None => return serde_json::json!({"active": null}),
            };

            let info = crate::git::get_repo_info_cached(state, &active_path);

            // Find group membership
            let groups = repo_data
                .get("groups")
                .cloned()
                .unwrap_or(serde_json::json!({}));
            let mut group_name: Option<String> = None;
            if let Some(groups_obj) = groups.as_object() {
                for (_gid, group) in groups_obj {
                    if let Some(order) = group["repoOrder"].as_array()
                        && order.iter().any(|p| p.as_str() == Some(&active_path))
                    {
                        group_name = group["name"].as_str().map(|s| s.to_string());
                        break;
                    }
                }
            }

            let mut result = serde_json::json!({
                "path": active_path,
                "name": info.name,
                "branch": info.branch,
                "status": info.status,
            });
            if let Some(gn) = group_name {
                result["group"] = serde_json::json!(gn);
            }
            result
        }
        other => serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'repo'. Available: {}", other, REPO_ACTIONS
        )}),
    }
}

/// The TUIC session behind an MCP call, when the caller is bound to a PTY.
/// `None` for an unbound caller — never guess one, a wrong id would send a
/// toast click to somebody else's terminal.
pub(super) fn resolve_mcp_origin_session(
    state: &Arc<AppState>,
    mcp_session_id: Option<&str>,
) -> Option<String> {
    mcp_session_id.and_then(|mcp_sid| state.mcp.to_session.get(mcp_sid).map(|s| s.value().clone()))
}

/// Parent identity for a bound managed child. Root and unbound callers have none.
pub(super) fn resolve_mcp_parent_session(
    state: &Arc<AppState>,
    mcp_session_id: Option<&str>,
) -> Option<String> {
    resolve_mcp_origin_session(state, mcp_session_id).and_then(|peer| {
        state
            .session_maps
            .session_parent
            .get(&peer)
            .map(|parent| parent.value().clone())
    })
}

/// The live PTY behind this MCP connection, keyed as `sessions` keys it.
///
/// Not the peer id: a hand-opened tab registers under its `$TUIC_SESSION`
/// while its PTY carries the UUID `create_pty` minted, and anything bound to a
/// terminal (hands-free, a progress entry) holds the PTY key.
pub(super) fn resolve_mcp_origin_pty(
    state: &Arc<AppState>,
    mcp_session_id: Option<&str>,
) -> Option<String> {
    resolve_mcp_origin_session(state, mcp_session_id)
        .and_then(|peer| state.live_pty_for_peer(&peer))
}

pub(super) fn resolve_mcp_origin_repo_path(
    state: &Arc<AppState>,
    mcp_session_id: Option<&str>,
) -> Option<String> {
    let caller_tuic = resolve_mcp_origin_session(state, mcp_session_id);
    caller_tuic
        .as_ref()
        .and_then(|tuic| {
            state
                .peer_agents
                .get(tuic)
                .and_then(|p| p.project.clone())
                .or_else(|| {
                    // Resolution, not equality: `sessions` is keyed by the UUID
                    // `create_pty` minted, while a peer is keyed by its
                    // `$TUIC_SESSION`. The two are the same value only for a
                    // spawn-registered child, so reading `sessions` under the
                    // peer id answered "no cwd" for every hand-opened tab — and
                    // `progress` then refused the report as `project_required`
                    // with the cwd sitting in the map under the other key.
                    state
                        .live_pty_for_peer(tuic)
                        .and_then(|pty| {
                            state
                                .session_maps
                                .sessions
                                .get(&pty)
                                .map(|s| s.lock().cwd.clone())
                        })
                        .flatten()
                })
        })
        .or_else(|| {
            mcp_session_id.and_then(|sid| {
                state
                    .mcp
                    .sessions
                    .get(sid)
                    .and_then(|m| m.repo_path.clone())
            })
        })
}

fn parse_progress_report_input(
    args: &serde_json::Value,
) -> Result<crate::progress::ProgressReportInput, serde_json::Value> {
    let kind = args["type"]
        .as_str()
        .ok_or_else(|| {
            serde_json::json!({"error": format!(
                "progress requires 'type'; {}",
                crate::progress::ProgressKind::REPORTABLE_TYPES
            )})
        })
        .and_then(|value| {
            crate::progress::ProgressKind::parse_reportable(value)
                .map_err(|error| serde_json::json!({"error": error}))
        })?;
    let text = args["text"]
        .as_str()
        .ok_or_else(|| serde_json::json!({"error": "progress requires 'text'"}))?
        .to_string();
    Ok(crate::progress::ProgressReportInput {
        kind,
        text,
        step: args["step"].as_str().map(str::to_string),
        question: args
            .get("question")
            .filter(|value| !value.is_null())
            .map(|value| {
                serde_json::from_value(value.clone()).map_err(|error| {
                    serde_json::json!({
                        "error": crate::progress::invalid_question(&error.to_string())
                    })
                })
            })
            .transpose()?,
    })
}

/// The agent type of the peer that is reporting, for the per-agent half of
/// `progress_tracking`. It comes from the peer's live PTY session, which is the
/// only place an agent type is recorded — the MCP session knows a client name,
/// and a client name is not an agent.
fn resolve_mcp_origin_agent_type(
    state: &Arc<AppState>,
    mcp_session_id: Option<&str>,
) -> Option<Arc<str>> {
    let peer = resolve_mcp_origin_session(state, mcp_session_id)?;
    let pty = state.live_pty_for_peer(&peer)?;
    state
        .session_maps
        .session_states
        .get(&pty)
        .and_then(|entry| entry.agent_type.clone())
}

/// Speak into the conversation this caller is the target of.
///
/// The binding is the whole security property, and it is checked in
/// `dictation::commands` rather than here: a model may drive only the
/// hands-free conversation armed for its terminal or native ACP channel.
/// Unbound and replaced channels cannot drive the current conversation.
#[cfg(feature = "dictation")]
pub(super) fn handle_voice(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    use crate::dictation::{DictationState, commands as dictation};
    use tauri::Manager;

    let action = match require_action(args, "voice", VOICE_ACTIONS) {
        Ok(action) => action,
        Err(error) => return error,
    };

    let pty = resolve_mcp_origin_pty(state, mcp_session_id);
    let origin = mcp_session_id.and_then(|id| {
        state
            .mcp
            .acp_origins
            .get(id)
            .map(|entry| entry.value().clone())
    });
    if pty.is_none() && origin.is_none() {
        return serde_json::json!({"error":
            "This connection is not bound to a terminal or AI Chat, so there is no conversation to speak into"
        });
    }
    let app_handle = state.app_handle.read();
    let Some(app) = app_handle.as_ref() else {
        return serde_json::json!({"error": "TUICommander is still starting up"});
    };
    let dictation_state = app.state::<DictationState>();
    let caller = pty.or_else(|| {
        let bound = dictation::hands_free_status(&dictation_state).session_id?;
        origin
            .as_ref()
            .filter(|origin| crate::dictation::adapters::chat_caller(state, origin, &bound))
            .map(|_| bound)
    });
    let Some(caller) = caller else {
        return serde_json::json!({"available": false, "error": "This AI Chat is not the bound voice target"});
    };
    let caller = dictation::Caller::Model(&caller);

    match action {
        "speak" => {
            let Some(text) = args["text"].as_str() else {
                return serde_json::json!({"error": "Missing 'text' for action=speak"});
            };
            let turn = args["turn"].as_u64();
            match dictation::speak(&dictation_state, caller, text, turn) {
                Ok(reply) => to_json_or_error(reply),
                Err(error) => {
                    serde_json::json!({"available": false, "unavailableReason": error, "error": error})
                }
            }
        }
        "stop" => match dictation::stop_speaking(&dictation_state, caller) {
            Ok(status) => to_json_or_error(status),
            Err(error) => {
                serde_json::json!({"available": false, "unavailableReason": error, "error": error})
            }
        },
        // Status answers whether this caller *could* speak, so it checks the
        // binding too: a model bound elsewhere must be told it is not the
        // target rather than shown another conversation's queue.
        "status" => match dictation::speech_status_for(
            &dictation_state,
            caller,
            args["utterance_id"].as_str(),
        ) {
            Ok(status) => to_json_or_error(status),
            Err(error) => {
                serde_json::json!({"available": false, "unavailableReason": error, "error": error})
            }
        },
        other => serde_json::json!({"error": format!(
            "Unknown voice action '{other}'. Available: {VOICE_ACTIONS}"
        )}),
    }
}

/// Voice needs a microphone, a speaker and the dictation stack, none of which
/// the headless binary builds. Reported as unavailable rather than as an
/// unknown tool, so a model reads one consistent reason on both builds.
#[cfg(not(feature = "dictation"))]
pub(super) fn handle_voice(
    state: &Arc<AppState>,
    _args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    if resolve_mcp_origin_pty(state, mcp_session_id).is_none() {
        return serde_json::json!({"error":
            "This connection is not bound to a terminal, so there is no conversation to speak into"
        });
    }
    serde_json::json!({
        "available": false,
        "unavailable_reason": "This TUICommander build has no audio support",
    })
}

/// The grouped wire contract reuses the service inputs and their owners.
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum WorkflowToolAction {
    Neutral {
        input: Box<crate::workflows::neutral_api::model::NeutralAction>,
    },
}

/// One generator for the whole tool, so every shared subtype
/// is written once in root `$defs`. This schema is the tool's `inputSchema` root, so the
/// `#/$defs/...` references resolve. Inlining copied the graph types into each designer
/// action and grew the tool past the 65536-byte search budget (#2743-9a94).
pub(super) fn workflow_action_schema() -> serde_json::Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let mut schema = serde_json::to_value(generator.into_root_schema_for::<WorkflowToolAction>())
        .expect("workflow input schema");
    schema.as_object_mut().unwrap().remove("$schema");
    schema
}

/// The native `story` tool takes one `StoryAction` as its whole arguments (#2804-6bd7).
pub(super) fn story_action_schema() -> serde_json::Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let mut schema =
        serde_json::to_value(generator.into_root_schema_for::<crate::stories::StoryAction>())
            .expect("story input schema");
    schema.as_object_mut().unwrap().remove("$schema");
    schema
}

fn workflow_pr_review_unbound(error: &str) -> serde_json::Value {
    serde_json::json!({
        "error": format!("{error}. Ask the project owner to use Review with workflow in the PR details."),
        "code": "pr_review_caller_unbound",
        "effect": "not_started",
        "retryable": false,
    })
}

pub(super) fn handle_workflow(
    state: &Arc<AppState>,
    caller: super::guards::CallerAuthority,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let action: WorkflowToolAction = match serde_json::from_value(args.clone()) {
        Ok(action) => action,
        Err(error) => {
            return serde_json::json!({"error": format!("invalid workflow action: {error}")});
        }
    };
    match action {
        WorkflowToolAction::Neutral { input } => {
            if !caller.is_owner() {
                return serde_json::json!({"error":"neutral workflow requires a local or authenticated caller"});
            }
            let manual_review = matches!(
                input.as_ref(),
                crate::workflows::neutral_api::model::NeutralAction::StartPrReview { .. }
            );
            let bound = resolve_mcp_origin_pty(state, mcp_session_id)
                .and_then(|pty| {
                    Some((
                        crate::progress::project_for_session(state, &pty)?,
                        resolve_mcp_origin_session(state, mcp_session_id)?,
                    ))
                })
                .or_else(|| {
                    let origin = state.mcp.acp_origins.get(mcp_session_id?)?;
                    let snapshot = state.acp.snapshot(origin.connection_id).ok()?;
                    if snapshot.generation != origin.generation || snapshot.settlement.is_some() {
                        return None;
                    }
                    let peer = origin.peer_id.as_deref()?;
                    Some((
                        state.acp.peer_root(peer)?.to_string_lossy().into_owned(),
                        peer.to_owned(),
                    ))
                });
            let Some((project, identity)) = bound else {
                let error = "neutral workflow requires a bound live managed session with a project";
                return if manual_review {
                    workflow_pr_review_unbound(error)
                } else {
                    serde_json::json!({"error":error})
                };
            };
            match crate::workflows::neutral_api::neutral_action(
                state,
                &project,
                *input,
                Some(crate::workflows::NativeCaller::Agent(identity)),
            ) {
                Ok(reply) => {
                    crate::workflows::neutral_api::agent_view::compact(to_json_or_error(reply))
                }
                Err(error)
                    if manual_review
                        && error
                            == crate::workflows::neutral_api::refusal::NATIVE_CALLER_UNBOUND =>
                {
                    workflow_pr_review_unbound(&error)
                }
                Err(error) => serde_json::json!({"error":error}),
            }
        }
    }
}

pub(super) fn handle_story(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let pty = resolve_mcp_origin_pty(state, mcp_session_id);
    let acp_peer = mcp_session_id.and_then(|id| {
        let origin = state.mcp.acp_origins.get(id)?;
        let snapshot = state.acp.snapshot(origin.connection_id).ok()?;
        (snapshot.generation == origin.generation && snapshot.settlement.is_none())
            .then(|| origin.peer_id.clone())
            .flatten()
    });
    if pty.is_none() && acp_peer.is_none() {
        return serde_json::json!({"error": "story requires a bound live managed session"});
    }
    let action: crate::stories::StoryAction = match serde_json::from_value(args.clone()) {
        Ok(value) => value,
        Err(error) => return serde_json::json!({"error": format!("invalid story action: {error}")}),
    };
    if let Some(pty) = pty {
        let Some(project) = crate::progress::project_for_session(state, &pty) else {
            return serde_json::json!({"error": "calling session has no registered project"});
        };
        to_json_or_error(crate::stories::story_action_for_session(
            state,
            &project,
            action,
            Some(&pty),
        ))
    } else {
        to_json_or_error(crate::stories::story_action_for_acp_peer(
            state,
            &acp_peer.unwrap(),
            action,
        ))
    }
}

/// Host-originated mail shares peer identity locking and payload-free wake routing.
pub(crate) fn queue_peer_notice(
    state: &AppState,
    recipient: &str,
    message: crate::state::AgentMessage,
) -> bool {
    let message_id = message.id.clone();
    let timestamp = {
        let _guard = PEER_IDENTITY_BIND_LOCK.lock();
        if !state.peer_agents.contains_key(recipient) {
            return false;
        }
        state.push_agent_inbox(recipient, message)
    };
    if crate::pty::route_registered_orchestrator_mail(state, recipient, &message_id, timestamp)
        .is_none()
    {
        let live_pty = state.live_pty_for_peer(recipient);
        if state.assign_agent_delivery(recipient, &message_id, live_pty.is_some())
            == crate::state::AgentDeliveryAssignment::Terminal
            && let Some(session_id) = live_pty
        {
            let outcome = crate::pty::deliver_notice_to_managed_pty(
                state,
                &session_id,
                crate::pty::PEER_MAIL_WAKE,
            );
            crate::pty::settle_terminal_delivery(state, recipient, &message_id, outcome);
        }
    }
    true
}

pub(super) async fn handle_progress(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    // Progress reaches the user. Child outcomes belong to the parent's mail lane,
    // before journal writes, notifications or blocked-state changes can occur.
    if let Some(parent) = resolve_mcp_parent_session(state, mcp_session_id) {
        return serde_json::json!({"error": format!(
            "Managed children must not call progress; report to your parent with agent action=send to={parent} message=<RESULT or BLOCKED report>."
        )});
    }
    let input = match parse_progress_report_input(args) {
        Ok(input) => input,
        Err(error) => return error,
    };
    let author = resolve_mcp_origin_session(state, mcp_session_id);
    let agent_name = resolve_mcp_origin_session(state, mcp_session_id)
        .and_then(|id| state.peer_agents.get(&id).map(|peer| peer.name.clone()));
    let agent_type = resolve_mcp_origin_agent_type(state, mcp_session_id);
    let workspace_path = resolve_mcp_origin_repo_path(state, mcp_session_id);
    let pty_id = resolve_mcp_origin_pty(state, mcp_session_id);
    let acp_session_id = resolve_mcp_origin_session(state, mcp_session_id)
        .and_then(|peer| state.acp.peer_conversation(&peer))
        .map(|(_, session)| session.to_string());
    let state = state.clone();
    run_blocking_handler(move || {
        match report_progress_with_origin(
            &state,
            workspace_path.as_deref(),
            input,
            (agent_name, agent_type.as_deref()),
            pty_id.as_deref(),
            acp_session_id.as_deref(),
            author.as_deref(),
        ) {
            Ok(receipt) => to_json_or_error(receipt),
            Err(error) => serde_json::json!({"error": error}),
        }
    })
    .await
}

/// Persist, then push. A toast that claims a record which does not exist is
/// worse than silence, so nothing is emitted until the entry is committed; a
/// frontend that missed the push recovers by querying.
pub(crate) fn report_progress(
    state: &Arc<AppState>,
    workspace_path: Option<&str>,
    input: crate::progress::ProgressReportInput,
    agent_name: Option<String>,
    agent_type: Option<&str>,
    pty_id: Option<&str>,
    acp_session_id: Option<&str>,
) -> Result<crate::progress::ProgressReceipt, String> {
    report_progress_with_origin(
        state,
        workspace_path,
        input,
        (agent_name, agent_type),
        pty_id,
        acp_session_id,
        None,
    )
}

/// `agent` is the reporting agent's display name and type.
fn report_progress_with_origin(
    state: &Arc<AppState>,
    workspace_path: Option<&str>,
    input: crate::progress::ProgressReportInput,
    (agent_name, agent_type): (Option<String>, Option<&str>),
    pty_id: Option<&str>,
    acp_session_id: Option<&str>,
    author: Option<&str>,
) -> Result<crate::progress::ProgressReceipt, String> {
    let submitted = crate::progress::submit_progress_report_with_origin(
        state.as_ref(),
        workspace_path,
        input,
        agent_name,
        agent_type,
        pty_id,
        author,
    )?;
    let blocked_question = (submitted.kind == crate::progress::ProgressKind::Blocked)
        .then(|| (submitted.pty_id.clone(), submitted.text.clone()));
    let receipt = emit_progress_entry_with_acp(state, submitted, acp_session_id);
    if let Some((Some(session_id), text)) = blocked_question.as_ref()
        && state.session_maps.sessions.contains_key(session_id)
    {
        // Reuse the authoritative session-state lane. It owns awaiting state,
        // parent routing, mobile deep links, and the per-session push limit.
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: session_id.clone(),
            parsed: serde_json::json!({
                "type": "question",
                "prompt_text": text,
                "confident": true,
                "source": "progress-blocked",
            })
            .into(),
        });
    }
    if let (Some(session_id), Some((_, text))) = (acp_session_id, blocked_question.as_ref()) {
        let push_ready = crate::state::AppState::mobile_push_ready(state);
        let window_focused = state
            .desktop_window_focused
            .load(std::sync::atomic::Ordering::Relaxed);
        if push_ready
            && crate::state::mobile_push_away(
                window_focused,
                if window_focused {
                    crate::state::hid_idle_seconds()
                } else {
                    None
                },
            )
        {
            crate::state::AppState::send_mobile_push_url(
                state,
                format!(
                    "/mobile?acpSessionId={}",
                    url::form_urlencoded::byte_serialize(session_id.as_bytes()).collect::<String>()
                ),
                text,
            );
        }
    }
    Ok(receipt)
}

/// Announce a committed entry on both transports and hand back its receipt.
/// Shared by the reporting tool and `intent:` capture: one entry, one push,
/// whichever half of the journal wrote it.
pub(crate) fn emit_progress_entry(
    state: &AppState,
    entry: crate::progress::ProgressEntry,
) -> crate::progress::ProgressReceipt {
    emit_progress_entry_with_acp(state, entry, None)
}

fn emit_progress_entry_with_acp(
    state: &AppState,
    entry: crate::progress::ProgressEntry,
    acp_session_id: Option<&str>,
) -> crate::progress::ProgressReceipt {
    let receipt = crate::progress::ProgressReceipt { id: entry.id };
    let mut payload = serde_json::json!({ "entry": &entry });
    if let Some(session_id) = acp_session_id {
        payload["acpSessionId"] = serde_json::json!(session_id);
    }
    let repo_path = entry.project.clone();
    // There is no bus→window forwarder: producers dual-emit (AGENTS.md).
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        let _ = app.emit(
            "progress-recorded",
            serde_json::json!({"repo_path": &repo_path, "payload": &payload}),
        );
    }
    let _ = state
        .event_bus
        .send(crate::state::AppEvent::ProgressRecorded { repo_path, payload });
    // A terminal that reports done or hands work off has moved on from any
    // question it raised with `blocked`. The accumulator clears only that
    // source; a later `blocked` re-arms by replacing the question text.
    if matches!(
        entry.kind,
        crate::progress::ProgressKind::Done | crate::progress::ProgressKind::Delegated
    ) && let Some(session_id) = entry.pty_id.as_deref()
        && state.session_maps.sessions.contains_key(session_id)
    {
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: session_id.to_string(),
            parsed: serde_json::json!({"type": "progress-superseded"}).into(),
        });
    }
    receipt
}

/// Journal a spawn or a send as a hand-off between two terminals, for the
/// Progress Flow view.
///
/// Silent on every skip, like `intent:` capture: collection is off, the sender
/// is in no registered project, or the sender is not a terminal. `from_peer` is
/// a peer identity and is walked back to the PTY it runs in.
pub(crate) fn journal_hand_off(
    state: &AppState,
    kind: crate::progress::ProgressKind,
    from_peer: &str,
    to_pty: &str,
    to_name: Option<&str>,
    text: &str,
) {
    let Some(from_pty) = state.live_pty_for_peer(from_peer) else {
        return;
    };
    match crate::progress::record_hand_off(state, kind, &from_pty, to_pty, to_name, text) {
        Ok(entry) => {
            emit_progress_entry(state, entry);
        }
        Err(error) => tracing::debug!(
            source = "progress",
            from = %from_pty,
            to = %to_pty,
            error = %error,
            "hand-off not recorded in the Progress journal"
        ),
    }
}

/// How many HTML tab ids one TUIC session may keep registered for auto-close.
///
/// The list is replayed into `close-html-tabs` when the session exits, so it is
/// held for the whole life of the session. A caller that opens tabs in a loop
/// would otherwise grow it without limit; past the cap the oldest registration
/// is dropped, which costs at worst one orphaned tab the user can close by hand.
pub(super) const SESSION_HTML_TAB_LIMIT: usize = 64;

pub(super) fn handle_ui(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let action = match require_action(args, "ui", UI_ACTIONS) {
        Ok(a) => a,
        Err(e) => return e,
    };
    match action {
        "tab" => {
            let id = match args["id"].as_str() {
                Some(v) => v.to_string(),
                None => return serde_json::json!({"error": "Action 'tab' requires 'id'"}),
            };
            let title = match args["title"].as_str() {
                Some(v) => v.to_string(),
                None => return serde_json::json!({"error": "Action 'tab' requires 'title'"}),
            };
            let html_arg = args["html"].as_str().map(|s| s.to_string());
            let url_arg = args["url"].as_str().map(|s| s.to_string());
            if url_arg.as_deref().is_some_and(|url| {
                url::Url::parse(url).is_ok_and(|url| {
                    url.scheme() == "tuic" && !matches!(url.host_str(), Some("open" | "edit"))
                })
            }) {
                return serde_json::json!({"error": "ui tab cannot open tuic deep links. To register a directory, use repo action=add with path."});
            }
            let html = match (&html_arg, &url_arg) {
                (Some(h), None) => h.clone(),
                (None, Some(_)) => String::new(), // URL mode — html is empty, frontend uses url
                (Some(_), Some(_)) => {
                    return serde_json::json!({"error": "Provide either 'html' or 'url', not both"});
                }
                (None, None) => {
                    return serde_json::json!({"error": "Action 'tab' requires 'html' or 'url'"});
                }
            };
            // Guard: if a tuic session_id is provided and it already has a terminal,
            // decline to create an HTML tab (agent should use the terminal instead).
            if let Some(sid) = args["session_id"].as_str()
                && (state.grid.vt_log_buffers.contains_key(sid)
                    || state.session_maps.sessions.contains_key(sid))
            {
                return serde_json::json!({
                    "ok": false,
                    "warning": format!("Session '{}' already has an active terminal. Use the terminal tab instead of creating an HTML tab.", sid)
                });
            }
            let pinned = args["pinned"].as_bool().unwrap_or(false);
            let focus = args["focus"].as_bool().unwrap_or(false);
            // Resolve origin repo for the calling MCP session so the tab lands
            // in the repo where the agent is actually working, not whichever
            // repo happens to have focus in the frontend.
            let caller_tuic = mcp_session_id
                .and_then(|mcp_sid| state.mcp.to_session.get(mcp_sid).map(|s| s.value().clone()));
            let origin_repo_path = resolve_mcp_origin_repo_path(state, mcp_session_id);
            let mut payload = serde_json::json!({
                "id": id,
                "title": title,
                "html": html,
                "pinned": pinned,
                "focus": focus,
            });
            if let Some(ref u) = url_arg {
                payload["url"] = serde_json::Value::String(u.clone());
            }
            if let Some(ref p) = origin_repo_path {
                payload["origin_repo_path"] = serde_json::Value::String(p.clone());
            }
            // Register this tab under the creator's tuic session so it can be
            // closed automatically when that session exits.
            if let Some(ref tuic_session) = caller_tuic {
                payload["opener_tuic_session"] = serde_json::Value::String(tuic_session.clone());
                let mut registered = state
                    .session_maps
                    .session_html_tabs
                    .entry(tuic_session.clone())
                    .or_default();
                // The id IS the dedup key — this same call updates an existing
                // tab when the id repeats, so registering it twice would only
                // grow the close list with a duplicate close of one tab.
                if !registered.contains(&id) {
                    if registered.len() >= SESSION_HTML_TAB_LIMIT {
                        registered.remove(0);
                    }
                    registered.push(id.clone());
                }
            }
            // Emit to Tauri webview (native mode)
            #[cfg(feature = "desktop")]
            if let Some(app) = state.app_handle.read().as_ref() {
                let _ = app.emit("ui-tab", &payload);
            }
            // Emit to SSE clients (browser/mobile)
            let _ = state.event_bus.send(crate::state::AppEvent::UiTab {
                id: id.clone(),
                title,
                html,
                url: url_arg,
                pinned,
                focus,
                origin_repo_path,
                opener_tuic_session: caller_tuic,
            });
            serde_json::json!({"ok": true, "id": id})
        }
        other => serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'ui'. Available: {}", other, UI_ACTIONS
        )}),
    }
}

/// Sounds an MCP caller may request by name. `attention` is the callback added for
/// autonomous agents that need the user back at the keyboard; the rest are the
/// tones already wired into the app's own notifications, exposed so a caller can
/// borrow the meaning the user has already learned.
const TOAST_SOUNDS: [&str; 6] = [
    "question",
    "completion",
    "error",
    "warning",
    "info",
    "attention",
];

/// Resolve the `sound` argument of `ui action=toast` into a notification sound
/// name, or `None` for a silent toast.
///
/// `true` keeps meaning "the sound that matches this level" — but it now
/// resolves to a real `NotificationSound` rather than a toast-local tone, so a
/// muted sound or a chosen output device is honoured either way. A name lets the
/// caller override that, which is the whole point of `attention`: the level says
/// how bad it is, the sound says how hard to pull on the user's sleeve.
pub(super) fn resolve_toast_sound(
    sound: &serde_json::Value,
    level: &str,
) -> Result<Option<String>, serde_json::Value> {
    match sound {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::Bool(false) => Ok(None),
        serde_json::Value::Bool(true) => Ok(Some(
            match level {
                "warn" => "warning",
                "error" => "error",
                _ => "info",
            }
            .to_string(),
        )),
        serde_json::Value::String(name) if TOAST_SOUNDS.contains(&name.as_str()) => {
            Ok(Some(name.clone()))
        }
        other => Err(serde_json::json!({"error": format!(
            "Invalid sound {}. Use true/false or one of: {}",
            other,
            TOAST_SOUNDS.join(", ")
        )})),
    }
}

const TOAST_URGENCIES: [&str; 2] = ["normal", "urgent"];

/// Resolve the `urgency` argument of `ui action=toast`. The names match
/// `agent action=send`: `normal` keeps the notice in the bell, `urgent` also
/// shows a transient card.
fn resolve_toast_urgency(urgency: &serde_json::Value) -> Result<String, serde_json::Value> {
    match urgency {
        serde_json::Value::Null => Ok("normal".to_string()),
        serde_json::Value::String(name) if TOAST_URGENCIES.contains(&name.as_str()) => {
            Ok(name.clone())
        }
        other => Err(serde_json::json!({"error": format!(
            "Invalid urgency {}. Must be one of: {}",
            other,
            TOAST_URGENCIES.join(", ")
        )})),
    }
}

fn handle_ui_toast(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let action = match require_action(args, "ui", UI_ACTIONS) {
        Ok(a) => a,
        Err(e) => return e,
    };
    match action {
        "toast" => {
            let title = match args["title"].as_str() {
                Some(t) => t.to_string(),
                None => return serde_json::json!({"error": "Action 'toast' requires 'title'"}),
            };
            let message = args["message"].as_str().map(|s| s.to_string());
            let level = args["level"].as_str().unwrap_or("info");
            let level = match level {
                "info" | "warn" | "error" => level.to_string(),
                other => {
                    return serde_json::json!({"error": format!(
                        "Invalid level '{}'. Must be: info, warn, error", other
                    )});
                }
            };
            let sound = match resolve_toast_sound(&args["sound"], &level) {
                Ok(sound) => sound,
                Err(e) => return e,
            };
            let urgency = match resolve_toast_urgency(&args["urgency"]) {
                Ok(urgency) => urgency,
                Err(e) => return e,
            };
            let origin_repo_path = resolve_mcp_origin_repo_path(state, mcp_session_id);
            let origin_session_id = resolve_mcp_origin_session(state, mcp_session_id);
            // Dual-emit. The bus only reaches SSE clients (browser/PWA); the
            // desktop WebView listens on the Tauri bridge and there is no
            // bus→window forwarder, so a bus-only send made this tool a no-op on
            // the very client the user is usually sitting in front of.
            #[cfg(feature = "desktop")]
            if let Some(ref app) = *state.app_handle.read() {
                use tauri::Emitter;
                let _ = app.emit(
                    "mcp-toast",
                    serde_json::json!({
                        "title": title,
                        "message": message,
                        "level": level,
                        "sound": sound,
                        "urgency": urgency,
                        "origin_repo_path": origin_repo_path,
                        "origin_session_id": origin_session_id,
                    }),
                );
            }
            let _ = state.event_bus.send(crate::state::AppEvent::McpToast {
                title,
                message,
                level,
                sound,
                urgency,
                origin_repo_path,
                origin_session_id,
            });
            serde_json::json!({"ok": true})
        }
        other => serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'ui'. Available: {}", other, UI_ACTIONS
        )}),
    }
}

/// How long a confirmation waits for a human before it gives up.
///
/// Matches the MCP wait ceiling used elsewhere. A native dialog waited forever,
/// which is only tolerable when the human is guaranteed to be at the machine —
/// the whole point of routing this through the clients is that they may not be.
pub(super) const CONFIRM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

/// Ask the human a yes/no question and wait for the answer.
///
/// The request goes to **every** client — desktop WebView, browser, mobile PWA —
/// plus a mobile push, and the first answer wins. It used to be a native OS
/// dialog, which meant an agent asking to confirm a destructive operation blocked
/// until someone walked back to the machine: unanswerable, and therefore blocking,
/// for a human working remotely.
///
/// A request nobody answers within [`CONFIRM_TIMEOUT`] resolves as *not* confirmed
/// and says so, so the caller can tell silence apart from a deliberate refusal.
///
/// Authenticated remote callers may ask, like loopback ones: reaching this
/// handler already proves loopback or authentication.
pub(super) async fn handle_confirm(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    if let Some(id) = args["proposalId"].as_str() {
        let Some(connection) = mcp_session_id else {
            return serde_json::json!({"error": "settings confirmation requires a server-issued connection"});
        };
        let enabled = state.config.read().settings_mcp_enabled;
        let caller = crate::settings::policy::Caller::mcp(connection.to_owned(), enabled);
        return super::confirm_settings(state, &caller, id, mcp_session_id).await;
    }
    ask_confirm(state, args, mcp_session_id, CONFIRM_TIMEOUT).await
}

pub(crate) async fn confirm_settings(
    state: &Arc<AppState>,
    caller: &crate::settings::policy::Caller,
    proposal_id: &str,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let preview = match state
        .settings_policy
        .begin_confirmation(caller, proposal_id)
    {
        Ok(preview) => preview,
        Err(error) => return serde_json::json!({"error": error}),
    };
    let mut lease = SettingsConfirmationLease {
        policy: state.settings_policy.clone(),
        caller: caller.clone(),
        id: proposal_id.to_owned(),
        armed: true,
    };
    let result = ask_confirm(
        state,
        &serde_json::json!({"title": preview.title, "message": preview.message}),
        mcp_session_id,
        preview.remaining,
    )
    .await;
    let approved = result["confirmed"].as_bool() == Some(true);
    match state
        .settings_policy
        .finish_confirmation(caller, proposal_id, approved)
    {
        Ok(()) => {
            lease.armed = false;
            serde_json::json!({"confirmed":true,"proposalId":proposal_id})
        }
        Err(error) => serde_json::json!({"error":error,"confirmed":false}),
    }
}

struct SettingsConfirmationLease {
    policy: Arc<crate::settings::policy::Policy>,
    caller: crate::settings::policy::Caller,
    id: String,
    armed: bool,
}
impl Drop for SettingsConfirmationLease {
    fn drop(&mut self) {
        if self.armed {
            self.policy.cancel_confirmation(&self.caller, &self.id);
        }
    }
}

struct ConfirmRequestLease {
    state: Arc<AppState>,
    id: String,
}
impl Drop for ConfirmRequestLease {
    fn drop(&mut self) {
        super::resolve_mcp_confirm(&self.state, &self.id, false);
    }
}

async fn ask_confirm(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
    timeout: std::time::Duration,
) -> serde_json::Value {
    let title = match args["title"].as_str() {
        Some(t) => t.to_string(),
        None => return serde_json::json!({"error": "Action 'confirm' requires 'title'"}),
    };
    let message = args["message"].as_str().unwrap_or("").to_string();
    let origin_repo_path = resolve_mcp_origin_repo_path(state, mcp_session_id);
    let origin_session_id = resolve_mcp_origin_session(state, mcp_session_id);

    let request_id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = tokio::sync::oneshot::channel();
    state.confirm_responses.insert(request_id.clone(), tx);
    let _pending = ConfirmRequestLease {
        state: state.clone(),
        id: request_id.clone(),
    };

    // Dual-emit, same reason as the toast above: the bus only reaches SSE
    // clients, and there is no bus→window forwarder for the desktop WebView.
    #[cfg(feature = "desktop")]
    if let Some(ref app) = *state.app_handle.read() {
        use tauri::Emitter;
        let _ = app.emit(
            "mcp-confirm",
            serde_json::json!({
                "request_id": request_id,
                "title": title,
                "message": message,
                "origin_repo_path": origin_repo_path,
                "origin_session_id": origin_session_id,
            }),
        );
    }
    let _ = state.event_bus.send(crate::state::AppEvent::McpConfirm {
        request_id: request_id.clone(),
        title: title.clone(),
        message: message.clone(),
        origin_repo_path,
        origin_session_id: origin_session_id.clone(),
    });

    // A PWA that is not open receives nothing over SSE, so push is the only way
    // a remote human learns an agent is waiting on them.
    let url = match origin_session_id {
        Some(ref sid) => format!("/mobile/session/{sid}"),
        None => "/mobile".to_string(),
    };
    let body = if message.is_empty() {
        title.clone()
    } else {
        format!("{title} — {message}")
    };
    crate::state::AppState::send_mobile_push_url(state, url, &body);

    let confirmed = match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(answer)) => answer,
        // Sender dropped without answering, or nobody answered in time. Both are
        // "no human said yes", which is the safe reading for a destructive op.
        _ => {
            state.confirm_responses.remove(&request_id);
            let _ = state
                .event_bus
                .send(crate::state::AppEvent::McpConfirmResolved {
                    request_id: request_id.clone(),
                    confirmed: false,
                });
            #[cfg(feature = "desktop")]
            if let Some(ref app) = *state.app_handle.read() {
                use tauri::Emitter;
                let _ = app.emit(
                    "mcp-confirm-resolved",
                    serde_json::json!({ "request_id": request_id, "confirmed": false }),
                );
            }
            return serde_json::json!({
                "confirmed": false,
                "reason": format!("no answer within {}s", timeout.as_secs()),
            });
        }
    };
    serde_json::json!({"confirmed": confirmed})
}

// ── Unified handlers (merged tools) ──────────────────────────────────────

/// Merged repo tool: dispatches to workspace, github, or worktree handlers.
#[cfg(test)]
pub(super) async fn handle_repo(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    is_claude_code: bool,
) -> serde_json::Value {
    handle_repo_with_caller(state, args, is_claude_code, None).await
}

pub(super) async fn handle_repo_with_caller(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    is_claude_code: bool,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let action = match require_action(args, "repo", REPO_ACTIONS) {
        Ok(a) => a,
        Err(e) => return e,
    };
    match action {
        "work_item" | "work_item_act" => {
            super::mcp_work_item::handle(state, args, mcp_session_id).await
        }
        "list" | "active" => handle_repo_listing(state, args).await,
        "add" => {
            let path = match require_path(args, action) {
                Ok(path) => path,
                Err(error) => return error,
            };
            if let Err(error) = validate_mcp_repo_path(&path) {
                return error;
            }
            let state = Arc::clone(state);
            run_blocking_handler(move || {
                let register = || -> Result<serde_json::Value, String> {
                    let path = registered_spelling(&path)
                        .map_err(|error| format!("Cannot open repository directory: {error}"))?;
                    if !std::path::Path::new(&path).is_dir() {
                        return Err("Repository path must be a directory".into());
                    }
                    let info = crate::git::get_repo_info_impl(&path);
                    let changed = crate::config::register_repository(&info)?;
                    if changed {
                        state.notify_repositories_changed();
                    }
                    // Persistence is authoritative. A failed watcher cannot
                    // undo registration; expose the degraded refresh explicitly.
                    let warning = crate::repo_watcher::start_watching(&path, &state).err();
                    Ok(serde_json::json!({"ok": true, "path": info.path, "name": info.name,
                        "branch": info.branch, "is_git_repo": info.is_git_repo, "warning": warning}))
                };
                register().unwrap_or_else(|error| serde_json::json!({"error":error}))
            }).await
        }
        "status" => handle_github(state, args).await,
        "branch_integrations"
        | "branch_integration"
        | "worktree_list"
        | "worktree_lifecycle"
        | "worktree_create"
        | "worktree_remove"
        | "archived_list"
        | "archived_remove"
        | "orphan_cleanup_answer"
        | "branch_delete" => {
            handle_worktree_with_caller(state, args, is_claude_code, mcp_session_id).await
        }
        "get_settings" | "set_settings" => {
            let path = match require_path(args, action) {
                Ok(path) => path,
                Err(error) => return error,
            };
            if let Err(error) = validate_mcp_repo_path(&path) {
                return error;
            }
            let state = Arc::clone(state);
            let args = args.clone();
            let is_set = action == "set_settings";
            run_blocking_handler(move || {
                if is_set {
                    super::mcp_repo_settings::set(&state, &args, &path)
                } else {
                    super::mcp_repo_settings::get(&path)
                }
            })
            .await
        }
        "progress_list" => {
            let path = match require_path(args, action) {
                Ok(path) => path,
                Err(error) => return error,
            };
            if let Err(error) = validate_mcp_repo_path(&path) {
                return error;
            }
            let input = args
                .get("input")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            run_blocking_handler(move || {
                let result: Result<serde_json::Value, String> = serde_json::from_value(input)
                    .map_err(|e| format!("progress_invalid_request: {e}"))
                    .and_then(|v| crate::progress::progress_list(&path, v))
                    .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()));
                result.unwrap_or_else(|error| serde_json::json!({"error": error}))
            })
            .await
        }
        other => serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'repo'. Available: {}", other, REPO_ACTIONS
        )}),
    }
}

/// Merged ui tool: original tab action + notify toast/confirm + screenshot.
pub(super) async fn handle_ui_unified(
    state: &Arc<AppState>,
    addr: SocketAddr,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let action = match require_action(args, "ui", UI_ACTIONS) {
        Ok(a) => a,
        Err(e) => return e,
    };
    if state
        .webview_unloaded
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return serde_json::json!({"error":"webview_unloaded"});
    }
    match action {
        "tab" => handle_ui(state, args, mcp_session_id),
        "toast" => handle_ui_toast(state, args, mcp_session_id),
        // Waits for the human, but only on a oneshot — no blocking-pool worker is
        // held, so a confirmation left unanswered costs a pending task and nothing
        // else.
        "confirm" => handle_confirm(state, args, mcp_session_id).await,
        "screenshot" => handle_screenshot(state, addr, args).await,
        other => serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'ui'. Available: {}", other, UI_ACTIONS
        )}),
    }
}

/// Capture a screenshot of a plugin panel tab and return it as an MCP image content block.
/// Desktop-only, loopback-only. Sends a Tauri event to the frontend which captures the
/// iframe content and responds via the `screenshot_response` command.
pub(super) async fn handle_screenshot(
    state: &Arc<AppState>,
    addr: SocketAddr,
    args: &serde_json::Value,
) -> serde_json::Value {
    #[cfg(not(feature = "desktop"))]
    {
        let _ = (state, addr, args);
        serde_json::json!({"error": "Action 'screenshot' requires desktop feature"})
    }
    #[cfg(feature = "desktop")]
    {
        if !addr.ip().is_loopback() {
            return serde_json::json!({"error": "Action 'screenshot' is restricted to localhost connections"});
        }
        let panel_id = match args["id"].as_str() {
            Some(id) => id.to_string(),
            None => {
                return serde_json::json!({"error": "Action 'screenshot' requires 'id' (the plugin panel ID)"});
            }
        };
        let app_handle = state.app_handle.read().clone();
        let Some(handle) = app_handle else {
            return serde_json::json!({"error": "AppHandle not available (headless mode)"});
        };

        let request_id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = tokio::sync::oneshot::channel();
        state.screenshot_responses.insert(request_id.clone(), tx);

        use tauri::Emitter;
        if let Err(e) = handle.emit(
            "screenshot-request",
            serde_json::json!({
                "id": panel_id,
                "request_id": request_id,
            }),
        ) {
            state.screenshot_responses.remove(&request_id);
            return serde_json::json!({"error": format!("Failed to emit screenshot request: {e}")});
        }

        match tokio::time::timeout(std::time::Duration::from_secs(15), rx).await {
            Ok(Ok(Some(base64_data))) => {
                use base64::Engine;
                let bytes = match base64::engine::general_purpose::STANDARD.decode(&base64_data) {
                    Ok(b) => b,
                    Err(e) => {
                        return serde_json::json!({"error": format!("Invalid base64 from frontend: {e}")});
                    }
                };
                let dir = state.data_dir.join("screenshots");
                let _ = std::fs::create_dir_all(&dir);
                let filename = format!("{}.webp", request_id);
                let path = dir.join(&filename);
                if let Err(e) = std::fs::write(&path, &bytes) {
                    return serde_json::json!({"error": format!("Failed to write screenshot: {e}")});
                }
                serde_json::json!({
                    "ok": true,
                    "path": path.to_string_lossy(),
                    "size_bytes": bytes.len()
                })
            }
            Ok(Ok(None)) => {
                serde_json::json!({"error": format!(
                    "Screenshot failed: panel '{}' not found or iframe content not accessible", panel_id
                )})
            }
            Ok(Err(_)) => {
                serde_json::json!({"error": "Screenshot response channel dropped"})
            }
            Err(_) => {
                state.screenshot_responses.remove(&request_id);
                serde_json::json!({"error": "Screenshot timed out (15s)"})
            }
        }
    }
}

/// Extended debug tool: original actions + plugin_guide.
pub(super) fn handle_debug_unified(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> serde_json::Value {
    let action = match require_action(args, "debug", DEBUG_ACTIONS) {
        Ok(a) => a,
        Err(e) => return e,
    };
    match action {
        // The MCP endpoint sits behind the same auth middleware and Host/Origin
        // boundary as the HTTP routes, so a non-loopback caller reaching this
        // point is token-authenticated; the private-form guard stays in
        // `eval_debug_script` (#2658-7301).
        "frame_workload_dump" => super::log_routes::eval_debug_script(
            state,
            "return window.__TUIC__.frameWorkload.dump('mcp-manual')",
        ),
        "invoke_js" => {
            let script = match args["script"].as_str() {
                Some(s) => s,
                None => return serde_json::json!({"error": "script required (string)"}),
            };
            // Shared with the HTTP /debug/invoke_js route (see log_routes::eval_debug_script).
            super::log_routes::eval_debug_script(state, script)
        }
        "agent_detection" | "logs" | "sessions" => handle_debug(state, args),
        "gateway" => crate::provider_gateway::stats::report(
            &state.gateway.gateway,
            args["reset"].as_bool().unwrap_or(false),
        ),
        "help" => serde_json::json!({
            "actions": {
                "help": "This guide.",
                "agent_detection": "Agent detection pipeline diagnostics. Optional session_id (omit for all sessions).",
                "logs": "App log entries (info/warn/error mirrored from JS). Params: level, source, limit (default 50).",
                "sessions": "All PTY sessions with pid, cwd, foreground process info.",
                "gateway": "Provider gateway per-caller counters, recent requests and per-bucket quota state. Optional reset=true starts a new window (buckets stay).",
                "frame_workload_dump": "Persist enabled frame recorder; async result in eval_js logs. Requires responsive desktop JS.",
                "invoke_js": "Execute JS in the main WebView (local or authenticated callers). Use `return expr` for output. Result + captured console output logged as source='eval_js'. Read via logs(source='eval_js', limit=1)."
            },
            "invoke_js_guide": {
                "console_capture": "console.log/warn/error/info are captured and included in the result.",
                "globals": {
                    "window.__TUIC__.stores()": "List all registered store snapshot names",
                    "window.__TUIC__.store(name)": "Get a store snapshot by name (repositories, paneLayout, settings, ui, keybindings, ...)",
                    "window.__TUIC__.plugins()": "All plugin states: id, loaded, enabled, error, builtIn",
                    "window.__TUIC__.plugin(id)": "Single plugin state with manifest",
                    "window.__TUIC__.pluginLogs(id, limit?)": "Plugin's internal PluginLogger entries (default 20)",
                    "window.__TUIC__.terminals()": "All terminals: id, name, sessionId, shellState, agentType, cwd",
                    "window.__TUIC__.terminal(id)": "Single terminal with awaitingInput, usageLimit",
                    "window.__TUIC__.agentTypeForSession(sid)": "Agent type lookup by PTY session ID",
                    "window.__TUIC__.activity()": "Activity center sections and active items",
                    "window.__TUIC__.logs(limit?)": "JS-side appLogger entries, all levels (default 50)"
                },
                "examples": [
                    "return window.__TUIC__.stores()",
                    "return window.__TUIC__.store('repositories')",
                    "return window.__TUIC__.store('paneLayout')",
                    "return window.__TUIC__.plugins()",
                    "return window.__TUIC__.terminals()"
                ]
            }
        }),
        other => serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'debug'. Available: {}", other, DEBUG_ACTIONS
        )}),
    }
}

pub(crate) struct DaemonWorkspace {
    pub path: String,
    pub id: String,
}

pub(crate) async fn create_daemon_worktree(
    state: &Arc<AppState>,
    project: &str,
    branch: &str,
    base_ref: Option<&str>,
) -> Result<DaemonWorkspace, String> {
    super::worktree_routes::create_worktree_shared(
        state,
        super::worktree_routes::CreateWorktreeOptions {
            base_repo: project.into(),
            branch_name: branch.into(),
            base_ref: base_ref.map(str::to_owned),
            creator_session: None,
            spawn_session: false,
            creator_peer: None,
            create_branch: true,
        },
    )
    .await
    .map_err(|(_, value)| value.0.to_string())
    .and_then(|created| {
        if let Some(error) = created.setup_script_error {
            return Err(error.to_string());
        }
        Ok(DaemonWorkspace {
            path: created.path,
            id: created.workspace_id,
        })
    })
}
