// The Yes and No keys of the phone on recorded dialogs (#3879-a417). The captures and
// their provenance are in `fixtures/agent_prompts/`.

/// The screen at each input record of a capture, and its size.
fn screens_at_inputs(fixture: &str) -> (Vec<Vec<String>>, (u16, u16)) {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture)).unwrap();
    let (rows, cols) = capture.geometry.expect("real recorded geometry");
    let mut grid = VtLogBuffer::new(rows, cols, 2000);
    let mut screens = Vec::new();
    for record in capture.records {
        match record.direction {
            crate::pty_capture::CaptureDirection::Output => {
                grid.process(&record.data);
            }
            crate::pty_capture::CaptureDirection::Input => screens.push(grid.screen_rows()),
            _ => {}
        }
    }
    (screens, (rows, cols))
}

/// Catches: Enter on "No, exit" for Yes, because Claude 2.1.358 moved the selection back
/// 150 ms after the arrow; and Enter before the wanted row was selected long enough.
#[test]
fn yes_needs_the_wanted_row_to_stay_selected_before_enter() {
    use std::time::Duration;
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-2.1.358-startup-ignored-answer-3815.tcap",
    ))
    .unwrap();
    let (rows, cols) = capture.geometry.expect("real recorded geometry");
    let mut grid = VtLogBuffer::new(rows, cols, 2000);
    let mut screens = Vec::new();
    let mut input_at = None;
    for record in &capture.records {
        match record.direction {
            crate::pty_capture::CaptureDirection::Output => {
                grid.process(&record.data);
                let at = Duration::from_micros(record.elapsed_us);
                screens.push((at, grid.screen_rows()));
                if input_at.is_some() {
                    break;
                }
            }
            crate::pty_capture::CaptureDirection::Input => input_at = Some(screens.len()),
            _ => {}
        }
    }
    // Up to the first key of the tester: painted on No, moved to Yes, moved back to No.
    let input_at = input_at.expect("a recorded key");
    let mut moved_back = screens[..input_at].to_vec();
    let (at, rows) = moved_back.last().unwrap().clone();
    moved_back.push((at + Duration::from_secs(1), rows));
    let keys: Vec<_> = dialog_answer::keys_for_screens(&moved_back, "claude", true)
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(keys, ["\x1b[B"], "one arrow and no Enter");

    // The Down of the tester moved the selection to Yes, and it stayed there.
    let (moved_at, yes_selected) = screens[input_at].clone();
    let stays = [
        screens[input_at - 1].clone(),
        (moved_at, yes_selected.clone()),
        (moved_at + Duration::from_millis(299), yes_selected.clone()),
        (moved_at + Duration::from_millis(300), yes_selected),
    ];
    assert_eq!(
        dialog_answer::keys_for_screens(&stays, "claude", true),
        [Some("\x1b[B"), None, None, Some("\r")]
    );
}

/// Give one answer to a screen. The agent moves its selection down for each arrow.
/// Returns the refusal and the typed keys.
#[cfg(unix)]
fn answer_on_screen(
    agent: &str,
    screen: &[String],
    size: (u16, u16),
    confident: bool,
    yes: bool,
) -> (Option<&'static str>, String) {
    // The limit only ends a hang: no recorded dialog here ignores a key.
    let limit = std::time::Duration::from_secs(20);
    answer_on_screens(agent, [screen, screen], size, confident, yes, limit)
}

