//! Contract: a phone message that no registered agent and no quoted reply can
//! route goes to the last agent that wrote, and is kept while nobody can take it.
use super::outbound::Outbound;
use super::runtime::Runtime;
use super::sender_tests::{SENDER, add_sender};
use super::tests::{FakeServer, NO_AGENT_NOTICE, PEER, outbound_tests, setup};
use super::{BotApi, Config, Paths, mail::PendingMail, tool::Input};
use serde_json::{Value, json};
use std::sync::Arc;

fn text(id: i64, chat: i64, text: &str) -> PendingMail {
    let request = format!("tg:test-bot:{id}");
    PendingMail {
        content: json!({"channel":"telegram","kind":"text","request_id":request,
            "chat_id":chat.to_string(),"message_id":id,"text":text})
        .to_string(),
        id: request,
        recipient: String::new(),
    }
}

async fn call(runtime: &Runtime, sid: &str, args: Value) -> Value {
    crate::mcp_http::mcp_transport::local_peer_call_with_message_id(
        &runtime.state,
        &args,
        Some(sid),
        None,
    )
    .await
}

/// The phone texts in the inbox of the agent behind `sid`, oldest first.
async fn received(runtime: &Runtime, sid: &str) -> Vec<String> {
    let inbox = call(runtime, sid, json!({"action":"inbox","since":0})).await;
    inbox["messages"]
        .as_array()
        .unwrap_or_else(|| panic!("{inbox}"))
        .iter()
        .filter_map(|mail| serde_json::from_str::<Value>(mail["content"].as_str()?).ok())
        .filter_map(|body| body["text"].as_str().map(str::to_owned))
        .collect()
}

fn phone(server: &FakeServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .filter(|(method, _)| method.ends_with("sendMessage"))
        .map(|(_, body)| body["text"].as_str().unwrap().to_owned())
        .collect()
}

async fn write(runtime: &mut Runtime, peer: &str, sid: &str) {
    let input = Input::Send {
        text: "release ready".into(),
        buttons: vec![],
    };
    runtime.tool(peer, sid, input).await.unwrap();
}

/// `coordinator` wrote to the phone and no agent is registered for Telegram.
async fn wrote_unregistered(paths: &Paths, server: &FakeServer) -> Runtime {
    let mut runtime = outbound_tests::runtime(paths.clone(), server.address).await;
    add_sender(&runtime).await;
    runtime
        .tool(PEER, "target-mcp", Input::Unregister {})
        .await
        .unwrap();
    write(&mut runtime, SENDER, "sender-mcp").await;
    runtime
}

/// Its inbox, read cursor and duplicate history go too, as when the process ends.
fn agent_leaves(runtime: &Runtime) {
    runtime.state.mcp.to_session.remove("sender-mcp");
    crate::mcp_http::retire_peer(&runtime.state, SENDER, true);
}

/// A new adapter on the same data directory, as after a TUICommander restart.
fn restart(runtime: Runtime, paths: &Paths, server: &FakeServer) -> Runtime {
    let state = runtime.state.clone();
    drop(runtime);
    let config = Config::load(paths).unwrap().unwrap();
    let mut next = Runtime::new(state, config, paths.clone(), "adapter-mcp".into()).unwrap();
    next.outbound = Outbound::new(
        paths.clone(),
        BotApi::loopback(paths.clone(), server.address),
    );
    next
}

// Catches: "dropped: no agent" while the agent that wrote is alive.
#[tokio::test]
async fn plain_answer_wakes_the_unregistered_agent_that_wrote_last() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    let state = Arc::clone(&runtime.state);
    let waiting = tokio::spawn(async move {
        crate::mcp_http::mcp_transport::local_peer_call_with_message_id(
            &state,
            &json!({"action":"wait","timeout_ms":10_000}),
            Some("sender-mcp"),
            None,
        )
        .await
    });
    runtime.deliver(text(7, 1111111, "ship it")).await.unwrap();
    let woken = waiting.await.unwrap();
    assert_eq!(woken["new_messages"], 1, "{woken}");
    assert_eq!(received(&runtime, "sender-mcp").await, ["ship it"]);
    assert_eq!(
        phone(&server),
        [format!("[coordinator] [alias: {SENDER}] release ready")]
    );
    // The answer of that agent closes the request without a registration.
    let finish = Input::Finish {
        request_id: "tg:test-bot:7".into(),
        text: "shipped".into(),
    };
    runtime.tool(SENDER, "sender-mcp", finish).await.unwrap();
    assert_eq!(phone(&server).last().unwrap(), "shipped");
}

