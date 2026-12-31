// Awaiting-signal fixtures: managed children that have not started a turn yet.
// See codex-0.180.0-new-model-dialog-3851.md for provenance and SHA-256.

/// The state, its silence state and what TUIC writes to the child.
#[cfg(unix)]
type FirstTurnChild = (
    Arc<AppState>,
    Arc<Mutex<SilenceState>>,
    Arc<std::sync::Mutex<Vec<u8>>>,
);

/// A managed child of `parent` with a live PTY.
#[cfg(unix)]
fn first_turn_child(sid: &str, agent: &str, expects_first_turn: bool) -> FirstTurnChild {
    let (state, silence) = chunk_trace_state(sid);
    state.config.write().progress_tracking = false;
    let written = insert_recording_session(&state, sid);
    set_test_agent(&state, sid, agent);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .spawn_root_role = crate::state::SpawnRootRole::DirectProgram;
    state
        .session_maps
        .session_parent
        .insert(sid.into(), "parent".into());
    state.agent_inbox.entry("parent".into()).or_default();
    state.peer_agents.insert(
        sid.into(),
        crate::state::PeerAgent {
            tuic_session: sid.into(),
            mcp_session_id: "fixture".into(),
            name: "worker".into(),
            project: None,
            registered_at: 1,
        },
    );
    state.managed_first_run.insert(
        sid.into(),
        crate::state::ManagedFirstRun {
            expects_first_turn,
            ..Default::default()
        },
    );
    (state, silence, written)
}

/// The mail of the parent as `state/dialog kind`.
#[cfg(unix)]
fn first_turn_parent_mail(state: &AppState) -> Vec<String> {
    state
        .agent_inbox
        .get("parent")
        .unwrap()
        .iter()
        .filter_map(|mail| serde_json::from_str::<serde_json::Value>(&mail.content).ok())
        .map(|mail| {
            format!(
                "{}/{}",
                mail["state"].as_str().unwrap_or_default(),
                mail["dialog_kind"].as_str().unwrap_or_default()
            )
        })
        .collect()
}

#[cfg(unix)]
fn apply_first_turn_events(
    state: &Arc<AppState>,
    events: &mut crate::app_event_bus::AppEventReceiver,
) {
    while let Ok(event) = events.try_recv() {
        crate::state::tests_support::apply_replay_event(state, &event);
    }
}

/// Catches: the new-model dialog of Codex stays "idle" without a Needs you item,
/// TUIC chooses a model by itself, or the `›` of an option reads as the composer
/// (#3851-e996).
#[cfg(unix)]
#[test]
fn codex_new_model_dialog_waits_for_the_user() {
    let sid = "codex-new-model-3851";
    let (state, silence, written) = first_turn_child(sid, "codex", true);
    state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .resize(37, 132);
    let mut events = state.event_bus.subscribe();
    let fixture: serde_json::Value = serde_json::from_slice(&agent_prompt_fixture(
        "codex-0.180.0-new-model-dialog-3851.json",
    ))
    .unwrap();
    let rows: Vec<String> = serde_json::from_value(fixture["rows"].clone()).unwrap();
    let paint = format!("\x1b[2J\x1b[H{}", rows.join("\r\n"));
    ChunkProcessor::new(None, None).process_chunk(&paint, &silence, sid, &state);
    apply_first_turn_events(&state, &mut events);

    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert_eq!(snapshot.agent_state.as_deref(), Some("awaiting_input"));
    assert_eq!(
        snapshot.question_text.as_deref(),
        Some(
            "Meet GPT-6 Luna\nOur latest Luna is significantly more efficient, so your usage \
             limits go even further. Reach for it for any job that doesn't\nrequire frontier \
             intelligence.\n› 1. Try new model\n2. Use existing model"
        )
    );
    for _ in 0..3 {
        startup_dialog::advance_managed_answer(&state, sid);
        first_turn::watch_startup_screen(&state, sid);
        apply_first_turn_events(&state, &mut events);
    }
    assert_eq!(first_turn_parent_mail(&state), ["awaiting_input/new_model"]);
    assert_eq!(dialog_answers(&written), b"");

    // Constructed: the user moved the selection to the second option.
    let moved: Vec<String> = rows
        .iter()
        .map(|row| row.replace("› 1.", "  1.").replace("  2. Use", "› 2. Use"))
        .collect();
    assert_eq!(
        detect_codex_screen_activity(&moved),
        AgentScreenActivity::Unknown
    );
}