/// [`answer_on_screen`] with the screen that the agent paints after Escape.
#[cfg(unix)]
fn answer_on_screens(
    agent: &str,
    [screen, after_escape]: [&[String]; 2],
    (height, width): (u16, u16),
    confident: bool,
    yes: bool,
    limit: std::time::Duration,
) -> (Option<&'static str>, String) {
    let sid = "yes-no-3879";
    let (state, _silence, written) = first_turn_child(sid, agent, false);
    // A terminal of the user: TUIC answers no dialog itself.
    state.managed_first_run.remove(sid);
    {
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.awaiting_input = true;
        session.question_confident = confident;
    }
    let paint = |rows: &[String]| {
        let grid = state.grid.vt_log_buffers.get(sid).unwrap();
        let mut grid = grid.lock();
        grid.resize(height, width);
        grid.process(format!("\x1b[2J\x1b[H{}", rows.join("\r\n")).as_bytes());
    };
    let mut rows = screen.to_vec();
    paint(&rows);
    let before = written.lock().unwrap().len();
    let typed = || String::from_utf8(written.lock().unwrap()[before..].to_vec()).unwrap();
    let runtime = tokio::runtime::Handle::current();
    let refusal = std::thread::scope(|scope| {
        let answer = scope.spawn(|| {
            let _runtime = runtime.enter();
            dialog_answer::answer_yes_no(&state, sid, yes, limit).unwrap()
        });
        let mut arrows = 0;
        let mut escaped = false;
        while !answer.is_finished() {
            if !escaped && typed() == "\x1b" {
                escaped = true;
                paint(after_escape);
            }
            if typed().matches("\x1b[B").count() > arrows {
                arrows += 1;
                let from = rows
                    .iter()
                    .rposition(|row| selected_choice(row).is_some())
                    .unwrap();
                let column = rows[from].chars().take_while(|c| c.is_whitespace()).count();
                let marker = rows[from].chars().nth(column).unwrap();
                for (index, mark) in [(from, ' '), (from + 1, marker)] {
                    rows[index] = rows[index]
                        .chars()
                        .enumerate()
                        .map(|(at, c)| if at == column { mark } else { c })
                        .collect();
                }
                paint(&rows);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        answer.join().unwrap()
    });
    let typed = typed();
    close_pty_core(&state, sid, false);
    (refusal, typed)
}

/// Catches: Yes confirms the selected No (seen live on the trust dialog), No leaves
/// Claude instead of starting without the added directory, either key takes the new
/// Codex model, and a key typed into a dialog whose rows do not say Yes or No.
#[cfg(unix)]
#[tokio::test]
async fn yes_and_no_confirm_the_row_that_means_it_or_type_nothing() {
    const DOWN_ENTER: &str = "\x1b[B\r";
    const REFUSED: Option<&str> = Some("selection_required");
    let claude = "claude-2.1.358-startup-lowercase-3815.tcap";
    for (fixture, agent, input, shows, on_yes, on_no) in [
        (
            claude,
            "claude",
            0,
            "Trust this folder?",
            (None, DOWN_ENTER),
            (None, "\r"),
        ),
        (
            claude,
            "claude",
            2,
            "Adding a new directory:",
            (None, DOWN_ENTER),
            (None, "\r"),
        ),
        (
            claude,
            "claude",
            4,
            "Allow external CLAUDE.md file imports?",
            (None, DOWN_ENTER),
            (None, "\r"),
        ),
        (
            "codex-startup-3428.tcap",
            "codex",
            0,
            "Trust this folder?",
            (None, "\r"),
            (None, DOWN_ENTER),
        ),
        (
            "codex-hook-trust-3428.tcap",
            "codex",
            0,
            "Hooks need review",
            (REFUSED, ""),
            (None, "\x1b[B\x1b[B\r"),
        ),
        // Escape would go back to the request, and Enter would allow (#3897-57d6).
        (
            "opencode-2.5.1-mini-permission-always-step-3897.tcap",
            "opencode",
            4,
            "This will always allow",
            (REFUSED, ""),
            (REFUSED, ""),
        ),
    ] {
        let (screens, size) = screens_at_inputs(fixture);
        let screen = &screens[input];
        assert!(
            screen.iter().any(|row| row.contains(shows)),
            "{fixture} input {input} does not show {shows}"
        );
        for (yes, (refusal, keys)) in [(true, on_yes), (false, on_no)] {
            assert_eq!(
                answer_on_screen(agent, screen, size, true, yes),
                (refusal, keys.to_owned()),
                "{agent} {shows} yes={yes}"
            );
        }
    }

    let model: serde_json::Value = serde_json::from_slice(&agent_prompt_fixture(
        "codex-0.180.0-new-model-dialog-3851.json",
    ))
    .unwrap();
    let model: Vec<String> = serde_json::from_value(model["rows"].clone()).unwrap();
    for yes in [true, false] {
        assert_eq!(
            answer_on_screen("codex", &model, (37, 132), true, yes),
            (REFUSED, String::new()),
            "new model yes={yes}"
        );
    }

    // The recorded folder trust of agy, with its long row wrapped as in 60 columns. Its
    // reader finds no options, and Enter would confirm the selected "Yes" (#3883-767f).
    let (screens, _) = screens_at_inputs("agy-1.5.10-trust-turn.tcap");
    let mut trust = screens[0].clone();
    let footer = trust
        .iter()
        .position(|row| row.contains("enter Confirm"))
        .unwrap();
    trust.truncate(footer + 1);
    let long = trust
        .iter()
        .position(|row| row.contains("and execute files here."))
        .unwrap();
    let cut = trust[long].find("execute").unwrap();
    let wrapped = trust[long].split_off(cut);
    trust.insert(long + 1, wrapped);
    assert!(crate::output_parser::parse_agy_dialog(&trust).is_none());
    for yes in [true, false] {
        assert_eq!(
            answer_on_screen("agy", &trust, (41, 60), true, yes),
            (REFUSED, String::new()),
            "narrow agy trust yes={yes}"
        );
    }
    // An OpenCode permission whose labels break in a way that is not recorded, while a
    // question of the agent above it is the reported wait (#3872-991a).
    let broken = [
        "Shall I go on?",
        "$ echo done > out.txt",
        "Allow   Always   Reject",
        "once    allow",
        "⇆ select",
    ]
    .map(str::to_owned);
    for yes in [true, false] {
        assert_eq!(
            answer_on_screen("opencode", &broken, (40, 40), false, yes),
            (REFUSED, String::new()),
            "broken OpenCode permission yes={yes}"
        );
    }
    assert_eq!(
        answer_on_screen("agy", &["Continue?".to_owned()], (24, 80), true, false),
        (None, "n\r".to_owned()),
        "agy wait without a list"
    );

    // Constructed: a question in the text of the agent, and a menu that no reader knows.
    let prose = ["Shall I continue?".to_owned()];
    for (confident, yes, expected) in [
        (false, true, (None, "y\r")),
        (false, false, (None, "n\r")),
        (true, true, (REFUSED, "")),
        (true, false, (REFUSED, "")),
    ] {
        assert_eq!(
            answer_on_screen("claude", &prose, (24, 80), confident, yes),
            (expected.0, expected.1.to_owned()),
            "text question confident={confident} yes={yes}"
        );
    }
}

/// Catches: a No that leaves an OpenCode permission open in its reject step, and an Enter
/// that reaches the request, where it confirms `Allow once` (#3913-8847).
#[cfg(unix)]
#[tokio::test]
async fn no_rejects_an_opencode_permission_only_in_its_empty_reject_step() {
    const REFUSED: Option<&str> = Some("selection_required");
    let long = std::time::Duration::from_secs(20);
    let short = std::time::Duration::from_secs(1);
    // Inputs of the 30 columns: 4 is the request, 9 the empty reject step, 10 a typed
    // reason. Inputs of the 80 columns: 2 is the request, 5 the empty reject step.
    let (narrow, narrow_size) =
        screens_at_inputs("opencode-2.5.1-mini-dialog-words-30-columns-3907.tcap");
    let (wide, wide_size) =
        screens_at_inputs("opencode-2.5.1-mini-permission-reject-step-3897.tcap");
    let half: Vec<String> = narrow[9]
        .iter()
        .map(|row| row.replace("enter reject esc back", ""))
        .collect();
    for (case, screens, size, yes, limit, expected) in [
        (
            "30 columns",
            [&narrow[4], &narrow[9]],
            narrow_size,
            false,
            long,
            (None, "\x1b\r"),
        ),
        (
            "80 columns",
            [&wide[2], &wide[5]],
            wide_size,
            false,
            long,
            (None, "\x1b\r"),
        ),
        (
            "already in the reject step",
            [&narrow[9], &narrow[9]],
            narrow_size,
            false,
            long,
            (None, "\r"),
        ),
        (
            "the reject step never appears",
            [&narrow[4], &narrow[4]],
            narrow_size,
            false,
            short,
            (REFUSED, "\x1b"),
        ),
        (
            "a half painted reject step",
            [&narrow[4], &half],
            narrow_size,
            false,
            short,
            (REFUSED, "\x1b"),
        ),
        (
            "a reason of the user in the field",
            [&narrow[10], &narrow[10]],
            narrow_size,
            false,
            long,
            (REFUSED, ""),
        ),
        (
            "Yes at the request",
            [&narrow[4], &narrow[4]],
            narrow_size,
            true,
            long,
            (REFUSED, ""),
        ),
        (
            "Yes in the reject step",
            [&narrow[9], &narrow[9]],
            narrow_size,
            true,
            long,
            (REFUSED, ""),
        ),
    ] {
        assert_eq!(
            answer_on_screens(
                "opencode",
                screens.map(Vec::as_slice),
                size,
                true,
                yes,
                limit
            ),
            (expected.0, expected.1.to_owned()),
            "{case}"
        );
    }
}

/// Catches: Enter while the screen still shows the reject step although an Escape of
/// another client already went back to the request.
#[test]
fn no_waits_until_the_last_key_is_on_the_opencode_screen() {
    use std::time::Duration;
    let ms = Duration::from_millis;
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "opencode-2.5.1-mini-no-30-columns-3913.tcap",
    ))
    .unwrap();
    let (rows, cols) = capture.geometry.expect("real recorded geometry");
    let mut grid = VtLogBuffer::new(rows, cols, 2000);
    let mut at_inputs = Vec::new();
    for record in &capture.records {
        match record.direction {
            crate::pty_capture::CaptureDirection::Output => {
                grid.process(&record.data);
            }
            crate::pty_capture::CaptureDirection::Input => at_inputs.push(grid.screen_rows()),
            _ => {}
        }
    }
    // Inputs: the prompt, its Enter, Escape at the request, Enter in the reject step.
    let [_, _, request, step] = at_inputs.as_slice() else {
        panic!("{} inputs", at_inputs.len());
    };
    let end = grid.screen_rows();
    assert!(end.iter().any(|row| row.contains("Step interrupted")));
    use dialog_answer::OpencodeNoStep::{Key, Refuse, Wait};
    let steps = dialog_answer::opencode_no_steps;
    assert_eq!(
        steps(&[
            (ms(0), None, request),
            (ms(20), None, request),
            (ms(40), None, step),
            (ms(339), None, step),
            (ms(340), None, step),
        ]),
        [Key("\x1b"), Wait, Wait, Wait, Key("\r")]
    );
    // Another client wrote a key after our Escape, and the agent paints nothing for 1 s.
    assert_eq!(
        steps(&[
            (ms(0), None, request),
            (ms(40), None, step),
            (ms(1100), Some(ms(100)), step),
        ]),
        [Key("\x1b"), Wait, Refuse]
    );
    // A key just before the No is not on the screen yet.
    assert_eq!(
        steps(&[
            (ms(500), Some(ms(490)), request),
            (ms(789), Some(ms(490)), request),
            (ms(790), Some(ms(490)), request),
        ]),
        [Wait, Wait, Key("\x1b")]
    );
    // A No that starts in the step sends no Escape to a request that opens later.
    assert_eq!(
        steps(&[
            (ms(500), Some(ms(490)), step),
            (ms(789), Some(ms(490)), step),
            (ms(800), Some(ms(490)), step),
        ]),
        [Wait, Wait, Key("\r")]
    );
    assert_eq!(
        steps(&[(ms(0), None, step), (ms(400), None, request)]),
        [Wait, Wait]
    );
}

