use super::*;
use crate::acp::{
    AcpConnectionId, AcpConnectionSnapshot, AcpConnectionState, AcpHostRequestId,
    AcpPendingInteraction,
};

// Catches: native permission identity is lost, the wrong bot is attributed, or
// the permission option or wire identity changes.
#[test]
fn recorded_acp_attention_keeps_native_identity_and_bot_attribution() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let fixture = include_str!("../tests/fixtures/acp/permission-turn.jsonl");
    let frame: serde_json::Value = fixture
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|frame| frame["method"] == "session/request_permission")
        .unwrap();
    let request: crate::acp::schema::RequestPermissionRequest =
        serde_json::from_value(frame["params"].clone()).unwrap();
    let session_id = request.session_id.clone();
    let request_id: AcpHostRequestId = serde_json::from_value(frame["id"].clone()).unwrap();
    let definition = serde_json::from_value(serde_json::json!({
        "name":"Build Bot", "botType":"orchestrator", "harness":"ego",
        "runConfig":{"name":"bot", "command":"ego", "args":["acp"], "model":"model-a"},
        "repositoryScope":"all_registered_read_write", "notesFolder":"/notes",
        "triggersPaused":false, "contractVersion":"1", "currentSessionBinding":session_id
    }))
    .unwrap();
    let bot = crate::bots::create_at(&root.path().join("tuic.sqlite3"), definition, 1).unwrap();
    let connection = AcpConnectionSnapshot {
        contract_version: None,
        connection_id: AcpConnectionId::new(),
        generation: 1,
        state: AcpConnectionState::Ready,
        agent_info: None,
        capabilities: None,
        attachments: Vec::new(),
        earliest_sequence: 1,
        latest_sequence: 0,
        settlement: None,
    };
    let interaction = AcpPendingInteraction::Permission {
        request_id,
        session_id: session_id.clone(),
        request: Box::new(request),
    };
    let items = acp_items(
        &connection,
        vec![interaction.clone()],
        std::slice::from_ref(&bot),
    );
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.kind, AttentionKind::AcpPermission);
    assert!(item.title.starts_with("Build Bot › exec needs permission:"));
    assert_eq!(item.bot.as_ref().unwrap().id, bot.id);
    assert_eq!(
        item.options[0],
        OptionLabel {
            id: "allow-once".into(),
            label: "Allow once".into()
        }
    );
    assert_eq!(
        item.target,
        Some(AttentionTarget::Acp {
            connection_id: connection.connection_id,
            session_id: "e0feb003-0dcd-563f-922e-7c935d624ebd".into(),
            request_id
        })
    );
    let wire = serde_json::to_value(item).unwrap();
    assert_eq!(
        wire["target"]["requestId"],
        "0642bf88-de24-48c5-9542-672eed0552a0"
    );
    assert!(wire["target"].get("request_id").is_none());
    assert!(
        acp_items(&connection, vec![interaction], &[])[0]
            .bot
            .is_none()
    );
}
