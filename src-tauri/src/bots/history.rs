//! Bot-owned event history is independent of the replaceable Session Chat binding.
use super::launch_failure::{LaunchFailure, mail_wakes_failed};
use super::refused::{RefusedMessage, TurnKey};
use super::*;
use crate::{acp::AcpEventEnvelope, acp_chat::ChatAgent, prompt::truncate};

pub(crate) const HISTORY_SCHEMA: &str = "CREATE TABLE bot_history (
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 seq INTEGER NOT NULL, session_id TEXT NOT NULL, created_ms INTEGER NOT NULL,
 entry_json TEXT NOT NULL, source TEXT, PRIMARY KEY(bot_id,seq), UNIQUE(bot_id,source));
 CREATE TABLE bot_read_cursors (
 bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
 last_read INTEGER NOT NULL DEFAULT 0);";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub(crate) enum HistoryContent {
    AutomaticAuthority {
        authority: super::authority::AutomaticAuthority,
    },
    Event {
        event: Box<AcpEventEnvelope>,
    },
    Rotation {
        previous_session: String,
        carried: String,
        /// The end of `carried` that no other entry holds, see [`unfinished_work_at`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unfinished: Option<String>,
        /// The messages that the new session receives as tasks. They are sent after the
        /// commit of this entry, see [`undelivered_at`].
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refused: Vec<RefusedMessage>,
    },
    NeedsYou {
        reason: String,
    },
}
/// What a new session receives from the previous one.
#[derive(Default)]
pub(crate) struct Carried {
    pub text: String,
    /// The part of `text` about unfinished work, which the next rotation carries again.
    pub unfinished: Option<String>,
    /// The messages that the new session receives after `text`, as tasks.
    pub refused: Vec<RefusedMessage>,
    /// Refused messages that are not sent again, see [`super::refused`].
    pub uncertain: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HistoryEntry {
    pub seq: i64,
    pub session_id: String,
    pub created_ms: i64,
    #[serde(flatten)]
    pub content: HistoryContent,
}
/// One history page. `sections` is the only rendering of the retained entries on the wire;
/// `entries` stays server-side for callers that read provenance, such as rotation.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct History {
    #[serde(skip)]
    pub entries: Vec<HistoryEntry>,
    pub first_unread: Option<i64>,
    pub next_seq: i64,
    /// First sequence in this page. A client sends it back as `from` while it polls, so the
    /// page only grows by appends and never shifts under the rendered cards.
    pub from: i64,
    /// The `from` value that adds the previous page; `None` when the page starts at the oldest entry.
    pub earlier: Option<i64>,
    /// What stops the bot now. The page shows it once, not also as notices in `sections`.
    pub problem: Option<super::problem::Problem>,
    pub sections: Vec<HistorySection>,
}

/// Entries per page before the start moves back to the nearest turn boundary.
/// Measured on 2026-12-20 (story 3583-2117): 5,000 entries made a 5.7 MB response in 282 ms.
const HISTORY_PAGE: i64 = 500;

/// The first sequence of a page that holds at least `HISTORY_PAGE` entries before `end`.
fn page_start(conn: &Connection, bot_id: &str, end: i64) -> Result<i64, BotError> {
    let limit = end - HISTORY_PAGE;
    if limit <= 1 {
        return Ok(1);
    }
    turn_start(conn, bot_id, limit)
}

/// The entry after the last settled or failed turn before `before`, so a page never opens
/// inside a turn.
fn turn_start(conn: &Connection, bot_id: &str, before: i64) -> Result<i64, BotError> {
    let settled: Option<i64> = conn
        .query_row(
            "SELECT seq FROM bot_history WHERE bot_id=?1 AND seq<?2
             AND json_extract(entry_json,'$.event.event.kind') IN ('turnSettled','turnFailed')
             ORDER BY seq DESC LIMIT 1",
            params![bot_id, before],
            |r| r.get(0),
        )
        .optional()
        .map_err(store_error)?;
    Ok(settled.map_or(1, |seq| seq + 1))
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HistorySection {
    pub key: String,
    pub anchor: Option<String>,
    pub session_id: String,
    pub created_ms: i64,
    pub divider: Option<HistoryContent>,
    pub items: Vec<HistoryItem>,
}

/// Display markers live inside a binding's projection, not in a second reducer.
#[derive(Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub(crate) enum HistoryItem {
    Event { frame: crate::acp::AcpStreamFrame },
    Unread,
    NeedsYou { reason: String },
}

