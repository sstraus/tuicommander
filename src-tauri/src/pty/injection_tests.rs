/// An agent session that reached busy the way production does: a confirmed-idle session
/// takes the explicit hook busy transition, so the busy evidence exists. Seeding the busy
/// `AtomicU8` by hand would leave the delivery decisions asserting on a state nothing derived.
fn busy_agent_session(state: &crate::state::AppState, sid: &str) {
    agent_session(state, sid, SHELL_IDLE);
    transition_explicit_shell_state(state, sid, SHELL_BUSY, "busy", true);
}

#[cfg(unix)]
#[test]
fn prefill_agent_input_refuses_unknown_and_plain_shell_sessions() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    assert!(prefill_agent_input(&state, "missing", "text").is_err());
    let bytes = insert_recording_session(&state, "shell-prefill");
    assert!(prefill_agent_input(&state, "shell-prefill", "text").is_err());
    assert!(bytes.lock().unwrap().is_empty());
}

/// Catches: a session that is not a PTY tab (the AI Chat ego over ACP has none)
/// matching the ego agent type through submit.
#[test]
fn test_submit_to_acp_hosted_ego_session_is_not_matched() {
    let state = crate::state::tests_support::make_test_app_state();
    assert_eq!(
        agent_submission_rejection(&state, "acp-ego-session", false),
        Some(("session_not_found", "unknown"))
    );
}

/// A mail wake can submit into Claude's detailed transcript view, where the
/// composer is hidden and the screen adapter returns Unknown. No later hook
/// busy or output means the submitted turn never started.
#[cfg(unix)]
#[test]
fn stale_busy_mail_wake_in_claude_transcript_returns_to_idle() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "stale-busy-transcript";
    let written = insert_recording_session(&state, sid);
    agent_session(&state, sid, SHELL_BUSY);
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    assert_eq!(
        deliver_notice_to_pty(&state, sid, PEER_MAIL_WAKE),
        PtyDelivery::Typed
    );
    assert!(
        written
            .lock()
            .unwrap()
            .windows(PEER_MAIL_WAKE.len())
            .any(|part| part == PEER_MAIL_WAKE.as_bytes())
    );
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    assert_eq!(
        detect_claude_screen_activity(&["Showing detailed transcript · ctrl+o to toggle".into()]),
        AgentScreenActivity::Unknown
    );
    {
        let mut sl = silence.lock();
        sl.evidence.busy.as_mut().unwrap().at = std::time::Instant::now() - PROTOCOL_STALE_TIMEOUT;
        sl.last_output_at = std::time::Instant::now() - PROTOCOL_STALE_TIMEOUT;
    }
    state.session_maps.last_output_ms.insert(
        sid.to_string(),
        std::sync::atomic::AtomicU64::new(
            now_epoch_ms() - PROTOCOL_STALE_TIMEOUT.as_millis() as u64,
        ),
    );
    let epoch = state
        .session_maps
        .session_states
        .get(sid)
        .unwrap()
        .turn_epoch;
    assert!(
        try_timer_idle_transition(
            &state,
            &silence,
            sid,
            AgentScreenActivity::Unknown,
            Some("claude"),
            Some(epoch)
        )
        .transitioned
    );
    let visible = state.session_state_with_shell(sid).unwrap();
    assert_eq!(visible.shell_state.as_deref(), Some("idle"));
    assert_eq!(visible.agent_state.as_deref(), Some("idle"));
}

#[test]
fn stale_busy_fresh_mail_wake_in_transcript_remains_working() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "stale-busy-fresh";
    agent_session(&state, sid, SHELL_BUSY);
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    let claim = claim_idle_for_injection(&state, sid).unwrap();
    commit_injection_claim(&state, sid, claim);
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    assert!(
        !try_timer_idle_transition(
            &state,
            &silence,
            sid,
            AgentScreenActivity::Unknown,
            Some("claude"),
            Some(1)
        )
        .transitioned
    );
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("working")
    );
}

#[test]
fn stale_busy_recent_output_keeps_claude_working_without_a_visible_composer() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "stale-busy-output";
    agent_session(&state, sid, SHELL_BUSY);
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    let claim = claim_idle_for_injection(&state, sid).unwrap();
    commit_injection_claim(&state, sid, claim);
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    silence.lock().evidence.busy.as_mut().unwrap().at =
        std::time::Instant::now() - PROTOCOL_STALE_TIMEOUT;
    assert!(
        !try_timer_idle_transition(
            &state,
            &silence,
            sid,
            AgentScreenActivity::Unknown,
            Some("claude"),
            Some(1)
        )
        .transitioned
    );
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("working")
    );
}

#[test]
fn stale_busy_new_hook_busy_in_transcript_keeps_working() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "stale-busy-hook";
    busy_agent_session(&state, sid);
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    let claim = claim_idle_for_injection(&state, sid).unwrap();
    commit_injection_claim(&state, sid, claim);
    transition_explicit_shell_state(&state, sid, SHELL_BUSY, "busy", true);
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    {
        let mut sl = silence.lock();
        sl.evidence.busy.as_mut().unwrap().at = std::time::Instant::now() - PROTOCOL_STALE_TIMEOUT;
        sl.last_output_at = std::time::Instant::now() - PROTOCOL_STALE_TIMEOUT;
    }
    state.session_maps.last_output_ms.insert(
        sid.to_string(),
        std::sync::atomic::AtomicU64::new(
            now_epoch_ms() - PROTOCOL_STALE_TIMEOUT.as_millis() as u64,
        ),
    );
    assert!(
        !try_timer_idle_transition(
            &state,
            &silence,
            sid,
            AgentScreenActivity::Unknown,
            Some("claude"),
            Some(1)
        )
        .transitioned
    );
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("working")
    );
}

#[test]
fn stale_busy_uncertain_mail_write_does_not_hide_possible_work() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "stale-busy-uncertain";
    agent_session(&state, sid, SHELL_BUSY);
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    let claim = claim_idle_for_injection(&state, sid).unwrap();
    commit_injection_claim(&state, sid, claim);
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    {
        let mut sl = silence.lock();
        sl.injection_delivery_uncertain = true;
        sl.evidence.busy.as_mut().unwrap().at = std::time::Instant::now() - PROTOCOL_STALE_TIMEOUT;
        sl.last_output_at = std::time::Instant::now() - PROTOCOL_STALE_TIMEOUT;
    }
    assert!(
        !try_timer_idle_transition(
            &state,
            &silence,
            sid,
            AgentScreenActivity::Unknown,
            Some("claude"),
            Some(1)
        )
        .transitioned
    );
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("working")
    );
}

#[test]
fn stale_busy_injection_claim_and_rollback_each_leave_one_transition_trace() {
    #[derive(Clone)]
    struct LogSink(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for LogSink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogSink {
        type Writer = LogSink;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    let state = crate::state::tests_support::make_test_app_state();
    let sid = "stale-busy-trace";
    agent_session(&state, sid, SHELL_IDLE);
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .with_writer(LogSink(log.clone()))
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let claim = claim_idle_for_injection(&state, sid).unwrap();
        assert!(rollback_injection_claim(&state, sid, claim));
    });
    let log = String::from_utf8(log.lock().unwrap().clone()).unwrap();
    assert_eq!(log.matches("Shell state → busy").count(), 1, "{log}");
    assert_eq!(log.matches("Shell state → idle").count(), 1, "{log}");
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .shell_state
            .as_deref(),
        Some("idle")
    );
}

#[derive(Clone, Copy)]
enum SanitizedTraceStep {
    Submit,
    RealActivity,
    WorkingScreen,
    ReadyScreen,
    UnknownScreen,
}

#[test]
fn background_snapshot_ready_waits_for_newer_generation_and_repairs_working() {
    let state = crate::state::tests_support::make_test_app_state();
    let child_id = "background-ready-generation";
    let parent_id = "background-ready-parent";
    agent_session(&state, child_id, SHELL_BUSY);
    state
        .session_maps
        .session_states
        .get_mut(child_id)
        .unwrap()
        .agent_type = Some("codex".into());
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state
        .process_snapshot_cache
        .store(Some(vec![process(10, 1, "codex", "codex")]));
    state
        .session_maps
        .silence_states
        .get(child_id)
        .unwrap()
        .lock()
        .screen_ready_pending_since = Some(std::time::Instant::now() - AGENT_READY_CONFIRM);

    let first_ready = try_timer_idle_transition(
        &state,
        &state
            .session_maps
            .silence_states
            .get(child_id)
            .unwrap()
            .clone(),
        child_id,
        AgentScreenActivity::Ready,
        Some("codex"),
        Some(0),
    );
    assert!(!first_ready.transitioned);
    assert!(state.agent_inbox.get(parent_id).unwrap().is_empty());

    state.process_snapshot_cache.store(Some(vec![
        process(10, 1, "codex", "codex"),
        process(11, 10, "cargo", "cargo test --locked"),
    ]));
    assert!(refresh_background_work_from_cached_snapshot(
        &state,
        child_id,
        10,
        "codex",
        0,
        state.process_snapshot_cache.load(),
    ));
    let snapshot = state.session_state_with_shell(child_id).unwrap();
    assert_eq!(snapshot.agent_state.as_deref(), Some("working"));
    assert!(snapshot.background_work);
    assert!(state.agent_inbox.get(parent_id).unwrap().is_empty());

    let reconciled_ready = try_timer_idle_transition(
        &state,
        &state
            .session_maps
            .silence_states
            .get(child_id)
            .unwrap()
            .clone(),
        child_id,
        AgentScreenActivity::Ready,
        Some("codex"),
        Some(0),
    );
    assert!(reconciled_ready.transitioned);
    assert!(state.agent_inbox.get(parent_id).unwrap().is_empty());

    state
        .process_snapshot_cache
        .store(Some(vec![process(10, 1, "codex", "codex")]));
    assert!(refresh_background_work_from_cached_snapshot(
        &state,
        child_id,
        10,
        "codex",
        0,
        state.process_snapshot_cache.load(),
    ));
    let inbox = state.agent_inbox.get(parent_id).unwrap();
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(content["state"], "idle");
}

#[test]
fn background_snapshot_child_absent_releases_declared_completion() {
    let state = crate::state::tests_support::make_test_app_state();
    let child_id = "background-ready-completed";
    let parent_id = "background-ready-completed-parent";
    agent_session(&state, child_id, SHELL_BUSY);
    state
        .session_maps
        .session_states
        .get_mut(child_id)
        .unwrap()
        .agent_type = Some("codex".into());
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state
        .session_maps
        .silence_states
        .get(child_id)
        .unwrap()
        .lock()
        .mark_suggest_candidate(vec!["Review result".to_string()], 0);
    state
        .process_snapshot_cache
        .store(Some(vec![process(10, 1, "codex", "codex")]));
    state
        .session_maps
        .silence_states
        .get(child_id)
        .unwrap()
        .lock()
        .screen_ready_pending_since = Some(std::time::Instant::now() - AGENT_READY_CONFIRM);

    assert!(
        !try_timer_idle_transition(
            &state,
            &state
                .session_maps
                .silence_states
                .get(child_id)
                .unwrap()
                .clone(),
            child_id,
            AgentScreenActivity::Ready,
            Some("codex"),
            Some(0),
        )
        .transitioned
    );
    assert!(state.agent_inbox.get(parent_id).unwrap().is_empty());

    state
        .process_snapshot_cache
        .store(Some(vec![process(10, 1, "codex", "codex")]));
    assert!(refresh_background_work_from_cached_snapshot(
        &state,
        child_id,
        10,
        "codex",
        0,
        state.process_snapshot_cache.load(),
    ));
    assert!(
        try_timer_idle_transition(
            &state,
            &state
                .session_maps
                .silence_states
                .get(child_id)
                .unwrap()
                .clone(),
            child_id,
            AgentScreenActivity::Ready,
            Some("codex"),
            Some(0),
        )
        .transitioned
    );
    assert!(state.agent_inbox.get(parent_id).unwrap().is_empty());
    let silence = state
        .session_maps
        .silence_states
        .get(child_id)
        .unwrap()
        .clone();
    assert!(emit_pending_suggest_if_idle(&state, &silence, child_id));
    let inbox = state.agent_inbox.get(parent_id).unwrap();
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(content["state"], "completed");
}

#[cfg(target_os = "macos")]
#[test]
fn claude_timed_caffeinate_does_not_delay_declared_completion() {
    let state = crate::state::tests_support::make_test_app_state();
    let child_id = "background-claude-caffeinate-completed";
    let parent_id = "background-claude-caffeinate-completed-parent";
    agent_session(&state, child_id, SHELL_BUSY);
    state
        .session_maps
        .session_states
        .get_mut(child_id)
        .unwrap()
        .agent_type = Some("claude".into());
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state
        .session_maps
        .silence_states
        .get(child_id)
        .unwrap()
        .lock()
        .mark_suggest_candidate(vec!["Review result".to_string()], 0);
    state
        .process_snapshot_cache
        .store(Some(vec![process(10, 1, "claude", "claude")]));

    transition_explicit_shell_state_with_hook(&state, child_id, SHELL_IDLE, "idle", true, || {});
    assert!(state.agent_inbox.get(parent_id).unwrap().is_empty());

    state.process_snapshot_cache.store(Some(vec![
        process(10, 1, "claude", "claude"),
        process(11, 10, "mdkb", "mdkb mcp"),
        process(12, 10, "tuic-bridge", "tuic-bridge"),
        process(13, 10, "caffeinate", "caffeinate -i -t 300"),
    ]));
    assert!(refresh_background_work_from_cached_snapshot(
        &state,
        child_id,
        10,
        "claude",
        0,
        state.process_snapshot_cache.load(),
    ));

    let resolved = state.session_state_with_shell(child_id).unwrap();
    assert_eq!(resolved.shell_state.as_deref(), Some("idle"));
    assert_eq!(resolved.agent_state.as_deref(), Some("completed"));
    assert!(!resolved.background_work);
    let inbox = state.agent_inbox.get(parent_id).unwrap();
    assert_eq!(inbox.len(), 1);
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(content["state"], "completed");
}

#[test]
fn explicit_agent_idle_child_absent_restores_api_state_and_notifies_once() {
    for (session_id, declare_completion, expected_state) in [
        ("background-explicit-idle", false, "idle"),
        ("background-explicit-completed", true, "completed"),
    ] {
        let state = crate::state::tests_support::make_test_app_state();
        let parent_id = format!("{session_id}-parent");
        agent_session(&state, session_id, SHELL_BUSY);
        state
            .session_maps
            .session_states
            .get_mut(session_id)
            .unwrap()
            .agent_type = Some("codex".into());
        state
            .session_maps
            .session_parent
            .insert(session_id.to_string(), parent_id.clone());
        state.agent_inbox.entry(parent_id.clone()).or_default();
        if declare_completion {
            state
                .session_maps
                .silence_states
                .get(session_id)
                .unwrap()
                .lock()
                .mark_suggest_candidate(vec!["Review result".to_string()], 0);
        }
        state
            .process_snapshot_cache
            .store(Some(vec![process(10, 1, "codex", "codex")]));

        transition_explicit_shell_state_with_hook(
            &state,
            session_id,
            SHELL_IDLE,
            "idle",
            true,
            || {},
        );
        assert!(state.agent_inbox.get(&parent_id).unwrap().is_empty());
        let pending = state.session_state_with_shell(session_id).unwrap();
        assert_eq!(pending.shell_state.as_deref(), Some("idle"));
        assert_eq!(pending.agent_state.as_deref(), Some("working"));
        assert!(pending.has_pending_background_probe());

        state
            .process_snapshot_cache
            .store(Some(vec![process(10, 1, "codex", "codex")]));
        assert!(refresh_background_work_from_cached_snapshot(
            &state,
            session_id,
            10,
            "codex",
            0,
            state.process_snapshot_cache.load(),
        ));
        let resolved = state.session_state_with_shell(session_id).unwrap();
        assert_eq!(resolved.agent_state.as_deref(), Some(expected_state));
        assert!(!resolved.has_pending_background_probe());
        let inbox = state.agent_inbox.get(&parent_id).unwrap();
        assert_eq!(inbox.len(), 1);
        let content: serde_json::Value =
            serde_json::from_str(&inbox.front().unwrap().content).unwrap();
        assert_eq!(content["state"], expected_state);
        drop(inbox);

        state
            .process_snapshot_cache
            .store(Some(vec![process(10, 1, "codex", "codex")]));
        assert!(!refresh_background_work_from_cached_snapshot(
            &state,
            session_id,
            10,
            "codex",
            0,
            state.process_snapshot_cache.load(),
        ));
        assert_eq!(state.agent_inbox.get(&parent_id).unwrap().len(), 1);
    }
}

// ---- Layer 3: state_change auto-notifications (#1164-2571) ----

#[test]
fn mark_session_exited_pushes_state_change_to_parent_inbox() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let child_id = "child-sess";
    let parent_id = "parent-sess";

    // Register parent-child relationship
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    // Pre-init parent inbox
    state.agent_inbox.entry(parent_id.to_string()).or_default();

    mark_session_exited(child_id, &state);

    let inbox = state
        .agent_inbox
        .get(parent_id)
        .expect("parent inbox must exist");
    assert!(
        !inbox.is_empty(),
        "parent inbox must have received state_change message"
    );
    let msg = inbox.front().unwrap();
    let content: serde_json::Value =
        serde_json::from_str(&msg.content).expect("content must be valid JSON");
    assert_eq!(content["type"], "state_change");
    assert_eq!(content["state"], "exited");
}

// ---- Self-acknowledging orchestrator lifecycle summary ----

fn lifecycle_inbox_message(
    id: &str,
    child: &str,
    timestamp: u64,
    content: serde_json::Value,
) -> crate::state::AgentMessage {
    crate::state::AgentMessage {
        id: id.to_string(),
        from_tuic_session: child.to_string(),
        from_name: "tuic".to_string(),
        content: content.to_string(),
        timestamp,
        report: None,
        delivered_via_channel: false,
    }
}

fn idle_payload(child: &str) -> serde_json::Value {
    serde_json::json!({"type": "state_change", "state": "idle", "session_id": child})
}

fn exited_payload(child: &str) -> serde_json::Value {
    serde_json::json!({
        "type": "state_change",
        "state": "exited",
        "session_id": child,
        "exit_code": 0,
    })
}

#[test]
fn lifecycle_summary_carries_only_parent_notices_in_the_window() {
    let state = crate::state::tests_support::make_test_app_state();
    let parent = "parent-summary";
    state.push_agent_inbox(
        parent,
        lifecycle_inbox_message(
            "tuic-auto-idle",
            SUMMARY_CHILD,
            10,
            idle_payload(SUMMARY_CHILD),
        ),
    );
    state.push_agent_inbox(
        parent,
        lifecycle_inbox_message(
            "tuic-auto-exit",
            SUMMARY_CHILD_B,
            20,
            exited_payload(SUMMARY_CHILD_B),
        ),
    );

    let summary = summarize_lifecycle_group(
        &state,
        parent,
        crate::state::OrchestratorWakeGroup {
            observed_through: 0,
            wake_through: 20,
        },
    )
    .expect("a lifecycle-only window must summarize");

    assert_eq!(summary, "[TUIC] child agent 9d3728a5 exited (exit 0)");
}

#[test]
fn peer_payload_in_the_window_forces_the_generic_wake() {
    let state = crate::state::tests_support::make_test_app_state();
    let parent = "parent-mixed";
    state.push_agent_inbox(
        parent,
        lifecycle_inbox_message(
            "tuic-auto-idle",
            SUMMARY_CHILD,
            10,
            idle_payload(SUMMARY_CHILD),
        ),
    );
    state.push_agent_inbox(
        parent,
        crate::state::AgentMessage {
            id: "peer-1".to_string(),
            from_tuic_session: "peer".to_string(),
            from_name: "sender".to_string(),
            content: "secret peer payload".to_string(),
            timestamp: 20,
            report: None,
            delivered_via_channel: false,
        },
    );

    assert!(
        summarize_lifecycle_group(
            &state,
            parent,
            crate::state::OrchestratorWakeGroup {
                observed_through: 0,
                wake_through: 20,
            },
        )
        .is_none(),
        "one peer message must disqualify the whole group, not be skipped"
    );
}

#[test]
fn lifecycle_summary_ignores_messages_outside_the_reserved_window() {
    let state = crate::state::tests_support::make_test_app_state();
    let parent = "parent-window";
    state.push_agent_inbox(
        parent,
        lifecycle_inbox_message(
            "tuic-auto-old",
            SUMMARY_CHILD,
            10,
            idle_payload(SUMMARY_CHILD),
        ),
    );
    state.push_agent_inbox(
        parent,
        lifecycle_inbox_message(
            "tuic-auto-covered",
            SUMMARY_CHILD,
            20,
            exited_payload(SUMMARY_CHILD),
        ),
    );
    // Arrived after the reservation: neither described nor disqualifying.
    state.push_agent_inbox(
        parent,
        crate::state::AgentMessage {
            id: "peer-late".to_string(),
            from_tuic_session: "peer".to_string(),
            from_name: "sender".to_string(),
            content: "later peer payload".to_string(),
            timestamp: 30,
            report: None,
            delivered_via_channel: false,
        },
    );

    let summary = summarize_lifecycle_group(
        &state,
        parent,
        crate::state::OrchestratorWakeGroup {
            observed_through: 10,
            wake_through: 20,
        },
    )
    .expect("the reserved window is lifecycle-only");

    assert!(summary.contains("exited (exit 0)"), "{summary}");
    assert!(
        !summary.contains("is now idle"),
        "an already-observed message must not be repeated: {summary}"
    );
    assert!(!summary.contains("later peer payload"), "{summary}");
}

#[test]
fn oversize_lifecycle_summary_falls_back_to_the_generic_wake() {
    let state = crate::state::tests_support::make_test_app_state();
    let parent = "parent-oversize";
    for index in 0..12u64 {
        let child = format!("8c2617{index:02}-91e5-44a4-bf63-ec8afafd2adc");
        state.push_agent_inbox(
            parent,
            lifecycle_inbox_message(
                &format!("tuic-auto-{index}"),
                &child,
                index + 1,
                exited_payload(&child),
            ),
        );
    }

    assert!(
        summarize_lifecycle_group(
            &state,
            parent,
            crate::state::OrchestratorWakeGroup {
                observed_through: 0,
                wake_through: 12,
            },
        )
        .is_none(),
        "a burst too long to type must fall back to the generic wake"
    );
}

#[test]
fn try_shell_transition_busy_to_idle_pushes_state_change_to_parent_inbox() {
    let state = crate::state::tests_support::make_test_app_state();
    let child_id = "child-idle-sess";
    let parent_id = "parent-idle-sess";

    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    // Must have a session_state with agent_type to qualify for idle notification
    let ss = crate::state::SessionState {
        agent_type: Some("claude".into()),
        ..Default::default()
    };
    state
        .session_maps
        .session_states
        .insert(child_id.to_string(), ss);
    state.session_maps.shell_states.insert(
        child_id.to_string(),
        std::sync::atomic::AtomicU8::new(SHELL_BUSY),
    );
    state.session_maps.silence_states.insert(
        child_id.to_string(),
        Arc::new(Mutex::new(SilenceState::new())),
    );

    let transitioned = try_shell_transition(&state, child_id, SHELL_BUSY, SHELL_IDLE, true);
    assert!(transitioned, "transition must succeed");

    let inbox = state
        .agent_inbox
        .get(parent_id)
        .expect("parent inbox must exist");
    assert!(
        !inbox.is_empty(),
        "parent inbox must have received state_change message"
    );
    let msg = inbox.front().unwrap();
    let content: serde_json::Value =
        serde_json::from_str(&msg.content).expect("content must be valid JSON");
    assert_eq!(content["type"], "state_change");
    assert_eq!(content["state"], "idle");
}

/// A busy parent with a recording PTY and one live managed child.
#[cfg(unix)]
fn busy_parent_with_child(
    state: &crate::state::AppState,
    parent: &str,
    child: &str,
) -> std::sync::Arc<std::sync::Mutex<Vec<u8>>> {
    busy_agent_session(state, parent);
    let bytes = insert_recording_session(state, parent);
    agent_session(state, child, SHELL_IDLE);
    insert_recording_session(state, child);
    state
        .session_maps
        .session_parent
        .insert(child.to_string(), parent.to_string());
    bytes
}

