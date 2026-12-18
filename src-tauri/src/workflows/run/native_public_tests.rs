use super::super::check::git_output;
use super::super::native_test_support::Fixture;
use super::super::{NativeCaller, NativeContext};
use crate::agent_capabilities::CapabilitySet;
use crate::workflows::neutral_api::model::NeutralAction;
use serde_json::json;

use super::native_public_support::{answer, attach, call, commit_request, ready, request};
// Catches: public start never binds its authenticated owner, or Answer bypasses
// exact question ownership before the real approved commit service executes.
#[tokio::test]
async fn native_public_owner_start_and_exact_answer_execute_reviewed_commit() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut f = Fixture::new();
    attach(&f);
    f.context = NativeContext::capture(
        &f.state,
        NativeCaller::Owner,
        f.context.workspace_path(),
        vec![],
    )
    .unwrap();
    let path = f.context.workspace_path().to_owned();
    let base = git_output(&path, &["rev-parse", "HEAD"]).unwrap();
    std::fs::write(path.join("artifact.txt"), "public candidate").unwrap();
    git_output(&path, &["add", "."]).unwrap();
    let tree = git_output(&path, &["write-tree"]).unwrap();
    let review = super::super::native_review_tests::reviewed(
        &f,
        crate::workflows::review_verdict::CodeVerdict::Pass,
    )
    .await;
    let request = request(
        &f,
        "commit.create",
        json!({"parent":base,"tree":tree,"message":"public candidate","review":review}),
    );
    assert!(
        call(
            &f,
            NeutralAction::Start {
                request: request.clone()
            },
            None
        )
        .unwrap_err()
        .contains("authenticated backend caller")
    );
    let run = call(
        &f,
        NeutralAction::Start { request },
        Some(NativeCaller::Owner),
    )
    .unwrap();
    let run = ready(&f, run);
    let waiting = f.dispatch(&run).await;
    assert!(
        call(&f, answer(&waiting, 1), None)
            .unwrap_err()
            .contains("authenticated owner")
    );
    assert!(call(&f, answer(&waiting, 2), Some(NativeCaller::Owner)).is_err());
    let approved = call(&f, answer(&waiting, 1), Some(NativeCaller::Owner)).unwrap();
    let finished = f.dispatch(&approved).await;
    assert!(
        finished.effects.values().next().unwrap().settled(),
        "{finished:?}"
    );
    assert_ne!(git_output(&path, &["rev-parse", "HEAD"]).unwrap(), base);
    assert_eq!(
        git_output(&path, &["show", "HEAD:artifact.txt"]).unwrap(),
        "public candidate"
    );
}

// Catches: exact retries replacing caller/ceiling, a later capability upgrade
// widening captured rights, revoked Operator answers, or Owner losing recovery.
#[tokio::test]
async fn native_public_retry_preserves_caller_ceiling_and_answer_rechecks_operator() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let f = Fixture::new();
    attach(&f);
    let request = request(&f, "commit.create", commit_request());
    let run = call(
        &f,
        NeutralAction::Start {
            request: request.clone(),
        },
        Some(NativeCaller::Agent("trusted".into())),
    )
    .unwrap();
    let run = ready(&f, run);
    let waiting = f.dispatch(&run).await;
    f.state.agent_capabilities.insert(
        "trusted".into(),
        CapabilitySet::from_spawn_arg(&json!(["operator"])).unwrap(),
    );
    call(
        &f,
        NeutralAction::Start {
            request: request.clone(),
        },
        Some(NativeCaller::Agent("trusted".into())),
    )
    .unwrap();
    assert!(
        call(
            &f,
            answer(&waiting, 1),
            Some(NativeCaller::Agent("trusted".into()))
        )
        .unwrap_err()
        .contains("operator")
    );
    for caller in [NativeCaller::Owner, NativeCaller::Agent("other".into())] {
        assert!(
            call(
                &f,
                NeutralAction::Start {
                    request: request.clone()
                },
                Some(caller)
            )
            .unwrap_err()
            .contains("different trusted binding")
        );
    }
    let mut operator_request = request.clone();
    operator_request.request_id = "operator-start".into();
    let operator_run = call(
        &f,
        NeutralAction::Start {
            request: operator_request,
        },
        Some(NativeCaller::Agent("trusted".into())),
    )
    .unwrap();
    let operator_run = ready(&f, operator_run);
    let operator_waiting = f.dispatch(&operator_run).await;
    call(
        &f,
        answer(&operator_waiting, 1),
        Some(NativeCaller::Agent("trusted".into())),
    )
    .unwrap();
    let mut missing_request = request.clone();
    missing_request.request_id = "missing-agent".into();
    assert!(
        call(
            &f,
            NeutralAction::Start {
                request: missing_request
            },
            Some(NativeCaller::Agent("missing".into()))
        )
        .unwrap_err()
        .contains("no backend capability binding")
    );
    f.state.agent_capabilities.remove("trusted");
    assert!(
        call(
            &f,
            NeutralAction::Start { request },
            Some(NativeCaller::Agent("trusted".into()))
        )
        .unwrap_err()
        .contains("revoked")
    );
    assert!(
        call(
            &f,
            answer(&waiting, 1),
            Some(NativeCaller::Agent("trusted".into()))
        )
        .is_err()
    );
    call(&f, answer(&waiting, 1), Some(NativeCaller::Owner)).unwrap();
}

