//! Public commands select the existing neutral owner; adapter callbacks stay private.
use super::neutral_effects::EffectCommand;
use super::neutral_execution::{NeutralExecutionCommand, NeutralStatus};
use super::runtime::RuntimeOwner;
use crate::state::AppState;
use crate::workflows::WorkflowStore;
use crate::workflows::neutral_api::model::{NeutralAction, NeutralReply, PullRequestCorrection};
use serde_json::{Value, json};
use std::sync::Arc;
impl RuntimeOwner {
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
    caller: Option<&super::NativeCaller>,
) -> Result<Value, String> {
    let host = state.workflow_runtime.neutral_catalog_host().ok();
    let mut view = store.neutral_inspection_view(id, after, limit, host.as_deref(), caller)?;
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
        NeutralAction::DismissEndedRun { run_id } => {
            if !matches!(&caller, Some(super::NativeCaller::Owner)) {
                return Err(crate::workflows::neutral_api::refusal::RUN_DISMISS_OWNER.into());
            }
            let owner = state.workflow_runtime.neutral_owner()?;
            if owner
                .store
                .neutral_run(&run_id)?
                .request
                .publication
                .project
                != project
            {
                return Err(crate::workflows::neutral_api::refusal::RUN_FOREIGN_PROJECT.into());
            }
            if owner.store.neutral_execution(&run_id)?.status
                == super::neutral_execution::NeutralStatus::Running
            {
                return Err(crate::workflows::neutral_api::refusal::RUN_NOT_ENDED.into());
            }
            owner.store.dismiss_ended_run(&run_id)?;
            crate::boss_attention::changed(state);
            inspect(
                state,
                &owner.store,
                project,
                &run_id,
                0,
                500,
                caller.as_ref(),
            )
            .map(NeutralReply::Inspection)
        }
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
            ..
        } => inspect(
            state,
            &super::RunStore::open()?,
            project,
            &run_id,
            after_sequence,
            limit,
            caller.as_ref(),
        )
        .map(NeutralReply::Inspection),
        NeutralAction::Events {
            run_id,
            after_sequence,
            limit,
        } => {
            let store = super::RunStore::open()?;
            let view = inspect(
                state,
                &store,
                project,
                &run_id,
                after_sequence,
                limit,
                caller.as_ref(),
            )?;
            Ok(NeutralReply::Events(view["events"].clone()))
        }
        NeutralAction::Start { request } => start_request(state, project, request, caller, false),
        NeutralAction::StartFactory {
            request,
            credential_reference,
            merge_grant,
        } => start_request_with_credentials(
            state,
            project,
            request,
            caller.clone(),
            false,
            (Some(&credential_reference), merge_grant),
            caller,
        ),
        NeutralAction::StartDelivery {
            story,
            key,
            verify_command,
            target_branch,
            pull_request,
            publish,
        } => start_delivery(
            state,
            project,
            &story,
            &key,
            verify_command.as_deref(),
            target_branch.as_deref(),
            pull_request.as_ref(),
            publish,
            caller,
        ),
        NeutralAction::DeliveryRuns {
            story,
            include_policy,
        } => {
            let policy = include_policy
                .then(|| delivery_policy(state, project, caller.as_ref()))
                .transpose()?;
            let runs = delivery_runs(state, project, &story)?;
            match (policy, runs) {
                (Some(policy), NeutralReply::DeliveryRuns(runs)) => {
                    Ok(NeutralReply::DeliveryPolicy(
                        json!({"project": project, "policy": policy, "runs": runs}),
                    ))
                }
                (_, runs) => Ok(runs),
            }
        }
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
        } => {
            let owner = state.workflow_runtime.neutral_owner()?;
            settling_caller(&owner.store, &run_id, caller.as_ref())?;
            command(
                state,
                project,
                &run_id,
                &command_id,
                expected_sequence,
                NeutralExecutionCommand::Cancel,
            )
        }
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
            let caller = settling_caller(&owner.store, &run_id, caller.as_ref())?;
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
    start_request_with_credentials(
        state,
        project,
        request,
        caller.clone(),
        from_start_delivery,
        (None, None),
        caller,
    )
}

