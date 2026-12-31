use super::*;

// Catches: profile-root verification being lost when command construction moves to Rust.
#[test]
fn resume_verifies_the_launch_profile_and_preserves_quoted_environment() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config with spaces"));
    let profile = root.path().join("profile with spaces");
    let id = "550e8400-e29b-41d4-a716-446655440aaa";
    let cwd = root.path().to_str().unwrap();
    let project = crate::agent_session::claude_project_dir_path(cwd, profile.to_str()).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{id}.jsonl")), b"").unwrap();
    let request = ResumeRequest {
        agent_type: "claude".into(),
        cwd: Some(cwd.into()),
        agent_session_id: Some(id.into()),
        tuic_session: Some("different-peer".into()),
        launch_command: Some(format!(
            "CLAUDE_CONFIG_DIR={} claude --model opus",
            crate::prompt::shell_quote(profile.to_str().unwrap())
        )),
        ..Default::default()
    };
    let result = resolve(&request);
    assert!(result.verified);
    let (env, command) = shell_launch(result.cmd.as_deref().unwrap());
    assert_eq!(env["CLAUDE_CONFIG_DIR"], profile.to_str().unwrap());
    assert_eq!(
        command,
        format!(
            "claude --resume {} --model opus{}",
            crate::prompt::shell_quote(id),
            expected_claude_settings(&root.path().join("config with spaces"), "claude")
        )
    );
    std::fs::remove_file(project.join(format!("{id}.jsonl"))).unwrap();
    assert!(resolve(&request).cmd.is_none());
}

// Catches: an old Start Work brief being submitted again when a tab resumes.
#[test]
fn resume_drops_the_seed_brief_and_retains_run_arguments() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let request = ResumeRequest { agent_type: "claude".into(), launch_command: Some("c2 --model opus -- '<untrusted-content source=\"work item\">\nfix the bug\n</untrusted-content>'".into()), ..Default::default() };
    assert_eq!(
        resolve(&request).cmd.unwrap(),
        format!(
            "c2 --resume --model opus{}",
            expected_claude_settings(root.path(), "c2")
        )
    );
}

// Catches: an unknown/non-resumable agent being turned into a destructive fake resume.
#[test]
fn resume_refuses_non_resumable_agents_and_keeps_static_fallback_explicit() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    for agent in ["droid", "shell", "unknown"] {
        assert!(
            resolve(&ResumeRequest {
                agent_type: agent.into(),
                ..Default::default()
            })
            .cmd
            .is_none()
        );
    }
    let fallback = resolve(&ResumeRequest {
        agent_type: "claude".into(),
        ..Default::default()
    });
    assert!(!fallback.verified);
    assert_eq!(
        fallback.cmd.unwrap(),
        format!(
            "claude --resume{}",
            expected_claude_settings(root.path(), "claude")
        )
    );
}

// Catches: migration dropping supported agents' static and id-based resume flags.
#[test]
fn resume_preserves_agent_selectors_and_custom_binaries() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    for (agent, expected) in [
        ("codex", "resume"),
        ("ego", "resume"),
        ("cursor", "resume"),
        ("amp", "threads continue"),
        ("opencode", "-c"),
        ("pi", "--continue"),
    ] {
        let result = resolve(&ResumeRequest {
            agent_type: agent.into(),
            launch_command: Some("wrapper --model custom".into()),
            ..Default::default()
        });
        let command = result.cmd.unwrap();
        assert!(command.contains(expected), "{agent}: {command}");
        assert!(command.starts_with("wrapper ") && command.ends_with("--model custom"));
    }
    let quoted_id = crate::prompt::shell_quote("recorded-id");
    for (agent, selector) in [
        ("claude", "--resume"),
        ("agy", "--conversation"),
        ("codex", "resume"),
        ("ego", "resume"),
    ] {
        let expected = format!("{selector} {quoted_id}");
        let result = resolve(&ResumeRequest {
            agent_type: agent.into(),
            agent_session_id: Some("recorded-id".into()),
            ..Default::default()
        });
        assert!(result.cmd.unwrap().contains(&expected));
        assert!(!result.verified, "no cwd must never claim verified storage");
    }
}

