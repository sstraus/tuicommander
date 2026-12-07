//! Which MCP transports an ACP connection may carry.
//!
//! This file used to hold the stdio `tuic-bridge` entry (story 796). That entry
//! is gone — ego reaches `tuicommander` over ACP (story 1156) — and what stays
//! here is the rule it shared with every transport: one the agent never
//! advertised is refused.

use tuicommander_lib::acp::schema as acp;

/// Advertising one transport must not become a free pass for the others.
///
/// An agent that did not publish `acp` or `stdio` still returns a session for
/// an entry of that kind - a session with no tools and nothing saying why - so
/// each capability reads present only when the agent published it. `http` is
/// no transport of this client any more, so advertising it changes nothing.
#[test]
fn an_unadvertised_transport_is_still_refused() {
    let none = tuicommander_lib::acp::capability_snapshot(&initialize_response(
        serde_json::json!({ "http": {} }),
    ))
    .expect("a v2 response must produce a snapshot");
    assert!(!none.mcp_stdio && !none.mcp_acp);
    // v2 has no SSE transport, so it is never available.
    assert!(!none.mcp_sse);

    let advertised = tuicommander_lib::acp::capability_snapshot(&initialize_response(
        serde_json::json!({ "stdio": {}, "acp": {} }),
    ))
    .expect("a v2 response must produce a snapshot");
    assert!(advertised.mcp_stdio && advertised.mcp_acp);
    assert!(!advertised.mcp_sse);
}

fn initialize_response(mcp: serde_json::Value) -> acp::InitializeResponse {
    serde_json::from_value(serde_json::json!({
        "protocolVersion": 2,
        "info": { "name": "agent", "version": "0" },
        "capabilities": { "session": { "mcp": mcp } },
    }))
    .expect("a v2 initialize response")
}
