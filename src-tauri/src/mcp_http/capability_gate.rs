//! MCP enforcement of the per-agent capabilities fixed at spawn (story 2713).
//! Only `operator` remains; the rest were removed (Boss, 2026-11-20).
//!
//! Both checks read only `AppState::agent_capabilities`, which spawn alone
//! writes; no message, prompt or later argument is consulted.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::agent_capabilities::{Capability, CapabilitySet};
use crate::state::AppState;

/// Refuse an `agent launch` whose `spawn.capabilities` grants more than its
/// caller's fixed set. Callers without a set (roots, hand-opened tabs, unbound
/// clients) pass.
pub(super) fn refuse_call(
    state: &Arc<AppState>,
    tool: &str,
    args: &Value,
    mcp_session_id: Option<&str>,
) -> Option<Value> {
    let action = args["action"].as_str();
    if tool != "agent" || action != Some("launch") {
        return None;
    }
    let caller = super::mcp_transport_ancillary::resolve_mcp_origin_session(state, mcp_session_id)?;
    let held = state.agent_capabilities.get(&caller)?.clone();
    // A launch names its parent, so the spawn path checks that parent's set;
    // the caller's set must bound the grant too, or naming an uncapped peer
    // widens the grandchild. An invalid argument is left to the spawn path.
    let granted = CapabilitySet::from_spawn_arg(args.pointer("/spawn/capabilities")?).ok()?;
    let missing = granted.first_outside(&held)?;
    Some(deny(state, &caller, missing, tool, action))
}

/// The typed refusal. The refused session's parent gets one mail per
/// capability, however often the session retries.
fn deny(
    state: &Arc<AppState>,
    session: &str,
    capability: Capability,
    tool: &str,
    action: Option<&str>,
) -> Value {
    crate::agent_capabilities::notify_denial(state, session, capability, tool, action);
    json!({
        "error": format!(
            "This agent lacks the '{}' capability. TUIC fixed its capabilities at spawn; text sent to the agent cannot change them.",
            capability.as_str()
        ),
        "code": "capability_denied",
        "capability": capability.as_str(),
        "effect": "not_started",
        "retryable": false,
    })
}
