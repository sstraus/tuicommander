use super::*;
use crate::stories::{NewPlan, NewStory, StoryAction, StoryCommand, StoryOrigin};
use tuic_ipc::paths::CanonicalPath as _;

// Catches: a missing live stage creates a warning solely from a managed identity.
#[test]
fn boss_attention_health_absent_stage_is_not_a_problem() {
    let rows = [None, Some("managed")]
        .into_iter()
        .map(|identity| SessionInfo {
            session_id: "worker".into(),
            tuic_session: identity.map(str::to_owned),
            ..Default::default()
        })
        .collect();
    let mut result = BossAttention::default();
    add_health(&mut result, rows);
    assert!(result.health.is_empty(), "{:?}", result.health);
}

// Catches: removing the absent-stage warning also hides explicit failures or problem stages.
#[test]
fn boss_attention_health_keeps_real_problems_visible() {
    let base = SessionInfo {
        tuic_session: Some("managed".into()),
        ..Default::default()
    };
    let mut failed_report = base.clone();
    failed_report.agent_report.report = Some(crate::agent_report::AgentReport {
        state: ReportState::Failed,
        work_item: None,
        wait_for: None,
        question: None,
        artifacts: Vec::new(),
    });
    let mut stalled = base.clone();
    stalled.agent_report.stalled = true;
    let mut failed_state = base.clone();
    failed_state.state = Some(crate::state::SessionState {
        last_error: Some("Process failed".into()),
        ..Default::default()
    });
    let mut input_stalled = base.clone();
    input_stalled.agent_report.stage = Some("undelivered_input".into());
    let mut blocked = base;
    blocked.agent_report.stage = Some("blocked".into());
    let cases = [
        (
            "report",
            failed_report,
            "Failed",
            "The agent reported a failure.",
        ),
        (
            "stall",
            stalled,
            "Stalled",
            "The owning host flagged no report, input or output within its configured silence window.",
        ),
        ("error", failed_state, "Failed", "Process failed"),
        (
            "input",
            input_stalled,
            "Input stalled",
            "Input is pending, failed or delivery is uncertain.",
        ),
        (
            "blocked",
            blocked,
            "Blocked",
            "The agent is waiting for a dependency or recovery.",
        ),
    ];
    let mut result = BossAttention::default();
    let rows = cases
        .iter()
        .map(|(id, row, _, _)| {
            let mut row = row.clone();
            row.session_id = (*id).into();
            row
        })
        .collect();
    add_health(&mut result, rows);
    let actual: Vec<_> = result
        .health
        .iter()
        .map(|health| {
            (
                health.session_id.as_str(),
                health.kind.as_str(),
                health.reason.as_str(),
            )
        })
        .collect();
    let expected: Vec<_> = cases
        .iter()
        .map(|(id, _, kind, reason)| (*id, *kind, *reason))
        .collect();
    assert_eq!(actual, expected);
}

// Catches: the consumer ignores the host's explicit stalled flag or invents a
// stall from a working stage with no such flag.
#[test]
fn boss_attention_health_uses_the_host_stalled_flag() {
    let mut row = SessionInfo {
        session_id: "worker".into(),
        ..Default::default()
    };
    row.agent_report.stage = Some("working".into());
    row.agent_report.stalled = true;
    let mut result = BossAttention::default();
    add_health(&mut result, vec![row.clone()]);
    assert_eq!(result.health[0].kind, "Stalled");
    row.agent_report.stalled = false;
    let mut current = BossAttention::default();
    add_health(&mut current, vec![row]);
    assert!(current.health.is_empty());
}

