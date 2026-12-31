//! Agent questions, permissions, modal cards, and menu replay.

use super::*;

#[test]
fn codex_native_scrollback_capture_keeps_approval_and_idle_composer_visible() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "codex-0.157.1-no-alt-approval-resize.tcap",
    ))
    .expect("valid live capture");
    let (rows, cols) = capture.geometry.expect("recorded terminal geometry");
    let mut vt = VtLogBuffer::new(rows, cols, 2000);
    let mut approval_visible = false;
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            vt.process(&record.data);
            approval_visible |= vt
                .screen_rows()
                .iter()
                .any(|row| row.contains("Would you like to run the following command?"));
        }
    }
    assert!(
        approval_visible,
        "live approval prompt was lost during replay"
    );
    let screen = vt.screen_rows();
    let cutoff = crate::chrome::find_chrome_cutoff(&screen)
        .expect("the final Codex composer must anchor the chrome cutoff");
    assert!(
        screen[..cutoff]
            .iter()
            .any(|row| row.contains("You canceled the request")),
        "cancellation must remain in the transcript above the composer: {screen:#?}"
    );
    assert!(
        screen[cutoff..]
            .iter()
            .any(|row| row.contains("Ask Codex to do anything")),
        "the idle composer must remain visible below the cutoff: {screen:#?}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn codex_canceled_approval_capture_clears_the_waiting_badge() {
    // Exact records 1775..1826 from the committed live capture, with its
    // original geometry and chunk boundaries retained.
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "codex-0.157.1-approval-cancel.tcap",
    ))
    .expect("valid live capture");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let sid = "codex-canceled-approval";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "codex");
    install_test_grid(&state, sid, rows, cols, 2000);
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    let mut saw_approval = false;
    let mut approval_title = None;
    let mut ordinary_title = None;
    for record in capture.records {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        let data = utf8.push(&record.data);
        let data = escape.push(&data);
        let clean: &str = &data;
        if clean.contains("Action Required") && approval_title.is_none() {
            approval_title = Some(clean.to_string());
        }
        if let Some(start) = clean.find("\x1b]0;Create approval marker")
            && ordinary_title.is_none()
        {
            let end = start + clean[start..].find('\x07').expect("complete OSC title") + 1;
            ordinary_title = Some(clean[start..end].to_string());
        }
        processor.process_chunk(clean, &silence, sid, &state);
        let screen = state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .screen_rows();
        if screen
            .iter()
            .any(|row| row.contains("Would you like to run the following command?"))
        {
            saw_approval = true;
            assert!(
                await_session(&state, sid, |session| session.awaiting_input
                    && session.question_confident)
                .await,
                "the live approval dialog must set the waiting badge"
            );
        }
    }
    assert!(saw_approval, "capture must include the approval dialog");
    assert!(
        await_session(&state, sid, |session| !session.awaiting_input
            && !session.question_confident)
        .await,
        "the canceled dialog and idle composer must clear the waiting badge"
    );
    processor.process_chunk(
        &approval_title.expect("capture must include an approval title"),
        &silence,
        sid,
        &state,
    );
    assert!(
        await_session(&state, sid, |session| session.awaiting_input
            && session.question_confident)
        .await,
        "a later approval must set the badge again"
    );
    let repaint = format!(
        "{}\x1b[1;1H.",
        ordinary_title.expect("capture must include the ordinary title after cancellation")
    );
    processor.process_chunk(&repaint, &silence, sid, &state);
    assert!(
        !await_session(&state, sid, |session| !session.awaiting_input).await,
        "an old cancellation in scrollback must not clear a new approval"
    );
}

// Catches: a cancelled Codex approval leaves the tab working, because Codex sends no Stop hook for it.
#[tokio::test(flavor = "current_thread")]
async fn codex_canceled_approval_capture_returns_to_idle_without_stop() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "codex-0.157.1-approval-cancel.tcap",
    ))
    .expect("valid live capture");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let sid = "codex-canceled-approval-idle";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "codex");
    install_test_grid(&state, sid, rows, cols, 2000);
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    transition_explicit_shell_state(&state, sid, SHELL_BUSY, "busy", true);
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            crate::mcp_http::session::apply_input_bookkeeping(
                &state,
                sid,
                std::str::from_utf8(&record.data).unwrap(),
            );
            continue;
        }
        let data = escape.push(utf8.push(&record.data));
        let clean: &str = &data;
        processor.process_chunk(clean, &silence, sid, &state);
        tokio::task::yield_now().await;
    }
    let shell = || {
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Acquire)
    };
    assert_eq!(shell(), SHELL_BUSY, "the busy hook holds the turn");
    let activity = silence.lock().cached_screen_activity;
    // Esc cancels the approval; the first tick only arms the foreground probe.
    silence.lock().note_interrupt_requested();
    try_timer_idle_transition(&state, &silence, sid, activity, Some("codex"), None);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .background_probe_satisfied_turn_epoch = Some(0);
    try_timer_idle_transition(&state, &silence, sid, activity, Some("codex"), None);
    assert_eq!(
        shell(),
        SHELL_IDLE,
        "{activity:?}: cancelled approval must end the turn"
    );
}

// Catches: a killed agent keeps "Needs you" on an exited session, because no screen or hook can clear it.
#[tokio::test(flavor = "current_thread")]
async fn process_exit_clears_a_confident_awaiting_badge() {
    let sid = "exit-with-open-dialog";
    let state = accumulating_state(sid);
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: sid.to_string(),
        parsed: serde_json::json!({
            "type": "question",
            "prompt_text": "Do you want to proceed?",
            "confident": true,
        })
        .into(),
    });
    assert!(await_session(&state, sid, |s| s.awaiting_input && s.question_confident).await);
    mark_session_exited(sid, &state);
    assert!(
        await_session(&state, sid, |s| !s.awaiting_input
            && !s.question_confident
            && s.question_text.is_none())
        .await,
        "process exit must retract the waiting badge"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn canceled_approval_does_not_clear_a_different_confident_question() {
    let sid = "approval-followed-by-another-question";
    let state = accumulating_state(sid);
    for prompt in [
        "| Create approval marker | project",
        "Confirm a different operation?",
    ] {
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: sid.into(),
            parsed: serde_json::json!({
                "type": "question",
                "prompt_text": prompt,
                "confident": true,
            })
            .into(),
        });
        assert!(
            await_session(&state, sid, |session| session.question_text.as_deref()
                == Some(prompt))
            .await
        );
    }
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: sid.into(),
        parsed: serde_json::json!({
            "type": "protocol-question-cleared",
            "expected_question_text": "| Create approval marker | project",
        })
        .into(),
    });
    assert!(
        !await_session(&state, sid, |session| !session.awaiting_input).await,
        "cancellation of the earlier approval must preserve the later question"
    );
    assert!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .question_confident
    );
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: sid.into(),
        parsed: serde_json::json!({
            "type": "protocol-question-cleared",
            "expected_question_text": "Confirm a different operation?",
        })
        .into(),
    });
    assert!(
        await_session(&state, sid, |session| !session.awaiting_input
            && !session.question_confident)
        .await,
        "clearing the current question must still work"
    );
}

/// An agent quoting an Ink dialog footer inside its own output, captured off a
/// live PTY on 2026-08-30. The line is byte-identical to the one a real
/// `AskUserQuestion` draws; only the indentation of the agent's frame differs.
///
/// This ran through the pipeline and set `question_confident`, which no clear
/// path retracts — the tab reported the agent as blocked on the user while it
/// was working, for the rest of the turn. `hook_instrumented` is false on
/// purpose: that is the state of a Claude session that has not yet raised an
/// `AskUserQuestion`, so `suppress_heuristic_question` was not covering it.
#[test]
fn quoted_ink_footer_in_agent_output_raises_no_question() {
    let events = replay_capture(
        &agent_prompt_fixture("claude-quoted-ink-footer.tcap"),
        false,
    );
    let questions: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, ParsedEvent::Question { .. }))
        .collect();
    assert!(
        questions.is_empty(),
        "an echoed footer is not a dialog, got: {questions:?}"
    );
}

/// The old fixture name calls this a plan picker, but its bytes show a ready
/// `❯` composer followed by Claude's generic desktop notification. There is
/// no Ink footer or visible picker in the captured suffix. This notification
/// is therefore insufficient evidence of awaiting even for a hooked session.
#[test]
fn hooked_claude_generic_notify_capture_is_not_a_question() {
    let events = replay_capture(&agent_prompt_fixture("claude-plan-picker.raw"), true);
    let prompts = awaiting_prompts_any_confidence(&events);
    assert!(
        !prompts
            .iter()
            .any(|p| p == "Claude is waiting for your input"),
        "the ready-composer notification is not a question: {prompts:?}"
    );
}

/// The OSC notification's ambiguity is independent of hook configuration.
#[test]
fn generic_osc777_notify_is_not_a_question_with_or_without_hooks() {
    for hook in [true, false] {
        let events = replay_capture(&agent_prompt_fixture("claude-plan-picker.raw"), hook);
        assert!(
            !awaiting_prompts_any_confidence(&events)
                .iter()
                .any(|p| p == "Claude is waiting for your input"),
            "generic notify badged a session with hook_instrumented={hook}"
        );
    }
}

/// Regression for the other observed Claude notification payload. OSC 777
/// is a desktop-notification transport, so the generic "needs your
/// attention" body is not proof that the composer awaits a response. Treating
/// it as a confident question latched awaiting after completion indefinitely.
#[test]
fn generic_osc777_attention_does_not_report_awaiting() {
    for hook in [true, false] {
        let events = replay_capture(&agent_prompt_fixture("claude-generic-attention.raw"), hook);
        assert!(
            awaiting_prompts_any_confidence(&events).is_empty(),
            "generic notification became awaiting with hook_instrumented={hook}: {events:?}"
        );
    }
}

/// The OSC body is taken from the recorded Claude PTY sequence in
/// `claude-plan-picker.raw`. A normal completed turn leaves a ready composer;
/// the same generic desktop notification arrives later even without a dialog.
/// Both prose endings were observed on live Claude screens on 2026-09-27.
#[test]
fn completed_claude_prose_notification_does_not_flash_awaiting() {
    let capture = agent_prompt_fixture("claude-plan-picker.raw");
    let notify = "\x1b]777;notify;Claude Code;Claude is waiting for your input\x07";
    assert!(
        capture
            .windows(notify.len())
            .any(|bytes| bytes == notify.as_bytes())
    );

    for answer in ["The review is complete.", "Would you like a summary?"] {
        let sid = "claude-completed-notify";
        let state = crate::state::tests_support::make_test_app_state();
        agent_session(&state, sid, SHELL_IDLE);
        {
            let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
            session.agent_type = Some("claude".into());
            session.hook_instrumented = true;
        }
        install_test_grid(&state, sid, 24, 100, 2000);
        let silence = test_session_silence(&state, sid);
        silence.lock().startup_settled = true;
        let mut processor = ChunkProcessor::new(None, None);
        let screen = format!(
            "\x1b[2J\x1b[H{answer}\r\n✻ Cooked for 15s · done\r\n────────────────────────\r\n❯\r\n────────────────────────"
        );
        processor.process_chunk(&screen, &silence, sid, &state);
        processor.process_chunk("\x1b]7770;state=idle\x07", &silence, sid, &state);
        assert!(silence.lock().native_state_received());
        let mut events = state.event_bus.subscribe();
        processor.process_chunk(notify, &silence, sid, &state);
        while let Ok(event) = events.try_recv() {
            assert!(
                !matches!(event, crate::state::AppEvent::PtyParsed { parsed, .. }
                    if parsed["type"] == "question"),
                "a desktop idle notification after {answer:?} must not badge Waiting input"
            );
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn hooked_claude_prose_question_stays_idle_after_silence_tick() {
    tokio::time::pause();
    let sid = "claude-ready-prose-question";
    let state = accumulating_state(sid);
    agent_session(&state, sid, SHELL_IDLE);
    {
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.agent_type = Some("claude".into());
        session.hook_instrumented = true;
    }
    let mut vt = crate::state::VtLogBuffer::new(24, 100, 2000);
    vt.process("\x1b[2J\x1b[HWould you like a summary?\r\n────\r\n❯".as_bytes());
    assert_eq!(
        current_chat_question(&vt.screen_rows()),
        CurrentChatQuestion::PromptAnchored(Some("Would you like a summary?".into())),
        "the screen really has the candidate the silence timer would consider"
    );
    state.grid.vt_log_buffers.insert(sid.into(), Mutex::new(vt));
    let silence = test_session_silence(&state, sid);
    {
        let mut sl = silence.lock();
        sl.startup_settled = true;
        sl.note_explicit_state(SHELL_IDLE, true);
        sl.last_output_at = std::time::Instant::now() - SILENCE_QUESTION_THRESHOLD;
    }
    let mut events = state.event_bus.subscribe();
    let running = Arc::new(AtomicBool::new(true));
    spawn_silence_timer(silence, running.clone(), sid.into(), state.clone());
    tokio::task::yield_now().await;
    tokio::time::advance(SILENCE_CHECK_INTERVAL + std::time::Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    running.store(false, Ordering::Release);
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(event, crate::state::AppEvent::PtyParsed { parsed, .. }
                if parsed["type"] == "question"),
            "hooked Claude prose must not produce a silence-timer question"
        );
    }
    assert!(
        !state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .awaiting_input
    );
}

#[test]
fn recorded_claude_ready_notification_does_not_report_awaiting() {
    let notify = b"\x1b]777;notify;Claude Code;Claude is waiting for your input\x07";
    for fixture in [
        "claude-ready-idle-notify.tcap",
        "claude-ready-idle-notify-statement.tcap",
    ] {
        let bytes = agent_prompt_fixture(fixture);
        let capture = crate::pty_capture::decode_capture(&bytes).expect("recorded PTY capture");
        assert!(
            capture
                .records
                .iter()
                .any(|record| { record.data.windows(notify.len()).any(|part| part == notify) })
        );
        assert!(
            awaiting_prompts_any_confidence(&replay_capture(&bytes, true)).is_empty(),
            "{fixture}: a ready composer plus generic idle notify must not report a question"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn visible_dialog_and_explicit_permission_still_badge_awaiting() {
    let ink = askuserquestion_wizard_screen(0);
    let choice: Vec<String> = ["Proceed with deletion?", "❯ 1. Yes", "  2. No"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let signals = [
        rearm_awaiting_for_open_dialog(&ink, false, false, false, None)
            .expect("the visible Ink footer is a real dialog"),
        crate::output_parser::parse_choice_prompt(&choice)
            .expect("the numbered choice is a real dialog"),
        crate::output_parser::parse_osc777_notify(
            "\x1b]777;notify;Claude Code;Claude needs your permission\x07",
        )
        .expect("permission wording requires a response"),
    ];
    for (index, signal) in signals.into_iter().enumerate() {
        let sid = format!("real-awaiting-{index}");
        let state = accumulating_state(&sid);
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: sid.clone(),
            parsed: serde_json::to_value(&signal).unwrap().into(),
        });
        assert!(
            await_session(&state, &sid, |s| s.awaiting_input && s.question_confident).await,
            "a real interactive signal must reach the badge: {signal:?}"
        );
    }
}

/// Regression, observed 2026-08-10 on a live codex tab: the turn had
/// finished, the approval dialog was long gone, and the tab still read
/// "question".
///
/// The sequence, end to end: codex prints "Would you like to make the
/// following edits?", the silence heuristic verifies it on screen and emits
/// a low-confidence Question, Boss answers with a bare Enter. That Enter
/// produces no `user-input` (that arm needs a non-empty typed line), codex
/// goes busy through screen movement rather than a parsed `status-line`,
/// and no `choice-prompt` was ever set to resolve. Every existing clear
/// needs an event that never arrives — so the badge latched.
#[tokio::test(flavor = "current_thread", start_paused = false)]
async fn stale_heuristic_awaiting_is_retracted_when_the_prompt_leaves_the_screen() {
    use crate::state::VtLogBuffer;

    let question = "Would you like to make the following edits?";
    let mut vt = VtLogBuffer::new(41, 128, 2000);
    vt.process(format!("\x1b[2J\x1b[H{question}\r\n").as_bytes());
    assert!(
        verify_question_on_screen(&vt.screen_rows(), question, SCREEN_VERIFY_ROWS),
        "precondition: the prompt is on screen, so the heuristic fires"
    );

    let state = accumulating_state("s1");
    state.emit_pty_event(heuristic_question("s1", question));
    assert!(
        await_session(&state, "s1", |s| s.awaiting_input).await,
        "the low-confidence question must badge the tab"
    );

    // Bare Enter: codex repaints the finished turn, prompt gone.
    vt.process(b"\x1b[2J\x1b[HDone. 2 files changed.\r\n");
    assert!(
        !verify_question_on_screen(&vt.screen_rows(), question, SCREEN_VERIFY_ROWS),
        "the prompt must be gone — this is the branch that retracts"
    );

    emit_question_cleared_if_stale(&state, "s1");
    assert!(
        await_session(&state, "s1", |s| !s.awaiting_input
            && s.question_text.is_none())
        .await,
        "the badge must drop once the question left the screen"
    );
}

/// Permission wording remains a confident question; the generic idle wording
/// never reaches the accumulator as a Question.
#[tokio::test(flavor = "current_thread")]
async fn osc777_notify_only_badges_unambiguous_permission() {
    for body in ["Claude needs your permission", "approval required"] {
        let raw = format!("\x1b]777;notify;Claude Code;{body}\x07");
        let notify = crate::output_parser::parse_osc777_notify(&raw)
            .unwrap_or_else(|| panic!("{body:?} must still report awaiting"));

        let state = accumulating_state("s1");
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: "s1".to_string(),
            parsed: serde_json::to_value(&notify).expect("serialisable").into(),
        });
        assert!(
            await_session(&state, "s1", |s| s.awaiting_input).await,
            "{body:?} must badge the tab"
        );

        // The screen is quiet and carries no prompt — the recap case.
        emit_question_cleared_if_stale(&state, "s1");
        let cleared = await_session(&state, "s1", |s| !s.awaiting_input).await;
        assert!(!cleared, "{body:?} must remain until user input");
    }
    assert!(
        crate::output_parser::parse_osc777_notify(
            "\x1b]777;notify;Claude Code;Claude is waiting for your input\x07"
        )
        .is_none()
    );
}

/// grok repaints while it waits, so "not on screen this tick" is not proof
/// that a confident prompt was answered. Retracting it would drop a real
/// approval request — the same reason the status-line arm keeps it sticky.
#[tokio::test(flavor = "current_thread")]
async fn confident_awaiting_is_never_retracted() {
    let state = accumulating_state("s1");
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: "s1".to_string(),
        parsed: serde_json::json!({
            "type": "question",
            "prompt_text": "Run echo x",
            "confident": true,
        })
        .into(),
    });
    assert!(await_session(&state, "s1", |s| s.awaiting_input).await);

    emit_question_cleared_if_stale(&state, "s1");
    assert!(
        !await_session(&state, "s1", |s| !s.awaiting_input).await,
        "a confident question must survive the retraction"
    );
}

