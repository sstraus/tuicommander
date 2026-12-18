use super::*;
use crate::mcp_http::mcp_transport::handle_mcp_tool_call;
use crate::workflows::catalog::DescriptorId;
use crate::workflows::run::neutral_execution::NeutralAttemptFence;

struct Fixture {
    state: Arc<AppState>,
    effect: NeutralEffect,
    request: Request,
    workspace: String,
    _config: impl_guard::Guard,
    _temp: tempfile::TempDir,
}

// Keep the override alive across the blocking spawn, as the managed launch tests do.
mod impl_guard {
    pub type Guard = Box<dyn std::any::Any>;
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let config = crate::config::set_config_dir_override(temp.path().join("config"));
        std::fs::create_dir(temp.path().join("checkout")).unwrap();
        let workspace = temp
            .path()
            .join("checkout")
            .canonical_path()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        crate::git_cli::git_cmd(Path::new(&workspace))
            .args(["init"])
            .run()
            .unwrap();
        crate::git_cli::git_cmd(Path::new(&workspace))
            .args([
                "-c",
                "user.name=Worker fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=",
                "commit",
                "--allow-empty",
                "-m",
                "seed",
            ])
            .run()
            .unwrap();
        let config_value = serde_json::from_value(json!({"launch_instructions":"", "agents":{"agy":{
            "run_configs":[{"name":"worker-fixture", "command":"/bin/sh", "args":["-c", "exec cat", "{prompt}"]}]
        }}})).unwrap();
        crate::config::save_agents_config(crate::config::AgentsConfig::default(), config_value)
            .unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let (_, _, fixture, _) = crate::workflows::run::neutral_execution_tests::fixture(6, false);
        let descriptor = crate::workflows::native_operation_catalog()
            .unwrap()
            .get(&DescriptorId {
                namespace: "native".into(),
                name: "agent.worker".into(),
                version: 1,
            })
            .unwrap()
            .clone();
        let inputs =
            serde_json::from_value(json!({"workspace":{"reference":"workspace","id":workspace},
            "run_config":"worker-fixture", "prompt":"Perform a test task", "name":"Visible worker",
            "idle_ms":1000,"overall_ms":20000}))
            .unwrap();
        let request = Request::parse(&inputs).unwrap();
        let invocation = NeutralInvocation {
            fence: NeutralAttemptFence {
                run: "worker-run".into(),
                execution: "root".into(),
                activation: 1,
                attempt: 1,
                scope: None,
            },
            descriptor: descriptor.clone(),
            publication: fixture.publication,
            instance: crate::workflows::catalog::ActivityInstance {
                descriptor: descriptor.id,
                config: Default::default(),
                execution_policy: "native".into(),
            },
            inputs,
            subject: None,
        };
        let preparation = prepare(&invocation).unwrap();
        let mut effect = NeutralEffect::prepare(invocation, preparation).unwrap();
        effect.dispatched = true;
        Self {
            state,
            effect,
            request,
            workspace,
            _config: Box::new(config),
            _temp: temp,
        }
    }

    async fn launch(&self, effect: &NeutralEffect) -> launch::WorkerReceipt {
        launch::launch_worker(
            &self.state,
            &effect.key.digest,
            launch::WorkerRun {
                id: effect.key.fence.run.clone(),
                project: self.workspace.clone(),
            },
            &self.request.profile,
            &self.workspace,
            &self.request.name,
            &self.request.prompt,
        )
        .await
        .unwrap();
        launch::worker_receipt(
            &self.state,
            &effect.key.digest,
            crate::db::retention::now_ms(),
            false,
        )
        .await
        .unwrap()
        .unwrap()
    }

    async fn send(&self, from: &str, attempt: &str, content: &str) -> Value {
        let protocol = format!("protocol-{from}");
        self.state
            .mcp
            .to_session
            .insert(protocol.clone(), from.into());
        handle_mcp_tool_call(
            &self.state,
            "127.0.0.1:0".parse().unwrap(),
            "agent",
            &json!({
                "action":"send", "to":format!("workflow-worker:{attempt}"), "message":content,
                "report":{"state":"ready","artifacts":["scout.md"]}
            }),
            Some(&protocol),
        )
        .await
    }
}

