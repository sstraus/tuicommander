fn suspend_shell(state: &Arc<AppState>, cwd: &str) -> String {
    let mut command = portable_pty::CommandBuilder::new("/bin/sh");
    command.arg("-i");
    suspend_program(state, cwd, command)
}

fn suspend_program(
    state: &Arc<AppState>,
    cwd: &str,
    mut command: portable_pty::CommandBuilder,
) -> String {
    let sid = uuid::Uuid::new_v4().to_string();
    use portable_pty::{PtySize, native_pty_system};
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    command.cwd(cwd);
    let child = pair.slave.spawn_command(command).unwrap();
    let writer = pair.master.take_writer().unwrap();
    state.session_maps.sessions.insert(
        sid.clone(),
        parking_lot::Mutex::new(crate::state::PtySession {
            launch_receipt: None,
            writer: Arc::new(parking_lot::Mutex::new(writer)),
            master: pair.master,
            _child: child,
            paused: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            worktree: None,
            initial_cwd: Some(cwd.into()),
            cwd: Some(cwd.into()),
            display_name: Some("Durable shell".into()),
            display_name_is_custom: false,
            display_name_from_spawn: false,
            is_remote: false,
            shell: "/bin/sh".into(),
        }),
    );
    state
        .metrics
        .active_sessions
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    state.bind_live_pty(&sid, &sid);
    state
        .session_maps
        .session_states
        .insert(sid.clone(), Default::default());
    state.session_maps.shell_states.insert(
        sid.clone(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_IDLE),
    );
    sid
}

// Catches: the backend refusing to end an idle PTY when no WebView or SSE client exists.
#[tokio::test]
async fn suspend_works_with_no_ui_attached() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    let pid = state
        .session_maps
        .sessions
        .get(&sid)
        .unwrap()
        .lock()
        ._child
        .process_id()
        .unwrap();
    assert!(
        state
            .session_maps
            .sessions
            .get(&sid)
            .unwrap()
            .lock()
            ._child
            .try_wait()
            .unwrap()
            .is_none()
    );
    let result = suspend(&state, &sid).await;
    let still_live = state.session_maps.sessions.contains_key(&sid);
    crate::pty::close_pty_core_with_reason(&state, &sid, false, "test_cleanup");
    assert_eq!(result, serde_json::json!({"ok": true}));
    assert!(!still_live, "successful suspend must actually end the PTY");
    // Closing removes the PTY synchronously, but may hand off the child to a
    // background reaper. Wait for the OS to report that the child is gone.
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            // SAFETY: signal zero only probes the fixture child; it sends no signal.
            if unsafe { libc::kill(pid as libc::pid_t, 0) } == -1 {
                assert_eq!(
                    std::io::Error::last_os_error().raw_os_error(),
                    Some(libc::ESRCH),
                    "expected the shell PID to no longer exist"
                );
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the shell process must have exited and been reaped");
}

// Catches: reporting a successful suspend without durable data for the next frontend.
#[tokio::test]
async fn suspended_record_survives_restart_and_frontend_renders_it() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    let result = suspend(&state, &sid).await;
    crate::pty::close_pty_core_with_reason(&state, &sid, false, "test_cleanup");
    assert_eq!(result, serde_json::json!({"ok": true}));
    drop(state);
    let bytes = std::fs::read(root.path().join("suspended-sessions.json")).unwrap();
    let records: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(records[&sid]["tuic_session"], sid);
    assert_eq!(records[&sid]["cwd"], root.path().to_str().unwrap());
    assert_eq!(records[&sid]["reason"], "user");
    let restarted = test_state();
    let rendered = crate::mcp_http::suspended_routes::dispatch(
        restarted,
        serde_json::json!({"action": "list"}),
    )
    .await
    .unwrap();
    assert_eq!(rendered[&sid]["name"], "Durable shell");
    assert_eq!(rendered[&sid]["tuic_session"], sid);
}

// Catches: moving suspend to Rust either bypasses busy guards or refuses idle shells.
#[tokio::test]
async fn refusal_rules_unchanged() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    // The agent's turn is over: only the listed work can refuse the suspend.
    state.session_maps.shell_states.insert(
        sid.clone(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_IDLE),
    );
    for (candidate, reason) in [
        (
            crate::state::SessionState {
                awaiting_input: true,
                ..Default::default()
            },
            "waiting for input",
        ),
        (
            crate::state::SessionState {
                agent_type: Some("claude".into()),
                background_work: true,
                ..Default::default()
            },
            "background job running",
        ),
        (
            crate::state::SessionState {
                agent_type: Some("claude".into()),
                foreground_input_blocked: true,
                ..Default::default()
            },
            "agent working",
        ),
    ] {
        state
            .session_maps
            .session_states
            .insert(sid.clone(), candidate);
        assert_eq!(
            suspend(&state, &sid).await["error"],
            format!("Cannot suspend: {reason}")
        );
        assert!(state.session_maps.sessions.contains_key(&sid));
    }
    state
        .session_maps
        .session_states
        .insert(sid.clone(), Default::default());
    let result = suspend(&state, &sid).await;
    crate::pty::close_pty_core_with_reason(&state, &sid, false, "test_cleanup");
    assert_eq!(result, serde_json::json!({"ok": true}));
}

// Catches: an idle ego becoming suspendable before its descendant probe resolves.
#[tokio::test]
async fn idle_ego_pending_probe_still_refuses_suspend_2018() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    {
        let mut session = state.session_maps.session_states.get_mut(&sid).unwrap();
        session.agent_type = Some("ego".into());
        session.background_probe_turn_epoch = Some(session.turn_epoch);
    }

    let result = suspend(&state, &sid).await;
    let still_live = state.session_maps.sessions.contains_key(&sid);
    crate::pty::close_pty_core_with_reason(&state, &sid, false, "test_cleanup");
    assert_eq!(result["error"], "Cannot suspend: agent working");
    assert!(
        still_live,
        "an unresolved descendant probe must protect the PTY"
    );
}

// Catches: losing a live session when durable storage fails before the close.
#[tokio::test]
async fn suspend_storage_failure_keeps_the_live_pty() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    std::fs::write(root.path().join("suspended-sessions.json"), "broken JSON").unwrap();
    let result = suspend(&state, &sid).await;
    let live = state.session_maps.sessions.contains_key(&sid);
    crate::pty::close_pty_core_with_reason(&state, &sid, false, "test_cleanup");
    assert!(result.get("error").is_some());
    assert!(live);
}

// Catches: a backend resume losing the stable peer identity or leaving no real PTY.
#[tokio::test]
async fn suspended_shell_resumes_from_disk_with_the_same_identity() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    assert_eq!(suspend(&state, &sid).await, serde_json::json!({"ok": true}));
    drop(state);
    let restarted = test_state();
    let result = crate::mcp_http::suspended_routes::dispatch(
        restarted.clone(),
        serde_json::json!({"action": "resume", "tuicSession": sid}),
    )
    .await
    .unwrap();
    let session = result["session_id"].as_str().unwrap();
    let is_live = restarted.session_maps.sessions.contains_key(session);
    let identity = restarted
        .session_maps
        .live_pty_by_tuic_session
        .get(&sid)
        .map(|entry| entry.value().clone());
    eventually("retired record of a ready shell", || {
        !crate::suspended_sessions::list()
            .unwrap()
            .contains_key(&sid)
    })
    .await;
    crate::pty::close_pty_core_with_reason(&restarted, session, false, "test_cleanup");
    assert!(is_live);
    assert_eq!(identity.as_deref(), Some(session));
}

