use super::*;

// Catches: the bot launch passes a bare adapter command to the absolute-path-only ACP manager.
#[test]
fn bot_launch_resolves_bare_adapter_from_path() {
    const CHILD: &str = "TUIC_BOT_LAUNCH_PATH_FIXTURE";
    if let Some(directory) = std::env::var_os(CHILD) {
        let root = PathBuf::from(directory);
        let _guard = crate::config::set_config_dir_override(root.clone());
        let path = root.join("bots.sqlite3");
        let mut input = super::super::tests::input(BotType::Architect);
        input.harness = "claude".into();
        input.run_config.command = "claude-agent-acp".into();
        input.run_config.args.clear();
        input.current_session_binding = None;
        input.notes_folder = root.join("notes").to_string_lossy().into_owned();
        let bot = create_at(&path, input, 1).unwrap();
        let launch = proposed_launch(&path, &root, &bot, "ego").unwrap();
        assert_eq!(
            launch.executable,
            root.join(if cfg!(windows) {
                "claude-agent-acp.exe"
            } else {
                "claude-agent-acp"
            })
        );
        assert_eq!(launch.arguments, Vec::<String>::new());
        // A failed pre-fix launch already saved its bare command. Reopening must
        // resolve that retained recipe too, without replacing its other settings.
        let mut old = launch.clone();
        old.executable = "claude-agent-acp".into();
        saved_launch(&path, &root, &bot.id, |_| Ok(launch.clone())).unwrap();
        connect(&path)
            .unwrap()
            .execute(
                "UPDATE bot_runtime SET launch_json=?2 WHERE bot_id=?1",
                params![bot.id, serde_json::to_string(&old).unwrap()],
            )
            .unwrap();
        let (_, reopened) = saved_launch(&path, &root, &bot.id, |_| {
            panic!("must retain saved launch")
        })
        .unwrap();
        assert_eq!(reopened.executable, launch.executable);
        assert_eq!(
            acp_error(AcpClientError::invalid_input("Adapter refused the session")).to_string(),
            "Adapter refused the session"
        );
        let mut bot = bot;
        bot.definition.run_config.command = launch.executable.to_string_lossy().into_owned();
        assert_eq!(
            proposed_launch(&path, &root, &bot, "ego")
                .unwrap()
                .executable,
            launch.executable
        );
        bot.definition.harness = "ego".into();
        bot.definition.run_config.command = "ego".into();
        bot.definition.run_config.args = vec!["acp".into()];
        let ego = proposed_launch(&path, &root, &bot, "claude-agent-acp").unwrap();
        assert_eq!(ego.executable, launch.executable);
        assert_eq!(ego.arguments, Vec::<String>::new());
        let default_ego = proposed_launch(&path, &root, &bot, "").unwrap();
        assert_eq!(
            default_ego.executable,
            root.join(if cfg!(windows) { "ego.exe" } else { "ego" })
        );
        bot.definition.harness = "claude".into();
        bot.definition.run_config.command = "tuic-missing-acp-adapter-fixture".into();
        assert_eq!(
            proposed_launch(&path, &root, &bot, "ego")
                .err()
                .unwrap()
                .to_string(),
            "tuic-missing-acp-adapter-fixture was not found. Install claude-agent-acp (ACP v2 adapter) or enter its absolute executable path."
        );
        return;
    }
    let scratch = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let executable = std::env::current_exe().unwrap();
    // The test executable is a real executable file; no agent protocol is simulated.
    std::fs::copy(
        &executable,
        scratch.path().join(if cfg!(windows) {
            "claude-agent-acp.exe"
        } else {
            "claude-agent-acp"
        }),
    )
    .unwrap();
    std::fs::copy(
        &executable,
        scratch
            .path()
            .join(if cfg!(windows) { "ego.exe" } else { "ego" }),
    )
    .unwrap();
    let path = std::env::join_paths(std::iter::once(scratch.path().to_owned()).chain(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
    ))
    .unwrap();
    let output = tuic_ipc::process::background_command(executable)
        .args([
            "--exact",
            "bots::runtime::launch_tests::bot_launch_resolves_bare_adapter_from_path",
            "--nocapture",
        ])
        .env(CHILD, scratch.path())
        .env("PATH", path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

// Catches: the launch boundary ignores the saved bot folder and uses AI Chat's root.
#[test]
fn bot_working_folder_launch_uses_saved_folder() {
    let scratch = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(scratch.path().to_owned());
    let working = scratch.path().join("working");
    std::fs::create_dir(&working).unwrap();
    let path = scratch.path().join("tuic.sqlite3");
    let mut definition =
        serde_json::to_value(super::super::tests::input(BotType::Architect)).unwrap();
    definition["workingFolder"] = serde_json::json!(working);
    definition["notesFolder"] = serde_json::json!(scratch.path().join("notes"));
    let bot = create_at(&path, serde_json::from_value(definition).unwrap(), 1).unwrap();
    let launch = proposed_launch(&path, scratch.path(), &bot, "/absolute/ego").unwrap();
    assert_eq!(
        launch.root,
        tuic_ipc::paths::canonical_path(&working).unwrap()
    );
}

// Catches: new bots share a default folder, legacy records move, deletion removes files,
// failed creation retains a bot, or invalid explicit values are silently defaulted.
#[test]
fn bot_working_folder_defaults_and_refusals() {
    let scratch = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let mut definition =
        serde_json::to_value(super::super::tests::input(BotType::Architect)).unwrap();
    definition.as_object_mut().unwrap().remove("workingFolder");
    let defaulted: BotInput = serde_json::from_value(definition).unwrap();
    assert_eq!(defaulted.working_folder, "");
    let path = scratch.path().join("tuic.sqlite3");
    let first = create_at(&path, defaulted.clone(), 1).unwrap();
    let expected = scratch.path().join("bot-workspaces").join(&first.id);
    assert_eq!(Path::new(&first.definition.working_folder), expected);
    assert!(expected.is_dir());
    assert_eq!(
        get_at(&path, &first.id).unwrap().definition.working_folder,
        first.definition.working_folder
    );
    let mut second_input = defaulted.clone();
    second_input.bot_type = BotType::Orchestrator;
    second_input.repository_scope = RepositoryScope::AllRegisteredReadWrite;
    let second = create_at(&path, second_input, 2).unwrap();
    assert_eq!(
        Path::new(&second.definition.working_folder),
        scratch.path().join("bot-workspaces").join(&second.id)
    );
    assert_ne!(
        first.definition.working_folder,
        second.definition.working_folder
    );
    assert!(Path::new(&second.definition.working_folder).is_dir());
    // Legacy persisted records with no field keep the prior home default.
    super::super::connect(&path).unwrap().execute(
        "UPDATE bots SET document_json=json_remove(document_json,'$.workingFolder') WHERE id=?1", [&second.id]
    ).unwrap();
    assert_eq!(
        get_at(&path, &second.id).unwrap().definition.working_folder,
        crate::fs::get_home_directory().unwrap()
    );
    let user_file = expected.join("keep.txt");
    std::fs::write(&user_file, "Keep this file").unwrap();
    delete_at(&path, &first.id, 3).unwrap();
    assert_eq!(
        std::fs::read_to_string(user_file).unwrap(),
        "Keep this file"
    );

    let blocked = scratch.path().join("blocked");
    std::fs::create_dir(&blocked).unwrap();
    std::fs::write(blocked.join("bot-workspaces"), "not a folder").unwrap();
    let blocked_db = blocked.join("tuic.sqlite3");
    assert!(matches!(
        create_at(&blocked_db, defaulted.clone(), 1),
        Err(BotError::Store { .. })
    ));
    assert_eq!(list_at(&blocked_db, false).unwrap().len(), 0);
    let file = scratch.path().join("file");
    std::fs::write(&file, "not a folder").unwrap();
    for folder in [
        "relative".into(),
        scratch
            .path()
            .join("missing")
            .to_string_lossy()
            .into_owned(),
        file.to_string_lossy().into_owned(),
    ] {
        let mut input = defaulted.clone();
        input.working_folder = folder.clone();
        assert_eq!(
            create_at(&scratch.path().join("invalid.sqlite3"), input, 1)
                .err()
                .unwrap()
                .to_string(),
            format!("Working folder must be an existing absolute folder: {folder}")
        );
    }
    let path = scratch.path().join("tuic.sqlite3");
    let working = scratch.path().join("working");
    std::fs::create_dir(&working).unwrap();
    let mut definition = defaulted;
    definition.working_folder = working.to_string_lossy().into_owned();
    let bot = create_at(&path, definition.clone(), 1).unwrap();
    std::fs::remove_dir(&working).unwrap();
    for paused in [false, true] {
        definition.triggers_paused = paused;
        let updated = update_at(&path, &bot.id, definition.clone(), 2).unwrap();
        assert_eq!(updated.definition.triggers_paused, paused);
        assert_eq!(updated.definition.working_folder, definition.working_folder);
        assert_eq!(
            launch_folders(&updated).unwrap_err().to_string(),
            format!(
                "Working folder must be an existing absolute folder: {}",
                working.display()
            )
        );
    }
    let mut blank = definition.clone();
    blank.working_folder.clear();
    assert_eq!(
        update_at(&path, &bot.id, blank, 3)
            .err()
            .unwrap()
            .to_string(),
        "Working folder must be an existing absolute folder: "
    );
    let missing = scratch.path().join("other-missing");
    definition.working_folder = missing.to_string_lossy().into_owned();
    assert_eq!(
        update_at(&path, &bot.id, definition, 3)
            .err()
            .unwrap()
            .to_string(),
        format!(
            "Working folder must be an existing absolute folder: {}",
            missing.display()
        )
    );
}

// Catches: registered projects become authority roots, external notes lose supported
// access, or a program without AdditionalDirectories receives an unsupported root.
#[test]
fn bot_working_folder_only_adds_external_notes() {
    let scratch = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(scratch.path().to_owned());
    let working = scratch.path().join("working");
    std::fs::create_dir(&working).unwrap();
    let working = tuic_ipc::paths::canonical_path(&working).unwrap();
    let path = scratch.path().join("tuic.sqlite3");
    let registered = scratch.path().join("registered-project");
    std::fs::create_dir(&registered).unwrap();
    crate::config::replace_repositories_for_test(serde_json::json!({"repos":{
        registered.to_string_lossy(): {"displayName":"Not an authority root"}
    }}))
    .unwrap();
    let mut input = super::super::tests::input(BotType::Architect);
    input.working_folder = working.to_string_lossy().into_owned();
    let mut bot = create_at(&path, input, 1).unwrap();
    let external = scratch.path().join("external-notes");
    for (notes, expected) in [
        (working.clone(), vec![]),
        (working.join("new-notes"), vec![]),
        (working.join("new-notes/../inside"), vec![]),
        (external.clone(), vec![external]),
    ] {
        bot.definition.notes_folder = notes.to_string_lossy().into_owned();
        let launch = proposed_launch(&path, scratch.path(), &bot, "/absolute/ego").unwrap();
        assert_eq!(launch.root, working);
        assert_eq!(launch.additional_directories, expected);
        let ego = launch.agent_definition();
        let expected_args = if expected.is_empty() {
            vec![]
        } else {
            vec!["--allow-dir".to_owned(), format!("{}:rw", notes.display())]
        };
        assert_eq!(ego.args, expected_args);
        assert_eq!(
            launch.session_authority(true).additional_directories,
            Vec::<PathBuf>::new()
        );
        assert!(!notes.exists() || notes == working);
        for agent in [
            crate::acp_chat::ChatAgent::Claude,
            crate::acp_chat::ChatAgent::Codex,
            crate::acp_chat::ChatAgent::Agy,
            crate::acp_chat::ChatAgent::Grok,
        ] {
            let mut adapter = launch.clone();
            adapter.agent = agent;
            assert_eq!(adapter.agent_definition().args, Vec::<String>::new());
            assert_eq!(
                adapter.session_authority(true).additional_directories,
                expected
            );
            assert_eq!(
                adapter.session_authority(false).additional_directories,
                Vec::<PathBuf>::new()
            );
        }
    }
    #[cfg(unix)]
    {
        let external = scratch.path().join("external");
        std::fs::create_dir(&external).unwrap();
        std::os::unix::fs::symlink(&external, working.join("linked")).unwrap();
        bot.definition.notes_folder = working
            .join("linked/new-notes")
            .to_string_lossy()
            .into_owned();
        let launch = proposed_launch(&path, scratch.path(), &bot, "/absolute/ego").unwrap();
        assert_eq!(
            launch.additional_directories,
            vec![external.join("new-notes")]
        );
    }
}

// Catches: a retained pre-setting root overrides the saved bot folder on reconnect.
#[test]
fn bot_working_folder_saved_launch_rechecks_authority() {
    let scratch = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(scratch.path().to_owned());
    let path = scratch.path().join("tuic.sqlite3");
    let working = scratch.path().join("working");
    let notes = scratch.path().join("notes");
    std::fs::create_dir(&working).unwrap();
    let mut input = super::super::tests::input(BotType::Architect);
    input.working_folder = working.to_string_lossy().into_owned();
    input.notes_folder = notes.to_string_lossy().into_owned();
    let bot = create_at(&path, input, 1).unwrap();
    assert!(!notes.exists());
    let (_, launch) = saved_launch(&path, scratch.path(), &bot.id, |_| {
        proposed_launch(&path, scratch.path(), &bot, "/absolute/ego")
    })
    .unwrap();
    assert!(notes.is_dir());
    let notes = tuic_ipc::paths::canonical_path(&notes).unwrap();
    assert_eq!(
        launch.agent_definition().args,
        vec!["--allow-dir".to_owned(), format!("{}:rw", notes.display())]
    );
    assert_eq!(
        launch.session_authority(true).additional_directories,
        Vec::<PathBuf>::new()
    );
    // Reconnect recreates a removed notes folder before opening the session.
    std::fs::remove_dir(&notes).unwrap();
    let mut retained = serde_json::to_value(&launch).unwrap();
    retained["root"] = serde_json::json!(scratch.path());
    retained["additional_directories"] = serde_json::json!([scratch.path().join("unrelated")]);
    connect(&path)
        .unwrap()
        .execute(
            "UPDATE bot_runtime SET launch_json=?2 WHERE bot_id=?1",
            params![&bot.id, retained.to_string()],
        )
        .unwrap();
    let (_, resumed) = saved_launch(&path, scratch.path(), &bot.id, |_| {
        panic!("retained recipe remains available")
    })
    .unwrap();
    assert_eq!(
        resumed.root,
        tuic_ipc::paths::canonical_path(&working).unwrap()
    );
    assert_eq!(resumed.additional_directories, vec![notes.clone()]);
    assert!(notes.is_dir());
    std::fs::remove_dir(&notes).unwrap();
    std::fs::write(&notes, "not a folder").unwrap();
    assert!(
        saved_launch(&path, scratch.path(), &bot.id, |_| panic!(
            "retained recipe remains available"
        ))
        .is_err()
    );
    std::fs::remove_file(&notes).unwrap();
    connect(&path).unwrap().execute("UPDATE bots SET document_json=json_remove(document_json,'$.workingFolder') WHERE id=?1", [&bot.id]).unwrap();
    let (_, defaulted) = saved_launch(&path, scratch.path(), &bot.id, |_| {
        panic!("missing setting uses home, not a new recipe")
    })
    .unwrap();
    assert_eq!(
        defaulted.root,
        tuic_ipc::paths::canonical_path(crate::fs::get_home_directory().unwrap()).unwrap()
    );
}

// Contract: the first start after an update from 2.1.6 keeps the conversation and the folder.
// There every bot ran in the AI Chat workspace, or in the home folder when that setting was
// empty. Catches: a bots file of that version that no longer opens, a bot that gets the home
// folder instead of its narrower workspace, an update that replaces a folder that the bot
// record already has, and a session that is resumed in a folder that is not its own.
#[test]
fn bot_of_2_1_6_resumes_only_in_the_folder_of_its_session() {
    let scratch = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let workspace = tuic_ipc::paths::canonical_path(scratch.path()).unwrap();
    let home = tuic_ipc::paths::canonical_path(crate::fs::get_home_directory().unwrap()).unwrap();
    let executable = std::env::current_exe().unwrap();
    // The folder of the last start, the folder in the record, the folder of the next start.
    for (name, folder, saved, expected, rotated_from) in [
        ("workspace", &workspace, None, &workspace, None),
        ("home", &home, None, &home, None),
        ("later-build", &workspace, Some(&home), &home, Some("ego-1")),
    ] {
        let path = scratch.path().join(name).join(crate::db::TUIC_DB);
        let conn = crate::db::open(&path).unwrap();
        // 2.1.6 has the first 16 migrations.
        for sql in crate::db::TUIC_SCHEMA.migrations[..16]
            .iter()
            .copied()
            .flatten()
        {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 16).unwrap();
        // The fields that the structs of tag v2.1.6 write.
        let mut document = serde_json::json!({
            "id":"bot-1","name":"architect","botType":"architect","harness":"ego",
            "runConfig":{"name":"architect","command":"ego","args":["acp"],"env":{},"is_default":false},
            "repositoryScope":"all_registered_read","notesFolder":scratch.path().join("notes"),
            "boundary":"","triggersPaused":false,"contractVersion":"sha256:old",
            "currentSessionBinding":"ego-1","previousBindings":[],"coordinationRepositories":[],
            "createdMs":1,"updatedMs":1,"deletedMs":null
        });
        if let Some(saved) = saved {
            document["workingFolder"] = serde_json::json!(saved);
        }
        let launch = serde_json::json!({
            "root":folder,"executable":executable,"arguments":[],
            "engagement":{"binding":{"botId":"bot-1","botType":"architect","version":"sha256:old","worker":false},"text":"old"},
            "model":null,"environment":{}
        });
        conn.execute(
            "INSERT INTO bots(id,bot_type,deleted_ms,document_json) VALUES('bot-1','architect',NULL,?1)",
            [document.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO bot_runtime(bot_id,launch_json) VALUES('bot-1',?1)",
            [launch.to_string()],
        )
        .unwrap();
        drop(conn);

        // The second start follows one that failed before a new session opened.
        for _ in 0..2 {
            let (bot, launch) = saved_launch(&path, scratch.path(), "bot-1", |_| {
                panic!("the saved launch must be kept")
            })
            .unwrap();
            assert_eq!(launch.root, *expected, "{name}");
            assert_eq!(
                launch.replaced.map(|(_, session)| session).as_deref(),
                rotated_from,
                "{name}"
            );
            assert_eq!(
                bot.definition.current_session_binding.as_deref(),
                Some("ego-1")
            );
        }
    }
}

/// N2 launch/refusal projection: a missing adapter must not be a warning-only failure.
#[tokio::test]
async fn blocked_child_reporting_bot_resume_failure_is_visible_once() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    state.config.write().ai_chat_workspace = root.path().to_string_lossy().into_owned();
    let path = crate::db::path(crate::db::TUIC_DB);
    let mut definition = super::super::tests::input(BotType::Orchestrator);
    definition.harness = "claude".into();
    definition.run_config.command = "tuic-missing-acp-adapter-fixture".into();
    definition.run_config.args.clear();
    definition.current_session_binding = None;
    let bot = create_at(&path, definition, 1).unwrap();
    for _ in 0..2 {
        assert!(BotRuntime::ensure(&state, bot.id.clone()).await.is_err());
    }
    let reason = "Claude did not start: tuic-missing-acp-adapter-fixture is not installed. Install it, or enter its full path in the bot settings.";
    assert_eq!(
        refusals_at(&path).unwrap(),
        vec![(bot.id.clone(), bot.definition.name, reason.into())]
    );
    let count: i64 = connect(&path).unwrap().query_row(
        "SELECT COUNT(*) FROM bot_history WHERE bot_id=?1 AND json_extract(entry_json,'$.kind')='needsYou'",
        [&bot.id], |row| row.get(0)).unwrap();
    assert_eq!(count, 1);
}

/// N2 launch/refusal projection. Catches: a paused bot whose adapter does not exist
/// is shown as merely paused, or keeps the notice after an installed one is saved.
#[tokio::test]
async fn saved_bot_reports_a_missing_executable_until_an_installed_one_is_saved() {
    use axum::{Json, extract::Path as UrlPath, extract::State};
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().to_owned());
    let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
        root.path(),
    ));
    let path = crate::db::path(crate::db::TUIC_DB);
    let missing = root.path().join("claude-agent-acp");
    let mut definition = super::super::tests::input(BotType::Orchestrator);
    definition.harness = "claude".into();
    definition.run_config.command = missing.to_string_lossy().into_owned();
    definition.run_config.args.clear();
    definition.current_session_binding = None;
    let created = http_create(State(state.clone()), Json(definition.clone())).await;
    assert_eq!(created.status(), 200);
    let id = list_at(&path, false).unwrap()[0].id.clone();
    let shown = || {
        let bots = list_at(&path, false).unwrap();
        let row = super::super::sidebar::rows_at(&path, &[], &bots, vec![])
            .unwrap()
            .remove(0);
        (row.status, row.detail)
    };
    let reason = format!("Claude did not start: {} was not found.", missing.display());
    assert_eq!(shown(), ("error", Some(reason.clone())));

    // Another missing command replaces the notice.
    definition.run_config.command = "tuic-missing-acp-adapter-fixture".into();
    let save = |definition: BotInput| {
        http_update(State(state.clone()), UrlPath(id.clone()), Json(definition))
    };
    assert_eq!(save(definition.clone()).await.status(), 200);
    assert_eq!(
        shown(),
        ("error", Some("Claude did not start: tuic-missing-acp-adapter-fixture is not installed. Install it, or enter its full path in the bot settings.".into()))
    );

    // The test executable is a real installed file; the check must not run it.
    definition.run_config.command = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(save(definition.clone()).await.status(), 200);
    assert_eq!(shown(), ("paused", None));

    // Installing the adapter at the saved path and saving again also clears it.
    definition.run_config.command = missing.to_string_lossy().into_owned();
    assert_eq!(save(definition.clone()).await.status(), 200);
    assert_eq!(shown(), ("error", Some(reason)));
    std::fs::copy(std::env::current_exe().unwrap(), &missing).unwrap();
    assert_eq!(save(definition.clone()).await.status(), 200);
    assert_eq!(shown(), ("paused", None));

    // Resume must not present a bot whose adapter is missing as idle.
    std::fs::remove_file(&missing).unwrap();
    BotRuntime::pause(&state, id.clone(), false).await.unwrap();
    assert_eq!(shown().0, "error");

    // `ego` follows AI Chat settings: a corrected path clears the notice for the old path.
    definition.harness = "ego".into();
    definition.run_config.command = "ego".into();
    state.config.write().ego_executable = root.path().join("ego").to_string_lossy().into_owned();
    assert_eq!(save(definition.clone()).await.status(), 200);
    assert_eq!(shown().0, "error");
    state.config.write().ego_executable = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(save(definition).await.status(), 200);
    assert_eq!(shown(), ("paused", None));
}