/// A TUIC restart keeps the launch journal but starts with empty live session
/// maps: the worker PTY died with the old process and left no exit code.
fn restarted(f: &Fixture) -> Arc<AppState> {
    let mut state = crate::state::tests_support::make_test_app_state();
    state.data_dir = f.state.data_dir.clone();
    Arc::new(state)
}

fn outcome(observed: EffectObservation) -> (String, Value, bool) {
    match observed.outcome {
        EffectOutcome::Completed {
            result: NeutralResult::Completed { outcome, outputs },
        } => (outcome, outputs["receipt"].clone(), observed.stopped),
        other => panic!("expected completed outcome, got {other:?}"),
    }
}

fn stop_effect(f: &Fixture, attempt: &str) -> NeutralEffect {
    let mut invocation = f.effect.invocation.clone();
    invocation.descriptor = crate::workflows::native_operation_catalog()
        .unwrap()
        .get(&DescriptorId {
            namespace: "native".into(),
            name: "agent.worker.stop".into(),
            version: 1,
        })
        .unwrap()
        .clone();
    invocation.instance.descriptor = invocation.descriptor.id.clone();
    invocation.fence.activation += 1;
    invocation.inputs = BTreeMap::from([("attempt".into(), json!(attempt))]);
    let preparation = prepare(&invocation).unwrap();
    let mut effect = NeutralEffect::prepare(invocation, preparation).unwrap();
    effect.dispatched = true;
    effect
}

fn assert_process_absent(pid: libc::pid_t) {
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
}

// Catches: the graph reports a stop on receipt or inventory removal alone; a
// crash before stop proof loses the report or launches a replacement attempt.
#[tokio::test]
async fn exact_worker_stop_proves_process_exit_and_replays_interrupted_stop() {
    use crate::workflows::run::{native_host::NativeHost, neutral_runtime::NeutralHost};

    let f = Fixture::new();
    let original = f.launch(&f.effect).await;
    let mut newer = f.effect.invocation.clone();
    newer.fence.attempt += 1;
    let newer = NeutralEffect::prepare(newer, f.effect.preparation.clone()).unwrap();
    let other = f.launch(&newer).await;
    let pid = |s: &str| {
        f.state
            .session_maps
            .sessions
            .get(s)
            .unwrap()
            .lock()
            ._child
            .process_id()
            .unwrap() as libc::pid_t
    };
    let original_pid = pid(&original.session_id);
    let other_pid = pid(&other.session_id);
    let attempt = &f.effect.key.digest;
    let report = f.send(&original.session_id, attempt, "scout report").await;
    assert_eq!(report["delivered"], true);

    let host = NativeHost::install(&f.state).unwrap();
    let effect = stop_effect(&f, attempt);
    let (port, receipt, stopped) = outcome(host.invoke_effect(effect.clone()).await.unwrap());
    assert_process_absent(original_pid);
    assert_eq!(port, "stopped");
    assert!(stopped && receipt["stopped"] == true);
    assert_eq!(receipt["attempt"], *attempt);
    assert_eq!(receipt["session_id"], original.session_id);
    assert_eq!(receipt["report"]["message_id"], report["message_id"]);
    assert_eq!(
        unsafe { libc::kill(other_pid, 0) },
        0,
        "the other attempt was not targeted"
    );

    let other_attempt = &newer.key.digest;
    let report = f
        .send(&other.session_id, other_attempt, "restart report")
        .await;
    assert_eq!(report["delivered"], true);
    // Crash window: seal the journal, but leave the real PTY running while
    // reopening its database without live inventory. Absence from the new map
    // must not be enough. Then model the original process actually going away.
    launch::worker_receipt(&f.state, other_attempt, other.started_ms, true)
        .await
        .unwrap();
    let restarted_state = restarted(&f);
    let restarted_host = NativeHost::install(&restarted_state).unwrap();
    assert_eq!(
        outcome(restarted_host.reconcile(effect).await.unwrap()).1,
        receipt
    );
    let interrupted = stop_effect(&f, other_attempt);
    let unproven = restarted_host.reconcile(interrupted.clone()).await;
    managed_launch::stop(&f.state, &other.session_id).unwrap();
    assert!(
        unproven.is_err(),
        "empty live inventory is not process proof"
    );
    assert_process_absent(other_pid);
    let (port, receipt, stopped) =
        outcome(restarted_host.reconcile(interrupted.clone()).await.unwrap());
    assert_eq!(port, "stopped");
    assert!(stopped);
    assert_eq!(receipt["session_id"], other.session_id);
    assert_eq!(receipt["report"]["message_id"], report["message_id"]);
    assert_eq!(
        outcome(restarted_host.reconcile(interrupted).await.unwrap()).1,
        receipt
    );
    assert!(
        restarted_state.session_maps.sessions.is_empty(),
        "no replacement"
    );
}

