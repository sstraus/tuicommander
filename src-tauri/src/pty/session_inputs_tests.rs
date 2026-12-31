// Inputs of `session_state_with_shell` written outside the accumulator lane
// must still reach clients as `session-state-changed` (#3159-eee1).

/// The next `SessionStateChanged` of `sid` that `accept` admits, or `None`
/// after one second.
async fn next_published_state(
    bus: &mut crate::app_event_bus::AppEventReceiver,
    sid: &str,
    accept: impl Fn(&crate::state::SessionState) -> bool,
) -> Option<Arc<crate::state::SessionState>> {
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            match bus.recv().await {
                Ok(crate::state::AppEvent::SessionStateChanged { session_id, state })
                    if session_id == sid && accept(&state) =>
                {
                    return Some(state);
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
    .await
    .ok()
    .flatten()
}

/// Catches: an off-lane input change that leaves clients on the stale working
/// snapshot. A Claude turn ended while a descendant still ran; the descendant
/// exits and the next process snapshot clears `background_work` with no PTY
/// event, so a quiet agent stayed `working` in every UI.
#[tokio::test]
async fn background_work_cleared_by_process_snapshot_pushes_idle_state() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "background-work-cleared";
    agent_session(&state, sid, SHELL_IDLE);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .background_work = true;
    let mut bus = state.event_bus.subscribe();
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    state.emit_pty_event(crate::state::AppEvent::PtyActivity {
        session_id: sid.into(),
    });
    let baseline = next_published_state(&mut bus, sid, |_| true)
        .await
        .expect("the accumulator publishes the first snapshot");
    assert_eq!(baseline.agent_state.as_deref(), Some("working"));
    assert!(baseline.background_work);

    state
        .process_snapshot_cache
        .store(Some(vec![process(10, 1, "claude", "claude")]));
    assert!(refresh_background_work_from_cached_snapshot(
        &state,
        sid,
        10,
        "claude",
        0,
        state.process_snapshot_cache.load(),
    ));
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .and_then(|snapshot| snapshot.agent_state)
            .as_deref(),
        Some("idle"),
        "precondition: the read-time snapshot is idle"
    );

    let pushed = next_published_state(&mut bus, sid, |snapshot| {
        snapshot.agent_state.as_deref() != Some("working")
    })
    .await;
    assert_eq!(
        pushed
            .as_ref()
            .and_then(|snapshot| snapshot.agent_state.as_deref()),
        Some("idle"),
        "clients must receive the idle snapshot the server now reports"
    );
}

/// Catches a parked command changing the queue without notifying subscribers.
#[tokio::test]
async fn parked_enqueue_publishes_queue_count_without_another_pty_event() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "parked-enqueue-snapshot";
    crate::state::tests_support::insert_dummy_session(&state, sid);
    agent_session(&state, sid, SHELL_BUSY);
    let mut bus = state.event_bus.subscribe();
    crate::state::AppState::spawn_session_state_accumulator(state.clone());
    state.emit_pty_event(crate::state::AppEvent::PtyActivity {
        session_id: sid.into(),
    });
    let baseline = next_published_state(&mut bus, sid, |_| true)
        .await
        .expect("initial queue snapshot");
    assert_eq!(baseline.queued_commands, 0);

    let enqueue = crate::pty::enqueue_user_command(&state, sid, "queued command", None).unwrap();
    assert!(enqueue.accepted && !enqueue.typed);
    assert_eq!(enqueue.queued, 1);

    let pushed = next_published_state(&mut bus, sid, |snapshot| snapshot.queued_commands == 1)
        .await
        .expect("parked enqueue must publish without a follow-up PTY event");
    assert_eq!(pushed.queued_commands, 1);
}

type InputStep = fn(&AppState, &str);

fn set_background_work(state: &AppState, sid: &str) {
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .background_work = true;
}

fn set_native_state(state: &AppState, sid: &str, native: NativeActivity) {
    state
        .session_maps
        .silence_states
        .get(sid)
        .unwrap()
        .lock()
        .native_state = native;
}