fn start_request_with_credentials(
    state: &Arc<AppState>,
    project: &str,
    request: super::neutral::NeutralStartRequest,
    caller: Option<super::NativeCaller>,
    from_start_delivery: bool,
    credentials: (
        Option<&str>,
        Option<crate::workflows::trigger::StandingGrant>,
    ),
    initiator: Option<super::NativeCaller>,
) -> Result<NeutralReply, String> {
    let (credential_reference, merge_grant) = credentials;
    if let Some(grant) = &merge_grant {
        grant.validate()?;
        if grant.actions.len() != 1 || !grant.actions.contains("pr.merge_pr") {
            return Err("factory merge grant must contain only pr.merge_pr".into());
        }
    }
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
        super::NativeContext::require_factory_merge_grant(
            &owner.store,
            &run.id,
            merge_grant.as_ref(),
        )?;
        if !host.resume_run(&owner.store, &run.id, caller.as_ref(), project)? {
            let context = super::neutral_native::capture(
                state,
                host.as_ref(),
                caller.clone(),
                project,
                std::iter::once(&run.closure.root).chain(&run.closure.children),
                &run.closure.descriptors,
            )?;
            if let Some(mut context) = context {
                context.factory_merge_grant = merge_grant.clone();
                host.bind_run(&owner.store, &run.id, context)?;
            }
        }
        state
            .workflow_runtime
            .factory_credentials
            .bind(credential_reference, &request, &run.id)?;
        state.workflow_runtime.wake(&run.id);
        return inspect(
            state,
            &owner.store,
            project,
            &run.id,
            0,
            500,
            initiator.as_ref(),
        )
        .map(NeutralReply::Inspection);
    }
    let is_delivery_key = request
        .request_id
        .starts_with(super::plan_delivery::RUN_PREFIX);
    if is_delivery_key && !from_start_delivery {
        return Err(crate::workflows::neutral_api::refusal::DELIVERY_KEY_RESERVED.into());
    }
    // A click of the Owner can still repeat a delivery on purpose.
    if from_start_delivery && !matches!(initiator, Some(super::NativeCaller::Owner)) {
        let story = request
            .inputs
            .get("story")
            .ok_or("delivery request without a story")?;
        refuse_second_delivery(&owner.store, project, story, &request.request_id)?;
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
    let run = owner.start_neutral_for_caller(
        &store,
        &request,
        &catalog,
        &handlers,
        initiator.as_ref(),
    )?;
    if let Some(mut context) = context {
        context.factory_merge_grant = merge_grant;
        host.bind_run(&owner.store, &run.id, context)?;
    }
    state
        .workflow_runtime
        .factory_credentials
        .bind(credential_reference, &request, &run.id)?;
    state.workflow_runtime.wake(&run.id);
    inspect(
        state,
        &owner.store,
        project,
        &run.id,
        0,
        500,
        initiator.as_ref(),
    )
    .map(NeutralReply::Inspection)
}

/// Refuse a new key while a run of the story is active, or when a run delivered
/// the story as it is now. A changed story, and a run that ended without a
/// delivery, can start again. A key that already has a run is not a new key. The
/// start holds the start lock for this check, so two new keys cannot both pass.
fn refuse_second_delivery(
    store: &super::RunStore,
    project: &str,
    story: &Value,
    request_id: &str,
) -> Result<(), String> {
    use crate::workflows::neutral_api::refusal::{DELIVERY_ACTIVE, DELIVERY_DONE};
    let prefix = delivery_prefix(story["id"].as_str().unwrap_or_default())?;
    let runs = store.neutral_runs_with_request_prefix(project, &prefix)?;
    if runs.iter().any(|(_, existing)| existing == request_id) {
        return Ok(());
    }
    for (id, existing) in runs {
        let snapshot = store.neutral_execution(&id)?;
        let refusal = match &snapshot.status {
            NeutralStatus::Running => DELIVERY_ACTIVE,
            NeutralStatus::Completed { outcome }
                if outcome == "delivered"
                    && snapshot.run.request.inputs.get("story") == Some(story) =>
            {
                DELIVERY_DONE
            }
            _ => continue,
        };
        let key = existing.strip_prefix(&prefix).unwrap_or_default();
        let refusal = format!("{refusal}{id}, key: {key}");
        if matches!(&snapshot.status, NeutralStatus::Completed { outcome } if outcome == "delivered")
            && !snapshot
                .run
                .inputs
                .get(super::delivery_publish::INPUT)
                .is_some_and(|input| input["enabled"] == true)
        {
            let location = super::delivery_checkout::result(&snapshot)
                .map_or_else(String::new, |result| {
                    format!(" Branch: {}, commit: {}.", result.branch, result.commit)
                });
            return Err(format!(
                "{refusal}. Delivered without publication.{location} Publishing this result needs an Owner decision."
            ));
        }
        return Err(refusal);
    }
    Ok(())
}