pub(super) fn append(
    conn: &Connection,
    bot_id: &str,
    session: &str,
    content: HistoryContent,
    now: i64,
) -> Result<HistoryEntry, BotError> {
    let source = match &content {
        HistoryContent::Event { event } => Some(format!(
            "{}:{}:{}",
            event.connection_id, event.generation, event.sequence
        )),
        _ => None,
    };
    append_source(conn, bot_id, session, content, source, now)
}
fn append_source(
    conn: &Connection,
    bot_id: &str,
    session: &str,
    content: HistoryContent,
    source: Option<String>,
    now: i64,
) -> Result<HistoryEntry, BotError> {
    if let Some(source) = &source {
        let existing: Option<String> = conn
            .query_row(
                "SELECT entry_json FROM bot_history WHERE bot_id=?1 AND source=?2",
                params![bot_id, source],
                |r| r.get(0),
            )
            .optional()
            .map_err(store_error)?;
        if let Some(json) = existing {
            return serde_json::from_str(&json).map_err(store_error);
        }
    }
    let seq: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(seq),0)+1 FROM bot_history WHERE bot_id=?1",
            [bot_id],
            |r| r.get(0),
        )
        .map_err(store_error)?;
    let entry = HistoryEntry {
        seq,
        session_id: session.into(),
        created_ms: now,
        content,
    };
    conn.execute("INSERT INTO bot_history(bot_id,seq,session_id,created_ms,entry_json,source) VALUES(?1,?2,?3,?4,?5,?6)", params![bot_id, seq, session, now, serde_json::to_string(&entry).map_err(store_error)?, source]).map_err(store_error)?;
    Ok(entry)
}
/// Binding replacement and its provenance divider commit together. Old entries are never re-read
/// from the harness or rewritten when a Session Chat consumer resets its own binding.
pub(crate) fn rotate_at(
    path: &Path,
    id: &str,
    expected: &str,
    next: &str,
    carried: &Carried,
    now: i64,
) -> Result<Bot, BotError> {
    if next.trim().is_empty() || next == expected || carried.text.trim().is_empty() {
        return Err(BotError::InvalidInput {
            error: "rotation requires a new binding and an explicit account of carried memory"
                .into(),
        });
    }
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let mut bot = read(&tx, id)?;
    if bot.deleted_ms.is_some() {
        return Err(BotError::NotFound);
    }
    if bot.definition.current_session_binding.as_deref() != Some(expected)
        || bot.previous_bindings.iter().any(|binding| binding == next)
    {
        return Err(BotError::InvalidInput {
            error: "rotation binding changed or was already used".into(),
        });
    }
    append(
        &tx,
        id,
        next,
        HistoryContent::Rotation {
            previous_session: expected.into(),
            carried: carried.text.clone(),
            unfinished: carried.unfinished.clone(),
            refused: carried.refused.clone(),
        },
        now,
    )?;
    if !carried.uncertain.is_empty() {
        let requests: Vec<_> = carried
            .uncertain
            .iter()
            .map(|text| truncate(text.clone(), 240))
            .collect();
        // Only ego refuses a message in this way.
        let reason = interrupted_request(&requests.join("; "), ChatAgent::Ego.name());
        append_source(
            &tx,
            id,
            next,
            HistoryContent::NeedsYou { reason },
            Some(format!("interrupted:refused:{next}")),
            now,
        )?;
    }
    bot.previous_bindings.push(expected.into());
    bot.definition.current_session_binding = Some(next.into());
    bot.updated_ms = now;
    tx.execute(
        "UPDATE bots SET document_json=?2 WHERE id=?1",
        params![id, serde_json::to_string(&bot).map_err(store_error)?],
    )
    .map_err(store_error)?;
    tx.commit().map_err(store_error)?;
    Ok(bot)
}
/// `from: None` returns the latest page, extended back to the first unread entry;
/// `Some(seq)` returns every entry from `seq` on.
pub(crate) fn history_at(path: &Path, id: &str, from: Option<i64>) -> Result<History, BotError> {
    let conn = connect(path)?;
    read(&conn, id)?;
    let next_seq: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(seq),0)+1 FROM bot_history WHERE bot_id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(store_error)?;
    let read: i64 = conn
        .query_row(
            "SELECT last_read FROM bot_read_cursors WHERE bot_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(store_error)?
        .unwrap_or(0);
    // The latest page reaches back to the first unread entry, whatever its age, so no unread
    // entry is skipped and then acknowledged unseen.
    let from = match from {
        Some(from) => from.max(1),
        None => match page_start(&conn, id, next_seq)? {
            start if read + 1 < start => turn_start(&conn, id, read + 1)?,
            start => start,
        },
    };
    let earlier = (from > 1)
        .then(|| page_start(&conn, id, from))
        .transpose()?;
    let mut stmt = conn
        .prepare("SELECT entry_json FROM bot_history WHERE bot_id=?1 AND seq>=?2 ORDER BY seq")
        .map_err(store_error)?;
    let entries: Vec<HistoryEntry> = stmt
        .query_map(params![id, from], |r| r.get::<_, String>(0))
        .map_err(store_error)?
        .map(|row| serde_json::from_str(&row.map_err(store_error)?).map_err(store_error))
        .collect::<Result<_, _>>()?;
    let mut sections: Vec<HistorySection> = Vec::new();
    let mut anchored = std::collections::HashSet::new();
    let first_unread = entries
        .iter()
        .find(|entry| {
            entry.seq > read && !matches!(entry.content, HistoryContent::AutomaticAuthority { .. })
        })
        .map(|entry| entry.seq);
    // A partial unread update may change a card created before the read cursor.
    // Put the display marker before the earliest affected card, without splitting
    // its reducer identity or changing the durable event/read sequence.
    let mut display_unread = first_unread;
    let mut cards = std::collections::HashMap::new();
    let echoes = carried_echoes(&entries)?;
    let delivered = super::refused::refused_messages(&entries, None).delivered;
    for entry in &entries {
        let HistoryContent::Event { event } = &entry.content else {
            continue;
        };
        let crate::acp::AcpClientEvent::SessionUpdate { update } = &event.event else {
            continue;
        };
        use crate::acp::schema::SessionUpdate as Update;
        let identity = match update.as_ref() {
            Update::ToolCallUpdate(tool) => Some(("tool", tool.tool_call_id.to_string())),
            Update::AgentMessageChunk(message) => Some(("agent", message.message_id.to_string())),
            Update::AgentMessage(message) => Some(("agent", message.message_id.to_string())),
            Update::UserMessageChunk(message) => Some(("user", message.message_id.to_string())),
            Update::UserMessage(message) => Some(("user", message.message_id.to_string())),
            _ => None,
        };
        if let Some((kind, identity)) = identity {
            let start = *cards
                .entry((&entry.session_id, kind, identity))
                .or_insert(entry.seq);
            if entry.seq > read {
                display_unread = Some(display_unread.map_or(start, |seq| seq.min(start)));
            }
        }
    }
    for entry in &entries {
        if matches!(entry.content, HistoryContent::AutomaticAuthority { .. }) {
            continue;
        }
        let unread = display_unread == Some(entry.seq);
        if sections
            .last()
            .is_none_or(|s| s.session_id != entry.session_id)
        {
            sections.push(HistorySection {
                anchor: anchored
                    .insert(entry.session_id.clone())
                    .then(|| format!("bot-session-{}", entry.session_id)),
                key: format!("bot:{id}:{}", entry.seq),
                session_id: entry.session_id.clone(),
                created_ms: entry.created_ms,
                divider: None,
                items: vec![],
            });
        }
        let section = sections.last_mut().expect("section was created for entry");
        if unread {
            section.items.push(HistoryItem::Unread);
        }
        match &entry.content {
            HistoryContent::AutomaticAuthority { .. } => {}
            HistoryContent::Event { event }
                if user_message(event)?.is_some_and(|(message, _)| {
                    echoes.contains(&(entry.session_id.as_str(), message))
                }) => {}
            HistoryContent::Event { event } => {
                let mut display = (**event).clone();
                if event.event.refuses_uncertain_session()
                    && delivered.contains(&(event.connection_id, event.turn_id))
                {
                    match &mut display.event {
                        crate::acp::AcpClientEvent::PromptRefused { message, .. }
                        | crate::acp::AcpClientEvent::TurnFailed { message, .. } => {
                            *message = "ego could not continue this session. TUICommander started a new one and sent your message there.".into();
                        }
                        _ => {}
                    }
                }
                display.session_id = Some(section.key.clone().into());
                section.items.push(HistoryItem::Event {
                    frame: crate::acp::AcpStreamFrame::Event(Box::new(display)),
                });
            }
            HistoryContent::NeedsYou { reason } => section.items.push(HistoryItem::NeedsYou {
                reason: reason.clone(),
            }),
            content => section.divider = Some(content.clone()),
        }
    }
    Ok(History {
        entries,
        first_unread,
        next_seq,
        from,
        earlier,
        sections,
        problem: None,
    })
}
/// The page of the conversation with the current problem of the bot.
pub(super) fn view(
    state: &crate::AppState,
    path: &Path,
    id: &str,
    from: Option<i64>,
) -> Result<History, BotError> {
    let mut history = history_at(path, id, from)?;
    history.problem = super::problem::current(state, path, &get_at(path, id)?)?;
    let current = history
        .problem
        .as_ref()
        .map(|problem| problem.text.as_str());
    history.sections = without_setup_notices(history.sections, current);
    Ok(history)
}
/// Leave out the notice of the `current` problem, and every notice of a bot that had no
/// session yet: they tell only that it could not start. The unread mark moves to the next
/// item that stays.
fn without_setup_notices(
    mut sections: Vec<HistorySection>,
    current: Option<&str>,
) -> Vec<HistorySection> {
    let mut unread = false;
    for section in &mut sections {
        let no_session = section.session_id.is_empty();
        let mut items = Vec::with_capacity(section.items.len());
        for item in section.items.drain(..) {
            match &item {
                HistoryItem::Unread => unread = true,
                HistoryItem::NeedsYou { reason }
                    if no_session || Some(reason.as_str()) == current => {}
                _ => {
                    if std::mem::take(&mut unread) {
                        items.push(HistoryItem::Unread);
                    }
                    items.push(item);
                }
            }
        }
        section.items = items;
    }
    sections.retain(|section| section.divider.is_some() || !section.items.is_empty());
    sections
}
/// The id and the text of a user message that the program sent back.
fn user_message(event: &AcpEventEnvelope) -> Result<Option<(String, String)>, BotError> {
    use crate::acp::schema::SessionUpdate as Update;
    let crate::acp::AcpClientEvent::SessionUpdate { update } = &event.event else {
        return Ok(None);
    };
    let id = match update.as_ref() {
        Update::UserMessageChunk(message) => message.message_id.to_string(),
        Update::UserMessage(message) => message.message_id.to_string(),
        _ => return Ok(None),
    };
    let value = serde_json::to_value(update).map_err(store_error)?;
    let text = value.get("content").map(content_text).unwrap_or_default();
    Ok(Some((id, text)))
}
/// The messages, by session and id, in which a program sends the carried memory back. The
/// divider of the session already shows that text.
fn carried_echoes(
    entries: &[HistoryEntry],
) -> Result<std::collections::HashSet<(&str, String)>, BotError> {
    let mut texts = std::collections::HashMap::<(&str, String), String>::new();
    for entry in entries {
        if let HistoryContent::Event { event } = &entry.content
            && let Some((message, text)) = user_message(event)?
        {
            texts
                .entry((entry.session_id.as_str(), message))
                .or_default()
                .push_str(&text);
        }
    }
    Ok(texts
        .into_iter()
        .filter(|(_, text)| text.starts_with(CARRIED_MEMORY))
        .map(|(message, _)| message)
        .collect())
}
/// The text blocks of a message, which has one block or a list of them.
pub(super) fn content_text(content: &serde_json::Value) -> String {
    content
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(content))
        .iter()
        .filter(|block| block.get("type").and_then(serde_json::Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(serde_json::Value::as_str))
        .collect()
}
/// The client acknowledges only the last entry it actually displayed; concurrent appends stay unread.
pub(crate) fn mark_read_at(path: &Path, id: &str, through: i64) -> Result<(), BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    read(&tx, id)?;
    let max: i64 = tx
        .query_row(
            "SELECT COALESCE(MAX(seq),0) FROM bot_history WHERE bot_id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(store_error)?;
    if through < 0 || through > max {
        return Err(BotError::InvalidInput {
            error: "read cursor exceeds retained history".into(),
        });
    }
    tx.execute("INSERT INTO bot_read_cursors(bot_id,last_read) VALUES(?1,?2) ON CONFLICT(bot_id) DO UPDATE SET last_read=MAX(last_read,excluded.last_read)", params![id, through]).map_err(store_error)?;
    tx.commit().map_err(store_error)?;
    Ok(())
}

