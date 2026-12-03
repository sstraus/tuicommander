//! IPC twins of `mcp_http/browser_routes.rs`. Same argument names (camelCase
//! on the wire), same results.
use super::service::{self, NavigateTarget, OpenResult};
use crate::AppState;
use std::sync::Arc;
use tauri::ipc::{Channel, InvokeResponseBody};

#[tauri::command]
pub(crate) async fn browser_open(
    state: tauri::State<'_, Arc<AppState>>,
    url: String,
    repo_path: Option<String>,
) -> Result<OpenResult, String> {
    service::open(state.inner(), &url, repo_path.as_deref()).await
}

/// Consented Chrome for Testing download; progress is a `browser-tab` event, tab 0.
#[tauri::command]
pub(crate) fn browser_chrome_download(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), String> {
    service::start_chrome_download(state.inner())
}

#[tauri::command]
pub(crate) async fn browser_close(
    state: tauri::State<'_, Arc<AppState>>,
    tab_id: String,
) -> Result<(), String> {
    service::close(state.inner(), service::parse_id(&tab_id)?).await
}

#[tauri::command]
pub(crate) fn browser_resize(
    tab_id: String,
    width: u32,
    height: u32,
    dpr: f64,
) -> Result<(), String> {
    service::resize(service::parse_id(&tab_id)?, width, height, dpr)
}

#[tauri::command]
pub(crate) async fn browser_input(
    state: tauri::State<'_, Arc<AppState>>,
    tab_id: String,
    input: serde_json::Value,
) -> Result<(), String> {
    service::input(state.inner(), service::parse_id(&tab_id)?, input).await
}

/// Design Mode picks on the tab: `{op: state|arm|comment|remove|agents|send, ...}`.
#[tauri::command]
pub(crate) async fn browser_design(
    state: tauri::State<'_, Arc<AppState>>,
    tab_id: String,
    command: serde_json::Value,
) -> Result<serde_json::Value, String> {
    crate::design_mode::embedded::command(state.inner(), service::parse_id(&tab_id)?, command).await
}

#[tauri::command]
pub(crate) fn browser_drawn(tab_id: String, seq: u32) -> Result<(), String> {
    service::drawn(service::parse_id(&tab_id)?, seq)
}

#[tauri::command]
pub(crate) async fn browser_navigate(
    state: tauri::State<'_, Arc<AppState>>,
    tab_id: String,
    url: Option<String>,
    action: Option<String>,
) -> Result<(), String> {
    let target = NavigateTarget { url, action };
    service::navigate(state.inner(), service::parse_id(&tab_id)?, target).await
}

/// Desktop frame stream: one raw binary message per frame (header + JPEG).
/// Browser clients use `WS /browser/{tabId}/stream` instead.
#[tauri::command]
pub(crate) async fn browser_stream(
    tab_id: String,
    on_frame: Channel<InvokeResponseBody>,
) -> Result<(), String> {
    let mut subscription = service::subscribe(service::parse_id(&tab_id)?)?;
    tauri::async_runtime::spawn(async move {
        while let Some(frame) = subscription.frames.recv().await {
            if on_frame
                .send(InvokeResponseBody::Raw(frame.encode()))
                .is_err()
            {
                break;
            }
        }
    });
    Ok(())
}

/// Ends the desktop stream of a tab (a `Channel` has no close event).
#[tauri::command]
pub(crate) fn browser_unsubscribe(tab_id: String) -> Result<(), String> {
    service::unsubscribe(service::parse_id(&tab_id)?)
}

/// Answers a `file_chooser` event with the paths the user picked (`None`: cancelled).
#[tauri::command]
pub(crate) async fn browser_file_chooser_reply(
    tab_id: String,
    id: String,
    paths: Option<Vec<String>>,
) -> Result<(), String> {
    service::file_chooser_reply(service::parse_id(&tab_id)?, &id, paths).await
}

/// Owner-only: allow or forbid agents (`eval`, hosts other than localhost) on the
/// tab's current host. Desktop window only: there is deliberately no HTTP twin, so
/// an agent cannot grant itself consent (`INTENTIONALLY_UNMAPPED` in `commandTable.ts`).
#[tauri::command]
pub(crate) async fn browser_set_agent_control(tab_id: String, on: bool) -> Result<(), String> {
    service::set_agent_control(service::parse_id(&tab_id)?, on).await
}
