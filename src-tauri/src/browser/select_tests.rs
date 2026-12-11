use super::*;

// Catches: the options reaching the UI without the value/selected state it needs to draw the list.
#[test]
fn an_open_message_becomes_a_select_open_event() {
    let payload = r#"{"kind":"open","id":"s1","x":10,"y":42.5,"width":200,
        "options":[{"value":"a","label":"A","selected":true,"disabled":false},{"value":"b","label":"B","disabled":true}]}"#;
    let Some(BrowserEvent::SelectOpen {
        id,
        y,
        width,
        options,
        ..
    }) = event_for(payload)
    else {
        panic!("expected select_open");
    };
    assert_eq!((id.as_str(), y, width), ("s1", 42.5, 200.0));
    assert_eq!(options[0].selected, Some(true));
    assert_eq!(options[0].disabled, None);
    assert_eq!(options[1].disabled, Some(true));
}

// Catches: page-controlled junk on the binding becoming an event (or a panic).
#[test]
fn malformed_payloads_are_ignored() {
    assert!(event_for("not json").is_none());
    assert!(event_for(r#"{"kind":"explode"}"#).is_none());
}

#[test]
fn a_close_message_becomes_select_close() {
    assert_eq!(
        event_for(r#"{"kind":"close","id":"s2"}"#),
        Some(BrowserEvent::SelectClose { id: "s2".into() })
    );
}

// Catches: the value set without an `input`/`change` event, so frameworks never see the pick;
// and an id/value that breaks out of the script string.
#[test]
fn the_pick_script_fires_input_then_change_and_escapes_its_arguments() {
    let script = pick_script("s1", Some("x\"); alert(1); (\""));
    assert!(
        script.contains("'input'") && script.contains("'change'"),
        "{script}"
    );
    assert!(script.find("'input'") < script.find("'change'"));
    assert!(script.contains(r#""x\"); alert(1); (\"""#), "{script}");
    assert!(pick_script("s1", None).ends_with(r#"("s1",null)"#));
}
