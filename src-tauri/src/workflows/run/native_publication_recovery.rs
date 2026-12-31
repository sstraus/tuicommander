//! Read-only recovery of exact publication intents; never repeat a write.
use super::{
    native_github::{GitHubAction, GitHubReceipt, GitHubRequest},
    native_host::NativeBinding,
    neutral_effects::{EffectKey, EffectObservation, EffectOutcome, NeutralEffect},
    neutral_execution::NeutralResult,
};
use crate::github_pr_api::{PrApi, RepoApi};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn marked(body: &str, key: &EffectKey) -> String {
    format!("{body}\n\n<!-- tuic-effect:{} -->", key.digest)
}

/// Absence is only known after the last page, and duplicate matches are never adopted.
async fn unique(
    api: &impl PrApi,
    endpoint: &str,
    matches: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    let mut found = None;
    for page in 1..=10 {
        let separator = if endpoint.contains('?') { '&' } else { '?' };
        let value = api
            .read_current(&format!("{endpoint}{separator}per_page=100&page={page}"))
            .await?;
        let items = value
            .as_array()
            .ok_or("publication recovery list is not an array")?;
        if items.len() > 100 {
            return Err("publication recovery page exceeds bound".into());
        }
        for item in items.iter().filter(|item| matches(item)) {
            if found.replace(item.clone()).is_some() {
                return Err("publication recovery has ambiguous exact-effect matches".into());
            }
        }
        if items.len() < 100 {
            return found.ok_or_else(|| "original publication not found; no write repeated".into());
        }
    }
    Err("publication recovery list is truncated; no write repeated".into())
}

pub(super) async fn comment(
    api: &impl PrApi,
    number: u64,
    body: &str,
    key: &EffectKey,
) -> Result<Value, String> {
    let body = marked(body, key);
    unique(api, &format!("issues/{number}/comments"), |item| {
        item["body"] == body && item["id"].as_u64().is_some_and(|id| id > 0)
    })
    .await
}

pub(super) async fn open_pr(
    api: &impl PrApi,
    r: &GitHubRequest,
    key: &EffectKey,
) -> Result<Value, String> {
    let GitHubAction::OpenPr {
        branch,
        base,
        title,
        body,
    } = &r.action
    else {
        return Err("not an open PR intent".into());
    };
    let body = marked(body, key);
    unique(api, "pulls?state=all", |item| {
        item["body"] == body
            && item["title"] == *title
            && item["head"]["ref"] == *branch
            && item["head"]["sha"] == r.commit
            && item["head"]["repo"]["full_name"]
                .as_str()
                .is_some_and(|repo| repo.eq_ignore_ascii_case(&r.repository))
            && item["base"]["ref"] == *base
            && item["base"]["repo"]["full_name"]
                .as_str()
                .is_some_and(|repo| repo.eq_ignore_ascii_case(&r.repository))
            && item["number"].as_u64().is_some_and(|id| id > 0)
    })
    .await
}

pub(super) fn pushed(output: &str, branch: &str, commit: &str) -> Result<(), String> {
    let expected = format!("{commit}\trefs/heads/{branch}");
    if output.trim_end() != expected {
        return Err("remote branch does not prove the expected commit".into());
    }
    Ok(())
}

fn url(pr: &Value) -> Result<String, String> {
    pr["html_url"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "GitHub PR URL missing".into())
}

/// An open PR at the same head that is not a draft has what this write wanted, also
/// when a person marked it ready after a write that never left.
async fn marked_ready(api: &impl PrApi, number: u64, r: &GitHubRequest) -> Result<String, String> {
    let pr = super::native_github::pr(api, number, r).await?;
    if pr["state"] != "open" || pr["draft"] != false {
        return Err("GitHub PR is not open and ready; no write repeated".into());
    }
    url(&pr)
}

/// A merge commit with the approved head as its second parent. A squash or a
/// rebase by another person is not this write, and neither is a merge into another
/// branch than the one of the source.
async fn merged(
    api: &impl PrApi,
    number: u64,
    r: &GitHubRequest,
    base_ref: Option<&str>,
) -> Result<String, String> {
    let pr = super::native_github::pr(api, number, r).await?;
    if base_ref.is_some_and(|base_ref| pr["base"]["ref"] != base_ref) {
        return Err("GitHub PR has another base branch; no write repeated".into());
    }
    let sha = pr["merge_commit_sha"]
        .as_str()
        .filter(|sha| pr["merged"] == true && !sha.is_empty())
        .ok_or("GitHub shows no merge of this PR; no write repeated")?;
    let commit = api.read_current(&format!("commits/{sha}")).await?;
    let parents = commit["parents"].as_array().map_or(&[][..], Vec::as_slice);
    if parents.len() != 2 || parents[1]["sha"] != r.commit {
        return Err("GitHub merge differs from the approved head; no write repeated".into());
    }
    url(&pr)
}

