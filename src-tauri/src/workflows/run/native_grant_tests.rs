//! Named issue and PR effects retain exact binding-scoped opt-in.
use super::native_test_support::Fixture;
use super::neutral_runtime::{NeutralHost, NeutralInvocation};
use crate::workflows::neutral_host::NeutralCatalogHost;
use crate::workflows::trigger::StandingGrant;
use serde_json::json;

// Catches a grant covering a foreign repository, a different action, git push,
// or a binding without an explicit opt-in.
#[test]
fn standing_grant_is_exact_repository_and_named_issue_or_pr_action() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let f = Fixture::new();
    let run = f.start("issue.effect", json!({"source":{"receipt":"a".repeat(64),"account":"fixture","repository":"owner/repo","number":1,"generation":"one","material_digest":"digest"},"action":{"type":"add_label","label":"triaged"}}));
    let attempt = run.attempt.as_ref().unwrap();
    let mut invocation = NeutralInvocation {
        fence: attempt.fence.clone(),
        publication: run.publication.clone(),
        descriptor: run.descriptor(0).unwrap().clone(),
        instance: run.publication.definition.instances[0].clone(),
        inputs: attempt.inputs.clone(),
        subject: attempt.subject.clone(),
    };
    let grant = StandingGrant {
        repository: "owner/repo".into(),
        actions: ["issue.add_label".into(), "pr.review".into()].into(),
    };
    grant.validate().unwrap();
    assert!(grant.covers(&invocation.descriptor.handler.name, &invocation.inputs));
    invocation.inputs.get_mut("request").unwrap()["source"]["repository"] = json!("other/repo");
    assert!(!grant.covers(&invocation.descriptor.handler.name, &invocation.inputs));
    invocation.inputs.get_mut("request").unwrap()["source"]["repository"] = json!("owner/repo");
    invocation.inputs.get_mut("request").unwrap()["action"] =
        json!({"type":"comment","body":"not covered"});
    assert!(!grant.covers(&invocation.descriptor.handler.name, &invocation.inputs));
    let invalid = StandingGrant {
        repository: "owner/repo".into(),
        actions: ["pr.push_branch".into()].into(),
    };
    assert!(invalid.validate().is_err());
    assert!(f.host.prepare(&invocation).unwrap().approval.is_some());
    f.host.catalog(&run.publication.project).unwrap();
    invocation.descriptor =
        super::neutral_github_review::descriptor(super::neutral_github_review::Operation::Review);
    invocation.instance.descriptor = invocation.descriptor.id.clone();
    invocation.instance.execution_policy = "local".into();
    invocation.inputs = std::collections::BTreeMap::from([
        ("repository".into(), json!("owner/repo")),
        ("number".into(), json!(1)),
        ("head".into(), json!("a".repeat(40))),
        ("base".into(), json!("b".repeat(40))),
        ("body".into(), json!("Review evidence")),
        ("event".into(), json!("COMMENT")),
    ]);
    assert!(grant.covers(&invocation.descriptor.handler.name, &invocation.inputs));
    assert!(f.host.prepare(&invocation).unwrap().approval.is_some());
}