/// Catches: a startup screen that TUIC does not know counts as an ended turn, so
/// the parent hears that the child stopped and the reprompt is typed into the
/// dialog (#3851-e996).
#[cfg(unix)]
#[test]
fn unknown_startup_screen_is_a_question_and_not_an_ended_turn() {
    let sid = "unknown-startup-3851";
    let (state, silence, written) = first_turn_child(sid, "claude", true);
    let mut events = state.event_bus.subscribe();
    let mut reader = ChunkProcessor::new(None, None);
    // Constructed: no adapter knows this screen.
    reader.process_chunk(
        "\x1b[2J\x1b[HPick a color theme\r\n\r\n  Dark\r\n  Light",
        &silence,
        sid,
        &state,
    );
    apply_first_turn_events(&state, &mut events);
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(SHELL_BUSY, Ordering::Release);
    assert!(try_shell_transition(
        &state, sid, SHELL_BUSY, SHELL_IDLE, true
    ));
    silence.lock().confirm_idle();
    apply_first_turn_events(&state, &mut events);
    let agent_state = || state.session_state_with_shell(sid).unwrap().agent_state;
    assert_eq!(agent_state().as_deref(), Some("starting"));

    for now in [0, 60_000, 120_000] {
        crate::agent_health::report_stops(&state, now, &mut || Some(vec![]));
        wait_for_injection_queue();
    }
    state
        .pending_injections
        .entry(sid.into())
        .or_default()
        .push_back(crate::state::PendingInjection::initial_prompt(
            "do the task",
        ));
    flush_pending_injections_blocking(&state, sid);
    assert_eq!(first_turn_parent_mail(&state), Vec::<String>::new());
    assert_eq!(dialog_answers(&written), b"");
    // The entry stayed in the queue; the rest of the test needs an empty one.
    assert_eq!(clear_queued_commands(&state, sid), 1);

    silence.lock().last_output_at = std::time::Instant::now() - SILENCE_QUESTION_THRESHOLD;
    // A draft hides the composer: that screen is not a dialog.
    let mut draft = InputLineBuffer::new();
    draft.feed("my own prompt");
    state
        .session_maps
        .input_buffers
        .insert(sid.into(), Mutex::new(draft));
    first_turn::watch_startup_screen(&state, sid);
    apply_first_turn_events(&state, &mut events);
    assert_eq!(first_turn_parent_mail(&state), Vec::<String>::new());
    state.session_maps.input_buffers.remove(sid);

    for _ in 0..2 {
        first_turn::watch_startup_screen(&state, sid);
        apply_first_turn_events(&state, &mut events);
    }
    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert_eq!(snapshot.agent_state.as_deref(), Some("awaiting_input"));
    assert_eq!(
        snapshot.question_text.as_deref(),
        Some("Pick a color theme\nDark\nLight")
    );
    assert_eq!(
        first_turn_parent_mail(&state),
        ["awaiting_input/unrecognised"]
    );

    // The user answered: the composer is on screen.
    let rule = "─".repeat(80);
    reader.process_chunk(
        &format!("\x1b[2J\x1b[H{rule}\r\n❯\r\n{rule}"),
        &silence,
        sid,
        &state,
    );
    apply_first_turn_events(&state, &mut events);
    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert_eq!(
        (snapshot.awaiting_input, snapshot.question_text),
        (false, None)
    );
    assert_eq!(dialog_answers(&written), b"");
}

