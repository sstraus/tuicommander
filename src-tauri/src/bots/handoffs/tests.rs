use super::*;

// Catches: offered profiles cannot dispatch, readiness reads write refusal history,
// or definition validation makes a previously saved unsupported harness unrecoverable.
#[test]
fn hand_targets_report_prerequisites_and_legacy_bots_remain_repairable() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    std::fs::write(
        root.path().join("agents.json"),
        r#"{"agents":{"codex":{"run_configs":[{"name":"worker","command":"codex"}]}}}"#,
    )
    .unwrap();
    let path = db_path();
    let profile = || {
        serde_json::to_value(
            targets("/unregistered")
                .unwrap()
                .into_iter()
                .find(|target| target.id == "agent:worker")
                .unwrap(),
        )
        .unwrap()
    };
    assert_eq!(
        profile(),
        serde_json::json!({
            "id":"agent:worker", "label":"worker", "kind":"agent", "disabled":true,
            "disabledReason":"Create the Orchestrator bot before handing work to an agent"
        })
    );
    for harness in ["unsupported", "EGO", " ego"] {
        let mut definition = super::super::tests::input(BotType::Orchestrator);
        definition.harness = harness.into();
        assert_eq!(
            create_at(&path, definition, 1).err().unwrap(),
            invalid("Bot harness must be an ACP agent: ego, codex, claude, agy or grok")
        );
    }
    let bot = create_at(&path, super::super::tests::input(BotType::Orchestrator), 1).unwrap();
    assert_eq!(
        profile()["disabledReason"],
        "Orchestrator: Bot triggers are paused"
    );
    let mut definition = bot.definition;
    definition.triggers_paused = false;
    update_at(&path, &bot.id, definition.clone(), 2).unwrap();
    // A saved, unpaused Orchestrator need not already have an ACP connection.
    assert_eq!(
        profile(),
        serde_json::json!({
            "id":"agent:worker", "label":"worker", "kind":"agent", "disabled":false,
            "disabledReason":null
        })
    );
    let conn = connect(&path).unwrap();
    assert_eq!(
        conn.query_row("SELECT count(*) FROM bot_runtime", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        history::history_at(&path, &bot.id, Some(1))
            .unwrap()
            .entries
            .len(),
        0
    );
    conn.execute(
        "INSERT INTO bot_runtime(bot_id,fault) VALUES(?1,'History is incomplete')",
        [&bot.id],
    )
    .unwrap();
    assert_eq!(
        profile()["disabledReason"],
        "Orchestrator: History is incomplete"
    );
    conn.execute("DELETE FROM bot_runtime WHERE bot_id=?1", [&bot.id])
        .unwrap();
    // This document represents an unbound, unsupported definition saved before validation existed.
    conn.execute(
        "UPDATE bots SET document_json=json_set(document_json,'$.harness','unsupported','$.currentSessionBinding',NULL) WHERE id=?1",
        [&bot.id],
    )
    .unwrap();
    assert_eq!(
        get_at(&path, &bot.id).unwrap().definition.harness,
        "unsupported"
    );
    assert_eq!(list_at(&path, false).unwrap().len(), 1);
    assert_eq!(
        profile()["disabledReason"],
        "Orchestrator: Bot harness must be an ACP agent: ego, codex, claude, agy or grok"
    );
    let legacy = get_at(&path, &bot.id).unwrap();
    assert_eq!(
        update_at(&path, &bot.id, legacy.definition, 3)
            .err()
            .unwrap(),
        invalid("Bot harness must be an ACP agent: ego, codex, claude, agy or grok")
    );
    let repaired = update_at(&path, &bot.id, definition, 4).unwrap();
    assert_eq!(repaired.definition.harness, "ego");
    assert_eq!(
        repaired.definition.current_session_binding.as_deref(),
        Some("session-1")
    );
    assert_eq!(profile()["disabledReason"], serde_json::Value::Null);
    let bot_target = targets("/unregistered")
        .unwrap()
        .into_iter()
        .find(|target| target.id == format!("bot:{}", bot.id))
        .unwrap();
    assert_eq!(
        serde_json::to_value(bot_target).unwrap(),
        serde_json::json!({
            "id":format!("bot:{}",bot.id), "label":"orchestrator", "kind":"bot", "disabled":true,
            "disabledReason":"Bot does not cover this repository"
        })
    );
    conn.execute(
        "UPDATE bots SET document_json=json_set(document_json,'$.harness','unsupported') WHERE id=?1",
        [&bot.id],
    )
    .unwrap();
    assert_eq!(delete_at(&path, &bot.id, 5).unwrap().deleted_ms, Some(5));
    assert_eq!(profile()["disabled"], true);
}

