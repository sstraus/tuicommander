//! The existing run actor's neutral branch. Retained preparation and approval
//! never replace current host admission. Reconciliation never invokes again.
use super::neutral_effects::{
    EffectCommand, EffectKey, EffectObservation, EffectOutcome, EffectPreparation, EffectQuestion,
    NeutralEffect,
};
use super::neutral_execution::{
    NeutralAttemptFence, NeutralExecution, NeutralExecutionCommand as Command, NeutralStatus,
};
use super::runtime::RuntimeOwner;
use super::store::now_ms;
use crate::workflows::catalog::{ActivityDescriptor, ActivityInstance, content_digest};
use crate::workflows::neutral_admission::{HostContext, HostRegistry};
use crate::workflows::neutral_publication::NeutralPublication;
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use tokio::sync::Notify;

pub(crate) type ObservationFuture =
    Pin<Box<dyn Future<Output = Result<EffectObservation, String>> + Send>>;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NeutralInvocation {
    pub fence: NeutralAttemptFence,
    pub publication: Arc<NeutralPublication>,
    pub descriptor: ActivityDescriptor,
    pub instance: ActivityInstance,
    pub inputs: BTreeMap<String, Value>,
    pub subject: Option<BTreeMap<String, Value>>,
}

/// Backend-installed service boundary. prepare resolves actual mutation and
/// resource semantics without performing the operation. Native adapters keep
/// their own permission/resource invariants in addition to this ledger.
pub(crate) trait NeutralHost: Send + Sync {
    fn context(&self, invocation: &NeutralInvocation) -> Result<Box<dyn HostContext>, String>;
    fn context_for_execution(
        &self,
        root: &NeutralInvocation,
        _invocation: &NeutralInvocation,
        _snapshot: &NeutralExecution,
    ) -> Result<Box<dyn HostContext>, String> {
        self.context(root)
    }
    fn registry(&self) -> HostRegistry<'_>;
    /// Authoring intent only. The returned value is never a dispatch permit.
    fn preview(&self, invocation: &NeutralInvocation) -> Result<EffectPreparation, String> {
        let context = self.context(invocation)?;
        let mut invocation = invocation.clone();
        invocation.instance = self.registry().admit_resolved(
            context.as_ref(),
            &invocation.publication,
            &invocation.descriptor,
            &invocation.instance,
            &invocation.inputs,
            invocation.subject.as_ref(),
        )?;
        self.prepare(&invocation)
    }
    /// Deterministic for the same resolved invocation, including its absolute
    /// approval deadline. Re-admission compares the retained preparation digest;
    /// do not regenerate a relative-to-now deadline when an approval resumes.
    fn prepare(&self, invocation: &NeutralInvocation) -> Result<EffectPreparation, String>;
    fn invoke_effect(&self, effect: NeutralEffect) -> ObservationFuture;
    /// This may observe by retained handle or precommitted correlation. It must
    /// not dispatch or synthesize a new operation when the handle is missing.
    fn reconcile(&self, _effect: NeutralEffect) -> ObservationFuture {
        Box::pin(async { Err("neutral host cannot reconcile the original effect".into()) })
    }
    fn cancel(&self, _effect: NeutralEffect) -> ObservationFuture {
        Box::pin(async { Err("neutral host has no proven stop for the original effect".into()) })
    }
    /// Evidence about the original attempt, asked before an operator-approved
    /// rerun. An error says the original process group may still be running. It
    /// never proves that the group is ours (its id may be reused), so the runtime
    /// puts the text to the operator as a new question instead of failing or
    /// starting a second copy. No process is ever signalled on this evidence.
    fn original_stopped(&self, _effect: &NeutralEffect) -> Result<(), String> {
        Ok(())
    }
    /// The effect settled or its run ended: drop what `original_stopped` reads.
    fn forget_original(&self, _effect: &NeutralEffect) {}
    /// False while the host lacks the caller binding of this run, as after a
    /// restart: the run then waits for a resume instead of failing its next step.
    fn rebind(&self, _store: &super::RunStore, _run: &str) -> Result<(), String> {
        Ok(())
    }
    fn bound(&self, _run: &str) -> bool {
        true
    }
    /// Reobserve long-lived effects at this interval while retaining active observers.
    fn reconciliation_interval_ms(&self) -> Option<i64> {
        None
    }
    fn periodically_reconciles(&self, _effect: &NeutralEffect) -> bool {
        false
    }
    /// A host-owned question may expire independently of the run deadline.
    fn question_deadline_ms(&self, _effect: &NeutralEffect) -> Option<i64> {
        None
    }
}