/// Catches: a child whose queued first prompt the user removed stays "starting"
/// at a ready composer for ever (#3851-e996).
#[cfg(unix)]
#[test]
fn a_cleared_first_prompt_ends_the_start() {
    let sid = "cleared-first-prompt-3851";
    let (state, silence, _written) = first_turn_child(sid, "codex", true);
    silence.lock().cached_screen_activity = AgentScreenActivity::Ready;
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(SHELL_IDLE, Ordering::Release);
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
    let agent_state = || state.session_state_with_shell(sid).unwrap().agent_state;
    assert_eq!(agent_state().as_deref(), Some("starting"));
    assert_eq!(clear_queued_commands(&state, sid), 1);
    assert_eq!(agent_state().as_deref(), Some("idle"));
}

/// Catches: the output of a working one-shot child (`codex exec`), which never
/// paints a composer, becomes a question for the user (#3851-e996).
#[cfg(unix)]
#[test]
fn a_quiet_one_shot_child_raises_no_question() {
    let sid = "one-shot-3851";
    let (state, silence, _written) = first_turn_child(sid, "codex", false);
    let mut events = state.event_bus.subscribe();
    // Constructed: plain output without a composer or a working row.
    ChunkProcessor::new(None, None).process_chunk(
        "\x1b[2J\x1b[HReading the repository\r\nRunning the checks",
        &silence,
        sid,
        &state,
    );
    apply_first_turn_events(&state, &mut events);
    silence.lock().last_output_at = std::time::Instant::now() - SILENCE_QUESTION_THRESHOLD;
    first_turn::watch_startup_screen(&state, sid);
    apply_first_turn_events(&state, &mut events);
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(SHELL_IDLE, Ordering::Release);
    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert_eq!(snapshot.question_text, None);
    assert_eq!(snapshot.agent_state.as_deref(), Some("idle"));
    assert_eq!(first_turn_parent_mail(&state), Vec::<String>::new());
}

/// Catches: the banner of a slow start, or the echo of the first prompt after the banner left
/// the screen, is sent to the parent as a question (#3925-3f69, #3943-0620);
/// or a dialog below that banner, or a start that never ends, is no longer reported.
#[cfg(unix)]
#[test]
fn a_slow_start_screen_asks_nothing() {
    const EGO: &str = "ego-0.5.9-child-permission-80-columns-3893.tcap";
    const ECHO: &str = "ego-0.5.9-start-prompt-echo-3943.tcap";
    const CODEX: &str = "codex-0.180.0-two-questions-3894.tcap";
    const CLAUDE: &str = "claude-2.1.358-checkbox-digit-cancel-3766.tcap";
    let long = first_turn::STARTUP_LIMIT;
    // The recorded output up to `last`, then constructed text.
    for (agent, fixture, last, below, quiet_for, asks) in [
        ("ego", EGO, 1, "", SILENCE_QUESTION_THRESHOLD, false),
        ("ego", EGO, 5, "", SILENCE_QUESTION_THRESHOLD, false),
        ("ego", EGO, 6, "", SILENCE_QUESTION_THRESHOLD, false),
        ("ego", EGO, 5, "", long, true),
        (
            "ego",
            EGO,
            5,
            "\r\nChoose a profile:",
            SILENCE_QUESTION_THRESHOLD,
            true,
        ),
        ("ego", ECHO, 0, "", SILENCE_QUESTION_THRESHOLD, false),
        ("ego", ECHO, 1, "", SILENCE_QUESTION_THRESHOLD, false),
        (
            "ego",
            ECHO,
            0,
            "\r\n> Can you fix this?\r\n",
            SILENCE_QUESTION_THRESHOLD,
            false,
        ),
        (
            "ego",
            ECHO,
            0,
            "\r\nTrust project files in /work/project? [y/N] ",
            SILENCE_QUESTION_THRESHOLD,
            true,
        ),
        // Codex paints its logo and its composer at once.
        ("codex", CODEX, 12, "", long, false),
        ("codex", CODEX, 21, "", long, false),
        // Claude paints its banner and its composer at once: the screen is blank before.
        ("claude", CLAUDE, 7, "", long, false),
    ] {
        let sid = "slow-start";
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture)).unwrap();
        let (rows, cols) = capture.geometry.expect("real recorded geometry");
        let mut output: Vec<u8> = capture.records[..=last]
            .iter()
            .filter(|record| record.direction == crate::pty_capture::CaptureDirection::Output)
            .flat_map(|record| record.data.clone())
            .collect();
        output.extend_from_slice(below.as_bytes());
        let (state, silence, _written) = first_turn_child(sid, agent, true);
        state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .resize(rows, cols);
        let mut events = state.event_bus.subscribe();
        ChunkProcessor::new(None, None).process_chunk(
            &String::from_utf8(output).unwrap(),
            &silence,
            sid,
            &state,
        );
        apply_first_turn_events(&state, &mut events);
        silence.lock().last_output_at = std::time::Instant::now() - quiet_for;
        first_turn::watch_startup_screen(&state, sid);
        apply_first_turn_events(&state, &mut events);
        let mail: &[&str] = if asks {
            &["awaiting_input/unrecognised"]
        } else {
            &[]
        };
        let case = format!("{fixture} up to {last} {below:?}, quiet for {quiet_for:?}");
        assert_eq!(first_turn_parent_mail(&state), mail, "{case}");
        let session = state.session_state_with_shell(sid).unwrap();
        assert_eq!(session.awaiting_input, asks, "{case}");
        close_pty_core(&state, sid, false);
    }
}

