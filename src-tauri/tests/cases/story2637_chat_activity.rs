//! Story 2637: what an AI Chat is doing, derived once in Rust from ACP.
//!
//! Every host renders the same `activity` for a chat: the desktop panel, a
//! browser and a phone. These tests prove that the meaning comes from the
//! connection's own facts — the turn, the open seats, the tool calls and ego's
//! negotiated child frames — and that every way a wait can end takes it off
//! the snapshot and the stream together, so a host that reconnects from
//! either cannot bring an answered question back.

use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{
    AcpChatActivity, AcpChatActivityState, AcpClientEvent, AcpConnectionId, AcpEventEnvelope,
    AcpHumanWaitKind,
};

use crate::acp_support;

use acp_support::{Fixture, authority, text, until};

fn selected(option: &str) -> acp::RequestPermissionOutcome {
    acp::RequestPermissionOutcome::Selected(acp::SelectedPermissionOutcome::new(
        acp::PermissionOptionId::new(option),
    ))
}

/// The activity a stream event carries for one session, if it carries one.
fn activity_of<'a>(event: &'a AcpEventEnvelope, session: &str) -> Option<&'a AcpChatActivity> {
    match &event.event {
        AcpClientEvent::ActivityChanged { activity }
            if event.session_id.as_ref().map(|id| id.0.as_ref()) == Some(session) =>
        {
            Some(activity)
        }
        _ => None,
    }
}

fn snapshot_activity(
    fixture: &Fixture,
    connection: AcpConnectionId,
    session: &str,
) -> AcpChatActivity {
    fixture
        .manager
        .snapshot(connection)
        .unwrap()
        .attachments
        .into_iter()
        .find(|attachment| attachment.session_id.0.as_ref() == session)
        .unwrap_or_else(|| panic!("no attachment for {session}"))
        .activity
}

/// Everything the journal holds, as a host that reconnects from 0 reads it.
fn replayed(fixture: &Fixture, connection: AcpConnectionId) -> Vec<AcpEventEnvelope> {
    fixture
        .manager
        .page(connection, 0, None, None)
        .expect("page")
        .events
}

/// The last activity the stream says a session has.
fn last_streamed(events: &[AcpEventEnvelope], session: &str) -> AcpChatActivity {
    events
        .iter()
        .filter_map(|event| activity_of(event, session))
        .next_back()
        .cloned()
        .unwrap_or_else(|| panic!("no activity was streamed for {session}"))
}

/// Prompt chat A, wait until its question is open, and hand back the stream.
async fn awaiting(
    fixture: &Fixture,
) -> (
    AcpConnectionId,
    acp::SessionId,
    tuicommander_lib::acp::AcpEventStream,
    tuicommander_lib::acp::AcpHostRequestId,
) {
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id.clone(),
            vec![text("hello")],
        )
        .await
        .expect("session/prompt");
    // ego reports `requires_action` before it asks, so the chat reads as
    // awaiting first and gains its question a moment later.
    let seen = until(&mut stream, |event| {
        matches!(event, AcpClientEvent::ActivityChanged { activity }
            if activity.state == AcpChatActivityState::Awaiting && !activity.human_waits.is_empty())
    })
    .await;
    let waits = &last_streamed(&seen, session.session_id.0.as_ref()).human_waits;
    assert_eq!(waits.len(), 1, "{waits:?}");
    assert_eq!(waits[0].kind, AcpHumanWaitKind::Permission);
    (
        connection.connection_id,
        session.session_id,
        stream,
        waits[0].request_id,
    )
}

/// After a wait ends, the snapshot and the replayed stream agree that it is
/// gone, and the snapshot's revision is past the one that showed it.
fn assert_wait_retracted(
    fixture: &Fixture,
    connection: AcpConnectionId,
    chat: &str,
    awaiting_revision: u64,
) {
    let held = snapshot_activity(fixture, connection, chat);
    assert!(held.human_waits.is_empty(), "{held:?}");
    assert_ne!(held.state, AcpChatActivityState::Awaiting);
    assert!(held.revision > awaiting_revision, "{held:?}");
    assert_eq!(last_streamed(&replayed(fixture, connection), chat), held);
}

