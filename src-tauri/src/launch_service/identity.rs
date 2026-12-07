//! Shared peer routing and task identity conventions.
pub(crate) fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// How long a deferred initial prompt may sit undelivered before the parent is
/// told. The prompt is not dropped at this point — it stays queued for the
/// child's next ready window — so this is a "not yet" warning, not a deadline.
pub(crate) const INITIAL_PROMPT_DELIVERY_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(30);

/// Placeholder stored in `session_parent` when a caller spawns before binding
/// its MCP connection to a TUIC peer identity. The later `register` call swaps
/// this for the stable TUIC session UUID and migrates any early lifecycle mail.
const PENDING_PARENT_PREFIX: &str = "pending-mcp:";

pub(crate) fn pending_parent_id(mcp_session_id: &str) -> String {
    format!("{PENDING_PARENT_PREFIX}{mcp_session_id}")
}

/// A placeholder is a routing key, not a session: never publish it as a parent.
pub(crate) fn is_pending_parent(parent: &str) -> bool {
    parent.starts_with(PENDING_PARENT_PREFIX)
}

/// Interval a client should poll a task handle at. Floored well above zero so a
/// stuck orchestrator cannot hot-loop the server.
pub(crate) const TASK_POLL_INTERVAL_MS: u64 = 1000;

/// Owner recorded for a caller with no identity of any kind. `agent spawn` is
/// loopback-only and per AGENTS.md the OS user is the auth boundary, so anonymous
/// local callers share one bucket rather than being locked out of their own tasks.
const ANONYMOUS_TASK_OWNER: &str = "loopback";

/// Every identity the caller may legitimately claim, most specific first.
///
/// The first element stamps a new task; the whole set is what an ownership check
/// accepts. Both matter: a caller that spawns before registering is stamped with
/// its pending id, and once it auto-binds its specific identity changes — it must
/// not lose the handle it was already given. `pending_parent_id` is the same alias
/// `link_pending_children_to_parent` reconciles for child sessions.
pub(crate) fn caller_task_identities(
    caller_tuic: Option<&str>,
    mcp_session_id: Option<&str>,
) -> Vec<String> {
    let mut identities: Vec<String> = caller_tuic
        .map(str::to_string)
        .into_iter()
        .chain(mcp_session_id.map(pending_parent_id))
        .collect();
    if identities.is_empty() {
        identities.push(ANONYMOUS_TASK_OWNER.to_string());
    }
    identities
}

/// The identity a new task is stamped with.
pub(crate) fn task_owner_identity(
    caller_tuic: Option<&str>,
    mcp_session_id: Option<&str>,
) -> String {
    caller_task_identities(caller_tuic, mcp_session_id).swap_remove(0)
}