/// Catches: a Codex that keeps the first prompt until its slow startup ends becomes a
/// question with the banner and the prompt as text; or an unread screen without that
/// row is no longer reported (#3880-c92a).
#[cfg(unix)]
#[test]
fn a_codex_that_waits_for_its_own_startup_asks_nothing() {
    // Text of a live 0.180.0 child at 80 columns; the blank rows are as recorded in other
    // starts of that version. A prompt of two rows is not read as the composer.
    let rows = |last: &str| {
        [
            "",
            "  >_ OpenAI Codex (v0.180.0)",
            "     ~/projects/example",
            "",
            "",
            "› Throwaway live check KEY-77. Reply with the single word ready and end your",
            "  turn. Use no tools.",
            "",
            "  GPT-6.1 Sol default · ~/projects/example",
            last,
        ]
        .join("\r\n")
    };
    for (last, kind, mail) in [
        ("  Waiting for startup  · esc cancel", None, vec![]),
        (
            "  Context 100% left",
            Some("unrecognised"),
            vec!["awaiting_input/unrecognised"],
        ),
    ] {
        let sid = "codex-own-startup";
        let (state, silence, _written) = first_turn_child(sid, "codex", true);
        state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .resize(40, 80);
        let mut events = state.event_bus.subscribe();
        ChunkProcessor::new(None, None).process_chunk(
            &format!("\x1b[2J\x1b[H{}", rows(last)),
            &silence,
            sid,
            &state,
        );
        apply_first_turn_events(&state, &mut events);
        silence.lock().last_output_at = std::time::Instant::now() - SILENCE_QUESTION_THRESHOLD;
        first_turn::watch_startup_screen(&state, sid);
        apply_first_turn_events(&state, &mut events);
        let session = state.session_state_with_shell(sid).unwrap();
        assert_eq!(session.awaiting_input, kind.is_some(), "{last:?}");
        assert_eq!(
            session.startup_dialog.map(|dialog| dialog.kind).as_deref(),
            kind,
            "{last:?}"
        );
        assert_eq!(first_turn_parent_mail(&state), mail, "{last:?}");
        assert!(
            first_turn::pending(&state, sid),
            "{last:?}: the turn has not started"
        );
        if kind.is_some() {
            continue;
        }

        // Codex reports idle while the row is still there: no turn has ended.
        ChunkProcessor::new(None, None).process_chunk(
            "\x1b]7501;state=idle:app=codex\x07",
            &silence,
            sid,
            &state,
        );
        apply_first_turn_events(&state, &mut events);
        // The first idle report waits for a process snapshot; until then the child works.
        state
            .process_snapshot_cache
            .store(Some(vec![process(10, 1, "codex", "codex")]));
        assert!(refresh_background_work_from_cached_snapshot(
            &state,
            sid,
            10,
            "codex",
            0,
            state.process_snapshot_cache.load(),
        ));
        let session = state.session_state_with_shell(sid).unwrap();
        assert_eq!(session.agent_state.as_deref(), Some("starting"));
        assert_eq!(first_turn_parent_mail(&state), Vec::<String>::new());

        // A startup that never ends reaches the user after all.
        silence.lock().last_output_at = std::time::Instant::now() - first_turn::STARTUP_LIMIT;
        first_turn::watch_startup_screen(&state, sid);
        apply_first_turn_events(&state, &mut events);
        assert_eq!(
            first_turn_parent_mail(&state),
            ["awaiting_input/unrecognised"]
        );
    }
}

