//! Backend-owned bot connections: mounting or closing a view never owns their lifetime.
use super::{
    history::*,
    launch_failure::{LaunchFailure, notice},
    refused::{RefusedMessage, refused_messages},
    *,
};
use crate::{AppState, acp::*, acp_chat::ChatAgent};
use dashmap::DashMap;
use std::{path::PathBuf, sync::Arc};
use tokio::sync::{Mutex, watch};

#[cfg(test)]
#[path = "runtime_settings_tests.rs"]
mod settings_tests;

#[cfg(test)]
#[path = "runtime_deletion_tests.rs"]
mod deletion_tests;

#[cfg(test)]
#[path = "runtime_launch_tests.rs"]
mod launch_tests;

#[cfg(test)]
#[path = "runtime_submission_tests.rs"]
mod submission_tests;

#[derive(Default)]
pub(crate) struct BotRuntime {
    /// Serialize coordinator role changes with saved-terminal snapshot writes.
    pub(crate) saved_coordinator_roles: parking_lot::Mutex<()>,
    /// A known in-flight launch is not a lost acknowledgement. Never persisted:
    /// after a host restart the receipt must instead expose that uncertainty.
    pub(crate) launching: dashmap::DashSet<String>,
    locks: DashMap<String, Arc<Mutex<()>>>,
    /// How many callers want each bot to stop waiting for an answer of the user. A save also
    /// notifies it, without a caller.
    stops: DashMap<String, watch::Sender<usize>>,
    pub(crate) live: DashMap<String, Live>,
    /// The open fork of each bot's conversation, for the run of its process.
    pub(super) forks: DashMap<String, super::fork::Fork>,
}
/// Ends a start that waits for the user, also one that asks only later, until it is dropped.
struct StartStop(watch::Sender<usize>);
impl Drop for StartStop {
    fn drop(&mut self) {
        self.0.send_modify(|callers| *callers -= 1);
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Live {
    pub connection_id: AcpConnectionId,
    pub session_id: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Launch {
    #[serde(default)]
    agent: crate::acp_chat::ChatAgent,
    root: PathBuf,
    #[serde(default)]
    additional_directories: Vec<PathBuf>,
    executable: PathBuf,
    arguments: Vec<String>,
    engagement: super::contracts::LaunchContract,
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) permission_mode: Option<super::permissions::PermissionMode>,
    #[serde(default)]
    environment: std::collections::BTreeMap<String, String>,
    /// The last saved settings of this program, to go back to it. Written when another
    /// program is selected, see `keep_program_settings`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run_config: Option<crate::config::AgentRunConfig>,
    /// The bot's binding and the launch that owns it, when that is another program or
    /// another folder. It lasts until a new session replaces the binding, also over
    /// failed starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replaced: Option<(Box<Launch>, String)>,
}
impl Launch {
    /// The launch that created `session`, the current binding.
    fn owner_of(mut self, session: Option<&str>) -> Self {
        match self.replaced.take() {
            Some((owner, replaced)) if Some(replaced.as_str()) == session => *owner,
            _ => self,
        }
    }

    /// Whether `agent` can resume a session of this launch in `root`. A session belongs
    /// to its program and to the folder it was created in.
    fn can_resume_in(&self, agent: ChatAgent, root: &Path) -> bool {
        self.agent == agent && self.root == root
    }

    fn agent_definition(&self) -> AcpAgentDefinition {
        let mut args = self.arguments.clone();
        if self.agent == crate::acp_chat::ChatAgent::Ego {
            for directory in &self.additional_directories {
                args.extend([
                    "--allow-dir".into(),
                    format!("{}:rw", directory.to_string_lossy()),
                ]);
            }
        }
        AcpAgentDefinition {
            executable: self.executable.clone(),
            args,
            env: self.environment.clone(),
        }
    }

    fn session_authority(&self, supports_additional_directories: bool) -> AcpSessionAuthority {
        AcpSessionAuthority {
            cwd: self.root.clone(),
            additional_directories: if self.agent == crate::acp_chat::ChatAgent::Ego
                || !supports_additional_directories
            {
                vec![]
            } else {
                self.additional_directories.clone()
            },
            mcp_servers: vec![],
        }
    }
}
/// Only public field names leave the backend; active launch values stay private.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SettingsState {
    has_launch_snapshot: bool,
    pending_settings: Vec<&'static str>,
    comparison_available: bool,
}
// Resolve existing ancestors too: a new notes folder may not exist yet, and a
// symlinked ancestor must not hide an external notes root inside the working path.
fn notes_root(folder: &str) -> Result<PathBuf, BotError> {
    let path = Path::new(folder.trim());
    if !path.is_absolute() {
        return Err(BotError::InvalidInput {
            error: "Notes folder must be an absolute path".into(),
        });
    }
    let ancestor = path
        .ancestors()
        .find(|ancestor| ancestor.exists())
        .ok_or_else(|| store_error("Notes folder has no accessible ancestor"))?;
    let resolved = tuic_ipc::paths::canonical_path(ancestor)
        .map_err(store_error)?
        .join(path.strip_prefix(ancestor).map_err(store_error)?);
    let mut normalized = PathBuf::new();
    for component in resolved.components() {
        if component == std::path::Component::ParentDir {
            normalized.pop();
        } else {
            normalized.push(component.as_os_str());
        }
    }
    Ok(normalized)
}

fn launch_folders(bot: &Bot) -> Result<(PathBuf, Vec<PathBuf>), BotError> {
    let root = bot.definition.working_root()?;
    let notes = notes_root(&bot.definition.notes_folder)?;
    let additional_directories = if notes.starts_with(&root) {
        vec![]
    } else {
        vec![notes]
    };
    Ok((root, additional_directories))
}

/// The command `ego` means the ego executable from AI Chat settings.
pub(super) fn configured_executable<'a>(
    agent: crate::acp_chat::ChatAgent,
    command: &'a str,
    ego_executable: &'a str,
) -> &'a str {
    if agent == crate::acp_chat::ChatAgent::Ego && command == "ego" {
        ego_executable
    } else {
        command
    }
}

/// A paused bot never launches, so a save reports a missing adapter as the launch
/// would. A live process keeps the executable it started with and stays usable; the
/// save only settles the notice of an earlier program that did not start.
pub(super) fn record_setup(state: &AppState, path: &Path, bot: &Bot) -> Result<(), BotError> {
    if live_connection(state, &bot.id).is_some() {
        record_launch_outcome(path, &bot.id, None)?;
        return Ok(());
    }
    let ego_executable = state.config.read().ego_executable.clone();
    let agent = bot.definition.agent()?;
    let command = &bot.definition.run_config.command;
    let executable = configured_executable(agent, command, &ego_executable);
    let missing = crate::acp_chat::find_executable(agent, executable)
        .err()
        .map(|error| missing_program(agent, executable, error.message));
    record_launch_outcome(
        path,
        &bot.id,
        missing.map(|error| notice(&bot.definition, &error)),
    )?;
    Ok(())
}

/// The definition is already saved: a failed setup check must not fail the save.
pub(super) fn report_setup(state: &AppState, path: &Path, bot: &Bot) {
    if let Err(error) = record_setup(state, path, bot) {
        tracing::error!(source="bots",bot_id=%bot.id,error=?error,"Cannot record the bot setup check");
    }
}

pub(super) fn live_connection(state: &AppState, id: &str) -> Option<Live> {
    state
        .bots
        .live
        .get(id)
        .map(|row| row.clone())
        .filter(|live| {
            state
                .acp
                .snapshot(live.connection_id)
                .is_ok_and(|snapshot| snapshot.settlement.is_none())
        })
}

