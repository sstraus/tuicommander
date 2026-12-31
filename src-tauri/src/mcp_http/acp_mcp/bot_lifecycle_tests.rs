use super::*;
use crate::acp::{
    AcpClientEvent, AcpConnectRequest, AcpConnectionId, AcpSessionAuthority, EgoAcpConfig,
};
use crate::bots::{self, BotType, history, runtime::BotRuntime};
use std::path::{Path, PathBuf};

#[path = "bot_lifecycle_tests/program_change.rs"]
mod program_change;

fn fixture_agent() -> PathBuf {
    let executable = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!(
            "tuic-acp-fixture-agent{}",
            std::env::consts::EXE_SUFFIX
        ));
    assert!(
        executable.is_file(),
        "nextest setup must build fixture agent"
    );
    executable
}

async fn connected_fixture(
    state: &Arc<AppState>,
    root: &Path,
    peer: &str,
    main: bool,
    extra: &[Value],
) -> AcpConnectionId {
    std::fs::create_dir_all(root).unwrap();
    std::fs::copy(
        "tests/fixtures/acp/ego-0.4.23-v2-initialize.json",
        root.join("initialize.json"),
    )
    .unwrap();
    let mut steps = vec![
        json!({"step":"expect","method":"initialize","capture":"init","params":{"protocolVersion":2}}),
        json!({"step":"respond","to":"init","result_file":"initialize.json"}),
        json!({"step":"expect","method":"session/new","capture":"new"}),
        json!({"step":"respond","to":"new","result":{"sessionId":"mail-chat"}}),
    ];
    if main {
        // The pause barrier rejects an accidental prompt before the admitted wake.
        steps.push(json!({"step":"expect","method":"session/list","capture":"paused"}));
        steps.push(json!({"step":"respond","to":"paused","result":{"sessions":[]}}));
        // Actual ego 0.5.2 subscription updates captured by the isolated lifecycle probe
        // on 2026-12-11. Only the envelope's session id is local to this fixture.
        let recorded: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/acp/ego-0.5.2-bot-reply.json"
        ))
        .unwrap();
        steps.push(json!({"step":"expect","method":"session/prompt","capture":"wake","params":{"prompt":[{"type":"text","text":crate::pty::PEER_MAIL_WAKE}]}}));
        steps.push(json!({"step":"notify","method":"session/update","params":{"sessionId":"mail-chat","update":recorded["running"]}}));
        steps.push(json!({"step":"respond","to":"wake","result":{"messageId":"01a262c0-0cf4-7129-b5a9-5533ddd048b3"}}));
        let tools: Vec<Value> = include_str!("../../../tests/fixtures/acp/acp-mcp-tool-call.jsonl")
            .lines()
            .filter(|line| line.starts_with('{'))
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter_map(|row| row.get("params")?.get("update").cloned())
            .filter(|update| update["toolCallId"] == "01a226df-345b-76af-bda9-40339fce2a7d")
            .collect();
        for update in [&tools[0], &recorded["reply"], &tools[1], &recorded["idle"]] {
            steps.push(json!({"step":"notify","method":"session/update","params":{"sessionId":"mail-chat","update":update}}));
        }
    }
    steps.extend_from_slice(extra);
    // Remain alive until lifecycle shutdown, without timers or busy waits.
    steps.push(json!({"step":"expect","method":"session/list","capture":"hold"}));
    std::fs::write(
        root.join("scenario.jsonl"),
        steps
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    // The main bot resolves its engagement contract through the production launch path.
    // The fixture asserts every argv item, including this injected system instruction.
    if let Some(contract) = bots::contracts::for_launch(
        &crate::db::path(crate::db::TUIC_DB),
        &crate::config::config_dir(),
        peer,
        None,
    )
    .unwrap()
    {
        std::fs::write(root.join("expected-master-prompt.txt"), contract.text).unwrap();
    }
    let connection = state
        .acp
        .connect_with_peer(
            &EgoAcpConfig {
                executable: fixture_agent(),
                profile: String::new(),
                master_prompt: String::new(),
                ai_chat: false,
            },
            AcpConnectRequest {
                root: root.into(),
                env: None,
            },
            peer.into(),
        )
        .await
        .unwrap();
    state
        .acp
        .new_session(
            connection.connection_id,
            AcpSessionAuthority {
                cwd: root.into(),
                additional_directories: vec![],
                mcp_servers: vec![],
            },
        )
        .await
        .unwrap();
    connection.connection_id
}

