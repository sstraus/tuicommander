//! One binding that cannot start must not stop the other bindings of its project.
use super::neutral_trigger_fixture::*;
use crate::workflows::trigger::*;

/// A second enabled binding on publication revision 2, next to `binding-a` on revision 1.
fn two_bindings(f: &Fixture) {
    let first = f.enable(f.draft.clone(), 0);
    let definition = f
        .workflows
        .get_neutral_publication(
            "/project",
            &first.draft.publication.id,
            first.draft.publication.revision,
            &f.catalog,
            &f.handlers,
        )
        .unwrap()
        .definition;
    let publication = f
        .workflows
        .save_neutral_publication(
            "/project",
            &first.draft.publication.id,
            first.draft.publication.revision,
            definition,
            &f.catalog,
            &f.handlers,
        )
        .unwrap();
    let mut second = f.draft.clone();
    second.id = "binding-b".into();
    second.publication.revision = publication.revision;
    let second = f
        .workflows
        .save_neutral_trigger_binding("/project", 0, second, &f.catalog, &f.handlers)
        .unwrap();
    let overlaps = f
        .workflows
        .preview_neutral_trigger_mapping(
            "/project",
            &second.draft,
            &event(),
            &f.catalog,
            &f.handlers,
        )
        .unwrap()
        .overlaps;
    let second = f
        .workflows
        .enable_neutral_trigger_binding(
            "/project",
            &second.draft.id,
            second.revision,
            true,
            &overlaps,
            &f.catalog,
            &f.handlers,
        )
        .unwrap();
    f.complete_empty_poll(&second);
}

fn admit(f: &Fixture) -> Result<Vec<TriggerAdmission>, String> {
    f.owner
        .admit_trigger(&f.workflows, &f.catalog, &f.handlers, "/project", event())
}

// Catches #179: a `?` on the first binding's request aborting admission of every
// binding after it, so one retired publication starves its siblings forever.
#[test]
fn a_binding_whose_publication_is_gone_does_not_block_its_siblings() {
    let f = fixture();
    two_bindings(&f);
    let conn = crate::db::open_with(
        &f._dir.path().join("definitions.sqlite3"),
        &crate::db::TUIC_SCHEMA,
    )
    .unwrap();
    conn.execute(
        "DELETE FROM neutral_workflow_publications WHERE revision=1",
        [],
    )
    .unwrap();
    let admitted = admit(&f).unwrap();
    assert_eq!(
        admitted
            .iter()
            .map(|a| a.binding_id.as_str())
            .collect::<Vec<_>>(),
        ["binding-b"]
    );
    assert!(admitted[0].run_id.is_some());
}

// Catches #179: a retained intent that can never start aborting the flush that
// runs first in every admission, so no binding of the project admits again.
#[test]
fn a_pending_intent_that_cannot_start_does_not_block_other_admissions() {
    let f = fixture();
    two_bindings(&f);
    let binding = f
        .workflows
        .stored_neutral_trigger_bindings("/project")
        .unwrap()
        .into_iter()
        .find(|b| b.draft.id == "binding-a")
        .unwrap();
    let mut request = super::neutral_triggers::trigger_request(
        &f.workflows,
        &f.catalog,
        &f.handlers,
        "/project",
        &binding,
        &event(),
    )
    .unwrap();
    request.publication.revision = 99;
    let mut stuck = event();
    stuck.resource = "github:octo-org/example/issue/1".into();
    f.owner
        .store
        .reserve_trigger("/project", "binding-a", stuck, request, "")
        .unwrap();
    let admitted = admit(&f).unwrap();
    assert!(
        admitted
            .iter()
            .any(|a| a.binding_id == "binding-b" && a.run_id.is_some())
    );
}
