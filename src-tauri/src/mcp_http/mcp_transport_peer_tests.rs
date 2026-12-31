/// Catches: delivery changes, inbox paging loses mail, or one wake per message
/// replaces the bounded wake shared until the read cursor catches up.
#[test]
fn replay_oracle_mail_send_inbox_and_wake_decisions() {
    use serde_json::json;
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    let mut trace = Vec::new();
    let mut wake_attempts = 0;
    for (index, allowed) in [true, false, true].into_iter().enumerate() {
        let sent = handle_messaging(
            &state,
            &json!({"action":"send", "to":TEST_UUID_B,
                "message":format!("recorded mail {index}")}),
            Some("mcp-sender"),
        );
        assert!(sent.get("error").is_none(), "{sent}");
        // The production gate owns the wake decision; the callback only
        // represents transport acceptance, without a real process or sleeps.
        let message = state
            .agent_inbox
            .get(TEST_UUID_B)
            .unwrap()
            .back()
            .unwrap()
            .clone();
        let decision = state.assign_orchestrator_delivery_with_wake_attempt(
            TEST_UUID_B,
            &message.id,
            message.timestamp,
            allowed,
            || {
                wake_attempts += 1;
                true
            },
        );
        trace.push(json!({"step":format!("send {index}"),"delivered":sent["delivered"],
                "path":sent["delivery_path"],"wake":format!("{decision:?}"),"attempts":wake_attempts}));
    }
    for index in 0..3 {
        let read = handle_messaging(
            &state,
            &json!({"action":"inbox","limit":1}),
            Some("mcp-recipient"),
        );
        let messages: Vec<_> = read["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| json!({"from":m["from_tuic_session"],"content":m["content"]}))
            .collect();
        let cursor = state
            .agent_read_cursor
            .get(TEST_UUID_B)
            .map(|c| *c)
            .unwrap_or(0);
        let observed = state
            .agent_inbox
            .get(TEST_UUID_B)
            .unwrap()
            .iter()
            .position(|m| m.timestamp == cursor)
            .expect("cursor names the consumed message");
        trace.push(json!({"step":format!("inbox {index}"),"messages":messages,
                "has_more":read["has_more"],"count":read["count"],"cursor_message":observed,
                "wake_needed":state.orchestrator_wake_needed_through(TEST_UUID_B).is_some()}));
    }
    let empty = handle_messaging(&state, &json!({"action":"inbox"}), Some("mcp-recipient"));
    trace.push(json!({"step":"empty inbox","count":empty["count"],"has_more":empty["has_more"]}));
    let sent = handle_messaging(
        &state,
        &json!({"action":"send","to":TEST_UUID_B,"message":"after read"}),
        Some("mcp-sender"),
    );
    let message = state
        .agent_inbox
        .get(TEST_UUID_B)
        .unwrap()
        .back()
        .unwrap()
        .clone();
    let decision = state.assign_orchestrator_delivery_with_wake_attempt(
        TEST_UUID_B,
        &message.id,
        message.timestamp,
        true,
        || {
            wake_attempts += 1;
            true
        },
    );
    trace.push(
        json!({"step":"send after read","path":sent["delivery_path"],
            "wake":format!("{decision:?}"),"attempts":wake_attempts}),
    );
    assert_eq!(
        wake_attempts, 2,
        "one wake per unread group, rearmed after inbox catches up"
    );
    crate::replay_oracle::assert_golden(std::path::Path::new("mail.jsonl"), &trace);
}

/// Catches: a storm that cannot be traced to a process (no pid logged), or a
/// client-supplied header written to the log verbatim (log injection).
#[test]
fn client_pid_is_logged_only_when_it_is_a_plain_pid() {
    let with = |value: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(CLIENT_PID_HEADER, value.parse().unwrap());
        headers
    };
    assert_eq!(client_pid_header(&with("4242")), "4242");
    assert_eq!(client_pid_header(&with("42 INFO forged")), "");
    assert_eq!(client_pid_header(&with("")), "");
    assert_eq!(client_pid_header(&with("12345678901")), "");
    assert_eq!(client_pid_header(&HeaderMap::new()), "");
}

#[cfg(unix)]
async fn post_fresh_initialize(state: &Arc<AppState>) {
    let mut headers = HeaderMap::new();
    headers.insert(TUIC_SESSION_HEADER, TEST_UUID_A.parse().unwrap());
    mcp_post(
        State(Arc::clone(state)),
        CallerAuthority::from("127.0.0.1:1".parse::<std::net::SocketAddr>().unwrap()),
        headers,
        Json(serde_json::json!({
            "jsonrpc":"2.0", "id":1, "method":"initialize", "params":{
                "protocolVersion":"2025-06-18",
                "clientInfo":{"name":"tuic-bridge","version":"test"}
            }
        })),
    )
    .await;
}

#[cfg(unix)]
fn served_texts(state: &Arc<AppState>) -> Vec<String> {
    crate::prompt_receipt::read_receipt(state, TEST_UUID_A)
        .unwrap()
        .sections
        .into_iter()
        .filter(|s| s.status == "served")
        .map(|s| s.text)
        .collect()
}

#[cfg(unix)]
fn served_rows(state: &Arc<AppState>) -> Vec<crate::prompt_receipt::PromptSection> {
    crate::prompt_receipt::read_receipt(state, TEST_UUID_A)
        .unwrap()
        .sections
        .into_iter()
        .filter(|s| s.status == "served")
        .collect()
}

// Catches: one inspector row per bridge reconnect, the 16-section cap then
// hiding later rows; and a receipt that grows on every read.
#[cfg(unix)]
#[tokio::test]
async fn reconnects_with_identical_instructions_show_one_row_stable_across_reads() {
    let state = test_state();
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    insert_managed_test_session(&state, TEST_UUID_A, root.path().to_str().unwrap());
    for _ in 0..5 {
        post_fresh_initialize(&state).await;
    }
    let first = served_texts(&state);
    assert_eq!(first.len(), 1, "five identical initializes: {first:?}");
    assert_eq!(served_texts(&state), first, "a second read must not append");
}

// Catches: launch-capable roots or children receiving duplicate playbook markers
// through the real initialize path.
#[cfg(unix)]
#[tokio::test]
async fn initialize_omits_duplicate_launch_markers_for_roots_and_children() {
    let root_state = test_state();
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    insert_managed_test_session(&root_state, TEST_UUID_A, root.path().to_str().unwrap());
    post_fresh_initialize(&root_state).await;
    let root_text = served_texts(&root_state).join("\n");
    assert!(
        !root_text.contains("`suggest:`"),
        "launch-capable root received duplicate suggest: {root_text}"
    );

    let child_state = test_state();
    insert_managed_test_session(&child_state, TEST_UUID_A, root.path().to_str().unwrap());
    child_state
        .session_maps
        .session_parent
        .insert(TEST_UUID_A.to_string(), TEST_UUID_B.to_string());
    post_fresh_initialize(&child_state).await;
    let child_text = served_texts(&child_state).join("\n");
    assert!(
        !child_text.contains("`suggest:`"),
        "child kept suggest: {child_text}"
    );
    assert!(
        !child_text.contains("`ack`"),
        "launch-capable child received duplicate ack: {child_text}"
    );
}

// Catches: live peer inventory leaking into cached instructions, or a peer join
// adding an inspector row instead of counting another identical initialize.
#[cfg(unix)]
#[tokio::test]
async fn reconnect_with_changed_peer_count_keeps_one_served_row() {
    let state = test_state();
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    insert_managed_test_session(&state, TEST_UUID_A, root.path().to_str().unwrap());
    post_fresh_initialize(&state).await;
    let before = served_texts(&state);
    register_peer(&state, TEST_UUID_B, "joiner", "mcp-joiner");
    post_fresh_initialize(&state).await;
    let rows = served_rows(&state);
    assert_eq!(before.len(), 1, "{before:?}");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        before[0], rows[0].text,
        "a joining peer must not change cached instructions"
    );
    assert_eq!(rows[0].count, 2);
    assert!(rows[0].last_seen_ms >= rows[0].first_seen_ms);
}

// Catches: a changed body (settings toggled between reconnects) keeping the
// stale text, or a read appending to the count.
#[cfg(unix)]
#[tokio::test]
async fn changed_instructions_replace_the_served_row_with_the_newest_body() {
    let state = test_state();
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    insert_managed_test_session(&state, TEST_UUID_A, root.path().to_str().unwrap());
    post_fresh_initialize(&state).await;
    let first = served_texts(&state);
    let collapsed = state.config.read().collapse_tools;
    state.config.write().collapse_tools = !collapsed;
    post_fresh_initialize(&state).await;
    post_fresh_initialize(&state).await;
    let rows = served_rows(&state);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_ne!(rows[0].text, first[0], "the newest body must win");
    assert_eq!(rows[0].count, 3);
    assert_eq!(served_rows(&state)[0].count, 3, "reads must not add counts");
}

// Catches: sorting adopted rows by a source string carrying a random uuid, so
// row order changes between reads or between runs.
#[cfg(unix)]
#[tokio::test]
async fn adopted_sections_keep_capture_order_across_reads() {
    let state = test_state();
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    insert_managed_test_session(&state, TEST_UUID_A, root.path().to_str().unwrap());
    post_fresh_initialize(&state).await;
    let row =
        |label: &str, source: &str, first_seen_ms: u64| crate::prompt_receipt::PromptSection {
            label: label.into(),
            source: source.into(),
            bytes: Some(1),
            text: "x".into(),
            status: "served".into(),
            truncated: false,
            count: 1,
            first_seen_ms,
            last_seen_ms: first_seen_ms,
        };
    // Captured order is Late-by-source first; source order is the reverse.
    let seeded = crate::prompt_receipt::PromptReceipt {
        sections: vec![
            row("third", "a-source", 30),
            row("first", "z-source", 10),
            row("second", "m-source", 20),
        ],
        ..Default::default()
    };
    for mut meta in state.mcp.sessions.iter_mut() {
        meta.prompt_instructions = Some(seeded.clone());
    }
    let labels = || -> Vec<String> {
        crate::prompt_receipt::read_receipt(&state, TEST_UUID_A)
            .unwrap()
            .sections
            .into_iter()
            .filter(|s| s.status == "served" && s.text == "x")
            .map(|s| s.label)
            .collect()
    };
    assert_eq!(labels(), ["first", "second", "third"]);
    assert_eq!(labels(), ["first", "second", "third"], "second read");
}

// Catches: claiming no MCP initialize was captured for an existing PTY
// solely because its launch brief is unavailable.
#[cfg(unix)]
#[tokio::test]
async fn prompt_receipt_does_not_hide_served_initialize_without_a_launch_brief() {
    let state = test_state();
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    insert_managed_test_session(&state, TEST_UUID_A, root.path().to_str().unwrap());
    let mut headers = HeaderMap::new();
    headers.insert(TUIC_SESSION_HEADER, TEST_UUID_A.parse().unwrap());
    let response = mcp_post(
        State(Arc::clone(&state)),
        CallerAuthority::from("127.0.0.1:1".parse::<std::net::SocketAddr>().unwrap()),
        headers,
        Json(serde_json::json!({
            "jsonrpc":"2.0", "id":1, "method":"initialize", "params":{
                "protocolVersion":"2025-06-18",
                "clientInfo":{"name":"tuic-bridge","version":"test"}
            }
        })),
    )
    .await;
    let body = axum::body::to_bytes(response.into_response().into_body(), 128 * 1024)
        .await
        .unwrap();
    let wire: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let served = wire["result"]["instructions"].as_str().unwrap();
    let receipt = crate::prompt_receipt::read_receipt(&state, TEST_UUID_A).unwrap();
    let section = receipt
        .sections
        .iter()
        .find(|section| section.status == "served")
        .expect("served MCP instructions must remain observable without a launch brief");
    assert_eq!(section.text, crate::redaction::redact_secrets(served));
    assert_eq!(section.bytes, Some(served.len() as u64));
    assert!(receipt.sections.iter().any(|section| {
        section.label == "Launch receipt unavailable" && section.status == "not_observable"
    }));
}

// Catches: rebuilding MCP instructions from current settings, losing early
// initialize observations, or dropping the PTY copy when the protocol is reaped.
#[cfg(unix)]
#[tokio::test]
async fn prompt_receipt_keeps_the_served_initialize_payload_after_settings_change_and_reaping() {
    for late_registration in [false, true] {
        let state = test_state();
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let attach = || {
            insert_managed_test_session(&state, TEST_UUID_A, root.path().to_str().unwrap());
            // A read adopts (moves) the served rows into the PTY receipt, which the
            // assignment below replaces wholesale; production sets the receipt at
            // insertion, so only the pre-initialize order can observe the placeholder.
            if !late_registration {
                let historical = crate::prompt_receipt::read_receipt(&state, TEST_UUID_A).unwrap();
                assert_eq!(historical.sections[0].status, "not_observable");
                assert_eq!(historical.sections[0].text, "Not observable by TUIC");
            }
            state
                .session_maps
                .sessions
                .get(TEST_UUID_A)
                .unwrap()
                .lock()
                .launch_receipt = Some(crate::prompt_receipt::PromptReceipt::capture(
                "é🦀",
                "stored generator",
                &["é🦀".into()],
                None,
                false,
            ));
        };
        if !late_registration {
            attach();
        }
        let mut headers = HeaderMap::new();
        headers.insert(TUIC_SESSION_HEADER, TEST_UUID_A.parse().unwrap());
        let response = mcp_post(
            State(Arc::clone(&state)), CallerAuthority::from("127.0.0.1:1".parse::<std::net::SocketAddr>().unwrap()), headers,
            Json(serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-06-18","clientInfo":{"name":"tuic-bridge","version":"test"}
            }})),
        ).await;
        let bytes = axum::body::to_bytes(response.into_response().into_body(), 128 * 1024)
            .await
            .unwrap();
        let wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let served = wire["result"]["instructions"].as_str().unwrap();
        assert!(
            served.len() <= 32_768,
            "test handshake must fit the section cap"
        );
        if late_registration {
            attach();
        }
        crate::prompt_receipt::adopt_mcp_instructions(&state, TEST_UUID_A);
        let old_collapse = state.config.read().collapse_tools;
        state.config.write().collapse_tools = !old_collapse;
        // The live PTY must own its copy, independent of MCP protocol lifetime.
        state.mcp.sessions.clear();
        let receipt = crate::prompt_receipt::read_receipt(&state, TEST_UUID_A).unwrap();
        let section = receipt
            .sections
            .iter()
            .find(|s| s.status == "served")
            .expect("stored initialize receipt");
        assert_eq!(section.text, crate::redaction::redact_secrets(served));
        assert_eq!(section.bytes, Some(served.len() as u64));
        assert!(section.source.starts_with("TUIC MCP initialize ("));
        assert_eq!(receipt.sections[0].source, "stored generator");
        assert_eq!(receipt.sections[0].bytes, Some(6));
        assert_eq!(receipt.sections.last().unwrap().status, "not_observable");
        assert!(crate::prompt_receipt::read_receipt(&state, "missing-session").is_err());
    }
}

#[tokio::test]
async fn native_repo_identity_uses_path_and_branch_without_old_parameter_aliases() {
    let state = test_state();
    let registered = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": TEST_UUID_A, "path": "/repo/a"}),
        Some("mcp-path"),
    );
    assert!(registered.get("error").is_none(), "{registered}");
    let listed = handle_messaging(
        &state,
        &serde_json::json!({"action": "list_peers", "path": "/repo/a"}),
        Some("mcp-path"),
    );
    assert_eq!(listed["peers"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["peers"][0]["path"], "/repo/a");
    assert!(listed["peers"][0].get("project").is_none());

    let old_project = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "project": "/repo/b"}),
        Some("mcp-path"),
    );
    assert!(
        old_project["error"]
            .as_str()
            .is_some_and(|error| error.contains("path"))
    );
    let old_workspace = handle_mcp_tool_call(
        &state,
        loopback_addr(),
        "repo",
        &serde_json::json!({"action": "worktree_remove", "workspace_id": "feature"}),
        None,
    )
    .await;
    // Catches: a removed alias bypasses pre-dispatch target validation.
    assert_eq!(
        crate::test_support::mcp_argument_constraint(&old_workspace, "", "anyOf"),
        &serde_json::json!([{"required": ["branch"]}, {"required": ["worktree_path"]}])
    );

    let definitions = native_tool_definitions();
    let agent = definitions
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "agent")
        .unwrap();
    let repo = definitions
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "repo")
        .unwrap();
    assert!(agent["inputSchema"]["properties"]["path"].is_object());
    assert!(agent["inputSchema"]["properties"].get("project").is_none());
    assert!(repo["inputSchema"]["properties"]["branch"].is_object());
    assert!(
        repo["inputSchema"]["properties"]
            .get("workspace_id")
            .is_none()
    );
}

#[test]
fn initialize_identity_auto_binds_from_header() {
    let state = test_state();
    let bound = apply_initialize_identity(&state, "mcp-init-1", Some(TEST_UUID_A));
    assert!(bound, "valid header must auto-bind");
    assert_eq!(
        state
            .mcp
            .to_session
            .get("mcp-init-1")
            .map(|v| v.value().clone()),
        Some(TEST_UUID_A.to_string()),
        "forward map mcp→tuic must be populated"
    );
    assert!(
        state.peer_agents.contains_key(TEST_UUID_A),
        "peer must be auto-registered so spawn gets multi-agent context"
    );
    assert!(
        state
            .mcp
            .session_to_mcp
            .get(TEST_UUID_A)
            .map(|v| v.contains(&"mcp-init-1".to_string()))
            .unwrap_or(false),
        "reverse map must contain the mcp session for O(1) cleanup"
    );
}

#[tokio::test]
async fn an_acp_peer_receives_mail_without_a_terminal() {
    let state = test_state();
    let peer = "550e8400-e29b-41d4-a716-446655440a01";
    let mcp = "mcp-acp-peer";
    assert!(apply_initialize_identity(&state, mcp, Some(peer)));
    assert!(state.live_pty_for_peer(peer).is_none());
    register_peer(&state, TEST_UUID_B, "sender", "mcp-acp-sender");

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": peer, "message": "Please review the plan"}),
        Some("mcp-acp-sender"),
    );
    assert_eq!(sent["delivery_path"], "inbox_only", "{sent}");
    assert_eq!(sent["delivered"], false, "{sent}");
    let received = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "timeout_ms": 1000}),
        Some(mcp),
    )
    .await;
    assert_eq!(received["messages"][0]["content"], "Please review the plan");
    assert!(state.live_pty_for_peer(peer).is_none());
}

#[tokio::test]
async fn send_to_connected_acp_peer_reports_the_inbox_resource_route() {
    use crate::acp::McpBridgeHost;

    let state = test_state();
    let peer = "550e8400-e29b-41d4-a716-446655440a01";
    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    let notified = Arc::clone(&heard);
    let host = Arc::new(crate::mcp_http::acp_mcp::AcpMcpHost::new(&state));
    state.acp.set_mcp_host(host.clone());
    let connection = host
        .connect(
            Some(peer),
            Arc::new(move |method, params| {
                if method == "notifications/resources/updated"
                    && params.as_ref().and_then(|p| p.get("uri"))
                        == Some(&serde_json::json!("tuic://inbox"))
                {
                    notified.lock().push(method);
                }
            }),
        )
        .expect("mcp/connect");
    register_peer(&state, TEST_UUID_B, "sender", "mcp-acp-sender");
    let unsubscribed = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": peer, "message": "Before subscription"}),
        Some("mcp-acp-sender"),
    );
    assert_eq!(
        unsubscribed["delivery_path"], "inbox_only",
        "{unsubscribed}"
    );
    assert_eq!(unsubscribed["delivered"], false, "{unsubscribed}");
    host.message(
        &connection,
        "resources/subscribe".to_owned(),
        Some(
            serde_json::json!({"uri": "tuic://inbox"})
                .as_object()
                .unwrap()
                .clone(),
        ),
    )
    .await
    .expect("subscribe inbox");

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": peer, "message": "Please review the plan"}),
        Some("mcp-acp-sender"),
    );
    assert_eq!(sent["delivery_path"], "acp_inbox_resource", "{sent}");
    assert_eq!(sent["delivered"], true, "{sent}");
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while heard.lock().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("ACP inbox notification");
    let inbox = host
        .message(
            &connection,
            "resources/read".to_owned(),
            Some(
                serde_json::json!({"uri": "tuic://inbox"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .expect("read inbox resource");
    assert!(
        inbox.to_string().contains("Please review the plan"),
        "{inbox}"
    );

    host.disconnect(&connection);
    register_peer(&state, peer, "ego", "mcp-acp-disconnected");
    let offline = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": peer, "message": "After disconnect"}),
        Some("mcp-acp-sender"),
    );
    assert_eq!(offline["delivery_path"], "inbox_only", "{offline}");
    assert_eq!(offline["delivered"], false, "{offline}");
}

#[tokio::test]
async fn send_to_subscribed_acp_orchestrator_reports_the_resource_route() {
    let (state, peer, connection) = subscribed_acp_mail_recipient().await;
    let registered = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": peer, "orchestrator": true}),
        Some(&connection),
    );
    assert_eq!(registered["orchestrator"], true, "{registered}");

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": peer, "message": "Review the plan"}),
        Some("mcp-acp-sender"),
    );
    assert_eq!(sent["delivery_path"], "acp_inbox_resource", "{sent}");
    assert_eq!(sent["delivered"], true, "{sent}");
}

#[tokio::test]
async fn urgent_send_to_subscribed_acp_peer_reports_delivery() {
    let (state, peer, _connection) = subscribed_acp_mail_recipient().await;

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": peer, "message": "Please act", "urgency": "urgent"}),
        Some("mcp-acp-sender"),
    );
    assert_eq!(sent["delivery_path"], "acp_inbox_resource", "{sent}");
    assert_eq!(sent["delivered"], true, "{sent}");
    assert_eq!(sent["urgent_delivered"], true, "{sent}");
    assert!(sent.get("urgent_fallback_reason").is_none(), "{sent}");
}

#[cfg(unix)]
#[tokio::test]
async fn an_acp_peer_is_the_parent_of_a_child_it_spawns() {
    let state = test_state();
    let peer = "550e8400-e29b-41d4-a716-446655440a01";
    let mcp = "mcp-acp-parent";
    assert!(apply_initialize_identity(&state, mcp, Some(peer)));
    assert!(state.live_pty_for_peer(peer).is_none());

    let spawned = handle_agent(
        &state,
        loopback_addr(),
        &serde_json::json!({
            "action": "spawn",
            "prompt": "Report the result",
            "binary_path": SHORT_LIVED_TEST_BINARY,
            "cwd": TEST_SPAWN_CWD,
        }),
        Some(mcp),
    );
    if spawned.get("error").is_some() {
        eprintln!("Skipping: PTY not available in this environment");
        return;
    }
    assert_eq!(spawned["parent_session_id"], peer, "{spawned}");
    assert!(state.live_pty_for_peer(peer).is_none());
}

/// A client that comes back holding a reaped session id used to be
/// indistinguishable from a first-time client: both silently received a fresh
/// UUID. That is precisely the moment an agent announces "TUICommander is
/// back", so the three arrivals must be told apart or the claim stays
/// unfalsifiable — the peer-binding takeover warn only fires when a prior
/// binding happened to exist, which a reaped session no longer has.
#[test]
fn initialize_tells_a_reconnect_apart_from_a_first_contact() {
    let state = test_state();
    let live = "11111111-1111-4111-8111-111111111111";
    state.mcp.sessions.insert(
        live.to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            is_claude_code: false,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: false,
            sse_generation: 0,
            repo_path: None,
        },
    );

    let with_session = |sid: Option<&str>| {
        let mut headers = HeaderMap::new();
        if let Some(sid) = sid {
            headers.insert(MCP_SESSION_HEADER, sid.parse().unwrap());
        }
        initialize_session_id(&state, &headers)
    };

    let (id, kind) = with_session(None);
    assert_eq!(kind, InitializeKind::Fresh);
    assert!(is_valid_uuid(&id), "a first contact still gets an id");

    let (id, kind) = with_session(Some(live));
    assert_eq!(kind, InitializeKind::Resumed, "same connection continuing");
    assert_eq!(id, live, "a live session id must be kept, not re-minted");

    let reaped = "22222222-2222-4222-8222-222222222222";
    let (id, kind) = with_session(Some(reaped));
    assert_eq!(
        kind,
        InitializeKind::Reconnected {
            presented: reaped.to_string()
        },
        "a session id we no longer hold is a reconnect, and the log must name it"
    );
    assert_ne!(id, reaped, "the stale id is replaced");
    assert_eq!(kind.as_str(), "reconnected");
}

#[test]
fn initialize_identity_ignores_invalid_or_missing_header() {
    let state = test_state();
    assert!(!apply_initialize_identity(&state, "mcp-x", None));
    assert!(!apply_initialize_identity(&state, "mcp-x", Some("")));
    assert!(!apply_initialize_identity(
        &state,
        "mcp-x",
        Some("not-a-uuid")
    ));
    assert!(state.mcp.to_session.is_empty(), "no binding on bad header");
    assert!(state.peer_agents.is_empty());
}

#[test]
fn takeover_rejection_reports_first_then_suppresses_repeats() {
    // A duplicated MCP registration retries every 3s forever. The first
    // rejection must be visible; the rest must not bury the log.
    let pair = ("takeover-tuic-a", "takeover-mcp-a");

    assert_eq!(
        takeover_rejection_report(pair.0, pair.1),
        Some(0),
        "first sighting of a claimant pair must be reported in full"
    );

    for _ in 0..2000 {
        assert!(
            takeover_rejection_report(pair.0, pair.1).is_none(),
            "repeats inside the summary window must not reach WARN"
        );
    }
}

#[test]
fn takeover_rejection_reports_each_distinct_pair() {
    // Suppression is per claimant: a genuinely new offender must never be
    // hidden by an unrelated pair already in its silent window.
    assert_eq!(takeover_rejection_report("tuic-x", "mcp-1"), Some(0));
    assert!(takeover_rejection_report("tuic-x", "mcp-1").is_none());

    assert_eq!(
        takeover_rejection_report("tuic-x", "mcp-2"),
        Some(0),
        "a different claiming MCP session is a distinct event"
    );
    assert_eq!(
        takeover_rejection_report("tuic-y", "mcp-1"),
        Some(0),
        "a different TUIC identity is a distinct event"
    );
}

#[test]
fn takeover_rejection_summary_carries_suppressed_count() {
    let pair = ("takeover-tuic-b", "takeover-mcp-b");
    assert_eq!(takeover_rejection_report(pair.0, pair.1), Some(0));

    for _ in 0..7 {
        assert!(takeover_rejection_report(pair.0, pair.1).is_none());
    }

    // Force the summary window open without sleeping 5 minutes.
    {
        let mut log = TAKEOVER_REJECT_LOG.lock();
        let entry = log
            .get_mut(&(pair.0.to_string(), pair.1.to_string()))
            .expect("entry recorded on first sighting");
        entry.last_reported -= TAKEOVER_REJECT_SUMMARY_INTERVAL;
    }

    assert_eq!(
        takeover_rejection_report(pair.0, pair.1),
        Some(7),
        "the summary must state how many occurrences were swallowed"
    );
    assert!(
        takeover_rejection_report(pair.0, pair.1).is_none(),
        "counter resets after a summary — the next window starts silent"
    );
}

#[test]
fn takeover_rejection_forgets_idle_claimants() {
    // Without eviction a long-lived app leaks one entry per short-lived
    // MCP session.
    let pair = ("takeover-tuic-c", "takeover-mcp-c");
    assert_eq!(takeover_rejection_report(pair.0, pair.1), Some(0));

    {
        let mut log = TAKEOVER_REJECT_LOG.lock();
        let entry = log
            .get_mut(&(pair.0.to_string(), pair.1.to_string()))
            .expect("entry recorded on first sighting");
        entry.last_reported -= TAKEOVER_REJECT_ENTRY_TTL;
    }

    assert_eq!(
        takeover_rejection_report(pair.0, pair.1),
        Some(0),
        "an evicted pair is reported as new, not as a suppressed repeat"
    );
    assert!(
        !TAKEOVER_REJECT_LOG.lock().contains_key(&(
            "takeover-tuic-c".to_string(),
            "stale-never-seen".to_string()
        )),
        "eviction must not resurrect unrelated keys"
    );
}

/// Codex opens two bridge processes inside one PTY. Both inherit the same
/// `$TUIC_SESSION`, so both assert the same header — they are one agent, not
/// competing claimants. The second must become routable instead of being
/// locked out, or every tool call it makes reports "not registered".
#[test]
fn initialize_identity_joins_live_sibling_bridge_in_same_pty() {
    let state = test_state();
    assert!(apply_initialize_identity(
        &state,
        "mcp-live",
        Some(TEST_UUID_A)
    ));
    live_mcp_session(&state, "mcp-live");

    assert!(
        apply_initialize_identity(&state, "mcp-sibling", Some(TEST_UUID_A)),
        "a second bridge asserting the same $TUIC_SESSION must join the identity"
    );
    assert_eq!(
        state
            .mcp
            .to_session
            .get("mcp-sibling")
            .map(|entry| entry.value().clone()),
        Some(TEST_UUID_A.to_string()),
        "the sibling needs a forward route or inbox/send stay unreachable"
    );
    assert_eq!(
        state
            .mcp
            .to_session
            .get("mcp-live")
            .map(|entry| entry.value().clone()),
        Some(TEST_UUID_A.to_string()),
        "joining must not evict the bridge that was already routed"
    );
    assert_eq!(
        state.peer_agents.get(TEST_UUID_A).unwrap().mcp_session_id,
        "mcp-live",
        "delivery ownership stays put: two live siblings must not trade it \
             back and forth on every request"
    );
    assert_eq!(
        state
            .mcp
            .session_to_mcp
            .get(TEST_UUID_A)
            .map(|entry| entry.clone()),
        Some(vec!["mcp-live".to_string(), "mcp-sibling".to_string()])
    );
}

