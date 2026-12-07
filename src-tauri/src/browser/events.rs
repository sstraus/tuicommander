//! Page events of a Browser tab, dual-emitted: `event_bus` -> `/events` SSE
//! for browser/PWA clients, `AppHandle::emit` for the desktop window. There
//! is no bus -> window forwarder, so both are sent here. One event name, one
//! payload `{tabId, event}` with `event` tagged by `type`.
use crate::AppState;
use crate::state::AppEvent;
use serde::Serialize;

/// SSE and desktop event name.
pub(crate) const EVENT_NAME: &str = "browser-tab";

#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct SelectOption {
    pub value: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
}

/// The union the UI consumes (`browserClient.ts`). This story emits `Ready`,
/// `Navigated`, `Closed`, `Cursor`, `ClipboardWrite` and the page events of 3249;
/// `AgentAction` is declared for the agent tools (3250).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum BrowserEvent {
    #[serde(rename_all = "camelCase")]
    Ready {
        browser: String,
        viewport_width: u32,
        viewport_height: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        downloads_dir: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Navigated {
        url: String,
        title: String,
        can_go_back: bool,
        can_go_forward: bool,
        loading: bool,
    },
    Cursor {
        cursor: String,
    },
    SelectOpen {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        options: Vec<SelectOption>,
    },
    SelectClose {
        id: String,
    },
    #[serde(rename_all = "camelCase")]
    Dialog {
        id: String,
        kind: String,
        origin: String,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        default_prompt: Option<String>,
    },
    AgentAction {
        phase: String,
        label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<serde_json::Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pointer: Option<serde_json::Value>,
    },
    ClipboardWrite {
        text: String,
    },
    /// The page closed its own dialog (navigation, timeout): drop the UI's copy.
    DialogClosed {
        id: String,
    },
    /// `window.open` / `target=_blank`: a new tab, already attached and wired.
    #[serde(rename_all = "camelCase")]
    Popup {
        tab_id: String,
        url: String,
    },
    /// An `<input type=file>` opened its chooser; answer with `browser_file_chooser_reply`.
    FileChooser {
        id: String,
        multiple: bool,
    },
    /// `state`: started, progress, completed, canceled.
    Download {
        id: String,
        state: String,
        filename: String,
        received: u64,
        total: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    /// Chrome for Testing download, tab-less (tab id 0). `state`: downloading,
    /// extracting, completed, failed.
    ChromeDownload {
        state: String,
        received: u64,
        total: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// Design Mode pick state of the tab: armed flag and pending cards. `error`: the last pick failed.
    Design {
        armed: bool,
        cards: Vec<crate::design_mode::embedded::CardView>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    Closed {
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// Something the owner must see on the tab, e.g. a refused navigation.
    Notice {
        message: String,
    },
}

pub(crate) fn emit(state: &AppState, tab_id: u64, event: &BrowserEvent) {
    let event = serde_json::to_value(event).unwrap_or_default();
    let body = body(tab_id, &event);
    let _ = state.event_bus.send(AppEvent::BrowserTab { tab_id, event });
    if let Some(app) = state.app_handle.read().as_ref() {
        use tauri::Emitter;
        let _ = app.emit(EVENT_NAME, body);
    }
}

/// An agent opened a tab: tell every UI (event bus -> SSE, and the desktop window).
pub(crate) fn emit_opened(state: &AppState, tab_id: u64, repo_path: Option<&str>, url: &str) {
    let _ = state.event_bus.send(AppEvent::BrowserTabOpened {
        tab_id,
        repo_path: repo_path.map(str::to_owned),
        url: url.to_owned(),
    });
    if let Some(app) = state.app_handle.read().as_ref() {
        use tauri::Emitter;
        let _ = app.emit(
            "browser-tab-opened",
            serde_json::json!({ "tabId": tab_id.to_string(), "repoPath": repo_path, "url": url }),
        );
    }
}

/// The one wire shape on both transports.
pub(crate) fn body(tab_id: u64, event: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "tabId": tab_id.to_string(), "event": event })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: the wire shape drifting from the UI union (snake type tag, camelCase fields).
    #[test]
    fn navigated_serializes_as_the_ui_union_expects() {
        let event = BrowserEvent::Navigated {
            url: "https://a.test".into(),
            title: "A".into(),
            can_go_back: true,
            can_go_forward: false,
            loading: false,
        };
        assert_eq!(
            body(7, &serde_json::to_value(event).unwrap()),
            serde_json::json!({"tabId":"7","event":{"type":"navigated","url":"https://a.test",
                "title":"A","canGoBack":true,"canGoForward":false,"loading":false}})
        );
        let closed = serde_json::to_value(BrowserEvent::Closed { reason: None }).unwrap();
        assert_eq!(closed, serde_json::json!({"type":"closed"}));
    }

    fn wire(event: BrowserEvent) -> serde_json::Value {
        serde_json::to_value(event).unwrap()
    }

    // Catches: the page events of 3249 drifting from the union `browserClient.ts` parses
    // (tab id camelCase, snake_case tags, optional fields omitted).
    #[test]
    fn the_page_events_use_the_ui_wire_names() {
        assert_eq!(
            wire(BrowserEvent::Popup {
                tab_id: "9".into(),
                url: "https://a.test".into()
            }),
            serde_json::json!({"type":"popup","tabId":"9","url":"https://a.test"})
        );
        assert_eq!(
            wire(BrowserEvent::FileChooser {
                id: "f1".into(),
                multiple: true
            }),
            serde_json::json!({"type":"file_chooser","id":"f1","multiple":true})
        );
        assert_eq!(
            wire(BrowserEvent::DialogClosed { id: "d1".into() }),
            serde_json::json!({"type":"dialog_closed","id":"d1"})
        );
        assert_eq!(
            wire(BrowserEvent::Download {
                id: "g".into(),
                state: "completed".into(),
                filename: "r.pdf".into(),
                received: 10,
                total: 10,
                path: Some("/d/r.pdf".into()),
            }),
            serde_json::json!({"type":"download","id":"g","state":"completed","filename":"r.pdf",
                "received":10,"total":10,"path":"/d/r.pdf"})
        );
    }

    // Catches: an agent-opened tab never reaching the UI (event not sent, or without the repository
    // and backend id the UI needs to attach it in the background).
    #[tokio::test]
    async fn an_agent_open_reaches_the_event_bus_with_repo_and_id() {
        let state = crate::state::tests_support::make_test_app_state();
        let mut events = state.event_bus.subscribe();
        emit_opened(&state, 4, Some("/repo"), "http://localhost:1/");
        let AppEvent::BrowserTabOpened {
            tab_id,
            repo_path,
            url,
        } = events.recv().await.unwrap()
        else {
            panic!("expected browser-tab-opened");
        };
        assert_eq!(
            (tab_id, repo_path.as_deref(), url.as_str()),
            (4, Some("/repo"), "http://localhost:1/")
        );
    }
}
