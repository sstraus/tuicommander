use super::native_operator::*;
use super::native_test_support::Fixture;
use super::neutral_effects::{EffectCommand, EffectOutcome};
use super::neutral_execution::{NeutralExecution, NeutralResult};
use super::neutral_runtime::NeutralHost;
use crate::workflows::neutral_host::NeutralCatalogHost;
use serde_json::json;

fn fixture() -> Fixture {
    let mut f = Fixture::new();
    f.context = super::NativeContext::capture(
        &f.state,
        super::NativeCaller::Owner,
        f.context.workspace_path(),
        vec!["exact-tree".into()],
    )
    .unwrap();
    f
}
fn request(f: &Fixture) -> OperatorRequest {
    OperatorRequest {
        source_node: "work".into(),
        resume_to: "done".into(),
        source_generation: None,
        artifact: OperatorArtifact {
            commit: super::check::git_output(f.context.workspace_path(), &["rev-parse", "HEAD"])
                .unwrap(),
            tree: super::check::git_output(f.context.workspace_path(), &["write-tree"]).unwrap(),
        },
        decision: OperatorKind::Resume,
        question: None,
    }
}
fn start(f: &Fixture, r: &OperatorRequest, automatic: bool) -> NeutralExecution {
    f.start_custom(
        if automatic {
            "operator.automatic_close"
        } else {
            "operator.wait"
        },
        json!(r),
        route_operator_outcomes_to_done,
    )
}

fn route_operator_outcomes_to_done(
    d: &mut crate::workflows::neutral_publication::NeutralDefinition,
) {
    d.control.edges.insert(
        "work".into(),
        [
            ("resumed".into(), "done".into()),
            ("declined".into(), "done".into()),
        ]
        .into(),
    );
}

