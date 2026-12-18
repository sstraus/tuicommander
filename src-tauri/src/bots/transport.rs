//! IPC and HTTP share command functions and serialized result types.
use super::*;
use axum::{
    Json,
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
};
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, BotError> + Send + 'static,
) -> Result<T, BotError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(store_error)?
}
fn path() -> std::path::PathBuf {
    crate::db::path(crate::db::TUIC_DB)
}
fn now() -> i64 {
    crate::db::retention::now_ms()
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn create_bot(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    input: BotInput,
) -> Result<Bot, BotError> {
    create_action(state.inner(), input).await
}
async fn create_action(
    state: &std::sync::Arc<crate::AppState>,
    input: BotInput,
) -> Result<Bot, BotError> {
    let bot = blocking(move || create_at(&path(), input, now())).await?;
    crate::boss_attention::changed(state);
    Ok(bot)
}
/// A per-role notes folder under the TUIC config directory, so bots do not
/// scatter ad-hoc folders in the home root. Only a suggestion for a new bot.
fn notes_folder_suggestion(bot_type: BotType) -> String {
    crate::config::config_dir()
        .join("bots")
        .join(bot_type.as_str())
        .to_string_lossy()
        .into_owned()
}
#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) fn suggest_bot_notes_folder(bot_type: BotType) -> String {
    notes_folder_suggestion(bot_type)
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NotesFolderQuery {
    bot_type: BotType,
}
pub(crate) async fn http_notes_folder(Query(query): Query<NotesFolderQuery>) -> Response {
    Json(notes_folder_suggestion(query.bot_type)).into_response()
}
#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn get_bot(id: String) -> Result<Bot, BotError> {
    blocking(move || get_at(&path(), &id)).await
}
#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn list_bots(include_deleted: Option<bool>) -> Result<Vec<Bot>, BotError> {
    blocking(move || list_at(&path(), include_deleted.unwrap_or(false))).await
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn update_bot(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
    input: BotInput,
) -> Result<Bot, BotError> {
    update_action(state.inner(), id, input).await
}
async fn update_action(
    state: &std::sync::Arc<crate::AppState>,
    id: String,
    input: BotInput,
) -> Result<Bot, BotError> {
    let bot = blocking(move || update_at(&path(), &id, input, now())).await?;
    crate::boss_attention::changed(state);
    Ok(bot)
}
fn response<T: Serialize>(result: Result<T, BotError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => {
            let status = match &error {
                BotError::TypeExists { .. } => StatusCode::CONFLICT,
                BotError::NotFound => StatusCode::NOT_FOUND,
                BotError::InvalidInput { .. } => StatusCode::UNPROCESSABLE_ENTITY,
                BotError::Store { .. } => StatusCode::INTERNAL_SERVER_ERROR,
            };
            (status, Json(error)).into_response()
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListQuery {
    include_deleted: Option<bool>,
}
pub(crate) async fn http_create(
    State(state): State<Arc<AppState>>,
    Json(input): Json<BotInput>,
) -> Response {
    response(create_action(&state, input).await)
}
pub(crate) async fn http_get(Path(id): Path<String>) -> Response {
    response(get_bot(id).await)
}
pub(crate) async fn http_list(Query(query): Query<ListQuery>) -> Response {
    response(list_bots(query.include_deleted).await)
}
pub(crate) async fn http_update(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(input): Json<BotInput>,
) -> Response {
    response(update_action(&state, id, input).await)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Confirm {
    confirmed: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pause {
    paused: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Work {
    text: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReadThrough {
    through: i64,
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn bot_history(id: String) -> Result<history::History, BotError> {
    blocking(move || history::history_at(&path(), &id)).await
}
#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn bot_mark_read(id: String, through: i64) -> Result<(), BotError> {
    blocking(move || history::mark_read_at(&path(), &id, through)).await
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_session(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
) -> Result<runtime::Live, BotError> {
    runtime::BotRuntime::ensure(&state, id).await
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_submit(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
    text: String,
) -> Result<crate::acp::AcpTurnId, BotError> {
    runtime::BotRuntime::submit(&state, id, text).await
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_rotate(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
) -> Result<runtime::Live, BotError> {
    runtime::BotRuntime::rotate(&state, id).await
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_pause(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
    paused: bool,
) -> Result<Bot, BotError> {
    runtime::BotRuntime::pause(&state, id, paused).await
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_stop_children(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
) -> Result<Vec<String>, BotError> {
    runtime::BotRuntime::stop_children(&state, &id).await
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn delete_bot(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
    confirmed: bool,
) -> Result<Bot, BotError> {
    runtime::BotRuntime::delete(&state, id, confirmed).await
}

pub(crate) async fn http_history(Path(id): Path<String>) -> Response {
    response(bot_history(id).await)
}
pub(crate) async fn http_mark_read(
    Path(id): Path<String>,
    Json(body): Json<ReadThrough>,
) -> Response {
    response(bot_mark_read(id, body.through).await)
}
use crate::AppState;
use crate::mcp_http::guards::CallerAuthority;
use axum::extract::State;
use std::sync::Arc;
fn owner(caller: CallerAuthority) -> Option<Response> {
    if caller.is_owner() {
        None
    } else {
        Some((StatusCode::FORBIDDEN,Json(serde_json::json!({"error":"This endpoint requires loopback access or authentication"}))).into_response())
    }
}
pub(crate) async fn http_session(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = owner(caller) {
        return r;
    }
    response(runtime::BotRuntime::ensure(&state, id).await)
}
pub(crate) async fn http_submit(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Work>,
) -> Response {
    if let Some(r) = owner(caller) {
        return r;
    }
    response(runtime::BotRuntime::submit(&state, id, body.text).await)
}
pub(crate) async fn http_rotate(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = owner(caller) {
        return r;
    }
    response(runtime::BotRuntime::rotate(&state, id).await)
}
pub(crate) async fn http_pause(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Pause>,
) -> Response {
    if let Some(r) = owner(caller) {
        return r;
    }
    response(runtime::BotRuntime::pause(&state, id, body.paused).await)
}
pub(crate) async fn http_stop_children(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = owner(caller) {
        return r;
    }
    response(runtime::BotRuntime::stop_children(&state, &id).await)
}
pub(crate) async fn http_delete(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Confirm>,
) -> Response {
    response(runtime::BotRuntime::delete(&state, id, body.confirmed).await)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_request(
    state: tauri::State<'_, Arc<AppState>>,
    input: work::Command,
) -> Result<work::Request, BotError> {
    request_action(state.inner(), input).await
}
async fn request_action(
    state: &Arc<AppState>,
    input: work::Command,
) -> Result<work::Request, BotError> {
    let request = blocking(move || work::execute_at(&path(), input)).await?;
    crate::boss_attention::changed(state);
    Ok(request)
}
pub(crate) async fn http_request(
    State(state): State<Arc<AppState>>,
    Json(input): Json<work::Command>,
) -> Response {
    response(request_action(&state, input).await)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_question(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    input: questions::Command,
) -> Result<questions::Question, BotError> {
    question_action(state.inner().clone(), input).await
}
async fn question_action(
    state: std::sync::Arc<crate::AppState>,
    input: questions::Command,
) -> Result<questions::Question, BotError> {
    blocking(move || match input {
        questions::Command::Get { id } => questions::get_at(&path(), &id),
        questions::Command::Answer { id, answer } => questions::answer(&state, &id, &answer),
    })
    .await
}
pub(crate) async fn http_question(
    State(state): State<std::sync::Arc<crate::AppState>>,
    Json(input): Json<questions::Command>,
) -> Response {
    response(question_action(state, input).await)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_workspace(
    state: tauri::State<'_, Arc<AppState>>,
    id: String,
) -> Result<workspace::Workspace, BotError> {
    workspace_action(state.inner().clone(), id).await
}
async fn workspace_action(
    state: Arc<AppState>,
    id: String,
) -> Result<workspace::Workspace, BotError> {
    blocking(move || workspace::project(&state, get_at(&path(), &id)?)).await
}
pub(crate) async fn http_workspace(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    response(workspace_action(state, id).await)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_cutover(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
    repositories: Vec<String>,
) -> Result<Bot, BotError> {
    cutover_action(state.inner().clone(), id, repositories).await
}
async fn cutover_action(
    state: std::sync::Arc<crate::AppState>,
    id: String,
    repositories: Vec<String>,
) -> Result<Bot, BotError> {
    blocking(move || coordination::cutover(&state, &id, repositories)).await
}
#[derive(Deserialize)]
pub(crate) struct CutoverInput {
    repositories: Vec<String>,
}
pub(crate) async fn http_cutover(
    caller: CallerAuthority,
    State(state): State<std::sync::Arc<crate::AppState>>,
    Path(id): Path<String>,
    Json(input): Json<CutoverInput>,
) -> Response {
    if let Some(response) = owner(caller) {
        return response;
    }
    response(cutover_action(state, id, input.repositories).await)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_hand(
    state: tauri::State<'_, Arc<AppState>>,
    input: handoffs::Command,
) -> Result<serde_json::Value, BotError> {
    handoffs::execute(state.inner(), input).await
}
pub(crate) async fn http_hand(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Json(input): Json<handoffs::Command>,
) -> Response {
    if let Some(response) = owner(caller) {
        return response;
    }
    response(handoffs::execute(&state, input).await)
}
