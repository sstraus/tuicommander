//! Typed native agent action input.
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
#[allow(
    dead_code,
    reason = "Some existing service adapters retain the original wire object"
)]
pub(super) enum AgentAction {
    #[schemars(extend("oneOf" = [{"properties":{"action":{},"launch_id":{}},"required":["launch_id"],"additionalProperties":false},{"properties":{"action":{},"idempotency_key":{"pattern":"\\S"},"parent_session_id":{},"name":{"pattern":"^\\S(?:[\\s\\S]*\\S)?$"},"keep_open":{},"workspace":{},"spawn":{}},"required":["idempotency_key","parent_session_id","name","keep_open","workspace","spawn"],"additionalProperties":false}]))]
    Launch {
        /// launch: read only a durable receipt by handle; omit all creation fields.
        launch_id: Option<String>,
        /// launch: stable retry key scoped to parent; do not change after a lost reply.
        #[schemars(extend("minLength" = 1, "maxLength" = 256))]
        idempotency_key: Option<String>,
        /// launch: registered parent peer identity.
        parent_session_id: Option<String>,
        /// Non-empty peer/session display name (optional for spawn/register; default 'agent')
        name: Option<String>,
        /// launch: required explicit child lifetime; spawn: keep this child open; send: set or clear the recipient child's keep-open flag.
        keep_open: Option<bool>,
        /// launch: exactly {existing_path} or {repo_path,branch,base_ref?}. Never falls back to another checkout.
        #[schemars(extend("oneOf" = [{"type":"object","properties":{"existing_path":{"type":"string"}},"required":["existing_path"],"additionalProperties":false},{"type":"object","properties":{"repo_path":{"type":"string"},"branch":{"type":"string"},"base_ref":{"type":["string","null"]}},"required":["repo_path","branch"],"additionalProperties":false}]))]
        workspace: Option<serde_json::Map<String, serde_json::Value>>,
        /// launch: spawn options (prompt, agent_type, binary_path, args, model, env). cwd/name/keep_open belong to the transaction and are rejected here.
        #[schemars(extend("properties" = {"prompt":{"type":"string","description":"Task prompt for the agent (action=spawn)"},"pty_description":{"type":["string","null"],"description":"Short task description shown above the terminal (action=spawn)"},"model":{"type":"string","description":"Structured model flag; preserved when args is also set (action=spawn)"},"env":{"type":"object","additionalProperties":{"type":"string"},"description":"Child env overrides after run-config env; TUIC_SESSION/TUIC_PARENT stay protected (action=spawn)"},"print_mode":{"type":"boolean","description":"false (default): visible tab, observable via inbox; true: headless, no tab (action=spawn)"},"output_format":{"type":"string","description":"Output format, e.g. 'json' (action=spawn)"},"agent_type":{"type":"string","description":"Saved run config name (checked first) or agent binary (claude, codex, ...); case-insensitive (action=spawn)"},"binary_path":{"type":"string","description":"Override agent binary path (action=spawn)"},"args":{"type":"array","items":{"type":"string"},"description":"Extra CLI args after structured flags and agent defaults; scrollback follows per-agent prevent_alt_screen (action=spawn)."},"rows":{"type":"integer","description":"Terminal rows (action=spawn)","minimum":1,"maximum":500},"cols":{"type":"integer","description":"Terminal cols (action=spawn)","minimum":1,"maximum":500}}, "required" = ["prompt"], "not" = {"anyOf":[{"required":["action"]},{"required":["name"]},{"required":["keep_open"]},{"required":["cwd"]},{"required":["parent_session_id"]},{"required":["idempotency_key"]}]}))]
        spawn: Option<serde_json::Map<String, serde_json::Value>>,
    },
    Spawn {
        /// Task prompt for the agent (action=spawn)
        prompt: Option<String>,
        /// Short task description shown above the terminal (action=spawn)
        #[schemars(extend("type" = ["string", "null"]))]
        pty_description: Option<String>,
        /// Working directory (action=spawn)
        cwd: Option<String>,
        /// Structured model flag; preserved when args is also set (action=spawn)
        model: Option<String>,
        /// Task-secret scope from secret put. Fails if missing/expired; values enter child env only (action=spawn).
        scope: Option<String>,
        /// Child env overrides after run-config env; TUIC_SESSION/TUIC_PARENT stay protected (action=spawn)
        #[schemars(extend("additionalProperties" = {"type":"string"}))]
        env: Option<serde_json::Map<String, serde_json::Value>>,
        /// false (default): visible tab, observable via inbox; true: headless, no tab (action=spawn)
        print_mode: Option<bool>,
        /// Output format, e.g. 'json' (action=spawn)
        output_format: Option<String>,
        /// Saved run config name (checked first) or agent binary (claude, codex, ...); case-insensitive (action=spawn)
        agent_type: Option<String>,
        /// Override agent binary path (action=spawn)
        binary_path: Option<String>,
        /// Extra CLI args after structured flags and agent defaults; scrollback follows per-agent prevent_alt_screen (action=spawn).
        args: Option<Vec<String>>,
        /// Terminal rows (action=spawn)
        #[schemars(range(min = 1, max = 500))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        rows: Option<u64>,
        /// Terminal cols (action=spawn)
        #[schemars(range(min = 1, max = 500))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        cols: Option<u64>,
        /// Non-empty peer/session display name (optional for spawn/register; default 'agent')
        name: Option<String>,
        /// launch: required explicit child lifetime; spawn: keep this child open; send: set or clear the recipient child's keep-open flag.
        keep_open: Option<bool>,
        /// action=spawn (launch: spawn.capabilities): omit it. operator=automation cutover/rollback and workflow approval answers; a child gets it only when named, and a capped spawner grants only its own.
        #[schemars(extend("uniqueItems" = true, "items" = {"type":"string","enum":["operator"]}))]
        capabilities: Option<Vec<String>>,
    },
    ListRunConfigs {},
    Register {
        /// Optional stable UUID (action=register). Managed PTYs auto-bind; a headerless caller omits it for an MCP-scoped UUID.
        tuic_session: Option<String>,
        /// Prior tuic_session this registration supersedes (action=register). Required to inherit the old inbox under a new UUID; identity is never guessed. Ignored while that identity owns a live PTY (reports mail_stranded).
        replaces: Option<String>,
        /// Non-empty peer/session display name (optional for spawn/register; default 'agent')
        name: Option<String>,
        /// Git repo root path (action=register optional, action=list_peers filter)
        path: Option<String>,
        /// Enable or remove orchestrator inbox-only routing (action=register); omission keeps the role, spawning a child never infers it.
        orchestrator: Option<bool>,
    },
    ListPeers {
        /// Recipient (action=send, required): tuic_session UUID, PTY id, alias, unique short PTY-id prefix, unique display name, or the workflow-worker address from the launch brief
        to: Option<String>,
        /// Git repo root path (action=register optional, action=list_peers filter)
        path: Option<String>,
        /// Remote connection qualifier (session list/output/submit; agent list_peers/send). Addresses also accept connection/id; local/id is the desktop hub.
        connection_id: Option<String>,
        /// Inventory only: identity, state, activity_age_ms and explicit omitted_fields.
        compact: Option<bool>,
    },
    Send {
        /// Optional typed report on send. message remains required. waiting requires wait_for. A question is allowed only when waiting on boss. ready means waiting_on_review; progress alone never changes stage.
        #[schemars(extend("properties" = {"state":{"type":"string","enum":["ready","waiting","blocked","failed","dropped","progress"]},"artifacts":{"type":"array","maxItems":64,"items":{"type":"string","minLength":1,"maxLength":4096}},"wait_for":{"type":"string","enum":["boss","review","dependency"]},"question":{"type":"object","additionalProperties":false,"required":["id","text"],"properties":{"id":{"type":"string","minLength":1},"text":{"type":"string","minLength":1},"options":{"type":"array","minItems":1,"items":{"type":"object","additionalProperties":false,"required":["id","label"],"properties":{"id":{"type":"string","minLength":1},"label":{"type":"string","minLength":1}}}},"recommended_option_id":{"type":"string"}}}}, "required" = ["state"], "additionalProperties" = false))]
        report: Option<serde_json::Map<String, serde_json::Value>>,
        /// action=send: normal (default), urgent or interrupt. The send description holds delivery behavior and receipt fields.
        #[schemars(extend("enum" = ["normal","urgent","interrupt"]))]
        urgency: Option<String>,
        /// launch: required explicit child lifetime; spawn: keep this child open; send: set or clear the recipient child's keep-open flag.
        keep_open: Option<bool>,
        /// Remote connection qualifier (session list/output/submit; agent list_peers/send). Addresses also accept connection/id; local/id is the desktop hub.
        connection_id: Option<String>,
        /// Recipient (action=send, required): tuic_session UUID, PTY id, alias, unique short PTY-id prefix, unique display name, or the workflow-worker address from the launch brief
        to: String,
        /// Message content, max 64KB (action=send, required even with report)
        message: String,
    },
    Inbox {
        /// Opt into byte-bounded JSON-text chunks (inbox/output). Includes the JSON page envelope, not MCP framing. Default on continuation: 4096.
        #[schemars(range(min = 1024, max = 65536))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        byte_budget: Option<u64>,
        /// Opaque byte-budget page token; repeat with same action and target. Concatenate chunk values, then parse JSON. Expires after 300s or eviction.
        continuation: Option<String>,
        /// Max inbox entries (action=inbox; default and maximum 100). Read again while has_more.
        #[schemars(range(min = 1, max = 100))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        limit: Option<u64>,
        /// Logical unix-millis cursor (action=inbox|wait). OMIT IT to resume from your last read; since=0 replays the whole inbox. Every wait/inbox reply carries next_since, even on timeout
        #[schemars(with = "Option<i64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        since: Option<u64>,
        /// Independent durable reader (subscribe, inbox, wait, ack, unsubscribe). Reuse the same peer identity and id on reconnect.
        #[schemars(extend("minLength" = 1, "maxLength" = 64, "pattern" = "^[A-Za-z0-9_-]+$"))]
        subscription_id: Option<String>,
    },
    Wait {
        /// Max wait in ms (action=wait; default 60000). Values at or above 300000 run as 295000. On timeout returns {timed_out:true}.
        #[schemars(range(min = 1, max = 300000))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        timeout_ms: Option<u64>,
        /// Logical unix-millis cursor (action=inbox|wait). OMIT IT to resume from your last read; since=0 replays the whole inbox. Every wait/inbox reply carries next_since, even on timeout
        #[schemars(with = "Option<i64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        since: Option<u64>,
        /// Independent durable reader (subscribe, inbox, wait, ack, unsubscribe). Reuse the same peer identity and id on reconnect.
        #[schemars(extend("minLength" = 1, "maxLength" = 64, "pattern" = "^[A-Za-z0-9_-]+$"))]
        subscription_id: Option<String>,
        /// Max inbox entries (action=inbox; default and maximum 100). Read again while has_more.
        #[schemars(range(min = 1, max = 100))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        limit: Option<u64>,
    },
    Subscribe {
        /// Immutable subscription filter; default actionable. Exit includes failed exits; failure includes nonzero exits and delivery failures; report has only TUIC child_report mail, one per task a child stopped without reporting.
        #[schemars(extend("enum" = ["actionable","all","exit","failure","report","workflow"]))]
        filter: Option<String>,
        /// Max inbox entries (action=inbox; default and maximum 100). Read again while has_more.
        #[schemars(range(min = 1, max = 100))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        limit: Option<u64>,
        /// Independent durable reader (subscribe, inbox, wait, ack, unsubscribe). Reuse the same peer identity and id on reconnect.
        #[schemars(extend("minLength" = 1, "maxLength" = 64, "pattern" = "^[A-Za-z0-9_-]+$"))]
        subscription_id: String,
    },
    Ack {
        /// Independent durable reader (subscribe, inbox, wait, ack, unsubscribe). Reuse the same peer identity and id on reconnect.
        #[schemars(extend("minLength" = 1, "maxLength" = 64, "pattern" = "^[A-Za-z0-9_-]+$"))]
        subscription_id: String,
        /// Returned subscription batch cursor to acknowledge (ack only); not a legacy since timestamp.
        #[schemars(range(min = 0))]
        #[schemars(with = "u64")]
        cursor: serde_json::Number,
    },
    Unsubscribe {
        /// Independent durable reader (subscribe, inbox, wait, ack, unsubscribe). Reuse the same peer identity and id on reconnect.
        #[schemars(extend("minLength" = 1, "maxLength" = 64, "pattern" = "^[A-Za-z0-9_-]+$"))]
        subscription_id: String,
    },
    TaskGet {
        /// Task handle returned by agent spawn (required for task_get/task_cancel).
        task_id: String,
    },
    TaskCancel {
        /// Task handle returned by agent spawn (required for task_get/task_cancel).
        task_id: String,
    },
    Help {},
}

pub(super) fn input_schema() -> serde_json::Value {
    super::mcp_input_contract::flat_action_schema::<AgentAction>(true, serde_json::json!({}), false)
}

/// Shared fallback guidance for adapters called outside the MCP dispatcher.
pub(super) fn action_names() -> &'static str {
    static NAMES: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        input_schema()["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    });
    &NAMES
}
