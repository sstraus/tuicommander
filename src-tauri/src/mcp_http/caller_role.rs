//! The `agent` surface per caller role, in the catalogue and at dispatch (story 2805).
//!
//! The role comes only from identity TUIC wrote: the session parent link and the
//! orchestrator registration. No argument, message or client name is read.
//!
//! Two roles. An agent has mail and `spawn`. The orchestrator keeps every action.
//! The orchestrator is a registered peer in `orchestrator_peers` (Boss,
//! 2026-11-07: the coordinator registers with `orchestrator=true`). A caller with
//! no registered identity keeps the full surface: there is no identity to narrow
//! it by. A spawned child that registers `orchestrator=true` stays an agent: the
//! parent link is checked first. The mail-only managed-child role was removed
//! with the `children` capability (Boss, 2026-11-20).

use std::sync::{Arc, LazyLock};

use serde_json::{Value, json};

use crate::state::AppState;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum CallerRole {
    /// Every action: a registered orchestrator, or a caller with no registered identity.
    #[default]
    Orchestrator,
    /// May `spawn`: any bound session not registered as orchestrator.
    Agent,
}

impl CallerRole {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::Agent => "agent",
        }
    }
}

/// `agent` actions an agent keeps: mail, `register` (the binding repair path),
/// `spawn`, saved profile discovery and the task actions of its spawn.
const AGENT_ROLE_ACTIONS: &[&str] = &[
    "register",
    "list_peers",
    "send",
    "question",
    "inbox",
    "wait",
    "help",
    "spawn",
    "list_run_configs",
    "quotas",
    "quota_refresh",
    "task_get",
    "task_cancel",
];

/// The actions a role has; `None` means every action.
fn role_actions(role: CallerRole) -> Option<&'static [&'static str]> {
    match role {
        CallerRole::Orchestrator => None,
        CallerRole::Agent => Some(AGENT_ROLE_ACTIONS),
    }
}

/// The one line the instructions keep for an agent.
pub(super) const AGENT_MISSING_LINE: &str = "- Agent: `agent` has no launch or general subscriptions; they belong to the orchestrator. A live managed agent can use subscribe with filter=workflow, subscription inbox, ack and unsubscribe for its own workflow notifications. When your task needs one, report BLOCKED to your parent or orchestrator with `agent action=send`.\n";

pub(super) fn resolve(state: &Arc<AppState>, mcp_session_id: Option<&str>) -> CallerRole {
    let Some(caller) =
        super::mcp_transport_ancillary::resolve_mcp_origin_session(state, mcp_session_id)
    else {
        return CallerRole::Orchestrator;
    };
    role_for_peer(state, &caller)
}

fn role_for_peer(state: &AppState, caller: &str) -> CallerRole {
    // A spawned child stays an agent even if it registers `orchestrator=true`:
    // the parent link is checked first.
    if state.session_maps.session_parent.contains_key(caller) {
        return CallerRole::Agent;
    }
    if state.orchestrator_peers.contains(caller) {
        CallerRole::Orchestrator
    } else {
        CallerRole::Agent
    }
}

/// The same live PTY binding used by native workflow initiation. A plain
/// registration, an unbound fallback role, or a display name cannot grant it.
pub(super) fn workflow_mail_peer(state: &Arc<AppState>, sid: Option<&str>) -> Option<String> {
    let peer = super::mcp_transport_ancillary::resolve_mcp_origin_session(state, sid)?;
    if role_for_peer(state, &peer) != CallerRole::Agent || !state.peer_agents.contains_key(&peer) {
        return None;
    }
    let pty = state.live_pty_for_peer(&peer)?;
    crate::progress::project_for_session(state, &pty)?;
    Some(peer)
}

pub(super) fn is_workflow_mail_candidate(args: &Value) -> bool {
    match args["action"].as_str() {
        Some("subscribe") => args["filter"] == crate::mail_subscriptions::WORKFLOW_FILTER,
        Some("inbox" | "ack" | "unsubscribe") => args.get("subscription_id").is_some(),
        _ => false,
    }
}

