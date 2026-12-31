//! Typed transport to the existing frontend provider port. Rust owns policy.
use super::{model::WorkItemRef, protocol::WorkItemAction};
use crate::{AppState, state::AppEvent};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{sync::oneshot, time::Instant};

/// A client claims a request before its provider starts to work, so a longer silence means
/// that no client has the provider or that its window is busy. How long a claim takes was
/// not measured; `app_nap` records a gap of 2.561 s in a hidden window under load.
const CLAIM_TIMEOUT: Duration = Duration::from_secs(5);
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);
const NO_CLIENT: &str = "No work-item provider is available: no TUICommander window or browser is open. Nothing was read or changed.";
const NO_ANSWER: &str = "Work-item provider unavailable or request failed";
const UNCLAIMED: &str = "No open TUICommander window or browser with a work-item provider took this request within 5 seconds. Nothing was read or changed. Try once more; if it fails again, no provider is set up.";

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ProviderRequest {
    ResolveUrl {
        url: String,
    },
    FindKey {
        key: String,
        provider_id: String,
        account_id: String,
        cursor: Option<String>,
    },
    Detail {
        reference: WorkItemRef,
    },
    Comments {
        reference: WorkItemRef,
        cursor: String,
        limit: u32,
    },
    Act {
        reference: WorkItemRef,
        operation: WorkItemAction,
    },
}

impl ProviderRequest {
    fn is_write(&self) -> bool {
        matches!(self, Self::Act { .. })
    }
}

pub(crate) struct PendingProviderRequest {
    request: Option<ProviderRequest>,
    sender: oneshot::Sender<Value>,
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum BridgeInput {
    Claim { request_id: String },
    Complete { request_id: String, value: Value },
}

// A cancelled MCP request must not leave an orphan in the pending map.
struct PendingGuard<'a>(&'a AppState, String);
impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.0.work_item_requests.remove(&self.1);
    }
}

pub(crate) async fn request(
    state: &Arc<AppState>,
    request: ProviderRequest,
) -> Result<Value, String> {
    let clients = client_count(state);
    if clients == 0 {
        return Err(NO_CLIENT.into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let deadline = Instant::now() + REPLY_TIMEOUT;
    let mut value = offer(state, &id, &request, deadline).await?;
    if matches!(request, ProviderRequest::ResolveUrl { .. }) {
        // A client learns only from its provider whether a URL is its own. The same id goes
        // to the other clients, and a client does not take an id that it could not answer.
        for _ in 1..clients {
            if !value.is_null() {
                break;
            }
            value = match offer(state, &id, &request, deadline).await {
                Err(error) if error == UNCLAIMED => break,
                answer => answer?,
            };
        }
    }
    if value.is_null() {
        return Err(NO_ANSWER.into());
    }
    Ok(value)
}

/// Offers `request` to every client and waits for the answer of the one that claims it.
async fn offer(
    state: &Arc<AppState>,
    id: &str,
    request: &ProviderRequest,
    deadline: Instant,
) -> Result<Value, String> {
    if state.work_item_requests.len() >= 64 {
        return Err("Work-item providers are busy".into());
    }
    let (sender, mut receiver) = oneshot::channel();
    state.work_item_requests.insert(
        id.to_owned(),
        PendingProviderRequest {
            request: Some(request.clone()),
            sender,
        },
    );
    let _guard = PendingGuard(state, id.to_owned());
    let event = AppEvent::WorkItemProviderRequest {
        request_id: id.to_owned(),
        request: request.clone(),
    };
    let _ = state.event_bus.send(event);
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        use tauri::Emitter;
        let _ = app.emit(
            "work-item-provider-request",
            serde_json::json!({"request_id":id,"request":request}),
        );
    }
    let claim_by = deadline.min(Instant::now() + CLAIM_TIMEOUT);
    let reply = match tokio::time::timeout_at(claim_by, &mut receiver).await {
        Err(_) if withdraw_unclaimed(state, id) => return Err(UNCLAIMED.into()),
        Err(_) => tokio::time::timeout_at(deadline, receiver).await,
        reply => reply,
    };
    reply
        .map_err(|_| {
            if request.is_write() {
                "Work-item provider timed out; a dispatched write may have completed, read before retrying"
            } else {
                "Work-item provider timed out"
            }
        })?
        .map_err(|_| "Work-item provider disconnected".into())
}

/// The loaded desktop window and the open event streams; only these receive a request.
fn client_count(state: &AppState) -> usize {
    let streams = state.sse_client_count.load(Ordering::Relaxed);
    #[cfg(feature = "desktop")]
    if state.app_handle.read().is_some() && !state.webview_unloaded.load(Ordering::Acquire) {
        return streams + 1;
    }
    streams
}

/// Atomic with a claim: no client can run a request that this withdrew.
fn withdraw_unclaimed(state: &AppState, id: &str) -> bool {
    state
        .work_item_requests
        .remove_if(id, |_, pending| pending.request.is_some())
        .is_some()
}

pub(crate) fn execute(state: &AppState, input: BridgeInput) -> Result<Value, String> {
    match input {
        BridgeInput::Claim { request_id } => {
            let Some(mut pending) = state.work_item_requests.get_mut(&request_id) else {
                return Ok(Value::Null);
            };
            // Claim is atomic, so desktop and browser clients cannot both run an act.
            let Some(request) = pending.request.take() else {
                return Ok(Value::Null);
            };
            if request.is_write() && !state.config.read().mcp_work_item_writes {
                drop(pending);
                if let Some((_, pending)) = state.work_item_requests.remove(&request_id) {
                    let _ = pending.sender.send(Value::Null);
                }
                return Ok(Value::Null);
            }
            serde_json::to_value(request).map_err(|_| "Cannot encode work-item request".into())
        }
        BridgeInput::Complete { request_id, value } => {
            if let Some(pending) = state.work_item_requests.get(&request_id)
                && pending.request.is_some()
            {
                return Err("Work-item request has not been claimed".into());
            }
            if let Some((_, pending)) = state.work_item_requests.remove(&request_id) {
                let _ = pending.sender.send(value);
            }
            Ok(Value::Null)
        }
    }
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn work_item_provider_bridge(
    state: tauri::State<'_, Arc<AppState>>,
    input: BridgeInput,
) -> Result<Value, String> {
    execute(state.inner(), input)
}

#[cfg(test)]
#[path = "provider_bridge_tests.rs"]
mod tests;
