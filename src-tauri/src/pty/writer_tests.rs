// OS process table and wire receipts are separate inputs. No test sets the owner.
fn writer_process_tree(foreground: u32) -> writer::RecordedProcesses {
    writer::RecordedProcesses::new(
        10,
        Some(foreground),
        true,
        vec![
            (10, 1, 100, false),  // launched shell
            (15, 10, 150, false), // foreground wrapper
            (20, 15, 200, true),  // outer agent
            (30, 20, 300, true),  // intentional nested agent
        ],
    )
}

fn identified_frame(pid: u32, verb: &str, payload: &str) -> String {
    format!("\x1b]7770;writer=1:{pid}:{verb}:{payload}\x07")
}

fn writer_snapshot(state: &AppState, sid: &str) -> (bool, Option<String>, Option<String>) {
    let session = state.session_maps.session_states.get(sid).unwrap();
    (
        session.awaiting_input,
        session.wait_request.clone(),
        session.last_error.clone(),
    )
}

// N2: nested native session_start cannot replace a live outer native stream.
// Failure cases: foreign state/error, malformed envelope,
// anonymous shell handback, and an identified nested receipt before the owner.
#[tokio::test]
async fn writer_admission_preserves_outer_native_session_on_both_transports() {
    for http in [false, true] {
        let sid = "writer-nested";
        let (state, silence) = chunk_trace_state(sid);
        set_test_agent(&state, sid, "ego");
        let mut processor = ChunkProcessor::new(None, None);
        processor.writer_processes = Some(writer_process_tree(30));
        let mut rx = state.event_bus.subscribe();
        let mut feed = |processor: &mut ChunkProcessor, bytes: &str| {
            // The hook endpoint refuses writer frames: only anonymous ones use it.
            if http && !bytes.contains("7770;writer=") {
                processor.process_hook_frames(bytes, &silence, sid, &state);
            } else {
                processor.process_chunk(bytes, &silence, sid, &state);
            }
            while let Ok(event) = rx.try_recv() {
                crate::state::tests_support::apply_replay_event(&state, &event);
            }
        };
        // A nested writer arriving first cannot establish capability or ownership.
        feed(&mut processor, &identified_frame(30, "state", "awaiting"));
        assert_eq!(writer_snapshot(&state, sid), (false, None, None));
        for (event, id, data) in [
            ("session_start", None, serde_json::json!({})),
            ("turn_start", None, serde_json::json!({})),
            (
                "modal_open",
                Some("outer-question"),
                serde_json::json!({"kind":"question", "question":"Proceed?"}),
            ),
        ] {
            feed(
                &mut processor,
                &identified_frame(
                    20,
                    "agent-event",
                    &ego_frame("outer", Some("turn"), event, id, data),
                ),
            );
        }
        feed(&mut processor, &identified_frame(20, "state", "awaiting"));
        let expected = (true, Some("outer-question".into()), None);
        assert_eq!(writer_snapshot(&state, sid), expected);
        for bytes in [
            identified_frame(
                30,
                "agent-event",
                &ego_frame(
                    "nested",
                    Some("nested-turn"),
                    "session_start",
                    None,
                    serde_json::json!({}),
                ),
            ),
            identified_frame(30, "state", "prompt"),
            identified_frame(30, "error", "foreign error"),
            "\x1b]7770;writer=2:20:state:idle\x07".into(),
            "\x1b]7770;writer=1:20:writer:state:idle\x07".into(),
            "\x1b]7770;state=busy\x07\x1b]7770;state=prompt\x07\x1b]133;A\x07".into(),
        ] {
            feed(&mut processor, &bytes);
            assert_eq!(writer_snapshot(&state, sid), expected);
        }
        // Matching owner close is still accepted after foreign session_start.
        feed(
            &mut processor,
            &identified_frame(
                20,
                "agent-event",
                &ego_frame(
                    "outer",
                    Some("turn"),
                    "modal_end",
                    Some("outer-question"),
                    serde_json::json!({"outcome":"answered"}),
                ),
            ),
        );
        feed(&mut processor, &identified_frame(20, "state", "busy"));
        assert_eq!(writer_snapshot(&state, sid), (false, None, None));
        // Same-process compaction can replace native session identity.
        for (event, id) in [
            ("session_start", None),
            ("turn_start", None),
            ("modal_open", Some("compacted-question")),
        ] {
            feed(
                &mut processor,
                &identified_frame(
                    20,
                    "agent-event",
                    &ego_frame(
                        "compacted",
                        Some("new-turn"),
                        event,
                        id,
                        serde_json::json!({"kind":"question", "question":"Continue?"}),
                    ),
                ),
            );
        }
        feed(&mut processor, &identified_frame(20, "state", "awaiting"));
        assert_eq!(
            writer_snapshot(&state, sid),
            (true, Some("compacted-question".into()), None)
        );
    }
}

