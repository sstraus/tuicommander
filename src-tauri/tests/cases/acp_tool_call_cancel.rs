//! ACP v2 `tool_call/cancel`: one tool call stops and the turn goes on.

use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{AcpClientErrorCode, AcpClientEvent};

use crate::acp_support;

use acp_support::{Fixture, authority, text, until_settled};

const TOOL_CALL: &str = "01a19689-1bf0-7072-9288-09a374ab2a64";

// Catches: the cancel sent as `session/cancel` (the whole turn stops), sent
// with other field names, sent for a session this connection does not hold,
// or an agent refusal reported without its code.
#[tokio::test]
async fn a_tool_call_cancel_reaches_the_agent_and_leaves_the_turn_running() {
    let fixture = Fixture::with("tool-call-cancel");
    let connection = fixture.connect().await;
    let session_id = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new")
        .session_id;
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .unwrap();
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session_id.clone(),
            vec![text("run")],
        )
        .await
        .expect("prompt");

    // Refused before the wire: the scenario accepts no frame for this session.
    let foreign = fixture
        .manager
        .cancel_tool_call(
            connection.connection_id,
            acp::SessionId::new("01932d5e-0000-7000-8000-0000000000ff"),
            TOOL_CALL.to_owned(),
        )
        .await
        .expect_err("a session this connection does not hold");
    assert_eq!(foreign.code, AcpClientErrorCode::NotFound, "{foreign:?}");

    fixture
        .manager
        .cancel_tool_call(
            connection.connection_id,
            session_id.clone(),
            TOOL_CALL.to_owned(),
        )
        .await
        .expect("the agent accepted the cancel");

    let refused = fixture
        .manager
        .cancel_tool_call(
            connection.connection_id,
            session_id.clone(),
            "not-a-call".to_owned(),
        )
        .await
        .expect_err("an unknown tool call");
    // The wire shape a host reads: the agent's own code, never its message.
    assert_eq!(
        serde_json::to_value(&refused).unwrap()["agentCode"],
        -32602,
        "{refused:?}"
    );

    let settled = until_settled(&mut stream).await;
    assert!(
        matches!(
            &settled.last().unwrap().event,
            AcpClientEvent::TurnSettled { stop_reason, .. }
                if *stop_reason == acp::StopReason::EndTurn
        ),
        "the turn ends normally, not cancelled: {settled:?}"
    );
}