pub(super) fn delivery_prefix(story: &str) -> Result<String, String> {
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

fn install_delivery(
    state: &Arc<AppState>,
    project: &str,
    verify_command: Option<&[String]>,
    target_branch: Option<&str>,
    publish: bool,
    replace_scripts: bool,
    replace_command: bool,
) -> Result<
    (
        crate::workflows::neutral_api::model::NeutralDraft,
        Vec<String>,
    ),
    String,
> {
    let owner = state.workflow_runtime.neutral_owner()?;
    // Guard the entire first install, not just run admission. Drop this
    // guard before start_request, which takes the same lock.
    let _start = owner.neutral_start_lock.lock();
    let host = state.workflow_runtime.neutral_catalog_host()?;
    let installed = host.catalog(project)?;
    let registry = host.registry();
    let context = host.publication_context(project)?;
    let store = WorkflowStore::open()?;
    if verify_command.is_none()
        && !store.list_neutral_drafts(project)?.iter().any(|draft| {
            draft.name == super::plan_delivery::NAME && draft.latest_published_revision > 0
        })
    {
        return Err(crate::workflows::neutral_api::refusal::DELIVERY_VERIFICATION_REQUIRED.into());
    }
    let mut commands = super::plan_delivery::Commands::default();
    if let Some(command) = verify_command {
        commands.verify = command.to_vec();
        if !replace_command
            && let Some(closure) = published_delivery(state, project)?
            && std::iter::once(&closure.root)
                .chain(&closure.children)
                .flat_map(|publication| &publication.definition.instances)
                .any(|instance| {
                    instance.descriptor.name == "verify"
                        && instance.config.contains_key("verification_policy")
                })
        {
            super::plan_delivery::require_verify_command(&closure, command)?;
            commands.verify.clear();
        }
    }
    let (draft, updated_scripts) = super::plan_delivery::install(
        &store,
        project,
        &installed,
        &registry,
        context.as_ref(),
        super::plan_delivery::Settings {
            commands: &commands,
            target: target_branch,
            publish,
        },
        replace_scripts,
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
    if let Some(command) = verify_command {
        super::plan_delivery::require_verify_command(&closure, command)?;
    }
    Ok((draft, updated_scripts))
}

/// Publish a revision whose graph can open a pull request. The Owner must allow it.
pub(super) fn install_publication(state: &Arc<AppState>, project: &str) -> Result<(), String> {
    install_delivery(state, project, None, None, true, true, false).map(|_| ())
}

pub(super) fn published_delivery(
    state: &Arc<AppState>,
    project: &str,
) -> Result<Option<super::neutral::RetainedClosure>, String> {
    let store = WorkflowStore::open()?;
    let Some(draft) = store
        .list_neutral_drafts(project)?
        .into_iter()
        .find(|d| d.name == super::plan_delivery::NAME && d.latest_published_revision > 0)
    else {
        return Ok(None);
    };
    let host = state.workflow_runtime.neutral_catalog_host()?;
    let registry = host.registry();
    let catalog = store.build_project_catalog(project, &host.catalog(project)?, &registry)?;
    super::neutral::RetainedClosure::resolve(
        &store,
        &crate::workflows::neutral_publication::PublicationRef {
            project: project.into(),
            id: draft.id,
            revision: draft.latest_published_revision,
        },
        &catalog,
        &registry.available_handlers(),
    )
    .map(Some)
}

pub(crate) fn delivery_limit(
    state: &Arc<AppState>,
    project: &str,
    allow: Option<bool>,
    expected_revision: Option<i64>,
    verify_command: Option<&[String]>,
    target_branch: Option<&str>,
) -> Result<NeutralReply, String> {
    use crate::workflows::neutral_api::refusal;
    let bot = crate::bots::list_at(&crate::db::path(crate::db::TUIC_DB), false)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|b| b.definition.bot_type == crate::bots::BotType::Orchestrator);
    if let Some(allow) = allow {
        let bot = bot.as_ref().ok_or(refusal::DELIVERY_BOT_REQUIRED)?;
        let limit = if allow {
            require_registered_delivery_project(project)?;
            if verify_command.is_some_and(|argv| argv.is_empty() || argv[0].trim().is_empty()) {
                return Err(refusal::DELIVERY_VERIFICATION_REQUIRED.into());
            }
            if let Some(target) = target_branch.filter(|target| !target.is_empty()) {
                if bot
                    .delivery_limits
                    .get(project)
                    .is_some_and(|limit| limit.publish)
                {
                    return Err(refusal::DELIVERY_PUBLISH_TARGET.into());
                }
                super::delivery_merge::validate_target(project, target)?;
            }
            let revision = published_delivery(state, project)?.map_or(0, |c| c.root.revision);
            if expected_revision != Some(revision) {
                return Err(refusal::PUBLICATION_REVISION_STALE.into());
            }
            let (_, updated_scripts) = install_delivery(
                state,
                project,
                verify_command,
                target_branch,
                false,
                true,
                true,
            )?;
            let closure =
                published_delivery(state, project)?.ok_or(refusal::PUBLICATION_REVISION_STALE)?;
            let configured = verify_command.is_some() || target_branch.is_some();
            if revision != 0 && (configured || closure.root.revision != revision) {
                if !configured && updated_scripts.is_empty() {
                    return Err(refusal::PUBLICATION_REVISION_STALE.into());
                }
                // Updating a command or scripts never grants permission, even for an unchanged command.
                // Keep the old pin and show the revision the Owner must allow separately.
                let mut reply = delivery_limit(state, project, None, None, None, None)?;
                if let NeutralReply::DeliveryLimit(value) = &mut reply {
                    value["updated_scripts"] = json!(updated_scripts);
                }
                return Ok(reply);
            }
            super::plan_delivery::require_shipped_steps(&closure)?;
            if revision == 0 {
                let mut shown = super::plan_delivery::Commands::default();
                if let Some(command) = verify_command {
                    shown.verify = command.to_vec();
                }
                if super::plan_delivery::delivery_commands(&closure) != json!(shown) {
                    return Err(refusal::PUBLICATION_REVISION_STALE.into());
                }
            }
            Some(crate::bots::DeliveryLimit {
                id: closure.root.id,
                revision: closure.root.revision,
                ..Default::default()
            })
        } else {
            None
        };
        crate::bots::set_delivery_limit(&bot.id, project, limit)?;
    }
    let bot = bot
        .map(|b| crate::bots::get_at(&crate::db::path(crate::db::TUIC_DB), &b.id))
        .transpose()
        .map_err(|e| e.to_string())?;
    let closure = published_delivery(state, project)?;
    let pin = bot.as_ref().and_then(|b| b.delivery_limits.get(project));
    let publication =
        closure
            .as_ref()
            .map(|c| crate::workflows::neutral_publication::PublicationRef {
                project: c.root.project.clone(),
                id: c.root.id.clone(),
                revision: c.root.revision,
            });
    let allowed = pin
        .zip(publication.as_ref())
        .is_some_and(|(pin, p)| pin.id == p.id && pin.revision == p.revision);
    if allow == Some(true)
        && allowed
        && let Some((bot, pin)) = bot.as_ref().zip(pin)
        // The permission is saved. A failed mail keeps the item open with its retry.
        && let Err(error) =
            crate::bots::questions::delivery_allowed(state, &bot.id, project, pin.revision)
    {
        tracing::warn!(source = "workflow", %error, "Delivery permission mail pending");
    }
    let target = closure.as_ref().and_then(super::delivery_merge::target);
    let mut reply = json!({"bot_id":bot.as_ref().map(|b| &b.id), "limit":pin, "publication":publication, "allowed":allowed, "commands":closure.as_ref().map(super::plan_delivery::delivery_commands).unwrap_or_else(|| json!(super::plan_delivery::Commands::default()))});
    if let Some(target) = target {
        reply["target_branch"] = json!(target);
    }
    Ok(NeutralReply::DeliveryLimit(reply))
}

fn require_registered_delivery_project(project: &str) -> Result<(), String> {
    if crate::bots::registered_project(project).is_none() {
        return Err("invalid: select a registered project before allowing story delivery".into());
    }
    Ok(())
}

fn delivery_bot(key: &str) -> Result<crate::bots::Bot, String> {
    crate::bots::list_at(&crate::db::path(crate::db::TUIC_DB), false)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|b| {
            b.definition.bot_type == crate::bots::BotType::Orchestrator
                && (b.id == key || b.definition.current_session_binding.as_deref() == Some(key))
        })
        .ok_or_else(|| crate::workflows::neutral_api::refusal::DELIVERY_ORCHESTRATOR_ONLY.into())
}

