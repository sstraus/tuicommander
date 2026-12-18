use super::neutral_model_adapter::run_request;
use super::neutral_model_request::{ModelLimits, ModelRequest, UnavailablePolicy};
use crate::acp::{
    AcpClientManager, EgoAcpConfig, McpBridgeError, McpBridgeHost, McpNotify, McpReply,
};
use crate::workflows::catalog::{FieldSchema, ObjectSchema, ValueType};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub(super) struct NoTools;
/// A host whose ledger admits one tool, like the converted implementer's stage_files.
struct StageTool;
impl McpBridgeHost for StageTool {
    fn has_inbox_subscriber(&self, _: &str) -> bool {
        false
    }
    fn connect(&self, _: Option<&str>, _: McpNotify) -> Result<String, McpBridgeError> {
        Ok("fixture".into())
    }
    fn message(&self, _: &str, _: String, _: Option<Map<String, Value>>) -> McpReply {
        Box::pin(async { Err(McpBridgeError::new(-32601, "no tools")) })
    }
    fn notification(&self, _: &str, _: String, _: Option<Map<String, Value>>) {}
    fn disconnect(&self, _: &str) {}
    fn preapproved_tools(&self) -> Vec<String> {
        vec!["stage_files".into()]
    }
}
impl McpBridgeHost for NoTools {
    fn has_inbox_subscriber(&self, _: &str) -> bool {
        false
    }
    fn connect(&self, _: Option<&str>, _: McpNotify) -> Result<String, McpBridgeError> {
        Ok("fixture".into())
    }
    fn message(&self, _: &str, _: String, _: Option<Map<String, Value>>) -> McpReply {
        Box::pin(async { Err(McpBridgeError::new(-32601, "no tools")) })
    }
    fn notification(&self, _: &str, _: String, _: Option<Map<String, Value>>) {}
    fn disconnect(&self, _: &str) {}
}
pub(super) fn request() -> ModelRequest {
    ModelRequest {
        profile: "exact-profile".into(),
        model: "fixture-model".into(),
        effort: "high".into(),
        instructions: "Transform literal context".into(),
        context: vec!["$(must remain literal)".into()],
        output_schema: ObjectSchema {
            fields: BTreeMap::from([(
                "next".into(),
                FieldSchema {
                    value_type: ValueType::Integer,
                    required: true,
                    default: None,
                },
            )]),
        },
        limits: ModelLimits {
            timeout_ms: 60_000,
            max_context_bytes: 1024,
            max_output_bytes: 32,
        },
        unavailable_policy: UnavailablePolicy::Fail,
    }
}
pub(super) fn fixture(output: &str, drift: bool) -> (tempfile::TempDir, EgoAcpConfig) {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    // The initialize answer is the one recorded from ego 0.4.23 over v2; the
    // option set and the model output are controlled, because what is under
    // test is how the adapter reads them, and a real model does not produce a
    // malformed or oversized answer on cue.
    std::fs::copy(
        "tests/fixtures/acp/ego-0.4.23-v2-initialize.json",
        dir.path().join("ego-0.4.23-v2-initialize.json"),
    )
    .unwrap();
    std::fs::write(dir.path().join("expected-profile.txt"), "exact-profile").unwrap();
    std::fs::write(dir.path().join("expected-mediated"), "").unwrap();
    let session = "01932d5e-0000-7000-8000-0000000000aa";
    let options = |model: &str| {
        json!([
            {"configId":"model","name":"Model","type":"select","currentValue":model,
             "options":[{"value":"fixture-model","name":"Fixture"}]},
            {"configId":"effort","name":"Effort","type":"select","currentValue":"high",
             "options":[{"value":"high","name":"High"}]}
        ])
    };
    let mut steps = vec![
        json!({"step":"expect","method":"initialize","capture":"init","params":{"protocolVersion":2}}),
        json!({"step":"respond","to":"init","result_file":"ego-0.4.23-v2-initialize.json"}),
        // No MCP listener runs and a mediated session gets no stdio bridge,
        // so the session names no server (v2 omits an empty list).
        json!({"step":"expect","method":"session/new","capture":"new",
               "forbid_params":["mcpServers"]}),
        json!({"step":"respond","to":"new","result":{"sessionId":session,"configOptions":options("fixture-model")}}),
    ];
    for (id, value) in [("model", "fixture-model"), ("effort", "high")] {
        steps.push(
            json!({"step":"expect","method":"session/set_config_option","capture":"set",
                          "params":{"configId":id,"type":"id","value":value}}),
        );
        steps.push(
            json!({"step":"respond","to":"set","result":{"configOptions":options(
                if drift { "substituted" } else { "fixture-model" }
            )}}),
        );
    }
    if !drift {
        steps.extend([
            json!({"step":"expect","method":"session/prompt","capture":"prompt","params":{"sessionId":session}}),
            json!({"step":"notify","method":"session/update","params":{"sessionId":session,
                "update":{"sessionUpdate":"state_update","state":"running","background":[]}}}),
            json!({"step":"respond","to":"prompt","result":{"messageId":"01a22645-3a8d-70d0-9141-f11bbee28e9c"}}),
            json!({"step":"notify","method":"session/update","params":{"sessionId":session,
                "update":{"sessionUpdate":"agent_message_chunk","messageId":"01a22645-4860-716f-af90-749f4ec3e48e",
                          "content":{"type":"text","text":output}}}}),
            json!({"step":"notify","method":"session/update","params":{"sessionId":session,
                "update":{"sessionUpdate":"state_update","state":"idle","stopReason":"end_turn","background":[]}}}),
        ]);
    }
    steps.push(json!({"step":"await_stdin_eof"}));
    std::fs::write(
        dir.path().join("scenario.jsonl"),
        steps
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let executable = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!(
            "tuic-acp-fixture-agent{}",
            std::env::consts::EXE_SUFFIX
        ));
    assert!(executable.is_file(), "nextest setup builds ACP fixture");
    (
        dir,
        EgoAcpConfig {
            executable,
            profile: "exact-profile".into(),
            master_prompt: String::new(),
            ai_chat: false,
        },
    )
}

