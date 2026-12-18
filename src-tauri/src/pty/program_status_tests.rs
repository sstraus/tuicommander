// OSC 7501 Program Status reports take the OSC 7770 `state` arm (#3173-a96b).

/// The OSC 7501 reports of a recorded capture, in wire order.
fn recorded_program_status_reports(capture: &str) -> Vec<String> {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(capture)).unwrap();
    let mut reports = Vec::new();
    for record in capture
        .records
        .iter()
        .filter(|record| record.direction == crate::pty_capture::CaptureDirection::Output)
    {
        let text = String::from_utf8_lossy(&record.data);
        for (start, _) in text.match_indices("\x1b]7501;") {
            let end = text[start..].find("\x1b\\").expect("ST-terminated report") + 2;
            reports.push(text[start..start + end].to_string());
        }
    }
    reports
}

/// Catches: Codex reports dropped before agent state, `blocked` not raising a
/// confident wait, or `done` bypassing the Codex Stop hold that every
/// Protocol idle of a busy Codex turn passes (#3160-8006).
#[tokio::test]
async fn captured_codex_reports_drive_the_session_state() {
    let sid = "codex-program-status";
    let (state, mut processor) = claude_permission_state(sid);
    {
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.agent_type = Some("codex".into());
        session.hook_instrumented = false;
    }
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    // Recorded: idle, working, blocked (an enforced command approval).
    let approval = recorded_program_status_reports("codex-enforced-hook-idle-2075.tcap");
    assert_eq!(approval.len(), 3, "{approval:?}");
    processor.process_chunk(&approval[1], &silence, sid, &state);
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Relaxed),
        SHELL_BUSY
    );
    processor.process_chunk(&approval[2], &silence, sid, &state);
    assert!(await_session(&state, sid, |s| s.awaiting_input && s.question_confident).await);

    let done = recorded_program_status_reports("codex-0.169-stop-hook-continuation-3160.tcap")
        .into_iter()
        .find(|report| report.contains("state=done"))
        .expect("recorded done report");
    processor.process_chunk(&done, &silence, sid, &state);
    assert!(await_session(&state, sid, |s| !s.awaiting_input).await);
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Relaxed),
        SHELL_BUSY,
        "done is held as a stop"
    );
    assert!(silence.lock().codex_stop_requested_at.is_some());
}

/// Replays a capture recorded after TUIC answered the OSC 7501 query. Returns
/// the shell state each time it changes (a report inside a synchronized update
/// applies when the frame closes, which may be a later read), and whether the
/// first `blocked` report raised a confident wait that is gone at the end.
async fn replay_answered_capture(capture: &str, agent: &str) -> (Vec<u8>, bool) {
    let sid = format!("{agent}-program-status-replay");
    let (state, mut processor) = claude_permission_state(&sid);
    {
        let mut session = state.session_maps.session_states.get_mut(&sid).unwrap();
        session.agent_type = Some(agent.into());
        session.hook_instrumented = false;
    }
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(capture)).unwrap();
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    state
        .grid
        .vt_log_buffers
        .insert(sid.clone(), Mutex::new(VtLogBuffer::new(rows, cols, 1000)));
    let silence = state.session_maps.silence_states.get(&sid).unwrap().clone();
    let (mut changes, mut waited) = (Vec::<u8>::new(), false);
    for record in capture
        .records
        .iter()
        .filter(|record| record.direction == crate::pty_capture::CaptureDirection::Output)
    {
        let text = String::from_utf8_lossy(&record.data);
        processor.process_chunk(&text, &silence, &sid, &state);
        if !waited && text.contains("\x1b]7501;state=blocked") {
            waited =
                await_session(&state, &sid, |s| s.awaiting_input && s.question_confident).await;
        }
        let shell = state
            .session_maps
            .shell_states
            .get(&sid)
            .unwrap()
            .load(Ordering::Relaxed);
        if changes.last() != Some(&shell) {
            changes.push(shell);
        }
    }
    let wait_cleared = await_session(&state, &sid, |s| !s.awaiting_input).await;
    (changes, waited && wait_cleared)
}

