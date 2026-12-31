use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use crate::acp::schema as acp;
use agent_client_protocol::v2::{ConnectionTo, InitializeOutcome, Responder};
use agent_client_protocol::{AcpAgent, AcpAgentConfig, Agent, Client};
use parking_lot::Mutex;
use tokio::{
    sync::{Mutex as AsyncMutex, broadcast, mpsc, oneshot},
    task::JoinHandle,
};

use futures_util::{
    FutureExt, StreamExt,
    future::{BoxFuture, Shared},
};

type ChatOpenFlight =
    Shared<BoxFuture<'static, Result<crate::acp_chat::ChatOpened, AcpClientError>>>;

use super::bot_forks::BotForks;
use super::connection::{
    Accepted, Answer, Command, ConnectionActor, InFlight, Inbound, Interaction, Publish, TurnMarks,
};
use super::events::{AcpEventJournal, AcpEventStream};
use super::mcp_over_acp::AcpMcpChannel;
use super::{
    AcceptedPrompts, AcpAttachKind, AcpAttachmentSnapshot, AcpCapabilitySnapshot, AcpClientError,
    AcpClientEvent, AcpConnectRequest, AcpConnectionId, AcpConnectionSettlement,
    AcpConnectionSettlementReason, AcpConnectionSnapshot, AcpConnectionState, AcpDetachKind,
    AcpEventPage, AcpHostRequestId, AcpInteractionSettlement, AcpNotice, AcpPendingInteraction,
    AcpReconnectRequest, AcpSessionAuthority, AcpTurnId, AcpTurnState, EgoAcpConfig,
    EgoCompactRequest, EgoHoldRequest, EgoHoldResponse, McpBridgeHost, StdioBridge,
    build_initialize_request, capability_snapshot, launch_spec, tuicommander_acp_mcp_server,
    tuicommander_stdio_mcp_server,
};

/// Resolves the installed bridge and the instance it reaches, or `None` when
/// this machine has no usable bridge.
pub type StdioBridgeSource = Arc<dyn Fn() -> Option<StdioBridge> + Send + Sync>;

const INITIAL_GENERATION: u64 = 1;

/// Where a prompt names the repository on screen (agreed with ego, #1157-1e54).
pub const VIEWED_REPO_META_KEY: &str = "it.straus.tuicommander/viewedRepo";

/// How many wake signals the shared notice bus holds for a slow subscriber.
///
/// Small because a notice carries no payload worth catching up on: a
/// subscriber that fell behind can read the connection snapshot and the
/// pending interactions and know everything the notices would have told it.
const NOTICE_CAPACITY: usize = 64;

/// How long the quit waits for all agents together. Longer than the SDK's own shutdown:
/// 1 s after stdin EOF, then 2 s after SIGTERM, then SIGKILL.
const QUIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// How many settled connections stay readable.
///
/// A connection is kept after it ends because ending is exactly when a host
/// wants to read it: the settlement reason, the attachments it had, the tail of
/// its stream. Kept forever it would be a leak instead — each one holds a
/// journal of up to a thousand events, and reconnecting is an ordinary thing to
/// do over and over. Enough to cover any reconnect a person would watch happen,
/// and small enough that a retry loop cannot grow this map without bound.
const SETTLED_RETAINED: usize = 8;

/// How many commands may wait for the actor before a caller is made to wait.
///
/// Bounded rather than unbounded on purpose: an unbounded queue turns a stalled
/// agent into unbounded memory and hides the stall until something else breaks.
/// The number is small because a queue this deep already means the connection
/// is not keeping up, and the honest thing then is backpressure on the caller.
const COMMAND_QUEUE: usize = 32;

/// How many incoming updates may wait for the actor.
///
/// Deep because the producer is the SDK dispatch loop, which cannot be made to
/// wait without stalling the protocol, and a replayed session arrives as a
/// burst of chunks. Overflowing it is a fatal connection error rather than a
/// dropped update: a host that renders a turn with a hole in the middle of it
/// is confidently wrong about what the agent said.
const UPDATE_QUEUE: usize = 4096;

/// How long a freshly launched agent has to answer `initialize`.
///
/// Without it `connect` has no bound at all, and the shape that costs is not a
/// crash: a process that starts and then says nothing keeps its pipe open, so
/// there is no EOF to notice and the supervisor sits in `send_request` holding
/// the child for the life of the app. Every caller above it inherits that —
/// `/acp/one-shot` most of all, whose whole turn has to finish inside the
/// router's `REQUEST_TIMEOUT`.
///
/// Sixty seconds is far above a real launch (ego answers in well under a
/// second on a warm machine, a few seconds cold) and far below "never". The
/// budget is enforced where it can act: inside the supervisor, around the
/// `initialize` request itself, so expiry takes the ordinary initialization
/// failure path that already stops the child — rather than at the caller,
/// where dropping the future would leave the supervisor exactly as stuck.
pub const INITIALIZE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// The target of an inbox wake and the turns seen on it before the unread
/// check. A wake admitted after one of those turns moved could prompt for mail
/// that turn already read.
#[derive(Debug, Clone)]
pub struct AcpWakeTicket {
    connection_id: AcpConnectionId,
    session_id: acp::SessionId,
    observed: TurnMarks,
}

pub struct AcpClientManager {
    connections: Arc<Mutex<HashMap<AcpConnectionId, ConnectionHandle>>>,
    peer_connect_locks: Mutex<HashMap<String, Weak<AsyncMutex<()>>>>,
    message_action_locks: Mutex<HashMap<String, Weak<AsyncMutex<()>>>>,
    chat_open_flights: Mutex<HashMap<(String, String), Weak<ChatOpenFlight>>>,
    next_generation: AtomicU64,
    notices: broadcast::Sender<AcpNotice>,
    /// What serves `tuicommander` to ego over MCP-over-ACP, once the
    /// application has one to offer.
    mcp_host: Mutex<Option<Arc<dyn McpBridgeHost>>>,
    /// Where an attended session's default stdio `tuicommander` server comes
    /// from, once the application can say: read at each session, because the
    /// bridge is installed and the socket bound after the manager exists.
    stdio_bridge: Mutex<Option<StdioBridgeSource>>,
    /// Set before `shutdown_all` ends the first process. No process starts after that.
    quitting: AtomicBool,
}

impl Default for AcpClientManager {
    fn default() -> Self {
        Self::new()
    }
}

struct ConnectionHandle {
    snapshot: AcpConnectionSnapshot,
    peer_id: Option<String>,
    /// The peer a stdio `tuicommander` server names, for an attended
    /// connection; a workflow-mediated one is given no stdio server.
    stdio_peer: Option<String>,
    /// The agent advertised `session.mcp.acp` and a host serves it: sessions
    /// get `tuicommander` over MCP-over-ACP and nothing else.
    mcp_acp: bool,
    /// The name of that server in the sessions of this connection.
    mcp_server_name: &'static str,
    mcp_channel: Option<Arc<AcpMcpChannel>>,
    /// Set on the connection of a bot.
    bot_forks: Option<Arc<BotForks>>,
    mail_watch: Option<JoinHandle<()>>,
    root: PathBuf,
    attachment_directories: HashMap<String, (PathBuf, String)>,
    viewed_repos: HashMap<String, String>,
    commands: mpsc::Sender<Command>,
    journal: Arc<AcpEventJournal>,
    shutdown: Option<oneshot::Sender<()>>,
    supervisor: Option<JoinHandle<()>>,
}

impl ConnectionHandle {
    fn is_bot_fork(&self, session: &acp::SessionId) -> bool {
        self.bot_forks
            .as_ref()
            .is_some_and(|forks| forks.contains(session.0.as_ref()))
    }

    /// The conversations that the peer's mail, wakes and interruptions belong to.
    fn own_attachments(&self) -> impl DoubleEndedIterator<Item = &AcpAttachmentSnapshot> {
        self.snapshot
            .attachments
            .iter()
            .filter(|attachment| !self.is_bot_fork(&attachment.session_id))
    }
}

/// What the start of a bot adds to the start of its program.
struct BotLaunch {
    arguments: Vec<String>,
    engagement: crate::bots::contracts::LaunchContract,
    program: crate::acp_chat::ChatAgent,
}

struct InitializedConnection {
    agent_info: Option<acp::Implementation>,
    capabilities: AcpCapabilitySnapshot,
}

/// What one pass of the supervisor's select decided to do.
enum Step {
    Command(Command),
    Accept(Accepted),
}

#[derive(Debug, Clone, Copy)]
enum SupervisorExit {
    NotReady,
    Disconnected,
    Eof,
    /// The agent denied a method it had advertised.
    ProtocolViolation,
}

/// What a person reads when a steering replacement was refused. Every reason
/// here fires before the replacement prompt is dispatched: nothing was sent.
fn steer_refusal(reason: &str) -> String {
    let why = match reason {
        "acp_cancel_timeout" => "The agent has not stopped the running turn yet.",
        "acp_turn_not_cancelled" => "The turn ended before it could be replaced.",
        "recipient_exited" | "acp_event_stream_unavailable" | "acp_event_stream_closed" => {
            "The conversation is disconnected."
        }
        _ => "The running turn could not be replaced.",
    };
    format!("{why} Your message was not sent.")
}

impl AcpClientManager {
    #[must_use]
    pub fn new() -> Self {
        let (notices, _) = broadcast::channel(NOTICE_CAPACITY);
        Self {
            connections: Arc::new(Mutex::new(HashMap::new())),
            peer_connect_locks: Mutex::new(HashMap::new()),
            message_action_locks: Mutex::new(HashMap::new()),
            chat_open_flights: Mutex::new(HashMap::new()),
            next_generation: AtomicU64::new(INITIAL_GENERATION),
            notices,
            mcp_host: Mutex::new(None),
            stdio_bridge: Mutex::new(None),
            quitting: AtomicBool::new(false),
        }
    }

    /// Share the whole persisted open, not only process initialization: another
    /// view must not resume an attachment that is still being replayed.
    pub(crate) async fn open_chat_once(
        &self,
        peer: String,
        session: String,
        open: impl std::future::Future<Output = Result<crate::acp_chat::ChatOpened, AcpClientError>>
        + Send
        + 'static,
    ) -> Result<crate::acp_chat::ChatOpened, AcpClientError> {
        let key = (peer, session);
        let flight = {
            let mut flights = self.chat_open_flights.lock();
            flights.retain(|_, flight| flight.strong_count() > 0);
            flights
                .get(&key)
                .and_then(Weak::upgrade)
                .unwrap_or_else(|| {
                    let flight = Arc::new(open.boxed().shared());
                    flights.insert(key.clone(), Arc::downgrade(&flight));
                    flight
                })
        };
        let result = flight.as_ref().clone().await;
        let mut flights = self.chat_open_flights.lock();
        if flights
            .get(&key)
            .is_some_and(|entry| entry.ptr_eq(&Arc::downgrade(&flight)))
        {
            flights.remove(&key);
        }
        result
    }

    /// Serve the `tuicommander` MCP server on every connection opened from now
    /// on through `host`.
    pub fn set_mcp_host(&self, host: Arc<dyn McpBridgeHost>) {
        *self.mcp_host.lock() = Some(host);
    }

    /// Give attended sessions the stdio `tuicommander` server through
    /// `bridge` — the transport for an agent without MCP-over-ACP.
    pub fn set_stdio_bridge(&self, source: Option<StdioBridgeSource>) {
        *self.stdio_bridge.lock() = source;
    }

    pub fn has_acp_inbox_subscriber(&self, peer_id: &str) -> bool {
        self.mcp_host
            .lock()
            .as_ref()
            .is_some_and(|host| host.has_inbox_subscriber(peer_id))
    }

    /// Whether a live conversation of this peer starts a turn for new mail, whatever program
    /// runs it: its connection owns the mail watch, not a subscription of the program.
    pub(crate) fn wakes_for_mail(&self, peer_id: &str) -> bool {
        self.connections.lock().values().any(|connection| {
            connection.peer_id.as_deref() == Some(peer_id)
                && connection.snapshot.settlement.is_none()
                && connection
                    .mail_watch
                    .as_ref()
                    .is_some_and(|watch| !watch.is_finished())
        })
    }

