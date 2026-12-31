use super::*;

pub(super) fn input(bot_type: BotType) -> BotInput {
    BotInput {
        name: bot_type.as_str().into(),
        bot_type,
        harness: "ego".into(),
        run_config: serde_json::from_value(
            serde_json::json!({"name":"bot", "command":"ego", "args":["acp"], "model":"model-a"}),
        )
        .unwrap(),
        repository_scope: match bot_type {
            BotType::Orchestrator => RepositoryScope::AllRegisteredReadWrite,
            BotType::Architect => RepositoryScope::AllRegisteredRead,
        },
        boundary: "Stay within the agreed task".into(),
        working_folder: default_working_folder(),
        notes_folder: "/notes/architect".into(),
        triggers_paused: true,
        contract_version: "1".into(),
        current_session_binding: Some("session-1".into()),
        permission_mode: None,
    }
}

// Catches duplicate live types, lost fields/binding history, delete retries extending retention,
// and the scheduled sweep deleting live or exactly-30-day records instead of expired history.
#[test]
fn bot_crud_preserves_identity_uniqueness_and_thirty_day_history() {
    let dir = tempfile::Builder::new()
        .tempdir_in(crate::test_support::test_temp_root())
        .unwrap();
    let path = dir.path().join(crate::db::TUIC_DB);
    let orchestrator = create_at(&path, input(BotType::Orchestrator), 1).unwrap();
    let architect = create_at(&path, input(BotType::Architect), 2).unwrap();
    for bot_type in [BotType::Orchestrator, BotType::Architect] {
        assert_eq!(
            create_at(&path, input(bot_type), 3).err().unwrap(),
            BotError::TypeExists { bot_type }
        );
    }
    let saved = serde_json::to_value(get_at(&path, &architect.id).unwrap()).unwrap();
    assert_eq!(saved["name"], "architect");
    assert_eq!(saved["harness"], "ego");
    assert_eq!(saved["runConfig"]["model"], "model-a");
    assert_eq!(saved["repositoryScope"], "all_registered_read");
    assert_eq!(saved["notesFolder"], "/notes/architect");
    assert_eq!(saved["boundary"], "Stay within the agreed task");
    assert!(saved.get("dailyBudget").is_none());
    assert_eq!(saved["triggersPaused"], true);
    assert_eq!(saved["contractVersion"], "1");
    assert_eq!(saved["currentSessionBinding"], "session-1");
    assert_eq!(saved["createdMs"], 2);
    assert_eq!(
        update_at(&path, &architect.id, input(BotType::Orchestrator), 3)
            .err()
            .unwrap(),
        BotError::TypeExists {
            bot_type: BotType::Orchestrator
        }
    );
    let mut changed = input(BotType::Architect);
    changed.name = "Design".into();
    changed.current_session_binding = Some("session-2".into());
    update_at(&path, &architect.id, changed.clone(), 4).unwrap();
    update_at(&path, &architect.id, changed.clone(), 5).unwrap();
    changed.current_session_binding = None;
    update_at(&path, &architect.id, changed.clone(), 6).unwrap();
    let rotated = get_at(&path, &architect.id).unwrap();
    assert_eq!(rotated.definition.name, "Design");
    assert_eq!(rotated.definition.current_session_binding, None);
    assert_eq!(rotated.previous_bindings, ["session-1", "session-2"]);
    assert_eq!(rotated.created_ms, 2);
    assert_eq!(rotated.updated_ms, 6);
    delete_at(&path, &architect.id, 100).unwrap();
    assert_eq!(
        delete_at(&path, &architect.id, 200).unwrap().deleted_ms,
        Some(100)
    );
    assert_eq!(
        update_at(&path, &architect.id, changed, 201).err().unwrap(),
        BotError::NotFound
    );
    let replacement = create_at(&path, input(BotType::Architect), 202).unwrap();
    assert_eq!(list_at(&path, false).unwrap().len(), 2);
    assert_eq!(list_at(&path, true).unwrap().len(), 3);
    // Exercise the real daily-job entry, not just the DELETE helper.
    let config = crate::config::RetentionConfig::default();
    let in_use = crate::db::retention::InUse::default();
    let at_boundary = 100 + 30 * 86_400_000;
    let result = crate::db::retention::run(dir.path(), &config, at_boundary, &in_use);
    assert!(result.contains(&("bots", 0)));
    assert_eq!(
        get_at(&path, &architect.id).unwrap().previous_bindings,
        ["session-1", "session-2"]
    );
    let result = crate::db::retention::run(dir.path(), &config, at_boundary + 1, &in_use);
    assert!(result.contains(&("bots", 1)));
    assert_eq!(
        get_at(&path, &architect.id).err().unwrap(),
        BotError::NotFound
    );
    assert_eq!(get_at(&path, &orchestrator.id).unwrap().id, orchestrator.id);
    assert_eq!(get_at(&path, &replacement.id).unwrap().id, replacement.id);
    assert_eq!(
        serde_json::to_value(BotError::TypeExists {
            bot_type: BotType::Architect
        })
        .unwrap(),
        serde_json::json!({"code":"type_exists","botType":"architect","error":"An active bot of this type already exists"})
    );
}

