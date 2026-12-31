//! Saved keys over HTTP: the read-only list and the request to show the private
//! window on the desktop. No route takes or returns a value or a change.
use super::guards::CallerAuthority;
use crate::state::AppState;
use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

pub(super) async fn keys(State(state): State<Arc<AppState>>, caller: CallerAuthority) -> Response {
    if let Err(response) = caller.require_owner() {
        return response.into_response();
    }
    crate::secrets::forms::private_response(
        Json(crate::secrets::vault_window::overview(&state)).into_response(),
    )
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OpenRequest {
    add: bool,
}

pub(super) async fn open(
    State(state): State<Arc<AppState>>,
    caller: CallerAuthority,
    Json(request): Json<OpenRequest>,
) -> Response {
    if let Err(response) = caller.require_owner() {
        return response.into_response();
    }
    crate::secrets::forms::private_response(super::json_result(
        crate::secrets::vault_window::open(&state, request.add).await,
    ))
}