    /// Replace whatever a caller put in `mcp_servers` with what this process
    /// actually serves.
    ///
    /// Replace rather than extend, and here rather than at each route: the
    /// session routes are reachable from a browser and take no spawn guard, so
    /// a list a body could contribute to would let whoever sends one point ego
    /// at any endpoint it liked. `deny_unknown_fields` refuses such a body one
    /// layer up; this is the layer that makes a Rust caller unable to do it
    /// either.
    ///
    /// The one entry is MCP-over-ACP when the agent advertised
    /// `session.mcp.acp` (the priority channel, Boss 2026-11-29). Otherwise it
    /// is, for an attended connection with a peer, the installed `tuic-bridge`
    /// over stdio, whatever the agent advertises for `mcp.http`. A connection
    /// with neither is given no server at all rather than one ego cannot
    /// reach.
    fn granted(
        &self,
        connection_id: AcpConnectionId,
        mut authority: AcpSessionAuthority,
        fork: bool,
    ) -> AcpSessionAuthority {
        let (stdio_peer, mcp_acp, name, bot) = self
            .connections
            .lock()
            .get(&connection_id)
            .map(|handle| {
                (
                    handle.stdio_peer.clone(),
                    handle.mcp_acp,
                    handle.mcp_server_name,
                    handle.bot_forks.is_some(),
                )
            })
            .unwrap_or_default();
        if mcp_acp {
            authority.mcp_servers = vec![tuicommander_acp_mcp_server(name)];
            return authority;
        }
        authority.mcp_servers = match stdio_peer {
            Some(peer) => {
                let source = self.stdio_bridge.lock().clone();
                source
                    .and_then(|source| source())
                    .map(|bridge| {
                        vec![tuicommander_stdio_mcp_server(
                            &bridge,
                            &peer,
                            name,
                            bot && fork,
                        )]
                    })
                    .unwrap_or_default()
            }
            None => Vec::new(),
        };
        authority
    }

    /// Wake signals for every connection this manager holds.
    ///
    /// One bus for all of them on purpose: a notice says where to look, and a
    /// subscriber that had to enumerate connections to hear about a new one
    /// would miss exactly the notice announcing it.
    #[must_use]
    pub fn notices(&self) -> broadcast::Receiver<AcpNotice> {
        self.notices.subscribe()
    }

    /// Launch ego and initialize a connection to it.
    ///
    /// The executable arrives per call rather than being remembered here, and
    /// that is the point: it is a setting a person can change while this
    /// manager is alive, and a copy taken once would keep launching the
    /// previous binary for the rest of the process without ever saying so.
    /// The caller reads it from configuration; no request body can supply it.
    pub async fn connect(
        &self,
        config: &EgoAcpConfig,
        request: AcpConnectRequest,
    ) -> Result<AcpConnectionSnapshot, AcpClientError> {
        self.connect_within_with_peer(
            super::AcpLaunch::Ego(config),
            request,
            INITIALIZE_TIMEOUT,
            None,
            None,
            None,
        )
        .await
    }

    pub async fn connect_with_peer(
        &self,
        config: &EgoAcpConfig,
        request: AcpConnectRequest,
        peer_id: String,
    ) -> Result<AcpConnectionSnapshot, AcpClientError> {
        self.connect_within_with_peer(
            super::AcpLaunch::Ego(config),
            request,
            INITIALIZE_TIMEOUT,
            Some(peer_id),
            None,
            None,
        )
        .await
    }

    /// [`connect`](Self::connect) with the initialize budget as a parameter.
    ///
    /// The deadline IS the subject for the test that proves a silent agent is
    /// abandoned rather than held forever, and that test needs a bound it can
    /// exceed in milliseconds. A `cfg(test)` constant would leave production
    /// and the suite exercising different code (AGENTS.md, "Which timing
    /// assertions are load-bearing").
    pub async fn connect_within(
        &self,
        config: &EgoAcpConfig,
        request: AcpConnectRequest,
        initialize_timeout: std::time::Duration,
    ) -> Result<AcpConnectionSnapshot, AcpClientError> {
        self.connect_within_with_peer(
            super::AcpLaunch::Ego(config),
            request,
            initialize_timeout,
            None,
            None,
            None,
        )
        .await
    }

    /// Fresh, isolated host catalogue for one kernel-mediated model activity.
    pub(crate) async fn connect_mediated(
        &self,
        config: &EgoAcpConfig,
        request: AcpConnectRequest,
        initialize_timeout: std::time::Duration,
        peer_id: String,
        host: Arc<dyn McpBridgeHost>,
    ) -> Result<AcpConnectionSnapshot, AcpClientError> {
        self.connect_within_with_peer(
            super::AcpLaunch::Ego(config),
            request,
            initialize_timeout,
            Some(peer_id),
            Some(host),
            None,
        )
        .await
    }

    /// Bot launch arguments come from the persisted run configuration, not a request body.
    pub(crate) async fn connect_bot(
        &self,
        agent: crate::acp_chat::ChatAgent,
        definition: &super::AcpAgentDefinition,
        request: AcpConnectRequest,
        peer_id: String,
        engagement: crate::bots::contracts::LaunchContract,
    ) -> Result<AcpConnectionSnapshot, AcpClientError> {
        let ego = EgoAcpConfig {
            executable: definition.executable.clone(),
            profile: String::new(),
            master_prompt: String::new(),
            ai_chat: false,
        };
        let (launch, arguments) = if agent == crate::acp_chat::ChatAgent::Ego {
            (super::AcpLaunch::Ego(&ego), definition.args.clone())
        } else {
            (super::AcpLaunch::Agent(definition), vec![])
        };
        let mut environment = definition.env.clone();
        agent
            .prepare_bot_environment(&mut environment)
            .map_err(AcpClientError::invalid_input)?;
        let mut request = request;
        request.env.get_or_insert_default().extend(environment);
        self.connect_within_with_peer(
            launch,
            request,
            INITIALIZE_TIMEOUT,
            Some(peer_id),
            None,
            Some(BotLaunch {
                arguments,
                engagement,
                program: agent,
            }),
        )
        .await
    }

    pub(crate) async fn connect_agent_with_peer(
        &self,
        agent: &super::AcpAgentDefinition,
        request: AcpConnectRequest,
        peer_id: String,
    ) -> Result<AcpConnectionSnapshot, AcpClientError> {
        self.connect_within_with_peer(
            super::AcpLaunch::Agent(agent),
            request,
            INITIALIZE_TIMEOUT,
            Some(peer_id),
            None,
            None,
        )
        .await
    }

