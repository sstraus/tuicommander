use super::*;

fn mail(id: &str, body: &str) -> AgentMessage {
    AgentMessage {
        id: id.into(),
        from_tuic_session: "child".into(),
        from_name: "child".into(),
        content: body.into(),
        timestamp: 1,
        report: None,
        delivered_via_channel: false,
    }
}
fn request(store: &MailSubscriptions, path: &Path, args: Value) -> Value {
    let reply = store.action(path, "parent", &args);
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

#[cfg(unix)]
fn register_workflow_test_peer(state: &crate::AppState, id: &str, name: &str) {
    state.peer_agents.insert(
        id.into(),
        crate::state::PeerAgent {
            tuic_session: id.into(),
            mcp_session_id: format!("mcp-{id}"),
            name: name.into(),
            project: None,
            registered_at: 1,
        },
    );
}

#[cfg(unix)]
fn idle_workflow_test_peer(state: &crate::AppState, pty: &str, id: &str, name: &str) {
    crate::test_support::agent_session(state, pty, crate::pty::SHELL_IDLE);
    state
        .session_maps
        .session_states
        .get_mut(pty)
        .unwrap()
        .agent_state = Some("idle".into());
    state.bind_live_pty(id, pty);
    register_workflow_test_peer(state, id, name);
}

// Catches: sending the legacy inbox pointer, typing content, or omitting the
// exact durable mail change notification on a fresh acceptance.
#[cfg(unix)]
#[test]
fn workflow_accept_and_wake_live_peer_can_read_durable_mail() {
    let state = crate::state::tests_support::make_test_app_state();
    let bytes = crate::test_support::insert_recording_session(&state, "pty");
    idle_workflow_test_peer(&state, "pty", "parent", "display");
    let changes = state.subscribe_agent_inbox("parent");
    assert_eq!(
        accept_and_wake_workflow_event(&state, "run", 2, "parent", "private question"),
        Ok(WorkflowMailWake::WakeRouted)
    );
    assert!(changes.has_changed().unwrap());
    let recorded = bytes.lock().unwrap();
    let typed = String::from_utf8_lossy(&recorded);
    assert!(
        typed.contains("agent action=inbox subscription_id="),
        "{typed:?}"
    );
    assert!(recorded.ends_with(b"\r"));
    assert!(!typed.contains("private question"));
    assert!(state.agent_inbox.get("parent").is_none());
    action(
        &state,
        "parent",
        &json!({"action":"subscribe","subscription_id":"workflow"}),
    );
    let batch = action(
        &state,
        "parent",
        &json!({"action":"inbox","subscription_id":"workflow"}),
    );
    assert_eq!(batch["messages"][0]["content"], "private question");
}

// Catches: routing by display name/replacement, live-buffer migration, or
// retrying a stale journal-only acceptance once the exact peer becomes live.
#[cfg(unix)]
#[test]
fn workflow_accept_and_wake_duplicate_and_replacement_do_not_wake() {
    let state = crate::state::tests_support::make_test_app_state();
    let replacement = crate::test_support::insert_recording_session(&state, "new-pty");
    idle_workflow_test_peer(&state, "new-pty", "replacement", "parent");
    let replacement_changes = state.subscribe_agent_inbox("replacement");
    assert_eq!(
        accept_and_wake_workflow_event(&state, "run", 2, "parent", "offline question"),
        Ok(WorkflowMailWake::InboxOnly)
    );
    assert!(replacement.lock().unwrap().is_empty());
    assert!(!replacement_changes.has_changed().unwrap());
    action(
        &state,
        "replacement",
        &json!({"action":"subscribe","subscription_id":"workflow"}),
    );
    let inbox = json!({"action":"inbox","subscription_id":"workflow"});
    assert_eq!(action(&state, "replacement", &inbox)["count"], 0);

    // An earlier process can commit then disappear before the wake outcome
    // is known. Use an independent SQLite connection for that acceptance.
    assert_eq!(
        MailSubscriptions::default().accept_workflow_event(
            &state.data_dir,
            "run",
            3,
            "parent",
            "stale question"
        ),
        Ok(WorkflowMailAcceptance::Accepted)
    );
    let parent = crate::test_support::insert_recording_session(&state, "old-pty");
    idle_workflow_test_peer(&state, "old-pty", "parent", "parent");
    let parent_changes = state.subscribe_agent_inbox("parent");
    assert_eq!(
        accept_and_wake_workflow_event(&state, "run", 3, "parent", "stale question"),
        Ok(WorkflowMailWake::WakeUnknown)
    );
    assert!(parent.lock().unwrap().is_empty());
    assert!(!parent_changes.has_changed().unwrap());
    action(
        &state,
        "parent",
        &json!({"action":"subscribe","subscription_id":"workflow"}),
    );
    let batch = action(&state, "parent", &inbox);
    assert_eq!(batch["count"], 2);
    assert_eq!(batch["messages"][0]["content"], "offline question");
    assert_eq!(batch["messages"][1]["content"], "stale question");
}

// Catches: a completion lost when the first attempt commits the journal row but
// not the inbox copy, and a replayed intent that returns mail already read.
#[test]
fn workflow_retry_restores_the_unread_copy_only() {
    let state = crate::state::tests_support::make_test_app_state();
    MailSubscriptions::default()
        .accept_workflow_event(&state.data_dir, "run", 2, "bot", "Workflow completed")
        .unwrap();
    let retry = |state: &crate::AppState| {
        assert_eq!(
            accept_and_wake_workflow_event(state, "run", 2, "bot", "Workflow completed"),
            Ok(WorkflowMailWake::WakeUnknown)
        );
    };
    retry(&state);
    let read = state.observe_agent_inbox("bot", 0, 100).0;
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].content, "Workflow completed");

    let mut restarted = crate::state::tests_support::make_test_app_state();
    restarted.data_dir = state.data_dir.clone();
    retry(&restarted);
    assert!(restarted.agent_inbox.get("bot").is_none());
}

