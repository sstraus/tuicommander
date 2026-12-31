//! The one place that speaks on a live ACP connection.
//!
//! The SDK's connection handle exists only inside the future passed to
//! `connect_with`, so nothing outside can send on it. Everything the manager
//! offers therefore arrives here as a [`Command`] carrying its own reply
//! channel, and one actor owns the whole of a connection's mutable semantics.
//!
//! That is not a workaround for the SDK's shape, it is the shape the semantics
//! want. Attachment state, in-flight operations and pending human interactions
//! all have to agree with each other and with what is on the wire; a lock
//! around each would let two commands interleave between the capability check
//! and the write.
//!
//! ## Deciding is serial, waiting is not
//!
//! A command is *decided and written* before the next one is read, so
//! "advertised, then sent" is one indivisible step. Waiting for the answer is
//! not: the request goes into [`InFlight`] and the actor returns to its select.
//! A prompt takes as long as a model takes and a load replays a whole history,
//! so an actor that awaited them inline would hold up the very cancel meant to
//! stop them, and the updates they produce.
//!
//! Incoming `session/update` arrives on its own channel because the SDK
//! dispatch callback that produces it blocks message processing until it
//! returns. It therefore never waits for the actor, and a full queue is a fatal
//! connection error rather than a dropped update: a host cannot render a turn
//! with a hole in the middle of it and be right about what happened.
//!
//! Ego owns durable session identity, history, lineage, leases, run state and
//! cost. What lives here is attachment and correlation only — what *this*
//! connection is currently attached to, and which reply belongs to which
//! caller.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::acp::schema as acp;
#[cfg(test)]
mod hold_tests;
#[cfg(test)]
mod launch_tests;
mod support;
use agent_client_protocol::v2::{ConnectionTo, Responder};
use agent_client_protocol::{Agent, RequestCancellation};
use futures_util::future::BoxFuture;
use futures_util::stream::FuturesUnordered;
use support::{TurnEnd, absolute_paths, prompt_request, stop_error};
use tokio::sync::oneshot;

use super::activity::ActivityTracker;
use super::bot_forks::BotForks;
use super::events::AcpEventJournal;
use super::{
    AcceptedPrompts, AcpAnswerReceipt, AcpAnswerSource, AcpAttachKind, AcpAttachmentSnapshot,
    AcpAttachmentState, AcpCapabilitySnapshot, AcpChatActivity, AcpClientError, AcpClientEvent,
    AcpCompactReceipt, AcpConnectionId, AcpDetachKind, AcpHoldState, AcpHostRequestId,
    AcpHumanWait, AcpHumanWaitKind, AcpInteractionSettlement, AcpOperation, AcpPendingInteraction,
    AcpSessionAuthority, AcpSuggestedReply, AcpSuggestedReplyReceipt, AcpTurnId, AcpTurnSnapshot,
    AcpTurnState, AcpUsageSnapshot, EgoCompactRequest, EgoCompactResponse, EgoHoldRequest,
    EgoHoldResponse, ego_ext,
};

pub(super) type Reply<T> = oneshot::Sender<Result<T, AcpClientError>>;

/// The turn of every attachment, compared without regard to order. Turn ids
/// are unique, so two equal sets mean no turn started, settled or failed.
#[derive(Debug, Clone)]
pub(super) struct TurnMarks(Vec<(AcpTurnId, AcpTurnState)>);

impl TurnMarks {
    pub(super) fn of<'a>(attachments: impl IntoIterator<Item = &'a AcpAttachmentSnapshot>) -> Self {
        Self(
            attachments
                .into_iter()
                .filter_map(|attachment| attachment.active_turn.as_ref())
                .map(|turn| (turn.turn_id, turn.state))
                .collect(),
        )
    }
}

impl PartialEq for TurnMarks {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().all(|mark| other.0.contains(mark))
    }
}

/// One request from the manager, with the channel its answer goes back on.
///
/// A dropped receiver is not an error here: it means the caller went away, and
/// the effect either happened or did not on its own terms.
pub(super) enum Command {
    NewSession {
        authority: AcpSessionAuthority,
        profiles: Option<serde_json::Value>,
        reply: Reply<AcpAttachmentSnapshot>,
    },
    ListSessions {
        request: acp::ListSessionsRequest,
        reply: Reply<acp::ListSessionsResponse>,
    },
    Attach {
        at_message_id: Option<String>,
        accepted_prompts: AcceptedPrompts,
        kind: AcpAttachKind,
        session_id: acp::SessionId,
        authority: AcpSessionAuthority,
        reply: Reply<AcpAttachmentSnapshot>,
    },
    Detach {
        kind: AcpDetachKind,
        session_id: acp::SessionId,
        reply: Reply<()>,
    },
    /// Start a turn. The answer is the turn's id, not its outcome.
    ///
    /// The outcome arrives on the event stream, because the caller is not the
    /// only one who needs to know how a turn ended and is not guaranteed to
    /// still be listening when it does.
    Prompt {
        session_id: acp::SessionId,
        prompt: Vec<acp::ContentBlock>,
        /// Context for this turn only, such as the repository on screen.
        meta: Option<acp::Meta>,
        /// The submission's key. A caller retrying one submission sends the
        /// same key, and the agent answers the same `messageId` without
        /// inserting the prompt twice; `None` mints a fresh one.
        idempotency_key: Option<String>,
        after_cancel: Option<AcpTurnId>,
        suggestion: Option<AcpSuggestedReply>,
        reply: Reply<AcpTurnId>,
    },
    /// Admit a mail wake only while the actor's entire connection is idle.
    /// Unlike an owner prompt, this never joins a running turn.
    /// `observed` are the turns the caller saw before it found unread mail;
    /// a turn that moved since may have read that mail, so the wake is refused
    /// and the caller rechecks on that turn's lifecycle event.
    WakeIdle {
        session_id: acp::SessionId,
        prompt: Vec<acp::ContentBlock>,
        observed: TurnMarks,
        reply: Reply<Option<AcpTurnId>>,
    },
    Cancel {
        session_id: acp::SessionId,
        expected_turn: Option<AcpTurnId>,
        require_running: bool,
        reply: Reply<()>,
    },
    /// Stop one tool call with the standard ACP v2 `tool_call/cancel`.
    ///
    /// The turn goes on. The agent reports the final status of the call in a
    /// later update, so the answer here says only that the request was accepted.
    CancelToolCall {
        session_id: acp::SessionId,
        tool_call_id: String,
        reply: Reply<()>,
    },
    /// Answer a request the agent is waiting on a person for.
    ///
    /// One command for both seats because everything about them is the same
    /// except the shape of the answer: find the open seat, refuse if it is not
    /// open, write once, and journal the settlement.
    Respond {
        request_id: AcpHostRequestId,
        answer: Answer,
        source: Option<AcpAnswerSource>,
        reply: Reply<AcpInteractionSettlement>,
    },
    PendingInteractions {
        reply: Reply<Vec<AcpPendingInteraction>>,
    },
    /// Set one of the options this session published.
    SetConfigOption {
        request: acp::SetSessionConfigOptionRequest,
        reply: Reply<Vec<acp::SessionConfigOption>>,
    },
    /// Hold a session at a boundary, or let a held one go.
    ///
    /// One command for both because ego serves them as one: same three fields,
    /// same three answers, and only the method name differs. What a caller
    /// asked for is `release`, and what actually happened is the state that
    /// comes back — which is why the answer is not a boolean.
    Hold {
        release: bool,
        request: EgoHoldRequest,
        reply: Reply<EgoHoldResponse>,
    },
    RetryProvider {
        session_id: acp::SessionId,
        reply: Reply<super::EgoRetryResponse>,
    },
    Compact {
        request: EgoCompactRequest,
        reply: Reply<AcpCompactReceipt>,
    },
}

/// What a person decided, in the vocabulary of the seat they decided at.
pub(super) enum Answer {
    Permission(acp::RequestPermissionOutcome),
    Elicitation(acp::ElicitationAction),
}

/// A request that has been written and is waiting for its answer.
///
/// Each variant carries everything needed to finish the job, so the actor holds
/// nothing about a request it has already sent.
pub(super) enum Pending {
    Attach {
        /// The session a load or resume holds in `attaching` until it settles.
        claimed: Option<acp::SessionId>,
        outcome: Result<Attached, AcpClientError>,
        authority: AcpSessionAuthority,
        lease: Option<std::fs::File>,
        reply: Reply<AcpAttachmentSnapshot>,
    },
    Detach {
        session_id: acp::SessionId,
        outcome: Result<(), AcpClientError>,
        reply: Reply<()>,
    },
    List {
        outcome: Result<acp::ListSessionsResponse, AcpClientError>,
        reply: Reply<acp::ListSessionsResponse>,
    },
    Turn {
        session_id: acp::SessionId,
        turn_id: AcpTurnId,
        /// Whether this prompt opened the turn rather than joined it.
        starter: bool,
        idempotency_key: Option<String>,
        suggested_reply: Option<AcpSuggestedReplyReceipt>,
        outcome: Result<acp::PromptResponse, AcpClientError>,
    },
    Config {
        session_id: acp::SessionId,
        outcome: Result<acp::SetSessionConfigOptionResponse, AcpClientError>,
        reply: Reply<Vec<acp::SessionConfigOption>>,
    },
    Hold {
        session_id: acp::SessionId,
        outcome: Result<EgoHoldResponse, AcpClientError>,
        /// `None` for a resume sent at the pause boundary: its caller was
        /// answered when it asked, so a failure goes on the stream.
        reply: Option<Reply<EgoHoldResponse>>,
    },
    RetryProvider {
        outcome: Result<super::EgoRetryResponse, AcpClientError>,
        reply: Reply<super::EgoRetryResponse>,
    },
    Compact {
        outcome: Result<EgoCompactResponse, AcpClientError>,
        reply: Reply<AcpCompactReceipt>,
    },
    ToolCallCancel {
        outcome: Result<(), AcpClientError>,
        reply: Reply<()>,
    },
    /// The watch on one seat ended: the agent sent `$/cancel_request` for the
    /// question, or the seat was answered and let the watch go. The only
    /// variant that is not an answer to something this client sent.
    Withdrawn { request_id: AcpHostRequestId },
}

/// What a session request that succeeded says about the session.
pub(super) struct Attached {
    session_id: acp::SessionId,
    config_options: Option<Vec<acp::SessionConfigOption>>,
    /// The commands of the answer. An agent can announce them only here.
    available_commands: Vec<acp::AvailableCommand>,
    profile_warnings: Vec<String>,
    /// A `session/fork` answer: the child is not attached yet, because its
    /// history arrives only through a replaying `session/resume`.
    forked: bool,
    /// The answer said the config offer is still being measured.
    config_pending: bool,
}

impl Attached {
    fn resumed(session_id: acp::SessionId, response: acp::ResumeSessionResponse) -> Self {
        Self {
            config_pending: response.config_options.is_empty()
                && ego_ext::config_pending(response.meta.as_ref()),
            session_id,
            config_options: Some(response.config_options),
            available_commands: response.available_commands,
            profile_warnings: Vec::new(),
            forked: false,
        }
    }
}

/// What a load or resume has seen of its session before the agent answered.
#[derive(Default)]
struct Attaching {
    usage: Option<AcpUsageSnapshot>,
    /// The request asked for a replay, so `replay_complete` is owed.
    replaying: bool,
    replay_complete: bool,
    /// The agent's current state, sent after the replay: a session resumed
    /// while it was working opens a turn when it is recorded.
    state: Option<acp::StateUpdate>,
    /// The latest agent message of the replayed turn, and the one of the last
    /// turn a later prompt closed: the fork boundaries a replay proves.
    replayed_reply: Option<String>,
    closed_reply: Option<String>,
}

/// The requests this connection is waiting on, in no particular order.
pub(super) type InFlight = FuturesUnordered<BoxFuture<'static, Pending>>;

type Sent<T> = BoxFuture<'static, Result<T, AcpClientError>>;

/// One request the agent made of this client, and the seat it answers on.
///
/// The SDK responder is held rather than answered inside the dispatch callback
/// that produced it: a person is going to take as long as a person takes, and
/// the dispatch loop cannot read another frame until the callback returns.
pub(super) enum Interaction {
    Permission {
        request: Box<acp::RequestPermissionRequest>,
        responder: Responder<acp::RequestPermissionResponse>,
    },
    Elicitation {
        request: Box<acp::CreateElicitationRequest>,
        responder: Responder<acp::CreateElicitationResponse>,
    },
}

impl Interaction {
    /// The session this request belongs to, as the request itself says.
    ///
    /// An elicitation scoped to a request rather than a session names nothing
    /// this client can seat it against. That scope is for what happens before a
    /// session exists — authentication and configuration — which this client
    /// does not do, so there is no case where guessing an owner would be right.
    fn session_id(&self) -> Option<acp::SessionId> {
        match self {
            Self::Permission { request, .. } => Some(request.session_id.clone()),
            Self::Elicitation { request, .. } => match request.scope() {
                acp::ElicitationScope::Session(scope) => Some(scope.session_id.clone()),
                _ => None,
            },
        }
    }

