//! Why GitHub does not merge one exact pull request head yet, and the two
//! writes that can repair it. The gate only reads; each write needs its own
//! Owner answer, because no standing grant names these handlers. Only a review
//! that the Owner allows a bot to run may do them alone: see `bot_permission`.
use super::super::RunStore;
use super::super::native_github::approval::{Head, review_is_enough};
use super::super::native_github::merge;
use super::{
    EffectObservation, GitHubAuthority, Operation, Request, checks, completed, failed, field,
    whole_change,
};
use crate::github::MERGE_HEAD_CHANGED;
use crate::github_pr_api::PrApi;
use crate::workflows::catalog::{FieldSchema, ValueType};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) const OUTCOMES: &[&str] = &[
    "ready", "pending", "failed", "behind", "held", "approval", "stale",
];
pub(super) const CANDIDATE_OUTCOMES: &[&str] = &["ok", "behind", "incomplete", "stale"];
pub(super) const WRITE_OUTCOMES: &[&str] = &["accepted", "stale", "declined"];

pub(super) fn outputs() -> BTreeMap<String, FieldSchema> {
    BTreeMap::from([
        ("reason".into(), field(ValueType::String, true)),
        ("run_id".into(), field(ValueType::Integer, false)),
        ("attempt".into(), field(ValueType::Integer, false)),
        ("url".into(), field(ValueType::String, false)),
    ])
}

pub(super) fn candidate_outputs() -> BTreeMap<String, FieldSchema> {
    let mut outputs: BTreeMap<_, _> = ["account", "repository", "tree", "branch"]
        .into_iter()
        .map(|name| (name.into(), field(ValueType::String, true)))
        .collect();
    outputs.insert("delivery_branch".into(), field(ValueType::Boolean, true));
    outputs
}

struct Verdict<'a> {
    outcome: &'static str,
    reason: &'static str,
    run: Option<&'a Value>,
}

fn verdict<'a>(outcome: &'static str, reason: &'static str, run: Option<&'a Value>) -> Verdict<'a> {
    Verdict {
        outcome,
        reason,
        run,
    }
}

fn run_failed(run: &Value) -> bool {
    matches!(
        run["conclusion"].as_str(),
        Some("failure" | "cancelled" | "timed_out" | "startup_failure")
    )
}

/// The newest run of each workflow and event. GitHub keeps manual dispatches
/// out of the status rollup, so they do not decide a merge.
fn current_runs(runs: &[Value]) -> Vec<&Value> {
    runs.iter()
        .filter(|run| run["event"] != "workflow_dispatch")
        .filter(|run| {
            !runs.iter().any(|other| {
                other["workflow_id"] == run["workflow_id"]
                    && other["event"] == run["event"]
                    && other["id"].as_u64() > run["id"].as_u64()
            })
        })
        .collect()
}

fn classify<'a>(policy: &Value, runs: &'a [Value], r: &Request<'_>) -> Verdict<'a> {
    let head = r.head;
    if policy["state"] != "OPEN" {
        return verdict("stale", "closed", None);
    }
    if policy["headRefOid"] != head {
        return verdict("stale", "head_moved", None);
    }
    // The strict merge decides "ready"; everything below only explains a refusal.
    if merge::mergeable(policy, head) {
        // The merge also refuses a head outside this repository; a person merges it.
        if !policy["headRepository"]["nameWithOwner"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(&r.repository))
        {
            return verdict("approval", "fork", None);
        }
        return verdict("ready", "ready", None);
    }
    if let Some("DIRTY") = policy["mergeStateStatus"].as_str() {
        return verdict("failed", "conflict", None);
    }
    let commit = &policy["commits"]["nodes"][0]["commit"];
    let rollup = (commit["oid"] == head)
        .then(|| commit["statusCheckRollup"]["state"].as_str())
        .flatten();
    let green = rollup == Some("SUCCESS");
    let runs = current_runs(runs);
    let find = |test: &dyn Fn(&Value) -> bool| runs.iter().copied().find(|run| test(run));
    let active = find(&|run| {
        run["status"] != "completed"
            && run["status"] != "waiting"
            && run["conclusion"] != "action_required"
    });
    if policy["mergeStateStatus"] == "BEHIND" {
        // Only active CI delays the branch update; failed or held runs keep
        // the existing branch-update path.
        if let Some(run) = active {
            return verdict("pending", "run_active", Some(run));
        }
        return verdict("behind", "behind_base", None);
    }
    if !green && let Some(run) = find(&run_failed) {
        return verdict("failed", "run_failed", Some(run));
    }
    // A held run is "completed" with no jobs, so no check ever reports it.
    if let Some(run) =
        find(&|run| run["conclusion"] == "action_required" || run["status"] == "waiting")
    {
        return verdict("held", "run_held", Some(run));
    }
    if let Some(run) = active {
        return verdict("pending", "run_active", Some(run));
    }
    if matches!(rollup, Some("FAILURE" | "ERROR")) {
        return verdict("failed", "checks", None);
    }
    if !green {
        return verdict("pending", "checks", None);
    }
    if policy["isDraft"] != false {
        return verdict("failed", "draft", None);
    }
    if policy["reviewDecision"] != "APPROVED" || policy["mergeStateStatus"] == "CLEAN" {
        return verdict("approval", "review", None);
    }
    verdict("pending", "policy", None)
}

