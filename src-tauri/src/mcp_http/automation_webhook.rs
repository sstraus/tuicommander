//! External deliveries use only their own webhook credential, never the app password.
use super::*;
use crate::automations::{
    definitions::DefinitionStore,
    runtime::AutomationRuntime,
    webhook::{WebhookError, WebhookStore},
};
use axum::{Extension, http::HeaderMap};
use axum_server_dual_protocol::Protocol;

pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/automations/webhooks/{id}", post(receive))
}

async fn receive(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    protocol: Option<Extension<Protocol>>,
    headers: HeaderMap,
    body: String,
) -> Response {
    // Connection evidence, not X-Forwarded-Proto: prevents sending a hook over plaintext.
    if !matches!(protocol, Some(Extension(Protocol::Tls))) {
        return (
            StatusCode::UPGRADE_REQUIRED,
            "Webhook delivery requires HTTPS",
        )
            .into_response();
    }
    let definitions = DefinitionStore::new();
    let definition = match definitions.get(&id) {
        Ok(definition) => definition,
        Err(_) => return (StatusCode::NOT_FOUND, "Webhook not found").into_response(),
    };
    if !definition.enabled {
        return (StatusCode::FORBIDDEN, "Automation is paused").into_response();
    }
    let sequence = headers
        .get("x-tuic-sequence")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let signature = headers
        .get("x-tuic-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let store = match WebhookStore::open(definitions.webhook_path()) {
        Ok(store) => store,
        Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
    };
    let trigger = match store.accept(&id, sequence, signature, &body) {
        Ok(trigger) => trigger,
        Err(WebhookError::Disabled) => {
            return (StatusCode::NOT_FOUND, "Webhook not enabled").into_response();
        }
        Err(WebhookError::Authentication) => {
            return (
                StatusCode::UNAUTHORIZED,
                "Invalid webhook signature or sequence",
            )
                .into_response();
        }
        Err(WebhookError::Replay) => {
            return (StatusCode::CONFLICT, "Webhook sequence already consumed").into_response();
        }
        Err(WebhookError::Store(error)) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, error).into_response();
        }
    };
    // An authenticated sequence is consumed even if launch fails; this is not a delivery queue.
    match AutomationRuntime::run_trigger(&state, &id, trigger).await {
        Ok(run) => Json(run).into_response(),
        Err(error) => (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    }
}

#[cfg(test)]
mod tests;
