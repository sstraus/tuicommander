use super::*;
use crate::acp::StdioBridge;
use crate::agent_health::Obligation;
use crate::bots::{Bot, BotInput, questions};
use axum::extract::{Path as UrlPath, State};

// `WorkflowRuntime::own_for_test`, which its test needs, exists only on unix.
#[cfg(unix)]
#[path = "bridge_identity.rs"]
mod bridge_identity;
#[path = "compact.rs"]
mod compact;
#[path = "fork.rs"]
mod fork;
#[path = "start_question.rs"]
mod start_question;

#[path = "model_settings.rs"]
mod model_settings;
#[path = "pending_resume.rs"]
mod pending_resume;
#[path = "permission_mode.rs"]
mod permission_mode;

struct Fixture {
    root: PathBuf,
    path: PathBuf,
    state: Arc<AppState>,
    id: String,
    /// Restores the configuration folder before the scratch folder goes away.
    _config: Box<dyn std::any::Any>,
    _scratch: tempfile::TempDir,
}

impl Fixture {
    /// An unpaused Orchestrator on ego that no process serves yet.
    fn new() -> Self {
        let scratch = tempfile::TempDir::new_in(crate::test_support::test_temp_root()).unwrap();
        let config = crate::config::set_config_dir_override(scratch.path().join("config"));
        let root = Self::program_folders(&scratch.path().join("bot"));
        let state = Self::state_in(scratch.path());
        let path = crate::db::path(crate::db::TUIC_DB);
        let id = bots::create_at(
            &path,
            serde_json::from_value(json!({
                "name":"orchestrator","botType":"orchestrator","harness":"ego",
                "runConfig":{"name":"fixture","command":fixture_agent(),"args":["acp"]},
                "repositoryScope":"all_registered_read_write","workingFolder":root,
                "notesFolder":root.join("notes"),"triggersPaused":false,
                "contractVersion":"fixture","currentSessionBinding":null
            }))
            .unwrap(),
            1,
        )
        .unwrap()
        .id;
        let fixture = Self {
            root,
            path,
            state,
            id,
            _config: Box::new(config),
            _scratch: scratch,
        };
        fixture.expect_contract();
        fixture
    }

    /// Creates `root` with the folder of each program.
    fn program_folders(root: &Path) -> PathBuf {
        for program in ["", "claude", "codex"] {
            let folder = root.join(program);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::copy(
                "tests/fixtures/acp/ego-0.4.23-v2-initialize.json",
                folder.join("initialize.json"),
            )
            .unwrap();
        }
        tuic_ipc::paths::canonical_path(root).unwrap()
    }

    /// ego receives the contract as an argument, which the fixture agent asserts.
    fn expect_contract(&self) {
        std::fs::write(
            self.root.join("expected-master-prompt.txt"),
            self.contract(),
        )
        .unwrap();
    }

    /// Saves another working folder, with the notes inside it. The programs selected from
    /// here on read their scenarios there.
    async fn move_to(&mut self, folder: &Path) {
        self.root = Self::program_folders(folder);
        let mut definition = self.bot().definition;
        definition.working_folder = self.root.display().to_string();
        definition.notes_folder = self.root.join("notes").display().to_string();
        self.save(definition).await;
        self.expect_contract();
    }

    /// What TUIC holds in memory after a start.
    fn state_in(scratch: &Path) -> Arc<AppState> {
        let state = Arc::new(crate::state::tests_support::make_test_app_state_in(scratch));
        let config_dir = crate::config::config_dir();
        state.acp.set_stdio_bridge(Some(Arc::new(move || {
            Some(StdioBridge {
                command: fixture_agent(),
                socket: None,
                config_dir: config_dir.clone(),
                app_instance: None,
            })
        })));
        state
    }

    fn bot(&self) -> Bot {
        bots::get_at(&self.path, &self.id).unwrap()
    }

    /// Each program reads its scenario from its own folder; ego uses the working folder.
    fn folder(&self, harness: &str) -> PathBuf {
        match harness {
            "ego" => self.root.clone(),
            adapter => self.root.join(adapter),
        }
    }

    /// What the Harness selector changes: program, executable and arguments.
    fn selected(&self, harness: &str) -> BotInput {
        let mut definition = self.bot().definition;
        definition.harness = harness.into();
        definition.run_config.args = if harness == "ego" {
            vec!["acp".into()]
        } else {
            vec![
                "acp".into(),
                "-C".into(),
                self.folder(harness).display().to_string(),
            ]
        };
        definition
    }

    /// The production save.
    async fn save(&self, definition: BotInput) {
        let saved = bots::http_update(
            State(self.state.clone()),
            UrlPath(self.id.clone()),
            axum::Json(definition),
        )
        .await;
        assert_eq!(saved.status(), 200);
    }

    /// The next process of `harness` serves `steps` after its handshake and refuses any
    /// other frame.
    fn next_process(&self, harness: &str, steps: &[Value]) {
        let mut all = vec![
            json!({"step":"expect_env","name":"TUIC_SESSION","value":self.id}),
            json!({"step":"expect","method":"initialize","capture":"init"}),
            json!({"step":"respond","to":"init","result_file":"initialize.json"}),
        ];
        all.extend_from_slice(steps);
        all.push(json!({"step":"expect","method":"session/list","capture":"hold"}));
        let lines: Vec<_> = all.iter().map(Value::to_string).collect();
        std::fs::write(
            self.folder(harness).join("scenario.jsonl"),
            lines.join("\n"),
        )
        .unwrap();
    }

    /// Lets the process of `harness` go past its `await_file` step.
    fn release(&self, harness: &str, barrier: &str) {
        std::fs::write(self.folder(harness).join(barrier), "").unwrap();
    }

    /// The contract text that every program must receive.
    fn contract(&self) -> String {
        let contract =
            bots::contracts::for_launch(&self.path, &crate::config::config_dir(), &self.id, None)
                .unwrap()
                .unwrap();
        contract.text + &bots::runtime::repositories_text().unwrap()
    }

    /// The `session/new` and `session/resume` parameters of an adapter.
    fn adapter(&self) -> Value {
        json!({"mcpServers":[{"name":"tuicommander"}],"systemPrompt":{
            "mode":"append","content":[{"type":"text","text":self.contract()}]
        }})
    }

    /// `adapter` for Codex, whose own configuration has a server named `tuicommander`.
    fn codex(&self) -> Value {
        let mut params = self.adapter();
        params["mcpServers"] = json!([{"name":"tuicommander_bot"}]);
        params
    }

    fn live(&self) -> bots::runtime::Live {
        self.state.bots.live.get(&self.id).unwrap().clone()
    }

    fn runs(&self, connection: AcpConnectionId) -> bool {
        self.state
            .acp
            .snapshot(connection)
            .unwrap()
            .settlement
            .is_none()
    }

    fn events(&self, session: &str) -> Vec<AcpClientEvent> {
        history::history_at(&self.path, &self.id, Some(1))
            .unwrap()
            .entries
            .into_iter()
            .filter(|entry| entry.session_id == session)
            .filter_map(|entry| match entry.content {
                history::HistoryContent::Event { event } => Some(event.event),
                _ => None,
            })
            .collect()
    }

    fn prompts(&self, session: &str) -> Vec<String> {
        self.events(session)
            .into_iter()
            .filter_map(|event| match event {
                AcpClientEvent::PromptSent { text } => Some(text),
                _ => None,
            })
            .collect()
    }

    async fn settled(&self, session: &str, turns: usize) {
        until(|| {
            self.events(session)
                .iter()
                .filter(|event| matches!(event, AcpClientEvent::TurnSettled { .. }))
                .count()
                == turns
        })
        .await;
    }

    async fn end_process(&self) {
        self.state
            .acp
            .kill(self.live().connection_id)
            .await
            .unwrap();
    }

    /// The bot runs on ego, in the session `ego-1` with one finished turn.
    async fn started() -> Self {
        let bot = Self::new();
        let mut steps = opens("session/new", bot_tools(), "ego-1");
        steps.extend(turn("ego-1", Some("Plan the release")));
        bot.next_process("ego", &steps);
        BotRuntime::submit_bound(&bot.state, bot.id.clone(), "Plan the release".into())
            .await
            .unwrap();
        bot.settled("ego-1", 1).await;
        bot
    }
}

fn bot_tools() -> Value {
    json!({"mcpServers":[{"name":"tuicommander"}]})
}

/// The test's own bound ends this wait.
async fn until(done: impl Fn() -> bool) {
    while !done() {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

async fn bounded(test: impl Future<Output = ()>) {
    tokio::time::timeout(std::time::Duration::from_secs(60), test)
        .await
        .expect("program change harness must finish");
}

fn opens(method: &str, params: Value, session: &str) -> Vec<Value> {
    vec![
        json!({"step":"expect","method":method,"capture":"open","params":params}),
        json!({"step":"respond","to":"open","result":{"sessionId":session}}),
    ]
}

fn update(session: &str, name: &str) -> Value {
    let recorded: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/acp/ego-0.5.2-bot-reply.json"
    ))
    .unwrap();
    json!({"step":"notify","method":"session/update","params":{"sessionId":session,"update":recorded[name]}})
}

fn chunk(session: &str, text: &str) -> Value {
    json!({"step":"notify","method":"session/update","params":{"sessionId":session,"update":{
        "sessionUpdate":"agent_message_chunk","messageId":"01a262c0-151e-74a4-9df3-7de50617368e",
        "content":{"type":"text","text":text}
    }}})
}

fn takes_prompt(session: &str, prompt: Option<&str>) -> Value {
    let mut params = json!({ "sessionId": session });
    if let Some(text) = prompt {
        params["prompt"] = json!([{"type":"text","text":text}]);
    }
    json!({"step":"expect","method":"session/prompt","capture":"turn","params":params})
}

/// `message` tells a new prompt from a retry, which the agent answers with the same id.
fn inserts_prompt(message: u8) -> Value {
    json!({"step":"respond","to":"turn","result":{"messageId":format!("01a262c0-0cf4-7129-b5a9-5533ddd048{message:02x}")}})
}

fn turn(session: &str, prompt: Option<&str>) -> Vec<Value> {
    vec![
        takes_prompt(session, prompt),
        update(session, "running"),
        inserts_prompt(1),
        update(session, "reply"),
        update(session, "idle"),
    ]
}

/// The carried text of a rotation: `lines` of conversation, then the open ticket.
fn carried(lines: &[&str], ticket: Option<&str>) -> String {
    let mut text = format!(
        "Recent conversation text only ({} UTF-8 bytes); older entries remain in the bot history.\n{}",
        lines.iter().map(|line| line.len()).sum::<usize>(),
        lines.join("\n")
    );
    if let Some(ticket) = ticket {
        text.push_str(&format!("\nUnanswered question tickets (settle only after the user answers):\nTicket {ticket}: Ship on Friday?"));
    }
    text
}

fn memory(carried: &str) -> String {
    format!("Session rotation. Carried conversation context, not a new task:\n{carried}")
}

