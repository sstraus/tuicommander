use super::*;

// Catches stale override caching, rewriting a running launch file/status, accidental
// inheritance of the bot role, and silently falling back from an invalid override.
#[test]
fn changed_contract_updates_new_launch_without_rewriting_running_session() {
    let temp = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let config = temp.path().join("config");
    let db = temp.path().join("tuic.sqlite3");
    let mut definition = crate::bots::tests::input(BotType::Orchestrator);
    definition.current_session_binding = Some("bot-session".into());
    super::super::create_at(&db, definition, 1).unwrap();
    let first = for_launch(&db, &config, "bot-session", None)
        .unwrap()
        .unwrap();
    let mut running = crate::state::SessionState::default();
    first.record(&mut running);
    let app = crate::config::AppConfig::default();
    let agents = crate::config::AgentsConfig::default();
    let file = crate::launch_instructions::prepare_contract(
        &temp.path().join("first"),
        "ego",
        false,
        &first.text,
        &app,
        &agents,
    )
    .unwrap();
    let args = crate::agent_hook_launch::launch_args_with_contract(
        "ego",
        "ego",
        &[],
        &config,
        &temp.path().join("first"),
        &file,
    )
    .unwrap();
    let system = args
        .windows(2)
        .find(|pair| pair[0] == "--append-system")
        .unwrap();
    assert!(system[1].starts_with('@'));
    let system_file = &system[1][1..];
    let original_file = std::fs::read_to_string(system_file).unwrap();
    assert!(original_file.contains("Exercise cross-repository judgment"));
    // Catches an advertised Orchestrator mail address without role registration guidance.
    assert!(original_file.contains("`agent action=register orchestrator=true`"));
    assert!(
        original_file
            .contains("`call_tool tool_name=agent_register arguments={\"orchestrator\":true}`")
    );
    let original_status = serde_json::to_value(&running).unwrap();

    std::fs::create_dir_all(config.join("engagement-contracts")).unwrap();
    let override_path = config.join("engagement-contracts/orchestrator.md");
    let revised = include_str!("../../../engagement-contracts/orchestrator-contract.md")
        .replace("revision 2", "revision 3")
        .replace(
            "Exercise cross-repository judgment",
            "Use revised cross-repository judgment",
        );
    std::fs::write(&override_path, revised.replace("\n", "\r\n")).unwrap();
    let next = for_launch(&db, &config, "bot-session", None)
        .unwrap()
        .unwrap();
    let mut new_session = crate::state::SessionState::default();
    next.record(&mut new_session);
    assert_ne!(first.binding.version, next.binding.version);
    assert_ne!(running, new_session);
    let next_file = crate::launch_instructions::prepare_contract(
        &temp.path().join("second"),
        "ego",
        false,
        &next.text,
        &app,
        &agents,
    )
    .unwrap();
    let next_args = next_file.args("ego", vec![]).unwrap();
    assert!(
        std::fs::read_to_string(&next_args[1][1..])
            .unwrap()
            .contains("Use revised cross-repository judgment")
    );
    let mut acp_spec = crate::acp::launch_spec(
        &crate::acp::EgoAcpConfig {
            executable: temp.path().join("ego"),
            profile: String::new(),
            master_prompt: "Keep the existing instruction".into(),
            ai_chat: false,
        },
        temp.path(),
    )
    .unwrap();
    next.apply_acp(&mut acp_spec);
    let system = acp_spec
        .args
        .windows(2)
        .find(|pair| pair[0] == "--append-system")
        .unwrap();
    assert!(system[1].contains("Keep the existing instruction"));
    assert!(system[1].contains("Use revised cross-repository judgment"));
    assert!(system[1].contains(&next.binding.version));
    assert!(next.text.contains("Use revised cross-repository judgment"));
    assert_eq!(serde_json::to_value(&running).unwrap(), original_status);
    assert_eq!(std::fs::read_to_string(system_file).unwrap(), original_file);
    assert_eq!(
        serde_json::to_value(&new_session).unwrap()["engagement_contract"]["version"],
        next.binding.version
    );

    let worker = for_launch(&db, &config, "worker-session", Some(&first.binding))
        .unwrap()
        .unwrap();
    assert!(worker.binding.worker);
    assert_eq!(worker.binding.version, next.binding.version);
    assert!(worker.text.contains("Workers remain generic agents"));
    let architect_worker = for_launch(
        &db,
        &config,
        "architect-worker",
        Some(&ContractBinding {
            bot_type: BotType::Architect,
            ..first.binding.clone()
        }),
    )
    .unwrap()
    .unwrap();
    // Catches missing, duplicated or misaddressed return calls in composed worker launches.
    for launched in [&worker, &architect_worker] {
        let instructions = crate::launch_instructions::prepare_contract(
            &temp.path().join(launched.binding.bot_type.as_str()),
            "ego",
            true,
            &launched.text,
            &app,
            &agents,
        )
        .unwrap();
        let args = instructions.args("ego", vec![]).unwrap();
        let text = std::fs::read_to_string(&args[1][1..]).unwrap();
        let calls: Vec<_> = text
            .lines()
            .filter(|line| {
                line.starts_with("- Native:")
                    || line.starts_with("- Collapsed:")
                    || line.starts_with("- Shell:")
            })
            .collect();
        assert_eq!(
            calls,
            [
                "- Native: `agent action=send to=parent message=<report>`",
                "- Collapsed: `call_tool tool_name=agent_send arguments={\"to\":\"parent\",\"message\":\"<report>\"}`",
                "- Shell: `tuic mcp agent '{\"action\":\"send\",\"to\":\"parent\",\"message\":\"<report>\"}'`",
            ],
            "{} worker return calls",
            launched.binding.bot_type.as_str()
        );
    }
    assert!(!worker.text.contains("## May do"));
    assert!(
        !worker
            .text
            .contains("Use revised cross-repository judgment")
    );
    // Catches reordered valid overrides leaking later bot-role sections to workers.
    let (bot_sections, worker_section) = revised
        .split_once("\n## Worker standing directives\n")
        .unwrap();
    let reordered = format!(
        "\n## Worker standing directives\n{worker_section}\n{bot_sections}\n## Bot-only actions\nBOT_ONLY_ACTION: coordinate workers.\n"
    );
    std::fs::write(&override_path, reordered).unwrap();
    let reordered_worker = for_launch(&db, &config, "reordered-worker", Some(&first.binding))
        .unwrap()
        .unwrap();
    assert!(
        reordered_worker
            .text
            .contains("Workers remain generic agents")
    );
    assert!(!reordered_worker.text.contains("## May do"));
    assert!(!reordered_worker.text.contains("BOT_ONLY_ACTION"));
    assert!(
        !reordered_worker
            .text
            .contains("Use revised cross-repository judgment")
    );
    assert!(for_launch(&db, &config, "ad-hoc", None).unwrap().is_none());
    assert!(
        file.args("ego", vec!["--append-system=custom".into()])
            .is_err()
    );
    assert!(file.args("ego", vec!["run".into()]).is_err());
    assert!(file.args("unknown", vec![]).is_err());
    std::fs::write(&override_path, "invalid override").unwrap();
    assert!(for_launch(&db, &config, "worker", Some(&first.binding)).is_err());
    // The second shipped type has an actual no-code-edit contract, not an alias.
    let (_, architect) = load(&config, BotType::Architect).unwrap();
    assert!(architect.contains("Never edit repository code"));
    assert!(architect.contains("Only the user and the Orchestrator"));
    let mut conflicting = crate::bots::tests::input(BotType::Architect);
    conflicting.current_session_binding = Some("bot-session".into());
    super::super::create_at(&db, conflicting, 2).unwrap();
    assert!(
        for_launch(&db, &config, "bot-session", None)
            .unwrap_err()
            .contains("ambiguous")
    );
}
