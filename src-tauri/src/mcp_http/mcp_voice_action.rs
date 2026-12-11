//! Typed input of the native `voice` tool. One tagged enum is the validating schema, the
//! advertised schema and the handler input, so the fields each action requires live in one place.
use schemars::JsonSchema;
use serde::Deserialize;

#[cfg_attr(not(feature = "dictation"), allow(dead_code))]
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum VoiceAction {
    /// Say a reply out loud to the conversation armed for this caller.
    Speak {
        /// What to say, max 2000 characters.
        text: String,
        /// The turn this reply answers (optional but recommended).
        turn: Option<u64>,
    },
    /// Stop speaking, drop the queue and open a new turn.
    Stop,
    /// Whether this caller could speak, and the outcome of one utterance.
    Status {
        /// A reply id returned by `speak`.
        utterance_id: Option<String>,
    },
    /// The full guide; answered before dispatch.
    Help,
}

pub(super) fn voice_action_schema() -> serde_json::Value {
    super::mcp_input_contract::action_schema::<VoiceAction>()
}
