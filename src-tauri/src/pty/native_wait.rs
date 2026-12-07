//! The one wait-and-dedup reducer of the four native receivers (#3281-3a0d).
//!
//! Claude, Grok and Codex hooks and ego `agent-event` frames each decode their
//! own wire format, then open and settle their native wait here, so one rule
//! holds for all four: a duplicate open of the open request changes nothing,
//! a settled request never opens again, and only the open request settles.

use crate::agent_hook_payload::QuestionCard;
use std::collections::VecDeque;

/// Settled request ids remembered for dedup.
const RETIRED_IDS: usize = 64;

#[derive(Default)]
pub(super) struct NativeWait {
    open: Option<String>,
    /// The normalized payload of the open wait.
    card: Option<QuestionCard>,
    retired: VecDeque<String>,
}

impl NativeWait {
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The native request id of the open wait, if any.
    pub(super) fn request(&self) -> Option<&str> {
        self.open.as_deref()
    }

    /// The payload card of the open wait; never one of another request.
    pub(super) fn card(&self) -> Option<&QuestionCard> {
        self.card
            .as_ref()
            .filter(|card| Some(&card.request_id) == self.open.as_ref())
    }

    pub(super) fn is_retired(&self, id: &str) -> bool {
        self.retired.iter().any(|retired| retired == id)
    }

    /// Remember `id` as finished, so a late replay of it is inert.
    pub(super) fn retire(&mut self, id: String) {
        if self.retired.len() == RETIRED_IDS {
            self.retired.pop_front();
        }
        self.retired.push_back(id);
    }

    /// Open the wait of `id`. Returns false, changing nothing, for the request
    /// already open and for a settled one. A different open wait is settled.
    pub(super) fn open(&mut self, id: String, card: Option<QuestionCard>) -> bool {
        if self.request() == Some(id.as_str()) || self.is_retired(&id) {
            return false;
        }
        self.settle_open();
        self.open = Some(id);
        self.card = card;
        true
    }

    /// Settle the wait of `id` if it is the open one.
    pub(super) fn settle(&mut self, id: &str) -> bool {
        if self.request() != Some(id) {
            return false;
        }
        self.settle_open();
        true
    }

    /// Settle whatever wait is open.
    pub(super) fn settle_open(&mut self) {
        self.card = None;
        if let Some(id) = self.open.take() {
            self.retire(id);
        }
    }

    /// Forget the open wait and every settled id: a new native turn.
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}
