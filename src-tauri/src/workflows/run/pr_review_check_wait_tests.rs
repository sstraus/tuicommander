//! Template/engine seam: owned GitHub operation results drive the real durable
//! engine. No model, network, contributor code or wall-clock wait is executed.
use super::neutral::{NeutralLimits, NeutralStartRequest};
use super::neutral_execution::{NeutralExecutionCommand as Command, NeutralStatus};
use super::neutral_github_review as github;
use super::runtime::RuntimeOwner;
use crate::workflows::catalog::WorkflowCatalog;
use crate::workflows::neutral_publication::PublicationRef;
use crate::workflows::{WorkflowStore, native_catalog, neutral_api::templates};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

// Inputs are the owned merge-gate contract, not fabricated GitHub API payloads.
// A snapshot before the pending gate settles deliberately reports incomplete CI,
// reproducing PR99's stale evidence flag independently of the template's nodes.
fn review(
    gates: &[(&str, &str)],
    head: char,
    snapshot_ready: bool,
) -> (NeutralStatus, Vec<String>, usize) {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let workflows = WorkflowStore::open_at(&dir.path().join("definitions.sqlite3")).unwrap();
    let owner = RuntimeOwner::acquire(&dir.path().join("runs.sqlite3")).unwrap();
    let runtime = crate::acp::EgoAcpConfig {
        executable: std::env::current_exe().unwrap(),
        profile: "test".into(),
        master_prompt: String::new(),
        ai_chat: false,
    };
    let mut catalog: WorkflowCatalog = native_catalog::native_operation_catalog().unwrap();
    for descriptor in github::OPERATIONS
        .into_iter()
        .map(github::descriptor)
        .chain([
            super::native_model::descriptor(&runtime).unwrap(),
            super::native_approval::descriptor(),
        ])
    {
        native_catalog::register_builtin(&mut catalog, descriptor).unwrap();
    }
    let handlers = catalog.descriptors().map(|d| d.handler.clone()).collect();
    let mut definition = templates::templates()
        .unwrap()
        .into_iter()
        .find(|t| t.key == "github-pr-review-merge")
        .unwrap()
        .definition;
    for instance in &mut definition.instances {
        if let Some(request) = instance.config.get_mut("request") {
            request["profile"] = json!("test");
            request["model"] = json!("test-model");
            request["effort"] = json!("low");
        }
    }
    let publication = workflows
        .publish_test_workflow("/project", "review", 0, definition, &catalog, &handlers)
        .unwrap();
    let head = head.to_string().repeat(40);
    let request = NeutralStartRequest {
        handoff: Default::default(),
        publication: PublicationRef {
            project: "/project".into(),
            id: publication.id,
            revision: publication.revision,
        },
        request_id: "review".into(),
        inputs: BTreeMap::from([
            ("repository".into(), json!("octo-org/example")),
            ("number".into(), json!(1347)),
            ("head".into(), json!(head)),
            ("base".into(), json!("b".repeat(40))),
        ]),
        subject: Some(BTreeMap::from([(
            "workspace".into(),
            json!({"reference":"workspace", "id":"/project"}),
        )])),
        limits: NeutralLimits {
            max_activations: 200,
            max_concurrency: 2,
            max_duration_ms: 8_000_000,
            effect_quotas: Default::default(),
        },
    };
    let started = owner
        .start_neutral(&workflows, &request, &catalog, &handlers)
        .unwrap();
    let mut run = owner.store.neutral_execution(&started.id).unwrap();
    let mut at = run.deadline_ms - 8_000_000;
    let mut gates: VecDeque<_> = gates.iter().copied().collect();
    let mut green = gates
        .front()
        .is_some_and(|(outcome, _)| *outcome == "ready");
    let mut emitted = Vec::new();
    let mut waits = 0;
    for ordinal in 0..500 {
        if !matches!(run.status, NeutralStatus::Running) {
            return (run.status, emitted, waits);
        }
        if let Some(due) = run.wait_due_ms {
            at = due;
            waits += 1;
        }
        // The dispatch queue excludes already dispatched attempts. This driver
        // must also collect their completion, including fork branch attempts.
        let pending = if let Some(scope) = &run.active_scope {
            scope.slots.values().find_map(|slot| {
                slot.attempt
                    .as_ref()
                    .filter(|a| a.result.is_none())
                    .map(|attempt| (slot.activity, attempt.clone()))
            })
        } else {
            run.attempt
                .as_ref()
                .filter(|a| a.result.is_none())
                .map(|attempt| {
                    let crate::workflows::neutral_control::ControlNode::Activity { activity } =
                        run.current_node().unwrap()
                    else {
                        panic!("Prepared non-activity")
                    };
                    (*activity, attempt.clone())
                })
        };
        let command = if let Some((activity, attempt)) = pending {
            if !attempt.dispatched {
                Command::Dispatch {
                    fence: attempt.fence,
                }
            } else {
                let name = &run.descriptor(activity).unwrap().id.name;
                let inputs = &attempt.inputs;
                let (outcome, outputs): (&str, Value) = match name.as_str() {
                    "pull_request.merge_gate" => {
                        let (outcome, reason) = gates.pop_front().unwrap_or(if green {
                            ("ready", "ready")
                        } else {
                            ("failed", "checks")
                        });
                        green = outcome == "ready" || outcome == "approval";
                        (outcome, json!({"reason":reason}))
                    }
                    "pull_request.snapshot" => {
                        emitted.push(format!("snapshot:{}", inputs["head"].as_str().unwrap()));
                        (
                            "ok",
                            json!({"title":"Document help", "text":"Exact-head source", "evidence_ready":green && snapshot_ready, "evidence_problem":"Exact-head checks incomplete"}),
                        )
                    }
                    "pull_request.merge_candidate" => (
                        "ok",
                        json!({"account":"github.com", "repository":"octo-org/example", "tree":"c".repeat(40), "branch":"feature", "delivery_branch":false}),
                    ),
                    "request" => (
                        "complete",
                        json!({"result":{"verdict":"pass", "body":"Source supports the change.", "summary":"Source supports the claim."}}),
                    ),
                    "pull_request.review" => {
                        emitted.push(format!(
                            "{}:{}",
                            inputs["event"].as_str().unwrap(),
                            inputs["head"].as_str().unwrap()
                        ));
                        (
                            "published",
                            json!({"review_id":1, "url":"https://example.test/review/1"}),
                        )
                    }
                    "publication.github" => {
                        emitted.push(format!(
                            "merge:{}",
                            inputs["request"]["commit"].as_str().unwrap()
                        ));
                        ("ok", json!({"receipt":{}}))
                    }
                    name => panic!("Unexpected write or activity {name}"),
                };
                Command::Complete {
                    fence: attempt.fence,
                    outcome: outcome.into(),
                    outputs: serde_json::from_value(outputs).unwrap(),
                }
            }
        } else {
            Command::Step
        };
        run = owner
            .neutral_command_at(
                &run.run.id,
                &format!("step-{ordinal}"),
                run.sequence,
                command,
                at,
            )
            .unwrap();
        at += 1;
    }
    panic!("Review did not terminate within its finite command budget")
}

