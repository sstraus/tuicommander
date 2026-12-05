use super::*;
use crate::stories::{NewPlan, StoryOrigin, StoryStore};
use crate::workflows::run::native_test_support::Fixture;
use crate::workflows::run::neutral_effects::EffectCommand;

fn request(f: &Fixture, stories: &dyn crate::stories::StoryBackend) -> CreateRequest {
    let plan = stories
        .create_plan(NewPlan {
            project: f.context.workspace_path().to_string_lossy().into_owned(),
            title: "Proposal plan".into(),
            source: "fixture".into(),
        })
        .unwrap();
    CreateRequest {
        problem: Some("Preserve the original issue body and URL".into()),
        review: "review-1".into(),
        cap: 2,
        source_story: None,
        source_revision: None,
        evidence: vec!["native finding".into()],
        proposal: "finding-1".into(),
        story: NewStory {
            plan_id: plan.id,
            title: "Fix the finding".into(),
            criteria: vec!["Finding is resolved".into()],
            priority: 2,
            story_type: None,
            origin: StoryOrigin::Native,
            file_scope: vec![],
        },
    }
}

// Catches creation without exact approval, caller responsibility or project fencing.
#[tokio::test]
async fn native_story_create_requires_owned_approval_and_returns_backend_story() {
    let f = Fixture::new();
    let stories = StoryStore::open_at(&f.dir.path().join("stories.sqlite3")).unwrap();
    let r = request(&f, &stories);
    let run = f.start("story.create", serde_json::to_value(&r).unwrap());
    let waiting = f.dispatch(&run).await;
    let key = waiting.effects.values().next().unwrap().key.clone();
    assert!(create(&f.context, &f.owner.store, &key, &stories, &r).is_err());
    let approved = f.approve(&waiting);
    f.owner
        .neutral_effect_command(&run.run.id, EffectCommand::Dispatch { key: key.clone() })
        .unwrap();
    let mut altered = r.clone();
    altered.cap = 50;
    assert!(create(&f.context, &f.owner.store, &key, &stories, &altered).is_err());
    assert!(approved.effects.values().next().unwrap().approved());
    let receipt = create(&f.context, &f.owner.store, &key, &stories, &r).unwrap();
    assert_eq!(receipt.story.problem, r.problem);
    assert_eq!(receipt.responsible, "agent:trusted");
    assert_eq!(receipt.review, "review-1");
    assert_eq!(receipt.proposal, "finding-1");
    assert_eq!(receipt.effect, key);
    let dispatched = f.owner.store.neutral_execution(&run.run.id).unwrap();
    let original = dispatched.effect(&key).unwrap();
    let recovered = reconcile_with(&f.context, &f.owner.store, original, &stories).unwrap();
    assert_eq!(recovered.story.id, receipt.story.id);
    let mut changed = original.clone();
    changed.invocation.inputs.get_mut("request").unwrap()["proposal"] = "altered".into();
    assert!(reconcile_with(&f.context, &f.owner.store, &changed, &stories).is_err());
    assert_eq!(
        stories.get_story(&receipt.story.id).unwrap().title,
        r.story.title
    );
    assert!(create(&f.context, &f.owner.store, &key, &stories, &r).is_err());
    assert_eq!(stories.list_stories(&r.story.plan_id).unwrap().len(), 1);
}

// Catches an approved proposal with an explicit "storyType": null failing the exact
// request check: the stored input keeps the null, the typed request serializes
// without it. A real coordinator model sent exactly this (live run 2026-11-13).
#[tokio::test]
async fn native_story_create_accepts_an_approved_explicit_null_story_type() {
    let f = Fixture::new();
    let stories = StoryStore::open_at(&f.dir.path().join("stories.sqlite3")).unwrap();
    let mut input = serde_json::to_value(request(&f, &stories)).unwrap();
    input["story"]["storyType"] = serde_json::Value::Null;
    let r: CreateRequest = serde_json::from_value(input.clone()).unwrap();
    let run = f.start("story.create", input);
    let approved = f.approve(&f.dispatch(&run).await);
    let key = approved.effects.values().next().unwrap().key.clone();
    f.owner
        .neutral_effect_command(&run.run.id, EffectCommand::Dispatch { key: key.clone() })
        .unwrap();
    let receipt = create(&f.context, &f.owner.store, &key, &stories, &r).unwrap();
    assert_eq!(receipt.story.title, r.story.title);
    assert_eq!(stories.list_stories(&r.story.plan_id).unwrap().len(), 1);
}

