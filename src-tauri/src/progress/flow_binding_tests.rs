//! Real PID/env and transcript files: a sibling must never supply a terminal's flow.
use super::*;
use parking_lot::Mutex;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::sync::Arc;

struct Terminal {
    state: crate::state::AppState,
    _scratch: tempfile::TempDir,
    project: std::path::PathBuf,
    config: std::path::PathBuf,
    cwd: String,
    pid: u32,
}

impl Terminal {
    fn new() -> Self {
        let scratch = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let cwd = scratch.path().to_str().unwrap().to_owned();
        let config = scratch.path().join("claude");
        let project = crate::agent_session::claude_project_dir_path(&cwd, config.to_str()).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let executable = tuic_test_support::install_identity_probe(scratch.path(), "flow-probe");
        let mut command = CommandBuilder::new(executable);
        command.env("CLAUDE_CONFIG_DIR", &config);
        let mut child = pair.slave.spawn_command(command).unwrap();
        let pid = child.process_id().unwrap();
        // Setup must reach the real foreground process before behavior is measured.
        while pair.master.process_group_leader() != Some(pid as libc::pid_t)
            || crate::agent_session::read_agent_env_overrides("claude", pid)
                .get("CLAUDE_CONFIG_DIR")
                != config.to_str().map(str::to_owned).as_ref()
        {
            assert!(
                child.try_wait().unwrap().is_none(),
                "probe exited during setup"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let state = crate::state::tests_support::make_test_app_state();
        state.session_maps.sessions.insert(
            "lead".into(),
            Mutex::new(crate::state::PtySession {
                launch_receipt: None,
                writer: Arc::new(Mutex::new(pair.master.take_writer().unwrap())),
                master: pair.master,
                _child: child,
                paused: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                worktree: None,
                initial_cwd: Some(cwd.clone()),
                cwd: Some(cwd.clone()),
                display_name: None,
                display_name_is_custom: false,
                display_name_from_spawn: false,
                is_remote: false,
                shell: "/bin/cat".into(),
            }),
        );
        crate::test_support::agent_session(&state, "lead", crate::pty::SHELL_IDLE);
        state
            .session_maps
            .session_states
            .get_mut("lead")
            .unwrap()
            .agent_type = Some("claude".into());
        Self {
            state,
            _scratch: scratch,
            project,
            config,
            cwd,
            pid,
        }
    }

    fn transcript(&self, id: &str, prompt: &str) {
        std::fs::write(self.project.join(format!("{id}.jsonl")), "{}\n").unwrap();
        let lanes = self.project.join(id).join("subagents");
        std::fs::create_dir_all(&lanes).unwrap();
        std::fs::write(
            lanes.join("agent-worker.meta.json"),
            include_str!("../fixtures/subagent_map/minimal.meta.json"),
        )
        .unwrap();
        std::fs::write(
            lanes.join("agent-worker.jsonl"),
            format!(
                "{}\n",
                serde_json::json!({"type":"user", "message":{"content":prompt}})
            ),
        )
        .unwrap();
    }

    fn detail(&self) -> Result<String, String> {
        progress_flow_detail(
            &self.state,
            ProgressFlowDetailInput {
                pty_id: "lead".into(),
                agent_id: "worker".into(),
                part: TextPart::Prompt,
            },
        )
        .map(|detail| detail.text)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        for entry in self.state.session_maps.sessions.iter() {
            let mut session = entry.value().lock();
            session._child.kill().unwrap();
            session._child.wait().unwrap();
        }
    }
}

#[test]
fn progress_detail_never_reads_a_newer_sibling_without_its_own_transcript() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let terminal = Terminal::new();
    let own = "11111111-1111-4111-8111-111111111111";
    let sibling = "22222222-2222-4222-8222-222222222222";
    let registry = terminal.config.join("sessions");
    std::fs::create_dir_all(&registry).unwrap();
    std::fs::write(
        registry.join(format!("{}.json", terminal.pid)),
        serde_json::to_vec(&serde_json::json!({
            "pid":terminal.pid, "sessionId":own, "cwd":terminal.cwd,
        }))
        .unwrap(),
    )
    .unwrap();
    terminal.transcript(sibling, "SIBLING conversation must stay private");
    assert_eq!(
        terminal.detail(),
        Err("not_bound: no exact Claude transcript binding for this terminal".into())
    );

    assert_eq!(
        crate::discussion::resolve_target(&terminal.state, "lead").err(),
        Some("no exact Claude transcript binding for this terminal".into())
    );
    let flow = progress_flow(
        &terminal.state,
        &terminal.cwd,
        ProgressFlowInput {
            pty_id: Some("lead".into()),
        },
    )
    .expect("an unbound terminal must not fail the project's flow");
    assert_eq!(
        serde_json::to_value(&flow).unwrap()["warnings"],
        serde_json::json!([
            "Terminal lead: exact Claude transcript not found, its subagents are not shown"
        ]),
    );

    terminal.transcript(own, "OWN conversation");
    terminal.transcript(sibling, "SIBLING conversation must stay private");
    assert_eq!(terminal.detail(), Ok("OWN conversation".into()));
    std::fs::remove_file(registry.join(format!("{}.json", terminal.pid))).unwrap();
    assert_eq!(
        terminal.detail(),
        Err("not_bound: no exact Claude transcript binding for this terminal".into())
    );
}

#[test]
fn progress_detail_follows_exact_uuid_after_cwd_moves() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let terminal = Terminal::new();
    let own = "29133862-167b-485a-b099-226992ade5cf";
    let foreign = "72ce7a0e-3306-499b-ae67-cc7ee346c5d5";
    let registry = terminal.config.join("sessions");
    std::fs::create_dir_all(&registry).unwrap();
    std::fs::write(
        registry.join(format!("{}.json", terminal.pid)),
        serde_json::to_vec(&serde_json::json!({
            "pid": terminal.pid, "sessionId": own, "cwd": terminal.cwd,
        }))
        .unwrap(),
    )
    .unwrap();
    terminal.transcript(own, "OWN parent from the start directory");
    let start_project = terminal.config.join("projects").join("-start-directory");
    std::fs::create_dir_all(&start_project).unwrap();
    std::fs::rename(
        terminal.project.join(format!("{own}.jsonl")),
        start_project.join(format!("{own}.jsonl")),
    )
    .unwrap();
    std::fs::rename(terminal.project.join(own), start_project.join(own)).unwrap();
    terminal.transcript(foreign, "FOREIGN newer conversation in current directory");
    assert_eq!(
        terminal.detail(),
        Ok("OWN parent from the start directory".into())
    );
    let source = crate::subagent_map::transcript_source(&terminal.state, "lead").unwrap();
    assert_eq!(
        source.parent_transcript,
        start_project.join(format!("{own}.jsonl"))
    );
    assert_eq!(
        source.subagents_dir,
        start_project.join(own).join("subagents")
    );
    let unbound = Terminal::new();
    let (_, session) = unbound.state.session_maps.sessions.remove("lead").unwrap();
    session.lock().cwd = Some(terminal.cwd.clone());
    session.lock().display_name = Some("Unbound tab".into());
    terminal
        .state
        .session_maps
        .sessions
        .insert("unbound".into(), session);
    let (_, snapshot) = unbound
        .state
        .session_maps
        .session_states
        .remove("lead")
        .unwrap();
    terminal
        .state
        .session_maps
        .session_states
        .insert("unbound".into(), snapshot);
    let project = super::super::service::project_of(&terminal.cwd).unwrap();
    let store = super::super::store::ProgressStore::open().unwrap();
    let journal = rusqlite::Connection::open(store.database_path()).unwrap();
    for id in ["lead", "unbound"] {
        journal
            .execute(
                "INSERT INTO entries (project, created_at_ms, kind, text, pty_id)
             VALUES (?1, 1, 'intent', 'Keep the journal', ?2)",
                rusqlite::params![project, id],
            )
            .unwrap();
    }
    let flow = progress_flow(
        &terminal.state,
        &terminal.cwd,
        ProgressFlowInput { pty_id: None },
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&flow).unwrap()["warnings"],
        serde_json::json!([
            "Unbound tab: exact Claude transcript not found, its subagents are not shown"
        ])
    );
    assert!(
        flow.participants
            .iter()
            .any(|lane| lane.id == "lead/worker")
    );
    assert_eq!(
        flow.events
            .iter()
            .filter(|event| event.kind == FlowEventKind::Intent)
            .map(|event| event.summary.as_str())
            .collect::<Vec<_>>(),
        vec!["Keep the journal", "Keep the journal"],
    );
    std::fs::remove_file(start_project.join(format!("{own}.jsonl"))).unwrap();
    assert_eq!(
        terminal.detail(),
        Err("not_bound: no exact Claude transcript binding for this terminal".into())
    );
}