// Catches: Resume reuses a tombstoned PTY key and the next Suspend rejects the live shell as exited.
#[tokio::test]
async fn resumed_idle_shell_can_suspend_again_without_inheriting_the_old_exit() {
    async fn wait_for_idle(events: &mut crate::app_event_bus::AppEventReceiver, id: &str) {
        // Setup readiness, not the behavior's timing: Resume starts the reader
        // before the shell finishes startup. Await its real client-visible signal.
        tokio::time::timeout(std::time::Duration::from_secs(120), async {
            loop {
                if let crate::state::AppEvent::PtyParsed { session_id, parsed } = events
                    .recv()
                    .await
                    .expect("PTY event stream must stay open")
                    && session_id == id
                    && parsed["type"] == "shell-state"
                    && parsed["state"] == "idle"
                {
                    break;
                }
            }
        })
        .await
        .expect("shell startup never published idle readiness");
    }

    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().to_path_buf());
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    let mut events = state.event_bus.subscribe();
    let id = crate::mcp_http::session::spawn_pty_session(
        state.clone(),
        crate::test_support::host_shell().0.into(),
        Some(root.path().to_string_lossy().into_owned()),
        24,
        80,
        None,
        crate::mcp_http::session::RequestedIdentity::default(),
    )
    .expect("real idle shell must start");
    wait_for_idle(&mut events, &id).await;
    let record = crate::suspended_sessions::suspend(&state, &id, &serde_json::Value::Null)
        .expect("first suspend must work");
    let resumed = crate::mcp_http::suspended_routes::dispatch(
        state.clone(),
        serde_json::json!({"action": "resume", "tuicSession": record.tuic_session}),
    )
    .await
    .expect("resume must work");
    let resumed_id = resumed["session_id"].as_str().unwrap();
    wait_for_idle(&mut events, resumed_id).await;
    let second = crate::suspended_sessions::suspend(&state, resumed_id, &serde_json::Value::Null);
    crate::pty::close_pty_core_with_reason(&state, resumed_id, false, "test_cleanup");
    assert!(
        second.is_ok(),
        "resumed idle shell must suspend again: {second:?}"
    );
    assert_ne!(resumed_id, id, "a replacement must have its own PTY key");
    assert_eq!(second.unwrap().tuic_session, record.tuic_session);
}

// Catches: simultaneous tab/mail wakes spawning two PTYs or rejecting the second caller.
#[tokio::test]
async fn concurrent_wakes_spawn_one_pty() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    assert_eq!(suspend(&state, &sid).await, serde_json::json!({"ok": true}));
    let request = serde_json::json!({"action": "resume", "tuicSession": sid});
    let (first, second) = tokio::join!(
        crate::mcp_http::suspended_routes::dispatch(state.clone(), request.clone()),
        crate::mcp_http::suspended_routes::dispatch(state.clone(), request),
    );
    let live: Vec<_> = state
        .session_maps
        .sessions
        .iter()
        .map(|entry| entry.key().clone())
        .collect();
    for id in &live {
        crate::pty::close_pty_core_with_reason(&state, id, false, "test_cleanup");
    }
    assert_eq!(live.len(), 1);
    assert!(first.is_ok(), "first wake failed: {first:?}");
    assert!(second.is_ok(), "second wake failed: {second:?}");
    assert_eq!(first.unwrap()["session_id"], second.unwrap()["session_id"]);
}

// Catches: failed wake deleting the only durable tab or hiding the failure reason.
#[tokio::test]
async fn resume_failure_reports_reason_and_keeps_record() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let cwd = root.path().join("removed");
    std::fs::create_dir(&cwd).unwrap();
    let sid = suspend_shell(&state, cwd.to_str().unwrap());
    suspend(&state, &sid).await;
    std::fs::remove_dir(&cwd).unwrap();
    let error = crate::session_wake::ensure_live(&state, &sid).unwrap_err();
    assert!(
        error.contains("working directory is unavailable"),
        "{error}"
    );
    assert!(
        crate::suspended_sessions::list()
            .unwrap()
            .contains_key(&sid)
    );
    assert!(state.session_maps.sessions.is_empty());
}

// Catches: mail remaining inbox-only without restoring the addressed durable peer.
#[tokio::test]
async fn mail_to_hibernated_peer_resumes_it() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    register_peer(&state, &sid, "sleeping", "sleeping-mcp");
    register_peer(&state, TEST_UUID_A, "sender", "sender-mcp");
    suspend(&state, &sid).await;
    let response = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":sid, "message":"retained payload"}),
        Some("sender-mcp"),
    );
    let live = state.live_pty_for_peer(&sid);
    let inbox_count = state.agent_inbox.get(&sid).map(|inbox| inbox.len());
    if let Some(id) = &live {
        crate::pty::close_pty_core_with_reason(&state, id, false, "test_cleanup");
    }
    assert!(response.get("error").is_none(), "{response}");
    assert!(live.is_some(), "{response}");
    assert_eq!(inbox_count, Some(1));
}

// Catches: a resumed PTY no longer resolving through the peer's stable identity.
#[tokio::test]
async fn resumed_pty_keeps_tuic_session_and_peer_resolves() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    register_peer(&state, &sid, "retained-peer", "peer-mcp");
    suspend(&state, &sid).await;
    let live = crate::session_wake::ensure_live(&state, &sid).unwrap();
    let resolved = state.live_pty_for_peer(&sid);
    crate::pty::close_pty_core_with_reason(&state, &live, false, "test_cleanup");
    assert_eq!(resolved.as_deref(), Some(live.as_str()));
    assert_ne!(live, sid);
}

// Catches: list/status overlooking retained sessions while the WebView is absent.
#[tokio::test]
async fn hibernated_session_is_visible_in_mcp_list_and_status() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    suspend(&state, &sid).await;
    let status = handle_session(
        &state,
        &serde_json::json!({"action":"status", "session_id":sid}),
        None,
    );
    assert_eq!(status["state"], "hibernated");
    let list = handle_session(&state, &serde_json::json!({"action":"list"}), None);
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .any(|row| row["tuic_session"] == sid && row["state"] == "hibernated")
    );
}

// Catches: a foreground probe during resumed shell startup dropping or duplicating queued input.
#[tokio::test]
async fn submit_to_hibernated_session_resumes_then_delivers_once() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    AppState::spawn_session_state_accumulator(state.clone());
    let identity = uuid::Uuid::new_v4().to_string();
    let startup = root.path().join("startup.sh");
    let shell_started = root.path().join("shell-started");
    let release_shell = root.path().join("release-shell");
    let script = root.path().join("owned-composer.sh");
    let receipt = root.path().join("receipt");
    // Keep the real PTY root in the shell until the foreground probe has run.
    std::fs::write(
        &startup,
        ": > shell-started\nwhile [ ! -f release-shell ]; do sleep 0.01; done\nexec /bin/sh \"$@\"\n",
    )
    .unwrap();
    // Owned protocol fixture, not a claim about any vendor CLI: the reader publishes
    // readiness, accepts one complete input line, and records the observable effect.
    // Hold the redirection open until the observer has read the empty file. This
    // replays the open-before-write race without depending on scheduler timing.
    std::fs::write(&script, "#!/bin/sh\n[ \"$1\" = --help ] && exit 2\nprintf '\\033]7770;state=idle\\007'\nwhile IFS= read -r line; do\n  exec 3>> receipt\n  while [ ! -f release-receipt ]; do sleep 0.01; done\n  printf '%s\\n' \"$line\" >&3\n  exec 3>&-\ndone\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let record = crate::suspended_sessions::SuspendedSession {
        tuic_session: identity.clone(),
        session_id: "old-pty".into(),
        cwd: root.path().to_string_lossy().into_owned(),
        shell: "/bin/sh ./startup.sh".into(),
        agent_type: Some("claude".into()),
        agent_session_id: Some(KNOWN_CONVERSATION.into()),
        launch_command: Some(format!(
            "{} {}",
            known_conversation("claude", root.path()),
            crate::prompt::shell_quote(script.to_str().unwrap())
        )),
        ..Default::default()
    };
    std::fs::write(
        root.path().join("suspended-sessions.json"),
        serde_json::to_vec(&std::collections::BTreeMap::from([(
            identity.clone(),
            record,
        )]))
        .unwrap(),
    )
    .unwrap();
    let response = crate::mcp_http::mcp_transport_session_agent::handle_session_submit(
        &state,
        &serde_json::json!({"action": "submit", "session_id":identity, "input":"deliver-once"}),
        false,
    )
    .await;
    let live = state
        .live_pty_for_peer(&identity)
        .expect("resume must spawn a PTY");
    let startup_observed = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while !shell_started.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let detected = crate::pty::refresh_session_agent(&state, &live);
        detected.is_none()
            && state
                .session_maps
                .session_states
                .get(&live)
                .is_some_and(|session| {
                    session.foreground_probe_generation != 0 && !session.foreground_input_blocked
                })
    })
    .await;
    std::fs::write(release_shell, "").unwrap();
    let observed = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            if let Ok(bytes) = std::fs::read_to_string(&receipt) {
                std::fs::write(root.path().join("release-receipt"), "").unwrap();
                // A readable file only proves that the shell opened its
                // redirection, not that printf has finished writing the line.
                if bytes.ends_with('\n') {
                    break bytes;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    crate::pty::close_pty_core_with_reason(&state, &live, false, "test_cleanup");
    assert_eq!(response["status"], "resuming", "{response}");
    assert_eq!(
        startup_observed,
        Ok(true),
        "the probe must see the startup shell"
    );
    assert_eq!(
        observed.expect("the composer must receive the queued line"),
        "deliver-once\n"
    );
    assert_eq!(std::fs::read_to_string(receipt).unwrap(), "deliver-once\n");
}

// Catches: shared wake spawning a replacement rather than continuing the stopped PTY.
#[tokio::test]
async fn standby_session_wakes_through_the_same_entry_point() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    let pgid = state
        .session_maps
        .sessions
        .get(&sid)
        .unwrap()
        .lock()
        .master
        .process_group_leader()
        .unwrap();
    // SAFETY: the process group belongs exclusively to this test's shell fixture.
    assert_eq!(unsafe { libc::kill(-pgid, libc::SIGSTOP) }, 0);
    state
        .session_maps
        .standby_sessions
        .insert(sid.clone(), pgid);
    let result = crate::session_wake::ensure_live(&state, &sid);
    let parked = state.session_maps.standby_sessions.contains_key(&sid);
    let count = state.session_maps.sessions.len();
    crate::pty::close_pty_core_with_reason(&state, &sid, false, "test_cleanup");
    assert_eq!(result.unwrap(), sid);
    assert!(!parked);
    assert_eq!(count, 1);
}

