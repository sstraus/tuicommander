//! Story 3255-b9ed: MCP-over-ACP (`mcp/message`) is the priority MCP channel
//! to an agent that advertises `capabilities.session.mcp.acp`.
//!
//! The agent frames are ego 0.4.25's own (`recordings/acp-mcp.rec.jsonl`,
//! `recordings/acp-mcp-cancel.rec.jsonl`). The host here stands in for the
//! application's MCP handler, which every transport reaches the same way.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tuicommander_lib::acp::{
    AcpClientEvent, AcpConnectRequest, AcpConnectionSettlementReason, AcpConnectionSnapshot,
    McpBridgeError, McpBridgeHost, McpNotify, McpReply, StdioBridge,
};

use crate::acp_support;

use acp_support::{Fixture, PATIENCE, authority, text, until_settled};

const PEER: &str = "550e8400-e29b-41d4-a716-446655440a02";

/// One MCP request as the host saw it: the link it came on and its method,
/// with the tool name for a `tools/call`.
type Seen = (String, String, Option<String>);

/// Answers as the application's handler would, records every request, and
/// can hold `tools/call` until whoever waits on it gives up.
#[derive(Default)]
struct Host {
    connects: Mutex<Vec<Option<String>>>,
    messages: Mutex<Vec<Seen>>,
    disconnects: Mutex<Vec<String>>,
    hold_calls: bool,
    /// Held calls whose reply was dropped: the caller stopped waiting.
    dropped: Arc<AtomicUsize>,
}

/// Counts the drop of the future it lives in.
struct DropCount(Arc<AtomicUsize>);

impl Drop for DropCount {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl McpBridgeHost for Host {
    fn has_inbox_subscriber(&self, _peer_id: &str) -> bool {
        false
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
        params: Option<Map<String, Value>>,
    ) -> McpReply {
        let tool = params
            .as_ref()
            .and_then(|params| params.get("name"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        self.messages
            .lock()
            .push((connection_id.to_owned(), method.clone(), tool.clone()));
        // Captured by the future, so it counts a drop whether or not the
        // future was ever polled.
        let held = (self.hold_calls && method == "tools/call")
            .then(|| DropCount(Arc::clone(&self.dropped)));
        Box::pin(async move {
            if held.is_some() {
                std::future::pending::<()>().await;
            }
            match (method.as_str(), tool) {
                ("tools/call", Some(name)) => {
                    Ok(json!({ "content": [{ "type": "text", "text": name }] }))
                }
                _ => Ok(json!({})),
            }
        })
    }

    fn notification(&self, _: &str, _: String, _: Option<Map<String, Value>>) {}

    fn disconnect(&self, connection_id: &str) {
        self.disconnects.lock().push(connection_id.to_owned());
    }
}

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

async fn connect_peer(fixture: &Fixture) -> AcpConnectionSnapshot {
    fixture
        .manager
        .connect_with_peer(
            &Fixture::config(),
            AcpConnectRequest {
                root: fixture.root(),
                env: None,
            },
            PEER.to_owned(),
        )
        .await
        .expect("connect")
}

fn installed_bridge() -> StdioBridge {
    StdioBridge {
        command: acp_support::absolute("/opt/tuic/mcp-bridge/abc/tuic-bridge"),
        socket: Some(acp_support::absolute("/opt/tuic/mcp.sock")),
        config_dir: acp_support::absolute("/opt/tuic"),
        app_instance: None,
    }
}

/// A connection whose sessions have the stdio bridge, the http listener and an
/// MCP host all available: everything that could compete with MCP-over-ACP.
async fn connect_with_every_transport(fixture: &Fixture, host: Arc<Host>) -> AcpConnectionSnapshot {
    fixture.set_host(host);
    let bridge = installed_bridge();
    fixture
        .manager
        .set_stdio_bridge(Some(Arc::new(move || Some(bridge.clone()))));
    connect_peer(fixture).await
}

// RED: catches the priority channel not used for ego — `session/new` still
// sending the stdio or http entry (or both an acp and another `tuicommander`)
// to an agent that advertises `session.mcp.acp`, or an `mcp/message` left
// unanswered or answered outside the host every transport shares.
#[tokio::test]
async fn an_agent_advertising_mcp_acp_reaches_the_host_over_mcp_message() {
    let fixture = Fixture::with("acp-mcp-tool-call");
    let host = Arc::new(Host::default());
    let connection = connect_with_every_transport(&fixture, Arc::clone(&host)).await;
    assert!(
        connection.capabilities.as_ref().is_some_and(|c| c.mcp_acp),
        "ego 0.4.25 advertises session.mcp.acp"
    );

    // The scenario pins `mcpServers` to exactly the one acp entry, and answers
    // only after ego's admission traffic went through `mcp/message`.
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new with the acp entry");
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id,
            vec![text("call repo")],
        )
        .await
        .expect("session/prompt");
    until_settled(&mut stream).await;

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
        *host.connects.lock(),
        vec![Some(PEER.to_owned())],
        "one host connection, under the identity ego was launched with"
    );
    let link = || "mcp-1".to_owned();
    assert_eq!(
        *host.messages.lock(),
        vec![
            (link(), "server/discover".to_owned(), None),
            (link(), "tools/list".to_owned(), None),
            (
                link(),
                "tools/call".to_owned(),
                Some("get_tool_schema".to_owned())
            ),
            (
                link(),
                "tools/call".to_owned(),
                Some("call_tool".to_owned())
            ),
        ],
    );
    eventually("the host link is released with the connection", || {
        *host.disconnects.lock() == vec![link()]
    })
    .await;
}

// Catches: a host-side `session/cancel` that leaves the session's
// `mcp/message` running, so the tool keeps working for a turn that ended and
// its answer arrives after the agent gave up on it.
#[tokio::test]
async fn cancelling_the_turn_stops_its_mcp_message_calls() {
    let fixture = Fixture::with("acp-mcp-session-cancel");
    let host = Arc::new(Host {
        hold_calls: true,
        ..Host::default()
    });
    let connection = connect_with_every_transport(&fixture, Arc::clone(&host)).await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id.clone(),
            vec![text("call repo")],
        )
        .await
        .expect("session/prompt");
    eventually("the tools/call reaches the host", || {
        host.messages
            .lock()
            .iter()
            .any(|(_, method, _)| method == "tools/call")
    })
    .await;