/// The durable terminal event survives replacement of the bot's live ACP turn.
pub(crate) fn settled_turn_at(
    path: &Path,
    bot_id: &str,
    connection: crate::acp::AcpConnectionId,
    turn: crate::acp::AcpTurnId,
) -> Result<Option<crate::acp::AcpClientEvent>, BotError> {
    let conn = connect(path)?;
    let turn = serde_json::to_value(turn).map_err(store_error)?;
    let body: Option<String> = conn
        .query_row(
            "SELECT entry_json FROM bot_history WHERE bot_id=?1
         AND json_extract(entry_json,'$.event.connectionId')=?2
         AND json_extract(entry_json,'$.event.turnId')=?3
         AND json_extract(entry_json,'$.event.event.kind') IN ('turnSettled','turnFailed')
         ORDER BY seq DESC LIMIT 1",
            params![
                bot_id,
                connection.to_string(),
                turn.as_str()
                    .ok_or_else(|| store_error("Invalid turn id"))?
            ],
            |row| row.get(0),
        )
        .optional()
        .map_err(store_error)?;
    body.map(|body| {
        let entry: HistoryEntry = serde_json::from_str(&body).map_err(store_error)?;
        match entry.content {
            HistoryContent::Event { event } => Ok(event.event),
            _ => Err(store_error("Terminal turn history was not an ACP event")),
        }
    })
    .transpose()
}

/// Receipt completion is keyed by the dispatched session and turn, including older bindings.
pub(super) fn settled_receipt(
    conn: &Connection,
    bot_id: &str,
    session: &str,
    turn: &serde_json::Value,
) -> Result<Option<crate::acp::AcpClientEvent>, BotError> {
    let body: Option<String> = conn
        .query_row(
            "SELECT entry_json FROM bot_history WHERE bot_id=?1 AND session_id=?2
         AND json_extract(entry_json,'$.event.turnId')=?3
         AND json_extract(entry_json,'$.event.event.kind') IN ('turnSettled','turnFailed')
         ORDER BY seq DESC LIMIT 1",
            params![bot_id, session, turn.as_str()],
            |row| row.get(0),
        )
        .optional()
        .map_err(store_error)?;
    body.map(|body| {
        let entry: HistoryEntry = serde_json::from_str(&body).map_err(store_error)?;
        match entry.content {
            HistoryContent::Event { event } => Ok(event.event),
            _ => Err(store_error("Terminal receipt history was not an ACP event")),
        }
    })
    .transpose()
}

