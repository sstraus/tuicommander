//! What the Owner lets the runs of a bot write to GitHub without a question.
//! The choice belongs to one project, is off by default and is read from the
//! store for each write. Without it every write asks, as in any other run.
use super::{
    NativeCaller, RunStore, delivery_checkout,
    native_github::{self, GitHubAction, GitHubRequest},
    neutral::NeutralRun,
    neutral_runtime::NeutralInvocation,
    neutral_trigger_store::TriggerIntent,
};
use crate::bots::{Bot, BotType, DeliveryLimit, ReviewLimit};
use crate::state::AppState;
use crate::workflows::{
    WorkflowStore,
    neutral_api::{model::NeutralReply, refusal},
    trigger::{NeutralTriggerBinding, TriggerSource},
};
use serde_json::json;
use std::sync::Arc;

const PUBLICATION: &str = "native.publication.github";
const REVIEW: &str = "installed.github.pull_request.review";
const RERUN: &str = "installed.github.pull_request.rerun_failed";
pub(super) const UPDATE: &str = "installed.github.pull_request.update_branch";

pub(super) enum Permission {
    /// The write needs no question.
    Covered(crate::bots::authority::AutomaticAuthority),
    /// Neither this permission nor a grant of the workflow covers the write.
    Refused,
    /// Only the grants of the workflow itself decide.
    Ordinary,
}

pub(super) fn check(
    store: &RunStore,
    run: &NeutralRun,
    invocation: &NeutralInvocation,
) -> Result<Permission, String> {
    let Some(session) = run.initiating_session.as_deref() else {
        return Ok(Permission::Ordinary);
    };
    let bots = bots_of(session)?;
    if bots.is_empty() {
        return Ok(Permission::Ordinary);
    }
    let limit = limit(&bots, &run.request.publication.project);
    if run
        .request
        .request_id
        .starts_with(super::plan_delivery::RUN_PREFIX)
    {
        return Ok(match limit {
            Some(limit) if delivery(store, run, invocation, limit)? => covered(
                &bots,
                run,
                invocation,
                "bot_delivery",
                &limit.id,
                limit.revision,
                request(invocation)?.map(|request| request.repository),
            ),
            _ => Permission::Refused,
        });
    }
    let Some(intent) = pull_request(store, run)? else {
        return Ok(Permission::Ordinary);
    };
    let Some(review) = limit.and_then(|limit| limit.review.as_ref()) else {
        return Ok(Permission::Refused);
    };
    if !selected(run, &intent, review)? {
        return Ok(Permission::Refused);
    }
    Ok(if reviewed(store, run, invocation, &intent)? {
        for bot in &bots {
            tracing::info!(source = "bots", bot_id = %bot.id,
                tool = %invocation.descriptor.handler.name, rule = "bot_review_and_merge",
                project = %run.request.publication.project, "Bot write allowed by rule");
        }
        covered(
            &bots,
            run,
            invocation,
            "bot_review_and_merge",
            &review.binding,
            review.revision,
            invocation
                .inputs
                .get("repository")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .or(request(invocation)?.map(|request| request.repository)),
        )
    } else {
        Permission::Ordinary
    })
}

fn covered(
    bots: &[Bot],
    run: &NeutralRun,
    invocation: &NeutralInvocation,
    rule: &str,
    binding: &str,
    revision: i64,
    repository: Option<String>,
) -> Permission {
    Permission::Covered(crate::bots::authority::AutomaticAuthority {
        bot: bots
            .iter()
            .find(|bot| {
                bot.deleted_ms.is_none()
                    && bot.definition.bot_type == BotType::Orchestrator
                    && bot
                        .delivery_limits
                        .contains_key(&run.request.publication.project)
            })
            .map(|bot| bot.id.clone()),
        run: Some(run.id.clone()),
        effect: None,
        tool: invocation.descriptor.handler.name.clone(),
        rule: rule.into(),
        binding: Some(binding.into()),
        revision: Some(revision),
        repository,
        at_ms: 0,
    })
}

fn bots_of(session: &str) -> Result<Vec<Bot>, String> {
    let mut bots = crate::bots::list_at(&crate::db::path(crate::db::TUIC_DB), true)
        .map_err(|e| e.to_string())?;
    bots.retain(|bot| bot.owns_session(session));
    Ok(bots)
}

fn limit<'a>(bots: &'a [Bot], project: &str) -> Option<&'a DeliveryLimit> {
    bots.iter()
        .filter(|bot| bot.deleted_ms.is_none() && bot.definition.bot_type == BotType::Orchestrator)
        .find_map(|bot| bot.delivery_limits.get(project))
}

