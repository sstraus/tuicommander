//! Durable state for the local tracked-mail pilot. The host supplies authenticated
//! stable identities and timestamps; this module neither authenticates the caller
//! nor delivers mail. Idle/exit are advisory, not reducer inputs. A report is an
//! accepted receipt, not verification of its contents or authority to act on it.
//!
//! The transport handles replies in production. Creation, delivery claims,
//! deadline scans and retention only have callers in the pilot tests.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use uuid::Uuid;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS tracked_delegations (
        request_id TEXT PRIMARY KEY NOT NULL,
        requester TEXT NOT NULL,
        idempotency_key TEXT NOT NULL,
        record TEXT NOT NULL,
        next_deadline_ms INTEGER,
        terminal_activity_ms INTEGER,
        UNIQUE (requester, idempotency_key)
    );
    CREATE INDEX IF NOT EXISTS tracked_delegations_deadline
        ON tracked_delegations(next_deadline_ms) WHERE next_deadline_ms IS NOT NULL;
    CREATE INDEX IF NOT EXISTS tracked_delegations_retention
        ON tracked_delegations(terminal_activity_ms) WHERE terminal_activity_ms IS NOT NULL;
";

#[derive(Debug)]
pub(crate) enum Error {
    Sql(rusqlite::Error),
    Record(serde_json::Error),
    InvalidInput,
    Conflict,
    NotFound,
    NotClaimed,
    Closed,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sql(err) => write!(f, "tracked delegation database: {err}"),
            Self::Record(err) => write!(f, "tracked delegation record: {err}"),
            Self::InvalidInput => f.write_str("invalid tracked delegation input"),
            Self::Conflict => f.write_str("tracked delegation key reused with different content"),
            Self::NotFound => f.write_str("no matching tracked delegation attempt"),
            Self::NotClaimed => f.write_str("tracked delivery intent was not claimed"),
            Self::Closed => f.write_str("tracked delegation is closed"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sql(err)
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Self::Record(err)
    }
}

