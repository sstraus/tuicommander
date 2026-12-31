//! Phone close requests are decided by the desktop that owns the document state.
use crate::AppState;
#[cfg(feature = "desktop")]
use crate::state::AppEvent;
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::oneshot;

pub(crate) type CloseResponses =
    parking_lot::Mutex<std::collections::HashMap<String, oneshot::Sender<Result<(), String>>>>;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct CloseRequest {
    pub request_id: String,
    pub tab_ids: Vec<String>,
    pub expires_at_ms: u64,
}

#[cfg(feature = "desktop")]
struct PendingClose(Arc<AppState>, String);
#[cfg(feature = "desktop")]
impl Drop for PendingClose {
    fn drop(&mut self) {
        self.0.markdown_close_responses.lock().remove(&self.1);
    }
}

pub(crate) async fn request(state: Arc<AppState>, cwd: String, id: String) -> Result<(), String> {
    let snapshot = state.clone();
    let tab_ids = tokio::task::spawn_blocking(move || {
        let tabs = super::project_tabs(
            &snapshot.open_markdown_tabs.read(),
            &cwd,
            &crate::config::load_repositories(),
        )?;
        let target = tabs
            .iter()
            .find(|tab| tab.id == id)
            .ok_or("This Markdown tab is no longer open in this repository.")?;
        Ok::<Vec<String>, String>(
            tabs.iter()
                .filter(|tab| {
                    super::normalized(&tab.absolute_path)
                        == super::normalized(&target.absolute_path)
                })
                .map(|tab| tab.id.clone())
                .collect(),
        )
    })
    .await
    .map_err(|error| error.to_string())??;
    #[cfg(not(feature = "desktop"))]
    {
        drop(tab_ids);
        return Err("The desktop is not available to close this Markdown tab.".into());
    }
    #[cfg(feature = "desktop")]
    {
        use tauri::Emitter;
        if state
            .webview_unloaded
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(
                "Show the TUICommander desktop window before closing this document.".into(),
            );
        }
        let app = state
            .app_handle
            .read()
            .clone()
            .ok_or("The desktop is not available to close this Markdown tab.")?;
        let request = CloseRequest {
            request_id: uuid::Uuid::new_v4().to_string(),
            tab_ids,
            expires_at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64
                + 10_000,
        };
        let (sender, receiver) = oneshot::channel();
        state
            .markdown_close_responses
            .lock()
            .insert(request.request_id.clone(), sender);
        let _pending = PendingClose(state.clone(), request.request_id.clone());
        app.emit("open-markdown-tab-close-requested", &request)
            .map_err(|e| e.to_string())?;
        let _ = state
            .event_bus
            .send(AppEvent::OpenMarkdownTabCloseRequested(request));
        tokio::time::timeout(std::time::Duration::from_secs(10), receiver)
            .await
            .map_err(|_| "The desktop did not answer. The tab was not forced closed.".to_owned())?
            .map_err(|_| "The desktop close request was interrupted.".to_owned())?
    }
}

pub(crate) fn resolve(
    state: &AppState,
    request_id: String,
    reason: Option<String>,
) -> Result<(), String> {
    let sender = state
        .markdown_close_responses
        .lock()
        .remove(&request_id)
        .ok_or("This Markdown close request has expired.")?;
    let _ = sender.send(reason.map_or(Ok(()), Err));
    Ok(())
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn close_open_markdown_tab(
    state: tauri::State<'_, Arc<AppState>>,
    cwd: String,
    id: String,
) -> Result<(), String> {
    request(state.inner().clone(), cwd, id).await
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) fn resolve_open_markdown_tab_close(
    state: tauri::State<'_, Arc<AppState>>,
    request_id: String,
    reason: Option<String>,
) -> Result<(), String> {
    resolve(&state, request_id, reason)
}
