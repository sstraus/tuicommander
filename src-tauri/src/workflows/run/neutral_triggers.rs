//! Source-neutral admission uses RuntimeOwner and its existing effect ledger.
use super::neutral::NeutralStartRequest;
use super::neutral_execution::{NeutralExecutionCommand, NeutralStatus};
use super::neutral_trigger_store::TriggerIntent;
use super::runtime::{RuntimeOwner, WorkflowRuntime};
use crate::workflows::{
    WorkflowStore,
    catalog::{HandlerRef, WorkflowCatalog},
    trigger::*,
};
use std::collections::BTreeSet;

impl RuntimeOwner {
    pub(super) fn admit_trigger(
        &self,
        workflows: &WorkflowStore,
        catalog: &WorkflowCatalog,
        handlers: &BTreeSet<HandlerRef>,
        project: &str,
        event: TriggerEvent,
    ) -> Result<Vec<TriggerAdmission>, String> {
        event.validate()?;
        let _serial = self.neutral_trigger_lock.lock();
        self.admit_trigger_locked(workflows, catalog, handlers, project, event)
    }
    pub(super) fn retain_trigger_baseline(
        &self,
        workflows: &WorkflowStore,
        catalog: &WorkflowCatalog,
        handlers: &BTreeSet<HandlerRef>,
        project: &str,
        event: TriggerEvent,
    ) -> Result<(), String> {
        event.validate()?;
        let _serial = self.neutral_trigger_lock.lock();
        for binding in workflows
            .stored_neutral_trigger_bindings(project)?
            .into_iter()
            .filter(|binding| binding.enabled && matches(&binding.draft, &event))
        {
            match trigger_request(workflows, catalog, handlers, project, &binding, &event) {
                Ok(request) => {
                    self.store.baseline_trigger(
                        project,
                        &binding.draft.id,
                        event.clone(),
                        request,
                    )?;
                }
                Err(error) => {
                    tracing::warn!(source = "workflows", project, binding = %binding.draft.id, %error, "Trigger binding cannot retain baseline")
                }
            }
        }
        Ok(())
    }

