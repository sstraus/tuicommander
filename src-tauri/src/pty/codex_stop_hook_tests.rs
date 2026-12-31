// A Codex Stop hook idle is a stop request, confirmed from the screen (#3160-8006).

/// Parent `state_change` mails of `parent` that report the child stopped.
fn parent_stop_mails(state: &AppState, parent: &str) -> usize {
    state.agent_inbox.get(parent).map_or(0, |inbox| {
        inbox
            .iter()
            .filter(|message| {
                serde_json::from_str::<serde_json::Value>(&message.content).is_ok_and(|content| {
                    content["type"] == "state_change"
                        && matches!(content["state"].as_str(), Some("idle" | "completed"))
                })
            })
            .count()
    })
}

fn managed_codex_child(state: &AppState, sid: &str, parent: &str) {
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_type = Some("codex".into());
    state
        .session_maps
        .session_parent
        .insert(sid.to_string(), parent.to_string());
    state.agent_inbox.entry(parent.to_string()).or_default();
}

/// Let the silence timer confirm a held Codex stop on a settled screen, as it
/// does after [`AGENT_READY_CONFIRM`]. For tests whose subject is not the hold.
fn settle_codex_stop(state: &AppState, sid: &str) {
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    if silence.lock().codex_stop_requested_at.is_none() {
        return;
    }
    backdate_stop_request(&silence);
    assert!(confirm_codex_stop(
        state,
        &silence,
        sid,
        AgentScreenActivity::Ready
    ));
}

fn backdate_stop_request(silence: &Arc<Mutex<SilenceState>>) {
    let mut silence = silence.lock();
    let requested = silence
        .codex_stop_requested_at
        .expect("a held stop request");
    silence.codex_stop_requested_at = Some(requested - AGENT_READY_CONFIRM);
}

/// Catches: a Stop hook idle that sticks while the Codex turn continues, which
/// mails the parent a false idle (it merged and closed a working child) and lets
/// `report_stops` type a reprompt into it. Replays a real Codex 0.169.0 capture
/// whose project Stop hook blocks once and continues the turn.
#[test]
fn codex_stop_hook_followed_by_continuation_returns_to_working() {
    let sid = "codex-stop-continuation-3160";
    let parent = "codex-stop-parent-3160";
    let (state, silence) = chunk_trace_state(sid);
    managed_codex_child(&state, sid, parent);
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "codex-0.169-stop-hook-continuation-3160.tcap",
    ))
    .unwrap();
    let mut processor = ChunkProcessor::new(None, None);
    let mut turn_started = false;
    let mut running_hooks_rows = 0;
    for record in capture
        .records
        .iter()
        .filter(|record| record.direction == crate::pty_capture::CaptureDirection::Output)
    {
        processor.process_chunk(
            &String::from_utf8_lossy(&record.data),
            &silence,
            sid,
            &state,
        );
        turn_started |= silence.lock().native_state == NativeActivity::Busy;
        if !turn_started {
            continue;
        }
        let snapshot = state.session_state_with_shell(sid).unwrap();
        let running_hooks = state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .screen_rows()
            .iter()
            .any(|row| row.contains("Running hooks"));
        running_hooks_rows += usize::from(running_hooks);
        assert_eq!(
            snapshot.agent_state.as_deref(),
            Some("working"),
            "at {} us the Stop phase must not read as a finished turn",
            record.elapsed_us
        );
        assert_eq!(
            parent_stop_mails(&state, parent),
            0,
            "at {} us the parent must not hear of a stop",
            record.elapsed_us
        );
    }
    assert!(turn_started, "the capture carries the Codex busy frame");
    assert!(
        running_hooks_rows > 0,
        "the capture shows the Stop phase footer"
    );

    // The capture ends on the settled composer: one quiet window confirms it.
    let screen = silence.lock().cached_screen_activity;
    assert_ne!(screen, AgentScreenActivity::Working);
    assert!(!confirm_codex_stop(&state, &silence, sid, screen));
    backdate_stop_request(&silence);
    assert!(confirm_codex_stop(&state, &silence, sid, screen));
    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert!(matches!(
        snapshot.agent_state.as_deref(),
        Some("idle" | "completed")
    ));
    assert_eq!(parent_stop_mails(&state, parent), 1);
}