/// Live Claude 2.1.280 capture: AskUserQuestion notified a confident wait,
/// Esc dismissed it without a typed line, and the turn ended at the composer.
/// The badge must follow that completed turn, not the historical notification.
/// The mobile choice overlay is still set when the decline paints, and the shell
/// state must still leave BUSY: Claude sends no Stop hook after Esc.
#[tokio::test(flavor = "current_thread")]
async fn claude_askuser_esc_capture_retracts_awaiting_after_turn_done() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-askuser-esc-20260929.tcap",
    ))
    .expect("valid live capture");
    let (rows, cols) = capture.geometry.expect("recorded terminal geometry");
    let sid = "claude-askuser-esc";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "claude");
    install_test_grid(&state, sid, rows, cols, 2000);
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    let mut saw_wait = false;
    let mut saw_esc = false;
    let mut saw_done = false;
    for record in capture.records {
        match record.direction {
            crate::pty_capture::CaptureDirection::Output => {
                let data = utf8.push(&record.data);
                let data = escape.push(&data);
                let clean: &str = &data;
                processor.process_chunk(clean, &silence, sid, &state);
                if clean.contains("Claude needs your permission") {
                    saw_wait = true;
                    assert!(
                        await_session(&state, sid, |s| {
                            s.awaiting_input
                                && s.question_confident
                                && s.question_text.as_deref() == Some("Which color do you prefer?")
                        })
                        .await,
                        "an open AskUserQuestion must keep the confident badge and its own title; the generic notification must not relabel it"
                    );
                    // Catches: awaiting_input is set, but the mobile choice
                    // overlay has no title or options for the live Claude dialog.
                    assert!(
                        await_session(&state, sid, |s| {
                            s.choice_prompt.as_ref().is_some_and(|prompt| {
                                prompt.title == "Which color do you prefer?"
                                    && prompt.options.len() == 5
                                    && prompt.selection_mode
                                        == Some(crate::output_parser::ChoiceSelectionMode::NavigateEnter)
                                    && prompt
                                        .options
                                        .iter()
                                        .any(|option| option.key == "2" && option.label == "Green")
                            })
                        })
                        .await,
                        "live AskUserQuestion must expose its choices to mobile"
                    );
                }
                saw_done |= clean.contains("Worked for 4s");
            }
            crate::pty_capture::CaptureDirection::Input if saw_wait && record.data == b"\x1b" => {
                saw_esc = true;
                assert!(
                    await_session(&state, sid, |s| s.awaiting_input).await,
                    "bare Esc must not retract a still-open dialog before Claude responds"
                );
            }
            crate::pty_capture::CaptureDirection::Input => {}
            // Fixture replays carry no emulator replies.
            crate::pty_capture::CaptureDirection::Reply => {}
        }
    }
    assert!(
        saw_wait && saw_esc && saw_done,
        "capture must contain the full scenario"
    );
    assert!(
        await_session(&state, sid, |s| !s.awaiting_input && !s.question_confident).await,
        "the completed turn must retract Claude's dismissed question"
    );

    // Catches: Esc ends the turn with no Stop hook, so the hook-driven BUSY
    // stays latched and queued input never flushes. Nothing here stores IDLE by
    // hand: the dismissal itself must have released the session.
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Acquire),
        SHELL_IDLE,
        "the dismissed AskUserQuestion must return the session to idle"
    );

    // The captured composer is ready after Claude finishes; exercise the same
    // PTY write used by MCP submit.
    #[cfg(unix)]
    {
        silence.lock().confirm_idle();
        // Captured agent output owns this recording composer; the shell
        // child is only its PTY holder, not a foreground-detection scenario.
        state
            .session_maps
            .session_states
            .get_mut(sid)
            .unwrap()
            .spawn_root_role = crate::state::SpawnRootRole::DirectProgram;
        let bytes = insert_recording_session(&state, sid);
        assert!(matches!(
            write_agent_submission_to_pty(&state, sid, "echo ready"),
            AgentSubmissionWrite::Complete { .. }
        ));
        assert!(
            bytes
                .lock()
                .unwrap()
                .windows(b"echo ready".len())
                .any(|part| part == b"echo ready")
        );
    }
}

// Catches: an imperative native title sets awaiting but exports no named controls.
#[tokio::test(flavor = "current_thread")]
async fn claude_imperative_title_exports_native_choices() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-imperative-title-2074.tcap",
    ))
    .expect("authentic Claude capture");
    let (rows, cols) = capture.geometry.expect("observed PTY geometry");
    let sid = "claude-imperative";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "claude");
    state
        .session_maps
        .session_states
        .insert("other-session".into(), Default::default());
    install_test_grid(&state, sid, rows, cols, 2000);
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    let mut answered = false;
    for record in capture.records {
        match record.direction {
            crate::pty_capture::CaptureDirection::Output => {
                let data = utf8.push(&record.data);
                let data = escape.push(&data);
                let clean: &str = &data;
                processor.process_chunk(clean, &silence, sid, &state);
            }
            crate::pty_capture::CaptureDirection::Input if record.data == b"\x1b[B\r" => {
                assert!(await_session(&state, sid, |s| {
                    s.awaiting_input && s.question_text.as_deref() == Some("Pick a colour")
                        && s.choice_prompt.as_ref().is_some_and(|prompt| {
                            prompt.title == "Pick a colour"
                                && prompt.selection_mode == Some(
                                    crate::output_parser::ChoiceSelectionMode::NavigateEnter,
                                )
                                && prompt.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>()
                                    == ["Red", "Green", "Blue", "Type something.", "Chat about this"]
                        })
                }).await, "imperative title must export its native ordered choices");
                let snapshot =
                    serde_json::to_value(&*state.session_maps.session_states.get(sid).unwrap())
                        .unwrap();
                assert_eq!(snapshot["choice_prompt"]["title"], "Pick a colour");
                assert_eq!(snapshot["choice_prompt"]["options"][1]["label"], "Green");
                crate::state::resolve_choice_prompt_input(&state, sid, "\x1b[B");
                crate::state::resolve_choice_prompt_input(&state, sid, "\r");
                answered = true;
            }
            crate::pty_capture::CaptureDirection::Input => {}
            // Fixture replays carry no emulator replies.
            crate::pty_capture::CaptureDirection::Reply => {}
        }
    }
    assert!(answered, "capture must contain the native Green answer");
    assert!(
        await_session(&state, sid, |s| !s.awaiting_input
            && s.choice_prompt.is_none())
        .await,
        "answered form must release the question controls"
    );
    let other = state
        .session_maps
        .session_states
        .get("other-session")
        .unwrap();
    assert!(
        !other.awaiting_input && other.choice_prompt.is_none(),
        "the answer must not modify another session"
    );
}

/// Live Claude 2.1.286 two-question AskUserQuestion (`Lista`, `Branch`, `Submit`
/// tabs) answered with Enter, Down+Enter, Enter. Every step must expose the
/// dialog that is on screen to the mobile overlay: the second question, and the
/// Submit review whose rows carry no `Enter to select` footer (#1766-9311).
#[tokio::test(flavor = "current_thread")]
async fn claude_multi_question_capture_exposes_every_tab_to_mobile() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-askuser-multi-question-20261012.tcap",
    ))
    .expect("valid live capture");
    let (rows, cols) = capture.geometry.expect("recorded terminal geometry");
    let sid = "claude-multi-question";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "claude");
    install_test_grid(&state, sid, rows, cols, 2000);
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    let mut saw_wait = false;
    let mut answers = 0;
    for record in capture.records {
        match record.direction {
            crate::pty_capture::CaptureDirection::Output => {
                let data = utf8.push(&record.data);
                let data = escape.push(&data);
                let clean: &str = &data;
                processor.process_chunk(clean, &silence, sid, &state);
                saw_wait |= clean.contains("Claude needs your permission");
            }
            crate::pty_capture::CaptureDirection::Input if saw_wait && record.data == b"\r" => {
                // Each Enter answers the dialog currently on screen: check what
                // the phone was offered just before it.
                let (title, labels): (&str, &[&str]) = match answers {
                    0 => ("Which list?", &["Lista A", "Lista B", "Lista C"]),
                    1 => (
                        "Where do I publish?",
                        &["Merge in main", "Publish from branch", "No push"],
                    ),
                    _ => (
                        "Ready to submit your answers?",
                        &["Submit answers", "Cancel"],
                    ),
                };
                // Catches: the overlay keeps the first question (or nothing)
                // after Claude advances to the next tab or to the Submit review.
                assert!(
                    await_session(&state, sid, |s| {
                        s.choice_prompt.as_ref().is_some_and(|prompt| {
                            prompt.title.rsplit('\n').next() == Some(title)
                                && prompt.title.starts_with('←')
                                && prompt.title.contains("✔ Submit")
                                && prompt.selection_mode
                                    == Some(
                                        crate::output_parser::ChoiceSelectionMode::NavigateEnter,
                                    )
                                && labels.iter().enumerate().all(|(i, label)| {
                                    prompt.options.get(i).is_some_and(|o| o.label == *label)
                                })
                        })
                    })
                    .await,
                    "step {answers} must expose {title:?} to mobile; screen: {:#?}",
                    state
                        .grid
                        .vt_log_buffers
                        .get(sid)
                        .unwrap()
                        .lock()
                        .screen_rows()
                );
                answers += 1;
                crate::state::resolve_choice_prompt_input(&state, sid, "\r");
            }
            // Every PTY write passes through the same resolver in production.
            crate::pty_capture::CaptureDirection::Input if saw_wait => {
                crate::state::resolve_choice_prompt_input(
                    &state,
                    sid,
                    std::str::from_utf8(&record.data).expect("captured keys are UTF-8"),
                );
            }
            crate::pty_capture::CaptureDirection::Input => {}
            // Fixture replays carry no emulator replies.
            crate::pty_capture::CaptureDirection::Reply => {}
        }
    }
    assert_eq!(answers, 3, "capture must hold two answers and the submit");
    // Catches: the Submit review stays latched as a waiting question after the
    // answers were delivered.
    assert!(
        await_session(&state, sid, |s| s.choice_prompt.is_none()
            && !s.awaiting_input)
        .await,
        "the submitted form must release the overlay"
    );
}

