use super::neutral_execution_tests::fixture_with;
use super::runtime::RuntimeOwner;
use crate::workflows::{WorkflowStore, catalog::WorkflowCatalog, gitlab::*, trigger::*};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

// Catches: a GitLab snapshot mapping the wrong subject, bypassing the shared
// installed schema, or a different delivery ID starting another run after restart.
#[test]
fn documented_mr_event_uses_shared_mapping_and_durable_generation_dedup() {
    let (dir, owner, run, _) = fixture_with(20, false, |_, _, _| {});
    let workflows = WorkflowStore::open_at(&dir.path().join("definitions.sqlite3")).unwrap();
    let mut catalog = WorkflowCatalog::new();
    let mut handlers = BTreeSet::new();
    for descriptor in &run.run.closure.descriptors {
        handlers.insert(descriptor.handler.clone());
        catalog.register(descriptor.clone()).unwrap();
    }
    let docs: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gitlab-workflow/documented.json"
    ))
    .unwrap();
    let raw = &docs["merge_request_event"];
    let install = GitLabInstall::new(
        "https://gitlab.example.invalid/api/v4/".into(),
        raw["project"]["id"].as_u64().unwrap(),
        "account".into(),
    )
    .unwrap();
    let first = event::normalize(&install, "original-delivery", raw)
        .unwrap()
        .trigger()
        .unwrap();
    let draft = TriggerBindingDraft {
        standing_grant: None,
        id: "gitlab-mr-review".into(),
        publication: run.run.request.publication.clone(),
        source: TriggerSource::Gitlab,
        schedule: None,
        kind: "merge_request".into(),
        resource_prefix: format!("{}:mr:", install.connector.id),
        events: BTreeSet::from([first.event.clone()]),
        filters: BTreeMap::new(),
        ignored_actors: BTreeSet::new(),
        mapping: TriggerMapping {
            inputs: BTreeMap::from([("initial".into(), "mr".into())]),
            subject: BTreeMap::new(),
        },
        limits: run.run.request.limits,
    };
    // Catches accepting a prefix for a different object kind, which can never admit this event.
    let mut invalid = draft.clone();
    invalid.resource_prefix = format!("{}:issue:", install.connector.id);
    assert!(
        workflows
            .preview_neutral_trigger_mapping("/project", &invalid, &first, &catalog, &handlers)
            .unwrap_err()
            .contains("does not match binding kind")
    );
    assert!(
        workflows
            .save_neutral_trigger_binding("/project", 0, invalid, &catalog, &handlers)
            .unwrap_err()
            .contains("does not match binding kind")
    );
    let saved = workflows
        .save_neutral_trigger_binding("/project", 0, draft, &catalog, &handlers)
        .unwrap();
    let preview = workflows
        .preview_neutral_trigger_mapping("/project", &saved.draft, &first, &catalog, &handlers)
        .unwrap();
    assert_eq!(preview.inputs["initial"], raw["object_attributes"]["iid"]);
    workflows
        .enable_neutral_trigger_binding(
            "/project",
            &saved.draft.id,
            saved.revision,
            true,
            &preview.overlaps,
            &catalog,
            &handlers,
        )
        .unwrap();
    let admitted = owner
        .admit_trigger(&workflows, &catalog, &handlers, "/project", first.clone())
        .unwrap();
    assert_eq!(admitted.len(), 1);
    let original = admitted[0].run_id.clone().unwrap();
    assert_eq!(
        owner.store.neutral_run(&original).unwrap().inputs["initial"],
        json!(first.values["mr"])
    );
    drop(owner);
    let reopened = RuntimeOwner::acquire(&dir.path().join("runs.sqlite3")).unwrap();
    let redelivery = event::normalize(&install, "different-delivery", raw)
        .unwrap()
        .trigger()
        .unwrap();
    let duplicate = reopened
        .admit_trigger(&workflows, &catalog, &handlers, "/project", redelivery)
        .unwrap();
    assert_eq!(duplicate.len(), 1);
    assert_eq!(duplicate[0].run_id.as_ref(), Some(&original));
}

