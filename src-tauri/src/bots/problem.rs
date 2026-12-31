//! Why a bot does not work now, once, for its conversation, its header and the Inbox.
use super::{launch_failure::notice, *};
use crate::{AppState, acp_chat::ChatAgent};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Problem {
    pub text: String,
    /// Set when the program of the bot is not on this host, so no message can start it.
    pub missing: Option<MissingProgram>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MissingProgram {
    pub agent: &'static str,
    pub executable: String,
    pub install_command: Option<String>,
}

/// The current problem of `bot`. A pause is a choice of the user, not a problem.
pub(crate) fn current(
    state: &AppState,
    path: &Path,
    bot: &Bot,
) -> Result<Option<Problem>, BotError> {
    let Some(text) = runtime::attention_at(path, bot)? else {
        return Ok(None);
    };
    if text == runtime::PAUSED {
        return Ok(None);
    }
    let missing = missing_program(state, bot, &text);
    Ok(Some(Problem { text, missing }))
}

/// The saved notice is compared with the one that a missing program writes, so a poll of an
/// open conversation does not search the disk.
pub(crate) fn missing_program(state: &AppState, bot: &Bot, text: &str) -> Option<MissingProgram> {
    if runtime::live_connection(state, &bot.id).is_some() {
        return None;
    }
    let ego_executable = state.config.read().ego_executable.clone();
    let agent = bot.definition.agent().ok()?;
    let command = &bot.definition.run_config.command;
    let executable = runtime::configured_executable(agent, command, &ego_executable);
    let error = runtime::missing_program(agent, executable, String::new());
    (notice(&bot.definition, &error) == text).then(|| MissingProgram {
        agent: agent.name(),
        executable: if executable.is_empty() {
            agent.binary().into()
        } else {
            executable.into()
        },
        // A command of the user is not the program that the package installs.
        install_command: (executable.is_empty() || executable == agent.binary())
            .then(|| install_command(agent))
            .flatten(),
    })
}

/// The tested versions, see `docs/user-guide/bots.md`.
fn install_command(agent: ChatAgent) -> Option<String> {
    let package = match agent {
        ChatAgent::Codex => "@agentclientprotocol/codex-acp@2.16.1",
        ChatAgent::Claude => "@agentclientprotocol/claude-agent-acp@0.118.1",
        ChatAgent::Ego | ChatAgent::Agy | ChatAgent::Grok => return None,
    };
    Some(format!("npm install -g {package}"))
}