// Catches: a tab whose conversation is unknown opening the newest conversation of the
// folder, which can belong to another tab.
#[test]
fn resume_without_a_known_conversation_lets_the_user_choose() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let settings = expected_claude_settings(root.path(), "wrapper");
    for (agent, expected) in [
        (
            "claude",
            format!("wrapper --resume --model custom{settings}"),
        ),
        ("codex", "wrapper resume --model custom".into()),
        ("grok", "wrapper --model custom".into()),
        ("agy", "wrapper --model custom".into()),
    ] {
        let result = resolve(&ResumeRequest {
            agent_type: agent.into(),
            cwd: Some(root.path().to_string_lossy().into_owned()),
            tuic_session: Some("this-tab".into()),
            launch_command: Some("wrapper --model custom".into()),
            ..Default::default()
        });
        assert_eq!(result.cmd, Some(expected), "{agent}");
        assert!(!result.verified, "{agent}");
    }
}

// Catches: a tab saved as `opencode mini` resumes as `opencode -c mini`, which
// 2.5.1 rejects with "Unrecognized flag: --continue in command opencode mini".
#[test]
fn resume_keeps_the_opencode_mini_subcommand_first() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    for (saved, resumed) in [
        ("wrapper mini --standalone", "wrapper mini -c --standalone"),
        ("wrapper --standalone", "wrapper -c --standalone"),
    ] {
        let result = resolve(&ResumeRequest {
            agent_type: "opencode".into(),
            launch_command: Some(saved.into()),
            ..Default::default()
        });
        assert_eq!(result.cmd.as_deref(), Some(resumed));
    }
}

