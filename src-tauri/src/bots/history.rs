//! Bot-owned event history is independent of the replaceable Session Chat binding.
use super::*;
use crate::acp::AcpEventEnvelope;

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
    Event {
        event: Box<AcpEventEnvelope>,
    },
    Rotation {
        previous_session: String,
        carried: String,
    },
    NeedsYou {
        reason: String,
    },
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
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct History {
    pub entries: Vec<HistoryEntry>,
    pub first_unread: Option<i64>,
    pub next_seq: i64,
    pub sections: Vec<HistorySection>,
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
    carried: &str,
    now: i64,
) -> Result<Bot, BotError> {
    if next.trim().is_empty() || next == expected || carried.trim().is_empty() {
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
            carried: carried.into(),
        },
        now,
    )?;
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
pub(crate) fn history_at(path: &Path, id: &str) -> Result<History, BotError> {
    let conn = connect(path)?;
    read(&conn, id)?;
    let read: i64 = conn
        .query_row(
            "SELECT last_read FROM bot_read_cursors WHERE bot_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(store_error)?
        .unwrap_or(0);
    let mut stmt = conn
        .prepare("SELECT entry_json FROM bot_history WHERE bot_id=?1 ORDER BY seq")
        .map_err(store_error)?;
    let entries: Vec<HistoryEntry> = stmt
        .query_map([id], |r| r.get::<_, String>(0))
        .map_err(store_error)?
        .map(|row| serde_json::from_str(&row.map_err(store_error)?).map_err(store_error))
        .collect::<Result<_, _>>()?;
    let mut sections: Vec<HistorySection> = Vec::new();
    let mut anchored = std::collections::HashSet::new();
    let first_unread = entries
        .iter()
        .find(|entry| entry.seq > read)
        .map(|entry| entry.seq);
    // A partial unread update may change a card created before the read cursor.
    // Put the display marker before the earliest affected card, without splitting
    // its reducer identity or changing the durable event/read sequence.
    let mut display_unread = first_unread;
    let mut cards = std::collections::HashMap::new();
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
            HistoryContent::Event { event } => {
                let mut display = (**event).clone();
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
        sections,
        first_unread: entries
            .iter()
            .find(|entry| entry.seq > read)
            .map(|entry| entry.seq),
        next_seq: entries.last().map_or(1, |entry| entry.seq + 1),
        entries,
    })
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
