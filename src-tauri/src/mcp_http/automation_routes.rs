//! Thin automation adapter shared by desktop and headless HTTP routers.
use super::*;

#[derive(serde::Deserialize)]
pub(super) struct AutomationRequest {
    input: serde_json::Value,
}

pub(super) async fn post_action(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AutomationRequest>,
) -> Response {
    if let Some(error) = super::mcp_input_contract::validate("automations", &request.input) {
        return (StatusCode::BAD_REQUEST, Json(error)).into_response();
    }
    use crate::automations::api::{Caller, execute_decoded};
    // Help is a catalogue action; preserve the HTTP adapter's existing error.
    if request.input["action"] == "help" {
        return json_result(crate::automations::api::execute(request.input, state).await);
    }
    match super::mcp_input_contract::decode_automation(request.input) {
        Ok(action) => json_result(execute_decoded(action, state, Caller::Client).await),
        Err(error) => (StatusCode::BAD_REQUEST, Json(error)).into_response(),
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "desktop"))]
mod critic_tests;