/// Live Claude 2.1.358 form with three questions. Every step closes with a
/// labelled rule, and the two shorter steps leave blank rows above it.
// Catches: the session leaves Needs you after the first answer, or a step
// offers only Yes/No instead of its own options.
#[tokio::test]
async fn claude_form_above_a_closing_rule_awaits_input_on_every_step() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().to_path_buf());
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-2.1.358-multi-question-closing-rule-3767.tcap",
    ))
    .expect("valid live capture");
    let (rows, cols) = capture.geometry.expect("recorded terminal geometry");
    let sid = "a837bdb5-a9c5-4124-bae1-5f4bfdb636e5";
    let (state, silence) = chunk_trace_state(sid);
    state.config.write().progress_tracking = false;
    set_test_agent(&state, sid, "claude");
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .hook_instrumented = true;
    install_test_grid(&state, sid, rows, cols, 2000);
    let mut processor = ChunkProcessor::new(None, Some(sid.into()));
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escapes = EscapeAwareBuffer::new();
    let mut rx = state.event_bus.subscribe();
    let mut steps = Vec::new();
    for record in capture.records {
        match record.direction {
            crate::pty_capture::CaptureDirection::Output => {
                let data = escapes.push(utf8.push(&record.data));
                processor.process_chunk(&data, &silence, sid, &state);
            }
            // Each recorded Enter answers the step then on screen.
            crate::pty_capture::CaptureDirection::Input => {
                let session = state.session_state_with_shell(sid).unwrap();
                let labels = session.choice_prompt.map(|prompt| {
                    prompt
                        .options
                        .into_iter()
                        .map(|option| option.label)
                        .collect::<Vec<_>>()
                });
                steps.push((session.awaiting_input, labels.unwrap_or_default()));
                crate::state::resolve_choice_prompt_input(&state, sid, "\r");
            }
            crate::pty_capture::CaptureDirection::Reply => {}
        }
        while let Ok(event) = rx.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
    }
    let expected: [&[&str]; 5] = [
        &[
            "Yes",
            "Yes, and switch to auto mode · auto mode handles these prompts for you",
            "No",
        ],
        &[
            "Markdown con tabelle (Recommended)",
            "CSV",
            "JSON",
            "Type something else",
        ],
        &[
            "Alfabetico (Recommended)",
            "Per importo decrescente",
            "Per ordine di comparsa",
            "Type something else",
        ],
        &["Sì (Recommended)", "No", "Type something else"],
        &["Submit answers", "Cancel"],
    ];
    assert_eq!(
        steps,
        expected.map(|labels| (true, labels.iter().map(|l| l.to_string()).collect()))
    );
    // The capture ends after the submitted form left the screen.
    let session = state.session_state_with_shell(sid).unwrap();
    assert!(!session.awaiting_input && session.choice_prompt.is_none());
}

#[tokio::test(flavor = "current_thread")]
async fn protocol_awaiting_clears_on_protocol_busy_and_idle() {
    for (session_id, target, label) in [
        ("protocol-clear-busy", SHELL_BUSY, "busy"),
        ("protocol-clear-idle", SHELL_IDLE, "idle"),
    ] {
        let state = accumulating_state(session_id);
        state.session_maps.shell_states.insert(
            session_id.to_string(),
            std::sync::atomic::AtomicU8::new(if target == SHELL_BUSY {
                SHELL_IDLE
            } else {
                SHELL_BUSY
            }),
        );
        state.session_maps.silence_states.insert(
            session_id.to_string(),
            Arc::new(Mutex::new(SilenceState::new())),
        );
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: session_id.to_string(),
            parsed: serde_json::json!({
                "type": "question",
                "prompt_text": "approval required",
                "confident": true,
            })
            .into(),
        });
        assert!(await_session(&state, session_id, |s| s.awaiting_input).await);

        transition_explicit_shell_state_with_hook(&state, session_id, target, label, true, || {});
        assert!(
            await_session(&state, session_id, |s| !s.awaiting_input
                && s.question_text.is_none())
            .await,
            "{label} must clear Protocol awaiting"
        );
        assert_eq!(
            state
                .session_maps
                .silence_states
                .get(session_id)
                .unwrap()
                .lock()
                .awaiting_rank(),
            None
        );
    }
}

/// A live choice prompt owns its own resolution (`resolve_choice_prompt_input`
/// fires on the option keypress). Retracting under it would clear the badge
/// while the dialog is still on screen waiting for a key.
#[test]
fn retraction_skips_a_session_with_a_live_choice_prompt() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let mut session = crate::state::SessionState {
        awaiting_input: true,
        question_confident: false,
        ..Default::default()
    };
    session.choice_prompt = Some(crate::output_parser::ChoicePromptPayload {
        command: None,
        dialog_id: None,
        title: "Which approach should I use?".to_string(),
        options: vec![],
        selection_mode: None,
        dismiss_key: None,
        amend_key: None,
        header: None,
        question_index: None,
        question_count: None,
    });
    state
        .session_maps
        .session_states
        .insert("s1".to_string(), session);

    let mut rx = state.event_bus.subscribe();
    emit_question_cleared_if_stale(&state, "s1");
    assert!(
        rx.try_recv().is_err(),
        "no retraction may be emitted while a choice prompt is live"
    );
}

/// The producer (here) and the consumer (state.rs) agree on one wire name.
/// A rename on either side would silently disable the retraction, which is
/// exactly the failure mode this whole path exists to prevent.
#[test]
fn retraction_is_emitted_as_question_cleared() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    state.session_maps.session_states.insert(
        "s1".to_string(),
        crate::state::SessionState {
            awaiting_input: true,
            question_confident: false,
            ..Default::default()
        },
    );

    let mut rx = state.event_bus.subscribe();
    emit_question_cleared_if_stale(&state, "s1");
    match rx.try_recv() {
        Ok(crate::state::AppEvent::PtyParsed { parsed, .. }) => {
            assert_eq!(
                parsed.get("type").and_then(|t| t.as_str()),
                Some("question-cleared")
            );
        }
        other => panic!("expected a PtyParsed retraction, got {other:?}"),
    }
}

/// Regression, observed 2026-08-21 on a live Claude tab: a multi-question
/// AskUserQuestion was on screen waiting on Boss and the tab read "working".
///
/// The first sub-question badges the tab. Answering it clears the badge — and
/// the second sub-question repaints its title and options while the footer row
/// stays byte-identical, so the changed-rows parser never fires again and no
/// clear path is at fault: the SET simply never came back. The re-arm is the
/// only thing standing between that and a tab that lies for the rest of the
/// wizard.
#[tokio::test(flavor = "current_thread", start_paused = false)]
async fn open_dialog_rearms_awaiting_after_a_sub_question_is_answered() {
    let first = askuserquestion_wizard_screen(0);
    let footer = crate::output_parser::ink_dialog_footer(&first)
        .expect("precondition: the Ink footer anchors the dialog");

    let state = accumulating_state("s1");
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: "s1".to_string(),
        parsed: serde_json::json!({
            "type": "question", "prompt_text": footer, "confident": true,
        })
        .into(),
    });
    assert!(
        await_session(&state, "s1", |s| s.awaiting_input).await,
        "the first sub-question must badge the tab"
    );

    // Boss answers it. Whatever cleared the badge — a typed line here — the
    // wizard is still open on its next sub-question.
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: "s1".to_string(),
        parsed: serde_json::json!({ "type": "user-input", "content": "1" }).into(),
    });
    assert!(
        await_session(&state, "s1", |s| !s.awaiting_input).await,
        "precondition: answering clears the badge"
    );

    let second = askuserquestion_wizard_screen(1);
    assert_ne!(second[2], first[2], "the body moved on");
    assert_eq!(
        second.last(),
        first.last(),
        "…but the footer did not — this is why the changed-rows parser is blind"
    );

    let evt = rearm_awaiting_for_open_dialog(&second, false, false, false, None)
        .expect("an open dialog with the badge off must re-arm");
    let ParsedEvent::Question {
        prompt_text,
        confident,
    } = &evt
    else {
        panic!("re-arm must be a Question, got {evt:?}");
    };
    assert_eq!(prompt_text, footer);
    assert!(confident, "an Ink footer is not a guess");

    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: "s1".to_string(),
        parsed: serde_json::json!({
            "type": "question", "prompt_text": prompt_text, "confident": confident,
        })
        .into(),
    });
    assert!(
        await_session(&state, "s1", |s| s.awaiting_input).await,
        "the tab must read awaiting again while the wizard is open"
    );
}

/// The re-arm must not fire per repaint, duplicate a pending question, or
/// step on a live choice prompt — each of those was a separate storm in the
/// history of this file.
#[test]
fn rearm_stays_silent_unless_the_badge_is_actually_off() {
    let screen = askuserquestion_wizard_screen(1);
    assert!(
        rearm_awaiting_for_open_dialog(&screen, true, false, false, None).is_none(),
        "already awaiting — re-arming every repaint would storm"
    );
    assert!(
        rearm_awaiting_for_open_dialog(&screen, false, true, false, None).is_none(),
        "a live choice prompt owns awaiting through its own resolve path"
    );
    let no_dialog = vec!["· Gallivanting… (15m 12s)".to_string(), "❯".to_string()];
    assert!(
        rearm_awaiting_for_open_dialog(&no_dialog, false, false, false, None).is_none(),
        "no dialog on screen, no badge"
    );
    let quoted = vec!["+  Enter to select · Esc to cancel".to_string()];
    assert!(
        rearm_awaiting_for_open_dialog(&quoted, false, false, false, None).is_none(),
        "a diff line quoting the footer is not a dialog"
    );
}

#[test]
fn hook_instrumented_open_dialog_recovers_a_missing_question_badge() {
    let screen = askuserquestion_wizard_screen(0);
    assert!(
        rearm_awaiting_for_open_dialog(&screen, false, false, false, None).is_some(),
        "a visible dialog still needs the user when the hook's awaiting signal is absent"
    );
}

/// Retained raw PTY bytes from md-2 / Story 131: awaiting is followed by
/// fifteen busy hooks, then a still-open dialog. Original read boundaries are
/// unavailable; a controlled split preserves the notification-before-busy order.
#[tokio::test]
async fn hooked_dialog_capture_preserves_question_until_the_dialog_is_answered() {
    let sid = "hooked-dialog-capture";
    let state = accumulating_state(sid);
    agent_session(&state, sid, SHELL_BUSY);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .hook_instrumented = true;
    // Observed independently with stty on the session's PTY, not a default.
    install_test_grid(&state, sid, 63, 236, 2000);
    let silence = test_session_silence(&state, sid);
    let mut processor = ChunkProcessor::new(None, None);
    let bytes = agent_prompt_fixture("claude-hooked-missing-question-20260921.raw");
    let capture = std::str::from_utf8(&bytes).expect("complete UTF-8 capture suffix");
    let notification = capture
        .find("\x1b]777;notify;")
        .expect("captured notification");
    let split = notification
        + capture[notification..]
            .find("\x1b]7770;state=busy")
            .expect("busy after notification");
    processor.process_chunk(&capture[..split], &silence, sid, &state);
    assert!(await_session(&state, sid, |s| s.awaiting_input).await);
    // Exact contiguous suffix of the retained live stream, starting at the
    // first busy hook after notify. The original PTY read boundaries are lost.
    let busy_tail = agent_prompt_fixture("claude-hooked-busy-choice-redraw-20260921.raw");
    assert_eq!(busy_tail, capture.as_bytes()[split..]);
    processor.process_chunk(
        std::str::from_utf8(&busy_tail).unwrap(),
        &silence,
        sid,
        &state,
    );
    let screen = state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .screen_rows();
    crate::output_parser::ink_dialog_footer(&screen)
        .expect("the captured dialog must be visible at the observed geometry");
    assert!(silence.lock().native_state_received());
    assert!(
        await_session(&state, sid, |s| s.awaiting_input
            && s.question_text
                .as_deref()
                .is_some_and(|text| text.ends_with("procedo?"))
            && s.choice_prompt.is_some())
        .await,
        "a hooked session with an open dialog must report its visible question after all queued hooks"
    );

    let mut events = state.event_bus.subscribe();
    processor.process_chunk("\x1b[?25h", &silence, sid, &state);
    assert!(
        std::iter::from_fn(|| events.try_recv().ok()).all(|event| !matches!(event,
            crate::state::AppEvent::PtyParsed { parsed, .. } if parsed["type"] == "question")),
        "an already-badged dialog must not emit a question on each repaint"
    );

    // A hook alone cannot prove the cached dialog is still live. Clear first;
    // only an actual repaint of a choice row may restore the same choice.
    processor.process_chunk("\x1b]7770;state=busy\x07", &silence, sid, &state);
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: sid.to_string(),
        parsed: serde_json::json!({ "type": "active-subtasks", "count": 6 }).into(),
    });
    assert!(
        await_session(&state, sid, |s| s.active_sub_tasks == 6
            && !s.awaiting_input
            && s.choice_prompt.is_none())
        .await,
        "a pure busy hook must not resurrect a stale dialog"
    );

    let option_row = screen
        .iter()
        .position(|row| row.contains("Tengo la riscrittura"))
        .expect("captured choice option");
    let repainted_option = screen[option_row].replacen('❯', " ", 1);
    assert_ne!(repainted_option, screen[option_row]);
    // Repaint a real option row without changing the option set. A busy hook
    // clears the old choice, so signature dedup must admit this fresh screen evidence.
    processor.process_chunk(
        &format!("\x1b[{};1H\x1b[2K{}", option_row + 1, repainted_option),
        &silence,
        sid,
        &state,
    );
    // A queued marker makes the accumulator drain every event from this chunk
    // before the assertion observes the state; the previous true bit is not proof.
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: sid.to_string(),
        parsed: serde_json::json!({ "type": "active-subtasks", "count": 7 }).into(),
    });
    assert!(
        await_session(&state, sid, |s| s.active_sub_tasks == 7
            && s.awaiting_input
            && s.question_text
                .as_deref()
                .is_some_and(|text| text.ends_with("procedo?"))
            && s.choice_prompt.is_some())
        .await,
        "the open choice dialog must retain its question after queued hook transitions"
    );
    processor.process_chunk(
        "\x1b[2J\x1b[H\x1b]7770;state=busy\x07",
        &silence,
        sid,
        &state,
    );
    assert!(
        await_session(&state, sid, |s| !s.awaiting_input
            && s.question_text.is_none())
        .await,
        "once the dialog disappears and work resumes, question must clear"
    );
}

