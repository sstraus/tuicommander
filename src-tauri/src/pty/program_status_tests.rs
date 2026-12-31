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

// Awaiting-signal fixtures for a lost connection (#3846-633b). Provenance:
// `fixtures/agent_prompts/claude-2.1.358-lost-connection-3846.md`.

/// Catches: the error report of a lost connection taken for a refused turn, which
/// drops the cause, refuses the parent's submit and cancels the automatic retry;
/// or a login failure let through, or a parked wake or a plugin keepalive typed while
/// the connection is down, or a retry budget that each failed turn resets.
#[cfg(unix)]
#[tokio::test]
async fn recorded_lost_connection_keeps_its_cause_and_accepts_a_submit() {
    use base64::Engine;
    let recorded: serde_json::Value = serde_json::from_str(include_str!(
        "../fixtures/agent_prompts/claude-2.1.358-lost-connection-3846.json"
    ))
    .unwrap();
    let piece = |name: &str| recorded[name].as_str().unwrap().to_owned();
    let lost = "API Error: Connection lost mid-response. The response above may be incomplete.";
    let login = "Invalid API key · Fix external API key";
    let login_report = format!(
        "\x1b]7501;state=error:app=claude-code:msg={}\x07",
        base64::engine::general_purpose::STANDARD.encode(login)
    );
    for (report, row, cause, rejection) in [
        (piece("report"), piece("error_row"), lost, None),
        (
            login_report,
            String::new(),
            login,
            Some(("agent_error", "empty")),
        ),
    ] {
        let sid = "claude-lost-connection";
        let (state, mut processor) = claude_permission_state(sid);
        let written = insert_recording_session(&state, sid);
        state
            .session_maps
            .session_parent
            .insert(sid.into(), "parent".into());
        state
            .grid
            .vt_log_buffers
            .insert(sid.into(), Mutex::new(VtLogBuffer::new(40, 80, 1000)));
        let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
        silence.lock().startup_settled = true;
        processor.process_chunk("\x1b]7770;state=prompt\x1b\\", &silence, sid, &state);
        // The recorded frames start from this cursor position.
        let working = format!("\x1b[34;3H{}", piece("last_working_frame"));
        processor.process_chunk(&working, &silence, sid, &state);
        processor.process_chunk(&report, &silence, sid, &state);

        let snapshot = state.session_state_with_shell(sid).unwrap();
        assert_eq!(snapshot.agent_state.as_deref(), Some("error"), "{cause}");
        assert_eq!(snapshot.last_error.as_deref(), Some(cause));
        let notices: Vec<serde_json::Value> = state
            .agent_inbox
            .get("parent")
            .map(|mail| {
                mail.iter()
                    .filter_map(|m| serde_json::from_str(&m.content).ok())
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            notices
                .iter()
                .any(|notice| notice["state"] == "error" && notice["error"] == cause),
            "the parent learns the cause: {notices:?}"
        );

        processor.process_chunk(&row, &silence, sid, &state);
        // The StopFailure hook of the same turn.
        processor.process_chunk("\x1b]7770;state=idle\x1b\\", &silence, sid, &state);
        silence.lock().confirm_idle();
        if rejection.is_none() {
            // The screen row, not the report, arms the automatic retry.
            assert!(
                await_session(&state, sid, |s| {
                    s.last_error
                        .as_deref()
                        .is_some_and(|error| error.ends_with("API Error: Connection lost"))
                })
                .await,
                "the recorded row is an API error"
            );
        }
        assert_eq!(
            deliver_notice_to_pty(&state, sid, PEER_MAIL_WAKE),
            PtyDelivery::Queued,
            "{cause}: an automated wake stays parked"
        );
        assert_eq!(
            agent_submission_rejection(&state, sid, false),
            rejection,
            "{cause}"
        );
        state.pending_injections.remove(sid);
        assert_eq!(
            send_agent_input_if_empty_blocking(&state, sid, "[noop]"),
            Ok(false),
            "{cause}: a plugin keepalive waits"
        );
        assert!(written.lock().unwrap().is_empty(), "{cause}");

        // An outage: each retried turn works, then reports the same error. The arming
        // stands for the error row that follows the report.
        let mut attempts = Vec::new();
        while let Some(armed) = crate::api_retry::arm_after_error(&state, sid, "server", true) {
            attempts.push(armed.attempt);
            assert!(attempts.len() <= 3, "{cause}: no retry limit: {attempts:?}");
            crate::api_retry::fire(&state, sid, armed.generation, 0);
            wait_for_injection_queue();
            processor.process_chunk("\x1b]7770;state=prompt\x1b\\", &silence, sid, &state);
            crate::api_retry::note_working(&state, sid);
            processor.process_chunk(&report, &silence, sid, &state);
        }
        assert_eq!(attempts, [1, 2, 3], "{cause}");
        assert_eq!(
            String::from_utf8_lossy(&written.lock().unwrap())
                .matches("continue")
                .count(),
            if rejection.is_none() { 3 } else { 0 },
            "{cause}: automatic retries typed"
        );
    }
}

/// Contract: a dialog that opens over a due API retry only delays it.
/// Catches: a retry that is lost when the dialog closes (3953), and a `continue` typed
/// after the agent went on with another turn.
#[cfg(unix)]
#[tokio::test]
async fn an_api_retry_outlives_a_dialog_but_not_a_new_turn() {
    use crate::api_retry::{Fired, arm_after_error, fire};
    use base64::Engine;
    let ego = |event: &str, turn: Option<&str>| {
        let frame = serde_json::json!({"version":1,"agent":"ego","session":"s1",
            "turn":turn,"event":event,"id":null,"data":{}});
        let frame = base64::engine::general_purpose::STANDARD.encode(frame.to_string());
        format!("\x1b]7770;agent-event={frame}\x07")
    };
    let ego_turn = ego("session_start", None) + &ego("turn_start", Some("t2"));
    let compaction =
        ego("session_start", None) + &ego("compaction_start", None) + &ego("compaction_end", None);
    for (case, agent, new_turn, lines) in [
        ("dismissed", "claude", None, 1),
        (
            "next prompt",
            "claude",
            Some("\x1b]7770;state=prompt\x1b\\"),
            0,
        ),
        ("next ego turn", "ego", Some(ego_turn.as_str()), 0),
        ("ego compaction", "ego", Some(compaction.as_str()), 1),
    ] {
        let sid = "retry-dialog";
        let (state, mut processor) = claude_permission_state(sid);
        let written = insert_recording_session(&state, sid);
        set_test_agent(&state, sid, agent);
        let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
        silence.lock().startup_settled = true;
        silence.lock().confirm_idle();
        let dialog = |open: bool| {
            let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
            session.question_confident = open;
            session.awaiting_input = open;
        };
        let armed = arm_after_error(&state, sid, "server", true).unwrap();
        dialog(true);
        for recheck in 0..2 {
            assert_eq!(
                fire(&state, sid, armed.generation, recheck),
                Fired::Recheck,
                "{case}"
            );
        }
        assert!(
            written.lock().unwrap().is_empty(),
            "{case}: typed into the dialog"
        );
        dialog(false);
        if let Some(frames) = new_turn {
            processor.process_chunk(frames, &silence, sid, &state);
            state
                .session_maps
                .shell_states
                .get(sid)
                .unwrap()
                .store(SHELL_IDLE, Ordering::Release);
            silence.lock().confirm_idle();
        }
        assert_eq!(
            fire(&state, sid, armed.generation, 2),
            Fired::Done,
            "{case}"
        );
        assert_eq!(
            String::from_utf8_lossy(&written.lock().unwrap())
                .matches("continue")
                .count(),
            lines,
            "{case}"
        );
    }
}

/// Contract: mail that arrives after a turn ended on a network or server error is
/// offered again, at a growing interval, until a turn ends without an error.
/// Catches: an unattended coordinator that stands still after a short outage
/// (2026-12-29, 88 minutes), a child of ego in the same state, a wake typed into a
/// draft, a loop on a turn that the provider refuses, and a wake after the recovery.
#[cfg(unix)]
#[tokio::test]
async fn waiting_mail_reaches_an_agent_after_an_outage() {
    use base64::Engine;
    let encode = |text: &str| base64::engine::general_purpose::STANDARD.encode(text);
    let claude = |message: &str| {
        format!(
            "\x1b]7770;state=prompt\x1b\\\x1b]7501;state=error:app=claude-code:msg={}\x07",
            encode(message)
        )
    };
    // The frames of ego 0.5.10, `run/native_events.rs`.
    let ego = |reason: &str| {
        let frame = |event: &str, turn: Option<&str>, data: serde_json::Value| {
            let frame = serde_json::json!({"version":1,"agent":"ego","session":"s1",
                "turn":turn,"event":event,"id":null,"data":data});
            format!("\x1b]7770;agent-event={}\x07", encode(&frame.to_string()))
        };
        let none = serde_json::json!({});
        frame("session_start", None, none.clone())
            + &frame("turn_start", Some("t1"), none)
            + &frame(
                "turn_end",
                Some("t1"),
                serde_json::json!({"outcome":"failed","reason":reason}),
            )
    };
    // The text of the coordinator session, from its transcript.
    let dns =
        claude("API Error: Can't reach the API server — check your internet or DNS (ENOTFOUND)");
    let hooks: serde_json::Value = serde_json::from_str(include_str!(
        "../fixtures/claude_hooks_3780/login-refused.json"
    ))
    .unwrap();
    for (case, agent, failed_turn, hook_error, draft, wakes) in [
        ("root, no DNS", "claude", dns.clone(), None, false, 1),
        (
            "new text",
            "claude",
            claude("API Error: Odd"),
            Some("server_error"),
            false,
            1,
        ),
        (
            "child, provider down",
            "ego",
            ego("Provider"),
            None,
            false,
            1,
        ),
        ("draft", "claude", dns, None, true, 0),
        (
            "login",
            "claude",
            claude("Invalid API key"),
            Some("authentication_failed"),
            false,
            0,
        ),
        ("refused request", "ego", ego("Usage"), None, false, 0),
    ] {
        let sid = "outage";
        let (state, mut processor) = claude_permission_state(sid);
        let written = insert_recording_session(&state, sid);
        set_test_agent(&state, sid, agent);
        if agent == "ego" {
            // It reported its result before the provider failed.
            state
                .session_maps
                .session_parent
                .insert(sid.into(), "parent".into());
            let mut obligation = crate::agent_health::Obligation::open("task");
            obligation.status = crate::agent_health::Owed::Reported;
            state.child_obligations.insert(sid.into(), obligation);
        } else {
            state.orchestrator_peers.insert(sid.into());
        }
        let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
        silence.lock().startup_settled = true;
        let mut fail_a_turn = || {
            if hook_error.is_some() {
                feed_claude_permission(&state, &mut processor, sid, &hooks["expired"][0]);
            }
            processor.process_chunk(&failed_turn, &silence, sid, &state);
            if let Some(error) = hook_error {
                let mut failure = hooks["expired"][1].clone();
                failure["error"] = error.into();
                feed_claude_permission(&state, &mut processor, sid, &failure);
            }
            silence.lock().confirm_idle();
        };
        let typed = || {
            wait_for_injection_queue();
            String::from_utf8_lossy(&written.lock().unwrap())
                .matches(PEER_MAIL_WAKE)
                .count()
        };
        let sweep = |now| crate::agent_health::report_stops(&state, now, &mut || Some(vec![]));

        fail_a_turn();
        assert_eq!(
            state
                .session_state_with_shell(sid)
                .unwrap()
                .agent_state
                .as_deref(),
            Some("error"),
            "{case}"
        );
        if draft {
            let mut buffer = crate::input_line_buffer::InputLineBuffer::new();
            buffer.feed("please check");
            state
                .session_maps
                .input_buffers
                .insert(sid.into(), Mutex::new(buffer));
        }
        state.push_agent_inbox(
            sid,
            crate::state::AgentMessage {
                id: "result".into(),
                from_tuic_session: "worker".into(),
                from_name: "worker".into(),
                content: "RESULT".into(),
                timestamp: 1,
                report: None,
                delivered_via_channel: false,
            },
        );
        if agent == "ego" {
            deliver_notice_to_pty(&state, sid, PEER_MAIL_WAKE);
        } else {
            route_registered_orchestrator_mail(&state, sid, "result", 1);
        }
        sweep(0);
        sweep(59_999);
        assert_eq!(typed(), 0, "{case}: no wake in the first minute");
        sweep(60_000);
        assert_eq!(typed(), wakes, "{case}: the first wake");
        if wakes == 0 {
            sweep(36_000_000);
            assert_eq!(typed(), 0, "{case}: never typed");
            continue;
        }

        // The Enter stays in the composer: no turn starts, and the wake is due again.
        silence.lock().screen_ready_pending_since =
            Some(std::time::Instant::now() - AGENT_READY_CONFIRM);
        assert!(
            try_timer_idle_transition(
                &state,
                &silence,
                sid,
                AgentScreenActivity::Ready,
                Some(agent),
                None,
            )
            .transitioned,
            "{case}: the composer is free again"
        );
        sweep(100_000);
        sweep(219_999);
        assert_eq!(typed(), 1, "{case}: the second wait is longer");
        sweep(220_000);
        assert_eq!(typed(), 2, "{case}: the second wake");

        // The outage goes on: the new turn fails too.
        fail_a_turn();
        sweep(300_000);
        sweep(599_999);
        assert_eq!(typed(), 2, "{case}: the third wait is longer");
        sweep(600_000);
        assert_eq!(typed(), 3, "{case}: the third wake");

        // The network is back: the agent reads its mail and ends its turn.
        processor.process_chunk("\x1b]7770;state=prompt\x1b\\", &silence, sid, &state);
        assert_eq!(
            state.read_agent_inbox(sid, 0, 50, true).0.len(),
            1,
            "{case}"
        );
        processor.process_chunk("\x1b]7770;state=idle\x1b\\", &silence, sid, &state);
        silence.lock().confirm_idle();
        sweep(36_000_000);
        assert_eq!(typed(), 3, "{case}: a recovered agent gets no more wakes");
    }
}
