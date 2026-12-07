use super::super::super::neutral_execution::{
    NeutralExecution, NeutralExecutionCommand as Command, NeutralResult, measurements,
};
use super::super::super::neutral_execution_tests::{fixture, fixture_with, step};
use super::super::super::neutral_runtime::NeutralInvocation;
use super::super::{
    EffectCommand, EffectObservation, EffectOutcome, EffectPreparation, EffectQuestion,
    NeutralEffect,
};
use crate::workflows::WorkflowStore;
use crate::workflows::catalog::{ObjectSchema, WorkflowCatalog};
use crate::workflows::neutral_control::{ControlGraph, ControlNode};
use rusqlite::params;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Waker};

fn has_wake(notify: &tokio::sync::Notify) -> bool {
    let mut future = std::pin::pin!(notify.notified());
    future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_ready()
}

fn invocation(run: &NeutralExecution) -> NeutralInvocation {
    let (activity, attempt) = run.pending_invocations().into_iter().next().unwrap();
    NeutralInvocation {
        fence: attempt.fence.clone(),
        publication: run.publication.clone(),
        descriptor: run.descriptor(activity).unwrap().clone(),
        instance: run.publication.definition.instances[activity].clone(),
        inputs: attempt.inputs.clone(),
        subject: attempt.subject.clone(),
    }
}

fn waiting_run_wakes() {
    let (dir, owner, mut active, at) = fixture(20, false);
    let workflows = WorkflowStore::open_at(&dir.path().join("definitions.sqlite3")).unwrap();
    let mut catalog = WorkflowCatalog::new();
    let handlers = active
        .run
        .closure
        .descriptors
        .iter()
        .map(|descriptor| descriptor.handler.clone())
        .collect();
    for descriptor in &active.run.closure.descriptors {
        catalog.register(descriptor.clone()).unwrap();
    }
    let mut mailboxes = Vec::new();
    for i in 0..10 {
        let mut request = active.run.request.clone();
        request.request_id = format!("approval-wait:{i}");
        let started = owner
            .start_neutral(&workflows, &request, &catalog, &handlers)
            .unwrap();
        let mut waiting = owner.store.neutral_execution(&started.id).unwrap();
        for phase in 0..4 {
            if !waiting.pending_invocations().is_empty() {
                break;
            }
            waiting = step(&owner, &waiting, &format!("waiter:{phase}"), at);
        }
        let effect = NeutralEffect::prepare(
            invocation(&waiting),
            EffectPreparation {
                mutation: false,
                resources: BTreeSet::new(),
                model_tools: None,
                hold_resources_for_run: false,
                approval: Some(EffectQuestion {
                    revision: 1,
                    title: "Approve this run?".into(),
                    deadline_ms: waiting.deadline_ms,
                }),
            },
        )
        .unwrap();
        let prepared = owner
            .neutral_command_at(
                &waiting.run.id,
                "waiting-approval",
                waiting.sequence,
                Command::Effect {
                    command: EffectCommand::Prepare {
                        effect: Box::new(effect.clone()),
                    },
                },
                at,
            )
            .unwrap();
        assert!(prepared.effect(&effect.key).unwrap().question.is_some());
        assert_eq!(prepared.effect(&effect.key).unwrap().answer, None);
        mailboxes.push(owner.test_actor_mailbox(&waiting.run.id));
    }
    for mailbox in &mailboxes {
        let _ = has_wake(mailbox);
    }
    for phase in 0..4 {
        if !active.pending_invocations().is_empty() {
            break;
        }
        active = step(&owner, &active, &format!("active:{phase}"), at);
    }
    let mailbox = owner.test_actor_mailbox(&active.run.id);
    let effect = NeutralEffect::prepare(
        invocation(&active),
        EffectPreparation {
            mutation: false,
            resources: BTreeSet::new(),
            approval: None,
            model_tools: None,
            hold_resources_for_run: false,
        },
    )
    .unwrap();
    owner
        .neutral_command_at(
            &active.run.id,
            "active-preparation",
            active.sequence,
            Command::Effect {
                command: EffectCommand::Prepare {
                    effect: Box::new(effect),
                },
            },
            at,
        )
        .unwrap();
    assert_eq!(
        mailboxes.iter().filter(|mailbox| has_wake(mailbox)).count(),
        0,
        "approval-waiting runs were woken"
    );
    assert!(has_wake(&mailbox), "changed run did not receive its wake");
    println!("WAKES approval_waiting_runs=10 unrelated_mailbox_wakes=0 changed_run_wakes=1");
}

