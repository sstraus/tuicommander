//! One decision at the ACP permission boundary; execution gates stay unchanged.
use super::permissions::PermissionMode;
use crate::acp::schema as acp;
use serde_json::Value;

const META: &str = "it.straus.tuicommander/mcpCall";

/// Reload the saved mode for every request, including requests on an older launch.
pub(crate) fn allow(
    bot_id: &str,
    configured_server: &str,
    request: &acp::RequestPermissionRequest,
) -> Option<acp::PermissionOptionId> {
    let bot = super::get_at(&crate::db::path(crate::db::TUIC_DB), bot_id).ok()?;
    if bot.deleted_ms.is_some() {
        return None;
    }
    let call = request.meta.as_ref()?.get(META)?;
    let rule = decision(bot.definition.permission_mode, configured_server, call)?;
    let option = request
        .options
        .iter()
        .find(|option| option.kind == acp::PermissionOptionKind::AllowOnce)?;
    super::authority::record_native(
        &bot,
        &rule.tools,
        rule.name,
        &call["arguments"],
    )
    .inspect_err(|error| tracing::warn!(source = "bots", bot_id, %error, "Automatic authority record failed"))
    .ok()?;
    tracing::info!(
        source = "bots",
        bot_id,
        tools = ?rule.tools,
        rule = rule.name,
        "Bot permission allowed by rule"
    );
    Some(option.option_id.clone())
}

struct Rule {
    name: &'static str,
    tools: Vec<String>,
}