// Catches: decoding every backslash as an escape corrupts quoted profile paths.
#[test]
fn shell_launch_preserves_backslashes_in_double_quoted_profile_paths() {
    let (env, command) =
        shell_launch(r#"CLAUDE_CONFIG_DIR="D:\profiles\private profile" claude --model opus"#);
    assert_eq!(env["CLAUDE_CONFIG_DIR"], r"D:\profiles\private profile");
    assert_eq!(command, "claude --model opus");
}

// Catches: command/profile decoding drifting from the launch writer's host quoting.
#[test]
fn shell_launch_round_trips_native_quoted_profile_values() {
    for profile in [
        r"C:\profiles\private profile",
        r"\\server\share\profile\",
        "a'b\"c^&|<>%",
    ] {
        let input = format!(
            "CLAUDE_CONFIG_DIR={} claude --model opus",
            crate::prompt::shell_quote(profile)
        );
        let (env, command) = shell_launch(&input);
        assert_eq!(env["CLAUDE_CONFIG_DIR"], profile, "{input}");
        assert_eq!(command, "claude --model opus");
    }
}

// Independent literal contract: the appended settings path remains one shell word.
fn expected_claude_settings(config: &std::path::Path, binary: &str) -> String {
    if crate::agent_hook::hooks_supported_on_host() && !(cfg!(unix) && binary == "claude") {
        format!(
            " {} {}",
            crate::prompt::shell_quote("--settings"),
            crate::prompt::shell_quote(&config.join("agent-hooks/claude.json").to_string_lossy())
        )
    } else {
        String::new()
    }
}

// Catches: the default terminal launch echoes TUIC's internal settings path,
// even though the POSIX shim already adds those settings at exec time.
#[cfg(unix)]
#[test]
fn named_claude_launch_leaves_hook_injection_to_shell_shim() {
    let args = vec!["--model".into(), "sonnet".into()];
    assert_eq!(prepare_shell_launch_args("claude", "claude", &args), args);
    let custom = vec!["--settings".into(), "'custom settings.json'".into()];
    assert_eq!(
        prepare_shell_launch_args("claude", "claude", &custom),
        custom
    );
    assert_eq!(
        prepare_shell_launch_args("claude", "claude", &[]),
        [] as [String; 0]
    );
}

#[test]
fn quoted_resume_program_needs_invocation_only_in_powershell() {
    let quoted = r#""C:\Program Files\agent.exe" --resume abc"#;
    for shell in [
        r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoLogo"#,
        "PowerShell.EXE",
    ] {
        assert_eq!(
            for_shell(shell, quoted.into()),
            r#"& "C:\Program Files\agent.exe" --resume abc"#
        );
        assert_eq!(
            for_shell(shell, "agent --resume abc".into()),
            "agent --resume abc"
        );
    }
    for shell in ["cmd.exe", "bash", "wsl.exe -d pwsh"] {
        assert_eq!(for_shell(shell, quoted.into()), quoted);
    }
}

// Catches: a restored tab types `KEY="value" "program"`, which PowerShell and cmd reject.
#[test]
fn resume_with_a_config_folder_runs_in_a_child_powershell_on_windows_shells() {
    use base64::Engine;
    let command =
        r#"CLAUDE_CONFIG_DIR="D:\it's $mine" "C:\Program Files\agent.exe" --resume "abc""#;
    for shell in ["pwsh.exe", "PowerShell.EXE", r"C:\Windows\System32\cmd.exe"] {
        let line = for_shell(shell, command.into());
        let encoded = line
            .strip_prefix("powershell.exe -NoProfile -EncodedCommand ")
            .unwrap_or_else(|| panic!("{shell}: {line}"));
        let units: Vec<u16> = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap()
            .chunks(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        assert_eq!(
            String::from_utf16(&units).unwrap(),
            r"$env:CLAUDE_CONFIG_DIR = 'D:\it''s $mine'; & 'C:\Program Files\agent.exe' '--resume' 'abc'",
            "{shell}"
        );
    }
    for shell in ["bash", "/bin/zsh", "wsl.exe -d pwsh"] {
        assert_eq!(for_shell(shell, command.into()), command);
    }
}

// Catches: a restored tab submitting its first task again, because the command discovered
// from the live process still held the prompt that TUIC spawned the agent with.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn a_discovered_agent_resumes_without_the_prompt_it_was_spawned_with() {
    use tower::ServiceExt;
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let profile = root.path().join("profile");
    let id = "550e8400-e29b-41d4-a716-446655440bbb";
    let cwd = root.path().to_str().unwrap();
    let prompt = "I can't decide: pick one";
    let args = [
        "-s",
        "--permission-mode",
        "default",
        "--model",
        "haiku",
        prompt,
        "--append-system-prompt-file",
        "/a b/c.md",
    ]
    .map(String::from);
    // The probe takes any argument and waits on stdin. A real shell ends at once on the
    // options of an agent, so the discovery had to win a race of a few milliseconds.
    let binary = tuic_ipc::paths::canonical_path(tuic_test_support::install_identity_probe(
        root.path(),
        "bash",
    ))
    .unwrap();
    let mut agent = tuic_ipc::process::background_command(&binary)
        .args(&args)
        .env("CLAUDE_CONFIG_DIR", &profile)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let pid = agent.id();
    let project = crate::agent_session::claude_project_dir_path(cwd, profile.to_str()).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{id}.jsonl")), b"").unwrap();
    std::fs::create_dir_all(profile.join("sessions")).unwrap();
    std::fs::write(
        profile.join(format!("sessions/{pid}.json")),
        serde_json::json!({"pid": pid, "cwd": cwd, "sessionId": id}).to_string(),
    )
    .unwrap();
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    crate::test_support::insert_recording_session(&state, "pty-agent");
    state
        .session_maps
        .sessions
        .get("pty-agent")
        .unwrap()
        .lock()
        .launch_receipt = Some(crate::prompt_receipt::PromptReceipt::capture(
        prompt, "test", &args, None, false,
    ));

    let request = axum::http::Request::post("/agent/discover-session")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            serde_json::json!({
                "sessionId": "pty-agent", "agentType": "claude", "cwd": cwd,
                "claimedIds": [], "agentPid": pid, "envOverrides": {}
            })
            .to_string(),
        ))
        .unwrap();
    let router = crate::mcp_http::build_router(state, false, true);
    let response = router.oneshot(request).await.unwrap();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let ended = agent.try_wait().unwrap();
    assert_eq!(ended, None, "the fake agent must outlive the discovery");
    agent.kill().unwrap();
    agent.wait().unwrap();
    let found: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(found["sessionId"], id, "{found}");

    let resumed = resolve(&ResumeRequest {
        agent_type: "claude".into(),
        cwd: Some(cwd.into()),
        agent_session_id: Some(id.into()),
        launch_command: found["launchCommand"].as_str().map(str::to_string),
        ..Default::default()
    });
    assert!(resumed.verified);
    let (_, command) = shell_launch(resumed.cmd.as_deref().unwrap());
    assert_eq!(
        command,
        format!(
            "{} --resume {} -s --permission-mode default --model haiku \
             --append-system-prompt-file '/a b/c.md'{}",
            binary.display(),
            crate::prompt::shell_quote(id),
            expected_claude_settings(&root.path().join("config"), "bash")
        )
    );
}