/// Open the Owner's item for a refused bot start. False means that the Owner
/// changed the permission since the refusal, so the caller checks it again.
#[allow(clippy::too_many_arguments)] // The start and the permission that it lacks.
fn request_delivery_permission(
    state: &Arc<AppState>,
    bot: &crate::bots::Bot,
    project: &str,
    story_id: &str,
    request_id: &str,
    correction: Option<&PullRequestCorrection>,
    revision: i64,
    reason: crate::bots::questions::Unallowed,
) -> Result<bool, String> {
    // Do not ask the user to allow a start that is refused after the Allow.
    if let Ok(mut story) = super::plan_delivery::story_input(project, story_id) {
        if let Some(correction) = correction {
            super::delivery_publish::describe(&mut story, correction);
        }
        let owner = state.workflow_runtime.neutral_owner()?;
        refuse_second_delivery(&owner.store, project, &story, request_id)?;
    }
    // An unknown story still needs the permission; its item only has no story link.
    let story = crate::stories::story_backend_for(project)
        .and_then(|backend| backend.require_unarchived_story(story_id))
        .ok();
    let opened = crate::bots::questions::request_delivery_at(
        &crate::db::path(crate::db::TUIC_DB),
        &bot.id,
        &crate::bots::questions::DeliveryPermission {
            project: project.into(),
            revision,
            plan_id: story.as_ref().map(|story| story.plan_id.clone()),
            story: story.as_ref().map(Into::into),
        },
        bot.delivery_limits.get(project),
        reason,
        crate::db::retention::now_ms(),
    )
    .map_err(|e| e.to_string())?;
    if opened {
        crate::boss_attention::changed(state);
    }
    Ok(opened)
}