// Catches a granted source run still asking, and the same issue/action borrowing
// another binding's grant. Provider responses use the committed REST fixture.
#[tokio::test]
async fn standing_grant_source_effect_has_zero_questions_but_other_binding_asks() {
    use super::native_issue_effect::{IssueAction, IssueEffectRequest, publish_with};
    use super::neutral_effects::{EffectCommand, EffectObservation, EffectOutcome, NeutralEffect};
    use super::neutral_execution::NeutralResult;
    use crate::workflows::catalog::WorkflowCatalog;
    use crate::workflows::trigger::{TriggerBindingDraft, TriggerMapping, TriggerSource};
    use std::collections::{BTreeMap, BTreeSet};
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut f = Fixture::new();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    f.context = super::NativeContext::capture(
        &f.state,
        super::NativeCaller::Owner,
        f.context.workspace_path(),
        vec!["exact-tree".into()],
    )
    .unwrap();
    let (source, intent, bound) = super::native_issue_tests::admission(&f);
    let request = IssueEffectRequest {
        source,
        action: IssueAction::AddLabel {
            label: "triaged".into(),
        },
    };
    let run = f.start_triggered("issue.effect", json!(request), &intent.receipt);
    f.owner.store.trigger_started(&intent, &run.run.id).unwrap();
    let project = run.publication.project.clone();
    let store = crate::workflows::WorkflowStore::open().unwrap();
    let catalog: WorkflowCatalog = crate::workflows::native_operation_catalog().unwrap();
    let mut definition = run.publication.definition.clone();
    definition
        .inputs
        .fields
        .get_mut("request")
        .unwrap()
        .required = false;
    definition.inputs.fields.get_mut("request").unwrap().default = Some(json!(request));
    let publication = super::native_test_support::publish_native_fixture(
        &store,
        f.host.as_ref(),
        &catalog,
        &project,
        "grant-test",
        0,
        definition,
    )
    .unwrap();
    let draft = TriggerBindingDraft {
        standing_grant: Some(StandingGrant {
            repository: "octo-org/example".into(),
            actions: ["issue.add_label".into(), "pr.review".into()].into(),
        }),
        id: "intake".into(),
        publication: crate::workflows::neutral_publication::PublicationRef {
            project: project.clone(),
            id: publication.id,
            revision: publication.revision,
        },
        source: TriggerSource::Github,
        schedule: None,
        kind: "issue".into(),
        resource_prefix: "github:octo-org/example/".into(),
        events: ["opened".into()].into(),
        filters: BTreeMap::new(),
        ignored_actors: BTreeSet::new(),
        mapping: TriggerMapping {
            inputs: BTreeMap::new(),
            subject: BTreeMap::new(),
        },
        limits: run.run.request.limits.clone(),
    };
    let handlers = f.host.registry().available_handlers();
    let binding = store
        .save_neutral_trigger_binding(&project, 0, draft, &catalog, &handlers)
        .unwrap();
    let binding = store
        .enable_neutral_trigger_binding(
            &project,
            "intake",
            binding.revision,
            true,
            &BTreeMap::new(),
            &catalog,
            &handlers,
        )
        .unwrap();
    let mut review = super::native_agent_test_support::invocation(&run);
    review.descriptor =
        super::neutral_github_review::descriptor(super::neutral_github_review::Operation::Review);
    review.instance.descriptor = review.descriptor.id.clone();
    review.instance.config.clear();
    review.inputs = BTreeMap::from([
        ("repository".into(), json!("octo-org/example")),
        ("number".into(), json!(1347)),
        ("head".into(), json!("a".repeat(40))),
        ("base".into(), json!("b".repeat(40))),
        ("body".into(), json!("Review evidence")),
        ("event".into(), json!("COMMENT")),
    ]);
    assert!(
        f.host.prepare(&review).unwrap().approval.is_none(),
        "the originating binding grants pr.review"
    );
    review
        .inputs
        .insert("repository".into(), json!("octo-org/other"));
    assert!(
        f.host.prepare(&review).unwrap().approval.is_some(),
        "a different repository must still ask"
    );
    let invocation = super::native_agent_test_support::invocation(&run);
    let preparation = f.host.prepare(&invocation).unwrap();
    assert!(preparation.approval.is_none());
    let effect = NeutralEffect::prepare(invocation, preparation).unwrap();
    let key = effect.key.clone();
    for command in [
        EffectCommand::Prepare {
            effect: Box::new(effect),
        },
        EffectCommand::Dispatch { key: key.clone() },
    ] {
        f.owner
            .neutral_effect_command(&run.run.id, command)
            .unwrap();
    }
    // No recorded grant or Owner answer means there is nothing to settle.
    assert!(
        bound
            .context
            .settle_authorized(&bound.store, &key, "native.issue.effect", &request)
            .is_err()
    );
    bound
        .context
        .authorize(&bound.store, &key, "native.issue.effect", &request, None)
        .unwrap();
    let first = bound.store.neutral_execution(&run.run.id).unwrap();
    assert_eq!(
        first
            .effect(&key)
            .unwrap()
            .automatic_authority
            .as_ref()
            .unwrap()
            .revision,
        Some(2)
    );
    // The same exact action remains covered at a newer binding revision.
    let binding = store
        .enable_neutral_trigger_binding(
            &project,
            "intake",
            binding.revision,
            true,
            &BTreeMap::new(),
            &catalog,
            &handlers,
        )
        .unwrap();
    let api = super::native_issue_tests::api();
    let outputs = publish_with(&bound, &key, &request, &api).await.unwrap();
    let written = bound.store.neutral_execution(&run.run.id).unwrap();
    assert_eq!(
        written
            .effect(&key)
            .unwrap()
            .automatic_authority
            .as_ref()
            .unwrap()
            .revision,
        Some(3)
    );
    let revisions: Vec<_> = bound
        .store
        .neutral_events_after(&run.run.id, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|event| {
            if let super::neutral::NeutralEventKind::Execution { decision, .. } = event.kind
                && let super::neutral_execution::NeutralDecision::Effect { decision } = *decision
                && let super::neutral_effects::EffectDecision::RecordAuthority { authority, .. } =
                    *decision
            {
                return authority.revision;
            }
            None
        })
        .collect();
    assert_eq!(revisions, [2, 3]);
    store
        .enable_neutral_trigger_binding(
            &project,
            "intake",
            binding.revision,
            false,
            &BTreeMap::new(),
            &catalog,
            &handlers,
        )
        .unwrap();
    // Revocation before another write must ask, even with an older receipt.
    let invocation = super::native_agent_test_support::invocation(&run);
    assert!(f.host.prepare(&invocation).unwrap().approval.is_some());
    let Err(super::native_git::NativeFailure::Refused(reason)) =
        publish_with(&bound, &key, &request, &api).await
    else {
        panic!("a revoked grant must refuse before a second write");
    };
    assert_eq!(
        reason,
        "native write lacks current exact effect ownership and approval"
    );
    assert_eq!(api.writes.lock().unwrap().len(), 1);
    // Revocation after the completed write does not create a new permission or receipt.
    bound
        .context
        .settle_authorized(&bound.store, &key, "native.issue.effect", &request)
        .unwrap();
    assert_eq!(
        bound.store.neutral_execution(&run.run.id).unwrap().sequence,
        written.sequence
    );
    let mut foreign_request = request.clone();
    foreign_request.action = IssueAction::AddLabel {
        label: "foreign".into(),
    };
    assert!(
        bound
            .context
            .settle_authorized(&bound.store, &key, "native.issue.effect", &foreign_request)
            .is_err()
    );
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
                            outputs: BTreeMap::from([("receipt".into(), json!(outputs))]),
                        },
                    },
                },
            },
        )
        .unwrap();
    let complete = f.owner.store.neutral_execution(&run.run.id).unwrap();
    assert!(
        complete
            .effects
            .values()
            .all(|effect| effect.question.is_none() && effect.settled())
    );
    assert_eq!(api.writes.lock().unwrap().len(), 1);
    let other = f
        .owner
        .store
        .reserve_trigger(
            &project,
            "other-binding",
            intent.event.clone(),
            intent.request.clone(),
            "",
        )
        .unwrap();
    let other_run = f.start_triggered("issue.effect", json!(request), &other.receipt);
    f.owner
        .store
        .trigger_started(&other, &other_run.run.id)
        .unwrap();
    let other_run = f.dispatch(&other_run).await;
    assert!(
        other_run
            .effects
            .values()
            .all(|effect| effect.question.is_some() && !effect.dispatched)
    );
}