#[cfg(unix)]
fn notify_parent(state: &crate::state::AppState, child: &str, payload: serde_json::Value) {
    if let Some(dispatch) = enqueue_state_change_to_parent(state, child, payload) {
        dispatch_parent_lifecycle(state, dispatch);
    }
}

#[cfg(unix)]
fn queued_texts(state: &crate::state::AppState, session: &str) -> Vec<String> {
    state
        .pending_injections
        .get(session)
        .map(|queue| queue.iter().map(|entry| entry.text().to_string()).collect())
        .unwrap_or_default()
}

// Catches: either parent route submitting routine child idle events as fresh prompts.
#[cfg(unix)]
#[test]
fn child_idle_stays_in_the_inbox_without_waking_the_parent() {
    for orchestrator in [false, true] {
        let state = crate::state::tests_support::make_test_app_state();
        let (parent, child) = ("idle-notice-parent", "idle-notice-child");
        agent_session(&state, parent, SHELL_IDLE);
        let bytes = insert_recording_session(&state, parent);
        insert_recording_session(&state, child);
        state
            .session_maps
            .session_parent
            .insert(child.into(), parent.into());
        if orchestrator {
            state.orchestrator_peers.insert(parent.into());
        }

        for _ in 0..3 {
            notify_parent(&state, child, idle_payload(child));
            reevaluate_orchestrator_mail_wake(&state, parent);
        }

        assert!(
            bytes.lock().unwrap().is_empty(),
            "idle notice reached the parent PTY"
        );
        let body = state
            .agent_inbox
            .get(parent)
            .unwrap()
            .back()
            .unwrap()
            .content
            .clone();
        let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["state"], "idle");
        assert_eq!(payload["session_id"], child);

        notify_parent(&state, child, exited_payload(child));
        let written = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert!(written.contains("exited (exit 0)"), "{written:?}");
        assert_eq!(written.bytes().filter(|byte| *byte == b'\r').count(), 1);
    }
}

#[cfg(unix)]
fn child_question(state: &AppState, child: &str) -> serde_json::Value {
    let mut snapshot = state.session_maps.session_states.get_mut(child).unwrap();
    snapshot.awaiting_input = true;
    snapshot.wait_request = Some("question".into());
    snapshot.question_text = Some("Continue?".into());
    serde_json::json!({"type":"child_question", "state":"blocked_dialog", "session_id":child,
        "question_id":"question", "question":"Continue?"})
}

// Catches: lifecycle notices queued behind a busy parent replayed, one per
// parent idle window, after the child was closed (story 3240).
#[cfg(unix)]
#[test]
fn queued_question_notice_for_a_closed_child_is_never_typed_into_the_parent() {
    let state = crate::state::tests_support::make_test_app_state();
    let (parent, child) = ("parent-closed-child", "724ab6a4-closed-child");
    let bytes = busy_parent_with_child(&state, parent, child);
    notify_parent(&state, child, child_question(&state, child));
    assert_eq!(
        queued_texts(&state, parent).len(),
        1,
        "parked behind the busy parent"
    );

    // `session action=close`: the reason is recorded and the PTY is gone.
    state
        .session_maps
        .exit_reasons
        .insert(child.to_string(), "close_requested".to_string());
    state.session_maps.sessions.remove(child);
    state
        .session_maps
        .shell_states
        .get(parent)
        .unwrap()
        .store(SHELL_IDLE, Ordering::Release);
    state
        .session_maps
        .silence_states
        .get(parent)
        .unwrap()
        .lock()
        .confirm_idle();
    flush_pending_injections_blocking(&state, parent);

    let written = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
    assert_eq!(
        written, "",
        "a question notice for a closed child reached the parent"
    );
    assert_eq!(queued_texts(&state, parent), Vec::<String>::new());
}

// Catches: repeated question notices starting extra parent turns, and a stale
// notice outliving the child's exit notice (story 3240).
#[cfg(unix)]
#[test]
fn repeated_child_question_notices_queue_one_parent_wake_and_exit_supersedes_them() {
    let state = crate::state::tests_support::make_test_app_state();
    let (parent, child) = ("parent-repeated-question", "7f7d9f98-repeated-question");
    busy_parent_with_child(&state, parent, child);
    for _ in 0..3 {
        notify_parent(&state, child, child_question(&state, child));
    }
    assert_eq!(
        queued_texts(&state, parent),
        vec!["[TUIC] child agent 7f7d9f98 asks: Continue? — read the child_question mail; keep this attempt open".to_string()]
    );

    notify_parent(&state, child, exited_payload(child));
    assert_eq!(
        queued_texts(&state, parent),
        vec!["[TUIC] child agent 7f7d9f98 exited (exit 0)".to_string()]
    );
}

// Catches: validating a queued child question re-entering the same DashMap shard.
#[cfg(unix)]
#[test]
fn child_question_flush_returns_when_parent_and_child_queues_share_a_shard() {
    let state = crate::state::tests_support::make_test_app_state();
    let parent = "same-shard-parent";
    state
        .pending_injections
        .insert(parent.into(), Default::default());
    let child = {
        let _parent_queue = state.pending_injections.get_mut(parent).unwrap();
        (0..65_536)
            .map(|index| format!("collisio-child-{index}"))
            .find(|candidate| {
                matches!(
                    state.pending_injections.try_get(candidate),
                    dashmap::try_result::TryResult::Locked
                )
            })
            .expect("a child key sharing the parent's queue shard")
    };
    let bytes = busy_parent_with_child(&state, parent, &child);

    notify_parent(&state, &child, child_question(&state, &child));
    assert_eq!(
        queued_texts(&state, parent),
        vec![
            "[TUIC] child agent collisio asks: Continue? — read the child_question mail; keep this attempt open"
        ]
    );
    state
        .session_maps
        .session_states
        .get_mut(&child)
        .unwrap()
        .awaiting_input = false;
    flush_pending_injections_blocking(&state, parent);
    assert_eq!(queued_texts(&state, parent), Vec::<String>::new());
    assert_eq!(*bytes.lock().unwrap(), Vec::<u8>::new());
}

#[test]
fn background_work_defers_parent_idle_until_descendants_finish() {
    let state = crate::state::tests_support::make_test_app_state();
    let child_id = "child-background-sess";
    let parent_id = "parent-background-sess";
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state.session_maps.session_states.insert(
        child_id.to_string(),
        crate::state::SessionState {
            agent_type: Some("codex".into()),
            background_work: true,
            ..Default::default()
        },
    );
    state.session_maps.shell_states.insert(
        child_id.to_string(),
        std::sync::atomic::AtomicU8::new(SHELL_BUSY),
    );
    state.session_maps.silence_states.insert(
        child_id.to_string(),
        Arc::new(Mutex::new(SilenceState::new())),
    );

    assert!(try_shell_transition(
        &state, child_id, SHELL_BUSY, SHELL_IDLE, true
    ));
    assert!(
        state.agent_inbox.get(parent_id).unwrap().is_empty(),
        "a ready composer must not announce autonomous completion"
    );

    assert!(set_background_work_for_epoch(&state, child_id, 0, 1, false));
    let inbox = state.agent_inbox.get(parent_id).unwrap();
    assert_eq!(inbox.len(), 1);
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(content["state"], "idle");
}

#[test]
fn background_work_defers_declared_completion_without_generic_idle() {
    let state = crate::state::tests_support::make_test_app_state();
    let child_id = "child-background-completed";
    let parent_id = "parent-background-completed";
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state.session_maps.session_states.insert(
        child_id.to_string(),
        crate::state::SessionState {
            agent_type: Some("codex".into()),
            background_work: true,
            ..Default::default()
        },
    );
    state.session_maps.shell_states.insert(
        child_id.to_string(),
        std::sync::atomic::AtomicU8::new(SHELL_IDLE),
    );
    let mut silence = SilenceState::new();
    silence.mark_suggest_candidate(vec!["Review result".to_string()], 0);
    let silence = Arc::new(Mutex::new(silence));
    state
        .session_maps
        .silence_states
        .insert(child_id.to_string(), silence.clone());

    let mut events = state.event_bus.subscribe();
    assert!(!emit_pending_suggest_if_idle(&state, &silence, child_id));
    let choices = events
        .try_recv()
        .expect("background work must not suppress choices");
    assert!(
        matches!(choices, crate::state::AppEvent::PtyParsed { parsed, .. }
        if parsed["type"] == "suggest" && parsed["items"] == serde_json::json!(["Review result"]))
    );
    assert!(
        state.agent_inbox.get(parent_id).unwrap().is_empty(),
        "choices must not announce completion while background work runs"
    );
    assert!(!emit_pending_suggest_if_idle(&state, &silence, child_id));
    assert!(
        events.try_recv().is_err(),
        "choices must emit once per turn"
    );
    assert!(set_background_work_for_epoch(&state, child_id, 0, 1, false));
    let inbox = state.agent_inbox.get(parent_id).unwrap();
    assert_eq!(inbox.len(), 1);
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(content["state"], "completed");
    assert!(!emit_pending_suggest_if_idle(&state, &silence, child_id));
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(event, crate::state::AppEvent::PtyParsed { parsed, .. }
            if parsed["type"] == "suggest"),
            "background settlement must not emit choices again"
        );
    }
}

// Catches: a ready agent's choices wait for unrelated descendants, or fire
// during working output; recorded Claude/Codex turns exercise the parser too.
#[test]
fn recorded_agent_choices_publish_once_while_background_shell_is_busy() {
    for capture in [
        include_str!(
            "../../../src/components/Terminal/__tests__/fixtures/claude-markers-1873.json"
        ),
        include_str!("../../../src/components/Terminal/__tests__/fixtures/codex-markers-1873.json"),
    ] {
        let capture: serde_json::Value = serde_json::from_str(capture).unwrap();
        let rows: Vec<_> = capture["rows"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(row_index, text)| ChangedRow {
                row_index,
                text: text.as_str().unwrap().into(),
            })
            .collect();
        let mut parser = OutputParser::new();
        let items = parser
            .parse_clean_lines(&rows, true)
            .into_iter()
            .find_map(|event| match event {
                ParsedEvent::Suggest { items } => Some(items),
                _ => None,
            })
            .expect("recorded agent turn must parse choices");
        assert_eq!(
            items,
            [
                "Inspect terminal coordinate mapping",
                "Verify suggestion chips",
                "Finish capture"
            ]
        );
        let state = crate::state::tests_support::make_test_app_state();
        let child_id = "recorded-choices-busy";
        agent_session(&state, child_id, SHELL_BUSY);
        state
            .session_maps
            .session_states
            .get_mut(child_id)
            .unwrap()
            .background_work = true;
        let silence = state
            .session_maps
            .silence_states
            .get(child_id)
            .unwrap()
            .clone();
        silence.lock().mark_suggest_candidate(items, 0);
        let mut events = state.event_bus.subscribe();
        assert!(!emit_pending_suggest_if_idle(&state, &silence, child_id));
        assert!(
            events.try_recv().is_err(),
            "a busy agent must not publish mid-turn"
        );
        {
            let mut silence = silence.lock();
            silence.cached_screen_activity = AgentScreenActivity::Ready;
            silence.last_output_at = std::time::Instant::now() - AGENT_READY_CONFIRM;
        }
        assert!(!emit_pending_suggest_if_idle(&state, &silence, child_id));
        assert!(
            matches!(events.try_recv().unwrap(), crate::state::AppEvent::PtyParsed { parsed, .. }
            if parsed["type"] == "suggest")
        );
        assert!(!emit_pending_suggest_if_idle(&state, &silence, child_id));
        assert!(events.try_recv().is_err());
    }
}

#[cfg(unix)]
#[test]
fn background_probe_settlement_retries_pending_orchestrator_mail_wake() {
    let state = crate::state::tests_support::make_test_app_state();
    let parent_id = "parent-background-probe-mail";
    let bytes = Arc::new(std::sync::Mutex::new(Vec::new()));
    insert_session_with_writer(
        &state,
        parent_id,
        Box::new(RecordingWriter {
            bytes: Arc::clone(&bytes),
        }),
        TtyMode::Raw,
    );
    agent_session(&state, parent_id, SHELL_IDLE);
    {
        let mut session = state
            .session_maps
            .session_states
            .get_mut(parent_id)
            .expect("parent session state");
        session.background_probe_turn_epoch = Some(0);
        session.background_probe_after_generation = Some(0);
    }
    state.orchestrator_peers.insert(parent_id.to_string());
    state.agent_inbox.insert(
        parent_id.to_string(),
        std::collections::VecDeque::from([crate::state::AgentMessage {
            id: "peer-result".to_string(),
            from_tuic_session: "child".to_string(),
            from_name: "worker".to_string(),
            content: "secret child result".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        }]),
    );

    assert_eq!(
        route_registered_orchestrator_mail(&state, parent_id, "peer-result", 1),
        Some(crate::state::OrchestratorDeliveryAssignment::InboxOnly),
        "the pending probe must keep the parent working and the payload inbox-only"
    );
    assert_eq!(state.orchestrator_wake_needed_through(parent_id), Some(1));

    assert!(set_background_work_for_epoch(
        &state, parent_id, 0, 1, false
    ));

    let written = String::from_utf8(bytes.lock().unwrap().clone()).expect("UTF-8 wake");
    assert!(
        written.contains("message available"),
        "wake was not submitted: {written:?}"
    );
    assert!(
        written.contains("agent action=inbox"),
        "wake omitted the inbox command: {written:?}"
    );
    assert!(
        !written.contains("secret child result"),
        "the child payload escaped the inbox: {written:?}"
    );
    assert_eq!(
        state.agent_inbox.get(parent_id).unwrap()[0].content,
        "secret child result"
    );
    assert_eq!(
        state.orchestrator_wake_needed_through(parent_id),
        Some(1),
        "the submitted generic notice remains pending until the parent reads the inbox"
    );
}

/// The canonical lifecycle can say idle while the composer still refuses an
/// injection — a draft, an open question, an unconfirmed idle. That first
/// attempt starts no write and burns the wake budget, and before the idle-edge
/// re-arm nothing ever announced the mail again: the notice was owed forever
/// and never typed.
#[cfg(unix)]
#[test]
fn a_composer_that_refused_the_first_wake_still_gets_one_at_the_next_idle() {
    let state = crate::state::tests_support::make_test_app_state();
    let parent_id = "parent-refused-first-wake";
    agent_session(&state, parent_id, SHELL_IDLE);
    let bytes = insert_recording_session(&state, parent_id);
    state.orchestrator_peers.insert(parent_id.to_string());
    state.agent_inbox.insert(
        parent_id.to_string(),
        std::collections::VecDeque::from([crate::state::AgentMessage {
            id: "peer-result".to_string(),
            from_tuic_session: "child".to_string(),
            from_name: "worker".to_string(),
            content: "secret child result".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        }]),
    );

    let mut buffer = InputLineBuffer::new();
    buffer.feed("Boss draft");
    state
        .session_maps
        .input_buffers
        .insert(parent_id.to_string(), parking_lot::Mutex::new(buffer));

    assert_eq!(
        route_registered_orchestrator_mail(&state, parent_id, "peer-result", 1),
        Some(crate::state::OrchestratorDeliveryAssignment::InboxOnly),
        "a draft in the composer must not be spliced into"
    );
    assert!(
        bytes.lock().unwrap().is_empty(),
        "a refused claim must write nothing"
    );
    assert_eq!(state.orchestrator_wake_needed_through(parent_id), Some(1));

    // The draft is gone and the turn settles — a real idle edge, not a repeat of
    // the lifecycle that refused the claim.
    state.session_maps.input_buffers.remove(parent_id);
    {
        let mut session = state
            .session_maps
            .session_states
            .get_mut(parent_id)
            .expect("parent session state");
        session.background_probe_turn_epoch = Some(0);
        session.background_probe_after_generation = Some(0);
    }
    assert!(set_background_work_for_epoch(
        &state, parent_id, 0, 1, false
    ));

    let written = String::from_utf8(bytes.lock().unwrap().clone()).expect("UTF-8 wake");
    assert!(
        written.contains("agent action=inbox"),
        "the idle edge owed the parent a wake: {written:?}"
    );
    assert!(
        !written.contains("secret child result"),
        "the child payload escaped the inbox: {written:?}"
    );
}

#[test]
fn cached_snapshot_detects_background_process_exit() {
    let state = crate::state::tests_support::make_test_app_state();
    let child_id = "child-background-exit";
    let parent_id = "parent-background-exit";
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state.session_maps.session_states.insert(
        child_id.to_string(),
        crate::state::SessionState {
            agent_type: Some("codex".into()),
            background_work: true,
            turn_epoch: 4,
            ..Default::default()
        },
    );
    state.session_maps.shell_states.insert(
        child_id.to_string(),
        std::sync::atomic::AtomicU8::new(SHELL_IDLE),
    );
    state.session_maps.silence_states.insert(
        child_id.to_string(),
        Arc::new(Mutex::new(SilenceState::new())),
    );
    let exited = Arc::new(vec![process(10, 1, "codex", "codex")]);

    assert!(refresh_background_work_from_cached_snapshot(
        &state,
        child_id,
        10,
        "codex",
        4,
        Some((2, exited)),
    ));
    assert!(
        !state
            .session_maps
            .session_states
            .get(child_id)
            .unwrap()
            .background_work
    );
    let inbox = state.agent_inbox.get(parent_id).unwrap();
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(content["state"], "idle");
}

#[test]
fn declared_completion_does_not_emit_ambiguous_idle_lifecycle() {
    let state = crate::state::tests_support::make_test_app_state();
    let child_id = "child-completed-sess";
    let parent_id = "parent-completed-sess";

    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state.session_maps.session_states.insert(
        child_id.to_string(),
        crate::state::SessionState {
            agent_type: Some("codex".into()),
            ..Default::default()
        },
    );
    state.session_maps.shell_states.insert(
        child_id.to_string(),
        std::sync::atomic::AtomicU8::new(SHELL_BUSY),
    );
    let mut silence = SilenceState::new();
    silence.mark_suggest_candidate(vec!["Review result".to_string()], 0);
    state
        .session_maps
        .silence_states
        .insert(child_id.to_string(), Arc::new(Mutex::new(silence)));

    assert!(try_shell_transition(
        &state, child_id, SHELL_BUSY, SHELL_IDLE, true
    ));

    assert!(
        state.agent_inbox.get(parent_id).unwrap().is_empty(),
        "the suggest drain must publish completed instead of an earlier idle"
    );
    let silence = state
        .session_maps
        .silence_states
        .get(child_id)
        .unwrap()
        .clone();
    assert!(emit_pending_suggest_if_idle(&state, &silence, child_id));
    let inbox = state.agent_inbox.get(parent_id).unwrap();
    assert_eq!(inbox.len(), 1);
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(content["state"], "completed");
}

#[test]
fn pending_initial_prompt_timeout_notifies_parent_once() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let child_id = "child-prompt-timeout";
    let parent_id = "parent-prompt-timeout";
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state.pending_initial_prompts.insert(
        child_id.to_string(),
        crate::state::PendingInitialPrompt::new("do the task"),
    );

    assert!(notify_initial_prompt_timeout_if_pending(&state, child_id));
    assert!(!notify_initial_prompt_timeout_if_pending(&state, child_id));

    let inbox = state.agent_inbox.get(parent_id).unwrap();
    assert_eq!(inbox.len(), 1, "timeout notification must be emitted once");
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(content["type"], "prompt_delivery_failed");
    assert_eq!(content["reason"], "timeout");
    assert_eq!(content["session_id"], child_id);
    // The regression: the watchdog used to report the failure AND drop the
    // prompt, so nothing retried and the child sat idle as if spawned with no
    // work. The prompt is preserved, and it rides along for re-delivery.
    assert_eq!(content["prompt"], "do the task");
    assert_eq!(content["retrying"], true);
    assert_eq!(
        state
            .pending_initial_prompts
            .get(child_id)
            .map(|pending| pending.prompt.clone()),
        Some("do the task".to_string()),
        "a reported timeout must not discard the child's task"
    );
}

/// Dialog detection, which the fixed 30s timeout had none of: a child parked on
/// "Do you trust the contents of this directory?" is not a child whose task is
/// void, and the parent is told which of the two it is.
#[test]
fn pending_initial_prompt_names_a_startup_dialog_as_the_cause() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let child_id = "child-prompt-dialog";
    let parent_id = "parent-prompt-dialog";
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state.session_maps.session_states.insert(
        child_id.to_string(),
        crate::state::SessionState {
            agent_type: Some("codex".into()),
            question_confident: true,
            ..Default::default()
        },
    );
    state.pending_initial_prompts.insert(
        child_id.to_string(),
        crate::state::PendingInitialPrompt::new("review the draft"),
    );

    assert!(notify_initial_prompt_timeout_if_pending(&state, child_id));

    let inbox = state.agent_inbox.get(parent_id).unwrap();
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(content["reason"], "startup_dialog");
    assert!(
        describe_lifecycle_payload(child_id, &content).contains("startup dialog"),
        "the typed one-liner must say what the parent is waiting on"
    );
}

/// The retry half: once the dialog is answered the child reaches a ready prompt,
/// the queued entry is typed, and the parent that was warned is told so.
#[cfg(unix)]
#[test]
fn a_prompt_that_lands_after_the_warning_closes_the_loop() {
    struct RespondingWriter(std::sync::mpsc::Sender<Vec<u8>>);

    impl std::io::Write for RespondingWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.send(bytes.to_vec()).expect("record PTY write");
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let state = crate::state::tests_support::make_test_app_state();
    let child_id = "child-prompt-late";
    let parent_id = "parent-prompt-late";
    agent_session(&state, child_id, SHELL_IDLE);
    state
        .session_maps
        .session_states
        .get_mut(child_id)
        .unwrap()
        .agent_type = Some("codex".into());
    state
        .grid
        .vt_log_buffers
        .insert(child_id.into(), Mutex::new(VtLogBuffer::new(24, 80, 1000)));
    state
        .session_maps
        .output_buffers
        .insert(child_id.into(), Mutex::new(OutputRingBuffer::new(1024)));
    let (writes, received) = std::sync::mpsc::channel();
    insert_session_with_writer(
        &state,
        child_id,
        Box::new(RespondingWriter(writes)),
        TtyMode::Raw,
    );
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state.pending_initial_prompts.insert(
        child_id.to_string(),
        crate::state::PendingInitialPrompt {
            notified: true,
            ..crate::state::PendingInitialPrompt::new("review the draft")
        },
    );
    state
        .pending_injections
        .entry(child_id.to_string())
        .or_default()
        .push_back(crate::state::PendingInjection::initial_prompt(
            "review the draft",
        ));

    std::thread::scope(|scope| {
        scope.spawn(|| flush_pending_injections_blocking(&state, child_id));
        for expected in [b"\x15".as_slice(), b"review the draft", b"\r"] {
            assert_eq!(
                received
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap(),
                expected
            );
        }
        assert!(
            state.pending_initial_prompts.contains_key(child_id),
            "Enter write alone must not clear the warning"
        );
        let response = b"\xe2\x80\xa2 Working (1s \xe2\x80\xa2 esc to interrupt)\r\n\xe2\x80\xba Ask Codex to do anything";
        state
            .grid
            .vt_log_buffers
            .get(child_id)
            .unwrap()
            .lock()
            .process(response);
        state
            .session_maps
            .output_buffers
            .get(child_id)
            .unwrap()
            .lock()
            .write(response);
    });

    assert!(
        !state.pending_initial_prompts.contains_key(child_id),
        "delivery must clear the marker"
    );
    let inbox = state.agent_inbox.get(parent_id).unwrap();
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(
        content["type"], "prompt_delivered",
        "a parent told the prompt failed must not be left believing it"
    );
}