fn proposed_launch(
    path: &Path,
    config_dir: &Path,
    bot: &Bot,
    ego_executable: &str,
) -> Result<Launch, BotError> {
    let (root, additional_directories) = launch_folders(bot)?;
    let agent = bot.definition.agent()?;
    let command = &bot.definition.run_config.command;
    let executable = resolve_program(agent, configured_executable(agent, command, ego_executable))?;
    let mut arguments = bot.definition.run_config.args.clone();
    if arguments.is_empty() {
        arguments = agent.default_args();
    }
    if agent == crate::acp_chat::ChatAgent::Ego && arguments.first().is_some_and(|arg| arg == "acp")
    {
        arguments.remove(0);
    }
    Ok(Launch {
        agent,
        root,
        additional_directories,
        executable,
        arguments,
        engagement: super::contracts::for_launch(path, config_dir, &bot.id, None)
            .map_err(store_error)?
            .ok_or(BotError::NotFound)?,
        model: bot.definition.run_config.model.clone(),
        permission_mode: bot.definition.permission_mode,
        environment: bot.definition.run_config.env.clone().into_iter().collect(),
        run_config: None,
        replaced: None,
    })
}
pub(crate) fn settings_state(state: &AppState, bot: &Bot) -> Result<SettingsState, BotError> {
    let path = crate::db::path(crate::db::TUIC_DB);
    let saved: Option<String> = connect(&path)?
        .query_row(
            "SELECT launch_json FROM bot_runtime WHERE bot_id=?1",
            [&bot.id],
            |row| row.get(0),
        )
        .optional()
        .map_err(store_error)?
        .flatten();
    let Some(saved) = saved else {
        return Ok(SettingsState {
            has_launch_snapshot: false,
            pending_settings: vec![],
            comparison_available: true,
        });
    };
    let comparison = (|| {
        // Until its new session opens, a changed bot still runs the program that owns this one.
        let saved = serde_json::from_str::<Launch>(&saved)
            .map_err(store_error)?
            .owner_of(bot.definition.current_session_binding.as_deref());
        bot.definition.validate()?;
        let ego_executable = state.config.read().ego_executable.clone();
        let proposed = proposed_launch(&path, &crate::config::config_dir(), bot, &ego_executable)?;
        let fields = [
            ("agent", saved.agent != proposed.agent),
            ("workspaceRoot", saved.root != proposed.root),
            ("executable", saved.executable != proposed.executable),
            ("arguments", saved.arguments != proposed.arguments),
            ("environment", saved.environment != proposed.environment),
            ("model", saved.model != proposed.model),
            (
                "permissionMode",
                saved.permission_mode != proposed.permission_mode,
            ),
            (
                "engagement",
                serde_json::to_value(saved.engagement).map_err(store_error)?
                    != serde_json::to_value(proposed.engagement).map_err(store_error)?,
            ),
        ];
        Ok::<_, BotError>(
            fields
                .into_iter()
                .filter_map(|(name, changed)| changed.then_some(name))
                .collect(),
        )
    })();
    let comparison_available = comparison.is_ok();
    Ok(SettingsState {
        has_launch_snapshot: true,
        pending_settings: comparison.unwrap_or_default(),
        comparison_available,
    })
}
pub(super) async fn db<T: Send + 'static>(
    f: impl FnOnce(&Path) -> Result<T, BotError> + Send + 'static,
) -> Result<T, BotError> {
    tokio::task::spawn_blocking(move || f(&crate::db::path(crate::db::TUIC_DB)))
        .await
        .map_err(store_error)?
}
/// Run `work` to its end also when its caller goes away: a start can wait long for an answer
/// of the user, and a client that disconnects drops its request.
pub(crate) async fn detached<T: Send + 'static>(
    work: impl Future<Output = Result<T, BotError>> + Send + 'static,
) -> Result<T, BotError> {
    tokio::spawn(work).await.map_err(store_error)?
}
pub(super) fn acp_error(error: AcpClientError) -> BotError {
    BotError::Program {
        failure: LaunchFailure::of(&error),
        error: error.message,
    }
}
fn resolve_program(agent: ChatAgent, executable: &str) -> Result<PathBuf, BotError> {
    crate::acp_chat::resolve_executable(agent, executable)
        .map(PathBuf::from)
        .map_err(|error| missing_program(agent, executable, error.message))
}
pub(super) fn missing_program(agent: ChatAgent, executable: &str, error: String) -> BotError {
    BotError::Program {
        failure: LaunchFailure::missing(agent, executable),
        error,
    }
}
/// The process ended while a rotation asked it for the new session: nothing has changed yet.
fn stopped_in_rotation(program: ChatAgent, error: AcpClientError) -> BotError {
    if error.code != AcpClientErrorCode::TransportClosed {
        return acp_error(error);
    }
    tracing::warn!(source="bots",error=?error,"The bot program stopped during a rotation");
    let failure = LaunchFailure::HandoverEnded;
    BotError::Program {
        error: failure.text(program.name()),
        failure,
    }
}
/// The session option `id`, or `None` when the session does not offer it.
///
/// session/new and resume may return before ego's asynchronous config offer. This waits on
/// the journal, not a timer loop, so no prompt is sent with an option that is not set yet.
pub(super) async fn offered_option(
    state: &AppState,
    connection: AcpConnectionId,
    session: &str,
    id: &str,
) -> Result<Option<schema::SessionConfigOption>, BotError> {
    let mut events = state.acp.subscribe(connection, 0).map_err(acp_error)?;
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        loop {
            let snapshot = state.acp.snapshot(connection).map_err(acp_error)?;
            let attachment = snapshot
                .attachments
                .iter()
                .find(|a| a.session_id.to_string() == session)
                .ok_or(BotError::NotFound)?;
            if let Some(option) = attachment
                .config_options
                .iter()
                .find(|o| o.config_id.0.as_ref() == id)
            {
                return Ok(Some(option.clone()));
            }
            if let Some(reason) = &attachment.config_failure {
                return Err(store_error(format!(
                    "Bot session configuration failed: {reason}"
                )));
            }
            if !attachment.config_pending {
                return Ok(None);
            }
            if !matches!(events.next_frame().await, AcpStreamFrame::Event(_)) {
                return Err(store_error("Bot config offer stream ended or has a gap"));
            }
        }
    })
    .await
    .map_err(|_| store_error("Bot session configuration remained pending for 60 seconds"))?
}
/// The program and the permission mode of the running launch: a saved change waits for the
/// next process start.
pub(super) async fn running_mode(
    id: &str,
) -> Result<Option<(ChatAgent, super::permissions::PermissionMode)>, BotError> {
    let key = id.to_owned();
    let launch = db(move |path| last_launch(&connect(path)?, &key)).await?;
    Ok(launch.and_then(|launch| Some((launch.agent, launch.permission_mode?))))
}
pub(super) async fn apply_model(
    state: &AppState,
    connection: AcpConnectionId,
    session: &str,
    model: Option<String>,
) -> Result<(), BotError> {
    if let Some(model) = model {
        if offered_option(state, connection, session, "model")
            .await?
            .is_none()
        {
            return Err(store_error("Bot session does not offer model selection"));
        }
        state
            .acp
            .set_config_option(
                connection,
                schema::SetSessionConfigOptionRequest::new(
                    session.to_string(),
                    schema::SessionConfigId::new("model"),
                    schema::SessionConfigOptionValue::id(schema::SessionConfigValueId::new(model)),
                ),
            )
            .await
            .map_err(acp_error)?;
    }
    Ok(())
}
/// ACP retains the last turn receipt after settlement; presence alone is not busy.
pub(super) fn turn_is_idle(turn: Option<&AcpTurnSnapshot>) -> bool {
    turn.is_none_or(|turn| turn.state == AcpTurnState::Settled)
}
fn active(path: &Path, id: &str) -> Result<Bot, BotError> {
    let bot = get_at(path, id)?;
    if bot.deleted_ms.is_some() {
        return Err(BotError::NotFound);
    }
    Ok(bot)
}
fn ensure_row(conn: &Connection, id: &str) -> Result<(), BotError> {
    conn.execute("INSERT OR IGNORE INTO bot_runtime(bot_id) VALUES(?1)", [id])
        .map_err(store_error)?;
    Ok(())
}
/// The reason that refuses work of a paused bot.
pub(super) const PAUSED: &str = "Bot triggers are paused";
/// Read-only prerequisites also feed the handoff target projection. A missing runtime row
/// is ready to launch, not a reason to require an already running conversation.
pub(super) fn admission_reason(conn: &Connection, bot: &Bot) -> Result<Option<String>, BotError> {
    let fault: Option<String> = conn
        .query_row(
            "SELECT fault FROM bot_runtime WHERE bot_id=?1",
            [&bot.id],
            |row| row.get(0),
        )
        .optional()
        .map_err(store_error)?
        .flatten();
    Ok(fault.or_else(|| bot.definition.triggers_paused.then(|| PAUSED.to_owned())))
}
/// Whether new mail may start a turn of this bot. Records no refusal, unlike `admit_at`.
pub(crate) fn accepts_work_at(path: &Path, bot: &Bot) -> Result<bool, BotError> {
    Ok(admission_reason(&connect(path)?, bot)?.is_none())
}
/// The program of the bot's session. A saved program change does not count before it starts.
pub(crate) fn program_at(path: &Path, bot: &Bot) -> Result<ChatAgent, BotError> {
    let session = bot.definition.current_session_binding.as_deref();
    match last_launch(&connect(path)?, &bot.id)? {
        Some(launch) => Ok(launch.owner_of(session).agent),
        None => bot.definition.agent(),
    }
}
/// Refused work never reaches ACP; the reason is derived from its source facts.
pub(crate) fn admit_at(path: &Path, id: &str, now: i64) -> Result<Bot, BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let bot = read(&tx, id)?;
    if bot.deleted_ms.is_some() {
        return Err(BotError::NotFound);
    }
    ensure_row(&tx, id)?;
    let reason = admission_reason(&tx, &bot)?;
    if let Some(reason) = reason {
        let session = bot
            .definition
            .current_session_binding
            .as_deref()
            .unwrap_or("");
        append_refusal(&tx, id, session, &reason, now)?;
        tx.commit().map_err(store_error)?;
        return Err(BotError::InvalidInput { error: reason });
    }
    tx.commit().map_err(store_error)?;
    Ok(bot)
}
fn append_refusal(
    conn: &Connection,
    id: &str,
    session: &str,
    reason: &str,
    now: i64,
) -> Result<(), BotError> {
    super::history::append(
        conn,
        id,
        session,
        HistoryContent::NeedsYou {
            reason: reason.into(),
        },
        now,
    )?;
    Ok(())
}
/// The one thing that the user must know about a bot that does not work. A launch error comes
/// first until a turn ended after it: then a program runs, and the error can be only the
/// notice of a refused program change.
fn attention_reason(
    conn: &Connection,
    path: &Path,
    bot: &Bot,
    refusal: Option<String>,
) -> Result<Option<String>, BotError> {
    if let Some(reason) = &refusal
        && !super::history::turn_since_refusal(conn, &bot.id, reason, false)?
    {
        return Ok(refusal);
    }
    let admission = admission_reason(conn, bot)?;
    if admission.is_none()
        && let Some(notice) = super::history::stuck_notice(conn, path, bot)?
    {
        return Ok(Some(notice));
    }
    Ok(refusal.or(admission))
}
/// See [`attention_reason`].
pub(super) fn attention_at(path: &Path, bot: &Bot) -> Result<Option<String>, BotError> {
    let conn = connect(path)?;
    let refusal: Option<String> = conn
        .query_row(
            "SELECT refusal FROM bot_runtime WHERE bot_id=?1",
            [&bot.id],
            |row| row.get(0),
        )
        .optional()
        .map_err(store_error)?
        .flatten();
    attention_reason(&conn, path, bot, refusal)
}
pub(crate) fn refusals_at(path: &Path) -> Result<Vec<(String, String, String)>, BotError> {
    list_at(path, false)?
        .into_iter()
        .filter_map(|bot| match attention_at(path, &bot) {
            Ok(Some(reason)) => Some(Ok((bot.id, bot.definition.name, reason))),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        })
        .collect()
}