/// Catches: answering the query turning on agy reports that leave a turn busy,
/// above all an Esc interrupt (agy reports idle for it), or a startup trust
/// picker (`blocked`) that its later idle report does not retract.
#[tokio::test]
async fn captured_agy_reports_after_the_answer_end_every_turn() {
    let (changes, wait) =
        replay_answered_capture("agy-1.5.10-osc7501-reports-3173.tcap", "agy").await;
    // Idle at the prompt, `agy` running; trust idle, working, done, working, idle (Esc).
    let (b, i) = (SHELL_BUSY, SHELL_IDLE);
    assert_eq!(changes, [i, b, i, b, i, b, i]);
    assert!(wait, "trust picker wait raised and cleared");
}

/// Catches: grok left busy after it quits mid-turn. Its only exit report is a
/// root `clear`, and the shell's OSC 133 prompt cannot close a turn a
/// `working` report holds.
#[tokio::test]
async fn captured_grok_reports_after_the_answer_end_on_done_or_clear() {
    let (changes, wait) =
        replay_answered_capture("grok-1.0.92-osc7501-reports-3173.tcap", "grok").await;
    // Idle at the prompt, `grok` running; trust idle, working, done, working, clear.
    let (b, i) = (SHELL_BUSY, SHELL_IDLE);
    assert_eq!(changes, [i, b, i, b, i, b, i]);
    assert!(wait, "trust picker wait raised and cleared");
}

/// Catches: a report taking a path beside the `state` arm and so skipping its
/// guards: a busy report must not retract a Claude hook permission wait.
#[tokio::test]
async fn a_working_report_cannot_retract_a_hook_permission_wait() {
    let sid = "claude-permission-program-status";
    let (state, mut processor) = claude_permission_state(sid);
    for event in &recorded_claude_permissions("accept")[..4] {
        feed_claude_permission(&state, &mut processor, sid, event);
    }
    assert!(await_session(&state, sid, |s| s.awaiting_input).await);
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    let working = recorded_program_status_reports("codex-enforced-hook-idle-2075.tcap")
        .into_iter()
        .find(|report| report.contains("state=working"))
        .expect("recorded working report");
    processor.process_chunk(&working, &silence, sid, &state);
    tokio::task::yield_now().await;
    assert!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .awaiting_input
    );
}

/// Catches: the root `working` report Claude writes after its Stop hook while
/// a background shell runs ("1 shell still running") reopening the turn. With
/// hooks owning the turn, screen and silence cannot close it again, so the
/// idle composer stays busy and refuses mail and submit (#3582-533d).
#[tokio::test]
async fn a_background_shell_report_after_stop_keeps_the_hooked_turn_closed() {
    let sid = "claude-background-shell";
    let (state, _) = claude_permission_state(sid);
    let mut processor =
        ChunkProcessor::new(None, Some("460f873c-5ee1-4c81-9f2e-90724df5c733".into()));
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-2.1.339-background-shell-after-stop-3582.tcap",
    ))
    .unwrap();
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    let shell = || {
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Relaxed)
    };
    let (mut changes, mut after_background_report) = (Vec::<u8>::new(), None);
    for record in capture
        .records
        .iter()
        .filter(|record| record.direction == crate::pty_capture::CaptureDirection::Output)
    {
        let text = String::from_utf8_lossy(&record.data);
        processor.process_chunk(&text, &silence, sid, &state);
        if text.contains("msg=MSBzaGVsbCBzdGlsbCBydW5uaW5n") {
            after_background_report = Some(shell());
        }
        if changes.last() != Some(&shell()) {
            changes.push(shell());
        }
    }
    let (b, i) = (SHELL_BUSY, SHELL_IDLE);
    assert_eq!(after_background_report, Some(i), "Stop closed the turn");
    // Idle, the probe turn, Stop, the task-notification turn.
    assert_eq!(changes, [i, b, i, b]);
}