// catches: an answered question surviving on the snapshot or as the last
// streamed activity, so a host that reconnects from either shows it again.
#[tokio::test]
async fn acp_settled_question_does_not_survive_reconnect() {
    let fixture = Fixture::with("permission-turn");
    let (connection, session, mut stream, request_id) = awaiting(&fixture).await;
    let chat = session.0.to_string();
    let awaiting_revision = snapshot_activity(&fixture, connection, &chat).revision;

    fixture
        .manager
        .respond_permission(connection, request_id, selected("allow-once"))
        .await
        .expect("answer");
    until(&mut stream, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    })
    .await;
    assert_wait_retracted(&fixture, connection, &chat, awaiting_revision);
    assert_eq!(
        snapshot_activity(&fixture, connection, &chat).state,
        AcpChatActivityState::Idle
    );

    fixture.manager.disconnect(connection).await.unwrap();
}

// catches: only an "allow" answer retracting the wait, so a rejection leaves
// the chat asking.
#[tokio::test]
async fn a_rejected_permission_retracts_the_wait() {
    let fixture = Fixture::with("permission-rejected");
    let (connection, session, mut stream, request_id) = awaiting(&fixture).await;
    let chat = session.0.to_string();
    let awaiting_revision = snapshot_activity(&fixture, connection, &chat).revision;

    fixture
        .manager
        .respond_permission(connection, request_id, selected("reject-once"))
        .await
        .expect("reject");
    // ego ends the turn failed with kind `permission` (recording `permission`).
    let seen = until(&mut stream, |event| {
        matches!(
            event,
            AcpClientEvent::TurnSettled { .. } | AcpClientEvent::TurnFailed { .. }
        )
    })
    .await;
    // Catches: the agent's structured error being lost while forwarding the failure.
    assert!(
        seen.iter().any(|entry| matches!(
            &entry.event,
            AcpClientEvent::TurnFailed { code: Some(1020), data: Some(data), .. }
                if data["kind"] == "permission"
        )),
        "{seen:?}"
    );
    assert_wait_retracted(&fixture, connection, &chat, awaiting_revision);

    fixture.manager.disconnect(connection).await.unwrap();
}

// catches: the stop button sweeping the seats without the activity noticing,
// or the cancelled turn not reading as interrupted afterwards.
#[tokio::test]
async fn stopping_a_turn_retracts_every_wait_and_marks_it_interrupted() {
    let fixture = Fixture::with("permission-cancel");
    let connection = fixture.connect().await;
    let id = connection.connection_id;
    let session = fixture
        .manager
        .new_session(id, authority(fixture.root()))
        .await
        .expect("session/new");
    let mut stream = fixture.manager.subscribe(id, 0).expect("subscribe");
    fixture
        .manager
        .prompt(id, session.session_id.clone(), vec![text("hello")])
        .await
        .expect("prompt");
    let chat = session.session_id.0.to_string();
    until(&mut stream, |event| {
        matches!(event, AcpClientEvent::ActivityChanged { activity } if activity.human_waits.len() == 1)
    })
    .await;
    let asked = snapshot_activity(&fixture, id, &chat);
    assert_eq!(
        asked
            .human_waits
            .iter()
            .map(|wait| wait.kind)
            .collect::<Vec<_>>(),
        [AcpHumanWaitKind::Permission]
    );

    fixture
        .manager
        .cancel(id, session.session_id.clone())
        .await
        .expect("cancel");
    until(&mut stream, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    })
    .await;
    assert_wait_retracted(&fixture, id, &chat, asked.revision);
    let after = snapshot_activity(&fixture, id, &chat);
    assert_eq!(after.state, AcpChatActivityState::Idle);
    assert!(after.interrupted);

    fixture.manager.disconnect(id).await.unwrap();
}

// catches: an agent that exits while a person is asked leaving the chat
// "awaiting" forever, since no settlement frame will ever arrive.
#[tokio::test]
async fn an_agent_exit_retracts_the_wait() {
    let fixture = Fixture::with("permission-then-exit");
    let (connection, session, mut stream, _) = awaiting(&fixture).await;
    let chat = session.0.to_string();
    let awaiting_revision = snapshot_activity(&fixture, connection, &chat).revision;

    std::fs::write(fixture.root().join("exit-now"), b"").expect("release the agent");
    until(&mut stream, |event| {
        matches!(event, AcpClientEvent::ActivityChanged { activity }
            if activity.state == AcpChatActivityState::Idle)
    })
    .await;
    assert_wait_retracted(&fixture, connection, &chat, awaiting_revision);
    let after = snapshot_activity(&fixture, connection, &chat);
    assert!(after.interrupted, "the running turn never finished");
    assert!(
        fixture
            .manager
            .snapshot(connection)
            .unwrap()
            .settlement
            .is_some()
    );
}