// N3: no envelope retains coarse updates, including before the first valid
// owner envelope. OS-observed PID reuse retires the previous instance capability.
#[tokio::test]
async fn writer_admission_scopes_legacy_and_retires_exited_process_instance() {
    let sid = "writer-legacy";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "ego");
    let mut processor = ChunkProcessor::new(None, None);
    processor.writer_processes = Some(writer_process_tree(20));
    let mut rx = state.event_bus.subscribe();
    let mut feed = |processor: &mut ChunkProcessor, bytes: &str| {
        processor.process_chunk(bytes, &silence, sid, &state);
        while let Ok(event) = rx.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
        writer_snapshot(&state, sid)
    };
    assert_eq!(
        feed(&mut processor, "\x1b]7770;state=awaiting\x07"),
        (true, None, None)
    );
    assert_eq!(
        feed(&mut processor, "\x1b]7770;state=prompt\x07"),
        (false, None, None)
    );
    assert_eq!(
        feed(&mut processor, &identified_frame(20, "state", "awaiting")),
        (true, None, None)
    );
    assert_eq!(
        feed(&mut processor, "\x1b]7770;state=prompt\x07"),
        (true, None, None)
    );
    // The OS sees a new instance at the same PID without shell handback. Its
    // anonymous prompt clears the old wait until it establishes its own path.
    processor.writer_processes = Some(writer::RecordedProcesses::new(
        10,
        Some(20),
        true,
        vec![(10, 1, 100, false), (20, 10, 201, true)],
    ));
    assert_eq!(
        feed(&mut processor, "\x1b]7770;state=prompt\x07"),
        (false, None, None)
    );
    assert_eq!(
        feed(&mut processor, &identified_frame(20, "state", "awaiting")),
        (true, None, None)
    );
    assert_eq!(
        feed(&mut processor, "\x1b]7770;state=prompt\x07"),
        (true, None, None)
    );
    assert_eq!(
        feed(&mut processor, &identified_frame(20, "state", "prompt")),
        (false, None, None)
    );
    // Independently observed shell handback: the owner and its child exited.
    processor.writer_processes = Some(writer::RecordedProcesses::new(
        10,
        Some(10),
        true,
        vec![(10, 1, 100, false)],
    ));
    apply_foreground_agent_observation(&state, sid, 1, None, true, false, "zsh".into());
    assert_eq!(feed(&mut processor, "\x1b]133;A\x07"), (false, None, None));
    assert_eq!(
        feed(&mut processor, &identified_frame(20, "state", "awaiting")),
        (false, None, None)
    );
}

// Binding cases: direct launch, shell exec, non-exec foreground wrapper, and
// ambiguous siblings. Expected output is the lifecycle receipt admitted downstream.
#[test]
fn writer_admission_binds_launch_tree_not_first_writer_or_newest_descendant() {
    for (root, foreground, shell_root, entries, writer_pid, expected) in [
        (
            20,
            30,
            false,
            vec![(20, 1, 200, true), (30, 20, 300, true)],
            20,
            Some("awaiting"),
        ),
        (20, 20, true, vec![(20, 1, 200, true)], 20, Some("awaiting")),
        (
            10,
            15,
            true,
            vec![
                (10, 1, 100, false),
                (15, 10, 150, false),
                (20, 15, 200, true),
            ],
            20,
            Some("awaiting"),
        ),
        (
            10,
            15,
            true,
            vec![
                (10, 1, 100, false),
                (15, 10, 150, false),
                (20, 15, 200, true),
                (30, 15, 300, true),
            ],
            30,
            None,
        ),
    ] {
        let mut processes =
            writer::RecordedProcesses::new(root, Some(foreground), shell_root, entries);
        let mut admission = writer::Admission::default();
        admission.refresh(root, Some(foreground), shell_root, &mut processes);
        let received = admission
            .receive(crate::terminal_grid::TermEvent::Tuic {
                verb: "writer".into(),
                payload: format!("1:{writer_pid}:state:awaiting"),
                line: 0,
            })
            .map(|(event, _)| match event {
                crate::terminal_grid::TermEvent::Tuic { payload, .. } => payload,
                _ => panic!("expected a lifecycle receipt"),
            });
        assert_eq!(received.as_deref(), expected);
    }
}