/// The opening frame of a non-hook `AskUserQuestion`: the footer row genuinely
/// changed, so `parse_clean_lines` already parsed the real question this tick.
/// `SessionState.awaiting_input` is still false — this tick's events have not
/// reached it — so the badge guard alone lets the re-arm fire as well. The
/// accumulator keeps the LAST `prompt_text`, so the second event replaces the
/// question with the footer and the tab reads `⊠ … ✓ Submit`. It also resets
/// `last_question_text`, so the real question re-emits on the next repaint.
#[test]
fn rearm_yields_to_a_question_already_parsed_in_the_same_tick() {
    let screen = askuserquestion_wizard_screen(0);
    assert!(
        rearm_awaiting_for_open_dialog(&screen, false, false, false, None).is_some(),
        "precondition: this screen re-arms when nothing else spoke"
    );
    assert!(
        rearm_awaiting_for_open_dialog(&screen, false, false, true, None).is_none(),
        "the parsed question is the better text; the footer must not overwrite it"
    );
}

#[test]
fn question_suppress_resolves_from_agent_config() {
    use crate::config::{AgentSettings, AgentsConfig};
    let mut agents = AgentsConfig::default();
    let enabled = AgentSettings {
        hook_instrumentation: Some(true),
        ..Default::default()
    };
    agents.agents.insert("claude".into(), enabled);
    let disabled = AgentSettings {
        native_status_signals: Some(false),
        ..Default::default()
    };
    agents.agents.insert("codex".into(), disabled);

    // The host answer, not the OS: Windows supports hooks when the bundled
    // `tuic.exe` sits beside the binary.
    assert_eq!(
        hook_instrumented_for(&agents, Some("claude")),
        crate::agent_hook::hooks_supported_on_host()
    );
    assert!(
        !hook_instrumented_for(&agents, Some("codex")),
        "explicit false"
    );
    assert!(!hook_instrumented_for(&agents, Some("agy")), "no override");
    assert!(!hook_instrumented_for(&agents, None), "no agent type");
}

#[test]
fn osc133_a_transitions_to_idle_immediately() {
    let state = crate::state::tests_support::make_test_app_state();
    let session_id = "test-osc133-idle";
    state.session_maps.shell_states.insert(
        session_id.to_string(),
        std::sync::atomic::AtomicU8::new(SHELL_BUSY),
    );
    state
        .session_maps
        .shell_state_since_ms
        .insert(session_id.to_string(), std::sync::atomic::AtomicU64::new(0));
    state
        .session_maps
        .has_osc133_integration
        .insert(session_id.to_string(), ());

    let mut proc = ChunkProcessor::new(None, None);
    proc.handle_osc133_event('A', "", session_id, &state);

    let current = state
        .session_maps
        .shell_states
        .get(session_id)
        .unwrap()
        .load(std::sync::atomic::Ordering::Acquire);
    assert_eq!(
        current, SHELL_IDLE,
        "OSC 133 A should transition to idle immediately"
    );
}

#[test]
fn osc133_c_transitions_to_busy_immediately() {
    let state = crate::state::tests_support::make_test_app_state();
    let session_id = "test-osc133-busy";
    state.session_maps.shell_states.insert(
        session_id.to_string(),
        std::sync::atomic::AtomicU8::new(SHELL_IDLE),
    );
    state
        .session_maps
        .shell_state_since_ms
        .insert(session_id.to_string(), std::sync::atomic::AtomicU64::new(0));
    state
        .session_maps
        .has_osc133_integration
        .insert(session_id.to_string(), ());

    let mut proc = ChunkProcessor::new(None, None);
    proc.handle_osc133_event('C', "", session_id, &state);

    let current = state
        .session_maps
        .shell_states
        .get(session_id)
        .unwrap()
        .load(std::sync::atomic::Ordering::Acquire);
    assert_eq!(
        current, SHELL_BUSY,
        "OSC 133 C should transition to busy immediately"
    );
}

#[test]
fn osc133_a_emits_shell_state_event() {
    let state = crate::state::tests_support::make_test_app_state();
    let session_id = "test-osc133-emit";
    state.session_maps.shell_states.insert(
        session_id.to_string(),
        std::sync::atomic::AtomicU8::new(SHELL_BUSY),
    );
    state
        .session_maps
        .shell_state_since_ms
        .insert(session_id.to_string(), std::sync::atomic::AtomicU64::new(0));

    // Subscribe to event bus before transition
    let mut rx = state.event_bus.subscribe();

    let mut proc = ChunkProcessor::new(None, None);
    proc.handle_osc133_event('A', "", session_id, &state);

    // Check event_bus received a state change
    let evt = rx.try_recv();
    assert!(
        evt.is_ok(),
        "event_bus should have received a shell state event"
    );
    if let Ok(crate::state::AppEvent::PtyParsed {
        session_id: sid,
        parsed,
    }) = evt
    {
        assert_eq!(sid, session_id);
        assert_eq!(parsed["type"], "shell-state");
        assert_eq!(parsed["state"], "idle");
    } else {
        panic!("expected PtyParsed event with shell-state");
    }
}

#[test]
fn osc133_d_does_not_transition_alone() {
    // D means "command finished" but idle only happens when A arrives (prompt shown)
    let state = crate::state::tests_support::make_test_app_state();
    let session_id = "test-osc133-d";
    state.session_maps.shell_states.insert(
        session_id.to_string(),
        std::sync::atomic::AtomicU8::new(SHELL_BUSY),
    );
    state
        .session_maps
        .shell_state_since_ms
        .insert(session_id.to_string(), std::sync::atomic::AtomicU64::new(0));
    state
        .session_maps
        .has_osc133_integration
        .insert(session_id.to_string(), ());

    let mut proc = ChunkProcessor::new(None, None);
    proc.handle_osc133_event('D', "0", session_id, &state);

    let current = state
        .session_maps
        .shell_states
        .get(session_id)
        .unwrap()
        .load(std::sync::atomic::Ordering::Acquire);
    assert_eq!(
        current, SHELL_BUSY,
        "OSC 133 D alone should NOT transition — wait for A"
    );
}

#[test]
fn cc_tool_call_bash() {
    assert!(is_cc_tool_call_header(
        "⏺ Bash(curl -s 'http://localhost:9876/logs')"
    ));
}

#[test]
fn cc_tool_call_read() {
    assert!(is_cc_tool_call_header("⏺ Read(src/foo.rs)"));
}

#[test]
fn cc_tool_call_edit() {
    assert!(is_cc_tool_call_header("⏺ Edit(file_path=/srv/a.rs)"));
}

#[test]
fn cc_tool_call_mcp() {
    assert!(is_cc_tool_call_header(
        "⏺ mcp__tuicommander__ui(action=tab)"
    ));
}

#[test]
fn cc_tool_call_with_leading_whitespace() {
    assert!(is_cc_tool_call_header("  ⏺ Bash(ls)"));
}

#[test]
fn cc_prose_not_tool_call() {
    assert!(!is_cc_tool_call_header("⏺ Boss, ci sono molti tipi di OSC"));
}

#[test]
fn cc_prose_with_paren_not_tool_call() {
    assert!(!is_cc_tool_call_header(
        "⏺ Nessun errore (tutti i log puliti)"
    ));
}

#[test]
fn cc_calling_collapsed_not_tool_call() {
    assert!(!is_cc_tool_call_header(
        "⏺ Calling tuicommander 2 times… (ctrl+o to expand)"
    ));
}

#[test]
fn cc_mission_control_not_tool_call() {
    assert!(!is_cc_tool_call_header(
        "⏺ Mission Control: opened in TUIC tab"
    ));
}

#[test]
fn cc_empty_after_bullet_not_tool_call() {
    assert!(!is_cc_tool_call_header("⏺ "));
    assert!(!is_cc_tool_call_header("⏺"));
}

#[test]
fn cc_no_bullet_not_tool_call() {
    assert!(!is_cc_tool_call_header("Bash(ls)"));
    assert!(!is_cc_tool_call_header("plain text"));
}

#[test]
fn cleanup_session_clears_transient_session_maps() {
    use std::sync::atomic::{AtomicU8, AtomicU64};
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "cleanup-maps";
    state
        .session_maps
        .output_buffers
        .insert(sid.to_string(), Mutex::new(OutputRingBuffer::new(4096)));
    install_test_grid(&state, sid, 24, 80, 1000);
    state
        .session_maps
        .shell_states
        .insert(sid.to_string(), AtomicU8::new(SHELL_IDLE));
    state
        .session_maps
        .last_output_ms
        .insert(sid.to_string(), AtomicU64::new(0));
    state
        .session_maps
        .term_aliases
        .insert(sid.to_string(), "alias".to_string());
    state.session_maps.exit_codes.insert(sid.to_string(), 0);

    cleanup_session(sid, &state);

    assert!(!state.session_maps.output_buffers.contains_key(sid));
    assert!(!state.grid.vt_log_buffers.contains_key(sid));
    assert!(!state.session_maps.shell_states.contains_key(sid));
    assert!(!state.session_maps.last_output_ms.contains_key(sid));
    assert!(!state.session_maps.term_aliases.contains_key(sid));
    assert!(!state.session_maps.exit_codes.contains_key(sid));
}

#[test]
fn check_pending_planfiles_empty_is_noop() {
    let state = crate::state::tests_support::make_test_app_state();
    let mut cp = ChunkProcessor::new(None, None);
    cp.check_pending_planfiles("sid", &state);
    assert_eq!(
        cp.pending_planfiles,
        [] as [(std::string::String, std::time::Instant); 0]
    );
}

#[test]
fn check_pending_planfiles_drops_expired_and_tombstones() {
    use std::time::{Duration, Instant};
    let state = crate::state::tests_support::make_test_app_state();
    let mut cp = ChunkProcessor::new(None, None);
    let missing = "/no/such/planfile/expired.md".to_string();
    // Deadline in the (immediate) past: the internal `Instant::now()` runs
    // after the sleep, so `now > deadline` holds.
    cp.pending_planfiles.push((missing.clone(), Instant::now()));
    std::thread::sleep(Duration::from_millis(2));

    cp.check_pending_planfiles("sid", &state);

    assert!(
        cp.pending_planfiles.is_empty(),
        "an expired retry must be dropped from the queue"
    );
    assert!(
        cp.gaveup_planfiles.contains(&missing),
        "a dropped retry must be tombstoned so it is not re-queued forever"
    );
}

#[test]
fn check_pending_planfiles_keeps_missing_file_until_deadline() {
    use std::time::{Duration, Instant};
    let state = crate::state::tests_support::make_test_app_state();
    let mut cp = ChunkProcessor::new(None, None);
    let missing = "/no/such/planfile/pending.md".to_string();
    cp.pending_planfiles
        .push((missing, Instant::now() + Duration::from_secs(30)));

    cp.check_pending_planfiles("sid", &state);

    assert_eq!(
        cp.pending_planfiles.len(),
        1,
        "a not-yet-existing file with a live deadline stays queued"
    );
}

#[test]
fn check_pending_planfiles_emits_when_file_appears() {
    use std::time::{Duration, Instant};
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "planfile-emit";
    let mut cp = ChunkProcessor::new(None, None);

    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let file = dir.path().join("plan.md");
    std::fs::write(&file, "# plan").expect("write plan file");
    let path = file.to_string_lossy().to_string();

    cp.pending_planfiles
        .push((path.clone(), Instant::now() + Duration::from_secs(30)));
    let mut rx = state.event_bus.subscribe();

    cp.check_pending_planfiles(sid, &state);

    assert!(
        cp.pending_planfiles.is_empty(),
        "a resolved file must leave the retry queue"
    );
    assert!(
        cp.emitted_planfiles.contains(&path),
        "a resolved path must be recorded as emitted"
    );
    let mut got = false;
    while let Ok(evt) = rx.try_recv() {
        if let crate::state::AppEvent::PtyParsed { parsed, .. } = evt
            && parsed.get("type").and_then(|t| t.as_str()) == Some("plan-file")
            && parsed.get("path").and_then(|p| p.as_str()) == Some(path.as_str())
        {
            got = true;
        }
    }
    assert!(
        got,
        "a resolved plan file must emit a plan-file PtyParsed event"
    );
}

#[cfg(unix)]
#[test]
fn wake_session_returns_false_when_not_in_standby() {
    let state = crate::state::tests_support::make_test_app_state();
    assert_eq!(wake_session(&state, "not-parked"), Ok(false));
}

#[cfg(unix)]
#[test]
fn wake_session_errors_and_consumes_entry_when_session_missing() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "parked-but-gone";
    state
        .session_maps
        .standby_sessions
        .insert(sid.to_string(), 0);

    let res = wake_session(&state, sid);

    assert!(
        res.is_err(),
        "a standby entry without a live session must error"
    );
    assert!(res.unwrap_err().contains("Session not found"));
    assert!(
        !state.session_maps.standby_sessions.contains_key(sid),
        "the standby entry is consumed even on the error path"
    );
}

#[cfg(not(windows))]
#[test]
fn query_process_stats_empty_input_is_empty() {
    assert!(query_process_stats(&[]).is_empty());
}

#[test]
fn captured_codex_request_user_input_reaches_choice_prompt() {
    let bytes = agent_prompt_fixture("codex-native-question-2026.tcap");
    let capture = crate::pty_capture::decode_capture(&bytes).expect("real Codex capture");
    let (rows, cols) = capture.geometry.expect("capture records terminal geometry");
    let sid = "codex-question-capture";
    let (state, silence) = chunk_trace_state(sid);
    install_test_grid(&state, sid, rows, cols, 2000);
    set_test_agent(&state, sid, "codex");
    let mut rx = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    let mut prompts = Vec::new();

    for record in capture.records {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        let data = escape.push(utf8.push(&record.data));
        let clean: &str = &data;
        processor.process_chunk(clean, &silence, sid, &state);
        while let Ok(event) = rx.try_recv() {
            if let crate::state::AppEvent::PtyParsed { parsed, .. } = event
                && parsed.get("type").and_then(serde_json::Value::as_str) == Some("choice-prompt")
            {
                prompts.push(parsed);
            }
        }
    }

    assert!(
        prompts.iter().any(|prompt| {
            prompt.get("title").and_then(serde_json::Value::as_str) == Some("Pick a color.")
                && prompt["options"].as_array().is_some_and(|options| {
                    options
                        .iter()
                        .any(|option| option["key"] == "3" && option["label"] == "Blue")
                })
        }),
        "captured Codex question must reach the mobile choice-prompt state"
    );
}

