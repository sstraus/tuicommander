use super::*;
use crate::workflows::{catalog::*, neutral_api::model::*};
use serde_json::{Value, json};
use tuic_ipc::paths::CanonicalPath as _;

use super::neutral_transport_fixture::{call, source, state};

// Catches: HTTP buffers numeric mapping keys incorrectly, changes reply casing,
// loses editor metadata, accepts stale writes or crosses project ownership.
#[tokio::test]
async fn neutral_transport_draft_roundtrip_preserves_mapping_keys_and_project_revision() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let (project, _source, definition) = source();
    let path = project
        .path()
        .canonical_path()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let state = state();
    let input = json!({"action":"create_draft","name":"neutral","definition":definition,"editor":{"labels":{"work":"Classifier"},"presets":{}}});
    let request = Request::builder()
        .method("POST")
        .uri(format!("/workflows/neutral/action?path={path}"))
        .header("content-type", "application/json")
        .body(Body::from(input.to_string()))
        .unwrap();
    let response = crate::mcp_http::build_router(state.clone(), false, true)
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let reply: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(reply["type"], "draft");
    assert_eq!(
        reply["value"]["definition"]["input_bindings"]["0"]["value"]["field"],
        "value"
    );
    let id = reply["value"]["id"].as_str().unwrap();
    assert_eq!(
        call(&state, &path, json!({"action":"get_draft","id":id})).unwrap(),
        reply
    );
    let updated=call(&state,&path,json!({"action":"update_draft","id":id,"expected_revision":1,"name":"renamed","definition":definition,"editor":{"labels":{"work":"Reviewer"}}})).unwrap();
    assert_eq!(updated["value"]["revision"], 2);
    assert!(call(&state,&path,json!({"action":"update_draft","id":id,"expected_revision":1,"name":"stale","definition":definition})).is_err());
    let foreign = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    assert!(
        call(
            &state,
            foreign.path().to_str().unwrap(),
            json!({"action":"get_draft","id":id})
        )
        .is_err()
    );
    assert!(
        call(&state, &path, json!({"action":"catalog"}))
            .unwrap_err()
            .contains("native catalog not installed")
    );
    assert!(
        serde_json::from_value::<NeutralAction>(json!({"action":"catalog","grants":["write"]}))
            .is_err()
    );
}