pub(super) fn owns(effect: &NeutralEffect) -> bool {
    let input = match effect.invocation.descriptor.handler.name.as_str() {
        "native.issue.effect" => return true,
        "native.publication.github" => effect.invocation.inputs.get("request"),
        "native.issue.publication" => effect
            .invocation
            .inputs
            .get("request")
            .and_then(|input| input.get("publication")),
        _ => return false,
    };
    input
        .and_then(|input| serde_json::from_value::<GitHubRequest>(input.clone()).ok())
        .is_some_and(|request| {
            matches!(
                request.action,
                GitHubAction::PushBranch { .. }
                    | GitHubAction::OpenPr { .. }
                    | GitHubAction::Comment { .. }
                    | GitHubAction::MarkReady { .. }
                    | GitHubAction::MergePr { .. }
            )
        })
}

pub(super) async fn reconcile(
    bound: &NativeBinding,
    effect: &NeutralEffect,
) -> Result<EffectObservation, String> {
    let input = effect
        .invocation
        .inputs
        .get("request")
        .ok_or("publication recovery request missing")?;
    let state = bound.context.current(None)?;
    let api = RepoApi::workflow(
        &state,
        &bound.context.workspace_path().to_string_lossy(),
        crate::provider_gateway::contracts::Origin::interactive(
            "workflow.native_publication_recovery.reconcile",
        ),
        &effect.key.fence.run,
    )
    .await?;
    let handler = effect.invocation.descriptor.handler.name.as_str();
    let receipt = if handler == "native.issue.effect" {
        let request: super::native_issue_effect::IssueEffectRequest =
            serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
        request.validate()?;
        if api.account.id != request.source.account
            || format!("{}/{}", api.owner, api.repo).to_ascii_lowercase()
                != request.source.repository
        {
            return Err("issue recovery account/repository differs".into());
        }
        serde_json::to_value(recover_issue_comment(bound, &effect.key, &request, &api).await?)
            .map_err(|e| e.to_string())?
    } else {
        let r: GitHubRequest = serde_json::from_value(if handler == "native.issue.publication" {
            input["publication"].clone()
        } else {
            input.clone()
        })
        .map_err(|e| e.to_string())?;
        super::native_github::validate(&r)?;
        if api.account.id != r.account
            || !format!("{}/{}", api.owner, api.repo).eq_ignore_ascii_case(&r.repository)
        {
            return Err("publication recovery account/repository differs".into());
        }
        let run = bound.store.neutral_run(&effect.key.fence.run)?;
        let source = match run.request.request_id.strip_prefix("trigger:") {
            Some(receipt) => bound.store.trigger_intent(receipt)?,
            None => None,
        };
        let (number, url) = match &r.action {
            GitHubAction::PushBranch { branch, .. } => {
                let remote = format!("https://{}/{}.git", api.account.host.as_str(), r.repository);
                let output = super::native_github_git::transfer(
                    bound.context.workspace_path(),
                    &remote,
                    &api.token,
                    super::native_github_git::Transfer::Inspect(branch),
                )?;
                pushed(&output, branch, &r.commit)?;
                (None, None)
            }
            GitHubAction::OpenPr { .. } => {
                let observed = open_pr(&api, &r, &effect.key).await?;
                (
                    observed["number"].as_u64(),
                    observed["html_url"].as_str().map(str::to_owned),
                )
            }
            GitHubAction::Comment { number, body } => {
                let observed = comment(&api, *number, body, &effect.key).await?;
                (
                    observed["id"].as_u64(),
                    observed["html_url"].as_str().map(str::to_owned),
                )
            }
            GitHubAction::MarkReady { number } => {
                (Some(*number), Some(marked_ready(&api, *number, &r).await?))
            }
            GitHubAction::MergePr { number } => {
                let base_ref = source
                    .as_ref()
                    .filter(|source| source.event.kind == "pull_request")
                    .and_then(|source| source.event.values.get("base_ref")?.as_str());
                (
                    Some(*number),
                    Some(merged(&api, *number, &r, base_ref).await?),
                )
            }
            _ => return Err("publication action has no read-only reconciler".into()),
        };
        let receipt = GitHubReceipt {
            account: r.account.clone(),
            repository: r.repository.clone(),
            commit: r.commit.clone(),
            action: r.action.clone(),
            number,
            url,
            source_generation: source.map(|source| source.event.generation),
        };
        if handler == "native.issue.publication" {
            json!({"source":input["source"],"effect":effect.key,"publication":receipt})
        } else {
            serde_json::to_value(receipt).map_err(|e| e.to_string())?
        }
    };
    Ok(EffectObservation {
        stopped: true,
        outcome: EffectOutcome::Completed {
            result: NeutralResult::Completed {
                outcome: if handler == "native.issue.publication" {
                    "published"
                } else {
                    "ok"
                }
                .into(),
                outputs: BTreeMap::from([("receipt".into(), receipt)]),
            },
        },
    })
}