// Catches inbox admission bypass, deletion overtaking the collector, broken-parent descendant
// leaks, and an unread cursor resetting the backend projection within one binding.
#[tokio::test]
async fn bot_mail_admission_delete_drain_and_orphaned_descendants() {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let root = tempfile::TempDir::new_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().join("config"));
        let state = Arc::new(crate::state::tests_support::make_test_app_state_in(root.path()));
        let path = crate::db::path(crate::db::TUIC_DB);
        let definition = |kind: &str| serde_json::from_value(json!({
            "name":kind,"botType":kind,"harness":"ego",
            "runConfig":{"name":"fixture","command":"ego","args":[]},
            "repositoryScope":if kind=="architect" {"all_registered_read"} else {"all_registered_read_write"},
            "notesFolder":root.path().join("notes").to_string_lossy(),
            "triggersPaused":true,"contractVersion":"fixture","currentSessionBinding":"mail-chat"
        })).unwrap();
        let bot = bots::create_at(&path, definition("architect"), 1).unwrap();
        let other = bots::create_at(&path, definition("orchestrator"), 1).unwrap();
        let main = connected_fixture(&state, &root.path().join("main"), &bot.id, true, &[]).await;
        let host = AcpMcpHost::new(&state);
        // This is the actual inbox forwarder's configured waker, not direct admission.
        assert!((host.wake)(bot.id.clone(), state.acp.wake_ticket(&bot.id)).await.is_none());
        state.acp.list_sessions(main, Default::default()).await.unwrap();
        assert!(!state.acp.page(main, 0, None, None).unwrap().events.iter()
            .any(|event| matches!(event.event, AcpClientEvent::PromptSent { .. })));
        assert_eq!(bots::runtime::refusals_at(&path).unwrap().into_iter().find(|row| row.0 == bot.id).unwrap().2, "Bot triggers are paused");
        BotRuntime::pause(&state, bot.id.clone(), false).await.unwrap();
        let mut stream = state.acp.subscribe(main, 0).unwrap();
        assert!((host.wake)(bot.id.clone(), state.acp.wake_ticket(&bot.id)).await.is_some());
        loop {
            match stream.next_frame().await {
                crate::acp::AcpStreamFrame::Event(row) if matches!(row.event, AcpClientEvent::TurnSettled { .. }) => break,
                crate::acp::AcpStreamFrame::Event(_) => {},
                frame => panic!("expected settled turn: {frame:?}"),
            }
        }
        // Deliberately no history collector: the committed reply is still only in the journal.
        assert!(!serde_json::to_string(&history::history_at(&path, &bot.id, Some(1)).unwrap().entries).unwrap().contains("BOT_LIVE_ALPHA"));
        let child = "550e8400-e29b-41d4-a716-446655440a02";
        let unrelated = "550e8400-e29b-41d4-a716-446655440a03";
        let worker = bots::contracts::for_launch(&path, root.path(), &bot.id, None).unwrap().unwrap();
        let other_contract = bots::contracts::for_launch(&path, root.path(), &other.id, None).unwrap().unwrap();
        for (peer, contract) in [(child, worker), (unrelated, other_contract)] {
            let inherited = bots::contracts::for_launch(&path, root.path(), peer, Some(&contract.binding)).unwrap().unwrap();
            let mut session = crate::state::SessionState::default();
            inherited.record(&mut session);
            state.session_maps.session_states.insert(peer.into(), session);
        }
        state.session_maps.session_parent.insert("intermediate".into(), bot.id.clone());
        state.session_maps.session_parent.insert(child.into(), "intermediate".into());
        // Normal parent teardown removes only this edge, leaving its child alive.
        state.session_maps.session_parent.remove("intermediate");
        let descendant = connected_fixture(&state, &root.path().join("child"), child, false, &[]).await;
        let independent = connected_fixture(&state, &root.path().join("other"), unrelated, false, &[]).await;
        let stopped = BotRuntime::stop_children(&state, &bot.id).await.unwrap();
        assert!(stopped.iter().any(|id| id == child));
        assert!(!stopped.iter().any(|id| id == unrelated));
        assert!(state.acp.snapshot(descendant).unwrap().settlement.is_some());
        assert!(state.acp.snapshot(independent).unwrap().settlement.is_none());
        // Delete must use the same descendant discovery, and must drain the main journal.
        let descendant = connected_fixture(&state, &root.path().join("child-again"), child, false, &[]).await;
        BotRuntime::delete(&state, bot.id.clone(), true).await.unwrap();
        assert!(state.acp.snapshot(descendant).unwrap().settlement.is_some());
        assert!(state.acp.snapshot(independent).unwrap().settlement.is_none());
        let retained = history::history_at(&path, &bot.id, Some(1)).unwrap();
        assert!(serde_json::to_string(&retained.entries).unwrap().contains("BOT_LIVE_ALPHA"));
        let count = retained.entries.len();
        let tool_start = retained.entries.iter().find(|entry| {
            let value = serde_json::to_value(entry).unwrap();
            value.pointer("/event/event/update/toolCallId").and_then(Value::as_str) == Some("01a226df-345b-76af-bda9-40339fce2a7d")
        }).unwrap().seq;
        history::mark_read_at(&path, &bot.id, tool_start).unwrap();
        let reopened = history::history_at(&path, &bot.id, Some(1)).unwrap();
        assert_eq!(reopened.entries.len(), count);
        assert_eq!(reopened.sections.len(), 1, "unread cursor must not split one binding");
        assert_eq!(reopened.sections[0].items.iter().filter(|item| matches!(item, history::HistoryItem::Unread)).count(), 1);
        let marker = reopened.sections[0].items.iter().position(|item| matches!(item, history::HistoryItem::Unread)).unwrap();
        let first_tool = reopened.sections[0].items.iter().position(|item| {
            let value = serde_json::to_value(item).unwrap();
            value.pointer("/frame/event/update/toolCallId").and_then(Value::as_str) == Some("01a226df-345b-76af-bda9-40339fce2a7d")
        }).unwrap();
        assert!(marker < first_tool, "unread completion must mark its original card, not the empty tail");
        state.acp.kill(independent).await.unwrap();
        assert_eq!(bots::get_at(&path, &other.id).unwrap().definition.bot_type, BotType::Orchestrator);
    }).await.expect("bot lifecycle harness must finish");
}

