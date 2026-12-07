//! Which `tuicommander` MCP server AI Chat gives an agent without
//! MCP-over-ACP: the installed `tuic-bridge` over stdio, never an http entry
//! and never a loopback listener (the http transport of story 3236-3918 was
//! removed, Boss decision 2026-12-05). MCP-over-ACP is held by
//! `acp_mcp_over_acp`.

use std::sync::Arc;

use serde_json::{Map, Value};
use tuicommander_lib::acp::{AcpClientManager, McpBridgeError, McpBridgeHost, McpNotify, McpReply};

use crate::acp_support;

use acp_support::{Fixture, authority};

const PEER: &str = "550e8400-e29b-41d4-a716-446655440a01";

/// A host whose only scripted answer is which peer has a subscribed inbox.
#[derive(Default)]
struct Recorder {
    inbox_subscribers: parking_lot::Mutex<std::collections::HashSet<String>>,
}

impl McpBridgeHost for Recorder {
    fn has_inbox_subscriber(&self, peer_id: &str) -> bool {
        self.inbox_subscribers.lock().contains(peer_id)
    }

    fn connect(&self, _: Option<&str>, _: McpNotify) -> Result<String, McpBridgeError> {
        Ok("mcp-1".to_owned())
    }

    fn message(&self, _: &str, _: String, _: Option<Map<String, Value>>) -> McpReply {
        Box::pin(async { Ok(Value::Null) })
    }

    fn notification(&self, _: &str, _: String, _: Option<Map<String, Value>>) {}

    fn disconnect(&self, _: &str) {}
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

// Catches: an attended session given no `tuicommander` server, or an http entry
// (or both), when the bridge is installed and the agent does not advertise
// `session.mcp.acp`. ego 0.4.23 advertises `mcp.http` and not `mcp.acp`, and
// the scenario pins `mcpServers` to exactly the one stdio entry.
// The tool calls are ego 0.4.23's own, recorded while it called `repo` through
// the installed tuic-bridge (`recordings/stdio-mcp.rec.jsonl`).
#[tokio::test]
async fn by_default_session_new_sends_the_installed_bridge_over_stdio() {
    let fixture = Fixture::with("session-new-stdio-mcp");
    fixture.use_stdio_bridge(PEER);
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
