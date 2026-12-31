//! Read-only delivery evidence from GitHub's exact-commit status rollup.
use super::{Request, completed, sha};
use crate::github::ci_checks::commit_check_candidates;
use crate::github_pr_api::PrApi;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};

const READ_DEADLINE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum Provider {
    GithubActions,
    Circleci,
}

#[derive(Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RequiredCheck {
    provider: Provider,
    name: String,
}

pub(super) fn required(value: &Value) -> Result<Vec<RequiredCheck>, String> {
    let count = value.as_array().map_or(0, Vec::len);
    if !(1..=100).contains(&count) {
        return Err("CI gate requires between 1 and 100 checks".into());
    }
    let checks: Vec<RequiredCheck> = serde_json::from_value(value.clone())
        .map_err(|_| "Required checks must each name a provider and exact check name")?;
    if checks.iter().any(|check| {
        check.name.trim().is_empty()
            || check.name.len() > 256
            || check.name.chars().any(char::is_control)
    }) || checks.iter().collect::<BTreeSet<_>>().len() != checks.len()
    {
        return Err("CI gate check names must be valid and provider/name pairs unique".into());
    }
    Ok(checks)
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Success,
    Queued,
    Running,
    Failed,
    Unknown,
    Missing,
    Ambiguous,
}

struct Candidate<'a> {
    provider: Option<Provider>,
    name: &'a str,
    status: Status,
    link: Option<String>,
}

fn candidate<'a>(node: &'a Value, owner: &str, repo: &str) -> Option<Candidate<'a>> {
    let (name, url, status) = match node["__typename"].as_str()? {
        "CheckRun" => (
            node["name"].as_str()?,
            node["detailsUrl"].as_str(),
            match (node["status"].as_str(), node["conclusion"].as_str()) {
                (Some("COMPLETED"), Some("SUCCESS")) => Status::Success,
                (
                    Some("COMPLETED"),
                    Some(
                        "FAILURE" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED"
                        | "STARTUP_FAILURE",
                    ),
                ) => Status::Failed,
                (Some("QUEUED" | "PENDING" | "REQUESTED" | "WAITING"), _) => Status::Queued,
                (Some("IN_PROGRESS"), _) => Status::Running,
                _ => Status::Unknown,
            },
        ),
        "StatusContext" => (
            node["context"].as_str()?,
            node["targetUrl"].as_str(),
            match node["state"].as_str() {
                Some("SUCCESS") => Status::Success,
                Some("PENDING" | "EXPECTED") => Status::Queued,
                Some("FAILURE" | "ERROR") => Status::Failed,
                _ => Status::Unknown,
            },
        ),
        _ => return None,
    };
    let identity = url.and_then(|link| {
        let mut parsed = url::Url::parse(link).ok()?;
        if parsed.scheme() != "https"
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.port().is_some()
        {
            return None;
        }
        let mut path = parsed.path_segments()?;
        let provider = match parsed.host_str()? {
            "github.com"
                if node["__typename"] == "CheckRun"
                    && node.pointer("/checkSuite/app/slug").and_then(Value::as_str)
                        == Some("github-actions")
                    && path.next()?.eq_ignore_ascii_case(owner)
                    && path.next()?.eq_ignore_ascii_case(repo)
                    && path.next()? == "actions"
                    && path.next()? == "runs"
                    && path.next()?.parse::<u64>().is_ok() =>
            {
                Some(Provider::GithubActions)
            }
            "circleci.com" | "app.circleci.com" => {
                let job = crate::circleci::parse_check_url(link)?;
                (job.vcs == "gh"
                    && job.org.eq_ignore_ascii_case(owner)
                    && job.repo.eq_ignore_ascii_case(repo))
                .then_some(Provider::Circleci)
            }
            _ => None,
        }?;
        parsed.set_query(None);
        parsed.set_fragment(None);
        Some((provider, parsed.to_string()))
    });
    let (provider, link) = identity.unzip();
    Some(Candidate {
        provider,
        name,
        status,
        link,
    })
}

