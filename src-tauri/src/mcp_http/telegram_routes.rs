use super::guards::CallerAuthority;
use crate::{state::AppState, telegram::settings};
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use std::sync::Arc;

pub(super) async fn get(caller: CallerAuthority, State(state): State<Arc<AppState>>) -> Response {
    if let Err(response) = caller.require_owner() {
        return response.into_response();
    }
    match settings::read(&state) {
        Ok(value) => Json(value).into_response(),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":error.to_string()})),
        )
            .into_response(),
    }
}
#[derive(serde::Deserialize)]
pub(super) struct Request {
    change: settings::Change,
}
pub(super) async fn put(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Json(request): Json<Request>,
) -> Response {
    if let Err(response) = caller.require_owner() {
        return response.into_response();
    }
    match settings::change(&state, request.change).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":error.to_string()})),
        )
            .into_response(),
    }
}
