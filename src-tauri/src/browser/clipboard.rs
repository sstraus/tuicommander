//! The headless browser's clipboard is separate from the OS clipboard (S0), so
//! TUIC bridges them: copy reads the selection out of the page, paste dispatches
//! a `paste` event and inserts the text when the page did not handle it.
//! DEFERRED (2026-11-29): image paste; the first slice is text only.
use super::input::Action;
use chromiumoxide::cdp::browser_protocol::input::{
    DispatchKeyEventParams, DispatchKeyEventType, InsertTextParams,
};
use serde_json::Value;
use std::future::Future;

const COPY_SELECTION_JS: &str = include_str!("js/copy_selection.js");
const PASTE_JS: &str = include_str!("js/paste.js");

/// The OS clipboard (the Tauri clipboard plugin in the app).
pub(crate) trait OsClipboard: Send + Sync {
    fn write_text(&self, text: &str) -> Result<(), String>;
}

/// The page calls the clipboard needs.
pub(crate) trait ClipboardPage: Send + Sync {
    fn evaluate(&self, expression: &str) -> impl Future<Output = Result<Value, String>> + Send;
    fn dispatch_key(
        &self,
        params: DispatchKeyEventParams,
    ) -> impl Future<Output = Result<(), String>> + Send;
    fn insert_text(&self, text: &str) -> impl Future<Output = Result<(), String>> + Send;
}

impl ClipboardPage for chromiumoxide::Page {
    async fn evaluate(&self, expression: &str) -> Result<Value, String> {
        let result = chromiumoxide::Page::evaluate(self, expression)
            .await
            .map_err(|e| e.to_string())?;
        Ok(result.value().cloned().unwrap_or(Value::Null))
    }

    async fn dispatch_key(&self, params: DispatchKeyEventParams) -> Result<(), String> {
        self.execute(params)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn insert_text(&self, text: &str) -> Result<(), String> {
        self.execute(InsertTextParams::new(text))
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Runs a clipboard action. `Ok(true)` when the page or the OS clipboard changed.
/// Other actions are not the clipboard's: `Ok(false)`.
pub(crate) async fn run(
    action: &Action,
    page: &impl ClipboardPage,
    os: &impl OsClipboard,
) -> Result<bool, String> {
    match action {
        Action::Copy => copy(page, os).await,
        Action::Cut => cut(page, os).await,
        Action::Paste(text) => paste(page, text).await,
        _ => Ok(false),
    }
}

/// Selection text, or an empty string when nothing is selected.
async fn selection(page: &impl ClipboardPage) -> Result<String, String> {
    Ok(page
        .evaluate(COPY_SELECTION_JS)
        .await?
        .as_str()
        .unwrap_or_default()
        .to_string())
}

/// An empty selection leaves the OS clipboard alone, as a browser does.
pub(crate) async fn copy(page: &impl ClipboardPage, os: &impl OsClipboard) -> Result<bool, String> {
    let text = selection(page).await?;
    if text.is_empty() {
        return Ok(false);
    }
    os.write_text(&text)?;
    Ok(true)
}

pub(crate) async fn cut(page: &impl ClipboardPage, os: &impl OsClipboard) -> Result<bool, String> {
    if !copy(page, os).await? {
        return Ok(false);
    }
    let mut delete = DispatchKeyEventParams::new(DispatchKeyEventType::RawKeyDown);
    delete.key = Some("Backspace".into());
    delete.code = Some("Backspace".into());
    delete.windows_virtual_key_code = Some(8);
    delete.commands = Some(vec!["delete".into()]);
    page.dispatch_key(delete).await?;
    Ok(true)
}

/// The text is inserted only when no `paste` handler prevented the default and
/// the focused element is editable; otherwise the page owns the paste.
pub(crate) async fn paste(page: &impl ClipboardPage, text: &str) -> Result<bool, String> {
    if text.is_empty() {
        return Ok(false);
    }
    let argument = serde_json::to_string(text).map_err(|e| e.to_string())?;
    let handled = page.evaluate(&format!("({PASTE_JS})({argument})")).await?;
    if handled.as_bool() != Some(true) {
        return Ok(false);
    }
    page.insert_text(text).await?;
    Ok(true)
}

#[cfg(test)]
#[path = "clipboard_tests.rs"]
mod clipboard_tests;
