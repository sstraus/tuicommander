use super::*;

fn store() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::Builder::new()
        .tempdir_in(crate::test_support::test_temp_root())
        .unwrap();
    let path = dir.path().join(crate::db::TUIC_DB);
    (dir, path)
}

fn event(category: &str, title: &str, text: &str, repo: Option<&str>) -> NewEvent {
    NewEvent {
        category: category.into(),
        kind: "k".into(),
        title: title.into(),
        text: text.into(),
        detail: None,
        repo_path: repo.map(Into::into),
        link: None,
        dedup_key: None,
    }
}

fn row(id: &str, ts_ms: i64, category: &str, repo: &str, run_id: Option<&str>) -> TimelineEvent {
    TimelineEvent {
        id: id.into(),
        ts_ms,
        category: category.into(),
        kind: "k".into(),
        title: "Claude".into(),
        text: "done · Splits resizable".into(),
        detail: Some("ran 28s".into()),
        repo_path: Some(repo.into()),
        link: None,
        run: None,
        run_id: run_id.map(Into::into),
    }
}

// Catches: rows coming back oldest first, or lost across a reopen.
#[test]
fn stored_rows_come_back_newest_first() {
    let (_dir, path) = store();
    record(&path, &event("git", "Git", "first", None), 1_000).unwrap();
    record(&path, &event("git", "Git", "second", None), 2_000).unwrap();
    let rows = stored(&path, &TimelineQuery::default(), 10).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        ["second", "first"]
    );
}

// Catches: a typo'd category becoming a row no filter ever shows.
#[test]
fn rejects_an_unknown_category_and_an_empty_row() {
    let (_dir, path) = store();
    assert!(record(&path, &event("sidebar", "x", "y", None), 1).is_err());
    assert!(record(&path, &event("git", " ", " ", None), 1).is_err());
}

// Catches: the link of a row (terminal to focus, run to open) being dropped on the way out.
#[test]
fn a_row_keeps_its_link() {
    let (_dir, path) = store();
    let mut e = event("agents", "Claude", "done", None);
    e.link = Some(TimelineLink {
        kind: "terminal".into(),
        target: "pty-1".into(),
    });
    record(&path, &e, 1_000).unwrap();
    assert_eq!(
        stored(&path, &TimelineQuery::default(), 1).unwrap()[0].link,
        e.link
    );
}

// Catches: the category filter, repo scope and search not narrowing together.
#[test]
fn query_filters_by_category_repo_and_text() {
    let a = row("a", 1, "agents", "/r1", None);
    let g = row("g", 2, "git", "/r1", None);
    let other_repo = row("o", 3, "agents", "/r2", None);
    let q = |category: Option<&str>, repo: Option<&str>, text: Option<&str>| TimelineQuery {
        category: category.map(Into::into),
        repo_path: repo.map(Into::into),
        query: text.map(Into::into),
        limit: None,
        ..Default::default()
    };
    assert!(q(Some("agents"), None, None).matches(&a));
    assert!(!q(Some("agents"), None, None).matches(&g));
    assert!(!q(None, Some("/r1"), None).matches(&other_repo));
    assert!(q(None, None, Some("SPLITS")).matches(&a));
    assert!(!q(None, None, Some("nothing like it")).matches(&a));
}

// Catches: the Workflows filter hiding the agent rows written inside a run.
#[test]
fn workflows_filter_keeps_agent_rows_tied_to_a_run() {
    let tied = row("a", 1, "agents", "/r1", Some("run-1"));
    let free = row("b", 1, "agents", "/r1", None);
    let q = TimelineQuery {
        category: Some("workflows".into()),
        ..Default::default()
    };
    assert!(q.matches(&tied));
    assert!(!q.matches(&free));
}

