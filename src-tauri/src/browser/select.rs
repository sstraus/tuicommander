//! Native `<select>` popups are not in the screencast (S0), so the page hook
//! (`js/select_hook.js`) stops the native popup and reports the options over a
//! binding; the UI draws the list and answers with `select_pick`.
use super::events::{BrowserEvent, SelectOption};
use serde::Deserialize;

pub(crate) const SELECT_BINDING: &str = "__tuicSelect";
pub(crate) const HOOK: &str = include_str!("js/select_hook.js");
const PICK_JS: &str = include_str!("js/select_pick.js");

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum SelectMessage {
    Open {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        options: Vec<OptionIn>,
    },
    Close {
        id: String,
    },
}

#[derive(Debug, Deserialize, PartialEq)]
pub(crate) struct OptionIn {
    value: String,
    label: String,
    #[serde(default)]
    selected: bool,
    #[serde(default)]
    disabled: bool,
}

pub(crate) fn event_for(payload: &str) -> Option<BrowserEvent> {
    Some(match serde_json::from_str(payload).ok()? {
        SelectMessage::Open {
            id,
            x,
            y,
            width,
            options,
        } => BrowserEvent::SelectOpen {
            id,
            x,
            y,
            width,
            options: options
                .into_iter()
                .map(|o| SelectOption {
                    value: o.value,
                    label: o.label,
                    selected: o.selected.then_some(true),
                    disabled: o.disabled.then_some(true),
                })
                .collect(),
        },
        SelectMessage::Close { id } => BrowserEvent::SelectClose { id },
    })
}

/// Script for the page's main world: sets the value and fires `input` then
/// `change`, as a real pick would. `None` value only releases the marker.
pub(crate) fn pick_script(id: &str, value: Option<&str>) -> String {
    let id = serde_json::to_string(id).unwrap_or_default();
    let value = serde_json::to_string(&value).unwrap_or_default();
    format!("({PICK_JS})({id},{value})")
}

#[cfg(test)]
#[path = "select_tests.rs"]
mod tests;
