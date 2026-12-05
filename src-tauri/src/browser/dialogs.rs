//! JS dialogs (alert, confirm, prompt, beforeunload): shown by the UI, answered
//! through `Page.handleJavaScriptDialog`. The page is blocked until then.
use super::events::{self, BrowserEvent};
use super::page_state::PageState;
use crate::AppState;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::page::{
    EventJavascriptDialogClosed, EventJavascriptDialogOpening, HandleJavaScriptDialogParams,
};
use futures_util::StreamExt;
use std::sync::Arc;

/// The origin shown in the dialog title; the full URL when it has none.
pub(crate) fn origin_of(url: &str) -> String {
    url::Url::parse(url).map_or_else(|_| url.to_string(), |u| u.origin().ascii_serialization())
}

pub(crate) fn reply_params(accept: bool, text: Option<String>) -> HandleJavaScriptDialogParams {
    let mut params = HandleJavaScriptDialogParams::new(accept);
    params.prompt_text = text;
    params
}

pub(crate) async fn listen(state: Arc<AppState>, tab_id: u64, page: Page, pages: Arc<PageState>) {
    let (Ok(mut opening), Ok(mut closed)) = (
        page.event_listener::<EventJavascriptDialogOpening>().await,
        page.event_listener::<EventJavascriptDialogClosed>().await,
    ) else {
        return;
    };
    loop {
        tokio::select! {
            Some(dialog) = opening.next() => {
                let id = pages.dialogs.open(());
                events::emit(&state, tab_id, &BrowserEvent::Dialog {
                    id,
                    kind: dialog.r#type.as_ref().to_string(),
                    origin: origin_of(&dialog.url),
                    message: dialog.message.clone(),
                    default_prompt: dialog.default_prompt.clone(),
                });
            }
            Some(_) = closed.next() => {
                // Closed by the page itself (an answered dialog was already taken).
                if let Some(id) = pages.dialogs.clear() {
                    events::emit(&state, tab_id, &BrowserEvent::DialogClosed { id });
                }
            }
            else => break,
        }
    }
}

pub(crate) async fn answer(
    page: &Page,
    pages: &PageState,
    id: &str,
    accept: bool,
    text: Option<String>,
) -> Result<(), String> {
    pages
        .dialogs
        .take(id)
        .ok_or_else(|| format!("no open dialog {id}"))?;
    page.execute(reply_params(accept, text))
        .await
        .map(drop)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a prompt reply losing its text, or a dismissal sent as an accept
    // (the page stays blocked or takes the wrong branch).
    #[test]
    fn the_reply_carries_the_decision_and_the_prompt_text() {
        let ok = reply_params(true, Some("typed".into()));
        assert_eq!(
            (ok.accept, ok.prompt_text.as_deref()),
            (true, Some("typed"))
        );
        let no = reply_params(false, None);
        assert_eq!((no.accept, no.prompt_text), (false, None));
    }

    #[test]
    fn the_origin_drops_path_and_query() {
        assert_eq!(
            origin_of("http://127.0.0.1:18765/a/b?q=1"),
            "http://127.0.0.1:18765"
        );
        assert_eq!(origin_of("about:blank"), "null");
    }
}