// Catches: reporting a partial write as routed (or inbox-only), and
// replaying it once the composer is ready again.
#[cfg(unix)]
#[test]
fn workflow_accept_and_wake_partial_write_is_unknown() {
    use std::io::{self, Write};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct PartialWrite(Arc<AtomicUsize>);
    impl Write for PartialWrite {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            match self.0.fetch_add(1, Ordering::Relaxed) {
                0 | 1 => Ok(bytes.len().min(1)), // clear, then one byte of text
                _ => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let state = crate::state::tests_support::make_test_app_state();
    let writes = Arc::new(AtomicUsize::new(0));
    crate::test_support::insert_session_with_writer(
        &state,
        "pty",
        Box::new(PartialWrite(Arc::clone(&writes))),
        crate::test_support::TtyMode::Raw,
    );
    idle_workflow_test_peer(&state, "pty", "parent", "parent");
    for _ in 0..2 {
        // Explicit readiness reset ensures that the claim isn't what stops
        // the retry from reaching the writer.
        idle_workflow_test_peer(&state, "pty", "parent", "parent");
        assert_eq!(
            accept_and_wake_workflow_event(&state, "run", 2, "parent", "question"),
            Ok(WorkflowMailWake::WakeUnknown)
        );
        assert_eq!(writes.load(Ordering::Relaxed), 3);
    }
}

// Catches: in-memory dedup, recipient-scoped event keys, conflicting
// retries that overwrite the original, or a duplicate that advances the stream.
#[test]
fn workflow_acceptance_reopen_preserves_one_mail_for_exact_recipient() {
    use WorkflowMailAcceptance::{Accepted, Duplicate};
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = dir.path();
    let store = MailSubscriptions::default();
    assert_eq!(
        store.accept_workflow_event(path, "run-1", 2, "parent", "question"),
        Ok(Accepted)
    );
    drop(store);

    let store = MailSubscriptions::default();
    assert_eq!(
        store.accept_workflow_event(path, "run-1", 2, "parent", "question"),
        Ok(Duplicate)
    );
    for (recipient, body) in [("Parent", "question"), ("parent", "changed")] {
        assert_eq!(
            store.accept_workflow_event(path, "run-1", 2, recipient, body),
            Err(WorkflowMailFailure::Conflict)
        );
    }
    assert_eq!(
        store.accept_workflow_event(path, "run-1", 3, "parent", "terminal"),
        Ok(Accepted)
    );
    assert_eq!(
        store.accept_workflow_event(path, "run-2", 2, "parent", "other run"),
        Ok(Accepted)
    );
    let subscribe = json!({"action":"subscribe","subscription_id":"pump"});
    let inbox = json!({"action":"inbox","subscription_id":"pump"});
    request(&store, path, subscribe.clone());
    let batch = request(&store, path, inbox.clone());
    assert_eq!(batch["count"], 3);
    assert_eq!(batch["cursor"], 3);
    assert_eq!(batch["messages"][0]["content"], "question");
    assert_eq!(batch["messages"][1]["content"], "terminal");
    assert_eq!(batch["messages"][2]["content"], "other run");
    let other = store.action(path, "Parent", &subscribe);
    assert!(other.get("error").is_none(), "{other}");
    assert_eq!(store.action(path, "Parent", &inbox)["count"], 0);
}

// Catches: both count and inactive-recipient retention deleting the only
// dedup evidence; pruning a body must not make either retry acceptable.
#[test]
fn workflow_acceptance_receipts_survive_count_and_inactivity_pruning() {
    use WorkflowMailAcceptance::{Accepted, Duplicate};
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = dir.path();
    let store = MailSubscriptions::default();
    assert_eq!(
        store.accept_workflow_event(path, "run-1", 2, "parent", "question"),
        Ok(Accepted)
    );
    for index in 0..1000 {
        store.append(
            path,
            "parent",
            &mail(&format!("unrelated-{index}"), "later"),
        );
    }
    let subscribe = json!({"action":"subscribe","subscription_id":"pump"});
    request(&store, path, subscribe.clone());
    let inbox = json!({"action":"inbox","subscription_id":"pump","limit":1});
    let oldest = request(&store, path, inbox.clone());
    assert_eq!(oldest["messages"][0]["id"], "unrelated-0");
    assert_eq!(
        store.accept_workflow_event(path, "run-1", 2, "parent", "question"),
        Ok(Duplicate)
    );
    request(
        &store,
        path,
        json!({"action":"unsubscribe","subscription_id":"pump"}),
    );
    drop(store);

    let removed =
        crate::db::retention::run(path, &Default::default(), i64::MAX, &Default::default());
    assert!(
        removed
            .iter()
            .any(|&(name, count)| name == "mail" && count > 0),
        "{removed:?}"
    );
    let store = MailSubscriptions::default();
    assert_eq!(
        store.accept_workflow_event(path, "run-1", 2, "parent", "question"),
        Ok(Duplicate)
    );
    assert_eq!(
        store.accept_workflow_event(path, "run-1", 2, "Parent", "question"),
        Err(WorkflowMailFailure::Conflict)
    );
    assert_eq!(
        store.accept_workflow_event(path, "run-1", 2, "parent", "changed"),
        Err(WorkflowMailFailure::Conflict)
    );
    request(&store, path, subscribe);
    assert_eq!(request(&store, path, inbox)["count"], 0);
}

// Catches: failure reported as success, a partial head or receipt commit,
// or the failure poisoning reads and a retry after storage recovers.
#[test]
fn workflow_acceptance_failed_insert_leaves_no_receipt_or_stream_change() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = dir.path();
    let store = MailSubscriptions::default();
    request(
        &store,
        path,
        json!({"action":"subscribe","subscription_id":"pump"}),
    );
    let conn = open(path).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER test_reject_mail BEFORE INSERT ON mail_events
        BEGIN SELECT RAISE(ABORT, 'injected append failure'); END;",
    )
    .unwrap();
    assert!(
        matches!(store.accept_workflow_event(path, "run-1", 2, "parent", "question"), Err(WorkflowMailFailure::Storage(error)) if error.contains("injected append failure"))
    );
    let inbox = json!({"action":"inbox","subscription_id":"pump"});
    let empty = request(&store, path, inbox.clone());
    assert_eq!(empty["count"], 0);
    assert_eq!(empty["cursor"], 0);
    conn.execute_batch("DROP TRIGGER test_reject_mail").unwrap();
    assert_eq!(
        store.accept_workflow_event(path, "run-1", 2, "parent", "question"),
        Ok(WorkflowMailAcceptance::Accepted)
    );
    assert_eq!(request(&store, path, inbox)["count"], 1);
}

