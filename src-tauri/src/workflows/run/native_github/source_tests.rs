use super::*;
use crate::workflows::run::{
    check::git_output,
    native_test_support::Fixture,
    neutral::{NeutralLimits, NeutralStartRequest},
};
use crate::workflows::{
    github_trigger::{GithubResource, GithubSnapshot},
    neutral_publication::PublicationRef,
};
use std::collections::{BTreeMap, BTreeSet};
// Catches a retained approval publishing after a new source generation replaces its run.
#[tokio::test]
async fn review_publication_source_generation_replacement_refuses() {
    let f = Fixture::new();
    let path = f.context.workspace_path();
    let request = GitHubRequest {
        source_intent: None,
        account: "default".into(),
        repository: "owner/repo".into(),
        commit: git_output(path, &["rev-parse", "HEAD"]).unwrap(),
        tree: git_output(path, &["rev-parse", "HEAD^{tree}"]).unwrap(),
        action: GitHubAction::MarkReady { number: 3 },
    };
    let run = f.start(
        "publication.github",
        serde_json::to_value(&request).unwrap(),
    );
    assert!(
        source::current(&f.owner.store, &run.run.id, &request)
            .unwrap()
            .is_none()
    );
    let mut snapshot = GithubSnapshot {
        repository: request.repository.clone(),
        number: 3,
        kind: GithubResource::PullRequest,
        open: true,
        title: "Review".into(),
        material_digest: "material".into(),
        labels: BTreeSet::new(),
        head: Some(request.commit.clone()),
        base: Some("b".repeat(40)),
        base_ref: Some("main".into()),
        updated_at: "2026-11-11T12:00:00Z".into(),
        actor: None,
    };
    let event = f
        .owner
        .store
        .normalize_github(snapshot.clone(), None)
        .unwrap()
        .remove(0);
    let start = NeutralStartRequest {
        handoff: Default::default(),
        publication: PublicationRef {
            project: run.publication.project.clone(),
            id: run.publication.id.clone(),
            revision: run.publication.revision,
        },
        request_id: "pending".into(),
        inputs: BTreeMap::new(),
        subject: None,
        limits: NeutralLimits {
            max_activations: 20,
            max_concurrency: 1,
            max_duration_ms: 600000,
            effect_quotas: Default::default(),
        },
    };
    let intent = f
        .owner
        .store
        .reserve_trigger(&run.publication.project, "binding", event, start, "")
        .unwrap();
    f.owner.store.trigger_started(&intent, &run.run.id).unwrap();
    // Fixture attaches the already persisted run to a real reserved trigger; this
    // proves the publication gate, not public ingress/start integration.
    f.owner
        .store
        .trigger_connection()
        .unwrap()
        .execute(
            "UPDATE neutral_workflow_runs SET request_id=?2 WHERE id=?1",
            rusqlite::params![run.run.id, format!("trigger:{}", intent.receipt)],
        )
        .unwrap();
    assert_eq!(
        source::current(&f.owner.store, &run.run.id, &request)
            .unwrap()
            .unwrap()
            .event
            .generation,
        intent.event.generation
    );
    let mut wrong = request.clone();
    wrong.action = GitHubAction::MarkReady { number: 4 };
    assert!(source::current(&f.owner.store, &run.run.id, &wrong).is_err());
    snapshot.head = Some("c".repeat(40));
    snapshot.updated_at = "2026-11-11T12:01:00Z".into();
    f.owner.store.normalize_github(snapshot, None).unwrap();
    assert!(source::current(&f.owner.store, &run.run.id, &request).is_err());
}