fn observation(outcome: &str, reason: &str, run: Option<&Value>) -> EffectObservation {
    let mut outputs = BTreeMap::from([("reason".into(), json!(reason))]);
    if let Some(run) = run {
        outputs.insert("run_id".into(), run["id"].clone());
        outputs.insert("attempt".into(), run["run_attempt"].clone());
        if run["html_url"].is_string() {
            outputs.insert("url".into(), run["html_url"].clone());
        }
    }
    completed(outcome, outputs)
}

async fn head_runs(api: &impl PrApi, head: &str) -> Result<Vec<Value>, String> {
    let mut listed = api
        .read_current(&format!("actions/runs?head_sha={head}&per_page=100"))
        .await?;
    match listed["workflow_runs"].take() {
        Value::Array(runs) => Ok(runs),
        _ => Err("GitHub run list is missing its runs".into()),
    }
}

async fn policy(api: &impl PrApi, r: &Request<'_>) -> Result<Value, String> {
    let (owner, name) = r
        .repository
        .split_once('/')
        .ok_or("GitHub repository requires owner/name")?;
    let response = api
        .graphql(
            merge::POLICY,
            json!({"owner": owner, "name": name, "number": r.number}),
        )
        .await?;
    response
        .pointer("/data/repository/pullRequest")
        .filter(|policy| policy.is_object())
        .cloned()
        .ok_or_else(|| "GitHub merge policy response is missing the pull request".into())
}

async fn read(api: &impl PrApi, r: &Request<'_>) -> Result<EffectObservation, String> {
    let policy = policy(api, r).await?;
    let runs = head_runs(api, r.head).await?;
    let found = classify(&policy, &runs, r);
    Ok(observation(found.outcome, found.reason, found.run))
}

/// The approval that the gate waits for can be one that this merge does not need. A
/// failed read keeps the answer: the bounded wait reads again.
pub(super) async fn without_approval(
    api: &impl PrApi,
    r: &Request<'_>,
    store: &RunStore,
    run: &str,
    found: EffectObservation,
) -> EffectObservation {
    if found != observation("approval", "review", None) {
        return found;
    }
    let head = Head {
        account: api.account_id(),
        repository: &r.repository,
        number: r.number,
        commit: r.head,
    };
    let enough = async {
        let policy = policy(api, r).await?;
        review_is_enough(api, store, run, &head, &policy).await
    };
    match enough.await {
        Ok(true) => observation("ready", "ready", None),
        _ => found,
    }
}

/// A failed read is not evidence: the caller's bounded wait reads again.
pub(super) async fn execute(api: &impl PrApi, r: &Request<'_>) -> EffectObservation {
    read(api, r)
        .await
        .unwrap_or_else(|error| observation("pending", &format!("unavailable: {error}"), None))
}

