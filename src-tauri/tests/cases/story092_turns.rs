//! Story092 batch 4: turns, their updates, and how they end.
//!
//! A turn is the one thing on this connection that outlives the call that
//! started it. It takes as long as a model takes, it produces output the whole
//! time, and it can be asked to stop halfway. Everything here follows from
//! that: the caller is handed a turn id rather than an outcome, the outcome and
//! the output travel on the event stream where more than one reader can see
//! them, and the actor stays free to act while the turn is running.
//!
//! Ego owns what the turn actually did. What is proved here is that this client
//! reports it in the order it happened, does not invent an ending, and does not
//! quietly send content the agent said it cannot read.

use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{
    AcpAttachKind, AcpAttachmentState, AcpChatActivityState, AcpClientErrorCode, AcpClientEvent,
    AcpDetachKind, AcpOperation, AcpTurnState,
};

use crate::acp_support;

use acp_support::{Fixture, authority, chunk, text, until, until_settled};

const SESSION: &str = "01932d5e-0000-7000-8000-0000000000aa";

#[tokio::test]
async fn a_turn_streams_its_updates_in_wire_order_and_settles_on_idle() {
    let fixture = Fixture::with("prompt-turn");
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

    let turn_id = fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id.clone(),
            vec![text("hello")],
        )
        .await
        .expect("session/prompt");

    let seen = until_settled(&mut stream).await;

    // The turn is announced before anything it produced, and every event that
    // belongs to it names it.
    let started = seen
        .iter()
        .position(|event| event.event == AcpClientEvent::TurnStarted)
        .expect("the turn was announced");
    assert!(
        seen[started..]
            .iter()
            .all(|event| event.turn_id == Some(turn_id))
    );

    // Chunks arrive in the order the agent wrote them, not the order they were
    // convenient to process in.
    // Recorded from ego counting to 30 in eight chunks.
    let chunks: Vec<_> = seen.iter().filter_map(chunk).collect();
    assert_eq!(chunks.len(), 8, "{chunks:?}");
    let numbers: Vec<_> = chunks.concat().lines().map(str::to_owned).collect();
    let expected: Vec<_> = (1..=30).map(|n| n.to_string()).collect();
    assert_eq!(numbers, expected);

    let AcpClientEvent::TurnSettled { stop_reason, .. } =
        seen.last().expect("something was seen").event.clone()
    else {
        panic!("the last event settles the turn: {seen:?}");
    };
    assert_eq!(stop_reason, acp::StopReason::EndTurn);

    // Sequence numbers are dense and increasing, which is what lets a host
    // resume where it left off and know it missed nothing.
    let sequences: Vec<_> = seen.iter().map(|event| event.sequence).collect();
    assert!(
        sequences.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "sequences are not contiguous: {sequences:?}"
    );

    // The settlement is followed by the chat's activity going idle
    // (#2637-c6d3). The prompt answer may still trail it: v2 does not order the
    // answer against the updates, so it is read here too and nothing else is.
    let accepted = |events: &[tuicommander_lib::acp::AcpEventEnvelope]| {
        events
            .iter()
            .any(|event| matches!(event.event, AcpClientEvent::PromptAccepted { .. }))
    };
    let mut tail = Vec::new();
    while !tail
        .iter()
        .any(|event: &tuicommander_lib::acp::AcpEventEnvelope| {
            matches!(event.event, AcpClientEvent::ActivityChanged { .. })
        })
        || !(accepted(&seen) || accepted(&tail))
    {
        tail.extend(until(&mut stream, |_| true).await);
    }
    for event in &tail {
        match &event.event {
            AcpClientEvent::ActivityChanged { activity } => {
                assert_eq!(activity.state, AcpChatActivityState::Idle);
            }
            AcpClientEvent::PromptAccepted { .. } => {}
            other => panic!("only the activity change and the prompt answer follow: {other:?}"),
        }
    }
    assert_eq!(tail[0].sequence, *sequences.last().unwrap() + 1);

    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    assert_eq!(snapshot.latest_sequence, tail.last().unwrap().sequence);
    let attachment = &snapshot.attachments[0];
    assert_eq!(attachment.state, AcpAttachmentState::Idle);
    let turn = attachment
        .active_turn
        .as_ref()
        .expect("the turn is recorded");
    assert_eq!(turn.state, AcpTurnState::Settled);
    assert_eq!(turn.stop_reason, Some(acp::StopReason::EndTurn));

    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

