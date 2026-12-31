use super::*;
use crate::acp::{AcpClientError, AcpClientErrorCode, AcpCompactReceipt};

pub(super) fn offers(commands: &[&str]) -> Value {
    commands
        .iter()
        .map(|name| json!({"type":"command","name":name,"description":name}))
        .collect()
}

fn announces(session: &str, commands: &[&str]) -> Value {
    let commands = offers(commands);
    json!({"step":"notify","method":"session/update","params":{"sessionId":session,"update":{
        "sessionUpdate":"available_commands_update","availableCommands":commands}}})
}

fn compacted(session: &str) -> Value {
    json!({"step":"notify","method":"session/update","params":{"sessionId":session,"update":{
        "sessionUpdate":"compaction_update","compactionId":"c-1","status":"completed"}}})
}

impl Fixture {
    /// The commands that the window lists for an open session.
    pub(super) fn commands(&self, session: &str) -> Value {
        let snapshot = self.state.acp.snapshot(self.live().connection_id).unwrap();
        let attachment = snapshot
            .attachments
            .into_iter()
            .find(|attachment| attachment.session_id.0.as_ref() == session)
            .unwrap();
        serde_json::to_value(attachment.available_commands).unwrap()
    }

    /// The command of the window, for the open session of the bot.
    async fn compact(&self) -> Result<AcpCompactReceipt, AcpClientError> {
        let live = self.live();
        crate::acp_chat::compact(
            &self.state,
            live.connection_id,
            crate::acp::schema::SessionId::new(live.session_id),
            uuid::Uuid::from_u128(1),
        )
        .await
    }

    /// A bot with one finished turn on `harness`, whose session announces `commands`.
    async fn on(harness: &str, session: &str, commands: &[&str], then: Vec<Value>) -> Self {
        let bot = Self::new();
        let params = match harness {
            "ego" => bot_tools(),
            "codex" => bot.codex(),
            _ => bot.adapter(),
        };
        if harness != "ego" {
            // Only ego has the extensions of ego.
            let file = bot.folder(harness).join("initialize.json");
            let mut answer: Value =
                serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            answer["capabilities"]
                .as_object_mut()
                .unwrap()
                .remove("_meta");
            std::fs::write(&file, answer.to_string()).unwrap();
            bot.save(bot.selected(harness)).await;
        }
        let mut steps = opens("session/new", params, session);
        // Codex names its commands only in the answer that opens the session. An update replaces
        // the commands of the answer.
        if harness == "codex" {
            steps[1]["result"]["availableCommands"] = offers(commands);
        } else {
            steps[1]["result"]["availableCommands"] = offers(&["review"]);
            steps.push(announces(session, commands));
        }
        steps.extend(turn(session, Some("Remember: the release is on Friday")));
        steps.extend(then);
        bot.next_process(harness, &steps);
        BotRuntime::submit_bound(
            &bot.state,
            bot.id.clone(),
            "Remember: the release is on Friday".into(),
        )
        .await
        .unwrap();
        bot.settled(session, 1).await;
        bot
    }
}

// Contract: one compact command serves every program, in the same session.
// Catches: a control that works with one program only, a `/compact` that becomes a part of a
// running turn, a compaction that opens another session, and commands that are lost because the
// agent names them only when the session opens.
#[tokio::test]
async fn compact_uses_the_extension_or_the_announced_command() {
    bounded(async {
        for (harness, session) in [("codex", "codex-1"), ("claude", "claude-1")] {
            let bot = Fixture::on(
                harness,
                session,
                &["review", "compact"],
                vec![
                    takes_prompt(session, Some("/compact")),
                    update(session, "running"),
                    inserts_prompt(2),
                    json!({"step":"await_file","path":"compacted"}),
                    compacted(session),
                    update(session, "idle"),
                ],
            )
            .await;
            let AcpCompactReceipt::Command { session_id, .. } = bot.compact().await.unwrap() else {
                panic!("{harness} has no extension");
            };
            assert_eq!(session_id.to_string(), session);
            let refused = bot.compact().await.unwrap_err();
            assert_eq!(refused.code, AcpClientErrorCode::InvalidInput);
            bot.release(harness, "compacted");
            bot.settled(session, 2).await;
            assert_eq!(bot.live().session_id, session);
            assert_eq!(
                bot.prompts(session),
                ["Remember: the release is on Friday", "/compact"]
            );
            assert_eq!(bot.commands(session), offers(&["review", "compact"]));
            if harness == "codex" {
                bot.end_process().await;
                let mut steps = opens("session/resume", bot.codex(), session);
                steps[1]["result"]["availableCommands"] = offers(&["compact"]);
                bot.next_process(harness, &steps);
                BotRuntime::ensure(&bot.state, bot.id.clone())
                    .await
                    .unwrap();
                assert_eq!(bot.commands(session), offers(&["compact"]));
            }
        }

        let bot = Fixture::on(
            "ego",
            "ego-1",
            &[],
            vec![
                json!({"step":"expect","method":"_it.straus.ego/compact","capture":"compact",
                    "params":{"v":1,"sessionId":"ego-1"}}),
                compacted("ego-1"),
                json!({"step":"respond","to":"compact","result":{"v":1,"sessionId":"ego-1",
                    "compactionId":"c-1","sourceSeq":2,
                    "publication":{"kind":"published_durably","diagnostic":null}}}),
            ],
        )
        .await;
        let AcpCompactReceipt::Extension(receipt) = bot.compact().await.unwrap() else {
            panic!("ego has the extension");
        };
        assert_eq!(receipt.session_id.to_string(), "ego-1");
        assert_eq!(bot.live().session_id, "ego-1");
        assert_eq!(bot.prompts("ego-1"), ["Remember: the release is on Friday"]);

        // One fixture at a time holds the configuration folder.
        drop(bot);
        let bot = Fixture::on("codex", "codex-1", &["review"], vec![]).await;
        let refused = bot.compact().await.unwrap_err();
        assert_eq!(refused.code, AcpClientErrorCode::CapabilityUnavailable);
        assert_eq!(
            bot.prompts("codex-1"),
            ["Remember: the release is on Friday"]
        );
    })
    .await;
}
