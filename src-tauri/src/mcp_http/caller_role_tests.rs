// --- the agent tool per caller role (story 2805) ---

const ROLE_PARENT: &str = "550e8400-e29b-41d4-a716-446655442805";
const ROLE_PARENT_MCP: &str = "mcp-role-parent";
const ROLE_CHILD: &str = "550e8400-e29b-41d4-a716-446655442806";
const ROLE_CHILD_MCP: &str = "mcp-role-child";

/// A registered parent and a child linked to it by identity alone.
fn role_state() -> Arc<AppState> {
    let state = test_state();
    register_peer(&state, ROLE_PARENT, "parent", ROLE_PARENT_MCP);
    register_peer(&state, ROLE_CHILD, "child", ROLE_CHILD_MCP);
    state
        .session_maps
        .session_parent
        .insert(ROLE_CHILD.into(), ROLE_PARENT.into());
    state
}

fn agent_definition(state: &Arc<AppState>, mcp: &str) -> serde_json::Value {
    merged_tool_definitions_for_mode(state, Some(mcp), false)
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "agent")
        .cloned()
        .expect("agent listed")
}

fn agent_actions(definition: &serde_json::Value) -> Vec<String> {
    definition["inputSchema"]["properties"]["action"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|action| action.as_str().unwrap().to_owned())
        .collect()
}

// Catches: a spawned child is still narrowed to mail only after the
// `children` capability was removed, so it cannot delegate.
#[tokio::test]
async fn spawned_child_may_spawn_but_not_orchestrate() {
    let state = role_state();
    let spawned = mcp_transport::handle_mcp_tool_call(
        &state,
        cap_addr(),
        "agent",
        &grandchild_spawn(),
        Some(ROLE_CHILD_MCP),
    )
    .await;
    let launched = mcp_transport::handle_mcp_tool_call(
        &state,
        cap_addr(),
        "agent",
        &serde_json::json!({"action": "launch", "launch_id": "l"}),
        Some(ROLE_CHILD_MCP),
    )
    .await;
    let created = kill_capability_sessions(&state, ROLE_CHILD, &[&spawned]);

    assert_eq!(created.len(), 1, "the child must spawn: {spawned}");
    assert_eq!(launched["code"], "role_denied", "{launched}");
    assert_eq!(launched["role"], "agent", "{launched}");
}

// Catches: the catalogue is chosen from the wrong identity — a child loses
// spawn, or a registered orchestrator loses launch.
#[test]
fn agent_catalogue_follows_the_caller_role() {
    let state = role_state();
    assert_eq!(
        agent_actions(&agent_definition(&state, ROLE_CHILD_MCP)),
        [
            "spawn",
            "quotas",
            "quota_refresh",
            "list_run_configs",
            "register",
            "list_peers",
            "send",
            "inbox",
            "wait",
            "task_get",
            "task_cancel",
            "question",
            "help"
        ]
    );
    state.orchestrator_peers.insert(ROLE_PARENT.into());
    let full = agent_actions(&agent_definition(&state, ROLE_PARENT_MCP));
    assert!(full.iter().any(|a| a == "spawn") && full.iter().any(|a| a == "launch"));
}

// Catches: a field added to an action the child keeps is missing from the
// ownership table, so every child silently loses it.
#[test]
fn every_agent_field_has_an_owning_action() {
    let definition = crate::mcp_http::mcp_transport_catalogue::native_validation_tool_definitions()
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "agent")
        .cloned()
        .unwrap();
    let owned: Vec<&str> = crate::mcp_http::caller_role::AGENT_ACTION_FIELDS
        .iter()
        .flat_map(|(_, fields)| fields.iter().copied())
        .collect();
    for field in definition["inputSchema"]["properties"]
        .as_object()
        .unwrap()
        .keys()
    {
        assert!(
            field == "action" || owned.contains(&field.as_str()),
            "agent field {field} has no owning action in AGENT_ACTION_FIELDS"
        );
    }
}

// Catches: a child's instructions omit the line that names what an agent
// lacks, or a registered orchestrator still gets it.
#[test]
fn agent_instructions_name_what_it_lacks() {
    let state = role_state();
    let child = build_mcp_instructions_for_session(&state, None, false, Some(ROLE_CHILD_MCP));
    assert!(
        child.contains(crate::mcp_http::caller_role::AGENT_MISSING_LINE),
        "{child}"
    );
    state.orchestrator_peers.insert(ROLE_PARENT.into());
    let boss = build_mcp_instructions_for_session(&state, None, false, Some(ROLE_PARENT_MCP));
    assert!(!boss.contains(crate::mcp_http::caller_role::AGENT_MISSING_LINE));
}

