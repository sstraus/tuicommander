// Awaiting-signal fixtures for a refused login (#3780-f90b). Provenance:
// `fixtures/agent_prompts/login-refused-3780.md`.

/// Feed every output record; return the verdict after each one and the last screen.
fn login_refusal_replay(fixture: &str, agent: &str) -> (Vec<bool>, Vec<String>) {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture)).unwrap();
    let (rows, cols) = capture.geometry.expect("real recorded geometry");
    let mut vt_log = crate::state::VtLogBuffer::new(rows, cols, 2000);
    let mut verdicts = Vec::new();
    for record in &capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            vt_log.process(&record.data);
            verdicts.push(login_refusal::shows_login_refusal(
                agent,
                &vt_log.screen_rows(),
            ));
        }
    }
    (verdicts, vt_log.screen_rows())
}

// Catches: a recorded login refusal that leaves the run waiting for its deadline.
#[test]
fn recorded_login_refusals_are_recognized_for_their_own_agent() {
    for (fixture, agent) in [
        ("codex-0.180.0-login-missing-3780.tcap", "codex"),
        ("codex-0.180.0-login-rejected-3780.tcap", "codex"),
        ("ego-0.5.9-login-missing-3780.tcap", "ego"),
        ("ego-0.5.9-login-rejected-3780.tcap", "ego"),
    ] {
        let (verdicts, screen) = login_refusal_replay(fixture, agent);
        assert_eq!(verdicts.last(), Some(&true), "{fixture}: {screen:#?}");
        if fixture.contains("rejected") {
            let quoted: Vec<_> = screen.iter().map(|row| format!("    {row}")).collect();
            assert!(
                !login_refusal::shows_login_refusal(agent, &quoted),
                "{fixture}"
            );
        }
    }
}

// Catches: ending a run whose login works.
#[test]
fn recorded_turns_with_a_valid_login_never_look_refused() {
    for (fixture, agent) in [
        ("codex-0.180.0-mcp-live-3723.tcap", "codex"),
        ("codex-startup-3428.tcap", "codex"),
        ("ego-0.5.9-native-choice-red-3681.tcap", "ego"),
        ("ego-startup-2948.tcap", "ego"),
    ] {
        let (verdicts, _) = login_refusal_replay(fixture, agent);
        assert!(!verdicts.contains(&true), "{fixture}");
    }
}

// Catches: dropping the native Claude refusal, taking another failure for it, or
// keeping it when a later prompt starts.
#[tokio::test]
async fn recorded_claude_login_refusal_marks_the_session_until_the_next_prompt() {
    let recorded: serde_json::Value = serde_json::from_str(include_str!(
        "../fixtures/claude_hooks_3780/login-refused.json"
    ))
    .unwrap();
    for case in ["missing", "expired"] {
        let sid = "claude-login-refused";
        let (state, mut processor) = claude_permission_state(sid);
        let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
        let failure_kind = || {
            let session = state.session_maps.session_states.get(sid).unwrap();
            session.turn_failure.clone()
        };
        let (prompt, failure) = (&recorded[case][0], &recorded[case][1]);

        feed_claude_permission(&state, &mut processor, sid, prompt);
        let mut overloaded = failure.clone();
        overloaded["error"] = "rate_limit".into();
        feed_claude_permission(&state, &mut processor, sid, &overloaded);
        assert_eq!(failure_kind().as_deref(), Some("rate_limit"), "{case}");

        feed_claude_permission(&state, &mut processor, sid, failure);
        processor.process_chunk("\x1b]7770;state=idle\x1b\\", &silence, sid, &state);
        assert_eq!(
            failure_kind().as_deref(),
            Some("authentication_failed"),
            "{case}: the hook's idle frame keeps the refusal"
        );

        processor.process_chunk("\x1b]7770;state=prompt\x1b\\", &silence, sid, &state);
        assert_eq!(failure_kind(), None, "{case}: a new prompt");
    }
}
