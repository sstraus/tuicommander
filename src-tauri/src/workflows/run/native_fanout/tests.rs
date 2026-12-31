use super::super::neutral_execution::NeutralStatus;
use super::super::neutral_runtime::NeutralHost;
use super::super::{native_test_support::Fixture, neutral_execution_tests::step};
use super::*;
use crate::workflows::catalog::{ActivityInstance, DescriptorId, ValueType};
use crate::workflows::data_binding::DataSource;
use crate::workflows::fork_scope::{BranchContract, ForkContract};
use crate::workflows::neutral_control::{ControlGraph, ControlNode};
use crate::workflows::neutral_host::NeutralCatalogHost;
use std::collections::BTreeSet;

fn constant(value: Value) -> DataSource {
    DataSource::Constant { value }
}
fn projection(activity: usize, pointer: &str, value_type: ValueType) -> DataSource {
    DataSource::Projection {
        from: Box::new(DataSource::ActivityOutput {
            activity,
            field: "receipt".into(),
        }),
        pointer: pointer.into(),
        value_type,
    }
}
fn integration(activity: usize) -> BTreeMap<String, DataSource> {
    BTreeMap::from([(
        "request".into(),
        DataSource::Object {
            fields: BTreeMap::from([(
                "attempt".into(),
                projection(activity, "/attempt", ValueType::String),
            )]),
        },
    )])
}

/// The graph, not the native adapter, chooses correction. Only the conflict
/// receipt supplies the correction checkout; the other owner is not relaunched.
fn graph(d: &mut crate::workflows::neutral_publication::NeutralDefinition) {
    d.instances = [
        "worker.workspace",
        "worker.workspace",
        "agent.worker",
        "agent.worker",
        "worker.integrate",
        "worker.integrate",
        "agent.worker",
        "worker.integrate",
    ]
    .into_iter()
    .map(|name| ActivityInstance {
        descriptor: DescriptorId {
            namespace: "native".into(),
            name: name.into(),
            version: if name == "agent.worker" { 2 } else { 1 },
        },
        config: Default::default(),
        execution_policy: "native".into(),
    })
    .collect();
    d.input_bindings.insert(
        1,
        BTreeMap::from([("request".into(), constant(json!({"owner":"second"})))]),
    );
    for (activity, producer, name) in [(2, 0, "first"), (3, 1, "second"), (6, 5, "correction")] {
        d.input_bindings.insert(
            activity,
            BTreeMap::from([
                (
                    "workspace".into(),
                    projection(producer, "/workspace", ValueType::WorkspaceReference),
                ),
                ("run_config".into(), constant(json!("fanout-fixture"))),
                ("name".into(), constant(json!(name))),
                ("prompt".into(), constant(json!(name))),
                ("idle_ms".into(), constant(json!(60000))),
                ("overall_ms".into(), constant(json!(120000))),
                ("stop_on_report".into(), constant(json!(true))),
            ]),
        );
    }
    d.input_bindings.insert(4, integration(2));
    d.input_bindings.insert(5, integration(3));
    d.input_bindings.insert(7, integration(6));
    d.forks.insert(
        "workers".into(),
        ForkContract {
            max_concurrency: 2,
            branches: BTreeMap::from([
                (
                    "first".into(),
                    BranchContract {
                        activity: 2,
                        required: true,
                    },
                ),
                (
                    "second".into(),
                    BranchContract {
                        activity: 3,
                        required: true,
                    },
                ),
            ]),
        },
    );
    d.outcomes = BTreeSet::from(["done".into(), "failed".into()]);
    d.control = ControlGraph {
        nodes: BTreeMap::from([
            ("start".into(), ControlNode::Start),
            (
                "allocate_first".into(),
                ControlNode::Activity { activity: 0 },
            ),
            (
                "allocate_second".into(),
                ControlNode::Activity { activity: 1 },
            ),
            (
                "workers".into(),
                ControlNode::Fork {
                    scope: "workers".into(),
                },
            ),
            ("merge_first".into(), ControlNode::Activity { activity: 4 }),
            ("merge_second".into(), ControlNode::Activity { activity: 5 }),
            (
                "correct_owner".into(),
                ControlNode::Activity { activity: 6 },
            ),
            (
                "merge_correction".into(),
                ControlNode::Activity { activity: 7 },
            ),
            (
                "done".into(),
                ControlNode::End {
                    outcome: "done".into(),
                },
            ),
            (
                "failed".into(),
                ControlNode::End {
                    outcome: "failed".into(),
                },
            ),
        ]),
        edges: BTreeMap::from([
            (
                "start".into(),
                BTreeMap::from([("next".into(), "allocate_first".into())]),
            ),
            (
                "allocate_first".into(),
                BTreeMap::from([
                    ("ok".into(), "allocate_second".into()),
                    ("uncertain".into(), "failed".into()),
                ]),
            ),
            (
                "allocate_second".into(),
                BTreeMap::from([
                    ("ok".into(), "workers".into()),
                    ("uncertain".into(), "failed".into()),
                ]),
            ),
            (
                "workers".into(),
                BTreeMap::from([
                    ("complete".into(), "merge_first".into()),
                    ("blocked".into(), "failed".into()),
                ]),
            ),
            (
                "merge_first".into(),
                BTreeMap::from([
                    ("merged".into(), "merge_second".into()),
                    ("conflict".into(), "failed".into()),
                    ("uncertain".into(), "failed".into()),
                ]),
            ),
            (
                "merge_second".into(),
                BTreeMap::from([
                    ("merged".into(), "done".into()),
                    ("conflict".into(), "correct_owner".into()),
                    ("uncertain".into(), "failed".into()),
                ]),
            ),
            (
                "correct_owner".into(),
                [
                    "ready",
                    "blocked",
                    "failed",
                    "exit_without_report",
                    "idle_without_report",
                    "overall_timeout",
                    "needs_input",
                    "agent_error",
                    "lost",
                ]
                .into_iter()
                .map(|port| {
                    (
                        port.into(),
                        if port == "ready" {
                            "merge_correction"
                        } else {
                            "failed"
                        }
                        .into(),
                    )
                })
                .collect(),
            ),
            (
                "merge_correction".into(),
                BTreeMap::from([
                    ("merged".into(), "done".into()),
                    ("conflict".into(), "failed".into()),
                    ("uncertain".into(), "failed".into()),
                ]),
            ),
        ]),
    };
}

