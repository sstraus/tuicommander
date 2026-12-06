//! Scripts injected into every page (`Page.addScriptToEvaluateOnNewDocument`)
//! and the parser for what they report through `Runtime` bindings. The session
//! story installs the scripts and binds `handle_binding` to
//! `Runtime.bindingCalled`; nothing here talks to a browser.

use super::input::{KeyKind, PointerKind, UiInput};
use std::time::{Duration, Instant};

/// Page-initiated copies. Added with no context name: it must reach both worlds.
pub(crate) const COPY_BINDING: &str = "__tuicCopy";
/// Computed cursor on change. Added with `ISOLATED_WORLD` as its context name.
pub(crate) const CURSOR_BINDING: &str = "__tuicCursor";
pub(crate) const ISOLATED_WORLD: &str = "tuic-input";

pub(crate) struct Hook {
    pub source: &'static str,
    /// `None`: the page's own (main) world.
    pub world: Option<&'static str>,
}

/// Isolated: `copy`/`cut` events (this covers `execCommand('copy')`) and the
/// cursor. Main: `navigator.clipboard.writeText`, which a wrapper in an isolated
/// world cannot intercept because the worlds do not share JS objects.
pub(crate) const HOOKS: [Hook; 3] = [
    Hook {
        source: include_str!("js/copy_hook_isolated.js"),
        world: Some(ISOLATED_WORLD),
    },
    Hook {
        source: include_str!("js/copy_hook_main.js"),
        world: None,
    },
    Hook {
        source: include_str!("js/cursor.js"),
        world: Some(ISOLATED_WORLD),
    },
];

/// Larger copies are dropped: a page must not stream megabytes into the OS clipboard.
const MAX_COPY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PageEvent {
    /// Text for the OS clipboard.
    Copy(String),
    /// A CSS cursor keyword the canvas can apply as is.
    Cursor(&'static str),
}

pub(crate) fn handle_binding(name: &str, payload: &str) -> Option<PageEvent> {
    match name {
        COPY_BINDING if !payload.is_empty() && payload.len() <= MAX_COPY_BYTES => {
            Some(PageEvent::Copy(payload.to_string()))
        }
        CURSOR_BINDING => Some(PageEvent::Cursor(css_cursor(payload))),
        _ => None,
    }
}

const CURSORS: [&str; 36] = [
    "auto",
    "default",
    "none",
    "context-menu",
    "help",
    "pointer",
    "progress",
    "wait",
    "cell",
    "crosshair",
    "text",
    "vertical-text",
    "alias",
    "copy",
    "move",
    "no-drop",
    "not-allowed",
    "grab",
    "grabbing",
    "all-scroll",
    "col-resize",
    "row-resize",
    "n-resize",
    "e-resize",
    "s-resize",
    "w-resize",
    "ne-resize",
    "nw-resize",
    "se-resize",
    "sw-resize",
    "ew-resize",
    "ns-resize",
    "nesw-resize",
    "nwse-resize",
    "zoom-in",
    "zoom-out",
];

/// The computed value may be `url(...) 1 1, pointer`: only the final keyword
/// is usable, and only from the standard list (the page controls this string).
fn css_cursor(raw: &str) -> &'static str {
    let keyword = raw.rsplit(',').next().unwrap_or("").trim();
    CURSORS
        .iter()
        .find(|c| **c == keyword)
        .copied()
        .unwrap_or("auto")
}

/// A page may copy only just after the user did something: the binding is
/// callable by the page's own JS, so without this any page could overwrite
/// the OS clipboard at will.
pub(crate) const ACTIVITY_WINDOW: Duration = Duration::from_secs(1);

/// Per-tab user-activation gate. The clock is injected: callers pass `now`.
#[derive(Debug, Default)]
pub(crate) struct ActivityGate {
    last_input: Option<Instant>,
    warned: bool,
}

impl ActivityGate {
    /// Records the instants of real user input: a pointer press or release, or a key press.
    pub(crate) fn note_input(&mut self, input: &UiInput, now: Instant) {
        let activation = matches!(
            input,
            UiInput::Pointer {
                kind: PointerKind::Down | PointerKind::Up,
                ..
            } | UiInput::Key {
                kind: KeyKind::Down,
                ..
            }
        );
        if activation {
            self.last_input = Some(now);
        }
    }

    /// Drops a page copy that follows no recent user input; logs once per tab.
    /// Other events pass untouched.
    pub(crate) fn admit(&mut self, event: PageEvent, now: Instant) -> Option<PageEvent> {
        if !matches!(event, PageEvent::Copy(_)) {
            return Some(event);
        }
        let recent = self
            .last_input
            .is_some_and(|t| now.saturating_duration_since(t) <= ACTIVITY_WINDOW);
        if recent {
            return Some(event);
        }
        if !std::mem::replace(&mut self.warned, true) {
            tracing::debug!("browser: page copy dropped, no recent user input");
        }
        None
    }
}