// Catches replacement-binding resets erasing old messages, late old events entering the new
// binding, unread acknowledgement consuming unseen appends, and refusal losing its reason.
#[test]
fn bot_rotation_preserves_history_unread_provenance_and_refusal() {
    use super::{history::*, runtime::*};
    use crate::acp::{AcpClientEvent, AcpConnectionId, AcpEventEnvelope};
    // A real resumed session kept a settled activeTurn receipt and rotation was wrongly refused.
    let mut turn = crate::acp::AcpTurnSnapshot {
        turn_id: crate::acp::AcpTurnId::new(),
        state: crate::acp::AcpTurnState::Settled,
        stop_reason: None,
        usage: None,
    };
    assert!(turn_is_idle(None));
    assert!(turn_is_idle(Some(&turn)));
    turn.state = crate::acp::AcpTurnState::Running;
    assert!(!turn_is_idle(Some(&turn)));
    turn.state = crate::acp::AcpTurnState::Cancelling;
    assert!(!turn_is_idle(Some(&turn)));
    // Three consecutive updates from the recorded bot history. Only the private text
    // was replaced; the message id, content block and update shape are unchanged.
    let updates: Vec<crate::acp::schema::SessionUpdate> =
        serde_json::from_str(include_str!("fixtures/rotation-reply-chunks.json")).unwrap();
    let mut conversation = vec![AcpClientEvent::PromptSent {
        text: "Keep the answer".into(),
    }];
    conversation.extend(
        updates
            .into_iter()
            .map(|update| AcpClientEvent::SessionUpdate {
                update: Box::new(update),
            }),
    );
    assert_eq!(
        carried_text(conversation.iter()).unwrap(),
        ["User: Keep the answer", "Bot: Retained bot reply."]
    );
    // A second reply must not merge with the first, even when the text matches.
    let mut second = serde_json::to_value(&conversation[1]).unwrap();
    second["update"]["messageId"] = "reply-2".into();
    conversation.push(serde_json::from_value(second).unwrap());
    assert_eq!(
        carried_text(conversation.iter()).unwrap(),
        [
            "User: Keep the answer",
            "Bot: Retained bot reply.",
            "Bot: Retained "
        ]
    );
    // A complete message for the same id replaces, rather than duplicates, its chunks.
    let mut complete = serde_json::to_value(&conversation[1]).unwrap();
    complete["update"]["sessionUpdate"] = "agent_message".into();
    complete["update"]["content"] = serde_json::json!([
        {"type": "text", "text": "Retained bot reply."}
    ]);
    conversation.push(serde_json::from_value(complete).unwrap());
    assert_eq!(
        carried_text(conversation.iter()).unwrap(),
        [
            "User: Keep the answer",
            "Bot: Retained bot reply.",
            "Bot: Retained "
        ]
    );
    // Count UTF-8 bytes, not characters, and keep whole messages at the boundary.
    let boundary = [AcpClientEvent::PromptSent {
        text: "é".repeat(11_997),
    }];
    assert_eq!(
        carried_text(boundary.iter()).unwrap(),
        [format!("User: {}", "é".repeat(11_997))]
    );
    let over = [AcpClientEvent::PromptSent {
        text: "é".repeat(11_998),
    }];
    assert_eq!(carried_text(over.iter()).unwrap(), Vec::<String>::new());
    conversation.splice(0..0, boundary);
    assert_eq!(
        carried_text(conversation.iter()).unwrap(),
        [
            "User: Keep the answer",
            "Bot: Retained bot reply.",
            "Bot: Retained "
        ]
    );
    let dir = tempfile::Builder::new()
        .tempdir_in(crate::test_support::test_temp_root())
        .unwrap();
    let path = dir.path().join(crate::db::TUIC_DB);
    let mut definition = input(BotType::Architect);
    definition.triggers_paused = false;
    let bot = create_at(&path, definition, 1).unwrap();
    let launch_contract = super::contracts::for_launch(&path, dir.path(), &bot.id, None)
        .unwrap()
        .unwrap();
    assert_eq!(launch_contract.binding.bot_id, bot.id);
    assert!(!launch_contract.binding.worker);
    assert!(launch_contract.text.contains("Architect"));
    let connection = AcpConnectionId::new();
    let event = |session: &str, sequence: u64, text: &str| AcpEventEnvelope {
        connection_id: connection,
        generation: 1,
        sequence,
        session_id: Some(session.to_string().into()),
        turn_id: None,
        event: AcpClientEvent::PromptSent { text: text.into() },
    };
    runtime::record_at(
        &path,
        &bot.id,
        "session-1",
        event("session-1", 1, "old message"),
        2,
    )
    .unwrap();
    runtime::record_at(
        &path,
        &bot.id,
        "session-1",
        event("session-1", 1, "old message"),
        2,
    )
    .unwrap();
    mark_read_at(&path, &bot.id, 1).unwrap();
    rotate_at(
        &path,
        &bot.id,
        "session-1",
        "session-2",
        &Carried {
            text: "Only the latest question was carried".into(),
            ..Default::default()
        },
        3,
    )
    .unwrap();
    runtime::record_at(
        &path,
        &bot.id,
        "session-1",
        event("session-1", 2, "late old message"),
        4,
    )
    .unwrap();
    runtime::record_at(
        &path,
        &bot.id,
        "session-2",
        event("session-2", 3, "new message"),
        5,
    )
    .unwrap();
    let history = history_at(&path, &bot.id, Some(1)).unwrap();
    assert_eq!(history.entries.len(), 3);
    assert_eq!(history.first_unread, Some(2));
    assert_eq!(
        history
            .entries
            .iter()
            .map(|e| e.session_id.as_str())
            .collect::<Vec<_>>(),
        ["session-1", "session-2", "session-2"]
    );
    assert!(
        matches!(&history.entries[1].content,HistoryContent::Rotation {previous_session,carried,..} if previous_session=="session-1" && carried=="Only the latest question was carried")
    );
    assert_eq!(history.sections.len(), 2);
    assert!(matches!(
        history.sections[1].items[0],
        history::HistoryItem::Unread
    ));
    let bytes = serde_json::to_string(&history.entries[0]).unwrap();
    mark_read_at(&path, &bot.id, 2).unwrap();
    mark_read_at(&path, &bot.id, 1).unwrap();
    assert_eq!(
        history_at(&path, &bot.id, Some(1)).unwrap().first_unread,
        Some(3)
    );
    assert!(mark_read_at(&path, &bot.id, 20).is_err());
    let mut changed = get_at(&path, &bot.id).unwrap().definition;
    changed.triggers_paused = true;
    update_at(&path, &bot.id, changed.clone(), 6).unwrap();
    assert!(admit_at(&path, &bot.id, 7).is_err());
    assert_eq!(refusals_at(&path).unwrap()[0].2, "Bot triggers are paused");
    changed.triggers_paused = false;
    update_at(&path, &bot.id, changed, 8).unwrap();
    assert!(admit_at(&path, &bot.id, 9).is_ok());
    assert_eq!(refusals_at(&path).unwrap().len(), 0);
    delete_at(&path, &bot.id, 10).unwrap();
    assert_eq!(
        serde_json::to_string(&history_at(&path, &bot.id, Some(1)).unwrap().entries[0]).unwrap(),
        bytes
    );
    assert_eq!(refusals_at(&path).unwrap().len(), 0);
    expire(&path, 11).unwrap();
    assert_eq!(
        connect(&path)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM bot_history", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

// Catches: a saved zero budget still refuses work, budget state survives schema
// cleanup, or removing budget refusal also removes the explicit pause control.
#[test]
fn bot_admission_ignores_removed_budget_and_preserves_pause() {
    use super::runtime::{admit_at, refusals_at};
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = dir.path().join(crate::db::TUIC_DB);
    let mut definition = input(BotType::Orchestrator);
    definition.triggers_paused = false;
    let bot = Bot {
        delivery_limits: Default::default(),
        permission_kept: false,
        id: "legacy-budget-bot".into(),
        definition,
        model_settings: Default::default(),
        previous_bindings: Vec::new(),
        created_ms: 1,
        updated_ms: 1,
        deleted_ms: None,
    };
    // Open the actual pre-removal schema without marking the latest layout prepared.
    let conn = crate::db::open(&path).unwrap();
    let old_version = crate::db::TUIC_SCHEMA
        .migrations
        .iter()
        .position(|batches| {
            batches
                .iter()
                .any(|sql| sql.contains("json_remove(document_json,'$.dailyBudget')"))
        })
        .unwrap();
    for batches in &crate::db::TUIC_SCHEMA.migrations[..old_version] {
        for sql in *batches {
            conn.execute_batch(sql).unwrap();
        }
    }
    conn.pragma_update(None, "user_version", i64::try_from(old_version).unwrap())
        .unwrap();
    let mut document = serde_json::to_value(&bot).unwrap();
    document["dailyBudget"] = serde_json::json!(0);
    conn.execute(
        "INSERT INTO bots(id,bot_type,deleted_ms,document_json) VALUES(?1,'orchestrator',NULL,?2)",
        params![bot.id, document.to_string()],
    )
    .unwrap();
    conn.execute("INSERT INTO bot_runtime(bot_id,refusal,daily_usd,usage_day) VALUES(?1,'Bot daily USD budget is exhausted',100,0)", [&bot.id]).unwrap();
    conn.execute(
        "INSERT INTO bot_session_cost(bot_id,session_id,usd) VALUES(?1,'session-1',100)",
        [&bot.id],
    )
    .unwrap();
    drop(conn);
    let admitted = admit_at(&path, &bot.id, 2).unwrap();
    assert!(
        serde_json::to_value(&admitted)
            .unwrap()
            .get("dailyBudget")
            .is_none()
    );
    assert_eq!(refusals_at(&path).unwrap().len(), 0);
    let conn = connect(&path).unwrap();
    let stored: String = conn
        .query_row(
            "SELECT document_json FROM bots WHERE id=?1",
            [&bot.id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        serde_json::from_str::<serde_json::Value>(&stored)
            .unwrap()
            .get("dailyBudget")
            .is_none()
    );
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(bot_runtime)")
        .unwrap()
        .query_map([], |row| row.get(1))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(
        !columns
            .iter()
            .any(|name| matches!(name.as_str(), "daily_usd" | "usage_day"))
    );
    assert!(
        !conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='bot_session_cost')",
                [],
                |row| row.get::<_, bool>(0)
            )
            .unwrap()
    );
    let mut paused = admitted.definition;
    paused.triggers_paused = true;
    update_at(&path, &bot.id, paused, 3).unwrap();
    assert!(admit_at(&path, &bot.id, 4).is_err());
    assert_eq!(refusals_at(&path).unwrap()[0].2, "Bot triggers are paused");
    let mut resumed = get_at(&path, &bot.id).unwrap().definition;
    resumed.triggers_paused = false;
    update_at(&path, &bot.id, resumed, 5).unwrap();
    assert!(admit_at(&path, &bot.id, 6).is_ok());
    assert_eq!(refusals_at(&path).unwrap().len(), 0);
}

// Catches: an Automation following the bot's replacement turn, forgetting durable
// completion, or losing the typed native binding when the run ledger is reopened.
#[test]
fn automation_binding_reads_exact_recorded_turn_after_bot_replacement() {
    use crate::acp::{AcpClientEvent, AcpConnectionId, AcpEventEnvelope, AcpTurnId};
    use crate::automations::{
        completion::{CompletionEffects, NativeCompletion},
        model::AutomationDefinition,
        run::{RunDetails, RunStatus, RunTrigger, TargetBinding},
        store::{RunOwner, RunStore},
    };
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    let path = crate::db::path(crate::db::TUIC_DB);
    let mut definition = input(BotType::Orchestrator);
    definition.triggers_paused = false;
    let bot = create_at(&path, definition, 1).unwrap();
    let connection = AcpConnectionId::new();
    let turn = AcpTurnId::new();
    let idle: serde_json::Value = include_str!("../../tests/fixtures/acp/permission-turn.jsonl")
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|row| row["params"]["update"]["state"] == "idle")
        .unwrap();
    let event = AcpClientEvent::TurnSettled {
        stop_reason: serde_json::from_value(
            serde_json::json!({"stopReason": idle["params"]["update"]["stopReason"]}),
        )
        .unwrap(),
        usage: None,
    };
    super::runtime::record_at(
        &path,
        &bot.id,
        "session-1",
        AcpEventEnvelope {
            connection_id: connection,
            generation: 1,
            sequence: 1,
            session_id: Some("session-1".into()),
            turn_id: Some(turn),
            event,
        },
        2,
    )
    .unwrap();
    let mut replacement = bot.definition.clone();
    replacement.current_session_binding = Some("replacement-session".into());
    update_at(&path, &bot.id, replacement, 3).unwrap();
    assert!(matches!(
        history::settled_receipt(
            &connect(&path).unwrap(),
            &bot.id,
            "session-1",
            &serde_json::to_value(turn).unwrap()
        )
        .unwrap(),
        Some(AcpClientEvent::TurnSettled { .. })
    ));
    assert!(
        history::settled_receipt(
            &connect(&path).unwrap(),
            &bot.id,
            "replacement-session",
            &serde_json::to_value(turn).unwrap()
        )
        .unwrap()
        .is_none()
    );

    let legacy: AutomationDefinition = serde_json::from_value(serde_json::json!({
        "id":"automation", "name":"Review", "prompt":"Review", "run_config":"profile", "repository":"/project",
        "workspace":{"mode":"existing"}, "cron":"0 9 * * *", "timezone":"UTC", "enabled":true,
        "grace_secs":43200, "overlap":"skip", "max_duration_secs":3600, "precheck":null
    })).unwrap();
    assert!(
        serde_json::to_value(&legacy)
            .unwrap()
            .get("target")
            .is_none(),
        "Legacy definitions must retain the old serialized shape"
    );
    let mut definition = legacy;
    definition.target = crate::automations::model::AutomationTarget::Bot { id: bot.id.clone() };
    definition.run_config.clear();
    definition.validate().unwrap();
    let ledger = root.path().join("automation_runs.sqlite3");
    let owner = RunOwner::acquire_at(&ledger, 10).unwrap();
    let run = owner
        .store()
        .reserve(&definition, RunTrigger::Manual, 10)
        .unwrap()
        .unwrap();
    owner
        .store()
        .transition(&run.id, RunStatus::Prechecking, RunDetails::default(), 11)
        .unwrap();
    let binding = TargetBinding::Bot {
        bot_id: bot.id,
        connection_id: connection,
        session_id: "session-1".into(),
        turn_id: turn,
    };
    owner
        .store()
        .transition(
            &run.id,
            RunStatus::Running,
            RunDetails {
                target_binding: Some(binding.clone()),
                ..Default::default()
            },
            12,
        )
        .unwrap();
    let mut saved = RunStore::open_at(&ledger).unwrap().get(&run.id).unwrap();
    assert_eq!(saved.target_binding, Some(binding));
    assert_eq!(
        NativeCompletion(&state).observe(&saved).native_status,
        Some(RunStatus::Completed)
    );
    if let Some(TargetBinding::Bot { turn_id, .. }) = &mut saved.target_binding {
        *turn_id = AcpTurnId::new();
    }
    assert_eq!(
        NativeCompletion(&state).observe(&saved).native_status,
        Some(RunStatus::Unknown),
        "Another turn must not inherit the recorded completion"
    );
    assert_eq!(
        RunStore::open_at(&ledger)
            .unwrap()
            .get(&run.id)
            .unwrap()
            .status,
        RunStatus::Running,
        "Reading evidence must not mutate the run"
    );
}

