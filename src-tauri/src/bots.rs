//! Durable bot identities and session-attributed conversation history.
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
pub(crate) mod authority;
pub(crate) mod contracts;
mod credit;
mod fork;
pub(crate) mod handoff;
pub(crate) mod handoff_attempts;
pub(crate) mod handoffs;
pub(crate) mod history;
mod launch_failure;
pub(crate) mod model_settings;
pub(crate) mod permissions;
pub(crate) mod problem;
pub(crate) mod questions;
mod refused;
pub(crate) mod runtime;
pub(crate) mod sidebar;
pub(crate) mod tool_permissions;
mod transport;
pub(crate) mod work;
pub(crate) mod workspace;
pub(crate) use transport::*;
pub(crate) const SCHEMA: &str = "CREATE TABLE bots (
 id TEXT PRIMARY KEY, bot_type TEXT NOT NULL CHECK(bot_type IN ('orchestrator','architect')),
 deleted_ms INTEGER, document_json TEXT NOT NULL);
 CREATE UNIQUE INDEX bots_active_type ON bots(bot_type) WHERE deleted_ms IS NULL;
 CREATE INDEX bots_retention ON bots(deleted_ms);";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
    #[serde(default)]
    pub working_folder: String,
    pub notes_folder: String,
    #[serde(default)]
    pub boundary: String,
    pub triggers_paused: bool,
    pub contract_version: String,
    pub current_session_binding: Option<String>,
    /// Absent for a program that keeps its own settings, and for a bot from before this
    /// setting until its next start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<permissions::PermissionMode>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DeliveryLimit {
    pub id: String,
    pub revision: i64,
    /// Push the commit of an allowed delivery and open its pull request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub publish: bool,
    /// Review and merge pull requests with this workflow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewLimit>,
}
impl DeliveryLimit {
    pub(crate) fn pins(&self, id: &str, revision: i64) -> bool {
        self.id == id && self.revision == revision
    }
}
/// One trigger binding of the project, at the revision that the Owner allowed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ReviewLimit {
    pub binding: String,
    pub revision: i64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Bot {
    pub id: String,
    #[serde(flatten, deserialize_with = "saved_definition")]
    pub definition: BotInput,
    #[serde(default)]
    pub delivery_limits: std::collections::BTreeMap<String, DeliveryLimit>,
    /// The permission mode is the one that the bot had before it got a setting of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub permission_kept: bool,
    /// Not part of the form, so a save of the form cannot replace it.
    #[serde(
        default,
        skip_serializing_if = "model_settings::ModelSettings::is_empty"
    )]
    pub model_settings: model_settings::ModelSettings,
    pub previous_bindings: Vec<String>,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub deleted_ms: Option<i64>,
}
impl Bot {
    /// Whether a recorded session is this bot: its durable id, its current
    /// session or an earlier one.
    pub(crate) fn owns_session(&self, session: &str) -> bool {
        self.id == session
            || self.definition.current_session_binding.as_deref() == Some(session)
            || self.previous_bindings.iter().any(|id| id == session)
    }
}
/// Both transports serialize this exact error shape.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BotError {
    TypeExists {
        bot_type: BotType,
    },
    NotFound,
    InvalidInput {
        error: String,
    },
    Store {
        error: String,
    },
    /// The bot's program failed; `error` is its raw text.
    Program {
        failure: launch_failure::LaunchFailure,
        error: String,
    },
}
impl std::fmt::Display for BotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TypeExists { .. } => f.write_str("An active bot of this type already exists"),
            Self::NotFound => f.write_str("Bot not found"),
            Self::InvalidInput { error } | Self::Store { error } | Self::Program { error, .. } => {
                f.write_str(error)
            }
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
            Self::Store { error } | Self::Program { error, .. } => {
                serde_json::json!({"code":"store", "error":error})
            }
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
/// Bots of 2.1.6 have no working folder in their record: they ran in the AI Chat workspace.
/// Such a bot keeps the folder of its last start. Every later save writes the field, so a bot
/// that has one, chosen or default, does not change; one that never started gets the default.
pub(crate) const KEEP_LAST_FOLDER: &str =
    "UPDATE bots SET document_json=json_set(document_json,'$.workingFolder',
 (SELECT json_extract(r.launch_json,'$.root') FROM bot_runtime r WHERE r.bot_id=bots.id))
 WHERE json_extract(document_json,'$.workingFolder') IS NULL AND EXISTS(
 SELECT 1 FROM bot_runtime r WHERE r.bot_id=bots.id AND
 CASE WHEN json_valid(r.launch_json) THEN json_type(r.launch_json,'$.root')='text' ELSE 0 END);";