// Catches: a refused dispatch exposes Rust Debug syntax in its receipt and retained history.
#[tokio::test]
async fn refused_hand_dispatch_returns_readable_receipt_and_history() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    std::fs::write(
        root.path().join("agents.json"),
        r#"{"agents":{"codex":{"run_configs":[{"name":"worker","command":"codex"}]}}}"#,
    )
    .unwrap();
    let bot = create_at(
        &db_path(),
        super::super::tests::input(BotType::Orchestrator),
        1,
    )
    .unwrap();
    let response = execute(
        &state,
        Command::Hand {
            path: root.path().to_string_lossy().into_owned(),
            target: "agent:worker".into(),
            work_item: None,
            branch: Some("feat/review".into()),
            engagement_note: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(response["state"], "needs_you");
    assert_eq!(response["sourceObject"]["error"], "Bot triggers are paused");
    assert_eq!(
        response["reference"],
        serde_json::json!({"source":"request", "id":"R-1"})
    );
    let entries = history::history_at(&db_path(), &bot.id, Some(1))
        .unwrap()
        .entries;
    let reasons: Vec<_> = entries
        .iter()
        .filter_map(|entry| match &entry.content {
            history::HistoryContent::NeedsYou { reason } => Some(reason.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        reasons,
        ["Bot triggers are paused", "R-1: Bot triggers are paused"]
    );
}

// Catches: dispatch failure drops a receipt, overwrites its source, or persists mismatched state.
#[test]
fn hand_receipts_retain_sources_and_dispatch_failures() {
    let dir = tempfile::Builder::new()
        .tempdir_in(crate::test_support::test_temp_root())
        .unwrap();
    let path = dir.path().join(crate::db::TUIC_DB);
    let state = crate::state::tests_support::make_test_app_state_in(dir.path());
    let conn = connect(&path).unwrap();
    let bot = create_at(&path, super::super::tests::input(BotType::Orchestrator), 1).unwrap();
    let source = serde_json::json!({"handPath":"/repo","branch":"fix/build","target":"agent:worker","workItem":{"source":"issue","id":"42"}});
    let queued = work::execute_at(
        &path,
        work::Command::Create {
            bot_id: bot.id.clone(),
            text: "Hand issue 42".into(),
            source_object: source.clone(),
        },
    )
    .unwrap();
    assert_eq!(queued.reference.id, "R-1");
    let failed = record_dispatch_at(&path, queued, Err("Profile is unavailable".into())).unwrap();
    let failed = project_receipt(&conn, &state, failed).unwrap();
    assert_eq!(
        serde_json::to_value(&failed).unwrap(),
        serde_json::json!({
            "reference":{"source":"request","id":"R-1"}, "botId":bot.id, "text":"Hand issue 42",
            "state":"needs_you", "sourceObject":{"handPath":"/repo","branch":"fix/build","target":"agent:worker","workItem":{"source":"issue","id":"42"},"error":"Profile is unavailable"}
        })
    );
    let saved = work::execute_at(&path, work::Command::Get { id: "R-1".into() }).unwrap();
    let saved = project_receipt(&conn, &state, saved).unwrap();
    assert_eq!(
        serde_json::to_value(saved).unwrap(),
        serde_json::to_value(failed).unwrap()
    );
    let queued = work::execute_at(
        &path,
        work::Command::Create {
            bot_id: bot.id,
            text: "Hand branch".into(),
            source_object: source,
        },
    )
    .unwrap();
    let dispatched = record_dispatch_at(
        &path,
        queued,
        Ok(serde_json::json!({"kind":"agent","session":"s-1","task":"t-1"})),
    )
    .unwrap();
    let dispatched = project_receipt(&conn, &state, dispatched).unwrap();
    assert_eq!(dispatched.reference.id, "R-2");
    assert_eq!(dispatched.state, work::RequestState::NeedsYou);
    assert_eq!(
        dispatched.source_object["dispatch"],
        serde_json::json!({"kind":"agent","session":"s-1","task":"t-1"})
    );
}

// N2 backend receipt shape consumed by handTo: missing task evidence becomes
// needs_you with a reason; legacy fields are ignored; projections cannot write.
// Inputs: saved dispatch without a live task, pre-launch identity with a live
// task, completed task, explicitly closed request, and a second process state.
#[test]
fn hand_projection_retains_unfinished_work_without_writing() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let restarted = crate::state::tests_support::make_test_app_state_in(root.path());
    let bot = create_at(
        &db_path(),
        super::super::tests::input(BotType::Orchestrator),
        1,
    )
    .unwrap();
    let queued = work::execute_at(
        &db_path(),
        work::Command::Create {
            bot_id: bot.id.clone(),
            text: "Hand branch".into(),
            source_object: serde_json::json!({"handPath":"/repo","branch":"fix/a"}),
        },
    )
    .unwrap();
    record_dispatch_at(
        &db_path(),
        queued,
        Ok(serde_json::json!({"kind":"agent","session":"s-1","task":"t-lost"})),
    )
    .unwrap();
    let reason = "Worker evidence is unavailable, possibly after a restart. Check the worker's work before handing it again.";
    let polled = receipts(&restarted, "/repo").unwrap();
    assert_eq!(
        serde_json::to_value(&polled["fix/a"]).unwrap(),
        serde_json::json!({
            "reference":{"source":"request","id":"R-1"}, "botId":bot.id, "text":"Hand branch",
            "state":"needs_you", "sourceObject":{"handPath":"/repo","branch":"fix/a",
            "dispatch":{"kind":"agent","session":"s-1","task":"t-lost"},"error":reason}
        })
    );
    // Repeated reads must not persist the projection or add history.
    receipts(&restarted, "/repo").unwrap();
    let reasons: Vec<_> = history::history_at(&db_path(), &bot.id, Some(1))
        .unwrap()
        .entries
        .into_iter()
        .filter_map(|entry| match entry.content {
            history::HistoryContent::NeedsYou { reason } => Some(reason),
            _ => None,
        })
        .collect();
    assert_eq!(reasons, Vec::<String>::new());
    let conn = connect(&db_path()).unwrap();
    let saved = work::read_request(&conn, "R-1").unwrap();
    assert_eq!(saved.state, work::RequestState::Queued);
    assert_eq!(saved.source_object["error"], serde_json::Value::Null);
    let exchange = handoff_attempts::Attempt::new("worker-2".into());
    let mut legacy = serde_json::to_value(&exchange).unwrap();
    legacy["events"] = serde_json::json!([{"obsolete":"ignored"}]);
    legacy["dispositions"] = serde_json::json!([{"obsolete":"ignored"}]);
    legacy["lastHandledEvent"] = serde_json::json!(42);
    let queued = work::execute_at(
        &db_path(),
        work::Command::Create {
            bot_id: bot.id.clone(),
            text: "Unconfirmed launch".into(),
            source_object: serde_json::json!({"handPath":"/repo","attempt":legacy}),
        },
    )
    .unwrap();
    assert_eq!(
        queued.source_object["attempt"],
        serde_json::json!({"id":exchange.id,"workerSession":"worker-2","questions":[]})
    );
    let before: String = conn
        .query_row(
            "SELECT source_json FROM bot_requests WHERE id=2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let task = restarted.tasks.create(
        crate::tasks::TaskKind::AgentSpawn,
        &bot.id,
        Some("worker-2"),
    );
    assert_eq!(
        project_receipt(&conn, &restarted, queued.clone())
            .unwrap()
            .state,
        work::RequestState::Working
    );
    restarted
        .tasks
        .set_status(
            &task,
            crate::tasks::TaskStatus::Completed,
            Default::default(),
        )
        .unwrap();
    assert_eq!(
        project_receipt(&conn, &restarted, queued.clone())
            .unwrap()
            .state,
        work::RequestState::Done
    );
    let after: String = conn
        .query_row(
            "SELECT source_json FROM bot_requests WHERE id=2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(after, before);
    let fresh_process = crate::state::tests_support::make_test_app_state_in(root.path());
    let lost = project_receipt(&conn, &fresh_process, queued).unwrap();
    assert_eq!(lost.state, work::RequestState::NeedsYou);
    assert_eq!(lost.source_object["error"], reason);
    let closed = work::execute_at(
        &db_path(),
        work::Command::State {
            id: "R-2".into(),
            state: work::RequestState::Done,
        },
    )
    .unwrap();
    assert_eq!(
        project_receipt(&conn, &fresh_process, closed)
            .unwrap()
            .state,
        work::RequestState::Done
    );

    let launching = work::execute_at(
        &db_path(),
        work::Command::Create {
            bot_id: bot.id,
            text: "Hand to bot".into(),
            source_object: serde_json::json!({"handPath":"/repo","branch":"fix/bot","launch":"bot-launch"}),
        },
    ).unwrap();
    restarted.bots.launching.insert("bot-launch".into());
    let projected = project_receipt(&conn, &restarted, launching.clone()).unwrap();
    assert_eq!(projected.state, work::RequestState::Queued);
    assert_eq!(projected.source_object.get("error"), None);
    restarted.bots.launching.remove("bot-launch");
    let interrupted = project_receipt(&conn, &fresh_process, launching).unwrap();
    assert_eq!(interrupted.state, work::RequestState::NeedsYou);
    assert_eq!(
        interrupted.source_object["error"],
        "Dispatch was not confirmed. Check the worker's work before handing it again."
    );
}

// Catches: a hand whose worker finished returns to `needs_you` after a restart, because
// its completion lives only in the in-memory task registry. The user is then told to
// check, and may repeat, work that is already done.
#[test]
fn completed_agent_hand_stays_done_after_a_restart() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    let bot = create_at(
        &db_path(),
        super::super::tests::input(BotType::Orchestrator),
        1,
    )
    .unwrap();
    for (worker, branch, code, expected, error) in [
        (
            "worker-done",
            "fix/a",
            0,
            work::RequestState::Done,
            serde_json::Value::Null,
        ),
        (
            "worker-failed",
            "fix/b",
            3,
            work::RequestState::NeedsYou,
            serde_json::json!("agent session exited with code 3"),
        ),
    ] {
        let attempt = handoff_attempts::Attempt::new(worker.into());
        let queued = work::execute_at(
        &db_path(),
        work::Command::Create {
            bot_id: bot.id.clone(),
            text: "Hand branch".into(),
            source_object: serde_json::json!({"handPath":"/repo","branch":branch,"target":"agent:worker","attempt":attempt}),
        },
    )
    .unwrap();
        let task = state
            .tasks
            .create(crate::tasks::TaskKind::AgentSpawn, &bot.id, Some(worker));
        record_dispatch_at(
            &db_path(),
            queued,
            Ok(serde_json::json!({"kind":"agent","session":worker,"task":task})),
        )
        .unwrap();
        state.session_maps.exit_codes.insert(worker.into(), code);
        crate::pty::mark_session_exited(worker, &state);
        assert_eq!(receipts(&state, "/repo").unwrap()[branch].state, expected);

        let restarted = crate::state::tests_support::make_test_app_state_in(root.path());
        assert_eq!(
            receipts(&restarted, "/repo").unwrap()[branch].state,
            expected
        );
        assert_eq!(
            receipts(&restarted, "/repo").unwrap()[branch].source_object["error"],
            error
        );
    }
}

// Catches: quitting TUIC or suspending a worker that exits 0 on the interrupt saves its
// unfinished hand as `done`, so the interrupted work leaves the list for good.
#[test]
fn interrupted_agent_hand_stays_unfinished_after_a_restart() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    let bot = create_at(
        &db_path(),
        super::super::tests::input(BotType::Orchestrator),
        1,
    )
    .unwrap();
    for reason in ["app_quit", "suspended"] {
        let attempt = handoff_attempts::Attempt::new(reason.into());
        work::execute_at(
            &db_path(),
            work::Command::Create {
                bot_id: bot.id.clone(),
                text: "Hand branch".into(),
                source_object: serde_json::json!({"handPath":"/repo","branch":reason,"attempt":attempt}),
            },
        )
        .unwrap();
        state
            .tasks
            .create(crate::tasks::TaskKind::AgentSpawn, &bot.id, Some(reason));
        state
            .session_maps
            .exit_reasons
            .insert(reason.into(), reason.into());
        state.session_maps.exit_codes.insert(reason.into(), 0);
        crate::pty::mark_session_exited(reason, &state);

        let restarted = crate::state::tests_support::make_test_app_state_in(root.path());
        assert_eq!(
            receipts(&restarted, "/repo").unwrap()[reason].state,
            work::RequestState::NeedsYou
        );
    }
}

// Catches: `tuic hand worker --story X` run inside a linked worktree collapses the path to
// the main checkout, so the receipt chip lands on the main checkout's branch and the agent
// launches there instead of in the worktree that holds the work.
#[tokio::test]
async fn hand_from_linked_worktree_keeps_the_worktree_branch() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    std::fs::write(
        root.path().join("agents.json"),
        r#"{"agents":{"codex":{"run_configs":[{"name":"worker","command":"codex"}]}}}"#,
    )
    .unwrap();
    // Paused triggers make admission fail, so the hand records a receipt without spawning.
    create_at(
        &db_path(),
        super::super::tests::input(BotType::Orchestrator),
        1,
    )
    .unwrap();
    let repo = root.path().join("repo");
    let worktree = root.path().join("repo__wt");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let status = tuic_ipc::process::background_command("git")
            .current_dir(&repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feat/x",
        worktree.to_str().unwrap(),
    ]);
    let receipt = execute(
        &state,
        Command::Hand {
            path: worktree.to_string_lossy().into_owned(),
            target: "agent:worker".into(),
            work_item: Some(work::WorkItemRef {
                source: work::Source::Story,
                id: "S-1".into(),
            }),
            branch: None,
            engagement_note: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(receipt["state"], "needs_you");
    assert_eq!(receipt["sourceObject"]["branch"], "feat/x");
    // Production keeps the verbatim Windows spelling here (story 3581-da01).
    assert_eq!(
        receipt["sourceObject"]["cwd"],
        tuic_ipc::paths::canonicalize_verbatim(&worktree)
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );
    // Production keeps the verbatim Windows spelling here (story 3581-da01).
    assert_eq!(
        receipt["sourceObject"]["handPath"],
        tuic_ipc::paths::canonicalize_verbatim(&repo)
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );
}

// Catches: a misspelled agent profile creates an orphan receipt and Needs-you history.
#[tokio::test]
async fn unknown_agent_target_creates_no_receipt_or_history() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    create_at(
        &db_path(),
        super::super::tests::input(BotType::Orchestrator),
        1,
    )
    .unwrap();
    let conn = connect(&db_path()).unwrap();
    let counts = || {
        conn.query_row(
            "SELECT (SELECT COUNT(*) FROM bot_requests), (SELECT COUNT(*) FROM bot_history)",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .unwrap()
    };
    let before = counts();
    let result = execute(
        &state,
        Command::Hand {
            path: root.path().to_string_lossy().into_owned(),
            target: "agent:missing-profile".into(),
            work_item: None,
            branch: Some("feat/x".into()),
            engagement_note: None,
        },
    )
    .await;
    assert!(
        matches!(result, Err(BotError::InvalidInput { error }) if error.contains("missing-profile"))
    );
    assert_eq!(counts(), before);
    assert_eq!(before.0, 0);
}
