use super::input_tests::{key, key_in, run};
use super::*;
use crate::browser::keymap::{ALT, CTRL, META, SHIFT, mac_commands, virtual_key};

#[test]
fn context_menu_is_a_tuic_action_not_a_cdp_command() {
    // Catches: right click opening nothing because headless draws no native menu.
    let steps = run(UiInput::ContextMenu { x: 4.0, y: 5.0 }, false);
    assert_eq!(
        steps,
        vec![Step::Action(Action::ContextMenu { x: 4.0, y: 5.0 })]
    );
}

#[test]
fn printable_key_sends_raw_down_then_char_with_text() {
    // Catches: a printable key without text (nothing typed), or text on the rawKeyDown (typed twice).
    let steps = run(key_in(KeyKind::Down, "a", "KeyA", 0), false);
    assert_eq!(steps.len(), 2);
    let (down, ch) = (key(&steps[0]), key(&steps[1]));
    assert_eq!(down.r#type, DispatchKeyEventType::RawKeyDown);
    assert_eq!(
        (down.text.as_deref(), down.windows_virtual_key_code),
        (None, Some(65))
    );
    assert_eq!(ch.r#type, DispatchKeyEventType::Char);
    assert_eq!(ch.text.as_deref(), Some("a"));
    let up = run(key_in(KeyKind::Up, "a", "KeyA", 0), false);
    assert_eq!(key(&up[0]).r#type, DispatchKeyEventType::KeyUp);
    assert_eq!(key(&up[0]).text, None);
}

#[test]
fn non_printable_keys_carry_no_text_but_enter_types_a_newline() {
    // Catches: Escape/Arrow producing text, and Enter submitting nothing in a textarea.
    for k in ["Escape", "ArrowLeft", "Tab", "Shift", "F5"] {
        let steps = run(key_in(KeyKind::Down, k, k, 0), false);
        assert_eq!(steps.len(), 1, "{k}");
    }
    let steps = run(key_in(KeyKind::Down, "Enter", "Enter", 0), false);
    assert_eq!(key(&steps[1]).text.as_deref(), Some("\r"));
}

#[test]
fn chords_with_ctrl_or_meta_send_no_char_but_altgr_does() {
    // Catches: Ctrl+A typing an "a", and AltGr+Q (Ctrl+Alt) losing its "@".
    let steps = run(key_in(KeyKind::Down, "a", "KeyA", CTRL), false);
    assert_eq!(steps.len(), 1);
    let steps = run(key_in(KeyKind::Down, "@", "KeyQ", CTRL | ALT), false);
    assert_eq!(key(&steps[1]).text.as_deref(), Some("@"));
}

#[test]
fn repeat_sets_auto_repeat_and_modifiers_are_a_cdp_bitmask() {
    // Catches: autoRepeat dropped (held key looks like fresh presses), modifier bits renumbered.
    let input = UiInput::Key {
        kind: KeyKind::Down,
        key: "ArrowDown".into(),
        code: "ArrowDown".into(),
        repeat: true,
        mods: SHIFT | ALT,
    };
    let steps = run(input, false);
    let p = key(&steps[0]);
    assert_eq!((p.auto_repeat, p.modifiers), (Some(true), Some(9)));
    assert_eq!((ALT, CTRL, META, SHIFT), (1, 2, 4, 8));
}

#[test]
fn mac_editing_shortcuts_carry_commands() {
    // Catches: Cmd+A with no commands (S0: bare keys do nothing in headless).
    let cases: [(&str, u8, &[&str]); 7] = [
        ("a", META, &["selectAll"]),
        ("z", META, &["undo"]),
        ("Z", META | SHIFT, &["redo"]),
        ("ArrowLeft", ALT, &["moveWordLeft"]),
        (
            "ArrowRight",
            ALT | SHIFT,
            &["moveWordRightAndModifySelection"],
        ),
        ("ArrowLeft", META, &["moveToBeginningOfLine"]),
        ("Backspace", ALT, &["deleteWordBackward"]),
    ];
    for (k, mods, want) in cases {
        let steps = run(key_in(KeyKind::Down, k, k, mods), true);
        let got = key(&steps[0]).commands.clone().unwrap_or_default();
        assert_eq!(got, want, "{k} {mods}");
    }
    // Not macOS: the renderer handles Ctrl+A itself; commands must stay unset.
    let steps = run(key_in(KeyKind::Down, "a", "KeyA", CTRL), false);
    assert_eq!(key(&steps[0]).commands, None);
    assert_eq!(mac_commands("a", 0), [] as [&str; 0]);
}

#[test]
fn clipboard_chords_become_tuic_actions_and_swallow_the_key() {
    // Catches: Cmd+C forwarded to headless Chrome, which copies into its private clipboard.
    let cases = [
        ("c", META, true, Action::Copy),
        ("x", META, true, Action::Cut),
        ("v", META, true, Action::RequestPaste),
        ("c", CTRL, false, Action::Copy),
        ("V", CTRL | SHIFT, false, Action::RequestPaste),
    ];
    for (k, mods, mac, want) in cases {
        let steps = run(key_in(KeyKind::Down, k, "Key", mods), mac);
        assert_eq!(steps, vec![Step::Action(want)], "{k}");
        assert!(
            run(key_in(KeyKind::Up, k, "Key", mods), mac).is_empty(),
            "up {k}"
        );
    }
    // Ctrl+C on macOS is not copy.
    assert!(matches!(
        run(key_in(KeyKind::Down, "c", "KeyC", CTRL), true)[0],
        Step::Cdp(_)
    ));
}

#[test]
fn held_paste_chord_requests_one_paste() {
    // Catches: key repeat pasting the clipboard many times.
    let input = UiInput::Key {
        kind: KeyKind::Down,
        key: "v".into(),
        code: "KeyV".into(),
        repeat: true,
        mods: META,
    };
    assert_eq!(run(input, true), [] as [Step; 0]);
}

#[test]
fn tuic_global_shortcut_is_not_forwarded() {
    // Catches: the page receiving the palette / tab-switch chord.
    let global = |k: &str, _: &str, m: u8| k == "k" && m == META;
    let env = InputEnv {
        mac: true,
        is_global_shortcut: &global,
    };
    let mut mapper = InputMapper::default();
    assert_eq!(
        mapper.map(&key_in(KeyKind::Down, "k", "KeyK", META), &env),
        [] as [Step; 0]
    );
    assert_eq!(
        mapper.map(&key_in(KeyKind::Up, "k", "KeyK", META), &env),
        [] as [Step; 0]
    );
    assert_ne!(
        mapper.map(&key_in(KeyKind::Down, "k", "KeyK", 0), &env),
        [] as [Step; 0]
    );
}

#[test]
fn tab_stays_in_the_page() {
    // Catches: Tab dropped, so focus cannot move between page fields.
    let steps = run(key_in(KeyKind::Down, "Tab", "Tab", 0), false);
    assert_eq!(key(&steps[0]).windows_virtual_key_code, Some(9));
}

#[test]
fn virtual_key_codes_follow_the_physical_key() {
    // Catches: Shift+1 ("!") mapped to a non-digit code, punctuation sent as 0.
    assert_eq!(virtual_key("!", "Digit1"), 49);
    assert_eq!(virtual_key("Z", "KeyZ"), 90);
    assert_eq!(virtual_key(";", "Semicolon"), 186);
    assert_eq!(virtual_key("F12", "F12"), 123);
    assert_eq!(virtual_key("Process", "KeyN"), 78);
    assert_eq!(virtual_key("Dead", ""), 0);
}
