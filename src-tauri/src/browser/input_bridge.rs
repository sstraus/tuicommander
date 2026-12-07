//! Where UI input reaches the page: JSON -> `UiInput` -> per-tab `InputMapper`
//! -> steps executed on the page. CDP steps go to `page.execute`; clipboard
//! actions run through `clipboard.rs` against the OS clipboard.
use super::clipboard::{self, OsClipboard};
use super::events::{self, BrowserEvent};
use super::input::{Action, CdpCommand, InputEnv, InputMapper, Step, UiInput};
use super::page_hooks::ActivityGate;
use super::page_state::PageState;
use super::page_wiring::{self, AppClipboard};
use super::{dialogs, select};
use crate::AppState;
use chromiumoxide::Page;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::Manager;

const ZOOM_STEP: f64 = 1.1;
const ZOOM_RANGE: (f64, f64) = (0.25, 5.0);

/// Per-tab input state.
pub(crate) struct InputState {
    mapper: InputMapper,
    /// Shared with the binding listener: page copies need recent user input.
    pub gate: Arc<Mutex<ActivityGate>>,
    zoom: f64,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            mapper: InputMapper::default(),
            gate: Arc::default(),
            zoom: 1.0,
        }
    }
}

/// The OS clipboard that remembers what was written, for the `clipboard_write` event.
struct Capture {
    os: Option<AppClipboard>,
    text: Mutex<Option<String>>,
}

impl OsClipboard for Capture {
    fn write_text(&self, text: &str) -> Result<(), String> {
        *self.text.lock().unwrap() = Some(text.to_string());
        self.os.as_ref().map_or(Ok(()), |os| os.write_text(text))
    }
}

/// Input from the user's canvas.
pub(crate) async fn dispatch(
    input_state: &mut InputState,
    page: &Page,
    pages: &PageState,
    state: &Arc<AppState>,
    tab_id: u64,
    input: serde_json::Value,
) -> Result<(), String> {
    run(input_state, page, pages, state, tab_id, input, true).await
}

/// Input from an agent action: it goes through the same mapper, but it is not
/// the user typing, so it must not arm the keyboard arbitration.
pub(crate) async fn dispatch_agent(
    input_state: &mut InputState,
    page: &Page,
    pages: &PageState,
    state: &Arc<AppState>,
    tab_id: u64,
    input: serde_json::Value,
) -> Result<(), String> {
    run(input_state, page, pages, state, tab_id, input, false).await
}

impl InputState {
    /// An IME composition is open.
    pub(crate) fn composing(&self) -> bool {
        self.mapper.composing()
    }
}

async fn run(
    input_state: &mut InputState,
    page: &Page,
    pages: &PageState,
    state: &Arc<AppState>,
    tab_id: u64,
    input: serde_json::Value,
    user: bool,
) -> Result<(), String> {
    let input: UiInput =
        serde_json::from_value(input).map_err(|e| format!("invalid input: {e}"))?;
    if user {
        let now = Instant::now();
        input_state.gate.lock().unwrap().note_input(&input, now);
        if matches!(
            input,
            UiInput::Key {
                kind: super::input::KeyKind::Down,
                ..
            } | UiInput::Ime { .. }
        ) {
            pages.agent.note_user_key(now);
        }
    }
    let mut queue: std::collections::VecDeque<Step> = map(&mut input_state.mapper, &input).into();
    let mut failure = None;
    while let Some(step) = queue.pop_front() {
        let outcome = match step {
            Step::Cdp(command) => run_cdp(page, command).await,
            Step::Action(Action::RequestPaste) => {
                let text = request_paste(state).await?;
                let paste = UiInput::Paste { text };
                queue.extend(map(&mut input_state.mapper, &paste));
                Ok(())
            }
            Step::Action(action) => {
                run_action(input_state, page, pages, state, tab_id, &action).await
            }
        };
        // Keep going: a failed step must not drop the rest of a key's down/up pair.
        if let Err(error) = outcome {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

/// The env holds a non-`Sync` closure, so it must not live across an await.
fn map(mapper: &mut InputMapper, input: &UiInput) -> Vec<Step> {
    let env = InputEnv {
        mac: cfg!(target_os = "macos"),
        // The frontend already filters TUIC global shortcuts.
        is_global_shortcut: &|_, _, _| false,
    };
    mapper.map(input, &env)
}

async fn run_cdp(page: &Page, command: CdpCommand) -> Result<(), String> {
    let outcome = match command {
        CdpCommand::Mouse(p) => page.execute(p).await.map(drop),
        CdpCommand::Key(p) => page.execute(p).await.map(drop),
        CdpCommand::ImeSet(p) => page.execute(p).await.map(drop),
        CdpCommand::InsertText(p) => page.execute(p).await.map(drop),
    };
    outcome.map_err(|e| e.to_string())
}

async fn request_paste(state: &Arc<AppState>) -> Result<String, String> {
    let app = state.app_handle.read().clone().ok_or("app not ready")?;
    app.state::<crate::native_clipboard::NativeClipboard>()
        .read_text()
        .await
}

async fn run_action(
    input_state: &mut InputState,
    page: &Page,
    pages: &PageState,
    state: &Arc<AppState>,
    tab_id: u64,
    action: &Action,
) -> Result<(), String> {
    match action {
        Action::Copy | Action::Cut | Action::Paste(_) => {
            let os = Capture {
                os: page_wiring::os_clipboard(state),
                text: Mutex::default(),
            };
            clipboard::run(action, page, &os).await?;
            if let Some(text) = os.text.lock().unwrap().take() {
                events::emit(state, tab_id, &BrowserEvent::ClipboardWrite { text });
            }
            Ok(())
        }
        Action::Zoom { delta_y } => {
            let factor = if *delta_y > 0.0 {
                1.0 / ZOOM_STEP
            } else {
                ZOOM_STEP
            };
            input_state.zoom = (input_state.zoom * factor).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
            let script = format!(
                "document.documentElement.style.zoom = '{}'",
                input_state.zoom
            );
            page.evaluate(script)
                .await
                .map(drop)
                .map_err(|e| e.to_string())
        }
        // The UI draws its own context menu from the click; nothing to do here.
        Action::ContextMenu { .. } => Ok(()),
        Action::SelectPick { id, value } => page
            .evaluate(select::pick_script(id, value.as_deref()))
            .await
            .map(drop)
            .map_err(|e| e.to_string()),
        Action::DialogReply { id, accept, text } => {
            dialogs::answer(page, pages, id, *accept, text.clone()).await
        }
        Action::RequestPaste => Ok(()),
    }
}
