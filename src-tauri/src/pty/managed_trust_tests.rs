// Recorded in an owned Python PTY with Claude Code 2.1.286, 41x80, on
// 2026-10-17. See claude-mobile-startup-1987.md for provenance and SHA-256.
fn recorded_claude_startup_trust() -> tuic_terminal::pty_capture::DecodedCapture {
    crate::pty_capture::decode_capture(&agent_prompt_fixture("claude-mobile-startup-1987.tcap"))
        .unwrap()
}

fn recorded_default_no_trust_screen() -> Vec<String> {
    let capture = recorded_claude_startup_trust();
    let (rows, cols) = capture.geometry.unwrap();
    let mut vt = VtLogBuffer::new(rows, cols, 2000);
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            break;
        }
        vt.process(&record.data);
    }
    let screen = vt.screen_rows();
    assert!(screen.iter().any(|row| row.contains("Quick safety check:")));
    assert!(
        screen
            .iter()
            .any(|row| row.trim_start().starts_with('❯') && row.contains("No, exit"))
    );
    assert!(
        screen
            .iter()
            .any(|row| row.contains("Yes, I trust this folder"))
    );
    screen
}

// Catches: assuming Yes precedes the selected No rejects the real startup dialog.
#[test]
fn recorded_claude_default_no_trust_is_recognized() {
    assert!(managed_claude_trust_dialog(
        &recorded_default_no_trust_screen()
    ));
}

// Catches: accepting either identity marker alone can answer another dialog.
#[test]
fn recorded_claude_trust_requires_both_identity_markers() {
    let screen = recorded_default_no_trust_screen();
    let mut accepted = Vec::new();
    for marker in [
        "Quick safety check:",
        "Is this a project you created or one you trust?",
    ] {
        assert!(screen.iter().any(|row| row.contains(marker)));
        let incomplete: Vec<_> = screen.iter().map(|row| row.replace(marker, "")).collect();
        if managed_claude_trust_dialog(&incomplete) {
            accepted.push(marker);
        }
    }
    assert!(
        accepted.is_empty(),
        "accepted with missing markers: {accepted:?}"
    );
}

/// Let the session timer act on a new screen: two ticks reach the first key of
/// a dialog, and a key ends the wait so that the recording can react to it.
#[cfg(unix)]
fn tick_managed_answer(
    state: &AppState,
    sid: &str,
    written: &std::sync::Mutex<Vec<u8>>,
    last_screen: &mut Vec<String>,
) {
    let screen = state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .screen_rows();
    if screen == *last_screen {
        return;
    }
    *last_screen = screen;
    let before = written.lock().unwrap().len();
    for _ in 0..2 {
        startup_dialog::advance_managed_answer(state, sid);
        if written.lock().unwrap().len() > before {
            break;
        }
    }
}

#[cfg(unix)]
fn replay_recorded_managed_trust(agent: &str, managed: bool, paints: usize) -> Vec<u8> {
    let capture = recorded_claude_startup_trust();
    let (rows, cols) = capture.geometry.unwrap();
    let sid = "recorded-managed-trust";
    let (state, silence) = chunk_trace_state(sid);
    state.config.write().progress_tracking = false;
    let written = insert_recording_session(&state, sid);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_type = Some(agent.into());
    state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .resize(rows, cols);
    if managed {
        state.managed_first_run.insert(
            sid.into(),
            crate::state::ManagedFirstRun {
                answer_trust: true,
                ..Default::default()
            },
        );
    }
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escapes = EscapeAwareBuffer::new();
    let mut last_screen = Vec::new();
    // Each pass paints the dialog again below the one before.
    for _ in 0..paints {
        for record in &capture.records {
            if record.direction == crate::pty_capture::CaptureDirection::Input {
                break;
            }
            let data = escapes.push(utf8.push(&record.data));
            let clean: &str = &data;
            processor.process_chunk(clean, &silence, sid, &state);
            tick_managed_answer(&state, sid, &written, &mut last_screen);
        }
    }
    let result = written.lock().unwrap().clone();
    close_pty_core(&state, sid, false);
    result
}

