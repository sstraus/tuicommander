//! Pointer and wheel mapping: DOM mouse state to `Input.dispatchMouseEvent`.
use super::input::{Action, Button, CdpCommand, PointerKind, Step, WheelMode};
use super::keymap::{CTRL, META};
use chromiumoxide::cdp::browser_protocol::input::{
    DispatchMouseEventParams, DispatchMouseEventType, MouseButton,
};

/// Chromium's pixels per wheel "line" and per "page" (no viewport known here).
pub(crate) const LINE_PX: f64 = 40.0;
pub(crate) const PAGE_PX: f64 = 800.0;

fn cdp_button(button: Button) -> MouseButton {
    match button {
        Button::None => MouseButton::None,
        Button::Left => MouseButton::Left,
        Button::Middle => MouseButton::Middle,
        Button::Right => MouseButton::Right,
        Button::Back => MouseButton::Back,
        Button::Forward => MouseButton::Forward,
    }
}

/// DOM `buttons` bit of one button.
fn button_bit(button: Button) -> u8 {
    match button {
        Button::None => 0,
        Button::Left => 1,
        Button::Right => 2,
        Button::Middle => 4,
        Button::Back => 8,
        Button::Forward => 16,
    }
}

/// The button a drag move reports: the lowest pressed bit.
fn button_of_mask(mask: u8) -> Button {
    [
        Button::Left,
        Button::Right,
        Button::Middle,
        Button::Back,
        Button::Forward,
    ]
    .into_iter()
    .find(|b| mask & button_bit(*b) != 0)
    .unwrap_or(Button::None)
}

pub(super) fn pointer(
    kind: PointerKind,
    x: f64,
    y: f64,
    button: Button,
    buttons: u8,
    clicks: u8,
    mods: u8,
) -> Step {
    let (ty, button, mask, click_count) = match kind {
        // Outside the viewport, nothing held: Chrome clears hover.
        PointerKind::Leave => (DispatchMouseEventType::MouseMoved, Button::None, 0, None),
        PointerKind::Move => (
            DispatchMouseEventType::MouseMoved,
            button_of_mask(buttons),
            buttons,
            None,
        ),
        PointerKind::Down => (
            DispatchMouseEventType::MousePressed,
            button,
            buttons | button_bit(button),
            Some(i64::from(clicks.clamp(1, 3))),
        ),
        PointerKind::Up => (
            DispatchMouseEventType::MouseReleased,
            button,
            buttons & !button_bit(button),
            Some(i64::from(clicks.clamp(1, 3))),
        ),
    };
    let (x, y) = if kind == PointerKind::Leave {
        (-1.0, -1.0)
    } else {
        (x, y)
    };
    let mut p = DispatchMouseEventParams::new(ty, x, y);
    p.button = Some(cdp_button(button));
    p.buttons = Some(i64::from(mask));
    p.click_count = click_count;
    p.modifiers = Some(i64::from(mods));
    Step::Cdp(CdpCommand::Mouse(p))
}

pub(super) fn wheel(x: f64, y: f64, dx: f64, dy: f64, mode: WheelMode, mods: u8) -> Vec<Step> {
    let scale = match mode {
        WheelMode::Pixel => 1.0,
        WheelMode::Line => LINE_PX,
        WheelMode::Page => PAGE_PX,
    };
    let (dx, dy) = (dx * scale, dy * scale);
    if mods & (CTRL | META) != 0 {
        return vec![Step::Action(Action::Zoom { delta_y: dy })];
    }
    let mut p = DispatchMouseEventParams::new(DispatchMouseEventType::MouseWheel, x, y);
    p.delta_x = Some(dx);
    p.delta_y = Some(dy);
    p.modifiers = Some(i64::from(mods));
    vec![Step::Cdp(CdpCommand::Mouse(p))]
}
