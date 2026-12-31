//! A fork of a bot's conversation: a second session in the bot's process that only the user
//! talks to. It has the bot's permissions. Triggers, mail and wakes stay with the main
//! conversation, and nothing of the fork enters the bot's history. It ends when the user
//! closes it or when the bot's process ends.
use super::runtime::{BotRuntime, Live, acp_error, live_connection, running_mode};
use super::*;
use crate::AppState;
use crate::acp::{AcpDetachKind, AcpEventEnvelope, AcpSessionAuthority};
use std::sync::Arc;

pub(crate) struct Fork {
    live: Live,
    created_ms: i64,
    /// Unset until the program answered the fork and its session is ready.
    session: Option<String>,
    events: Vec<AcpEventEnvelope>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ForkView {
    connection_id: crate::acp::AcpConnectionId,
    session_id: String,
    created_ms: i64,
    frames: Vec<crate::acp::AcpStreamFrame>,
    /// The `from` that reads only what follows these frames.
    next: usize,
}

impl BotRuntime {
    /// Keep an event of a fork. Returns false for an event of another session.
    pub(super) fn record_fork(
        state: &AppState,
        id: &str,
        live: &Live,
        event: &AcpEventEnvelope,
    ) -> bool {
        let forked = event
            .session_id
            .as_ref()
            .is_some_and(|session| state.acp.is_bot_fork(live.connection_id, session));
        if forked
            && let Some(mut fork) = state.bots.forks.get_mut(id)
            && fork.live.connection_id == live.connection_id
        {
            fork.events.push(event.clone());
        }
        forked
    }

    /// Fork the bot's conversation, or return the fork that is already open.
    pub(crate) async fn fork(state: &Arc<AppState>, id: String) -> Result<ForkView, BotError> {
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        if let Some(open) = Self::fork_view(state, &id, 0) {
            return Ok(open);
        }
        Self::admit(state, &id).await?;
        let live = Self::ensure_locked(state, id.clone(), false).await?;
        let snapshot = state.acp.snapshot(live.connection_id).map_err(acp_error)?;
        let source = snapshot
            .attachments
            .iter()
            .find(|attachment| attachment.session_id.to_string() == live.session_id)
            .ok_or(BotError::NotFound)?;
        // Before the request: the program replays the inherited messages before it answers.
        state.bots.forks.insert(
            id.clone(),
            Fork {
                live: live.clone(),
                created_ms: crate::db::retention::now_ms(),
                session: None,
                events: Vec::new(),
            },
        );
        let forked = async {
            let child = crate::acp_chat::fork(
                state,
                live.connection_id,
                source.session_id.clone(),
                AcpSessionAuthority {
                    cwd: source.cwd.clone(),
                    additional_directories: source.additional_directories.clone(),
                    mcp_servers: vec![],
                },
                None,
            )
            .await
            .map_err(acp_error)?;
            let session = child.session_id.to_string();
            let settings = async {
                super::model_settings::inherit(
                    state,
                    &id,
                    live.connection_id,
                    &session,
                    &source.config_options,
                )
                .await?;
                // Only the main session may give a mode to a bot that has none yet.
                if let Some((program, mode)) = running_mode(&id).await? {
                    super::permissions::apply(
                        state,
                        &id,
                        live.connection_id,
                        &session,
                        program,
                        Some(mode),
                    )
                    .await?;
                }
                Ok::<(), BotError>(())
            };
            if let Err(error) = settings.await {
                let _ = state
                    .acp
                    .detach(live.connection_id, AcpDetachKind::Close, child.session_id)
                    .await;
                return Err(error);
            }
            Ok(session)
        }
        .await;
        match forked {
            Ok(session) => {
                if let Some(mut fork) = state.bots.forks.get_mut(&id) {
                    fork.session = Some(session);
                }
                Self::fork_view(state, &id, 0).ok_or(BotError::NotFound)
            }
            Err(error) => {
                state.bots.forks.remove(&id);
                Err(error)
            }
        }
    }

    /// The open fork with its events from `from` on, or `None` when the bot has no fork.
    pub(crate) fn fork_view(state: &AppState, id: &str, from: usize) -> Option<ForkView> {
        let current = live_connection(state, id)?;
        let fork = state.bots.forks.get(id)?;
        let session_id = fork.session.clone()?;
        if fork.live.connection_id != current.connection_id {
            return None;
        }
        Some(ForkView {
            connection_id: current.connection_id,
            created_ms: fork.created_ms,
            frames: fork
                .events
                .iter()
                .skip(from)
                .filter(|event| {
                    event
                        .session_id
                        .as_ref()
                        .map(ToString::to_string)
                        .as_deref()
                        == Some(session_id.as_str())
                })
                .map(|event| crate::acp::AcpStreamFrame::Event(Box::new(event.clone())))
                .collect(),
            next: fork.events.len(),
            session_id,
        })
    }

    pub(crate) async fn close_fork(state: &Arc<AppState>, id: String) -> Result<(), BotError> {
        let lock = state.bots.lock(&id);
        let _guard = lock.lock().await;
        let Some(open) = Self::fork_view(state, &id, usize::MAX) else {
            return Ok(());
        };
        state
            .acp
            .detach(
                open.connection_id,
                AcpDetachKind::Close,
                open.session_id.into(),
            )
            .await
            .map_err(acp_error)?;
        state.bots.forks.remove(&id);
        crate::boss_attention::changed(state);
        Ok(())
    }
}