// Catches: same-repo concurrent runs or unrelated agents taking credit for another worker's reports.
#[test]
fn workflows_filter_keeps_only_exact_worker_run_membership() {
    let (dir, path) = store();
    let _config = crate::config::set_config_dir_override(dir.path().to_path_buf());
    let conn = open(&path).unwrap();
    for (session, run) in [("pty-a", "run-a"), ("pty-b", "run-b")] {
        let launch = serde_json::json!({"session_id": session, "worker": {"run": {"id": run, "project": "/repo"}}});
        conn.execute(
            "INSERT INTO launches VALUES (?1, ?2, 0, 100)",
            params![session, launch.to_string()],
        )
        .unwrap();
    }
    for (session, repo) in [
        ("pty-a", "/worktree-a"),
        ("pty-b", "/worktree-b"),
        ("unrelated", "/repo"),
    ] {
        let mut row = event("agents", session, "finished", Some(repo));
        row.link = Some(TimelineLink {
            kind: "terminal".into(),
            target: session.into(),
        });
        record(&path, &row, 100).unwrap();
        crate::progress::ProgressStore::open()
            .unwrap()
            .record_for_pty(
                repo,
                &crate::progress::NewProgressEntry {
                    kind: crate::progress::ProgressKind::Done,
                    text: format!("report from {session}"),
                    step: None,
                    agent_name: None,
                },
                Some(session),
            )
            .unwrap();
    }
    let query = TimelineQuery {
        category: Some("workflows".into()),
        repo_path: Some("/repo".into()),
        ..Default::default()
    };
    let rows = list(&path, &query).unwrap();
    let mut bound: Vec<_> = rows
        .iter()
        .map(|row| (row.text.as_str(), row.run_id.as_deref()))
        .collect();
    bound.sort_unstable();
    assert_eq!(
        bound,
        [
            ("done · report from pty-a", Some("run-a")),
            ("done · report from pty-b", Some("run-b")),
            ("finished", Some("run-a")),
            ("finished", Some("run-b")),
        ]
    );
}

// Catches: the limit being ignored, so the bell loads the whole history.
#[test]
fn list_honours_the_limit() {
    let (_dir, path) = store();
    for n in 0..5 {
        record(
            &path,
            &event("git", "Git", &format!("e{n}"), None),
            1_000 + n,
        )
        .unwrap();
    }
    let limited = TimelineQuery {
        limit: Some(2),
        ..Default::default()
    };
    let events = stored(&path, &limited, limited.limit()).unwrap();
    assert_eq!(events.len(), 2);
}

// Catches: the category, repo or search filter running after the row cap, so a
// git row older than the newest MAX_LIMIT agent rows vanishes from its filter.
#[test]
fn filters_reach_rows_older_than_the_row_cap() {
    let (_dir, path) = store();
    record(
        &path,
        &event("git", "Git", "rebased 50%_done", Some("/r1")),
        1,
    )
    .unwrap();
    let launch = serde_json::json!({"session_id": "worker", "worker": {"run": {"id": "run", "project": "/r2"}}});
    open(&path)
        .unwrap()
        .execute(
            "INSERT INTO launches VALUES (?1, ?2, 0, 100)",
            params!["worker", launch.to_string()],
        )
        .unwrap();
    for n in 2..6 {
        let mut row = event("agents", "Worker", "done", Some("/r2"));
        row.link = Some(TimelineLink {
            kind: "terminal".into(),
            target: "worker".into(),
        });
        record(&path, &row, n).unwrap();
    }
    for n in 0..MAX_LIMIT as i64 + 5 {
        record(
            &path,
            &event("agents", "Claude", "done", Some("/r2")),
            10 + n,
        )
        .unwrap();
    }
    let by = |category: Option<&str>, repo: Option<&str>, text: Option<&str>| TimelineQuery {
        category: category.map(Into::into),
        repo_path: repo.map(Into::into),
        query: text.map(Into::into),
        limit: None,
        ..Default::default()
    };
    for filter in [
        by(Some("git"), None, None),
        by(None, Some("/r1"), None),
        by(None, None, Some("50%_D")),
    ] {
        let rows = stored(&path, &filter, MAX_LIMIT).unwrap();
        assert_eq!(rows.len(), 1, "{filter:?}");
        assert_eq!(rows[0].text, "rebased 50%_done");
    }
    // `%` and `_` match literally, not as wildcards.
    assert_eq!(
        stored(&path, &by(None, None, Some("50x")), MAX_LIMIT).unwrap(),
        [] as [crate::timeline::TimelineEvent; 0]
    );
    // The Workflows filter finds older bound agents without counting newer unbound agents.
    let workflows = stored(&path, &by(Some("workflows"), None, None), 3).unwrap();
    assert_eq!(workflows.len(), 3);
    assert!(
        workflows
            .iter()
            .all(|row| row.run_id.as_deref() == Some("run"))
    );
}