/// Whether the Owner allows this run of the bot to review and merge this head.
pub(super) fn reviews(
    store: &RunStore,
    run: &NeutralRun,
    repository: &str,
    number: u64,
    head: &str,
) -> Result<bool, String> {
    let Some(session) = run.initiating_session.as_deref() else {
        return Ok(false);
    };
    let bots = bots_of(session)?;
    let Some(review) =
        limit(&bots, &run.request.publication.project).and_then(|limit| limit.review.as_ref())
    else {
        return Ok(false);
    };
    let Some(intent) = pull_request(store, run)? else {
        return Ok(false);
    };
    Ok(selected(run, &intent, review)? && examined(&intent, repository, number, head))
}

pub(super) fn pull_request_resource(repository: &str, number: u64) -> String {
    format!(
        "github:{}/pull_request/{number}",
        repository.to_ascii_lowercase()
    )
}

fn examined(intent: &TriggerIntent, repository: &str, number: u64, head: &str) -> bool {
    intent.event.resource == pull_request_resource(repository, number)
        && intent.event.values.get("head") == Some(&json!(head))
}

/// A delivery sends its reviewed commit to its own new branch, opens the pull
/// request and marks that pull request ready; or it adds the commit to the one open
/// pull request that it was started for. The write guards compare the branch and the
/// commit again, and refuse a fork, another head or a commit that replaces others.
fn delivery(
    store: &RunStore,
    run: &NeutralRun,
    invocation: &NeutralInvocation,
    limit: &DeliveryLimit,
) -> Result<bool, String> {
    let publication = &run.request.publication;
    if !limit.publish
        || !limit.pins(&publication.id, publication.revision)
        || super::delivery_merge::target(&run.closure).is_some()
    {
        return Ok(false);
    }
    let Some(request) = request(invocation)? else {
        return Ok(false);
    };
    if !super::neutral_api::delivery_is_published(
        &publication.project,
        &publication.id,
        publication.revision,
    )? {
        return Ok(false);
    }
    let Some(delivery) = delivery_checkout::published(store, &run.id)? else {
        return Ok(false);
    };
    if request.commit != delivery.commit || request.tree != delivery.tree {
        return Ok(false);
    }
    Ok(match &request.action {
        GitHubAction::PushBranch { branch, pr: None } | GitHubAction::OpenPr { branch, .. } => {
            *branch == delivery.branch
        }
        GitHubAction::PushBranch {
            branch,
            pr: Some(lease),
        } => super::delivery_publish::corrects(&run.request.inputs, branch, lease),
        GitHubAction::MarkReady { number } => {
            native_github::receipts(store, &run.id)?
                .iter()
                .any(|receipt| {
                    receipt.account == request.account
                        && receipt.repository == request.repository
                        && receipt.commit == request.commit
                        && receipt.number == Some(*number)
                        && matches!(receipt.action, GitHubAction::OpenPr { .. })
                })
        }
        _ => false,
    })
}

/// A review reruns failed checks once and updates the branch, both only for the
/// head that it examines. It publishes the review, merges that head and removes the merged branch; the
/// write guards require its own review, the approval and the branch of a delivery.
fn reviewed(
    store: &RunStore,
    run: &NeutralRun,
    invocation: &NeutralInvocation,
    intent: &TriggerIntent,
) -> Result<bool, String> {
    let handler = invocation.descriptor.handler.name.as_str();
    if matches!(handler, REVIEW | RERUN | UPDATE) {
        let inputs = &invocation.inputs;
        let text = |name: &str| inputs.get(name).and_then(|value| value.as_str());
        let number = inputs.get("number").and_then(|number| number.as_u64());
        let (Some(repository), Some(number), Some(head)) =
            (text("repository"), number, text("head"))
        else {
            return Ok(false);
        };
        if !examined(intent, repository, number, head) {
            return Ok(false);
        }
        return Ok(handler != RERUN
            || !store
                .neutral_execution(&run.id)?
                .effects
                .values()
                .any(|effect| {
                    effect.dispatched
                        && effect.key.fence != invocation.fence
                        && effect.invocation.descriptor.handler.name == RERUN
                }));
    }
    Ok(
        request(invocation)?.is_some_and(|request| match request.action {
            GitHubAction::Review { number, .. } | GitHubAction::MergePr { number } => {
                examined(intent, &request.repository, number, &request.commit)
            }
            GitHubAction::DeleteBranch { .. } => true,
            _ => false,
        }),
    )
}