fn answer(f: &Fixture, run: &NeutralExecution, r: &OperatorRequest, accept: bool) -> EffectCommand {
    let effect = run.effects.values().next().unwrap();
    f.host
        .operator_answer(
            &f.owner.store,
            &run.run.id,
            &effect.key,
            1,
            run.sequence,
            &OperatorAnswer {
                request: r.clone(),
                accept,
                reason: "Explicit exact decision".into(),
            },
            Some(&super::NativeCaller::Owner),
        )
        .unwrap()
}
// Catches bool approval masquerading as resume, tampered continuation/subject,
#[tokio::test]
async fn operator_wait_retains_exact_typed_answer_and_only_fixed_continuation() {
    let f = fixture();
    let r = request(&f);
    let run = start(&f, &r, false);
    let wait = f.dispatch(&run).await;
    let effect = wait.effects.values().next().unwrap();
    assert!(!effect.dispatched && effect.answer.is_none());
    let reopened = super::RunStore::open_at(f.owner.store.database_path())
        .unwrap()
        .neutral_execution(&run.run.id)
        .unwrap();
    assert_eq!(reopened.effect(&effect.key).unwrap(), effect);
    assert!(
        f.host
            .authorize_effect_answer(
                &f.owner.store,
                &run.run.id,
                &effect.key,
                Some(&super::NativeCaller::Owner)
            )
            .unwrap_err()
            .contains("typed")
    );
    let mut altered = r.clone();
    altered.resume_to = "start".into();
    assert!(
        f.host
            .operator_answer(
                &f.owner.store,
                &run.run.id,
                &effect.key,
                1,
                wait.sequence,
                &OperatorAnswer {
                    request: altered,
                    accept: true,
                    reason: "wrong target".into()
                },
                Some(&super::NativeCaller::Owner)
            )
            .is_err()
    );
    assert!(
        f.host
            .operator_answer(
                &f.owner.store,
                &run.run.id,
                &effect.key,
                1,
                wait.sequence,
                &OperatorAnswer {
                    request: r.clone(),
                    accept: true,
                    reason: "not human".into()
                },
                Some(&super::NativeCaller::Agent("trusted".into()))
            )
            .is_err()
    );
    let command = answer(&f, &wait, &r, true);
    let approved = f
        .owner
        .neutral_effect_command(&run.run.id, command)
        .unwrap();
    let retained = super::RunStore::open_at(f.owner.store.database_path())
        .unwrap()
        .neutral_execution(&run.run.id)
        .unwrap();
    assert!(
        retained
            .effect(&effect.key)
            .unwrap()
            .answer_receipt
            .is_some()
    );
    assert!(
        f.host
            .operator_answer(
                &f.owner.store,
                &run.run.id,
                &effect.key,
                1,
                wait.sequence,
                &OperatorAnswer {
                    request: r.clone(),
                    accept: true,
                    reason: "duplicate".into()
                },
                Some(&super::NativeCaller::Owner)
            )
            .is_err()
    );
    let observed = f.dispatch(&approved).await;
    let done = observed.effect(&effect.key).unwrap();
    let EffectOutcome::Completed {
        result: NeutralResult::Completed { outcome, outputs },
    } = &done.observation.as_ref().unwrap().outcome
    else {
        panic!("typed resume did not complete")
    };
    assert_eq!(outcome, "resumed");
    assert_eq!(outputs["receipt"]["result"]["continuation"], "done");
    assert_eq!(outputs["receipt"]["answer"]["actor"], "owner");
    assert_eq!(outputs["receipt"]["answer"]["sequence"], wait.sequence);
    let (finished, _) = f.owner.drive_neutral_turn(&run.run.id).unwrap();
    assert_eq!(finished.node, "done");
    assert!(matches!(
        finished.status,
        super::neutral_execution::NeutralStatus::Completed { .. }
    ));
    assert_eq!(finished.publication, run.publication);
    let second = f.dispatch(&start(&f, &r, false)).await;
    assert!(
        f.host
            .operator_answer(
                &f.owner.store,
                &second.run.id,
                &effect.key,
                1,
                second.sequence,
                &OperatorAnswer {
                    request: r,
                    accept: true,
                    reason: "foreign wait".into()
                },
                Some(&super::NativeCaller::Owner)
            )
            .is_err()
    );
}
// Catches a supplied issue taking the wrong branch, losing its clarification or
// accepting a stale answer, or losing its source link across the continuation.
#[tokio::test]
async fn supplied_issue_snapshot_retains_clarification_and_resumes_to_source_link() {
    use crate::workflows::catalog::{FieldSchema, ValueType};
    use crate::workflows::condition::{Comparison, Condition};
    use crate::workflows::data_binding::{DataOrigin, DataSource};
    use crate::workflows::neutral_api::refusal::OPERATOR_ANSWER_CONFLICT;
    use crate::workflows::neutral_control::ControlNode;
    use std::collections::BTreeSet;

    let f = fixture();
    let r = OperatorRequest {
        source_node: "clarify".into(),
        ..request(&f)
    };
    let source = "https://issues.example.invalid/acme/sample/issues/42";
    let project_input = |pointer: &str, value_type| DataSource::Projection {
        from: Box::new(DataSource::WorkflowInput {
            field: "request".into(),
        }),
        pointer: pointer.into(),
        value_type,
    };
    // The snapshot is a manual workflow input, not native issue.read provenance.
    // Branch deterministically on a field in that input, without a model or connector.
    let waiting = f.start_custom_for_caller(
        "operator.wait",
        json!({
            "issue": {"number": 42, "url": source, "title": "Export report",
                "body": "Add an export option", "has_acceptance_criteria": false},
            "operator": r,
        }),
        Some(&super::NativeCaller::Agent("verified-initiator".into())),
        |d| {
            d.input_bindings.get_mut(&0).unwrap().insert(
                "request".into(),
                project_input("/operator", ValueType::Object),
            );
            d.conditions.insert(
                "has_criteria".into(),
                Condition::Compare {
                    comparison: Comparison::Equal,
                    left: project_input("/issue/has_acceptance_criteria", ValueType::Boolean),
                    right: DataSource::Constant { value: json!(true) },
                },
            );
            d.control.nodes.remove("work");
            d.control.edges.remove("work");
            d.control.nodes.extend([
                (
                    "assess".into(),
                    ControlNode::Condition {
                        condition: "has_criteria".into(),
                    },
                ),
                ("clarify".into(), ControlNode::Activity { activity: 0 }),
                (
                    "blocked".into(),
                    ControlNode::End {
                        outcome: "blocked".into(),
                    },
                ),
            ]);
            d.control
                .edges
                .get_mut("start")
                .unwrap()
                .insert("next".into(), "assess".into());
            d.control.edges.insert(
                "assess".into(),
                [
                    ("true".into(), "done".into()),
                    ("false".into(), "clarify".into()),
                    ("unknown".into(), "blocked".into()),
                ]
                .into(),
            );
            d.control.edges.insert(
                "clarify".into(),
                [
                    ("resumed".into(), "done".into()),
                    ("declined".into(), "blocked".into()),
                ]
                .into(),
            );
            d.outcomes.insert("blocked".into());
            d.outputs.fields.insert(
                "source".into(),
                FieldSchema {
                    value_type: ValueType::String,
                    required: true,
                    default: None,
                },
            );
            d.output_bindings.insert(
                "source".into(),
                project_input("/issue/url", ValueType::String),
            );
        },
    );
    assert_eq!(waiting.node, "clarify");
    let (waiting, _) = f.owner.drive_neutral_turn(&waiting.run.id).unwrap();
    let waiting = f.dispatch(&waiting).await;
    let reopened = super::RunStore::open_at(f.owner.store.database_path()).unwrap();
    let retained = reopened.neutral_execution(&waiting.run.id).unwrap();
    let waiting_intents = mail_intents(&reopened, &retained.run.id);
    assert_eq!(waiting_intents.len(), 1);
    let (question_sequence, kind, recipient) = &waiting_intents[0];
    assert_eq!(kind, "clarification");
    assert_eq!(recipient, "verified-initiator");
    let question_event = reopened
        .neutral_events_after(&retained.run.id, *question_sequence - 1, 1)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(question_event.sequence, *question_sequence);
    assert_eq!(retained.sequence, waiting.sequence);
    assert_eq!(retained.node, "clarify");
    assert!(retained.outputs.is_none());
    assert_eq!(retained.effects.len(), 1);
    let effect = retained.effects.values().next().unwrap();
    let question = effect.question.as_ref().expect("retained clarification");
    assert_eq!(waiting.effect(&effect.key).unwrap(), effect);
    assert!(!effect.dispatched && effect.answer.is_none());
    assert_eq!(
        super::neutral_views::new_question(&question_event),
        Some(question.title.as_str())
    );

    let respond = |sequence| {
        f.host.operator_answer(
            &reopened,
            &retained.run.id,
            &effect.key,
            question.revision,
            sequence,
            &OperatorAnswer {
                request: r.clone(),
                accept: true,
                reason: "The export must produce CSV with a header row.".into(),
            },
            Some(&super::NativeCaller::Owner),
        )
    };
    assert_eq!(
        respond(retained.sequence - 1).unwrap_err(),
        OPERATOR_ANSWER_CONFLICT
    );
    let after_stale = reopened.neutral_execution(&retained.run.id).unwrap();
    assert_eq!(after_stale.sequence, retained.sequence);
    assert_eq!(after_stale.effect(&effect.key).unwrap(), effect);

    let accepted = f
        .owner
        .neutral_effect_command(&retained.run.id, respond(retained.sequence).unwrap())
        .unwrap();
    let observed = f.dispatch(&accepted).await;
    let (finished, _) = f.owner.drive_neutral_turn(&observed.run.id).unwrap();
    let finished_again = reopened.neutral_execution(&finished.run.id).unwrap();
    assert_eq!(
        finished_again.status,
        super::neutral_execution::NeutralStatus::Completed {
            outcome: "done".into()
        }
    );
    let mut expected_intents = waiting_intents;
    expected_intents.push((
        finished_again.sequence,
        "terminal".into(),
        "verified-initiator".into(),
    ));
    assert_eq!(mail_intents(&reopened, &finished.run.id), expected_intents);
    let event = reopened
        .neutral_events_after(&finished.run.id, finished.sequence - 1, 1)
        .unwrap()
        .pop()
        .unwrap();
    let super::neutral::NeutralEventKind::Execution { command, .. } = event.kind else {
        panic!("expected a terminal execution event");
    };
    let duplicate = f
        .owner
        .neutral_command_at(
            &finished.run.id,
            &event.command_id,
            event.sequence - 1,
            *command,
            event.at_ms,
        )
        .unwrap();
    assert_eq!(duplicate.sequence, finished.sequence);
    assert_eq!(mail_intents(&reopened, &finished.run.id), expected_intents);
    assert_eq!(finished_again.effects.len(), 1);
    let answered = finished_again.effect(&effect.key).unwrap();
    assert_eq!(
        answered.answer_receipt.as_ref().unwrap()["answer"]["reason"],
        "The export must produce CSV with a header row."
    );
    let outputs = finished_again.outputs.unwrap();
    assert_eq!(outputs.values["source"], source);
    assert_eq!(
        outputs.provenance["source"],
        BTreeSet::from([DataOrigin::WorkflowInput {
            field: "request".into()
        }])
    );
}