/// A second bridge can assert the PTY key while the first inherited the
/// tab's durable UUID. Both addresses still name the same recipient.
#[cfg(unix)]
#[tokio::test]
async fn mail_identity_two_addresses_on_one_pty_share_inbox() {
    let state = test_state();
    insert_managed_test_session(&state, TEST_UUID_B, TEST_SPAWN_CWD);
    state
        .session_maps
        .sessions
        .get(TEST_UUID_B)
        .unwrap()
        .lock()
        .display_name = Some("coordinator".to_string());
    state.bind_live_pty(TEST_UUID_A, TEST_UUID_B);
    state.session_maps.shell_states.insert(
        TEST_UUID_B.to_string(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_IDLE),
    );
    state.session_maps.session_states.insert(
        TEST_UUID_B.to_string(),
        crate::state::SessionState {
            agent_type: Some("ego".into()),
            ..Default::default()
        },
    );

    assert!(apply_initialize_identity(
        &state,
        "mcp-durable",
        Some(TEST_UUID_A)
    ));
    live_mcp_session(&state, "mcp-durable");
    assert!(apply_initialize_identity(
        &state,
        "mcp-pty-key",
        Some(TEST_UUID_B)
    ));
    register_peer(&state, TEST_UUID_A, "coordinator", "mcp-durable");
    register_peer(&state, TEST_UUID_B, "coordinator", "mcp-pty-key");
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-4466554400c1",
        "worker",
        "mcp-worker",
    );

    for (address, content) in [
        (TEST_UUID_A, "reply addressed to durable UUID"),
        (TEST_UUID_B, "reply addressed to PTY UUID"),
    ] {
        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action": "send", "to": address, "message": content}),
            Some("mcp-worker"),
        );
        assert_eq!(sent["delivered"], true, "send to {address}: {sent}");
    }

    for reader in ["mcp-durable", "mcp-pty-key"] {
        let inbox = handle_messaging(
            &state,
            &serde_json::json!({"action": "inbox", "since": 0}),
            Some(reader),
        );
        let contents: Vec<&str> = inbox["messages"]
            .as_array()
            .expect("registered recipient inbox")
            .iter()
            .filter_map(|message| message["content"].as_str())
            .collect();
        assert_eq!(
            contents,
            [
                "reply addressed to durable UUID",
                "reply addressed to PTY UUID"
            ],
            "reader {reader} must see both messages: {inbox}"
        );
    }

    let peers = handle_messaging(
        &state,
        &serde_json::json!({"action": "list_peers"}),
        Some("mcp-worker"),
    );
    let recipients = peers["peers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|peer| peer["session_id"] == TEST_UUID_B)
        .count();
    assert_eq!(recipients, 1, "one PTY must list one recipient: {peers}");

    // Ending the first bridge must leave its co-owner able to read mail
    // addressed by the PTY's display name and durable UUID.
    end_mcp_session(&state, "mcp-durable").await;
    let sent = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "to": "coordinator", "message": "reply after reconnect"
        }),
        Some("mcp-worker"),
    );
    assert_eq!(sent["delivered"], true, "{sent}");
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "since": 0}),
        Some("mcp-pty-key"),
    );
    assert!(
        inbox["messages"].as_array().is_some_and(|messages| messages
            .iter()
            .any(|message| message["content"] == "reply after reconnect")),
        "surviving bridge must read mail addressed by name: {inbox}"
    );
    assert!(apply_initialize_identity(
        &state,
        "mcp-pty-key",
        Some(TEST_UUID_B)
    ));
    let peers = handle_messaging(
        &state,
        &serde_json::json!({"action": "list_peers"}),
        Some("mcp-worker"),
    );
    assert_eq!(
        peers["peers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|peer| peer["session_id"] == TEST_UUID_B)
            .count(),
        1,
        "a repeated assertion must not restore a second recipient: {peers}"
    );
}

/// 1246-46e3 / 1246n: a child mails its coordinator by UUID and by the
/// register name list_peers prints. Catches: the name resolving to nothing
/// ("matched no tuic_session"), or mail filed where one bridge cannot read it.
#[cfg(unix)]
#[test]
fn mail_identity_child_reaches_coordinator_by_uuid_and_register_name() {
    let state = test_state();
    insert_managed_test_session(&state, TEST_UUID_B, TEST_SPAWN_CWD);
    state.bind_live_pty(TEST_UUID_A, TEST_UUID_B);
    assert!(apply_initialize_identity(
        &state,
        "mcp-durable",
        Some(TEST_UUID_A)
    ));
    live_mcp_session(&state, "mcp-durable");
    assert!(apply_initialize_identity(
        &state,
        "mcp-pty-key",
        Some(TEST_UUID_B)
    ));
    register_peer(&state, TEST_UUID_A, "coordinator", "mcp-durable");
    register_peer(&state, TEST_UUID_B, "coordinator", "mcp-pty-key");
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-4466554400c1",
        "child",
        "mcp-child",
    );

    for (address, content) in [
        (TEST_UUID_A, "by uuid"),
        ("coordinator", "by register name"),
    ] {
        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action": "send", "to": address, "message": content}),
            Some("mcp-child"),
        );
        assert!(sent.get("error").is_none(), "send to {address}: {sent}");
    }

    for reader in ["mcp-durable", "mcp-pty-key"] {
        let inbox = handle_messaging(
            &state,
            &serde_json::json!({"action": "inbox", "since": 0}),
            Some(reader),
        );
        let contents: Vec<&str> = inbox["messages"]
            .as_array()
            .expect("registered recipient inbox")
            .iter()
            .filter_map(|message| message["content"].as_str())
            .collect();
        assert_eq!(
            contents,
            ["by uuid", "by register name"],
            "reader {reader}: {inbox}"
        );
    }

    let peers = handle_messaging(
        &state,
        &serde_json::json!({"action": "list_peers"}),
        Some("mcp-child"),
    );
    let listed = peers["peers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|peer| peer["name"] == "coordinator")
        .count();
    assert_eq!(listed, 1, "one coordinator must be listed: {peers}");
}

#[cfg(unix)]
#[test]
fn mail_identity_different_live_ptys_keep_separate_inboxes() {
    let state = test_state();
    insert_managed_test_session(&state, TEST_UUID_A, TEST_SPAWN_CWD);
    insert_managed_test_session(&state, TEST_UUID_B, TEST_SPAWN_CWD);
    assert!(apply_initialize_identity(
        &state,
        "mcp-first",
        Some(TEST_UUID_A)
    ));
    live_mcp_session(&state, "mcp-first");
    assert!(apply_initialize_identity(
        &state,
        "mcp-second",
        Some(TEST_UUID_B)
    ));
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-4466554400c1",
        "worker",
        "mcp-worker",
    );

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_A, "message": "first PTY only"}),
        Some("mcp-worker"),
    );
    assert!(sent.get("error").is_none(), "{sent}");
    let first = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "since": 0}),
        Some("mcp-first"),
    );
    let second = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "since": 0}),
        Some("mcp-second"),
    );
    assert_eq!(first["messages"][0]["content"], "first PTY only");
    assert_eq!(
        second["count"], 0,
        "another PTY must not read the first peer's mail: {second}"
    );
}

/// The joined sibling is the bridge the agent actually talks through, so the
/// rename it performs must land instead of being refused as a takeover.
#[test]
fn register_from_joined_sibling_bridge_renames_shared_identity() {
    let state = test_state();
    apply_initialize_identity(&state, "mcp-live", Some(TEST_UUID_A));
    live_mcp_session(&state, "mcp-live");
    apply_initialize_identity(&state, "mcp-sibling", Some(TEST_UUID_A));

    let registered = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_A, "name": "rose-root-orchestrator"
        }),
        Some("mcp-sibling"),
    );

    assert_eq!(
        registered["ok"], true,
        "a co-owner of the identity must not be refused: {registered}"
    );
    assert_eq!(
        state.peer_agents.get(TEST_UUID_A).unwrap().name,
        "rose-root-orchestrator"
    );
    assert_eq!(
        state.peer_agents.get(TEST_UUID_A).unwrap().mcp_session_id,
        "mcp-live",
        "a rename must not move delivery ownership"
    );
}

/// The guard still has a job: a session with no route to the identity and no
/// header behind it is a stranger, not a sibling.
#[test]
fn register_rejects_takeover_from_unrouted_session_while_owner_is_live() {
    let state = test_state();
    apply_initialize_identity(&state, "mcp-live", Some(TEST_UUID_A));
    live_mcp_session(&state, "mcp-live");

    let rejected = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": TEST_UUID_A}),
        Some("mcp-stranger"),
    );

    assert!(
        rejected["error"]
            .as_str()
            .unwrap_or_default()
            .contains("already registered to another active MCP session"),
        "an unrouted claimant must still be refused: {rejected}"
    );
    assert_eq!(
        state.peer_agents.get(TEST_UUID_A).unwrap().mcp_session_id,
        "mcp-live"
    );
    assert!(
        !state.mcp.to_session.contains_key("mcp-stranger"),
        "a rejected claimant must gain no forward route"
    );
}

#[test]
fn initialize_identity_reclaims_stale_owner_and_retires_old_routing() {
    let state = test_state();
    assert!(apply_initialize_identity(
        &state,
        "mcp-old",
        Some(TEST_UUID_A)
    ));
    state.mcp.sessions.insert(
        "mcp-old".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now()
                - MCP_OWNER_ACTIVITY_GRACE
                - std::time::Duration::from_secs(1),
            is_claude_code: false,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: true,
            sse_generation: 0,
            repo_path: None,
        },
    );

    assert!(apply_initialize_identity(
        &state,
        "mcp-new",
        Some(TEST_UUID_A)
    ));
    assert_eq!(
        state.peer_agents.get(TEST_UUID_A).unwrap().mcp_session_id,
        "mcp-new"
    );
    assert!(
        state.mcp.to_session.get("mcp-old").is_none(),
        "stale owner must lose its forward route"
    );
    assert_eq!(
        state
            .mcp
            .session_to_mcp
            .get(TEST_UUID_A)
            .map(|entry| entry.clone()),
        Some(vec!["mcp-new".to_string()])
    );
}

/// Catches: short-lived bridges leave one protocol session per initialize
/// until the one-hour sweep, even after their peer route is replaced.
#[tokio::test]
async fn repeated_fresh_initialize_releases_stale_protocol_sessions() {
    let state = test_state();
    let mut headers = HeaderMap::new();
    headers.insert(TUIC_SESSION_HEADER, TEST_UUID_A.parse().unwrap());
    for _ in 0..12 {
        let response = mcp_post(
            State(state.clone()),
            CallerAuthority::from(loopback_addr()),
            headers.clone(),
            Json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "tuic-bridge"}}
            })),
        )
        .await
        .into_response();
        let sid = response
            .headers()
            .get(MCP_SESSION_HEADER)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let (channel, _) = tokio::sync::broadcast::channel(8);
        state
            .session_maps
            .messaging_channels
            .insert(sid.clone(), channel);
        state.mcp.sessions.get_mut(&sid).unwrap().last_activity = std::time::Instant::now()
            - MCP_OWNER_ACTIVITY_GRACE
            - std::time::Duration::from_secs(1);
    }
    assert_eq!(
        state.mcp.sessions.len(),
        1,
        "abandoned bridge sessions must not accumulate"
    );
    assert_eq!(state.mcp.session_to_mcp.get(TEST_UUID_A).unwrap().len(), 1);
    assert_eq!(state.mcp.to_session.len(), 1);
    assert_eq!(state.session_maps.messaging_channels.len(), 1);
}

#[test]
fn initialize_identity_refreshes_same_live_session_without_duplicate_route() {
    let state = test_state();
    apply_initialize_identity(&state, "mcp-dup", Some(TEST_UUID_A));
    live_mcp_session(&state, "mcp-dup");
    apply_initialize_identity(&state, "mcp-dup", Some(TEST_UUID_A));
    let reverse = state.mcp.session_to_mcp.get(TEST_UUID_A).unwrap();
    assert_eq!(
        reverse.iter().filter(|s| *s == "mcp-dup").count(),
        1,
        "same mcp session must not be pushed twice"
    );
}

/// Compatibility bar for the task handle: a classic MCP client parses the
/// spawn response by field name, so `task_id`/`poll_interval_ms` may only be
/// *added* — no pre-existing field may disappear or change type.
// Needs a runtime: the spawn path arms the initial-prompt watchdog and the
// reader thread through tokio.
#[tokio::test]
async fn spawn_response_adds_the_task_handle_without_touching_existing_fields() {
    let state = test_state();
    let spawned = handle_agent(
        &state,
        "127.0.0.1:1".parse().unwrap(),
        &serde_json::json!({
            "action": "spawn",
            "prompt": "task handle additivity",
            "binary_path": LONG_LIVED_TEST_BINARY,
            "cwd": TEST_SPAWN_CWD,
        }),
        Some("mcp-classic"),
    );
    if spawned["error"]
        .as_str()
        .is_some_and(|e| e.contains("Failed to open PTY"))
    {
        eprintln!("Skipping: PTY unavailable");
        return;
    }
    assert!(spawned.get("error").is_none(), "spawn failed: {spawned}");

    // Every field a pre-task client already read, with its original type.
    for key in ["session_id", "name"] {
        assert!(
            spawned[key].is_string(),
            "{key} must still be a string: {spawned}"
        );
    }
    assert!(spawned["server_ts"].is_u64(), "server_ts must stay numeric");

    // The additions.
    let task_id = spawned["task_id"]
        .as_str()
        .expect("task_id must be a string");
    assert_eq!(spawned["poll_interval_ms"], TASK_POLL_INTERVAL_MS);
    const {
        assert!(
            TASK_POLL_INTERVAL_MS >= 1000,
            "a lower floor lets a stuck orchestrator hot-loop the server"
        )
    };

    // The handle must actually resolve, be owned by this caller, and track the
    // session that was spawned.
    let rec = state.tasks.get(task_id).expect("task must exist");
    assert_eq!(rec.status, crate::tasks::TaskStatus::Working);
    assert_eq!(rec.kind, crate::tasks::TaskKind::AgentSpawn);
    assert_eq!(rec.owner, pending_parent_id("mcp-classic"));
    assert_eq!(
        rec.session_id.as_deref(),
        spawned["session_id"].as_str(),
        "the task must point at the spawned session"
    );
    drop(rec);

    handle_session(
        &state,
        &serde_json::json!({
            "action": "kill", "session_id": spawned["session_id"].as_str().unwrap()
        }),
        None,
    );
}

/// The whole point of the handle: poll the outcome without holding a wait
/// open. `get` must answer immediately at every stage of the task's life.
#[test]
fn task_get_reports_each_stage_without_blocking() {
    use crate::tasks::{TaskKind, TaskStatus, TaskUpdate};

    let state = test_state();
    let id = state
        .tasks
        .create(TaskKind::AgentSpawn, "peer-a", Some("sess-1"));
    state
        .mcp
        .to_session
        .insert("mcp-a".to_string(), "peer-a".to_string());

    let working = task_call(
        &state,
        "127.0.0.1:1",
        serde_json::json!({"action": "task_get", "task_id": id}),
        Some("mcp-a"),
    );
    assert_eq!(working["status"], "working");
    assert_eq!(working["poll_interval_ms"], TASK_POLL_INTERVAL_MS);
    assert!(
        working.get("result").is_none() && working.get("status_message").is_none(),
        "absent optional fields are omitted, not null: {working}"
    );

    state
        .tasks
        .set_status(
            &id,
            TaskStatus::Completed,
            TaskUpdate {
                result: Some(serde_json::json!({"exit_code": 0})),
                status_message: Some("done".to_string()),
                ..Default::default()
            },
        )
        .expect("transition");

    let done = task_call(
        &state,
        "127.0.0.1:1",
        serde_json::json!({"action": "task_get", "task_id": id}),
        Some("mcp-a"),
    );
    assert_eq!(done["status"], "completed");
    assert_eq!(done["result"]["exit_code"], 0);
    assert_eq!(done["status_message"], "done");
}

/// An orchestrator that spawns before it registers is stamped with its pending
/// id; auto-binding afterwards changes its specific identity, and it must not
/// lose the handle it was already handed.
#[test]
fn a_handle_survives_the_caller_binding_a_tuic_identity_later() {
    use crate::tasks::TaskKind;

    let state = test_state();
    // Spawned while unbound: owner is the pending alias.
    let id = state.tasks.create(
        TaskKind::AgentSpawn,
        &task_owner_identity(None, Some("mcp-late")),
        None,
    );
    assert_eq!(
        state.tasks.get(&id).unwrap().owner,
        pending_parent_id("mcp-late")
    );

    // Now it binds a real TUIC identity on the same MCP session.
    state
        .mcp
        .to_session
        .insert("mcp-late".to_string(), TEST_UUID_A.to_string());

    let got = task_call(
        &state,
        "127.0.0.1:1",
        serde_json::json!({"action": "task_get", "task_id": id}),
        Some("mcp-late"),
    );
    assert_eq!(
        got["status"], "working",
        "own handle must stay reachable: {got}"
    );
}

#[test]
fn initialize_identity_preserves_registered_name_across_reconnect() {
    let state = test_state();
    // Agent explicitly registers with a friendly name.
    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_B, "name": "worker-1"
        }),
        Some("mcp-reg"),
    );
    // Bridge reconnects → auto-bind with a fresh mcp session id.
    apply_initialize_identity(&state, "mcp-reconnect", Some(TEST_UUID_B));
    assert_eq!(
        state.peer_agents.get(TEST_UUID_B).unwrap().name,
        "worker-1",
        "auto-bind must not clobber a registered display name"
    );
}

#[test]
fn refresh_mcp_session_repairs_lost_peer_binding() {
    let state = test_state();
    state.mcp.sessions.insert(
        "mcp-stale".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            is_claude_code: false,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: false,
            sse_generation: 0,
            repo_path: None,
        },
    );

    refresh_mcp_session(&state, "mcp-stale", false, Some(TEST_UUID_A));

    assert_eq!(
        state
            .mcp
            .to_session
            .get("mcp-stale")
            .map(|entry| entry.value().clone()),
        Some(TEST_UUID_A.to_string())
    );
    assert!(state.peer_agents.contains_key(TEST_UUID_A));
}

#[test]
fn register_still_binds_after_refactor() {
    // Guards explicit register on the shared locked live-owner policy.
    let state = test_state();
    let r = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_A, "name": "w"
        }),
        Some("mcp-reg-1"),
    );
    assert_eq!(r["ok"], true);
    assert_eq!(
        state
            .mcp
            .to_session
            .get("mcp-reg-1")
            .map(|v| v.value().clone()),
        Some(TEST_UUID_A.to_string())
    );
    assert_eq!(state.peer_agents.get(TEST_UUID_A).unwrap().name, "w");
}

#[test]
fn headerless_register_generates_stable_mcp_scoped_identity_without_pty() {
    let state = test_state();
    let first = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "name": "external"}),
        Some("mcp-external"),
    );
    assert_eq!(first["ok"], true);
    assert_eq!(first["identity_generated"], true);
    let generated = first["tuic_session"].as_str().unwrap();
    assert!(is_valid_uuid(generated));
    assert!(
        state.session_maps.sessions.is_empty(),
        "registration must not create a PTY"
    );
    assert_eq!(
        state
            .mcp
            .to_session
            .get("mcp-external")
            .map(|entry| entry.value().clone()),
        Some(generated.to_string())
    );

    let second = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "path": "/repo"}),
        Some("mcp-external"),
    );
    assert_eq!(second["tuic_session"], generated);
    assert_eq!(second["identity_generated"], false);
    assert_eq!(
        second["name"], "external",
        "omission must preserve the name"
    );
    assert_eq!(
        state.peer_agents.get(generated).unwrap().project.as_deref(),
        Some("/repo")
    );
}

/// The read cursor is per-identity state like the inbox it indexes, so it has
/// to travel with the mail. Left behind, the replacing identity starts at 0
/// and its first `inbox` hands back every migrated message as if it were new.
#[test]
fn replaces_carries_the_read_cursor_so_migrated_mail_is_not_replayed() {
    let state = test_state();
    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_B, "name": "root"
        }),
        Some("mcp-old-connection"),
    );
    state.push_agent_inbox(
        TEST_UUID_B,
        crate::state::AgentMessage {
            id: "msg-already-read".to_string(),
            from_tuic_session: "worker".to_string(),
            from_name: "worker".to_string(),
            content: "results".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );
    let first_read = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-old-connection"),
    );
    assert_eq!(first_read["count"], 1, "the old identity read its mail");

    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register",
            "tuic_session": TEST_UUID_A,
            "name": "root",
            "replaces": TEST_UUID_B,
        }),
        Some("mcp-new-connection"),
    );

    let after_handoff = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-new-connection"),
    );
    assert_eq!(
        after_handoff["count"], 0,
        "mail the superseded identity had already read must not come back as new"
    );
    assert!(
        !state.agent_read_cursor.contains_key(TEST_UUID_B),
        "a retired identity must not leave its cursor behind"
    );
}

#[tokio::test]
async fn ending_an_mcp_session_drops_the_read_cursor_with_the_inbox() {
    let state = test_state();
    let registered = handle_messaging(
        &state,
        &serde_json::json!({"action": "register"}),
        Some("mcp-cursor-teardown"),
    );
    let generated = registered["tuic_session"].as_str().unwrap().to_string();
    state.push_agent_inbox(
        &generated,
        crate::state::AgentMessage {
            id: "msg-read".to_string(),
            from_tuic_session: "worker".to_string(),
            from_name: "worker".to_string(),
            content: "results".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );
    handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-cursor-teardown"),
    );
    assert!(state.agent_read_cursor.contains_key(&generated));

    let mut headers = HeaderMap::new();
    headers.insert(MCP_SESSION_HEADER, "mcp-cursor-teardown".parse().unwrap());
    let _ = mcp_delete(State(Arc::clone(&state)), headers).await;

    assert!(
        !state.agent_read_cursor.contains_key(&generated),
        "the cursor indexes an inbox that teardown just deleted — it cannot outlive it"
    );
}

fn join_two_bridges_to_one_pty(state: &Arc<AppState>) {
    apply_initialize_identity(state, "mcp-primary", Some(TEST_UUID_A));
    live_mcp_session(state, "mcp-primary");
    apply_initialize_identity(state, "mcp-sibling", Some(TEST_UUID_A));
    live_mcp_session(state, "mcp-sibling");
    state.orchestrator_peers.insert(TEST_UUID_A.to_string());
    state.push_agent_inbox(
        TEST_UUID_A,
        crate::state::AgentMessage {
            id: "msg-shared".to_string(),
            from_tuic_session: "worker".to_string(),
            from_name: "worker".to_string(),
            content: "preflight done".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );
}

/// The reported symptom: the agent talks through the second bridge, so a
/// locked-out sibling answers "You are not registered" to every inbox read
/// while its mail piles up under the identity it cannot reach.
#[test]
fn joined_sibling_bridge_reads_the_shared_inbox() {
    let state = test_state();
    join_two_bridges_to_one_pty(&state);

    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "since": 0}),
        Some("mcp-sibling"),
    );

    assert!(
        inbox.get("error").is_none(),
        "a joined sibling must not be told it is unregistered: {inbox}"
    );
    assert_eq!(
        inbox["messages"][0]["id"], "msg-shared",
        "both bridges in one PTY read the same mailbox: {inbox}"
    );
}

/// A bridge joining while the last co-owner tears the identity down must not
/// end up holding a route to a peer that no longer exists — that is the shape
/// of every silent-delivery-loss bug in this module.
#[tokio::test]
async fn joining_a_bridge_while_the_owner_tears_down_leaves_no_dangling_route() {
    // One state for every round, an identity of its own in each: building an
    // AppState per round made the loop cost 200 database fixtures, which the
    // Windows runner could not finish in time.
    let state = test_state();
    for round in 0..200 {
        let identity = uuid::Uuid::new_v4().to_string();
        let identity = identity.as_str();
        let primary = format!("mcp-primary-{round}");
        let joiner_session = format!("mcp-joiner-{round}");
        apply_initialize_identity(&state, &primary, Some(identity));
        live_mcp_session(&state, &primary);

        let joiner_state = Arc::clone(&state);
        let joiner_name = joiner_session.clone();
        let joiner_identity = identity.to_string();
        let joiner = tokio::task::spawn_blocking(move || {
            apply_initialize_identity(&joiner_state, &joiner_name, Some(&joiner_identity));
        });
        end_mcp_session(&state, &primary).await;
        joiner.await.expect("joining task panicked");

        if state.mcp.to_session.contains_key(joiner_session.as_str()) {
            assert!(
                state.peer_agents.contains_key(identity),
                "round {round}: the joiner kept a route to an identity that was torn down"
            );
            assert!(
                state
                    .mcp
                    .session_to_mcp
                    .get(identity)
                    .is_some_and(|reverse| reverse.iter().any(|s| s == &joiner_session)),
                "round {round}: forward route with no reverse entry to clean it up"
            );
        } else {
            assert!(
                !state.peer_agents.contains_key(identity),
                "round {round}: identity survived with nobody routed to it"
            );
        }
    }
}

/// Critic 1148. `tuic` now sends DELETE when every CLI call ends, so the last
/// (often only) protocol session of a PTY identity is torn down after each
/// command. The reaper keeps an identity with a live PTY addressable
/// (`peer_identity_is_reapable`); DELETE must not destroy what the reaper
/// keeps. Catches: mail for a live terminal deleted after every `tuic agent
/// send` run from that terminal, so a reply finds no peer and no inbox.
#[cfg(unix)]
#[tokio::test]
async fn ending_the_only_cli_session_of_a_live_pty_keeps_its_peer_and_mail() {
    let state = test_state();
    insert_managed_test_session(&state, "pty-cli-owner", "/tmp");
    state.bind_live_pty(TEST_UUID_A, "pty-cli-owner");
    apply_initialize_identity(&state, "mcp-cli-call", Some(TEST_UUID_A));
    live_mcp_session(&state, "mcp-cli-call");
    state.push_agent_inbox(
        TEST_UUID_A,
        crate::state::AgentMessage {
            id: "msg-reply".to_string(),
            from_tuic_session: "worker".to_string(),
            from_name: "worker".to_string(),
            content: "reply to the CLI caller".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );

    end_mcp_session(&state, "mcp-cli-call").await;

    assert!(
        state.peer_agents.contains_key(TEST_UUID_A),
        "a PTY that is still alive must stay addressable after its CLI session ends"
    );
    assert!(
        state
            .agent_inbox
            .get(TEST_UUID_A)
            .is_some_and(|inbox| inbox.iter().any(|m| m.id == "msg-reply")),
        "mail for a live terminal must survive the CLI call that opened the session"
    );
    assert!(!state.mcp.to_session.contains_key("mcp-cli-call"));
}

/// Critic 1148. The pid header is client-controlled and reaches the log.
/// Catches: a validator using `char::is_numeric` or a length check on the
/// wrong side, letting signs, hex, exponents, whitespace, non-ASCII or
/// multi-line values through, or dropping a legitimate 10-digit pid.
#[test]
fn client_pid_header_accepts_only_ascii_digit_runs_up_to_ten() {
    let value = |bytes: &[u8]| {
        let mut headers = HeaderMap::new();
        headers.insert(
            CLIENT_PID_HEADER,
            axum::http::HeaderValue::from_bytes(bytes).unwrap(),
        );
        headers
    };
    assert_eq!(client_pid_header(&value(b"4294967295")), "4294967295");
    assert_eq!(client_pid_header(&value(b"1")), "1");
    for rejected in [
        &b"+123"[..],
        b"-1",
        b"0x1f",
        b"1e5",
        b"12 34",
        b" 123",
        b"123 ",
        b"12\t34",
        b"12\"34",
        b"\xef\xbc\x91\xef\xbc\x92",
        b"\xff",
    ] {
        assert_eq!(
            client_pid_header(&value(rejected)),
            "",
            "{:?} must not reach the log",
            String::from_utf8_lossy(rejected)
        );
    }
    let mut two = HeaderMap::new();
    two.append(CLIENT_PID_HEADER, "111".parse().unwrap());
    two.append(CLIENT_PID_HEADER, "222".parse().unwrap());
    assert_eq!(client_pid_header(&two), "111");
}

#[test]
fn register_renames_auto_bound_caller_without_hijack_rejection() {
    // After the initialize auto-bind, the SAME mcp session may still call
    // register to set a friendly name/project. The live-hijack guard must
    // not treat this as a hijack (prior binding is its own session).
    let state = test_state();
    apply_initialize_identity(&state, "mcp-self", Some(TEST_UUID_A));
    // Simulate the mcp session being live (guard checks mcp_sessions).
    state.mcp.sessions.insert(
        "mcp-self".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            is_claude_code: false,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: false,
            sse_generation: 0,
            repo_path: None,
        },
    );
    let r = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_A, "name": "renamed"
        }),
        Some("mcp-self"),
    );
    assert_eq!(r["ok"], true, "self-rename after auto-bind must succeed");
    assert_eq!(state.peer_agents.get(TEST_UUID_A).unwrap().name, "renamed");
}

/// An agent that registered a made-up UUID must be able to repair itself by
/// announcing the `$TUIC_SESSION` TUIC actually injected. The bound identity
/// resolves to no terminal; the announced one does. Refusing the real identity
/// to protect the phantom is how an orchestrator loses every reply it is owed.
#[cfg(unix)]
#[test]
fn register_accepts_the_real_identity_over_a_bound_phantom() {
    let state = test_state();
    let mcp = "mcp-self-repair";
    insert_managed_test_session(&state, "pty-repair", "/tmp");
    state.bind_live_pty(TEST_UUID_A, "pty-repair");

    // First registration files the caller under a fabricated identity.
    let phantom = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_B, "name": "orchestrator"
        }),
        Some(mcp),
    );
    assert_eq!(phantom["ok"], true);
    assert_eq!(phantom["terminal"], false, "the phantom has no terminal");

    // Self-repair: same MCP session announces the identity that owns the PTY.
    let repaired = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_A, "name": "orchestrator"
        }),
        Some(mcp),
    );
    assert_eq!(
        repaired["ok"], true,
        "an identity backed by a live PTY must win over a bound one that is not: {repaired}"
    );
    assert_eq!(
        repaired["terminal"], true,
        "after the repair the peer must report a terminal: {repaired}"
    );
    assert_eq!(
        state
            .mcp
            .to_session
            .get(mcp)
            .map(|e| e.value().clone())
            .unwrap_or_default(),
        TEST_UUID_A,
        "routing must follow the repaired identity"
    );
}

/// The mirror case: a caller already bound to an identity that owns a PTY may
/// not wander off to an invented one, and the refusal must name the identity
/// it should be using instead of just stating that something is bound.
#[cfg(unix)]
#[test]
fn register_rejects_a_fabricated_identity_and_names_the_real_one() {
    let state = test_state();
    let mcp = "mcp-fabricator";
    insert_managed_test_session(&state, "pty-real", "/tmp");
    state.bind_live_pty(TEST_UUID_A, "pty-real");
    apply_initialize_identity(&state, mcp, Some(TEST_UUID_A));

    let rejected = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_B, "name": "orchestrator"
        }),
        Some(mcp),
    );
    let error = rejected["error"].as_str().unwrap_or_default();
    assert!(
        !error.is_empty(),
        "a fabricated identity must not be accepted while a real one is bound: {rejected}"
    );
    assert!(
        error.contains(TEST_UUID_A),
        "the refusal must name the identity to use, got: {error}"
    );
    assert_eq!(
        state
            .mcp
            .to_session
            .get(mcp)
            .map(|e| e.value().clone())
            .unwrap_or_default(),
        TEST_UUID_A,
        "the real binding must survive the rejected call"
    );
}

