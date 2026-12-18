//! Durable bot identities and session-attributed conversation history.
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
pub(crate) mod contracts;
pub(crate) mod coordination;
pub(crate) mod handoff;
pub(crate) mod handoffs;
pub(crate) mod history;
pub(crate) mod questions;
pub(crate) mod runtime;
pub(crate) mod sidebar;
mod transport;
pub(crate) mod work;
pub(crate) mod workspace;
pub(crate) use transport::*;
pub(crate) const SCHEMA: &str = "CREATE TABLE bots (
 id TEXT PRIMARY KEY, bot_type TEXT NOT NULL CHECK(bot_type IN ('orchestrator','architect')),
 deleted_ms INTEGER, document_json TEXT NOT NULL);
 CREATE UNIQUE INDEX bots_active_type ON bots(bot_type) WHERE deleted_ms IS NULL;
 CREATE INDEX bots_retention ON bots(deleted_ms);";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BotType {
    Orchestrator,
    Architect,
}
impl BotType {
    fn as_str(self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::Architect => "architect",
        }
    }
}
/// Engagement metadata, not an enforced tool-grant boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RepositoryScope {
    AllRegisteredReadWrite,
    AllRegisteredRead,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BotInput {
    pub name: String,
    pub bot_type: BotType,
    pub harness: String,
    pub run_config: crate::config::AgentRunConfig,
    pub repository_scope: RepositoryScope,
    pub notes_folder: String,
    #[serde(default)]
    pub boundary: String,
    pub triggers_paused: bool,
    pub contract_version: String,
    pub current_session_binding: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Bot {
    pub id: String,
    #[serde(flatten)]
    pub definition: BotInput,
    pub previous_bindings: Vec<String>,
    #[serde(default)]
    pub coordination_repositories: Vec<String>,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub deleted_ms: Option<i64>,
}
/// Both transports serialize this exact error shape.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BotError {
    TypeExists { bot_type: BotType },
    NotFound,
    InvalidInput { error: String },
    Store { error: String },
}
impl std::fmt::Display for BotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TypeExists { .. } => f.write_str("An active bot of this type already exists"),
            Self::NotFound => f.write_str("Bot not found"),
            Self::InvalidInput { error } | Self::Store { error } => f.write_str(error),
        }
    }
}
impl Serialize for BotError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = match self {
            Self::TypeExists { bot_type } => {
                serde_json::json!({"code":"type_exists", "error":"An active bot of this type already exists", "botType":bot_type})
            }
            Self::NotFound => serde_json::json!({"code":"not_found", "error":"Bot not found"}),
            Self::InvalidInput { error } => {
                serde_json::json!({"code":"invalid_input", "error":error})
            }
            Self::Store { error } => serde_json::json!({"code":"store", "error":error}),
        };
        value.serialize(serializer)
    }
}