/// Catches: a real ego selector remaining Idle with no mobile question/options.
#[test]
fn captured_ego_question_reaches_awaiting_and_full_mobile_choices() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "ego-single-question-20261012.tcap",
    ))
    .expect("recorded real ego question");
    let (rows, cols) = capture.geometry.unwrap();
    let sid = "ego-question-capture";
    let (state, silence) = chunk_trace_state(sid);
    install_test_grid(&state, sid, rows, cols, 2000);
    set_test_agent(&state, sid, "ego");
    let mut rx = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    for record in capture.records {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        let data = escape.push(utf8.push(&record.data));
        let clean: &str = &data;
        processor.process_chunk(clean, &silence, sid, &state);
        while let Ok(event) = rx.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
    }
    let session = state.session_maps.session_states.get(sid).unwrap();
    assert!(
        session.awaiting_input,
        "real ego human question was left Idle"
    );
    let prompt = session
        .choice_prompt
        .as_ref()
        .expect("ego question must have mobile choices");
    assert_eq!(
        prompt.title,
        "Does Boss authorize editing the orchestrator registry to integrate the finished mobile question fix?"
    );
    assert_eq!(
        prompt
            .options
            .iter()
            .map(|o| o.label.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Yes, authorize registry integration and keep the complete question visible on mobile",
            "No, leave the orchestrator registry unchanged and report the remaining work",
        ]
    );
    assert_eq!(
        prompt.selection_mode,
        Some(crate::output_parser::ChoiceSelectionMode::NavigateEnter)
    );
}

/// Catches: a retained answered ego selector becoming a new question on submit.
#[test]
fn captured_ego_answered_selector_does_not_notify_on_submit() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "ego-answered-selector-1997.tcap",
    ))
    .expect("real ego selector/answer/next-submission recording");
    let (rows, cols) = capture.geometry.unwrap();
    let sid = "ego-answered-selector";
    let (state, silence) = chunk_trace_state(sid);
    install_test_grid(&state, sid, rows, cols, 2000);
    set_test_agent(&state, sid, "ego");
    let mut rx = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    let mut saw_real_question = false;
    let mut submitted = false;
    let mut answered = false;
    let mut saw_retained_footer = false;
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            submitted |= record.data == b"Reply only OK, no question.\r";
            answered |= record.data == b"1\r";
            continue;
        }
        let data = escape.push(utf8.push(&record.data));
        let clean: &str = &data;
        processor.process_chunk(clean, &silence, sid, &state);
        while let Ok(event) = rx.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
        let session = state.session_maps.session_states.get(sid).unwrap();
        saw_real_question |= session.awaiting_input && session.choice_prompt.is_some();
        let screen = state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .screen_rows();
        let resumed = answered && screen.iter().any(|row| row.contains("Esc to interrupt"));
        if resumed && screen.iter().any(|row| row.contains("Esc cancels.")) {
            saw_retained_footer = true;
            assert!(
                crate::output_parser::parse_ego_question(&screen).is_none(),
                "answered selector above the working composer must not notify"
            );
        }
        if resumed || submitted {
            assert!(
                !session.awaiting_input,
                "ordinary submission resurrected the answered question"
            );
            assert!(
                session.choice_prompt.is_none(),
                "historical answer controls returned"
            );
        }
    }
    assert!(
        saw_real_question,
        "the real open selector must still reach awaiting"
    );
    assert!(
        submitted,
        "capture must include an ordinary next submission"
    );
    assert!(
        saw_retained_footer,
        "capture must reproduce a historical footer above the working composer"
    );
}

/// Catches: ego multiple/free-text questions losing their mobile question card.
#[test]
fn captured_ego_question_forms_keep_mobile_answer_controls() {
    let mut failures = Vec::new();
    for mode in ["single", "multiple", "free_text", "fresh_free_text"] {
        for cols in [120, 44] {
            if mode == "fresh_free_text" && cols == 44 {
                continue;
            }
            let fixture = if mode == "fresh_free_text" {
                "ego-fresh-free-text-1980.tcap".to_owned()
            } else {
                format!("ego-{mode}-{cols}-1973.tcap")
            };
            let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(&fixture))
                .expect("recorded real ego question");
            let (rows, cols) = capture.geometry.unwrap();
            let sid = "ego-question-forms";
            let (state, silence) = chunk_trace_state(sid);
            install_test_grid(&state, sid, rows, cols, 2000);
            set_test_agent(&state, sid, "ego");
            let mut rx = state.event_bus.subscribe();
            let mut processor = ChunkProcessor::new(None, None);
            let mut utf8 = Utf8ReadBuffer::new();
            let mut escape = EscapeAwareBuffer::new();
            for record in capture.records {
                if record.direction != crate::pty_capture::CaptureDirection::Output {
                    continue;
                }
                let data = escape.push(utf8.push(&record.data));
                let clean: &str = &data;
                processor.process_chunk(clean, &silence, sid, &state);
                while let Ok(event) = rx.try_recv() {
                    crate::state::tests_support::apply_replay_event(&state, &event);
                }
            }
            let session = state.session_maps.session_states.get(sid).unwrap();
            let expected_mode = if mode == "single" {
                "navigate-enter"
            } else {
                "toggle-enter"
            };
            let prompt_ok = if mode.ends_with("free_text") {
                session.choice_prompt.is_none()
            } else {
                session.choice_prompt.as_ref().is_some_and(|prompt| {
                    prompt.options.len() == 2
                        && prompt.options[0].label.contains("Parser regression")
                        && prompt.options[1].label.contains("Mobile answer controls")
                        && serde_json::to_value(prompt.selection_mode).unwrap() == expected_mode
                })
            };
            if std::env::var_os("TUIC_QUESTION_EVIDENCE").is_some() {
                println!(
                    "EGO1973:{}",
                    serde_json::json!({"fixture": fixture, "state": &*session})
                );
            }
            if !session.awaiting_input
                || !session.question_confident
                || session.question_text.as_deref()
                    != Some(if mode == "fresh_free_text" {
                        "Which release check should we run?"
                    } else {
                        "Which release checks should we run?"
                    })
                || !prompt_ok
            {
                failures.push(format!(
                    "{fixture}: awaiting={}, question={:?}, choice={:?}",
                    session.awaiting_input, session.question_text, session.choice_prompt
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "real ego question forms lost mobile controls:\n{}",
        failures.join("\n")
    );
}

/// Catches inserting spaces mid-word in a soft-wrapped title, option or footer.
#[test]
fn softwrap_1977_question_uses_original_word_boundaries() {
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("softwrap-question-1977-24.tcap"))
            .expect("controlled PTY selector recording");
    let (rows, cols) = capture.geometry.unwrap();
    let sid = "ego-question-capture";
    let (state, silence) = chunk_trace_state(sid);
    install_test_grid(&state, sid, rows, cols, 2000);
    set_test_agent(&state, sid, "ego");
    let mut rx = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    for record in capture.records {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        let data = escape.push(utf8.push(&record.data));
        let clean: &str = &data;
        processor.process_chunk(clean, &silence, sid, &state);
        while let Ok(event) = rx.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
    }
    let session = state.session_maps.session_states.get(sid).unwrap();
    assert!(
        session.awaiting_input,
        "soft-wrapped selector was not detected"
    );
    let prompt = session
        .choice_prompt
        .as_ref()
        .expect("ego question must have mobile choices");
    assert_eq!(
        prompt.title,
        "Does Boss authorize editing the orchestrator registry?"
    );
    assert_eq!(
        prompt
            .options
            .iter()
            .map(|o| o.label.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Yes, authorize registry integration",
            "No, leave it unchanged",
        ]
    );
    assert_eq!(
        prompt.selection_mode,
        Some(crate::output_parser::ChoiceSelectionMode::NavigateEnter)
    );
}

/// The trace is the refactor's contract. Replaying the same bytes twice
/// through two independent pipelines must produce the identical trace —
/// if this is flaky, every characterization assertion below is worthless.
#[test]
fn chunk_trace_is_deterministic_for_a_real_capture() {
    for fixture in [
        "grok-1.0.5-minimal-turn.tcap",
        "claude-quoted-ink-footer.tcap",
    ] {
        let bytes = agent_prompt_fixture(fixture);
        let a = trace_capture_through_process_chunk(&bytes, Some("claude"));
        let b = trace_capture_through_process_chunk(&bytes, Some("claude"));
        assert_eq!(a, b, "{fixture}: chunk trace must be reproducible");
        assert!(
            a.per_chunk_events.iter().any(|c| !c.is_empty()),
            "{fixture}: a capture that emits nothing cannot characterize anything"
        );
    }
}

/// The golden numbers below were recorded against the pre-refactor chunk
/// path (2026-09-05). They are deliberately concrete: a refactor that
/// changes WHICH chunk emits an event, or how many, breaks this.
#[test]
fn chunk_trace_matches_recorded_baseline() {
    for (fixture, agent) in [
        ("grok-1.0.5-minimal-turn.tcap", "grok"),
        ("claude-quoted-ink-footer.tcap", "claude"),
        ("claude-plan-picker.raw", "claude"),
        ("claude-generic-attention.raw", "claude"),
    ] {
        let bytes = agent_prompt_fixture(fixture);
        let trace = trace_capture_through_process_chunk(&bytes, Some(agent));
        let summary: Vec<(usize, Vec<String>)> = trace
            .per_chunk_events
            .iter()
            .enumerate()
            .filter(|(_, evts)| !evts.is_empty())
            .map(|(i, evts)| {
                (
                    i,
                    evts.iter()
                        .map(|e| {
                            e.get("type")
                                .and_then(|t| t.as_str())
                                .unwrap_or("?")
                                .to_string()
                        })
                        .collect(),
                )
            })
            .collect();
        let actual = format!(
            "{summary:?} shell={:?} q={:?} sig={:?} alt={} ring={}",
            trace.shell_state,
            trace.last_question_text,
            trace.last_choice_prompt_sig,
            trace.terminal_mode_fullscreen,
            trace.ring_len
        );
        let expected = match fixture {
            // The `intent` at 225 was ABSENT from the 2026-09-05 recording, and
            // its absence was the defect, not the baseline: this capture holds
            // `TUICommander v1.7.4 is connected. intent: Conto da 1 a 5.
            // (Count)` — the two markers the protocol forces into the same
            // first message, written as one sentence run. A column-0-only
            // anchor captured nothing at all from it. See
            // `the_ack_prefixed_intent_reaches_a_session` below for the text.
            "grok-1.0.5-minimal-turn.tcap" => {
                "[(0, [\"shell-state\"]), (225, [\"status-line\", \"intent\"])] \
                 shell=Some(1) q=None sig=None alt=false ring=28282"
            }
            "claude-quoted-ink-footer.tcap" => {
                "[(1, [\"shell-state\"]), (3, [\"shell-state\"]), (115, [\"shell-state\"]), \
                 (118, [\"shell-state\"])] shell=Some(1) q=None sig=None alt=false ring=1902"
            }
            // `progress` comes from the empty-value `OSC 9;4;3;` / `9;4;0;`
            // in this capture, accepted since #3177-951b.
            "claude-plan-picker.raw" => {
                "[(0, [\"progress\", \"status-line\", \"shell-state\"])] \
                 shell=Some(1) q=None sig=None alt=false ring=8196"
            }
            "claude-generic-attention.raw" => "[] shell=Some(0) q=None sig=None alt=false ring=59",
            other => panic!("no recorded baseline for {other}"),
        };
        // The literals above wrap with `\` continuations; normalise the run of
        // spaces that produces before comparing.
        let normalise = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(
            normalise(&actual),
            normalise(expected),
            "{fixture}: the chunk path changed what a session observes"
        );
    }
}

/// The baseline above records event TYPES; a tab title is made of the text.
/// This replays the same recorded grok turn through the same real chunk path
/// and asserts what the session actually reads out of an ack-prefixed intent —
/// body and `(title)` split at the right place, with the ack sentence gone.
#[test]
fn the_ack_prefixed_intent_reaches_a_session() {
    let bytes = agent_prompt_fixture("grok-1.0.5-minimal-turn.tcap");
    let trace = trace_capture_through_process_chunk(&bytes, Some("grok"));
    let intent = trace
        .per_chunk_events
        .iter()
        .flatten()
        .find(|e| e.get("type").and_then(|t| t.as_str()) == Some("intent"))
        .expect("the recorded turn declares an intent");
    assert_eq!(
        intent.get("text").and_then(|t| t.as_str()),
        Some("Conto da 1 a 5."),
        "the ack sentence must not survive into the intent body"
    );
    assert_eq!(
        intent.get("title").and_then(|t| t.as_str()),
        Some("Count"),
        "the (title) is the tab name — losing it is the whole cost of the bug"
    );
}

// Catches: the accumulator retains a broad menu after single matches or exact completion.
#[test]
fn recorded_ego_slash_menu_replaces_and_retracts_cached_items() {
    replay_ego_slash_menu(
        "ego-slash-filter-2030.tcap",
        &["broad", "single", "single", "single", "exact", "unmatched"],
        &[],
    );
}

// Catches: zero matches keep the previous result, or clearing prevents a new menu from appearing.
#[test]
fn recorded_ego_slash_menu_zero_matches_clear_and_reopen() {
    replay_ego_slash_menu(
        "ego-slash-zero-2030.tcap",
        &["broad", "single", "zero", "broad", "single"],
        &["/goal"],
    );
}

/// Catches: Escape leaves the native AskUserQuestion tool and busy state latched.
#[tokio::test(flavor = "current_thread")]
async fn claude_2839_escape_retires_question_tool_and_idles() {
    let sid = "5084b961-5870-4db4-9098-29ae04c1317e";
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-askuser-esc-21318-2839.tcap",
    ))
    .expect("valid live capture");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "claude");
    install_test_grid(&state, sid, rows, cols, 2000);
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    let mut processor = ChunkProcessor::new(None, Some(sid.into()));
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    let mut saw_tool = false;
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            let data = utf8.push(&record.data);
            let data = escape.push(&data);
            let clean: &str = &data;
            processor.process_chunk(clean, &silence, sid, &state);
            for _ in 0..200 {
                if state.session_maps.session_state_events.depth() == 0 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            saw_tool |= state
                .session_maps
                .session_states
                .get(sid)
                .unwrap()
                .current_tool
                .as_deref()
                == Some("AskUserQuestion");
        }
    }
    assert!(saw_tool, "the recorded hook must publish the question tool");
    assert_eq!(
        shell_of(&state, sid),
        SHELL_IDLE,
        "Escape must end the turn"
    );
    let session = state.session_maps.session_states.get(sid).unwrap();
    assert_eq!(
        session.current_tool, None,
        "Escape must retire the question tool"
    );
    assert!(
        !session.awaiting_input,
        "Escape must clear the question wait"
    );
    assert_eq!(
        processor.claude_hooks.tools.current(),
        None,
        "the stale tool must not return on the next chunk"
    );
}