    async fn connect_within_with_peer(
        &self,
        config: super::AcpLaunch<'_>,
        request: AcpConnectRequest,
        initialize_timeout: std::time::Duration,
        peer_id: Option<String>,
        mediated_host: Option<Arc<dyn McpBridgeHost>>,
        bot: Option<BotLaunch>,
    ) -> Result<AcpConnectionSnapshot, AcpClientError> {
        let peer_lock = if let Some(peer_id) = peer_id.as_deref() {
            validate_peer_id(peer_id)?;
            let mut locks = self.peer_connect_locks.lock();
            locks.retain(|_, lock| lock.strong_count() > 0);
            Some(
                locks
                    .get(peer_id)
                    .and_then(Weak::upgrade)
                    .unwrap_or_else(|| {
                        let lock = Arc::new(AsyncMutex::new(()));
                        locks.insert(peer_id.to_owned(), Arc::downgrade(&lock));
                        lock
                    }),
            )
        } else {
            None
        };
        let _peer_guard = match &peer_lock {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        // Work that waited for the process that the quit ended would start it again.
        if self.is_quitting() {
            return Err(AcpClientError::invalid_input("TUICommander is quitting"));
        }
        if let Some(peer_id) = peer_id.as_deref() {
            // One identity is one process. A reloaded webview or a second
            // client asking again gets the ego this peer already has; `reconnect`
            // is the way to a fresh one.
            if let Some(connection_id) = self.live_connection_for_peer(peer_id) {
                if mediated_host.is_some() {
                    return Err(AcpClientError::invalid_input(
                        "mediated ACP requires a fresh peer connection",
                    ));
                }
                if request.env.is_some() {
                    return Err(AcpClientError::invalid_input(
                        "ACP env applies only to a fresh launch; disconnect the live connection first",
                    ));
                }
                return self.snapshot(connection_id);
            }
        }
        let mcp_server_name = bot
            .as_ref()
            .map_or(super::TUICOMMANDER_MCP_SERVER_NAME, |bot| {
                bot.program.bot_mcp_server_name()
            });
        // Only ego's isolated session registry proves that a same-named local
        // configuration cannot replace the entry supplied by this connection.
        let bot_permission = bot
            .as_ref()
            .filter(|bot| bot.program == crate::acp_chat::ChatAgent::Ego)
            .and(peer_id.as_ref())
            .map(|id| (id.clone(), mcp_server_name.to_owned()));
        let engagement = if let Some(bot) = &bot {
            Some(bot.engagement.clone())
        } else {
            peer_id
                .as_deref()
                .map(|peer| {
                    crate::bots::contracts::for_launch(
                        &crate::db::path(crate::db::TUIC_DB),
                        &crate::config::config_dir(),
                        peer,
                        None,
                    )
                    .map_err(AcpClientError::invalid_input)
                })
                .transpose()?
                .flatten()
        };
        let executable = canonical_executable(config.executable()).await?;
        let root = canonical_root(&request.root).await?;
        let mut spec = config.spec(&root)?;
        spec.program = executable;
        let program = bot.as_ref().map(|bot| bot.program);
        if let Some(bot) = bot {
            spec.args.extend(bot.arguments);
        }
        let system_prompt = match (&engagement, &config) {
            (Some(contract), super::AcpLaunch::Ego(_)) => {
                contract.apply_acp(&mut spec);
                None
            }
            (Some(contract), super::AcpLaunch::Agent(_)) => {
                Some(acp::SystemPrompt::new(vec![acp::ContentBlock::Text(
                    acp::TextContent::new(contract.text.clone()),
                )]))
            }
            (None, _) => None,
        };
        if let Some(host) = &mediated_host {
            spec.args
                .extend(["--no-tools", "--no-hooks", "--bare"].map(str::to_owned));
            for name in host.preapproved_tools() {
                if name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                {
                    return Err(AcpClientError::invalid_input(
                        "mediated tool names must be plain identifiers",
                    ));
                }
                spec.args.extend([
                    "--allow".to_owned(),
                    format!("tool({}/{name})", super::TUICOMMANDER_MCP_SERVER_NAME),
                ]);
            }
        }
        let mut agent_config = AcpAgentConfig::new(spec.program).args(spec.args);
        let mut environment = match &config {
            super::AcpLaunch::Agent(agent) => agent.env.clone(),
            super::AcpLaunch::Ego(_) => Default::default(),
        };
        environment.extend(request.env.into_iter().flatten());
        for (key, value) in environment {
            if key.is_empty() || key.contains(['=', '\0']) || value.contains('\0') {
                return Err(AcpClientError::invalid_input(
                    "ACP env requires nonempty names without '=' or NUL and values without NUL",
                ));
            }
            // The peer is host-issued; Windows environment names ignore case.
            if peer_id.is_some()
                && (key == "TUIC_SESSION"
                    || (cfg!(windows) && key.eq_ignore_ascii_case("TUIC_SESSION")))
            {
                continue;
            }
            agent_config = agent_config.env(key, value);
        }
        if let Some(peer_id) = &peer_id {
            agent_config = agent_config.env("TUIC_SESSION", peer_id);
        }
        let connection_id = AcpConnectionId::new();
        agent_config = agent_config.env(
            super::leftover::CONNECTION_ENV,
            super::leftover::connection_env_value(connection_id),
        );
        let agent = AcpAgent::new(agent_config);
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let (initialized_tx, initialized_rx) = oneshot::channel();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (registered_tx, registered_rx) = oneshot::channel();
        let (commands_tx, commands_rx) = mpsc::channel(COMMAND_QUEUE);
        let (inbound, updates_rx) = mpsc::channel(UPDATE_QUEUE);
        let journal = Arc::new(AcpEventJournal::new(
            connection_id,
            generation,
            self.notices.clone(),
        ));
        let mediated = mediated_host.is_some();
        let mcp_host = mediated_host.or_else(|| self.mcp_host.lock().clone());
        let bot_forks = program.map(|_| Arc::<BotForks>::default());
        let origin = super::AcpMcpOrigin {
            peer_id: peer_id.clone(),
            connection_id,
            generation,
            bot_fork: false,
        };
        // The host and identity over the ACP connection itself, served only if
        // the agent advertises it.
        let mcp_channel = mcp_host
            .clone()
            .map(|host| AcpMcpChannel::new(host, peer_id.clone(), origin, bot_forks.clone()));
        let serves_mcp_acp = mcp_channel.is_some();

        let supervisor = tokio::spawn(supervise_connection(
            connection_id,
            generation,
            agent,
            initialize_timeout,
            SupervisorWiring {
                initialized: initialized_tx,
                registered: registered_rx,
                commands: commands_rx,
                inbound,
                updates: updates_rx,
                shutdown: shutdown_rx,
                journal: Arc::clone(&journal),
                mcp_channel: mcp_channel.clone(),
                system_prompt,
                program,
                bot_forks: bot_forks.clone(),
                bot_permission,
            },
            Arc::clone(&self.connections),
        ));

        let initialized = match initialized_rx.await {
            Ok(Ok(initialized)) => initialized,
            Ok(Err(error)) => {
                let _ = supervisor.await;
                return Err(error);
            }
            Err(_) => {
                let _ = supervisor.await;
                return Err(AcpClientError::initialization_failed(
                    connection_id,
                    "ACP process ended before initialization completed",
                ));
            }
        };

        // Filed before the bounds are read, so the snapshot this returns
        // already covers it: a host that subscribes from `latest_sequence + 1`
        // has been told the connection is usable, and one that replays from
        // zero sees the same first event rather than a stream that starts
        // mid-conversation.
        journal.append(
            None,
            None,
            AcpClientEvent::ConnectionState {
                state: AcpConnectionState::Ready,
            },
        );
        // MCP-over-ACP wins over the stdio bridge (`granted`).
        let mcp_acp = serves_mcp_acp && initialized.capabilities.mcp_acp;
        let (earliest_sequence, latest_sequence) = journal.bounds();
        let snapshot = AcpConnectionSnapshot {
            contract_version: engagement.map(|contract| contract.binding.version),
            connection_id,
            generation,
            state: AcpConnectionState::Ready,
            agent_info: initialized.agent_info,
            capabilities: Some(initialized.capabilities),
            attachments: Vec::new(),
            earliest_sequence,
            latest_sequence,
            settlement: None,
        };
        self.connections.lock().insert(
            connection_id,
            ConnectionHandle {
                snapshot: snapshot.clone(),
                stdio_peer: if mediated { None } else { peer_id.clone() },
                mcp_acp,
                mcp_server_name,
                mcp_channel,
                bot_forks,
                mail_watch: None,
                peer_id: peer_id.clone(),
                root,
                attachment_directories: HashMap::new(),
                viewed_repos: HashMap::new(),
                commands: commands_tx,
                journal,
                shutdown: Some(shutdown_tx),
                supervisor: Some(supervisor),
            },
        );
        // Register after insertion so the watcher sees this connection's journal.
        // Mediated workflow connections have no attended peer inbox.
        if !mediated
            && let Some(peer) = peer_id.as_deref()
            && let Some(host) = mcp_host
        {
            let watch = host.watch_peer(peer);
            if let Some(connection) = self.connections.lock().get_mut(&connection_id) {
                connection.mail_watch = watch;
            }
        }
        let _ = registered_tx.send(());

        Ok(snapshot)
    }

    pub async fn reconnect(
        &self,
        config: &EgoAcpConfig,
        request: AcpReconnectRequest,
    ) -> Result<AcpConnectionSnapshot, AcpClientError> {
        self.reconnect_with_peer(config, request, None).await
    }

    pub async fn reconnect_with_peer(
        &self,
        config: &EgoAcpConfig,
        request: AcpReconnectRequest,
        peer_id: Option<String>,
    ) -> Result<AcpConnectionSnapshot, AcpClientError> {
        self.snapshot(request.connection_id)?;
        if let Some(peer_id) = peer_id.as_deref() {
            validate_peer_id(peer_id)?;
        }
        // Validate the replacement BEFORE giving up the working connection.
        // Every input check lives inside `connect`, so disconnecting first meant
        // a renamed root or a moved binary destroyed the live connection, every
        // attachment on it and every running turn, and then answered
        // `invalid_input`. There is no rollback and the old id is gone, so a
        // request that could never have succeeded left the caller with nothing.
        let executable = canonical_executable(&config.executable).await?;
        let root = canonical_root(&request.root).await?;
        launch_spec(
            &EgoAcpConfig {
                executable,
                profile: config.profile.clone(),
                master_prompt: config.master_prompt.clone(),
                ai_chat: config.ai_chat,
            },
            &root,
        )?;

        self.disconnect(request.connection_id).await?;
        self.connect_within_with_peer(
            super::AcpLaunch::Ego(config),
            AcpConnectRequest { root, env: None },
            INITIALIZE_TIMEOUT,
            peer_id,
            None,
            None,
        )
        .await
    }

    /// Open a durable session on a live connection.
    ///
    /// The authority is supplied here rather than remembered, because a session
    /// created against a wider authority than the caller currently holds is a
    /// privilege the caller was never granted.
    pub async fn new_session(
        &self,
        connection_id: AcpConnectionId,
        authority: AcpSessionAuthority,
    ) -> Result<AcpAttachmentSnapshot, AcpClientError> {
        let authority = self.granted(connection_id, authority, false);
        self.dispatch(connection_id, |reply| Command::NewSession {
            authority,
            profiles: None,
            reply,
        })
        .await
    }

    /// Apply a repository selection only with a machine ceiling. Ego owns the
    /// policy merge; this host supplies names, never policy values.
    pub async fn new_session_for_repo(
        &self,
        connection_id: AcpConnectionId,
        authority: AcpSessionAuthority,
        machine_profile: &str,
    ) -> Result<AcpAttachmentSnapshot, AcpClientError> {
        let cwd = canonical_root(&authority.cwd).await?;
        let repo = tokio::task::spawn_blocking(move || {
            crate::config::load_repo_local_config_from_path(&cwd)
        })
        .await
        .map_err(|error| {
            AcpClientError::invalid_input(format!("cannot read repo profile: {error}"))
        })?;
        let Some(profile) = repo.and_then(|config| config.ego_profile) else {
            return self.new_session(connection_id, authority).await;
        };
        if machine_profile.is_empty() {
            return Err(AcpClientError::invalid_input(
                "a repository ego_profile requires an explicit machine ego profile in Settings",
            ));
        }
        let profiles = serde_json::json!({"profile": profile, "ceilingProfile": machine_profile});
        let authority = self.granted(connection_id, authority, false);
        self.dispatch(connection_id, |reply| Command::NewSession {
            authority,
            profiles: Some(profiles),
            reply,
        })
        .await
    }

    /// Open a session with no host tools, for a turn nobody is watching.
    ///
    /// The only difference from [`new_session`](Self::new_session) is what the
    /// session may reach. Every attended session is given TUICommander's own
    /// MCP server, which is how ego drives terminals and repositories; granting
    /// that to a turn with no one at the keyboard to approve a single call is
    /// an authority nobody asked for. So the list is emptied here rather than
    /// filled by `granted`, and it is emptied rather than left to the caller:
    /// a caller that could choose would be a caller that could choose wrong.
    ///
    /// Ego's own tools are still ego's to offer. `acp::oneshot` refuses each
    /// one as it is asked for.
    pub async fn new_unattended_session(
        &self,
        connection_id: AcpConnectionId,
        authority: AcpSessionAuthority,
    ) -> Result<AcpAttachmentSnapshot, AcpClientError> {
        let authority = unattended(authority);
        self.dispatch(connection_id, |reply| Command::NewSession {
            authority,
            profiles: None,
            reply,
        })
        .await
    }

    /// Attach this connection to a session ego already owns.
    ///
    /// The returned attachment names the session that is now attached, which
    /// for a fork is not the one that was asked for.
    pub async fn attach(
        &self,
        connection_id: AcpConnectionId,
        kind: AcpAttachKind,
        session_id: acp::SessionId,
        authority: AcpSessionAuthority,
    ) -> Result<AcpAttachmentSnapshot, AcpClientError> {
        self.attach_at_message(connection_id, kind, session_id, authority, None)
            .await
    }

    pub async fn attach_at_message(
        &self,
        connection_id: AcpConnectionId,
        kind: AcpAttachKind,
        session_id: acp::SessionId,
        authority: AcpSessionAuthority,
        at_message_id: Option<String>,
    ) -> Result<AcpAttachmentSnapshot, AcpClientError> {
        let authority = self.granted(
            connection_id,
            authority,
            matches!(kind, AcpAttachKind::Fork),
        );
        self.dispatch(connection_id, |reply| Command::Attach {
            at_message_id,
            accepted_prompts: AcceptedPrompts::default(),
            kind,
            session_id,
            authority,
            reply,
        })
        .await
    }

    /// Resume a session whose accepted prompts the caller saved. The agent remembers
    /// them across its restart, so a retry of one opens no turn.
    pub(crate) async fn resume_with_accepted(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        authority: AcpSessionAuthority,
        accepted_prompts: AcceptedPrompts,
    ) -> Result<AcpAttachmentSnapshot, AcpClientError> {
        let authority = self.granted(connection_id, authority, false);
        self.dispatch(connection_id, |reply| Command::Attach {
            at_message_id: None,
            accepted_prompts,
            kind: AcpAttachKind::Resume,
            session_id,
            authority,
            reply,
        })
        .await
    }

    pub async fn detach(
        &self,
        connection_id: AcpConnectionId,
        kind: AcpDetachKind,
        session_id: acp::SessionId,
    ) -> Result<(), AcpClientError> {
        let attachment_id = session_id.to_string();
        self.dispatch(connection_id, |reply| Command::Detach {
            kind,
            session_id,
            reply,
        })
        .await?;
        let mut connections = self.connections.lock();
        if let Some(connection) = connections.get_mut(&connection_id) {
            connection.viewed_repos.remove(&attachment_id);
            if let Some((data_dir, key)) = connection.attachment_directories.remove(&attachment_id)
            {
                crate::attachments::cleanup_session(&data_dir, "acp", &key);
            }
        }
        Ok(())
    }

    pub async fn list_sessions(
        &self,
        connection_id: AcpConnectionId,
        request: acp::ListSessionsRequest,
    ) -> Result<acp::ListSessionsResponse, AcpClientError> {
        self.dispatch(connection_id, |reply| Command::ListSessions {
            request,
            reply,
        })
        .await
    }

    /// The picker needs the complete ancestry before it can order paginated rows.
    pub async fn list_sessions_for_display(
        &self,
        connection_id: AcpConnectionId,
        mut request: acp::ListSessionsRequest,
    ) -> Result<acp::ListSessionsResponse, AcpClientError> {
        let mut response = self.list_sessions(connection_id, request.clone()).await?;
        while let Some(cursor) = response.next_cursor.take() {
            request.cursor = Some(cursor);
            let page = self.list_sessions(connection_id, request.clone()).await?;
            response.sessions.extend(page.sessions);
            response.next_cursor = page.next_cursor;
        }
        response.sessions = super::session_tree(response.sessions);
        Ok(response)
    }

    /// The visible chat publishes its effective pin-or-viewed repository, not a scope.
    pub fn set_viewed_repo(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        viewed_repo: Option<String>,
    ) -> Result<(), AcpClientError> {
        let mut connections = self.connections.lock();
        let connection = connections
            .get_mut(&connection_id)
            .ok_or_else(|| AcpClientError::invalid_input("ACP connection is not attached"))?;
        if !connection
            .snapshot
            .attachments
            .iter()
            .any(|attachment| attachment.session_id == session_id)
        {
            return Err(AcpClientError::invalid_input("ACP session is not attached"));
        }
        let key = session_id.to_string();
        if let Some(repo) = viewed_repo {
            connection.viewed_repos.insert(key, repo);
        } else {
            connection.viewed_repos.remove(&key);
        }
        Ok(())
    }

    pub fn viewed_repo(
        &self,
        connection_id: AcpConnectionId,
        session_id: &acp::SessionId,
    ) -> Option<String> {
        self.connections
            .lock()
            .get(&connection_id)?
            .viewed_repos
            .get(&session_id.to_string())
            .cloned()
    }

    /// Start a turn and get back its id, not its outcome.
    ///
    /// The outcome is an event, because a turn outlives the call that started
    /// it and more than one reader needs to know how it ended.
    /// [`prompt`](Self::prompt) with the repository on screen as a hint for
    /// this turn only, as `_meta.it.straus.tuicommander/viewedRepo`. The session's cwd is
    /// untouched: the hint names what a person is looking at, never what ego
    /// may reach.
    pub async fn prompt_with_context(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        prompt: Vec<acp::ContentBlock>,
        viewed_repo: Option<String>,
    ) -> Result<AcpTurnId, AcpClientError> {
        self.prompt_submission(connection_id, session_id, prompt, viewed_repo, None)
            .await
    }

    /// [`prompt_with_context`](Self::prompt_with_context) for one submission
    /// a person may retry.
    ///
    /// A retry of the same submission passes the `idempotency_key` it was
    /// first sent with, so the agent answers the same `messageId` and inserts
    /// nothing twice. `None` mints a fresh key.
    pub async fn prompt_submission(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        prompt: Vec<acp::ContentBlock>,
        viewed_repo: Option<String>,
        idempotency_key: Option<String>,
    ) -> Result<AcpTurnId, AcpClientError> {
        let meta = viewed_repo.map(|path| {
            let mut meta = acp::Meta::new();
            meta.insert(VIEWED_REPO_META_KEY.to_owned(), path.into());
            meta
        });
        self.dispatch_prompt(
            connection_id,
            session_id,
            prompt,
            meta,
            idempotency_key,
            None,
        )
        .await
    }

    pub async fn choose_suggested_reply(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        prompt: Vec<acp::ContentBlock>,
        viewed_repo: Option<String>,
        suggestion: super::AcpSuggestedReply,
    ) -> Result<AcpTurnId, AcpClientError> {
        let meta = viewed_repo.map(|path| {
            let mut meta = acp::Meta::new();
            meta.insert(VIEWED_REPO_META_KEY.to_owned(), path.into());
            meta
        });
        self.dispatch_prompt(
            connection_id,
            session_id,
            prompt,
            meta,
            None,
            Some(suggestion),
        )
        .await
    }

    async fn dispatch_prompt(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        prompt: Vec<acp::ContentBlock>,
        meta: Option<acp::Meta>,
        idempotency_key: Option<String>,
        suggestion: Option<super::AcpSuggestedReply>,
    ) -> Result<AcpTurnId, AcpClientError> {
        self.dispatch(connection_id, |reply| Command::Prompt {
            session_id,
            prompt,
            meta,
            idempotency_key,
            after_cancel: None,
            suggestion,
            reply,
        })
        .await
    }

    /// Reactions are stored by native session ID, so that ID owns their order.
    pub(crate) fn message_action_lock(&self, session: &str) -> Arc<AsyncMutex<()>> {
        let mut locks = self.message_action_locks.lock();
        locks.retain(|_, lock| lock.strong_count() > 0);
        locks
            .get(session)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| {
                let lock = Arc::new(AsyncMutex::new(()));
                locks.insert(session.to_owned(), Arc::downgrade(&lock));
                lock
            })
    }