    /// Whether this is a question this client said it would put to a person.
    ///
    /// `initialize` advertises `elicitation.form` and nothing else, so a `url`
    /// mode — or one from a version this client has never seen — is a question
    /// the agent was told would not be taken. The protocol says a client that
    /// does not understand a mode must not render it as one it does, and
    /// seating is how rendering happens here: the request goes on the
    /// attachment and a frontend draws the form it knows how to draw. A URL
    /// elicitation drawn as a form is worse than a refusal, because the one
    /// thing it is asking — go and look at this address — is what a form has
    /// nowhere to put.
    ///
    /// Permissions have no equivalent: there is one shape of them, and
    /// advertising the capability at all is advertising the whole of it.
    fn advertised(&self) -> bool {
        match self {
            Self::Permission { .. } => true,
            Self::Elicitation { request, .. } => {
                matches!(request.mode, acp::ElicitationMode::Form(_))
            }
        }
    }

    /// The marker the SDK sets when the agent sends `$/cancel_request` for
    /// this request.
    fn cancellation(&self) -> RequestCancellation {
        match self {
            Self::Permission { responder, .. } => responder.cancellation(),
            Self::Elicitation { responder, .. } => responder.cancellation(),
        }
    }

    /// The answer that settles this request without granting anything.
    fn refusal(&self) -> Answer {
        match self {
            Self::Permission { .. } => Answer::Permission(
                acp::RequestPermissionOutcome::Cancelled(acp::CancelledPermissionOutcome::new()),
            ),
            Self::Elicitation { .. } => Answer::Elicitation(acp::ElicitationAction::Cancel),
        }
    }

    /// Write an answer on the seat it belongs to.
    ///
    /// A write that fails is not reported: the connection is already going, and
    /// there is no one left to tell.
    fn answer(self, answer: Answer) {
        match (self, answer) {
            (Self::Permission { responder, .. }, Answer::Permission(outcome)) => {
                let _ = responder.respond(acp::RequestPermissionResponse::new(outcome));
            }
            (Self::Elicitation { responder, .. }, Answer::Elicitation(action)) => {
                let _ = responder.respond(acp::CreateElicitationResponse::new(action));
            }
            // Unreachable: `respond` checks the pairing before it takes the
            // seat, and every other caller builds the answer from the seat.
            (interaction, _) => interaction.refuse(),
        }
    }

    /// Settle this request with the answer that grants nothing.
    pub(super) fn refuse(self) {
        let refusal = self.refusal();
        self.answer(refusal);
    }

    fn requested(&self, request_id: AcpHostRequestId) -> AcpClientEvent {
        match self {
            Self::Permission { request, .. } => AcpClientEvent::PermissionRequested {
                request_id,
                request: request.clone(),
            },
            Self::Elicitation { request, .. } => AcpClientEvent::ElicitationRequested {
                request_id,
                request: request.clone(),
            },
        }
    }
}

/// Everything the agent sends unbidden, on one channel and in wire order.
///
/// Updates and reverse requests share a channel because they share an order.
/// The SDK hands them to their callbacks one at a time from the same loop, so
/// two channels would preserve each stream's own order and lose the one that
/// matters: whether the agent asked before or after it said something.
pub(super) enum Inbound {
    Update(Box<acp::UpdateSessionNotification>),
    Interaction(Box<Interaction>),
}

/// An open seat: what was asked, who it belongs to, and how to answer it.
struct Seat {
    request_id: AcpHostRequestId,
    session_id: acp::SessionId,
    interaction: Interaction,
    /// Dropped with the seat, which ends the watch for `$/cancel_request`.
    _watched: oneshot::Sender<()>,
}

fn checkout_lease(
    authority: &AcpSessionAuthority,
) -> Result<Option<std::fs::File>, AcpClientError> {
    crate::worktree::claim_checkout_use(&authority.cwd).map_err(AcpClientError::invalid_input)
}

/// Everything one connection knows that is not on the wire.
pub(super) struct ConnectionActor {
    connection_id: AcpConnectionId,
    pub(super) system_prompt: Option<acp::SystemPrompt>,
    /// Set on the connection of a bot.
    pub(super) bot_forks: Option<Arc<BotForks>>,
    pub(super) bot_permission: Option<(String, String)>,
    capabilities: Arc<AcpCapabilitySnapshot>,
    journal: Arc<AcpEventJournal>,
    attachments: HashMap<acp::SessionId, AcpAttachmentSnapshot>,
    checkout_leases: HashMap<acp::SessionId, std::fs::File>,
    /// When each attachment was made, so snapshots list them in attach order
    /// and the last one is the session most recently opened.
    attach_order: HashMap<acp::SessionId, u64>,
    next_attach: u64,
    /// One immutable successful-turn boundary per attachment; never a streamed tip.
    fork_boundaries: HashMap<acp::SessionId, ForkBoundary>,
    /// Pending load/resume sessions and usage received before their reply.
    attaching: HashMap<acp::SessionId, Attaching>,
    /// Initial command offers can follow session/new's reply before the actor
    /// settles that reply. Hold at most one session offer per pending attachment
    /// whose id is not yet known, plus offers for explicitly claimed loads.
    initial_commands: HashMap<acp::SessionId, Vec<acp::AvailableCommand>>,
    /// Config updates can follow session/new's reply the same way: ego's
    /// deferred readiness reports `failed` right after a pending reply. Hold the
    /// latest one per pending attachment whose id is not yet known; dropping it
    /// leaves every waiter blind until its deadline.
    initial_config: HashMap<acp::SessionId, acp::ConfigOptionUpdate>,
    // Setup can report MCP exclusions before session/new names its session.
    // Only that exact successful reply may claim these bounded notices.
    initial_notices: HashMap<acp::SessionId, Vec<acp::SessionUpdate>>,
    unidentified_attaches: usize,
    /// What each session's current turn has shown so far, which decides
    /// whether an `idle` ends it.
    turn_progress: HashMap<acp::SessionId, TurnProgress>,
    accepted_prompts: HashMap<acp::SessionId, AcceptedPrompts>,
    // The actor orders claims before sending any bytes to the agent.
    submitted_suggestions: HashSet<(acp::SessionId, String)>,
    /// The resume asked for while a pause was pending, at most one per session.
    /// ego refuses a resume until the pause reaches its boundary.
    /// [`Self::send_due_resumes`] sends it there or drops it.
    resume_at_boundary: HashMap<acp::SessionId, EgoHoldRequest>,
    /// Open seats in the order the agent asked, which is the order they are
    /// shown in and the order a cancel settles them in. A map keyed by id
    /// would have made that order depend on hashing.
    seats: Vec<Seat>,
    /// Set once, by whichever request first got a denial of something the
    /// snapshot advertised.
    ///
    /// Shared with the futures [`Self::send`] hands to the supervisor, because
    /// that is where an answer actually arrives and it arrives long after the
    /// actor decided to ask. Reading it belongs to the supervisor: the actor
    /// can refuse an operation but cannot end a connection.
    contradicted: Arc<AtomicBool>,
    /// Where a host reads this connection's attachments from.
    ///
    /// A callback rather than the manager's map, because the actor's business
    /// is what the attachments *are* and not where they are kept. What it buys
    /// is the ordering: the actor can publish and only then answer, in one
    /// stretch of its own code, so no caller can be handed a result the
    /// snapshot has not caught up with yet.
    publish: Publish,
    /// Tools and children per attachment: the activity facts the attachment
    /// itself does not hold.
    trackers: HashMap<acp::SessionId, ActivityTracker>,
    /// Attachments whose activity changed since the last [`Self::flush_activity`].
    activity_changed: Vec<acp::SessionId>,
}

/// What the current turn of one session has shown so far.
///
/// An `idle` ends a turn only once the turn has shown it is the agent's: the
/// agent said it was working, or inserted the prompt that opened the turn.
#[derive(Default)]
struct TurnProgress {
    observed_running: bool,
    inserted: bool,
    /// An `idle` taken before either; the insertion decides whether it ends
    /// the turn.
    deferred_idle: Option<acp::IdleStateUpdate>,
}

#[derive(Default)]
struct ForkBoundary {
    pending_message: Option<String>,
    completed_message: Option<String>,
}

impl ForkBoundary {
    fn settle(&mut self, successful: bool) {
        let pending = self.pending_message.take();
        if successful && pending.is_some() {
            self.completed_message = pending;
        }
    }
}

/// Hand a host the attachments as they now stand.
pub(super) type Publish = Arc<dyn Fn(Vec<AcpAttachmentSnapshot>) + Send + Sync>;

impl ConnectionActor {
    pub(super) fn new(
        connection_id: AcpConnectionId,
        capabilities: Arc<AcpCapabilitySnapshot>,
        journal: Arc<AcpEventJournal>,
        publish: Publish,
    ) -> Self {
        Self {
            connection_id,
            system_prompt: None,
            bot_forks: None,
            bot_permission: None,
            capabilities,
            journal,
            attachments: HashMap::new(),
            checkout_leases: HashMap::new(),
            attach_order: HashMap::new(),
            next_attach: 0,
            fork_boundaries: HashMap::new(),
            attaching: HashMap::new(),
            initial_commands: HashMap::new(),
            initial_config: HashMap::new(),
            initial_notices: HashMap::new(),
            unidentified_attaches: 0,
            turn_progress: HashMap::new(),
            accepted_prompts: HashMap::new(),
            submitted_suggestions: HashSet::new(),
            resume_at_boundary: HashMap::new(),
            seats: Vec::new(),
            contradicted: Arc::new(AtomicBool::new(false)),
            publish,
            trackers: HashMap::new(),
            activity_changed: Vec::new(),
        }
    }

    /// Show a host what this connection is attached to, as it now stands.
    ///
    /// Called before the answer that made it true is sent, never after: a
    /// caller that reads the snapshot the instant its request returns must not
    /// see the connection as it was before it asked.
    ///
    /// Every attachment's activity is derived again first, so the snapshot a
    /// host reads never disagrees with the turn, seats and tools it was derived
    /// from.
    fn publish(&mut self) {
        let mut changed = Vec::new();
        for (session_id, attachment) in &mut self.attachments {
            let turn_running = attachment.state != AcpAttachmentState::Paused
                && attachment
                    .active_turn
                    .as_ref()
                    .is_some_and(|turn| turn.state != AcpTurnState::Settled);
            let human_waits = self
                .seats
                .iter()
                .filter(|seat| &seat.session_id == session_id)
                .map(|seat| AcpHumanWait {
                    request_id: seat.request_id,
                    kind: match seat.interaction {
                        Interaction::Permission { .. } => AcpHumanWaitKind::Permission,
                        Interaction::Elicitation { .. } => AcpHumanWaitKind::Question,
                    },
                })
                .collect();
            let next = self.trackers.entry(session_id.clone()).or_default().derive(
                turn_running,
                human_waits,
                &attachment.activity,
            );
            if next.revision != attachment.activity.revision {
                attachment.activity = next;
                changed.push(session_id.clone());
            }
        }
        for session_id in changed {
            if !self.activity_changed.contains(&session_id) {
                self.activity_changed.push(session_id);
            }
        }
        (self.publish)(self.attachments());
    }

    /// Put every activity change since the last call on the stream.
    ///
    /// Called by the supervisor after each command and each answer, so the
    /// change follows the event that caused it rather than preceding it.
    pub(super) fn flush_activity(&mut self) {
        for session_id in std::mem::take(&mut self.activity_changed) {
            let Some(attachment) = self.attachments.get(&session_id) else {
                continue;
            };
            let turn_id = attachment.active_turn.as_ref().map(|turn| turn.turn_id);
            let activity = attachment.activity.clone();
            self.journal.append(
                Some(session_id),
                turn_id,
                AcpClientEvent::ActivityChanged { activity },
            );
        }
    }

    /// Whether the agent has denied something it advertised.
    ///
    /// True only after the answer that says so has been handed to the caller
    /// that asked, so a connection ends behind a settled request rather than
    /// instead of one.
    pub(super) fn contradicted(&self) -> bool {
        self.contradicted.load(Ordering::Acquire)
    }

    /// The attachments in a stable order, for the connection snapshot.
    ///
    /// A `HashMap` iterated raw would reorder the list between two reads of an
    /// unchanged connection, which a host would render as sessions jumping
    /// about. Sorting by id is enough to stop that; it also happens to be
    /// creation order against ego, whose session ids are UUIDv7, but the
    /// ordering is chosen for stability and does not depend on that.
    fn attachments(&self) -> Vec<AcpAttachmentSnapshot> {
        // Attach order, not id order: ids from one agent need not sort the
        // way sessions were opened (ego mints v5 ids for new sessions and v7
        // ids for forks), and a host reads the last one as the session most
        // recently opened.
        let mut attachments: Vec<_> = self.attachments.values().cloned().collect();
        attachments
            .sort_by_key(|attachment| self.attach_order.get(&attachment.session_id).copied());
        attachments
    }