// Catches: missing the real dialog, two keys for one screen, a new allowance for
// each repaint, or an Enter while the screen still selects "No, exit", which ends
// the child.
#[cfg(unix)]
#[test]
fn recorded_claude_default_no_trust_gets_no_enter_before_yes_is_selected() {
    // The recording stops before the answer, so every paint selects "No, exit" and
    // none shows that Claude read the Down: no second key.
    let keys = [1, 2, 3].map(|paints| replay_recorded_managed_trust("claude", true, paints));
    assert_eq!(
        keys,
        [b"\x1b[B".to_vec(), b"\x1b[B".to_vec(), b"\x1b[B".to_vec(),]
    );
}

// Catches: managed trust acceptance leaking into user-opened or other-agent terminals.
#[cfg(unix)]
#[test]
fn recorded_claude_trust_is_not_answered_without_managed_claude_identity() {
    let unexpected: Vec<_> = [("claude", false), ("codex", true), ("", true)]
        .into_iter()
        .filter_map(|(agent, managed)| {
            let written = replay_recorded_managed_trust(agent, managed, 2);
            (!written.is_empty()).then_some((agent, managed, written))
        })
        .collect();
    assert!(
        unexpected.is_empty(),
        "unexpected trust writes: {unexpected:?}"
    );
}

// Recorded with Claude Code 2.1.322; see claude-first-run-3017.md.
#[cfg(unix)]
fn recorded_claude_first_run() -> tuic_terminal::pty_capture::DecodedCapture {
    crate::pty_capture::decode_capture(&agent_prompt_fixture("claude-first-run-3017.tcap")).unwrap()
}

/// Replay the OUTPUT records of `capture` through the production chunk
/// processor of a managed Claude child; `until_input` stops at the first
/// recorded answer. Returns the bytes TUIC wrote to the child.
#[cfg(unix)]
fn replay_managed_first_run(
    state: &Arc<AppState>,
    silence: &Arc<Mutex<SilenceState>>,
    sid: &str,
    passes: usize,
    until_input: bool,
) -> Vec<u8> {
    replay_first_run_capture(
        &recorded_claude_first_run(),
        state,
        silence,
        sid,
        passes,
        until_input,
    )
}

#[cfg(unix)]
fn replay_first_run_capture(
    capture: &tuic_terminal::pty_capture::DecodedCapture,
    state: &Arc<AppState>,
    silence: &Arc<Mutex<SilenceState>>,
    sid: &str,
    passes: usize,
    until_input: bool,
) -> Vec<u8> {
    replay_first_run_capture_in(None, capture, state, silence, sid, passes, until_input)
}

#[cfg(unix)]
fn replay_first_run_capture_in(
    launch_cwd: Option<&str>,
    capture: &tuic_terminal::pty_capture::DecodedCapture,
    state: &Arc<AppState>,
    silence: &Arc<Mutex<SilenceState>>,
    sid: &str,
    passes: usize,
    until_input: bool,
) -> Vec<u8> {
    let written = record_first_run_capture(
        launch_cwd,
        capture,
        state,
        silence,
        sid,
        passes,
        until_input,
    );
    dialog_answers(&written)
}

/// The replay itself; returns the live recording of what TUIC writes.
#[cfg(unix)]
fn record_first_run_capture(
    launch_cwd: Option<&str>,
    capture: &tuic_terminal::pty_capture::DecodedCapture,
    state: &Arc<AppState>,
    silence: &Arc<Mutex<SilenceState>>,
    sid: &str,
    passes: usize,
    until_input: bool,
) -> Arc<std::sync::Mutex<Vec<u8>>> {
    let (rows, cols) = capture.geometry.unwrap();
    state.config.write().progress_tracking = false;
    let written = insert_recording_session(state, sid);
    state
        .session_maps
        .sessions
        .get(sid)
        .unwrap()
        .lock()
        .initial_cwd = launch_cwd.map(str::to_owned);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_type = Some("claude".into());
    state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .resize(rows, cols);
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escapes = EscapeAwareBuffer::new();
    let mut last_screen = Vec::new();
    for _ in 0..passes {
        for record in &capture.records {
            match record.direction {
                crate::pty_capture::CaptureDirection::Output => {}
                crate::pty_capture::CaptureDirection::Input if until_input => break,
                _ => continue,
            }
            let data = escapes.push(utf8.push(&record.data));
            let clean: &str = &data;
            processor.process_chunk(clean, silence, sid, state);
            tick_managed_answer(state, sid, &written, &mut last_screen);
        }
    }
    written
}

