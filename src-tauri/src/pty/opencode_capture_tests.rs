// OpenCode 2.5.1 mini interface, recorded 2026-12-28. See
// `fixtures/agent_prompts/opencode-2.5.1-mini-permission-3872.md` (80 columns) and
// `opencode-2.5.1-mini-permission-64-columns-3872.md` (64 to 100 columns), and
// `opencode-2.5.1-mini-permission-{reject,always}-step-3897.md` (the second steps).

const OPENCODE_PERMISSION: &str = "opencode-2.5.1-mini-permission-3872.tcap";
const OPENCODE_NARROW: &str = "opencode-2.5.1-mini-permission-64-columns-3872.tcap";
#[cfg(unix)]
const OPENCODE_PLUGIN: &str = "opencode-2.5.1-mini-permission-plugin-3872.tcap";
const OPENCODE_REJECT_STEP: &str = "opencode-2.5.1-mini-permission-reject-step-3897.tcap";
const OPENCODE_ALWAYS_STEP: &str = "opencode-2.5.1-mini-permission-always-step-3897.tcap";
const OPENCODE_44_COLUMNS: &str = "opencode-2.5.1-mini-44-columns-3910.tcap";
const OPENCODE_WORDS: &str = "opencode-2.5.1-mini-dialog-words-30-columns-3907.tcap";
const OPENCODE_SPAWN: &str = "opencode-2.5.1-mini-spawn-3872.tcap";
const OPENCODE_REJECT: &str = "Reject permission\nTell OpenCode what to do differently";
const OPENCODE_REQUEST: &str = "Permission required\n# Shell command\n$ echo done > out.txt";

/// Catches: the 2.5.1 composer read as Unknown, so the session never becomes idle,
/// and a running turn or an open permission dialog read as Ready.
#[test]
fn opencode_2_5_1_captures_are_ready_only_at_the_composer() {
    use AgentScreenActivity::{Ready, Working};
    // Inputs: the prompt text, Enter, Enter on `Allow once`.
    assert_eq!(
        activity_between_inputs(OPENCODE_PERMISSION, "opencode"),
        [
            vec![Ready],
            vec![Ready],
            vec![Working],
            vec![Working, Ready]
        ]
    );
    assert_eq!(
        activity_between_inputs(OPENCODE_SPAWN, "opencode"),
        [vec![Ready]]
    );
}

/// Catches: a running turn read as Ready where OpenCode shortens `esc interrupt` to
/// `esc stop`, so that queued text is typed into it.
#[test]
fn opencode_2_5_1_short_interrupt_hint_is_working() {
    assert_eq!(
        activity_between_inputs(OPENCODE_44_COLUMNS, "opencode"),
        opencode_dialog_words_phases()
    );
}

/// Catches: an idle session that never becomes ready where the menu hint does not fit.
#[test]
fn opencode_2_5_1_is_ready_where_the_menu_hint_does_not_fit() {
    assert_eq!(
        activity_between_inputs(OPENCODE_WORDS, "opencode"),
        opencode_dialog_words_phases()
    );
}

/// Catches: a row without the menu hint read as Ready while it is half painted, while the
/// model is loading or while a turn runs.
#[test]
fn opencode_2_5_1_status_row_without_the_menu_hint_must_fill_the_terminal() {
    use AgentScreenActivity::{Ready, Unknown, Working};
    for (status, columns, expected) in [
        ("Build · m1 · Fake", Some(30), Ready),
        ("Build · m1 · Fake", Some(31), Unknown),
        ("Build · m1 · Fake", None, Unknown),
        ("Build · Claude Opus 5.6 · Fake", Some(40), Ready),
        ("Build · Default model", Some(34), Unknown),
        ("Build · Default…", Some(20), Unknown),
        ("\u{1FBE7} esc stop · m1", Some(20), Working),
        ("\u{1FBE7} m1 · Fake", Some(20), Unknown),
        ("pgup/pgdn scroll", Some(20), Unknown),
        // A hint that no capture shows, next to the menu hint.
        (
            "\u{1FBE7} other hint · Build · m1 · Fake · ctrl+p menu",
            Some(80),
            Unknown,
        ),
    ] {
        let rows = ["┃", "", status].map(str::to_owned);
        assert_eq!(
            detect_agent_screen_activity_at(Some("opencode"), &rows, columns),
            expected,
            "{status:?} at {columns:?}"
        );
    }
}