// Catches: a rotation that commits the new binding and then fails to close the old session
// or deliver the carried memory returns an error but leaves no Needs-you entry, so the bot
// silently continues in a session without its recent conversation.
#[tokio::test]
async fn rotation_failing_after_commit_asks_the_user() {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let root = tempfile::TempDir::new_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().join("config"));
        let state = Arc::new(crate::state::tests_support::make_test_app_state_in(root.path()));
        let path = crate::db::path(crate::db::TUIC_DB);
        let bot = bots::create_at(&path, serde_json::from_value(json!({
            "name":"architect","botType":"architect","harness":"ego",
            "runConfig":{"name":"fixture","command":"ego","args":[]},
            "repositoryScope":"all_registered_read",
            "notesFolder":root.path().join("notes").to_string_lossy(),
            "triggersPaused":false,"contractVersion":"fixture","currentSessionBinding":"mail-chat"
        })).unwrap(), 1).unwrap();
        // The recorded ego 0.4.23 offer has no session close, so detaching the old
        // session fails after the replacement binding is committed.
        let connection = connected_fixture(&state, &root.path().join("main"), &bot.id, false, &[
            json!({"step":"expect","method":"session/new","capture":"rotated"}),
            json!({"step":"respond","to":"rotated","result":{"sessionId":"rotated"}}),
        ]).await;
        state.bots.live.insert(bot.id.clone(), bots::runtime::Live {
            connection_id: connection,
            session_id: "mail-chat".into(),
        });
        assert!(BotRuntime::rotate(&state, bot.id.clone()).await.is_err());
        assert_eq!(bots::get_at(&path, &bot.id).unwrap().definition.current_session_binding.as_deref(), Some("rotated"));
        let needs_you: Vec<_> = history::history_at(&path, &bot.id, Some(1)).unwrap().entries.into_iter()
            .filter_map(|entry| match entry.content {
                history::HistoryContent::NeedsYou { reason } => Some((entry.session_id, reason)),
                _ => None,
            })
            .collect();
        assert_eq!(needs_you, [("rotated".to_string(), "The bot moved to a new session, but its recent conversation was not carried over. Earlier context remains in the bot history; tell the bot what it still needs.".to_string())]);
        state.acp.kill(connection).await.unwrap();
    }).await.expect("bot rotation harness must finish");
}
