//! Workflow-specific receipts in the existing managed launch journal.
use super::*;
use crate::agent_report::{AgentReport, ReportState};
use crate::state::AgentMessage;

const OWNER: &str = "workflow-worker";
pub(crate) const WORKER_ADDRESS_PREFIX: &str = "workflow-worker:";
pub(crate) const WORKER_REPORT_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS workflow_worker_reports (launch_key TEXT PRIMARY KEY REFERENCES launches(key) ON DELETE CASCADE, report TEXT NOT NULL);";

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct WorkerEvidence {
    pub started_ms: i64,
    pub idle_since_ms: Option<i64>,
    pub closed: bool,
}

impl WorkerEvidence {
    pub(super) fn new() -> Self {
        Self {
            started_ms: crate::db::retention::now_ms(),
            idle_since_ms: None,
            closed: false,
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
    profile: &str,
    workspace: &str,
    name: &str,
    prompt: &str,
) -> Result<(), String> {
    crate::config::load_agents_config().require_named_run_config(profile)?;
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
            ..crate::launch_service::spawn::SpawnRequest::new(brief)
        },
    };
    execute_request(
        state,
        Authority::Internal,
        request,
        Fault::None,
        false,
        true,
    )
    .await?;
    Ok(())
}

pub(crate) struct WorkerReceipt {
    pub session_id: String,
    pub tuic_session: String,
    pub live: bool,
    pub exited: bool,
    pub not_started: bool,
    pub started_ms: i64,
    pub idle_since_ms: Option<i64>,
    pub report: Option<WorkerReport>,
}

fn report(db: &Connection, key: &str) -> Result<Option<WorkerReport>, String> {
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
        let idle_since_ms = (live
            && crate::automations::completion::agent_settled(state, &record.session_id))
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
            tuic_session: record.session_id.clone(),
            session_id: record.session_id,
            live,
            exited,
            not_started: matches!(record.stage.as_str(), "reserved" | "selected" | "blocked")
                && record.pty_process_id.is_none(),
            started_ms,
            idle_since_ms,
            report,
        }));
    }
}
