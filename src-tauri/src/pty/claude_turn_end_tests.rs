// The end of a recorded Claude turn, from its hook frames to the status of the
// automation run that owns the terminal (#3814-5cfb). Provenance:
// `fixtures/agent_prompts/claude-2.1.358-background-subagent-3814.md`.

/// Receipts of one session: a prompt and the Stop with a running background
/// subagent, then the prompt with its result and the Stop with nothing left.
#[cfg(unix)]
fn recorded_subagent_receipts() -> Vec<serde_json::Value> {
    serde_json::from_str(include_str!(
        "../fixtures/claude_hooks_3814/background-subagent.json"
    ))
    .unwrap()
}

#[cfg(unix)]
struct OwnedRun {
    _dir: tempfile::TempDir,
    typed: Arc<std::sync::Mutex<Vec<u8>>>,
    _config: Box<dyn std::any::Any>,
    owner: crate::automations::store::RunOwner,
    run: String,
    project: String,
    state: Arc<AppState>,
    processor: ChunkProcessor,
    events: crate::app_event_bus::AppEventReceiver,
    now: u64,
}

#[cfg(unix)]
impl OwnedRun {
    const SID: &str = "owned-run";
    const PEER: &str = "claude-test-owner";

    fn new() -> Self {
        use crate::automations::run::{RunDetails, RunStatus, RunTrigger};
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let config: Box<dyn std::any::Any> = Box::new(crate::config::set_config_dir_override(
            dir.path().to_owned(),
        ));
        let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
            dir.path(),
        ));
        let project = dir.path().to_string_lossy().into_owned();
        let owner =
            crate::automations::store::RunOwner::acquire_at(&dir.path().join("runs.sqlite3"), 0)
                .unwrap();
        let definition = serde_json::from_value(serde_json::json!({
            "id": "turn-end", "name": "Turn end", "prompt": "count the files",
            "run_config": "claude", "repository": dir.path(),
            "workspace": {"mode": "existing"}, "cron": "0 9 * * *", "timezone": "UTC",
            "enabled": true, "grace_secs": 43200, "overlap": "skip",
            "max_duration_secs": 3600, "precheck": null, "close_on_finish": true
        }))
        .unwrap();
        let run = owner
            .store()
            .reserve(&definition, RunTrigger::Manual, 100)
            .unwrap()
            .unwrap()
            .id;
        let details = RunDetails {
            session_id: Some(Self::SID.into()),
            workspace: Some(project.clone()),
            ..Default::default()
        };
        owner
            .store()
            .transition(&run, RunStatus::Running, details, 200)
            .unwrap();
        let typed = insert_recording_session(&state, Self::SID);
        agent_session(&state, Self::SID, SHELL_IDLE);
        state
            .session_maps
            .session_states
            .get_mut(Self::SID)
            .unwrap()
            .hook_instrumented = true;
        state.grid.vt_log_buffers.insert(
            Self::SID.into(),
            Mutex::new(VtLogBuffer::new(30, 100, 1000)),
        );
        let mut output = crate::state::OutputRingBuffer::new(1024);
        output.write(b"ready");
        state
            .session_maps
            .output_buffers
            .insert(Self::SID.into(), Mutex::new(output));
        state.bind_live_pty(Self::PEER, Self::SID);
        let events = state.event_bus.subscribe();
        Self {
            _dir: dir,
            typed,
            _config: config,
            owner,
            run,
            project,
            state,
            processor: ChunkProcessor::new(None, Some(Self::PEER.into())),
            events,
            now: 0,
        }
    }

    fn apply_events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            crate::state::tests_support::apply_replay_event(&self.state, &event);
        }
    }

    /// One generated hook: its receipt, then its coarse state.
    fn hook(&mut self, receipt: &serde_json::Value, coarse: &str) {
        let silence = Arc::clone(
            &self
                .state
                .session_maps
                .silence_states
                .get(Self::SID)
                .unwrap(),
        );
        let frames = format!(
            "{}\x1b]7770;state={coarse}\x1b\\",
            claude_hook_frames(receipt)
        );
        self.processor
            .process_chunk(&frames, &silence, Self::SID, &self.state);
        self.apply_events();
    }

    /// `progress type=blocked`, as the MCP tool records and announces it.
    fn ask(&mut self, text: &str, question: Option<crate::progress::ProgressQuestion>) -> i64 {
        let entry = crate::progress::ProgressStore::open()
            .unwrap()
            .record_report(
                &self.project,
                &crate::progress::NewProgressEntry {
                    kind: crate::progress::ProgressKind::Blocked,
                    text: text.into(),
                    step: None,
                    agent_name: None,
                },
                Some(Self::SID),
                Some(Self::PEER),
                question,
            )
            .unwrap();
        self.state
            .emit_pty_event(crate::state::AppEvent::PtyParsed {
                session_id: Self::SID.into(),
                parsed: serde_json::json!({"type": "question", "prompt_text": text,
                    "confident": true, "source": "progress-blocked"})
                .into(),
            });
        self.apply_events();
        entry.id
    }

    /// The saved run after the terminal kept its state for 15 seconds.
    fn settled(&mut self) -> crate::automations::run::AutomationRun {
        for _ in 0..2 {
            crate::agent_health::report_stops(&self.state, self.now, &mut || Some(vec![]));
            self.now += 15_000;
        }
        crate::automations::completion::reconcile(
            self.owner.store(),
            &crate::automations::completion::NativeCompletion(&self.state),
            300,
        )
        .unwrap();
        self.owner.store().get(&self.run).unwrap()
    }

    fn question(&self) -> Option<String> {
        let session = self.state.session_state_with_shell(Self::SID)?;
        session.awaiting_input.then_some(session.question_text)?
    }

    /// One part of the user's keyboard input.
    fn keys(&mut self, keys: &str) {
        crate::mcp_http::session::apply_input_bookkeeping(&self.state, Self::SID, keys);
        self.apply_events();
    }
}