// Catches waiting for an exact model value after the session advertised its options.
#[tokio::test]
async fn model_option_refuses_unoffered_value_without_waiting() {
    let (dir, runtime) = fixture("{}", false);
    let mut request = request();
    request.model = "missing-provider/missing-model".into();
    request.limits.timeout_ms = 5_000;
    let error = run_request(
        &AcpClientManager::new(),
        &request,
        &runtime,
        dir.path().into(),
        None,
        Arc::new(NoTools),
        |_| panic!("unoffered settings must not bind"),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error,
        "model unavailable: config option \"model\" does not offer \"missing-provider/missing-model\"; offered values: [\"fixture-model\"]"
    );
}

// Catches accidental broad launch flags, settings drift and session binding after prompting.
#[tokio::test]
async fn exact_model_request_uses_mediated_process_and_binds_before_result() {
    let (dir, runtime) = fixture("{\"next\":7}", false);
    let bound = Mutex::new(None);
    let result = run_request(
        &AcpClientManager::new(),
        &request(),
        &runtime,
        dir.path().into(),
        None,
        Arc::new(NoTools),
        |session| {
            assert_eq!(session.session, "01932d5e-0000-7000-8000-0000000000aa");
            *bound.lock().unwrap() = Some(session);
            Ok(())
        },
    )
    .await
    .unwrap();
    assert!(bound.lock().unwrap().is_some());
    assert_eq!(result, BTreeMap::from([("next".into(), json!(7))]));
}

// Catches a mediated launch that does not pre-approve the host's ledger-owned tools:
// ego then asks a person no unattended turn has, the host cancels, and every
// mediated call is refused ("stage_files may not opaque tuicommander/stage_files:
// permission was refused", live run 2026-11-13).
#[tokio::test]
async fn mediated_launch_preapproves_each_host_tool_in_ego() {
    let (dir, runtime) = fixture("{\"next\":7}", false);
    std::fs::write(
        dir.path().join("expected-mediated"),
        "--allow\ntool(tuicommander/stage_files)\n",
    )
    .unwrap();
    let result = run_request(
        &AcpClientManager::new(),
        &request(),
        &runtime,
        dir.path().into(),
        None,
        Arc::new(StageTool),
        |_| Ok(()),
    )
    .await;
    assert_eq!(result, Ok(BTreeMap::from([("next".into(), json!(7))])));
}

