use super::*;
use crate::browser::page_hooks::{self, PageEvent};
use futures_util::future::lazy;
use serde_json::json;
use std::sync::Mutex;

#[derive(Default)]
struct FakePage {
    /// Reply per evaluate call, in order.
    replies: Mutex<Vec<Value>>,
    expressions: Mutex<Vec<String>>,
    keys: Mutex<Vec<DispatchKeyEventParams>>,
    inserted: Mutex<Vec<String>>,
}

impl FakePage {
    fn replying(reply: Value) -> Self {
        Self {
            replies: Mutex::new(vec![reply]),
            ..Default::default()
        }
    }
}

impl ClipboardPage for FakePage {
    fn evaluate(&self, expression: &str) -> impl Future<Output = Result<Value, String>> + Send {
        lazy(move |_| {
            self.expressions
                .lock()
                .unwrap()
                .push(expression.to_string());
            Ok(self.replies.lock().unwrap().pop().unwrap_or(Value::Null))
        })
    }
    fn dispatch_key(
        &self,
        params: DispatchKeyEventParams,
    ) -> impl Future<Output = Result<(), String>> + Send {
        lazy(move |_| {
            self.keys.lock().unwrap().push(params);
            Ok(())
        })
    }
    fn insert_text(&self, text: &str) -> impl Future<Output = Result<(), String>> + Send {
        lazy(move |_| {
            self.inserted.lock().unwrap().push(text.to_string());
            Ok(())
        })
    }
}

#[derive(Default)]
struct FakeOs(Mutex<Vec<String>>);

impl OsClipboard for FakeOs {
    fn write_text(&self, text: &str) -> Result<(), String> {
        self.0.lock().unwrap().push(text.to_string());
        Ok(())
    }
}

// Catches: constructing a future logging the call or consuming a reply before polling.
#[tokio::test]
async fn an_unpolled_clipboard_call_leaves_its_reply_available() {
    let page = FakePage::replying(json!("picked"));
    drop(page.evaluate("abandoned"));

    assert_eq!(page.evaluate("polled").await, Ok(json!("picked")));
    assert_eq!(*page.expressions.lock().unwrap(), ["polled"]);
}

#[tokio::test]
async fn copy_writes_the_selection_to_the_os_clipboard() {
    // Catches: copy leaving the OS clipboard untouched (the headless one is private).
    let (page, os) = (FakePage::replying(json!("picked")), FakeOs::default());
    assert_eq!(run(&Action::Copy, &page, &os).await, Ok(true));
    assert_eq!(*os.0.lock().unwrap(), ["picked"]);
    assert!(page.keys.lock().unwrap().is_empty(), "copy must not delete");
}