// Catches: reconnect forgets acknowledgement, or a new arrival expands an
// unacknowledged batch and redelivers a previously offered RESULT.
#[test]
fn actionable_subscription_restart_preserves_ack_and_frozen_batches() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let store = MailSubscriptions::default();
    request(
        &store,
        dir.path(),
        json!({"action":"subscribe","subscription_id":"pump"}),
    );
    store.append(dir.path(), "parent", &mail("one", "RESULT one"));
    let first = request(
        &store,
        dir.path(),
        json!({"action":"inbox","subscription_id":"pump","limit":1}),
    );
    store.append(dir.path(), "parent", &mail("two", "BLOCKED two"));
    drop(store);
    let resumed = MailSubscriptions::default();
    let retry = request(
        &resumed,
        dir.path(),
        json!({"action":"inbox","subscription_id":"pump"}),
    );
    assert_eq!(retry["messages"], first["messages"]);
    request(
        &resumed,
        dir.path(),
        json!({"action":"ack","subscription_id":"pump","cursor":first["cursor"]}),
    );
    drop(resumed);
    let resumed = MailSubscriptions::default();
    let second = request(
        &resumed,
        dir.path(),
        json!({"action":"inbox","subscription_id":"pump","limit":1}),
    );
    assert_eq!(second["messages"][0]["content"], "BLOCKED two");
    assert_eq!(second["count"], 1);
    request(
        &resumed,
        dir.path(),
        json!({"action":"ack","subscription_id":"pump","cursor":second["cursor"]}),
    );
    let empty = request(
        &resumed,
        dir.path(),
        json!({"action":"inbox","subscription_id":"pump"}),
    );
    assert_eq!(empty["count"], 0);
}