#[test]
fn pr_review_late_checks_same_head_recovers_but_failed_or_changed_heads_never_approve() {
    let a = "a".repeat(40);
    // Kills taking a one-time pending snapshot before reaching the CI wait.
    let (status, emitted, waits) = review(
        &[("pending", "run_active"), ("approval", "review")],
        'a',
        true,
    );
    assert_eq!(
        status,
        NeutralStatus::Completed {
            outcome: "merged".into()
        }
    );
    assert_eq!(
        emitted,
        [
            format!("snapshot:{a}"),
            format!("APPROVE:{a}"),
            format!("merge:{a}")
        ]
    );
    assert_eq!(waits, 1);

    // Failed CI still goes through source review but can only publish a comment.
    let (status, emitted, waits) = review(
        &[("pending", "run_active"), ("failed", "checks")],
        'a',
        true,
    );
    assert_eq!(
        status,
        NeutralStatus::Completed {
            outcome: "verification_needed".into()
        }
    );
    assert_eq!(emitted, [format!("snapshot:{a}"), format!("COMMENT:{a}")]);
    assert_eq!(waits, 1);

    // Kills reusing a prior head's source review after CI reports head movement.
    let (status, emitted, waits) = review(
        &[("pending", "run_active"), ("stale", "head_moved")],
        'a',
        true,
    );
    assert_eq!(
        status,
        NeutralStatus::Completed {
            outcome: "superseded".into()
        }
    );
    assert_eq!(emitted, Vec::<String>::new());
    assert_eq!(waits, 1);
    // New-head intake is already covered by pr_review_workflow_tests; this
    // regression does not pretend a separate synthetic start proves admission.

    // A settled merge gate must never override the independent snapshot flag.
    let (status, emitted, waits) = review(&[("ready", "ready")], 'a', false);
    assert_eq!(
        status,
        NeutralStatus::Completed {
            outcome: "verification_needed".into()
        }
    );
    assert_eq!(emitted, [format!("snapshot:{a}"), format!("COMMENT:{a}")]);
    assert_eq!(waits, 0);

    // No CI and unavailable merge-policy reads must still get the normal
    // evidence-missing review rather than waiting55 minutes and losing notice.
    for reason in ["checks", "policy"] {
        let (status, emitted, waits) = review(&[("pending", reason)], 'a', false);
        assert_eq!(
            status,
            NeutralStatus::Completed {
                outcome: "verification_needed".into()
            }
        );
        assert_eq!(emitted, [format!("snapshot:{a}"), format!("COMMENT:{a}")]);
        assert_eq!(waits, 0);
    }

    // Even continuously active CI has a finite wait; the final snapshot keeps
    // the existing evidence-missing COMMENT and Owner-notice outcome.
    let (status, emitted, waits) = review(&[("pending", "run_active"); 12], 'a', false);
    assert_eq!(
        status,
        NeutralStatus::Completed {
            outcome: "verification_needed".into()
        }
    );
    assert_eq!(emitted, [format!("snapshot:{a}"), format!("COMMENT:{a}")]);
    assert_eq!(waits, 11);
}