    pub async fn prompt(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        prompt: Vec<acp::ContentBlock>,
    ) -> Result<AcpTurnId, AcpClientError> {
        self.prompt_with_context(connection_id, session_id, prompt, None)
            .await
    }

    /// Ask the running turn to stop. It settles on its own response.
    pub async fn cancel(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
    ) -> Result<(), AcpClientError> {
        self.dispatch(connection_id, |reply| Command::Cancel {
            session_id,
            expected_turn: None,
            require_running: false,
            reply,
        })
        .await
    }

    /// A delayed external Stop must never cancel a replacement turn.
    pub(crate) async fn cancel_turn(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        turn: AcpTurnId,
    ) -> Result<(), AcpClientError> {
        self.dispatch(connection_id, |reply| Command::Cancel {
            session_id,
            expected_turn: Some(turn),
            require_running: false,
            reply,
        })
        .await
    }

    /// Stop one tool call that advertised `capabilities.cancel` (ACP v2).
    pub async fn cancel_tool_call(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        tool_call_id: String,
    ) -> Result<(), AcpClientError> {
        self.dispatch(connection_id, |reply| Command::CancelToolCall {
            session_id,
            tool_call_id,
            reply,
        })
        .await
    }

    /// Set one config option and take the full set back.
    ///
    /// The whole set is the answer because it is what the agent sent: setting
    /// one option can change what the others offer, and a client that returned
    /// only the one it set would leave a host rendering a stale list.
    pub async fn set_config_option(
        &self,
        connection_id: AcpConnectionId,
        request: acp::SetSessionConfigOptionRequest,
    ) -> Result<Vec<acp::SessionConfigOption>, AcpClientError> {
        self.dispatch(connection_id, |reply| Command::SetConfigOption {
            request,
            reply,
        })
        .await
    }

    /// Ask ego to hold this session at the next boundary.
    ///
    /// `pending` is not a failure: it means the request is recorded and the
    /// turn has not reached a boundary yet. Only `paused` says nothing more
    /// runs.
    pub async fn pause_turn(
        &self,
        connection_id: AcpConnectionId,
        request: EgoHoldRequest,
    ) -> Result<EgoHoldResponse, AcpClientError> {
        self.dispatch(connection_id, |reply| Command::Hold {
            release: false,
            request,
            reply,
        })
        .await
    }

    /// Release a hold. Not `session/resume`, which attaches a session.
    ///
    /// While the pause is still pending the answer is `pending`: the actor
    /// sends the resume at the boundary and reports a failure on the stream.
    pub async fn resume_turn(
        &self,
        connection_id: AcpConnectionId,
        request: EgoHoldRequest,
    ) -> Result<EgoHoldResponse, AcpClientError> {
        self.dispatch(connection_id, |reply| Command::Hold {
            release: true,
            request,
            reply,
        })
        .await
    }

    /// Wake the already-running turn's provider backoff.
    pub async fn retry_provider(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
    ) -> Result<super::EgoRetryResponse, AcpClientError> {
        self.dispatch(connection_id, |reply| Command::RetryProvider {
            session_id,
            reply,
        })
        .await
    }

    /// Compact a session with the extension of the agent, or with the `/compact` command
    /// that the session announces.
    ///
    /// The publication of an extension receipt is the part that matters: a target that may
    /// have been published is never retried as a new compaction, because that
    /// risks a second successor for one source.
    pub async fn compact(
        &self,
        connection_id: AcpConnectionId,
        request: EgoCompactRequest,
    ) -> Result<super::AcpCompactReceipt, AcpClientError> {
        self.dispatch(connection_id, |reply| Command::Compact { request, reply })
            .await
    }

    /// Give a person's decision to the permission request that is waiting on it.
    pub async fn respond_permission(
        &self,
        connection_id: AcpConnectionId,
        request_id: AcpHostRequestId,
        outcome: acp::RequestPermissionOutcome,
    ) -> Result<AcpInteractionSettlement, AcpClientError> {
        self.respond_permission_from(connection_id, request_id, outcome, None)
            .await
    }

    pub async fn respond_permission_from(
        &self,
        connection_id: AcpConnectionId,
        request_id: AcpHostRequestId,
        outcome: acp::RequestPermissionOutcome,
        source: Option<super::AcpAnswerSource>,
    ) -> Result<AcpInteractionSettlement, AcpClientError> {
        self.dispatch(connection_id, |reply| Command::Respond {
            request_id,
            answer: Answer::Permission(outcome),
            source,
            reply,
        })
        .await
    }

    /// Give a person's decision to the elicitation that is waiting on it.
    pub async fn respond_elicitation(
        &self,
        connection_id: AcpConnectionId,
        request_id: AcpHostRequestId,
        action: acp::ElicitationAction,
    ) -> Result<AcpInteractionSettlement, AcpClientError> {
        self.respond_elicitation_from(connection_id, request_id, action, None)
            .await
    }

    pub async fn respond_elicitation_from(
        &self,
        connection_id: AcpConnectionId,
        request_id: AcpHostRequestId,
        action: acp::ElicitationAction,
        source: Option<super::AcpAnswerSource>,
    ) -> Result<AcpInteractionSettlement, AcpClientError> {
        self.dispatch(connection_id, |reply| Command::Respond {
            request_id,
            answer: Answer::Elicitation(action),
            source,
            reply,
        })
        .await
    }

    /// Every request this connection is waiting on a person for, in the order
    /// the agent asked.
    pub async fn pending_interactions(
        &self,
        connection_id: AcpConnectionId,
    ) -> Result<Vec<AcpPendingInteraction>, AcpClientError> {
        self.dispatch(connection_id, |reply| Command::PendingInteractions {
            reply,
        })
        .await
    }

    /// Read what happened on a connection, from `from` onwards.
    ///
    /// Works on a settled connection too: what it recorded is still true, and a
    /// host that reconnects to read the end of a turn should not be told the
    /// connection is gone before it has seen how the turn ended.
    pub fn subscribe(
        &self,
        connection_id: AcpConnectionId,
        from: u64,
    ) -> Result<AcpEventStream, AcpClientError> {
        self.journal(connection_id)?.subscribe(from)
    }

    /// One bounded page of what a connection recorded, from `from` onwards.
    ///
    /// The socketless counterpart of [`Self::subscribe`], with the same cursor
    /// and the same gap.
    pub fn page(
        &self,
        connection_id: AcpConnectionId,
        from: u64,
        limit: Option<usize>,
        max_bytes: Option<usize>,
    ) -> Result<AcpEventPage, AcpClientError> {
        self.journal(connection_id)?.page(from, limit, max_bytes)
    }

    fn journal(
        &self,
        connection_id: AcpConnectionId,
    ) -> Result<Arc<AcpEventJournal>, AcpClientError> {
        let connections = self.connections.lock();
        let connection = connections
            .get(&connection_id)
            .ok_or_else(|| AcpClientError::not_found(connection_id))?;
        Ok(Arc::clone(&connection.journal))
    }

    #[cfg(test)]
    pub(crate) fn test_peer_journal(&self, peer: &str) -> Arc<AcpEventJournal> {
        self.test_peer_journal_at(peer, crate::test_support::test_temp_root())
    }

    #[cfg(test)]
    pub(crate) fn test_peer_journal_at(&self, peer: &str, root: PathBuf) -> Arc<AcpEventJournal> {
        let id = AcpConnectionId::new();
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let journal = Arc::new(AcpEventJournal::new(id, generation, self.notices.clone()));
        let (commands, _) = mpsc::channel(1);
        self.connections.lock().insert(
            id,
            ConnectionHandle {
                snapshot: AcpConnectionSnapshot {
                    contract_version: None,
                    connection_id: id,
                    generation,
                    state: AcpConnectionState::Ready,
                    agent_info: None,
                    capabilities: None,
                    attachments: vec![],
                    earliest_sequence: 1,
                    latest_sequence: 0,
                    settlement: None,
                },
                peer_id: Some(peer.into()),
                stdio_peer: None,
                mcp_acp: false,
                mcp_server_name: super::TUICOMMANDER_MCP_SERVER_NAME,
                mcp_channel: None,
                bot_forks: None,
                mail_watch: None,
                root,
                attachment_directories: HashMap::new(),
                viewed_repos: HashMap::new(),
                commands,
                journal: journal.clone(),
                shutdown: None,
                supervisor: None,
            },
        );
        journal
    }

    /// Latest connected AI Chat wins only when Telegram has no explicit owner.
    pub(crate) fn latest_live_peer(&self, peers: &[String]) -> Option<String> {
        self.connections
            .lock()
            .values()
            .filter(|connection| {
                connection.snapshot.settlement.is_none()
                    && connection.snapshot.state == AcpConnectionState::Ready
                    && connection
                        .peer_id
                        .as_ref()
                        .is_some_and(|peer| peers.contains(peer))
            })
            .max_by_key(|connection| connection.snapshot.generation)
            .and_then(|connection| connection.peer_id.clone())
    }