/// Catches: the trust question of Grok or Antigravity reaches the user and the parent
/// without its folder and options, because the program reports only that it waits; the
/// parent hears of it twice; the sign-in that Antigravity does by itself becomes a
/// question; or the answer does not clear it (#3881-1f6c). The recordings of the newer
/// versions end with the question open.
#[cfg(unix)]
#[test]
fn a_startup_question_that_the_program_reports_has_the_text_of_its_screen() {
    let grok = [
        "Do you trust the contents of this directory?",
        "y Yes, proceed",
        "n No, quit",
    ];
    let agy = [
        "Do you trust the contents of this project?",
        "> Yes, I trust this folder",
        "No, exit",
    ];
    for (fixture, agent, folder, expected, answered) in [
        (
            "grok-1.0.92-osc7501-reports-3173.tcap",
            "grok",
            "/psp-live-grok",
            grok,
            true,
        ),
        (
            "grok-1.0.116-trust-3881.tcap",
            "grok",
            "/trust-grok",
            grok,
            false,
        ),
        (
            "agy-1.5.10-osc7501-reports-3173.tcap",
            "agy",
            "/psp-live-agy",
            agy,
            true,
        ),
        ("agy-1.6.1-trust-3881.tcap", "agy", "/trust-agy", agy, false),
    ] {
        let sid = "reported-startup-question";
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture)).unwrap();
        let (rows, cols) = capture.geometry.expect("real recorded geometry");
        let (state, silence, _written) = first_turn_child(sid, agent, true);
        state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .resize(rows, cols);
        let mut events = state.event_bus.subscribe();
        let mut processor = ChunkProcessor::new(None, None);
        // From the support query of the program: the shell drew what stands before it.
        let mut records = capture
            .records
            .iter()
            .skip_while(|record| !String::from_utf8_lossy(&record.data).contains("\x1b]7501;?"));
        let (mut waits, mut reported) = (false, false);
        for record in records.by_ref() {
            match record.direction {
                crate::pty_capture::CaptureDirection::Output => {}
                crate::pty_capture::CaptureDirection::Input => break,
                _ => continue,
            }
            let text = String::from_utf8_lossy(&record.data);
            reported |= text.contains("state=blocked:kind=permission");
            processor.process_chunk(&text, &silence, sid, &state);
            waits |= text.contains("state=blocked");
            if waits {
                // The spinner of the sign-in does not move this clock (recorded: 3.3 s).
                silence.lock().last_output_at =
                    std::time::Instant::now() - SILENCE_QUESTION_THRESHOLD;
            }
            first_turn::watch_startup_screen(&state, sid);
            apply_first_turn_events(&state, &mut events);
            // The dialog parser of Antigravity gives the title at once.
            let title = (reported && agent == "agy").then(|| agy[0].to_string());
            let session = state.session_state_with_shell(sid).unwrap();
            assert_eq!(
                (session.awaiting_input, session.question_text),
                (title.is_some(), title),
                "{fixture}: before the paint is finished"
            );
        }
        assert!(reported, "{fixture} holds the report of the trust question");
        assert_eq!(first_turn_parent_mail(&state), Vec::<String>::new());

        silence.lock().last_chunk_at = std::time::Instant::now() - AGENT_READY_CONFIRM;
        for _ in 0..2 {
            first_turn::watch_startup_screen(&state, sid);
            apply_first_turn_events(&state, &mut events);
        }
        let session = state.session_state_with_shell(sid).unwrap();
        assert!(session.awaiting_input, "{fixture}");
        let question = session.question_text.unwrap();
        for text in expected.into_iter().chain([folder]) {
            assert!(question.contains(text), "{text:?} missing: {question:?}");
        }
        assert_eq!(
            session.choice_prompt.map(|choice| choice.options.len()),
            (agent == "agy").then_some(2),
            "{fixture}: the full text keeps the options"
        );
        assert_eq!(
            first_turn_parent_mail(&state),
            ["awaiting_input/unrecognised"],
            "{fixture}"
        );
        {
            let inbox = state.agent_inbox.get("parent").unwrap();
            let mail: serde_json::Value = serde_json::from_str(&inbox[0].content).unwrap();
            assert_eq!(mail["prompt"].as_str(), Some(question.as_str()));
        }

        // The user answered: the next output of the program reports idle.
        let answer =
            records.find(|record| record.direction == crate::pty_capture::CaptureDirection::Output);
        assert_eq!(answer.is_some(), answered, "{fixture}");
        let Some(answer) = answer else { continue };
        let text = String::from_utf8_lossy(&answer.data);
        assert!(text.contains("\x1b]7501;state=idle"), "{fixture}");
        processor.process_chunk(&text, &silence, sid, &state);
        apply_first_turn_events(&state, &mut events);
        assert!(
            !state.session_state_with_shell(sid).unwrap().awaiting_input,
            "{fixture}: the answer clears the question"
        );
    }
}