// Catches: saved GitLab trigger never starts a run; repeated polling duplicates a
// generation, or an exact issue 1 binding accidentally also admits issue 10.
#[test]
fn recorded_poll_snapshot_starts_one_matching_run() {
    let f = super::neutral_trigger_fixture::fixture();
    let recorded: Value = serde_json::from_str(include_str!(
        "../../../../plugins/gitlab/fixtures/recorded.json"
    ))
    .unwrap();
    let install = GitLabInstall::new(
        "https://gitlab.example.invalid:8443/api/v4/".into(),
        1,
        "account".into(),
    )
    .unwrap();
    let issue = &recorded["issue"];
    let event = event::poll_snapshot(&install, "issue", issue)
        .unwrap()
        .trigger()
        .unwrap();
    let mut draft = f.draft.clone();
    draft.source = TriggerSource::Gitlab;
    draft.resource_prefix = event.resource.clone();
    draft.events = [event.event.clone(), "closed".into()].into();
    draft.mapping.inputs = BTreeMap::from([("initial".into(), "issue".into())]);
    let saved = f
        .workflows
        .save_neutral_trigger_binding("/project", 0, draft, &f.catalog, &f.handlers)
        .unwrap();
    let preview = f
        .workflows
        .preview_neutral_trigger_mapping("/project", &saved.draft, &event, &f.catalog, &f.handlers)
        .unwrap();
    f.workflows
        .enable_neutral_trigger_binding(
            "/project",
            &saved.draft.id,
            saved.revision,
            true,
            &preview.overlaps,
            &f.catalog,
            &f.handlers,
        )
        .unwrap();
    // Catches the first post-baseline scan starting a run for an unchanged generation.
    f.owner
        .retain_trigger_baseline(
            &f.workflows,
            &f.catalog,
            &f.handlers,
            "/project",
            event.clone(),
        )
        .unwrap();
    assert_eq!(
        f.owner
            .admit_trigger(
                &f.workflows,
                &f.catalog,
                &f.handlers,
                "/project",
                event.clone()
            )
            .unwrap(),
        []
    );
    let mut changed_row = issue.clone();
    changed_row["state"] = json!("closed");
    let event = event::poll_snapshot(&install, "issue", &changed_row)
        .unwrap()
        .trigger()
        .unwrap();
    let first = f
        .owner
        .admit_trigger(
            &f.workflows,
            &f.catalog,
            &f.handlers,
            "/project",
            event.clone(),
        )
        .unwrap();
    assert_eq!(first.len(), 1);
    let run = first[0].run_id.clone().unwrap();
    assert_eq!(
        f.owner.store.neutral_run(&run).unwrap().inputs["initial"],
        issue["iid"]
    );
    let duplicate = f
        .owner
        .admit_trigger(
            &f.workflows,
            &f.catalog,
            &f.handlers,
            "/project",
            event.clone(),
        )
        .unwrap();
    assert_eq!(duplicate.len(), 1);
    assert_eq!(duplicate[0].run_id.as_ref(), Some(&run));
    let mut other = event;
    other.resource.push('0');
    other.generation = "another-resource-generation".into();
    let admitted = f
        .owner
        .admit_trigger(&f.workflows, &f.catalog, &f.handlers, "/project", other)
        .unwrap();
    assert_eq!(admitted.len(), 0);
}

// Catches: the producer adapting a guessed REST shape instead of recorded
// issue/MR/pipeline responses, or accepting a contradictory installed project.
#[test]
fn recorded_poll_shapes_and_hierarchical_prefixes_are_admitted() {
    let recorded: Value = serde_json::from_str(include_str!(
        "../../../../plugins/gitlab/fixtures/recorded.json"
    ))
    .unwrap();
    let install = GitLabInstall::new(
        "https://gitlab.example.invalid:8443/api/v4/".into(),
        1,
        "account".into(),
    )
    .unwrap();
    for (kind, key, family) in [
        ("issue", "issue", "issue"),
        ("merge_request", "mr", "mr"),
        ("pipeline", "pipelines", "pipeline"),
    ] {
        let event = event::poll_snapshot(
            &install,
            kind,
            if key == "pipelines" {
                &recorded[key][0]
            } else {
                &recorded[key]
            },
        )
        .unwrap();
        let prefix = format!("gitlab:account:1:{family}:");
        assert_eq!(
            event::resource_prefix(prefix.trim_end_matches(':')).unwrap(),
            prefix
        );
        assert!(event::resource_matches(&prefix, &event.resource));
        assert!(!event::resource_matches("gitlab:other:1:", &event.resource));
        let mut wrong = if key == "pipelines" {
            recorded[key][0].clone()
        } else {
            recorded[key].clone()
        };
        wrong["project_id"] = json!(2);
        assert!(
            event::poll_snapshot(&install, kind, &wrong)
                .unwrap_err()
                .contains("another installed project")
        );
    }
    for malformed in [
        "gitlab:account:0:",
        "gitlab:account:1:mr:01",
        "gitlab:account:1:other:",
        "github:account:1:",
    ] {
        assert!(event::resource_prefix(malformed).is_err(), "{malformed}");
    }
}
