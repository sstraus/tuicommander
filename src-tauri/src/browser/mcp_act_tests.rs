use super::*;

// Catches: a chord parsed with the wrong modifier bits or key (Control+Shift+a becoming Shift+a).
#[test]
fn key_specs_split_modifiers_and_key() {
    assert_eq!(key_spec("Enter"), ("Enter".into(), "Enter".into(), 0));
    assert_eq!(
        key_spec("Control+Shift+a"),
        ("a".into(), "KeyA".into(), 2 | 8)
    );
    assert_eq!(key_spec("Meta+1"), ("1".into(), "Digit1".into(), 4));
    assert_eq!(
        key_spec("Alt+ArrowDown"),
        ("ArrowDown".into(), "ArrowDown".into(), 1)
    );
    assert_eq!(key_spec("Control++"), ("+".into(), String::new(), 2));
}

// Catches: type/fill/press/insert_text escaping the user-typing arbitration (or a mouse action being refused by it).
#[test]
fn only_keyboard_actions_give_way_to_the_user() {
    for action in ["fill", "type", "press", "insert_text"] {
        assert!(is_keyboard(action), "{action}");
    }
    for action in [
        "click",
        "hover",
        "scroll",
        "wait",
        "upload",
        "select_option",
        "check",
        "mouse",
    ] {
        assert!(!is_keyboard(action), "{action}");
    }
}