pub(super) fn admitted(
    host: &dyn NeutralHost,
    snapshot: &NeutralExecution,
    invocation: &mut NeutralInvocation,
    parent: Option<&NeutralInvocation>,
) -> Result<(), String> {
    let registry = host.registry();
    let ancestors = snapshot.ancestor_invocations()?;
    let root = ancestors.first().unwrap_or(parent.unwrap_or(invocation));
    let mut context = host.context_for_execution(root, invocation, snapshot)?;
    for parent in &ancestors {
        context = registry.subflow_context(context.as_ref(), &parent.descriptor, &parent.inputs)?;
    }
    invocation.instance = registry.admit_resolved(
        context.as_ref(),
        &invocation.publication,
        &invocation.descriptor,
        &invocation.instance,
        &invocation.inputs,
        invocation.subject.as_ref(),
    )?;
    if matches!(
        invocation.descriptor.target,
        Some(crate::workflows::catalog::ReusableTarget::Subflow { .. })
    ) {
        registry.subflow_context(context.as_ref(), &invocation.descriptor, &invocation.inputs)?;
    }
    Ok(())
}

impl RuntimeOwner {
    // DEFERRED (2026-11-10) — native provider installation belongs to 008;
    // owned-protocol tests install the invocation port directly.
    #[cfg(test)]
    pub(super) fn neutral_host(&self, host: Arc<dyn NeutralHost>) {
        *self.neutral_host.lock() = Some(host);
    }

    /// Callback and approval entry point: exact command identity and sequence
    /// converge in the same IMMEDIATE transaction as graph decisions.
    pub(super) fn neutral_effect_command(
        &self,
        id: &str,
        command: EffectCommand,
    ) -> Result<NeutralExecution, String> {
        self.neutral_effect_command_for_generation(id, command, None)
    }

    fn neutral_effect_command_for_generation(
        &self,
        id: &str,
        command: EffectCommand,
        generation: Option<u32>,
    ) -> Result<NeutralExecution, String> {
        let command_id = format!("effect:{}", content_digest(&command)?);
        loop {
            let snapshot = self.store.neutral_projection(&self.store.connect()?, id)?;
            let command_id = match &command {
                EffectCommand::Observe { key, .. } => {
                    let current = snapshot.effect(key)?.reruns;
                    // A future belongs to the dispatch/reconciliation that created
                    // it, not to whichever rerun is current when it finishes. The
                    // expected sequence below makes this check atomic with admission.
                    if generation.is_some_and(|expected| expected != current) {
                        return Ok(snapshot);
                    }
                    if current > 0 {
                        format!("{command_id}:rerun{current}")
                    } else {
                        command_id.clone()
                    }
                }
                _ => command_id.clone(),
            };
            match self.neutral_command(
                id,
                &command_id,
                snapshot.sequence,
                Command::Effect {
                    command: command.clone(),
                },
            ) {
                Err(error)
                    if crate::workflows::neutral_api::refusal::is_sequence_changed(&error) =>
                {
                    continue;
                }
                result => {
                    if let (Ok(next), EffectCommand::Observe { key, .. }) = (&result, &command)
                        && let Ok(effect) = next.effect(key)
                        && effect.settled()
                        && let Some(host) = self.neutral_host.lock().clone()
                    {
                        host.forget_original(effect);
                    }
                    return result;
                }
            }
        }
    }

