//! Durable attention records share the event transaction and cursor transport.
use super::{
    neutral::{NeutralEvent, NeutralEventKind},
    neutral_effects::{EffectDecision, EffectOutcome},
    neutral_execution::{NeutralDecision, NeutralExecution, NeutralResult, NeutralStatus},
    neutral_script::short_explanation,
    store::RunStore,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::path::Path;

/// Reason of the record of a story delivery that ended blocked.
const BLOCKED: &str = "blocked";

/// The records that keep the item of an ended run open. A reason can carry the
/// digest of its effect after a colon. The Owner's dismissal deletes these
/// records; the run, its events and its other records stay.
const ENDED: &str = "substr(reason||':',1,instr(reason||':',':')-1) IN ('blocked','failed','expired','limited','lost','verification_needed')";

pub(super) fn record(
    conn: &Connection,
    run: &NeutralExecution,
    event: &NeutralEvent,
    was_running: bool,
) -> Result<bool, String> {
    let reason = if was_running && run.status != NeutralStatus::Running {
        match &run.status {
            NeutralStatus::Expired => Some("expired"),
            NeutralStatus::Failed { .. } => Some("failed"),
            NeutralStatus::Limited { .. } => Some("limited"),
            NeutralStatus::Completed { .. } if verification_needed(run) => {
                Some("verification_needed")
            }
            // Other workflows use this outcome for work that is only pending.
            NeutralStatus::Completed { outcome }
                if outcome == BLOCKED
                    && run
                        .run
                        .request
                        .request_id
                        .starts_with(super::plan_delivery::RUN_PREFIX) =>
            {
                Some(BLOCKED)
            }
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
                "needs_input" | "agent_error" | "exhausted"
            ) || (was_running && outcome == "lost") =>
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
            if has_workflow_notice(run) && reason != "question" { "pending" } else { "not_applicable" }],
    ).map(|count| count != 0).map_err(|e| e.to_string())
}