#[tokio::test]
async fn workflow_worker_launch_report_replays_and_old_attempt_cannot_settle_new() {
    let f = Fixture::new();
    let one = f.launch(&f.effect).await;
    assert!(one.live);
    assert_eq!(one.session_id, one.tuic_session);
    assert!(f.state.keep_open_sessions.contains(&one.session_id));
    let attempt = &f.effect.key.digest;
    let first = f.send(&one.tuic_session, attempt, "scout result").await;
    assert_eq!(first["delivered"], true, "{first}");
    let duplicate = f.send(&one.tuic_session, attempt, "must not replace").await;
    assert_eq!(first["message_id"], duplicate["message_id"]);
    let (port, receipt, stopped) = outcome(
        observe(
            &f.state,
            &f.effect,
            &f.request,
            Action::Observe,
            one.started_ms,
        )
        .await
        .unwrap(),
    );
    assert_eq!(port, "ready");
    assert_eq!(receipt["report"]["message"], "scout result");
    assert_eq!(receipt["report"]["report"]["artifacts"][0], "scout.md");
    assert!(!stopped, "typed result is not stop evidence");
    let artifact = &receipt["artifact"];
    let _host = super::super::native_host::NativeHost::install(&f.state).unwrap();
    let context = super::super::NativeContext::capture(
        &f.state,
        super::super::NativeCaller::Owner,
        Path::new(&f.workspace),
        Vec::new(),
    )
    .unwrap();
    std::fs::write(
        Path::new(&f.workspace).join("after-ready.txt"),
        "not reviewed",
    )
    .unwrap();
    super::super::check::git_output(Path::new(&f.workspace), &["add", "--", "after-ready.txt"])
        .unwrap();
    // The downstream verification boundary consumes the worker's actual receipt,
    // not a second invocation of the helper that produced that receipt.
    let error = context
        .verify(
            "downstream-check",
            artifact["commit"].as_str().unwrap(),
            artifact["tree"].as_str().unwrap(),
            &f._temp.path().join("downstream.sqlite3"),
            &f.effect.key.fence.run,
        )
        .unwrap_err();
    assert_eq!(error, "native artifact is stale");
    super::super::check::git_output(Path::new(&f.workspace), &["reset", "--", "after-ready.txt"])
        .unwrap();
    std::fs::remove_file(Path::new(&f.workspace).join("after-ready.txt")).unwrap();

    let mut invocation = f.effect.invocation.clone();
    invocation.fence.attempt += 1;
    let newer = NeutralEffect::prepare(invocation, f.effect.preparation.clone()).unwrap();
    let two = f.launch(&newer).await;
    let late = f.send(&one.tuic_session, &newer.key.digest, "stale").await;
    assert_eq!(
        late["error"],
        "report sender is not the bound workflow worker"
    );
    assert!(matches!(
        observe(
            &f.state,
            &newer,
            &f.request,
            Action::Observe,
            two.started_ms
        )
        .await
        .unwrap()
        .outcome,
        EffectOutcome::Pending { .. }
    ));
    for effect in [&f.effect, &newer] {
        assert!(
            observe(&f.state, effect, &f.request, Action::Cancel, two.started_ms)
                .await
                .unwrap()
                .stopped
        );
    }
    assert!(f.state.session_maps.sessions.is_empty());
}