fn chain(definition: &mut crate::workflows::neutral_publication::NeutralDefinition, count: usize) {
    let instance = definition.instances[0].clone();
    let bindings = definition.input_bindings[&0].clone();
    definition.instances = vec![instance; count];
    definition.input_bindings = (0..count).map(|i| (i, bindings.clone())).collect();
    definition.outputs = ObjectSchema::default();
    definition.output_bindings.clear();
    definition.conditions.clear();
    definition.outcomes = BTreeSet::from(["done".into()]);
    let mut nodes = BTreeMap::from([
        ("start".into(), ControlNode::Start),
        (
            "done".into(),
            ControlNode::End {
                outcome: "done".into(),
            },
        ),
    ]);
    let mut edges = BTreeMap::from([(
        "start".into(),
        BTreeMap::from([("next".into(), "a0".into())]),
    )]);
    for i in 0..count {
        nodes.insert(format!("a{i}"), ControlNode::Activity { activity: i });
        edges.insert(
            format!("a{i}"),
            BTreeMap::from([(
                "ok".into(),
                if i + 1 == count {
                    "done".into()
                } else {
                    format!("a{}", i + 1)
                },
            )]),
        );
    }
    definition.control = ControlGraph { nodes, edges };
}

fn ordinary_step(
    owner: &crate::workflows::run::runtime::RuntimeOwner,
    run: &NeutralExecution,
    at: i64,
) -> NeutralExecution {
    let command = match &run.attempt {
        Some(attempt) if attempt.result.is_none() => Command::Complete {
            fence: attempt.fence.clone(),
            outcome: "ok".into(),
            outputs: BTreeMap::from([("next".into(), json!(7))]),
        },
        _ => Command::Step,
    };
    assert!(
        matches!(
            run.status,
            super::super::super::neutral_execution::NeutralStatus::Running
        ),
        "measurement chain ended at {}",
        run.sequence
    );
    owner
        .neutral_command_at(
            &run.run.id,
            &format!("measure:{}", run.sequence),
            run.sequence,
            command,
            at + run.sequence * 5,
        )
        .unwrap()
}

// Manual measurement (story 3299-dc54): about 100 s in a debug build because every step is a durable
// commit, so it is ignored. Run: cargo test --lib step_cost_by_history_length -- --ignored --nocapture
#[test]
#[ignore = "measurement, about 100 s"]
fn step_cost_by_history_length_measurement() {
    // Cost of an ordinary step at a given history length, on a chain long enough to reach 5,000 events.
    let (_dir, owner, mut run, at) =
        fixture_with(4_000, false, |definition, _, _| chain(definition, 3_000));
    let mut window: Vec<(usize, u128, u128)> = Vec::new();
    for mark in [50, 500, 5_000] {
        while run.sequence < mark - 10 {
            run = ordinary_step(&owner, &run, at);
        }
        window.clear();
        while run.sequence < mark {
            measurements::VISITED.set(0);
            let started = std::time::Instant::now();
            run = ordinary_step(&owner, &run, at);
            window.push((
                measurements::VISITED.get(),
                started.elapsed().as_micros(),
                measurements::LOCK_HOLD_NS.get() / 1_000,
            ));
        }
        let n = window.len() as u128;
        println!(
            "STEPS history_events={} steps={} visited_max={} step_us_mean={} step_us_max={} lock_hold_us_mean={} lock_hold_us_max={}",
            run.sequence,
            n,
            window.iter().map(|w| w.0).max().unwrap(),
            window.iter().map(|w| w.1).sum::<u128>() / n,
            window.iter().map(|w| w.1).max().unwrap(),
            window.iter().map(|w| w.2).sum::<u128>() / n,
            window.iter().map(|w| w.2).max().unwrap(),
        );
    }
}

