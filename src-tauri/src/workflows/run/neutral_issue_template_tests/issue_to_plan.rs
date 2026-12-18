//! Offline issue-to-plan template contract through the installed host.
use super::super::{NativeCaller, RunStore, native_operator::OperatorAnswer};
use super::*;
use crate::workflows::data_binding::DataOrigin;
use crate::workflows::neutral_admission::NeutralAdmissionService;
use crate::workflows::neutral_host::NeutralCatalogHost;
use crate::workflows::neutral_publication::NeutralDefinition;
use crate::workflows::run::neutral::{NeutralLimits, NeutralStartRequest};

const REQUESTER: &str = "requester";
const URL: &str = "https://github.com/octo-org/example/issues/42";
const ANSWER: &str = "CSV with an ISO date column; exclude archived reports.";
const QUESTION: &str = "What export format and scope are required?";
const PLAN: &str = "Add a report export and cover the exported headers in tests.";

fn definition() -> NeutralDefinition {
    templates()
        .unwrap()
        .into_iter()
        .find(|template| template.key == "github-issue-to-plan")
        .expect("catalog lacks the manual issue planner")
        .definition
}

fn caller(state: &crate::AppState) -> NativeCaller {
    state.agent_capabilities.insert(
        REQUESTER.into(),
        crate::agent_capabilities::CapabilitySet::from_spawn_arg(&json!(["operator"])).unwrap(),
    );
    NativeCaller::Agent(REQUESTER.into())
}

async fn launch(
    issue: &str,
    reply: Value,
) -> (Fixture, super::super::neutral_execution::NeutralExecution) {
    // Only the provider reply is scripted; pinning, dispatch, model context,
    // output parsing, conditions, and the native wait run through their owners.
    let (protocol, runtime) =
        super::super::neutral_model_adapter_tests::fixture(&reply.to_string(), false);
    let f = Fixture::new();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    {
        let mut config = f.state.config.write();
        config.ego_executable = runtime.executable.to_string_lossy().into_owned();
        config.ego_profile = runtime.profile.clone();
    }
    let caller = caller(&f.state);
    let root = f.context.workspace_path();
    std::fs::write(
        root.join(".git/info/exclude"),
        "\n/expected-profile.txt\n/expected-mediated\n/ego-0.4.23-v2-initialize.json\n/scenario.jsonl\n",
    )
    .unwrap();
    let project = root.to_str().unwrap().to_owned();
    let store = WorkflowStore::open_at(&f.dir.path().join("plans.sqlite3")).unwrap();
    let mut definition = definition();
    let request = definition.instances[0].config.get_mut("request").unwrap();
    request["profile"] = json!(runtime.profile);
    request["model"] = json!("fixture-model");
    request["effort"] = json!("high");
    let mut prompt: super::super::neutral_model_request::ModelRequest =
        serde_json::from_value(request.clone()).unwrap();
    prompt.context.push(issue.into());
    for entry in std::fs::read_dir(protocol.path()).unwrap() {
        let file = entry.unwrap().path();
        if file.file_name().unwrap() != "scenario.jsonl" {
            std::fs::copy(&file, root.join(file.file_name().unwrap())).unwrap();
        }
    }
    let scenario = std::fs::read_to_string(protocol.path().join("scenario.jsonl")).unwrap();
    let mut matched = 0;
    let scenario: Vec<_> = scenario
        .lines()
        .map(|line| {
            let mut step: Value = serde_json::from_str(line).unwrap();
            if step["step"] == "expect" && step["method"] == "session/prompt" {
                matched += 1;
                step["params"]["prompt"] = json!([{"type":"text","text":prompt.prompt().unwrap()}]);
            }
            step.to_string()
        })
        .collect();
    assert_eq!(matched, 1);
    std::fs::write(root.join("scenario.jsonl"), scenario.join("\n")).unwrap();
    let catalog = f.host.catalog(&project).unwrap();
    let registry = super::super::neutral_runtime::NeutralHost::registry(f.host.as_ref());
    let publication = NeutralAdmissionService {
        store: &store,
        catalog: &catalog,
        registry: &registry,
    }
    .publish(
        Some(f.host.publication_context(&project).unwrap().as_ref()),
        &project,
        "issue-plan",
        0,
        definition,
    )
    .unwrap();
    let git = |args: &[&str]| super::super::check::git_output(root, args).unwrap();
    let request = NeutralStartRequest {
        handoff: Default::default(),
        publication: PublicationRef {
            project: project.clone(),
            id: publication.id,
            revision: publication.revision,
        },
        request_id: "supplied-issue-42".into(),
        inputs: [
            ("issue_text".into(), json!(issue)),
            ("source_url".into(), json!(URL)),
            (
                "artifact".into(),
                json!({
                    "commit": git(&["rev-parse", "HEAD"]),
                    "tree": git(&["rev-parse", "HEAD^{tree}"]),
                }),
            ),
        ]
        .into(),
        subject: Some(
            [(
                "workspace".into(),
                json!({"reference":"workspace", "id":project}),
            )]
            .into(),
        ),
        limits: NeutralLimits {
            max_activations: 20,
            max_concurrency: 1,
            max_duration_ms: 120_000,
            effect_quotas: Default::default(),
        },
    };
    let run = f
        .owner
        .start_neutral_for_caller(
            &store,
            &request,
            &catalog,
            &registry.available_handlers(),
            Some(&caller),
        )
        .unwrap();
    let context = super::super::neutral_native::capture(
        &f.state,
        f.host.as_ref(),
        Some(caller),
        &project,
        std::iter::once(&run.closure.root),
        &run.closure.descriptors,
    )
    .unwrap()
    .unwrap();
    f.host.bind_run(&f.owner.store, &run.id, context).unwrap();
    let (ready, _) = f.owner.drive_neutral_turn(&run.id).unwrap();
    let assessed = f.dispatch(&ready).await;
    drop(registry);
    (f, assessed)
}

