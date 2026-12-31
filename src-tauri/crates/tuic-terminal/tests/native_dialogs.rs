//! Real output-only native dialog recordings, with original chunk boundaries.
use tuic_terminal::{
    chrome::{find_chrome_cutoff, find_input_box_prompt_row},
    output_parser::{
        OutputParser, ParsedEvent, parse_choice_prompt, parse_claude_ask_user_question,
    },
    pty_capture::decode_capture,
    terminal_grid::TerminalGrid,
    vt_log::ChangedRow,
};

fn replay(bytes: &[u8]) -> (Vec<String>, Vec<ParsedEvent>) {
    let capture = decode_capture(bytes).unwrap();
    let (height, width) = capture.geometry.expect("recorded terminal geometry");
    let mut grid = TerminalGrid::new(height, width, 10000);
    let mut parser = OutputParser::new();
    let mut events = Vec::new();
    for record in capture.records {
        let changed = grid.process(&record.data);
        events.extend(parser.parse_clean_lines(&changed, true));
    }
    let rows = grid.screen_text_rows();
    // The full-screen fallback must recognize the opening frame, without silence.
    let frame = rows
        .iter()
        .enumerate()
        .map(|(row_index, text)| ChangedRow {
            row_index,
            text: text.clone(),
        })
        .collect::<Vec<_>>();
    events.extend(parser.parse_clean_lines(&frame, true));
    (rows, events)
}

const QUESTIONS: [&[u8]; 2] = [
    include_bytes!("../../../src/fixtures/agent_prompts/claude-2.1.339-native-question-3667.tcap"),
    include_bytes!("../../../src/fixtures/agent_prompts/claude-2.1.358-native-question-3667.tcap"),
];
const PERMISSIONS: [&[u8]; 2] = [
    include_bytes!(
        "../../../src/fixtures/agent_prompts/claude-2.1.339-native-permission-3667.tcap"
    ),
    include_bytes!(
        "../../../src/fixtures/agent_prompts/claude-2.1.358-native-permission-3667.tcap"
    ),
];

#[test]
fn real_question_captures_emit_question_and_keep_mobile_options() {
    let actual = QUESTIONS.map(|bytes| {
        let (rows, events) = replay(bytes);
        let question = events.iter().find_map(|event| match event {
            ParsedEvent::Question {
                prompt_text,
                confident: true,
            } => Some(prompt_text.clone()),
            _ => None,
        });
        let choices = match parse_claude_ask_user_question(&rows) {
            Some(ParsedEvent::ChoicePrompt { title, options, .. }) => Some((
                title,
                options
                    .into_iter()
                    .map(|o| (o.key, o.label))
                    .collect::<Vec<_>>(),
            )),
            _ => None,
        };
        (
            question,
            choices,
            find_chrome_cutoff(&rows),
            find_input_box_prompt_row(&rows),
        )
    });
    let expected = (
        Some("Which color do you choose: Red or Blue?".into()),
        Some((
            "Which color do you choose: Red or Blue?".into(),
            vec![
                ("1".into(), "Red".into()),
                ("2".into(), "Blue".into()),
                ("3".into(), "Type something else".into()),
            ],
        )),
        None,
        None,
    );
    assert_eq!(actual, [expected.clone(), expected]);
}

#[test]
fn real_permission_captures_expose_answer_keys_and_keep_mobile_controls() {
    let actual = PERMISSIONS.map(|bytes| {
        let (rows, _) = replay(bytes);
        let choice = match parse_choice_prompt(&rows) {
            Some(ParsedEvent::ChoicePrompt {
                title,
                options,
                dismiss_key,
                amend_key,
                ..
            }) => Some((
                title,
                options
                    .into_iter()
                    .map(|o| (o.key, o.label, o.destructive))
                    .collect::<Vec<_>>(),
                dismiss_key,
                amend_key,
            )),
            _ => None,
        };
        (choice, find_chrome_cutoff(&rows))
    });
    let expected = (
        Some((
            "Do you want to proceed?".into(),
            vec![
                ("1".into(), "Yes".into(), false),
                ("2".into(), "No".into(), true),
            ],
            Some("cancel".into()),
            Some("amend".into()),
        )),
        None,
    );
    assert_eq!(actual, [expected.clone(), expected]);
}

