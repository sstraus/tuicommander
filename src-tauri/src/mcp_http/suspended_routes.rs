//! One IPC/HTTP entry point for durable tabs and verified resume commands.
use super::guards::CallerAuthority;
use crate::{AppState, suspended_sessions};
use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use std::sync::Arc;

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn suspended_session_action(
    state: tauri::State<'_, Arc<AppState>>,
    request: serde_json::Value,
) -> Result<serde_json::Value, String> {
    dispatch(state.inner().clone(), request).await
}

pub(crate) async fn dispatch(
    state: Arc<AppState>,
    request: serde_json::Value,
) -> Result<serde_json::Value, String> {
    tokio::task::spawn_blocking(move || action(&state, &request))
        .await
        .map_err(|e| e.to_string())?
}

fn action(state: &Arc<AppState>, request: &serde_json::Value) -> Result<serde_json::Value, String> {
    match request["action"].as_str().unwrap_or_default() {
        "list" => {
            serde_json::to_value(suspended_sessions::list_ended(state)?).map_err(|e| e.to_string())
        }
        "resolve_resume" => {
            let input =
                serde_json::from_value::<crate::session_resume::ResumeRequest>(request.clone())
                    .map_err(|e| e.to_string())?;
            let parent =
                crate::pty::recorded_pty_parent(state, input.tuic_session.as_deref(), None);
            let resolution = crate::session_resume::resolve(&input.with_parent(state, parent));
            #[cfg(windows)]
            let resolution = {
                let shell = crate::pty::resolve_shell(crate::config::load_app_config().shell);
                crate::session_resume::ResumeResolution {
                    cmd: resolution
                        .cmd
                        .map(|cmd| crate::session_resume::for_shell(&shell, cmd)),
                    ..resolution
                }
            };
            serde_json::to_value(resolution).map_err(|e| e.to_string())
        }
        "suspend" => {
            let session_id = request["sessionId"]
                .as_str()
                .ok_or("sessionId is required")?;
            suspended_sessions::suspend(state, session_id, &request["metadata"])?;
            Ok(serde_json::json!({"ok": true}))
        }
        "sync" => {
            let session_id = request["sessionId"]
                .as_str()
                .ok_or("sessionId is required")?;
            if state.session_maps.sessions.contains_key(session_id) {
                state
                    .suspend_metadata
                    .insert(session_id.into(), request["metadata"].clone());
            }
            Ok(serde_json::json!({"ok": true}))
        }
        "forget" => {
            let identity = request["tuicSession"]
                .as_str()
                .ok_or("tuicSession is required")?;
            forget(state, identity)?;
            Ok(serde_json::json!({"ok": true}))
        }
        "resume" => {
            let identity = request["tuicSession"]
                .as_str()
                .ok_or("tuicSession is required")?;
            let session_id = crate::session_wake::resume_for_user(state, identity)?;
            Ok(serde_json::json!({"ok": true, "session_id": session_id}))
        }
        _ => Err("Unknown suspended session action".into()),
    }
}

/// End a suspended session for good. Returns false when no suspended session had
/// this identity, for example because a resume won the lock.
pub(super) fn forget(state: &Arc<AppState>, identity: &str) -> Result<bool, String> {
    use crate::launch_service::session::{SUSPENDED_CLOSED, emit_session_closed};
    // Serialized with resume, so a record ends once: here or in its new PTY.
    let _guard = state.suspend_lock.lock();
    let ended = suspended_sessions::list_ended(state)?.remove(identity);
    // Without a match the record can belong to a resume that is not proven yet.
    if let Some(record) = &ended {
        suspended_sessions::remove(identity)?;
        state.hibernated_peers.remove(identity);
        crate::pty::publish_suspended_session_end(state, record);
        emit_session_closed(
            state,
            identity,
            SUSPENDED_CLOSED,
            record.agent_type.as_deref(),
        );
    }
    if state.live_pty_for_peer(identity).is_none() {
        super::retire_peer(state, identity, false);
    }
    Ok(ended.is_some())
}

pub(super) async fn action_http(
    State(state): State<Arc<AppState>>,
    caller: CallerAuthority,
    Json(request): Json<serde_json::Value>,
) -> Response {
    if let Err(response) = caller.require_owner() {
        return response.into_response();
    }
    match dispatch(state, request).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => (
            axum::http::StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": error})),
        )
            .into_response(),
    }
}

/// IPC and HTTP share the same durable wake transition.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn resume_session(
    state: tauri::State<'_, Arc<AppState>>,
    tuic_session: String,
) -> Result<serde_json::Value, String> {
    dispatch(
        state.inner().clone(),
        serde_json::json!({"action": "resume", "tuicSession": tuic_session}),
    )
    .await
}

pub(super) async fn resume_http(
    State(state): State<Arc<AppState>>,
    caller: CallerAuthority,
    Json(request): Json<serde_json::Value>,
) -> Response {
    action_http(
        State(state),
        caller,
        Json(serde_json::json!({"action": "resume", "tuicSession": request["tuicSession"]})),
    )
    .await
}