#[test]
fn unconfirmed_initial_prompt_leaves_pending_and_is_not_retyped() {
    // catches: an initial prompt typed after a startup dialog whose submission the
    // screen did not confirm keeps the session in initial_prompt_pending while the
    // agent works, and the parent keeps a `retrying: true` warning although the
    // queue entry is gone, so it re-delivers the same prompt.
    let state = crate::state::tests_support::make_test_app_state();
    let child_id = "child-prompt-unconfirmed";
    let parent_id = "parent-prompt-unconfirmed";
    agent_session(&state, child_id, SHELL_IDLE);
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    state.pending_initial_prompts.insert(
        child_id.to_string(),
        crate::state::PendingInitialPrompt {
            notified: true,
            ..crate::state::PendingInitialPrompt::new("review the draft")
        },
    );
    state
        .pending_injections
        .entry(child_id.to_string())
        .or_default()
        .push_back(crate::state::PendingInjection::initial_prompt(
            "review the draft",
        ));
    let claim = claim_idle_for_injection(&state, child_id).expect("idle claim");
    let injection = state
        .pending_injections
        .get_mut(child_id)
        .and_then(|mut queue| queue.pop_front())
        .expect("initial prompt");
    apply_claimed_injection_outcome(
        &state,
        child_id,
        injection.text(),
        claim,
        InjectionOutcome::Uncertain(
            "Enter was written, but agent submission was not confirmed".into(),
        ),
        ClaimedInjectionKind::Message,
    );

    assert!(
        !state.pending_initial_prompts.contains_key(child_id),
        "a typed prompt must not keep the session in initial_prompt_pending"
    );
    assert_eq!(
        queued_command_count(&state, child_id),
        0,
        "never typed twice"
    );
    let inbox = state.agent_inbox.get(parent_id).unwrap();
    let content: serde_json::Value =
        serde_json::from_str(&inbox.back().expect("notice").content).unwrap();
    assert_eq!(content["type"], "prompt_unconfirmed");
    assert_eq!(content["retrying"], false);
}

// ── PTY-injection message delivery (Step 2) ─────────────────────

fn flush_one_pending_as_submitted(state: &crate::state::AppState, sid: &str) {
    let claim = claim_idle_for_injection(state, sid).expect("idle claim");
    let injection = state
        .pending_injections
        .get_mut(sid)
        .and_then(|mut queue| queue.pop_front())
        .expect("pending message");
    apply_claimed_injection_outcome(
        state,
        sid,
        injection.text(),
        claim,
        InjectionOutcome::Submitted,
        ClaimedInjectionKind::Message,
    );
}

#[test]
fn submitted_input_lifecycle_peer_injection_starts_new_turn_and_clears_completion() {
    let state = crate::state::tests_support::make_test_app_state();
    completed_agent_session(&state, "completed");
    state.pending_injections.insert(
        "completed".to_string(),
        std::collections::VecDeque::from([crate::state::PendingInjection::notice("follow up")]),
    );

    flush_one_pending_as_submitted(&state, "completed");

    let snapshot = state.session_state_with_shell("completed").unwrap();
    assert_eq!(snapshot.shell_state.as_deref(), Some("busy"));
    assert_eq!(snapshot.agent_state.as_deref(), Some("working"));
    assert!(snapshot.suggested_actions.is_none());
    assert!(
        !state
            .session_maps
            .silence_states
            .get("completed")
            .unwrap()
            .lock()
            .completion_declared()
    );
}

#[test]
fn idle_parent_notification_finishes_before_new_turn_reservation() {
    use std::sync::atomic::Ordering;

    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let child_id = "idle-race-child";
    let parent_id = "idle-race-parent";
    busy_agent_session(&state, child_id);
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();

    let (start_tx, start_rx) = std::sync::mpsc::channel();
    let (lock_held_tx, lock_held_rx) = std::sync::mpsc::channel();
    let (finished_tx, finished_rx) = std::sync::mpsc::channel();
    let submitter_state = Arc::clone(&state);
    let submitter = std::thread::spawn(move || {
        start_rx.recv().unwrap();
        let silence = submitter_state
            .session_maps
            .silence_states
            .get(child_id)
            .unwrap()
            .clone();
        lock_held_tx.send(silence.try_lock().is_none()).unwrap();
        note_submitted_input(&submitter_state, child_id);
        finished_tx.send(()).unwrap();
    });

    assert!(try_shell_transition_with_hook(
        &state,
        child_id,
        SHELL_BUSY,
        SHELL_IDLE,
        true,
        || {
            start_tx.send(()).unwrap();
            assert!(
                lock_held_rx.recv().unwrap(),
                "BUSY→IDLE must retain the lifecycle lock through parent enqueue"
            );
        },
    ));
    finished_rx.recv().unwrap();
    submitter.join().unwrap();

    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(child_id)
            .unwrap()
            .load(Ordering::Acquire),
        SHELL_BUSY
    );
    assert_eq!(
        state
            .session_maps
            .session_states
            .get(child_id)
            .unwrap()
            .turn_epoch,
        1
    );
    let inbox = state.agent_inbox.get(parent_id).unwrap();
    assert_eq!(inbox.len(), 1);
    let payload: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(payload["state"], "idle");
}

#[test]
fn submitted_input_lifecycle_ready_before_status_line_is_not_stale_completed() {
    let state = crate::state::tests_support::make_test_app_state();
    completed_agent_session(&state, "quick-turn");
    state.pending_injections.insert(
        "quick-turn".to_string(),
        std::collections::VecDeque::from([crate::state::PendingInjection::notice(
            "quick follow up",
        )]),
    );
    flush_one_pending_as_submitted(&state, "quick-turn");

    state
        .session_maps
        .silence_states
        .get("quick-turn")
        .unwrap()
        .lock()
        .confirm_idle();
    assert!(try_shell_transition(
        &state,
        "quick-turn",
        SHELL_BUSY,
        SHELL_IDLE,
        false,
    ));

    let snapshot = state.session_state_with_shell("quick-turn").unwrap();
    assert_eq!(snapshot.shell_state.as_deref(), Some("idle"));
    assert_eq!(snapshot.agent_state.as_deref(), Some("idle"));
    assert!(snapshot.suggested_actions.is_none());
}

#[test]
fn submitted_input_lifecycle_no_new_input_retains_completion() {
    let state = crate::state::tests_support::make_test_app_state();
    completed_agent_session(&state, "unchanged");

    let snapshot = state.session_state_with_shell("unchanged").unwrap();
    assert_eq!(snapshot.shell_state.as_deref(), Some("idle"));
    assert_eq!(snapshot.agent_state.as_deref(), Some("completed"));
    assert_eq!(
        snapshot.suggested_actions,
        Some(vec!["Review result".to_string()])
    );
    assert!(
        state
            .session_maps
            .silence_states
            .get("unchanged")
            .unwrap()
            .lock()
            .completion_declared()
    );
}

#[test]
fn injection_claim_rechecks_idle_atomically_after_delivery_decision() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "race-agent", SHELL_IDLE);
    assert!(should_inject_now(&state, "race-agent"));

    assert!(try_shell_transition(
        &state,
        "race-agent",
        SHELL_IDLE,
        SHELL_BUSY,
        false,
    ));

    assert!(
        claim_idle_for_injection(&state, "race-agent").is_none(),
        "a sender that observed idle before the agent became busy must queue instead of writing into the active composer"
    );
}

/// Typing into an idle agent must block injection outright — and a rejected
/// claim must leave the shell atom exactly as it found it, so the user's
/// half-typed line is never followed by a stray busy state. The post-CAS
/// re-check inside `claim_idle_for_injection` uses this same predicate for
/// the case where typing starts after the delivery decision.
#[test]
fn injection_claim_is_refused_while_the_user_is_typing() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "typing-agent", SHELL_IDLE);
    assert!(should_inject_now(&state, "typing-agent"));

    let mut buffer = InputLineBuffer::new();
    buffer.feed("half typed prompt");
    state
        .session_maps
        .input_buffers
        .insert("typing-agent".to_string(), parking_lot::Mutex::new(buffer));

    assert!(has_partial_user_input(&state, "typing-agent"));
    assert!(!should_inject_now(&state, "typing-agent"));
    assert!(
        claim_idle_for_injection(&state, "typing-agent").is_none(),
        "a partially typed composer must never be written into"
    );
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get("typing-agent")
            .map(|a| a.load(std::sync::atomic::Ordering::Relaxed)),
        Some(SHELL_IDLE),
        "a refused claim must not leave the session marked busy"
    );
}

#[cfg(unix)]
#[test]
fn agent_submission_rejects_partial_composer_without_writing() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "submit-partial", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "submit-partial");
    let mut buffer = InputLineBuffer::new();
    buffer.feed("Boss draft");
    state.session_maps.input_buffers.insert(
        "submit-partial".to_string(),
        parking_lot::Mutex::new(buffer),
    );

    assert_eq!(
        write_agent_submission_to_pty(&state, "submit-partial", "new command"),
        AgentSubmissionWrite::Rejected {
            reason: "partial_composer",
            composer_state: "partial",
            pending: Vec::new(),
        }
    );
    assert!(bytes.lock().unwrap().is_empty());
    assert_eq!(
        state
            .session_maps
            .input_buffers
            .get("submit-partial")
            .unwrap()
            .lock()
            .content(),
        "Boss draft",
        "a receipt request must preserve the user's draft verbatim"
    );
}

#[cfg(unix)]
#[test]
fn a_human_reply_can_answer_a_confident_question_without_weakening_agent_injection() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "human-question", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "human-question");
    state
        .session_maps
        .session_states
        .get_mut("human-question")
        .unwrap()
        .question_confident = true;

    assert!(!should_inject_now(&state, "human-question"));
    assert!(matches!(
        write_agent_submission_to_pty(&state, "human-question", "yes"),
        AgentSubmissionWrite::Rejected {
            reason: "awaiting_input",
            ..
        }
    ));
    assert!(bytes.lock().unwrap().is_empty());

    assert!(matches!(
        write_human_reply_to_pty(&state, "human-question", "yes"),
        AgentSubmissionWrite::Complete { .. }
    ));
    let written = bytes.lock().unwrap();
    assert_eq!(
        written
            .iter()
            .map(|&byte| usize::from(byte == b'y'))
            .sum::<usize>(),
        1
    );
    assert_eq!(written.last(), Some(&b'\r'));
}

#[cfg(unix)]
#[test]
fn a_human_reply_cannot_overwrite_a_partial_composer() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "human-partial", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "human-partial");
    state
        .session_maps
        .session_states
        .get_mut("human-partial")
        .unwrap()
        .question_confident = true;
    let mut buffer = InputLineBuffer::new();
    buffer.feed("existing draft");
    state
        .session_maps
        .input_buffers
        .insert("human-partial".to_string(), parking_lot::Mutex::new(buffer));

    assert!(matches!(
        write_human_reply_to_pty(&state, "human-partial", "yes"),
        AgentSubmissionWrite::Rejected {
            reason: "partial_composer",
            ..
        }
    ));
    assert!(bytes.lock().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn agent_submission_does_not_overtake_existing_queue() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "submit-queued", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "submit-queued");
    state
        .pending_injections
        .entry("submit-queued".to_string())
        .or_default()
        .push_back(crate::state::PendingInjection::notice("older notice"));

    // FIFO still holds: the submission does not jump the queue.
    let rejection = write_agent_submission_to_pty(&state, "submit-queued", "new command");
    assert!(
        matches!(&rejection, AgentSubmissionWrite::Rejected { .. }),
        "{rejection:?}"
    );
    let written = String::from_utf8_lossy(&bytes.lock().unwrap().clone()).to_string();
    assert!(
        !written.contains("new command"),
        "the submission must not overtake the parked entry: {written:?}"
    );
    // ...but the queue drains instead of standing still. A ready agent that is
    // already idle never sees another BUSY→IDLE edge, so the only thing that
    // could move this queue is the submit itself.
    assert!(
        written.contains("older notice"),
        "the parked entry must be typed, not left to block the composer forever: {written:?}"
    );
    assert!(
        state
            .pending_injections
            .get("submit-queued")
            .is_none_or(|queue| queue.is_empty()),
        "the queue must be empty once its entry reached the composer"
    );
}

/// The regression: `queued_commands_pending` was reported for a session that
/// could never drain, so the caller retried submit for minutes against a queue
/// that by construction could not move — and the reason named the symptom
/// rather than the cause.
#[cfg(unix)]
#[test]
fn a_queue_that_cannot_drain_reports_the_agent_not_the_queue() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "submit-unready", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "submit-unready");
    // Unconfirmed idle: exactly what a ready-screen agent looks like before its
    // adapter has proof. `flush_pending_injections` is gated on the same
    // predicate, so this queue cannot move until that changes.
    state.session_maps.silence_states.insert(
        "submit-unready".to_string(),
        Arc::new(Mutex::new(SilenceState::new())),
    );
    state
        .pending_injections
        .entry("submit-unready".to_string())
        .or_default()
        .push_back(crate::state::PendingInjection::notice(PEER_MAIL_WAKE));

    let rejection = write_agent_submission_to_pty(&state, "submit-unready", "new command");
    assert_eq!(
        rejection,
        AgentSubmissionWrite::Rejected {
            reason: "agent_not_ready",
            composer_state: "empty",
            pending: vec![crate::pty::PendingInjectionSummary {
                id: state.pending_injections.get("submit-unready").unwrap()[0].id(),
                kind: "notice",
                preview: PEER_MAIL_WAKE.to_string(),
            }],
        },
        "the blocker must name itself: which entry, of what kind"
    );
    assert!(bytes.lock().unwrap().is_empty());
}

/// Whatever is parked is listable, countable and deletable — of every kind.
/// A server entry that no surface reported is what made the stuck queue
/// undiagnosable: an empty composer, an empty Compose list, and submit
/// rejected anyway.
#[test]
fn every_parked_entry_is_observable_and_drainable() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "queue-visible");
    {
        let mut queue = state
            .pending_injections
            .entry("queue-visible".to_string())
            .or_default();
        queue.push_back(crate::state::PendingInjection::notice(PEER_MAIL_WAKE));
        queue.push_back(crate::state::PendingInjection::initial_prompt(
            "do the task",
        ));
        queue.push_back(crate::state::PendingInjection::user_command("git status"));
    }

    let listed = list_queued_commands(&state, "queue-visible");
    assert_eq!(
        listed.iter().map(|entry| entry.kind).collect::<Vec<_>>(),
        vec!["notice", "initial_prompt", "user_command"]
    );
    assert_eq!(queued_command_count(&state, "queue-visible"), 3);

    // Every kind deletes by id, not just the user's own.
    assert!(remove_queued_command(&state, "queue-visible", listed[0].id));
    assert!(remove_queued_command(&state, "queue-visible", listed[1].id));
    assert_eq!(queued_command_count(&state, "queue-visible"), 1);
    assert_eq!(clear_queued_commands(&state, "queue-visible"), 1);
    assert_eq!(queued_command_count(&state, "queue-visible"), 0);
}

#[cfg(unix)]
#[test]
fn agent_submission_claim_prevents_concurrent_peer_splicing() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    agent_session(&state, "submit-race", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "submit-race");
    let submit_state = Arc::clone(&state);
    let submit = std::thread::spawn(move || {
        write_agent_submission_to_pty(&submit_state, "submit-race", "atomic command")
    });

    for _ in 0..100 {
        if !bytes.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let peer = deliver_notice_to_pty(&state, "submit-race", "peer command");
    let submitted = submit.join().unwrap();

    assert!(matches!(submitted, AgentSubmissionWrite::Complete { .. }));
    assert_eq!(peer, PtyDelivery::Queued);
    assert_eq!(
        String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
        "\u{15}atomic command\r",
        "the peer payload must not land between the split payload and Enter"
    );
    assert_eq!(
        state
            .pending_injections
            .get("submit-race")
            .unwrap()
            .front()
            .map(crate::state::PendingInjection::text),
        Some("peer command")
    );
}

#[cfg(unix)]
#[test]
fn agent_submission_writer_lock_prevents_raw_input_splicing() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    agent_session(&state, "submit-raw-race", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "submit-raw-race");
    let submit_state = Arc::clone(&state);
    let submit = std::thread::spawn(move || {
        write_agent_submission_to_pty(&submit_state, "submit-raw-race", "atomic command")
    });

    for _ in 0..100 {
        if !bytes.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let raw_state = Arc::clone(&state);
    let raw = std::thread::spawn(move || {
        let writer = raw_state.pty_writer("submit-raw-race").unwrap();
        let mut writer = writer.lock();
        writer.write_all(b"raw input").unwrap();
        writer.flush().unwrap();
    });
    let submitted = submit.join().unwrap();
    raw.join().unwrap();

    assert!(matches!(submitted, AgentSubmissionWrite::Complete { .. }));
    assert_eq!(
        String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
        "\u{15}atomic command\rraw input",
        "a raw writer may follow the submission but cannot land before its Enter"
    );
}

/// The Ctrl-U gap is 50 ms of REAL time that cannot be shortened, paid
/// twice per message (~100 ms: before the text and before the Enter), and it is
/// held under the session writer mutex on purpose — `agent_submission_writer_
/// lock_prevents_raw_input_splicing` pins that exact byte sequence. So the only
/// way a caller stops paying it is to stop being the thread that waits.
/// `flush_pending_injections` runs on the session-state accumulator and on the
/// silence timer, both tokio workers; it must hand the write to the injection
/// worker and return, while the queued message still reaches the composer whole.
#[cfg(unix)]
#[test]
fn flush_hands_the_enter_gap_to_the_injection_worker_not_the_caller() {
    use std::collections::VecDeque;
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    agent_session(&state, "detached-flush", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "detached-flush");
    let mut queue = VecDeque::new();
    queue.push_back(crate::state::PendingInjection::notice("wake up"));
    state
        .pending_injections
        .insert("detached-flush".to_string(), queue);

    let started = std::time::Instant::now();
    flush_pending_injections(&state, "detached-flush");
    let returned_in = started.elapsed();
    assert!(
        returned_in < injection_clear_gap() / 2,
        "the caller must not wait out the injection's Enter gap; returned in {returned_in:?}"
    );

    // Deferred, not dropped: the same framing must still land, payload then Enter.
    for _ in 0..300 {
        if bytes.lock().unwrap().ends_with(b"\r") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
        "\u{15}wake up\r",
        "the deferred injection must be byte-identical to the inline one"
    );
    assert_eq!(
        state
            .pending_injections
            .get("detached-flush")
            .map(|queue| queue.len()),
        Some(0),
        "a delivered message must not stay queued"
    );
}

/// A silent first agent must not hold the shared injection worker while a
/// different agent receives its own queued input.
#[cfg(unix)]
#[test]
fn queued_confirmation_wait_does_not_block_another_session() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    for sid in ["slow-confirmation", "other-session"] {
        agent_session(&state, sid, SHELL_IDLE);
        state
            .session_maps
            .session_states
            .get_mut(sid)
            .unwrap()
            .agent_type = Some("codex".into());
        state
            .grid
            .vt_log_buffers
            .insert(sid.into(), Mutex::new(VtLogBuffer::new(24, 80, 1000)));
        state
            .session_maps
            .output_buffers
            .insert(sid.into(), Mutex::new(OutputRingBuffer::new(1024)));
        state
            .pending_injections
            .entry(sid.into())
            .or_default()
            .push_back(crate::state::PendingInjection::user_command(
                "explicit input",
            ));
    }
    let first_bytes = insert_recording_session(&state, "slow-confirmation");
    let second_bytes = insert_recording_session(&state, "other-session");
    flush_pending_injections(&state, "slow-confirmation");
    for _ in 0..200 {
        if first_bytes.lock().unwrap().ends_with(b"\r") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        first_bytes.lock().unwrap().ends_with(b"\r"),
        "first write reached Enter"
    );
    flush_pending_injections(&state, "other-session");
    for _ in 0..250 {
        if second_bytes.lock().unwrap().ends_with(b"\r")
            || state
                .session_maps
                .silence_states
                .get("slow-confirmation")
                .unwrap()
                .lock()
                .injection_delivery_uncertain
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        second_bytes.lock().unwrap().ends_with(b"\r"),
        "the second session must receive Enter before the first wait expires"
    );
}

#[test]
fn deliver_queues_pending_for_busy_agent() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "busy");
    let outcome = deliver_notice_to_pty(&state, "busy", "[TUIC message from lead] go");
    assert_eq!(
        outcome,
        PtyDelivery::Queued,
        "a busy composer parks the message; nothing reached the terminal"
    );
    let q = state.pending_injections.get("busy").expect("queued");
    assert_eq!(q.len(), 1);
    assert_eq!(
        q.front().map(crate::state::PendingInjection::text),
        Some("[TUIC message from lead] go")
    );
}

/// Compose enqueue on a busy agent: nothing may reach the composer, or the
/// user's queued note would steer the turn they deliberately did not interrupt.
#[cfg(unix)]
#[test]
fn enqueue_parks_command_while_agent_is_busy() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "busy");
    let bytes = insert_recording_session(&state, "busy");

    let first = enqueue_user_command(&state, "busy", "run the tests", None).expect("enqueued");
    assert_eq!((first.typed, first.queued), (false, 1));
    let second = enqueue_user_command(&state, "busy", "then push", None).expect("enqueued");
    assert_eq!((second.typed, second.queued), (false, 2));

    let queue = state.pending_injections.get("busy").expect("queue");
    assert_eq!(
        queue.iter().map(|entry| entry.text()).collect::<Vec<_>>(),
        vec!["run the tests", "then push"],
        "queued in the order the user composed them"
    );
    assert!(queue.iter().all(|entry| entry.kind() == "user_command"));
    assert_eq!(
        state
            .session_state_with_shell("busy")
            .expect("snapshot")
            .queued_commands,
        2,
        "queue depth is visible to the polling UI"
    );
    assert!(
        bytes.lock().unwrap().is_empty(),
        "a busy composer receives nothing"
    );
}