/// The prompts that the agent accepted in `session`, from every process that served it.
pub(super) fn accepted_prompts_at(
    path: &Path,
    bot_id: &str,
    session: &str,
) -> Result<crate::acp::AcceptedPrompts, BotError> {
    let conn = connect(path)?;
    let mut statement = conn
        .prepare(
            "SELECT entry_json FROM bot_history WHERE bot_id=?1 AND session_id=?2
         AND json_extract(entry_json,'$.event.event.kind')='promptAccepted' ORDER BY seq",
        )
        .map_err(store_error)?;
    let rows = statement
        .query_map(params![bot_id, session], |row| row.get::<_, String>(0))
        .map_err(store_error)?;
    let mut accepted = crate::acp::AcceptedPrompts::new();
    for row in rows {
        let entry: HistoryEntry =
            serde_json::from_str(&row.map_err(store_error)?).map_err(store_error)?;
        let HistoryContent::Event { event } = entry.content else {
            continue;
        };
        if let crate::acp::AcpClientEvent::PromptAccepted {
            message_id,
            idempotency_key,
            ..
        } = event.event
            && let Some(turn_id) = event.turn_id
        {
            // A later answer with the same id is a retry of the first submission.
            accepted
                .entry(message_id)
                .or_insert((idempotency_key, turn_id));
        }
    }
    Ok(accepted)
}

/// Whether a program of the bot ended a turn after the launch error `reason`; with
/// `completed`, only a turn that reached its normal end counts.
pub(super) fn turn_since_refusal(
    conn: &Connection,
    id: &str,
    reason: &str,
    completed: bool,
) -> Result<bool, BotError> {
    let refused: Option<i64> = conn
        .query_row(
            "SELECT seq FROM bot_history WHERE bot_id=?1
        AND json_extract(entry_json,'$.kind')='needsYou' AND json_extract(entry_json,'$.reason')=?2
        ORDER BY seq DESC LIMIT 1",
            params![id, reason],
            |r| r.get(0),
        )
        .optional()
        .map_err(store_error)?;
    let Some(refused) = refused else {
        return Ok(false);
    };
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_history WHERE bot_id=?1 AND seq>?2
        AND json_extract(entry_json,'$.event.event.kind') IN ('turnSettled','turnFailed')
        AND (NOT ?3 OR json_extract(entry_json,'$.event.event.stopReason')='end_turn'))",
        params![id, refused, completed],
        |r| r.get(0),
    )
    .map_err(store_error)
}

/// The last turn that started in the bot's session.
struct LastTurn {
    event: Box<AcpEventEnvelope>,
    /// How the turn ended; `None` when no end was recorded.
    terminal: Option<crate::acp::AcpClientEvent>,
    session_id: String,
}

fn last_turn(conn: &Connection, path: &Path, bot: &Bot) -> Result<Option<LastTurn>, BotError> {
    match bot.definition.current_session_binding.as_deref() {
        Some(session) => last_turn_in(conn, path, &bot.id, session, &[]),
        None => Ok(None),
    }
}

/// `refused`: turns that hold no work, see [`super::refused`].
fn last_turn_in(
    conn: &Connection,
    path: &Path,
    id: &str,
    session: &str,
    refused: &[TurnKey],
) -> Result<Option<LastTurn>, BotError> {
    let mut query = conn
        .prepare(
            "SELECT entry_json FROM bot_history WHERE bot_id=?1 AND session_id=?2
        AND json_extract(entry_json,'$.event.event.kind')='turnStarted' ORDER BY seq DESC",
        )
        .map_err(store_error)?;
    let rows = query
        .query_map(params![id, session], |r| r.get::<_, String>(0))
        .map_err(store_error)?;
    for row in rows {
        let entry: HistoryEntry =
            serde_json::from_str(&row.map_err(store_error)?).map_err(store_error)?;
        let HistoryContent::Event { event } = entry.content else {
            return Ok(None);
        };
        if refused.contains(&(event.connection_id, event.turn_id)) {
            continue;
        }
        let Some(turn_id) = event.turn_id else {
            return Ok(None);
        };
        return Ok(Some(LastTurn {
            terminal: settled_turn_at(path, id, event.connection_id, turn_id)?,
            event,
            session_id: entry.session_id,
        }));
    }
    Ok(None)
}

/// Whether the program refuses every later prompt of the bot's session, because a turn was
/// cut and its result is unknown.
pub(super) fn session_uncertain(
    conn: &Connection,
    path: &Path,
    bot: &Bot,
) -> Result<bool, BotError> {
    Ok(last_turn(conn, path, bot)?
        .and_then(|turn| turn.terminal)
        .is_some_and(|end| end.leaves_session_uncertain()))
}