/// What the strict merge of this head needs. GitHub answers CLEAN also for a head
/// without the tip of its base, which that merge refuses: such a branch is `behind`.
/// A change that the review could not read as a whole is `incomplete`.
pub(super) async fn candidate(
    api: &impl PrApi,
    repository: &str,
    r: &Request<'_>,
) -> Result<EffectObservation, String> {
    let pr = api.read_current(&format!("pulls/{}", r.number)).await?;
    let name = |pointer: &str| {
        pr.pointer(pointer)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("the pull request has no {pointer}"))
    };
    let branch = name("/head/ref")?;
    let commit = api.read_current(&format!("git/commits/{}", r.head)).await?;
    let tree = commit["tree"]["sha"]
        .as_str()
        .ok_or("the commit has no tree")?;
    let compare = api
        .read_current(&format!("compare/{}...{}", r.base, r.head))
        .await?;
    let outcome = if pr["state"] != "open" || pr["head"]["sha"] != r.head {
        "stale"
    } else if !whole_change(&pr, r, &compare) {
        "incomplete"
    } else if !merge::contains_base(api, name("/base/ref")?, r.head).await? {
        "behind"
    } else if pr["base"]["sha"] != r.base {
        "stale"
    } else {
        "ok"
    };
    Ok(completed(
        outcome,
        BTreeMap::from([
            ("account".into(), json!(api.account_id())),
            ("repository".into(), json!(repository)),
            ("tree".into(), json!(tree)),
            ("branch".into(), json!(branch)),
            (
                "delivery_branch".into(),
                json!(branch.starts_with(super::super::delivery_checkout::BRANCH_PREFIX)),
            ),
        ]),
    ))
}

/// The run and the attempt that the Owner is asked about.
pub(super) fn run_target(inputs: &BTreeMap<String, Value>) -> Result<(u64, u64), String> {
    let positive = |name: &str| {
        inputs
            .get(name)
            .and_then(Value::as_u64)
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("GitHub {name} requires a positive integer"))
    };
    Ok((positive("run_id")?, positive("attempt")?))
}

pub(super) fn question(
    op: Operation,
    r: &Request<'_>,
    inputs: &BTreeMap<String, Value>,
) -> Result<Option<String>, String> {
    let pr = format!("{}#{} at {}", r.repository, r.number, r.head);
    Ok(match op {
        Operation::RerunFailed => {
            let (run, attempt) = run_target(inputs)?;
            Some(format!(
                "Rerun the failed jobs of run {run} (attempt {attempt}) for {pr}?"
            ))
        }
        Operation::UpdateBranch => Some(format!("Update the branch of {pr} from its base?")),
        _ => None,
    })
}

fn accepted() -> EffectObservation {
    completed("accepted", BTreeMap::new())
}

/// Whether GitHub proves that no run of this head was rerun before. A person can
/// rerun again; a review without an answer cannot, also not in a second run.
async fn first_rerun(api: &impl PrApi, head: &str) -> Result<bool, String> {
    let runs = head_runs(api, head).await?;
    Ok(runs.len() < 100 && runs.iter().all(|run| run["run_attempt"] == 1))
}

/// Whether the branch of the pull request is in the repository of the request.
async fn own_head(api: &impl PrApi, r: &Request<'_>) -> Result<bool, String> {
    let pr = api.read_current(&format!("pulls/{}", r.number)).await?;
    Ok(pr["head"]["repo"]["full_name"]
        .as_str()
        .is_some_and(|name| name.eq_ignore_ascii_case(&r.repository)))
}