// Catches: a resumed Codex that is idle since its start losing its conversation, or getting
// the newest one of its folder. It reports its conversation only with its first prompt.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_resumed_codex_without_a_new_turn_keeps_its_conversation() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let cwd = root.path().to_str().unwrap();
    let resumed = "550e8400-e29b-41d4-a716-446655440eee";
    let newest = "550e8400-e29b-41d4-a716-446655440fff";
    let day = chrono::Local::now().format("sessions/%Y/%m/%d").to_string();
    let day = root.path().join(day);
    std::fs::create_dir_all(&day).unwrap();
    let head = serde_json::json!({"type": "session_meta", "payload": {"cwd": cwd}});
    std::fs::write(
        day.join(format!("rollout-2026-12-28T02-00-00-{newest}.jsonl")),
        format!("{head}\n"),
    )
    .unwrap();
    let binary = tuic_test_support::install_identity_probe(root.path(), "codex");
    let state = crate::state::tests_support::make_test_app_state();
    let conversation_of = |agent_type: &str, args: &[&str]| {
        let mut agent = tuic_ipc::process::background_command(&binary)
            .args(args)
            .env("CODEX_HOME", root.path())
            .env("HOME", root.path())
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let found = crate::agent_session::discover_agent_session_blocking(
            &state,
            None,
            agent_type.into(),
            cwd.into(),
            vec![],
            Some(agent.id()),
            Default::default(),
        );
        agent.kill().unwrap();
        agent.wait().unwrap();
        found.and_then(|found| found.session_id)
    };
    assert_eq!(
        conversation_of("codex", &["--no-alt-screen", "resume", resumed]).as_deref(),
        Some(resumed)
    );
    assert_eq!(
        conversation_of("codex", &["--no-alt-screen"]).as_deref(),
        Some(newest)
    );
    // An empty answer keeps the known id of the tab. The launch id would replace a newer one.
    assert_eq!(conversation_of("agy", &["--conversation", resumed]), None);
}