pub(crate) fn record_at(
    path: &Path,
    id: &str,
    session: &str,
    event: AcpEventEnvelope,
    now: i64,
) -> Result<(), BotError> {
    // Only the live binding's own events are accepted, including after a replacement.
    if event
        .session_id
        .as_ref()
        .map(ToString::to_string)
        .as_deref()
        != Some(session)
    {
        return Ok(());
    }
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let bot = read(&tx, id)?;
    if bot.deleted_ms.is_some()
        || bot.definition.current_session_binding.as_deref() != Some(session)
    {
        return Ok(());
    }
    ensure_row(&tx, id)?;
    super::history::append(
        &tx,
        id,
        session,
        HistoryContent::Event {
            event: Box::new(event),
        },
        now,
    )?;
    tx.commit().map_err(store_error)?;
    Ok(())
}
/// What [`carried_text`] reads from the history.
pub(super) enum Remembered<'a> {
    Event(&'a AcpClientEvent),
    /// A notice that TUIC wrote about unfinished work: the one that an earlier rotation
    /// carried, or the interruption of a request.
    Unfinished(&'a str),
}
impl<'a> From<&'a AcpClientEvent> for Remembered<'a> {
    fn from(event: &'a AcpClientEvent) -> Self {
        Self::Event(event)
    }
}
/// Fold retained reply chunks by message id, then carry recent whole messages only. The
/// prompt of an earlier rotation only repeats messages that the history still has.
pub(super) fn carried_text<'a, T: Into<Remembered<'a>>>(
    history: impl IntoIterator<Item = T>,
) -> Result<Vec<String>, BotError> {
    let mut memory = Vec::<String>::new();
    let mut messages = std::collections::HashMap::<String, usize>::new();
    for remembered in history {
        let event = match remembered.into() {
            Remembered::Event(event) => event,
            Remembered::Unfinished(notice) => {
                memory.push(notice.into());
                continue;
            }
        };
        match event {
            AcpClientEvent::PromptSent { text } if text.starts_with(CARRIED_MEMORY) => {}
            AcpClientEvent::PromptSent { text } => memory.push(format!("User: {text}")),
            AcpClientEvent::SessionUpdate { update } => {
                let value = serde_json::to_value(update).map_err(store_error)?;
                let kind = value
                    .get("sessionUpdate")
                    .and_then(serde_json::Value::as_str);
                if !matches!(kind, Some("agent_message_chunk" | "agent_message")) {
                    continue;
                }
                let Some(content) = value.get("content") else {
                    continue;
                };
                let text = super::history::content_text(content);
                if text.is_empty() {
                    continue;
                }
                let index =
                    if let Some(id) = value.get("messageId").and_then(serde_json::Value::as_str) {
                        *messages.entry(id.into()).or_insert_with(|| {
                            memory.push("Bot: ".into());
                            memory.len() - 1
                        })
                    } else {
                        memory.push("Bot: ".into());
                        memory.len() - 1
                    };
                if kind == Some("agent_message") {
                    // A complete message replaces its chunks rather than repeating them.
                    memory[index].truncate("Bot: ".len());
                }
                memory[index].push_str(&text);
            }
            _ => {}
        }
    }
    let mut bytes = 0;
    let mut keep_from = memory.len();
    for text in memory.iter().rev() {
        if bytes + text.len() > 24_000 {
            break;
        }
        bytes += text.len();
        keep_from -= 1;
    }
    memory.drain(..keep_from);
    Ok(memory)
}
/// What a new session of the same bot receives: recent conversation text and open tickets.
/// `attended`: see [`super::history::unfinished_work_at`].
async fn carried_memory(id: &str, attended: bool) -> Result<Carried, BotError> {
    let key = id.to_string();
    let (history, refused, unfinished) = db(move |path| {
        let history = history_at(path, &key, Some(1))?;
        let session = get_at(path, &key)?.definition.current_session_binding;
        let refused = refused_messages(&history.entries, session.as_deref());
        let unfinished = super::history::unfinished_work_at(path, &key, attended, &refused.turns)?;
        Ok((history, refused, unfinished))
    })
    .await?;
    let memory = {
        // Each notice once, where it was carried last.
        let mut notices: std::collections::HashSet<&str> =
            unfinished.as_deref().into_iter().collect();
        let mut remembered: Vec<_> = history
            .entries
            .iter()
            .rev()
            .filter_map(|entry| match &entry.content {
                // The message is in the text once, where a session took it in.
                HistoryContent::Event { event }
                    if matches!(event.event, AcpClientEvent::PromptSent { .. })
                        && refused
                            .turns
                            .contains(&(event.connection_id, event.turn_id)) =>
                {
                    None
                }
                HistoryContent::Event { event } => Some(Remembered::Event(&event.event)),
                HistoryContent::Rotation {
                    unfinished: Some(notice),
                    ..
                } if notices.insert(notice) => Some(Remembered::Unfinished(notice)),
                // Without it, the request looks like open work.
                HistoryContent::NeedsYou { reason }
                    if super::history::names_interrupted_request(reason) =>
                {
                    Some(Remembered::Unfinished(reason))
                }
                _ => None,
            })
            .collect();
        remembered.reverse();
        carried_text(remembered)?
    };
    let bytes: usize = memory.iter().map(String::len).sum();
    let mut carried = format!(
        "Recent conversation text only ({} UTF-8 bytes); older entries remain in the bot history.\n{}",
        bytes,
        memory.join("\n")
    );
    let key = id.to_string();
    let questions = db(move |path| {
        let conn = connect(path)?;
        let mut query = conn.prepare("SELECT id,question FROM bot_questions WHERE bot_id=?1 AND answer IS NULL ORDER BY created_ms,id").map_err(store_error)?;
        query.query_map([key], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>()).map_err(store_error)
    }).await?;
    if !questions.is_empty() {
        carried.push_str("\nUnanswered question tickets (settle only after the user answers):");
        for (id, question) in questions {
            carried.push_str(&format!("\nTicket {id}: {question}"));
        }
    }
    if let Some(unfinished) = &unfinished {
        carried.push('\n');
        carried.push_str(unfinished);
    }
    Ok(Carried {
        text: carried,
        unfinished,
        refused: refused.messages,
        uncertain: refused.uncertain,
    })
}
/// Give a new session the messages that the program refused in the previous one. They never
/// ran, and the carried text leaves them out.
async fn send_refused(
    state: &Arc<AppState>,
    id: &str,
    live: &Live,
    refused: Vec<RefusedMessage>,
    program: ChatAgent,
) -> Result<(), BotError> {
    for message in refused {
        let sent = state
            .acp
            .prompt_submission(
                live.connection_id,
                live.session_id.clone().into(),
                vec![schema::ContentBlock::Text(schema::TextContent::new(
                    message.text,
                ))],
                None,
                Some(message.idempotency_key),
            )
            .await;
        if let Err(error) = sent {
            report_undelivered(state, id, live, program).await?;
            return Err(acp_error(error));
        }
    }
    Ok(())
}
/// Name the refused messages that did not reach the new session.
async fn report_undelivered(
    state: &Arc<AppState>,
    id: &str,
    live: &Live,
    program: ChatAgent,
) -> Result<(), BotError> {
    // The notice leaves out the messages that the history shows as sent.
    if let Err(error) = BotRuntime::flush_history(state, id, live).await {
        tracing::warn!(source="bots",bot_id=%id,error=?error,"Cannot drain the history of the new bot session");
    }
    let key = id.to_string();
    db(move |path| {
        super::history::undelivered_at(path, &key, program.name(), crate::db::retention::now_ms())
    })
    .await?;
    crate::boss_attention::changed(state);
    Ok(())
}
fn memory_prompt(carried: &str) -> Vec<schema::ContentBlock> {
    vec![schema::ContentBlock::Text(schema::TextContent::new(
        format!("{CARRIED_MEMORY}\n{carried}"),
    ))]
}
const HANDOVER_ENDED: &str = "the program stopped before it accepted the conversation";
/// The end of a start by [`StartStop`] or by a save of another program.
fn stopped_start() -> BotError {
    BotError::Program {
        failure: LaunchFailure::Stopped,
        error: HANDOVER_ENDED.into(),
    }
}
fn start_stopped(error: &BotError) -> bool {
    matches!(
        error,
        BotError::Program {
            failure: LaunchFailure::Stopped,
            ..
        }
    )
}
/// Give the carried memory to a program that starts its first session of this bot. Only a
/// program that took it in has started: a refusal, for example of the account, fails the start.
///
/// A question of the program waits for the user without a limit. [`StartStop`] and a save of
/// another program end that wait.
async fn hand_over(
    state: &AppState,
    id: &str,
    live: &Live,
    program: ChatAgent,
    carried: &str,
) -> Result<(), BotError> {
    let mut stream = state
        .acp
        .subscribe(live.connection_id, 0)
        .map_err(acp_error)?;
    let turn = state
        .acp
        .prompt(
            live.connection_id,
            live.session_id.clone().into(),
            memory_prompt(carried),
        )
        .await
        .map_err(acp_error)?;
    let mut stops = state.bots.stops(id).subscribe();
    // The start read its settings before, so a stop or a save can already be there.
    stops.mark_changed();
    let mut questions = std::collections::HashSet::new();
    // The agent answers when it inserts the prompt, before any model work.
    let mut deadline = tokio::time::Instant::now() + INITIALIZE_TIMEOUT;
    let (failure, error) = loop {
        let frame = tokio::select! {
            // A question that is already in the stream stops the clock.
            biased;
            frame = stream.next_frame() => frame,
            () = tokio::time::sleep_until(deadline), if questions.is_empty() => {
                break (
                    LaunchFailure::HandoverTimeout,
                    "the program did not accept the conversation in time".into(),
                );
            }
            Ok(()) = stops.changed(), if !questions.is_empty() => {
                let stopped = *stops.borrow_and_update() > 0;
                let key = id.to_owned();
                if stopped
                    || db(move |path| Ok(active(path, &key)?.definition.agent()? != program)).await?
                {
                    return Err(stopped_start());
                }
                continue;
            }
        };
        match frame {
            AcpStreamFrame::Event(event) => match event.event {
                // The end of the process carries no turn and settles no prompt.
                AcpClientEvent::ConnectionState {
                    state:
                        AcpConnectionState::Closed
                        | AcpConnectionState::Failed
                        | AcpConnectionState::Killed,
                } => break (LaunchFailure::HandoverEnded, HANDOVER_ENDED.into()),
                AcpClientEvent::PermissionRequested { request_id, .. }
                | AcpClientEvent::ElicitationRequested { request_id, .. } => {
                    questions.insert(request_id);
                }
                AcpClientEvent::PermissionSettled { request_id, .. }
                | AcpClientEvent::ElicitationSettled { request_id, .. } => {
                    questions.remove(&request_id);
                    deadline = tokio::time::Instant::now() + INITIALIZE_TIMEOUT;
                }
                _ if event.turn_id != Some(turn) => {}
                AcpClientEvent::PromptAccepted { .. } => return Ok(()),
                AcpClientEvent::PromptRefused { message, code, .. }
                | AcpClientEvent::TurnFailed { message, code, .. } => {
                    break (LaunchFailure::refused(code), message);
                }
                _ => {}
            },
            AcpStreamFrame::Gap(error) => break (LaunchFailure::Other, error.message),
            AcpStreamFrame::End => break (LaunchFailure::HandoverEnded, HANDOVER_ENDED.into()),
        }
    };
    Err(BotError::Program { failure, error })
}
/// Close the replaced session and send the carried memory.
/// The new binding is committed and cannot be rolled back here; a failure leaves the bot
/// without its carried memory, so it needs the user.
async fn deliver_memory(
    state: &Arc<AppState>,
    id: String,
    live: &Live,
    replaced: String,
    carried: &str,
) -> Result<(), BotError> {
    let session = live.session_id.clone();
    let delivered = async {
        state
            .acp
            .detach(live.connection_id, AcpDetachKind::Close, replaced.into())
            .await?;
        state
            .acp
            .prompt(
                live.connection_id,
                session.clone().into(),
                memory_prompt(carried),
            )
            .await
            .map(drop)
    }
    .await
    .map_err(acp_error);
    if delivered.is_err() {
        let reason = "The bot moved to a new session, but its recent conversation was not carried over. Earlier context remains in the bot history; tell the bot what it still needs.".to_string();
        db(move |path| {
            append(
                &connect(path)?,
                &id,
                &session,
                HistoryContent::NeedsYou { reason },
                crate::db::retention::now_ms(),
            )
        })
        .await?;
        crate::boss_attention::changed(state);
    }
    delivered
}
async fn history_fault(
    state: &Arc<AppState>,
    id: String,
    connection: AcpConnectionId,
    reason: &str,
) {
    let reason = format!(
        "Bot history is incomplete: {reason}. Inspect the retained history, then pause and resume triggers to acknowledge the gap and retry."
    );
    let key = id.clone();
    if let Err(error) = db(move |path| {
        let conn = connect(path)?;
        ensure_row(&conn, &key)?;
        conn.execute(
            "UPDATE bot_runtime SET fault=?2 WHERE bot_id=?1",
            params![key, reason],
        )
        .map_err(store_error)?;
        Ok(())
    })
    .await
    {
        tracing::error!(source="bots",bot_id=%id,error=?error,"Cannot persist history failure");
    }
    crate::boss_attention::changed(state);
    // Not killed: only the agent can stop the command that its turn is running.
    let _ = state.acp.disconnect(connection).await;
}
/// The launch for the next process, and the version of the bot that it was made from. A
/// save can commit at any moment, so only the version of this transaction matches it.
fn saved_launch(
    path: &Path,
    config_dir: &Path,
    id: &str,
    proposed: impl FnOnce(&Bot) -> Result<Launch, BotError>,
) -> Result<(Bot, Launch), BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let mut bot = read(&tx, id)?;
    ensure_row(&tx, id)?;
    let (saved, stale): (Option<String>, bool) = tx
        .query_row(
            "SELECT launch_json,launch_stale FROM bot_runtime WHERE bot_id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(store_error)?;
    let previous = match saved.map(|json| serde_json::from_str::<Launch>(&json)) {
        Some(Err(error)) if !stale => return Err(store_error(error)),
        saved => saved.and_then(Result::ok),
    };
    let owner = previous
        .clone()
        .zip(bot.definition.current_session_binding.clone())
        .map(|(previous, binding)| (Box::new(previous.owner_of(Some(&binding))), binding));
    let mut launch = match previous {
        Some(previous) if !stale => previous,
        _ => proposed(&bot)?,
    };
    // The saved snapshot supplies worker inheritance, not the next process contract.
    launch.engagement = super::contracts::for_launch(path, config_dir, id, None)
        .map_err(store_error)?
        .ok_or(BotError::NotFound)?;
    (launch.root, launch.additional_directories) = launch_folders(&bot)?;
    launch.replaced = owner.filter(|(owner, _)| !owner.can_resume_in(launch.agent, &launch.root));
    for directory in &mut launch.additional_directories {
        std::fs::create_dir_all(&*directory).map_err(store_error)?;
        *directory = tuic_ipc::paths::canonical_path(&*directory).map_err(store_error)?;
    }
    launch.executable = resolve_program(launch.agent, &launch.executable.to_string_lossy())?;
    tx.execute(
        "UPDATE bot_runtime SET launch_json=?2,launch_stale=0 WHERE bot_id=?1",
        params![id, serde_json::to_string(&launch).map_err(store_error)?],
    )
    .map_err(store_error)?;
    bot.definition.contract_version = launch.engagement.binding.version.clone();
    tx.execute(
        "UPDATE bots SET document_json=?2 WHERE id=?1",
        params![id, serde_json::to_string(&bot).map_err(store_error)?],
    )
    .map_err(store_error)?;
    tx.commit().map_err(store_error)?;
    Ok((bot, launch))
}
pub(super) fn last_launch(conn: &Connection, id: &str) -> Result<Option<Launch>, BotError> {
    let saved: Option<String> = conn
        .query_row(
            "SELECT launch_json FROM bot_runtime WHERE bot_id=?1",
            [id],
            |row| row.get(0),
        )
        .optional()
        .map_err(store_error)?
        .flatten();
    // An unreadable launch names no program; the next start reports it.
    Ok(saved.and_then(|json| serde_json::from_str(&json).ok()))
}
/// Keep the settings of the last started program in its launch. `bot` is the version before
/// another program is selected.
pub(super) fn keep_program_settings(conn: &Connection, bot: &Bot) -> Result<(), BotError> {
    let Some(mut launch) = last_launch(conn, &bot.id)? else {
        return Ok(());
    };
    let agent = bot.definition.agent()?;
    // A program that was selected and never started owns nothing to go back to.
    if launch.agent == agent {
        // After a failed start in another folder, the session still has its own launch.
        if let Some((owner, _)) = &mut launch.replaced
            && owner.agent == agent
        {
            owner.run_config = Some(bot.definition.run_config.clone());
        }
        launch.run_config = Some(bot.definition.run_config.clone());
        conn.execute(
            "UPDATE bot_runtime SET launch_json=?2 WHERE bot_id=?1",
            params![bot.id, serde_json::to_string(&launch).map_err(store_error)?],
        )
        .map_err(store_error)?;
    }
    Ok(())
}
/// Whether the saved program is not the one that owns the bot's session.
fn program_changed(conn: &Connection, bot: &Bot) -> Result<bool, BotError> {
    let agent = bot.definition.agent()?;
    let session = bot.definition.current_session_binding.as_deref();
    Ok(last_launch(conn, &bot.id)?.is_some_and(|launch| launch.owner_of(session).agent != agent))
}
/// Whether the next process start opens a new session: the saved program or the saved
/// working folder is not the one of the bot's session.
fn session_change_waits(conn: &Connection, bot: &Bot) -> Result<bool, BotError> {
    let Some(launch) = last_launch(conn, &bot.id)? else {
        return Ok(false);
    };
    let session = bot.definition.current_session_binding.as_deref();
    let owner = launch.owner_of(session);
    if session.is_none() {
        // No session belongs to a folder yet.
        return Ok(owner.agent != bot.definition.agent()?);
    }
    Ok(!owner.can_resume_in(bot.definition.agent()?, &bot.definition.working_root()?))
}
/// Whether the bot accepts work and must leave its session: the user saved another program,
/// or its program refuses the session.
fn session_change_due(path: &Path, id: &str) -> Result<bool, BotError> {
    let conn = connect(path)?;
    let bot = active(path, id)?;
    Ok(admission_reason(&conn, &bot)?.is_none()
        && (program_changed(&conn, &bot)? || leaves_uncertain_session(path, id)?))
}
/// Whether the program refuses the bot's session after a cut turn and a new one may replace it.
fn leaves_uncertain_session(path: &Path, id: &str) -> Result<bool, BotError> {
    let conn = connect(path)?;
    let bot = active(path, id)?;
    Ok(admission_reason(&conn, &bot)?.is_none()
        && super::history::session_uncertain(&conn, path, &bot)?
        && super::history::may_leave_uncertain_session(&conn, path, &bot)?)
}
/// The same for a session that the program refused at its resume. After a crash the history
/// does not hold the end of the cut turn.
fn may_replace_refused_session(path: &Path, id: &str) -> Result<bool, BotError> {
    let conn = connect(path)?;
    let bot = active(path, id)?;
    Ok(admission_reason(&conn, &bot)?.is_none()
        && super::history::may_leave_uncertain_session(&conn, path, &bot)?)
}
/// Select the program that owns the session again after `failed` could not start.
/// `false` when there is none, or when the user saved another program meanwhile.
fn restore_program(path: &Path, id: &str, failed: &BotInput, now: i64) -> Result<bool, BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let mut bot = read(&tx, id)?;
    let Some(session) = bot.definition.current_session_binding.clone() else {
        return Ok(false);
    };
    let Some(owner) = last_launch(&tx, id)?.map(|launch| launch.owner_of(Some(&session))) else {
        return Ok(false);
    };
    let Some(run_config) = owner.run_config.clone() else {
        return Ok(false);
    };
    if owner.agent == failed.agent()?
        || bot.definition.harness != failed.harness
        || serde_json::to_value(&bot.definition.run_config).map_err(store_error)?
            != serde_json::to_value(&failed.run_config).map_err(store_error)?
    {
        return Ok(false);
    }
    bot.definition.harness =
        serde_json::from_value(serde_json::to_value(owner.agent).map_err(store_error)?)
            .map_err(store_error)?;
    bot.definition.run_config = run_config;
    bot.updated_ms = now;
    // Other saved settings still wait for a process start, so the launch stays stale.
    tx.execute(
        "UPDATE bot_runtime SET launch_json=?2,launch_stale=1 WHERE bot_id=?1",
        params![id, serde_json::to_string(&owner).map_err(store_error)?],
    )
    .map_err(store_error)?;
    tx.execute(
        "UPDATE bots SET document_json=?2 WHERE id=?1",
        params![id, serde_json::to_string(&bot).map_err(store_error)?],
    )
    .map_err(store_error)?;
    tx.commit().map_err(store_error)?;
    Ok(true)
}
/// Retain the last launch error once; `true` when the visible outcome changed.
fn record_launch_outcome(path: &Path, id: &str, reason: Option<String>) -> Result<bool, BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let bot = read(&tx, id)?;
    ensure_row(&tx, id)?;
    let failed = reason.is_some();
    let previous: Option<String> = tx
        .query_row(
            "SELECT refusal FROM bot_runtime WHERE bot_id=?1",
            [id],
            |row| row.get(0),
        )
        .map_err(store_error)?;
    // This column retains only the last launch error, not admission state.
    if reason == previous {
        return Ok(false);
    }
    tx.execute(
        "UPDATE bot_runtime SET refusal=?2 WHERE bot_id=?1",
        params![id, reason],
    )
    .map_err(store_error)?;
    if failed && let Some(reason) = reason {
        append_refusal(
            &tx,
            id,
            bot.definition
                .current_session_binding
                .as_deref()
                .unwrap_or(""),
            &reason,
            crate::db::retention::now_ms(),
        )?;
    }
    tx.commit().map_err(store_error)?;
    Ok(true)
}
pub(crate) fn repositories_text() -> Result<String, BotError> {
    Ok(format!(
        "\n## Registered repositories\n\nNames and absolute paths: {}\nThis list is from the start of this process; repositories can be registered later. Before you refuse a repository as not registered, read the current list with `repo action=list`.\nBot story calls and workflow start_delivery, start_pr_review, delivery_runs, inspect, cancel and resolve_mutation calls require an explicit registered repository path; the working folder is not an implicit project.\n",
        serde_json::to_string(&super::registered_repositories()).map_err(store_error)?
    ))
}
impl BotRuntime {
    /// Whether ending the process of the bot's session would lose no work.
    pub(crate) fn at_rest(state: &AppState, live: &Live) -> bool {
        state
            .acp
            .snapshot(live.connection_id)
            .is_ok_and(|snapshot| {
                snapshot
                    .attachments
                    .iter()
                    .any(|a| a.session_id.to_string() == live.session_id && a.at_rest())
                    && snapshot.attachments.iter().all(|a| {
                        a.at_rest() || !state.acp.is_bot_fork(live.connection_id, &a.session_id)
                    })
            })
    }
    /// Refuse new work of a bot that is paused or has a retained failure.
    pub(super) async fn admit(state: &Arc<AppState>, id: &str) -> Result<Bot, BotError> {
        let key = id.to_string();
        let admitted = db(move |path| admit_at(path, &key, crate::db::retention::now_ms())).await;
        crate::boss_attention::changed(state);
        admitted
    }
    pub(super) fn lock(&self, id: &str) -> Arc<Mutex<()>> {
        self.locks.entry(id.into()).or_default().clone()
    }
    /// Whether a missing process of this bot is no failure: its start runs now, or this TUIC
    /// run has not reached the bot yet. A start that failed leaves its reason instead.
    pub(super) fn start_is_due(&self, id: &str) -> bool {
        // Whoever holds or awaits the bot lock has a clone of it.
        let taken = self
            .locks
            .get(id)
            .is_some_and(|lock| Arc::strong_count(&lock) > 1);
        taken || !self.live.contains_key(id)
    }
    fn stops(&self, id: &str) -> watch::Sender<usize> {
        self.stops.entry(id.into()).or_default().clone()
    }
    /// For a caller that needs the bot lock and must not wait for an answer of the user.
    fn stop_waiting_start(&self, id: &str) -> StartStop {
        let stops = self.stops(id);
        stops.send_modify(|callers| *callers += 1);
        StartStop(stops)
    }
    pub(crate) async fn ensure(state: &Arc<AppState>, id: String) -> Result<Live, BotError> {
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        Self::ensure_locked(state, id, false).await
    }
    /// The bot's session for a reader. It starts a missing process, but never a change of
    /// the session: that belongs to a save, a resume, the end of a turn and new work. Only a
    /// session that the program refuses is replaced here too, because it cannot be read.
    pub(crate) async fn session(state: &Arc<AppState>, id: String) -> Result<Live, BotError> {
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        if let Some(live) = live_connection(state, &id) {
            return Ok(live);
        }
        let key = id.clone();
        if db(move |path| session_change_waits(&connect(path)?, &active(path, &key)?)).await? {
            return Err(BotError::InvalidInput {
                error: "the saved program or working folder of this bot has not started yet; resume the bot if it is paused, then send it work or rotate its session".into(),
            });
        }
        Self::ensure_locked(state, id, false).await
    }
    /// Move the bot to its saved program when that program is not the running one, or to a new
    /// session when its program refuses the current one. A running turn delays this; its end
    /// calls here again.
    pub(super) fn follow_program(state: &Arc<AppState>, id: String) {
        // A start that waits for the user holds the bot lock and checks its program again.
        state.bots.stops(&id).send_modify(|_| {});
        let state = Arc::clone(state);
        tokio::spawn(async move {
            let lock = state.bots.lock(&id);
            let _guard = lock.lock().await;
            let key = id.clone();
            let result = match db(move |path| session_change_due(path, &key)).await {
                Ok(true) => Self::ensure_locked(&state, id.clone(), false)
                    .await
                    .map(drop),
                Ok(false) | Err(BotError::NotFound) => Ok(()),
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                tracing::warn!(source="bots",bot_id=%id,error=?error,"Cannot start the saved bot program");
            }
        });
    }
    /// `rotate` makes a process start open a new session also when the bot's session
    /// could be resumed.
    pub(super) async fn ensure_locked(
        state: &Arc<AppState>,
        id: String,
        rotate: bool,
    ) -> Result<Live, BotError> {
        let running = live_connection(state, &id).map(|live| live.connection_id);
        let key = id.clone();
        let mut bot = db(move |path| active(path, &key)).await?;
        let mut result = Self::launch_selected(state, &mut bot, rotate).await;
        if !rotate
            && let Err(BotError::Program {
                failure: LaunchFailure::SessionUncertain,
                error,
            }) = &result
        {
            tracing::warn!(source="bots",bot_id=%id,%error,"The bot program refuses the session after a cut turn");
            let key = id.clone();
            if db(move |path| may_replace_refused_session(path, &key)).await? {
                result = Self::launch_selected(state, &mut bot, true).await;
            } else {
                let key = id.clone();
                let stays = db(move |path| {
                    super::history::may_leave_uncertain_session(
                        &connect(path)?,
                        path,
                        &active(path, &key)?,
                    )
                    .map(|may_leave| !may_leave)
                })
                .await?;
                if stays && let Err(BotError::Program { failure, .. }) = &mut result {
                    *failure = LaunchFailure::StoppedTwice;
                }
            }
        }
        // The user or the quit ended the process, so the program did not fail: it stays
        // selected for the next start.
        let ended = |error: &BotError| state.acp.is_quitting() || start_stopped(error);
        if result.as_ref().is_err_and(ended) {
            return result;
        }
        let mut reason = result.as_ref().err().map(|error| {
            tracing::warn!(source="bots",bot_id=%id,error=?error,"The bot program did not start");
            notice(&bot.definition, error)
        });
        if let Some(failure) = &reason {
            let restored =
                {
                    let key = id.clone();
                    let failed = bot.definition.clone();
                    db(move |path| {
                        restore_program(path, &key, &failed, crate::db::retention::now_ms())
                    })
                    .await
                };
            match restored {
                Ok(true) => {
                    let key = id.clone();
                    let mut restored = db(move |path| active(path, &key)).await?;
                    result = Self::launch_selected(state, &mut restored, false).await;
                    reason = Some(match &result {
                        Err(error) if !ended(error) => {
                            tracing::warn!(source="bots",bot_id=%id,error=?error,"The previous bot program did not start");
                            format!("{failure} {}", notice(&restored.definition, error))
                        }
                        _ => format!(
                            "{failure} The bot continues with {}.",
                            restored.definition.agent()?.name()
                        ),
                    });
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::error!(source="bots",bot_id=%id,error=?error,"Cannot select the previous bot program again")
                }
            }
        }
        // A process that already ran proves nothing about the last start, so it must
        // not clear the notice of a program that did not start.
        if reason.is_none() && result.as_ref().ok().map(|live| live.connection_id) == running {
            return result;
        }
        let changed = db(move |path| record_launch_outcome(path, &id, reason)).await;
        match changed {
            Ok(true) => crate::boss_attention::changed(state),
            Err(error) => {
                tracing::error!(source="bots", error=?error, "Cannot retain bot launch outcome")
            }
            _ => {}
        }
        result
    }
    /// [`Self::launch_locked`], again when the user saved another program while the start
    /// waited for an answer. The caller then gets the session of that program.
    async fn launch_selected(
        state: &Arc<AppState>,
        bot: &mut Bot,
        rotate: bool,
    ) -> Result<Live, BotError> {
        loop {
            let result = Self::launch_locked(state, bot, rotate).await;
            if !result.as_ref().is_err_and(start_stopped)
                || state.acp.is_quitting()
                || *state.bots.stops(&bot.id).borrow() > 0
            {
                return result;
            }
            let key = bot.id.clone();
            if !db(move |path| accepts_work_at(path, &active(path, &key)?)).await? {
                return result;
            }
        }
    }
    /// `bot` becomes the version that the process was started from.
    async fn launch_locked(
        state: &Arc<AppState>,
        bot: &mut Bot,
        rotate: bool,
    ) -> Result<Live, BotError> {
        let id = bot.id.clone();
        if let Some(live) = live_connection(state, &id) {
            let key = id.clone();
            if !Self::at_rest(state, &live)
                || !db(move |path| session_change_due(path, &key)).await?
            {
                return Ok(live);
            }
        }
        let ego_executable = state.config.read().ego_executable.clone();
        let config_dir = crate::config::config_dir();
        let key = id.clone();
        let (read, mut launch) = db(move |path| {
            saved_launch(path, &config_dir, &key, |bot| {
                proposed_launch(path, &config_dir, bot, &ego_executable)
            })
        })
        .await?;
        *bot = read;
        if !launch.executable.is_file() {
            return Err(missing_program(
                launch.agent,
                &launch.executable.to_string_lossy(),
                "the ACP executable is not a file".into(),
            ));
        }
        launch.engagement.text.push_str(&repositories_text()?);
        // The program that ran the bot's session until now.
        let mut previous_program = launch.agent;
        let key = id.clone();
        let rotate = rotate || db(move |path| leaves_uncertain_session(path, &key)).await?;
        // The session that this start replaces instead of resuming it.
        let replaced = match launch.replaced.take() {
            Some((owner, session)) => {
                previous_program = owner.agent;
                Some(session)
            }
            None if rotate => bot.definition.current_session_binding.clone(),
            None => None,
        };
        // Such a start can wait for the user, and a pause or a deletion already waits for the
        // bot lock.
        if replaced.is_some() && *state.bots.stops(&id).borrow() > 0 {
            return Err(stopped_start());
        }
        // Every check above needs no process, so a missing adapter never stops the bot.
        // Mail and requests that arrive from here wait for the bot lock or in its inbox.
        if let Some(live) = live_connection(state, &id) {
            // A prompt by connection does not take the bot lock, so a turn can have started
            // since the first check. The change stays due until its new session opens.
            if !Self::at_rest(state, &live) {
                return Ok(live);
            }
            state
                .acp
                .kill(live.connection_id)
                .await
                .map_err(acp_error)?;
        }
        // Saved first: the resume below reads the accepted prompts from the history.
        if let Some(ended) = state.bots.live.get(&id).map(|row| row.clone())
            && state.acp.snapshot(ended.connection_id).is_ok()
            && let Err(error) = Self::flush_history(state, &id, &ended).await
        {
            // The collector already asks the user about a history gap, and an ended
            // journal cannot heal, so a gap must not block every later start.
            tracing::warn!(source="bots",bot_id=%id,error=?error,"Cannot drain the history of the ended bot session");
        }
        let connection = state
            .acp
            .connect_bot(
                launch.agent,
                &launch.agent_definition(),
                AcpConnectRequest {
                    root: launch.root.clone(),
                    env: None,
                },
                id.clone(),
                launch.engagement.clone(),
            )
            .await
            .map_err(acp_error)?;
        let authority = launch.session_authority(
            connection
                .capabilities
                .as_ref()
                .is_some_and(|caps| caps.additional_directories),
        );
        let mut stream = match state.acp.subscribe(connection.connection_id, 0) {
            Ok(stream) => stream,
            Err(error) => {
                let _ = state.acp.kill(connection.connection_id).await;
                return Err(acp_error(error));
            }
        };
        let session_result = async {
            let session = match &bot.definition.current_session_binding {
                Some(session) if replaced.is_none() => {
                    if !connection
                        .attachments
                        .iter()
                        .any(|a| a.session_id.to_string() == *session)
                    {
                        let key = id.clone();
                        let binding = session.clone();
                        let accepted =
                            db(move |path| accepted_prompts_at(path, &key, &binding)).await?;
                        state
                            .acp
                            .resume_with_accepted(
                                connection.connection_id,
                                session.clone().into(),
                                authority,
                                accepted,
                            )
                            .await
                            .map_err(acp_error)?;
                    }
                    session.clone()
                }
                current => {
                    let session = state
                        .acp
                        .new_session(connection.connection_id, authority)
                        .await
                        .map_err(acp_error)?
                        .session_id
                        .to_string();
                    if current.is_none() {
                        let key = id.clone();
                        let binding = session.clone();
                        db(move |path| {
                            let mut bot = active(path, &key)?;
                            bot.definition.current_session_binding = Some(binding);
                            update_at(path, &key, bot.definition, crate::db::retention::now_ms())
                        })
                        .await?;
                    }
                    session
                }
            };
            super::model_settings::apply(
                state,
                &id,
                connection.connection_id,
                &session,
                launch.agent,
                replaced.is_none() && bot.definition.current_session_binding.is_some(),
                launch.model,
            )
            .await?;
            super::permissions::apply(
                state,
                &id,
                connection.connection_id,
                &session,
                launch.agent,
                launch.permission_mode,
            )
            .await?;
            let live = Live {
                connection_id: connection.connection_id,
                session_id: session,
            };
            let mut carried = Carried::default();
            if replaced.is_some() {
                carried = carried_memory(&id, true).await?;
                hand_over(state, &id, &live, launch.agent, &carried.text).await?;
            }
            // The program can also end during a turn while TUIC runs. The workers do not
            // end with it, so only the first start of this TUIC run reports them.
            let (stopped, workers) = if state.bots.live.contains_key(&id) {
                (previous_program.name(), Vec::new())
            } else {
                ("TUIC", crate::agent_health::interrupted_workers(state, &id))
            };
            let key = id.clone();
            if let Err(error) = db(move |path| {
                interrupted_at(
                    path,
                    &key,
                    stopped,
                    &workers,
                    crate::db::retention::now_ms(),
                )
            })
            .await
            {
                tracing::warn!(%error, bot_id = %id, "Cannot record interrupted bot work");
            }
            // This start is a rotation. It commits after the interruption notice, which
            // reads the turns of the replaced binding. The recorder below reads this
            // connection from its first event, so it also keeps the prompt sent above.
            if let Some(old) = replaced {
                let key = id.clone();
                let new = live.session_id.clone();
                let refused = carried.refused.clone();
                db(move |path| {
                    rotate_at(
                        path,
                        &key,
                        &old,
                        &new,
                        &carried,
                        crate::db::retention::now_ms(),
                    )
                })
                .await?;
                // After the commit: from here on no start sends these messages again.
                send_refused(state, &id, &live, refused, launch.agent).await?;
            }
            Ok::<_, BotError>(live)
        }
        .await;
        let live = match session_result {
            Ok(live) => live,
            Err(error) => {
                let _ = state.acp.kill(connection.connection_id).await;
                return Err(error);
            }
        };
        state.bots.live.insert(id.clone(), live.clone());
        state.bots.forks.remove(&id);
        crate::boss_attention::changed(state);
        let owner = Arc::clone(state);
        let current = live.clone();
        tokio::spawn(async move {
            loop {
                match stream.next_frame().await {
                    AcpStreamFrame::Event(event) => {
                        let refresh_sidebar = matches!(
                            &event.event,
                            AcpClientEvent::ActivityChanged { .. }
                                | AcpClientEvent::ConnectionState { .. }
                                | AcpClientEvent::TurnSettled { .. }
                                | AcpClientEvent::TurnFailed { .. }
                        );
                        // Each of these can be the last work of the session.
                        let may_rest = matches!(
                            &event.event,
                            AcpClientEvent::TurnSettled { .. }
                                | AcpClientEvent::TurnFailed { .. }
                                | AcpClientEvent::PromptAccepted { .. }
                                | AcpClientEvent::PromptRefused { .. }
                                | AcpClientEvent::ActivityChanged { .. }
                                | AcpClientEvent::AttachmentState { .. }
                        );
                        let key = id.clone();
                        let session = event
                            .session_id
                            .as_ref()
                            .map(ToString::to_string)
                            .unwrap_or_default();
                        // Retrying the same source identity cannot duplicate a committed event.
                        // Keep the frame until the write succeeds rather than dropping it on BUSY.
                        let mut result = Ok(());
                        let forked = Self::record_fork(&owner, &id, &current, &event);
                        for attempt in 0..3 {
                            if forked {
                                break;
                            }
                            let key = key.clone();
                            let session = session.clone();
                            let event = event.clone();
                            result = db(move |path| {
                                record_at(
                                    path,
                                    &key,
                                    &session,
                                    *event,
                                    crate::db::retention::now_ms(),
                                )
                            })
                            .await;
                            if result.is_ok() {
                                break;
                            }
                            if attempt < 2 {
                                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                            }
                        }
                        if let Err(error) = result {
                            tracing::error!(source="bots",bot_id=%id,error=?error,"Bot history persistence failed");
                            history_fault(
                                &owner,
                                id.clone(),
                                current.connection_id,
                                "persistence failed",
                            )
                            .await;
                            break;
                        }
                        if refresh_sidebar {
                            crate::boss_attention::changed(&owner);
                        }
                        // A rotation replaces the session of this connection, so read it again.
                        if may_rest
                            && live_connection(&owner, &id)
                                .is_some_and(|live| Self::at_rest(&owner, &live))
                        {
                            Self::follow_program(&owner, id.clone());
                        }
                    }
                    AcpStreamFrame::Gap(error) => {
                        tracing::error!(source="bots",bot_id=%id,error=?error,"Bot history stream has a gap");
                        history_fault(
                            &owner,
                            id.clone(),
                            current.connection_id,
                            "event stream fell behind",
                        )
                        .await;
                        break;
                    }
                    AcpStreamFrame::End => break,
                }
            }
        });
        Ok(live)
    }
    /// The normal inbox forwarder must use the same bot admission as direct work.
    /// Non-bot peers retain the actor's existing idle-only wake behavior.
    pub(crate) async fn wake_idle_peer(
        state: &Arc<AppState>,
        peer: &str,
        ticket: Option<crate::acp::AcpWakeTicket>,
        notice: &str,
    ) -> Result<Option<AcpTurnId>, AcpClientError> {
        let key = peer.to_string();
        let is_bot = db(move |path| match get_at(path, &key) {
            Ok(_) => Ok(true),
            Err(BotError::NotFound) => Ok(false),
            Err(error) => Err(error),
        })
        .await
        .map_err(|error| AcpClientError::invalid_input(format!("Bot admission: {error:?}")))?;
        let lock = is_bot.then(|| state.bots.lock(peer));
        let _guard = match &lock {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        if is_bot {
            let key = peer.to_string();
            let admitted =
                db(move |path| admit_at(path, &key, crate::db::retention::now_ms())).await;
            crate::boss_attention::changed(state);
            admitted.map_err(|error| {
                AcpClientError::invalid_input(format!("Bot admission: {error:?}"))
            })?;
        }
        state.acp.wake_idle_peer(ticket, notice).await
    }
    /// Source keys make draining idempotent with the independent collector.
    /// A journal gap is an error: never replace/delete a binding with missing history.
    async fn flush_history(state: &Arc<AppState>, id: &str, live: &Live) -> Result<(), BotError> {
        let key = id.to_string();
        let connection = live.connection_id.to_string();
        let from = db(move |path| connect(path)?.query_row("SELECT COALESCE(MAX(json_extract(entry_json,'$.event.sequence')),0)+1 FROM bot_history WHERE bot_id=?1 AND json_extract(entry_json,'$.event.connectionId')=?2",params![key,connection],|r|r.get::<_,i64>(0)).map_err(store_error)).await?;
        let mut from = u64::try_from(from).map_err(store_error)?;
        loop {
            let page = state
                .acp
                .page(live.connection_id, from, None, None)
                .map_err(acp_error)?;
            for event in page.events {
                let key = id.to_string();
                let session = live.session_id.clone();
                db(move |path| {
                    record_at(path, &key, &session, event, crate::db::retention::now_ms())
                })
                .await?;
            }
            if page.next > page.latest {
                break;
            }
            from = page.next;
        }
        Ok(())
    }
    pub(crate) async fn submit(
        state: &Arc<AppState>,
        id: String,
        text: String,
    ) -> Result<AcpTurnId, BotError> {
        Self::submit_bound(state, id, text)
            .await
            .map(|(_, turn)| turn)
    }

    pub(crate) async fn submit_bound(
        state: &Arc<AppState>,
        id: String,
        text: String,
    ) -> Result<(Live, AcpTurnId), BotError> {
        Self::submit_request(state, id, text, None, None).await
    }

    pub(crate) async fn submit_request(
        state: &Arc<AppState>,
        id: String,
        text: String,
        steer_turn_id: Option<AcpTurnId>,
        idempotency_key: Option<String>,
    ) -> Result<(Live, AcpTurnId), BotError> {
        if text.trim().is_empty() {
            return Err(BotError::InvalidInput {
                error: "work must not be empty".into(),
            });
        }
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        Self::admit(state, &id).await?;
        let live = Self::ensure_locked(state, id.clone(), false).await?;
        let prompt = vec![schema::ContentBlock::Text(schema::TextContent::new(text))];
        // Admission above must refuse paused bots before steering can cancel a turn.
        let result = if let Some(turn_id) = steer_turn_id {
            state
                .acp
                .steer_submission(
                    live.connection_id,
                    live.session_id.clone().into(),
                    turn_id,
                    prompt,
                    None,
                    idempotency_key,
                )
                .await
        } else {
            state
                .acp
                .prompt_submission(
                    live.connection_id,
                    live.session_id.clone().into(),
                    prompt,
                    None,
                    idempotency_key,
                )
                .await
        };
        Ok((live, result.map_err(acp_error)?))
    }
    /// The rotation that the user starts.
    pub(crate) async fn rotate(state: &Arc<AppState>, id: String) -> Result<Live, BotError> {
        Self::rotate_session(state, id, true).await
    }
    /// The automatic rotation of a full session. Nobody may be present to answer, so
    /// background work that still runs does not make the bot wait for the user: the new
    /// session only learns about it.
    pub(crate) async fn rotate_full(state: &Arc<AppState>, id: String) -> Result<Live, BotError> {
        Self::rotate_session(state, id, false).await
    }
    async fn rotate_session(
        state: &Arc<AppState>,
        id: String,
        attended: bool,
    ) -> Result<Live, BotError> {
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        let admitted = Self::admit(state, &id).await?.definition;
        let program = admitted.agent()?;
        let binding = admitted.current_session_binding;
        // Without a process there is no session to rotate in. Its start is the rotation: it
        // must not depend on a resume, which the program can refuse at every start.
        let start = live_connection(state, &id).is_none();
        let live = Self::ensure_locked(state, id.clone(), start).await?;
        if binding.is_some_and(|binding| binding != live.session_id) {
            // The start or a saved program change that was due already was this rotation.
            return Ok(live);
        }
        let snapshot = state.acp.snapshot(live.connection_id).map_err(acp_error)?;
        let attachment = snapshot
            .attachments
            .iter()
            .find(|a| a.session_id.to_string() == live.session_id)
            .ok_or(BotError::NotFound)?;
        // A saved change that is still due waits for work of the running program. A new
        // session of that program would hide the change, and the saved program would then
        // try to resume a session that it does not own.
        let key = id.clone();
        let change_waits =
            db(move |path| program_changed(&connect(path)?, &active(path, &key)?)).await?;
        if change_waits || !turn_is_idle(attachment.active_turn.as_ref()) {
            return Err(BotError::InvalidInput {
                error: "wait for the bot turn to settle before rotation".into(),
            });
        }
        Self::flush_history(state, &id, &live).await?;
        let carried = carried_memory(&id, attended).await?;
        let refused = carried.refused.clone();
        let authority = AcpSessionAuthority {
            cwd: attachment.cwd.clone(),
            additional_directories: attachment.additional_directories.clone(),
            mcp_servers: vec![],
        };
        let next = state
            .acp
            .new_session(live.connection_id, authority)
            .await
            .map_err(|error| stopped_in_rotation(program, error))?
            .session_id
            .to_string();
        let model = super::model_settings::current_model(&attachment.config_options);
        super::model_settings::apply(state, &id, live.connection_id, &next, program, false, model)
            .await?;
        let mode = running_mode(&id).await?.map(|(_, mode)| mode);
        super::permissions::apply(state, &id, live.connection_id, &next, program, mode).await?;
        let key = id.clone();
        let old = live.session_id.clone();
        let new = next.clone();
        let account = carried.text.clone();
        // The memory prompt follows the commit on purpose: the recorder drops events of an
        // unadopted binding. A failure after the commit asks the user (decision 2026-12-18).
        if let Err(error) = db(move |path| {
            rotate_at(
                path,
                &key,
                &old,
                &new,
                &carried,
                crate::db::retention::now_ms(),
            )
        })
        .await
        {
            let _ = state
                .acp
                .detach(live.connection_id, AcpDetachKind::Close, next.into())
                .await;
            return Err(error);
        }
        let replacement = Live {
            connection_id: live.connection_id,
            session_id: next.clone(),
        };
        state.bots.live.insert(id.clone(), replacement.clone());
        let delivered =
            deliver_memory(state, id.clone(), &replacement, live.session_id, &account).await;
        if delivered.is_err() {
            report_undelivered(state, &id, &replacement, program).await?;
        }
        delivered?;
        send_refused(state, &id, &replacement, refused, program).await?;
        Ok(replacement)
    }
    pub(crate) async fn pause(
        state: &Arc<AppState>,
        id: String,
        paused: bool,
    ) -> Result<Bot, BotError> {
        let stop = paused.then(|| state.bots.stop_waiting_start(&id));
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        drop(stop);
        let owner = Arc::clone(state);
        let key = id.clone();
        let result = db(move |path| {
            let mut bot = active(path, &id)?;
            bot.definition.triggers_paused = paused;
            let updated = update_at(path, &id, bot.definition, crate::db::retention::now_ms())?;
            if !paused {
                // Resume clears the retained error, so a missing adapter must be reported again.
                report_setup(&owner, path, &updated);
            }
            Ok(updated)
        })
        .await;
        crate::boss_attention::changed(state);
        if !paused && result.is_ok() {
            Self::follow_program(state, key);
        }
        result
    }
    pub(crate) async fn delete(
        state: &Arc<AppState>,
        id: String,
        confirmed: bool,
    ) -> Result<Bot, BotError> {
        if !confirmed {
            return Err(BotError::InvalidInput {
                error: "confirm deletion of the bot and stop its child sessions".into(),
            });
        }
        let stop = state.bots.stop_waiting_start(&id);
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        drop(stop);
        let key = id.clone();
        let saved = db(move |path| get_at(path, &key)).await?;
        if saved.deleted_ms.is_some() {
            return Ok(saved);
        }
        // Stop the producer before enumerating its children, so deletion cannot leave
        // a child launched between the enumeration and main-session shutdown.
        let live = state
            .bots
            .live
            .get(&id)
            .map(|row| row.clone())
            .filter(|live| state.acp.snapshot(live.connection_id).is_ok())
            .or_else(|| {
                let snapshot = state.acp.peer_snapshot(&id)?;
                Some(Live {
                    connection_id: snapshot.connection_id,
                    session_id: saved.definition.current_session_binding.clone()?,
                })
            });
        if let Some(live) = live {
            state
                .acp
                .kill(live.connection_id)
                .await
                .map_err(acp_error)?;
            Self::flush_history(state, &id, &live).await?;
        }
        state.bots.live.remove(&id);
        state.bots.forks.remove(&id);
        Self::stop_children(state, &id).await?;
        let key = id.clone();
        let result = db(move |path| delete_at(path, &key, crate::db::retention::now_ms())).await?;
        // Disconnect retains active durable bots. Retire only after deletion commits.
        crate::mcp_http::retire_peer(state, &id, false);
        crate::boss_attention::changed(state);
        Ok(result)
    }
    pub(crate) async fn stop_children(
        state: &Arc<AppState>,
        id: &str,
    ) -> Result<Vec<String>, BotError> {
        let key = id.to_string();
        db(move |path| active(path, &key)).await?;
        // A worker's parent edge is removed at exit. Its live descendants still
        // carry the original bot identity, even when the transient chain is broken.
        let mut parents: Vec<String> = state
            .session_maps
            .session_states
            .iter()
            .filter(|row| {
                row.engagement_contract
                    .as_ref()
                    .is_some_and(|binding| binding.worker && binding.bot_id == id)
                    && (state.session_maps.sessions.contains_key(row.key())
                        || state
                            .acp
                            .peer_snapshot(row.key())
                            .is_some_and(|snapshot| snapshot.settlement.is_none()))
            })
            .map(|row| row.key().clone())
            .collect();
        parents.push(id.to_string());
        let mut stopped = Vec::new();
        while let Some(parent) = parents.pop() {
            if parent != id && !stopped.contains(&parent) {
                if let Some(snapshot) = state.acp.peer_snapshot(&parent) {
                    state
                        .acp
                        .kill(snapshot.connection_id)
                        .await
                        .map_err(acp_error)?;
                }
                crate::pty::kill_pty_core(state, &parent);
                stopped.push(parent.clone());
            }
            let children: Vec<String> = state
                .session_maps
                .session_parent
                .iter()
                .filter(|row| row.value() == &parent)
                .map(|row| row.key().clone())
                .collect();
            for child in children {
                if child == id || stopped.contains(&child) {
                    continue;
                }
                parents.push(child);
            }
        }
        Ok(stopped)
    }
}
/// Bots that did not start, with the version that failed and the time of the next try.
type Retries = DashMap<String, (i64, tokio::time::Instant)>;
/// Main bot sessions, unlike crashed workers, are resumed by their durable identity.
pub(crate) fn spawn(state: &Arc<AppState>) {
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let retries = Arc::new(Retries::default());
        // One task for each bot: a start that waits for the user must not hold the others.
        let mut resuming = std::collections::HashMap::<String, tokio::task::JoinHandle<()>>::new();
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        loop {
            tick.tick().await;
            match db(|path| list_at(path, false)).await {
                Ok(bots) => {
                    resuming.retain(|_, task| !task.is_finished());
                    retries.retain(|id, _| bots.iter().any(|bot| &bot.id == id));
                    for bot in bots {
                        if bot.definition.triggers_paused
                            || resuming.contains_key(&bot.id)
                            || retries.get(&bot.id).is_some_and(|retry| {
                                let (version, next) = *retry;
                                version == bot.updated_ms && next > tokio::time::Instant::now()
                            })
                        {
                            continue;
                        }
                        let id = bot.id.clone();
                        let task = resume(Arc::clone(&state), bot, Arc::clone(&retries));
                        resuming.insert(id, tokio::spawn(task));
                    }
                }
                Err(error) => tracing::warn!(source="bots",error=?error,"Cannot load bot sessions"),
            }
        }
    });
}
async fn resume(state: Arc<AppState>, bot: Bot, retries: Arc<Retries>) {
    let key = bot.id.clone();
    let faulted = db(move |path| {
        connect(path)?
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_runtime WHERE bot_id=?1 AND fault IS NOT NULL)",
                [key],
                |r| r.get::<_, bool>(0),
            )
            .map_err(store_error)
    })
    .await;
    if !matches!(faulted, Ok(false)) {
        return;
    }
    match BotRuntime::ensure(&state, bot.id.clone()).await {
        Ok(live) => {
            retries.remove(&bot.id);
            let full = state
                .acp
                .snapshot(live.connection_id)
                .ok()
                .and_then(|snapshot| {
                    snapshot
                        .attachments
                        .into_iter()
                        .find(|a| a.session_id.to_string() == live.session_id)
                })
                .is_some_and(|a| {
                    turn_is_idle(a.active_turn.as_ref())
                        && a.usage
                            .and_then(|u| u.context)
                            .is_some_and(|u| u.size > 0 && u.used >= u.size)
                });
            if full
                && !bot.definition.triggers_paused
                && let Err(error) = BotRuntime::rotate_full(&state, bot.id.clone()).await
            {
                tracing::warn!(source="bots",bot_id=%bot.id,error=?error,"Cannot rotate exhausted bot session");
            }
        }
        Err(error) => {
            retries.insert(
                bot.id.clone(),
                (
                    bot.updated_ms,
                    tokio::time::Instant::now() + std::time::Duration::from_secs(300),
                ),
            );
            tracing::warn!(source="bots",bot_id=%bot.id,error=?error,"Cannot resume bot session")
        }
    }
}

