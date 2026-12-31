//! Descriptors name native operations; only the installed host grants admission.
use super::catalog::{
    ActivityDescriptor, DescriptorId, FieldSchema, HandlerRef, ObjectSchema, SubjectSchema,
    ValueType, WorkflowCatalog,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const OPERATIONS: &[(&str, &str)] = &[
    (
        "operator.wait",
        "Retain an exact typed operator decision and fixed continuation",
    ),
    (
        "operator.automatic_close",
        "Close through native story authority after independent current proof",
    ),
    (
        "review.bounded",
        "Review an exact native artifact under an immutable run-wide reviewer admission budget",
    ),
    (
        "worker.workspace",
        "Allocate or resolve one registered run-owned linked worker checkout",
    ),
    (
        "worker.integrate",
        "Integrate one stopped worker commit, or return its conflict owner",
    ),
    (
        "agent.worker",
        "Run a visible worker and wait for its typed report",
    ),
    (
        "agent.worker.stop",
        "Stop one exact worker attempt from this run and return proof with its retained report",
    ),
    (
        "agent.context.read",
        "Read bounded source-bound plan, story, member and artifact material without tool authority",
    ),
    (
        "agent.report.read",
        "Resolve a current source-bound role report from its original effect",
    ),
    (
        "story.create",
        "Create owned story proposals with durable review caps and receipts",
    ),
    (
        "issue.triage",
        "Evaluate the exact admitted issue through an installed scoped report owner",
    ),
    (
        "issue.handoff",
        "Dispatch an accepted issue to its retained exact child publication",
    ),
    (
        "issue.graph.receipt",
        "Compose source-bound issue receipts from the exact graph-owned returned story child",
    ),
    (
        "issue.publication",
        "Publish one exact issue-bound artifact with separate stopped disposition evidence",
    ),
    (
        "issue.prepare",
        "Prepare one accepted issue plan and problem-preserving graph story proposal",
    ),
    (
        "issue.read",
        "Read the exact admitted issue and its backend source pin",
    ),
    (
        "issue.effect",
        "Comment or add a label on the exact admitted issue generation",
    ),
    (
        "workspace.pin",
        "Observe the exact native checkout identity",
    ),
    (
        "artifact.pin",
        "Pin committed regular-file artifacts in that checkout",
    ),
    (
        "verification.run",
        "Run one host-pinned native verification definition",
    ),
    (
        "story.cohort.observe",
        "Observe every selected native story and retain owned completion evidence",
    ),
    (
        "workspace.stage",
        "Write and stage listed workspace files for the controlled implementer",
    ),
    (
        "story.read",
        "Read one story of this project: revision, criteria count and status",
    ),
    (
        "story.cohort.created",
        "Return the cohort of stories this run created under one review, in order",
    ),
    (
        "story.batch.pending",
        "Select the next bounded ordered batch or its armed FIX owner with current child revisions",
    ),
    (
        "story.batch.admit",
        "Admit the next ordered cohort member into the single sequential batch slot",
    ),
    (
        "story.batch.land",
        "Credit the slot holder with an owned native push made after its admission",
    ),
    (
        "story.batch.pin",
        "Pin the landed unbatched members at the clean artifact that contains them",
    ),
    (
        "story.batch.verdict",
        "Retain the single critic verdict of the latest batch and arm a FIX re-entry",
    ),
    (
        "story.transition",
        "Apply a native revision-checked story transition",
    ),
    (
        "review.change",
        "Review the exact staged artifact through the native reviewer",
    ),
    (
        "commit.create",
        "Commit the exact approved index through the native Git service",
    ),
    (
        "publication.github",
        "Publish exact approved artifacts through native account-bound GitHub actions",
    ),
    (
        "publication.push",
        "Push the exact approved ref to a local bare repository through the native Git service",
    ),
];

fn object(name: &str, kind: ValueType) -> ObjectSchema {
    ObjectSchema {
        fields: BTreeMap::from([(
            name.into(),
            FieldSchema {
                value_type: kind,
                required: true,
                default: None,
            },
        )]),
    }
}

// Exact bodies captured by release tags. Runtime defaults remain bound to the installed profile.
const RELEASED_BODIES: &[&str] = &[
    // v2.1.0: snapshot without evidence enrichment.
    r#"{"config":{"fields":{}},"execution_policies":["local"],"handler":{"name":"installed.github.pull_request.snapshot","version":1},"id":{"name":"pull_request.snapshot","namespace":"github","version":1},"inputs":{"fields":{"base":{"default":null,"required":true,"value_type":"string"},"head":{"default":null,"required":true,"value_type":"string"},"number":{"default":null,"required":true,"value_type":"integer"},"repository":{"default":null,"required":true,"value_type":"string"}}},"outcomes":["ok","stale"],"outputs":{"fields":{"text":{"default":null,"required":false,"value_type":"string"},"title":{"default":null,"required":false,"value_type":"string"}}},"purpose":"Read one open GitHub pull request at its exact head/base, with the base...head patch","required_capabilities":[],"subject":null,"target":null}"#,
    // v2.1.0
    r#"{"config":{"fields":{"policy":{"default":null,"required":false,"value_type":"object"},"request":{"default":null,"required":true,"value_type":"object"},"role":{"default":null,"required":true,"value_type":"string"},"runtime":{"default":{"executable":"//workflow-fixture/bin/model","profile":"fixture-profile"},"required":true,"value_type":"object"},"tools":{"default":{"max_calls":1,"max_concurrency":1,"tools":{}},"required":true,"value_type":"object"}}},"execution_policies":["local"],"handler":{"name":"host.agent.role","version":1},"id":{"name":"role","namespace":"agent","version":1},"inputs":{"fields":{"data":{"default":null,"required":false,"value_type":"object"},"source":{"default":null,"required":true,"value_type":"object"}}},"outcomes":["complete"],"outputs":{"fields":{"report":{"default":null,"required":true,"value_type":"object"}}},"purpose":"Run a scoped role with an exact mediated profile, tools and typed report","required_capabilities":[],"subject":{"fields":{"fields":{"workspace":{"default":null,"required":true,"value_type":"workspace_reference"}}},"required":true},"target":null}"#,
    // v2.1.0
    r#"{"config":{"fields":{}},"execution_policies":["local"],"handler":{"name":"installed.github.pull_request.review","version":1},"id":{"name":"pull_request.review","namespace":"github","version":1},"inputs":{"fields":{"base":{"default":null,"required":true,"value_type":"string"},"body":{"default":null,"required":true,"value_type":"string"},"event":{"default":null,"required":true,"value_type":"string"},"head":{"default":null,"required":true,"value_type":"string"},"number":{"default":null,"required":true,"value_type":"integer"},"repository":{"default":null,"required":true,"value_type":"string"}}},"outcomes":["published","stale"],"outputs":{"fields":{"review_id":{"default":null,"required":false,"value_type":"integer"},"url":{"default":null,"required":false,"value_type":"string"}}},"purpose":"Publish one GitHub pull request review pinned to the exact head commit","required_capabilities":[],"subject":null,"target":null}"#,
    // v2.1.0
    r#"{"config":{"fields":{}},"execution_policies":["local"],"handler":{"name":"host.approval","version":1},"id":{"name":"approval","namespace":"inbox","version":1},"inputs":{"fields":{"details":{"default":"","required":false,"value_type":"string"},"text":{"default":null,"required":true,"value_type":"string"}}},"outcomes":["complete"],"outputs":{"fields":{"approved":{"default":null,"required":true,"value_type":"boolean"}}},"purpose":"Request an exact local approval in the workflow inbox","required_capabilities":[],"subject":null,"target":null}"#,
    // v2.1.4
    r#"{"config":{"fields":{}},"execution_policies":["local"],"handler":{"name":"installed.github.pull_request.check_gate","version":1},"id":{"name":"pull_request.check_gate","namespace":"github","version":1},"inputs":{"fields":{"head":{"default":null,"required":true,"value_type":"string"},"number":{"default":null,"required":true,"value_type":"integer"},"repository":{"default":null,"required":true,"value_type":"string"},"required_checks":{"default":null,"required":true,"value_type":"array"}}},"outcomes":["blocked","passed","stale","timeout","unavailable"],"outputs":{"fields":{"evidence":{"default":null,"required":true,"value_type":"object"}}},"purpose":"Read exact-head GitHub Actions and CircleCI-reported GitHub checks; do not trigger jobs","required_capabilities":[],"subject":null,"target":null}"#,
    // v2.1.4
    r#"{"config":{"fields":{}},"execution_policies":["native"],"handler":{"name":"native.agent.worker","version":1},"id":{"name":"agent.worker","namespace":"native","version":1},"inputs":{"fields":{"idle_ms":{"default":null,"required":true,"value_type":"integer"},"name":{"default":null,"required":false,"value_type":"string"},"overall_ms":{"default":null,"required":true,"value_type":"integer"},"prompt":{"default":null,"required":true,"value_type":"string"},"run_config":{"default":null,"required":true,"value_type":"string"},"workspace":{"default":null,"required":true,"value_type":"workspace_reference"}}},"outcomes":["blocked","exit_without_report","failed","idle_without_report","overall_timeout","ready"],"outputs":{"fields":{"receipt":{"default":null,"required":true,"value_type":"object"}}},"purpose":"Run a visible worker and wait for its typed report","required_capabilities":[],"subject":null,"target":null}"#,
    // v2.1.5
    r#"{"config":{"fields":{"policy":{"default":null,"required":false,"value_type":"object"},"request":{"default":null,"required":true,"value_type":"object"},"role":{"default":null,"required":true,"value_type":"string"},"runtime":{"default":{"executable":"//workflow-fixture/bin/model","profile":"fixture-profile"},"required":true,"value_type":"object"},"tools":{"default":{"max_calls":1,"max_concurrency":1,"tools":{}},"required":true,"value_type":"object"}}},"execution_policies":["local"],"handler":{"name":"host.agent.role","version":1},"id":{"name":"role","namespace":"agent","version":1},"inputs":{"fields":{"data":{"default":null,"required":false,"value_type":"object"},"source":{"default":null,"required":true,"value_type":"object"}}},"outcomes":["complete","exhausted"],"outputs":{"fields":{"report":{"default":null,"required":true,"value_type":"object"}}},"purpose":"Run a scoped role with an exact mediated profile, tools and typed report","required_capabilities":[],"subject":{"fields":{"fields":{"workspace":{"default":null,"required":true,"value_type":"workspace_reference"}}},"required":true},"target":null}"#,
    // v2.1.5
    r#"{"config":{"fields":{}},"execution_policies":["local"],"handler":{"name":"installed.github.pull_request.check_gate","version":1},"id":{"name":"pull_request.check_gate","namespace":"github","version":1},"inputs":{"fields":{"head":{"default":null,"required":true,"value_type":"string"},"number":{"default":null,"required":true,"value_type":"integer"},"repository":{"default":null,"required":true,"value_type":"string"},"required_checks":{"default":null,"required":true,"value_type":"array"}}},"outcomes":["blocked","failed","passed","pending","stale","timeout","unavailable"],"outputs":{"fields":{"evidence":{"default":null,"required":true,"value_type":"object"}}},"purpose":"Read exact-head GitHub Actions and CircleCI-reported GitHub checks; do not trigger jobs","required_capabilities":[],"subject":null,"target":null}"#,
    // v2.1.5
    r#"{"config":{"fields":{}},"execution_policies":["local"],"handler":{"name":"installed.github.pull_request.review","version":1},"id":{"name":"pull_request.review","namespace":"github","version":1},"inputs":{"fields":{"base":{"default":null,"required":true,"value_type":"string"},"body":{"default":null,"required":true,"value_type":"string"},"details":{"default":null,"required":false,"value_type":"string"},"event":{"default":null,"required":true,"value_type":"string"},"head":{"default":null,"required":true,"value_type":"string"},"number":{"default":null,"required":true,"value_type":"integer"},"repository":{"default":null,"required":true,"value_type":"string"}}},"outcomes":["declined","published","stale"],"outputs":{"fields":{"review_id":{"default":null,"required":false,"value_type":"integer"},"url":{"default":null,"required":false,"value_type":"string"}}},"purpose":"Publish one GitHub pull request review pinned to the exact head commit","required_capabilities":[],"subject":null,"target":null}"#,
    // v2.1.5
    r#"{"config":{"fields":{"timeout_ms":{"default":null,"required":false,"value_type":"integer"}}},"execution_policies":["local"],"handler":{"name":"host.approval","version":1},"id":{"name":"approval","namespace":"inbox","version":1},"inputs":{"fields":{"details":{"default":"","required":false,"value_type":"string"},"text":{"default":null,"required":true,"value_type":"string"}}},"outcomes":["complete","declined","expired"],"outputs":{"fields":{"approved":{"default":null,"required":true,"value_type":"boolean"}}},"purpose":"Request an exact local approval in the workflow inbox","required_capabilities":[],"subject":null,"target":null}"#,
    // v2.1.5
    r#"{"config":{"fields":{}},"execution_policies":["native"],"handler":{"name":"native.agent.worker","version":1},"id":{"name":"agent.worker","namespace":"native","version":1},"inputs":{"fields":{"idle_ms":{"default":null,"required":true,"value_type":"integer"},"name":{"default":null,"required":false,"value_type":"string"},"overall_ms":{"default":null,"required":true,"value_type":"integer"},"prompt":{"default":null,"required":true,"value_type":"string"},"run_config":{"default":null,"required":true,"value_type":"string"},"workspace":{"default":null,"required":true,"value_type":"workspace_reference"}}},"outcomes":["agent_error","blocked","exit_without_report","failed","idle_without_report","lost","needs_input","overall_timeout","ready"],"outputs":{"fields":{"receipt":{"default":null,"required":true,"value_type":"object"}}},"purpose":"Run a visible worker and wait for its typed report","required_capabilities":[],"subject":null,"target":null}"#,
    // v2.1.6
    r#"{"config":{"fields":{}},"execution_policies":["native"],"handler":{"name":"native.agent.worker","version":1},"id":{"name":"agent.worker","namespace":"native","version":1},"inputs":{"fields":{"idle_ms":{"default":null,"required":true,"value_type":"integer"},"name":{"default":null,"required":false,"value_type":"string"},"overall_ms":{"default":null,"required":true,"value_type":"integer"},"prompt":{"default":null,"required":true,"value_type":"string"},"run_config":{"default":null,"required":true,"value_type":"string"},"stop_on_report":{"default":null,"required":false,"value_type":"boolean"},"workspace":{"default":null,"required":true,"value_type":"workspace_reference"}}},"outcomes":["agent_error","blocked","exit_without_report","failed","idle_without_report","lost","needs_input","overall_timeout","ready"],"outputs":{"fields":{"receipt":{"default":null,"required":true,"value_type":"object"}}},"purpose":"Run a visible worker and wait for its typed report","required_capabilities":[],"subject":null,"target":null}"#,
    // Exact worker v2 body before runtime selection.
    r#"{"config":{"fields":{}},"execution_policies":["native"],"handler":{"name":"native.agent.worker","version":1},"id":{"name":"agent.worker","namespace":"native","version":2},"inputs":{"fields":{"idle_ms":{"default":null,"required":true,"value_type":"integer"},"name":{"default":null,"required":false,"value_type":"string"},"overall_ms":{"default":null,"required":true,"value_type":"integer"},"prompt":{"default":null,"required":true,"value_type":"string"},"run_config":{"default":null,"required":true,"value_type":"string"},"stop_on_report":{"default":null,"required":false,"value_type":"boolean"},"workspace":{"default":null,"required":true,"value_type":"workspace_reference"}}},"outcomes":["agent_error","blocked","exit_without_report","failed","idle_without_report","lost","needs_input","overall_timeout","ready"],"outputs":{"fields":{"receipt":{"default":null,"required":true,"value_type":"object"}}},"purpose":"Run a visible worker and wait for its typed report","required_capabilities":[],"subject":null,"target":null}"#,
];

pub(crate) fn register_builtin(
    catalog: &mut WorkflowCatalog,
    latest: ActivityDescriptor,
) -> Result<(), String> {
    catalog.register(latest.clone())?;
    for body in RELEASED_BODIES {
        let mut released: ActivityDescriptor =
            serde_json::from_str(body).map_err(|e| e.to_string())?;
        if released.id.namespace != latest.id.namespace || released.id.name != latest.id.name {
            continue;
        }
        if let Some(runtime) = latest.config.fields.get("runtime") {
            released
                .config
                .fields
                .insert("runtime".into(), runtime.clone());
        }
        if catalog.get(&released.id).is_none() {
            catalog.register(released)?;
        } else {
            catalog.register_released(released)?;
        }
    }
    Ok(())
}

pub(crate) fn pinned_builtin(
    latest: ActivityDescriptor,
    pinned: &ActivityDescriptor,
) -> Result<ActivityDescriptor, String> {
    let mut catalog = WorkflowCatalog::new();
    register_builtin(&mut catalog, latest)?;
    catalog.resolve_descriptor(pinned).cloned()
}

pub(crate) fn native_operation_catalog() -> Result<WorkflowCatalog, String> {
    let mut catalog = WorkflowCatalog::new();
    for (name, purpose) in OPERATIONS {
        let descriptor = ActivityDescriptor {
            id: DescriptorId {
                namespace: "native".into(),
                name: (*name).into(),
                version: if *name == "agent.worker" { 3 } else { 1 },
            },
            purpose: (*purpose).into(),
            handler: HandlerRef {
                name: format!("native.{name}"),
                version: 1,
            },
            target: None,
            config: if *name == "review.bounded" {
                object("policy", ValueType::Object)
            } else {
                ObjectSchema::default()
            },
            inputs: if *name == "agent.worker" {
                ObjectSchema {
                    fields: [
                        ("run_config", ValueType::String, false),
                        ("runtime", ValueType::Object, false),
                        ("workspace", ValueType::WorkspaceReference, true),
                        ("prompt", ValueType::String, true),
                        ("name", ValueType::String, false),
                        ("idle_ms", ValueType::Integer, true),
                        ("overall_ms", ValueType::Integer, true),
                        ("stop_on_report", ValueType::Boolean, false),
                    ]
                    .into_iter()
                    .map(|(name, value_type, required)| {
                        (
                            name.into(),
                            FieldSchema {
                                value_type,
                                required,
                                default: None,
                            },
                        )
                    })
                    .collect(),
                }
            } else if *name == "agent.worker.stop" {
                object("attempt", ValueType::String)
            } else {
                object("request", ValueType::Object)
            },
            subject: (!matches!(*name, "agent.worker" | "agent.worker.stop")).then(|| {
                SubjectSchema {
                    required: true,
                    fields: object("workspace", ValueType::WorkspaceReference),
                }
            }),
            outputs: object("receipt", ValueType::Object),
            outcomes: if *name == "agent.worker" {
                [
                    "ready",
                    "blocked",
                    "failed",
                    "exit_without_report",
                    "idle_without_report",
                    "overall_timeout",
                    "needs_input",
                    "agent_error",
                    "lost",
                ]
                .map(str::to_owned)
                .into()
            } else if *name == "agent.worker.stop" {
                BTreeSet::from(["stopped".into()])
            } else if *name == "worker.workspace" {
                BTreeSet::from(["ok".into(), "uncertain".into()])
            } else if *name == "worker.integrate" {
                BTreeSet::from(["merged".into(), "conflict".into(), "uncertain".into()])
            } else if *name == "issue.publication" {
                BTreeSet::from(["published".into(), "refused".into(), "uncertain".into()])
            } else if name.starts_with("operator.") {
                BTreeSet::from(["resumed".into(), "declined".into()])
            } else if *name == "review.bounded" {
                BTreeSet::from(["ok".into(), "exhausted".into()])
            } else if *name == "story.batch.verdict" {
                BTreeSet::from(["completed".into(), "continue".into(), "fix".into()])
            } else if *name == "story.cohort.observe" {
                BTreeSet::from(["completed".into(), "blocked".into()])
            } else {
                BTreeSet::from(["ok".into()])
            },
            required_capabilities: BTreeSet::new(),
            execution_policies: BTreeSet::from(["native".into()]),
        };
        register_builtin(&mut catalog, descriptor)?;
    }
    let mut created = catalog
        .get(&DescriptorId {
            namespace: "native".into(),
            name: "story.cohort.created".into(),
            version: 1,
        })
        .expect("v1 is registered above")
        .clone();
    created.id.version = 2;
    created.handler.version = 2;
    created.purpose = "Return the created story cohort in order, with compact member items".into();
    catalog.register(created)?;
    Ok(catalog)
}
