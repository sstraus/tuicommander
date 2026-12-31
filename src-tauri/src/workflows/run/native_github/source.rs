//! Source generations come from retained trigger admission, never workflow labels.
use super::{GitHubAction, GitHubRequest};
use crate::workflows::run::{RunStore, neutral_trigger_store::TriggerIntent};
use crate::workflows::{github_trigger::GithubResource, trigger::TriggerSource};
use rusqlite::OptionalExtension;

pub(super) fn current(
    store: &RunStore,
    run: &str,
    request: &GitHubRequest,
) -> Result<Option<TriggerIntent>, String> {
    let request_id: String = store
        .trigger_connection()?
        .query_row(
            "SELECT request_id FROM neutral_workflow_runs WHERE id=?1",
            [run],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    let Some(receipt) = request_id.strip_prefix("trigger:") else {
        return Ok(None);
    };
    let intent = store
        .trigger_intent(receipt)?
        .ok_or("publication source intent missing")?;
    if intent.event.source == TriggerSource::Github && intent.event.kind == "issue" {
        return issue_source(store, run, request, intent).map(Some);
    }
    let number = match &request.action {
        GitHubAction::Review { number, .. }
        | GitHubAction::MarkReady { number }
        | GitHubAction::MergePr { number } => *number,
        GitHubAction::PushBranch { pr: Some(pr), .. } => pr.number,
        _ => return Ok(None),
    };
    if intent.event.source != TriggerSource::Github
        || intent.event.kind != "pull_request"
        || intent.event.resource
            != format!(
                "github:{}/pull_request/{number}",
                request.repository.to_ascii_lowercase()
            )
    {
        return Err("publication differs from retained PR source".into());
    }
    let expected = match &request.action {
        GitHubAction::PushBranch { pr: Some(pr), .. } => &pr.head,
        _ => &request.commit,
    };
    if intent.event.values.get("head") != Some(&serde_json::json!(expected))
        && (matches!(request.action, GitHubAction::PushBranch { .. })
            || !owns_pushed_artifact(store, run, request, &intent, number)?)
    {
        return Err("publication head differs from source and owned stopped push".into());
    }
    if let GitHubAction::Review { base, .. } = &request.action
        && intent.event.values.get("base") != Some(&serde_json::json!(base))
    {
        return Err("publication base differs from retained PR source".into());
    }
    let current = store.retained_github_events(
        &request.repository.to_ascii_lowercase(),
        GithubResource::PullRequest,
        false,
    )?;
    // A manual start has no polled generation. Every action above compares the live
    // head and base of the pull request with this intent before it writes.
    let mut current_owned = intent.event.event == "manual";
    for event in &current {
        if event.resource == intent.event.resource
            && (event.generation == intent.event.generation
                || (event.values.get("head") == Some(&serde_json::json!(request.commit))
                    && store.trigger_suppressed(
                        &intent.project,
                        &intent.admission.binding_id,
                        event,
                    )?))
        {
            current_owned = true;
        }
    }
    if !current_owned {
        return Err("publication source generation is superseded or unavailable".into());
    }
    // The resource row fences this run against replacement admission as well.
    let active: Option<String> = store.trigger_connection()?.query_row(
        "SELECT active_run FROM neutral_trigger_resources WHERE project=?1 AND binding_id=?2 AND resource=?3",
        rusqlite::params![intent.project, intent.admission.binding_id, intent.event.resource], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?.flatten();
    if active.as_deref() != Some(run) {
        return Err("publication no longer owns the source resource".into());
    }
    Ok(Some(intent))
}

/// The admission that started this run, if one did.
fn admitted(store: &RunStore, run: &str) -> Result<Option<TriggerIntent>, String> {
    let request = store.neutral_run(run)?.request;
    match request.request_id.strip_prefix("trigger:") {
        Some(receipt) => store.trigger_intent(receipt),
        None => Ok(None),
    }
}

/// Whether a pull request admission started this run.
pub(super) fn is_pull_request_run(store: &RunStore, run: &str) -> Result<bool, String> {
    Ok(admitted(store, run)?.is_some_and(|intent| {
        intent.event.source == TriggerSource::Github && intent.event.kind == "pull_request"
    }))
}

/// Whether an agent or a bot started this run, or a person started it by hand. Such a
/// run keeps every published commit and merges only a head that it reviewed itself.
/// The polled runs of an enabled binding keep their rules.
pub(super) fn is_strict(store: &RunStore, run: &str) -> Result<bool, String> {
    Ok(
        admitted(store, run)?.is_some_and(|intent| intent.event.event == "manual")
            || store.neutral_run(run)?.initiating_session.is_some(),
    )
}

/// A strict pull request run merges only a head that it reviewed itself and did not
/// reject. The approval on GitHub is a separate requirement, see `approval`.
pub(super) fn require_reviewed(
    store: &RunStore,
    run: &str,
    request: &GitHubRequest,
    source: Option<&TriggerIntent>,
    number: u64,
) -> Result<(), String> {
    if source.is_none_or(|source| source.event.kind != "pull_request") {
        return Ok(());
    }
    let snapshot = store.neutral_execution(run)?;
    let mut reviewed = false;
    for effect in snapshot.effects.values() {
        match accepted(effect, request, number) {
            Some(true) => reviewed = true,
            Some(false) => return Err("PR merge refused: this run rejected the head".into()),
            None => {}
        }
    }
    if !reviewed {
        return Err("PR merge requires a review of this exact head by the same run".into());
    }
    Ok(())
}

/// Whether this run asks for changes at `head`: in a review, published or not, or in
/// a model answer with `passed: false` that the run did not get to publish. The same
/// head then gets no second review, which could pass by chance.
pub(in crate::workflows::run) fn rejected(
    store: &RunStore,
    run: &str,
    head: &str,
) -> Result<bool, String> {
    use crate::workflows::run::{
        neutral_effects::{EffectObservation, EffectOutcome},
        neutral_execution::NeutralResult,
    };
    Ok(store
        .neutral_execution(run)?
        .effects
        .values()
        .any(|effect| {
            let inputs = &effect.invocation.inputs;
            let text = |name: &str| inputs.get(name).and_then(serde_json::Value::as_str);
            let request = inputs.get("request");
            if let Some(EffectObservation {
                outcome:
                    EffectOutcome::Completed {
                        result: NeutralResult::Completed { outputs, .. },
                    },
                ..
            }) = &effect.observation
                && outputs
                    .get("result")
                    .is_some_and(|result| result["passed"] == false)
            {
                return true;
            }
            match effect.invocation.descriptor.handler.name.as_str() {
                "installed.github.pull_request.review" => {
                    text("head") == Some(head) && text("event") == Some("REQUEST_CHANGES")
                }
                "native.publication.github" => request.is_some_and(|request| {
                    request["commit"] == head
                        && request["action"]["type"] == "review"
                        && request["action"]["verdict"] == "REQUEST_CHANGES"
                }),
                _ => false,
            }
        }))
}

/// The answer of one stopped review of this head; `None` for any other effect. A
/// published comment is no answer: a review with open defects can also be one.
fn accepted(
    effect: &super::super::neutral_effects::NeutralEffect,
    request: &GitHubRequest,
    number: u64,
) -> Option<bool> {
    use super::review::ReviewVerdict;
    use crate::workflows::review_verdict::CodeVerdict;
    use crate::workflows::run::{
        neutral_effects::{EffectObservation, EffectOutcome},
        neutral_execution::NeutralResult,
    };
    let Some(EffectObservation {
        stopped: true,
        outcome:
            EffectOutcome::Completed {
                result: NeutralResult::Completed { outcome, outputs },
            },
    }) = &effect.observation
    else {
        return None;
    };
    let inputs = &effect.invocation.inputs;
    match effect.invocation.descriptor.handler.name.as_str() {
        "installed.github.pull_request.review" => (outcome == "published"
            && inputs.get("number")?.as_u64() == Some(number)
            && inputs.get("head")?.as_str() == Some(request.commit.as_str())
            && inputs
                .get("repository")?
                .as_str()?
                .eq_ignore_ascii_case(&request.repository))
        .then(|| inputs.get("event")?.as_str())
        .flatten()
        .and_then(|event| match event {
            "APPROVE" => Some(true),
            "REQUEST_CHANGES" => Some(false),
            _ => None,
        }),
        "native.publication.github" => {
            let published: GitHubRequest =
                serde_json::from_value(inputs.get("request")?.clone()).ok()?;
            let GitHubAction::Review {
                number: reviewed,
                verdict,
                ..
            } = published.action
            else {
                return None;
            };
            if reviewed != number
                || published.commit != request.commit
                || published.repository != request.repository
            {
                return None;
            }
            match verdict {
                ReviewVerdict::Approve => Some(true),
                ReviewVerdict::RequestChanges => Some(false),
                ReviewVerdict::Comment => None,
            }
        }
        "native.review.change" | "native.review.bounded" => {
            let review = inputs.get("request")?;
            if outcome != "ok" || review["head"] != request.commit || review["tree"] != request.tree
            {
                return None;
            }
            let verdict: CodeVerdict =
                serde_json::from_value(outputs.get("receipt")?["verdict"].clone()).ok()?;
            Some(matches!(verdict, CodeVerdict::Pass))
        }
        _ => None,
    }
}

/// An issue admission is not blanket PR authority. Ready requires this run's
/// exact stopped draft-PR publication, including provider number and generation.
fn issue_source(
    store: &RunStore,
    run: &str,
    request: &GitHubRequest,
    intent: TriggerIntent,
) -> Result<TriggerIntent, String> {
    if !matches!(
        request.action,
        GitHubAction::PushBranch { .. }
            | GitHubAction::OpenPr { .. }
            | GitHubAction::MarkReady { .. }
            | GitHubAction::MergePr { .. }
    ) {
        return Err("issue admission does not authorize this publication action".into());
    }
    let number = intent
        .event
        .values
        .get("number")
        .and_then(serde_json::Value::as_i64)
        .ok_or("issue source number absent")?;
    if number <= 0
        || intent.event.resource
            != format!(
                "github:{}/issue/{number}",
                request.repository.to_ascii_lowercase()
            )
        || intent.admission.run_id.as_deref() != Some(run)
    {
        return Err("publication differs from retained issue source".into());
    }
    let current = store.retained_github_events(
        &request.repository.to_ascii_lowercase(),
        GithubResource::Issue,
        false,
    )?;
    if !current.iter().any(|event| {
        event.resource == intent.event.resource && event.generation == intent.event.generation
    }) {
        return Err("publication issue source generation is superseded or unavailable".into());
    }
    let active: Option<String> = store.trigger_connection()?.query_row(
        "SELECT active_run FROM neutral_trigger_resources WHERE project=?1 AND binding_id=?2 AND resource=?3",
        rusqlite::params![intent.project, intent.admission.binding_id, intent.event.resource], |r| r.get(0),
    ).optional().map_err(|e| e.to_string())?.flatten();
    if active.as_deref() != Some(run) {
        return Err("publication no longer owns the issue resource".into());
    }
    if matches!(
        request.action,
        GitHubAction::MarkReady { .. } | GitHubAction::MergePr { .. }
    ) {
        issue_draft(store, run, request, &intent.event.generation)?;
    }
    Ok(intent)
}

fn issue_draft(
    store: &RunStore,
    run: &str,
    request: &GitHubRequest,
    generation: &str,
) -> Result<GitHubRequest, String> {
    let number = match request.action {
        GitHubAction::MarkReady { number } | GitHubAction::MergePr { number } => number,
        _ => return Err("expected mark-ready or merge".into()),
    };
    use crate::workflows::run::{neutral_effects::EffectOutcome, neutral_execution::NeutralResult};
    let snapshot = store.neutral_execution(run)?;
    let mut matches = Vec::new();
    for effect in snapshot.effects.values() {
        let issue_wrapper = effect.invocation.descriptor.handler.name
            == super::super::native_issue_publication::HANDLER;
        if (!issue_wrapper
            && effect.invocation.descriptor.handler.name != "native.publication.github")
            || !effect.settled()
        {
            continue;
        }
        let original: GitHubRequest = serde_json::from_value(if issue_wrapper {
            effect.invocation.inputs["request"]["publication"].clone()
        } else {
            effect.invocation.inputs["request"].clone()
        })
        .map_err(|e| e.to_string())?;
        if !matches!(original.action, GitHubAction::OpenPr { .. })
            || original.account != request.account
            || original.repository != request.repository
            || original.commit != request.commit
            || original.tree != request.tree
        {
            continue;
        }
        let Some(super::super::neutral_effects::EffectObservation {
            outcome:
                EffectOutcome::Completed {
                    result: NeutralResult::Completed { outputs, .. },
                },
            stopped: true,
        }) = &effect.observation
        else {
            continue;
        };
        let value = outputs.get("receipt").ok_or("draft PR receipt absent")?;
        let receipt: super::GitHubReceipt = serde_json::from_value(if issue_wrapper {
            value["publication"].clone()
        } else {
            value.clone()
        })
        .map_err(|e| e.to_string())?;
        if receipt.account == request.account
            && receipt.repository == request.repository
            && receipt.commit == request.commit
            && receipt.number == Some(number)
            && receipt.source_generation.as_deref() == Some(generation)
            && serde_json::to_value(&receipt.action).map_err(|e| e.to_string())?
                == serde_json::to_value(&original.action).map_err(|e| e.to_string())?
        {
            matches.push(original);
        }
    }
    if matches.len() != 1 {
        return Err("issue mark-ready requires this run's exact stopped draft PR receipt".into());
    }
    Ok(matches.remove(0))
}

/// The live PR must still target the exact base selected by the owned creation.
pub(super) fn require_issue_ready_base(
    store: &RunStore,
    run: &str,
    request: &GitHubRequest,
    source: Option<&TriggerIntent>,
    observed: &serde_json::Value,
) -> Result<(), String> {
    let Some(source) = source.filter(|source| source.event.kind == "issue") else {
        return Ok(());
    };
    let original = issue_draft(store, run, request, &source.event.generation)?;
    let GitHubAction::OpenPr { base, .. } = original.action else {
        return Err("owned draft action missing".into());
    };
    if observed
        .pointer("/base/ref")
        .and_then(serde_json::Value::as_str)
        != Some(base.as_str())
    {
        return Err("issue PR base differs from exact draft publication".into());
    }
    Ok(())
}

/// A source run may advance to only the exact artifact of its own stopped push.
/// A claim alone is insufficient: uncertain/dispatched writes cannot authorize merge.
fn owns_pushed_artifact(
    store: &RunStore,
    run: &str,
    request: &GitHubRequest,
    intent: &TriggerIntent,
    number: u64,
) -> Result<bool, String> {
    use crate::workflows::run::{
        neutral_effects::{EffectObservation, EffectOutcome},
        neutral_execution::NeutralResult,
    };
    let snapshot = store.neutral_execution(run)?;
    for effect in snapshot.effects.values() {
        if effect.invocation.descriptor.handler.name != "native.publication.github"
            || !effect.settled()
        {
            continue;
        }
        let original: GitHubRequest =
            serde_json::from_value(effect.invocation.inputs["request"].clone())
                .map_err(|e| e.to_string())?;
        let GitHubAction::PushBranch { pr: Some(pr), .. } = &original.action else {
            continue;
        };
        if pr.number != number
            || intent.event.values.get("head") != Some(&serde_json::json!(pr.head))
            || original.account != request.account
            || original.repository != request.repository
            || original.commit != request.commit
            || original.tree != request.tree
        {
            continue;
        }
        let Some(EffectObservation {
            stopped: true,
            outcome:
                EffectOutcome::Completed {
                    result: NeutralResult::Completed { outputs, .. },
                },
        }) = &effect.observation
        else {
            continue;
        };
        let receipt: super::GitHubReceipt =
            serde_json::from_value(outputs.get("receipt").ok_or("push receipt absent")?.clone())
                .map_err(|e| e.to_string())?;
        if receipt.account == original.account
            && receipt.repository == original.repository
            && receipt.commit == original.commit
            && receipt.source_generation.as_deref() == Some(&intent.event.generation)
            && serde_json::to_value(&receipt.action).map_err(|e| e.to_string())?
                == serde_json::to_value(&original.action).map_err(|e| e.to_string())?
        {
            return Ok(true);
        }
    }
    Ok(false)
}