fn delivery_caller(
    state: &Arc<AppState>,
    project: &str,
    story_id: &str,
    request_id: &str,
    correction: Option<&PullRequestCorrection>,
    caller: Option<super::NativeCaller>,
    verify_command: Option<&[String]>,
) -> Result<
    (
        Option<super::NativeCaller>,
        Option<super::neutral::RetainedClosure>,
    ),
    String,
> {
    use crate::bots::questions::Unallowed;
    use crate::workflows::neutral_api::refusal;
    if let Some(super::NativeCaller::Agent(key)) = &caller
        && crate::bots::is_bot_peer(key)?
    {
        let bot = delivery_bot(key)?;
        require_registered_delivery_project(project)?;
        let pin = bot.delivery_limits.get(project);
        let closure = published_delivery(state, project)?;
        let revision = closure.as_ref().map_or(0, |c| c.root.revision);
        let reason = match pin.zip(closure.as_ref()) {
            Some((pin, c)) if pin.id == c.root.id && pin.revision < c.root.revision => {
                Unallowed::EarlierRevision(pin.revision)
            }
            _ => Unallowed::Missing,
        };
        let Some(closure) = closure.filter(|c| {
            pin.is_some_and(|pin| pin.id == c.root.id && pin.revision == c.root.revision)
        }) else {
            if !request_delivery_permission(
                state, &bot, project, story_id, request_id, correction, revision, reason,
            )? {
                return delivery_caller(
                    state,
                    project,
                    story_id,
                    request_id,
                    correction,
                    caller,
                    verify_command,
                );
            }
            let denied = refusal::DELIVERY_LIMIT_DENIED;
            return Err(match reason.sentence("The Owner's", revision) {
                Some(sentence) => format!("{denied} {sentence}"),
                None => denied.into(),
            });
        };
        if let Some(command) = verify_command {
            super::plan_delivery::require_verify_command(&closure, command)?;
        }
        return Ok((Some(super::NativeCaller::Owner), Some(closure)));
    }
    if state
        .workflow_runtime
        .neutral_catalog_host()?
        .requires_trusted_caller()
    {
        super::NativeContext::capture_project(
            state,
            caller.clone().ok_or(refusal::NATIVE_CALLER_UNBOUND)?,
            std::path::Path::new(project),
        )?;
    }
    Ok((caller, None))
}

/// Whether this is the latest published delivery revision of the project.
pub(super) fn delivery_is_published(
    project: &str,
    id: &str,
    revision: i64,
) -> Result<bool, String> {
    Ok(WorkflowStore::open()?
        .list_neutral_drafts(project)?
        .iter()
        .any(|draft| {
            draft.name == super::plan_delivery::NAME
                && draft.id == id
                && draft.latest_published_revision == revision
        }))
}