pub(crate) type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DeadlinePolicy {
    Block,
    /// The reminder window is anchored to the original deadline, not the timer tick.
    RemindOnce {
        grace_ms: i64,
    },
}

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct NewAttempt<'a> {
    pub idempotency_key: &'a str,
    pub target: &'a str,
    pub message: &'a str,
    pub expected_report: &'a str,
    pub policy: DeadlinePolicy,
    pub deadline_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Handle {
    pub request_id: String,
    pub attempt_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IntentKind {
    #[cfg(test)]
    Send,
    Reminder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DeliveryState {
    Pending,
    /// Claimed before the transport call. A crash here leaves delivery uncertain;
    /// the existing mail journal does not guarantee idempotent cross-store replay.
    Uncertain,
    /// Inbox acceptance, not pickup or completion.
    Accepted,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Intent {
    pub id: String,
    pub created_at_ms: i64,
    pub state: DeliveryState,
}

impl Intent {
    fn pending(handle: &Handle, kind: IntentKind, now_ms: i64) -> Self {
        let suffix = match kind {
            #[cfg(test)]
            IntentKind::Send => "send",
            IntentKind::Reminder => "reminder",
        };
        Self {
            id: format!("{}:{suffix}", handle.attempt_id),
            created_at_ms: now_ms,
            state: DeliveryState::Pending,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Status {
    AwaitingReport,
    Reported { at_ms: i64 },
    BlockedDeadline { at_ms: i64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Receipt {
    pub id: String,
    pub text: String,
    pub received_at_ms: i64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Reply<'a> {
    Question(&'a str),
    Report(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReceiptOutcome {
    QuestionRecorded,
    /// Only this outcome represents a new on-time report; duplicates must not wake again.
    ReportRecorded,
    LateReportRecorded,
    Duplicate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Attempt {
    pub handle: Handle,
    pub requester: String,
    pub target: String,
    pub message: String,
    pub expected_report: String,
    pub policy: DeadlinePolicy,
    pub created_at_ms: i64,
    pub deadline_ms: i64,
    pub status: Status,
    pub send: Intent,
    pub reminder: Option<Intent>,
    pub question: Option<Receipt>,
    pub report: Option<Receipt>,
    pub late_report: Option<Receipt>,
}

impl Attempt {
    /// For reminder policy, do not schedule a reminder until there is inbox
    /// acceptance or an authenticated question. Recompute after either arrives.
    pub(crate) fn next_deadline_ms(&self) -> Option<i64> {
        (self.status == Status::AwaitingReport).then(|| {
            if self.reminder.is_none()
                && (self.send.state == DeliveryState::Accepted || self.question.is_some())
            {
                self.deadline_ms
            } else {
                self.final_deadline_ms()
            }
        })
    }

    fn final_deadline_ms(&self) -> i64 {
        match self.policy {
            DeadlinePolicy::Block => self.deadline_ms,
            // Validated with checked_add at creation.
            DeadlinePolicy::RemindOnce { grace_ms } => self.deadline_ms + grace_ms,
        }
    }

    #[cfg(test)]
    fn intent_mut(&mut self, kind: IntentKind) -> Option<&mut Intent> {
        match kind {
            IntentKind::Send => Some(&mut self.send),
            IntentKind::Reminder => self.reminder.as_mut(),
        }
    }

    fn settle(&mut self, status: Status) {
        self.status = status;
        for intent in std::iter::once(&mut self.send).chain(self.reminder.iter_mut()) {
            if intent.state == DeliveryState::Pending {
                intent.state = DeliveryState::Cancelled;
            }
        }
    }

    fn terminal_activity_ms(&self) -> Option<i64> {
        match self.status {
            Status::AwaitingReport => None,
            Status::Reported { at_ms } | Status::BlockedDeadline { at_ms } => Some(
                self.late_report
                    .as_ref()
                    .map_or(at_ms, |late| at_ms.max(late.received_at_ms)),
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeadlineOutcome {
    Unchanged,
    ReminderQueued,
    Blocked,
}

pub(crate) fn initialize(conn: &Connection) -> Result<()> {
    Ok(conn.execute_batch(SCHEMA)?)
}

#[cfg(test)]
pub(crate) fn create(
    conn: &mut Connection,
    requester: &str,
    input: NewAttempt<'_>,
    now_ms: i64,
) -> Result<Attempt> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing: Option<String> = tx
        .query_row(
            "SELECT record FROM tracked_delegations WHERE requester=?1 AND idempotency_key=?2",
            params![requester, input.idempotency_key],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(record) = existing {
        let attempt: Attempt = serde_json::from_str(&record)?;
        if attempt.target != input.target
            || attempt.message != input.message
            || attempt.expected_report != input.expected_report
            || attempt.policy != input.policy
            || attempt.deadline_ms != input.deadline_ms
        {
            return Err(Error::Conflict);
        }
        tx.commit()?;
        return Ok(attempt);
    }
    if [
        requester,
        input.idempotency_key,
        input.target,
        input.message,
        input.expected_report,
    ]
    .iter()
    .any(|value| value.trim().is_empty())
        || now_ms < 0
        || input.deadline_ms <= now_ms
        || matches!(input.policy, DeadlinePolicy::RemindOnce { grace_ms }
            if grace_ms <= 0 || input.deadline_ms.checked_add(grace_ms).is_none())
    {
        return Err(Error::InvalidInput);
    }
    let handle = Handle {
        request_id: Uuid::new_v4().to_string(),
        attempt_id: Uuid::new_v4().to_string(),
    };
    let send = Intent::pending(&handle, IntentKind::Send, now_ms);
    let attempt = Attempt {
        handle,
        requester: requester.to_owned(),
        target: input.target.to_owned(),
        message: input.message.to_owned(),
        expected_report: input.expected_report.to_owned(),
        policy: input.policy,
        created_at_ms: now_ms,
        deadline_ms: input.deadline_ms,
        status: Status::AwaitingReport,
        send,
        reminder: None,
        question: None,
        report: None,
        late_report: None,
    };
    tx.execute(
        "INSERT INTO tracked_delegations
            (request_id, requester, idempotency_key, record, next_deadline_ms)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            attempt.handle.request_id,
            requester,
            input.idempotency_key,
            serde_json::to_string(&attempt)?,
            attempt.next_deadline_ms(),
        ],
    )?;
    tx.commit()?;
    Ok(attempt)
}

fn load(conn: &Connection, handle: &Handle) -> Result<Option<Attempt>> {
    let record: Option<String> = conn
        .query_row(
            "SELECT record FROM tracked_delegations WHERE request_id=?1",
            [&handle.request_id],
            |r| r.get(0),
        )
        .optional()?;
    let attempt: Option<Attempt> = record.as_deref().map(serde_json::from_str).transpose()?;
    Ok(attempt.filter(|a| a.handle.attempt_id == handle.attempt_id))
}

#[cfg(test)]
pub(crate) fn inspect(
    conn: &Connection,
    requester: &str,
    handle: &Handle,
) -> Result<Option<Attempt>> {
    Ok(load(conn, handle)?.filter(|a| a.requester == requester))
}

/// Resolve the reply destination only for the host-bound recipient of this attempt.
pub(crate) fn reply_destination(
    conn: &Connection,
    recipient: &str,
    handle: &Handle,
) -> Result<String> {
    load(conn, handle)?
        .filter(|attempt| attempt.target == recipient)
        .map(|attempt| attempt.requester)
        .ok_or(Error::NotFound)
}

/// Host-only boot recovery: open attempts, including pending or uncertain intents.
/// Callers must not expose this unscoped result to peers.
#[cfg(test)]
pub(crate) fn open_attempts(conn: &Connection) -> Result<Vec<Attempt>> {
    let mut query = conn.prepare(
        "SELECT record FROM tracked_delegations WHERE next_deadline_ms IS NOT NULL
         ORDER BY next_deadline_ms, request_id",
    )?;
    let records = query.query_map([], |r| r.get::<_, String>(0))?;
    records
        .map(|record| Ok(serde_json::from_str(&record?)?))
        .collect()
}

fn mutate<T>(
    conn: &mut Connection,
    handle: &Handle,
    change: impl FnOnce(&mut Attempt) -> Result<T>,
) -> Result<(T, Attempt)> {
    // Serialize all reducers across connections. Never hold this transaction
    // while performing a transport call or notifying a coordinator.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut attempt = load(&tx, handle)?.ok_or(Error::NotFound)?;
    let before = attempt.clone();
    let outcome = change(&mut attempt)?;
    if attempt != before {
        tx.execute(
            "UPDATE tracked_delegations SET record=?2, next_deadline_ms=?3,
             terminal_activity_ms=?4 WHERE request_id=?1",
            params![
                handle.request_id,
                serde_json::to_string(&attempt)?,
                attempt.next_deadline_ms(),
                attempt.terminal_activity_ms(),
            ],
        )?;
    }
    tx.commit()?;
    Ok((outcome, attempt))
}

fn apply_deadline(attempt: &mut Attempt, now_ms: i64) -> DeadlineOutcome {
    if attempt.next_deadline_ms().is_none_or(|due| now_ms < due) {
        return DeadlineOutcome::Unchanged;
    }
    if now_ms < attempt.final_deadline_ms() {
        attempt.reminder = Some(Intent::pending(
            &attempt.handle,
            IntentKind::Reminder,
            now_ms,
        ));
        DeadlineOutcome::ReminderQueued
    } else {
        attempt.settle(Status::BlockedDeadline { at_ms: now_ms });
        DeadlineOutcome::Blocked
    }
}

/// Timers are idempotent; a missed reminder window does not generate stale mail.
#[cfg(test)]
pub(crate) fn observe_deadline(
    conn: &mut Connection,
    requester: &str,
    handle: &Handle,
    now_ms: i64,
) -> Result<DeadlineOutcome> {
    let (outcome, _) = mutate(conn, handle, |attempt| {
        if attempt.requester != requester {
            return Err(Error::NotFound);
        }
        Ok(apply_deadline(attempt, now_ms))
    })?;
    Ok(outcome)
}

/// Return the committed attempt snapshot only to the caller who won the claim.
/// After claiming, the caller may make one safe, non-interrupting delivery call;
/// if acceptance cannot be established, leave the intent uncertain. Do not resend it.
#[cfg(test)]
pub(crate) fn claim_intent(
    conn: &mut Connection,
    requester: &str,
    handle: &Handle,
    kind: IntentKind,
    now_ms: i64,
) -> Result<Option<Attempt>> {
    let (claimed, attempt) = mutate(conn, handle, |attempt| {
        if attempt.requester != requester {
            return Err(Error::NotFound);
        }
        let expires_at_ms = match kind {
            IntentKind::Send => attempt.deadline_ms,
            IntentKind::Reminder => attempt.final_deadline_ms(),
        };
        if now_ms >= expires_at_ms {
            return Ok(false);
        }
        if let Some(intent) = attempt.intent_mut(kind)
            && intent.state == DeliveryState::Pending
            && now_ms >= intent.created_at_ms
        {
            intent.state = DeliveryState::Uncertain;
            return Ok(true);
        }
        Ok(false)
    })?;
    Ok(claimed.then_some(attempt))
}

/// Record positive transport evidence (even if settlement raced with the call).
/// This does not change the attempt verdict or give the recipient any authority.
#[cfg(test)]
pub(crate) fn acknowledge_intent(
    conn: &mut Connection,
    requester: &str,
    handle: &Handle,
    kind: IntentKind,
) -> Result<()> {
    mutate(conn, handle, |attempt| {
        if attempt.requester != requester {
            return Err(Error::NotFound);
        }
        let intent = attempt.intent_mut(kind).ok_or(Error::NotClaimed)?;
        match intent.state {
            DeliveryState::Uncertain | DeliveryState::Accepted => {
                intent.state = DeliveryState::Accepted;
                Ok(())
            }
            DeliveryState::Pending | DeliveryState::Cancelled => Err(Error::NotClaimed),
        }
    })?;
    Ok(())
}

/// `recipient` must be the caller's host-bound stable identity, not a body field.
/// `now_ms` is host receipt time, not a timestamp supplied by the recipient.
/// One question and one report per attempt; exact receipt replays are idempotent.
pub(crate) fn receive(
    conn: &mut Connection,
    recipient: &str,
    handle: &Handle,
    receipt_id: &str,
    reply: Reply<'_>,
    now_ms: i64,
) -> Result<ReceiptOutcome> {
    let (result, _) = mutate(conn, handle, |attempt| {
        if attempt.target != recipient {
            return Err(Error::NotFound);
        }
        let (question, text) = match reply {
            Reply::Question(text) => (true, text),
            Reply::Report(text) => (false, text),
        };
        if receipt_id.trim().is_empty() || text.trim().is_empty() || now_ms < attempt.created_at_ms
        {
            return Err(Error::InvalidInput);
        }
        let previous = if question {
            &attempt.question
        } else {
            if attempt
                .question
                .as_ref()
                .is_some_and(|r| r.id == receipt_id)
            {
                return Err(Error::Conflict);
            }
            if attempt.report.is_some() {
                &attempt.report
            } else {
                &attempt.late_report
            }
        };
        if let Some(previous) = previous {
            return if previous.id == receipt_id && previous.text == text {
                Ok(Ok(ReceiptOutcome::Duplicate))
            } else {
                Err(Error::Conflict)
            };
        }
        if [attempt.report.as_ref(), attempt.late_report.as_ref()]
            .into_iter()
            .flatten()
            .any(|r| r.id == receipt_id)
        {
            return Err(Error::Conflict);
        }
        if !matches!(
            attempt.send.state,
            DeliveryState::Uncertain | DeliveryState::Accepted
        ) {
            return Err(Error::NotClaimed);
        }
        // Enforce the final bound even if the host timer has not fired.
        // Only the timer creates reminder intent; replies never dispatch or grant approval.
        if now_ms >= attempt.final_deadline_ms() {
            apply_deadline(attempt, now_ms);
        }
        let receipt = Receipt {
            id: receipt_id.to_owned(),
            text: text.to_owned(),
            received_at_ms: now_ms,
        };
        match (attempt.status, question) {
            (Status::AwaitingReport, true) => {
                attempt.question = Some(receipt);
                Ok(Ok(ReceiptOutcome::QuestionRecorded))
            }
            (Status::AwaitingReport, false) => {
                attempt.report = Some(receipt);
                attempt.settle(Status::Reported { at_ms: now_ms });
                Ok(Ok(ReceiptOutcome::ReportRecorded))
            }
            (Status::BlockedDeadline { .. }, false) => {
                attempt.late_report = Some(receipt);
                Ok(Ok(ReceiptOutcome::LateReportRecorded))
            }
            // Commit any deadline decision made above, then reject the question.
            _ => Ok(Err(Error::Closed)),
        }
    })?;
    result
}

/// Host retention. Pass the shared store's cutoff; open attempts are never pruned.
/// This bounds both receipt visibility and the requester-key replay horizon.
#[cfg(test)]
pub(crate) fn prune_closed(conn: &Connection, before_ms: i64) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM tracked_delegations WHERE terminal_activity_ms < ?1",
        [before_ms],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Barrier, thread};

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        initialize(&conn).unwrap();
        conn
    }

    fn input(policy: DeadlinePolicy) -> NewAttempt<'static> {
        NewAttempt {
            idempotency_key: "operation-1",
            target: "worker",
            message: "Inspect ownership",
            expected_report: "Ownership receipts",
            policy,
            deadline_ms: 100,
        }
    }

    fn accepted(conn: &mut Connection, handle: &Handle) {
        assert!(
            claim_intent(conn, "owner", handle, IntentKind::Send, 20)
                .unwrap()
                .is_some()
        );
        acknowledge_intent(conn, "owner", handle, IntentKind::Send).unwrap();
    }

    #[test]
    fn replays_immutable_input_only_within_requester_scope() {
        let mut conn = db();
        let spec = input(DeadlinePolicy::Block);
        let first = create(&mut conn, "owner", spec, 10).unwrap();
        assert_eq!(first, create(&mut conn, "owner", spec, 150).unwrap());
        assert_eq!(first.send.state, DeliveryState::Pending);
        for changed in [
            NewAttempt {
                target: "other",
                ..spec
            },
            NewAttempt {
                message: "new message",
                ..spec
            },
            NewAttempt {
                expected_report: "other evidence",
                ..spec
            },
            NewAttempt {
                deadline_ms: 110,
                ..spec
            },
            NewAttempt {
                policy: DeadlinePolicy::RemindOnce { grace_ms: 20 },
                ..spec
            },
        ] {
            assert!(matches!(
                create(&mut conn, "owner", changed, 10),
                Err(Error::Conflict)
            ));
        }
        let second = create(&mut conn, "other owner", spec, 10).unwrap();
        assert_ne!(first.handle, second.handle);
        assert_eq!(open_attempts(&conn).unwrap().len(), 2);
    }

    #[test]
    fn binds_receipts_to_target_request_and_attempt_and_deduplicates() {
        let mut conn = db();
        let first = create(&mut conn, "owner", input(DeadlinePolicy::Block), 10).unwrap();
        let other = create(&mut conn, "other owner", input(DeadlinePolicy::Block), 10).unwrap();
        let handle = &first.handle;
        let stale = Handle {
            request_id: handle.request_id.clone(),
            attempt_id: other.handle.attempt_id,
        };
        assert_eq!(inspect(&conn, "worker", handle).unwrap(), None);
        assert!(matches!(
            observe_deadline(&mut conn, "worker", handle, 100),
            Err(Error::NotFound)
        ));
        for (actor, bound) in [("owner", handle), ("worker", &stale)] {
            assert!(matches!(
                receive(
                    &mut conn,
                    actor,
                    bound,
                    "q",
                    Reply::Question("Which repo?"),
                    30
                ),
                Err(Error::NotFound)
            ));
            assert!(matches!(
                receive(
                    &mut conn,
                    actor,
                    bound,
                    "r",
                    Reply::Report("Ownership"),
                    100
                ),
                Err(Error::NotFound)
            ));
        }
        assert_eq!(
            inspect(&conn, "owner", handle).unwrap(),
            Some(first.clone())
        );
        accepted(&mut conn, handle);
        assert_eq!(
            receive(
                &mut conn,
                "worker",
                handle,
                "q",
                Reply::Question("Which repo?"),
                30
            )
            .unwrap(),
            ReceiptOutcome::QuestionRecorded
        );
        assert_eq!(
            inspect(&conn, "owner", handle).unwrap().unwrap().status,
            Status::AwaitingReport
        );
        assert_eq!(
            receive(
                &mut conn,
                "worker",
                handle,
                "q",
                Reply::Question("Which repo?"),
                31
            )
            .unwrap(),
            ReceiptOutcome::Duplicate
        );
        assert!(matches!(
            receive(
                &mut conn,
                "worker",
                handle,
                "q",
                Reply::Report("Ownership"),
                32
            ),
            Err(Error::Conflict)
        ));
        assert_eq!(
            receive(
                &mut conn,
                "worker",
                handle,
                "r",
                Reply::Report("Ownership"),
                40
            )
            .unwrap(),
            ReceiptOutcome::ReportRecorded
        );
        assert_eq!(
            receive(
                &mut conn,
                "worker",
                handle,
                "r",
                Reply::Report("Ownership"),
                110
            )
            .unwrap(),
            ReceiptOutcome::Duplicate
        );
        assert!(matches!(
            receive(
                &mut conn,
                "worker",
                handle,
                "r",
                Reply::Report("Revised ownership"),
                110
            ),
            Err(Error::Conflict)
        ));
        assert_eq!(
            observe_deadline(&mut conn, "owner", handle, 150).unwrap(),
            DeadlineOutcome::Unchanged
        );
        let loaded = inspect(&conn, "owner", handle).unwrap().unwrap();
        assert_eq!(loaded.status, Status::Reported { at_ms: 40 });
        assert_eq!(loaded.report.unwrap().text, "Ownership");
        assert!(loaded.late_report.is_none());
    }

    #[test]
    fn recovers_pending_and_uncertain_intent_without_blind_resend() {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = dir.path().join("tuic.sqlite3");
        let mut conn = Connection::open(&path).unwrap();
        initialize(&conn).unwrap();
        let first = create(&mut conn, "owner", input(DeadlinePolicy::Block), 10).unwrap();
        drop(conn);

        let mut conn = Connection::open(&path).unwrap();
        initialize(&conn).unwrap();
        assert_eq!(open_attempts(&conn).unwrap(), vec![first.clone()]);
        assert!(matches!(
            acknowledge_intent(&mut conn, "owner", &first.handle, IntentKind::Send),
            Err(Error::NotClaimed)
        ));
        assert!(matches!(
            claim_intent(&mut conn, "worker", &first.handle, IntentKind::Send, 20),
            Err(Error::NotFound)
        ));
        assert_eq!(
            claim_intent(&mut conn, "owner", &first.handle, IntentKind::Send, 20)
                .unwrap()
                .unwrap()
                .send
                .state,
            DeliveryState::Uncertain
        );
        drop(conn);

        let mut conn = Connection::open(&path).unwrap();
        let restarted = inspect(&conn, "owner", &first.handle).unwrap().unwrap();
        assert_eq!(restarted.send.id, first.send.id);
        assert_eq!(restarted.send.state, DeliveryState::Uncertain);
        assert!(
            claim_intent(&mut conn, "owner", &first.handle, IntentKind::Send, 30)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            observe_deadline(&mut conn, "owner", &first.handle, 100).unwrap(),
            DeadlineOutcome::Blocked
        );
        assert_eq!(
            receive(
                &mut conn,
                "worker",
                &first.handle,
                "r",
                Reply::Report("Late evidence"),
                110
            )
            .unwrap(),
            ReceiptOutcome::LateReportRecorded
        );
        drop(conn);

        let conn = Connection::open(&path).unwrap();
        let settled = inspect(&conn, "owner", &first.handle).unwrap().unwrap();
        assert_eq!(settled.status, Status::BlockedDeadline { at_ms: 100 });
        assert_eq!(settled.late_report.unwrap().text, "Late evidence");
        assert_eq!(open_attempts(&conn).unwrap(), [] as [Attempt; 0]);
        assert_eq!(prune_closed(&conn, 110).unwrap(), 0);
        assert_eq!(prune_closed(&conn, 111).unwrap(), 1);
    }

    #[test]
    fn queues_one_reminder_and_cancels_unsent_intent_when_report_wins() {
        let mut conn = db();
        let handle = create(
            &mut conn,
            "owner",
            input(DeadlinePolicy::RemindOnce { grace_ms: 20 }),
            10,
        )
        .unwrap()
        .handle;
        assert!(
            claim_intent(&mut conn, "owner", &handle, IntentKind::Send, 20)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            observe_deadline(&mut conn, "owner", &handle, 100).unwrap(),
            DeadlineOutcome::Unchanged
        );
        assert_eq!(
            receive(
                &mut conn,
                "worker",
                &handle,
                "q",
                Reply::Question("Which repo?"),
                102
            )
            .unwrap(),
            ReceiptOutcome::QuestionRecorded
        );
        assert_eq!(
            observe_deadline(&mut conn, "owner", &handle, 105).unwrap(),
            DeadlineOutcome::ReminderQueued
        );
        assert_eq!(
            observe_deadline(&mut conn, "owner", &handle, 110).unwrap(),
            DeadlineOutcome::Unchanged
        );
        let waiting = inspect(&conn, "owner", &handle).unwrap().unwrap();
        assert_eq!(waiting.next_deadline_ms(), Some(120));
        let reminder = waiting.reminder.unwrap();
        assert_eq!(reminder.created_at_ms, 105);
        assert_eq!(
            receive(
                &mut conn,
                "worker",
                &handle,
                "r",
                Reply::Report("Ownership"),
                119
            )
            .unwrap(),
            ReceiptOutcome::ReportRecorded
        );
        assert!(
            claim_intent(&mut conn, "owner", &handle, IntentKind::Reminder, 119)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            inspect(&conn, "owner", &handle)
                .unwrap()
                .unwrap()
                .reminder
                .unwrap(),
            Intent {
                state: DeliveryState::Cancelled,
                ..reminder
            }
        );
        assert_eq!(
            observe_deadline(&mut conn, "owner", &handle, 120).unwrap(),
            DeadlineOutcome::Unchanged
        );
    }

    #[test]
    fn hard_deadline_blocks_in_either_order_and_keeps_late_report_separate() {
        for timer_first in [true, false] {
            let mut conn = db();
            let handle = create(
                &mut conn,
                "owner",
                input(DeadlinePolicy::RemindOnce { grace_ms: 20 }),
                10,
            )
            .unwrap()
            .handle;
            accepted(&mut conn, &handle);
            if timer_first {
                assert_eq!(
                    observe_deadline(&mut conn, "owner", &handle, 100).unwrap(),
                    DeadlineOutcome::ReminderQueued
                );
                assert!(
                    claim_intent(&mut conn, "owner", &handle, IntentKind::Reminder, 105)
                        .unwrap()
                        .is_some()
                );
                assert!(
                    claim_intent(&mut conn, "owner", &handle, IntentKind::Reminder, 110)
                        .unwrap()
                        .is_none()
                );
                assert_eq!(
                    observe_deadline(&mut conn, "owner", &handle, 120).unwrap(),
                    DeadlineOutcome::Blocked
                );
            }
            assert_eq!(
                receive(
                    &mut conn,
                    "worker",
                    &handle,
                    "late",
                    Reply::Report("Late evidence"),
                    120
                )
                .unwrap(),
                ReceiptOutcome::LateReportRecorded
            );
            assert_eq!(
                receive(
                    &mut conn,
                    "worker",
                    &handle,
                    "late",
                    Reply::Report("Late evidence"),
                    140
                )
                .unwrap(),
                ReceiptOutcome::Duplicate
            );
            assert!(matches!(
                receive(
                    &mut conn,
                    "worker",
                    &handle,
                    "q",
                    Reply::Question("Can I retry?"),
                    140
                ),
                Err(Error::Closed)
            ));
            assert_eq!(
                observe_deadline(&mut conn, "owner", &handle, 145).unwrap(),
                DeadlineOutcome::Unchanged
            );
            let loaded = inspect(&conn, "owner", &handle).unwrap().unwrap();
            assert_eq!(loaded.status, Status::BlockedDeadline { at_ms: 120 });
            assert!(loaded.report.is_none());
            assert_eq!(loaded.late_report.unwrap().received_at_ms, 120);
            assert_eq!(loaded.reminder.is_some(), timer_first);
        }
    }

    #[test]
    fn concurrent_connections_create_one_attempt_and_record_one_report() {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = dir.path().join("tuic.sqlite3");
        let conn = Connection::open(&path).unwrap();
        initialize(&conn).unwrap();
        let barrier = Barrier::new(2);
        let [(left, a), (right, b)] = thread::scope(|scope| {
            let jobs = ["r1", "r2"].map(|receipt_id| {
                let (path, barrier) = (&path, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    let mut conn = Connection::open(path).unwrap();
                    let attempt =
                        create(&mut conn, "owner", input(DeadlinePolicy::Block), 10).unwrap();
                    claim_intent(&mut conn, "owner", &attempt.handle, IntentKind::Send, 11)
                        .unwrap();
                    let result = receive(
                        &mut conn,
                        "worker",
                        &attempt.handle,
                        receipt_id,
                        Reply::Report(receipt_id),
                        20,
                    );
                    (attempt.handle, result)
                })
            });
            jobs.map(|job| job.join().unwrap())
        });
        assert_eq!(left, right);
        assert!(matches!(
            (a, b),
            (Ok(ReceiptOutcome::ReportRecorded), Err(Error::Conflict))
                | (Err(Error::Conflict), Ok(ReceiptOutcome::ReportRecorded))
        ));
        let attempt = inspect(&conn, "owner", &left).unwrap().unwrap();
        assert_eq!(attempt.status, Status::Reported { at_ms: 20 });
        assert_eq!(attempt.send.state, DeliveryState::Uncertain);
    }
}
