//! Public commands select the existing neutral owner; adapter callbacks stay private.
use super::neutral_effects::EffectCommand;
use super::neutral_execution::NeutralExecutionCommand;
use super::runtime::RuntimeOwner;
use crate::state::AppState;
use crate::workflows::WorkflowStore;
use crate::workflows::neutral_api::model::{NeutralAction, NeutralReply};
use serde_json::{Value, json};
use std::sync::Arc;
impl RuntimeOwner {
    pub(super) fn publish_neutral_question(&self, project: &str, run: &str, question: &str) {
        if let Some(state) = self.state.lock().upgrade() {
            let name = WorkflowStore::open()
                .and_then(|store| {
                    let run = self.store.neutral_run(run)?;
                    store
                        .get_neutral_draft(project, &run.request.publication.id)
                        .map(|d| d.name)
                })
                .unwrap_or_else(|_| "Workflow".into());
            let excerpt: String = question.chars().take(200).collect();
            crate::state::AppState::send_mobile_push_url(
                &state,
                "/mobile".into(),
                &format!("{name} · {run}: {excerpt}"),
            );
        }
    }
    pub(super) fn publish_neutral_cursor(&self, project: &str, run_id: &str, sequence: i64) {
        if let Some(state) = self.state.lock().upgrade() {
            super::api::emit_run_cursor(&state, project, run_id, sequence);
        }
        self.wake_neutral_result_waiters(run_id);
        #[cfg(test)]
        self.neutral_effect_updates.notify_waiters();
    }
}

fn inspect(
    state: &Arc<AppState>,
    store: &super::RunStore,
    project: &str,
    id: &str,
    after: i64,
    limit: usize,
) -> Result<Value, String> {
    let mut view = store.neutral_inspection_view(id, after, limit)?;
    if view["snapshot"]["run"]["request"]["publication"]["project"] != project {
        return Err(crate::workflows::neutral_api::refusal::RUN_FOREIGN_PROJECT.into());
    }
    view["progress"]["worker_workspaces"] = super::native_fanout::inventory(store, id)?;
    if let Ok(host) = state.workflow_runtime.neutral_catalog_host() {
        view["progress"]["binding"] =
            json!({"state": if host.bound(id) { "bound" } else { "unbound" }});
    }
    Ok(view)
}

