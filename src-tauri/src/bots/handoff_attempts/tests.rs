use super::*;
use crate::{agent_health, state::SessionState};
use std::sync::Arc;

// N2 persistence/transport seam: catches a dropped exchange at spawn return,
// duplicate native/fallback notices, a question closing the work obligation,
// and an answered request waking again after reopening the database.
#[tokio::test]
async fn delegation_attempts_preserve_questions_and_answers() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let path = crate::db::path(crate::db::TUIC_DB);
    let owner = create_at(&path, super::super::tests::input(BotType::Orchestrator), 1).unwrap();
    let exchange = Attempt::new("child".into());
    let receipt = work::execute_at(
        &path,
        work::Command::Create {
            bot_id: owner.id.clone(),
            text: "Review the change".into(),
            source_object: serde_json::json!({"attempt":exchange}),
        },
    )
    .unwrap();
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    state
        .session_maps
        .session_parent
        .insert("child".into(), owner.id.clone());
    let mut snapshot = SessionState {
        awaiting_input: true,
        wait_request: Some("q-1".into()),
        question_text: Some("Which branch should I review?".into()),
        ..Default::default()
    };
    state
        .session_maps
        .session_states
        .insert("child".into(), snapshot.clone());
    agent_health::report_question(&state, "child", "child", &snapshot);
    agent_health::report_question(&state, "child", "child", &snapshot);
    let messages = state.agent_inbox.get(&owner.id).unwrap();
    assert_eq!(messages.len(), 1);
    let payload: serde_json::Value = serde_json::from_str(&messages[0].content).unwrap();
    assert_eq!(payload["type"], "child_question");
    assert_eq!(payload["question"], "Which branch should I review?");
    assert_eq!(payload["attempt"], exchange.id);
    assert_eq!(payload["receipt"], "R-1");
    drop(messages);
    assert!(!state.child_obligations.contains_key("child"));
    let waiting = work::execute_at(
        &path,
        work::Command::Get {
            id: receipt.reference.id.clone(),
        },
    )
    .unwrap();
    assert_eq!(
        waiting.source_object["attempt"]["questions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        waiting.source_object["attempt"]["questions"][0]["answer"],
        serde_json::Value::Null
    );
    let reply = handoffs::execute(
        &state,
        serde_json::from_value(serde_json::json!({
            "action":"record_answer", "receipt":receipt.reference.id, "attempt":exchange.id,
            "question":"q-1", "answerer":"user", "text":"Review feat/parser", "routed_to_user":true,
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        reply["sourceObject"]["attempt"]["questions"][0]["answer"]["text"],
        "Review feat/parser"
    );
    assert!(!agent_health::question_is_current(&state, "child", "q-1"));
    let restarted = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    restarted
        .session_maps
        .session_parent
        .insert("child".into(), owner.id.clone());
    restarted
        .session_maps
        .session_states
        .insert("child".into(), snapshot.clone());
    agent_health::report_question(&restarted, "child", "child", &snapshot);
    assert_eq!(
        restarted.agent_inbox.get(&owner.id).map(|mail| mail.len()),
        None
    );
    snapshot.wait_request = Some("q-2".into());
    snapshot.question_text = Some("Should I include the docs?".into());
    restarted
        .session_maps
        .session_states
        .insert("child".into(), snapshot.clone());
    agent_health::report_question(&restarted, "child", "child", &snapshot);
    assert_eq!(restarted.agent_inbox.get(&owner.id).unwrap().len(), 1);
    let reopened = work::execute_at(
        &path,
        work::Command::Get {
            id: receipt.reference.id,
        },
    )
    .unwrap();
    let questions = &reopened.source_object["attempt"]["questions"];
    assert_eq!(questions[0]["id"], "q-1");
    assert_eq!(questions[0]["answer"]["answerer"], "user");
    assert_eq!(questions[0]["answer"]["routedToUser"], true);
    assert_eq!(questions[1]["id"], "q-2");
    assert_eq!(questions[1]["answer"], serde_json::Value::Null);

    // A restart while q-2 is still unanswered must retain it and publish only
    // one current notice even when native and fallback observations repeat.
    let waiting_restart = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    waiting_restart
        .session_maps
        .session_parent
        .insert("child".into(), owner.id.clone());
    waiting_restart
        .session_maps
        .session_states
        .insert("child".into(), snapshot.clone());
    agent_health::report_question(&waiting_restart, "child", "child", &snapshot);
    agent_health::report_question(&waiting_restart, "child", "child", &snapshot);
    let pending_mail = waiting_restart.agent_inbox.get(&owner.id).unwrap();
    assert_eq!(pending_mail.len(), 1);
    let pending_payload: serde_json::Value =
        serde_json::from_str(&pending_mail[0].content).unwrap();
    assert_eq!(pending_payload["question_id"], "q-2");
    assert_eq!(
        question_pending_at(&path, "child", "q-2").unwrap(),
        Some(true)
    );
    let retained = work::execute_at(&path, work::Command::Get { id: "R-1".into() }).unwrap();
    assert_eq!(retained.source_object["attempt"]["questions"], *questions);
    drop(pending_mail);
}