// Contract: a saved program change is a session rotation, now or at the next TUIC start.
// Catches: a change that needs a restart, a last reply that the history had not read yet,
// a lost ticket or interruption notice, and a session that is resumed by a program that
// does not own it.
#[tokio::test]
async fn program_change_rotates_an_idle_bot_without_a_restart() {
    bounded(async {
        let mut bot = Fixture::new();
        let state = &bot.state;
        let mut steps = opens("session/new", bot_tools(), "ego-1");
        steps.extend([
            takes_prompt("ego-1", Some("Plan the release")),
            update("ego-1", "running"),
            inserts_prompt(1),
        ]);
        steps.extend((0..300).map(|_| chunk("ego-1", "a")));
        steps.extend([chunk("ego-1", " END"), update("ego-1", "idle")]);
        bot.next_process("ego", &steps);
        let submitted = BotRuntime::submit_bound(state, bot.id.clone(), "Plan the release".into());
        let first = submitted.await.unwrap().0.connection_id;
        let ticket =
            questions::request_with_options_at(&bot.path, &bot.id, "Ship on Friday?", &[], 5)
                .unwrap();

        // Nothing but the save starts Claude.
        let reply = format!("Bot: {} END", "a".repeat(300));
        let text = carried(&["User: Plan the release", &reply], Some(&ticket.id));
        let mut steps = opens("session/new", bot.adapter(), "claude-1");
        steps.extend(turn("claude-1", Some(&memory(&text))));
        bot.next_process("claude", &steps);
        // The turn has ended, but the history is still reading its reply.
        until(|| {
            let attachments = state.acp.snapshot(first).unwrap().attachments;
            attachments.iter().any(|attachment| attachment.at_rest())
        })
        .await;
        bot.save(bot.selected("claude")).await;
        bot.settled("claude-1", 1).await;
        assert!(!bot.runs(first));
        assert_eq!(bot.live().session_id, "claude-1");
        let dividers: Vec<_> = history::history_at(&bot.path, &bot.id, Some(1))
            .unwrap()
            .entries
            .into_iter()
            .filter_map(|entry| match entry.content {
                history::HistoryContent::Rotation { previous_session, carried, .. } => {
                    Some((entry.session_id, previous_session, carried))
                }
                _ => None,
            })
            .collect();
        assert_eq!(dividers, [("claude-1".to_string(), "ego-1".to_string(), text)]);
        assert_eq!(questions::get_at(&bot.path, &ticket.id).unwrap().answer, None);

        // TUIC stops before the change and restarts with an unreported worker.
        // A quit refuses every later start. Without it, a late background check of the old
        // run starts Codex, and the rotation below is then a second one.
        state.acp.shutdown_all().await;
        bots::update_at(&bot.path, &bot.id, bot.selected("codex"), 10).unwrap();
        bot.state = Fixture::state_in(bot._scratch.path());
        let state = &bot.state;
        state.child_obligations.insert("worker".into(), Obligation::open("task"));
        state.session_maps.session_parent.insert("worker".into(), bot.id.clone());
        let mut steps = opens("session/new", bot.codex(), "codex-1");
        steps.extend(turn("codex-1", None));
        bot.next_process("codex", &steps);
        // The change is the rotation: Codex refuses a second session.
        let rotated = BotRuntime::rotate(state, bot.id.clone()).await.unwrap();
        assert_eq!(rotated.session_id, "codex-1");
        bot.settled("codex-1", 1).await;
        let notices = history::interruptions_at(&bot.path).unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(
            notices[0].3,
            "Worker worker: not running when TUIC started, result unknown. No work has been resumed."
        );

        // A paused bot changes when it is resumed, not when someone reads its session. The
        // first ego session is never resumed.
        let mut steps = opens("session/new", bot_tools(), "ego-2");
        steps.extend(turn("ego-2", None));
        bot.next_process("ego", &steps);
        BotRuntime::pause(state, bot.id.clone(), true).await.unwrap();
        bot.save(bot.selected("ego")).await;
        let read = || BotRuntime::session(state, bot.id.clone());
        assert_eq!(read().await.unwrap().session_id, "codex-1");
        bot.end_process().await;
        assert_eq!(
            read().await.err().unwrap().to_string(),
            "the saved program or working folder of this bot has not started yet; resume the bot if it is paused, then send it work or rotate its session"
        );
        BotRuntime::pause(state, bot.id.clone(), false).await.unwrap();
        bot.settled("ego-2", 1).await;
        let saved = bot.bot();
        assert_eq!(bots::list_at(&bot.path, true).unwrap().len(), 1);
        assert_eq!(saved.previous_bindings, ["ego-1", "claude-1", "codex-1"]);
        assert_eq!(questions::get_at(&bot.path, &ticket.id).unwrap().answer, None);
        assert_eq!(history::interruptions_at(&bot.path).unwrap().len(), 1);
        bot.end_process().await;
    })
    .await;
}

// Contract: a session belongs to the folder it was created in. A saved working folder waits
// for the next process start, which then rotates into the new folder, with every program.
// Catches: a session resumed in another folder, which the agent refuses at every start, a
// save that ends the running process, a rotation at each later start, a failed start that
// forgets the folder of the session, and a paused bot that rotates because someone reads it.
#[tokio::test]
async fn working_folder_change_rotates_the_bot_at_its_next_start() {
    bounded(async {
        let mut bot = Fixture::started().await;
        let first = bot.root.clone();
        let second = first.with_file_name("second");
        let running = bot.live().connection_id;
        bot.move_to(&second).await;
        let second = bot.root.clone();
        assert!(bot.runs(running));
        assert_eq!(bot.live().session_id, "ego-1");

        bot.state.acp.shutdown_all().await;
        bot.state = Fixture::state_in(bot._scratch.path());
        let mut steps = opens("session/new", json!({"cwd":second}), "ego-2");
        steps.extend(turn("ego-2", None));
        bot.next_process("ego", &steps);
        let live = BotRuntime::ensure(&bot.state, bot.id.clone()).await.unwrap();
        assert_eq!(live.session_id, "ego-2");
        bot.settled("ego-2", 1).await;
        let prompts = bot.prompts("ego-2");
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].contains("\nUser: Plan the release\n"), "{}", prompts[0]);
        assert_eq!(bot.bot().previous_bindings, ["ego-1"]);
        bot.end_process().await;

        // A start that fails in another folder leaves the session to its own folder.
        bot.move_to(&first).await;
        bot.next_process(
            "ego",
            &[
                json!({"step":"expect","method":"session/new","capture":"open","params":{"cwd":first}}),
                json!({"step":"error","to":"open","message":"not now"}),
            ],
        );
        assert!(BotRuntime::ensure(&bot.state, bot.id.clone()).await.is_err());
        bot.move_to(&second).await;
        let resumed = json!({"sessionId":"ego-2","cwd":second});
        bot.next_process("ego", &opens("session/resume", resumed, "ego-2"));
        let live = BotRuntime::ensure(&bot.state, bot.id.clone()).await.unwrap();
        assert_eq!(live.session_id, "ego-2");
        bot.end_process().await;

        bot.move_to(&first).await;
        BotRuntime::pause(&bot.state, bot.id.clone(), true).await.unwrap();
        let mut steps = opens("session/new", json!({"cwd":first}), "ego-3");
        steps.extend(turn("ego-3", None));
        bot.next_process("ego", &steps);
        assert_eq!(
            BotRuntime::session(&bot.state, bot.id.clone()).await.err().unwrap().to_string(),
            "the saved program or working folder of this bot has not started yet; resume the bot if it is paused, then send it work or rotate its session"
        );
        BotRuntime::pause(&bot.state, bot.id.clone(), false).await.unwrap();
        BotRuntime::ensure(&bot.state, bot.id.clone()).await.unwrap();
        bot.settled("ego-3", 1).await;

        let mut steps = opens("session/new", bot.adapter(), "claude-1");
        steps.extend(turn("claude-1", None));
        bot.next_process("claude", &steps);
        bot.save(bot.selected("claude")).await;
        bot.settled("claude-1", 1).await;
        bot.end_process().await;
        // Claude reads its scenario from a fixed folder, so only the setting moves.
        let mut moved = bot.bot().definition;
        moved.working_folder = second.display().to_string();
        bot.save(moved).await;
        let mut steps = opens("session/new", json!({"cwd":second}), "claude-2");
        steps.extend(turn("claude-2", None));
        bot.next_process("claude", &steps);
        BotRuntime::ensure(&bot.state, bot.id.clone()).await.unwrap();
        bot.settled("claude-2", 1).await;
        assert_eq!(
            bot.bot().previous_bindings,
            ["ego-1", "ego-2", "ego-3", "claude-1"]
        );
        bot.end_process().await;
    })
    .await;
}

// Contract: a bot without a session has none to protect, so a reader starts it. Catches: a
// reader that is refused because the folder changed after a first start that failed.
#[tokio::test]
async fn reader_starts_a_bot_that_has_no_session_yet() {
    bounded(async {
        let mut bot = Fixture::new();
        bot.next_process(
            "ego",
            &[
                json!({"step":"expect","method":"session/new","capture":"open"}),
                json!({"step":"error","to":"open","message":"not now"}),
            ],
        );
        assert!(
            BotRuntime::ensure(&bot.state, bot.id.clone())
                .await
                .is_err()
        );
        let second = bot.root.with_file_name("second");
        bot.move_to(&second).await;
        let steps = opens("session/new", json!({"cwd":bot.root}), "ego-1");
        bot.next_process("ego", &steps);
        let live = BotRuntime::session(&bot.state, bot.id.clone())
            .await
            .unwrap();
        assert_eq!(live.session_id, "ego-1");
        bot.end_process().await;
    })
    .await;
}

// Contract: a manual rotation of a bot without a process opens one new session and needs no
// resume. Catches: a rotation that resumes the replaced session in the new folder, and one
// that rotates twice, once at the start and once for the request.
#[tokio::test]
async fn manual_rotation_after_a_working_folder_change_opens_one_session() {
    bounded(async {
        let mut bot = Fixture::started().await;
        bot.end_process().await;
        let second = bot.root.with_file_name("second");
        bot.move_to(&second).await;
        let mut steps = opens("session/new", json!({"cwd":bot.root}), "ego-2");
        steps.extend(turn("ego-2", None));
        bot.next_process("ego", &steps);
        let live = BotRuntime::rotate(&bot.state, bot.id.clone())
            .await
            .unwrap();
        assert_eq!(live.session_id, "ego-2");
        bot.settled("ego-2", 1).await;
        assert_eq!(bot.bot().previous_bindings, ["ego-1"]);
        bot.end_process().await;
    })
    .await;
}

// Contract: a bot whose session is refused at every start comes back with a manual rotation.
// Catches: a bot that an earlier version left in this state, with a launch snapshot that has
// only the new folder, and that nothing but a deletion ends.
#[tokio::test]
async fn manual_rotation_frees_a_bot_whose_session_is_refused() {
    bounded(async {
        let mut bot = Fixture::started().await;
        bot.end_process().await;
        let second = bot.root.with_file_name("second");
        bot.move_to(&second).await;
        rusqlite::Connection::open(&bot.path)
            .unwrap()
            .execute(
                "UPDATE bot_runtime SET launch_json=json_set(launch_json,'$.root',?2),launch_stale=0 WHERE bot_id=?1",
                [&bot.id, &bot.root.display().to_string()],
            )
            .unwrap();
        bot.next_process(
            "ego",
            &[
                json!({"step":"expect","method":"session/resume","capture":"open","params":{"sessionId":"ego-1"}}),
                json!({"step":"error","to":"open","message":"session belongs to another folder"}),
            ],
        );
        assert!(BotRuntime::ensure(&bot.state, bot.id.clone()).await.is_err());
        assert_eq!(bots::runtime::refusals_at(&bot.path).unwrap().len(), 1);

        let mut steps = opens("session/new", json!({"cwd":bot.root}), "ego-2");
        steps.extend(turn("ego-2", None));
        bot.next_process("ego", &steps);
        let live = BotRuntime::rotate(&bot.state, bot.id.clone()).await.unwrap();
        assert_eq!(live.session_id, "ego-2");
        bot.settled("ego-2", 1).await;
        let prompts = bot.prompts("ego-2");
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].contains("\nUser: Plan the release\n"), "{}", prompts[0]);
        assert_eq!(bot.bot().previous_bindings, ["ego-1"]);
        assert_eq!(bots::runtime::refusals_at(&bot.path).unwrap().len(), 0);
        bot.end_process().await;
    })
    .await;
}

