//! Post-commit mail side effects. Workflow history is the source of truth;
//! a settled intent is neither a PTY delivery receipt nor an inbox ACK.
use super::neutral::{NeutralEvent, NeutralEventKind};
use super::neutral_effects::{EffectDecision, EffectKey, EffectQuestion};
use super::neutral_execution::{NeutralDecision, NeutralStatus, replay_until};
use super::runtime::RuntimeOwner;
use super::store::now_ms;
use crate::mail_subscriptions::{WorkflowMailFailure, accept_and_wake_workflow_event};
use crate::state::AppState;
use rusqlite::params;
use std::{sync::Arc, time::Duration};

const BATCH: u32 = 16;
const RETRY_DELAYS: [Duration; 2] = [Duration::from_millis(250), Duration::from_secs(1)];

pub(super) fn question_at(event: &NeutralEvent) -> Option<(&EffectKey, &EffectQuestion)> {
    let NeutralEventKind::Execution { decision, .. } = &event.kind else {
        return None;
    };
    let NeutralDecision::Effect { decision } = decision.as_ref() else {
        return None;
    };
    match decision.as_ref() {
        EffectDecision::Prepare { effect } => Some((&effect.key, effect.question.as_ref()?)),
        EffectDecision::Question { key, question } => Some((key, question)),
        _ => None,
    }
}

pub(super) fn spawn(owner: &Arc<RuntimeOwner>) {
    let updates = owner.neutral_mail_updates.clone();
    let owner = Arc::downgrade(owner);
    tokio::spawn(async move {
        // First pass on owner acquisition, even when no run actor has work.
        loop {
            for wait in std::iter::once(Duration::ZERO).chain(RETRY_DELAYS) {
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                let mut after = 0;
                let mut retry = false;
                loop {
                    let Some(owner) = owner.upgrade() else { return };
                    let Some(state) = owner.state.lock().upgrade() else {
                        return;
                    };
                    match tokio::task::spawn_blocking(move || dispatch_batch(&owner, &state, after))
                        .await
                    {
                        Ok(Ok((next, failed))) => {
                            retry |= failed;
                            let Some(next) = next else { break };
                            after = next;
                        }
                        Ok(Err(error)) => {
                            tracing::warn!(source = "workflows", %error, "Workflow mail scan failed");
                            retry = true;
                            break;
                        }
                        Err(error) => {
                            tracing::warn!(source = "workflows", %error, "Workflow mail worker failed");
                            retry = true;
                            break;
                        }
                    }
                }
                if !retry {
                    break;
                }
            }
            // Retry exhaustion leaves unsettled intents durable. Only a new
            // intent or owner acquisition starts another pass; no idle polling.
            updates.notified().await;
        }
    });
}