    /// An error says that another try can still save the result. A result that the
    /// rules of the run refuse, or that `retries_used` could not save, leaves an
    /// explicit uncertainty; the real result always goes first.
    fn save_neutral_observation(
        &self,
        id: &str,
        key: &EffectKey,
        observation: EffectObservation,
        generation: u32,
        retries_used: bool,
    ) -> Result<(), String> {
        let save = |observation| {
            let command = EffectCommand::Observe {
                key: key.clone(),
                observation,
            };
            self.neutral_effect_command_for_generation(id, command.clone(), Some(generation))
                .map(|_| ())
                .map_err(|error| {
                    let refused = self
                        .store
                        .current_neutral_execution(id)
                        .is_ok_and(|run| run.decide_effect(&command, now_ms()).is_err());
                    (error, refused)
                })
        };
        let Err((error, refused)) = save(observation) else {
            return Ok(());
        };
        if !refused && !retries_used {
            return Err(error);
        }
        // Malformed/lost completion is not proof that a write did not occur.
        // Keep ownership and an explicit uncertainty.
        match save(EffectObservation {
            outcome: EffectOutcome::Uncertain {
                diagnostic: format!("neutral effect observation refused: {error}"),
            },
            stopped: false,
        }) {
            Ok(()) => Ok(()),
            Err((error, true)) if refused => {
                tracing::warn!(source = "workflows", run = %id, %error, "Neutral observation refused");
                Ok(())
            }
            Err((error, _)) => Err(error),
        }
    }