// Catches: filtered routine evictions wake actionable clients, or overflow
// silently loses a matching RESULT and does not report its loss.
#[test]
fn actionable_subscription_overflow_counts_only_matching_unacknowledged_mail() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let store = MailSubscriptions::default();
    // This checks filtering at the real retention boundary, not power-loss
    // durability. Keep every append and transaction, but avoid a full disk
    // flush per fixture row (over 2000) on shared coverage runners.
    store
        .with_connection(dir.path(), |connection| {
            connection
                .pragma_update(None, "synchronous", "NORMAL")
                .map_err(|error| error.to_string())
        })
        .unwrap();
    for (id, filter) in [("pump", "actionable"), ("all", "all")] {
        request(
            &store,
            dir.path(),
            json!({"action":"subscribe","subscription_id":id,"filter":filter}),
        );
    }
    for index in 0..=RETAINED_MESSAGES {
        let mut m = mail(
            &format!("tuic-auto-{index}"),
            r#"{"type":"state_change","state":"idle"}"#,
        );
        m.from_name = "tuic".into();
        store.append(dir.path(), "parent", &m);
    }
    let quiet = request(
        &store,
        dir.path(),
        json!({"action":"inbox","subscription_id":"pump"}),
    );
    assert!(
        !pending(&quiet),
        "routine evictions are not actionable: {quiet}"
    );
    let all = request(
        &store,
        dir.path(),
        json!({"action":"inbox","subscription_id":"all","limit":2}),
    );
    assert_eq!(all["count"], 2);
    assert_eq!(all["has_more"], true);
    assert_eq!(all["missed_count"], 1);
    store.append(dir.path(), "parent", &mail("result", "RESULT retained"));
    for index in 0..RETAINED_MESSAGES {
        store.append(
            dir.path(),
            "parent",
            &mail(&format!("later-{index}"), "later"),
        );
    }
    let loss = request(
        &store,
        dir.path(),
        json!({"action":"inbox","subscription_id":"pump","limit":1}),
    );
    assert_eq!(loss["missed_count"], 1);
    assert_eq!(loss["messages"][0]["id"], "later-0");
}