/// The written bytes without the emulator's own answers to the capture's
/// terminal queries (`ESC[?6c`, `ESC[?5u`, `ESC]7501;?`): they are not dialog
/// answers.
#[cfg(unix)]
fn dialog_answers(written: &std::sync::Mutex<Vec<u8>>) -> Vec<u8> {
    let written = written.lock().unwrap().clone();
    let mut answers = Vec::new();
    let mut rest = written.as_slice();
    while !rest.is_empty() {
        let reply_end = if rest.starts_with(b"\x1b[?") {
            rest.iter().position(|byte| matches!(byte, b'c' | b'u'))
        } else if rest.starts_with(b"\x1b]") {
            rest.iter().position(|byte| *byte == b'\x07')
        } else {
            None
        };
        if let Some(end) = reply_end {
            rest = &rest[end + 1..];
            continue;
        }
        answers.push(rest[0]);
        rest = &rest[1..];
    }
    answers
}

// Catches: the external CLAUDE.md imports dialog stays unanswered, so a managed
// (or workflow-launched) child sits on it until a person presses Enter, and a
// repaint of either dialog sends a second answer.
#[cfg(unix)]
#[test]
fn recorded_first_run_answers_trust_then_external_imports_once() {
    let recorded: Vec<u8> = recorded_claude_first_run()
        .records
        .into_iter()
        .filter(|record| record.direction == crate::pty_capture::CaptureDirection::Input)
        .flat_map(|record| record.data)
        .collect();
    assert_eq!(recorded, b"\x1b[B\r\r");
    let sid = "recorded-first-run";
    let (state, silence) = chunk_trace_state(sid);
    state.managed_first_run.insert(
        sid.into(),
        crate::state::ManagedFirstRun {
            answer_trust: true,
            ..Default::default()
        },
    );
    // The second pass repaints both open dialogs: no second answer.
    let written = replay_managed_first_run(&state, &silence, sid, 2, false);
    close_pty_core(&state, sid, false);
    assert_eq!(written, recorded);
}

// Recorded with Claude Code 2.1.339; see claude-startup-3428.md.
#[cfg(unix)]
fn recorded_claude_startup_2_1_339() -> tuic_terminal::pty_capture::DecodedCapture {
    crate::pty_capture::decode_capture(&agent_prompt_fixture("claude-startup-3428.tcap")).unwrap()
}

// Catches: the managed answer only accepts the `Esc to cancel` footer, so a
// managed child stalls on the 2.1.339 imports dialog (`Esc to disable`); or the
// new footer widens the policy to the added-directory picker (`Esc to exit`),
// or a user session gets an automatic answer.
#[cfg(unix)]
#[test]
fn recorded_2_1_339_startup_answers_trust_and_imports_only_when_managed() {
    let sid = "recorded-startup-2-1-339";
    let (state, silence) = chunk_trace_state(sid);
    state.managed_first_run.insert(
        sid.into(),
        crate::state::ManagedFirstRun {
            answer_trust: true,
            ..Default::default()
        },
    );
    // Two passes: a repaint of an answered dialog sends nothing more.
    let written = replay_first_run_capture(
        &recorded_claude_startup_2_1_339(),
        &state,
        &silence,
        sid,
        2,
        false,
    );
    close_pty_core(&state, sid, false);
    // Trust: Down; this recording never paints "Yes" selected, so no Enter.
    // Added directory: no answer. Imports: Enter (= No).
    assert_eq!(written, b"\x1b[B\r");

    let sid = "user-startup-2-1-339";
    let (state, silence) = chunk_trace_state(sid);
    let written = replay_first_run_capture(
        &recorded_claude_startup_2_1_339(),
        &state,
        &silence,
        sid,
        1,
        false,
    );
    close_pty_core(&state, sid, false);
    assert!(written.is_empty(), "user session answered: {written:?}");
}