#[cfg(test)]
mod launch_edit_tests {
    use super::*;
    // N2 launch/restore seam: saved recipe + changed/missing/invalid contract.
    // Catches a process restart reusing the old contract or replacing its conversation.
    #[test]
    fn saved_launch_refreshes_contract_at_process_start() {
        use sha2::Digest;
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = dir.path().join(crate::db::TUIC_DB);
        let mut input = super::super::tests::input(BotType::Architect);
        input.working_folder = dir.path().to_string_lossy().into_owned();
        input.notes_folder = dir.path().join("notes").to_string_lossy().into_owned();
        let bot = create_at(&path, input, 1).unwrap();
        let executable = std::env::current_exe().unwrap();
        let original =
            proposed_launch(&path, dir.path(), &bot, executable.to_str().unwrap()).unwrap();
        let original_json = serde_json::to_value(&original).unwrap();
        let conn = connect(&path).unwrap();
        ensure_row(&conn, &bot.id).unwrap();
        conn.execute(
            "UPDATE bot_runtime SET launch_json=?2 WHERE bot_id=?1",
            params![bot.id, original_json.to_string()],
        )
        .unwrap();
        let override_dir = dir.path().join("engagement-contracts");
        std::fs::create_dir(&override_dir).unwrap();
        let override_path = override_dir.join("architect.md");
        let edited = format!(
            "{}\nProcess restart contract marker.\n",
            include_str!("../../engagement-contracts/architect-contract.md")
        );
        std::fs::write(&override_path, &edited).unwrap();
        // An edit does not alter the snapshot inherited during this process.
        assert_eq!(
            super::super::contracts::pinned_for_peer(&path, &bot.id)
                .unwrap()
                .unwrap()
                .text,
            original.engagement.text
        );
        let (_, refreshed) = saved_launch(&path, dir.path(), &bot.id, |_| {
            panic!("a saved recipe must not be rebuilt")
        })
        .unwrap();
        assert_eq!(
            refreshed.engagement.text,
            format!(
                "## TUIC engagement contract\n\nContract: architect · sha256:{} · bot\n\n{edited}\nConfigured notes folder: {}\n\nConfigured boundary: Stay within the agreed task\n",
                hex::encode(sha2::Sha256::digest(edited.as_bytes())),
                bot.definition.notes_folder
            )
        );
        let mut refreshed_json = serde_json::to_value(&refreshed).unwrap();
        refreshed_json["engagement"] = original_json["engagement"].clone();
        assert_eq!(refreshed_json, original_json);
        assert_eq!(
            get_at(&path, &bot.id)
                .unwrap()
                .definition
                .current_session_binding,
            Some("session-1".into())
        );
        std::fs::remove_file(&override_path).unwrap();
        assert_eq!(
            saved_launch(&path, dir.path(), &bot.id, |_| unreachable!())
                .unwrap()
                .1
                .engagement
                .text,
            original.engagement.text
        );
        std::fs::write(&override_path, "invalid contract").unwrap();
        assert_eq!(
            saved_launch(&path, dir.path(), &bot.id, |_| unreachable!())
                .err()
                .unwrap()
                .to_string(),
            format!(
                "Engagement contract {} is missing Reads",
                override_path.display()
            )
        );
    }
    // Catches: a save that commits while a process start has already read the bot, which
    // would pin the older program and start it again at every rest.
    #[test]
    fn a_save_during_a_start_selects_the_program() {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = dir.path().join(crate::db::TUIC_DB);
        let mut input = super::super::tests::input(BotType::Architect);
        input.notes_folder = dir.path().join("notes").to_string_lossy().into_owned();
        input.run_config.command = std::env::current_exe().unwrap().display().to_string();
        input.triggers_paused = false;
        let bot = create_at(&path, input, 1).unwrap();
        let start = || {
            saved_launch(&path, dir.path(), &bot.id, |bot| {
                proposed_launch(&path, dir.path(), bot, "")
            })
            .unwrap()
        };
        start();
        let mut save = bot.definition.clone();
        save.harness = "claude".into();
        let read_by_the_start = update_at(&path, &bot.id, save.clone(), 2).unwrap();
        save.harness = "codex".into();
        update_at(&path, &bot.id, save, 3).unwrap();
        assert_eq!(read_by_the_start.definition.harness, "claude");
        for _ in 0..2 {
            let (started, launch) = start();
            assert_eq!(launch.agent, crate::acp_chat::ChatAgent::Codex);
            assert_eq!(started.definition.harness, "codex");
        }
    }
    // Catches edits leaving a persisted launch snapshot pinned to the old executable.
    #[test]
    fn bot_edit_refreshes_the_next_launch_snapshot() {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = dir.path().join(crate::db::TUIC_DB);
        let executable = std::env::current_exe().unwrap();
        let old = dir
            .path()
            .join(format!("old{}", std::env::consts::EXE_SUFFIX));
        let new = dir
            .path()
            .join(format!("new{}", std::env::consts::EXE_SUFFIX));
        std::fs::copy(&executable, &old).unwrap();
        std::fs::copy(&executable, &new).unwrap();
        let mut input = super::super::tests::input(BotType::Architect);
        input.notes_folder = dir.path().join("notes").to_string_lossy().into_owned();
        let bot = create_at(&path, input, 1).unwrap();
        let proposed = |command: &Path| Launch {
            agent: crate::acp_chat::ChatAgent::Ego,
            root: dir.path().to_owned(),
            additional_directories: vec![],
            executable: command.into(),
            arguments: vec![],
            engagement: super::super::contracts::for_launch(&path, dir.path(), &bot.id, None)
                .unwrap()
                .unwrap(),
            model: None,
            permission_mode: None,
            environment: Default::default(),
            run_config: None,
            replaced: None,
        };
        assert_eq!(
            saved_launch(&path, dir.path(), &bot.id, |_| Ok(proposed(&old)))
                .unwrap()
                .1
                .executable,
            old
        );
        let mut edited = bot.definition;
        edited.run_config.command = new.to_string_lossy().into_owned();
        update_at(&path, &bot.id, edited, 2).unwrap();
        let retained: (String, bool) = connect(&path).unwrap().query_row(
            "SELECT json_extract(launch_json,'$.executable'),launch_stale FROM bot_runtime WHERE bot_id=?1",
            [&bot.id], |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(retained, (old.to_string_lossy().into_owned(), true));
        assert_eq!(
            saved_launch(&path, dir.path(), &bot.id, |_| Ok(proposed(&new)))
                .unwrap()
                .1
                .executable,
            new
        );
    }
}