// Catches: native manual checks never reach the decision list, or a cancelled
// story remains there because the projection retained a previous snapshot.
#[test]
fn boss_attention_native_story_qa_is_current_not_cached() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(dir.path().join("config"));
    let project = dir
        .path()
        .canonical_path()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let store = StoryStore::open().unwrap();
    let plan = store
        .create_plan(NewPlan {
            project: project.clone(),
            title: "Release".into(),
            source: "release.md".into(),
        })
        .unwrap();
    let plan_id = plan.id;
    let story = store
        .create_story(NewStory {
            story_type: None,
            plan_id: plan_id.clone(),
            title: "Check the native view".into(),
            criteria: vec!["[MANUAL] Verify rendering".into()],
            priority: 2,
            origin: StoryOrigin::Native,
            file_scope: vec![],
        })
        .unwrap();
    let change = |command| {
        let current = store.get_story(&story.id).unwrap();
        crate::stories::story_action(
            &project,
            StoryAction::Transition {
                story_id: story.id.clone(),
                expected_revision: current.revision,
                command,
            },
            None,
        )
        .unwrap();
    };
    change(StoryCommand::StartManual);
    assert_eq!(store.get_story(&story.id).unwrap().status, StoryStatus::Qa);
    let read = || {
        let mut result = BossAttention::default();
        add_project(&mut result, &store, &project).unwrap();
        result
    };
    let result = read();
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].story.as_ref().unwrap().id, story.id);
    assert_eq!(result.items[0].title, "Check the native view");
    assert_eq!(result.items[0].kind, AttentionKind::ManualCheck);
    assert_eq!(result.items[0].plan_id.as_deref(), Some(plan_id.as_str()));
    change(StoryCommand::WontFix);
    assert_eq!(read().items, [] as [AttentionItem; 0]);
}

// Catches: the reply for a remote mirror carries another kind of item. A released
// client that does not know the kind rejects the reply and loses the manual checks.
#[tokio::test]
async fn local_only_reply_has_only_the_manual_checks() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(dir.path().join("config"));
    let project = dir.path().canonical_path().unwrap();
    let project = project.to_str().unwrap();
    let store = StoryStore::open().unwrap();
    let plan = store
        .create_plan(NewPlan {
            project: project.into(),
            title: "Release".into(),
            source: "release.md".into(),
        })
        .unwrap();
    let story = store
        .create_story(NewStory {
            story_type: None,
            plan_id: plan.id,
            title: "Check the native view".into(),
            criteria: vec!["[MANUAL] Verify rendering".into()],
            priority: 2,
            origin: StoryOrigin::Native,
            file_scope: vec![],
        })
        .unwrap();
    store
        .transition_from_local_api(&story.id, story.revision, StoryCommand::StartManual)
        .unwrap();
    crate::config::replace_repositories_for_test(serde_json::json!({"repos": {project: {}}}))
        .unwrap();
    let bots = crate::db::path(crate::db::TUIC_DB);
    let definition = serde_json::from_value(serde_json::json!({
        "name":"Build Bot", "botType":"orchestrator", "harness":"ego",
        "runConfig":{"name":"bot", "command":"ego", "args":["acp"]},
        "repositoryScope":"all_registered_read_write", "notesFolder":"/notes",
        "triggersPaused":false, "contractVersion":"1", "currentSessionBinding":"session-1"
    }))
    .unwrap();
    let bot = crate::bots::create_at(&bots, definition, 1).unwrap();
    crate::bots::questions::request_at(&bots, &bot.id, "Ship on Friday?", 2).unwrap();
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    let full = load(state.clone(), false).await.unwrap();
    let ticket = |item: &AttentionItem| item.kind == AttentionKind::QuestionTicket;
    assert!(full.items.iter().any(ticket));
    let local = load(state, true).await.unwrap();
    assert_eq!(local.warnings, [] as [String; 0]);
    assert_eq!(local.items.len(), 1, "{:?}", local.items);
    assert_eq!(local.items[0].id, format!("story:{}", story.id));
    assert_eq!(local.items[0].kind, AttentionKind::ManualCheck);
}