/// The end of a turn that ego cut with an unknown result.
fn cut(session: &str) -> Value {
    let mut idle = update(session, "idle");
    idle["params"]["update"]["stopReason"] = json!("error");
    idle["params"]["update"]["error"] =
        json!({"code":1020,"message":"unknown","data":{"kind":"uncertain"}});
    idle
}

// Contract: after a cut turn with an unknown result the bot moves to one new session by
// itself, learns what was cut and is woken for its unread mail. Catches: a bot that refuses
// every mail and message until a manual rotation, a cut request that runs again, and one new
// session after another when the program cuts every turn.
#[tokio::test]
async fn a_cut_turn_moves_the_bot_to_one_new_session() {
    bounded(async {
        let bot = Fixture::new();
        let state = &bot.state;
        state.acp.set_mcp_host(Arc::new(AcpMcpHost::new(state)));
        let mut steps = opens("session/new", bot_tools(), "ego-1");
        steps.extend([
            takes_prompt("ego-1", Some("Delete the old tags")),
            update("ego-1", "running"),
            inserts_prompt(1),
            json!({"step":"await_file","path":"cut-1"}),
            cut("ego-1"),
        ]);
        bot.next_process("ego", &steps);
        BotRuntime::submit_bound(state, bot.id.clone(), "Delete the old tags".into())
            .await
            .unwrap();
        // Nobody reads it, so each new session is woken for it.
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

        let mut steps = opens("session/new", bot_tools(), "ego-2");
        steps.extend(turn("ego-2", None));
        steps.extend(turn("ego-2", Some(crate::pty::PEER_MAIL_WAKE)));
        steps.extend([
            takes_prompt("ego-2", Some("Go on")),
            update("ego-2", "running"),
            inserts_prompt(2),
            json!({"step":"await_file","path":"cut-2"}),
            cut("ego-2"),
        ]);
        bot.next_process("ego", &steps);
        bot.release("ego", "cut-1");
        bot.settled("ego-2", 2).await;
        assert_eq!(bot.bot().previous_bindings, ["ego-1"]);
        let unfinished = "\nThe last request did not finish: Delete the old tags\nPart of its work may already be done. Do not start, repeat or continue it. Tell the user that it did not finish, and wait for the user's answer. Read your unread mail first: work that has its result there is finished.";
        assert_eq!(
            bot.prompts("ego-2"),
            [
                memory(&format!(
                    "{}{unfinished}",
                    carried(&["User: Delete the old tags"], None)
                )),
                crate::pty::PEER_MAIL_WAKE.into()
            ]
        );
        assert_eq!(bots::runtime::refusals_at(&bot.path).unwrap().len(), 0);
        assert_eq!(history::interruptions_at(&bot.path).unwrap().len(), 0);

        // The session did its own work, so a later cut can be left as well. The program then
        // cuts the first own turn of the next session.
        BotRuntime::submit_bound(state, bot.id.clone(), "Go on".into())
            .await
            .unwrap();
        let mut steps = opens("session/new", bot_tools(), "ego-3");
        steps.extend(turn("ego-3", None));
        steps.extend([
            takes_prompt("ego-3", Some(crate::pty::PEER_MAIL_WAKE)),
            update("ego-3", "running"),
            inserts_prompt(3),
            cut("ego-3"),
        ]);
        bot.next_process("ego", &steps);
        bot.release("ego", "cut-2");
        until(|| {
            bot.events("ego-3")
                .iter()
                .any(|event| matches!(event, AcpClientEvent::TurnFailed { .. }))
        })
        .await;
        until(|| {
            let attachments = state
                .acp
                .snapshot(bot.live().connection_id)
                .unwrap()
                .attachments;
            attachments.iter().any(|attachment| attachment.at_rest())
        })
        .await;
        let live = BotRuntime::ensure(state, bot.id.clone()).await.unwrap();
        assert_eq!(live.session_id, "ego-3");
        assert_eq!(bot.bot().previous_bindings, ["ego-1", "ego-2"]);
        let notices = bots::runtime::refusals_at(&bot.path).unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(
            notices[0].2,
            "ego stopped twice in the middle of its work, and the result is unknown. This bot takes no messages or mail until you use Rotate session."
        );
        bot.end_process().await;
    })
    .await;
}

// Contract: a message of the user that ego refused because an earlier turn was cut never ran.
// The new session receives it once, as a task after the carried text. The cut request, and a
// message that can be a retry of it, stay context. Catches: a task that the user must send
// again, a cut request that runs twice, and a task that a later rotation sends again.
#[tokio::test]
async fn a_refused_message_is_the_first_task_of_the_new_session() {
    let interrupted = "Interrupted request: Delete the old tags. Work was interrupted when ego stopped; result unknown. No work has been resumed.";
    let unfinished = "The last request did not finish: Delete the old tags\nPart of its work may already be done. Do not start, repeat or continue it. Tell the user that it did not finish, and wait for the user's answer. Read your unread mail first: work that has its result there is finished.";
    for (message, runs) in [("Write the notes", true), ("Delete the old tags", false)] {
        bounded(async {
            let bot = Fixture::new();
            let state = &bot.state;
            let submit = |text: &str, key: &str| {
                BotRuntime::submit_request(
                    state,
                    bot.id.clone(),
                    text.into(),
                    None,
                    Some(key.into()),
                )
            };
            let mut steps = opens("session/new", bot_tools(), "ego-1");
            steps.extend([
                takes_prompt("ego-1", Some("Delete the old tags")),
                update("ego-1", "running"),
                inserts_prompt(1),
                json!({"step":"await_file","path":"end"}),
                json!({"step":"exit","code":1}),
            ]);
            bot.next_process("ego", &steps);
            submit("Delete the old tags", "key-1").await.unwrap();
            let cut = bot.live().connection_id;
            bot.release("ego", "end");
            until(|| !bot.runs(cut)).await;

            let mut resumed = bot_tools();
            resumed["sessionId"] = json!("ego-1");
            let mut steps = opens("session/resume", resumed, "ego-1");
            steps.extend([
                takes_prompt("ego-1", Some(message)),
                json!({"step":"await_file","path":"refuse"}),
                json!({"step":"error","to":"turn","code":1012,"message":"unknown","data":{"kind":"effect_uncertain"}}),
            ]);
            bot.next_process("ego", &steps);
            submit(message, "key-2").await.unwrap();

            let mut steps = opens("session/new", bot_tools(), "ego-2");
            steps.extend(turn("ego-2", None));
            if runs {
                steps.extend([
                    takes_prompt("ego-2", Some(message)),
                    update("ego-2", "running"),
                    inserts_prompt(2),
                    update("ego-2", "idle"),
                ]);
            }
            steps.extend(opens("session/new", bot_tools(), "ego-3"));
            steps.extend([
                json!({"step":"expect","method":"session/close","capture":"close","params":{"sessionId":"ego-2"}}),
                json!({"step":"respond","to":"close","result":{}}),
                takes_prompt("ego-3", None),
                update("ego-3", "running"),
                inserts_prompt(3),
                update("ego-3", "idle"),
            ]);
            bot.next_process("ego", &steps);
            bot.release("ego", "refuse");
            let accepted = if runs { 2 } else { 1 };
            until(|| {
                let events = bot.events("ego-2");
                let taken = |event: &&AcpClientEvent| matches!(event, AcpClientEvent::PromptAccepted { .. });
                events.iter().filter(taken).count() == accepted
            })
            .await;

            let cut_request = "User: Delete the old tags";
            let again = format!("User: {message}");
            let mut lines = vec![cut_request, interrupted];
            if !runs {
                lines.push(&again);
            }
            let first = memory(&format!("{}\n{unfinished}", carried(&lines, None)));
            let mut prompts = vec![first];
            prompts.extend(runs.then(|| message.to_owned()));
            assert_eq!(bot.prompts("ego-2"), prompts);

            // A later rotation carries the message once and does not send it again.
            until(|| {
                BotRuntime::at_rest(state, &bot.live())
            })
            .await;
            let live = BotRuntime::rotate(state, bot.id.clone()).await.unwrap();
            assert_eq!(live.session_id, "ego-3");
            bot.settled("ego-3", 1).await;
            let sent = bot.prompts("ego-3");
            assert_eq!(sent.len(), 1);
            // The possible retry is in the text next to the cut request.
            let times = if runs { 1 } else { 2 };
            assert_eq!(sent[0].matches(&format!("\n{again}")).count(), times, "{}", sent[0]);
            bot.state.acp.shutdown_all().await;
        })
        .await;
    }
}

// Contract: the same for a session that ego refuses to resume. Catches: a crash before the end
// of the cut turn was recorded, after which every start of the bot fails.
#[tokio::test]
async fn a_session_refused_after_a_cut_turn_is_replaced_at_the_start() {
    bounded(async {
        let bot = Fixture::started().await;
        bot.end_process().await;
        bot.next_process(
            "ego",
            &[
                json!({"step":"expect","method":"session/resume","capture":"open","params":{"sessionId":"ego-1"}}),
                json!({"step":"await_file","path":"refuse"}),
                json!({"step":"error","to":"open","code":1012,"message":"unknown","data":{"kind":"effect_uncertain"}}),
            ],
        );
        let (live, ()) = tokio::join!(BotRuntime::ensure(&bot.state, bot.id.clone()), async {
            let refusing = bot.root.join("waiting-for-offer");
            until(|| refusing.exists()).await;
            let mut steps = opens("session/new", bot_tools(), "ego-2");
            steps.extend(turn("ego-2", None));
            bot.next_process("ego", &steps);
            bot.release("ego", "refuse");
        });
        assert_eq!(live.unwrap().session_id, "ego-2");
        bot.settled("ego-2", 1).await;
        assert_eq!(bot.bot().previous_bindings, ["ego-1"]);
        assert_eq!(bots::runtime::refusals_at(&bot.path).unwrap().len(), 0);
        bot.end_process().await;
    })
    .await;
}

// Contract: the new program learns that the last request did not finish, and does not get it
// as work to do. Catches: a request that runs twice, once in each program. The first test
// covers a finished request, whose carried text has no such notice.
#[tokio::test]
async fn program_change_does_not_hand_over_an_interrupted_request_as_work() {
    bounded(async {
        let mut bot = Fixture::started().await;
        bot.end_process().await;
        let mut steps = opens("session/resume", json!({"sessionId":"ego-1"}), "ego-1");
        steps.extend([
            takes_prompt("ego-1", Some("Delete the old tags")),
            update("ego-1", "running"),
            inserts_prompt(2),
        ]);
        bot.next_process("ego", &steps);
        BotRuntime::submit_bound(&bot.state, bot.id.clone(), "Delete the old tags".into())
            .await
            .unwrap();
        until(|| {
            let events = bot.events("ego-1");
            events.iter().filter(|event| matches!(event, AcpClientEvent::TurnStarted)).count() == 2
        })
        .await;
        // The user saves another program and TUIC quits during the turn.
        bot.state.acp.shutdown_all().await;
        bots::update_at(&bot.path, &bot.id, bot.selected("claude"), 10).unwrap();
        bot.state = Fixture::state_in(bot._scratch.path());

        let mut steps = opens("session/new", bot.adapter(), "claude-1");
        steps.extend(turn("claude-1", None));
        bot.next_process("claude", &steps);
        BotRuntime::ensure(&bot.state, bot.id.clone()).await.unwrap();
        bot.settled("claude-1", 1).await;
        let prompts = bot.prompts("claude-1");
        assert_eq!(prompts.len(), 1);
        assert!(
            prompts[0].ends_with(
                "\nUser: Delete the old tags\nThe last request did not finish: Delete the old tags\nPart of its work may already be done. Do not start, repeat or continue it. Tell the user that it did not finish, and wait for the user's answer."
            ),
            "{}",
            prompts[0]
        );
        bot.end_process().await;
    })
    .await;
}