/// Regression: a silence-only idle edge leaves the queue parked; a later
/// stable Ready screen must wake it even when no second shell edge or PTY read
/// occurs. A callback writer observes the actual queue-to-PTY boundary.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn queued_codex_command_submits_when_ready_confirms_after_shell_idle() {
    struct WriteChannel(std::sync::mpsc::Sender<Vec<u8>>);

    impl std::io::Write for WriteChannel {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.send(bytes.to_vec()).expect("record PTY write");
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    tokio::time::pause();
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "codex-ready-after-idle";
    // A busy state with no hook evidence, as observed: a hook busy would
    // outrank the later shell idle and correctly hold the queue.
    agent_session(&state, sid, SHELL_BUSY);
    {
        // The recording writer uses a shell child, not the captured agent.
        // The explicitly seeded identity models a configured launch preset.
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.agent_type = Some("codex".into());
        session.agent_type_from_run_config = true;
    }
    let (writes, received) = std::sync::mpsc::channel();
    insert_session_with_writer(&state, sid, Box::new(WriteChannel(writes)), TtyMode::Raw);

    let enqueued = enqueue_user_command(&state, sid, "resume queued work", None).unwrap();
    assert_eq!((enqueued.typed, enqueued.queued), (false, 1));
    assert!(
        received.try_recv().is_err(),
        "busy turn must receive no input"
    );

    // This state sequence is observed in :9876: shell idle with
    // idle_confirmed=false, then a queued flush is deferred. The reader's
    // cached Ready verdict subsequently matures without another output chunk.
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    assert!(try_shell_transition(
        &state, sid, SHELL_BUSY, SHELL_IDLE, true
    ));
    {
        let mut silence = silence.lock();
        let forty_minutes_ago = std::time::Instant::now() - std::time::Duration::from_secs(40 * 60);
        silence.force_idle_unconfirmed();
        silence.cached_screen_activity = AgentScreenActivity::Ready;
        silence.last_output_at = forty_minutes_ago;
        silence.last_chunk_at = forty_minutes_ago;
        silence.screen_ready_pending_since = Some(forty_minutes_ago);
    }
    assert!(!should_inject_now(&state, sid));
    flush_pending_injections_blocking(&state, sid);
    assert!(received.try_recv().is_err());
    assert_eq!(queued_command_count(&state, sid), 1);

    let running = Arc::new(AtomicBool::new(true));
    spawn_silence_timer(silence, running.clone(), sid.into(), state.clone());
    tokio::task::yield_now().await;
    tokio::time::advance(SILENCE_CHECK_INTERVAL + std::time::Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    running.store(false, Ordering::Release);

    for expected in [b"\x15".as_slice(), b"resume queued work", b"\r"] {
        let actual = received
            .recv_timeout(std::time::Duration::from_secs(15))
            .expect("ready confirmation must submit queued command without a new shell edge");
        assert_eq!(actual, expected);
    }
    assert!(
        received.try_recv().is_err(),
        "the command must be submitted once"
    );
    assert_eq!(queued_command_count(&state, sid), 0);

    // A later timer tick must not replay the command after the first drain.
    let running = Arc::new(AtomicBool::new(true));
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    spawn_silence_timer(silence, running.clone(), sid.into(), state.clone());
    tokio::task::yield_now().await;
    tokio::time::advance(SILENCE_CHECK_INTERVAL + std::time::Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    running.store(false, Ordering::Release);
    assert!(received.try_recv().is_err());
    assert_eq!(queued_command_count(&state, sid), 0);
}

/// Catches: periodic Ready levels granting a fresh mail-wake budget after
/// NotStarted exhausted it on a retained user draft. Drive the real timer;
/// count reservations because refused claims correctly write no PTY bytes.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn stable_ready_ticks_do_not_rearm_not_started_mail_wake() {
    tokio::time::pause();
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "stable-ready-mail-budget";
    agent_session(&state, sid, SHELL_IDLE);
    let bytes = insert_recording_session(&state, sid);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_type_from_run_config = true;
    state.orchestrator_peers.insert(sid.to_string());
    state.push_agent_inbox(
        sid,
        crate::state::AgentMessage {
            id: "retained-result".into(),
            from_tuic_session: "child".into(),
            from_name: "worker".into(),
            content: "child result remains in inbox".into(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );
    let mut draft = InputLineBuffer::new();
    draft.feed("retained user draft");
    state
        .session_maps
        .input_buffers
        .insert(sid.into(), Mutex::new(draft));
    assert_eq!(
        route_registered_orchestrator_mail(&state, sid, "retained-result", 1),
        Some(crate::state::OrchestratorDeliveryAssignment::InboxOnly)
    );
    assert_eq!(state.orchestrator_wake_attempt_sequence(sid), 1);

    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    {
        let mut sl = silence.lock();
        sl.force_idle_unconfirmed();
        sl.cached_screen_activity = AgentScreenActivity::Ready;
        sl.screen_ready_pending_since = Some(std::time::Instant::now() - AGENT_READY_CONFIRM);
        sl.startup_settled = true;
    }
    let running = Arc::new(AtomicBool::new(true));
    spawn_silence_timer(silence.clone(), running.clone(), sid.into(), state.clone());
    tokio::task::yield_now().await;
    for tick in 0..4 {
        tokio::time::advance(SILENCE_CHECK_INTERVAL + std::time::Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert_eq!(
            state.orchestrator_wake_attempt_sequence(sid),
            2,
            "tick {tick}: only the first new Ready confirmation may retry the refused wake"
        );
        assert!(
            bytes.lock().unwrap().is_empty(),
            "a retained draft must receive no bytes"
        );
    }

    // New working evidence starts another readiness episode in the same turn.
    {
        let mut sl = silence.lock();
        sl.note_working_screen();
        sl.screen_ready_pending_since = Some(std::time::Instant::now() - AGENT_READY_CONFIRM);
    }
    tokio::time::advance(SILENCE_CHECK_INTERVAL + std::time::Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    running.store(false, Ordering::Release);
    assert_eq!(
        state.orchestrator_wake_attempt_sequence(sid),
        3,
        "a later real Ready confirmation must grant one fresh attempt"
    );
    assert!(bytes.lock().unwrap().is_empty());
    assert_eq!(
        state
            .session_maps
            .input_buffers
            .get(sid)
            .unwrap()
            .lock()
            .content(),
        "retained user draft"
    );
    assert_eq!(state.orchestrator_wake_needed_through(sid), Some(1));
}

/// agy keeps its composer and switches the hint row to `esc to cancel` while a
/// turn runs (`agy-1.5.10-trust-turn.tcap`). The child repaint after Enter,
/// rather than the master's successful write, settles it.
#[cfg(unix)]
#[test]
fn queued_working_hint_after_enter_confirms_agy() {
    struct RecordingChannel(std::sync::mpsc::Sender<Vec<u8>>);

    impl std::io::Write for RecordingChannel {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.send(bytes.to_vec()).expect("record PTY write");
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let agent_type = "agy";
    let state = crate::state::tests_support::make_test_app_state();
    let sid = format!("working-hint-{agent_type}");
    agent_session(&state, &sid, SHELL_IDLE);
    state
        .session_maps
        .session_states
        .get_mut(&sid)
        .unwrap()
        .agent_type = Some(agent_type.into());
    let mut vt = VtLogBuffer::new(24, 80, 1000);
    let rule = "\u{2500}".repeat(80);
    vt.process(format!("\x1b[21;1H{rule}\r\n>\r\n{rule}\r\n? for shortcuts").as_bytes());
    state
        .grid
        .vt_log_buffers
        .insert(sid.clone(), Mutex::new(vt));
    state
        .session_maps
        .output_buffers
        .insert(sid.clone(), Mutex::new(OutputRingBuffer::new(1024)));
    let (writes, received) = std::sync::mpsc::channel();
    insert_session_with_writer(
        &state,
        &sid,
        Box::new(RecordingChannel(writes)),
        TtyMode::Raw,
    );

    std::thread::scope(|scope| {
        scope.spawn(|| enqueue_user_command(&state, &sid, "check status", None).unwrap());
        for expected in [b"\x15".as_slice(), b"check status", b"\r"] {
            assert_eq!(
                received
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap(),
                expected
            );
        }
        let repaint = b"\x1b[24;1Hesc to cancel  ";
        state
            .grid
            .vt_log_buffers
            .get(&sid)
            .unwrap()
            .lock()
            .process(repaint);
        state
            .session_maps
            .output_buffers
            .get(&sid)
            .unwrap()
            .lock()
            .write(repaint);
    });

    assert!(
        !state
            .session_maps
            .silence_states
            .get(&sid)
            .unwrap()
            .lock()
            .injection_delivery_uncertain,
        "{agent_type} accepted the queued command once its working hint appeared"
    );
}

/// Boss's rule: a hands-free turn goes straight to the agent, even while it
/// works — the way a line typed by hand into a busy Claude Code does, which the
/// agent queues or takes mid-turn itself. The Compose queue is for something
/// else (one message, let the agent work, then the next), so the turn never
/// enters it. Parking it there until idle cost a median 103 s, max 594 s.
#[cfg(all(unix, feature = "dictation"))]
#[test]
fn a_voice_turn_to_a_busy_agent_is_written_immediately_and_never_queued() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "voice-now");
    let bytes = insert_recording_session(&state, "voice-now");

    assert_eq!(
        write_voice_turn(&state, "voice-now", "check the logs"),
        Ok(VoiceWrite::Written)
    );

    assert_eq!(
        String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
        "\u{15}check the logs\r",
        "the same framed write every delivery uses, never raw text"
    );
    assert_eq!(queued_command_count(&state, "voice-now"), 0);
    assert_eq!(
        shell_state_of(&state, "voice-now"),
        SHELL_BUSY,
        "the agent is still working; a mid-turn write must not report it idle"
    );
}

/// An idle agent takes it too, through the same claim the queue uses, and is
/// busy afterwards — the write started a turn.
#[cfg(all(unix, feature = "dictation"))]
#[test]
fn a_voice_turn_to_an_idle_agent_is_written_and_starts_a_turn() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "voice-idle", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "voice-idle");

    assert_eq!(
        write_voice_turn(&state, "voice-idle", "hello"),
        Ok(VoiceWrite::Written)
    );
    assert_eq!(
        String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
        "\u{15}hello\r"
    );
    assert_eq!(shell_state_of(&state, "voice-idle"), SHELL_BUSY);
}

/// A confident question owns the composer even mid-turn: speech aimed at the
/// agent must not answer a permission dialog.
#[cfg(all(unix, feature = "dictation"))]
#[test]
fn a_voice_turn_is_held_by_a_confident_question() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "voice-dialog");
    let bytes = insert_recording_session(&state, "voice-dialog");
    set_question_confident(&state, "voice-dialog", true);

    assert_eq!(
        write_voice_turn(&state, "voice-dialog", "yes do it"),
        Ok(VoiceWrite::Held(VoiceHold::Question))
    );
    assert!(bytes.lock().unwrap().is_empty());
    assert_eq!(
        queued_command_count(&state, "voice-dialog"),
        0,
        "held, not queued"
    );
}

/// Catches: the spoken answer to a declared question is held like the answer to a
/// dialog, or it is typed and leaves the question open.
#[cfg(all(unix, feature = "dictation"))]
#[test]
fn a_voice_turn_answers_a_declared_question() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    agent_session(&state, "voice-answer", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "voice-answer");
    let mut events = state.event_bus.subscribe();
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: "voice-answer".into(),
        parsed: serde_json::json!({"type": "question", "confident": true,
            "source": "progress-blocked", "prompt_text": "Which colour?"})
        .into(),
    });
    let mut question = || {
        while let Ok(event) = events.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
        let session = state.session_state_with_shell("voice-answer").unwrap();
        session.awaiting_input.then_some(session.question_text)
    };
    assert_eq!(question(), Some(Some("Which colour?".into())));
    assert_eq!(
        write_voice_turn(&state, "voice-answer", "blue"),
        Ok(VoiceWrite::Written)
    );
    assert_eq!(*bytes.lock().unwrap(), b"\x15blue\r");
    assert_eq!(question(), None);
}

/// A draft in the composer holds the turn: the Ctrl-U that opens every write
/// would erase what the user is typing.
#[cfg(all(unix, feature = "dictation"))]
#[test]
fn a_voice_turn_is_held_by_partial_input() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "voice-draft");
    let bytes = insert_recording_session(&state, "voice-draft");
    let mut buffer = InputLineBuffer::new();
    buffer.feed("half typed");
    state
        .session_maps
        .input_buffers
        .insert("voice-draft".to_string(), parking_lot::Mutex::new(buffer));

    assert_eq!(
        write_voice_turn(&state, "voice-draft", "spoken"),
        Ok(VoiceWrite::Held(VoiceHold::Draft))
    );
    assert!(bytes.lock().unwrap().is_empty());
    assert_eq!(shell_state_of(&state, "voice-draft"), SHELL_BUSY);
}

/// The Compose queue is not touched: a typed entry parked for the next idle
/// stays parked, in place, and a busy agent still receives nothing of it.
#[cfg(all(unix, feature = "dictation"))]
#[test]
fn a_voice_turn_leaves_the_compose_queue_alone() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "voice-compose");
    let bytes = insert_recording_session(&state, "voice-compose");
    let parked =
        enqueue_user_command(&state, "voice-compose", "run the tests", None).expect("enqueued");
    assert!(!parked.typed);

    assert_eq!(
        write_voice_turn(&state, "voice-compose", "spoken"),
        Ok(VoiceWrite::Written)
    );

    assert_eq!(
        String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
        "\u{15}spoken\r"
    );
    assert_eq!(
        list_queued_commands(&state, "voice-compose")
            .iter()
            .map(|entry| (entry.text.as_str(), entry.kind))
            .collect::<Vec<_>>(),
        vec![("run the tests", "user_command")]
    );
}

/// A write that never started is held, not lost, and leaves the agent busy:
/// releasing a claim that never took the idle atom must not invent an idle edge.
#[cfg(all(unix, feature = "dictation"))]
#[test]
fn a_mid_turn_voice_write_that_never_started_is_held_and_the_agent_stays_busy() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "voice-fail");
    insert_session_with_writer(&state, "voice-fail", Box::new(FailingWriter), TtyMode::Raw);

    assert!(matches!(
        write_voice_turn(&state, "voice-fail", "spoken"),
        Ok(VoiceWrite::Held(VoiceHold::WriteNotStarted))
    ));
    assert_eq!(shell_state_of(&state, "voice-fail"), SHELL_BUSY);
    assert!(
        !state
            .session_maps
            .silence_states
            .get("voice-fail")
            .expect("silence")
            .lock()
            .idle_confirmed(),
        "no idle evidence is restored for a turn that was never idle"
    );
    // And the claim was released: the next attempt is not refused as in flight.
    insert_recording_session(&state, "voice-fail");
    assert_eq!(
        write_voice_turn(&state, "voice-fail", "spoken"),
        Ok(VoiceWrite::Written)
    );
}

#[cfg(unix)]
#[test]
fn clear_queued_commands_preserves_peer_deliveries() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "busy");
    insert_recording_session(&state, "busy");
    enqueue_user_command(&state, "busy", "one", None).expect("enqueued");
    state.pending_injections.get_mut("busy").unwrap().push_back(
        crate::state::PendingInjection::notice("[TUIC message from lead] first peer"),
    );
    enqueue_user_command(&state, "busy", "two", None).expect("enqueued");
    state.pending_injections.get_mut("busy").unwrap().push_back(
        crate::state::PendingInjection::notice("[TUIC message from worker] second peer"),
    );

    // Clear empties the queue, server notices included. Leaving them behind is
    // what let "Clear" empty the visible list while the composer stayed blocked
    // on what was left — and a dropped wake costs nothing: the mail it points at
    // never left the inbox.
    assert_eq!(queued_command_count(&state, "busy"), 4);
    assert_eq!(clear_queued_commands(&state, "busy"), 4);
    assert_eq!(queued_command_count(&state, "busy"), 0);
    assert!(
        state
            .pending_injections
            .get("busy")
            .is_none_or(|queue| queue.is_empty())
    );
    assert_eq!(
        clear_queued_commands(&state, "busy"),
        0,
        "clearing an empty queue is a no-op, not an error"
    );
}

/// A recipient that cannot be woken must not accumulate one parked wake per
/// sender: the pointer covers the whole inbox, and every extra copy is another
/// idle window in which `submit` is rejected `queued_commands_pending`.
#[cfg(unix)]
#[test]
fn repeated_mail_to_a_busy_recipient_parks_a_single_wake() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "busy-mail");
    insert_recording_session(&state, "busy-mail");

    for _ in 0..3 {
        assert_eq!(
            deliver_notice_to_pty(&state, "busy-mail", PEER_MAIL_WAKE),
            PtyDelivery::Queued
        );
    }

    assert_eq!(
        state
            .pending_injections
            .get("busy-mail")
            .map(|queue| queue.len()),
        Some(1),
        "one pointer covers the whole inbox"
    );
}

/// The Compose panel lists what waits and deletes one entry — of every kind,
/// in delivery order. Server entries used to be invisible and untouchable here,
/// which is precisely why a single parked one could block `submit` with nothing
/// on screen to explain it.
#[cfg(unix)]
#[test]
fn list_and_remove_expose_every_parked_entry() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "busy");
    insert_recording_session(&state, "busy");
    enqueue_user_command(&state, "busy", "one", None).expect("enqueued");
    state
        .pending_injections
        .get_mut("busy")
        .unwrap()
        .push_back(crate::state::PendingInjection::notice(PEER_MAIL_WAKE));
    enqueue_user_command(&state, "busy", "two", None).expect("enqueued");

    let listed = list_queued_commands(&state, "busy");
    assert_eq!(
        listed.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
        vec!["one", PEER_MAIL_WAKE, "two"],
        "listed in delivery order, nothing hidden"
    );
    assert_eq!(
        listed.iter().map(|c| c.kind).collect::<Vec<_>>(),
        vec!["user_command", "notice", "user_command"],
        "kind is what tells a server entry from the user's own"
    );

    assert!(remove_queued_command(&state, "busy", listed[1].id));
    assert_eq!(
        list_queued_commands(&state, "busy")
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>(),
        vec!["one", "two"],
        "the blocking entry is deletable, and the rest keep their order"
    );
    assert!(
        !remove_queued_command(&state, "busy", listed[1].id),
        "removing an id that already drained is a no-op, not an error"
    );
}

/// The idle path, end to end against a real PTY: an idle agent gets the text
/// typed and submitted at once (Ctrl-U prefix, CR in a separate write), so
/// enqueueing costs nothing when there is no turn to protect.
#[cfg(unix)]
#[test]
fn enqueue_types_immediately_when_agent_is_idle() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "idle-now", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "idle-now");

    let outcome = enqueue_user_command(&state, "idle-now", "ship it", None).expect("enqueued");
    assert_eq!((outcome.typed, outcome.queued), (true, 0));
    assert_eq!(
        String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
        "\u{15}ship it\r"
    );
}

/// FIFO under the idle path: a user command enqueued behind a peer delivery
/// must not jump ahead of it. The flush types the shared head and leaves the
/// session busy, so the user command stays parked for the next idle window.
#[cfg(unix)]
#[test]
fn enqueue_never_overtakes_a_command_already_waiting() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "fifo", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "fifo");
    state
        .pending_injections
        .entry("fifo".to_string())
        .or_default()
        .push_back(crate::state::PendingInjection::notice("first"));

    let outcome = enqueue_user_command(&state, "fifo", "second", None).expect("enqueued");
    assert_eq!((outcome.typed, outcome.queued), (false, 1));
    assert_eq!(
        String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
        "\u{15}first\r",
        "the older command is the one that reached the composer"
    );
    assert_eq!(
        state
            .pending_injections
            .get("fifo")
            .expect("queue")
            .front()
            .map(crate::state::PendingInjection::text),
        Some("second")
    );
}

/// The defect this pair pins: `deliver_notice_to_managed_pty` used to return
/// `state.session_maps.sessions.contains_key(session_id)` — "the session exists", not "the
/// message was typed". Every call site read that as delivery and marked the
/// message `TerminalDispatched`, and the waiter filter hides Terminal-owned
/// messages, so a queued-but-never-typed message became invisible to
/// `agent wait` while still sitting unread in the inbox.
#[test]
fn queued_message_is_not_claimed_as_dispatched() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "busy-peer");
    let msg = "m-queued";
    assert_eq!(
        state.assign_agent_delivery("busy-peer", msg, true),
        crate::state::AgentDeliveryAssignment::Terminal
    );

    let outcome = deliver_notice_to_pty(&state, "busy-peer", "[TUIC message from lead] go");
    settle_terminal_delivery(&state, "busy-peer", msg, outcome);

    assert_eq!(outcome, PtyDelivery::Queued);
    assert_eq!(
        state.agent_delivery_owner("busy-peer", msg),
        Some(crate::state::AgentDeliveryOwner::TerminalPending),
        "still owned by the terminal — but pending, never dispatched"
    );
}

/// `settle_terminal_delivery` is the decision this fix introduced, so pin all
/// three branches directly. Driving `Typed` end-to-end would need a live PTY
/// (without one the claim path always reports `NotStarted` and requeues — see
/// `ready_prompt_delivery_attempts_and_requeues_when_pty_is_missing`), and a
/// fake PTY would only prove the fake.
#[test]
fn settle_maps_each_outcome_to_the_right_ownership() {
    let state = crate::state::tests_support::make_test_app_state();
    for (msg, outcome, expected) in [
        (
            "m-typed",
            PtyDelivery::Typed,
            Some(crate::state::AgentDeliveryOwner::TerminalDispatched),
        ),
        (
            "m-queued",
            PtyDelivery::Queued,
            Some(crate::state::AgentDeliveryOwner::TerminalPending),
        ),
        ("m-gone", PtyDelivery::Unavailable, None),
    ] {
        assert_eq!(
            state.assign_agent_delivery("peer", msg, true),
            crate::state::AgentDeliveryAssignment::Terminal
        );
        settle_terminal_delivery(&state, "peer", msg, outcome);
        assert_eq!(
            state.agent_delivery_owner("peer", msg),
            expected,
            "{outcome:?} must not claim more or less than it achieved"
        );
    }
}

#[test]
fn dead_session_reports_unavailable_and_releases_ownership() {
    let state = crate::state::tests_support::make_test_app_state();
    let msg = "m-dead";
    assert_eq!(
        state.assign_agent_delivery("ghost-peer", msg, true),
        crate::state::AgentDeliveryAssignment::Terminal
    );

    // No PTY was ever registered for this id.
    let outcome = deliver_notice_to_managed_pty(&state, "ghost-peer", "[TUIC] hi");
    settle_terminal_delivery(&state, "ghost-peer", msg, outcome);

    assert_eq!(outcome, PtyDelivery::Unavailable);
    assert_eq!(
        state.agent_delivery_owner("ghost-peer", msg),
        None,
        "ownership handed back so `agent wait` can still surface the inbox copy"
    );
}

#[test]
fn idle_flush_submits_only_one_queued_message_per_turn() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "idle", SHELL_IDLE);
    state.pending_injections.insert(
        "idle".to_string(),
        std::collections::VecDeque::from([
            crate::state::PendingInjection::notice("first"),
            crate::state::PendingInjection::notice("second"),
        ]),
    );

    flush_one_pending_as_submitted(&state, "idle");

    assert_eq!(
        state.pending_injections.get("idle").map(|queue| queue
            .iter()
            .map(|entry| entry.text().to_string())
            .collect::<Vec<_>>()),
        Some(vec!["second".to_string()]),
        "submitting the first message makes the agent busy; later messages must wait for its next idle transition"
    );
}

#[test]
fn deliver_queues_for_idle_agent_with_partial_user_input() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "typing", SHELL_IDLE);
    let mut input = crate::input_line_buffer::InputLineBuffer::new();
    input.feed("draft in progress");
    state
        .session_maps
        .input_buffers
        .insert("typing".to_string(), Mutex::new(input));

    assert!(
        !should_inject_now(&state, "typing"),
        "partial composer input must block terminal injection"
    );
    deliver_notice_to_pty(&state, "typing", "[TUIC message from child] done");
    let pending = state.pending_injections.get("typing").unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending.front().map(crate::state::PendingInjection::text),
        Some("[TUIC message from child] done")
    );
}

#[test]
fn delivery_gate_assigns_waiter_without_touching_terminal_queue() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "waiting", SHELL_IDLE);
    let lease = state.begin_agent_wait("waiting");
    state.push_agent_inbox(
        "waiting",
        crate::state::AgentMessage {
            id: "wait-owned".to_string(),
            from_tuic_session: "sender".to_string(),
            from_name: "sender".to_string(),
            content: "done".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );

    assert_eq!(
        state.assign_agent_delivery("waiting", "wait-owned", true),
        crate::state::AgentDeliveryAssignment::Waiter
    );

    assert!(
        !state.pending_injections.contains_key("waiting"),
        "active wait owns delivery; terminal injection must not be queued"
    );
    state.finish_agent_wait("waiting", lease, 0, true);
}

#[test]
fn managed_delivery_rejects_stale_agent_state_without_pty() {
    let state = crate::state::tests_support::make_test_app_state();
    busy_agent_session(&state, "vanished");

    assert_eq!(
        deliver_notice_to_managed_pty(&state, "vanished", "message"),
        PtyDelivery::Unavailable
    );
    assert!(!state.pending_injections.contains_key("vanished"));
}

#[test]
fn real_activity_invalidates_injection_rollback_ownership() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "active", SHELL_IDLE);
    let claim = claim_idle_for_injection(&state, "active").expect("claim");
    state
        .session_maps
        .silence_states
        .get("active")
        .unwrap()
        .lock()
        .note_real_activity();

    assert!(!rollback_injection_claim(&state, "active", claim));
    assert!(
        state
            .session_maps
            .shell_states
            .get("active")
            .is_some_and(|value| value.load(Ordering::Acquire) == SHELL_BUSY),
        "rollback must not erase genuine post-claim activity"
    );
}

/// Ctrl-U types nothing, and a claim requires an empty composer, so a text
/// write that fails before its first byte left the composer as it was: the
/// submission is retry-safe. Counting the text's progress from the Ctrl-U byte
/// would silently turn this into `Uncertain` and forbid the retry.
#[cfg(unix)]
#[test]
fn text_write_failing_after_ctrl_u_is_a_clean_failure_and_releases_the_claim() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "ctrl-u-then-fail", SHELL_IDLE);
    insert_session_with_writer(
        &state,
        "ctrl-u-then-fail",
        Box::new(FailsAtWrite {
            calls: 0,
            fail_at: 1,
            partial: false,
        }),
        TtyMode::Raw,
    );

    let outcome = write_agent_submission_to_pty(&state, "ctrl-u-then-fail", "retry me");

    assert!(
        matches!(outcome, AgentSubmissionWrite::Failed(ref e) if e.contains("injected PTY failure")),
        "{outcome:?}"
    );
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get("ctrl-u-then-fail")
            .map(|value| value.load(Ordering::Acquire)),
        Some(SHELL_IDLE),
        "a clean failure must hand the idle composer back for the retry"
    );
}

/// Part of the text reached the composer: a retry would type it twice.
#[cfg(unix)]
#[test]
fn partial_text_write_after_ctrl_u_is_uncertain() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "ctrl-u-then-partial", SHELL_IDLE);
    insert_session_with_writer(
        &state,
        "ctrl-u-then-partial",
        Box::new(FailsAtWrite {
            calls: 0,
            fail_at: 1,
            partial: true,
        }),
        TtyMode::Raw,
    );

    let outcome = write_agent_submission_to_pty(&state, "ctrl-u-then-partial", "retry me");

    assert!(
        matches!(outcome, AgentSubmissionWrite::Uncertain(_)),
        "{outcome:?}"
    );
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get("ctrl-u-then-partial")
            .map(|value| value.load(Ordering::Acquire)),
        Some(SHELL_BUSY),
        "an uncertain delivery keeps the claim"
    );
}

