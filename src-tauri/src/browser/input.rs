//! Maps frontend-normalized input (CSS pixels, raw `KeyboardEvent` fields) to
//! CDP `Input.*` commands plus TUIC-side actions. Pure: no browser needed.
//! Coordinates are CSS pixels end to end; the DPR never enters here.
use super::input_pointer::{pointer, wheel};
use super::keymap::{char_text, clipboard_chord, mac_commands, virtual_key};
use chromiumoxide::cdp::browser_protocol::input::{
    DispatchKeyEventParams, DispatchKeyEventType, DispatchMouseEventParams,
    ImeSetCompositionParams, InsertTextParams,
};
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PointerKind {
    Move,
    Down,
    Up,
    /// The pointer left the canvas: clears `:hover` in the page.
    Leave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Button {
    None,
    Left,
    Middle,
    Right,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WheelMode {
    #[default]
    Pixel,
    Line,
    Page,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum KeyKind {
    Down,
    Up,
}

/// The frontend JSON (`browserClient.ts`): tagged by `type`, snake_case.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum UiInput {
    /// `buttons` is the DOM mask (1 left, 2 right, 4 middle, 8 back, 16 forward).
    Pointer {
        kind: PointerKind,
        x: f64,
        y: f64,
        button: Button,
        buttons: u8,
        clicks: u8,
        mods: u8,
    },
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
        #[serde(default)]
        mode: WheelMode,
        mods: u8,
    },
    Key {
        kind: KeyKind,
        key: String,
        code: String,
        repeat: bool,
        mods: u8,
    },
    /// `done` false: composition update; true: commit (empty text cancels).
    Ime {
        text: String,
        done: bool,
    },
    Copy,
    Cut,
    Paste {
        text: String,
    },
    ContextMenu {
        x: f64,
        y: f64,
    },
    /// A TUIC-drawn `<select>` option was picked (`None`: dismissed). Passed through.
    SelectPick {
        id: String,
        value: Option<String>,
    },
    /// The user answered a page dialog. Passed through.
    DialogReply {
        id: String,
        accept: bool,
        #[serde(default)]
        text: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CdpCommand {
    Mouse(DispatchMouseEventParams),
    Key(DispatchKeyEventParams),
    ImeSet(ImeSetCompositionParams),
    InsertText(InsertTextParams),
}

/// Work for TUIC itself; `clipboard.rs` executes the clipboard ones.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    /// Ctrl/Cmd+wheel: `delta_y` in pixels, positive = zoom out.
    Zoom {
        delta_y: f64,
    },
    ContextMenu {
        x: f64,
        y: f64,
    },
    Copy,
    Cut,
    Paste(String),
    /// A paste chord: read the OS clipboard, then feed `UiInput::Paste`.
    RequestPaste,
    SelectPick {
        id: String,
        value: Option<String>,
    },
    DialogReply {
        id: String,
        accept: bool,
        text: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Step {
    Cdp(CdpCommand),
    Action(Action),
}

/// What the mapper needs from its host.
pub(crate) struct InputEnv<'a> {
    pub mac: bool,
    /// `(key, code, mods)` is a TUIC global shortcut: never forwarded to the page.
    pub is_global_shortcut: &'a dyn Fn(&str, &str, u8) -> bool,
}

/// Per-tab mapper. It keeps one bit: an IME composition is open.
#[derive(Debug, Default)]
pub(crate) struct InputMapper {
    composing: bool,
}

impl InputMapper {
    pub(crate) fn composing(&self) -> bool {
        self.composing
    }

    pub(crate) fn map(&mut self, input: &UiInput, env: &InputEnv) -> Vec<Step> {
        match input {
            UiInput::Pointer {
                kind,
                x,
                y,
                button,
                buttons,
                clicks,
                mods,
            } => {
                vec![pointer(*kind, *x, *y, *button, *buttons, *clicks, *mods)]
            }
            UiInput::Wheel {
                x,
                y,
                dx,
                dy,
                mode,
                mods,
            } => wheel(*x, *y, *dx, *dy, *mode, *mods),
            UiInput::Key {
                kind,
                key,
                code,
                repeat,
                mods,
            } => self.key(*kind, key, code, *repeat, *mods, env),
            UiInput::Ime { text, done } => self.ime(text, *done),
            UiInput::Copy => vec![Step::Action(Action::Copy)],
            UiInput::Cut => vec![Step::Action(Action::Cut)],
            UiInput::Paste { text } => vec![Step::Action(Action::Paste(text.clone()))],
            UiInput::SelectPick { id, value } => vec![Step::Action(Action::SelectPick {
                id: id.clone(),
                value: value.clone(),
            })],
            UiInput::DialogReply { id, accept, text } => vec![Step::Action(Action::DialogReply {
                id: id.clone(),
                accept: *accept,
                text: text.clone(),
            })],
            UiInput::ContextMenu { x, y } => {
                vec![Step::Action(Action::ContextMenu { x: *x, y: *y })]
            }
        }
    }

    fn ime(&mut self, text: &str, done: bool) -> Vec<Step> {
        self.composing = !done;
        let cdp = if !done || text.is_empty() {
            // An empty commit cancels: the composition string is cleared, nothing inserted.
            let end = text.encode_utf16().count() as i64;
            let (start, end) = if done { (0, 0) } else { (end, end) };
            CdpCommand::ImeSet(ImeSetCompositionParams::new(text, start, end))
        } else {
            CdpCommand::InsertText(InsertTextParams::new(text))
        };
        vec![Step::Cdp(cdp)]
    }

    fn key(
        &self,
        kind: KeyKind,
        key: &str,
        code: &str,
        repeat: bool,
        mods: u8,
        env: &InputEnv,
    ) -> Vec<Step> {
        if (env.is_global_shortcut)(key, code, mods) {
            return vec![];
        }
        if let Some(action) = clipboard_chord(key, mods, env.mac) {
            // Down starts it; the matching up is swallowed too.
            return match kind {
                KeyKind::Down if !repeat => vec![Step::Action(action)],
                _ => vec![],
            };
        }
        let vk = virtual_key(key, code);
        let base = |ty| {
            let mut p = DispatchKeyEventParams::new(ty);
            p.key = Some(key.to_string());
            p.code = Some(code.to_string());
            p.modifiers = Some(i64::from(mods));
            p.windows_virtual_key_code = (vk != 0).then_some(vk);
            p
        };
        if kind == KeyKind::Up {
            return vec![key_step(base(DispatchKeyEventType::KeyUp))];
        }
        let mut down = base(DispatchKeyEventType::RawKeyDown);
        down.auto_repeat = Some(repeat);
        let commands = if env.mac {
            mac_commands(key, mods)
        } else {
            &[]
        };
        if !commands.is_empty() {
            down.commands = Some(commands.iter().map(|c| c.to_string()).collect());
        }
        let mut steps = vec![key_step(down)];
        if let Some(text) = char_text(key, mods).filter(|_| !self.composing) {
            let mut ch = base(DispatchKeyEventType::Char);
            ch.text = Some(text.clone());
            ch.unmodified_text = Some(text);
            ch.auto_repeat = Some(repeat);
            steps.push(key_step(ch));
        }
        steps
    }
}

fn key_step(p: DispatchKeyEventParams) -> Step {
    Step::Cdp(CdpCommand::Key(p))
}

#[cfg(test)]
#[path = "input_json_tests.rs"]
mod input_json_tests;
#[cfg(test)]
#[path = "input_keys_tests.rs"]
mod input_keys_tests;
#[cfg(test)]
#[path = "input_tests.rs"]
mod input_tests;
