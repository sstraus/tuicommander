//! Key tables for the input mapping: Windows virtual key codes and the macOS
//! editing commands. Headless Chrome ignores a bare Cmd+A (S0), so the editing
//! intent travels in the `commands` field of `Input.dispatchKeyEvent`.

/// CDP modifier bits (`Input.dispatchKeyEvent.modifiers`).
pub(crate) const ALT: u8 = 1;
pub(crate) const CTRL: u8 = 2;
pub(crate) const META: u8 = 4;
pub(crate) const SHIFT: u8 = 8;

/// `windowsVirtualKeyCode` from the physical `code`, then the logical `key`.
/// 0 means unknown: the field is then left out.
pub(crate) fn virtual_key(key: &str, code: &str) -> i64 {
    if let Some(letter) = code.strip_prefix("Key").and_then(single_char) {
        return i64::from(letter.to_ascii_uppercase() as u32);
    }
    if let Some(digit) = code.strip_prefix("Digit").and_then(single_char) {
        return i64::from(digit as u32);
    }
    let by_code = match code {
        "Semicolon" => 186,
        "Equal" => 187,
        "Comma" => 188,
        "Minus" => 189,
        "Period" => 190,
        "Slash" => 191,
        "Backquote" => 192,
        "BracketLeft" => 219,
        "Backslash" => 220,
        "BracketRight" => 221,
        "Quote" => 222,
        _ => 0,
    };
    if by_code != 0 {
        return by_code;
    }
    match key {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" => 13,
        "Shift" => 16,
        "Control" => 17,
        "Alt" => 18,
        "Escape" => 27,
        " " => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Insert" => 45,
        "Delete" => 46,
        "Meta" => 91,
        "Process" => 229,
        _ => function_key(key).unwrap_or_else(|| ascii_key(key)),
    }
}

fn single_char(s: &str) -> Option<char> {
    let mut chars = s.chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

fn function_key(key: &str) -> Option<i64> {
    let n: i64 = key.strip_prefix('F')?.parse().ok()?;
    (1..=12).contains(&n).then_some(111 + n)
}

fn ascii_key(key: &str) -> i64 {
    match single_char(key) {
        Some(c) if c.is_ascii_alphanumeric() => i64::from(c.to_ascii_uppercase() as u32),
        _ => 0,
    }
}

/// Editing commands for the macOS chords Chrome's headless input ignores.
/// `mods` is the full bitmask; `key` is case-insensitive.
pub(crate) fn mac_commands(key: &str, mods: u8) -> &'static [&'static str] {
    let shift = mods & SHIFT != 0;
    let key = key.to_ascii_lowercase();
    match (mods & !SHIFT, key.as_str(), shift) {
        (META, "a", false) => &["selectAll"],
        (META, "z", false) => &["undo"],
        (META, "z", true) => &["redo"],
        (META, "arrowleft", false) => &["moveToBeginningOfLine"],
        (META, "arrowleft", true) => &["moveToBeginningOfLineAndModifySelection"],
        (META, "arrowright", false) => &["moveToEndOfLine"],
        (META, "arrowright", true) => &["moveToEndOfLineAndModifySelection"],
        (META, "arrowup", false) => &["moveToBeginningOfDocument"],
        (META, "arrowup", true) => &["moveToBeginningOfDocumentAndModifySelection"],
        (META, "arrowdown", false) => &["moveToEndOfDocument"],
        (META, "arrowdown", true) => &["moveToEndOfDocumentAndModifySelection"],
        (META, "backspace", _) => &["deleteToBeginningOfLine"],
        (ALT, "arrowleft", false) => &["moveWordLeft"],
        (ALT, "arrowleft", true) => &["moveWordLeftAndModifySelection"],
        (ALT, "arrowright", false) => &["moveWordRight"],
        (ALT, "arrowright", true) => &["moveWordRightAndModifySelection"],
        (ALT, "backspace", _) => &["deleteWordBackward"],
        (ALT, "delete", _) => &["deleteWordForward"],
        _ => &[],
    }
}

use super::input::Action;

/// The text a `char` event carries: printable keys and Enter, never a chord.
pub(super) fn char_text(key: &str, mods: u8) -> Option<String> {
    let chord = mods & (CTRL | META) != 0 && mods & (CTRL | ALT) != (CTRL | ALT); // AltGr is Ctrl+Alt
    if chord {
        return None;
    }
    if key == "Enter" {
        return Some("\r".into());
    }
    let mut chars = key.chars();
    let c = chars.next()?;
    (chars.next().is_none() && !c.is_control()).then(|| key.to_string())
}

/// Cmd (macOS) or Ctrl (elsewhere) + C/X/V is a TUIC clipboard action: the
/// headless clipboard is not the OS one, so the page never sees these keys.
pub(super) fn clipboard_chord(key: &str, mods: u8, mac: bool) -> Option<Action> {
    let primary = if mac { META } else { CTRL };
    let shift = mods & SHIFT != 0;
    if mods & !SHIFT != primary {
        return None;
    }
    match (key.to_ascii_lowercase().as_str(), shift) {
        ("c", false) => Some(Action::Copy),
        ("x", false) => Some(Action::Cut),
        ("v", _) => Some(Action::RequestPaste),
        _ => None,
    }
}
