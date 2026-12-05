//! Local pilot: real inbox, durable SQLite receipts, no PTY or model provider.
use super::*;
use crate::tracked_delegation as tracked;
use serde_json::json;

// Detects a bypass of sender/attempt binding, treating a question as a final report,
// and a duplicate advisory notification after reopening the durable ledger.
#[tokio::test]
async fn tracked_delegation_pilot_question_notifies_without_settling_and_replayed_report_is_silent()
{
    use crate::mcp_http::mcp_transport_peer::local_peer_call;

    let state = test_state();
    register_peer(
        &state,
        TEST_UUID_A,
        "fixture coordinator",
        "wake-coordinator",
    );
    register_peer(&state, TEST_UUID_B, "fixture recipient", "wake-recipient");
    let path = state.data_dir.join(crate::db::MAIL_DB);
    let mut db = crate::db::open(&path).unwrap();
    tracked::initialize(&db).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let attempt = tracked::create(
        &mut db,
        TEST_UUID_A,
        tracked::NewAttempt {
            idempotency_key: "fixture-wake",
            target: TEST_UUID_B,
            message: "Please verify ownership",
            expected_report: "Verified ownership map",
            policy: tracked::DeadlinePolicy::Block,
            deadline_ms: now + 60_000,
        },
        now,
    )
    .unwrap();
    assert!(
        tracked::claim_intent(
            &mut db,
            TEST_UUID_A,
            &attempt.handle,
            tracked::IntentKind::Send,
            now
        )
        .unwrap()
        .is_some()
    );
    drop(db);

    let mut wake = state.subscribe_agent_inbox(TEST_UUID_A);
    let read = || handle_messaging(&state, &json!({"action":"inbox"}), Some("wake-coordinator"));
    let address = |attempt_id: &str| {
        format!(
            "tracked-request:{}:{attempt_id}:{}",
            attempt.handle.request_id,
            uuid::Uuid::new_v4()
        )
    };
    let question = json!({"action":"send", "to":address(&attempt.handle.attempt_id),
        "message":"Which repository?", "report":{"state":"waiting", "wait_for":"boss",
        "question":{"id":"scope", "text":"Which repository?"}}});
    let mut wrong_attempt = question.clone();
    wrong_attempt["to"] = json!(address(&uuid::Uuid::new_v4().to_string()));
    for (args, caller) in [
        (&question, "wake-coordinator"),
        (&wrong_attempt, "wake-recipient"),
    ] {
        let refused = local_peer_call(&state, args, Some(caller)).await;
        assert!(refused["error"].is_string(), "unexpected result: {refused}");
    }
    assert!(!wake.has_changed().unwrap());
    assert_eq!(read()["count"], 0);

    let result = local_peer_call(&state, &question, Some("wake-recipient")).await;
    assert_eq!(result["outcome"], "question_recorded", "{result}");
    assert!(wake.has_changed().unwrap());
    let question_revision = *wake.borrow_and_update();
    let delivered = read();
    assert_eq!(delivered["count"], 1);
    assert_eq!(delivered["messages"][0]["content"], "Which repository?");
    let db = crate::db::open(&path).unwrap();
    assert_eq!(
        tracked::inspect(&db, TEST_UUID_A, &attempt.handle)
            .unwrap()
            .unwrap()
            .status,
        tracked::Status::AwaitingReport
    );
    drop(db);

    let report = json!({"action":"send", "to":address(&attempt.handle.attempt_id),
        "message":"Ownership map verified", "report":{"state":"ready", "artifacts":["ownership.md"]}});
    let result = local_peer_call(&state, &report, Some("wake-recipient")).await;
    assert_eq!(result["outcome"], "report_recorded", "{result}");
    assert!(wake.has_changed().unwrap());
    assert_eq!(*wake.borrow_and_update(), question_revision.wrapping_add(1));
    let delivered = read();
    assert_eq!(delivered["count"], 1);
    assert_eq!(
        delivered["messages"][0]["content"],
        "Ownership map verified"
    );
    let db = crate::db::open(&path).unwrap();
    let recovered = tracked::inspect(&db, TEST_UUID_A, &attempt.handle)
        .unwrap()
        .unwrap();
    assert!(matches!(recovered.status, tracked::Status::Reported { .. }));
    let payload: serde_json::Value = serde_json::from_str(&recovered.report.unwrap().text).unwrap();
    assert_eq!(payload["report"]["artifacts"][0], "ownership.md");
    drop(db);

    let replay = local_peer_call(&state, &report, Some("wake-recipient")).await;
    assert_eq!(replay["outcome"], "duplicate", "{replay}");
    assert_eq!(replay["message_id"], result["message_id"]);
    assert!(
        !wake.has_changed().unwrap(),
        "replay notified the coordinator again"
    );
    assert_eq!(read()["count"], 0);
}

