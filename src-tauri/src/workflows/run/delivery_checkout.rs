//! The isolated checkout of one story delivery. The run owns it through the
//! fan-out allocator, so the ledger names its owner until it is released.
use super::RunStore;
use super::check::git_output;
use super::native_fanout::{self, Allocation, Retained};
use super::neutral_effects::{EffectObservation, EffectOutcome, NeutralEffect};
use super::neutral_execution::{NeutralExecution, NeutralResult, NeutralStatus};
use crate::state::AppState;
use crate::workflows::catalog::{ReusableTarget, content_digest};
use crate::workflows::data_binding::DataState;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Allocation owner of the one checkout that all steps of a delivery share.
pub(super) const OWNER: &str = "story-delivery";

/// Why a delivery ends after TUICommander stopped before its checkout was ready.
pub(super) const INTERRUPTED: &str =
    "the delivery checkout creation was interrupted; start the story again with a new key";

/// The folder a script step works in: the run's own checkout for a delivery,
/// created before its first step; `None` for every other run.
pub(super) async fn workspace(
    state: &Arc<AppState>,
    store: &RunStore,
    effect: &NeutralEffect,
) -> Result<Option<PathBuf>, String> {
    let execution = store.neutral_execution(&effect.key.fence.run)?;
    let request = &execution.run.request;
    if !request
        .request_id
        .starts_with(super::plan_delivery::RUN_PREFIX)
    {
        return Ok(None);
    }
    let run = execution.run.id.clone();
    match native_fanout::allocation(store, &run, OWNER)? {
        Retained::Complete(allocation) if !allocation.released => {
            return allocation.path().map(|path| Some(path.to_owned()));
        }
        Retained::Complete(_) => return Err("the delivery checkout was already released".into()),
        Retained::Pending => {
            return Err(INTERRUPTED.into());
        }
        Retained::Absent => {}
    }
    if execution
        .effects
        .values()
        .any(|other| other.key != effect.key && other.dispatched)
    {
        return Err("this delivery started before deliveries had their own checkout; start the story again with a new key".into());
    }
    let project = request.publication.project.clone();
    // Where the work starts when that is not the project HEAD.
    let start = match super::delivery_merge::target(&execution.run.closure) {
        Some(target) => {
            let tip = super::delivery_merge::target_tip(Path::new(&project), target)?;
            Some((target.to_owned(), tip))
        }
        None => super::delivery_publish::start(Path::new(&project), &request.inputs)?,
    };
    let story = request
        .inputs
        .get("story")
        .cloned()
        .ok_or("delivery story absent")?;
    let branch = match super::delivery_publish::branch(&request.inputs) {
        Some(branch) => branch.to_owned(),
        None => branch(&story, &run)?,
    };
    // Saved before the base is known: a merge of dependencies takes time, and a run
    // without this entry can be of an older build, whose script worked elsewhere.
    if !native_fanout::claim(store, &run, OWNER, &branch)? {
        return Err("the delivery checkout is already being created".into());
    }
    let (state, store) = (state.clone(), store.clone());
    // Detached from the step: a cancel must not lose the receipt of a checkout
    // that Git already created.
    tokio::spawn(async move {
        let (base_store, base_project, target) = (store.clone(), project.clone(), branch.clone());
        let base = tokio::task::spawn_blocking(move || {
            base(&base_store, &base_project, &story["id"], &target, start)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|base| base)
        .and_then(|base| match store.neutral_execution(&run)?.status {
            NeutralStatus::Running => Ok(base),
            _ => Err("the delivery ended before its checkout was created".into()),
        });
        let base = match base {
            Ok(base) => base,
            Err(reason) => {
                native_fanout::withdraw(&store, &run, OWNER)?;
                return Err(reason);
            }
        };
        let allocation = native_fanout::create(
            &store,
            &state,
            &run,
            Path::new(&project),
            OWNER.into(),
            branch,
            base,
        )
        .await??;
        // The run may have ended before the receipt existed; its own release
        // then found nothing to remove.
        release(&state, &store, &run).await;
        allocation.path().map(|path| Some(path.to_owned()))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The checkout has no receipt yet, so no script of the delivery has started.
pub(super) fn creating(store: &RunStore, effect: &NeutralEffect) -> bool {
    matches!(
        native_fanout::allocation(store, &effect.key.fence.run, OWNER),
        Ok(Retained::Pending)
    )
}

/// Every branch that a delivery creates begins with it.
pub(super) const BRANCH_PREFIX: &str = "delivery/";

/// `delivery/<title>-<run digest>`: readable, and new for every run of a story.
pub(super) fn branch(story: &Value, run: &str) -> Result<String, String> {
    let words: Vec<String> = story["title"]
        .as_str()
        .unwrap_or_default()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let mut slug = words.join("-");
    slug.truncate(40);
    let slug = match slug.trim_end_matches('-') {
        "" => "story",
        slug => slug,
    };
    Ok(format!(
        "{BRANCH_PREFIX}{slug}-{}",
        &content_digest(&run)?[..8]
    ))
}

/// The deliveries of a project that own a branch with this name. That proves no
/// publication: read what the run did.
pub(super) fn runs_of_branch(
    store: &RunStore,
    project: &str,
    branch: &str,
) -> Result<Vec<String>, String> {
    store
        .connect()?
        .prepare(
            "SELECT r.id FROM native_worker_allocations a JOIN neutral_workflow_runs r ON r.id=a.run
             WHERE a.owner=?1 AND a.branch=?2 AND r.project=?3",
        )
        .and_then(|mut statement| {
            statement
                .query_map([OWNER, branch, project], |row| row.get(0))?
                .collect()
        })
        .map_err(|e| format!("read the deliveries of a branch: {e}"))
}

/// The project HEAD, or `start` (name and commit) when the delivery ends in a branch
/// that must get only the reviewed change, or the finished dependency result that
/// contains every other one, or the solved conflict of the results, or a merge of the
/// results that are on separate branches.
fn base(
    store: &RunStore,
    project: &str,
    story: &Value,
    branch: &str,
    start: Option<(String, String)>,
) -> Result<String, String> {
    let path = Path::new(project);
    let head = match &start {
        Some((_, commit)) => commit.clone(),
        None => git_output(path, &["rev-parse", "--verify", "HEAD^{commit}"])?,
    };
    let backend = crate::stories::story_backend_for(project)?;
    let story = backend.get_story(story.as_str().ok_or("delivery story id absent")?)?;
    let project_head = || {
        let name = format!("the project HEAD ({})", &head[..10]);
        (name, head.clone())
    };
    let mut results = Vec::new();
    // What names the branch of a solved conflict.
    let mut sources = Vec::new();
    for dependency in &story.dependencies {
        match delivered(store, project, dependency)? {
            // A removed branch means that its result was merged and cleaned up.
            Some(result)
                if git_output(
                    path,
                    &[
                        "rev-parse",
                        "--verify",
                        &format!("refs/heads/{}", result.branch),
                    ],
                )
                .is_ok() =>
            {
                sources.push(result.commit.clone());
                results.push((result.branch, result.commit));
            }
            Some(_) => {
                sources.push(dependency.clone());
                results.push(project_head());
            }
            None if backend.get_story(dependency)?.status == crate::stories::StoryStatus::Done => {
                sources.push(dependency.clone());
                results.push(project_head());
            }
            None => {
                return Err(format!(
                    "dependency {dependency} has no finished result; deliver it first"
                ));
            }
        }
    }
    let contains_all = |candidate: &&String| {
        results.iter().all(|(_, result)| {
            git_output(path, &["merge-base", "--is-ancestor", result, candidate]).is_ok()
        })
    };
    if let Some((target, _)) = start {
        // The merge or the pull request must add only the reviewed change of this story.
        let missing = results.iter().find(|(_, result)| {
            git_output(path, &["merge-base", "--is-ancestor", result, &head]).is_err()
        });
        return match missing {
            None => Ok(head),
            Some((name, _)) => Err(format!(
                "the dependency result on {name} is not in {target}; merge it into {target}, or delete the branch if {target} already has that change, then start this story again"
            )),
        };
    }
    let single = std::iter::once(&head)
        .chain(results.iter().map(|(_, commit)| commit))
        .find(contains_all);
    if let Some(commit) = single {
        return Ok(commit.clone());
    }
    let joined = joined_branch(sources)?;
    let solved = git_output(
        path,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{joined}^{{commit}}"),
        ],
    );
    match solved {
        // A merge that is not committed or not complete does not contain every result.
        Ok(commit) if contains_all(&&commit) => Ok(commit),
        _ => merge(path, &results, branch, &joined),
    }
}

/// The local branch where the user or an agent solves a conflict of the dependency results.
/// `sources` has the commit of each result on its own branch, so a new result never takes an
/// old solution, and the story of each result in the project HEAD, so a new commit in the
/// project folder keeps the branch.
fn joined_branch(mut sources: Vec<String>) -> Result<String, String> {
    sources.sort();
    sources.dedup();
    Ok(format!("joined/{}", &content_digest(&sources)?[..8]))
}

/// Merge the `(name, commit)` results into one commit, the start of `branch`.
/// Only Git objects are written: no ref, index or file changes, no hook runs,
/// and a conflict leaves nothing to clean up. The reason of a conflict names `joined`.
fn merge(
    path: &Path,
    results: &[(String, String)],
    branch: &str,
    joined: &str,
) -> Result<String, String> {
    let mut args = vec!["merge-base", "--independent"];
    args.extend(results.iter().map(|(_, commit)| commit.as_str()));
    let independent = git_output(path, &args)?;
    let separate: Vec<_> = independent
        .lines()
        .filter_map(|tip| results.iter().find(|(_, commit)| commit == tip))
        .collect();
    let mut tips = separate.iter().copied();
    let (name, mut base) = tips.next().cloned().ok_or("dependency result absent")?;
    let mut merged = vec![name];
    // Unlike `git merge`, `commit-tree` does not read this setting.
    let signed = git_output(path, &["config", "--type=bool", "--get", "commit.gpgsign"])
        .is_ok_and(|value| value == "true");
    for (name, commit) in tips {
        let output = crate::git_cli::git_cmd(path)
            .args(["merge-tree", "--write-tree", "--no-messages"])
            .args(["--name-only", "-z", &base, commit])
            .run_raw()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut fields = stdout.split('\0').filter(|field| !field.is_empty());
        let tree = fields.next().unwrap_or_default();
        match output.status.code() {
            Some(0) => {}
            Some(1) => {
                return Err(format!(
                    "the dependency results on {} and {name} conflict in {}; in a separate checkout of the local branch {joined} (create it if it does not exist), merge {} and commit the solution, then start this story again with a new key. Do not switch or change the branch of the project folder",
                    merged.join(", "),
                    fields.collect::<Vec<_>>().join(", "),
                    separate
                        .iter()
                        .map(|(name, _)| name.as_str())
                        .collect::<Vec<_>>()
                        .join(" and ")
                ));
            }
            _ => {
                return Err(format!(
                    "could not merge the dependency result on {name}: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
        }
        let message = format!("Merge {name} into {branch}");
        let mut args = vec![
            "commit-tree",
            tree,
            "-p",
            &base,
            "-p",
            commit,
            "-m",
            &message,
        ];
        if signed {
            args.push("-S");
        }
        base = git_output(path, &args)?;
        merged.push(name.clone());
    }
    Ok(base)
}

/// What a delivered run produced.
#[derive(serde::Serialize)]
pub(super) struct DeliveryResult {
    pub branch: String,
    pub base: String,
    pub tree: String,
    pub commit: String,
    /// The local branch that this run merged the commit into.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The pull request that this run opened or corrected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<PullRequest>,
}

#[derive(serde::Serialize)]
pub(super) struct PullRequest {
    pub number: u64,
    pub url: String,
}

/// Read from the verified candidate that the ledger retains with the deliver
/// step, so it stays available after the checkout is gone.
pub(super) fn result(run: &NeutralExecution) -> Option<DeliveryResult> {
    if !matches!(&run.status, NeutralStatus::Completed { outcome } if outcome == "delivered") {
        return None;
    }
    // The merge can publish a later commit than the first one: see `delivery_merge`.
    let merged = run
        .effects
        .values()
        .find_map(super::delivery_merge::merged_candidate);
    let target = merged
        .and_then(|_| super::delivery_merge::target(&run.run.closure))
        .map(str::to_owned);
    let candidate = match merged {
        Some(candidate) => candidate,
        None => run
            .effects
            .values()
            .find(|effect| effect.invocation.descriptor.id.name == "deliver")?
            .invocation
            .inputs
            .get("candidate")?,
    };
    let field = |name: &str| candidate[name].as_str().map(str::to_owned);
    Some(DeliveryResult {
        branch: field("ref")?.trim_start_matches("refs/heads/").to_owned(),
        base: field("base")?,
        tree: field("tree")?,
        commit: field("commit")?,
        target,
        pull_request: run.effects.values().find_map(|effect| {
            use super::native_github::GitHubAction;
            let receipt = super::native_github::receipt(effect)?;
            match receipt.action {
                GitHubAction::OpenPr { .. } => Some(PullRequest {
                    number: receipt.number?,
                    url: receipt.url?,
                }),
                GitHubAction::PushBranch {
                    pr: Some(lease), ..
                } => Some(PullRequest {
                    number: lease.number,
                    url: super::delivery_publish::corrected_url(&run.run.request.inputs)?,
                }),
                _ => None,
            }
        }),
    })
}

/// Exact-head checks already retained by the delivery. Missing links stay absent;
/// a completed workflow alone is not verification or acceptance evidence.
pub(super) fn evidence(
    run: &NeutralExecution,
    current_story: Result<&Value, &String>,
) -> Result<Option<Value>, String> {
    let Some(delivered) = result(run) else {
        return Ok(None);
    };
    fn outputs(effect: &NeutralEffect) -> Option<&BTreeMap<String, Value>> {
        match &effect.observation {
            Some(EffectObservation {
                stopped: true,
                outcome:
                    EffectOutcome::Completed {
                        result: NeutralResult::Completed { outputs, .. },
                    },
            }) => Some(outputs),
            _ => None,
        }
    }
    let step = |effect: &NeutralEffect, name| {
        super::plan_delivery::is_step(&effect.invocation.descriptor.id, name)
    };
    let exact = |candidate: &Value| {
        candidate["commit"] == delivered.commit && candidate["tree"] == delivered.tree
    };
    for deliver in run
        .effects
        .values()
        .filter(|effect| step(effect, "deliver"))
    {
        let Some(candidate) = deliver
            .invocation
            .inputs
            .get("candidate")
            .filter(|c| exact(c))
        else {
            continue;
        };
        if !outputs(deliver).is_some_and(|out| out.get("commit") == Some(&json!(delivered.commit)))
        {
            continue;
        }
        for review in run.effects.values().filter(|effect| step(effect, "review")) {
            let Some(reviewed) = outputs(review) else {
                continue;
            };
            if reviewed.get("approved") != Some(&json!(true))
                || !reviewed.get("reviewed").is_some_and(Value::is_object)
                || reviewed.get("reviewed") != deliver.invocation.inputs.get("reviewed")
            {
                continue;
            }
            let Some(verification) = review.invocation.inputs.get("verification") else {
                continue;
            };
            if verification.get("candidate") != Some(candidate) {
                continue;
            }
            let verify = run.effects.values().find(|effect| {
                step(effect, "verify")
                    && outputs(effect).is_some_and(|checked| {
                        checked.get("candidate") == Some(candidate)
                            && checked.get("passed") == verification.get("passed")
                            && checked.get("report") == verification.get("report")
                    })
            });
            let Some(verify) = verify else {
                continue;
            };
            let reviewed_story = review.invocation.inputs.get("story");
            if reviewed_story.and_then(|story| story.get("id"))
                != run
                    .run
                    .request
                    .inputs
                    .get("story")
                    .and_then(|story| story.get("id"))
            {
                continue;
            }
            let criteria = reviewed_story.and_then(|story| story.get("criteria"));
            let criteria_supplied = criteria
                .and_then(Value::as_array)
                .is_some_and(|items| !items.is_empty() && items.iter().all(Value::is_string))
                && matches!(&review.invocation.descriptor.target,
                    Some(ReusableTarget::Script { invocation: crate::workflows::command::Invocation::Shell {
                        script, ..
                    } }) if script == super::plan_delivery::REVIEW_PY);
            return Ok(Some(json!({
                "commit": delivered.commit, "tree": delivered.tree,
                "verification": {
                    "effect": verify.key.digest,
                    "command": verify.invocation.instance.config.get("command"),
                    "policy": verify.invocation.instance.config.get("verification_policy"),
                    "passed": verification.get("passed"), "report": verification.get("report"),
                },
                "review": {
                    "effect": review.key.digest, "approved": reviewed.get("approved"),
                    "findings": reviewed.get("findings"), "criteria": criteria,
                    "criteria_supplied": criteria_supplied,
                    "criteria_current": current_story.as_ref().ok()
                        .map(|story| criteria.is_some() && story.get("criteria") == criteria),
                    "criteria_current_error": current_story.err(),
                },
            })));
        }
    }
    Ok(None)
}

/// The reviewed commit that the `deliver` step of a run put on the delivery branch.
pub(super) struct Published {
    pub branch: String,
    pub commit: String,
    pub tree: String,
}

/// Read from the ledger and compared with the local branch. `None` for a run that
/// is not a delivery; an error before its commit exists or after the branch moved.
pub(super) fn published(store: &RunStore, run: &str) -> Result<Option<Published>, String> {
    let run = store.neutral_execution(run)?;
    if !run
        .run
        .request
        .request_id
        .starts_with(super::plan_delivery::RUN_PREFIX)
    {
        return Ok(None);
    }
    let candidate = run
        .effects
        .values()
        .find(|effect| {
            is_publication(effect)
                && matches!(&effect.observation, Some(EffectObservation {
                    stopped: true,
                    outcome: EffectOutcome::Completed {
                        result: NeutralResult::Completed { outcome, .. },
                    },
                }) if outcome == "ok")
        })
        .and_then(|effect| effect.invocation.inputs.get("candidate"))
        .ok_or("this delivery has no reviewed commit to publish yet")?;
    let field = |name: &str| {
        candidate[name]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("delivery candidate has no {name}"))
    };
    let (reference, commit, tree) = (field("ref")?, field("commit")?, field("tree")?);
    let branch = reference
        .strip_prefix("refs/heads/")
        .ok_or("delivery candidate has no branch")?
        .to_owned();
    let project = Path::new(&run.run.request.publication.project);
    if git_output(project, &["rev-parse", "--verify", &reference])? != commit
        || git_output(project, &["rev-parse", &format!("{commit}^{{tree}}")])? != tree
    {
        return Err("the delivery branch moved after the review".into());
    }
    Ok(Some(Published {
        branch,
        commit,
        tree,
    }))
}

/// The step that moves the delivery branch to the reviewed commit.
pub(super) fn is_publication(effect: &NeutralEffect) -> bool {
    super::plan_delivery::is_step(&effect.invocation.descriptor.id, "deliver")
}

/// The branch and the commit that a `deliver` step publishes.
pub(super) fn publication(effect: &NeutralEffect) -> Option<(&str, &str)> {
    let candidate = effect.invocation.inputs.get("candidate")?;
    is_publication(effect).then_some((candidate["ref"].as_str()?, candidate["commit"].as_str()?))
}

/// The result of a stopped `deliver` step that moved the delivery branch to its
/// exact commit but did not report it. Only the index can still be old: the script
/// refreshes it after the branch. A run that ended without a result cannot
/// continue, so its step stays uncertain and the operator sees the commit. In a
/// completed run the answer can only repeat the saved result; the test of the
/// restart reads it there.
pub(super) fn published_without_result(
    store: &RunStore,
    effect: &NeutralEffect,
) -> Result<Option<EffectObservation>, String> {
    let run = store.neutral_execution(&effect.key.fence.run)?;
    if !matches!(
        run.status,
        NeutralStatus::Running | NeutralStatus::Completed { .. }
    ) || !run
        .run
        .request
        .request_id
        .starts_with(super::plan_delivery::RUN_PREFIX)
    {
        return Ok(None);
    }
    let Some((branch, commit)) = publication(effect) else {
        return Ok(None);
    };
    let Retained::Complete(allocation) = native_fanout::allocation(store, &run.run.id, OWNER)?
    else {
        return Ok(None);
    };
    if allocation.released {
        return Ok(None);
    }
    let checkout = allocation.path()?;
    if git_output(checkout, &["symbolic-ref", "HEAD"])? != branch
        || git_output(checkout, &["rev-parse", "--verify", branch])? != commit
    {
        return Ok(None);
    }
    let diagnostic = git_output(checkout, &["read-tree", "HEAD"])
        .err()
        .unwrap_or_default();
    Ok(Some(EffectObservation {
        outcome: EffectOutcome::Completed {
            result: NeutralResult::Completed {
                outcome: "ok".into(),
                outputs: BTreeMap::from([
                    ("commit".into(), json!(commit)),
                    ("diagnostic".into(), json!(diagnostic)),
                ]),
            },
        },
        stopped: true,
    }))
}

/// Why a blocked run stopped, as one line of text. Its status has only the outcome.
pub(super) fn stop_reason(run: &NeutralExecution) -> Option<String> {
    if !matches!(&run.status, NeutralStatus::Completed { outcome } if outcome == "blocked") {
        return None;
    }
    let reason = run.effects.values().find_map(stopped_by).or_else(|| {
        // No step stopped the run: the last attempt was rejected.
        let last = run
            .scope_values
            .get(super::plan_delivery::CORRECTION_SCOPE)?;
        let DataState::Present(findings) = &last.get("findings")?.state else {
            return None;
        };
        let review = findings.get("review")?;
        Some(if review == super::plan_delivery::REVIEW_SKIPPED {
            tests_failed(findings.get("verification")?)
        } else {
            review_rejected(review)
        })
    })?;
    let line = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = line.char_indices().nth(MAX_REASON).map(|(end, _)| end);
    match end {
        Some(end) => Some(format!("{}…", &line[..end])),
        None => (!line.is_empty()).then_some(line),
    }
}

/// Characters of a stop reason; the run inspection keeps the complete text.
const MAX_REASON: usize = 300;

/// The reason of a step that ends the run. A rejected check ends it only after a
/// moved target; before that, it starts another attempt.
fn stopped_by(effect: &NeutralEffect) -> Option<String> {
    let (outcome, outputs) = match &effect.observation.as_ref()?.outcome {
        EffectOutcome::Completed {
            result: NeutralResult::Completed { outcome, outputs },
        } => (outcome, outputs),
        EffectOutcome::Completed {
            result: NeutralResult::Failed { diagnostic },
        }
        | EffectOutcome::Uncertain { diagnostic } => return Some(diagnostic.clone()),
        EffectOutcome::Pending { .. } => return None,
    };
    if outcome == "refused" {
        return outputs.get("diagnostic")?.as_str().map(str::to_owned);
    }
    if effect.invocation.publication.id != super::delivery_merge::INTEGRATION {
        return None;
    }
    let rejected = |name: &str| outputs.get(name) == Some(&Value::Bool(false));
    if rejected("passed") {
        Some(tests_failed(outputs.get("report")?))
    } else if rejected("approved") {
        Some(review_rejected(outputs.get("findings")?))
    } else {
        None
    }
}

/// Test programs print their conclusion last.
fn tests_failed(report: &Value) -> String {
    let lines = report.as_str().unwrap_or_default().lines();
    with_detail(
        "The tests did not pass",
        lines.rev().find(|line| !line.trim().is_empty()),
    )
}

/// The review answers `FIX` on its first line, then the findings.
fn review_rejected(findings: &Value) -> String {
    let mut lines = findings.as_str().unwrap_or_default().lines();
    with_detail(
        "The review did not approve the change",
        lines.find(|line| !line.trim().is_empty() && !line.trim().eq_ignore_ascii_case("fix")),
    )
}

fn with_detail(what: &str, detail: Option<&str>) -> String {
    detail.map_or(what.to_owned(), |detail| format!("{what}: {detail}"))
}

/// Result of the newest delivered run of a story.
fn delivered(
    store: &RunStore,
    project: &str,
    story: &str,
) -> Result<Option<DeliveryResult>, String> {
    let prefix = super::neutral_api::delivery_prefix(story)?;
    for (id, _) in store.neutral_runs_with_request_prefix(project, &prefix)? {
        if let Some(result) = result(&store.neutral_execution(&id)?) {
            return Ok(Some(result));
        }
    }
    Ok(None)
}

/// Removing the folder needs proof that no script still works in it. An
/// uncertain result is no obstacle: the branch and the ledger keep it.
pub(super) fn scripts_stopped(store: &RunStore, run: &NeutralExecution) -> Result<(), String> {
    for effect in run
        .effects
        .values()
        .filter(|effect| effect.dispatched && !effect.resources_released())
    {
        // Windows has no durable process-group probe after a restart.
        if cfg!(not(unix))
            || !matches!(
                effect.invocation.descriptor.target,
                Some(ReusableTarget::Script { .. })
            )
        {
            return Err("a delivery step has no stop proof".into());
        }
        super::neutral_script::original_stopped(store.database_path(), effect)?;
    }
    Ok(())
}

/// After a run ended without a result, merged it or opened its pull request: remove
/// its checkout, keep its branch. Any other delivered run keeps the checkout for the
/// publication until an explicit release. An unsafe checkout stays with its owner and
/// is tried again later.
pub(super) async fn release(state: &Arc<AppState>, store: &RunStore, run: &str) {
    let released = async {
        let Retained::Complete(allocation) = native_fanout::allocation(store, run, OWNER)? else {
            return Ok(());
        };
        let run = store.neutral_execution(run)?;
        if allocation.released
            || run.status == NeutralStatus::Running
            || self::result(&run)
                .is_some_and(|result| result.target.is_none() && result.pull_request.is_none())
        {
            return Ok(());
        }
        native_fanout::release_checkout(state, store, &run, allocation).await
    }
    .await;
    if let Err(error) = released {
        tracing::info!(source = "workflows", %run, %error, "Delivery checkout retained");
    }
}

/// Runs whose checkout is not released yet, for the retry at start.
pub(super) fn unreleased(store: &RunStore) -> Result<Vec<String>, String> {
    let conn = store.connect()?;
    let mut statement = conn
        .prepare("SELECT run,receipt FROM native_worker_allocations WHERE owner=?1 AND receipt IS NOT NULL")
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([OWNER], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    let mut runs = Vec::new();
    for row in rows {
        let (run, receipt) = row.map_err(|e| e.to_string())?;
        let allocation: Allocation = serde_json::from_str(&receipt).map_err(|e| e.to_string())?;
        if !allocation.released {
            runs.push(run);
        }
    }
    Ok(runs)
}