/// Catches: an answer that names the options of a dialog and blocks typed text at a
/// composer without the menu hint, and an open step of the dialog that does not.
#[test]
fn only_an_open_opencode_dialog_owns_the_keys_at_30_columns() {
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture(OPENCODE_WORDS)).unwrap();
    let (rows, cols) = capture.geometry.expect("real recorded geometry");
    let mut vt_log = crate::state::VtLogBuffer::new(rows, cols, 2000);
    let mut at_inputs = Vec::new();
    for record in &capture.records {
        match record.direction {
            crate::pty_capture::CaptureDirection::Input => at_inputs.push(
                crate::output_parser::opencode_dialog_owns_keys(&vt_log.screen_rows()),
            ),
            _ => {
                vt_log.process(&record.data);
            }
        }
    }
    let end = vt_log.screen_rows();
    assert!(
        end.iter().any(|row| row.contains("△ Allow once")),
        "the answer is still on the screen: {end:#?}"
    );
    assert!(!crate::output_parser::opencode_dialog_owns_keys(&end));
    // Inputs: prompt, Enter, prompt below the answer, Enter, Right, Enter on `Always
    // allow`, Escape, Right, Enter on `Reject`, the reason, Enter.
    assert_eq!(
        at_inputs,
        [
            false, false, false, false, true, true, true, true, true, true, true
        ]
    );
}

/// The activity between the inputs of the captures of 3907 and 3910: prompt, Enter,
/// prompt, Enter, then the seven inputs of the dialog and the last answer.
fn opencode_dialog_words_phases() -> Vec<Vec<AgentScreenActivity>> {
    use AgentScreenActivity::{Ready, Working};
    vec![
        vec![Ready],
        vec![Ready],
        vec![Working, Ready],
        vec![Ready],
        vec![Working],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![Working, Ready],
    ]
}

/// Catches: Ready before the model is loaded, or from output that only looks like
/// the status row.
#[test]
fn opencode_2_5_1_status_row_needs_a_model_and_a_composer() {
    let verdict = |composer: &str, gap: &str, status: &str| {
        let rows = [composer, gap, status].map(str::to_owned);
        detect_agent_screen_activity(Some("opencode"), &rows)
    };
    let ready = "Build · m1 · Fake · ctrl+p menu";
    assert_eq!(verdict("┃", "", ready), AgentScreenActivity::Ready);
    for (composer, gap, status) in [
        ("┃", "", "Default · Default model · ctrl+p menu"),
        ("┃", "", "Build · Default model · ctrl+p menu"),
        ("┃", "", "Build · ctrl+p menu"),
        ("┃", "", "Build · m1 · Fake · ctrl+p"),
        ("┃", "", "  Build · m1 · Fake · ctrl+p menu"),
        ("All done.", "", ready),
        ("┃", "All done.", ready),
    ] {
        assert_eq!(
            verdict(composer, gap, status),
            AgentScreenActivity::Unknown,
            "{composer:?} {gap:?} {status:?}"
        );
    }
}

/// Catches: an open permission dialog without the TUIC plugin that reads as working,
/// buttons that would move with the wrong keys, and a wait that survives the answer.
#[tokio::test]
async fn opencode_permission_dialog_awaits_until_the_answer() {
    let mut at_inputs = Vec::new();
    let mut last = None;
    replay_native_question(OPENCODE_PERMISSION, "opencode", |record, session| {
        let wait = session
            .awaiting_input
            .then(|| session.question_text.clone().unwrap_or_default());
        assert!(session.choice_prompt.is_none(), "no answer buttons");
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            at_inputs.push(wait.clone());
        }
        last = Some(wait);
    });
    assert_eq!(at_inputs, [None, None, Some(OPENCODE_REQUEST.to_owned())]);
    assert_eq!(last, Some(None), "the finished turn has no open question");
}