/// Whether the bot may leave an uncertain session by itself. A session that replaced a cut
/// one must first complete a turn of its own work, so a program that cuts every turn cannot
/// open one session after another.
pub(super) fn may_leave_uncertain_session(
    conn: &Connection,
    path: &Path,
    bot: &Bot,
) -> Result<bool, BotError> {
    let (Some(session), Some(previous)) = (
        bot.definition.current_session_binding.as_deref(),
        bot.previous_bindings.last(),
    ) else {
        return Ok(true);
    };
    // A turn without an end is a crash. The program can refuse that session as well.
    let replaced_cut = last_turn_in(conn, path, &bot.id, previous, &[])?.is_some_and(|turn| {
        turn.terminal
            .is_none_or(|end| end.leaves_session_uncertain())
    });
    if !replaced_cut {
        return Ok(true);
    }
    let mut query = conn
        .prepare(
            "SELECT entry_json FROM bot_history WHERE bot_id=?1 AND session_id=?2
        AND json_extract(entry_json,'$.event.event.kind')='turnSettled'
        AND json_extract(entry_json,'$.event.event.stopReason')='end_turn' ORDER BY seq",
        )
        .map_err(store_error)?;
    let rows = query
        .query_map(params![bot.id, session], |r| r.get::<_, String>(0))
        .map_err(store_error)?;
    for row in rows {
        let entry: HistoryEntry =
            serde_json::from_str(&row.map_err(store_error)?).map_err(store_error)?;
        if let HistoryContent::Event { event } = entry.content
            && !takes_carried_memory(conn, &bot.id, &event)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What the user must know about a bot that cannot recover by itself. A turn that still runs
/// proves nothing yet, so it does not end the notice.
pub(super) fn stuck_notice(
    conn: &Connection,
    path: &Path,
    bot: &Bot,
) -> Result<Option<String>, BotError> {
    let Some(turn) = last_turn(conn, path, bot)? else {
        return Ok(None);
    };
    if matches!(
        turn.terminal,
        Some(crate::acp::AcpClientEvent::TurnSettled { .. })
    ) {
        return Ok(None);
    }
    let name = || bot.definition.agent().map(|agent| agent.name());
    if !may_leave_uncertain_session(conn, path, bot)? && cut_turn(conn, bot, &[])?.is_some() {
        return Ok(Some(LaunchFailure::StoppedTwice.text(name()?)));
    }
    if mail_wakes_exhausted(conn, bot)? {
        return Ok(Some(mail_wakes_failed(name()?)));
    }
    Ok(None)
}

/// Whether the mail wakes of one process failed in the bot's session until TUIC stopped
/// trying, and no turn completed since. `watch_mail` counts in the same way.
fn mail_wakes_exhausted(conn: &Connection, bot: &Bot) -> Result<bool, BotError> {
    let settled: Option<i64> = conn
        .query_row(
            "SELECT seq FROM bot_history WHERE bot_id=?1
        AND json_extract(entry_json,'$.event.event.kind')='turnSettled' ORDER BY seq DESC LIMIT 1",
            [&bot.id],
            |r| r.get(0),
        )
        .optional()
        .map_err(store_error)?;
    let attempts = crate::mcp_http::acp_mcp::WAKE_RETRIES.len() + 1;
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_history failed WHERE bot_id=?1 AND seq>?2 AND session_id=?5
        AND json_extract(entry_json,'$.event.event.kind')='turnFailed'
        AND EXISTS(SELECT 1 FROM bot_history sent WHERE sent.bot_id=?1 AND sent.seq>?2
            AND json_extract(sent.entry_json,'$.event.event.kind')='promptSent'
            AND json_extract(sent.entry_json,'$.event.event.text')=?3
            AND json_extract(sent.entry_json,'$.event.connectionId')=json_extract(failed.entry_json,'$.event.connectionId')
            AND json_extract(sent.entry_json,'$.event.turnId')=json_extract(failed.entry_json,'$.event.turnId'))
        GROUP BY json_extract(entry_json,'$.event.connectionId') HAVING COUNT(*)>=?4)",
        params![
            bot.id,
            settled.unwrap_or(0),
            crate::pty::PEER_MAIL_WAKE,
            i64::try_from(attempts).map_err(store_error)?,
            bot.definition.current_session_binding
        ],
        |r| r.get(0),
    )
    .map_err(store_error)
}

/// The end of the turn that made the bot's session uncertain. Later prompts were refused
/// before any work, so their turns do not name the work that was cut.
fn cut_turn(
    conn: &Connection,
    bot: &Bot,
    refused: &[TurnKey],
) -> Result<Option<AcpEventEnvelope>, BotError> {
    let mut query = conn
        .prepare(
            "SELECT entry_json FROM bot_history WHERE bot_id=?1 AND session_id=?2
        AND json_extract(entry_json,'$.event.event.kind')='turnFailed' ORDER BY seq",
        )
        .map_err(store_error)?;
    let rows = query
        .query_map(
            params![bot.id, bot.definition.current_session_binding],
            |r| r.get::<_, String>(0),
        )
        .map_err(store_error)?;
    for row in rows {
        let entry: HistoryEntry =
            serde_json::from_str(&row.map_err(store_error)?).map_err(store_error)?;
        if let HistoryContent::Event { event } = entry.content
            && event.event.leaves_session_uncertain()
            && !refused.contains(&(event.connection_id, event.turn_id))
        {
            return Ok(Some(*event));
        }
    }
    Ok(None)
}

fn turn_key(event: &AcpEventEnvelope) -> Result<Option<String>, BotError> {
    let turn = serde_json::to_value(event.turn_id).map_err(store_error)?;
    Ok(turn.as_str().map(str::to_string))
}

/// Starts the prompt that gives the carried memory to a new session.
pub(super) const CARRIED_MEMORY: &str =
    "Session rotation. Carried conversation context, not a new task:";

