//! HTTP face of Discussion; same operations and shapes as the Tauri commands.
//! Questions and answers are journal entries: listing, reading and deleting
//! them go through the Progress routes.

use super::guards::CallerAuthority;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use crate::AppState;
use crate::discussion::service;

#[derive(Deserialize)]
pub(super) struct QuestionBody {
    question: String,
}

/// Refusals (no binding, empty question, limit reached, nothing to cancel) are
/// shown to the user as plain messages.
fn shown_to_user(_: &str) -> bool {
    true
}

pub(super) async fn ask(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<String>,
    Json(body): Json<QuestionBody>,
) -> Response {
    if let Err(denied) = caller.require_owner() {
        return denied.into_response();
    }
    super::user_error_result(
        service::ask(state, session_id, body.question).await,
        shown_to_user,
    )
}

pub(super) async fn get(caller: CallerAuthority, Path(entry_id): Path<i64>) -> Response {
    if let Err(denied) = caller.require_owner() {
        return denied.into_response();
    }
    super::user_error_result(service::get(entry_id).await, shown_to_user)
}

pub(super) async fn follow_up(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(entry_id): Path<i64>,
    Json(body): Json<QuestionBody>,
) -> Response {
    if let Err(denied) = caller.require_owner() {
        return denied.into_response();
    }
    super::user_error_result(
        service::follow_up(state, entry_id, body.question).await,
        shown_to_user,
    )
}

pub(super) async fn cancel(caller: CallerAuthority, Path(entry_id): Path<i64>) -> Response {
    if let Err(denied) = caller.require_owner() {
        return denied.into_response();
    }
    super::user_error_result(service::cancel(entry_id).await, shown_to_user)
}