// Catches: mail addressed by a retained terminal alias being rejected instead of waking its peer.
#[tokio::test]
async fn mail_to_hibernated_peer_by_terminal_alias_resumes_it() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    state
        .session_maps
        .term_aliases
        .insert(sid.clone(), "sleeping-tab".into());
    register_peer(&state, &sid, "sleeping-peer", "sleeping-mcp");
    register_peer(&state, TEST_UUID_A, "sender", "sender-mcp");
    suspend(&state, &sid).await;
    let response = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":"sleeping-tab", "message":"wake through the listed alias"}),
        Some("sender-mcp"),
    );
    let live = state.live_pty_for_peer(&sid);
    let inbox_count = state.agent_inbox.get(&sid).map(|inbox| inbox.len());
    if let Some(id) = &live {
        crate::pty::close_pty_core_with_reason(&state, id, false, "test_cleanup");
    }
    assert!(
        response.get("error").is_none(),
        "alias mail rejected: {response}"
    );
    assert!(
        live.is_some(),
        "alias mail did not wake recipient: {response}"
    );
    assert_eq!(inbox_count, Some(1));
}

// Contract inputs: retained peer, original parent, open/already-reported task,
// same-process/restarted server. Metadata cannot replace the original parent.
// Catches: resume loses parent routing or reopens a task already reported.
#[tokio::test]
async fn managed_suspend_resume_preserves_parent_and_report_obligation() {
    for (restart, reported) in [(false, false), (false, true), (true, false), (true, true)] {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().into());
        let state = test_state();
        let sid = suspend_shell(&state, root.path().to_str().unwrap());
        let parent = uuid::Uuid::new_v4().to_string();
        let addr = "127.0.0.1:1234".parse().unwrap();
        for (peer, mcp) in [(&sid, "child-mcp"), (&parent, "parent-mcp")] {
            let registered = handle_agent(
                &state,
                addr,
                &serde_json::json!({"action":"register", "tuic_session":peer}),
                Some(mcp),
            );
            assert!(registered.get("error").is_none(), "{registered}");
        }
        state
            .session_maps
            .session_parent
            .insert(sid.clone(), parent.clone());
        if reported {
            let sent = handle_agent(
                &state,
                addr,
                &serde_json::json!({"action":"send", "to":"parent", "message":"RESULT before suspend"}),
                Some("child-mcp"),
            );
            assert!(sent.get("error").is_none(), "{sent}");
            assert_eq!(
                state
                    .agent_inbox
                    .get(&parent)
                    .unwrap()
                    .back()
                    .unwrap()
                    .content,
                "RESULT before suspend"
            );
        }
        crate::suspended_sessions::suspend(&state, &sid,
            &serde_json::json!({"parent_session":"not-the-parent", "parentSession":"not-the-parent"}))
            .expect("real suspend must succeed");
        if restart {
            // Ordinary metadata may predate suspend. The retained record owns
            // the task, even if a legacy tab omits it or an old snapshot differs.
            let mut tab =
                serde_json::json!({"tuicSession":sid,"agentType":"ego","parentTuicSession":parent});
            if !reported {
                tab["managedSessionState"] = serde_json::json!({
                    "child_obligation":{"opened_by":"stale","status":"reported","recovered":true},
                    "keep_open":false
                });
            }
            crate::config::replace_repositories_for_test(serde_json::json!({
                "repos":{"/fixture":{"workspaces":{"main":{"savedTerminals":[tab]}}}}
            }))
            .unwrap();
        }
        let state = if restart { test_state() } else { state };
        if restart {
            crate::config::restore_saved_orchestrators(&state);
        }
        // The parent also reconnects after restart; its registration is not
        // part of the child's retained authority or restored from child data.
        if restart {
            handle_agent(
                &state,
                addr,
                &serde_json::json!({"action":"register", "tuic_session":parent}),
                Some("parent-mcp"),
            );
        }
        let resumed =
            crate::session_wake::ensure_live(&state, &sid).expect("real resume must succeed");
        // Reconnect the child's MCP transport under its stable identity.
        handle_agent(
            &state,
            addr,
            &serde_json::json!({"action":"register", "tuic_session":sid}),
            Some("child-mcp"),
        );
        let parent_after = state
            .session_maps
            .session_parent
            .get(&resumed)
            .map(|p| p.value().clone());
        let sent = handle_agent(
            &state,
            addr,
            &serde_json::json!({"action":"send", "to":"parent", "message":"REPORT still running",
                "report":{"state":"progress"}}),
            Some("child-mcp"),
        );
        let progress = state.agent_inbox.get(&parent).and_then(|mail| {
            mail.iter()
                .find(|m| m.id == sent["message_id"].as_str().unwrap_or_default())
                .map(|m| m.content.clone())
        });
        let mut inbox = state.subscribe_agent_inbox(&parent);
        // A shell fixture supplies real PTY lifecycle; mark its agent identity only
        // for the stopped-child report seam. Live evidence covers native ego OSC.
        state
            .session_maps
            .session_states
            .get_mut(&resumed)
            .unwrap()
            .agent_type = Some("ego".into());
        crate::pty::mark_session_exited(&resumed, &state);
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if state.agent_inbox.get(&parent).is_some_and(|mail| {
                    mail.iter().any(|m| {
                        serde_json::from_str::<serde_json::Value>(&m.content).is_ok_and(|v| {
                            v["type"] == "state_change"
                                && v["state"] == "exited"
                                && v["session_id"] == resumed
                        })
                    })
                }) {
                    break;
                }
                inbox.changed().await.expect("parent inbox must stay open");
            }
        })
        .await
        .expect("fixture exit must reach the parent");
        let reports = state.agent_inbox.get(&parent).map_or(0, |mail| {
            mail.iter()
                .filter(|m| m.content.contains("\"type\":\"child_report\""))
                .count()
        });
        crate::pty::close_pty_core_with_reason(&state, &resumed, false, "test_cleanup");
        assert_eq!(
            parent_after.as_deref(),
            Some(parent.as_str()),
            "restart={restart} reported={reported}"
        );
        assert_eq!(
            progress.as_deref(),
            Some("REPORT still running"),
            "restart={restart} reported={reported}: {sent}"
        );
        assert_eq!(
            reports,
            usize::from(!reported),
            "restart={restart} reported={reported}"
        );
    }
    // An ordinary close creates no suspend authority, even when the caller
    // later requests the former stable identity with restored=true.
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    state
        .session_maps
        .session_parent
        .insert(sid.clone(), "old-parent".into());
    crate::pty::close_pty_core_with_reason(&state, &sid, false, "closed");
    crate::pty::mark_session_exited(&sid, &state);
    crate::pty::wait_for_injection_queue();
    let resumed = crate::mcp_http::session::spawn_pty_session(
        state.clone(),
        "/bin/sh".into(),
        Some(root.path().to_string_lossy().into_owned()),
        24,
        80,
        None,
        crate::mcp_http::session::RequestedIdentity {
            tuic_session: Some(sid.clone()),
            restored: true,
            ..Default::default()
        },
    )
    .unwrap();
    let parent = state
        .session_maps
        .session_parent
        .get(&resumed)
        .map(|p| p.value().clone());
    crate::pty::close_pty_core_with_reason(&state, &resumed, false, "test_cleanup");
    assert_eq!(parent, None);
    assert!(
        !crate::suspended_sessions::list()
            .unwrap()
            .contains_key(&sid)
    );
}