// Contract: each new session gets every fact of the conversation once, also what only the
// text of an earlier rotation held, and the page shows a carried text only in the divider.
// Catches: a carried text inside the next one, which grows at each rotation, a notice about
// unfinished work that the second rotation forgets, and the text again as a user message.
#[tokio::test]
async fn repeated_rotations_carry_each_fact_once() {
    bounded(async {
        // ego sends each prompt back as a user message, and so do the adapters.
        let echo = |session: &str, message: u8, text: &str| {
            json!({"step":"notify","method":"session/update","params":{"sessionId":session,"update":{
                "sessionUpdate":"user_message",
                "messageId":format!("01a262c0-0cf4-7129-b5a9-5533ddd048{message:02x}"),
                "content":[{"type":"text","text":text}]
            }}})
        };
        let echoed_turn = |session: &str, message: u8, text: &str, stop_reason: &str| {
            let mut idle = update(session, "idle");
            idle["params"]["update"]["stopReason"] = json!(stop_reason);
            vec![
                takes_prompt(session, Some(text)),
                update(session, "running"),
                inserts_prompt(message),
                echo(session, message, text),
                idle,
            ]
        };
        let bot = Fixture::new();
        let mut steps = opens("session/new", bot_tools(), "ego-1");
        steps.extend(echoed_turn("ego-1", 1, "Plan the release", "max_tokens"));
        bot.next_process("ego", &steps);
        BotRuntime::submit_bound(&bot.state, bot.id.clone(), "Plan the release".into())
            .await
            .unwrap();
        bot.settled("ego-1", 1).await;

        let notice = "The last request did not finish: Plan the release\nPart of its work may already be done. Do not start, repeat or continue it. Tell the user that it did not finish, and wait for the user's answer.";
        let first = format!("{}\n{notice}", carried(&["User: Plan the release"], None));
        let mut steps = opens("session/new", bot.adapter(), "claude-1");
        steps.extend(echoed_turn("claude-1", 2, &memory(&first), "end_turn"));
        steps.extend(echoed_turn("claude-1", 3, "Go on", "end_turn"));
        bot.next_process("claude", &steps);
        bot.save(bot.selected("claude")).await;
        bot.settled("claude-1", 1).await;
        BotRuntime::submit_bound(&bot.state, bot.id.clone(), "Go on".into())
            .await
            .unwrap();
        bot.settled("claude-1", 2).await;

        // Nothing is said in the Codex session, so the third text equals the second one.
        let later = carried(&["User: Plan the release", notice, "User: Go on"], None);
        let mut steps = opens("session/new", bot.codex(), "codex-1");
        steps.extend(echoed_turn("codex-1", 4, &memory(&later), "end_turn"));
        bot.next_process("codex", &steps);
        bot.save(bot.selected("codex")).await;
        bot.settled("codex-1", 1).await;
        let mut steps = opens("session/new", bot_tools(), "ego-2");
        steps.extend(echoed_turn("ego-2", 5, &memory(&later), "end_turn"));
        bot.next_process("ego", &steps);
        bot.save(bot.selected("ego")).await;
        bot.settled("ego-2", 1).await;

        let page = history::history_at(&bot.path, &bot.id, Some(1)).unwrap();
        let page = serde_json::to_value(page).unwrap();
        let mut dividers = Vec::new();
        let mut messages = Vec::new();
        for section in page["sections"].as_array().unwrap() {
            dividers.extend(section["divider"]["carried"].as_str());
            for item in section["items"].as_array().unwrap() {
                let update = &item["frame"]["event"]["update"];
                if update["sessionUpdate"] == "user_message" {
                    messages.extend(update["content"][0]["text"].as_str());
                }
            }
        }
        assert_eq!(dividers, [&first, &later, &later]);
        assert_eq!(messages, ["Plan the release", "Go on"]);
        bot.end_process().await;
    })
    .await;
}

// Contract: the carried text says where a request was cut, also when other turns followed.
// Catches: a new program that takes the cut request for open work and starts it again.
#[tokio::test]
async fn a_cut_request_is_carried_with_its_notice() {
    bounded(async {
        let bot = Fixture::new();
        let mut steps = opens("session/new", bot_tools(), "ego-1");
        steps.extend([
            takes_prompt("ego-1", Some("Write the notes")),
            update("ego-1", "running"),
            inserts_prompt(1),
            json!({"step":"await_file","path":"end"}),
            json!({"step":"exit","code":1}),
        ]);
        bot.next_process("ego", &steps);
        BotRuntime::submit(&bot.state, bot.id.clone(), "Write the notes".into())
            .await
            .unwrap();
        let cut = bot.live().connection_id;
        bot.release("ego", "end");
        until(|| !bot.runs(cut)).await;

        let mut resumed = bot_tools();
        resumed["sessionId"] = json!("ego-1");
        let mut steps = opens("session/resume", resumed, "ego-1");
        steps.extend([
            takes_prompt("ego-1", Some("What time is it?")),
            update("ego-1", "running"),
            inserts_prompt(2),
            update("ego-1", "idle"),
        ]);
        bot.next_process("ego", &steps);
        BotRuntime::submit_bound(&bot.state, bot.id.clone(), "What time is it?".into())
            .await
            .unwrap();
        bot.settled("ego-1", 1).await;

        let mut steps = opens("session/new", bot.adapter(), "claude-1");
        steps.extend(turn("claude-1", None));
        bot.next_process("claude", &steps);
        bot.save(bot.selected("claude")).await;
        bot.settled("claude-1", 1).await;
        assert_eq!(
            bot.prompts("claude-1"),
            [memory(&carried(
                &[
                    "User: Write the notes",
                    "Interrupted request: Write the notes. Work was interrupted when ego stopped; result unknown. No work has been resumed.",
                    "User: What time is it?",
                ],
                None
            ))]
        );
        bot.state.acp.shutdown_all().await;
    })
    .await;
}

// Contract: background work that the replaced session still lists after a normal end is
// unfinished work of the request that started it. Catches: a command that runs twice because
// the new program starts it again, a later question named in its place, a state without the
// list (codex-acp sends one after a failed poll) read as the end of the work, and a notice
// for work that ended or that the agent never reports.
#[tokio::test]
async fn program_change_names_the_request_whose_background_work_still_runs() {
    let command = json!([{"type":"terminal","terminalId":"toolu_1"}]);
    let state = |name: &str, background: &Value| {
        let mut step = update("ego-1", name);
        let fields = step["params"]["update"].as_object_mut().unwrap();
        fields.remove("background");
        if !background.is_null() {
            fields.insert("background".into(), background.clone());
        }
        step
    };
    let unfinished = "\nThe last request did not finish: Tag the release\nPart of its work may already be done. Do not start, repeat or continue it. Tell the user that it did not finish, and wait for the user's answer.";
    let (none, unknown) = (json!([]), Value::Null);
    // The lists of the first turn (running, idle) and of the second one, then the end of the
    // carried text.
    for (first, second, notice) in [
        ([&command, &command], [&command, &command], Some(unfinished)),
        ([&command, &command], [&unknown, &command], Some(unfinished)),
        ([&command, &command], [&command, &unknown], Some(unfinished)),
        ([&command, &command], [&command, &none], None),
        ([&unknown, &unknown], [&unknown, &unknown], None),
    ] {
        bounded(async {
            let bot = Fixture::new();
            let mut steps = opens("session/new", bot_tools(), "ego-1");
            steps.extend([
                takes_prompt("ego-1", Some("Tag the release")),
                state("running", &unknown),
                inserts_prompt(1),
                state("running", first[0]),
                state("idle", first[1]),
                takes_prompt("ego-1", Some("What time is it?")),
                state("running", second[0]),
                inserts_prompt(2),
                state("idle", second[1]),
            ]);
            bot.next_process("ego", &steps);
            for (turns, request) in [(1, "Tag the release"), (2, "What time is it?")] {
                BotRuntime::submit_bound(&bot.state, bot.id.clone(), request.into())
                    .await
                    .unwrap();
                bot.settled("ego-1", turns).await;
            }

            let mut steps = opens("session/new", bot.adapter(), "claude-1");
            steps.extend(turn("claude-1", None));
            bot.next_process("claude", &steps);
            bot.save(bot.selected("claude")).await;
            bot.settled("claude-1", 1).await;
            let text = carried(&["User: Tag the release", "User: What time is it?"], None);
            assert_eq!(
                bot.prompts("claude-1"),
                [memory(&format!("{text}{}", notice.unwrap_or_default()))]
            );
            // A late check of this bot must not start a process in the next round.
            bot.state.acp.shutdown_all().await;
        })
        .await;
    }
}

// Contract: the automatic rotation of a full session does not make the bot wait for the user
// because of background work, it only names the request; a rotation that the user starts does,
// and so does a turn that did not reach its normal end. Catches: a delivery that stops while
// nobody is present, a command that runs twice because the new session does not know that it
// still runs, and an interrupted request that the new session runs again.
#[tokio::test]
async fn only_a_rotation_by_the_user_waits_because_of_background_work() {
    let unfinished = "\nThe last request did not finish: Tag the release\nPart of its work may already be done. Do not start, repeat or continue it. Tell the user that it did not finish, and wait for the user's answer.";
    let running = "\nBackground work of an earlier request may still run: Tag the release\nCheck its effect before you start that work again.";
    let terminal = json!([{"type":"terminal","terminalId":"toolu_1"}]);
    for (automatic, stop_reason, background, notice) in [
        (false, "end_turn", &terminal, unfinished),
        (true, "end_turn", &terminal, running),
        (true, "end_turn", &json!([]), ""),
        (true, "max_tokens", &terminal, unfinished),
    ] {
        bounded(async {
            let bot = Fixture::new();
            let mut idle = update("ego-1", "idle");
            idle["params"]["update"]["background"] = background.clone();
            idle["params"]["update"]["stopReason"] = json!(stop_reason);
            let mut steps = opens("session/new", bot_tools(), "ego-1");
            steps.extend([
                takes_prompt("ego-1", Some("Tag the release")),
                update("ego-1", "running"),
                inserts_prompt(1),
                idle,
            ]);
            // The same process opens the second session and closes the first one.
            steps.extend(opens("session/new", bot_tools(), "ego-2"));
            steps.extend([
                json!({"step":"expect","method":"session/close","capture":"close","params":{"sessionId":"ego-1"}}),
                json!({"step":"respond","to":"close","result":{}}),
                takes_prompt("ego-2", None),
                update("ego-2", "running"),
                inserts_prompt(2),
                update("ego-2", "idle"),
            ]);
            bot.next_process("ego", &steps);
            BotRuntime::submit_bound(&bot.state, bot.id.clone(), "Tag the release".into())
                .await
                .unwrap();
            bot.settled("ego-1", 1).await;

            let live = if automatic {
                BotRuntime::rotate_full(&bot.state, bot.id.clone()).await
            } else {
                BotRuntime::rotate(&bot.state, bot.id.clone()).await
            };
            assert_eq!(live.unwrap().session_id, "ego-2");
            bot.settled("ego-2", 1).await;
            let text = carried(&["User: Tag the release"], None);
            assert_eq!(bot.prompts("ego-2"), [memory(&format!("{text}{notice}"))]);
            // A late check of this bot must not start a process in the next round.
            bot.state.acp.shutdown_all().await;
        })
        .await;
    }
}