pub(crate) fn run_action(
    state: &Arc<AppState>,
    project: &str,
    action: NeutralAction,
    caller: Option<super::NativeCaller>,
) -> Result<NeutralReply, String> {
    match action {
        NeutralAction::ListRuns {} => super::RunStore::open()?
            .neutral_run_views(project)
            .map(NeutralReply::Runs),
        NeutralAction::ReleaseWorkspace { run_id } => {
            let run = super::RunStore::open()?.neutral_execution(&run_id)?;
            if run.run.request.publication.project != project {
                return Err(crate::workflows::neutral_api::refusal::RUN_FOREIGN_PROJECT.into());
            }
            let store = super::RunStore::open()?;
            tokio::runtime::Handle::current().block_on(async {
                let mut receipt = super::native_worker::release_workspace(state, &run).await?;
                receipt["worktrees"] = super::native_fanout::release(state, &store, &run).await?;
                Ok(NeutralReply::WorkspaceRelease(receipt))
            })
        }
        NeutralAction::Inspect {
            run_id,
            after_sequence,
            limit,
        } => inspect(
            state,
            &super::RunStore::open()?,
            project,
            &run_id,
            after_sequence,
            limit,
        )
        .map(NeutralReply::Inspection),
        NeutralAction::Events {
            run_id,
            after_sequence,
            limit,
        } => {
            let store = super::RunStore::open()?;
            let view = inspect(state, &store, project, &run_id, after_sequence, limit)?;
            Ok(NeutralReply::Events(view["events"].clone()))
        }
        NeutralAction::Start { request } => start_request(state, project, request, caller, false),
        NeutralAction::StartFactory {
            request,
            credential_reference,
        } => start_request_with_credentials(
            state,
            project,
            request,
            caller,
            false,
            Some(&credential_reference),
        ),
        NeutralAction::StartDelivery { story, key } => {
            start_delivery(state, project, &story, &key, caller)
        }
        NeutralAction::DeliveryRuns { story } => delivery_runs(state, project, &story),
        NeutralAction::PrReviewTargets { pull_request } => {
            let pull = super::neutral_pr_review::parse_url(&pull_request)?;
            super::neutral_pr_review::targets(&WorkflowStore::open()?, project, &pull.repository)
                .map(NeutralReply::PrReviewTargets)
        }
        NeutralAction::StartPrReview {
            pull_request,
            binding,
        } => start_pr_review(state, project, &pull_request, binding.as_deref(), caller),
        NeutralAction::Cancel {
            run_id,
            command_id,
            expected_sequence,
        } => command(
            state,
            project,
            &run_id,
            &command_id,
            expected_sequence,
            NeutralExecutionCommand::Cancel,
        ),
        NeutralAction::OperatorAnswer {
            run_id,
            command_id,
            expected_sequence,
            key,
            revision,
            answer,
        } => {
            let owner = state.workflow_runtime.neutral_owner()?;
            let effect = state
                .workflow_runtime
                .neutral_catalog_host()?
                .operator_answer(
                    &owner.store,
                    &run_id,
                    &key,
                    revision,
                    expected_sequence,
                    &answer,
                    caller.as_ref(),
                )?;
            command(
                state,
                project,
                &run_id,
                &command_id,
                expected_sequence,
                NeutralExecutionCommand::Effect { command: effect },
            )
        }
        NeutralAction::ResolveMutation {
            run_id,
            command_id,
            expected_sequence,
            key,
            evidence,
        } => {
            let owner = state.workflow_runtime.neutral_owner()?;
            let host = state.workflow_runtime.neutral_catalog_host()?;
            host.authorize_effect_answer(&owner.store, &run_id, &key, caller.as_ref())
                .map_err(|error| {
                    if error == crate::workflows::neutral_api::refusal::ANSWER_BINDING_NOT_FOUND {
                        format!("{error}: automatic trusted rebind restores retained caller context after restart; retry resolve_mutation after binding recovery. If run {run_id} remains unbound, send its original start request again with the original caller and project, then retry resolve_mutation")
                    } else {
                        error
                    }
                })?;
            super::neutral_effects::validate_mutation_resolution(&evidence)?;
            let snapshot = owner.store.neutral_execution(&run_id)?;
            if snapshot.run.request.publication.project != project {
                return Err(crate::workflows::neutral_api::refusal::RUN_FOREIGN_PROJECT.into());
            }
            let effect = snapshot.mutation_resolution_candidate(&key)?;
            let stop_proof = if let Some(resolution) = &effect.mutation_resolution {
                resolution.stop_proof.clone()
            } else if effect.observation.as_ref().is_some_and(|o| o.stopped) {
                super::neutral_effects::MutationStopProof::RecordedObservation
            } else {
                // DEFERRED (2026-11-20) — remote adapters need their own stop
                // proof; the generic original_stopped default cannot prove it.
                let proof: Result<(), String> = if matches!(
                    effect.invocation.descriptor.target,
                    Some(crate::workflows::catalog::ReusableTarget::Script { .. })
                ) {
                    // DEFERRED (2026-11-20) — Windows has no durable process-group
                    // probe after restart; require recorded stop until it does.
                    #[cfg(unix)]
                    {
                        host.original_stopped(effect)
                    }
                    #[cfg(not(unix))]
                    {
                        Err("this platform requires a recorded stopped observation".into())
                    }
                } else {
                    Err("this adapter has no original-process stop proof".into())
                };
                proof.map_err(|reason| format!("{}: effect {}. Stop the original operation, complete its retained reconciliation procedure and retry: {reason}",
                    crate::workflows::neutral_api::refusal::MUTATION_RESOLUTION_STATE, key.digest))?;
                super::neutral_effects::MutationStopProof::OriginalProcessGone
            };
            command(
                state,
                project,
                &run_id,
                &command_id,
                expected_sequence,
                NeutralExecutionCommand::Effect {
                    command: EffectCommand::ResolveMutation {
                        key,
                        evidence,
                        stop_proof,
                    },
                },
            )
        }
        NeutralAction::Answer {
            run_id,
            command_id,
            expected_sequence,
            key,
            revision,
            approved,
        } => {
            let owner = state.workflow_runtime.neutral_owner()?;
            state
                .workflow_runtime
                .neutral_catalog_host()?
                .authorize_effect_answer(&owner.store, &run_id, &key, caller.as_ref())?;
            command(
                state,
                project,
                &run_id,
                &command_id,
                expected_sequence,
                NeutralExecutionCommand::Effect {
                    command: EffectCommand::Answer {
                        key,
                        revision,
                        approved,
                    },
                },
            )
        }
        _ => Err("not a neutral run action".into()),
    }
}

