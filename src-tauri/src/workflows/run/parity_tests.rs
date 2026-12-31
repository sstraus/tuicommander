use super::super as run;
use super::parity_support::*;
use crate::workflows::WorkflowStore;
use crate::workflows::catalog::*;
use run::native_test_support::Fixture;
use run::neutral_execution::NeutralStatus;
use serde_json::json;

// Catches: pagination stops at expansion instead of executing pinned per-item
// subflows, or child returns cannot feed the ordered aggregate's condition.
// The responder is a documented local contract, never live-provider evidence.
#[tokio::test]
async fn public_paginated_http_runs_bounded_subflows_and_branches_on_ordered_aggregate() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut f = Fixture::new();
    let (state, base, server) = run::neutral_http_fixture_server::server(
        config.path(),
        vec![
            (200, json!({"items":[30,10],"next":"page2"}), None),
            (200, json!({"items":[20],"next":null}), None),
        ],
    )
    .await;
    let workspace = f.context.workspace_path().to_owned();
    f.state = state;
    f.host = run::native_host::NativeHost::install(&f.state).unwrap();
    f.context = run::NativeContext::capture(&f.state, run::NativeCaller::Owner, &workspace, vec![])
        .unwrap();
    f.owner.neutral_host(f.host.clone());
    let store = WorkflowStore::open().unwrap();
    let transform = script(
        "page-item",
        schema(json!({"value":field("integer"),"index":field("integer")})),
        schema(json!({"next":field("integer")})),
        "data=dict(next=q['inputs']['value']+1)",
    );
    let catalog = save(&f, &store, transform.clone());
    let mut child = graph(&[transform]);
    child.input_bindings=serde_json::from_value(json!({"0":{"value":{"source":"workflow_input","field":"value"},"index":{"source":"workflow_input","field":"index"}}})).unwrap();
    child.output_bindings = serde_json::from_value(
        json!({"next":{"source":"activity_output","activity":0,"field":"next"}}),
    )
    .unwrap();
    let child = publish(&f, &store, &catalog, "page-child", child);
    let call = subflow(&child, "page-subflow");
    save(&f, &store, call.clone());
    let mut http = run::native_family_tests::http();
    http.target = Some(ReusableTarget::Http {
        connector: run::neutral_http_fixture::contract(true),
        plugin: "workflow-http-test".into(),
        base: base.clone(),
    });
    http.outputs = schema(json!({"items":field("array")}));
    http.config.fields.get_mut("request").unwrap().default =
        Some(serde_json::to_value(run::neutral_http_fixture::operation(&base, true)).unwrap());
    let catalog = save(&f, &store, http.clone());
    let mut root = graph(&[http, call]);
    root.outputs = schema(json!({"items":field("array")}));
    root.outcomes = ["done".into(), "blocked".into()].into();
    root.control=serde_json::from_value(json!({"nodes":{"start":{"type":"start"},"work":{"type":"activity","activity":0},"each":{"type":"collection","scope":"pages"},"check":{"type":"condition","condition":"all"},"end":{"type":"end","outcome":"done"},"blocked":{"type":"end","outcome":"blocked"}},
        "edges":{"start":{"next":"work"},"work":{"complete":"each"},"each":{"complete":"check","blocked":"blocked"},"check":{"true":"end","false":"blocked","unknown":"blocked"}}})).unwrap();
    root.collections=serde_json::from_value(json!({"pages":{"collection":{"source":"activity_output","activity":0,"field":"items"},"item_type":"integer","body":1,"item_input":"value","index_input":"index","max_items":4,"max_concurrency":2,"empty":"complete","failure":"collect"}})).unwrap();
    root.conditions=serde_json::from_value(json!({"all":{"operator":"compare","comparison":"equal","left":{"source":"scope_output","scope":"pages","field":"completed"},"right":{"source":"constant","value":3}}})).unwrap();
    root.output_bindings = serde_json::from_value(
        json!({"items":{"source":"scope_output","scope":"pages","field":"items"}}),
    )
    .unwrap();
    let publication = publish(&f, &store, &catalog, "pages-parent", root);
    let finished = run(&f, &publication, json!({}), None).await;
    assert_eq!(
        finished.status,
        NeutralStatus::Completed {
            outcome: "done".into()
        },
        "{finished:?}"
    );
    let items = finished.outputs.as_ref().unwrap().values["items"]
        .as_array()
        .unwrap();
    assert_eq!(
        items
            .iter()
            .map(|i| i["outputs"]["next"].clone())
            .collect::<Vec<_>>(),
        vec![json!(31), json!(11), json!(21)]
    );
    let requests = server.await.unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].starts_with("GET /api/records?cursor=page2 HTTP/1.1\r\n"));
}