// Contract: a bot on Codex gets TUIC's tools with the identity that TUIC issued, not
// through the bridge that names its own caller.
// Catches: an offered server that codex-acp drops for its name ("requires a bound live
// managed session"), a second set of TUIC tools from the user's Codex configuration, and
// a CODEX_CONFIG of the user that TUIC replaces.
#[tokio::test]
async fn codex_bot_gets_the_scoped_server_and_keeps_the_user_configuration() {
    bounded(async {
        let bot = Fixture::new();
        bot.state.acp.set_mcp_host(Arc::new(AcpMcpHost::new(&bot.state)));
        std::fs::copy(
            "tests/fixtures/acp/ego-0.4.25-v2-initialize.json",
            bot.folder("codex").join("initialize.json"),
        )
        .unwrap();
        let mut offered = bot.codex();
        offered["mcpServers"] =
            json!([{"type":"acp","name":"tuicommander_bot","serverId":"tuicommander"}]);
        let started = |own: Option<&str>, expected: &str, method: &str| {
            let mut definition = bot.selected("codex");
            definition.run_config.env =
                own.map(|own| ("CODEX_CONFIG".to_owned(), own.to_owned())).into_iter().collect();
            bots::update_at(&bot.path, &bot.id, definition, 10).unwrap();
            let mut steps = vec![json!({"step":"expect_env","name":"CODEX_CONFIG","value":expected})];
            steps.extend(opens(method, offered.clone(), "codex-1"));
            bot.next_process("codex", &steps);
            BotRuntime::ensure(&bot.state, bot.id.clone())
        };

        let live = started(
            None,
            r#"{"mcp_servers":{"tuicommander":{"command":"tuic-bridge","enabled":false}}}"#,
            "session/new",
        )
        .await
        .unwrap();
        assert_eq!(live.session_id, "codex-1");
        bot.end_process().await;

        // The user's own values stay; only the `tuicommander` server is TUIC's.
        let live = started(
            Some(
                r#"{"approval_policy":"on-request","mcp_servers":{"mine":{"command":"x"},"tuicommander":{"url":"http://127.0.0.1:1"}},"mcp_servers.tuicommander.enabled":true,"mcp_servers.tuicommander_x.command":"y"}"#,
            ),
            r#"{"approval_policy":"on-request","mcp_servers":{"mine":{"command":"x"},"tuicommander":{"command":"tuic-bridge","enabled":false}},"mcp_servers.tuicommander_x.command":"y"}"#,
            "session/resume",
        )
        .await
        .unwrap();
        assert_eq!(live.session_id, "codex-1");
        bot.end_process().await;

        // A value that Codex cannot read is reported, not dropped.
        let error = started(Some("model=o3"), "", "session/resume").await.err().unwrap().to_string();
        assert!(error.starts_with("CODEX_CONFIG is not a JSON object"), "{error}");
    })
    .await;
}

// Contract: a running turn delays the change, and no message is lost. Catches: a process
// ended during a turn, or before it takes in a message that reached it as the turn ended,
// a queued message that goes to the replaced session, a change that needs another message
// after the turn, and a retried message that delays the change for ever.
#[tokio::test]
async fn program_change_waits_for_the_turn_and_loses_no_message() {
    bounded(async {
        let bot = Fixture::new();
        let state = &bot.state;
        let mut steps = opens("session/new", bot_tools(), "ego-1");
        steps.extend([
            takes_prompt("ego-1", Some("Plan the release")),
            update("ego-1", "running"),
            inserts_prompt(1),
            takes_prompt("ego-1", Some("Also check the tests")),
            update("ego-1", "reply"),
            update("ego-1", "idle"),
            json!({"step":"await_file","path":"take-late-prompt"}),
            inserts_prompt(2),
            json!({"step":"await_file","path":"start-late-turn"}),
            update("ego-1", "running"),
            takes_prompt("ego-1", Some("Also check the tests")),
        ]);
        steps.extend([update("ego-1", "idle"), inserts_prompt(2)]);
        bot.next_process("ego", &steps);
        let text = carried(
            &[
                "User: Plan the release",
                "User: Also check the tests",
                "Bot: BOT_LIVE_ALPHA",
                "User: Also check the tests",
            ],
            None,
        );
        let mut steps = opens("session/new", bot.adapter(), "claude-1");
        steps.extend(turn("claude-1", Some(&memory(&text))));
        steps.extend(turn("claude-1", Some("Then write the notes")));
        bot.next_process("claude", &steps);

        let submit = |text: &str| BotRuntime::submit_bound(state, bot.id.clone(), text.into());
        let (first, _) = submit("Plan the release").await.unwrap();
        bot.save(bot.selected("claude")).await;
        assert_eq!(
            serde_json::to_value(bots::runtime::settings_state(state, &bot.bot()).unwrap())
                .unwrap()["pendingSettings"],
            json!(["agent", "arguments"])
        );
        // This submission takes the bot lock, so it also proves that the save did not move
        // a bot whose turn runs.
        assert_eq!(
            submit("Also check the tests").await.unwrap().0.session_id,
            "ego-1"
        );

        let answers = || {
            bot.events("ego-1")
                .iter()
                .filter(|event| matches!(event, AcpClientEvent::PromptAccepted { .. }))
                .count()
        };
        // The turn ended, but ego still has to answer the second message.
        bot.settled("ego-1", 1).await;
        assert_eq!(answers(), 1);
        assert_eq!(
            BotRuntime::ensure(state, bot.id.clone())
                .await
                .unwrap()
                .session_id,
            "ego-1"
        );
        // A new ego session would pass to Claude.
        assert_eq!(
            BotRuntime::rotate(state, bot.id.clone())
                .await
                .err()
                .unwrap()
                .to_string(),
            "wait for the bot turn to settle before rotation"
        );
        // ego took it in, but its turn has not started.
        bot.release("ego", "take-late-prompt");
        until(|| answers() == 2).await;
        assert_eq!(
            BotRuntime::ensure(state, bot.id.clone())
                .await
                .unwrap()
                .session_id,
            "ego-1"
        );
        assert!(bot.runs(first.connection_id));

        bot.release("ego", "start-late-turn");
        until(|| {
            let started = |event: &&AcpClientEvent| matches!(event, AcpClientEvent::TurnStarted);
            bot.events("ego-1").iter().filter(started).count() == 2
        })
        .await;
        submit("Also check the tests").await.unwrap();
        // Nothing but the end of the turn starts Claude.
        bot.settled("claude-1", 1).await;
        // What the chat queue does when the turn ends.
        assert_eq!(
            submit("Then write the notes").await.unwrap().0.session_id,
            "claude-1"
        );
        bot.settled("claude-1", 2).await;
        assert!(!bot.runs(first.connection_id));
        assert_eq!(
            bot.prompts("ego-1"),
            [
                "Plan the release",
                "Also check the tests",
                "Also check the tests"
            ]
        );
        assert_eq!(
            bot.prompts("claude-1"),
            [memory(&text), "Then write the notes".into()]
        );
        bot.end_process().await;
    })
    .await;
}

// Contract: a retry of an accepted message opens no turn, on an idle session, during a turn
// and before the turn of a queued message. Catches: a turn that no idle ends, so the bot
// stays busy for ever, and a retry that hides or doubles the turn of the original message.
#[tokio::test]
async fn a_retried_message_opens_no_turn() {
    bounded(async {
        let bot = Fixture::new();
        let state = &bot.state;
        let mut steps = opens("session/new", bot_tools(), "ego-1");
        steps.extend(turn("ego-1", Some("Plan the release")));
        steps.extend([
            takes_prompt("ego-1", Some("Plan the release")),
            inserts_prompt(1),
            takes_prompt("ego-1", Some("Write the notes")),
            update("ego-1", "running"),
            inserts_prompt(2),
            takes_prompt("ego-1", Some("Plan the release")),
            inserts_prompt(1),
            takes_prompt("ego-1", Some("Check the tests")),
            update("ego-1", "reply"),
            update("ego-1", "idle"),
            inserts_prompt(3),
            takes_prompt("ego-1", Some("Check the tests")),
            inserts_prompt(3),
            json!({"step":"await_file","path":"start-queued-turn"}),
            update("ego-1", "running"),
            update("ego-1", "reply"),
            update("ego-1", "idle"),
        ]);
        bot.next_process("ego", &steps);
        let submit = async |text: &str, key: &str| {
            let key = Some(key.to_owned());
            BotRuntime::submit_request(state, bot.id.clone(), text.into(), None, key)
                .await
                .unwrap()
                .1
        };
        let count = |wanted: fn(&AcpClientEvent) -> bool| {
            bot.events("ego-1")
                .iter()
                .filter(|event| wanted(event))
                .count()
        };
        let answers = || count(|event| matches!(event, AcpClientEvent::PromptAccepted { .. }));
        let started = || count(|event| matches!(event, AcpClientEvent::TurnStarted));
        let at_rest = || {
            let snapshot = state.acp.snapshot(bot.live().connection_id).unwrap();
            snapshot.attachments[0].at_rest()
        };

        let first = submit("Plan the release", "plan").await;
        bot.settled("ego-1", 1).await;
        let retried = submit("Plan the release", "plan").await;
        until(|| answers() == 2).await;
        // The agent has answered and sends nothing more until the next message.
        assert!(
            at_rest(),
            "a retry on an idle session leaves the bot at rest"
        );
        assert_eq!((retried, started()), (first, 1));

        // A new message starts its turn, and a retry during it changes nothing.
        let second = submit("Write the notes", "notes").await;
        assert_ne!(second, first);
        submit("Plan the release", "plan").await;
        submit("Check the tests", "tests").await;
        bot.settled("ego-1", 2).await;
        until(|| answers() == 5).await;
        submit("Check the tests", "tests").await;
        until(|| answers() == 6).await;
        assert_eq!(started(), 2);
        assert!(!at_rest(), "the turn of the queued message is still due");
        bot.release("ego", "start-queued-turn");
        bot.settled("ego-1", 3).await;
        assert_eq!(started(), 3);
        until(at_rest).await;
        bot.end_process().await;
    })
    .await;
}