// Catches cap escalation, ambiguous-write replay, and caller changes resetting capacity.
#[tokio::test]
async fn native_story_create_reservations_pin_cap_and_consume_unknown_results() {
    let f = Fixture::new();
    let stories = StoryStore::open_at(&f.dir.path().join("stories.sqlite3")).unwrap();
    let mut r = request(&f, &stories);
    let run = f.start("story.create", serde_json::to_value(&r).unwrap());
    let waiting = f.dispatch(&run).await;
    let key = waiting.effects.values().next().unwrap().key.clone();
    reserve(&f.context, &f.owner.store, &key, &r).unwrap();
    assert!(reserve(&f.context, &f.owner.store, &key, &r).is_err());
    r.proposal = "finding-2".into();
    r.cap = 3;
    assert!(reserve(&f.context, &f.owner.store, &key, &r).is_err());
    r.cap = 2;
    reserve(&f.context, &f.owner.store, &key, &r).unwrap();
    r.proposal = "finding-3".into();
    assert!(reserve(&f.context, &f.owner.store, &key, &r).is_err());
    r.review = "review-2".into();
    r.cap = 0;
    assert!(reserve(&f.context, &f.owner.store, &key, &r).is_err());
    r.cap = 1;
    assert!(reserve(&f.context, &f.owner.store, &key, &r).is_err());
    r.review = "review-3".into();
    reserve(&f.context, &f.owner.store, &key, &r).unwrap();
}

// Catches an approved request writing into a plan outside its captured checkout.
#[tokio::test]
async fn native_story_create_refuses_cross_project_plan() {
    let f = Fixture::new();
    let stories = StoryStore::open_at(&f.dir.path().join("stories.sqlite3")).unwrap();
    let mut r = request(&f, &stories);
    r.story.plan_id = stories
        .create_plan(NewPlan {
            project: f.dir.path().to_string_lossy().into_owned(),
            title: "Other".into(),
            source: "fixture".into(),
        })
        .unwrap()
        .id;
    let run = f.start("story.create", serde_json::to_value(&r).unwrap());
    let waiting = f.dispatch(&run).await;
    let approved = f.approve(&waiting);
    let key = approved.effects.values().next().unwrap().key.clone();
    f.owner
        .neutral_effect_command(&run.run.id, EffectCommand::Dispatch { key: key.clone() })
        .unwrap();
    assert!(create(&f.context, &f.owner.store, &key, &stories, &r).is_err());
    assert_eq!(
        stories.list_stories(&r.story.plan_id).unwrap(),
        [] as [crate::stories::Story; 0]
    );
}

// Catches using a stale source revision or a revoked actor to create follow-up work.
#[tokio::test]
async fn native_story_create_refuses_stale_source_and_revoked_actor() {
    let f = Fixture::new();
    let stories = StoryStore::open_at(&f.dir.path().join("stories.sqlite3")).unwrap();
    let mut r = request(&f, &stories);
    let source = stories.create_story(r.story.clone()).unwrap();
    r.source_story = Some(source.id.clone());
    r.source_revision = Some(source.revision + 1);
    let run = f.start("story.create", serde_json::to_value(&r).unwrap());
    let waiting = f.dispatch(&run).await;
    let approved = f.approve(&waiting);
    let key = approved.effects.values().next().unwrap().key.clone();
    f.owner
        .neutral_effect_command(&run.run.id, EffectCommand::Dispatch { key: key.clone() })
        .unwrap();
    let error = create(&f.context, &f.owner.store, &key, &stories, &r).unwrap_err();
    assert!(
        matches!(error, super::super::native_git::NativeFailure::Refused(ref s) if s.contains("stale"))
    );
    f.state.agent_capabilities.remove("trusted");
    let error = create(&f.context, &f.owner.store, &key, &stories, &r).unwrap_err();
    assert!(
        matches!(error, super::super::native_git::NativeFailure::Refused(ref s) if s.contains("revoked"))
    );
    assert_eq!(stories.list_stories(&r.story.plan_id).unwrap().len(), 1);
}