/// Catches: the second step of `Reject` or of `Always allow` that shows no wait, so the
/// agent reads working while the dialog is still open.
#[tokio::test]
async fn opencode_permission_awaits_in_its_second_step() {
    const ALWAYS: &str =
        "Always allow\nThis will always allow the following patterns for this project.\n- echo *";
    // Inputs: the prompt, Enter, Right to the option, Enter, then Enter on `Reject
    // permission`, or Escape back from `Always allow` to the request.
    for (fixture, inputs, end) in [
        (
            OPENCODE_REJECT_STEP,
            vec![
                None,
                None,
                Some(OPENCODE_REQUEST),
                Some(OPENCODE_REQUEST),
                Some(OPENCODE_REQUEST),
                Some(OPENCODE_REJECT),
            ],
            None,
        ),
        (
            OPENCODE_ALWAYS_STEP,
            vec![
                None,
                None,
                Some(OPENCODE_REQUEST),
                Some(OPENCODE_REQUEST),
                Some(ALWAYS),
            ],
            Some(OPENCODE_REQUEST),
        ),
    ] {
        let mut at_inputs = Vec::new();
        let mut last = None;
        replay_native_question(fixture, "opencode", |record, session| {
            let wait = session
                .awaiting_input
                .then(|| session.question_text.clone().unwrap_or_default());
            assert!(session.choice_prompt.is_none(), "{fixture}: no buttons");
            if record.direction == crate::pty_capture::CaptureDirection::Input {
                at_inputs.push(wait.clone());
            }
            last = wait;
        });
        let at_inputs: Vec<_> = at_inputs.iter().map(Option::as_deref).collect();
        assert_eq!(at_inputs, inputs, "{fixture}");
        assert_eq!(last.as_deref(), end, "{fixture}");
    }
}

/// Catches: a permission dialog below 80 columns, where the options and the key hints
/// stand on two rows, that shows no wait, so the agent reads idle.
#[tokio::test]
async fn opencode_permission_dialog_awaits_at_64_columns() {
    let mut at_inputs = Vec::new();
    let mut last = None;
    replay_native_question(OPENCODE_NARROW, "opencode", |record, session| {
        let wait = session
            .awaiting_input
            .then(|| session.question_text.clone().unwrap_or_default());
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            at_inputs.push(wait.clone());
        }
        last = Some(wait);
    });
    // Inputs: the typed `no`, its Enter.
    let open = Some(OPENCODE_REQUEST.to_owned());
    assert_eq!(at_inputs, [open.clone(), open]);
    assert_eq!(last, Some(None), "the finished turn has no open question");
}

/// Catches: a recorded width at which the permission dialog is not read.
#[test]
fn opencode_permission_dialog_is_read_at_every_recorded_width() {
    let widths: std::collections::BTreeMap<u16, Vec<String>> = serde_json::from_slice(
        &agent_prompt_fixture("opencode-2.5.1-mini-permission-widths-3872.json"),
    )
    .unwrap();
    assert_eq!(
        widths.keys().copied().collect::<Vec<_>>(),
        [64, 72, 76, 80, 84, 90, 100]
    );
    for (width, rows) in widths {
        assert_eq!(
            crate::output_parser::opencode_permission_text(&rows).as_deref(),
            Some(OPENCODE_REQUEST),
            "{width} columns"
        );
        assert!(
            crate::output_parser::opencode_dialog_owns_keys(&rows),
            "{width} columns"
        );
    }
}

/// Catches: a step of the compact dialog that is not read, or a wait from an older answer
/// that names the options.
#[test]
fn opencode_dialog_steps_are_read_from_20_to_52_columns() {
    let widths: std::collections::BTreeMap<u16, std::collections::BTreeMap<String, Vec<String>>> =
        serde_json::from_slice(&agent_prompt_fixture(
            "opencode-2.5.1-mini-dialog-steps-3911.json",
        ))
        .unwrap();
    let texts = |step: &str| -> Vec<Option<String>> {
        widths
            .values()
            .map(|steps| crate::output_parser::opencode_dialog_text(&steps[step]))
            .collect()
    };
    let some = |texts: [&str; 4]| texts.map(|text| Some(text.to_owned())).to_vec();
    assert_eq!(widths.keys().copied().collect::<Vec<_>>(), [20, 30, 44, 52]);
    assert_eq!(
        texts("request"),
        some([
            "Permission required\n# Shell command\n$ echo done > out.\ntxt",
            OPENCODE_REQUEST,
            OPENCODE_REQUEST,
            OPENCODE_REQUEST,
        ])
    );
    assert_eq!(
        texts("always"),
        some([
            "Always allow\nThis will always\nallow the\nfollowing patterns\nfor this project.\n- echo *",
            "Always allow\nThis will always allow the\nfollowing patterns for this\nproject.\n- echo *",
            "Always allow\nThis will always allow the following\npatterns for this project.\n- echo *",
            "Always allow\nThis will always allow the following patterns for\nthis project.\n- echo *",
        ])
    );
    assert_eq!(texts("reject"), some([OPENCODE_REJECT; 4]));
    assert_eq!(texts("reason"), some([OPENCODE_REJECT; 4]));
    assert_eq!(texts("answer"), [None, None, None, None]);
}