// Catches: an issue trigger acting as blanket MarkReady authority, or borrowing
// another artifact/account/provider number. The provider receipt is controlled;
// this tests retained provenance, not a network publication.
#[tokio::test]
async fn issue_mark_ready_requires_exact_same_run_stopped_draft_receipt() {
    use crate::workflows::run::{
        native_issue_tests,
        neutral_effects::{EffectCommand, EffectObservation, EffectOutcome},
        neutral_execution::NeutralResult,
    };
    let f = Fixture::new();
    let (source, intent, _) = native_issue_tests::admission(&f);
    let open = GitHubRequest {
        account: source.account.clone(),
        repository: source.repository.clone(),
        commit: git_output(f.context.workspace_path(), &["rev-parse", "HEAD"]).unwrap(),
        tree: git_output(f.context.workspace_path(), &["rev-parse", "HEAD^{tree}"]).unwrap(),
        action: GitHubAction::OpenPr {
            branch: "delivery".into(),
            base: "main".into(),
            title: "Issue delivery".into(),
            body: "Source-bound work".into(),
        },
        source_intent: None,
    };
    let run = f.start_triggered(
        "publication.github",
        serde_json::to_value(&open).unwrap(),
        &source.receipt,
    );
    f.owner.store.trigger_started(&intent, &run.run.id).unwrap();
    assert_eq!(
        source::current(&f.owner.store, &run.run.id, &open)
            .unwrap()
            .unwrap()
            .event
            .generation,
        source.generation
    );
    let mut ready = GitHubRequest {
        action: GitHubAction::MarkReady { number: 7 },
        ..open.clone()
    };
    let missing = source::current(&f.owner.store, &run.run.id, &ready).unwrap_err();
    assert!(missing.contains("exact stopped draft"), "{missing}");
    let run = native_issue_tests::approved(&f, &run).await;
    let key = run.effects.values().next().unwrap().key.clone();
    let receipt = GitHubReceipt {
        account: open.account.clone(),
        repository: open.repository.clone(),
        commit: open.commit.clone(),
        action: open.action.clone(),
        number: Some(7),
        url: Some("https://github.com/octo-org/example/pull/7".into()),
        source_generation: Some(source.generation.clone()),
    };
    f.owner
        .neutral_effect_command(
            &run.run.id,
            EffectCommand::Observe {
                key,
                observation: EffectObservation {
                    stopped: true,
                    outcome: EffectOutcome::Completed {
                        result: NeutralResult::Completed {
                            outcome: "ok".into(),
                            outputs: BTreeMap::from([(
                                "receipt".into(),
                                serde_json::to_value(receipt).unwrap(),
                            )]),
                        },
                    },
                },
            },
        )
        .unwrap();
    let source = source::current(&f.owner.store, &run.run.id, &ready)
        .unwrap()
        .unwrap();
    assert!(
        source::require_issue_ready_base(
            &f.owner.store,
            &run.run.id,
            &ready,
            Some(&source),
            &serde_json::json!({"base":{"ref":"main"}})
        )
        .is_ok()
    );
    assert!(
        source::require_issue_ready_base(
            &f.owner.store,
            &run.run.id,
            &ready,
            Some(&source),
            &serde_json::json!({"base":{"ref":"elsewhere"}})
        )
        .is_err()
    );
    for changed in [
        GitHubRequest {
            account: "other".into(),
            ..ready.clone()
        },
        GitHubRequest {
            commit: "f".repeat(40),
            ..ready.clone()
        },
        GitHubRequest {
            tree: "e".repeat(40),
            ..ready.clone()
        },
        GitHubRequest {
            action: GitHubAction::MarkReady { number: 8 },
            ..ready.clone()
        },
    ] {
        assert!(source::current(&f.owner.store, &run.run.id, &changed).is_err());
    }
    ready.action = GitHubAction::Comment {
        number: 7,
        body: "Unrelated write".into(),
    };
    assert!(
        source::current(&f.owner.store, &run.run.id, &ready)
            .unwrap_err()
            .contains("does not authorize")
    );
}