/// Suspend a managed child that already sent RESULT and let its old reader finish.
/// Returns the stable child identity, its parent and the two MCP peers' address.
async fn suspend_reported_child(
    state: &Arc<AppState>,
    cwd: &str,
) -> (String, String, std::net::SocketAddr) {
    let sid = suspend_shell(state, cwd);
    let parent = uuid::Uuid::new_v4().to_string();
    let addr = "127.0.0.1:1234".parse().unwrap();
    for (peer, mcp) in [(&sid, "child-mcp"), (&parent, "parent-mcp")] {
        let registered = handle_agent(
            state,
            addr,
            &serde_json::json!({"action":"register", "tuic_session":peer}),
            Some(mcp),
        );
        assert!(registered.get("error").is_none(), "{registered}");
    }
    state
        .session_maps
        .session_parent
        .insert(sid.clone(), parent.clone());
    let sent = handle_agent(
        state,
        addr,
        &serde_json::json!({"action":"send", "to":"parent", "message":"RESULT first task"}),
        Some("child-mcp"),
    );
    assert!(sent.get("error").is_none(), "{sent}");
    crate::suspended_sessions::suspend(state, &sid, &serde_json::json!({}))
        .expect("real suspend must succeed");
    // This fixture PTY has no reader thread: publish the exit its EOF would.
    crate::pty::mark_session_exited(&sid, state);
    (sid, parent, addr)
}

/// Wait until the reader of `pty` published its exit and dropped the parent link.
async fn wait_for_published_exit(state: &Arc<AppState>, pty: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while state.session_maps.session_parent.contains_key(pty)
            || state.session_maps.pending_exits.contains(pty)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("exit must be published");
}

// Catches: a new parent task that wakes a suspended child keeps the closed
// obligation of the previous task, so the child's death is never reported.
#[tokio::test]
async fn parent_mail_that_resumes_a_reported_child_opens_a_new_obligation() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let (sid, parent, addr) = suspend_reported_child(&state, root.path().to_str().unwrap()).await;
    let sent = handle_agent(
        &state,
        addr,
        &serde_json::json!({"action":"send", "to":sid, "message":"Second task"}),
        Some("parent-mcp"),
    );
    assert!(sent.get("error").is_none(), "{sent}");
    let resumed = state
        .live_pty_for_peer(&sid)
        .expect("parent mail must resume the child");
    state
        .session_maps
        .session_states
        .get_mut(&resumed)
        .unwrap()
        .agent_type = Some("ego".into());
    crate::pty::mark_session_exited(&resumed, &state);
    wait_for_published_exit(&state, &resumed).await;
    let reports: Vec<serde_json::Value> = state
        .agent_inbox
        .get(&parent)
        .unwrap()
        .iter()
        .filter_map(|m| serde_json::from_str::<serde_json::Value>(&m.content).ok())
        .filter(|value| value["type"] == "child_report")
        .map(|value| value["state"].clone())
        .collect();
    assert_eq!(reports, vec![serde_json::json!("dead")]);
}

/// Suspend a reported child as Codex. Its resumed composer appends every typed
/// line to `typed` in `root`.
async fn suspend_reported_codex_child(
    state: &Arc<AppState>,
    root: &std::path::Path,
) -> (String, String, std::net::SocketAddr) {
    use std::os::unix::fs::PermissionsExt;
    let child = suspend_reported_child(state, root.to_str().unwrap()).await;
    let script = root.join("codex-composer.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\n[ \"$1\" = --help ] && exit 2\ntouch ready\nwhile IFS= read -r line; do printf '%s\\n' \"$line\" >> typed; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut records = crate::suspended_sessions::list().unwrap();
    let record = records.get_mut(&child.0).unwrap();
    record.agent_type = Some("codex".into());
    record.agent_session_id = Some(KNOWN_CONVERSATION.into());
    record.launch_command = Some(format!(
        "{} {}",
        known_conversation("codex", root),
        crate::prompt::shell_quote(script.to_str().unwrap())
    ));
    crate::config::ConfigFile::new("suspended-sessions.json")
        .save(&records)
        .unwrap();
    child
}

/// Wait for the resumed composer of `suspend_reported_codex_child`, then show it idle.
async fn idle_codex_composer(state: &Arc<AppState>, root: &std::path::Path, pty: &str) {
    eventually("resumed fixture composer", || root.join("ready").exists()).await;
    state
        .session_maps
        .session_states
        .get_mut(pty)
        .unwrap()
        .agent_state = Some("idle".into());
    state.session_maps.shell_states.insert(
        pty.to_owned(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_IDLE),
    );
}

/// Run the stop sweep at `now` and list the obligations of every
/// `ended_without_result` report that the parent received so far.
fn sweep_false_ends(
    state: &Arc<AppState>,
    parent: &str,
    pty: &str,
    now: u64,
) -> Vec<serde_json::Value> {
    crate::agent_health::report_stops(state, now, &mut || {
        let agent = crate::pty::session_foreground_pid(state, pty).unwrap();
        Some(vec![crate::pty::test_process_entry(
            agent, 1, "sh", "/bin/sh", 3600,
        )])
    });
    state
        .agent_inbox
        .get(parent)
        .unwrap()
        .iter()
        .filter_map(|m| serde_json::from_str::<serde_json::Value>(&m.content).ok())
        .filter(|value| value["state"] == "ended_without_result")
        .map(|value| value["obligation"].clone())
        .collect()
}

// Catches: mail that TUIC cannot announce to a resumed Codex child opens a report
// obligation, so the parent gets `ended_without_result` for work the child never
// saw; a warning that does not name a way to reach the child (story 3786).
#[tokio::test]
async fn parent_mail_to_a_suspended_codex_child_reports_no_false_end() {
    for urgency in ["normal", "urgent"] {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().into());
        let state = test_state();
        let (sid, parent, addr) = suspend_reported_codex_child(&state, root.path()).await;

        let sent = handle_agent(
            &state,
            addr,
            &serde_json::json!({"action":"send", "to":sid, "message":"Second task",
                "urgency":urgency}),
            Some("parent-mcp"),
        );
        assert_eq!(sent["delivered"], false, "{sent}");
        assert_eq!(sent["delivery_path"], "inbox_only", "{sent}");
        let resumed = state.live_pty_for_peer(&sid).expect("mail must resume it");
        let warning = sent["warning"].as_str().unwrap_or_default();
        assert!(
            warning.contains("NOT told")
                && warning.contains(&format!("session action=submit session_id={resumed}")),
            "{sent}"
        );

        idle_codex_composer(&state, root.path(), &resumed).await;
        let sweep = |now| sweep_false_ends(&state, &parent, &resumed, now);
        sweep(0);
        assert_eq!(sweep(60_000), Vec::<serde_json::Value>::new(), "{urgency}");
        // The same idle child does report a task that it was given.
        state.open_child_obligation(&sid, "submitted-task");
        assert_eq!(
            sweep(120_000),
            vec![serde_json::json!("submitted-task")],
            "{urgency}"
        );
        assert!(!root.path().join("typed").exists(), "{urgency} typed text");
        crate::pty::close_pty_core_with_reason(&state, &resumed, false, "test_cleanup");
    }
}

// Catches: one of two overlapping parent mails leaves a report obligation behind,
// so the parent gets a false end for mail that both replies called undelivered;
// mail that an active wait did take opens no obligation, so a silent stop is lost
// (story 3786).
#[tokio::test]
async fn overlapping_parent_mails_to_a_codex_child_report_only_waited_mail() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let (sid, parent, addr) = suspend_reported_codex_child(&state, root.path()).await;
    let resumed = crate::session_wake::ensure_live(&state, &sid).expect("child must resume");
    idle_codex_composer(&state, root.path(), &resumed).await;

    let send = |message: &str| {
        handle_agent(
            &state,
            addr,
            &serde_json::json!({"action":"send", "to":sid, "message":message}),
            Some("parent-mcp"),
        )
    };
    let stored = |message: &str| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !state
            .agent_inbox
            .get(&sid)
            .is_some_and(|inbox| inbox.iter().any(|m| m.content == message))
        {
            assert!(std::time::Instant::now() < deadline, "{message} not stored");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    // Both sends store their mail, then stop at the wake lock before they settle.
    std::thread::scope(|scope| {
        let wake = state.suspend_lock.lock();
        let first = scope.spawn(|| send("first"));
        stored("first");
        let second = scope.spawn(|| send("second"));
        stored("second");
        drop(wake);
        for sender in [first, second] {
            let sent = sender.join().unwrap();
            assert_eq!(sent["delivered"], false, "{sent}");
            assert_eq!(sent["delivery_path"], "inbox_only", "{sent}");
        }
    });
    let sweep = |now| sweep_false_ends(&state, &parent, &resumed, now);
    sweep(0);
    assert_eq!(sweep(60_000), Vec::<serde_json::Value>::new());

    let lease = state.begin_agent_wait(&sid);
    let taken = send("third");
    assert_eq!(taken["delivery_path"], "waiter_and_inbox", "{taken}");
    state.finish_agent_wait(&sid, lease, 0, true);
    assert_eq!(sweep(120_000), vec![taken["message_id"].clone()]);
    assert!(!root.path().join("typed").exists(), "typed text");
    crate::pty::close_pty_core_with_reason(&state, &resumed, false, "test_cleanup");
}