/// Catches: an open dialog at 30 columns that shows no wait, or a wait that stays after
/// the answer.
#[tokio::test]
async fn opencode_compact_dialog_awaits_until_the_answer() {
    const ALWAYS: &str =
        "Always allow\nThis will always allow the\nfollowing patterns for this\nproject.\n- echo *";
    let mut at_inputs = Vec::new();
    let mut last = None;
    replay_native_question(OPENCODE_WORDS, "opencode", |record, session| {
        let wait = session
            .awaiting_input
            .then(|| session.question_text.clone().unwrap_or_default());
        assert!(session.choice_prompt.is_none(), "no answer buttons");
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            at_inputs.push(wait.clone());
        }
        last = wait;
    });
    let at_inputs: Vec<_> = at_inputs.iter().map(Option::as_deref).collect();
    // Inputs: prompt, Enter, prompt, Enter, Right, Enter on `Always allow`, Escape, Right,
    // Enter on `Reject`, the reason, Enter.
    assert_eq!(
        at_inputs,
        [
            None,
            None,
            None,
            None,
            Some(OPENCODE_REQUEST),
            Some(OPENCODE_REQUEST),
            Some(ALWAYS),
            Some(OPENCODE_REQUEST),
            Some(OPENCODE_REQUEST),
            Some(OPENCODE_REJECT),
            Some(OPENCODE_REJECT),
        ]
    );
    assert_eq!(last, None, "the finished turn has no open question");
}

/// Catches: a dialog whose rows break in a way that is not recorded and that lets typed
/// text pass; or words of a dialog in the transcript that block the composer below.
#[test]
fn any_part_of_an_opencode_dialog_owns_the_keys() {
    let owns = |rows: &[&str]| {
        let rows: Vec<String> = rows.iter().map(|row| (*row).to_owned()).collect();
        crate::output_parser::opencode_dialog_owns_keys(&rows)
    };
    for dialog in [
        // Labels stacked in columns, below a complete title.
        vec![
            "△ Permission required",
            "$ rm x",
            "Allow   Always   Reject",
            "once    allow",
        ],
        // A broken title and no key hints.
        vec!["△ Permission", "required", "$ rm x"],
        // Only the options fit, or only the hints, or a word of each per row.
        vec!["$ rm x", "Allow once   Always allow   Reject"],
        vec!["$ rm x", "⇆ select  enter confirm"],
        vec!["$ rm x", "enter", "confirm", "esc", "reject"],
        vec!["$ rm x     █", "Allow      █", "once       █"],
        // The next step of `Always allow`: other labels, the same keys.
        vec![
            "△ Always allow",
            "Confirm   Cancel",
            "⇆ select  enter confirm",
        ],
    ] {
        assert!(owns(&dialog), "{dialog:?}");
    }
    let menu = "Build · m1 · Fake · ctrl+p menu";
    assert!(!owns(&[
        "Press Allow once, then enter confirm.",
        "┃",
        "",
        menu
    ]));
    assert!(!owns(&["All done.", "┃", "", menu]));
    assert!(!owns(&["$ cargo test", "ok"]));
    // Without the menu hint only the frame proves the composer, and a mark from its first
    // row on still counts: in the full interface the dialog itself can have a frame.
    let status = "Build · m1 · Fake";
    assert!(!owns(&["△ Allow once", "", "┃", "┃ draft", "", status]));
    assert!(owns(&["△ Allow once", "", status]));
    assert!(owns(&["┃ △ Permission", "┃ $ rm x", "", status]));
    assert!(owns(&["┃ prompt", "", "Allow once   Reject"]));
    assert!(owns(&["┃ prompt", "", "△ Permission", "$ rm x"]));
}