/// Catches: the declined-question idle is recorded at a rank that later hooks
/// cannot override, so the next turn's `state=busy` hook is ignored and the tab
/// shows idle while Claude works.
#[tokio::test(flavor = "current_thread")]
async fn critic_1302_hook_busy_after_a_dismissed_question_is_honoured() {
    let sid = "critic-1302-late-busy";
    let (state, silence, processor) = replay_claude_askuser_esc(sid).await;
    assert_eq!(shell_of(&state, sid), SHELL_IDLE);

    processor.handle_tuic_state("busy", sid, &state);
    assert_eq!(
        shell_of(&state, sid),
        SHELL_BUSY,
        "a busy hook after the dismissal starts a new turn"
    );
    assert!(silence.lock().hook_busy());

    processor.handle_tuic_state("idle", sid, &state);
    assert_eq!(shell_of(&state, sid), SHELL_IDLE);
}

/// Catches: the decline wording in ordinary output (an agent quoting it, a
/// diff) idles a Claude that is busy and not awaiting any question.
#[tokio::test(flavor = "current_thread")]
async fn critic_1302_decline_text_without_a_pending_question_leaves_busy_alone() {
    let sid = "critic-1302-quote";
    let (state, silence, mut processor) = replay_claude_askuser_esc(sid).await;
    processor.handle_tuic_state("busy", sid, &state);
    assert_eq!(shell_of(&state, sid), SHELL_BUSY);

    processor.process_chunk(
        "\r\nUser declined to answer questions\r\n",
        &silence,
        sid,
        &state,
    );
    assert_eq!(
        shell_of(&state, sid),
        SHELL_BUSY,
        "no confident question was pending, so the text proves nothing"
    );
}

/// Catches: confirmation samples only the current Working screen and forgets a
/// submitted turn that has already reached its question before the worker runs.
/// The response is the real Codex request_user_input capture, not invented ANSI.
#[cfg(unix)]
#[test]
fn submit_paths_do_not_toast_when_captured_codex_turn_already_reached_a_question() {
    // The capture holds terminal queries whose replies need this writer's lock,
    // which Enter still holds while the response is consumed inline. A cooked tty
    // withholds replies (`tty_would_swallow_reply`), so they cannot self-deadlock.
    struct CapturedTurnWriter {
        state: Arc<AppState>,
        sid: String,
        response: Vec<Vec<u8>>,
        writes: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    }
    impl std::io::Write for CapturedTurnWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.writes.lock().unwrap().push(bytes.to_vec());
            if bytes == b"\r" {
                let silence = self
                    .state
                    .session_maps
                    .silence_states
                    .get(&self.sid)
                    .unwrap()
                    .clone();
                let mut reader = ChunkProcessor::new(None, None);
                for chunk in &self.response {
                    reader.process_chunk(
                        &String::from_utf8_lossy(chunk),
                        &silence,
                        &self.sid,
                        &self.state,
                    );
                }
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    use crate::pty_capture::CaptureDirection::{Input, Output};
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "codex-request-user-input-20260929.tcap",
    ))
    .unwrap();
    let (rows, cols) = capture.geometry.unwrap();
    let text_index = capture
        .records
        .iter()
        .position(|record| {
            record.direction == Input && record.data.starts_with(b"Before doing any work")
        })
        .unwrap();
    let enter_index = text_index + 1;
    assert_eq!(capture.records[enter_index].data, b"\r");
    let text = String::from_utf8(capture.records[text_index].data.clone()).unwrap();
    let question_end = capture
        .records
        .iter()
        .enumerate()
        .skip(enter_index + 1)
        .find(|(_, record)| {
            record
                .data
                .windows(b"state=idle".len())
                .any(|w| w == b"state=idle")
        })
        .map(|(index, _)| index + 1)
        .unwrap();
    let response: Vec<Vec<u8>> = capture.records[enter_index + 1..question_end]
        .iter()
        .filter(|record| record.direction == Output)
        .map(|record| record.data.clone())
        .collect();

    for path in ["brief", "queued_input"] {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let sid = format!("captured-confirmation-{path}");
        agent_session(&state, &sid, SHELL_IDLE);
        state
            .session_maps
            .session_states
            .get_mut(&sid)
            .unwrap()
            .agent_type = Some("codex".into());
        let mut vt = VtLogBuffer::new(rows, cols, 2000);
        for record in capture.records[..text_index]
            .iter()
            .filter(|record| record.direction == Output)
        {
            vt.process(&record.data);
        }
        state
            .grid
            .vt_log_buffers
            .insert(sid.clone(), Mutex::new(vt));
        state
            .session_maps
            .output_buffers
            .insert(sid.clone(), Mutex::new(OutputRingBuffer::new(1 << 20)));
        let writes = Arc::new(std::sync::Mutex::new(Vec::new()));
        insert_session_with_writer(
            &state,
            &sid,
            Box::new(CapturedTurnWriter {
                state: Arc::clone(&state),
                sid: sid.clone(),
                response: response.clone(),
                writes: Arc::clone(&writes),
            }),
            TtyMode::Cooked,
        );
        let injection = match path {
            "brief" => crate::state::PendingInjection::initial_prompt(&text),
            _ => crate::state::PendingInjection::user_command(&text),
        };
        state
            .pending_injections
            .entry(sid.clone())
            .or_default()
            .push_back(injection);
        let mut alerts = state.event_bus.subscribe();
        flush_pending_injections_blocking(&state, &sid);
        assert!(std::iter::from_fn(|| alerts.try_recv().ok()).all(|event| !matches!(event,
            crate::state::AppEvent::McpToast { ref title, .. } if title == "Agent input was not confirmed"
        )), "{path}: the accepted turn must not produce a false failure toast");
        assert_eq!(
            writes
                .lock()
                .unwrap()
                .iter()
                .filter(|write| write.as_slice() == b"\r")
                .count(),
            1,
            "{path}: a confirmed turn must not receive a duplicate Enter"
        );
    }
}

// Catches: a clipped native AskUserQuestion exporting no controls and falling back to binary Yes/No.
#[tokio::test(flavor = "current_thread")]
async fn captured_claude_narrow_question_remains_answerable() {
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("claude-narrow-2093.tcap"))
            .expect("authentic narrow Claude capture");
    assert_eq!(capture.geometry, Some((14, 37)));
    assert!(
        capture
            .records
            .iter()
            .any(|r| r.direction == crate::pty_capture::CaptureDirection::Input)
    );
    let sid = "claude-narrow-2093";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "claude");
    install_test_grid(&state, sid, 14, 37, 2000);
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            let data = utf8.push(&record.data);
            let data = escape.push(&data);
            let clean: &str = &data;
            processor.process_chunk(clean, &silence, sid, &state);
        }
    }
    assert!(
        await_session(&state, sid, |s| {
            s.awaiting_input
                && s.question_text.as_deref() == Some("Pick a colour?")
                && s.choice_prompt.as_ref().is_some_and(|p| {
                    serde_json::to_value(p).unwrap()["selection_mode"] == "navigate-only"
                        && p.options.iter().map(|o| o.key.as_str()).collect::<Vec<_>>()
                            == ["↑", "↓", "↵"]
                        && p.options
                            .iter()
                            .map(|o| o.label.as_str())
                            .collect::<Vec<_>>()
                            == [
                                "Previous option",
                                "Next option",
                                "Select highlighted option",
                            ]
                })
        })
        .await,
        "clipped choices need explicit native navigation, never an invented complete list or binary fallback"
    );
    assert!(!crate::state::resolve_choice_prompt_input(
        &state, sid, "\x1b[B"
    ));
    assert!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .awaiting_input
    );
    assert!(crate::state::resolve_choice_prompt_input(&state, sid, "\r"));
    assert!(
        await_session(&state, sid, |s| !s.awaiting_input
            && s.choice_prompt.is_none())
        .await
    );
}

// Catches: PTY composition drops preview controls before desktop/mobile SessionState consumers receive them.
#[tokio::test(flavor = "current_thread")]
async fn captured_claude_preview_exports_shared_question_controls() {
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("claude-preview-wide-2536.tcap"))
            .expect("real preview capture");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let sid = "claude-preview-2536";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "claude");
    install_test_grid(&state, sid, rows, cols, 2000);
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            let data = utf8.push(&record.data);
            let data = escape.push(&data);
            let clean: &str = &data;
            processor.process_chunk(clean, &silence, sid, &state);
        }
    }
    assert!(
        await_session(&state, sid, |s| {
            s.awaiting_input
                && s.choice_prompt.as_ref().is_some_and(|p| {
                    p.title.contains("Posizione UI")
                        && p.title.contains("Endpoint Sec")
                        && p.options
                            .iter()
                            .map(|o| o.label.as_str())
                            .collect::<Vec<_>>()
                            == [
                                "Schede nel dettaglio processo (Recommended)",
                                "Nuova scheda Inspect",
                                "Chat about this",
                            ]
                        && p.options[0]
                            .hint
                            .as_deref()
                            .is_some_and(|hint| hint.contains("Files"))
                })
        })
        .await,
        "both transports must publish clean native choices and their selected preview"
    );
}

/// Catches: Pi promise completion emits a frame that does not retract the
/// confident wait in the real terminal parser and session accumulator.
#[test]
fn captured_pi_modal_completion_retracts_the_accumulated_wait() {
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("pi-extension-modals-2629.tcap"))
            .expect("real Pi 0.84.2 modal recording");
    assert_eq!(capture.geometry, Some((41, 128)));
    let sid = "pi-modal-retraction";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "pi");
    let mut receiver = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    let mut transitions = Vec::new();
    let mut previous = false;
    for record in capture.records {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        let data = escape.push(utf8.push(&record.data));
        let clean: &str = &data;
        processor.process_chunk(clean, &silence, sid, &state);
        while let Ok(event) = receiver.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
            let waiting = state
                .session_maps
                .session_states
                .get(sid)
                .unwrap()
                .awaiting_input;
            if waiting != previous {
                transitions.push(waiting);
                previous = waiting;
            }
        }
    }
    // Eleven native modal promises: each enter/escape or factory exception must
    // produce exactly one set followed by one clear. New-session stays idle.
    assert_eq!(transitions, [true, false].repeat(11));
    assert!(
        !state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .awaiting_input
    );
}

#[test]
fn captured_pi_fast_modal_exception_cannot_latch_after_coalescing() {
    // Catches: awaiting and idle share a read before the accumulator sees SET.
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("pi-extension-modals-2629.tcap"))
            .unwrap();
    let pair = capture
        .records
        .windows(2)
        .find(|pair| {
            pair.iter()
                .all(|record| record.direction == crate::pty_capture::CaptureDirection::Output)
                && pair[0]
                    .data
                    .windows(b"7770;state=awaiting".len())
                    .any(|w| w == b"7770;state=awaiting")
                && pair[1]
                    .data
                    .windows(b"7770;state=idle".len())
                    .any(|w| w == b"7770;state=idle")
                && pair[1].elapsed_us - pair[0].elapsed_us < 1000
        })
        .expect("recorded immediate custom-factory exception");
    let bytes = [pair[0].data.as_slice(), pair[1].data.as_slice()].concat();
    let sid = "pi-fast-modal";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "pi");
    let mut receiver = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    processor.process_chunk(std::str::from_utf8(&bytes).unwrap(), &silence, sid, &state);
    let mut saw_wait = false;
    while let Ok(event) = receiver.try_recv() {
        crate::state::tests_support::apply_replay_event(&state, &event);
        saw_wait |= state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .awaiting_input;
    }
    assert!(saw_wait, "the captured modal must actually SET a question");
    assert!(
        !state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .awaiting_input
    );
}

// Catches: native Claude permission requests are ignored, or matching completion latches awaiting.
#[tokio::test]
async fn claude_permission_answer_does_not_latch_wait() {
    let sid = "claude-permission-2627";
    let (state, mut processor) = claude_permission_state(sid);
    for event in recorded_claude_permissions("accept") {
        feed_claude_permission(&state, &mut processor, sid, &event);
        match event["hook_event_name"].as_str().unwrap() {
            "PermissionRequest" => assert!(
                await_session(&state, sid, |s| s.awaiting_input && s.question_confident).await,
                "native PermissionRequest must request human attention"
            ),
            "PostToolUse" | "Stop" => assert!(
                await_session(&state, sid, |s| !s.awaiting_input).await,
                "matching native settlement must clear attention"
            ),
            _ => {}
        }
    }
}

// Catches: a plan refused with Escape (Claude 2.1.316 sends no PostToolUse and
// no Stop for it) keeps its confident wait, and a late copy of the settled
// ExitPlanMode receipt re-arms the human wait the refusal already settled.
#[tokio::test]
async fn late_structured_question_cannot_rearm_answered_wait() {
    let sid = "claude-plan-reject-2634";
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("claude-plan-reject-2634.tcap"))
            .expect("TUICCAP2 capture");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let (state, mut processor) = recorded_question_state(sid, "claude", rows, cols);
    let mut waited = false;
    replay_recorded_question(&state, &mut processor, sid, capture, |state, _| {
        let session = state.session_maps.session_states.get(sid).unwrap();
        waited = session.awaiting_input && session.question_confident;
    })
    .await;
    assert!(
        waited,
        "the recorded ExitPlanMode hook must own a confident wait"
    );
    assert!(
        await_session(&state, sid, |s| !s.awaiting_input).await,
        "Escape refused the plan: `User rejected Claude's plan` must settle the wait"
    );

    // The same native receipt again: the settled request must stay settled.
    let late = recorded_claude_question_receipts("plan-reject")
        .into_iter()
        .find(|receipt| receipt["hook_event_name"] == "PreToolUse")
        .expect("recorded ExitPlanMode PreToolUse");
    let silence = test_session_silence(&state, sid);
    processor.process_chunk(&recorded_owner_hook_frames(&late), &silence, sid, &state);
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    assert!(
        !state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .awaiting_input,
        "a late copy of the settled ExitPlanMode payload must not re-open its wait"
    );
}

