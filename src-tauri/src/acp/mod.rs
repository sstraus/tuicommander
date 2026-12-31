use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use agent_client_protocol::JsonRpcResponse;
use agent_client_protocol::schema::ProtocolVersion;
/// The ACP schema this client speaks. Every module imports it from here, so
/// moving the client to another protocol version is one line.
pub use agent_client_protocol::v2::schema;
use schema as acp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const EGO_PAUSE_METHOD: &str = "_it.straus.ego/pause";
const EGO_RESUME_METHOD: &str = "_it.straus.ego/resume";
const EGO_RETRY_METHOD: &str = "_it.straus.ego/retry";
const EGO_COMPACT_METHOD: &str = "_it.straus.ego/compact";

/// The extension metadata ego attaches to its advertised capabilities.
///
/// Each extension is one flat `_meta` key under ego's namespace
/// (`it.straus.ego/<name>`, see `ego_ext::meta_key`). It hangs off
/// `agentCapabilities`, not off the initialize response, because it *is* a
/// capability. Pause and resume arrive together under `hold` with one version
/// covering both method names — they are two halves of one extension, and
/// separate versions could disagree in a way no agent can actually be in.
const EGO_HOLD_EXTENSION: &str = "hold";
const EGO_COMPACT_EXTENSION: &str = "compact";
/// Opt-in for ego's durable notice cards during a v2 replay (plan acp-v2-client Step 7).
const EGO_CARD_REPLAY_EXTENSION: &str = "cardReplay";
/// Opt-in for the unstable `session/fork`: ego serves fork only to a client
/// that declares it (ego 1220).
const EGO_SESSION_FORK_EXTENSION: &str = "sessionFork";

mod activity;
mod bot_forks;
mod compat;
mod connection;
mod ego_ext;
mod events;
mod leftover;
mod manager;
mod mcp_bridge;
mod mcp_call;
mod mcp_over_acp;
pub(crate) mod oneshot;

pub use activity::{
    AcpActiveTool, AcpChatActivity, AcpChatActivityState, AcpChildActivity, AcpHumanWait,
    AcpHumanWaitKind,
};
pub use events::{AcpEventJournal, AcpEventStream};
pub use manager::StdioBridgeSource;
pub use manager::{AcpClientManager, AcpWakeTicket, INITIALIZE_TIMEOUT};
pub use mcp_bridge::{
    McpBridgeError, McpBridgeHost, McpGrant, McpNotify, McpReply, McpServerFrame,
};
pub use mcp_over_acp::TUICOMMANDER_MCP_SERVER_ID;

/// The prompts that the agent accepted in one session, by message id, with the
/// submission's key and its turn: the agent answers a retry with the same id.
pub(crate) type AcceptedPrompts = std::collections::HashMap<String, (Option<String>, AcpTurnId)>;

/// The three ways a connection attaches to a session ego already owns.
///
/// They are one operation with three names because the request is the same —
/// a durable id plus the authority the session is to run under — and only the
/// method and what comes back differ. Fork is the one that answers with an id
/// the caller did not name, because a fork is a second session.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AcpAttachKind {
    /// Attach and replay the history, so the host can render what happened.
    Load,
    /// Attach a copy that shares the original's history and diverges from it.
    Fork,
    /// Attach without replay, for a host that already has the history.
    Resume,
}

/// The two ways a connection lets a session go.
///
/// Both end the attachment; only one ends the session. Which of the two ego
/// was asked for is not a detail the client may blur, so they never collapse
/// into a single "forget it".
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AcpDetachKind {
    /// Stop serving the session here. It stays in `session/list`.
    Close,
    /// Remove the session from ego for good.
    Delete,
}

impl AcpAttachKind {
    /// The capability that has to be advertised before this is sent.
    #[must_use]
    pub fn operation(self) -> AcpOperation {
        match self {
            Self::Load => AcpOperation::Load,
            Self::Fork => AcpOperation::Fork,
            Self::Resume => AcpOperation::Resume,
        }
    }

    /// The wire method this is sent as, for the log that attributes an attach.
    #[must_use]
    pub fn method(self) -> &'static str {
        match self {
            // v2 has no `session/load`: a load is a resume that replays.
            Self::Load => "session/resume",
            Self::Fork => "session/fork",
            Self::Resume => "session/resume",
        }
    }
}

impl AcpDetachKind {
    /// The capability that has to be advertised before this is sent.
    #[must_use]
    pub fn operation(self) -> AcpOperation {
        match self {
            Self::Close => AcpOperation::Close,
            Self::Delete => AcpOperation::Delete,
        }
    }
}

/// What a session is allowed to reach, resupplied by the caller every time.
///
/// It is never restored from a stored snapshot: an authority that outlived the
/// window in which it was granted is a wider authority than anyone gave, and
/// reconnect is exactly when that would happen unnoticed.
///
/// **`mcp_servers` is not part of the request.** `connect` and `reconnect` take
/// the spawn guard because they launch a process; the session routes underneath
/// them do not, and they are reachable from a browser. A body that could name an
/// MCP server would therefore let whoever sends one point the agent at an
/// arbitrary HTTP endpoint, with arbitrary headers, and ego would egress to it —
/// a hole no guard on `connect` can cover, because by then the connection is
/// already legitimate. So the field is built server-side from configuration and
/// `deny_unknown_fields` refuses a body that tries to supply one, rather than
/// stripping it quietly: a caller that meant to widen the authority learns that
/// it did not.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcpSessionAuthority {
    pub cwd: PathBuf,
    pub additional_directories: Vec<PathBuf>,
    #[serde(skip_deserializing)]
    pub mcp_servers: Vec<acp::McpServer>,
}

/// The name TUICommander's own MCP server carries in every ego session.
///
/// It is a public contract, not an implementation detail: it appears in users'
/// ego rule files, so renaming it breaks policy somebody else wrote.
pub const TUICOMMANDER_MCP_SERVER_NAME: &str = "tuicommander";

/// The `tuicommander` server served on the ACP connection itself, for an agent
/// that advertises `capabilities.session.mcp.acp`: the priority channel
/// (Boss, 2026-11-29). No process, no listener and no credential; the agent
/// addresses it by `serverId` on every `mcp/message`. `name` is what the agent shows
/// and prefixes tools with (`ChatAgent::bot_mcp_server_name`).
#[must_use]
pub fn tuicommander_acp_mcp_server(name: &str) -> acp::McpServer {
    acp::McpServer::Acp(acp::McpServerAcp::new(name, TUICOMMANDER_MCP_SERVER_ID))
}

/// Where the stdio `tuicommander` server comes from: the installed
/// `tuic-bridge` and the TUICommander instance it must reach.
///
/// The default MCP transport for ego (Boss, 2026-11-29): the same bridge
/// Claude Code and a managed ego child use, so a session opens no network
/// surface of its own. The bridge finds this instance through the socket and
/// config directory, and names its caller with `TUIC_SESSION`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdioBridge {
    /// Absolute path of the installed bridge executable.
    pub command: PathBuf,
    /// The socket this instance bound, when it listens on one.
    pub socket: Option<PathBuf>,
    pub config_dir: PathBuf,
    /// The named instance, when this is not the default one.
    pub app_instance: Option<String>,
}

/// The stdio `tuicommander` server for the peer `peer_id`, under `name`. `bot_fork` marks a
/// fork of a bot's conversation, which gets no mail.
#[must_use]
pub fn tuicommander_stdio_mcp_server(
    bridge: &StdioBridge,
    peer_id: &str,
    name: &str,
    bot_fork: bool,
) -> acp::McpServer {
    let mut env = vec![acp::EnvVariable::new("TUIC_SESSION", peer_id)];
    if bot_fork {
        env.push(acp::EnvVariable::new("TUIC_BOT_FORK", "1"));
    }
    if let Some(socket) = &bridge.socket {
        env.push(acp::EnvVariable::new(
            "TUIC_SOCKET",
            socket.to_string_lossy().into_owned(),
        ));
    }
    if let Some(instance) = &bridge.app_instance {
        env.push(acp::EnvVariable::new("TUIC_APP_INSTANCE", instance.clone()));
    }
    env.push(acp::EnvVariable::new(
        "TUIC_CONFIG_DIR",
        bridge.config_dir.to_string_lossy().into_owned(),
    ));
    let mut server =
        acp::McpServerStdio::new(name, acp::AbsolutePath::from(bridge.command.clone()));
    server.env = env;
    acp::McpServer::Stdio(server)
}

/// The bridge header accepts only the canonical UUID form used for TUIC peers.
pub(crate) fn valid_peer_id(id: &str) -> bool {
    id.len() == 36 && uuid::Uuid::parse_str(id).is_ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgoAcpConfig {
    pub executable: PathBuf,
    pub profile: String,
    pub master_prompt: String,
    /// Host presentation guidance is for attended AI Chat, never unattended work.
    pub ai_chat: bool,
}

/// A stdio ACP agent. Arguments are literal argv, never a shell command.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcpAgentDefinition {
    pub executable: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// Only the reported state is retained, not account identities or credentials.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AcpAuthentication {
    Authenticated,
    NeedsLogin,
    #[default]
    Unknown,
}

