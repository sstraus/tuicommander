use super::*;

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn response(id: u64, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

// Catches: v1 initialize refusal, missing end-of-turn, lost replay and permissions,
// and v1-only fields leaking into the v2 consumer. Fixtures are recorded program output.
#[test]
fn recorded_v1_connections_open_stream_ask_cancel_and_replay_without_changing_v2() {
    for (name, fixture, fork) in [
        (
            "agy",
            include_str!("../../tests/fixtures/acp/agy-1.6.1-v1.json"),
            true,
        ),
        (
            "grok",
            include_str!("../../tests/fixtures/acp/grok-1.0.116-v1.json"),
            false,
        ),
    ] {
        let recorded: Value = serde_json::from_str(fixture).unwrap();
        let mut adapter = Translation::new(Some(if name == "grok" {
            crate::acp_chat::ChatAgent::Grok
        } else {
            crate::acp_chat::ChatAgent::Agy
        }));
        adapter.outgoing(request(1, "initialize", json!({"protocolVersion": 2, "info": {"name": "tuic", "version": "test"}, "capabilities": {}})));
        let initialized = adapter.incoming(response(1, recorded["initialize"].clone()));
        let initialize: super::super::schema::InitializeResponse =
            serde_json::from_value(initialized[0]["result"].clone()).unwrap();
        let caps = super::super::capability_snapshot(&initialize).unwrap();
        assert_eq!(
            (caps.load, caps.resume, caps.list, caps.close, caps.fork),
            (true, true, true, true, fork),
            "{name}"
        );
        assert_eq!(caps.ego_hold_version, None, "{name}");
        assert_eq!(caps.additional_directories, name == "agy", "{name}");

        assert!(
            initialize
                .capabilities
                .session
                .as_ref()
                .unwrap()
                .system_prompt
                .is_some(),
            "{name}"
        );
        let requested = adapter.outgoing(request(
            2,
            "session/new",
            json!({"cwd": "/project", "mcpServers": [], "systemPrompt": {"mode": "append", "content": [{"type": "text", "text": "bound contract"}]}}),
        ));
        let metadata = &requested.to_agent[0]["params"]["_meta"];
        if name == "grok" {
            assert_eq!(metadata["rules"], "bound contract");
        } else {
            assert_eq!(
                metadata["antigravity"]["systemPrompt"]["append"],
                "bound contract"
            );
        }
        assert!(
            requested.to_agent[0]["params"]
                .get("systemPrompt")
                .is_none()
        );
        let opened = adapter.incoming(response(2, recorded["session/new"].clone()));
        let session = opened[0]["result"]["sessionId"]
            .as_str()
            .unwrap()
            .to_owned();
        let new: super::super::schema::NewSessionResponse =
            serde_json::from_value(opened[0]["result"].clone()).unwrap();
        assert_eq!(
            new.config_options[0].config_id.0.as_ref(),
            "model",
            "{name}"
        );

        let prompt = adapter.outgoing(request(
            3,
            "session/prompt",
            json!({"sessionId": session, "prompt": [{"type": "text", "text": "hello"}]}),
        ));
        assert_eq!(prompt.to_agent[0]["method"], "session/prompt");
        assert!(prompt.to_client[0]["result"]["messageId"].is_string());
        let update = adapter.incoming(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": recorded["agent_message_chunk"]}}));
        let chunk: super::super::schema::UpdateSessionNotification =
            serde_json::from_value(update[0]["params"].clone()).unwrap();
        assert!(
            matches!(
                chunk.update,
                super::super::schema::SessionUpdate::AgentMessageChunk(_)
            ),
            "{name}"
        );

        if let Some(permission) = recorded.get("permission") {
            let translated = adapter.incoming(request(
                90,
                "session/request_permission",
                permission.clone(),
            ));
            let permission: super::super::schema::RequestPermissionRequest =
                serde_json::from_value(translated[0]["params"].clone()).unwrap();
            assert_eq!(permission.options[0].option_id.0.as_ref(), "allow");
            assert!(permission.subject.is_some());
            let refusal = response(
                90,
                json!({"outcome": {"outcome": "selected", "optionId": "reject"}}),
            );
            assert_eq!(adapter.outgoing(refusal.clone()).to_agent, vec![refusal]);
        }
        for kind in ["tool_call", "tool_call_update", "plan"] {
            if let Some(recorded_update) = recorded.get(kind) {
                let translated = adapter.incoming(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": recorded_update}}));
                let parsed: super::super::schema::UpdateSessionNotification =
                    serde_json::from_value(translated[0]["params"].clone()).unwrap();
                assert!(
                    matches!(
                        parsed.update,
                        super::super::schema::SessionUpdate::ToolCallUpdate(_)
                            | super::super::schema::SessionUpdate::PlanUpdate(_)
                    ),
                    "{name}: {kind}"
                );
            }
        }
        adapter.outgoing(request(29, "session/close", json!({"sessionId": session})));
        adapter.incoming(json!({"jsonrpc": "2.0", "id": 29, "error": {"code": -32603, "message": "close failed"}}));
        let continuing = adapter.incoming(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": recorded["agent_message_chunk"]}}));
        assert_eq!(
            continuing[0]["params"]["update"]["messageId"],
            update[0]["params"]["update"]["messageId"]
        );
        let config = request(
            30,
            "session/set_config_option",
            json!({"sessionId": session, "configId": "model", "type": "id", "value": "selected-model"}),
        );
        assert_eq!(adapter.outgoing(config.clone()).to_agent, vec![config]);
        let followup = adapter.outgoing(request(
            31,
            "session/prompt",
            json!({"sessionId": session, "prompt": [{"type": "text", "text": "replacement"}]}),
        ));
        assert!(followup.to_client[0]["result"]["messageId"].is_string());
        // agy can end the first prompt when a follow-up takes over. The
        // shared v2 turn must stay running until the replacement also ends.
        assert_eq!(
            adapter.incoming(response(3, json!({"stopReason": "cancelled"}))),
            Vec::<Value>::new()
        );
        let cancel =
            json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}});
        assert_eq!(adapter.outgoing(cancel.clone()).to_agent, vec![cancel]);
        let finished = adapter.incoming(response(31, json!({"stopReason": "cancelled"})));
        assert_eq!(
            finished.last().unwrap()["params"]["update"]["stopReason"],
            "cancelled"
        );
        assert_eq!(
            finished.last().unwrap()["params"]["update"]["state"],
            "idle"
        );
        assert_eq!(
            finished
                .iter()
                .filter(|frame| frame["params"]["update"]["state"] == "idle")
                .count(),
            1
        );

        let load = adapter.outgoing(request(4, "session/resume", json!({"sessionId": session, "cwd": "/project", "mcpServers": [], "replayFrom": {"type": "start"}})));
        assert_eq!(load.to_agent[0]["method"], "session/load");
        adapter.incoming(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": recorded["agent_message_chunk"]}}));
        let loaded = adapter.incoming(response(4, recorded["session/load"].clone()));
        assert!(
            loaded
                .iter()
                .any(|frame| frame["params"]["update"]["sessionUpdate"] == "replay_complete")
        );
        assert_eq!(loaded.last().unwrap()["id"], 4);
        adapter.outgoing(request(
            6,
            "session/prompt",
            json!({"sessionId": session, "prompt": []}),
        ));
        let refused = adapter.incoming(json!({"jsonrpc": "2.0", "id": 6, "error": {"code": -32602, "message": "empty prompt", "data": {"field": "prompt", "reason": "required"}}}));
        assert_eq!(refused[0]["params"]["update"]["title"], "empty prompt");
        assert_eq!(
            refused.last().unwrap()["params"]["update"]["stopReason"],
            "error"
        );
        // Catches: the notice keeps the message, but the typed terminal
        // failure loses its native message, code and structured data.
        let terminal: super::super::schema::UpdateSessionNotification =
            serde_json::from_value(refused.last().unwrap()["params"].clone()).unwrap();
        let super::super::schema::SessionUpdate::StateUpdate(
            super::super::schema::StateUpdate::Idle(idle),
        ) = terminal.update
        else {
            panic!("expected a typed idle completion")
        };
        let Some(super::super::schema::StopReason::Error(failure)) = idle.stop_reason else {
            panic!("expected a typed error stop reason")
        };
        let native_error = failure.error.expect("native terminal error details");
        assert_eq!(native_error.message, "empty prompt");
        assert_eq!(i32::from(native_error.code), -32602);
        assert_eq!(
            native_error.data,
            Some(json!({"field": "prompt", "reason": "required"}))
        );
        adapter.outgoing(request(
            7,
            "session/prompt",
            json!({"sessionId": session, "prompt": []}),
        ));
        adapter.outgoing(request(
            8,
            "session/prompt",
            json!({"sessionId": session, "prompt": []}),
        ));
        assert_eq!(
            adapter.incoming(response(8, json!({"stopReason": "end_turn"}))),
            Vec::<Value>::new()
        );
        let late_cancel = adapter.incoming(response(7, json!({"stopReason": "cancelled"})));
        assert_eq!(
            late_cancel.last().unwrap()["params"]["update"]["stopReason"],
            "end_turn"
        );
        let resumed = adapter.outgoing(request(
            5,
            "session/resume",
            json!({"sessionId": session, "cwd": "/project", "mcpServers": []}),
        ));
        assert_eq!(resumed.to_agent[0]["method"], "session/resume");
    }

    let grok: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/acp/grok-1.0.116-v1.json"
    ))
    .unwrap();
    // Leave the native version untouched so the existing supervisor rejects it
    // with UnsupportedProtocol for every program outside the v1 contract.
    for program in [
        None,
        Some(crate::acp_chat::ChatAgent::Ego),
        Some(crate::acp_chat::ChatAgent::Codex),
        Some(crate::acp_chat::ChatAgent::Claude),
    ] {
        let mut adapter = Translation::new(program);
        adapter.outgoing(request(1, "initialize", json!({"protocolVersion": 2})));
        let native = response(1, grok["initialize"].clone());
        assert_eq!(adapter.incoming(native.clone()), vec![native]);
    }

    let mut adapter = Translation::default();
    let v2 = json!({"jsonrpc": "2.0", "id": 1, "result": serde_json::from_str::<Value>(include_str!("../../tests/fixtures/acp/ego-0.4.23-v2-initialize.json")).unwrap()});
    assert_eq!(adapter.incoming(v2.clone()), vec![v2]);
    let prompt = request(
        2,
        "session/prompt",
        json!({"sessionId": "v2", "prompt": []}),
    );
    assert_eq!(adapter.outgoing(prompt.clone()).to_agent, vec![prompt]);
}

