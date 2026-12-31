/// Catches: wrapped approval labels dropping the question, context and native hotkeys.
#[tokio::test]
async fn captured_codex_wrapped_approval_reaches_chat_controls() {
    let mut first_prompt = None;
    let mut navigated = false;
    let mut approved = false;
    replay_native_question(
        "codex-0.179.0-wrapped-approval-3630.tcap",
        "codex",
        |record, session| {
            if record.direction == crate::pty_capture::CaptureDirection::Input {
                navigated |= first_prompt.is_some();
                approved |= record.data == b"y";
            }
            if !navigated {
                if first_prompt.is_none() {
                    first_prompt = session
                        .choice_prompt
                        .as_ref()
                        .filter(|prompt| {
                            prompt
                                .title
                                .starts_with("Would you like to run the following command?")
                        })
                        .cloned();
                }
                if first_prompt.is_some() {
                    assert!(
                        session.awaiting_input && session.choice_prompt.is_some(),
                        "approval lost its controls before navigation at {}us: {session:?}",
                        record.elapsed_us
                    );
                }
            }
        },
    );
    let prompt = first_prompt.expect("real wrapped approval must export Chat controls");
    assert_eq!(
        prompt.title,
        "Would you like to run the following command?\n\nEnvironment: local\n\nReason: Check the native command approval UI.\n\n$ printf\n'TUIC_APPROVAL_3630_abcdefghijklmnopqrstuvwxyz_abcdefghijklmnopqrstuvwxyz_ab\ncdefghijklmnopqrstuvwxyz'"
    );
    assert_eq!(
        prompt
            .options
            .iter()
            .map(|option| (
                option.key.as_str(),
                option.label.as_str(),
                option.hint.as_deref(),
                option.destructive
            ))
            .collect::<Vec<_>>(),
        vec![
            ("y", "Yes, proceed", Some("y"), false),
            (
                "p",
                "Yes, and don't ask again for commands that start with `printf TUIC_APPROVAL_3630_abcdefghijklmnopqrstuvwxyz_abcdefghijklmnopqrstuvwxyz_ab cdefghijklmnopqrstuvwxyz`",
                Some("p"),
                false
            ),
            (
                "esc",
                "No, and tell Codex what to do differently",
                Some("esc"),
                true
            ),
        ]
    );
    assert_eq!(prompt.dismiss_key.as_deref(), Some("cancel"));
    assert!(
        approved,
        "trusted Chat approval must write the native y key"
    );
}

/// Catches: enforced Codex command approvals losing options behind command metadata.
#[tokio::test]
async fn captured_codex_enforced_approval_reaches_answer_controls() {
    let mut refused = 0;
    let mut final_awaiting = false;
    replay_native_question(
        "codex-enforced-approval-2026.tcap",
        "codex",
        |record, session| {
            if record.direction == crate::pty_capture::CaptureDirection::Input
                && record.data == b"3"
            {
                assert!(session.awaiting_input && session.question_confident);
                let prompt = session
                    .choice_prompt
                    .as_ref()
                    .expect("enforced approval must export options");
                assert_eq!(
                    prompt.title,
                    "Would you like to run the following command?\n\nEnvironment: local\n\nReason: Allow this CLI approval probe?\n\n$ printf TUIC_APPROVAL_PROBE"
                );
                assert_eq!(prompt.options.len(), 3);
                assert_eq!(prompt.options[0].label, "Yes, proceed");
                assert_eq!(
                    prompt.options[2].label,
                    "No, and tell Codex what to do differently"
                );
                assert_eq!(
                    prompt.selection_mode, None,
                    "captured 3 cancels without Enter"
                );
                refused += 1;
            }
            final_awaiting = session.awaiting_input;
        },
    );
    assert_eq!(refused, 1);
    assert!(!final_awaiting, "refused enforced command must retract");
}

/// Catches: the real /plan question keeping an OSC title or no controls in SessionState.
#[tokio::test]
async fn captured_codex_plan_question_reaches_answer_controls() {
    let mut canceled = false;
    replay_native_question(
        "codex-plan-question-20261019-real.tcap",
        "codex",
        |record, session| {
            if record.direction == crate::pty_capture::CaptureDirection::Input
                && record.data == b"\x03"
            {
                assert!(session.awaiting_input && session.question_confident);
                assert_eq!(session.question_text.as_deref(), Some("Pick a colour"));
                let prompt = session
                    .choice_prompt
                    .as_ref()
                    .expect("native /plan answer controls");
                assert_eq!(prompt.title, "Pick a colour");
                assert_eq!(
                    prompt
                        .options
                        .iter()
                        .map(|o| o.label.as_str())
                        .collect::<Vec<_>>(),
                    ["Red", "Green", "Blue", "None of the above"]
                );
                canceled = true;
            }
        },
    );
    assert!(canceled, "capture includes the real question before Ctrl+C");
}

