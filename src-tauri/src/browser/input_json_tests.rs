use super::input_tests::run;
use super::*;

#[test]
fn every_frontend_json_variant_parses_to_its_ui_input() {
    // Catches: a frontend event rejected or mis-tagged (browserClient.ts is the contract).
    let cases: [(&str, UiInput); 12] = [
        (
            r#"{"type":"pointer","kind":"down","x":1.5,"y":2,"button":"back","buttons":8,"clicks":2,"mods":4}"#,
            UiInput::Pointer {
                kind: PointerKind::Down,
                x: 1.5,
                y: 2.0,
                button: Button::Back,
                buttons: 8,
                clicks: 2,
                mods: 4,
            },
        ),
        (
            r#"{"type":"pointer","kind":"leave","x":0,"y":0,"button":"none","buttons":0,"clicks":0,"mods":0}"#,
            UiInput::Pointer {
                kind: PointerKind::Leave,
                x: 0.0,
                y: 0.0,
                button: Button::None,
                buttons: 0,
                clicks: 0,
                mods: 0,
            },
        ),
        (
            r#"{"type":"wheel","x":1,"y":2,"dx":3,"dy":-4,"mods":2}"#,
            UiInput::Wheel {
                x: 1.0,
                y: 2.0,
                dx: 3.0,
                dy: -4.0,
                mode: WheelMode::Pixel,
                mods: 2,
            },
        ),
        (
            r#"{"type":"key","kind":"up","key":"a","code":"KeyA","repeat":true,"mods":8}"#,
            UiInput::Key {
                kind: KeyKind::Up,
                key: "a".into(),
                code: "KeyA".into(),
                repeat: true,
                mods: 8,
            },
        ),
        (
            r#"{"type":"ime","text":"にほ","done":false}"#,
            UiInput::Ime {
                text: "にほ".into(),
                done: false,
            },
        ),
        (r#"{"type":"copy"}"#, UiInput::Copy),
        (r#"{"type":"cut"}"#, UiInput::Cut),
        (
            r#"{"type":"paste","text":"hi"}"#,
            UiInput::Paste { text: "hi".into() },
        ),
        (
            r#"{"type":"context_menu","x":3,"y":4}"#,
            UiInput::ContextMenu { x: 3.0, y: 4.0 },
        ),
        (
            r#"{"type":"select_pick","id":"s1","value":null}"#,
            UiInput::SelectPick {
                id: "s1".into(),
                value: None,
            },
        ),
        (
            r#"{"type":"dialog_reply","id":"d1","accept":true}"#,
            UiInput::DialogReply {
                id: "d1".into(),
                accept: true,
                text: None,
            },
        ),
        (
            r#"{"type":"dialog_reply","id":"d2","accept":false,"text":"x"}"#,
            UiInput::DialogReply {
                id: "d2".into(),
                accept: false,
                text: Some("x".into()),
            },
        ),
    ];
    for (json, want) in cases {
        assert_eq!(
            serde_json::from_str::<UiInput>(json).unwrap(),
            want,
            "{json}"
        );
    }
    assert!(serde_json::from_str::<UiInput>(r#"{"type":"pointer","kind":"sideways"}"#).is_err());
}

#[test]
fn select_pick_and_dialog_reply_pass_through_as_actions() {
    let steps = run(
        UiInput::SelectPick {
            id: "s".into(),
            value: Some("v".into()),
        },
        false,
    );
    assert_eq!(
        steps,
        vec![Step::Action(Action::SelectPick {
            id: "s".into(),
            value: Some("v".into())
        })]
    );
    let steps = run(
        UiInput::DialogReply {
            id: "d".into(),
            accept: true,
            text: None,
        },
        false,
    );
    assert_eq!(
        steps,
        vec![Step::Action(Action::DialogReply {
            id: "d".into(),
            accept: true,
            text: None
        })]
    );
}
