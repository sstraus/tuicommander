use super::*;

// Exercise both legal actor orders using the recorded ego frames: the SDK
// dispatches updates and resolves replies separately. No wire timing is needed.
#[test]
fn late_pending_hold_reply_cannot_reopen_a_paused_turn() {
    let recording = include_str!("../../../tests/fixtures/acp/ego-pause-settlement.jsonl");
    let frame = |pattern: &str, field: &str| {
        let line = recording
            .lines()
            .find(|line| line.contains(pattern))
            .unwrap();
        serde_json::from_str::<serde_json::Value>(line).unwrap()[field].clone()
    };
    let running: acp::UpdateSessionNotification =
        serde_json::from_value(frame("\"state\":\"running\",\"background\"", "params")).unwrap();
    let paused: acp::UpdateSessionNotification =
        serde_json::from_value(frame("\"stopReason\":\"_it.straus.ego/paused\"", "params"))
            .unwrap();
    let pending: EgoHoldResponse =
        serde_json::from_value(frame("\"to\":\"c4\"", "result")).unwrap();
    let released: EgoHoldResponse =
        serde_json::from_value(frame("\"to\":\"c5\"", "result")).unwrap();
    let init = serde_json::from_str(include_str!(
        "../../../tests/fixtures/acp/ego-0.4.23-v2-initialize.json"
    ))
    .unwrap();
    let capabilities = Arc::new(crate::acp::capability_snapshot(&init).unwrap());

    for boundary_first in [true, false] {
        let connection_id = AcpConnectionId::new();
        let journal = Arc::new(AcpEventJournal::new(
            connection_id,
            1,
            tokio::sync::broadcast::channel(16).0,
        ));
        let published = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let publish: Publish = {
            let published = Arc::clone(&published);
            Arc::new(move |attachments| *published.lock() = attachments)
        };
        let mut actor = ConnectionActor::new(
            connection_id,
            capabilities.clone(),
            journal.clone(),
            publish,
        );
        let session_id = running.session_id.clone();
        actor.record(
            Attached {
                session_id: session_id.clone(),
                config_options: None,
                available_commands: Vec::new(),
                profile_warnings: Vec::new(),
                forked: false,
                config_pending: false,
            },
            AcpSessionAuthority {
                cwd: std::env::current_dir().unwrap(),
                additional_directories: Vec::new(),
                mcp_servers: Vec::new(),
            },
            Attaching::default(),
        );
        actor.project(running.clone());
        if boundary_first {
            actor.project(paused.clone());
        }
        let cursor = journal.bounds().1 + 1;
        let (reply, mut receipt) = oneshot::channel();
        actor.settle_hold(&session_id, Ok(pending.clone()), Some(reply));
        assert_eq!(receipt.try_recv().unwrap().unwrap(), pending);
        let events = journal.page(cursor, None, None).unwrap().events;
        if boundary_first {
            assert_eq!(published.lock()[0].state, AcpAttachmentState::Paused);
            assert!(events.is_empty(), "late Pending appended {events:?}");
        } else {
            assert_eq!(published.lock()[0].state, AcpAttachmentState::PausePending);
            assert!(matches!(
                events.as_slice(),
                [event] if matches!(event.event, AcpClientEvent::AttachmentState { state: AcpAttachmentState::PausePending })
            ));
            actor.project(paused.clone());
            assert_eq!(published.lock()[0].state, AcpAttachmentState::Paused);
        }

        let (reply, mut receipt) = oneshot::channel();
        actor.settle_hold(&session_id, Ok(released.clone()), Some(reply));
        assert_eq!(receipt.try_recv().unwrap().unwrap(), released);
        assert_eq!(published.lock()[0].state, AcpAttachmentState::Idle);
    }
}
