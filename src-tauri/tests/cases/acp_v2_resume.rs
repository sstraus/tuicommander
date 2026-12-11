//! Reopening a saved tab against frames recorded from ego 0.4.21 over protocol v2.
//!
//! v2 has no `session/load`: a tab is reopened with `session/resume` asking the
//! agent to replay the transcript from the start. The scenario fails on any
//! other method, so a client that still sent `session/load` cannot pass.

use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{AcpAttachKind, AcpClientEvent};

use crate::acp_support;

use acp_support::{Fixture, authority, until};

const SESSION: &str = "9e0e4e06-dc50-5751-993a-b34e402c8919";

fn update_kind(event: &AcpClientEvent) -> Option<String> {
    let AcpClientEvent::SessionUpdate { update } = event else {
        return None;
    };
    serde_json::to_value(update)
        .ok()?
        .get("sessionUpdate")?
        .as_str()
        .map(str::to_owned)
}

// RED: reopening a tab sends resume with replayFrom start — catches: load still used.
#[tokio::test]
async fn reopening_a_tab_resumes_with_replay_from_start_and_ends_at_replay_complete() {
    let fixture = Fixture::with("ego-0.4.21-v2-resume-replay");
    let connection = fixture.connect().await;
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");

    fixture
        .manager
        .attach(
            connection.connection_id,
            AcpAttachKind::Load,
            acp::SessionId::new(SESSION),
            authority(fixture.root()),
        )
        .await
        .expect("session/resume with replay");

    let seen = until(&mut stream, |event| {
        update_kind(event).as_deref() == Some("replay_complete")
    })
    .await;
    let kinds: Vec<String> = seen
        .iter()
        .filter_map(|event| update_kind(&event.event))
        .collect();
    // The recorded replay: both messages, the durable card, then the marker.
    for expected in ["user_message", "agent_message", "_it.straus.ego/card"] {
        assert!(kinds.iter().any(|kind| kind == expected), "{kinds:?}");
    }
    assert_eq!(kinds.last().map(String::as_str), Some("replay_complete"));
}

// Catches: a replay cut short before `replay_complete` read as a complete
// history, so a host shows a prefix as the whole conversation; or the prefix
// thrown away on the error. The replay frames are ego 0.4.23's; the error in
// place of the marker is a fault the scenario injects.
#[tokio::test]
async fn a_replay_cut_short_is_reported_truncated() {
    const REPLAYED: &str = "2147511b-3ba7-5ca9-9c7f-00ad6ea8f54e";
    let fixture = Fixture::with("v2-resume-truncated");
    let connection = fixture.connect().await;
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");
    let error = fixture
        .manager
        .attach(
            connection.connection_id,
            AcpAttachKind::Load,
            acp::SessionId::new(REPLAYED),
            authority(fixture.root()),
        )
        .await
        .expect_err("the resume failed");
    let wire = serde_json::to_value(&error).unwrap();
    assert_eq!(wire["replayTruncated"], true, "{wire}");
    let seen = until(&mut stream, |event| {
        matches!(event, AcpClientEvent::ReplayTruncated { .. })
    })
    .await;
    let kinds: Vec<_> = seen
        .iter()
        .filter_map(|event| update_kind(&event.event))
        .collect();
    assert_eq!(
        kinds,
        ["user_message", "agent_message", "_it.straus.ego/card"]
    );
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}
