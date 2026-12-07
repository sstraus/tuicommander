//! HTTP mirrors of the `browser::tauri_commands` commands plus the per-tab
//! frame WebSocket. Bodies use the IPC argument names (camelCase) and answer
//! what the IPC twin resolves to (`{tabId}` for open, `null` otherwise).
//!
//! Desktop-only: `crate::browser` is gated on the `desktop` feature. The routes
//! sit behind the same request boundary as every other route.
use super::{err_500, json_result};
use crate::AppState;
use crate::browser::service::{self, NavigateTarget};
use axum::Json;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OpenBody {
    url: String,
    repo_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ResizeBody {
    width: u32,
    height: u32,
    dpr: f64,
}

#[derive(Deserialize)]
pub(super) struct InputBody {
    input: serde_json::Value,
}

#[derive(Deserialize)]
pub(super) struct DrawnBody {
    seq: u32,
}

pub(super) async fn open(
    State(state): State<Arc<AppState>>,
    Json(body): Json<OpenBody>,
) -> Response {
    json_result(service::open(&state, &body.url, body.repo_path.as_deref()).await)
}

pub(super) async fn chrome_download(State(state): State<Arc<AppState>>) -> Response {
    json_result(service::start_chrome_download(&state))
}

pub(super) async fn close(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match service::parse_id(&id) {
        Ok(id) => json_result(service::close(&state, id).await),
        Err(error) => err_500(&error),
    }
}

pub(super) async fn resize(Path(id): Path<String>, Json(body): Json<ResizeBody>) -> Response {
    match service::parse_id(&id) {
        Ok(id) => json_result(service::resize(id, body.width, body.height, body.dpr)),
        Err(error) => err_500(&error),
    }
}

pub(super) async fn input(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<InputBody>,
) -> Response {
    match service::parse_id(&id) {
        Ok(id) => json_result(service::input(&state, id, body.input).await),
        Err(error) => err_500(&error),
    }
}

#[derive(Deserialize)]
pub(super) struct DesignBody {
    command: serde_json::Value,
}

pub(super) async fn design(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<DesignBody>,
) -> Response {
    match service::parse_id(&id) {
        Ok(id) => {
            json_result(crate::design_mode::embedded::command(&state, id, body.command).await)
        }
        Err(error) => err_500(&error),
    }
}

pub(super) async fn drawn(Path(id): Path<String>, Json(body): Json<DrawnBody>) -> Response {
    match service::parse_id(&id) {
        Ok(id) => json_result(service::drawn(id, body.seq)),
        Err(error) => err_500(&error),
    }
}

pub(super) async fn navigate(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<NavigateTarget>,
) -> Response {
    match service::parse_id(&id) {
        Ok(id) => json_result(service::navigate(&state, id, body).await),
        Err(error) => err_500(&error),
    }
}

#[derive(Deserialize)]
pub(super) struct ChooserBody {
    id: String,
    paths: Option<Vec<String>>,
}

pub(super) async fn file_chooser_reply(
    Path(id): Path<String>,
    Json(body): Json<ChooserBody>,
) -> Response {
    match service::parse_id(&id) {
        Ok(id) => json_result(service::file_chooser_reply(id, &body.id, body.paths).await),
        Err(error) => err_500(&error),
    }
}

pub(super) async fn unsubscribe(Path(id): Path<String>) -> Response {
    match service::parse_id(&id) {
        Ok(id) => json_result(service::unsubscribe(id)),
        Err(error) => err_500(&error),
    }
}

pub(super) async fn stream(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let id = match service::parse_id(&id) {
        Ok(id) => id,
        Err(error) => return err_500(&error),
    };
    match service::subscribe(id) {
        Ok(subscription) => ws.on_upgrade(move |socket| async move {
            // Dropping the subscription at the end stops the screencast.
            let mut subscription = subscription;
            let handler: Handler = Box::new(move |message| {
                let state = state.clone();
                Box::pin(async move {
                    let _ = apply(&state, id, message).await;
                })
            });
            pump(socket, &mut subscription.frames, handler).await;
        }),
        Err(error) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": error })),
        )
            .into_response(),
    }
}

/// Client messages (text JSON): `{"type":"drawn","seq":n}`,
/// `{"type":"resize","width":w,"height":h,"dpr":d}`, `{"type":"input","input":{...}}`.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(crate) enum ClientMessage {
    Drawn { seq: u32 },
    Resize { width: u32, height: u32, dpr: f64 },
    Input { input: serde_json::Value },
}

pub(crate) async fn apply(
    state: &Arc<AppState>,
    id: u64,
    message: ClientMessage,
) -> Result<(), String> {
    match message {
        ClientMessage::Drawn { seq } => service::drawn(id, seq),
        ClientMessage::Resize { width, height, dpr } => service::resize(id, width, height, dpr),
        ClientMessage::Input { input } => service::input(state, id, input).await,
    }
}

/// One binary message per frame out; text messages in.
type Handler = Box<dyn Fn(ClientMessage) -> futures_util::future::BoxFuture<'static, ()> + Send>;

pub(super) async fn pump(
    mut socket: WebSocket,
    frames: &mut tokio::sync::mpsc::UnboundedReceiver<crate::browser::screencast::Frame>,
    on_message: Handler,
) {
    loop {
        tokio::select! {
            frame = frames.recv() => {
                let Some(frame) = frame else { break };
                if socket.send(Message::Binary(frame.encode().into())).await.is_err() {
                    break;
                }
            }
            message = socket.recv() => match message {
                Some(Ok(Message::Text(text))) => {
                    if let Ok(parsed) = serde_json::from_str::<ClientMessage>(&text) {
                        on_message(parsed).await;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
        }
    }
}

#[cfg(test)]
#[path = "browser_routes_tests.rs"]
mod tests;