fn default_working_folder() -> String {
    crate::fs::get_home_directory().unwrap_or_default()
}

/// Missing working folders in saved records retain the pre-existing home default.
/// Empty new-bot input instead asks create_at to allocate a distinct folder.
fn saved_definition<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BotInput, D::Error> {
    let mut definition = BotInput::deserialize(deserializer)?;
    if definition.working_folder.is_empty() {
        definition.working_folder = default_working_folder();
    }
    Ok(definition)
}

#[derive(Serialize)]
pub(crate) struct RegisteredRepository {
    pub name: String,
    pub path: String,
}

pub(crate) fn registered_repositories() -> Vec<RegisteredRepository> {
    let registered = crate::config::load_repositories();
    let mut repositories: Vec<_> = registered["repos"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, metadata)| metadata["connectionId"].as_str().is_none())
        .map(|(path, metadata)| RegisteredRepository {
            name: metadata["displayName"]
                .as_str()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    Path::new(path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                }),
            path: path.clone(),
        })
        .collect();
    repositories.sort_by(|a, b| a.path.cmp(&b.path));
    repositories
}

pub(crate) fn registered_project(path: &str) -> Option<std::path::PathBuf> {
    if !Path::new(path).is_absolute() {
        return None;
    }
    let requested = tuic_ipc::paths::canonical_path(path).ok()?;
    registered_repositories()
        .iter()
        .any(|r| tuic_ipc::paths::canonical_path(&r.path).ok().as_ref() == Some(&requested))
        .then_some(requested)
}

pub(crate) fn is_bot_peer(peer: &str) -> Result<bool, String> {
    bot_for_peer(peer).map(|bot| bot.is_some())
}

/// The active bots by durable id, for the sender and the address of a mail. A name or a
/// session that a peer registered is its own claim, so neither counts.
pub(crate) struct ActiveBots(Vec<Bot>);
impl ActiveBots {
    pub(crate) fn read() -> Self {
        let path = crate::db::path(crate::db::TUIC_DB);
        if !path.exists() {
            return Self(vec![]);
        }
        Self(list_at(&path, false).unwrap_or_else(|error| {
            tracing::warn!(source="bots",error=?error,"Cannot read the bots for a mail");
            vec![]
        }))
    }
    pub(crate) fn of(&self, sender: &str) -> Option<(&str, BotType)> {
        let bot = self.0.iter().find(|bot| bot.id == sender)?;
        Some((&bot.definition.name, bot.definition.bot_type))
    }
    pub(crate) fn get(&self, id: &str) -> Option<&Bot> {
        self.0.iter().find(|bot| bot.id == id)
    }
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Bot> {
        self.0.iter()
    }
    /// The store allows one active bot of each type.
    pub(crate) fn orchestrator(&self) -> Option<&Bot> {
        let mut bots = self.0.iter();
        bots.find(|bot| bot.definition.bot_type == BotType::Orchestrator)
    }
}

