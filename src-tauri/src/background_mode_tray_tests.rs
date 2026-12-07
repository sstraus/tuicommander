use super::TestWindows;
use crate::{
    background_mode::hidden,
    state::{AppEvent, tests_support, tests_support::AccumulatorReplay},
};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};

/// A hook that runs once inside the next tray render.
type BeforeRender = Box<dyn FnOnce(&TrayWindows)>;

struct TrayWindows {
    windows: TestWindows,
    available: bool,
    minimized: Cell<bool>,
    text: RefCell<String>,
    attention: Cell<bool>,
    renders: Cell<usize>,
    /// Runs once inside the next render, before it lands: another refresh
    /// that completes between this one's record and its render.
    before_render: RefCell<Option<BeforeRender>>,
}
impl TrayWindows {
    fn new(available: bool) -> Self {
        Self {
            windows: TestWindows::new(),
            available,
            minimized: Cell::new(false),
            text: RefCell::new(String::new()),
            attention: Cell::new(false),
            renders: Cell::new(0),
            before_render: RefCell::new(None),
        }
    }
}
impl hidden::Windows for TrayWindows {
    fn visible_labels(&self) -> Vec<String> {
        self.windows.visible_labels()
    }
    fn hide(&self, label: &str) -> Result<(), String> {
        self.windows.hide(label)
    }
    fn show(&self, label: &str) -> Result<(), String> {
        self.windows.show(label)
    }
    fn unminimize(&self, label: &str) -> Result<(), String> {
        self.windows.unminimize(label)
    }
    fn focus(&self, label: &str) -> Result<(), String> {
        self.windows.focus(label)
    }
    fn background_resources(&self, hidden: bool) {
        self.windows.background_resources(hidden);
    }
    fn tray_available(&self) -> bool {
        self.available
    }
    fn minimize(&self, _label: &str) -> Result<(), String> {
        self.minimized.set(true);
        Ok(())
    }
    fn tray_status(&self, text: &str, attention: bool, _visible: bool) {
        let before = self.before_render.borrow_mut().take();
        if let Some(before) = before {
            before(self);
        }
        *self.text.borrow_mut() = text.into();
        self.attention.set(attention);
        self.renders.set(self.renders.get() + 1);
    }
}

fn question(id: &str) -> AppEvent {
    AppEvent::PtyParsed {
        session_id: id.into(),
        parsed: serde_json::json!({
            "type": "question", "prompt_text": "Allow this command?", "confident": true
        })
        .into(),
    }
}

fn agent_session(replay: &mut AccumulatorReplay, id: &str, agent: &str, awaiting: bool) {
    replay.event(&AppEvent::SessionCreated {
        tuic_session: None,
        session_id: id.into(),
        cwd: None,
        agent_type: Some(agent.into()),
        display_name: None,
        parent_session: None,
    });
    let state = replay.state();
    state.session_maps.shell_states.insert(
        id.into(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_BUSY),
    );
    // The busy atom is an input the accumulator learns of through a pulse.
    replay.event(&AppEvent::PtyActivity {
        session_id: id.into(),
    });
    if awaiting {
        replay.event(&question(id));
    }
    hidden::set_visible(&state, id, true, true);
}

fn session(replay: &mut AccumulatorReplay, id: &str, awaiting: bool) {
    agent_session(replay, id, "codex", awaiting);
}

// Catches: tray counts retained snapshots rather than current session state.
#[test]
fn tray_status_counts_working_and_awaiting_from_session_state() {
    let state = Arc::new(tests_support::make_test_app_state());
    let mut replay = AccumulatorReplay::new(&state);
    session(&mut replay, "working", false);
    session(&mut replay, "waiting", true);
    let windows = TrayWindows::new(true);
    hidden::enter_background(&state, &windows).unwrap();
    assert_eq!(&*windows.text.borrow(), "1 working · 1 awaiting");
    assert!(
        !*state
            .session_maps
            .session_visibility
            .get("working")
            .unwrap()
    );
    hidden::leave_background(&state, &windows).unwrap();
    replay.event(&AppEvent::SessionClosed {
        session_id: "working".into(),
        reason: "test".into(),
    });
    hidden::enter_background(&state, &windows).unwrap();
    assert_eq!(&*windows.text.borrow(), "0 working · 1 awaiting");
    // Hiding moves attention and a background-only tray's visibility.
    hidden::enter_background(&state, &windows).unwrap();
    assert_eq!(windows.renders.get(), 3, "a visibility change must render");
}

// Catches: a failed tray hides the only reachable window and parks its active tab.
#[test]
fn tray_build_failure_disables_background_and_close_falls_back_to_minimize() {
    let state = Arc::new(tests_support::make_test_app_state());
    session(&mut AccumulatorReplay::new(&state), "active", false);
    let windows = TrayWindows::new(false);
    hidden::enter_background(&state, &windows).unwrap();
    assert!(
        windows.windows.visible("main"),
        "no tray must never hide main"
    );
    assert!(windows.minimized.get());
    assert!(*state.session_maps.session_visibility.get("active").unwrap());
}