/// Catches: a text that the user types into a child without a first prompt, and
/// leaves there, becomes a startup question (#3851-e996).
#[cfg(unix)]
#[test]
fn a_draft_in_a_child_without_a_first_prompt_raises_no_question() {
    let sid = "own-draft-3851";
    let (state, silence, _written) = first_turn_child(sid, "claude", false);
    let mut events = state.event_bus.subscribe();
    let rule = "─".repeat(80);
    // Constructed: the composer with a draft that TUIC did not track.
    ChunkProcessor::new(None, None).process_chunk(
        &format!("\x1b[2J\x1b[H{rule}\r\n❯ my own prompt\r\n{rule}"),
        &silence,
        sid,
        &state,
    );
    apply_first_turn_events(&state, &mut events);
    assert_eq!(
        silence.lock().cached_screen_activity,
        AgentScreenActivity::Unknown
    );
    silence.lock().last_output_at = std::time::Instant::now() - SILENCE_QUESTION_THRESHOLD;
    first_turn::watch_startup_screen(&state, sid);
    apply_first_turn_events(&state, &mut events);
    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert_eq!(
        (snapshot.awaiting_input, snapshot.question_text),
        (false, None)
    );
    assert_eq!(first_turn_parent_mail(&state), Vec::<String>::new());
}

/// Catches: the `blocked` report that Claude 2.1.358 sends right after it paints the
/// trust dialog makes a wait and a parent mail without a text while TUIC answers the
/// dialog; or the question is lost when TUIC gives up (#3878-5e9b).
#[cfg(unix)]
#[test]
fn a_dialog_that_tuic_answers_is_a_question_only_after_tuic_gives_up() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-2.1.358-startup-ignored-answer-3815.tcap",
    ))
    .unwrap();
    let (rows, cols) = capture.geometry.expect("real recorded geometry");
    let sid = "answered-dialog-3878";
    let (state, silence, written) = first_turn_child(sid, "claude", true);
    state.managed_first_run.get_mut(sid).unwrap().answer_trust = true;
    state
        .session_maps
        .sessions
        .get(sid)
        .unwrap()
        .lock()
        .initial_cwd = Some("/Users/stefano.straus/Gits/.tmp/night-1228/scratch/imports2".into());
    state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .resize(rows, cols);
    let mut events = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut last_screen = Vec::new();
    let mut reported = false;
    // Up to the first key of the tester: Claude put the selection back to "No, exit".
    for record in &capture.records {
        match record.direction {
            crate::pty_capture::CaptureDirection::Output => {}
            crate::pty_capture::CaptureDirection::Input => break,
            _ => continue,
        }
        let text = String::from_utf8_lossy(&record.data);
        reported |= text.contains("\x1b]7501;state=blocked");
        processor.process_chunk(&text, &silence, sid, &state);
        tick_managed_answer(&state, sid, &written, &mut last_screen);
        apply_first_turn_events(&state, &mut events);
        let session = state.session_state_with_shell(sid).unwrap();
        assert_eq!(
            (session.awaiting_input, session.question_text),
            (false, None),
            "TUIC answers this dialog"
        );
    }
    assert!(reported, "the recording holds the blocked report");
    assert_eq!(first_turn_parent_mail(&state), Vec::<String>::new());

    // Claude does not react to the retry: TUIC stops and asks once.
    for _ in 0..startup_dialog::ANSWER_PATIENCE_TICKS + 3 {
        startup_dialog::advance_managed_answer(&state, sid);
        apply_first_turn_events(&state, &mut events);
    }
    assert_eq!(dialog_answers(&written), b"\x1b[B\r\x1b[B");
    let session = state.session_state_with_shell(sid).unwrap();
    assert!(session.awaiting_input);
    let question = session.question_text.unwrap();
    for text in [
        "Trust this folder?",
        "❯ No, exit",
        "Yes, I trust this folder",
    ] {
        assert!(question.contains(text), "{text:?} missing: {question:?}");
    }
    assert_eq!(
        first_turn_parent_mail(&state),
        ["awaiting_input/workspace_trust"]
    );
    let inbox = state.agent_inbox.get("parent").unwrap();
    let mail: serde_json::Value = serde_json::from_str(&inbox[0].content).unwrap();
    assert_eq!(mail["prompt"].as_str(), Some(question.as_str()));
}