/// One write. A 4xx refusal is definite; any other error stays uncertain.
/// `unattended` means that no answer of the Owner covers this exact write.
pub(super) async fn write(
    api: &impl PrApi,
    op: Operation,
    r: &Request<'_>,
    inputs: &BTreeMap<String, Value>,
    unattended: bool,
    authority: &GitHubAuthority,
) -> Result<EffectObservation, String> {
    match checks::read_head(api, r.number).await {
        Ok((true, head)) if head == r.head => {}
        Ok(_) => return Ok(completed("stale", BTreeMap::new())),
        Err(error) => return Ok(failed(format!("GitHub PR read failed: {error}"))),
    }
    let sent = if op == Operation::RerunFailed {
        let (id, attempt) = run_target(inputs)?;
        let run = match api.read_current(&format!("actions/runs/{id}")).await {
            Ok(run) => run,
            Err(error) => return Ok(failed(format!("GitHub run read failed: {error}"))),
        };
        if run["head_sha"] != r.head
            || run["run_attempt"] != attempt
            || run["status"] != "completed"
        {
            return Ok(completed("stale", BTreeMap::new()));
        }
        if !run_failed(&run) {
            return Ok(failed(format!("GitHub run {id} has no failed jobs")));
        }
        if unattended {
            match first_rerun(api, r.head).await {
                Ok(true) => {}
                Ok(false) => return Ok(completed("declined", BTreeMap::new())),
                Err(error) => return Ok(failed(format!("GitHub run list read failed: {error}"))),
            }
        }
        if let Err(error) = authority() {
            return Ok(failed(error));
        }
        crate::github_pr_actions::rerun_failed_jobs(api, id)
            .await
            .map(|_| ())
    } else {
        // GitHub writes the merge commit in the repository of the head, which can
        // be a fork that lets maintainers push. Only a person may choose that.
        if unattended {
            match own_head(api, r).await {
                Ok(true) => {}
                Ok(false) => return Ok(completed("declined", BTreeMap::new())),
                Err(error) => return Ok(failed(format!("GitHub PR read failed: {error}"))),
            }
        }
        if let Err(error) = authority() {
            return Ok(failed(error));
        }
        crate::github::update_pr_branch_with(api, r.number, r.head).await
    };
    match sent {
        Ok(()) => Ok(accepted()),
        Err(error) if error.starts_with(MERGE_HEAD_CHANGED) => {
            Ok(completed("stale", BTreeMap::new()))
        }
        Err(error) if crate::github::is_definite_refusal(&error) => {
            Ok(failed(format!("GitHub refused the write: {error}")))
        }
        Err(error) => Err(error),
    }
}

/// Read-only proof that a write with a lost reply took effect; never a second write.
pub(super) async fn reconcile(
    api: &impl PrApi,
    op: Operation,
    r: &Request<'_>,
    inputs: &BTreeMap<String, Value>,
) -> Result<EffectObservation, String> {
    if op == Operation::RerunFailed {
        let (id, attempt) = run_target(inputs)?;
        let run = api.read_current(&format!("actions/runs/{id}")).await?;
        if run["head_sha"] == r.head && run["run_attempt"].as_u64() > Some(attempt) {
            return Ok(accepted());
        }
        return Err("GitHub shows no newer attempt of this run; no write repeated".into());
    }
    let (_, head) = checks::read_head(api, r.number).await?;
    let commit = api.read_current(&format!("commits/{head}")).await?;
    let parents = commit["parents"].as_array().map_or(&[][..], Vec::as_slice);
    if parents.len() == 2 && parents[0]["sha"] == r.head {
        return Ok(accepted());
    }
    Err("GitHub shows no merge of the base into this head; no write repeated".into())
}

#[cfg(test)]
mod check_wait_tests {
    use super::*;

    #[test]
    fn pr_review_late_checks_behind_branch_does_not_hide_active_ci() {
        // Classifier boundary inputs, not a purported recorded GitHub response.
        // The real PR99 mergeStateStatus was not retained: BEHIND is an explicit
        // adversarial input, independent of the recorded PR99 chronology.
        let policy = json!({"state":"OPEN", "headRefOid":"a".repeat(40),
            "mergeStateStatus":"BEHIND"});
        let runs = vec![json!({"id":1,"workflow_id":1,"event":"push",
            "status":"in_progress","conclusion":null})];
        let request = Request {
            repository: "octo-org/example".into(),
            number: 1347,
            head: &"a".repeat(40),
            base: "",
        };
        let active = classify(&policy, &runs, &request);
        assert_eq!((active.outcome, active.reason), ("pending", "run_active"));
        let failed_runs = vec![json!({"id":1,"workflow_id":1,"event":"push",
            "status":"completed","conclusion":"failure"})];
        let failed = classify(&policy, &failed_runs, &request);
        assert_eq!((failed.outcome, failed.reason), ("behind", "behind_base"));
        let held_runs = vec![json!({"id":1,"workflow_id":1,"event":"push",
            "status":"waiting","conclusion":"action_required"})];
        let held = classify(&policy, &held_runs, &request);
        assert_eq!((held.outcome, held.reason), ("behind", "behind_base"));
        let settled = classify(&policy, &[], &request);
        assert_eq!((settled.outcome, settled.reason), ("behind", "behind_base"));
    }
}