// Catches: v2's omitted empty stdio fields are invalid in v1 session requests.
#[test]
fn recorded_v1_stdio_descriptors_keep_required_empty_collections() {
    let probe: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/acp/grok-v1-mcp-probe.json"
    ))
    .unwrap();
    for (program, fixture) in [
        (
            crate::acp_chat::ChatAgent::Agy,
            include_str!("../../tests/fixtures/acp/agy-1.6.1-v1.json"),
        ),
        (
            crate::acp_chat::ChatAgent::Grok,
            include_str!("../../tests/fixtures/acp/grok-v1-mcp-probe.json"),
        ),
    ] {
        let recorded: Value = serde_json::from_str(fixture).unwrap();
        let mut adapter = Translation::new(Some(program));
        adapter.outgoing(request(1, "initialize", json!({"protocolVersion": 2})));
        adapter.incoming(response(1, recorded["initialize"].clone()));
        let descriptor = adapter.outgoing(request(
            2,
            "session/new",
            probe["withoutArgs"]["request"]["params"].clone(),
        ));
        // The recorded accepted v1 form is untagged. Preserve the v2 type;
        // the type + args form also succeeded in the recorded direct probe.
        let mut accepted = probe["withArgs"]["request"]["params"].clone();
        accepted["mcpServers"][0]["type"] = json!("stdio");
        assert_eq!(descriptor.to_agent[0]["params"], accepted);
        let cancel =
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"session"}});
        assert_eq!(adapter.outgoing(cancel.clone()).to_agent, vec![cancel]);
        for (index, method) in ["session/new", "session/load", "session/resume"]
            .into_iter()
            .enumerate()
        {
            let servers = json!([
                {"name":"tuicommander","command":"/tuic-bridge"},
                {"name":"configured","command":"/server","args":["--stdio"],"env":[{"name":"MODE","value":"test"}]},
                {"name":"remote","type":"http","url":"https://example.invalid/mcp"}
            ]);
            let params = json!({"sessionId":"session","cwd":"/project","mcpServers":servers});
            let wire = request(10 + index as u64, method, params);
            let translated = adapter.outgoing(wire.clone());
            assert_eq!(
                translated.to_agent[0]["params"]["mcpServers"],
                json!([
                    {"name":"tuicommander","command":"/tuic-bridge","args":[],"env":[]},
                    {"name":"configured","command":"/server","args":["--stdio"],"env":[{"name":"MODE","value":"test"}]},
                    {"name":"remote","type":"http","url":"https://example.invalid/mcp"}
                ])
            );
            let mut v2 = Translation::new(None);
            assert_eq!(v2.outgoing(wire.clone()).to_agent, vec![wire]);
        }
    }
}
