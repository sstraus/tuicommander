// Catches: ordinary restore keeps only the stable parent edge, so the child
// receives no TUIC_PARENT and its automatic stopped-child report is lost; or no
// TUIC_SPAWNED_CHILD, so its agent gets the instructions of a session of the user.
#[tokio::test]
async fn ordinary_restore_routes_parent_environment_and_stopped_report() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let peer = uuid::Uuid::new_v4().to_string();
    crate::config::replace_repositories_for_test(serde_json::json!({
        "repos":{"/fixture":{"workspaces":{"main":{"savedTerminals":[{
            "tuicSession":peer,"agentType":"ego","parentTuicSession":"parent",
            "managedSessionState":{"child_obligation":{"opened_by":"spawn","status":"open","recovered":false},"keep_open":false}
        }]}}}}
    }))
    .unwrap();
    let state = test_state();
    crate::config::restore_saved_orchestrators(&state);
    assert_eq!(
        state
            .session_maps
            .session_parent
            .get(&peer)
            .map(|p| p.value().clone()),
        Some("parent".into()),
        "startup must first restore the stable parent"
    );
    let pty = crate::mcp_http::session::spawn_pty_session(
        state.clone(), "/bin/sh".into(), Some(root.path().to_string_lossy().into_owned()),
        24, 80, None, crate::mcp_http::session::RequestedIdentity {
            tuic_session: Some(peer.clone()), restored: true,
            startup_command: Some("printf '%s' \"$TUIC_PARENT $TUIC_SPAWNED_CHILD\" > parent-env.tmp; mv parent-env.tmp parent-env; exec /bin/sh".into()),
            ..Default::default()
        },
    ).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !root.path().join("parent-env").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("restored process writes its environment");
    let environment = std::fs::read_to_string(root.path().join("parent-env")).unwrap();
    let parent = state
        .session_maps
        .session_parent
        .get(&pty)
        .map(|p| p.value().clone());
    state
        .session_maps
        .session_states
        .get_mut(&pty)
        .unwrap()
        .agent_type = Some("ego".into());
    crate::pty::mark_session_exited(&pty, &state);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while state.session_maps.pending_exits.contains(&pty) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("exit publication finishes");
    let reports: Vec<_> = state
        .agent_inbox
        .get("parent")
        .map(|mail| {
            mail.iter()
                .filter_map(|m| serde_json::from_str::<serde_json::Value>(&m.content).ok())
                .filter(|m| m["type"] == "child_report")
                .map(|m| m["state"].clone())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        (environment, parent, reports),
        (
            "parent 1".into(),
            Some("parent".into()),
            vec![serde_json::json!("dead")]
        )
    );
}

// Catches: quit cleanup deletes the backend parent before the final tab save.
#[tokio::test]
async fn ordinary_restore_parent_survives_quit_and_second_restart() {
    for separate_identity in [false, true] {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().into());
        let state = test_state();
        let pty = suspend_shell(&state, root.path().to_str().unwrap());
        let peer = if separate_identity {
            uuid::Uuid::new_v4().to_string()
        } else {
            pty.clone()
        };
        state.bind_live_pty(&peer, &pty);
        let record = serde_json::json!({"workspaces":{"main":{"savedTerminals":[{"tuicSession":peer,"agentType":"ego","parentTuicSession":"forged"}]}}});
        let mut backend_record = record.clone();
        backend_record["workspaces"]["main"]["savedTerminals"][0]["parentTuicSession"] =
            serde_json::json!("parent");
        crate::config::replace_repositories_for_test(
            serde_json::json!({"repos":{"/fixture":backend_record}}),
        )
        .unwrap();
        crate::config::restore_saved_orchestrators(&state);
        assert_eq!(
            state
                .session_maps
                .session_parent
                .get(&peer)
                .map(|p| p.value().clone()),
            Some("parent".into()),
            "startup must first restore the stable parent"
        );
        let mut obligation = crate::agent_health::Obligation::open("completed-task");
        obligation.status = crate::agent_health::Owed::Blocked;
        obligation.recovered = true;
        state.child_obligations.insert(peer.clone(), obligation);
        state.keep_open_sessions.insert(pty.clone());
        crate::pty::close_pty_core_with_reason(&state, &pty, false, "app_quit");
        // The fixture has no reader; run the EOF path that follows quit's close.
        crate::pty::mark_session_exited(&pty, &state);
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while state.session_maps.pending_exits.contains(&pty) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        crate::config::save_and_announce_repositories(&state, serde_json::json!({
            "mutationVersion":1,"repos":[{"id":"/fixture","before":record,"after":record}],"groups":[]
        })).unwrap();
        assert_eq!(
            crate::config::load_repositories()["repos"]["/fixture"]["workspaces"]["main"]["savedTerminals"]
                [0]["managedSessionState"],
            serde_json::json!({"child_obligation":{"opened_by":"completed-task","status":"blocked","recovered":true,"unknown":false},"keep_open":true}),
            "quit must retain the backend field set until the final snapshot"
        );
        drop(state);
        let restarted = test_state();
        crate::config::restore_saved_orchestrators(&restarted);
        assert_eq!(
            restarted
                .session_maps
                .session_parent
                .get(&peer)
                .map(|p| p.value().clone()),
            Some("parent".into())
        );
    }
}