// Catches: the last sender takes a message from the registered agent or from the
// agent that the reply quotes.
#[tokio::test]
async fn registered_agent_and_quoted_reply_come_before_the_last_sender() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = outbound_tests::runtime(paths, server.address).await;
    add_sender(&runtime).await;
    write(&mut runtime, SENDER, "sender-mcp").await;
    runtime
        .deliver(text(7, 1111111, "for the owner"))
        .await
        .unwrap();
    // The owner wrote last and is no longer registered; the reply quotes the other agent.
    write(&mut runtime, PEER, "target-mcp").await;
    runtime
        .tool(PEER, "target-mcp", Input::Unregister {})
        .await
        .unwrap();
    let mut quoted = text(8, 1111111, "for the quoted agent");
    let mut envelope: Value = serde_json::from_str(&quoted.content).unwrap();
    envelope["reply_to_text"] = json!("[coordinator] release ready");
    quoted.content = envelope.to_string();
    runtime.deliver(quoted).await.unwrap();
    runtime
        .deliver(text(9, 1111111, "for the last sender"))
        .await
        .unwrap();
    assert_eq!(
        received(&runtime, "target-mcp").await,
        ["for the owner", "for the last sender"]
    );
    assert_eq!(
        received(&runtime, "sender-mcp").await,
        ["for the quoted agent"]
    );
}

// Catches: a restart forgets who wrote or loses the message that waits for that agent.
#[tokio::test]
async fn message_waits_across_restarts_until_its_agent_returns() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let runtime = wrote_unregistered(&paths, &server).await;
    agent_leaves(&runtime);
    let mut runtime = restart(runtime, &paths, &server);
    runtime.deliver(text(7, 1111111, "ship it")).await.unwrap();
    assert_eq!(
        phone(&server).last().unwrap(),
        "Agent \"coordinator\" is not available. Your message is kept. It goes to that agent when it returns, or to the next agent that registers for Telegram."
    );
    let mut runtime = restart(runtime, &paths, &server);
    // The poller can offer an update again when its cursor was not saved.
    runtime.deliver(text(7, 1111111, "ship it")).await.unwrap();
    runtime.tick().await;
    add_sender(&runtime).await;
    runtime.tick().await;
    runtime.tick().await;
    assert_eq!(received(&runtime, "sender-mcp").await, ["ship it"]);
    assert_eq!(
        phone(&server)[2..],
        [format!(
            "1 kept message delivered to \"coordinator\" ({SENDER})."
        )]
    );
    // Read once: another restart finds nothing to deliver.
    runtime.tick().await;
    let mut runtime = restart(runtime, &paths, &server);
    runtime.tick().await;
    assert_eq!(received(&runtime, "sender-mcp").await, ["ship it"]);
}

// Catches: a message for an agent that never returns stays undelivered, or
// reaches a live agent that did not register.
#[tokio::test]
async fn kept_messages_go_in_order_to_the_next_agent_that_registers() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    agent_leaves(&runtime);
    runtime.deliver(text(7, 1111111, "first")).await.unwrap();
    runtime.deliver(text(8, 1111111, "second")).await.unwrap();
    runtime.tick().await;
    assert_eq!(received(&runtime, "target-mcp").await, Vec::<String>::new());
    runtime
        .tool(PEER, "target-mcp", Input::Register {})
        .await
        .unwrap();
    runtime.tick().await;
    assert_eq!(received(&runtime, "target-mcp").await, ["first", "second"]);
    assert_eq!(
        phone(&server).last().unwrap(),
        &format!("2 kept messages delivered to \"target-mcp\" ({PEER}).")
    );
}

// Catches: with no known sender the message is dropped instead of kept.
#[tokio::test]
async fn message_without_any_known_agent_waits_for_a_registration() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = outbound_tests::runtime(paths, server.address).await;
    runtime
        .tool(PEER, "target-mcp", Input::Unregister {})
        .await
        .unwrap();
    runtime.deliver(text(7, 1111111, "hello")).await.unwrap();
    assert_eq!(phone(&server), [NO_AGENT_NOTICE]);
    runtime
        .tool(PEER, "target-mcp", Input::Register {})
        .await
        .unwrap();
    runtime.tick().await;
    assert_eq!(received(&runtime, "target-mcp").await, ["hello"]);
}

