//! IPC commands and their HTTP twins. Same request and reply shapes.

use axum::{Json, response::Response};
use serde::Serialize;

use super::{NewEvent, TimelineEvent, TimelineQuery};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TimelineList {
    pub events: Vec<TimelineEvent>,
}

fn db_path() -> std::path::PathBuf {
    crate::db::path(crate::db::TUIC_DB)
}

async fn list_now(query: TimelineQuery) -> Result<TimelineList, String> {
    tokio::task::spawn_blocking(move || {
        super::list(&db_path(), &query).map(|events| TimelineList { events })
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
