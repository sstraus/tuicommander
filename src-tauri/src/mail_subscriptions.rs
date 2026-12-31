//! Durable, independent readers of the common peer-mail insertion stream.
//! Legacy inbox reads and terminal delivery never acknowledge this journal.
use std::path::Path;

use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::state::AgentMessage;

pub(crate) const RETAINED_MESSAGES: i64 = 1000;
const MAX_SUBSCRIPTIONS: i64 = 32;
pub(crate) const WORKFLOW_FILTER: &str = "workflow";

const MATCH_FILTER: &str = "(?3='all' OR (?3='actionable' AND kind!='routine') OR kind=?3 OR (?3 IN ('exit','failure') AND kind='exit_failure'))";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WorkflowMailAcceptance {
    Accepted,
    Duplicate,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WorkflowMailFailure {
    Conflict,
    Storage(String),
}

#[derive(Default)]
pub(crate) struct MailSubscriptions {
    journal: Mutex<Option<Connection>>,
    // A failed append must not be disguised as an empty, successful read.
    append_error: Mutex<Option<String>>,
}

pub(crate) fn open(path: &Path) -> Result<Connection, String> {
    let connection = crate::db::open(&path.join(crate::db::MAIL_DB))?;
    connection.execute_batch("
        PRAGMA synchronous=FULL;
        DROP INDEX IF EXISTS tracked_delegations_deadline;
        DROP INDEX IF EXISTS tracked_delegations_retention;
        DROP TABLE IF EXISTS tracked_delegations;
        CREATE TABLE IF NOT EXISTS mail_heads(recipient TEXT PRIMARY KEY, head INTEGER NOT NULL);
        -- Not a column of mail_heads: older builds insert there by position.
        CREATE TABLE IF NOT EXISTS workflow_reads(recipient TEXT PRIMARY KEY, seq INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS mail_events(
            recipient TEXT NOT NULL, seq INTEGER NOT NULL, id TEXT NOT NULL,
            kind TEXT NOT NULL, body TEXT NOT NULL,
            PRIMARY KEY(recipient,seq), UNIQUE(recipient,id));
        CREATE TABLE IF NOT EXISTS mail_subscriptions(
            recipient TEXT NOT NULL, id TEXT NOT NULL, filter TEXT NOT NULL,
            ack INTEGER NOT NULL DEFAULT 0, offered INTEGER NOT NULL DEFAULT 0, batch_end INTEGER NOT NULL DEFAULT 0, missed INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(recipient,id));
        -- Receipts deliberately have no foreign key to prunable mail rows.
        CREATE TABLE IF NOT EXISTS workflow_mail_receipts(
            run_id TEXT NOT NULL, event_sequence INTEGER NOT NULL,
            recipient TEXT NOT NULL, content_sha256 BLOB NOT NULL,
            PRIMARY KEY(run_id,event_sequence));
    ").map_err(|e| e.to_string())?;
    Ok(connection)
}

fn event_kind(message: &AgentMessage) -> &'static str {
    if !message
        .id
        .starts_with(crate::state::LIFECYCLE_MSG_ID_PREFIX)
        || message.from_name != "tuic"
    {
        return "mail";
    }
    let Ok(payload) = serde_json::from_str::<Value>(&message.content) else {
        return "mail";
    };
    match payload["type"].as_str() {
        Some("state_change") => match payload["state"].as_str() {
            Some("exited") if payload["exit_code"].as_i64().is_some_and(|code| code != 0) => {
                "exit_failure"
            }
            Some("exited") => "exit",
            Some("failed" | "error" | "stalled") => "failure",
            Some("awaiting_input") => "awaiting",
            _ => "routine",
        },
        Some("exit" | "exited") => "exit",
        Some("child_report" | "child_question") => "report",
        Some(
            "failure"
            | "failed"
            | "initial_prompt_timeout"
            | "prompt_delivery_failed"
            | "delivery_failed",
        ) => "failure",
        // Unknown system notices are actionable rather than silently suppressed.
        _ => "mail",
    }
}

impl MailSubscriptions {
    fn with_connection<T>(
        &self,
        path: &Path,
        f: impl FnOnce(&mut Connection) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut guard = self.journal.lock();
        if guard.is_none() {
            *guard = Some(open(path)?);
        }
        f(guard.as_mut().expect("journal opened"))
    }

    pub(crate) fn append(&self, path: &Path, recipient: &str, message: &AgentMessage) {
        if let Err(error) = self.try_append(path, recipient, message) {
            tracing::error!(source="agent_msg", %error, "Durable mail journal append failed");
            *self.append_error.lock() = Some(error);
        }
    }

    /// A caller may acknowledge mail only after the existing journal commits it.
    pub(crate) fn try_append(
        &self,
        path: &Path,
        recipient: &str,
        message: &AgentMessage,
    ) -> Result<(), String> {
        self.with_connection(path, |connection| {
            let tx = connection.transaction().map_err(|e| e.to_string())?;
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM mail_events WHERE recipient=?1 AND id=?2)",
                    params![recipient, message.id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if !exists {
                insert_mail_event(&tx, recipient, message, event_kind(message))?;
            }
            tx.commit().map_err(|e| e.to_string())
        })
    }

    /// Journal-only effect. Pass the key from a persisted workflow intent and
    /// its run's exact verified initiating session, never an alias or a live
    /// route. The caller must render the same content bytes on every retry.
    /// Accepted means committed, not delivered; Duplicate does not imply the
    /// body is still retained. Storage errors are safe to retry with the same inputs.
    pub(crate) fn accept_workflow_event(
        &self,
        path: &Path,
        run_id: &str,
        event_sequence: i64,
        initiating_session: &str,
        content: &str,
    ) -> Result<WorkflowMailAcceptance, WorkflowMailFailure> {
        // Only the caller-controlled content is hashed. Sender and ID are
        // derived here, and the timestamp is assigned once at acceptance.
        let digest = Sha256::digest(content.as_bytes());
        self.with_connection(path, |connection| {
            // Reserve the writer before the receipt read, including with
            // another connection to the same SQLite file.
            let tx = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
            let receipt: Option<(String, Vec<u8>)> = tx
                .query_row(
                    "SELECT recipient, content_sha256 FROM workflow_mail_receipts
                     WHERE run_id=?1 AND event_sequence=?2",
                    params![run_id, event_sequence],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            if let Some((recipient, saved_digest)) = receipt {
                return Ok(
                    if recipient == initiating_session && saved_digest == digest[..] {
                        Ok(WorkflowMailAcceptance::Duplicate)
                    } else {
                        Err(WorkflowMailFailure::Conflict)
                    },
                );
            }
            tx.execute(
                "INSERT INTO workflow_mail_receipts(run_id,event_sequence,recipient,content_sha256)
                 VALUES (?1,?2,?3,?4)",
                params![run_id, event_sequence, initiating_session, &digest[..]],
            )
            .map_err(|e| e.to_string())?;
            let message = AgentMessage {
                id: format!("tuic-workflow-{run_id}:{event_sequence}"),
                from_tuic_session: "tuic".into(),
                from_name: "tuic".into(),
                content: content.into(),
                timestamp: crate::db::retention::now_ms() as u64,
                report: None,
                delivered_via_channel: false,
            };
            initialize_workflow_read(&tx, initiating_session)?;
            insert_mail_event(&tx, initiating_session, &message, WORKFLOW_FILTER)?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(Ok(WorkflowMailAcceptance::Accepted))
        })
        .map_err(WorkflowMailFailure::Storage)?
    }

    pub(crate) fn workflow_messages(
        &self,
        path: &Path,
        recipient: &str,
        id: Option<&str>,
    ) -> Result<Vec<AgentMessage>, String> {
        self.with_connection(path, |connection| {
            initialize_workflow_read(connection, recipient)?;
            let mut query = connection.prepare("SELECT body FROM mail_events WHERE recipient=?1 AND kind='workflow' AND (?2 IS NULL OR id=?2) AND seq>(SELECT seq FROM workflow_reads WHERE recipient=?1) ORDER BY seq").map_err(|e| e.to_string())?;
            let rows = query.query_map(params![recipient, id], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
            rows.map(|row| serde_json::from_str(&row.map_err(|e| e.to_string())?).map_err(|e| e.to_string())).collect()
        })
    }

    pub(crate) fn acknowledge_workflow(
        &self,
        path: &Path,
        recipient: &str,
        ids: &[String],
    ) -> Result<(), String> {
        self.with_connection(path, |connection| {
            connection.execute("UPDATE workflow_reads SET seq=MAX(seq,COALESCE((SELECT MAX(seq) FROM mail_events WHERE recipient=?1 AND kind='workflow' AND id IN (SELECT value FROM json_each(?2))),0)) WHERE recipient=?1", params![recipient, serde_json::to_string(ids).map_err(|e| e.to_string())?]).map_err(|e| e.to_string())?;
            Ok(())
        })
    }

    /// One validation and transaction boundary for every transport.
    #[cfg(test)]
    pub(crate) fn action(&self, path: &Path, recipient: &str, args: &Value) -> Value {
        self.action_with_observation(path, recipient, args).0
    }

    pub(crate) fn action_with_observation(
        &self,
        path: &Path,
        recipient: &str,
        args: &Value,
    ) -> (Value, Vec<String>) {
        if let Some(error) = paging_error(args) {
            return (error, Vec::new());
        }
        let mut observed = Vec::new();
        match self.action_result(path, recipient, args, &mut observed, false) {
            Ok(reply) => (reply, observed),
            Err(error) => (json!({"error":error}), Vec::new()),
        }
    }

    /// Separate authority from the request body: only the verified MCP route can
    /// use a workflow reader, never a general subscription adapter.
    pub(crate) fn workflow_action(&self, path: &Path, recipient: &str, args: &Value) -> Value {
        if let Some(error) = paging_error(args) {
            return error;
        }
        self.action_result(path, recipient, args, &mut Vec::new(), true)
            .unwrap_or_else(|error| json!({"error":error}))
    }

    fn action_result(
        &self,
        path: &Path,
        recipient: &str,
        args: &Value,
        observed: &mut Vec<String>,
        workflow_only: bool,
    ) -> Result<Value, String> {
        let id = args["subscription_id"]
            .as_str()
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 64
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            })
            .ok_or("subscription_id must be 1..64 ASCII letters, digits, underscores or hyphens")?;
        if let Some(error) = self.append_error.lock().as_ref() {
            return Err(format!(
                "Durable mail journal has a failed append; retained mail may be incomplete: {error}"
            ));
        }
        self.with_connection(path, |connection| {
            let tx = connection.transaction().map_err(|e| e.to_string())?;
            let action = args["action"].as_str().unwrap_or("");
            if action == "subscribe" {
                let filter = args.get("filter").map(|v| v.as_str().ok_or("filter must be a string")).transpose()?.unwrap_or("actionable");
                if workflow_only {
                    if filter != WORKFLOW_FILTER { return Err("Managed workflow subscriptions require filter=workflow".into()); }
                } else if !["actionable","all","exit","failure","report"].contains(&filter) { return Err("filter must be actionable, all, exit, failure or report".into()); }
                let existing: Option<String> = tx.query_row("SELECT filter FROM mail_subscriptions WHERE recipient=?1 AND id=?2", params![recipient,id], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
                if let Some(existing) = existing {
                    if existing != filter { return Err("Subscription filter is immutable; use a new subscription_id".into()); }
                } else {
                    let count: i64 = tx.query_row("SELECT COUNT(*) FROM mail_subscriptions WHERE recipient=?1", [recipient], |r| r.get(0)).map_err(|e| e.to_string())?;
                    if count >= MAX_SUBSCRIPTIONS { return Err("Maximum 32 subscriptions per peer; unsubscribe an unused reader".into()); }
                    tx.execute("INSERT INTO mail_subscriptions(recipient,id,filter,ack) VALUES(?1,?2,?3,MAX(0,COALESCE((SELECT head FROM mail_heads WHERE recipient=?1),0)-?4))", params![recipient,id,filter,RETAINED_MESSAGES]).map_err(|e| e.to_string())?;
                }
                tx.commit().map_err(|e| e.to_string())?;
                return Ok(json!({"subscription_id":id,"filter":filter,"retained_messages":RETAINED_MESSAGES,"acknowledgement":"explicit"}));
            }
            let (filter, ack, offered, batch_end, missed): (String,i64,i64,i64,i64) = tx.query_row("SELECT filter,ack,offered,batch_end,missed FROM mail_subscriptions WHERE recipient=?1 AND id=?2", params![recipient,id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional().map_err(|e| e.to_string())?.ok_or("Unknown subscription_id; call subscribe first")?;
            if workflow_only != (filter == WORKFLOW_FILTER) {
                return Err("Unknown subscription_id for this mail scope".into());
            }
            if action == "unsubscribe" {
                tx.execute("DELETE FROM mail_subscriptions WHERE recipient=?1 AND id=?2", params![recipient,id]).map_err(|e| e.to_string())?;
                tx.commit().map_err(|e| e.to_string())?;
                return Ok(json!({"subscription_id":id,"removed":true}));
            }
            if action == "ack" {
                let cursor = args["cursor"].as_i64().filter(|cursor| *cursor >= 0).ok_or("ack requires a nonnegative integer cursor")?;
                if cursor > offered || (cursor > ack && cursor != offered) { return Err("cursor must equal a returned subscription batch cursor".into()); }
                let ids = {
                    let mut statement = tx.prepare(&format!("SELECT id FROM mail_events WHERE recipient=?1 AND seq>?2 AND seq<=?4 AND {MATCH_FILTER} ORDER BY seq")).map_err(|e| e.to_string())?;
                    statement.query_map(params![recipient,ack,filter,cursor], |row| row.get::<_,String>(0))
                        .map_err(|e| e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e| e.to_string())?
                };
                // DEFERRED (2026-10-18) — a delayed ACK below the retention floor
                // leaves conservative loss accounting until a later gap ACK.
                // Exact subtraction needs retained per-eviction filter metadata;
                // the accepted contract permits overcounting in this window.
                tx.execute("UPDATE mail_subscriptions SET ack=MAX(ack,?3), batch_end=CASE WHEN ?3>=batch_end THEN 0 ELSE batch_end END, missed=CASE WHEN ?3>=MAX(0,COALESCE((SELECT head FROM mail_heads WHERE recipient=?1),0)-?4) THEN 0 ELSE missed END WHERE recipient=?1 AND id=?2", params![recipient,id,cursor,RETAINED_MESSAGES]).map_err(|e| e.to_string())?;
                tx.commit().map_err(|e| e.to_string())?;
                if !workflow_only { *observed = ids; }
                return Ok(json!({"subscription_id":id,"cursor":cursor.max(ack),"acknowledged":true}));
            }
            if !["inbox","wait"].contains(&action) { return Err("Unsupported subscription action".into()); }
            if args.get("since").is_some() { return Err("Subscriptions use explicit ack, not the legacy since cursor".into()); }
            let limit = match args.get("limit") {
                None => 100,
                Some(v) => v.as_i64().filter(|n| (1..=100).contains(n)).ok_or("limit must be an integer in 1..100")?,
            };
            // A pending batch keeps its original range even if a retry changes limit.
            let limit = if batch_end > ack { 100 } else { limit };
            let head: i64 = tx.query_row("SELECT head FROM mail_heads WHERE recipient=?1", [recipient], |r| r.get(0)).optional().map_err(|e| e.to_string())?.unwrap_or(0);
            let floor = head.saturating_sub(RETAINED_MESSAGES).max(0);
            // Freeze an unacknowledged batch, including across new arrivals and reconnects.
            let read_head = if batch_end > ack { batch_end.max(floor).min(head) } else { head };
            let mut rows: Vec<(i64,Value)> = {
                let mut statement = tx.prepare(&format!("SELECT seq,body FROM mail_events WHERE recipient=?1 AND seq>?2 AND seq<=?5 AND {MATCH_FILTER} ORDER BY seq LIMIT ?4")).map_err(|e| e.to_string())?;
                let mapped = statement.query_map(params![recipient, ack.max(floor),filter,limit+1,read_head], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).map_err(|e| e.to_string())?;
                let mut rows=Vec::new();
                for row in mapped { let (seq,body)=row.map_err(|e| e.to_string())?; rows.push((seq,serde_json::from_str(&body).map_err(|e| e.to_string())?)); }
                rows
            };
            let page_more = rows.len() as i64 > limit;
            if page_more { rows.pop(); }
            let cursor = if page_more { rows.last().map_or(ack.max(floor), |row| row.0) } else { read_head.max(ack) };
            let has_more: bool = tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM mail_events WHERE recipient=?1 AND seq>?2 AND {MATCH_FILTER})"), params![recipient,cursor,filter], |r| r.get(0)).map_err(|e| e.to_string())?;
            tx.execute("UPDATE mail_subscriptions SET offered=MAX(offered,?3), batch_end=CASE WHEN ?4 THEN ?3 ELSE batch_end END WHERE recipient=?1 AND id=?2", params![recipient,id,cursor,!rows.is_empty() || missed>0]).map_err(|e| e.to_string())?;
            let mut messages: Vec<_> = rows.into_iter().map(|(_,message)| message).collect();
            tx.commit().map_err(|e| e.to_string())?;
            crate::mcp_http::mcp_transport_peer::mark_bot_senders(&mut messages);
            Ok(json!({"subscription_id":id,"messages":messages,"count":messages.len(),"cursor":cursor,"acknowledged_cursor":ack,"missed_count":missed,"has_more":has_more}))
        })
    }
}

/// A missing position starts at the present head. It never stays past the head,
/// which restarts after the cleanup of a dead recipient.
fn initialize_workflow_read(connection: &Connection, recipient: &str) -> Result<(), String> {
    connection.execute("INSERT INTO workflow_reads VALUES(?1,COALESCE((SELECT head FROM mail_heads WHERE recipient=?1),0)) ON CONFLICT(recipient) DO UPDATE SET seq=MIN(seq,excluded.seq)", [recipient]).map_err(|e| e.to_string())?;
    Ok(())
}

// Shared insertion preserves cursor, loss accounting, and retention for both paths.
fn insert_mail_event(
    tx: &Transaction<'_>,
    recipient: &str,
    message: &AgentMessage,
    kind: &str,
) -> Result<(), String> {
    tx.execute(
        "INSERT INTO mail_heads VALUES(?1,1) ON CONFLICT(recipient) DO UPDATE SET head=head+1",
        [recipient],
    )
    .map_err(|e| e.to_string())?;
    let head: i64 = tx
        .query_row(
            "SELECT head FROM mail_heads WHERE recipient=?1",
            [recipient],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let body = serde_json::to_string(message).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO mail_events VALUES(?1,?2,?3,?4,?5)",
        params![recipient, head, message.id, kind, body],
    )
    .map_err(|e| e.to_string())?;
    let floor = head.saturating_sub(RETAINED_MESSAGES).max(0);
    let eviction_filter = MATCH_FILTER.replace("?3", "mail_subscriptions.filter");
    tx.execute(&format!("UPDATE mail_subscriptions SET missed=missed+(SELECT COUNT(*) FROM mail_events WHERE recipient=?1 AND seq<=?2 AND seq>mail_subscriptions.ack AND {eviction_filter}) WHERE recipient=?1"), params![recipient, floor]).map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM mail_events WHERE recipient=?1 AND seq<=?2",
        params![recipient, floor],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Subscription cursors are not tokens for the legacy byte pager.
pub(crate) fn paging_error(args: &Value) -> Option<Value> {
    (args.get("subscription_id").is_some()
        && (args.get("byte_budget").is_some() || args.get("continuation").is_some()))
    .then(|| json!({"error":"subscription_byte_budget_unsupported", "effect":"not_started",
        "alternative":"Use the bounded subscription batch and explicit ack; byte paging is legacy inbox only."}))
}

/// The durable row was accepted (now or on an earlier attempt). This is not
/// evidence that the recipient read it or that an agent turn started.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WorkflowMailWake {
    InboxOnly,
    WakeRouted,
    WakeUnknown,
}

/// Accept and attempt a one-shot wake for the persisted, verified recipient.
/// Call off the async executor: SQLite and a managed PTY write may block.
/// A retry cannot tell whether the previous caller got as far as the wake.
pub(crate) fn accept_and_wake_workflow_event(
    state: &crate::AppState,
    run_id: &str,
    event_sequence: i64,
    recipient: &str,
    content: &str,
) -> Result<WorkflowMailWake, WorkflowMailFailure> {
    let acceptance = state.mail_subscriptions.accept_workflow_event(
        &state.data_dir,
        run_id,
        event_sequence,
        recipient,
        content,
    )?;
    // Also on a duplicate: an earlier attempt can commit the row and then fail here.
    if state.live_pty_for_peer(recipient).is_none() {
        state
            .recover_workflow_inbox(
                recipient,
                Some(&format!("tuic-workflow-{run_id}:{event_sequence}")),
            )
            .map_err(WorkflowMailFailure::Storage)?;
    }
    match acceptance {
        WorkflowMailAcceptance::Accepted => {
            // Wake durable subscription waits on the same exact key. The
            // signal is a read hint, not proof that a waiter received mail.
            state.notify_mail_subscription_change(recipient);
            Ok(crate::pty::wake_workflow_mail(state, recipient))
        }
        WorkflowMailAcceptance::Duplicate => Ok(WorkflowMailWake::WakeUnknown),
    }
}

/// Transport adapters share validation, acknowledgement and notification.
pub(crate) fn action(state: &crate::AppState, peer: &str, args: &Value) -> Value {
    let reply = state.apply_mail_subscription_action(peer, args);
    if reply.get("error").is_none()
        && matches!(args["action"].as_str(), Some("ack" | "unsubscribe"))
    {
        state.notify_mail_subscription_change(peer);
    }
    reply
}

pub(crate) async fn read(
    state: &std::sync::Arc<crate::AppState>,
    peer: &str,
    args: &Value,
) -> Value {
    let state = state.clone();
    let peer = peer.to_owned();
    let args = args.clone();
    tokio::task::spawn_blocking(move || action(&state, &peer, &args))
        .await
        .unwrap_or_else(|error| json!({"error":format!("Mail subscription read failed: {error}")}))
}

pub(crate) fn pending(batch: &Value) -> bool {
    batch["count"].as_u64().unwrap_or(0) > 0 || batch["missed_count"].as_u64().unwrap_or(0) > 0
}

pub(crate) async fn wait(
    state: &std::sync::Arc<crate::AppState>,
    peer: &str,
    args: &Value,
    timeout_ms: u64,
) -> Value {
    // Subscribe before the snapshot: an insert between the read and sleep cannot be lost.
    let mut changes = state.subscribe_agent_inbox(peer);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        let mut batch = read(state, peer, args).await;
        if batch.get("error").is_some() {
            return batch;
        }
        if pending(&batch) {
            batch["met"] = json!(true);
            batch["timed_out"] = json!(false);
            return batch;
        }
        if !matches!(
            tokio::time::timeout_at(deadline, changes.changed()).await,
            Ok(Ok(()))
        ) {
            // Read once more so an insertion at the deadline is not misreported.
            let mut batch = read(state, peer, args).await;
            if batch.get("error").is_some() {
                return batch;
            }
            let met = pending(&batch);
            batch["met"] = json!(met);
            batch["timed_out"] = json!(!met);
            return batch;
        }
    }
}

#[cfg(test)]
#[path = "mail_subscriptions_tests.rs"]
mod tests;
