use super::*;

// Catches: a forgotten cached ACP connection blocks deletion or destroys retained history.
#[tokio::test]
async fn deletion_with_forgotten_connection_preserves_history_and_retention() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    let path = crate::db::path(crate::db::TUIC_DB);
    let bot = create_at(&path, super::super::tests::input(BotType::Architect), 1).unwrap();
    append(
        &connect(&path).unwrap(),
        &bot.id,
        "session-1",
        HistoryContent::NeedsYou {
            reason: "Keep the design decision".into(),
        },
        2,
    )
    .unwrap();
    state.bots.live.insert(
        bot.id.clone(),
        Live {
            connection_id: AcpConnectionId::new(),
            session_id: "session-1".into(),
        },
    );
    assert!(matches!(
        BotRuntime::delete(&state, bot.id.clone(), false).await,
        Err(BotError::InvalidInput { .. })
    ));
    assert_eq!(get_at(&path, &bot.id).unwrap().deleted_ms, None);
    let deleted = BotRuntime::delete(&state, bot.id.clone(), true)
        .await
        .unwrap();
    assert!(deleted.deleted_ms.is_some());
    assert!(list_at(&path, false).unwrap().is_empty());
    assert_eq!(list_at(&path, true).unwrap().len(), 1);
    assert_eq!(
        serde_json::to_value(history_at(&path, &bot.id, Some(1)).unwrap().entries).unwrap(),
        serde_json::json!([{
            "seq": 1, "sessionId": "session-1", "createdMs": 2,
            "kind": "needsYou", "reason": "Keep the design decision"
        }])
    );
    assert_eq!(
        BotRuntime::delete(&state, bot.id, true)
            .await
            .unwrap()
            .deleted_ms,
        deleted.deleted_ms
    );
}
