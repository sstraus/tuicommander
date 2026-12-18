use super::*;
use std::collections::BTreeSet;

fn temp_dir() -> tempfile::TempDir {
    tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap()
}

/// Database files in `dir`, without their `-wal`/`-shm` companions.
fn database_files(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            [".sqlite3", ".sqlite", ".db"]
                .iter()
                .any(|extension| name.ends_with(extension))
        })
        .collect()
}

// Catches: a store still opening its own file, or under another name or extension.
#[test]
fn a_fresh_start_creates_exactly_the_declared_files() {
    let dir = temp_dir();
    let _guard = crate::config::set_config_dir_override(dir.path().to_path_buf());
    legacy::remove_retired_files(dir.path());
    crate::stories::StoryStore::open().unwrap();
    crate::workflows::WorkflowStore::open().unwrap();
    crate::progress::ProgressStore::open().unwrap();
    crate::automations::store::RunStore::open().unwrap();
    crate::workflows::RunStore::open().unwrap();
    crate::mail_subscriptions::MailSubscriptions::default().action(
        dir.path(),
        "peer",
        &serde_json::json!({"action": "subscribe", "subscription_id": "s"}),
    );
    crate::tunnels::audit::AuditLog::open(&dir.path().join(TUNNEL_AUDIT_DB))
        .unwrap()
        .insert(
            "t",
            crate::tunnels::audit::EventKind::Started,
            serde_json::json!({}),
        )
        .unwrap();
    let declared = [
        TUIC_DB,
        PROGRESS_DB,
        AUTOMATION_RUNS_DB,
        WORKFLOW_RUNS_DB,
        MAIL_DB,
        TUNNEL_AUDIT_DB,
    ];
    let expected: BTreeSet<String> = declared.iter().map(|name| name.to_string()).collect();
    assert_eq!(database_files(dir.path()), expected);
}

// Catches: an old store, its WAL or a legacy backup surviving the first start,
// or a log written by this build being deleted on the next start.
#[test]
fn the_first_start_removes_every_old_file_and_later_starts_keep_new_logs() {
    let dir = temp_dir();
    let old = [
        "stories.sqlite3",
        "stories.sqlite3-wal",
        "workflows.sqlite3-shm",
        "managed-launches.sqlite",
        "mcp_usage.sqlite3",
        "mail-subscriptions.db",
        "mail-subscriptions.db-wal",
        "tunnel_audit.db",
        "progress.sqlite3",
        "automation_runs.sqlite3",
        "workflow_runs.sqlite3-wal",
        "automation_runs.sqlite3.legacy-workflows.bak",
        "automations.json.legacy-workflows.bak",
    ];
    for name in old {
        std::fs::write(dir.path().join(name), b"old").unwrap();
    }
    std::fs::write(dir.path().join("config.json"), b"{}").unwrap();
    std::fs::create_dir_all(dir.path().join("ai-sessions")).unwrap();
    std::fs::write(dir.path().join("ai-sessions/s.json"), b"{}").unwrap();

    let mut removed = legacy::remove_retired_files(dir.path());
    removed.sort();
    let mut expected: Vec<String> = old.iter().map(|name| name.to_string()).collect();
    expected.push("ai-sessions/".into());
    expected.sort();
    assert_eq!(removed, expected);
    assert!(dir.path().join("config.json").exists());
    assert!(!dir.path().join("ai-sessions").exists());
    assert!(dir.path().join(TUIC_DB).exists());

    open(&dir.path().join(PROGRESS_DB)).unwrap();
    assert_eq!(
        legacy::remove_retired_files(dir.path()),
        Vec::<String>::new()
    );
    assert!(dir.path().join(PROGRESS_DB).exists());
}