// Catches: the parent link stored under the stable identity on resume outlives
// an ordinary close, so the closed child still resolves to=parent.
#[tokio::test]
async fn resumed_child_that_is_closed_has_no_parent() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let (sid, _parent, addr) = suspend_reported_child(&state, root.path().to_str().unwrap()).await;
    let resumed = crate::session_wake::ensure_live(&state, &sid).expect("resume must succeed");
    crate::pty::close_pty_core_with_reason(&state, &resumed, false, "close_requested");
    crate::pty::mark_session_exited(&resumed, &state);
    wait_for_published_exit(&state, &resumed).await;
    let registered = handle_agent(
        &state,
        addr,
        &serde_json::json!({"action":"register", "tuic_session":sid}),
        Some("child-mcp"),
    );
    assert!(registered.get("error").is_none(), "{registered}");
    let sent = handle_agent(
        &state,
        addr,
        &serde_json::json!({"action":"send", "to":"parent", "message":"late report"}),
        Some("child-mcp"),
    );
    assert!(
        sent["error"]
            .as_str()
            .is_some_and(|error| error.contains("no spawning parent")),
        "{sent}"
    );
}

// Catches: terminal submit reopens a reported resumed child's task under its PTY
// instead of the stable peer, including when submit itself wakes the child.
#[tokio::test]
async fn submit_to_reported_resumed_child_opens_a_new_obligation() {
    for resume_first in [false, true] {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().into());
        let state = test_state();
        let (sid, parent, _) = suspend_reported_child(&state, root.path().to_str().unwrap()).await;
        AppState::spawn_session_state_accumulator(state.clone());
        let script = root.path().join("owned-task-composer.sh");
        let receipt = root.path().join("submit-receipt");
        // An owned protocol composer accepts one line after publishing readiness.
        // The original shell-only fixture correctly rejected submit as non-agent.
        std::fs::write(&script, "#!/bin/sh\n[ \"$1\" = --help ] && exit 2\nprintf '\\033]7770;state=idle\\007'\nwhile IFS= read -r line; do printf '%s\\n' \"$line\" >> submit-receipt; done\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut records = crate::suspended_sessions::list().unwrap();
        let record = records.get_mut(&sid).unwrap();
        record.agent_type = Some("claude".into());
        record.agent_session_id = Some(KNOWN_CONVERSATION.into());
        record.launch_command = Some(format!(
            "{} {}",
            known_conversation("claude", root.path()),
            crate::prompt::shell_quote(script.to_str().unwrap())
        ));
        crate::config::ConfigFile::new("suspended-sessions.json")
            .save(&records)
            .unwrap();
        let reference = if resume_first {
            crate::session_wake::ensure_live(&state, &sid).unwrap()
        } else {
            sid.clone()
        };
        if resume_first {
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                while !state
                    .session_maps
                    .shell_states
                    .get(&reference)
                    .is_some_and(|shell| {
                        shell.load(std::sync::atomic::Ordering::Acquire) == crate::pty::SHELL_IDLE
                    })
                {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("owned composer must publish readiness");
        }
        let submitted = crate::mcp_http::mcp_transport_session_agent::handle_session_submit(
            &state,
            &serde_json::json!({"action":"submit", "session_id":reference,
                "input":"second-task", "timeout_ms":1}),
            false,
        )
        .await;
        assert!(submitted.get("error").is_none(), "{submitted}");
        assert!(
            submitted["submitted"] == true || submitted["accepted"] == true,
            "{submitted}"
        );
        let resumed = state.live_pty_for_peer(&sid).unwrap();
        let received = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Ok(text) = std::fs::read_to_string(&receipt)
                    && text.ends_with('\n')
                {
                    break text;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("owned composer must receive the new task");
        assert_eq!(received, "second-task\n");
        crate::pty::mark_session_exited(&resumed, &state);
        wait_for_published_exit(&state, &resumed).await;
        let reports: Vec<serde_json::Value> = state
            .agent_inbox
            .get(&parent)
            .unwrap()
            .iter()
            .filter_map(|m| serde_json::from_str::<serde_json::Value>(&m.content).ok())
            .filter(|value| value["type"] == "child_report")
            .map(|value| value["state"].clone())
            .collect();
        assert_eq!(
            reports,
            vec![serde_json::json!("dead")],
            "resume_first={resume_first}"
        );
    }
}

// Catches: a restart-restored stable parent is omitted from the next suspend
// record because the current PTY has a different identity.
#[tokio::test]
async fn suspend_reads_parent_from_stable_peer_after_restart() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let pty = suspend_shell(&state, root.path().to_str().unwrap());
    let peer = uuid::Uuid::new_v4().to_string();
    state.bind_live_pty(&peer, &pty);
    state
        .session_maps
        .session_parent
        .insert(peer.clone(), "parent".into());
    crate::suspended_sessions::suspend(&state, &pty, &serde_json::json!({})).unwrap();
    let record = crate::suspended_sessions::list()
        .unwrap()
        .remove(&peer)
        .unwrap();
    assert_eq!(record.parent_session.as_deref(), Some("parent"));
}

// Catches: suspend drops keep_open, allowing the resumed worker to be idle-closed.
#[tokio::test]
async fn suspend_resume_preserves_keep_open_across_backend_restart() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    state
        .session_maps
        .session_parent
        .insert(sid.clone(), "parent".into());
    state.keep_open_sessions.insert(sid.clone());
    crate::suspended_sessions::suspend(&state, &sid, &serde_json::json!({})).unwrap();
    let record = crate::suspended_sessions::list()
        .unwrap()
        .remove(&sid)
        .unwrap();
    assert!(record.managed.keep_open);
    let state = test_state();
    let resumed = crate::session_wake::ensure_live(&state, &sid).unwrap();
    assert!(state.keep_open_sessions.contains(&resumed));
    // Catches: releasing the hold clears only the PTY key, so the restored
    // stable identity keeps the child open forever.
    let released = handle_session(
        &state,
        &serde_json::json!({"action":"keep_open","session_id":sid,"enabled":false}),
        None,
    );
    assert_eq!(released, serde_json::json!({"ok":true,"keep_open":false}));
    assert!(state.keep_open_sessions.is_empty());
    crate::pty::close_pty_core_with_reason(&state, &resumed, false, "test_cleanup");
}

/// Poll an observable state that another thread publishes; the bound is a hang guard.
async fn eventually(what: &str, mut met: impl FnMut() -> bool) {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while !met() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never observed: {what}"));
}

const KNOWN_CONVERSATION: &str = "550e8400-e29b-41d4-a716-446655440aaa";

/// Store the conversation `KNOWN_CONVERSATION` of `agent` under `root` and return the
/// environment prefix that points the agent to it.
fn known_conversation(agent: &str, root: &std::path::Path) -> String {
    let profile = root.join("profile");
    let (store, file, variable) = if agent == "claude" {
        let project =
            crate::agent_session::claude_project_dir_path(root.to_str().unwrap(), profile.to_str())
                .unwrap();
        (
            project,
            format!("{KNOWN_CONVERSATION}.jsonl"),
            "CLAUDE_CONFIG_DIR",
        )
    } else {
        let day = profile.join("sessions/2026/12/26");
        let file = format!("rollout-2026-12-26T10-00-00-{KNOWN_CONVERSATION}.jsonl");
        (day, file, "CODEX_HOME")
    };
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join(file), "").unwrap();
    format!(
        "{variable}={}",
        crate::prompt::shell_quote(profile.to_str().unwrap())
    )
}