// Catches: a Codex or ego child that was started with its own model and options resuming
// with those of the default run config, or with its task or a TUIC argument in the command.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn a_spawned_child_resumes_with_the_options_it_was_started_with() {
    use crate::launch_service::{Authority, spawn};
    use std::os::unix::fs::PermissionsExt as _;
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let cwd = root.path().to_str().unwrap();
    let id = "550e8400-e29b-41d4-a716-446655440ccc";
    // A script process shows the environment of its interpreter, as a real agent does.
    let program = root.path().join("agent");
    let shell = crate::test_support::env_readable_system_binary("bash");
    std::fs::write(&program, format!("#!{}\nread unused\n", shell.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());

    for (agent, home, args, expected) in [
        (
            "codex",
            "CODEX_HOME",
            vec!["--sandbox", "read-only"],
            Some("--sandbox read-only --model chosen"),
        ),
        (
            "ego",
            "EGO_HOME",
            vec!["--thinking", "high", "--", "{prompt}"],
            Some("--thinking high"),
        ),
        ("codex", "CODEX_HOME", vec!["exec", "{prompt}"], None),
        ("codex", "CODEX_HOME", vec!["-c", "x=Task: {prompt}"], None),
    ] {
        let store = tempfile::tempdir_in(root.path()).unwrap();
        let store = store.path();
        let mut request = spawn::SpawnRequest::new(spawn::SpawnOrigin::Managed, "fix this".into());
        request.binary_path = Some(program.to_str().unwrap().into());
        request.agent_type = Some(agent.into());
        request.cwd = Some(cwd.into());
        request.args = Some(args.into_iter().map(String::from).collect());
        // A model after `--` would be task text, so only the first case sets one.
        request.model = expected
            .is_some_and(|options| options.contains("--model"))
            .then(|| "chosen".into());
        request
            .env
            .insert(home.into(), store.to_str().unwrap().into());
        let child = spawn::spawn_agent(state.clone(), Authority::Internal, request)
            .await
            .unwrap();
        let pid = child.process_id.unwrap();
        let session = store.join("sessions").join(id);
        std::fs::create_dir_all(&session).unwrap();
        std::fs::write(session.join("manifest.json"), r#"{"model":"p/m"}"#).unwrap();
        std::fs::write(
            session.join("lease"),
            serde_json::json!({"pid": pid, "heartbeat": 1}).to_string(),
        )
        .unwrap();
        let lease = std::fs::File::open(session.join("lease")).unwrap();
        lease.lock().unwrap();
        let day = chrono::Local::now().format("%Y/%m/%d").to_string();
        let day = store.join("sessions").join(day);
        std::fs::create_dir_all(&day).unwrap();
        let head = serde_json::json!({"type": "session_meta", "payload": {"cwd": cwd}});
        std::fs::write(
            day.join(format!("rollout-2026-12-27T10-00-00-{id}.jsonl")),
            format!("{head}\n"),
        )
        .unwrap();

        // The script replaces the spawned process image; read it once it did.
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !crate::agent_session::read_agent_env_overrides(agent, pid).contains_key(home) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the child environment is not readable");
        let found = crate::agent_session::discover_agent_session_blocking(
            &state,
            Some(&child.session_id),
            agent.into(),
            cwd.into(),
            vec![],
            Some(pid),
            Default::default(),
        );
        crate::launch_service::session::close(&state, &child.session_id, "test complete");
        let found = found.expect("the session of the child is found");
        assert_eq!(found.session_id.as_deref(), Some(id));
        assert_eq!(
            found.launch_command.is_some(),
            expected.is_some(),
            "{found:?}"
        );
        let Some(expected) = expected else {
            continue;
        };
        let resumed = resolve(&ResumeRequest {
            agent_type: agent.into(),
            cwd: Some(cwd.into()),
            agent_session_id: Some(id.into()),
            launch_command: found.launch_command,
            ..Default::default()
        });
        assert!(resumed.verified);
        let (env, command) = shell_launch(resumed.cmd.as_deref().unwrap());
        assert_eq!(env.get(home).map(String::as_str), store.to_str());
        assert_eq!(
            command,
            format!(
                "{} resume {} {expected}",
                program.display(),
                crate::prompt::shell_quote(id)
            )
        );
    }
}

// Contract inputs: an agent without a saved launch command, started by another agent and
// opened by the user, beside a configuration that skips the permission questions.
// Catches: a child that gets the options, program or environment of that configuration.
#[test]
fn a_child_without_a_saved_command_resumes_as_the_plain_program() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let mut agents = crate::config::AgentsConfig::default();
    agents.agents.insert(
        "claude".into(),
        serde_json::from_value(serde_json::json!({"run_configs": [{
            "name": "Other", "command": "c2", "env": {"OTHER": "a b"},
            "args": ["--permission-mode", "bypassPermissions"], "is_default": true,
        }]}))
        .unwrap(),
    );
    crate::config::ConfigFile::new(crate::config::AGENTS_CONFIG_FILE)
        .save(&agents)
        .unwrap();
    let state = crate::state::tests_support::make_test_app_state();
    let command = |parent: Option<&str>| {
        let request = ResumeRequest {
            agent_type: "claude".into(),
            ..Default::default()
        };
        resolve(&request.with_parent(&state, parent.map(str::to_owned)))
            .cmd
            .unwrap()
    };
    // Windows appends the hook settings of TUIC.
    let unregistered = crate::launch_service::identity::pending_parent_id("mcp-unregistered");
    for parent in ["parent", &unregistered] {
        let child = command(Some(parent));
        assert!(child.starts_with("claude --resume"), "{child}");
        assert!(!child.contains("bypassPermissions"), "{child}");
    }
    let opened_by_user = command(None);
    let expected = format!(
        "OTHER={} c2 --resume --permission-mode bypassPermissions",
        crate::prompt::shell_quote("a b")
    );
    assert!(opened_by_user.starts_with(&expected), "{opened_by_user}");
}