fn store_error(error: impl std::fmt::Display) -> BotError {
    BotError::Store {
        error: error.to_string(),
    }
}
fn connect(path: &Path) -> Result<Connection, BotError> {
    crate::db::open_with(path, &crate::db::TUIC_SCHEMA).map_err(store_error)
}
impl BotInput {
    fn validate(&self) -> Result<(), BotError> {
        let scope = match self.bot_type {
            BotType::Orchestrator => RepositoryScope::AllRegisteredReadWrite,
            BotType::Architect => RepositoryScope::AllRegisteredRead,
        };
        let error = if self.name.trim().is_empty()
            || self.harness.trim().is_empty()
            || self.run_config.command.trim().is_empty()
            || self.notes_folder.trim().is_empty()
            || self.contract_version.trim().is_empty()
        {
            Some("name, harness, run command, notes folder and contract version must not be empty")
        } else if self.harness != "ego" {
            Some("Bot lifecycle requires the ACP ego harness")
        } else if self.repository_scope != scope {
            Some("repository scope must match the bot type's engagement contract")
        } else if self
            .current_session_binding
            .as_ref()
            .is_some_and(|binding| binding.trim().is_empty())
        {
            Some("session binding must not be empty")
        } else {
            None
        };
        match error {
            Some(error) => Err(BotError::InvalidInput {
                error: error.into(),
            }),
            None => Ok(()),
        }
    }
}
fn read(conn: &Connection, id: &str) -> Result<Bot, BotError> {
    let document: String = conn
        .query_row("SELECT document_json FROM bots WHERE id=?1", [id], |row| {
            row.get(0)
        })
        .optional()
        .map_err(store_error)?
        .ok_or(BotError::NotFound)?;
    serde_json::from_str(&document).map_err(store_error)
}
fn write_error(error: rusqlite::Error, bot_type: BotType) -> BotError {
    match &error {
        rusqlite::Error::SqliteFailure(code, _)
            if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            BotError::TypeExists { bot_type }
        }
        _ => store_error(error),
    }
}
pub(crate) fn create_at(path: &Path, definition: BotInput, now: i64) -> Result<Bot, BotError> {
    definition.validate()?;
    let bot = Bot {
        id: uuid::Uuid::now_v7().to_string(),
        definition,
        previous_bindings: Vec::new(),
        coordination_repositories: Vec::new(),
        created_ms: now,
        updated_ms: now,
        deleted_ms: None,
    };
    connect(path)?
        .execute(
            "INSERT INTO bots(id,bot_type,document_json) VALUES(?1,?2,?3)",
            params![
                bot.id,
                bot.definition.bot_type.as_str(),
                serde_json::to_string(&bot).map_err(store_error)?
            ],
        )
        .map_err(|error| write_error(error, bot.definition.bot_type))?;
    Ok(bot)
}
pub(crate) fn get_at(path: &Path, id: &str) -> Result<Bot, BotError> {
    read(&connect(path)?, id)
}
pub(crate) fn list_at(path: &Path, include_deleted: bool) -> Result<Vec<Bot>, BotError> {
    let conn = connect(path)?;
    let mut statement = conn
        .prepare("SELECT document_json FROM bots WHERE ?1 OR deleted_ms IS NULL ORDER BY id")
        .map_err(store_error)?;
    statement
        .query_map([include_deleted], |row| row.get::<_, String>(0))
        .map_err(store_error)?
        .map(|row| serde_json::from_str(&row.map_err(store_error)?).map_err(store_error))
        .collect()
}
/// Serialize rotation with edits so every previous binding is retained.
pub(crate) fn update_at(
    path: &Path,
    id: &str,
    definition: BotInput,
    now: i64,
) -> Result<Bot, BotError> {
    definition.validate()?;
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let mut bot = read(&tx, id)?;
    if bot.deleted_ms.is_some() {
        return Err(BotError::NotFound);
    }
    if bot.definition.current_session_binding != definition.current_session_binding
        && bot.definition.current_session_binding.is_some()
        && tx.query_row("SELECT EXISTS(SELECT 1 FROM bot_runtime WHERE bot_id=?1 AND launch_json IS NOT NULL)", [id], |r|r.get::<_,bool>(0)).map_err(store_error)? {
        return Err(BotError::InvalidInput { error:"use bot rotation to replace a running bot binding".into() });
    }
    if bot.definition.current_session_binding != definition.current_session_binding
        && let Some(previous) = bot.definition.current_session_binding.take()
    {
        bot.previous_bindings.push(previous);
    }
    if bot.definition.harness != definition.harness
        || serde_json::to_value(&bot.definition.run_config).map_err(store_error)?
            != serde_json::to_value(&definition.run_config).map_err(store_error)?
        || bot.definition.boundary != definition.boundary
        || bot.definition.notes_folder != definition.notes_folder
        || bot.definition.repository_scope != definition.repository_scope
        || bot.definition.bot_type != definition.bot_type
    {
        tx.execute(
            "UPDATE bot_runtime SET launch_stale=1 WHERE bot_id=?1",
            [id],
        )
        .map_err(store_error)?;
    }
    if bot.definition.triggers_paused && !definition.triggers_paused {
        tx.execute("UPDATE bot_runtime SET fault=NULL WHERE bot_id=?1", [id])
            .map_err(store_error)?;
    }
    bot.definition = definition;
    let refusal = runtime::admission_reason(&tx, &bot)?;
    tx.execute(
        "UPDATE bot_runtime SET refusal=?2 WHERE bot_id=?1",
        params![id, refusal],
    )
    .map_err(store_error)?;
    bot.updated_ms = now;
    tx.execute(
        "UPDATE bots SET bot_type=?2,document_json=?3 WHERE id=?1",
        params![
            id,
            bot.definition.bot_type.as_str(),
            serde_json::to_string(&bot).map_err(store_error)?
        ],
    )
    .map_err(|error| write_error(error, bot.definition.bot_type))?;
    tx.commit().map_err(store_error)?;
    Ok(bot)
}
/// Idempotent retries must not extend the 30-day history window.
pub(crate) fn delete_at(path: &Path, id: &str, now: i64) -> Result<Bot, BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let mut bot = read(&tx, id)?;
    if bot.deleted_ms.is_none() {
        bot.deleted_ms = Some(now);
        bot.updated_ms = now;
        tx.execute(
            "UPDATE bots SET deleted_ms=?2,document_json=?3 WHERE id=?1",
            params![id, now, serde_json::to_string(&bot).map_err(store_error)?],
        )
        .map_err(store_error)?;
    }
    tx.commit().map_err(store_error)?;
    Ok(bot)
}
pub(crate) fn expire(path: &Path, cutoff_ms: i64) -> Result<usize, String> {
    let conn = crate::db::open_with(path, &crate::db::TUIC_SCHEMA)?;
    conn.execute(
        "DELETE FROM bot_questions WHERE delivered=1 AND answered_ms < ?1",
        [cutoff_ms],
    )
    .map_err(|error| error.to_string())?;
    conn.execute("DELETE FROM bots WHERE deleted_ms < ?1", [cutoff_ms])
        .map_err(|error| error.to_string())
}
#[cfg(test)]
mod tests;
