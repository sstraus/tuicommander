//! The `tuicommander` MCP server, reached by ego over loopback HTTP.
//!
//! ego used to reach it through a stdio `tuic-bridge` entry that opened a fresh
//! HTTP MCP session for every tool operation (13,409 initializes from one peer
//! on 2026-09-28), and then through MCP-over-ACP, which lives outside the ACP
//! baseline. The standard form is an `http` entry in `mcpServers`: the session
//! names a URL and an `Authorization` header, and ego speaks plain MCP to it.
//!
//! What that form lacks is the identity the ACP connection used to be. Ego
//! cannot assert which peer it is, so the bearer token *is* the identity: one
//! credential is minted per ACP connection (which is one ego process, one peer),
//! it maps to the peer and the immutable origin the host issued, and it is
//! revoked the moment the connection ends. A request that does not carry a live
//! token reaches nothing.
//!
//! The connection layer does not know what the server *is*: the MCP handler
//! lives with the HTTP routes and needs the whole application state, which this
//! module must not hold. A [`McpBridgeHost`] is injected instead, and this
//! module is the contract between the two. The HTTP listener that serves the
//! credentials lives in `mcp_http::mcp_bridge_listener`.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use parking_lot::{Mutex, RwLock};
use serde_json::{Map, Value};
use tokio::sync::broadcast;

use super::AcpMcpOrigin;

/// An MCP error, carried back to ego as the JSON-RPC error of its request.
#[derive(Debug, Clone, PartialEq)]
pub struct McpBridgeError {
    pub code: i32,
    pub message: String,
    pub data: Option<Value>,
}

impl McpBridgeError {
    #[must_use]
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

/// Send one MCP notification to ego on the connection it was opened on.
pub type McpNotify = Arc<dyn Fn(String, Option<Map<String, Value>>) + Send + Sync>;

/// What an MCP request settles into, off the connection's dispatch loop.
pub type McpReply = Pin<Box<dyn Future<Output = Result<Value, McpBridgeError>> + Send>>;

/// Whatever serves the `tuicommander` MCP server to ego.
pub trait McpBridgeHost: Send + Sync {
    /// Whether this peer has a live MCP connection subscribed to its inbox.
    fn has_inbox_subscriber(&self, peer_id: &str) -> bool;

    /// Open one MCP connection for `peer_id`, the identity ego was launched
    /// under. `notify` reaches ego for as long as the connection lives.
    fn connect(&self, peer_id: Option<&str>, notify: McpNotify) -> Result<String, McpBridgeError>;

    /// A managed channel supplies its immutable ACP origin. Hosts that do not
    /// authorize workflow reports can retain the ordinary peer-only adapter.
    fn connect_scoped(
        &self,
        peer_id: Option<&str>,
        notify: McpNotify,
        _origin: Option<&AcpMcpOrigin>,
    ) -> Result<String, McpBridgeError> {
        self.connect(peer_id, notify)
    }

    /// Answer one MCP request with its `result`.
    fn message(
        &self,
        connection_id: &str,
        method: String,
        params: Option<Map<String, Value>>,
    ) -> McpReply;

    /// Take one MCP notification. Nothing is sent back.
    fn notification(&self, connection_id: &str, method: String, params: Option<Map<String, Value>>);

    /// Release everything the connection held. Called once per connection,
    /// whether the credential was revoked or the ACP connection ended.
    fn disconnect(&self, connection_id: &str);

    /// Tools whose every call this host already admits through its own ledger.
    /// A mediated launch pre-approves them in ego, which otherwise asks a person
    /// that no unattended turn has and refuses the call.
    fn preapproved_tools(&self) -> Vec<String> {
        Vec::new()
    }
}

/// One frame the server sends ego unprompted: what GET `/mcp` streams.
#[derive(Debug, Clone, PartialEq)]
pub struct McpServerFrame {
    pub method: String,
    pub params: Option<Map<String, Value>>,
}

/// JSON-RPC's "invalid request", for a credential that no longer lives.
const REVOKED: i32 = -32600;

enum Link {
    /// No request has arrived yet, so the host has opened nothing.
    Idle,
    Open(String),
    /// The ACP connection ended. Terminal: a late request must not reopen it.
    Revoked,
}

/// What one credential stands for: the host that serves it, the peer it speaks
/// as, and the host connection opened for it on the first request.
pub struct McpGrant {
    host: Arc<dyn McpBridgeHost>,
    peer_id: Option<String>,
    origin: Option<AcpMcpOrigin>,
    link: Mutex<Link>,
    frames: broadcast::Sender<McpServerFrame>,
}

impl McpGrant {
    /// A grant that serves `host` as `peer_id`, opened on its first request.
    pub(super) fn new(
        host: Arc<dyn McpBridgeHost>,
        peer_id: Option<String>,
        origin: Option<AcpMcpOrigin>,
    ) -> Self {
        let (frames, _) = broadcast::channel(64);
        Self {
            host,
            peer_id,
            origin,
            link: Mutex::new(Link::Idle),
            frames,
        }
    }