#[tokio::test]
async fn workflow_worker_reconcile_never_launches_even_without_receipt() {
    let f = Fixture::new();
    let before = observe(
        &f.state,
        &f.effect,
        &f.request,
        Action::Observe,
        crate::db::retention::now_ms(),
    )
    .await
    .unwrap();
    // A missing receipt is an explicit lost outcome, never a launch retry.
    let (port, receipt, stopped) = outcome(before);
    assert!(stopped);
    assert_eq!(port, "lost");
    assert!(
        receipt["diagnostic"]
            .as_str()
            .unwrap()
            .contains("no matching session receipt")
    );
    assert!(f.state.session_maps.sessions.is_empty());
    let one = f.launch(&f.effect).await;
    let observed = observe(
        &f.state,
        &f.effect,
        &f.request,
        Action::Observe,
        one.started_ms,
    )
    .await
    .unwrap();
    assert!(
        matches!(observed.outcome, EffectOutcome::Pending { handle } if handle == one.session_id)
    );
    assert_eq!(f.state.session_maps.sessions.len(), 1);
    assert!(
        observe(
            &f.state,
            &f.effect,
            &f.request,
            Action::Cancel,
            one.started_ms
        )
        .await
        .unwrap()
        .stopped
    );
    assert!(!f.state.session_maps.sessions.contains_key(&one.session_id));
}

// Catches a profile refusal leaving no launch proof, pinning a terminal workspace,
// or a later saved profile turning a replay of that refusal into a new process.
#[tokio::test]
async fn workspace_release_retains_missing_profile_refusal_without_relaunch() {
    use super::super::neutral_execution::NeutralStatus;
    let mut f = Fixture::new();
    f.request.profile = "missing-worker-profile".into();
    let first = f.launch(&f.effect).await;
    assert!(first.not_started && !first.live);
    assert!(f.state.session_maps.sessions.is_empty());
    let observed = observe(
        &f.state,
        &f.effect,
        &f.request,
        Action::Observe,
        crate::db::retention::now_ms(),
    )
    .await
    .unwrap();
    assert!(observed.stopped);
    assert!(matches!(
        &observed.outcome,
        EffectOutcome::Completed { result: NeutralResult::Failed { diagnostic } }
            if diagnostic.contains("managed worker launch did not start")
    ));
    let (_dir, _owner, mut run, _) =
        crate::workflows::run::neutral_execution_tests::fixture(30, false);
    run.run.id = f.effect.key.fence.run.clone();
    let mut effect = f.effect.clone();
    effect.observation = Some(observed);
    run.effects.insert(effect.key.digest.clone(), effect);
    assert!(release_workspace(&f.state, &run).await.is_err());
    run.status = NeutralStatus::Cancelled;
    let released = release_workspace(&f.state, &run).await.unwrap();
    assert_eq!(released["released"], true);
    assert_eq!(released["workers"][0]["attempt"], f.effect.key.digest);
    assert_eq!(released["workers"][0]["session_id"], first.session_id);
    assert_eq!(released["workers"][0]["stopped"], true);

    let before = crate::config::load_agents_config();
    let mut after = before.clone();
    after.agents.get_mut("agy").unwrap().run_configs[0].name = f.request.profile.clone();
    crate::config::save_agents_config(before, after).unwrap();
    let replay = f.launch(&f.effect).await;
    assert_eq!(replay.session_id, first.session_id);
    assert!(replay.not_started && !replay.live);
    assert!(f.state.session_maps.sessions.is_empty());
    assert_eq!(
        release_workspace(&restarted(&f), &run).await.unwrap(),
        released
    );

    run.run.id = "foreign-run".into();
    assert!(release_workspace(&f.state, &run).await.is_err());
    assert!(
        launch::stop_worker(&f.state, &f.effect.key.fence.run, &"0".repeat(64))
            .await
            .unwrap()
            .is_none()
    );
}