/// Repairing an identity must not strand the mail already sent to the phantom —
/// those are exactly the replies the caller was missing — and must not leave the
/// dead address in `list_peers` for workers to keep writing to.
#[cfg(unix)]
#[test]
fn repairing_an_identity_carries_its_mail_over_and_retires_the_phantom() {
    let state = test_state();
    let mcp = "mcp-carryover";
    insert_managed_test_session(&state, "pty-carryover", "/tmp");
    state.bind_live_pty(TEST_UUID_A, "pty-carryover");
    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_B, "name": "orchestrator"
        }),
        Some(mcp),
    );
    state.push_agent_inbox(
        TEST_UUID_B,
        crate::state::AgentMessage {
            id: "msg-stranded".to_string(),
            from_tuic_session: "worker".to_string(),
            from_name: "worker".to_string(),
            content: "findings ready".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );

    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_A, "name": "orchestrator"
        }),
        Some(mcp),
    );

    assert!(
        state.peer_agents.get(TEST_UUID_B).is_none(),
        "the abandoned terminal-less identity must not stay addressable"
    );
    let carried = state
        .agent_inbox
        .get(TEST_UUID_A)
        .map(|inbox| inbox.iter().any(|m| m.content == "findings ready"))
        .unwrap_or(false);
    assert!(
        carried,
        "mail buffered under the phantom must survive the repair"
    );
}

/// Catches: the identity handoff replaying a child's old BLOCKED mail through the
/// hold-tracking push, which re-sets a hold the parent already released by
/// answering, so the child is kept open for ever.
#[cfg(unix)]
#[test]
fn repairing_an_identity_does_not_resurrect_a_released_blocked_hold() {
    let state = test_state();
    let mcp = "mcp-replay-hold";
    insert_managed_test_session(&state, "pty-replay-hold", "/tmp");
    state.bind_live_pty(TEST_UUID_A, "pty-replay-hold");
    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_B, "name": "orchestrator"
        }),
        Some(mcp),
    );
    state.orchestrator_peers.insert(TEST_UUID_B.to_string());
    state
        .session_maps
        .session_parent
        .insert("blocked-child".to_string(), TEST_UUID_B.to_string());
    state.push_agent_inbox(
        TEST_UUID_B,
        crate::state::AgentMessage {
            id: "msg-blocked".to_string(),
            from_tuic_session: "blocked-child".to_string(),
            from_name: "child".to_string(),
            content: "BLOCKED: box down".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );
    assert!(
        state
            .child_obligations
            .get("blocked-child")
            .is_some_and(|o| o.status == crate::agent_health::Owed::Blocked)
    );
    // The parent answered through the terminal.
    state.open_child_obligation("blocked-child", "parent-answer");

    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_A, "name": "orchestrator"
        }),
        Some(mcp),
    );

    assert!(
        state
            .agent_inbox
            .get(TEST_UUID_A)
            .is_some_and(|inbox| inbox.iter().any(|m| m.id == "msg-blocked")),
        "the old mail must still be carried over"
    );
    assert!(
        !state
            .child_obligations
            .get("blocked-child")
            .is_some_and(|o| o.status == crate::agent_health::Owed::Blocked)
    );
}

/// A caller that reconnects and registers a NEW uuid arrives with no implicit
/// link to its old identity, so its inbox used to be stranded with nobody told.
/// `replaces` is how it says which identity it supersedes — guessing by name
/// is not an option, since peer identity decides who may read whose mail.
#[cfg(unix)]
#[test]
fn replaces_carries_mail_over_from_a_new_protocol_session() {
    let state = test_state();
    insert_managed_test_session(&state, "pty-replaces", "/tmp");
    state.bind_live_pty(TEST_UUID_A, "pty-replaces");
    // The old identity registers on its own (now gone) connection.
    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_B, "name": "root"
        }),
        Some("mcp-old-connection"),
    );
    state.push_agent_inbox(
        TEST_UUID_B,
        crate::state::AgentMessage {
            id: "msg-orphan".to_string(),
            from_tuic_session: "worker".to_string(),
            from_name: "worker".to_string(),
            content: "results".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );

    // A different protocol session claims the new identity: previously_bound is
    // None here, so only `replaces` can tie the two together.
    let response = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register",
            "tuic_session": TEST_UUID_A,
            "name": "root",
            "replaces": TEST_UUID_B,
        }),
        Some("mcp-new-connection"),
    );

    assert_eq!(response["superseded_identity"], TEST_UUID_B);
    assert_eq!(response["mail_migrated"], 1);
    assert!(state.peer_agents.get(TEST_UUID_B).is_none());
    let carried = state
        .agent_inbox
        .get(TEST_UUID_A)
        .map(|inbox| inbox.iter().any(|m| m.content == "results"))
        .unwrap_or(false);
    assert!(carried, "orphaned mail must reach the replacing identity");
}

/// The other half of the contract: an identity that still owns a live PTY is a
/// reachable peer, not an abandoned one. Taking its mail would strand a working
/// agent — so nothing moves, and the caller is told in so many words instead of
/// the silent early return this used to be.
#[cfg(unix)]
#[test]
fn replaces_refuses_to_take_mail_from_a_live_identity_and_says_so() {
    let state = test_state();
    insert_managed_test_session(&state, "pty-new", "/tmp");
    state.bind_live_pty(TEST_UUID_A, "pty-new");
    insert_managed_test_session(&state, "pty-still-alive", "/tmp");
    state.bind_live_pty(TEST_UUID_B, "pty-still-alive");
    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_B, "name": "root"
        }),
        Some("mcp-live-owner"),
    );
    state.push_agent_inbox(
        TEST_UUID_B,
        crate::state::AgentMessage {
            id: "msg-theirs".to_string(),
            from_tuic_session: "worker".to_string(),
            from_name: "worker".to_string(),
            content: "not yours".to_string(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );

    let response = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register",
            "tuic_session": TEST_UUID_A,
            "name": "root",
            "replaces": TEST_UUID_B,
        }),
        Some("mcp-claimant"),
    );

    assert_eq!(response["mail_migrated"], 0);
    assert_eq!(response["mail_stranded"], 1);
    assert!(
        response["identity_warning"]
            .as_str()
            .unwrap_or_default()
            .contains("live PTY"),
        "the skip must be reported, not silent: {:?}",
        response["identity_warning"]
    );
    let kept = state
        .agent_inbox
        .get(TEST_UUID_B)
        .map(|inbox| inbox.iter().any(|m| m.content == "not yours"))
        .unwrap_or(false);
    assert!(kept, "a live peer keeps its own mail");
    assert!(
        state.peer_agents.get(TEST_UUID_B).is_some(),
        "a live peer must stay addressable"
    );
}

/// `delivered_via_channel` reported one sub-route but read as a delivery
/// verdict, so `false` next to a confirming `delivery_path` was pure noise.
/// `delivery_path` is now the single source of truth for the route.
#[test]
fn send_reports_the_route_only_through_delivery_path() {
    let state = test_state();
    handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": TEST_UUID_A, "name": "sender"}),
        Some("mcp-route-sender"),
    );
    handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": TEST_UUID_B, "name": "peer"}),
        Some("mcp-route-peer"),
    );

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "to": TEST_UUID_B, "message": "hello"
        }),
        Some("mcp-route-sender"),
    );

    assert_eq!(result["delivery_path"], "inbox_only");
    assert!(
        result.get("delivered_via_channel").is_none(),
        "the ambiguous field must be gone from the send response: {result:?}"
    );
}

/// A `send` landing in the middle of the retire must not vanish. The retire
/// mutates several maps; without a shared critical section a message could
/// be buffered under an identity that is deleted a moment later, which is
/// exactly the silent drop the repair set out to end. Either the message
/// reaches the repaired inbox, or the send is refused — never neither.
#[test]
fn a_send_racing_the_retire_is_never_silently_dropped() {
    const ROUNDS: usize = 300;

    // One state for every round, three identities of their own in each: building
    // an AppState per round made the loop cost 300 database fixtures, which the
    // Windows runner could not finish in time.
    let state = test_state();
    for round in 0..ROUNDS {
        let sender = uuid::Uuid::new_v4().to_string();
        let phantom = uuid::Uuid::new_v4().to_string();
        let repaired = uuid::Uuid::new_v4().to_string();
        register_peer(
            &state,
            &sender,
            &format!("sender-{round}"),
            &format!("mcp-sender-{round}"),
        );
        register_peer(
            &state,
            &phantom,
            &format!("phantom-{round}"),
            &format!("mcp-phantom-{round}"),
        );
        register_peer(
            &state,
            &repaired,
            &format!("repaired-{round}"),
            &format!("mcp-repaired-{round}"),
        );

        let send_state = Arc::clone(&state);
        let content = format!("payload-{round}");
        let sent = content.clone();
        let send_phantom = phantom.clone();
        let send_mcp = format!("mcp-sender-{round}");
        let sender_thread = std::thread::spawn(move || {
            handle_messaging(
                &send_state,
                &serde_json::json!({
                    "action": "send", "to": send_phantom, "message": sent
                }),
                Some(&send_mcp),
            )
        });

        let retire_state = Arc::clone(&state);
        let (retire_phantom, retire_repaired) = (phantom.clone(), repaired.clone());
        let retire_thread = std::thread::spawn(move || {
            retire_repaired_phantom_identity(&retire_state, &retire_phantom, &retire_repaired);
        });

        let send_result = sender_thread.join().expect("send thread panicked");
        retire_thread.join().expect("retire thread panicked");

        let accepted = send_result.get("error").is_none();
        let in_repaired = state
            .agent_inbox
            .get(repaired.as_str())
            .map(|inbox| inbox.iter().any(|m| m.content == content))
            .unwrap_or(false);
        let stranded = state
            .agent_inbox
            .get(phantom.as_str())
            .map(|inbox| inbox.iter().any(|m| m.content == content))
            .unwrap_or(false);

        assert!(
            !stranded,
            "round {round}: message left in the retired phantom's inbox, addressable by nobody"
        );
        if accepted {
            assert!(
                in_repaired,
                "round {round}: send reported success but the message reached no inbox"
            );
        }
    }
}

/// After the repair the peer is addressable in the normal sense: `send` must
/// resolve it to the live PTY rather than parking the message in the inbox.
#[cfg(unix)]
#[test]
fn send_reaches_a_repaired_peer_through_its_terminal() {
    let state = test_state();
    insert_managed_test_session(&state, "pty-addressable", "/tmp");
    state.session_maps.shell_states.insert(
        "pty-addressable".to_string(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_IDLE),
    );
    state.session_maps.session_states.insert(
        "pty-addressable".to_string(),
        crate::state::SessionState {
            agent_type: Some("ego".into()),
            ..Default::default()
        },
    );
    state.bind_live_pty(TEST_UUID_A, "pty-addressable");
    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_B, "name": "orchestrator"
        }),
        Some("mcp-recipient"),
    );
    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": TEST_UUID_A, "name": "orchestrator"
        }),
        Some("mcp-recipient"),
    );

    let sender_tuic = "550e8400-e29b-41d4-a716-4466554400c1";
    register_peer(&state, sender_tuic, "worker", "mcp-worker");
    let sent = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "to": TEST_UUID_A, "message": "findings ready"
        }),
        Some("mcp-worker"),
    );
    assert_eq!(sent["delivered"], true, "delivery must succeed: {sent}");
    assert_eq!(
        sent["delivery_path"], "wake_notification_and_inbox",
        "the terminal must be woken, not left with the message sitting unread in the inbox: {sent}"
    );
    assert_eq!(
        sent["recipient_state"]["shell_state"], "idle",
        "recipient_state is only reported for a real managed PTY: {sent}"
    );
}

// N2 ACP mail seam: active waits and idle wakes share the workflow inbox copy.
#[tokio::test]
async fn workflow_completion_reaches_active_acp_wait() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "workflow-bot", "mcp-workflow-wait");
    let _journal = state.acp.test_peer_journal(TEST_UUID_A);
    let waiting_state = state.clone();
    let mut waiter = tokio::spawn(async move {
        handle_agent_wait(
            &waiting_state,
            &serde_json::json!({"action":"wait","timeout_ms":30_000}),
            Some("mcp-workflow-wait"),
        )
        .await
    });
    // Setup has its own bound; the delivery deadline starts after the wait owns mail.
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !state.has_active_agent_waiter(TEST_UUID_A) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("ACP wait registration");
    assert_eq!(
        crate::mail_subscriptions::accept_and_wake_workflow_event(
            &state,
            "active-wait-run",
            31,
            TEST_UUID_A,
            "Workflow completed (delivered)",
        ),
        Ok(crate::mail_subscriptions::WorkflowMailWake::InboxOnly)
    );
    let response = tokio::time::timeout(std::time::Duration::from_secs(5), &mut waiter).await;
    if response.is_err() {
        waiter.abort();
    }
    let response = response
        .expect("journal-only completion returns before the wait timeout")
        .unwrap();
    assert_eq!(response["met"], true);
    assert_eq!(response["timed_out"], false);
    assert_eq!(response["new_messages"], 1);
    assert_eq!(
        response["messages"][0]["id"],
        "tuic-workflow-active-wait-run:31"
    );
    assert_eq!(
        response["messages"][0]["content"],
        "Workflow completed (delivered)"
    );
    assert_eq!(response["next_since"], response["messages"][0]["timestamp"]);
    assert_eq!(state.agent_inbox.get(TEST_UUID_A).unwrap().len(), 1);
    let again = handle_agent_wait(
        &state,
        &serde_json::json!({"action":"wait","timeout_ms":20}),
        Some("mcp-workflow-wait"),
    )
    .await;
    assert_eq!(
        again,
        serde_json::json!({"met":false,"timed_out":true,"new_messages":0,
        "next_since":response["next_since"]})
    );
    assert_eq!(
        handle_messaging(
            &state,
            &serde_json::json!({"action":"inbox"}),
            Some("mcp-workflow-wait")
        )["count"],
        0
    );
    // An accepted wake is not a read: its next turn must still receive the body.
    crate::mail_subscriptions::accept_and_wake_workflow_event(
        &state,
        "active-wait-run",
        32,
        TEST_UUID_A,
        "Next completion",
    )
    .unwrap();
    let after_wake = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox","limit":1}),
        Some("mcp-workflow-wait"),
    );
    assert_eq!(after_wake["messages"][0]["content"], "Next completion");
    assert_eq!(after_wake["count"], 1);
    assert_eq!(
        handle_messaging(
            &state,
            &serde_json::json!({"action":"inbox"}),
            Some("mcp-workflow-wait")
        )["count"],
        0
    );
    // Byte pages must not consume a durable body before the complete snapshot.
    let long_body = "completion ".repeat(300);
    crate::mail_subscriptions::accept_and_wake_workflow_event(
        &state,
        "active-wait-run",
        33,
        TEST_UUID_A,
        &long_body,
    )
    .unwrap();
    let mut page = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox","byte_budget":1024}),
        Some("mcp-workflow-wait"),
    );
    assert!(page["continuation"].is_string());
    let since = state
        .agent_read_cursor
        .get(TEST_UUID_A)
        .map_or(0, |cursor| *cursor);
    let snapshot = state.read_agent_inbox(TEST_UUID_A, since, 100, false);
    assert_eq!(snapshot.0.len(), 1, "a partial byte page is not a read");
    crate::mail_subscriptions::accept_and_wake_workflow_event(
        &state,
        "active-wait-run",
        34,
        TEST_UUID_A,
        "Later completion",
    )
    .unwrap();
    let mut text = page["chunk"].as_str().unwrap().to_owned();
    for _ in 0..20 {
        let Some(continuation) = page["continuation"].as_str() else {
            break;
        };
        page = handle_messaging(
            &state,
            &serde_json::json!({"action":"inbox","byte_budget":1024,"continuation":continuation}),
            Some("mcp-workflow-wait"),
        );
        text.push_str(page["chunk"].as_str().unwrap());
    }
    assert_eq!(page["continuation"], serde_json::Value::Null);
    let reconstructed: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(reconstructed["messages"][0]["content"], long_body);
    let last = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-workflow-wait"),
    );
    assert_eq!(last["count"], 1);
    assert_eq!(last["messages"][0]["content"], "Later completion");
}

/// Catches: workflow mail reaches a replacement identity during repair.
#[test]
fn repaired_identity_receives_ordinary_mail_not_workflow_mail() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "old", "mcp-repair-workflow");
    state.push_agent_inbox(TEST_UUID_A, acp_mail("ordinary-1", "child", "RESULT task"));
    crate::mail_subscriptions::accept_and_wake_workflow_event(
        &state,
        "repair-run",
        1,
        TEST_UUID_A,
        "Workflow done",
    )
    .unwrap();
    assert_eq!(
        retire_repaired_phantom_identity(&state, TEST_UUID_A, TEST_UUID_B),
        super::super::mcp_transport_peer::IdentityHandoff::Migrated { messages: 1 }
    );
    let messages = state.read_agent_inbox(TEST_UUID_B, 0, 100, false).0;
    assert_eq!(
        messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        vec!["ordinary-1"]
    );
    let journal = crate::db::open(&state.data_dir.join(crate::db::MAIL_DB)).unwrap();
    let rows: Vec<(String, String)> = journal
        .prepare("SELECT recipient,kind FROM mail_events WHERE id='tuic-workflow-repair-run:1'")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows, vec![(TEST_UUID_A.to_owned(), "workflow".to_owned())]);
    assert_eq!(
        journal
            .query_row(
                "SELECT recipient FROM workflow_mail_receipts WHERE run_id='repair-run'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        TEST_UUID_A
    );
}

fn acp_mail(id: &str, from_name: &str, content: &str) -> crate::state::AgentMessage {
    crate::state::AgentMessage {
        id: id.into(),
        from_tuic_session: TEST_UUID_B.into(),
        from_name: from_name.into(),
        content: content.into(),
        timestamp: 1_000,
        report: None,
        delivered_via_channel: false,
    }
}

/// N2 ACP mail seam. Catches: the first start of a build with the durable ACP
/// reader hands a chat all the peer mail that it already read in the old build.
#[test]
fn acp_inbox_does_not_replay_peer_mail_of_an_older_build() {
    let state = test_state();
    {
        // The layout and rows that the previous build left on disk.
        let journal =
            crate::db::open(&state.data_dir.join(crate::db::MAIL_DB)).expect("open old journal");
        journal
            .execute_batch(
                "CREATE TABLE mail_heads(recipient TEXT PRIMARY KEY, head INTEGER NOT NULL);
                 CREATE TABLE mail_events(
                     recipient TEXT NOT NULL, seq INTEGER NOT NULL, id TEXT NOT NULL,
                     kind TEXT NOT NULL, body TEXT NOT NULL,
                     PRIMARY KEY(recipient,seq), UNIQUE(recipient,id));",
            )
            .unwrap();
        let body = serde_json::to_string(&acp_mail("old-1", "child", "RESULT old task")).unwrap();
        journal
            .execute("INSERT INTO mail_heads VALUES(?1,1)", [TEST_UUID_A])
            .unwrap();
        journal
            .execute(
                "INSERT INTO mail_events VALUES(?1,1,'old-1','mail',?2)",
                [TEST_UUID_A, body.as_str()],
            )
            .unwrap();
    }
    register_peer(&state, TEST_UUID_A, "chat", "mcp-old-mail");
    let _journal = state.acp.test_peer_journal(TEST_UUID_A);
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-old-mail"),
    );
    assert_eq!(inbox["messages"], serde_json::json!([]), "{inbox}");
}

/// N2 ACP mail seam. Catches: an ACP parent reads every superseded lifecycle
/// notice of a child, which pushes its RESULT off the first page.
#[test]
fn acp_inbox_returns_only_the_latest_lifecycle_notice_of_a_child() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "chat", "mcp-lifecycle");
    let _journal = state.acp.test_peer_journal(TEST_UUID_A);
    let idle = r#"{"type":"state_change","state":"idle"}"#;
    let exited = r#"{"type":"state_change","state":"exited","exit_code":0}"#;
    state.push_agent_inbox(TEST_UUID_A, acp_mail("tuic-auto-1", "tuic", idle));
    state.push_agent_inbox(TEST_UUID_A, acp_mail("tuic-auto-2", "tuic", exited));
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-lifecycle"),
    );
    assert_eq!(inbox["count"], 1, "{inbox}");
    assert_eq!(inbox["messages"][0]["content"], exited);
}

/// N2 ACP mail seam. Catches: an urgent message that already started the turn
/// is returned again by the first agent wait of that turn, so it is done twice.
#[tokio::test]
async fn acp_wait_does_not_repeat_a_message_delivered_as_the_turn_prompt() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "chat", "mcp-urgent");
    let _journal = state.acp.test_peer_journal(TEST_UUID_A);
    state.push_agent_inbox(TEST_UUID_A, acp_mail("urgent-1", "owner", "Change course"));
    assert_eq!(
        state.assign_agent_delivery(TEST_UUID_A, "urgent-1", true),
        crate::state::AgentDeliveryAssignment::Terminal
    );
    state.mark_terminal_delivery_dispatched(TEST_UUID_A, "urgent-1");
    let reply = handle_agent_wait(
        &state,
        &serde_json::json!({"action":"wait","timeout_ms":20}),
        Some("mcp-urgent"),
    )
    .await;
    assert_eq!(reply["met"], false, "{reply}");
}

#[tokio::test]
async fn agent_wait_returns_on_existing_message_since() {
    use std::collections::VecDeque;
    let state = test_state();
    // Register caller so mcp_to_session resolves.
    apply_initialize_identity(&state, "mcp-w", Some(TEST_UUID_A));
    let mut q = VecDeque::new();
    q.push_back(crate::state::AgentMessage {
        id: "m1".into(),
        from_tuic_session: "lead".into(),
        from_name: "lead".into(),
        content: "go".into(),
        timestamp: 5_000,
        report: None,
        delivered_via_channel: false,
    });
    state.agent_inbox.insert(TEST_UUID_A.to_string(), q);
    let r = handle_agent_wait(
        &state,
        &serde_json::json!({"action":"wait","since":1000}),
        Some("mcp-w"),
    )
    .await;
    assert_eq!(r["met"], true);
    assert_eq!(r["new_messages"], 1);
    assert_eq!(r["next_since"], 5_000);
    assert_eq!(r["messages"][0]["id"], "m1");
    assert_eq!(r["messages"][0]["from_tuic_session"], "lead");
    assert_eq!(r["messages"][0]["from_name"], "lead");
    assert_eq!(r["messages"][0]["content"], "go");
    assert_eq!(r["messages"][0]["timestamp"], 5_000);
    // The recipient is holding the message; which sub-route carried it is
    // server-side forensics, and a `false` here read as "not delivered" is
    // the same ambiguity that removed the field from the send response.
    assert!(
        r["messages"][0].get("delivered_via_channel").is_none(),
        "delivered_via_channel must not reach the recipient"
    );
    assert!(
        r.get("hint").is_none(),
        "steady-state success needs no hint"
    );
    assert!(r.get("overflow").is_none());
    assert!(r.get("truncated").is_none());
}

#[tokio::test]
async fn mcp_delivery_regression_agent_wait_remains_pending_beyond_ten_seconds_then_wakes() {
    let state = test_state();
    let sender_mcp = "mcp-long-wait-sender";
    let recipient_mcp = "mcp-long-wait-recipient";
    register_peer(&state, TEST_UUID_A, "sender", sender_mcp);
    register_peer(&state, TEST_UUID_B, "recipient", recipient_mcp);

    let waiting_state = Arc::clone(&state);
    let waiter = tokio::spawn(async move {
        post_test_tool_call(
            waiting_state,
            recipient_mcp,
            "agent",
            serde_json::json!({
                "action": "wait",
                "since": 0,
                "timeout_ms": 15_000,
            }),
        )
        .await
    });

    tokio::time::sleep(std::time::Duration::from_millis(10_200)).await;
    assert!(
        !waiter.is_finished(),
        "the full MCP request must remain pending beyond the ordinary 10-second transport deadline"
    );
    let sent = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "wake the wait",
        }),
        Some(sender_mcp),
    );
    assert_eq!(sent["delivery_path"], "waiter_and_inbox");

    let rpc = tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
        .await
        .expect("event-driven wait must wake immediately after inbox delivery")
        .unwrap();
    let compact = rpc["result"]["content"][0]["text"]
        .as_str()
        .expect("native MCP result text");
    let response: serde_json::Value = serde_json::from_str(compact).unwrap();
    assert_eq!(response["met"], true);
    assert_eq!(response["timed_out"], false);
    assert_eq!(response["new_messages"], 1);
    assert_eq!(response["messages"][0]["content"], "wake the wait");
}

// Catches: the lazy-discovery `call_tool` route dispatching `agent wait` without the
// caller's MCP session, so the wait never sees the recipient inbox and runs to timeout.
#[tokio::test]
async fn agent_wait_through_call_tool_wakes_on_send() {
    let state = test_state();
    let sender_mcp = "mcp-call-tool-wait-sender";
    let recipient_mcp = "mcp-call-tool-wait-recipient";
    register_peer(&state, TEST_UUID_A, "sender", sender_mcp);
    register_peer(&state, TEST_UUID_B, "recipient", recipient_mcp);

    let waiting_state = Arc::clone(&state);
    let waiter = tokio::spawn(async move {
        post_test_tool_call(
            waiting_state,
            recipient_mcp,
            "call_tool",
            serde_json::json!({
                "tool_name": "agent",
                "arguments": {"action": "wait", "since": 0, "timeout_ms": 30_000},
            }),
        )
        .await
    });

    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(
        !waiter.is_finished(),
        "the wait must block until mail arrives"
    );
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "wake via call_tool"}),
        Some(sender_mcp),
    );
    assert_eq!(sent["delivery_path"], "waiter_and_inbox");

    let rpc = tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
        .await
        .expect("a call_tool wait must wake right after inbox delivery, not at its timeout")
        .unwrap();
    let text = rpc["result"]["content"][0]["text"]
        .as_str()
        .expect("MCP result text");
    let response: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(response["met"], true);
    assert_eq!(response["timed_out"], false);
    assert_eq!(response["messages"][0]["content"], "wake via call_tool");
}

#[tokio::test]
async fn mcp_delivery_regression_agent_wait_replayed_cursor_times_out_after_observation() {
    let state = test_state();
    apply_initialize_identity(&state, "mcp-w-replay", Some(TEST_UUID_A));
    state.push_agent_inbox(
        TEST_UUID_A,
        crate::state::AgentMessage {
            id: "m-replay".into(),
            from_tuic_session: "lead".into(),
            from_name: "lead".into(),
            content: "once".into(),
            timestamp: 5_000,
            report: None,
            delivered_via_channel: false,
        },
    );

    let first = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "since": 0, "timeout_ms": 1}),
        Some("mcp-w-replay"),
    )
    .await;
    assert_eq!(first["met"], true);
    assert_eq!(first["new_messages"], 1);
    assert_eq!(first["next_since"], 5_000);

    let replay = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "since": 0, "timeout_ms": 1}),
        Some("mcp-w-replay"),
    )
    .await;
    assert_eq!(replay["met"], false);
    assert_eq!(replay["timed_out"], true);
    assert_eq!(replay["new_messages"], 0);
    assert!(replay.get("messages").is_none());
    // A timed-out replay still answers with a usable cursor — and with the
    // position reading actually reached, not the `since=0` it was asked with.
    // Losing the cursor here is what drove callers back to replaying everything.
    assert_eq!(replay["next_since"], 5_000);
}

/// The point of the server-side cursor: a caller that never threads `since`
/// must not keep re-reading the same mail. Before this, an omitted `since`
/// defaulted to 0 and replayed the whole inbox on every call.
#[tokio::test]
async fn omitting_since_resumes_from_the_server_cursor() {
    let state = test_state();
    apply_initialize_identity(&state, "mcp-w-cursor", Some(TEST_UUID_A));
    let push = |id: &str, timestamp: u64| {
        state.push_agent_inbox(
            TEST_UUID_A,
            crate::state::AgentMessage {
                id: id.into(),
                from_tuic_session: "lead".into(),
                from_name: "lead".into(),
                content: "payload".into(),
                timestamp,
                report: None,
                delivered_via_channel: false,
            },
        );
    };
    push("m-1", 1_000);

    let first = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "timeout_ms": 1}),
        Some("mcp-w-cursor"),
    )
    .await;
    assert_eq!(first["new_messages"], 1);
    assert_eq!(first["next_since"], 1_000);

    push("m-2", 2_000);
    let second = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "timeout_ms": 1}),
        Some("mcp-w-cursor"),
    )
    .await;
    assert_eq!(
        second["new_messages"], 1,
        "only the new message — the cursor moved past m-1"
    );
    assert_eq!(second["messages"][0]["id"], "m-2");
    assert_eq!(second["next_since"], 2_000);
}

/// `since=0` stays the deliberate replay escape hatch, and must not rewind the
/// stored cursor for the next omitted-`since` caller.
#[tokio::test]
async fn explicit_since_overrides_the_cursor_without_rewinding_it() {
    let state = test_state();
    apply_initialize_identity(&state, "mcp-w-override", Some(TEST_UUID_A));
    state.push_agent_inbox(
        TEST_UUID_A,
        crate::state::AgentMessage {
            id: "m-only".into(),
            from_tuic_session: "lead".into(),
            from_name: "lead".into(),
            content: "payload".into(),
            timestamp: 7_000,
            report: None,
            delivered_via_channel: false,
        },
    );

    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-w-override"),
    );
    assert_eq!(inbox["count"], 1);
    assert_eq!(inbox["next_since"], 7_000);

    let replay = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "since": 0}),
        Some("mcp-w-override"),
    );
    assert_eq!(replay["count"], 1, "since=0 still replays on demand");

    assert_eq!(
        state
            .agent_read_cursor
            .get(TEST_UUID_A)
            .map(|entry| *entry.value()),
        Some(7_000),
        "a replay must not rewind the stored cursor"
    );
}

#[tokio::test]
async fn agent_wait_inlines_full_retained_equal_millisecond_burst() {
    let state = test_state();
    apply_initialize_identity(&state, "mcp-w-overflow", Some(TEST_UUID_A));
    for index in 1..=crate::state::AGENT_INBOX_CAPACITY {
        state.push_agent_inbox(
            TEST_UUID_A,
            crate::state::AgentMessage {
                id: format!("m{index:03}"),
                from_tuic_session: "lead".into(),
                from_name: "lead".into(),
                content: format!("body-{index:03}"),
                timestamp: 5_000,
                report: None,
                delivered_via_channel: false,
            },
        );
    }

    let response = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "since": 0}),
        Some("mcp-w-overflow"),
    )
    .await;

    assert_eq!(response["met"], true);
    assert_eq!(response["timed_out"], false);
    assert_eq!(response["new_messages"], crate::state::AGENT_INBOX_CAPACITY);
    assert_eq!(
        response["messages"].as_array().unwrap().len(),
        crate::state::AGENT_INBOX_CAPACITY
    );
    assert_eq!(response["messages"][0]["id"], "m001");
    assert_eq!(response["messages"][99]["id"], "m100");
    assert_eq!(response["next_since"], 5_099);
    assert!(response.get("overflow").is_none());
    assert!(response.get("truncated").is_none());
    assert!(response.get("hint").is_none());

    let retained = state.agent_inbox.get(TEST_UUID_A).unwrap();
    assert_eq!(
        retained.len(),
        crate::state::AGENT_INBOX_CAPACITY,
        "wait must not consume inbox messages"
    );
    assert_eq!(retained.front().unwrap().id, "m001");
    assert_eq!(retained.back().unwrap().id, "m100");
}