/// Capture backend identity before persistence and bind before any dispatch wake.
/// Serialize exact retries with creation so another caller cannot claim the run.
fn start_request(
    state: &Arc<AppState>,
    project: &str,
    request: super::neutral::NeutralStartRequest,
    caller: Option<super::NativeCaller>,
    from_start_delivery: bool,
) -> Result<NeutralReply, String> {
    start_request_with_credentials(state, project, request, caller, from_start_delivery, None)
}

fn start_request_with_credentials(
    state: &Arc<AppState>,
    project: &str,
    request: super::neutral::NeutralStartRequest,
    caller: Option<super::NativeCaller>,
    from_start_delivery: bool,
    credential_reference: Option<&str>,
) -> Result<NeutralReply, String> {
    if request.publication.project != project {
        return Err(crate::workflows::neutral_api::refusal::PUBLICATION_FOREIGN_PROJECT.into());
    }
    state
        .workflow_runtime
        .factory_credentials
        .admit(credential_reference, &request)?;
    let owner = state.workflow_runtime.neutral_owner()?;
    let _start = owner.neutral_start_lock.lock();
    let host = state.workflow_runtime.neutral_catalog_host()?;
    if let Some(run) = owner.store.neutral_start_receipt(
        &request,
        &crate::workflows::catalog::content_digest(&request)?,
    )? {
        if !host.resume_run(&owner.store, &run.id, caller.as_ref(), project)? {
            let context = super::neutral_native::capture(
                state,
                host.as_ref(),
                caller,
                project,
                std::iter::once(&run.closure.root).chain(&run.closure.children),
                &run.closure.descriptors,
            )?;
            if let Some(context) = context {
                host.bind_run(&owner.store, &run.id, context)?;
            }
        }
        state
            .workflow_runtime
            .factory_credentials
            .bind(credential_reference, &request, &run.id)?;
        state.workflow_runtime.wake(&run.id);
        return inspect(state, &owner.store, project, &run.id, 0, 500)
            .map(NeutralReply::Inspection);
    }
    let is_delivery_key = request
        .request_id
        .starts_with(super::plan_delivery::RUN_PREFIX);
    if is_delivery_key && !from_start_delivery {
        return Err(crate::workflows::neutral_api::refusal::DELIVERY_KEY_RESERVED.into());
    }
    let store = WorkflowStore::open()?;
    let installed = host.catalog(project)?;
    let registry = host.registry();
    let catalog = store.build_project_catalog(project, &installed, &registry)?;
    let handlers = registry.available_handlers();
    let (root, children) = store.resolve_neutral_publication(
        project,
        &request.publication.id,
        request.publication.revision,
        &catalog,
        &handlers,
    )?;
    let context = super::neutral_native::capture(
        state,
        host.as_ref(),
        caller.clone(),
        project,
        std::iter::once(&root).chain(&children),
        &catalog.descriptors().cloned().collect::<Vec<_>>(),
    )?;
    let run =
        owner.start_neutral_for_caller(&store, &request, &catalog, &handlers, caller.as_ref())?;
    if let Some(context) = context {
        host.bind_run(&owner.store, &run.id, context)?;
    }
    state
        .workflow_runtime
        .factory_credentials
        .bind(credential_reference, &request, &run.id)?;
    state.workflow_runtime.wake(&run.id);
    inspect(state, &owner.store, project, &run.id, 0, 500).map(NeutralReply::Inspection)
}

fn delivery_prefix(story: &str) -> Result<String, String> {
    if story.is_empty() || story.contains(':') {
        return Err(crate::workflows::neutral_api::refusal::STORY_ID_INVALID.into());
    }
    Ok(format!("{}{story}:", super::plan_delivery::RUN_PREFIX))
}

