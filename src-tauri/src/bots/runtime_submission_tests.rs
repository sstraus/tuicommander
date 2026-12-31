use super::*;

// Catches: resolving or steering a target before paused-bot admission can refuse the send.
#[tokio::test]
async fn paused_steer_is_refused_before_resolving_its_target() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    let path = crate::db::path(crate::db::TUIC_DB);
    let bot = create_at(&path, super::super::tests::input(BotType::Architect), 1).unwrap();
    // There is deliberately no ACP target: looking it up before admission would
    // return a transport/target error instead of the observable paused refusal.
    let result = BotRuntime::submit_request(
        &state,
        bot.id.clone(),
        "Correction".into(),
        Some(AcpTurnId::new()),
        Some("paused-send".into()),
    )
    .await;
    assert_eq!(result.err().unwrap().to_string(), "Bot triggers are paused");
    assert_eq!(refusals_at(&path).unwrap()[0].2, "Bot triggers are paused");
    assert!(state.bots.live.is_empty());
}