/// The caller that ends or settles a run. A bot may do this only for a run that
/// it started itself, as the run records it. For its delivery it then acts as
/// the Owner, who the run is bound to, while the Owner allows the published
/// delivery revision of that project. Every other caller keeps its identity.
pub(super) fn settling_caller(
    store: &super::RunStore,
    run_id: &str,
    caller: Option<&super::NativeCaller>,
) -> Result<Option<super::NativeCaller>, String> {
    use crate::workflows::neutral_api::refusal;
    let Some(super::NativeCaller::Agent(key)) = caller else {
        return Ok(caller.cloned());
    };
    let Some(bot) = crate::bots::bot_for_peer(key)? else {
        return Ok(caller.cloned());
    };
    let run = store.neutral_run(run_id)?;
    if !run
        .initiating_session
        .as_deref()
        .is_some_and(|initiator| bot.owns_session(initiator))
    {
        return Err(refusal::BOT_RUN_FOREIGN.into());
    }
    if !run
        .request
        .request_id
        .starts_with(super::plan_delivery::RUN_PREFIX)
    {
        return Ok(caller.cloned());
    }
    let project = &run.request.publication.project;
    let allowed = match bot.delivery_limits.get(project) {
        Some(pin) => delivery_is_published(project, &pin.id, pin.revision)?,
        None => false,
    };
    if !allowed {
        return Err(format!("{}{run_id}", refusal::BOT_DELIVERY_WITHDRAWN));
    }
    Ok(Some(super::NativeCaller::Owner))
}