// Catches: attention never appears while hidden or remains after Show.
#[test]
fn attention_flag_sets_on_awaiting_while_hidden_and_clears_on_show() {
    let state = Arc::new(tests_support::make_test_app_state());
    let mut replay = AccumulatorReplay::new(&state);
    session(&mut replay, "waiting", false);
    let windows = TrayWindows::new(true);
    hidden::enter_background(&state, &windows).unwrap();
    assert!(!windows.attention.get());
    replay.event(&question("waiting"));
    hidden::refresh_tray(&state, &windows);
    assert!(windows.attention.get());
    assert!(!windows.windows.visible("main"));
    hidden::leave_background(&state, &windows).unwrap();
    assert!(!windows.attention.get());
    assert!(windows.windows.visible("main"));
    assert!(
        *state
            .session_maps
            .session_visibility
            .get("waiting")
            .unwrap()
    );
}

// Catches: Never still hides main, or old configurations lose the safe tray default.
#[test]
fn tray_never_keeps_main_visible_and_config_round_trips() {
    use crate::background_mode::TrayPreference;
    let state = Arc::new(tests_support::make_test_app_state());
    assert_eq!(
        serde_json::to_value(&*state.config.read()).unwrap()["background"]["tray_icon"],
        "background_only"
    );
    state.config.write().background.tray_icon = TrayPreference::Never;
    session(&mut AccumulatorReplay::new(&state), "active", false);
    let windows = TrayWindows::new(true);
    hidden::enter_background(&state, &windows).unwrap();
    assert!(windows.windows.visible("main"));
    assert!(windows.minimized.get());
    assert!(*state.session_maps.session_visibility.get("active").unwrap());
    let wire = serde_json::to_value(&*state.config.read()).unwrap();
    let catalogue = crate::settings::native::native_catalogue().unwrap();
    let field = &catalogue.fields["app.background.tray_icon"];
    assert_eq!(field.default, Some(serde_json::json!("background_only")));
    assert_eq!(
        field.schema["enum"],
        serde_json::json!(["always", "background_only", "never"])
    );
    let saved: crate::config::AppConfig = serde_json::from_value(wire).unwrap();
    assert_eq!(
        serde_json::to_value(saved).unwrap()["background"]["tray_icon"],
        "never"
    );
}

// Catches: tray status rebuilt through `session_state_with_shell`, whose
// question enrichment reads the agent's transcript from disk on the main thread.
#[test]
fn tray_status_never_reads_the_transcript() {
    let state = Arc::new(tests_support::make_test_app_state());
    let mut replay = AccumulatorReplay::new(&state);
    agent_session(&mut replay, "claude-wait", "claude", true);
    // Sentinel: enrichment drops a tail whose transcript cannot be resolved.
    state.chat_views.seed_question_tail("claude-wait");
    let (text, attention) = crate::background_mode::tray::status(&state);
    assert_eq!(text, "0 working · 1 awaiting");
    assert!(attention);
    assert!(
        state.chat_views.has_question_tail("claude-wait"),
        "tray status went through the transcript reader"
    );
}

// Catches: the native tray re-rendered (text, tooltip, icon decode, visibility)
// on every refresh even when nothing it shows has changed.
#[test]
fn render_skips_identical_status() {
    let state = Arc::new(tests_support::make_test_app_state());
    let mut replay = AccumulatorReplay::new(&state);
    session(&mut replay, "working", false);
    let windows = TrayWindows::new(true);
    hidden::refresh_tray(&state, &windows);
    hidden::refresh_tray(&state, &windows);
    assert_eq!(windows.renders.get(), 1);
    replay.event(&question("working"));
    hidden::refresh_tray(&state, &windows);
    assert_eq!(windows.renders.get(), 2, "a changed status must render");
    assert_eq!(&*windows.text.borrow(), "0 working · 1 awaiting");
    // Hiding moves attention and a background-only tray's visibility.
    hidden::enter_background(&state, &windows).unwrap();
    assert_eq!(windows.renders.get(), 3, "a visibility change must render");
}

// Catches: a refresh recording its status, then rendering after a newer refresh
// rendered, so the tray keeps the stale status and the dedupe skips the repair.
#[test]
fn render_overtaken_by_newer_refresh_ends_on_newest_status() {
    let state = Arc::new(tests_support::make_test_app_state());
    let mut replay = AccumulatorReplay::new(&state);
    session(&mut replay, "working", false);
    let windows = TrayWindows::new(true);
    hidden::refresh_tray(&state, &windows);
    assert_eq!(&*windows.text.borrow(), "1 working · 0 awaiting");
    replay.event(&question("working"));
    assert_eq!(
        crate::background_mode::tray::status(&state).0,
        "0 working · 1 awaiting"
    );
    let newer = state.clone();
    *windows.before_render.borrow_mut() = Some(Box::new(move |windows| {
        newer.tray_counts.record(std::iter::empty());
        hidden::refresh_tray(&newer, windows);
    }));
    hidden::refresh_tray(&state, &windows);
    hidden::refresh_tray(&state, &windows);
    assert_eq!(&*windows.text.borrow(), "0 working · 0 awaiting");
}
