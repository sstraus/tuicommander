//! What a new Browser page needs before it is useful: the input hooks
//! (`page_hooks::HOOKS`), the copy and cursor bindings, and the task that turns
//! `Runtime.bindingCalled` into `clipboard_write` and `cursor` events.
use super::events::{self, BrowserEvent};
use super::page_hooks::{self, ActivityGate, COPY_BINDING, CURSOR_BINDING, PageEvent};
use super::select;
use crate::AppState;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::page::AddScriptToEvaluateOnNewDocumentParams;
use chromiumoxide::cdp::js_protocol::runtime::{
    AddBindingParams, EnableParams as RuntimeEnableParams, EventBindingCalled,
};
use futures_util::StreamExt;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::Manager;

/// The OS clipboard through the app's `NativeClipboard`.
pub(crate) struct AppClipboard(pub tauri::AppHandle);

impl super::clipboard::OsClipboard for AppClipboard {
    fn write_text(&self, text: &str) -> Result<(), String> {
        let clipboard = self.0.state::<crate::native_clipboard::NativeClipboard>();
        tokio::task::block_in_place(|| clipboard.set_text_blocking(text))
    }
}

pub(crate) fn os_clipboard(state: &AppState) -> Option<AppClipboard> {
    state.app_handle.read().clone().map(AppClipboard)
}

/// Installs hooks and bindings, then listens for binding calls. Returns the
/// listener task. Call before the first navigation: hooks run on new documents.
pub(crate) async fn install(
    state: Arc<AppState>,
    tab_id: u64,
    page: &Page,
    gate: Arc<Mutex<ActivityGate>>,
) -> Result<tokio::task::JoinHandle<()>, String> {
    for hook in page_hooks::HOOKS {
        let mut params = AddScriptToEvaluateOnNewDocumentParams::new(hook.source);
        params.world_name = hook.world.map(String::from);
        page.execute(params).await.map_err(|e| e.to_string())?;
    }
    let mut select_hook = AddScriptToEvaluateOnNewDocumentParams::new(select::HOOK);
    select_hook.world_name = Some(page_hooks::ISOLATED_WORLD.to_string());
    page.execute(select_hook).await.map_err(|e| e.to_string())?;
    // Runtime.bindingCalled is only delivered while the Runtime domain is enabled
    // (measured: all binding calls stayed silent without it). An unnamed binding
    // reaches the isolated worlds too.
    page.execute(RuntimeEnableParams::default())
        .await
        .map_err(|e| e.to_string())?;
    for name in [COPY_BINDING, CURSOR_BINDING, select::SELECT_BINDING] {
        page.execute(AddBindingParams::new(name))
            .await
            .map_err(|e| e.to_string())?;
    }
    let mut calls = page
        .event_listener::<EventBindingCalled>()
        .await
        .map_err(|e| e.to_string())?;
    Ok(tokio::spawn(async move {
        while let Some(call) = calls.next().await {
            if call.name == select::SELECT_BINDING {
                if let Some(event) = select::event_for(&call.payload) {
                    events::emit(&state, tab_id, &event);
                }
                continue;
            }
            let Some(event) = page_hooks::handle_binding(&call.name, &call.payload) else {
                continue;
            };
            let admitted = gate.lock().unwrap().admit(event, Instant::now());
            match admitted {
                Some(PageEvent::Copy(text)) => write_clipboard(&state, tab_id, text),
                Some(PageEvent::Cursor(cursor)) => {
                    let cursor = cursor.to_string();
                    events::emit(&state, tab_id, &BrowserEvent::Cursor { cursor });
                }
                None => {}
            }
        }
    }))
}

/// Page copy and Copy/Cut results: OS clipboard plus a `clipboard_write` event.
pub(crate) fn write_clipboard(state: &AppState, tab_id: u64, text: String) {
    if let Some(os) = os_clipboard(state) {
        use super::clipboard::OsClipboard;
        if let Err(error) = os.write_text(&text) {
            tracing::warn!("browser: OS clipboard write failed: {error}");
        }
    }
    events::emit(state, tab_id, &BrowserEvent::ClipboardWrite { text });
}
