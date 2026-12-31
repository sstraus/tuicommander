use super::*;

// Catches: saved edits appear active, secret launch values escape the projection,
// comparison failures look clean, or a read creates a workspace/replaces the launch recipe.
#[test]
fn settings_state_reports_only_pending_field_names_without_runtime_mutation() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = crate::state::tests_support::make_test_app_state_in(root.path());
    let first_root = root.path().join("first");
    let second_root = root.path().join("second");
    std::fs::create_dir(&first_root).unwrap();
    std::fs::create_dir(&second_root).unwrap();
    {
        let mut config = state.config.write();
        config.ai_chat_workspace = first_root.to_string_lossy().into_owned();
        config.ego_executable = "/first/ego".into();
    }
    let path = crate::db::path(crate::db::TUIC_DB);
    let mut definition = super::super::tests::input(BotType::Architect);
    definition.notes_folder = root.path().join("notes").to_string_lossy().into_owned();
    definition.working_folder = first_root.to_string_lossy().into_owned();
    definition
        .run_config
        .env
        .insert("PRIVATE_KEY".into(), "private-old-value".into());
    let bot = create_at(&path, definition.clone(), 1).unwrap();
    let project = |bot: &Bot| serde_json::to_value(settings_state(&state, bot).unwrap()).unwrap();
    assert_eq!(
        project(&bot),
        serde_json::json!({
            "hasLaunchSnapshot":false, "pendingSettings":[], "comparisonAvailable":true
        })
    );
    assert!(!Path::new(&definition.notes_folder).exists());
    let conn = connect(&path).unwrap();
    assert_eq!(
        conn.query_row("SELECT count(*) FROM bot_runtime", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    saved_launch(&path, root.path(), &bot.id, |_| {
        proposed_launch(&path, root.path(), &bot, "/first/ego")
    })
    .unwrap();
    let recipe = || {
        conn.query_row(
            "SELECT launch_json FROM bot_runtime WHERE bot_id=?1",
            [&bot.id],
            |row| row.get::<_, String>(0),
        )
        .unwrap()
    };
    let saved = recipe();
    assert_eq!(
        project(&get_at(&path, &bot.id).unwrap()),
        serde_json::json!({
            "hasLaunchSnapshot":true, "pendingSettings":[], "comparisonAvailable":true
        })
    );
    for field in [
        "workspaceRoot",
        "executable",
        "arguments",
        "environment",
        "model",
        "engagement",
    ] {
        let mut changed = definition.clone();
        {
            let mut config = state.config.write();
            config.ai_chat_workspace = first_root.to_string_lossy().into_owned();
            config.ego_executable = "/first/ego".into();
            match field {
                "workspaceRoot" => {
                    changed.working_folder = second_root.to_string_lossy().into_owned()
                }
                "executable" => config.ego_executable = "/second/ego".into(),
                "arguments" => changed.run_config.args.push("--private-argument".into()),
                "environment" => {
                    changed
                        .run_config
                        .env
                        .insert("PRIVATE_KEY".into(), "private-new-value".into());
                }
                "model" => changed.run_config.model = Some("model-b".into()),
                "engagement" => changed.boundary = "A different boundary".into(),
                _ => unreachable!(),
            }
        }
        let changed = update_at(&path, &bot.id, changed, 2).unwrap();
        assert_eq!(
            project(&changed),
            serde_json::json!({
                "hasLaunchSnapshot":true, "pendingSettings":[field], "comparisonAvailable":true
            }),
            "{field}"
        );
    }
    {
        let mut config = state.config.write();
        config.ai_chat_workspace = first_root.to_string_lossy().into_owned();
        config.ego_executable = "/first/ego".into();
    }
    // The leading ACP subcommand is normalized by the actual launch owner.
    let mut equivalent = definition.clone();
    equivalent.run_config.args.clear();
    let equivalent = update_at(&path, &bot.id, equivalent, 3).unwrap();
    assert_eq!(
        project(&equivalent),
        serde_json::json!({
            "hasLaunchSnapshot":true, "pendingSettings":[], "comparisonAvailable":true
        })
    );
    let missing_root = root.path().join("must-not-be-created");
    let mut unavailable = equivalent.clone();
    unavailable.definition.working_folder = missing_root.to_string_lossy().into_owned();
    assert_eq!(
        project(&unavailable),
        serde_json::json!({
            "hasLaunchSnapshot":true, "pendingSettings":[], "comparisonAvailable":false
        })
    );
    assert!(!missing_root.exists());
    assert_eq!(recipe(), saved);
    assert_eq!(
        get_at(&path, &bot.id)
            .unwrap()
            .definition
            .current_session_binding
            .as_deref(),
        Some("session-1")
    );
    assert_eq!(
        history_at(&path, &bot.id, Some(1)).unwrap().entries.len(),
        0
    );
    assert_eq!(state.acp.chat_snapshots(), []);
    state.config.write().ai_chat_workspace = first_root.to_string_lossy().into_owned();
    conn.execute(
        "UPDATE bot_runtime SET launch_json='malformed' WHERE bot_id=?1",
        [&bot.id],
    )
    .unwrap();
    assert_eq!(
        project(&equivalent),
        serde_json::json!({
            "hasLaunchSnapshot":true, "pendingSettings":[], "comparisonAvailable":false
        })
    );
    assert_eq!(recipe(), "malformed");
}
