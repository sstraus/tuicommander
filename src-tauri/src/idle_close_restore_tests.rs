// Real backend snapshot/restore, with an owned shell standing in for a managed
// process. The maintenance behavior under test is independent of CLI rendering.
fn restore_record(state: &Arc<AppState>, peer: &str) {
    let record = serde_json::json!({"workspaces":{"main":{"savedTerminals":[{
        "tuicSession":peer,"agentType":"claude","parentTuicSession":"forged",
        "managedSessionState":{"child_obligation":{"opened_by":"client","status":"open","recovered":false},"keep_open":false}
    }]}}});
    crate::config::replace_repositories_for_test(serde_json::json!({"repos":{}})).unwrap();
    crate::config::save_and_announce_repositories(
        state,
        serde_json::json!({
            "mutationVersion":1,"repos":[{"id":"/fixture","before":null,"after":record}],"groups":[]
        }),
    )
    .unwrap();
}

fn restored_idle_child(root: &std::path::Path, peer: &str) -> ShellFixture {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    crate::config::restore_saved_orchestrators(&state);
    assert_eq!(
        state
            .session_maps
            .session_parent
            .get(peer)
            .map(|p| p.value().clone()),
        Some("coordinator".into())
    );
    let id = crate::mcp_http::session::spawn_pty_session(
        state.clone(),
        "/bin/sh".into(),
        Some(root.to_string_lossy().into_owned()),
        24,
        80,
        None,
        crate::mcp_http::session::RequestedIdentity {
            tuic_session: Some(peer.into()),
            restored: true,
            ..Default::default()
        },
    )
    .unwrap();
    // Reconnected transport identities are fixture inputs, as in the existing
    // maintenance fixtures; report and idle-close effects use the real owners.
    for (identity, mcp) in [
        (peer, "restored-child-mcp"),
        ("coordinator", "restored-parent-mcp"),
    ] {
        state.peer_agents.insert(
            identity.into(),
            crate::state::PeerAgent {
                tuic_session: identity.into(),
                mcp_session_id: mcp.into(),
                name: identity.into(),
                project: None,
                registered_at: 1,
            },
        );
        state
            .mcp
            .session_to_mcp
            .insert(identity.into(), vec![mcp.into()]);
    }
    let mut snapshot = state.session_maps.session_states.get_mut(&id).unwrap();
    snapshot.agent_type = Some("claude".into());
    snapshot.suggested_actions = Some(vec![]);
    drop(snapshot);
    state.session_maps.shell_states.insert(
        id.clone(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_IDLE),
    );
    let observed = state.session_state_with_shell(&id).unwrap().agent_state;
    assert!(
        matches!(observed.as_deref(), Some("idle" | "completed")),
        "fixture must reach a stopped turn: {observed:?}"
    );
    assert_eq!(
        state
            .session_maps
            .session_parent
            .get(&id)
            .map(|p| p.value().clone()),
        Some("coordinator".into())
    );
    ShellFixture { state, id }
}

fn restore_mail(from: &str, content: &str) -> crate::state::AgentMessage {
    crate::state::AgentMessage {
        id: format!("fixture-{from}-{content}"),
        from_tuic_session: from.into(),
        from_name: from.into(),
        content: content.into(),
        timestamp: 1,
        report: None,
        delivered_via_channel: false,
    }
}

type RestoredWriter = (
    Arc<std::sync::Mutex<Vec<u8>>>,
    Arc<parking_lot::Mutex<Box<dyn std::io::Write + Send>>>,
);

fn restored_writer(state: &AppState, id: &str) -> RestoredWriter {
    let bytes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let original = state
        .session_maps
        .sessions
        .get(id)
        .unwrap()
        .lock()
        .writer
        .clone();
    state.session_maps.sessions.get(id).unwrap().lock().writer = Arc::new(parking_lot::Mutex::new(
        Box::new(crate::test_support::RecordingWriter {
            bytes: bytes.clone(),
        }),
    ));
    (bytes, original)
}