/// Catches: text of a person typed into a question that no reader could read. Codex at 50
/// and 60 columns reported a wait without a text, and a typed "no" confirmed the first
/// option. An answer from Telegram arrives as agent mail, and a mail notice or an urgent
/// mail must wait there as well. Also catches a refusal of the reply to a question that has a text or that asks
/// for text.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_question_without_a_text_refuses_every_typed_reply() {
    use crate::agent_hook_payload::{CardKind, CardOption, CardQuestion, QuestionCard};
    const REFUSED: Option<&str> = Some("selection_required");
    let card = |options: Vec<CardOption>| {
        Some(QuestionCard {
            request_id: "request".into(),
            kind: CardKind::Questions,
            questions: vec![CardQuestion {
                header: None,
                question: "Which size?".into(),
                free_text: options.is_empty(),
                options,
                multi_select: false,
            }],
        })
    };
    let small = CardOption {
        label: "Small".into(),
        description: None,
    };
    for (agent, text, card, refused) in [
        ("codex", "", None, true),
        ("ego", "", None, true),
        ("grok", "", None, true),
        ("agy", "", None, true),
        ("claude", "", None, true),
        ("opencode", "", None, true),
        ("pi", "", None, true),
        ("ego", "", card(vec![small]), true),
        ("codex", "", card(vec![]), false),
        ("codex", "Which size do you want?", None, false),
    ] {
        let case = format!("{agent} {text:?} {card:?}");
        let sid = "unread-question";
        let (state, _silence, written) = first_turn_child(sid, agent, false);
        state.managed_first_run.remove(sid);
        let mut events = state.event_bus.subscribe();
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: sid.into(),
            parsed: serde_json::json!({
                "type": "question", "confident": true, "prompt_text": text,
            })
            .into(),
        });
        apply_first_turn_events(&state, &mut events);
        {
            let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
            assert!(session.awaiting_input, "{case}");
            session.wait_request = card.as_ref().map(|card| card.request_id.clone());
            session.wait_card = card.map(Arc::new);
        }
        // The raw composer text of the phone asks this before it writes.
        assert_eq!(
            dialog_answer::typed_reply_would_select(&state, sid),
            refused,
            "{case}"
        );
        if refused {
            #[cfg(feature = "dictation")]
            assert_eq!(
                write_voice_turn(&state, sid, "no"),
                Ok(VoiceWrite::Held(VoiceHold::Question)),
                "{case}"
            );
            for yes in [true, false] {
                let limit = std::time::Duration::from_secs(20);
                assert_eq!(
                    dialog_answer::answer_yes_no(&state, sid, yes, limit),
                    Ok(REFUSED),
                    "{case} yes={yes}"
                );
            }
            assert_eq!(
                agent_submission_rejection(&state, sid, false),
                Some(("awaiting_input", "empty")),
                "{case}"
            );
            let _ = deliver_notice_to_pty(&state, sid, "You have mail");
            assert!(
                deliver_interrupting_mail(&state, sid, "no").is_err(),
                "{case}"
            );
        }
        let (reason, typed) = typed_no(&state, sid, &written);
        assert_eq!(reason, if refused { REFUSED } else { None }, "{case}");
        assert_eq!(typed.is_empty(), refused, "{case}: {typed:?}");
        close_pty_core(&state, sid, false);
    }
}