// Catches: the orchestrator-only actions reach a registered agent, or an agent
// that registers itself orchestrator=false/true is read from its arguments
// instead of the identity TUIC holds.
#[tokio::test]
async fn agent_keeps_spawn_but_launch_and_subscribe_belong_to_the_orchestrator() {
    use crate::mcp_http::caller_role::{CallerRole, resolve};
    let state = role_state();
    assert_eq!(resolve(&state, Some(ROLE_PARENT_MCP)), CallerRole::Agent);
    for (action, extra) in [
        ("launch", serde_json::json!({"launch_id": "x"})),
        ("subscribe", serde_json::json!({"subscription_id": "x"})),
        (
            "ack",
            serde_json::json!({"subscription_id": "x", "cursor": 0}),
        ),
        ("unsubscribe", serde_json::json!({"subscription_id": "x"})),
    ] {
        let mut args = extra;
        args["action"] = serde_json::json!(action);
        let refused = mcp_transport::handle_mcp_tool_call(
            &state,
            cap_addr(),
            "agent",
            &args,
            Some(ROLE_PARENT_MCP),
        )
        .await;
        assert_eq!(refused["code"], "role_denied", "{action}: {refused}");
        assert_eq!(refused["role"], "agent", "{action}: {refused}");
        assert!(refused["error"].as_str().unwrap().contains("Role agent"));
    }
    state.orchestrator_peers.insert(ROLE_PARENT.into());
    assert_eq!(
        resolve(&state, Some(ROLE_PARENT_MCP)),
        CallerRole::Orchestrator
    );
    let allowed = mcp_transport::handle_mcp_tool_call(
        &state,
        cap_addr(),
        "agent",
        &serde_json::json!({"action": "task_get"}),
        Some(ROLE_PARENT_MCP),
    )
    .await;
    assert_ne!(allowed["code"], "role_denied", "{allowed}");
    // A spawned child that registers itself orchestrator stays an agent.
    state.orchestrator_peers.insert(ROLE_CHILD.into());
    assert_eq!(resolve(&state, Some(ROLE_CHILD_MCP)), CallerRole::Agent);
}

// Catches promotion by subscription name, leakage across recipients, and
// fallthrough to a general reader if caller ownership or role changes.
#[cfg(unix)]
#[tokio::test]
async fn managed_workflow_mail_uses_verified_caller_and_persisted_filter() {
    use serde_json::json;
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = project.path().canonical_path().unwrap();
    let path = path.to_str().unwrap();
    let state = role_state();
    insert_managed_test_session(&state, ROLE_CHILD, path);
    crate::repo_watcher::start_watching(path, &state).unwrap();
    let call = |args, sid, addr| {
        let state = state.clone();
        async move { mcp_transport::handle_mcp_tool_call(&state, addr, "agent", &args, sid).await }
    };
    let sub = json!({"action":"subscribe","subscription_id":"workflow","filter":"workflow"});
    let inbox = json!({"action":"inbox","subscription_id":"workflow"});
    let child = Some(ROLE_CHILD_MCP);
    let local = loopback_addr();
    let external = "192.0.2.1:1234".parse().unwrap();
    assert_eq!(
        call(sub.clone(), child, external).await["code"],
        "role_denied"
    );
    assert_eq!(
        call(sub.clone(), Some(ROLE_PARENT_MCP), local).await["code"],
        "role_denied"
    );
    assert!(call(sub.clone(), None, local).await.get("error").is_some());

    // A general subscription with this same ID predates the role restriction.
    let generic = |args| crate::mail_subscriptions::action(&state, ROLE_CHILD, &args);
    assert_eq!(
        generic(json!({"action":"subscribe","subscription_id":"workflow","filter":"all"}))["filter"],
        "all"
    );
    let mut broad = sub.clone();
    broad["filter"] = json!("all");
    assert_eq!(call(broad, child, local).await["code"], "role_denied");
    for request in [
        sub.clone(),
        inbox.clone(),
        json!({"action":"ack","subscription_id":"workflow","cursor":0}),
        json!({"action":"unsubscribe","subscription_id":"workflow"}),
    ] {
        assert!(call(request, child, local).await.get("error").is_some());
    }
    assert_eq!(
        generic(json!({"action":"unsubscribe","subscription_id":"workflow"}))["removed"],
        true
    );

    assert_eq!(call(sub.clone(), child, local).await["filter"], "workflow");
    let stub = crate::state::AgentMessage {
        id: "tuic-workflow-lookalike:1".into(),
        from_tuic_session: "tuic".into(),
        from_name: "tuic".into(),
        content: "ordinary mail on the same session".into(),
        timestamp: 1,
        delivered_via_channel: false,
        report: None,
    };
    state
        .mail_subscriptions
        .append(&state.data_dir, ROLE_CHILD, &stub);
    for (run, recipient) in [("other", ROLE_PARENT), ("mine", ROLE_CHILD)] {
        state
            .mail_subscriptions
            .accept_workflow_event(&state.data_dir, run, 1, recipient, run)
            .unwrap();
    }
    assert_eq!(
        call(inbox.clone(), child, external).await["code"],
        "role_denied"
    );
    // A generic adapter cannot read, acknowledge, or delete a managed reader.
    for request in [
        inbox.clone(),
        json!({"action":"ack","subscription_id":"workflow","cursor":2}),
        json!({"action":"unsubscribe","subscription_id":"workflow"}),
    ] {
        assert!(generic(request).get("error").is_some());
    }
    let batch = call(inbox.clone(), child, local).await;
    assert_eq!(batch["count"], 1, "{batch}");
    assert_eq!(batch["messages"][0]["id"], "tuic-workflow-mine:1");
    assert_eq!(
        call(
            json!({"action":"ack","subscription_id":"workflow","cursor":batch["cursor"]}),
            child,
            local
        )
        .await["acknowledged"],
        true
    );
    assert_eq!(call(inbox.clone(), child, local).await["count"], 0);
    let slice = crate::mcp_http::action_slices::action_slice(
        &agent_definition(&state, ROLE_CHILD_MCP),
        "subscribe",
    )
    .unwrap();
    assert_eq!(
        slice["inputSchema"]["properties"]["filter"]["enum"],
        json!(["workflow"])
    );

    state.session_maps.session_parent.remove(ROLE_CHILD);
    state.orchestrator_peers.insert(ROLE_CHILD.into());
    assert!(
        call(inbox, child, local).await.get("error").is_some(),
        "role fallback reopened the restricted reader"
    );
}

