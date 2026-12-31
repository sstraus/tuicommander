//! The one table of per-adapter recovery rules.
//!
//! The ledger asks `rule(descriptor)`; it never names an adapter. A new adapter that
//! needs a non-default rule adds one row here (next to the handler constant it owns).
//! History of the rule, newest last (all on 2026-11/12 `run/neutral_effects.rs`):
//! `fd53db469c` rerun a read-only script automatically; `e831cc8a18` same day: revert,
//! ask the operator; `6d253ddb6c` ask again while the process group may still run;
//! `a2db76d016` bind each observation to its rerun generation; `b8d8088142` settle
//! lost workers without a question; `f5221fe0d1` ask per uncertain tool-less model
//! slot. Final rule: a read-only effect whose result is lost may be re-run by the
//! operator; every mutating effect keeps its uncertainty and reconciliation.
use crate::workflows::catalog::{ActivityDescriptor, ReusableTarget};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rerun {
    /// The operator cannot re-run a lost original.
    Never,
    /// A read-only effect with a lost result may be re-run.
    ReadOnly,
    /// Only when the model may not have called tools (an empty tool policy).
    ReadOnlyWithoutModelTools,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RecoveryRule {
    pub rerun: Rerun,
    /// The operator may prove that the original process is gone.
    pub process_stop_provable: bool,
    /// A recorded uncertainty is never relabelled by a later observation or by generic recovery.
    pub uncertainty_immutable: bool,
}

const DEFAULT: RecoveryRule = RecoveryRule {
    rerun: Rerun::Never,
    process_stop_provable: false,
    uncertainty_immutable: false,
};
/// Reusable script targets run as one local process the operator can reason about.
const SCRIPT_TARGET: RecoveryRule = RecoveryRule {
    rerun: Rerun::ReadOnly,
    process_stop_provable: true,
    uncertainty_immutable: false,
};

const ADAPTERS: &[(&str, RecoveryRule)] = &[
    (
        super::native_model::HANDLER,
        RecoveryRule {
            rerun: Rerun::ReadOnlyWithoutModelTools,
            ..DEFAULT
        },
    ),
    (
        super::native_issue_publication::HANDLER,
        RecoveryRule {
            uncertainty_immutable: true,
            ..DEFAULT
        },
    ),
];

#[cfg(test)]
thread_local! {
    /// Rows a test adds to prove the ledger reads the table and nothing else.
    pub(super) static TEST_ADAPTERS: std::cell::RefCell<Vec<(String, RecoveryRule)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn rule(descriptor: &ActivityDescriptor) -> RecoveryRule {
    if matches!(descriptor.target, Some(ReusableTarget::Script { .. })) {
        return SCRIPT_TARGET;
    }
    #[cfg(test)]
    if let Some(rule) = TEST_ADAPTERS.with(|rows| {
        rows.borrow()
            .iter()
            .find(|(name, _)| *name == descriptor.handler.name)
            .map(|(_, rule)| *rule)
    }) {
        return rule;
    }
    ADAPTERS
        .iter()
        .find(|(name, _)| *name == descriptor.handler.name)
        .map_or(DEFAULT, |(_, rule)| *rule)
}

/// Read-only suggestions from the existing caller checks. They grant no command
/// authority and never prove a process stopped or a mutation did not happen.
pub(super) fn operator_view(
    store: &super::RunStore,
    snapshot: &super::neutral_execution::NeutralExecution,
    host: Option<&dyn crate::workflows::neutral_host::NeutralCatalogHost>,
    caller: Option<&super::NativeCaller>,
) -> serde_json::Value {
    use super::neutral_effects::EffectOutcome;
    use super::neutral_execution::NeutralStatus;
    use serde_json::json;
    let mut actions = vec!["inspect"];
    // The MCP path gate refuses `events` to a bot.
    let bot = matches!(caller, Some(super::NativeCaller::Agent(key))
        if crate::bots::is_bot_peer(key).unwrap_or(true));
    if !bot {
        actions.push("events");
    }
    let settling = super::neutral_api::settling_caller(store, &snapshot.run.id, caller);
    let mut unsettled = snapshot.status == NeutralStatus::Running;
    let mut recovery = Vec::new();
    if let Some(host) = host {
        let running = snapshot.status == NeutralStatus::Running;
        let authorized = host
            .authorize_answer(store, &snapshot.run.id, caller)
            .is_ok();
        let settling = settling.as_ref().ok().filter(|settling| {
            host.authorize_answer(store, &snapshot.run.id, settling.as_ref())
                .is_ok()
        });
        if running && settling.is_some() {
            actions.push("cancel");
        }
        for effect in snapshot.effects.values() {
            if running
                && authorized
                && super::neutral_views::pending(effect, snapshot, super::store::now_ms())
            {
                let action = if effect.invocation.descriptor.handler.name
                    == super::native_operator::HANDLER
                {
                    "operator_answer"
                } else {
                    "answer"
                };
                if (action != "operator_answer"
                    || matches!(caller, Some(super::NativeCaller::Owner)))
                    && !actions.contains(&action)
                {
                    actions.push(action);
                }
            }
            let Some(observation) = &effect.observation else {
                continue;
            };
            let EffectOutcome::Uncertain { diagnostic } = &observation.outcome else {
                continue;
            };
            if !effect.preparation.mutation || !effect.dispatched || effect.resources_released() {
                continue;
            }
            unsettled = true;
            if !settling.is_some_and(|settling| {
                host.authorize_effect_answer(
                    store,
                    &snapshot.run.id,
                    &effect.key,
                    settling.as_ref(),
                )
                .is_ok()
            }) {
                continue;
            }
            let stop_provable = observation.stopped
                || (cfg!(unix) && rule(&effect.invocation.descriptor).process_stop_provable);
            if !stop_provable {
                recovery.push(json!({"run_id":snapshot.run.id,"key":effect.key,
                    "event_cursor":snapshot.sequence,"diagnostic":diagnostic,
                    "recorded_stopped":false,"steps":["inspect"],
                    "stop_proof":"The original stop cannot be proven here. Do not cancel solely to resolve this effect, and do not repeat it while the outcome is unknown."}));
                continue;
            }
            if !running && !actions.contains(&"resolve_mutation") {
                actions.push("resolve_mutation");
            }
            let mut checks = vec![
                "Check the original worker/process is gone; resolve_mutation requires recorded stop evidence or the backend original-process stop proof.".to_owned(),
                "Inspect the original workspace diff, files and result using the retained diagnostic/reconciliation procedure. Record what actually happened; do not infer no effect from a missing reply.".into(),
                "Do not repeat or start another attempt while the original outcome remains unknown.".into(),
            ];
            // The subject names the project folder, whose HEAD a delivery never moves.
            if let Some((branch, commit)) = super::delivery_checkout::publication(effect) {
                checks.push(format!("Compare the tip of {branch} with {commit}, not the HEAD of the project folder. If they are equal, the commit of this story is already published."));
            }
            recovery.push(json!({
                "run_id":snapshot.run.id,"key":effect.key,"event_cursor":snapshot.sequence,
                "diagnostic":diagnostic,"subject":effect.invocation.subject,
                "recorded_stopped":observation.stopped,
                "checks":checks,
                "steps":if running { vec!["cancel","inspect","resolve_mutation"] } else { vec!["inspect","resolve_mutation"] },
                "command_fields":"Use a new command_id and the latest event_cursor as expected_sequence for each command. After cancel, inspect again; resolve_mutation needs this exact key and bounded evidence of the checks.",
                "after_resolution":"Resolution only releases retained ownership; it never resumes or repeats the mutation. Check the story and workspace. If the step is `deliver` and the tip of its delivery branch is already its commit, do not start the story again: tell the user the branch and the commit. A fresh start_delivery needs a NEW key: the old key returns this cancelled run. Edits left by the interrupted worker are not included in the new commit unless the new attempt changes those files. Check those edits explicitly; finish remaining work only after the outcome is known and fresh execution is already authorized."
            }));
        }
    }
    let mut view = json!({"next_actions":actions,"recovery":recovery});
    // The same text as a refused `cancel`: a bot must not take silence for a stop.
    if let Err(reason) = settling
        && unsettled
    {
        view["stop_refused"] = reason.into();
    }
    view
}