/// Catches: text of a person typed into an open choice dialog. On Claude a "no" approved
/// the command with its Enter, and on Codex its "n" denied and its "o" became a message.
/// Also catches a text that answers an option it does not name without doubt. The labels
/// are those of the recorded dialogs.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_choice_dialog_refuses_text_and_names_only_a_certain_option() {
    let claude: &[(&str, &str)] = &[
        ("1", "Yes"),
        ("2", "Yes, and always allow access from this project"),
        (
            "3",
            "Yes, and switch to auto mode · auto mode handles these prompts for you",
        ),
        ("4", "No"),
    ];
    let codex: &[(&str, &str)] = &[
        ("y", "Yes, proceed"),
        (
            "p",
            "Yes, and don't ask again for commands that start with `touch`",
        ),
        ("esc", "No, and tell Codex what to do differently"),
    ];
    let ego: &[(&str, &str)] = &[
        ("y", "yes"),
        ("a", "yes, do not ask again for exec(touch)"),
        ("n", "no, say what to do instead"),
        ("k", "keep blocked"),
        ("e", "edit"),
        ("d", "details"),
    ];
    let ego_tool: &[(&str, &str)] = &[
        ("y", "yes, and every later call of search this session"),
        ("n", "no, say what to do instead"),
        ("e", "edit"),
        ("d", "details"),
    ];
    let agy: &[(&str, &str)] = &[
        ("1", "Yes"),
        ("2", "Yes, and always allow in this conversation"),
        ("3", "No"),
    ];
    let sizes: &[(&str, &str)] = &[("1", "Small"), ("2", "Large"), ("z", "Type an answer")];
    let twice: &[(&str, &str)] = &[("1", "No, keep it"), ("2", "No, delete it")];
    // Only arrows reach a number above 9 and the row for notes.
    let ten: &[(&str, &str)] = &[("1", "Large"), ("10", "Small")];
    let notes: &[(&str, &str)] = &[("1", "Small"), ("2", "None of the above")];
    // The keys that "no", "yes", "nope maybe", "2" and "Small" mean.
    for (agent, mode, options, keys) in [
        (
            "claude",
            None,
            claude,
            [Some("4"), Some("1"), None, Some("2"), None],
        ),
        ("codex", None, codex, [Some("esc"), None, None, None, None]),
        ("ego", None, ego, [Some("n"), Some("y"), None, None, None]),
        ("ego", None, ego_tool, [Some("n"), None, None, None, None]),
        (
            "claude",
            Some("navigate-enter"),
            agy,
            [Some("3"), Some("1"), None, Some("2"), None],
        ),
        // The folder trust ignores digits.
        ("agy", Some("navigate-enter"), agy, [None; 5]),
        (
            "grok",
            None,
            sizes,
            [None, None, None, Some("2"), Some("1")],
        ),
        ("claude", None, twice, [None, None, None, Some("2"), None]),
        ("ego", Some("navigate-enter"), ten, [None; 5]),
        ("codex", None, notes, [None, None, None, None, Some("1")]),
        // One key only toggles a row of this form.
        ("claude", Some("toggle-enter"), sizes, [None; 5]),
    ] {
        let sid = "typed-at-choice";
        let (state, _silence, written) = first_turn_child(sid, agent, false);
        state.managed_first_run.remove(sid);
        let mut events = state.event_bus.subscribe();
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: sid.into(),
            parsed: serde_json::json!({
                "type": "choice-prompt",
                "title": "Do you want to proceed?",
                "selection_mode": mode,
                "options": options.iter().enumerate().map(|(index, (key, label))| {
                    serde_json::json!({
                        "key": key, "label": label,
                        "highlighted": index == 0, "destructive": false,
                    })
                }).collect::<Vec<_>>(),
            })
            .into(),
        });
        apply_first_turn_events(&state, &mut events);
        let dialog_id = state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .choice_prompt
            .as_ref()
            .expect("an open choice dialog")
            .dialog_id
            .clone();
        assert!(dialog_id.is_some());
        for (text, key) in ["no", "yes", "nope maybe", "2", "Small"]
            .into_iter()
            .zip(keys)
        {
            let case = format!("{agent} {mode:?} {text:?}");
            // The raw composer text of the phone asks this before it writes.
            assert!(
                dialog_answer::typed_reply_would_select(&state, sid),
                "{case}"
            );
            let AgentSubmissionWrite::Rejected { reason, .. } =
                write_human_reply_to_pty(&state, sid, text)
            else {
                panic!("{case}: typed");
            };
            assert_eq!(reason, "selection_required", "{case}");
            assert_eq!(
                dialog_answer::named_option(&state, sid, text),
                key.map(|key| dialog_answer::NamedOption {
                    dialog_id: dialog_id.clone(),
                    key: key.into(),
                }),
                "{case}"
            );
        }
        assert_eq!(*written.lock().unwrap(), b"", "{agent}: nothing is typed");
        close_pty_core(&state, sid, false);
    }
}