// Catches an invalid proposal reaching dispatch and spending a reservation
// or writing a story instead of ending the workflow at admission.
#[tokio::test]
async fn invalid_story_proposal_is_refused_before_dispatch_or_reservation() {
    use crate::workflows::run::neutral_execution::NeutralStatus;

    let f = Fixture::new();
    let _guard = crate::config::set_config_dir_override(f.dir.path().join("config"));
    let stories = super::super::native_dispatch::run_story_backend(&f.context).unwrap();
    let valid = request(&f, stories.as_ref());
    let mut invalid = valid.clone();
    invalid.story.title = "t".repeat(250);

    let run = f.start("story.create", serde_json::to_value(&invalid).unwrap());
    let rejected = f.dispatch(&run).await;
    assert!(
        matches!(&rejected.status, NeutralStatus::Failed { diagnostic } if diagnostic.contains("title")),
        "{:?}",
        rejected.status
    );
    assert!(rejected.effects.values().all(|effect| !effect.dispatched));
    assert_eq!(
        stories.list_stories(&valid.story.plan_id).unwrap(),
        [] as [crate::stories::Story; 0]
    );

    // Same review/proposal identity and backend; only the title is corrected.
    // Reservations are run-scoped, so inspect both runs instead of inferring
    // the rejected run took no reservation from the successful control.
    let control = f.start("story.create", serde_json::to_value(&valid).unwrap());
    let approved = f.approve(&f.dispatch(&control).await);
    f.dispatch(&approved).await;
    let (finished, _) = f.owner.drive_neutral_turn(&control.run.id).unwrap();
    assert!(
        matches!(finished.status, NeutralStatus::Completed { .. }),
        "{:?}",
        finished.status
    );
    let created = stories.list_stories(&valid.story.plan_id).unwrap();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].title, valid.story.title);

    let conn = f.owner.store.connect().unwrap();
    let mut query = conn
        .prepare("SELECT run FROM native_story_proposal_reservations WHERE review = ?1 AND proposal = ?2")
        .unwrap();
    let reserved_runs = query
        .query_map([&valid.review, &valid.proposal], |row| {
            row.get::<_, String>(0)
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(reserved_runs, [control.run.id]);
}

// Catches a definite post-approval refusal being left uncertain or waiting.
#[tokio::test]
async fn approved_story_create_persists_cross_project_refusal_before_deadline() {
    use crate::workflows::run::neutral_effects::{EffectObservation, EffectOutcome};
    use crate::workflows::run::neutral_execution::{NeutralResult, NeutralStatus};

    const DIAGNOSTIC: &str = "native proposal plan belongs to another project";
    let f = Fixture::new();
    let _guard = crate::config::set_config_dir_override(f.dir.path().join("config"));
    let stories = super::super::native_dispatch::run_story_backend(&f.context).unwrap();
    let mut proposal = request(&f, stories.as_ref());
    let foreign_project = f.dir.path().join("foreign-project");
    std::fs::create_dir(&foreign_project).unwrap();
    proposal.story.plan_id = stories
        .create_plan(NewPlan {
            project: foreign_project.to_string_lossy().into_owned(),
            title: "Foreign plan".into(),
            source: "fixture".into(),
        })
        .unwrap()
        .id;

    let run = f.start("story.create", serde_json::to_value(&proposal).unwrap());
    let waiting = f.dispatch(&run).await;
    let effect = waiting.effects.values().next().expect("native approval");
    assert!(effect.question.is_some());
    assert!(!effect.dispatched);
    assert!(effect.observation.is_none());
    let key = effect.key.clone();
    let approved = f.approve(&waiting);
    assert!(approved.effect(&key).unwrap().approved());
    assert!(!approved.effect(&key).unwrap().dispatched);

    f.dispatch(&approved).await;
    let recorded = f.owner.store.neutral_execution(&run.run.id).unwrap();
    let effect = recorded.effect(&key).expect("same effect after dispatch");
    assert!(effect.dispatched);
    assert!(
        matches!(
            effect.observation.as_ref(),
            Some(EffectObservation {
                stopped: true,
                outcome: EffectOutcome::Completed {
                    result: NeutralResult::Failed { diagnostic },
                },
            }) if diagnostic == DIAGNOSTIC
        ),
        "unexpected durable effect: {:?}",
        effect.observation
    );
    assert!(matches!(recorded.status, NeutralStatus::Failed { .. }));
    assert!(super::super::store::now_ms() < recorded.deadline_ms);
    assert_eq!(
        stories.list_stories(&proposal.story.plan_id).unwrap(),
        [] as [crate::stories::Story; 0]
    );

    let conn = f.owner.store.connect().unwrap();
    let has_reservations: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='native_story_proposal_reservations')",
        [],
        |row| row.get(0),
    ).unwrap();
    if has_reservations {
        let count: u32 = conn
            .query_row(
                "SELECT count(*) FROM native_story_proposal_reservations WHERE run = ?1",
                [&run.run.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "a refused effect must not spend a reservation");
    }
}
