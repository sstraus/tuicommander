//! Read-only presentation derived from verified ledger replay, never current draft graphs.
use super::neutral_effects::NeutralEffect;
use super::neutral_execution::{NeutralDecision, NeutralExecution, NeutralStatus, replay_observed};
use super::store::RunStore;
use crate::workflows::WorkflowStore;
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn display_name(project: &str, id: &str) -> Result<String, String> {
    WorkflowStore::open()?
        .connect()?
        .query_row(
            "SELECT name FROM neutral_workflow_drafts WHERE project=?1 AND id=?2",
            rusqlite::params![project, id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map(|name| name.unwrap_or_else(|| id.into()))
        .map_err(|e| e.to_string())
}

pub(super) fn pending(effect: &NeutralEffect, snapshot: &NeutralExecution, now: i64) -> bool {
    snapshot.status == NeutralStatus::Running
        && snapshot.deadline_ms > now
        && !effect.cancel_started
        && effect.answer.is_none()
        // An approval asks before dispatch; a run-again question asks after an
        // uncertain observation. Both wait on the operator.
        && (effect.observation.is_none() || effect.rerun_candidate())
        && effect
            .question
            .as_ref()
            .is_some_and(|q| q.deadline_ms > now)
}

impl RunStore {
    pub(crate) fn neutral_inspection_view(
        &self,
        id: &str,
        after: i64,
        limit: usize,
        host: Option<&dyn crate::workflows::neutral_host::NeutralCatalogHost>,
        caller: Option<&super::NativeCaller>,
    ) -> Result<Value, String> {
        if after < 0 || limit == 0 || limit > crate::workflows::neutral_api::model::MAX_EVENT_PAGE {
            return Err(crate::workflows::neutral_api::refusal::INVALID_CURSOR.into());
        }
        let mut conn = self.connect()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut states: BTreeMap<String, BTreeMap<String, &str>> = BTreeMap::new();
        let (snapshot, events) = replay_observed(&tx, id, None, |current, decision| {
            let nodes = states.entry(current.execution.clone()).or_default();
            match decision {
                NeutralDecision::Route { .. } | NeutralDecision::Finish { .. } => {
                    nodes.insert(current.node.clone(), "completed");
                }
                NeutralDecision::Failure { .. } => {
                    nodes.insert(current.node.clone(), "failed");
                }
                _ => {}
            }
            Ok(())
        })?;
        let now = super::store::now_ms();
        let approvals = snapshot.effects.values().filter(|e| pending(e, &snapshot, now))
            .map(|effect| json!({"key":effect.key,"question":effect.question,
                "operator_request": (effect.invocation.descriptor.handler.name == super::native_operator::HANDLER)
                    .then(|| effect.invocation.inputs.get("request")).flatten()}))
            .collect::<Vec<_>>();
        let resource_waits: Vec<_> = if snapshot.status == NeutralStatus::Running {
            snapshot
                .effects
                .values()
                .filter(|e| !e.cancel_started && e.observation.is_none())
                .filter_map(|e| e.resource_wait.as_ref())
                .collect()
        } else {
            Vec::new()
        };
        let waiting = !approvals.is_empty();
        let nodes = states.entry(snapshot.execution.clone()).or_default();
        nodes.insert(
            snapshot.node.clone(),
            match snapshot.status {
                NeutralStatus::Running if waiting => "waiting",
                NeutralStatus::Running if snapshot.wait_due_ms.is_some() => "timer_wait",
                NeutralStatus::Running if !resource_waits.is_empty() => "resource_wait",
                NeutralStatus::Running => "current",
                NeutralStatus::Failed { .. } => "failed",
                NeutralStatus::Completed { .. } => "completed",
                _ => "stopped",
            },
        );
        let started = events.first().map(|e| e.at_ms);
        let updated = events.last().map(|e| e.at_ms);
        // A timer arm, approval or write is not another condition check.
        // Only a successful read effect supplies check evidence; a bare
        // completion has no preparation metadata to establish that it read.
        // Select it from the complete ledger before paging the events.
        let last_checked_at_ms = events.iter().rev().find_map(|event| {
            let super::neutral::NeutralEventKind::Execution { decision, .. } = &event.kind else {
                return None;
            };
            let NeutralDecision::Effect { decision } = decision.as_ref() else {
                return None;
            };
            let super::neutral_effects::EffectDecision::Observe {
                key,
                result:
                    Some(NeutralDecision::Complete {
                        result: super::neutral_execution::NeutralResult::Completed { .. },
                        ..
                    }),
                ..
            } = decision.as_ref()
            else {
                return None;
            };
            let effect = snapshot.effects.get(&key.digest)?;
            (!effect.preparation.mutation
                && effect.invocation.descriptor.handler.name != super::native_operator::HANDLER
                && effect.invocation.descriptor.handler.name != "host.approval")
                .then_some(event.at_ms)
        });
        let next_check_at_ms = (snapshot.status == NeutralStatus::Running)
            .then_some(snapshot.wait_due_ms)
            .flatten();

        let acp_bindings: Vec<_> = snapshot
            .effects
            .values()
            .filter_map(|effect| {
                effect.model_session.as_ref().map(|session| {
                    json!({"effect": effect.key, "connection_id": session.connection,
                        "session_id": session.session, "generation": session.generation})
                })
            })
            .collect();
        let operator = super::neutral_recovery::operator_view(self, &snapshot, host, caller);
        let mut progress = json!({"node_states": nodes, "next_actions":operator["next_actions"], "recovery":operator["recovery"], "waiting_on_approval": !approvals.is_empty(),
            "acp_bindings": acp_bindings,
            "escalations": super::neutral_escalation::list(&tx, id)?,
            "name": display_name(&snapshot.run.request.publication.project, &snapshot.run.request.publication.id)?,
            "last_checked_at_ms":last_checked_at_ms,"next_check_at_ms":next_check_at_ms,
            "server_now_ms":now,"approvals":approvals,"resource_waits":resource_waits,"started_ms": started,"updated_ms":updated,
            "publication": WorkflowStore::open()?.neutral_publication_view(snapshot.publication.as_ref().clone())?});
        if let Some(reason) = operator.get("stop_refused") {
            progress["stop_refused"] = reason.clone();
        }
        let events = events
            .into_iter()
            .filter(|e| e.sequence > after)
            .take(limit)
            .collect::<Vec<_>>();
        tx.commit().map_err(|e| e.to_string())?;
        Ok(json!({"snapshot":snapshot,"events":events,"progress":progress}))
    }
}