// Catches: the second question of a recorded multi-question dialog repaints
// with the first question's header or no position, the card rewrites the
// native keys, or the card stays after the recorded answer.
#[tokio::test]
async fn recorded_multi_question_dialog_carries_its_card_until_answered() {
    let sid = "claude-ask-multiselect-2634";
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-ask-multiselect-2634.tcap",
    ))
    .expect("TUICCAP2 capture");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let (state, mut processor) = recorded_question_state(sid, "claude", rows, cols);
    let mut seen = Vec::new();
    replay_recorded_question(&state, &mut processor, sid, capture, |state, input| {
        let snap = snapshot(state, sid);
        let prompt = snap.choice_prompt.clone();
        seen.push((
            input,
            snap.question_card.map(|card| card.questions.len()),
            prompt.as_ref().and_then(|p| p.header.clone()),
            prompt.as_ref().and_then(|p| p.question_index),
            prompt.map(|p| {
                let mut keys = vec![p.title];
                keys.extend(
                    p.options
                        .into_iter()
                        .map(|o| format!("{}={}", o.key, o.label)),
                );
                keys
            }),
        ));
    })
    .await;
    assert_eq!(
        seen[0].1,
        Some(2),
        "the open wait carries the recorded card: {seen:?}"
    );
    assert_eq!(
        (seen[0].2.as_deref(), seen[0].3),
        (Some("Color"), Some(1)),
        "first question on screen: {seen:?}"
    );
    assert_eq!(
        (seen[1].2.as_deref(), seen[1].3),
        (Some("Sizes"), Some(2)),
        "the repaint of the second question: {seen:?}"
    );
    let rows = seen[1].4.clone().expect("native dialog");
    assert!(
        rows.iter().skip(1).all(|row| !row.starts_with('=')) && rows.len() >= 3,
        "native keys stay screen-derived: {rows:?}"
    );
    assert!(
        await_session(&state, sid, |s| !s.awaiting_input).await,
        "the recorded answer settles the wait"
    );
    assert!(
        snapshot(&state, sid).question_card.is_none(),
        "no card after the answer"
    );
}

// Catches: a plan approval shows no card while it waits, or keeps its card
// after the recorded PostToolUse approval.
#[tokio::test]
async fn recorded_plan_approval_card_clears_on_approval() {
    let sid = "claude-plan-approve-2634";
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("claude-plan-approve-2634.tcap"))
            .expect("TUICCAP2 capture");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let (state, mut processor) = recorded_question_state(sid, "claude", rows, cols);
    let mut kind = None;
    replay_recorded_question(&state, &mut processor, sid, capture, |state, _| {
        kind = snapshot(state, sid).question_card.map(|card| card.kind);
    })
    .await;
    assert_eq!(
        kind,
        Some(crate::agent_hook_payload::CardKind::PlanApproval)
    );
    assert!(await_session(&state, sid, |s| !s.awaiting_input).await);
    assert!(snapshot(&state, sid).question_card.is_none());
}

// Catches: the recorded ego native question shows no card while it waits, keeps
// it after `modal_end`, or a late copy of the settled `modal_open` reopens it.
#[tokio::test]
async fn recorded_ego_question_card_follows_its_modal() {
    let sid = "ego-question-answer-2634";
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("ego-question-answer-2634.tcap"))
            .expect("TUICCAP2 capture");
    let (rows, cols) = capture.geometry.expect("geometry");
    let (state, mut processor) = recorded_question_state(sid, "ego", rows, cols);
    let mut card = None;
    replay_recorded_question(&state, &mut processor, sid, capture, |state, input| {
        if input == 0 {
            card = snapshot(state, sid).question_card;
        }
    })
    .await;
    let card = card.expect("the open modal carries its card");
    assert_eq!(card.request_id, "01a19726-8a84-7331-a08f-596cdde18f79");
    assert_eq!(card.text(), "Choose readiness");
    assert!(await_session(&state, sid, |s| !s.awaiting_input).await);
    let session = state.session_maps.session_states.get(sid).unwrap().clone();
    assert!(session.wait_card.is_none() && snapshot(&state, sid).question_card.is_none());

    // A late copy of the settled modal_open, even after its session starts
    // again, must not name a wait.
    let silence = test_session_silence(&state, sid);
    for event in ["session_start", "modal_open"] {
        processor.process_chunk(&recorded_ego_frame(event), &silence, sid, &state);
    }
    tokio::task::yield_now().await;
    assert!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .wait_request
            .is_none(),
        "a settled ego modal id must never open again"
    );
}

// Catches: narrow single-choice questions lose their public awaiting state.
#[tokio::test]
async fn recorded_ego_single_narrow_question_awaits() {
    assert_recorded_question_awaits(
        "ego-single-44-1973.tcap",
        "ego",
        "Which release checks should we run?",
    );
}

// Catches: narrow multiple-choice questions lose their public awaiting state.
#[tokio::test]
async fn recorded_ego_multiple_narrow_question_awaits() {
    assert_recorded_question_awaits(
        "ego-multiple-44-1973.tcap",
        "ego",
        "Which release checks should we run?",
    );
}

// Catches: wide multiple-choice questions lose their public awaiting state.
#[tokio::test]
async fn recorded_ego_multiple_wide_question_awaits() {
    assert_recorded_question_awaits(
        "ego-multiple-120-1973.tcap",
        "ego",
        "Which release checks should we run?",
    );
}

// Catches: a free-text question without options never arms the shared wait.
#[tokio::test]
async fn recorded_ego_free_text_narrow_question_awaits() {
    assert_recorded_question_awaits(
        "ego-free_text-44-1973.tcap",
        "ego",
        "Which release checks should we run?",
    );
}

// Catches: side-by-side previews suppress the native question on narrow terminals.
#[tokio::test]
async fn recorded_claude_narrow_preview_question_awaits() {
    let mut awaiting = false;
    replay_native_question("claude-preview-narrow-2536.tcap", "claude", |_, session| {
        awaiting |=
            session.awaiting_input && session.question_confident && session.choice_prompt.is_some();
    });
    assert!(
        awaiting,
        "native preview must retain the shared question controls"
    );
}

// Catches: bare Enter retires an approval without ever publishing its wait, or
// leaves the public question latched after the recorded tool starts.
#[tokio::test]
async fn recorded_grok_enter_approval_awaits_then_resumes() {
    // The capture reader took the dialog's closing synchronized-update chunk
    // (record 1594) 27 us after the CR write (record 1593), so the parser can
    // only confirm the approval after the Enter record. Check the order of
    // the public states, not the state at the Enter record.
    let mut answered = false;
    let mut asked = false;
    let mut resumed = false;
    replay_native_question("grok-hook-enter-2624.tcap", "grok", |record, session| {
        if record.direction == crate::pty_capture::CaptureDirection::Input && record.data == b"\r" {
            answered = true;
        }
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            return;
        }
        asked |= session.awaiting_input && session.question_confident;
        resumed |= asked && answered && !session.awaiting_input;
    });
    assert!(
        answered && asked && resumed,
        "recorded Enter must answer a real approval and resume the tool"
    );
}

// Catches a native receipt advertising an unanswerable draft preview, or the
// deferred badge never becoming actionable or clearing after the recorded keys.
#[test]
fn recorded_claude_draft_wait_starts_only_after_stashing() {
    use crate::pty_capture::CaptureDirection::{Input, Output};
    for (fixture, owner) in [
        (
            "claude-draft-ask-3427.tcap",
            "273cbb8d-59a6-45a8-9a6e-d881c3fe0174",
        ),
        (
            "claude-draft-permission-3427.tcap",
            "adffd841-0566-4051-86c0-d5dc0a5660d5",
        ),
    ] {
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture)).unwrap();
        let (rows, cols) = capture.geometry.unwrap();
        let (state, silence) = chunk_trace_state(owner);
        set_test_agent(&state, owner, "claude");
        state
            .session_maps
            .session_states
            .get_mut(owner)
            .unwrap()
            .hook_instrumented = true;
        install_test_grid(&state, owner, rows, cols, 1000);
        let mut processor = ChunkProcessor::new(None, Some(owner.into()));
        let mut rx = state.event_bus.subscribe();
        let mut utf8 = Utf8ReadBuffer::new();
        let mut escapes = EscapeAwareBuffer::new();
        let mut stashed = false;
        let mut answered = false;
        for record in capture.records {
            match record.direction {
                Input => {
                    let input = std::str::from_utf8(&record.data).unwrap();
                    if input == "\x13" {
                        stashed = true;
                    } else if stashed && input == "\r" && !answered {
                        assert!(
                            snapshot(&state, owner).awaiting_input,
                            "{fixture}: actionable prompt failed to set Input before the answer"
                        );
                        answered = true;
                    }
                    crate::mcp_http::session::apply_input_bookkeeping(&state, owner, input);
                }
                Output => {
                    let data = escapes.push(utf8.push(&record.data));
                    processor.process_chunk(&data, &silence, owner, &state);
                }
                _ => continue,
            }
            while let Ok(event) = rx.try_recv() {
                crate::state::tests_support::apply_replay_event(&state, &event);
            }
            // The permission fixture starts before attachment trust; the real
            // test begins once the draft was entered during the active turn.
            if !stashed && record.elapsed_us > 20_000_000 {
                let session = snapshot(&state, owner);
                assert!(
                    !session.awaiting_input
                        && session.choice_prompt.is_none()
                        && session.question_card.is_none(),
                    "{fixture}: draft preview exposed Input at {}us",
                    record.elapsed_us
                );
            }
        }
        assert!(answered, "{fixture}: missing the recorded answer");
        assert!(
            !snapshot(&state, owner).awaiting_input,
            "{fixture}: answered wait latched"
        );
    }
}

// Catches: the digit that answers a real approval, or toggles a real checkbox before
// Escape, stays in the tracked composer, so the idle agent refuses submit and mail
// never wakes it (#3766-4847).
#[test]
fn recorded_dialog_digits_leave_no_composer_draft() {
    use crate::pty_capture::CaptureDirection::{Input, Output};
    for (owner, digit, title, label) in [
        ("approval-digit", "1", "Do you want to proceed?", "Yes"),
        ("checkbox-digit-cancel", "2", "Which fruits?", "[ ] Banana"),
    ] {
        let fixture = format!("claude-2.1.358-{owner}-3766.tcap");
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(&fixture)).unwrap();
        let (rows, cols) = capture.geometry.unwrap();
        let (state, silence) = chunk_trace_state(owner);
        set_test_agent(&state, owner, "claude");
        install_test_grid(&state, owner, rows, cols, 1000);
        let mut processor = ChunkProcessor::new(None, Some(owner.into()));
        let mut rx = state.event_bus.subscribe();
        let mut utf8 = Utf8ReadBuffer::new();
        let mut escapes = EscapeAwareBuffer::new();
        let mut answered_choices = Vec::new();
        for record in capture.records {
            match record.direction {
                Input => {
                    let input = std::str::from_utf8(&record.data).unwrap();
                    if input == digit {
                        let prompt = snapshot(&state, owner).choice_prompt.unwrap();
                        let option = prompt.options.iter().find(|option| option.key == digit);
                        answered_choices.push((prompt.title, option.unwrap().label.clone()));
                    }
                    crate::mcp_http::session::apply_input_bookkeeping(&state, owner, input);
                }
                Output => {
                    let data = escapes.push(utf8.push(&record.data));
                    processor.process_chunk(&data, &silence, owner, &state);
                }
                _ => continue,
            }
            while let Ok(event) = rx.try_recv() {
                crate::state::tests_support::apply_replay_event(&state, &event);
            }
        }
        assert_eq!(answered_choices, [(title.to_string(), label.to_string())]);
        let session = snapshot(&state, owner);
        assert!(!session.awaiting_input && session.choice_prompt.is_none());
        assert!(!has_partial_user_input(&state, owner));
    }
}

// Catches: startup controls leave user sessions idle, protocol waits stay unnamed,
// or the startup owner clears another native request instead of its own wait.
#[test]
fn recorded_startup_dialogs_name_waits_and_clear() {
    use serde_json::json;
    startup_dialog_survives_late_identity();
    startup_dialog_requires_native_controls_and_active_identity();
    codex_startup_cursor_only_chunk_keeps_wait();
    startup_selection_repaint_sends_one_parent_notice();
    codex_hook_trust_requires_native_controls_without_managed_answer();
    #[cfg(target_os = "macos")]
    recorded_startup_helpers_do_not_keep_ready_agent_working();
    #[cfg(unix)]
    managed_added_directory_survives_late_identity();
    for (name, agent, expected) in [
        (
            "claude-startup-3428.tcap",
            "claude",
            vec![
                "workspace_trust",
                "additional_directory_trust",
                "external_imports",
            ],
        ),
        (
            "claude-2.1.358-startup-lowercase-3815.tcap",
            "claude",
            vec![
                "workspace_trust",
                "additional_directory_trust",
                "external_imports",
            ],
        ),
        (
            "claude-2.1.358-startup-wrapped-path-3815.tcap",
            "claude",
            vec!["workspace_trust", "external_imports"],
        ),
        ("codex-startup-3428.tcap", "codex", vec!["workspace_trust"]),
        ("codex-hook-trust-3428.tcap", "codex", vec!["hook_trust"]),
    ] {
        let fixture = format!("src-tauri/src/fixtures/agent_prompts/{name}");
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(name)).unwrap();
        let sid = "replay-oracle";
        let (state, silence) = chunk_trace_state(sid);
        state
            .session_maps
            .session_parent
            .insert(sid.into(), "startup-parent".into());
        state
            .agent_inbox
            .entry("startup-parent".into())
            .or_default();
        set_test_agent(&state, sid, agent);
        let (rows, cols) = capture.geometry.unwrap();
        state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .resize(rows, cols);
        let mut rx = state.event_bus.subscribe();
        let mut cp = ChunkProcessor::new(None, None);
        let mut utf8 = Utf8ReadBuffer::new();
        let mut escapes = EscapeAwareBuffer::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut trace = vec![json!({"fixture":fixture,"agent":agent,"geometry":[rows,cols]})];
        for (record_index, record) in capture.records.iter().enumerate() {
            if record.direction != crate::pty_capture::CaptureDirection::Output {
                continue;
            }
            let data = escapes.push(utf8.push(&record.data));
            cp.process_chunk(&data, &silence, sid, &state);
            while let Ok(event) = rx.try_recv() {
                crate::state::tests_support::apply_replay_event(&state, &event);
                if let crate::state::AppEvent::PtyParsed { parsed, .. } = event {
                    if let Some(kind) = parsed["dialog_kind"].as_str() {
                        seen.insert(kind.to_string());
                        assert!(
                            state.session_state_with_shell(sid).unwrap().awaiting_input,
                            "{name}: {kind} controls did not set Needs you"
                        );
                    }
                    trace.push(json!({"record":record_index,"event":*parsed}));
                }
            }
            let snapshot = state.session_state_with_shell(sid).unwrap();
            trace.push(json!({"record":record_index,"state": {
                "shell":state.session_maps.shell_states.get(sid).unwrap().load(std::sync::atomic::Ordering::Acquire),
                "agent":snapshot.agent_state,"awaiting":snapshot.awaiting_input,
                "question":snapshot.question_text,"confident":snapshot.question_confident,
                "last_question":cp.last_question_text,"choice_sig":cp.last_choice_prompt_sig,
                "fullscreen":cp.terminal_mode.is_fullscreen(),
            }}));
        }
        let mailed: std::collections::BTreeSet<_> = state
            .agent_inbox
            .get("startup-parent")
            .unwrap()
            .iter()
            .filter_map(|message| serde_json::from_str::<serde_json::Value>(&message.content).ok())
            .filter(|notice| notice["state"] == "awaiting_input")
            .filter_map(|notice| notice["dialog_kind"].as_str().map(str::to_string))
            .collect();
        assert_eq!(
            mailed, seen,
            "{name}: typed wait did not reach the MCP parent inbox"
        );
        assert_eq!(
            seen,
            expected.into_iter().map(str::to_string).collect(),
            "{name}: missing startup kind"
        );
        assert!(
            !state.session_state_with_shell(sid).unwrap().awaiting_input,
            "{name}: ready composer retained startup wait"
        );
        trace.push(
            json!({"ring_len":state.session_maps.output_buffers.get(sid).unwrap().lock().len()}),
        );
        crate::replay_oracle::assert_golden(
            &std::path::Path::new("captures").join(format!("{fixture}.jsonl")),
            &crate::replay_oracle::state_changes(trace),
        );
    }
}