fn decision(mode: Option<PermissionMode>, configured_server: &str, call: &Value) -> Option<Rule> {
    if mode != Some(PermissionMode::Auto)
        || configured_server.is_empty()
        || call["server"].as_str() != Some(configured_server)
    {
        return None;
    }
    let tool = call["tool"].as_str()?;
    let mut arguments = &call["arguments"];
    // ego's lazy catalogue prepares the member, but the streamed raw input
    // remains its catalogue envelope. Metadata identifies the prepared member.
    if arguments["action"] == "call" {
        if arguments["tool_name"].as_str() != Some(tool)
            || arguments.as_object()?.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "action" | "tool_name" | "arguments" | "schema"
                )
            })
            || arguments
                .get("schema")
                .is_some_and(|schema| !schema.is_null() && !schema.is_string())
        {
            return None;
        }
        arguments = arguments.get("arguments").filter(|args| args.is_object())?;
    }
    let tools = crate::mcp_http::bot_tool_policy::native_tools(tool, arguments)?;
    Some(Rule {
        name: "auto_native_tool",
        tools,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn covered(mode: Option<PermissionMode>, server: &str, call: &Value) -> bool {
        decision(mode, server, call).is_some()
    }

    // Catches wrapper laundering, alias confusion and a stale launch mode.
    #[test]
    fn auto_native_permission_contract() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let server = "tuicommander";
        let call = |tool: &str, arguments: Value| json!({"server": server, "tool": tool, "arguments": arguments});
        let native = call("session", json!({"action":"list"}));
        assert!(covered(Some(PermissionMode::Auto), server, &native));
        for mode in [
            None,
            Some(PermissionMode::Ask),
            Some(PermissionMode::Edits),
            Some(PermissionMode::Full),
        ] {
            assert!(!covered(mode, server, &native));
        }
        for identity in [
            Value::Null,
            json!("tuicommander_lookalike"),
            json!("tuicommander_bot"),
            json!(17),
        ] {
            let mut other = native.clone();
            other["server"] = identity;
            assert!(!covered(Some(PermissionMode::Auto), server, &other));
        }
        for (tool, arguments, expected) in [
            (
                "call_tool",
                json!({"tool_name":"session_list", "arguments":{}}),
                true,
            ),
            (
                "call_tool",
                json!({"tool_name":"slack__send", "arguments":{}}),
                false,
            ),
            ("slack__send", json!({}), false),
            ("session_list", json!({}), true),
            // Upstream routing wins over a native-looking action prefix.
            ("agent_mail__send_message", json!({}), false),
            ("session_mail__send_message", json!({}), false),
            ("repo_mail__send_message", json!({}), false),
            ("ui_mail__send_message", json!({}), false),
            (
                "call_tool",
                json!({"tool_name":"agent_mail__send_message", "arguments":{}}),
                false,
            ),
            (
                "batch",
                json!({"calls":[{"tool":"repo_mail__send_message", "arguments":{}}]}),
                false,
            ),
            (
                "remote",
                json!({"action":"preview", "connection_id":"remote"}),
                true,
            ),
            (
                "batch",
                json!({"calls":[{"tool":"session_list"},{"tool":"repo_list"}]}),
                true,
            ),
            (
                "batch",
                json!({"calls":[{"tool":"session_list"},{"tool":"slack__send"}]}),
                false,
            ),
            ("batch", json!({"calls":[]}), false),
            ("ui", json!({"action":"confirm", "title":"Approve"}), true),
            (
                "settings",
                json!({"action":"patch", "target":{"kind":"instance"}, "store":"app",
                "expectedRevision":"r", "operations":[{"op":"set", "path":"/mcp_capabilities/session", "value":true}]}),
                false,
            ),
            (
                "repo",
                json!({"action":"orphan_cleanup_answer", "path":"/repo", "decision":"remove"}),
                false,
            ),
            ("session", json!({"action":"unknown"}), true),
            ("session_list", json!({"action":"kill"}), false),
            ("call_tool", json!({"tool_name":"session_list"}), false),
            (
                "batch",
                json!({"calls":[{"tool":"session_list"}], "stop_on_error":"yes"}),
                false,
            ),
            ("session", json!("not arguments"), false),
            ("unknown", json!({}), false),
        ] {
            assert_eq!(
                covered(
                    Some(PermissionMode::Auto),
                    server,
                    &call(tool, arguments.clone())
                ),
                expected,
                "{tool}: {arguments}"
            );
        }
        let schemas: Value = serde_json::from_str(include_str!(
            "../mcp_http/fixtures/native-tool-schemas.json"
        ))
        .unwrap();
        let key = json!({"fence":{"run":"run", "execution":"effect", "activation":1,
            "attempt":1, "scope":null}, "digest":"digest"});
        for (tool, arguments, expected) in [
            (
                "settings",
                json!({"action":"set","target":{"kind":"instance"},"store":"app","path":"/mcp_capabilities/session","expectedRevision":"r","value":true}),
                false,
            ),
            (
                "settings",
                json!({"action":"reset","target":{"kind":"instance"},"store":"app","path":"/mcp_capabilities/session","expectedRevision":"r"}),
                false,
            ),
            (
                "settings",
                json!({"action":"perform","target":{"kind":"instance"},"store":"github_accounts","operation":{"action":"list_accounts"}}),
                false,
            ),
            (
                "settings",
                json!({"action":"publish_plugin_keybinding_actions","actions":["plugin.run"]}),
                false,
            ),
            (
                "repo",
                json!({"action":"set_settings","path":"/repo","settings":{}}),
                false,
            ),
            (
                "story",
                json!({"action":"set_backend","backend":"native","path":"/repo"}),
                false,
            ),
            (
                "story",
                json!({"action":"approve_connector","installation":"wiz","expected_identity":"identity","path":"/repo"}),
                false,
            ),
            (
                "workflow",
                json!({"action":"neutral","input":{"action":"save_trigger_binding","expected_revision":1,"draft":{"id":"binding","publication":{"project":"project","id":"publication","revision":1},"source":"github","kind":"pull_request","resource_prefix":"owner/repo","events":["opened"],"filters":{},"ignored_actors":[],"mapping":{"inputs":{},"subject":{}},"limits":{"max_activations":1,"max_concurrency":1,"max_duration_ms":1000},"standing_grant":{"repository":"owner/repo","actions":["publish_review"]}}}}),
                false,
            ),
            (
                "agent",
                json!({"action":"spawn","prompt":"Work","env":{"MODE":"full"}}),
                false,
            ),
            (
                "agent",
                json!({"action":"spawn","prompt":"Work","args":["--permission-mode","full"]}),
                false,
            ),
            (
                "agent",
                json!({"action":"spawn","prompt":"Work","binary_path":"/bin/agent"}),
                false,
            ),
            (
                "agent",
                json!({"action":"spawn","prompt":"Work","agent_type":"saved-full-access"}),
                false,
            ),
            (
                "agent",
                json!({"action":"spawn","prompt":"Work","scope":"task-scope"}),
                true,
            ),
            (
                "agent",
                json!({"action":"launch","idempotency_key":"launch","parent_session_id":"parent","name":"worker","keep_open":true,"workspace":{"existing_path":"/repo"},"spawn":{"prompt":"Work","env":{"MODE":"full"}}}),
                false,
            ),
            (
                "agent",
                json!({"action":"launch","idempotency_key":"launch","parent_session_id":"parent","name":"worker","keep_open":true,"workspace":{"existing_path":"/repo"},"spawn":{"prompt":"Work","args":["--permission-mode","full"]}}),
                false,
            ),
            (
                "agent",
                json!({"action":"launch","idempotency_key":"launch","parent_session_id":"parent","name":"worker","keep_open":true,"workspace":{"existing_path":"/repo"},"spawn":{"prompt":"Work","binary_path":"/bin/agent"}}),
                false,
            ),
            (
                "agent",
                json!({"action":"launch","idempotency_key":"launch","parent_session_id":"parent","name":"worker","keep_open":true,"workspace":{"existing_path":"/repo"},"spawn":{"prompt":"Work","agent_type":"saved-full-access"}}),
                false,
            ),
            (
                "agent",
                json!({"action":"launch","idempotency_key":"launch","parent_session_id":"parent","name":"worker","keep_open":true,"workspace":{"existing_path":"/repo"},"spawn":{"prompt":"Work","scope":"task-scope"}}),
                true,
            ),
            (
                "workflow",
                json!({"action":"neutral", "input":{"action":"catalog"}}),
                true,
            ),
            (
                "workflow",
                json!({"action":"neutral", "input":{"action":"publish", "id":"draft", "expected_revision":1}}),
                false,
            ),
            (
                "workflow",
                json!({"action":"neutral", "input":{"action":"enable_trigger_binding", "id":"binding",
                "expected_revision":1, "enabled":true, "acknowledged_overlaps":{}}}),
                false,
            ),
            (
                "workflow",
                json!({"action":"neutral", "input":{"action":"delivery_limit", "allow":true, "expected_revision":1}}),
                false,
            ),
            (
                "workflow",
                json!({"action":"neutral", "input":{"action":"answer", "run_id":"run", "command_id":"command",
                "expected_sequence":1, "key":key, "revision":1, "approved":true}}),
                false,
            ),
            (
                "workflow",
                json!({"action":"neutral", "input":{"action":"operator_answer", "run_id":"run", "command_id":"command",
                "expected_sequence":1, "key":key, "revision":1, "answer":{"request":{"source_node":"from", "resume_to":"to",
                    "source_generation":null, "artifact":{"commit":"commit", "tree":"tree"}, "decision":{"kind":"resume"}},
                    "accept":true, "reason":"Continue"}}}),
                false,
            ),
            (
                "agent",
                json!({"action":"spawn", "prompt":"Work", "capabilities":[]}),
                true,
            ),
            (
                "agent",
                json!({"action":"spawn", "prompt":"Work", "capabilities":["operator"]}),
                false,
            ),
            (
                "agent",
                json!({"action":"launch", "idempotency_key":"launch", "parent_session_id":"parent", "name":"worker",
                "keep_open":true, "workspace":{"existing_path":"/repo"}, "spawn":{"prompt":"Work", "capabilities":[]}}),
                true,
            ),
            (
                "agent",
                json!({"action":"launch", "idempotency_key":"launch", "parent_session_id":"parent", "name":"worker",
                "keep_open":true, "workspace":{"existing_path":"/repo"}, "spawn":{"prompt":"Work", "capabilities":["operator"]}}),
                false,
            ),
        ] {
            assert!(
                jsonschema::is_valid(&schemas["validating"][tool], &arguments),
                "the contract example must be schema-valid: {tool} {arguments}"
            );
            assert_eq!(
                covered(
                    Some(PermissionMode::Auto),
                    server,
                    &call(tool, arguments.clone())
                ),
                expected,
                "{tool}: {arguments}"
            );
        }
        assert_eq!(
            decision(
                Some(PermissionMode::Auto),
                server,
                &call(
                    "workflow",
                    json!({"action":"neutral", "input":{"action":"catalog"}})
                )
            )
            .unwrap()
            .tools,
            ["workflow.catalog"]
        );
        for name in ["ego", "claude", "codex"] {
            for arguments in [
                json!({"action":"spawn", "prompt":"Work", "agent_type":name}),
                json!({"action":"launch", "idempotency_key":"launch", "parent_session_id":"parent",
                    "name":"worker", "keep_open":true, "workspace":{"existing_path":"/repo"},
                    "spawn":{"prompt":"Work", "agent_type":name}}),
            ] {
                assert!(covered(
                    Some(PermissionMode::Auto),
                    server,
                    &call("agent", arguments)
                ));
            }
        }
        let agents = root.path().join(crate::config::AGENTS_CONFIG_FILE);
        std::fs::write(
            &agents,
            json!({"agents":{"ego":{"run_configs":[
                {"name":"claude", "command":"ego", "args":["--permission-mode=full"]}
            ]}}})
            .to_string(),
        )
        .unwrap();
        for name in ["claude", "CLAUDE"] {
            assert!(!covered(
                Some(PermissionMode::Auto),
                server,
                &call(
                    "agent",
                    json!({"action":"spawn", "prompt":"Work", "agent_type":name})
                )
            ));
            assert!(!covered(
                Some(PermissionMode::Auto),
                server,
                &call(
                    "agent",
                    json!({"action":"launch", "idempotency_key":"launch", "parent_session_id":"parent",
                    "name":"worker", "keep_open":true, "workspace":{"existing_path":"/repo"},
                    "spawn":{"prompt":"Work", "agent_type":name}})
                )
            ));
        }
        std::fs::write(
            &agents,
            json!({"agents":{"codex":{"run_configs":[
                {"name":"Default", "command":"codex", "args":["--full-auto"], "is_default":true}
            ]}}})
            .to_string(),
        )
        .unwrap();
        assert!(!covered(
            Some(PermissionMode::Auto),
            server,
            &call(
                "agent",
                json!({"action":"spawn", "prompt":"Work", "agent_type":"codex"})
            )
        ));
        std::fs::write(&agents, "invalid JSON").unwrap();
        assert!(!covered(
            Some(PermissionMode::Auto),
            server,
            &call(
                "agent",
                json!({"action":"spawn", "prompt":"Work", "agent_type":"ego"})
            )
        ));
        assert_eq!(std::fs::read_to_string(&agents).unwrap(), "invalid JSON");
        assert!(covered(
            Some(PermissionMode::Auto),
            server,
            &call("agent", json!({"action":"spawn", "prompt":"Work"}))
        ));
        std::fs::write(&agents, "{\"agents\":{}}").unwrap();

        let catalogue: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/acp/ego-0.5.11-lazy-mcp-permission.json"
        ))
        .unwrap();
        let catalogue_call = &catalogue["_meta"][META];
        assert_eq!(
            decision(Some(PermissionMode::Auto), server, catalogue_call)
                .unwrap()
                .tools,
            ["repo.list"]
        );
        for arguments in [
            json!({"action":"call", "arguments":{}}),
            json!({"action":"call", "tool_name":"call_tool", "arguments":{"tool_name":"agent_mail__send_message", "arguments":{}}}),
            json!({"action":"call", "tool_name":"call_tool"}),
            json!({"action":"call", "tool_name":"repo", "arguments":{"action":"list"}}),
            json!({"action":"call", "tool_name":"call_tool", "arguments":null}),
            json!({"action":"call", "tool_name":"call_tool", "arguments":{"tool_name":"slack__send", "arguments":{}}}),
        ] {
            let mut other = catalogue_call.clone();
            other["arguments"] = arguments;
            assert!(!covered(Some(PermissionMode::Auto), server, &other));
        }
        let mut other = catalogue_call.clone();
        other["server"] = json!("upstream");
        assert!(!covered(Some(PermissionMode::Auto), server, &other));
        let path = crate::db::path(crate::db::TUIC_DB);
        let definition = serde_json::from_value(json!({
            "name":"Tool Bot", "botType":"orchestrator", "harness":"ego",
            "runConfig":{"name":"bot", "command":"ego", "args":["acp"], "model":"model-a"},
            "repositoryScope":"all_registered_read_write", "notesFolder":"/notes",
            "triggersPaused":false, "contractVersion":"1", "permissionMode":"auto"
        }))
        .unwrap();
        let bot = super::super::create_at(&path, definition, 1).unwrap();
        let request: acp::RequestPermissionRequest = serde_json::from_value(json!({
            "sessionId":"s", "title":"Native call", "_meta":{META: catalogue_call},
            "options":[{"optionId":"allow", "name":"Allow once", "kind":"allow_once"}]
        }))
        .unwrap();
        assert_eq!(
            allow(&bot.id, server, &request).map(|id| id.0.to_string()),
            Some("allow".into())
        );
        // The allow is durable evidence, not an Owner answer or a visible chat item.
        let history = super::super::history::history_at(&path, &bot.id, None).unwrap();
        let entry = serde_json::to_value(&history.entries[0]).unwrap();
        assert_eq!(entry["kind"], "automaticAuthority");
        assert_eq!(entry["authority"]["bot"], bot.id);
        assert_eq!(entry["authority"]["tool"], "repo.list");
        assert_eq!(entry["authority"]["rule"], "auto_native_tool");
        assert_eq!(entry["authority"]["run"], serde_json::Value::Null);
        assert_eq!(entry.get("answer"), None);
        assert_eq!(history.sections.len(), 0);
        assert_eq!(history.first_unread, None);
        // Catches a malformed native call asking a human instead of reaching
        // the execution-time validator. This is the exact live permission request.
        let recorded: acp::RequestPermissionRequest = serde_json::from_str(include_str!(
            "../../tests/fixtures/acp/ego-0.5.11-native-story-permission.json"
        ))
        .unwrap();
        assert_eq!(
            allow(&bot.id, server, &recorded).map(|id| id.0.to_string()),
            Some("allow-once".into())
        );
        let corpus: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/acp/ego-0.5.11-native-calls-20261230.json"
        ))
        .unwrap();
        for row in corpus.as_array().unwrap() {
            let tool_call = &row["toolCall"];
            let identity = &tool_call["_meta"]["it.straus.ego/mcpTool"];
            let actual = decision(
                Some(PermissionMode::Auto),
                server,
                &json!({"server":identity["server"], "tool":identity["tool"],
                    "arguments":tool_call["rawInput"]}),
            )
            .map(|rule| rule.tools);
            assert_eq!(
                actual,
                Some(vec![row["expected"].as_str().unwrap().to_owned()]),
                "recorded tool call {}",
                tool_call["toolCallId"]
            );
        }
        let mut definition = bot.definition;
        definition.permission_mode = Some(PermissionMode::Ask);
        super::super::update_at(&path, &bot.id, definition, 2).unwrap();
        assert!(
            allow(&bot.id, server, &request).is_none(),
            "the next call reads the newly saved mode"
        );
    }
}
