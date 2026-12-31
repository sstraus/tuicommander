//! The v2 turn model against frames recorded from ego 0.4.21 over protocol v2.
//!
//! In v2 the `session/prompt` response only names the message that was inserted.
//! The turn ends when the agent reports `state_update` idle, which can arrive
//! before or after that response. The scenarios replay the recorded frames
//! (`ego-0.4.21-v2-turn`); the second one delivers the same recorded response
//! after the idle update, an order the protocol allows.

use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{
    AcpAttachmentState, AcpClientEvent, AcpConnectionId, AcpEventEnvelope, AcpTurnState,
};

use crate::acp_support;

use acp_support::{Fixture, authority, text, until, until_settled};

const SESSION: &str = "9e0e4e06-dc50-5751-993a-b34e402c8919";

fn position(seen: &[AcpEventEnvelope], wanted: impl Fn(&AcpClientEvent) -> bool) -> usize {
    seen.iter()
        .position(|event| wanted(&event.event))
        .unwrap_or_else(|| panic!("event not seen in {seen:?}"))
}

fn is_idle_update(event: &AcpClientEvent) -> bool {
    matches!(
        event,
        AcpClientEvent::SessionUpdate { update }
            if matches!(**update, acp::SessionUpdate::StateUpdate(acp::StateUpdate::Idle(_)))
    )
}

async fn run(scenario: &str) -> (Fixture, AcpConnectionId, Vec<AcpEventEnvelope>) {
    let fixture = Fixture::with(scenario);
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    assert_eq!(session.session_id.0.as_ref(), SESSION);
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id.clone(),
            vec![text("hi")],
        )
        .await
        .expect("session/prompt");
    let seen = until_settled(&mut stream).await;
    (fixture, connection.connection_id, seen)
}

// RED: the prompt response does not settle the turn — catches: v1 turn-end
// assumption. A client that settled on the response would journal the end of
// the turn before the recorded idle update that actually ends it.
#[tokio::test]
async fn the_turn_settles_on_the_idle_update_and_not_on_the_prompt_response() {
    let (fixture, connection_id, seen) = run("ego-0.4.21-v2-turn").await;

    let idle = position(&seen, is_idle_update);
    let settled = position(&seen, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    });
    assert!(
        settled > idle,
        "the turn ended on something other than the idle update: {seen:?}"
    );
    let AcpClientEvent::TurnSettled { stop_reason, .. } = &seen[settled].event else {
        unreachable!()
    };
    assert_eq!(*stop_reason, acp::StopReason::EndTurn);
    assert_eq!(
        seen.iter()
            .filter(|event| matches!(event.event, AcpClientEvent::TurnSettled { .. }))
            .count(),
        1
    );

    let attachment = fixture
        .manager
        .snapshot(connection_id)
        .expect("snapshot")
        .attachments
        .into_iter()
        .next()
        .expect("attachment");
    assert_eq!(attachment.state, AcpAttachmentState::Idle);
    assert_eq!(
        attachment.active_turn.expect("settled turn").state,
        AcpTurnState::Settled
    );
}

// Catches: a client that waits for the prompt response before it will settle,
// so an idle update that arrives first leaves the composer busy forever.
#[tokio::test]
async fn idle_settles_the_turn_when_it_arrives_before_the_prompt_response() {
    let (_fixture, _connection_id, seen) = run("ego-0.4.21-v2-turn-idle-first").await;

    let idle = position(&seen, is_idle_update);
    let settled = position(&seen, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    });
    assert!(settled > idle);
    assert_eq!(
        seen.iter()
            .filter(|event| matches!(event.event, AcpClientEvent::TurnSettled { .. }))
            .count(),
        1,
        "the late response must not settle the turn a second time"
    );
}

// Catches: an idle of earlier work that stays held after the agent reports
// that it works, so the prompt answer ends a turn that still runs.
#[tokio::test]
async fn an_early_idle_followed_by_running_does_not_settle_the_turn_at_the_response() {
    let fixture = Fixture::with("prompt-idle-then-running");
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
            vec![text("hi")],
        )
        .await
        .expect("session/prompt");
    until(&mut stream, |event| {
        matches!(event, AcpClientEvent::PromptAccepted { .. })
    })
    .await;
    // The agent sends the idle of this turn only after the cancel.
    fixture
        .manager
        .cancel(connection.connection_id, session.session_id)
        .await
        .expect("session/cancel");
    let seen = until_settled(&mut stream).await;

    assert!(
        seen.iter().any(|event| is_idle_update(&event.event)),
        "the prompt answer ended the turn: {seen:?}"
    );
}

// Catches: a prompt typed during a turn held back or refused by the client,
// bound to a turn of its own, sent without a fresh idempotency key, or a
// retried submission sent under a new key so the agent inserts it twice.
// Recorded from ego 0.4.23 (`prompt-while-running`): ego inserted the second
// prompt into the running turn and answered the resent third one with the
// same messageId. Catches: a leftover client queue holds a busy prompt.
#[tokio::test]
async fn a_prompt_during_a_turn_is_sent_at_once_and_a_retry_resends_its_key() {
    const KEY: &str = "b588397f-3189-4c27-858d-15988da21c44";
    let fixture = Fixture::with("v2-prompt-while-running");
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
    let id = connection.connection_id;
    let first = fixture
        .manager
        .prompt(id, session.session_id.clone(), vec![text("first")])
        .await
        .expect("first prompt");
    let second = fixture
        .manager
        .prompt(id, session.session_id.clone(), vec![text("second")])
        .await
        .expect("a prompt sent while the turn runs");
    assert_eq!(second, first, "the prompt joins the running turn");
    let snapshot = fixture.manager.snapshot(id).expect("host snapshot");
    let attachment = &serde_json::to_value(snapshot).unwrap()["attachments"][0];
    assert!(
        attachment.get("queuedPrompts").is_none(),
        "the host has no client queue state"
    );
    for _ in 0..2 {
        let retried = fixture
            .manager
            .prompt_submission(
                id,
                session.session_id.clone(),
                vec![text("third")],
                None,
                Some(KEY.to_owned()),
            )
            .await
            .expect("one submission, sent twice");
        assert_eq!(retried, first);
    }

    // The answers and the idle that ends the turn may be taken in either order.
    let accepted = |seen: &[AcpEventEnvelope]| {
        seen.iter()
            .filter_map(|event| match &event.event {
                AcpClientEvent::PromptAccepted {
                    message_id,
                    idempotency_key,
                    ..
                } => Some((event.turn_id, message_id.clone(), idempotency_key.clone())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let mut seen = Vec::new();
    while accepted(&seen).len() < 4
        || !seen
            .iter()
            .any(|event| matches!(event.event, AcpClientEvent::TurnSettled { .. }))
    {
        seen.extend(acp_support::until(&mut stream, |_| true).await);
    }
    let accepted = accepted(&seen);
    assert!(accepted.iter().all(|(turn, _, _)| *turn == Some(first)));
    assert_eq!(accepted[0].2, None);
    assert_eq!(accepted[1].2, None);
    assert_eq!(accepted[2].2.as_deref(), Some(KEY));
    assert_eq!(accepted[3].2.as_deref(), Some(KEY));
    assert_eq!(
        accepted[2].1, accepted[3].1,
        "the resent submission names the message the agent already inserted"
    );
    assert_eq!(
        seen.iter()
            .filter(|event| event.event == AcpClientEvent::TurnStarted)
            .count(),
        1,
        "one turn, not one per prompt"
    );
    fixture.manager.disconnect(id).await.unwrap();
}
