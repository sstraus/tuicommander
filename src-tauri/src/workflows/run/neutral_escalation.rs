//! Durable attention records share the event transaction and cursor transport.
use super::{
    neutral::{NeutralEvent, NeutralEventKind},
    neutral_effects::{EffectDecision, EffectOutcome},
    neutral_execution::{NeutralDecision, NeutralExecution, NeutralResult, NeutralStatus},
    store::RunStore,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

pub(super) fn record(
    conn: &Connection,
    run: &NeutralExecution,
    event: &NeutralEvent,
    was_running: bool,
) -> Result<bool, String> {
    let reason = if was_running && run.status != NeutralStatus::Running {
        match run.status {
            NeutralStatus::Expired => Some("expired"),
            NeutralStatus::Failed { .. } => Some("failed"),
            NeutralStatus::Limited { .. } => Some("limited"),
            _ => None,
        }
    } else if super::neutral_mail::question_at(event).is_some() {
        Some("question")
    } else if let NeutralEventKind::Execution { decision, .. } = &event.kind
        && let NeutralDecision::Effect { decision } = decision.as_ref()
        && let EffectDecision::Observe { observation, .. } = decision.as_ref()
    {
        match &observation.outcome {
            EffectOutcome::Uncertain { .. } => Some("uncertain"),
            EffectOutcome::Completed {
                result: NeutralResult::Completed { outcome, .. },
            } if matches!(
                outcome.as_str(),
                "needs_input" | "agent_error" | "lost" | "exhausted"
            ) =>
            {
                Some(outcome.as_str())
            }
            _ => None,
        }
    } else {
        None
    };
    let Some(reason) = reason else {
        return Ok(false);
    };
    // Observation refreshes can retain the same uncertainty while proving stop.
    // Deduplicate by the exact effect's first attention event, not by elapsed time.
    if let NeutralEventKind::Execution { decision, .. } = &event.kind
        && let NeutralDecision::Effect { decision } = decision.as_ref()
        && let EffectDecision::Observe { key, .. } = decision.as_ref()
    {
        let identity = format!("{reason}:{}", key.digest);
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM neutral_run_escalations WHERE run_id=?1 AND reason=?2)",
            params![run.run.id, identity], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if exists {
            return Ok(false);
        }
        return insert(conn, run, event, &identity);
    }
    insert(conn, run, event, reason)
}

fn insert(
    conn: &Connection,
    run: &NeutralExecution,
    event: &NeutralEvent,
    reason: &str,
) -> Result<bool, String> {
    conn.execute(
        "INSERT OR IGNORE INTO neutral_run_escalations(run_id,event_sequence,reason,telegram_state) VALUES (?1,?2,?3,?4)",
        params![run.run.id, event.sequence, reason,
            if run.run.request.request_id.starts_with("trigger:") { "pending" } else { "not_applicable" }],
    ).map(|count| count != 0).map_err(|e| e.to_string())
}

pub(super) fn list(conn: &Connection, run: &str) -> Result<Vec<Value>, String> {
    let mut query = conn.prepare("SELECT event_sequence,reason,telegram_state FROM neutral_run_escalations WHERE run_id=?1 ORDER BY event_sequence").map_err(|e| e.to_string())?;
    query.query_map([run], |row| {
        let identity: String = row.get(1)?;
        let (reason, effect) = attention_identity(&identity);
        Ok(json!({"sequence":row.get::<_, i64>(0)?,"reason":reason,"effect":effect,"telegram":row.get::<_, String>(2)?}))
    })
        .and_then(|rows| rows.collect()).map_err(|e| e.to_string())
}

fn attention_identity(identity: &str) -> (&str, Option<&str>) {
    match identity.split_once(':') {
        Some((reason, effect)) => (reason, Some(effect)),
        None => (identity, None),
    }
}