    /// The host connection, opened under the peer on first use. Held under the
    /// lock so a revocation that races the first request either wins (the
    /// request is refused) or loses (the link is released after it).
    fn open_link(&self) -> Result<String, McpBridgeError> {
        let mut link = self.link.lock();
        match &*link {
            Link::Open(id) => return Ok(id.clone()),
            Link::Revoked => {
                return Err(McpBridgeError::new(
                    REVOKED,
                    "this MCP credential was revoked",
                ));
            }
            Link::Idle => {}
        }
        let frames = self.frames.clone();
        let notify: McpNotify = Arc::new(move |method, params| {
            // No listener is the ordinary case: ego does not have to open the
            // stream, and a frame nobody can read is dropped, as on the wire.
            let _ = frames.send(McpServerFrame { method, params });
        });
        let id = self
            .host
            .connect_scoped(self.peer_id.as_deref(), notify, self.origin.as_ref())?;
        *link = Link::Open(id.clone());
        Ok(id)
    }

    /// Answer one request. The reply is a future the caller drives, so dropping
    /// it — the HTTP request going away — stops the call at its next await.
    pub fn message(&self, method: String, params: Option<Map<String, Value>>) -> McpReply {
        match self.open_link() {
            Ok(id) => self.host.message(&id, method, params),
            Err(error) => Box::pin(async move { Err(error) }),
        }
    }

    /// Take one notification from ego. Nothing opens for it: a notification
    /// before any request has nothing to refer to.
    pub fn notification(&self, method: String, params: Option<Map<String, Value>>) {
        if let Link::Open(id) = &*self.link.lock() {
            self.host.notification(id, method, params);
        }
    }

    /// What the server says to ego unprompted, from now on.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<McpServerFrame> {
        self.frames.subscribe()
    }

    /// Release the host connection for good. Idempotent.
    pub(super) fn close(&self) {
        let released = match std::mem::replace(&mut *self.link.lock(), Link::Revoked) {
            Link::Open(id) => Some(id),
            Link::Idle | Link::Revoked => None,
        };
        if let Some(id) = released {
            self.host.disconnect(&id);
        }
    }
}

/// The live credentials, and where the listener that honours them is.
#[derive(Default)]
pub struct McpBridge {
    /// `http://127.0.0.1:<port>/mcp`, once a listener exists. Without one no
    /// credential is minted, so a session carries no `tuicommander` server
    /// rather than one that cannot be reached.
    endpoint: RwLock<Option<String>>,
    grants: Mutex<HashMap<String, Arc<McpGrant>>>,
}

/// What a session is told to connect with. The token is a secret: `Debug` never
/// prints it, because this value is one `{:?}` away from a log line.
#[derive(Clone)]
pub(crate) struct McpCredential {
    pub(crate) url: String,
    pub(crate) token: String,
}