/// The role the usage rollup records. A caller with no registered identity keeps
/// the full surface (`resolve` says orchestrator), but counting it as one would
/// mix scripted and unbound calls into the orchestrator's usage.
pub(super) fn rollup_role(state: &Arc<AppState>, mcp_session_id: Option<&str>) -> &'static str {
    if super::mcp_transport_ancillary::resolve_mcp_origin_session(state, mcp_session_id).is_none() {
        return "unbound";
    }
    resolve(state, mcp_session_id).as_str()
}

/// The action the role gate checks: a subscription read belongs to `subscribe`.
fn gated_action(args: &Value) -> &str {
    let action = args["action"].as_str().unwrap_or("");
    if matches!(action, "inbox" | "wait") && args.get("subscription_id").is_some() {
        "subscribe"
    } else {
        action
    }
}

/// Refuse the mail of a bot to a fork of its conversation: reading it there would take it
/// from the main conversation.
pub(super) fn refuse_mail_of_fork(tool: &str, args: &Value) -> Option<Value> {
    let reads_mail = tool == "agent"
        && matches!(
            args["action"].as_str(),
            Some("register" | "inbox" | "wait" | "subscribe" | "ack" | "unsubscribe")
        );
    reads_mail.then(|| {
        serde_json::json!({"error":"This conversation is a fork of the bot. Mail, wakes and reports stay with the bot's main conversation."})
    })
}

/// Refuse an `agent` action the caller's role does not have.
pub(super) fn refuse_call(role: CallerRole, tool: &str, args: &Value) -> Option<Value> {
    let allowed = role_actions(role)?;
    if tool != "agent" {
        return None;
    }
    let action = gated_action(args);
    if allowed.contains(&action) {
        return None;
    }
    Some(json!({
        "error": format!(
            "Role {} has no agent action '{action}'. Report BLOCKED to your parent or orchestrator with agent action=send when your task needs it.",
            role.as_str()
        ),
        "code": "role_denied",
        "role": role.as_str(),
        "effect": "not_started",
        "retryable": false,
    }))
}

/// Name the role on a refusal another gate produced for a managed child.
pub(super) fn name_role(refusal: &mut Value, role: CallerRole) {
    if role != CallerRole::Orchestrator && refusal.is_object() {
        refusal["role"] = json!(role.as_str());
    }
}

/// Which `agent` fields each action reads. A role keeps the fields of its actions.
pub(super) const AGENT_ACTION_FIELDS: &[(&str, &[&str])] = &[
    (
        "launch",
        &[
            "idempotency_key",
            "launch_id",
            "parent_session_id",
            "workspace",
            "spawn",
            "name",
            "keep_open",
        ],
    ),
    (
        "spawn",
        &[
            "work_item",
            "engagement_note",
            "prompt",
            "pty_description",
            "cwd",
            "model",
            "scope",
            "env",
            "print_mode",
            "output_format",
            "agent_type",
            "binary_path",
            "args",
            "rows",
            "cols",
            "name",
            "keep_open",
            "capabilities",
        ],
    ),
    ("list_run_configs", &[]),
    ("quotas", &[]),
    ("quota_refresh", &["key"]),
    ("question", &["question", "options", "id", "answer"]),
    (
        "register",
        &["tuic_session", "replaces", "name", "path", "orchestrator"],
    ),
    ("list_peers", &["to", "path", "connection_id", "compact"]),
    (
        "send",
        &[
            "to",
            "message",
            "report",
            "urgency",
            "keep_open",
            "connection_id",
        ],
    ),
    (
        "inbox",
        &[
            "byte_budget",
            "continuation",
            "limit",
            "since",
            "subscription_id",
        ],
    ),
    ("wait", &["timeout_ms", "since"]),
    ("subscribe", &["subscription_id", "filter", "limit"]),
    ("ack", &["subscription_id", "cursor"]),
    ("unsubscribe", &["subscription_id"]),
    ("task_get", &["task_id"]),
    ("task_cancel", &["task_id"]),
];

