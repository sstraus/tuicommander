//! IPC commands and their HTTP twins. Same request and reply shapes.

use axum::{Json, response::Response};
use serde::Serialize;

use super::{NewEvent, TimelineEvent, TimelineQuery};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TimelineList {
    pub events: Vec<TimelineEvent>,
    pub pending_errors: u32,
}

fn db_path() -> std::path::PathBuf {
    crate::db::path(crate::db::TUIC_DB)
}

async fn list_now(query: TimelineQuery) -> Result<TimelineList, String> {
    tokio::task::spawn_blocking(move || {
        let path = db_path();
        let events = if query.badge_only {
            Vec::new()
        } else {
            super::list(&path, &query)?
        };
        Ok(TimelineList {
            events,
            pending_errors: super::pending_errors(&path)?,
        })
    })
    .await
    .map_err(|e| format!("timeline task: {e}"))?
}

async fn record_now(event: NewEvent) -> Result<i64, String> {
    tokio::task::spawn_blocking(move || {
        super::record(&db_path(), &event, crate::db::retention::now_ms())
    })
    .await
    .map_err(|e| format!("timeline task: {e}"))?
}

/// The bell timeline, newest first: `{events}`.
#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn timeline_list(query: Option<TimelineQuery>) -> Result<TimelineList, String> {
    list_now(query.unwrap_or_default()).await
}

/// Records a history row a client observed (PR events, plugin messages).
#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn timeline_record(event: NewEvent) -> Result<i64, String> {
    record_now(event).await
}

/// HTTP twin of [`timeline_list`].
pub(crate) async fn endpoint_list(Json(query): Json<TimelineQuery>) -> Response {
    crate::mcp_http::json_result(list_now(query).await)
}

/// HTTP twin of [`timeline_record`].
pub(crate) async fn endpoint_record(Json(event): Json<NewEvent>) -> Response {
    crate::mcp_http::json_result(record_now(event).await)
}

/// Clear one error badge without removing its timeline history.
#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn timeline_acknowledge(id: i64) -> Result<(), String> {
    tokio::task::spawn_blocking(move || super::acknowledge(&db_path(), id))
        .await
        .map_err(|error| error.to_string())?
}

#[derive(serde::Deserialize)]
pub(crate) struct AcknowledgeInput {
    id: i64,
}

pub(crate) async fn endpoint_acknowledge(Json(input): Json<AcknowledgeInput>) -> Response {
    crate::mcp_http::json_result(timeline_acknowledge(input.id).await)
}