// Contract: the agent remembers accepted messages across its restart, and so does the bot.
// Catches: a retry that leaves the resumed bot busy for ever, an acceptance that the history
// had not read yet when the process ended, a message that was never accepted and gets lost,
// and one that the agent saved before its answer was lost and that leaves the bot busy.
#[tokio::test]
async fn a_message_retried_after_a_process_restart_opens_no_turn() {
    bounded(async {
        let bot = Fixture::started().await;
        let state = &bot.state;
        bot.end_process().await;
        let submit = async |text: &str, key: &str| {
            let key = Some(key.to_owned());
            BotRuntime::submit_request(state, bot.id.clone(), text.into(), None, key)
                .await
                .unwrap()
                .1
        };
        let count = |wanted: fn(&AcpClientEvent) -> bool| {
            bot.events("ego-1")
                .iter()
                .filter(|event| wanted(event))
                .count()
        };
        let answers = || count(|event| matches!(event, AcpClientEvent::PromptAccepted { .. }));
        let started = || count(|event| matches!(event, AcpClientEvent::TurnStarted));
        let attachment = || {
            let snapshot = state.acp.snapshot(bot.live().connection_id).unwrap();
            snapshot.attachments[0].clone()
        };
        let mut resumed = bot_tools();
        resumed["sessionId"] = json!("ego-1");

        // The process ends during a turn: one message accepted, two without an answer.
        let mut steps = opens("session/resume", resumed.clone(), "ego-1");
        steps.extend([
            takes_prompt("ego-1", Some("Write the notes")),
            update("ego-1", "running"),
        ]);
        steps.extend((0..300).map(|_| chunk("ego-1", "a")));
        steps.extend([
            inserts_prompt(2),
            takes_prompt("ego-1", Some("Check the tests")),
            takes_prompt("ego-1", Some("Send the report")),
        ]);
        bot.next_process("ego", &steps);
        let notes = submit("Write the notes", "notes").await;
        submit("Check the tests", "tests").await;
        submit("Send the report", "report").await;
        // TUIC has the answer; whether the history has it too depends on the recorder.
        until(|| {
            let page = state
                .acp
                .page(bot.live().connection_id, 0, Some(1000), Some(1 << 20))
                .unwrap();
            page.events
                .iter()
                .any(|entry| matches!(entry.event, AcpClientEvent::PromptAccepted { .. }))
        })
        .await;
        bot.end_process().await;

        let mut steps = opens("session/resume", resumed, "ego-1");
        steps.extend([
            takes_prompt("ego-1", Some("Write the notes")),
            inserts_prompt(2),
            takes_prompt("ego-1", Some("Check the tests")),
            update("ego-1", "running"),
            inserts_prompt(3),
            update("ego-1", "reply"),
            update("ego-1", "idle"),
            // The agent had saved this one: the first id, no turn, and its idle state.
            takes_prompt("ego-1", Some("Send the report")),
            inserts_prompt(4),
            update("ego-1", "idle"),
        ]);
        bot.next_process("ego", &steps);
        let retried = submit("Write the notes", "notes").await;
        until(|| answers() == 3).await;
        // The agent has answered and sends nothing more until the next message.
        assert!(
            attachment().at_rest(),
            "a retry after a restart leaves the bot at rest"
        );
        assert_eq!((retried, started()), (notes, 2));

        let tests = submit("Check the tests", "tests").await;
        assert_ne!(tests, notes);
        bot.settled("ego-1", 2).await;
        // The answer to a prompt can be recorded after its turn ended.
        until(|| answers() == 4).await;
        assert_eq!(started(), 3);
        until(|| attachment().at_rest()).await;

        submit("Send the report", "report").await;
        bot.settled("ego-1", 3).await;
        until(|| answers() == 5).await;
        until(|| attachment().at_rest()).await;
        bot.end_process().await;
    })
    .await;
}

// Contract: a quit during a turn starts no program, keeps the saved one, and the next start
// reports the turn as interrupted. Catches: a bot that starts a process while TUIC quits, a
// quit taken for a program that does not start, and the cancel that the agent sends at its
// end taken for a cancel by the user, which hides the interruption notice.
#[tokio::test]
async fn a_quit_during_a_turn_keeps_the_saved_program_and_the_interruption_notice() {
    bounded(async {
        let bot = Fixture::started().await;
        let state = &bot.state;
        bot.end_process().await;
        let mut resumed = bot_tools();
        resumed["sessionId"] = json!("ego-1");
        let mut cancelled = update("ego-1", "idle");
        cancelled["params"]["update"]["stopReason"] = json!("cancelled");
        let mut steps = opens("session/resume", resumed, "ego-1");
        steps.extend([
            takes_prompt("ego-1", Some("Write the notes")),
            update("ego-1", "running"),
            inserts_prompt(2),
            json!({"step":"await_stdin_eof"}),
            cancelled,
            json!({"step":"exit","code":0}),
        ]);
        bot.next_process("ego", &steps);
        BotRuntime::submit(state, bot.id.clone(), "Write the notes".into())
            .await
            .unwrap();
        let accepted = |event: &AcpClientEvent| matches!(event, AcpClientEvent::PromptAccepted { .. });
        until(|| bot.events("ego-1").iter().filter(|event| accepted(event)).count() == 2).await;
        bot.save(bot.selected("codex")).await;
        let running = bot.live().connection_id;

        state.acp.shutdown_all().await;

        assert!(!bot.runs(running));
        assert_eq!(
            BotRuntime::ensure(state, bot.id.clone()).await.err().unwrap().to_string(),
            "TUICommander is quitting"
        );
        assert_eq!(state.acp.connection_ids().len(), 2, "only the two ego processes ran");
        assert_eq!(bot.bot().definition.harness, "codex");

        // What the next start records before it opens the session.
        history::interrupted_at(&bot.path, &bot.id, "TUIC", &[], 10).unwrap();
        let notices: Vec<_> = history::interruptions_at(&bot.path)
            .unwrap()
            .into_iter()
            .map(|notice| notice.3)
            .collect();
        assert_eq!(
            notices,
            ["Interrupted request: Write the notes. Work was interrupted when TUIC stopped; result unknown. No work has been resumed."]
        );
    })
    .await;
}

// Contract: when the program of a bot ends during a turn, the next start names the request
// once and does not send it again. Catches: a request that disappears without a word while
// TUIC runs, a second notice when the program ends again, and work that continues by itself.
#[tokio::test]
async fn a_program_that_ends_during_a_turn_names_the_interrupted_request_once() {
    for (harness, session, program) in [
        ("ego", "ego-1", "ego"),
        ("claude", "claude-1", "Claude"),
        ("codex", "codex-1", "Codex"),
    ] {
        bounded(async {
            let bot = Fixture::new();
            bots::update_at(&bot.path, &bot.id, bot.selected(harness), 10).unwrap();
            let params = match harness {
                "ego" => bot_tools(),
                "claude" => bot.adapter(),
                _ => bot.codex(),
            };
            let notices = || -> Vec<String> {
                let rows = history::interruptions_at(&bot.path).unwrap();
                rows.into_iter().map(|row| row.3).collect()
            };
            let mut steps = opens("session/new", params.clone(), session);
            steps.extend([
                takes_prompt(session, Some("Write the notes")),
                update(session, "running"),
                inserts_prompt(1),
                json!({"step":"await_file","path":"end"}),
                json!({"step":"exit","code":1}),
            ]);
            bot.next_process(harness, &steps);
            BotRuntime::submit(&bot.state, bot.id.clone(), "Write the notes".into())
                .await
                .unwrap();
            until(|| {
                let started = |event: &AcpClientEvent| matches!(event, AcpClientEvent::TurnStarted);
                bot.events(session).iter().any(started)
            })
            .await;
            let mut running = bot.live().connection_id;
            bot.release(harness, "end");
            until(|| !bot.runs(running)).await;

            let mut resumed = params;
            resumed["sessionId"] = json!(session);
            for ends_again in [true, false] {
                let mut steps = opens("session/resume", resumed.clone(), session);
                if ends_again {
                    steps.extend([
                        json!({"step":"await_file","path":"end-again"}),
                        json!({"step":"exit","code":1}),
                    ]);
                }
                bot.next_process(harness, &steps);
                running = BotRuntime::ensure(&bot.state, bot.id.clone())
                    .await
                    .unwrap()
                    .connection_id;
                assert_eq!(
                    notices(),
                    [format!("Interrupted request: Write the notes. Work was interrupted when {program} stopped; result unknown. No work has been resumed.")]
                );
                if ends_again {
                    bot.release(harness, "end-again");
                    until(|| !bot.runs(running)).await;
                }
            }
            assert_eq!(bot.prompts(session), ["Write the notes"], "{harness}");
            bot.state.acp.shutdown_all().await;
        })
        .await;
    }
}

// Contract: a history that cannot be written ends the bot process and the command of its
// turn. Catches: an agent that is killed, so its command stays alive with nobody to stop it.
#[cfg(unix)]
#[tokio::test]
async fn a_history_fault_lets_the_agent_stop_its_running_command() {
    bounded(async {
        let bot = Fixture::started().await;
        let state = &bot.state;
        bot.end_process().await;
        rusqlite::Connection::open(&bot.path)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER refuse_history BEFORE INSERT ON bot_history
                 WHEN NEW.entry_json LIKE '%unwritable reply%'
                 BEGIN SELECT RAISE(ABORT, 'refused by the test'); END",
            )
            .unwrap();
        let mut resumed = bot_tools();
        resumed["sessionId"] = json!("ego-1");
        let mut steps = opens("session/resume", resumed, "ego-1");
        steps.extend([
            takes_prompt("ego-1", Some("Run the command")),
            update("ego-1", "running"),
            inserts_prompt(2),
            json!({"step":"start_command"}),
            chunk("ego-1", "unwritable reply"),
            json!({"step":"await_stdin_eof"}),
            json!({"step":"stop_command"}),
            json!({"step":"exit","code":0}),
        ]);
        bot.next_process("ego", &steps);
        BotRuntime::submit(state, bot.id.clone(), "Run the command".into())
            .await
            .unwrap();
        let connection = bot.live().connection_id;
        until(|| !bot.runs(connection)).await;

        let command: libc::pid_t = std::fs::read_to_string(bot.root.join("command.pid"))
            .unwrap()
            .parse()
            .unwrap();
        // SAFETY: signal 0 only asks whether the process exists; SIGKILL goes to the
        // child of this test's own agent.
        let alive = unsafe { libc::kill(command, 0) } == 0;
        if alive {
            unsafe { libc::kill(command, libc::SIGKILL) };
        }
        assert!(!alive, "the command must end with the agent");
    })
    .await;
}