/// A session that finished a turn is free to start the next one.
///
/// The settled turn stays on the attachment, because a host that has just been
/// told a turn ended still has to be able to read how it ended. If holding it
/// also stood in the way, a session would take exactly one turn in its life.
#[tokio::test]
async fn a_session_takes_a_second_turn_once_the_first_one_has_settled() {
    let fixture = Fixture::with("prompt-second-turn");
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

    let first = fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id.clone(),
            vec![text("hello")],
        )
        .await
        .expect("the first prompt");
    let seen = until_settled(&mut stream).await;
    assert_eq!(seen.iter().filter_map(chunk).collect::<Vec<_>>(), ["one"]);

    let second = fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id.clone(),
            vec![text("again")],
        )
        .await
        .expect("a settled turn does not stand in the way of the next one");
    assert_ne!(second, first);

    let seen = until_settled(&mut stream).await;
    assert_eq!(seen.iter().filter_map(chunk).collect::<Vec<_>>(), ["two"]);

    // The second turn ends on its own idle, not on a repeat of the first.
    let settled = seen.last().expect("something was seen");
    assert_eq!(settled.turn_id, Some(second));
    let AcpClientEvent::TurnSettled { stop_reason, .. } = settled.event.clone() else {
        panic!("the last event settles the turn: {seen:?}");
    };
    assert_eq!(stop_reason, acp::StopReason::EndTurn);

    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    let turn = snapshot.attachments[0]
        .active_turn
        .as_ref()
        .expect("the turn is recorded");
    assert_eq!(turn.turn_id, second);
    assert_eq!(turn.stop_reason, Some(acp::StopReason::EndTurn));

    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

/// A session closed mid-turn ends that turn, and the resumed session's next
/// turn ends only on its own idle.
///
/// ego cancels the running turn when the session is closed and says so with an
/// idle `cancelled` before it answers the close. Resuming then sends an idle
/// snapshot with no stop reason. Taking that snapshot as the end of the next
/// turn, or the old turn's ending as the new one's, would end a turn the agent
/// has not finished.
#[tokio::test]
async fn a_closed_turn_ends_cancelled_and_the_resumed_turn_ends_on_its_own_idle() {
    let fixture = Fixture::with("prompt-stale-response");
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

    let stale = fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id.clone(),
            vec![text("hello")],
        )
        .await
        .expect("the prompt that is left outstanding");
    fixture
        .manager
        .detach(
            connection.connection_id,
            AcpDetachKind::Close,
            session.session_id.clone(),
        )
        .await
        .expect("session/close");
    fixture
        .manager
        .attach(
            connection.connection_id,
            AcpAttachKind::Load,
            session.session_id.clone(),
            authority(fixture.root()),
        )
        .await
        .expect("session/load");

    // The agent answers the closed session's prompt before it reads this one,
    // so the answer that must be dropped is already handled by the time this
    // turn ends.
    let fresh = fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id.clone(),
            vec![text("again")],
        )
        .await
        .expect("the prompt the reloaded session does run");

    let mut seen = until_settled(&mut stream).await;
    let closed = seen.last().expect("something was seen");
    assert_eq!(closed.turn_id, Some(stale), "{seen:?}");
    assert!(matches!(
        &closed.event,
        AcpClientEvent::TurnSettled {
            stop_reason: acp::StopReason::Cancelled,
            ..
        }
    ));
    seen = until_settled(&mut stream).await;
    let settled = seen.last().expect("something was seen");
    assert_eq!(settled.turn_id, Some(fresh), "{seen:?}");
    assert!(matches!(
        &settled.event,
        AcpClientEvent::TurnSettled {
            stop_reason: acp::StopReason::EndTurn,
            ..
        }
    ));
    assert_eq!(seen.iter().filter_map(chunk).collect::<Vec<_>>(), ["fresh"]);

    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