// N2: the transport projection keeps each unanswered question, not only the latest prompt.
#[test]
fn question_projection_keeps_each_unanswered_progress_question() {
    use crate::progress::{
        NewProgressEntry, ProgressKind, ProgressQuestion, ProgressReplyDelivery,
        ProgressReplyInput, ProgressStore,
    };
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_path_buf());
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    crate::test_support::agent_session(&state, "parent", crate::pty::SHELL_IDLE);
    let store = ProgressStore::open().unwrap();
    let mut ids = Vec::new();
    for text in ["First?", "Second?"] {
        let entry = store
            .record_report(
                "/project",
                &NewProgressEntry {
                    kind: ProgressKind::Blocked,
                    text: text.into(),
                    step: None,
                    agent_name: None,
                },
                Some("parent"),
                Some("author"),
                Some(ProgressQuestion::YesNo),
            )
            .unwrap();
        ids.push(entry.id);
    }
    crate::state::tests_support::apply_replay_event(&state, &crate::state::AppEvent::PtyParsed {
        session_id: "parent".into(), parsed: serde_json::json!({"type":"question", "prompt_text":"Second?", "source":"progress-blocked", "confident":true}).into(),
    });
    let rows = [SessionInfo {
        session_id: "parent".into(),
        tuic_session: Some("author".into()),
        display_name: Some("Coordinator".into()),
        state: Some(
            state
                .session_maps
                .session_states
                .get("parent")
                .unwrap()
                .clone(),
        ),
        ..Default::default()
    }];
    let read = |rows: &[SessionInfo]| {
        let mut result = BossAttention::default();
        add_questions(&mut result, &state, rows);
        result
            .items
            .into_iter()
            .map(|item| (item.kind, item.detail))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        read(&rows),
        vec![
            (AttentionKind::ProgressQuestion, "First?".into()),
            (AttentionKind::ProgressQuestion, "Second?".into())
        ]
    );
    store
        .reply(
            "/project",
            &ProgressReplyInput {
                entry_id: ids[0],
                request_id: "answer-first".into(),
                text: None,
                answer: Some(true),
            },
            |_, _, _, _| Ok(ProgressReplyDelivery::Queued),
        )
        .unwrap();
    assert_eq!(
        read(&rows),
        vec![(AttentionKind::ProgressQuestion, "Second?".into())]
    );
    store
        .reply(
            "/project",
            &ProgressReplyInput {
                entry_id: ids[1],
                request_id: "answer-second".into(),
                text: None,
                answer: Some(false),
            },
            |_, _, _, _| Ok(ProgressReplyDelivery::Queued),
        )
        .unwrap();
    assert_eq!(read(&rows), vec![]);
    assert_eq!(read(&[]), vec![]);
}

fn ask_yes_no(text: &str) {
    use crate::progress::{NewProgressEntry, ProgressKind, ProgressQuestion, ProgressStore};
    ProgressStore::open()
        .unwrap()
        .record_report(
            "/project",
            &NewProgressEntry {
                kind: ProgressKind::Blocked,
                text: text.into(),
                step: None,
                agent_name: None,
            },
            Some("parent"),
            Some("author"),
            Some(ProgressQuestion::YesNo),
        )
        .unwrap();
}

// Catches: the agent's own Stop hook (`state=idle`, published as an empty user-input
// clear by `tuic_state_awaiting_event`) counts as the user's answer and hides the question.
#[test]
fn question_projection_survives_the_agents_own_idle_hook() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_path_buf());
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    crate::test_support::agent_session(&state, "parent", crate::pty::SHELL_IDLE);
    ask_yes_no("Ship?");
    // The hook must land in a later millisecond than the journal row.
    std::thread::sleep(std::time::Duration::from_millis(5));
    crate::state::tests_support::apply_replay_event(
        &state,
        &crate::state::AppEvent::PtyParsed {
            session_id: "parent".into(),
            parsed: serde_json::json!({"type": "user-input", "content": "", "line": -1}).into(),
        },
    );
    let rows = [SessionInfo {
        session_id: "parent".into(),
        tuic_session: Some("author".into()),
        state: state
            .session_maps
            .session_states
            .get("parent")
            .map(|row| row.clone()),
        ..Default::default()
    }];
    let mut result = BossAttention::default();
    add_questions(&mut result, &state, &rows);
    let details: Vec<_> = result.items.iter().map(|i| i.detail.as_str()).collect();
    assert_eq!(details, ["Ship?"]);
}

