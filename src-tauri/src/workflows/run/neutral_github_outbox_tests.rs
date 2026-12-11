use super::neutral_trigger_fixture::*;
use crate::workflows::{github_event::from_rest, github_trigger::GithubResource};
use serde_json::{Value, json};

const REPO: &str = "octo-org/example";

fn raw(number: i64) -> Value {
    let mut raw: Value =
        serde_json::from_str(include_str!("../fixtures/github-issue-rest.json")).unwrap();
    raw["number"] = json!(number);
    raw
}
fn tick(
    f: &Fixture,
    project: &str,
    numbers: &[i64],
) -> Vec<crate::workflows::trigger::TriggerAdmission> {
    f.owner
        .admit_github_batch(
            &f.workflows,
            &f.catalog,
            &f.handlers,
            project,
            REPO,
            GithubResource::Issue,
            numbers
                .iter()
                .map(|n| from_rest(REPO, GithubResource::Issue, &raw(*n)).unwrap())
                .collect(),
        )
        .unwrap()
}
fn count(f: &Fixture, sql: &str) -> i64 {
    f.owner
        .store
        .trigger_connection()
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

// Catches: every 60 s tick rewriting each unchanged source row and replaying
// every retained event into admission.
#[test]
fn unchanged_second_tick_writes_no_source_and_admits_nothing() {
    let f = fixture();
    f.enable(f.draft.clone(), 0);
    assert!(
        !tick(&f, "/project", &[1347]).is_empty(),
        "precondition: the first tick admits"
    );
    f.owner
        .store
        .trigger_connection()
        .unwrap()
        .execute_batch(
            "CREATE TABLE writes(t TEXT);
             CREATE TRIGGER s_ins AFTER INSERT ON neutral_github_sources BEGIN INSERT INTO writes VALUES('s'); END;
             CREATE TRIGGER s_upd AFTER UPDATE ON neutral_github_sources BEGIN INSERT INTO writes VALUES('s'); END;
             CREATE TRIGGER i_ins AFTER INSERT ON neutral_trigger_intents BEGIN INSERT INTO writes VALUES('i'); END;
             CREATE TRIGGER i_upd AFTER UPDATE ON neutral_trigger_intents BEGIN INSERT INTO writes VALUES('i'); END;
             CREATE TRIGGER r_upd AFTER UPDATE ON neutral_trigger_resources BEGIN INSERT INTO writes VALUES('r'); END;",
        )
        .unwrap();
    assert!(
        tick(&f, "/project", &[1347]).is_empty(),
        "unchanged tick re-admitted"
    );
    assert_eq!(
        count(&f, "SELECT COUNT(*) FROM writes"),
        0,
        "unchanged tick wrote"
    );
}

// Catches: a crash between normalize and admission losing the event, or the
// retry admitting it twice.
#[test]
fn event_written_but_not_admitted_is_admitted_once_on_the_next_tick() {
    let f = fixture();
    f.enable(f.draft.clone(), 0);
    f.owner
        .store
        .normalize_github(
            from_rest(REPO, GithubResource::Issue, &raw(1347)).unwrap(),
            None,
        )
        .unwrap();
    let first = tick(&f, "/project", &[1347]);
    assert!(first.iter().any(|a| a.run_id.is_some()));
    assert!(tick(&f, "/project", &[1347]).is_empty(), "admitted twice");
    assert_eq!(
        count(
            &f,
            "SELECT COUNT(*) FROM neutral_trigger_intents WHERE replay_id=''"
        ),
        1
    );
}

// Catches: the outbox marker hiding retained resources from a binding enabled
// after they were admitted for the project.
#[test]
fn new_binding_baselines_every_retained_resource_after_events_were_admitted() {
    let f = fixture();
    assert!(
        tick(&f, "/project", &[1347, 1348]).is_empty(),
        "no binding yet"
    );
    f.enable_without_baseline(f.draft.clone(), 0);
    assert!(
        tick(&f, "/project", &[1347, 1348]).is_empty(),
        "baseline must not start runs"
    );
    for number in [1347, 1348] {
        let baseline = f
            .owner
            .store
            .trigger_original(
                "/project",
                "binding-a",
                &format!("github:octo-org/example/issue/{number}"),
                "1",
            )
            .unwrap();
        assert_eq!(baseline.admission.disposition, "baseline");
    }
}

// Catches: deleting a source that still has work to do, or never deleting one.
#[test]
fn unavailable_source_is_pruned_after_seven_days_unless_it_has_pending_work() {
    use chrono::Utc;
    let f = fixture();
    f.enable(f.draft.clone(), 0);
    tick(&f, "/project", &[1347]);
    let store = &f.owner.store;
    let projects = ["/project".to_string()];
    let age = |days: i64| {
        let since = (Utc::now() - chrono::Duration::days(days)).to_rfc3339();
        store
            .trigger_connection()
            .unwrap()
            .execute(
                "UPDATE neutral_github_sources SET document=json_set(document,'$.unavailable_since',?1)",
                [since],
            )
            .unwrap();
    };
    let rows = || count(&f, "SELECT COUNT(*) FROM neutral_github_sources");
    store
        .retire_github_source(REPO, GithubResource::Issue, 1347)
        .unwrap();
    age(6);
    store
        .prune_github_sources(REPO, GithubResource::Issue, &projects, Utc::now())
        .unwrap();
    assert_eq!(rows(), 1, "pruned at 6 days");
    age(8);
    let prune = |projects: &[String]| {
        store
            .prune_github_sources(REPO, GithubResource::Issue, projects, Utc::now())
            .unwrap();
    };
    let sql = |statement: &str| {
        store
            .trigger_connection()
            .unwrap()
            .execute(statement, [])
            .unwrap();
    };
    prune(&projects);
    assert_eq!(rows(), 1, "pruned while a running run holds the resource");
    sql("UPDATE neutral_trigger_resources SET active_run=NULL");
    prune(&["/project".to_string(), "/other".to_string()]);
    assert_eq!(
        rows(),
        1,
        "pruned with an unadmitted event pending for /other"
    );
    sql("UPDATE neutral_trigger_resources SET pending_receipt='r'");
    prune(&projects);
    assert_eq!(rows(), 1, "pruned with a waiting intent");
    sql("UPDATE neutral_trigger_resources SET pending_receipt=NULL");
    prune(&projects);
    assert_eq!(rows(), 0, "not pruned at 8 days with nothing pending");
}

// Catches a failed mapping being acknowledged project-wide, a baseline error
// starving another binding, and manual PR starts bypassing the poll receipt.
#[test]
fn binding_failures_retry_and_manual_heads_share_the_trigger_receipt() {
    let f = fixture();
    let a = f.enable(f.draft.clone(), 0);
    let mut b = f.draft.clone();
    b.id = "binding-b".into();
    f.enable(b, 0);
    let conn = f.workflows.connect().unwrap();
    let original: String = conn
        .query_row(
            "SELECT document FROM neutral_trigger_bindings WHERE id=?1",
            [&a.draft.id],
            |row| row.get(0),
        )
        .unwrap();
    conn.execute("UPDATE neutral_trigger_bindings SET document=json_set(document,'$.draft.publication.id','missing') WHERE id=?1", [&a.draft.id]).unwrap();
    tick(&f, "/project", &[1347]);
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM neutral_trigger_intents WHERE binding_id='binding-b' AND run_id IS NOT NULL"
        ),
        1
    );
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM neutral_trigger_intents WHERE binding_id='binding-a' AND run_id IS NOT NULL"
        ),
        0
    );
    assert_eq!(
        f.owner
            .store
            .trigger_mapping_waits("/project")
            .unwrap()
            .len(),
        1
    );
    // The source may advance and replace its current-generation events while a
    // binding is unavailable. Retry must use the per-binding retained event.
    f.owner
        .store
        .trigger_connection()
        .unwrap()
        .execute(
            "UPDATE neutral_github_sources SET document=json_set(document,'$.events',json('[]'))",
            [],
        )
        .unwrap();
    conn.execute(
        "UPDATE neutral_trigger_bindings SET document=?2 WHERE id=?1",
        rusqlite::params![a.draft.id, original],
    )
    .unwrap();
    tick(&f, "/project", &[1347]);
    tick(&f, "/project", &[1347]);
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM neutral_trigger_intents WHERE run_id IS NOT NULL"
        ),
        2
    );

    let f = fixture();
    let a = f.enable_without_baseline(f.draft.clone(), 0);
    let mut b = f.draft.clone();
    b.id = "binding-b".into();
    let b = f.enable_without_baseline(b, 0);
    f.workflows.connect().unwrap().execute("UPDATE neutral_trigger_bindings SET document=json_set(document,'$.draft.publication.id','missing') WHERE id=?1", [&a.draft.id]).unwrap();
    tick(&f, "/project", &[1347]);
    assert!(
        !f.owner
            .store
            .trigger_baseline_ready("/project", &a.draft.id, a.revision)
            .unwrap()
    );
    assert!(
        f.owner
            .store
            .trigger_baseline_ready("/project", &b.draft.id, b.revision)
            .unwrap()
    );

    let f = fixture();
    let mut draft = f.draft.clone();
    draft.kind = "pull_request".into();
    let binding = f.enable(draft, 0);
    let event = pr_event("1", 'a');
    let admitted = f.admit(event.clone());
    let mut manual = event;
    manual.generation = "manual".into();
    manual.event = "manual".into();
    let request = super::neutral_triggers::trigger_request(
        &f.workflows,
        &f.catalog,
        &f.handlers,
        "/project",
        &binding,
        &manual,
    )
    .unwrap();
    let receipt = f
        .owner
        .store
        .reserve_trigger("/project", &binding.draft.id, manual, request, "")
        .unwrap();
    assert_eq!(receipt.admission.run_id, admitted[0].run_id);
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM neutral_trigger_intents WHERE run_id IS NOT NULL"
        ),
        1
    );
}
