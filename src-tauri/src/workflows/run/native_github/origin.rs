//! Whether TUIC made every commit of a pull request: from the head back to the step of
//! the delivery that opened it, each change has a record in the ledger. A name or a text
//! on GitHub proves nothing, and a missing record means that another person pushed.
use super::{GitHubAction, approval::Head, artifact};
use crate::github_pr_api::PrApi;
use crate::workflows::run::{
    RunStore, bot_permission,
    delivery_checkout::OWNER,
    neutral_effects::{EffectObservation, EffectOutcome, NeutralEffect},
    neutral_execution::NeutralResult,
};
use serde_json::{Value, json};

/// More changes than this in one pull request are not followed.
const MAX_CHANGES: usize = 50;

enum Push {
    Opened,
    /// A reviewed correction on top of this head.
    After(String),
}

pub(super) async fn is_own(
    api: &impl PrApi,
    store: &RunStore,
    project: &str,
    head: &Head<'_>,
    policy: &Value,
) -> Result<bool, String> {
    let (Some(branch), Some(base)) = (
        policy["headRefName"].as_str(),
        policy["baseRefName"].as_str(),
    ) else {
        return Ok(false);
    };
    let mut commit = head.commit.to_owned();
    for _ in 0..MAX_CHANGES {
        commit = match pushed(store, project, head, branch, &commit)? {
            Some(Push::Opened) => return Ok(true),
            Some(Push::After(previous)) => previous,
            None => match updated_from(api, base, &commit).await {
                Some(previous) if updated(store, project, head, &previous)? => previous,
                _ => return Ok(false),
            },
        };
    }
    Ok(false)
}

/// What a delivery did with this commit. The text search only finds the runs to read.
fn pushed(
    store: &RunStore,
    project: &str,
    head: &Head<'_>,
    branch: &str,
    commit: &str,
) -> Result<Option<Push>, String> {
    let runs = runs(
        store,
        "SELECT r.id FROM native_worker_allocations a JOIN neutral_workflow_runs r ON r.id=a.run
         WHERE r.project=?1 AND a.owner=?2 AND EXISTS(SELECT 1 FROM neutral_workflow_events e
         WHERE e.run_id=r.id AND instr(e.event_json,?3)>0)",
        &[project, OWNER, commit],
    )?;
    for run in runs {
        for receipt in artifact::receipts(store, &run)? {
            if receipt.account != head.account
                || !receipt.repository.eq_ignore_ascii_case(head.repository)
                || receipt.commit != commit
            {
                continue;
            }
            match receipt.action {
                GitHubAction::OpenPr { branch: opened, .. }
                    if opened == branch && receipt.number == Some(head.number) =>
                {
                    return Ok(Some(Push::Opened));
                }
                GitHubAction::PushBranch {
                    branch: pushed,
                    pr: Some(lease),
                } if pushed == branch && lease.number == head.number => {
                    return Ok(Some(Push::After(lease.head)));
                }
                _ => {}
            }
        }
    }
    Ok(None)
}

/// The head that this commit updated from the base, when GitHub made it for the account
/// of TUIC. The ledger cannot name it: GitHub creates it after its answer. A merge that
/// the same account makes on the web page looks the same.
pub(in crate::workflows::run) async fn updated_from(
    api: &impl PrApi,
    base: &str,
    commit: &str,
) -> Option<String> {
    let made = api.read_current(&format!("commits/{commit}")).await.ok()?;
    let [previous, merged] = made["parents"].as_array()?.as_slice() else {
        return None;
    };
    let (previous, merged) = (previous["sha"].as_str()?, merged["sha"].as_str()?);
    if made["sha"] != commit
        || made["committer"]["login"] != "web-flow"
        || made["commit"]["verification"]["verified"] != true
    {
        return None;
    }
    let viewer = api
        .graphql("query WorkflowAccount { viewer { login } }", json!({}))
        .await
        .ok()?;
    let account = viewer.pointer("/data/viewer/login")?.as_str()?;
    if made["author"]["login"] != account {
        return None;
    }
    let compared = api
        .read_current(&format!("compare/{merged}...{base}?per_page=1"))
        .await
        .ok()?;
    (compared["behind_by"] == 0).then(|| previous.to_owned())
}

/// Whether a review run of this pull request updated the branch at the head `previous`.
fn updated(
    store: &RunStore,
    project: &str,
    head: &Head<'_>,
    previous: &str,
) -> Result<bool, String> {
    let runs = runs(
        store,
        "SELECT run_id FROM neutral_trigger_intents
         WHERE project=?1 AND resource=?2 AND run_id IS NOT NULL",
        &[
            project,
            &bot_permission::pull_request_resource(head.repository, head.number),
        ],
    )?;
    for run in runs {
        if store
            .neutral_execution(&run)?
            .effects
            .values()
            .any(|effect| is_update(effect, head, previous))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(in crate::workflows::run) fn is_update(
    effect: &NeutralEffect,
    head: &Head<'_>,
    previous: &str,
) -> bool {
    let inputs = &effect.invocation.inputs;
    effect.invocation.descriptor.handler.name == bot_permission::UPDATE
        && inputs
            .get("repository")
            .and_then(Value::as_str)
            .is_some_and(|name| name.eq_ignore_ascii_case(head.repository))
        && inputs.get("number") == Some(&json!(head.number))
        && inputs.get("head") == Some(&json!(previous))
        && matches!(&effect.observation, Some(EffectObservation {
            outcome: EffectOutcome::Completed {
                result: NeutralResult::Completed { outcome, .. },
            },
            ..
        }) if outcome == "accepted")
}

fn runs(store: &RunStore, query: &str, values: &[&str]) -> Result<Vec<String>, String> {
    store
        .connect()?
        .prepare(query)
        .and_then(|mut statement| {
            statement
                .query_map(rusqlite::params_from_iter(values), |row| row.get(0))?
                .collect()
        })
        .map_err(|e| format!("read the runs of a pull request: {e}"))
}