/// Catches: an answer to the text field of a Claude question that is refused, or text that
/// is typed while another row is selected. Constructed from the rows of 2.1.358.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_claude_question_takes_text_only_in_its_text_field() {
    // The last case has a text in the field: the reply "blue" would become "2blue".
    for (checkbox, selected, field, refusal) in [
        ("", 1, "Type something else", Some("selection_required")),
        ("", 3, "Type something else", None),
        ("[ ] ", 1, "Type something else", Some("selection_required")),
        ("[ ] ", 3, "Type something else", None),
        ("", 3, "2", Some("selection_required")),
        ("[✔] ", 3, "2", Some("selection_required")),
    ] {
        let footer = if selected == 3 {
            "enter to submit · ctrl+g to edit in VS Code"
        } else {
            "enter to select"
        };
        let sid = "claude-text-field";
        let (state, silence, written) = first_turn_child(sid, "claude", false);
        state.managed_first_run.remove(sid);
        state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .resize(24, 100);
        let options: Vec<String> = ["Small", "Large", field]
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let marker = if index + 1 == selected { '❯' } else { ' ' };
                format!("  {marker} {}. {checkbox}{label}", index + 1)
            })
            .collect();
        let mut events = state.event_bus.subscribe();
        ChunkProcessor::new(None, None).process_chunk(
            &format!(
                "\x1b[2J\x1b[H{}\r\n  Ask · Size\r\n\r\n  Which size?\r\n\r\n{}\r\n\r\n  ↑/↓ to navigate · {footer} · esc to cancel",
                "─".repeat(100),
                options.join("\r\n"),
            ),
            &silence,
            sid,
            &state,
        );
        apply_first_turn_events(&state, &mut events);
        assert!(
            state
                .session_maps
                .session_states
                .get(sid)
                .unwrap()
                .choice_prompt
                .is_some(),
            "{checkbox}row {selected}: the question is read"
        );
        let before = written.lock().unwrap().len();
        let reason = match write_human_reply_to_pty(&state, sid, "blue") {
            AgentSubmissionWrite::Complete { .. } => None,
            AgentSubmissionWrite::Rejected { reason, .. } => Some(reason),
            other => panic!("{other:?}"),
        };
        assert_eq!(reason, refusal, "{checkbox}row {selected}");
        let typed = String::from_utf8(written.lock().unwrap()[before..].to_vec()).unwrap();
        assert_eq!(typed.contains("blue"), refusal.is_none(), "{typed:?}");
        assert_eq!(typed.ends_with('\r'), refusal.is_none(), "{typed:?}");
        close_pty_core(&state, sid, false);
    }
}

