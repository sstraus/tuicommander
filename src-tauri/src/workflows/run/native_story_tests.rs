use super::native_story::{StoryRequest, transition};
use super::native_test_support::Fixture;
use super::neutral_effects::{EffectCommand, EffectOutcome};
use super::neutral_execution::{NeutralResult, NeutralStatus};
use crate::stories::{NewPlan, NewStory, StoryCommand, StoryOrigin, StoryStore};

// Catches adapter bypass of native story revision checks and status rules.
#[tokio::test]
async fn native_story_adapter_keeps_revision_checks_and_domain_transitions() {
    let f = Fixture::new();
    let stories = StoryStore::open_at(&f.dir.path().join("stories.sqlite3")).unwrap();
    let plan = stories
        .create_plan(NewPlan {
            project: f.context.workspace_path().to_string_lossy().into_owned(),
            title: "Native fixture".into(),
            source: "fixture".into(),
        })
        .unwrap();
    let story = stories
        .create_story(NewStory {
            plan_id: plan.id,
            title: "Native transition".into(),
            criteria: vec!["Keep current revision".into()],
            priority: 2,
            story_type: None,
            origin: StoryOrigin::Native,
            file_scope: vec![],
        })
        .unwrap();
    let story = stories
        .transition(&story.id, story.revision, StoryCommand::StartManual)
        .unwrap();
    let request = StoryRequest {
        story: story.id.clone(),
        revision: story.revision,
        command: StoryCommand::CheckCriterion(0),
    };
    let run = f.start("story.transition", serde_json::to_value(&request).unwrap());
    let waiting = f.dispatch(&run).await;
    let approved = f.approve(&waiting);
    let key = approved.effects.values().next().unwrap().key.clone();
    // The adapter executes under the real ledger claim. Its native story store is
    // an isolated backend, never the host's selected live story store.
    f.owner
        .neutral_effect_command(&run.run.id, EffectCommand::Dispatch { key: key.clone() })
        .unwrap();
    let changed = transition(&f.context, &f.owner.store, &key, &stories, &request).unwrap();
    assert!(changed.checked[0]);
    assert!(changed.revision > story.revision);
    assert!(transition(&f.context, &f.owner.store, &key, &stories, &request).is_err());
    assert_eq!(
        stories.get_story(&story.id).unwrap().revision,
        changed.revision
    );
    // Supplying another command cannot reuse approval for this exact request.
    let mut altered = request;
    altered.command = StoryCommand::Approve;
    assert!(transition(&f.context, &f.owner.store, &key, &stories, &altered).is_err());
}

// Catches native.story.read (decision G2) reading a story of another project, or
// reporting a criteria count that differs from the story.
#[test]
fn native_story_read_is_scoped_to_the_run_project() {
    let f = Fixture::new();
    let stories = StoryStore::open_at(&f.dir.path().join("read.sqlite3")).unwrap();
    let story_in = |project: String, criteria: usize| {
        let plan = stories
            .create_plan(NewPlan {
                project,
                title: "Read fixture".into(),
                source: "fixture".into(),
            })
            .unwrap();
        stories
            .create_story(NewStory {
                plan_id: plan.id,
                title: "Readable".into(),
                criteria: (0..criteria).map(|i| format!("criterion {i}")).collect(),
                priority: 2,
                story_type: None,
                origin: StoryOrigin::Native,
                file_scope: vec![],
            })
            .unwrap()
    };
    let own = story_in(f.context.workspace_path().to_string_lossy().into_owned(), 3);
    let foreign = story_in(
        f.dir
            .path()
            .join("elsewhere")
            .to_string_lossy()
            .into_owned(),
        1,
    );
    let read = |id: &str| {
        super::native_story::read(
            &f.context,
            &stories,
            &super::native_story::ReadRequest { story: id.into() },
        )
    };
    let receipt = read(&own.id).unwrap();
    assert_eq!(receipt["criteria"], 3);
    assert_eq!(receipt["revision"], own.revision);
    assert!(
        read(&foreign.id)
            .unwrap_err()
            .contains("outside this run's project")
    );
}

