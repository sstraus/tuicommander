//! Complete source batches establish activation baselines before any run starts.
use super::{
    neutral_triggers::trigger_request,
    runtime::{RuntimeOwner, WorkflowRuntime},
};
use crate::workflows::{
    WorkflowStore,
    catalog::{HandlerRef, WorkflowCatalog},
    github_trigger::{GithubResource, GithubSnapshot, repository},
    trigger::*,
};
use std::collections::BTreeSet;

impl RuntimeOwner {
    #[allow(clippy::too_many_arguments)] // one source batch: store, catalog, project, repository, kind and snapshots.
    pub(super) fn admit_github_batch(
        &self,
        workflows: &WorkflowStore,
        catalog: &WorkflowCatalog,
        handlers: &BTreeSet<HandlerRef>,
        project: &str,
        repo: &str,
        kind: GithubResource,
        snapshots: Vec<GithubSnapshot>,
    ) -> Result<Vec<TriggerAdmission>, String> {
        let repo = repository(repo)?;
        let _serial = self.neutral_trigger_lock.lock();
        for snapshot in snapshots {
            if repository(&snapshot.repository)? != repo || snapshot.kind != kind {
                return Err("GitHub source batch contains another repository/kind".into());
            }
            self.store.normalize_github(snapshot, None)?;
        }
        let events = self.store.retained_github_events(&repo, kind, true)?;
        let kind_name = match kind {
            GithubResource::Issue => "issue",
            GithubResource::PullRequest => "pull_request",
        };
        for binding in workflows
            .stored_neutral_trigger_bindings(project)?
            .into_iter()
            .filter(|b| {
                b.enabled
                    && b.draft.source == TriggerSource::Github
                    && b.draft.kind == kind_name
                    && b.draft.resource_prefix == format!("github:{repo}/")
            })
        {
            if self
                .store
                .trigger_baseline_ready(project, &binding.draft.id, binding.revision)?
            {
                continue;
            }
            // Baseline every resource, including selectors that currently do
            // not auto-admit. Owner replay may explicitly select that snapshot.
            let baseline = (|| -> Result<(), String> {
                for event in &events {
                    let request =
                        trigger_request(workflows, catalog, handlers, project, &binding, event)?;
                    self.store.baseline_trigger(
                        project,
                        &binding.draft.id,
                        event.clone(),
                        request,
                    )?;
                }
                Ok(())
            })();
            if let Err(error) = baseline {
                tracing::warn!(source="workflows", binding=%binding.draft.id, %error, "Trigger baseline waits; other bindings continue");
                continue;
            }
            // Readiness is last: a crash while retaining intents fails closed and
            // retries the baseline, never starts a partially captured backlog.
            self.store
                .complete_trigger_baseline(project, &binding.draft.id, binding.revision)?;
        }
        // Outbox: only events this project has not yet admitted. The marker is
        // written after the admission, which is idempotent per receipt, so a
        // crash in between retries the event and never starts a second run.
        let pending = self.store.pending_github_events(&repo, kind, project)?;
        let mut admitted = Vec::new();
        for event in &pending {
            match self.admit_trigger_locked(workflows, catalog, handlers, project, event.clone()) {
                Ok(receipts) => {
                    admitted.extend(receipts);
                    self.store
                        .mark_github_admitted(project, std::slice::from_ref(event))?;
                }
                Err(error) => {
                    tracing::warn!(source="workflows", project, %error, "Trigger event remains pending; successful binding receipts are retained")
                }
            }
        }
        // Intents left pending by a failed start are retried every tick, as
        // before; without a pending event nothing else would flush them.
        if pending.is_empty() {
            self.flush_trigger_intents(workflows, catalog, handlers, project, false)?;
        }
        Ok(admitted)
    }
}
impl WorkflowRuntime {
    #[allow(clippy::too_many_arguments)] // mirrors the owner method it wraps.
    pub(crate) fn admit_github_batch(
        &self,
        workflows: &WorkflowStore,
        catalog: &WorkflowCatalog,
        handlers: &BTreeSet<HandlerRef>,
        project: &str,
        repo: &str,
        kind: GithubResource,
        snapshots: Vec<GithubSnapshot>,
    ) -> Result<Vec<TriggerAdmission>, String> {
        let owner = self.neutral_owner()?;
        owner.admit_github_batch(workflows, catalog, handlers, project, repo, kind, snapshots)
    }
}