// Contract inputs: suspended agents without a known conversation, one that would continue
// the newest one and one that would show a list; mail, then submit, then the user.
// Catches: a text that enters the conversation of another tab, or a wake that stops at a list.
#[tokio::test]
async fn only_the_user_resumes_an_unknown_conversation() {
    for agent in ["claude", "codex"] {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().into());
        let state = test_state();
        let sid = suspend_shell(&state, root.path().to_str().unwrap());
        register_peer(&state, &sid, "sleeping", "sleeping-mcp");
        register_peer(&state, TEST_UUID_A, "sender", "sender-mcp");
        suspend(&state, &sid).await;
        let mut records = crate::suspended_sessions::list().unwrap();
        let record = records.get_mut(&sid).unwrap();
        record.agent_type = Some(agent.into());
        record.launch_command = Some("/bin/echo".into());
        crate::config::ConfigFile::new("suspended-sessions.json")
            .save(&records)
            .unwrap();
        let refusal = "The conversation of this suspended agent is unknown, so it was not resumed: the user must open its tab";

        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action":"send", "to":sid, "message":"payload"}),
            Some("sender-mcp"),
        );
        assert_eq!(sent["delivered"], false, "{agent}: {sent}");
        assert_eq!(sent["delivery_path"], "inbox_only", "{agent}: {sent}");
        assert_eq!(sent["resume_error"], refusal, "{agent}: {sent}");
        let inbox: Vec<_> = state
            .agent_inbox
            .get(&sid)
            .unwrap()
            .iter()
            .map(|mail| mail.content.clone())
            .collect();
        assert_eq!(inbox, ["payload"], "{agent}");

        let submitted = crate::mcp_http::mcp_transport_session_agent::handle_session_submit(
            &state,
            &serde_json::json!({"action":"submit", "session_id":sid, "input":"text"}),
            false,
        )
        .await;
        assert_eq!(
            submitted,
            serde_json::json!({"status":"resume_failed", "error":refusal}),
            "{agent}"
        );
        assert_eq!(state.live_pty_for_peer(&sid), None, "{agent}");
        assert!(
            crate::suspended_sessions::list_ended(&state)
                .unwrap()
                .contains_key(&sid),
            "{agent}: the tab must stay suspended"
        );

        let opened = crate::mcp_http::suspended_routes::dispatch(
            state.clone(),
            serde_json::json!({"action": "resume", "tuicSession": sid}),
        )
        .await
        .unwrap();
        let live = opened["session_id"].as_str().unwrap();
        crate::pty::close_pty_core_with_reason(&state, live, false, "test_cleanup");
        assert_eq!(opened["ok"], true, "{agent}: {opened}");
    }
}

// Contract inputs: mail for an agent whose conversation is unknown, then the user resumes it.
// Catches: a resumed agent that sits idle because nothing tells it about the refused mail.
#[tokio::test]
async fn an_agent_that_the_user_resumes_learns_about_mail_that_could_not_wake_it() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    AppState::spawn_session_state_accumulator(state.clone());
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    register_peer(&state, &sid, "sleeping", "sleeping-mcp");
    register_peer(&state, TEST_UUID_A, "sender", "sender-mcp");
    suspend(&state, &sid).await;
    // Owned composer: it publishes readiness and appends every submitted line to `typed`.
    // Its name identifies the agent to the foreground probe.
    let script = root.path().join("claude");
    std::fs::write(
        &script,
        "#!/bin/sh\n[ \"$1\" = --help ] && exit 2\nprintf '\\033]7770;state=busy\\007\\033]7770;state=idle\\007'\nwhile IFS= read -r line; do printf '%s\\n' \"$line\" >> typed; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut records = crate::suspended_sessions::list().unwrap();
    let record = records.get_mut(&sid).unwrap();
    record.agent_type = Some("claude".into());
    record.launch_command = Some(crate::prompt::shell_quote(script.to_str().unwrap()));
    crate::config::ConfigFile::new("suspended-sessions.json")
        .save(&records)
        .unwrap();

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":sid, "message":"new task"}),
        Some("sender-mcp"),
    );
    assert_eq!(sent["delivery_path"], "inbox_only", "{sent}");
    let opened = crate::mcp_http::suspended_routes::dispatch(
        state.clone(),
        serde_json::json!({"action": "resume", "tuicSession": sid}),
    )
    .await
    .unwrap();
    let typed = || std::fs::read_to_string(root.path().join("typed")).unwrap_or_default();
    eventually("the mail notice in the composer", || {
        typed().ends_with('\n')
    })
    .await;
    crate::pty::close_pty_core_with_reason(
        &state,
        opened["session_id"].as_str().unwrap(),
        false,
        "test_cleanup",
    );
    assert_eq!(typed(), format!("{}\n", crate::pty::PEER_MAIL_WAKE));
}

// Contract inputs: an idle agent without a known conversation, suspended by another agent,
// then by the user. Catches: an agent that suspends a child which no mail or submit can wake.
#[tokio::test]
async fn only_the_user_suspends_an_agent_with_an_unknown_conversation() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    {
        let mut session = state.session_maps.session_states.get_mut(&sid).unwrap();
        session.agent_type = Some("opencode".into());
        session.agent_state = Some("idle".into());
    }
    let refused = suspend(&state, &sid).await;
    assert_eq!(
        refused,
        serde_json::json!({"error": "Cannot suspend: no resumable agent session"})
    );
    assert!(state.session_maps.sessions.contains_key(&sid));

    let by_user = crate::mcp_http::suspended_routes::dispatch(
        state.clone(),
        serde_json::json!({"action": "suspend", "sessionId": sid}),
    )
    .await;
    crate::pty::close_pty_core_with_reason(&state, &sid, false, "test_cleanup");
    assert_eq!(by_user, Ok(serde_json::json!({"ok": true})));
    assert!(
        crate::suspended_sessions::list()
            .unwrap()
            .contains_key(&sid)
    );
}

// Contract inputs: a running Claude in a folder reached through a symbolic link, with its
// conversation stored under the real path and without one; a run configuration that did not
// start it and that skips the permission questions.
// Catches: a resume that gives an agent more permissions than it was started with.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn a_claude_in_a_linked_folder_resumes_with_its_own_permissions() {
    for stored in [true, false] {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let root = tuic_ipc::paths::canonical_path(root.path()).unwrap();
        let _config = crate::config::set_config_dir_override(root.join("config"));
        let mut agents = crate::config::load_agents_config();
        agents.agents.insert(
            "claude".into(),
            serde_json::from_value(serde_json::json!({"run_configs": [{
                "name": "Other", "command": "claude",
                "args": ["--permission-mode", "bypassPermissions"],
            }]}))
            .unwrap(),
        );
        crate::config::ConfigFile::new("agents.json")
            .save(&agents)
            .unwrap();
        let (real, link, profile) = (root.join("real"), root.join("link"), root.join("profile"));
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        // Claude replaces every character that is not a letter or a digit.
        let bucket = real
            .to_str()
            .unwrap()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let bucket = profile.join("projects").join(bucket);
        std::fs::create_dir_all(&bucket).unwrap();
        if stored {
            std::fs::write(bucket.join(format!("{KNOWN_CONVERSATION}.jsonl")), "").unwrap();
        }
        let claude = tuic_test_support::install_identity_probe(&root, "claude");
        let mut command = portable_pty::CommandBuilder::new(&claude);
        command.args(["--allowedTools", "Bash", "--model", "haiku"]);
        command.env("CLAUDE_CONFIG_DIR", &profile);
        let state = test_state();
        let sid = suspend_program(&state, link.to_str().unwrap(), command);
        // The PTY library closes the pipe that reports the start of the program, so the
        // spawn returns while the process still has the arguments of this test.
        eventually("the environment of the started program", || {
            crate::pty::session_leaf_pid(&state, &sid).is_some_and(|pid| {
                crate::agent_session::read_agent_env_overrides("claude", pid)
                    .get("CLAUDE_CONFIG_DIR")
                    .is_some_and(|dir| dir.as_str() == profile.to_str().unwrap())
            })
        })
        .await;
        {
            let mut session = state.session_maps.session_states.get_mut(&sid).unwrap();
            session.agent_type = Some("claude".into());
            session.agent_state = Some("idle".into());
        }

        let suspended = crate::suspended_sessions::suspend(&state, &sid, &serde_json::Value::Null);
        crate::pty::close_pty_core_with_reason(&state, &sid, false, "test_cleanup");
        let record = suspended.unwrap();

        assert_eq!(
            record.agent_session_id.as_deref(),
            stored.then_some(KNOWN_CONVERSATION)
        );
        let launched = record.launch_command.as_deref().unwrap();
        assert!(
            launched.starts_with("CLAUDE_CONFIG_DIR=")
                && launched.ends_with("claude --allowedTools Bash --model haiku"),
            "{launched}"
        );
        let resumed = crate::session_resume::resolve(&record.resume_request(&state));
        assert_eq!(resumed.verified, stored);
        let resumed = resumed.cmd.unwrap();
        assert!(
            resumed.contains(" --allowedTools Bash --model haiku"),
            "{resumed}"
        );
        assert!(!resumed.contains("bypassPermissions"), "{resumed}");
    }
}

