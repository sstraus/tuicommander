//! Workspace allocation shared by application callers and request adapters.
use crate::AppState;
use std::sync::Arc;

pub(crate) struct WorkspaceError {
    pub invalid_path: bool,
    pub message: String,
}

struct PendingWarmGuard {
    destination: std::path::PathBuf,
    token: u64,
    armed: bool,
}

impl Drop for PendingWarmGuard {
    fn drop(&mut self) {
        if self.armed {
            crate::worktree::finish_warm(
                &self.destination,
                self.token,
                serde_json::json!({"status": "failed", "reason": "creation request cancelled before warming started"}),
            );
        }
    }
}

pub(crate) async fn run_setup_then_warm(
    script: Option<String>,
    source: std::path::PathBuf,
    destination: std::path::PathBuf,
    token: u64,
    warm: impl FnOnce(&std::path::Path, &std::path::Path) -> crate::cow::WarmingReport + Send + 'static,
) -> (
    Option<serde_json::Value>,
    Option<serde_json::Value>,
    tokio::task::JoinHandle<()>,
) {
    let mut pending_guard = PendingWarmGuard {
        destination: destination.clone(),
        token,
        armed: true,
    };
    let mut setup_result = None;
    let mut setup_error = None;
    if let Some(script) = script {
        let cwd = destination.to_string_lossy().into_owned();
        match tokio::task::spawn_blocking(move || crate::worktree::run_setup_script(script, cwd))
            .await
        {
            Ok(Ok(result)) => setup_result = Some(result),
            Ok(Err(error)) => setup_error = Some(serde_json::json!(error)),
            Err(error) => setup_error = Some(serde_json::json!(format!("task panic: {error}"))),
        }
    }
    let task = crate::worktree::spawn_background_warm(source, destination, token, warm);
    pending_guard.armed = false;
    (setup_result, setup_error, task)
}

pub(crate) struct CreatedWorktree {
    pub worktree: crate::state::WorktreeInfo,
    pub path: String,
    /// What the caller needs in order to USE this workspace: the dirty policy
    /// applied, the warm artifacts, and the isolation semantics of the
    /// mechanism it actually got. The only instruction channel there is
    /// (#734-ca73) — there is no enforcement layer behind it.
    pub instructions: serde_json::Value,
    /// The id the caller must use to address this workspace afterwards — removal,
    /// dirtiness and finalize all take an id.
    pub workspace_id: String,
    pub branch: String,
    pub base_commit: String,
    pub creator_session: Option<String>,
    pub setup_script: Option<serde_json::Value>,
    pub setup_script_error: Option<serde_json::Value>,
}

pub(crate) struct CreateWorktreeOptions {
    pub(crate) base_repo: String,
    pub(crate) branch_name: String,
    pub(crate) base_ref: Option<String>,
    pub(crate) creator_session: Option<String>,
    pub(crate) spawn_session: bool,
    pub(crate) creator_peer: Option<String>,
    pub(crate) create_branch: bool,
}

