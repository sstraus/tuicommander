//! Two views of one ACP session see the same turn end.
//!
//! The client keeps no prompt queue on ACP v2 (the agent inserts a prompt sent
//! during work), so what remains of the shared-queue story is that a cancel
//! from one view reaches every view.

use tuicommander_lib::acp::AcpClientEvent;

use crate::acp_support;
use acp_support::{Fixture, authority, text, until_settled};

#[tokio::test]
async fn cancelling_the_running_turn_is_visible_to_both_views() {
    let fixture = Fixture::with("prompt-cancel-two-views");
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .unwrap();
    let mut desktop = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .unwrap();
    let mut phone = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .unwrap();
    let turn = fixture
        .manager
        .prompt(
            connection.connection_id,
            session.session_id.clone(),
            vec![text("desktop")],
        )
        .await
        .unwrap();

    fixture
        .manager
        .cancel(connection.connection_id, session.session_id.clone())
        .await
        .expect("phone cancels the shared running turn");
    for stream in [&mut desktop, &mut phone] {
        let cancelling = acp_support::until(stream, |event| {
            matches!(
                event,
                AcpClientEvent::AttachmentState {
                    state: tuicommander_lib::acp::AcpAttachmentState::Cancelling
                }
            )
        })
        .await;
        assert_eq!(cancelling.last().unwrap().turn_id, Some(turn));
        let settled = until_settled(stream).await;
        assert_eq!(settled.last().unwrap().turn_id, Some(turn));
    }
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}