    // The scenario expects `session/cancel` and then the call answered
    // `-32800`, before ego's own `$/cancel_request` arrives.
    fixture
        .manager
        .cancel(connection.connection_id, session.session_id)
        .await
        .expect("cancel");
    let settled = until_settled(&mut stream).await;
    assert!(
        matches!(
            &settled.last().unwrap().event,
            AcpClientEvent::TurnSettled { stop_reason, .. }
                if *stop_reason == tuicommander_lib::acp::schema::StopReason::Cancelled
        ),
        "{settled:?}"
    );
    eventually("the held host call is dropped", || {
        host.dropped.load(Ordering::SeqCst) == 1
    })
    .await;
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .expect("disconnect");
}

// Catches: the channel cleanup living only after an await in the supervisor,
// so `kill()` aborting it leaves the host link open and a held tool call
// running for a connection that no longer exists.
#[tokio::test]
async fn killing_the_connection_releases_the_host_link_and_its_held_calls() {
    let fixture = Fixture::with("acp-mcp-session-cancel");
    let host = Arc::new(Host {
        hold_calls: true,
        ..Host::default()
    });
    let connection = connect_with_every_transport(&fixture, Arc::clone(&host)).await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id,
            vec![text("call repo")],
        )
        .await
        .expect("session/prompt");
    eventually("the tools/call reaches the host", || {
        host.messages
            .lock()
            .iter()
            .any(|(_, method, _)| method == "tools/call")
    })
    .await;

    let settlement = fixture
        .manager
        .kill(connection.connection_id)
        .await
        .expect("kill");
    assert_eq!(settlement.reason, AcpConnectionSettlementReason::Killed);
    eventually("the held host call is dropped", || {
        host.dropped.load(Ordering::SeqCst) == 1
    })
    .await;
    eventually("the host link is released with the connection", || {
        *host.disconnects.lock() == vec!["mcp-1".to_owned()]
    })
    .await;
}

// Catches: an `mcp/message` the agent withdrew with `$/cancel_request` left
// running and never answered, which holds the agent's request slot until the
// connection ends.
#[tokio::test]
async fn the_agent_withdrawing_an_mcp_message_stops_it() {
    let fixture = Fixture::with("acp-mcp-cancel-request");
    let host = Arc::new(Host {
        hold_calls: true,
        ..Host::default()
    });
    let connection = connect_with_every_transport(&fixture, Arc::clone(&host)).await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id,
            vec![text("call repo")],
        )
        .await
        .expect("session/prompt");
    until_settled(&mut stream).await;
    eventually("the held host call is dropped", || {
        host.dropped.load(Ordering::SeqCst) == 1
    })
    .await;
    let settlement = fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .expect("disconnect");
    assert_eq!(
        settlement.reason,
        AcpConnectionSettlementReason::Disconnected,
        "the scenario saw the -32800 answer and ran to its end"
    );
}

// Catches: the acp channel offered to an agent that never advertised it, or
// a host being present taking the stdio default away from such an agent.
#[tokio::test]
async fn an_agent_without_mcp_acp_keeps_the_stdio_bridge() {
    let fixture = Fixture::with("session-new-stdio-mcp");
    let bridge = installed_bridge();
    let expected = serde_json::to_string(&tuicommander_lib::acp::tuicommander_stdio_mcp_server(
        &bridge,
        PEER,
        "tuicommander",
        false,
    ))
    .unwrap();
    let scenario = fixture.root().join("scenario.jsonl");
    let scenario_text = std::fs::read_to_string(&scenario).unwrap();
    std::fs::write(
        &scenario,
        scenario_text.replace("\"$stdio_server\"", &expected),
    )
    .unwrap();
    fixture.manager.set_mcp_host(Arc::new(Host::default()));
    fixture
        .manager
        .set_stdio_bridge(Some(Arc::new(move || Some(bridge.clone()))));

    let connection = connect_peer(&fixture).await;
    assert!(
        connection.capabilities.as_ref().is_some_and(|c| !c.mcp_acp),
        "ego 0.4.23 does not advertise session.mcp.acp"
    );
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new with only the stdio server");
    // The rest of the recorded turn, so the scenario runs to its end.
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id,
            vec![text("call repo")],
        )
        .await
        .expect("session/prompt");
    until_settled(&mut stream).await;
    let settlement = fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
    assert_eq!(
        settlement.reason,
        AcpConnectionSettlementReason::Disconnected
    );
}