#[tokio::test]
async fn copy_with_an_empty_selection_keeps_the_os_clipboard() {
    // Catches: Cmd+C on nothing wiping what the user copied elsewhere.
    let (page, os) = (FakePage::replying(json!("")), FakeOs::default());
    assert_eq!(copy(&page, &os).await, Ok(false));
    assert!(os.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn cut_copies_then_issues_the_delete_command() {
    // Catches: cut copying without deleting, or deleting an empty selection.
    let (page, os) = (FakePage::replying(json!("gone")), FakeOs::default());
    assert_eq!(run(&Action::Cut, &page, &os).await, Ok(true));
    assert_eq!(*os.0.lock().unwrap(), ["gone"]);
    assert_eq!(
        page.keys.lock().unwrap()[0].commands.as_deref(),
        Some(&["delete".to_string()][..])
    );
    let (page, os) = (FakePage::replying(json!("")), FakeOs::default());
    assert_eq!(cut(&page, &os).await, Ok(false));
    assert!(page.keys.lock().unwrap().is_empty());
}

#[tokio::test]
async fn paste_inserts_once_when_the_page_did_not_handle_it() {
    // Catches: paste never inserting (no default action on an untrusted event).
    let page = FakePage::replying(json!(true));
    assert_eq!(paste(&page, "hello").await, Ok(true));
    assert_eq!(*page.inserted.lock().unwrap(), ["hello"]);
}

#[tokio::test]
async fn paste_does_not_insert_when_the_page_handled_it_or_target_is_not_editable() {
    // Catches: paste inserting twice when the page's own handler already took it.
    for reply in [json!(false), Value::Null, json!("true")] {
        let page = FakePage::replying(reply.clone());
        assert_eq!(paste(&page, "x").await, Ok(false), "{reply}");
        assert!(page.inserted.lock().unwrap().is_empty(), "{reply}");
    }
}

#[tokio::test]
async fn paste_passes_the_text_as_a_json_literal_never_as_code() {
    // Catches: clipboard text with quotes or a closing paren breaking out into script.
    let page = FakePage::replying(json!(false));
    let nasty = "\"); alert(1); (\"\n\u{2028}";
    paste(&page, nasty).await.unwrap();
    let expr = page.expressions.lock().unwrap()[0].clone();
    assert!(
        expr.ends_with(&format!("({})", serde_json::to_string(nasty).unwrap())),
        "{expr}"
    );
}

#[tokio::test]
async fn other_actions_and_empty_paste_touch_nothing() {
    let (page, os) = (FakePage::default(), FakeOs::default());
    assert_eq!(
        run(&Action::ContextMenu { x: 0.0, y: 0.0 }, &page, &os).await,
        Ok(false)
    );
    assert_eq!(
        run(&Action::Paste(String::new()), &page, &os).await,
        Ok(false)
    );
    assert!(page.expressions.lock().unwrap().is_empty());
}

#[test]
fn page_copies_and_cursor_reports_are_parsed_from_bindings() {
    // Catches: a copy button writing nothing, an empty or giant payload reaching the OS clipboard.
    use page_hooks::{COPY_BINDING, CURSOR_BINDING, handle_binding};
    assert_eq!(
        handle_binding(COPY_BINDING, "abc"),
        Some(PageEvent::Copy("abc".into()))
    );
    assert_eq!(handle_binding(COPY_BINDING, ""), None);
    assert_eq!(
        handle_binding(COPY_BINDING, &"x".repeat(5 * 1024 * 1024)),
        None
    );
    assert_eq!(handle_binding("other", "abc"), None);
    assert_eq!(
        handle_binding(CURSOR_BINDING, "pointer"),
        Some(PageEvent::Cursor("pointer"))
    );
}

#[test]
fn cursor_reports_never_pass_page_controlled_css_through() {
    // Catches: url(...) or arbitrary strings from the page reaching the canvas style.
    use page_hooks::{CURSOR_BINDING, handle_binding};
    for (raw, want) in [
        ("url(\"http://x/c.png\") 1 1, pointer", "pointer"),
        ("url(\"http://x/c.png\"), auto", "auto"),
        ("pointer; background: red", "auto"),
        ("", "auto"),
        ("col-resize", "col-resize"),
    ] {
        assert_eq!(
            handle_binding(CURSOR_BINDING, raw),
            Some(PageEvent::Cursor(want)),
            "{raw}"
        );
    }
}

#[test]
fn hooks_are_registered_in_the_right_worlds() {
    // Catches: writeText hooked in an isolated world, where it never sees the page's calls.
    let worlds: Vec<_> = page_hooks::HOOKS.iter().map(|h| h.world).collect();
    assert_eq!(worlds, [Some("tuic-input"), None, Some("tuic-input")]);
    assert!(
        page_hooks::HOOKS
            .iter()
            .all(|h| !h.source.trim().is_empty())
    );
}

fn pointer_down() -> crate::browser::input::UiInput {
    use crate::browser::input::{Button, PointerKind, UiInput};
    UiInput::Pointer {
        kind: PointerKind::Down,
        x: 0.0,
        y: 0.0,
        button: Button::Left,
        buttons: 1,
        clicks: 1,
        mods: 0,
    }
}

#[test]
fn page_copy_without_recent_user_input_is_dropped() {
    // Catches: copy binding call with no recent user input reaches the OS clipboard.
    use page_hooks::{ACTIVITY_WINDOW, ActivityGate};
    use std::time::Instant;
    let t0 = Instant::now();
    let copy = || PageEvent::Copy("spam".into());
    let mut gate = ActivityGate::default();
    assert_eq!(gate.admit(copy(), t0), None, "no input ever");
    gate.note_input(&pointer_down(), t0);
    assert_eq!(
        gate.admit(copy(), t0 + ACTIVITY_WINDOW),
        Some(copy()),
        "within the window"
    );
    assert_eq!(
        gate.admit(copy(), t0 + ACTIVITY_WINDOW * 2),
        None,
        "stale input"
    );
    // Moves and key releases are not activation; cursor reports are never gated.
    let mut gate = ActivityGate::default();
    gate.note_input(
        &crate::browser::input::UiInput::Pointer {
            kind: crate::browser::input::PointerKind::Move,
            x: 0.0,
            y: 0.0,
            button: crate::browser::input::Button::None,
            buttons: 0,
            clicks: 0,
            mods: 0,
        },
        t0,
    );
    gate.note_input(
        &crate::browser::input::UiInput::Key {
            kind: crate::browser::input::KeyKind::Up,
            key: "a".into(),
            code: "KeyA".into(),
            repeat: false,
            mods: 0,
        },
        t0,
    );
    assert_eq!(gate.admit(copy(), t0), None);
    assert_eq!(
        gate.admit(PageEvent::Cursor("pointer"), t0),
        Some(PageEvent::Cursor("pointer"))
    );
}