// Catches: a progress question disappears during work or a native dialog loses priority.
#[cfg(unix)]
#[tokio::test]
async fn declared_progress_question_stays_published_during_work_and_keeps_native_dialog_priority() {
    let receipts = recorded_subagent_receipts();
    let (prompt, stop) = (&receipts[2], &receipts[3]);
    let mut run = OwnedRun::new();
    run.hook(prompt, "prompt");
    crate::mcp_http::mcp_transport::report_progress(
        &run.state,
        Some(&run.project),
        crate::progress::ProgressReportInput {
            question: None,
            kind: crate::progress::ProgressKind::Blocked,
            text: "Choose a scope while I check the results.".into(),
            step: None,
        },
        Some("reporter".into()),
        Some("claude"),
        Some(OwnedRun::SID),
        None,
    )
    .unwrap();
    run.apply_events();
    let observe = |run: &OwnedRun| {
        let snapshot = run.state.session_state_with_shell(OwnedRun::SID).unwrap();
        let stage = run.state.agent_reports.view(
            &run.state,
            OwnedRun::SID,
            Some(OwnedRun::PEER),
            Some(&snapshot),
        );
        (
            snapshot.shell_state.clone(),
            snapshot.agent_state.clone(),
            snapshot.awaiting_input,
            stage.stage,
            snapshot.question_text.clone(),
            snapshot.activity,
            serde_json::to_value(&snapshot).unwrap().get("question_is_declared").cloned(),
        )
    };
    let busy = observe(&run);
    let needs_you_busy = crate::boss_attention::questions(run.state.clone())
        .await
        .unwrap();
    assert!(
        needs_you_busy
            .items
            .iter()
            .any(|item| item.detail == "Choose a scope while I check the results.")
    );
    run.hook(stop, "idle");
    let idle = observe(&run);
    // This is the native prompt receipt used by real automatic mail wakes, not a user answer.
    run.hook(prompt, "prompt");
    let resumed = observe(&run);
    crate::state::tests_support::apply_replay_event(&run.state, &crate::state::AppEvent::PtyParsed {
        session_id: OwnedRun::SID.into(),
        parsed: serde_json::json!({"type":"question","prompt_text":"Approve this tool?","confident":true}).into(),
    });
    let dialog = observe(&run);
    assert_eq!(
        vec![busy, idle, resumed, dialog],
        vec![
            (
                Some("busy".into()),
                Some("awaiting_input".into()),
                true,
                Some("waiting_on_boss".into()),
                Some("Choose a scope while I check the results.".into()),
                crate::state::SessionActivity::Question,
                Some(serde_json::json!(true))
            ),
            (
                Some("idle".into()),
                Some("awaiting_input".into()),
                true,
                Some("waiting_on_boss".into()),
                Some("Choose a scope while I check the results.".into()),
                crate::state::SessionActivity::Question,
                Some(serde_json::json!(true))
            ),
            (
                Some("busy".into()),
                Some("awaiting_input".into()),
                true,
                Some("waiting_on_boss".into()),
                Some("Choose a scope while I check the results.".into()),
                crate::state::SessionActivity::Question,
                Some(serde_json::json!(true))
            ),
            (
                Some("busy".into()),
                Some("awaiting_input".into()),
                true,
                Some("waiting_on_boss".into()),
                Some("Approve this tool?".into()),
                crate::state::SessionActivity::Question,
                None
            ),
        ]
    );
}