    /// Decide one command and write it, in that order.
    ///
    /// Nothing here waits for an answer. What is returned goes into
    /// `in_flight`, and the actor is free to read the next command — which is
    /// what lets a cancel reach a prompt that is still running.
    ///
    /// Most commands change nothing until their answer comes back, but three
    /// change something the moment they are decided: a prompt starts a turn, a
    /// cancel sweeps the seats that turn was waiting on, and an answer takes a
    /// seat away. Those publish here. Without it the connection snapshot would
    /// go on saying a session is idle for as long as a turn takes to produce
    /// its first update — which, for a model thinking, is exactly the stretch
    /// where a host most needs to know otherwise.
    pub(super) fn handle(
        &mut self,
        command: Command,
        connection: &ConnectionTo<Agent>,
        in_flight: &InFlight,
    ) {
        match command {
            Command::NewSession {
                authority,
                profiles,
                reply,
            } => {
                tracing::info!(
                    source = "acp",
                    connection_id = %self.connection_id,
                    method = "session/new",
                    "ACP attach"
                );
                match checkout_lease(&authority).and_then(|lease| {
                    self.start_new_session(&authority, profiles, connection)
                        .map(|sent| (lease, sent))
                }) {
                    Ok((lease, sent)) => {
                        self.unidentified_attaches += 1;
                        in_flight.push(Box::pin(async move {
                            Pending::Attach {
                                claimed: None,
                                outcome: sent.await,
                                authority,
                                lease,
                                reply,
                            }
                        }));
                    }
                    Err(error) => drop(reply.send(Err(error))),
                }
            }
            Command::Attach {
                at_message_id,
                accepted_prompts,
                kind,
                session_id,
                authority,
                reply,
            } => match checkout_lease(&authority).and_then(|lease| {
                self.start_attach(kind, session_id, &authority, at_message_id, connection)
                    .map(|(claimed, sent)| (lease, claimed, sent))
            }) {
                Ok((lease, claimed, sent)) => {
                    if let Some(session_id) = &claimed {
                        self.accepted_prompts
                            .insert(session_id.clone(), accepted_prompts);
                    }
                    if claimed.is_none() {
                        self.unidentified_attaches += 1;
                    }
                    in_flight.push(Box::pin(async move {
                        Pending::Attach {
                            claimed,
                            outcome: sent.await,
                            authority,
                            lease,
                            reply,
                        }
                    }));
                }
                Err(error) => drop(reply.send(Err(error))),
            },
            Command::Detach {
                kind,
                session_id,
                reply,
            } => match self.start_detach(kind, &session_id, connection) {
                Ok(sent) => {
                    self.resume_at_boundary.remove(&session_id);
                    in_flight.push(Box::pin(async move {
                        Pending::Detach {
                            session_id,
                            outcome: sent.await,
                            reply,
                        }
                    }));
                }
                Err(error) => drop(reply.send(Err(error))),
            },
            Command::ListSessions { request, reply } => match self.require(AcpOperation::List) {
                Ok(()) => {
                    let sent = self.send(request, connection, Some(AcpOperation::List));
                    in_flight.push(Box::pin(async move {
                        Pending::List {
                            outcome: sent.await,
                            reply,
                        }
                    }));
                }
                Err(error) => drop(reply.send(Err(error))),
            },
            Command::Prompt {
                session_id,
                prompt,
                meta,
                idempotency_key,
                after_cancel,
                suggestion,
                reply,
            } => {
                if let Some(expected) = after_cancel
                    && !self.attachments.get(&session_id).is_some_and(|attachment| {
                        attachment.state == AcpAttachmentState::Idle
                            && attachment.active_turn.as_ref().is_some_and(|turn| {
                                turn.turn_id == expected
                                    && turn.state == AcpTurnState::Settled
                                    && turn.stop_reason == Some(acp::StopReason::Cancelled)
                            })
                    })
                {
                    let _ = reply.send(Err(AcpClientError::no_active_turn(
                        self.connection_id,
                        session_id,
                    )));
                    return;
                }
                let mut idempotency_key = idempotency_key;
                let suggested_reply = match suggestion {
                    None => None,
                    Some(suggestion) => {
                        if suggestion.offer_id.trim().is_empty() || suggestion.offer_id.len() > 1024
                        {
                            let _ = reply.send(Err(AcpClientError::invalid_input(
                                "The suggested reply is unavailable",
                            )));
                            return;
                        }
                        let [acp::ContentBlock::Text(text)] = prompt.as_slice() else {
                            let _ = reply.send(Err(AcpClientError::invalid_input(
                                "A suggested reply must be one text block",
                            )));
                            return;
                        };
                        let offer_id = suggestion.offer_id;
                        if text.text.trim().is_empty()
                            || text.text.len() > 4096
                            || self.submitted_suggestions.len() >= 4096
                            || !self
                                .submitted_suggestions
                                .insert((session_id.clone(), offer_id.clone()))
                        {
                            let _ = reply.send(Err(AcpClientError::invalid_input(
                                "This suggested reply is no longer available",
                            )));
                            return;
                        }
                        use sha2::{Digest, Sha256};
                        idempotency_key = Some(format!(
                            "tuic-suggested-reply-{}",
                            hex::encode(Sha256::digest(offer_id.as_bytes()))
                        ));
                        Some(AcpSuggestedReplyReceipt {
                            offer_id,
                            text: text.text.clone(),
                            source: suggestion.source,
                            at: chrono::Utc::now(),
                        })
                    }
                };
                match self.start_prompt(
                    &session_id,
                    prompt,
                    meta,
                    idempotency_key.clone(),
                    connection,
                ) {
                    Ok((turn_id, starter, sent)) => {
                        let _ = reply.send(Ok(turn_id));
                        in_flight.push(Box::pin(async move {
                            Pending::Turn {
                                session_id,
                                turn_id,
                                starter,
                                idempotency_key,
                                suggested_reply,
                                outcome: sent.await,
                            }
                        }));
                    }
                    Err(error) => {
                        if let Some(choice) = suggested_reply {
                            self.submitted_suggestions
                                .remove(&(session_id, choice.offer_id));
                        }
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Command::WakeIdle {
                session_id,
                prompt,
                observed,
                reply,
            } => {
                // A fork of a bot's conversation is no reason to hold back its mail.
                let own = || {
                    self.attachments.values().filter(|attachment| {
                        self.bot_forks
                            .as_ref()
                            .is_none_or(|forks| !forks.contains(attachment.session_id.0.as_ref()))
                    })
                };
                if TurnMarks::of(own()) != observed
                    || own().any(|attachment| {
                        attachment.state != AcpAttachmentState::Idle
                            || attachment
                                .active_turn
                                .as_ref()
                                .is_some_and(|turn| turn.state != AcpTurnState::Settled)
                    })
                {
                    let _ = reply.send(Ok(None));
                    return;
                }
                match self.start_prompt(&session_id, prompt, None, None, connection) {
                    Ok((turn_id, starter, sent)) => {
                        let _ = reply.send(Ok(Some(turn_id)));
                        in_flight.push(Box::pin(async move {
                            Pending::Turn {
                                session_id,
                                turn_id,
                                starter,
                                idempotency_key: None,
                                suggested_reply: None,
                                outcome: sent.await,
                            }
                        }));
                    }
                    Err(error) => drop(reply.send(Err(error))),
                }
            }
            Command::Cancel {
                session_id,
                expected_turn,
                require_running,
                reply,
            } => {
                let _ = reply.send(self.cancel(
                    &session_id,
                    expected_turn,
                    require_running,
                    connection,
                ));
            }
            Command::CancelToolCall {
                session_id,
                tool_call_id,
                reply,
            } => match self.start_tool_call_cancel(&session_id, tool_call_id, connection) {
                Ok(sent) => in_flight.push(Box::pin(async move {
                    Pending::ToolCallCancel {
                        outcome: sent.await.map(|_| ()),
                        reply,
                    }
                })),
                Err(error) => drop(reply.send(Err(error))),
            },
            Command::Respond {
                request_id,
                answer,
                source,
                reply,
            } => {
                let _ = reply.send(self.respond(request_id, answer, source));
            }
            Command::PendingInteractions { reply } => {
                let _ = reply.send(Ok(self.pending_interactions()));
            }
            Command::SetConfigOption { request, reply } => {
                let session_id = request.session_id.clone();
                match self.start_config(request, connection) {
                    Ok(sent) => in_flight.push(Box::pin(async move {
                        Pending::Config {
                            session_id,
                            outcome: sent.await,
                            reply,
                        }
                    })),
                    Err(error) => drop(reply.send(Err(error))),
                }
            }
            Command::Hold {
                release,
                request,
                reply,
            } => {
                if release && self.pause_pending(&request.session_id) {
                    let _ = reply.send(self.keep_resume(request));
                    return;
                }
                let session_id = request.session_id.clone();
                match self.start_hold(release, &request, connection) {
                    Ok(sent) => {
                        // The last thing a person asked for wins.
                        self.resume_at_boundary.remove(&session_id);
                        in_flight.push(Box::pin(async move {
                            Pending::Hold {
                                session_id,
                                outcome: sent.await,
                                reply: Some(reply),
                            }
                        }));
                    }
                    Err(error) => drop(reply.send(Err(error))),
                }
            }
            Command::RetryProvider { session_id, reply } => {
                let operation = AcpOperation::RetryProvider;
                if let Err(error) = self
                    .require(operation)
                    .and_then(|()| self.attachment(&session_id).map(|_| ()))
                {
                    let _ = reply.send(Err(error));
                } else {
                    let sent = self.send(
                        ego_ext::EgoRetryWire {
                            v: ego_ext::EGO_EXTENSION_VERSION,
                            session_id: session_id.0.to_string(),
                        },
                        connection,
                        Some(operation),
                    );
                    in_flight.push(Box::pin(async move {
                        Pending::RetryProvider {
                            outcome: sent.await,
                            reply,
                        }
                    }));
                }
            }
            Command::Compact { request, reply }
                if !self
                    .capabilities
                    .availability(AcpOperation::Compact)
                    .available =>
            {
                let session_id = request.session_id;
                match self.start_compact_command(&session_id, connection) {
                    Ok((turn_id, starter, sent)) => {
                        let _ = reply.send(Ok(AcpCompactReceipt::Command {
                            session_id: session_id.clone(),
                            turn_id,
                        }));
                        in_flight.push(Box::pin(async move {
                            Pending::Turn {
                                session_id,
                                turn_id,
                                starter,
                                idempotency_key: None,
                                suggested_reply: None,
                                outcome: sent.await,
                            }
                        }));
                    }
                    Err(error) => drop(reply.send(Err(error))),
                }
            }
            Command::Compact { request, reply } => match self.start_compact(&request, connection) {
                Ok(sent) => in_flight.push(Box::pin(async move {
                    Pending::Compact {
                        outcome: sent.await,
                        reply,
                    }
                })),
                Err(error) => drop(reply.send(Err(error))),
            },
        }
    }

    /// Set one config option, against the offer this session published.
    ///
    /// Validated here and not only by ego, because the offer is already on the
    /// attachment: a value this session never listed has no meaning to send,
    /// and a round trip to be told so is a round trip that could instead have
    /// been a clear local refusal naming the option.
    fn start_config(
        &mut self,
        request: acp::SetSessionConfigOptionRequest,
        connection: &ConnectionTo<Agent>,
    ) -> Result<Sent<acp::SetSessionConfigOptionResponse>, AcpClientError> {
        let attachment = self.attachment(&request.session_id)?;
        let offered = attachment
            .config_options
            .iter()
            .find(|option| option.config_id == request.config_id)
            .ok_or_else(|| {
                AcpClientError::not_offered(
                    self.connection_id,
                    request.session_id.clone(),
                    format_args!("a `{}` config option", request.config_id.0),
                )
            })?;

        match (&offered.kind, &request.value) {
            (
                acp::SessionConfigKind::Select(select),
                acp::SessionConfigOptionValue::Id { value },
            ) => {
                if !offers_value(select, value) {
                    return Err(AcpClientError::not_offered(
                        self.connection_id,
                        request.session_id.clone(),
                        format_args!("`{}` as a value for `{}`", value.0, request.config_id.0),
                    ));
                }
            }
            // Boolean options are excluded by this client's own contract, not
            // by the agent's: nothing here renders or answers one, so claiming
            // to set it would be claiming a seat that does not exist.
            (acp::SessionConfigKind::Boolean(_), _) => {
                self.require(AcpOperation::ClientBooleanConfig)?;
            }
            (acp::SessionConfigKind::Select(_), acp::SessionConfigOptionValue::Boolean { .. }) => {
                return Err(AcpClientError::invalid_input(format!(
                    "the `{}` config option is a select and takes a value id, not a boolean",
                    request.config_id.0
                )));
            }
            _ => {}
        }

        Ok(self.send(request, connection, None))
    }

    /// Ask ego to hold this session at a boundary, or to let it go.
    fn start_hold(
        &mut self,
        release: bool,
        request: &EgoHoldRequest,
        connection: &ConnectionTo<Agent>,
    ) -> Result<Sent<EgoHoldResponse>, AcpClientError> {
        let operation = if release {
            AcpOperation::ResumeTurn
        } else {
            AcpOperation::Pause
        };
        self.require(operation)?;
        self.attachment(&request.session_id)?;
        let request_id = self.name_request(request.request_id, operation)?;

        let v = ego_ext::EGO_EXTENSION_VERSION;
        let session_id = request.session_id.0.to_string();
        // The const generic is what picks the method name, so the runtime
        // choice is made once, here, rather than by a string passed downwards.
        // Both arms answer with the same type, which is the contract itself:
        // pause and resume differ in what they ask for, not in what they say.
        Ok(if release {
            self.send(
                ego_ext::EgoHoldWire::<true> {
                    v,
                    session_id,
                    request_id,
                },
                connection,
                Some(operation),
            )
        } else {
            self.send(
                ego_ext::EgoHoldWire::<false> {
                    v,
                    session_id,
                    request_id,
                },
                connection,
                Some(operation),
            )
        })
    }

    fn pause_pending(&self, session_id: &acp::SessionId) -> bool {
        self.attachments
            .get(session_id)
            .is_some_and(|attachment| attachment.state == AcpAttachmentState::PausePending)
    }

    /// Keep a resume for the pause boundary, and answer as ego answers a pause
    /// that has not landed: `pending`.
    fn keep_resume(&mut self, request: EgoHoldRequest) -> Result<EgoHoldResponse, AcpClientError> {
        self.require(AcpOperation::ResumeTurn)?;
        self.name_request(request.request_id, AcpOperation::ResumeTurn)?;
        let answer = EgoHoldResponse {
            v: ego_ext::EGO_EXTENSION_VERSION,
            session_id: request.session_id.clone(),
            request_id: request.request_id,
            state: AcpHoldState::Pending,
        };
        self.resume_at_boundary
            .insert(request.session_id.clone(), request);
        Ok(answer)
    }

    /// Send each kept resume whose pause has landed, and drop each one whose
    /// pause is gone: the turn ended or was stopped, or the session left.
    ///
    /// Called by the supervisor after every command and every answer, so a
    /// state change cannot pass unseen.
    pub(super) fn send_due_resumes(
        &mut self,
        connection: &ConnectionTo<Agent>,
        in_flight: &InFlight,
    ) {
        let decided: Vec<_> = self
            .resume_at_boundary
            .keys()
            .filter(|session_id| !self.pause_pending(session_id))
            .cloned()
            .collect();
        for session_id in decided {
            let Some(request) = self.resume_at_boundary.remove(&session_id) else {
                continue;
            };
            if self
                .attachments
                .get(&session_id)
                .is_none_or(|attachment| attachment.state != AcpAttachmentState::Paused)
            {
                continue;
            }
            match self.start_hold(true, &request, connection) {
                Ok(sent) => in_flight.push(Box::pin(async move {
                    Pending::Hold {
                        session_id,
                        outcome: sent.await,
                        reply: None,
                    }
                })),
                Err(error) => self.settle_hold(&session_id, Err(error), None),
            }
        }
    }

    /// Ask ego to compact this session into a successor.
    fn start_compact(
        &mut self,
        request: &EgoCompactRequest,
        connection: &ConnectionTo<Agent>,
    ) -> Result<Sent<EgoCompactResponse>, AcpClientError> {
        self.require(AcpOperation::Compact)?;
        self.attachment(&request.session_id)?;
        let request_id = self.name_request(request.request_id, AcpOperation::Compact)?;

        Ok(self.send(
            ego_ext::EgoCompactWire {
                v: ego_ext::EGO_EXTENSION_VERSION,
                session_id: request.session_id.0.to_string(),
                request_id,
            },
            connection,
            Some(AcpOperation::Compact),
        ))
    }

    /// Compact with the `/compact` command that the session announces, as a turn of its own.
    fn start_compact_command(
        &mut self,
        session_id: &acp::SessionId,
        connection: &ConnectionTo<Agent>,
    ) -> Result<(AcpTurnId, bool, Sent<acp::PromptResponse>), AcpClientError> {
        let attachment = self.attachment(session_id)?;
        let announced = attachment
            .available_commands
            .iter()
            .any(|command| matches!(command, acp::AvailableCommand::Command(command) if command.name == "compact"));
        if !announced {
            self.require(AcpOperation::Compact)?;
        }
        if attachment.state != AcpAttachmentState::Idle || self.turn_running(session_id) {
            return Err(AcpClientError::not_idle(
                self.connection_id,
                session_id.clone(),
            ));
        }
        self.start_prompt(session_id, vec!["/compact".into()], None, None, connection)
    }

    /// The caller's request id, refused here if ego would refuse it.
    ///
    /// A nil UUID is the one value ego rejects outright, and it is also the one
    /// a caller reaches by default-constructing rather than deciding. Catching
    /// it before the write keeps the failure at the caller instead of arriving
    /// as an opaque `invalid_params` a round trip later.
    fn name_request(
        &self,
        request_id: uuid::Uuid,
        operation: AcpOperation,
    ) -> Result<String, AcpClientError> {
        if request_id.is_nil() {
            return Err(AcpClientError::invalid_input(format!(
                "{operation:?} needs a request id that names one attempt, not a nil UUID"
            )));
        }
        Ok(request_id.to_string())
    }

    /// Take in one request the agent is waiting on a person for.
    ///
    /// A request this client has no seat for is answered here and now rather
    /// than held: every seat it has belongs to an attachment, so an elicitation
    /// scoped to something else, or a permission for a session it let go, is one
    /// no person can ever be shown. Holding it would leave the agent waiting on
    /// a human who does not exist.
    ///
    /// A request in a mode this client never advertised gets the same answer,
    /// for a different reason and with the same honesty: see
    /// [`Interaction::advertised`]. Either way the agent is told at once, in the
    /// vocabulary it asked in.
    ///
    /// A seated request is watched until it is answered: the agent may take
    /// the question back with `$/cancel_request`, and the seat then closes
    /// with the answer that grants nothing ([`Self::withdraw`]).
    fn seat(&mut self, mut interaction: Interaction, in_flight: &InFlight) {
        let request_id = AcpHostRequestId::new();
        let session_id = match interaction.session_id() {
            Some(session_id)
                if interaction.advertised() && self.attachments.contains_key(&session_id) =>
            {
                session_id
            }
            unseatable => {
                // Both halves are recorded even though no one could have acted
                // on them: a host reading the stream is owed the fact that the
                // agent asked, and that the answer it got was nobody's.
                self.journal
                    .append(unseatable.clone(), None, interaction.requested(request_id));
                let refusal = interaction.refusal();
                let event = Self::settled(request_id, &refusal, None);
                interaction.answer(refusal);
                self.journal.append(unseatable, None, event);
                return;
            }
        };

        let turn_id = self.turn_of(&session_id);
        self.show_permission_subject(&session_id, turn_id, &interaction);
        self.add_call_input(&session_id, &mut interaction);
        if let Interaction::Permission { request, .. } = &mut interaction {
            super::mcp_call::attach(request);
        }
        if let (Some((bot, server)), Interaction::Permission { request, .. }) =
            (&self.bot_permission, &interaction)
            && let Some(option) = crate::bots::tool_permissions::allow(bot, server, request)
        {
            let answer = Answer::Permission(acp::RequestPermissionOutcome::Selected(
                acp::SelectedPermissionOutcome::new(option),
            ));
            // This is a bot rule, never an answer attributed to a person.
            let settled = Self::settled(request_id, &answer, None);
            interaction.answer(answer);
            self.journal.append(Some(session_id), turn_id, settled);
            return;
        }
        let asked = interaction.requested(request_id);
        let cancellation = interaction.cancellation();
        let (watched, answered) = oneshot::channel();
        in_flight.push(Box::pin(async move {
            tokio::select! {
                () = cancellation.cancelled() => {}
                _ = answered => {}
            }
            Pending::Withdrawn { request_id }
        }));
        self.seats.push(Seat {
            request_id,
            session_id: session_id.clone(),
            interaction,
            _watched: watched,
        });
        self.republish(&session_id);
        self.publish();
        self.journal.append(Some(session_id), turn_id, asked);
    }

    /// A permission about a tool call carries that call as a
    /// `tool_call_update`. It is applied as one, before the question is
    /// published, so a host draws the call the person is asked about even when
    /// no separate update for it came first.
    fn show_permission_subject(
        &mut self,
        session_id: &acp::SessionId,
        turn_id: Option<AcpTurnId>,
        interaction: &Interaction,
    ) {
        let Interaction::Permission { request, .. } = interaction else {
            return;
        };
        let Some(acp::RequestPermissionSubject::ToolCall(subject)) = &request.subject else {
            return;
        };
        let update = acp::SessionUpdate::ToolCallUpdate(subject.tool_call.clone());
        let turn_running = self.attachments.get(session_id).is_some_and(|attachment| {
            attachment
                .active_turn
                .as_ref()
                .is_some_and(|turn| turn.state != AcpTurnState::Settled)
        });
        // The caller publishes right after, which carries a tracker change.
        self.trackers
            .entry(session_id.clone())
            .or_default()
            .observe(&update, turn_running);
        self.journal.append(
            Some(session_id.clone()),
            turn_id,
            AcpClientEvent::SessionUpdate {
                update: Box::new(update),
            },
        );
    }

    /// Codex names the tool call of a permission by id only; what the call was
    /// given came in an earlier update. Put it on the request, so every host
    /// can show what the person allows without a transcript of its own.
    fn add_call_input(&self, session_id: &acp::SessionId, interaction: &mut Interaction) {
        let Interaction::Permission { request, .. } = interaction else {
            return;
        };
        let Some(acp::RequestPermissionSubject::ToolCall(subject)) = &mut request.subject else {
            return;
        };
        let call = &mut subject.tool_call;
        if call.raw_input.is_undefined()
            && let Some(input) = self
                .trackers
                .get(session_id)
                .and_then(|tracker| tracker.input(call.tool_call_id.0.as_ref()))
        {
            call.raw_input = Some(Some(input.clone())).into();
        }
    }

    /// Answer one open seat, once.
    fn respond(
        &mut self,
        request_id: AcpHostRequestId,
        answer: Answer,
        source: Option<AcpAnswerSource>,
    ) -> Result<AcpInteractionSettlement, AcpClientError> {
        let index = self
            .seats
            .iter()
            .position(|seat| seat.request_id == request_id)
            .ok_or_else(|| AcpClientError::interaction_settled(self.connection_id, request_id))?;
        // Validated before the seat is taken, so a refused answer leaves the
        // seat open for a valid one instead of stranding the agent.
        self.validate(&self.seats[index], &answer)?;

        let seat = self.seats.remove(index);
        let intervention = match &seat.interaction {
            Interaction::Elicitation { request, .. } => request
                .meta
                .as_ref()
                .and_then(|meta| meta.get("it.straus.tuicommander/intervention"))
                .and_then(|target| target.get("kind"))
                .and_then(serde_json::Value::as_str)
                .filter(|kind| matches!(*kind, "terminal" | "preview")),
            _ => None,
        };
        let receipt = source.map(|source| AcpAnswerReceipt {
            source,
            at: chrono::Utc::now(),
            intervention: intervention.map(str::to_owned),
            choice: match (&seat.interaction, &answer) {
                (
                    Interaction::Permission { request, .. },
                    Answer::Permission(acp::RequestPermissionOutcome::Selected(selected)),
                ) => request
                    .options
                    .iter()
                    .find(|option| option.option_id == selected.option_id)
                    .map(|option| option.name.clone()),
                (_, Answer::Elicitation(action)) if intervention.is_some() => match action {
                    acp::ElicitationAction::Accept(_) => Some("Done".into()),
                    acp::ElicitationAction::Decline => Some("Skipped".into()),
                    _ => None,
                },
                (
                    Interaction::Elicitation { request, .. },
                    Answer::Elicitation(acp::ElicitationAction::Accept(accepted)),
                ) => Some(
                    fixed_form_choice(&request.mode, accepted).unwrap_or_else(|| "Accepted".into()),
                ),
                (_, Answer::Elicitation(acp::ElicitationAction::Decline)) => {
                    Some("Declined".into())
                }
                _ => None,
            },
        });
        let event = Self::settled(request_id, &answer, receipt);
        let turn_id = self.turn_of(&seat.session_id);
        seat.interaction.answer(answer);
        self.republish(&seat.session_id);
        self.publish();
        self.journal
            .append(Some(seat.session_id.clone()), turn_id, event);
        Ok(AcpInteractionSettlement { request_id })
    }

    /// Close one seat the agent stopped waiting on.
    ///
    /// The request still gets its response — the protocol answers a cancelled
    /// permission with `cancelled`, not with silence — and a host reads the
    /// same settlement it reads for any other answer. A seat that was already
    /// answered is not there to close: its watch ended because it was let go.
    fn withdraw(&mut self, request_id: AcpHostRequestId) {
        let Some(seat) = self.seats.iter().find(|seat| seat.request_id == request_id) else {
            return;
        };
        let refusal = seat.interaction.refusal();
        // A refusal is valid at its own seat, so this cannot be turned away.
        let _ = self.respond(request_id, refusal, None);
    }

    /// Settle every seat one session is waiting on, in the order they were
    /// asked, with the answer that grants nothing.
    fn sweep(&mut self, session_id: &acp::SessionId) {
        let mut swept = Vec::new();
        let mut index = 0;
        while index < self.seats.len() {
            if &self.seats[index].session_id == session_id {
                swept.push(self.seats.remove(index));
            } else {
                index += 1;
            }
        }
        self.republish(session_id);
        self.publish();
        for seat in swept {
            let refusal = seat.interaction.refusal();
            let event = Self::settled(seat.request_id, &refusal, None);
            let turn_id = self.turn_of(&seat.session_id);
            seat.interaction.answer(refusal);
            self.journal
                .append(Some(seat.session_id.clone()), turn_id, event);
        }
    }

    fn pending_interactions(&self) -> Vec<AcpPendingInteraction> {
        self.seats
            .iter()
            .map(|seat| match &seat.interaction {
                Interaction::Permission { request, .. } => AcpPendingInteraction::Permission {
                    request_id: seat.request_id,
                    session_id: seat.session_id.clone(),
                    request: request.clone(),
                },
                Interaction::Elicitation { request, .. } => AcpPendingInteraction::Elicitation {
                    request_id: seat.request_id,
                    session_id: seat.session_id.clone(),
                    request: request.clone(),
                },
            })
            .collect()
    }

    /// Whether this answer can be given at this seat.
    fn validate(&self, seat: &Seat, answer: &Answer) -> Result<(), AcpClientError> {
        match (&seat.interaction, answer) {
            (Interaction::Permission { request, .. }, Answer::Permission(outcome)) => {
                let selected = match outcome {
                    acp::RequestPermissionOutcome::Selected(selected) => selected,
                    acp::RequestPermissionOutcome::Cancelled(_) => return Ok(()),
                    // An outcome outside the two the protocol defines is the
                    // same case as an elicitation action outside its three:
                    // refused, never forwarded, and the seat stays open.
                    _ => {
                        return Err(AcpClientError::invalid_input(
                            "this is not a permission outcome the protocol defines",
                        ));
                    }
                };
                if request
                    .options
                    .iter()
                    .any(|option| option.option_id == selected.option_id)
                {
                    return Ok(());
                }
                Err(AcpClientError::unoffered_option(
                    self.connection_id,
                    seat.session_id.clone(),
                    &selected.option_id,
                ))
            }
            (Interaction::Elicitation { .. }, Answer::Elicitation(action)) => {
                let acp::ElicitationAction::Other(other) = action else {
                    return Ok(());
                };
                Err(AcpClientError::undefined_action(
                    self.connection_id,
                    seat.session_id.clone(),
                    &other.action,
                ))
            }
            _ => Err(AcpClientError::invalid_input(
                "this answer does not belong to the request it names",
            )),
        }
    }

    fn settled(
        request_id: AcpHostRequestId,
        answer: &Answer,
        receipt: Option<AcpAnswerReceipt>,
    ) -> AcpClientEvent {
        match answer {
            Answer::Permission(outcome) => AcpClientEvent::PermissionSettled {
                request_id,
                receipt,
                outcome: outcome.clone(),
            },
            Answer::Elicitation(action) => AcpClientEvent::ElicitationSettled {
                request_id,
                receipt,
                action: action.clone(),
            },
        }
    }

    /// The turn a session is running, if it is running one.
    fn turn_of(&self, session_id: &acp::SessionId) -> Option<AcpTurnId> {
        self.attachments
            .get(session_id)?
            .active_turn
            .as_ref()
            .map(|turn| turn.turn_id)
    }

    /// Copy the open seats back onto the attachment a host reads.
    fn republish(&mut self, session_id: &acp::SessionId) {
        let permissions: Vec<_> = self
            .seats
            .iter()
            .filter(|seat| {
                &seat.session_id == session_id
                    && matches!(seat.interaction, Interaction::Permission { .. })
            })
            .map(|seat| seat.request_id)
            .collect();
        let elicitations: Vec<_> = self
            .seats
            .iter()
            .filter(|seat| {
                &seat.session_id == session_id
                    && matches!(seat.interaction, Interaction::Elicitation { .. })
            })
            .map(|seat| seat.request_id)
            .collect();
        if let Some(attachment) = self.attachments.get_mut(session_id) {
            attachment.pending_permission_ids = permissions;
            attachment.pending_elicitation_ids = elicitations;
        }
    }

    /// Take in one answer we asked for, or one piece of news we did not.
    pub(super) fn accept(
        &mut self,
        accepted: Accepted,
        connection: &ConnectionTo<Agent>,
        in_flight: &InFlight,
    ) {
        match accepted {
            Accepted::Settled(pending) => self.settle(*pending, connection, in_flight),
            Accepted::Inbound(inbound) => match *inbound {
                Inbound::Update(notification) => self.project(*notification),
                Inbound::Interaction(interaction) => self.seat(*interaction, in_flight),
            },
        }
    }

    fn settle(&mut self, pending: Pending, connection: &ConnectionTo<Agent>, in_flight: &InFlight) {
        match pending {
            Pending::Attach {
                claimed,
                outcome,
                authority,
                lease,
                reply,
            } => {
                if claimed.is_none() {
                    self.unidentified_attaches -= 1;
                    if let Some(forks) = &self.bot_forks {
                        let fork = outcome.as_ref().ok().filter(|attached| attached.forked);
                        forks.answered(fork.map(|attached| attached.session_id.0.as_ref()));
                    }
                }
                let attaching = claimed
                    .as_ref()
                    .and_then(|id| self.attaching.remove(id))
                    .unwrap_or_default();
                match outcome {
                    // A fork carries no history on v2. The child's history,
                    // including what it inherited, arrives through a replaying
                    // `session/resume`, which this client sends next and which
                    // attaches the child when it is answered.
                    Ok(attached) if attached.forked => {
                        self.resume_fork(
                            attached.session_id,
                            attached.available_commands,
                            (authority, lease),
                            reply,
                            connection,
                            in_flight,
                        );
                    }
                    Ok(attached) => {
                        if let Some(lease) = lease {
                            self.checkout_leases
                                .insert(attached.session_id.clone(), lease);
                        }
                        let snapshot = self.record(attached, authority, attaching);
                        let _ = reply.send(Ok(snapshot));
                    }
                    Err(mut error) => {
                        if let Some(id) = claimed {
                            self.initial_commands.remove(&id);
                            // History was replayed and the marker that ends it
                            // never came: what a host now shows is a prefix.
                            if attaching.replaying && !attaching.replay_complete {
                                error.replay_truncated = true;
                                self.journal.append(
                                    Some(id),
                                    None,
                                    AcpClientEvent::ReplayTruncated {
                                        message: error.message.clone(),
                                    },
                                );
                            }
                        }
                        let _ = reply.send(Err(error));
                    }
                }
                // No unidentified reply can claim the remaining offers now.
                if self.unidentified_attaches == 0 {
                    self.initial_commands
                        .retain(|id, _| self.attaching.contains_key(id));
                    self.initial_config.clear();
                    self.initial_notices.clear();
                }
            }
            Pending::Detach {
                session_id,
                outcome,
                reply,
            } => {
                // A refused detach keeps the attachment on purpose: the agent
                // still has the session, and forgetting it here would leave a
                // live session nothing in this client can reach.
                if outcome.is_ok() && self.attachments.remove(&session_id).is_some() {
                    self.checkout_leases.remove(&session_id);
                    self.attach_order.remove(&session_id);
                    self.turn_progress.remove(&session_id);
                    self.accepted_prompts.remove(&session_id);
                    self.trackers.remove(&session_id);
                    self.fork_boundaries.remove(&session_id);
                    self.publish();
                    self.journal.append(
                        Some(session_id),
                        None,
                        AcpClientEvent::AttachmentState {
                            state: AcpAttachmentState::Detached,
                        },
                    );
                }
                let _ = reply.send(outcome);
            }
            Pending::List { outcome, reply } => drop(reply.send(outcome)),
            Pending::Turn {
                session_id,
                turn_id,
                starter,
                idempotency_key,
                suggested_reply,
                outcome,
            } => self.settle_prompt(
                &session_id,
                turn_id,
                starter,
                idempotency_key,
                suggested_reply,
                outcome,
            ),
            Pending::Config {
                session_id,
                outcome,
                reply,
            } => {
                // The response carries the full set, so the attachment takes
                // all of it rather than patching the one option that was set.
                // The agent is the authority on what setting one did to the
                // others, and a client that merged would be guessing.
                let outcome = outcome.map(|response| response.config_options);
                if let (Ok(options), Some(attachment)) =
                    (&outcome, self.attachments.get_mut(&session_id))
                {
                    attachment.config_options = options.clone();
                    self.publish();
                }
                let _ = reply.send(outcome);
            }
            Pending::Hold {
                session_id,
                outcome,
                reply,
            } => {
                self.settle_hold(&session_id, outcome, reply);
            }
            // Nothing on this attachment changes. The successor is a different
            // session that this connection is not attached to, and attaching to
            // it is a separate decision a caller makes.
            Pending::RetryProvider { outcome, reply } => drop(reply.send(outcome)),
            Pending::Compact { outcome, reply } => {
                drop(reply.send(outcome.map(AcpCompactReceipt::Extension)));
            }
            // The call's final status arrives as a `tool_call_update`.
            Pending::ToolCallCancel { outcome, reply } => drop(reply.send(outcome)),
            Pending::Withdrawn { request_id } => self.withdraw(request_id),
        }
    }

    /// Record what the agent said about a session, in the order it said it.
    ///
    /// An update for a session this connection is not attached to is dropped
    /// rather than attached to whichever session happens to be there: it
    /// belongs to a session that was closed or was never ours, and guessing an
    /// owner would put one turn's output into another turn's transcript.
    fn project(&mut self, notification: acp::UpdateSessionNotification) {
        let Some(attachment) = self.attachments.get_mut(&notification.session_id) else {
            if self.unidentified_attaches > 0
                && (self.initial_notices.contains_key(&notification.session_id)
                    || self.initial_notices.len() < self.unidentified_attaches)
                && matches!(
                    &notification.update,
                    acp::SessionUpdate::Notice(_) | acp::SessionUpdate::ToolCallUpdate(_)
                )
                && serde_json::to_vec(&notification.update).is_ok_and(|bytes| bytes.len() <= 16_384)
            {
                let notices = self
                    .initial_notices
                    .entry(notification.session_id.clone())
                    .or_default();
                if notices.len() < 16 {
                    notices.push(notification.update.clone());
                }
            }
            // Metadata only: this does not admit an unknown session's output.
            // The successful reply must still name this exact id before use.
            if let acp::SessionUpdate::AvailableCommandsUpdate(offer) = &notification.update {
                let claimed = self.attaching.contains_key(&notification.session_id);
                let has_room =
                    self.initial_commands.len() < self.attaching.len() + self.unidentified_attaches;
                if claimed
                    || self.initial_commands.contains_key(&notification.session_id)
                    || (self.unidentified_attaches > 0 && has_room)
                {
                    self.initial_commands.insert(
                        notification.session_id.clone(),
                        offer.available_commands.clone(),
                    );
                }
            }
            // Claimed loads journal their early updates below; only an id no
            // reply has named yet is held, at most one per unidentified attach.
            if let acp::SessionUpdate::ConfigOptionUpdate(update) = &notification.update
                && !self.attaching.contains_key(&notification.session_id)
                && (self.initial_config.contains_key(&notification.session_id)
                    || self.initial_config.len() < self.unidentified_attaches)
            {
                self.initial_config
                    .insert(notification.session_id.clone(), update.clone());
            }
            // Ego sends replay chunks before answering session/load. This id is
            // known from the request even though its attachment is not yet
            // recorded; other unknown session ids must still be ignored.
            if let Some(attaching) = self.attaching.get_mut(&notification.session_id) {
                match &notification.update {
                    acp::SessionUpdate::UsageUpdate(context) => {
                        attaching.usage = Some(AcpUsageSnapshot {
                            context: Some(context.clone()),
                            end_turn: None,
                        });
                    }
                    acp::SessionUpdate::ReplayComplete(_) => attaching.replay_complete = true,
                    acp::SessionUpdate::StateUpdate(state) => attaching.state = Some(state.clone()),
                    // A prompt after a reply closes the turn that reply ended.
                    acp::SessionUpdate::UserMessage(_) => {
                        if let Some(reply) = attaching.replayed_reply.take() {
                            attaching.closed_reply = Some(reply);
                        }
                    }
                    acp::SessionUpdate::AgentMessage(message) => {
                        attaching.replayed_reply = Some(message.message_id.to_string());
                    }
                    _ => {}
                }
                // A durable child in ego's load snapshot must survive until
                // the attachment exists; record() keeps this tracker.
                self.trackers
                    .entry(notification.session_id.clone())
                    .or_default()
                    .observe(&notification.update, false);
                self.journal.append(
                    Some(notification.session_id),
                    None,
                    AcpClientEvent::SessionUpdate {
                        update: Box::new(notification.update),
                    },
                );
            }
            return;
        };
        let turn_id = attachment.active_turn.as_ref().map(|turn| turn.turn_id);
        let turn_running = attachment
            .active_turn
            .as_ref()
            .is_some_and(|turn| turn.state != AcpTurnState::Settled);
        let agent_message_id = match &notification.update {
            acp::SessionUpdate::AgentMessageChunk(chunk) => Some(chunk.message_id.to_string()),
            acp::SessionUpdate::AgentMessage(message) => Some(message.message_id.to_string()),
            _ => None,
        };
        if turn_running
            && let Some(message_id) = agent_message_id
            && uuid::Uuid::parse_str(&message_id).is_ok()
        {
            self.fork_boundaries
                .entry(notification.session_id.clone())
                .or_default()
                .pending_message = Some(message_id);
        }
        let changed = match &notification.update {
            acp::SessionUpdate::UsageUpdate(usage) => {
                attachment.usage = Some(AcpUsageSnapshot {
                    context: Some(usage.clone()),
                    end_turn: attachment
                        .usage
                        .as_ref()
                        .and_then(|held| held.end_turn.clone()),
                });
                true
            }
            acp::SessionUpdate::AvailableCommandsUpdate(offer) => {
                attachment.available_commands = offer.available_commands.clone();
                true
            }
            acp::SessionUpdate::ConfigOptionUpdate(options) => {
                attachment.config_options = options.config_options.clone();
                attachment.config_failure = ego_ext::failed_configuration(options);
                attachment.config_pending = false;
                true
            }
            _ => false,
        };
        let tracked = self
            .trackers
            .entry(notification.session_id.clone())
            .or_default()
            .observe(&notification.update, turn_running);
        if changed || tracked {
            self.publish();
        }
        let session_id = notification.session_id.clone();
        let state = match &notification.update {
            acp::SessionUpdate::StateUpdate(state) => Some(state.clone()),
            _ => None,
        };
        // The update is journaled before the settlement it causes, so the
        // record reads in wire order: the last words, then the turn ending.
        self.journal.append(
            Some(notification.session_id),
            turn_id,
            AcpClientEvent::SessionUpdate {
                update: Box::new(notification.update),
            },
        );
        if let Some(state) = state {
            self.observe_state(&session_id, &state);
        }
    }

    fn start_new_session(
        &self,
        authority: &AcpSessionAuthority,
        profiles: Option<serde_json::Value>,
        connection: &ConnectionTo<Agent>,
    ) -> Result<Sent<Attached>, AcpClientError> {
        self.require_authority(authority)?;
        let mut request = acp::NewSessionRequest::new(authority.cwd.clone());
        request.system_prompt.clone_from(&self.system_prompt);
        request.additional_directories = absolute_paths(&authority.additional_directories);
        request.mcp_servers.clone_from(&authority.mcp_servers);
        if let Some(profiles) = profiles.as_ref().and_then(serde_json::Value::as_object) {
            request.meta = Some(
                profiles
                    .iter()
                    .map(|(name, value)| (ego_ext::meta_key(name), value.clone()))
                    .collect(),
            );
        }
        let sent = self.send(request, connection, None);
        Ok(Box::pin(async move {
            let response = sent.await?;
            let mut profile_warnings = Vec::new();
            if let Some(profiles) = profiles {
                let meta = response.meta.as_ref();
                let field = |name| ego_ext::meta_value(meta, name);
                let refusal = || {
                    AcpClientError::invalid_input(
                        "ego did not acknowledge the repository profile ceiling; update ego before opening this session",
                    )
                };
                if field("profile") != profiles.get("profile")
                    || field("ceilingProfile") != profiles.get("ceilingProfile")
                    || !field("effective").is_some_and(serde_json::Value::is_object)
                {
                    return Err(refusal());
                }
                profile_warnings =
                    serde_json::from_value(field("warnings").cloned().ok_or_else(refusal)?)
                        .map_err(|_| refusal())?;
            }
            Ok(Attached {
                config_pending: response.config_options.is_empty()
                    && ego_ext::config_pending(response.meta.as_ref()),
                session_id: response.session_id,
                config_options: Some(response.config_options),
                available_commands: response.available_commands,
                profile_warnings,
                forked: false,
            })
        }))
    }

    /// Write the request that attaches to a session ego already owns.
    ///
    /// The three kinds differ in the method and in whether the answer names a
    /// new id; the gate, the request body and the resulting attachment are
    /// shared, so they are written once. Fork is the one that comes back with
    /// an id the caller did not name, because a fork is a second session.
    fn start_attach(
        &mut self,
        kind: AcpAttachKind,
        session_id: acp::SessionId,
        authority: &AcpSessionAuthority,
        at_message_id: Option<String>,
        connection: &ConnectionTo<Agent>,
    ) -> Result<(Option<acp::SessionId>, Sent<Attached>), AcpClientError> {
        tracing::info!(
            source = "acp",
            connection_id = %self.connection_id,
            method = kind.method(),
            session_id = %session_id,
            "ACP attach"
        );
        let operation = kind.operation();
        self.require(operation)?;
        self.require_authority(authority)?;
        let source_running = self.attachments.get(&session_id).is_some_and(|attachment| {
            attachment
                .active_turn
                .as_ref()
                .is_some_and(|turn| turn.state != AcpTurnState::Settled)
        });
        let at_message_id = if matches!(kind, AcpAttachKind::Fork)
            && source_running
            && at_message_id.is_none()
        {
            // Never ask ego for a tip fork while its source writer is active:
            // fork after the last turn this client saw complete, live or in
            // the replay of a load, or at a cutoff ego validates.
            Some(self.fork_boundaries.get(&session_id)
                .and_then(|boundary| boundary.completed_message.clone())
                .ok_or_else(|| AcpClientError::invalid_input(
                    "No verified completed turn is available to fork while this turn runs. Wait for completion.",
                ))?)
        } else {
            at_message_id
        };
        if at_message_id.is_some() && !self.capabilities.fork_at_message {
            return Err(AcpClientError::invalid_input(
                "agent does not support fork at a message",
            ));
        }
        // Load and resume name the session they attach to; a fork names the one
        // it forks *from* and comes back with an id of its own, so only these
        // two can land on an attachment this connection already holds. Landing
        // on one would overwrite the running turn, the usage and the open
        // interaction ids with the empty state of a fresh attachment — while
        // the seats themselves survive, so the two would then disagree. One
        // still unanswered counts too: each load makes ego admit every MCP
        // server again, and a host that asked twice would pay for both.
        let claimed = if matches!(kind, AcpAttachKind::Fork) {
            None
        } else {
            if self.attachments.contains_key(&session_id)
                || self.attaching.contains_key(&session_id)
            {
                return Err(AcpClientError::already_attached(
                    self.connection_id,
                    session_id,
                ));
            }
            self.attaching.insert(
                session_id.clone(),
                Attaching {
                    replaying: matches!(kind, AcpAttachKind::Load),
                    ..Attaching::default()
                },
            );
            Some(session_id.clone())
        };
        let operation = Some(operation);
        let cwd = authority.cwd.clone();
        let roots = absolute_paths(&authority.additional_directories);
        let servers = authority.mcp_servers.clone();

        let sent: Sent<Attached> = match kind {
            AcpAttachKind::Load => {
                // v2 has no `session/load`: reopening a tab is a resume that
                // asks the agent to replay the transcript from the start.
                let mut request = acp::ResumeSessionRequest::new(session_id.clone(), cwd);
                request.replay_from = Some(acp::ReplayFrom::Start(acp::ReplayFromStart::new()));
                request.additional_directories = roots;
                request.mcp_servers = servers;
                request.system_prompt.clone_from(&self.system_prompt);
                let sent = self.send(request, connection, operation);
                Box::pin(async move {
                    sent.await
                        .map(|response| Attached::resumed(session_id, response))
                })
            }
            AcpAttachKind::Fork => {
                if let Some(forks) = &self.bot_forks {
                    forks.start(session_id.0.as_ref());
                }
                let mut request = acp::ForkSessionRequest::new(session_id, cwd);
                if let Some(message_id) = at_message_id {
                    request.meta = Some(serde_json::Map::from_iter([(
                        ego_ext::meta_key("atMessageId"),
                        serde_json::json!(message_id),
                    )]));
                }
                request.additional_directories = roots;
                request.mcp_servers = servers;
                request.system_prompt.clone_from(&self.system_prompt);
                let sent = self.send(request, connection, operation);
                Box::pin(async move {
                    sent.await.map(|response| Attached {
                        session_id: response.session_id,
                        config_options: Some(response.config_options),
                        available_commands: response.available_commands,
                        profile_warnings: Vec::new(),
                        forked: true,
                        config_pending: false,
                    })
                })
            }
            AcpAttachKind::Resume => {
                let mut request = acp::ResumeSessionRequest::new(session_id.clone(), cwd);
                request.additional_directories = roots;
                request.mcp_servers = servers;
                request.system_prompt.clone_from(&self.system_prompt);
                let sent = self.send(request, connection, operation);
                Box::pin(async move {
                    sent.await
                        .map(|response| Attached::resumed(session_id, response))
                })
            }
        };
        Ok((claimed, sent))
    }

    fn start_detach(
        &self,
        kind: AcpDetachKind,
        session_id: &acp::SessionId,
        connection: &ConnectionTo<Agent>,
    ) -> Result<Sent<()>, AcpClientError> {
        let operation = kind.operation();
        self.require(operation)?;
        let operation = Some(operation);
        Ok(match kind {
            AcpDetachKind::Close => {
                let request = acp::CloseSessionRequest::new(session_id.clone());
                let sent = self.send(request, connection, operation);
                Box::pin(async move { sent.await.map(drop) })
            }
            AcpDetachKind::Delete => {
                let request = acp::DeleteSessionRequest::new(session_id.clone());
                let sent = self.send(request, connection, operation);
                Box::pin(async move { sent.await.map(drop) })
            }
        })
    }

    /// Send a prompt now, opening a turn or joining the running one.
    ///
    /// v2 inserts a prompt sent during work at the running turn's next safe
    /// boundary, so this client neither refuses nor holds it back. A retry of an
    /// accepted submission starts no work, so it opens no turn that only the
    /// agent's idle could end. Returns the turn the prompt belongs to and
    /// whether it opened that turn.
    fn start_prompt(
        &mut self,
        session_id: &acp::SessionId,
        prompt: Vec<acp::ContentBlock>,
        meta: Option<acp::Meta>,
        idempotency_key: Option<String>,
        connection: &ConnectionTo<Agent>,
    ) -> Result<(AcpTurnId, bool, Sent<acp::PromptResponse>), AcpClientError> {
        self.attachment(session_id)?;
        for block in &prompt {
            if let Some(operation) = content_operation(block) {
                self.require(operation)?;
            }
        }
        let text = prompt_display(&prompt, usize::MAX);
        let joined = self
            .turn_of(session_id)
            .filter(|_| self.turn_running(session_id))
            .or_else(|| self.accepted_turn(session_id, idempotency_key.as_ref()?));
        let request = prompt_request(session_id, idempotency_key, prompt, meta)?;
        let sent = self.send(request, connection, None);
        if let Some(attachment) = self.attachments.get_mut(session_id) {
            attachment.open_prompts.unanswered += 1;
        }

        if let Some(turn_id) = joined {
            self.publish();
            self.journal.append(
                Some(session_id.clone()),
                Some(turn_id),
                AcpClientEvent::PromptSent { text },
            );
            return Ok((turn_id, false, sent));
        }
        let turn_id = AcpTurnId::new();
        self.begin_turn(session_id, turn_id, Some(text));
        Ok((turn_id, true, sent))
    }

    /// The turn of the accepted submission that `key` names.
    fn accepted_turn(&self, session_id: &acp::SessionId, key: &str) -> Option<AcpTurnId> {
        self.accepted_prompts
            .get(session_id)?
            .values()
            .find(|(accepted, _)| accepted.as_deref() == Some(key))
            .map(|(_, turn_id)| *turn_id)
    }

    /// Whether the session has a turn that has not settled.
    fn turn_running(&self, session_id: &acp::SessionId) -> bool {
        self.attachments
            .get(session_id)
            .and_then(|attachment| attachment.active_turn.as_ref())
            .is_some_and(|turn| turn.state != AcpTurnState::Settled)
    }

    /// Open a turn on the attachment and announce it.
    ///
    /// `text` is the prompt that opened it; a turn the agent reports on its
    /// own (work started elsewhere, or a resumed session that was running)
    /// has none.
    fn begin_turn(
        &mut self,
        session_id: &acp::SessionId,
        turn_id: AcpTurnId,
        text: Option<String>,
    ) {
        let Some(attachment) = self.attachments.get_mut(session_id) else {
            return;
        };
        self.fork_boundaries
            .entry(session_id.clone())
            .or_default()
            .pending_message = None;
        if !matches!(
            attachment.state,
            AcpAttachmentState::PausePending | AcpAttachmentState::Cancelling
        ) {
            attachment.state = AcpAttachmentState::Prompting;
        }
        attachment.open_prompts.turn_due = false;
        attachment.active_turn = Some(AcpTurnSnapshot {
            turn_id,
            state: AcpTurnState::Running,
            stop_reason: None,
            usage: None,
        });
        self.turn_progress
            .insert(session_id.clone(), TurnProgress::default());
        self.trackers
            .entry(session_id.clone())
            .or_default()
            .turn_started();
        self.publish();
        if let Some(text) = text {
            self.journal.append(
                Some(session_id.clone()),
                Some(turn_id),
                AcpClientEvent::PromptSent { text },
            );
        }
        self.journal.append(
            Some(session_id.clone()),
            Some(turn_id),
            AcpClientEvent::TurnStarted,
        );
    }

    /// Take in the agent's account of what the session is doing, and say
    /// whether it settled the current turn.
    ///
    /// `idle` is the only end of a turn on v2, but only an `idle` this turn
    /// has earned: one that follows the agent's own `running`, or the
    /// insertion of the prompt that opened the turn. An earlier `idle` is a
    /// snapshot from before the prompt and is held until the insertion
    /// proves it (see [`Self::settle_prompt`]). Anything that is not `idle`
    /// — `running`, `requires_action`, `unknown` and a state this client does
    /// not know — is foreground work, so a session with no turn gets one:
    /// work the agent started for another client, or a resumed session that
    /// was running.
    fn observe_state(&mut self, session_id: &acp::SessionId, state: &acp::StateUpdate) -> bool {
        let acp::StateUpdate::Idle(idle) = state else {
            if !self.turn_running(session_id) {
                self.begin_turn(session_id, AcpTurnId::new(), None);
            }
            let progress = self.turn_progress.entry(session_id.clone()).or_default();
            progress.observed_running = true;
            // Work reported after an early `idle` proves that the `idle` did
            // not end this turn.
            progress.deferred_idle = None;
            return false;
        };
        let Some(turn_id) = self
            .turn_of(session_id)
            .filter(|_| self.turn_running(session_id))
        else {
            // A repeated or resume snapshot: it may repeat the last stop
            // reason, and it is not a new completion.
            return false;
        };
        let progress = self.turn_progress.entry(session_id.clone()).or_default();
        if !(progress.observed_running || progress.inserted) {
            progress.deferred_idle = Some(idle.clone());
            return false;
        }
        self.settle_idle(session_id, turn_id, idle)
    }

    /// Settle the current turn on an `idle` that ended it.
    fn settle_idle(
        &mut self,
        session_id: &acp::SessionId,
        turn_id: AcpTurnId,
        idle: &acp::IdleStateUpdate,
    ) -> bool {
        let end = match idle.stop_reason.clone().unwrap_or(acp::StopReason::EndTurn) {
            // An `error` stop reason is a turn that failed: it reaches hosts as
            // `TurnFailed` with the agent's code and data, the one path they
            // already read errors from. Never from the message text.
            acp::StopReason::Error(failure) => Err(stop_error(self.connection_id, &failure)),
            stop_reason => Ok(TurnEnd {
                stop_reason,
                usage: idle.usage.as_deref().cloned(),
            }),
        };
        self.settle_turn(session_id, turn_id, end, None)
    }

    /// Take in a prompt's answer.
    ///
    /// An insertion binds the prompt to the agent's `messageId` and, for the
    /// prompt that opened the turn, proves an `idle` the agent already sent.
    /// A refusal means nothing was inserted: the turn it opened never ran and
    /// ends here, while a prompt that joined a running turn leaves that turn
    /// alone and is reported as refused.
    fn settle_prompt(
        &mut self,
        session_id: &acp::SessionId,
        turn_id: AcpTurnId,
        starter: bool,
        idempotency_key: Option<String>,
        suggested_reply: Option<AcpSuggestedReplyReceipt>,
        outcome: Result<acp::PromptResponse, AcpClientError>,
    ) {
        let running = self.turn_running(session_id);
        let current = running && self.turn_of(session_id) == Some(turn_id);
        // The answer to a retry inserts nothing, so no turn follows it.
        let inserted = outcome.as_ref().is_ok_and(|response| {
            let accepted = self.accepted_prompts.entry(session_id.clone()).or_default();
            let message_id = response.message_id.to_string();
            let new = !accepted.contains_key(&message_id);
            if new {
                accepted.insert(message_id, (idempotency_key.clone(), turn_id));
            }
            new
        });
        if let Some(attachment) = self.attachments.get_mut(session_id) {
            let open = &mut attachment.open_prompts;
            open.unanswered = open.unanswered.saturating_sub(1);
            open.turn_due |= inserted && !starter && !running;
        }
        self.publish();
        match outcome {
            Ok(response) => {
                self.journal.append(
                    Some(session_id.clone()),
                    Some(turn_id),
                    AcpClientEvent::PromptAccepted {
                        message_id: response.message_id.to_string(),
                        idempotency_key,
                        suggested_reply,
                        during_turn: current && !starter,
                    },
                );
                if !(current && starter) {
                    return;
                }
                let progress = self.turn_progress.entry(session_id.clone()).or_default();
                progress.inserted = true;
                // Only an `idle` that says why work stopped ended this
                // prompt's work; one without a stop reason is a snapshot from
                // before it, and the agent's own `running` and `idle` for the
                // prompt are still to come.
                if let Some(idle) = progress.deferred_idle.take()
                    && idle.stop_reason.is_some()
                {
                    self.settle_idle(session_id, turn_id, &idle);
                }
            }
            Err(error) => {
                let observed = self
                    .turn_progress
                    .get(session_id)
                    .is_some_and(|progress| progress.observed_running || progress.inserted);
                if current && starter && !observed {
                    // A prompt refused before insertion never starts work, so
                    // no idle follows it: the error is the end of this turn.
                    self.settle_turn(session_id, turn_id, Err(error), idempotency_key);
                } else {
                    self.journal.append(
                        Some(session_id.clone()),
                        Some(turn_id),
                        AcpClientEvent::PromptRefused {
                            idempotency_key,
                            message: error.message,
                            code: error.agent_code,
                            data: error.agent_data.map(|data| *data),
                        },
                    );
                }
            }
        }
    }

    /// Ask for the running turn to stop, exactly once.
    ///
    /// Cancelling does not settle the turn — only the agent's idle `state_update`
    /// does, and the expected one is `StopReason::Cancelled`. A client that settled here
    /// would drop the updates the agent is still entitled to send before it
    /// answers, and would be wrong on the race where the turn had already
    /// finished.
    fn cancel(
        &mut self,
        session_id: &acp::SessionId,
        expected_turn: Option<AcpTurnId>,
        require_running: bool,
        connection: &ConnectionTo<Agent>,
    ) -> Result<(), AcpClientError> {
        let attachment = self.attachment(session_id)?;
        let Some(turn) = attachment.active_turn.as_ref() else {
            return Err(AcpClientError::no_active_turn(
                self.connection_id,
                session_id.clone(),
            ));
        };
        if expected_turn.is_some_and(|expected| turn.turn_id != expected)
            || (require_running && turn.state != AcpTurnState::Running)
        {
            return Err(AcpClientError::no_active_turn(
                self.connection_id,
                session_id.clone(),
            ));
        }
        if turn.state != AcpTurnState::Running {
            return Ok(());
        }
        let turn_id = turn.turn_id;

        // Before the agent is told to stop, and not after: every seat this
        // session is waiting on is answered with the outcome that grants
        // nothing. A person is not going to answer a question belonging to a
        // turn that is being cancelled, and an unanswered request would keep
        // the agent waiting on the very turn it was asked to abandon.
        self.sweep(session_id);

        // A notification carries no answer, so the only way this fails is the
        // outgoing side of the connection being gone — the agent never saw it.
        // Calling that an agent error would tell a caller its cancel was
        // considered and refused, when nothing was there to consider it.
        connection
            .send_notification(acp::CancelSessionNotification::new(session_id.clone()))
            .map_err(|_| AcpClientError::transport_closed(self.connection_id))?;

        let attachment = self
            .attachments
            .get_mut(session_id)
            .expect("checked just above");
        attachment.state = AcpAttachmentState::Cancelling;
        if let Some(turn) = attachment.active_turn.as_mut() {
            turn.state = AcpTurnState::Cancelling;
        }
        self.publish();
        self.journal.append(
            Some(session_id.clone()),
            Some(turn_id),
            AcpClientEvent::AttachmentState {
                state: AcpAttachmentState::Cancelling,
            },
        );
        Ok(())
    }

    /// Send `tool_call/cancel` for one tool call of an attached session.
    ///
    /// A tool call advertises `capabilities.cancel` in its own update, which
    /// this connection forwards and does not keep. The caller therefore sends
    /// this only for a call that advertised it; the agent answers `-32602` for
    /// an unknown or already final call.
    fn start_tool_call_cancel(
        &self,
        session_id: &acp::SessionId,
        tool_call_id: String,
        connection: &ConnectionTo<Agent>,
    ) -> Result<Sent<acp::CancelToolCallResponse>, AcpClientError> {
        self.attachment(session_id)?;
        Ok(self.send(
            acp::CancelToolCallRequest::new(session_id.0.to_string(), tool_call_id),
            connection,
            None,
        ))
    }

    /// Return the agent's hold receipt unchanged, whichever method asked for it.
    /// Update the attachment only if the receipt does not predate a known hold
    /// boundary.
    fn settle_hold(
        &mut self,
        session_id: &acp::SessionId,
        outcome: Result<EgoHoldResponse, AcpClientError>,
        reply: Option<Reply<EgoHoldResponse>>,
    ) {
        let reply_is_late = reply.is_none();
        let answer = |outcome| {
            if let Some(reply) = reply {
                let _ = reply.send(outcome);
            }
        };
        let response = match &outcome {
            Ok(response) => response,
            Err(error) => {
                if reply_is_late {
                    self.journal.append(
                        Some(session_id.clone()),
                        None,
                        AcpClientEvent::TurnResumeFailed {
                            error: Box::new(error.clone()),
                        },
                    );
                }
                answer(outcome);
                return;
            }
        };
        let Some(attachment) = self.attachments.get_mut(session_id) else {
            answer(outcome);
            return;
        };

        let state = match response.state {
            // Updates and replies reach the actor separately. If the boundary
            // already landed, Pending is a receipt, not a new attachment state.
            AcpHoldState::Pending if attachment.state == AcpAttachmentState::Paused => {
                AcpAttachmentState::Paused
            }
            AcpHoldState::Pending => AcpAttachmentState::PausePending,
            AcpHoldState::Paused => AcpAttachmentState::Paused,
            // Not holding says nothing about whether a turn is running; the
            // turn's own state is what decides, so the attachment goes back to
            // whichever of the two it was actually in.
            AcpHoldState::Running => match attachment.active_turn.as_ref() {
                Some(turn) if turn.state != AcpTurnState::Settled => AcpAttachmentState::Prompting,
                _ => AcpAttachmentState::Idle,
            },
        };
        let changed = attachment.state != state;
        attachment.state = state;
        let turn_id = attachment.active_turn.as_ref().map(|turn| turn.turn_id);
        if changed {
            self.publish();
            self.journal.append(
                Some(session_id.clone()),
                turn_id,
                AcpClientEvent::AttachmentState { state },
            );
        }
        answer(outcome);
    }

    /// Close out a turn on the news that actually settles it: an idle
    /// `state_update`, or a prompt refused before anything was inserted.
    fn settle_turn(
        &mut self,
        session_id: &acp::SessionId,
        turn_id: AcpTurnId,
        outcome: Result<TurnEnd, AcpClientError>,
        idempotency_key: Option<String>,
    ) -> bool {
        let Some(attachment) = self.attachments.get_mut(session_id) else {
            return false;
        };
        // News for a turn that is no longer the active one belongs to a turn
        // that was already settled; applying it would rewrite the outcome of
        // whatever is running now.
        if attachment.active_turn.as_ref().map(|turn| turn.turn_id) != Some(turn_id) {
            return false;
        }
        if attachment
            .active_turn
            .as_ref()
            .is_some_and(|turn| turn.state == AcpTurnState::Settled)
        {
            return false;
        }

        self.fork_boundaries
            .entry(session_id.clone())
            .or_default()
            .settle(matches!(
                &outcome,
                Ok(end) if end.stop_reason == acp::StopReason::EndTurn
            ));
        attachment.state = AcpAttachmentState::Idle;
        let interrupted = matches!(&outcome, Ok(end)
            if end.stop_reason == acp::StopReason::Cancelled);
        let event = match outcome {
            Ok(end) => {
                // ego reports a hold boundary as this stop reason; the state
                // follows it, not the explanatory text.
                if matches!(&end.stop_reason, acp::StopReason::Other(other)
                    if other.stop_reason == ego_ext::EGO_PAUSED_STOP_REASON)
                {
                    attachment.state = AcpAttachmentState::Paused;
                }
                attachment.active_turn = Some(AcpTurnSnapshot {
                    turn_id,
                    state: AcpTurnState::Settled,
                    stop_reason: Some(end.stop_reason.clone()),
                    usage: end.usage.clone(),
                });
                // Create the snapshot rather than only updating one that exists:
                // the idle usage is independent of `usage_update`, so requiring
                // a held snapshot dropped every figure from an agent that
                // reports usage on the idle frame alone.
                if let Some(usage) = &end.usage {
                    match attachment.usage.as_mut() {
                        Some(held) => held.end_turn = Some(usage.clone()),
                        None => {
                            attachment.usage = Some(AcpUsageSnapshot {
                                context: None,
                                end_turn: Some(usage.clone()),
                            })
                        }
                    }
                }
                AcpClientEvent::TurnSettled {
                    stop_reason: end.stop_reason,
                    usage: end.usage,
                }
            }
            // A failed prompt has no stop reason, but the agent's diagnostic
            // must reach every subscriber before the composer returns to idle.
            Err(error) => {
                attachment.active_turn = None;
                // ego's dedicated pause code means the hold reached its
                // boundary. The message is explanatory, not a state signal.
                if error.agent_code == Some(ego_ext::EGO_SESSION_HELD) {
                    attachment.state = AcpAttachmentState::Paused;
                }
                AcpClientEvent::TurnFailed {
                    idempotency_key,
                    message: error.message,
                    state: attachment.state,
                    code: error.agent_code,
                    data: error.agent_data.map(|data| *data),
                }
            }
        };
        let settled_paused = attachment.state == AcpAttachmentState::Paused
            && matches!(&event, AcpClientEvent::TurnSettled { .. });
        self.turn_progress.remove(session_id);
        self.trackers
            .entry(session_id.clone())
            .or_default()
            .turn_ended(interrupted);
        self.publish();
        self.journal
            .append(Some(session_id.clone()), Some(turn_id), event);
        // Stream consumers treat TurnSettled as idle; TurnFailed already
        // carries its resulting state. Publish a successful hold after settlement.
        if settled_paused {
            self.journal.append(
                Some(session_id.clone()),
                Some(turn_id),
                AcpClientEvent::AttachmentState {
                    state: AcpAttachmentState::Paused,
                },
            );
        }
        true
    }

    /// Remember what this connection is now attached to.
    fn record(
        &mut self,
        attached: Attached,
        authority: AcpSessionAuthority,
        attaching: Attaching,
    ) -> AcpAttachmentSnapshot {
        // Setup updates may precede the reply; only this exact id may claim them.
        let early_config = self.initial_config.remove(&attached.session_id);
        let config_options = match &early_config {
            Some(update) => update.config_options.clone(),
            None => attached.config_options.unwrap_or_default(),
        };
        let attachment = AcpAttachmentSnapshot {
            available_commands: self
                .initial_commands
                .remove(&attached.session_id)
                .unwrap_or(attached.available_commands),
            session_id: attached.session_id,
            state: AcpAttachmentState::Idle,
            cwd: authority.cwd,
            additional_directories: authority.additional_directories,
            config_options,
            config_failure: early_config
                .as_ref()
                .and_then(ego_ext::failed_configuration),
            config_pending: early_config.is_none() && attached.config_pending,
            profile_warnings: attached.profile_warnings,
            usage: attaching.usage,
            active_turn: None,
            pending_permission_ids: Vec::new(),
            pending_elicitation_ids: Vec::new(),
            activity: AcpChatActivity::default(),
            open_prompts: Default::default(),
        };
        self.attachments
            .insert(attachment.session_id.clone(), attachment.clone());
        self.next_attach += 1;
        self.attach_order
            .insert(attachment.session_id.clone(), self.next_attach);
        self.publish();
        self.journal.append(
            Some(attachment.session_id.clone()),
            None,
            AcpClientEvent::AttachmentState {
                state: AcpAttachmentState::Idle,
            },
        );
        if let Some(update) = early_config {
            self.journal.append(
                Some(attachment.session_id.clone()),
                None,
                AcpClientEvent::SessionUpdate {
                    update: Box::new(acp::SessionUpdate::ConfigOptionUpdate(update)),
                },
            );
        }
        if let Some(notices) = self.initial_notices.remove(&attachment.session_id) {
            for update in notices {
                self.journal.append(
                    Some(attachment.session_id.clone()),
                    None,
                    AcpClientEvent::SessionUpdate {
                        update: Box::new(update),
                    },
                );
            }
        }
        // The replay proves which turns completed: every turn a later prompt
        // closed, and the last one too when the agent is idle now.
        let idle = matches!(attaching.state, None | Some(acp::StateUpdate::Idle(_)));
        let completed = if idle {
            attaching.replayed_reply.or(attaching.closed_reply)
        } else {
            attaching.closed_reply
        };
        if completed.is_some() {
            self.fork_boundaries
                .entry(attachment.session_id.clone())
                .or_default()
                .completed_message = completed;
        }
        // A session resumed while it was working has a turn this client did
        // not start; it ends on the agent's idle like any other.
        if let Some(state) = attaching
            .state
            .filter(|state| !matches!(state, acp::StateUpdate::Idle(_)))
        {
            self.observe_state(&attachment.session_id, &state);
            return self
                .attachments
                .get(&attachment.session_id)
                .cloned()
                .unwrap_or(attachment);
        }
        attachment
    }

    /// Replay a fork's history into its own session, then record it. `commands` are those of the
    /// fork answer; they stay when the answer to the resume names none.
    fn resume_fork(
        &mut self,
        child: acp::SessionId,
        commands: Vec<acp::AvailableCommand>,
        (authority, lease): (AcpSessionAuthority, Option<std::fs::File>),
        reply: Reply<AcpAttachmentSnapshot>,
        connection: &ConnectionTo<Agent>,
        in_flight: &InFlight,
    ) {
        if self.attachments.contains_key(&child) || self.attaching.contains_key(&child) {
            let _ = reply.send(Err(AcpClientError::already_attached(
                self.connection_id,
                child,
            )));
            return;
        }
        self.attaching.insert(
            child.clone(),
            Attaching {
                replaying: true,
                ..Attaching::default()
            },
        );
        let mut request = acp::ResumeSessionRequest::new(child.clone(), authority.cwd.clone());
        request.replay_from = Some(acp::ReplayFrom::Start(acp::ReplayFromStart::new()));
        request.additional_directories = absolute_paths(&authority.additional_directories);
        request.mcp_servers.clone_from(&authority.mcp_servers);
        let sent = self.send(request, connection, Some(AcpOperation::Fork));
        let session_id = child.clone();
        in_flight.push(Box::pin(async move {
            Pending::Attach {
                claimed: Some(child),
                outcome: sent.await.map(|response| {
                    let mut attached = Attached::resumed(session_id, response);
                    if attached.available_commands.is_empty() {
                        attached.available_commands = commands;
                    }
                    attached
                }),
                authority,
                lease,
                reply,
            }
        }));
    }

    fn attachment(
        &self,
        session_id: &acp::SessionId,
    ) -> Result<&AcpAttachmentSnapshot, AcpClientError> {
        self.attachments
            .get(session_id)
            .ok_or_else(|| AcpClientError::not_attached(self.connection_id, session_id.clone()))
    }

    /// Refuse an operation this connection's peer never advertised.
    fn require(&self, operation: AcpOperation) -> Result<(), AcpClientError> {
        let availability = self.capabilities.availability(operation);
        if availability.available {
            return Ok(());
        }
        Err(AcpClientError::capability_unavailable(
            self.connection_id,
            operation,
            availability.reason,
        ))
    }

    /// Refuse extra roots, and MCP servers on a transport, an agent never said
    /// it honours.
    ///
    /// The session request carrying them is baseline, which is the danger: an
    /// agent that does not know the field answers with a session anyway, and
    /// the caller is left believing it spans directories the agent will never
    /// touch. `mcp_servers` rides the same baseline requests and had no gate at
    /// all, so a caller could hand an agent with `mcpCapabilities.http == false`
    /// a set of HTTP tools, get a session back, and never be told the agent has
    /// none of them.
    ///
    /// Stdio is the one transport with nothing to check on the agent's side: v1
    /// publishes no `mcpCapabilities.stdio`, so it is baseline and the gate
    /// reads what this client carries instead. That is safe only because the
    /// list is replaced with our own entry before it reaches here — a stdio
    /// server is a command line the agent runs, so the property that matters is
    /// whose, not which transport.
    fn require_authority(&self, authority: &AcpSessionAuthority) -> Result<(), AcpClientError> {
        if !authority.additional_directories.is_empty() {
            self.require(AcpOperation::AdditionalDirectories)?;
        }
        for server in &authority.mcp_servers {
            let operation = mcp_server_operation(server).ok_or_else(|| {
                AcpClientError::invalid_input(
                    "MCP server uses a transport this build does not know, so no capability \
                     covers it",
                )
            })?;
            self.require(operation)?;
        }
        Ok(())
    }

    /// Write one request and hand back the future that resolves to its answer.
    ///
    /// Every request this client sends passes through here, and so does every
    /// answer, which is what makes this the one place a denial can be told
    /// apart from a refusal: nothing reaches the wire that the capability
    /// snapshot did not allow, so a `method_not_found` coming back is the agent
    /// disowning what it published rather than declining what it was asked.
    fn send<Request>(
        &self,
        request: Request,
        connection: &ConnectionTo<Agent>,
        operation: Option<AcpOperation>,
    ) -> Sent<Request::Response>
    where
        Request: agent_client_protocol::JsonRpcRequest,
        Request::Response: Send + 'static,
    {
        let sent = connection.send_request(request);
        let connection_id = self.connection_id;
        let contradicted = Arc::clone(&self.contradicted);
        Box::pin(async move {
            sent.block_task().await.map_err(|error| {
                if error.code == acp::ErrorCode::MethodNotFound {
                    // Flagged before the error is handed over, so the
                    // supervisor that reads it after this request settles
                    // cannot see the answer without also seeing why it is the
                    // last one this connection will give.
                    contradicted.store(true, Ordering::Release);
                    return AcpClientError::protocol_violation(
                        connection_id,
                        operation,
                        error.to_string(),
                    );
                }
                let mut client_error =
                    AcpClientError::agent_error(connection_id, operation, error.to_string());
                client_error.agent_code = Some(i32::from(error.code));
                client_error.agent_data = error.data.map(Box::new);
                client_error
            })
        })
    }
}

/// The two ways state changes: an answer we asked for, and news we did not.
/// Both arms are boxed, so what the supervisor's select moves on every event
/// is a pointer rather than the largest thing either arm can carry.
pub(super) enum Accepted {
    Settled(Box<Pending>),
    Inbound(Box<Inbound>),
}

// Receipt text comes from the offered schema, never directly from form input.
fn fixed_form_choice(
    mode: &acp::ElicitationMode,
    accepted: &acp::ElicitationAcceptAction,
) -> Option<String> {
    let acp::ElicitationMode::Form(form) = mode else {
        return None;
    };
    let properties = &form.requested_schema.properties;
    let content = accepted.content.as_ref()?;
    if properties.len() != 1 || content.len() != 1 {
        return None;
    }
    let (name, acp::ElicitationPropertySchema::String(field)) = properties.first()? else {
        return None;
    };
    let acp::ElicitationContentValue::String(value) = content.get(name)? else {
        return None;
    };
    if let Some(options) = &field.one_of {
        return options
            .iter()
            .find(|option| &option.value == value)
            .map(|option| option.title.clone());
    }
    field
        .enum_values
        .as_ref()?
        .iter()
        .find(|option| *option == value)
        .cloned()
}

fn prompt_display(prompt: &[acp::ContentBlock], limit: usize) -> String {
    let text = prompt
        .iter()
        .map(|block| match block {
            acp::ContentBlock::Text(text) => text.text.as_str(),
            acp::ContentBlock::Image(_) => "Image",
            _ => "Attachment",
        })
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = text.chars();
    let shown: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        format!("{shown}…")
    } else {
        shown
    }
}

/// The capability a content block needs before it may be sent.
///
/// Text and resource links are baseline. The rest are refused here rather than
/// on the wire, because an agent that cannot read an image has no way to say so
/// other than by answering as if the image were not there.
fn content_operation(block: &acp::ContentBlock) -> Option<AcpOperation> {
    match block {
        acp::ContentBlock::Image(_) => Some(AcpOperation::PromptImage),
        acp::ContentBlock::Audio(_) => Some(AcpOperation::PromptAudio),
        acp::ContentBlock::Resource(_) => Some(AcpOperation::PromptEmbeddedContext),
        _ => None,
    }
}

/// The capability an MCP server entry needs before it may be sent, or `None`
/// when this build has no operation for its transport.
///
/// `acp::McpServer` is `#[non_exhaustive]`, so the wildcard is forced rather than
/// chosen — an SDK upgrade can add a transport without touching this file. It
/// therefore answers `None` instead of guessing: an unknown transport has no
/// capability to check, and the caller refuses it. Inheriting permission from a
/// neighbouring arm would let a server through on an agent that never
/// advertised it, which is the whole failure this function exists to prevent.
fn mcp_server_operation(server: &acp::McpServer) -> Option<AcpOperation> {
    match server {
        acp::McpServer::Stdio(_) => Some(AcpOperation::McpStdio),
        acp::McpServer::Acp(_) => Some(AcpOperation::McpAcp),
        _ => None,
    }
}

/// Whether a select currently offers this value, grouped or not.
///
/// Grouping is presentation: which header a value renders under says nothing
/// about whether it can be chosen, so both shapes are searched the same way.
fn offers_value(select: &acp::SessionConfigSelect, value: &acp::SessionConfigValueId) -> bool {
    select_values(select).any(|offered| offered == value)
}

pub(super) fn select_values(
    select: &acp::SessionConfigSelect,
) -> impl Iterator<Item = &acp::SessionConfigValueId> {
    let (options, groups) = match &select.options {
        acp::SessionConfigSelectOptions::Ungrouped(options) => (options.as_slice(), &[][..]),
        acp::SessionConfigSelectOptions::Grouped(groups) => (&[][..], groups.as_slice()),
        // Unknown shapes do not advertise any values this client can check.
        _ => (&[][..], &[][..]),
    };
    options
        .iter()
        .chain(groups.iter().flat_map(|group| &group.options))
        .map(|option| &option.value)
}
