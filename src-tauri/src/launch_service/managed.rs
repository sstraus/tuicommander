//! Common managed-agent assembly; callers retain their own authorization fences.
use super::transaction::{self, Existing, Request, Workspace};
use crate::state::AppState;
use serde_json::{Value, json};
use std::sync::Arc;

/// A definition names a saved run configuration, never an implicit CLI fallback.
/// Call only from a blocking worker; creation lives in the keyed transaction.
pub(crate) fn launch_named(
    state: &Arc<AppState>,
    profile: &str,
    name: &str,
    prompt: &str,
    workspace: &str,
    run_id: &str,
) -> Result<Value, String> {
    let config = crate::config::load_agents_config();
    config.require_named_run_config(profile)?;
    let request = Request {
        idempotency_key: run_id.into(),
        parent_session_id: format!("automation:{run_id}"),
        name: name.into(),
        keep_open: true,
        workspace: Workspace::Existing(Existing {
            existing_path: workspace.into(),
        }),
        spawn: json!({"agent_type":profile, "prompt":prompt}),
        spawn_request: super::spawn::SpawnRequest {
            agent_type: Some(profile.into()),
            ..super::spawn::SpawnRequest::new(
                crate::launch_service::spawn::SpawnOrigin::Managed,
                prompt.into(),
            )
        },
    };
    let runtime = match tokio::runtime::Handle::try_current() {
        Ok(runtime) => runtime,
        Err(error) => {
            return Err(format!(
                "Managed launch requires the runtime worker: {error}"
            ));
        }
    };
    let receipt = runtime.block_on(transaction::launch(
        state,
        super::Authority::Internal,
        request,
        false,
    ))?;
    let spawned = if receipt.stage == "blocked" || !receipt.live {
        json!({"error":receipt.reason, "launch_id":receipt.launch_id})
    } else {
        let mut child = receipt.child.filter(Value::is_object).unwrap_or_else(|| {
            json!({"session_id":receipt.session_id, "task_id":state.tasks.live_ids_for_session(&receipt.session_id).first(), "name":name})
        });
        child["launch_id"] = json!(receipt.launch_id);
        child
    };
    if let Some(error) = spawned["error"].as_str() {
        return Err(error.into());
    }
    Ok(spawned)
}

pub(crate) fn stop(state: &Arc<AppState>, session: &str) -> Result<(), String> {
    super::session::stop(state, session)
}

/// Reuse explicit session close: no worktree cleanup, desktop and SSE stay in sync.
pub(crate) fn close(state: &Arc<AppState>, session: &str) -> Result<(), String> {
    super::session::close(state, session, "close_requested");
    Ok(())
}
