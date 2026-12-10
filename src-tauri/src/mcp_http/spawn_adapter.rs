//! MCP wire parsing and response presentation for typed process creation.
use super::mcp_agent_action::{AgentAction, action_names};
use super::mcp_transport_session_agent::{description_update, require_action};
use crate::launch_service::description::resolve_spawn_pty_description;
use crate::launch_service::identity::TASK_POLL_INTERVAL_MS;
use crate::launch_service::spawn::{SpawnError, SpawnRequest, SpawnedSession};
use serde::Deserialize;

/// Build the `agent action=spawn` response.
///
/// Split out of the spawn handler so its size can be measured without launching
/// a process — see `mcp_instruction_surface_bytes_stay_within_budget`. Every
/// field here is a function of the ids passed in: the response carries no static
/// prose block, because the operational workflow it would otherwise repeat lives
/// in `agent(register).workflow`, which the caller has already read.
pub(crate) fn spawn_response(
    session_id: &str,
    task_id: &str,
    peer_name: &str,
    spawn_ts: u64,
    caller_tuic: Option<&str>,
    codex_wrapper_warning: Option<&str>,
    prompt_deferred: bool,
) -> serde_json::Value {
    let mut response = serde_json::json!({
        "session_id": session_id,
        "task_id": task_id,
        "poll_interval_ms": TASK_POLL_INTERVAL_MS,
        "name": peer_name,
        // No `peer_registered` / `communication_ready` / `send_to`: the
        // first two are constant for every successful spawn, and the third
        // repeated `session_id` verbatim. `parent_session_id` (or the
        // `communication_warning` in its place) already reports whether
        // child-to-parent messaging is available.
        "server_ts": spawn_ts,
        // No `*_with` call templates: they only restated `session_id` and
        // `server_ts` inside prose the tool description already carries, and
        // were ~70% of every spawn response in recorded orchestrator traces.
    });
    // Only the exceptional case is reported, so the common response stays the
    // size it was. A prompt passed on argv is delivered by definition; a prompt
    // the server must type into a prefill-only TUI is not delivered yet, and a
    // bare success read as "the child has the work" in both cases — which is how
    // a spawn whose prompt was swallowed by a startup dialog looked identical to
    // one that had started working.
    if prompt_deferred && let Some(obj) = response.as_object_mut() {
        obj.insert(
            "prompt_delivery".to_string(),
            serde_json::json!("queued — the child must reach its ready prompt first; a prompt_delivery_failed notice follows if it does not, and carries the prompt for re-delivery"),
        );
    }
    if let Some(warning) = codex_wrapper_warning
        && let Some(obj) = response.as_object_mut()
    {
        obj.insert("launch_warning".to_string(), serde_json::json!(warning));
    }
    if let Some(parent) = caller_tuic
        && let Some(obj) = response.as_object_mut()
    {
        obj.insert("parent_session_id".to_string(), serde_json::json!(parent));
    } else if let Some(obj) = response.as_object_mut() {
        obj.insert(
            "communication_warning".to_string(),
            serde_json::json!(
                "Child has no parent: child-to-parent messaging is unavailable for this spawn."
            ),
        );
    }
    response
}

/// Parse MCP's permissive legacy spawn fields once, before entering the service.
pub(crate) fn parse(args: &serde_json::Value) -> Result<SpawnRequest, serde_json::Value> {
    let action = require_action(args, "agent", action_names())?;
    if action != "spawn" {
        return Err(serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'agent'. Available: {}", action, action_names()
        )}));
    }
    let action = AgentAction::deserialize(args).map_err(|error| spawn_decode_error(args, error))?;
    into_request(action, args)
}

pub(super) fn spawn_decode_error(
    args: &serde_json::Value,
    error: serde_json::Error,
) -> serde_json::Value {
    if args
        .get("keep_open")
        .is_some_and(|value| !value.is_boolean())
    {
        return serde_json::json!({"error":"keep_open must be a boolean"});
    }
    if args.get("env").is_some_and(|value| !value.is_object()) {
        return serde_json::json!({"error":"Action 'spawn' requires 'env' to be a map of string values"});
    }
    serde_json::json!({"error": error.to_string()})
}