/// Catches: an unanswered enforced approval losing awaiting or its three controls on repaint.
#[tokio::test]
async fn captured_codex_approval_once_retires_native_controls() {
    let mut opened = false;
    let mut answered = false;
    let mut repaints = 0;
    let mut final_choices = false;
    replay_native_question(
        "codex-enforced-open-2075.tcap",
        "codex",
        |record, session| {
            if session.choice_prompt.is_some() && !answered {
                opened = true;
            }
            if opened && !answered {
                assert!(
                    session.awaiting_input && session.question_confident,
                    "open approval lost awaiting at {}us: {session:?}",
                    record.elapsed_us
                );
                let prompt = session
                    .choice_prompt
                    .as_ref()
                    .expect("open approval lost native controls");
                assert_eq!(prompt.options.len(), 3);
                repaints += 1;
                if record.direction == crate::pty_capture::CaptureDirection::Input {
                    assert_eq!(
                        record.data, b"1",
                        "only approve-once follows the open interval"
                    );
                    answered = true;
                }
            }
            final_choices = session.choice_prompt.is_some();
        },
    );
    assert!(opened, "real approval must export native controls");
    assert!(repaints > 2, "capture must include unanswered repaints");
    assert!(answered, "capture must include the real approve-once key");
    assert!(
        !final_choices,
        "approval must retire after the command runs"
    );
}

/// Catches: a late hook-idle clearing an unanswered native approval and its three controls.
#[tokio::test]
async fn codex_enforced_approval_stays_awaiting_without_answer() {
    let mut opened = false;
    let mut repaints = 0;
    replay_native_question(
        "codex-enforced-hook-idle-2075.tcap",
        "codex",
        |record, session| {
            opened |= session.choice_prompt.is_some();
            if opened {
                assert_eq!(
                    record.direction,
                    crate::pty_capture::CaptureDirection::Output,
                    "no input follows the real open approval"
                );
                assert!(
                    session.awaiting_input && session.question_confident,
                    "unanswered approval lost awaiting at {}us: {session:?}",
                    record.elapsed_us
                );
                assert_eq!(
                    session
                        .choice_prompt
                        .as_ref()
                        .expect("unanswered approval lost choices")
                        .options
                        .len(),
                    3
                );
                repaints += 1;
            }
        },
    );
    assert!(opened);
    assert!(
        repaints > 100,
        "real capture includes three minutes without an answer"
    );
}

/// Catches: the first narrow /plan question remaining Idle without named controls.
#[tokio::test]
async fn captured_codex_first_plan_question_exports_choices() {
    let mut final_state = None;
    let mut opened = false;
    let mut delayed_idle = false;
    replay_native_question(
        "codex-first-plan-narrow-2094.tcap",
        "codex",
        |record, session| {
            opened |= session.choice_prompt.is_some();
            if opened {
                assert!(
                    session.awaiting_input && session.choice_prompt.is_some(),
                    "unanswered first question lost Input at {}us",
                    record.elapsed_us
                );
                delayed_idle |= record
                    .data
                    .windows(b"state=idle".len())
                    .any(|bytes| bytes == b"state=idle");
            }
            final_state = Some(session.clone());
        },
    );
    let session = final_state.expect("real first-question capture has output");
    assert!(
        session.awaiting_input && session.question_confident,
        "first native question must be Input, not Idle: {session:?}"
    );
    let prompt = session
        .choice_prompt
        .expect("first question exports controls");
    assert_eq!(prompt.title, "Pick a colour?");
    assert_eq!(
        prompt
            .options
            .iter()
            .map(|option| option.label.as_str())
            .collect::<Vec<_>>(),
        ["Red", "Green", "Blue", "None of the above"]
    );
    assert_eq!(prompt.options[0].hint.as_deref(), Some("Select Red."));
    assert_eq!(
        prompt.options[3].hint.as_deref(),
        Some("Optionally, add details in notes (tab)")
    );
    assert_eq!(prompt.dismiss_key.as_deref(), Some("cancel"));
    assert_eq!(prompt.amend_key.as_deref(), Some("amend"));
    assert!(
        delayed_idle,
        "capture includes native idle after the open question"
    );
}