// Catches prefix replay on a warm step, global effect wakes, publication bodies
// repeated in preparation rows, repinning on read, and legacy-event rejection.
#[test]
fn runtime_projection_and_pinned_preparation_measurements() {
    let (_dir, owner, mut run, at) = fixture_with(20_000, false, |_, _, _| {});
    // Every step after the first replays nothing: the projection is cached and checked by its tail.
    while matches!(
        run.status,
        super::super::super::neutral_execution::NeutralStatus::Running
    ) {
        let command = match &run.attempt {
            Some(attempt) if attempt.result.is_none() => Command::Complete {
                fence: attempt.fence.clone(),
                outcome: "ok".into(),
                outputs: BTreeMap::from([("next".into(), json!(7))]),
            },
            _ => Command::Step,
        };
        let sequence = run.sequence;
        measurements::VISITED.set(0);
        let next = owner
            .neutral_command_at(
                &run.run.id,
                &format!("step:{sequence}"),
                sequence,
                command,
                at + sequence * 5,
            )
            .unwrap();
        assert_eq!(
            measurements::VISITED.get(),
            0,
            "warm step replayed its prefix"
        );
        assert!(next.sequence > sequence, "step stalled at {sequence}");
        run = next;
    }
    assert!(
        run.sequence >= 3,
        "fixture advanced only to {}",
        run.sequence
    );
    // A bounded page must not invoke the reducer on the retained prefix.
    measurements::VISITED.set(0);
    let size = run.sequence;
    let page = owner
        .store
        .neutral_events_after(&run.run.id, size - 2, 2)
        .unwrap();
    assert_eq!(
        page.iter().map(|event| event.sequence).collect::<Vec<_>>(),
        vec![size - 1, size]
    );
    assert_eq!(measurements::VISITED.get(), 0);

    waiting_run_wakes();
    for count in [5, 20, 50] {
        let (_dir, owner, mut run, at) =
            fixture_with(1_000, false, |definition, _, _| chain(definition, count));
        let mut expanded_bytes = 0;
        let mut compact_bytes = 0;
        for i in 0..count {
            while run.pending_invocations().is_empty() {
                run = step(&owner, &run, &format!("enter:{i}:{}", run.sequence), at);
            }
            let effect = NeutralEffect::prepare(
                invocation(&run),
                EffectPreparation {
                    mutation: false,
                    resources: BTreeSet::new(),
                    approval: None,
                    model_tools: None,
                    hold_resources_for_run: false,
                },
            )
            .unwrap();
            let command = Command::Effect {
                command: EffectCommand::Prepare {
                    effect: Box::new(effect.clone()),
                },
            };
            run = owner
                .neutral_command_at(
                    &run.run.id,
                    &format!("prepare:{i}"),
                    run.sequence,
                    command.clone(),
                    at,
                )
                .unwrap();
            assert!(Arc::ptr_eq(
                &run.effects[&effect.key.digest].invocation.publication,
                &run.publication
            ));
            let conn = owner.store.connect().unwrap();
            let document: String = conn.query_row("SELECT event_json FROM neutral_workflow_events WHERE run_id=?1 AND sequence=?2",
                params![run.run.id, run.sequence], |row| row.get(0)).unwrap();
            let stored: serde_json::Value = serde_json::from_str(&document).unwrap();
            assert!(
                stored
                    .pointer("/kind/command/command/effect/invocation/publication")
                    .is_none()
            );
            assert!(
                stored
                    .pointer("/kind/command/command/effect/invocation/publication_pin/sha256")
                    .is_some()
            );
            let expanded = super::decode(&document, &run.run).unwrap();
            expanded_bytes += serde_json::to_string(&expanded).unwrap().len();
            compact_bytes += document.len();
            // Exact command receipt still returns its original projection.
            let receipt = owner
                .neutral_command_at(&run.run.id, &format!("prepare:{i}"), 0, command, at)
                .unwrap();
            assert_eq!(receipt.sequence, run.sequence);
            let key = effect.key;
            run = owner
                .neutral_command_at(
                    &run.run.id,
                    &format!("dispatch:{i}"),
                    run.sequence,
                    Command::Effect {
                        command: EffectCommand::Dispatch { key: key.clone() },
                    },
                    at,
                )
                .unwrap();
            run = owner
                .neutral_command_at(
                    &run.run.id,
                    &format!("observe:{i}"),
                    run.sequence,
                    Command::Effect {
                        command: EffectCommand::Observe {
                            key,
                            observation: EffectObservation {
                                stopped: true,
                                outcome: EffectOutcome::Completed {
                                    result: NeutralResult::Completed {
                                        outcome: "ok".into(),
                                        outputs: BTreeMap::from([("next".into(), json!(7))]),
                                    },
                                },
                            },
                        },
                    },
                    at,
                )
                .unwrap();
        }
        assert!(
            compact_bytes < 4_096 * count,
            "preparation bytes depend on publication size: {compact_bytes}"
        );
        assert!(compact_bytes < expanded_bytes);
        let publications: BTreeSet<_> = run
            .effects
            .values()
            .map(|effect| Arc::as_ptr(&effect.invocation.publication))
            .collect();
        assert_eq!(
            publications.len(),
            1,
            "effects own duplicate publication allocations"
        );
        let conn = owner.store.connect().unwrap();
        let stored_bytes: i64 = conn
            .query_row(
                "SELECT sum(length(event_json)) FROM neutral_workflow_events WHERE run_id=?1",
                [&run.run.id],
                |row| row.get(0),
            )
            .unwrap();
        let pages: i64 = conn
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .unwrap();
        let page_size: i64 = conn
            .query_row("PRAGMA page_size", [], |row| row.get(0))
            .unwrap();
        println!(
            "STORAGE activities={count} retained_json_bytes={stored_bytes} database_bytes={} expanded_prepare_bytes={expanded_bytes} pinned_prepare_bytes={compact_bytes} publication_arc_allocations={}",
            pages * page_size,
            publications.len()
        );
        let (audited, _) = owner.store.neutral_inspection(&run.run.id, 0, 500).unwrap();
        assert_eq!(audited, run);
        // Recreate old whole-body storage, with its original semantic hashes.
        let rows: Vec<(i64, String)> = conn
            .prepare("SELECT sequence,event_json FROM neutral_workflow_events WHERE run_id=?1")
            .unwrap()
            .query_map([&run.run.id], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for (sequence, document) in rows {
            let event = super::decode(&document, &run.run).unwrap();
            conn.execute(
                "UPDATE neutral_workflow_events SET event_json=?1 WHERE run_id=?2 AND sequence=?3",
                params![serde_json::to_string(&event).unwrap(), run.run.id, sequence],
            )
            .unwrap();
        }
        assert_eq!(
            owner
                .store
                .neutral_inspection(&run.run.id, 0, 500)
                .unwrap()
                .0,
            run
        );
    }
}