// Catches: hook trust silently stays idle, is offered a managed answer, or
// quoted hook prose without native controls raises a startup question.
fn codex_hook_trust_requires_native_controls_without_managed_answer() {
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("codex-hook-trust-3428.tcap"))
            .unwrap();
    let (rows, cols) = capture.geometry.unwrap();
    let mut vt = VtLogBuffer::new(rows, cols, 1000);
    let mut found = false;
    for record in capture.records {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        vt.process(&record.data);
        let screen = vt.screen_rows();
        let Some(dialog) = read_startup_dialog(Some("codex"), &screen)
            .filter(|dialog| dialog.kind == Some("hook_trust"))
        else {
            continue;
        };
        found = true;
        assert!(dialog.managed_policy(Some("codex"), true).is_none());
        assert!(dialog.managed_policy(Some("claude"), true).is_none());
        assert!(read_startup_dialog(None, &screen).is_none());
        assert!(read_startup_dialog(Some("claude"), &screen).is_none());
        let footer = screen
            .iter()
            .rposition(|row| !row.trim().is_empty())
            .unwrap();
        assert!(read_startup_dialog(Some("codex"), &screen[..footer]).is_none());
        let unselected: Vec<_> = screen.iter().map(|row| row.replace('›', " ")).collect();
        assert!(read_startup_dialog(Some("codex"), &unselected).is_none());
    }
    assert!(
        found,
        "capture must contain the selected native hook dialog"
    );
}

// Catches: quoted startup prose or a stale dialog above a composer raises Needs you.
fn startup_dialog_requires_native_controls_and_active_identity() {
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("codex-startup-3428.tcap"))
            .unwrap();
    let (rows, cols) = capture.geometry.unwrap();
    let mut vt = VtLogBuffer::new(rows, cols, 1000);
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            break;
        }
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            vt.process(&record.data);
        }
    }
    let screen = vt.screen_rows();
    assert!(read_startup_dialog(None, &screen).is_none());
    assert!(read_startup_dialog(Some("claude"), &screen).is_none());
    let footer = screen
        .iter()
        .rposition(|row| !row.trim().is_empty())
        .unwrap();
    assert!(read_startup_dialog(Some("codex"), &screen[..footer]).is_none());
    let mut stale = screen.clone();
    stale.push("a later terminal row".into());
    assert!(read_startup_dialog(Some("codex"), &stale).is_none());
    let unselected: Vec<_> = screen
        .into_iter()
        .map(|row| row.replace('›', " "))
        .collect();
    assert!(read_startup_dialog(Some("codex"), &unselected).is_none());
}

// Catches: the static first-run screen predates foreground discovery and never
// repaints, leaving a textless native wait (or an idle user session) forever.
fn startup_dialog_survives_late_identity() {
    let sid = "late-startup-identity";
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("codex-startup-3428.tcap"))
            .unwrap();
    let (state, silence) = chunk_trace_state(sid);
    let (rows, cols) = capture.geometry.unwrap();
    state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .resize(rows, cols);
    let mut cp = ChunkProcessor::new(None, None);
    let mut rx = state.event_bus.subscribe();
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escapes = EscapeAwareBuffer::new();
    for record in &capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            break;
        }
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            let data = escapes.push(utf8.push(&record.data));
            cp.process_chunk(&data, &silence, sid, &state);
        }
        while let Ok(event) = rx.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
    }
    // No additional bytes arrive between PID discovery and the typed notice.
    screen::apply_foreground_agent_observation(
        &state,
        sid,
        1,
        Some("codex".into()),
        false,
        false,
        "codex".into(),
    );
    let mut typed = false;
    while let Ok(event) = rx.try_recv() {
        if let crate::state::AppEvent::PtyParsed { parsed, .. } = &event {
            typed |= parsed["dialog_kind"] == "workspace_trust";
        }
        crate::state::tests_support::apply_replay_event(&state, &event);
    }
    assert!(
        typed,
        "foreground discovery must name the already visible trust dialog"
    );
    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert!(snapshot.awaiting_input);
    assert!(
        snapshot
            .question_text
            .unwrap()
            .contains("Trust this folder?")
    );
    // The first ready repaint must also clear a question recovered outside the
    // chunk processor; a private processor-only owner would strand this wait.
    for record in capture
        .records
        .iter()
        .skip_while(|record| record.direction != crate::pty_capture::CaptureDirection::Input)
    {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            let data = escapes.push(utf8.push(&record.data));
            cp.process_chunk(&data, &silence, sid, &state);
            while let Ok(event) = rx.try_recv() {
                crate::state::tests_support::apply_replay_event(&state, &event);
            }
        }
    }
    assert!(!state.session_state_with_shell(sid).unwrap().awaiting_input);
}

// Catches: the managed startup guard hides an unmatched added-directory
// confirmation when it was already painted before foreground discovery.
#[cfg(unix)]
fn managed_added_directory_survives_late_identity() {
    let sid = "managed-added-directory";
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("claude-startup-3428.tcap"))
            .unwrap();
    let (state, _) = chunk_trace_state(sid);
    let written = insert_recording_session(&state, sid);
    state.managed_first_run.insert(
        sid.into(),
        crate::state::ManagedFirstRun {
            answer_trust: true,
            ..Default::default()
        },
    );
    state
        .session_maps
        .session_parent
        .insert(sid.into(), "managed-startup-parent".into());
    state
        .agent_inbox
        .entry("managed-startup-parent".into())
        .or_default();
    let (rows, cols) = capture.geometry.unwrap();
    let mut found = false;
    {
        let grid = state.grid.vt_log_buffers.get(sid).unwrap();
        let mut grid = grid.lock();
        grid.resize(rows, cols);
        for record in capture.records {
            if record.direction == crate::pty_capture::CaptureDirection::Output {
                grid.process(&record.data);
                let rows = grid.screen_rows();
                if read_startup_dialog(Some("claude"), &rows)
                    .is_some_and(|dialog| dialog.kind == Some("additional_directory_trust"))
                {
                    found = true;
                    break;
                }
            }
        }
    }
    assert!(
        found,
        "recording must contain the native added-directory picker"
    );
    let mut rx = state.event_bus.subscribe();
    screen::apply_foreground_agent_observation(
        &state,
        sid,
        1,
        Some("claude".into()),
        false,
        false,
        "claude".into(),
    );
    while let Ok(event) = rx.try_recv() {
        crate::state::tests_support::apply_replay_event(&state, &event);
    }
    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert!(snapshot.awaiting_input);
    assert_eq!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .startup_dialog
            .as_ref()
            .map(|dialog| dialog.kind.as_str()),
        Some("additional_directory_trust")
    );
    assert!(
        written.lock().unwrap().is_empty(),
        "recognition must not answer the managed added-directory picker"
    );
    assert!(
        state
            .agent_inbox
            .get("managed-startup-parent")
            .unwrap()
            .iter()
            .any(|message| {
                serde_json::from_str::<serde_json::Value>(&message.content).is_ok_and(|notice| {
                    notice["state"] == "awaiting_input"
                        && notice["dialog_kind"] == "additional_directory_trust"
                })
            })
    );
    close_pty_core(&state, sid, false);
}

fn codex_startup_replay(sid: &str) -> (Arc<AppState>, Arc<Mutex<SilenceState>>, ChunkProcessor) {
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("codex-startup-3428.tcap"))
            .unwrap();
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "codex");
    state
        .session_maps
        .session_parent
        .insert(sid.into(), "selection-parent".into());
    state
        .agent_inbox
        .entry("selection-parent".into())
        .or_default();
    let (rows, cols) = capture.geometry.unwrap();
    state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .resize(rows, cols);
    let mut cp = ChunkProcessor::new(None, None);
    let mut rx = state.event_bus.subscribe();
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escapes = EscapeAwareBuffer::new();
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            break;
        }
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            let data = escapes.push(utf8.push(&record.data));
            cp.process_chunk(&data, &silence, sid, &state);
            while let Ok(event) = rx.try_recv() {
                crate::state::tests_support::apply_replay_event(&state, &event);
            }
        }
    }
    assert!(state.session_state_with_shell(sid).unwrap().awaiting_input);
    (state, silence, cp)
}

/// Derived variation of the native capture: only the selected answer changes.
fn codex_startup_second_choice(state: &AppState, sid: &str) -> String {
    let rows = state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .screen_rows();
    let mut rows: Vec<_> = rows
        .into_iter()
        .map(|row| {
            if row.contains("1. Trust and continue") {
                row.replace('›', " ")
            } else if let Some(column) = row.find("2. Back to Agent Command Center") {
                format!(
                    "{}› {}",
                    " ".repeat(column.saturating_sub(2)),
                    &row[column..]
                )
            } else {
                row
            }
        })
        .collect();
    while rows.last().is_some_and(|row| row.trim().is_empty()) {
        rows.pop();
    }
    format!("\x1b[2J\x1b[H{}", rows.join("\r\n"))
}

// A cursor/title-only chunk must not clear an open Folder access picker
// whose second selected option resembles the ordinary Codex composer row.
fn codex_startup_cursor_only_chunk_keeps_wait() {
    let sid = "startup-cursor-only";
    let (state, silence, mut cp) = codex_startup_replay(sid);
    let mut rx = state.event_bus.subscribe();
    let repaint = codex_startup_second_choice(&state, sid);
    cp.process_chunk(&repaint, &silence, sid, &state);
    while let Ok(event) = rx.try_recv() {
        crate::state::tests_support::apply_replay_event(&state, &event);
    }
    let rows = state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .screen_rows();
    assert!(
        rows.iter()
            .any(|row| row.trim() == "› 2. Back to Agent Command Center")
    );
    cp.process_chunk("\x1b[1;1H", &silence, sid, &state);
    while let Ok(event) = rx.try_recv() {
        if let crate::state::AppEvent::PtyParsed { parsed, .. } = &event {
            assert_ne!(parsed["type"], "protocol-question-cleared");
        }
        crate::state::tests_support::apply_replay_event(&state, &event);
    }
    assert!(state.session_state_with_shell(sid).unwrap().awaiting_input);
}

// Selection and wrapping update the text without mailing another wait;
// a later empty native report must retain the named dialog and its ownership.
fn startup_selection_repaint_sends_one_parent_notice() {
    let sid = "startup-selection-mail";
    let (state, silence, mut cp) = codex_startup_replay(sid);
    let mut rx = state.event_bus.subscribe();
    let repaint = codex_startup_second_choice(&state, sid);
    let rewrapped = repaint.replace(
        "permission settings. Folder settings",
        "permission settings.\r\nFolder settings",
    );
    assert_ne!(rewrapped, repaint, "recorded trust prose must be rewrapped");
    for data in [&repaint, &rewrapped] {
        cp.process_chunk(data, &silence, sid, &state);
        while let Ok(event) = rx.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
    }
    let before = state.session_state_with_shell(sid).unwrap().question_text;
    let turn_epoch = state
        .session_maps
        .session_states
        .get(sid)
        .unwrap()
        .turn_epoch;
    crate::state::tests_support::apply_replay_event(&state, &crate::state::AppEvent::PtyParsed {
        session_id: sid.into(),
        parsed: serde_json::json!({"type":"question","prompt_text":"","confident":true,"_turn_epoch":turn_epoch}).into(),
    });
    assert_eq!(
        state.session_state_with_shell(sid).unwrap().question_text,
        before
    );
    let count = state
        .agent_inbox
        .get("selection-parent")
        .unwrap()
        .iter()
        .filter(|message| {
            serde_json::from_str::<serde_json::Value>(&message.content).is_ok_and(|notice| {
                notice["state"] == "awaiting_input" && notice["dialog_kind"] == "workspace_trust"
            })
        })
        .count();
    assert_eq!(count, 1, "selection repaint must not ask the parent twice");
}

// Catches: the installed MCP bridge starts after a long startup confirmation,
// and its spaced argv path plus truncated comm name makes it count as work.
#[cfg(target_os = "macos")]
fn recorded_startup_helpers_do_not_keep_ready_agent_working() {
    let command = screen::process_tree_snapshot_command();
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        vec![
            std::ffi::OsStr::new("-ww"),
            std::ffi::OsStr::new("-axo"),
            std::ffi::OsStr::new("pid=,ppid=,etime=,ucomm=,args="),
        ]
    );
    let text = std::str::from_utf8(&agent_prompt_fixture(
        "claude-startup-helper-processes-3428.txt",
    ))
    .unwrap()
    .to_string();
    let processes = screen::parse_process_tree_snapshot(true, &text).unwrap();
    assert_eq!(processes.len(), 3);
    assert_eq!(
        screen::background_work_from_snapshot(63348, "claude", &processes),
        Some(false)
    );
    // A real late build must still count, even beside the same helpers.
    let with_build = format!("{text}90000 63348 00:01 cargo cargo build\n");
    let processes = screen::parse_process_tree_snapshot(true, &with_build).unwrap();
    assert_eq!(
        screen::background_work_from_snapshot(63348, "claude", &processes),
        Some(true)
    );
}

fn read_startup_dialog(agent: Option<&str>, screen: &[String]) -> Option<startup_dialog::Readout> {
    first_run_dialog_text(screen).filter(|dialog| dialog.startup(agent).is_some())
}
