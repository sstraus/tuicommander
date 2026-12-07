//! MCP wire parsing and response presentation for typed process creation.
use super::mcp_transport_catalogue::AGENT_ACTIONS;
use super::mcp_transport_session_agent::{parse_pty_description, require_action};
use crate::launch_service::description::resolve_spawn_pty_description;
use crate::launch_service::identity::TASK_POLL_INTERVAL_MS;
use crate::launch_service::spawn::{SpawnError, SpawnRequest, SpawnedSession};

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
    let action = require_action(args, "agent", AGENT_ACTIONS)?;
    if action != "spawn" {
        return Err(serde_json::json!({"error": format!(
            "Unknown action '{}' for tool 'agent'. Available: {}", action, AGENT_ACTIONS
        )}));
    }
    let keep_open = match args.get("keep_open") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| serde_json::json!({"error":"keep_open must be a boolean"}))?,
    };
    for removed in ["allow_alt_screen", "allowAltScreen"] {
        if args.get(removed).is_some() {
            return Err(
                serde_json::json!({"error":format!("Removed agent spawn parameter: {removed}; configure prevent_alt_screen for the agent instead")}),
            );
        }
    }
    let prompt = args["prompt"]
        .as_str()
        .ok_or_else(|| serde_json::json!({"error":"Action 'spawn' requires 'prompt'"}))?;
    let env = match args.get("env") {
        Some(value) => serde_json::from_value(value.clone()).map_err(|_| serde_json::json!({"error":"Action 'spawn' requires 'env' to be a map of string values"}))?,
        None => Default::default(),
    };
    let pty_description = resolve_spawn_pty_description(parse_pty_description(args)?, prompt);
    let name = match args.get("name") {
        Some(value) => Some(value.as_str().map(str::trim).filter(|name| !name.is_empty())
            .ok_or_else(|| serde_json::json!({"error":"Action 'spawn' requires 'name' to be a non-empty string when provided"}))?.to_owned()),
        None => None,
    };
    let scope = args
        .get("scope")
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| serde_json::json!({"error":"scope must be a task id"}))
        })
        .transpose()?;
    let capabilities = args.get("capabilities").map(crate::agent_capabilities::CapabilitySet::from_spawn_arg)
        .transpose().map_err(|error| serde_json::json!({"error":error,"code":"invalid_arguments","effect":"not_started"}))?;
    Ok(SpawnRequest {
        prompt: prompt.to_owned(),
        keep_open,
        env,
        pty_description,
        name,
        scope,
        capabilities,
        binary_path: args["binary_path"].as_str().map(str::to_owned),
        agent_type: args["agent_type"].as_str().map(str::to_owned),
        rows: args["rows"].as_u64().unwrap_or(24) as u16,
        cols: args["cols"].as_u64().unwrap_or(80) as u16,
        cwd: args["cwd"].as_str().map(str::to_owned),
        args: args
            .get("args")
            .and_then(|value| value.as_array())
            .map(|args| {
                args.iter()
                    .filter_map(|arg| arg.as_str().map(str::to_owned))
                    .collect()
            }),
        model: args["model"].as_str().map(str::to_owned),
        print_mode: args["print_mode"].as_bool().unwrap_or(false),
        output_format: args["output_format"].as_str().map(str::to_owned),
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
