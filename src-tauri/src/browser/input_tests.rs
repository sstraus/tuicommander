use super::*;
use crate::browser::input_pointer::{LINE_PX, PAGE_PX};
use crate::browser::keymap::{CTRL, META, SHIFT};
use chromiumoxide::cdp::browser_protocol::input::{DispatchMouseEventType, MouseButton};

pub(super) fn never(_: &str, _: &str, _: u8) -> bool {
    false
}

pub(super) fn env(mac: bool) -> InputEnv<'static> {
    InputEnv {
        mac,
        is_global_shortcut: &never,
    }
}

pub(super) fn run(input: UiInput, mac: bool) -> Vec<Step> {
    InputMapper::default().map(&input, &env(mac))
}

pub(super) fn mouse(step: &Step) -> &DispatchMouseEventParams {
    match step {
        Step::Cdp(CdpCommand::Mouse(p)) => p,
        other => panic!("not a mouse step: {other:?}"),
    }
}

pub(super) fn key(step: &Step) -> &DispatchKeyEventParams {
    match step {
        Step::Cdp(CdpCommand::Key(p)) => p,
        other => panic!("not a key step: {other:?}"),
    }
}

pub(super) fn ptr(kind: PointerKind, button: Button, buttons: u8, clicks: u8) -> UiInput {
    UiInput::Pointer {
        kind,
        x: 10.5,
        y: 20.25,
        button,
        buttons,
        clicks,
        mods: 0,
    }
}

pub(super) fn key_in(kind: KeyKind, k: &str, code: &str, mods: u8) -> UiInput {
    UiInput::Key {
        kind,
        key: k.into(),
        code: code.into(),
        repeat: false,
        mods,
    }
}

#[test]
pub(super) fn double_and_triple_click_carry_their_click_count() {
    // Catches: a double click sent with clickCount 1, so no word is selected.
    for (clicks, want) in [(1, 1), (2, 2), (3, 3), (0, 1), (9, 3)] {
        let steps = run(ptr(PointerKind::Down, Button::Left, 0, clicks), false);
        assert_eq!(mouse(&steps[0]).click_count, Some(want), "clicks {clicks}");
        let steps = run(ptr(PointerKind::Up, Button::Left, 1, clicks), false);
        assert_eq!(
            mouse(&steps[0]).click_count,
            Some(want),
            "up, clicks {clicks}"
        );
    }
}