/// Every request of the user that the turn of `event` worked on: a message sent during the
/// work joins its turn, and a retry is sent again. A message that the agent took in only
/// after that turn belongs to the next one. `None` for a mail wake or a carried memory.
fn requests_of(
    conn: &Connection,
    id: &str,
    event: &AcpEventEnvelope,
) -> Result<Option<String>, BotError> {
    let mut query = conn
        .prepare(
            "SELECT json_extract(entry_json,'$.event.turnId'),
            json_extract(entry_json,'$.event.event.kind') AS kind,
            json_extract(entry_json,'$.event.event.text'),
            json_extract(entry_json,'$.event.event.update.content')
        FROM bot_history WHERE bot_id=?1 AND json_extract(entry_json,'$.event.connectionId')=?2
        AND (kind IN ('promptSent','turnStarted','turnSettled','turnFailed')
            OR json_extract(entry_json,'$.event.event.update.sessionUpdate')='user_message')
        ORDER BY seq",
        )
        .map_err(store_error)?;
    let rows = query
        .query_map(params![id, event.connection_id.to_string()], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(store_error)?;
    // Each request with the turn that it was sent in and the turn that took it in.
    let mut sent: Vec<(String, Option<String>, Option<String>)> = Vec::new();
    let mut running = None;
    let mut between_turns = Vec::new();
    for row in rows {
        let (turn, kind, text, content) = row.map_err(store_error)?;
        match kind.as_str() {
            "promptSent" => {
                let text = text.unwrap_or_default();
                if text != crate::pty::PEER_MAIL_WAKE && !text.starts_with(CARRIED_MEMORY) {
                    sent.push((text, turn, None));
                }
            }
            "turnStarted" => {
                for index in between_turns.drain(..) {
                    let request: &mut (_, _, Option<String>) = &mut sent[index];
                    request.2.clone_from(&turn);
                }
                running = turn;
            }
            "turnSettled" | "turnFailed" => running = None,
            _ => {
                let Some(content) = content else {
                    continue;
                };
                let content: serde_json::Value =
                    serde_json::from_str(&content).map_err(store_error)?;
                let text = content_text(&content);
                let open = sent
                    .iter()
                    .position(|(request, _, taken)| *request == text && taken.is_none());
                match (open, &running) {
                    (Some(index), Some(_)) => sent[index].2.clone_from(&running),
                    (Some(index), None) => between_turns.push(index),
                    (None, _) => {}
                }
            }
        }
    }
    let turn = turn_key(event)?;
    let mut requests: Vec<String> = Vec::new();
    for (text, sent_in, taken_by) in sent {
        let text = truncate(text, 240);
        if taken_by.or(sent_in) == turn && !requests.contains(&text) {
            requests.push(text);
        }
    }
    Ok((!requests.is_empty()).then(|| requests.join("; ")))
}

/// A turn whose work did not end.
struct Unfinished {
    turn: AcpEventEnvelope,
    /// The command that still runs in the background, when the agent reported it.
    command: Option<String>,
}

/// The background work that the bot's session reported last, with the turn that started it.
fn background_work(conn: &Connection, bot: &Bot) -> Result<Vec<Unfinished>, BotError> {
    let mut query = conn
        .prepare(
            "SELECT entry_json FROM bot_history WHERE bot_id=?1 AND session_id=?2
        AND json_extract(entry_json,'$.event.event.update.sessionUpdate')='state_update' ORDER BY seq",
        )
        .map_err(store_error)?;
    let rows = query
        .query_map(
            params![bot.id, bot.definition.current_session_binding],
            |r| r.get::<_, String>(0),
        )
        .map_err(store_error)?;
    let mut running: Vec<(serde_json::Value, Box<AcpEventEnvelope>)> = Vec::new();
    for row in rows {
        let entry: HistoryEntry =
            serde_json::from_str(&row.map_err(store_error)?).map_err(store_error)?;
        let HistoryContent::Event { event } = entry.content else {
            continue;
        };
        let crate::acp::AcpClientEvent::SessionUpdate { update } = &event.event else {
            continue;
        };
        let crate::acp::schema::SessionUpdate::StateUpdate(state) = update.as_ref() else {
            continue;
        };
        // A state without the list says nothing, so the last known list stays.
        let Some(background) = state.background() else {
            continue;
        };
        let mut listed = Vec::new();
        for work in background {
            let mut work = serde_json::to_value(work).map_err(store_error)?;
            if let Some(fields) = work.as_object_mut() {
                fields.remove("_meta");
            }
            listed.push(work);
        }
        running.retain(|(work, _)| listed.contains(work));
        for work in listed {
            if !running.iter().any(|(known, _)| *known == work) {
                running.push((work, event.clone()));
            }
        }
    }
    running
        .into_iter()
        .map(|(work, event)| {
            Ok(Unfinished {
                turn: *event,
                command: command_of(conn, bot, &work)?,
            })
        })
        .collect()
}

fn command_of(
    conn: &Connection,
    bot: &Bot,
    work: &serde_json::Value,
) -> Result<Option<String>, BotError> {
    let Some(terminal) = work.get("terminalId").and_then(serde_json::Value::as_str) else {
        return Ok(None);
    };
    let command: Option<String> = conn
        .query_row(
            "SELECT json_extract(entry_json,'$.event.event.update.command') AS command
        FROM bot_history WHERE bot_id=?1 AND session_id=?2
        AND json_extract(entry_json,'$.event.event.update.sessionUpdate')='terminal_update'
        AND json_extract(entry_json,'$.event.event.update.terminalId')=?3
        AND command IS NOT NULL ORDER BY seq LIMIT 1",
            params![bot.id, bot.definition.current_session_binding, terminal],
            |r| r.get(0),
        )
        .optional()
        .map_err(store_error)?;
    Ok(command.map(|command| truncate(command, 240)))
}

/// Whether this turn recorded a command without a recorded terminal exit.
fn has_unended_command(
    conn: &Connection,
    id: &str,
    turn: &AcpEventEnvelope,
) -> Result<bool, BotError> {
    let mut query = conn
        .prepare(
            "SELECT entry_json FROM bot_history WHERE bot_id=?1
        AND json_extract(entry_json,'$.event.connectionId')=?2
        AND json_extract(entry_json,'$.event.turnId') IS ?3
        AND json_extract(entry_json,'$.event.event.update.sessionUpdate')='terminal_update'
        ORDER BY seq",
        )
        .map_err(store_error)?;
    let rows = query
        .query_map(
            params![id, turn.connection_id.to_string(), turn_key(turn)?],
            |r| r.get::<_, String>(0),
        )
        .map_err(store_error)?;
    let mut terminals = std::collections::HashMap::new();
    for row in rows {
        let entry: HistoryEntry =
            serde_json::from_str(&row.map_err(store_error)?).map_err(store_error)?;
        let HistoryContent::Event { event } = entry.content else {
            continue;
        };
        let crate::acp::AcpClientEvent::SessionUpdate { update } = event.event else {
            continue;
        };
        let crate::acp::schema::SessionUpdate::TerminalUpdate(update) = *update else {
            continue;
        };
        let (started, exited) = terminals
            .entry(update.terminal_id.to_string())
            .or_insert((false, false));
        *started |= update.command.value().is_some();
        if !update.exit_status.is_undefined() {
            *exited = update.exit_status.value().is_some();
        }
    }
    Ok(terminals
        .values()
        .any(|(started, exited)| *started && !exited))
}

/// The result of the cut work can already be in the inbox of the bot.
const READ_MAIL_FIRST: &str =
    " Read your unread mail first: work that has its result there is finished.";

/// What a new session must know about a last turn that did not reach its normal end and about
/// background work that the replaced session leaves behind. The carried conversation ends with
/// its request, and an agent takes that for work to do. `attended`: the user is there to
/// answer, so the bot also waits for the user because of the background work. `refused`: the
/// turns of messages that the new session receives as tasks.
pub(super) fn unfinished_work_at(
    path: &Path,
    id: &str,
    attended: bool,
    refused: &[TurnKey],
) -> Result<Option<String>, BotError> {
    let conn = connect(path)?;
    let bot = read(&conn, id)?;
    let Some(turn) = last_turn(&conn, path, &bot)? else {
        return Ok(None);
    };
    let mut running = background_work(&conn, &bot)?;
    let mut unfinished = if attended {
        std::mem::take(&mut running)
    } else {
        Vec::new()
    };
    let uncertain = turn
        .terminal
        .as_ref()
        .is_some_and(crate::acp::AcpClientEvent::leaves_session_uncertain);
    if uncertain {
        unfinished.extend(cut_turn(&conn, &bot, refused)?.map(|turn| Unfinished {
            turn,
            command: None,
        }));
    }
    let worked = match bot.definition.current_session_binding.as_deref() {
        Some(session) => last_turn_in(&conn, path, id, session, refused)?,
        None => None,
    };
    if let Some(worked) = worked
        && !matches!(&worked.terminal, Some(crate::acp::AcpClientEvent::TurnSettled { stop_reason, .. }) if *stop_reason == crate::acp::schema::StopReason::EndTurn)
    {
        unfinished.push(Unfinished {
            turn: *worked.event,
            command: None,
        });
    }
    // The notice about an unfinished turn also covers its background work.
    let key = |work: &Unfinished| (work.turn.connection_id, work.turn.turn_id);
    running.retain(|work| !unfinished.iter().any(|turn| key(work) == key(turn)));
    let mut notices = Vec::new();
    if uncertain || !unfinished.is_empty() {
        let named = named_work(&conn, id, &unfinished)?;
        let all = [named.requests.as_slice(), &named.commands]
            .concat()
            .join("; ");
        let mut command = false;
        for work in &unfinished {
            command |= has_unended_command(&conn, id, &work.turn)?;
        }
        let command = if command { COMMAND_MAY_RUN } else { "" };
        let unfinished = if !named.requests.is_empty() {
            format!("The last request did not finish: {all}\nPart of its work")
        } else if !all.is_empty() {
            format!("The last turn did not finish: {all}\nPart of its work")
        } else {
            "The last turn did not finish. Part of its work".to_owned()
        };
        let mail = if uncertain { READ_MAIL_FIRST } else { "" };
        notices.push(format!(
            "{unfinished} may already be done. Do not start, repeat or continue it. Tell the user that it did not finish, and wait for the user's answer.{mail}{command}"
        ));
    }
    if !running.is_empty() {
        let named = named_work(&conn, id, &running)?;
        if !named.requests.is_empty() {
            notices.push(format!(
                "Background work of an earlier request may still run: {}",
                named.requests.join("; ")
            ));
        }
        if !named.commands.is_empty() {
            notices.push(format!(
                "Background work of the previous session may still run: {}",
                named.commands.join("; ")
            ));
        } else if named.unnamed {
            notices.push("Background work of the previous session may still run.".to_owned());
        }
        notices.push("Check its effect before you start that work again.".to_owned());
    }
    Ok((!notices.is_empty()).then(|| notices.join("\n")))
}

/// What names unfinished work, each name once.
#[derive(Default)]
struct NamedWork {
    requests: Vec<String>,
    /// The commands of turns without a request, for example a mail wake.
    commands: Vec<String>,
    /// Whether a turn has neither.
    unnamed: bool,
}

fn named_work(conn: &Connection, id: &str, work: &[Unfinished]) -> Result<NamedWork, BotError> {
    let mut named = NamedWork::default();
    for Unfinished { turn, command } in work {
        let (names, name) = match (requests_of(conn, id, turn)?, command) {
            (Some(requests), _) => (&mut named.requests, requests),
            (None, Some(command)) => (&mut named.commands, command.clone()),
            (None, None) => {
                named.unnamed = true;
                continue;
            }
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(named)
}

/// The end of the turn text, after the name of what stopped.
const TURN_INTERRUPTED: &str = " stopped; result unknown. ";
const NOT_RESUMED: &str = "No work has been resumed.";
const COMMAND_MAY_RUN: &str = " A command it started may still be running.";
const INTERRUPTED_REQUEST: &str = "Interrupted request: ";

/// Whether `reason` is a notice of [`interrupted_at`] about a request of the user.
pub(super) fn names_interrupted_request(reason: &str) -> bool {
    reason.starts_with(INTERRUPTED_REQUEST)
}

fn interrupted_request(requests: &str, stopped: &str) -> String {
    format!(
        "{INTERRUPTED_REQUEST}{requests}. Work was interrupted when {stopped}{TURN_INTERRUPTED}{NOT_RESUMED}"
    )
}

/// Tell the user about messages of the last rotation that the new session never received, or
/// received without a trace, for example because TUIC stopped between the two. They are not
/// sent again, because the program can have taken them in.
pub(super) fn undelivered_at(
    path: &Path,
    id: &str,
    stopped: &str,
    now: i64,
) -> Result<(), BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let bot = read(&tx, id)?;
    let Some(session) = bot.definition.current_session_binding.as_deref() else {
        return Ok(());
    };
    if bot.deleted_ms.is_some() || bot.definition.triggers_paused {
        return Ok(());
    }
    let rotation: Option<String> = tx
        .query_row(
            "SELECT entry_json FROM bot_history WHERE bot_id=?1 AND session_id=?2
        AND json_extract(entry_json,'$.kind')='rotation' ORDER BY seq DESC LIMIT 1",
            params![id, session],
            |r| r.get(0),
        )
        .optional()
        .map_err(store_error)?;
    let Some(rotation) = rotation else {
        return Ok(());
    };
    let rotation: HistoryEntry = serde_json::from_str(&rotation).map_err(store_error)?;
    let HistoryContent::Rotation { refused, .. } = rotation.content else {
        return Ok(());
    };
    for message in refused {
        let sent: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_history WHERE bot_id=?1 AND session_id=?2
            AND json_extract(entry_json,'$.event.event.kind')='promptSent'
            AND json_extract(entry_json,'$.event.event.text')=?3)",
                params![id, session, message.text],
                |r| r.get(0),
            )
            .map_err(store_error)?;
        if sent {
            continue;
        }
        let reason = interrupted_request(&truncate(message.text, 240), stopped);
        append_source(
            &tx,
            id,
            session,
            HistoryContent::NeedsYou { reason },
            Some(format!("interrupted:refused:{}", message.idempotency_key)),
            now,
        )?;
    }
    tx.commit().map_err(store_error)
}