fn request(invocation: &NeutralInvocation) -> Result<Option<GitHubRequest>, String> {
    if invocation.descriptor.handler.name != PUBLICATION {
        return Ok(None);
    }
    let request = invocation
        .inputs
        .get("request")
        .ok_or("native publication has no request")?;
    serde_json::from_value(request.clone())
        .map(Some)
        .map_err(|e| e.to_string())
}

fn pull_request(store: &RunStore, run: &NeutralRun) -> Result<Option<TriggerIntent>, String> {
    let Some(receipt) = run.request.request_id.strip_prefix("trigger:") else {
        return Ok(None);
    };
    Ok(store.trigger_intent(receipt)?.filter(|intent| {
        intent.event.source == TriggerSource::Github && intent.event.kind == "pull_request"
    }))
}

/// The run belongs to the workflow and to the revision that the Owner chose.
fn selected(
    run: &NeutralRun,
    intent: &TriggerIntent,
    review: &ReviewLimit,
) -> Result<bool, String> {
    let project = &run.request.publication.project;
    Ok(intent.admission.run_id.as_deref() == Some(run.id.as_str())
        && intent.project == *project
        && intent.admission.binding_id == review.binding
        && binding(project, &review.binding)?.is_some_and(|binding| {
            binding.revision == review.revision
                && binding.draft.publication == run.request.publication
        }))
}

fn binding(project: &str, id: &str) -> Result<Option<NeutralTriggerBinding>, String> {
    Ok(WorkflowStore::open()?
        .stored_neutral_trigger_bindings(project)?
        .into_iter()
        .find(|binding| {
            binding.draft.id == id
                && binding.draft.source == TriggerSource::Github
                && binding.draft.kind == "pull_request"
        }))
}

/// The review workflow that this bot may start in a project, at its allowed revision.
/// `chosen` is the binding that the bot named, if any; it cannot name another one.
pub(super) fn review_binding(
    bot: &Bot,
    project: &str,
    chosen: Option<&str>,
) -> Result<NeutralTriggerBinding, String> {
    let review = bot
        .delivery_limits
        .get(project)
        .and_then(|limit| limit.review.as_ref())
        .filter(|review| chosen.is_none_or(|id| id == review.binding))
        .ok_or(refusal::BOT_REVIEW_DENIED)?;
    binding(project, &review.binding)?
        .filter(|binding| binding.revision == review.revision)
        .ok_or_else(|| refusal::DELIVERY_REVIEW_STALE.into())
}

/// Set what the Orchestrator may write to GitHub for a project whose delivery the
/// Owner already allows. An absent value keeps its setting; an empty binding
/// removes the review permission.
pub(crate) fn set(
    state: &Arc<AppState>,
    project: &str,
    publish: Option<bool>,
    review_binding: Option<&str>,
    review_revision: Option<i64>,
    caller: Option<&NativeCaller>,
) -> Result<NeutralReply, String> {
    if !matches!(caller, Some(NativeCaller::Owner)) {
        return Err(refusal::DELIVERY_LIMIT_OWNER.into());
    }
    let bot = crate::bots::list_at(&crate::db::path(crate::db::TUIC_DB), false)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|bot| bot.definition.bot_type == BotType::Orchestrator)
        .ok_or(refusal::DELIVERY_BOT_REQUIRED)?;
    if publish == Some(true)
        && super::neutral_api::published_delivery(state, project)?
            .as_ref()
            .and_then(super::delivery_merge::target)
            .is_some()
    {
        return Err(refusal::DELIVERY_PUBLISH_TARGET.into());
    }
    let review = match review_binding {
        None => None,
        Some("") => Some(None),
        Some(id) => {
            let binding = binding(project, id)?
                .ok_or_else(|| format!("{}{id}", refusal::PR_REVIEW_BINDING_NOT_FOUND))?;
            if review_revision != Some(binding.revision) {
                return Err(refusal::DELIVERY_REVIEW_STALE.into());
            }
            Some(Some(ReviewLimit {
                binding: binding.draft.id,
                revision: binding.revision,
            }))
        }
    };
    if publish == Some(true) {
        if !bot.delivery_limits.contains_key(project) {
            return Err(refusal::DELIVERY_PUBLISH_FIRST.into());
        }
        // The first time, this adds the steps in a new revision, which the Owner allows
        // like any other. Later the switch changes only the permission.
        super::neutral_api::install_publication(state, project)?;
    }
    crate::bots::set_publication_limit(&bot.id, project, publish, review)?;
    tracing::info!(source = "workflow", project, permission = %json!({"publish": publish, "review": review_binding}), "Bot publication permission changed");
    super::neutral_api::delivery_limit(state, project, None, None, None, None)
}
