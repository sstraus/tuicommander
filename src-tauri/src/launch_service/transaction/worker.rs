//! Workflow-specific receipts in the existing managed launch journal.
use super::*;
use crate::agent_report::{AgentReport, ReportState};
use crate::state::AgentMessage;
use std::collections::HashMap;

const OWNER: &str = "workflow-worker";
pub(crate) const WORKER_ADDRESS_PREFIX: &str = "workflow-worker:";
pub(crate) const WORKER_REPORT_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS workflow_worker_reports (launch_key TEXT PRIMARY KEY REFERENCES launches(key) ON DELETE CASCADE, report TEXT NOT NULL);";

/// Read projection of the managed launch journal, not a second store.
pub(crate) const WORKER_RUN_SCHEMA: &str = "CREATE VIEW workflow_worker_runs AS
    SELECT json_extract(record, '$.session_id') AS session_id,
           json_extract(record, '$.worker.run.id') AS run_id,
           json_extract(record, '$.worker.run.project') AS project
      FROM launches WHERE json_extract(record, '$.worker.run.id') IS NOT NULL;";

pub(crate) fn workflow_worker_runs(
    conn: &Connection,
) -> Result<HashMap<String, WorkerRun>, String> {
    let mut query = conn
        .prepare("SELECT session_id, run_id, project FROM workflow_worker_runs")
        .map_err(|error| error.to_string())?;
    query
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                WorkerRun {
                    id: row.get(1)?,
                    project: row.get(2)?,
                },
            ))
        })
        .map_err(|error| error.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|error| error.to_string())
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct WorkerRun {
    pub id: String,
    pub project: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct WorkerEvidence {
    pub started_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<WorkerRun>,
    pub idle_since_ms: Option<i64>,
    pub closed: bool,
    #[serde(default)]
    pub stopped: bool,
    #[serde(default, skip_serializing_if = "WorkerTransport::is_pty")]
    pub transport: WorkerTransport,
}

impl WorkerEvidence {
    pub(super) fn new(run: WorkerRun) -> Self {
        Self {
            started_ms: crate::db::retention::now_ms(),
            run: Some(run),
            idle_since_ms: None,
            closed: false,
            stopped: false,
            transport: WorkerTransport::Pty,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct WorkerReport {
    pub message_id: String,
    pub message: String,
    pub report: AgentReport,
}

pub(crate) async fn launch_worker(
    state: &Arc<AppState>,
    attempt: &str,
    run: WorkerRun,
    profile: &str,
    workspace: &str,
    name: &str,
    prompt: &str,
) -> Result<(), String> {
    let brief = format!(
        "{prompt}\n\nWhen finished, use agent send to={WORKER_ADDRESS_PREFIX}{attempt}, with a message and report.state ready, blocked, or failed. Include optional artifact references in report.artifacts. Plain text and session exit do not report completion."
    );
    let request = Request {
        idempotency_key: attempt.into(),
        parent_session_id: OWNER.into(),
        name: name.into(),
        keep_open: true,
        workspace: Workspace::Existing(Existing {
            existing_path: workspace.into(),
        }),
        spawn: json!({"agent_type":profile,"prompt":brief,"print_mode":false}),
        spawn_request: crate::launch_service::spawn::SpawnRequest {
            agent_type: Some(profile.into()),
            ..crate::launch_service::spawn::SpawnRequest::new(
                crate::launch_service::spawn::SpawnOrigin::Managed,
                brief,
            )
        },
    };
    execute_request(
        state,
        Authority::Internal,
        request,
        Fault::None,
        false,
        Some(run),
    )
    .await?;
    Ok(())
}

/// A pending ACP launch is not a PTY merely because its attachment is not bound yet.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum WorkerTransport {
    #[default]
    Pty,
    Acp {
        attachment: Option<AcpWorkerAttachment>,
    },
}

impl WorkerTransport {
    fn is_pty(&self) -> bool {
        matches!(self, Self::Pty)
    }

    pub(super) fn is_acp(&self) -> bool {
        !self.is_pty()
    }
}

/// Connection, generation and attachment are one immutable stop/report owner.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct AcpWorkerAttachment {
    pub connection_id: crate::acp::AcpConnectionId,
    pub generation: u64,
    pub session_id: String,
}

pub(crate) struct WorkerReceipt {
    pub acp: bool,
    pub stopped: bool,
    pub session_id: String,
    pub tuic_session: String,
    pub live: bool,
    pub exited: bool,
    pub not_started: bool,
    pub started_ms: i64,
    pub idle_since_ms: Option<i64>,
    pub attention: Option<String>,
    pub report: Option<WorkerReport>,
}

impl WorkerReceipt {
    pub(crate) fn stop_proven(&self) -> bool {
        self.stopped || (!self.acp && !self.live)
    }
}

pub(super) fn report(db: &Connection, key: &str) -> Result<Option<WorkerReport>, String> {
    let text: Option<String> = db
        .query_row(
            "SELECT report FROM workflow_worker_reports WHERE launch_key=?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    text.map(|text| serde_json::from_str(&text).map_err(|e| e.to_string()))
        .transpose()
}

/// Result routing reuses the authenticated peer sender, not a caller-supplied identity.
/// The transaction is the acknowledgment: later sends cannot replace the first report.
pub(crate) fn accept_worker_report(
    state: &AppState,
    attempt: &str,
    msg: AgentMessage,
) -> Result<String, String> {
    if attempt.len() != 64 || !attempt.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid workflow worker attempt".into());
    }
    let typed = msg
        .report
        .filter(|r| {
            matches!(
                r.state,
                ReportState::Ready | ReportState::Blocked | ReportState::Failed
            )
        })
        .ok_or("workflow workers require a ready, blocked, or failed report")?;
    let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
    let key = launch_key(false, OWNER, attempt);
    let mut db = journal.open()?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let record: Option<String> = tx
        .query_row("SELECT record FROM launches WHERE key=?1", [&key], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?;
    let record: Record = serde_json::from_str(&record.ok_or("unknown workflow worker attempt")?)
        .map_err(|e| e.to_string())?;
    if record.session_id != msg.from_tuic_session
        || !matches!(record.stage.as_str(), "spawn_started" | "created")
    {
        return Err("report sender is not the bound workflow worker".into());
    }
    if let Some(saved) = report(&tx, &key)? {
        return Ok(saved.message_id);
    }
    if record.worker.is_none_or(|evidence| evidence.closed) {
        return Err("workflow worker attempt is closed".into());
    }
    let entry = WorkerReport {
        message_id: msg.id,
        message: msg.content,
        report: typed,
    };
    tx.execute(
        "INSERT INTO workflow_worker_reports VALUES (?1, ?2)",
        params![
            key,
            serde_json::to_string(&entry).map_err(|e| e.to_string())?
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(entry.message_id)
}

/// Never reserves or calls spawn. A precommitted identity can be adopted even
/// when the command reply was lost. Missing live inventory is not proof of exit.
/// Seal report intake, stop through the live PTY owner, then checkpoint proof.
/// The same key lock serializes launch and repeated stop calls. After a restart
/// only query the retained PID: it is not safe to signal it without a PTY owner.
pub(crate) async fn stop_worker(
    state: &Arc<AppState>,
    run: &str,
    attempt: &str,
) -> Result<Option<Value>, String> {
    let key = launch_key(false, OWNER, attempt);
    let guard = state.launch_transaction_locks.lock(&key).await;
    let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
    let acp = {
        let key = key.clone();
        tokio::task::spawn_blocking(move || {
            Ok::<_, String>(journal.by_key(&key)?.is_some_and(|record| {
                record
                    .worker
                    .as_ref()
                    .is_some_and(|worker| worker.transport.is_acp())
            }))
        })
        .await
        .map_err(|error| format!("worker transport lookup: {error}"))??
    };
    if acp {
        // The workflow observer has a shorter deadline than supervised shutdown.
        // Its cancellation must not drop the task that owns stop and its checkpoint.
        let state = Arc::clone(state);
        let run = run.to_owned();
        let attempt = attempt.to_owned();
        return tokio::spawn(async move {
            let _guard = guard;
            super::worker_acp::stop_locked(&state, &run, &attempt, &key).await
        })
        .await
        .map_err(|error| format!("worker ACP stop task: {error}"))?;
    }
    let state = Arc::clone(state);
    let run = run.to_owned();
    let attempt = attempt.to_owned();
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
        let stopped_receipt = |record: &Record| -> Result<Option<Value>, String> {
            Ok(Some(json!({
                "attempt": attempt,
                "session_id": record.session_id,
                "tuic_session": record.session_id,
                "report": report(&journal.open()?, &key)?,
                "stopped": true,
            })))
        };
        loop {
            let Some(mut record) = journal.by_key(&key)? else {
                return Ok(None);
            };
            let session_id = &record.session_id;
            let evidence = record
                .worker
                .as_mut()
                .ok_or("launch is not a workflow worker")?;
            if evidence.run.as_ref().is_none_or(|owner| owner.id != run) {
                return Ok(None);
            }
            if evidence.stopped {
                return stopped_receipt(&record);
            }
            if !evidence.closed {
                // The report insert checks this flag under an IMMEDIATE transaction.
                // Seal before killing so every retry returns the same report.
                evidence.closed = true;
                if !journal.try_save(&key, &mut record)? {
                    continue;
                }
                continue;
            }
            if state.session_maps.sessions.contains_key(session_id) {
                // Capture an interrupted launch's identity before removing its PTY.
                if record.pty_process_id.is_none()
                    && let Some(pid) = pty_process_id(&state, session_id)
                {
                    record.pty_process_id = Some(pid);
                    if !journal.try_save(&key, &mut record)? {
                        continue;
                    }
                }
                // An independent close may win. Regardless of this result, proof
                // comes from the process check, not removal from the session map.
                let _ = super::super::managed::stop(&state, &record.session_id);
            }
            let gone = match record.pty_process_id {
                Some(pid) => crate::attachments::process_is_gone(pid),
                None => matches!(record.stage.as_str(), "reserved" | "selected"),
            };
            if !gone || state.session_maps.sessions.contains_key(&record.session_id) {
                return Err("workflow worker process is not proven stopped".into());
            }
            record.worker.as_mut().expect("validated above").stopped = true;
            if journal.try_save(&key, &mut record)? {
                return stopped_receipt(&record);
            }
        }
    })
    .await
    .map_err(|error| format!("worker stop task: {error}"))?
}

pub(crate) async fn worker_receipt(
    state: &Arc<AppState>,
    attempt: &str,
    now: i64,
    close: bool,
) -> Result<Option<WorkerReceipt>, String> {
    let state = Arc::clone(state);
    let attempt = attempt.to_owned();
    tokio::task::spawn_blocking(move || worker_receipt_blocking(&state, &attempt, now, close))
        .await
        .map_err(|error| format!("worker receipt task: {error}"))?
}

fn worker_receipt_blocking(
    state: &AppState,
    attempt: &str,
    now: i64,
    close: bool,
) -> Result<Option<WorkerReceipt>, String> {
    let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
    let key = launch_key(false, OWNER, attempt);
    loop {
        let Some(mut record) = journal.by_key(&key)? else {
            return Ok(None);
        };
        if record
            .worker
            .as_ref()
            .is_some_and(|worker| worker.transport.is_acp())
        {
            return super::worker_acp::receipt(state, &journal, &key, record, now, close);
        }
        let live = state.session_maps.sessions.contains_key(&record.session_id);
        let exited = !live
            && state
                .session_maps
                .exit_codes
                .contains_key(&record.session_id);
        let mut changed = false;
        if record.stage == "spawn_started" && (live || exited) {
            record.stage = "created".into();
            record.pty_process_id = pty_process_id(state, &record.session_id);
            changed = true;
        }
        let evidence = record
            .worker
            .as_mut()
            .ok_or("launch is not a workflow worker")?;
        let attention = state
            .session_state_with_shell(&record.session_id)
            .and_then(|snapshot| snapshot.agent_state)
            .filter(|value| matches!(value.as_str(), "awaiting_input" | "error"));
        let idle_since_ms = (live
            && (attention.is_some()
                || crate::automations::completion::agent_settled(state, &record.session_id)))
        .then(|| evidence.idle_since_ms.unwrap_or(now));
        changed |= evidence.idle_since_ms != idle_since_ms || (close && !evidence.closed);
        evidence.idle_since_ms = idle_since_ms;
        evidence.closed |= close;
        let started_ms = evidence.started_ms;
        if changed && !journal.try_save(&key, &mut record)? {
            continue;
        }
        let report = report(&journal.open()?, &key)?;
        return Ok(Some(WorkerReceipt {
            acp: false,
            stopped: record.worker.as_ref().is_some_and(|worker| worker.stopped),
            tuic_session: record.session_id.clone(),
            session_id: record.session_id,
            live,
            exited,
            not_started: matches!(record.stage.as_str(), "reserved" | "selected" | "blocked")
                && record.pty_process_id.is_none(),
            started_ms,
            idle_since_ms,
            attention,
            report,
        }));
    }
}
