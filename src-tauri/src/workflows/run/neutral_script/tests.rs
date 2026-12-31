use super::super::neutral_effects::EffectCommand;
use super::super::neutral_execution::{NeutralResult, NeutralStatus};
use super::fixtures::*;
use super::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::Notify;

impl crate::workflows::neutral_host::NeutralCatalogHost for Host {
    fn catalog(&self, _: &str) -> Result<crate::workflows::catalog::WorkflowCatalog, String> {
        Err("run-only script host".into())
    }
    fn publication_context(
        &self,
        _: &str,
    ) -> Result<Box<dyn crate::workflows::neutral_admission::HostContext>, String> {
        Err("run-only script host".into())
    }
}

// Catches: flattening structured values, dropping artifact references, accepting
// stderr as data, or returning another activation's result.
#[test]
fn structured_process_preserves_json_artifacts_identity_and_separate_stderr() {
    let (dir, _owner, effect, adapter) = prepared(ECHO, &policy(false));
    let observation = adapter.invoke(&effect, dir.path());
    // Python text-mode stderr ends lines with CRLF on Windows; the adapter
    // keeps the bytes it read.
    assert_eq!(
        crate::test_support::normalize_newlines(&observation.stderr),
        "diagnostic only\n"
    );
    match observation.effect.outcome {
        EffectOutcome::Completed {
            result: NeutralResult::Completed { outcome, outputs },
        } => {
            assert_eq!(outcome, "ok");
            assert_eq!(outputs["next"], json!(7));
            assert_eq!(
                outputs["payload"],
                json!({"empty":[],"nothing":null,"text":"7"})
            );
            assert_eq!(
                outputs["report"],
                json!({"reference":"artifact","id":"report","revision":"r1"})
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(observation.effect.stopped);
}

// Catches (story 3866): a stopped mutation whose own explanation is dropped, at once
// or by the next reconciliation, so the operator does not learn what to check, or
// a secret that a tool printed and the script did not declare.
#[test]
fn a_stopped_mutation_keeps_its_explanation_through_reconciliation() {
    let script = "import sys\nsys.stderr.write('sk-'+'a'*24+' check alpha.txt\\n')\nsys.exit(3)\n";
    let (dir, _owner, mut effect, adapter) = prepared(script, &policy(true));
    effect.observation = Some(adapter.invoke(&effect, dir.path()).effect);
    let said = "script stopped without successful result (exit 3): [REDACTED] check alpha.txt";
    let uncertain = |effect: &NeutralEffect| match &effect.observation.as_ref().unwrap().outcome {
        EffectOutcome::Uncertain { diagnostic } => diagnostic.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(uncertain(&effect), said);

    effect.observation = Some(adapter.reconcile(&effect));
    let first = uncertain(&effect);
    assert!(
        first.starts_with("script output/effect unavailable;")
            && first.ends_with(&format!("\n{said}")),
        "{first}"
    );

    effect.observation = Some(adapter.cancel(&effect));
    assert_eq!(uncertain(&effect), first);
}

// Catches (story 3866): a phone push too large to send, one that loses the file
// names at the end, or a cut in a text that is not the output of a script.
#[test]
fn only_the_output_of_a_script_is_cut_in_a_short_explanation() {
    let stopped = "reconcile first\nscript stopped without successful result (exit 1)";
    let long = format!("{stopped}: {}alpha.txt", "─".repeat(2_000));
    let expected = format!("{stopped}: …{}alpha.txt", "─".repeat(291));
    assert_eq!(short_explanation(&long), expected);

    let other = "─".repeat(2_000);
    for whole in [stopped, "reply lost", &other] {
        assert_eq!(short_explanation(whole), whole);
    }
}

// Catches: exit zero replacing required protocol validation; foreign attempt or
// undeclared outcome advancing the workflow, or diagnostics becoming output.
#[test]
fn exit_zero_invalid_missing_foreign_or_wrong_shape_json_is_protocol_failure() {
    let base = "import json,sys; q=json.load(sys.stdin); r=dict(version=1,identity=q['identity'],outcome='ok',data=dict(next=7),artifacts={}); ";
    for suffix in [
        "print('')",
        "print('{}')",
        "print(json.dumps(r),file=sys.stderr); print('invalid')",
        "r['identity']['fence']['attempt']+=1; print(json.dumps(r))",
        "r['version']=2; print(json.dumps(r))",
        "r['outcome']='invented'; print(json.dumps(r))",
        "r['data']['next']='7'; print(json.dumps(r))",
        "r['artifacts']['next']=dict(reference='artifact',id='x',revision='r'); print(json.dumps(r))",
    ] {
        let (dir, _owner, effect, adapter) = prepared(&format!("{base}{suffix}"), &policy(false));
        let observation = adapter.invoke(&effect, dir.path());
        match observation.effect.outcome {
            EffectOutcome::Completed {
                result: NeutralResult::Failed { diagnostic },
            } => {
                assert!(
                    diagnostic.starts_with("script protocol:")
                        || diagnostic.starts_with("script outputs."),
                    "{suffix}: {diagnostic}"
                );
            }
            other => panic!("{suffix}: {other:?}"),
        }
        assert!(observation.effect.stopped);
    }
}

// Catches: admitting unbounded limits, literal secret values or mutation without
// declared ownership/reconciliation through the generic configuration schema.
#[test]
fn script_policy_checks_limits_references_and_mutation_requirements() {
    let p = policy(false);
    for (field, value) in [
        ("version", json!(2)),
        ("timeout_secs", json!(0)),
        ("stdout_bytes", json!(1_048_576)),
        ("stderr_bytes", json!(0)),
        ("input_bytes", json!(0)),
        ("artifact_limit", json!(65)),
        ("secret_refs", json!({"KEY":"literal token"})),
        ("retry", json!("idempotent")),
        ("mutation", json!(true)),
    ] {
        let mut d = descriptor(ECHO, &p);
        let mut malformed = json!(p);
        malformed[field] = value;
        d.config.fields.get_mut("script").unwrap().default = Some(malformed);
        let instance = crate::workflows::catalog::ActivityInstance {
            descriptor: d.id.clone(),
            config: BTreeMap::new(),
            execution_policy: "local".into(),
        };
        let error = ScriptPolicy::resolve(&d, &instance).unwrap_err();
        let refusal = crate::workflows::neutral_api::refusal::classify(&format!(
            "host handler {}@{} refused: {error}",
            d.handler.name, d.handler.version
        ));
        assert_eq!(
            refusal,
            Some(crate::workflows::neutral_api::refusal::Refusal::Invalid),
            "{field}: {error}"
        );
    }
}

// Catches: rejecting explicit simple-command output or silently accepting
// structured mode's missing JSON on the same command.
#[test]
fn explicit_exit_status_accepts_plain_stdout_and_no_required_data() {
    let mut p = policy(false);
    p.output = OutputMode::ExitStatus {
        outcome: "ok".into(),
    };
    let (dir, _owner, effect, adapter) = prepared("print('plain command')", &p);
    let observation = adapter.invoke(&effect, dir.path());
    assert!(matches!(
        observation.effect.outcome,
        EffectOutcome::Completed {
            result: NeutralResult::Completed { outputs, .. }
        } if outputs.is_empty()
    ));
}

// Catches: custom operations requiring a kernel case, losing descriptor schemas
// on publication/replay, or bypassing the existing neutral owner to execute.
#[tokio::test]
async fn custom_descriptor_publishes_renderer_data_and_executes_through_neutral_actor() {
    let (dir, owner, run, _) = fixture(ECHO, &policy(false));
    let published = serde_json::to_value(&run.run.closure.descriptors[0]).unwrap();
    assert_eq!(published["id"]["namespace"], "custom");
    assert_eq!(
        published["handler"],
        json!({"name":"host.script","version":1})
    );
    assert_eq!(
        published["config"]["fields"]["script"]["value_type"],
        "object"
    );
    assert_eq!(
        published["inputs"]["fields"]["value"]["value_type"],
        "integer"
    );
    assert_eq!(
        published["outputs"]["fields"]["report"]["value_type"],
        "artifact_reference"
    );
    assert_eq!(published["outcomes"], json!(["ok"]));
    owner.neutral_host(Arc::new(Host {
        adapter: ScriptAdapter {
            runs_db: dir.path().join("runs.sqlite3"),
            input_directory: dir.path().join("inputs"),
            instance_socket: None,
        },
        workspace: dir.path().into(),
    }));
    super::super::runtime::run_actor(
        Arc::downgrade(&owner),
        run.run.id.clone(),
        Arc::new(Notify::new()),
    )
    .await;
    let finished = owner.store.neutral_execution(&run.run.id).unwrap();
    assert_eq!(
        finished.status,
        NeutralStatus::Completed {
            outcome: "done".into()
        }
    );
    assert_eq!(finished.outputs.unwrap().values["result"], json!(7));
    assert_eq!(finished.effects.len(), 1);
}

// Catches: interpreting missing post-write output as a safe failure, releasing its
// ownership on process stop, or reconciliation executing the mutating script again.
#[test]
fn mutation_with_lost_output_remains_uncertain_after_stop_replay_and_reconciliation() {
    let script = "from pathlib import Path; p=Path('writes'); p.write_text(p.read_text()+'x' if p.exists() else 'x')";
    let (dir, owner, effect, adapter) = prepared(script, &policy(true));
    let observation = adapter.invoke(&effect, dir.path());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("writes")).unwrap(),
        "x"
    );
    assert!(matches!(
        observation.effect.outcome,
        EffectOutcome::Uncertain { .. }
    ));
    assert!(observation.effect.stopped);
    let run = owner
        .neutral_effect_command(
            &effect.key.fence.run,
            EffectCommand::Observe {
                key: effect.key.clone(),
                observation: observation.effect,
            },
        )
        .unwrap();
    assert!(!run.effect(&effect.key).unwrap().settled());
    drop(owner);
    let owner =
        super::super::runtime::RuntimeOwner::acquire(&dir.path().join("runs.sqlite3")).unwrap();
    let replayed = owner
        .store
        .neutral_execution(&effect.key.fence.run)
        .unwrap();
    let observation = adapter.reconcile(replayed.effect(&effect.key).unwrap());
    assert!(observation.stopped);
    match observation.outcome {
        EffectOutcome::Uncertain { diagnostic } => {
            assert!(diagnostic.contains("Inspect the retained effect"))
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("writes")).unwrap(),
        "x"
    );
    assert!(replayed.attempt.unwrap().result.is_none());
}

// Catches: a delayed observation from the original script being attributed to an
// approved rerun, including the error-to-uncertainty fallback; current-generation
// identical uncertainty must still commit instead of deduplicating against generation 0.
#[tokio::test]
async fn delayed_original_observation_cannot_overwrite_the_approved_script_rerun() {
    use super::super::neutral_effects::EffectQuestion;
    use tokio::sync::oneshot;

    for late_reply in ["uncertain", "completed", "error"] {
        let (_dir, owner, original, adapter) = prepared(ECHO, &policy(false));
        let id = original.key.fence.run.clone();
        let unknown = adapter.reconcile(&original);
        let (release, held) = oneshot::channel();
        let old_done = Arc::new(Notify::new());
        owner.observe_neutral_future(
            id.clone(),
            &original,
            "held-original-observation".into(),
            Box::pin(async move { held.await.unwrap() }),
            old_done.clone(),
        );
        // The first lost reply and the operator's question/answer are real ledger
        // transitions, not hand-set rerun fields in a snapshot.
        owner
            .neutral_effect_command(
                &id,
                EffectCommand::Observe {
                    key: original.key.clone(),
                    observation: unknown.clone(),
                },
            )
            .unwrap();
        let run = owner.store.neutral_execution(&id).unwrap();
        owner
            .neutral_effect_command(
                &id,
                EffectCommand::Question {
                    key: original.key.clone(),
                    question: EffectQuestion {
                        revision: 1,
                        title: "Run the original again?".into(),
                        deadline_ms: run.deadline_ms,
                    },
                },
            )
            .unwrap();
        owner
            .neutral_effect_command(
                &id,
                EffectCommand::Answer {
                    key: original.key.clone(),
                    revision: 1,
                    approved: true,
                },
            )
            .unwrap();
        let claimed = owner
            .neutral_effect_command(
                &id,
                EffectCommand::Dispatch {
                    key: original.key.clone(),
                },
            )
            .unwrap();
        let rerun = claimed.effect(&original.key).unwrap().clone();
        let completed = EffectObservation {
            stopped: true,
            outcome: EffectOutcome::Completed {
                result: NeutralResult::Completed {
                    outcome: "ok".into(),
                    outputs: BTreeMap::from([("next".into(), json!(7))]),
                },
            },
        };
        release
            .send(match late_reply {
                "uncertain" => Ok(unknown.clone()),
                "completed" => Ok(completed.clone()),
                _ => Err("original reconciliation reply lost".into()),
            })
            .unwrap();
        old_done.notified().await;
        assert_eq!(
            owner.store.neutral_execution(&id).unwrap(),
            claimed,
            "{late_reply}: old observation changed the healthy rerun"
        );

        let current_done = Arc::new(Notify::new());
        let same_unknown = unknown.clone();
        owner.observe_neutral_future(
            id.clone(),
            &rerun,
            "current-observation".into(),
            Box::pin(async move { Ok(same_unknown) }),
            current_done.clone(),
        );
        current_done.notified().await;
        let current = owner.store.neutral_execution(&id).unwrap();
        assert!(
            current.sequence > claimed.sequence,
            "{late_reply}: identical current-generation result was lost"
        );
        assert_eq!(
            current.effect(&original.key).unwrap().observation.as_ref(),
            Some(&unknown)
        );
        assert!(current.attempt.as_ref().unwrap().result.is_none());

        owner.observe_neutral_future(
            id.clone(),
            &rerun,
            "current-completion".into(),
            Box::pin(async move { Ok(completed) }),
            current_done.clone(),
        );
        current_done.notified().await;
        let finished = owner.store.neutral_execution(&id).unwrap();
        assert_eq!(
            finished.attempt.as_ref().unwrap().result,
            Some(NeutralResult::Completed {
                outcome: "ok".into(),
                outputs: BTreeMap::from([("next".into(), json!(7))]),
            })
        );
    }
}

// Catches: parsing a valid truncated prefix as success or allowing unbounded
// stderr; input limits must refuse before the child can write.
#[test]
fn stream_and_input_limits_refuse_without_fabricating_success() {
    for (field, script) in [
        ("stdout", "print('x'*100)"),
        ("stderr", "import sys; print('x'*100,file=sys.stderr)"),
        (
            "input",
            "from pathlib import Path; Path('entered').write_text('yes')",
        ),
    ] {
        let mut p = policy(false);
        match field {
            "stdout" => p.stdout_bytes = 10,
            "stderr" => p.stderr_bytes = 10,
            _ => p.input_bytes = 1,
        }
        let (dir, _owner, effect, adapter) = prepared(script, &p);
        let observation = adapter.invoke(&effect, dir.path());
        assert!(matches!(
            observation.effect.outcome,
            EffectOutcome::Completed {
                result: NeutralResult::Failed { .. }
            }
        ));
        assert!(observation.effect.stopped);
        assert!(!dir.path().join("entered").exists());
    }
}

// Catches: process cancellation being reported as rollback certainty, or a
// cancelled owned worker continuing to write after stop was reported.
#[test]
fn cancellation_stops_owned_process_and_keeps_mutation_certainty_separate() {
    // Publish readiness only after the receipt is closed, so cancellation cannot interrupt its write.
    let script = "from pathlib import Path; import time; Path('entering').write_text('x'); Path('entering').rename('entered'); time.sleep(120); Path('late').write_text('bad')";
    let (dir, _owner, effect, adapter) = prepared(script, &policy(true));
    let worker_adapter = adapter.clone();
    let worker_effect = effect.clone();
    let workspace = dir.path().to_path_buf();
    let worker = std::thread::spawn(move || worker_adapter.invoke(&worker_effect, &workspace));
    let setup_deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
    while !dir.path().join("entered").exists() {
        assert!(
            !worker.is_finished(),
            "owned process ended before readiness"
        );
        assert!(
            std::time::Instant::now() < setup_deadline,
            "owned script readiness unavailable"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let request = adapter.cancel(&effect);
    assert!(matches!(request.outcome, EffectOutcome::Uncertain { .. }));
    assert!(!request.stopped);
    let observation = worker.join().unwrap();
    assert!(observation.effect.stopped);
    assert!(matches!(
        observation.effect.outcome,
        EffectOutcome::Uncertain { .. }
    ));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("entered")).unwrap(),
        "x"
    );
    assert!(!dir.path().join("late").exists());
}

// Catches: a wording change in a stored decision that makes retained runs
// unreadable. Fixture provenance: the public v2.1.2 source (before f5221fe0d1)
// stored the abandoned-activity diagnostic below; CONTRACT_VERSION stayed 1.
// The history is a real current ledger whose Answer event is rewritten to that
// text, with its digest recomputed as the v2.1.2 writer would have stored it.
#[test]
fn abandoned_script_history_stored_by_v2_1_2_stays_readable() {
    use super::super::neutral_effects::EffectQuestion;
    const V2_1_2: &str = "script output was lost and the operator abandoned the activity";
    const CURRENT: &str = "the activity result was lost and the operator abandoned the activity";
    let (dir, owner, original, adapter) = prepared(ECHO, &policy(false));
    let id = original.key.fence.run.clone();
    owner
        .neutral_effect_command(
            &id,
            EffectCommand::Observe {
                key: original.key.clone(),
                observation: adapter.reconcile(&original),
            },
        )
        .unwrap();
    let run = owner.store.neutral_execution(&id).unwrap();
    owner
        .neutral_effect_command(
            &id,
            EffectCommand::Question {
                key: original.key.clone(),
                question: EffectQuestion {
                    revision: 1,
                    title: "Run the original again?".into(),
                    deadline_ms: run.deadline_ms,
                },
            },
        )
        .unwrap();
    owner
        .neutral_effect_command(
            &id,
            EffectCommand::Answer {
                key: original.key.clone(),
                revision: 1,
                approved: false,
            },
        )
        .unwrap();
    let conn = rusqlite::Connection::open(dir.path().join("runs.sqlite3")).unwrap();
    let (sequence, document): (i64, String) = conn
        .query_row(
            "SELECT sequence,event_json FROM neutral_workflow_events WHERE run_id=?1 AND instr(event_json,?2)>0",
            rusqlite::params![id, CURRENT],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    for wording in [V2_1_2, "Operator declined to retry after losing the result"] {
        let retained: serde_json::Value =
            serde_json::from_str(&document.replace(CURRENT, wording)).unwrap();
        conn.execute(
            "UPDATE neutral_workflow_events SET event_json=?1, sha256=?2 WHERE run_id=?3 AND sequence=?4",
            rusqlite::params![
                retained.to_string(),
                crate::workflows::catalog::content_digest(&retained).unwrap(),
                id,
                sequence
            ],
        )
        .unwrap();

        let (snapshot, events) = owner.store.neutral_inspection(&id, 0, 500).unwrap();
        assert_eq!(snapshot.effect(&original.key).unwrap().answer, Some(false));
        let last = serde_json::to_string(events.last().unwrap()).unwrap();
        assert!(
            last.contains(wording),
            "retained wording was rewritten: {last}"
        );
    }
}