pub(super) fn into_request(
    action: AgentAction,
    wire: &serde_json::Value,
) -> Result<SpawnRequest, serde_json::Value> {
    let AgentAction::Spawn {
        prompt,
        pty_description,
        cwd,
        model,
        scope,
        env,
        print_mode,
        output_format,
        agent_type,
        binary_path,
        args,
        rows,
        cols,
        name,
        keep_open,
        capabilities,
    } = action
    else {
        return Err(serde_json::json!({"error":"Expected agent action 'spawn'"}));
    };
    if keep_open.is_none() && wire.get("keep_open").is_some() {
        return Err(serde_json::json!({"error":"keep_open must be a boolean"}));
    }
    for removed in ["allow_alt_screen", "allowAltScreen"] {
        if wire.get(removed).is_some() {
            return Err(
                serde_json::json!({"error":format!("Removed agent spawn parameter: {removed}; configure prevent_alt_screen for the agent instead")}),
            );
        }
    }
    let prompt =
        prompt.ok_or_else(|| serde_json::json!({"error":"Action 'spawn' requires 'prompt'"}))?;
    let env = match env {
        Some(env) => env.into_iter().map(|(key, value)| {
            if let serde_json::Value::String(value) = value {
                Ok((key, value))
            } else {
                Err(serde_json::json!({"error":"Action 'spawn' requires 'env' to be a map of string values"}))
            }
        }).collect::<Result<_, _>>()?,
        None if wire.get("env").is_some() => return Err(serde_json::json!({"error":"Action 'spawn' requires 'env' to be a map of string values"})),
        None => Default::default(),
    };
    let description = description_update(
        pty_description.as_deref(),
        wire.get("pty_description").is_some(),
    );
    let pty_description = resolve_spawn_pty_description(description, &prompt);
    let name = match name {
        Some(name) if !name.trim().is_empty() => Some(name.trim().to_owned()),
        _ if wire.get("name").is_some() => {
            return Err(
                serde_json::json!({"error":"Action 'spawn' requires 'name' to be a non-empty string when provided"}),
            );
        }
        _ => None,
    };
    if scope.is_none() && wire.get("scope").is_some() {
        return Err(serde_json::json!({"error":"scope must be a task id"}));
    }
    let capabilities = match capabilities {
        Some(names) => Some(crate::agent_capabilities::CapabilitySet::from_spawn_arg(&serde_json::json!(names))
            .map_err(|error| serde_json::json!({"error":error,"code":"invalid_arguments","effect":"not_started"}))?),
        None if wire.get("capabilities").is_some() => return Err(serde_json::json!({"error":"capabilities must be an array of capability names","code":"invalid_arguments","effect":"not_started"})),
        None => None,
    };
    Ok(SpawnRequest {
        prompt,
        keep_open: keep_open.unwrap_or(false),
        env,
        pty_description,
        name,
        scope,
        capabilities,
        binary_path,
        agent_type,
        rows: rows.unwrap_or(24) as u16,
        cols: cols.unwrap_or(80) as u16,
        cwd,
        args,
        model,
        print_mode: print_mode.unwrap_or(false),
        output_format,
    })
}

pub(crate) fn response(result: Result<SpawnedSession, SpawnError>) -> serde_json::Value {
    match result {
        Ok(child) => spawn_response(
            &child.session_id,
            &child.task_id,
            &child.name,
            child.server_ts,
            child.parent_session_id.as_deref(),
            child.launch_warning.as_deref(),
            child.prompt_deferred,
        ),
        Err(error) => {
            let mut response = serde_json::json!({"error":error.to_string()});
            match error {
                SpawnError::Message(_) => {}
                SpawnError::NotStarted(_) => response["effect"] = serde_json::json!("not_started"),
                SpawnError::CapabilityDenied(capability) => {
                    response["code"] = serde_json::json!("capability_denied");
                    response["capability"] = serde_json::json!(capability.as_str());
                    response["effect"] = serde_json::json!("not_started");
                    response["retryable"] = serde_json::json!(false);
                }
            }
            response
        }
    }
}
