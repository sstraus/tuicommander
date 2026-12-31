//! What one AI Chat session is doing, decided in one place.
//!
//! A host renders "working", "waiting for you" or "idle" for a chat, and every
//! host — the desktop panel, a browser, a phone — has to render the same one.
//! So the meaning is derived here, inside the connection actor that owns the
//! facts, and published on the attachment snapshot and the event stream rather
//! than re-derived by each frontend from the frames it happened to see.
//!
//! ```text
//! effective = human wait ? awaiting : running turn || live tool || live child ? busy : idle
//! ```
//!
//! The facts are the attachment's turn, the seats the agent is waiting on, the
//! tool calls of the running turn and the subagent roster carried by the
//! standard v2 `subagent_update`. Child activity is metadata: it never opens or answers a human wait, and it never
//! decides whether a prompt is sent or queued — only the turn does that.
//!
//! Every published activity carries a revision that only grows, per
//! attachment. A host that applies a snapshot it fetched before a newer stream
//! frame keeps the newer one, so a reconnect cannot bring back a question that
//! was already answered.

use std::collections::HashMap;

use crate::acp::schema as acp;
use serde::{Deserialize, Serialize};

use super::AcpHostRequestId;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AcpChatActivityState {
    #[default]
    Idle,
    Busy,
    Awaiting,
}

/// Which of the two human seats a wait is on.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AcpHumanWaitKind {
    Permission,
    Question,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpHumanWait {
    pub request_id: AcpHostRequestId,
    pub kind: AcpHumanWaitKind,
}

/// One tool call of the running turn that has not finished.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpActiveTool {
    pub tool_call_id: String,
    pub title: String,
}

/// One live child, by the exact identity ego published.
///
/// `turn_id` and `item_id` are ego's, not this client's `AcpTurnId`: equal
/// meanings on the two sides do not make equal ids.
/// A subagent the agent reports as working, from a standard `subagent_update`.
///
/// Keyed by the child's session id. It is a roster entry, not a tab: the
/// protocol says a subagent session cannot be resumed or closed directly.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpChildActivity {
    pub session_id: String,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpChatActivity {
    pub state: AcpChatActivityState,
    /// Open seats in the order the agent asked.
    pub human_waits: Vec<AcpHumanWait>,
    pub tools: Vec<AcpActiveTool>,
    pub children: Vec<AcpChildActivity>,
    /// The last turn ended because it was cancelled.
    pub interrupted: bool,
    /// Grows by one on every published change of this attachment's activity.
    pub revision: u64,
}

impl AcpChatActivity {
    /// The same activity as `other`, ignoring the revision.
    fn same_meaning(&self, other: &Self) -> bool {
        self.state == other.state
            && self.human_waits == other.human_waits
            && self.tools == other.tools
            && self.children == other.children
            && self.interrupted == other.interrupted
    }

    /// What a connection that ended leaves behind: nothing running, nobody
    /// asked, and the turn that was running did not finish.
    #[must_use]
    pub(super) fn retired(&self, turn_running: bool) -> Self {
        let next = Self {
            interrupted: self.interrupted || turn_running,
            revision: self.revision,
            ..Self::default()
        };
        if next.same_meaning(self) {
            next
        } else {
            Self {
                revision: self.revision + 1,
                ..next
            }
        }
    }
}

/// The facts one attachment's activity is derived from that are not already
/// on the attachment itself.
#[derive(Debug, Default)]
pub(super) struct ActivityTracker {
    tools: Vec<AcpActiveTool>,
    children: Vec<AcpChildActivity>,
    /// What each open tool call of the turn was given, by call id. An agent can
    /// ask permission for a call by id alone, after an update that said it.
    inputs: HashMap<String, serde_json::Value>,
    /// The agent's own word for what it is doing, from `state_update`.
    reported: Reported,
    interrupted: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Reported {
    #[default]
    Idle,
    Running,
    RequiresAction,
}

impl ActivityTracker {
    /// A new turn starts with no tools and without the last turn's outcome.
    pub(super) fn turn_started(&mut self) {
        self.tools.clear();
        self.inputs.clear();
        self.interrupted = false;
    }

    /// The turn ended. Tools cannot outlive it; a subagent reports its own
    /// end through `subagent_update`.
    pub(super) fn turn_ended(&mut self, interrupted: bool) {
        self.tools.clear();
        self.inputs.clear();
        self.interrupted = interrupted;
    }

    /// What an open tool call was given, when an update said it.
    pub(super) fn input(&self, tool_call_id: &str) -> Option<&serde_json::Value> {
        self.inputs.get(tool_call_id)
    }

    fn remember_input(&mut self, call: &acp::ToolCallUpdate) {
        let id: &str = call.tool_call_id.0.as_ref();
        let ended = call.status.value().is_some_and(|status| {
            !matches!(
                status,
                acp::ToolCallStatus::Pending | acp::ToolCallStatus::InProgress
            )
        });
        if ended || call.raw_input.is_null() {
            self.inputs.remove(id);
        } else if let Some(input) = call.raw_input.value() {
            self.inputs.insert(id.to_owned(), input.clone());
        }
    }