// Catches a self-head claim alone granting merge, or a stopped push receipt
// authorizing another PR/artifact. This is ledger provenance, not a provider write.
#[tokio::test]
async fn pr_merge_source_requires_own_stopped_push_receipt() {
    use crate::workflows::run::{
        native_issue_tests,
        neutral_effects::{EffectCommand, EffectObservation, EffectOutcome},
        neutral_execution::NeutralResult,
    };
    let f = Fixture::new();
    let mut snapshot = crate::workflows::github_event::from_rest(
        "octo-org/example",
        GithubResource::PullRequest,
        &serde_json::from_str(include_str!("../../fixtures/github-pr-rest.json")).unwrap(),
    )
    .unwrap();
    let request = GitHubRequest {
        source_intent: None,
        account: "default".into(),
        repository: snapshot.repository.clone(),
        commit: "c".repeat(40),
        tree: git_output(f.context.workspace_path(), &["rev-parse", "HEAD^{tree}"]).unwrap(),
        action: GitHubAction::PushBranch {
            branch: "feature".into(),
            pr: Some(push::PrHeadLease {
                number: 1347,
                head: snapshot.head.clone().unwrap(),
            }),
        },
    };
    let placeholder = f.start("workspace.pin", serde_json::json!({}));
    let event = f
        .owner
        .store
        .normalize_github(snapshot.clone(), None)
        .unwrap()
        .remove(0);
    let intent = f
        .owner
        .store
        .reserve_trigger(
            &placeholder.publication.project,
            "binding",
            event,
            placeholder.run.request.clone(),
            "",
        )
        .unwrap();
    // Start with the trigger identity from the beginning. Rewriting request_id
    // after Start would violate the ledger's retained event-content contract.
    let run = f.start_triggered(
        "publication.github",
        serde_json::to_value(&request).unwrap(),
        &intent.receipt,
    );
    f.owner.store.trigger_started(&intent, &run.run.id).unwrap();
    let merge = GitHubRequest {
        action: GitHubAction::MergePr { number: 1347 },
        ..request.clone()
    };
    f.owner
        .store
        .record_self_head(
            &intent.receipt,
            snapshot.head.as_ref().unwrap(),
            &request.commit,
            "push",
        )
        .unwrap();
    snapshot.head = Some(request.commit.clone());
    snapshot.updated_at = "2026-11-11T10:00:01Z".into();
    f.owner
        .store
        .normalize_github(snapshot.clone(), None)
        .unwrap();
    assert!(
        source::current(&f.owner.store, &run.run.id, &merge).is_err(),
        "a claim is not a stopped receipt"
    );
    let run = native_issue_tests::approved(&f, &run).await;
    assert!(
        source::current(&f.owner.store, &run.run.id, &merge).is_err(),
        "a dispatched push is not a stopped receipt"
    );
    let key = run.effects.values().next().unwrap().key.clone();
    let receipt = GitHubReceipt {
        account: request.account.clone(),
        repository: request.repository.clone(),
        commit: request.commit.clone(),
        action: request.action.clone(),
        number: None,
        url: None,
        source_generation: Some(intent.event.generation.clone()),
    };
    f.owner
        .neutral_effect_command(
            &run.run.id,
            EffectCommand::Observe {
                key,
                observation: EffectObservation {
                    stopped: true,
                    outcome: EffectOutcome::Completed {
                        result: NeutralResult::Completed {
                            outcome: "ok".into(),
                            outputs: BTreeMap::from([(
                                "receipt".into(),
                                serde_json::to_value(receipt).unwrap(),
                            )]),
                        },
                    },
                },
            },
        )
        .unwrap();
    assert!(source::current(&f.owner.store, &run.run.id, &merge).is_ok());
    let mut foreign = merge.clone();
    foreign.action = GitHubAction::MergePr { number: 1348 };
    assert!(source::current(&f.owner.store, &run.run.id, &foreign).is_err());
    foreign = merge.clone();
    foreign.tree = "d".repeat(40);
    assert!(source::current(&f.owner.store, &run.run.id, &foreign).is_err());
    snapshot.head = Some("e".repeat(40));
    snapshot.updated_at = "2026-11-11T10:00:02Z".into();
    f.owner.store.normalize_github(snapshot, None).unwrap();
    assert!(
        source::current(&f.owner.store, &run.run.id, &merge).is_err(),
        "a foreign head supersedes the owned push"
    );
}

// Catches a green PR retargeted from main to release at the same base commit
// passing the provenance guard that the real merge publication calls.
#[test]
fn pr_same_sha_base_retarget_refuses_merge() {
    let f = Fixture::new();
    let raw: serde_json::Value =
        serde_json::from_str(include_str!("../../fixtures/github-pr-rest.json")).unwrap();
    let snapshot = crate::workflows::github_event::from_rest(
        "octo-org/example",
        GithubResource::PullRequest,
        &raw,
    )
    .unwrap();
    let request = GitHubRequest {
        source_intent: None,
        account: "default".into(),
        repository: snapshot.repository.clone(),
        commit: snapshot.head.clone().unwrap(),
        tree: "b".repeat(40),
        action: GitHubAction::MarkReady { number: 1347 },
    };
    let run = f.start("publication.github", serde_json::to_value(request).unwrap());
    let event = f
        .owner
        .store
        .normalize_github(snapshot, None)
        .unwrap()
        .remove(0);
    let intent = f
        .owner
        .store
        .reserve_trigger(
            &run.publication.project,
            "binding",
            event,
            run.run.request.clone(),
            "",
        )
        .unwrap();
    assert!(
        review::source_base(Some(&intent), &raw).is_ok(),
        "unchanged admitted destination must remain valid"
    );
    let mut retargeted = raw.clone();
    retargeted["base"]["ref"] = serde_json::json!("release");
    assert_eq!(
        retargeted["base"]["sha"], raw["base"]["sha"],
        "regression precondition: branches point to the same commit"
    );
    assert!(
        review::source_base(Some(&intent), &retargeted).is_err(),
        "merge accepted a different destination branch at the same SHA"
    );
    let mut unknown_source = intent.clone();
    unknown_source.event.values.remove("base_ref");
    assert!(
        review::source_base(Some(&unknown_source), &raw).is_err(),
        "missing historical destination must not grant merge"
    );
    let mut unknown_destination = raw.clone();
    unknown_destination["base"]
        .as_object_mut()
        .unwrap()
        .remove("ref");
    assert!(
        review::source_base(Some(&intent), &unknown_destination).is_err(),
        "missing provider destination must not grant merge"
    );
}