    /// Observe only events accepted after this call for the peer's current connection.
    pub(crate) fn subscribe_peer_tail(&self, peer: &str) -> Option<(AcpEventStream, bool)> {
        let connections = self.connections.lock();
        let connection = connections
            .values()
            .filter(|connection| {
                connection.peer_id.as_deref() == Some(peer)
                    && connection.snapshot.settlement.is_none()
            })
            .max_by_key(|connection| connection.snapshot.generation)?;
        let (_, latest) = connection.journal.bounds();
        let idle = connection
            .snapshot
            .attachments
            .iter()
            .all(|attachment| attachment.active_turn.is_none());
        Some((
            connection
                .journal
                .subscribe(latest.saturating_add(1))
                .ok()?,
            idle,
        ))
    }

    /// Hand one command to a connection's actor and wait for its answer.
    ///
    /// A connection this manager never had and one that has settled are
    /// different answers on purpose: the first is a caller naming something
    /// that does not exist, the second is a caller holding an id that was real
    /// and no longer is, and only the second means "make a new connection".
    async fn dispatch<T>(
        &self,
        connection_id: AcpConnectionId,
        command: impl FnOnce(oneshot::Sender<Result<T, AcpClientError>>) -> Command,
    ) -> Result<T, AcpClientError> {
        let commands = {
            let connections = self.connections.lock();
            let connection = connections
                .get(&connection_id)
                .ok_or_else(|| AcpClientError::not_found(connection_id))?;
            if connection.snapshot.settlement.is_some() {
                return Err(AcpClientError::transport_closed(connection_id));
            }
            connection.commands.clone()
        };

        let (reply, answer) = oneshot::channel();
        // Both failures below mean the actor is gone: the connection settled
        // between the check above and now, which is exactly the race the
        // settled state describes rather than a failure of the operation.
        commands
            .send(command(reply))
            .await
            .map_err(|_| AcpClientError::transport_closed(connection_id))?;
        answer
            .await
            .map_err(|_| AcpClientError::transport_closed(connection_id))?
    }

    /// Process-owned turns still need power when no WebView can report busy.
    pub(crate) fn has_active_work(&self) -> bool {
        self.connections.lock().values().any(|connection| {
            connection.snapshot.settlement.is_none()
                && connection.snapshot.attachments.iter().any(|attachment| {
                    attachment
                        .active_turn
                        .as_ref()
                        .is_some_and(|turn| turn.state != AcpTurnState::Settled)
                        || !attachment.activity.children.is_empty()
                })
        })
    }

    pub fn snapshot(
        &self,
        connection_id: AcpConnectionId,
    ) -> Result<AcpConnectionSnapshot, AcpClientError> {
        self.connections
            .lock()
            .get(&connection_id)
            .map(|connection| {
                // Read from the journal rather than from a copy kept in step
                // with it: the bounds move with every event, and a copy would
                // have to be republished on each one just to stay true.
                let (earliest, latest) = connection.journal.bounds();
                let mut capabilities = connection.snapshot.capabilities.clone();
                if let Some(capabilities) = &mut capabilities {
                    capabilities.mcp_missing_session_id = connection
                        .mcp_channel
                        .as_ref()
                        .is_some_and(|channel| channel.missing_session_id());
                }
                AcpConnectionSnapshot {
                    capabilities,
                    earliest_sequence: earliest,
                    latest_sequence: latest,
                    ..connection.snapshot.clone()
                }
            })
            .ok_or_else(|| AcpClientError::not_found(connection_id))
    }

    /// Checkout ownership includes idle attached conversations, not just active turns.
    pub(crate) fn checkout_session_paths(&self) -> Vec<PathBuf> {
        self.connections
            .lock()
            .values()
            .filter(|connection| connection.snapshot.settlement.is_none())
            .flat_map(|connection| &connection.snapshot.attachments)
            .filter(|attachment| {
                !matches!(
                    attachment.state,
                    super::AcpAttachmentState::Closed | super::AcpAttachmentState::Detached
                )
            })
            .map(|attachment| attachment.cwd.clone())
            .collect()
    }

    /// Live, host-managed chat connections, shared by docked and detached views.
    pub(crate) fn chat_snapshots(&self) -> Vec<AcpConnectionSnapshot> {
        self.connections
            .lock()
            .values()
            .filter(|connection| {
                connection.peer_id.is_some() && connection.snapshot.settlement.is_none()
            })
            .map(|connection| connection.snapshot.clone())
            .collect()
    }

    /// The peer that owns this attached conversation; none for a fork of a bot's conversation,
    /// where a message of the user answers nothing that the bot asked.
    pub(crate) fn conversation_peer(
        &self,
        id: AcpConnectionId,
        session: &acp::SessionId,
    ) -> Option<String> {
        self.connections
            .lock()
            .get(&id)
            .filter(|connection| {
                connection
                    .own_attachments()
                    .any(|attachment| &attachment.session_id == session)
            })
            .and_then(|connection| connection.peer_id.clone())
    }

    /// Whether `session` is a fork of the bot's conversation on this connection.
    pub(crate) fn is_bot_fork(&self, id: AcpConnectionId, session: &acp::SessionId) -> bool {
        self.connections
            .lock()
            .get(&id)
            .is_some_and(|connection| connection.is_bot_fork(session))
    }

    /// Resolve only live ACP connections. A settled connection must never
    /// route a blocked report to a conversation that no longer has a seat.
    pub fn peer_conversation(&self, peer_id: &str) -> Option<(PathBuf, acp::SessionId)> {
        self.connections
            .lock()
            .values()
            .filter(|connection| {
                connection.peer_id.as_deref() == Some(peer_id)
                    && connection.snapshot.settlement.is_none()
                    && !connection.snapshot.attachments.is_empty()
            })
            .max_by_key(|connection| connection.snapshot.generation)
            .and_then(|connection| {
                connection
                    .own_attachments()
                    .rev()
                    .find(|attachment| attachment.active_turn.is_some())
                    .or_else(|| connection.own_attachments().next_back())
                    .map(|attachment| (connection.root.clone(), attachment.session_id.clone()))
            })
    }

    /// What the connection's mail watcher sees before it reads unread mail:
    /// the peer's newest live conversation and every turn on it.
    pub fn wake_ticket(&self, peer_id: &str) -> Option<AcpWakeTicket> {
        self.connections
            .lock()
            .iter()
            .filter(|(_, connection)| {
                connection.peer_id.as_deref() == Some(peer_id)
                    && connection.snapshot.settlement.is_none()
            })
            .max_by_key(|(_, connection)| connection.snapshot.generation)
            .and_then(|(connection_id, connection)| {
                Some(AcpWakeTicket {
                    connection_id: *connection_id,
                    session_id: connection.own_attachments().next_back()?.session_id.clone(),
                    observed: TurnMarks::of(connection.own_attachments()),
                })
            })
    }

    /// Start a turn carrying `notice` in the ticket's conversation, only when
    /// no turn is running on its connection and no turn moved since the
    /// ticket. The connection's mail watcher rechecks unread mail when a turn settles.
    pub async fn wake_idle_peer(
        &self,
        ticket: Option<AcpWakeTicket>,
        notice: &str,
    ) -> Result<Option<AcpTurnId>, AcpClientError> {
        // No live conversation when the mail watcher looked: nothing to wake.
        let Some(ticket) = ticket else {
            return Ok(None);
        };
        let notice = acp::ContentBlock::Text(acp::TextContent::new(notice));
        // Admission belongs to the actor: a snapshot can still look idle
        // while an owner prompt or another mail watcher's wake is in its mailbox,
        // and a turn that settled after the unread check may have read the mail.
        self.dispatch(ticket.connection_id, |reply| Command::WakeIdle {
            session_id: ticket.session_id,
            prompt: vec![notice],
            observed: ticket.observed,
            reply,
        })
        .await
    }