// Catches: Esc/Cancel leaving sticky controls, or Allow leaving the held tool awaiting.
#[tokio::test]
async fn captured_codex_native_approval_answers_retract_controls() {
    for fixture in [
        "codex-0.180.0-mcp-escape-3723.tcap",
        "codex-0.180.0-mcp-cancel-3723.tcap",
        "codex-0.180.0-mcp-allow-3723.tcap",
        "codex-0.180.0-mcp-moved-digit-3723.tcap",
        "codex-0.180.0-command-escape-3723.tcap",
    ] {
        let mut answered = false;
        let mut last = None;
        let mut held_tool_working = false;
        replay_native_question(fixture, "codex", |record, session| {
            if !answered && record.direction == crate::pty_capture::CaptureDirection::Input {
                let prompt = session.choice_prompt.as_ref().unwrap_or_else(|| {
                    panic!(
                        "{fixture} has no controls before {:?} at {}us: {session:?}",
                        record.data, record.elapsed_us
                    )
                });
                assert!(session.awaiting_input);
                assert_eq!(
                    prompt.options[0].label,
                    if fixture.contains("command") {
                        "Yes, proceed"
                    } else {
                        "Allow"
                    }
                );
                // A physical Down changes the cursor, not the held question signature.
                // The recorded digit 1 then submits Allow without Enter.
                answered = record.data != b"\x1b[B";
            } else if answered && fixture.contains("mcp-moved-digit") {
                assert!(!session.awaiting_input && session.choice_prompt.is_none());
            } else if answered && fixture.contains("mcp-allow") && record.elapsed_us < 14_506_154 {
                assert!(!session.awaiting_input && session.choice_prompt.is_none());
                held_tool_working |= session.agent_state.as_deref() == Some("working");
            }
            last = Some(session.clone());
        });
        assert!(answered, "{fixture}");
        let last = last.unwrap();
        assert!(
            !last.awaiting_input && last.choice_prompt.is_none(),
            "{fixture}: {last:?}"
        );
        if fixture.contains("mcp-allow") {
            assert!(held_tool_working, "approved held tool must remain working");
        }
    }
}

/// Catches: a narrow footer, a wrapped question or the countdown hiding an open question,
/// so that a typed reply reaches it as keys.
#[tokio::test]
async fn captured_codex_question_stays_readable_in_a_narrow_terminal() {
    // The 38-column capture ends while the question is open.
    for (fixture, auto_resolved_us) in [
        (
            "codex-0.180.0-question-50-columns-3893.tcap",
            Some(135_817_053),
        ),
        ("codex-0.180.0-question-38-columns-3893.tcap", None),
    ] {
        let mut shown = None;
        let mut last = None;
        replay_native_question(fixture, "codex", |record, session| {
            let open = auto_resolved_us.is_none_or(|end| record.elapsed_us < end);
            if shown.is_none() {
                shown = session
                    .choice_prompt
                    .clone()
                    .map(|prompt| (record.elapsed_us, prompt));
            }
            if shown.is_some() && open {
                assert!(
                    session.awaiting_input && session.choice_prompt.is_some(),
                    "{fixture} lost the open question at {}us: {session:?}",
                    record.elapsed_us
                );
            }
            last = Some((record.elapsed_us, session.clone()));
        });
        let (shown_us, prompt) = shown.unwrap_or_else(|| panic!("{fixture} shows no choices"));
        assert_eq!(
            prompt.title, "Which size do you want for the new table in the dining room?",
            "{fixture}"
        );
        assert_eq!(
            prompt
                .options
                .iter()
                .map(|option| (
                    option.key.as_str(),
                    option.label.as_str(),
                    option.hint.as_deref()
                ))
                .collect::<Vec<_>>(),
            [
                ("1", "Small", Some("Choose a compact table.")),
                ("2", "Large", Some("Choose a larger table.")),
                (
                    "3",
                    "None of the above",
                    Some("Optionally, add details in notes (tab)")
                ),
            ],
            "{fixture}"
        );
        let (last_us, last) = last.unwrap();
        assert!(
            last_us - shown_us > 61_000_000,
            "{fixture} must reach the countdown, which starts after one minute"
        );
        assert_eq!(
            last.awaiting_input,
            auto_resolved_us.is_none(),
            "{fixture} {last:?}"
        );
        assert_eq!(
            last.choice_prompt.is_some(),
            auto_resolved_us.is_none(),
            "{fixture} {last:?}"
        );
    }
}

