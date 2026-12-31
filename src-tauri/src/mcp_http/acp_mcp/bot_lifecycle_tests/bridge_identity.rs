//! Story and workflow access through the stdio bridge of a live bot.
use super::*;
use crate::mcp_http::{guards::CallerAuthority, mcp_transport};

async fn call(bot: &Fixture, session: &str, body: Value) -> (String, Value) {
    let mut headers = HeaderMap::new();
    headers.insert(mcp_transport::MCP_SESSION_HEADER, session.parse().unwrap());
    headers.insert(mcp_transport::TUIC_SESSION_HEADER, bot.id.parse().unwrap());
    let response = mcp_transport::mcp_post(
        State(bot.state.clone()),
        CallerAuthority::LOCAL,
        headers,
        axum::Json(body),
    )
    .await
    .into_response();
    let session = response
        .headers()
        .get(mcp_transport::MCP_SESSION_HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or(session)
        .to_owned();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (session, serde_json::from_slice(&bytes).unwrap())
}

async fn tool(bot: &Fixture, session: &str, name: &str, arguments: Value) -> Value {
    let response = call(
        bot,
        session,
        json!({
            "jsonrpc":"2.0", "id":2, "method":"tools/call",
            "params":{"name":name, "arguments":arguments}
        }),
    )
    .await
    .1;
    serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

// Catches: the stdio bridge has peer routing but cannot use the bot's story/workflow
// scope, or a stale bridge keeps that scope after its bot process ends.
#[tokio::test]
async fn bot_stdio_bridge_uses_only_its_live_bot_story_and_workflow_scope() {
    Box::pin(bounded(async {
        let bot = Fixture::started().await;
        crate::workflows::WorkflowRuntime::own_for_test(&bot.state);
        let root = bot.root.join("project");
        std::fs::create_dir(&root).unwrap();
        let root = root.to_string_lossy().into_owned();
        crate::config::replace_repositories_for_test(json!({"repos":{
            &root:{"displayName":"Bridge project"}
        }}))
        .unwrap();
        let plan = crate::stories::StoryStore::open()
            .unwrap()
            .create_plan(crate::stories::NewPlan {
                project: root.clone(),
                title: "Bridge plan".into(),
                source: "plan.md".into(),
            })
            .unwrap();
        let (session, _) = call(
            &bot,
            "bot-stdio-bridge",
            json!({
                "jsonrpc":"2.0", "id":1, "method":"initialize",
                "params":{"protocolVersion":"2025-11-25",
                    "clientInfo":{"name":"grok-shell-probe","version":"1.0.121"},
                    "capabilities":{}}
            }),
        )
        .await;
        let recorded: Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/acp/bot-stdio-bridge-scope.json"
        ))
        .unwrap();
        let mut agy = recorded["agy"]["story"]["Arguments"].clone();
        agy["path"] = root.clone().into();
        let mut grok = recorded["grok"]["story"]["tool_input"].clone();
        grok["arguments"]["path"] = root.clone().into();
        // Replay the program-recorded arguments in an MCP envelope. No raw bridge
        // headers were captured; this test supplies the bridge's documented header.
        for (name, arguments) in [("story", agy), ("call_tool", grok)] {
            let selected = tool(&bot, &session, name, arguments).await;
            assert_eq!(selected["Ok"]["value"][0]["id"], plan.id, "{selected}");
            assert_eq!(selected["Ok"]["value"][0]["title"], "Bridge plan");
        }
        let pathless = tool(&bot, &session, "story", json!({"action":"list_plans"})).await;
        assert_eq!(
            pathless,
            json!({
                "error":"Bot story calls require an explicit path. Choose a registered repository.",
                "repositories":[{"name":"Bridge project","path":root}]
            })
        );
        let foreign = tool(
            &bot,
            &session,
            "story",
            json!({
                "action":"list_plans", "path":bot.root
            }),
        )
        .await;
        assert_eq!(
            foreign,
            json!({
                "error":"Bot story path must select a registered repository.",
                "repositories":[{"name":"Bridge project","path":root}]
            })
        );
        let mut workflow = recorded["agy"]["workflow"]["Arguments"].clone();
        workflow["path"] = root.clone().into();
        let workflows = tool(&bot, &session, "workflow", workflow).await;
        assert_eq!(workflows, json!({"type":"delivery_runs","value":[]}));
        let denied = tool(
            &bot,
            &session,
            "workflow",
            json!({"action":"neutral", "path":root,
                "input":{"action":"start_delivery","story":"test","key":"bridge"}}),
        )
        .await;
        assert_eq!(
            denied,
            json!({"error":crate::workflows::neutral_api::refusal::DELIVERY_LIMIT_DENIED})
        );

        // A native channel keeps its own generation authority even when this
        // same peer also has a live bridge connection.
        let snapshot = bot.state.acp.peer_snapshot(&bot.id).unwrap();
        bot.state.mcp.acp_origins.insert(
            session.clone(),
            crate::acp::AcpMcpOrigin {
                peer_id: Some(bot.id.clone()),
                connection_id: snapshot.connection_id,
                generation: snapshot.generation + 1,
                bot_fork: false,
            },
        );
        assert_eq!(
            tool(
                &bot,
                &session,
                "story",
                json!({"action":"list_plans","path":root})
            )
            .await,
            json!({"error":"story requires a bound live managed session"})
        );
        assert_eq!(
            tool(
                &bot,
                &session,
                "workflow",
                json!({"action":"neutral","path":root,
                "input":{"action":"delivery_runs","story":"test"}})
            )
            .await,
            json!({"error":"neutral workflow requires a bound live managed session with a project"})
        );
        bot.state.mcp.acp_origins.remove(&session);
        bot.end_process().await;
        let dead = tool(
            &bot,
            &session,
            "story",
            json!({"action":"list_plans","path":root}),
        )
        .await;
        assert_eq!(
            dead,
            json!({"error":"story requires a bound live managed session"})
        );
        let dead = tool(
            &bot,
            &session,
            "workflow",
            json!({
                "action":"neutral", "path":root,
                "input":{"action":"delivery_runs","story":"test"}
            }),
        )
        .await;
        assert_eq!(
            dead,
            json!({"error":"neutral workflow requires a bound live managed session with a project"})
        );
    }))
    .await;
    Box::pin(bounded(async {
        let bot = Fixture::started().await;
        let (session, _) = call(
            &bot,
            "deleted-bridge",
            json!({
                "jsonrpc":"2.0","id":1,"method":"initialize",
                "params":{"protocolVersion":"2025-11-25","capabilities":{},
                    "clientInfo":{"name":"bridge","version":"1"}}
            }),
        )
        .await;
        // Deleting the durable bot revokes the bridge even before its process stops.
        bots::delete_at(&bot.path, &bot.id, 100).unwrap();
        assert_eq!(
            tool(&bot, &session, "story", json!({"action":"list_plans"})).await,
            json!({"error":"story requires a bound live managed session"})
        );
        assert_eq!(
            tool(
                &bot,
                &session,
                "workflow",
                json!({"action":"neutral",
                "input":{"action":"delivery_runs","story":"test"}})
            )
            .await,
            json!({"error":"neutral workflow requires a bound live managed session with a project"})
        );
        bot.end_process().await;
    }))
    .await;
}
