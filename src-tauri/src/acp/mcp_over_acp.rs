//! The `tuicommander` MCP server served on the ACP connection itself, for an
//! agent that advertises `capabilities.session.mcp.acp` (Boss, 2026-11-29).
//!
//! This is the stateless form of the MCP-over-ACP Draft RFD: the agent sends
//! each MCP request as an `mcp/message` request that names the server, the
//! inner request id, and (except for discovery) the session whose work sent it; a request a tool call
//! sends also names that tool call. There is no `mcp/connect` and no
//! `mcp/disconnect`. MCP notifications travel as `mcp/message` notifications.
//!
//! The answering side is the same [`McpBridgeHost`] the stdio bridge and the
//! http listener reach, through one [`McpGrant`] per ACP connection: the peer
//! and origin the host issued, opened on the first request and released when
//! the connection ends. So the tool surface and the caller identity are the
//! same on every transport, and no credential exists on this one.
//!
//! The SDK implements the JSON-RPC traits for the v1 schema types only. The
//! wire shape is the same in both protocol versions, so the v1 types serve a
//! v2 connection unchanged.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use agent_client_protocol::v1::schema::{
    McpError, MessageMcpNotification, MessageMcpRequest, MessageMcpResponse,
};
use agent_client_protocol::v2::{ConnectionTo, Responder};
use agent_client_protocol::{Agent, Error};
use parking_lot::Mutex;
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;

use super::bot_forks::BotForks;
use super::{AcpMcpOrigin, McpBridgeError, McpBridgeHost, McpGrant};

/// The `serverId` of the one `tuicommander` server a session is given.
///
/// One server per connection, so the id has to be unique only on it. It is the
/// server name on purpose: ego matches tool permissions on the name, and an id
/// that said something else would add nothing.
pub const TUICOMMANDER_MCP_SERVER_ID: &str = "tuicommander";

/// One `mcp/message` still being answered, and what stops it.
struct Call {
    session_id: Option<String>,
    stop: oneshot::Sender<()>,
}

/// The MCP-over-ACP channel of one ACP connection.
pub(super) struct AcpMcpChannel {
    grant: McpGrant,
    /// The forks of a bot's conversation and their own host connection.
    forks: Option<(Arc<BotForks>, McpGrant)>,
    /// Set once the agent advertised `session.mcp.acp`, so its sessions are
    /// given this server. Until then nothing was declared to address.
    declared: AtomicBool,
    missing_session_id: AtomicBool,
    calls: Mutex<HashMap<u64, Call>>,
    next_call: AtomicU64,
    /// Forwards the host's unprompted MCP notifications to the agent.
    forwarder: Mutex<Option<JoinHandle<()>>>,
}

impl AcpMcpChannel {
    pub(super) fn new(
        host: Arc<dyn McpBridgeHost>,
        peer_id: Option<String>,
        origin: AcpMcpOrigin,
        forks: Option<Arc<BotForks>>,
    ) -> Arc<Self> {
        let forks = forks.map(|forks| {
            let origin = AcpMcpOrigin {
                bot_fork: true,
                ..origin.clone()
            };
            let grant = McpGrant::new(Arc::clone(&host), peer_id.clone(), Some(origin));
            (forks, grant)
        });
        Arc::new(Self {
            forks,
            grant: McpGrant::new(host, peer_id, Some(origin)),
            declared: AtomicBool::new(false),
            missing_session_id: AtomicBool::new(false),
            calls: Mutex::new(HashMap::new()),
            next_call: AtomicU64::new(0),
            forwarder: Mutex::new(None),
        })
    }

    pub(super) fn missing_session_id(&self) -> bool {
        self.missing_session_id.load(Ordering::Acquire)
    }

    /// Serve the channel: the agent advertised it, so sessions declare it.
    pub(super) fn declare(&self) {
        self.declared.store(true, Ordering::Release);
    }