pub(crate) async fn create_worktree_shared(
    state: &Arc<AppState>,
    options: CreateWorktreeOptions,
) -> Result<CreatedWorktree, WorkspaceError> {
    let CreateWorktreeOptions {
        base_repo,
        branch_name,
        base_ref,
        creator_session,
        spawn_session,
        creator_peer,
        create_branch,
    } = options;
    crate::launch_service::validation::validate_path_string(&base_repo).map_err(|message| {
        WorkspaceError {
            invalid_path: true,
            message,
        }
    })?;
    // Model provides only branch_name and optionally base_ref (start point).
    // Storage path and strategy come entirely from user config via resolve_worktree_dir_for_repo.
    let config = crate::worktree::WorktreeConfig {
        task_name: branch_name.clone(),
        base_repo: base_repo.clone(),
        branch: Some(branch_name),
        create_branch, // MCP callers pass `true`: the model must not control this
    };
    let worktrees_dir = crate::worktree::resolve_worktree_dir_for_repo(
        std::path::Path::new(&config.base_repo),
        &state.worktrees_dir,
    );
    // `create_workspace` picks the mechanism and degrades rather than failing;
    // for the worktree path it still goes through the stale-recovery wrapper, so
    // MCP clients keep healing automatically when an orphaned directory is
    // sitting where the new one should land. Off-loaded onto spawn_blocking
    // because a clone or a `git worktree add` can take seconds.
    let config_bg = config.clone();
    let worktrees_dir_bg = worktrees_dir.clone();
    let allocation_state = Arc::clone(state);
    let creator_for_allocation = creator_peer.clone();
    let result = match tokio::task::spawn_blocking(move || {
        let (workspace, recycled) = crate::worktree::allocate_workspace_with_creator(
            &allocation_state,
            &worktrees_dir_bg,
            &config_bg,
            base_ref.as_deref(),
            creator_for_allocation.as_deref(),
        )?;
        // Read before setup scripts can commit or switch branches. Both transports
        // report the actual allocation commit, including recycled checkouts.
        let base_commit = crate::worktree::workspace_base_commit(&workspace.path)?;
        Ok::<_, String>((workspace, recycled, base_commit))
    })
    .await
    {
        Ok(r) => r,
        Err(e) => {
            return Err(WorkspaceError {
                invalid_path: false,
                message: format!("task panic: {e}"),
            });
        }
    };
    match result {
        Ok((workspace, recycled, base_commit)) => {
            let wt_path = workspace.path.to_string_lossy().to_string();
            let branch_name = workspace.branch.clone();
            let workspace_id = workspace.workspace_id.clone();
            let warm_token = crate::worktree::begin_warm(&workspace.path);
            let mut pending_guard = PendingWarmGuard {
                destination: workspace.path.clone(),
                token: warm_token,
                armed: true,
            };
            // Built before the setup script runs: the payload describes what the
            // workspace ARRIVED with, and a script that installs something does
            // not change what was already warm.
            let mut instructions = workspace.instruction_payload_pending();
            instructions["worktree_rename"] = serde_json::json!(recycled);
            let reused = recycled.is_some();
            state.notify_worktree_created(crate::state::WorktreeCreatedPayload {
                creator_session,
                spawn_session,
                repo_path: base_repo.clone(),
                workspace_id: workspace_id.clone(),
                branch: branch_name.clone(),
                worktree_path: wt_path.clone(),
                kind: workspace.kind,
            });
            let warm_source = std::path::PathBuf::from(&base_repo);
            let warm_destination = workspace.path.clone();
            let repo_for_script = base_repo.clone();
            let script = tokio::task::spawn_blocking(move || {
                crate::config::resolve_effective_setup_script(&repo_for_script)
            })
            .await
            .ok()
            .flatten();
            pending_guard.armed = false;
            let (setup_script, setup_script_error, _warm_task) = run_setup_then_warm(
                script,
                warm_source,
                warm_destination,
                warm_token,
                move |source, destination| {
                    if reused {
                        crate::cow::WarmingReport::default()
                    } else {
                        crate::cow::warm_worktree(source, destination)
                    }
                },
            )
            .await;
            Ok(CreatedWorktree {
                worktree: crate::state::WorktreeInfo {
                    name: workspace
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| branch_name.clone()),
                    path: workspace.path,
                    branch: Some(branch_name.clone()),
                    base_repo: std::path::PathBuf::from(&base_repo),
                },
                path: wt_path,
                instructions,
                workspace_id,
                branch: branch_name,
                base_commit,
                creator_session: creator_peer,
                setup_script,
                setup_script_error,
            })
        }
        Err(e) => Err(WorkspaceError {
            invalid_path: false,
            message: e,
        }),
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
    create_worktree_shared(
        state,
        CreateWorktreeOptions {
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
    .map_err(|error| serde_json::json!({"error":error.message}).to_string())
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
