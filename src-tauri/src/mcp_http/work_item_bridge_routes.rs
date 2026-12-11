use super::guards::CallerAuthority;
use crate::{
    AppState,
    work_items::provider_bridge::{self, BridgeInput},
};
use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use std::sync::Arc;

pub(super) async fn bridge(
    State(state): State<Arc<AppState>>,
    caller: CallerAuthority,
    Json(input): Json<BridgeInput>,
) -> Response {
    if let Err(response) = caller.require_owner() {
        return response.into_response();
    }
    super::json_result(provider_bridge::execute(&state, input))
}