/// Start the plan and story delivery workflow for one story, installing it on
/// first use. A repeated key resumes that run: its retained request rebinds
/// the caller after a restart and wakes the run at its recorded position.
#[allow(clippy::too_many_arguments)] // The fields of the action and its caller.
fn start_delivery(
    state: &Arc<AppState>,
    project: &str,
    story: &str,
    key: &str,
    verify_command: Option<&[String]>,
    target_branch: Option<&str>,
    correction: Option<&PullRequestCorrection>,
    publish: Option<bool>,
    caller: Option<super::NativeCaller>,
) -> Result<NeutralReply, String> {
    if publish == Some(true) {
        return Err("start_delivery publish accepts only false; omit it to use the standing publication permission".into());
    }
    if key.is_empty() || key.len() > 200 {
        return Err(crate::workflows::neutral_api::refusal::DELIVERY_KEY_INVALID.into());
    }
    if verify_command.is_some_and(|argv| argv.is_empty() || argv[0].trim().is_empty()) {
        return Err(crate::workflows::neutral_api::refusal::DELIVERY_VERIFICATION_REQUIRED.into());
    }
    let initiator = caller.clone();
    let request_id = format!("{}{key}", delivery_prefix(story)?);
    let (caller, pin) = delivery_caller(
        state,
        project,
        story,
        &request_id,
        correction,
        caller,
        verify_command,
    )?;
    let owner = state.workflow_runtime.neutral_owner()?;
    if let Some((id, _)) = owner
        .store
        .neutral_runs_with_request_prefix(project, &request_id)?
        .into_iter()
        .find(|(_, existing)| *existing == request_id)
    {
        let retained = owner.store.neutral_run(&id)?;
        if let Some(command) = verify_command {
            super::plan_delivery::require_verify_command(&retained.closure, command)?;
        }
        let request = retained.request;
        if publish == Some(false)
            && request
                .inputs
                .get(super::delivery_publish::INPUT)
                .is_some_and(|input| input["enabled"] == true)
        {
            return Err(crate::workflows::neutral_api::refusal::REQUEST_IDENTITY_REUSED.into());
        }
        if pin.as_ref().is_some_and(|p| {
            p.root.id != request.publication.id || p.root.revision != request.publication.revision
        }) {
            return Err(crate::workflows::neutral_api::refusal::DELIVERY_RUN_SUPERSEDED.into());
        }
        let reply = start_request_with_credentials(
            state,
            project,
            request,
            caller,
            true,
            (None, None),
            initiator,
        )?;
        return Ok(delivery_intent_reply(reply, project, publish));
    }
    #[cfg(test)]
    BEFORE_DELIVERY_INSTALL.with(|hook| {
        let hook = hook.take();
        if let Some(hook) = hook {
            hook();
        }
    });
    let (publication, updated_scripts, supports_publication) = if let Some(pin) = &pin {
        if let Err(error) = super::plan_delivery::require_candidate_scripts(pin) {
            use crate::workflows::neutral_api::refusal::{
                DELIVERY_LEGACY_PUBLICATION, DELIVERY_SCRIPTS_OUTDATED,
            };
            if error.starts_with(DELIVERY_LEGACY_PUBLICATION)
                && let Some(super::NativeCaller::Agent(peer)) = &initiator
            {
                let bot = delivery_bot(peer)?;
                let revision = pin.root.revision;
                if !request_delivery_permission(
                    state,
                    &bot,
                    project,
                    story,
                    &request_id,
                    correction,
                    revision,
                    crate::bots::questions::Unallowed::OlderScripts,
                )? {
                    return start_delivery(
                        state,
                        project,
                        story,
                        key,
                        verify_command,
                        target_branch,
                        correction,
                        publish,
                        initiator,
                    );
                }
                return Err(DELIVERY_SCRIPTS_OUTDATED.into());
            }
            return Err(error);
        }
        (
            crate::workflows::neutral_publication::PublicationRef {
                project: project.into(),
                id: pin.root.id.clone(),
                revision: pin.root.revision,
            },
            Vec::new(),
            pin.root
                .definition
                .inputs
                .fields
                .contains_key(super::delivery_publish::INPUT),
        )
    } else {
        if let Some(target) = target_branch {
            // A start never replaces the setting of an installed workflow.
            if published_delivery(state, project)?.is_some() {
                return Err(
                    crate::workflows::neutral_api::refusal::PUBLICATION_REVISION_STALE.into(),
                );
            }
            super::delivery_merge::validate_target(project, target)?;
        }
        let (draft, scripts) = install_delivery(
            state,
            project,
            verify_command,
            target_branch,
            false,
            matches!(&initiator, Some(super::NativeCaller::Owner)),
            false,
        )?;
        (
            crate::workflows::neutral_publication::PublicationRef {
                project: project.into(),
                id: draft.id,
                revision: draft.latest_published_revision,
            },
            scripts,
            draft
                .definition
                .inputs
                .fields
                .contains_key(super::delivery_publish::INPUT),
        )
    };
    let mut story = super::plan_delivery::story_input(project, story)?;
    let mut publication_input = None;
    // Only a start of the bot publishes; the delivery of a person ends on its branch.
    if publish != Some(false)
        && let (Some(closure), Some(super::NativeCaller::Agent(peer))) = (&pin, &initiator)
        && delivery_bot(peer)?
            .delivery_limits
            .get(project)
            .is_some_and(|limit| limit.publish)
    {
        publication_input = Some(super::delivery_publish::input_for(
            state,
            closure,
            &story,
            &request_id,
            correction,
        )?);
    }
    if let Some(correction) = correction {
        if publication_input.is_none() {
            return Err(crate::workflows::neutral_api::refusal::DELIVERY_CORRECTION_BOT.into());
        }
        super::delivery_publish::describe(&mut story, correction);
    }
    let mut inputs = std::collections::BTreeMap::from([("story".to_owned(), story)]);
    inputs
        .extend(publication_input.map(|input| (super::delivery_publish::INPUT.to_owned(), input)));
    if publish == Some(false) && supports_publication {
        inputs.insert(
            super::delivery_publish::INPUT.to_owned(),
            json!({"enabled": false}),
        );
    }
    let request = super::neutral::NeutralStartRequest {
        handoff: Default::default(),
        publication,
        request_id,
        inputs,
        subject: Some(
            [(
                "workspace".to_owned(),
                json!({"reference": "workspace", "id": project}),
            )]
            .into(),
        ),
        limits: super::plan_delivery::limits(),
    };
    let mut reply = start_request_with_credentials(
        state,
        project,
        request,
        caller,
        true,
        (None, None),
        initiator,
    )?;
    if let NeutralReply::Inspection(value) = &mut reply {
        value["updated_scripts"] = json!(updated_scripts);
    }
    Ok(delivery_intent_reply(reply, project, publish))
}

/// Add the explicit request result without changing receipts of omitted intent.
fn delivery_intent_reply(
    mut reply: NeutralReply,
    project: &str,
    publish: Option<bool>,
) -> NeutralReply {
    if publish == Some(false)
        && let NeutralReply::Inspection(value) = &mut reply
    {
        let supported =
            value["snapshot"]["run"]["closure"]["root"]["definition"]["inputs"]["fields"]
                .get(super::delivery_publish::INPUT)
                .is_some();
        value["delivery_publication"] = json!({"project": project, "enabled": false, "reason": if supported { "request_disabled" } else { "workflow_has_no_publication" }});
    }
    reply
}

