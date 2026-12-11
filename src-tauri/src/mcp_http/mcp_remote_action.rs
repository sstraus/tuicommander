//! Native remote update input, shared by discovery, validation and dispatch.
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum RemoteAction {
    Preview {
        /// Configured remote connection ID.
        connection_id: String,
    },
    Update {
        /// Configured remote connection ID.
        connection_id: String,
        /// Live session count confirmed by the user (update only).
        confirmed_sessions: usize,
        /// Selected build digest from preview (update only).
        expected_sha256: String,
    },
}

pub(super) fn remote_action_schema() -> serde_json::Value {
    super::mcp_input_contract::action_schema::<RemoteAction>()
}