// Catches: a stranger reaches the last sender, or a chat removed from the
// allowlist still delivers what it wrote before.
#[tokio::test]
async fn only_an_allowed_chat_reaches_the_last_sender() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    let sent = server.requests().len();
    let refused = runtime.deliver(text(7, 2222222, "stranger")).await.unwrap();
    assert_eq!(refused, json!({"accepted":false}));
    agent_leaves(&runtime);
    runtime.deliver(text(8, 2222222, "stranger")).await.unwrap();
    assert_eq!(server.requests().len(), sent);
    runtime.deliver(text(9, 1111111, "revoked")).await.unwrap();
    std::fs::write(paths.file("allowed_chat_ids"), "3333333\n").unwrap();
    add_sender(&runtime).await;
    runtime.tick().await;
    assert_eq!(received(&runtime, "sender-mcp").await, Vec::<String>::new());
}

// Catches: an unbounded queue, or a refused message that the phone believes is kept.
#[tokio::test]
async fn a_full_queue_refuses_the_newest_message_and_says_so() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    agent_leaves(&runtime);
    for id in 0..99 {
        runtime.kept.mail.push_back(text(id, 1111111, "older"));
    }
    runtime.deliver(text(100, 1111111, "kept")).await.unwrap();
    runtime
        .deliver(text(101, 1111111, "refused"))
        .await
        .unwrap();
    assert_eq!(runtime.kept.mail.len(), 100);
    assert_eq!(runtime.kept.mail.back().unwrap().id, "tg:test-bot:100");
    assert_eq!(
        phone(&server).last().unwrap(),
        "No agent is listening. Your message is not kept: 100 messages already wait. Ask an agent in TUICommander to register for Telegram, then send it again."
    );
}

/// The agent's in-memory mail state ends with TUICommander; the agent then
/// registers again under its stable identity.
async fn agent_restarts(runtime: &Runtime) {
    agent_leaves(runtime);
    add_sender(runtime).await;
}

// Catches: a restart between delivery and read loses the message, or a message
// that the agent read arrives again after the next restart.
#[tokio::test]
async fn delivered_message_returns_after_a_restart_only_until_it_is_read() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    runtime.deliver(text(7, 1111111, "ship it")).await.unwrap();
    runtime.tick().await;
    let mut runtime = restart(runtime, &paths, &server);
    agent_restarts(&runtime).await;
    runtime.tick().await;
    runtime.tick().await;
    assert_eq!(received(&runtime, "sender-mcp").await, ["ship it"]);
    runtime.tick().await;
    let mut runtime = restart(runtime, &paths, &server);
    agent_restarts(&runtime).await;
    runtime.tick().await;
    assert_eq!(received(&runtime, "sender-mcp").await, Vec::<String>::new());
}

// Catches: an adapter restart, for example after a settings change, gives a
// message that is unread in one agent's inbox to a live AI Chat too.
#[tokio::test]
async fn adapter_restart_leaves_an_unread_message_with_its_agent() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    runtime.deliver(text(7, 1111111, "ship it")).await.unwrap();
    runtime
        .state
        .config
        .write()
        .ai_chat_peer_ids
        .insert("/chat".into(), PEER.into());
    let _journal = runtime.state.acp.test_peer_journal(PEER);
    assert_eq!(runtime.recipient_peer().as_deref(), Some(PEER));
    let sent = phone(&server);
    let mut runtime = restart(runtime, &paths, &server);
    runtime.tick().await;
    assert_eq!(received(&runtime, "target-mcp").await, Vec::<String>::new());
    assert_eq!(received(&runtime, "sender-mcp").await, ["ship it"]);
    assert_eq!(phone(&server), sent);
}

// Catches: a message that the agent reads while a tick waits for the network
// keeps its row, so a restart delivers it again.
#[tokio::test]
async fn message_read_during_a_tick_does_not_return_after_a_restart() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    // A failed reaction is sent again by the tick: it waits there on the first message.
    server.refuse_reactions(axum::http::StatusCode::SERVICE_UNAVAILABLE);
    runtime.deliver(text(7, 1111111, "first")).await.unwrap();
    runtime.deliver(text(8, 1111111, "second")).await.unwrap();
    let state = Arc::clone(&runtime.state);
    let args = json!({"action":"inbox","since":0});
    let ((), inbox) = tokio::join!(
        runtime.tick(),
        crate::mcp_http::mcp_transport::local_peer_call_with_message_id(
            &state,
            &args,
            Some("sender-mcp"),
            None,
        )
    );
    assert_eq!(inbox["count"], 2, "{inbox}");
    runtime.tick().await;
    let mut runtime = restart(runtime, &paths, &server);
    agent_restarts(&runtime).await;
    runtime.tick().await;
    assert_eq!(received(&runtime, "sender-mcp").await, Vec::<String>::new());
}