// Catches: terminal status or missing live inventory being used as exit proof.
#[tokio::test]
async fn workspace_release_requires_exact_worker_exit_receipts() {
    use super::super::neutral_execution::NeutralStatus;
    let f = Fixture::new();
    let (_dir, _owner, mut run, _) =
        crate::workflows::run::neutral_execution_tests::fixture(30, false);
    run.run.id = f.effect.key.fence.run.clone();
    run.effects
        .insert(f.effect.key.digest.clone(), f.effect.clone());

    let worker = f.launch(&f.effect).await;
    assert!(release_workspace(&f.state, &run).await.is_err());
    assert!(
        f.state
            .session_maps
            .sessions
            .contains_key(&worker.session_id)
    );
    run.status = NeutralStatus::Cancelled;
    let mut comment = f.effect.clone();
    comment.key.digest = "b".repeat(64);
    comment.invocation.descriptor.handler.name = "native.issue.effect".into();
    comment.observation = Some(EffectObservation {
        stopped: true,
        outcome: EffectOutcome::Completed {
            result: NeutralResult::Completed {
                outcome: "ok".into(),
                outputs: Default::default(),
            },
        },
    });
    run.effects
        .insert(comment.key.digest.clone(), comment.clone());
    let receipt = release_workspace(&f.state, &run).await.unwrap();
    assert_eq!(receipt["run_id"], f.effect.key.fence.run);
    assert_eq!(receipt["released"], true);
    assert_eq!(receipt["workers"][0]["attempt"], f.effect.key.digest);
    assert_eq!(receipt["workers"][0]["session_id"], worker.session_id);
    assert_eq!(receipt["workers"][0]["stopped"], true);
    assert_eq!(release_workspace(&f.state, &run).await.unwrap(), receipt);

    for observation in [
        EffectObservation {
            stopped: false,
            outcome: EffectOutcome::Pending {
                handle: "live".into(),
            },
        },
        EffectObservation {
            stopped: true,
            outcome: EffectOutcome::Uncertain {
                diagnostic: "lost reply".into(),
            },
        },
    ] {
        run.effects
            .get_mut(&comment.key.digest)
            .unwrap()
            .observation = Some(observation);
        assert!(release_workspace(&f.state, &run).await.is_err());
    }
    run.effects.remove(&comment.key.digest);
    run.run.id = "another-run".into();
    assert!(release_workspace(&f.state, &run).await.is_err());
}

#[tokio::test]
async fn workflow_worker_exit_without_report_has_its_own_port() {
    let f = Fixture::new();
    let one = f.launch(&f.effect).await;
    managed_launch::stop(&f.state, &one.session_id).unwrap();
    let now = crate::db::retention::now_ms();
    // TEST-CHANGE: the first observation after exit used to stay Pending for an
    // exit_ms grace. The report commits in the MCP handler before the worker can
    // exit, so an exited worker without a report has none to wait for.
    let (port, receipt, stopped) = outcome(
        observe(&f.state, &f.effect, &f.request, Action::Observe, now)
            .await
            .unwrap(),
    );
    assert_eq!(port, "exit_without_report");
    assert!(receipt["report"].is_null() && stopped);
}

#[tokio::test]
async fn workflow_worker_idle_without_report_does_not_succeed_or_keep_running() {
    let f = Fixture::new();
    let one = f.launch(&f.effect).await;
    // Supply the same shell-state observation that the PTY publishes. The
    // production projection, not a hand-set derived label, determines idle.
    f.state
        .session_maps
        .session_states
        .entry(one.session_id.clone())
        .or_default()
        .agent_type = Some("agy".into());
    f.state.session_maps.shell_states.insert(
        one.session_id.clone(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_IDLE),
    );
    let now = crate::db::retention::now_ms();
    let result = observe(&f.state, &f.effect, &f.request, Action::Observe, now)
        .await
        .unwrap();
    assert!(matches!(result.outcome, EffectOutcome::Pending { .. }));
    let (port, receipt, stopped) = outcome(
        observe(&f.state, &f.effect, &f.request, Action::Observe, now + 1000)
            .await
            .unwrap(),
    );
    assert_eq!(port, "idle_without_report");
    assert!(receipt["report"].is_null() && stopped);
    assert!(!f.state.session_maps.sessions.contains_key(&one.session_id));
}

