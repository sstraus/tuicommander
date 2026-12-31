//! Typed ego extensions outside standard ACP.
//!
//! ACP has no way to hold a turn at a boundary and no way to compact a session
//! into a successor, so ego adds `_it.straus.ego/pause`, `_it.straus.ego/resume`
//! and `_it.straus.ego/compact` under the extension namespace the protocol
//! reserves for exactly this. They are typed here rather than sent as loose JSON because
//! they are a contract with one specific agent at one specific version, and a
//! contract that only exists as a `json!` literal at the call site is one
//! nothing checks.
//!
//! The wire shapes are ego's, read from `AcpHoldRequest`, `AcpHoldResponse`,
//! `AcpCompactRequest` and `AcpCompactResponse` in that repository's
//! `crates/ego-acp/src/serve.rs`. Ego's request structs carry
//! `deny_unknown_fields`, so an extra field here is a rejected call, not a
//! tolerated one.

use crate::acp::schema as acp;
use agent_client_protocol::{Error, JsonRpcMessage, JsonRpcRequest, UntypedMessage};
use serde::{Deserialize, Serialize};

use super::{
    EGO_COMPACT_METHOD, EGO_PAUSE_METHOD, EGO_RESUME_METHOD, EgoCompactResponse, EgoHoldResponse,
};

/// The reverse-DNS namespace of every ego extension name (ego 1214): `_meta`
/// keys are `it.straus.ego/<name>`, custom methods and enum values
/// `_it.straus.ego/<name>`.
const EGO_NAMESPACE: &str = "it.straus.ego";

/// ego's flat `_meta` key for `name`.
pub(super) fn meta_key(name: &str) -> String {
    format!("{EGO_NAMESPACE}/{name}")
}

/// The value ego put under its key `name` in `meta`.
pub(super) fn meta_value<'a>(
    meta: Option<&'a serde_json::Map<String, serde_json::Value>>,
    name: &str,
) -> Option<&'a serde_json::Value> {
    meta?.get(&meta_key(name))
}

/// ego's code for a prompt that stopped at a pause boundary (`data.kind`
/// `session_held`). The message is explanatory, never the signal.
pub(super) const EGO_SESSION_HELD: i32 = 1011;

/// ego's code for a turn that was cut with an unknown result (`data.kind` `uncertain`).
const EGO_TURN_UNCERTAIN: i32 = 1020;
/// ego's code for the refusal of a session that holds such a turn (`data.kind`
/// `effect_uncertain`).
const EGO_SESSION_UNCERTAIN: i32 = 1012;

/// Whether the agent refuses every later prompt of the session that gave this error.
pub(crate) fn session_uncertain(code: Option<i32>, data: Option<&serde_json::Value>) -> bool {
    let kind = data
        .and_then(|data| data.get("kind"))
        .and_then(serde_json::Value::as_str);
    matches!(
        (code, kind),
        (Some(EGO_TURN_UNCERTAIN), Some("uncertain"))
            | (Some(EGO_SESSION_UNCERTAIN), Some("effect_uncertain"))
    )
}

/// Whether the agent refused a prompt because the session holds such a turn. ego checks this
/// before it takes the prompt in, so the prompt never ran.
pub(crate) fn refuses_uncertain_session(
    code: Option<i32>,
    data: Option<&serde_json::Value>,
) -> bool {
    code == Some(EGO_SESSION_UNCERTAIN) && session_uncertain(code, data)
}

/// The idle stop reason ego reports when a hold reaches its boundary.
pub(super) const EGO_PAUSED_STOP_REASON: &str = "_it.straus.ego/paused";

/// Ego reports a session it could not set up as a config update with
/// `_meta["it.straus.ego/configOptions"].state = "failed"` and its JSON-RPC
/// error in `_meta["it.straus.ego/error"]` (ego-acp `failed_config_options`).
/// No offers follow it, so a caller that waits for one only reaches its
/// deadline and loses ego's reason. Returns that reason; internal errors carry
/// it in `data`. The actor keeps it in the attachment snapshot, so a waiter
/// that starts after the update still reads it.
/// Whether a session answer says its config offer is still being measured.
pub(super) fn config_pending(meta: Option<&serde_json::Map<String, serde_json::Value>>) -> bool {
    meta_value(meta, "configOptions")
        .and_then(|value| value.get("state"))
        .and_then(serde_json::Value::as_str)
        == Some("pending")
}