/// Tell the user about a last turn without an end, once for each turn. `stopped` is what
/// ended it: TUIC or the program of the bot.
pub(crate) fn interrupted_at(
    path: &Path,
    id: &str,
    stopped: &str,
    workers: &[(String, String)],
    now: i64,
) -> Result<(), BotError> {
    undelivered_at(path, id, stopped, now)?;
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let bot = read(&tx, id)?;
    if bot.deleted_ms.is_some() || bot.definition.triggers_paused {
        return Ok(());
    }
    let Some(LastTurn {
        event,
        terminal,
        session_id,
    }) = last_turn(&tx, path, &bot)?
    else {
        return Ok(());
    };
    if matches!(&terminal, Some(crate::acp::AcpClientEvent::TurnSettled { stop_reason, .. }) if *stop_reason == crate::acp::schema::StopReason::Cancelled)
        || (terminal.is_some() && workers.is_empty())
    {
        return Ok(());
    }
    let turn = turn_key(&event)?.unwrap_or_default();
    let source = if terminal.is_none() {
        format!("interrupted:{}:{turn}", event.connection_id)
    } else {
        let mut peers: Vec<_> = workers.iter().map(|(peer, _)| peer).collect();
        peers.sort();
        format!("interrupted:workers:{}", serde_json::json!(peers))
    };
    let mut reason = String::new();
    if terminal.is_none() {
        let requests = requests_of(&tx, id, &event)?;
        // The user asked for nothing in a turn that only takes in the carried memory.
        let only_memory = requests.is_none() && takes_carried_memory(&tx, id, &event)?;
        // Unread mail wakes every new process, so a program that ends each time would add
        // the same unnamed notice at every start.
        if requests.is_none()
            && workers.is_empty()
            && (only_memory || has_unread_interruption(&tx, id)?)
        {
            return Ok(());
        }
        if let Some(requests) = requests {
            reason.push_str(&format!("{INTERRUPTED_REQUEST}{requests}. "));
        }
        if !only_memory {
            reason.push_str(&format!(
                "Work was interrupted when {stopped}{TURN_INTERRUPTED}"
            ));
        }
    }
    for (_, name) in workers {
        reason.push_str(&format!(
            "Worker {name}: not running when TUIC started, result unknown. "
        ));
    }
    reason.push_str(NOT_RESUMED);
    if terminal.is_none() && has_unended_command(&tx, id, &event)? {
        reason.push_str(COMMAND_MAY_RUN);
    }
    append_source(
        &tx,
        id,
        &session_id,
        HistoryContent::NeedsYou { reason },
        Some(source),
        now,
    )?;
    tx.commit().map_err(store_error)
}