// Catches: client labels grant native rights, publication drops internal graphs,
// cloning changes pinned content, preview executes effects, or mapping errors lose their link.
#[tokio::test]
async fn neutral_transport_catalog_publication_preview_keep_native_authority() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let (project, source, definition) = source();
    let path = project
        .path()
        .canonical_path()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let state = state();
    state
        .workflow_runtime
        .install_neutral_catalog_host(source.clone());
    let catalog = call(&state, &path, json!({"action":"catalog"})).unwrap();
    assert_eq!(
        catalog["value"]["activities"][0]["id"],
        json!(source.template.descriptor.id)
    );
    let draft=call(&state,&path,json!({"action":"create_draft","name":"operation","definition":definition,"editor":{"labels":{"work":"Reviewer"}}})).unwrap();
    let id = draft["value"]["id"].as_str().unwrap();
    source.denied.store(true, Ordering::Release);
    assert!(
        call(
            &state,
            &path,
            json!({"action":"publish","id":id,"expected_revision":1})
        )
        .unwrap_err()
        .contains("native authority refused")
    );
    source.denied.store(false, Ordering::Release);
    let pinned = call(
        &state,
        &path,
        json!({"action":"publish","id":id,"expected_revision":1}),
    )
    .unwrap();
    assert_eq!(pinned["value"]["definition"], json!(definition));
    assert_eq!(pinned["value"]["editor"]["labels"]["work"], "Reviewer");
    let discovered = call(&state, &path, json!({"action":"catalog"})).unwrap();
    assert_eq!(discovered["value"]["metanodes"], json!([pinned["value"]]));

    assert_eq!(
        call(
            &state,
            &path,
            json!({"action":"publish","id":id,"expected_revision":1})
        )
        .unwrap(),
        pinned,
        "an unchanged draft returns its existing publication"
    );
    let changed=call(&state,&path,json!({"action":"update_draft","id":id,"expected_revision":1,"name":"operation","definition":definition,"editor":{"labels":{"work":"Writer"}}})).unwrap();
    assert_eq!(
        content_digest(&changed["value"]["definition"]).unwrap(),
        content_digest(&pinned["value"]["definition"]).unwrap()
    );
    let pinned_again = call(
        &state,
        &path,
        json!({"action":"get_publication","id":id,"revision":1}),
    )
    .unwrap();
    assert_eq!(pinned_again, pinned);
    let clone = call(
        &state,
        &path,
        json!({"action":"clone_publication","id":id,"revision":1,"name":"copy"}),
    )
    .unwrap();
    assert_ne!(clone["value"]["id"], id);
    assert_eq!(clone["value"]["definition"], json!(definition));
    let preview = call(
        &state,
        &path,
        json!({"action":"preview","definition":definition,"inputs":{"value":7},"subject":null}),
    )
    .unwrap();
    assert_eq!(
        preview["value"]["activities"][0]["inputs"]["value"]["state"]["value"],
        7
    );
    assert_eq!(
        preview["value"]["activities"][0]["effect_intent"]["mutation"],
        false
    );
    assert_eq!(source.calls.load(Ordering::Acquire), 0);
    let mut invalid = json!(definition);
    invalid["input_bindings"]["0"]["value"] = json!({"source":"constant","value":"wrong type"});
    let validation = call(
        &state,
        &path,
        json!({"action":"validate","definition":invalid}),
    )
    .unwrap();
    assert_eq!(validation["value"]["valid"], false);
    assert!(
        validation["value"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["path"] == "/definition/input_bindings/0/value")
    );
    if std::env::var_os("TUIC_NEUTRAL_FIXTURE_CAPTURE").is_some() {
        println!(
            "WER015_AUTHORING_FIXTURE={}",
            json!({"provenance":"Observed neutral authoring services with internal host.increment fixture; not production native provider or external service evidence","project":path,"catalog":discovered,"draft":draft,"updated_draft":changed,"publication":pinned,"clone":clone,"preview":preview,"validation":validation})
        );
    }
}

// Catches: production host installation misses the existing owner, neutral wait
// and result commits emit no lifecycle cursor, or inspectors lose retained output.
#[tokio::test]
async fn neutral_transport_owner_emits_wait_and_result_cursors_and_retains_inspection() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let (project, source, definition) = source();
    let path = project
        .path()
        .canonical_path()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let state = state();
    let owner = RuntimeOwner::acquire(&config.path().join("workflow_runs.sqlite3")).unwrap();
    *owner.state.lock() = Arc::downgrade(&state);
    *state.workflow_runtime.owner.lock() = Some(owner.clone());
    *state.workflow_runtime.state.lock() = Arc::downgrade(&state);
    state
        .workflow_runtime
        .install_neutral_catalog_host(source.clone());
    let draft = call(
        &state,
        &path,
        json!({"action":"create_draft","name":"run","definition":definition}),
    )
    .unwrap();
    let id = draft["value"]["id"].as_str().unwrap();
    call(
        &state,
        &path,
        json!({"action":"publish","id":id,"expected_revision":1}),
    )
    .unwrap();
    let mut bus = state.event_bus.subscribe();
    let request = json!({"publication":{"project":path,"id":id,"revision":1},"request_id":"start-once","inputs":{"value":7},"subject":null,"limits":{"max_activations":20,"max_concurrency":1,"max_duration_ms":60000}});
    let started = call(&state, &path, json!({"action":"start","request":request})).unwrap();
    let run_id = started["value"]["snapshot"]["run"]["id"].as_str().unwrap();
    let finished = loop {
        let event = bus.recv().await.unwrap();
        if let crate::state::AppEvent::WorkflowRunChanged { repo_path, payload } = event {
            assert_eq!(repo_path, path);
            assert_eq!(payload["runId"], run_id);
            let view = call(
                &state,
                &path,
                json!({"action":"inspect","run_id":run_id,"after_sequence":0,"limit":500}),
            )
            .unwrap();
            if view["value"]["snapshot"]["status"]["type"] == "completed" {
                break view;
            }
        }
    };
    assert_eq!(
        finished["value"]["snapshot"]["outputs"]["values"]["answer"],
        8
    );
    let events = &finished["value"]["events"];
    assert!(
        events
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"]["decision"]["type"] == "arm_wait")
    );
    assert_eq!(source.calls.load(Ordering::Acquire), 1);
    let retry = call(&state, &path, json!({"action":"start","request":request})).unwrap();
    assert_eq!(retry["value"]["snapshot"]["run"]["id"], run_id);
    assert_eq!(source.calls.load(Ordering::Acquire), 1);
    let page = call(
        &state,
        &path,
        json!({"action":"events","run_id":run_id,"after_sequence":1,"limit":1}),
    )
    .unwrap();
    assert_eq!(page["value"][0]["sequence"], 2);
    if std::env::var_os("TUIC_NEUTRAL_FIXTURE_CAPTURE").is_some() {
        let catalog = call(&state, &path, json!({"action":"catalog"})).unwrap();
        let publication = call(
            &state,
            &path,
            json!({"action":"get_publication","id":id,"revision":1}),
        )
        .unwrap();
        println!(
            "WER015_ENGINE_FIXTURE={}",
            json!({"provenance":"Observed real neutral engine ledger with internal host.increment fixture; not production native provider or external service evidence","project":path,"catalog":catalog,"publication":publication,"inspection":finished})
        );
    }
}