#[test]
fn records_with_the_same_dedup_key_produce_one_row() {
    let (_dir, path) = store();
    let keyed = |key: Option<&str>| NewEvent {
        dedup_key: key.map(Into::into),
        ..event("git", "Worktree: feat", "created", Some("/repo"))
    };
    let first = record(&path, &keyed(Some("wt:abc")), 1_000).unwrap();
    let second = record(&path, &keyed(Some("wt:abc")), 2_000).unwrap();
    assert_eq!(first, second, "the repeat returns the row already recorded");
    record(&path, &keyed(Some("wt:other")), 3_000).unwrap();
    record(&path, &keyed(None), 4_000).unwrap();
    record(&path, &keyed(None), 5_000).unwrap();
    let rows = list(&path, &TimelineQuery::default()).unwrap();
    assert_eq!(
        rows.len(),
        4,
        "one keyed row per key, unkeyed rows always insert"
    );
}

#[test]
fn a_pr_transition_writes_one_row_from_rust() {
    use crate::github_poller::PrTransition;
    let (_dir, path) = store();
    let merged = PrTransition::CiFailed {
        repo_path: "/repo".into(),
        branch: "feat".into(),
        pr_number: 7,
        title: "Add thing".into(),
    };
    let row = sources::pr_event(&merged, Some("https://github.com/o/r/pull/7")).unwrap();
    record(&path, &row, 1_000).unwrap();
    let rows = list(&path, &TimelineQuery::default()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "PR #7");
    assert_eq!(rows[0].text, "ci failed · Add thing");
    assert_eq!(rows[0].detail.as_deref(), Some("feat"));
    assert_eq!(
        rows[0].link.as_ref().unwrap().target,
        "https://github.com/o/r/pull/7"
    );
    let pushed = PrTransition::Pushed {
        repo_path: "/repo".into(),
        branch: "feat".into(),
        pr_number: 7,
        title: "t".into(),
        head_ref_oid: "h".into(),
        author: "a".into(),
    };
    assert!(
        sources::pr_event(&pushed, None).is_none(),
        "watcher-only transitions are not rows"
    );
}

// Catches: acknowledging one error clearing every error or deleting history.
#[test]
fn opening_one_system_error_clears_only_its_badge() {
    let (_dir, path) = store();
    let mut error = event("system", "Error", "needs attention", None);
    error.kind = "system-error".into();
    error.dedup_key = Some("first".into());
    let first = record(&path, &error, 1_000).unwrap();
    error.dedup_key = Some("second".into());
    record(&path, &error, 2_000).unwrap();
    record(&path, &event("system", "Notice", "FYI", None), 3_000).unwrap();
    assert_eq!(pending_errors(&path).unwrap(), 2);
    acknowledge(&path, first).unwrap();
    assert_eq!(pending_errors(&path).unwrap(), 1);
    error.dedup_key = Some("first".into());
    assert_eq!(record(&path, &error, 4_000).unwrap(), first);
    assert_eq!(pending_errors(&path).unwrap(), 1);
    assert_eq!(
        stored(&path, &TimelineQuery::default(), 10).unwrap().len(),
        3
    );
}