#[test]
fn tracked_delegation_pilot_reads_fixture_mail_and_recovers_question_report_and_deadline() {
    let state = test_state();
    register_peer(
        &state,
        TEST_UUID_A,
        "fixture coordinator",
        "pilot-coordinator",
    );
    register_peer(&state, TEST_UUID_B, "fixture recipient", "pilot-recipient");
    let path = state.data_dir.join("tracked-pilot.sqlite3");
    let open = || crate::db::open(&path).unwrap();
    let mut db = open();
    tracked::initialize(&db).unwrap();
    let create = |db: &mut rusqlite::Connection, key, message| {
        tracked::create(
            db,
            TEST_UUID_A,
            tracked::NewAttempt {
                idempotency_key: key,
                target: TEST_UUID_B,
                message,
                expected_report: "Verified ownership map",
                policy: tracked::DeadlinePolicy::RemindOnce { grace_ms: 1_000 },
                deadline_ms: 2_000,
            },
            1_000,
        )
        .unwrap()
    };
    let answered = create(&mut db, "answered", "Please verify ownership");
    let silent = create(&mut db, "silent", "Please verify cleanup");
    drop(db);

    let mut db = open();
    for attempt in [&answered, &silent] {
        let recovered = tracked::claim_intent(
            &mut db,
            TEST_UUID_A,
            &attempt.handle,
            tracked::IntentKind::Send,
            1_100,
        )
        .unwrap()
        .expect("committed send survives reopening");
        assert_eq!(recovered.deadline_ms, 2_000);
        let sent = handle_messaging(
            &state,
            &json!({"action":"send", "to":recovered.target,
            "message":recovered.message}),
            Some("pilot-coordinator"),
        );
        assert!(
            sent["message_id"].is_string(),
            "fixture inbox refused mail: {sent}"
        );
        tracked::acknowledge_intent(
            &mut db,
            TEST_UUID_A,
            &attempt.handle,
            tracked::IntentKind::Send,
        )
        .unwrap();
    }
    let inbox = handle_messaging(&state, &json!({"action":"inbox"}), Some("pilot-recipient"));
    let messages: Vec<_> = inbox["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|msg| msg["content"].as_str().unwrap())
        .collect();
    assert_eq!(
        messages,
        ["Please verify ownership", "Please verify cleanup"]
    );
    assert_eq!(
        tracked::receive(
            &mut db,
            TEST_UUID_B,
            &answered.handle,
            "question-1",
            tracked::Reply::Question("Which repository?"),
            1_200
        )
        .unwrap(),
        tracked::ReceiptOutcome::QuestionRecorded
    );
    drop(db);

    let mut db = open();
    let recovered = tracked::inspect(&db, TEST_UUID_A, &answered.handle)
        .unwrap()
        .unwrap();
    assert_eq!(recovered.question.unwrap().text, "Which repository?");
    assert_eq!(recovered.status, tracked::Status::AwaitingReport);
    for expected in [
        tracked::ReceiptOutcome::ReportRecorded,
        tracked::ReceiptOutcome::Duplicate,
    ] {
        assert_eq!(
            tracked::receive(
                &mut db,
                TEST_UUID_B,
                &answered.handle,
                "report-1",
                tracked::Reply::Report("Ownership map verified"),
                1_500
            )
            .unwrap(),
            expected
        );
    }
    assert_eq!(
        tracked::observe_deadline(&mut db, TEST_UUID_A, &silent.handle, 2_000).unwrap(),
        tracked::DeadlineOutcome::ReminderQueued
    );
    drop(db);

    let mut db = open();
    assert!(
        tracked::claim_intent(
            &mut db,
            TEST_UUID_A,
            &silent.handle,
            tracked::IntentKind::Reminder,
            2_100
        )
        .unwrap()
        .is_some()
    );
    assert!(
        tracked::claim_intent(
            &mut db,
            TEST_UUID_A,
            &silent.handle,
            tracked::IntentKind::Reminder,
            2_200
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(
        tracked::observe_deadline(&mut db, TEST_UUID_A, &silent.handle, 3_000).unwrap(),
        tracked::DeadlineOutcome::Blocked
    );
    assert_eq!(
        tracked::inspect(&db, TEST_UUID_A, &answered.handle)
            .unwrap()
            .unwrap()
            .report
            .unwrap()
            .text,
        "Ownership map verified"
    );
}

// Regression seam: a stored terminal report must remain inspectable across a
// real process boundary even if notification never ran. This exercises fresh
// AppState and the owner-scoped ledger read, not product boot reconciliation.
#[tokio::test]
async fn tracked_delegation_pilot_restart_recovers_terminal_report_before_notification() {
    const ROOT: &str = "TUIC_TRACKED_DELEGATION_RESTART_ROOT";
    const PHASE: &str = "TUIC_TRACKED_DELEGATION_RESTART_PHASE";
    const COMMITTED_EXIT: i32 = 77;
    const RECEIPT: &str = "a7ae72c5-7b89-4496-a73f-ea1748d39268";
    const REPORT: &str = "Ownership map verified";

    if let Some(root) = std::env::var_os(ROOT) {
        let root = std::path::PathBuf::from(root);
        let mut state = AppState::new(
            root.clone(),
            root.join("worktrees"),
            crate::config::AppConfig::default(),
            Arc::new(parking_lot::Mutex::new(
                crate::app_logger::LogRingBuffer::new(crate::app_logger::LOG_RING_CAPACITY),
            )),
        );
        state.config.get_mut().mcp_capabilities.denied.clear();
        let state = Arc::new(state);
        register_peer(&state, TEST_UUID_A, "coordinator", "restart-coordinator");
        register_peer(&state, TEST_UUID_B, "recipient", "restart-recipient");
        let mut db = crate::db::open(&root.join(crate::db::MAIL_DB)).unwrap();
        let report = json!({"state":"ready"});
        let intent = json!({"message":REPORT,"report":report}).to_string();
        let handle_path = root.join("coordinator-handle.json");
        match std::env::var(PHASE).as_deref() {
            Ok("commit") => {
                tracked::initialize(&db).unwrap();
                let attempt = tracked::create(
                    &mut db,
                    TEST_UUID_A,
                    tracked::NewAttempt {
                        idempotency_key: "restart-report-before-notification",
                        target: TEST_UUID_B,
                        message: "Verify ownership",
                        expected_report: REPORT,
                        policy: tracked::DeadlinePolicy::Block,
                        deadline_ms: 2_000,
                    },
                    1_000,
                )
                .unwrap();
                std::fs::write(&handle_path, serde_json::to_vec(&attempt.handle).unwrap()).unwrap();
                assert!(
                    tracked::claim_intent(
                        &mut db,
                        TEST_UUID_A,
                        &attempt.handle,
                        tracked::IntentKind::Send,
                        1_100
                    )
                    .unwrap()
                    .is_some()
                );
                assert_eq!(
                    tracked::receive(
                        &mut db,
                        TEST_UUID_B,
                        &attempt.handle,
                        RECEIPT,
                        tracked::Reply::Report(&intent),
                        1_200
                    )
                    .unwrap(),
                    tracked::ReceiptOutcome::ReportRecorded
                );
                // Skip both SQLite and AppState destruction to exercise recovery
                // with the committing process gone and no inbox write attempted.
                std::process::exit(COMMITTED_EXIT);
            }
            Ok("recover") => {
                let handle: tracked::Handle =
                    serde_json::from_slice(&std::fs::read(handle_path).unwrap()).unwrap();
                assert!(
                    tracked::open_attempts(&db).unwrap().is_empty(),
                    "the boot timer scan must not be mistaken for the coordinator's recovery path"
                );
                assert!(
                    tracked::inspect(&db, TEST_UUID_B, &handle)
                        .unwrap()
                        .is_none()
                );
                let recovered = tracked::inspect(&db, TEST_UUID_A, &handle)
                    .unwrap()
                    .unwrap();
                assert_eq!(recovered.status, tracked::Status::Reported { at_ms: 1_200 });
                let recovered = recovered.report.unwrap();
                assert_eq!(recovered.id, RECEIPT);
                assert_eq!(recovered.text, intent);
                drop(db);

                let wake = state.subscribe_agent_inbox(TEST_UUID_A);
                let replay = crate::mcp_http::mcp_transport_peer::local_peer_call(
                    &state,
                    &json!({"action":"send", "to":format!("tracked-request:{}:{}:{RECEIPT}", handle.request_id, handle.attempt_id), "message":REPORT, "report":report}),
                    Some("restart-recipient"),
                ).await;
                assert_eq!(replay["outcome"], "duplicate", "{replay}");
                assert!(!wake.has_changed().unwrap());
                assert_eq!(
                    handle_messaging(
                        &state,
                        &json!({"action":"inbox"}),
                        Some("restart-coordinator")
                    )["count"],
                    0
                );
            }
            phase => panic!("invalid isolated restart fixture phase: {phase:?}"),
        }
        return;
    }

    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let (_, module) = module_path!().split_once("::").unwrap();
    let test = format!(
        "{module}::tracked_delegation_pilot_restart_recovers_terminal_report_before_notification"
    );
    for (phase, code) in [("commit", COMMITTED_EXIT), ("recover", 0)] {
        let mut command = tokio::process::Command::new(std::env::current_exe().unwrap());
        command
            .kill_on_drop(true)
            .args(["--exact", &test, "--nocapture"])
            .env(ROOT, root.path())
            .env(PHASE, phase);
        let output = tokio::time::timeout(std::time::Duration::from_secs(30), command.output())
            .await
            .unwrap_or_else(|_| panic!("isolated {phase} subprocess timed out"))
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(code),
            "{phase}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if phase == "recover" {
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "recovery test was not selected"
            );
        }
    }
}

// Models a host timer on a disposable backend. The timer adapter in this test
// is not installed at product boot; the reducer and inbox subscription are real.
#[tokio::test(start_paused = true)]
async fn tracked_delegation_pilot_silent_attempt_blocks_with_one_timer_wake() {
    use std::time::Duration;
    use tokio::time::{Instant, advance, sleep_until};

    let state = test_state();
    let path = state.data_dir.join(crate::db::MAIL_DB);
    let mut db = crate::db::open(&path).unwrap();
    tracked::initialize(&db).unwrap();
    let origin = Instant::now();
    let created_ms = 1_000;
    let deadline_ms = 2_000;
    let handle = tracked::create(
        &mut db,
        TEST_UUID_A,
        tracked::NewAttempt {
            idempotency_key: "silent-timer",
            target: TEST_UUID_B,
            message: "Verify ownership",
            expected_report: "Ownership map",
            policy: tracked::DeadlinePolicy::Block,
            deadline_ms,
        },
        created_ms,
    )
    .unwrap()
    .handle;
    assert!(
        tracked::claim_intent(
            &mut db,
            TEST_UUID_A,
            &handle,
            tracked::IntentKind::Send,
            created_ms
        )
        .unwrap()
        .is_some()
    );
    tracked::acknowledge_intent(&mut db, TEST_UUID_A, &handle, tracked::IntentKind::Send).unwrap();
    drop(db);

    let view = || {
        let db = crate::db::open(&path).unwrap();
        tracked::inspect(&db, TEST_UUID_A, &handle)
            .unwrap()
            .unwrap()
            .status
    };
    let mut wake = state.subscribe_agent_inbox(TEST_UUID_A);
    let initial_revision = *wake.borrow_and_update();
    let due = tracked::open_attempts(&crate::db::open(&path).unwrap()).unwrap();
    assert_eq!(due.len(), 1);
    let scheduled_ms = due[0].next_deadline_ms().unwrap();
    assert_eq!(scheduled_ms, deadline_ms);
    let tick = |state: &AppState, now_ms| {
        let mut db = crate::db::open(&path).unwrap();
        let outcome = tracked::observe_deadline(&mut db, TEST_UUID_A, &handle, now_ms).unwrap();
        if outcome == tracked::DeadlineOutcome::Blocked {
            state.notify_mail_subscription_change(TEST_UUID_A);
        }
        outcome
    };
    let scheduled = async {
        sleep_until(origin + Duration::from_millis((scheduled_ms - created_ms) as u64)).await;
        tick(&state, created_ms + origin.elapsed().as_millis() as i64)
    };
    tokio::pin!(scheduled);
    assert!(
        std::future::poll_fn(|cx| std::task::Poll::Ready(scheduled.as_mut().poll(cx).is_pending()))
            .await
    );
    advance(Duration::from_millis(999)).await;
    assert_eq!(view(), tracked::Status::AwaitingReport);
    assert!(!wake.has_changed().unwrap());
    advance(Duration::from_millis(1)).await;
    assert_eq!(scheduled.await, tracked::DeadlineOutcome::Blocked);
    assert!(wake.has_changed().unwrap());
    assert_eq!(*wake.borrow_and_update(), initial_revision.wrapping_add(1));
    assert_eq!(
        view(),
        tracked::Status::BlockedDeadline { at_ms: deadline_ms }
    );

    assert_eq!(
        tick(&state, deadline_ms + 1),
        tracked::DeadlineOutcome::Unchanged
    );
    assert_eq!(
        view(),
        tracked::Status::BlockedDeadline { at_ms: deadline_ms }
    );
    assert!(
        !wake.has_changed().unwrap(),
        "replayed deadline produced a second advisory wake"
    );
}