/// The compact `agent` description, one segment per action ("" = preamble).
pub(super) const AGENT_GUIDE: &[(&str, &str)] = &[
    (
        "",
        "Managed mail; no swarm. send to=orchestrator message=<text>: registered coordinator, no discovery. help: guide. PTYs auto-bind TUIC_SESSION; headerless register without tuic_session. Every worker must report task output or blockers with send. Lifecycle=state only; output=missing results only. Wait: do NOT poll in a loop; waits cap at 300s.",
    ),
    (
        "launch",
        "launch: loopback/authenticated, durable/idempotent. Requires registered parent_session_id, stable key/name, explicit keep_open, workspace={existing_path}|{repo_path,branch,base_ref?}, spawn={prompt,...}. Read launch_id; identical retry reuses, conflicting key errors. Uncertain: inspect, never respawn. Delivered=argv/PTY handoff, not acceptance; ready needs native Ready-screen. Caller owns model/account/brief.",
    ),
    (
        "spawn",
        "spawn: loopback or authenticated PTY, named before prompt; returns task_id. Read list_run_configs before selecting agent_type.",
    ),
    (
        "quotas",
        "quotas: cached account inventory, aliases, access reasons; no provider request.",
    ),
    (
        "quota_refresh",
        "quota_refresh: key from quotas; one policy-limited reading or unavailable reason; never switches credentials.",
    ),
    (
        "list_run_configs",
        "list_run_configs: saved run profiles (agent, name, model, is_default, when_to_use).",
    ),
    (
        "task_get",
        "task_get: caller-owned outcome retained 24h in-process across reconnect; working|input_required|completed|failed|cancelled, last three immutable. Poll no faster than poll_interval_ms.",
    ),
    (
        "task_cancel",
        "task_cancel: loopback or authenticated, caller-owned; final status unchanged, does NOT kill PTY (session kill does).",
    ),
    (
        "register",
        "register: stable UUID, default MCP-scoped; NEW UUID needs replaces or strands mail. Live-PTY identity cannot be superseded; inspect mail_stranded/identity_warning. No terminal: wait/inbox; subscribed ACP wakes idle ego. orchestrator=true/false sets/removes role, omission preserves; spawn never infers it. mail_wake=managed_pty_lifecycle means PTY wake; Codex=none even with PTY.",
    ),
    (
        "list_peers",
        "list_peers: local/remote peers; optional to/path/connection_id/compact, absent fields omitted; is_caller=true marks your own row.",
    ),
    (
        "question",
        "question: Bot creates durable user question in Needs you (desktop+phone); returns at once, answer by mail. Chat alone creates no ticket. options=buttons; id+answer settles a chat reply. Not authorization or ACP permission.",
    ),
    (
        "send",
        "send: requires to/message. to=parent (spawner), orchestrator (parent chain else unique role in path; missing/ambiguous errors), UUID, PTY, alias/name, connection/peer_id. Unknown: retry returned candidates. Optional report={state:ready|waiting|blocked|failed|dropped|progress,wait_for?:boss|review|dependency,question?:{id,text,options?:[{id,label}],recommended_option_id?}}; waiting needs wait_for; question only waiting/boss; ready=waiting_on_review; progress alone never overrides stage. Normal: inbox, optional payload-free idle wake. urgent/interrupt: course change before next step; Busy ego+Kitty: text, Ctrl+Enter. Else: Esc, wait <=5s idle, submit text; idle skips Esc. Dialogs/approvals/drafts block. Codex never wakes/steers PTY, inbox or active reader only. Unsupported/timeout: inbox only, no queue fallback. Inspect {urgent,interrupt}_{delivered,fallback_reason}, delivery_path; interrupt_payload_and_inbox proves input, not model action. Partial work/children may survive. Active waiters own delivery.",
    ),
    (
        "inbox",
        "inbox: FIFO <=100; omitted since resumes cursor, since=0 replays; follow has_more. Byte-budget includes envelope; concatenate/parse chunks, same action/token; expires 300s/eviction. Cursor advances on final chunk only; error: fresh read. missed_count=unread eviction.",
    ),
    (
        "wait",
        "wait: Block for fresh mail inline, next_since even on timeout; active wait suppresses terminal wake. byte_budget/continuation rejected before consumption.",
    ),
    (
        "subscribe",
        "subscribe: durable independent subscription_id; immutable actionable|all|exit|failure filter. actionable excludes routine lifecycle, not peer mail. Subscription inbox/wait: limit 1..100; no byte_budget/continuation/since. Reads never ACK; unacked batch replays unchanged. ACK before has_more. Only matching mail/retention loss wakes wait.",
    ),
    (
        "ack",
        "ack: processed batch cursor; same identity/id survives reconnect; deduplicate side effects by message id before ack. Journal retains newest 1000/peer across restarts; missed_count counts matching unacked evictions.",
    ),
    (
        "unsubscribe",
        "unsubscribe: remove reader only, not mail/other readers.",
    ),
];