pub(super) fn dispatch(store: &RunStore, after: i64) -> Result<Option<i64>, String> {
    let conn = store.connect()?;
    let mut query = conn.prepare("SELECT rowid,run_id,event_sequence,reason FROM neutral_run_escalations WHERE telegram_state='pending' AND rowid>?1 ORDER BY rowid LIMIT 16").map_err(|e| e.to_string())?;
    let rows = query
        .query_map([after], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(|e| e.to_string())?;
    let next = (rows.len() == 16).then(|| rows.last().unwrap().0);
    for (_, run, sequence, reason) in rows {
        let (reason, _) = attention_identity(&reason);
        crate::telegram::workflow_notice(store.clone(), run, sequence, reason.to_owned());
    }
    Ok(next)
}

impl RunStore {
    /// Read source-owned escalations and their current replayed state, without a queue copy.
    pub(crate) fn attention_items(
        &self,
    ) -> Result<Vec<crate::boss_attention::AttentionItem>, String> {
        use crate::boss_attention::{AttentionItem, AttentionKind, AttentionTarget};
        let conn = self.connect()?;
        let mut query = conn
            .prepare("SELECT DISTINCT run_id FROM neutral_run_escalations ORDER BY run_id")
            .map_err(|error| error.to_string())?;
        let runs = query
            .query_map([], |row| row.get::<_, String>(0))
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            .map_err(|error| error.to_string())?;
        let mut items = Vec::new();
        for id in runs {
            let run = match self.neutral_execution(&id) {
                Ok(run) => run,
                Err(error) => {
                    tracing::warn!(source="workflows",run_id=%id,%error,"Cannot read workflow attention ledger");
                    continue;
                }
            };
            let now = super::store::now_ms();
            let questions = run
                .effects
                .values()
                .filter(|effect| super::neutral_views::pending(effect, &run, now));
            for effect in questions {
                items.push(AttentionItem {
                    id: format!("workflow:{id}:{}", effect.key.digest),
                    kind: AttentionKind::Workflow,
                    title: effect
                        .question
                        .as_ref()
                        .map(|question| question.title.clone())
                        .unwrap_or_else(|| "Workflow needs you".into()),
                    detail: "Workflow question".into(),
                    options: Vec::new(),
                    project: run.run.request.publication.project.clone(),
                    connection_id: None,
                    plan_id: None,
                    story: None,
                    bot: None,
                    target: Some(AttentionTarget::Workflow { run_id: id.clone() }),
                });
            }
            // Lost is a typed worker outcome, not an inference from an exit code.
            let lost = run.attempt.as_ref().is_some_and(|attempt| {
                matches!(attempt.result.as_ref(), Some(NeutralResult::Completed { outcome, .. }) if outcome == "lost")
                    || run.effects.values().any(|effect| effect.key.fence == attempt.fence
                        && matches!(effect.observation.as_ref().map(|value| &value.outcome),
                            Some(EffectOutcome::Completed { result: NeutralResult::Completed { outcome, .. } }) if outcome == "lost"))
            });
            let reason = match &run.status {
                NeutralStatus::Failed { diagnostic } => Some(diagnostic.clone()),
                NeutralStatus::Expired => Some("Workflow expired".into()),
                NeutralStatus::Limited { reason } => Some(reason.clone()),
                NeutralStatus::Running if lost => Some("Worker lost; no automatic resume".into()),
                NeutralStatus::Completed { outcome } if outcome == "lost" => {
                    Some("Worker lost; no automatic resume".into())
                }
                _ => None,
            };
            if let Some(reason) = reason {
                items.push(AttentionItem {
                    id: format!("workflow:{id}"),
                    kind: if lost || matches!(&run.status, NeutralStatus::Completed { outcome } if outcome == "lost") { AttentionKind::LostWorker } else { AttentionKind::Workflow },
                    title: if lost { "Worker lost".into() } else { "Workflow needs you".into() },
                    detail: reason, options: Vec::new(), project: run.run.request.publication.project.clone(),
                    connection_id: None, plan_id: None, story: None, bot: None,
                    target: Some(AttentionTarget::Workflow { run_id: id }),
                });
            }
        }
        Ok(items)
    }

    /// Claim before the outbound call. A lost send reply is uncertain, not retried.
    pub(crate) fn claim_escalation_notice(&self, run: &str, sequence: i64) -> Result<bool, String> {
        self.connect()?.execute("UPDATE neutral_run_escalations SET telegram_state='uncertain' WHERE run_id=?1 AND event_sequence=?2 AND telegram_state='pending'", params![run, sequence]).map(|count| count == 1).map_err(|e| e.to_string())
    }
    pub(crate) fn settle_escalation_notice(&self, run: &str, sequence: i64) -> Result<(), String> {
        self.connect()?.execute("UPDATE neutral_run_escalations SET telegram_state='confirmed' WHERE run_id=?1 AND event_sequence=?2 AND telegram_state='uncertain'", params![run, sequence]).map(|_| ()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::run::{
        neutral_effects::{
            EffectCommand, EffectObservation, EffectPreparation, EffectQuestion, NeutralEffect,
        },
        neutral_execution::NeutralExecutionCommand,
        neutral_execution_tests::{fixture, step},
        neutral_runtime::NeutralInvocation,
    };
    // Catches a locally admitted trigger's durable question never reaching the
    // Telegram transport, using another event identity, or sending twice on replay.
    #[cfg(unix)]
    #[tokio::test]
    async fn local_trigger_escalation_delivers_the_same_record_to_telegram_once() {
        let f = crate::workflows::run::neutral_trigger_fixture::fixture();
        let _config = crate::config::set_config_dir_override(f._dir.path().join("config"));
        f.enable(f.draft.clone(), 0);
        let admissions = f.admit(crate::workflows::run::neutral_trigger_fixture::event());
        let id = admissions[0].run_id.as_ref().unwrap();
        let (run, _) = f.owner.drive_neutral_turn(id).unwrap();
        assert!(run.run.request.request_id.starts_with("trigger:"));
        assert!(run.run.initiating_session.is_none());
        let (activity, attempt) = run.pending_invocations()[0];
        let effect = NeutralEffect::prepare(
            NeutralInvocation {
                fence: attempt.fence.clone(),
                publication: run.publication.clone(),
                descriptor: run.descriptor(activity).unwrap().clone(),
                instance: run.publication.definition.instances[activity].clone(),
                inputs: attempt.inputs.clone(),
                subject: attempt.subject.clone(),
            },
            EffectPreparation {
                mutation: true,
                resources: ["workspace".into()].into(),
                approval: Some(EffectQuestion {
                    revision: 1,
                    title: "Approve trigger write?".into(),
                    deadline_ms: run.deadline_ms,
                }),
                model_tools: None,
                hold_resources_for_run: false,
            },
        )
        .unwrap();
        f.owner
            .neutral_effect_command(
                id,
                EffectCommand::Prepare {
                    effect: Box::new(effect),
                },
            )
            .unwrap();
        let pending = list(&f.owner.store.connect().unwrap(), id).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0]["reason"], "question");
        assert_eq!(pending[0]["telegram"], "pending");
        let sequence = pending[0]["sequence"].as_i64().unwrap();
        let requests = crate::telegram::deliver_workflow_notice_for_test(
            &f.owner.store,
            id,
            sequence,
            pending[0]["reason"].as_str().unwrap(),
        )
        .await;
        assert_eq!(requests.len(), 1, "replayed delivery must not post twice");
        assert!(requests[0].0.ends_with("/sendMessage"));
        assert_eq!(requests[0].1["chat_id"], 1111111);
        assert_eq!(
            requests[0].1["text"],
            format!(
                "Workflow {id} needs attention: question (event {sequence}). Inspect the run and use the existing operator API to respond."
            )
        );
        let confirmed = list(&f.owner.store.connect().unwrap(), id).unwrap();
        assert_eq!(confirmed.len(), 1);
        assert_eq!(confirmed[0]["sequence"], sequence);
        assert_eq!(confirmed[0]["telegram"], "confirmed");
    }

    // Catches duplicate attention on a receipt retry, silent questions, and an
    // expired run dropping the unresolved mutation's attention or resource claim.
    #[tokio::test]
    async fn attention_is_atomic_with_question_uncertainty_and_expiry() {
        let (dir, owner, run, at) = fixture(30, false);
        let _config = crate::config::set_config_dir_override(dir.path().join("config"));
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        *owner.state.lock() = std::sync::Arc::downgrade(&state);
        let run = step(&owner, &run, "enter", at);
        let run = step(&owner, &run, "activation", at);
        let (_, attempt) = run.pending_invocations()[0];
        let effect = NeutralEffect::prepare(
            NeutralInvocation {
                fence: attempt.fence.clone(),
                publication: run.publication.clone(),
                descriptor: run.descriptor(0).unwrap().clone(),
                instance: run.publication.definition.instances[0].clone(),
                inputs: attempt.inputs.clone(),
                subject: attempt.subject.clone(),
            },
            EffectPreparation {
                mutation: true,
                resources: ["workspace".into()].into(),
                approval: Some(EffectQuestion {
                    revision: 1,
                    title: "Approve?".into(),
                    deadline_ms: at + 1000,
                }),
                model_tools: None,
                hold_resources_for_run: false,
            },
        )
        .unwrap();
        let key = effect.key.clone();
        let mut cursor = state.event_bus.subscribe();
        let command = NeutralExecutionCommand::Effect {
            command: EffectCommand::Prepare {
                effect: Box::new(effect),
            },
        };
        let run = owner
            .neutral_command_at(&run.run.id, "question", run.sequence, command.clone(), at)
            .unwrap();
        owner
            .neutral_command_at(&run.run.id, "question", run.sequence - 1, command, at)
            .unwrap();
        let mut wakes = Vec::new();
        while let Ok(event) = cursor.try_recv() {
            if let crate::state::AppEvent::WorkflowRunChanged { payload, .. } = event {
                wakes.push(payload);
            }
        }
        assert_eq!(
            wakes.len(),
            1,
            "receipt retry must not emit a second cursor SSE wake"
        );
        assert_eq!(wakes[0]["sequence"], run.sequence);
        assert_eq!(
            list(&owner.store.connect().unwrap(), &run.run.id)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            list(&owner.store.connect().unwrap(), &run.run.id).unwrap()[0]["reason"],
            "question"
        );
        let run = owner
            .neutral_command_at(
                &run.run.id,
                "answer",
                run.sequence,
                NeutralExecutionCommand::Effect {
                    command: EffectCommand::Answer {
                        key: key.clone(),
                        revision: 1,
                        approved: true,
                    },
                },
                at,
            )
            .unwrap();
        let run = owner
            .neutral_command_at(
                &run.run.id,
                "dispatch",
                run.sequence,
                NeutralExecutionCommand::Effect {
                    command: EffectCommand::Dispatch { key: key.clone() },
                },
                at,
            )
            .unwrap();
        let run = owner
            .neutral_command_at(
                &run.run.id,
                "uncertain",
                run.sequence,
                NeutralExecutionCommand::Effect {
                    command: EffectCommand::Observe {
                        key: key.clone(),
                        observation: EffectObservation {
                            stopped: false,
                            outcome: EffectOutcome::Uncertain {
                                diagnostic: "reply lost".into(),
                            },
                        },
                    },
                },
                at,
            )
            .unwrap();
        let expired = owner
            .neutral_command_at(
                &run.run.id,
                "expire",
                run.sequence,
                NeutralExecutionCommand::Step,
                run.deadline_ms,
            )
            .unwrap();
        owner
            .neutral_command_at(
                &run.run.id,
                "expire",
                run.sequence,
                NeutralExecutionCommand::Step,
                run.deadline_ms,
            )
            .unwrap();
        assert_eq!(expired.status, NeutralStatus::Expired);
        assert!(!expired.effect(&key).unwrap().resources_released());
        let records = list(&owner.store.connect().unwrap(), &run.run.id).unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(records[1]["reason"], "uncertain");
        assert_eq!(records[1]["effect"], key.digest);
        assert_eq!(records[2]["reason"], "expired");
        assert!(records[2]["effect"].is_null());
        assert_eq!(records[2]["sequence"], expired.sequence);
    }
}