// Catches internal generic approvals bypassing typed intent and readiness/model
// labels granting automatic closure without actual independent/check evidence.
#[tokio::test]
async fn operator_generic_approval_and_automatic_missing_proof_fail_closed() {
    let f = fixture();
    let r = request(&f);
    let wait = f.dispatch(&start(&f, &r, false)).await;
    let approved = f.approve(&wait);
    let observed = f.dispatch(&approved).await;
    assert!(
        matches!(&observed.effects.values().next().unwrap().observation.as_ref().unwrap().outcome,
        EffectOutcome::Completed{result:NeutralResult::Failed{diagnostic}} if diagnostic.contains("typed authenticated"))
    );
    let mut automatic = r.clone();
    automatic.decision = OperatorKind::AutomaticClosure {
        story: "unrelated".into(),
        revision: 1,
        proof: ClosureProof {
            base: r.artifact.commit.clone(),
        },
    };
    let run = start(&f, &automatic, true);
    let observed = f.dispatch(&run).await;
    assert!(
        matches!(&observed.effects.values().next().unwrap().observation.as_ref().unwrap().outcome,
        EffectOutcome::Completed{result:NeutralResult::Failed{diagnostic}} if diagnostic.contains("current stopped independent review"))
    );
}
// Catches a stored human answer authorizing a replacement artifact, and loss of
// an original pure resume reply causing a new side effect rather than reconciliation.
#[tokio::test]
async fn operator_answer_fences_artifact_and_reconciles_original_resume() {
    let f = fixture();
    let r = request(&f);
    let wait = f.dispatch(&start(&f, &r, false)).await;
    let approved = f
        .owner
        .neutral_effect_command(&wait.run.id, answer(&f, &wait, &r, false))
        .unwrap();
    let key = approved.effects.values().next().unwrap().key.clone();
    let dispatched = f
        .owner
        .neutral_effect_command(&wait.run.id, EffectCommand::Dispatch { key: key.clone() })
        .unwrap();
    let observation = f
        .host
        .reconcile(dispatched.effect(&key).unwrap().clone())
        .await
        .unwrap();
    assert!(
        matches!(observation.outcome,EffectOutcome::Completed{result:NeutralResult::Completed{outcome,..}} if outcome=="declined")
    );
    std::fs::write(
        f.context.workspace_path().join("artifact.txt"),
        "replacement",
    )
    .unwrap();
    assert!(f.host.reconcile(dispatched.effect(&key).unwrap().clone()).await.is_ok_and(|o|matches!(o.outcome,EffectOutcome::Completed{result:NeutralResult::Failed{diagnostic}} if diagnostic.contains("clean worktree"))));
}