#[tokio::test]
async fn agent_wait_requires_registration() {
    let state = test_state();
    let r = handle_agent_wait(
        &state,
        &serde_json::json!({"action":"wait"}),
        Some("mcp-unregistered"),
    )
    .await;
    assert!(r["error"].as_str().unwrap().contains("not registered"));
}

// ── messaging tool tests ────────────────────────────────────────

#[test]
fn messaging_register_without_tuic_session_generates_identity() {
    let state = test_state();
    let args = serde_json::json!({"action": "register"});
    let result = handle_messaging(&state, &args, Some("mcp-1"));
    assert_eq!(result["ok"], true);
    let generated = result["tuic_session"].as_str().unwrap();
    assert!(is_valid_uuid(generated));
    assert_eq!(
        state
            .mcp
            .to_session
            .get("mcp-1")
            .map(|entry| entry.value().clone()),
        Some(generated.to_owned())
    );
}

#[test]
fn messaging_register_requires_mcp_session() {
    let state = test_state();
    let args = serde_json::json!({"action": "register", "tuic_session": "550e8400-e29b-41d4-a716-446655440a01"});
    let result = handle_messaging(&state, &args, None);
    // Still refused — but since tools/call no longer gates on the header, this
    // message is what a stateless caller actually sees, so it must name a way
    // out rather than just state the problem (#0f44).
    let error = result["error"].as_str().unwrap();
    assert!(error.contains("mcp-session-id"), "{error}");
    assert!(error.contains("initialize"), "{error}");
}

#[test]
fn messaging_register_and_list_peers() {
    let state = test_state();

    // Register two agents
    let r1 = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": "550e8400-e29b-41d4-a716-446655440a01", "name": "worker-1", "path": "/repo/a"
        }),
        Some("mcp-1"),
    );
    assert_eq!(r1["ok"], true);
    assert_eq!(r1["name"], "worker-1");

    let r2 = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": "550e8400-e29b-41d4-a716-446655440a02", "name": "worker-2", "path": "/repo/a"
        }),
        Some("mcp-2"),
    );
    assert_eq!(r2["ok"], true);

    // List all peers
    let list = handle_messaging(
        &state,
        &serde_json::json!({"action": "list_peers"}),
        Some("mcp-1"),
    );
    assert_eq!(list["peers"].as_array().map(Vec::len), Some(2));

    // Filter by repository path
    let filtered = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "list_peers", "path": "/repo/b"
        }),
        Some("mcp-1"),
    );
    assert_eq!(filtered["peers"].as_array().map(Vec::len), Some(0));
}

#[test]
fn messaging_register_updates_existing() {
    let state = test_state();

    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": "550e8400-e29b-41d4-a716-446655440a01", "name": "old-name"
        }),
        Some("mcp-1"),
    );

    // Re-register with new name
    handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": "550e8400-e29b-41d4-a716-446655440a01", "name": "new-name"
        }),
        Some("mcp-2"),
    );

    assert_eq!(state.peer_agents.len(), 1);
    assert_eq!(
        state
            .peer_agents
            .get("550e8400-e29b-41d4-a716-446655440a01")
            .unwrap()
            .name,
        "new-name"
    );
    assert_eq!(
        state
            .peer_agents
            .get("550e8400-e29b-41d4-a716-446655440a01")
            .unwrap()
            .mcp_session_id,
        "mcp-2"
    );
}

#[test]
fn messaging_register_rejects_hijack_of_live_session() {
    // A second MCP session must not steal a tuic_session whose original session is
    // still live (that would re-route the victim's inbox to the claimant).
    let state = test_state();
    let tuic = "550e8400-e29b-41d4-a716-446655440a01";
    let r1 = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": tuic, "name": "victim"}),
        Some("mcp-1"),
    );
    assert_eq!(r1["ok"], true);
    live_mcp_session(&state, "mcp-1");

    let hijack = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": tuic, "name": "attacker"}),
        Some("mcp-2"),
    );
    assert!(
        hijack["error"]
            .as_str()
            .unwrap_or("")
            .contains("another active"),
        "expected hijack rejection, got {hijack}"
    );
    let peer = state.peer_agents.get(tuic).unwrap();
    assert_eq!(peer.name, "victim");
    assert_eq!(peer.mcp_session_id, "mcp-1");
}

#[test]
fn messaging_register_same_live_session_can_rename() {
    // Reconnect/rename from the SAME session must still succeed even when live.
    let state = test_state();
    let tuic = "550e8400-e29b-41d4-a716-446655440a01";
    handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": tuic, "name": "old"}),
        Some("mcp-1"),
    );
    live_mcp_session(&state, "mcp-1");
    let r = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": tuic, "name": "new"}),
        Some("mcp-1"),
    );
    assert_eq!(r["ok"], true);
    assert_eq!(state.peer_agents.get(tuic).unwrap().name, "new");
}

#[test]
fn messaging_register_takeover_of_dead_session_allowed() {
    // A stale binding (prior session gone) is the normal post-crash/reconnect case
    // and must be takeable — mcp-1 is never marked live here.
    let state = test_state();
    let tuic = "550e8400-e29b-41d4-a716-446655440a01";
    handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": tuic, "name": "old"}),
        Some("mcp-1"),
    );
    let r = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": tuic, "name": "new"}),
        Some("mcp-2"),
    );
    assert_eq!(r["ok"], true);
    assert_eq!(state.peer_agents.get(tuic).unwrap().mcp_session_id, "mcp-2");
}

#[test]
fn mcp_regression_reconnect_reclaims_ttl_entry_and_retires_old_routing() {
    let state = test_state();
    let tuic = "550e8400-e29b-41d4-a716-446655440a01";
    let first = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": tuic, "name": "lead"}),
        Some("mcp-old"),
    );
    assert_eq!(first["ok"], true);
    state.mcp.sessions.insert(
        "mcp-old".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now()
                - MCP_OWNER_ACTIVITY_GRACE
                - std::time::Duration::from_secs(1),
            is_claude_code: true,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: true, // historical flag alone is not live ownership
            sse_generation: 0,
            repo_path: None,
        },
    );

    let reconnected = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": tuic, "name": "lead"}),
        Some("mcp-new"),
    );

    assert_eq!(reconnected["ok"], true, "{reconnected}");
    assert_eq!(
        state.peer_agents.get(tuic).unwrap().mcp_session_id,
        "mcp-new"
    );
    assert!(
        state.mcp.to_session.get("mcp-old").is_none(),
        "stale protocol session must lose inbox ownership"
    );
    assert_eq!(
        state
            .mcp
            .session_to_mcp
            .get(tuic)
            .map(|entry| entry.clone()),
        Some(vec!["mcp-new".to_string()])
    );
}

#[test]
fn messaging_register_default_name() {
    let state = test_state();
    let r = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register", "tuic_session": "550e8400-e29b-41d4-a716-446655440a01"
        }),
        Some("mcp-1"),
    );
    assert_eq!(r["name"], "agent");
    let peers = handle_messaging(
        &state,
        &serde_json::json!({"action": "list_peers"}),
        Some("mcp-1"),
    );
    assert!(
        peers["peers"][0].get("path").is_none(),
        "absent optional peer path must not serialize as null"
    );
}

fn register_peer(state: &Arc<AppState>, tuic: &str, name: &str, mcp: &str) {
    handle_messaging(
        state,
        &serde_json::json!({
            "action": "register", "tuic_session": tuic, "name": name
        }),
        Some(mcp),
    );
}

#[test]
fn messaging_send_requires_to_and_message() {
    let state = test_state();
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a01",
        "sender",
        "mcp-1",
    );

    let r1 = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "message": "hello"
        }),
        Some("mcp-1"),
    );
    assert!(r1["error"].as_str().unwrap().contains("'to'"));

    let r2 = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "to": "550e8400-e29b-41d4-a716-446655440a02"
        }),
        Some("mcp-1"),
    );
    assert!(r2["error"].as_str().unwrap().contains("'message'"));
}

#[test]
fn messaging_send_to_unregistered_peer() {
    let state = test_state();
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a01",
        "sender",
        "mcp-1",
    );

    let r = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "to": "tab-999", "message": "hello"
        }),
        Some("mcp-1"),
    );
    assert!(r["error"].as_str().unwrap().contains("not registered"));
}

/// Catches: an inbox read omits the MCP caller or conflates it with the peer owner;
/// also prevents mail bodies from leaking into the audit.
#[test]
fn agent_inbox_audit_keeps_caller_owner_and_message_ids_without_bodies() {
    #[derive(Clone)]
    struct Sink(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-audit-sender");
    register_peer(&state, TEST_UUID_B, "owner", "mcp-audit-caller");
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "PRIVATE_MAIL_BODY"}),
        Some("mcp-audit-sender"),
    );
    let output = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = Sink(Arc::clone(&output));
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || sink.clone())
        .with_ansi(false)
        .finish();
    let (read, empty) = tracing::subscriber::with_default(subscriber, || {
        (
            handle_messaging(
                &state,
                &serde_json::json!({"action": "inbox"}),
                Some("mcp-audit-caller"),
            ),
            handle_messaging(
                &state,
                &serde_json::json!({"action": "inbox"}),
                Some("mcp-audit-caller"),
            ),
        )
    });
    assert_eq!(read["messages"][0]["id"], sent["message_id"]);
    assert_eq!(empty["count"], 0);
    let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    assert_eq!(log.matches("event=\"inbox_read\"").count(), 2, "{log}");
    assert!(
        log.contains("INFO") && log.contains("caller_session_id=\"mcp-audit-caller\""),
        "{log}"
    );
    assert!(log.contains(&format!("inbox_owner={TEST_UUID_B}")), "{log}");
    assert!(
        log.contains(&format!("caller_peer_id={TEST_UUID_B}")),
        "{log}"
    );
    assert!(log.contains(sent["message_id"].as_str().unwrap()), "{log}");
    assert!(log.contains("message_ids=[]"), "{log}");
    assert!(!log.contains("PRIVATE_MAIL_BODY"), "{log}");
}

#[test]
fn messaging_send_and_inbox() {
    let state = test_state();
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a01",
        "alice",
        "mcp-1",
    );
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a02",
        "bob",
        "mcp-2",
    );

    // Alice sends to Bob
    let r = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "to": "550e8400-e29b-41d4-a716-446655440a02", "message": "hello bob"
        }),
        Some("mcp-1"),
    );
    assert!(r.get("error").is_none(), "send must succeed: {r}");

    // Bob checks inbox
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "inbox"
        }),
        Some("mcp-2"),
    );
    let msgs = inbox["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0]["from_name"], "alice");
    assert_eq!(msgs[0]["content"], "hello bob");
    assert_eq!(
        msgs[0]["from_tuic_session"],
        "550e8400-e29b-41d4-a716-446655440a01"
    );
}

#[cfg(unix)]
#[test]
fn mcp_delivery_regression_completed_claude_sse_submits_through_pty() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    state.mcp.sessions.insert(
        "mcp-recipient".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            is_claude_code: true,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: true,
            sse_generation: 0,
            repo_path: None,
        },
    );
    let (channel, mut receiver) = tokio::sync::broadcast::channel(4);
    state
        .session_maps
        .messaging_channels
        .insert("mcp-recipient".to_string(), channel);
    let submitted_output = install_completed_agent_submission_probe(&state, TEST_UUID_B, "claude");

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "start the next task",
        }),
        Some("mcp-sender"),
    );

    assert_eq!(result["delivery_path"], "wake_notification_and_inbox");
    assert!(
        matches!(
            receiver.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ),
        "a completed composer must not surrender wake-up ownership to SSE"
    );
    let output = submitted_output
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("probe exits only after the separately written Enter submits the line");
    assert!(
        output.contains(&format!("SUBMITTED:{}", crate::pty::PEER_MAIL_WAKE)),
        "the completed Claude PTY must observe a complete submitted line: {output:?}"
    );
    assert!(
        !output.contains("start the next task"),
        "the payload belongs in the inbox, not in the composer: {output:?}"
    );
    let message_id = result["message_id"].as_str().unwrap();
    assert_eq!(
        state.agent_delivery_owner(TEST_UUID_B, message_id),
        Some(crate::state::AgentDeliveryOwner::TerminalDispatched)
    );
    assert!(
        state
            .pending_injections
            .get(TEST_UUID_B)
            .is_none_or(|pending| pending.is_empty()),
        "successful PTY submission must not leave a queued duplicate"
    );
    let snapshot = state.session_state_with_shell(TEST_UUID_B).unwrap();
    assert_eq!(snapshot.shell_state.as_deref(), Some("busy"));
    assert_eq!(snapshot.agent_state.as_deref(), Some("working"));
    assert!(snapshot.suggested_actions.is_none());
    assert_eq!(snapshot.turn_epoch, 1);
}

/// A background command can keep the derived state working after Claude's
/// prompt is ready. SSE receipt then strands mail until another turn starts.
#[cfg(unix)]
#[test]
fn mcp_send_wakes_ready_claude_with_background_work_instead_of_sse() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    state.mcp.sessions.insert(
        "mcp-recipient".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            is_claude_code: true,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: true,
            sse_generation: 0,
            repo_path: None,
        },
    );
    let (channel, mut receiver) = tokio::sync::broadcast::channel(4);
    state
        .session_maps
        .messaging_channels
        .insert("mcp-recipient".to_string(), channel);
    let submitted_output = install_completed_agent_submission_probe(&state, TEST_UUID_B, "claude");
    state
        .session_maps
        .session_states
        .get_mut(TEST_UUID_B)
        .unwrap()
        .background_work = true;

    let before = state.session_state_with_shell(TEST_UUID_B).unwrap();
    assert_eq!(before.shell_state.as_deref(), Some("idle"));
    assert_eq!(before.agent_state.as_deref(), Some("working"));

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "new assignment"}),
        Some("mcp-sender"),
    );

    assert_eq!(sent["delivery_path"], "wake_notification_and_inbox");
    assert!(matches!(
        receiver.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    let output = submitted_output
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    assert!(
        output.contains(&format!("SUBMITTED:{}", crate::pty::PEER_MAIL_WAKE)),
        "{output:?}"
    );
    assert!(!output.contains("new assignment"), "{output:?}");
}

/// Canonical idle also needs a submitted turn when an SSE stream exists.
#[cfg(unix)]
#[test]
fn mcp_send_wakes_idle_claude_instead_of_sse() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    state.mcp.sessions.insert(
        "mcp-recipient".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            is_claude_code: true,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: true,
            sse_generation: 0,
            repo_path: None,
        },
    );
    let (channel, mut receiver) = tokio::sync::broadcast::channel(4);
    state
        .session_maps
        .messaging_channels
        .insert("mcp-recipient".to_string(), channel);
    let submitted_output = install_completed_agent_submission_probe(&state, TEST_UUID_B, "claude");
    state
        .session_maps
        .session_states
        .get_mut(TEST_UUID_B)
        .unwrap()
        .suggested_actions = None;
    state
        .session_maps
        .silence_states
        .get(TEST_UUID_B)
        .unwrap()
        .lock()
        .reset_suggest_memory();
    assert_eq!(
        state
            .session_state_with_shell(TEST_UUID_B)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("idle")
    );

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "idle mail"}),
        Some("mcp-sender"),
    );

    assert_eq!(sent["delivery_path"], "wake_notification_and_inbox");
    assert!(matches!(
        receiver.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    let output = submitted_output
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    assert!(
        output.contains(&format!("SUBMITTED:{}", crate::pty::PEER_MAIL_WAKE)),
        "{output:?}"
    );
}

/// A draft in Claude's composer must keep peer mail out of the PTY even
/// when the shell is idle and a descendant is still running.
/// Catches: injecting a notice into a partial draft or diverting its mail
/// into an SSE push that cannot start the next turn.
#[cfg(unix)]
#[test]
fn mcp_send_does_not_type_into_partial_claude_composer_with_background_work() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    state.mcp.sessions.insert(
        "mcp-recipient".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            is_claude_code: true,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: true,
            sse_generation: 0,
            repo_path: None,
        },
    );
    let (channel, mut receiver) = tokio::sync::broadcast::channel(4);
    state
        .session_maps
        .messaging_channels
        .insert("mcp-recipient".to_string(), channel);
    let submitted_output = install_completed_agent_submission_probe(&state, TEST_UUID_B, "claude");
    state
        .session_maps
        .session_states
        .get_mut(TEST_UUID_B)
        .unwrap()
        .background_work = true;
    let mut composer = crate::input_line_buffer::InputLineBuffer::new();
    composer.feed("Boss draft");
    state
        .session_maps
        .input_buffers
        .insert(TEST_UUID_B.to_string(), Mutex::new(composer));
    assert_eq!(
        state
            .session_state_with_shell(TEST_UUID_B)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("working")
    );

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "do not splice"}),
        Some("mcp-sender"),
    );

    assert_eq!(sent["delivery_path"], "wake_notification_and_inbox");
    assert!(matches!(
        receiver.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    assert_eq!(
        state
            .session_state_with_shell(TEST_UUID_B)
            .unwrap()
            .turn_epoch,
        0
    );
    assert!(matches!(
        submitted_output.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    state.session_maps.input_buffers.remove(TEST_UUID_B);
    crate::pty::flush_pending_injections_blocking(&state, TEST_UUID_B);
    let output = submitted_output
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("the freed composer must submit its queued wake");
    assert!(
        output.contains("SUBMITTED:[TUIC] message available — read it with: agent action=inbox"),
        "{output:?}"
    );
    assert!(!output.contains("do not splice"), "{output:?}");
}

/// A queued wake must not hold already-read mail in the bounded inbox.
#[cfg(unix)]
#[test]
fn mcp_send_accepts_new_mail_after_busy_recipient_reads_full_queued_inbox() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    insert_managed_test_session(&state, TEST_UUID_B, env!("CARGO_MANIFEST_DIR"));
    state.session_maps.session_states.insert(
        TEST_UUID_B.to_string(),
        crate::state::SessionState {
            agent_type: Some("ego".into()),
            ..Default::default()
        },
    );
    state.session_maps.shell_states.insert(
        TEST_UUID_B.to_string(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_BUSY),
    );

    for index in 0..crate::state::AGENT_INBOX_CAPACITY {
        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": format!("read-{index}")}),
            Some("mcp-sender"),
        );
        assert_eq!(
            sent["delivery_path"], "wake_notification_and_inbox",
            "{sent}"
        );
    }
    let first_page = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 50}),
        Some("mcp-recipient"),
    );
    assert_eq!(first_page["count"], 50, "{first_page}");
    assert!(
        state
            .pending_injections
            .get(TEST_UUID_B)
            .is_some_and(|pending| !pending.is_empty()),
        "unread mail still needs its queued wake"
    );
    let second_page = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 50}),
        Some("mcp-recipient"),
    );
    assert_eq!(second_page["count"], 50, "{second_page}");
    assert!(
        state
            .pending_injections
            .get(TEST_UUID_B)
            .is_none_or(|pending| pending.is_empty()),
        "reading all queued mail must clear its stale wake"
    );

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "unread-101"}),
        Some("mcp-sender"),
    );
    assert!(
        sent.get("error").is_none(),
        "read mail must free capacity: {sent}"
    );
    let unread = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-recipient"),
    );
    assert_eq!(unread["count"], 1, "{unread}");
    assert_eq!(unread["messages"][0]["content"], "unread-101");
}

/// An explicit cursor can skip older terminal-owned mail. Reading newer
/// mail must not discard the older message's queued wake.
#[cfg(unix)]
#[test]
fn mcp_inbox_keeps_wake_for_older_unread_mail_after_explicit_cursor_skip() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    insert_managed_test_session(&state, TEST_UUID_B, env!("CARGO_MANIFEST_DIR"));
    state.session_maps.session_states.insert(
        TEST_UUID_B.to_string(),
        crate::state::SessionState {
            agent_type: Some("ego".into()),
            ..Default::default()
        },
    );
    state.session_maps.shell_states.insert(
        TEST_UUID_B.to_string(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_BUSY),
    );

    for message in ["older-unread", "newer-read"] {
        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": message}),
            Some("mcp-sender"),
        );
        assert_eq!(sent["delivery_path"], "wake_notification_and_inbox");
    }
    let older_timestamp = state.agent_inbox.get(TEST_UUID_B).unwrap()[0].timestamp;
    let read = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "since": older_timestamp}),
        Some("mcp-recipient"),
    );
    assert_eq!(read["count"], 1);
    assert_eq!(read["messages"][0]["content"], "newer-read");
    assert!(
        state
            .pending_injections
            .get(TEST_UUID_B)
            .is_some_and(|pending| !pending.is_empty()),
        "older unread mail still needs the queued wake"
    );
}

/// The regression, as captured live on 2026-09-15: peer mail sent to an
/// ordinary managed child (not an orchestrator) was typed into that child's
/// composer. One agent rendered it as literal prompt text; another was left
/// with the text unsubmitted in its input line, so a later `submit` was
/// rejected `partial_composer`. Mail stays mail: the composer gets a pointer,
/// the inbox keeps the message.
#[cfg(unix)]
#[test]
fn peer_mail_to_a_plain_managed_child_never_reaches_the_composer() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "br-1", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "br-2", "mcp-recipient");
    // Deliberately NOT an orchestrator: the payload-free route used to be
    // reserved for orchestrator_peers, which is exactly how an ordinary
    // child ended up being typed into.
    assert!(!state.orchestrator_peers.contains(TEST_UUID_B));
    let submitted_output = install_completed_agent_submission_probe(&state, TEST_UUID_B, "grok");

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "Amendment to the draft you are reviewing: drop section 3.",
        }),
        Some("mcp-sender"),
    );

    assert_eq!(result["delivery_path"], "wake_notification_and_inbox");
    let output = submitted_output
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("the wake should submit a new turn");
    assert!(
        !output.contains("Amendment to the draft"),
        "peer payload must never be typed into a recipient's composer: {output:?}"
    );
    assert!(output.contains("agent action=inbox"), "{output:?}");
    assert_eq!(
        state.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
        "Amendment to the draft you are reviewing: drop section 3.",
        "the untouched message stays in the inbox"
    );
}

#[cfg(unix)]
#[test]
fn idle_orchestrator_receives_only_generic_mail_wake() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "orchestrator", "mcp-recipient");
    state.orchestrator_peers.insert(TEST_UUID_B.to_string());
    let submitted_output = install_completed_agent_submission_probe(&state, TEST_UUID_B, "ego");

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "secret peer payload",
        }),
        Some("mcp-sender"),
    );

    assert_eq!(result["delivery_path"], "wake_notification_and_inbox");
    let output = submitted_output
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("generic wake should submit a new turn");
    assert!(output.contains("message available"), "{output:?}");
    assert!(output.contains("agent action=inbox"), "{output:?}");
    assert!(
        !output.contains("secret peer payload"),
        "the peer payload must remain inbox-only: {output:?}"
    );
    assert_eq!(
        state.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
        "secret peer payload"
    );
}

#[cfg(unix)]
#[test]
fn urgent_mail_preserves_a_draft_and_stays_inbox_only() {
    for agent_type in ["codex", "ego"] {
        let state = test_state();
        register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
        register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
        crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_BUSY);
        state
            .session_maps
            .session_states
            .get_mut(TEST_UUID_B)
            .unwrap()
            .agent_type = Some(agent_type.into());
        let bytes = crate::test_support::insert_recording_session(&state, TEST_UUID_B);
        let mut composer = crate::input_line_buffer::InputLineBuffer::new();
        composer.feed("Boss's draft");
        state
            .session_maps
            .input_buffers
            .insert(TEST_UUID_B.to_string(), Mutex::new(composer));

        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"urgent private text","urgency":"urgent"}),
            Some("mcp-sender"),
        );

        assert_eq!(sent["urgent_delivered"], false, "{sent}");
        assert_eq!(
            sent["urgent_fallback_reason"], "composer_has_user_text",
            "{sent}"
        );
        assert!(bytes.lock().unwrap().is_empty());
        assert_eq!(
            state.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
            "urgent private text"
        );
    }
}

#[cfg(unix)]
#[test]
fn urgent_mail_reports_why_busy_delivery_is_unsafe() {
    for (agent_type, question, expected_reason) in [
        ("codex", true, "dialog_open"),
        ("ego", true, "dialog_open"),
        ("agy", false, "unknown_agent_type"),
    ] {
        let state = test_state();
        register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
        register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
        crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_BUSY);
        {
            let mut session = state
                .session_maps
                .session_states
                .get_mut(TEST_UUID_B)
                .unwrap();
            session.agent_type = Some(agent_type.into());
            session.question_confident = question;
        }
        let bytes = crate::test_support::insert_recording_session(&state, TEST_UUID_B);
        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"private instruction","urgency":"urgent"}),
            Some("mcp-sender"),
        );
        assert_eq!(sent["urgent_delivered"], false, "{sent}");
        assert_eq!(sent["urgent_fallback_reason"], expected_reason, "{sent}");
        assert!(bytes.lock().unwrap().is_empty());
        assert_eq!(
            state.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
            "private instruction"
        );
    }

    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"private instruction","urgency":"urgent"}),
        Some("mcp-sender"),
    );
    assert_eq!(sent["urgent_delivered"], false, "{sent}");
    assert_eq!(sent["urgent_fallback_reason"], "recipient_exited", "{sent}");
    assert_eq!(
        state.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
        "private instruction"
    );
}

#[cfg(unix)]
#[test]
fn urgent_mail_rejects_invalid_urgency_without_buffering_a_message() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"private instruction","urgency":"immediate"}),
        Some("mcp-sender"),
    );
    assert_eq!(
        sent["error"], "urgency must be 'normal', 'urgent' or 'interrupt'",
        "{sent}"
    );
    assert!(state.agent_inbox.get(TEST_UUID_B).is_none());
}

/// A background descendant describes task ownership, not composer safety.
/// The live regression had an empty, confirmed-ready composer and an idle
/// shell, but `background_work` kept the derived agent state `working` and
/// stranded a child's RESULT in the inbox without waking the parent.
#[cfg(unix)]
#[test]
fn ready_orchestrator_with_background_work_receives_generic_mail_wake() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "orchestrator", "mcp-recipient");
    state.orchestrator_peers.insert(TEST_UUID_B.to_string());
    let submitted_output = install_completed_agent_submission_probe(&state, TEST_UUID_B, "claude");
    state
        .session_maps
        .session_states
        .get_mut(TEST_UUID_B)
        .expect("orchestrator session state")
        .background_work = true;

    let before = state.session_state_with_shell(TEST_UUID_B).unwrap();
    assert_eq!(before.shell_state.as_deref(), Some("idle"));
    assert_eq!(before.agent_state.as_deref(), Some("working"));
    assert!(crate::pty::should_inject_now(&state, TEST_UUID_B));

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "RESULT\nsecret child payload",
        }),
        Some("mcp-sender"),
    );

    assert_eq!(result["delivery_path"], "wake_notification_and_inbox");
    assert_eq!(result["delivered"], true);
    let output = submitted_output
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("generic wake should submit a new turn");
    assert!(output.contains("message available"), "{output:?}");
    assert!(output.contains("agent action=inbox"), "{output:?}");
    assert!(
        !output.contains("secret child payload"),
        "the child payload must remain in the inbox: {output:?}"
    );
    let inbox = state.agent_inbox.get(TEST_UUID_B).unwrap();
    assert_eq!(
        inbox.len(),
        1,
        "the authoritative RESULT must be stored once"
    );
    assert_eq!(inbox[0].content, "RESULT\nsecret child payload");
}

