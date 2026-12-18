//! Backend-owned bot connections: mounting or closing a view never owns their lifetime.
use super::{history::*, *};
use crate::{AppState, acp::*};
use dashmap::DashMap;
use std::{path::PathBuf, sync::Arc};
use tokio::sync::Mutex;

#[cfg(test)]
#[path = "runtime_settings_tests.rs"]
mod settings_tests;

#[cfg(test)]
#[path = "runtime_deletion_tests.rs"]
mod deletion_tests;

#[derive(Default)]
pub(crate) struct BotRuntime {
    pub(crate) coordination: parking_lot::Mutex<()>,
    locks: DashMap<String, Arc<Mutex<()>>>,
    pub(crate) live: DashMap<String, Live>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Live {
    pub connection_id: AcpConnectionId,
    pub session_id: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Launch {
    root: PathBuf,
    executable: PathBuf,
    arguments: Vec<String>,
    engagement: super::contracts::LaunchContract,
    model: Option<String>,
    #[serde(default)]
    environment: std::collections::BTreeMap<String, String>,
}
/// Only public field names leave the backend; active launch values stay private.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SettingsState {
    has_launch_snapshot: bool,
    pending_settings: Vec<&'static str>,
    comparison_available: bool,
}
fn proposed_launch(
    path: &Path,
    config_dir: &Path,
    bot: &Bot,
    root: PathBuf,
    ego_executable: &str,
) -> Result<Launch, BotError> {
    let command = &bot.definition.run_config.command;
    let executable = PathBuf::from(if command == "ego" {
        ego_executable
    } else {
        command
    });
    let mut arguments = bot.definition.run_config.args.clone();
    if arguments.first().is_some_and(|arg| arg == "acp") {
        arguments.remove(0);
    }
    Ok(Launch {
        root,
        executable,
        arguments,
        engagement: super::contracts::for_launch(path, config_dir, &bot.id, None)
            .map_err(store_error)?
            .ok_or(BotError::NotFound)?,
        model: bot.definition.run_config.model.clone(),
        environment: bot.definition.run_config.env.clone().into_iter().collect(),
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
        let saved: Launch = serde_json::from_str(&saved).map_err(store_error)?;
        bot.definition.validate()?;
        let (configured, ego_executable) = {
            let config = state.config.read();
            (
                config.ai_chat_workspace.trim().to_owned(),
                config.ego_executable.clone(),
            )
        };
        // Unlike workspace_root at launch, a read must never create the configured folder.
        let root = if configured.is_empty() {
            dirs::home_dir().ok_or_else(|| store_error("Host home is unavailable"))?
        } else {
            PathBuf::from(configured)
        };
        if !root.is_absolute() || !root.is_dir() {
            return Err(store_error("Workspace is unavailable"));
        }
        let root = tuic_ipc::paths::canonicalize_verbatim(root).map_err(store_error)?;
        let proposed = proposed_launch(
            &path,
            &crate::config::config_dir(),
            bot,
            root,
            &ego_executable,
        )?;
        let fields = [
            ("workspaceRoot", saved.root != proposed.root),
            ("executable", saved.executable != proposed.executable),
            ("arguments", saved.arguments != proposed.arguments),
            ("environment", saved.environment != proposed.environment),
            ("model", saved.model != proposed.model),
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
async fn db<T: Send + 'static>(
    f: impl FnOnce(&Path) -> Result<T, BotError> + Send + 'static,
) -> Result<T, BotError> {
    tokio::task::spawn_blocking(move || f(&crate::db::path(crate::db::TUIC_DB)))
        .await
        .map_err(store_error)?
}
fn acp_error(error: AcpClientError) -> BotError {
    store_error(format!("ACP: {error:?}"))
}
async fn apply_model(
    state: &AppState,
    connection: AcpConnectionId,
    session: &str,
    model: Option<String>,
) -> Result<(), BotError> {
    if let Some(model) = model {
        // session/new and resume may return before ego's asynchronous config offer.
        // Wait on the journal, not a timer loop, and never prompt an unselected model.
        let mut events = state.acp.subscribe(connection, 0).map_err(acp_error)?;
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                let snapshot = state.acp.snapshot(connection).map_err(acp_error)?;
                let attachment = snapshot
                    .attachments
                    .iter()
                    .find(|a| a.session_id.to_string() == session)
                    .ok_or(BotError::NotFound)?;
                if attachment
                    .config_options
                    .iter()
                    .any(|o| o.config_id.0.as_ref() == "model")
                {
                    return Ok(());
                }
                if let Some(reason) = &attachment.config_failure {
                    return Err(store_error(format!(
                        "Bot model configuration failed: {reason}"
                    )));
                }
                if !attachment.config_pending {
                    return Err(store_error("Bot session does not offer model selection"));
                }
                if !matches!(events.next_frame().await, AcpStreamFrame::Event(_)) {
                    return Err(store_error("Bot config offer stream ended or has a gap"));
                }
            }
        })
        .await
        .map_err(|_| store_error("Bot model configuration remained pending for 60 seconds"))??;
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
    Ok(fault.or_else(|| {
        bot.definition
            .triggers_paused
            .then(|| "Bot triggers are paused".to_owned())
    }))
}
/// Admission and the durable refusal are one transaction. Refused work never reaches ACP.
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
    tx.execute(
        "UPDATE bot_runtime SET refusal=?2 WHERE bot_id=?1",
        params![id, reason],
    )
    .map_err(store_error)?;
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
pub(crate) fn refusals_at(path: &Path) -> Result<Vec<(String, String, String)>, BotError> {
    let conn = connect(path)?;
    let mut stmt = conn.prepare("SELECT b.id,b.document_json,r.refusal FROM bots b JOIN bot_runtime r ON r.bot_id=b.id WHERE b.deleted_ms IS NULL AND r.refusal IS NOT NULL").map_err(store_error)?;
    stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })
    .map_err(store_error)?
    .map(|row| {
        let (id, json, reason) = row.map_err(store_error)?;
        let bot: Bot = serde_json::from_str(&json).map_err(store_error)?;
        Ok((id, bot.definition.name, reason))
    })
    .collect()
}
pub(super) fn record_at(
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
/// Carry committed ACP v2 message text, never tool payloads or transient stream deltas.
pub(super) fn carried_text(event: &AcpClientEvent) -> Result<Option<String>, BotError> {
    match event {
        AcpClientEvent::PromptSent { text } => Ok(Some(format!("User: {text}"))),
        AcpClientEvent::SessionUpdate { update } => {
            let value = serde_json::to_value(update).map_err(store_error)?;
            if value
                .get("sessionUpdate")
                .and_then(serde_json::Value::as_str)
                != Some("agent_message")
            {
                return Ok(None);
            }
            let text = value
                .get("content")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter(|block| {
                    block.get("type").and_then(serde_json::Value::as_str) == Some("text")
                })
                .filter_map(|block| block.get("text").and_then(serde_json::Value::as_str))
                .collect::<String>();
            Ok((!text.is_empty()).then(|| format!("Bot: {text}")))
        }
        _ => Ok(None),
    }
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
            "UPDATE bot_runtime SET fault=?2,refusal=?2 WHERE bot_id=?1",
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
    let _ = state.acp.kill(connection).await;
}
fn saved_launch(
    path: &Path,
    id: &str,
    proposed: impl FnOnce() -> Result<Launch, BotError>,
) -> Result<Launch, BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    read(&tx, id)?;
    ensure_row(&tx, id)?;
    let saved: Option<String> = tx
        .query_row(
            "SELECT CASE WHEN launch_stale THEN NULL ELSE launch_json END FROM bot_runtime WHERE bot_id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(store_error)?;
    let launch = match saved {
        Some(json) => serde_json::from_str(&json).map_err(store_error)?,
        None => proposed()?,
    };
    tx.execute(
        "UPDATE bot_runtime SET launch_json=?2,launch_stale=0 WHERE bot_id=?1",
        params![id, serde_json::to_string(&launch).map_err(store_error)?],
    )
    .map_err(store_error)?;
    let mut bot = read(&tx, id)?;
    bot.definition.contract_version = launch.engagement.binding.version.clone();
    tx.execute(
        "UPDATE bots SET document_json=?2 WHERE id=?1",
        params![id, serde_json::to_string(&bot).map_err(store_error)?],
    )
    .map_err(store_error)?;
    tx.commit().map_err(store_error)?;
    Ok(launch)
}
impl BotRuntime {
    fn lock(&self, id: &str) -> Arc<Mutex<()>> {
        self.locks.entry(id.into()).or_default().clone()
    }
    pub(crate) async fn ensure(state: &Arc<AppState>, id: String) -> Result<Live, BotError> {
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        Self::ensure_locked(state, id).await
    }
    async fn ensure_locked(state: &Arc<AppState>, id: String) -> Result<Live, BotError> {
        let key = id.clone();
        let bot = db(move |path| active(path, &key)).await?;
        if let Some(live) = state.bots.live.get(&id).map(|row| row.clone())
            && state
                .acp
                .snapshot(live.connection_id)
                .is_ok_and(|s| s.settlement.is_none())
        {
            return Ok(live);
        }
        if bot.definition.harness != "ego" {
            return Err(BotError::InvalidInput {
                error: "Bot lifecycle requires the ACP ego harness".into(),
            });
        }
        let root = crate::acp_commands::workspace_root(state)
            .await
            .map_err(acp_error)?;
        let ego_executable = state.config.read().ego_executable.clone();
        let config_dir = crate::config::config_dir();
        let key = id.clone();
        let launch_bot = bot.clone();
        let launch = db(move |path| {
            saved_launch(path, &key, || {
                proposed_launch(path, &config_dir, &launch_bot, root, &ego_executable)
            })
        })
        .await?;
        let connection = state
            .acp
            .connect_bot(
                &EgoAcpConfig {
                    executable: launch.executable,
                    profile: String::new(),
                    master_prompt: String::new(),
                    ai_chat: false,
                },
                AcpConnectRequest {
                    root: launch.root.clone(),
                    env: Some(launch.environment),
                },
                id.clone(),
                launch.arguments,
                launch.engagement,
            )
            .await
            .map_err(acp_error)?;
        let mut stream = match state.acp.subscribe(connection.connection_id, 0) {
            Ok(stream) => stream,
            Err(error) => {
                let _ = state.acp.kill(connection.connection_id).await;
                return Err(acp_error(error));
            }
        };
        let authority = AcpSessionAuthority {
            cwd: launch.root,
            additional_directories: vec![],
            mcp_servers: vec![],
        };
        let session_result = async {
            let session = match &bot.definition.current_session_binding {
                Some(session) => {
                    if !connection
                        .attachments
                        .iter()
                        .any(|a| a.session_id.to_string() == *session)
                    {
                        state
                            .acp
                            .attach(
                                connection.connection_id,
                                AcpAttachKind::Resume,
                                session.clone().into(),
                                authority,
                            )
                            .await
                            .map_err(acp_error)?;
                    }
                    session.clone()
                }
                None => {
                    let session = state
                        .acp
                        .new_session(connection.connection_id, authority)
                        .await
                        .map_err(acp_error)?
                        .session_id
                        .to_string();
                    let key = id.clone();
                    let binding = session.clone();
                    db(move |path| {
                        let mut bot = active(path, &key)?;
                        bot.definition.current_session_binding = Some(binding);
                        update_at(path, &key, bot.definition, crate::db::retention::now_ms())
                    })
                    .await?;
                    session
                }
            };
            apply_model(state, connection.connection_id, &session, launch.model).await?;
            Ok::<_, BotError>(session)
        }
        .await;
        let session = match session_result {
            Ok(session) => session,
            Err(error) => {
                let _ = state.acp.kill(connection.connection_id).await;
                return Err(error);
            }
        };
        let live = Live {
            connection_id: connection.connection_id,
            session_id: session,
        };
        state.bots.live.insert(id.clone(), live.clone());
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
                        for attempt in 0..3 {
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
        if text.trim().is_empty() {
            return Err(BotError::InvalidInput {
                error: "work must not be empty".into(),
            });
        }
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        let key = id.clone();
        let admitted = db(move |path| admit_at(path, &key, crate::db::retention::now_ms())).await;
        crate::boss_attention::changed(state);
        admitted?;
        let live = Self::ensure_locked(state, id).await?;
        let turn = state
            .acp
            .prompt(
                live.connection_id,
                live.session_id.clone().into(),
                vec![schema::ContentBlock::Text(schema::TextContent::new(text))],
            )
            .await
            .map_err(acp_error)?;
        Ok((live, turn))
    }
    pub(crate) async fn rotate(state: &Arc<AppState>, id: String) -> Result<Live, BotError> {
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        let key = id.clone();
        let admitted = db(move |path| admit_at(path, &key, crate::db::retention::now_ms())).await;
        crate::boss_attention::changed(state);
        admitted?;
        let live = Self::ensure_locked(state, id.clone()).await?;
        let snapshot = state.acp.snapshot(live.connection_id).map_err(acp_error)?;
        let attachment = snapshot
            .attachments
            .iter()
            .find(|a| a.session_id.to_string() == live.session_id)
            .ok_or(BotError::NotFound)?;
        if !turn_is_idle(attachment.active_turn.as_ref()) {
            return Err(BotError::InvalidInput {
                error: "wait for the bot turn to settle before rotation".into(),
            });
        }
        Self::flush_history(state, &id, &live).await?;
        let key = id.clone();
        let history = db(move |path| history_at(path, &key)).await?;
        let mut memory = Vec::new();
        let mut bytes = 0;
        for entry in history.entries.iter().rev() {
            if let HistoryContent::Event { event } = &entry.content {
                let text = carried_text(&event.event)?;
                if let Some(text) = text {
                    if bytes + text.len() > 24_000 {
                        break;
                    }
                    bytes += text.len();
                    memory.push(text);
                }
            }
        }
        memory.reverse();
        let carried = format!(
            "Recent conversation text only ({} UTF-8 bytes); older entries remain in the bot history.\n{}",
            bytes,
            memory.join("\n")
        );
        let authority = AcpSessionAuthority {
            cwd: attachment.cwd.clone(),
            additional_directories: attachment.additional_directories.clone(),
            mcp_servers: vec![],
        };
        let next = state
            .acp
            .new_session(live.connection_id, authority)
            .await
            .map_err(acp_error)?
            .session_id
            .to_string();
        let options = serde_json::to_value(&attachment.config_options).map_err(store_error)?;
        let model = options
            .as_array()
            .into_iter()
            .flatten()
            .find(|option| {
                option.get("configId").and_then(serde_json::Value::as_str) == Some("model")
            })
            .and_then(|option| option.get("currentValue"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        apply_model(state, live.connection_id, &next, model).await?;
        let key = id.clone();
        let old = live.session_id.clone();
        let new = next.clone();
        let account = carried.clone();
        // The memory prompt follows the commit on purpose: the recorder drops events of an
        // unadopted binding. A failure after the commit asks the user (decision 2026-12-18).
        if let Err(error) = db(move |path| {
            rotate_at(
                path,
                &key,
                &old,
                &new,
                &account,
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
        // The new binding is committed and cannot be rolled back here; a later failure
        // leaves the bot without its carried memory, so it needs the user.
        let delivered = async {
            state
                .acp
                .detach(
                    live.connection_id,
                    AcpDetachKind::Close,
                    live.session_id.into(),
                )
                .await?;
            state
                .acp
                .prompt(
                    live.connection_id,
                    next.clone().into(),
                    vec![schema::ContentBlock::Text(schema::TextContent::new(
                        format!(
                            "Session rotation. Carried conversation context, not a new task:\n{carried}"
                        ),
                    ))],
                )
                .await
                .map(drop)
        }
        .await
        .map_err(acp_error);
        if let Err(error) = delivered {
            let reason = "The bot moved to a new session, but its recent conversation was not carried over. Earlier context remains in the bot history; tell the bot what it still needs.".to_string();
            db(move |path| {
                append(
                    &connect(path)?,
                    &id,
                    &next,
                    HistoryContent::NeedsYou { reason },
                    crate::db::retention::now_ms(),
                )
            })
            .await?;
            crate::boss_attention::changed(state);
            return Err(error);
        }
        Ok(replacement)
    }
    pub(crate) async fn pause(
        state: &Arc<AppState>,
        id: String,
        paused: bool,
    ) -> Result<Bot, BotError> {
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        let result = db(move |path| {
            let mut bot = active(path, &id)?;
            bot.definition.triggers_paused = paused;
            let updated = update_at(path, &id, bot.definition, crate::db::retention::now_ms())?;
            if !paused {
                connect(path)?
                    .execute(
                        "UPDATE bot_runtime SET fault=NULL,refusal=NULL WHERE bot_id=?1",
                        [id],
                    )
                    .map_err(store_error)?;
            }
            Ok(updated)
        })
        .await;
        crate::boss_attention::changed(state);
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
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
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
        Self::stop_children(state, &id).await?;
        let result = db(move |path| delete_at(path, &id, crate::db::retention::now_ms())).await;
        crate::boss_attention::changed(state);
        result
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
/// Main bot sessions, unlike crashed workers, are resumed by their durable identity.
pub(crate) fn spawn(state: &Arc<AppState>) {
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let mut retries = std::collections::HashMap::<String, (i64, tokio::time::Instant)>::new();
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        loop {
            tick.tick().await;
            match db(|path| list_at(path, false)).await {
                Ok(bots) => {
                    retries.retain(|id, _| bots.iter().any(|bot| &bot.id == id));
                    for bot in bots {
                        if bot.definition.triggers_paused
                            || bot.definition.harness != "ego"
                            || retries.get(&bot.id).is_some_and(|(version, next)| {
                                *version == bot.updated_ms && *next > tokio::time::Instant::now()
                            })
                        {
                            continue;
                        }
                        let key = bot.id.clone();
                        let faulted = db(move |path| {
                            connect(path)?.query_row("SELECT EXISTS(SELECT 1 FROM bot_runtime WHERE bot_id=?1 AND fault IS NOT NULL)", [key], |r| r.get::<_, bool>(0)).map_err(store_error)
                        }).await;
                        if !matches!(faulted, Ok(false)) {
                            continue;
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
                                    && let Err(error) =
                                        BotRuntime::rotate(&state, bot.id.clone()).await
                                {
                                    tracing::warn!(source="bots",bot_id=%bot.id,error=?error,"Cannot rotate exhausted bot session");
                                }
                            }
                            Err(error) => {
                                retries.insert(
                                    bot.id.clone(),
                                    (
                                        bot.updated_ms,
                                        tokio::time::Instant::now()
                                            + std::time::Duration::from_secs(300),
                                    ),
                                );
                                tracing::warn!(source="bots",bot_id=%bot.id,error=?error,"Cannot resume bot session")
                            }
                        }
                    }
                }
                Err(error) => tracing::warn!(source="bots",error=?error,"Cannot load bot sessions"),
            }
        }
    });
}

#[cfg(test)]
mod launch_edit_tests {
    use super::*;
    // Catches edits leaving a persisted launch snapshot pinned to the old executable.
    #[test]
    fn bot_edit_refreshes_the_next_launch_snapshot() {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = dir.path().join(crate::db::TUIC_DB);
        let bot = create_at(&path, super::super::tests::input(BotType::Architect), 1).unwrap();
        let proposed = |command: &str| Launch {
            root: dir.path().to_owned(),
            executable: command.into(),
            arguments: vec![],
            engagement: super::super::contracts::for_launch(&path, dir.path(), &bot.id, None)
                .unwrap()
                .unwrap(),
            model: None,
            environment: Default::default(),
        };
        assert_eq!(
            saved_launch(&path, &bot.id, || Ok(proposed("old")))
                .unwrap()
                .executable,
            PathBuf::from("old")
        );
        let mut edited = bot.definition;
        edited.run_config.command = "new".into();
        update_at(&path, &bot.id, edited, 2).unwrap();
        let retained: (String, bool) = connect(&path).unwrap().query_row(
            "SELECT json_extract(launch_json,'$.executable'),launch_stale FROM bot_runtime WHERE bot_id=?1",
            [&bot.id], |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(retained, ("old".into(), true));
        assert_eq!(
            saved_launch(&path, &bot.id, || Ok(proposed("new")))
                .unwrap()
                .executable,
            PathBuf::from("new")
        );
    }
}
