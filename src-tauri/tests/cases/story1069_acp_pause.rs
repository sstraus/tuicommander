//! A paused ACP turn remains resumable: on v2 ego ends the turn at its next
//! boundary with the `_it.straus.ego/paused` stop reason.

use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{
    AcpAttachmentState, AcpClientEvent, AcpHoldState, AcpNoticeKind, EgoHoldRequest,
};

use crate::acp_support;

use acp_support::{Fixture, authority, text, until};

/// The request ids of the `hold` recording.
const PAUSE_REQUEST: &str = "8436f042-2764-4d4c-b0a0-4e7f6e8cd374";
const RESUME_REQUEST: &str = "2c0f16e2-d6b8-4f1a-bb5e-c5328829dec9";

fn hold(session_id: &acp::SessionId, request_id: &str) -> EgoHoldRequest {
    EgoHoldRequest {
        session_id: session_id.clone(),
        request_id: request_id.parse().expect("fixed request id"),
    }
}

#[tokio::test]
async fn pause_boundary_keeps_resume_available_and_resume_allows_another_turn() {
    let fixture = Fixture::with("ego-pause-settlement");
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    let session_id = session.session_id;
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .unwrap();

    fixture
        .manager
        .prompt(
            connection.connection_id,
            session_id.clone(),
            vec![text("first")],
        )
        .await
        .expect("first prompt");
    let paused = fixture
        .manager
        .pause_turn(connection.connection_id, hold(&session_id, PAUSE_REQUEST))
        .await
        .expect("pause request");
    assert_eq!(paused.state, AcpHoldState::Pending);
    // The actor can see the boundary before settling the Pending receipt. In
    // that order the attachment goes straight to Paused.
    let settled = until(&mut stream, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    })
    .await;
    assert_eq!(
        settled.last().unwrap().session_id.as_ref(),
        Some(&session_id)
    );
    // v2: the hold lands at the turn's boundary and the turn ends on ego's
    // paused stop reason, recorded from ego 0.4.23 (`hold`).
    assert!(
        matches!(
            &settled.last().unwrap().event,
            AcpClientEvent::TurnSettled { stop_reason: acp::StopReason::Other(other), .. }
                if other.stop_reason == "_it.straus.ego/paused"
        ),
        "the pause boundary ends the turn paused: {settled:?}"
    );
    // Stream consumers apply TurnSettled before the final attachment state.
    let paused_state = until(&mut stream, |event| {
        matches!(
            event,
            AcpClientEvent::AttachmentState {
                state: AcpAttachmentState::Paused
            }
        )
    })
    .await;
    assert_eq!(
        paused_state.last().unwrap().session_id.as_ref(),
        Some(&session_id)
    );
    let attachment = &fixture
        .manager
        .snapshot(connection.connection_id)
        .unwrap()
        .attachments[0];
    assert_eq!(
        attachment.state,
        AcpAttachmentState::Paused,
        "the pause boundary leaves Resume available"
    );
    assert!(
        attachment
            .active_turn
            .as_ref()
            .is_some_and(|turn| turn.state == tuicommander_lib::acp::AcpTurnState::Settled),
        "the paused turn is finished"
    );

    let resumed = fixture
        .manager
        .resume_turn(connection.connection_id, hold(&session_id, RESUME_REQUEST))
        .await
        .expect("resume held session");
    assert_eq!(resumed.state, AcpHoldState::Running);
    assert_eq!(
        fixture
            .manager
            .snapshot(connection.connection_id)
            .unwrap()
            .attachments[0]
            .state,
        AcpAttachmentState::Idle,
        "Resume is no longer offered after the hold releases"
    );
    fixture
        .manager
        .prompt(connection.connection_id, session_id, vec![text("second")])
        .await
        .expect("second prompt after resume");
    let finished = until(&mut stream, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    })
    .await;
    assert!(matches!(
        finished.last().unwrap().event,
        AcpClientEvent::TurnSettled { .. }
    ));
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

#[tokio::test]
async fn ordinary_prompt_error_without_hold_returns_to_idle() {
    let fixture = Fixture::with("ego-unheld-error");
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    let next_sequence = fixture
        .manager
        .snapshot(connection.connection_id)
        .unwrap()
        .latest_sequence
        + 1;
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, next_sequence)
        .unwrap();
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id,
            vec![text("fail")],
        )
        .await
        .expect("prompt starts");
    let seen = until(&mut stream, |event| {
        matches!(event, AcpClientEvent::TurnFailed { .. })
    })
    .await;
    // ego's refusal of an unadvertised block (recording `refused-block`):
    // an ordinary error, not the hold code, so the session stays usable.
    assert!(
        seen.iter().any(|event| matches!(
            &event.event,
            AcpClientEvent::TurnFailed {
                code: Some(-32602),
                ..
            }
        )),
        "{seen:?}"
    );
    assert_eq!(
        fixture
            .manager
            .snapshot(connection.connection_id)
            .unwrap()
            .attachments[0]
            .state,
        AcpAttachmentState::Idle
    );
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

// Catches: releasing a held turn to Idle sends no notice, so a workflow answer
// that waited for the conversation to be quiescent sleeps until the run deadline.
#[tokio::test]
async fn release_to_idle_wakes_hosts_once() {
    let fixture = Fixture::with("ego-pause-settlement");
    let mut notices = fixture.manager.notices();
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    let session_id = session.session_id;
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .unwrap();
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session_id.clone(),
            vec![text("first")],
        )
        .await
        .expect("first prompt");
    fixture
        .manager
        .pause_turn(connection.connection_id, hold(&session_id, PAUSE_REQUEST))
        .await
        .expect("pause request");
    until(&mut stream, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    })
    .await;
    let held_at = fixture
        .manager
        .snapshot(connection.connection_id)
        .unwrap()
        .latest_sequence;
    while notices.try_recv().is_ok() {}

    fixture
        .manager
        .resume_turn(connection.connection_id, hold(&session_id, RESUME_REQUEST))
        .await
        .expect("resume held session");

    let woke = tokio::time::timeout(acp_support::PATIENCE, notices.recv())
        .await
        .expect("release to Idle must wake hosts")
        .expect("notice bus open");
    assert_eq!(woke.kind, AcpNoticeKind::Settled);
    assert_eq!(woke.session_id.as_ref(), Some(&session_id));
    assert!(woke.sequence > held_at);
    assert!(
        notices.try_recv().is_err(),
        "one release is one wake, not a stream of them"
    );
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}