fn question_prompts(rows: &[String]) -> Vec<String> {
    let changed = rows
        .iter()
        .enumerate()
        .map(|(row_index, text)| ChangedRow {
            row_index,
            text: text.clone(),
        })
        .collect::<Vec<_>>();
    OutputParser::new()
        .parse_clean_lines(&changed, true)
        .into_iter()
        .filter_map(|event| match event {
            ParsedEvent::Question { prompt_text, .. } => Some(prompt_text),
            _ => None,
        })
        .collect()
}

#[test]
fn native_frames_reject_transcript_copies_and_a_composer_below() {
    for bytes in QUESTIONS.into_iter().chain(PERMISSIONS) {
        let (rows, _) = replay(bytes);
        for prefix in ["  ", "> ", "+ ", "- ", "    "] {
            let copy = rows
                .iter()
                .map(|row| format!("{prefix}{row}"))
                .collect::<Vec<_>>();
            assert!(
                parse_claude_ask_user_question(&copy).is_none(),
                "prefix {prefix:?}"
            );
            assert!(parse_choice_prompt(&copy).is_none(), "prefix {prefix:?}");
            assert_eq!(
                question_prompts(&copy),
                Vec::<String>::new(),
                "prefix {prefix:?}"
            );
            assert_eq!(
                tuic_terminal::output_parser::ink_dialog_footer(&copy),
                None,
                "prefix {prefix:?}"
            );
        }
        let mut code = vec!["```text".into()];
        code.extend(rows.clone());
        code.push("```".into());
        assert!(parse_claude_ask_user_question(&code).is_none());
        assert!(parse_choice_prompt(&code).is_none());
        assert_eq!(question_prompts(&code), Vec::<String>::new());
        assert_eq!(tuic_terminal::output_parser::ink_dialog_footer(&code), None);
        let mut draft = rows;
        draft.extend(["─".repeat(120), "❯ live draft".into(), "─".repeat(120)]);
        assert!(parse_claude_ask_user_question(&draft).is_none());
        assert_eq!(
            tuic_terminal::output_parser::ink_dialog_footer(&draft),
            None
        );
        assert_eq!(find_input_box_prompt_row(&draft), Some(41));
    }
}

