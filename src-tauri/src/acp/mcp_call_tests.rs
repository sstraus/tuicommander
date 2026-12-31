use super::*;
use serde_json::json;

fn call_of(mut request: Value) -> Value {
    request["sessionId"] = json!("s1");
    request["options"] = json!([{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]);
    let mut request: acp::RequestPermissionRequest = serde_json::from_value(request).unwrap();
    attach(&mut request);
    serde_json::to_value(&request).unwrap()["_meta"][MCP_CALL_META_KEY].clone()
}

fn request(tool_call: Value) -> Value {
    json!({"title": tool_call["title"].as_str().unwrap_or("Run MCP tool?"),
        "subject": {"type": "tool_call", "toolCall": tool_call}})
}

// Catches: a card without the server or the arguments because a program spells
// the fields in its own way, and a server name that the request does not state.
// The names and inputs are those of recorded calls: Codex and agy 2026-12-28,
// Claude and ego 0.5.9 2026-12-29.
#[test]
fn the_mcp_call_of_a_permission_has_one_shape_for_every_program() {
    let codex = json!({"toolCallId": "c", "kind": "execute", "rawInput":
        {"server": "tuicommander_bot", "tool": "agent", "arguments": {"action": "inbox"}}});
    let agy = json!({"toolCallId": "c", "title": "MCP Tool agent", "kind": "other", "rawInput":
        {"Arguments": {"action": "inbox", "since": 0}, "ServerName": "tuicommander", "ToolName": "agent"}});
    let agy_joined = json!({"toolCallId": "c", "name": "mcp_probe_probe_ping",
        "title": "Run mcp_probe_probe_ping", "kind": "other",
        "rawInput": {"toolSummary": "Ping probe MCP server"}});
    let claude = json!({"toolCallId": "c", "name": "mcp__tuicommander__repo",
        "title": "tuicommander: repo", "kind": "other", "rawInput": {"action": "list"},
        "_meta": {"claudeCode": {"mcpServer": {"name": "tuicommander", "source": "dynamic"}}}});
    let ego = json!({"toolCallId": "c", "title": "call_tool needs permission",
        "rawInput": {"tool_name": "repo", "arguments": {"action": "list"}},
        "_meta": {"it.straus.ego/mcpTool": {"server": "tuicommander", "tool": "call_tool"}}});
    let command = json!({"toolCallId": "c", "title": "touch a", "kind": "execute",
        "rawInput": {"CommandLine": "touch a", "WaitMsBeforeAsync": 5000}});

    assert_eq!(
        call_of(request(codex)),
        json!({"server": "tuicommander_bot", "tool": "agent", "arguments": {"action": "inbox"}})
    );
    assert_eq!(
        call_of(request(agy)),
        json!({"server": "tuicommander", "tool": "agent", "arguments": {"action": "inbox", "since": 0}})
    );
    assert_eq!(
        call_of(request(claude)),
        json!({"server": "tuicommander", "tool": "repo", "arguments": {"action": "list"}})
    );
    assert_eq!(
        call_of(request(ego)),
        json!({"server": "tuicommander", "tool": "call_tool",
            "arguments": {"tool_name": "repo", "arguments": {"action": "list"}}})
    );
    assert_eq!(call_of(request(agy_joined)), Value::Null);

    let named_arguments = json!({"toolCallId":"c", "rawInput":{
        "server":"mail", "tool":"send", "ServerName":"target", "ToolName":"operation"},
        "_meta":{"it.straus.ego/mcpTool":{"server":"upstream", "tool":"deliver"}}});
    assert_eq!(
        call_of(request(named_arguments)),
        json!({"server":"upstream", "tool":"deliver",
        "arguments":{"server":"mail", "tool":"send", "ServerName":"target", "ToolName":"operation"}})
    );

    let catalogue: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/acp/ego-0.5.11-lazy-mcp-permission.json"
    ))
    .unwrap();
    assert_eq!(
        call_of(catalogue.clone()),
        catalogue["_meta"][MCP_CALL_META_KEY],
        "the catalogue envelope remains visible on the permission card"
    );

    // Catches: absent retained input being treated as known empty arguments.
    let recorded: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/acp/ego-0.5.11-native-story-permission.json"
    ))
    .unwrap();
    for input in [
        None,
        Some(Value::Null),
        Some(json!("unknown")),
        Some(json!([])),
    ] {
        let mut request = recorded.clone();
        let call = request["subject"]["toolCall"].as_object_mut().unwrap();
        if let Some(input) = input {
            call.insert("rawInput".into(), input);
        } else {
            call.remove("rawInput");
        }
        assert_eq!(call_of(request), Value::Null);
    }
    let mut explicit = recorded;
    explicit["subject"]["toolCall"]["rawInput"] = json!({});
    assert_eq!(
        call_of(explicit),
        json!({"server":"tuicommander", "tool":"call_tool", "arguments":{}})
    );

    let mut claimed = request(command);
    claimed["_meta"] = json!({MCP_CALL_META_KEY: {"server": "x", "tool": "y", "arguments": {}}});
    assert_eq!(
        call_of(claimed),
        Value::Null,
        "only this client sets the key"
    );
}