/// The active bot behind a peer identity: its durable id or its current session.
pub(crate) fn bot_for_peer(peer: &str) -> Result<Option<Bot>, String> {
    list_at(&crate::db::path(crate::db::TUIC_DB), false)
        .map(|bots| {
            bots.into_iter().find(|bot| {
                bot.id == peer || bot.definition.current_session_binding.as_deref() == Some(peer)
            })
        })
        .map_err(|error| error.to_string())
}

impl BotInput {
    fn working_root(&self) -> Result<std::path::PathBuf, BotError> {
        let path = Path::new(self.working_folder.trim());
        if !path.is_absolute() || !path.is_dir() {
            return Err(BotError::InvalidInput {
                error: format!(
                    "Working folder must be an existing absolute folder: {}",
                    path.display()
                ),
            });
        }
        tuic_ipc::paths::canonical_path(path).map_err(|error| {
            tracing::warn!(source="bots",%error,"Cannot resolve the bot working folder");
            BotError::InvalidInput {
                error: format!("Working folder is unavailable: {}", path.display()),
            }
        })
    }
    fn agent(&self) -> Result<crate::acp_chat::ChatAgent, BotError> {
        serde_json::from_value(serde_json::Value::String(self.harness.clone())).map_err(|_| {
            BotError::InvalidInput {
                error: format!("Unsupported ACP bot harness: {}", self.harness),
            }
        })
    }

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
        } else if self.agent().is_err() {
            Some("Bot harness must be an ACP agent: ego, codex, claude, agy or grok")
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
pub(crate) fn create_at(path: &Path, mut definition: BotInput, now: i64) -> Result<Bot, BotError> {
    definition.validate()?;
    let own_folder = definition.working_folder.trim().is_empty();
    if !own_folder {
        definition.working_root()?;
    }
    let mut conn = connect(path)?;
    let id = uuid::Uuid::now_v7().to_string();
    if own_folder {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        definition.working_folder = tuic_ipc::paths::canonical_path(parent)
            .map_err(store_error)?
            .join("bot-workspaces")
            .join(&id)
            .to_string_lossy()
            .into_owned();
    }
    let bot = Bot {
        id,
        definition,
        delivery_limits: Default::default(),
        permission_kept: false,
        model_settings: Default::default(),
        previous_bindings: Vec::new(),
        created_ms: now,
        updated_ms: now,
        deleted_ms: None,
    };
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    tx.execute(
        "INSERT INTO bots(id,bot_type,document_json) VALUES(?1,?2,?3)",
        params![
            bot.id,
            bot.definition.bot_type.as_str(),
            serde_json::to_string(&bot).map_err(store_error)?
        ],
    )
    .map_err(|error| write_error(error, bot.definition.bot_type))?;
    if own_folder {
        let folder = Path::new(&bot.definition.working_folder);
        std::fs::create_dir_all(folder.parent().expect("bot folder has a parent"))
            .and_then(|_| std::fs::create_dir(folder))
            .map_err(|error| {
                store_error(format!(
                    "Cannot create the bot working folder {}: {error}",
                    folder.display()
                ))
            })?;
    }
    tx.commit().map_err(store_error)?;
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
    mut definition: BotInput,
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
    if bot.definition.working_folder != definition.working_folder {
        definition.working_root()?;
    }
    let launched = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM bot_runtime WHERE bot_id=?1 AND launch_json IS NOT NULL)",
            [id],
            |r| r.get::<_, bool>(0),
        )
        .map_err(store_error)?;
    let same_binding = bot.definition.current_session_binding == definition.current_session_binding;
    if same_binding && !launched && bot.definition.harness != definition.harness {
        // A launch snapshot names the program that owns a binding. Without one, the
        // next start cannot tell that the new program must not resume this session.
        definition.current_session_binding = None;
    }
    if !same_binding && bot.definition.current_session_binding.is_some() && launched {
        return Err(BotError::InvalidInput {
            error: "the bot has moved to another session since these settings were read; read them again and save. Only a rotation can replace the session".into(),
        });
    }
    if bot.definition.current_session_binding != definition.current_session_binding
        && let Some(previous) = bot.definition.current_session_binding.take()
    {
        bot.previous_bindings.push(previous);
    }
    // A save that does not name the mode must not return the bot to the program settings.
    definition.permission_mode = definition
        .permission_mode
        .or(bot.definition.permission_mode);
    let mode_changed = bot.definition.permission_mode != definition.permission_mode;
    if mode_changed || bot.definition.harness != definition.harness {
        bot.permission_kept = false;
    }
    if mode_changed
        || bot.definition.harness != definition.harness
        || serde_json::to_value(&bot.definition.run_config).map_err(store_error)?
            != serde_json::to_value(&definition.run_config).map_err(store_error)?
        || bot.definition.boundary != definition.boundary
        || bot.definition.working_folder != definition.working_folder
        || bot.definition.notes_folder != definition.notes_folder
        || bot.definition.repository_scope != definition.repository_scope
        || bot.definition.bot_type != definition.bot_type
    {
        if bot.definition.harness != definition.harness {
            runtime::keep_program_settings(&tx, &bot)?;
        }
        tx.execute(
            "UPDATE bot_runtime SET launch_stale=1 WHERE bot_id=?1",
            [id],
        )
        .map_err(store_error)?;
    }
    if bot.definition.triggers_paused && !definition.triggers_paused {
        tx.execute(
            "UPDATE bot_runtime SET fault=NULL,refusal=NULL WHERE bot_id=?1",
            [id],
        )
        .map_err(store_error)?;
    }
    bot.definition = definition;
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
/// A new delivery revision keeps what the Owner chose for GitHub. A withdrawal
/// removes both.
pub(crate) fn set_delivery_limit(
    id: &str,
    project: &str,
    limit: Option<DeliveryLimit>,
) -> Result<(), String> {
    change_delivery_limits(id, |limits| {
        let old = limits.remove(project);
        if let Some(mut limit) = limit {
            if let Some(old) = old {
                limit.publish = old.publish;
                limit.review = old.review;
            }
            limits.insert(project.into(), limit);
        }
        Ok(())
    })
}
/// `None` keeps a setting; `Some(None)` removes the review permission.
#[expect(
    clippy::option_option,
    reason = "omission keeps, null removes, and a value replaces"
)]
pub(crate) fn set_publication_limit(
    id: &str,
    project: &str,
    publish: Option<bool>,
    review: Option<Option<ReviewLimit>>,
) -> Result<(), String> {
    change_delivery_limits(id, |limits| {
        let limit = limits
            .get_mut(project)
            .ok_or(crate::workflows::neutral_api::refusal::DELIVERY_PUBLISH_FIRST)?;
        if let Some(publish) = publish {
            limit.publish = publish;
        }
        if let Some(review) = review {
            limit.review = review;
        }
        Ok(())
    })
}
fn change_delivery_limits(
    id: &str,
    change: impl FnOnce(&mut std::collections::BTreeMap<String, DeliveryLimit>) -> Result<(), String>,
) -> Result<(), String> {
    let mut conn = connect(&crate::db::path(crate::db::TUIC_DB)).map_err(|e| e.to_string())?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let mut bot = read(&tx, id).map_err(|e| e.to_string())?;
    if bot.deleted_ms.is_some() || bot.definition.bot_type != BotType::Orchestrator {
        return Err(crate::workflows::neutral_api::refusal::DELIVERY_BOT_REQUIRED.into());
    }
    change(&mut bot.delivery_limits)?;
    tx.execute(
        "UPDATE bots SET document_json=?2 WHERE id=?1",
        params![id, serde_json::to_string(&bot).map_err(|e| e.to_string())?],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}
/// Idempotent retries must not extend the 30-day history window.
pub(crate) fn delete_at(path: &Path, id: &str, now: i64) -> Result<Bot, BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let mut bot = read(&tx, id)?;
    if bot.deleted_ms.is_none() {
        bot.delivery_limits.clear();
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