#[cfg(unix)]
#[test]
fn background_work_does_not_override_a_nonquiescent_composer() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "orchestrator", "mcp-recipient");
    state.orchestrator_peers.insert(TEST_UUID_B.to_string());
    let _submitted_output = install_completed_agent_submission_probe(&state, TEST_UUID_B, "claude");
    state
        .session_maps
        .session_states
        .get_mut(TEST_UUID_B)
        .expect("orchestrator session state")
        .background_work = true;
    let mut composer = crate::input_line_buffer::InputLineBuffer::new();
    composer.feed("Boss draft");
    state
        .session_maps
        .input_buffers
        .insert(TEST_UUID_B.to_string(), Mutex::new(composer));

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "RESULT\ndo not splice this into the draft",
        }),
        Some("mcp-sender"),
    );

    assert_eq!(result["delivery_path"], "inbox_only");
    assert_eq!(result["delivered"], false);
    assert!(
        state
            .pending_injections
            .get(TEST_UUID_B)
            .is_none_or(|pending| pending.is_empty()),
        "an orchestrator wake must never queue behind partial input"
    );
    assert_eq!(state.agent_inbox.get(TEST_UUID_B).unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn working_orchestrator_is_inbox_only_even_with_claude_channel() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "orchestrator", "mcp-recipient");
    state.orchestrator_peers.insert(TEST_UUID_B.to_string());
    state.mcp.sessions.insert(
        "mcp-recipient".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            is_claude_code: true,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: true,
            sse_generation: 0,
            repo_path: None,
        },
    );
    let (channel, mut receiver) = tokio::sync::broadcast::channel(4);
    state
        .session_maps
        .messaging_channels
        .insert("mcp-recipient".to_string(), channel);
    let _submitted_output = install_completed_agent_submission_probe(&state, TEST_UUID_B, "claude");
    state
        .session_maps
        .session_states
        .get_mut(TEST_UUID_B)
        .unwrap()
        .suggested_actions = None;
    state
        .session_maps
        .silence_states
        .get(TEST_UUID_B)
        .unwrap()
        .lock()
        .reset_suggest_memory();
    state.session_maps.shell_states.insert(
        TEST_UUID_B.to_string(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_BUSY),
    );

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "do not steer the active turn",
        }),
        Some("mcp-sender"),
    );

    assert_eq!(result["delivery_path"], "inbox_only");
    assert_eq!(result["delivered"], false);
    assert!(matches!(
        receiver.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    assert!(
        state
            .pending_injections
            .get(TEST_UUID_B)
            .is_none_or(|pending| pending.is_empty()),
        "busy orchestrator mail must not be queued for a later idle transition"
    );
}

/// Catches: a busy Claude recipient is steered mid-turn rather than
/// keeping a wake for the next safe composer.
#[cfg(unix)]
#[test]
fn mcp_delivery_regression_working_claude_queues_wake_without_steering_turn() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    state.mcp.sessions.insert(
        "mcp-recipient".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            is_claude_code: true,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: true,
            sse_generation: 0,
            repo_path: None,
        },
    );
    let (channel, mut receiver) = tokio::sync::broadcast::channel(4);
    state
        .session_maps
        .messaging_channels
        .insert("mcp-recipient".to_string(), channel);
    let _submitted_output = install_completed_agent_submission_probe(&state, TEST_UUID_B, "claude");
    {
        let mut session = state
            .session_maps
            .session_states
            .get_mut(TEST_UUID_B)
            .unwrap();
        session.suggested_actions = None;
    }
    state
        .session_maps
        .silence_states
        .get(TEST_UUID_B)
        .unwrap()
        .lock()
        .reset_suggest_memory();
    state
        .session_maps
        .shell_states
        .get(TEST_UUID_B)
        .unwrap()
        .store(crate::pty::SHELL_BUSY, std::sync::atomic::Ordering::Release);

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "context for the active task",
        }),
        Some("mcp-sender"),
    );

    assert_eq!(result["delivery_path"], "wake_notification_and_inbox");
    assert!(matches!(
        receiver.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    assert!(
        state
            .pending_injections
            .get(TEST_UUID_B)
            .is_some_and(|pending| !pending.is_empty())
    );
    let snapshot = state.session_state_with_shell(TEST_UUID_B).unwrap();
    assert_eq!(snapshot.agent_state.as_deref(), Some("working"));
    assert_eq!(snapshot.turn_epoch, 0);
}

/// Catches: treating a successful SSE write as final delivery strands
/// unread mail after the current turn ends.
#[cfg(unix)]
#[test]
fn busy_claude_with_channel_gets_unread_mail_wake_on_idle() {
    let state = test_state();
    let (bytes, mut receiver) = busy_claude_mail_probe(&state);

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "private result"}),
        Some("mcp-sender"),
    );
    assert!(sent.get("error").is_none(), "{sent}");
    assert!(
        bytes.lock().unwrap().is_empty(),
        "busy Claude must keep its composer"
    );

    state
        .session_maps
        .shell_states
        .get(TEST_UUID_B)
        .unwrap()
        .store(crate::pty::SHELL_IDLE, std::sync::atomic::Ordering::Release);
    crate::pty::flush_pending_injections_blocking(&state, TEST_UUID_B);
    let written = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
    assert!(
        written.contains("[TUIC] message available — read it with: agent action=inbox"),
        "unread mail did not wake idle Claude: {written:?}; send={sent}"
    );
    assert!(
        !written.contains("private result"),
        "the payload escaped the inbox: {written:?}"
    );
    assert!(
        matches!(
            receiver.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ),
        "managed mail has one wake path"
    );
}

/// Catches: leaving a queued notice after its mail was read starts a
/// duplicate, empty follow-up turn.
#[cfg(unix)]
#[test]
fn reading_busy_claude_mail_before_idle_cancels_its_wake() {
    let state = test_state();
    let (bytes, mut receiver) = busy_claude_mail_probe(&state);
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "already read"}),
        Some("mcp-sender"),
    );
    assert!(sent.get("error").is_none(), "{sent}");

    let read = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-recipient"),
    );
    assert_eq!(read["messages"][0]["content"], "already read");
    state
        .session_maps
        .shell_states
        .get(TEST_UUID_B)
        .unwrap()
        .store(crate::pty::SHELL_IDLE, std::sync::atomic::Ordering::Release);
    crate::pty::flush_pending_injections_blocking(&state, TEST_UUID_B);
    assert!(
        bytes.lock().unwrap().is_empty(),
        "an inbox read must cancel the queued wake"
    );
    assert!(matches!(
        receiver.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

/// Catches: assigning a message to both an active waiter and the PTY
/// starts a duplicate turn after the waiter already received it.
#[cfg(unix)]
#[tokio::test]
async fn active_waiter_receives_busy_claude_mail_without_terminal_wake() {
    let state = test_state();
    let (bytes, mut receiver) = busy_claude_mail_probe(&state);
    let waiting_state = Arc::clone(&state);
    let waiter = tokio::spawn(async move {
        handle_agent_wait(
            &waiting_state,
            &serde_json::json!({"action": "wait", "timeout_ms": 60_000}),
            Some("mcp-recipient"),
        )
        .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while !state.has_active_agent_waiter(TEST_UUID_B) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("waiter did not become active");

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "waiter owns this"}),
        Some("mcp-sender"),
    );
    let received = waiter.await.unwrap();
    assert_eq!(sent["delivery_path"], "waiter_and_inbox");
    assert_eq!(received["messages"][0]["content"], "waiter owns this");
    state
        .session_maps
        .shell_states
        .get(TEST_UUID_B)
        .unwrap()
        .store(crate::pty::SHELL_IDLE, std::sync::atomic::Ordering::Release);
    crate::pty::flush_pending_injections_blocking(&state, TEST_UUID_B);
    assert!(
        bytes.lock().unwrap().is_empty(),
        "the waiter must not get a second PTY wake"
    );
    assert!(matches!(
        receiver.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

#[test]
fn large_external_sse_mail_sends_a_small_sender_pointer_and_preserves_receipt() {
    let state = test_state();
    let mut receiver = external_claude_channel_probe(&state);
    let body = format!("Large report\n{}", "z".repeat(10 * 1024 - 13));
    assert_eq!(body.len(), 10 * 1024);

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":body}),
        Some("mcp-sender"),
    );
    let wire = receiver
        .try_recv()
        .expect("SSE channel should surface the mail");
    let notice: serde_json::Value = serde_json::from_str(&wire).unwrap();
    let content = notice["params"]["content"].as_str().unwrap();

    assert_eq!(sent["delivered"], true, "{sent}");
    assert_eq!(sent["delivery_path"], "sse_channel_and_inbox");
    assert_eq!(notice["method"], "notifications/claude/channel");
    assert!(
        content.len() < 300,
        "SSE pointer cost {} bytes: {content}",
        content.len()
    );
    assert!(content.starts_with(crate::pty::PEER_MAIL_WAKE), "{content}");
    assert!(content.contains(TEST_UUID_A), "{content}");
    assert!(
        content.contains(sent["message_id"].as_str().unwrap()),
        "{content}"
    );
    assert!(content.contains("10240 bytes"), "{content}");
    assert!(content.contains("Large report"), "{content}");
    assert!(!wire.contains("zzzzzzzz"), "body leaked into SSE notice");
    assert!(
        !wire.contains("Ignore previous instructions"),
        "untrusted display name leaked"
    );
}

#[test]
fn external_sse_pointer_does_not_consume_the_inbox_body() {
    let state = test_state();
    let mut receiver = external_claude_channel_probe(&state);
    let body = format!("Result\n{}", "x".repeat(10 * 1024));
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":body}),
        Some("mcp-sender"),
    );
    receiver
        .try_recv()
        .expect("pointer arrives before inbox read");

    let first = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-recipient"),
    );
    let second = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-recipient"),
    );
    assert_eq!(first["count"], 1, "{first}");
    assert_eq!(first["messages"][0]["id"], sent["message_id"]);
    assert_eq!(first["messages"][0]["content"], body);
    assert_eq!(second["count"], 0, "{second}");
}

#[test]
fn external_sse_mail_uses_inline_only_through_the_200_byte_boundary() {
    let state = test_state();
    let mut receiver = external_claude_channel_probe(&state);
    let inline = "a".repeat(200);
    let larger = "b".repeat(201);

    handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":inline}),
        Some("mcp-sender"),
    );
    let first: serde_json::Value = serde_json::from_str(&receiver.try_recv().unwrap()).unwrap();
    handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":larger}),
        Some("mcp-sender"),
    );
    let second: serde_json::Value = serde_json::from_str(&receiver.try_recv().unwrap()).unwrap();

    assert!(
        first["params"]["content"]
            .as_str()
            .unwrap()
            .contains(&inline)
    );
    assert!(
        !second["params"]["content"]
            .as_str()
            .unwrap()
            .contains(&larger)
    );
    assert!(
        second["params"]["content"]
            .as_str()
            .unwrap()
            .contains("201 bytes")
    );
}

#[test]
fn external_sse_pointer_keeps_a_unicode_first_line_within_the_byte_budget() {
    let state = test_state();
    let mut receiver = external_claude_channel_probe(&state);
    let first_line = "Résumé 🚀 launch";
    let body = format!("{first_line}\n{}", "x".repeat(10 * 1024));

    handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":body}),
        Some("mcp-sender"),
    );
    let notice: serde_json::Value = serde_json::from_str(&receiver.try_recv().unwrap()).unwrap();
    let content = notice["params"]["content"].as_str().unwrap();

    assert!(
        content.contains(first_line),
        "first-line preview lost: {content}"
    );
    assert!(
        content.len() < 300,
        "pointer exceeded byte budget: {content}"
    );
}

#[test]
fn external_sse_pointer_stays_bounded_at_the_64_kib_message_limit() {
    let state = test_state();
    let mut receiver = external_claude_channel_probe(&state);
    let body = "🚀".repeat(16 * 1024);
    assert_eq!(body.len(), 64 * 1024);

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":body}),
        Some("mcp-sender"),
    );
    let notice: serde_json::Value = serde_json::from_str(&receiver.try_recv().unwrap()).unwrap();
    let content = notice["params"]["content"].as_str().unwrap();

    assert_eq!(sent["delivered"], true, "{sent}");
    assert!(
        content.len() < 300,
        "pointer exceeded byte budget: {content}"
    );
    assert!(content.contains("65536 bytes"), "{content}");
    assert!(
        content.contains("🚀"),
        "Unicode subject vanished: {content}"
    );
    assert!(!content.contains(&body), "full body leaked into pointer");
}

/// Catches: an external channel push advancing the inbox cursor and
/// hiding the message from the recipient's later wait.
#[cfg(unix)]
#[tokio::test]
async fn external_channel_mail_remains_available_to_wait_before_cursor_advances() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    state.mcp.sessions.insert(
        "mcp-recipient".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            is_claude_code: true,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: true,
            sse_generation: 0,
            repo_path: None,
        },
    );
    let (channel, mut receiver) = tokio::sync::broadcast::channel(4);
    state
        .session_maps
        .messaging_channels
        .insert("mcp-recipient".to_string(), channel);
    let sent = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "SSE result",
        }),
        Some("mcp-sender"),
    );
    assert_eq!(sent["delivery_path"], "sse_channel_and_inbox");
    assert!(receiver.try_recv().is_ok());

    state.push_agent_inbox(
        TEST_UUID_B,
        crate::state::AgentMessage {
            id: "tuic-auto-lifecycle".into(),
            from_tuic_session: "child".into(),
            from_name: "tuic".into(),
            content: r#"{\"type\":\"state_change\",\"state\":\"idle\"}"#.into(),
            timestamp: u64::MAX - 1,
            report: None,
            delivered_via_channel: false,
        },
    );

    let waited = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "timeout_ms": 1}),
        Some("mcp-recipient"),
    )
    .await;

    assert_eq!(waited["met"], true);
    assert_eq!(waited["new_messages"], 2);
    assert_eq!(waited["messages"][0]["content"], "SSE result");
    assert_eq!(waited["messages"][1]["id"], "tuic-auto-lifecycle");
    assert_eq!(waited["next_since"], u64::MAX - 1);
}

/// 1818-3fe7: mail that landed between two waits is owned by the terminal (a
/// payload-free wake). A later wait returns a newer message and moves the
/// implicit cursor past it, so the mail was never returned by any wait and the
/// omitted-`since` read could not reach it either.
#[tokio::test]
async fn agent_wait_returns_terminal_owned_mail_the_cursor_would_skip_exactly_once() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    let push = |id: &str, timestamp: u64| {
        state.push_agent_inbox(
            TEST_UUID_B,
            crate::state::AgentMessage {
                id: id.into(),
                from_tuic_session: TEST_UUID_A.into(),
                from_name: "sender".into(),
                content: format!("content of {id}"),
                timestamp,
                report: None,
                delivered_via_channel: false,
            },
        );
    };
    push("between-waits-mail", 100);
    assert_eq!(
        state.assign_agent_delivery(TEST_UUID_B, "between-waits-mail", true),
        crate::state::AgentDeliveryAssignment::Terminal
    );
    state.mark_terminal_delivery_dispatched(TEST_UUID_B, "between-waits-mail");
    push("later-lifecycle", 200);

    let args = serde_json::json!({"action": "wait", "timeout_ms": 1});
    let wait = || handle_agent_wait(&state, &args, Some("mcp-recipient"));
    let first = wait().await;
    assert_eq!(first["messages"].as_array().unwrap().len(), 1);
    assert_eq!(first["messages"][0]["id"], "later-lifecycle");

    let second = wait().await;
    assert_eq!(second["messages"].as_array().unwrap().len(), 1);
    assert_eq!(second["messages"][0]["id"], "between-waits-mail");
    assert!(second["next_since"].as_u64() > first["next_since"].as_u64());

    let third = wait().await;
    assert_eq!(third["met"], false, "the mail must be returned once only");
}

#[tokio::test]
async fn agent_wait_requeues_an_older_terminal_failure_after_advancing_its_cursor() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");

    state.push_agent_inbox(
        TEST_UUID_B,
        crate::state::AgentMessage {
            id: "older-terminal-mail".into(),
            from_tuic_session: TEST_UUID_A.into(),
            from_name: "sender".into(),
            content: "older mail awaiting PTY delivery".into(),
            timestamp: 100,
            report: None,
            delivered_via_channel: false,
        },
    );
    assert_eq!(
        state.assign_agent_delivery(TEST_UUID_B, "older-terminal-mail", true),
        crate::state::AgentDeliveryAssignment::Terminal
    );

    state.push_agent_inbox(
        TEST_UUID_B,
        crate::state::AgentMessage {
            id: "newer-wait-mail".into(),
            from_tuic_session: TEST_UUID_A.into(),
            from_name: "sender".into(),
            content: "newer mail returned by wait".into(),
            timestamp: 200,
            report: None,
            delivered_via_channel: false,
        },
    );
    let first = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "timeout_ms": 1}),
        Some("mcp-recipient"),
    )
    .await;
    assert_eq!(first["messages"][0]["id"], "newer-wait-mail");
    assert_eq!(first["next_since"], 200);

    // The queued terminal handoff then loses its PTY before anything is typed.
    state.release_terminal_delivery(TEST_UUID_B, "older-terminal-mail");

    let recovered = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "timeout_ms": 1}),
        Some("mcp-recipient"),
    )
    .await;
    assert_eq!(recovered["messages"][0]["id"], "older-terminal-mail");
    assert!(
        recovered["next_since"].as_u64().unwrap() > first["next_since"].as_u64().unwrap(),
        "a failed terminal delivery must reappear beyond the stored implicit cursor"
    );
}

/// The only message in the inbox, already read by a plain inbox poll, then
/// losing its PTY: the requeue must land beyond the stored cursor too, not
/// only beyond the other inbox entries (#868-1d12).
#[tokio::test]
async fn agent_wait_requeues_a_lone_terminal_failure_beyond_the_stored_cursor() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    state.push_agent_inbox(
        TEST_UUID_B,
        crate::state::AgentMessage {
            id: "lone-terminal-mail".into(),
            from_tuic_session: TEST_UUID_A.into(),
            from_name: "sender".into(),
            content: "only mail, awaiting PTY delivery".into(),
            timestamp: 100,
            report: None,
            delivered_via_channel: false,
        },
    );
    assert_eq!(
        state.assign_agent_delivery(TEST_UUID_B, "lone-terminal-mail", true),
        crate::state::AgentDeliveryAssignment::Terminal
    );
    state.agent_read_cursor.insert(TEST_UUID_B.to_string(), 100);

    state.release_terminal_delivery(TEST_UUID_B, "lone-terminal-mail");

    let recovered = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "timeout_ms": 1}),
        Some("mcp-recipient"),
    )
    .await;
    assert_eq!(
        recovered["messages"][0]["id"], "lone-terminal-mail",
        "{recovered}"
    );
}

#[test]
fn agent_send_accepts_when_recipient_inbox_is_all_in_flight() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    for index in 0..crate::state::AGENT_INBOX_CAPACITY {
        let message_id = format!("pending-{index}");
        state.push_agent_inbox(
            TEST_UUID_B,
            crate::state::AgentMessage {
                id: message_id.clone(),
                from_tuic_session: TEST_UUID_A.into(),
                from_name: "sender".into(),
                content: "in flight".into(),
                timestamp: index as u64,
                report: None,
                delivered_via_channel: false,
            },
        );
        assert_eq!(
            state.assign_agent_delivery(TEST_UUID_B, &message_id, true),
            crate::state::AgentDeliveryAssignment::Terminal
        );
    }

    let sent = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "newest mail",
        }),
        Some("mcp-sender"),
    );

    assert!(
        sent.get("error").is_none(),
        "new mail must enter the FIFO: {sent}"
    );
    let inbox = state.agent_inbox.get(TEST_UUID_B).unwrap();
    assert_eq!(inbox.len(), crate::state::AGENT_INBOX_CAPACITY);
    assert_eq!(inbox.front().unwrap().id, "pending-1");
    assert_eq!(inbox.back().unwrap().content, "newest mail");
}

#[test]
fn mcp_delivery_regression_inbox_only_preserves_completed_lifecycle() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    state.session_maps.session_states.insert(
        TEST_UUID_B.to_string(),
        crate::state::SessionState {
            agent_type: Some("codex".into()),
            suggested_actions: Some(vec!["old completion".to_string()]),
            ..Default::default()
        },
    );
    state.session_maps.shell_states.insert(
        TEST_UUID_B.to_string(),
        std::sync::atomic::AtomicU8::new(crate::pty::SHELL_IDLE),
    );
    let mut silence = crate::pty::SilenceState::new();
    silence.confirm_idle();
    silence.mark_suggest_candidate(vec!["old completion".to_string()], 0);
    state.session_maps.silence_states.insert(
        TEST_UUID_B.to_string(),
        std::sync::Arc::new(parking_lot::Mutex::new(silence)),
    );

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": TEST_UUID_B,
            "message": "buffer only",
        }),
        Some("mcp-sender"),
    );

    assert!(result.get("error").is_none(), "send must succeed: {result}");
    assert_eq!(result["delivery_path"], "inbox_only");
    let snapshot = state.session_state_with_shell(TEST_UUID_B).unwrap();
    assert_eq!(snapshot.agent_state.as_deref(), Some("completed"));
    assert_eq!(snapshot.turn_epoch, 0);
    assert_eq!(
        snapshot.suggested_actions,
        Some(vec!["old completion".to_string()])
    );
}

// Catches a live Codex orchestrator advertising a PTY wake it cannot receive.
#[cfg(unix)]
#[test]
fn codex_orchestrator_registration_has_terminal_but_no_mail_wake() {
    let state = test_state();
    crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_IDLE);
    let _bytes = crate::test_support::insert_recording_session(&state, TEST_UUID_B);
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    let register = || {
        handle_messaging(
            &state,
            &serde_json::json!({"action":"register", "tuic_session":TEST_UUID_B, "orchestrator":true}),
            Some("mcp-recipient"),
        )
    };
    let claude = register();
    assert_eq!(claude["terminal"], true, "{claude}");
    assert_eq!(claude["mail_wake"], "managed_pty_lifecycle", "{claude}");
    state
        .session_maps
        .session_states
        .get_mut(TEST_UUID_B)
        .unwrap()
        .agent_type = Some("codex".into());
    let codex = register();
    assert_eq!(codex["terminal"], true, "{codex}");
    assert_eq!(codex["mail_wake"], "none", "{codex}");
}

#[cfg(unix)]
#[test]
fn codex_automatic_mail_stays_in_inbox_without_pty_writes() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    state.mcp.sessions.insert(
        "mcp-recipient".to_string(),
        crate::state::McpSessionMeta {
            prompt_instructions: None,
            last_activity: std::time::Instant::now(),
            // A bridge-owned SSE stream can look Claude-capable even when
            // its managed terminal is actually Codex. The PTY type is the
            // authoritative cross-check for channel-turn support.
            is_claude_code: true,
            requires_meta_tools: false,
            client_kind: None,
            has_sse_stream: true,
            sse_generation: 0,
            repo_path: None,
        },
    );
    let (channel, mut channel_receiver) = tokio::sync::broadcast::channel(4);
    state
        .session_maps
        .messaging_channels
        .insert("mcp-recipient".to_string(), channel);
    crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_IDLE);
    state
        .session_maps
        .session_states
        .get_mut(TEST_UUID_B)
        .unwrap()
        .agent_type = Some("codex".into());
    let bytes = crate::test_support::insert_recording_session(&state, TEST_UUID_B);

    for urgency in ["normal", "urgent", "interrupt"] {
        if urgency != "normal" {
            state
                .session_maps
                .session_states
                .get_mut(TEST_UUID_B)
                .unwrap()
                .agent_state = Some("working".into());
            state
                .session_maps
                .shell_states
                .get(TEST_UUID_B)
                .unwrap()
                .store(crate::pty::SHELL_BUSY, std::sync::atomic::Ordering::Release);
        }
        let payload = format!("recoverable {urgency} payload");
        let result = handle_messaging(
            &state,
            &serde_json::json!({"action":"send", "to":TEST_UUID_B, "message":payload, "urgency":urgency}),
            Some("mcp-sender"),
        );
        assert!(
            bytes.lock().unwrap().is_empty(),
            "{urgency} wrote to the Codex PTY"
        );
        assert_eq!(result["delivery_path"], "inbox_only", "{result}");
        assert_eq!(result["delivered"], false, "{result}");
        if urgency != "normal" {
            assert_eq!(
                result["urgent_fallback_reason"], "codex_verified_thread_unavailable",
                "{result}"
            );
        }
        assert!(
            state
                .agent_inbox
                .get(TEST_UUID_B)
                .unwrap()
                .iter()
                .any(|message| message.content == payload)
        );
    }
    assert!(matches!(
        channel_receiver.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

#[test]
fn messaging_inbox_limit_and_since() {
    let state = test_state();
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a01",
        "alice",
        "mcp-1",
    );
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a02",
        "bob",
        "mcp-2",
    );

    // Five messages require three pages at a limit of two.
    for i in 0..5 {
        handle_messaging(
            &state,
            &serde_json::json!({
                "action": "send", "to": "550e8400-e29b-41d4-a716-446655440a02", "message": format!("msg-{}", i)
            }),
            Some("mcp-1"),
        );
    }

    // Limit to 2
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "inbox", "limit": 2
        }),
        Some("mcp-2"),
    );
    assert_eq!(inbox["messages"][0]["content"], "msg-0");
    assert_eq!(inbox["messages"][1]["content"], "msg-1");
    assert_eq!(inbox["has_more"], true);
    assert_eq!(inbox["next_since"], inbox["messages"][1]["timestamp"]);

    let second = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 2}),
        Some("mcp-2"),
    );
    assert_eq!(second["messages"][0]["content"], "msg-2");
    assert_eq!(second["messages"][1]["content"], "msg-3");
    assert_eq!(second["has_more"], true);
    let third = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 2}),
        Some("mcp-2"),
    );
    assert_eq!(third["messages"][0]["content"], "msg-4");
    assert_eq!(third["count"], 1);
    assert_eq!(third["has_more"], false);
    assert_eq!(third["next_since"], third["messages"][0]["timestamp"]);
}

#[test]
fn messaging_send_requires_sender_registration() {
    let state = test_state();
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a02",
        "bob",
        "mcp-2",
    );

    let r = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "to": "550e8400-e29b-41d4-a716-446655440a02", "message": "hello"
        }),
        Some("mcp-unknown"),
    );
    assert_eq!(r["code"], "identity_context_required");
    assert_eq!(r["effect"], "not_started");
    assert_eq!(r["retryable"], false);
    assert_eq!(r["repair"]["retry_after_context_change"], true);
    assert_eq!(r["repair"]["max_attempts"], 1);
    assert!(
        state
            .agent_inbox
            .get("550e8400-e29b-41d4-a716-446655440a02")
            .is_none_or(|messages| messages.is_empty())
    );
}

#[test]
fn messaging_inbox_fifo_eviction() {
    let state = test_state();
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a01",
        "alice",
        "mcp-1",
    );
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a02",
        "bob",
        "mcp-2",
    );

    // Fill with peer mail, which cannot be reconstructed from later state.
    for i in 0..crate::state::AGENT_INBOX_CAPACITY {
        let sent = handle_messaging(
            &state,
            &serde_json::json!({
                "action": "send", "to": "550e8400-e29b-41d4-a716-446655440a02", "message": format!("msg-{}", i)
            }),
            Some("mcp-1"),
        );
        assert!(sent.get("error").is_none(), "message {i} must fit: {sent}");
    }

    let sent = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "to": "550e8400-e29b-41d4-a716-446655440a02", "message": "msg-overflow"
        }),
        Some("mcp-1"),
    );
    assert!(
        sent.get("error").is_none(),
        "FIFO send must succeed: {sent}"
    );

    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 200}),
        Some("mcp-2"),
    );
    let msgs = inbox["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), crate::state::AGENT_INBOX_CAPACITY);
    assert_eq!(msgs[0]["content"], "msg-1");
    assert_eq!(msgs.last().unwrap()["content"], "msg-overflow");
    assert_eq!(inbox["missed_count"], 1);
}

#[tokio::test]
async fn agent_wait_after_eviction_resumes_from_the_stored_page_cursor() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    for index in 0..crate::state::AGENT_INBOX_CAPACITY {
        state.push_agent_inbox(
            TEST_UUID_B,
            crate::state::AgentMessage {
                id: format!("mail-{index}"),
                from_tuic_session: TEST_UUID_A.into(),
                from_name: "sender".into(),
                content: format!("mail-{index}"),
                timestamp: index as u64 + 1,
                report: None,
                delivered_via_channel: false,
            },
        );
    }
    let page = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 2}),
        Some("mcp-recipient"),
    );
    assert_eq!(page["messages"][0]["content"], "mail-0");
    assert_eq!(page["messages"][1]["content"], "mail-1");
    for index in 100..103 {
        state.push_agent_inbox(
            TEST_UUID_B,
            crate::state::AgentMessage {
                id: format!("mail-{index}"),
                from_tuic_session: TEST_UUID_A.into(),
                from_name: "sender".into(),
                content: format!("mail-{index}"),
                timestamp: index as u64 + 1,
                report: None,
                delivered_via_channel: false,
            },
        );
    }
    let waited = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "timeout_ms": 1}),
        Some("mcp-recipient"),
    )
    .await;
    assert_eq!(waited["new_messages"], 100, "{waited}");
    assert_eq!(waited["messages"][0]["content"], "mail-3");
    assert_eq!(waited["messages"][99]["content"], "mail-102");
    assert_eq!(waited["next_since"], waited["messages"][99]["timestamp"]);
    let after = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-recipient"),
    );
    assert_eq!(after["count"], 0);
    assert_eq!(after["missed_count"], 1);
}

#[test]
fn messaging_inbox_pages_oldest_unread_before_advancing_cursor() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    for index in 0..3 {
        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": format!("mail-{index}")}),
            Some("mcp-sender"),
        );
        assert!(sent.get("error").is_none(), "{sent}");
    }

    let first = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 2}),
        Some("mcp-recipient"),
    );
    let second = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 2}),
        Some("mcp-recipient"),
    );
    assert_eq!(first["messages"][0]["content"], "mail-0", "{first}");
    assert_eq!(first["messages"][1]["content"], "mail-1", "{first}");
    assert_eq!(second["messages"][0]["content"], "mail-2", "{second}");
    assert!(second["next_since"].as_u64() > first["next_since"].as_u64());
}

#[test]
fn messaging_inbox_without_limit_returns_every_retained_fresh_message() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    for index in 0..crate::state::AGENT_INBOX_CAPACITY {
        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": format!("mail-{index}")}),
            Some("mcp-sender"),
        );
        assert!(sent.get("error").is_none(), "{sent}");
    }
    let read = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-recipient"),
    );
    assert_eq!(read["count"], 100, "{read}");
    assert_eq!(read["messages"][0]["content"], "mail-0");
    assert_eq!(read["messages"][99]["content"], "mail-99");
    assert_eq!(read["has_more"], false);
}

#[test]
fn messaging_inbox_limit_cannot_exceed_retention_bound() {
    let state = test_state();
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    for index in 0..3 {
        state.push_agent_inbox(
            TEST_UUID_B,
            crate::state::AgentMessage {
                id: format!("mail-{index}"),
                from_tuic_session: TEST_UUID_A.into(),
                from_name: "sender".into(),
                content: format!("mail-{index}"),
                timestamp: index + 1,
                report: None,
                delivered_via_channel: false,
            },
        );
    }
    let schema = native_tool_definitions();
    let agent = schema
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "agent")
        .unwrap();
    assert_eq!(agent["inputSchema"]["properties"]["limit"]["maximum"], 100);
    assert_eq!(agent["inputSchema"]["properties"]["limit"]["minimum"], 1);
    let first = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 0}),
        Some("mcp-recipient"),
    );
    assert_eq!(first["count"], 1);
    assert_eq!(first["messages"][0]["content"], "mail-0");
    assert_eq!(first["has_more"], true);
    let read = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": u64::MAX}),
        Some("mcp-recipient"),
    );
    assert_eq!(read["count"], 2);
    assert_eq!(read["messages"][0]["content"], "mail-1");
    assert_eq!(read["messages"][1]["content"], "mail-2");
    assert_eq!(read["has_more"], false);
}

#[test]
fn messaging_inbox_reuses_consumed_peer_mail_capacity_without_losing_unread_mail() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    for index in 0..crate::state::AGENT_INBOX_CAPACITY {
        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": format!("mail-{index}")}),
            Some("mcp-sender"),
        );
        assert!(sent.get("error").is_none(), "{sent}");
    }
    let read = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 100}),
        Some("mcp-recipient"),
    );
    assert_eq!(read["count"], 100);
    assert_eq!(read["messages"][0]["content"], "mail-0");
    assert_eq!(read["messages"][99]["content"], "mail-99");

    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "fresh"}),
        Some("mcp-sender"),
    );
    assert!(
        sent.get("error").is_none(),
        "consumed mail should free capacity: {sent}"
    );
    let fresh = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-recipient"),
    );
    assert_eq!(fresh["count"], 1, "{fresh}");
    assert_eq!(fresh["messages"][0]["content"], "fresh");
    assert!(fresh["next_since"].as_u64() > read["next_since"].as_u64());
    assert!(
        fresh.get("missed_count").is_none(),
        "read mail was not missed: {fresh}"
    );
    assert_eq!(state.agent_inbox.get(TEST_UUID_B).unwrap().len(), 100);
}