// Catches: a restart gives the restored agent a new PTY id, so its open question is lost.
#[test]
fn question_projection_follows_the_restored_agent_after_a_restart() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_path_buf());
    let state = crate::state::tests_support::make_test_app_state_in(root.path());
    ask_yes_no("Ship?");
    let rows = [SessionInfo {
        session_id: "restored-pty".into(),
        tuic_session: Some("author".into()),
        state: Some(Default::default()),
        ..Default::default()
    }];
    let mut result = BossAttention::default();
    add_questions(&mut result, &state, &rows);
    let details: Vec<_> = result.items.iter().map(|i| i.detail.as_str()).collect();
    assert_eq!(details, ["Ship?"]);
}

// Catches: `progress blocked` without a yes/no question is taken for a journaled question
// and disappears from Needs you, so no channel announces it.
#[test]
fn question_projection_keeps_a_plain_blocked_report() {
    use crate::progress::{NewProgressEntry, ProgressKind, ProgressStore};
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_path_buf());
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    crate::test_support::agent_session(&state, "parent", crate::pty::SHELL_IDLE);
    ProgressStore::open()
        .unwrap()
        .record_report(
            "/project",
            &NewProgressEntry {
                kind: ProgressKind::Blocked,
                text: "Which scope?".into(),
                step: None,
                agent_name: None,
            },
            Some("parent"),
            Some("author"),
            None,
        )
        .unwrap();
    crate::state::tests_support::apply_replay_event(
        &state,
        &crate::state::AppEvent::PtyParsed {
            session_id: "parent".into(),
            parsed: serde_json::json!({"type": "question", "prompt_text": "Which scope?",
                "source": "progress-blocked", "confident": true})
            .into(),
        },
    );
    let rows = [SessionInfo {
        session_id: "parent".into(),
        tuic_session: Some("author".into()),
        state: state
            .session_maps
            .session_states
            .get("parent")
            .map(|row| row.clone()),
        ..Default::default()
    }];
    let mut result = BossAttention::default();
    add_questions(&mut result, &state, &rows);
    let items: Vec<_> = result
        .items
        .iter()
        .map(|item| (item.kind, item.detail.as_str()))
        .collect();
    assert_eq!(items, [(AttentionKind::TerminalQuestion, "Which scope?")]);
}

// Catches: the agent's own busy and idle hooks hide a free-text question from Needs
// you; or the user's answer, which arrives as mail, leaves it there.
#[cfg(unix)]
#[test]
fn plain_blocked_question_stays_until_the_users_mail_reaches_the_agent() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_path_buf());
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    crate::test_support::insert_recording_session(&state, "parent");
    crate::test_support::agent_session(&state, "parent", crate::pty::SHELL_IDLE);
    state.bind_live_pty("author", "parent");
    let apply = |parsed: serde_json::Value| {
        crate::state::tests_support::apply_replay_event(
            &state,
            &crate::state::AppEvent::PtyParsed {
                session_id: "parent".into(),
                parsed: parsed.into(),
            },
        );
    };
    let questions = || {
        let rows = [SessionInfo {
            session_id: "parent".into(),
            tuic_session: Some("author".into()),
            state: state
                .session_maps
                .session_states
                .get("parent")
                .map(|row| row.clone()),
            ..Default::default()
        }];
        let mut result = BossAttention::default();
        add_questions(&mut result, &state, &rows);
        result
            .items
            .into_iter()
            .map(|item| item.detail)
            .collect::<Vec<_>>()
    };
    apply(
        serde_json::json!({"type": "question", "prompt_text": "Which scope?",
        "source": "progress-blocked", "confident": true}),
    );
    apply(serde_json::json!({"type": "protocol-question-cleared"}));
    apply(serde_json::json!({"type": "user-input", "content": "", "line": -1}));
    assert_eq!(questions(), ["Which scope?"]);

    let mut events = state.event_bus.subscribe();
    let mut mail = |id: &str, from: &str| {
        state.push_agent_inbox(
            "author",
            crate::state::AgentMessage {
                id: id.into(),
                from_tuic_session: from.into(),
                from_name: from.into(),
                content: "The whole project".into(),
                timestamp: 1,
                report: None,
                delivered_via_channel: false,
            },
        );
        while let Ok(event) = events.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
    };
    mail("peer", "other-agent");
    assert_eq!(questions(), ["Which scope?"], "a peer does not answer it");
    mail("answer", "user");
    assert_eq!(questions(), [""; 0]);
}