// Contract: a program that does not start costs neither the session nor its program.
// Catches: a bot left without a process, a retry loop on the failing program, a silent
// return, and a notice that disappears before the user acts on it.
#[tokio::test]
async fn program_change_returns_to_the_previous_program_when_the_new_one_does_not_start() {
    bounded(async {
        let bot = Fixture::started().await;
        let state = &bot.state;
        let first = bot.live().connection_id;
        let before = serde_json::to_value(bot.bot().definition).unwrap();
        let notice = || {
            bots::runtime::refusals_at(&bot.path).unwrap().into_iter().next().map(|row| row.2)
        };
        let returned = || {
            assert_eq!(serde_json::to_value(bot.bot().definition).unwrap(), before);
            assert_eq!(bot.live().session_id, "ego-1");
        };

        // A missing adapter does not even stop the running process.
        let mut missing = bot.selected("claude");
        missing.run_config.command = "tuic-missing-acp-adapter-fixture".into();
        bot.save(missing).await;
        until(|| notice().is_some()).await;
        assert_eq!(notice().unwrap(), "Claude did not start: tuic-missing-acp-adapter-fixture is not installed. Install it, or enter its full path in the bot settings. The bot continues with ego.");
        returned();
        assert!(bot.runs(first));

        // Codex starts but refuses a session, so ego has to start again.
        bot.next_process("codex", &[
            json!({"step":"expect","method":"session/new","capture":"open"}),
            json!({"step":"error","to":"open","code":-32000,"message":"sign in first"}),
        ]);
        let mut resumed = bot_tools();
        resumed["sessionId"] = json!("ego-1");
        let mut steps = opens("session/resume", resumed.clone(), "ego-1");
        steps.extend(turn("ego-1", Some("Go on")));
        bot.next_process("ego", &steps);
        bot.save(bot.selected("codex")).await;
        until(|| notice().is_some_and(|notice| notice.contains("signed in"))).await;
        returned();
        assert!(!bot.runs(first));
        let second = bot.live().connection_id;

        let row = || {
            let snapshots = state.acp.chat_snapshots();
            let bots = bots::list_at(&bot.path, false).unwrap();
            bots::sidebar::rows_at(&bot.path, &snapshots, &bots, vec![]).unwrap().remove(0).status
        };
        assert_eq!(row(), "error");

        // The bot works, does not try Codex again, and still shows why; only its row
        // returns to its true state.
        BotRuntime::submit_bound(state, bot.id.clone(), "Go on".into()).await.unwrap();
        bot.settled("ego-1", 2).await;
        assert_eq!(BotRuntime::ensure(state, bot.id.clone()).await.unwrap().connection_id, second);
        assert_eq!(notice().unwrap(), "Codex did not start: it is not signed in. Sign in to Codex, then select it again. The bot continues with ego.");
        assert_eq!(row(), "idle");
        assert_eq!(bot.bot().previous_bindings, Vec::<String>::new());

        // Claude opens a session, but refuses the first text.
        let mut steps = opens("session/new", bot.adapter(), "claude-1");
        steps.push(takes_prompt("claude-1", None));
        steps.push(json!({"step":"error","to":"turn","message":"Authentication required"}));
        bot.next_process("claude", &steps);
        bot.next_process("ego", &opens("session/resume", resumed.clone(), "ego-1"));
        bot.save(bot.selected("claude")).await;
        until(|| notice().is_some_and(|notice| notice.contains("Claude refused"))).await;
        returned();
        assert_eq!(notice().unwrap(), "Claude refused the conversation. The bot continues with ego.");

        // Codex opens a session and dies on the first text.
        let mut steps = opens("session/new", bot.codex(), "codex-1");
        steps.push(takes_prompt("codex-1", None));
        steps.push(json!({"step":"exit","code":1}));
        bot.next_process("codex", &steps);
        bot.next_process("ego", &opens("session/resume", resumed, "ego-1"));
        bot.save(bot.selected("codex")).await;
        // Less than the limit for the answer.
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            until(|| notice().is_some_and(|notice| notice.contains("Codex stopped"))),
        )
        .await
        .unwrap();
        returned();
        assert_eq!(notice().unwrap(), "Codex stopped before it took over the conversation. The bot continues with ego.");
        assert_eq!(bot.bot().previous_bindings, Vec::<String>::new());

        // The next save settles the notice.
        bot.save(bot.bot().definition).await;
        assert_eq!(notice(), None);
        bot.end_process().await;
    })
    .await;
}

// Contract: the last save selects the program. Catches: the return from a program that does
// not start, which overwrites what the user selected during that start.
#[tokio::test]
async fn program_change_keeps_a_newer_save_when_the_program_does_not_start() {
    bounded(async {
        let bot = Fixture::started().await;
        bot.next_process(
            "claude",
            &[
                json!({"step":"expect","method":"session/new","capture":"open"}),
                json!({"step":"await_file","path":"fail-now"}),
                json!({"step":"error","to":"open","message":"sign in first"}),
            ],
        );
        let mut steps = opens("session/new", bot.codex(), "codex-1");
        steps.extend(turn("codex-1", None));
        bot.next_process("codex", &steps);
        bot.save(bot.selected("claude")).await;
        let starting = bot.folder("claude").join("waiting-for-offer");
        until(|| starting.exists()).await;
        bot.save(bot.selected("codex")).await;
        bot.release("claude", "fail-now");
        bot.settled("codex-1", 1).await;
        assert_eq!(bot.bot().definition.harness, "codex");
        assert_eq!(bot.bot().previous_bindings, ["ego-1"]);
        bot.end_process().await;
    })
    .await;
}

// Contract: a saved change survives a quit. Catches: a quit that ends the new program while
// it starts and counts as a failure of that program, or that starts a process again.
#[tokio::test]
async fn program_change_survives_a_quit_during_the_start() {
    bounded(async {
        for session_opened in [false, true] {
            let mut bot = Fixture::started().await;
            let mut steps = if session_opened {
                let mut steps = opens("session/new", bot.adapter(), "claude-1");
                steps.push(takes_prompt("claude-1", None));
                steps
            } else {
                vec![json!({"step":"expect","method":"session/new","capture":"open"})]
            };
            steps.push(json!({"step":"await_file","path":"never"}));
            bot.next_process("claude", &steps);
            bot.save(bot.selected("claude")).await;
            let starting = bot.folder("claude").join("waiting-for-offer");
            until(|| starting.exists()).await;
            bot.state.acp.shutdown_all().await;
            // More work for the bot, after the start has ended.
            let refused = BotRuntime::ensure(&bot.state, bot.id.clone()).await;
            assert_eq!(
                refused.err().unwrap().to_string(),
                "TUICommander is quitting"
            );
            assert_eq!(bot.bot().definition.harness, "claude");
            assert_eq!(bots::runtime::refusals_at(&bot.path).unwrap().len(), 0);

            bot.state = Fixture::state_in(bot._scratch.path());
            let mut steps = opens("session/new", bot.adapter(), "claude-1");
            steps.extend(turn("claude-1", None));
            bot.next_process("claude", &steps);
            BotRuntime::ensure(&bot.state, bot.id.clone())
                .await
                .unwrap();
            bot.settled("claude-1", 1).await;
            assert_eq!(bot.bot().previous_bindings, ["ego-1"]);
            bot.end_process().await;
        }
    })
    .await;
}