/// Catches: a wait of the TUIC plugin, reported before the dialog is painted, that
/// reaches the user or the parent without the request.
#[cfg(unix)]
#[tokio::test]
async fn an_opencode_permission_of_the_plugin_has_the_text_of_its_dialog() {
    let sid = "opencode-plugin-permission";
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture(OPENCODE_PLUGIN)).unwrap();
    let (rows, cols) = capture.geometry.expect("real recorded geometry");
    let (state, silence, _written) = first_turn_child(sid, "opencode", false);
    install_test_grid(&state, sid, rows, cols, 2000);
    let mut events = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut waits = vec![None];
    let mut replay = |text: &str| {
        processor.process_chunk(text, &silence, sid, &state);
        apply_first_turn_events(&state, &mut events);
        let session = state.session_state_with_shell(sid).unwrap();
        let wait = session
            .awaiting_input
            .then(|| session.question_text.clone().unwrap_or_default());
        if waits.last() != Some(&wait) {
            waits.push(wait);
        }
    };
    for record in &capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            replay(std::str::from_utf8(&record.data).expect("UTF-8 terminal output"));
        }
    }
    // The same report once more, after the paint.
    replay("\x1b]7770;state=awaiting\x07");
    assert_eq!(
        waits,
        [None, Some(String::new()), Some(OPENCODE_REQUEST.to_owned())]
    );
    let prompts: Vec<String> = state
        .agent_inbox
        .get("parent")
        .unwrap()
        .iter()
        .filter_map(|mail| serde_json::from_str::<serde_json::Value>(&mail.content).ok())
        .filter(|mail| mail["state"] == "awaiting_input")
        .map(|mail| mail["prompt"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(prompts, ["", OPENCODE_REQUEST]);
}

/// Catches: a wait that stays after the dialog was closed without a key in this
/// terminal. The replay leaves out the recorded input.
#[tokio::test]
async fn opencode_permission_wait_ends_when_the_dialog_leaves_the_screen() {
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture(OPENCODE_PERMISSION)).unwrap();
    let (rows, cols) = capture.geometry.expect("real recorded geometry");
    let sid = "opencode-permission-closed-elsewhere";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "opencode");
    install_test_grid(&state, sid, rows, cols, 2000);
    let mut events = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut waits = vec![None];
    for record in capture.records {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        processor.process_chunk(
            std::str::from_utf8(&record.data).expect("UTF-8 terminal output"),
            &silence,
            sid,
            &state,
        );
        while let Ok(event) = events.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
        let session = state.session_state_with_shell(sid).unwrap();
        let wait = session
            .awaiting_input
            .then(|| session.question_text.clone().unwrap_or_default());
        if waits.last() != Some(&wait) {
            waits.push(wait);
        }
    }
    assert_eq!(waits, [None, Some(OPENCODE_REQUEST.to_owned()), None]);
}

/// Catches: a typed reply such as "no" to an open permission dialog. Its Enter confirms
/// the selected `Allow once`, so the reply would approve the command. Recorded at 64
/// columns: the reply `no` ran the command.
#[cfg(unix)]
#[tokio::test]
async fn a_typed_reply_is_refused_while_the_opencode_permission_dialog_is_open() {
    // The dialog is open from 75.25 s to the recorded Enter at 141.41 s, and from
    // 6.63 s to the recorded `no` at 134.85 s. The last case breaks the narrow options
    // in a way that is not recorded: no reader finds a question there. The second steps
    // are open from 17.04 s to 21.02 s.
    let broken = "\x1b[2J\x1b[H$ echo done > out.txt\r\n Allow   Always   Reject\r\n once    allow\r\n \u{21C6} select";
    for (fixture, until_us, repaint) in [
        (OPENCODE_PERMISSION, 100_000_000, None),
        (OPENCODE_NARROW, 100_000_000, None),
        (OPENCODE_NARROW, 100_000_000, Some(broken)),
        (OPENCODE_REJECT_STEP, 20_000_000, None),
        (OPENCODE_ALWAYS_STEP, 20_000_000, None),
    ] {
        let case = format!("{fixture}, repaint {}", repaint.is_some());
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture)).unwrap();
        let (rows, cols) = capture.geometry.expect("real recorded geometry");
        let sid = "opencode-permission-reply";
        let (state, silence) = chunk_trace_state(sid);
        set_test_agent(&state, sid, "opencode");
        install_test_grid(&state, sid, rows, cols, 2000);
        let bytes = insert_recording_session(&state, sid);
        let mut events = state.event_bus.subscribe();
        let mut processor = ChunkProcessor::new(None, None);
        for record in capture.records {
            if record.direction == crate::pty_capture::CaptureDirection::Output
                && record.elapsed_us < until_us
            {
                processor.process_chunk(
                    std::str::from_utf8(&record.data).expect("UTF-8 terminal output"),
                    &silence,
                    sid,
                    &state,
                );
            }
        }
        if let Some(repaint) = repaint {
            processor.process_chunk(repaint, &silence, sid, &state);
        }
        while let Ok(event) = events.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
        assert_eq!(
            state.session_state_with_shell(sid).unwrap().awaiting_input,
            repaint.is_none(),
            "{case}"
        );
        // The emulator answers the terminal queries of the capture through the writer.
        let replayed = bytes.lock().unwrap().len();
        let result = write_human_reply_to_pty(&state, sid, "no");
        assert!(
            matches!(
                result,
                AgentSubmissionWrite::Rejected {
                    reason: "selection_required",
                    ..
                }
            ),
            "{case}: {result:?}"
        );
        // Text that TUIC types by itself, such as a mail notice, waits as well.
        assert_eq!(
            agent_submission_rejection(&state, sid, false),
            Some(("awaiting_input", "empty")),
            "{case}"
        );
        #[cfg(feature = "dictation")]
        assert_eq!(
            write_voice_turn(&state, sid, "no"),
            Ok(VoiceWrite::Held(VoiceHold::Question)),
            "{case}"
        );
        assert_eq!(
            bytes.lock().unwrap().len(),
            replayed,
            "{case}: nothing is typed"
        );
    }
}