// Catches: two stores sharing tuic.sqlite3 failing with SQLITE_BUSY instead of
// waiting for each other within the busy timeout.
#[test]
fn two_stores_write_tuic_sqlite3_concurrently_without_busy_errors() {
    let dir = temp_dir();
    let path = dir.path().join(TUIC_DB);
    let stories = crate::stories::StoryStore::open_at(&path).unwrap();
    let launches_path = path.clone();
    let mut probe = open(&path).unwrap();
    probe.busy_timeout(Duration::ZERO).unwrap();
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let (writing_tx, writing_rx) = std::sync::mpsc::channel();
    let (plan_finished, wait_for_plan) = std::sync::mpsc::channel();
    let (launch_finished, wait_for_launch) = std::sync::mpsc::channel();
    let started = std::time::Instant::now();
    let trace = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = {
        let trace = trace.clone();
        move |operation: &str, index: usize| {
            trace
                .lock()
                .unwrap()
                .push(format!("{:?}: {operation} {index}", started.elapsed()));
        }
    };
    let launch_record = record.clone();
    let launches = std::thread::spawn(move || -> Result<(), String> {
        for index in 0..200 {
            launch_record("launch open", index);
            let mut conn = open_with(&launches_path, &TUIC_SCHEMA)?;
            launch_record("launch begin", index);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| format!("launch {index} begin: {error}"))?;
            launch_record("launch lock acquired", index);
            if index == 0 {
                locked_tx.send(()).unwrap();
                writing_rx.recv().unwrap();
                // Model a descheduled writer holding the lock, not CPU load.
                // No elapsed-time assertion: the row counts are the oracle.
                std::thread::sleep(Duration::from_millis(100));
            }
            tx.execute(
                "INSERT INTO launches VALUES (?1, '{}', 0, 0)",
                [format!("key-{index}")],
            )
            .map_err(|error| format!("launch {index} insert: {error}"))?;
            launch_record("launch commit", index);
            tx.commit()
                .map_err(|error| format!("launch {index} commit: {error}"))?;
            launch_record("launch lock released", index);
            // The first pair exercises the real busy handler. After that,
            // alternate writes so neither loop can starve the other.
            if index > 0 && launch_finished.send(()).is_err() {
                break;
            }
            if wait_for_plan.recv().is_err() {
                break; // The plan writer reports its own failure below.
            }
        }
        Ok(())
    });
    // Prove the launch writer actually holds SQLite's write lock before the
    // plan writer starts; merely spawning two threads need not cause contention.
    locked_rx.recv().unwrap();
    let busy = probe
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap_err();
    assert_eq!(
        busy.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy)
    );
    writing_tx.send(()).unwrap();
    let mut plan_result = Ok(());
    for index in 0..200 {
        if index > 0 && wait_for_launch.recv().is_err() {
            break; // The launch writer reports its own failure below.
        }
        record("plan insert begin", index);
        if let Err(error) = stories.create_plan(crate::stories::NewPlan {
            project: "/p".into(),
            title: format!("plan {index}"),
            source: "test".into(),
        }) {
            plan_result = Err(format!("plan {index} insert: {error}"));
            record("plan insert failed", index);
            break;
        }
        record("plan insert end", index);
        if plan_finished.send(()).is_err() {
            break; // The launch writer reports its own failure below.
        }
    }
    drop(plan_finished);
    let launch_result = launches.join().unwrap();
    let trace = trace.lock().unwrap().join("\n");
    assert!(
        plan_result.is_ok() && launch_result.is_ok(),
        "plans: {plan_result:?}; launches: {launch_result:?}; busy budget: {BUSY_TIMEOUT:?}\n{trace}"
    );
    let conn = open(&path).unwrap();
    let count = |table: &str| -> i64 {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
    };
    assert_eq!((count("plans"), count("launches")), (200, 200));
}

// Catches: a build silently writing into a database laid out by a newer one.
#[test]
fn a_newer_schema_version_is_refused_and_its_data_kept() {
    let dir = temp_dir();
    let path = dir.path().join("future.sqlite3");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE future(x); INSERT INTO future VALUES (1);")
            .unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
    }
    const ONE: Schema = Schema {
        name: "test",
        migrations: &[&["CREATE TABLE t(x)"]],
    };
    let error = open_with(&path, &ONE).unwrap_err();
    assert!(error.contains("schema version 2"), "{error}");
    let kept: i64 = Connection::open(&path)
        .unwrap()
        .query_row("SELECT count(*) FROM future", [], |row| row.get(0))
        .unwrap();
    assert_eq!(kept, 1);
}

