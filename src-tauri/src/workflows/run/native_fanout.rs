//! Run-owned linked checkouts and stopped-worker integration. No cross-run scheduler.
//! Story deliveries allocate and release through the same rows (`delivery_checkout`).
use super::RunStore;
use super::check::{clean_artifact, git_output};
use super::native_host::NativeBinding;
use super::neutral_effects::{EffectObservation, EffectOutcome, NeutralEffect};
use super::neutral_execution::NeutralResult;
use crate::launch_service::{transaction as launch, workspace};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
use tuic_ipc::paths::CanonicalPath as _;

pub(super) const WORKSPACE: &str = "native.worker.workspace";
pub(super) const INTEGRATE: &str = "native.worker.integrate";
const NO_RECEIPT: &str =
    "allocation receipt unavailable; no checkout created again; inspect retained owner intent";

pub(super) fn handles(handler: &str) -> bool {
    matches!(handler, WORKSPACE | INTEGRATE)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AllocationRequest {
    owner: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IntegrationRequest {
    attempt: String,
    /// Complete analyst partition, not just the worker being merged.
    #[serde(default)]
    subtasks: Vec<super::criterion_coverage::Subtask>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Allocation {
    pub owner: String,
    pub branch: String,
    pub workspace_id: String,
    pub workspace: Value,
    pub base: String,
    #[serde(default)]
    pub released: bool,
}
impl Allocation {
    pub(super) fn path(&self) -> Result<&Path, String> {
        self.workspace["id"]
            .as_str()
            .map(Path::new)
            .ok_or("allocation path absent".into())
    }
}

fn request<T: serde::de::DeserializeOwned>(inputs: &BTreeMap<String, Value>) -> Result<T, String> {
    if inputs.len() != 1 {
        return Err("fan-out requires one typed request".into());
    }
    serde_json::from_value(
        inputs
            .get("request")
            .ok_or("fan-out request absent")?
            .clone(),
    )
    .map_err(|e| e.to_string())
}

pub(super) fn validate(handler: &str, inputs: &BTreeMap<String, Value>) -> Result<(), String> {
    match handler {
        WORKSPACE => {
            let r: AllocationRequest = request(inputs)?;
            if r.owner.is_empty() {
                return Err("worker owner must not be empty".into());
            }
        }
        INTEGRATE => {
            let r: IntegrationRequest = request(inputs)?;
            super::native_worker::target_attempt(&BTreeMap::from([(
                "attempt".into(),
                json!(r.attempt),
            )]))?;
        }
        _ => return Err("unknown fan-out activity".into()),
    }
    Ok(())
}

fn observation(outcome: &str, receipt: Value) -> EffectObservation {
    EffectObservation {
        outcome: EffectOutcome::Completed {
            result: NeutralResult::Completed {
                outcome: outcome.into(),
                outputs: BTreeMap::from([("receipt".into(), receipt)]),
            },
        },
        stopped: true,
    }
}
fn uncertain(diagnostic: impl ToString) -> EffectObservation {
    observation(
        "uncertain",
        json!({"outcome":"uncertain", "diagnostic":diagnostic.to_string()}),
    )
}
fn sql<T>(result: rusqlite::Result<T>) -> Result<T, String> {
    result.map_err(|e| e.to_string())
}
pub(super) enum Retained<T> {
    Absent,
    Pending,
    Complete(T),
}

pub(super) fn allocation(
    store: &RunStore,
    run: &str,
    owner: &str,
) -> Result<Retained<Allocation>, String> {
    let raw = sql(store
        .connect()?
        .query_row(
            "SELECT receipt FROM native_worker_allocations WHERE run=?1 AND owner=?2",
            params![run, owner],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional())?;
    match raw {
        None => Ok(Retained::Absent),
        Some(None) => Ok(Retained::Pending),
        Some(Some(raw)) => serde_json::from_str(&raw)
            .map(Retained::Complete)
            .map_err(|e| e.to_string()),
    }
}
pub(super) fn allocation_for(
    store: &RunStore,
    run: &str,
    path: &str,
) -> Result<Option<Allocation>, String> {
    let conn = store.connect()?;
    let mut statement = sql(conn.prepare(
        "SELECT receipt FROM native_worker_allocations WHERE run=?1 AND receipt IS NOT NULL",
    ))?;
    let rows = sql(statement.query_map([run], |r| r.get::<_, String>(0)))?;
    for row in rows {
        let allocation: Allocation = serde_json::from_str(&sql(row)?).map_err(|e| e.to_string())?;
        if allocation.workspace["id"].as_str() == Some(path) {
            return Ok(Some(allocation));
        }
    }
    Ok(None)
}
fn retained_merge(store: &RunStore, run: &str, attempt: &str) -> Result<Retained<Value>, String> {
    let raw = sql(store
        .connect()?
        .query_row(
            "SELECT receipt FROM native_worker_merges WHERE run=?1 AND attempt=?2",
            params![run, attempt],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional())?;
    match raw {
        None => Ok(Retained::Absent),
        Some(None) => Ok(Retained::Pending),
        Some(Some(raw)) => serde_json::from_str(&raw)
            .map(Retained::Complete)
            .map_err(|e| e.to_string()),
    }
}
fn merge_observation(receipt: Value) -> EffectObservation {
    let outcome = receipt["outcome"]
        .as_str()
        .unwrap_or("uncertain")
        .to_owned();
    observation(&outcome, receipt)
}

/// Reconciliation reads receipts only. A durable intent without its receipt is
/// uncertain even when Git looks unchanged: never repeat allocation or merge.
pub(super) fn reconcile(
    bound: &NativeBinding,
    effect: &NeutralEffect,
) -> Result<EffectObservation, String> {
    let run = &effect.key.fence.run;
    if effect.invocation.descriptor.handler.name == WORKSPACE {
        let r: AllocationRequest = request(&effect.invocation.inputs)?;
        return Ok(match allocation(&bound.store, run, &r.owner)? {
            Retained::Complete(receipt) => observation(
                "ok",
                serde_json::to_value(receipt).map_err(|e| e.to_string())?,
            ),
            Retained::Absent | Retained::Pending => uncertain(NO_RECEIPT),
        });
    }
    Ok(
        match retained_merge(
            &bound.store,
            run,
            &request::<IntegrationRequest>(&effect.invocation.inputs)?.attempt,
        )? {
            Retained::Complete(receipt) => merge_observation(receipt),
            Retained::Absent | Retained::Pending => {
                uncertain("merge receipt unavailable; no merge repeated")
            }
        },
    )
}

/// Fan-out merges into the run checkout: an attached story branch, or a
/// detached linked worktree prepared for the run. The repository's main
/// checkout and every default branch stay refused.
fn fanout_checkout(project: &Path) -> bool {
    if super::native_git::story_branch(project) {
        return true;
    }
    let dir = |flag| {
        git_output(project, &["rev-parse", "--path-format=absolute", flag])
            .ok()
            .and_then(|raw| Path::new(&raw).canonicalize_verbatim().ok())
    };
    git_output(project, &["symbolic-ref", "--quiet", "HEAD"]).is_err()
        && matches!(
            (dir("--git-dir"), dir("--git-common-dir")),
            (Some(git_dir), Some(common)) if git_dir != common
        )
}

/// Create one run-owned checkout. The inner error means that the durable intent
/// has no receipt: the allocation stays uncertain and is never repeated.
pub(super) async fn allocate(
    store: &RunStore,
    state: &std::sync::Arc<crate::state::AppState>,
    run: &str,
    project: &Path,
    owner: String,
    branch: String,
    base: String,
) -> Result<Result<Allocation, String>, String> {
    if !claim(store, run, &owner, &branch)? {
        return Ok(match allocation(store, run, &owner)? {
            Retained::Complete(receipt) => Ok(receipt),
            Retained::Absent | Retained::Pending => Err(NO_RECEIPT.into()),
        });
    }
    create(store, state, run, project, owner, branch, base).await
}

/// Save the intent before the allocator runs. A crash retains its owner/branch.
/// False: this owner already has an entry.
pub(super) fn claim(
    store: &RunStore,
    run: &str,
    owner: &str,
    branch: &str,
) -> Result<bool, String> {
    sql(store.connect()?.execute(
        "INSERT OR IGNORE INTO native_worker_allocations(run,owner,branch) VALUES(?1,?2,?3)",
        params![run, owner, branch],
    ))
    .map(|inserted| inserted != 0)
}

/// Drop a claim whose creation never started, so it left nothing to inspect.
pub(super) fn withdraw(store: &RunStore, run: &str, owner: &str) -> Result<(), String> {
    sql(store.connect()?.execute(
        "DELETE FROM native_worker_allocations WHERE run=?1 AND owner=?2 AND receipt IS NULL",
        params![run, owner],
    ))
    .map(|_| ())
}

/// Create the checkout of a claim that this caller just made.
pub(super) async fn create(
    store: &RunStore,
    state: &std::sync::Arc<crate::state::AppState>,
    run: &str,
    project: &Path,
    owner: String,
    branch: String,
    base: String,
) -> Result<Result<Allocation, String>, String> {
    let created = match workspace::create_worktree_shared(
        state,
        workspace::CreateWorktreeOptions {
            base_repo: project.to_string_lossy().into_owned(),
            branch_name: branch.clone(),
            base_ref: Some(base.clone()),
            creator_session: None,
            spawn_session: false,
            creator_peer: Some(format!("workflow:{run}:{owner}")),
            create_branch: true,
        },
    )
    .await
    {
        Ok(created) => created,
        Err(error) => return Ok(Err(error.message)),
    };
    let path = match Path::new(&created.path).canonicalize_verbatim() {
        Ok(path) => path,
        Err(error) => {
            return Ok(Err(format!(
                "allocated checkout identity unavailable: {error}"
            )));
        }
    };
    let receipt = Allocation {
        owner,
        branch,
        workspace_id: created.workspace_id,
        workspace: json!({"reference":"workspace", "id":path}),
        base,
        released: false,
    };
    let encoded = serde_json::to_string(&receipt).map_err(|e| e.to_string())?;
    sql(store.connect()?.execute(
        "UPDATE native_worker_allocations SET receipt=?3 WHERE run=?1 AND owner=?2",
        params![run, receipt.owner, encoded],
    ))?;
    Ok(Ok(receipt))
}

pub(super) async fn invoke(
    bound: &NativeBinding,
    effect: &NeutralEffect,
) -> Result<EffectObservation, String> {
    let handler = effect.invocation.descriptor.handler.name.as_str();
    validate(handler, &effect.invocation.inputs)?;
    bound
        .context
        .current(Some(crate::agent_capabilities::Capability::Operator))?;
    let run = &effect.key.fence.run;
    let project = bound.context.workspace_path();
    if !fanout_checkout(project) {
        return Err(
            "fan-out requires a non-canonical story branch or detached linked run checkout".into(),
        );
    }
    if handler == WORKSPACE {
        let r: AllocationRequest = request(&effect.invocation.inputs)?;
        let state = bound
            .context
            .authorize_covered(&bound.store, &effect.key, handler, &r)?;
        if let retained @ (Retained::Pending | Retained::Complete(_)) =
            allocation(&bound.store, run, &r.owner)?
        {
            return Ok(match retained {
                Retained::Complete(receipt) => observation(
                    "ok",
                    serde_json::to_value(receipt).map_err(|e| e.to_string())?,
                ),
                Retained::Absent | Retained::Pending => {
                    uncertain("allocation already dispatched without receipt; inspect owner intent")
                }
            });
        }
        let base = clean_artifact(project)?.0;
        let branch = format!("feat/workflow-worker-{}", effect.key.digest);
        return Ok(
            match allocate(&bound.store, &state, run, project, r.owner, branch, base).await? {
                Ok(receipt) => observation(
                    "ok",
                    serde_json::to_value(receipt).map_err(|e| e.to_string())?,
                ),
                Err(diagnostic) => uncertain(diagnostic),
            },
        );
    }
    let r: IntegrationRequest = request(&effect.invocation.inputs)?;
    let state = bound
        .context
        .authorize_covered(&bound.store, &effect.key, handler, &r)?;
    if !matches!(
        retained_merge(&bound.store, run, &r.attempt)?,
        Retained::Absent
    ) {
        return reconcile(bound, effect);
    }
    let execution = bound.store.neutral_execution(run)?;
    let worker = execution
        .effects
        .values()
        .find(|e| e.key.digest == r.attempt && super::native_worker::owns(e))
        .ok_or("integration requires this run's exact worker attempt")?;
    let worker_request = super::native_worker::Request::parse(&worker.invocation.inputs)?;
    let allocation = allocation_for(&bound.store, run, &worker_request.workspace_id)?
        .ok_or("integration requires a run-owned allocated worker checkout")?;
    super::criterion_coverage::check_work_item(
        project,
        execution.run.request.handoff.work_item.as_ref(),
        &r.subtasks,
        &allocation.owner,
    )?;
    if allocation.released {
        return Err("worker checkout was already released".into());
    }
    let Some(EffectObservation {
        outcome:
            EffectOutcome::Completed {
                result: NeutralResult::Completed { outcome, outputs },
            },
        stopped: true,
    }) = &worker.observation
    else {
        return Err("integration requires a stopped worker's retained ready report".into());
    };
    if outcome != "ready" {
        return Err("integration requires a ready worker".into());
    }
    launch::stop_worker(&state, run, &r.attempt)
        .await?
        .ok_or("worker process-exit proof absent")?;
    let commit = outputs["receipt"]["artifact"]["commit"]
        .as_str()
        .ok_or("worker ready commit absent")?
        .to_owned();
    let tree = outputs["receipt"]["artifact"]["tree"]
        .as_str()
        .ok_or("worker ready tree absent")?;
    if clean_artifact(allocation.path()?)? != (commit.clone(), tree.into())
        || git_output(allocation.path()?, &["symbolic-ref", "--short", "HEAD"])?
            != allocation.branch
    {
        return Err("worker branch or ready artifact changed before integration".into());
    }
    let parent = clean_artifact(project)?.0;
    let inserted = sql(bound.store.connect()?.execute(
        "INSERT OR IGNORE INTO native_worker_merges(run,effect,attempt) VALUES(?1,?2,?3)",
        params![run, effect.key.digest, r.attempt],
    ))?;
    if inserted == 0 {
        return reconcile(bound, effect);
    }
    let project = project.to_owned();
    let receipt =
        tokio::task::spawn_blocking(move || integrate_git(&project, &allocation, &parent, &commit))
            .await
            .map_err(|e| e.to_string())?;
    sql(bound.store.connect()?.execute(
        "UPDATE native_worker_merges SET receipt=?3 WHERE run=?1 AND effect=?2",
        params![run, effect.key.digest, receipt.to_string()],
    ))?;
    Ok(merge_observation(receipt))
}

/// The exact stopped worker tip is the only merge operand. Failed aborts are
/// uncertain, never conflicts; callers must not dispatch correction into a dirty story.
fn integrate_git(project: &Path, allocation: &Allocation, parent: &str, commit: &str) -> Value {
    let result = (|| -> Result<Value, String> {
        if clean_artifact(project)?.0 != parent {
            return Err("story tip changed before merge".into());
        }
        let base = json!({"owner":allocation.owner, "workspace":allocation.workspace, "branch":allocation.branch,
            "worker_commit":commit, "story_parent":parent});
        let mut receipt = base;
        match git_output(project, &["merge", "--no-ff", "--no-edit", "--", commit]) {
            Ok(_) => {
                let (merged, _) = clean_artifact(project)?;
                git_output(project, &["merge-base", "--is-ancestor", commit, &merged])?;
                git_output(project, &["merge-base", "--is-ancestor", parent, &merged])?;
                receipt["outcome"] = json!("merged");
                receipt["story_commit"] = json!(merged);
            }
            Err(error) => {
                let raw = crate::git_cli::git_cmd(project)
                    .args(["diff", "--name-only", "--diff-filter=U", "-z"])
                    .run()
                    .map_err(|e| e.to_string())?
                    .stdout;
                let paths: Vec<_> = raw.split('\0').filter(|p| !p.is_empty()).collect();
                if paths.is_empty() {
                    return Err(error);
                }
                git_output(project, &["merge", "--abort"])?;
                if clean_artifact(project)?.0 != parent {
                    return Err("conflict abort did not restore story parent".into());
                }
                receipt["outcome"] = json!("conflict");
                receipt["paths"] = json!(paths);
                receipt["story_commit"] = json!(parent);
            }
        }
        Ok(receipt)
    })();
    result.unwrap_or_else(|diagnostic| json!({"outcome":"uncertain", "owner":allocation.owner, "workspace":allocation.workspace, "diagnostic":diagnostic}))
}

/// The ledger remains the inventory even for interrupted allocations. Git's
/// workspace registry remains authoritative for the registered checkout itself.
pub(super) fn inventory(store: &RunStore, run: &str) -> Result<Value, String> {
    let conn = store.connect()?;
    let mut statement = sql(conn.prepare(
        "SELECT owner,branch,receipt FROM native_worker_allocations WHERE run=?1 ORDER BY owner",
    ))?;
    let rows = sql(statement.query_map([run], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
        ))
    }))?;
    let mut values = Vec::new();
    for row in rows {
        let (owner, branch, raw) = sql(row)?;
        let receipt = raw
            .map(|s| serde_json::from_str::<Value>(&s).map_err(|e| e.to_string()))
            .transpose()?;
        values.push(json!({"owner":owner, "branch":branch, "allocation":receipt,
            "disposition":if receipt.as_ref().is_some_and(|r| r["released"] == true) {"released"} else {"retained"}}));
    }
    Ok(json!(values))
}

/// Release is explicit and terminal-only. Unsafe or interrupted allocations are
/// returned as retained, never silently dropped or force-deleted.
pub(super) async fn release(
    state: &std::sync::Arc<crate::state::AppState>,
    store: &RunStore,
    run: &super::neutral_execution::NeutralExecution,
) -> Result<Value, String> {
    if matches!(run.status, super::neutral_execution::NeutralStatus::Running) {
        return Err("worker checkout release requires a terminal run".into());
    }
    let inventory = inventory(store, &run.run.id)?;
    let mut dispositions = Vec::new();
    for item in inventory
        .as_array()
        .ok_or("worker inventory is not an array")?
    {
        let Some(raw) = item.get("allocation").filter(|v| !v.is_null()) else {
            dispositions.push(json!({"owner":item["owner"], "branch":item["branch"], "disposition":"retained", "diagnostic":"allocation interrupted; inspect registered branch"}));
            continue;
        };
        let allocation: Allocation =
            serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
        if allocation.released {
            dispositions.push(json!({"owner":allocation.owner,"disposition":"released"}));
            continue;
        }
        let result = release_checkout(state, store, run, allocation.clone()).await;
        dispositions.push(match result {
            Ok(()) => json!({"owner":allocation.owner, "disposition":"released"}),
            Err(diagnostic) => json!({"owner":allocation.owner,"branch":allocation.branch,"workspace":allocation.workspace,"disposition":"retained","diagnostic":diagnostic}),
        });
    }
    Ok(json!(dispositions))
}

/// Remove one clean checkout without force and keep its branch.
pub(super) async fn release_checkout(
    state: &std::sync::Arc<crate::state::AppState>,
    store: &RunStore,
    run: &super::neutral_execution::NeutralExecution,
    mut allocation: Allocation,
) -> Result<(), String> {
    let delivery = allocation.owner == super::delivery_checkout::OWNER;
    if delivery {
        super::delivery_checkout::scripts_stopped(store, run)?;
    }
    for worker in run
        .effects
        .values()
        .filter(|e| super::native_worker::owns(e) && e.dispatched)
    {
        let request = super::native_worker::Request::parse(&worker.invocation.inputs)?;
        if request.workspace_id
            == allocation.workspace["id"]
                .as_str()
                .ok_or("worker path absent")?
        {
            launch::stop_worker(state, &run.run.id, &worker.key.digest)
                .await?
                .ok_or("worker process-exit receipt absent")?;
        }
    }
    let project = Path::new(&run.publication.project);
    let tip = clean_artifact(allocation.path()?)?.0;
    if git_output(allocation.path()?, &["symbolic-ref", "--short", "HEAD"])? != allocation.branch {
        return Err("worker checkout branch changed".into());
    }
    // A delivery branch is itself the result; a worker tip must be integrated.
    if !delivery {
        let story_tip = git_output(project, &["rev-parse", "HEAD"])?;
        git_output(project, &["merge-base", "--is-ancestor", &tip, &story_tip])?;
    }
    let state_for_remove = state.clone();
    let project_for_remove = project.to_string_lossy().into_owned();
    let id = allocation.workspace_id.clone();
    tokio::task::spawn_blocking(move || {
        crate::worktree::remove_worktree_with_presence_confirmation(
            &state_for_remove,
            &project_for_remove,
            &id,
            false,
            None,
            false,
            false,
            None,
            false,
            true,
        )
    })
    .await
    .map_err(|e| e.to_string())??;
    state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
        repo_path: project.to_string_lossy().into_owned(),
        workspace_id: allocation.workspace_id.clone(),
        branch: allocation.branch.clone(),
    });
    allocation.released = true;
    sql(store.connect()?.execute(
        "UPDATE native_worker_allocations SET receipt=?3 WHERE run=?1 AND owner=?2",
        params![
            run.run.id,
            allocation.owner,
            serde_json::to_string(&allocation).map_err(|e| e.to_string())?
        ],
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests;