/// The two writes that repair a pull request for the merge gate.
pub(crate) enum NeutralRepair {
    RerunFailed,
    UpdateBranch,
}

/// What one repair write of a pull request does while no Owner answer exists.
pub(crate) struct UnansweredRepair {
    pub question: Option<String>,
    pub dispatched: bool,
    pub dispatch: Result<(), String>,
    /// The connector, given a dispatched effect that lacks only the answer.
    pub invoke: Result<(), String>,
    /// The same dispatch after the Owner said yes.
    pub dispatch_after_yes: Result<(), String>,
    pub grantable: bool,
}

/// Drives `rerun_failed` or `update_branch` in an Owner run on the native host.
/// Nothing is invoked after the answer, so no request can leave.
pub(crate) async fn unanswered_repair(op: NeutralRepair) -> UnansweredRepair {
    use super::neutral_effects::EffectCommand;
    use super::neutral_github_review::{GitHubHost, Operation, descriptor};
    use crate::workflows::catalog::ObjectSchema;
    use crate::workflows::data_binding::DataSource;
    use std::collections::BTreeMap;
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let f = Fixture::new();
    let mut inputs = BTreeMap::from([
        ("repository".to_owned(), json!("owner/repo")),
        ("number".to_owned(), json!(7)),
        ("head".to_owned(), json!("a".repeat(40))),
    ]);
    let descriptor = descriptor(match op {
        NeutralRepair::RerunFailed => {
            inputs.insert("run_id".into(), json!(42));
            inputs.insert("attempt".into(), json!(1));
            Operation::RerunFailed
        }
        NeutralRepair::UpdateBranch => Operation::UpdateBranch,
    });
    let runtime = crate::acp::EgoAcpConfig {
        executable: std::env::current_exe().unwrap(),
        profile: "fixture".into(),
        master_prompt: String::new(),
        ai_chat: false,
    };
    let run = super::native_agent_test_support::role_run_custom(
        &f,
        "repair",
        &runtime,
        super::NativeCaller::Owner,
        None,
        |definition| {
            definition.outputs = ObjectSchema::default();
            definition.output_bindings.clear();
            definition.instances[0].descriptor = descriptor.id.clone();
            definition.instances[0].config.clear();
            definition.input_bindings = BTreeMap::from([(
                0,
                inputs
                    .iter()
                    .map(|(name, value)| {
                        (
                            name.clone(),
                            DataSource::Constant {
                                value: value.clone(),
                            },
                        )
                    })
                    .collect(),
            )]);
            definition.control.edges.insert(
                "work".into(),
                descriptor
                    .outcomes
                    .iter()
                    .map(|outcome| (outcome.clone(), "done".into()))
                    .collect(),
            );
        },
    );
    let every_action = StandingGrant {
        repository: "owner/repo".into(),
        actions: [
            "pr.open_pr",
            "pr.comment",
            "pr.mark_ready",
            "pr.review",
            "pr.close_pr",
            "pr.merge_pr",
        ]
        .map(str::to_owned)
        .into(),
    };
    every_action.validate().unwrap();
    let run = f.dispatch(&run).await;
    let effect = run.effects.values().next().unwrap().clone();
    let dispatch = || {
        f.owner
            .neutral_effect_command(
                &run.run.id,
                EffectCommand::Dispatch {
                    key: effect.key.clone(),
                },
            )
            .map(|_| ())
    };
    let refused = dispatch();
    let mut forced = effect.clone();
    forced.dispatched = true;
    let connector = GitHubHost {
        state: f.state.clone(),
        authority: std::sync::Arc::new(|| Ok(())),
        approval: forced.preparation.approval.clone(),
    };
    assert_eq!(
        connector.prepare(&forced.invocation).unwrap(),
        forced.preparation
    );
    let invoke = connector.invoke_effect(forced).await.map(|_| ());
    f.approve(&run);
    UnansweredRepair {
        question: effect.question.as_ref().map(|q| q.title.clone()),
        dispatched: effect.dispatched,
        dispatch: refused,
        invoke,
        dispatch_after_yes: dispatch(),
        grantable: every_action.covers(&descriptor.handler.name, &inputs),
    }
}