/// A run that a trigger started tells the user of its attention events by Telegram.
fn has_workflow_notice(run: &NeutralExecution) -> bool {
    run.run.request.request_id.starts_with("trigger:")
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
    let mut query = conn.prepare("SELECT rowid,run_id,event_sequence FROM neutral_run_escalations WHERE telegram_state='pending' AND rowid>?1 ORDER BY rowid LIMIT 16").map_err(|e| e.to_string())?;
    let rows = query
        .query_map([after], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(|e| e.to_string())?;
    let next = (rows.len() == 16).then(|| rows.last().unwrap().0);
    for (_, run, sequence) in rows {
        crate::telegram::workflow_notice(store.clone(), run, sequence);
    }
    Ok(next)
}

/// The text of one attention event, the same in mail and Telegram. It depends only
/// on the recorded event, so a repeated send has the same bytes.
pub(super) fn notice(
    conn: &Connection,
    run: &NeutralExecution,
    event: &NeutralEvent,
) -> Result<String, String> {
    let id = &run.run.id;
    let sequence = event.sequence;
    let records = list(conn, id)?;
    let reason = records
        .iter()
        .find(|record| record["sequence"] == sequence)
        .and_then(|record| record["reason"].as_str())
        .ok_or("Workflow escalation intent missing")?;
    let mut step = String::new();
    let mut explanation = String::new();
    if let NeutralEventKind::Execution { decision, .. } = &event.kind
        && let NeutralDecision::Effect { decision } = decision.as_ref()
        && let EffectDecision::Observe {
            key, observation, ..
        } = decision.as_ref()
    {
        step = format!(
            " at step {}",
            run.effect(key)?.invocation.descriptor.id.name
        );
        if let EffectOutcome::Uncertain { diagnostic } = &observation.outcome {
            // Not every step redacts its diagnostic. Redact before the cut, which can split a secret.
            let diagnostic = crate::redaction::redact_secrets(diagnostic);
            explanation = format!("{}\n", short_explanation(&diagnostic).trim());
        }
    }
    Ok(format!(
        "Workflow {id} needs attention: {reason}{step} (event {sequence}).\n{explanation}Inspect the run and use the existing operator API to respond."
    ))
}

impl RunStore {
    /// Read source-owned escalations and their current replayed state, without a queue copy.
    pub(crate) fn attention_items(
        &self,
    ) -> Result<Vec<crate::boss_attention::AttentionItem>, String> {
        let conn = self.connect()?;
        let mut query = conn
            .prepare("SELECT DISTINCT run_id FROM neutral_run_escalations ORDER BY run_id")
            .map_err(|error| error.to_string())?;
        let runs = query
            .query_map([], |row| row.get::<_, String>(0))
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            .map_err(|error| error.to_string())?;
        let bots = crate::bots::list_at(&crate::db::path(crate::db::TUIC_DB), false)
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
            let questions = question_items(&run, now);
            if questions.is_empty() {
                items.extend(interrupted_item(&run, &bots));
            }
            items.extend(questions);
            if run.status == NeutralStatus::Running {
                items.extend(status_item(&run));
                continue;
            }
            match self.ended_item(&run) {
                Ok(item) => items.extend(item),
                Err(error) => {
                    tracing::warn!(source="workflows",run_id=%id,%error,"Cannot read ended run");
                }
            }
        }
        Ok(items)
    }

    /// A run that ended blocked, failed, expired, limited or with a lost worker.
    /// A dismissal closes the item; a newer delivery or a finished story also
    /// closes the item of a delivery. Ended runs stay out of `add_questions`, so
    /// no start sends them again.
    fn ended_item(
        &self,
        run: &NeutralExecution,
    ) -> Result<Option<crate::boss_attention::AttentionItem>, String> {
        let record: Option<(i64, i64)> = self
            .connect()?
            .query_row(
                &format!(
                    "SELECT json_extract(ended.event_json,'$.at_ms'),e.event_sequence
                     FROM neutral_run_escalations e JOIN neutral_workflow_events ended
                       ON ended.run_id=e.run_id AND ended.sequence=e.event_sequence
                     WHERE e.run_id=?1 AND {ENDED} ORDER BY e.event_sequence DESC LIMIT 1"
                ),
                params![run.run.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        let Some((ended_ms, sequence)) = record else {
            return Ok(None);
        };
        if verification_needed(run) {
            let newer: bool = self
                .connect()?
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM neutral_trigger_intents old
                 JOIN neutral_trigger_intents newer ON newer.project=old.project
                   AND newer.binding_id=old.binding_id AND newer.resource=old.resource
                 WHERE old.run_id=?1 AND newer.rowid>old.rowid
                   AND (json_extract(newer.document,'$.event.values.head')<>?2
                     OR (newer.run_id IS NOT NULL AND newer.run_id<>?1)))",
                    params![
                        run.run.id,
                        run.run.request.inputs.get("head").and_then(Value::as_str)
                    ],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if newer {
                return Ok(None);
            }
        }
        let request = &run.run.request;
        let mut native = None;
        let mut item = status_item(run);
        if request
            .request_id
            .starts_with(super::plan_delivery::RUN_PREFIX)
        {
            let input = &request.inputs["story"];
            let story = input["id"].as_str().ok_or("delivery story absent")?;
            let prefix = super::neutral_api::delivery_prefix(story)?;
            if self
                .neutral_runs_with_request_prefix(&request.publication.project, &prefix)?
                .first()
                .is_none_or(|(newest, _)| *newest != run.run.id)
            {
                return Ok(None);
            }
            // DEFERRED (2026-12-27) — a story of an external backend is not read here:
            // this snapshot must not wait for its adapter. A newer delivery or a
            // dismissal closes that item.
            let project = &request.publication.project;
            if crate::story_adapter::binding::is_native(Path::new(project)) {
                native = crate::stories::story_backend_for(project)?
                    .get_story(story)
                    .ok();
            }
            if native.as_ref().is_some_and(|story| {
                use crate::stories::StoryStatus;
                story.archived || matches!(story.status, StoryStatus::Done | StoryStatus::WontFix)
            }) {
                return Ok(None);
            }
            if matches!(&run.status, NeutralStatus::Completed { outcome } if outcome == BLOCKED) {
                item = Some(self.blocked_delivery_item(run, sequence)?);
            }
        }
        Ok(item.map(|item| crate::boss_attention::AttentionItem {
            options: vec![crate::boss_attention::OptionLabel {
                id: "dismiss".into(),
                label: "Dismiss".into(),
            }],
            plan_id: native.as_ref().map(|story| story.plan_id.clone()),
            story: native.as_ref().map(Into::into),
            since_ms: Some(ended_ms),
            ..item
        }))
    }

    fn blocked_delivery_item(
        &self,
        run: &NeutralExecution,
        ended: i64,
    ) -> Result<crate::boss_attention::AttentionItem, String> {
        use crate::boss_attention::{AttentionItem, AttentionKind, AttentionTarget};
        let last_step: Option<String> = self
            .connect()?
            .query_row(
                "SELECT json_extract(event_json,'$.kind.decision.decision.key.digest')
                 FROM neutral_workflow_events
                 WHERE run_id=?1 AND sequence<=?2
                   AND json_extract(event_json,'$.kind.decision.type')='effect'
                   AND json_extract(event_json,'$.kind.decision.decision.key.digest') IS NOT NULL
                 ORDER BY sequence DESC LIMIT 1",
                params![run.run.id, ended],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        let step = last_step
            .and_then(|digest| run.effects.get(&digest))
            .map_or("none", |effect| {
                effect.invocation.descriptor.id.name.as_str()
            });
        Ok(AttentionItem {
            id: format!("workflow:{}", run.run.id),
            kind: AttentionKind::DeliveryBlocked,
            title: run_title(run),
            detail: format!("Last failed step: {step}"),
            project: run.run.request.publication.project.clone(),
            target: Some(AttentionTarget::Workflow {
                run_id: run.run.id.clone(),
            }),
            ..Default::default()
        })
    }

    /// The item stays closed: a run that already ended gets no new record that
    /// `ENDED` matches, also when its worker is found lost later.
    pub(super) fn dismiss_ended_run(&self, run: &str) -> Result<(), String> {
        self.connect()?
            .execute(
                &format!("DELETE FROM neutral_run_escalations WHERE run_id=?1 AND {ENDED}"),
                params![run],
            )
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// Claim before the outbound call. A lost send reply is uncertain, not retried.
    pub(crate) fn claim_escalation_notice(&self, run: &str, sequence: i64) -> Result<bool, String> {
        self.connect()?.execute("UPDATE neutral_run_escalations SET telegram_state='uncertain' WHERE run_id=?1 AND event_sequence=?2 AND telegram_state='pending'", params![run, sequence]).map(|count| count == 1).map_err(|e| e.to_string())
    }
    pub(crate) fn settle_escalation_notice(&self, run: &str, sequence: i64) -> Result<(), String> {
        self.connect()?.execute("UPDATE neutral_run_escalations SET telegram_state='confirmed' WHERE run_id=?1 AND event_sequence=?2 AND telegram_state='uncertain'", params![run, sequence]).map(|_| ()).map_err(|e| e.to_string())
    }

    /// The Telegram text of one attention event.
    pub(crate) fn escalation_notice(&self, run: &str, sequence: i64) -> Result<String, String> {
        let conn = self.connect()?;
        let (snapshot, events) =
            super::neutral_execution::replay_until(&conn, run, Some(sequence))?;
        let event = events
            .last()
            .filter(|event| event.sequence == sequence)
            .ok_or("Workflow escalation event missing")?;
        notice(&conn, &snapshot, event)
    }
}

/// The story of a delivery, or the workflow. The kind of the item names the state.
fn run_title(run: &NeutralExecution) -> String {
    let request = &run.run.request;
    let publication = &request.publication;
    if request
        .request_id
        .starts_with(super::plan_delivery::RUN_PREFIX)
        && let Some(title) = request.inputs["story"]["title"].as_str()
    {
        return title.to_owned();
    }
    super::neutral_views::display_name(&publication.project, &publication.id).unwrap_or_else(
        |error| {
            tracing::warn!(source="workflows",run_id=%run.run.id,%error,"Cannot read workflow name");
            publication.id.clone()
        },
    )
}

/// Only the opt-in evidence contract gives this new terminal outcome attention.
pub(super) fn verification_needed(run: &NeutralExecution) -> bool {
    matches!(&run.status, NeutralStatus::Completed { outcome } if outcome == "verification_needed")
        && run.effects.values().any(|effect| {
            effect.invocation.descriptor.id.version >= 2
                && effect.invocation.descriptor.handler.name
                    == "installed.github.pull_request.snapshot"
        })
}

pub(super) fn verification_detail(run: &NeutralExecution) -> String {
    let body = run
        .effects
        .values()
        .filter(|effect| {
            effect.invocation.descriptor.handler.name == "installed.github.pull_request.review"
                && effect
                    .invocation
                    .inputs
                    .get("event")
                    .and_then(Value::as_str)
                    == Some("COMMENT")
        })
        .find_map(|effect| effect.invocation.inputs.get("body").and_then(Value::as_str))
        .unwrap_or("Exact-head review evidence is missing or malformed.");
    let head = run
        .run
        .request
        .inputs
        .get("head")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    format!(
        "Verification needed at head {head}. {}",
        short_explanation(body)
    )
}

/// A failed, expired or limited run, or a lost worker.
fn status_item(run: &NeutralExecution) -> Option<crate::boss_attention::AttentionItem> {
    use crate::boss_attention::{AttentionItem, AttentionKind, AttentionTarget};
    // Lost is a typed worker outcome, not an inference from an exit code.
    let lost = run.attempt.as_ref().is_some_and(|attempt| {
        matches!(attempt.result.as_ref(), Some(NeutralResult::Completed { outcome, .. }) if outcome == "lost")
            || run.effects.values().any(|effect| effect.key.fence == attempt.fence
                && matches!(effect.observation.as_ref().map(|value| &value.outcome),
                    Some(EffectOutcome::Completed { result: NeutralResult::Completed { outcome, .. } }) if outcome == "lost"))
    });
    let detail = match &run.status {
        NeutralStatus::Failed { diagnostic } => short_explanation(diagnostic),
        NeutralStatus::Expired => "Workflow expired".into(),
        NeutralStatus::Limited { reason } => reason.clone(),
        NeutralStatus::Completed { .. } if verification_needed(run) => verification_detail(run),
        NeutralStatus::Running if lost => "Worker lost; no automatic resume".into(),
        NeutralStatus::Completed { outcome } if outcome == "lost" => {
            "Worker lost; no automatic resume".into()
        }
        _ => return None,
    };
    Some(AttentionItem {
        id: format!("workflow:{}", run.run.id),
        kind: if verification_needed(run) {
            AttentionKind::Workflow
        } else if lost
            || matches!(&run.status, NeutralStatus::Completed { outcome } if outcome == "lost")
        {
            AttentionKind::LostWorker
        } else if run.status == NeutralStatus::Expired {
            AttentionKind::RunTimedOut
        } else {
            AttentionKind::RunFailed
        },
        title: run_title(run),
        detail,
        project: run.run.request.publication.project.clone(),
        target: Some(AttentionTarget::Workflow {
            run_id: run.run.id.clone(),
        }),
        ..Default::default()
    })
}

/// A running run that cannot continue because the result of its current step is
/// unknown, for example after a quit. It ends when the run is settled. A run of a
/// bot with paused triggers has no item.
fn interrupted_item(
    run: &NeutralExecution,
    bots: &[crate::bots::Bot],
) -> Option<crate::boss_attention::AttentionItem> {
    use crate::boss_attention::{AttentionItem, AttentionKind, AttentionTarget, BotAttribution};
    let starter = run.run.initiating_session.as_ref();
    let bot = starter.and_then(|starter| bots.iter().find(|bot| bot.owns_session(starter)));
    if bot.is_some_and(|bot| bot.definition.triggers_paused) {
        return None;
    }
    let (step, diagnostic) = run.effects.values().find_map(|effect| {
        let Some(EffectOutcome::Uncertain { diagnostic }) =
            effect.observation.as_ref().map(|value| &value.outcome)
        else {
            return None;
        };
        // A rerun candidate asks its own "run it again?" question.
        (!effect.resources_released()
            && !effect.rerun_candidate()
            && run.effect_attempt_pending(&effect.key))
        .then_some((&effect.invocation.descriptor.id.name, diagnostic))
    })?;
    Some(AttentionItem {
        id: format!("workflow:{}", run.run.id),
        kind: AttentionKind::Workflow,
        title: match bot {
            Some(bot) => format!("{} › Run interrupted", bot.definition.name),
            None => "Run interrupted".into(),
        },
        detail: format!(
            "Workflow run {} stopped at step {step}, result unknown: {}. No work has been resumed.",
            run.run.id,
            short_explanation(&crate::redaction::redact_secrets(diagnostic))
        ),
        project: run.run.request.publication.project.clone(),
        bot: bot.map(|bot| BotAttribution {
            id: bot.id.clone(),
            name: bot.definition.name.clone(),
        }),
        target: Some(AttentionTarget::Workflow {
            run_id: run.run.id.clone(),
        }),
        ..Default::default()
    })
}

/// The open questions of one run, shared by Needs you and the notice sweep.
fn question_items(run: &NeutralExecution, now: i64) -> Vec<crate::boss_attention::AttentionItem> {
    use crate::boss_attention::{AttentionItem, AttentionKind, AttentionTarget};
    run.effects
        .values()
        .filter(|effect| super::neutral_views::pending(effect, run, now))
        .map(|effect| AttentionItem {
            id: format!("workflow:{}:{}", run.run.id, effect.key.digest),
            kind: AttentionKind::Workflow,
            title: effect
                .question
                .as_ref()
                .map(|question| question.title.clone())
                .unwrap_or_else(|| "Workflow needs you".into()),
            detail: "Workflow question".into(),
            project: run.run.request.publication.project.clone(),
            target: Some(AttentionTarget::Workflow {
                run_id: run.run.id.clone(),
            }),
            ..Default::default()
        })
        .collect()
}

impl RunStore {
    /// Reads only the active runs that wait for the user or recorded an
    /// uncertain step or a lost worker. Ended runs stay out: their items stay
    /// until a dismissal, so every start would send all of them again. One unreadable run
    /// is a warning, so it cannot stop the notices of every other question.
    pub(crate) fn add_questions(
        &self,
        result: &mut crate::boss_attention::BossAttention,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let mut query = conn.prepare("SELECT run_id FROM neutral_run_summaries s WHERE active=1 AND (json_extract(value_json,'$.waiting_on_approval')=1 OR EXISTS (SELECT 1 FROM neutral_run_escalations e WHERE e.run_id=s.run_id AND (e.reason LIKE 'uncertain:%' OR e.reason LIKE 'lost:%')))").map_err(|e| e.to_string())?;
        let runs = query
            .query_map([], |row| row.get::<_, String>(0))
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            .map_err(|e| e.to_string())?;
        // Without the bots only the interrupted runs are missing, not the questions.
        let bots = crate::bots::list_at(&crate::db::path(crate::db::TUIC_DB), false)
            .inspect_err(|error| result.warnings.push(error.to_string()))
            .ok();
        for id in runs {
            match self.current_neutral_execution(&id) {
                Ok(run) => {
                    let questions = question_items(&run, super::store::now_ms());
                    if questions.is_empty()
                        && let Some(bots) = &bots
                        && let Some(item) = interrupted_item(&run, bots)
                        // The workflow notice already tells the user of such a run.
                        && (item.bot.is_some() || !has_workflow_notice(&run))
                    {
                        result.items.push(item);
                    }
                    result.items.extend(questions);
                    result.items.extend(status_item(&run));
                }
                Err(error) => result.warnings.push(format!("Workflow {id}: {error}")),
            }
        }
        Ok(())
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
        let input = serde_json::from_value(json!({
            "name":"Build Bot", "botType":"orchestrator", "harness":"ego",
            "runConfig":{"name":"bot", "command":"ego", "args":["acp"]},
            "repositoryScope":"all_registered_read_write", "notesFolder":"/notes",
            "triggersPaused":false, "contractVersion":"1", "currentSessionBinding":"bot-session"
        }))
        .unwrap();
        let bot = crate::bots::create_at(&crate::db::path(crate::db::TUIC_DB), input, 1).unwrap();
        owner
            .store
            .connect()
            .unwrap()
            .execute(
                "UPDATE neutral_workflow_runs SET initiating_session='bot-session' WHERE id=?1",
                [&run.run.id],
            )
            .unwrap();
        // Catches: a delivery that a quit left uncertain, whose bot turn had
        // already ended, is visible only in the bot's conversation.
        let stopped = format!(
            "Workflow run {} stopped at step increment, result unknown: reply lost. No work has been resumed.",
            run.run.id
        );
        let mut alone = crate::boss_attention::BossAttention::default();
        alone.add_runs(owner.store.attention_items().unwrap());
        assert_eq!(alone.items.len(), 1);
        assert_eq!(alone.items[0].bot.as_ref().unwrap().id, bot.id);
        assert_eq!(alone.items[0].title, "Build Bot › Run interrupted");
        assert_eq!(alone.items[0].detail, stopped);
        // Catches: the phone and Telegram notices never hear of the stopped run.
        let mut notices = crate::boss_attention::BossAttention::default();
        owner.store.add_questions(&mut notices).unwrap();
        assert_eq!(notices.items.len(), 1);
        assert_eq!(notices.items[0].detail, stopped);
        let mut with_turn = crate::boss_attention::BossAttention::default();
        // Catches: a run that joins the older one of two unread notices.
        for (seq, request) in [(4, "Plan"), (5, "Deliver")] {
            with_turn.items.push(crate::boss_attention::AttentionItem {
                id: format!("bot:{}:interrupted:{seq}", bot.id),
                detail: format!("Interrupted request: {request}."),
                ..Default::default()
            });
        }
        with_turn.add_runs(owner.store.attention_items().unwrap());
        assert_eq!(with_turn.items.len(), 2);
        assert_eq!(with_turn.items[0].detail, "Interrupted request: Plan.");
        assert_eq!(
            with_turn.items[1].detail,
            format!("Interrupted request: Deliver. {stopped}")
        );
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
        let items = owner.store.attention_items().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail, "Workflow expired");
        assert!(!expired.effect(&key).unwrap().resources_released());
        let records = list(&owner.store.connect().unwrap(), &run.run.id).unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(records[1]["reason"], "uncertain");
        assert_eq!(records[1]["effect"], key.digest);
        assert_eq!(records[2]["reason"], "expired");
        assert!(records[2]["effect"].is_null());
        assert_eq!(records[2]["sequence"], expired.sequence);
        // Catches: an ended run whose item no action closes, and a dismissal
        // that also drops the record of the unresolved mutation.
        assert_eq!(
            items[0].kind,
            crate::boss_attention::AttentionKind::RunTimedOut
        );
        assert_eq!(items[0].since_ms, Some(run.deadline_ms));
        assert_eq!(items[0].options[0].id, "dismiss");
        owner.store.dismiss_ended_run(&run.run.id).unwrap();
        assert_eq!(owner.store.attention_items().unwrap(), vec![]);
        let kept = list(&owner.store.connect().unwrap(), &run.run.id).unwrap();
        assert_eq!(kept, records[..2]);
        // Catches: a worker found lost after the end, for example at a restart,
        // that opens the dismissed item again.
        let mut late = owner
            .store
            .neutral_events_after(&run.run.id, run.sequence, 500)
            .unwrap()
            .pop()
            .unwrap();
        late.kind = NeutralEventKind::Execution {
            command: Box::new(NeutralExecutionCommand::Step),
            decision: Box::new(NeutralDecision::Effect {
                decision: Box::new(EffectDecision::Observe {
                    key,
                    observation: EffectObservation {
                        stopped: true,
                        outcome: EffectOutcome::Completed {
                            result: NeutralResult::Completed {
                                outcome: "lost".into(),
                                outputs: Default::default(),
                            },
                        },
                    },
                    result: None,
                }),
            }),
        };
        let conn = owner.store.connect().unwrap();
        assert!(!record(&conn, &expired, &late, false).unwrap());
        assert_eq!(list(&conn, &run.run.id).unwrap(), kept);
        assert_eq!(owner.store.attention_items().unwrap(), vec![]);
    }
}
