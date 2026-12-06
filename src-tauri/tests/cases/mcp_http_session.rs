//! Story 3236-3918: ego reaches the `tuicommander` MCP server over loopback HTTP.
//!
//! MCP-over-ACP lives outside the ACP baseline. What replaces it is the standard
//! `http` entry: `session/new` names the loopback URL and an `Authorization`
//! header, and ego speaks plain MCP to it. These tests hold the connection half
//! — what the session is given, that a request reaches the host under the
//! identity its token was minted for, that a request without a live token
//! reaches nothing, and that the token dies with the connection. The host itself
//! is the application's MCP handler and is tested beside it.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tuicommander_lib::acp::{
    AcpClientManager, AcpConnectionSettlementReason, McpBridgeError, McpBridgeHost, McpNotify,
    McpReply,
};

use crate::acp_support;

use acp_support::{Fixture, PATIENCE, authority};

const PEER: &str = "550e8400-e29b-41d4-a716-446655440a01";

/// A host that answers from a script and remembers everything it was asked.
#[derive(Default)]
struct Recorder {
    connects: Mutex<Vec<Option<String>>>,
    messages: Mutex<Vec<(String, String)>>,
    disconnects: Mutex<Vec<String>>,
    inbox_subscribers: Mutex<std::collections::HashSet<String>>,
}

impl McpBridgeHost for Recorder {
    fn has_inbox_subscriber(&self, peer_id: &str) -> bool {
        self.inbox_subscribers.lock().contains(peer_id)
    }

    fn connect(&self, peer_id: Option<&str>, _notify: McpNotify) -> Result<String, McpBridgeError> {
        let mut connects = self.connects.lock();
        connects.push(peer_id.map(str::to_owned));
        Ok(format!("mcp-{}", connects.len()))
    }

    fn message(
        &self,
        connection_id: &str,
        method: String,
        _params: Option<Map<String, Value>>,
    ) -> McpReply {
        self.messages
            .lock()
            .push((connection_id.to_owned(), method.clone()));
        Box::pin(async move {
            match method.as_str() {
                "tools/list" => Ok(json!({ "tools": [{ "name": "session" }] })),
                other => Err(McpBridgeError::new(
                    -32601,
                    format!("Method not found: {other}"),
                )),
            }
        })
    }

    fn notification(&self, _: &str, _: String, _: Option<Map<String, Value>>) {}

    fn disconnect(&self, connection_id: &str) {
        self.disconnects.lock().push(connection_id.to_owned());
    }
}

#[test]
fn inbox_subscription_is_visible_only_to_its_peer() {
    let manager = AcpClientManager::new();
    let recorder = Arc::new(Recorder::default());
    manager.set_mcp_host(recorder.clone());

    assert!(!manager.has_acp_inbox_subscriber(PEER));
    recorder.inbox_subscribers.lock().insert(PEER.to_owned());
    assert!(manager.has_acp_inbox_subscriber(PEER));
    assert!(!manager.has_acp_inbox_subscriber("another-peer"));
    recorder.inbox_subscribers.lock().remove(PEER);
    assert!(!manager.has_acp_inbox_subscriber(PEER));
}