// Catches: the lower-case dialogs of Claude 2.1.358 leave a managed child waiting
// although the trust setting is on, also when the folder path wraps; or the
// answer goes to a folder that TUIC did not open, to a child with the setting
// off, or to a user session.
#[cfg(unix)]
#[test]
fn recorded_2_1_358_startup_answers_trust_only_for_the_launch_folder_when_allowed() {
    let wide = "claude-2.1.358-startup-lowercase-3815.tcap";
    let wrapped = "claude-2.1.358-startup-wrapped-path-3815.tcap";
    let root = "/Users/stefano.straus/Gits/.tmp/3815";
    let repo = format!("{root}/repo");
    let long = format!("{root}/narrow/a launch folder with a long name that wraps/repository");
    for (fixture, answer_trust, cwd, expected) in [
        // Trust: Down + Enter. Added directory: no answer. Imports: Enter (= No).
        (wide, Some(true), repo.as_str(), b"\x1b[B\r\r".as_slice()),
        (wide, Some(true), root, b"\r"),
        (wide, Some(false), repo.as_str(), b"\r"),
        (wide, None, repo.as_str(), b""),
        (wrapped, Some(true), long.as_str(), b"\x1b[B\r\r"),
        (wrapped, Some(true), repo.as_str(), b"\r"),
    ] {
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture)).unwrap();
        let sid = "recorded-startup-2-1-358";
        let (state, silence) = chunk_trace_state(sid);
        if let Some(answer_trust) = answer_trust {
            state.managed_first_run.insert(
                sid.into(),
                crate::state::ManagedFirstRun {
                    answer_trust,
                    ..Default::default()
                },
            );
        }
        // Two passes: a repaint of an answered dialog sends nothing more.
        let written =
            replay_first_run_capture_in(Some(cwd), &capture, &state, &silence, sid, 2, false);
        close_pty_core(&state, sid, false);
        assert_eq!(written, expected, "{fixture} {answer_trust:?} {cwd}");
    }
}

// Catches: a managed trust dialog painted before the foreground agent is known
// stays unanswered on a static screen, because only a new chunk runs the policy.
#[cfg(unix)]
#[test]
fn managed_trust_painted_before_identity_is_answered_when_identity_arrives() {
    let sid = "managed-late-identity-trust";
    let (state, _) = chunk_trace_state(sid);
    let written = insert_recording_session(&state, sid);
    state.managed_first_run.insert(
        sid.into(),
        crate::state::ManagedFirstRun {
            answer_trust: true,
            ..Default::default()
        },
    );
    let capture = recorded_claude_startup_2_1_339();
    let (rows, cols) = capture.geometry.unwrap();
    {
        let grid = state.grid.vt_log_buffers.get(sid).unwrap();
        let mut grid = grid.lock();
        grid.resize(rows, cols);
        let mut found = false;
        for record in capture.records {
            if record.direction == crate::pty_capture::CaptureDirection::Input {
                break;
            }
            grid.process(&record.data);
            found |= managed_claude_trust_dialog(&grid.screen_rows());
        }
        assert!(found, "recording must paint the default-No trust dialog");
    }
    assert!(written.lock().unwrap().is_empty());
    for _ in 0..2 {
        screen::apply_foreground_agent_observation(
            &state,
            sid,
            1,
            Some("claude".into()),
            false,
            false,
            "claude".into(),
        );
    }
    // The static screen has no new chunk: the timer alone types the first key.
    tick_managed_answer(&state, sid, &written, &mut Vec::new());
    let answer = written.lock().unwrap().clone();
    close_pty_core(&state, sid, false);
    assert_eq!(answer, b"\x1b[B");
}