    pub(super) fn admit_trigger_locked(
        &self,
        workflows: &WorkflowStore,
        catalog: &WorkflowCatalog,
        handlers: &BTreeSet<HandlerRef>,
        project: &str,
        event: TriggerEvent,
    ) -> Result<Vec<TriggerAdmission>, String> {
        event.validate()?;
        self.flush_trigger_intents(workflows, catalog, handlers, project, false)?;
        let mut admitted = Vec::new();
        for binding in workflows
            .stored_neutral_trigger_bindings(project)?
            .into_iter()
            .filter(|b| b.enabled && matches(&b.draft, &event))
        {
            if binding.draft.source == TriggerSource::Github
                && !self.store.trigger_baseline_ready(
                    project,
                    &binding.draft.id,
                    binding.revision,
                )?
            {
                continue;
            }
            if self
                .store
                .trigger_suppressed(project, &binding.draft.id, &event)?
            {
                continue;
            }
            // One binding that cannot build its start request (retired publication,
            // missing handler) must not starve the other bindings of the project.
            let request = match trigger_request(
                workflows, catalog, handlers, project, &binding, &event,
            ) {
                Ok(request) => request,
                Err(error) => {
                    tracing::warn!(
                        source = "workflows",
                        project,
                        binding = %binding.draft.id,
                        %error,
                        "Trigger binding cannot build its start request; the event is not admitted for it and other bindings continue"
                    );
                    self.store.retain_trigger_mapping_failure(
                        project,
                        &binding.draft.id,
                        &event,
                    )?;
                    continue;
                }
            };
            let intent = self.store.reserve_trigger(
                project,
                &binding.draft.id,
                event.clone(),
                request,
                "",
            )?;
            if intent.admission.disposition != "baseline" {
                admitted.push(intent);
            }
        }
        self.flush_trigger_intents(workflows, catalog, handlers, project, true)?;
        admitted
            .into_iter()
            .map(|i| {
                Ok(self
                    .store
                    .trigger_intent(&i.receipt)?
                    .ok_or("trigger receipt missing")?
                    .admission)
            })
            .collect()
    }
    #[allow(clippy::too_many_arguments)] // an exact replay names binding, resource, generation, identity and authority.
    pub(super) fn replay_trigger(
        &self,
        workflows: &WorkflowStore,
        catalog: &WorkflowCatalog,
        handlers: &BTreeSet<HandlerRef>,
        project: &str,
        binding: &str,
        resource: &str,
        generation: &str,
        replay_id: &str,
        authority: &ReplayAuthority,
    ) -> Result<Vec<TriggerAdmission>, String> {
        authority.require(project)?;
        if replay_id.is_empty() || replay_id.len() > 128 {
            return Err("replay requires bounded explicit identity".into());
        }
        let _serial = self.neutral_trigger_lock.lock();
        self.flush_trigger_intents(workflows, catalog, handlers, project, false)?;
        let latest;
        let generation = if generation.is_empty() {
            latest = self
                .store
                .latest_trigger_generation(project, binding, resource)?;
            latest.as_str()
        } else {
            generation
        };
        let original = self
            .store
            .trigger_original(project, binding, resource, generation)?;
        let intent = self.store.reserve_trigger(
            project,
            binding,
            original.event,
            original.request,
            replay_id,
        )?;
        self.flush_trigger_intents(workflows, catalog, handlers, project, true)?;
        Ok(vec![
            self.store
                .trigger_intent(&intent.receipt)?
                .ok_or("trigger receipt missing")?
                .admission,
        ])
    }
    pub(super) fn flush_trigger_intents(
        &self,
        workflows: &WorkflowStore,
        catalog: &WorkflowCatalog,
        handlers: &BTreeSet<HandlerRef>,
        project: &str,
        supersede: bool,
    ) -> Result<(), String> {
        // The first pass of an admission rebinds; runs started between the two
        // passes are bound by start_trigger, so a second rebind replays for nothing.
        if !supersede {
            let bindings = workflows.stored_neutral_trigger_bindings(project)?;
            for (id, event) in self.store.trigger_mapping_waits(project)? {
                let binding = bindings
                    .iter()
                    .find(|binding| binding.draft.id == id && binding.enabled);
                if let Some(binding) = binding {
                    match trigger_request(workflows, catalog, handlers, project, binding, &event) {
                        Ok(request) => {
                            self.store
                                .reserve_trigger(project, &id, event.clone(), request, "")?;
                        }
                        Err(error) => {
                            tracing::warn!(source="workflows", binding=%id, %error, "Trigger mapping still waits");
                            continue;
                        }
                    }
                }
                // Mapped events are now durable intents. Removed/disabled bindings
                // no longer own intake; neither case leaves dead retry records.
                self.store
                    .clear_trigger_mapping_wait(project, &id, &event)?;
            }
            self.rebind_trigger_runs(project)?;
        }
        for (active, intent) in self.store.trigger_pending(project)? {
            // A crash after run creation but before linking its receipt retries
            // the exact persisted start, never repins to today's binding.
            if let Some(active) = active {
                match self.active_run_allows_start(&active, &intent, supersede) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    // One unreadable old run must not starve the intents of other
                    // bindings; it keeps its slot and the next pass retries it.
                    Err(error) => {
                        tracing::warn!(
                            source = "workflows",
                            project,
                            run = %active,
                            receipt = %intent.receipt,
                            %error,
                            "Active run of a pending trigger intent is unreadable; the intent waits and other admissions continue"
                        );
                        continue;
                    }
                }
            }
            // A start that fails (retired publication, refused capture) keeps its
            // intent pending for the next pass and must not starve the other intents.
            let run = match self.start_trigger(workflows, catalog, handlers, &intent.request) {
                Ok(run) => run,
                Err(error) => {
                    tracing::warn!(
                        source = "workflows",
                        project,
                        receipt = %intent.receipt,
                        %error,
                        "Pending trigger intent cannot start; it waits and other admissions continue"
                    );
                    continue;
                }
            };
            self.store.trigger_started(&intent, &run.id)?;
            if let Some(state) = self.state.lock().upgrade() {
                state.workflow_runtime.wake(&run.id);
            }
        }
        Ok(())
    }
    /// Whether the active run of a resource lets its pending intent start now.
    /// Cancels it first when `supersede`. A read or cancel failure is per run.
    fn active_run_allows_start(
        &self,
        active: &str,
        intent: &TriggerIntent,
        supersede: bool,
    ) -> Result<bool, String> {
        let mut snapshot = self.store.neutral_execution(active)?;
        if snapshot.status == NeutralStatus::Running {
            if !supersede {
                return Ok(false);
            }
            loop {
                match self.neutral_command(
                    active,
                    &format!("trigger:superseded:{}", intent.receipt),
                    snapshot.sequence,
                    NeutralExecutionCommand::Cancel,
                ) {
                    Err(e) if crate::workflows::neutral_api::refusal::is_sequence_changed(&e) => {
                        snapshot = self.store.neutral_execution(active)?
                    }
                    result => {
                        snapshot = result?;
                        break;
                    }
                }
            }
        }
        // Effects are global across nested execution frames. Ended
        // frames cannot release a mutating resource before certainty+stop.
        Ok(!snapshot
            .effects
            .values()
            .any(|e| e.dispatched && !e.resources_released()))
    }
}

impl WorkflowRuntime {
    pub(crate) fn admit_neutral_trigger(
        &self,
        workflows: &WorkflowStore,
        catalog: &WorkflowCatalog,
        handlers: &BTreeSet<HandlerRef>,
        project: &str,
        event: TriggerEvent,
    ) -> Result<Vec<TriggerAdmission>, String> {
        let owner = self.neutral_owner()?;
        owner.admit_trigger(workflows, catalog, handlers, project, event)
    }
    #[allow(clippy::too_many_arguments)] // mirrors the owner method it wraps.
    pub(crate) fn replay_neutral_trigger(
        &self,
        workflows: &WorkflowStore,
        catalog: &WorkflowCatalog,
        handlers: &BTreeSet<HandlerRef>,
        project: &str,
        binding: &str,
        resource: &str,
        generation: &str,
        replay_id: &str,
        authority: &ReplayAuthority,
    ) -> Result<Vec<TriggerAdmission>, String> {
        let owner = self.neutral_owner()?;
        owner.replay_trigger(
            workflows, catalog, handlers, project, binding, resource, generation, replay_id,
            authority,
        )
    }
}

pub(super) fn trigger_request(
    workflows: &WorkflowStore,
    catalog: &WorkflowCatalog,
    handlers: &BTreeSet<HandlerRef>,
    project: &str,
    binding: &NeutralTriggerBinding,
    event: &TriggerEvent,
) -> Result<NeutralStartRequest, String> {
    let preview = workflows.preview_neutral_trigger_mapping(
        project,
        &binding.draft,
        event,
        catalog,
        handlers,
    )?;
    Ok(NeutralStartRequest {
        handoff: Default::default(),
        publication: binding.draft.publication.clone(),
        request_id: String::new(),
        inputs: preview.inputs,
        subject: preview.subject,
        limits: binding.draft.limits.clone(),
    })
}