#[test]
fn uncertain_injection_preserves_busy_and_surfaces_status_flag() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "uncertain", SHELL_IDLE);
    let claim = claim_idle_for_injection(&state, "uncertain").expect("claim");
    mark_injection_uncertain(&state, "uncertain", claim);

    assert!(
        state
            .session_maps
            .shell_states
            .get("uncertain")
            .is_some_and(|value| value.load(Ordering::Acquire) == SHELL_BUSY)
    );
    assert!(
        state
            .session_maps
            .silence_states
            .get("uncertain")
            .unwrap()
            .lock()
            .injection_delivery_uncertain
    );
    assert!(!state.pending_injections.contains_key("uncertain"));
}

#[test]
fn injection_payload_single_line_is_the_text_alone() {
    // Single-line: no paste wrapper, and no Ctrl-U — that travels in its own write.
    assert_eq!(injection_payload("hello"), "hello");
}

/// Claude Code (verified live on v2.1.280) treats a long input chunk as a
/// paste. A Ctrl-U inside it is stripped as an invisible character, and Claude
/// then refuses the Enter that follows ("review and press Enter to send") —
/// a 584-char submission stayed unsent even with a 500ms Enter gap. Ctrl-U
/// must reach the child in its own read, so it goes out a real gap before the
/// text, and the text a real gap before the Enter.
///
/// Codex is the other half of the same defect (story 1163): it ingests a long
/// plain write as a paste burst and swallows an Enter that lands inside it
/// (live, 0.159.0: 1000 chars at a 200ms gap stayed in the composer). The long
/// single-line wake is therefore framed as one bracketed paste, so no gap has to
/// outlast a length-dependent ingestion time.
#[cfg(unix)]
#[test]
fn agent_submission_keeps_ctrl_u_gap_and_waits_out_short_prompt_paste_suppression() {
    // Catches: a short plain prompt needs the suppression gap, not just split writes.
    // Native 0.174.0: CR at 50.568 ms stayed in the composer; 204.459 ms submitted.
    let state = crate::state::tests_support::make_test_app_state();
    let writes = Arc::new(std::sync::Mutex::new(Vec::new()));
    insert_session_with_writer(
        &state,
        "timed-submit",
        Box::new(TimedWriter {
            writes: Arc::clone(&writes),
        }),
        TtyMode::Raw,
    );
    agent_session(&state, "timed-submit", SHELL_IDLE);
    state
        .session_maps
        .session_states
        .get_mut("timed-submit")
        .unwrap()
        .agent_type = Some("codex".into());
    let text = "Reply with OK only";

    write_agent_command_to_pty(&state, "timed-submit", text).unwrap();

    let writes = writes.lock().unwrap();
    let chunks: Vec<&[u8]> = writes.iter().map(|(_, bytes)| bytes.as_slice()).collect();
    assert_eq!(
        chunks,
        vec![b"\x15".as_slice(), text.as_bytes(), b"\r".as_slice()]
    );
    assert!(
        writes[1].0 - writes[0].0 >= std::time::Duration::from_millis(45),
        "Ctrl-U and the text must not share a read"
    );
    assert!(
        writes[2].0 - writes[1].0 >= std::time::Duration::from_millis(195),
        "the CR must wait out short prompt paste suppression"
    );

    assert_eq!(
        injection_enter_gap(Some("codex")),
        std::time::Duration::from_millis(200)
    );
    assert_eq!(
        injection_enter_gap(Some("claude")),
        std::time::Duration::from_millis(50)
    );
}

/// Critic (1163), updated by 2502: only verified long-paste adapters frame, and a verified agent gets the
/// short gap. Catches: framing leaking to an unverified agent, or an agent
/// losing its >=50ms gap (Claude swallows a CR that shares the payload's read).
#[test]
fn long_single_line_payload_framing_and_known_agent_gaps() {
    let long = "x".repeat(1000);
    for agent in [
        "agy",
        "opencode",
        "goose",
        "grok",
        "pi",
        "amp",
        "cursor",
        "droid",
        "future-agent",
    ] {
        let profile = agent_submit_profile(Some(agent));
        assert_eq!(profile.payload(&long), long, "{agent} must stay plain");
        assert!(
            profile.enter_gap() >= std::time::Duration::from_millis(50),
            "{agent} gap"
        );
    }
    assert_eq!(agent_submit_profile(None).payload(&long), long);
    assert!(agent_submit_profile(None).enter_gap() >= std::time::Duration::from_millis(50));
    let codex = agent_submit_profile(Some("codex"));
    // Astral input must cross the same scalar boundary as browser-originated input.
    let at_limit = "🚀".repeat(500);
    assert_eq!(codex.payload(&at_limit), at_limit);
    let above_limit = format!("{at_limit}🚀");
    assert_eq!(
        codex.payload(&above_limit),
        format!("\x1b[200~{above_limit}\x1b[201~")
    );
    assert_eq!(codex.payload(&long), format!("\x1b[200~{long}\x1b[201~"));
    // Short text, a slash command and a one-key answer stay plain keystrokes.
    for short in ["y", "/status", &"x".repeat(500)] {
        assert_eq!(codex.payload(short), short);
    }
    let claude = agent_submit_profile(Some("claude"));
    assert_eq!(claude.payload(&long), format!("\x1b[200~{long}\x1b[201~"));
    for short in ["y", "/status", &"x".repeat(500)] {
        assert_eq!(claude.payload(short), short);
    }
    // Catches: counting characters misses multibyte text beyond the read margin.
    let multibyte = "界".repeat(167);
    assert_eq!(
        claude.payload(&multibyte),
        format!("\x1b[200~{multibyte}\x1b[201~")
    );
    assert!(codex.enter_gap() >= std::time::Duration::from_millis(50));
}

/// Critic (1163): a human answer to a Codex question is a keypress, not prose.
/// Codex's approval/choice overlays take key events and ignore a paste event, so
/// a bracketed `y` is dropped and the following CR selects the default option.
/// Catches: `write_human_reply_to_pty` framing a short reply as a bracketed paste.
#[cfg(unix)]
#[test]
fn a_short_human_reply_to_a_codex_question_is_typed_not_pasted() {
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "codex-human-question", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "codex-human-question");
    {
        let mut session = state
            .session_maps
            .session_states
            .get_mut("codex-human-question")
            .unwrap();
        session.agent_type = Some("codex".into());
    }

    assert!(matches!(
        write_human_reply_to_pty(&state, "codex-human-question", "y"),
        AgentSubmissionWrite::Complete { .. }
    ));
    let written = bytes.lock().unwrap();
    assert!(
        !written.windows(4).any(|w| w == b"\x1b[20"),
        "a one-key answer must not be framed as a paste: {:?}",
        String::from_utf8_lossy(&written)
    );
}

// Catches: backend Claude submission drops the beginning of a long plain paste.
#[cfg(unix)]
#[test]
fn long_claude_submission_frames_the_recorded_dictation_payload() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../fixtures/agent_prompts/claude-long-dictation-2502.json"
    ))
    .unwrap();
    let text = fixture["sent"].as_str().unwrap();
    let state = crate::state::tests_support::make_test_app_state();
    agent_session(&state, "claude-long-dictation", SHELL_IDLE);
    let bytes = insert_recording_session(&state, "claude-long-dictation");
    state
        .session_maps
        .session_states
        .get_mut("claude-long-dictation")
        .unwrap()
        .agent_type = Some("claude".into());

    write_agent_command_to_pty(&state, "claude-long-dictation", text).unwrap();
    assert_eq!(
        *bytes.lock().unwrap(),
        format!("\x15\x1b[200~{text}\x1b[201~\r").as_bytes()
    );
}

#[test]
fn injection_payload_multiline_bracketed_paste() {
    // Multiline MUST ride in a bracketed paste — raw newlines prefill an
    // Ink/codex TUI without submitting; the paste-end marker makes the
    // separately-written CR a genuine Enter (story 091, verified live).
    assert_eq!(
        injection_payload("line1\nline2"),
        "\x1b[200~line1\nline2\x1b[201~"
    );
}

#[test]
fn flush_noop_while_busy() {
    // flush_pending_injections is self-guarded: a direct call against a busy
    // agent (e.g. the user-input unblock path firing while the agent already
    // went back to work) must leave the queue untouched.
    use std::collections::VecDeque;
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    busy_agent_session(&state, "busy");
    let mut q = VecDeque::new();
    q.push_back(crate::state::PendingInjection::notice("later"));
    state.pending_injections.insert("busy".to_string(), q);

    flush_pending_injections(&state, "busy");
    wait_for_injection_queue();
    assert_eq!(
        state.pending_injections.get("busy").map(|q| q.len()),
        Some(1),
        "busy agent → flush must be a no-op"
    );
}

#[test]
fn mark_session_exited_sends_single_exited_notification() {
    // F1/DATA-1: only one state_change("exited") must reach parent inbox on exit.
    // The BUSY→IDLE transition in the exit path uses notify_parent=false, so the
    // orchestrator must never see a spurious "idle" before "exited".
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let child_id = "child-exit-dedup";
    let parent_id = "parent-exit-dedup";

    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();
    let ss = crate::state::SessionState {
        agent_type: Some("claude".into()),
        ..Default::default()
    };
    state
        .session_maps
        .session_states
        .insert(child_id.to_string(), ss);
    state.session_maps.shell_states.insert(
        child_id.to_string(),
        std::sync::atomic::AtomicU8::new(SHELL_BUSY),
    );

    // Simulate exit path: transition (notify_parent=false) + mark_session_exited.
    try_shell_transition(&state, child_id, SHELL_BUSY, SHELL_IDLE, false);
    // mark_session_exited needs a sessions entry to attempt exit-code capture
    // (it's OK if there's none — it just skips the exit code).
    push_state_change_to_parent(
        &state,
        child_id,
        serde_json::json!({
            "type": "state_change",
            "state": "exited",
            "session_id": child_id,
            "exit_code": null,
        }),
    );

    let inbox = state
        .agent_inbox
        .get(parent_id)
        .expect("parent inbox must exist");
    assert_eq!(inbox.len(), 1, "inbox must have exactly one message");
    let content: serde_json::Value = serde_json::from_str(&inbox.front().unwrap().content).unwrap();
    assert_eq!(
        content["state"], "exited",
        "the single message must be 'exited'"
    );
}

/// Catches: tombstone cleanup (kill/close paths) drops `session_parent` before a
/// slow reader thread reaches `mark_session_exited`, so the parent never gets
/// the exited event (#2788-4bd6).
#[test]
fn exited_event_reaches_parent_when_tombstone_cleanup_runs_before_the_reader() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let (child_id, parent_id) = ("child-slow-reader", "parent-slow-reader");
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), parent_id.to_string());
    state.agent_inbox.entry(parent_id.to_string()).or_default();

    // Killer thread finishes first; the reader reaches EOF afterwards. A second
    // call (the panic path) must not duplicate the event.
    release_live_state(child_id, &state);
    mark_session_exited(child_id, &state);
    mark_session_exited(child_id, &state);

    let inbox = state.agent_inbox.get(parent_id).expect("parent inbox");
    let exited = inbox
        .iter()
        .filter(|m| m.content.contains("\"state\":\"exited\""))
        .count();
    assert_eq!(exited, 1, "exactly one exited event must reach the parent");
    assert!(!state.session_maps.session_parent.contains_key(child_id));
}

/// Nothing to retract must stay silent — an idle session emitting a clear
/// on every silence tick would flood the bus and every WS client with it.
#[test]
fn retraction_is_silent_when_the_session_is_not_awaiting() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    state
        .session_maps
        .session_states
        .insert("s1".to_string(), crate::state::SessionState::default());

    let mut rx = state.event_bus.subscribe();
    emit_question_cleared_if_stale(&state, "s1");
    assert!(rx.try_recv().is_err(), "idle session must emit nothing");
}

/// Catches: clearing an armed run-config identity during shell startup blocks
/// the configured agent before it has ever reached the foreground.
#[cfg(unix)]
#[test]
fn configured_agent_is_submittable_during_shell_startup_before_first_observation() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "preset-shell-startup";
    let probe =
        crate::test_support::ForegroundIdentityProbe::shell_root(state.clone(), sid, "bash");
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .seed_configured_agent(Some("claude".into()));
    assert_eq!(refresh_session_agent(&state, sid), None);
    assert!(matches!(
        write_agent_submission_to_pty(&state, sid, "start task"),
        AgentSubmissionWrite::Complete { .. }
    ));
    assert_eq!(*probe.bytes.lock().unwrap(), b"\x15start task\r");
}

/// Catches: a configured preset stays permanently armed after its agent was
/// observed, letting unattended submit/mail type into the shell after exit.
#[cfg(unix)]
#[test]
fn configured_agent_seen_then_exited_to_shell_is_not_submittable_or_wakeable() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "preset-agent-exit";
    let agent =
        crate::test_support::ForegroundIdentityProbe::shell_parent(state.clone(), sid, "claude");
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .seed_configured_agent(Some("claude".into()));
    assert_eq!(
        refresh_session_agent(&state, sid).as_deref(),
        Some("claude")
    );
    let seen = state.session_maps.session_states.get(sid).unwrap().clone();
    assert!(seen.agent_foreground_observed);
    drop(agent);
    let shell =
        crate::test_support::ForegroundIdentityProbe::shell_root(state.clone(), sid, "bash");
    // Replace only the test PTY child; carry the same production identity state.
    state.session_maps.session_states.insert(sid.into(), seen);
    assert_eq!(refresh_session_agent(&state, sid), None);
    assert_eq!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .agent_type,
        None
    );
    assert!(matches!(
        write_agent_submission_to_pty(&state, sid, "unsafe shell command"),
        AgentSubmissionWrite::Rejected {
            reason: "not_managed_agent",
            ..
        }
    ));
    assert!(!should_inject_now(&state, sid));
    assert!(shell.bytes.lock().unwrap().is_empty());
}

/// Catches: treating an unclassified startup helper as unseen leaves the preset
/// armed forever, allowing unattended submission into its returned shell.
/// Early disarming is the intentional safe trade-off for direnv/nvm hooks.
#[cfg(unix)]
#[test]
fn non_shell_startup_helper_disarms_preset_and_refuses_submit_after_shell_return() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "preset-startup-helper";
    let helper =
        crate::test_support::ForegroundIdentityProbe::shell_parent(state.clone(), sid, "direnv");
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .seed_configured_agent(Some("claude".into()));
    assert_eq!(
        refresh_session_agent(&state, sid).as_deref(),
        Some("claude")
    );
    let seen = state.session_maps.session_states.get(sid).unwrap().clone();
    assert!(seen.agent_foreground_observed);
    drop(helper);
    let shell =
        crate::test_support::ForegroundIdentityProbe::shell_root(state.clone(), sid, "bash");
    state.session_maps.session_states.insert(sid.into(), seen);
    assert_eq!(refresh_session_agent(&state, sid), None);
    assert!(matches!(
        write_agent_submission_to_pty(&state, sid, "unsafe shell command"),
        AgentSubmissionWrite::Rejected {
            reason: "not_managed_agent",
            ..
        }
    ));
    assert!(!should_inject_now(&state, sid));
    assert!(shell.bytes.lock().unwrap().is_empty());
}

/// Catches: a shell absent from a basename allowlist retains a discovered agent
/// forever. The root process identity must revoke for every shell spelling.
#[cfg(unix)]
#[test]
fn shell_root_identity_revokes_agent_for_ash_and_renamed_shell() {
    // Linux /proc/comm exposes at most 15 bytes. Keep the real executable's
    // arbitrary name within that limit so setup waits for an observable name.
    for name in ["ash", "renamed-shell"] {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let sid = "unlisted-root-shell";
        let probe =
            crate::test_support::ForegroundIdentityProbe::shell_root(state.clone(), sid, name);
        state
            .session_maps
            .session_states
            .get_mut(sid)
            .unwrap()
            .agent_type = Some("claude".into());
        assert_eq!(refresh_session_agent(&state, sid), None);
        assert!(!should_inject_now(&state, sid));
        assert!(matches!(
            write_agent_submission_to_pty(&state, sid, "unsafe"),
            AgentSubmissionWrite::Rejected {
                reason: "not_managed_agent",
                ..
            }
        ));
        assert!(probe.bytes.lock().unwrap().is_empty());
    }
}

/// Catches: a nested shell opened by a direct agent revokes its identity, or
/// receives an unattended task/mail wake intended for the parent agent.
#[cfg(unix)]
#[test]
fn direct_agent_nested_subshell_holds_input_without_revoking_identity() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "direct-agent-nested-shell";
    let mut probe = crate::test_support::ForegroundIdentityProbe::bash_wrapper(
        state.clone(),
        sid,
        crate::state::SpawnRootRole::DirectProgram,
    );
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .seed_configured_agent(Some("claude".into()));
    assert_eq!(
        refresh_session_agent(&state, sid).as_deref(),
        Some("claude")
    );
    assert_eq!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .agent_type
            .as_deref(),
        Some("claude")
    );
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("working")
    );
    assert!(!should_inject_now(&state, sid));
    assert!(matches!(
        write_agent_submission_to_pty(&state, sid, "unsafe child input"),
        AgentSubmissionWrite::Rejected {
            reason: "agent_not_ready",
            ..
        }
    ));
    assert!(probe.bytes.lock().unwrap().is_empty());
    probe.return_to_root();
    assert_eq!(
        refresh_session_agent(&state, sid).as_deref(),
        Some("claude")
    );
    assert!(should_inject_now(&state, sid));
}

/// Catches: a mirrored/legacy session with no authoritative spawn role permits
/// unattended input using a configured agent identity alone.
#[cfg(unix)]
#[test]
fn unknown_spawn_root_role_refuses_submit_and_mail_wake() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "missing-root-role";
    let _probe = crate::test_support::ForegroundIdentityProbe::new(state.clone(), sid, "claude");
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_type = Some("claude".into());
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .spawn_root_role = crate::state::SpawnRootRole::Unknown;
    assert!(!should_inject_now(&state, sid));
    assert!(matches!(
        write_agent_submission_to_pty(&state, sid, "unsafe"),
        AgentSubmissionWrite::Rejected {
            reason: "agent_not_ready",
            ..
        }
    ));
}

/// Catches: an agent exec'd into the shell root leaves live agent identity and
/// a mail/submit target behind after its process exits instead of a shell return.
#[cfg(unix)]
#[tokio::test]
async fn exec_root_agent_exit_clears_identity_and_refuses_submit_and_mail() {
    use std::io::Write;
    let phase = Arc::new(std::sync::Mutex::new("constructing app state"));
    let watched_phase = Arc::clone(&phase);
    let (finished, waiting) = std::sync::mpsc::channel::<()>();
    let stall_note = std::thread::spawn(move || {
        if matches!(
            waiting.recv_timeout(std::time::Duration::from_secs(20)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            eprintln!(
                "exec-root exit test still in phase after 20 s: {}",
                *watched_phase.lock().unwrap()
            );
        }
    });
    let set_phase = |value| *phase.lock().unwrap() = value;
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "exec-root-agent-exit";
    set_phase("starting foreground identity probe");
    let _probe =
        crate::test_support::ForegroundIdentityProbe::shell_root(state.clone(), sid, "claude");
    set_phase("refreshing foreground identity");
    assert_eq!(
        refresh_session_agent(&state, sid).as_deref(),
        Some("claude")
    );
    assert_eq!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .agent_type
            .as_deref(),
        Some("claude")
    );
    set_phase("checking live submission readiness");
    assert!(
        should_inject_now(&state, sid),
        "the live exec'd agent must receive input"
    );
    set_phase("starting accumulator and native reader");
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    _probe.start_reader();
    // The probe's actual cat image exits normally on terminal EOF. The recorded
    // writer remains untouched; use its native master solely to end our process.
    set_phase("writing native terminal EOF");
    {
        let entry = state.session_maps.sessions.get(sid).unwrap();
        let session = entry.lock();
        session
            .master
            .take_writer()
            .unwrap()
            .write_all(b"\x04")
            .unwrap();
    }
    // Do not wait for the child while holding the session mutex: the native
    // reader needs that lock before it can drain macOS PTY output and see EOF.
    // Native reader EOF now owns lifecycle publication and process cleanup.
    set_phase("waiting for native exit and session-state removal");
    while state.session_maps.session_states.contains_key(sid)
        || state.session_maps.sessions.contains_key(sid)
    {
        tokio::task::yield_now().await;
    }
    set_phase("checking post-exit input rejection");
    assert_eq!(refresh_session_agent(&state, sid), None);
    assert!(!should_inject_now(&state, sid));
    assert!(matches!(
        write_agent_submission_to_pty(&state, sid, "unsafe"),
        AgentSubmissionWrite::Rejected {
            reason: "session_not_found",
            ..
        }
    ));
    drop(finished);
    stall_note.join().unwrap();
}

/// Catches: concurrent retries both append, or identical text with a new key is discarded.
#[cfg(unix)]
#[test]
fn queue_idempotency_concurrent_retries_preserve_distinct_jobs_and_sessions() {
    let state = crate::state::tests_support::make_test_app_state();
    for sid in ["keyed-one", "keyed-two"] {
        busy_agent_session(&state, sid);
        insert_recording_session(&state, sid);
    }
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let state = &state;
            scope.spawn(move || {
                let receipt =
                    enqueue_user_command(state, "keyed-one", "wake", Some("job-1")).unwrap();
                assert!(receipt.accepted);
            });
        }
    });
    enqueue_user_command(&state, "keyed-one", "wake", Some("job-2")).unwrap();
    enqueue_user_command(&state, "keyed-two", "wake", Some("job-1")).unwrap();
    enqueue_user_command(&state, "keyed-one", "wake", None).unwrap();
    enqueue_user_command(&state, "keyed-one", "wake", None).unwrap();
    assert_eq!(list_queued_commands(&state, "keyed-one").len(), 4);
    assert_eq!(list_queued_commands(&state, "keyed-two").len(), 1);
}

/// Catches: invalid keys reserve acceptance, and old keys remain forever rather than bounded.
#[cfg(unix)]
#[test]
fn queue_idempotency_validates_keys_and_bounds_recent_acceptance() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "key-bounds";
    busy_agent_session(&state, sid);
    insert_recording_session(&state, sid);
    for key in [String::new(), "x".repeat(129)] {
        assert!(enqueue_user_command(&state, sid, "wake", Some(&key)).is_err());
    }
    assert!(list_queued_commands(&state, sid).is_empty());
    for n in 0..129 {
        enqueue_user_command(&state, sid, "wake", Some(&format!("job-{n}"))).unwrap();
        clear_queued_commands(&state, sid);
    }
    // Most recent acceptance remains known even after cancellation.
    enqueue_user_command(&state, sid, "wake", Some("job-128")).unwrap();
    assert!(list_queued_commands(&state, sid).is_empty());
    // The oldest falls outside the documented 128-key window.
    enqueue_user_command(&state, sid, "wake", Some("job-0")).unwrap();
    assert_eq!(list_queued_commands(&state, sid).len(), 1);
}

#[cfg(unix)]
mod submit_confirmation {
    //! Submit-confirmation gaps found by the 1423 path audit. Each test names the
    //! plausible bug it catches; none depends on how the fix is built, only on what a
    //! caller or the user observes (toast, uncertainty flag, number of Enters).
    use super::*;
    use crate::state::VtLogBuffer;
    use crate::test_support::{agent_session, insert_recording_session};
    use parking_lot::Mutex;

    const CODEX_READY: &[u8] = b"\x1b[22;1H\xe2\x80\xba Ask Codex to do anything";

    /// An idle agent session with a recording PTY, a VT screen holding `screen`
    /// and an output ring, as the queued-delivery tests build it.
    fn idle_agent(
        agent_type: &str,
        sid: &str,
        screen: &[u8],
    ) -> (
        std::sync::Arc<AppState>,
        std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    ) {
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        agent_session(&state, sid, SHELL_IDLE);
        state
            .session_maps
            .session_states
            .get_mut(sid)
            .unwrap()
            .agent_type = Some(agent_type.into());
        let mut vt = VtLogBuffer::new(24, 80, 1000);
        vt.process(screen);
        state.grid.vt_log_buffers.insert(sid.into(), Mutex::new(vt));
        state
            .session_maps
            .output_buffers
            .insert(sid.into(), Mutex::new(OutputRingBuffer::new(1 << 16)));
        let bytes = insert_recording_session(&state, sid);
        (state, bytes)
    }