// Catches: an agent ends while TUICommander runs, and its unread message waits
// for a restart, or reaches the ended agent too when it returns.
#[tokio::test]
async fn unread_message_of_an_ended_agent_reaches_its_coordinator_in_the_same_run() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    let state = Arc::clone(&runtime.state);
    state.orchestrator_peers.insert(PEER.into());
    state
        .session_maps
        .session_parent
        .insert(SENDER.into(), PEER.into());
    runtime.deliver(text(7, 1111111, "ship it")).await.unwrap();
    // The parent link of an ended agent is gone before the next tick.
    state.session_maps.session_parent.remove(SENDER);
    agent_leaves(&runtime);
    runtime.tick().await;
    runtime.tick().await;
    assert_eq!(received(&runtime, "target-mcp").await, ["ship it"]);
    assert_eq!(
        phone(&server)[1..],
        [format!(
            "1 kept message delivered to \"target-mcp\" ({PEER})."
        )]
    );
    add_sender(&runtime).await;
    runtime.tick().await;
    assert_eq!(received(&runtime, "sender-mcp").await, Vec::<String>::new());
}

// Catches: with nobody to take it, the unread message of an ended agent is lost
// or the phone does not learn that it waits.
#[tokio::test]
async fn unread_message_of_an_ended_agent_waits_when_nobody_listens() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    runtime.deliver(text(7, 1111111, "ship it")).await.unwrap();
    agent_leaves(&runtime);
    runtime.tick().await;
    runtime.tick().await;
    let kept = "Agent \"coordinator\" is not available. Your message is kept. It goes to that agent when it returns, or to the next agent that registers for Telegram.";
    assert_eq!(phone(&server)[1..], [kept]);
    add_sender(&runtime).await;
    runtime.tick().await;
    assert_eq!(received(&runtime, "sender-mcp").await, ["ship it"]);
    assert_eq!(
        phone(&server)[2..],
        [format!(
            "1 kept message delivered to \"coordinator\" ({SENDER})."
        )]
    );
}

// Catches: an agent that ended and returned reads newer mail, and its read
// position deletes the older message that it never got.
#[tokio::test]
async fn newer_mail_read_by_a_returned_agent_does_not_remove_an_unread_message() {
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    runtime.deliver(text(7, 1111111, "ship it")).await.unwrap();
    agent_restarts(&runtime).await;
    let newer = json!({"action":"send","to":SENDER,"message":"newer"});
    let sent = call(&runtime, "target-mcp", newer).await;
    assert!(sent.get("error").is_none(), "{sent}");
    assert_eq!(received(&runtime, "sender-mcp").await, Vec::<String>::new());
    runtime.tick().await;
    assert_eq!(received(&runtime, "sender-mcp").await, ["ship it"]);
}

// Catches: an agent registers under a new identity that takes over its mail, and
// the phone message also goes to another agent or is announced as kept.
#[tokio::test]
async fn unread_message_follows_an_agent_that_registers_a_new_identity() {
    const RENEWED: &str = "44444444-4444-4444-8444-444444444444";
    let (_dir, paths) = setup();
    let server = FakeServer::start(vec![]).await;
    let mut runtime = wrote_unregistered(&paths, &server).await;
    write(&mut runtime, PEER, "target-mcp").await;
    let mut quoted = text(7, 1111111, "ship it");
    let mut envelope: Value = serde_json::from_str(&quoted.content).unwrap();
    envelope["reply_to_text"] = json!("[coordinator] release ready");
    quoted.content = envelope.to_string();
    runtime.deliver(quoted).await.unwrap();
    let sent = phone(&server);
    let renewed =
        json!({"action":"register","tuic_session":RENEWED,"name":"coordinator","replaces":SENDER});
    let registered = call(&runtime, "renewed-mcp", renewed).await;
    assert_eq!(registered["mail_migrated"], 1, "{registered}");
    runtime.tick().await;
    runtime.tick().await;
    assert_eq!(phone(&server), sent);
    assert_eq!(received(&runtime, "target-mcp").await, Vec::<String>::new());
    assert_eq!(received(&runtime, "renewed-mcp").await, ["ship it"]);
    let finish = Input::Finish {
        request_id: "tg:test-bot:7".into(),
        text: "shipped".into(),
    };
    runtime.tool(RENEWED, "renewed-mcp", finish).await.unwrap();
    assert_eq!(phone(&server).last().unwrap(), "shipped");
}