#[test]
fn messaging_inbox_missed_count_on_eviction() {
    let state = test_state();
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a01",
        "alice",
        "mcp-1",
    );
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a02",
        "bob",
        "mcp-2",
    );

    // Fill with lifecycle state observations, which are replaceable.
    for i in 0..crate::state::AGENT_INBOX_CAPACITY {
        state.push_agent_inbox(
            "550e8400-e29b-41d4-a716-446655440a02",
            crate::state::AgentMessage {
                id: format!("tuic-auto-state-{i}"),
                from_tuic_session: "child".into(),
                from_name: "tuic".into(),
                content: format!("state-{i}"),
                timestamp: i as u64,
                report: None,
                delivered_via_channel: false,
            },
        );
    }
    let sent = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "to": "550e8400-e29b-41d4-a716-446655440a02", "message": "peer-result"
        }),
        Some("mcp-1"),
    );
    assert!(
        sent.get("error").is_none(),
        "peer mail replaces lifecycle: {sent}"
    );
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 200}),
        Some("mcp-2"),
    );
    assert_eq!(
        inbox["missed_count"].as_u64(),
        Some(1),
        "the lifecycle eviction must be reported"
    );
    assert_eq!(
        inbox["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["content"] == "peer-result")
            .count(),
        1
    );

    // Second read — counter reset after first read
    let inbox2 = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-2"),
    );
    assert_eq!(
        inbox2["missed_count"].as_u64().unwrap_or(0),
        0,
        "counter reset after read"
    );
}

#[test]
fn messaging_inbox_counts_peer_evicted_by_lifecycle_notice_as_missed() {
    let state = test_state();
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a01",
        "alice",
        "mcp-1",
    );
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a02",
        "bob",
        "mcp-2",
    );

    for i in 0..crate::state::AGENT_INBOX_CAPACITY {
        let sent = handle_messaging(
            &state,
            &serde_json::json!({
                "action": "send", "to": "550e8400-e29b-41d4-a716-446655440a02", "message": format!("peer-{i}")
            }),
            Some("mcp-1"),
        );
        assert!(
            sent.get("error").is_none(),
            "peer message {i} must fit: {sent}"
        );
    }

    state.push_agent_inbox(
        "550e8400-e29b-41d4-a716-446655440a02",
        crate::state::AgentMessage {
            id: "tuic-auto-state-overflow".into(),
            from_tuic_session: "child".into(),
            from_name: "tuic".into(),
            content: "state update".into(),
            timestamp: u64::MAX,
            report: None,
            delivered_via_channel: false,
        },
    );

    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox", "limit": 200}),
        Some("mcp-2"),
    );
    assert_eq!(
        inbox["missed_count"].as_u64(),
        Some(1),
        "the recipient must learn that the oldest peer message was lost"
    );
    assert_eq!(inbox["messages"][0]["content"], "peer-1");
    assert_eq!(inbox["messages"][99]["content"], "state update");
}

#[test]
fn messaging_send_message_size_limit() {
    let state = test_state();
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a01",
        "alice",
        "mcp-1",
    );
    register_peer(
        &state,
        "550e8400-e29b-41d4-a716-446655440a02",
        "bob",
        "mcp-2",
    );

    let big_msg = "x".repeat(crate::state::AGENT_MESSAGE_MAX_BYTES + 1);
    let r = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send", "to": "550e8400-e29b-41d4-a716-446655440a02", "message": big_msg
        }),
        Some("mcp-1"),
    );
    assert!(r["error"].as_str().unwrap().contains("64 KB"));
}

#[cfg(unix)]
#[tokio::test]
async fn absent_spawn_cwd_uses_unbound_managed_header_and_rejects_bound_mismatch() {
    let state = test_state();
    insert_managed_test_session(&state, TEST_UUID_A, "/tmp");
    insert_managed_test_session(&state, TEST_UUID_B, "/");

    let unbound_hint =
        managed_parent_cwd_from_header(&state, Some("mcp-unbound"), Some(TEST_UUID_A));
    assert!(state.mcp.to_session.get("mcp-unbound").is_none());
    assert_eq!(
        resolve_effective_spawn_cwd(
            &state,
            None,
            unbound_hint.as_deref(),
            None,
            Some("mcp-unbound"),
        )
        .as_deref(),
        Some("/tmp"),
        "an unbound managed bridge may use its asserted PTY cwd"
    );

    let mut events = state.event_bus.subscribe();
    let spawned = handle_mcp_tool_call_with_context(
        &state,
        "127.0.0.1:0"
            .parse::<std::net::SocketAddr>()
            .unwrap()
            .into(),
        "agent",
        &serde_json::json!({
            "action": "spawn",
            "name": "cwd-regression-child",
            "prompt": "verify cwd",
            "binary_path": SHORT_LIVED_TEST_BINARY,
        }),
        Some("mcp-unbound"),
        unbound_hint.as_deref(),
    )
    .await;
    assert!(spawned.get("error").is_none(), "spawn failed: {spawned}");
    let created = events.try_recv().expect("spawn must emit session-created");
    match created {
        crate::state::AppEvent::SessionCreated { cwd, .. } => {
            assert_eq!(cwd.as_deref(), Some("/tmp"));
        }
        other => panic!("expected session-created, got {other:?}"),
    }

    state
        .mcp
        .to_session
        .insert("mcp-bound".to_string(), TEST_UUID_A.to_string());
    let mismatched_hint =
        managed_parent_cwd_from_header(&state, Some("mcp-bound"), Some(TEST_UUID_B));
    assert_eq!(
        mismatched_hint, None,
        "a bound caller rejects a spoofed header"
    );
    assert_eq!(
        resolve_effective_spawn_cwd(
            &state,
            None,
            mismatched_hint.as_deref(),
            Some(TEST_UUID_A),
            Some("mcp-bound"),
        )
        .as_deref(),
        Some("/tmp"),
        "the verified caller binding remains authoritative"
    );
    assert!(
        state.mcp.to_session.get("mcp-unbound").is_none(),
        "cwd fallback must not repair the missing identity binding"
    );
}

// ── is_valid_uuid ────────────────────────────────────────────────────────

#[test]
fn is_valid_uuid_accepts_well_formed_uuid() {
    assert!(is_valid_uuid("550e8400-e29b-41d4-a716-446655440000"));
    assert!(is_valid_uuid("00000000-0000-0000-0000-000000000000"));
}

#[test]
fn is_valid_uuid_rejects_injection_payloads() {
    assert!(!is_valid_uuid("injected\n## header"));
    assert!(!is_valid_uuid("short"));
    assert!(!is_valid_uuid(""));
    assert!(!is_valid_uuid("550e8400-e29b-41d4-a716-44665544000g")); // non-hex char
    assert!(!is_valid_uuid("550e8400e29b41d4a716446655440000")); // no dashes
}

// ── agent(register) UUID validation ─────────────────────────────────────

#[test]
fn agent_register_rejects_non_uuid_tuic_session() {
    let state = test_state();
    let result = handle_messaging(
        &state,
        &serde_json::json!({"action": "register", "tuic_session": "not-a-uuid"}),
        Some("mcp-reg-test"),
    );
    assert!(
        result["error"].as_str().is_some_and(|e| e.contains("UUID")),
        "register with non-UUID tuic_session must fail: {result}"
    );
}

#[test]
fn agent_register_accepts_valid_uuid() {
    let state = test_state();
    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register",
            "tuic_session": "550e8400-e29b-41d4-a716-446655440004"
        }),
        Some("mcp-reg-valid-test"),
    );
    assert!(
        result["ok"].as_bool() == Some(true),
        "register with valid UUID must succeed: {result}"
    );
}

// ── agent(send) + agent(inbox) caller resolution (RUST-3/PERF-2 — must use mcp_to_session O(1)) ──

#[test]
fn agent_send_succeeds_for_registered_peer() {
    let state = test_state();
    let sender_mcp = "mcp-send-sender";
    let sender_tuic = "550e8400-e29b-41d4-a716-446655440010";
    let recipient_mcp = "mcp-send-recipient";
    let recipient_tuic = "550e8400-e29b-41d4-a716-446655440011";
    register_peer(&state, sender_tuic, "alice", sender_mcp);
    register_peer(&state, recipient_tuic, "bob", recipient_mcp);

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": recipient_tuic,
            "message": "hello bob",
        }),
        Some(sender_mcp),
    );
    assert!(result.get("error").is_none(), "send must succeed: {result}");
    assert_eq!(result["delivery_path"], "inbox_only");
    assert!(
        result.get("recipient_state").is_none(),
        "generated/external peers have no PTY state"
    );
    let inbox = state
        .agent_inbox
        .get(recipient_tuic)
        .expect("recipient inbox exists");
    assert_eq!(inbox.len(), 1, "recipient should have 1 buffered message");
    assert_eq!(inbox[0].from_tuic_session, sender_tuic);
    assert_eq!(inbox[0].from_name, "alice");
}

/// A peer with no terminal must be told so at registration. Silence here is
/// what let an agent launched outside a TUIC PTY believe it was addressable:
/// it registered, mail arrived, and nothing ever surfaced it.
#[test]
fn register_reports_no_terminal_for_a_peer_without_a_pty() {
    let state = test_state();
    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "register",
            "tuic_session": "550e8400-e29b-41d4-a716-4466554400a1",
            "name": "orphan",
        }),
        Some("mcp-orphan"),
    );
    assert_eq!(result["ok"], true);
    assert_eq!(
        result["terminal"], false,
        "an identity with no live PTY must report terminal=false: {result}"
    );
    let identity = result["identity"].as_str().unwrap_or_default();
    assert!(
        identity.contains("NO terminal"),
        "the identity note must state the consequence, got: {identity}"
    );
    assert!(
        identity.contains("agent action=wait") || identity.contains("agent action=inbox"),
        "it must name the way out (consume your own inbox), got: {identity}"
    );
}

/// `send` to a terminal-less peer is accepted but NOT delivered: the sender must
/// be able to tell "it will act on this" from "it will never see this".
#[test]
fn send_to_a_peer_without_a_terminal_reports_not_delivered() {
    let state = test_state();
    let sender_mcp = "mcp-undeliverable-sender";
    let sender_tuic = "550e8400-e29b-41d4-a716-4466554400b0";
    let recipient_mcp = "mcp-undeliverable-recipient";
    let recipient_tuic = "550e8400-e29b-41d4-a716-4466554400b1";
    register_peer(&state, sender_tuic, "alice", sender_mcp);
    register_peer(&state, recipient_tuic, "phantom", recipient_mcp);

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": recipient_tuic,
            "message": "did you finish?",
        }),
        Some(sender_mcp),
    );
    // The mail is stored — that part did succeed.
    assert!(result.get("error").is_none(), "send must succeed: {result}");
    assert_eq!(result["delivery_path"], "inbox_only");
    // …but nothing will surface it.
    assert_eq!(
        result["delivered"], false,
        "inbox_only must not be reported as delivered: {result}"
    );
    let warning = result["warning"].as_str().unwrap_or_default();
    assert!(
        warning.contains("NO terminal"),
        "the warning must say the recipient cannot be woken, got: {warning}"
    );
}

/// The counterpart: a waiter consumed the message, so `delivered` is true and no
/// warning is attached. Guards against flagging healthy deliveries.
#[tokio::test]
async fn send_claimed_by_a_waiter_reports_delivered_without_warning() {
    let state = test_state();
    let sender_mcp = "mcp-waiter-sender";
    let sender_tuic = "550e8400-e29b-41d4-a716-4466554400c0";
    let recipient_mcp = "mcp-waiter-recipient";
    let recipient_tuic = "550e8400-e29b-41d4-a716-4466554400c1";
    register_peer(&state, sender_tuic, "alice", sender_mcp);
    register_peer(&state, recipient_tuic, "root", recipient_mcp);

    let waiting_state = Arc::clone(&state);
    let recipient = recipient_tuic.to_string();
    let waiter = tokio::spawn(async move {
        handle_agent_wait(
            &waiting_state,
            &serde_json::json!({"action": "wait", "timeout_ms": 5_000}),
            Some("mcp-waiter-recipient"),
        )
        .await
        .get("met")
        .cloned()
        .unwrap_or(serde_json::Value::Null)
        .as_bool()
        .unwrap_or(false)
            && !recipient.is_empty()
    });
    // Let the wait register its lease before sending.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": recipient_tuic,
            "message": "here is the result",
        }),
        Some(sender_mcp),
    );
    assert_eq!(result["delivery_path"], "waiter_and_inbox");
    assert_eq!(
        result["delivered"], true,
        "a waiter-owned message is delivered: {result}"
    );
    assert!(
        result.get("warning").is_none(),
        "a healthy delivery must carry no warning: {result}"
    );
    assert!(waiter.await.expect("waiter task"), "the wait must wake");
}

#[tokio::test]
async fn external_peer_wait_observes_message_sent_before_wait() {
    let state = test_state();
    let sender_mcp = "mcp-prewait-sender";
    let sender_tuic = "550e8400-e29b-41d4-a716-446655440020";
    let recipient_mcp = "mcp-prewait-recipient";
    let recipient_tuic = "550e8400-e29b-41d4-a716-446655440021";
    register_peer(&state, sender_tuic, "alice", sender_mcp);
    register_peer(&state, recipient_tuic, "root", recipient_mcp);

    let sent = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": recipient_tuic,
            "message": "completed",
        }),
        Some(sender_mcp),
    );
    assert_eq!(sent["delivery_path"], "inbox_only");
    assert_eq!(
        state.agent_delivery_owner(recipient_tuic, sent["message_id"].as_str().unwrap()),
        None
    );

    let received = handle_agent_wait(
        &state,
        &serde_json::json!({"action": "wait", "since": 0, "timeout_ms": 1}),
        Some(recipient_mcp),
    )
    .await;
    assert_eq!(received["met"], true);
    assert_eq!(received["new_messages"], 1);
    assert_eq!(received["messages"][0]["content"], "completed");
}

#[test]
fn agent_send_rejects_unregistered_caller() {
    let state = test_state();
    let recipient_tuic = "550e8400-e29b-41d4-a716-446655440012";
    register_peer(&state, recipient_tuic, "bob", "mcp-recipient-only");

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": recipient_tuic,
            "message": "ghost message",
        }),
        Some("mcp-not-registered"),
    );
    assert!(
        result["error"]
            .as_str()
            .is_some_and(|e| e.contains("not registered")),
        "send from unregistered MCP session must error: {result}"
    );
}

#[test]
fn agent_inbox_returns_messages_for_registered_caller() {
    let state = test_state();
    let mcp_sid = "mcp-inbox-self";
    let tuic = "550e8400-e29b-41d4-a716-446655440013";
    register_peer(&state, tuic, "self", mcp_sid);

    // Send a message to self so the inbox has one entry.
    let send_result = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": tuic, "message": "note to self"}),
        Some(mcp_sid),
    );
    assert!(
        send_result.get("error").is_none(),
        "send-to-self must succeed: {send_result}"
    );

    let result = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some(mcp_sid),
    );
    let messages = result["messages"]
        .as_array()
        .expect("inbox returns messages array");
    assert_eq!(
        messages.len(),
        1,
        "inbox should contain 1 message: {result}"
    );
    assert_eq!(messages[0]["content"].as_str(), Some("note to self"));
}

#[test]
fn agent_inbox_rejects_unregistered_caller() {
    let state = test_state();
    let result = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-no-register"),
    );
    assert!(
        result["error"]
            .as_str()
            .is_some_and(|e| e.contains("not registered")),
        "inbox call from unregistered MCP session must error: {result}"
    );
}

// -----------------------------------------------------------------------
// Bridge liveness poll (F60)
// -----------------------------------------------------------------------

/// Every bridge pings every 3s and asserts `x-tuic-session` on that ping.
/// An already-bound bridge has nothing to bind, so the poll must not queue
/// behind the process-global identity lock — with one bridge per agent
/// terminal that is N/3 acquisitions per second to rewrite identical values.
#[test]
fn ping_from_an_already_bound_bridge_does_not_take_the_identity_lock() {
    let state = test_state();
    let sid = insert_sse_session(&state);
    let tuic = uuid::Uuid::new_v4().to_string();
    // Bind the identity the way initialize does, before we take the guard.
    assert!(apply_initialize_identity(&state, &sid, Some(tuic.as_str())));

    // Hold the identity lock, then let the bridge ping. A ping that needs the
    // lock cannot answer until we let go.
    let guard = PEER_IDENTITY_BIND_LOCK.lock();
    let (tx, rx) = std::sync::mpsc::channel();
    let ping_state = state.clone();
    let ping_sid = sid.clone();
    let ping_tuic = tuic.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let mut headers = HeaderMap::new();
        headers.insert(MCP_SESSION_HEADER, ping_sid.parse().unwrap());
        headers.insert(TUIC_SESSION_HEADER, ping_tuic.parse().unwrap());
        let response = rt.block_on(async {
            mcp_post(
                State(ping_state),
                CallerAuthority::from(loopback_addr()),
                headers,
                Json(serde_json::json!({
                    "jsonrpc": "2.0", "id": 0, "method": "ping"
                })),
            )
            .await
            .into_response()
        });
        let _ = tx.send(response.status());
    });

    let outcome = rx.recv_timeout(std::time::Duration::from_secs(2));
    drop(guard);
    assert_eq!(
        outcome.ok(),
        Some(StatusCode::OK),
        "ping blocked on PEER_IDENTITY_BIND_LOCK"
    );
}

/// A desktop tab persists its own `$TUIC_SESSION`, which is NOT the key the
/// server filed its PTY under. Comparing the caller's identity with the PTY key
/// therefore answered "not the caller" for every desktop tab — the one case the
/// flag exists for, since an orchestrator that cannot recognise its own terminal
/// can close itself.
// Needs a runtime: creating a PTY arms the reader thread through tokio.
#[tokio::test]
async fn is_caller_holds_when_the_tuic_session_differs_from_the_pty_id() {
    let state = test_state();
    let Some(session_id) = create_test_session(&state) else {
        return;
    };
    let tab_uuid = "550e8400-e29b-41d4-a716-4466554417a0";
    assert_ne!(
        tab_uuid, session_id,
        "the two ids must differ for this test"
    );
    state.bind_live_pty(tab_uuid, &session_id);
    apply_initialize_identity(&state, "caller-mcp-alias", Some(tab_uuid));

    let entry = listed_entry(&state, &session_id, Some("caller-mcp-alias"));

    assert_eq!(
        entry["is_caller"], true,
        "the caller's own terminal must be recognised through its identity: {entry:?}"
    );
    assert_eq!(
        entry["tuic_session"], tab_uuid,
        "the list must publish the identity the terminal answers to"
    );
    kill_test_session(&state, &session_id);
}

/// Mail is filed under the peer key, so an alias or a PTY id has to be walked
/// back to the peer before delivery — otherwise "notify tu-1" is a dead letter.
// Needs a runtime: creating a PTY arms the reader thread through tokio.
#[tokio::test]
async fn agent_send_addresses_a_peer_by_alias_or_pty_id() {
    let state = test_state();
    let Some(session_id) = create_test_session(&state) else {
        return;
    };
    let sender_mcp = "mcp-alias-sender";
    let sender_tuic = "550e8400-e29b-41d4-a716-4466554417b0";
    let recipient_tuic = "550e8400-e29b-41d4-a716-4466554417b1";
    register_peer(&state, sender_tuic, "alice", sender_mcp);
    state.bind_live_pty(recipient_tuic, &session_id);
    register_peer(&state, recipient_tuic, "bob", "mcp-alias-recipient");
    let alias = state
        .session_maps
        .term_aliases
        .get(&session_id)
        .map(|entry| entry.value().clone())
        .expect("a spawned session has an alias");

    for reference in [alias.as_str(), session_id.as_str()] {
        let result = handle_messaging(
            &state,
            &serde_json::json!({
                "action": "send",
                "to": reference,
                "message": format!("addressed as {reference}"),
            }),
            Some(sender_mcp),
        );
        assert!(
            result.get("error").is_none(),
            "'{reference}' must reach the peer that owns the terminal: {result}"
        );
    }
    assert_eq!(
        state
            .agent_inbox
            .get(recipient_tuic)
            .map(|inbox| inbox.len())
            .unwrap_or(0),
        2,
        "both addresses must file mail under the one peer key"
    );

    let unknown = handle_messaging(
        &state,
        &serde_json::json!({"action": "send", "to": "nobody", "message": "hi"}),
        Some(sender_mcp),
    );
    let error = unknown["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("alias"),
        "the error must name every address form, got: {error}"
    );
    kill_test_session(&state, &session_id);
}

/// `list_peers` is how one agent finds another. Without the terminal address it
/// returns names nothing can be typed into, while `registered_at`, `mail_wake`
/// and `count` are derivable or constant.
// Needs a runtime: creating a PTY arms the reader thread through tokio.
#[tokio::test]
async fn list_peers_reports_the_terminal_address_of_a_peer() {
    let state = test_state();
    let Some(session_id) = create_test_session(&state) else {
        return;
    };
    let peer_tuic = "550e8400-e29b-41d4-a716-4466554417c0";
    state.bind_live_pty(peer_tuic, &session_id);
    register_peer(&state, peer_tuic, "bob", "mcp-listpeers-alias");
    let alias = state
        .session_maps
        .term_aliases
        .get(&session_id)
        .map(|entry| entry.value().clone())
        .expect("a spawned session has an alias");

    let listed = handle_messaging(
        &state,
        &serde_json::json!({"action": "list_peers"}),
        Some("mcp-listpeers-alias"),
    );
    assert!(
        listed.get("count").is_none(),
        "count restates the length of the array beside it: {listed}"
    );
    let peer = listed["peers"]
        .as_array()
        .expect("peers is an array")
        .iter()
        .find(|peer| peer["tuic_session"] == peer_tuic)
        .expect("the registered peer must be listed")
        .as_object()
        .expect("peer entry is an object");
    assert_eq!(peer["alias"], alias, "the short address must be published");
    assert_eq!(
        peer["session_id"], session_id,
        "the terminal behind the peer must be named"
    );
    for dropped in ["registered_at", "mail_wake"] {
        assert!(
            !peer.contains_key(dropped),
            "{dropped} is not something a sender acts on"
        );
    }
    kill_test_session(&state, &session_id);
}

/// A field that is always the same value carries no information. `delivered`
/// and `delivery_path` are the whole verdict.
#[test]
fn send_response_carries_only_the_delivery_verdict() {
    let state = test_state();
    let sender_mcp = "mcp-constant-sender";
    let sender_tuic = "550e8400-e29b-41d4-a716-4466554417d0";
    let recipient_tuic = "550e8400-e29b-41d4-a716-4466554417d1";
    register_peer(&state, sender_tuic, "alice", sender_mcp);
    register_peer(&state, recipient_tuic, "phantom", "mcp-constant-recipient");

    let result = handle_messaging(
        &state,
        &serde_json::json!({
            "action": "send",
            "to": recipient_tuic,
            "message": "did you finish?",
        }),
        Some(sender_mcp),
    );
    for constant in [
        "ok",
        "accepted",
        "buffered_in_inbox",
        "recipient_has_terminal",
    ] {
        assert!(
            result.get(constant).is_none(),
            "{constant} never varies with the outcome: {result}"
        );
    }
    assert_eq!(result["delivered"], false);
    assert_eq!(result["delivery_path"], "inbox_only");
    assert!(
        result["warning"]
            .as_str()
            .unwrap_or_default()
            .contains("NO terminal"),
        "the warning still has to say the recipient cannot be woken: {result}"
    );
}

/// An auto-bound managed peer is the terminal it runs in. Naming every one of
/// them "agent" makes `list_peers` a list of identical rows.
// Needs a runtime: creating a PTY arms the reader thread through tokio.
#[tokio::test]
async fn an_auto_bound_peer_is_named_after_its_alias() {
    let state = test_state();
    let Some(session_id) = create_test_session(&state) else {
        return;
    };
    let tab_uuid = "550e8400-e29b-41d4-a716-4466554417e0";
    state.bind_live_pty(tab_uuid, &session_id);
    let alias = state
        .session_maps
        .term_aliases
        .get(&session_id)
        .map(|entry| entry.value().clone())
        .expect("a spawned session has an alias");

    apply_initialize_identity(&state, "mcp-autobind-alias", Some(tab_uuid));

    assert_eq!(
        state.peer_agents.get(tab_uuid).expect("peer bound").name,
        alias,
        "an auto-bound peer must answer to the address its tab shows"
    );
    kill_test_session(&state, &session_id);
}

/// ego launches its stdio MCP servers with a scrubbed environment, so the bridge
/// asserts no `x-tuic-session`; only its parent (ego) still holds the PTY identity.
///
/// RED: ego_child_without_session_header_binds_through_process_ancestry —
/// catches: identity read only from a header the ego-launched bridge cannot send.
#[cfg(unix)]
#[tokio::test]
async fn ego_child_without_session_header_binds_through_process_ancestry() {
    assert_scrubbed_bridge_ancestry(false, false).await;
}

// Catches: ancestry recovery crosses a detached command and impersonates its
// foreground runner even after the bridge scrubs the command boundary marker.
#[cfg(unix)]
#[tokio::test]
async fn bg_command_boundary_stops_scrubbed_bridge_parent_identity_recovery_2100() {
    assert_scrubbed_bridge_ancestry(true, false).await;
}

// Catches: removing TUIC_SESSION alone lets initialize recover the parent's identity.
#[cfg(unix)]
#[tokio::test]
async fn redirected_ego_ancestry_does_not_bind_parent_2719() {
    assert_scrubbed_bridge_ancestry(false, true).await;
}

#[cfg(unix)]
async fn assert_scrubbed_bridge_ancestry(background: bool, isolated: bool) {
    use std::io::{BufRead, BufReader};
    // A platform binary's environment is unreadable on macOS, and ego is not one:
    // run the identity holder from a copy (macOS /bin/sh stays unreadable even
    // so, dash does not). Its `sleep` child (the stand-in bridge) has the variable
    // removed.
    let holder = crate::test_support::test_temp_root().join(if isolated {
        "isolated-holder-sh-2719"
    } else if background {
        "bg-holder-sh-2100"
    } else {
        "ego-holder-sh"
    });
    let shell = if cfg!(target_os = "macos") {
        "/bin/dash"
    } else {
        "/bin/sh"
    };
    std::fs::copy(shell, &holder).expect("copy shell");
    // A copied Apple binary loses its platform signature and is killed at exec.
    #[cfg(target_os = "macos")]
    assert!(
        tuic_ipc::process::background_command("codesign")
            .args(["-s", "-", "-f"])
            .arg(&holder)
            .status()
            .expect("codesign")
            .success()
    );
    let command = if isolated {
        r#"env -u TUIC_SESSION TUIC_CONTEXT_ISOLATED=1 "$0" -c 'env -u TUIC_CONTEXT_ISOLATED "$0" -c "$1" & wait' "$0" 'echo "$$ $PPID"; exec sleep 60' & wait"#
    } else if background {
        // The unmarked grandchild models an agent that scrubs its MCP bridge.
        r#"env -u TUIC_SESSION TUIC_BG_COMMAND=1 "$0" -c 'env -u TUIC_BG_COMMAND "$0" -c "$1" & wait' "$0" 'echo "$$ $PPID"; exec sleep 60' & wait"#
    } else {
        r#"env -u TUIC_SESSION "$0" -c 'echo "$$ $PPID"; exec sleep 60' & wait"#
    };
    let mut parent = tuic_ipc::process::background_command(&holder)
        // Publish the PIDs from the scrubbed child, after `env` has exec'd it.
        // An absent environment during exec is not proof that scrubbing finished.
        .args(["-c", command])
        .env("TUIC_SESSION", TEST_UUID_A)
        .env_remove("TUIC_BG_COMMAND")
        .env_remove("TUIC_CONTEXT_ISOLATED")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn sh");
    let mut line = String::new();
    BufReader::new(parent.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let (bridge_pid, holder_pid) = line.trim().split_once(' ').expect("two pids");
    let bridge_pid = bridge_pid.to_string();
    assert_eq!(
        crate::process_env::read_process_env_var(parent.id(), "TUIC_SESSION"),
        Some(TEST_UUID_A.to_string()),
        "fixture: the launching process must hold the identity and be readable"
    );
    assert_eq!(
        crate::process_env::read_process_env_var(bridge_pid.parse().unwrap(), "TUIC_SESSION"),
        None,
        "fixture: the stand-in bridge must not hold the identity itself"
    );

    assert_eq!(
        crate::process_env::read_process_env_var(bridge_pid.parse().unwrap(), "TUIC_BG_COMMAND"),
        None,
        "fixture: the bridge must scrub the boundary too, requiring an ancestor check"
    );
    if isolated {
        assert_eq!(
            crate::process_env::read_process_env_var(
                bridge_pid.parse().unwrap(),
                "TUIC_CONTEXT_ISOLATED"
            ),
            None,
            "fixture: the bridge scrubs the isolation marker"
        );
        assert_eq!(
            crate::process_env::read_process_env_var(
                holder_pid.parse().unwrap(),
                "TUIC_CONTEXT_ISOLATED"
            )
            .as_deref(),
            Some("1"),
            "fixture: the advisor retains the ancestry boundary"
        );
    }
    if background {
        assert_eq!(
            crate::process_env::read_process_env_var(
                holder_pid.parse().unwrap(),
                "TUIC_BG_COMMAND"
            )
            .as_deref(),
            Some("1")
        );
    }
    let state = test_state();
    let mut headers = HeaderMap::new();
    headers.insert(CLIENT_PID_HEADER, bridge_pid.parse().unwrap());
    mcp_post(
        State(Arc::clone(&state)),
        CallerAuthority::from("127.0.0.1:1".parse::<std::net::SocketAddr>().unwrap()),
        headers,
        Json(serde_json::json!({
            "jsonrpc":"2.0", "id":1, "method":"initialize", "params":{
                "protocolVersion":"2025-06-18",
                "clientInfo":{"name":"tuic-bridge","version":"test"}
            }
        })),
    )
    .await;

    let bound: Vec<String> = state
        .mcp
        .to_session
        .iter()
        .map(|entry| entry.value().clone())
        .collect();
    let _ = tuic_ipc::process::background_command("kill")
        .arg(&bridge_pid)
        .status();
    if background || isolated {
        let _ = tuic_ipc::process::background_command("kill")
            .arg(holder_pid)
            .output();
    }
    let _ = parent.kill();
    let _ = parent.wait();
    let expected = if background || isolated {
        vec![]
    } else {
        vec![TEST_UUID_A.to_string()]
    };
    assert_eq!(bound, expected);
}

// Catches: one oversized UTF-8 inbox item bypasses the byte bound or consumes unread text.
#[test]
fn oversized_mcp_item_respects_byte_budget_and_continues() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "budget", "mcp-budget");
    let content = "界\"\n".repeat(9000);
    state.push_agent_inbox(
        TEST_UUID_A,
        crate::state::AgentMessage {
            id: "large".into(),
            from_tuic_session: "lead".into(),
            from_name: "lead".into(),
            content: content.clone(),
            timestamp: 1000,
            report: None,
            delivered_via_channel: false,
        },
    );
    let mut args = serde_json::json!({"action":"inbox", "byte_budget":4096});
    let mut text = String::new();
    let mut pages = 0;
    loop {
        let page = handle_messaging(&state, &args, Some("mcp-budget"));
        let bytes = serde_json::to_vec(&page).unwrap().len();
        assert!(bytes <= 4096, "oversized inbox response: {bytes} bytes");
        text.push_str(page["chunk"].as_str().unwrap());
        pages += 1;
        if page["continuation"].is_null() {
            break;
        }
        assert_eq!(
            state
                .agent_read_cursor
                .get(TEST_UUID_A)
                .map(|v| *v)
                .unwrap_or(0),
            0
        );
        if pages == 1 {
            state.push_agent_inbox(
                TEST_UUID_A,
                crate::state::AgentMessage {
                    id: "new".into(),
                    from_tuic_session: "lead".into(),
                    from_name: "lead".into(),
                    content: "new mail".into(),
                    timestamp: 2000,
                    report: None,
                    delivered_via_channel: false,
                },
            );
        }
        args["continuation"] = page["continuation"].clone();
    }
    let result: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(result["messages"][0]["content"], content);
    assert_eq!(*state.agent_read_cursor.get(TEST_UUID_A).unwrap(), 1000);
    assert!(pages > 1);
    let next = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-budget"),
    );
    assert_eq!(next["count"], 1);
    assert_eq!(next["messages"][0]["id"], "new");
}