// Catches: a migration rerun on a migrated file, or a later migration skipped.
#[test]
fn migrations_run_in_order_once() {
    let dir = temp_dir();
    let path = dir.path().join("m.sqlite3");
    const FIRST: Schema = Schema {
        name: "test",
        migrations: &[&["CREATE TABLE a(x)"]],
    };
    const SECOND: Schema = Schema {
        name: "test",
        migrations: &[&["CREATE TABLE a(x)"], &["CREATE TABLE b(x)"]],
    };
    open_with(&path, &FIRST).unwrap();
    // A second process would prepare again: simulate it with a fresh file key.
    let mut conn = open(&path).unwrap();
    migrate(&mut conn, &SECOND).unwrap();
    migrate(&mut conn, &SECOND).unwrap();
    assert_eq!(user_version(&conn).unwrap(), 2);
}

/// Every table and index of a migrated file, with the SQL that created it.
fn layout(conn: &Connection) -> Vec<(String, String)> {
    let mut query = conn
        .prepare("SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
        .unwrap();
    query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

// Catches: a workflow-runs table still created on first use outside the
// migration list, and the migration that adopts those tables failing on, or
// changing the layout of, a file where they already exist with data.
#[test]
fn workflow_runs_migrations_own_every_table_and_adopt_lazily_created_ones() {
    let dir = temp_dir();
    let mut fresh = open(&dir.path().join("fresh.sqlite3")).unwrap();
    migrate(&mut fresh, &WORKFLOW_RUNS_SCHEMA).unwrap();
    let tables: BTreeSet<String> = fresh
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let expected: BTreeSet<String> = [
        "neutral_workflow_runs",
        "neutral_workflow_events",
        "neutral_run_summaries",
        "neutral_native_bindings",
        "neutral_effect_resources",
        "neutral_run_mail_intents",
        "neutral_run_escalations",
        "neutral_trigger_mapping_waits",
        "neutral_trigger_intents",
        "neutral_trigger_resources",
        "neutral_trigger_self_events",
        "neutral_trigger_self_writes",
        "neutral_trigger_self_heads",
        "neutral_trigger_baselines",
        "neutral_github_sources",
        "native_review_policies",
        "native_review_admissions",
        "native_policy_checks",
        "native_batch_receipts",
        "native_batch_cohorts",
        "native_batch_members",
        "native_batch_pins",
        "native_batch_verdicts",
        "native_story_proposal_caps",
        "native_story_proposal_reservations",
        "native_worker_allocations",
        "native_worker_merges",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(tables, expected);

    // A file from the previous build: its version, plus the tables that build
    // created on first use, holding rows.
    let mut old = open(&dir.path().join("old.sqlite3")).unwrap();
    let previous = Schema {
        name: WORKFLOW_RUNS_SCHEMA.name,
        migrations: &WORKFLOW_RUNS_SCHEMA.migrations[..5],
    };
    migrate(&mut old, &previous).unwrap();
    for sql in [
        workflow_runs::TRIGGERS,
        workflow_runs::REVIEW_POLICY,
        workflow_runs::BATCH,
        workflow_runs::STORY_PROPOSALS,
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO neutral_trigger_baselines VALUES ('p','b',3)",
        [],
    )
    .unwrap();
    old.execute(
        "INSERT INTO native_batch_receipts VALUES ('r','e','{}')",
        [],
    )
    .unwrap();
    migrate(&mut old, &WORKFLOW_RUNS_SCHEMA).unwrap();
    assert_eq!(
        user_version(&old).unwrap(),
        WORKFLOW_RUNS_SCHEMA.migrations.len() as i64
    );
    assert_eq!(layout(&old), layout(&fresh));
    let kept: (i64, String) = old
        .query_row(
            "SELECT (SELECT revision FROM neutral_trigger_baselines WHERE project='p'),
                    (SELECT receipt FROM native_batch_receipts WHERE run='r')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(kept, (3, "{}".to_owned()));
}