    /// Answer one `mcp/message` request off the dispatch loop: a tool call
    /// takes as long as the tool does.
    ///
    /// # Errors
    /// Refuses another server, or a request without a session unless it is
    /// `server/discover` or `tools/list` setup on the declared TUIC server. The
    /// refusal text is fixed: it never repeats what the request carried.
    pub(super) fn message(
        self: &Arc<Self>,
        request: MessageMcpRequest,
        responder: Responder<MessageMcpResponse>,
    ) -> Result<(), Error> {
        if !self.declared.load(Ordering::Acquire)
            || request.server_id.0.as_ref() != TUICOMMANDER_MCP_SERVER_ID
        {
            return responder.respond_with_error(
                Error::invalid_params()
                    .data("mcp/message names a server this client never declared"),
            );
        }
        let session_id = request.session_id.map(|id| id.0.to_string());
        // Connection-wide discovery has no tool use to attribute. It still
        // uses the declared server and the connection's existing peer/origin grant.
        if session_id.is_none()
            && !matches!(request.method.as_str(), "server/discover" | "tools/list")
        {
            self.missing_session_id.store(true, Ordering::Release);
            tracing::debug!(
                source = "acp_mcp",
                method = %request.method,
                "mcp/message refused: missing sessionId"
            );
            return responder.respond_with_error(
                Error::invalid_params().data("mcp/message requires the sessionId of its session"),
            );
        }
        // The tool call that sent it, as `session/update` reported it.
        tracing::debug!(
            source = "acp_mcp",
            session = session_id.as_deref().unwrap_or("-"),
            tool_call = request.tool_call_id.as_ref().map_or("-", |id| id.0.as_ref()),
            method = %request.method,
            "mcp/message"
        );
        let grant = match (&self.forks, &session_id) {
            (Some((forks, grant)), Some(session)) if forks.calls_from(session) => grant,
            _ => &self.grant,
        };
        let reply = grant.message(request.method, request.params);
        let (stop, stopped) = oneshot::channel();
        let call = self.next_call.fetch_add(1, Ordering::Relaxed);
        self.calls.lock().insert(call, Call { session_id, stop });
        let channel = Arc::clone(self);
        // Set when the agent sends `$/cancel_request` for this request, as
        // ego does for the calls of a turn it cancels.
        let cancellation = responder.cancellation();
        tokio::spawn(async move {
            // Dropping the reply stops the host call at its next await, as an
            // HTTP request going away does.
            let stopped = async {
                let _ = stopped.await;
                Err(Error::request_cancelled().data("the tool call was cancelled"))
            };
            let outcome = cancellation
                .run_until_cancelled(async {
                    tokio::select! {
                        reply = reply => Ok(answer(reply)),
                        error = stopped => error,
                    }
                })
                .await;
            channel.calls.lock().remove(&call);
            let _ = responder.respond_with_result(outcome);
        });
        Ok(())
    }

    /// Take one MCP notification from the agent.
    pub(super) fn notification(&self, notification: MessageMcpNotification) {
        if self.declared.load(Ordering::Acquire)
            && notification.server_id.0.as_ref() == TUICOMMANDER_MCP_SERVER_ID
        {
            self.grant
                .notification(notification.method, notification.params);
        }
    }

    /// Stop every call `session_id` has in flight. Each is answered
    /// `request_cancelled`.
    pub(super) fn cancel_session(&self, session_id: &str) {
        let mut calls = self.calls.lock();
        let stopped: Vec<u64> = calls
            .iter()
            .filter(|(_, call)| call.session_id.as_deref() == Some(session_id))
            .map(|(id, _)| *id)
            .collect();
        for id in stopped {
            if let Some(call) = calls.remove(&id) {
                let _ = call.stop.send(());
            }
        }
    }

    /// Send the host's unprompted MCP notifications to the agent until the
    /// channel closes.
    pub(super) fn forward_notifications(&self, connection: ConnectionTo<Agent>) {
        let mut frames = self.grant.subscribe();
        let task = tokio::spawn(async move {
            let mut sequence: u64 = 0;
            loop {
                match frames.recv().await {
                    Ok(frame) => {
                        sequence += 1;
                        let notification = MessageMcpNotification::new(
                            TUICOMMANDER_MCP_SERVER_ID,
                            format!("tuic-{sequence}"),
                            frame.method,
                        )
                        .params(frame.params);
                        if connection.send_notification(notification).is_err() {
                            return;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        if let Some(previous) = self.forwarder.lock().replace(task) {
            previous.abort();
        }
    }

    /// Release the host connection and stop what is still running. Called
    /// once the ACP connection is gone; the agent is not trusted to clean up.
    pub(super) fn close(&self) {
        if let Some(forwarder) = self.forwarder.lock().take() {
            forwarder.abort();
        }
        for (_, call) in self.calls.lock().drain() {
            let _ = call.stop.send(());
        }
        self.grant.close();
        if let Some((_, grant)) = &self.forks {
            grant.close();
        }
    }
}

/// The ACP answer to one MCP request. An MCP error is a successful
/// `mcp/message` response that carries the inner error, not an ACP error.
fn answer(reply: Result<serde_json::Value, McpBridgeError>) -> MessageMcpResponse {
    match reply {
        Ok(result) => MessageMcpResponse::success(result),
        Err(error) => {
            let mut inner = McpError::new(error.code, error.message);
            if let Some(data) = error.data {
                inner = inner.data(data);
            }
            MessageMcpResponse::error(inner)
        }
    }
}
