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
        let workspace = temp
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        crate::git_cli::git_cmd(Path::new(&workspace))
            .args(["init"])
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
    // TEST-CHANGE: a missing receipt used to be an error that raised an
    // adopt/abandon question; that choice could not change the result, so
    // observe now fails the activity as a lost worker without a launch.
    assert!(before.stopped);
    assert!(matches!(
        &before.outcome,
        EffectOutcome::Completed { result: NeutralResult::Failed { diagnostic } }
            if diagnostic.contains("no matching session receipt")
    ));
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