/// Catches: open notes that hide the question, so that the agent shows as working and its
/// Needs you item goes away while Codex still waits (#3897-57d6).
#[tokio::test]
async fn captured_codex_question_keeps_waiting_while_its_notes_are_open() {
    let mut options_seen = false;
    let mut notes_seen = false;
    let mut answered = false;
    let mut last = None;
    replay_native_question(
        "codex-0.180.0-question-notes-3897.tcap",
        "codex",
        |record, session| {
            let input = (record.direction == crate::pty_capture::CaptureDirection::Input)
                .then_some(record.data.as_slice());
            options_seen |= session.awaiting_input && session.choice_prompt.is_some();
            // The first text goes into the notes, so they are open at this point.
            if input == Some(b"medium please") {
                assert!(options_seen && notes_seen, "{session:?}");
            }
            notes_seen |= options_seen && session.awaiting_input && session.choice_prompt.is_none();
            if notes_seen && !answered {
                assert_eq!(
                    (
                        session.awaiting_input,
                        session.question_text.as_deref(),
                        session.choice_prompt.is_some()
                    ),
                    (true, Some("Which size?"), false),
                    "at {}us",
                    record.elapsed_us
                );
            }
            answered |= notes_seen && input == Some(b"\r");
            last = Some(session.clone());
        },
    );
    assert!(answered);
    let last = last.unwrap();
    assert!(!last.awaiting_input, "{last:?}");
}

/// Catches: a Codex form with two questions that waits without its text and options, options
/// of the previous question, and a digit that ends the wait although it only selects.
#[tokio::test]
async fn captured_codex_form_with_two_questions_shows_the_question_on_the_screen() {
    let size = ("Which size?", vec!["Small", "Large", "None of the above"]);
    let color = ("Which color?", vec!["Red", "Blue", "None of the above"]);
    let unanswered = (
        "Submit with unanswered questions? 1 unanswered question",
        vec!["Proceed", "Go back"],
    );
    for fixture in [
        "codex-0.180.0-two-questions-3894.tcap",
        "codex-0.180.0-two-questions-60-columns-3894.tcap",
    ] {
        // What the person sees before each key, and at the end.
        let mut shown = Vec::new();
        let mut last = None;
        let visible = |session: &crate::state::SessionState| {
            assert!(session.awaiting_input, "{fixture}: {session:?}");
            let prompt = session
                .choice_prompt
                .clone()
                .unwrap_or_else(|| panic!("{fixture} shows no choices: {session:?}"));
            let labels = prompt.options.into_iter().map(|option| option.label);
            (prompt.title, labels.collect::<Vec<_>>())
        };
        replay_native_question(fixture, "codex", |record, session| {
            if record.direction == crate::pty_capture::CaptureDirection::Input {
                shown.push((record.data.clone(), visible(session)));
            }
            last = Some(session.clone());
        });
        shown.push((Vec::new(), visible(&last.unwrap())));
        let expected: [(&[u8], _); 6] = [
            (b"\x1b[C", &size),
            (b"2", &color),
            (b"2", &unanswered),
            (b"\r", &unanswered),
            (b"1", &size),
            (b"", &color),
        ];
        assert_eq!(shown.len(), expected.len(), "{fixture}: {shown:?}");
        for ((key, (title, labels)), (expected_key, (expected_title, expected_labels))) in
            shown.iter().zip(expected)
        {
            assert_eq!(key, expected_key, "{fixture}");
            assert_eq!(title, expected_title, "{fixture}");
            assert_eq!(labels, expected_labels, "{fixture}");
        }
    }
}

/// Catches: open notes on the last question of a form that hide the question.
#[tokio::test]
async fn captured_codex_notes_of_the_last_question_keep_the_wait() {
    let mut last = None;
    replay_native_question(
        "codex-0.180.0-two-questions-notes-3894.tcap",
        "codex",
        |_, session| last = Some(session.clone()),
    );
    let last = last.unwrap();
    assert_eq!(
        (
            last.awaiting_input,
            last.question_text.as_deref(),
            last.choice_prompt.is_some()
        ),
        (true, Some("Which color?"), false),
        "{last:?}"
    );
}