// Catches: a first-run dialog TUIC does not answer (here trust with the
// opt-out) raises no wait, so the parent never learns its child is blocked.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn unanswered_first_run_dialog_reaches_the_parent_with_its_text() {
    let sid = "unanswered-first-run";
    let (state, silence) = chunk_trace_state(sid);
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    state
        .session_maps
        .session_parent
        .insert(sid.into(), "parent-1".into());
    state.agent_inbox.entry("parent-1".into()).or_default();
    // A managed child whose trust answer is opted out (`skip_trust_dialog=false`).
    state
        .managed_first_run
        .insert(sid.into(), crate::state::ManagedFirstRun::default());
    let written = replay_managed_first_run(&state, &silence, sid, 1, true);
    let mut notices = Vec::new();
    for _ in 0..200 {
        notices = state
            .agent_inbox
            .get("parent-1")
            .map(|inbox| {
                inbox
                    .iter()
                    .filter_map(|m| serde_json::from_str::<serde_json::Value>(&m.content).ok())
                    .filter(|m| m["state"] == "awaiting_input")
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !notices.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    close_pty_core(&state, sid, false);
    assert!(written.is_empty(), "an unanswered dialog gets no keys");
    assert_eq!(
        notices.len(),
        1,
        "the parent must be told once: {notices:?}"
    );
    let prompt = notices[0]["prompt"].as_str().unwrap_or_default();
    for text in [
        "Quick safety check:",
        "No, exit",
        "Yes, I trust this folder",
    ] {
        assert!(
            prompt.contains(text),
            "dialog text {text:?} missing: {prompt:?}"
        );
    }
}

// Awaiting-signal fixtures for a managed first-run dialog that ignored TUIC's
// answer (#3815-7957). Provenance:
// fixtures/agent_prompts/claude-2.1.358-startup-ignored-answer-3815.md.
//
// Catches: a managed child stays on a dialog whose answer Claude ignored while
// TUIC shows idle and nobody is asked; or TUIC types more than one retry, types
// Enter on "No, exit", types a second Enter on a silent dialog, or asks twice.
#[cfg(unix)]
#[test]
fn recorded_ignored_answers_become_one_question_and_only_a_reset_selection_is_retried() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-2.1.358-startup-ignored-answer-3815.tcap",
    ))
    .unwrap();
    let sid = "recorded-ignored-answer";
    let (state, silence) = chunk_trace_state(sid);
    state.managed_first_run.insert(
        sid.into(),
        crate::state::ManagedFirstRun {
            answer_trust: true,
            ..Default::default()
        },
    );
    let mut rx = state.event_bus.subscribe();
    // Claude put the trust selection back to "No, exit" once: Down and Enter,
    // each on its proven screen, two times. Then the first Enter on imports.
    let written = record_first_run_capture(
        Some("/Users/stefano.straus/Gits/.tmp/night-1228/scratch/imports2"),
        &capture,
        &state,
        &silence,
        sid,
        1,
        false,
    );
    assert_eq!(dialog_answers(&written), b"\x1b[B\r\x1b[B\r\r");
    let mut questions = Vec::new();
    let mut apply = |state: &Arc<AppState>| {
        while let Ok(event) = rx.try_recv() {
            if let crate::state::AppEvent::PtyParsed { parsed, .. } = &event
                && parsed["dialog_kind"] == "external_imports"
            {
                questions.push(parsed["prompt_text"].as_str().unwrap().to_owned());
            }
            crate::state::tests_support::apply_replay_event(state, &event);
        }
    };
    apply(&state);

    // The recording ends here: the imports dialog stays and Claude is silent.
    for _ in 0..startup_dialog::ANSWER_PATIENCE_TICKS + 3 {
        startup_dialog::advance_managed_answer(&state, sid);
        apply(&state);
    }
    assert_eq!(dialog_answers(&written), b"\x1b[B\r\x1b[B\r\r");
    let snapshot = state.session_state_with_shell(sid).unwrap();
    close_pty_core(&state, sid, false);
    assert!(snapshot.awaiting_input);
    assert_eq!(snapshot.agent_state.as_deref(), Some("awaiting_input"));
    assert_eq!(questions.len(), 1, "asked once: {questions:?}");
    for text in [
        "Allow external CLAUDE.md file imports?",
        "No, disable external imports",
    ] {
        assert!(questions[0].contains(text), "{text:?} missing");
    }
}