impl std::fmt::Debug for McpCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpCredential")
            .field("url", &self.url)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl McpBridge {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Record the loopback URL the listener serves, so later connections mint
    /// credentials for it.
    pub fn set_endpoint(&self, url: String) {
        *self.endpoint.write() = Some(url);
    }

    /// The loopback URL a session is told to connect to, once a listener exists.
    #[must_use]
    pub fn endpoint(&self) -> Option<String> {
        self.endpoint.read().clone()
    }

    /// The credential `token` stands for, or `None` when it was never minted or
    /// has been revoked. The one question the listener asks of a request.
    #[must_use]
    pub fn authorize(&self, token: &str) -> Option<Arc<McpGrant>> {
        self.grants.lock().get(token).cloned()
    }

    pub(crate) fn mint(
        &self,
        host: Arc<dyn McpBridgeHost>,
        peer_id: Option<String>,
        origin: Option<AcpMcpOrigin>,
    ) -> Option<McpCredential> {
        let url = self.endpoint.read().clone()?;
        // Two v4 UUIDs: 244 random bits from the OS generator, and nothing a
        // peer id or a connection id could be used to guess.
        let token = format!(
            "tuic_{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let grant = Arc::new(McpGrant::new(host, peer_id, origin));
        self.grants.lock().insert(token.clone(), grant);
        Some(McpCredential { url, token })
    }

    /// End a credential and release what its requests opened. Idempotent.
    pub(crate) fn revoke(&self, token: &str) {
        let grant = self.grants.lock().remove(token);
        if let Some(grant) = grant {
            grant.close();
        }
    }
}

/// Revokes its credential when the ACP connection that owns it is gone, however
/// it went: the supervisor returning, or `kill` aborting it mid-await.
///
/// The credential is minted into the lease later, through its [`McpLeaseMinter`],
/// once `initialize` shows the session will be offered the http entry: an agent
/// that takes MCP-over-ACP never has one.
pub(crate) struct McpLease {
    bridge: Arc<McpBridge>,
    slot: Arc<Mutex<LeaseSlot>>,
}

#[derive(Default)]
struct LeaseSlot {
    token: Option<String>,
    /// The lease is gone: nothing may be minted into it any more.
    ended: bool,
}

/// Mints the one credential of a lease, after the lease was handed away.
pub(crate) struct McpLeaseMinter {
    bridge: Arc<McpBridge>,
    slot: Arc<Mutex<LeaseSlot>>,
}

impl McpLease {
    pub(crate) fn new(bridge: Arc<McpBridge>) -> Self {
        Self {
            bridge,
            slot: Arc::default(),
        }
    }

    pub(crate) fn minter(&self) -> McpLeaseMinter {
        McpLeaseMinter {
            bridge: Arc::clone(&self.bridge),
            slot: Arc::clone(&self.slot),
        }
    }
}

impl McpLeaseMinter {
    /// Mint the credential under the lease. A lease that already ended mints
    /// nothing, so no token outlives the connection it was minted for.
    pub(crate) fn mint(
        &self,
        host: Arc<dyn McpBridgeHost>,
        peer_id: Option<String>,
        origin: Option<AcpMcpOrigin>,
    ) -> Option<McpCredential> {
        let mut slot = self.slot.lock();
        if slot.ended || slot.token.is_some() {
            return None;
        }
        let credential = self.bridge.mint(host, peer_id, origin)?;
        slot.token = Some(credential.token.clone());
        Some(credential)
    }
}

impl Drop for McpLease {
    fn drop(&mut self) {
        let token = {
            let mut slot = self.slot.lock();
            slot.ended = true;
            slot.token.take()
        };
        if let Some(token) = token {
            self.bridge.revoke(&token);
        }
    }
}

#[cfg(test)]
mod lease_tests {
    use super::*;

    struct NoHost;

    impl McpBridgeHost for NoHost {
        fn has_inbox_subscriber(&self, _: &str) -> bool {
            false
        }
        fn connect(&self, _: Option<&str>, _: McpNotify) -> Result<String, McpBridgeError> {
            Ok("link".to_owned())
        }
        fn message(&self, _: &str, _: String, _: Option<Map<String, Value>>) -> McpReply {
            Box::pin(async { Ok(Value::Null) })
        }
        fn notification(&self, _: &str, _: String, _: Option<Map<String, Value>>) {}
        fn disconnect(&self, _: &str) {}
    }

    fn bridge() -> Arc<McpBridge> {
        let bridge = McpBridge::new();
        bridge.set_endpoint("http://127.0.0.1:1/mcp".to_owned());
        bridge
    }

    // Catches: a token minted after its connection ended (the supervisor gone
    // before `initialize` returned), which no lease would ever revoke.
    #[test]
    fn an_ended_lease_mints_nothing() {
        let bridge = bridge();
        let lease = McpLease::new(Arc::clone(&bridge));
        let minter = lease.minter();
        drop(lease);
        assert!(minter.mint(Arc::new(NoHost), None, None).is_none());
        assert!(bridge.grants.lock().is_empty());
    }

    // Catches: a lazily minted token that the lease does not revoke when the
    // connection ends.
    #[test]
    fn a_minted_token_dies_with_its_lease() {
        let bridge = bridge();
        let lease = McpLease::new(Arc::clone(&bridge));
        let credential = lease
            .minter()
            .mint(Arc::new(NoHost), None, None)
            .expect("a live lease mints");
        assert!(bridge.authorize(&credential.token).is_some());
        drop(lease);
        assert!(bridge.authorize(&credential.token).is_none());
    }
}