/// A cancel reaches a running turn, and does not end it by itself.
///
/// If cancelling settled the turn here, the update the agent is still entitled
/// to send would have nowhere to go, and the client would be asserting an
/// ending the agent never gave — including on the race where the turn had
/// already finished its own way.
#[tokio::test]
async fn a_cancel_reaches_a_running_turn_and_the_idle_still_settles_it() {
    let fixture = Fixture::with("prompt-cancel");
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

    // The scenario does not answer the prompt until it has read the cancel, so
    // this call landing at all proves the actor was not stuck awaiting it.
    fixture
        .manager
        .cancel(connection.connection_id, session.session_id.clone())
        .await
        .expect("session/cancel");

    let seen = until_settled(&mut stream).await;

    // The chunk streamed before the cancel stays, and so does the whole
    // message the agent sent after it, which is still part of the turn.
    let chunks: Vec<_> = seen.iter().filter_map(chunk).collect();
    assert_eq!(chunks, vec!["1\n2\n3\n4".to_owned()]);
    let cancel_sent = seen
        .iter()
        .position(|event| {
            matches!(
                event.event,
                AcpClientEvent::AttachmentState {
                    state: AcpAttachmentState::Cancelling
                }
            )
        })
        .expect("the cancel was recorded");
    assert!(seen[cancel_sent..].iter().any(|event| matches!(
        &event.event,
        AcpClientEvent::SessionUpdate { update }
            if matches!(**update, acp::SessionUpdate::AgentMessage(_))
    )));

    let AcpClientEvent::TurnSettled { stop_reason, .. } =
        seen.last().expect("something was seen").event.clone()
    else {
        panic!("the last event settles the turn: {seen:?}");
    };
    assert_eq!(stop_reason, acp::StopReason::Cancelled);

    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    let turn = snapshot.attachments[0]
        .active_turn
        .as_ref()
        .expect("the turn is recorded");
    assert_eq!(turn.state, AcpTurnState::Settled);

    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

/// Content the agent cannot read is refused before it is sent.
///
/// Ego advertises image and not audio. An agent that does not understand a
/// block has no way to say so — it answers as though the block were not there —
/// so the caller would be told its recording was considered when it was not.
#[tokio::test]
async fn a_prompt_carrying_unadvertised_content_never_reaches_the_agent() {
    let fixture = Fixture::with("prompt-refused-content");
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");

    let audio = acp::ContentBlock::Audio(acp::AudioContent::new("...", "audio/wav"));
    let error = fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id.clone(),
            vec![text("listen"), audio],
        )
        .await
        .expect_err("audio this agent never advertised");
    assert_eq!(error.code, AcpClientErrorCode::CapabilityUnavailable);
    assert_eq!(error.operation, Some(AcpOperation::PromptAudio));

    // The refusal left nothing running, so the session still takes prompts.
    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    assert!(snapshot.attachments[0].active_turn.is_none());
    assert_eq!(snapshot.attachments[0].state, AcpAttachmentState::Idle);

    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

/// A cursor the journal no longer holds is a gap, not a quiet resume.
///
/// The events between what the subscriber asked for and what is still held
/// exist nowhere in this client. Handing over what survived would render as a
/// turn where part of what the model said simply never happened, and the host
/// would have no way to know. Recovery is `session/load` against ego, which is
/// the only place that still has it.
#[tokio::test]
async fn a_cursor_the_journal_no_longer_holds_is_reported_as_a_gap() {
    use tuicommander_lib::acp::{AcpConnectionId, AcpEventJournal};

    let connection_id = AcpConnectionId::new();
    let (notices, _) = tokio::sync::broadcast::channel(16);
    let journal = AcpEventJournal::new(connection_id, 1, notices);
    // Comfortably past whatever the journal retains, so the earliest event has
    // certainly been dropped without this test knowing the capacity.
    for _ in 0..10_000 {
        journal.append(None, None, AcpClientEvent::TurnStarted);
    }

    let (earliest, latest) = journal.bounds();
    assert!(earliest > 1, "nothing was dropped: {earliest}..={latest}");

    let error = journal.subscribe(1).err().expect("event 1 is long gone");
    assert_eq!(error.code, AcpClientErrorCode::StreamGap);
    assert!(!error.retryable);

    // The boundary itself is still readable: `earliest` is held, and the event
    // before it is not.
    assert!(journal.subscribe(earliest).is_ok());
    assert!(journal.subscribe(earliest - 1).is_err());

    // Zero means "whatever you still have", which is how a fresh subscriber
    // joins without having to ask what that is first.
    let mut stream = journal.subscribe(0).expect("from the beginning");
    let first = stream.recv().await.expect("held events").expect("no gap");
    assert_eq!(first.sequence, earliest);
    assert_eq!(first.generation, 1);
}

/// A prompt for a session this connection never attached to is refused.
#[tokio::test]
async fn a_prompt_for_an_unattached_session_is_not_found() {
    let fixture = Fixture::with("no-extra-roots");
    let connection = fixture.connect().await;

    let error = fixture
        .manager
        .prompt(
            connection.connection_id,
            acp::SessionId::new(SESSION),
            vec![text("hello")],
        )
        .await
        .expect_err("nothing is attached yet");
    assert_eq!(error.code, AcpClientErrorCode::NotFound);
    assert_eq!(error.session_id, Some(acp::SessionId::new(SESSION)));

    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}