/// Catches: after a TUIC restart the operator declines the uncertain worker, but
/// observe refuses to settle without live inventory, so abandon never ends the
/// activity and the run waits for its deadline while the actor polls every tick.
#[tokio::test]
async fn workflow_worker_abandon_after_restart_settles_without_live_inventory() {
    let f = Fixture::new();
    let one = f.launch(&f.effect).await;
    let restarted = restarted(&f);
    let mut effect = f.effect.clone();
    effect.observation = Some(EffectObservation {
        outcome: EffectOutcome::Uncertain {
            diagnostic: "workflow worker session is not in live inventory".into(),
        },
        stopped: false,
    });
    effect.answer = Some(false);
    let observed = observe(
        &restarted,
        &effect,
        &f.request,
        Action::Observe,
        one.started_ms,
    )
    .await;
    managed_launch::stop(&f.state, &one.session_id).unwrap();
    let observed = observed.expect("abandon after restart must settle the activity");
    assert!(observed.stopped);
    assert!(restarted.session_maps.sessions.is_empty(), "no replacement");
}

/// Catches: an adopted worker that died with the previous TUIC process reaches
/// overall_timeout with stopped=false, so its resources are never released and
/// the ended run keeps reconciling it every 500 ms.
#[tokio::test]
async fn workflow_worker_timeout_after_restart_releases_the_activity() {
    let f = Fixture::new();
    let one = f.launch(&f.effect).await;
    let restarted = restarted(&f);
    let mut effect = f.effect.clone();
    effect.answer = Some(true);
    let observed = observe(
        &restarted,
        &effect,
        &f.request,
        Action::Observe,
        one.started_ms + f.request.overall_ms,
    )
    .await;
    managed_launch::stop(&f.state, &one.session_id).unwrap();
    let (port, receipt, stopped) = outcome(observed.unwrap());
    assert_eq!(port, "overall_timeout");
    assert!(receipt["report"].is_null());
    assert!(
        stopped,
        "a worker absent after restart holds nothing to stop"
    );
}

// Catches a worker waiting for input/error burning its one-hour overall budget,
// and restart recovery silently failing or launching a second session.
#[tokio::test]
async fn worker_attention_and_restart_have_typed_outcomes_without_relaunch() {
    for (state_name, expected) in [("awaiting_input", "needs_input"), ("error", "agent_error")] {
        let mut f = Fixture::new();
        f.request.overall_ms = 3_600_000;
        let worker = f.launch(&f.effect).await;
        {
            let mut state = f
                .state
                .session_maps
                .session_states
                .entry(worker.session_id.clone())
                .or_default();
            state.agent_type = Some("agy".into());
            state.awaiting_input = state_name == "awaiting_input";
            if state_name == "error" {
                state.agent_error = true;
            }
        }
        let now = crate::db::retention::now_ms();
        assert!(matches!(
            observe(&f.state, &f.effect, &f.request, Action::Observe, now)
                .await
                .unwrap()
                .outcome,
            EffectOutcome::Pending { .. }
        ));
        let (port, _, stopped) = outcome(
            observe(
                &f.state,
                &f.effect,
                &f.request,
                Action::Observe,
                now + f.request.idle_ms,
            )
            .await
            .unwrap(),
        );
        assert_eq!(port, expected);
        assert!(stopped);
        assert!(f.state.session_maps.sessions.is_empty());
    }
    let f = Fixture::new();
    let worker = f.launch(&f.effect).await;
    let recovered = restarted(&f);
    let result = observe(
        &recovered,
        &f.effect,
        &f.request,
        Action::Observe,
        worker.started_ms,
    )
    .await
    .unwrap();
    managed_launch::stop(&f.state, &worker.session_id).unwrap();
    assert_eq!(outcome(result).0, "lost");
    assert!(recovered.session_maps.sessions.is_empty());
}