// N2 persistence/startup projection: old turns must not flood attention or wake the bot.
#[test]
fn restart_attention_projects_latest_turn_once_without_resuming_work() {
    use crate::agent_health::{ManagedSessionState, Obligation, Owed, interrupted_workers};
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = crate::state::tests_support::make_test_app_state_in(root.path());
    let path = crate::db::path(crate::db::TUIC_DB);
    let mut definition = super::super::tests::input(BotType::Orchestrator);
    definition.triggers_paused = false;
    let bot = create_at(&path, definition.clone(), 1).unwrap();
    let rows = || super::super::history::interruptions_at(&path).unwrap();
    let notices = || {
        rows()
            .into_iter()
            .map(|(key, id, name, reason, _)| (key, id, name, reason))
            .collect::<Vec<_>>()
    };
    interrupted_at(&path, &bot.id, "TUIC", &[], 2).unwrap();
    assert_eq!(notices(), vec![]);

    let old = (AcpConnectionId::new(), AcpTurnId::new());
    let latest = (AcpConnectionId::new(), AcpTurnId::new());
    let mut sequence = 0;
    let mut record = |(connection_id, turn_id), event| {
        sequence += 1;
        record_at(
            &path,
            &bot.id,
            "session-1",
            AcpEventEnvelope {
                connection_id,
                generation: 1,
                sequence,
                session_id: Some("session-1".into()),
                turn_id: Some(turn_id),
                event,
            },
            sequence as i64,
        )
        .unwrap();
    };
    for (turn, text) in [(old, "Old request"), (latest, "Deliver the release")] {
        record(turn, AcpClientEvent::PromptSent { text: text.into() });
        record(turn, AcpClientEvent::TurnStarted);
    }
    // A1 quit capture: busy workers had no frontend saved-terminal records.
    for (peer, name) in [("busy-a", "tally-sum"), ("busy-b", "tally-count")] {
        state
            .child_obligations
            .insert(peer.into(), Obligation::open("spawn"));
        state
            .session_maps
            .session_parent
            .insert(peer.into(), bot.id.clone());
        state.peer_agents.insert(
            peer.into(),
            crate::state::PeerAgent {
                tuic_session: peer.into(),
                mcp_session_id: String::new(),
                name: name.into(),
                project: None,
                registered_at: 1,
            },
        );
    }
    definition.triggers_paused = true;
    update_at(&path, &bot.id, definition.clone(), 8).unwrap();
    crate::background_mode::close_sessions_for_quit(&state);
    assert_eq!(notices(), vec![]);
    definition.triggers_paused = false;
    update_at(&path, &bot.id, definition.clone(), 10).unwrap();
    crate::background_mode::close_sessions_for_quit(&state);
    let reason = "Interrupted request: Deliver the release. Work was interrupted when TUIC stopped; result unknown. Worker tally-sum: not running when TUIC started, result unknown. Worker tally-count: not running when TUIC started, result unknown. No work has been resumed.";
    assert_eq!(
        notices(),
        vec![(
            format!("bot:{}:interrupted:5", bot.id),
            bot.id.clone(),
            "orchestrator".into(),
            reason.into()
        )]
    );
    let restarted = crate::state::tests_support::make_test_app_state_in(root.path());
    assert_eq!(interrupted_workers(&restarted, &bot.id), vec![]);
    interrupted_at(&path, &bot.id, "TUIC", &[], 12).unwrap();
    assert_eq!(notices().len(), 1);
    assert_eq!(admit_at(&path, &bot.id, 13).unwrap().id, bot.id);
    mark_read_at(&path, &bot.id, 5).unwrap();
    interrupted_at(&path, &bot.id, "TUIC", &[], 14).unwrap();
    assert_eq!(notices(), vec![]);

    let state = restarted;
    // Ending the bot's turn does not close its workers' retained obligations.
    let end = || AcpClientEvent::TurnSettled {
        stop_reason: serde_json::from_value(serde_json::json!({"stopReason":"end_turn"})).unwrap(),
        usage: None,
    };
    record(latest, end());
    crate::background_mode::close_sessions_for_quit(&state);
    assert_eq!(notices(), vec![]);
    let mut saved = Vec::new();
    for (peer, name, status, unknown) in [
        ("worker-b", "Beta", Owed::Blocked, false),
        ("worker-a", "Alpha", Owed::Open, false),
        ("worker-reported", "Reported", Owed::Reported, false),
        ("worker-settled", "Settled", Owed::Settled, false),
        ("worker-legacy", "Legacy", Owed::Open, true),
    ] {
        saved.push(serde_json::json!({
            "name": name, "tuicSession": peer, "agentType": "ego", "parentTuicSession": bot.id,
            "managedSessionState": ManagedSessionState {
                child_obligation: Some(Obligation {
                    status, unknown, ..Obligation::open("retained-request")
                }),
                ..Default::default()
            }
        }));
    }
    crate::config::replace_repositories_for_test(serde_json::json!({
        "repos": {"/fixture": {"workspaces": {"main": {"savedTerminals": saved}}}}
    }))
    .unwrap();
    crate::config::restore_saved_orchestrators(&state);
    let mut workers = interrupted_workers(&state, &bot.id);
    assert_eq!(
        workers,
        vec![
            (r#"["worker-a","retained-request"]"#.into(), "Alpha".into()),
            (r#"["worker-b","retained-request"]"#.into(), "Beta".into())
        ]
    );
    interrupted_at(&path, &bot.id, "TUIC", &workers, 16).unwrap();
    let reason = "Worker Alpha: not running when TUIC started, result unknown. Worker Beta: not running when TUIC started, result unknown. No work has been resumed.";
    assert_eq!(
        notices(),
        vec![(
            format!("bot:{}:interrupted:7", bot.id),
            bot.id.clone(),
            "orchestrator".into(),
            reason.into()
        )]
    );
    workers.reverse();
    interrupted_at(&path, &bot.id, "TUIC", &workers, 17).unwrap();
    assert_eq!(notices().len(), 1);
    // Catches: a notice without its saved time, which clients then show as new.
    assert_eq!(rows()[0].4, 16);
    mark_read_at(&path, &bot.id, 7).unwrap();
    interrupted_at(&path, &bot.id, "TUIC", &workers, 18).unwrap();
    assert_eq!(notices(), vec![]);

    // A receipt for an explicit cancellation is not an interrupted delivery.
    let stopped = (AcpConnectionId::new(), AcpTurnId::new());
    record(
        stopped,
        AcpClientEvent::PromptSent {
            text: "Stopped request".into(),
        },
    );
    record(stopped, AcpClientEvent::TurnStarted);
    record(
        stopped,
        AcpClientEvent::TurnSettled {
            stop_reason: serde_json::from_value(serde_json::json!({"stopReason":"cancelled"}))
                .unwrap(),
            usage: None,
        },
    );
    crate::background_mode::close_sessions_for_quit(&state);
    assert_eq!(notices(), vec![]);
    record(
        (AcpConnectionId::new(), AcpTurnId::new()),
        AcpClientEvent::TurnStarted,
    );
    delete_at(&path, &bot.id, 20).unwrap();
    crate::background_mode::close_sessions_for_quit(&state);
    assert_eq!(notices(), vec![]);
    let history = history_at(&path, &bot.id, Some(1)).unwrap();
    assert_eq!(
        history
            .entries
            .iter()
            .filter(|entry| matches!(entry.content, HistoryContent::NeedsYou { .. }))
            .count(),
        2
    );
}

// Contract: a message sent during the work belongs to the unfinished turn. Catches: a later
// request without a mark at the end of the carried text, which the next program runs again;
// a missing command-survival warning in the notice or carry; and a false warning for no
// command or a command with an exit, including a later patch that omits its exit status.
#[test]
fn every_request_of_an_interrupted_turn_is_named_once() {
    for command in ["none", "running", "finished", "finished_then_output"] {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let path = crate::db::path(crate::db::TUIC_DB);
        let mut definition = super::super::tests::input(BotType::Orchestrator);
        definition.triggers_paused = false;
        let bot = create_at(&path, definition, 1).unwrap();
        let sent = |text: &str| AcpClientEvent::PromptSent { text: text.into() };
        let (connection_id, turn_id) = (AcpConnectionId::new(), AcpTurnId::new());
        let events = [
            sent("Delete the old tags"),
            AcpClientEvent::TurnStarted,
            sent("Delete the old branches"),
            // A retry of the first submission.
            sent("Delete the old tags"),
        ];
        for (sequence, event) in (1..).zip(events) {
            let event = AcpEventEnvelope {
                connection_id,
                generation: 1,
                sequence,
                session_id: Some("session-1".into()),
                turn_id: Some(turn_id),
                event,
            };
            record_at(&path, &bot.id, "session-1", event, 2).unwrap();
        }
        if command != "none" {
            let mut updates = vec![serde_json::json!({
                "sessionUpdate":"terminal_update", "terminalId":"command-1", "command":"sleep 60"
            })];
            if command != "running" {
                updates.push(serde_json::json!({
                "sessionUpdate":"terminal_update", "terminalId":"command-1", "exitStatus":{"exitCode":0}
            }));
            }
            if command == "finished_then_output" {
                updates.push(serde_json::json!({
                "sessionUpdate":"terminal_update", "terminalId":"command-1", "command":"sleep 60"
            }));
            }
            for (sequence, update) in (5..).zip(updates) {
                record_at(
                    &path,
                    &bot.id,
                    "session-1",
                    AcpEventEnvelope {
                        connection_id,
                        generation: 1,
                        sequence,
                        session_id: Some("session-1".into()),
                        turn_id: Some(turn_id),
                        event: AcpClientEvent::SessionUpdate {
                            update: Box::new(serde_json::from_value(update).unwrap()),
                        },
                    },
                    2,
                )
                .unwrap();
            }
        }
        let warning = if command == "running" {
            " A command it started may still be running."
        } else {
            ""
        };
        assert_eq!(
            super::super::history::unfinished_work_at(&path, &bot.id, true, &[])
                .unwrap()
                .unwrap(),
            format!(
                "The last request did not finish: Delete the old tags; Delete the old branches\nPart of its work may already be done. Do not start, repeat or continue it. Tell the user that it did not finish, and wait for the user's answer.{warning}"
            )
        );
        interrupted_at(&path, &bot.id, "TUIC", &[], 3).unwrap();
        let notices = super::super::history::interruptions_at(&path).unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(
            notices[0].3,
            format!(
                "Interrupted request: Delete the old tags; Delete the old branches. Work was interrupted when TUIC stopped; result unknown. No work has been resumed.{warning}"
            )
        );
    }
}

// Contract: a message sent while the bot takes in the carried memory, and taken in after that
// turn, is the request of the next turn. The order is the one that ego sent. Catches: a
// finished request reported as unfinished in place of the command that still runs, and a cut
// request that no notice names.
#[test]
fn a_message_taken_in_after_the_turn_belongs_to_the_next_turn() {
    let unfinished = "The last turn did not finish: sleep 583\nPart of its work may already be done. Do not start, repeat or continue it. Tell the user that it did not finish, and wait for the user's answer. A command it started may still be running.";
    let running = "Background work of the previous session may still run: sleep 583\nCheck its effect before you start that work again.";
    // The agent can also take the message in before it reports the next turn.
    for early in [false, true] {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let path = crate::db::path(crate::db::TUIC_DB);
        let mut definition = super::super::tests::input(BotType::Orchestrator);
        definition.triggers_paused = false;
        let bot = create_at(&path, definition, 1).unwrap();
        let connection_id = AcpConnectionId::new();
        let (memory, next) = (AcpTurnId::new(), AcpTurnId::new());
        let mut sequence = 0;
        let mut record = |turn_id, event| {
            sequence += 1;
            let event = AcpEventEnvelope {
                connection_id,
                generation: 1,
                sequence,
                session_id: Some("session-1".into()),
                turn_id: Some(turn_id),
                event,
            };
            record_at(&path, &bot.id, "session-1", event, 2).unwrap();
        };
        let sent = |text: &str| AcpClientEvent::PromptSent { text: text.into() };
        let update = |update: serde_json::Value| AcpClientEvent::SessionUpdate {
            update: Box::new(serde_json::from_value(update).unwrap()),
        };
        let background = serde_json::json!([{"type":"terminal","terminalId":"command-1"}]);
        let idle = || {
            update(serde_json::json!({
                "sessionUpdate":"state_update","state":"idle","stopReason":"end_turn",
                "background":background
            }))
        };
        let end = || AcpClientEvent::TurnSettled {
            stop_reason: serde_json::from_value(serde_json::json!({"stopReason":"end_turn"}))
                .unwrap(),
            usage: None,
        };
        let taken = || {
            update(serde_json::json!({
                "sessionUpdate":"user_message","messageId":"message-2",
                "content":[{"type":"text","text":"Remember the word"}]
            }))
        };

        record(
            memory,
            sent("Session rotation. Carried conversation context, not a new task:\nUser: Wait"),
        );
        record(memory, AcpClientEvent::TurnStarted);
        record(memory, sent("Remember the word"));
        record(
            memory,
            update(serde_json::json!({
                "sessionUpdate":"terminal_update","terminalId":"command-1","command":"sleep 583"
            })),
        );
        record(memory, idle());
        record(memory, end());
        if early {
            record(memory, taken());
        }
        record(next, AcpClientEvent::TurnStarted);
        if !early {
            record(next, taken());
        }
        // TUIC quits here in one run: the notice names the message.
        interrupted_at(&path, &bot.id, "TUIC", &[], 3).unwrap();
        assert_eq!(
            super::super::history::interruptions_at(&path).unwrap()[0].3,
            "Interrupted request: Remember the word. Work was interrupted when TUIC stopped; result unknown. No work has been resumed."
        );
        record(next, idle());
        record(next, end());
        for (attended, notice) in [(true, unfinished), (false, running)] {
            assert_eq!(
                super::super::history::unfinished_work_at(&path, &bot.id, attended, &[])
                    .unwrap()
                    .as_deref(),
                Some(notice)
            );
        }
    }
}

// Contract: TUIC can stop after the switch to a new session and before it sends the refused
// messages there. Catches: a task that disappears without a notice, a notice for a message
// that was sent, and the same notice at every start.
#[test]
fn a_refused_message_that_was_not_sent_again_is_named_once() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let path = crate::db::path(crate::db::TUIC_DB);
    let mut definition = super::super::tests::input(BotType::Orchestrator);
    definition.triggers_paused = false;
    let bot = create_at(&path, definition, 1).unwrap();
    let refused = |text: &str| super::super::refused::RefusedMessage {
        text: text.into(),
        idempotency_key: format!("key of {text}"),
    };
    let carried = super::super::history::Carried {
        text: "The user wrote notes.".into(),
        refused: vec![refused("Write the notes"), refused("Check the links")],
        ..Default::default()
    };
    super::super::history::rotate_at(&path, &bot.id, "session-1", "session-2", &carried, 2)
        .unwrap();
    let event = AcpEventEnvelope {
        connection_id: AcpConnectionId::new(),
        generation: 1,
        sequence: 1,
        session_id: Some("session-2".into()),
        turn_id: Some(AcpTurnId::new()),
        event: AcpClientEvent::PromptSent {
            text: "Write the notes".into(),
        },
    };
    record_at(&path, &bot.id, "session-2", event, 3).unwrap();
    for _ in 0..2 {
        interrupted_at(&path, &bot.id, "TUIC", &[], 4).unwrap();
        let rows = super::super::history::interruptions_at(&path).unwrap();
        let notices: Vec<_> = rows.into_iter().map(|row| row.3).collect();
        assert_eq!(
            notices,
            [
                "Interrupted request: Check the links. Work was interrupted when TUIC stopped; result unknown. No work has been resumed."
            ]
        );
    }
}

// Contract: two refused messages in one turn are not sent again, and one notice names them.
// Catches: a message sent with the key of the other one, and messages of two clients that
// become context without a word.
#[tokio::test]
async fn two_refused_messages_of_one_turn_are_named_in_one_notice() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let path = crate::db::path(crate::db::TUIC_DB);
    let mut definition = super::super::tests::input(BotType::Orchestrator);
    definition.triggers_paused = false;
    let bot = create_at(&path, definition, 1).unwrap();
    let (connection_id, turn_id) = (AcpConnectionId::new(), AcpTurnId::new());
    let sent = |text: &str| AcpClientEvent::PromptSent { text: text.into() };
    let events = [
        sent("Write the notes"),
        AcpClientEvent::TurnStarted,
        sent("Check the links"),
        // The answers come in the other order.
        AcpClientEvent::PromptRefused {
            idempotency_key: Some("key-2".into()),
            message: "unknown".into(),
            code: Some(1012),
            data: Some(serde_json::json!({"kind":"effect_uncertain"})),
        },
        AcpClientEvent::TurnFailed {
            idempotency_key: Some("key-1".into()),
            message: "unknown".into(),
            state: AcpAttachmentState::Idle,
            code: Some(1012),
            data: Some(serde_json::json!({"kind":"effect_uncertain"})),
        },
    ];
    for (sequence, event) in (1..).zip(events) {
        let event = AcpEventEnvelope {
            connection_id,
            generation: 1,
            sequence,
            session_id: Some("session-1".into()),
            turn_id: Some(turn_id),
            event,
        };
        record_at(&path, &bot.id, "session-1", event, 2).unwrap();
    }
    let carried = carried_memory(&bot.id, true).await.unwrap();
    assert_eq!(carried.refused, []);
    super::super::history::rotate_at(&path, &bot.id, "session-1", "session-2", &carried, 3)
        .unwrap();
    let rows = super::super::history::interruptions_at(&path).unwrap();
    let notices: Vec<_> = rows.into_iter().map(|row| row.3).collect();
    assert_eq!(
        notices,
        [
            "Interrupted request: Write the notes; Check the links. Work was interrupted when ego stopped; result unknown. No work has been resumed."
        ]
    );

    // A single keyed refusal can be transferred, but creating a session and merely
    // attempting the send do not prove that the new session accepted the message.
    let mut definition = super::super::tests::input(BotType::Architect);
    definition.name = "Forwarded request".into();
    definition.triggers_paused = false;
    let forwarded = create_at(&path, definition, 4).unwrap();
    let connection_id = AcpConnectionId::new();
    let old_turn = AcpTurnId::new();
    let new_turn = AcpTurnId::new();
    let refusal = |key: &str, message: &str| AcpClientEvent::PromptRefused {
        idempotency_key: Some(key.into()),
        message: message.into(),
        code: Some(1012),
        data: Some(serde_json::json!({"kind":"effect_uncertain"})),
    };
    let mut sequence = 0;
    let mut record = |session: &str, turn, event| {
        sequence += 1;
        record_at(
            &path,
            &forwarded.id,
            session,
            AcpEventEnvelope {
                connection_id,
                generation: 1,
                sequence,
                session_id: Some(session.into()),
                turn_id: Some(turn),
                event,
            },
            5,
        )
        .unwrap();
    };
    let errors = || {
        super::super::history::history_at(&path, &forwarded.id, Some(1))
            .unwrap()
            .sections
            .into_iter()
            .flat_map(|section| section.items)
            .filter_map(|item| match item {
                super::super::history::HistoryItem::Event {
                    frame: crate::acp::AcpStreamFrame::Event(event),
                } => match event.event {
                    AcpClientEvent::PromptRefused { message, .. }
                    | AcpClientEvent::TurnFailed { message, .. } => Some(message),
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    record("session-1", old_turn, sent("Write the notes"));
    record(
        "session-1",
        old_turn,
        refusal("forwarded-key", "raw old session/close run-1"),
    );
    let carried = carried_memory(&forwarded.id, true).await.unwrap();
    assert_eq!(
        carried.refused,
        [super::super::refused::RefusedMessage {
            text: "Write the notes".into(),
            idempotency_key: "forwarded-key".into(),
        }]
    );
    super::super::history::rotate_at(&path, &forwarded.id, "session-1", "session-2", &carried, 6)
        .unwrap();
    assert_eq!(errors(), ["raw old session/close run-1"]);
    record("session-2", new_turn, sent("Write the notes"));
    assert_eq!(errors(), ["raw old session/close run-1"]);
    record(
        "session-2",
        new_turn,
        refusal("forwarded-key", "raw new refusal"),
    );
    assert_eq!(errors(), ["raw old session/close run-1", "raw new refusal"]);
    // A later successful retry, with the original identity, proves the transfer.
    let retry = AcpTurnId::new();
    record("session-2", retry, sent("Write the notes"));
    record(
        "session-2",
        retry,
        AcpClientEvent::PromptAccepted {
            idempotency_key: Some("forwarded-key".into()),
            message_id: "accepted-forwarded".into(),
            suggested_reply: None,
            during_turn: false,
        },
    );
    assert_eq!(
        errors(),
        [
            "ego could not continue this session. TUICommander started a new one and sent your message there.",
            "raw new refusal",
        ]
    );
    // The durable journal retains the raw agent errors, not the display replacement.
    let history = super::super::history::history_at(&path, &forwarded.id, Some(1)).unwrap();
    let raw: Vec<_> = history
        .entries
        .into_iter()
        .filter_map(|entry| match entry.content {
            super::super::history::HistoryContent::Event { event } => match event.event {
                AcpClientEvent::PromptRefused { message, .. } => Some(message),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(raw, ["raw old session/close run-1", "raw new refusal"]);
}

// Contract: a program that ends at every mail wake adds one unread notice. Catches: a new
// notice every 30 seconds, a request of the user that an unread notice hides, and a notice
// for a turn that only took in the carried memory.
#[test]
fn repeated_interrupted_mail_wakes_share_one_unread_notice() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let path = crate::db::path(crate::db::TUIC_DB);
    let mut definition = super::super::tests::input(BotType::Orchestrator);
    definition.triggers_paused = false;
    let bot = create_at(&path, definition, 1).unwrap();
    let interrupt = |text: &str| {
        let (connection_id, turn_id) = (AcpConnectionId::new(), AcpTurnId::new());
        let events = [
            AcpClientEvent::PromptSent { text: text.into() },
            AcpClientEvent::TurnStarted,
        ];
        for (sequence, event) in (1..).zip(events) {
            let event = AcpEventEnvelope {
                connection_id,
                generation: 1,
                sequence,
                session_id: Some("session-1".into()),
                turn_id: Some(turn_id),
                event,
            };
            record_at(&path, &bot.id, "session-1", event, 2).unwrap();
        }
        interrupted_at(&path, &bot.id, "Claude", &[], 3).unwrap();
        let rows = super::super::history::interruptions_at(&path).unwrap();
        rows.into_iter().map(|row| row.3).collect::<Vec<_>>()
    };
    let wake =
        "Work was interrupted when Claude stopped; result unknown. No work has been resumed.";
    let request = format!("Interrupted request: Write the notes. {wake}");
    let memory =
        "Session rotation. Carried conversation context, not a new task:\nThe user wrote notes.";
    let none: [&str; 0] = [];
    assert_eq!(interrupt(memory), none);
    assert_eq!(interrupt(crate::pty::PEER_MAIL_WAKE), [wake]);
    assert_eq!(interrupt(crate::pty::PEER_MAIL_WAKE), [wake]);
    assert_eq!(interrupt("Write the notes"), [wake, request.as_str()]);
    let last = history_at(&path, &bot.id, Some(1)).unwrap().next_seq - 1;
    mark_read_at(&path, &bot.id, last).unwrap();
    assert_eq!(interrupt(crate::pty::PEER_MAIL_WAKE), [wake]);
}

// Catches: a notice keyed only by worker identity hides the interruption of the
// next task that the same worker received after the first notice was read.
#[test]
fn second_interrupted_task_of_the_same_worker_is_shown() {
    use crate::agent_health::{Obligation, interrupted_workers};
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = crate::state::tests_support::make_test_app_state_in(root.path());
    let path = crate::db::path(crate::db::TUIC_DB);
    let mut definition = super::super::tests::input(BotType::Orchestrator);
    definition.triggers_paused = false;
    let bot = create_at(&path, definition, 1).unwrap();
    state
        .session_maps
        .session_parent
        .insert("worker".into(), bot.id.clone());
    let mut shown = Vec::new();
    for task in ["first", "second"] {
        let (connection_id, turn_id) = (AcpConnectionId::new(), AcpTurnId::new());
        let events = [
            AcpClientEvent::PromptSent { text: task.into() },
            AcpClientEvent::TurnStarted,
            AcpClientEvent::TurnSettled {
                stop_reason: serde_json::from_value(serde_json::json!({"stopReason":"end_turn"}))
                    .unwrap(),
                usage: None,
            },
        ];
        for (sequence, event) in (1..).zip(events) {
            let event = AcpEventEnvelope {
                connection_id,
                generation: 1,
                sequence,
                session_id: Some("session-1".into()),
                turn_id: Some(turn_id),
                event,
            };
            record_at(&path, &bot.id, "session-1", event, 2).unwrap();
        }
        state
            .child_obligations
            .insert("worker".into(), Obligation::open(task));
        let workers = interrupted_workers(&state, &bot.id);
        interrupted_at(&path, &bot.id, "TUIC", &workers, 3).unwrap();
        shown.push(
            super::super::history::interruptions_at(&path)
                .unwrap()
                .len(),
        );
        let last = history_at(&path, &bot.id, Some(1)).unwrap().next_seq - 1;
        mark_read_at(&path, &bot.id, last).unwrap();
    }
    assert_eq!(shown, [1, 1]);
}

// N2 ACP delivery. Contract: a bot that cannot recover by itself has one notice until it works
// again. Catches: no notice after the last failed mail wake or after a second cut session, a
// notice while TUIC still tries, two notices at a time, and one that stays after the recovery.
#[test]
fn a_stuck_bot_has_one_notice_until_it_works_again() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let path = crate::db::path(crate::db::TUIC_DB);
    let mut definition = super::super::tests::input(BotType::Orchestrator);
    definition.triggers_paused = false;
    let bot = create_at(&path, definition, 1).unwrap();
    let connection_id = AcpConnectionId::new();
    let sequence = std::cell::Cell::new(0);
    let turn = |session: &str, text: &str, end: AcpClientEvent| {
        let turn_id = AcpTurnId::new();
        let sent = AcpClientEvent::PromptSent { text: text.into() };
        for event in [sent, AcpClientEvent::TurnStarted, end] {
            sequence.set(sequence.get() + 1);
            let event = AcpEventEnvelope {
                connection_id,
                generation: 1,
                sequence: sequence.get(),
                session_id: Some(session.to_string().into()),
                turn_id: Some(turn_id),
                event,
            };
            record_at(&path, &bot.id, session, event, 2).unwrap();
        }
    };
    let failed = |code: i32, kind: &str| AcpClientEvent::TurnFailed {
        idempotency_key: None,
        message: "failed".into(),
        state: crate::acp::AcpAttachmentState::Idle,
        code: Some(code),
        data: Some(serde_json::json!({"kind":kind})),
    };
    let settled = || AcpClientEvent::TurnSettled {
        stop_reason: serde_json::from_value(serde_json::json!({"stopReason":"end_turn"})).unwrap(),
        usage: None,
    };
    let notices = || {
        let rows = refusals_at(&path).unwrap();
        rows.into_iter().map(|row| row.2).collect::<Vec<_>>()
    };
    let none: [&str; 0] = [];
    let wake = crate::pty::PEER_MAIL_WAKE;

    // The notice of a refused program change must not hide that the bot is stuck.
    let refused = "Claude did not start. The bot continues with ego.";
    record_launch_outcome(&path, &bot.id, Some(refused.into())).unwrap();
    for _ in 0..5 {
        turn("session-1", wake, failed(1020, "provider"));
    }
    // A failed message of the user is not an attempt to read the mail.
    turn("session-1", "Go on", failed(1020, "provider"));
    assert_eq!(notices(), [refused]);
    turn("session-1", wake, failed(1020, "provider"));
    assert_eq!(
        notices(),
        [
            "ego could not start on new mail: 6 attempts in 30 minutes failed. When ego works again, send this bot a message; it then also reads its mail."
        ]
    );
    turn("session-1", "Go on", settled());
    assert_eq!(notices(), [refused]);
    record_launch_outcome(&path, &bot.id, None).unwrap();
    assert_eq!(notices(), none);

    // The bot leaves the first cut session by itself.
    turn("session-1", "Go on", failed(1020, "uncertain"));
    assert_eq!(notices(), none);
    let rotate = |from: &str, to: &str| {
        let carried = super::super::history::Carried {
            text: "The user wrote notes.".into(),
            ..Default::default()
        };
        super::super::history::rotate_at(&path, &bot.id, from, to, &carried, 3).unwrap();
    };
    rotate("session-1", "session-2");
    turn("session-2", "Go on", failed(1020, "uncertain"));
    for _ in 0..6 {
        turn("session-2", wake, failed(1012, "effect_uncertain"));
    }
    assert_eq!(
        notices(),
        [
            "ego stopped twice in the middle of its work, and the result is unknown. This bot takes no messages or mail until you use Rotate session."
        ]
    );
    rotate("session-2", "session-3");
    assert_eq!(notices(), none);
}
