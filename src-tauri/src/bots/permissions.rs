//! The permission mode of a bot: one choice with the same meaning for ego, Codex and Claude.
//! TUIC sets it on every session of the bot, so the CLI settings of the user do not decide it.
use super::*;
use crate::{
    AppState,
    acp::{schema, *},
    acp_chat::ChatAgent,
    bots::{launch_failure::LaunchFailure, runtime},
};

/// The session option that holds the mode in all three programs.
const OPTION: &str = "mode";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PermissionMode {
    /// Asks before it changes a file or runs a command.
    Ask,
    /// Changes files of the project, asks for the rest.
    Edits,
    /// Works alone; a reviewer decides about unsafe actions.
    Auto,
    /// Never asks.
    Full,
}

impl PermissionMode {
    /// The words of the **Permissions** list.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::Edits => "Auto-edit",
            Self::Auto => "Auto (reviewed)",
            Self::Full => "Full access",
        }
    }

    /// The value of the program, or nothing for a program that keeps its own settings.
    fn value(self, agent: ChatAgent) -> Option<&'static str> {
        let [ask, edits, auto, full] = match agent {
            ChatAgent::Ego => ["default", "accept-edits", "auto", "yolo"],
            ChatAgent::Codex => ["read-only", "workspace-write", "agent", "agent-full-access"],
            ChatAgent::Claude => ["default", "acceptEdits", "auto", "bypassPermissions"],
            ChatAgent::Agy | ChatAgent::Grok => return None,
        };
        Some(match self {
            Self::Ask => ask,
            Self::Edits => edits,
            Self::Auto => auto,
            Self::Full => full,
        })
    }

    fn of(agent: ChatAgent, value: &str) -> Option<Self> {
        [Self::Ask, Self::Edits, Self::Auto, Self::Full]
            .into_iter()
            .find(|mode| mode.value(agent) == Some(value))
    }
}

impl BotInput {
    /// A bot that the user creates starts from Auto-edit when the request names no mode.
    pub(super) fn for_new_bot(mut self) -> Self {
        if self.permission_mode.is_none()
            && self
                .agent()
                .is_ok_and(|agent| PermissionMode::Edits.value(agent).is_some())
        {
            self.permission_mode = Some(PermissionMode::Edits);
        }
        self
    }
}

/// Set the mode of the launch on `session`, before the session receives any prompt.
///
/// A bot from before this setting has no mode yet. It keeps what its session has now, and
/// from then on the settings of the program no longer change it.
pub(super) async fn apply(
    state: &AppState,
    id: &str,
    connection: AcpConnectionId,
    session: &str,
    agent: ChatAgent,
    mode: Option<PermissionMode>,
) -> Result<(), BotError> {
    let Some(mode) = mode else {
        return keep_current(state, id, connection, session, agent).await;
    };
    let Some(value) = mode.value(agent) else {
        return Ok(());
    };
    let refused = || {
        let failure = LaunchFailure::PermissionMode { mode };
        BotError::Program {
            error: failure.text(agent.name()),
            failure,
        }
    };
    if runtime::offered_option(state, connection, session, OPTION)
        .await?
        .is_none()
    {
        return Err(refused());
    }
    let options = state
        .acp
        .set_config_option(
            connection,
            schema::SetSessionConfigOptionRequest::new(
                session.to_string(),
                schema::SessionConfigId::new(OPTION),
                schema::SessionConfigOptionValue::id(schema::SessionConfigValueId::new(value)),
            ),
        )
        .await
        .map_err(|error| {
            tracing::warn!(source="bots",bot_id=%id,error=?error,"Cannot set the bot permission mode");
            // The session does not list the value, or the program refused it.
            if error.code == AcpClientErrorCode::CapabilityUnavailable
                || error.agent_code().is_some()
            {
                refused()
            } else {
                runtime::acp_error(error)
            }
        })?;
    // A program can accept the request and still keep another mode.
    let set = options
        .iter()
        .find(|option| option.config_id.0.as_ref() == OPTION)
        .and_then(current_value);
    if set.as_deref() != Some(value) {
        tracing::warn!(source="bots",bot_id=%id,?set,value,"The bot program kept another permission mode");
        return Err(refused());
    }
    Ok(())
}

async fn keep_current(
    state: &AppState,
    id: &str,
    connection: AcpConnectionId,
    session: &str,
    agent: ChatAgent,
) -> Result<(), BotError> {
    if PermissionMode::Ask.value(agent).is_none() {
        return Ok(());
    }
    // Nothing is stored that could be exceeded, so this bot still starts as before.
    let current = match runtime::offered_option(state, connection, session, OPTION).await {
        Ok(option) => option.as_ref().and_then(current_value),
        Err(error) => {
            tracing::warn!(source="bots",bot_id=%id,error=?error,"Cannot read the permission mode of the bot session");
            None
        }
    };
    let Some(mode) = current
        .as_deref()
        .and_then(|value| PermissionMode::of(agent, value))
    else {
        tracing::warn!(source="bots",bot_id=%id,?current,"The bot session has no mode of the Permissions list; the bot keeps the settings of its program");
        return Ok(());
    };
    let id = id.to_owned();
    runtime::db(move |path| keep_at(path, &id, agent, mode)).await
}

/// Store the mode that the bot already has, in its settings and in its running launch.
fn keep_at(path: &Path, id: &str, agent: ChatAgent, mode: PermissionMode) -> Result<(), BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let mut bot = read(&tx, id)?;
    // The user can have saved a mode or another program during the start.
    if bot.definition.permission_mode.is_some() || bot.definition.agent()? != agent {
        return Ok(());
    }
    bot.definition.permission_mode = Some(mode);
    bot.permission_kept = true;
    tx.execute(
        "UPDATE bots SET document_json=?2 WHERE id=?1",
        params![id, serde_json::to_string(&bot).map_err(store_error)?],
    )
    .map_err(store_error)?;
    if let Some(mut launch) = runtime::last_launch(&tx, id)? {
        launch.permission_mode = Some(mode);
        tx.execute(
            "UPDATE bot_runtime SET launch_json=?2 WHERE bot_id=?1",
            params![id, serde_json::to_string(&launch).map_err(store_error)?],
        )
        .map_err(store_error)?;
    }
    tx.commit().map_err(store_error)
}

fn current_value(option: &schema::SessionConfigOption) -> Option<String> {
    serde_json::to_value(option).ok()?["currentValue"]
        .as_str()
        .map(str::to_owned)
}