// Catches a recoverable recorder fault continuing to refuse work after explicit resume.
#[tokio::test]
async fn bot_resume_acknowledges_history_fault_without_deleting_history() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().to_owned());
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    let executable = root.path().join(if cfg!(windows) {
        "ego-fixture.cmd"
    } else {
        "ego-fixture"
    });
    std::fs::write(
        &executable,
        if cfg!(windows) {
            "@exit /b 0\r\n"
        } else {
            "#!/bin/sh\nexit 0\n"
        },
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    state.config.write().ego_executable = executable.to_str().unwrap().into();
    let path = root.path().join(crate::db::TUIC_DB);
    let bot = create_at(&path, input(BotType::Architect), 1).unwrap();
    let conn = connect(&path).unwrap();
    conn.execute("INSERT INTO bot_runtime(bot_id,fault,refusal) VALUES(?1,'recorder failed','recorder failed')", [&bot.id]).unwrap();
    assert!(runtime::admit_at(&path, &bot.id, 2).is_err());
    runtime::BotRuntime::pause(&state, bot.id.clone(), false)
        .await
        .unwrap();
    assert_eq!(runtime::admit_at(&path, &bot.id, 3).unwrap().id, bot.id);
    let history = history::history_at(&path, &bot.id, Some(1)).unwrap();
    assert_eq!(history.entries.len(), 1);
    assert!(
        matches!(&history.entries[0].content, history::HistoryContent::NeedsYou { reason } if reason == "recorder failed")
    );
}