/// Catches: a new input of `session_state_with_shell` added without the
/// publisher, which is how every earlier round of this defect came back. Each
/// row changes one input through its own setter, outside the accumulator lane,
/// and the changed snapshot must reach clients.
#[tokio::test]
async fn every_session_input_setter_publishes_its_snapshot_change() {
    let rows: [(&str, &str, u8, InputStep, InputStep); 8] = [
        (
            "process snapshot clears background work",
            "claude",
            SHELL_IDLE,
            set_background_work,
            |state, sid| {
                state
                    .process_snapshot_cache
                    .store(Some(vec![process(10, 1, "claude", "claude")]));
                refresh_background_work_from_cached_snapshot(
                    state,
                    sid,
                    10,
                    "claude",
                    0,
                    state.process_snapshot_cache.load(),
                );
            },
        ),
        (
            "explicit idle arms the background probe",
            "claude",
            SHELL_IDLE,
            |_, _| {},
            |state, sid| arm_explicit_idle_background_probe(state, sid, 0),
        ),
        (
            "busy invalidates the background probe",
            "claude",
            SHELL_IDLE,
            |state, sid| arm_explicit_idle_background_probe(state, sid, 0),
            |state, sid| invalidate_background_probe_boundary_locked(state, sid),
        ),
        (
            "ready screen arms the foreground probe",
            "claude",
            SHELL_IDLE,
            |_, _| {},
            |state, sid| {
                let silence = state.session_maps.silence_states.get(sid).unwrap().clone();
                assert_eq!(
                    foreground_probe(state, sid, &silence),
                    ForegroundProbe::Pending
                );
            },
        ),
        (
            "ego state frame takes owned work",
            "ego",
            SHELL_IDLE,
            |state, sid| set_native_state(state, sid, NativeActivity::Idle),
            |state, sid| note_ego_owned_work(state, sid, "busy"),
        ),
        (
            "native idle hook takes authority over the process verdict",
            "claude",
            SHELL_IDLE,
            |state, sid| {
                set_background_work(state, sid);
                set_native_state(state, sid, NativeActivity::Busy);
            },
            |state, sid| transition_explicit_shell_state(state, sid, SHELL_IDLE, "idle", true),
        ),
        (
            "hook activity ends a flagged stall",
            "claude",
            SHELL_BUSY,
            |state, sid| crate::agent_health::flag_stall_for_test(state, sid, 0),
            |state, sid| crate::agent_health::restart_silence(state, sid),
        ),
        (
            "foreground process blocks the composer",
            "claude",
            SHELL_IDLE,
            |_, _| {},
            |state, sid| {
                apply_foreground_agent_observation(
                    state,
                    sid,
                    1,
                    Some("claude".into()),
                    false,
                    true,
                    "claude".into(),
                );
            },
        ),
    ];
    for (name, agent, shell, setup, write) in rows {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let sid = "session-input-setter";
        agent_session(&state, sid, shell);
        state
            .session_maps
            .session_states
            .get_mut(sid)
            .unwrap()
            .agent_type = Some(agent.into());
        setup(&state, sid);
        let mut bus = state.event_bus.subscribe();
        crate::state::AppState::spawn_session_state_accumulator(state.clone());
        state.emit_pty_event(crate::state::AppEvent::PtyActivity {
            session_id: sid.into(),
        });
        let before = next_published_state(&mut bus, sid, |_| true)
            .await
            .unwrap_or_else(|| panic!("{name}: no baseline publish"));

        write(&state, sid);
        let after = state.session_state_with_shell(sid).unwrap();
        assert_ne!(
            *before, after,
            "{name}: precondition, the setter moves the snapshot"
        );
        let pushed = next_published_state(&mut bus, sid, |published| *published == after).await;
        assert!(
            pushed.is_some(),
            "{name}: the changed snapshot never reached clients \
             (agent_state {:?} -> {:?}, stalled {} -> {})",
            before.agent_state,
            after.agent_state,
            before.stalled,
            after.stalled,
        );
    }
}

/// Catches: the second call of the same tool takes the command away from the open approval
/// without an event, so a desktop view keeps a dialog identity that the host refuses
/// (#3895-84f0).
#[tokio::test]
async fn a_changed_approval_command_pushes_the_new_dialog_identity() {
    let sid = "approval-identity-push";
    let (state, mut processor) = claude_permission_state(sid);
    let events = recorded_claude_permissions("accept");
    let mut bus = state.event_bus.subscribe();
    for event in &events[1..4] {
        feed_claude_permission(&state, &mut processor, sid, event);
    }
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: sid.into(),
        parsed: serde_json::json!({
            "type": "choice-prompt", "title": "Do you want to proceed?",
            "command": "touch permission-proof.txt",
            "options": [
                {"key": "1", "label": "Yes", "highlighted": true, "destructive": false},
                {"key": "2", "label": "No", "highlighted": false, "destructive": true},
            ],
        })
        .into(),
    });
    let id = |snapshot: &crate::state::SessionState| {
        snapshot
            .choice_prompt
            .as_ref()
            .and_then(|prompt| prompt.dialog_id.clone())
    };
    next_published_state(&mut bus, sid, |snapshot| {
        id(snapshot).is_some_and(|id| id.starts_with("1-"))
    })
    .await
    .expect("the approval is published with its command");

    let mut parallel = events[2].clone();
    parallel["tool_use_id"] = "parallel-call".into();
    feed_claude_permission(&state, &mut processor, sid, &parallel);
    next_published_state(&mut bus, sid, |snapshot| {
        id(snapshot).as_deref() == Some("1")
    })
    .await
    .expect("clients must receive the identity that the host compares");
}
