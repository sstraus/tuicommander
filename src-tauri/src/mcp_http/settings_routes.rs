//! HTTP retains the existing local-or-authenticated Settings access policy.
use super::guards::CallerAuthority;
use crate::{
    AppState,
    settings::{api, policy::Caller},
};
use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use std::sync::Arc;

pub(super) async fn settings_action(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Json(request): Json<serde_json::Value>,
) -> Response {
    if let Err(response) = caller.require_owner() {
        return response.into_response();
    }
    // A browser may replay its proposal on another TCP connection from the same client.
    Json(
        api::execute(
            &state,
            request,
            Caller::http(format!("http:{}", caller.addr().ip())),
        )
        .await,
    )
    .into_response()
}