#[test]
pub(super) fn all_five_buttons_map_to_their_cdp_button_and_mask_bit() {
    // Catches: back/forward dropped, or the DOM mask bits swapped (right is 2, middle is 4).
    let cases = [
        (Button::Left, MouseButton::Left, 1),
        (Button::Right, MouseButton::Right, 2),
        (Button::Middle, MouseButton::Middle, 4),
        (Button::Back, MouseButton::Back, 8),
        (Button::Forward, MouseButton::Forward, 16),
    ];
    for (button, want, bit) in cases {
        let steps = run(ptr(PointerKind::Down, button, 0, 1), false);
        let p = mouse(&steps[0]);
        assert_eq!(p.button, Some(want));
        assert_eq!(p.buttons, Some(bit), "{button:?}");
        assert_eq!(p.r#type, DispatchMouseEventType::MousePressed);
    }
}

#[test]
pub(super) fn release_clears_only_its_own_bit() {
    // Catches: mouseReleased still reporting the released button as held.
    let steps = run(ptr(PointerKind::Up, Button::Left, 3, 1), false);
    assert_eq!(mouse(&steps[0]).buttons, Some(2));
}

#[test]
pub(super) fn drag_move_keeps_the_buttons_mask_and_reports_the_held_button() {
    // Catches: drag loses the buttons mask, so a selection or slider drag ends at the first move.
    let steps = run(ptr(PointerKind::Move, Button::None, 1, 0), false);
    let p = mouse(&steps[0]);
    assert_eq!(p.r#type, DispatchMouseEventType::MouseMoved);
    assert_eq!(
        (p.buttons, p.button.clone(), p.click_count),
        (Some(1), Some(MouseButton::Left), None)
    );
    let steps = run(ptr(PointerKind::Move, Button::None, 0, 0), false);
    assert_eq!(mouse(&steps[0]).button, Some(MouseButton::None));
}

#[test]
pub(super) fn leave_moves_outside_the_viewport_with_nothing_held() {
    // Catches: leave dropped, so :hover stays on the last element.
    let steps = run(ptr(PointerKind::Leave, Button::Left, 1, 1), false);
    let p = mouse(&steps[0]);
    assert!(p.x < 0.0 && p.y < 0.0);
    assert_eq!(
        (p.r#type.clone(), p.buttons),
        (DispatchMouseEventType::MouseMoved, Some(0))
    );
}

#[test]
pub(super) fn css_pixel_coordinates_pass_through_unscaled() {
    // Catches: HiDPI coordinates scaled twice (the DPR must never enter the mapper).
    let steps = run(ptr(PointerKind::Move, Button::None, 0, 0), false);
    let p = mouse(&steps[0]);
    assert_eq!((p.x, p.y), (10.5, 20.25));
}

#[test]
pub(super) fn wheel_converts_lines_and_pages_to_pixels() {
    // Catches: a 3-line wheel notch scrolling 3 px.
    for (mode, scale) in [
        (WheelMode::Pixel, 1.0),
        (WheelMode::Line, LINE_PX),
        (WheelMode::Page, PAGE_PX),
    ] {
        let input = UiInput::Wheel {
            x: 1.0,
            y: 2.0,
            dx: 1.0,
            dy: 3.0,
            mode,
            mods: 0,
        };
        let steps = run(input, false);
        let p = mouse(&steps[0]);
        assert_eq!(
            (p.delta_x, p.delta_y),
            (Some(scale), Some(3.0 * scale)),
            "{mode:?}"
        );
        assert_eq!(p.r#type, DispatchMouseEventType::MouseWheel);
    }
}

#[test]
pub(super) fn ctrl_or_cmd_wheel_zooms_and_never_scrolls() {
    // Catches: Ctrl+wheel scrolling the page instead of zooming.
    for mods in [CTRL, META, CTRL | SHIFT] {
        let input = UiInput::Wheel {
            x: 1.0,
            y: 2.0,
            dx: 0.0,
            dy: -2.0,
            mode: WheelMode::Line,
            mods,
        };
        let steps = run(input, false);
        assert_eq!(
            steps,
            vec![Step::Action(Action::Zoom {
                delta_y: -2.0 * LINE_PX
            })],
            "mods {mods}"
        );
    }
}
#[test]
fn no_char_during_composition_and_char_resumes_after() {
    // Catches: char emitted during composition (doubled letters).
    let mut mapper = InputMapper::default();
    let env = env(false);
    mapper.map(
        &UiInput::Ime {
            text: "ni".into(),
            done: false,
        },
        &env,
    );
    let during = mapper.map(&key_in(KeyKind::Down, "n", "KeyN", 0), &env);
    assert_eq!(during.len(), 1);
    mapper.map(
        &UiInput::Ime {
            text: "你".into(),
            done: true,
        },
        &env,
    );
    assert_eq!(
        mapper
            .map(&key_in(KeyKind::Down, "n", "KeyN", 0), &env)
            .len(),
        2
    );
}

#[test]
fn composition_update_sets_the_composition_and_commit_inserts_once() {
    // Catches: commit sent as setComposition + insertText (the text lands twice).
    let mut mapper = InputMapper::default();
    let env = env(false);
    let update = mapper.map(
        &UiInput::Ime {
            text: "にほ".into(),
            done: false,
        },
        &env,
    );
    assert_eq!(
        update,
        vec![Step::Cdp(CdpCommand::ImeSet(ImeSetCompositionParams::new(
            "にほ", 2, 2
        )))]
    );
    let commit = mapper.map(
        &UiInput::Ime {
            text: "日本".into(),
            done: true,
        },
        &env,
    );
    assert_eq!(
        commit,
        vec![Step::Cdp(CdpCommand::InsertText(InsertTextParams::new(
            "日本"
        )))]
    );
    // An empty commit cancels the composition and inserts nothing.
    let cancel = mapper.map(
        &UiInput::Ime {
            text: String::new(),
            done: true,
        },
        &env,
    );
    assert_eq!(
        cancel,
        vec![Step::Cdp(CdpCommand::ImeSet(ImeSetCompositionParams::new(
            "", 0, 0
        )))]
    );
}

#[test]
fn composition_selection_counts_utf16_units() {
    // Catches: byte offsets for the caret (a CJK string would put it past the end).
    let steps = run(
        UiInput::Ime {
            text: "😀a".into(),
            done: false,
        },
        false,
    );
    assert_eq!(
        steps,
        vec![Step::Cdp(CdpCommand::ImeSet(ImeSetCompositionParams::new(
            "😀a", 3, 3
        )))]
    );
}