/// Catches: the second identical Stop idle (it arrives while another Stop hook
/// still runs) ending the turn, or a confirmed stop mailing the parent twice.
#[test]
fn codex_double_stop_frame_confirms_one_idle_after_the_stop_phase() {
    let sid = "codex-double-stop-3160";
    let parent = "codex-double-stop-parent-3160";
    let (state, silence) = chunk_trace_state(sid);
    managed_codex_child(&state, sid, parent);
    let mut processor = ChunkProcessor::new(None, None);
    let mut frame = |payload: &str| {
        processor.process_chunk(
            &format!("\x1b]7770;state={payload}\x1b\\"),
            &silence,
            sid,
            &state,
        );
    };
    let shell = || {
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Acquire)
    };

    frame("busy");
    frame("idle");
    // The Stop phase footer restarts the window, however old the request is.
    backdate_stop_request(&silence);
    assert!(!confirm_codex_stop(
        &state,
        &silence,
        sid,
        AgentScreenActivity::Working
    ));
    frame("idle");
    assert_eq!(shell(), SHELL_BUSY);
    assert_eq!(silence.lock().native_state, NativeActivity::Busy);
    assert!(!confirm_codex_stop(
        &state,
        &silence,
        sid,
        AgentScreenActivity::Ready
    ));
    assert_eq!(parent_stop_mails(&state, parent), 0);

    backdate_stop_request(&silence);
    assert!(confirm_codex_stop(
        &state,
        &silence,
        sid,
        AgentScreenActivity::Ready
    ));
    assert_eq!(shell(), SHELL_IDLE);
    assert_eq!(silence.lock().native_state, NativeActivity::Idle);
    assert_eq!(parent_stop_mails(&state, parent), 1);
    assert!(!confirm_codex_stop(
        &state,
        &silence,
        sid,
        AgentScreenActivity::Ready
    ));

    // A new turn's busy frame drops a stale request before it can confirm.
    frame("busy");
    frame("idle");
    frame("busy");
    assert!(silence.lock().codex_stop_requested_at.is_none());
    assert_eq!(shell(), SHELL_BUSY);
}

// Catches: the timer confirming an old Ready screen after a new Working screen
// arrived on the PTY reader lane, causing a false parent stop notification.
#[test]
fn codex_stop_does_not_confirm_stale_ready_after_working_screen() {
    let sid = "codex-stale-ready-stop";
    let parent = "codex-stale-ready-parent";
    let (state, silence) = chunk_trace_state(sid);
    managed_codex_child(&state, sid, parent);
    let mut processor = ChunkProcessor::new(None, None);
    for payload in ["busy", "idle"] {
        processor.process_chunk(
            &format!("\x1b]7770;state={payload}\x1b\\"),
            &silence,
            sid,
            &state,
        );
    }
    backdate_stop_request(&silence);
    let timer_screen = AgentScreenActivity::Ready;
    // The reader updates the screen after the timer read its cached verdict.
    silence.lock().cached_screen_activity = AgentScreenActivity::Working;
    assert!(!confirm_codex_stop(&state, &silence, sid, timer_screen));
    assert_eq!(parent_stop_mails(&state, parent), 0);
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("working")
    );
}

/// Catches: a Stop idle held before an approval opens, then confirmed by the
/// timer while the approval is unanswered. That cleared the wait 1.9 s after it
/// was raised and mailed the parent a false stop. The incident capture carries
/// the `state=idle` frame 1.5 s before the dialog; the busy frame of the same
/// turn precedes the retained interval.
#[tokio::test]
async fn codex_held_stop_keeps_an_unanswered_mcp_approval_waiting() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().to_path_buf());
    let sid = "codex-held-stop-approval";
    let parent = "codex-held-stop-approval-parent";
    let (state, silence) = chunk_trace_state(sid);
    managed_codex_child(&state, sid, parent);
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "codex-0.180.0-mcp-incident-3723.tcap",
    ))
    .unwrap();
    let (rows, cols) = capture.geometry.unwrap();
    state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .resize(rows, cols);
    let mut rx = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escapes = EscapeAwareBuffer::new();
    let mut apply_events = || {
        while let Ok(event) = rx.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
    };

    processor.process_chunk("\x1b]7770;state=busy\x1b\\", &silence, sid, &state);
    apply_events();
    let mut stop_was_held = false;
    for record in capture
        .records
        .iter()
        .filter(|record| record.direction == crate::pty_capture::CaptureDirection::Output)
    {
        let data = escapes.push(utf8.push(&record.data));
        processor.process_chunk(&data, &silence, sid, &state);
        apply_events();
        stop_was_held |= silence.lock().codex_stop_requested_at.is_some();
    }
    assert!(stop_was_held, "the capture carries the Stop idle");
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("awaiting_input"),
        "the approval is open before the timer runs"
    );

    // The next timer tick after the quiet window, with the dialog still open.
    if silence.lock().codex_stop_requested_at.is_some() {
        backdate_stop_request(&silence);
    }
    let screen = silence.lock().cached_screen_activity;
    assert_ne!(screen, AgentScreenActivity::Working);
    confirm_codex_stop(&state, &silence, sid, screen);
    apply_events();

    let session = state.session_state_with_shell(sid).unwrap();
    assert_eq!(session.agent_state.as_deref(), Some("awaiting_input"));
    assert_eq!(
        session
            .choice_prompt
            .expect("the approval keeps its controls")
            .title,
        "Allow the tuicommander MCP server to run tool \"story\"?"
    );
    assert_eq!(parent_stop_mails(&state, parent), 0);
}