// Catches: the catalogue drops the question field, or outer role dispatch still
// refuses a Bot question even though its inner handler is implemented.
#[tokio::test]
async fn ordinary_bot_question_is_advertised_and_dispatched_without_role_escalation() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().to_owned());
    let state = test_state();
    let bot = crate::bots::create_at(&crate::db::path(crate::db::TUIC_DB), serde_json::from_value(serde_json::json!({
        "name":"Question Bot", "botType":"orchestrator", "harness":"ego",
        "runConfig":{"name":"fixture", "command":"ego", "args":["acp"]},
        "repositoryScope":"all_registered_read_write", "notesFolder":"/notes", "triggersPaused":false,
        "contractVersion":"1", "currentSessionBinding":"question-session"
    })).unwrap(), 1).unwrap();
    register_peer(&state, &bot.id, "Question Bot", ROLE_CHILD_MCP);
    assert_eq!(
        crate::mcp_http::caller_role::resolve(&state, Some(ROLE_CHILD_MCP)),
        crate::mcp_http::caller_role::CallerRole::Agent
    );
    let definition = agent_definition(&state, ROLE_CHILD_MCP);
    assert!(
        agent_actions(&definition)
            .iter()
            .any(|action| action == "question")
    );
    assert!(definition["inputSchema"]["properties"]["question"].is_object());
    let reply = mcp_transport::handle_mcp_tool_call(
        &state,
        cap_addr(),
        "agent",
        &serde_json::json!({"action":"question", "question":"Which branch?"}),
        Some(ROLE_CHILD_MCP),
    )
    .await;
    assert_eq!(reply["ticket"]["botId"], bot.id, "{reply}");
    assert_eq!(reply["ticket"]["sessionId"], "question-session");
    assert_eq!(reply["ticket"]["question"], "Which branch?");
    assert!(reply["ticket"]["answer"].is_null());
    assert_eq!(state.acp.chat_snapshots().len(), 0);
    register_peer(&state, ROLE_PARENT, "Not a Bot", ROLE_PARENT_MCP);
    let refused = mcp_transport::handle_mcp_tool_call(
        &state,
        cap_addr(),
        "agent",
        &serde_json::json!({"action":"question", "question":"Do not create a ticket"}),
        Some(ROLE_PARENT_MCP),
    )
    .await;
    assert!(refused.get("ticket").is_none(), "{refused}");
    assert!(refused.get("error").is_some(), "{refused}");
}
