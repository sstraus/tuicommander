use super::super::native_test_support::Fixture;
use super::neutral_transport_fixture::call;
use crate::workflows::WorkflowStore;
use crate::workflows::catalog::{DescriptorId, WorkflowCatalog};
use crate::workflows::neutral_host::NeutralCatalogHost;
use crate::workflows::run::NeutralHost;
use serde_json::{Value, json};

// Catches: the same-draft replay path reads a stale runtime pin instead of
// publishing today's contract, or republishing silently weakens an old pin.
#[tokio::test]
async fn neutral_publish_replaces_stale_runtime_pins_without_retargeting_old_revisions() {
    for (namespace, name, version) in [
        ("model", "request", 1),
        ("agent", "role", 1),
        ("agent", "role", 2),
    ] {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().into());
        let f = Fixture::new();
        let project = f.context.workspace_path().to_string_lossy().into_owned();
        let original_executable = f
            .context
            .workspace_path()
            .join("ego-before")
            .to_string_lossy()
            .into_owned();
        {
            let mut config = f.state.config.write();
            config.ego_executable = original_executable.clone();
            config.ego_profile = "exact-profile".into();
        }
        let catalog = f.host.catalog(&project).unwrap();
        let descriptor = catalog
            .get(&DescriptorId {
                namespace: namespace.into(),
                name: name.into(),
                version,
            })
            .unwrap();
        let mut activity_config =
            json!({"request":super::super::neutral_model_adapter_tests::request()});
        if namespace == "agent" {
            activity_config["role"] = json!("reviewer");
        }
        let output = if namespace == "agent" {
            "report"
        } else {
            "result"
        };
        let outcomes: serde_json::Map<String, Value> = descriptor
            .outcomes
            .iter()
            .map(|outcome| (outcome.clone(), json!("done")))
            .collect();
        let definition = json!({
            "control":{"nodes":{"start":{"type":"start"},"work":{"type":"activity","activity":0},"done":{"type":"end","outcome":"done"}},"edges":{"start":{"next":"work"},"work":outcomes}},
            "inputs":descriptor.inputs,"outputs":descriptor.outputs,"subject":descriptor.subject,
            "outcomes":["done"],"instances":[{"descriptor":descriptor.id,"execution_policy":"local","config":activity_config}],
            "input_bindings":if namespace == "agent" {json!({"0":{"source":{"source":"workflow_input","field":"source"}}})} else {json!({})},
            "output_bindings":{(output):{"source":"activity_output","activity":0,"field":output}},
            "conditions":{},"collections":{},"loops":{},"forks":{},"subflows":[]
        });
        let draft = call(&f.state, &project, json!({"action":"create_draft","name":"Runtime pin","definition":definition,"editor":{}})).unwrap();
        let id = draft["value"]["id"].as_str().unwrap();
        let publish = json!({"action":"publish","id":id,"expected_revision":1});
        let first = call(&f.state, &project, publish.clone()).unwrap();
        assert_eq!(first["value"]["revision"], 1);
        assert_eq!(call(&f.state, &project, publish.clone()).unwrap(), first);
        let read_old = json!({"action":"get_publication","id":id,"revision":1});
        f.state.config.write().ego_executable = f
            .context
            .workspace_path()
            .join("ego-after")
            .to_string_lossy()
            .into_owned();
        let refusal = call(&f.state, &project, read_old.clone()).unwrap_err();
        assert!(refusal.contains("descriptor content mismatch"), "{refusal}");

        let second = call(&f.state, &project, publish.clone()).unwrap();
        assert_eq!(second["value"]["revision"], 2);
        assert_ne!(second["value"]["pins"], first["value"]["pins"]);
        assert_eq!(call(&f.state, &project, publish).unwrap(), second);
        assert_eq!(
            call(&f.state, &project, read_old.clone()).unwrap_err(),
            refusal
        );
        assert!(refusal.contains("Settings > General > ego"), "{refusal}");
        assert!(refusal.contains("contract changed"), "{refusal}");
        assert!(
            refusal.contains("trigger and permission bindings"),
            "{refusal}"
        );

        f.state.config.write().ego_executable = original_executable;
        assert_eq!(call(&f.state, &project, read_old.clone()).unwrap(), first);
        f.state.config.write().ego_profile = "other-profile".into();
        assert_eq!(
            call(&f.state, &project, read_old.clone()).unwrap_err(),
            refusal
        );
        f.state.config.write().ego_profile = "exact-profile".into();
        // A non-runtime contract edit remains a refusal, not an accepted old pin.
        let mut changed = descriptor.clone();
        changed.purpose = "A different contract".into();
        let mut changed_catalog = WorkflowCatalog::new();
        changed_catalog.register(changed).unwrap();
        let error = WorkflowStore::open()
            .unwrap()
            .get_neutral_publication(
                &project,
                id,
                1,
                &changed_catalog,
                &f.host.registry().available_handlers(),
            )
            .unwrap_err();
        assert!(error.contains("descriptor content mismatch"), "{error}");
    }
}
