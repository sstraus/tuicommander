//! Durable at-most-once composition of workspace allocation and managed PTY spawn.
//! A checkpoint precedes each side effect. An uncertain checkpoint never retries
//! that side effect: a retained child is returned, otherwise the receipt blocks.
//! The launch runs in its own task, so a caller that stops waiting does not leave one
//! uncertain. Two things do: a failed checkpoint write, and the end of the runtime that
//! serves the caller. The local socket and the desktop use the process runtime; a TCP
//! server that restarts (remote access settings) ends its own runtime and its launches.
use super::Authority;
use crate::AppState;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Serialize)]
pub(crate) struct Request {
    pub(crate) idempotency_key: String,
    pub(crate) parent_session_id: String,
    pub(crate) name: String,
    pub(crate) keep_open: bool,
    pub(crate) workspace: Workspace,
    // Retain original wire arguments only for the durable request fingerprint.
    pub(crate) spawn: Value,
    #[serde(skip)]
    pub(crate) spawn_request: super::spawn::SpawnRequest,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub(crate) enum Workspace {
    Existing(Existing),
    New(New),
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Existing {
    pub(crate) existing_path: String,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct New {
    pub(crate) repo_path: String,
    pub(crate) branch: String,
    pub(crate) base_ref: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Record {
    launch_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_scope: Option<String>,
    /// The PTY child of the daemon that launched it. A restarted daemon has no
    /// PTY map for it, so this receipt is its only process-stop identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pty_process_id: Option<u32>,
    digest: String,
    session_id: String,
    stage: String,
    workspace_path: Option<String>,
    child: Option<Value>,
    #[serde(default)]
    prompt_handoff: bool,
    reason: Option<String>,
    revision: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worker: Option<WorkerEvidence>,
}

/// Live projection of a durable managed launch, shared by every caller.
#[derive(Debug, Serialize)]
pub(crate) struct Receipt {
    pub launch_id: String,
    pub session_id: String,
    pub status: String,
    pub stage: String,
    pub live: bool,
    pub inventory: String,
    pub prompt_delivery: String,
    pub ready: bool,
    pub last_error: Option<String>,
    pub reason: Option<String>,
    pub workspace_path: Option<String>,
    pub warm_artifacts: Option<Value>,
    pub child: Option<Value>,
}

fn hash(text: &[u8]) -> String {
    hex::encode(Sha256::digest(text))
}

// Sort object keys recursively: JSON member ordering is not a contract change.
fn launch_key(peer: bool, owner: &str, attempt: &str) -> String {
    hash(&serde_json::to_vec(&(if peer { "peer" } else { "host" }, owner, attempt)).unwrap())
}

fn canonical(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: std::collections::BTreeMap<_, _> = map.into_iter().collect();
            Value::Object(sorted.into_iter().map(|(k, v)| (k, canonical(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(canonical).collect()),
        other => other,
    }
}

/// Managed launch records in `tuic.sqlite3`.
pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS launches (key TEXT PRIMARY KEY, record TEXT NOT NULL, revision INTEGER NOT NULL, updated_ms INTEGER NOT NULL);";

struct Journal(PathBuf);
impl Journal {
    fn open(&self) -> Result<Connection, String> {
        let db = crate::db::open_with(&self.0, &crate::db::TUIC_SCHEMA)?;
        db.pragma_update(None, "synchronous", "FULL")
            .map_err(|e| e.to_string())?;
        Ok(db)
    }
    fn reserve(&self, key: &str, record: Record) -> Result<Record, String> {
        let db = self.open()?;
        let text = serde_json::to_string(&record).map_err(|e| e.to_string())?;
        db.execute(
            "INSERT OR IGNORE INTO launches VALUES (?1, ?2, 0, ?3)",
            params![key, text, crate::db::retention::now_ms()],
        )
        .map_err(|e| e.to_string())?;
        let text: String = db
            .query_row("SELECT record FROM launches WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }
    fn by_key(&self, key: &str) -> Result<Option<Record>, String> {
        let text: Option<String> = self
            .open()?
            .query_row("SELECT record FROM launches WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| e.to_string())?;
        text.map(|text| serde_json::from_str(&text).map_err(|e| e.to_string()))
            .transpose()
    }
    fn get(&self, id: &str) -> Result<Option<Record>, String> {
        let text: Option<String> = self
            .open()?
            .query_row(
                "SELECT record FROM launches WHERE json_extract(record, '$.launch_id')=?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        text.map(|text| serde_json::from_str(&text).map_err(|e| e.to_string()))
            .transpose()
    }
    fn try_save(&self, key: &str, record: &mut Record) -> Result<bool, String> {
        let revision = record.revision;
        let mut next = record.clone();
        next.revision += 1;
        let text = serde_json::to_string(&next).map_err(|e| e.to_string())?;
        let changed = self.open()?.execute(
            "UPDATE launches SET record=?1, revision=?2, updated_ms=?5 WHERE key=?3 AND revision=?4",
            params![text, next.revision, key, revision, crate::db::retention::now_ms()],
        ).map_err(|e| e.to_string())?;
        if changed == 1 {
            *record = next;
            return Ok(true);
        }
        Ok(false)
    }

    fn save(&self, key: &str, record: &mut Record) -> Result<(), String> {
        while !self.try_save(key, record)? {
            // The keyed side-effect lock excludes other launch writers. Only a
            // worker receipt can advance the revision here; keep its evidence
            // while committing the launch checkpoint and child reply.
            let current = self
                .by_key(key)?
                .ok_or("launch disappeared during checkpoint")?;
            record.revision = current.revision;
            record.worker = current.worker;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    #[cfg(test)]
    AfterWorktree,
    #[cfg(test)]
    AfterWorktreeEffect,
    #[cfg(test)]
    AfterChild,
    #[cfg(test)]
    DuringDelivery,
}

pub(crate) async fn read(state: &Arc<AppState>, id: &str) -> Result<Option<Receipt>, String> {
    let state = Arc::clone(state);
    let id = id.to_owned();
    tokio::task::spawn_blocking(move || {
        Ok(Journal(state.data_dir.join(crate::db::TUIC_DB))
            .get(&id)?
            .map(|record| receipt(&state, &record)))
    })
    .await
    .map_err(|error| format!("launch read task: {error}"))?
}

pub(crate) async fn launch(
    state: &Arc<AppState>,
    authority: Authority,
    request: Request,
    require_peer: bool,
) -> Result<Receipt, String> {
    execute_request(state, authority, request, Fault::None, require_peer, None).await
}

/// The server drops a request when its client disconnects. The launch outlives
/// that drop, and an identical retry waits on the keyed lock for its result.
async fn execute_request(
    state: &Arc<AppState>,
    caller: Authority,
    request: Request,
    fault: Fault,
    require_peer: bool,
    worker: Option<WorkerRun>,
) -> Result<Receipt, String> {
    let state = Arc::clone(state);
    let (reply, result) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (parent, key) = (
            request.parent_session_id.clone(),
            request.idempotency_key.clone(),
        );
        let outcome = run_request(&state, caller, request, fault, require_peer, worker).await;
        // Nobody waits any more: the log is the only place left for the error.
        if let Err(Err(error)) = reply.send(outcome) {
            tracing::warn!(parent, key, error, "Launch failed after its client left");
        }
    });
    result
        .await
        .map_err(|_| "launch task ended without a result".to_string())?
}

async fn run_request(
    state: &Arc<AppState>,
    caller: Authority,
    request: Request,
    fault: Fault,
    require_peer: bool,
    worker: Option<WorkerRun>,
) -> Result<Receipt, String> {
    if !caller.is_owner() {
        return Err(
            "Managed launch is restricted to localhost or authenticated connections".into(),
        );
    }
    if request.idempotency_key.trim().is_empty() || request.idempotency_key.len() > 256 {
        return Err("idempotency_key must contain 1..256 bytes".into());
    }
    if request.name.trim().is_empty() || request.name != request.name.trim() {
        return Err("name must be non-empty with no surrounding whitespace".into());
    }
    super::spawn::validate_handoff(state, &request.spawn_request)
        .map_err(|error| error.to_string())?;
    let digest =
        hash(&serde_json::to_vec(&canonical(serde_json::to_value(&request).unwrap())).unwrap());
    let key = launch_key(
        require_peer,
        &request.parent_session_id,
        &request.idempotency_key,
    );
    let _guard = state.launch_transaction_locks.lock(&key).await;
    let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
    let mut record = journal.reserve(
        &key,
        Record {
            launch_id: uuid::Uuid::new_v4().to_string(),
            owner_scope: Some(request.parent_session_id.clone()),
            pty_process_id: None,
            digest: digest.clone(),
            session_id: uuid::Uuid::new_v4().to_string(),
            stage: "reserved".into(),
            workspace_path: None,
            child: None,
            prompt_handoff: false,
            reason: None,
            revision: 0,
            worker: worker.map(WorkerEvidence::new),
        },
    )?;
    if record.digest != digest {
        return Err("idempotency_conflict: key already names a different launch request".into());
    }
    if record.worker.as_ref().is_some_and(|worker| {
        worker.stopped
            || (worker.closed && matches!(record.stage.as_str(), "reserved" | "selected"))
    }) || matches!(record.stage.as_str(), "created" | "blocked")
    {
        return Ok(receipt(state, &record));
    }
    if record.stage == "spawn_started" {
        // Creation may have completed before its reply/checkpoint was lost. Never
        // spawn again, even when the child has since exited or TUIC restarted.
        if state.session_maps.sessions.contains_key(&record.session_id) {
            record.stage = "created".into();
            record.pty_process_id = pty_process_id(state, &record.session_id);
            record.prompt_handoff = has_sent_brief(state, &record.session_id);
        } else {
            record.stage = "blocked".into();
            record.reason = Some("child_creation_uncertain: inspect the retained identity; no replacement was created".into());
        }
        journal.save(&key, &mut record)?;
        return Ok(receipt(state, &record));
    }
    if record.stage == "worktree_started" {
        // Never adopt a worktree on this branch: nothing durable shows that this
        // launch created it, nor that its setup script finished.
        record.stage = "blocked".into();
        record.reason = Some("worktree_creation_uncertain: inspect repository worktrees; no fallback checkout was used".into());
        journal.save(&key, &mut record)?;
        return Ok(receipt(state, &record));
    }
    if require_peer && !state.peer_agents.contains_key(&request.parent_session_id) {
        record.stage = "blocked".into();
        record.reason = Some("parent_session_id must identify a registered peer".into());
        journal.save(&key, &mut record)?;
        return Ok(receipt(state, &record));
    }
    if let Some(worker) = record.worker.as_mut()
        && let Some(profile) = request.spawn_request.agent_type.as_deref()
        && let Err(error) = crate::config::load_agents_config().require_named_run_config(profile)
    {
        // Retain a deterministic refusal before any child creation checkpoint.
        record.stage = "blocked".into();
        record.reason = Some(error);
        worker.closed = true;
        worker.stopped = true;
        journal.save(&key, &mut record)?;
        return Ok(receipt(state, &record));
    }
    if record.stage == "reserved" {
        match &request.workspace {
            Workspace::Existing(existing) => {
                let path = tuic_ipc::paths::canonicalize_verbatim(crate::cli::expand_tilde(
                    &existing.existing_path,
                ))
                .map_err(|e| format!("existing workspace: {e}"))?;
                // Verify the selected directory is a Git checkout, not a guessed
                // fallback cwd. No process changes cwd and no branch is switched.
                if tuic_git::git::resolve_git_dir(&path).is_none() {
                    return Err("existing_path must name a Git checkout root".into());
                }
                record.workspace_path = Some(path.to_string_lossy().into_owned());
            }
            Workspace::New(new) => {
                if new.branch.trim().is_empty() {
                    return Err("workspace.branch must be non-empty".into());
                }
                record.stage = "worktree_started".into();
                journal.save(&key, &mut record)?;
                match super::workspace::create_worktree_shared(
                    state,
                    super::workspace::CreateWorktreeOptions {
                        base_repo: new.repo_path.clone(),
                        branch_name: new.branch.clone(),
                        base_ref: new.base_ref.clone(),
                        creator_session: Some(request.parent_session_id.clone()),
                        spawn_session: true,
                        creator_peer: Some(request.parent_session_id.clone()),
                        create_branch: true,
                    },
                )
                .await
                {
                    Ok(created) => {
                        record.workspace_path = Some(created.path);
                        #[cfg(test)]
                        if fault == Fault::AfterWorktreeEffect {
                            return Err("injected interruption before worktree checkpoint".into());
                        }
                    }
                    Err(error) => {
                        record.stage = "blocked".into();
                        record.reason = Some(error.message);
                        journal.save(&key, &mut record)?;
                        return Ok(receipt(state, &record));
                    }
                }
            }
        }
        record.stage = "selected".into();
        journal.save(&key, &mut record)?;
    }
    #[cfg(test)]
    if fault == Fault::AfterWorktree {
        return Err("injected lost reply after worktree selection".into());
    }
    // The worktree and its setup script can take minutes. A child of a parent that closed
    // meanwhile would report to nobody and could hold a capability the parent did not have.
    if require_peer && !state.peer_agents.contains_key(&request.parent_session_id) {
        record.stage = "blocked".into();
        record.reason = Some("the parent closed during the launch; no child was started".into());
        journal.save(&key, &mut record)?;
        return Ok(receipt(state, &record));
    }
    record.stage = "spawn_started".into();
    journal.save(&key, &mut record)?;
    let mut spawn = request.spawn_request.clone();
    if !require_peer {
        // Workflow agents never hold `operator`; an explicit empty set records that.
        spawn.capabilities = Some(crate::agent_capabilities::CapabilitySet::default());
    }
    spawn.name = Some(request.name.clone());
    spawn.keep_open = request.keep_open;
    spawn.cwd = record.workspace_path.clone();
    let child_state = Arc::clone(state);
    let session = record.session_id.clone();
    let parent = request.parent_session_id.clone();
    let child = tokio::task::spawn_blocking(move || {
        super::spawn::spawn_with_identity(
            &child_state,
            caller,
            &spawn,
            None,
            None,
            Some((&session, require_peer.then_some(parent.as_str()))),
        )
    })
    .await
    .map_err(|e| format!("child creation uncertain: {e}"))?;
    #[cfg(test)]
    if fault == Fault::AfterChild {
        return Err("injected lost reply after child creation".into());
    }
    match child {
        Err(error) => {
            state.secrets.release_session(&record.session_id);
            record.stage = "blocked".into();
            record.reason = Some(error.to_string());
        }
        Ok(child) => {
            record.stage = "created".into();
            record.pty_process_id = child.process_id;
            record.child = Some(serde_json::to_value(child).map_err(|error| error.to_string())?);
            record.prompt_handoff = has_sent_brief(state, &record.session_id);
        }
    }
    journal.save(&key, &mut record)?;
    #[cfg(test)]
    if fault == Fault::DuringDelivery {
        crate::pty::notify_initial_prompt_timeout_if_pending(state, &record.session_id);
    }
    let _ = fault;
    Ok(receipt(state, &record))
}

fn pty_process_id(state: &AppState, session_id: &str) -> Option<u32> {
    state
        .session_maps
        .sessions
        .get(session_id)
        .and_then(|session| session.lock()._child.process_id())
}

fn has_sent_brief(state: &AppState, session_id: &str) -> bool {
    state
        .session_maps
        .sessions
        .get(session_id)
        .is_some_and(|session| {
            session
                .lock()
                .launch_receipt
                .as_ref()
                .is_some_and(|receipt| {
                    receipt
                        .sections
                        .iter()
                        .any(|section| section.label == "Launch brief" && section.status == "sent")
                })
        })
}

fn receipt(state: &AppState, record: &Record) -> Receipt {
    let live = state.session_maps.sessions.contains_key(&record.session_id);
    let exited = state
        .session_maps
        .exit_codes
        .contains_key(&record.session_id);
    let pending = state
        .pending_initial_prompts
        .get(&record.session_id)
        .map(|p| p.value().clone());
    let session = state.session_state_with_shell(&record.session_id);
    let delivery = if pending.is_some() {
        "queued"
    } else if record.prompt_handoff || has_sent_brief(state, &record.session_id) {
        "delivered"
    } else {
        "unknown"
    };
    // The child refused its turn (ego `state=error`): it waits for the parent.
    let refused = session
        .as_ref()
        .filter(|s| s.agent_state.as_deref() == Some("error"));
    let last_error = refused.and_then(|s| s.last_error.clone());
    let refused_reason = refused.map(|_| {
        format!(
            "child refused its turn: {}",
            last_error.as_deref().unwrap_or("no message")
        )
    });
    let blocked = record.stage == "blocked"
        || !live
        || pending.as_ref().is_some_and(|p| p.notified)
        || refused.is_some()
        || session.as_ref().is_some_and(|s| s.awaiting_input);
    let ready = crate::pty::managed_launch_screen_ready(state, &record.session_id)
        && live
        && delivery == "delivered"
        && !blocked
        && session
            .as_ref()
            .is_some_and(|s| matches!(s.agent_state.as_deref(), Some("idle" | "completed")));
    let status = if blocked {
        "blocked"
    } else if ready {
        "ready"
    } else if delivery == "delivered" {
        "prompt_delivered"
    } else {
        "created"
    };
    Receipt {
        launch_id: record.launch_id.clone(), session_id: record.session_id.clone(),
        status: status.into(), stage: record.stage.clone(), live,
        inventory: (if live { "present" } else if exited { "exited" } else { "unknown" }).into(),
        prompt_delivery: delivery.into(), ready, last_error: last_error.clone(),
        reason: record.reason.as_deref().or_else(|| if !live && !exited { Some("worker inventory is unknown; retain the launch references, do not infer death or spawn a replacement") } else if !live && record.stage == "created" { Some("observed child exit; this key never creates a replacement") } else if pending.as_ref().is_some_and(|p| p.notified) { Some("initial prompt delivery timed out; prompt remains queued") } else if live && refused_reason.is_some() { refused_reason.as_deref() } else if blocked { Some(if live { "child awaits input" } else { "no live child; repeat the original request only to resume a safe checkpoint" }) } else { None }).map(str::to_owned),
        workspace_path: record.workspace_path.clone(),
        warm_artifacts: record.workspace_path.as_ref().map(|path| crate::worktree::warm_status(std::path::Path::new(path))),
        child: record.child.clone(),
    }
}

#[cfg(test)]
#[path = "transaction_tests.rs"]
mod tests;

mod worker;
mod worker_acp;
pub(crate) use worker::*;