/// Read only the calling bot's existing project grant. This does not admit a start.
fn delivery_policy(
    state: &Arc<AppState>,
    project: &str,
    caller: Option<&super::NativeCaller>,
) -> Result<Value, String> {
    use crate::workflows::neutral_api::refusal;
    let Some(super::NativeCaller::Agent(peer)) = caller else {
        return Err(refusal::DELIVERY_ORCHESTRATOR_ONLY.into());
    };
    let bot = delivery_bot(peer)?;
    require_registered_delivery_project(project)?;
    let pin = bot
        .delivery_limits
        .get(project)
        .ok_or(refusal::DELIVERY_LIMIT_DENIED)?;
    let closure = published_delivery(state, project)?;
    let allowed = closure
        .as_ref()
        .is_some_and(|closure| pin.id == closure.root.id && pin.revision == closure.root.revision);
    let supported = closure.as_ref().is_some_and(|closure| {
        closure
            .root
            .definition
            .inputs
            .fields
            .contains_key(super::delivery_publish::INPUT)
    });
    Ok(json!({
        "project": project, "bot_id": bot.id, "limit": pin, "allowed": allowed,
        "publication_enabled": allowed && pin.publish && supported,
        "publication": closure.as_ref().map(|closure| json!({"project": project, "id": closure.root.id, "revision": closure.root.revision})),
        "target_branch": closure.as_ref().and_then(super::delivery_merge::target),
        "commands": closure.as_ref().map(super::plan_delivery::delivery_commands),
    }))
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
    let initiator = caller.clone();
    // A bot starts only the workflow that the Owner chose. The run is bound to the
    // Owner, so the bot cannot answer its questions.
    let (caller, allowed) = match &caller {
        Some(super::NativeCaller::Agent(key)) if crate::bots::is_bot_peer(key)? => {
            require_registered_delivery_project(project)?;
            let allowed =
                super::bot_permission::review_binding(&delivery_bot(key)?, project, binding)?;
            (Some(super::NativeCaller::Owner), Some(allowed))
        }
        _ => (caller.clone(), None),
    };
    let binding = pr::select(
        pr::bindings(&workflows, project, &pull.repository)?,
        &pull.repository,
        allowed
            .as_ref()
            .map_or(binding, |binding| Some(binding.draft.id.as_str())),
    )?;
    if allowed
        .as_ref()
        .is_some_and(|allowed| allowed.revision != binding.revision)
    {
        return Err(crate::workflows::neutral_api::refusal::DELIVERY_REVIEW_STALE.into());
    }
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
    let reserve = |replay: &str| {
        owner.store.reserve_trigger(
            project,
            &binding.draft.id,
            event.clone(),
            request.clone(),
            replay,
        )
    };
    let mut intent = reserve("")?;
    // GitHub can accept the merge only after an earlier run of the bot ended, for
    // example when a person approves later. The same head then gets a new run, but
    // never after a review that asked for changes.
    while allowed.is_some()
        && let Some(earlier) = intent.admission.run_id.clone()
        && owner.store.neutral_execution(&earlier)?.status != NeutralStatus::Running
    {
        let head = event.values.get("head").and_then(Value::as_str);
        if super::native_github::source::rejected(&owner.store, &earlier, head.unwrap_or_default())?
        {
            return Err(format!(
                "{}{earlier}",
                crate::workflows::neutral_api::refusal::BOT_REVIEW_REJECTED
            ));
        }
        intent = reserve(&earlier)?;
    }
    let reply = match start_request_with_credentials(
        state,
        project,
        intent.request.clone(),
        caller,
        false,
        (None, None),
        initiator,
    ) {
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
/// running run that waits for a resume after a restart; `reason` is null except for
/// a blocked run.
fn delivery_runs(
    state: &Arc<AppState>,
    project: &str,
    story: &str,
) -> Result<NeutralReply, String> {
    let prefix = delivery_prefix(story)?;
    let owner = state.workflow_runtime.neutral_owner()?;
    let host = state.workflow_runtime.neutral_catalog_host().ok();
    let current_story = super::plan_delivery::story_input(project, story);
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
                "result": super::delivery_checkout::result(&snapshot),
                "evidence": super::delivery_checkout::evidence(&snapshot, current_story.as_ref())?,
                "reason": super::delivery_checkout::stop_reason(&snapshot),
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