/// Catches: the first prompt of a spawned OpenCode 2.5.1 is never typed, because the
/// start sends no idle report and its composer was not read.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn first_prompt_is_typed_at_the_recorded_opencode_2_5_1_composer() {
    tokio::time::pause();
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture(OPENCODE_SPAWN)).unwrap();
    let (rows, cols) = capture.geometry.expect("real recorded geometry");
    let sid = "opencode-first-prompt";
    let (state, silence) = chunk_trace_state(sid);
    {
        // The spawn runs OpenCode itself; the test child only holds the PTY.
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.agent_type = Some("opencode".into());
        session.agent_type_from_run_config = true;
        session.spawn_root_role = crate::state::SpawnRootRole::DirectProgram;
    }
    install_test_grid(&state, sid, rows, cols, 2000);
    let bytes = insert_recording_session(&state, sid);
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(SHELL_BUSY, std::sync::atomic::Ordering::Release);
    state.managed_first_run.insert(
        sid.into(),
        crate::state::ManagedFirstRun {
            expects_first_turn: true,
            ..Default::default()
        },
    );
    state.pending_initial_prompts.insert(
        sid.into(),
        crate::state::PendingInitialPrompt::new("do the task"),
    );
    state
        .pending_injections
        .entry(sid.into())
        .or_default()
        .push_back(crate::state::PendingInjection::initial_prompt(
            "do the task",
        ));

    let mut processor = ChunkProcessor::new(None, None);
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            processor.process_chunk(
                std::str::from_utf8(&record.data).expect("UTF-8 terminal output"),
                &silence,
                sid,
                &state,
            );
        }
    }
    // The emulator answers the terminal queries of the capture through the writer.
    let replayed = bytes.lock().unwrap().len();
    {
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.background_probe_satisfied_turn_epoch = Some(session.turn_epoch);
    }
    {
        let mut silence = silence.lock();
        let settled = std::time::Instant::now() - std::time::Duration::from_secs(60);
        silence.last_output_at = settled;
        silence.last_chunk_at = settled;
        silence.screen_ready_pending_since = Some(settled);
    }

    let running = Arc::new(AtomicBool::new(true));
    spawn_silence_timer(silence, running.clone(), sid.into(), state.clone());
    tokio::task::yield_now().await;
    tokio::time::advance(SILENCE_CHECK_INTERVAL + std::time::Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    running.store(false, Ordering::Release);

    for _ in 0..300 {
        if bytes.lock().unwrap().ends_with(b"\r") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let typed = String::from_utf8(bytes.lock().unwrap()[replayed..].to_vec()).unwrap();
    assert_eq!(typed.matches("do the task").count(), 1, "{typed:?}");
    assert!(typed.ends_with('\r'), "{typed:?}");
}