#[path = "native_operator_tests/closure.rs"]
mod closure;
#[path = "native_operator_tests/http.rs"]
mod http;

// Catches a normalized generation label accepted after a newer source intent
// owns the resource, including the admission-to-cancellation-flush window.
#[test]
fn operator_source_generation_uses_current_retained_trigger_ownership() {
    use super::neutral_trigger_fixture::{fixture, pr_event};
    let f = fixture();
    let mut draft = f.draft.clone();
    draft.kind = "pull_request".into();
    draft.mapping.inputs.insert("head".into(), "head".into());
    f.enable(draft, 0);
    let event = pr_event("1", 'a');
    let id = f.admit(event.clone())[0].run_id.clone().unwrap();
    super::correction_generation::require_source(&f.owner.store, &id, Some("1")).unwrap();
    assert!(super::correction_generation::require_source(&f.owner.store, &id, Some("2")).is_err());
    assert!(super::correction_generation::require_source(&f.owner.store, &id, None).is_err());
    let original = f
        .owner
        .store
        .trigger_original("/project", "binding-a", &event.resource, "1")
        .unwrap();
    f.owner
        .store
        .reserve_trigger(
            "/project",
            "binding-a",
            pr_event("2", 'b'),
            original.request,
            "",
        )
        .unwrap();
    assert!(super::correction_generation::require_source(&f.owner.store, &id, Some("1")).is_err());
}

