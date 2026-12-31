//! Account-aware native publication, correlated by the existing exact effect ledger.
pub(super) mod approval;
mod artifact;
mod intent;
pub(super) mod merge;
pub(super) mod origin;
pub(super) mod push;
mod review;
pub(super) mod source;
#[cfg(test)]
mod source_tests;
use super::native_git::NativeFailure;
use super::native_github_git::{Transfer, transfer};
use super::native_host::NativeBinding;
use super::neutral_effects::EffectKey;
use crate::github_pr_api::{PrApi, RepoApi};
use crate::provider_gateway::contracts::Origin;
pub(super) use artifact::{receipt, receipts};
use review::ReviewVerdict;
pub(super) use review::{pr, verify_open_pr};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GitHubRequest {
    pub account: String,
    pub repository: String,
    pub commit: String,
    pub tree: String,
    pub action: GitHubAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_intent: Option<crate::workflows::PublicationAction>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum GitHubAction {
    PushBranch {
        branch: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pr: Option<push::PrHeadLease>,
    },
    OpenPr {
        branch: String,
        base: String,
        title: String,
        body: String,
    },
    Comment {
        number: u64,
        body: String,
    },
    MarkReady {
        number: u64,
    },
    MergePr {
        number: u64,
    },
    Review {
        base: String,
        review: EffectKey,
        number: u64,
        body: String,
        verdict: ReviewVerdict,
    },
    ClosePr {
        number: u64,
    },
    DeleteBranch {
        branch: String,
    },
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GitHubReceipt {
    pub account: String,
    pub repository: String,
    pub commit: String,
    pub action: GitHubAction,
    pub number: Option<u64>,
    pub url: Option<String>,
    pub source_generation: Option<String>,
}
fn segment(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        && value != "."
        && value != ".."
}
/// A branch name that a publication accepts.
pub(super) fn branch(value: &str) -> bool {
    !value.is_empty() && value.len() <= 200 && value.split('/').all(segment)
}
pub(super) fn validate(r: &GitHubRequest) -> Result<(), String> {
    if let Some(intent) = r.source_intent {
        intent::require(intent, &r.action)?;
    }
    let parts: Vec<_> = r.repository.split('/').collect();
    let hash =
        |s: &str| (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit());
    if !segment(&r.account)
        || parts.len() != 2
        || !parts.iter().all(|p| segment(p))
        || !hash(&r.commit)
        || !hash(&r.tree)
    {
        return Err("Invalid native GitHub account/repository/artifact".into());
    }
    let valid = match &r.action {
        GitHubAction::PushBranch { branch: b, pr } => {
            branch(b) && pr.as_ref().is_none_or(|pr| pr.number > 0 && hash(&pr.head))
        }
        GitHubAction::DeleteBranch { branch: b } => branch(b),
        GitHubAction::OpenPr {
            branch: b,
            base,
            title,
            body,
        } => {
            branch(b)
                && branch(base)
                && !title.trim().is_empty()
                && title.len() <= 256
                && body.len() <= 32_768
        }
        GitHubAction::Comment { number, body } | GitHubAction::Review { number, body, .. } => {
            *number > 0 && !body.trim().is_empty() && body.len() <= 32_768
        }
        GitHubAction::ClosePr { number }
        | GitHubAction::MarkReady { number }
        | GitHubAction::MergePr { number } => *number > 0,
    };
    if !valid {
        return Err("Invalid native GitHub action".into());
    }
    Ok(())
}
use review::branch_head;
pub(super) async fn publish(
    bound: &NativeBinding,
    key: &EffectKey,
    r: &GitHubRequest,
) -> Result<GitHubReceipt, NativeFailure> {
    publish_owned(bound, key, r, "native.publication.github", r).await
}

/// A write shed by gateway admission never left: a definite refusal. Every
/// other error may follow a sent request, so its outcome stays uncertain.
fn write_failure(error: crate::github::RestSendError) -> NativeFailure {
    match error {
        crate::github::RestSendError::Shed(message) => NativeFailure::Refused(message),
        crate::github::RestSendError::Other(message) => NativeFailure::Uncertain(message),
    }
}

/// An operator-approved write: never shed by gateway admission.
pub(super) const PUBLISH_ORIGIN: Origin =
    Origin::interactive("workflow.native_github.publish_owned");

pub(super) async fn publish_owned<T: Serialize + serde::de::DeserializeOwned + Sync>(
    bound: &NativeBinding,
    key: &EffectKey,
    r: &GitHubRequest,
    handler: &str,
    original: &T,
) -> Result<GitHubReceipt, NativeFailure> {
    validate(r)?;
    let context = &bound.context;
    if matches!(r.action, GitHubAction::MergePr { .. }) {
        let snapshot = bound.store.neutral_execution(&key.fence.run)?;
        merge::require_opt_in(bound, &snapshot.effect(key)?.invocation)?;
    }
    let state = context.authorize(&bound.store, key, handler, original, None)?;
    let artifact = artifact::Artifact::read(bound, key, r)?;
    let path = context.workspace_path();
    let origin = if matches!(r.action, GitHubAction::MergePr { .. }) {
        PUBLISH_ORIGIN.current()
    } else {
        PUBLISH_ORIGIN
    };
    let api = RepoApi::workflow(&state, &path.to_string_lossy(), origin, &key.fence.run).await?;
    if api.account.id != r.account || format!("{}/{}", api.owner, api.repo) != r.repository {
        return Err(NativeFailure::Refused(
            "GitHub destination/account differs from approved request".into(),
        ));
    }
    let source = source::current(&bound.store, &key.fence.run, r)?;
    artifact.require_remote(&api, bound, key, r).await?;
    let remote = format!("https://{}/{}.git", api.account.host.as_str(), r.repository);
    // Asked again right before a write: a withdrawn permission stops it.
    let permit = || {
        context
            .authorize(&bound.store, key, handler, original, None)
            .map(|_| ())
    };
    let mut number = None;
    let mut url = None;
    match &r.action {
        GitHubAction::PushBranch { branch, pr } => {
            push::publish(bound, key, r, &api, &remote, branch, pr.as_ref(), &permit).await?;
        }
        GitHubAction::OpenPr {
            branch,
            base,
            title,
            body,
        } => {
            if branch_head(&api, branch).await? != r.commit {
                return Err(NativeFailure::Refused(
                    "GitHub branch differs from approved artifact".into(),
                ));
            }
            let body = super::native_publication_recovery::marked(body, key);
            permit()?;
            let created = crate::github::create_pr_with(&api, title, &body, base, branch, true)
                .await
                .map_err(NativeFailure::Uncertain)?;
            let id = u64::try_from(created.number)
                .map_err(|_| NativeFailure::Uncertain("GitHub PR number invalid".into()))?;
            let observed = pr(&api, id, r).await.map_err(NativeFailure::Uncertain)?;
            verify_open_pr(&observed, base, title, &body)?;
            number = Some(id);
            url = Some(created.url);
        }
        GitHubAction::Comment { number: id, body } => {
            let body = super::native_publication_recovery::marked(body, key);
            pr(&api, *id, r).await?;
            permit()?;
            let created = api
                .write_preserving_admission(
                    "POST",
                    &format!("issues/{id}/comments"),
                    json!({"body":body}),
                )
                .await
                .map_err(write_failure)?;
            let comment = created["id"]
                .as_u64()
                .ok_or_else(|| NativeFailure::Uncertain("GitHub comment id missing".into()))?;
            let observed = api
                .rest("GET", &format!("issues/comments/{comment}"), Value::Null)
                .await
                .map_err(NativeFailure::Uncertain)?;
            if observed["body"] != body {
                return Err(NativeFailure::Uncertain(
                    "GitHub comment read-back differs".into(),
                ));
            }
            number = Some(comment);
            url = observed["html_url"].as_str().map(str::to_owned);
        }
        GitHubAction::Review {
            number: id,
            body,
            verdict,
            base,
            review: evidence,
        } => {
            permit()?;
            let observed =
                review::publish_approved(&api, bound, key, r, *id, body, *verdict, base, evidence)
                    .await?;
            number = observed["id"].as_u64();
            url = observed["html_url"].as_str().map(str::to_owned);
        }
        GitHubAction::MarkReady { number: id } => {
            let observed = pr(&api, *id, r).await?;
            review::source_base(source.as_ref(), &observed)?;
            source::require_issue_ready_base(
                &bound.store,
                &key.fence.run,
                r,
                source.as_ref(),
                &observed,
            )?;
            permit()?;
            review::mark_ready(&api, *id, &r.commit, &observed).await?;
            number = Some(*id);
            url = observed["html_url"].as_str().map(str::to_owned);
        }
        GitHubAction::MergePr { number: id } => {
            let observed =
                merge::publish(bound, key, r, &api, *id, source.as_ref(), artifact).await?;
            number = Some(*id);
            url = observed["html_url"].as_str().map(str::to_owned);
        }
        GitHubAction::ClosePr { number: id } => {
            pr(&api, *id, r).await?;
            permit()?;
            api.write_preserving_admission(
                "PATCH",
                &format!("pulls/{id}"),
                json!({"state":"closed"}),
            )
            .await
            .map_err(write_failure)?;
            let observed = pr(&api, *id, r).await.map_err(NativeFailure::Uncertain)?;
            if observed["state"] != "closed" {
                return Err(NativeFailure::Uncertain(
                    "GitHub PR close not observed".into(),
                ));
            }
            number = Some(*id);
            url = observed["html_url"].as_str().map(str::to_owned);
        }
        GitHubAction::DeleteBranch { branch } => {
            if branch_head(&api, branch).await? != r.commit {
                return Err(NativeFailure::Refused("GitHub delete head differs".into()));
            }
            let token = api.write_token().await?;
            permit()?;
            transfer(
                path,
                &remote,
                &token,
                Transfer::Delete {
                    branch,
                    commit: &r.commit,
                },
            )
            .map_err(NativeFailure::Uncertain)?;
            // ls-remote distinguishes an absent ref from an API/network failure.
            let output =
                super::native_github_git::absent(path, &remote, &api.write_token().await?, branch)
                    .map_err(NativeFailure::Uncertain)?;
            if !output {
                return Err(NativeFailure::Uncertain(
                    "GitHub deleted branch still exists".into(),
                ));
            }
        }
    }
    context
        .settle_authorized(&bound.store, key, handler, original)
        .map_err(NativeFailure::Uncertain)?;
    artifact
        .require_current(bound, key, r)
        .map_err(NativeFailure::Uncertain)?;
    source::current(&bound.store, &key.fence.run, r).map_err(NativeFailure::Uncertain)?;
    Ok(GitHubReceipt {
        source_generation: source.map(|intent| intent.event.generation),
        account: r.account.clone(),
        repository: r.repository.clone(),
        commit: r.commit.clone(),
        action: r.action.clone(),
        number,
        url,
    })
}