#[test]
fn permission_footer_orders_and_wrapped_labels_preserve_answer_keys() {
    let (mut rows, _) = replay(PERMISSIONS[1]);
    let no = rows.iter().position(|row| row.trim() == "2. No").unwrap();
    rows.insert(no, "      /Users/me/project".into());
    let yes = rows
        .iter_mut()
        .find(|row| row.trim() == "❯ 1. Yes")
        .unwrap();
    *yes = " ❯ 1. Yes, and don't ask again for commands in".into();
    let footer = rows
        .iter()
        .position(|row| row.contains("tab to amend"))
        .unwrap();
    for text in [
        " Esc to cancel · Tab to amend",
        " tab to amend · esc to cancel",
        " Esc to cancel · ctrl+x r to report unwanted prompt · Tab to amend",
    ] {
        rows[footer] = text.into();
        let Some(ParsedEvent::ChoicePrompt {
            options,
            dismiss_key,
            amend_key,
            ..
        }) = parse_choice_prompt(&rows)
        else {
            panic!("missing choices: {text}")
        };
        assert_eq!(
            options
                .iter()
                .map(|o| (o.key.as_str(), o.label.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (
                    "1",
                    "Yes, and don't ask again for commands in /Users/me/project"
                ),
                ("2", "No")
            ]
        );
        assert_eq!(
            (dismiss_key.as_deref(), amend_key.as_deref()),
            (Some("cancel"), Some("amend"))
        );
        assert_eq!(find_chrome_cutoff(&rows), None);
    }
}

// Catches: only the Bash title is accepted, so file and fetch approvals lose
// their buttons. Derived from the real frame; the create title and indented
// footer are the layout in docs/architecture/agents/claude-code.md.
#[test]
fn permission_frames_with_other_titles_expose_answer_keys() {
    for title in [
        "Do you want to create notes.txt?",
        "Do you want to allow Claude to fetch this content?",
    ] {
        for footer in [
            " Esc to cancel · Tab to amend",
            " tab to amend · esc to cancel",
        ] {
            let (mut rows, _) = replay(PERMISSIONS[1]);
            for row in &mut rows {
                if row.trim() == "Do you want to proceed?" {
                    *row = format!(" {title}");
                } else if row.contains("tab to amend") {
                    *row = footer.into();
                }
            }
            let Some(ParsedEvent::ChoicePrompt {
                title: actual,
                options,
                ..
            }) = parse_choice_prompt(&rows)
            else {
                panic!("missing choices: {title} / {footer}")
            };
            assert_eq!(actual, title);
            assert_eq!(
                options.iter().map(|o| o.key.as_str()).collect::<Vec<_>>(),
                ["1", "2"]
            );
            assert_eq!(find_chrome_cutoff(&rows), None, "{title} / {footer}");
        }
    }
}

// Catches: one fence left in clipped tool output above the dialog hides it.
#[test]
fn unpaired_fence_in_transcript_does_not_hide_an_open_question() {
    for bytes in QUESTIONS {
        let (mut rows, _) = replay(bytes);
        rows.insert(3, "     ```bash".into());
        assert!(parse_claude_ask_user_question(&rows).is_some());
        assert_eq!(find_chrome_cutoff(&rows), None);
    }
}

// Catches: contextual footer actions must not remove permission answer keys.
#[test]
fn extra_permission_footer_actions_preserve_answer_keys() {
    let (mut rows, _) = replay(PERMISSIONS[1]);
    let footer = rows
        .iter()
        .position(|row| row.contains("tab to amend"))
        .unwrap();
    for text in [
        " Esc to cancel · ctrl+h to show help · Tab to amend",
        " Esc to cancel · ctrl+h to show help · Tab to amend · ctrl+x r to report unwanted prompt",
    ] {
        rows[footer] = text.into();
        let Some(ParsedEvent::ChoicePrompt {
            options,
            dismiss_key,
            amend_key,
            ..
        }) = parse_choice_prompt(&rows)
        else {
            panic!("missing choices: {text}")
        };
        assert_eq!(
            options
                .iter()
                .map(|o| (o.key.as_str(), o.label.as_str()))
                .collect::<Vec<_>>(),
            [("1", "Yes"), ("2", "No")]
        );
        assert_eq!(
            (dismiss_key.as_deref(), amend_key.as_deref()),
            (Some("cancel"), Some("amend"))
        );
        assert_eq!(find_chrome_cutoff(&rows), None);
    }
}

#[derive(Debug, PartialEq, serde::Deserialize)]
struct RecordedAnswer {
    title: String,
    options: Vec<(String, String)>,
    selection_mode: Option<tuic_terminal::output_parser::ChoiceSelectionMode>,
    dismiss_key: Option<String>,
    amend_key: Option<String>,
}

fn assert_recorded_form(
    bytes: &[u8],
    expected: &str,
    kind: tuic_terminal::native_dialog::DialogKind,
) {
    let expected: RecordedAnswer = serde_json::from_str(expected).unwrap();
    let (rows, _) = replay(bytes);
    let frame = tuic_terminal::native_dialog::read_native_dialog(&rows)
        .unwrap_or_else(|| panic!("missing native frame: {rows:#?}"));
    assert_eq!(frame.kind, kind);
    let event = match kind {
        tuic_terminal::native_dialog::DialogKind::Question => parse_claude_ask_user_question(&rows),
        tuic_terminal::native_dialog::DialogKind::Permission
        | tuic_terminal::native_dialog::DialogKind::Elicitation => parse_choice_prompt(&rows),
    };
    let Some(ParsedEvent::ChoicePrompt {
        title,
        options,
        selection_mode,
        dismiss_key,
        amend_key,
    }) = event
    else {
        panic!("missing native answers: {rows:#?}")
    };
    assert_eq!(
        RecordedAnswer {
            title,
            options: options
                .into_iter()
                .map(|option| (option.key, option.label))
                .collect(),
            selection_mode,
            dismiss_key,
            amend_key,
        },
        expected
    );
    assert_eq!(find_chrome_cutoff(&rows), None);
    assert_eq!(find_input_box_prompt_row(&rows), None);
    for prefix in ["  ", "> ", "+ ", "- "] {
        let copy = rows
            .iter()
            .map(|row| format!("{prefix}{row}"))
            .collect::<Vec<_>>();
        assert_eq!(
            tuic_terminal::native_dialog::read_native_dialog(&copy).map(|frame| frame.kind),
            None
        );
    }
    let mut draft = rows;
    draft.extend(["─".repeat(120), "❯ live draft".into(), "─".repeat(120)]);
    assert_eq!(
        tuic_terminal::native_dialog::read_native_dialog(&draft).map(|frame| frame.kind),
        None
    );
}

macro_rules! recorded_form {
    ($name:ident, $form:literal, $kind:ident) => {
        #[test]
        fn $name() {
            assert_recorded_form(
                include_bytes!(concat!(
                    "../../../src/fixtures/agent_prompts/claude-2.1.358-native-",
                    $form,
                    "-3674.tcap"
                )),
                include_str!(concat!(
                    "../../../src/fixtures/agent_prompts/claude-2.1.358-native-",
                    $form,
                    "-3674.expected.json"
                )),
                tuic_terminal::native_dialog::DialogKind::$kind,
            );
        }
    };
}

// Catches: the switch-question action and tabbed Ask header hide the active question.
recorded_form!(
    real_multi_question_exposes_active_answers,
    "multi-question",
    Question
);
// Catches: a toggle footer is rejected or checkbox answers are sent as single-choice submissions.
recorded_form!(
    real_multi_select_keeps_toggle_answer_keys,
    "multi-select",
    Question
);
// Catches: the separator scrolls offscreen and visible scroll-marked options lose navigation.
recorded_form!(
    real_clipped_dialog_keeps_native_navigation,
    "clipped",
    Question
);
// Catches: a file diff or session-mode hint is mistaken for the approval title or label.
recorded_form!(
    real_create_permission_keeps_answer_keys,
    "create",
    Permission
);
// Catches: a confirm/cancel footer without amend hides the fetch approval.
recorded_form!(real_fetch_permission_keeps_answer_keys, "fetch", Permission);
// Catches: checkbox state is lost after the real CLI accepts a numbered toggle.
recorded_form!(
    real_multi_select_keeps_checked_answer_labels,
    "multi-select-checked",
    Question
);

// Catches: the checked glyph is lost when the checked option also has the cursor.
recorded_form!(
    real_multi_select_enter_keeps_checked_answer_labels,
    "multi-select-option-enter",
    Question
);
// Catches: an unnumbered selected Submit row or its confirm footer hides the dialog.
recorded_form!(
    real_multi_select_submit_row_keeps_answer_controls,
    "multi-select-submit-row",
    Question
);

// Catches: the Submit cursor is reported on option 1, so Submit answers moves away from Submit.
#[test]
fn real_multi_select_submit_row_highlights_no_numbered_option() {
    let (rows, _) = replay(include_bytes!(
        "../../../src/fixtures/agent_prompts/claude-2.1.358-native-multi-select-submit-row-3674.tcap"
    ));
    let Some(ParsedEvent::ChoicePrompt { options, .. }) = parse_claude_ask_user_question(&rows)
    else {
        panic!("missing native answers: {rows:#?}")
    };
    assert_eq!(
        options.iter().map(|o| o.highlighted).collect::<Vec<_>>(),
        [false; 4]
    );
}

// Catches: the labelled closing rule hiding a live multiline Bash permission.
#[test]
fn captured_multiline_bash_permission_keeps_choices_above_closing_rule() {
    let capture = decode_capture(include_bytes!(
        "../../../src/fixtures/agent_prompts/claude-2.1.358-bash-multiline-3753.tcap"
    ))
    .unwrap();
    let (height, width) = capture.geometry.unwrap();
    let mut grid = TerminalGrid::new(height, width, 10000);
    for (index, record) in capture.records.iter().enumerate() {
        // TCAP records bytes, not resizes. Log 250 records this geometry before
        // the complete redraw at record 334 (see the fixture provenance).
        if index == 334 {
            grid.resize_with_mode(37, 132, alacritty_terminal::grid::ReflowMode::None);
        }
        if record.direction == tuic_terminal::pty_capture::CaptureDirection::Output {
            grid.process(&record.data);
        }
    }
    let rows = grid.screen_text_rows();
    let footer = rows
        .iter()
        .position(|row| row.contains("tab to amend"))
        .unwrap();
    let read = |rows: &[String]| {
        parse_choice_prompt(rows).map(|event| match event {
            ParsedEvent::ChoicePrompt {
                title,
                options,
                dismiss_key,
                amend_key,
                ..
            } => (
                title,
                options
                    .into_iter()
                    .map(|option| (option.key, option.label))
                    .collect::<Vec<_>>(),
                dismiss_key,
                amend_key,
            ),
            other => panic!("expected choices, got {other:?}"),
        })
    };
    let expected = Some((
        "Do you want to proceed?".into(),
        vec![
            ("1".into(), "Yes".into()),
            ("2".into(), "Yes, and don’t ask again for: python3 *".into()),
            (
                "3".into(),
                "Yes, and switch to auto mode · auto mode handles these prompts for you".into(),
            ),
            ("4".into(), "No".into()),
        ],
        Some("cancel".into()),
        Some("amend".into()),
    ));
    // Same command box, option punctuation, footer and height, without its rule.
    assert_eq!(read(&rows[..=footer]), expected);
    assert_eq!(read(&rows), expected, "captured screen: {rows:#?}");
    for suffix in [
        "❯ write a reply",
        "Sonnet · custom status",
        "ordinary output",
    ] {
        let mut stale = rows.clone();
        stale.push(suffix.into());
        assert_eq!(
            read(&stale),
            None,
            "content below owns the screen: {suffix}"
        );
    }
    let mut missing_footer = rows.clone();
    missing_footer[footer].clear();
    assert_eq!(read(&missing_footer), None);
}

// Catches: accepting the closing rule below a question revives a form that is
// gone, quoted in the output, or above a composer.
#[test]
fn question_above_a_closing_rule_needs_an_open_form_that_owns_the_screen() {
    let capture = decode_capture(include_bytes!(
        "../../../src/fixtures/agent_prompts/claude-2.1.358-multi-question-closing-rule-3767.tcap"
    ))
    .unwrap();
    let (height, width) = capture.geometry.unwrap();
    let mut grid = TerminalGrid::new(height, width, 10000);
    let mut screens = Vec::new();
    for record in &capture.records {
        match record.direction {
            tuic_terminal::pty_capture::CaptureDirection::Output => {
                grid.process(&record.data);
            }
            tuic_terminal::pty_capture::CaptureDirection::Input => {
                screens.push(grid.screen_text_rows())
            }
            tuic_terminal::pty_capture::CaptureDirection::Reply => {}
        }
    }
    let open = |rows: &[String]| parse_claude_ask_user_question(rows).is_some();
    // The first recorded Enter answers a Bash permission, the others the form.
    assert_eq!(
        screens.iter().map(|rows| open(rows)).collect::<Vec<_>>(),
        [false, true, true, true, true]
    );
    assert!(!open(&grid.screen_text_rows()), "submitted form");
    for rows in &screens[1..] {
        let end = rows.iter().rposition(|row| !row.is_empty()).unwrap() + 1;
        for prefix in ["  ", "> ", "+ ", "- "] {
            let quoted = rows
                .iter()
                .map(|row| format!("{prefix}{row}"))
                .collect::<Vec<_>>();
            assert!(!open(&quoted), "quoted with {prefix:?}");
        }
        for below in ["❯", "❯ live draft", "Sonnet · custom status", "output"] {
            let mut stale = rows[..end].to_vec();
            stale.extend([below.into(), "─".repeat(120)]);
            assert!(!open(&stale), "{below:?} below the closing rule");
        }
    }
}