    /// Block until the injection's final Enter has reached the PTY.
    fn wait_for_enter(bytes: &std::sync::Mutex<Vec<u8>>) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while bytes.lock().unwrap().last() != Some(&b'\r') {
            assert!(
                std::time::Instant::now() < deadline,
                "injection never wrote Enter"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn confirmation_toasts(alerts: &mut crate::app_event_bus::AppEventReceiver) -> usize {
        std::iter::from_fn(|| alerts.try_recv().ok())
            .filter(|event| {
                matches!(event, crate::state::AppEvent::McpToast { title, .. }
                    if title == "Agent input was not confirmed")
            })
            .count()
    }

    fn enters(bytes: &std::sync::Mutex<Vec<u8>>) -> usize {
        bytes
            .lock()
            .unwrap()
            .iter()
            .map(|&b| usize::from(b == b'\r'))
            .sum()
    }

    /// Catches: confirmation that reads only the CURRENT screen. Codex accepts the
    /// lifecycle wake, shows Working and finishes before the poller looks (fast turn,
    /// or a Mac busy with a build): the screen is Ready again and a real submission
    /// is reported as "not confirmed".
    #[cfg(unix)]
    #[test]
    fn queued_codex_turn_that_already_finished_when_polled_is_confirmed() {
        let sid = "critic-codex-finished-turn";
        let (state, bytes) = idle_agent("codex", sid, CODEX_READY);
        let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
        let mut alerts = state.event_bus.subscribe();

        std::thread::scope(|scope| {
            scope.spawn(|| enqueue_user_command(&state, sid, "wake the agent", None).unwrap());
            wait_for_enter(&bytes);
            let mut reader = ChunkProcessor::new(None, None);
            reader.process_chunk(
                "\x1b[21;1H\u{2022} Working (1s \u{2022} esc to interrupt)",
                &silence,
                sid,
                &state,
            );
            reader.process_chunk(
                "\x1b[21;1H\x1b[2K\x1b[22;1H\x1b[2K\u{203a} Ask Codex to do anything",
                &silence,
                sid,
                &state,
            );
        });

        assert_eq!(confirmation_toasts(&mut alerts), 0, "false failure toast");
        assert!(!silence.lock().injection_delivery_uncertain);
        assert_eq!(
            enters(&bytes),
            1,
            "a turn that ran must not get a second Enter"
        );
    }

    /// Catches: the first prompt of a spawned Codex typed into the composer that
    /// Codex draws while it still loads, which ends in "Agent input was not
    /// confirmed" for a prompt that Codex accepts later (#3836-a7d9).
    #[cfg(unix)]
    #[test]
    fn first_codex_prompt_waits_for_the_first_state_report() {
        replay_first_codex_prompt("codex-first-prompt-3836", false);
    }

    /// Catches: the 30-second delivery warning ends the wait while a startup dialog
    /// is open, so the prompt is typed when the dialog closes, before the first
    /// report of Codex, and is lost (#3851-e996).
    #[cfg(unix)]
    #[test]
    fn first_codex_prompt_waits_for_the_state_report_after_a_startup_dialog() {
        replay_first_codex_prompt("codex-first-prompt-3851", true);
    }

    #[cfg(unix)]
    fn replay_first_codex_prompt(sid: &str, after_dialog: bool) {
        let (state, bytes) = idle_agent("codex", sid, b"");
        let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
        let mut alerts = state.event_bus.subscribe();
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
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
            "codex-0.169-stop-hook-continuation-3160.tcap",
        ))
        .unwrap();
        let output: Vec<String> = capture
            .records
            .iter()
            .filter(|record| record.direction == crate::pty_capture::CaptureDirection::Output)
            .map(|record| String::from_utf8_lossy(&record.data).into_owned())
            .collect();
        let first = |report: &str| {
            output
                .iter()
                .position(|chunk| chunk.contains(report))
                .expect("recorded report")
        };
        let idle = first("\x1b]7501;state=idle");
        let working = first("\x1b]7501;state=working");
        assert!(idle < working);

        // The composer is on screen, but Codex has reported nothing yet.
        let (rows, cols) = capture.geometry.unwrap();
        {
            let grid = state.grid.vt_log_buffers.get(sid).unwrap();
            let mut vt = grid.lock();
            vt.resize(rows, cols);
            for chunk in &output[..idle] {
                vt.process(chunk.as_bytes());
            }
            assert_eq!(
                detect_agent_screen_activity(Some("codex"), &vt.screen_rows()),
                AgentScreenActivity::Ready
            );
        }
        if after_dialog {
            state
                .managed_first_run
                .insert(sid.into(), crate::state::ManagedFirstRun::default());
            silence.lock().cached_screen_activity = AgentScreenActivity::Ready;
            {
                let mut pending = state.pending_initial_prompts.get_mut(sid).unwrap();
                pending.notified = true;
                pending.dialog = crate::state::StartupDialogHold::Open;
            }
            first_turn::watch_startup_screen(&state, sid);
            flush_pending_injections_blocking(&state, sid);
            assert_eq!(String::from_utf8_lossy(&bytes.lock().unwrap()), "");
            // The composer is stable again; only the report is missing.
            state.pending_initial_prompts.get_mut(sid).unwrap().dialog =
                crate::state::StartupDialogHold::ClosedAt(
                    std::time::Instant::now() - 2 * AGENT_READY_CONFIRM,
                );
        }
        flush_pending_injections_blocking(&state, sid);
        assert_eq!(String::from_utf8_lossy(&bytes.lock().unwrap()), "");
        assert_eq!(queued_command_count(&state, sid), 1);

        let mut reader = ChunkProcessor::new(None, None);
        reader.process_chunk(&output[idle], &silence, sid, &state);
        std::thread::scope(|scope| {
            scope.spawn(|| flush_pending_injections_blocking(&state, sid));
            wait_for_enter(&bytes);
            reader.process_chunk(&output[working], &silence, sid, &state);
        });
        let written = String::from_utf8_lossy(&bytes.lock().unwrap()).into_owned();
        assert_eq!(written.matches("do the task").count(), 1, "{written:?}");
        assert_eq!(confirmation_toasts(&mut alerts), 0, "false failure toast");
        assert!(!state.pending_initial_prompts.contains_key(sid));
    }

    /// Catches: a wrapped status line makes the ready composer of a Codex child look
    /// like an unread startup screen, so its first prompt is never typed and a false
    /// question appears (#3869-8477).
    #[cfg(unix)]
    #[test]
    fn first_codex_prompt_is_typed_above_a_wrapped_footer() {
        let three_rows = json_fixture_rows("codex-0.180.0-three-row-footer-3869.json");
        type_first_prompt_after_idle_report("codex", &three_rows);
        type_first_prompt_after_idle_report("codex", &with_a_fourth_footer_row(&three_rows));
    }

    /// Catches: a ready composer that the OpenCode adapter does not read counts as a
    /// startup dialog, so the first prompt is refused after the idle report and a
    /// false question appears (#3872-991a).
    #[cfg(unix)]
    #[test]
    fn first_opencode_prompt_is_typed_when_its_composer_is_not_read() {
        let mut rows = json_fixture_rows("opencode-2.5.1-mini-composer-3872.json");
        // Constructed: a status row that the adapter does not read.
        *rows.last_mut().unwrap() = "Build · m1 · Fake · ctrl+p".to_owned();
        type_first_prompt_after_idle_report("opencode", &rows);
    }

    /// A quiet child of `agent` whose screen `rows` show a ready composer: no
    /// question, and the queued first prompt is typed once after an idle report.
    #[cfg(unix)]
    fn type_first_prompt_after_idle_report(agent: &str, rows: &[String]) {
        let sid = "first-prompt-after-idle-report";
        let (state, bytes) = idle_agent(agent, sid, b"");
        let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
        let mut events = state.event_bus.subscribe();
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
        let screen = {
            let grid = state.grid.vt_log_buffers.get(sid).unwrap();
            let mut vt = grid.lock();
            vt.resize(24, 132);
            vt.process(format!("\x1b[2J\x1b[H{}", rows.join("\r\n")).as_bytes());
            vt.screen_rows()
        };
        {
            let mut silence = silence.lock();
            silence.cached_screen_activity = detect_agent_screen_activity(Some(agent), &screen);
            silence.last_output_at = std::time::Instant::now() - SILENCE_QUESTION_THRESHOLD;
        }

        first_turn::watch_startup_screen(&state, sid);

        let mut reader = ChunkProcessor::new(None, None);
        reader.process_chunk(
            &format!("\x1b]7501;state=idle:app={agent}\x1b\\"),
            &silence,
            sid,
            &state,
        );
        std::thread::scope(|scope| {
            scope.spawn(|| flush_pending_injections_blocking(&state, sid));
            wait_for_enter(&bytes);
            reader.process_chunk(
                &format!("\x1b]7501;state=working:app={agent}\x1b\\"),
                &silence,
                sid,
                &state,
            );
        });
        let written = String::from_utf8_lossy(&bytes.lock().unwrap()).into_owned();
        assert_eq!(written.matches("do the task").count(), 1, "{written:?}");
        assert!(!state.pending_initial_prompts.contains_key(sid));
        let questions: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| match event {
                crate::state::AppEvent::PtyParsed { parsed, .. }
                    if parsed["type"] == "question" =>
                {
                    Some(parsed["prompt_text"].to_string())
                }
                _ => None,
            })
            .collect();
        assert_eq!(questions, Vec::<String>::new());
    }

    /// Catches: a Codex that never reports its state waits 30 seconds for its first
    /// prompt, or a Codex that reports does not wait (#3836-a7d9).
    #[test]
    fn only_a_codex_that_reports_its_state_holds_the_first_prompt() {
        let held = [
            "codex-0.159-long-brief-swallowed-enter.tcap",
            "codex-headless-short-20261008.tcap", // 0.160.0
            "codex-enforced-open-2075.tcap",      // 0.162.1
            "codex-enforced-hook-idle-2075.tcap", // 0.163.0
            "codex-0.169-stop-hook-continuation-3160.tcap",
            "codex-0.180.0-login-rejected-3780.tcap",
        ]
        .map(|name| {
            let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(name)).unwrap();
            let (rows, cols) = capture.geometry.unwrap_or((41, 128));
            let mut vt = VtLogBuffer::new(rows, cols, 1000);
            let banner = capture
                .records
                .iter()
                .filter(|record| record.direction == crate::pty_capture::CaptureDirection::Output)
                .find_map(|record| {
                    vt.process(&record.data);
                    let screen = vt.screen_rows();
                    screen
                        .iter()
                        .any(|row| row.contains("OpenAI Codex"))
                        .then_some(screen)
                })
                .expect("recorded start banner");
            codex_banner_reports_start(&banner)
        });
        assert_eq!(held, [false, false, false, true, true, true]);
    }

    /// Catches: a Claude hook busy that is gone again (Stop hook ran) before the
    /// poller reads `busy_source_is("hook-busy")`. The pair arrives in one chunk so
    /// the test does not race the poller. The idle hook is the recorded busy hook
    /// with only its state word changed; the framing is the recorded one.
    #[cfg(unix)]
    #[test]
    fn queued_claude_turn_whose_hook_busy_already_ended_is_confirmed() {
        let sid = "critic-claude-finished-turn";
        let (state, bytes) = idle_agent("claude", sid, b"");
        let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
        let mut alerts = state.event_bus.subscribe();
        let capture = String::from_utf8(
            std::fs::read(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/fixtures/agent_prompts/claude-hooked-missing-question-20260921.raw"
            ))
            .expect("recorded Claude hook stream"),
        )
        .expect("UTF-8");
        let busy = capture.find("state=busy").expect("captured busy hook");
        let start = capture[..busy].rfind('\x1b').expect("hook start");
        let end = busy + capture[busy..].find("\x1b\\").expect("hook end") + 2;
        let busy_hook = &capture[start..end];
        let idle_hook = busy_hook.replacen("state=busy", "state=idle", 1);
        let both = format!("{busy_hook}{idle_hook}");

        std::thread::scope(|scope| {
            scope.spawn(|| enqueue_user_command(&state, sid, "wake the agent", None).unwrap());
            wait_for_enter(&bytes);
            let mut reader = ChunkProcessor::new(None, None);
            reader.process_chunk(&both, &silence, sid, &state);
        });

        assert_eq!(confirmation_toasts(&mut alerts), 0, "false failure toast");
        assert!(!silence.lock().injection_delivery_uncertain);
    }

    /// Boss decision A (2026-10-04): lifecycle notices, mail wakes and voice are
    /// write-only; the inbox copy covers a lost Enter. Replaces the round-1 critic
    /// test `notice_to_idle_codex_that_never_reacts_is_uncertain`.
    ///
    /// Catches: a notice to a silent agent holding the shared injection worker for
    /// the confirmation wait, then flagging Uncertain and raising the false
    /// "Agent input was not confirmed" toast.
    #[cfg(unix)]
    #[test]
    fn notice_to_silent_agent_is_written_once_without_waiting_for_confirmation() {
        let sid = "critic-notice-silent-ego";
        let (state, bytes) = idle_agent("ego", sid, b"");
        let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
        let mut alerts = state.event_bus.subscribe();

        deliver_notice_to_managed_pty(&state, sid, "[TUIC] child agent 5d0dbc39 is now idle");

        assert_eq!(enters(&bytes), 1, "written once, no retry Enter");
        assert!(
            !silence.lock().injection_delivery_uncertain,
            "a notice is write-only: silence is not an uncertain delivery"
        );
        assert_eq!(confirmation_toasts(&mut alerts), 0, "no toast for a notice");
    }

    /// Catches: `composer_retains_text` matching the submitted text anywhere on the
    /// screen. Once Codex has accepted the turn its transcript echoes `› <text>`
    /// above an EMPTY composer; reading that echo as "still in the composer" sends a
    /// second bare Enter into a live agent, the duplicate submission the toast text
    /// warns about.
    #[cfg(unix)]
    #[test]
    fn codex_transcript_echo_above_empty_composer_gets_no_second_enter() {
        let sid = "critic-codex-transcript-echo";
        let (state, bytes) = idle_agent("codex", sid, CODEX_READY);
        let silence = state.session_maps.silence_states.get(sid).unwrap().clone();

        std::thread::scope(|scope| {
            scope.spawn(|| enqueue_user_command(&state, sid, "wake the agent", None).unwrap());
            wait_for_enter(&bytes);
            let mut reader = ChunkProcessor::new(None, None);
            reader.process_chunk(
                "\x1b[2J\x1b[10;1H\u{203a} wake the agent\x1b[22;1H\u{203a} Ask Codex to do anything",
                &silence,
                sid,
                &state,
            );
        });

        assert_eq!(
            enters(&bytes),
            1,
            "text in the transcript is not text in the composer"
        );
    }
}

#[cfg(unix)]
mod injection_fairness {
    //! Round-2 critic cases for 1423: what the shared injection worker costs other
    //! sessions now that notices wait for submit confirmation.
    use super::*;
    use crate::state::VtLogBuffer;
    use crate::test_support::{agent_session, insert_recording_session};
    use parking_lot::Mutex;

    /// Catches: a lifecycle/mail notice to a SILENT agent parking the single FIFO
    /// `tuic-injection` thread for the whole confirmation window (6 s for Codex and
    /// Claude). Every other session's notice, queued behind it on the same worker,
    /// is then late by that window; `flush_pending_injections` already moved to a
    /// worker per session for this reason.
    #[cfg(unix)]
    #[test]
    fn silent_agent_notice_does_not_hold_the_shared_injection_worker() {
        let sid = "critic2-silent-ego-parent";
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        agent_session(&state, sid, SHELL_IDLE);
        state
            .session_maps
            .session_states
            .get_mut(sid)
            .unwrap()
            .agent_type = Some("ego".into());
        let vt = VtLogBuffer::new(24, 80, 1000);
        state.grid.vt_log_buffers.insert(sid.into(), Mutex::new(vt));
        state
            .session_maps
            .output_buffers
            .insert(sid.into(), Mutex::new(OutputRingBuffer::new(1 << 16)));
        let bytes = insert_recording_session(&state, sid);

        let worker_state = std::sync::Arc::clone(&state);
        spawn_injection_job(move || {
            let _ = deliver_notice_to_managed_pty(&worker_state, sid, "[TUIC] child is now idle");
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while bytes.lock().unwrap().last() != Some(&b'\r') {
            assert!(
                std::time::Instant::now() < deadline,
                "notice never wrote Enter"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let started = std::time::Instant::now();
        wait_for_injection_queue();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "another session's job waited {:?} behind a silent agent's confirmation window",
            started.elapsed()
        );
    }
}

// Catches: the live Claude redraw contains choices but the chunk pipeline loses them.
#[test]
fn recorded_claude_turn_publishes_retained_choices_once() {
    let capture = crate::pty_capture::decode_capture(include_bytes!(
        "../../../src/components/Terminal/__tests__/fixtures/claude-choices-1873.tcap"
    ))
    .unwrap();
    let sid = "claude-choices-1873";
    let (state, silence) = chunk_trace_state(sid);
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
        .resize(29, 73);
    silence.lock().startup_settled = true;
    let mut events = state.event_bus.subscribe();
    let mut choices = Vec::new();
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escape = EscapeAwareBuffer::new();
    for record in capture.records {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        let data = utf8.push(&record.data);
        let data = escape.push(&data);
        let clean: &str = &data;
        processor.process_chunk(clean, &silence, sid, &state);
        while let Ok(event) = events.try_recv() {
            if let crate::state::AppEvent::PtyParsed { parsed, .. } = event
                && parsed["type"] == "suggest"
            {
                choices.push(parsed["items"].clone());
            }
        }
    }
    assert!(try_shell_transition(
        &state, sid, SHELL_BUSY, SHELL_IDLE, true
    ));
    emit_pending_suggest_if_idle(&state, &silence, sid);
    emit_pending_suggest_if_idle(&state, &silence, sid);
    while let Ok(event) = events.try_recv() {
        if let crate::state::AppEvent::PtyParsed { parsed, .. } = event
            && parsed["type"] == "suggest"
        {
            choices.push(parsed["items"].clone());
        }
    }
    assert_eq!(
        choices,
        vec![serde_json::json!([
            "Inspect mapping",
            "Verify chips",
            "Finish capture"
        ])],
        "recorded Claude choices must publish once after settlement"
    );
}

/// Catches: a draft typed after the plugin's empty read gets cleared by Ctrl-U.
#[cfg(unix)]
#[test]
fn guarded_keepalive_preserves_a_draft_that_arrives_before_submission() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "guarded-draft";
    let written = insert_recording_session(&state, sid);
    agent_session(&state, sid, SHELL_IDLE);
    assert!(!has_partial_user_input(&state, sid));
    crate::mcp_http::session::write_pty_input(&state, sid, "  unsent draft  ").unwrap();
    assert!(!send_agent_input_if_empty_blocking(&state, sid, "[noop]").unwrap());
    assert_eq!(*written.lock().unwrap(), b"  unsent draft  ");
    assert_eq!(
        state
            .session_maps
            .input_buffers
            .get(sid)
            .unwrap()
            .lock()
            .content(),
        "  unsent draft  "
    );
}

/// Catches: a non-confident awaiting question bypasses the automated submission gate.
#[cfg(unix)]
#[test]
fn guarded_keepalive_refuses_awaiting_and_busy_sessions() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "guarded-awaiting";
    let written = insert_recording_session(&state, sid);
    agent_session(&state, sid, SHELL_IDLE);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .awaiting_input = true;
    assert!(!send_agent_input_if_empty_blocking(&state, sid, "[noop]").unwrap());
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .awaiting_input = false;
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(SHELL_BUSY, Ordering::Relaxed);
    assert!(!send_agent_input_if_empty_blocking(&state, sid, "[noop]").unwrap());
    assert!(written.lock().unwrap().is_empty());
}

/// Catches: raw user input splices into either scheduling gap and gets submitted as keepalive.
#[cfg(unix)]
#[test]
fn guarded_keepalive_serializes_user_input_through_bookkeeping() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "guarded-interleave";
    let written = insert_recording_session(&state, sid);
    agent_session(&state, sid, SHELL_IDLE);
    let transaction = state.input_transaction(sid);
    let guard = transaction.lock();
    let other = Arc::clone(&state);
    let worker =
        std::thread::spawn(move || crate::mcp_http::session::write_pty_input(&other, sid, "draft"));
    assert!(send_agent_input_if_empty_blocking(&state, sid, "[noop]").unwrap());
    drop(guard);
    worker.join().unwrap().unwrap();
    assert_eq!(*written.lock().unwrap(), b"\x15[noop]\rdraft");
    assert_eq!(
        state
            .session_maps
            .input_buffers
            .get(sid)
            .unwrap()
            .lock()
            .content(),
        "draft"
    );
}

/// Catches: a progress-tool wait defers the user's queued answer until manual send.
#[cfg(unix)]
#[test]
fn queued_user_reply_resumes_progress_blocked_in_fifo_order() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "progress-blocked-reply";
    busy_agent_session(&state, sid);
    // Isolate queue policy from Claude/Codex acknowledgement parsing. The
    // legacy-write profile makes this recording writer the delivery boundary.
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_type = Some("amp".into());
    let bytes = insert_recording_session(&state, sid);
    crate::state::tests_support::apply_replay_event(
        &state,
        &crate::state::AppEvent::PtyParsed {
            session_id: sid.into(),
            parsed: serde_json::json!({
                "type": "question", "confident": true,
                "source": "progress-blocked", "prompt_text": "Which next step?"
            })
            .into(),
        },
    );
    for text in ["first answer", "second answer", "third answer"] {
        enqueue_user_command(&state, sid, text, None).unwrap();
    }
    assert!(
        bytes.lock().unwrap().is_empty(),
        "busy still protects the turn"
    );
    let mut events = state.event_bus.subscribe();
    let mut expected = String::new();
    for (index, text) in ["first answer", "second answer", "third answer"]
        .iter()
        .enumerate()
    {
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .store(SHELL_IDLE, Ordering::Release);
        state
            .session_maps
            .silence_states
            .get(sid)
            .unwrap()
            .lock()
            .confirm_idle();
        flush_pending_injections_blocking(&state, sid);
        expected.push_str(&format!("\u{15}{text}\r"));
        assert_eq!(
            String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
            expected,
            "queued answer must reach the PTY once, without manual send"
        );
        assert_eq!(queued_command_count(&state, sid), 2 - index);
        while let Ok(event) = events.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
        assert!(
            !state.session_state_with_shell(sid).unwrap().awaiting_input,
            "a delivered user reply retracts the progress-owned wait"
        );
        flush_pending_injections_blocking(&state, sid);
        assert_eq!(
            String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
            expected,
            "one command per idle window, never duplicate delivery"
        );
    }
}

/// Catches: allowing a progress reply also bypasses a native question, a draft
/// or an uncertain delivery.
#[cfg(unix)]
#[test]
fn queued_progress_reply_preserves_other_delivery_gates() {
    for gate in [
        "native",
        "native_before_progress",
        "draft",
        "uncertain",
        "unconfirmed",
    ] {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let sid = "progress-reply-gates";
        agent_session(&state, sid, SHELL_IDLE);
        let bytes = insert_recording_session(&state, sid);
        let sources = match gate {
            "native" => vec!["progress-blocked", "native-dialog"],
            "native_before_progress" => vec!["native-dialog", "progress-blocked"],
            _ => vec!["progress-blocked"],
        };
        for source in sources {
            crate::state::tests_support::apply_replay_event(
                &state,
                &crate::state::AppEvent::PtyParsed {
                    session_id: sid.into(),
                    parsed: serde_json::json!({"type": "question", "confident": true,
                    "source": source, "prompt_text": "Waiting for an answer"})
                    .into(),
                },
            );
        }
        match gate {
            "draft" => {
                let mut draft = InputLineBuffer::new();
                draft.feed("unfinished user draft");
                state
                    .session_maps
                    .input_buffers
                    .insert(sid.into(), Mutex::new(draft));
            }
            "uncertain" => {
                state
                    .session_maps
                    .silence_states
                    .get(sid)
                    .unwrap()
                    .lock()
                    .injection_delivery_uncertain = true
            }
            "unconfirmed" => state
                .session_maps
                .silence_states
                .get(sid)
                .unwrap()
                .lock()
                .force_idle_unconfirmed(),
            _ => {}
        }
        enqueue_user_command(&state, sid, "user answer", None).unwrap();
        assert!(
            bytes.lock().unwrap().is_empty(),
            "{gate} must still block delivery"
        );
        assert!(
            state.session_state_with_shell(sid).unwrap().awaiting_input,
            "{gate} must not clear the outstanding wait"
        );
        assert_eq!(
            list_queued_commands(&state, sid).last().unwrap().text,
            "user answer"
        );
    }
}