    pub(super) fn observe(&mut self, update: &acp::SessionUpdate, turn_running: bool) -> bool {
        match update {
            // v2 has one tool-call frame: an unseen id is the first sight of a
            // call, and `status` is a patch, so an omitted one changes nothing.
            acp::SessionUpdate::ToolCallUpdate(update) if turn_running => {
                self.remember_input(update);
                self.tool(
                    update.tool_call_id.0.as_ref(),
                    update.title.value().map(String::as_str),
                    update.status.value().cloned(),
                    update.status.is_null(),
                )
            }
            acp::SessionUpdate::SubagentUpdate(update) => self.subagent(update),
            acp::SessionUpdate::StateUpdate(state) => {
                let reported = match state {
                    acp::StateUpdate::Idle(_) => Reported::Idle,
                    acp::StateUpdate::RequiresAction(_) => Reported::RequiresAction,
                    // Running, an `unknown` state and any state a later
                    // protocol adds all count as busy: never idle by default.
                    _ => Reported::Running,
                };
                let changed = self.reported != reported;
                self.reported = reported;
                changed
            }
            _ => false,
        }
    }

    pub(super) fn derive(
        &self,
        turn_running: bool,
        human_waits: Vec<AcpHumanWait>,
        previous: &AcpChatActivity,
    ) -> AcpChatActivity {
        let state = if !human_waits.is_empty() || self.reported == Reported::RequiresAction {
            AcpChatActivityState::Awaiting
        } else if turn_running
            || self.reported == Reported::Running
            || !self.tools.is_empty()
            || !self.children.is_empty()
        {
            AcpChatActivityState::Busy
        } else {
            AcpChatActivityState::Idle
        };
        let next = AcpChatActivity {
            state,
            human_waits,
            tools: self.tools.clone(),
            children: self.children.clone(),
            interrupted: self.interrupted,
            revision: previous.revision,
        };
        if next.same_meaning(previous) {
            next
        } else {
            AcpChatActivity {
                revision: previous.revision + 1,
                ..next
            }
        }
    }

    fn tool(
        &mut self,
        id: &str,
        title: Option<&str>,
        status: Option<acp::ToolCallStatus>,
        reset_to_pending: bool,
    ) -> bool {
        let index = self.tools.iter().position(|tool| tool.tool_call_id == id);
        let status = if reset_to_pending {
            Some(acp::ToolCallStatus::Pending)
        } else {
            status
        };
        let open = match status {
            Some(acp::ToolCallStatus::Pending | acp::ToolCallStatus::InProgress) => true,
            // A call whose status was never stated starts `pending`.
            None => index.is_some() || title.is_some(),
            // Completed, failed, and any status a later protocol adds: a call
            // this client cannot read as running is not shown as running.
            Some(_) => false,
        };
        match (index, open) {
            (Some(index), false) => {
                self.tools.remove(index);
                true
            }
            (Some(index), true) => {
                let Some(title) = title.map(str::to_owned) else {
                    return false;
                };
                let changed = self.tools[index].title != title;
                self.tools[index].title = title;
                changed
            }
            (None, true) => {
                self.tools.push(AcpActiveTool {
                    tool_call_id: id.to_owned(),
                    title: title.map_or_else(|| id.to_owned(), str::to_owned),
                });
                true
            }
            (None, _) => false,
        }
    }

    /// Apply one negotiated child frame. A frame this client cannot read
    /// changes nothing: guessing would latch or drop a child.
    /// Fold one `subagent_update`. An idle child is finished and leaves the
    /// roster, and so does a cleared (`null`) state; a running, waiting or
    /// unknown one counts as working, because an unrecognised state is never
    /// read as idle. An omitted state is a display patch: it updates a known
    /// child and never adds one.
    fn subagent(&mut self, update: &acp::SubagentUpdate) -> bool {
        let id = update.session_id.0.as_ref();
        let index = self
            .children
            .iter()
            .position(|child| child.session_id == id);
        let idle = update.state.is_null()
            || matches!(update.state.value(), Some(acp::StateUpdate::Idle(_)));
        match (index, idle) {
            (Some(index), true) => {
                self.children.remove(index);
                true
            }
            (None, true) => false,
            (None, false) if update.state.is_undefined() => false,
            (Some(index), false) => {
                let Some(title) = update.title.as_opt_ref() else {
                    return false;
                };
                let title = title.cloned();
                let changed = self.children[index].title != title;
                self.children[index].title = title;
                changed
            }
            (None, false) => {
                self.children.push(AcpChildActivity {
                    session_id: id.to_owned(),
                    title: update.title.value().cloned(),
                });
                true
            }
        }
    }
}

#[cfg(test)]
#[path = "activity_tests.rs"]
mod tests;
