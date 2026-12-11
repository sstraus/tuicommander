use super::*;

fn reaction_dispatch() -> (
    Arc<crate::state::AppState>,
    AcpConnectionId,
    mpsc::Receiver<Command>,
) {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    state.acp.test_peer_journal("reaction-peer");
    let id = *state.acp.connections.lock().keys().next().unwrap();
    let (sender, receiver) = mpsc::channel(8);
    state.acp.connections.lock().get_mut(&id).unwrap().commands = sender;
    (state, id, receiver)
}

fn reaction(remove: bool) -> crate::acp_message_actions::MessageActionRequest {
    use crate::acp_message_actions::{MessageAction, MessageActionRequest, Reaction};
    MessageActionRequest {
        message_id: "m1".into(),
        text: "An answer".into(),
        action: MessageAction::Reaction {
            reaction: Reaction::Heart,
            remove,
        },
    }
}

fn next_reaction(
    receiver: &mut mpsc::Receiver<Command>,
    session: &str,
) -> oneshot::Sender<Result<AcpTurnId, AcpClientError>> {
    let Command::Prompt {
        session_id, reply, ..
    } = receiver.try_recv().expect("ACP action reached its actor")
    else {
        panic!("a reaction must dispatch a prompt");
    };
    assert_eq!(session_id.to_string(), session);
    reply
}

// Catches: the submit of one session preventing another from even reaching ACP.
#[tokio::test]
async fn a_reaction_does_not_wait_for_an_unrelated_session() {
    use crate::acp_message_actions::send;
    use futures::poll;
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(config.path().to_path_buf());
    let (state, id, mut receiver) = reaction_dispatch();
    let mut a = std::pin::pin!(send(&state, id, acp::SessionId::new("a"), reaction(false)));
    assert!(poll!(&mut a).is_pending());
    let a_reply = next_reaction(&mut receiver, "a");

    let mut b = std::pin::pin!(send(&state, id, acp::SessionId::new("b"), reaction(false)));
    assert!(poll!(&mut b).is_pending());
    next_reaction(&mut receiver, "b")
        .send(Ok(AcpTurnId::new()))
        .unwrap();
    let b = b.await.unwrap();
    assert_eq!(b.reactions["m1"], ["heart"]);
    a_reply.send(Ok(AcpTurnId::new())).unwrap();
    assert_eq!(a.await.unwrap().reactions["m1"], ["heart"]);
}

// Catches: making independent sessions concurrent also reorders add/remove
// of the same mark, leaving the wrong mark in the saved config.
#[tokio::test]
async fn reactions_in_one_session_keep_acceptance_and_persistence_order() {
    use crate::acp_message_actions::send;
    use futures::poll;
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(config.path().to_path_buf());
    let (state, id, mut receiver) = reaction_dispatch();
    let session = acp::SessionId::new("a");
    let mut add = std::pin::pin!(send(&state, id, session.clone(), reaction(false)));
    let mut remove = std::pin::pin!(send(&state, id, session, reaction(true)));
    assert!(poll!(&mut add).is_pending());
    let add_reply = next_reaction(&mut receiver, "a");
    assert!(poll!(&mut remove).is_pending());
    assert!(receiver.try_recv().is_err(), "remove overtook add");

    let saved_config = || {
        let bytes = std::fs::read(config.path().join("config.json")).unwrap();
        serde_json::from_slice::<crate::config::AppConfig>(&bytes).unwrap()
    };
    add_reply.send(Ok(AcpTurnId::new())).unwrap();
    assert_eq!(add.await.unwrap().reactions["m1"], ["heart"]);
    assert_eq!(
        saved_config().ai_chat_message_reactions["a"]["m1"],
        ["heart"],
        "accepted add must reach disk before remove is dispatched"
    );
    assert!(poll!(&mut remove).is_pending());
    next_reaction(&mut receiver, "a")
        .send(Ok(AcpTurnId::new()))
        .unwrap();
    assert!(remove.await.unwrap().reactions.is_empty());
    assert!(
        saved_config()
            .ai_chat_message_reactions
            .get("a")
            .is_none_or(|messages| !messages.contains_key("m1")),
        "accepted remove must not leave the old mark on disk"
    );
}