fn completed_receipt(effect: &NeutralEffect) -> Option<(&str, &Value)> {
    match &effect.observation.as_ref()?.outcome {
        EffectOutcome::Completed {
            result: NeutralResult::Completed { outcome, outputs },
        } => Some((outcome, &outputs["receipt"])),
        _ => None,
    }
}

async fn report(f: &Fixture, effect: &NeutralEffect, conflict: bool, project: &Path) {
    let r = super::super::native_worker::Request::parse(&effect.invocation.inputs).unwrap();
    let path = Path::new(&r.workspace_id);
    if r.name == "correction" {
        let owner = allocation_for(&f.owner.store, &effect.key.fence.run, &r.workspace_id)
            .unwrap()
            .unwrap();
        assert_eq!(
            owner.owner, "second",
            "catches re-dispatch of the wrong conflict owner"
        );
        let story = clean_artifact(project).unwrap().0;
        assert!(git_output(path, &["merge", "--no-edit", &story]).is_err());
        for file in ["a.txt", "b.txt"] {
            std::fs::write(path.join(file), "resolved\n").unwrap();
        }
    } else if conflict {
        for file in ["a.txt", "b.txt"] {
            std::fs::write(path.join(file), format!("{}\n", r.name)).unwrap();
        }
    } else {
        std::fs::write(
            path.join(format!("{}.txt", r.name)),
            format!("{}\n", r.name),
        )
        .unwrap();
    }
    git_output(path, &["add", "."]).unwrap();
    git_output(path, &["commit", "-m", "worker change"]).unwrap();
    let receipt = launch::worker_receipt(
        &f.state,
        &effect.key.digest,
        super::super::store::now_ms(),
        false,
    )
    .await
    .unwrap()
    .unwrap();
    let protocol = format!("protocol-{}", receipt.session_id);
    f.state
        .mcp
        .to_session
        .insert(protocol.clone(), receipt.session_id);
    let sent = crate::mcp_http::mcp_transport::handle_mcp_tool_call(
        &f.state, "127.0.0.1:0".parse().unwrap(), "agent",
        &json!({"action":"send", "to":format!("workflow-worker:{}", effect.key.digest), "message":"committed", "report":{"state":"ready"}}), Some(&protocol),
    ).await;
    assert_eq!(sent["delivered"], true, "{sent}");
    let observed = f.host.reconcile(effect.clone()).await.unwrap();
    assert!(
        observed.stopped,
        "a ready report must produce exact stop proof before freeing its slot"
    );
    f.owner
        .neutral_effect_command(
            &effect.key.fence.run,
            super::super::neutral_effects::EffectCommand::Observe {
                key: effect.key.clone(),
                observation: observed,
            },
        )
        .unwrap();
}