#[derive(Serialize)]
struct CheckEvidence<'a> {
    #[serde(flatten)]
    required: &'a RequiredCheck,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<&'a str>,
}

fn evidence(
    r: &Request<'_>,
    required: &[RequiredCheck],
    outcome: &str,
    observed_head: Option<&str>,
    checks: &[CheckEvidence<'_>],
) -> super::EffectObservation {
    completed(
        outcome,
        [(
            "evidence".into(),
            json!({
                "source": "github_commit_rollup",
                "repository": r.repository,
                "number": r.number,
                "head": r.head,
                "observed_head": observed_head,
                "required_checks": required,
                "checks": checks,
            }),
        )]
        .into(),
    )
}

pub(super) fn unavailable(
    r: &Request<'_>,
    value: &Value,
) -> Result<super::EffectObservation, String> {
    Ok(evidence(r, &required(value)?, "unavailable", None, &[]))
}

pub(super) async fn read_head(api: &impl PrApi, number: u64) -> Result<(bool, String), String> {
    let pr = api.read_current(&format!("pulls/{number}")).await?;
    let head = pr["head"]["sha"]
        .as_str()
        .filter(|value| sha(value))
        .ok_or("GitHub PR response is missing its full head SHA")?;
    match pr["state"].as_str() {
        Some("open") => Ok((true, head.into())),
        Some("closed") => Ok((false, head.into())),
        _ => Err("GitHub PR response is missing its state".into()),
    }
}

pub(super) async fn execute(
    api: &impl PrApi,
    r: &Request<'_>,
    value: &Value,
    outcomes: &std::collections::BTreeSet<String>,
) -> Result<super::EffectObservation, String> {
    let required = required(value)?;
    let (owner, repo) = r
        .repository
        .split_once('/')
        .ok_or("GitHub repository requires owner/name")?;
    let observation = tokio::time::timeout(READ_DEADLINE, async {
        let (open, head) = read_head(api, r.number).await?;
        if !open || head != r.head {
            return Ok(evidence(r, &required, "stale", Some(&head), &[]));
        }
        // object(oid: ...) supplies the scope for every context on every page.
        let nodes = commit_check_candidates(api, owner, repo, r.head).await?;
        let (open, head) = read_head(api, r.number).await?;
        if !open || head != r.head {
            return Ok(evidence(r, &required, "stale", Some(&head), &[]));
        }
        let candidates: Vec<_> = nodes
            .iter()
            .filter_map(|node| candidate(node, owner, repo))
            .collect();
        let checks: Vec<_> = required
            .iter()
            .map(|req| {
                let mut matches = candidates.iter().filter(|c| {
                    c.name == req.name && c.provider.is_none_or(|provider| provider == req.provider)
                });
                let (status, link) = match (matches.next(), matches.next()) {
                    (None, _) => (Status::Missing, None),
                    (Some(_), Some(_)) => (Status::Ambiguous, None),
                    (Some(c), None) if c.provider.is_some() => (c.status, c.link.as_deref()),
                    _ => (Status::Unknown, None),
                };
                CheckEvidence {
                    required: req,
                    status,
                    link,
                }
            })
            .collect();
        // Be conservative about duplicates: a queued rerun can lack a timestamp,
        // and a bare name cannot resolve same-named jobs in different workflows.
        let outcome = if checks
            .iter()
            .all(|check| matches!(check.status, Status::Success))
        {
            "passed"
        } else if !outcomes.contains("pending") {
            // The released legacy contract has no pending/failed branches.
            "blocked"
        } else if checks
            .iter()
            .any(|check| matches!(check.status, Status::Failed))
        {
            "failed"
        } else if checks.iter().all(|check| {
            matches!(
                check.status,
                Status::Success | Status::Queued | Status::Running | Status::Missing
            )
        }) {
            "pending"
        } else {
            "blocked"
        };
        Ok::<_, String>(evidence(r, &required, outcome, Some(&head), &checks))
    })
    .await;
    Ok(match observation {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => evidence(r, &required, "unavailable", None, &[]),
        Err(_) => evidence(r, &required, "timeout", None, &[]),
    })
}