// Catches: restoring a child that already reported reopens its obligation and
// types a reprompt / sends ended_without_result to its parent.
#[tokio::test]
async fn ordinary_restore_reported_child_has_no_reprompt_or_stop_report() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let original = stalled_recovery_fixture();
    let peer = original.id.clone();
    original
        .state
        .push_agent_inbox("coordinator", restore_mail(&peer, "RESULT done"));
    restore_record(&original.state, &peer);
    drop(original);
    let restored = restored_idle_child(root.path(), &peer);
    let (written, _original_writer) = restored_writer(&restored.state, &restored.id);
    let quiet = quiet_agent_tree(&restored.state, &restored.id);
    for now in [0, 15_000, 30_000] {
        report_stops_at(&restored.state, now, &quiet);
    }
    let output = typed(&written);
    let reports = child_reports(&restored.state);
    assert_eq!(
        (output, reports),
        (String::new(), Vec::<serde_json::Value>::new())
    );
}

// Catches: restart drops backend keep_open or BLOCKED and idle-close kills a
// child whose parent still owns that hold.
#[tokio::test]
async fn ordinary_restore_keeps_keep_open_and_blocked_children_alive() {
    for hold in ["keep_open", "blocked"] {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().into());
        let original = stalled_recovery_fixture();
        let peer = original.id.clone();
        match hold {
            "keep_open" => {
                original.state.keep_open_sessions.insert(peer.clone());
            }
            "blocked" => {
                original.state.push_agent_inbox(
                    "coordinator",
                    restore_mail(&peer, "BLOCKED decision needed"),
                );
            }
            _ => unreachable!(),
        }
        restore_record(&original.state, &peer);
        drop(original);
        let restored = restored_idle_child(root.path(), &peer);
        let mut tracker = IdleCloseTracker::default();
        for now in [0, 900_000, 1_800_000] {
            sweep_with_commands(&restored.state, &mut tracker, now, &[]);
        }
        assert!(
            restored
                .state
                .session_maps
                .sessions
                .contains_key(&restored.id),
            "lost {hold} across restart"
        );
    }
}

// Catches: a tab from the current release, whose report/hold state was not
// recorded, is assumed to owe a report and is re-prompted or idle-closed.
#[tokio::test]
async fn ordinary_restore_legacy_unknown_is_held_until_new_work() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let peer = uuid::Uuid::new_v4().to_string();
    crate::config::replace_repositories_for_test(serde_json::json!({"repos":{"/fixture":{
        "workspaces":{"main":{"savedTerminals":[{"tuicSession":peer,"agentType":"claude","parentTuicSession":"coordinator"}]}}
    }}})).unwrap();
    let restored = restored_idle_child(root.path(), &peer);
    let (written, _original_writer) = restored_writer(&restored.state, &restored.id);
    let mut tracker = IdleCloseTracker::default();
    // Catches: startup output of the resumed agent reads as working and is
    // taken for a new task, so the next idle turn is re-prompted.
    let set_turn = |shell: u8, suggested: Option<Vec<String>>| {
        restored
            .state
            .session_maps
            .session_states
            .get_mut(&restored.id)
            .unwrap()
            .suggested_actions = suggested;
        restored
            .state
            .session_maps
            .shell_states
            .insert(restored.id.clone(), std::sync::atomic::AtomicU8::new(shell));
    };
    set_turn(crate::pty::SHELL_BUSY, None);
    assert_eq!(
        restored
            .state
            .session_state_with_shell(&restored.id)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("working")
    );
    sweep_with_commands(&restored.state, &mut tracker, 0, &[]);
    set_turn(crate::pty::SHELL_IDLE, Some(vec![]));
    for now in [0, 15_000, 900_000, 1_800_000] {
        sweep_with_commands(&restored.state, &mut tracker, now, &[]);
    }
    assert_eq!(
        (typed(&written), child_reports(&restored.state)),
        (String::new(), Vec::<serde_json::Value>::new())
    );
    assert!(
        restored
            .state
            .session_maps
            .sessions
            .contains_key(&restored.id)
    );
    // An accepted new task is real new work and releases only the unknown hold.
    restored
        .state
        .push_agent_inbox(&peer, restore_mail("coordinator", "next task"));
    restored.state.agent_read_cursor.insert(peer.clone(), 1);
    let quiet = quiet_agent_tree(&restored.state, &restored.id);
    for now in [2_000_000, 2_015_000] {
        report_stops_at(&restored.state, now, &quiet);
    }
    let reports: Vec<_> = child_reports(&restored.state)
        .into_iter()
        .map(|report| (report["state"].clone(), report["recovery"].clone()))
        .collect();
    assert_eq!(
        reports,
        vec![(
            serde_json::json!("ended_without_result"),
            serde_json::json!("reprompt")
        )],
        "a new task must re-arm recovery"
    );
}