// Catches: an old reader retires the stable peer now bound to the resumed PTY.
#[tokio::test]
async fn ordinary_restore_late_reader_keeps_resumed_peer_registration() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let replacement = suspend_shell(&state, root.path().to_str().unwrap());
    let peer = uuid::Uuid::new_v4().to_string();
    state.bind_live_pty(&peer, &replacement);
    let registered = handle_agent(
        &state,
        "127.0.0.1:1234".parse().unwrap(),
        &serde_json::json!({"action":"register","tuic_session":peer}),
        Some("resumed-mcp"),
    );
    assert!(registered.get("error").is_none(), "{registered}");
    state
        .session_maps
        .exit_reasons
        .insert(peer.clone(), "suspended".into());
    crate::pty::mark_session_exited(&peer, &state);
    let registration = state
        .peer_agents
        .get(&peer)
        .map(|p| p.mcp_session_id.clone());
    crate::pty::close_pty_core(&state, &replacement, false);
    assert_eq!(registration, Some("resumed-mcp".into()));
}

// Catches: a saved frontend parent restores a closed child link.
#[tokio::test]
async fn ordinary_restore_closed_child_rejects_launch_parent() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let peer = suspend_shell(&state, root.path().to_str().unwrap());
    state
        .session_maps
        .session_parent
        .insert(peer.clone(), "parent".into());
    crate::pty::mark_session_exited(&peer, &state);
    wait_for_published_exit(&state, &peer).await;
    let record = serde_json::json!({"workspaces":{"main":{"savedTerminals":[{"tuicSession":peer,"agentType":"ego","parentTuicSession":"forged"}]}}});
    crate::config::replace_repositories_for_test(serde_json::json!({"repos":{"/fixture":record}}))
        .unwrap();
    crate::config::save_and_announce_repositories(&state, serde_json::json!({
        "mutationVersion":1,"repos":[{"id":"/fixture","before":record,"after":record}],"groups":[]
    })).unwrap();
    drop(state);
    let restarted = test_state();
    crate::config::restore_saved_orchestrators(&restarted);
    let pty = crate::mcp_http::session::spawn_pty_session(restarted.clone(), "/bin/sh".into(),
        Some(root.path().to_string_lossy().into_owned()),24,80,None,
        crate::mcp_http::session::RequestedIdentity {tuic_session:Some(peer.clone()),restored:true,
            startup_command:Some("printf '%s' \"$TUIC_PARENT\" > parent-env.tmp; mv parent-env.tmp parent-env; exec /bin/sh".into()), ..Default::default()}
    ).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !root.path().join("parent-env").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let environment = std::fs::read_to_string(root.path().join("parent-env")).unwrap();
    let parent = restarted
        .session_maps
        .session_parent
        .get(&pty)
        .map(|p| p.value().clone());
    crate::pty::close_pty_core(&restarted, &pty, false);
    assert_eq!((environment, parent), (String::new(), None));
    assert_eq!(
        restarted
            .session_maps
            .session_parent
            .get(&peer)
            .map(|p| p.value().clone()),
        None
    );
}

// N2: saved/suspended backend metadata has exactly one task disposition.
#[test]
fn managed_obligation_round_trips_open_reported_and_blocked() {
    use crate::agent_health::{ManagedSessionState, Obligation, Owed};
    for (status, expected) in [
        (Owed::Open, "open"),
        (Owed::Reported, "reported"),
        (Owed::Settled, "settled"),
        (Owed::Blocked, "blocked"),
    ] {
        let original = test_state();
        let mut obligation = Obligation::open("task");
        obligation.status = status;
        obligation.recovered = true;
        original
            .child_obligations
            .insert("child".into(), obligation);
        let saved =
            serde_json::to_value(ManagedSessionState::capture(&original, "child", None, true))
                .unwrap();
        assert_eq!(
            saved,
            serde_json::json!({"child_obligation":{"opened_by":"task","status":expected,"recovered":true,"unknown":false},"keep_open":false})
        );
        let restarted = test_state();
        serde_json::from_value::<ManagedSessionState>(saved.clone())
            .unwrap()
            .restore(&restarted, "child", None);
        assert_eq!(
            serde_json::to_value(ManagedSessionState::capture(
                &restarted, "child", None, true
            ))
            .unwrap(),
            saved
        );
    }
}

// Catches: only coordinator names are restored, so the restart notice of a bot
// names an absent worker by its raw identity.
#[test]
fn restored_absent_worker_keeps_its_saved_name_for_the_bot() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let peer = uuid::Uuid::new_v4().to_string();
    crate::config::replace_repositories_for_test(serde_json::json!({
        "repos":{"/fixture":{"workspaces":{"main":{"savedTerminals":[{
            "name":"fix-login","tuicSession":peer,"agentType":"claude","parentTuicSession":"bot",
            "managedSessionState":{"child_obligation":{"opened_by":"spawn","status":"open","recovered":false},"keep_open":false}
        }]}}}}
    }))
    .unwrap();
    let state = test_state();
    crate::config::restore_saved_orchestrators(&state);
    let names: Vec<String> = crate::agent_health::interrupted_workers(&state, "bot")
        .into_iter()
        .map(|(_, name)| name)
        .collect();
    assert_eq!(names, ["fix-login"]);
}
