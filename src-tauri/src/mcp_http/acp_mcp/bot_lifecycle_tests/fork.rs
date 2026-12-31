//! A fork of a bot's conversation in the process of the bot.
use super::*;

/// The fork's `tuicommander` server is told that it gets no mail.
fn forked_tools() -> Value {
    json!({"mcpServers":[{"name":"tuicommander","env":[{"name":"TUIC_SESSION"},{"name":"TUIC_BOT_FORK","value":"1"},{"name":"TUIC_CONFIG_DIR"}]}]})
}

pub(super) fn forks(source: &str, fork: &str) -> Vec<Value> {
    let mut asked = forked_tools();
    asked["sessionId"] = json!(source);
    let mut resumed = forked_tools();
    resumed["sessionId"] = json!(fork);
    let mut steps = opens("session/fork", asked, fork);
    steps[1]["result"]["availableCommands"] = compact::offers(&["compact"]);
    steps
        .push(json!({"step":"expect","method":"session/resume","capture":"open","params":resumed}));
    steps.push(chunk(fork, "Inherited answer"));
    steps.push(json!({"step":"notify","method":"session/update","params":{"sessionId":fork,"update":{"sessionUpdate":"replay_complete"}}}));
    steps.push(json!({"step":"respond","to":"open","result":{}}));
    steps
}

// Contract: a question in the fork leaves the main conversation as it was, and both go on.
// Mail starts a turn in the main conversation, also while the fork works.
// Catches: a fork that writes into the main conversation, a mail wake that goes to the
// newest session of the process or waits for the fork, and a closed fork that ends the bot.
#[tokio::test]
async fn a_fork_leaves_the_conversation_and_the_mail_with_the_bot() {
    bounded(async {
        let bot = Fixture::new();
        let state = &bot.state;
        state.acp.set_mcp_host(Arc::new(AcpMcpHost::new(state)));
        let mut steps = opens("session/new", bot_tools(), "ego-1");
        steps.extend(turn("ego-1", Some("Plan the release")));
        steps.extend(forks("ego-1", "ego-fork"));
        steps.extend([
            takes_prompt("ego-fork", Some("Is the plan safe?")),
            update("ego-fork", "running"),
            inserts_prompt(2),
        ]);
        // The fork still works when the mail arrives.
        steps.extend([
            takes_prompt("ego-1", Some(crate::pty::PEER_MAIL_WAKE)),
            update("ego-1", "running"),
            inserts_prompt(3),
            update("ego-1", "reply"),
            update("ego-1", "idle"),
            update("ego-fork", "reply"),
            update("ego-fork", "idle"),
            json!({"step":"expect","method":"session/close","capture":"close","params":{"sessionId":"ego-fork"}}),
            json!({"step":"respond","to":"close","result":{}}),
        ]);
        bot.next_process("ego", &steps);
        BotRuntime::submit_bound(state, bot.id.clone(), "Plan the release".into())
            .await
            .unwrap();
        bot.settled("ego-1", 1).await;

        let fork = serde_json::to_value(BotRuntime::fork(state, bot.id.clone()).await.unwrap()).unwrap();
        assert_eq!(fork["sessionId"], "ego-fork");
        assert_eq!(bot.commands("ego-fork"), compact::offers(&["compact"]));
        let connection = bot.live().connection_id;
        state
            .acp
            .prompt_submission(
                connection,
                "ego-fork".into(),
                vec![crate::acp::schema::ContentBlock::Text(
                    crate::acp::schema::TextContent::new("Is the plan safe?"),
                )],
                None,
                None,
            )
            .await
            .unwrap();
        state.push_agent_inbox(
            &bot.id,
            crate::state::AgentMessage {
                id: "worker-result".into(),
                from_tuic_session: "worker".into(),
                from_name: "worker".into(),
                content: "RESULT: done".into(),
                timestamp: 1,
                report: None,
                delivered_via_channel: false,
            },
        );
        bot.settled("ego-1", 2).await;

        let frames = || {
            let view = BotRuntime::fork_view(state, &bot.id, 0).unwrap();
            serde_json::to_value(view).unwrap()["frames"].to_string()
        };
        until(|| frames().contains("turnSettled")).await;
        assert!(frames().contains("Inherited answer"));
        assert!(frames().contains("Is the plan safe?"));
        assert!(!frames().contains(crate::pty::PEER_MAIL_WAKE));
        assert_eq!(
            bot.prompts("ego-1"),
            ["Plan the release", crate::pty::PEER_MAIL_WAKE]
        );
        assert_eq!(bot.events("ego-fork").len(), 0);
        assert_eq!(bot.bot().definition.current_session_binding.as_deref(), Some("ego-1"));

        BotRuntime::close_fork(state, bot.id.clone()).await.unwrap();
        assert!(BotRuntime::fork_view(state, &bot.id, 0).is_none());
        assert!(bot.runs(connection));
        bot.end_process().await;
    })
    .await;
}
