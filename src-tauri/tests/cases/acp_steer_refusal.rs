//! A steering replacement the agent never lets go of is refused as not sent,
//! and the conversation recovers when the cancel settles late.

use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{
    AcpAttachKind, AcpAttachmentState, AcpClientErrorCode, AcpClientEvent,
};

use crate::acp_support;
use acp_support::{Fixture, authority, text, until, until_settled};

// Catches: a steer timeout reported as an unclassified token, the replacement
// dispatched after the late `cancelled` idle (double send), the attachment
// settled before the agent idled, or a resend that cannot start the next turn.
#[tokio::test]
async fn steer_timeout_sends_nothing_and_a_late_cancel_leaves_the_conversation_sendable() {
    let fixture = Fixture::with("steer-cancel-never-settles");
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .unwrap()
        .session_id;
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .unwrap();
    let turn = fixture
        .manager
        .prompt(
            connection.connection_id,
            session.clone(),
            vec![text("owner turn")],
        )
        .await
        .unwrap();

    let refusal = fixture
        .manager
        .steer_submission(
            connection.connection_id,
            session.clone(),
            turn,
            vec![text("Change course")],
            None,
            None,
        )
        .await
        .expect_err("the agent never settled the cancel");
    assert_eq!(refusal.code, AcpClientErrorCode::InvalidInput);
    assert_eq!(
        refusal.message,
        "The agent has not stopped the running turn yet. Your message was not sent."
    );
    // The host does not pretend: the agent still owns the cancelling turn.
    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    let attachment = &snapshot.attachments[0];
    assert_eq!(attachment.state, AcpAttachmentState::Cancelling);
    assert_eq!(attachment.active_turn.as_ref().unwrap().turn_id, turn);

    std::fs::write(fixture.root().join("settle"), b"").unwrap();
    let settled = until_settled(&mut stream).await;
    assert!(matches!(
        settled.last().unwrap().event,
        AcpClientEvent::TurnSettled {
            stop_reason: acp::StopReason::Cancelled,
            ..
        }
    ));
    // The late settlement dispatches nothing: the next frame the agent reads
    // is the explicit resend, which it asserts by text.
    let resent = fixture
        .manager
        .prompt(connection.connection_id, session, vec![text("Resend")])
        .await
        .expect("an idle conversation takes the resend");
    assert_ne!(resent, turn);
    let page = fixture
        .manager
        .page(connection.connection_id, 0, None, None)
        .unwrap();
    assert!(!page.events.iter().any(
        |e| matches!(&e.event, AcpClientEvent::PromptSent { text } if text == "Change course")
    ));
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

// Catches: a cancel the agent never confirms leaving a second steer to dispatch a
// duplicate or report success, or a disconnect that cannot
// release the stuck conversation.
#[tokio::test]
async fn a_cancel_the_agent_never_confirms_refuses_every_send_and_disconnect_releases_it() {
    let fixture = Fixture::with("steer-cancel-never-settles");
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .unwrap()
        .session_id;
    let turn = fixture
        .manager
        .prompt(
            connection.connection_id,
            session.clone(),
            vec![text("owner turn")],
        )
        .await
        .unwrap();
    let steer = |body: &'static str| {
        fixture.manager.steer_submission(
            connection.connection_id,
            session.clone(),
            turn,
            vec![text(body)],
            None,
            None,
        )
    };
    let first = steer("First").await.expect_err("never settled");
    assert_eq!(
        first.message,
        "The agent has not stopped the running turn yet. Your message was not sent."
    );
    // The turn is already cancelling: a second steer neither re-cancels nor sends.
    let second = steer("Second").await.expect_err("still cancelling");
    assert_eq!(
        second.message,
        "The running turn could not be replaced. Your message was not sent."
    );
    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    assert_eq!(
        snapshot.attachments[0].state,
        AcpAttachmentState::Cancelling
    );
    let page = fixture
        .manager
        .page(connection.connection_id, 0, None, None)
        .unwrap();
    assert!(!page.events.iter().any(|e| matches!(
        &e.event,
        AcpClientEvent::PromptSent { text } if text != "owner turn"
    )));
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

// Catches: disconnect-and-reopen of a conversation whose cancel never settled
// losing the durable session, starting a second owner, or dispatching the
// refused steer or any prompt on its own. The second process is the reopened
// agent; it fails on any prompt before the explicit Resend.
#[tokio::test]
async fn a_conversation_stuck_cancelling_reopens_as_the_same_idle_session_without_a_send() {
    let fixture = Fixture::with("steer-cancel-never-settles");
    let first = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(first.connection_id, authority(fixture.root()))
        .await
        .unwrap()
        .session_id;
    let turn = fixture
        .manager
        .prompt(
            first.connection_id,
            session.clone(),
            vec![text("owner turn")],
        )
        .await
        .unwrap();
    fixture
        .manager
        .steer_submission(
            first.connection_id,
            session.clone(),
            turn,
            vec![text("Change course")],
            None,
            None,
        )
        .await
        .expect_err("never settled");
    fixture
        .manager
        .disconnect(first.connection_id)
        .await
        .unwrap();

    std::fs::copy(
        "tests/fixtures/acp/steer-cancel-reattach.jsonl",
        fixture.root().join("scenario.jsonl"),
    )
    .unwrap();
    let second = fixture.connect().await;
    assert_ne!(second.connection_id, first.connection_id);
    let mut stream = fixture.manager.subscribe(second.connection_id, 0).unwrap();
    fixture
        .manager
        .attach(
            second.connection_id,
            AcpAttachKind::Load,
            session.clone(),
            authority(fixture.root()),
        )
        .await
        .expect("the same durable session reattaches");
    until(&mut stream, |event| {
        matches!(
            event,
            AcpClientEvent::AttachmentState {
                state: AcpAttachmentState::Idle
            }
        )
    })
    .await;
    let snapshot = fixture.manager.snapshot(second.connection_id).unwrap();
    assert_eq!(snapshot.attachments.len(), 1);
    assert_eq!(snapshot.attachments[0].session_id, session);
    assert_eq!(snapshot.attachments[0].state, AcpAttachmentState::Idle);
    assert!(snapshot.attachments[0].active_turn.is_none());
    // Only now does a prompt reach the agent: the explicit Resend.
    fixture
        .manager
        .prompt(second.connection_id, session, vec![text("Resend")])
        .await
        .expect("the reopened conversation is sendable");
    fixture
        .manager
        .disconnect(second.connection_id)
        .await
        .unwrap();
}