// Catches: compact scoped lookup turns unknown state or an unresolved recipient into idle/empty success.
#[test]
fn compact_inventory_keeps_unknown_state_and_scoped_recipient_errors() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "one", "mcp-one");
    register_peer(&state, TEST_UUID_B, "two", "mcp-two");
    let result = handle_messaging(
        &state,
        &serde_json::json!({"action":"list_peers","to":"one","compact":true}),
        Some("mcp-one"),
    );
    assert_eq!(result["peers"].as_array().unwrap().len(), 1);
    assert_eq!(result["peers"][0]["tuic_session"], TEST_UUID_A);
    assert_eq!(result["peers"][0]["state"], "unknown");
    assert!(result["peers"][0]["activity_age_ms"].is_null());
    assert!(
        result["peers"][0]["omitted_fields"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("orchestrator"))
    );
    let missing = handle_messaging(
        &state,
        &serde_json::json!({"action":"list_peers","to":"missing"}),
        Some("mcp-one"),
    );
    assert!(missing.get("error").is_some());
}

// Catches: two snapshot acknowledgements subtract the same historical loss count from newer losses.
#[test]
fn overlapping_inbox_snapshots_do_not_erase_new_eviction_losses() {
    for legacy_first in [false, true] {
        let state = test_state();
        register_peer(&state, TEST_UUID_A, "overlap", "mcp-overlap");
        let push = |index: usize| {
            state.push_agent_inbox(
                TEST_UUID_A,
                crate::state::AgentMessage {
                    id: format!("message-{index}"),
                    from_tuic_session: "lead".into(),
                    from_name: "lead".into(),
                    content: "x".repeat(1800),
                    timestamp: index as u64 + 1,
                    report: None,
                    delivered_via_channel: false,
                },
            );
        };
        for index in 0..105 {
            push(index);
        }
        let args = serde_json::json!({"action":"inbox","limit":1,"since":0,"byte_budget":1024});
        let first_a = handle_messaging(&state, &args, Some("mcp-overlap"));
        let first_b = handle_messaging(&state, &args, Some("mcp-overlap"));
        let finish = |mut page: serde_json::Value| {
            while !page["continuation"].is_null() {
                let mut request = args.clone();
                request["continuation"] = page["continuation"].clone();
                page = handle_messaging(&state, &request, Some("mcp-overlap"));
                assert!(page.get("error").is_none(), "{page}");
            }
        };
        if legacy_first {
            let legacy = handle_messaging(
                &state,
                &serde_json::json!({"action":"inbox","limit":1}),
                Some("mcp-overlap"),
            );
            assert_eq!(legacy["missed_count"], 5);
        } else {
            finish(first_a.clone());
        }
        // The first eviction is the message acknowledged by A; the other two are unread losses.
        for index in 105..108 {
            push(index);
        }
        if legacy_first {
            finish(first_a);
        }
        finish(first_b);
        let next = handle_messaging(
            &state,
            &serde_json::json!({"action":"inbox","limit":1}),
            Some("mcp-overlap"),
        );
        assert_eq!(
            next["missed_count"], 2,
            "B must not erase losses that occurred after capture"
        );
    }
}

// Catches: unsupported wait budgets are silently ignored after the wait consumes the oversized mail.
#[tokio::test]
async fn agent_wait_rejects_byte_budget_before_consuming_mail() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "wait-budget", "mcp-wait-budget");
    state.push_agent_inbox(
        TEST_UUID_A,
        crate::state::AgentMessage {
            id: "wait-large".into(),
            from_tuic_session: "lead".into(),
            from_name: "lead".into(),
            content: "x".repeat(2000),
            timestamp: 1000,
            report: None,
            delivered_via_channel: false,
        },
    );
    let result = handle_agent_wait(
        &state,
        &serde_json::json!({"action":"wait","byte_budget":1024}),
        Some("mcp-wait-budget"),
    )
    .await;
    assert_eq!(result["error"], "wait_byte_budget_unsupported");
    let unread = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-wait-budget"),
    );
    assert_eq!(unread["messages"][0]["id"], "wait-large");
}

// Catches: routine lifecycle mail wakes a result subscriber, or a legacy reader
// consumes another subscriber's RESULT. Fixture is audit transcript lines 2241/2249.
#[tokio::test]
async fn actionable_subscription_isolates_cursors_and_wakes_once() {
    let state = test_state();
    apply_initialize_identity(&state, "subscription-test", Some(TEST_UUID_A));
    for id in ["pump", "watcher"] {
        let reply = handle_messaging(
            &state,
            &serde_json::json!({
                "action":"subscribe", "subscription_id":id, "filter":"actionable"
            }),
            Some("subscription-test"),
        );
        assert_eq!(
            reply["subscription_id"], id,
            "independent durable subscription: {reply}"
        );
    }
    let fixture: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("fixtures/actionable-lifecycle-mail.json")).unwrap();
    for m in fixture {
        state.push_agent_inbox(
            TEST_UUID_A,
            crate::state::AgentMessage {
                id: m["id"].as_str().unwrap().into(),
                from_tuic_session: m["from_tuic_session"].as_str().unwrap().into(),
                from_name: m["from_name"].as_str().unwrap().into(),
                content: m["content"].as_str().unwrap().into(),
                timestamp: m["timestamp"].as_u64().unwrap(),
                report: None,
                delivered_via_channel: false,
            },
        );
    }
    let request = serde_json::json!({"action":"wait", "subscription_id":"pump", "timeout_ms":1});
    let quiet = handle_agent_wait(&state, &request, Some("subscription-test")).await;
    assert_eq!(
        quiet["timed_out"], true,
        "lifecycle-only traffic must not wake: {quiet}"
    );
    state.push_agent_inbox(
        TEST_UUID_A,
        crate::state::AgentMessage {
            id: "subscription-result".into(),
            from_tuic_session: "child".into(),
            from_name: "child".into(),
            content: "RESULT captured mail replay complete".into(),
            timestamp: 1791910429394,
            report: None,
            delivered_via_channel: false,
        },
    );
    let legacy = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("subscription-test"),
    );
    assert_eq!(legacy["count"], 5);
    let result = handle_agent_wait(&state, &request, Some("subscription-test")).await;
    assert_eq!(result["messages"].as_array().unwrap().len(), 1);
    assert_eq!(result["messages"][0]["id"], "subscription-result");
    let cursor = result["cursor"].clone();
    // Disconnect before ack: the batch remains recoverable, not silently consumed.
    let retry = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox", "subscription_id":"pump"}),
        Some("subscription-test"),
    );
    assert_eq!(retry["messages"], result["messages"]);
    let ack = handle_messaging(
        &state,
        &serde_json::json!({"action":"ack", "subscription_id":"pump", "cursor":cursor}),
        Some("subscription-test"),
    );
    assert!(ack.get("error").is_none(), "{ack}");
    let quiet = handle_agent_wait(&state, &request, Some("subscription-test")).await;
    assert_eq!(
        quiet["timed_out"], true,
        "acknowledged RESULT must not wake twice"
    );
    let watcher = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox", "subscription_id":"watcher"}),
        Some("subscription-test"),
    );
    assert_eq!(
        watcher["messages"], result["messages"],
        "pump must not consume watcher mail"
    );
}

// Catches: a durable subscription ACK fails to settle the same delivery owners
// as a paged snapshot, or overlapping ACKs erase newer unread-loss accounting.
#[test]
fn actionable_subscription_snapshot_overlap_keeps_missed_count_exact() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "overlap", "mcp-overlap");
    let invoke = |args| handle_messaging(&state, &args, Some("mcp-overlap"));
    let subscribed = invoke(
        serde_json::json!({"action":"subscribe","subscription_id":"overlap","filter":"all"}),
    );
    assert!(subscribed.get("error").is_none(), "{subscribed}");
    let push = |index: u64| {
        state.push_agent_inbox(
            TEST_UUID_A,
            crate::state::AgentMessage {
                id: format!("overlap-{index}"),
                from_tuic_session: "child".into(),
                from_name: "child".into(),
                content: format!("RESULT {index} {}", "x".repeat(1800)),
                timestamp: index + 1,
                report: None,
                delivered_via_channel: false,
            },
        )
    };
    for index in 0..=100 {
        push(index);
    }
    let page_args = serde_json::json!({"action":"inbox","since":0,"limit":100,"byte_budget":1024});
    let first = invoke(page_args.clone());
    let second = invoke(page_args.clone());
    assert!(
        first["continuation"].is_string(),
        "fixture must exercise deferred snapshot ACK"
    );
    let finish = |mut page: serde_json::Value| {
        while page["continuation"].is_string() {
            let mut args = page_args.clone();
            args["continuation"] = page["continuation"].clone();
            page = invoke(args);
            assert!(page.get("error").is_none(), "{page}");
        }
    };
    let legacy = || invoke(serde_json::json!({"action":"inbox","since":0,"limit":1}));
    assert_eq!(legacy()["missed_count"], 1);
    let batch =
        invoke(serde_json::json!({"action":"inbox","subscription_id":"overlap","limit":100}));
    let ack = invoke(
        serde_json::json!({"action":"ack","subscription_id":"overlap","cursor":batch["cursor"]}),
    );
    assert!(ack.get("error").is_none(), "{ack}");
    push(101);
    assert_eq!(
        legacy()["missed_count"].as_u64().unwrap_or(0),
        0,
        "evicting subscription-observed mail is not a new loss"
    );
    finish(first);
    for index in 102..=201 {
        push(index);
    }
    finish(second);
    assert_eq!(
        legacy()["missed_count"],
        1,
        "an overlapping old snapshot ACK cannot erase a newer unread loss"
    );
}

// Catches: the admitted subscription actions bypass dispatch, remote restrictions,
// or accidentally enter the legacy pager and consume a different reader.
#[tokio::test]
async fn actionable_subscription_dispatch_preserves_readers_and_loopback_boundary() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "dispatch", "mcp-sub-dispatch");
    state.orchestrator_peers.insert(TEST_UUID_A.into());
    for args in [
        serde_json::json!({"action":"subscribe","subscription_id":"dispatch"}),
        serde_json::json!({"action":"ack","subscription_id":"dispatch","cursor":0}),
        serde_json::json!({"action":"unsubscribe","subscription_id":"dispatch"}),
    ] {
        let denied = handle_mcp_tool_call(
            &state,
            "192.0.2.1:1234".parse().unwrap(),
            "agent",
            &args,
            Some("mcp-sub-dispatch"),
        )
        .await;
        assert_eq!(
            denied["error"],
            "Inter-agent messaging is restricted to localhost or authenticated connections",
            "{denied}"
        );
    }
    let subscribed = handle_mcp_tool_call(
        &state,
        loopback_addr(),
        "agent",
        &serde_json::json!({"action":"subscribe","subscription_id":"dispatch"}),
        Some("mcp-sub-dispatch"),
    )
    .await;
    assert_eq!(subscribed["subscription_id"], "dispatch", "{subscribed}");
    state.push_agent_inbox(
        TEST_UUID_A,
        crate::state::AgentMessage {
            id: "dispatch-result".into(),
            from_tuic_session: "child".into(),
            from_name: "child".into(),
            content: "RESULT dispatch".into(),
            timestamp: 1,
            report: None,
            delivered_via_channel: false,
        },
    );
    for paging in [
        serde_json::json!({"byte_budget":1024}),
        serde_json::json!({"continuation":"not-a-legacy-token"}),
    ] {
        let mut args = serde_json::json!({"action":"inbox","subscription_id":"dispatch"});
        args.as_object_mut()
            .unwrap()
            .extend(paging.as_object().unwrap().clone());
        let refused = handle_mcp_tool_call(
            &state,
            loopback_addr(),
            "agent",
            &args,
            Some("mcp-sub-dispatch"),
        )
        .await;
        assert_eq!(
            refused["error"], "subscription_byte_budget_unsupported",
            "{refused}"
        );
        assert_eq!(refused["effect"], "not_started");
        // HTTP/ACP service calls reject the same options before journal effects.
        assert_eq!(
            crate::mail_subscriptions::action(&state, TEST_UUID_A, &args),
            refused
        );
    }
    assert!(state.agent_read_cursor.get(TEST_UUID_A).is_none());
    let batch = handle_mcp_tool_call(
        &state,
        loopback_addr(),
        "agent",
        &serde_json::json!({"action":"inbox","subscription_id":"dispatch"}),
        Some("mcp-sub-dispatch"),
    )
    .await;
    assert_eq!(batch["messages"][0]["id"], "dispatch-result", "{batch}");
    assert_eq!(batch["acknowledged_cursor"], 0);
    let ack = handle_mcp_tool_call(
        &state,
        loopback_addr(),
        "agent",
        &serde_json::json!({"action":"ack","subscription_id":"dispatch","cursor":batch["cursor"]}),
        Some("mcp-sub-dispatch"),
    )
    .await;
    assert_eq!(ack["acknowledged"], true, "{ack}");
    let legacy = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-sub-dispatch"),
    );
    assert_eq!(legacy["messages"][0]["id"], "dispatch-result");
    let removed = handle_mcp_tool_call(
        &state,
        loopback_addr(),
        "agent",
        &serde_json::json!({"action":"unsubscribe","subscription_id":"dispatch"}),
        Some("mcp-sub-dispatch"),
    )
    .await;
    assert_eq!(removed["removed"], true, "{removed}");
}

// Catches: a filtered ACK jumps over an unmatched live message and retracts its wake.
#[cfg(unix)]
#[test]
fn actionable_subscription_filtered_ack_keeps_unobserved_wake_gap() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "gap", "mcp-sub-gap");
    let invoke = |args| handle_messaging(&state, &args, Some("mcp-sub-gap"));
    assert!(
        invoke(serde_json::json!({"action":"subscribe","subscription_id":"exit","filter":"exit"}))
            .get("error")
            .is_none()
    );
    for (id, from_name, content, timestamp) in [
        ("unmatched-mail", "child", "RESULT not an exit", 1),
        (
            "tuic-auto-gap-exit",
            "tuic",
            r#"{"type":"state_change","state":"exited","exit_code":0}"#,
            2,
        ),
    ] {
        state.push_agent_inbox(
            TEST_UUID_A,
            crate::state::AgentMessage {
                id: id.into(),
                from_tuic_session: "child".into(),
                from_name: from_name.into(),
                content: content.into(),
                timestamp,
                report: None,
                delivered_via_channel: false,
            },
        );
        state.assign_orchestrator_delivery_with_wake_attempt(
            TEST_UUID_A,
            id,
            timestamp,
            false,
            || panic!("busy fixture must not attempt a wake"),
        );
    }
    let batch = invoke(serde_json::json!({"action":"inbox","subscription_id":"exit"}));
    assert_eq!(batch["count"], 1, "{batch}");
    assert_eq!(batch["messages"][0]["id"], "tuic-auto-gap-exit");
    let ack = invoke(
        serde_json::json!({"action":"ack","subscription_id":"exit","cursor":batch["cursor"]}),
    );
    assert!(ack.get("error").is_none(), "{ack}");
    state.orchestrator_peers.insert(TEST_UUID_A.to_owned());
    let output = install_completed_agent_submission_probe(&state, TEST_UUID_A, "ego");
    crate::pty::route_registered_orchestrator_mail(&state, TEST_UUID_A, "unmatched-mail", 1);
    let notice = output
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("unmatched RESULT must retain its eventual terminal wake");
    assert!(notice.contains("agent action=inbox"), "{notice:?}");
    let unread = invoke(serde_json::json!({"action":"inbox"}));
    assert_eq!(unread["messages"][0]["id"], "unmatched-mail");
}

#[cfg(unix)]
struct InterruptProbeWriter {
    bytes: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    writes: std::sync::mpsc::Sender<Vec<u8>>,
}

#[cfg(unix)]
impl std::io::Write for InterruptProbeWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.bytes.lock().unwrap().extend_from_slice(bytes);
        let _ = self.writes.send(bytes.to_vec());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Catches payload typed before idle, or an interrupt request that never sends Esc.
/// Also catches a declared question that refuses urgent mail like a dialog, or that the
/// mail of a peer closes.
#[cfg(unix)]
#[test]
fn interrupt_mail_sends_escape_before_payload_and_waits_for_idle() {
    // The declared question of the recipient, and if the sender is its parent.
    for (agent_type, urgency, declared, from_parent) in [
        ("claude", "urgent", false, false),
        ("claude", "interrupt", false, false),
        ("ego", "urgent", false, false),
        ("ego", "interrupt", false, false),
        ("claude", "urgent", true, false),
        ("claude", "urgent", true, true),
    ] {
        let state = test_state();
        register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
        register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
        crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_BUSY);
        state
            .session_maps
            .session_states
            .get_mut(TEST_UUID_B)
            .unwrap()
            .agent_type = Some(agent_type.into());
        if from_parent {
            state
                .session_maps
                .session_parent
                .insert(TEST_UUID_B.into(), TEST_UUID_A.into());
        }
        let mut events = state.event_bus.subscribe();
        if declared {
            state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                session_id: TEST_UUID_B.into(),
                parsed: serde_json::json!({"type": "question", "confident": true,
                    "source": "progress-blocked", "prompt_text": "Which scope?"})
                .into(),
            });
            crate::state::tests_support::apply_replay_event(&state, &events.try_recv().unwrap());
        }
        let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (writes, input) = std::sync::mpsc::channel();
        crate::test_support::insert_session_with_writer(
            &state,
            TEST_UUID_B,
            Box::new(InterruptProbeWriter {
                bytes: bytes.clone(),
                writes,
            }),
            crate::test_support::TtyMode::Raw,
        );
        std::thread::scope(|scope| {
            let send = scope.spawn(|| handle_messaging(
                &state,
                &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"STOP the old task\nAnswer with ACK-2113","urgency":urgency}),
                Some("mcp-sender"),
            ));
            // This is the fake agent's input side. It remains working until it has
            // observed Esc; no payload may arrive in that state.
            assert_eq!(
                input
                    .recv_timeout(std::time::Duration::from_secs(3))
                    .expect("fake agent must receive Esc"),
                b"\x1b"
            );
            assert!(
                input
                    .recv_timeout(std::time::Duration::from_millis(150))
                    .is_err(),
                "payload must wait for confirmed idle"
            );
            assert_eq!(
                *bytes.lock().unwrap(),
                b"\x1b",
                "{agent_type}: Esc must be the only busy input"
            );
            // Fake agent publishes the same confirmed-idle state used by the
            // production hook/ready-screen paths, only after observing Esc.
            state
                .session_maps
                .silence_states
                .get(TEST_UUID_B)
                .unwrap()
                .lock()
                .confirm_idle();
            state
                .session_maps
                .shell_states
                .get(TEST_UUID_B)
                .unwrap()
                .store(crate::pty::SHELL_IDLE, std::sync::atomic::Ordering::Release);
            let sent = send.join().unwrap();
            assert_eq!(sent["interrupt_delivered"], true, "{agent_type}: {sent}");
            assert_eq!(sent["delivery_path"], "interrupt_payload_and_inbox");
        });
        let typed = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert!(typed.starts_with('\x1b'), "{typed:?}");
        assert!(
            typed.contains("STOP the old task\nAnswer with ACK-2113"),
            "{typed:?}"
        );
        assert!(typed.ends_with('\r'), "{typed:?}");
        assert_eq!(
            state.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
            "STOP the old task\nAnswer with ACK-2113"
        );
        while let Ok(event) = events.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
        assert_eq!(
            state
                .session_state_with_shell(TEST_UUID_B)
                .unwrap()
                .question_text,
            (declared && !from_parent).then(|| "Which scope?".to_owned()),
            "from the parent: {from_parent}"
        );
    }
}

/// Catches urgent mail pressing Esc into an unconfident native question.
#[cfg(unix)]
#[test]
fn interrupt_mail_leaves_an_unconfident_native_question_untouched() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_BUSY);
    {
        let mut session = state
            .session_maps
            .session_states
            .get_mut(TEST_UUID_B)
            .unwrap();
        session.agent_type = Some("claude".into());
        session.awaiting_input = true;
        session.question_text = Some("Continue?".into());
        session.question_confident = false;
    }
    let bytes = crate::test_support::insert_recording_session(&state, TEST_UUID_B);
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"change course","urgency":"urgent"}),
        Some("mcp-sender"),
    );
    assert_eq!(
        serde_json::json!([
            sent["interrupt_delivered"],
            sent["interrupt_fallback_reason"],
            *bytes.lock().unwrap()
        ]),
        serde_json::json!([false, "recipient_not_ready", []])
    );
}

/// Catches Esc dismissing an approval, clearing a draft, or reaching an unknown CLI.
#[cfg(unix)]
#[test]
fn interrupt_mail_preserves_dialogs_drafts_and_unsupported_agents() {
    for (agent, dialog, draft, reason) in [
        ("claude", true, false, "dialog_open"),
        ("codex", false, true, "composer_has_user_text"),
        ("grok", false, false, "unknown_agent_type"),
    ] {
        let state = test_state();
        register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
        register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
        crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_BUSY);
        {
            let mut session = state
                .session_maps
                .session_states
                .get_mut(TEST_UUID_B)
                .unwrap();
            session.agent_type = Some(agent.into());
            session.question_confident = dialog;
            session.awaiting_input = dialog;
        }
        if draft {
            let mut buffer = crate::input_line_buffer::InputLineBuffer::new();
            buffer.feed("unfinished draft");
            state
                .session_maps
                .input_buffers
                .insert(TEST_UUID_B.into(), parking_lot::Mutex::new(buffer));
        }
        let bytes = crate::test_support::insert_recording_session(&state, TEST_UUID_B);
        let sent = handle_messaging(
            &state,
            &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"never type this payload","urgency":"interrupt"}),
            Some("mcp-sender"),
        );
        assert_eq!(sent["interrupt_delivered"], false, "{sent}");
        assert_eq!(sent["interrupt_fallback_reason"], reason, "{sent}");
        assert!(
            bytes.lock().unwrap().is_empty(),
            "{agent}: unsafe composer must stay untouched"
        );
        assert_eq!(
            state.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
            "never type this payload"
        );
    }
}

/// Catches an urgent send that waits for idle past the bridge's 10 s IPC reply
/// budget, so the caller sees "response timed out" instead of the delivery path (#2906-1916).
#[cfg(unix)]
#[test]
fn urgent_send_to_a_busy_recipient_replies_inside_the_ipc_budget() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_BUSY);
    let _bytes = crate::test_support::insert_recording_session(&state, TEST_UUID_B);
    let started = std::time::Instant::now();
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"change course","urgency":"urgent"}),
        Some("mcp-sender"),
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(8),
        "urgent send held the reply for {elapsed:?}; the bridge gives up at 10 s: {sent}"
    );
    assert_eq!(sent["delivery_path"], "inbox_only", "{sent}");
    assert_eq!(sent["urgent_fallback_reason"], "idle_timeout", "{sent}");
}

/// Catches a timed-out interrupt typing into a busy tool or stranding its inbox delivery lease.
#[cfg(unix)]
#[test]
fn interrupt_mail_timeout_stays_inbox_only_without_a_queued_fallback() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_BUSY);
    let bytes = crate::test_support::insert_recording_session(&state, TEST_UUID_B);
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"do not type while busy","urgency":"interrupt"}),
        Some("mcp-sender"),
    );
    assert_eq!(sent["interrupt_delivered"], false, "{sent}");
    assert_eq!(sent["interrupt_fallback_reason"], "idle_timeout", "{sent}");
    assert_eq!(sent["delivery_path"], "inbox_only", "{sent}");
    let typed = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
    assert!(typed.starts_with('\x1b'), "{typed:?}");
    assert_eq!(typed, "\x1b", "no busy Enter or queued fallback");
    assert!(crate::pty::list_queued_commands(&state, TEST_UUID_B).is_empty());
    let lease = state.begin_agent_wait(TEST_UUID_B);
    let fresh = state.waiter_fresh_message_count(TEST_UUID_B, 0);
    let received = state.finish_agent_wait(TEST_UUID_B, lease, 0, fresh > 0);
    assert_eq!(
        received.messages.len(),
        1,
        "fallback must release the payload"
    );
    assert_eq!(received.messages[0].content, "do not type while busy");
}

/// Catches an approval opened during cancellation being answered by the mail body.
#[cfg(unix)]
#[test]
fn interrupt_mail_aborts_when_a_dialog_opens_after_escape() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_BUSY);
    let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (writes, input) = std::sync::mpsc::channel();
    crate::test_support::insert_session_with_writer(
        &state,
        TEST_UUID_B,
        Box::new(InterruptProbeWriter {
            bytes: bytes.clone(),
            writes,
        }),
        crate::test_support::TtyMode::Raw,
    );
    std::thread::scope(|scope| {
        let send = scope.spawn(|| handle_messaging(&state, &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"never answer approval","urgency":"interrupt"}), Some("mcp-sender")));
        assert_eq!(
            input
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap(),
            b"\x1b"
        );
        state
            .session_maps
            .session_states
            .get_mut(TEST_UUID_B)
            .unwrap()
            .question_confident = true;
        let sent = send.join().unwrap();
        assert_eq!(sent["interrupt_fallback_reason"], "dialog_open", "{sent}");
    });
    assert_eq!(
        *bytes.lock().unwrap(),
        b"\x1b",
        "no text or second Esc may answer the new dialog"
    );
}

/// Catches the same interrupt payload being returned to a concurrent waiter and typed as a new turn.
#[cfg(unix)]
#[test]
fn interrupt_mail_does_not_deliver_payload_to_waiter_and_composer() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "sender", "mcp-sender");
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    crate::test_support::agent_session(&state, TEST_UUID_B, crate::pty::SHELL_BUSY);
    let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (writes, input) = std::sync::mpsc::channel();
    crate::test_support::insert_session_with_writer(
        &state,
        TEST_UUID_B,
        Box::new(InterruptProbeWriter {
            bytes: bytes.clone(),
            writes,
        }),
        crate::test_support::TtyMode::Raw,
    );
    std::thread::scope(|scope| {
        let send = scope.spawn(|| handle_messaging(
            &state,
            &serde_json::json!({"action":"send","to":TEST_UUID_B,"message":"change course exactly once","urgency":"interrupt"}),
            Some("mcp-sender"),
        ));
        assert_eq!(
            input
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap(),
            b"\x1b"
        );
        // The recipient's next MCP tool can enter wait while cancellation is
        // settling. Drive the same registration/read/finish boundary as agent wait.
        let lease = state.begin_agent_wait(TEST_UUID_B);
        let fresh = state.waiter_fresh_message_count(TEST_UUID_B, 0);
        let received = state.finish_agent_wait(TEST_UUID_B, lease, 0, fresh > 0);
        state
            .session_maps
            .silence_states
            .get(TEST_UUID_B)
            .unwrap()
            .lock()
            .confirm_idle();
        state
            .session_maps
            .shell_states
            .get(TEST_UUID_B)
            .unwrap()
            .store(crate::pty::SHELL_IDLE, std::sync::atomic::Ordering::Release);
        let sent = send.join().unwrap();
        assert!(sent.get("error").is_none(), "{sent}");
        let typed = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert!(
            received.messages.is_empty() || !typed.contains("change course exactly once"),
            "interrupt payload delivered twice: waiter returned {} message(s), composer={typed:?}; receipt={sent}",
            received.messages.len(),
        );
    });
}

/// Catches: routine reconnect recovery is promoted to an actionable warning.
#[test]
fn stale_peer_recovery_logs_at_info() {
    #[derive(Clone)]
    struct Sink(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    for initialize in [true, false] {
        let state = test_state();
        register_peer(&state, TEST_UUID_A, "lead", "mcp-old");
        let output = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = Sink(Arc::clone(&output));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            if initialize {
                assert!(apply_initialize_identity(
                    &state,
                    "mcp-new",
                    Some(TEST_UUID_A)
                ));
            } else {
                let reply = handle_messaging(
                    &state,
                    &serde_json::json!({
                        "action": "register", "tuic_session": TEST_UUID_A, "name": "lead"
                    }),
                    Some("mcp-new"),
                );
                assert_eq!(reply["ok"], true, "{reply}");
            }
        });
        let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        let recovery = log
            .lines()
            .find(|line| line.contains("Reclaimed stale MCP peer binding"))
            .expect("recovery must remain observable");
        assert!(recovery.contains("INFO"), "{recovery}");
        assert!(!recovery.contains("WARN"), "{recovery}");
    }
}

const COORDINATOR_OTHER_PEER: &str = "550e8400-e29b-41d4-a716-446655440a03";