// Contract: a running turn delays the change. Catches: a process that is ended for the
// change although a prompt by connection, which takes no bot lock, just started a turn.
#[tokio::test]
async fn program_change_spares_a_turn_that_starts_during_the_change() {
    bounded(async {
        let bot = Fixture::new();
        let state = &bot.state;
        let mut steps = opens("session/new", bot_tools(), "ego-1");
        steps.extend(turn("ego-1", None));
        steps.extend([
            takes_prompt("ego-1", Some("From the voice")),
            update("ego-1", "running"),
            inserts_prompt(2),
            json!({"step":"await_file","path":"end-turn"}),
            update("ego-1", "idle"),
        ]);
        bot.next_process("ego", &steps);
        let mut steps = opens("session/new", bot.adapter(), "claude-1");
        steps.extend(turn("claude-1", None));
        bot.next_process("claude", &steps);
        BotRuntime::submit_bound(state, bot.id.clone(), "Plan the release".into())
            .await
            .unwrap();
        bot.settled("ego-1", 1).await;
        let first = bot.live();
        bots::update_at(&bot.path, &bot.id, bot.selected("claude"), 5).unwrap();

        // The change passes its first check, then waits for this write to prepare the launch.
        let mut conn = rusqlite::Connection::open(&bot.path).unwrap();
        let write = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let change = tokio::spawn({
            let (state, id) = (Arc::clone(state), bot.id.clone());
            async move { BotRuntime::ensure(&state, id).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        state
            .acp
            .prompt(
                first.connection_id,
                first.session_id.clone().into(),
                serde_json::from_value(json!([{"type":"text","text":"From the voice"}])).unwrap(),
            )
            .await
            .unwrap();
        drop(write);
        assert_eq!(
            change.await.unwrap().unwrap().connection_id,
            first.connection_id
        );
        assert!(bot.runs(first.connection_id));
        assert_eq!(
            serde_json::to_value(bots::runtime::settings_state(state, &bot.bot()).unwrap())
                .unwrap()["pendingSettings"],
            json!(["agent", "arguments"])
        );
        bot.release("ego", "end-turn");
        bot.settled("claude-1", 1).await;
        assert_eq!(bot.prompts("ego-1").len(), 2);
        bot.end_process().await;
    })
    .await;
}

// Contract: workers go on and report to the same bot. Catches: a RESULT that arrives while
// no session exists and never wakes the new one, and a change that drops or interrupts a
// running worker.
#[tokio::test]
async fn program_change_gives_a_worker_result_to_the_new_session() {
    bounded(async {
        let bot = Fixture::started().await;
        let state = &bot.state;
        state.acp.set_mcp_host(Arc::new(AcpMcpHost::new(state)));
        state
            .child_obligations
            .insert("worker".into(), Obligation::open("task"));
        state
            .session_maps
            .session_parent
            .insert("worker".into(), bot.id.clone());

        let mut steps = vec![json!({"step":"await_file","path":"open-session"})];
        steps.extend(opens("session/new", bot.adapter(), "claude-1"));
        steps.extend(turn("claude-1", None));
        steps.extend(turn("claude-1", Some(crate::pty::PEER_MAIL_WAKE)));
        bot.next_process("claude", &steps);
        bot.save(bot.selected("claude")).await;
        let stopped = bot.folder("claude").join("waiting-for-offer");
        until(|| stopped.exists()).await;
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
        bot.release("claude", "open-session");
        bot.settled("claude-1", 2).await;
        assert_eq!(bot.prompts("claude-1")[1], crate::pty::PEER_MAIL_WAKE);
        assert_eq!(
            inbox_snapshot(state, Some(&bot.id))["messages"][0]["body"],
            "RESULT: done"
        );
        assert!(state.child_obligations.contains_key("worker"));
        assert_eq!(
            *state.session_maps.session_parent.get("worker").unwrap(),
            bot.id
        );
        assert_eq!(history::interruptions_at(&bot.path).unwrap().len(), 0);
        bot.end_process().await;
    })
    .await;
}

// Contract: a sender reaches a bot of every program by the name that the user sees.
// Catches: a Codex bot that is listed as ego, an address that only the id reaches, and an
// answer that says that nothing wakes a bot which then starts a turn.
#[tokio::test]
async fn mail_by_name_wakes_a_codex_bot_and_the_answer_says_so() {
    use crate::mcp_http::mcp_transport::local_peer_call;
    const SENDER: &str = "550e8400-e29b-41d4-a716-446655440b01";
    bounded(async {
        let bot = Fixture::started().await;
        let state = &bot.state;
        state.acp.set_mcp_host(Arc::new(AcpMcpHost::new(state)));
        let mut steps = opens("session/new", bot.codex(), "codex-1");
        steps.extend(turn("codex-1", None));
        steps.extend(turn("codex-1", Some(crate::pty::PEER_MAIL_WAKE)));
        bot.next_process("codex", &steps);
        let mut definition = bot.selected("codex");
        definition.name = "Release captain".into();
        bot.save(definition).await;
        bot.settled("codex-1", 1).await;
        // The stdio bridge of the adapter asserts the identity of the bot.
        refresh_mcp_session(state, "codex-bridge", false, Some(&bot.id));
        refresh_mcp_session(state, "sender", false, Some(SENDER));

        let listed = local_peer_call(
            state,
            &json!({"action":"list_peers","to":"Release captain"}),
            Some("sender"),
        )
        .await;
        let row = &listed["peers"][0];
        assert_eq!(row["tuic_session"], bot.id, "{listed}");
        assert_eq!(row["name"], "Release captain", "{listed}");
        assert_eq!(row["agent_type"], "codex", "{listed}");

        let mail = json!({"action":"send","to":"Release captain","message":"Tag the build"});
        let sent = local_peer_call(state, &mail, Some("sender")).await;
        assert_eq!(sent["delivered"], true, "{sent}");
        assert_eq!(
            sent["delivery_path"], "wake_notification_and_inbox",
            "{sent}"
        );
        assert_eq!(sent.get("warning"), None, "{sent}");
        bot.settled("codex-1", 2).await;
        assert_eq!(bot.prompts("codex-1")[1], crate::pty::PEER_MAIL_WAKE);
        assert_eq!(
            inbox_snapshot(state, Some(&bot.id))["messages"][0]["body"],
            "Tag the build"
        );

        // Nothing wakes a paused bot.
        BotRuntime::pause(state, bot.id.clone(), true)
            .await
            .unwrap();
        let held = local_peer_call(state, &mail, Some("sender")).await;
        assert_eq!(held["delivered"], false, "{held}");
        assert_eq!(held["delivery_path"], "inbox_only", "{held}");
        bot.end_process().await;
    })
    .await;
}

// Catches: a binding without a launch snapshot names no program, so the next start would
// resume it with the newly selected one.
#[test]
fn program_change_drops_a_binding_that_no_launch_owns() {
    let scratch = tempfile::TempDir::new_in(crate::test_support::test_temp_root()).unwrap();
    let path = scratch.path().join(crate::db::TUIC_DB);
    let bot = bots::create_at(
        &path,
        serde_json::from_value(json!({
            "name":"architect","botType":"architect","harness":"ego",
            "runConfig":{"name":"fixture","command":"ego","args":[]},
            "repositoryScope":"all_registered_read","notesFolder":scratch.path().join("notes"),
            "triggersPaused":true,"contractVersion":"fixture","currentSessionBinding":"imported"
        }))
        .unwrap(),
        1,
    )
    .unwrap();
    let mut definition = bot.definition;
    definition.harness = "codex".into();
    let saved = bots::update_at(&path, &bot.id, definition, 2).unwrap();
    assert_eq!(saved.definition.harness, "codex");
    assert_eq!(saved.definition.current_session_binding, None);
    assert_eq!(saved.previous_bindings, ["imported"]);
}

impl Fixture {
    fn agent(&self, session: &str, args: Value) -> Value {
        crate::mcp_http::mcp_transport_peer::handle_messaging(&self.state, &args, Some(session))
    }

    /// An agent that works in `project`, with its own MCP session.
    fn agent_in(&self, id: &str, project: &str, orchestrator: bool) {
        let registered = self.agent(
            id,
            json!({"action":"register","tuic_session":id,"path":project,"orchestrator":orchestrator}),
        );
        assert_eq!(registered["ok"], true, "{registered}");
    }

    /// The Architect bot, in a folder outside the project of the Orchestrator.
    fn architect(&self) -> String {
        bots::create_at(
            &self.path,
            serde_json::from_value(json!({
                "name":"architect","botType":"architect","harness":"ego",
                "runConfig":{"name":"fixture","command":fixture_agent(),"args":["acp"]},
                "repositoryScope":"all_registered_read","workingFolder":self.root,
                "notesFolder":self.root.join("notes"),"triggersPaused":false,
                "contractVersion":"fixture","currentSessionBinding":null
            }))
            .unwrap(),
            1,
        )
        .unwrap()
        .id
    }

    /// Who receives `to=orchestrator` from `caller`.
    fn coordinator(&self, caller: &str) -> Result<String, String> {
        crate::mcp_http::mcp_transport_peer::coordinator_of(&self.state, caller)
    }

    /// TUIC starts again: only the store is left, and the Architect connects again.
    async fn restart(&mut self, architect: &str) {
        self.state.acp.shutdown_all().await;
        self.state = Self::state_in(self._scratch.path());
        self.agent_in(architect, "/repo/architect", false);
    }
}

const NO_COORDINATOR: &str = "No registered orchestrator for this caller's project; coordinators in other projects cannot receive this mail";

impl Fixture {
    /// The Architect mails the Orchestrator; returns what the inbox of the bot has.
    fn mail_from(&self, architect: &str, message: &str) -> Vec<String> {
        let sent = self.agent(
            architect,
            json!({"action":"send","to":"orchestrator","message":message}),
        );
        assert!(sent.get("error").is_none(), "{sent}");
        self.inbox()
    }

    fn inbox(&self) -> Vec<String> {
        let messages = inbox_snapshot(&self.state, Some(&self.id));
        let messages = messages["messages"].as_array().unwrap();
        messages
            .iter()
            .map(|mail| mail["body"].as_str().unwrap().to_string())
            .collect()
    }
}

// Contract: the Architect reaches the Orchestrator bot after each kind of start, and the
// model never registers. Catches: mail that is refused when TUIC starts again, because a
// resumed or carried session does not register a second time.
#[tokio::test]
async fn orchestrator_bot_receives_mail_after_start_resume_and_rotation() {
    bounded(async {
        let mut bot = Fixture::started().await;
        let architect = bot.architect();
        bot.agent_in(&architect, "/repo/architect", false);
        assert_eq!(bot.mail_from(&architect, "after start"), ["after start"]);

        bot.restart(&architect).await;
        let resumed = json!({"sessionId":"ego-1"});
        bot.next_process("ego", &opens("session/resume", resumed, "ego-1"));
        BotRuntime::ensure(&bot.state, bot.id.clone())
            .await
            .unwrap();
        assert_eq!(bot.mail_from(&architect, "after resume"), ["after resume"]);

        bot.restart(&architect).await;
        let mut steps = opens("session/new", json!({"cwd":bot.root}), "ego-2");
        steps.extend(turn("ego-2", None));
        bot.next_process("ego", &steps);
        BotRuntime::rotate(&bot.state, bot.id.clone())
            .await
            .unwrap();
        bot.settled("ego-2", 1).await;
        assert_eq!(
            bot.mail_from(&architect, "after rotation"),
            ["after rotation"]
        );
        bot.end_process().await;
    })
    .await;
}

// Contract: the address follows the bot record and yields to the user's own coordinator.
// Catches: mail refused before the first start, an address of a paused or deleted bot, a
// takeover or an ambiguity in the project of another coordinator, and a bot that receives
// the mail of agents in other projects.
#[tokio::test]
async fn orchestrator_address_follows_the_bot_and_yields_to_another_coordinator() {
    const WORKER: &str = "550e8400-e29b-41d4-a716-446655440b01";
    const STRANGER: &str = "550e8400-e29b-41d4-a716-446655440b02";
    const COORDINATOR: &str = "550e8400-e29b-41d4-a716-446655440b03";
    bounded(async {
        let bot = Fixture::new();
        let architect = bot.architect();
        let project = bot.root.display().to_string();
        bot.agent_in(&architect, "/repo/architect", false);
        bot.agent_in(WORKER, &project, false);
        bot.agent_in(STRANGER, "/repo/other", false);

        assert_eq!(bot.mail_from(&architect, "plan ready"), ["plan ready"]);
        assert_eq!(bot.coordinator(WORKER), Ok(bot.id.clone()));
        assert_eq!(bot.coordinator(STRANGER), Err(NO_COORDINATOR.into()));

        // The same with a bot that registered for the orchestrator tools.
        for registered in [false, true] {
            bot.agent_in(&bot.id, &project, registered);
            bot.agent_in(COORDINATOR, &project, true);
            assert_eq!(bot.coordinator(WORKER), Ok(COORDINATOR.into()));
            assert_eq!(bot.coordinator(&architect), Ok(bot.id.clone()));
            bot.agent_in(COORDINATOR, "/repo/architect", true);
            assert_eq!(bot.coordinator(&architect), Ok(COORDINATOR.into()));
            bot.agent_in(COORDINATOR, "/repo/architect", false);

            BotRuntime::pause(&bot.state, bot.id.clone(), true)
                .await
                .unwrap();
            for caller in [architect.as_str(), WORKER] {
                assert_eq!(bot.coordinator(caller), Err(NO_COORDINATOR.into()));
            }
            assert_eq!(bot.inbox(), ["plan ready"]);
            BotRuntime::pause(&bot.state, bot.id.clone(), false)
                .await
                .unwrap();
            assert_eq!(bot.coordinator(&architect), Ok(bot.id.clone()));
        }
        BotRuntime::delete(&bot.state, bot.id.clone(), true)
            .await
            .unwrap();
        assert_eq!(bot.coordinator(&architect), Err(NO_COORDINATOR.into()));
    })
    .await;
}

// Contract: the address gives no right. Catches: a bot that receives orchestrator mail and
// thereby gets the actions of a registered coordinator.
#[tokio::test]
async fn orchestrator_mail_gives_an_unregistered_bot_no_orchestrator_action() {
    use crate::mcp_http::{caller_role, mcp_transport_peer::refresh_mcp_session};
    const SESSION: &str = "mcp-orchestrator-bot";
    bounded(async {
        let bot = Fixture::new();
        let architect = bot.architect();
        bot.agent_in(&architect, "/repo/architect", false);
        assert_eq!(bot.mail_from(&architect, "plan ready"), ["plan ready"]);
        // The bridge of the bot connects.
        refresh_mcp_session(&bot.state, SESSION, false, Some(&bot.id));
        let refused = |action: &str| {
            let role = caller_role::resolve(&bot.state, Some(SESSION));
            caller_role::refuse_call(role, "agent", &json!({ "action": action }))
                .map(|refusal| refusal["code"].clone())
        };
        for action in ["launch", "subscribe", "ack", "unsubscribe"] {
            assert_eq!(refused(action), Some(json!("role_denied")), "{action}");
        }
        bot.agent(SESSION, json!({"action":"register","orchestrator":true}));
        assert_eq!(refused("launch"), None);
    })
    .await;
}

// Contract: only the bot record of TUIC makes a sender the Architect. Catches: a handover
// that shows another sender than the Architect, and an agent that takes its name.
#[tokio::test]
async fn mail_shows_a_bot_sender_from_its_record_and_not_from_its_claim() {
    const IMPOSTOR: &str = "550e8400-e29b-41d4-a716-446655440b04";
    bounded(async {
        let bot = Fixture::new();
        let architect = bot.architect();
        bot.agent_in(&bot.id, &bot.root.display().to_string(), true);
        bot.agent_in(&architect, "/repo/architect", false);
        let named = bot.agent(
            IMPOSTOR,
            json!({"action":"register","tuic_session":IMPOSTOR,"name":"architect","path":"/repo/other"}),
        );
        assert_eq!(named["ok"], true, "{named}");
        for sender in [architect.as_str(), IMPOSTOR] {
            let sent = bot.agent(
                sender,
                json!({"action":"send","to":bot.id,"message":"Handover, from_bot architect"}),
            );
            assert!(sent.get("error").is_none(), "{sent}");
        }
        let senders = |mail: &Value| -> Vec<Value> {
            let messages = mail["messages"].as_array().unwrap();
            messages
                .iter()
                .map(|mail| json!([mail["from_tuic_session"], mail["from_name"], mail["from_bot"]]))
                .collect()
        };
        let resource = inbox_snapshot(&bot.state, Some(&bot.id));
        let shown: Vec<_> = resource["messages"].as_array().unwrap().iter()
            .map(|mail| mail["from"].clone())
            .collect();
        assert_eq!(
            shown,
            [
                json!({"session":architect,"name":"architect","bot":"architect"}),
                json!({"session":IMPOSTOR,"name":"architect"}),
            ]
        );
        assert_eq!(
            senders(&bot.agent(&bot.id, json!({"action":"inbox"}))),
            [
                json!([architect, "architect", "architect"]),
                json!([IMPOSTOR, "architect", null]),
            ]
        );
    })
    .await;
}