// Catches: the agent's own Stop hook clears the question that it just declared, so
// the run completes, its tab closes and nobody can answer; or the answered
// question keeps the run open after the next turn.
#[cfg(unix)]
#[test]
fn a_declared_question_keeps_the_run_open_until_its_answer() {
    use crate::automations::run::RunStatus;
    use crate::progress::{
        ProgressQuestion, ProgressReplyDelivery, ProgressReplyInput, ProgressStore,
    };
    let receipts = recorded_subagent_receipts();
    let (prompt, stop) = (&receipts[2], &receipts[3]);
    for question in [None, Some(ProgressQuestion::YesNo)] {
        let mut run = OwnedRun::new();
        run.hook(prompt, "prompt");
        let entry_id = run.ask("Which colour?", question);
        run.hook(stop, "idle");
        assert_eq!(run.settled().status, RunStatus::NeedsYou, "{question:?}");
        assert_eq!(run.question().as_deref(), Some("Which colour?"));
        assert!(run.state.session_maps.sessions.contains_key(OwnedRun::SID));

        if question.is_some() {
            let input = ProgressReplyInput {
                entry_id,
                request_id: "answer".into(),
                text: None,
                answer: Some(true),
            };
            ProgressStore::open()
                .unwrap()
                .reply(&run.project, &input, |_, _, _, _| {
                    Ok(ProgressReplyDelivery::Queued)
                })
                .unwrap();
            let read = run.state.push_agent_inbox(
                OwnedRun::PEER,
                crate::state::AgentMessage {
                    id: "answer".into(),
                    from_tuic_session: "user".into(),
                    from_name: "user".into(),
                    content: "Answer: Yes".into(),
                    timestamp: 1,
                    report: None,
                    delivered_via_channel: false,
                },
            );
            run.state
                .agent_read_cursor
                .insert(OwnedRun::PEER.into(), read);
        } else {
            record_submitted_line(&run.state, OwnedRun::SID, "blue".into(), -1);
        }
        run.apply_events();
        assert_eq!(run.question(), None, "{question:?}: the answer arrived");
        run.hook(prompt, "prompt");
        run.hook(stop, "idle");
        assert_eq!(run.settled().status, RunStatus::Completed, "{question:?}");
    }
}

// Catches: a turn that a provider error ended counts as a success, or the run
// fails while TUIC still owes the turn a retry.
#[cfg(unix)]
#[test]
fn a_failed_turn_fails_the_run_with_its_native_reason() {
    use crate::automations::run::RunStatus;
    let recorded: serde_json::Value = serde_json::from_str(include_str!(
        "../fixtures/claude_hooks_3780/login-refused.json"
    ))
    .unwrap();
    for (error, retry) in [
        ("rate_limit", false),
        ("server_error", false),
        ("server_error", true),
    ] {
        let mut run = OwnedRun::new();
        run.hook(&recorded["expired"][0], "prompt");
        let mut failure = recorded["expired"][1].clone();
        failure["error"] = error.into();
        run.hook(&failure, "idle");
        if retry {
            crate::api_retry::arm_after_error(&run.state, OwnedRun::SID, "server", true).unwrap();
        }
        let saved = run.settled();
        let expected = if retry {
            (RunStatus::Running, None)
        } else {
            let reason = format!("The agent ended its turn with an error: {error}");
            (RunStatus::Failed, Some(reason))
        };
        let reason = saved.reason.filter(|_| !retry);
        assert_eq!((saved.status, reason), expected, "{error}, retry: {retry}");
    }
}