fn script_source_request(source: Value) -> Value {
    json!({
        "action":"save_script", "expected_version":0,
        "script":{"id":{"namespace":"user","name":"source-test","version":1},
        "purpose":"Observe typed input", "program":"sh", "source":source,
        "inputs":{"fields":{"text":{"value_type":"string","required":true}}},
        "outputs":{"fields":{"answer":{"value_type":"integer","required":true}}},
        "outcomes":["done"],
        "policy":{
            "version":1,"timeout_secs":5,"input_bytes":4096,"stdout_bytes":4096,
            "stderr_bytes":4096,"artifact_limit":0,"resources":[],"environment_refs":{},
            "secret_refs":{},"mutation":false,"retry":"never",
            "reconciliation":{"type":"read_only"},"output":{"type":"structured"}
        }}
    })
}

// Catches: executing the live file or newest catalog version instead of the published
// bytes, admitting a provenance-free start, or mistaking invalid output/timeout for success.
#[tokio::test]
async fn script_authoring_test_recipe_runs_only_the_published_source_with_scoped_start() {
    use crate::workflows::{NativeCaller, neutral_api::neutral_action};

    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let root = project.path().canonical_path().unwrap();
    let path = root.to_str().unwrap();
    let state = state();
    let owner = RuntimeOwner::acquire(&config.path().join("workflow_runs.sqlite3")).unwrap();
    *owner.state.lock() = Arc::downgrade(&state);
    state.workflow_runtime.attach_owner(owner);
    super::super::native_host::NativeHost::install(&state).unwrap();

    let file = root.join("fixture.py");
    let body = r#"
import json, sys
q = json.load(sys.stdin)
mode = q['inputs']['text']
if mode == 'timeout':
    import time
    time.sleep(60)
elif mode == 'invalid':
    print('{}')
else:
    print(json.dumps(dict(version=1, identity=q['identity'], outcome='done',
                          data=dict(answer=len(mode)), artifacts={})))
"#;
    std::fs::write(&file, body).unwrap();
    let mut save = script_source_request(json!({"type":"file","path":"fixture.py"}));
    save["script"]["program"] = json!(if cfg!(windows) { "python" } else { "python3" });
    save["script"]["policy"]["timeout_secs"] = json!(2);
    let operation = call(&state, path, save.clone()).unwrap();
    let definition = json!({
        "control":{"nodes":{"start":{"type":"start"},"work":{"type":"activity","activity":0},
            "end":{"type":"end","outcome":"done"}},"edges":{"start":{"next":"work"},"work":{"done":"end"}}},
        "instances":[{"descriptor":operation["value"]["id"],"config":{},"execution_policy":"local"}],
        "inputs":operation["value"]["inputs"],"outputs":operation["value"]["outputs"],"outcomes":["done"],
        "input_bindings":{"0":{"text":{"source":"workflow_input","field":"text"}}},
        "output_bindings":{"answer":{"source":"activity_output","activity":0,"field":"answer"}},
        "conditions":{},"collections":{},"loops":{},"forks":{},"subflows":[]
    });
    let draft = call(
        &state,
        path,
        json!({"action":"create_draft","name":"Single-script fixture","definition":definition}),
    )
    .unwrap();
    let id = draft["value"]["id"].as_str().unwrap();
    let publication = call(
        &state,
        path,
        json!({"action":"publish","id":id,"expected_revision":1}),
    )
    .unwrap();
    assert_eq!(publication["value"]["revision"], 1);
    assert_eq!(
        call(&state, path, json!({"action":"list_runs"})).unwrap()["value"]
            .as_array()
            .unwrap()
            .as_slice(),
        [] as [serde_json::Value; 0]
    );

    // A broken replacement must not affect the published v1 fixture.
    std::fs::write(&file, "raise SystemExit(19)").unwrap();
    save["script"]["id"]["version"] = json!(2);
    save["expected_version"] = json!(1);
    call(&state, path, save).unwrap();
    for mode in ["normal", "invalid", "timeout"] {
        let request = json!({"action":"start","request":{
            "publication":{"project":path,"id":id,"revision":1},"request_id":mode,
            "inputs":{"text":mode},"subject":null,
            "limits":{"max_activations":4,"max_concurrency":1,"max_duration_ms":30000}
        }});
        assert!(
            call(&state, path, request.clone())
                .unwrap_err()
                .contains("authenticated backend caller provenance")
        );
        let action = serde_json::from_value(request).unwrap();
        let reply = neutral_action(&state, path, action, Some(NativeCaller::Owner)).unwrap();
        let reply = serde_json::to_value(reply).unwrap();
        let run_id = reply["value"]["snapshot"]["run"]["id"].as_str().unwrap();
        let finished = tokio::time::timeout(std::time::Duration::from_secs(12), async {
            loop {
                let view = call(
                    &state,
                    path,
                    json!({"action":"inspect","run_id":run_id,"after_sequence":0,"limit":50}),
                )
                .unwrap();
                if view["value"]["snapshot"]["status"]["type"] != "running" {
                    break view;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("script fixture did not settle");
        let snapshot = &finished["value"]["snapshot"];
        assert_eq!(
            snapshot["run"]["closure"]["descriptors"][0]["target"]["invocation"]["script"],
            body
        );
        match mode {
            "normal" => {
                assert_eq!(snapshot["status"]["type"], "completed", "{snapshot}");
                assert_eq!(snapshot["outputs"]["values"]["answer"], 6);
            }
            _ => {
                assert_eq!(snapshot["status"]["type"], "failed", "{snapshot}");
                assert!(snapshot["outputs"].is_null());
                let diagnostic = snapshot["status"]["diagnostic"].as_str().unwrap();
                let expected = if mode == "invalid" {
                    "script protocol:"
                } else {
                    "script stopped without successful result (exit -1)"
                };
                assert!(diagnostic.contains(expected), "{mode}: {diagnostic}");
            }
        }
    }
}

// Catches: mutable path invocations, source normalization, execution during
// save, loss of typed fields after reopen, and stale writers replacing v1.
#[test]
fn script_source_authoring_pins_exact_versions_after_file_changes() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let root = project.path().canonical_path().unwrap();
    let path = root.to_str().unwrap();
    let file = root.join("transform.sh");
    let marker = root.join("unexpected-execution");
    let body = format!("  touch '{}'; # λ\r\n\n", marker.display());
    std::fs::write(&file, &body).unwrap();
    let state = state();
    super::super::native_host::NativeHost::install(&state).unwrap();
    let first = script_source_request(json!({"type":"file","path":"transform.sh"}));
    let reply = call(&state, path, first.clone()).unwrap();
    assert_eq!(reply["type"], "operation");
    let saved = &reply["value"];
    assert_eq!(saved["handler"], json!({"name":"host.script","version":1}));
    assert_eq!(
        saved["target"],
        json!({"type":"script","invocation":{"type":"shell","version":1,"program":"sh","script":body}})
    );
    assert_eq!(saved["inputs"]["fields"]["text"]["value_type"], "string");
    assert_eq!(
        saved["outputs"]["fields"]["answer"]["value_type"],
        "integer"
    );
    assert_eq!(saved["outcomes"], json!(["done"]));
    assert!(!marker.exists());

    std::fs::write(&file, "replacement on disk").unwrap();
    assert!(
        call(&state, path, first.clone())
            .unwrap_err()
            .starts_with("conflict: stale reusable operation version")
    );
    let mut skipped = first;
    skipped["script"]["id"]["version"] = json!(3);
    skipped["expected_version"] = json!(1);
    assert!(
        call(&state, path, skipped)
            .unwrap_err()
            .starts_with("invalid: invalid reusable operation version")
    );
    let mut second =
        script_source_request(json!({"type":"text","text":"# independent inline body\n"}));
    second["script"]["id"]["version"] = json!(2);
    second["expected_version"] = json!(1);
    let second = call(&state, path, second).unwrap();
    assert_eq!(
        second["value"]["target"]["invocation"]["script"],
        "# independent inline body\n"
    );
    assert!(!marker.exists());
    std::fs::remove_file(file).unwrap();
    drop(state);
    let reopened = super::neutral_transport_fixture::state();
    super::super::native_host::NativeHost::install(&reopened).unwrap();
    let catalog = call(&reopened, path, json!({"action":"catalog"})).unwrap();
    let versions: Vec<_> = catalog["value"]["activities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|activity| activity["id"]["name"] == "source-test")
        .collect();
    assert_eq!(versions, vec![saved, &second["value"]]);
}

// Catches: malformed paths reading through the workflow API; invalid source
// or policy reserving an immutable version; wrong transport error class.
#[tokio::test]
async fn script_source_authoring_reports_http_source_and_contract_refusals() {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let root = project.path().canonical_path().unwrap();
    std::fs::write(root.join("large.sh"), "#".repeat(32_769)).unwrap();
    std::fs::write(root.join("binary.sh"), [0xff]).unwrap();
    let state = state();
    super::super::native_host::NativeHost::install(&state).unwrap();
    let request = |body: Value| {
        Request::builder()
            .method("POST")
            .uri(format!("/workflows/neutral/action?path={}", root.display()))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let app = crate::mcp_http::build_router(state, false, true);
    let mut invalid_policy = script_source_request(json!({"type":"text","text":"# no execution"}));
    invalid_policy["script"]["policy"]["timeout_secs"] = json!(0);
    for (body, text) in [
        (
            script_source_request(json!({"type":"file","path":"../outside.sh"})),
            "outside repository",
        ),
        (
            script_source_request(json!({"type":"file","path":root.join("binary.sh")})),
            "must be relative",
        ),
        (
            script_source_request(json!({"type":"file","path":"missing.sh"})),
            "missing.sh",
        ),
        (
            script_source_request(json!({"type":"file","path":"."})),
            "regular file",
        ),
        (
            script_source_request(json!({"type":"file","path":"large.sh"})),
            "32768 bytes",
        ),
        (
            script_source_request(json!({"type":"file","path":"binary.sh"})),
            "UTF-8",
        ),
        (
            script_source_request(json!({"type":"text","text":"\u{0}"})),
            "NUL",
        ),
        (invalid_policy, "invalid script execution limits"),
    ] {
        let response = app.clone().oneshot(request(body)).await.unwrap();
        let status = response.status();
        let reply: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
                .unwrap();
        assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
        assert!(
            reply["error"].as_str().unwrap().contains(text),
            "{reply} should mention {text}"
        );
    }
    let valid = script_source_request(json!({"type":"text","text":"# valid"}));
    assert_eq!(
        app.clone()
            .oneshot(request(valid.clone()))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        app.oneshot(request(valid)).await.unwrap().status(),
        StatusCode::CONFLICT
    );
}

// Catches a preview that shows missing required inputs as harmless absence or
// reports different default provenance from the actual execution preparation.
#[test]
fn preview_and_execution_agree_on_missing_required_inputs_and_defaults() {
    use super::super::neutral::{NeutralLimits, NeutralStartRequest};
    use super::super::neutral_execution::{NeutralExecutionCommand, NeutralStatus};
    use crate::workflows::neutral_admission::NeutralAdmissionService;
    use crate::workflows::neutral_host::NeutralCatalogHost;
    use crate::workflows::neutral_publication::PublicationRef;
    use std::collections::{BTreeMap, BTreeSet};

    let (dir, source, mut definition) = source();
    let mut descriptor = source.template.descriptor.clone();
    descriptor.inputs.fields.insert(
        "fallback".into(),
        FieldSchema {
            value_type: ValueType::Integer,
            required: false,
            default: Some(json!(41)),
        },
    );
    let mut catalog = WorkflowCatalog::new();
    catalog.register(descriptor.clone()).unwrap();
    let handlers = BTreeSet::from([descriptor.handler]);
    let workflows =
        crate::workflows::WorkflowStore::open_at(&dir.path().join("preview-definitions.sqlite3"))
            .unwrap();
    let owner = RuntimeOwner::acquire(&dir.path().join("preview-runs.sqlite3")).unwrap();
    let context = source.publication_context("/project").unwrap();
    let registry = super::super::neutral_runtime::NeutralHost::registry(source.as_ref());
    let mut unbound = definition.clone();
    unbound.input_bindings.get_mut(&0).unwrap().remove("value");
    let admission = NeutralAdmissionService {
        store: &workflows,
        catalog: &catalog,
        registry: &registry,
    };
    assert!(
        admission
            .publish(Some(context.as_ref()), "/project", "unbound", 0, unbound)
            .unwrap_err()
            .contains("binding.value: required target is unbound")
    );
    for (index, missing) in [false, true].into_iter().enumerate() {
        let inputs = if missing {
            // Legacy identity mapping accepts a workflow schema distinct from the activity's.
            definition.input_bindings.clear();
            definition.inputs = ObjectSchema::default();
            BTreeMap::new()
        } else {
            BTreeMap::from([("value".into(), json!(7))])
        };
        let preview = crate::workflows::neutral_api::validation::preview(
            source.as_ref(),
            "/project",
            definition.clone(),
            inputs.clone(),
            None,
            &catalog,
            &handlers,
        )
        .unwrap();
        let activity = &preview["activities"][0];
        assert_eq!(preview["validation"]["valid"], true, "{preview}");
        let id = format!("preview-{index}");
        let published = admission
            .publish(
                Some(context.as_ref()),
                "/project",
                &id,
                0,
                definition.clone(),
            )
            .unwrap();
        let run = owner
            .start_neutral(
                &workflows,
                &NeutralStartRequest {
                    handoff: Default::default(),
                    publication: PublicationRef {
                        project: "/project".into(),
                        id: published.id,
                        revision: published.revision,
                    },
                    request_id: id,
                    inputs,
                    subject: None,
                    limits: NeutralLimits {
                        max_activations: 20,
                        max_concurrency: 1,
                        max_duration_ms: 60_000,
                        effect_quotas: Default::default(),
                    },
                },
                &catalog,
                &handlers,
            )
            .unwrap();
        let mut execution = owner.store.neutral_execution(&run.id).unwrap();
        let started_at = execution.deadline_ms - 60_000;
        for at in [started_at, started_at + 1] {
            let decision = execution
                .decide(&NeutralExecutionCommand::Step, at)
                .unwrap()
                .unwrap();
            execution.apply(&decision).unwrap();
        }
        if missing {
            let NeutralStatus::Failed { diagnostic } = execution.status else {
                panic!("missing required input did not fail")
            };
            assert_eq!(diagnostic, "neutral inputs.value: required field missing");
            assert_eq!(activity["unavailable_reason"], diagnostic);
            assert!(activity["effect_intent"].is_null());
        } else {
            let attempt = execution.attempt.unwrap();
            assert_eq!(attempt.inputs["fallback"], json!(41));
            assert_eq!(activity["inputs"]["fallback"]["state"]["value"], json!(41));
            assert_eq!(
                activity["inputs"]["fallback"]["provenance"],
                json!(attempt.provenance["fallback"])
            );
            assert!(activity["unavailable_reason"].is_null(), "{activity}");
        }
    }
}

// Catches: publishing an unchanged draft twice failing or minting a second
// revision, and a publish race returning uncoded text that the transport serves
// as a 500 fault instead of a 409 conflict.
#[tokio::test]
async fn neutral_publish_returns_the_existing_revision_and_codes_races_as_conflicts() {
    use crate::workflows::neutral_admission::NeutralAdmissionService;
    use crate::workflows::neutral_api::refusal::{Refusal, classify};
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let (project, source, definition) = source();
    let path = project
        .path()
        .canonical_path()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let state = state();
    state
        .workflow_runtime
        .install_neutral_catalog_host(source.clone());
    let draft = call(&state, &path, json!({"action":"create_draft","name":"twice","definition":definition,"editor":{"labels":{}}})).unwrap();
    let id = draft["value"]["id"].as_str().unwrap().to_owned();
    let publish = json!({"action":"publish","id":id,"expected_revision":1});
    let first = call(&state, &path, publish.clone()).unwrap();
    assert_eq!(call(&state, &path, publish).unwrap(), first);
    let second = call(
        &state,
        &path,
        json!({"action":"get_publication","id":id,"revision":2}),
    )
    .unwrap_err();
    assert_eq!(classify(&second), Some(Refusal::NotFound), "{second}");

    // A publisher that read the draft before another client changed it.
    let store = crate::workflows::WorkflowStore::open().unwrap();
    let stale = store.get_neutral_draft(&path, &id).unwrap();
    call(&state, &path, json!({"action":"update_draft","id":id,"expected_revision":1,"name":"twice","definition":definition,"editor":{"labels":{"work":"Writer"}}})).unwrap();
    let host = state.workflow_runtime.neutral_catalog_host().unwrap();
    let registry = host.registry();
    let catalog = store
        .build_project_catalog(&path, &host.catalog(&path).unwrap(), &registry)
        .unwrap();
    let context = host.publication_context(&path).unwrap();
    let service = NeutralAdmissionService {
        store: &store,
        catalog: &catalog,
        registry: &registry,
    };
    let changed = service
        .publish_draft(Some(context.as_ref()), &stale)
        .unwrap_err();
    assert_eq!(classify(&changed), Some(Refusal::Conflict), "{changed}");
    // A publisher that read the publication revision before another publish.
    let behind = service
        .publish(Some(context.as_ref()), &path, &id, 0, definition.clone())
        .unwrap_err();
    assert_eq!(classify(&behind), Some(Refusal::Conflict), "{behind}");
}

// Catches: the boxed author base or the grouped author request changes the
// wire decoding of ordinal mapping keys, the proposal digest or the save reply.
#[tokio::test]
async fn neutral_transport_author_proposes_then_saves_the_digest_it_returned() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let (project, source, definition) = source();
    let path = tuic_ipc::paths::canonical_path(project.path())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let state = state();
    state.workflow_runtime.install_neutral_catalog_host(source);
    let author = |save_digest: Value| {
        call(
            &state,
            &path,
            json!({"action":"author","base":{"kind":"definition","name":"Authored","definition":definition},"target_operations":null,"save_digest":save_digest}),
        )
    };
    let proposal = author(Value::Null).unwrap();
    let value = &proposal["value"];
    assert_eq!(
        (
            &proposal["type"],
            &value["saved"],
            &value["name"],
            &value["changes"],
            &value["outcomes"],
            &value["validation"]["valid"],
        ),
        (
            &json!("authored"),
            &json!(false),
            &json!("Authored"),
            &json!([]),
            &json!(["done"]),
            &json!(true),
        ),
        "{proposal}"
    );
    let digest = value["digest"].clone();
    assert!(digest.as_str().is_some_and(|d| !d.is_empty()), "{proposal}");
    assert_eq!(author(Value::Null).unwrap()["value"]["digest"], digest);
    let saved = author(digest).unwrap();
    assert_eq!(
        (
            &saved["type"],
            &saved["value"]["saved"],
            &saved["value"]["name"],
            &saved["value"]["revision"],
        ),
        (
            &json!("authored"),
            &json!(true),
            &json!("Authored"),
            &json!(1)
        ),
        "{saved}"
    );
    let draft = call(
        &state,
        &path,
        json!({"action":"get_draft","id":saved["value"]["id"]}),
    )
    .unwrap();
    assert_eq!(
        draft["value"]["definition"]["input_bindings"]["0"]["value"]["field"],
        "value"
    );
    assert!(
        author(json!("stale-digest"))
            .unwrap_err()
            .contains("proposal changed")
    );
}