// Trust answers for a slow or a restless picker (#3884-8b84). The screens are recorded;
// their timing is constructed, from a run of the real Claude 2.1.358 that was stopped
// while the keys arrived: the picker wraps, so two queued Downs select "No, exit".
//
// Catches: a second Down while the first can still be unread; a late "Yes" without its
// Enter; a selection that Claude put back between two ticks and nobody corrects, or
// that TUIC corrects more than once; or a silent dialog that never becomes a question.
#[cfg(unix)]
#[test]
fn a_second_trust_key_needs_proof_that_claude_read_the_first() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-2.1.358-startup-ignored-answer-3815.tcap",
    ))
    .unwrap();
    let (rows, cols) = capture.geometry.unwrap();
    // The paint with "No, exit", the move to "Yes" and the way back, up to the tester.
    let paints: Vec<String> = capture
        .records
        .into_iter()
        .take_while(|record| record.direction != crate::pty_capture::CaptureDirection::Input)
        .map(|record| String::from_utf8(record.data).unwrap())
        .collect();
    let marker = "\x1b[38;2;177;185;249m❯\x1b[4G";
    let moved = paints
        .iter()
        .position(|data| data.contains(&format!("{marker}Yes, I trust")))
        .unwrap();
    let back = paints
        .iter()
        .rposition(|data| data.contains(&format!("{marker}No, exit")))
        .unwrap();
    assert!(moved < back);

    let sid = "slow-trust-answer";
    let cwd = "/Users/stefano.straus/Gits/.tmp/night-1228/scratch/imports2";
    let run = |after_the_first_key: &[(&[&str], u8)]| {
        let (state, silence) = chunk_trace_state(sid);
        state.config.write().progress_tracking = false;
        let written = insert_recording_session(&state, sid);
        state
            .session_maps
            .sessions
            .get(sid)
            .unwrap()
            .lock()
            .initial_cwd = Some(cwd.into());
        state
            .session_maps
            .session_states
            .get_mut(sid)
            .unwrap()
            .agent_type = Some("claude".into());
        state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .resize(rows, cols);
        state.managed_first_run.insert(
            sid.into(),
            crate::state::ManagedFirstRun {
                answer_trust: true,
                ..Default::default()
            },
        );
        let mut events = state.event_bus.subscribe();
        let mut processor = ChunkProcessor::new(None, None);
        for data in &paints[..moved] {
            processor.process_chunk(data, &silence, sid, &state);
        }
        for _ in 0..2 {
            startup_dialog::advance_managed_answer(&state, sid);
        }
        assert_eq!(dialog_answers(&written), b"\x1b[B", "the first key");
        for (paints, ticks) in after_the_first_key {
            for data in *paints {
                processor.process_chunk(data, &silence, sid, &state);
            }
            for _ in 0..*ticks {
                startup_dialog::advance_managed_answer(&state, sid);
            }
        }
        let mut questions = 0;
        while let Ok(event) = events.try_recv() {
            if let crate::state::AppEvent::PtyParsed { parsed, .. } = &event
                && parsed["dialog_kind"] == "workspace_trust"
            {
                questions += 1;
            }
        }
        let keys = dialog_answers(&written);
        close_pty_core(&state, sid, false);
        (keys, questions)
    };

    let patience = startup_dialog::ANSWER_PATIENCE_TICKS;
    let yes = paints[moved].as_str();
    let no = paints[back].as_str();
    let one_down = b"\x1b[B".to_vec();
    let two_downs = b"\x1b[B\x1b[B".to_vec();
    assert_eq!(run(&[(&[], patience)]), (one_down.clone(), 0), "unread");
    assert_eq!(run(&[(&[], patience + 3)]), (one_down, 1), "silent");
    assert_eq!(
        run(&[(&[yes], 1)]),
        (b"\x1b[B\r".to_vec(), 0),
        "Down worked"
    );
    assert_eq!(
        run(&[(&[yes, no], 1)]),
        (two_downs.clone(), 0),
        "the selection went back between two ticks"
    );
    assert_eq!(
        run(&[(&[yes, no], 1), (&[yes, no], patience + 3)]),
        (two_downs, 1),
        "it went back again after the retry"
    );
}

/// Catches: an older copy of the trust dialog above the live one, for example after a
/// resize, decides which option counts as selected, so an Enter reaches "No, exit".
#[test]
fn only_the_lowest_trust_picker_counts_as_selected() {
    let yes = ["❯ Yes, I trust this folder", "  No, exit"];
    let no = ["  Yes, I trust this folder", "❯ No, exit"];
    let screen = |upper: [&str; 2], lower: [&str; 2]| -> Vec<String> {
        [upper, lower]
            .concat()
            .into_iter()
            .map(str::to_owned)
            .collect()
    };
    assert!(!startup_dialog::trust_yes_selected(&screen(yes, no)));
    assert!(startup_dialog::trust_yes_selected(&screen(no, yes)));
}