// Catches the edit form clearing triggersPaused but retaining the old pause refusal.
#[test]
fn bot_edit_updates_the_trigger_refusal() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = dir.path().join(crate::db::TUIC_DB);
    let bot = create_at(&path, input(BotType::Architect), 1).unwrap();
    assert!(runtime::admit_at(&path, &bot.id, 2).is_err());
    let mut definition = bot.definition;
    definition.triggers_paused = false;
    update_at(&path, &bot.id, definition.clone(), 3).unwrap();
    assert_eq!(
        runtime::refusals_at(&path).unwrap(),
        Vec::<(String, String, String)>::new()
    );
    definition.triggers_paused = true;
    update_at(&path, &bot.id, definition, 4).unwrap();
    assert_eq!(
        runtime::refusals_at(&path).unwrap(),
        vec![(bot.id, "architect".into(), "Bot triggers are paused".into())]
    );
}

// Catches edit-form resume retaining a recorder fault, or unrelated edits acknowledging it.
#[test]
fn bot_edit_resume_acknowledges_history_fault_only_on_unpause() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = root.path().join(crate::db::TUIC_DB);
    let bot = create_at(&path, input(BotType::Architect), 1).unwrap();
    let conn = connect(&path).unwrap();
    conn.execute(
        "INSERT INTO bot_runtime(bot_id,fault,refusal) VALUES(?1,'recorder failed','recorder failed')",
        [&bot.id],
    ).unwrap();
    let mut definition = bot.definition;
    definition.name = "Renamed while paused".into();
    update_at(&path, &bot.id, definition.clone(), 2).unwrap();
    assert_eq!(runtime::refusals_at(&path).unwrap()[0].2, "recorder failed");
    definition.triggers_paused = false;
    update_at(&path, &bot.id, definition.clone(), 3).unwrap();
    assert_eq!(runtime::admit_at(&path, &bot.id, 4).unwrap().id, bot.id);
    assert_eq!(runtime::refusals_at(&path).unwrap().len(), 0);
    conn.execute(
        "UPDATE bot_runtime SET fault='recorder failed again',refusal='recorder failed again' WHERE bot_id=?1",
        [&bot.id],
    ).unwrap();
    definition.name = "Renamed while running".into();
    update_at(&path, &bot.id, definition, 5).unwrap();
    assert_eq!(
        runtime::refusals_at(&path).unwrap()[0].2,
        "recorder failed again"
    );
    assert!(runtime::admit_at(&path, &bot.id, 6).is_err());
}