// Contract inputs: a record whose `shell` is the agent binary (also what older
// versions saved), Claude with its task still in the launch command, Codex with a
// `resume` subcommand, and a process that ends at once before a good second resume.
// Catches: the agent binary started as a login shell; the record deleted by a dead
// resume; the task submitted twice; the obligation lost between two resumes.
#[tokio::test]
async fn directly_spawned_agent_resumes_its_conversation_and_survives_a_dead_resume() {
    use std::os::unix::fs::PermissionsExt;
    let agent_id = KNOWN_CONVERSATION;
    for agent in ["claude", "codex"] {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().into());
        crate::config::save_app_config(crate::config::AppConfig {
            shell: Some("/bin/sh".into()),
            ..Default::default()
        })
        .unwrap();
        let cwd = root.path().to_str().unwrap();
        let profile = known_conversation(agent, root.path());
        // Owned stand-in for the CLI: it refuses `-l` as the real ones do, ignores the
        // help probe, dies while `broken` exists, and otherwise records its argv and
        // publishes readiness.
        let bin = root.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let program = bin.join(agent);
        std::fs::write(
            &program,
            "#!/bin/sh\ncase \"$1\" in -l | --help) exit 2 ;; esac\n[ -e broken ] && exit 1\nprintf '%s\\n' \"$@\" > argv.tmp\nmv argv.tmp argv\nprintf '\\033]7770;state=busy\\007\\033]7770;state=idle\\007'\nread -r line\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let program = program.to_str().unwrap();
        let identity = uuid::Uuid::new_v4().to_string();
        let record = serde_json::json!({ identity.clone(): {
            "tuic_session": identity, "session_id": identity, "agent_type": agent,
            "cwd": cwd, "agent_session_id": agent_id, "reason": "user", "shell": program,
            "launch_command": format!(
                "{profile} {} '## TUICommander Multi-Agent Context\nDo the task' --model small",
                crate::prompt::shell_quote(program),
            ),
            "parent_session": "parent",
            "child_obligation": {"opened_by": "spawn", "status": "open", "recovered": false},
            "keep_open": true,
        }});
        std::fs::write(
            root.path().join("suspended-sessions.json"),
            record.to_string(),
        )
        .unwrap();
        let state = test_state();
        let retained = || {
            crate::suspended_sessions::list()
                .unwrap()
                .contains_key(&identity)
        };

        std::fs::write(root.path().join("broken"), "").unwrap();
        let dead = crate::session_wake::ensure_live(&state, &identity).unwrap();
        eventually("end of the broken resume", || {
            !state.session_maps.sessions.contains_key(&dead)
                && !state.session_maps.pending_exits.contains(&dead)
        })
        .await;
        assert!(retained(), "{agent}: a dead resume deleted the record");

        std::fs::remove_file(root.path().join("broken")).unwrap();
        let live = crate::session_wake::ensure_live(&state, &identity).unwrap();
        eventually("retired record of a ready agent", || !retained()).await;
        let argv = std::fs::read_to_string(root.path().join("argv")).unwrap();
        let running = state.session_maps.sessions.contains_key(&live);
        let owed = crate::agent_health::obligation_open(&state, &identity);
        crate::pty::close_pty_core_with_reason(&state, &live, false, "test_cleanup");
        let selector = if agent == "claude" {
            "--resume"
        } else {
            "resume"
        };
        assert!(
            argv.starts_with(&format!("{selector}\n{agent_id}\n--model\nsmall\n")),
            "{agent}: {argv}"
        );
        assert!(running, "{agent}");
        assert!(owed, "{agent}: the open obligation was lost");
    }
}

// Catches: a suspend that the parent reads as the exit of its child, by notice, by
// task status or by `wait until=exited`, and a task that no longer follows the child.
#[tokio::test]
async fn suspend_is_not_an_exit_for_the_parent() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let sid = suspend_shell(&state, root.path().to_str().unwrap());
    state
        .session_maps
        .session_parent
        .insert(sid.clone(), "parent".into());
    let task = state
        .tasks
        .create(crate::tasks::TaskKind::AgentSpawn, "parent", Some(&sid));
    crate::suspended_sessions::suspend(&state, &sid, &serde_json::Value::Null).unwrap();
    // This fixture PTY has no reader thread: publish the exit its EOF would.
    crate::pty::mark_session_exited(&sid, &state);
    let mail = state
        .agent_inbox
        .get("parent")
        .map_or(0, |inbox| inbox.len());
    assert_eq!(mail, 0, "a suspend must not mail the parent");
    assert!(!session_wait_met(&state, &sid, "exited"));
    let resumed = crate::session_wake::ensure_live(&state, &sid).unwrap();
    let record = state.tasks.get(&task).unwrap();
    crate::pty::close_pty_core_with_reason(&state, &resumed, false, "test_cleanup");
    assert_eq!(record.status, crate::tasks::TaskStatus::Working);
    assert_eq!(record.session_id.as_deref(), Some(resumed.as_str()));
}

// Contract inputs: a suspended child by its old PTY id or its stable identity, and a
// reference that names nothing. Catches: close answers ok for a suspended child but
// keeps the record, so later mail resumes a child the parent believes is gone; a
// close that no client or parent hears about; ok for an unknown reference.
#[tokio::test]
async fn close_ends_a_suspended_child_and_refuses_an_unknown_reference() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let close = |reference: &str| {
        handle_session(
            &state,
            &serde_json::json!({"action": "close", "session_id": reference}),
            None,
        )
    };
    for by_identity in [true, false] {
        let pty = suspend_shell(&state, root.path().to_str().unwrap());
        let identity = uuid::Uuid::new_v4().to_string();
        let parent = uuid::Uuid::new_v4().to_string();
        state.unbind_live_pty(&pty);
        state.bind_live_pty(&identity, &pty);
        state
            .session_maps
            .session_parent
            .insert(pty.clone(), parent.clone());
        crate::suspended_sessions::suspend(&state, &pty, &serde_json::Value::Null).unwrap();
        // This fixture PTY has no reader thread: publish the exit its EOF would.
        crate::pty::mark_session_exited(&pty, &state);

        let mut events = state.event_bus.subscribe();
        let closed = close(if by_identity { &identity } else { &pty });
        assert_eq!(closed, serde_json::json!({"ok": true}));
        assert!(crate::suspended_sessions::list().unwrap().is_empty());
        assert_eq!(
            crate::session_wake::ensure_live(&state, &identity).unwrap_err(),
            "Session not found"
        );
        let mut announced = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let crate::state::AppEvent::SessionClosed { session_id, reason } = event {
                announced.push((session_id, reason));
            }
        }
        assert_eq!(
            announced,
            vec![(identity.clone(), "suspended_closed".to_string())]
        );
        let again = close(&identity);
        assert_eq!(again, serde_json::json!({"error": "Session not found"}));
        let inbox = state.agent_inbox.get(&parent).unwrap();
        let notices: Vec<serde_json::Value> = inbox
            .iter()
            .map(|mail| serde_json::from_str(&mail.content).unwrap())
            .collect();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert_eq!(notices[0]["state"], "exited");
        assert_eq!(notices[0]["exit_reason"], "close_requested");
    }
}

// Contract: a close that loses to a resume is refused and changes nothing.
// Catches: the refused close deletes the record and the unproven-resume marker, so
// a replacement that dies before it is ready cannot come back as a suspended tab.
#[tokio::test]
async fn close_that_loses_to_a_resume_keeps_the_recovery_record() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let state = test_state();
    let identity = suspend_shell(&state, root.path().to_str().unwrap());
    crate::suspended_sessions::suspend(&state, &identity, &serde_json::Value::Null).unwrap();
    let live = crate::session_wake::ensure_live(&state, &identity).unwrap();

    // The close read the record before the resume took the lock.
    let closed = crate::mcp_http::suspended_routes::forget(&state, &identity);
    let retained = crate::suspended_sessions::list().unwrap();
    let mut events = state.event_bus.subscribe();
    crate::session_wake::republish_failed_resume(&state, &live);
    let mut republished = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let crate::state::AppEvent::SessionSuspended { record } = event {
            republished.push(record.tuic_session);
        }
    }
    crate::pty::close_pty_core_with_reason(&state, &live, false, "test_cleanup");

    assert_eq!(closed, Ok(false));
    assert!(retained.contains_key(&identity));
    assert_eq!(republished, [identity]);
}