/// The typed reply "no" to a child: the reason of a refusal, or `None` when it was sent.
/// The second value is what TUIC typed.
#[cfg(unix)]
fn typed_no(
    state: &AppState,
    sid: &str,
    written: &std::sync::Mutex<Vec<u8>>,
) -> (Option<&'static str>, Vec<u8>) {
    let before = written.lock().unwrap().len();
    // The dialog came up while the agent started.
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(SHELL_BUSY, Ordering::Release);
    let reason = match write_human_reply_to_pty(state, sid, "no") {
        AgentSubmissionWrite::Complete { .. } => None,
        AgentSubmissionWrite::Rejected { reason, .. } => Some(reason),
        other => panic!("{other:?}"),
    };
    (reason, written.lock().unwrap()[before..].to_vec())
}

/// Catches: a typed or spoken reply such as "no" to an open startup dialog. Its Enter
/// confirms the selected option, so the reply could trust a folder or a hook (#3875-119b,
/// #3877-eed5).
#[cfg(unix)]
#[test]
fn a_typed_reply_is_refused_while_a_startup_dialog_is_open() {
    for (fixture, agent, kind) in [
        ("claude-startup-3428.tcap", "claude", "workspace_trust"),
        ("claude-startup-3428.tcap", "claude", "external_imports"),
        (
            "claude-startup-3428.tcap",
            "claude",
            "additional_directory_trust",
        ),
        ("codex-startup-3428.tcap", "codex", "workspace_trust"),
        ("codex-hook-trust-3428.tcap", "codex", "hook_trust"),
    ] {
        let sid = "typed-reply-startup-3875";
        let (state, _silence, written) = first_turn_child(sid, agent, true);
        // A terminal of the user: TUIC answers no dialog itself.
        state.managed_first_run.remove(sid);
        let mut events = state.event_bus.subscribe();
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture)).unwrap();
        let (rows, cols) = capture.geometry.expect("real recorded geometry");
        let open = {
            let grid = state.grid.vt_log_buffers.get(sid).unwrap();
            let mut grid = grid.lock();
            grid.resize(rows, cols);
            capture
                .records
                .iter()
                .filter(|record| record.direction == crate::pty_capture::CaptureDirection::Output)
                .any(|record| {
                    grid.process(&record.data);
                    first_run_dialog_text(&grid.screen_rows()).is_some_and(|dialog| {
                        dialog
                            .startup(Some(agent))
                            .is_some_and(|dialog| dialog.kind == Some(kind))
                    })
                })
        };
        assert!(open, "{fixture} shows no {kind}");
        // Not reported yet: the screen alone must refuse the reply.
        assert_eq!(
            typed_no(&state, sid, &written),
            (Some("selection_required"), Vec::new()),
            "{agent} {kind} before its question"
        );
        #[cfg(feature = "dictation")]
        {
            assert_eq!(
                write_voice_turn(&state, sid, "no"),
                Ok(VoiceWrite::Held(VoiceHold::Question)),
                "spoken: {agent} {kind} before its question"
            );
            assert_eq!(*written.lock().unwrap(), b"", "spoken: {agent} {kind}");
        }
        startup_dialog::recover_after_identity(&state, sid, agent);
        apply_first_turn_events(&state, &mut events);
        assert!(
            state.session_state_with_shell(sid).unwrap().awaiting_input,
            "{agent} {kind} is a question"
        );
        assert_eq!(
            typed_no(&state, sid, &written),
            (Some("selection_required"), Vec::new()),
            "{agent} {kind}"
        );
    }
}