pub(super) fn failed_configuration(options: &acp::ConfigOptionUpdate) -> Option<String> {
    let meta = options.meta.as_ref();
    if meta_value(meta, "configOptions")?["state"] != "failed" {
        return None;
    }
    let error = meta_value(meta, "error").unwrap_or(&serde_json::Value::Null);
    let mut reason = error["message"]
        .as_str()
        .unwrap_or("no error message")
        .to_owned();
    if let Some(data) = error.get("data").filter(|data| !data.is_null()) {
        let data = data
            .as_str()
            .map_or_else(|| data.to_string(), str::to_owned);
        reason = format!("{reason}: {data}");
    }
    Some(format!("ego session setup failed: {reason}"))
}

/// The version of the ego extensions this client speaks, and only this one.
///
/// Not a range and not a minimum. A host that guessed forwards would be
/// asserting what a version it has never seen means, which is the one thing an
/// extension version exists to stop.
pub(super) const EGO_EXTENSION_VERSION: u32 = 1;

/// One `_it.straus.ego/pause` or `_it.straus.ego/resume`.
///
/// One type for both, as in ego, because they carry the same three fields and
/// differ only in which method names them. Two structs would be two places to
/// keep the version rule in step.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EgoHoldWire<const RELEASE: bool> {
    pub v: u32,
    pub session_id: String,
    pub request_id: String,
}

const fn hold_method(release: bool) -> &'static str {
    if release {
        EGO_RESUME_METHOD
    } else {
        EGO_PAUSE_METHOD
    }
}

impl<const RELEASE: bool> JsonRpcMessage for EgoHoldWire<RELEASE> {
    fn matches_method(method: &str) -> bool {
        method == hold_method(RELEASE)
    }

    fn method(&self) -> &str {
        hold_method(RELEASE)
    }

    fn to_untyped_message(&self) -> Result<UntypedMessage, Error> {
        UntypedMessage::new(self.method(), self)
    }

    fn parse_message(method: &str, params: &serde_json::Value) -> Result<Self, Error> {
        if !Self::matches_method(method) {
            return Err(Error::method_not_found());
        }
        agent_client_protocol::util::json_cast_params(params)
    }
}

impl<const RELEASE: bool> JsonRpcRequest for EgoHoldWire<RELEASE> {
    type Response = EgoHoldResponse;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EgoRetryWire {
    pub v: u32,
    pub session_id: String,
}

impl JsonRpcMessage for EgoRetryWire {
    fn matches_method(method: &str) -> bool {
        method == super::EGO_RETRY_METHOD
    }

    fn method(&self) -> &str {
        super::EGO_RETRY_METHOD
    }

    fn to_untyped_message(&self) -> Result<UntypedMessage, Error> {
        UntypedMessage::new(self.method(), self)
    }

    fn parse_message(method: &str, params: &serde_json::Value) -> Result<Self, Error> {
        if !Self::matches_method(method) {
            return Err(Error::method_not_found());
        }
        agent_client_protocol::util::json_cast_params(params)
    }
}

impl JsonRpcRequest for EgoRetryWire {
    type Response = super::EgoRetryResponse;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EgoCompactWire {
    pub v: u32,
    pub session_id: String,
    pub request_id: String,
}

impl JsonRpcMessage for EgoCompactWire {
    fn matches_method(method: &str) -> bool {
        method == EGO_COMPACT_METHOD
    }

    fn method(&self) -> &str {
        EGO_COMPACT_METHOD
    }

    fn to_untyped_message(&self) -> Result<UntypedMessage, Error> {
        UntypedMessage::new(self.method(), self)
    }

    fn parse_message(method: &str, params: &serde_json::Value) -> Result<Self, Error> {
        if !Self::matches_method(method) {
            return Err(Error::method_not_found());
        }
        agent_client_protocol::util::json_cast_params(params)
    }
}

impl JsonRpcRequest for EgoCompactWire {
    type Response = EgoCompactResponse;
}