// Catches: the last merge losing an earlier worker, generic conflict errors,
// wrong owner correction, report-based lease release, duplicate effects after
// restart, and unsafe or invisible terminal checkout cleanup. The detached case
// also catches a worker checkout that starts from the HEAD of the main checkout.
#[tokio::test]
async fn worker_fanout_integrates_disjoint_changes_and_routes_conflicts() {
    // Catches: rejecting opaque owner labels despite never using them as paths.
    for owner in ["担当 / worker".to_owned(), "worker".repeat(30)] {
        assert!(
            validate(
                WORKSPACE,
                &BTreeMap::from([("request".into(), json!({"owner": owner}))]),
            )
            .is_ok()
        );
    }
    assert!(
        validate(
            WORKSPACE,
            &BTreeMap::from([("request".into(), json!({"owner": ""}))]),
        )
        .is_err()
    );
    for (k, conflict, detached) in [(1, false, true), (2, true, false)] {
        let mut f = Fixture::new();
        let _config = crate::config::set_config_dir_override(f.dir.path().join("config"));
        let main = f.context.workspace_path().to_owned();
        let mut project = main.clone();
        git_output(&project, &["branch", "master"]).unwrap();
        for file in ["a.txt", "b.txt"] {
            std::fs::write(project.join(file), "seed\n").unwrap();
        }
        git_output(&project, &["add", "."]).unwrap();
        git_output(&project, &["commit", "-m", "conflict base"]).unwrap();
        let main_head = clean_artifact(&main).unwrap().0;
        if detached {
            // The checkout that a factory prepares for a run, one commit ahead.
            project = f.dir.path().join("run");
            let run = project.to_string_lossy();
            git_output(&main, &["worktree", "add", "--detach", &run, "HEAD"]).unwrap();
            std::fs::write(project.join("run.txt"), "run\n").unwrap();
            git_output(&project, &["add", "."]).unwrap();
            git_output(&project, &["commit", "-m", "run base"]).unwrap();
        }
        let run_head = clean_artifact(&project).unwrap().0;
        f.context = super::super::NativeContext::capture(
            &f.state,
            super::super::NativeCaller::Owner,
            &project,
            vec![],
        )
        .unwrap();
        project = f.context.workspace_path().to_owned();
        // Keep the worker PTY alive until report() sends as its registered peer.
        let (command, args) = if cfg!(windows) {
            ("cmd.exe", vec!["/D", "/K", "rem", "{prompt}"])
        } else {
            ("/bin/sh", vec!["-c", "exec cat", "{prompt}"])
        };
        crate::config::save_agents_config(
            crate::config::AgentsConfig::default(),
            serde_json::from_value(json!({"launch_instructions":"", "agents":{"agy":{
                "run_configs":[{"name":"fanout-fixture", "command":command, "args":args}]
            }}}))
            .unwrap(),
        )
        .unwrap();
        let template = f.start_custom("worker.workspace", json!({"owner":"first"}), graph);
        let workflows =
            crate::workflows::WorkflowStore::open_at(&f.dir.path().join("fanout.sqlite3")).unwrap();
        let catalog = f.host.catalog(&project.to_string_lossy()).unwrap();
        let publication = super::super::native_test_support::publish_native_fixture(
            &workflows,
            f.host.as_ref(),
            &catalog,
            &project.to_string_lossy(),
            "fanout",
            0,
            template.publication.definition.clone(),
        )
        .unwrap();
        let started = f
            .owner
            .start_neutral(
                &workflows,
                &super::super::neutral::NeutralStartRequest {
                    publication: crate::workflows::neutral_publication::PublicationRef {
                        project: publication.project,
                        id: publication.id,
                        revision: publication.revision,
                    },
                    request_id: "fanout".into(),
                    inputs: BTreeMap::from([("request".into(), json!({"owner":"first"}))]),
                    subject: template.run.request.subject.clone(),
                    handoff: Default::default(),
                    limits: super::super::neutral::NeutralLimits {
                        max_activations: 40,
                        max_concurrency: k,
                        max_duration_ms: 300000,
                        effect_quotas: Default::default(),
                    },
                },
                &catalog,
                &f.host.registry().available_handlers(),
            )
            .unwrap();
        f.host
            .bind_run(&f.owner.store, &started.id, f.context.clone())
            .unwrap();
        let mut run = f.owner.store.neutral_execution(&started.id).unwrap();
        let mut reported = BTreeSet::new();
        let mut peak = 0;
        let mut checked_restart = false;
        for tick in 0..200 {
            run = step(
                &f.owner,
                &run,
                &format!("step-{tick}"),
                super::super::store::now_ms(),
            );
            run = f.dispatch(&run).await;
            let live = f.state.session_maps.sessions.len();
            peak = peak.max(live);
            assert!(
                live <= k as usize,
                "catches releasing the lease before process exit"
            );
            let workers: Vec<_> = run
                .effects
                .values()
                .filter(|e| super::super::native_worker::owns(e) && e.dispatched)
                .cloned()
                .collect();
            if !checked_restart && live == k as usize {
                let mut restarted = crate::state::tests_support::make_test_app_state();
                restarted.data_dir = f.state.data_dir.clone();
                let restarted = std::sync::Arc::new(restarted);
                for worker in &workers {
                    let request =
                        super::super::native_worker::Request::parse(&worker.invocation.inputs)
                            .unwrap();
                    let observed = super::super::native_worker::observe(
                        &restarted,
                        worker,
                        &request,
                        super::super::native_worker::Action::Observe,
                        super::super::store::now_ms(),
                    )
                    .await
                    .unwrap();
                    assert_eq!(
                        completed_receipt_for(observed).0,
                        "lost",
                        "unfinished worker recovery must be typed, never a launch"
                    );
                }
                assert!(
                    restarted.session_maps.sessions.is_empty(),
                    "restart must not duplicate workers"
                );
                assert_eq!(f.state.session_maps.sessions.len(), live);
                checked_restart = true;
            }
            for worker in &workers {
                if reported.contains(&worker.key.digest) {
                    continue;
                }
                let request =
                    super::super::native_worker::Request::parse(&worker.invocation.inputs).unwrap();
                if live == k as usize || workers.len() >= 2 || request.name == "correction" {
                    report(&f, worker, conflict, &project).await;
                    reported.insert(worker.key.digest.clone());
                }
            }
            run = f.owner.store.neutral_execution(&run.run.id).unwrap();
            if !matches!(run.status, NeutralStatus::Running) {
                break;
            }
        }
        assert!(
            matches!(run.status, NeutralStatus::Completed { .. }),
            "{run:#?}"
        );
        assert_eq!(
            peak, k as usize,
            "catches serial fan-out when the lease allows two"
        );
        let merges: Vec<_> = run
            .effects
            .values()
            .filter(|e| e.invocation.descriptor.handler.name == INTEGRATE)
            .collect();
        let receipts: Vec<_> = merges
            .iter()
            .map(|e| completed_receipt(e).unwrap())
            .collect();
        assert_eq!(receipts.iter().filter(|(o, _)| *o == "merged").count(), 2);
        if conflict {
            let (_, receipt) = receipts.iter().find(|(o, _)| *o == "conflict").unwrap();
            assert_eq!(receipt["paths"], json!(["a.txt", "b.txt"]));
            assert_eq!(receipt["owner"], "second");
            assert_eq!(
                reported.len(),
                3,
                "only the conflict owner gets a correction attempt"
            );
            for file in ["a.txt", "b.txt"] {
                assert_eq!(
                    std::fs::read_to_string(project.join(file)).unwrap(),
                    "resolved\n"
                );
            }
        } else {
            for name in ["first", "second"] {
                assert_eq!(
                    std::fs::read_to_string(project.join(format!("{name}.txt"))).unwrap(),
                    format!("{name}\n")
                );
            }
        }
        let bound = NativeBinding {
            context: f.context.clone(),
            store: f.owner.store.clone(),
        };
        let tip = clean_artifact(&project).unwrap();
        if detached {
            assert_eq!(clean_artifact(&main).unwrap().0, main_head);
            assert!(
                git_output(&project, &["symbolic-ref", "--quiet", "HEAD"]).is_err(),
                "the run checkout stays detached"
            );
        }
        for effect in run
            .effects
            .values()
            .filter(|e| e.invocation.descriptor.handler.name == WORKSPACE)
        {
            assert_eq!(
                reconcile(&bound, effect).unwrap(),
                effect.observation.clone().unwrap(),
                "allocation replay must not provision again"
            );
            if detached {
                let receipt = completed_receipt(effect).unwrap().1.clone();
                let worker: Allocation = serde_json::from_value(receipt).unwrap();
                // Each worker made one commit, so its parent is the start of the checkout.
                let start = git_output(&project, &["rev-parse", &format!("{}^", worker.branch)]);
                assert_eq!(start.unwrap(), worker.base);
                git_output(
                    &project,
                    &["merge-base", "--is-ancestor", &run_head, &worker.base],
                )
                .expect("a worker checkout starts from the HEAD of the run checkout");
            }
        }
        for effect in &merges {
            assert_eq!(
                reconcile(&bound, effect).unwrap(),
                effect.observation.clone().unwrap(),
                "receipt replay must not merge again"
            );
        }
        // Missing merge receipt is uncertain, not a second Git invocation.
        sql(f.owner.store.connect().unwrap().execute(
            "UPDATE native_worker_merges SET receipt=NULL WHERE run=?1",
            [&run.run.id],
        ))
        .unwrap();
        assert_eq!(
            completed_receipt_for(reconcile(&bound, merges[0]).unwrap()).0,
            "uncertain"
        );
        assert_eq!(clean_artifact(&project).unwrap(), tip);
        assert!(
            f.state.session_maps.sessions.is_empty(),
            "ready cannot release a lease with a live worker"
        );
        // A terminal cancellation must report a dirty owned checkout, not force
        // removal. The other safe checkout may still be released independently.
        let Retained::Complete(first) = allocation(&f.owner.store, &run.run.id, "first").unwrap()
        else {
            panic!("first worker allocation receipt is missing");
        };
        std::fs::write(
            first.path().unwrap().join("unfinished.txt"),
            "keep this data",
        )
        .unwrap();
        let mut cancelled = run.clone();
        cancelled.status = NeutralStatus::Cancelled;
        let partial = release(&f.state, &f.owner.store, &cancelled).await.unwrap();
        assert_eq!(
            partial
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["owner"] == "first")
                .unwrap()["disposition"],
            "retained"
        );
        assert_eq!(
            std::fs::read_to_string(first.path().unwrap().join("unfinished.txt")).unwrap(),
            "keep this data"
        );
        std::fs::remove_file(first.path().unwrap().join("unfinished.txt")).unwrap();
        let released = release(&f.state, &f.owner.store, &run).await.unwrap();
        assert!(
            released
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["disposition"] == "released"),
            "{released}"
        );
        assert!(
            inventory(&f.owner.store, &run.run.id)
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["disposition"] == "released")
        );
    }
}

fn completed_receipt_for(observed: EffectObservation) -> (String, Value) {
    match observed.outcome {
        EffectOutcome::Completed {
            result: NeutralResult::Completed { outcome, outputs },
        } => (outcome, outputs["receipt"].clone()),
        other => panic!("expected a typed completed result: {other:?}"),
    }
}