/// One blocking job at a time, in bounded chunks. A failed intent does not
/// prevent later intents from being attempted in the same pass.
pub(super) fn dispatch_batch(
    owner: &RuntimeOwner,
    state: &AppState,
    after: i64,
) -> Result<(Option<i64>, bool), String> {
    let escalation_next = super::neutral_escalation::dispatch(&owner.store, after)?;
    let conn = owner.store.connect()?;
    let rows = {
        let mut query = conn
            .prepare(
                "SELECT rowid,run_id,event_sequence,kind FROM neutral_run_mail_intents
             WHERE settled=0 AND rowid>?1 ORDER BY rowid LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        query
            .query_map(params![after, BATCH], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|e| e.to_string())?
    };
    let next = (rows.len() == BATCH as usize).then(|| rows.last().unwrap().0);
    let mut retry = false;
    for (rowid, run, sequence, kind) in rows {
        let result = (|| {
            if let Some((recipient, content)) = render(&conn, &run, sequence, &kind)? {
                match accept_and_wake_workflow_event(state, &run, sequence, &recipient, &content) {
                    Ok(_) => {}
                    Err(WorkflowMailFailure::Conflict) => {
                        // Never route changed bytes or a different recipient under the same key.
                        tracing::error!(source = "workflows", %run, sequence, "Workflow mail receipt conflict");
                    }
                    Err(WorkflowMailFailure::Storage(error)) => return Err(error),
                }
            }
            conn.execute(
                "UPDATE neutral_run_mail_intents SET settled=1 WHERE rowid=?1",
                [rowid],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })();
        if let Err(error) = result {
            tracing::warn!(source = "workflows", %run, sequence, %error, "Workflow mail intent not settled");
            retry = true;
        }
    }
    let next = next.into_iter().chain(escalation_next).min();
    Ok((next, retry))
}

fn render(
    conn: &rusqlite::Connection,
    run: &str,
    sequence: i64,
    kind: &str,
) -> Result<Option<(String, String)>, String> {
    // For a question, verify current state immediately before acceptance. For
    // terminal mail replay only through the event, so bytes are history-derived.
    let (snapshot, events) = replay_until(conn, run, (kind == "terminal").then_some(sequence))?;
    let Some(recipient) = snapshot.run.initiating_session.as_ref() else {
        return Ok(None);
    };
    let event = events
        .iter()
        .find(|event| event.sequence == sequence)
        .ok_or("Workflow mail intent event missing")?;
    let content = if kind == "clarification" {
        let Some((key, question)) = question_at(event) else {
            let text = super::neutral_escalation::notice(conn, &snapshot, event)?;
            return Ok(Some((recipient.clone(), text)));
        };
        let Ok(effect) = snapshot.effect(key) else {
            return Ok(None);
        };
        if !snapshot.effect_attempt_pending(key)
            || effect.question.as_ref() != Some(question)
            || effect.answer.is_some()
            || effect.cancel_started
            || effect.observation.is_some()
            || now_ms() >= question.deadline_ms
        {
            return Ok(None);
        }
        if effect.invocation.descriptor.handler.name != super::native_operator::HANDLER {
            return Ok(Some((
                recipient.clone(),
                format!(
                    "Workflow {run} needs approval: {} (event {sequence}). Inspect the run and use the existing operator API to respond.",
                    question.title
                ),
            )));
        }
        let request = super::native_operator::request(&effect.invocation.inputs)?;
        format!(
            "Workflow {} in project {} needs clarification at step {}: {}\nRun: {run} (event {sequence}).\nCall workflow with action=neutral and input={{\"action\":\"inspect\",\"run_id\":\"{run}\"}} to read the current question and answer requirements. An authorized operator can use input.action=operator_answer.",
            effect.invocation.publication.id,
            effect.invocation.publication.project,
            request.source_node,
            question.title,
        )
    } else {
        let status = match &snapshot.status {
            NeutralStatus::Completed { outcome } => format!("completed ({outcome})"),
            NeutralStatus::Cancelled => "cancelled".into(),
            NeutralStatus::Expired => "expired".into(),
            NeutralStatus::Limited { .. } => "reached a limit".into(),
            NeutralStatus::Failed { .. } => "failed".into(),
            NeutralStatus::Running => {
                return Err("Workflow terminal mail intent is not terminal".into());
            }
        };
        let publication = &snapshot.run.request.publication;
        let evidence = if super::neutral_escalation::verification_needed(&snapshot) {
            format!(
                "\n{}\nThis PR cannot merge. Continue unrelated work; a new head needs a new review.",
                super::neutral_model_request::untrusted_remote_text(
                    &super::neutral_escalation::verification_detail(&snapshot)
                )
            )
        } else {
            String::new()
        };
        format!(
            "Workflow {} in project {} {status} at step {}.\nRun: {run} (event {sequence}).\nCall workflow with action=neutral and input={{\"action\":\"inspect\",\"run_id\":\"{run}\"}} for the result.{evidence}",
            publication.id, publication.project, snapshot.node,
        )
    };
    Ok(Some((recipient.clone(), content)))
}
