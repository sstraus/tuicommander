//! Recovered roles retain their report and admission identity.
use super::NativeCaller;
use super::native_host::NativeHost;
use super::native_test_support::Fixture;
use super::neutral_runtime::NeutralHost;
use serde_json::json;

// Catches a recovered reviewer returning generic `result` instead of `report`,
// spending a second review ticket, or accepting an old session after continuation.
#[tokio::test]
async fn recovered_role_keeps_report_identity_and_single_review_ticket() {
    recover_role(false).await;
}

// Catches a settled native tool result being dropped during implementer recovery,
// the original story write being repeated, or recovery spending a review ticket.
#[tokio::test]
async fn recovered_implementer_keeps_settled_native_tool_result_without_review_ticket() {
    recover_role(true).await;
}

async fn recover_role(with_tool: bool) {
    use super::neutral_effects::{EffectCommand, EffectOutcome, NeutralEffect};
    use super::neutral_execution::NeutralResult;
    use super::neutral_model_tools::ModelSession;
    use std::collections::BTreeMap;
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let f = Fixture::new();
    let (protocol, runtime) = super::neutral_model_adapter_tests::fixture("{\"next\":7}", false);
    super::runtime::native_public_support::attach(&f);
    let mut policy = crate::workflows::review_policy::ReviewAdmissionPolicy {
        scope: "recover-role".into(),
        evidence: Default::default(),
    };
    policy.evidence.max_reviews = 1;
    policy.evidence.max_repairs = 0;
    let tool_story = with_tool.then(|| {
        use crate::stories::{NewPlan, NewStory, StoryCommand, StoryOrigin, StoryStore};
        let stories = StoryStore::open().unwrap();
        let plan = stories
            .create_plan(NewPlan {
                project: f.context.workspace_path().to_string_lossy().into_owned(),
                title: "Recovered implementation".into(),
                source: "fixture".into(),
            })
            .unwrap();
        let story = stories
            .create_story(NewStory {
                plan_id: plan.id,
                title: "Original tool write".into(),
                criteria: vec!["Persisted evidence".into()],
                priority: 2,
                story_type: None,
                origin: StoryOrigin::Native,
                file_scope: vec![],
            })
            .unwrap();
        stories
            .transition(&story.id, story.revision, StoryCommand::StartManual)
            .unwrap()
    });
    let tools = with_tool.then(|| {
        use super::neutral_model_tools::{ModelToolBinding, ModelToolPolicy};
        let catalog = crate::workflows::native_operation_catalog().unwrap();
        let descriptor = catalog
            .descriptors()
            .find(|d| d.handler.name == "native.story.transition")
            .unwrap()
            .clone();
        ModelToolPolicy {
            tools: BTreeMap::from([(
                "update_story".into(),
                ModelToolBinding {
                    instance: crate::workflows::catalog::ActivityInstance {
                        descriptor: descriptor.id.clone(),
                        config: BTreeMap::new(),
                        execution_policy: "native".into(),
                    },
                    descriptor,
                },
            )]),
            max_calls: 2,
            max_concurrency: 1,
        }
    });
    let run = super::native_agent_test_support::role_run_custom(
        &f,
        if with_tool { "implementer" } else { "reviewer" },
        &runtime,
        NativeCaller::Owner,
        tools,
        |definition| {
            if !with_tool {
                definition.instances[0]
                    .config
                    .insert("policy".into(), json!(policy));
            }
            definition.instances[0].config.get_mut("request").unwrap()["limits"]["max_context_bytes"] =
                json!(65536);
        },
    );
    let invocation = super::native_agent_test_support::invocation(&run);
    let effect =
        NeutralEffect::prepare(invocation.clone(), f.host.prepare(&invocation).unwrap()).unwrap();
    let key = effect.key.clone();
    let previous = ModelSession {
        connection: uuid::Uuid::new_v4().to_string(),
        session: "before-restart".into(),
        generation: 1,
    };
    for command in [
        EffectCommand::Prepare {
            effect: Box::new(effect),
        },
        EffectCommand::Dispatch { key: key.clone() },
        EffectCommand::BindModel {
            key: key.clone(),
            session: previous.clone(),
        },
    ] {
        f.owner
            .neutral_effect_command(&run.run.id, command)
            .unwrap();
    }
    let bound = f.host.binding(&invocation).unwrap();
    if !with_tool {
        super::native_review_policy::reserve(&bound.context, &bound.store, &key).unwrap();
    }
    let settled_tool = if let Some(story) = &tool_story {
        use super::neutral_model_tools::ModelToolCall;
        use crate::stories::StoryStore;
        let call = ModelToolCall {
            parent: key.clone(),
            session: previous.clone(),
            id: "original-story-write".into(),
            name: "update_story".into(),
        };
        let arguments = BTreeMap::from([(
            "request".into(),
            json!({"story":story.id,"revision":story.revision,"command":{"check_criterion":0}}),
        )]);
        assert!(
            f.owner
                .start_model_tool(call.clone(), arguments.clone())
                .is_err()
        );
        let snapshot = f.owner.store.neutral_execution(&run.run.id).unwrap();
        let child = snapshot
            .effects
            .values()
            .find(|effect| effect.tool.is_some())
            .unwrap();
        f.owner
            .neutral_effect_command(
                &run.run.id,
                EffectCommand::Answer {
                    key: child.key.clone(),
                    revision: 1,
                    approved: true,
                },
            )
            .unwrap();
        let child = f
            .owner
            .start_model_tool(call.clone(), arguments.clone())
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let changed = f.owner.neutral_effect_updates.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if f.owner
                    .store
                    .neutral_execution(&run.run.id)
                    .unwrap()
                    .effect(&child.key)
                    .unwrap()
                    .settled()
                {
                    break;
                }
                changed.await;
            }
        })
        .await
        .expect("native story tool settles");
        let changed = StoryStore::open().unwrap().get_story(&story.id).unwrap();
        assert!(changed.checked[0]);
        let child = f
            .owner
            .store
            .neutral_execution(&run.run.id)
            .unwrap()
            .effect(&child.key)
            .unwrap()
            .clone();
        Some((child, call, arguments, changed.revision))
    } else {
        None
    };
    f.owner
        .neutral_effect_command(
            &run.run.id,
            EffectCommand::Observe {
                key: key.clone(),
                observation: super::neutral_effects::EffectObservation {
                    stopped: false,
                    outcome: EffectOutcome::Uncertain {
                        diagnostic: "interrupted role response".into(),
                    },
                },
            },
        )
        .unwrap();
    let retained = f.owner.store.neutral_execution(&run.run.id).unwrap();
    let context = retained.model_recovery_context(&key).unwrap();
    if let Some((child, call, _, _)) = &settled_tool {
        let value: serde_json::Value = serde_json::from_str(&context).unwrap();
        assert_eq!(value["results"].as_array().unwrap().len(), 1);
        assert_eq!(value["results"][0]["call"]["id"], call.id);
        assert_eq!(
            value["results"][0]["arguments"]["request"]["story"],
            tool_story.as_ref().unwrap().id
        );
        assert!(retained.effect(&child.key).unwrap().settled());
        std::fs::write(
            protocol.path().join("expected-mediated"),
            "--allow\ntool(tuicommander/update_story)\n",
        )
        .unwrap();
    }
    let mut request = super::native_agent::request(&invocation).unwrap();
    request.context.push(context.clone());
    let scenario = protocol.path().join("scenario.jsonl");
    let steps = std::fs::read_to_string(&scenario)
        .unwrap()
        .lines()
        .map(|line| {
            let mut step: serde_json::Value = serde_json::from_str(line).unwrap();
            if step["expect"]["method"] == "session/prompt" {
                step["expect"]["params"]["prompt"] =
                    json!([{"type":"text","text":request.prompt().unwrap()}]);
            }
            step.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&scenario, steps).unwrap();
    // Native recovery launches in the bound workspace, not the scenario builder's directory.
    let mut excludes = std::fs::OpenOptions::new()
        .append(true)
        .open(f.context.workspace_path().join(".git/info/exclude"))
        .unwrap();
    for entry in std::fs::read_dir(protocol.path()).unwrap() {
        use std::io::Write;
        let entry = entry.unwrap();
        writeln!(excludes, "/{}", entry.file_name().to_str().unwrap()).unwrap();
        std::fs::copy(
            entry.path(),
            f.context.workspace_path().join(entry.file_name()),
        )
        .unwrap();
    }
    let observation = f
        .host
        .reconcile(retained.effect(&key).unwrap().clone())
        .await
        .unwrap();
    let retained = f.owner.store.neutral_execution(&run.run.id).unwrap();
    let resumed = retained
        .effect(&key)
        .unwrap()
        .model_session
        .as_ref()
        .unwrap()
        .clone();
    assert_ne!(resumed, previous);
    let current = retained.effect(&key).unwrap();
    // Recovery reuses its retained ticket; re-admitting the same key sees the spent budget.
    if !with_tool {
        let reentry = super::native_role_budget::admit(&bound, current)
            .unwrap()
            .expect("a spent one-review budget must reject fresh entry");
        assert!(matches!(reentry.outcome, EffectOutcome::Completed {
            result: NeutralResult::Completed { ref outcome, .. }
        } if outcome == "exhausted"));
    }
    let conn = f.owner.store.connect().unwrap();
    let has_admissions: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='native_review_admissions')", [], |row| row.get(0)).unwrap();
    let count: i64 = if has_admissions {
        conn.query_row(
            "SELECT count(*) FROM native_review_admissions WHERE run=?1",
            [&run.run.id],
            |row| row.get(0),
        )
        .unwrap()
    } else {
        0
    };
    assert_eq!(count, if with_tool { 0 } else { 1 });
    let EffectOutcome::Completed {
        result: NeutralResult::Completed { outputs, .. },
    } = &observation.outcome
    else {
        panic!("expected a report");
    };
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs["report"]["source"], run.inputs["source"]);
    assert_eq!(outputs["report"]["identity"], json!(resumed));
    assert_eq!(outputs["report"]["report"], json!({"next":7}));
    assert!(
        f.owner
            .neutral_effect_command(
                &run.run.id,
                EffectCommand::ResumeModel {
                    key: key.clone(),
                    previous,
                    session: ModelSession {
                        connection: "late".into(),
                        session: "stale".into(),
                        generation: 3
                    },
                    results_digest: crate::workflows::catalog::content_digest(&context).unwrap()
                }
            )
            .is_err()
    );
    f.owner
        .neutral_effect_command(
            &run.run.id,
            EffectCommand::Observe {
                key: key.clone(),
                observation,
            },
        )
        .unwrap();
    if let Some((child, call, arguments, revision)) = &settled_tool {
        let recovered = f.owner.store.neutral_execution(&run.run.id).unwrap();
        assert_eq!(
            recovered
                .effects
                .values()
                .filter(|effect| effect.tool.is_some())
                .count(),
            1
        );
        assert_eq!(
            recovered.effect(&child.key).unwrap().observation,
            child.observation
        );
        assert!(
            f.owner
                .start_model_tool(call.clone(), arguments.clone())
                .is_err(),
            "old-generation tool calls must not re-enter after recovery"
        );
        let story = crate::stories::StoryStore::open()
            .unwrap()
            .get_story(&tool_story.as_ref().unwrap().id)
            .unwrap();
        assert_eq!(
            story.revision, *revision,
            "recovery repeated the native story write"
        );
        assert!(story.checked[0]);
    }
    assert!(
        NativeHost::model_observation(&bound, current, BTreeMap::from([("next".into(), json!(8))]))
            .is_err()
    );
}
