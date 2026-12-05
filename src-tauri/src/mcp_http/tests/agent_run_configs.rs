use super::{
    build_remote_router, build_router, get_localhost, mcp_initialize, mcp_post_with_session,
    network_get, test_state,
};
use crate::config::{self, run_config_test_fixture};
use axum::{Router, http::StatusCode, response::Response};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn json_response(response: Response) -> Value {
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn mcp_request(router: &Router, session: &str, method: &str, params: Value) -> Value {
    let request = json!({"jsonrpc":"2.0", "id":2, "method":method, "params":params});
    let response = router
        .clone()
        .oneshot(mcp_post_with_session("/mcp", &request, session))
        .await
        .unwrap();
    let json = json_response(response).await;
    assert_eq!(json["id"], 2);
    assert!(json.get("error").is_none(), "{json}");
    json["result"].clone()
}

async fn mcp_call(router: &Router, session: &str, name: &str, arguments: Value) -> Value {
    let result = mcp_request(
        router,
        session,
        "tools/call",
        json!({"name":name, "arguments":arguments}),
    )
    .await;
    assert_eq!(result["isError"], false, "{result}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

// Catches: exposing saved profile notes outside the protected router's auth layer.
#[tokio::test]
async fn protected_run_config_routes_refuse_unauthenticated_remote_callers() {
    const PATH: &str = "/agent/run-configs";
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = config::set_config_dir_override(root.path().to_path_buf());
    for (name, router, token) in [
        {
            let state = test_state();
            let token = state.session_token.read().clone();
            ("desktop", build_router(state, true, true), token)
        },
        {
            let state = test_state();
            let token = state.session_token.read().clone();
            ("headless", build_remote_router(state), token)
        },
    ] {
        let denied = router
            .clone()
            .oneshot(network_get(PATH, None))
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED, "{name}");

        // Rule out a false pass from auth rejecting an unregistered route.
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("token", &token);
        let allowed = router
            .oneshot(network_get(&format!("{PATH}?{}", query.finish()), None))
            .await
            .unwrap();
        assert_eq!(allowed.status(), StatusCode::OK, "{name}");
    }
}

// Catches: dropped discovery, transport drift, sidebar filtering, retired types in
// the listing, full launch-field disclosure, or a read triggering a config migration.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_config_listing_transports_return_only_saved_profile_summaries() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = config::set_config_dir_override(root.path().to_path_buf());
    let mut agents = run_config_test_fixture::agents();
    let retired = agents.agents["claude"].clone();
    agents.agents.insert("retired-agent".into(), retired);
    let saved = serde_json::to_vec(&agents).unwrap();
    let path = root.path().join(config::AGENTS_CONFIG_FILE);
    let state = test_state();
    {
        let mut app_config = state.config.write();
        app_config.collapse_tools = false;
        app_config.disabled_agents = vec!["claude".into()];
    }
    let router = build_router(state.clone(), false, true);
    let session = mcp_initialize(&state).await;
    // Initialization reads launch settings and may migrate them. Seed the
    // saved profiles afterward to test the listing's own side effects.
    let stamp = root.path().join("codex-bypass-migrated");
    if stamp.exists() {
        std::fs::remove_file(&stamp).unwrap();
    }
    std::fs::write(&path, &saved).unwrap();
    let expected = run_config_test_fixture::expected_summaries();

    let tools = mcp_request(&router, &session, "tools/list", json!({})).await;
    let agent = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "agent")
        .unwrap();
    assert!(
        agent["description"]
            .as_str()
            .unwrap()
            .contains("Read list_run_configs before selecting agent_type")
    );
    assert_eq!(
        mcp_call(
            &router,
            &session,
            "agent",
            json!({"action":"list_run_configs"})
        )
        .await,
        expected,
        "unified MCP"
    );

    let schema = mcp_call(
        &router,
        &session,
        "get_tool_schema",
        json!({"tool_name":"agent_list_run_configs"}),
    )
    .await;
    assert_eq!(schema["name"], "agent_list_run_configs");
    assert_eq!(schema["inputSchema"]["properties"], json!({}));
    assert_eq!(
        mcp_call(
            &router,
            &session,
            "call_tool",
            json!({"tool_name":"agent_list_run_configs", "arguments":{}}),
        )
        .await,
        expected,
        "sliced MCP"
    );

    let response = router
        .oneshot(get_localhost("/agent/run-configs"))
        .await
        .unwrap();
    assert_eq!(json_response(response).await, expected, "HTTP");

    #[cfg(feature = "settings-ipc-test")]
    {
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![config::list_agent_run_configs])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let webview = tauri::WebviewWindowBuilder::new(&app, "run-configs", Default::default())
            .build()
            .unwrap();
        assert_eq!(
            super::invoke_generated(&webview, "list_agent_run_configs", json!({})).unwrap(),
            expected,
            "Tauri IPC"
        );
    }

    assert_eq!(std::fs::read(path).unwrap(), saved);
    assert!(!stamp.exists(), "listing must not run the launch migration");
}