// Catches: an API-started run parking after the executor and host restart on the
// same database unless the original start is sent again.
#[tokio::test]
async fn native_public_start_continues_after_restart_without_repeated_start() {
    use super::super::native_host::NativeHost;
    use super::super::neutral_execution::NeutralStatus;
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let f = Fixture::new();
    attach(&f);
    let start = request(&f, "workspace.pin", json!({}));
    // No yield between the synchronous service call and releasing the owner:
    // its queued actor cannot dispatch before this simulated process shutdown.
    let run = call(
        &f,
        NeutralAction::Start { request: start },
        Some(NativeCaller::Owner),
    )
    .unwrap();
    let db = f.owner.store.database_path().to_path_buf();
    let Fixture {
        state,
        host,
        context: _,
        owner,
        dir,
    } = f;
    state.workflow_runtime.owner.lock().take();
    drop(host);
    drop(owner);
    let restarted = super::RuntimeOwner::acquire_after_shutdown(&db)
        .await
        .unwrap();
    let host = NativeHost::install(&state).unwrap();
    restarted.neutral_host(host.clone());
    *restarted.state.lock() = std::sync::Arc::downgrade(&state);
    *state.workflow_runtime.owner.lock() = Some(restarted.clone());
    let id = run.run.id;
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        state.workflow_runtime.wake(&id);
        loop {
            let changed = restarted.neutral_effect_updates.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let snapshot = restarted.store.neutral_execution(&id).unwrap();
            if snapshot.status != NeutralStatus::Running {
                assert!(
                    matches!(snapshot.status, NeutralStatus::Completed { .. }),
                    "{snapshot:?}"
                );
                assert_eq!(snapshot.effects.len(), 1);
                break;
            }
            changed.await;
        }
    })
    .await
    .expect("rebound API run finishes without a repeated start");
    assert!(super::super::neutral_runtime::NeutralHost::bound(
        host.as_ref(),
        &id
    ));
    state.workflow_runtime.owner.lock().take();
    drop(restarted);
    drop(dir);
}

// Catches: Automation start loses authenticated native provenance, or Stop
// cancels another run instead of its retained Workflow binding.
#[tokio::test]
async fn automation_workflow_target_starts_with_owner_and_cancels_exact_run() {
    use super::super::{RunStore, neutral_execution::NeutralStatus, runtime::RuntimeOwner};
    use crate::automations::{
        dispatcher::LaunchRequest, model::AutomationTarget, run::TargetBinding, targets,
    };
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut f = Fixture::new();
    f.owner = RuntimeOwner::acquire(&crate::db::path(crate::db::WORKFLOW_RUNS_DB)).unwrap();
    f.owner.neutral_host(f.host.clone());
    attach(&f);
    // This native fixture waits for explicit permission; no command is approved.
    let saved = request(&f, "commit.create", commit_request());
    let binding = targets::launch(
        &f.state,
        &LaunchRequest {
            target: AutomationTarget::Workflow {
                publication: saved.publication,
                inputs: saved.inputs,
                subject: saved.subject,
            },
            max_duration_secs: 60,
            run_id: "saved-workflow-automation".into(),
            name: "Workflow automation".into(),
            run_config: String::new(),
            workspace: f.context.workspace_path().to_string_lossy().into(),
            prompt: String::new(),
        },
    )
    .await
    .unwrap();
    let TargetBinding::Workflow { project, run_id } = &binding else {
        panic!("Workflow binding required")
    };
    assert_eq!(project, f.context.workspace_path().to_str().unwrap());
    let running = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let run = RunStore::open().unwrap().neutral_execution(run_id).unwrap();
            assert_eq!(run.status, NeutralStatus::Running, "{run:?}");
            if run.effects.values().any(|effect| !effect.dispatched) {
                break run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("native fixture must reach its unanswered permission");
    assert_eq!(
        running.run.request.request_id,
        "automation:saved-workflow-automation"
    );
    let state = f.state.clone();
    let stop_binding = binding.clone();
    tokio::task::spawn_blocking(move || targets::stop(&state, &stop_binding))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        RunStore::open()
            .unwrap()
            .neutral_execution(run_id)
            .unwrap()
            .status,
        NeutralStatus::Cancelled
    );
    let state = f.state.clone();
    tokio::task::spawn_blocking(move || targets::stop(&state, &binding))
        .await
        .unwrap()
        .unwrap();
}