pub(super) async fn recover_issue_comment(
    bound: &NativeBinding,
    key: &EffectKey,
    request: &super::native_issue_effect::IssueEffectRequest,
    api: &impl PrApi,
) -> Result<super::native_issue_effect::IssueEffectReceipt, String> {
    request.source.require(bound, key)?;
    let super::native_issue_policy::IssueWrite::Comment(body) =
        super::native_issue_policy::resolve(bound, key, request)?
    else {
        return Err("issue label recovery needs retained service evidence".into());
    };
    let provider = comment(
        api,
        u64::try_from(request.source.number).map_err(|_| "invalid issue number")?,
        &body,
        key,
    )
    .await?;
    Ok(super::native_issue_effect::IssueEffectReceipt {
        source: request.source.clone(),
        action: request.action.clone(),
        effect: key.clone(),
        provider,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::VecDeque, sync::Mutex};
    struct Api(Mutex<VecDeque<Value>>);
    impl PrApi for Api {
        fn graphql(&self, _: &str, _: Value) -> impl Future<Output = Result<Value, String>> {
            std::future::ready(Err("REST only".into()))
        }
        fn rest(
            &self,
            method: &str,
            _: &str,
            body: Value,
        ) -> impl Future<Output = Result<Value, String>> {
            assert_eq!(method, "GET", "recovery must never repeat POST");
            assert!(body.is_null());
            std::future::ready(Ok(self
                .0
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra read")))
        }
    }
    // Catches adopting the wrong head/repo/base or an ambiguous PR, trusting a
    // truncated list, and treating any remote ref as proof of the pushed commit.
    #[tokio::test]
    async fn publication_recovery_requires_unique_exact_identity_and_remote_commit() {
        let key = EffectKey {
            fence: super::super::neutral_execution::NeutralAttemptFence {
                run: "run".into(),
                execution: "root".into(),
                activation: 1,
                attempt: 1,
                scope: None,
            },
            digest: "e".repeat(64),
        };
        let request = GitHubRequest {
            account: "account".into(),
            repository: "octo-org/example".into(),
            commit: "a".repeat(40),
            tree: "b".repeat(40),
            source_intent: None,
            action: GitHubAction::OpenPr {
                branch: "candidate".into(),
                base: "main".into(),
                title: "Draft".into(),
                body: "Body".into(),
            },
        };
        let matching = json!({"number":7,"title":"Draft","body":format!("Body\n\n<!-- tuic-effect:{} -->", key.digest),
            "head":{"ref":"candidate","sha":"a".repeat(40),"repo":{"full_name":"octo-org/example"}},
            "base":{"ref":"main","repo":{"full_name":"octo-org/example"}}});
        let api = |rows: Vec<Value>| Api(Mutex::new(rows.into()));
        assert_eq!(
            open_pr(&api(vec![json!([matching.clone()])]), &request, &key)
                .await
                .unwrap()["number"],
            7
        );
        for (pointer, value) in [
            ("/head/sha", json!("c".repeat(40))),
            ("/head/repo/full_name", json!("other/repo")),
            ("/base/ref", json!("develop")),
            ("/base/repo/full_name", json!("other/repo")),
            ("/body", json!("Body\n\n<!-- tuic-effect:another -->")),
        ] {
            let mut other = matching.clone();
            *other.pointer_mut(pointer).unwrap() = value;
            assert!(
                open_pr(&api(vec![json!([other])]), &request, &key)
                    .await
                    .is_err(),
                "{pointer}"
            );
        }
        assert!(
            open_pr(
                &api(vec![json!([matching.clone(), matching.clone()])]),
                &request,
                &key
            )
            .await
            .unwrap_err()
            .contains("ambiguous")
        );
        let full = json!((0..100).map(|_| json!({})).collect::<Vec<_>>());
        assert!(
            open_pr(&api(vec![full; 10]), &request, &key)
                .await
                .unwrap_err()
                .contains("truncated")
        );
        assert!(
            pushed(
                &format!("{}\trefs/heads/candidate\n", request.commit),
                "candidate",
                &request.commit
            )
            .is_ok()
        );
        for output in [
            String::new(),
            format!("{}\trefs/heads/another\n", request.commit),
            format!("{}\trefs/heads/candidate\n", "c".repeat(40)),
        ] {
            assert!(pushed(&output, "candidate", &request.commit).is_err());
        }
    }
}