// Catches: the run completes, and its tab closes, while a background subagent of
// the agent still writes its result. The recorded one showed no process and no
// hook for 40 seconds.
#[cfg(unix)]
#[test]
fn a_recorded_background_subagent_keeps_the_run_open_until_its_result() {
    use crate::automations::run::RunStatus;
    let receipts = recorded_subagent_receipts();
    let mut run = OwnedRun::new();
    run.hook(&receipts[0], "prompt");
    run.hook(&receipts[1], "idle");
    assert_eq!(run.settled().status, RunStatus::Running);
    run.hook(&receipts[2], "prompt");
    run.hook(&receipts[3], "idle");
    assert_eq!(run.settled().status, RunStatus::Completed);
}

// Catches: an answer that the user recalls with Up, which reaches TUIC as an empty
// line, or an answer that is a path leaves the question open for ever; or an empty
// Enter, a turn that TUIC or a subagent starts, a retry or a command of the client
// counts as the answer. Keys and hooks follow `claude-2.1.358-recalled-answer-3816.md`
// and `claude-2.1.358-slash-answer-3816.md`.
#[cfg(unix)]
#[test]
fn only_the_users_own_submit_answers_a_declared_question() {
    let receipts = recorded_subagent_receipts();
    let (prompt, stop) = (&receipts[2], &receipts[3]);
    let retry = |run: &mut OwnedRun| {
        record_automatic_line(&run.state, OwnedRun::SID, "continue".into(), -1);
        run.apply_events();
    };
    type Step<'a> = (&'a str, &'a dyn Fn(&mut OwnedRun), Option<&'a str>);
    let open = Some("Which colour?");
    let steps: [Step; 7] = [
        ("the result of a subagent", &|_| {}, open),
        ("an automatic retry", &retry, open),
        (
            "a path",
            &|run| {
                run.keys("/srv/data/report.txt\r");
                assert_eq!(run.question().as_deref(), open, "it can be a command");
            },
            None,
        ),
        (
            "an empty Enter before a retry",
            &|run| {
                run.keys("\r");
                retry(run);
            },
            open,
        ),
        ("a typed answer", &|run| run.keys("blue\r"), None),
        (
            "a recalled answer",
            &|run| {
                run.keys("\x1b[A");
                run.keys("\r");
                assert_eq!(run.question().as_deref(), open, "no turn started yet");
            },
            None,
        ),
        (
            "an answer accepted with Tab",
            &|run| {
                run.keys("\t");
                run.keys("\r");
            },
            None,
        ),
    ];
    for (name, input, expected) in steps {
        let mut run = OwnedRun::new();
        run.hook(prompt, "prompt");
        run.ask("Which colour?", None);
        run.hook(stop, "idle");
        input(&mut run);
        run.hook(prompt, "prompt");
        run.hook(stop, "idle");
        assert_eq!(run.question().as_deref(), expected, "{name}");
    }
    // A command of the client opens its own view and starts no turn.
    let mut run = OwnedRun::new();
    run.hook(prompt, "prompt");
    run.ask("Which colour?", None);
    run.hook(stop, "idle");
    run.keys("/model\r");
    assert_eq!(run.question().as_deref(), open);
}