    /// Interrupt the only running attachment of a live peer. Unlike a normal
    /// busy prompt, the replacement cannot be queued behind the original turn.
    pub(crate) async fn interrupt_peer_turn(
        &self,
        peer: &str,
        message_id: &str,
        text: &str,
    ) -> Result<(), &'static str> {
        let connection = self
            .live_connection_for_peer(peer)
            .ok_or("recipient_exited")?;
        let snapshot = self.snapshot(connection).map_err(|_| "recipient_exited")?;
        let mut active = snapshot.attachments.iter().filter_map(|attachment| {
            let turn = attachment.active_turn.as_ref()?;
            if self.is_bot_fork(connection, &attachment.session_id) {
                return None;
            }
            (turn.state != AcpTurnState::Settled).then_some((attachment, turn))
        });
        let (attachment, turn) = active.next().ok_or("no_active_acp_turn")?;
        if active.next().is_some() || turn.state != AcpTurnState::Running {
            return Err("ambiguous_or_unavailable_acp_turn");
        }
        self.replace_turn(
            connection,
            attachment.session_id.clone(),
            turn.turn_id,
            vec![acp::ContentBlock::Text(acp::TextContent::new(text))],
            None,
            Some(message_id.to_owned()),
        )
        .await
        .map(|_| ())
    }

    /// The composer targets the turn it displayed, never a later turn.
    pub async fn steer_submission(
        &self,
        connection_id: AcpConnectionId,
        session_id: acp::SessionId,
        turn_id: AcpTurnId,
        prompt: Vec<acp::ContentBlock>,
        viewed_repo: Option<String>,
        idempotency_key: Option<String>,
    ) -> Result<AcpTurnId, AcpClientError> {
        let meta = viewed_repo.map(|path| {
            let mut meta = acp::Meta::new();
            meta.insert(VIEWED_REPO_META_KEY.to_owned(), path.into());
            meta
        });
        self.replace_turn(
            connection_id,
            session_id,
            turn_id,
            prompt,
            meta,
            idempotency_key,
        )
        .await
        .map_err(|reason| AcpClientError::invalid_input(steer_refusal(reason)))
    }

    async fn replace_turn(
        &self,
        connection: AcpConnectionId,
        session_id: acp::SessionId,
        turn_id: AcpTurnId,
        prompt: Vec<acp::ContentBlock>,
        meta: Option<acp::Meta>,
        idempotency_key: Option<String>,
    ) -> Result<AcpTurnId, &'static str> {
        let snapshot = self.snapshot(connection).map_err(|_| "recipient_exited")?;
        let mut events = self
            .subscribe(connection, snapshot.latest_sequence.saturating_add(1))
            .map_err(|_| "acp_event_stream_unavailable")?;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            // An urgent send must own the cancellation, not borrow an idle
            // receipt from another send or an already-issued Stop.
            self.dispatch(connection, |reply| Command::Cancel {
                session_id: session_id.clone(),
                expected_turn: Some(turn_id),
                require_running: true,
                reply,
            })
            .await
            .map_err(|_| "acp_cancel_refused")?;
            while let Some(Ok(row)) = events.recv().await {
                if row.session_id.as_ref() != Some(&session_id) || row.turn_id != Some(turn_id) {
                    continue;
                }
                match row.event {
                    AcpClientEvent::TurnSettled {
                        stop_reason: acp::StopReason::Cancelled,
                        ..
                    } => return Ok(()),
                    AcpClientEvent::TurnSettled { .. } | AcpClientEvent::TurnFailed { .. } => {
                        return Err("acp_turn_not_cancelled");
                    }
                    _ => {}
                }
            }
            Err("acp_event_stream_closed")
        })
        .await
        .map_err(|_| "acp_cancel_timeout")??;
        self.dispatch(connection, |reply| Command::Prompt {
            session_id,
            prompt,
            meta,
            idempotency_key,
            after_cancel: Some(turn_id),
            suggestion: None,
            reply,
        })
        .await
        .map_err(|_| "acp_replacement_refused")
    }

    fn live_connection_for_peer(&self, peer_id: &str) -> Option<AcpConnectionId> {
        self.connections
            .lock()
            .iter()
            .filter(|(_, connection)| {
                connection.peer_id.as_deref() == Some(peer_id)
                    && connection.snapshot.settlement.is_none()
            })
            .max_by_key(|(_, connection)| connection.snapshot.generation)
            .map(|(connection_id, _)| *connection_id)
    }

    /// The newest connection snapshot of a managed peer.
    pub(crate) fn peer_snapshot(&self, peer_id: &str) -> Option<AcpConnectionSnapshot> {
        self.connections
            .lock()
            .values()
            .filter(|connection| connection.peer_id.as_deref() == Some(peer_id))
            .max_by_key(|connection| connection.snapshot.generation)
            .map(|connection| connection.snapshot.clone())
    }

    pub fn peer_root(&self, peer_id: &str) -> Option<PathBuf> {
        self.connections
            .lock()
            .values()
            .filter(|connection| {
                connection.peer_id.as_deref() == Some(peer_id)
                    && connection.snapshot.settlement.is_none()
            })
            .max_by_key(|connection| connection.snapshot.generation)
            .map(|connection| connection.root.clone())
    }

    /// Bind binary uploads to one attached conversation, including EOF cleanup.
    pub(crate) fn attachment_directory(
        &self,
        connection_id: AcpConnectionId,
        session_id: &str,
        data_dir: &Path,
    ) -> Result<PathBuf, String> {
        use sha2::{Digest, Sha256};
        let mut connections = self.connections.lock();
        let connection = connections
            .get_mut(&connection_id)
            .filter(|connection| connection.snapshot.settlement.is_none())
            .ok_or("ACP connection not found")?;
        if !connection
            .snapshot
            .attachments
            .iter()
            .any(|attachment| attachment.session_id.to_string() == session_id)
        {
            return Err("ACP session is not attached".into());
        }
        let key = format!(
            "{connection_id}-{}",
            hex::encode(Sha256::digest(session_id.as_bytes()))
        );
        let directory = crate::attachments::prepare_session_directory(data_dir, "acp", &key)?;
        connection
            .attachment_directories
            .insert(session_id.into(), (data_dir.into(), key));
        Ok(directory)
    }

    pub fn connection_root(&self, connection_id: AcpConnectionId) -> Option<PathBuf> {
        self.connections
            .lock()
            .get(&connection_id)
            .filter(|connection| connection.snapshot.settlement.is_none())
            .map(|connection| connection.root.clone())
    }

    /// End every connection, for the app quitting.
    ///
    /// The process exits without running the destructors that kill each ego's
    /// process group, so an ego left to them would outlive the app.
    /// Disconnected rather than killed: an agent stops its own commands when it
    /// can, and [`super::leftover`] ends those that it leaves running.
    /// The SDK ends an agent that does not exit; [`QUIT_LIMIT`] covers the rest.
    pub async fn shutdown_all(&self) {
        self.quitting.store(true, Ordering::Release);
        let ids = self.connection_ids();
        let supervisors: Vec<_> = {
            let connections = self.connections.lock();
            ids.iter()
                .filter_map(|id| connections.get(id)?.supervisor.as_ref())
                .map(JoinHandle::abort_handle)
                .collect()
        };
        let mut ended = std::pin::pin!(futures_util::future::join_all(
            ids.into_iter().map(|id| self.disconnect(id))
        ));
        if tokio::time::timeout(QUIT_LIMIT, &mut ended).await.is_err() {
            tracing::warn!(
                source = "acp",
                "Agents still running at the quit are killed"
            );
            for supervisor in supervisors {
                supervisor.abort();
            }
            ended.await;
        }
    }

    /// The app is quitting: a process that ends now did not fail.
    #[must_use]
    pub(crate) fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn connection_ids(&self) -> Vec<AcpConnectionId> {
        self.connections.lock().keys().copied().collect()
    }

    pub async fn disconnect(
        &self,
        connection_id: AcpConnectionId,
    ) -> Result<AcpConnectionSettlement, AcpClientError> {
        let (shutdown, supervisor, settled) = {
            let mut connections = self.connections.lock();
            let connection = connections
                .get_mut(&connection_id)
                .ok_or_else(|| AcpClientError::not_found(connection_id))?;
            if let Some(settlement) = connection.snapshot.settlement {
                (None, None, Some(settlement))
            } else {
                connection.snapshot.state = AcpConnectionState::Closing;
                (
                    connection.shutdown.take(),
                    connection.supervisor.take(),
                    None,
                )
            }
        };
        if let Some(settlement) = settled {
            return Ok(settlement);
        }

        let commands = supervisor
            .is_some()
            .then(|| super::leftover::Commands::of(connection_id));
        if let Some(shutdown) = shutdown {
            let _ = shutdown.send(());
        }
        if let Some(supervisor) = supervisor {
            let _ = supervisor.await;
            if let Some(commands) = commands {
                commands.end().await;
            }
        } else {
            // A concurrent disconnect owns the supervisor: wait for its settlement
            // instead of reporting a failure it did not have (review #135).
            for _ in 0..500 {
                if self.snapshot(connection_id)?.settlement.is_some() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }

        self.snapshot(connection_id)?.settlement.ok_or_else(|| {
            AcpClientError::initialization_failed(
                connection_id,
                "ACP supervisor ended without settling the connection",
            )
        })
    }

    pub async fn kill(
        &self,
        connection_id: AcpConnectionId,
    ) -> Result<AcpConnectionSettlement, AcpClientError> {
        let (shutdown, supervisor, generation, settled) = {
            let mut connections = self.connections.lock();
            let connection = connections
                .get_mut(&connection_id)
                .ok_or_else(|| AcpClientError::not_found(connection_id))?;
            (
                connection.shutdown.take(),
                connection.supervisor.take(),
                connection.snapshot.generation,
                connection.snapshot.settlement,
            )
        };
        if let Some(settlement) = settled {
            return Ok(settlement);
        }

        if let Some(supervisor) = supervisor {
            let commands = super::leftover::Commands::of(connection_id);
            supervisor.abort();
            let _ = supervisor.await;
            commands.end().await;
        } else {
            // A concurrent disconnect owns the join. Absence of the handle is
            // not evidence that its transport has stopped.
            for _ in 0..500 {
                if let Some(settlement) = self.snapshot(connection_id)?.settlement {
                    return Ok(settlement);
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            return Err(AcpClientError::initialization_failed(
                connection_id,
                "ACP shutdown owner has not settled the connection",
            ));
        }

        drop(shutdown);
        settle_connection(
            &self.connections,
            connection_id,
            generation,
            AcpConnectionSettlementReason::Killed,
        );
        self.snapshot(connection_id)?.settlement.ok_or_else(|| {
            AcpClientError::initialization_failed(connection_id, "ACP kill did not settle")
        })
    }
}

fn validate_peer_id(peer_id: &str) -> Result<(), AcpClientError> {
    if super::valid_peer_id(peer_id) {
        Ok(())
    } else {
        Err(AcpClientError::invalid_input(
            "ACP peer identity must be a canonical UUID",
        ))
    }
}

/// Hand one reverse request to the actor, or refuse it here if it cannot be.
///
/// A full queue is the one case this cannot do: the request is settled on the
/// spot with the answer that grants nothing, out of the order the agent asked
/// in. That is the honest trade — the alternative is an agent waiting forever
/// on a seat that was never taken.
fn queue_interaction(
    inbound: &mpsc::Sender<Inbound>,
    interaction: Interaction,
) -> Result<(), agent_client_protocol::Error> {
    if let Err(error) = inbound.try_send(Inbound::Interaction(Box::new(interaction))) {
        let Inbound::Interaction(interaction) = error.into_inner() else {
            unreachable!("the value returned is the one that was just sent");
        };
        interaction.refuse();
    }
    Ok(())
}

/// Every channel a supervisor is wired to, in the order it uses them.
///
/// They travel together because they are one handshake: the supervisor reports
/// initialization, waits to be registered, then serves commands until told to
/// stop. Passing them separately said nothing extra and only made the call
/// site a list of look-alike channels.
struct SupervisorWiring {
    initialized: oneshot::Sender<Result<InitializedConnection, AcpClientError>>,
    registered: oneshot::Receiver<()>,
    commands: mpsc::Receiver<Command>,
    /// Both halves of the inbound channel: the sender belongs to the SDK
    /// dispatch callbacks, which are registered here rather than by the caller.
    inbound: mpsc::Sender<Inbound>,
    updates: mpsc::Receiver<Inbound>,
    shutdown: oneshot::Receiver<()>,
    journal: Arc<AcpEventJournal>,
    /// `tuicommander` over MCP-over-ACP, when a host serves MCP at all.
    mcp_channel: Option<Arc<AcpMcpChannel>>,
    system_prompt: Option<acp::SystemPrompt>,
    program: Option<crate::acp_chat::ChatAgent>,
    bot_forks: Option<Arc<BotForks>>,
    bot_permission: Option<(String, String)>,
}

/// The supervisor owns cleanup even when calls still hold their own channel clones.
struct CloseMcpChannel(Option<Arc<AcpMcpChannel>>);

impl Drop for CloseMcpChannel {
    fn drop(&mut self) {
        if let Some(channel) = &self.0 {
            channel.close();
        }
    }
}

async fn supervise_connection(
    connection_id: AcpConnectionId,
    generation: u64,
    agent: AcpAgent,
    initialize_timeout: std::time::Duration,
    wiring: SupervisorWiring,
    connections: Arc<Mutex<HashMap<AcpConnectionId, ConnectionHandle>>>,
) {
    let SupervisorWiring {
        initialized,
        registered,
        mut commands,
        inbound,
        mut updates,
        shutdown,
        journal,
        mcp_channel,
        system_prompt,
        program,
        bot_forks,
        bot_permission,
    } = wiring;
    let mcp_cleanup = CloseMcpChannel(mcp_channel.clone());
    let ready = Arc::new(AtomicBool::new(false));
    let closure_ready = Arc::clone(&ready);
    let actor_connections = Arc::clone(&connections);
    // One sender per callback, one channel for all of them: updates and the
    // requests the agent is waiting on arrive interleaved on the wire, and the
    // order between them is the record. Two channels would let a permission
    // request overtake the update that explains why it was asked.
    let updates_in = inbound.clone();
    let permissions_in = inbound.clone();
    let elicitations_in = inbound;
    let (mcp_messages, mcp_notifications, mcp_ready) = (
        mcp_channel.clone(),
        mcp_channel.clone(),
        mcp_channel.clone(),
    );
    let outcome = Client
        .v2()
        // Deliberately short, because it holds the SDK's dispatch loop: the
        // update is handed to the actor and nothing else happens here.
        .on_receive_notification(
            async move |notification: acp::UpdateSessionNotification, _connection| {
                updates_in
                    .try_send(Inbound::Update(Box::new(notification)))
                    .map_err(|error| {
                        // Never a silent drop. A host that renders a turn with
                        // a hole in it is confidently wrong about what the
                        // agent said, which is worse than a connection that
                        // failed.
                        agent_client_protocol::Error::internal_error()
                            .data(format!("ACP update queue: {error}"))
                    })
            },
            agent_client_protocol::on_receive_notification!(),
        )
        // The responder is handed to the actor rather than answered here: a
        // person decides this, and holding the dispatch loop until they do
        // would stop every other message on the connection — including the
        // updates that say what the agent is asking about.
        .on_receive_request(
            async move |request: acp::RequestPermissionRequest,
                        responder: Responder<acp::RequestPermissionResponse>,
                        _connection| {
                queue_interaction(
                    &permissions_in,
                    Interaction::Permission {
                        request: Box::new(request),
                        responder,
                    },
                )
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |request: acp::CreateElicitationRequest,
                        responder: Responder<acp::CreateElicitationResponse>,
                        _connection| {
                queue_interaction(
                    &elicitations_in,
                    Interaction::Elicitation {
                        request: Box::new(request),
                        responder,
                    },
                )
            },
            agent_client_protocol::on_receive_request!(),
        )
        // MCP-over-ACP. Answered here rather than by the actor, because none
        // of it touches attachment state: it is the `tuicommander` server
        // reached over this connection.
        .on_receive_request(
            async move |request: agent_client_protocol::v1::schema::MessageMcpRequest,
                        responder: Responder<agent_client_protocol::v1::schema::MessageMcpResponse>,
                        _connection| {
                match &mcp_messages {
                    Some(channel) => channel.message(request, responder),
                    None => responder.respond_with_error(
                        agent_client_protocol::Error::method_not_found()
                            .data("this client serves no MCP over ACP"),
                    ),
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_notification(
            async move |notification: agent_client_protocol::v1::schema::MessageMcpNotification,
                        _connection| {
                if let Some(channel) = &mcp_notifications {
                    channel.notification(notification);
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .connect_with(super::compat::CompatibleAgent { agent, program }, move |connection: ConnectionTo<Agent>| async move {
            // Budgeted here rather than at the caller, because only here can
            // expiry do anything: returning from this closure ends the
            // supervisor and stops the child, while a deadline outside would
            // drop a future that is not holding the process.
            let initialize = tokio::time::timeout(
                initialize_timeout,
                connection
                    .send_initialize(build_initialize_request())
                    .block_task(),
            )
            .await;
            let response = match initialize {
                Ok(Ok(InitializeOutcome::Initialized(response))) => *response,
                // The boundary translates v1 before it reaches this v2 client.
                // Any other version still follows the SDK mismatch path.
                Ok(Ok(outcome)) => {
                    let version = match &outcome {
                        InitializeOutcome::LowerVersion(mismatch) => {
                            format!("{}", mismatch.response.protocol_version())
                        }
                        _ => "an unknown version".to_owned(),
                    };
                    let _ = initialized.send(Err(AcpClientError::unsupported_protocol(format!(
                        "the agent answered ACP protocol version {version}; this client speaks ACP v2 only"
                    ))
                    .with_connection_id(connection_id)));
                    return Ok(SupervisorExit::NotReady);
                }
                Ok(Err(error)) => {
                    let initialization_error = AcpClientError::initialization_failed(
                        connection_id,
                        format!("ACP initialization failed: {error}"),
                    );
                    let _ = initialized.send(Err(initialization_error));
                    return Err(error);
                }
                Err(_) => {
                    // Alive and silent: no EOF will ever arrive, so this is the
                    // only thing that ends the connection.
                    let _ = initialized.send(Err(AcpClientError::initialization_failed(
                        connection_id,
                        format!(
                            "the agent did not answer initialize within {}s",
                            initialize_timeout.as_secs_f32()
                        ),
                    )));
                    return Ok(SupervisorExit::NotReady);
                }
            };

            if system_prompt.is_some()
                && response.capabilities.session.as_ref().and_then(|session| session.system_prompt.as_ref()).is_none()
            {
                let _ = initialized.send(Err(AcpClientError::invalid_input(
                    "ACP bot launch refused: adapter does not advertise session.systemPrompt; the engagement contract cannot be delivered",
                )));
                return Ok(SupervisorExit::NotReady);
            }
            let mut capabilities = match capability_snapshot(&response) {
                Ok(capabilities) => capabilities,
                Err(error) => {
                    let _ = initialized.send(Err(error.with_connection_id(connection_id)));
                    return Ok(SupervisorExit::NotReady);
                }
            };
            // Read-only, advertised auth query; never initiate login or infer success
            // from an empty authMethods list or successful session creation.
            if response.capabilities.auth.as_ref().is_some_and(|auth| auth.status.is_some())
                && let Ok(Ok(status)) = tokio::time::timeout(
                    initialize_timeout,
                    connection.send_request(acp::AuthStatusRequest::default()).block_task(),
                ).await
            {
                capabilities.authentication = match status.state {
                    acp::AuthState::Authenticated => super::AcpAuthentication::Authenticated,
                    acp::AuthState::Unauthenticated => super::AcpAuthentication::NeedsLogin,
                    _ => super::AcpAuthentication::Unknown,
                };
            }
            let capabilities = Arc::new(capabilities);
            if let Some(channel) = &mcp_ready
                && capabilities.mcp_acp
            {
                channel.declare();
                channel.forward_notifications(connection.clone());
            }
            let ready = InitializedConnection {
                agent_info: Some(response.info),
                capabilities: AcpCapabilitySnapshot::clone(&capabilities),
            };
            if initialized.send(Ok(ready)).is_err() {
                return Ok(SupervisorExit::NotReady);
            }
            closure_ready.store(true, Ordering::Release);
            if registered.await.is_err() {
                return Ok(SupervisorExit::NotReady);
            }

            // The actor publishes for itself, next to the mutation and before
            // it answers anyone. Doing it out here — after `handle` or `accept`
            // returned — would leave the reply already sent and the settlement
            // already on the stream, so whoever they woke could read a snapshot
            // that has not caught up. The window is narrow, and narrow is not
            // the same as closed.
            let publish: Publish = {
                let connections = Arc::clone(&actor_connections);
                Arc::new(move |attachments| {
                    publish_attachments(&connections, connection_id, attachments);
                })
            };
            let mut actor = ConnectionActor::new(connection_id, capabilities, journal, publish);
            actor.system_prompt = system_prompt;
            actor.bot_forks = bot_forks;
            // The granted path supplies this server to every attachment only
            // when the connection has an installed MCP-over-ACP host.
            actor.bot_permission = bot_permission.filter(|_| {
                actor_connections
                    .lock()
                    .get(&connection_id)
                    .is_some_and(|handle| handle.mcp_acp)
            });
            let mut shutdown = shutdown;
            let mut in_flight = InFlight::new();
            loop {
                // What the select produces is decided here and acted on below,
                // because acting inside the select would still hold borrows on
                // everything the other branches are watching.
                let step = tokio::select! {
                    biased;
                    _ = &mut shutdown => return Ok(SupervisorExit::Disconnected),
                    () = connection.incoming_closed() => return Ok(SupervisorExit::Eof),
                    // Updates are read before the answers in flight only to keep
                    // the journal in the order frames were taken. Nothing relies
                    // on it: protocol v2 gives no order between a response and the
                    // updates around it, and a turn ends on the agent's idle
                    // `state_update`, never on the position of a response.
                    inbound = updates.recv() => match inbound {
                        Some(inbound) => Step::Accept(Accepted::Inbound(Box::new(inbound))),
                        None => return Ok(SupervisorExit::Disconnected),
                    },
                    // An empty `FuturesUnordered` yields `None`, which fails
                    // this pattern and disables the branch for that pass.
                    Some(pending) = in_flight.next() => Step::Accept(Accepted::Settled(Box::new(pending))),
                    command = commands.recv() => match command {
                        Some(command) => Step::Command(command),
                        // The manager holds the only sender, so this is the
                        // manager itself going away, not a caller hanging up.
                        None => return Ok(SupervisorExit::Disconnected),
                    },
                };

                match step {
                    Step::Command(command) => {
                        let cancelled = match &command {
                            Command::Cancel { session_id, .. } => Some(session_id.0.to_string()),
                            _ => None,
                        };
                        actor.handle(command, &connection, &in_flight);
                        // The tool calls of a cancelled turn end with it, so
                        // their `mcp/message` calls are stopped too. After the
                        // cancel went out, so the agent reads it first.
                        if let (Some(channel), Some(session)) = (&mcp_ready, cancelled) {
                            channel.cancel_session(&session);
                        }
                    }
                    Step::Accept(accepted) => actor.accept(accepted, &connection, &in_flight),
                }
                actor.send_due_resumes(&connection, &in_flight);
                actor.flush_activity();
                // Checked here rather than in the select, because the caller
                // whose request uncovered the contradiction has just been
                // answered and is owed that answer either way. Everything still
                // in flight settles as transport closed, which is what it now
                // is.
                if actor.contradicted() {
                    return Ok(SupervisorExit::ProtocolViolation);
                }
            }
        })
        .await;
    // Closed before the settlement is published, so the MCP link is released by
    // the time anyone is told the connection ended.
    drop(mcp_cleanup);

    if let Err(error) = &outcome {
        tracing::warn!(
            source = "acp",
            connection = ?connection_id,
            "ACP connection ended with an error: {error}"
        );
    }
    let reason = match outcome {
        Ok(SupervisorExit::Disconnected) => AcpConnectionSettlementReason::Disconnected,
        Ok(SupervisorExit::Eof) => AcpConnectionSettlementReason::Eof,
        Ok(SupervisorExit::ProtocolViolation) => AcpConnectionSettlementReason::ProtocolViolation,
        Ok(SupervisorExit::NotReady) => return,
        Err(_) if ready.load(Ordering::Acquire) => AcpConnectionSettlementReason::TransportError,
        _ => return,
    };
    settle_connection(&connections, connection_id, generation, reason);
}

/// Republish what a connection is attached to.
///
/// A settled connection is left alone: its attachment list is the last true
/// thing anyone knew about it, and a session recorded after settlement would
/// claim an attachment on a connection that can no longer carry one.
fn publish_attachments(
    connections: &Mutex<HashMap<AcpConnectionId, ConnectionHandle>>,
    connection_id: AcpConnectionId,
    attachments: Vec<AcpAttachmentSnapshot>,
) {
    let mut connections = connections.lock();
    let Some(connection) = connections.get_mut(&connection_id) else {
        return;
    };
    if connection.snapshot.settlement.is_some() {
        return;
    }
    connection.snapshot.attachments = attachments;
}

/// Forget the connections that settled longest ago, past [`SETTLED_RETAINED`].
///
/// Ordered by generation, which is the order they were created in and the only
/// order this map records. Settlement order would be a better answer to "which
/// one is stalest" and is not worth a second counter to get: the two differ
/// only when an old connection outlives a newer one, and either choice then
/// forgets something nobody asked about in a long time.
fn forget_stale_settled(connections: &mut HashMap<AcpConnectionId, ConnectionHandle>) {
    let mut settled: Vec<_> = connections
        .iter()
        .filter(|(_, connection)| connection.snapshot.settlement.is_some())
        .map(|(id, connection)| (connection.snapshot.generation, *id))
        .collect();
    if settled.len() <= SETTLED_RETAINED {
        return;
    }
    settled.sort_unstable_by_key(|(generation, _)| *generation);
    for (_, id) in &settled[..settled.len() - SETTLED_RETAINED] {
        connections.remove(id);
    }
}

fn settle_connection(
    connections: &Mutex<HashMap<AcpConnectionId, ConnectionHandle>>,
    connection_id: AcpConnectionId,
    generation: u64,
    reason: AcpConnectionSettlementReason,
) {
    let mut connections = connections.lock();
    let Some(connection) = connections.get_mut(&connection_id) else {
        return;
    };
    if connection.snapshot.settlement.is_some() {
        return;
    }

    for (_, (data_dir, key)) in connection.attachment_directories.drain() {
        crate::attachments::cleanup_session(&data_dir, "acp", &key);
    }

    connection.snapshot.state = match reason {
        AcpConnectionSettlementReason::Disconnected => AcpConnectionState::Closed,
        AcpConnectionSettlementReason::Killed => AcpConnectionState::Killed,
        AcpConnectionSettlementReason::Eof
        | AcpConnectionSettlementReason::TransportError
        | AcpConnectionSettlementReason::ProtocolViolation => AcpConnectionState::Failed,
    };
    if let Some(watch) = connection.mail_watch.take() {
        watch.abort();
    }
    connection.snapshot.settlement = Some(AcpConnectionSettlement {
        connection_id,
        generation,
        reason,
    });

    // Said on the stream as well as in the snapshot. A host watching the
    // stream would otherwise learn that the connection ended only from its
    // subscription going quiet, which is indistinguishable from an agent that
    // is simply thinking. Appended after the lock is released so the journal's
    // subscribers are never woken while this map is held.
    let state = connection.snapshot.state;
    // Nothing runs and nobody can answer on a connection that ended. The
    // attachments stay as the last true record, but their activity must not go
    // on saying busy or awaiting: no later frame will ever retract it.
    let mut retired = Vec::new();
    for attachment in &mut connection.snapshot.attachments {
        let turn_running = attachment
            .active_turn
            .as_ref()
            .is_some_and(|turn| turn.state != AcpTurnState::Settled);
        let activity = attachment.activity.retired(turn_running);
        if activity.revision != attachment.activity.revision {
            attachment.activity = activity.clone();
            retired.push((attachment.session_id.clone(), activity));
        }
    }
    let journal = Arc::clone(&connection.journal);
    // After this one has been recorded, never before: the connection that just
    // settled is the most recent of them and must survive its own settlement.
    forget_stale_settled(&mut connections);
    drop(connections);
    journal.append(None, None, AcpClientEvent::ConnectionState { state });
    for (session_id, activity) in retired {
        journal.append(
            Some(session_id),
            None,
            AcpClientEvent::ActivityChanged { activity },
        );
    }
}

async fn canonical_executable(path: &Path) -> Result<std::path::PathBuf, AcpClientError> {
    if !path.is_absolute() {
        return Err(AcpClientError::invalid_input(
            "ACP executable must be an absolute path",
        ));
    }
    let executable = crate::acp::program_path(path).await.map_err(|error| {
        AcpClientError::invalid_input(format!("invalid ACP executable: {error}"))
    })?;
    let metadata = tokio::fs::metadata(&executable).await.map_err(|error| {
        AcpClientError::invalid_input(format!("invalid ACP executable: {error}"))
    })?;
    if !metadata.is_file() {
        return Err(AcpClientError::invalid_input(
            "ACP executable must be a regular file",
        ));
    }
    Ok(executable)
}

async fn canonical_root(path: &Path) -> Result<std::path::PathBuf, AcpClientError> {
    let root = crate::acp::program_path(path)
        .await
        .map_err(|error| AcpClientError::invalid_input(format!("invalid ACP root: {error}")))?;
    let metadata = tokio::fs::metadata(&root)
        .await
        .map_err(|error| AcpClientError::invalid_input(format!("invalid ACP root: {error}")))?;
    if !metadata.is_dir() {
        return Err(AcpClientError::invalid_input(
            "ACP root must be a directory",
        ));
    }
    Ok(root)
}

/// The counterpart of [`AcpClientManager::granted`] for a turn nobody watches:
/// whatever the caller brought, the session gets no MCP server.
///
/// A free function rather than two lines inside the method so the one rule this
/// story rests on can be asserted without a live connection.
fn unattended(authority: AcpSessionAuthority) -> AcpSessionAuthority {
    AcpSessionAuthority {
        mcp_servers: Vec::new(),
        ..authority
    }
}

#[cfg(test)]
#[path = "message_action_tests.rs"]
mod message_action_tests;

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// Catches (review #136): a settled turn, which stays recorded on the
    /// attachment, counting as work and holding sleep prevention for an idle chat.
    #[test]
    fn a_settled_turn_is_not_active_work() {
        let state = crate::state::tests_support::make_test_app_state();
        state.acp.test_peer_journal("idle-chat-peer");
        let id = state.acp.connection_ids().pop().unwrap();
        let attachment = AcpAttachmentSnapshot {
            session_id: acp::SessionId::new("idle-chat"),
            state: crate::acp::AcpAttachmentState::Idle,
            cwd: crate::test_support::test_temp_root(),
            additional_directories: vec![],
            config_options: vec![],
            config_failure: None,
            config_pending: false,
            available_commands: vec![],
            profile_warnings: vec![],
            usage: None,
            active_turn: Some(super::super::AcpTurnSnapshot {
                turn_id: AcpTurnId::new(),
                state: super::super::AcpTurnState::Settled,
                stop_reason: None,
                usage: None,
            }),
            pending_permission_ids: vec![],
            pending_elicitation_ids: vec![],
            activity: Default::default(),
            open_prompts: Default::default(),
        };
        state
            .acp
            .connections
            .lock()
            .get_mut(&id)
            .unwrap()
            .snapshot
            .attachments
            .push(attachment);
        assert!(!state.acp.has_active_work());
        state
            .acp
            .connections
            .lock()
            .get_mut(&id)
            .unwrap()
            .snapshot
            .attachments[0]
            .active_turn
            .as_mut()
            .unwrap()
            .state = super::super::AcpTurnState::Running;
        assert!(state.acp.has_active_work());
    }

    #[cfg(feature = "dictation")]
    fn voice_chat() -> (
        Arc<crate::state::AppState>,
        AcpConnectionSnapshot,
        mpsc::Receiver<Command>,
    ) {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        state.acp.test_peer_journal("voice-chat-peer");
        let snapshot = state.acp.chat_snapshots().pop().unwrap();
        let (commands, receiver) = mpsc::channel(8);
        {
            let mut connections = state.acp.connections.lock();
            let connection = connections.get_mut(&snapshot.connection_id).unwrap();
            connection.commands = commands;
            connection.snapshot.attachments.push(AcpAttachmentSnapshot {
                session_id: acp::SessionId::new("voice-chat"),
                state: crate::acp::AcpAttachmentState::Idle,
                cwd: crate::test_support::test_temp_root(),
                additional_directories: vec![],
                config_options: vec![],
                config_failure: None,
                config_pending: false,
                available_commands: vec![],
                profile_warnings: vec![],
                usage: None,
                active_turn: None,
                pending_permission_ids: vec![],
                pending_elicitation_ids: vec![],
                activity: Default::default(),
                open_prompts: Default::default(),
            });
        }
        (state, snapshot, receiver)
    }

    /// Catches speech bypassing the same ACP command queue used by typed prompts.
    #[cfg(feature = "dictation")]
    #[tokio::test]
    async fn voice_chat_submits_one_existing_acp_prompt_not_a_pty_write() {
        use tuic_dictation::continuous::{VoiceSink, VoiceWrite};
        let (state, _snapshot, mut receiver) = voice_chat();
        let targets = crate::dictation::adapters::chat_targets(&state);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].name, "AI Chat · voice-chat");
        let target = targets[0].id.clone();
        let writer = state.clone();
        let write = tokio::task::spawn_blocking(move || {
            crate::dictation::adapters::PtyVoiceSink(&writer)
                .write(&target, "Read the current diff")
        });
        let Command::Prompt {
            session_id,
            prompt,
            reply,
            ..
        } = receiver.recv().await.unwrap()
        else {
            panic!("voice must submit the existing Prompt command");
        };
        assert_eq!(session_id.to_string(), "voice-chat");
        assert_eq!(
            prompt,
            vec![acp::ContentBlock::Text(acp::TextContent::new(
                "Read the current diff"
            ))]
        );
        reply.send(Ok(AcpTurnId::new())).unwrap();
        assert_eq!(write.await.unwrap().unwrap(), VoiceWrite::Written);
        assert!(
            receiver.try_recv().is_err(),
            "one utterance submits exactly once"
        );
        assert!(
            state.session_maps.sessions.is_empty(),
            "ACP never fabricates a terminal"
        );
    }

    /// Catches spoken prompts dropping pinned/viewed context or retaining a cleared hint.
    #[cfg(feature = "dictation")]
    #[tokio::test]
    async fn voice_chat_preserves_updated_and_cleared_repository_context() {
        use tuic_dictation::continuous::{VoiceSink, VoiceWrite};
        let (state, snapshot, mut receiver) = voice_chat();
        let target = crate::dictation::adapters::chat_targets(&state)
            .pop()
            .unwrap()
            .id;
        for repo in [Some("/repo/pinned"), Some("/repo/viewed-worktree"), None] {
            state
                .acp
                .set_viewed_repo(
                    snapshot.connection_id,
                    acp::SessionId::new("voice-chat"),
                    repo.map(str::to_owned),
                )
                .unwrap();
            let writer = state.clone();
            let target = target.clone();
            let write = tokio::task::spawn_blocking(move || {
                crate::dictation::adapters::PtyVoiceSink(&writer)
                    .write(&target, "Read the current diff")
            });
            let Command::Prompt { meta, reply, .. } = receiver.recv().await.unwrap() else {
                panic!("voice must submit the existing Prompt command");
            };
            reply.send(Ok(AcpTurnId::new())).unwrap();
            assert_eq!(write.await.unwrap().unwrap(), VoiceWrite::Written);
            assert_eq!(
                meta.as_ref()
                    .and_then(|meta| meta.get(VIEWED_REPO_META_KEY))
                    .and_then(serde_json::Value::as_str),
                repo
            );
            assert!(receiver.try_recv().is_err());
        }
    }

    /// Catches a stale ACP channel speaking into a replacement connection.
    #[cfg(feature = "dictation")]
    #[test]
    fn voice_chat_caller_requires_its_exact_live_connection_generation() {
        let (state, snapshot, _receiver) = voice_chat();
        let target = crate::dictation::adapters::chat_targets(&state)
            .pop()
            .unwrap()
            .id;
        let mut origin = super::super::AcpMcpOrigin {
            peer_id: Some("voice-chat-peer".into()),
            connection_id: snapshot.connection_id,
            generation: snapshot.generation,
            bot_fork: false,
        };
        assert!(crate::dictation::adapters::chat_caller(
            &state, &origin, &target
        ));
        origin.generation += 1;
        assert!(!crate::dictation::adapters::chat_caller(
            &state, &origin, &target
        ));
        origin.generation = snapshot.generation;
        origin.connection_id = AcpConnectionId::new();
        assert!(!crate::dictation::adapters::chat_caller(
            &state, &origin, &target
        ));
    }

    /// Catches another session on a shared ACP connection borrowing the voice binding.
    #[cfg(feature = "dictation")]
    #[test]
    fn voice_chat_rejects_an_ambiguous_other_running_conversation() {
        let (state, snapshot, _receiver) = voice_chat();
        let target = crate::dictation::adapters::chat_targets(&state)
            .pop()
            .unwrap()
            .id;
        let origin = super::super::AcpMcpOrigin {
            peer_id: Some("voice-chat-peer".into()),
            connection_id: snapshot.connection_id,
            generation: snapshot.generation,
            bot_fork: false,
        };
        {
            let mut connections = state.acp.connections.lock();
            let connection = connections.get_mut(&snapshot.connection_id).unwrap();
            let mut other = connection.snapshot.attachments[0].clone();
            other.session_id = acp::SessionId::new("another-conversation");
            other.active_turn = Some(super::super::AcpTurnSnapshot {
                turn_id: AcpTurnId::new(),
                state: super::super::AcpTurnState::Running,
                stop_reason: None,
                usage: None,
            });
            connection.snapshot.attachments.push(other);
        }
        assert!(!crate::dictation::adapters::chat_caller(
            &state, &origin, &target
        ));
        state
            .acp
            .connections
            .lock()
            .get_mut(&snapshot.connection_id)
            .unwrap()
            .snapshot
            .attachments[1]
            .active_turn
            .as_mut()
            .unwrap()
            .state = super::super::AcpTurnState::Settled;
        assert!(
            crate::dictation::adapters::chat_caller(&state, &origin, &target),
            "retained settled-turn history must not mute the voice target"
        );
    }

    /// Catches permission speech being submitted and closed chat bindings staying live.
    #[cfg(feature = "dictation")]
    #[test]
    fn voice_chat_holds_dialog_input_and_retracts_a_closed_attachment() {
        use tuic_dictation::continuous::{VoiceHold, VoiceSink, VoiceWrite};
        let (state, snapshot, mut receiver) = voice_chat();
        let target = crate::dictation::adapters::chat_targets(&state)
            .pop()
            .unwrap()
            .id;
        state
            .acp
            .connections
            .lock()
            .get_mut(&snapshot.connection_id)
            .unwrap()
            .snapshot
            .attachments[0]
            .pending_permission_ids
            .push(super::super::AcpHostRequestId::new());
        assert_eq!(
            crate::dictation::adapters::PtyVoiceSink(&state).write(&target, "yes"),
            Ok(VoiceWrite::Held(VoiceHold::Question))
        );
        assert!(receiver.try_recv().is_err());
        state
            .acp
            .connections
            .lock()
            .get_mut(&snapshot.connection_id)
            .unwrap()
            .snapshot
            .attachments
            .clear();
        assert!(!crate::dictation::adapters::accepts_voice(&state, &target));
        assert!(crate::dictation::adapters::chat_targets(&state).is_empty());
        assert!(
            crate::dictation::adapters::PtyVoiceSink(&state)
                .write(&target, "hello")
                .is_err()
        );
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn an_unattended_session_is_given_no_mcp_server() {
        let authority = AcpSessionAuthority {
            cwd: PathBuf::from("/repo"),
            additional_directories: vec![PathBuf::from("/repo/docs")],
            // The real one, built the way `granted` builds it — an invented
            // server would prove only that some list was emptied.
            mcp_servers: vec![tuicommander_acp_mcp_server(
                super::super::TUICOMMANDER_MCP_SERVER_NAME,
            )],
        };
        assert_eq!(
            authority.mcp_servers.len(),
            1,
            "the fixture is the real grant"
        );

        let unattended = unattended(authority);

        // The whole authority of this mode. A turn with nobody at the keyboard
        // cannot be given the server that drives terminals and repositories,
        // whatever the caller asked for.
        assert_eq!(
            unattended.mcp_servers,
            [] as [crate::acp::schema::McpServer; 0]
        );
        // And nothing else moves: the directories are what the prompt runs on.
        assert_eq!(unattended.cwd, PathBuf::from("/repo"));
        assert_eq!(
            unattended.additional_directories,
            vec![PathBuf::from("/repo/docs")]
        );
    }
}
