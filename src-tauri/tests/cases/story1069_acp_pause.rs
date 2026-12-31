//! A paused ACP turn remains resumable: on v2 ego ends the turn at its next
//! boundary with the `_it.straus.ego/paused` stop reason.

use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{
    AcpAttachmentState, AcpClientEvent, AcpConnectionId, AcpEventStream, AcpHoldState,
    AcpNoticeKind, EgoHoldRequest,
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

/// A turn whose pause ego has accepted and not reached yet. The frames up to
/// that receipt are the recorded ones; `rest` is what the agent does next.
async fn pause_pending(
    rest: &[&str],
) -> (Fixture, AcpConnectionId, acp::SessionId, AcpEventStream) {
    let fixture = Fixture::with("ego-pause-settlement");
    let path = fixture.root().join("scenario.jsonl");
    let recorded = std::fs::read_to_string(&path).unwrap();
    let frame = |part: &str| {
        recorded
            .lines()
            .find(|line| line.contains(part))
            .unwrap_or_else(|| panic!("no recorded frame with {part}"))
    };
    let mut scenario: Vec<&str> = Vec::new();
    for line in recorded.lines() {
        scenario.push(line);
        if line.contains(r#""to":"c4""#) {
            break;
        }
    }
    scenario.extend(rest.iter().map(|step| match *step {
        "paused" => frame(r#""stopReason":"_it.straus.ego/paused""#),
        "finished" => frame(r#""stopReason":"end_turn""#),
        "resume" => frame(r#""capture":"c5""#),
        "running" => frame(r#""to":"c5""#),
        other => other,
    }));
    std::fs::write(&path, scenario.join("\n")).unwrap();

    let connection = fixture.connect().await.connection_id;
    let session_id = fixture
        .manager
        .new_session(connection, authority(fixture.root()))
        .await
        .expect("session/new")
        .session_id;
    let stream = fixture.manager.subscribe(connection, 0).unwrap();
    fixture
        .manager
        .prompt(connection, session_id.clone(), vec![text("first")])
        .await
        .expect("prompt");
    let paused = fixture
        .manager
        .pause_turn(connection, hold(&session_id, PAUSE_REQUEST))
        .await
        .expect("pause request");
    assert_eq!(paused.state, AcpHoldState::Pending);
    let resumed = fixture
        .manager
        .resume_turn(connection, hold(&session_id, RESUME_REQUEST))
        .await
        .expect("a resume before the boundary is accepted");
    assert_eq!(resumed.state, AcpHoldState::Pending);
    assert_eq!(resumed.request_id.to_string(), RESUME_REQUEST);
    (fixture, connection, session_id, stream)
}

/// The scenario agent accepts one frame at a time and dies on any other, so a
/// `session/list` it answers proves that nothing else was sent before it.
const GATE: [&str; 2] = [
    r#"{"step":"expect","method":"session/list","capture":"gate"}"#,
    r#"{"step":"respond","to":"gate","result":{"sessions":[]}}"#,
];
const EOF: &str = r#"{"step":"await_stdin_eof"}"#;

async fn gate(fixture: &Fixture, connection: AcpConnectionId) {
    fixture
        .manager
        .list_sessions(connection, acp::ListSessionsRequest::new())
        .await
        .expect("the agent got no other frame");
}

fn state(fixture: &Fixture, connection: AcpConnectionId) -> AcpAttachmentState {
    fixture.manager.snapshot(connection).unwrap().attachments[0].state
}

// Catches: a resume clicked before the pause boundary refused by ego (1010
// session_busy) and lost, or sent more than once.
#[tokio::test]
async fn a_resume_before_the_boundary_is_sent_once_when_the_pause_lands() {
    let (fixture, connection, _, mut stream) = pause_pending(&[
        GATE[0], GATE[1], "paused", "resume", "running", GATE[0], GATE[1], EOF,
    ])
    .await;
    assert_eq!(
        state(&fixture, connection),
        AcpAttachmentState::PausePending
    );
    gate(&fixture, connection).await;
    until(&mut stream, |event| {
        matches!(
            event,
            AcpClientEvent::AttachmentState {
                state: AcpAttachmentState::Idle
            }
        )
    })
    .await;
    gate(&fixture, connection).await;
    assert_eq!(state(&fixture, connection), AcpAttachmentState::Idle);
    fixture.manager.disconnect(connection).await.unwrap();
}

// Catches: an older resume that releases the pause a person asked for later.
#[tokio::test]
async fn a_later_pause_forgets_the_resume() {
    let (fixture, connection, session_id, mut stream) = pause_pending(&[
        r#"{"step":"expect","method":"_it.straus.ego/pause","capture":"again"}"#,
        r#"{"step":"respond","to":"again","result":{"v":1,"sessionId":"1221c2fc-16a9-58cf-892d-b220a3a1ba94","requestId":"2f2c43a5-0f2b-4c6b-9a0e-6d1c36c1f0aa","state":"pending"}}"#,
        "paused",
        GATE[0],
        GATE[1],
        EOF,
    ])
    .await;
    fixture
        .manager
        .pause_turn(
            connection,
            hold(&session_id, "2f2c43a5-0f2b-4c6b-9a0e-6d1c36c1f0aa"),
        )
        .await
        .expect("second pause");
    until(&mut stream, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    })
    .await;
    gate(&fixture, connection).await;
    assert_eq!(state(&fixture, connection), AcpAttachmentState::Paused);
    fixture.manager.disconnect(connection).await.unwrap();
}

// Catches: a resume that outlives the turn it was meant for.
#[tokio::test]
async fn a_turn_that_ends_without_the_pause_forgets_the_resume() {
    let (fixture, connection, _, mut stream) =
        pause_pending(&[GATE[0], GATE[1], "finished", GATE[0], GATE[1], EOF]).await;
    gate(&fixture, connection).await;
    until(&mut stream, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    })
    .await;
    gate(&fixture, connection).await;
    assert_eq!(state(&fixture, connection), AcpAttachmentState::Idle);
    fixture.manager.disconnect(connection).await.unwrap();
}

// Catches: a refused late resume that nobody hears of, because its caller was
// answered before the boundary.
#[tokio::test]
async fn a_refused_late_resume_reports_the_agent_error_on_the_stream() {
    let (fixture, connection, session_id, mut stream) = pause_pending(&[
        GATE[0],
        GATE[1],
        "paused",
        "resume",
        r#"{"step":"error","to":"c5","code":1010,"message":"session has a live lease","data":{"kind":"session_busy"}}"#,
        EOF,
    ])
    .await;
    gate(&fixture, connection).await;
    let seen = until(&mut stream, |event| {
        matches!(event, AcpClientEvent::TurnResumeFailed { .. })
    })
    .await;
    let failed = seen.last().unwrap();
    assert_eq!(failed.session_id.as_ref(), Some(&session_id));
    let wire = serde_json::to_value(&failed.event).unwrap();
    assert_eq!(wire["kind"], "turnResumeFailed");
    assert_eq!(wire["error"]["code"], "agent_error");
    assert_eq!(wire["error"]["agentCode"], 1010);
    assert_eq!(wire["error"]["agentData"]["kind"], "session_busy");
    assert_eq!(state(&fixture, connection), AcpAttachmentState::Paused);
    fixture.manager.disconnect(connection).await.unwrap();
}

// A wire barrier after the recorded boundary catches a stale resume even while a
// close/delete reply is still in flight, not merely after the attachment vanished.
#[tokio::test]
async fn pending_resume_is_invalidated_by_cancel_close_delete_and_connection_loss() {
    tokio::time::timeout(std::time::Duration::from_secs(120), async {
        let session = "1221c2fc-16a9-58cf-892d-b220a3a1ba94";
        let recorded_step = |recording: &str, method: &str, capture: &str| {
            let mut row: serde_json::Value = recording
                .lines()
                .filter(|line| line.starts_with('{'))
                .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
                .find(|row| row["method"] == method)
                .unwrap();
            row["params"]["sessionId"] = serde_json::json!(session);
            if !capture.is_empty() {
                row["capture"] = serde_json::json!(capture);
            }
            row.to_string()
        };
        let cancel = recorded_step(
            include_str!("../fixtures/acp/prompt-cancel.jsonl"),
            "session/cancel",
            "",
        );
        let (fixture, connection, session_id, _) =
            pause_pending(&[&cancel, GATE[0], "paused", GATE[1], GATE[0], GATE[1], EOF]).await;
        fixture
            .manager
            .cancel(connection, session_id)
            .await
            .unwrap();
        gate(&fixture, connection).await;
        gate(&fixture, connection).await;
        assert_eq!(state(&fixture, connection), AcpAttachmentState::Paused);
        fixture.manager.disconnect(connection).await.unwrap();

        for (kind, method, recording) in [
            (
                tuicommander_lib::acp::AcpDetachKind::Close,
                "session/close",
                include_str!("../fixtures/acp/prompt-stale-response.jsonl"),
            ),
            (
                tuicommander_lib::acp::AcpDetachKind::Delete,
                "session/delete",
                include_str!("../fixtures/acp/session-resume-delete.jsonl"),
            ),
        ] {
            let request = recorded_step(recording, method, "detach");
            // The empty response is the recorded close/delete response envelope.
            let response = r#"{"step":"respond","to":"detach","result":{}}"#;
            let (fixture, connection, session_id, _) = pause_pending(&[
                &request, GATE[0], "paused", GATE[1], response, GATE[0], GATE[1], EOF,
            ])
            .await;
            let (detached, ()) = tokio::join!(
                fixture.manager.detach(connection, kind, session_id),
                gate(&fixture, connection),
            );
            detached.unwrap();
            gate(&fixture, connection).await;
            assert_eq!(
                fixture.manager.snapshot(connection).unwrap().attachments,
                [] as [tuicommander_lib::acp::AcpAttachmentSnapshot; 0]
            );
            fixture.manager.disconnect(connection).await.unwrap();
        }

        // The peer exits with an early resume remembered. A new process reuses the
        // recorded session id and reports Paused, but must receive no old resume.
        let (fixture, connection, _, _) = pause_pending(&[GATE[0], GATE[1]]).await;
        gate(&fixture, connection).await;
        while fixture
            .manager
            .snapshot(connection)
            .unwrap()
            .settlement
            .is_none()
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let recorded = include_str!("../fixtures/acp/ego-pause-settlement.jsonl");
        let mut prefix = Vec::new();
        for line in recorded.lines() {
            prefix.push(line);
            if line.contains(r#""to":"c4""#) {
                break;
            }
        }
        let paused = recorded
            .lines()
            .find(|line| line.contains(r#""stopReason":"_it.straus.ego/paused""#))
            .unwrap();
        prefix.extend([GATE[0], paused, GATE[1], GATE[0], GATE[1], EOF]);
        std::fs::write(fixture.root().join("scenario.jsonl"), prefix.join("\n")).unwrap();
        let replacement = fixture.connect().await.connection_id;
        fixture
            .manager
            .new_session(replacement, authority(fixture.root()))
            .await
            .unwrap();
        let replacement_session: acp::SessionId = session.into();
        fixture
            .manager
            .prompt(
                replacement,
                replacement_session.clone(),
                vec![text("first")],
            )
            .await
            .unwrap();
        assert_eq!(
            fixture
                .manager
                .pause_turn(replacement, hold(&replacement_session, PAUSE_REQUEST))
                .await
                .unwrap()
                .state,
            AcpHoldState::Pending
        );
        gate(&fixture, replacement).await;
        gate(&fixture, replacement).await;
        assert_eq!(state(&fixture, replacement), AcpAttachmentState::Paused);
        fixture.manager.disconnect(replacement).await.unwrap();
    })
    .await
    .expect("pending resume lifecycle wire barriers must finish");
}
