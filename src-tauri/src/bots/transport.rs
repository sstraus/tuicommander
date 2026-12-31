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
    let owner = Arc::clone(state);
    let bot = blocking(move || {
        let bot = create_at(&path(), input.for_new_bot(), now())?;
        runtime::report_setup(&owner, &path(), &bot);
        Ok(bot)
    })
    .await?;
    crate::boss_attention::changed(state);
    Ok(bot)
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_contract(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    request: contracts::editor::Request,
) -> Result<serde_json::Value, BotError> {
    contract_action(state.inner(), request).await
}
async fn contract_action(
    state: &std::sync::Arc<crate::AppState>,
    request: contracts::editor::Request,
) -> Result<serde_json::Value, BotError> {
    let saving = matches!(&request, contracts::editor::Request::Save { .. });
    let owner = Arc::clone(state);
    let (result, saved) = blocking(move || {
        let result =
            contracts::editor::action(&path(), &crate::config::config_dir(), request, now())?;
        if !saving {
            return Ok((result, None));
        }
        let bot: Bot = serde_json::from_value(result.clone()).map_err(store_error)?;
        runtime::report_setup(&owner, &path(), &bot);
        Ok((result, Some(bot.id)))
    })
    .await?;
    if let Some(id) = saved {
        crate::boss_attention::changed(state);
        runtime::BotRuntime::follow_program(state, id);
    }
    Ok(result)
}
pub(crate) async fn http_contract(
    State(state): State<Arc<AppState>>,
    Json(request): Json<contracts::editor::Request>,
) -> Response {
    response(contract_action(&state, request).await)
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
    let owner = Arc::clone(state);
    let bot = blocking(move || {
        let bot = update_at(&path(), &id, input, now())?;
        runtime::report_setup(&owner, &path(), &bot);
        Ok(bot)
    })
    .await?;
    crate::boss_attention::changed(state);
    runtime::BotRuntime::follow_program(state, bot.id.clone());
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
                BotError::Store { .. } | BotError::Program { .. } => {
                    StatusCode::INTERNAL_SERVER_ERROR
                }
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
    steer_turn_id: Option<crate::acp::AcpTurnId>,
    idempotency_key: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReadThrough {
    through: i64,
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_history(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
    from: Option<i64>,
) -> Result<history::History, BotError> {
    history_view(state.inner(), id, from).await
}
async fn history_view(
    state: &Arc<AppState>,
    id: String,
    from: Option<i64>,
) -> Result<history::History, BotError> {
    let owner = Arc::clone(state);
    blocking(move || history::view(&owner, &path(), &id, from)).await
}
/// Look for the program of the bot again, after the user installed it. It starts nothing.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_check_setup(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
) -> Result<(), BotError> {
    check_setup(state.inner(), id).await
}
async fn check_setup(state: &Arc<AppState>, id: String) -> Result<(), BotError> {
    let owner = Arc::clone(state);
    blocking(move || runtime::record_setup(&owner, &path(), &get_at(&path(), &id)?)).await?;
    crate::boss_attention::changed(state);
    Ok(())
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
    runtime::BotRuntime::session(&state, id).await
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_submit(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
    text: String,
    steer_turn_id: Option<crate::acp::AcpTurnId>,
    idempotency_key: Option<String>,
) -> Result<crate::acp::AcpTurnId, BotError> {
    user_submit(&state, id, text, steer_turn_id, idempotency_key).await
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
pub(crate) async fn bot_fork(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
) -> Result<fork::ForkView, BotError> {
    runtime::BotRuntime::fork(&state, id).await
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_fork_history(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
    from: usize,
) -> Result<Option<fork::ForkView>, BotError> {
    Ok(runtime::BotRuntime::fork_view(&state, &id, from))
}
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn bot_fork_close(
    state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    id: String,
) -> Result<(), BotError> {
    runtime::BotRuntime::close_fork(&state, id).await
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

#[derive(Deserialize)]
pub(crate) struct HistoryQuery {
    from: Option<i64>,
}
pub(crate) async fn http_history(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> Response {
    response(history_view(&state, id, query.from).await)
}
pub(crate) async fn http_check_setup(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = owner(caller) {
        return r;
    }
    response(check_setup(&state, id).await)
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
    response(runtime::detached(async move { runtime::BotRuntime::session(&state, id).await }).await)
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
    response(
        runtime::detached(async move {
            user_submit(
                &state,
                id,
                body.text,
                body.steer_turn_id,
                body.idempotency_key,
            )
            .await
        })
        .await,
    )
}
async fn user_submit(
    state: &Arc<crate::AppState>,
    id: String,
    text: String,
    steer_turn_id: Option<crate::acp::AcpTurnId>,
    idempotency_key: Option<String>,
) -> Result<crate::acp::AcpTurnId, BotError> {
    // The key marks a message of the user, see `refused_messages`.
    let idempotency_key = idempotency_key.or_else(|| Some(uuid::Uuid::new_v4().to_string()));
    let (live, turn) =
        runtime::BotRuntime::submit_request(state, id, text, steer_turn_id, idempotency_key)
            .await?;
    if let Some(peer) = state
        .acp
        .conversation_peer(live.connection_id, &live.session_id.into())
    {
        crate::progress::answer_from_user(state, &peer);
    }
    Ok(turn)
}
pub(crate) async fn http_fork(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = owner(caller) {
        return r;
    }
    response(runtime::detached(async move { runtime::BotRuntime::fork(&state, id).await }).await)
}
#[derive(Deserialize)]
pub(crate) struct ForkQuery {
    from: usize,
}
pub(crate) async fn http_fork_history(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<ForkQuery>,
) -> Response {
    if let Some(r) = owner(caller) {
        return r;
    }
    response(Ok(runtime::BotRuntime::fork_view(&state, &id, query.from)))
}
pub(crate) async fn http_fork_close(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = owner(caller) {
        return r;
    }
    response(
        runtime::detached(async move { runtime::BotRuntime::close_fork(&state, id).await }).await,
    )
}
pub(crate) async fn http_rotate(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = owner(caller) {
        return r;
    }
    response(runtime::detached(async move { runtime::BotRuntime::rotate(&state, id).await }).await)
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
    response(
        runtime::detached(async move { runtime::BotRuntime::pause(&state, id, body.paused).await })
            .await,
    )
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
    response(
        runtime::detached(
            async move { runtime::BotRuntime::delete(&state, id, body.confirmed).await },
        )
        .await,
    )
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
    let changed = !matches!(&input, work::Command::Get { .. });
    let owner = Arc::clone(state);
    let request = blocking(move || {
        let request = work::execute_at(&path(), input)?;
        handoffs::project_receipt(&connect(&path())?, &owner, request)
    })
    .await?;
    if changed {
        crate::boss_attention::changed(state);
    }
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
pub(crate) async fn bot_model_settings(
    state: tauri::State<'_, Arc<AppState>>,
    input: model_settings::Command,
) -> Result<model_settings::View, BotError> {
    let state = state.inner().clone();
    runtime::detached(async move { model_settings::execute(&state, input).await }).await
}
pub(crate) async fn http_model_settings(
    caller: CallerAuthority,
    State(state): State<Arc<AppState>>,
    Json(input): Json<model_settings::Command>,
) -> Response {
    if let Some(response) = owner(caller) {
        return response;
    }
    response(runtime::detached(async move { model_settings::execute(&state, input).await }).await)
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
    response(runtime::detached(async move { handoffs::execute(&state, input).await }).await)
}