/// The argument template is the only distinction in the shared process launcher.
pub(super) enum AcpLaunch<'a> {
    Ego(&'a EgoAcpConfig),
    Agent(&'a AcpAgentDefinition),
}

impl AcpLaunch<'_> {
    pub(super) fn executable(&self) -> &Path {
        match self {
            Self::Ego(config) => &config.executable,
            Self::Agent(agent) => &agent.executable,
        }
    }

    pub(super) fn spec(&self, root: &Path) -> Result<LaunchSpec, AcpClientError> {
        match self {
            Self::Ego(config) => launch_spec(config, root),
            Self::Agent(agent) => {
                if !agent.executable.is_absolute() || !root.is_absolute() {
                    return Err(AcpClientError::invalid_input(
                        "ACP executable and root must be absolute",
                    ));
                }
                if agent.args.iter().any(|arg| arg.contains('\0')) {
                    return Err(AcpClientError::invalid_input(
                        "ACP arguments must not contain NUL",
                    ));
                }
                Ok(LaunchSpec {
                    program: agent.executable.clone(),
                    args: agent.args.clone(),
                })
            }
        }
    }
}

pub(crate) const AI_CHAT_DEFAULT_INSTRUCTIONS: &str =
    include_str!("../../../src/data/ai-chat-instructions.txt");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// Resolve off the runtime thread and use the same path spelling for `-C`,
/// the child cwd and reconnect. An old verbatim workspace is a valid input.
pub(crate) async fn program_path(path: &Path) -> std::io::Result<PathBuf> {
    let resolved = tokio::fs::canonicalize(path).await?;
    Ok(tuic_ipc::paths::program_path(&resolved).to_owned())
}

pub fn launch_spec(config: &EgoAcpConfig, root: &Path) -> Result<LaunchSpec, AcpClientError> {
    if !config.executable.is_absolute() {
        return Err(AcpClientError::invalid_input(
            "ego executable must be an absolute path",
        ));
    }
    if !root.is_absolute() {
        return Err(AcpClientError::invalid_input(
            "ACP root must be an absolute path",
        ));
    }
    let root = root
        .to_str()
        .ok_or_else(|| AcpClientError::invalid_input("ACP root must be valid UTF-8"))?;

    let profile = &config.profile;
    if !profile.is_empty()
        && (profile.len() > 64
            || profile.starts_with('-')
            || profile
                .chars()
                .any(|character| character.is_whitespace() || character.is_ascii_control()))
    {
        return Err(AcpClientError::invalid_input("invalid ego profile name"));
    }

    let mut args = vec!["acp".to_string(), "-C".to_string(), root.to_string()];
    if !profile.is_empty() {
        args.extend(["--profile".to_string(), profile.clone()]);
    }

    validate_master_prompt(&config.master_prompt).map_err(AcpClientError::invalid_input)?;
    let mut instructions = if config.ai_chat {
        AI_CHAT_DEFAULT_INSTRUCTIONS.to_owned()
    } else {
        String::new()
    };
    if !config.master_prompt.is_empty() {
        if !instructions.is_empty() {
            instructions.push_str("\n\n");
        }
        // A fixed heading keeps a literal leading @ from becoming ego's @file input.
        instructions.push_str(&format!(
            "AI Chat master instructions:\n{}",
            config.master_prompt
        ));
    }
    if !instructions.is_empty() {
        args.extend(["--append-system".into(), instructions]);
    }

    Ok(LaunchSpec {
        program: config.executable.clone(),
        args,
    })
}

pub const MASTER_PROMPT_MAX_BYTES: usize = 8192;

pub(crate) fn validate_master_prompt(value: &str) -> Result<(), String> {
    if value.len() > MASTER_PROMPT_MAX_BYTES {
        return Err("AI Chat master prompt must be at most 8192 UTF-8 bytes".into());
    }
    if value.contains('\0') {
        return Err("AI Chat master prompt must not contain NUL characters".into());
    }
    Ok(())
}