/// Draw one screen and apply its events.
#[cfg(unix)]
fn draw_dialog(
    state: &Arc<AppState>,
    silence: &Arc<Mutex<SilenceState>>,
    processor: &mut ChunkProcessor,
    sid: &str,
    rows: &[&str],
) {
    let mut events = state.event_bus.subscribe();
    let screen = format!("\x1b[2J\x1b[H{}", rows.join("\r\n"));
    processor.process_chunk(&screen, silence, sid, state);
    apply_first_turn_events(state, &mut events);
}

/// Whether the session waits, and whether it offers options.
#[cfg(unix)]
fn waits_with_options(state: &AppState, sid: &str) -> (bool, bool) {
    let session = state.session_maps.session_states.get(sid).unwrap();
    (session.awaiting_input, session.choice_prompt.is_some())
}

/// Catches: Enter in a Claude question with several answers that ends the wait, although it
/// only moves to the Submit row. Constructed from the rows of 2.1.358 (#3897-57d6).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_claude_form_waits_until_enter_closes_it() {
    let sid = "claude-form-stays-open";
    let (state, silence, _written) = first_turn_child(sid, "claude", false);
    state.managed_first_run.remove(sid);
    let grid = || state.grid.vt_log_buffers.get(sid).unwrap();
    grid().lock().resize(24, 100);
    let mut processor = ChunkProcessor::new(None, None);
    let rule = "─".repeat(100);
    let form = |text_row: &'static str, submit: &'static str, footer: &'static str| {
        vec![
            rule.as_str(),
            "  Ask · Colors",
            "",
            "  Which colors?",
            "    1. [ ] Red",
            text_row,
            submit,
            "",
            footer,
        ]
    };
    let typed = form(
        "  ❯ 2. [✔] blue",
        "       Submit",
        "  ↑/↓ to navigate · enter to confirm · ctrl+g to edit in VS Code · esc to cancel",
    );
    draw_dialog(&state, &silence, &mut processor, sid, &typed);
    assert_eq!(waits_with_options(&state, sid), (true, true));

    crate::mcp_http::session::apply_input_bookkeeping(&state, sid, "\r");
    let submit = form(
        "    2. [✔] blue",
        "  ❯    Submit",
        "  ↑/↓ to navigate · enter to confirm · esc to cancel",
    );
    draw_dialog(&state, &silence, &mut processor, sid, &submit);
    assert_eq!(waits_with_options(&state, sid), (true, true));

    crate::mcp_http::session::apply_input_bookkeeping(&state, sid, "\r");
    let closed = [
        "⏺ User answered: blue",
        "",
        rule.as_str(),
        "❯",
        rule.as_str(),
    ];
    draw_dialog(&state, &silence, &mut processor, sid, &closed);
    assert_eq!(waits_with_options(&state, sid), (false, false));
    close_pty_core(&state, sid, false);
}

/// The signature that a client sends with an answer to the open dialog.
#[cfg(unix)]
fn open_choice_signature(state: &AppState, sid: &str) -> String {
    let prompt = {
        let session = state.session_maps.session_states.get(sid).unwrap();
        serde_json::to_value(session.choice_prompt.as_ref().unwrap()).unwrap()
    };
    let options = prompt["options"].as_array().unwrap().iter();
    serde_json::json!([
        prompt["dialog_id"],
        prompt["title"],
        prompt["selection_mode"],
        prompt["dismiss_key"],
        options
            .map(|option| [&option["key"], &option["label"]])
            .collect::<Vec<_>>(),
    ])
    .to_string()
}

/// Catches: a footer that agy cuts before its dialog is certain, read as one of them.
#[test]
fn a_cut_agy_footer_that_fits_two_dialogs_names_none() {
    let (screens, _) = screens_at_inputs("agy-1.6.1-trust-stale-selection-3681.tcap");
    let cut_to = |footer: &str| {
        let mut rows = screens[0].clone();
        let at = rows
            .iter()
            .rposition(|row| row.contains("Navigate"))
            .unwrap();
        rows[at] = footer.to_owned();
        crate::output_parser::parse_agy_dialog(&rows).is_some()
    };
    assert!(cut_to("  ↑/↓ Navigate · enter C"));
    assert!(!cut_to("  ↑/↓ Navigate · enter"));
}

