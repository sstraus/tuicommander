use super::{guards::CallerAuthority, json_result};
use crate::{AppState, custom_mods};
use axum::{
    Json,
    extract::{Query, State},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::sync::Arc;

pub(super) async fn list(caller: CallerAuthority, State(state): State<Arc<AppState>>) -> Response {
    if let Err(resp) = caller.require_owner() {
        return resp.into_response();
    }
    json_result(custom_mods::list(&state).await)
}

#[derive(Deserialize)]
pub(super) struct Version {
    id: String,
    sha256: String,
}

pub(super) async fn source(caller: CallerAuthority, Query(v): Query<Version>) -> Response {
    if let Err(resp) = caller.require_owner() {
        return resp.into_response();
    }
    json_result(custom_mods::source(v.id, v.sha256).await)
}

pub(super) async fn review(caller: CallerAuthority, Query(v): Query<Version>) -> Response {
    if let Err(resp) = caller.require_owner() {
        return resp.into_response();
    }
    json_result(custom_mods::review(v.id, v.sha256).await)
}

#[derive(Deserialize)]
pub(super) struct Toggle {
    id: String,
    enabled: bool,
}

pub(super) async fn set_enabled(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Json(v): Json<Toggle>,
) -> Response {
    if let Err(resp) = caller.require_owner() {
        return resp.into_response();
    }
    json_result(custom_mods::set_enabled(state, v.id, v.enabled).await)
}
