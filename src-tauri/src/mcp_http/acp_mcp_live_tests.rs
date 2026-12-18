//! Live checks of the `tuicommander` MCP host against a real ego binary.

use serde_json::json;
#[cfg(unix)]
use tuic_ipc::paths::CanonicalPath as _;

use super::super::tests::test_state;
use super::install;

const PEER: &str = "550e8400-e29b-41d4-a716-446655440a01";

/// A real ego that advertises `session.mcp.acp` (0.4.25 and later) calls a
/// TUIC tool through this host over `mcp/message`, and the answer is the
/// tool's own (#3255-b9ed).
///
/// It runs a model turn, so it uses the developer's ego configuration
/// (`HOME`) and costs one short prompt: `TUIC_EGO_BIN=<ego> cargo nextest
/// run --run-ignored only -E 'test(ego_calls_a_tuic_tool_over_mcp_message)'`.
#[cfg(unix)]
#[tokio::test]
#[ignore = "needs a real ego binary with a configured model: set TUIC_EGO_BIN"]
async fn ego_calls_a_tuic_tool_over_mcp_message() {
    use crate::acp::{
        AcpClientEvent, AcpConnectRequest, AcpPendingInteraction, AcpSessionAuthority,
        EgoAcpConfig, schema as acp,
    };

    let ego = std::env::var("TUIC_EGO_BIN").expect("TUIC_EGO_BIN names a real ego binary");
    let root = tempfile::TempDir::new_in(tuic_test_support::test_temp_root()).expect("root");
    let workspace = root.path().canonical_path().expect("workspace");
    let state = test_state();
    install(&state);
    let connection = state
        .acp
        .connect_with_peer(
            &EgoAcpConfig {
                executable: ego.into(),
                profile: String::new(),
                master_prompt: String::new(),
                ai_chat: false,
            },
            AcpConnectRequest {
                root: workspace.clone(),
                env: None,
            },
            PEER.to_owned(),
        )
        .await
        .expect("connect to ego");
    assert!(
        connection.capabilities.as_ref().is_some_and(|c| c.mcp_acp),
        "this ego does not advertise session.mcp.acp"
    );
    let session = state
        .acp
        .new_session(
            connection.connection_id,
            AcpSessionAuthority {
                cwd: workspace,
                additional_directories: Vec::new(),
                mcp_servers: Vec::new(),
            },
        )
        .await
        .expect("ego admits tuicommander over mcp/message");
    let mut stream = state.acp.subscribe(connection.connection_id, 0).unwrap();
    state
        .acp
        .prompt(
            connection.connection_id,
            session.session_id,
            vec![acp::ContentBlock::Text(acp::TextContent::new(
                "Call the tuicommander MCP tool `repo` with action `help` exactly once, then reply with exactly: done",
            ))],
        )
        .await
        .expect("prompt");

    // Answer the workspace trust question as the recorder does, and read
    // until the turn ends.
    let untrusted: acp::ElicitationAction =
        serde_json::from_value(json!({"action":"accept","content":{"answer":"untrusted"}}))
            .expect("an accept action");
    let mut completed_calls = Vec::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(240);
    loop {
        for pending in state
            .acp
            .pending_interactions(connection.connection_id)
            .await
            .unwrap()
        {
            if let AcpPendingInteraction::Elicitation { request_id, .. } = pending {
                let _ = state
                    .acp
                    .respond_elicitation(connection.connection_id, request_id, untrusted.clone())
                    .await;
            }
        }
        let next = tokio::time::timeout(std::time::Duration::from_millis(200), stream.recv()).await;
        let Ok(Some(Ok(event))) = next else {
            assert!(tokio::time::Instant::now() < deadline, "the turn ended");
            continue;
        };
        match event.event {
            AcpClientEvent::SessionUpdate { update } => {
                if let acp::SessionUpdate::ToolCallUpdate(call) = &*update
                    && call.status.value() == Some(&acp::ToolCallStatus::Completed)
                {
                    completed_calls.push(call.tool_call_id.0.to_string());
                }
            }
            AcpClientEvent::TurnSettled { .. } => break,
            _ => {}
        }
    }
    assert!(
        !completed_calls.is_empty(),
        "ego completed a tuicommander tool call over mcp/message"
    );
    state
        .acp
        .disconnect(connection.connection_id)
        .await
        .expect("disconnect");
}