/// Whether the turn of `event` took in the carried memory.
fn takes_carried_memory(
    conn: &Connection,
    id: &str,
    event: &AcpEventEnvelope,
) -> Result<bool, BotError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_history WHERE bot_id=?1
        AND json_extract(entry_json,'$.event.connectionId')=?2
        AND json_extract(entry_json,'$.event.turnId')=?3
        AND json_extract(entry_json,'$.event.event.kind')='promptSent'
        AND json_extract(entry_json,'$.event.event.text') LIKE ?4 || '%')",
        params![
            id,
            event.connection_id.to_string(),
            turn_key(event)?,
            CARRIED_MEMORY
        ],
        |r| r.get(0),
    )
    .map_err(store_error)
}

fn has_unread_interruption(conn: &Connection, id: &str) -> Result<bool, BotError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_history WHERE bot_id=?1
        AND source>='interrupted:' AND source<'interrupted;'
        AND seq>COALESCE((SELECT last_read FROM bot_read_cursors WHERE bot_id=?1),0))",
        [id],
        |r| r.get(0),
    )
    .map_err(store_error)
}

/// Item id, bot id, bot name, reason and saved time of a notice.
pub(crate) type Interruption = (String, String, String, String, i64);

/// Reading the conversation dismisses the notice through the existing history cursor.
pub(crate) fn interruptions_at(path: &Path) -> Result<Vec<Interruption>, BotError> {
    let conn = connect(path)?;
    let mut statement = conn.prepare("SELECT h.bot_id,h.seq,json_extract(b.document_json,'$.name'),json_extract(h.entry_json,'$.reason'),h.created_ms
        FROM bots b CROSS JOIN bot_history h ON h.bot_id=b.id AND h.source>='interrupted:' AND h.source<'interrupted;'
        LEFT JOIN bot_read_cursors c ON c.bot_id=b.id WHERE h.seq>COALESCE(c.last_read,0) AND b.deleted_ms IS NULL
        AND json_extract(b.document_json,'$.triggersPaused')=0 ORDER BY h.bot_id,h.seq").map_err(store_error)?;
    statement
        .query_map([], |r| {
            let id: String = r.get(0)?;
            Ok((
                format!("bot:{id}:interrupted:{}", r.get::<_, i64>(1)?),
                id,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ))
        })
        .map_err(store_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(store_error)
}

/// The unread interruption notices without those whose deliveries went on after the
/// notice. Only a delivery proves this: a later turn can be about other work. A notice
/// that also names a lost worker stays. So does a notice about an ended program: TUIC ran
/// its delivery on without the bot, so a later step does not show that the bot resumed.
pub(crate) fn open_interruptions_at(
    path: &Path,
    runs: &crate::workflows::RunStore,
) -> Result<Vec<Interruption>, BotError> {
    // DEFERRED (2026-12-28): a crash writes the notice at the next bot start. A delivery that
    // completes before that start leaves no later step, so its notice stays until it is read.
    let turn_only = format!(" when TUIC{TURN_INTERRUPTED}{NOT_RESUMED}");
    let mut notices = interruptions_at(path)?;
    notices.retain(|(notice, bot, _, reason, _)| {
        !reason.ends_with(&turn_only)
            || !deliveries_went_on(path, runs, notice, bot).unwrap_or_else(|error| {
                tracing::warn!(source="bots",bot_id=%bot,%error,"Cannot check resumed bot work");
                false
            })
    });
    Ok(notices)
}

fn deliveries_went_on(
    path: &Path,
    runs: &crate::workflows::RunStore,
    notice: &str,
    bot: &str,
) -> Result<bool, String> {
    let conn = connect(path).map_err(|error| error.to_string())?;
    let bot = read(&conn, bot).map_err(|error| error.to_string())?;
    let seq = notice.rsplit(':').next().unwrap_or_default();
    let (stopped, started): (i64, Option<i64>) = conn
        .query_row(
            "SELECT n.created_ms,(SELECT MIN(t.created_ms) FROM bot_history t
            WHERE t.bot_id=n.bot_id AND t.seq<n.seq
            AND json_extract(t.entry_json,'$.event.event.kind')='turnStarted'
            AND n.source='interrupted:'||json_extract(t.entry_json,'$.event.connectionId')
                ||':'||json_extract(t.entry_json,'$.event.turnId'))
        FROM bot_history n WHERE n.bot_id=?1 AND n.seq=CAST(?2 AS INTEGER)",
            params![bot.id, seq],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|error| error.to_string())?;
    let Some(started) = started else {
        return Ok(false);
    };
    let mut sessions = bot.previous_bindings.clone();
    sessions.push(bot.id.clone());
    sessions.extend(bot.definition.current_session_binding.clone());
    runs.deliveries_went_on(&sessions, started, stopped)
}
