//! Why the program of a bot did not start, in words for the user. The reason comes from
//! error codes and from the step that failed, never from an error text.
use super::*;
use crate::{
    acp::{AcpClientError, AcpClientErrorCode},
    acp_chat::ChatAgent,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LaunchFailure {
    NotFound {
        path: String,
    },
    NotInstalled {
        binary: String,
    },
    SignedOut,
    /// The process ended or did not complete the start handshake.
    NoAnswer,
    HandoverEnded,
    HandoverTimeout,
    /// The user paused or deleted the bot while the program waited for an answer.
    Stopped,
    HandoverRefused,
    /// The program does not offer the permission mode of the bot, or kept another one.
    PermissionMode {
        mode: super::permissions::PermissionMode,
    },
    /// The program refuses the session of the bot because a cut turn has an unknown result.
    SessionUncertain,
    /// The same, and the bot may not leave that session by itself.
    StoppedTwice,
    Other,
}

impl LaunchFailure {
    pub(super) fn missing(agent: ChatAgent, executable: &str) -> Self {
        if Path::new(executable).is_absolute() {
            Self::NotFound {
                path: executable.into(),
            }
        } else {
            Self::NotInstalled {
                binary: if executable.is_empty() {
                    agent.binary().into()
                } else {
                    executable.into()
                },
            }
        }
    }

    pub(super) fn of(error: &AcpClientError) -> Self {
        if is_signed_out(error.agent_code()) {
            return Self::SignedOut;
        }
        if error.session_uncertain() {
            return Self::SessionUncertain;
        }
        match error.code {
            AcpClientErrorCode::InitializationFailed | AcpClientErrorCode::TransportClosed => {
                Self::NoAnswer
            }
            _ => Self::Other,
        }
    }

    /// The program answered the carried conversation with an error.
    pub(super) fn refused(code: Option<i32>) -> Self {
        if is_signed_out(code) {
            Self::SignedOut
        } else {
            Self::HandoverRefused
        }
    }

    pub(super) fn text(&self, name: &str) -> String {
        match self {
            Self::NotFound { path } => format!("{name} did not start: {path} was not found."),
            Self::NotInstalled { binary } => format!(
                "{name} did not start: {binary} is not installed. Install it, or enter its full path in the bot settings."
            ),
            Self::SignedOut => format!(
                "{name} did not start: it is not signed in. Sign in to {name}, then select it again."
            ),
            Self::NoAnswer => {
                format!("{name} did not start: its program stopped or gave no valid answer.")
            }
            Self::HandoverEnded | Self::Stopped => {
                format!("{name} stopped before it took over the conversation.")
            }
            Self::HandoverTimeout => {
                format!("{name} did not take over the conversation within 60 seconds.")
            }
            Self::PermissionMode { mode } => format!(
                "{name} did not start: it cannot use the permission {}. Choose another one in the bot settings.",
                mode.label()
            ),
            Self::HandoverRefused => format!("{name} refused the conversation."),
            Self::StoppedTwice => format!(
                "{name} stopped twice in the middle of its work, and the result is unknown. This bot takes no messages or mail until you use Rotate session."
            ),
            Self::SessionUncertain | Self::Other => {
                format!("{name} did not start. The app log has the details.")
            }
        }
    }
}

fn is_signed_out(code: Option<i32>) -> bool {
    code == Some(i32::from(crate::acp::schema::ErrorCode::AuthRequired))
}

/// The notice for a bot whose program failed at every wake for its mail.
pub(super) fn mail_wakes_failed(name: &str) -> String {
    use crate::mcp_http::acp_mcp::WAKE_RETRIES;
    let minutes = WAKE_RETRIES
        .iter()
        .map(|pause| pause.as_secs())
        .sum::<u64>()
        / 60;
    format!(
        "{name} could not start on new mail: {} attempts in {minutes} minutes failed. When {name} works again, send this bot a message; it then also reads its mail.",
        WAKE_RETRIES.len() + 1
    )
}

/// The notice for the program of `definition`, which failed with `error`.
pub(super) fn notice(definition: &BotInput, error: &BotError) -> String {
    let Ok(agent) = definition.agent() else {
        return format!("{error}.");
    };
    match error {
        BotError::Program { failure, .. } => failure.text(agent.name()),
        // TUIC's own check of the bot settings, for example of the working folder.
        BotError::InvalidInput { error } => format!(
            "{} did not start: {}.",
            agent.name(),
            error.trim_end_matches('.')
        ),
        _ => LaunchFailure::Other.text(agent.name()),
    }
}
