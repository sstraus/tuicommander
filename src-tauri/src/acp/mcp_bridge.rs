//! The `tuicommander` MCP server as ego reaches it over MCP-over-ACP.
//!
//! The connection layer does not know what the server *is*: the MCP handler
//! lives with the HTTP routes and needs the whole application state, which this
//! module must not hold. A [`McpBridgeHost`] is injected instead, and this
//! module is the contract between the two. One [`McpGrant`] stands for one ACP
//! connection: the peer it speaks as, the immutable origin the host issued, and
//! the host connection opened on its first request.
//!
//! Other agents reach the same host through the stdio `tuic-bridge`; there is
//! no loopback listener and no bearer credential.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use parking_lot::Mutex;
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
    /// Observe retained mail for one attended ACP connection, regardless of
    /// whether that agent uses MCP over ACP or the stdio bridge. The manager
    /// stops the watcher when the connection settles.
    fn watch_peer(&self, _peer_id: &str) -> Option<tokio::task::JoinHandle<()>> {
        None
    }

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
    /// when the ACP connection ends.
    fn disconnect(&self, connection_id: &str);

    /// Tools whose every call this host already admits through its own ledger.
    /// A mediated launch pre-approves them in ego, which otherwise asks a person
    /// that no unattended turn has and refuses the call.
    fn preapproved_tools(&self) -> Vec<String> {
        Vec::new()
    }
}

/// One frame the server sends ego unprompted.
#[derive(Debug, Clone, PartialEq)]
pub struct McpServerFrame {
    pub method: String,
    pub params: Option<Map<String, Value>>,
}

/// JSON-RPC's "invalid request", for a grant that no longer lives.
const REVOKED: i32 = -32600;

enum Link {
    /// No request has arrived yet, so the host has opened nothing.
    Idle,
    Open(String),
    /// The ACP connection ended. Terminal: a late request must not reopen it.
    Revoked,
}

/// What one ACP connection stands for: the host that serves it, the peer it speaks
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
                    "this MCP connection was closed",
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
    /// it — the ACP request being cancelled — stops the call at its next await.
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