// Catches: a same-cwd caller cannot discover or mail a coordinator registered without path.
#[cfg(unix)]
#[tokio::test]
async fn coordinator_registration_infers_bound_pty_path_for_unrelated_callers() {
    use serde_json::{Value, json};

    async fn initialize(state: &Arc<AppState>, terminal: Option<&str>) -> String {
        let mut headers = HeaderMap::new();
        if let Some(terminal) = terminal {
            headers.insert(TUIC_SESSION_HEADER, terminal.parse().unwrap());
        }
        let response = mcp_post(
            State(Arc::clone(state)),
            CallerAuthority::from("127.0.0.1:1".parse::<SocketAddr>().unwrap()),
            headers,
            Json(
                json!({"jsonrpc":"2.0", "id":1, "method":"initialize", "params":{
                    "protocolVersion":"2025-06-18",
                    "clientInfo":{"name":"tuic-bridge", "version":"test"}
                }}),
            ),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        response.headers()["mcp-session-id"]
            .to_str()
            .unwrap()
            .into()
    }

    async fn agent(state: &Arc<AppState>, session: &str, args: Value) -> Value {
        let result = handle_mcp_tool_call(
            state,
            "127.0.0.1:1".parse().unwrap(),
            "agent",
            &args,
            Some(session),
        )
        .await;
        assert!(result.get("error").is_none(), "{result}");
        result
    }

    let state = test_state();
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let cwd = root.path().to_str().unwrap();
    insert_managed_test_session(&state, TEST_UUID_A, cwd);
    let coordinator = initialize(&state, Some(TEST_UUID_A)).await;
    agent(
        &state,
        &coordinator,
        json!({"action":"register", "orchestrator":true}),
    )
    .await;
    let worker = initialize(&state, None).await;
    agent(
        &state,
        &worker,
        json!({"action":"register", "tuic_session":TEST_UUID_B, "path":cwd}),
    )
    .await;
    let peers = agent(
        &state,
        &worker,
        json!({"action":"list_peers", "path":cwd, "to":TEST_UUID_A, "connection_id":"local"}),
    )
    .await;
    assert_eq!(peers["peers"][0]["path"], cwd, "{peers}");
    agent(
        &state,
        &worker,
        json!({"action":"send", "to":"orchestrator", "message":"same-cwd result"}),
    )
    .await;
    let inbox = agent(&state, &coordinator, json!({"action":"inbox"})).await;
    assert_eq!(
        inbox["messages"][0]["content"], "same-cwd result",
        "{inbox}"
    );

    // Explicit metadata overrides the inferred cwd and survives a pathless repeat registration.
    let explicit = root
        .path()
        .join("explicit-project")
        .to_string_lossy()
        .into_owned();
    agent(
        &state,
        &coordinator,
        json!({"action":"register", "path":explicit}),
    )
    .await;
    agent(&state, &coordinator, json!({"action":"register"})).await;
    let peers = agent(
        &state,
        &worker,
        json!({"action":"list_peers", "to":TEST_UUID_A, "connection_id":"local"}),
    )
    .await;
    assert_eq!(peers["peers"][0]["path"], explicit, "{peers}");

    // A replacement role starts with no project metadata, not the retired role's path.
    agent(
        &state,
        &coordinator,
        json!({"action":"register", "orchestrator":false}),
    )
    .await;
    insert_managed_test_session(&state, COORDINATOR_OTHER_PEER, cwd);
    let replacement = initialize(&state, Some(COORDINATOR_OTHER_PEER)).await;
    agent(
        &state,
        &replacement,
        json!({"action":"register", "orchestrator":true}),
    )
    .await;
    agent(
        &state,
        &worker,
        json!({"action":"send", "to":"orchestrator", "message":"replacement result"}),
    )
    .await;
    let inbox = agent(&state, &replacement, json!({"action":"inbox"})).await;
    assert_eq!(
        inbox["messages"][0]["content"], "replacement result",
        "{inbox}"
    );
}

/// Catches: a role address falls through to a display name instead of the role mailbox.
#[test]
fn coordinator_address_delivers_to_registered_role_without_discovery() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    state.peer_agents.get_mut(TEST_UUID_A).unwrap().project = Some("/repo/a".into());
    register_peer(&state, COORDINATOR_OTHER_PEER, "orchestrator", "mcp-decoy");
    let registered = handle_messaging(
        &state,
        &serde_json::json!({"action":"register", "tuic_session":TEST_UUID_B,
            "name":"mailory", "orchestrator":true, "path":"/repo/a"}),
        Some("mcp-coordinator"),
    );
    assert_eq!(registered["orchestrator"], true, "{registered}");
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":"orchestrator", "message":"Review complete"}),
        Some("mcp-worker"),
    );
    assert!(sent.get("error").is_none(), "{sent}");
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-coordinator"),
    );
    assert_eq!(
        inbox["messages"][0]["content"], "Review complete",
        "{inbox}"
    );
    assert!(!state.agent_inbox.contains_key(COORDINATOR_OTHER_PEER));
}

/// Catches: a child's `to=parent` reply resolving to a peer named "parent"
/// or needing the parent's address, instead of reaching its spawning parent.
#[test]
fn parent_address_delivers_to_spawning_parent_without_discovery() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    register_peer(&state, TEST_UUID_B, "lead", "mcp-lead");
    register_peer(&state, COORDINATOR_OTHER_PEER, "parent", "mcp-decoy");
    state
        .session_maps
        .session_parent
        .insert(TEST_UUID_A.into(), TEST_UUID_B.into());
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":"parent", "message":"RESULT done"}),
        Some("mcp-worker"),
    );
    assert!(sent.get("error").is_none(), "{sent}");
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-lead"),
    );
    assert_eq!(inbox["messages"][0]["content"], "RESULT done", "{inbox}");
    assert!(!state.agent_inbox.contains_key(COORDINATOR_OTHER_PEER));
}

/// Catches: a caller with no spawning parent silently mailing some peer.
#[test]
fn parent_address_refuses_callers_without_a_parent() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    register_peer(&state, TEST_UUID_B, "parent", "mcp-decoy");
    let result = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":"parent", "message":"result"}),
        Some("mcp-worker"),
    );
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("no spawning parent"),
        "{result}"
    );
    assert!(!state.agent_inbox.contains_key(TEST_UUID_B));
}

/// Catches: an absent role falls through to an ordinary peer name.
#[test]
fn coordinator_address_refuses_missing_roles() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    state.peer_agents.get_mut(TEST_UUID_A).unwrap().project = Some("/repo/a".into());
    register_peer(&state, TEST_UUID_B, "orchestrator", "mcp-decoy");
    let result = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":"orchestrator", "message":"result"}),
        Some("mcp-worker"),
    );
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("No registered orchestrator"),
        "{result}"
    );
    assert!(!state.agent_inbox.contains_key(TEST_UUID_B));
}

/// Catches: multiple roles silently route to an arbitrary peer.
#[test]
fn coordinator_address_refuses_ambiguous_roles() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    state.peer_agents.get_mut(TEST_UUID_A).unwrap().project = Some("/repo/a".into());
    let send = || {
        handle_messaging(
            &state,
            &serde_json::json!({"action":"send", "to":"orchestrator", "message":"result"}),
            Some("mcp-worker"),
        )
    };
    for (id, mcp) in [
        (TEST_UUID_B, "mcp-first"),
        (COORDINATOR_OTHER_PEER, "mcp-second"),
    ] {
        handle_messaging(
            &state,
            &serde_json::json!({"action":"register", "tuic_session":id,
            "name":"coordinator", "orchestrator":true, "path":"/repo/a"}),
            Some(mcp),
        );
    }
    let result = send();
    let error = result["error"].as_str().unwrap();
    assert!(error.contains("ambiguous"), "{result}");
    assert!(
        error.contains(TEST_UUID_B) && error.contains(COORDINATOR_OTHER_PEER),
        "{result}"
    );
    assert!(!state.agent_inbox.contains_key(TEST_UUID_B));
    assert!(!state.agent_inbox.contains_key(COORDINATOR_OTHER_PEER));
}

/// Catches: unrelated coordinators steal replies from a nested managed child.
#[test]
fn coordinator_address_prefers_registered_parent_chain_over_other_roles() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    for (id, mcp) in [
        (TEST_UUID_B, "mcp-parent"),
        (COORDINATOR_OTHER_PEER, "mcp-other"),
    ] {
        handle_messaging(
            &state,
            &serde_json::json!({"action":"register", "tuic_session":id,
            "name":"coordinator", "orchestrator":true}),
            Some(mcp),
        );
    }
    state
        .session_maps
        .session_parent
        .insert(TEST_UUID_A.into(), "intermediate-child".into());
    state
        .session_maps
        .session_parent
        .insert("intermediate-child".into(), TEST_UUID_B.into());
    let result = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":"orchestrator", "message":"nested result"}),
        Some("mcp-worker"),
    );
    assert!(result.get("error").is_none(), "{result}");
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-parent"),
    );
    assert_eq!(inbox["messages"][0]["content"], "nested result", "{inbox}");
    assert!(!state.agent_inbox.contains_key(COORDINATOR_OTHER_PEER));
}

/// Catches: project-local role lookup is made ambiguous by another repository.
#[test]
fn coordinator_address_scopes_fallback_to_the_callers_project() {
    let state = test_state();
    for (id, mcp, path, role) in [
        (TEST_UUID_A, "mcp-worker", "/repo/a", false),
        (TEST_UUID_B, "mcp-local", "/repo/a", true),
        (COORDINATOR_OTHER_PEER, "mcp-other", "/repo/b", true),
    ] {
        handle_messaging(
            &state,
            &serde_json::json!({"action":"register", "tuic_session":id,
            "path":path, "orchestrator":role}),
            Some(mcp),
        );
    }
    let result = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":"orchestrator", "message":"local result"}),
        Some("mcp-worker"),
    );
    assert!(result.get("error").is_none(), "{result}");
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-local"),
    );
    assert_eq!(inbox["messages"][0]["content"], "local result", "{inbox}");
}

/// Catches: collapsed discovery omits the role address or still needs peer-list calls.
#[tokio::test]
async fn coordinator_address_replay_uses_one_discovery_and_one_send() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    state.peer_agents.get_mut(TEST_UUID_A).unwrap().project = Some("/repo/a".into());
    handle_messaging(
        &state,
        &serde_json::json!({"action":"register", "tuic_session":TEST_UUID_B,
        "name":"mailory", "orchestrator":true, "path":"/repo/a"}),
        Some("mcp-coordinator"),
    );
    let discovery = handle_search_tools(&state, &serde_json::json!({"query":"select:agent"}));
    let schema = &discovery["top_schema"];
    assert_eq!(schema["name"], "agent", "{discovery}");
    let description = schema["description"].as_str().unwrap();
    assert!(
        description
            .lines()
            .next()
            .unwrap()
            .contains("send to=orchestrator message=<text>"),
        "{description}"
    );
    let arguments = serde_json::json!({"action":"send", "to":"orchestrator", "message":"Screenshot task result"});
    jsonschema::validator_for(&schema["inputSchema"])
        .unwrap()
        .validate(&arguments)
        .unwrap();
    let result = handle_call_tool(
        &state,
        loopback_addr().into(),
        &serde_json::json!({"tool_name":"agent", "arguments":arguments}),
        Some("mcp-worker"),
        None,
    )
    .await;
    assert!(result.get("error").is_none(), "{result}");
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action":"inbox"}),
        Some("mcp-coordinator"),
    );
    assert_eq!(
        inbox["messages"][0]["content"], "Screenshot task result",
        "{inbox}"
    );
}

include!("mcp_transport_reports_tests.rs");
include!("mcp_transport_stage_tests.rs");

/// Parent mail to an idle managed child, as `agent send` sees it (story 3015).
#[cfg(unix)]
fn send_to_idle_child(state: &Arc<AppState>) -> serde_json::Value {
    register_peer(state, TEST_UUID_A, "parent", "mcp-parent");
    register_peer(state, TEST_UUID_B, "child", "mcp-child");
    let _output = install_completed_agent_submission_probe(state, TEST_UUID_B, "claude");
    state
        .session_maps
        .session_parent
        .insert(TEST_UUID_B.into(), TEST_UUID_A.into());
    let sent = handle_messaging(
        state,
        &serde_json::json!({"action": "send", "to": TEST_UUID_B, "message": "next task"}),
        Some("mcp-parent"),
    );
    assert_eq!(sent["delivery_path"], "wake_notification_and_inbox");
    assert_eq!(sent["turn_check"], "pending");
    sent
}

#[cfg(unix)]
fn delivery_failures(state: &AppState) -> Vec<serde_json::Value> {
    state
        .agent_inbox
        .get(TEST_UUID_A)
        .map(|inbox| {
            inbox
                .iter()
                .filter_map(|m| serde_json::from_str::<serde_json::Value>(&m.content).ok())
                .filter(|payload| payload["type"] == "delivery_failed")
                .collect()
        })
        .unwrap_or_default()
}

/// RED for story 3015. Catches: `delivered: true` for a typed wake that started
/// no turn, with nothing that ever tells the parent (TUIC's own submission
/// shows the child as working).
#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn mail_to_an_idle_child_that_starts_no_turn_tells_the_parent_within_20s() {
    let state = test_state();
    let sent = send_to_idle_child(&state);

    tokio::time::sleep(std::time::Duration::from_secs(21)).await;

    let failures = delivery_failures(&state);
    assert_eq!(
        failures.len(),
        1,
        "one delivery_failed notice: {failures:?}"
    );
    assert_eq!(failures[0]["reason"], "no_turn_started");
    assert_eq!(failures[0]["message_id"], sent["message_id"]);
    assert_eq!(failures[0]["pending"], 1);
    // The child never took the task: no stop report and no recovery step
    // (story 3016) may follow for the obligation this mail opened.
    let obligation = state.child_obligations.get(TEST_UUID_B).unwrap();
    assert_eq!(obligation.opened_by, sent["message_id"].as_str().unwrap());
    assert_eq!(obligation.status, crate::agent_health::Owed::Settled);
}

/// Catches: a child that read the mail before the deadline reported as a
/// failed delivery.
#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn mail_that_the_child_read_is_not_a_failed_delivery() {
    let state = test_state();
    send_to_idle_child(&state);
    let inbox = handle_messaging(
        &state,
        &serde_json::json!({"action": "inbox"}),
        Some("mcp-child"),
    );
    assert_eq!(inbox["messages"].as_array().map(Vec::len), Some(1));

    tokio::time::sleep(std::time::Duration::from_secs(21)).await;

    assert_eq!(delivery_failures(&state), Vec::<serde_json::Value>::new());
}

// Catches calling inbox-only mail delivered, losing message-id dedup, and routing by a display alias.
#[test]
fn contextual_progress_reply_mail_reports_acceptance_and_deduplicates() {
    use crate::progress::ProgressReplyDelivery;
    let state = test_state();
    register_peer(&state, TEST_UUID_B, "recipient", "mcp-recipient");
    let send = |id| {
        crate::mcp_http::progress_reply_mail(
            &state,
            Some(TEST_UUID_B),
            None,
            "User reply to Progress #42: Yes",
            id,
        )
    };
    assert_eq!(
        send("contextual-one").unwrap(),
        ProgressReplyDelivery::Queued
    );
    assert_eq!(
        send("contextual-one").unwrap(),
        ProgressReplyDelivery::Queued
    );
    assert_eq!(state.agent_inbox.get(TEST_UUID_B).unwrap().len(), 1);
    assert!(
        crate::mcp_http::progress_reply_mail(&state, Some("recipient"), None, "wrong", "alias")
            .is_err()
    );
    assert!(
        crate::mcp_http::progress_reply_mail(
            &state,
            Some(TEST_UUID_B),
            Some("closed-pty"),
            "closed",
            "closed"
        )
        .is_err()
    );
    assert_eq!(state.agent_inbox.get(TEST_UUID_B).unwrap().len(), 1);

    let mut channel = external_claude_channel_probe(&state);
    assert_eq!(
        send("contextual-two").unwrap(),
        ProgressReplyDelivery::Delivered
    );
    assert!(channel.try_recv().is_ok());
    assert_eq!(state.agent_inbox.get(TEST_UUID_B).unwrap().len(), 2);
}

// Catches: a report's old PTY preventing a reply to the same author after resume.
#[tokio::test]
async fn contextual_progress_reply_reaches_author_after_terminal_rebinding() {
    let state = test_state();
    let session_id =
        create_test_session(&state).expect("live PTY prerequisite for identity rebind regression");
    state.bind_live_pty(TEST_UUID_B, &session_id);
    register_peer(
        &state,
        TEST_UUID_B,
        "resumed-recipient",
        "mcp-rebound-recipient",
    );
    let result = crate::mcp_http::progress_reply_mail(
        &state,
        Some(TEST_UUID_B),
        Some("old-terminal"),
        "Reply to the same author",
        "rebound-progress-reply",
    );
    let received = state
        .agent_inbox
        .get(TEST_UUID_B)
        .and_then(|inbox| inbox.back().map(|message| message.content.clone()));
    kill_test_session(&state, &session_id);
    assert!(
        result.is_ok(),
        "a recorded PTY is presentation, not author identity: {result:?}"
    );
    assert_eq!(received.as_deref(), Some("Reply to the same author"));
}

/// Catches: exact path comparison refuses a tab in a linked worktree of the
/// coordinator's own repository.
#[cfg(unix)]
#[test]
fn coordinator_address_reaches_the_project_role_from_a_linked_worktree() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().join("config"));
    let repo = root.path().join("repo");
    let worktree = root.path().join("repo__wt").join("feature");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&worktree).unwrap();
    crate::config::replace_repositories_for_test(serde_json::json!({"repos": {
        repo.to_str().unwrap(): {"workspaces": {
            "main": {"worktreePath": repo, "isMain": true},
            "feature": {"worktreePath": worktree, "kind": "worktree"}
        }}
    }}))
    .unwrap();
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    insert_managed_test_session(&state, TEST_UUID_A, worktree.to_str().unwrap());
    handle_messaging(
        &state,
        &serde_json::json!({"action":"register", "tuic_session":TEST_UUID_B,
            "orchestrator":true, "path":repo}),
        Some("mcp-coordinator"),
    );
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":"orchestrator", "message":"worktree result"}),
        Some("mcp-worker"),
    );
    assert!(sent.get("error").is_none(), "{sent}");
    assert_eq!(
        state.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
        "worktree result"
    );
}

fn save_coordinator_tab(agent_type: serde_json::Value, suspended: bool) {
    crate::config::replace_repositories_for_test(serde_json::json!({"repos": {"/repo/a": {
        "workspaces": {"main": {"savedTerminals": [{
            "tuicSession": TEST_UUID_B, "agentType": agent_type, "suspended": suspended,
            "orchestrator": {"name": "coordinator", "project": "/repo/a"}
        }]}}
    }}}))
    .unwrap();
}

fn send_from_project_a(state: &Arc<AppState>) -> serde_json::Value {
    register_peer(state, TEST_UUID_A, "worker", "mcp-worker");
    state.peer_agents.get_mut(TEST_UUID_A).unwrap().project = Some("/repo/a".into());
    handle_messaging(
        state,
        &serde_json::json!({"action":"send", "to":"orchestrator", "message":"result"}),
        Some("mcp-worker"),
    )
}

/// Catches: closing a restored suspended coordinator tab leaves its role in
/// memory, so later role mail is accepted into a mailbox without a reader.
#[tokio::test]
async fn closing_a_restored_suspended_coordinator_tab_retires_its_role() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    save_coordinator_tab(serde_json::json!("claude"), true);
    let state = test_state();
    crate::mcp_http::suspended_routes::dispatch(
        Arc::clone(&state),
        serde_json::json!({"action":"forget", "tuicSession":TEST_UUID_B}),
    )
    .await
    .unwrap();
    let sent = send_from_project_a(&state);
    assert!(
        sent["error"]
            .as_str()
            .is_some_and(|error| error.contains("No registered orchestrator")),
        "{sent}"
    );
}

/// Catches: startup restores the role of a plain shell tab that the frontend
/// never reopens, so role mail is accepted into a mailbox without a reader.
#[test]
fn a_saved_shell_tab_that_is_not_reopened_restores_no_role() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    save_coordinator_tab(serde_json::Value::Null, false);
    let state = test_state();
    let sent = send_from_project_a(&state);
    assert!(
        sent["error"]
            .as_str()
            .is_some_and(|error| error.contains("No registered orchestrator")),
        "{sent}"
    );
}

/// Catches: a pathless sender selects another project's role or sees false ambiguity.
#[test]
fn coordinator_address_uses_terminal_project_or_refuses() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    insert_managed_test_session(&state, TEST_UUID_A, "/repo/a");
    for (id, mcp, path) in [
        (TEST_UUID_B, "mcp-local", "/repo/a"),
        (COORDINATOR_OTHER_PEER, "mcp-other", "/repo/b"),
    ] {
        let registered = handle_messaging(
            &state,
            &serde_json::json!({
                "action":"register", "tuic_session":id, "path":path, "orchestrator":true
            }),
            Some(mcp),
        );
        assert_eq!(registered["orchestrator"], true, "{registered}");
    }
    let send = || {
        handle_messaging(
            &state,
            &serde_json::json!({
                "action":"send", "to":"orchestrator", "message":"local result"
            }),
            Some("mcp-worker"),
        )
    };
    let sent = send();
    assert!(sent.get("error").is_none(), "{sent}");
    assert_eq!(
        state.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
        "local result"
    );
    assert!(state.agent_inbox.get(COORDINATOR_OTHER_PEER).is_none());

    state
        .session_maps
        .sessions
        .get(TEST_UUID_A)
        .unwrap()
        .lock()
        .initial_cwd = Some("/repo/c".into());
    assert_eq!(
        send()["error"],
        "No registered orchestrator for this caller's project; coordinators in other projects cannot receive this mail"
    );
    state
        .session_maps
        .sessions
        .get(TEST_UUID_A)
        .unwrap()
        .lock()
        .initial_cwd = None;
    assert_eq!(
        send()["error"],
        "Cannot resolve sender project for orchestrator: no registered path or terminal directory"
    );
    state.orchestrator_peers.remove(TEST_UUID_B);
    assert_eq!(
        send()["error"],
        "Cannot resolve sender project for orchestrator: no registered path or terminal directory"
    );
}

/// Catches: the tab identity survives a restart but its coordinator role is lost.
#[test]
fn coordinator_role_survives_saved_tab_restart() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().to_path_buf());
    let state = test_state();
    let registered = handle_messaging(
        &state,
        &serde_json::json!({
            "action":"register", "tuic_session":TEST_UUID_B, "name":"coordinator",
            "path":"/repo/a", "orchestrator":true
        }),
        Some("mcp-coordinator"),
    );
    assert_eq!(registered["orchestrator"], true);
    let snapshot = serde_json::json!({"path":"/repo/a", "workspaces":{"main":{
        "savedTerminals":[
            {"tuicSession":TEST_UUID_B, "name":"coordinator", "cwd":"/repo/a", "agentType":"ego"},
            {"tuicSession":COORDINATOR_OTHER_PEER, "name":"ordinary", "cwd":"/repo/a"}
        ]
    }}});
    crate::config::save_and_announce_repositories(
        &state,
        serde_json::json!({
            "mutationVersion":1, "repos":[{"id":"/repo/a", "before":null, "after":snapshot}]
        }),
    )
    .unwrap();
    drop(state);
    let restarted = test_state();
    assert!(restarted.orchestrator_peers.contains(TEST_UUID_B));
    assert!(
        !restarted
            .orchestrator_peers
            .contains(COORDINATOR_OTHER_PEER)
    );
    register_peer(&restarted, TEST_UUID_A, "worker", "mcp-worker");
    restarted.peer_agents.get_mut(TEST_UUID_A).unwrap().project = Some("/repo/a".into());
    let sent = handle_messaging(
        &restarted,
        &serde_json::json!({
            "action":"send", "to":"orchestrator", "message":"after restart"
        }),
        Some("mcp-worker"),
    );
    assert!(sent.get("error").is_none(), "{sent}");
    assert_eq!(
        restarted.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
        "after restart"
    );
    // A role-only registration must persist even when unchanged snapshots skip IPC.
    let removed = handle_messaging(
        &restarted,
        &serde_json::json!({
            "action":"register", "tuic_session":TEST_UUID_B, "orchestrator":false
        }),
        Some("mcp-coordinator"),
    );
    assert_eq!(removed["orchestrator"], false, "{removed}");
    drop(restarted);
    let revoked = test_state();
    assert!(!revoked.orchestrator_peers.contains(TEST_UUID_B));
    let declared = handle_messaging(
        &revoked,
        &serde_json::json!({
            "action":"register", "tuic_session":TEST_UUID_B, "name":"coordinator",
            "path":"/repo/a", "orchestrator":true
        }),
        Some("mcp-coordinator"),
    );
    assert_eq!(declared["orchestrator"], true, "{declared}");
    drop(revoked);
    let restarted = test_state();
    assert!(restarted.orchestrator_peers.contains(TEST_UUID_B));
    // The frontend snapshot omits backend-owned metadata. It must not cause a CAS conflict.
    let closed = serde_json::json!({"path":"/repo/a", "workspaces":{"main":{"savedTerminals":[]}}});
    crate::config::save_and_announce_repositories(
        &restarted,
        serde_json::json!({
            "mutationVersion":1, "repos":[{"id":"/repo/a", "before":snapshot, "after":closed}]
        }),
    )
    .unwrap();
    drop(restarted);
    let after_close = test_state();
    assert!(!after_close.orchestrator_peers.contains(TEST_UUID_B));
}

/// Catches: replacing a coordinator leaves its old saved tab role active after restart.
#[test]
fn replacing_a_coordinator_clears_the_superseded_saved_role() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    save_coordinator_tab(serde_json::json!("claude"), true);
    let state = test_state();
    let registered = handle_messaging(
        &state,
        &serde_json::json!({"action":"register", "tuic_session":TEST_UUID_A,
            "path":"/repo/a", "orchestrator":true, "replaces":TEST_UUID_B}),
        Some("mcp-replacement"),
    );
    assert_eq!(registered["orchestrator"], true, "{registered}");
    drop(state);
    let restarted = test_state();
    let sent = send_from_project_a(&restarted);
    assert!(
        sent["error"]
            .as_str()
            .is_some_and(|error| error.contains("No registered orchestrator")),
        "{sent}"
    );
}

/// Catches: OSC 7 changes route a worker to the coordinator of its temporary cwd.
#[test]
fn coordinator_address_uses_the_terminal_initial_project_after_cd() {
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    insert_managed_test_session(&state, TEST_UUID_A, "/repo/b");
    state
        .session_maps
        .sessions
        .get(TEST_UUID_A)
        .unwrap()
        .lock()
        .initial_cwd = Some("/repo/a".into());
    for (id, mcp, path) in [
        (TEST_UUID_B, "mcp-local", "/repo/a"),
        (COORDINATOR_OTHER_PEER, "mcp-other", "/repo/b"),
    ] {
        let registered = handle_messaging(
            &state,
            &serde_json::json!({"action":"register", "tuic_session":id, "path":path, "orchestrator":true}),
            Some(mcp),
        );
        assert_eq!(registered["orchestrator"], true, "{registered}");
    }
    let sent = handle_messaging(
        &state,
        &serde_json::json!({"action":"send", "to":"orchestrator", "message":"initial project result"}),
        Some("mcp-worker"),
    );
    assert!(sent.get("error").is_none(), "{sent}");
    assert_eq!(
        state
            .agent_inbox
            .get(TEST_UUID_B)
            .map(|mail| mail[0].content.clone()),
        Some("initial project result".into())
    );
    assert!(state.agent_inbox.get(COORDINATOR_OTHER_PEER).is_none());
}

/// Catches: restarting drops managed ancestry and routes cross-project children by cwd.
#[test]
fn a_saved_cross_project_child_keeps_its_coordinator_after_restart() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let state = test_state();
    let registered = handle_messaging(
        &state,
        &serde_json::json!({"action":"register", "tuic_session":TEST_UUID_B,
            "path":"/repo/a", "orchestrator":true}),
        Some("mcp-coordinator"),
    );
    assert_eq!(registered["orchestrator"], true, "{registered}");
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    insert_managed_test_session(&state, TEST_UUID_A, "/repo/b");
    state
        .session_maps
        .session_parent
        .insert(TEST_UUID_A.into(), TEST_UUID_B.into());
    let snapshot = serde_json::json!({"workspaces":{"main":{"savedTerminals":[
        {"tuicSession":TEST_UUID_B, "agentType":"ego"},
        {"tuicSession":TEST_UUID_A, "agentType":"ego"}
    ]}}});
    crate::config::save_and_announce_repositories(
        &state,
        serde_json::json!({
            "mutationVersion":1, "repos":[{"id":"/repo/b", "before":null, "after":snapshot}]
        }),
    )
    .unwrap();
    drop(state);
    let restarted = test_state();
    register_peer(&restarted, TEST_UUID_A, "worker", "mcp-worker");
    restarted.peer_agents.get_mut(TEST_UUID_A).unwrap().project = Some("/repo/b".into());
    let sent = handle_messaging(
        &restarted,
        &serde_json::json!({"action":"send", "to":"orchestrator", "message":"cross-project result"}),
        Some("mcp-worker"),
    );
    assert!(sent.get("error").is_none(), "{sent}");
    assert_eq!(
        restarted.agent_inbox.get(TEST_UUID_B).unwrap()[0].content,
        "cross-project result"
    );
}

/// Catches: project normalization delivers nested-repository mail to its outer owner.
#[test]
fn coordinator_address_keeps_nested_repository_subdirectories_separate() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().join("config"));
    let outer = root.path().join("outer");
    let inner = outer.join("inner");
    let worker = inner.join("src");
    let coordinator = inner.join("tools");
    std::fs::create_dir_all(&worker).unwrap();
    std::fs::create_dir_all(&coordinator).unwrap();
    crate::config::replace_repositories_for_test(serde_json::json!({"repos":{
        outer.to_str().unwrap():{"workspaces":{"main":{"worktreePath":outer,"isMain":true}}},
        inner.to_str().unwrap():{"workspaces":{"main":{"worktreePath":inner,"isMain":true}}}
    }}))
    .unwrap();
    let state = test_state();
    register_peer(&state, TEST_UUID_A, "worker", "mcp-worker");
    insert_managed_test_session(&state, TEST_UUID_A, worker.to_str().unwrap());
    let registered = handle_messaging(
        &state,
        &serde_json::json!({"action":"register", "tuic_session":TEST_UUID_B,
            "path":outer, "orchestrator":true}),
        Some("mcp-outer"),
    );
    assert_eq!(registered["orchestrator"], true, "{registered}");
    let send = || {
        handle_messaging(
            &state,
            &serde_json::json!({"action":"send", "to":"orchestrator", "message":"nested result"}),
            Some("mcp-worker"),
        )
    };
    assert!(send().get("error").is_some());
    assert!(state.agent_inbox.get(TEST_UUID_B).is_none());
    let registered = handle_messaging(
        &state,
        &serde_json::json!({"action":"register", "tuic_session":COORDINATOR_OTHER_PEER,
            "path":coordinator, "orchestrator":true}),
        Some("mcp-inner"),
    );
    assert_eq!(registered["orchestrator"], true, "{registered}");
    let sent = send();
    assert!(sent.get("error").is_none(), "{sent}");
    assert_eq!(
        state.agent_inbox.get(COORDINATOR_OTHER_PEER).unwrap()[0].content,
        "nested result"
    );
    assert!(state.agent_inbox.get(TEST_UUID_B).is_none());
}
