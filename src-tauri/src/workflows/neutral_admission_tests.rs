use super::WorkflowStore;
use super::catalog::{
    ActivityDescriptor, ActivityInstance, DescriptorId, FieldSchema, HandlerRef, ObjectSchema,
    SubjectSchema, ValueType, WorkflowCatalog,
};
use super::neutral_admission::{HostAdmission, HostContext, HostRegistry, NeutralAdmissionService};
use super::neutral_publication::{NeutralDefinition, NeutralPublication};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

struct Context;
impl HostContext for Context {}

// Port contract test only: this is not a real host permission/freshness source.
struct Port {
    available: AtomicBool,
}
impl HostAdmission for Port {
    fn publication(
        &self,
        _: &dyn HostContext,
        _: &NeutralPublication,
        _: &ActivityDescriptor,
        _: &ActivityInstance,
    ) -> Result<(), String> {
        if self.available.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err("unknown host authority".into())
        }
    }
    fn dispatch(
        &self,
        _: &dyn HostContext,
        _: &NeutralPublication,
        _: &ActivityDescriptor,
        _: &ActivityInstance,
        _: &BTreeMap<String, Value>,
        _: Option<&BTreeMap<String, Value>>,
    ) -> Result<(), String> {
        if self.available.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err("host permission revoked or subject stale".into())
        }
    }
}

fn fixture() -> (WorkflowCatalog, HandlerRef, NeutralDefinition) {
    let id = DescriptorId {
        namespace: "sample".into(),
        name: "read".into(),
        version: 1,
    };
    let handler = HandlerRef {
        name: "host.read".into(),
        version: 1,
    };
    let mut catalog = WorkflowCatalog::new();
    catalog
        .register(ActivityDescriptor {
            id: id.clone(),
            purpose: "Read".into(),
            target: None,
            handler: handler.clone(),
            config: ObjectSchema::default(),
            inputs: ObjectSchema {
                fields: BTreeMap::from([(
                    "query".into(),
                    FieldSchema {
                        value_type: ValueType::String,
                        required: true,
                        default: None,
                    },
                )]),
            },
            subject: None,
            outputs: ObjectSchema::default(),
            outcomes: BTreeSet::from(["done".into()]),
            required_capabilities: BTreeSet::from(["repo.read".into()]),
            execution_policies: BTreeSet::from(["local".into()]),
        })
        .unwrap();
    let field = FieldSchema {
        value_type: ValueType::String,
        required: true,
        default: None,
    };
    let mut definition = NeutralDefinition {
        control: crate::workflows::neutral_control::ControlGraph {
            nodes: BTreeMap::new(),
            edges: BTreeMap::new(),
        },
        input_bindings: BTreeMap::new(),
        conditions: BTreeMap::new(),
        collections: BTreeMap::new(),
        loops: BTreeMap::new(),
        forks: BTreeMap::new(),
        end_output_bindings: BTreeMap::new(),
        output_bindings: BTreeMap::new(),
        outputs: ObjectSchema::default(),
        outcomes: BTreeSet::from(["done".into()]),
        inputs: ObjectSchema {
            fields: BTreeMap::from([("query".into(), field.clone())]),
        },
        subject: Some(SubjectSchema {
            required: true,
            fields: ObjectSchema {
                fields: BTreeMap::from([("id".into(), field)]),
            },
        }),
        instances: vec![ActivityInstance {
            descriptor: id,
            config: BTreeMap::new(),
            execution_policy: "local".into(),
        }],
        subflows: vec![],
    };
    definition.control =
        super::neutral_contract_fixture::authored_control(&mut definition, &catalog);
    (catalog, handler, definition)
}

// Catches: labels, absent host context, or missing/unknown adapters granting publication.
#[test]
fn publication_refuses_missing_context_handler_and_capability() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let store = WorkflowStore::open_at(&dir.path().join("workflows.sqlite3")).unwrap();
    let (catalog, handler, definition) = fixture();
    let port = Port {
        available: AtomicBool::new(true),
    };
    let mut registry = HostRegistry::default();
    let service = NeutralAdmissionService {
        store: &store,
        catalog: &catalog,
        registry: &registry,
    };
    assert!(
        service
            .publish(None, "/project", "one", 0, definition.clone())
            .unwrap_err()
            .contains("host context unavailable")
    );
    assert!(
        service
            .publish(Some(&Context), "/project", "one", 0, definition.clone())
            .unwrap_err()
            .contains("handler unavailable")
    );
    registry.handlers.insert(handler, &port);
    let service = NeutralAdmissionService {
        store: &store,
        catalog: &catalog,
        registry: &registry,
    };
    assert!(
        service
            .publish(Some(&Context), "/project", "one", 0, definition.clone())
            .unwrap_err()
            .contains("capability adapter unavailable")
    );
    assert!(
        store
            .get_neutral_publication(
                "/project",
                "one",
                1,
                &catalog,
                &registry.handlers.keys().cloned().collect()
            )
            .is_err()
    );
    registry.capabilities.insert("repo.read".into(), &port);
    port.available.store(false, Ordering::SeqCst);
    let service = NeutralAdmissionService {
        store: &store,
        catalog: &catalog,
        registry: &registry,
    };
    assert!(
        service
            .publish(Some(&Context), "/project", "one", 0, definition.clone())
            .unwrap_err()
            .contains("unknown host authority")
    );
    let mut forged = serde_json::to_value(&definition).unwrap();
    forged["approved"] = json!(true);
    forged["grants"] = json!(["repo.read"]);
    assert!(serde_json::from_value::<NeutralDefinition>(forged).is_err());
}