/// Catches: a typed reply that chooses the model in the Codex dialog, or that confirms a
/// row of a startup list that TUIC does not know; and a refusal of the answer to an
/// unknown startup screen that asks for text (#3875-119b).
#[cfg(unix)]
#[test]
fn a_typed_reply_reaches_only_a_startup_screen_without_a_list() {
    let model: serde_json::Value = serde_json::from_slice(&agent_prompt_fixture(
        "codex-0.180.0-new-model-dialog-3851.json",
    ))
    .unwrap();
    let model: Vec<String> = serde_json::from_value(model["rows"].clone()).unwrap();
    // The other screens are constructed: no adapter knows them.
    for (agent, screen, kind, refusal) in [
        (
            "codex",
            model.join("\r\n"),
            Some("new_model"),
            Some("selection_required"),
        ),
        (
            "claude",
            "Pick a color theme\r\n\r\n❯ Dark\r\n  Light".into(),
            Some("unrecognised"),
            Some("selection_required"),
        ),
        (
            "claude",
            "Pick a color theme\r\n\r\n  Dark\r\n❯ Light".into(),
            Some("unrecognised"),
            Some("selection_required"),
        ),
        (
            "claude",
            "Send usage data\r\n\r\n❯ Yes   No".into(),
            Some("unrecognised"),
            Some("selection_required"),
        ),
        (
            "claude",
            "Name this device\r\n\r\n> my-laptop\r\n\r\nenter to save".into(),
            Some("unrecognised"),
            None,
        ),
        (
            "claude",
            "Name this device".into(),
            Some("unrecognised"),
            None,
        ),
        // Only the footer is known: a question without a kind.
        (
            "claude",
            "Use this helper?\r\n\r\n❯ Yes\r\n  No\r\n\r\n Enter to confirm · Esc to cancel".into(),
            None,
            Some("selection_required"),
        ),
    ] {
        let sid = "typed-reply-unknown-3875";
        let (state, silence, written) = first_turn_child(sid, agent, true);
        state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .resize(37, 132);
        let mut events = state.event_bus.subscribe();
        ChunkProcessor::new(None, None).process_chunk(
            &format!("\x1b[2J\x1b[H{screen}"),
            &silence,
            sid,
            &state,
        );
        apply_first_turn_events(&state, &mut events);
        silence.lock().last_output_at = std::time::Instant::now() - SILENCE_QUESTION_THRESHOLD;
        first_turn::watch_startup_screen(&state, sid);
        apply_first_turn_events(&state, &mut events);
        {
            let session = state.session_maps.session_states.get(sid).unwrap();
            assert!(session.awaiting_input, "{screen:?}");
            assert_eq!(
                session
                    .startup_dialog
                    .as_ref()
                    .map(|dialog| dialog.kind.as_str()),
                kind,
                "{screen:?}"
            );
        }
        let (reason, typed) = typed_no(&state, sid, &written);
        assert_eq!(reason, refusal, "{screen:?}");
        if refusal.is_some() {
            assert_eq!(typed, b"", "{screen:?}");
        } else {
            let typed = String::from_utf8_lossy(&typed).into_owned();
            assert!(typed.contains("no") && typed.ends_with('\r'), "{typed:?}");
        }
    }
}