/// Catches: a tap that answers another option, because an arrow key moved the selection
/// after the dialog was stored: a "No" that approves a command of agy, or a note of Codex
/// that goes to the first option (#3681-34e9, #3917-012c).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_tapped_option_ignores_the_stored_selection() {
    const APPROVAL: &str = "agy-1.6.1-approval-stale-selection-3681.tcap";
    const TRUST: &str = "agy-1.6.1-trust-stale-selection-3681.tcap";
    const TEN: &str = "ego-0.5.9-ten-options-stale-selection-3681.tcap";
    const BOXES: &str = "ego-0.5.9-ten-checkboxes-stale-selection-3681.tcap";
    const NOTES: &str = "codex-0.180.0-notes-stale-selection-3681.tcap";
    // The last row has no number on the screen.
    const CHAT: &str = "claude-preview-chat-2536.tcap";
    let downs = |count: usize, last: &str| "\x1b[B".repeat(count) + last;
    let down = |last: &'static str| vec!["\x1b[B", last];
    // `first` is the screen before the recorded arrow key: option 1 is selected there, and
    // option 2 on the next one. A checkbox leaves its question open.
    for (agent, fixture, first, sent, before_arrow, after_arrow, waits) in [
        ("agy", APPROVAL, 3, "4", "4".into(), "4".into(), false),
        ("agy", APPROVAL, 3, "1", "1".into(), "1".into(), false),
        ("agy", TRUST, 0, "2", downs(1, "\r"), downs(0, "\r"), false),
        ("agy", TRUST, 0, "1", "\r".into(), "\x1b[A\r".into(), false),
        ("ego", TEN, 2, "10", downs(9, "\r"), downs(8, "\r"), false),
        ("ego", BOXES, 2, "10", downs(9, " "), downs(8, " "), true),
        (
            "codex",
            NOTES,
            3,
            "4",
            downs(3, "\t"),
            downs(2, "\t"),
            false,
        ),
        (
            "claude",
            CHAT,
            2,
            "3",
            downs(2, "\r"),
            downs(1, "\r"),
            false,
        ),
    ] {
        let (screens, (rows, cols)) = screens_at_inputs(fixture);
        for (shown, typed) in [(1, before_arrow), (2, after_arrow)] {
            let sid = "stale-selection";
            let (state, silence, written) = first_turn_child(sid, agent, false);
            state.managed_first_run.remove(sid);
            let grid = || state.grid.vt_log_buffers.get(sid).unwrap();
            grid().lock().resize(rows, cols);
            let mut processor = ChunkProcessor::new(None, None);
            for screen in &screens[first..first + shown] {
                let screen: Vec<&str> = screen.iter().map(String::as_str).collect();
                draw_dialog(&state, &silence, &mut processor, sid, &screen);
            }
            let signature = open_choice_signature(&state, sid);
            let before = written.lock().unwrap().len();
            let answer = |parts: &[&str]| {
                let result = crate::mcp_http::session::write_pty_input_parts_expected(
                    &state,
                    sid,
                    parts,
                    Some(signature.as_str()),
                );
                let bytes = written.lock().unwrap()[before..].to_vec();
                (result, String::from_utf8(bytes).unwrap())
            };
            let case = format!("{fixture} {sent:?}, {shown} screens");
            // A phone page from before the update counted the arrows itself.
            for last in ["\r", " ", "\t"] {
                let submits = fixture == BOXES && last == "\r";
                if !submits {
                    let refused = (Err("choice_changed".to_owned()), String::new());
                    assert_eq!(answer(&down(last)), refused, "{case} {last:?}");
                }
            }
            assert_eq!(answer(&[sent]), (Ok(()), typed), "{case}");
            assert_eq!(waits_with_options(&state, sid), (waits, waits), "{case}");
            close_pty_core(&state, sid, false);
        }
    }
}