// Catches native.story.transition moving stories through the native SQLite store
// while the project is bound to an external story adapter: the run holds adapter
// story ids, so every transition fails with "story not found".
#[test]
fn run_story_backend_is_the_one_bound_to_the_project() {
    let f = Fixture::new();
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tuic_ipc::paths::canonicalize_verbatim(f.context.workspace_path()).unwrap();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../scripts/story-adapter-reference/adapter.mjs");
    let store = config.path().join("external-stories.json");
    std::fs::write(
        &store,
        serde_json::json!({
            "plans": [{ "id": "default", "title": "Default" }],
            "stories": [{
                "id": "s1", "plan_id": "default", "title": "Adapter story",
                "status": "pending", "priority": 2, "problem": "",
                "criteria": [{ "text": "Done", "checked": false }],
                "dependencies": [], "notes": []
            }]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        config
            .path()
            .join(crate::story_adapter::binding::SETTINGS_FILE),
        serde_json::json!({ project.to_string_lossy():
            { "command": "node", "args": [script.to_string_lossy(), "--store", store.to_string_lossy()] } })
        .to_string(),
    )
    .unwrap();
    let backend = super::native_dispatch::run_story_backend(&f.context).unwrap();
    assert_eq!(backend.get_story("s1").unwrap().title, "Adapter story");
}

// Catches an unchecked SubmitReview leaving the run waiting for reconciliation.
#[tokio::test]
async fn rejected_submit_review_preserves_story_and_fails_workflow() {
    let f = Fixture::new();
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let stories = super::native_dispatch::run_story_backend(&f.context).unwrap();
    let plan = stories
        .create_plan(NewPlan {
            project: f.context.workspace_path().to_string_lossy().into_owned(),
            title: "Review fixture".into(),
            source: "fixture".into(),
        })
        .unwrap();
    let story = stories
        .create_story_once(
            "fixture-run",
            "review-story",
            NewStory {
                plan_id: plan.id,
                title: "Unfinished story".into(),
                criteria: vec!["Never checked".into()],
                priority: 2,
                story_type: None,
                origin: StoryOrigin::Native,
                file_scope: vec![],
            },
        )
        .unwrap();
    let story = stories
        .transition_for_actor(&story.id, story.revision, StoryCommand::StartManual, None)
        .unwrap();
    let request = StoryRequest {
        story: story.id.clone(),
        revision: story.revision,
        command: StoryCommand::SubmitReview,
    };
    let run = f.start("story.transition", serde_json::to_value(request).unwrap());
    let waiting = f.dispatch(&run).await;
    let approved = f.approve(&waiting);
    let finished = f.dispatch(&approved).await;

    let current = stories.get_story(&story.id).unwrap();
    assert_eq!(current.revision, story.revision);
    assert_eq!(current.status, story.status);
    assert_eq!(current.checked, vec![false]);
    let effect = finished.effects.values().next().unwrap();
    let outcome = &effect.observation.as_ref().expect("record refusal").outcome;
    assert!(
        matches!(outcome, EffectOutcome::Completed {
            result: NeutralResult::Failed { diagnostic }
        } if diagnostic.contains("criteria are incomplete: unchecked indexes 0")),
        "{outcome:?}"
    );
    assert!(matches!(finished.status, NeutralStatus::Failed { .. }));
}

// Catches a definite refusal of the native store (an invalid transition, nothing
// written) recorded as an uncertain effect: the run would wait for an operator
// instead of taking its failure route.
#[tokio::test]
async fn native_store_refusal_of_a_transition_is_a_definite_refusal() {
    let f = Fixture::new();
    let stories = StoryStore::open_at(&f.dir.path().join("stories.sqlite3")).unwrap();
    let plan = stories
        .create_plan(NewPlan {
            project: f.context.workspace_path().to_string_lossy().into_owned(),
            title: "Native fixture".into(),
            source: "fixture".into(),
        })
        .unwrap();
    let story = stories
        .create_story(NewStory {
            plan_id: plan.id,
            title: "Pending story".into(),
            criteria: vec!["Never checked".into()],
            priority: 2,
            story_type: None,
            origin: StoryOrigin::Native,
            file_scope: vec![],
        })
        .unwrap();
    // Approving a story that was never started is refused by the native store.
    let request = StoryRequest {
        story: story.id.clone(),
        revision: story.revision,
        command: StoryCommand::Approve,
    };
    let run = f.start("story.transition", serde_json::to_value(&request).unwrap());
    let approved = f.approve(&f.dispatch(&run).await);
    let key = approved.effects.values().next().unwrap().key.clone();
    f.owner
        .neutral_effect_command(&run.run.id, EffectCommand::Dispatch { key: key.clone() })
        .unwrap();
    let error = transition(&f.context, &f.owner.store, &key, &stories, &request).unwrap_err();
    assert!(
        matches!(error, super::native_git::NativeFailure::Refused(_)),
        "{error:?}"
    );
}