// Catches silent model substitution even when set-config returns a successful response.
#[tokio::test]
async fn mismatched_acknowledgment_never_binds_or_prompts() {
    let (dir, runtime) = fixture("unused", true);
    let error = run_request(
        &AcpClientManager::new(),
        &request(),
        &runtime,
        dir.path().into(),
        None,
        Arc::new(NoTools),
        |_| panic!("substituted model must not bind"),
    )
    .await
    .unwrap_err();
    assert!(error.contains("not acknowledged"), "{error}");
}

// Catches unbounded buffering and permissive extraction of fenced/non-object responses.
#[tokio::test]
async fn malformed_and_oversized_model_responses_fail_closed() {
    for (output, expected) in [
        ("```json\n{\"next\":7}\n```", "complete JSON"),
        ("xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", "byte limit"),
        ("{\"next\":\"wrong\"}", "wrong type"),
    ] {
        let (dir, runtime) = fixture(output, false);
        let error = run_request(
            &AcpClientManager::new(),
            &request(),
            &runtime,
            dir.path().into(),
            None,
            Arc::new(NoTools),
            |_| Ok(()),
        )
        .await
        .unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

// Catches profile fallback, unsupported setting acceptance and ignored literal context limits.
#[test]
fn exact_request_rejects_unknown_settings_profile_fallback_and_oversized_context() {
    let mut request = request();
    let runtime = EgoAcpConfig {
        executable: std::env::current_exe().unwrap(),
        profile: "other".into(),
        master_prompt: String::new(),
        ai_chat: false,
    };
    assert!(
        request
            .validate(&runtime)
            .unwrap_err()
            .contains("exact isolated")
    );
    let mut value = serde_json::to_value(&request).unwrap();
    value["temperature"] = json!(0.5);
    assert!(serde_json::from_value::<ModelRequest>(value).is_err());
    let runtime = EgoAcpConfig {
        profile: request.profile.clone(),
        ..runtime
    };
    request.limits.max_context_bytes = 1;
    assert!(
        request
            .validate(&runtime)
            .unwrap_err()
            .contains("context exceeds")
    );
    request.unavailable_policy = UnavailablePolicy::Fail;
    let mut value = serde_json::to_value(&request).unwrap();
    value["unavailable_policy"] = json!("substitute");
    assert!(serde_json::from_value::<ModelRequest>(value).is_err());
}

// Catches the adapter waiting its whole declared timeout when ego reports that
// session setup failed, then hiding ego's reason behind a generic timeout.
#[tokio::test]
async fn failed_ego_session_configuration_fails_at_once_with_ego_error() {
    // Refusals carry the reason in `message`; internal errors carry it in `data`.
    for (error, reason) in [
        (
            json!({"code":-32602,"message":"adaptive source crosses a hard write floor"}),
            "adaptive source crosses a hard write floor",
        ),
        (
            json!({"code":-32603,"message":"Internal error","data":"control store unreadable"}),
            "control store unreadable",
        ),
    ] {
        failed_configuration_case(error, reason).await;
    }
}

async fn failed_configuration_case(ego_error: Value, reason: &str) {
    let (dir, runtime) = fixture("unused", true);
    let session = "01932d5e-0000-7000-8000-0000000000aa";
    // Ego's deferred readiness shape (ego-acp serve.rs failed_config_options).
    let steps = [
        json!({"step":"expect","method":"initialize","capture":"init","params":{"protocolVersion":2}}),
        json!({"step":"respond","to":"init","result_file":"ego-0.4.23-v2-initialize.json"}),
        json!({"step":"expect","method":"session/new","capture":"new"}),
        json!({"step":"respond","to":"new","result":{"sessionId":session,
            "_meta":{"it.straus.ego/configOptions":{"state":"pending"}}}}),
        json!({"step":"notify","method":"session/update","params":{"sessionId":session,
            "update":{"sessionUpdate":"config_option_update","configOptions":[],
                "_meta":{"it.straus.ego/configOptions":{"state":"failed"},
                    "it.straus.ego/error":ego_error}}}}),
        json!({"step":"await_stdin_eof"}),
    ];
    std::fs::write(
        dir.path().join("scenario.jsonl"),
        steps
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let error = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        run_request(
            &AcpClientManager::new(),
            &request(),
            &runtime,
            dir.path().into(),
            None,
            Arc::new(NoTools),
            |_| panic!("a failed session must not bind"),
        ),
    )
    .await
    .expect("a failed ego session must not wait for the 60 s request limit")
    .unwrap_err();
    assert!(error.contains(reason), "{error}");
}

// Catches setting effort before the model: ego offers only the efforts of the
// current model (`ego-cli acp_controls.rs` `efforts(model, ..)`), so a valid
// model/effort pair the profile default lacks waits for an offer that never
// arrives and fails as a timeout instead of reaching the prompt. Also catches
// treating a pending session/new response as a refusal before options arrive.
#[tokio::test]
async fn effort_offered_only_by_requested_model_is_set_after_the_model() {
    let (dir, runtime) = fixture("{\"next\":7}", false);
    let session = "01932d5e-0000-7000-8000-0000000000aa";
    let options = |model: &str, effort: &str, efforts: &[&str]| {
        json!([
            {"configId":"model","name":"Model","type":"select","currentValue":model,
             "options":[{"value":"default-model","name":"Default"},
                        {"value":"fixture-model","name":"Fixture"}]},
            {"configId":"effort","name":"Effort","type":"select","currentValue":effort,
             "options":efforts.iter().map(|e| json!({"value":e,"name":e})).collect::<Vec<_>>()}
        ])
    };
    let steps = [
        json!({"step":"expect","method":"initialize","capture":"init","params":{"protocolVersion":2}}),
        json!({"step":"respond","to":"init","result_file":"ego-0.4.23-v2-initialize.json"}),
        json!({"step":"expect","method":"session/new","capture":"new"}),
        json!({"step":"respond","to":"new","result":{"sessionId":session,
            "_meta":{"it.straus.ego/configOptions":{"state":"pending"}}}}),
        json!({"step":"notify","method":"session/update","params":{"sessionId":session,
            "update":{"sessionUpdate":"config_option_update",
                "configOptions":options("default-model","off",&["off"])}}}),
        json!({"step":"expect","method":"session/set_config_option","capture":"model",
               "params":{"configId":"model","type":"id","value":"fixture-model"}}),
        json!({"step":"respond","to":"model","result":{
            "configOptions":options("fixture-model","off",&["off","high"])}}),
        json!({"step":"expect","method":"session/set_config_option","capture":"effort",
               "params":{"configId":"effort","type":"id","value":"high"}}),
        json!({"step":"respond","to":"effort","result":{
            "configOptions":options("fixture-model","high",&["off","high"])}}),
        json!({"step":"expect","method":"session/prompt","capture":"prompt","params":{"sessionId":session}}),
        json!({"step":"notify","method":"session/update","params":{"sessionId":session,
            "update":{"sessionUpdate":"state_update","state":"running","background":[]}}}),
        json!({"step":"respond","to":"prompt","result":{"messageId":"01a22645-3a8d-70d0-9141-f11bbee28e9c"}}),
        json!({"step":"notify","method":"session/update","params":{"sessionId":session,
            "update":{"sessionUpdate":"agent_message_chunk","messageId":"01a22645-4860-716f-af90-749f4ec3e48e",
                      "content":{"type":"text","text":"{\"next\":7}"}}}}),
        json!({"step":"notify","method":"session/update","params":{"sessionId":session,
            "update":{"sessionUpdate":"state_update","state":"idle","stopReason":"end_turn","background":[]}}}),
        json!({"step":"await_stdin_eof"}),
    ];
    std::fs::write(
        dir.path().join("scenario.jsonl"),
        steps
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let mut request = request();
    request.limits.timeout_ms = 5_000;
    let result = run_request(
        &AcpClientManager::new(),
        &request,
        &runtime,
        dir.path().into(),
        None,
        Arc::new(NoTools),
        |_| Ok(()),
    )
    .await;
    assert_eq!(result, Ok(BTreeMap::from([("next".into(), json!(7))])));
}

// Catches a cancelled run retaining its workspace forever because host.model (or
// a scoped role) never stops the original ACP connection, or starts a recovery prompt.
#[tokio::test]
async fn cancelled_run_with_in_flight_model_releases_workspace_after_original_transport_stops() {
    use super::native_agent_test_support::role_run_custom;
    use super::native_test_support::Fixture;
    use super::neutral_effects::EffectOutcome;
    use super::neutral_execution::{NeutralExecutionCommand, NeutralResult, NeutralStatus};
    use crate::workflows::data_binding::DataSource;
    use std::time::Duration;
    use tokio::sync::Notify;

    for (role, cooperative) in [(false, false), (true, false), (false, true)] {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().into());
        let f = Fixture::new();
        f.state.workflow_runtime.attach_owner(f.owner.clone());
        let (protocol, runtime) = fixture("unused", false);
        let scenario = std::fs::read_to_string(protocol.path().join("scenario.jsonl")).unwrap();
        let mut steps: Vec<Value> = scenario
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let accepted = steps
            .iter()
            .position(|s| s["step"] == "respond" && s["to"] == "prompt")
            .unwrap();
        steps.truncate(accepted + 1);
        steps.push(json!({"step":"expect","method":"session/cancel", "params":{"sessionId":"01932d5e-0000-7000-8000-0000000000aa"}}));
        if cooperative {
            steps.push(json!({"step":"notify","method":"session/update","params":{
                "sessionId":"01932d5e-0000-7000-8000-0000000000aa",
                "update":{"sessionUpdate":"state_update","state":"idle","stopReason":"cancelled","background":[]}}}));
            steps.push(json!({"step":"expect_no_frame"}));
        } else {
            // Records that session/cancel reached the original process, which
            // deliberately keeps the turn and transport open until killed.
            steps.push(json!({"step":"await_file","path":"never-complete-cancel"}));
        }
        std::fs::write(
            protocol.path().join("scenario.jsonl"),
            steps
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
        for entry in std::fs::read_dir(protocol.path()).unwrap() {
            let path = entry.unwrap().path();
            std::fs::copy(
                &path,
                f.context.workspace_path().join(path.file_name().unwrap()),
            )
            .unwrap();
        }
        super::check::git_output(f.context.workspace_path(), &["add", "."]).unwrap();
        tuic_git::git::git_commit_blocking(
            f.context.workspace_path().to_string_lossy().into_owned(),
            "cancellation protocol fixture".into(),
            Some(false),
        )
        .unwrap();
        let run = role_run_custom(
            &f,
            "reviewer",
            &runtime,
            super::NativeCaller::Owner,
            None,
            |definition| {
                if !role {
                    let descriptor = super::native_model::descriptor(&runtime).unwrap();
                    definition.instances[0].descriptor = descriptor.id;
                    definition.instances[0].config =
                        BTreeMap::from([("request".into(), json!(request()))]);
                    definition.input_bindings = BTreeMap::from([(0, BTreeMap::new())]);
                    definition.outputs = descriptor.outputs;
                    definition.output_bindings = BTreeMap::from([(
                        "result".into(),
                        DataSource::ActivityOutput {
                            activity: 0,
                            field: "result".into(),
                        },
                    )]);
                    definition
                        .control
                        .edges
                        .get_mut("work")
                        .unwrap()
                        .remove("exhausted");
                }
            },
        );
        let notify = Arc::new(Notify::new());
        assert_eq!(run.status, NeutralStatus::Running, "{run:?}");
        assert!(f.owner.dispatch_neutral(&run, &notify).unwrap(), "{run:?}");
        // Setup has its own generous bound; cancellation timing starts only
        // after the actual ACP turn is running and its identity is persisted.
        let (key, session, id) = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let current = f.owner.store.neutral_execution(&run.run.id).unwrap();
                if let Some(effect) = current.effects.values().next()
                    && let Some(session) = &effect.model_session
                {
                    let id = serde_json::from_value(json!(session.connection)).unwrap();
                    if f.state
                        .acp
                        .snapshot(id)
                        .unwrap()
                        .attachments
                        .iter()
                        .any(|a| {
                            a.active_turn
                                .as_ref()
                                .is_some_and(|t| t.state == crate::acp::AcpTurnState::Running)
                        })
                    {
                        break (effect.key.clone(), session.clone(), id);
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("ACP fixture must reach a running turn");
        // A retained connection id without its generation cannot stop anything.
        let mut wrong = session.clone();
        wrong.generation += 1;
        assert!(
            super::neutral_model_adapter::stop_model_transport(&f.state.acp, &wrong)
                .await
                .unwrap_err()
                .contains("generation differs")
        );
        assert!(f.state.acp.snapshot(id).unwrap().settlement.is_none());
        let cancelled = f
            .owner
            .neutral_command(
                &run.run.id,
                "cancel-live-model",
                0,
                NeutralExecutionCommand::Cancel,
            )
            .unwrap();
        assert!(
            super::native_worker::release_workspace(&f.state, &cancelled)
                .await
                .unwrap_err()
                .contains("not settled and stopped")
        );
        tokio::time::timeout(Duration::from_secs(15), async {
            super::runtime::run_actor(Arc::downgrade(&f.owner), run.run.id.clone(), notify.clone())
                .await;
            while !f.owner.neutral_effect_calls.lock().is_empty() {
                notify.notified().await;
            }
        })
        .await
        .expect("cancel must settle independently of the model request deadline");
        let ended = f.owner.store.neutral_execution(&run.run.id).unwrap();
        assert_eq!(ended.status, NeutralStatus::Cancelled);
        let effect = ended.effect(&key).unwrap();
        assert!(effect.cancel_started && effect.settled(), "{effect:?}");
        assert_eq!(effect.model_session.as_ref(), Some(&session));
        assert!(
            matches!(&effect.observation.as_ref().unwrap().outcome, EffectOutcome::Completed { result: NeutralResult::Failed { diagnostic } } if diagnostic.contains("cancelled"))
        );
        let stop = f.state.acp.snapshot(id).unwrap().settlement.unwrap();
        assert_eq!(stop.generation, session.generation);
        assert_eq!(
            f.state.acp.connection_ids(),
            vec![id],
            "no recovery transport may be launched"
        );
        if !cooperative {
            assert!(
                f.context
                    .workspace_path()
                    .join("waiting-for-offer")
                    .is_file(),
                "session/cancel must reach the original process before kill"
            );
        }
        let released = super::native_worker::release_workspace(&f.state, &ended)
            .await
            .unwrap();
        assert_eq!(released["released"], true);
        assert_eq!(released["run_id"], run.run.id);
    }
}

// Catches the observer dropping model shutdown after five seconds even though
// cancel dispatch, turn grace and transport join allow seven seconds in total.
#[tokio::test]
async fn cancelled_model_keeps_stop_evidence_arriving_after_five_seconds() {
    use super::native_agent_test_support::{invocation, role_run};
    use super::native_test_support::Fixture;
    use super::neutral_effects::{EffectCommand, EffectObservation, EffectOutcome, NeutralEffect};
    use super::neutral_execution::{NeutralExecutionCommand, NeutralResult};
    use super::neutral_runtime::NeutralHost;
    use std::time::Duration;
    use tokio::sync::Notify;

    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let f = Fixture::new();
    let (_protocol, runtime) = fixture("unused", false);
    let run = role_run(&f, "reviewer", &runtime);
    let invocation = invocation(&run);
    let preparation = f.host.prepare(&invocation).unwrap();
    let effect = NeutralEffect::prepare(invocation, preparation).unwrap();
    let key = effect.key.clone();
    f.owner
        .neutral_effect_command(
            &run.run.id,
            EffectCommand::Prepare {
                effect: Box::new(effect),
            },
        )
        .unwrap();
    f.owner
        .neutral_effect_command(&run.run.id, EffectCommand::Dispatch { key: key.clone() })
        .unwrap();
    f.owner
        .neutral_command(
            &run.run.id,
            "cancel-before-stop-evidence",
            0,
            NeutralExecutionCommand::Cancel,
        )
        .unwrap();
    let cancelled = f
        .owner
        .neutral_effect_command(&run.run.id, EffectCommand::Cancel { key: key.clone() })
        .unwrap();
    let effect = cancelled.effect(&key).unwrap();
    let notify = Arc::new(Notify::new());
    f.owner.observe_neutral_future(
        run.run.id.clone(),
        effect,
        format!("cancel:{}:{}", effect.reruns, key.digest),
        Box::pin(async {
            // Supply a stop observation inside the model adapter's declared
            // budget. The subject here is the observer, not ACP process cleanup.
            tokio::time::sleep(Duration::from_secs(6)).await;
            Ok(EffectObservation {
                stopped: true,
                outcome: EffectOutcome::Completed {
                    result: NeutralResult::Failed {
                        diagnostic: "model cancellation transport stopped".into(),
                    },
                },
            })
        }),
        notify.clone(),
    );
    tokio::time::timeout(Duration::from_secs(15), notify.notified())
        .await
        .expect("cancellation observation must complete within its hang bound");
    let retained = f.owner.store.neutral_execution(&run.run.id).unwrap();
    let effect = retained.effect(&key).unwrap();
    assert!(
        effect.settled(),
        "valid model stop evidence must not become uncertainty: {:?}",
        effect.observation
    );
}