/// Catches: a tap on an option while the text row is selected. Claude writes the digit into
/// the text, so the option is not chosen (#3897-57d6).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_tapped_option_leaves_the_text_row_of_claude_first() {
    let (screens, (rows, cols)) =
        screens_at_inputs("claude-2.1.358-question-text-row-60-columns-3897.tcap");
    // The screens before the recorded 3 and before the recorded 1. The key 3 of the open
    // text row writes nothing: with a text in the field, Up and 3 would send that text.
    for (screen, key, signed, typed, waits) in [
        (&screens[0], "1", true, "1", false),
        (&screens[0], "3", true, "3", true),
        (&screens[1], "1", true, "\x1b[A1", false),
        (&screens[1], "3", true, "", true),
        (&screens[1], "1", false, "1", false),
    ] {
        let sid = "claude-text-row-tap";
        let (state, silence, written) = first_turn_child(sid, "claude", false);
        state.managed_first_run.remove(sid);
        let grid = || state.grid.vt_log_buffers.get(sid).unwrap();
        grid().lock().resize(rows, cols);
        let mut processor = ChunkProcessor::new(None, None);
        let screen: Vec<&str> = screen.iter().map(String::as_str).collect();
        draw_dialog(&state, &silence, &mut processor, sid, &screen);
        let signature = open_choice_signature(&state, sid);
        let before = written.lock().unwrap().len();
        let result = crate::mcp_http::session::write_pty_input_parts_expected(
            &state,
            sid,
            &[key],
            signed.then_some(signature.as_str()),
        );
        let bytes = written.lock().unwrap()[before..].to_vec();
        let case = format!("key {key}, signed={signed}");
        // Without this code the client waits for a new dialog and keeps its buttons blocked.
        let expected = if typed.is_empty() {
            Err("choice_already_open".to_string())
        } else {
            Ok(())
        };
        assert_eq!(result, expected, "{case}");
        assert_eq!(String::from_utf8(bytes).unwrap(), typed, "{case}");
        // The question ends here only for an answer; the next paint can open it again.
        assert_eq!(waits_with_options(&state, sid), (waits, waits), "{case}");
        close_pty_core(&state, sid, false);
    }
}

/// Catches: open notes of a Codex question whose title stands on two rows and that ask
/// again with each paint, or that keep the wait after the form is gone (#3897-57d6).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn open_codex_notes_ask_once_and_end_with_the_form() {
    let sid = "codex-notes-two-rows";
    let (state, silence, _written) = first_turn_child(sid, "codex", false);
    state.managed_first_run.remove(sid);
    let grid = || state.grid.vt_log_buffers.get(sid).unwrap();
    grid().lock().resize(24, 60);
    let mut processor = ChunkProcessor::new(None, None);
    let notes = |typed: &'static str| {
        [
            "  Question 1/1 (1 unanswered)",
            "  Which size do you want for the container that holds the",
            "  whole build?",
            "",
            "  › 1. Small              Choose the smaller size.",
            "    2. None of the above  Optionally, add details.",
            "",
            typed,
            "",
            "  tab or esc to clear notes | enter to submit answer",
        ]
    };
    let mut events = state.event_bus.subscribe();
    for typed in ["  › Add notes", "  › m", "  › me"] {
        draw_dialog(&state, &silence, &mut processor, sid, &notes(typed));
        assert_eq!(waits_with_options(&state, sid), (true, false), "{typed}");
    }
    let title = "Which size do you want for the container that holds the whole build?";
    let mut asked = 0;
    while let Ok(event) = events.try_recv() {
        if let crate::state::AppEvent::PtyParsed { parsed, .. } = event
            && parsed["type"] == "question"
            && parsed["prompt_text"] == title
        {
            asked += 1;
        }
    }
    assert_eq!(asked, 1);

    // Codex closes the form by itself: no key was typed in this terminal.
    draw_dialog(
        &state,
        &silence,
        &mut processor,
        sid,
        &["• Working (3s • esc to interrupt)"],
    );
    assert_eq!(waits_with_options(&state, sid), (false, false));
    close_pty_core(&state, sid, false);
}

/// Catches: open notes of a Codex question that refuse a typed reply, or notes that end the
/// wait when they open a second time. Constructed from the rows of 0.180.0 (#3897-57d6).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_codex_question_takes_text_in_its_open_notes() {
    let sid = "codex-notes";
    let (state, silence, written) = first_turn_child(sid, "codex", false);
    state.managed_first_run.remove(sid);
    let grid = || state.grid.vt_log_buffers.get(sid).unwrap();
    grid().lock().resize(24, 104);
    let mut processor = ChunkProcessor::new(None, None);
    let options = [
        "  Question 1/1 (1 unanswered)",
        "  Which size?",
        "",
        "  › 1. Small              Choose the smaller size.",
        "    2. None of the above  Optionally, add details in notes (tab)",
        "",
        "  tab to add notes | enter to submit answer | esc to interrupt",
    ];
    let notes = [
        "  Question 1/1 (1 unanswered)",
        "  Which size?",
        "",
        "    1. Small              Choose the smaller size.",
        "  › 2. None of the above  Optionally, add details in notes (tab)",
        "",
        "  › Add notes",
        "",
        "  tab or esc to clear notes | enter to submit answer",
    ];
    for round in 1..=2 {
        draw_dialog(&state, &silence, &mut processor, sid, &options);
        assert_eq!(waits_with_options(&state, sid), (true, true), "{round}");
        crate::mcp_http::session::apply_input_bookkeeping(&state, sid, "\t");
        draw_dialog(&state, &silence, &mut processor, sid, &notes);
        assert_eq!(waits_with_options(&state, sid), (true, false), "{round}");
    }
    let before = written.lock().unwrap().len();
    let AgentSubmissionWrite::Complete { .. } = write_human_reply_to_pty(&state, sid, "medium")
    else {
        panic!("the notes must take the reply");
    };
    let typed = String::from_utf8(written.lock().unwrap()[before..].to_vec()).unwrap();
    assert!(
        typed.contains("medium") && typed.ends_with('\r'),
        "{typed:?}"
    );
    close_pty_core(&state, sid, false);
}