// Catches: Send now replaying receipt text after the queue item already drained.
#[cfg(unix)]
#[test]
fn chat_pending_send_now_and_idle_drain_deliver_exactly_once() {
    for idle_wins in [false, true] {
        let state = crate::state::tests_support::make_test_app_state();
        busy_agent_session(&state, "chat-pending");
        let bytes = insert_recording_session(&state, "chat-pending");
        enqueue_user_command(&state, "chat-pending", "Review now", None).unwrap();
        let id = list_queued_commands(&state, "chat-pending")[0].id;
        state
            .session_maps
            .shell_states
            .get("chat-pending")
            .unwrap()
            .store(SHELL_IDLE, Ordering::Release);
        state
            .session_maps
            .silence_states
            .get("chat-pending")
            .unwrap()
            .lock()
            .confirm_idle();
        if idle_wins {
            flush_pending_injections_blocking(&state, "chat-pending");
        }
        assert_eq!(
            send_queued_command_now(&state, "chat-pending", id),
            Ok(!idle_wins)
        );
        flush_pending_injections_blocking(&state, "chat-pending");
        assert_eq!(
            send_queued_command_now(&state, "chat-pending", id),
            Ok(false)
        );
        assert_eq!(
            *bytes.lock().unwrap(),
            b"\x15Review now\r",
            "idle_wins={idle_wins}"
        );
        assert!(list_queued_commands(&state, "chat-pending").is_empty());
    }
}

// Catches: Codex, which has no verified background control, receiving Ctrl+B
// or losing the interrupt-then-confirmed-idle delivery.
#[cfg(unix)]
#[test]
fn chat_pending_codex_send_now_still_interrupts_then_submits() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    busy_agent_session(&state, "chat-codex");
    {
        let mut session = state
            .session_maps
            .session_states
            .get_mut("chat-codex")
            .unwrap();
        session.agent_type = Some("codex".into());
        session.agent_state = Some("working".into());
    }
    let bytes = insert_recording_session(&state, "chat-codex");
    enqueue_user_command(&state, "chat-codex", "chosen", None).unwrap();
    let id = list_queued_commands(&state, "chat-codex")[0].id;
    let worker_state = Arc::clone(&state);
    let send = std::thread::spawn(move || send_queued_command_now(&worker_state, "chat-codex", id));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while bytes.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "no interrupt written");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // The agent stops: only now does the idle gate let the prompt through.
    state
        .session_maps
        .shell_states
        .get("chat-codex")
        .unwrap()
        .store(SHELL_IDLE, Ordering::Release);
    state
        .session_maps
        .silence_states
        .get("chat-codex")
        .unwrap()
        .lock()
        .confirm_idle();
    assert_eq!(send.join().unwrap(), Ok(true));
    // The idle edge's FIFO flush types the prompt, as the silence timer does.
    flush_pending_injections_blocking(&state, "chat-codex");
    assert_eq!(*bytes.lock().unwrap(), b"\x1b\x15chosen\r");
}

// Catches: the tooltip promising background for a harness that interrupts, or
// offering Send now for a harness the backend refuses.
#[cfg(unix)]
#[test]
fn queued_commands_report_the_harness_send_now_mode() {
    for (agent, expected) in [
        ("claude", Some(SendNowMode::Interrupt)),
        ("ego", Some(SendNowMode::Interrupt)),
        ("codex", Some(SendNowMode::Interrupt)),
        ("grok", None),
    ] {
        let state = crate::state::tests_support::make_test_app_state();
        busy_agent_session(&state, "chat-mode");
        state
            .session_maps
            .session_states
            .get_mut("chat-mode")
            .unwrap()
            .agent_type = Some(agent.into());
        let _bytes = insert_recording_session(&state, "chat-mode");
        enqueue_user_command(&state, "chat-mode", "queued", None).unwrap();
        assert_eq!(
            list_queued_commands(&state, "chat-mode")[0].send_now,
            expected,
            "{agent}"
        );
    }
}

// Catches (#2869-3e82): Claude/ego Send now backgrounds a tool and plain-Enter
// queues the owner text behind the running turn instead of interrupting it.
#[cfg(unix)]
#[test]
fn steer_interrupts_each_working_harness_before_delivering_owner_text() {
    for agent in ["claude", "codex", "ego"] {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let sid = "force-steer";
        busy_agent_session(&state, sid);
        {
            let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
            session.agent_type = Some(agent.into());
            session.agent_state = Some("working".into());
        }
        let bytes = insert_recording_session(&state, sid);
        enqueue_user_command(&state, sid, "older", None).unwrap();
        enqueue_user_command(&state, sid, "owner correction", None).unwrap();
        let id = list_queued_commands(&state, sid)[1].id;
        let worker = Arc::clone(&state);
        let send = std::thread::spawn(move || send_queued_command_now(&worker, sid, id));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while bytes.lock().unwrap().is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "{agent}: no interrupt"
            );
            std::thread::yield_now();
        }
        let first = bytes.lock().unwrap().clone();
        // End only the interrupted turn, not its natural tool completion.
        interrupt_settles_to_idle_edge(&state, sid);
        let result = send.join().unwrap();
        assert_eq!(first, b"\x1b", "{agent}: busy input must cancel, not queue");
        assert_eq!(result, Ok(true), "{agent}");
        assert_eq!(
            *bytes.lock().unwrap(),
            b"\x1b\x15owner correction\r",
            "{agent}"
        );
        let remaining = list_queued_commands(&state, sid);
        assert_eq!(remaining.len(), 1, "{agent}");
        assert_eq!(remaining[0].text, "older", "{agent}");
    }
}

// Catches: urgent mail or queued Send now writes Escape instead of ego's
// negotiated busy steer, revoking the interrupted turn's background wake.
#[cfg(unix)]
#[test]
fn ego_busy_steer_uses_negotiated_control_enter() {
    for user_command in [false, true] {
        let state = crate::state::tests_support::make_test_app_state();
        let sid = "ego-busy-steer";
        busy_agent_session(&state, sid);
        {
            let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
            session.agent_type = Some("ego".into());
            session.agent_state = Some("working".into());
        }
        // ego's reedline KittyProtocolGuard enables DISAMBIGUATE_ESCAPE_CODES.
        let mut vt = VtLogBuffer::new(24, 80, 1000);
        vt.process(b"\x1b[>1u");
        state.grid.vt_log_buffers.insert(sid.into(), Mutex::new(vt));
        let bytes = insert_recording_session(&state, sid);
        let result = if user_command {
            enqueue_user_command(&state, sid, "owner correction", None).unwrap();
            let id = list_queued_commands(&state, sid)[0].id;
            send_queued_command_now(&state, sid, id).map(|_| ())
        } else {
            deliver_interrupting_mail(&state, sid, "owner correction").map_err(str::to_string)
        };
        assert_eq!(result, Ok(()), "user_command={user_command}");
        assert_eq!(
            *bytes.lock().unwrap(),
            b"\x15owner correction\x1b[13;5u",
            "user_command={user_command}"
        );
        assert!(list_queued_commands(&state, sid).is_empty());
    }
}

// Catches (#2913-8d0a): Claude restores the cancelled prompt into the composer,
// the screen never reads Ready, and Send now times out with the owner text lost
// to the queue. The steer must clear Claude's restored text once, then deliver.
#[cfg(unix)]
#[test]
fn steer_clears_a_prompt_claude_restored_into_the_composer() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "restored-prompt";
    busy_agent_session(&state, sid);
    {
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.agent_type = Some("claude".into());
        session.agent_state = Some("working".into());
    }
    let bytes = insert_recording_session(&state, sid);
    enqueue_user_command(&state, sid, "owner correction", None).unwrap();
    let id = list_queued_commands(&state, sid)[0].id;
    let worker = Arc::clone(&state);
    let send = std::thread::spawn(move || send_queued_command_now(&worker, sid, id));
    let wait_for = |expected: &[u8]| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while bytes.lock().unwrap().as_slice() != expected {
            assert!(
                std::time::Instant::now() < deadline,
                "wanted {expected:?}, have {:?}",
                bytes.lock().unwrap()
            );
            std::thread::yield_now();
        }
    };
    wait_for(b"\x1b");
    let mut vt = VtLogBuffer::new(24, 80, 1000);
    vt.process(
        "\x1b[2J\x1b[H\u{2500}\u{2500}\u{2500}\u{2500}\r\n\u{276F} Write an essay on lighthouses\r\n\u{2500}\u{2500}\u{2500}\u{2500}"
            .as_bytes(),
    );
    state.grid.vt_log_buffers.insert(sid.into(), Mutex::new(vt));
    wait_for(b"\x1b\x15");
    interrupt_settles_to_idle_edge(&state, sid);
    assert_eq!(send.join().unwrap(), Ok(true));
    assert_eq!(*bytes.lock().unwrap(), b"\x1b\x15\x15owner correction\r");
}

// Catches: unsupported or dialog-owned composers losing the queued prompt before refusal.
#[cfg(unix)]
#[test]
fn chat_pending_refusal_preserves_queue_and_writes_nothing() {
    for agent in ["grok", "claude"] {
        let state = crate::state::tests_support::make_test_app_state();
        busy_agent_session(&state, "chat-refused");
        let bytes = insert_recording_session(&state, "chat-refused");
        enqueue_user_command(&state, "chat-refused", "keep this", None).unwrap();
        let id = list_queued_commands(&state, "chat-refused")[0].id;
        {
            let mut session = state
                .session_maps
                .session_states
                .get_mut("chat-refused")
                .unwrap();
            session.agent_type = Some(agent.into());
            session.question_confident = agent == "claude";
        }
        assert!(send_queued_command_now(&state, "chat-refused", id).is_err());
        assert!(bytes.lock().unwrap().is_empty());
        assert_eq!(list_queued_commands(&state, "chat-refused")[0].id, id);
    }
}

// Catches: the idle gate reserving a stale head while Send now removes it,
// causing either a duplicate write or a lost composer claim at the turn boundary.
#[cfg(unix)]
#[test]
fn chat_pending_concurrent_turn_end_and_steer_have_one_writer() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    busy_agent_session(&state, "chat-race");
    state
        .session_maps
        .session_states
        .get_mut("chat-race")
        .unwrap()
        .agent_type = Some("ego".into());
    let bytes = insert_recording_session(&state, "chat-race");
    enqueue_user_command(&state, "chat-race", "once", None).unwrap();
    let id = list_queued_commands(&state, "chat-race")[0].id;
    state
        .session_maps
        .shell_states
        .get("chat-race")
        .unwrap()
        .store(SHELL_IDLE, Ordering::Release);
    state
        .session_maps
        .silence_states
        .get("chat-race")
        .unwrap()
        .lock()
        .confirm_idle();
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let worker_state = Arc::clone(&state);
    let worker_barrier = Arc::clone(&barrier);
    let idle = std::thread::spawn(move || {
        worker_barrier.wait();
        flush_pending_injections_blocking(&worker_state, "chat-race");
    });
    barrier.wait();
    send_queued_command_now(&state, "chat-race", id).unwrap();
    idle.join().unwrap();
    // Either writer finds the agent idle: no running tool to background.
    assert_eq!(&*bytes.lock().unwrap(), b"\x15once\r");
    assert!(list_queued_commands(&state, "chat-race").is_empty());
}

/// Send now interrupts only a harness without a background control (Codex).
#[cfg(unix)]
fn interrupt_harness_session(state: &AppState, sid: &str) {
    busy_agent_session(state, sid);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_type = Some("codex".into());
}

/// Drive the idle edge exactly as the silence timer does after an interrupt:
/// shell IDLE, confirmed, then the mail wake before the FIFO flush (`pty.rs`).
#[cfg(unix)]
fn interrupt_settles_to_idle_edge(state: &AppState, sid: &str) {
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(SHELL_IDLE, Ordering::Release);
    state
        .session_maps
        .silence_states
        .get(sid)
        .unwrap()
        .lock()
        .confirm_idle();
    reevaluate_orchestrator_mail_wake(state, sid);
    flush_pending_injections_blocking(state, sid);
}

// Catches (#2773-3f33): owner Send now interrupts a working Codex turn, and the
// idle edge that the interrupt opens is claimed first by a mail wake (orchestrator
// wake or a parked FIFO notice). Send now then times out and the owner text,
// already taken from the queue, never reaches the session.
#[cfg(unix)]
#[test]
fn chat_send_now_owner_text_wins_the_interrupt_idle_edge_over_mail_wakes() {
    for orchestrator in [true, false] {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let sid = "chat-steer";
        interrupt_harness_session(&state, sid);
        let bytes = insert_recording_session(&state, sid);
        if orchestrator {
            state.orchestrator_peers.insert(sid.to_string());
            state.push_agent_inbox(
                sid,
                crate::state::AgentMessage {
                    id: "child-result".into(),
                    from_tuic_session: "child".into(),
                    from_name: "worker".into(),
                    content: "child result".into(),
                    timestamp: 1,
                    report: None,
                    delivered_via_channel: false,
                },
            );
            assert_eq!(
                route_registered_orchestrator_mail(&state, sid, "child-result", 1),
                Some(crate::state::OrchestratorDeliveryAssignment::InboxOnly),
                "a working coordinator keeps mail in the inbox"
            );
        } else {
            state
                .pending_injections
                .entry(sid.to_string())
                .or_default()
                .push_back(crate::state::PendingInjection::notice(PEER_MAIL_WAKE));
        }
        enqueue_user_command(&state, sid, "Boss steering", None).unwrap();
        let id = list_queued_commands(&state, sid)
            .into_iter()
            .find(|item| item.kind == "user_command")
            .unwrap()
            .id;

        let worker_state = Arc::clone(&state);
        let send_now = std::thread::spawn(move || send_queued_command_now(&worker_state, sid, id));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !bytes.lock().unwrap().starts_with(b"\x1b") {
            assert!(
                std::time::Instant::now() < deadline,
                "Send now never interrupted the working turn"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        interrupt_settles_to_idle_edge(&state, sid);
        let result = send_now.join().unwrap();

        let written = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert!(
            written.starts_with("\x1b\x15Boss steering\r"),
            "orchestrator={orchestrator}: the owner text must be the first turn after the interrupt, got {written:?} (send now: {result:?})"
        );
        assert_eq!(result, Ok(true), "orchestrator={orchestrator}");
        assert!(
            !list_queued_commands(&state, sid)
                .iter()
                .any(|item| item.text == "Boss steering"),
            "orchestrator={orchestrator}: delivered exactly once"
        );

        // The mail announcement is deferred, never lost: it stays owed for the
        // idle edge that ends the owner's turn.
        if orchestrator {
            assert_eq!(state.orchestrator_wake_needed_through(sid), Some(1));
        } else {
            assert!(
                list_queued_commands(&state, sid)
                    .iter()
                    .any(|item| item.kind == "notice" && item.text == PEER_MAIL_WAKE),
                "the parked mail notice must stay queued behind the owner text"
            );
        }
    }
}

// Catches (#2773-3f33): ego Send now taking the prompt off the queue and then
// dropping it when another writer holds the composer claim.
#[cfg(unix)]
#[test]
fn chat_send_now_ego_refusal_keeps_the_prompt_queued() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "chat-ego-busy-claim";
    busy_agent_session(&state, sid);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_type = Some("ego".into());
    let bytes = insert_recording_session(&state, sid);
    enqueue_user_command(&state, sid, "older", None).unwrap();
    enqueue_user_command(&state, sid, "keep me", None).unwrap();
    let id = list_queued_commands(&state, sid)[1].id;
    let held = state
        .session_maps
        .silence_states
        .get(sid)
        .unwrap()
        .lock()
        .begin_mid_turn_injection_claim();
    assert!(held.is_some(), "another writer owns the composer");

    let refused = send_queued_command_now(&state, sid, id);
    assert!(refused.is_err(), "{refused:?}");
    assert!(bytes.lock().unwrap().is_empty());
    let queued: Vec<_> = list_queued_commands(&state, sid)
        .into_iter()
        .map(|item| item.text)
        .collect();
    assert!(
        queued.contains(&"keep me".to_string()),
        "the refused prompt must stay queued: {queued:?}"
    );
}

// Catches: repeated steer requests write a second Escape and open a native
// previous-message selector while the first interrupt is still settling.
#[cfg(unix)]
#[test]
fn chat_send_now_repeat_while_interrupt_pending_writes_no_second_esc() {
    for same_prompt in [true, false] {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let sid = "chat-send-now-repeat";
        interrupt_harness_session(&state, sid);
        let bytes = insert_recording_session(&state, sid);
        enqueue_user_command(&state, sid, "first", None).unwrap();
        enqueue_user_command(&state, sid, "second", None).unwrap();
        let queue = list_queued_commands(&state, sid);
        let first = queue[0].id;
        let second = queue[usize::from(!same_prompt)].id;
        let worker = Arc::clone(&state);
        let send = std::thread::spawn(move || send_queued_command_now(&worker, sid, first));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while bytes.lock().unwrap().is_empty() {
            assert!(std::time::Instant::now() < deadline, "no interrupt");
            std::thread::yield_now();
        }
        let repeat = send_queued_command_now(&state, sid, second);
        if same_prompt {
            assert_eq!(repeat, Ok(false), "first sender owns this item");
        } else {
            assert!(repeat.is_err(), "first steer owns the ready edge");
        }
        assert_eq!(&*bytes.lock().unwrap(), b"\x1b");
        interrupt_settles_to_idle_edge(&state, sid);
        assert_eq!(send.join().unwrap(), Ok(true));
        assert_eq!(&*bytes.lock().unwrap(), b"\x1b\x15first\r");
        assert_eq!(list_queued_commands(&state, sid)[0].text, "second");
    }
}

/// Catches a terminal handoff arriving after the inbox read already removed its wake.
#[cfg(unix)]
#[test]
fn wake_notice_not_repeated_without_unread_mail() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "read-before-mail-handoff";
    let written = insert_recording_session(&state, sid);
    busy_agent_session(&state, sid);
    let mail = |id: &str| crate::state::AgentMessage {
        id: id.into(),
        from_tuic_session: "sender".into(),
        from_name: "sender".into(),
        content: "inbox-only payload".into(),
        timestamp: 1,
        report: None,
        delivered_via_channel: false,
    };
    state.push_agent_inbox(sid, mail("already-read"));
    assert_eq!(
        state.assign_agent_delivery(sid, "already-read", true),
        crate::state::AgentDeliveryAssignment::Terminal
    );
    let (messages, ..) = state.read_agent_inbox(sid, 0, 50, true);
    assert_eq!(messages.len(), 1);
    // The sender resumes its already-assigned terminal handoff after the read.
    deliver_notice_to_pty(&state, sid, PEER_MAIL_WAKE);
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    flush_pending_injections_blocking(&state, sid);
    assert!(
        written.lock().unwrap().is_empty(),
        "read mail must not wake the agent"
    );

    // A NotStarted writer can also return its popped notice after the read.
    state
        .pending_injections
        .entry(sid.to_string())
        .or_default()
        .push_front(crate::state::PendingInjection::notice(PEER_MAIL_WAKE));
    flush_pending_injections_blocking(&state, sid);
    deliver_notice_to_pty(&state, sid, PEER_MAIL_WAKE);
    assert!(
        written.lock().unwrap().is_empty(),
        "neither a stale retry nor an idle handoff may wake the agent"
    );

    state.push_agent_inbox(sid, mail("new-unread"));
    assert_eq!(
        state.assign_agent_delivery(sid, "new-unread", true),
        crate::state::AgentDeliveryAssignment::Terminal
    );
    deliver_notice_to_pty(&state, sid, PEER_MAIL_WAKE);
    let bytes = written.lock().unwrap();
    assert_eq!(
        bytes
            .windows(PEER_MAIL_WAKE.len())
            .filter(|part| *part == PEER_MAIL_WAKE.as_bytes())
            .count(),
        1,
        "new unread mail must receive exactly one wake"
    );
    assert!(!String::from_utf8_lossy(&bytes).contains("inbox-only payload"));
}

/// Catches: the host keeps waking a session whose every turn is refused
/// (ego OSC 7770 `error=` then `state=error`, #3011-1784), a human reply held
/// behind the wakes parked for that session, and a block that only a new
/// native turn lifts.
#[cfg(unix)]
#[tokio::test]
async fn ego_error_state_blocks_automated_wakes_until_user_input() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "ego-refused-turn";
    let written = insert_recording_session(&state, sid);
    agent_session(&state, sid, SHELL_IDLE);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_type = Some("ego".into());
    state
        .grid
        .vt_log_buffers
        .insert(sid.into(), Mutex::new(VtLogBuffer::new(30, 100, 1000)));
    let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
    let mut processor = ChunkProcessor::new(None, None);
    processor.process_chunk("\x1b]7770;state=idle\x07", &silence, sid, &state);
    // Wire shape of ego 1073-898a: the message frame, then the state frame.
    processor.process_chunk(
        "\x1b]7770;error=the history carries x, this model refuses it\x07\x1b]7770;state=error\x07",
        &silence,
        sid,
        &state,
    );
    // The refused composer is stable and ready: what the silence timer confirms.
    silence.lock().confirm_idle();

    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert_eq!(snapshot.agent_state.as_deref(), Some("error"));
    assert_eq!(
        snapshot.last_error.as_deref(),
        Some("the history carries x, this model refuses it")
    );
    assert_eq!(
        deliver_notice_to_pty(&state, sid, PEER_MAIL_WAKE),
        PtyDelivery::Queued
    );
    assert!(!managed_mail_wake_allowed(&state, sid));
    assert!(matches!(
        write_agent_submission_to_pty(&state, sid, "retry the task"),
        AgentSubmissionWrite::Rejected {
            reason: "agent_error",
            ..
        }
    ));
    assert!(
        written.lock().unwrap().is_empty(),
        "automated input reached a refused agent: {:?}",
        String::from_utf8_lossy(&written.lock().unwrap())
    );

    let reply = "switch to another model";
    assert!(matches!(
        write_human_reply_to_pty(&state, sid, reply),
        AgentSubmissionWrite::Complete { .. }
    ));
    assert!(String::from_utf8_lossy(&written.lock().unwrap()).contains(reply));
    crate::mcp_http::session::apply_input_bookkeeping(&state, sid, reply);
    crate::mcp_http::session::apply_input_bookkeeping(&state, sid, "\r");
    assert_ne!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("error"),
        "a submitted user line must lift the block"
    );
    processor.process_chunk("\x1b]7770;state=busy\x07", &silence, sid, &state);
    assert_eq!(
        state.session_state_with_shell(sid).unwrap().last_error,
        None
    );
}

/// Catches: a peer-mail wake parked while the agent refused its turn sits at
/// the FIFO head, is refused by the error gate, and holds the user's own
/// Compose command behind it, so the human fix never reaches the agent.
#[cfg(unix)]
#[test]
fn a_compose_command_is_not_held_behind_a_wake_refused_by_the_error_state() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "refused-compose";
    agent_session(&state, sid, SHELL_IDLE);
    let bytes = insert_recording_session(&state, sid);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_error = true;
    assert_eq!(
        deliver_notice_to_pty(&state, sid, PEER_MAIL_WAKE),
        PtyDelivery::Queued,
        "the refused agent parks the wake"
    );

    let outcome =
        enqueue_user_command(&state, sid, "config fixed, continue", None).expect("enqueued");

    let typed = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
    assert!(
        outcome.typed,
        "the user's command must reach the composer: {typed:?}"
    );
    assert!(typed.contains("config fixed, continue"), "{typed:?}");
    assert!(
        !typed.contains(PEER_MAIL_WAKE),
        "the automated wake stays parked: {typed:?}"
    );
}