fn guide_for(keep: impl Fn(&str) -> bool) -> String {
    AGENT_GUIDE
        .iter()
        .filter(|(action, _)| action.is_empty() || keep(action))
        .map(|(_, text)| *text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The full compact description every spawner receives.
pub(super) static AGENT_DESCRIPTION: LazyLock<String> = LazyLock::new(|| guide_for(|_| true));

/// Narrow the generated `agent` definition to a role. Runs on the private
/// validation definition, before the advertised schema is derived from it.
pub(super) fn restrict_agent_tool(tool: &mut Value, role: CallerRole, workflow_mail: bool) {
    let Some(actions) = role_actions(role) else {
        return;
    };
    if tool["name"] != "agent" {
        return;
    }
    let allowed = |action: &str| {
        actions.contains(&action)
            || workflow_mail && matches!(action, "subscribe" | "ack" | "unsubscribe")
    };
    let guide = if workflow_mail {
        format!(
            "{}\nManaged workflow mail only: subscribe with filter=workflow, then inbox and ack with that subscription_id. No general subscription access.",
            guide_for(|action| actions.contains(&action))
        )
    } else {
        guide_for(allowed)
    };
    tool["description"] = json!(guide);
    let schema = &mut tool["inputSchema"];
    let action = &mut schema["properties"]["action"];
    if let Some(actions) = action["enum"].as_array_mut() {
        actions.retain(|name| name.as_str().is_some_and(allowed));
        let names: Vec<&str> = actions.iter().filter_map(Value::as_str).collect();
        action["description"] = json!(format!("One of: {}", names.join(", ")));
    }
    let fields: Vec<&str> = AGENT_ACTION_FIELDS
        .iter()
        .filter(|(name, _)| allowed(name))
        .flat_map(|(_, fields)| fields.iter().copied())
        .collect();
    if let Some(properties) = schema["properties"].as_object_mut() {
        properties.retain(|name, _| name == "action" || fields.contains(&name.as_str()));
    }
    if workflow_mail {
        schema["properties"]["filter"]["enum"] =
            json!([crate::mail_subscriptions::WORKFLOW_FILTER]);
        schema["properties"]["filter"]["description"] = json!(
            "Required for subscribe: workflow notifications for runs initiated by this exact session."
        );
    } else if let Some(properties) = schema["properties"].as_object_mut() {
        properties.remove("subscription_id");
    }
    if let Some(conditions) = schema["allOf"].as_array_mut() {
        conditions.retain_mut(|condition| {
            let selector = &mut condition["if"]["properties"]["action"];
            if let Some(single) = selector["const"].as_str() {
                return allowed(single);
            }
            let Some(actions) = selector["enum"].as_array_mut() else {
                return true;
            };
            actions.retain(|name| name.as_str().is_some_and(allowed));
            !actions.is_empty()
        });
    }
}
