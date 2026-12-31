//! Messages of the user that the program refused before it took them in, because an earlier
//! turn of the session was cut.
use super::history::{CARRIED_MEMORY, HistoryContent, HistoryEntry};
use crate::acp::{AcpClientEvent, AcpConnectionId, AcpTurnId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// A message that never ran, so the next session can take it as a task.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RefusedMessage {
    pub text: String,
    /// Sent again with the message, so a retry of the user does not run it twice.
    pub idempotency_key: String,
}

pub(super) type TurnKey = (AcpConnectionId, Option<AcpTurnId>);

#[derive(Default)]
pub(super) struct Refused {
    /// What the next session must still receive, in the order of the user.
    pub messages: Vec<RefusedMessage>,
    /// The refused turns whose messages a session received or receives next. They hold no work
    /// of the user.
    pub turns: Vec<TurnKey>,
    /// Refusals whose message was accepted with the same key in a different session.
    pub delivered: Vec<TurnKey>,
    /// Messages of refused turns without that proof. They are not sent again.
    pub uncertain: Vec<String>,
}

#[derive(Default)]
struct Turn<'a> {
    key: Option<TurnKey>,
    session: &'a str,
    /// The messages of this turn that are no mail wake and no carried memory.
    sent: Vec<&'a str>,
    /// The keys of messages that the program took in during this turn.
    accepted_keys: Vec<&'a str>,
    refused: bool,
    refused_keys: Vec<&'a str>,
}

/// Only a message with a key is one of the user: mail wakes, automations and hands have none
/// and follow their own turn. A message stays out when it is not certain that it never ran:
/// its key was accepted before, its text was also sent in the turn that was cut, or its turn
/// holds another message or no refusal with a key.
pub(super) fn refused_messages(entries: &[HistoryEntry], session: Option<&str>) -> Refused {
    let mut turns: Vec<Turn> = Vec::new();
    let mut accepted_keys = HashSet::new();
    for entry in entries {
        let HistoryContent::Event { event } = &entry.content else {
            continue;
        };
        if !matches!(
            event.event,
            AcpClientEvent::PromptSent { .. }
                | AcpClientEvent::PromptAccepted { .. }
                | AcpClientEvent::PromptRefused { .. }
                | AcpClientEvent::TurnFailed { .. }
        ) {
            continue;
        }
        let key = Some((event.connection_id, event.turn_id));
        let index = turns
            .iter()
            .rposition(|turn| turn.key == key)
            .unwrap_or_else(|| {
                turns.push(Turn {
                    key,
                    session: &entry.session_id,
                    ..Turn::default()
                });
                turns.len() - 1
            });
        let turn = &mut turns[index];
        match &event.event {
            AcpClientEvent::PromptSent { text }
                if text != crate::pty::PEER_MAIL_WAKE && !text.starts_with(CARRIED_MEMORY) =>
            {
                turn.sent.push(text);
            }
            AcpClientEvent::PromptAccepted {
                idempotency_key: Some(key),
                ..
            } => {
                turn.accepted_keys.push(key.as_str());
                accepted_keys.insert(key.as_str());
            }
            AcpClientEvent::TurnFailed {
                idempotency_key, ..
            }
            | AcpClientEvent::PromptRefused {
                idempotency_key, ..
            } if event.event.refuses_uncertain_session() => {
                turn.refused = true;
                turn.refused_keys.extend(idempotency_key.as_deref());
            }
            _ => {}
        }
    }
    let mut refused = Refused::default();
    let mut cut: Vec<&str> = Vec::new();
    for turn in &turns {
        if !turn.refused {
            cut.clone_from(&turn.sent);
            continue;
        }
        if turn.sent.is_empty() {
            continue;
        }
        // The answers do not name their message, so only one of each proves which one never ran.
        let ([text], [key], false) = (
            turn.sent.as_slice(),
            turn.refused_keys.as_slice(),
            !turn.accepted_keys.is_empty() || turn.sent.iter().any(|text| cut.contains(text)),
        ) else {
            // The notice of the cut request already names a possible retry of it.
            if Some(turn.session) == session {
                for text in turn.sent.iter().filter(|text| !cut.contains(text)) {
                    refused.uncertain.push((*text).to_owned());
                }
            }
            cut.extend(&turn.sent);
            continue;
        };
        if accepted_keys.contains(key) {
            refused.turns.extend(turn.key);
            if turns.iter().any(|other| {
                other.session != turn.session
                    && other.accepted_keys.contains(key)
                    && other.sent.contains(text)
            }) {
                refused.delivered.extend(turn.key);
            }
        } else if Some(turn.session) == session {
            refused.turns.extend(turn.key);
            // The user can have sent it again while the program refused everything.
            if !refused.messages.iter().any(|known| known.text == *text) {
                refused.messages.push(RefusedMessage {
                    text: (*text).to_owned(),
                    idempotency_key: (*key).to_owned(),
                });
            }
        }
    }
    refused
}