#[cfg(test)]
thread_local! {
    pub(super) static BEFORE_DELIVERY_INSTALL: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Start the plan and story delivery workflow for one story, installing it on
/// first use. A repeated key resumes that run: its retained request rebinds
/// the caller after a restart and wakes the run at its recorded position.
fn start_delivery(
    state: &Arc<AppState>,
    project: &str,
    story: &str,
    key: &str,
    caller: Option<super::NativeCaller>,
) -> Result<NeutralReply, String> {
    if key.is_empty() || key.len() > 200 {
        return Err(crate::workflows::neutral_api::refusal::DELIVERY_KEY_INVALID.into());
    }
    let request_id = format!("{}{key}", delivery_prefix(story)?);
    let owner = state.workflow_runtime.neutral_owner()?;
    if let Some((id, _)) = owner
        .store
        .neutral_runs_with_request_prefix(project, &request_id)?
        .into_iter()
        .find(|(_, existing)| *existing == request_id)
    {
        let request = owner.store.neutral_run(&id)?.request;
        return start_request(state, project, request, caller, true);
    }
    #[cfg(test)]
    BEFORE_DELIVERY_INSTALL.with(|hook| {
        let hook = hook.take();
        if let Some(hook) = hook {
            hook();
        }
    });
    let draft = {
        // Guard the entire first install, not just run admission. Drop this
        // guard before start_request, which takes the same lock.
        let _start = owner.neutral_start_lock.lock();
        let host = state.workflow_runtime.neutral_catalog_host()?;
        let installed = host.catalog(project)?;
        let registry = host.registry();
        let context = host.publication_context(project)?;
        let store = WorkflowStore::open()?;
        let draft = super::plan_delivery::install(
            &store,
            project,
            &installed,
            &registry,
            context.as_ref(),
            &super::plan_delivery::Commands::default(),
        )?;
        let catalog = store.build_project_catalog(project, &installed, &registry)?;
        let closure = super::neutral::RetainedClosure::resolve(
            &store,
            &crate::workflows::neutral_publication::PublicationRef {
                project: project.into(),
                id: draft.id.clone(),
                revision: draft.latest_published_revision,
            },
            &catalog,
            &registry.available_handlers(),
        )?;
        super::plan_delivery::require_candidate_scripts(&closure)?;
        draft
    };
    let request = super::neutral::NeutralStartRequest {
        handoff: Default::default(),
        publication: crate::workflows::neutral_publication::PublicationRef {
            project: project.into(),
            id: draft.id,
            revision: draft.latest_published_revision,
        },
        request_id,
        inputs: [(
            "story".to_owned(),
            super::plan_delivery::story_input(project, story)?,
        )]
        .into(),
        subject: Some(
            [(
                "workspace".to_owned(),
                json!({"reference": "workspace", "id": project}),
            )]
            .into(),
        ),
        limits: super::plan_delivery::limits(),
    };
    start_request(state, project, request, caller, true)
}

/// Selects the binding before reading GitHub, so a missing or ambiguous PR
/// review workflow refuses without a network call. The project's account-aware
/// client must address the PR's own repository: a fork remote would read
/// another pull request with the same number.
fn start_pr_review(
    state: &Arc<AppState>,
    project: &str,
    url: &str,
    binding: Option<&str>,
    caller: Option<super::NativeCaller>,
) -> Result<NeutralReply, String> {
    use super::neutral_pr_review as pr;
    let pull = pr::parse_url(url)?;
    let workflows = WorkflowStore::open()?;
    let binding = pr::select(
        pr::bindings(&workflows, project, &pull.repository)?,
        &pull.repository,
        binding,
    )?;
    let host = state.workflow_runtime.neutral_catalog_host()?;
    let installed = host.catalog(project)?;
    let registry = host.registry();
    let catalog = workflows.build_project_catalog(project, &installed, &registry)?;
    let handlers = registry.available_handlers();
    let (request, event) = tokio::runtime::Handle::current().block_on(async {
        let api = crate::github_pr_api::RepoApi::resolve(
            state,
            project,
            crate::provider_gateway::contracts::Origin::interactive(
                "workflow.neutral_pr_review.start",
            ),
        )
        .await?;
        let resolved = format!("{}/{}", api.owner, api.repo).to_ascii_lowercase();
        if resolved != pull.repository || api.account.host.as_str() != pull.host {
            return Err(format!(
                "{}{}; the project uses {}/{resolved}",
                crate::workflows::neutral_api::refusal::PR_REPOSITORY_MISMATCH,
                url,
                api.account.host.as_str()
            ));
        }
        pr::start_intent(
            &api, &workflows, &catalog, &handlers, project, &binding, &pull,
        )
        .await
    })?;
    let owner = state.workflow_runtime.neutral_owner()?;
    let _admission = owner.neutral_trigger_lock.lock();
    let intent = owner
        .store
        .reserve_trigger(project, &binding.draft.id, event, request, "")?;
    let reply = match start_request(state, project, intent.request.clone(), caller, false) {
        Ok(reply) => reply,
        Err(error) => {
            // A same-head poll intent returned by reservation keeps its own admission.
            if intent.event.event == "manual" {
                owner.store.supersede_trigger(&intent.receipt)?;
            }
            return Err(error);
        }
    };
    let run = owner
        .store
        .neutral_start_receipt(
            &intent.request,
            &crate::workflows::catalog::content_digest(&intent.request)?,
        )?
        .ok_or("manual PR review start receipt missing")?;
    owner.store.trigger_started(&intent, &run.id)?;
    Ok(reply)
}

/// The delivery runs of one story, newest first. `bound` is false for a
/// running run that waits for a resume after a restart.
fn delivery_runs(
    state: &Arc<AppState>,
    project: &str,
    story: &str,
) -> Result<NeutralReply, String> {
    let prefix = delivery_prefix(story)?;
    let owner = state.workflow_runtime.neutral_owner()?;
    let host = state.workflow_runtime.neutral_catalog_host().ok();
    let runs = owner
        .store
        .neutral_runs_with_request_prefix(project, &prefix)?
        .into_iter()
        .map(|(id, request_id)| {
            let snapshot = owner.store.neutral_execution(&id)?;
            Ok(json!({
                "run_id": id,
                "key": request_id.strip_prefix(&prefix).unwrap_or_default(),
                "status": snapshot.status,
                "bound": host.as_ref().is_some_and(|host| host.bound(&id)),
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(NeutralReply::DeliveryRuns(runs))
}

fn command(
    state: &Arc<AppState>,
    project: &str,
    id: &str,
    command_id: &str,
    sequence: i64,
    command: NeutralExecutionCommand,
) -> Result<NeutralReply, String> {
    let owner = state.workflow_runtime.neutral_owner()?;
    if owner.store.neutral_run(id)?.request.publication.project != project {
        return Err(crate::workflows::neutral_api::refusal::RUN_FOREIGN_PROJECT.into());
    }
    let receipt = owner.neutral_command(id, command_id, sequence, command)?;
    state.workflow_runtime.wake(id);
    let events = owner
        .store
        .neutral_events_after(id, 0, 500)?
        .into_iter()
        .filter(|e| e.sequence <= receipt.sequence)
        .collect::<Vec<_>>();
    Ok(NeutralReply::Inspection(
        json!({"snapshot":receipt,"events":events}),
    ))
}

/// Calls only deterministic preparation after real host admission. The synthetic
/// fence is never committed, dispatched or returned as a resumable effect key.
pub(crate) fn preview_effect(
    host: &dyn crate::workflows::neutral_host::NeutralCatalogHost,
    publication: &crate::workflows::neutral_publication::NeutralPublication,
    descriptor: &crate::workflows::catalog::ActivityDescriptor,
    instance: &crate::workflows::catalog::ActivityInstance,
    inputs: &std::collections::BTreeMap<String, Value>,
    subject: Option<&std::collections::BTreeMap<String, Value>>,
) -> Result<Value, String> {
    let invocation = super::neutral_runtime::NeutralInvocation {
        fence: super::neutral_execution::NeutralAttemptFence {
            run: "preview".into(),
            execution: "preview".into(),
            activation: 1,
            attempt: 1,
            scope: None,
        },
        publication: publication.clone().into(),
        descriptor: descriptor.clone(),
        instance: instance.clone(),
        inputs: inputs.clone(),
        subject: subject.cloned(),
    };
    serde_json::to_value(host.preview(&invocation)?).map_err(|e| e.to_string())
}