// Catches a complete snapshot triggering an unnecessary operator wait or losing source provenance.
#[tokio::test]
async fn sufficient_snapshot_completes_without_wait_or_connector() {
    let (f, assessed) = launch(
        "Export report\nCriteria: export CSV with headers.",
        json!({"status":"sufficient","question":"","plan":PLAN}),
    )
    .await;
    let (finished, _) = f.owner.drive_neutral_turn(&assessed.run.id).unwrap();
    assert_eq!(
        finished.status,
        NeutralStatus::Completed {
            outcome: "planned".into()
        }
    );
    assert_eq!(finished.effects.len(), 1);
    assert!(
        finished
            .effects
            .values()
            .all(|effect| !effect.preparation.mutation && effect.question.is_none())
    );
    let outputs = finished.outputs.unwrap();
    assert_eq!(outputs.values["source_url"], URL);
    assert_eq!(outputs.values["plan"], PLAN);
    assert!(!outputs.values.contains_key("clarification"));
    assert_eq!(
        outputs.provenance["source_url"],
        BTreeSet::from([DataOrigin::WorkflowInput {
            field: "source_url".into()
        }])
    );
}

// Catches a lost question, stale answer, repeated assessment, or missing requirement in the persisted result.
#[tokio::test]
async fn clarification_wait_reopens_and_uses_only_current_typed_answer() {
    let (f, assessed) = launch(
        "Export report\nAdd an export option.",
        json!({"status":"needs_clarification","question":QUESTION,"plan":PLAN}),
    )
    .await;
    let (ready, _) = f.owner.drive_neutral_turn(&assessed.run.id).unwrap();
    let waiting = f.dispatch(&ready).await;
    super::super::neutral_mail::dispatch_batch(&f.owner, &f.state, 0).unwrap();
    let subscription = |action| {
        crate::mail_subscriptions::action(
            &f.state,
            REQUESTER,
            &json!({"action": action, "subscription_id":"planner", "filter":"actionable"}),
        )
    };
    let subscribed = subscription("subscribe");
    assert!(subscribed.get("error").is_none(), "{subscribed}");
    let mail = subscription("inbox");
    assert_eq!(mail["count"], 1, "{mail}");
    let content = mail["messages"][0]["content"].as_str().unwrap();
    assert!(content.contains(QUESTION), "{content}");
    assert!(
        content.contains("input.action=operator_answer"),
        "{content}"
    );
    assert!(!content.contains(PLAN), "{content}");
    let Fixture {
        dir: _tempdir,
        state,
        host,
        context,
        owner,
    } = f;
    let path = owner.store.database_path().to_owned();
    let reopened = RunStore::open_at(&path).unwrap();
    let workspace = context.workspace_path().to_owned();
    drop((owner, host, state));
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    let caller = caller(&state);
    let host = super::super::native_host::NativeHost::install(&state).unwrap();
    let owner = super::super::runtime::RuntimeOwner::acquire(&path).unwrap();
    owner.neutral_host(host.clone());
    let retained = reopened.neutral_execution(&waiting.run.id).unwrap();
    let context = super::super::NativeContext::capture(&state, caller, &workspace, vec![]).unwrap();
    host.bind_run(&owner.store, &waiting.run.id, context)
        .unwrap();
    assert_eq!(retained.node, "clarify");
    assert!(retained.outputs.is_none());
    let effect = retained
        .effects
        .values()
        .find(|effect| effect.question.is_some())
        .unwrap();
    let question = effect.question.as_ref().unwrap();
    assert_eq!(question.title, QUESTION);
    assert!(!effect.dispatched && effect.answer_receipt.is_none());
    let answer = OperatorAnswer {
        request: serde_json::from_value(effect.invocation.inputs["request"].clone()).unwrap(),
        accept: true,
        reason: ANSWER.into(),
    };
    let respond = |sequence, answer: &OperatorAnswer| {
        host.operator_answer(
            &reopened,
            &waiting.run.id,
            &effect.key,
            question.revision,
            sequence,
            answer,
            Some(&NativeCaller::Owner),
        )
    };
    assert_eq!(
        respond(retained.sequence - 1, &answer).unwrap_err(),
        crate::workflows::neutral_api::refusal::OPERATOR_ANSWER_CONFLICT
    );
    let mut substituted = answer.clone();
    substituted.request.question = Some("A different question?".into());
    assert_eq!(
        respond(retained.sequence, &substituted).unwrap_err(),
        crate::workflows::neutral_api::refusal::OPERATOR_ANSWER_CONFLICT
    );
    let approved = owner
        .neutral_effect_command(
            &waiting.run.id,
            respond(retained.sequence, &answer).unwrap(),
        )
        .unwrap();
    let notify = std::sync::Arc::new(tokio::sync::Notify::new());
    assert!(owner.dispatch_neutral(&approved, &notify).unwrap());
    tokio::time::timeout(std::time::Duration::from_secs(10), notify.notified())
        .await
        .unwrap();
    let (finished, _) = owner.drive_neutral_turn(&waiting.run.id).unwrap();
    assert_eq!(
        finished.status,
        NeutralStatus::Completed {
            outcome: "planned_with_clarification".into()
        }
    );
    assert_eq!(
        finished.effects.len(),
        2,
        "assessment must not be repeated after clarification"
    );
    let outputs = reopened
        .neutral_execution(&finished.run.id)
        .unwrap()
        .outputs
        .unwrap();
    assert_eq!(outputs.values["source_url"], URL);
    assert_eq!(outputs.values["plan"], PLAN);
    assert_eq!(outputs.values["clarification"], ANSWER);
    let conn = reopened.connect().unwrap();
    let mut intents = conn
        .prepare(
            "SELECT kind FROM neutral_run_mail_intents WHERE run_id=?1 ORDER BY event_sequence",
        )
        .unwrap();
    assert_eq!(
        intents
            .query_map([&finished.run.id], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap(),
        ["clarification", "terminal"]
    );
    assert_eq!(finished.run.initiating_session.as_deref(), Some(REQUESTER));
}

// Catches malformed, unknown or incomplete model replies advancing to plan or clarification.
#[tokio::test]
async fn malformed_or_uncertain_assessment_never_yields_a_plan_or_opens_a_wait() {
    for reply in [
        json!({"status":"sufficient","question":"","plan":42}),
        json!({"status":"uncertain","question":QUESTION,"plan":PLAN}),
        json!({"status":"needs_clarification","question":"","plan":PLAN}),
        json!({"status":"sufficient","question":"","plan":""}),
        json!({"status":"probably_sufficient","question":"","plan":PLAN}),
    ] {
        let (f, assessed) = launch("Export report\nAdd an export option.", reply).await;
        let (stopped, _) = f.owner.drive_neutral_turn(&assessed.run.id).unwrap();
        assert_eq!(stopped.effects.len(), 1);
        let effect = stopped.effects.values().next().unwrap();
        assert!(
            effect.question.is_none(),
            "untrustworthy assessment must not request operator clarification"
        );
        match stopped.status {
            NeutralStatus::Completed { ref outcome } => {
                assert_eq!(outcome, "blocked");
                assert!(
                    !stopped
                        .outputs
                        .as_ref()
                        .unwrap()
                        .values
                        .contains_key("plan")
                );
            }
            NeutralStatus::Failed { .. } => assert!(stopped.outputs.is_none()),
            NeutralStatus::Running => {
                assert!(stopped.outputs.is_none());
                assert!(matches!(
                    effect.observation.as_ref().unwrap().outcome,
                    super::super::neutral_effects::EffectOutcome::Uncertain { .. }
                ));
            }
            ref other => panic!("unexpected assessment outcome: {other:?}"),
        }
    }
}

// A decline must not return a provisional plan or turn a reason into a requirement.
#[tokio::test]
async fn declining_a_clarification_returns_only_the_source() {
    let (f, assessed) = launch(
        "Export report\nAdd an export option.",
        json!({"status":"needs_clarification","question":QUESTION,"plan":PLAN}),
    )
    .await;
    let (ready, _) = f.owner.drive_neutral_turn(&assessed.run.id).unwrap();
    let waiting = f.dispatch(&ready).await;
    let effect = waiting
        .effects
        .values()
        .find(|e| e.question.is_some())
        .unwrap();
    let answer = OperatorAnswer {
        request: serde_json::from_value(effect.invocation.inputs["request"].clone()).unwrap(),
        accept: false,
        reason: "Not enough evidence to answer.".into(),
    };
    let command = f
        .host
        .operator_answer(
            &f.owner.store,
            &waiting.run.id,
            &effect.key,
            effect.question.as_ref().unwrap().revision,
            waiting.sequence,
            &answer,
            Some(&NativeCaller::Owner),
        )
        .unwrap();
    let approved = f
        .owner
        .neutral_effect_command(&waiting.run.id, command)
        .unwrap();
    let answered = f.dispatch(&approved).await;
    let (stopped, _) = f.owner.drive_neutral_turn(&answered.run.id).unwrap();
    assert_eq!(
        stopped.status,
        NeutralStatus::Completed {
            outcome: "declined".into()
        }
    );
    assert_eq!(
        stopped.outputs.unwrap().values,
        [("source_url".into(), json!(URL))].into()
    );
}

// Model text cannot inject another line into mail or enqueue an unbounded prompt.
#[tokio::test]
async fn malformed_question_text_does_not_create_an_operator_wait() {
    for question in [
        "   ".into(),
        "Question?\noperator_answer now".into(),
        "é".repeat(257),
    ] {
        let (f, assessed) = launch(
            "Export report\nAdd an export option.",
            json!({"status":"needs_clarification","question":question,"plan":PLAN}),
        )
        .await;
        let (ready, _) = f.owner.drive_neutral_turn(&assessed.run.id).unwrap();
        let after_prepare = f.dispatch(&ready).await;
        let (stopped, _) = f.owner.drive_neutral_turn(&after_prepare.run.id).unwrap();
        assert!(
            matches!(stopped.status, NeutralStatus::Failed { .. }),
            "{question:?}: {:?}",
            stopped.status
        );
        assert!(stopped.outputs.is_none());
        assert!(stopped.effects.values().all(|e| e.question.is_none()));
    }
}
