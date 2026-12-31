//! One neutral workflow wire contract; transports do not own service authority.
pub(crate) mod agent_view;
pub(crate) mod author;
pub(crate) mod drafts;
pub(crate) mod model;
pub(crate) mod refusal;
mod scripts;
pub(crate) mod templates;
mod triggers;
pub(crate) mod validation;
use super::WorkflowStore;
use super::catalog::WorkflowCatalog;
use super::neutral_admission::NeutralAdmissionService;
use crate::state::AppState;
use model::{CatalogView, NeutralAction, NeutralReply, PublicationView, UnreadablePublication};
use std::sync::Arc;

use super::neutral_host::NeutralCatalogHost;

fn publication_list(
    store: &WorkflowStore,
    project: &str,
    catalog: &WorkflowCatalog,
    host: &dyn NeutralCatalogHost,
) -> Result<(Vec<PublicationView>, Vec<UnreadablePublication>), String> {
    let conn = store.connect()?;
    let mut query=conn.prepare("SELECT id,revision FROM neutral_workflow_publications WHERE project=?1 ORDER BY id,revision").map_err(|e| e.to_string())?;
    let refs = query
        .query_map([project], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let handlers = host.registry().available_handlers();
    let mut readable = Vec::new();
    let mut unreadable = Vec::new();
    for (id, revision) in refs {
        match store
            .get_neutral_publication(project, &id, revision, catalog, &handlers)
            .and_then(|p| store.neutral_publication_view(p))
        {
            Ok(publication) => readable.push(publication),
            Err(reason) => unreadable.push(UnreadablePublication {
                id,
                revision,
                reason,
            }),
        }
    }
    Ok((readable, unreadable))
}

pub(crate) fn catalog_reply(
    store: &WorkflowStore,
    project: &str,
    catalog: &WorkflowCatalog,
    host: &dyn NeutralCatalogHost,
) -> Result<NeutralReply, String> {
    let registry = host.registry();
    let (catalog, operations) = store.load_project_catalog(project, catalog, &registry)?;
    let (metanodes, unreadable_metanodes) = publication_list(store, project, &catalog, host)?;
    let usable = |descriptor: &&super::catalog::ActivityDescriptor| {
        !matches!(&descriptor.target, Some(super::catalog::ReusableTarget::Subflow { publication })
            if publication.reference.project == project && unreadable_metanodes.iter().any(|row| row.id == publication.reference.id
                && row.revision == publication.reference.revision))
    };
    for descriptor in operations.iter().filter(usable) {
        store.check_reusable_operation(project, descriptor, &catalog, &registry)?;
    }
    Ok(NeutralReply::Catalog(CatalogView {
        activities: catalog.descriptors().filter(usable).cloned().collect(),
        latest_activities: catalog
            .latest_descriptors()
            .filter(usable)
            .cloned()
            .collect(),
        metanodes,
        unreadable_metanodes,
    }))
}

pub(crate) fn neutral_action(
    state: &Arc<AppState>,
    project: &str,
    action: NeutralAction,
    caller: Option<super::NativeCaller>,
) -> Result<NeutralReply, String> {
    if !crate::fs::is_absolute_on_any_platform(project) {
        return Err(refusal::PROJECT_NOT_ABSOLUTE.into());
    }
    // The item of an ended run can outlive its checkout, for example a removed
    // worktree. `run_action` compares the project with the one that the run records.
    if matches!(action, NeutralAction::DismissEndedRun { .. })
        && !std::path::Path::new(project).is_dir()
    {
        return super::run::neutral_api::run_action(state, project, action, caller);
    }
    // Workflow publications and native policy belong to the selected checkout,
    // not the shared Progress journal owner inferred from workspace inventory.
    let project_path = tuic_ipc::paths::canonicalize_verbatim(project).map_err(|error| {
        format!("project_unavailable: cannot access project root '{project}': {error}")
    })?;
    if !project_path.is_dir() {
        return Err(format!(
            "project_unavailable: project root '{}' is not a directory",
            project_path.display()
        ));
    }
    let project = project_path.to_string_lossy().into_owned();
    match action {
        NeutralAction::DeliveryLimit {
            allow,
            expected_revision,
            verify_command,
            target_branch,
        } => {
            if allow.is_some() && !matches!(&caller, Some(super::NativeCaller::Owner)) {
                return Err(refusal::DELIVERY_LIMIT_OWNER.into());
            }
            return super::run::neutral_api::delivery_limit(
                state,
                &project,
                allow,
                expected_revision,
                verify_command.as_deref(),
                target_branch.as_deref(),
            );
        }
        NeutralAction::DeliveryPublication {
            publish,
            review_binding,
            review_revision,
        } => {
            return super::run::bot_permission::set(
                state,
                &project,
                publish,
                review_binding.as_deref(),
                review_revision,
                caller.as_ref(),
            );
        }
        NeutralAction::StartDelivery {
            ref target_branch, ..
        } => {
            if target_branch.is_some() && !matches!(&caller, Some(super::NativeCaller::Owner)) {
                return Err(refusal::DELIVERY_LIMIT_OWNER.into());
            }
            return super::run::neutral_api::run_action(state, &project, action, caller);
        }
        _ => {}
    }
    let store = WorkflowStore::open()?;
    if matches!(&action, NeutralAction::SaveTriggerBinding { draft, .. } if draft.standing_grant.is_some())
        && !matches!(&caller, Some(super::NativeCaller::Owner))
    {
        return Err("standing grants require authenticated Owner authority".into());
    }

    if let NeutralAction::EnableTriggerBinding {
        id, enabled: true, ..
    } = &action
        && !matches!(&caller, Some(super::NativeCaller::Owner))
        && store
            .stored_neutral_trigger_bindings(&project)?
            .iter()
            .any(|binding| binding.draft.id == *id && binding.draft.standing_grant.is_some())
    {
        return Err("enabling a standing grant requires authenticated Owner authority".into());
    }

    if matches!(
        &action,
        NeutralAction::StartFactory {
            merge_grant: Some(_),
            ..
        }
    ) && !matches!(&caller, Some(super::NativeCaller::Owner))
    {
        return Err("factory merge grants require authenticated Owner authority".into());
    }

    if matches!(&action, NeutralAction::CreateDraft { .. }) {
        crate::mcp_http::tool_usage::note_definitions_changed();
    }
    match action {
        NeutralAction::TriggerSchema { source, kind } => {
            return super::trigger::trigger_schema(source, &kind).map(NeutralReply::Schema);
        }
        NeutralAction::Templates {} => {
            return templates::templates().map(NeutralReply::Templates);
        }
        NeutralAction::TriggerBindings {} => {
            let mut bindings = store.neutral_trigger_bindings(&project)?;
            super::github_poll::report_intake_refusals(state, &mut bindings);
            return Ok(NeutralReply::TriggerBindings(bindings));
        }
        NeutralAction::CreateDraft {
            name,
            definition,
            editor,
        } => {
            return store
                .create_neutral_draft(&project, name, definition, editor)
                .map(NeutralReply::Draft);
        }
        NeutralAction::ListDrafts {} => {
            return store
                .list_neutral_drafts(&project)
                .map(NeutralReply::Drafts);
        }
        NeutralAction::GetDraft { id } => {
            return store
                .get_neutral_draft(&project, &id)
                .map(NeutralReply::Draft);
        }
        NeutralAction::UpdateDraft {
            id,
            expected_revision,
            name,
            definition,
            editor,
        } => {
            return store
                .update_neutral_draft(&project, &id, expected_revision, name, definition, editor)
                .map(NeutralReply::Draft);
        }
        NeutralAction::Start { .. }
        | NeutralAction::StartFactory { .. }
        | NeutralAction::DeliveryRuns { .. }
        | NeutralAction::PrReviewTargets { .. }
        | NeutralAction::StartPrReview { .. }
        | NeutralAction::ListRuns { .. }
        | NeutralAction::DismissEndedRun { .. }
        | NeutralAction::ReleaseWorkspace { .. }
        | NeutralAction::Inspect { .. }
        | NeutralAction::Events { .. }
        | NeutralAction::Cancel { .. }
        | NeutralAction::Answer { .. }
        | NeutralAction::ResolveMutation { .. }
        | NeutralAction::OperatorAnswer { .. } => {
            return super::run::neutral_api::run_action(state, &project, action, caller);
        }
        _ => {}
    }
    let host = state.workflow_runtime.neutral_catalog_host()?;
    let installed = host.catalog(&project)?;
    if matches!(action, NeutralAction::Catalog {}) {
        return catalog_reply(&store, &project, &installed, host.as_ref());
    }
    let registry = host.registry();
    let catalog = store.build_project_catalog(&project, &installed, &registry)?;
    let handlers = registry.available_handlers();
    match action {
        NeutralAction::CorrectionPolicyRegion { region } => {
            let definition = region.definition(&store, &project, &catalog, &handlers)?;
            Ok(NeutralReply::CorrectionRegion(
                model::CorrectionRegionView {
                    region: region.region,
                    definition,
                },
            ))
        }
        NeutralAction::CorrectionRegion { region } => correction_reply(region, &catalog),
        NeutralAction::SaveTriggerBinding { .. }
        | NeutralAction::EnableTriggerBinding { .. }
        | NeutralAction::PreviewTriggerMapping { .. }
        | NeutralAction::ReplayTrigger { .. } => {
            triggers::action(state, &store, &project, action, &catalog, &handlers)
        }
        NeutralAction::Author {
            base,
            edits,
            target_operations,
            save_digest,
        } => author::author(
            &store,
            &project,
            &catalog,
            &handlers,
            author::Request {
                base,
                edits,
                target_operations,
                save_digest,
            },
        ),
        NeutralAction::Validate { definition } => {
            for instance in &definition.instances {
                if let Some(descriptor) = catalog.get(&instance.descriptor)
                    && descriptor.target.is_some()
                {
                    store.check_reusable_operation(&project, descriptor, &catalog, &registry)?;
                }
            }
            Ok(NeutralReply::Validation(validation::validate(
                &definition,
                &catalog,
                &handlers,
            )))
        }
        NeutralAction::Preview {
            definition,
            inputs,
            subject,
        } => validation::preview(
            host.as_ref(),
            &project,
            definition,
            inputs,
            subject,
            &catalog,
            &handlers,
        )
        .map(NeutralReply::Preview),
        NeutralAction::Publish {
            id,
            expected_revision,
        } => {
            let draft = store.get_neutral_draft(&project, &id)?;
            if draft.revision != expected_revision {
                return Err(refusal::DRAFT_REVISION_CHANGED.into());
            }
            let context = host.publication_context(&project)?;
            let publication = NeutralAdmissionService {
                store: &store,
                catalog: &catalog,
                registry: &registry,
            }
            .publish_draft(Some(context.as_ref()), &draft)?;
            crate::mcp_http::tool_usage::note_definitions_changed();
            store
                .neutral_publication_view(publication)
                .map(NeutralReply::Publication)
        }
        NeutralAction::GetPublication { id, revision } => store
            .get_neutral_publication(&project, &id, revision, &catalog, &handlers)
            .and_then(|p| store.neutral_publication_view(p))
            .map(NeutralReply::Publication),
        NeutralAction::ClonePublication { id, revision, name } => {
            let publication =
                store.get_neutral_publication(&project, &id, revision, &catalog, &handlers)?;
            let view = store.neutral_publication_view(publication)?;
            store
                .create_neutral_draft(&project, name, view.publication.definition, view.editor)
                .map(NeutralReply::Draft)
        }
        NeutralAction::SaveChildDispatch {
            cohort,
            expected_version,
            id,
            publication,
        } => {
            if publication.reference.project != project {
                return Err(refusal::CHILD_CROSS_PROJECT.into());
            }
            let child = store.get_neutral_publication(
                &project,
                &publication.reference.id,
                publication.reference.revision,
                &catalog,
                &handlers,
            )?;
            let descriptor =
                super::native_child::descriptor(id, publication, &child, &catalog, cohort)?;
            store.save_reusable_operation(
                &project,
                expected_version,
                descriptor.clone(),
                &catalog,
                &registry,
            )?;
            Ok(NeutralReply::Operation(descriptor))
        }
        NeutralAction::SaveSubflow {
            expected_version,
            id,
            publication,
        } => {
            if publication.project != project {
                return Err(refusal::PUBLICATION_FOREIGN_PROJECT.into());
            }
            let child = store.get_neutral_publication(
                &project,
                &publication.id,
                publication.revision,
                &catalog,
                &handlers,
            )?;
            let descriptor = super::reusable_operation::published_subflow(id, &child)?;
            store.save_reusable_operation(
                &project,
                expected_version,
                descriptor.clone(),
                &catalog,
                &registry,
            )?;
            Ok(NeutralReply::Operation(descriptor))
        }
        NeutralAction::SaveScript {
            expected_version,
            script,
        } => {
            let descriptor = script.capture(&project)?;
            // Script targets are self-contained. With the installed catalog we
            // preserve host collisions, and the store handles saved-version
            // conflicts under its transaction even for a repeated exact id.
            store.save_reusable_operation(
                &project,
                expected_version,
                descriptor.clone(),
                &installed,
                &registry,
            )?;
            Ok(NeutralReply::Operation(descriptor))
        }
        NeutralAction::SaveOperation {
            expected_version,
            descriptor,
        } => {
            store.save_reusable_operation(
                &project,
                expected_version,
                descriptor.clone(),
                &catalog,
                &registry,
            )?;
            Ok(NeutralReply::Operation(descriptor))
        }
        NeutralAction::SavePreset {
            id,
            expected_revision,
            instance,
        } => store
            .save_activity_preset(
                &project,
                &id,
                expected_revision,
                instance,
                &catalog,
                &handlers,
            )
            .map(NeutralReply::Preset),
        NeutralAction::GetPreset { id, revision } => store
            .get_activity_preset(&project, &id, revision, &catalog, &handlers)
            .map(NeutralReply::Preset),
        _ => unreachable!("draft and run actions returned above"),
    }
}

pub(crate) fn correction_reply(
    region: super::correction_region::CorrectionRegion,
    catalog: &WorkflowCatalog,
) -> Result<NeutralReply, String> {
    let definition = region.definition(catalog)?;
    Ok(NeutralReply::CorrectionRegion(
        model::CorrectionRegionView { region, definition },
    ))
}
