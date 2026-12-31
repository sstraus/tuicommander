//! A program that asks the user a question before it takes over the conversation, as ego
//! does in a folder that it does not trust.
use super::*;
use crate::acp::{AcpHostRequestId, schema};
use crate::mcp_http::guards::CallerAuthority;

const QUESTION: &str = "Trust the workspace?";

fn asks(session: &str) -> Value {
    json!({"step":"request","id":"trust","method":"elicitation/create","params":{
        "mode":"form","sessionId":session,"message":QUESTION,
        "requestedSchema":{"type":"object","required":["answer"],"properties":{
            "answer":{"type":"string","enum":["trusted","untrusted"]}
        }}
    }})
}

fn is_answered() -> Value {
    json!({"step":"expect_response","id":"trust","result":{"action":"accept","content":{"answer":"trusted"}}})
}

/// More than the time that a program has to accept the conversation. The programs are real
/// processes, so only this step moves the clock.
async fn a_minute_passes() {
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(61)).await;
    tokio::time::resume();
}

/// `bounded` for tests that move the clock.
async fn bounded_with_minutes(test: impl Future<Output = ()>) {
    tokio::time::timeout(std::time::Duration::from_secs(300), test)
        .await
        .expect("start question harness must finish");
}

impl Fixture {
    /// The next start of this bot opens `session` in a new folder and asks before it
    /// accepts the carried conversation; `then` follows the question.
    fn next_start_asks(&self, session: &str, then: &[Value]) {
        let mut steps = opens("session/new", json!({"cwd":self.root}), session);
        steps.extend([takes_prompt(session, None), asks(session)]);
        steps.extend_from_slice(then);
        self.next_process("ego", &steps);
    }

    /// A bot without a process, whose working folder changed after its last turn.
    async fn moved() -> Self {
        let mut bot = Self::started().await;
        bot.end_process().await;
        let second = bot.root.with_file_name("second");
        bot.move_to(&second).await;
        bot
    }

    fn start(&self) -> tokio::task::JoinHandle<Result<bots::runtime::Live, bots::BotError>> {
        let (state, id) = (self.state.clone(), self.id.clone());
        tokio::spawn(async move { BotRuntime::ensure(&state, id).await })
    }

    /// The questions of programs in Needs you.
    async fn open_questions(&self) -> Vec<String> {
        crate::boss_attention::questions(self.state.clone())
            .await
            .unwrap()
            .items
            .into_iter()
            .map(|item| item.title)
            .filter(|title| title == QUESTION)
            .collect()
    }