// Catches: a permission dialog replaces the declared question, so that its answer
// closes both and the agent waits for a reply that nobody sees any more.
#[cfg(unix)]
#[test]
fn the_answer_to_a_dialog_leaves_the_declared_question_open() {
    let receipts = recorded_subagent_receipts();
    let (prompt, stop) = (&receipts[2], &receipts[3]);
    let options = serde_json::json!([
        {"key": "1", "label": "Yes", "highlighted": true, "destructive": false},
        {"key": "2", "label": "No", "highlighted": false, "destructive": true}
    ]);
    let choice = serde_json::json!({"type": "choice-prompt", "title": "Allow Bash?",
        "options": options, "selection_mode": "navigate-enter"});
    let free_text = serde_json::json!({"type": "question", "prompt_text": "Allow Bash?",
        "confident": true, "source": "native-dialog"});
    for (dialog, answer) in [(&choice, "1"), (&choice, "\r"), (&free_text, "yes\r")] {
        let mut run = OwnedRun::new();
        run.hook(prompt, "prompt");
        run.ask("Which colour?", None);
        run.state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: OwnedRun::SID.into(),
            parsed: dialog.clone().into(),
        });
        run.apply_events();
        assert_eq!(run.question().as_deref(), Some("Allow Bash?"));
        run.keys(answer);
        assert_eq!(
            run.question().as_deref(),
            Some("Which colour?"),
            "{answer:?}"
        );
        run.hook(stop, "idle");
        run.keys("blue\r");
        assert_eq!(run.question(), None, "{answer:?}: the real answer");
    }
}

// Catches: an orchestrator that waits for the user's answer does not hear its
// children until then; a wake, or the turn that it starts, counts as the answer;
// or a wake is typed into a native dialog.
#[cfg(unix)]
#[test]
fn wakes_reach_an_orchestrator_and_leave_its_declared_question_open() {
    use crate::state::OrchestratorDeliveryAssignment;
    let receipts = recorded_subagent_receipts();
    let (prompt, stop) = (&receipts[2], &receipts[3]);
    let mut run = OwnedRun::new();
    run.state.orchestrator_peers.insert(OwnedRun::PEER.into());
    run.hook(prompt, "prompt");
    run.ask("Which scope?", None);
    run.hook(stop, "idle");
    let send = |run: &OwnedRun, id: &str| {
        let at = run.state.push_agent_inbox(
            OwnedRun::PEER,
            crate::state::AgentMessage {
                id: id.into(),
                from_tuic_session: "child".into(),
                from_name: "child".into(),
                content: "RESULT: done".into(),
                timestamp: 1,
                report: None,
                delivered_via_channel: false,
            },
        );
        route_registered_orchestrator_mail(&run.state, OwnedRun::PEER, id, at).unwrap()
    };
    let take_typed = |run: &OwnedRun| {
        String::from_utf8(std::mem::take(&mut *run.typed.lock().unwrap())).unwrap()
    };
    let bg_done = |run: &OwnedRun| {
        let origin = crate::state::BackgroundWakeOrigin("job".into());
        run.state
            .session_maps
            .session_states
            .get_mut(OwnedRun::SID)
            .unwrap()
            .background_wake_origin = origin;
        enqueue_automatic_completion(&run.state, OwnedRun::SID, "BG DONE exit=0", None, "job")
            .unwrap()
            .typed
    };

    assert_eq!(
        send(&run, "first"),
        OrchestratorDeliveryAssignment::WakeSubmitted
    );
    assert_eq!(take_typed(&run), format!("\u{15}{PEER_MAIL_WAKE}\r"));
    run.hook(prompt, "prompt");
    run.state
        .agent_read_cursor
        .insert(OwnedRun::PEER.into(), u64::MAX);
    run.hook(stop, "idle");
    assert_eq!(run.question().as_deref(), Some("Which scope?"));

    assert!(bg_done(&run), "the end of a job is typed at once");
    assert_eq!(take_typed(&run), "\u{15}BG DONE exit=0\r");
    run.hook(prompt, "prompt");
    run.hook(stop, "idle");
    assert_eq!(run.question().as_deref(), Some("Which scope?"));
    assert_eq!(
        run.settled().status,
        crate::automations::run::RunStatus::NeedsYou
    );

    run.state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: OwnedRun::SID.into(),
        parsed: serde_json::json!({"type": "question", "prompt_text": "Allow Bash?",
                "confident": true, "source": "native-dialog"})
        .into(),
    });
    run.apply_events();
    assert!(!bg_done(&run), "a native dialog owns the composer");
    assert_eq!(take_typed(&run), "");
}
