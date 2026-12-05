//! Which MCP transports an ACP connection may carry.
//!
//! This file used to hold the stdio `tuic-bridge` entry (story 796). That entry
//! is gone — ego reaches `tuicommander` over ACP (story 1156) — and what stays
//! here is the rule it shared with every transport: one the agent never
//! advertised is refused.

use tuicommander_lib::acp::schema as acp;

/// Advertising stdio must not become a free pass for the other transports.
///
/// `http` and `sse` are real capabilities an agent either published or did
/// not, and the gate exists because an agent that answers `http == false`
/// still returns a session — so an ungated HTTP entry buys a session and no
/// tools, with nothing saying why.
#[test]
fn an_unadvertised_transport_is_still_refused() {
    let snapshot = tuicommander_lib::acp::capability_snapshot(&initialize_response(false))
        .expect("a v2 response must produce a snapshot");
    assert!(!snapshot.mcp_http);
    // v2 has no SSE transport, so it is never available.
    assert!(!snapshot.mcp_sse);

    let advertised = tuicommander_lib::acp::capability_snapshot(&initialize_response(true))
        .expect("a v2 response must produce a snapshot");
    assert!(advertised.mcp_http);
    assert!(!advertised.mcp_sse);
}

fn initialize_response(http: bool) -> acp::InitializeResponse {
    let mcp = if http {
        serde_json::json!({ "http": {} })
    } else {
        serde_json::json!({})
    };
    serde_json::from_value(serde_json::json!({
        "protocolVersion": 2,
        "info": { "name": "agent", "version": "0" },
        "capabilities": { "session": { "mcp": mcp } },
    }))
    .expect("a v2 initialize response")
}