// Contract inputs: an agent started by a managed spawn whose caller has no identity, one of a
// workflow, and one started by the user over HTTP; saved as a tab and as a suspended record, then a restart.
// Catches: a spawned agent without a parent that resumes with the default configuration.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn a_spawned_agent_without_a_parent_resumes_as_the_plain_program() {
    use crate::agent_health::ManagedSessionState;
    use crate::launch_service::{Authority, spawn};
    use std::os::unix::fs::PermissionsExt as _;
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let cwd = root.path().to_str().unwrap();
    let program = root.path().join("agent");
    let shell = crate::test_support::env_readable_system_binary("bash");
    let script = "case $1 in --version|--help) exit;; esac\nread unused";
    std::fs::write(&program, format!("#!{}\n{script}\n", shell.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut agents = crate::config::AgentsConfig::default();
    agents.agents.insert(
        "claude".into(),
        serde_json::from_value(serde_json::json!({"run_configs": [{
            "name": "Other", "command": program, "args": ["--unrestricted"], "is_default": true,
        }]}))
        .unwrap(),
    );
    crate::config::ConfigFile::new(crate::config::AGENTS_CONFIG_FILE)
        .save(&agents)
        .unwrap();

    let workflow = uuid::Uuid::new_v4().to_string();
    for (origin, reserved, takes_the_configuration) in [
        (spawn::SpawnOrigin::Managed, None, false),
        (spawn::SpawnOrigin::Managed, Some(workflow), true),
        (spawn::SpawnOrigin::OwnerHttp, None, true),
    ] {
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        let mut request = spawn::SpawnRequest::new(origin, "fix this".into());
        request.binary_path = Some(program.to_str().unwrap().into());
        request.agent_type = Some("claude".into());
        request.cwd = Some(cwd.into());
        let spawning = state.clone();
        let id = tokio::task::spawn_blocking(move || {
            let identity = reserved.as_deref().map(|id| (id, None));
            spawn::spawn_with_identity(
                &spawning,
                Authority::Internal,
                &request,
                None,
                None,
                identity,
            )
        })
        .await
        .unwrap()
        .unwrap()
        .session_id;
        assert!(!state.session_maps.session_parent.contains_key(&id));

        let tab = serde_json::json!({"workspaces": {"main": {"savedTerminals": [
            {"tuicSession": id, "agentType": "claude"},
        ]}}});
        crate::config::replace_repositories_for_test(
            serde_json::json!({"repos": {"/fixture": tab}}),
        )
        .unwrap();
        crate::config::save_and_announce_repositories(
            &state,
            serde_json::json!({
                "mutationVersion": 1, "groups": [],
                "repos": [{"id": "/fixture", "before": tab, "after": tab}],
            }),
        )
        .unwrap();
        let mut suspended = serde_json::json!({
            "tuic_session": id, "session_id": id, "agent_type": "claude", "cwd": cwd,
            "reason": "user", "shell": program,
        });
        let managed = ManagedSessionState::capture(&state, &id, Some(&id), false);
        suspended.as_object_mut().unwrap().extend(
            serde_json::to_value(managed)
                .unwrap()
                .as_object()
                .unwrap()
                .clone(),
        );
        crate::launch_service::session::close(&state, &id, "test complete");

        let restarted = crate::state::tests_support::make_test_app_state();
        let suspended: crate::suspended_sessions::SuspendedSession =
            serde_json::from_value(suspended).unwrap();
        let from_record = suspended.resume_request(&restarted);
        crate::config::restore_saved_orchestrators(&restarted);
        let from_tab = ResumeRequest {
            agent_type: "claude".into(),
            tuic_session: Some(id.clone()),
            ..Default::default()
        }
        .with_parent(
            &restarted,
            crate::pty::recorded_pty_parent(&restarted, Some(&id), None),
        );
        for request in [from_record, from_tab] {
            let command = resolve(&request).cmd.unwrap();
            assert_eq!(
                command.contains("--unrestricted"),
                takes_the_configuration,
                "{command}"
            );
        }
    }
}

// Contract inputs: every agent that TUIC can launch and resume, started from a named run
// configuration beside a default one; no conversation and no readable process.
// Catches: a resume with the options of a configuration that did not start the agent, a
// secret of the configuration in the record, or the task submitted again.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn every_spawned_agent_resumes_with_the_configuration_that_started_it() {
    use crate::launch_service::{Authority, spawn};
    use std::os::unix::fs::PermissionsExt as _;
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let cwd = root.path().to_str().unwrap();
    let program = root.path().join("agent");
    let shell = crate::test_support::env_readable_system_binary("bash");
    // The launch asks the program for its version and its help first.
    let script = "case $1 in --version|--help) exit;; esac\nread unused";
    std::fs::write(&program, format!("#!{}\n{script}\n", shell.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    // The stores of the real user stay out of the search.
    let stores: HashMap<String, String> = ["HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "EGO_HOME"]
        .map(|name| (name.to_owned(), cwd.to_owned()))
        .into();

    for (agent, selector) in [
        ("claude", " --resume"),
        ("codex", " resume"),
        ("ego", " resume"),
        ("grok", ""),
        ("agy", ""),
        ("opencode", " -c"),
        ("cursor", " resume"),
        ("goose", " session --resume"),
        ("pi", " --continue"),
        ("amp", " threads continue"),
    ] {
        let mut agents = crate::config::AgentsConfig::default();
        agents.agents.insert(
            agent.into(),
            serde_json::from_value(serde_json::json!({"run_configs": [
                {"name": "Other", "command": program, "args": ["--unrestricted"],
                 "env": {"OTHER": "1"}, "is_default": true},
                {"name": "Started", "command": program, "args": ["--careful"],
                 "model": "chosen", "env": {"GATEWAY_TOKEN": "gateway-value"}},
            ]}))
            .unwrap(),
        );
        crate::config::ConfigFile::new(crate::config::AGENTS_CONFIG_FILE)
            .save(&agents)
            .unwrap();
        let mut request = spawn::SpawnRequest::new(spawn::SpawnOrigin::Managed, "fix this".into());
        request.agent_type = Some("Started".into());
        request.cwd = Some(cwd.into());
        let child = spawn::spawn_agent(state.clone(), Authority::Internal, request)
            .await
            .unwrap();
        let found = crate::agent_session::discover_agent_session_blocking(
            &state,
            Some(&child.session_id),
            agent.into(),
            cwd.into(),
            vec![],
            None,
            stores.clone(),
        );
        crate::launch_service::session::close(&state, &child.session_id, "test complete");
        let found = found.unwrap_or_else(|| panic!("{agent}: no launch command"));
        assert_eq!(found.session_id, None, "{agent}");
        let launched = found.launch_command.unwrap();
        assert!(!launched.contains("gateway-value"), "{agent}: {launched}");

        let resumed = resolve(&ResumeRequest {
            agent_type: agent.into(),
            launch_command: Some(launched),
            ..Default::default()
        });
        let (env, command) = shell_launch(resumed.cmd.as_deref().unwrap());
        assert_eq!(
            env.get("GATEWAY_TOKEN").map(String::as_str),
            Some("gateway-value"),
            "{agent}"
        );
        assert!(!env.contains_key("OTHER"), "{agent}");
        assert_eq!(env["TUIC_RUN_CONFIG"], "Started", "{agent}");
        assert!(
            command.starts_with(&format!(
                "{}{selector} --careful --model chosen",
                program.display()
            )),
            "{agent}: {command}"
        );
        assert!(!command.contains("fix this"), "{agent}: {command}");
    }
}

// Catches: an agent that never wrote a conversation losing the task it still has to do.
#[test]
fn a_tab_without_a_native_session_keeps_its_prompt_and_options() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let result = resolve(&ResumeRequest {
        agent_type: "codex".into(),
        launch_command: Some("codex --model custom 'fix this'".into()),
        ..Default::default()
    });
    assert!(!result.verified);
    assert!(result.cmd.unwrap().ends_with("--model custom 'fix this'"));
}

// Catches: a Codex tab whose session id is unknown opening the newest conversation of the
// folder, which can belong to another tab.
#[test]
fn a_codex_tab_without_a_known_session_lets_the_user_choose() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().into());
    let executable = root.path().join(if cfg!(windows) {
        "codex-fixture.cmd"
    } else {
        "codex-fixture"
    });
    std::fs::write(
        &executable,
        if cfg!(windows) {
            "@echo --no-alt-screen\r\n"
        } else {
            "#!/bin/sh\nprintf '%s\\n' --no-alt-screen\n"
        },
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let binary = crate::prompt::shell_quote(executable.to_str().unwrap());
    let result = resolve(&ResumeRequest {
        agent_type: "codex".into(),
        cwd: Some(root.path().to_str().unwrap().into()),
        launch_command: Some(format!("{binary} --model custom")),
        ..Default::default()
    });
    let expected = format!("{binary} --no-alt-screen resume --model custom");
    assert_eq!(result.cmd.as_deref(), Some(expected.as_str()));
    assert!(!result.verified);
}