/// Wait, bounded, until `ready` holds.
async fn eventually(what: &str, ready: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !ready() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what} within {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn connect_peer(fixture: &Fixture) -> tuicommander_lib::acp::AcpConnectionSnapshot {
    fixture
        .manager
        .connect_with_peer(
            &Fixture::config(),
            tuicommander_lib::acp::AcpConnectRequest {
                root: fixture.root(),
                env: None,
            },
            PEER.to_owned(),
        )
        .await
        .expect("connect")
}

/// POST one JSON-RPC request the way ego does, with `authorization` if any.
async fn post(url: &str, authorization: Option<&str>, body: Value) -> reqwest::Response {
    // The client is built with `rustls-no-provider`: the application installs
    // one at boot, and a test must do the same before building a client.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut request = reqwest::Client::new().post(url).json(&body);
    if let Some(value) = authorization {
        request = request.header("Authorization", value);
    }
    request.send().await.expect("the loopback listener answers")
}

// Catches: `session/new` still sending the ACP transport, so ego gets an entry
// that names no URL and no header and never reaches the listener.
#[tokio::test]
async fn session_new_sends_an_http_server_with_a_bearer_header_ego_can_use() {
    let fixture = Fixture::with("mcp-http-session");
    let recorder = Arc::new(Recorder::default());
    fixture.serve_bridge(recorder.clone()).await;
    let connection = connect_peer(&fixture).await;

    fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new with the http entry");

    // The fixture agent has now done its HTTP calls as ego would, each one
    // asserted in the scenario. Only the first reaches the host as a link:
    // the two refused requests never get that far.
    let settlement = fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .expect("disconnect");
    assert_eq!(
        settlement.reason,
        AcpConnectionSettlementReason::Disconnected,
        "the fixture agent ran every step: an early exit would settle as EOF"
    );
    assert_eq!(
        *recorder.connects.lock(),
        vec![Some(PEER.to_owned())],
        "one connection, under the identity ego was launched with"
    );
    assert_eq!(
        *recorder.messages.lock(),
        vec![
            ("mcp-1".to_owned(), "tools/list".to_owned()),
            ("mcp-1".to_owned(), "tools/boom".to_owned()),
        ],
        "a request without a live token never reaches the host"
    );

    // The token dies with the connection: ego, replaying what it was given,
    // is refused, and what its requests opened is released.
    eventually("the link is released with the connection", || {
        *recorder.disconnects.lock() == vec!["mcp-1".to_owned()]
    })
    .await;
    let bearer = std::fs::read_to_string(fixture.root().join("bearer.txt")).expect("saved token");
    let url = bridge_url(&fixture);
    let replay = post(
        &url,
        Some(&bearer),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/list"}),
    )
    .await;
    assert_eq!(replay.status(), 401, "a revoked token reaches nothing");
}

/// The URL the listener serves, read back from what a session was told.
fn bridge_url(fixture: &Fixture) -> String {
    fixture
        .manager
        .mcp_bridge()
        .endpoint()
        .expect("the listener recorded its URL")
}

/// A session against an ego that never advertised `mcpCapabilities.http` is
/// refused, naming the missing capability, without a byte reaching the agent.
///
/// That ego would answer `session/new` with a session id and drop the server,
/// leaving a chat with no tuicommander tools and no error (#1270-6d4c). The
/// scenario's last step fails if any frame arrives.
#[tokio::test]
async fn a_session_is_refused_when_the_agent_never_advertised_mcp_http() {
    let fixture = Fixture::with("no-mcp-http");
    fixture.serve_bridge(Arc::new(Recorder::default())).await;
    let connection = connect_peer(&fixture).await;

    let error = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect_err("an agent without mcpCapabilities.http");
    assert_eq!(
        error.code,
        tuicommander_lib::acp::AcpClientErrorCode::CapabilityUnavailable
    );
    assert_eq!(
        error.operation,
        Some(tuicommander_lib::acp::AcpOperation::McpHttp)
    );
    assert!(
        error.message.contains("McpHttp"),
        "the refusal names the missing support: {}",
        error.message
    );
}

/// Mail wakes an idle ego with one prompt, and never interrupts a turn.
#[tokio::test]
async fn an_idle_ego_is_woken_once_and_a_busy_one_is_left_alone() {
    const NOTICE: &str = "[TUIC] message available — read it with: agent action=inbox";
    let fixture = Fixture::with("wake-idle-peer");
    let connection = connect_peer(&fixture).await;
    assert_eq!(
        fixture
            .manager
            .wake_idle_peer(PEER, NOTICE)
            .await
            .expect("no conversation yet"),
        None,
        "a peer with no session has nothing to wake"
    );
    fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");

    let woken = fixture
        .manager
        .wake_idle_peer(PEER, NOTICE)
        .await
        .expect("wake");
    assert!(woken.is_some(), "an idle session is prompted");
    assert_eq!(
        fixture
            .manager
            .wake_idle_peer(PEER, NOTICE)
            .await
            .expect("second wake"),
        None,
        "the notice turn is running, so nothing more is sent"
    );

    let settlement = fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .expect("disconnect");
    assert_eq!(
        settlement.reason,
        AcpConnectionSettlementReason::Disconnected,
        "a second prompt would have ended the fixture agent early"
    );
}

// Catches (review #67): `kill` aborting the supervisor before the credential is
// revoked, so a link the agent still held open is never released and the host
// keeps a link, a forwarder and an inbox subscriber for a dead agent.
#[tokio::test]
async fn killing_a_connection_revokes_its_token_and_releases_its_link() {
    let fixture = Fixture::with("mcp-http-session");
    let recorder = Arc::new(Recorder::default());
    fixture.serve_bridge(recorder.clone()).await;
    let connection = connect_peer(&fixture).await;
    fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    // The fixture agent has opened the link by the time it waits for EOF.
    eventually("ego's first request opened the link", || {
        !recorder.connects.lock().is_empty() && fixture.root().join("bearer.txt").exists()
    })
    .await;

    fixture
        .manager
        .kill(connection.connection_id)
        .await
        .expect("kill");

    eventually("the link still open at kill is released", || {
        recorder.disconnects.lock().contains(&"mcp-1".to_owned())
    })
    .await;
    let bearer = std::fs::read_to_string(fixture.root().join("bearer.txt")).expect("saved token");
    let replay = post(
        &bridge_url(&fixture),
        Some(&bearer),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/list"}),
    )
    .await;
    assert_eq!(replay.status(), 401);
}

// Catches: an attended session given no `tuicommander` server (or an http
// entry with no listener behind it) when the bridge is installed and the
// opt-in listener is off — the default since Boss's 2026-11-29 decision.
// The tool calls are ego 0.4.23's own, recorded while it called `repo` through
// the installed tuic-bridge (`recordings/stdio-mcp.rec.jsonl`).
#[tokio::test]
async fn by_default_session_new_sends_the_installed_bridge_over_stdio() {
    let fixture = Fixture::with("session-new-stdio-mcp");
    let bridge = tuicommander_lib::acp::StdioBridge {
        command: acp_support::absolute("/opt/tuic/mcp-bridge/abc/tuic-bridge"),
        socket: Some(acp_support::absolute("/opt/tuic/mcp.sock")),
        config_dir: acp_support::absolute("/opt/tuic"),
        app_instance: None,
    };
    let expected = serde_json::to_string(&tuicommander_lib::acp::tuicommander_stdio_mcp_server(
        &bridge, PEER,
    ))
    .unwrap();
    let scenario = fixture.root().join("scenario.jsonl");
    let text = std::fs::read_to_string(&scenario).unwrap();
    std::fs::write(&scenario, text.replace("\"$stdio_server\"", &expected)).unwrap();
    fixture
        .manager
        .set_stdio_bridge(Some(Arc::new(move || Some(bridge.clone()))));

    let connection = connect_peer(&fixture).await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new with the stdio server");
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id,
            vec![acp_support::text("call repo")],
        )
        .await
        .expect("session/prompt");
    let seen = acp_support::until_settled(&mut stream).await;
    let tool_names: Vec<_> = seen
        .iter()
        .filter_map(|event| match &event.event {
            tuicommander_lib::acp::AcpClientEvent::SessionUpdate { update } => match &**update {
                tuicommander_lib::acp::schema::SessionUpdate::ToolCallUpdate(call) => {
                    call.title.value().cloned()
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(tool_names, ["get_tool_schema", "call_tool"], "{seen:?}");
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}
