//! Messages that the phone client reads and that no other Rust type describes.
//!
//! `mcp_http/phone_contract_tests.rs` generates `src/types/phone.gen.ts` from
//! these types and from the session types they contain.
use crate::state::{LogLine, SessionState};
use schemars::JsonSchema;
use serde::Serialize;

/// What this host offers to an installed phone app, on `GET /api/version`.
#[derive(Serialize, JsonSchema)]
pub(crate) struct PhoneSupport {
    /// Raised only by a change that an app of the previous number cannot read.
    pub api: u32,
    /// The oldest app number that this host still serves.
    pub min_app_api: u32,
    /// Features that an older host lacks. An app hides the control of an absent one.
    pub capabilities: &'static [&'static str],
}

pub(crate) const PHONE_SUPPORT: PhoneSupport = PhoneSupport {
    api: 1,
    min_app_api: 1,
    capabilities: &[],
};

/// One text frame of `GET /sessions/{id}/stream?format=log`.
#[derive(Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub(crate) enum LogStreamFrame<'a> {
    Log {
        /// Absolute offset of the first line of `lines`.
        offset: usize,
        /// Cursor after this frame. A client that reconnects sends it back as `?offset=`.
        total_lines: usize,
        #[serde(skip_serializing_if = "<[LogLine]>::is_empty")]
        lines: &'a [LogLine],
        /// The visible rows; present only when they changed.
        #[serde(skip_serializing_if = "Option::is_none")]
        screen: Option<&'a [LogLine]>,
        /// The text in the input box of the agent; present only with `screen`.
        #[serde(skip_serializing_if = "Option::is_none")]
        input_line: Option<&'a str>,
    },
    State {
        state: &'a SessionState,
    },
    Title {
        title: &'a str,
    },
    Bell,
}

impl LogStreamFrame<'_> {
    pub(crate) fn to_text(&self) -> String {
        serde_json::to_string(self).expect("log stream frame serializes as JSON")
    }
}

/// Body of `GET /sessions/{id}/output?format=log`.
#[derive(Serialize, JsonSchema)]
pub(crate) struct LogWindow {
    pub lines: Vec<LogLine>,
    pub total_lines: usize,
    /// Absolute offset of the first returned line.
    pub offset: usize,
    pub screen: Vec<LogLine>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_line: Option<String>,
}

/// `session-created` on `/events`.
#[derive(Serialize, JsonSchema)]
pub(crate) struct SessionCreatedEvent<'a> {
    pub session_id: &'a str,
    pub tuic_session: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub agent_type: Option<&'a str>,
    pub display_name: Option<&'a str>,
    pub parent_session: Option<&'a str>,
}

/// `session-closed` on `/events`.
#[derive(Serialize, JsonSchema)]
pub(crate) struct SessionClosedEvent<'a> {
    pub session_id: &'a str,
    pub reason: &'a str,
}

/// `session-state-changed` on `/events`.
#[derive(Serialize, JsonSchema)]
pub(crate) struct SessionStateChangedEvent<'a> {
    pub session_id: &'a str,
    pub state: &'a SessionState,
}

/// `chat-view-changed` on `/events`.
#[derive(Serialize, JsonSchema)]
pub(crate) struct ChatViewChangedEvent<'a> {
    pub session_id: &'a str,
    pub seq: u64,
}