fn mail_intents(store: &super::RunStore, run_id: &str) -> Vec<(i64, String, String)> {
    let conn = store.connect().unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT i.event_sequence, i.kind, r.initiating_session
         FROM neutral_run_mail_intents i JOIN neutral_workflow_runs r ON r.id=i.run_id
         WHERE i.run_id=?1 ORDER BY i.event_sequence",
        )
        .unwrap();
    stmt.query_map([run_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

// Cancellation is a terminal notice, but a non-agent start must never acquire a recipient.
#[test]
fn neutral_mail_intent_only_records_cancellation_for_associated_run() {
    let f = fixture();
    for caller in [
        super::NativeCaller::Owner,
        super::NativeCaller::Agent("starter".into()),
    ] {
        let running = f.start_custom_for_caller(
            "operator.wait",
            json!(request(&f)),
            Some(&caller),
            route_operator_outcomes_to_done,
        );
        assert_eq!(
            mail_intents(&f.owner.store, &running.run.id),
            [] as [(i64, String, String); 0]
        );
        let stopped = f
            .owner
            .neutral_command(
                &running.run.id,
                "cancel-for-test",
                running.sequence,
                super::neutral_execution::NeutralExecutionCommand::Cancel,
            )
            .unwrap();
        assert_eq!(
            stopped.status,
            super::neutral_execution::NeutralStatus::Cancelled
        );
        let expected = match caller {
            super::NativeCaller::Agent(id) => vec![(stopped.sequence, "terminal".into(), id)],
            _ => vec![],
        };
        assert_eq!(mail_intents(&f.owner.store, &stopped.run.id), expected);
    }
}

async fn associated_mail_question(f: &Fixture, caller: super::NativeCaller) -> NeutralExecution {
    let run = f.start_custom_for_caller(
        "operator.wait",
        json!(request(f)),
        Some(&caller),
        route_operator_outcomes_to_done,
    );
    let (run, _) = f.owner.drive_neutral_turn(&run.run.id).unwrap();
    let waiting = f.dispatch(&run).await;
    assert!(
        waiting
            .effects
            .values()
            .any(|effect| effect.question.is_some())
    );
    waiting
}

fn cancel_mail_run(f: &Fixture, run: &NeutralExecution) -> NeutralExecution {
    f.owner
        .neutral_command(
            &run.run.id,
            "cancel-mail-fixture",
            run.sequence,
            super::neutral_execution::NeutralExecutionCommand::Cancel,
        )
        .unwrap()
}

fn query_mail(f: &Fixture, peer: &str, action: &str) -> serde_json::Value {
    let reply = crate::mail_subscriptions::action(
        &f.state,
        peer,
        &json!({"action":action,"subscription_id":"workflow","filter":"actionable"}),
    );
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

// Catches a worker that only sees live events, forgets post-commit wakeups,
// mistargets a notice, or sends it to the non-durable inbox instead.
#[tokio::test]
async fn neutral_mail_dispatch_startup_and_fresh_event_reach_exact_subscription() {
    let f = fixture();
    let waiting = associated_mail_question(&f, super::NativeCaller::Agent("starter".into())).await;
    let intents = mail_intents(&f.owner.store, &waiting.run.id);
    let question_id = format!("tuic-workflow-{}:{}", waiting.run.id, intents[0].0);
    let mut changes = f.state.subscribe_agent_inbox("starter");
    let other_changes = f.state.subscribe_agent_inbox("other");
    *f.owner.state.lock() = std::sync::Arc::downgrade(&f.state);
    super::neutral_mail::spawn(&f.owner);
    tokio::time::timeout(std::time::Duration::from_secs(5), changes.changed())
        .await
        .unwrap()
        .unwrap();
    // The wake pointer's subscribe-then-inbox sequence also sees mail that
    // arrived before the reader existed.
    query_mail(&f, "starter", "subscribe");
    let batch = query_mail(&f, "starter", "inbox");
    assert_eq!(batch["count"], 1);
    assert_eq!(batch["messages"][0]["id"], question_id);
    let question = waiting
        .effects
        .values()
        .find_map(|effect| effect.question.as_ref())
        .unwrap();
    let body = batch["messages"][0]["content"].as_str().unwrap();
    assert!(body.contains(&question.title));
    assert!(body.contains("workflow with action=neutral"));
    assert!(body.contains("input.action=operator_answer"));
    let ack = crate::mail_subscriptions::action(
        &f.state,
        "starter",
        &json!({"action":"ack","subscription_id":"workflow","cursor":batch["cursor"]}),
    );
    assert_eq!(ack["acknowledged"], true);
    let _ = changes.borrow_and_update();

    let closed = cancel_mail_run(&f, &waiting);
    tokio::time::timeout(std::time::Duration::from_secs(5), changes.changed())
        .await
        .unwrap()
        .unwrap();
    let batch = query_mail(&f, "starter", "inbox");
    assert_eq!(batch["count"], 1);
    assert_eq!(
        batch["messages"][0]["id"],
        format!("tuic-workflow-{}:{}", waiting.run.id, closed.sequence)
    );
    assert!(
        batch["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("cancelled")
    );
    assert!(!other_changes.has_changed().unwrap());
    query_mail(&f, "other", "subscribe");
    assert_eq!(query_mail(&f, "other", "inbox")["count"], 0);
    assert!(f.state.agent_inbox.get("starter").is_none());
}

// Catches routing a now-stale startup question, inventing an owner recipient,
// moving the execution cursor on storage failure, or duplicating a committed
// row after a crash between mail acceptance and intent settlement.
#[tokio::test]
async fn neutral_mail_dispatch_stale_unassociated_and_failed_replay() {
    let f = fixture();
    let waiting = associated_mail_question(&f, super::NativeCaller::Agent("starter".into())).await;
    let closed = cancel_mail_run(&f, &waiting);
    let unassociated = associated_mail_question(&f, super::NativeCaller::Owner).await;
    let unassociated = cancel_mail_run(&f, &unassociated);
    let changes = f.state.subscribe_agent_inbox("starter");
    let unavailable = f.state.data_dir.join(crate::db::MAIL_DB);
    std::fs::create_dir(&unavailable).unwrap();
    let dispatch = || super::neutral_mail::dispatch_batch(&f.owner, &f.state, 0).unwrap();
    assert_eq!(dispatch(), (None, true));
    assert!(!changes.has_changed().unwrap());
    let committed = f.owner.store.neutral_execution(&closed.run.id).unwrap();
    assert_eq!(committed.sequence, closed.sequence);
    assert_eq!(
        committed.status,
        super::neutral_execution::NeutralStatus::Cancelled
    );
    std::fs::remove_dir(&unavailable).unwrap();
    assert_eq!(dispatch(), (None, false));
    let mut changes = changes;
    assert!(changes.has_changed().unwrap());
    let _ = changes.borrow_and_update();
    // Re-submit the accepted terminal event as if its intent checkpoint had
    // not survived. Neither the journal row nor the wake can be repeated.
    f.owner
        .store
        .connect()
        .unwrap()
        .execute(
            "UPDATE neutral_run_mail_intents SET settled=0 WHERE run_id=?1 AND event_sequence=?2",
            rusqlite::params![closed.run.id, closed.sequence],
        )
        .unwrap();
    assert_eq!(dispatch(), (None, false));
    assert!(!changes.has_changed().unwrap());
    query_mail(&f, "starter", "subscribe");
    let inbox = query_mail(&f, "starter", "inbox");
    assert_eq!(inbox["count"], 1);
    assert_eq!(
        inbox["messages"][0]["id"],
        format!("tuic-workflow-{}:{}", closed.run.id, closed.sequence)
    );
    assert_eq!(
        mail_intents(&f.owner.store, &unassociated.run.id),
        [] as [(i64, String, String); 0]
    );
}