    /// Waits for the question of the program that starts now.
    async fn question(&self) -> (AcpConnectionId, AcpHostRequestId) {
        loop {
            if let Some(program) = self.state.acp.peer_snapshot(&self.id)
                && program.settlement.is_none()
                && let Some(question) = program
                    .attachments
                    .iter()
                    .find_map(|attachment| attachment.pending_elicitation_ids.first())
            {
                assert_eq!(self.open_questions().await, [QUESTION]);
                return (program.connection_id, *question);
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    async fn trust(&self, (connection, question): (AcpConnectionId, AcpHostRequestId)) {
        let mut accept = schema::ElicitationAcceptAction::new();
        accept.content = Some(
            [("answer".to_owned(), "trusted".into())]
                .into_iter()
                .collect(),
        );
        let accept = schema::ElicitationAction::Accept(accept);
        // A start that has ended already is what the caller checks.
        let _ = self
            .state
            .acp
            .respond_elicitation(connection, question, accept)
            .await;
    }

    /// What the lists on the desktop and on the phone say about the bot.
    fn row(&self) -> (&'static str, Option<String>) {
        let row = bots::sidebar::rows(&self.state, &[self.bot()])
            .unwrap()
            .remove(0);
        (row.status, row.detail)
    }

    fn launch_failures(&self) -> Vec<String> {
        bots::runtime::refusals_at(&self.path)
            .unwrap()
            .into_iter()
            .map(|(_, _, reason)| reason)
            .collect()
    }
}

/// What a program does after the answer.
fn takes_over(session: &str) -> Vec<Value> {
    vec![
        is_answered(),
        update(session, "running"),
        inserts_prompt(1),
        update(session, "reply"),
        update(session, "idle"),
    ]
}

// Contract: the 60 seconds of a starting program do not count the time that its question
// waits for the user. Catches: a question that disappears before the user answers it, and a
// bot that reports a program that only waited, also in its row.
#[tokio::test]
async fn a_question_of_a_starting_program_waits_for_the_user() {
    bounded_with_minutes(async {
        let bot = Fixture::moved().await;
        bot.next_start_asks("ego-2", &takes_over("ego-2"));
        let start = bot.start();
        let question = bot.question().await;
        assert_eq!(bot.row(), ("waiting", None));
        a_minute_passes().await;
        bot.trust(question).await;
        assert_eq!(start.await.unwrap().unwrap().session_id, "ego-2");
        bot.settled("ego-2", 1).await;
        assert_eq!(bot.bot().previous_bindings, ["ego-1"]);
        assert_eq!(bot.launch_failures(), Vec::<String>::new());
        assert_eq!(bot.open_questions().await, Vec::<String>::new());
        bot.end_process().await;
    })
    .await;
}

// Contract: a program that is silent with no open question still fails after 60 seconds.
// Catches: one answered question that removes the limit.
#[tokio::test]
async fn a_program_that_is_silent_after_the_answer_does_not_start() {
    bounded_with_minutes(async {
        let bot = Fixture::moved().await;
        bot.next_start_asks("ego-2", &[is_answered()]);
        let start = bot.start();
        let question = bot.question().await;
        bot.trust(question).await;
        a_minute_passes().await;
        assert_eq!(
            start.await.unwrap().err().unwrap().to_string(),
            "the program did not accept the conversation in time"
        );
        assert_eq!(
            bot.launch_failures(),
            ["ego did not take over the conversation within 60 seconds."]
        );
    })
    .await;
}

// Contract: the user can pause or delete a bot, or quit TUIC, while the question waits. The
// question goes away and nothing says that the program failed. Catches: a pause that waits
// for the answer, and a question that nobody can answer any more. A paused bot asks again
// when it is resumed.
#[tokio::test]
async fn pause_delete_and_quit_end_a_start_that_waits_for_the_user() {
    for action in ["pause", "delete", "quit"] {
        bounded(async {
            let bot = Fixture::moved().await;
            bot.next_start_asks("ego-2", &[is_answered()]);
            let start = bot.start();
            let (program, _) = bot.question().await;
            match action {
                "pause" => drop(
                    BotRuntime::pause(&bot.state, bot.id.clone(), true)
                        .await
                        .unwrap(),
                ),
                "delete" => drop(
                    BotRuntime::delete(&bot.state, bot.id.clone(), true)
                        .await
                        .unwrap(),
                ),
                _ => bot.state.acp.shutdown_all().await,
            }
            assert_eq!(
                start.await.unwrap().err().unwrap().to_string(),
                "the program stopped before it accepted the conversation",
                "{action}"
            );
            assert!(!bot.runs(program), "{action}");
            assert_eq!(bot.open_questions().await, Vec::<String>::new(), "{action}");
            // A paused bot always shows its pause here; a saved launch failure would replace it.
            let shown: &[&str] = match action {
                "pause" => &["Bot triggers are paused"],
                _ => &[],
            };
            assert_eq!(bot.launch_failures(), shown, "{action}");
            if action != "pause" {
                return;
            }
            bot.next_start_asks("ego-3", &takes_over("ego-3"));
            BotRuntime::pause(&bot.state, bot.id.clone(), false)
                .await
                .unwrap();
            let start = bot.start();
            let question = bot.question().await;
            bot.trust(question).await;
            assert_eq!(start.await.unwrap().unwrap().session_id, "ego-3");
            assert_eq!(bot.bot().previous_bindings, ["ego-1"]);
            bot.end_process().await;
        })
        .await;
    }
}

// Contract: a save of another program withdraws the question of the program that starts, and
// the saved program starts. It is a new program or the one that owns the session. Catches: a
// question of a program that the user left, a bot without a process, and a save of other
// settings that withdraws the question.
#[tokio::test]
async fn a_save_of_another_program_ends_a_start_that_waits_for_the_user() {
    for (saved, session, previous) in [("codex", "codex-1", &["ego-1"][..]), ("ego", "ego-1", &[])]
    {
        bounded(async {
            let bot = Fixture::started().await;
            let mut steps = opens("session/new", bot.adapter(), "claude-1");
            steps.extend([
                takes_prompt("claude-1", None),
                asks("claude-1"),
                is_answered(),
            ]);
            bot.next_process("claude", &steps);
            bot.save(bot.selected("claude")).await;
            let question = bot.question().await;

            let mut other = bot.bot().definition;
            other.name = "Release bot".into();
            bot.save(other).await;
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert_eq!(bot.question().await, question);

            let steps = if saved == "ego" {
                opens("session/resume", json!({"sessionId":"ego-1"}), "ego-1")
            } else {
                let mut steps = opens("session/new", bot.codex(), session);
                steps.extend(turn(session, None));
                steps
            };
            bot.next_process(saved, &steps);
            bot.save(bot.selected(saved)).await;
            until(|| {
                bot.state
                    .bots
                    .live
                    .get(&bot.id)
                    .is_some_and(|live| live.session_id == session && bot.runs(live.connection_id))
            })
            .await;
            assert!(!bot.runs(question.0));
            assert_eq!(bot.open_questions().await, Vec::<String>::new());
            assert_eq!(bot.launch_failures(), Vec::<String>::new());
            assert_eq!(bot.bot().previous_bindings, previous);
            bot.end_process().await;
        })
        .await;
    }
}

// Contract: a bot that resumes, or moves to another program, is not a failed bot: its row
// looks like the first start, and a message sent meanwhile reaches the session when it is
// ready. Catches: an error in the row while nothing failed, a lost message, and a resume that
// fails without its reason in the row.
#[tokio::test]
async fn a_bot_that_resumes_shows_no_error_and_keeps_a_message() {
    bounded(async {
        let mut bot = Fixture::started().await;
        // TUIC restarts and has not reached the bot yet.
        bot.state.acp.shutdown_all().await;
        bot.state = Fixture::state_in(bot._scratch.path());
        assert_eq!(bot.row(), ("idle", None));

        let slow = |method: &str, params: Value, session: &str| {
            let mut steps = opens(method, params, session);
            steps.insert(1, json!({"step":"await_file","path":"open-now"}));
            steps
        };
        let submit = |text: &str| {
            let (state, id, text) = (bot.state.clone(), bot.id.clone(), text.to_owned());
            tokio::spawn(async move { BotRuntime::submit_bound(&state, id, text).await })
        };
        let opening = async |harness: &str| {
            let barrier = bot.folder(harness).join("waiting-for-offer");
            until(|| barrier.exists()).await;
        };

        let mut steps = slow("session/resume", json!({"sessionId":"ego-1"}), "ego-1");
        steps.extend(turn("ego-1", Some("Go on")));
        bot.next_process("ego", &steps);
        let sent = submit("Go on");
        opening("ego").await;
        assert_eq!(bot.row(), ("idle", None));
        bot.release("ego", "open-now");
        assert_eq!(sent.await.unwrap().unwrap().0.session_id, "ego-1");
        bot.settled("ego-1", 2).await;

        let mut steps = slow("session/new", bot.adapter(), "claude-1");
        steps.extend(turn("claude-1", None));
        steps.extend([
            takes_prompt("claude-1", Some("Write the notes")),
            inserts_prompt(2),
        ]);
        bot.next_process("claude", &steps);
        bot.save(bot.selected("claude")).await;
        opening("claude").await;
        assert_eq!(bot.row(), ("idle", None));
        let sent = submit("Write the notes");
        bot.release("claude", "open-now");
        assert_eq!(sent.await.unwrap().unwrap().0.session_id, "claude-1");
        // The carried text and the message.
        until(|| {
            let events = bot.events("claude-1");
            let accepted =
                |event: &&AcpClientEvent| matches!(event, AcpClientEvent::PromptAccepted { .. });
            events.iter().filter(accepted).count() == 2
        })
        .await;
        assert_eq!(bot.launch_failures(), Vec::<String>::new());

        bot.end_process().await;
        bot.next_process(
            "claude",
            &[
                json!({"step":"expect","method":"session/resume","capture":"open"}),
                json!({"step":"error","to":"open","message":"no such session"}),
            ],
        );
        assert!(bot.start().await.unwrap().is_err());
        let reason = "Claude did not start. The app log has the details.";
        assert_eq!(bot.row(), ("error", Some(reason.into())));
        assert_eq!(bot.launch_failures(), [reason]);
    })
    .await;
}

// Contract: the quit of TUIC ends the program of a bot, and the row shows no error for it; a
// program that ends by itself is an error. Catches: a red row in the last second before the
// window closes, and a stopped bot that looks idle.
#[tokio::test]
async fn only_a_program_that_ends_by_itself_is_an_error() {
    bounded(async {
        let bot = Fixture::started().await;
        bot.end_process().await;
        until(|| bot.row().0 == "error").await;
        assert_eq!(
            bot.row().1.as_deref(),
            Some("Bot session is unavailable; resume has not succeeded")
        );
    })
    .await;
    // Each fixture holds the configuration folder until it is dropped.
    bounded(async {
        let bot = Fixture::started().await;
        assert_eq!(bot.row(), ("idle", None));
        bot.state.acp.shutdown_all().await;
        assert!(bot.state.bots.live.contains_key(&bot.id));
        assert_eq!(bot.row(), ("idle", None));
    })
    .await;
}

// Contract: each bot starts with TUIC, also while another one waits for the user. Catches:
// one unanswered question that keeps the other bots stopped.
#[tokio::test]
async fn a_bot_that_waits_for_the_user_does_not_delay_the_other_bots() {
    bounded_with_minutes(async {
        let bot = Fixture::moved().await;
        bot.next_start_asks("ego-2", &[is_answered()]);
        let root = Fixture::program_folders(&bot.root.with_file_name("architect"));
        let mut definition = serde_json::to_value(bot.bot().definition).unwrap();
        definition["botType"] = json!("architect");
        definition["repositoryScope"] = json!("all_registered_read");
        definition["workingFolder"] = json!(root);
        definition["notesFolder"] = json!(root.join("notes"));
        definition["currentSessionBinding"] = Value::Null;
        // The ids are in the order of creation, and so are the starts.
        let id = bots::create_at(&bot.path, serde_json::from_value(definition).unwrap(), 2)
            .unwrap()
            .id;
        let other = Fixture {
            root,
            path: bot.path.clone(),
            state: bot.state.clone(),
            id,
            _config: Box::new(()),
            _scratch: tempfile::TempDir::new_in(crate::test_support::test_temp_root()).unwrap(),
        };
        other.expect_contract();
        other.next_process(
            "ego",
            &opens("session/new", json!({"cwd":other.root}), "architect-1"),
        );

        bots::runtime::spawn(&bot.state);
        let question = bot.question().await;
        until(|| bot.state.bots.live.contains_key(&other.id)).await;
        assert_eq!(other.live().session_id, "architect-1");
        assert_eq!(bot.question().await, question);
        bot.state.acp.shutdown_all().await;
    })
    .await;
}

// Contract: the start belongs to the bot, not to the client that asked for it, and handed
// work is not lost. Catches: a phone that locks its screen during the question and leaves a
// program without a bot, or a receipt whose work never reaches the bot.
#[tokio::test]
async fn a_client_that_goes_away_does_not_end_the_start() {
    for hand in [false, true] {
        bounded(async {
            let bot = Fixture::moved().await;
            let repository = bot.root.join("repository");
            std::fs::create_dir(&repository).unwrap();
            std::fs::write(
                crate::config::repository_file(),
                json!({"repos":{repository.to_str().unwrap():{}}}).to_string(),
            )
            .unwrap();
            // The contract names the registered repositories.
            bot.expect_contract();
            let mut steps = takes_over("ego-2");
            if hand {
                steps.extend([
                    takes_prompt("ego-2", None),
                    update("ego-2", "running"),
                    inserts_prompt(2),
                    update("ego-2", "idle"),
                ]);
            }
            bot.next_start_asks("ego-2", &steps);
            let (caller, state) = (CallerAuthority::LOCAL, State(bot.state.clone()));
            let request = if hand {
                let command = json!({"action":"hand","path":repository,"branch":"feat/x",
                    "target":format!("bot:{}", bot.id)});
                let command = axum::Json(serde_json::from_value(command).unwrap());
                tokio::spawn(bots::http_hand(caller, state, command))
            } else {
                tokio::spawn(bots::http_rotate(caller, state, UrlPath(bot.id.clone())))
            };
            let question = bot.question().await;
            request.abort();
            assert!(request.await.unwrap_err().is_cancelled());
            bot.trust(question).await;
            until(|| bot.live().session_id == "ego-2").await;
            bot.settled("ego-2", 1 + usize::from(hand)).await;
            let handed = bot.prompts("ego-2").split_off(1);
            assert_eq!(handed.len(), usize::from(hand));
            assert!(
                handed
                    .iter()
                    .all(|prompt| prompt.starts_with("Work on the referenced item.")),
                "{handed:?}"
            );
            bot.end_process().await;
        })
        .await;
    }
}