/// Catches: Send now on a parked Compose command checks the automated-wake
/// gate, so an agent that refused its turn rejects the user's own fix.
#[cfg(unix)]
#[test]
fn send_now_delivers_a_compose_command_to_an_agent_that_refused_its_turn() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "refused-send-now";
    agent_session(&state, sid, SHELL_IDLE);
    let bytes = insert_recording_session(&state, sid);
    {
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.agent_type = Some("ego".into());
        session.agent_error = true;
    }
    state
        .session_maps
        .silence_states
        .get(sid)
        .unwrap()
        .lock()
        .confirm_idle();
    let parked = crate::state::PendingInjection::user_command("config fixed, continue");
    let id = parked.id();
    state
        .pending_injections
        .entry(sid.to_string())
        .or_default()
        .push_back(parked);

    assert_eq!(send_queued_command_now(&state, sid, id), Ok(true));
    assert_eq!(&*bytes.lock().unwrap(), b"\x15config fixed, continue\r");
    assert!(list_queued_commands(&state, sid).is_empty());
}

/// Story 3015. Catches: TUIC's own mail wake (its echo moves the output ring)
/// or the busy hook of the previous turn read as the turn the mail started.
#[test]
fn agent_turn_after_a_mail_wake_needs_a_new_agent_busy_edge() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "turn-edge";
    state
        .session_maps
        .output_buffers
        .insert(sid.into(), Mutex::new(OutputRingBuffer::new(1024)));
    let silence = Arc::new(Mutex::new(SilenceState::new()));
    silence.lock().last_hook_busy_offset = Some(0);
    state
        .session_maps
        .silence_states
        .insert(sid.into(), silence.clone());
    let write = |bytes: &[u8]| {
        state
            .session_maps
            .output_buffers
            .get(sid)
            .unwrap()
            .lock()
            .write(bytes)
    };
    write(b"previous turn output");
    let offset = output_offset(&state, sid);

    write(b"wake echo");
    assert!(!agent_turn_started_after(&state, sid, offset));

    silence.lock().last_hook_busy_offset = Some(output_offset(&state, sid));
    assert!(agent_turn_started_after(&state, sid, offset));
}

/// A parent whose TUIC identity differs from its PTY key (a respawned or resumed
/// tab), busy so that a delivered notice parks in `pending_injections`.
fn parent_with_distinct_identity(
    state: &crate::state::AppState,
    child_id: &str,
) -> (String, String) {
    let (identity, pty_key) = ("parent-identity".to_string(), "parent-pty-key".to_string());
    crate::state::tests_support::insert_dummy_session(state, &pty_key);
    busy_agent_session(state, &pty_key);
    state
        .session_maps
        .live_pty_by_tuic_session
        .insert(identity.clone(), pty_key.clone());
    state
        .session_maps
        .session_parent
        .insert(child_id.to_string(), identity.clone());
    state.agent_inbox.entry(identity.clone()).or_default();
    (identity, pty_key)
}

/// Catches: the lifecycle wake is addressed to the identity, not the PTY key, so
/// the delivery is released and nothing reaches the parent (review #35).
#[test]
fn parent_lifecycle_notice_reaches_a_parent_whose_identity_differs_from_its_pty_key() {
    let state = crate::state::tests_support::make_test_app_state();
    let (_, pty_key) = parent_with_distinct_identity(&state, "child-lifecycle");
    // This child has no PTY, so only its end notice is still deliverable
    // (story 3240); the routing under test is the same for every notice.
    let dispatch = enqueue_state_change_to_parent(
        &state,
        "child-lifecycle",
        serde_json::json!({"type": "state_change", "state": "exited", "exit_code": 0}),
    )
    .expect("a parent is registered");
    dispatch_parent_lifecycle(&state, dispatch);
    assert!(
        state
            .pending_injections
            .get(&pty_key)
            .is_some_and(|queue| !queue.is_empty()),
        "the notice must be parked for the parent's PTY"
    );
}

/// Catches: the initial-prompt timeout notice is addressed to the identity, not
/// the PTY key (review #35).
#[test]
fn initial_prompt_timeout_notice_reaches_a_parent_whose_identity_differs_from_its_pty_key() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let (_, pty_key) = parent_with_distinct_identity(&state, "child-timeout-key");
    state.pending_initial_prompts.insert(
        "child-timeout-key".to_string(),
        crate::state::PendingInitialPrompt::new("do the task"),
    );
    assert!(notify_initial_prompt_timeout_if_pending(
        &state,
        "child-timeout-key"
    ));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while state
        .pending_injections
        .get(&pty_key)
        .is_none_or(|q| q.is_empty())
    {
        assert!(
            std::time::Instant::now() < deadline,
            "notice never reached the parent PTY"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

// Catches either parent route treating a Codex exit notice as permission to type
// or treating that notice as an acknowledgement of the original lifecycle mail.
#[cfg(unix)]
#[test]
fn codex_automatic_child_exit_stays_unread_without_pty_writes() {
    for orchestrator in [false, true] {
        let state = crate::state::tests_support::make_test_app_state();
        let child = "codex-lifecycle-child";
        let parent = "codex-lifecycle-parent";
        agent_session(&state, parent, SHELL_IDLE);
        {
            let mut session = state.session_maps.session_states.get_mut(parent).unwrap();
            session.agent_type = Some("codex".into());
            session.agent_state = Some("idle".into());
        }
        let bytes = insert_recording_session(&state, parent);
        insert_recording_session(&state, child);
        state
            .session_maps
            .session_parent
            .insert(child.into(), parent.into());
        if orchestrator {
            state.orchestrator_peers.insert(parent.into());
        }
        let payload = exited_payload(child);
        let dispatch = enqueue_state_change_to_parent(&state, child, payload.clone()).unwrap();
        dispatch_parent_lifecycle(&state, dispatch);
        reevaluate_orchestrator_mail_wake(&state, parent);
        assert!(
            bytes.lock().unwrap().is_empty(),
            "child exit wrote to the Codex PTY"
        );
        assert_eq!(
            state.agent_inbox.get(parent).unwrap()[0].content,
            payload.to_string()
        );
    }
}

/// N2 parent-delivery seam: a pending mail must not hide an explicit refusal.
#[cfg(unix)]
#[tokio::test]
async fn blocked_child_reporting_queued_refusal_retries_then_reports() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    let child = "queued-refusal-child";
    let bytes = insert_recording_session(&state, child);
    agent_session(&state, child, SHELL_IDLE);
    state
        .session_maps
        .session_parent
        .insert(child.into(), "parent".into());
    state.peer_agents.insert(
        child.into(),
        crate::state::PeerAgent {
            tuic_session: child.into(),
            mcp_session_id: "fixture".into(),
            name: "worker".into(),
            project: None,
            registered_at: 1,
        },
    );
    state.pending_injections.insert(
        child.into(),
        std::collections::VecDeque::from([crate::state::PendingInjection::notice(PEER_MAIL_WAKE)]),
    );
    // A provider backoff flag must not bypass the existing refused-turn retry.
    state
        .session_maps
        .session_states
        .get_mut(child)
        .unwrap()
        .rate_limited = true;
    // Input to this delivery seam is the published refused-turn snapshot, not parser text.
    state
        .session_maps
        .session_states
        .get_mut(child)
        .unwrap()
        .agent_error = true;
    state
        .session_maps
        .session_states
        .get_mut(child)
        .unwrap()
        .last_error = Some("Connection lost mid-response".into());
    let reports = || {
        state.agent_inbox.get("parent").map_or(Vec::new(), |mail| {
            mail.iter()
                .filter_map(|m| serde_json::from_str::<serde_json::Value>(&m.content).ok())
                .filter(|m| m["type"] == "child_report")
                .collect::<Vec<_>>()
        })
    };
    crate::agent_health::report_stops(&state, 0, &mut || Some(vec![]));
    crate::agent_health::report_stops(&state, 60_000, &mut || Some(vec![]));
    wait_for_injection_queue();
    assert_eq!(
        reports()
            .iter()
            .map(|r| (r["state"].clone(), r["recovery"].clone()))
            .collect::<Vec<_>>(),
        vec![(serde_json::json!("error"), serde_json::json!("retry"))]
    );
    assert_eq!(
        String::from_utf8_lossy(&bytes.lock().unwrap())
            .matches("continue")
            .count(),
        1
    );
    // Refusal after that one retry, while the parent mail is still queued.
    state
        .session_maps
        .shell_states
        .get(child)
        .unwrap()
        .store(SHELL_IDLE, std::sync::atomic::Ordering::Release);
    state
        .session_maps
        .session_states
        .get_mut(child)
        .unwrap()
        .agent_error = true;
    crate::agent_health::report_stops(&state, 61_000, &mut || Some(vec![]));
    crate::agent_health::report_stops(&state, 76_000, &mut || Some(vec![]));
    wait_for_injection_queue();
    assert_eq!(
        reports()
            .iter()
            .map(|r| r["recovery"].clone())
            .collect::<Vec<_>>(),
        vec![serde_json::json!("retry"), serde_json::json!("exhausted")]
    );
    assert_eq!(
        String::from_utf8_lossy(&bytes.lock().unwrap())
            .matches("continue")
            .count(),
        1
    );
}

/// N2 identity handoff: a process exit must respect the resumed peer's RESULT.
#[cfg(unix)]
#[tokio::test]
async fn blocked_child_reporting_resumed_result_suppresses_dead_report() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    insert_recording_session(&state, "new-pty");
    agent_session(&state, "new-pty", SHELL_IDLE);
    state
        .session_maps
        .live_pty_by_tuic_session
        .insert("stable-child".into(), "new-pty".into());
    state
        .session_maps
        .session_parent
        .insert("new-pty".into(), "parent".into());
    state
        .session_maps
        .session_parent
        .insert("stable-child".into(), "parent".into());
    state.peer_agents.insert(
        "stable-child".into(),
        crate::state::PeerAgent {
            tuic_session: "stable-child".into(),
            mcp_session_id: "fixture".into(),
            name: "worker".into(),
            project: None,
            registered_at: 1,
        },
    );
    state.push_agent_inbox(
        "parent",
        crate::state::AgentMessage {
            id: "result".into(),
            from_tuic_session: "stable-child".into(),
            from_name: "worker".into(),
            content: "RESULT finished".into(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );
    // The reader's exit path unbinds the stable peer before it publishes the exit.
    // Without a session entry the publication runs on this thread.
    state.session_maps.sessions.remove("new-pty");
    mark_session_exited("new-pty", &state);
    wait_for_injection_queue();
    let reports: Vec<_> = state
        .agent_inbox
        .get("parent")
        .unwrap()
        .iter()
        .filter(|m| m.content.contains("child_report"))
        .map(|m| m.content.clone())
        .collect();
    assert_eq!(reports, Vec::<String>::new());
}

/// F1: the production reader preserves report identity through EOF and teardown.
#[tokio::test]
async fn blocked_child_reporting_reader_exit_preserves_identity() {
    for (result, caller_stop, expected) in [(false, false, 1), (true, false, 0), (false, true, 0)] {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let sid = "reader-child";
        let peer = "stable-reader-child";
        agent_session(&state, sid, SHELL_BUSY);
        state.bind_live_pty(peer, sid);
        state
            .session_maps
            .session_parent
            .insert(sid.into(), "parent".into());
        // Mail is addressed by stable identity, so its parent edge must use it too.
        state
            .session_maps
            .session_parent
            .insert(peer.into(), "parent".into());
        if result {
            state.push_agent_inbox(
                "parent",
                crate::state::AgentMessage {
                    id: "result".into(),
                    from_tuic_session: peer.into(),
                    from_name: "worker".into(),
                    content: "RESULT finished".into(),
                    timestamp: 1,
                    report: None,
                    delivered_via_channel: false,
                },
            );
        }
        if caller_stop {
            state
                .session_maps
                .exit_reasons
                .insert(sid.into(), "killed".into());
        }
        let mut inbox = state.subscribe_agent_inbox("parent");
        spawn_reader_thread(
            Box::new(std::io::Cursor::new(Vec::<u8>::new())),
            Arc::new(AtomicBool::new(false)),
            sid.into(),
            state.clone(),
            Some(peer.into()),
        );
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let exited = state.agent_inbox.get("parent").is_some_and(|mail| {
                    mail.iter().any(|message| {
                        serde_json::from_str::<serde_json::Value>(&message.content)
                            .is_ok_and(|value| value["state"] == "exited")
                    })
                });
                if exited {
                    break;
                }
                inbox.changed().await.unwrap();
            }
        })
        .await
        .expect("reader must publish its exit");
        let reports: Vec<serde_json::Value> = state
            .agent_inbox
            .get("parent")
            .unwrap()
            .iter()
            .filter_map(|message| serde_json::from_str(&message.content).ok())
            .filter(|value: &serde_json::Value| value["type"] == "child_report")
            .collect();
        assert_eq!(
            reports.len(),
            expected,
            "result={result}, caller_stop={caller_stop}: {reports:?}"
        );
        if expected == 1 {
            assert_eq!(
                (
                    reports[0]["state"].clone(),
                    reports[0]["tuic_session"].clone()
                ),
                (serde_json::json!("dead"), serde_json::json!(peer))
            );
        }
    }
}

// N2: raw lifecycle mail remains readable without a second parent turn.
#[test]
fn child_event_dispatch_retains_raw_mail_and_types_only_its_notice() {
    for (payload, expected) in [
        (
            serde_json::json!({"type":"state_change","state":"idle"}),
            None,
        ),
        (
            serde_json::json!({"type":"state_change","state":"error","error":"model refused the history","obligation_open":true}),
            None,
        ),
        (
            serde_json::json!({"type":"state_change","state":"awaiting_input"}),
            None,
        ),
        (
            serde_json::json!({"type":"state_change","state":"recovering"}),
            None,
        ),
        (
            serde_json::json!({"type":"state_change","state":"recovery-ended"}),
            None,
        ),
        (
            serde_json::json!({"type":"child_report","state":"dead"}),
            Some(
                "[TUIC] child agent child stopped without a RESULT or BLOCKED report (dead) — read the child_report mail",
            ),
        ),
        (
            serde_json::json!({"type":"state_change","state":"exited","exit_reason":"idle_close"}),
            None,
        ),
        (
            serde_json::json!({"type":"state_change","state":"exited","exit_code":1}),
            Some("[TUIC] child agent child exited (exit 1)"),
        ),
        (
            serde_json::json!({"type":"state_change","state":"exited","exit_code":1,"dead_report":true}),
            None,
        ),
        (
            serde_json::json!({"type":"state_change","state":"closed"}),
            Some("[TUIC] child agent child is now closed"),
        ),
        (
            serde_json::json!({"type":"child_report","state":"error","recovery":"retry"}),
            None,
        ),
        (
            serde_json::json!({"type":"child_report","state":"error","recovery":"exhausted"}),
            Some(
                "[TUIC] child agent child stopped without a RESULT or BLOCKED report (error) — read the child_report mail",
            ),
        ),
        (
            serde_json::json!({"type":"child_report","state":"recovering","recovery":"continuing"}),
            Some(
                "[TUIC] child agent child has been in provider recovery for five minutes; retries continue — read the child_report mail for the start and provider error",
            ),
        ),
        (
            serde_json::json!({"type":"child_question","question":"Approve?"}),
            Some(
                "[TUIC] child agent child asks: Approve? — read the child_question mail; keep this attempt open",
            ),
        ),
    ] {
        let state = crate::state::tests_support::make_test_app_state();
        state
            .session_maps
            .session_parent
            .insert("child".into(), "parent".into());
        let notice = enqueue_state_change_to_parent(&state, "child", payload.clone());
        assert_eq!(
            notice.map(|n| n.framed),
            expected.map(str::to_owned),
            "{payload}"
        );
        let inbox = state.agent_inbox.get("parent").unwrap();
        let retained: Vec<serde_json::Value> = inbox
            .iter()
            .map(|m| serde_json::from_str(&m.content).unwrap())
            .collect();
        assert_eq!(retained, vec![payload]);
    }
}

// Catches: a coordinator wake that types only "exited" and acknowledges the
// whole window, so the owed-report mail of the dead child is never announced.
#[test]
fn exit_with_an_owed_report_sends_the_coordinator_to_its_inbox() {
    let state = crate::state::tests_support::make_test_app_state();
    let parent = "parent-owed-exit";
    for (id, timestamp, payload) in [
        (
            "tuic-auto-dead",
            10,
            serde_json::json!({"type":"child_report","state":"dead","session_id":SUMMARY_CHILD}),
        ),
        ("tuic-auto-exit", 20, exited_payload(SUMMARY_CHILD)),
    ] {
        state.push_agent_inbox(
            parent,
            lifecycle_inbox_message(id, SUMMARY_CHILD, timestamp, payload),
        );
    }

    assert_eq!(
        summarize_lifecycle_group(
            &state,
            parent,
            crate::state::OrchestratorWakeGroup {
                observed_through: 0,
                wake_through: 20,
            },
        ),
        None
    );
}

// Catches: a child that already mailed its parent, kept working and was then
// refused. No stop report is due, so the raw edge is the only possible notice.
#[test]
fn refused_turn_after_a_report_still_types_a_parent_notice() {
    use crate::agent_health::{Obligation, Owed};
    for (status, unknown) in [
        (Owed::Reported, false),
        (Owed::Settled, false),
        (Owed::Blocked, false),
        (Owed::Open, true),
    ] {
        let state = crate::state::tests_support::make_test_app_state();
        state
            .session_maps
            .session_parent
            .insert("child".into(), "parent".into());
        let mut obligation = Obligation::open("task");
        obligation.status = status;
        obligation.unknown = unknown;
        state.child_obligations.insert("child".into(), obligation);
        let notice = enqueue_state_change_to_parent(
            &state,
            "child",
            serde_json::json!({"type":"state_change","state":"error","session_id":"child","error":"usage limit"}),
        );
        assert_eq!(
            notice.map(|notice| notice.framed),
            Some("[TUIC] child agent child ended its turn with an error: usage limit".into())
        );
    }
}

#[tokio::test]
async fn a_refused_turn_tells_the_parent_error_with_the_message() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let child = "ego-refused-child";
    let parent = "ego-refused-parent";
    busy_agent_session(&state, child);
    state
        .session_maps
        .session_states
        .get_mut(child)
        .unwrap()
        .agent_type = Some("ego".into());
    state
        .session_maps
        .session_parent
        .insert(child.to_string(), parent.to_string());
    state.agent_inbox.entry(parent.to_string()).or_default();
    // The reader parses OSC frames through the session's terminal grid.
    state
        .grid
        .vt_log_buffers
        .insert(child.into(), Mutex::new(VtLogBuffer::new(30, 100, 1000)));
    let silence = state
        .session_maps
        .silence_states
        .get(child)
        .unwrap()
        .clone();
    let mut processor = ChunkProcessor::new(None, None);
    // Wire shape of a refused ego turn: native busy, the message, then error.
    processor.process_chunk("\x1b]7770;state=busy\x07", &silence, child, &state);
    processor.process_chunk(
        "\x1b]7770;error=the history carries x, this model refuses it\x07\x1b]7770;state=error\x07",
        &silence,
        child,
        &state,
    );

    let notices: Vec<serde_json::Value> = state
        .agent_inbox
        .get(parent)
        .unwrap()
        .iter()
        .map(|m| serde_json::from_str(&m.content).unwrap())
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["state"], "error", "{notices:?}");
    assert_eq!(
        notices[0]["error"],
        "the history carries x, this model refuses it"
    );
}

/// Catches: a native answer sent without Enter stays in the tracked composer, so the
/// idle agent refuses submit and mail never wakes it; or the answer erases a real draft.
#[cfg(all(unix, feature = "desktop"))]
#[tokio::test]
async fn native_choice_answers_never_become_a_composer_draft() {
    let approval = serde_json::json!({"title":"Do you want to proceed?",
        "dismiss_key":"cancel", "amend_key":"amend", "options":[
            {"key":"1", "label":"Yes", "highlighted":true, "destructive":false},
            {"key":"2", "label":"No", "highlighted":false, "destructive":true}]});
    let mut checkboxes = approval.clone();
    checkboxes["selection_mode"] = "toggle-enter".into();
    let approval_signature =
        r#"[null,"Do you want to proceed?",null,"cancel",[["1","Yes"],["2","No"]]]"#;
    let checkbox_signature =
        r#"[null,"Do you want to proceed?","toggle-enter","cancel",[["1","Yes"],["2","No"]]]"#;
    let card_signature =
        r#"["ask-1","Choose readiness","navigate-enter","cancel",[["1","Ready"],["2","Wait"]]]"#;
    let card = serde_json::json!({"kind":"question", "question":{"prompt":"Choose readiness",
        "mode":"single", "options":[{"id":"ready","label":"Ready"},{"id":"wait","label":"Wait"}],
        "free_text":false}});
    let (none, approval) = (None, Some(&approval));
    let checkboxes = Some(&checkboxes);
    for (name, agent, prompt, signature, before, parts, expected) in [
        (
            "approval",
            "claude",
            approval,
            Some(approval_signature),
            "",
            vec!["1"],
            "",
        ),
        (
            "denial",
            "claude",
            approval,
            Some(approval_signature),
            "",
            vec!["2"],
            "",
        ),
        (
            "approval typed in the terminal",
            "claude",
            approval,
            None,
            "",
            vec!["1"],
            "",
        ),
        (
            "grok approval",
            "grok",
            approval,
            Some(approval_signature),
            "",
            vec!["1"],
            "",
        ),
        (
            "ego approval",
            "ego",
            approval,
            Some(approval_signature),
            "",
            vec!["1"],
            "",
        ),
        (
            "checkbox digit",
            "claude",
            checkboxes,
            Some(checkbox_signature),
            "",
            vec!["2"],
            "",
        ),
        (
            "checkbox digit typed in the terminal, then cancelled",
            "claude",
            checkboxes,
            None,
            "",
            vec!["2", "\x1b"],
            "",
        ),
        (
            "checkbox space",
            "ego",
            checkboxes,
            Some(checkbox_signature),
            "",
            vec![" "],
            "",
        ),
        (
            "ego question card",
            "ego",
            none,
            Some(card_signature),
            "",
            vec!["2"],
            "",
        ),
        (
            "draft kept by the dialog",
            "claude",
            approval,
            Some(approval_signature),
            "keep me",
            vec!["1"],
            "keep me",
        ),
        (
            "digit typed in the composer",
            "claude",
            none,
            None,
            "",
            vec!["1"],
            "1",
        ),
        (
            "digit appended to a draft",
            "claude",
            none,
            None,
            "step ",
            vec!["1"],
            "step 1",
        ),
    ] {
        for desktop in [true, false] {
            let state = Arc::new(crate::state::tests_support::make_test_app_state());
            let sid = "native-answer";
            let written = insert_recording_session(&state, sid);
            busy_agent_session(&state, sid);
            crate::mcp_http::session::write_pty_input(&state, sid, before).unwrap();
            written.lock().unwrap().clear();
            let turn = {
                let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
                session.agent_type = Some(agent.into());
                session.choice_prompt =
                    prompt.map(|prompt| serde_json::from_value(prompt.clone()).unwrap());
                session.awaiting_input = signature.is_some() || prompt.is_some();
                if signature == Some(card_signature) {
                    session.wait_request = Some("ask-1".into());
                    session.wait_card = Some(Arc::new(
                        crate::agent_hook_payload::ego_card("ask-1", &card).unwrap(),
                    ));
                }
                session.turn_epoch
            };
            if desktop {
                write_pty_parts_off_thread(
                    state.clone(),
                    sid.into(),
                    parts.iter().map(|part| part.to_string()).collect(),
                    signature.map(str::to_string),
                )
                .await
                .unwrap();
            } else {
                crate::mcp_http::session::write_pty_input_parts_expected(
                    &state, sid, &parts, signature,
                )
                .unwrap();
            }
            let draft = state
                .session_maps
                .input_buffers
                .get(sid)
                .unwrap()
                .lock()
                .content();
            assert_eq!(
                (
                    String::from_utf8(written.lock().unwrap().clone()).unwrap(),
                    draft.as_str(),
                    has_partial_user_input(&state, sid),
                    state
                        .session_maps
                        .session_states
                        .get(sid)
                        .unwrap()
                        .turn_epoch,
                ),
                (parts.concat(), expected, !expected.is_empty(), turn),
                "{name}, desktop={desktop}"
            );
        }
    }
}