// Catches: a malformed ack skips unseen mail, a peer can change a filter
// after consuming part of a stream, or failed exits disappear from filters.
#[test]
fn actionable_subscription_validates_ack_scope_and_failure_filters() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let store = MailSubscriptions::default();
    for filter in ["exit", "failure"] {
        request(
            &store,
            dir.path(),
            json!({"action":"subscribe","subscription_id":filter,"filter":filter}),
        );
    }
    let mut failed = mail(
        "tuic-auto-exit",
        r#"{"type":"state_change","state":"exited","exit_code":1}"#,
    );
    failed.from_name = "tuic".into();
    store.append(dir.path(), "parent", &failed);
    for filter in ["exit", "failure"] {
        let batch = request(
            &store,
            dir.path(),
            json!({"action":"inbox","subscription_id":filter}),
        );
        assert_eq!(batch["messages"][0]["id"], failed.id);
    }
    for bad in [
        json!({"action":"ack","subscription_id":"exit","cursor":999}),
        json!({"action":"inbox","subscription_id":"exit","limit":0}),
        json!({"action":"inbox","subscription_id":"exit","since":0}),
        json!({"action":"subscribe","subscription_id":"exit","filter":"all"}),
    ] {
        assert!(
            store
                .action(dir.path(), "parent", &bad)
                .get("error")
                .is_some()
        );
    }
    let foreign = store.action(
        dir.path(),
        "other-peer",
        &json!({"action":"inbox","subscription_id":"exit"}),
    );
    assert!(foreign.get("error").is_some());
    assert_eq!(
        request(
            &store,
            dir.path(),
            json!({"action":"inbox","subscription_id":"exit"})
        )["count"],
        1
    );
}

// Catches: an empty tracked_delegations table left by the 2.0.x-2.1.x pilot surviving in mail.sqlite3 after the pilot removal.
#[test]
fn mail_initialization_removes_empty_legacy_ledger_without_changing_mail() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let conn = open(dir.path()).unwrap();
    conn.execute_batch(
        r#"
    CREATE TABLE IF NOT EXISTS tracked_delegations (
        request_id TEXT PRIMARY KEY NOT NULL,
        requester TEXT NOT NULL,
        idempotency_key TEXT NOT NULL,
        record TEXT NOT NULL,
        next_deadline_ms INTEGER,
        terminal_activity_ms INTEGER,
        UNIQUE (requester, idempotency_key)
    );
    CREATE INDEX IF NOT EXISTS tracked_delegations_deadline
        ON tracked_delegations(next_deadline_ms) WHERE next_deadline_ms IS NOT NULL;
    CREATE INDEX IF NOT EXISTS tracked_delegations_retention
        ON tracked_delegations(terminal_activity_ms) WHERE terminal_activity_ms IS NOT NULL;

        INSERT INTO mail_heads VALUES ('parent', 1);
        INSERT INTO mail_events VALUES ('parent', 1, 'kept-id', 'routine', '{"content":"kept"}');
    "#,
    )
    .unwrap();
    drop(conn);
    for _ in 0..2 {
        let conn = open(dir.path()).unwrap();
        let legacy: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name IN ('tracked_delegations', 'tracked_delegations_deadline', 'tracked_delegations_retention')",
            [], |row| row.get(0),
        ).unwrap();
        assert_eq!(legacy, 0);
        let rows: Vec<(String, i64, String, String, String)> = conn
            .prepare("SELECT recipient, seq, id, kind, body FROM mail_events")
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            rows,
            vec![(
                "parent".into(),
                1,
                "kept-id".into(),
                "routine".into(),
                r#"{"content":"kept"}"#.into()
            )]
        );
        assert_eq!(
            conn.query_row(
                "SELECT head FROM mail_heads WHERE recipient='parent'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
    }
}
