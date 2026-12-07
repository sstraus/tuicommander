//! Common managed-agent assembly; callers retain their own authorization fences.
use super::transaction::{self, Existing, Request, Workspace};
use crate::state::AppState;
use serde_json::{Value, json};
use std::sync::Arc;

/// Run-owned launch policy of automation bindings.
pub(crate) struct Launch<'a> {
    pub profile: &'a str,
    pub name: &'a str,
    pub prompt: &'a str,
    pub workspace: &'a str,
    pub owner_scope: &'a str,
    pub idempotency_key: &'a str,
    pub keep_open: bool,
}

/// Compatibility projection for existing run bindings. All creation and policy
/// now lives in the keyed transaction; call only from a blocking worker.
pub(crate) fn launch(
    state: &Arc<AppState>,
    caller: super::Authority,
    origin: Option<&str>,
    input: Launch<'_>,
) -> Value {
    let Launch {
        profile,
        name,
        prompt,
        workspace,
        owner_scope,
        idempotency_key,
        keep_open,
    } = input;
    let parent = origin.and_then(|origin| {
        state
            .mcp
            .to_session
            .get(origin)
            .map(|entry| entry.value().clone())
    });
    let request = Request {
        idempotency_key: idempotency_key.into(),
        parent_session_id: parent.as_deref().unwrap_or(owner_scope).into(),
        name: name.into(),
        keep_open,
        workspace: Workspace::Existing(Existing {
            existing_path: workspace.into(),
        }),
        spawn: json!({"agent_type":profile, "prompt":prompt}),
        spawn_request: super::spawn::SpawnRequest {
            agent_type: Some(profile.into()),
            ..super::spawn::SpawnRequest::new(prompt.into())
        },
    };
    let runtime = match tokio::runtime::Handle::try_current() {
        Ok(runtime) => runtime,
        Err(error) => {
            return json!({"error":format!("Managed launch requires the runtime worker: {error}")});
        }
    };
    if !caller.is_owner() {
        return json!({"error":"Managed launch is restricted to localhost or authenticated connections"});
    }
    let receipt = match runtime.block_on(transaction::launch(
        state,
        caller,
        request,
        parent.is_some(),
    )) {
        Ok(receipt) => receipt,
        Err(error) => return json!({"error":error}),
    };
    if receipt.stage == "blocked" || !receipt.live {
        return json!({"error":receipt.reason, "launch_id":receipt.launch_id});
    }
    let mut child = receipt.child.filter(Value::is_object).unwrap_or_else(|| {
        json!({"session_id":receipt.session_id, "task_id":state.tasks.live_ids_for_session(&receipt.session_id).first(), "name":name})
    });
    child["launch_id"] = json!(receipt.launch_id);
    child
}

/// A definition names a saved run configuration, never an implicit CLI fallback.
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
    let spawned = launch(
        state,
        super::Authority::Internal,
        None,
        Launch {
            profile,
            name,
            prompt,
            workspace,
            owner_scope: &format!("automation:{run_id}"),
            idempotency_key: run_id,
            keep_open: true,
        },
    );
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
