use super::*;

/// Catches: the `error` string carrying the generic oneOf text, so a caller on the CLI
/// fallback (which prints only `error`) cannot learn that html or url is required.
#[test]
fn ui_tab_without_html_or_url_names_both_alternatives() {
    let error = validate(
        "ui",
        &json!({"action":"tab","id":"a","title":"b","path":"/x.md"}),
    )
    .unwrap();
    let text = error["error"].as_str().unwrap();
    assert!(text.contains("html") && text.contains("url"), "{text}");
    assert!(text.contains("exactly one"), "{text}");
    assert!(!text.contains("oneOf"), "{text}");
}

/// Catches: the `error` string naming only the first missing field, so the caller repairs
/// one field per round trip.
#[test]
fn ui_tab_without_anything_names_every_missing_field() {
    let error = validate("ui", &json!({"action":"tab"})).unwrap();
    let text = error["error"].as_str().unwrap();
    for field in ["id", "title", "html", "url"] {
        assert!(text.contains(field), "{field} missing from: {text}");
    }
}

/// Catches: anyOf alternatives rendered as "exactly one" (ui confirm accepts both).
#[test]
fn ui_confirm_without_title_or_proposal_says_at_least_one() {
    let error = validate("ui", &json!({"action":"confirm"})).unwrap();
    let text = error["error"].as_str().unwrap();
    assert!(text.contains("at least one of"), "{text}");
    assert!(
        text.contains("title") && text.contains("proposalId"),
        "{text}"
    );
}

/// Catches: the required field per action drifting between description, schema and handler,
/// so `voice speak` without text reaches the handler instead of naming the field.
#[test]
fn voice_speak_without_text_names_the_missing_field() {
    let error = validate("voice", &json!({"action":"speak"})).unwrap();
    let text = error["error"].as_str().unwrap();
    assert!(text.contains("text"), "{text}");
    assert!(validate("voice", &json!({"action":"speak","text":"hello"})).is_none());
    assert!(validate("voice", &json!({"action":"status"})).is_none());
}
