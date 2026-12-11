use super::*;

fn browser_tab(id: u64, event: Value) -> AppEvent {
    AppEvent::BrowserTab { tab_id: id, event }
}

// Catches: a popup opened by the action missing from the effects (the agent never learns about the new tab).
#[test]
fn a_popup_is_reported_as_a_new_tab_with_its_opener() {
    let mut effects = Effects::default();
    let mut loading = false;
    effects.take(
        1,
        &browser_tab(1, json!({"type":"popup","tabId":"2","url":"http://x/"})),
        &mut loading,
    );
    assert_eq!(
        effects.new_tabs,
        vec![json!({"tab_id":"2","url":"http://x/","opener":"1"})]
    );
}

// Catches: another tab's events leaking into this action's effects.
#[test]
fn events_of_other_tabs_are_ignored() {
    let mut effects = Effects::default();
    let mut loading = false;
    effects.take(
        1,
        &browser_tab(2, json!({"type":"dialog","id":"d1"})),
        &mut loading,
    );
    assert!(effects.dialog.is_none());
}

// Catches: reporting a page as settled while a navigation is still loading.
#[test]
fn loading_follows_the_navigated_events() {
    let mut effects = Effects::default();
    let mut loading = false;
    effects.take(
        1,
        &browser_tab(1, json!({"type":"navigated","loading":true})),
        &mut loading,
    );
    assert!(loading);
    effects.take(
        1,
        &browser_tab(1, json!({"type":"navigated","loading":false})),
        &mut loading,
    );
    assert!(!loading);
}

// Catches: progress ticks flooding the effects with one entry per chunk.
#[test]
fn only_started_and_completed_downloads_are_reported() {
    let mut effects = Effects::default();
    let mut loading = false;
    for state in ["started", "progress", "progress", "completed"] {
        effects.take(
            1,
            &browser_tab(
                1,
                json!({"type":"download","state":state,"filename":"f","path":null}),
            ),
            &mut loading,
        );
    }
    assert_eq!(effects.downloads.len(), 2);
}