pub fn build_initialize_request() -> acp::InitializeRequest {
    let client_capabilities = acp::ClientCapabilities::new()
        // Form elicitation is advertised because this client seats an
        // `elicitation/create` and lets a person answer it. Ego treats the
        // absence of this as "no one to ask" and settles its questions
        // `Unavailable` without ever sending one, so leaving it off would make
        // the seat unreachable rather than merely unused.
        .elicitation(
            acp::ElicitationCapabilities::new().form(acp::ElicitationFormCapabilities::new()),
        );
    // Subagent and compaction progress are standard v2 updates
    // (`subagent_update`, `compaction_update`), so they need no opt-in. The
    // two extensions left are ego's durable card replay and `session/fork`,
    // which ego serves only to a client that declares `sessionFork`.
    let mut client_capabilities = client_capabilities;
    client_capabilities.meta = Some(serde_json::Map::from_iter([
        (
            ego_ext::meta_key(EGO_CARD_REPLAY_EXTENSION),
            serde_json::json!({ "version": 1 }),
        ),
        (
            ego_ext::meta_key(EGO_SESSION_FORK_EXTENSION),
            serde_json::json!({}),
        ),
        (
            "it.straus.tuicommander/intervention".to_owned(),
            true.into(),
        ),
    ]));

    acp::InitializeRequest::new(
        ProtocolVersion::V2,
        acp::Implementation::new("tuicommander", env!("CARGO_PKG_VERSION")),
    )
    .capabilities(client_capabilities)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AcpOperation {
    Load,
    List,
    Resume,
    Fork,
    Delete,
    Close,
    AdditionalDirectories,
    PromptImage,
    PromptAudio,
    PromptEmbeddedContext,
    McpStdio,
    McpSse,
    McpAcp,
    ClientFormElicitation,
    ClientBooleanConfig,
    Pause,
    ResumeTurn,
    RetryProvider,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpUnavailableReason {
    NotAdvertised,
    WrongExtensionVersion,
    NotOfferedBySession,
    ExcludedByContract,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcpAvailability {
    pub operation: AcpOperation,
    pub available: bool,
    pub reason: Option<AcpUnavailableReason>,
}

/// Host-issued origin of an MCP channel, not a peer's mutable latest connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpMcpOrigin {
    pub peer_id: Option<String>,
    pub connection_id: AcpConnectionId,
    pub generation: u64,
    /// The channel serves the forks of a bot's conversation, which get no mail.
    pub bot_fork: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct AcpConnectionId(uuid::Uuid);

impl AcpConnectionId {
    #[must_use]
    pub fn new() -> Self {
        Self(uuid::Uuid::now_v7())
    }
}

impl Default for AcpConnectionId {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct AcpTurnId(uuid::Uuid);

impl AcpTurnId {
    #[must_use]
    pub fn new() -> Self {
        Self(uuid::Uuid::now_v7())
    }
}

impl Default for AcpTurnId {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct AcpHostRequestId(uuid::Uuid);

impl AcpHostRequestId {
    #[must_use]
    pub fn new() -> Self {
        Self(uuid::Uuid::now_v7())
    }
}

impl Default for AcpHostRequestId {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct AcpOperationId(uuid::Uuid);

impl AcpOperationId {
    #[must_use]
    pub fn new() -> Self {
        Self(uuid::Uuid::now_v7())
    }
}

impl Default for AcpOperationId {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpConnectRequest {
    pub root: PathBuf,
    /// Launch-only overrides. Never retained in connection snapshots or diagnostics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
}

impl std::fmt::Debug for AcpConnectRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpConnectRequest")
            .field("root", &self.root)
            .field("env", &self.env.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpReconnectRequest {
    pub connection_id: AcpConnectionId,
    pub root: PathBuf,
}

/// What a registered connection is, and only that.
///
/// There is no `starting` or `initializing` here, because launching the child
/// and negotiating v1 are phases of the `connect` *operation* rather than
/// states of a connection anyone can hold: the id is minted inside `connect`
/// and does not escape it until initialization has succeeded, so a connection
/// that is still coming up cannot be named, listed, subscribed to, or asked
/// about. An attempt that fails is answered with an `AcpClientError` and
/// registers nothing. Giving those phases a state would mean returning an id
/// before there is a connection behind it — a different, asynchronous connect
/// API, with its own cancellation, retention and ownership rules, and nothing
/// asks for one.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AcpConnectionState {
    Ready,
    Closing,
    Closed,
    Failed,
    Killed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AcpAttachmentState {
    Attaching,
    Idle,
    Prompting,
    Cancelling,
    PausePending,
    Paused,
    Closing,
    Closed,
    Detached,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AcpTurnState {
    Running,
    Cancelling,
    Settled,
}

/// What this attachment knows about token usage, from two independent signals.
///
/// Both are optional because the agent owes neither. `context` arrives on a
/// `session/update` and `end_turn` on the idle `state_update`, and an agent may
/// send one, the other, or both. Requiring `context` meant the snapshot could
/// only exist once a `UsageUpdate` had arrived, so an agent that reports usage
/// only on the idle frame had every figure dropped from the durable aggregate.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AcpUsageSnapshot {
    pub context: Option<acp::UsageUpdate>,
    pub end_turn: Option<acp::Usage>,
}

/// One frame on a subscriber's stream, whichever transport carries it.
///
/// A gap is a frame rather than a closed stream, and it is the last one: the
/// events it stands for cannot be reconstructed from anything this client
/// holds, so a subscriber that kept reading would render a turn with a hole in
/// the middle and no way to know. The recovery is a fresh subscription and an
/// ego `session/load`, which replays from the only place that actually knows.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", tag = "kind")]
#[non_exhaustive]
pub enum AcpStreamFrame {
    /// One journal entry, byte for byte as every other subscriber saw it.
    Event(Box<AcpEventEnvelope>),
    /// The subscriber fell behind and the missing events are gone.
    Gap(AcpClientError),
    /// The connection can produce nothing further.
    End,
}

/// One bounded read of a connection's journal, for a reader without a socket.
///
/// Pass `next` back as `after` to read on. `next > latest` means the reader has
/// everything the journal held when the page was taken.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AcpEventPage {
    pub events: Vec<AcpEventEnvelope>,
    pub next: u64,
    pub latest: u64,
}

/// One thing that happened on a connection, in the order it happened.
///
/// Every event carries the generation it belongs to. A late event from a
/// connection that has since been replaced is not a fresher view of the same
/// thing; it is news about a process that is already gone, and the generation
/// is what lets a reader say so rather than apply it to the wrong connection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AcpEventEnvelope {
    pub connection_id: AcpConnectionId,
    pub generation: u64,
    pub sequence: u64,
    pub session_id: Option<acp::SessionId>,
    pub turn_id: Option<AcpTurnId>,
    pub event: AcpClientEvent,
}

/// What happened, in the one shape a host reads it in.
///
/// `rename_all` renames the *variants*; `rename_all_fields` renames the fields
/// inside them, and both are needed. Without the second, `permissionSettled`
/// arrives carrying `request_id` while the envelope around it carries
/// `connectionId` — one frame, two casings, and the half a client silently
/// fails to read is the half that dismisses a question already answered.
///
/// The two state variants carry their payload under a named `state` field
/// rather than as a bare newtype for the same reason. Serde's internal tagging
/// has no key to put a plain string under, so it invents one from the value:
/// `ConnectionState(Failed)` went on the wire as `{"kind":"connectionState",
/// "failed":null}`, where the state is the *key* and every state is a
/// differently-shaped object. Nothing errored — it is a valid JSON object, and
/// it is unreadable.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
#[non_exhaustive]
pub enum AcpClientEvent {
    ConnectionState {
        state: AcpConnectionState,
    },
    AttachmentState {
        state: AcpAttachmentState,
    },
    TurnStarted,
    /// The accepted user input was sent to the agent; all views render it once.
    PromptSent {
        text: String,
    },
    /// Ego's own update, forwarded whole rather than reduced.
    ///
    /// The client has no business deciding which parts of what the agent said
    /// a host is allowed to render.
    ///
    /// Boxed because it dwarfs every other variant, and a journal retains a
    /// thousand of these per connection: unboxed, a bare `TurnStarted` would
    /// cost as much to keep as the update it followed.
    /// Ego's own update, carried under a field of its own rather than flattened.
    ///
    /// A newtype variant here would spread the update's fields beside this
    /// enum's `kind` tag, and `ToolCall` has a field called `kind` too: the
    /// object would then hold that key twice, serde_json would write both, and
    /// every reader keeps the last — so a `read` tool call would arrive
    /// announcing itself as an event kind no host knows. Nothing errors on
    /// either side. Pinned by
    /// `a_tool_call_kind_does_not_overwrite_the_event_kind`.
    SessionUpdate {
        update: Box<acp::SessionUpdate>,
    },
    /// The agent reported idle. An idle frame that names no stop reason is an
    /// `end_turn`. A stop reason of `error` is reported as `TurnFailed`.
    TurnSettled {
        #[serde(with = "stop_reason_name")]
        stop_reason: acp::StopReason,
        usage: Option<acp::Usage>,
    },
    /// The agent answered `session/prompt`: the turn's message was inserted.
    /// This does not end the turn; an idle `state_update` does.
    PromptAccepted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        idempotency_key: Option<String>,
        message_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        suggested_reply: Option<AcpSuggestedReplyReceipt>,
        /// The submission joined a turn that was still active at acknowledgement.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        during_turn: bool,
    },
    /// The agent refused a prompt that joined a running turn. Nothing was
    /// inserted and the turn goes on; a refused prompt that opened a turn is
    /// `TurnFailed` instead. `code` and `data` are the agent's error fields.
    /// A replaying resume failed after part of the history and before
    /// `replay_complete`: what a host shows of the session is a prefix.
    ReplayTruncated {
        message: String,
    },
    PromptRefused {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        idempotency_key: Option<String>,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
    },
    /// The prompt answered with an ACP error; preserve its diagnostic for every viewer.
    ///
    /// `code` and `data` are the agent's JSON-RPC error fields. A host decides
    /// what happened from them (`data.kind`), never from `message`.
    TurnFailed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        idempotency_key: Option<String>,
        message: String,
        state: AcpAttachmentState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
    },
    /// A resume asked for before the pause boundary was sent at the boundary and
    /// failed. Its caller was answered long before, so every view hears it here,
    /// as the error the request itself would have returned.
    TurnResumeFailed {
        error: Box<AcpClientError>,
    },
    /// The agent is waiting on a person, and this is what it asked.
    ///
    /// It travels on the stream rather than being handed to whoever called
    /// last, because the caller that started the turn is not necessarily the
    /// one at the keyboard, and may not be listening at all by now.
    PermissionRequested {
        request_id: AcpHostRequestId,
        request: Box<acp::RequestPermissionRequest>,
    },
    PermissionSettled {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        receipt: Option<AcpAnswerReceipt>,
        request_id: AcpHostRequestId,
        outcome: acp::RequestPermissionOutcome,
    },
    ElicitationRequested {
        request_id: AcpHostRequestId,
        request: Box<acp::CreateElicitationRequest>,
    },
    ElicitationSettled {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        receipt: Option<AcpAnswerReceipt>,
        request_id: AcpHostRequestId,
        action: acp::ElicitationAction,
    },
    /// What the session is doing changed: busy, waiting on a person, or idle.
    ///
    /// Carried whole, with its revision, so a host that also holds a snapshot
    /// keeps whichever of the two is newer.
    ActivityChanged {
        activity: AcpChatActivity,
    },
}

/// Why a host might want to come and look, and where.
///
/// Deliberately not the event itself. Every chunk of a turn is an event; only
/// these notices are worth waking a client that is not currently reading the
/// stream, and only they are cheap enough to put on a broadcast that every
/// other subscriber in the app shares.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AcpNoticeKind {
    /// The connection finished initializing and can be used.
    Ready,
    /// Something that was in flight has finished.
    ///
    /// A turn settling and a connection settling are both this: the host was
    /// waiting on one of them, and the two are told apart by whether the
    /// notice names a session, not by needing a fifth kind.
    Settled,
    /// The agent is waiting on a person.
    InteractionPending,
    /// A pending question was answered — possibly by somebody else's client.
    InteractionSettled,
    /// An ego card has arrived on the ordered session stream.
    Card,
}

/// A low-frequency wake signal about one connection.
///
/// It says where to look and nothing more: the ordered payload stays on the
/// per-connection stream, and the current picture stays in the snapshot and
/// the interactions list. A host that reacts to a notice by fetching one of
/// those two reads the same truth as a host that never missed a frame.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpNotice {
    pub connection_id: AcpConnectionId,
    pub generation: u64,
    pub session_id: Option<acp::SessionId>,
    pub request_id: Option<AcpHostRequestId>,
    /// The sequence of the event this notice was derived from, so a host can
    /// resume its stream from exactly here rather than from the beginning.
    pub sequence: u64,
    pub kind: AcpNoticeKind,
}

impl AcpNotice {
    /// The notice one stamped event deserves, if it deserves one at all.
    ///
    /// Derived at the journal rather than at each producer: every event on a
    /// connection is appended there exactly once, so a notice cannot be
    /// forgotten by a new call site, and it cannot be sent twice.
    #[must_use]
    pub fn from_envelope(envelope: &AcpEventEnvelope) -> Option<Self> {
        let (kind, request_id) = match &envelope.event {
            AcpClientEvent::ConnectionState {
                state: AcpConnectionState::Ready,
            } => (AcpNoticeKind::Ready, None),
            AcpClientEvent::ConnectionState {
                state:
                    AcpConnectionState::Closed | AcpConnectionState::Failed | AcpConnectionState::Killed,
            }
            | AcpClientEvent::AttachmentState {
                state:
                    AcpAttachmentState::Idle | AcpAttachmentState::Closed | AcpAttachmentState::Detached,
            }
            | AcpClientEvent::TurnSettled { .. }
            | AcpClientEvent::TurnFailed { .. } => (AcpNoticeKind::Settled, None),
            AcpClientEvent::PermissionRequested { request_id, .. }
            | AcpClientEvent::ElicitationRequested { request_id, .. } => {
                (AcpNoticeKind::InteractionPending, Some(*request_id))
            }
            AcpClientEvent::PermissionSettled { request_id, .. }
            | AcpClientEvent::ElicitationSettled { request_id, .. } => {
                (AcpNoticeKind::InteractionSettled, Some(*request_id))
            }
            AcpClientEvent::SessionUpdate { update } if is_ego_card(update) => {
                (AcpNoticeKind::Card, None)
            }
            _ => return None,
        };
        Some(Self {
            connection_id: envelope.connection_id,
            generation: envelope.generation,
            session_id: envelope.session_id.clone(),
            request_id,
            sequence: envelope.sequence,
            kind,
        })
    }
}

/// Whether an update is a notice card: the standard v2 `notice` update.
///
/// A replayed `_it.straus.ego/card` is a durable copy of an earlier notice
/// and never raises one again.
fn is_ego_card(update: &acp::SessionUpdate) -> bool {
    matches!(update, acp::SessionUpdate::Notice(_))
}

/// One request the agent is waiting on an answer to.
///
/// Carried in snapshots as well as on the stream, so a frontend that was not
/// running when the agent asked still finds the question when it comes back.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
#[non_exhaustive]
pub enum AcpPendingInteraction {
    Permission {
        request_id: AcpHostRequestId,
        session_id: acp::SessionId,
        request: Box<acp::RequestPermissionRequest>,
    },
    Elicitation {
        request_id: AcpHostRequestId,
        session_id: acp::SessionId,
        request: Box<acp::CreateElicitationRequest>,
    },
}

impl AcpPendingInteraction {
    #[must_use]
    pub fn request_id(&self) -> AcpHostRequestId {
        match self {
            Self::Permission { request_id, .. } | Self::Elicitation { request_id, .. } => {
                *request_id
            }
        }
    }

    #[must_use]
    pub fn session_id(&self) -> &acp::SessionId {
        match self {
            Self::Permission { session_id, .. } | Self::Elicitation { session_id, .. } => {
                session_id
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AcpAnswerSource {
    Desktop,
    Browser,
    Phone,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpAnswerReceipt {
    pub source: AcpAnswerSource,
    pub at: chrono::DateTime<chrono::Utc>,
    pub choice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intervention: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpSuggestedReply {
    pub offer_id: String,
    pub source: AcpAnswerSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpSuggestedReplyReceipt {
    pub offer_id: String,
    pub text: String,
    pub source: AcpAnswerSource,
    pub at: chrono::DateTime<chrono::Utc>,
}

/// The receipt for an interaction this client answered.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpInteractionSettlement {
    pub request_id: AcpHostRequestId,
}

/// What a `_it.straus.ego/pause` or `_it.straus.ego/resume` found or established.
///
/// The two are not distinguished, because ego does not distinguish them and
/// the shared vocabulary is the better contract: a session told `paused` may
/// assume nothing further runs under it, and a session told `pending` may not.
/// That is the distinction the hold boundary exists to make, and it is the
/// same distinction whichever of the two methods asked.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AcpHoldState {
    /// Nothing is holding this session.
    Running,
    /// A hold is recorded and the turn has not reached a boundary yet.
    Pending,
    /// The hold is durable: nothing more runs until it is released.
    Paused,
}

/// One `_it.straus.ego/pause` or `_it.straus.ego/resume`, named by the caller.
///
/// The request id is the caller's, generated once and reused only to retrieve
/// the same idempotent result. Ego rejects a nil UUID, so this client rejects
/// one before the write rather than letting a round trip say it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EgoHoldRequest {
    pub session_id: acp::SessionId,
    pub request_id: uuid::Uuid,
}

/// Ego's answer to a hold request, in ego's own field names.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, JsonRpcResponse)]
#[serde(rename_all = "camelCase")]
pub struct EgoHoldResponse {
    pub v: u32,
    pub session_id: acp::SessionId,
    pub request_id: uuid::Uuid,
    pub state: AcpHoldState,
}

/// A receipt for waking a provider wait, not for a new prompt.
#[derive(Debug, Clone, Serialize, Deserialize, JsonRpcResponse)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum EgoRetryResponse {
    Accepted { v: u32 },
    NotWaiting { v: u32 },
    Rejected { v: u32, reason: String },
}

/// One `_it.straus.ego/compact`, named by the caller.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EgoCompactRequest {
    pub session_id: acp::SessionId,
    pub request_id: uuid::Uuid,
}

/// Whether the successor a compaction produced is durably on record.
///
/// The uncertain case is the reason this is three values and not a boolean. A
/// target that may or may not have been published cannot be retried as a new
/// compaction — that would risk a second successor for one source — and it
/// cannot be treated as absent either.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum AcpTargetPublication {
    NotPublished { diagnostic: String },
    PublishedDurably { diagnostic: Option<String> },
    PublishedDurabilityUncertain { diagnostic: String },
}

impl AcpTargetPublication {
    /// Whether asking for this compaction again is safe.
    ///
    /// Only a target that was definitely not published may be retried. Both
    /// other answers mean a successor may exist, and asking again could make
    /// a second one.
    #[must_use]
    pub fn retry_safe(&self) -> bool {
        matches!(self, Self::NotPublished { .. })
    }
}

/// Ego's v2 answer to a compaction, in ego's own field names.
///
/// On v2 the session keeps its id: ego continues it in the compacted
/// successor itself and reports the change as a `compaction_update` in the
/// same session (recorded from ego 0.4.23, `recordings/compact.rec.jsonl`).
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, JsonRpcResponse)]
#[serde(rename_all = "camelCase")]
pub struct EgoCompactResponse {
    pub v: u32,
    pub session_id: acp::SessionId,
    pub compaction_id: String,
    pub source_seq: u64,
    pub publication: AcpTargetPublication,
}

/// How one compaction was asked for. The session keeps its id on both routes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "route", rename_all = "camelCase")]
pub enum AcpCompactReceipt {
    /// The agent answered the compaction extension: the compaction has ended.
    Extension(EgoCompactResponse),
    /// The agent runs its own `/compact` command as `turn_id`: the compaction has only
    /// started, and its `compaction_update` reports the result.
    #[serde(rename_all = "camelCase")]
    Command {
        session_id: acp::SessionId,
        turn_id: AcpTurnId,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpTurnSnapshot {
    pub turn_id: AcpTurnId,
    pub state: AcpTurnState,
    #[serde(default, with = "stop_reason_name_option")]
    pub stop_reason: Option<acp::StopReason>,
    pub usage: Option<acp::Usage>,
}

/// A stop reason travels to hosts as its plain name (`"end_turn"`), as it did
/// before v2 made the type an object tagged `stopReason`. The detail an `error`
/// stop reason carries reaches hosts as `TurnFailed`, never through this name.
mod stop_reason_name {
    use super::acp;
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _, ser::Error as _};

    pub fn name(reason: &acp::StopReason) -> Result<String, serde_json::Error> {
        let value = serde_json::to_value(reason)?;
        Ok(value
            .get("stopReason")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown")
            .to_owned())
    }

    pub fn serialize<S: Serializer>(reason: &acp::StopReason, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&name(reason).map_err(S::Error::custom)?)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<acp::StopReason, D::Error> {
        let name = String::deserialize(d)?;
        serde_json::from_value(serde_json::json!({ "stopReason": name })).map_err(D::Error::custom)
    }
}

mod stop_reason_name_option {
    use super::{acp, stop_reason_name};
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _, ser::Error as _};

    pub fn serialize<S: Serializer>(
        reason: &Option<acp::StopReason>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match reason {
            Some(reason) => {
                s.serialize_some(&stop_reason_name::name(reason).map_err(S::Error::custom)?)
            }
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<acp::StopReason>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|name| {
                serde_json::from_value(serde_json::json!({ "stopReason": name }))
                    .map_err(D::Error::custom)
            })
            .transpose()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AcpAttachmentSnapshot {
    pub session_id: acp::SessionId,
    pub state: AcpAttachmentState,
    pub cwd: PathBuf,
    pub additional_directories: Vec<PathBuf>,
    pub config_options: Vec<acp::SessionConfigOption>,
    /// Ego's reason when its latest config update reported a failed session
    /// setup. No offer follows it; a later config update replaces it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_failure: Option<String>,
    /// Ego answered the session without its config offer because it is still
    /// measuring the session (`_meta["it.straus.ego/configOptions"].state =
    /// "pending"); exactly one config update follows with the offer or the
    /// failure, and clears this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub config_pending: bool,
    #[serde(default)]
    pub available_commands: Vec<acp::AvailableCommand>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profile_warnings: Vec<String>,
    pub usage: Option<AcpUsageSnapshot>,
    pub active_turn: Option<AcpTurnSnapshot>,
    pub pending_permission_ids: Vec<AcpHostRequestId>,
    pub pending_elicitation_ids: Vec<AcpHostRequestId>,
    #[serde(default)]
    pub activity: AcpChatActivity,
    /// Host-side only: no client renders it.
    #[serde(skip)]
    pub open_prompts: AcpOpenPrompts,
}

/// Prompts that the running turn has not taken in. A prompt sent as the turn ends
/// outlives that turn, so an idle turn alone does not prove that no work is left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AcpOpenPrompts {
    pub(super) unanswered: usize,
    /// The agent took a prompt in after its turn ended, and will start a turn for it.
    pub(super) turn_due: bool,
}

impl AcpAttachmentSnapshot {
    /// No turn, prompt, tool, child or question is left that ending the process would lose.
    pub(crate) fn at_rest(&self) -> bool {
        self.state == AcpAttachmentState::Idle
            && self.activity.state == activity::AcpChatActivityState::Idle
            && self.open_prompts == AcpOpenPrompts::default()
    }

    /// `None` means the option has not been advertised. A present non-select
    /// option has no absolute select values.
    pub(crate) fn config_select_values(&self, id: &str) -> Option<impl Iterator<Item = &str>> {
        let option = self
            .config_options
            .iter()
            .find(|option| option.config_id.0.as_ref() == id)?;
        let select = match &option.kind {
            acp::SessionConfigKind::Select(select) => Some(select),
            _ => None,
        };
        Some(
            select
                .into_iter()
                .flat_map(connection::select_values)
                .map(|value| value.0.as_ref()),
        )
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AcpConnectionSnapshot {
    /// Content-addressed engagement version pinned when this process was launched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract_version: Option<String>,
    pub connection_id: AcpConnectionId,
    pub generation: u64,
    pub state: AcpConnectionState,
    pub agent_info: Option<acp::Implementation>,
    pub capabilities: Option<AcpCapabilitySnapshot>,
    pub attachments: Vec<AcpAttachmentSnapshot>,
    pub earliest_sequence: u64,
    pub latest_sequence: u64,
    pub settlement: Option<AcpConnectionSettlement>,
}

/// Why a connection ended, as this client can actually prove it.
///
/// `TransportError` is the umbrella for every non-EOF way the SDK's transport
/// can end, write-side failures included. Naming the writer separately would
/// claim an attribution nobody here can make: a child closing its pipes and a
/// child exiting produce a write failure, a stdout EOF and an SDK shutdown at
/// once, and which of them the supervisor notices first is a scheduling
/// accident. A reason a host cannot rely on is worse than a coarser one it can.
///
/// There is likewise no `initialization_failed`: a connection that never
/// initialized was never registered, so there is nothing to settle. That
/// failure is an `AcpClientErrorCode::InitializationFailed` from `connect`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AcpConnectionSettlementReason {
    Disconnected,
    Eof,
    TransportError,
    ProtocolViolation,
    Killed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpConnectionSettlement {
    pub connection_id: AcpConnectionId,
    pub generation: u64,
    pub reason: AcpConnectionSettlementReason,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AcpClientErrorCode {
    InvalidInput,
    InitializationFailed,
    NotFound,
    UnsupportedProtocol,
    /// The peer never advertised this operation, so nothing was sent.
    CapabilityUnavailable,
    /// The agent answered, and its answer was a refusal.
    AgentError,
    /// The agent denied a method it had advertised.
    ///
    /// Not a refusal but a contradiction of the snapshot every later decision
    /// on this connection is read from, so it settles the connection rather
    /// than being handed back as one operation's bad luck.
    ProtocolViolation,
    /// The connection has settled. A new one is the only way forward.
    TransportClosed,
    /// The events a subscriber asked for are no longer held.
    ///
    /// Said out loud rather than papered over: the missing chunks cannot be
    /// reconstructed from anything this client holds, and a stream that
    /// silently resumed past a hole would render as a turn that skipped part
    /// of what the model said. The recovery is a fresh connection and
    /// `session/load`, which replays from the one place that actually knows.
    StreamGap,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpClientError {
    pub code: AcpClientErrorCode,
    pub message: String,
    pub connection_id: Option<AcpConnectionId>,
    pub session_id: Option<acp::SessionId>,
    pub operation: Option<AcpOperation>,
    pub retryable: bool,
    /// The agent's JSON-RPC error code and data, for an `agent_error`. A host
    /// recognizes the refusal from these (`data.kind`, `data.sessionId`),
    /// never from `message`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_data: Option<Box<Value>>,
    /// A replaying `session/resume` failed before `replay_complete` after part
    /// of the history arrived: the replayed prefix stays, and a host shows it
    /// as truncated instead of putting the old transcript back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) replay_truncated: bool,
}

impl AcpClientEvent {
    /// Whether this end of a turn leaves a session that refuses every later prompt.
    #[must_use]
    pub(crate) fn leaves_session_uncertain(&self) -> bool {
        matches!(self, Self::TurnFailed { code, data, .. }
            if ego_ext::session_uncertain(*code, data.as_ref()))
    }

    /// Whether this is the refusal of a prompt that never ran.
    #[must_use]
    pub(crate) fn refuses_uncertain_session(&self) -> bool {
        matches!(self, Self::TurnFailed { code, data, .. } | Self::PromptRefused { code, data, .. }
            if ego_ext::refuses_uncertain_session(*code, data.as_ref()))
    }
}

impl AcpClientError {
    /// The agent's JSON-RPC error code, for an `agent_error`.
    #[must_use]
    pub(crate) fn agent_code(&self) -> Option<i32> {
        self.agent_code
    }

    /// Whether the agent refuses every later prompt of the session that gave this error.
    #[must_use]
    pub(crate) fn session_uncertain(&self) -> bool {
        ego_ext::session_uncertain(self.agent_code, self.agent_data.as_deref())
    }

    pub(super) fn invalid_input(message: impl Into<String>) -> Self {
        Self::new(AcpClientErrorCode::InvalidInput, message)
    }

    pub(super) fn initialization_failed(
        connection_id: AcpConnectionId,
        message: impl Into<String>,
    ) -> Self {
        Self::new(AcpClientErrorCode::InitializationFailed, message)
            .with_connection_id(connection_id)
    }

    pub(super) fn not_found(connection_id: AcpConnectionId) -> Self {
        Self::new(
            AcpClientErrorCode::NotFound,
            format!("ACP connection {connection_id} was not found"),
        )
        .with_connection_id(connection_id)
    }

    /// Refused before the wire, naming the operation and why it is not there.
    ///
    /// Never retryable: the answer comes from an immutable snapshot taken at
    /// `initialize`, so the identical request on this connection will refuse
    /// identically. A host that wants it must reconnect to an agent that has
    /// it, which is a different action, not a retry.
    pub(super) fn capability_unavailable(
        connection_id: AcpConnectionId,
        operation: AcpOperation,
        reason: Option<AcpUnavailableReason>,
    ) -> Self {
        Self::new(
            AcpClientErrorCode::CapabilityUnavailable,
            match reason {
                Some(AcpUnavailableReason::WrongExtensionVersion) => format!(
                    "the agent advertises {operation:?} at a version this client does not speak"
                ),
                Some(AcpUnavailableReason::NotOfferedBySession) => {
                    format!("this session does not offer {operation:?}")
                }
                Some(AcpUnavailableReason::ExcludedByContract) => {
                    format!("{operation:?} is not part of this client's contract")
                }
                Some(AcpUnavailableReason::NotAdvertised) | None => {
                    format!("the agent did not advertise {operation:?}")
                }
            },
        )
        .with_connection_id(connection_id)
        .with_operation(operation)
    }

    /// The agent answered and its answer was a refusal.
    ///
    /// Not retryable on its own account: the agent decided, and asking again
    /// with the same bytes invites the same decision. Whether a *different*
    /// request would work is the caller's judgement, not this one's.
    pub(super) fn agent_error(
        connection_id: AcpConnectionId,
        operation: Option<AcpOperation>,
        message: impl Into<String>,
    ) -> Self {
        let mut error =
            Self::new(AcpClientErrorCode::AgentError, message).with_connection_id(connection_id);
        error.operation = operation;
        error
    }

    /// The agent denied a method it advertised.
    ///
    /// Never retryable, for the same reason `capability_unavailable` is not:
    /// the request was sent because a snapshot said it could be, and that
    /// snapshot does not change. Repeating it invites the same contradiction
    /// from an agent this client can no longer believe about anything else
    /// either — which is why the connection settles behind this error rather
    /// than staying up for the next caller to rediscover.
    pub(super) fn protocol_violation(
        connection_id: AcpConnectionId,
        operation: Option<AcpOperation>,
        message: impl Into<String>,
    ) -> Self {
        let mut error = Self::new(AcpClientErrorCode::ProtocolViolation, message)
            .with_connection_id(connection_id);
        error.operation = operation;
        error
    }

    /// The connection is gone. Retryable, because a fresh one may not be.
    pub(super) fn transport_closed(connection_id: AcpConnectionId) -> Self {
        let mut error = Self::new(
            AcpClientErrorCode::TransportClosed,
            format!("ACP connection {connection_id} has settled"),
        )
        .with_connection_id(connection_id);
        error.retryable = true;
        error
    }

    /// The caller named a session this connection is not attached to.
    ///
    /// Distinct from an unknown connection: the connection is fine, and it is
    /// the session that was never attached here or has since been let go.
    pub(super) fn not_attached(connection_id: AcpConnectionId, session_id: acp::SessionId) -> Self {
        Self::new(
            AcpClientErrorCode::NotFound,
            format!("ACP connection {connection_id} is not attached to session {session_id}"),
        )
        .with_connection_id(connection_id)
        .with_session_id(session_id)
    }

    /// A load or resume named a session this connection already holds.
    ///
    /// Refused rather than merged. The attachment is where the running turn,
    /// the usage totals and the open interactions live; attaching writes a
    /// fresh one, so a second attach would blank the turn and leave the
    /// response that settles it arriving for a turn nothing names any more.
    ///
    /// Not retryable, and not a race: it stops being true only when the caller
    /// itself detaches, which is a different request rather than the same one
    /// again.
    pub(super) fn already_attached(
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
    ) -> Self {
        Self::new(
            AcpClientErrorCode::InvalidInput,
            format!("ACP connection {connection_id} is already attached to session {session_id}"),
        )
        .with_connection_id(connection_id)
        .with_session_id(session_id)
    }

    /// A config option, or a value for one, that this session never offered.
    ///
    /// Refused here rather than forwarded because the offer is the whole
    /// contract: ego resolves an incoming value by matching it against the list
    /// it published, so a value it did not publish has no meaning to send.
    pub(super) fn not_offered(
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        detail: impl std::fmt::Display,
    ) -> Self {
        Self::new(
            AcpClientErrorCode::CapabilityUnavailable,
            format!("ACP session {session_id} does not offer {detail}"),
        )
        .with_connection_id(connection_id)
        .with_session_id(session_id)
    }

    /// A cancel arrived for a session that has nothing running.
    pub(super) fn no_active_turn(
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
    ) -> Self {
        Self::new(
            AcpClientErrorCode::InvalidInput,
            format!("ACP session {session_id} has no turn to cancel"),
        )
        .with_connection_id(connection_id)
        .with_session_id(session_id)
    }

    /// A compaction arrived for a session that is not idle. The agent would take a
    /// `/compact` prompt as a part of the running turn.
    pub(super) fn not_idle(connection_id: AcpConnectionId, session_id: acp::SessionId) -> Self {
        Self::new(
            AcpClientErrorCode::InvalidInput,
            format!("ACP session {session_id} is not idle; wait for its turn to finish"),
        )
        .with_connection_id(connection_id)
        .with_session_id(session_id)
    }

    /// The events asked for fell out of the journal before they were read.
    ///
    /// Not retryable: asking again for the same cursor gets the same answer,
    /// and the events are not coming back. The caller has to either accept the
    /// gap and resume from `earliest`, or reload the session from ego.
    pub(super) fn stream_gap(
        connection_id: AcpConnectionId,
        requested: u64,
        earliest: u64,
    ) -> Self {
        Self::new(
            AcpClientErrorCode::StreamGap,
            format!(
                "ACP connection {connection_id} no longer holds event {requested}; \
                 the earliest it still holds is {earliest}"
            ),
        )
        .with_connection_id(connection_id)
    }

    /// An answer arrived for a request nothing is waiting on.
    ///
    /// One code for two histories on purpose: the request was answered already,
    /// or it was never one this connection held. Both mean the same thing to
    /// the caller — the seat is not open — and the client does not keep settled
    /// seats around just so it could tell the two apart.
    pub(super) fn interaction_settled(
        connection_id: AcpConnectionId,
        request_id: AcpHostRequestId,
    ) -> Self {
        Self::new(
            AcpClientErrorCode::NotFound,
            format!("ACP connection {connection_id} is not waiting on request {request_id}"),
        )
        .with_connection_id(connection_id)
    }

    /// The answer named an option the agent never offered.
    ///
    /// Refused here rather than forwarded: the agent decides what a permission
    /// means, and it can only do that for the options it named. An id it does
    /// not know is not a decision it can read.
    pub(super) fn unoffered_option(
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        option: &acp::PermissionOptionId,
    ) -> Self {
        Self::new(
            AcpClientErrorCode::InvalidInput,
            format!("the agent did not offer permission option {}", option.0),
        )
        .with_connection_id(connection_id)
        .with_session_id(session_id)
    }

    /// The answer used an elicitation action the protocol does not define.
    ///
    /// The same rule as [`unoffered_option`], on the other seat. ACP defines
    /// accept, decline and cancel; anything else deserialises into the
    /// catch-all it keeps for extensions and for versions this client has never
    /// seen, and forwarding one would mean answering the agent in a vocabulary
    /// this client cannot know it reads.
    ///
    /// Refused before the seat is taken, so the question survives the bad
    /// answer and a person can still give a real one.
    ///
    /// [`unoffered_option`]: Self::unoffered_option
    pub(super) fn undefined_action(
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        action: &str,
    ) -> Self {
        Self::new(
            AcpClientErrorCode::InvalidInput,
            format!("{action} is not an elicitation action this protocol defines"),
        )
        .with_connection_id(connection_id)
        .with_session_id(session_id)
    }

    pub(super) fn unsupported_protocol(message: impl Into<String>) -> Self {
        Self::new(AcpClientErrorCode::UnsupportedProtocol, message)
    }

    fn new(code: AcpClientErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            connection_id: None,
            session_id: None,
            operation: None,
            retryable: false,
            agent_code: None,
            agent_data: None,
            replay_truncated: false,
        }
    }

    pub(super) fn with_connection_id(mut self, connection_id: AcpConnectionId) -> Self {
        self.connection_id = Some(connection_id);
        self
    }

    fn with_operation(mut self, operation: AcpOperation) -> Self {
        self.operation = Some(operation);
        self
    }

    fn with_session_id(mut self, session_id: acp::SessionId) -> Self {
        self.session_id = Some(session_id);
        self
    }
}

impl std::fmt::Display for AcpConnectionId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl std::fmt::Display for AcpHostRequestId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ExtensionAvailability {
    Absent,
    Available,
    Mismatched,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpCapabilitySnapshot {
    pub authentication: AcpAuthentication,
    pub mcp_missing_session_id: bool,
    pub protocol: ProtocolVersion,
    pub load: bool,
    pub list: bool,
    pub resume: bool,
    pub fork: bool,
    pub fork_at_message: bool,
    pub delete: bool,
    pub close: bool,
    pub additional_directories: bool,
    pub prompt_image: bool,
    pub prompt_audio: bool,
    pub prompt_embedded_context: bool,
    pub mcp_stdio: bool,
    pub mcp_sse: bool,
    /// MCP-over-ACP (`mcp/message`), the priority channel when advertised.
    pub mcp_acp: bool,
    pub client_form_elicitation: bool,
    pub client_boolean_config: bool,
    /// One version for `_it.straus.ego/pause` and `_it.straus.ego/resume`, which arrive together.
    pub ego_hold_version: Option<u32>,
    pub ego_retry_version: Option<u32>,
    retry_availability: ExtensionAvailability,
    pub ego_compact_version: Option<u32>,
    hold_availability: ExtensionAvailability,
    compact_availability: ExtensionAvailability,
}

impl AcpCapabilitySnapshot {
    #[must_use]
    pub fn availability(&self, operation: AcpOperation) -> AcpAvailability {
        let reason = match operation {
            AcpOperation::Load => advertised(self.load),
            AcpOperation::List => advertised(self.list),
            AcpOperation::Resume => advertised(self.resume),
            AcpOperation::Fork => advertised(self.fork),
            AcpOperation::Delete => advertised(self.delete),
            AcpOperation::Close => advertised(self.close),
            AcpOperation::AdditionalDirectories => advertised(self.additional_directories),
            AcpOperation::PromptImage => advertised(self.prompt_image),
            AcpOperation::PromptAudio => advertised(self.prompt_audio),
            AcpOperation::PromptEmbeddedContext => advertised(self.prompt_embedded_context),
            AcpOperation::McpStdio => advertised(self.mcp_stdio),
            AcpOperation::McpSse => advertised(self.mcp_sse),
            AcpOperation::McpAcp => advertised(self.mcp_acp),
            AcpOperation::ClientFormElicitation => included(self.client_form_elicitation),
            AcpOperation::ClientBooleanConfig => included(self.client_boolean_config),
            AcpOperation::Pause | AcpOperation::ResumeTurn => {
                extension_reason(self.hold_availability)
            }
            AcpOperation::RetryProvider => extension_reason(self.retry_availability),
            AcpOperation::Compact => extension_reason(self.compact_availability),
        };

        AcpAvailability {
            operation,
            available: reason.is_none(),
            reason,
        }
    }
}

pub fn capability_snapshot(
    response: &acp::InitializeResponse,
) -> Result<AcpCapabilitySnapshot, AcpClientError> {
    if response.protocol_version != ProtocolVersion::V2 {
        return Err(AcpClientError::unsupported_protocol(format!(
            "unsupported ACP protocol version {}; AI Chat requires v2 (keep v1 agents such as Grok on the terminal path)",
            response.protocol_version
        )));
    }

    let agent = &response.capabilities;
    // `session/resume`, `session/list` and `session/close` are baseline for an
    // agent that advertises `capabilities.session`; only the extras carry
    // their own capability object.
    let session_capabilities = agent.session.as_ref();
    let baseline = session_capabilities.is_some();
    let v1 = agent
        .meta
        .as_ref()
        .and_then(|meta| meta.get(compat::V1_CAPABILITIES));
    let advertised = |name: &str| {
        v1.map_or(baseline, |flags| {
            flags.get(name).and_then(Value::as_bool) == Some(true)
        })
    };
    let session = session_capabilities.cloned().unwrap_or_default();
    let prompt = session.prompt.clone().unwrap_or_default();
    let mcp = session.mcp.clone().unwrap_or_default();
    let hold = hold_availability(agent);
    let compact = method_availability(agent, EGO_COMPACT_EXTENSION, EGO_COMPACT_METHOD);
    let retry = method_availability(agent, "retry", EGO_RETRY_METHOD);

    Ok(AcpCapabilitySnapshot {
        authentication: AcpAuthentication::Unknown,
        mcp_missing_session_id: false,
        protocol: if v1.is_some() {
            ProtocolVersion::V1
        } else {
            response.protocol_version
        },
        load: advertised("load"),
        list: advertised("list"),
        resume: advertised("resume"),
        fork: session.fork.is_some(),
        fork_at_message: session
            .fork
            .as_ref()
            .and_then(|fork| ego_ext::meta_value(fork.meta.as_ref(), "atMessage"))
            .and_then(Value::as_bool)
            == Some(true),
        delete: session.delete.is_some(),
        close: advertised("close"),
        additional_directories: session.additional_directories.is_some(),
        prompt_image: prompt.image.is_some(),
        prompt_audio: prompt.audio.is_some(),
        prompt_embedded_context: prompt.embedded_context.is_some(),
        // The `tuicommander` server is MCP-over-ACP when the agent advertises
        // it, and stdio through the installed `tuic-bridge` otherwise (Boss,
        // 2026-11-29); there is no http transport.
        mcp_stdio: mcp.stdio.is_some(),
        // v2 has no SSE transport.
        mcp_sse: false,
        mcp_acp: mcp.acp.is_some(),
        // What this client can do, not what the agent said. It is here rather
        // than beside the request because a host asking "can a question be
        // answered on this connection?" reads one snapshot, and an answer that
        // needs both sides is still one answer.
        client_form_elicitation: true,
        client_boolean_config: false,
        ego_hold_version: exact_extension_version(hold),
        ego_retry_version: exact_extension_version(retry),
        retry_availability: retry,
        ego_compact_version: exact_extension_version(compact),
        hold_availability: hold,
        compact_availability: compact,
    })
}

/// Whether `_it.straus.ego/pause` and `_it.straus.ego/resume` may be sent on this connection.
///
/// Both method names are checked, not just the one the caller happens to want:
/// a `hold` that names a pause this client knows and a resume it does not is
/// not half-available, it is an agent speaking a version of the extension this
/// client was not written against.
fn hold_availability(agent: &acp::AgentCapabilities) -> ExtensionAvailability {
    let Some(hold) = ego_ext::meta_value(agent.meta.as_ref(), EGO_HOLD_EXTENSION) else {
        return ExtensionAvailability::Absent;
    };
    let matches = hold.get("version").and_then(Value::as_u64) == Some(1)
        && hold.get("pause").and_then(Value::as_str) == Some(EGO_PAUSE_METHOD)
        && hold.get("resume").and_then(Value::as_str) == Some(EGO_RESUME_METHOD);
    if matches {
        ExtensionAvailability::Available
    } else {
        ExtensionAvailability::Mismatched
    }
}

fn method_availability(
    agent: &acp::AgentCapabilities,
    key: &str,
    method: &str,
) -> ExtensionAvailability {
    let Some(metadata) = ego_ext::meta_value(agent.meta.as_ref(), key) else {
        return ExtensionAvailability::Absent;
    };
    let matches = metadata.get("version").and_then(Value::as_u64) == Some(1)
        && metadata.get("method").and_then(Value::as_str) == Some(method);
    if matches {
        ExtensionAvailability::Available
    } else {
        ExtensionAvailability::Mismatched
    }
}

fn exact_extension_version(availability: ExtensionAvailability) -> Option<u32> {
    (availability == ExtensionAvailability::Available).then_some(1)
}

fn extension_reason(availability: ExtensionAvailability) -> Option<AcpUnavailableReason> {
    match availability {
        ExtensionAvailability::Absent => Some(AcpUnavailableReason::NotAdvertised),
        ExtensionAvailability::Available => None,
        ExtensionAvailability::Mismatched => Some(AcpUnavailableReason::WrongExtensionVersion),
    }
}

fn advertised(available: bool) -> Option<AcpUnavailableReason> {
    (!available).then_some(AcpUnavailableReason::NotAdvertised)
}

fn included(available: bool) -> Option<AcpUnavailableReason> {
    (!available).then_some(AcpUnavailableReason::ExcludedByContract)
}

/// Order durable conversations by ancestry for the host picker. Ego metadata is retained.
pub(super) fn session_tree(mut sessions: Vec<acp::SessionInfo>) -> Vec<acp::SessionInfo> {
    fn lineage(session: &acp::SessionInfo) -> Option<&Value> {
        ego_ext::meta_value(session.meta.as_ref(), "lineage")
    }
    fn parent(session: &acp::SessionInfo) -> Option<&str> {
        lineage(session)?.get("sourceSessionId")?.as_str()
    }
    sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut placeholders = Vec::new();
    for session in &sessions {
        let Some(info) = lineage(session) else {
            continue;
        };
        let Some(source) = parent(session) else {
            continue;
        };
        if info.get("sourceDeleted").and_then(Value::as_bool) != Some(true)
            || sessions
                .iter()
                .chain(placeholders.iter())
                .any(|row: &acp::SessionInfo| row.session_id.to_string() == source)
        {
            continue;
        }
        let mut placeholder = acp::SessionInfo::new(source.to_owned(), session.cwd.clone())
            .title("Deleted conversation");
        let mut meta = serde_json::Map::new();
        meta.insert(
            "tuicommander".to_owned(),
            serde_json::json!({"deleted": true}),
        );
        // A missing immediate ancestor still belongs under the reported root.
        if let Some(root) = info
            .get("rootSessionId")
            .and_then(Value::as_str)
            .filter(|root| *root != source)
        {
            meta.insert(
                ego_ext::meta_key("lineage"),
                serde_json::json!({"sourceSessionId": root}),
            );
        }
        placeholder.meta = Some(meta);
        placeholders.push(placeholder);
    }
    sessions.extend(placeholders);
    fn visit(
        index: usize,
        depth: usize,
        rows: &[acp::SessionInfo],
        seen: &mut std::collections::HashSet<usize>,
        ordered: &mut Vec<acp::SessionInfo>,
    ) {
        if !seen.insert(index) {
            return;
        }
        let mut row = rows[index].clone();
        let display = row
            .meta
            .get_or_insert_default()
            .entry("tuicommander".to_owned())
            .or_insert_with(|| serde_json::json!({}));
        display["lineageDepth"] = serde_json::json!(depth);
        let id = row.session_id.to_string();
        ordered.push(row);
        for (child, _) in rows
            .iter()
            .enumerate()
            .filter(|(_, row)| parent(row) == Some(id.as_str()))
        {
            visit(child, depth + 1, rows, seen, ordered);
        }
    }
    let mut ordered = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (index, row) in sessions.iter().enumerate() {
        if parent(row).is_none_or(|source| {
            !sessions
                .iter()
                .any(|candidate| candidate.session_id.to_string() == source)
        }) {
            visit(index, 0, &sessions, &mut seen, &mut ordered);
        }
    }
    // Preserve every row even if a non-ego agent publishes incomplete ancestry.
    for index in 0..sessions.len() {
        visit(index, 0, &sessions, &mut seen, &mut ordered);
    }
    ordered
}

#[cfg(test)]
mod session_tree_tests {
    use super::*;

    // Domain input for TUIC's projection; ego's wire contract is exercised in ego 246-a81d.
    fn row(id: &str, source: Option<&str>, deleted: bool) -> acp::SessionInfo {
        let mut row = acp::SessionInfo::new(id.to_owned(), "/workspace");
        if let Some(source) = source {
            row.meta = Some(serde_json::Map::from_iter([(
                "it.straus.ego/lineage".to_owned(),
                serde_json::json!({"kind": "fork", "sourceSessionId": source, "rootSessionId": "root", "sourceDeleted": deleted}),
            )]));
        }
        row
    }

    // Catches: recency ordering flattening nested fork descendants.
    #[test]
    fn nested_forks_render_two_levels_below_the_root() {
        let rows = session_tree(vec![
            row("grandchild", Some("child"), false),
            row("root", None, false),
            row("child", Some("root"), false),
        ]);
        assert_eq!(
            rows.iter()
                .map(|row| row.session_id.to_string())
                .collect::<Vec<_>>(),
            ["root", "child", "grandchild"]
        );
        assert_eq!(
            rows.iter()
                .map(|row| row
                    .meta
                    .as_ref()
                    .and_then(|meta| meta.get("tuicommander"))
                    .and_then(|meta| meta.get("lineageDepth"))
                    .and_then(Value::as_u64))
                .collect::<Vec<_>>(),
            [Some(0), Some(1), Some(2)]
        );
        assert_eq!(
            rows[2].meta.as_ref().unwrap()["it.straus.ego/lineage"]["sourceSessionId"],
            "child"
        );
    }

    // Catches: an orphan disappearing when its immediate parent is deleted.
    #[test]
    fn deleted_parent_remains_a_disabled_ancestor_of_its_child() {
        let rows = session_tree(vec![
            row("child", Some("deleted"), true),
            row("root", None, false),
        ]);
        assert_eq!(
            rows.iter()
                .map(|row| row.session_id.to_string())
                .collect::<Vec<_>>(),
            ["root", "deleted", "child"]
        );
        assert_eq!(rows[1].title.as_deref(), Some("Deleted conversation"));
        assert_eq!(
            rows[1].meta.as_ref().unwrap()["tuicommander"]["deleted"],
            true
        );
        assert_eq!(
            rows[2].meta.as_ref().unwrap()["tuicommander"]["lineageDepth"],
            2
        );
    }
}

#[cfg(test)]
mod notice_card_tests {
    use super::*;

    fn notice_kind(update: Value) -> Option<AcpNoticeKind> {
        let envelope = AcpEventEnvelope {
            connection_id: AcpConnectionId::new(),
            generation: 1,
            sequence: 7,
            session_id: Some(acp::SessionId::new("s1")),
            turn_id: None,
            event: AcpClientEvent::SessionUpdate {
                update: Box::new(serde_json::from_value(update).unwrap()),
            },
        };
        AcpNotice::from_envelope(&envelope).map(|notice| notice.kind)
    }

    // Frames recorded from ego 0.4.23 over v2 (tests/fixtures/acp/recordings/turn.rec.jsonl).
    fn recorded_notice() -> Value {
        serde_json::json!({"sessionUpdate": "notice", "severity": "warning",
            "title": "Cost anomaly for anthropic/claude-opus-5-5: no usable price is available; any configured cap cannot cover this unpriced spend. Continuing.",
            "_meta": {"it.straus.ego/noticeId": "cost-anomaly-TurnId(01a22645-3a5c-70d7-b241-c9dc9db142ad)-anthropic/claude-opus-5-5"}})
    }

    // Catches: a live v2 `notice` raising no Card notice, so the bell and
    // needs-you never see what ego asked a person to look at.
    #[test]
    fn a_live_notice_raises_a_card() {
        assert_eq!(notice_kind(recorded_notice()), Some(AcpNoticeKind::Card));
    }

    // Catches: a replayed card ringing the bell again for a notice the person
    // already saw, or a title or chunk ringing it at all.
    #[test]
    fn replayed_cards_and_other_updates_raise_no_card() {
        for update in [
            serde_json::json!({"sessionUpdate": "_it.straus.ego/card",
                "id": "cost-anomaly-TurnId(01a22645-3a5c-70d7-b241-c9dc9db142ad)-anthropic/claude-opus-5-5",
                "text": "Cost anomaly", "severity": "warning", "action": null}),
            serde_json::json!({"sessionUpdate": "session_info_update", "title": "Renamed"}),
            serde_json::json!({"sessionUpdate": "agent_message_chunk", "messageId": "01a22645-4860-716f-af90-749f4ec3e48e",
                "content": {"type": "text", "text": "ok"}}),
        ] {
            assert_eq!(notice_kind(update.clone()), None, "{update}");
        }
    }
}

#[cfg(test)]
mod v2_capability_tests {
    use super::*;

    #[test]
    fn acp_client_error_layout_measurement() {
        let bytes = std::mem::size_of::<AcpClientError>();
        eprintln!("AcpClientError bytes: {bytes}");
        assert!(
            bytes < 128,
            "error exceeds the Clippy large-error threshold"
        );
    }

    // Catches: boxing agent data changing its JSON shape or retryability on round-trip.
    #[test]
    fn agent_error_json_preserves_nested_data_and_retryability() {
        let wire = serde_json::json!({
            "code": "agent_error",
            "message": "refused",
            "connectionId": null,
            "sessionId": null,
            "operation": null,
            "retryable": false,
            "agentCode": -32002,
            "agentData": {"kind": "missing", "detail": [1, {"nested": true}]}
        });
        let error: AcpClientError = serde_json::from_value(wire.clone()).unwrap();
        assert!(!error.retryable);
        assert_eq!(serde_json::to_value(error).unwrap(), wire);

        let retry = AcpClientError::transport_closed(AcpConnectionId::new());
        let retry_wire = serde_json::to_value(retry).unwrap();
        assert_eq!(retry_wire["retryable"], true);
        assert!(retry_wire.get("agentData").is_none());
        assert!(retry_wire.get("agentCode").is_none());
    }

    fn recorded_initialize() -> acp::InitializeResponse {
        serde_json::from_str(include_str!(
            "../../tests/fixtures/acp/ego-0.4.23-v2-initialize.json"
        ))
        .unwrap()
    }

    // Catches: the real ego v2 advertisement read with v1 field names, so every
    // capability reads absent and the chat opens with no resume, no hold, no compact.
    #[test]
    fn the_recorded_ego_v2_initialize_is_read_by_its_v2_fields() {
        let snapshot = capability_snapshot(&recorded_initialize()).unwrap();
        assert_eq!(snapshot.protocol, ProtocolVersion::V2);
        assert!(snapshot.resume && snapshot.list && snapshot.close);
        assert!(snapshot.delete && snapshot.additional_directories);
        assert!(snapshot.prompt_image && snapshot.prompt_embedded_context);
        assert!(!snapshot.prompt_audio);
        assert!(!snapshot.mcp_sse);
        assert_eq!(snapshot.ego_hold_version, Some(1));
        assert_eq!(snapshot.ego_compact_version, Some(1));
        // The recording was made by a client that declared `sessionFork`.
        assert!(snapshot.fork && snapshot.fork_at_message);
    }

    // Catches: a v1 agent accepted by a client that only handles v2 updates.
    #[test]
    fn a_v1_initialize_response_is_unsupported() {
        let mut response = recorded_initialize();
        response.protocol_version = ProtocolVersion::V1;
        let error = capability_snapshot(&response).unwrap_err();
        assert_eq!(error.code, AcpClientErrorCode::UnsupportedProtocol);
    }

    // Catches: initialize still asking for v1 or sending the removed opt-ins.
    #[test]
    fn initialize_asks_for_v2_with_the_standard_capabilities_and_namespaced_opt_ins() {
        let request = build_initialize_request();
        assert_eq!(request.protocol_version, ProtocolVersion::V2);
        assert_eq!(request.info.name, "tuicommander");
        let wire = serde_json::to_value(&request).unwrap();
        assert!(wire["capabilities"]["elicitation"]["form"].is_object());
        let meta = wire["capabilities"]["_meta"].as_object().unwrap();
        assert!(meta.contains_key("it.straus.ego/cardReplay"));
        assert!(meta.contains_key("it.straus.ego/sessionFork"));
        assert!(!meta.contains_key("it.straus.ego/childActivity"));
        assert!(!meta.contains_key("it.straus.ego/compacted"));
    }
}