    pub(super) fn drive_neutral_turn(&self, id: &str) -> Result<(NeutralExecution, bool), String> {
        for _ in 0..32 {
            let snapshot = self.store.neutral_projection(&self.store.connect()?, id)?;
            if snapshot.status != NeutralStatus::Running {
                return Ok((snapshot, false));
            }
            let result = self.neutral_command(
                id,
                &format!("daemon:neutral-step:{}", snapshot.sequence),
                snapshot.sequence,
                Command::Step,
            );
            let next = match result {
                Ok(next) => next,
                Err(error)
                    if crate::workflows::neutral_api::refusal::is_sequence_changed(&error) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            if next.sequence == snapshot.sequence {
                return Ok((next, false));
            }
        }
        self.store
            .neutral_projection(&self.store.connect()?, id)
            .map(|snapshot| (snapshot, true))
    }

    fn neutral_run_unbound(&self, id: &str) -> bool {
        self.neutral_host
            .lock()
            .as_ref()
            .is_some_and(|host| !host.bound(id))
    }

    fn fail_neutral_preparation(
        &self,
        snapshot: &NeutralExecution,
        fence: &NeutralAttemptFence,
        diagnostic: String,
    ) -> Result<bool, String> {
        self.neutral_command(
            &snapshot.run.id,
            &format!("daemon:neutral-preparation-refused:{}", fence.activation),
            snapshot.sequence,
            Command::Fail {
                fence: fence.clone(),
                diagnostic,
            },
        )?;
        Ok(true)
    }

    #[cfg(test)]
    pub(super) fn dispatch_neutral(
        self: &Arc<Self>,
        snapshot: &NeutralExecution,
        notify: &Arc<Notify>,
    ) -> Result<bool, String> {
        self.dispatch_neutral_or_ask(snapshot, notify, false)
    }

    /// `retries_used` says that the backoff of the actor reached its limit. A
    /// step that still cannot start then waits for the operator.
    fn dispatch_neutral_or_ask(
        self: &Arc<Self>,
        snapshot: &NeutralExecution,
        notify: &Arc<Notify>,
        retries_used: bool,
    ) -> Result<bool, String> {
        let host = self.neutral_host.lock().clone();
        for (activity, attempt) in snapshot.pending_invocations() {
            let mut invocation = NeutralInvocation {
                fence: attempt.fence.clone(),
                publication: snapshot.publication.clone(),
                descriptor: snapshot.descriptor(activity)?.clone(),
                instance: snapshot.publication.definition.instances[activity].clone(),
                inputs: attempt.inputs.clone(),
                subject: attempt.subject.clone(),
            };
            let existing = snapshot.effect_for(&attempt.fence);
            // A question belongs only to this activation. Try siblings rather
            // than letting the first waiting slot starve independent diagnosis.
            if existing.is_some_and(|effect| !effect.approved()) {
                continue;
            }
            let admission = host
                .as_ref()
                .ok_or_else(|| "neutral host provider unavailable".to_owned())
                .and_then(|host| admitted(host.as_ref(), snapshot, &mut invocation, None));
            if let Err(diagnostic) = admission {
                // No adapter call took place. An existing approved effect still
                // has no claim and must never use its old approval as authority.
                if existing.is_some() {
                    continue;
                }
                self.neutral_command(
                    &snapshot.run.id,
                    &format!("daemon:neutral-refused:{}", attempt.fence.activation),
                    snapshot.sequence,
                    Command::Fail {
                        fence: attempt.fence.clone(),
                        diagnostic,
                    },
                )?;
                return Ok(true);
            }
            if matches!(
                invocation.descriptor.target,
                Some(crate::workflows::catalog::ReusableTarget::Subflow { .. })
            ) {
                self.neutral_command(
                    &snapshot.run.id,
                    &format!("daemon:neutral-subflow:{}", attempt.fence.activation),
                    snapshot.sequence,
                    Command::EnterSubflow {
                        fence: attempt.fence.clone(),
                    },
                )?;
                return Ok(true);
            }
            if !snapshot.dispatch_capacity() {
                continue;
            }
            let host = host.as_ref().expect("admitted provider");
            let prepared = host
                .prepare(&invocation)
                .and_then(|preparation| NeutralEffect::prepare(invocation, preparation));
            let prepared = match prepared {
                Ok(prepared) => prepared,
                Err(diagnostic) if existing.is_none() => {
                    return self.fail_neutral_preparation(snapshot, &attempt.fence, diagnostic);
                }
                // A changed or unavailable re-preparation never grants authority,
                // and cannot prevent independent candidates from being examined.
                Err(_) => continue,
            };
            let (effect, sequence) = if let Some(effect) = existing {
                if effect.key != prepared.key {
                    continue;
                }
                (effect.clone(), snapshot.sequence)
            } else {
                let retained = match self.neutral_effect_command(
                    &snapshot.run.id,
                    EffectCommand::Prepare {
                        effect: Box::new(prepared.clone()),
                    },
                ) {
                    Ok(retained) => retained,
                    Err(diagnostic) => {
                        return self.fail_neutral_preparation(snapshot, &attempt.fence, diagnostic);
                    }
                };
                if retained.status != NeutralStatus::Running || !prepared.approved() {
                    return Ok(true);
                }
                (prepared, retained.sequence)
            };
            // Current permission and current resolved resource/approval policy
            // are checked above on every dispatch, including resumed approval.
            if effect.reruns > 0
                && let Err(diagnostic) = host.original_stopped(&effect)
            {
                // The original attempt may still run. The operator decides again,
                // with the evidence in the question; nothing starts meanwhile.
                self.ask_operator(
                    snapshot,
                    &effect,
                    format!(
                        "{diagnostic}. Verify it is the original script and stop it, then answer run again; or abandon the activity."
                    ),
                )?;
                return Ok(true);
            }
            // A write behind an unsettled issue publication waits. The event that
            // settles the publication wakes this run.
            if super::native_issue_publication::admit_mutation(snapshot, &effect).is_err() {
                continue;
            }
            let dispatch_id = if effect.reruns > 0 {
                format!("effect-dispatch:{}:{}", effect.key.digest, effect.reruns)
            } else {
                format!("effect-dispatch:{}", effect.key.digest)
            };
            let claimed = match self.neutral_command(
                &snapshot.run.id,
                &dispatch_id,
                sequence,
                Command::Effect {
                    command: EffectCommand::Dispatch {
                        key: effect.key.clone(),
                    },
                },
            ) {
                Ok(claimed) => claimed,
                // Without a saved claim the adapter was not entered, so another
                // try and an abandon are both safe.
                Err(error)
                    if retries_used
                        && existing.is_some()
                        && !crate::workflows::neutral_api::refusal::is_sequence_changed(&error) =>
                {
                    let id = &effect.invocation.descriptor.id;
                    let activation = effect.key.fence.activation;
                    tracing::warn!(source = "workflows", run = %snapshot.run.id, activation, %error, "Neutral dispatch asks the operator");
                    self.ask_operator(
                        snapshot,
                        &effect,
                        format!(
                            "{}.{} could not start: {error}. Try again, or abandon the activity?",
                            id.namespace, id.name
                        ),
                    )?;
                    return Ok(true);
                }
                Err(error) => return Err(error),
            };
            if claimed.effect(&effect.key)?.resource_wait.is_some() {
                if claimed.sequence > snapshot.sequence {
                    return Ok(true);
                }
                continue;
            }
            let effect = claimed.effect(&effect.key)?.clone();
            if !effect.dispatched {
                // Expired approval settled this branch without adapter entry.
                return Ok(true);
            }
            let call = format!("invoke:{}:{}", effect.reruns, effect.key.digest);
            // Dispatch is durable, but a panicking host constructor has no observer.
            let future = host.invoke_effect(effect.clone());
            self.neutral_effect_calls.lock().insert(call.clone());
            self.observe_neutral_future(
                snapshot.run.id.clone(),
                &effect,
                call,
                future,
                notify.clone(),
            );
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn observe_neutral_future(
        self: &Arc<Self>,
        run: String,
        effect: &NeutralEffect,
        call: String,
        future: ObservationFuture,
        notify: Arc<Notify>,
    ) {
        let key = effect.key.clone();
        let generation = effect.reruns;
        let remaining = if call.starts_with("cancel:") {
            if super::native_agent::is_model(&effect.invocation.descriptor.handler.name) {
                super::neutral_model_adapter::CANCEL_OBSERVATION_TIMEOUT
            } else {
                std::time::Duration::from_secs(5)
            }
        } else {
            std::time::Duration::from_millis(self.store.current_neutral_execution(&run).map_or(
                5_000,
                |snapshot| {
                    if snapshot.status == NeutralStatus::Running {
                        snapshot.deadline_ms.saturating_sub(now_ms()).max(0) as u64
                    } else {
                        5_000
                    }
                },
            ))
        };
        let owner = Arc::downgrade(self);
        let mut tasks = self.neutral_effect_tasks.lock();
        let task_call = call.clone();
        let task = tokio::spawn(async move {
            let observation = tokio::time::timeout(remaining, future)
                .await
                .map_err(|_| "neutral adapter exceeded its deadline".to_owned())
                .and_then(|result| result)
                .unwrap_or_else(|diagnostic| EffectObservation {
                    outcome: EffectOutcome::Uncertain { diagnostic },
                    stopped: false,
                });
            let mut retry_ms = FIRST_RETRY_MS;
            // Only this task has the result. Nobody else can save it later.
            while let Some(worker) = owner.upgrade() {
                let (run_id, key, observation) = (run.clone(), key.clone(), observation.clone());
                let saved = tokio::task::spawn_blocking(move || {
                    let retries_used = retry_ms >= MAX_RETRY_MS;
                    worker.save_neutral_observation(
                        &run_id,
                        &key,
                        observation,
                        generation,
                        retries_used,
                    )
                })
                .await;
                match saved {
                    Ok(Ok(())) => break,
                    Ok(Err(error)) => {
                        tracing::warn!(source = "workflows", %run, %error, "Neutral observation not saved");
                    }
                    Err(error) => {
                        tracing::warn!(source = "workflows", %run, %error, "Neutral observation worker unavailable");
                        break;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(retry_ms)).await;
                retry_ms = (retry_ms * 2).min(MAX_RETRY_MS);
            }
            if let Some(owner) = owner.upgrade() {
                owner.neutral_effect_calls.lock().remove(&call);
                owner.neutral_effect_tasks.lock().remove(&call);
            }
            notify.notify_one();
        });
        tasks.insert(task_call, task.abort_handle());
        #[cfg(test)]
        self.neutral_effect_observers.lock().push(task);
    }

    /// One new question revision on the effect: start it (again), or abandon.
    fn ask_operator(
        &self,
        snapshot: &NeutralExecution,
        effect: &NeutralEffect,
        title: String,
    ) -> Result<(), String> {
        let revision = effect.question.as_ref().map_or(1, |q| q.revision + 1);
        self.neutral_command(
            &snapshot.run.id,
            &format!(
                "daemon:script-rerun-question:{}:{revision}",
                effect.key.digest
            ),
            snapshot.sequence,
            Command::Effect {
                command: EffectCommand::Question {
                    key: effect.key.clone(),
                    question: EffectQuestion {
                        revision,
                        title,
                        deadline_ms: snapshot.deadline_ms,
                    },
                },
            },
        )?;
        Ok(())
    }

    /// A read-only effect whose result is lost waits for an operator decision, as
    /// an effect approval does: run the original again, or abandon the activity.
    /// It asks once its own reconciliation settled, never during one.
    fn ask_script_rerun(&self, snapshot: &NeutralExecution) -> Result<bool, String> {
        if snapshot.status != NeutralStatus::Running {
            return Ok(false);
        }
        let calls = self.neutral_effect_calls.lock().clone();
        let due = snapshot.effects.values().find(|effect| {
            effect.rerun_candidate()
                && effect
                    .question
                    .as_ref()
                    .is_none_or(|_| effect.answer.is_some())
                && snapshot.effect_attempt_pending(&effect.key)
                && !calls.iter().any(|call| call.ends_with(&effect.key.digest))
        });
        let Some(effect) = due else {
            return Ok(false);
        };
        let id = &effect.invocation.descriptor.id;
        let diagnostic = match effect.observation.as_ref().map(|o| &o.outcome) {
            Some(EffectOutcome::Uncertain { diagnostic }) => diagnostic.as_str(),
            _ => "result unknown",
        };
        self.ask_operator(
            snapshot,
            effect,
            format!(
                "The result of {}.{} (activation {}) was lost: {diagnostic}. Run it again, or abandon the activity?",
                id.namespace, id.name, effect.key.fence.activation
            ),
        )?;
        Ok(true)
    }

    /// One observation per effect per actor lifetime, plus an independently
    /// claimed cancellation. This is not a retry loop or a second scheduler.
    fn recover_neutral_effects(
        self: &Arc<Self>,
        snapshot: &NeutralExecution,
        notify: &Arc<Notify>,
        seen: &mut Vec<EffectKey>,
    ) -> Result<bool, String> {
        let Some(host) = self.neutral_host.lock().clone() else {
            return Ok(false);
        };
        for effect in snapshot
            .effects
            .values()
            .filter(|effect| effect.dispatched && !effect.resources_released())
        {
            if super::neutral_recovery::rule(&effect.invocation.descriptor).uncertainty_immutable
                && matches!(
                    &effect.observation,
                    Some(EffectObservation {
                        stopped: true,
                        outcome: EffectOutcome::Uncertain { .. }
                    })
                )
            {
                // The graph retains a separate disposition; the original unknown
                // is neither retried nor relabelled by generic recovery.
                continue;
            }
            // Parent recovery may issue a new model prompt only after original
            // tool effects reconcile. Do not mark it seen before those settle.
            if effect.preparation.model_tools.is_some()
                && !snapshot.owned_tools_settled(&effect.key, None)
                && snapshot.status == NeutralStatus::Running
            {
                continue;
            }
            let periodic = host.periodically_reconciles(effect);
            let ended = snapshot.status != NeutralStatus::Running;
            if periodic
                && !ended
                && self
                    .neutral_effect_calls
                    .lock()
                    .iter()
                    .any(|call| call.ends_with(&effect.key.digest))
            {
                continue;
            }
            if ended && !effect.cancel_started {
                self.neutral_effect_command(
                    &snapshot.run.id,
                    EffectCommand::Cancel {
                        key: effect.key.clone(),
                    },
                )?;
                {
                    let mut tasks = self.neutral_effect_tasks.lock();
                    let mut calls = self.neutral_effect_calls.lock();
                    tasks.retain(|call, task| {
                        if call.ends_with(&effect.key.digest) {
                            task.abort();
                            calls.remove(call);
                            false
                        } else {
                            true
                        }
                    });
                }
                let call = format!("cancel:{}:{}", effect.reruns, effect.key.digest);
                let mut effect = effect.clone();
                effect.cancel_started = true;
                let future = host.cancel(effect.clone());
                self.neutral_effect_calls.lock().insert(call.clone());
                self.observe_neutral_future(
                    snapshot.run.id.clone(),
                    &effect,
                    call,
                    future,
                    notify.clone(),
                );
                return Ok(true);
            }
            if self
                .neutral_effect_calls
                .lock()
                .iter()
                .any(|call| call.ends_with(&effect.key.digest))
            {
                continue;
            }
            if !seen.contains(&effect.key) {
                seen.push(effect.key.clone());
                let call = format!("reconcile:{}:{}", effect.reruns, effect.key.digest);
                let future = host.reconcile(effect.clone());
                self.neutral_effect_calls.lock().insert(call.clone());
                self.observe_neutral_future(
                    snapshot.run.id.clone(),
                    effect,
                    call,
                    future,
                    notify.clone(),
                );
                return Ok(true);
            }
        }
        Ok(false)
    }
}

enum ActorTurn {
    Continue,
    Wait(Option<u64>),
    Stop,
}

/// The whole database/reducer/effect-preparation turn stays off Tokio workers.
/// An error goes to the backoff of `actor`: nothing else wakes this run for it.
fn actor_turn(
    current: &Arc<RuntimeOwner>,
    id: &str,
    notify: &Arc<Notify>,
    observed: &mut Vec<EffectKey>,
    reconciliation_tick: &mut i64,
    retries_used: bool,
) -> Result<ActorTurn, String> {
    let (snapshot, yielded) = current.drive_neutral_turn(id)?;
    let host = current.neutral_host.lock().clone();
    if snapshot.status == NeutralStatus::Running {
        if let Some(host) = &host
            && let Err(error) = host.rebind(&current.store, id)
        {
            tracing::debug!(source="workflows", %id, %error, "Run awaits trusted binding");
        }
        if let Some(effect) = snapshot.effects.values().find(|effect| {
            !effect.dispatched
                && effect.answer.is_none()
                && snapshot.effect_attempt_pending(&effect.key)
                && host
                    .as_ref()
                    .and_then(|host| host.question_deadline_ms(effect))
                    .is_some_and(|deadline| deadline <= now_ms())
        }) {
            current.neutral_effect_command(
                id,
                EffectCommand::ExpireQuestion {
                    key: effect.key.clone(),
                },
            )?;
            return Ok(ActorTurn::Continue);
        }
    }

    if snapshot.status == NeutralStatus::Running && current.neutral_run_unbound(id) {
        // Agent sessions may re-register after startup; never replace their ceiling.
        return Ok(ActorTurn::Wait(Some(
            (snapshot.deadline_ms.saturating_sub(now_ms()).max(0) as u64).min(1000),
        )));
    }
    let now = now_ms();
    let periodic = |effect: &NeutralEffect| {
        host.as_ref()
            .is_some_and(|host| host.periodically_reconciles(effect))
    };
    if now >= *reconciliation_tick {
        observed.retain(|key| !snapshot.effect(key).is_ok_and(periodic));
        *reconciliation_tick = host
            .as_ref()
            .and_then(|host| host.reconciliation_interval_ms())
            .map_or(now, |interval| now.saturating_add(interval));
    }
    let recovery = current
        .recover_neutral_effects(&snapshot, notify, observed)
        .and_then(|acted| {
            if acted {
                Ok(true)
            } else {
                current.ask_script_rerun(&snapshot)
            }
        })
        .map_err(|error| format!("neutral reconciliation unavailable: {error}"));
    if matches!(recovery, Ok(true)) {
        return Ok(ActorTurn::Continue);
    }
    if snapshot.status != NeutralStatus::Running {
        // A cancel that could not be saved was not sent: the step may still run.
        recovery?;
        if snapshot.effects.values().any(|effect| {
            periodic(effect)
                && current
                    .neutral_effect_calls
                    .lock()
                    .iter()
                    .any(|call| call.ends_with(&effect.key.digest))
        }) {
            return Ok(ActorTurn::Wait(None));
        }
        if let Some(host) = &host {
            snapshot
                .effects
                .values()
                .for_each(|effect| host.forget_original(effect));
        }
        // Retained claims survive actor exit and restart. A callback can settle
        // them, but cannot reopen this graph.
        return Ok(ActorTurn::Stop);
    }
    if yielded {
        return Ok(ActorTurn::Continue);
    }
    match current.dispatch_neutral_or_ask(&snapshot, notify, retries_used) {
        Ok(true) => {
            let retained = current
                .store
                .neutral_projection(&current.store.connect()?, id)?;
            for (_, attempt) in snapshot.pending_invocations() {
                if let Some(effect) = retained.effect_for(&attempt.fence)
                    && effect.dispatched
                    && !observed.contains(&effect.key)
                {
                    observed.push(effect.key.clone());
                }
            }
            return Ok(ActorTurn::Continue);
        }
        Err(error) if crate::workflows::neutral_api::refusal::is_sequence_changed(&error) => {
            return Ok(ActorTurn::Continue);
        }
        Err(error) => return Err(format!("neutral dispatch failed: {error}")),
        Ok(false) => {}
    }
    // Reported only now: a failed recovery does not hold back the other steps.
    recovery?;
    let mut due = snapshot
        .wait_due_ms
        .unwrap_or(snapshot.deadline_ms)
        .min(snapshot.deadline_ms)
        .min(
            snapshot
                .effects
                .values()
                .filter(|effect| {
                    effect.answer.is_none()
                        && !effect.dispatched
                        && snapshot.effect_attempt_pending(&effect.key)
                })
                .filter_map(|effect| {
                    host.as_ref()
                        .and_then(|host| host.question_deadline_ms(effect))
                })
                .min()
                .unwrap_or(snapshot.deadline_ms),
        );
    if snapshot
        .effects
        .values()
        .any(|effect| periodic(effect) && effect.dispatched && !effect.resources_released())
    {
        due = due.min(*reconciliation_tick);
    }
    Ok(ActorTurn::Wait(Some(
        due.saturating_sub(now_ms()).max(0) as u64
    )))
}

const FIRST_RETRY_MS: u64 = 100;
const MAX_RETRY_MS: u64 = 5_000;

pub(super) async fn actor(owner: Weak<RuntimeOwner>, id: &str, notify: &Arc<Notify>) {
    let mut observed = Vec::new();
    let mut reconciliation_tick = 0;
    let mut retry_ms = FIRST_RETRY_MS;
    loop {
        let Some(current) = owner.upgrade() else {
            return;
        };
        let retry = retry_ms;
        let run_id = id.to_owned();
        let mailbox = notify.clone();
        let mut observations = std::mem::take(&mut observed);
        let result = tokio::task::spawn_blocking(move || {
            let turn = actor_turn(
                &current,
                &run_id,
                &mailbox,
                &mut observations,
                &mut reconciliation_tick,
                retry >= MAX_RETRY_MS,
            );
            let retry = if turn.is_err() {
                current
                    .store
                    .current_neutral_execution(&run_id)
                    .ok()
                    .map_or(retry, |snapshot| {
                        let remaining = snapshot.deadline_ms.saturating_sub(now_ms());
                        if remaining > 0 {
                            retry.min(remaining as u64)
                        } else {
                            retry
                        }
                    })
            } else {
                retry
            };
            (turn, observations, reconciliation_tick, retry)
        })
        .await;
        let turn = match result {
            Ok((turn, observations, tick, retry)) => {
                observed = observations;
                reconciliation_tick = tick;
                (turn, retry)
            }
            Err(error) => {
                tracing::warn!(source = "workflows", %id, %error, "Neutral actor worker failed; retrying turn");
                // The worker lost its observations. Reconcile from the durable
                // ledger instead of waiting indefinitely for an unrelated wake.
                reconciliation_tick = 0;
                tokio::select! {
                    _ = notify.notified() => {},
                    _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {},
                }
                continue;
            }
        };
        let (turn, retry) = turn;
        if turn.is_ok() {
            retry_ms = FIRST_RETRY_MS;
        }
        match turn {
            Ok(ActorTurn::Stop) => return,
            Ok(ActorTurn::Continue) => tokio::task::yield_now().await,
            Ok(ActorTurn::Wait(Some(remaining))) => tokio::select! {
                _ = notify.notified() => {},
                _ = tokio::time::sleep(std::time::Duration::from_millis(remaining)) => {},
            },
            Ok(ActorTurn::Wait(None)) => notify.notified().await,
            Err(error) => {
                tracing::warn!(source = "workflows", %id, %error, "Neutral actor turn unavailable");
                tokio::select! {
                    _ = notify.notified() => {},
                    _ = tokio::time::sleep(std::time::Duration::from_millis(retry)) => {},
                }
                retry_ms = (retry_ms * 2).min(MAX_RETRY_MS);
            }
        }
    }
}
