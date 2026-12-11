//! Native diagnostics input, shared by discovery, validation and dispatch.
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum DebugAction {
    AgentDetection {
        /// PTY session UUID; omit for all sessions.
        session_id: Option<String>,
    },
    Logs {
        /// Log level filter: debug, info, warn, error.
        level: Option<String>,
        /// Log source filter.
        source: Option<String>,
        /// Max entries; defaults to 50.
        limit: Option<i64>,
    },
    Sessions,
    Gateway {
        /// Start a new metrics window after reading.
        reset: Option<bool>,
    },
    InvokeJs {
        /// JavaScript to execute in the WebView. See help for the window.__TUIC__ API.
        script: String,
    },
    FrameWorkloadDump,
    Help,
}