// Contract inputs: a suspended session that only its record names, after a restart of
// its daemon, by stable identity, alias and old PTY id, over a remote connection; then
// a reference that names nothing. Catches: the caller or HTTP DELETE refuses a session
// without a live row, or answers ok for a close that did not happen.
#[tokio::test]
async fn remote_close_ends_a_suspended_session_without_a_live_row() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let before = test_state();
    let mut references = Vec::new();
    for by in ["identity", "alias", "pty"] {
        let pty = suspend_shell(&before, root.path().to_str().unwrap());
        let identity = uuid::Uuid::new_v4().to_string();
        let alias = format!("away-{by}");
        before.unbind_live_pty(&pty);
        before.bind_live_pty(&identity, &pty);
        before
            .session_maps
            .term_aliases
            .insert(pty.clone(), alias.clone());
        crate::suspended_sessions::suspend(&before, &pty, &serde_json::Value::Null).unwrap();
        let reference = match by {
            "identity" => identity.clone(),
            "alias" => alias,
            _ => pty,
        };
        references.push((reference, identity));
    }
    drop(before);

    let daemon = test_state();
    let hub = test_state();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let token = daemon.session_token.read().clone();
    hub.remote
        .force_connected_for_test("mint", &url, Some(&token));
    let router = crate::mcp_http::build_remote_router(daemon)
        .into_make_service_with_connect_info::<std::net::SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let request = serde_json::json!({"action": "close"});
    for (reference, identity) in &references {
        let closed =
            crate::mcp_http::remote_mcp_sessions::call(&hub, "mint", reference, &request).await;
        assert_eq!(
            closed,
            serde_json::json!({"ok": true, "connection_id": "mint"}),
            "{reference}"
        );
        assert!(
            !crate::suspended_sessions::list()
                .unwrap()
                .contains_key(identity)
        );
    }
    let unknown =
        crate::mcp_http::remote_mcp_sessions::call(&hub, "mint", "away-identity", &request).await;
    server.abort();
    assert_eq!(
        unknown["error"],
        "Remote connection 'mint': Session not found"
    );
}

// Catches: a resumed ego child without the TUIC server that its spawn gave it, so that it cannot
// mail its parent, on either resume path; an ordinary ego tab that gets the server too; and
// workspace trust given to more than the child, its folder or its setting allows.
#[tokio::test]
async fn a_resumed_ego_child_gets_the_tuic_server_of_its_spawn() {
    const ROLE: &str = "TUIC_EGO_RESUME_TEST";
    const PARENT: &str = "a1b2c3d4-0000-4000-8000-000000000001";
    const CHILD: &str = "a1b2c3d4-0000-4000-8000-000000000002";
    if let Some(root) = std::env::var_os(ROLE) {
        let root = std::path::PathBuf::from(root);
        let config = root.join("config dir");
        let _config = crate::config::set_config_dir_override(config.clone());
        let state = test_state();
        *state.bound_socket_path.write() = root.join("socket");
        let ego = root.join("ego");
        let server = config.join("agent-hooks/ego-tuic-mcp.json");
        let resolve = |state: Arc<AppState>| {
            crate::mcp_http::suspended_routes::dispatch(
                state,
                serde_json::json!({
                    "action": "resolve_resume",
                    "agentType": "ego",
                    "tuicSession": CHILD,
                    "launchCommand": format!("{} --model \"$MODEL\"", ego.display()),
                }),
            )
        };

        let ordinary = resolve(state.clone()).await.unwrap();
        assert_eq!(
            ordinary["cmd"],
            format!("{} resume --model \"$MODEL\"", ego.display())
        );

        state
            .session_maps
            .session_parent
            .insert(CHILD.into(), PARENT.into());
        let child = resolve(state.clone()).await.unwrap();
        assert_eq!(
            child["cmd"],
            format!(
                "{} resume --mcp {} --mcp-only --model \"$MODEL\"",
                ego.display(),
                crate::prompt::shell_quote(&format!("@{}", server.display()))
            )
        );
        // Workspace trust: only a child, only its known conversation in the folder where it
        // ran, and only while the setting is on.
        const CONVERSATION: &str = "a1b2c3d4-0000-4000-8000-000000000003";
        let session = root.join(".ego/sessions").join(CONVERSATION);
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&session).unwrap();
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(
            session.join("manifest.json"),
            serde_json::json!({"workspace_root": root}).to_string(),
        )
        .unwrap();
        let trusted = |identity: &'static str, cwd: &std::path::Path| {
            let request = serde_json::json!({
                "action": "resolve_resume",
                "agentType": "ego",
                "tuicSession": identity,
                "agentSessionId": CONVERSATION,
                "cwd": cwd,
                "launchCommand": ego,
            });
            let state = state.clone();
            async move {
                let reply = crate::mcp_http::suspended_routes::dispatch(state, request)
                    .await
                    .unwrap();
                let command = reply["cmd"].as_str().unwrap();
                assert!(command.contains(CONVERSATION), "{command}");
                command.contains(" --trust-workspace ")
            }
        };
        assert!(trusted(CHILD, &root).await);
        assert!(!trusted(CHILD, &elsewhere).await, "another folder");
        assert!(!trusted(PARENT, &root).await, "a tab that no agent started");
        let agents = config.join("agents.json");
        std::fs::write(
            &agents,
            serde_json::json!({"agents": {"ego": {"skip_trust_dialog": false}}}).to_string(),
        )
        .unwrap();
        assert!(!trusted(CHILD, &root).await, "the setting is off");
        std::fs::remove_file(&agents).unwrap();

        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&server).unwrap()).unwrap();
        assert_eq!(
            written,
            serde_json::json!({
                "transport": "stdio",
                "name": "tuicommander",
                "command": root.join(".cargo/bin/tuic-bridge"),
                "args": [],
                "inherit_env": ["TUIC_SESSION", "TUIC_SOCKET", "TUIC_CONFIG_DIR"],
            })
        );

        let record = crate::suspended_sessions::SuspendedSession {
            tuic_session: CHILD.into(),
            session_id: CHILD.into(),
            agent_type: Some("ego".into()),
            cwd: root.to_string_lossy().into_owned(),
            launch_command: Some(ego.to_string_lossy().into_owned()),
            shell: "/bin/sh".into(),
            parent_session: Some(PARENT.into()),
            ..Default::default()
        };
        std::fs::write(
            config.join("suspended-sessions.json"),
            serde_json::to_vec(&serde_json::json!({ CHILD: record })).unwrap(),
        )
        .unwrap();
        let resumed = crate::mcp_http::suspended_routes::dispatch(
            state.clone(),
            serde_json::json!({"action": "resume", "tuicSession": CHILD}),
        )
        .await
        .unwrap();
        let argv = root.join("ego-argv");
        eventually("the resumed ego", || argv.exists()).await;
        crate::pty::close_pty_core_with_reason(
            &state,
            resumed["session_id"].as_str().unwrap(),
            false,
            "test_cleanup",
        );
        assert_eq!(
            std::fs::read_to_string(argv).unwrap(),
            format!("resume\n--mcp\n@{}\n--mcp-only\n", server.display())
        );
        return;
    }
    // The bridge is found through HOME: a child process isolates it from other test threads.
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join(".cargo/bin")).unwrap();
    std::fs::create_dir(root.join("config dir")).unwrap();
    for (path, script) in [
        (".cargo/bin/tuic-bridge", "#!/bin/sh\n".to_owned()),
        (
            "ego",
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}.pending'\nmv '{0}.pending' '{0}'\n",
                root.join("ego-argv").display()
            ),
        ),
    ] {
        std::fs::write(root.join(path), script).unwrap();
        std::fs::set_permissions(root.join(path), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let output = tuic_ipc::process::background_tokio_command(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "mcp_http::mcp_transport::tests::a_resumed_ego_child_gets_the_tuic_server_of_its_spawn",
            "--nocapture",
        ])
        .env(ROLE, root)
        .env("HOME", root)
        .env_remove("TUIC_APP_INSTANCE")
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
