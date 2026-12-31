//! Plan and story delivery, built only from neutral catalog nodes: a bounded
//! correction loop (implement, verify, review) and one delivery commit.
//!
//! Every step is an ordinary saved script operation or subflow, so the
//! Designer edits the published definition like any other neutral workflow.
use super::{delivery_merge, delivery_publish};
use crate::workflows::WorkflowStore;
use crate::workflows::catalog::{
    ActivityDescriptor, DescriptorId, HandlerRef, ReusableTarget, WorkflowCatalog, content_digest,
};
use crate::workflows::command::Invocation;
use crate::workflows::neutral_admission::{HostContext, HostRegistry, NeutralAdmissionService};
use crate::workflows::neutral_api::model::{EditorMetadata, NeutralDraft};
use crate::workflows::neutral_publication::{
    NeutralDefinition, NeutralPublication, PublicationPin, PublicationRef,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Draft name; the installer finds an existing installation by it.
pub(crate) const NAME: &str = "Plan and story delivery";
/// Every run of this workflow carries `<prefix><story id>:<caller key>` as its
/// request identity, so a story lists and resumes its own runs.
pub(crate) const RUN_PREFIX: &str = "story-delivery:";
const NAMESPACE: &str = "delivery";
const ATTEMPT: &str = "delivery-attempt";
/// Attempts before the loop is exhausted; the Designer can change it.
const MAX_ATTEMPTS: u32 = 3;
/// Scope identity shared by the delivery graph and review evidence projection.
pub(super) const CORRECTION_SCOPE: &str = "correction";
/// The review findings of an attempt whose tests failed.
pub(super) const REVIEW_SKIPPED: &str = "Review skipped: verification failed";

/// Default admission budget for the built-in delivery preset.
pub(super) fn limits() -> super::neutral::NeutralLimits {
    super::neutral::NeutralLimits {
        max_activations: 200,
        max_concurrency: 1,
        max_duration_ms: 86_400_000,
        effect_quotas: Default::default(),
    }
}

const EGO_WORKSPACE: &[&str] = &["ego", "run", "--sandbox", "workspace", "-"];
const EGO_READ_ONLY: &[&str] = &["ego", "run", "--sandbox", "ro", "-"];
// Historical operation-schema default; a fresh installation needs an explicit command.
const GIT_CHECK: &[&str] = &["git", "diff", "--check", "HEAD"];

/// The external commands each step runs in the workspace. The prompt goes to
/// stdin of the implementer and the reviewer.
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct Commands {
    pub implement: Vec<String>,
    pub verify: Vec<String>,
    pub review: Vec<String>,
}

impl Default for Commands {
    fn default() -> Self {
        let owned = |argv: &[&str]| argv.iter().map(|s| (*s).to_owned()).collect();
        Self {
            implement: owned(EGO_WORKSPACE),
            verify: Vec::new(),
            review: owned(EGO_READ_ONLY),
        }
    }
}

// One source for every build: the packaged files, embedded at compile time. The candidate
// verifier and publisher are what a fresh run requires (`require_candidate_scripts`).
const IMPLEMENT_PY: &str =
    include_str!("../../../resources/workflow-scripts/plan-delivery/implement.py");
const VERIFY_PY: &str = include_str!("../../../resources/workflow-scripts/plan-delivery/verify.py");
pub(super) const REVIEW_PY: &str =
    include_str!("../../../resources/workflow-scripts/plan-delivery/review.py");
const DELIVER_PY: &str =
    include_str!("../../../resources/workflow-scripts/plan-delivery/deliver.py");

/// Saved reusable-operation versions are sequential, so a fresh project can
/// only start at version 1.
const VERSION: u32 = 1;

pub(super) fn id(name: &str) -> DescriptorId {
    DescriptorId {
        namespace: NAMESPACE.into(),
        name: name.into(),
        version: VERSION,
    }
}

pub(super) fn field(kind: &str) -> Value {
    json!({"value_type": kind, "required": true, "default": null})
}

pub(super) fn workspace() -> Value {
    json!({"required": true, "fields": {"fields": {"workspace": field("workspace_reference")}}})
}

pub(super) struct Step {
    pub name: &'static str,
    pub purpose: &'static str,
    pub script: &'static str,
    pub inputs: Value,
    pub outputs: Value,
    pub command: Option<&'static [&'static str]>,
    /// Present for a step that writes the workspace: the manual recovery note.
    pub mutation: Option<&'static str>,
    pub outcomes: &'static [&'static str],
    pub timeout_secs: u32,
}

pub(super) fn script(project: &str, step: &Step) -> Result<ActivityDescriptor, String> {
    let mut config = serde_json::Map::new();
    if let Some(command) = step.command {
        config.insert(
            "command".into(),
            json!({"value_type": "array", "required": true, "default": command}),
        );
    }
    if step.name == "verify" {
        config.insert(
            "verification_policy".into(),
            json!({
                "value_type": "string", "required": false, "default": null,
            }),
        );
    }
    let contract: ActivityDescriptor = serde_json::from_value(json!({
        "id": id(step.name), "purpose": step.purpose,
        "handler": {"name": "host.script", "version": 1}, "target": null,
        "config": {"fields": config}, "inputs": {"fields": step.inputs},
        "subject": workspace(), "outputs": {"fields": step.outputs},
        "outcomes": step.outcomes, "required_capabilities": [], "execution_policies": ["local"],
    }))
    .map_err(|e| e.to_string())?;
    let policy = serde_json::from_value(json!({
        "version": 1, "timeout_secs": step.timeout_secs, "input_bytes": 262_144,
        "stdout_bytes": 65_536, "stderr_bytes": 65_536, "artifact_limit": 0,
        // The run holds this lease from its first edit until it ends: the
        // deliveries of one project run one after another, each in its own
        // checkout, so a dependent story can start from a finished result.
        "resources": if step.mutation.is_some() {
            json!([format!("plan-delivery:workspace:{project}")])
        } else {
            json!([])
        },
        "hold_resources_for_run": step.mutation.is_some(),
        "environment_refs": {}, "secret_refs": {}, "mutation": step.mutation.is_some(),
        "retry": "never",
        "reconciliation": match step.mutation {
            Some(procedure) => json!({"type": "manual", "procedure": procedure}),
            None => json!({"type": "read_only"}),
        },
        "output": {"type": "structured"},
    }))
    .map_err(|e| e.to_string())?;
    super::neutral_script::script_descriptor(
        contract,
        Invocation::Shell {
            program: if cfg!(windows) { "python" } else { "python3" }.into(),
            script: step.script.into(),
            version: 1,
        },
        &policy,
    )
}

/// The four saved script operations of the workflow.
pub(super) fn operations(project: &str) -> Result<Vec<ActivityDescriptor>, String> {
    [
        Step {
            name: "implement",
            purpose: "Implement the story in the workspace with an agent command",
            script: IMPLEMENT_PY,
            inputs: json!({
                "story": field("object"), "findings": field("object"), "changed": field("array"),
            }),
            outputs: json!({"summary": field("string"), "changed": field("array")}),
            command: Some(EGO_WORKSPACE),
            mutation: Some("Inspect the workspace diff; the implementer may have changed files"),
            outcomes: &["ok"],
            timeout_secs: 3600,
        },
        Step {
            name: "verify",
            purpose: "Run the project verification command; a nonzero exit fails the gate",
            script: VERIFY_PY,
            inputs: json!({"story": field("object"), "changed": field("array")}),
            outputs: json!({"passed": field("boolean"), "report": field("string"),
                "candidate": field("object")}),
            command: Some(GIT_CHECK),
            mutation: Some("Stop the old hook processes and reconcile their external effects; never repeat an unobserved hook result"),
            outcomes: &["ok"],
            timeout_secs: 1800,
        },
        Step {
            name: "review",
            purpose: "Review the uncommitted change against the story with an agent command",
            script: REVIEW_PY,
            inputs: json!({
                "story": field("object"), "verification": field("object"), "changed": field("array"),
            }),
            outputs: json!({
                "approved": field("boolean"), "findings": field("string"), "reviewed": field("object"),
            }),
            command: Some(EGO_READ_ONLY),
            mutation: None,
            outcomes: &["ok"],
            timeout_secs: 1800,
        },
        Step {
            name: "deliver",
            purpose: "Commit the reviewed paths the attempts changed, once; refuse any other state",
            script: DELIVER_PY,
            inputs: json!({
                "story": field("object"), "changed": field("array"), "reviewed": field("object"),
                "candidate": field("object"),
            }),
            outputs: json!({"commit": field("string"), "diagnostic": field("string")}),
            command: None,
            mutation: Some("Compare the tip of the branch candidate.ref with candidate.commit, not the HEAD of the project folder. If they are equal, the commit is published: under the source snapshot checks, repair only the index of the delivery checkout"),
            outcomes: &["ok", "refused"],
            timeout_secs: 120,
        },
    ]
    .iter()
    .map(|step| script(project, step))
    .collect()
}

pub(super) fn activity(name: &str, command: Option<&[String]>) -> Value {
    json!({
        "descriptor": id(name),
        "config": command.map_or(json!({}), |c| json!({"command": c})),
        "execution_policy": "local",
    })
}

pub(super) fn output(activity: usize, field: &str) -> Value {
    json!({"source": "activity_output", "activity": activity, "field": field})
}

pub(super) fn input(field: &str) -> Value {
    json!({"source": "workflow_input", "field": field})
}

/// One attempt: implement, verify, then review the uncommitted change.
pub(crate) fn attempt(commands: &Commands) -> Result<NeutralDefinition, String> {
    let mut verify = activity("verify", Some(&commands.verify));
    if !commands.verify.is_empty() {
        verify["config"]["verification_policy"] = json!("command");
    }
    serde_json::from_value(json!({
        // `reviewed` is loop-carried state only; the attempt does not read it.
        "inputs": {"fields": {
            "story": field("object"), "findings": field("object"), "changed": field("array"),
            "reviewed": field("object"), "candidate": field("object"),
        }},
        "subject": workspace(),
        "outputs": {"fields": {
            "passed": field("boolean"), "approved": field("boolean"), "findings": field("object"),
            "changed": field("array"), "reviewed": field("object"),
            "candidate": field("object"),
        }},
        "outcomes": ["attempted"],
        "instances": [
            activity("implement", Some(&commands.implement)),
            verify,
            activity("review", Some(&commands.review)),
        ],
        "input_bindings": {
            "0": {
                "story": input("story"), "findings": input("findings"), "changed": input("changed"),
            },
            "1": {"story": input("story"), "changed": output(0, "changed")},
            "2": {"story": input("story"), "changed": output(0, "changed"),
                "verification": {"source": "object", "fields": {
                "passed": output(1, "passed"), "report": output(1, "report"),
                "candidate": output(1, "candidate"),
            }}},
        },
        "output_bindings": {
            "passed": output(1, "passed"),
            "approved": output(2, "approved"),
            "changed": output(0, "changed"),
            "reviewed": output(2, "reviewed"),
            "candidate": output(1, "candidate"),
            "findings": {"source": "object", "fields": {
                "verification": output(1, "report"), "review": output(2, "findings"),
            }},
        },
        "end_output_bindings": {"verification_failed": {
            "passed": output(1, "passed"),
            "approved": {"source":"constant", "value":false},
            "changed": output(0, "changed"),
            "reviewed": {"source":"constant", "value":{}},
            "candidate": output(1, "candidate"),
            "findings": {"source":"object", "fields": {
                "verification": output(1, "report"),
                "review": {"source":"constant", "value":REVIEW_SKIPPED},
            }},
        }},
        "conditions": {"verified": {
            "operator":"compare", "comparison":"equal", "left":output(1,"passed"),
            "right":{"source":"constant", "value":true},
        }}, "collections": {}, "loops": {}, "forks": {}, "subflows": [],
        "control": {
            "nodes": {
                "start": {"type": "start"},
                "implement": {"type": "activity", "activity": 0},
                "verify": {"type": "activity", "activity": 1},
                "verified": {"type":"condition", "condition":"verified"},
                "verification_failed": {"type":"end", "outcome":"attempted"},
                "review": {"type": "activity", "activity": 2},
                "end": {"type": "end", "outcome": "attempted"},
            },
            "edges": {
                "start": {"next": "implement"},
                "implement": {"ok": "verify"},
                "verify": {"ok": "verified"},
                "verified": {"true":"review", "false":"verification_failed", "unknown":"verification_failed"},
                "review": {"ok": "end"},
            },
        },
    }))
    .map_err(|e| e.to_string())
}

/// Repeat the attempt until verification passed and the review approved; only
/// then deliver. Any other loop result ends blocked without a commit.
pub(crate) fn root() -> Result<NeutralDefinition, String> {
    // The loop repeats while the verdict is one of these rejected pairs. A
    // missing value is Unknown, which routes to blocked, never to deliver.
    let rejected: Vec<Value> = [(false, false), (false, true), (true, false)]
        .into_iter()
        .map(|(passed, approved)| json!({"passed": passed, "approved": approved}))
        .collect();
    serde_json::from_value(json!({
        "inputs": {"fields": {"story": field("object")}},
        "subject": workspace(),
        "outputs": {"fields": {}},
        "outcomes": ["delivered", "blocked"],
        "instances": [activity(ATTEMPT, None), activity("deliver", None)],
        "input_bindings": {
            "0": {"story": input("story")},
            "1": {
                "story": input("story"),
                "changed": {"source": "scope_output", "scope": CORRECTION_SCOPE, "field": "changed"},
                "reviewed": {"source": "scope_output", "scope": CORRECTION_SCOPE, "field": "reviewed"},
                "candidate": {"source": "scope_output", "scope": CORRECTION_SCOPE, "field": "candidate"},
            },
        },
        "output_bindings": {},
        "loops": {(CORRECTION_SCOPE): {
            "body": 0,
            "max_iterations": MAX_ATTEMPTS,
            "carried": {"fields": {
                "findings": field("object"), "changed": field("array"), "reviewed": field("object"),
                "candidate": field("object"),
            }},
            "initial": {
                "findings": {"source": "constant", "value": {}},
                "changed": {"source": "constant", "value": []},
                "reviewed": {"source": "constant", "value": {}},
                "candidate": {"source": "constant", "value": {}},
            },
            "result": {
                "findings": output(0, "findings"), "changed": output(0, "changed"),
                "reviewed": output(0, "reviewed"),
                "candidate": output(0, "candidate"),
            },
        }},
        "conditions": {"needs_correction": {
            "operator": "contains",
            "collection": {"source": "constant", "value": rejected},
            "value": {"source": "object", "fields": {
                "passed": output(0, "passed"), "approved": output(0, "approved"),
            }},
        }},
        "collections": {}, "forks": {}, "subflows": [],
        "control": {
            "nodes": {
                "start": {"type": "start"},
                "correction": {"type": "loop", "scope": CORRECTION_SCOPE, "condition": "needs_correction"},
                "deliver": {"type": "activity", "activity": 1},
                "delivered": {"type": "end", "outcome": "delivered"},
                "blocked": {"type": "end", "outcome": "blocked"},
            },
            "edges": {
                "start": {"next": "correction"},
                "correction": {
                    "complete": "deliver", "exhausted": "blocked",
                    "unknown": "blocked", "failed": "blocked",
                },
                "deliver": {"ok": "delivered", "refused": "blocked"},
            },
        },
    }))
    .map_err(|e| e.to_string())
}

pub(super) fn subflow(child: &NeutralPublication) -> Result<ActivityDescriptor, String> {
    let definition = &child.definition;
    Ok(ActivityDescriptor {
        id: id(ATTEMPT),
        purpose: "One delivery attempt: implement, verify and review".into(),
        handler: HandlerRef {
            name: "host.subflow".into(),
            version: 1,
        },
        target: Some(ReusableTarget::Subflow {
            publication: PublicationPin {
                reference: PublicationRef {
                    project: child.project.clone(),
                    id: child.id.clone(),
                    revision: child.revision,
                },
                sha256: content_digest(child)?,
            },
        }),
        config: Default::default(),
        inputs: definition.inputs.clone(),
        subject: definition.subject.clone(),
        outputs: definition.outputs.clone(),
        outcomes: definition.outcomes.clone(),
        required_capabilities: Default::default(),
        execution_policies: ["local".to_owned()].into(),
    })
}

pub(super) fn is_step(descriptor: &DescriptorId, name: &str) -> bool {
    descriptor.namespace == NAMESPACE && descriptor.name == name
}

pub(super) fn save_next_operation(
    store: &WorkflowStore,
    project: &str,
    mut operation: ActivityDescriptor,
    catalog: &mut WorkflowCatalog,
    registry: &HostRegistry<'_>,
) -> Result<DescriptorId, String> {
    let version = catalog
        .descriptors()
        .filter(|saved| {
            saved.id.namespace == operation.id.namespace && saved.id.name == operation.id.name
        })
        .map(|saved| saved.id.version)
        .max()
        .unwrap_or(0);
    operation.id.version = version
        .checked_add(1)
        .ok_or("delivery operation version exhausted")?;
    store.save_reusable_operation(project, version, operation.clone(), catalog, registry)?;
    let id = operation.id.clone();
    catalog.register(operation)?;
    Ok(id)
}

/// Replace only the policy values the shipped read-only verifier used.
fn prepare_hook_policy(policy: &mut Value, required: &Value) -> Result<(), String> {
    let previous = json!({"mutation": false, "reconciliation": {"type": "read_only"},
        "resources": [], "hold_resources_for_run": false});
    for key in [
        "mutation",
        "reconciliation",
        "resources",
        "hold_resources_for_run",
    ] {
        let saved = policy.get(key);
        if saved != required.get(key)
            && saved != previous.get(key)
            && !(key == "hold_resources_for_run" && saved.is_none())
        {
            return Err(format!(
                "conflict: delivery has user-edited verify policy {key}; review it in Designer before installing current scripts"
            ));
        }
        policy[key] = required[key].clone();
    }
    Ok(())
}

/// What the Owner configures for the deliveries of one project.
#[derive(Clone, Copy)]
pub(super) struct Settings<'a> {
    pub commands: &'a Commands,
    /// The local branch that a delivery merges into: `None` keeps the installed
    /// setting, an empty name removes it.
    pub target: Option<&'a str>,
    /// Add the step that opens a pull request; an installed step stays.
    pub publish: bool,
}

/// The Owner replaces only script text in the two installed graphs.
fn configure_installed(
    store: &WorkflowStore,
    draft: &NeutralDraft,
    catalog: &mut WorkflowCatalog,
    registry: &HostRegistry<'_>,
    context: &dyn HostContext,
    settings: Settings<'_>,
    replace_scripts: bool,
) -> Result<(NeutralDraft, Vec<String>), String> {
    let command = settings.commands.verify.as_slice();
    let handlers = registry.available_handlers();
    let mut root = store.get_neutral_publication(
        &draft.project,
        &draft.id,
        draft.latest_published_revision,
        catalog,
        &handlers,
    )?;
    let merge = delivery_merge::Installed::find(
        store,
        &root,
        delivery_merge::INTEGRATION,
        catalog,
        &handlers,
    )?;
    let publication = delivery_merge::Installed::find(
        store,
        &root,
        delivery_publish::PUBLICATION,
        catalog,
        &handlers,
    )?;
    let current_target = merge.as_ref().and_then(|merge| merge.target());
    let next_target = settings
        .target
        .map_or(current_target, |target| {
            Some(target).filter(|target| !target.is_empty())
        })
        .map(str::to_owned);
    let same_target = next_target.as_deref() == current_target;
    // A delivery ends in a local branch or in a pull request, not in both.
    let next_publish = next_target.is_none() && (settings.publish || publication.is_some());
    let mut selected = None;
    for (index, instance) in root.definition.instances.iter().enumerate() {
        if delivery_merge::is_integration(instance) {
            continue;
        }
        let Some(operation) = catalog.get(&instance.descriptor) else {
            continue;
        };
        let Some(ReusableTarget::Subflow { publication }) = &operation.target else {
            continue;
        };
        let child = store.get_neutral_publication(
            &draft.project,
            &publication.reference.id,
            publication.reference.revision,
            catalog,
            &handlers,
        )?;
        if is_step(&instance.descriptor, ATTEMPT)
            || child.definition.instances.iter().any(|instance| {
                ["implement", "verify", "review"]
                    .iter()
                    .any(|name| is_step(&instance.descriptor, name))
            })
        {
            selected = Some((index, operation.clone(), child));
            break;
        }
    }
    let Some((attempt_index, mut attempt, mut child)) = selected else {
        return Err("conflict: delivery attempt subflow is missing from the root graph".into());
    };
    let before_root = root.definition.clone();
    let before = child.definition.clone();
    let shipped = operations(&draft.project)?;
    let mut pending = BTreeMap::new();
    let mut scripts = Vec::new();
    for (name, embedded) in [
        ("implement", IMPLEMENT_PY),
        ("verify", VERIFY_PY),
        ("review", REVIEW_PY),
        ("deliver", DELIVER_PY),
    ] {
        let saved: Vec<_> = root
            .definition
            .instances
            .iter()
            .chain(&child.definition.instances)
            .filter(|instance| is_step(&instance.descriptor, name))
            .collect();
        if saved.is_empty() {
            return Err(format!(
                "conflict: delivery step {name} is missing from the root and attempt graphs; restore it in Designer before installing current scripts"
            ));
        }
        for instance in saved {
            let mut next = catalog
                .get(&instance.descriptor)
                .ok_or("missing delivery descriptor")?
                .clone();
            if replace_scripts
                && name == "verify"
                && !next.config.fields.contains_key("verification_policy")
            {
                return Err("conflict: delivery installation is older than 2.1.5; a script update cannot repair its graph".into());
            }
            let Some(ReusableTarget::Script {
                invocation: Invocation::Shell { script, .. },
            }) = &mut next.target
            else {
                return Err(format!(
                    "conflict: delivery step {name} is no longer a shell script; restore it in Designer before installing current scripts"
                ));
            };
            if script.as_str() != embedded {
                *script = embedded.into();
                if replace_scripts && name == "verify" {
                    let current = shipped
                        .iter()
                        .find(|step| step.id.name == "verify")
                        .unwrap();
                    next.inputs
                        .fields
                        .entry("story".into())
                        .or_insert_with(|| current.inputs.fields["story"].clone());
                    let policy = next
                        .config
                        .fields
                        .get_mut("script")
                        .and_then(|field| field.default.as_mut())
                        .ok_or(
                            "conflict: delivery has user-edited verify policy without a default",
                        )?;
                    let required = current.config.fields["script"].default.as_ref().unwrap();
                    prepare_hook_policy(policy, required)?;
                }
                pending.insert(next.id.clone(), next);
                scripts.push(name.to_owned());
            }
        }
    }
    let merge_current = match &merge {
        Some(merge) => merge.is_current(
            catalog,
            &delivery_merge::Steps::find(
                root.definition
                    .instances
                    .iter()
                    .chain(&child.definition.instances),
            )?,
        )?,
        None => true,
    };
    if !merge_current {
        scripts.push("merge".into());
    }
    let publish_current = match &publication {
        Some(publication) => next_publish && delivery_publish::is_current(publication)?,
        None => !next_publish,
    };
    if !publish_current && next_publish && publication.is_some() {
        scripts.push("publish".into());
    }
    if !replace_scripts && let Some(name) = scripts.first() {
        return Err(format!(
            "{}: {name}",
            crate::workflows::neutral_api::refusal::DELIVERY_LEGACY_PUBLICATION
        ));
    }
    for verify in root
        .definition
        .instances
        .iter_mut()
        .chain(&mut child.definition.instances)
        .filter(|instance| is_step(&instance.descriptor, "verify"))
    {
        // Run admission repairs placeholders; only the Owner update path replaces a pinned policy.
        if (replace_scripts || !verify.config.contains_key("verification_policy"))
            && !command.is_empty()
            && catalog.get(&verify.descriptor).is_some_and(|descriptor| {
                descriptor.config.fields.contains_key("verification_policy")
            })
        {
            if !verify.config.contains_key("verification_policy")
                && verify.config.get("command").is_some_and(|value| {
                    value != &json!([]) && value != &json!(GIT_CHECK) && value != &json!(command)
                })
            {
                return Err(format!(
                    "conflict: Delivery draft '{}' ({}) has an existing verification command without a policy; configure its policy in Designer before retrying",
                    draft.name, draft.id
                ));
            }
            verify.config.insert("command".into(), json!(command));
            verify
                .config
                .insert("verification_policy".into(), json!("command"));
        }
    }
    if replace_scripts {
        let required = shipped
            .iter()
            .find(|step| step.id.name == "verify")
            .unwrap()
            .config
            .fields["script"]
            .default
            .as_ref()
            .unwrap();
        for definition in [&mut root.definition, &mut child.definition] {
            for (index, instance) in definition
                .instances
                .iter_mut()
                .enumerate()
                .filter(|(_, instance)| is_step(&instance.descriptor, "verify"))
            {
                definition
                    .input_bindings
                    .entry(index)
                    .or_default()
                    .entry("story".into())
                    .or_insert(serde_json::from_value(input("story")).map_err(|e| e.to_string())?);
                if let Some(policy) = instance.config.get_mut("script") {
                    prepare_hook_policy(policy, required)?;
                }
            }
        }
    }
    if pending.is_empty()
        && child.definition == before
        && root.definition == before_root
        && same_target
        && merge_current
        && publish_current
    {
        return Ok((draft.clone(), scripts));
    }
    let published_draft_revision: i64 = store.connect()?.query_row(
        "SELECT draft_revision FROM neutral_workflow_presentation WHERE project=?1 AND id=?2 AND revision=?3",
        rusqlite::params![draft.project, draft.id, draft.latest_published_revision],
        |row| row.get(0),
    ).map_err(|error| format!("read delivery draft publication: {error}"))?;
    if published_draft_revision != draft.revision {
        return Err(format!(
            "conflict: Delivery draft '{}' ({}) has unpublished edits; publish or resolve them in Designer before retrying",
            draft.name, draft.id
        ));
    }
    scripts.dedup();
    let mut replacements = BTreeMap::new();
    for (old, next) in pending {
        replacements.insert(
            old,
            save_next_operation(store, &draft.project, next, catalog, registry)?,
        );
    }
    for instance in root
        .definition
        .instances
        .iter_mut()
        .chain(&mut child.definition.instances)
    {
        if let Some(next) = replacements.get(&instance.descriptor) {
            instance.descriptor = next.clone();
        }
    }
    let steps = delivery_merge::Steps::find(
        root.definition
            .instances
            .iter()
            .chain(&child.definition.instances),
    )?;
    if child.definition != before {
        let latest = store.connect()?.query_row(
            "SELECT MAX(revision) FROM neutral_workflow_publications WHERE project=?1 AND id=?2",
            rusqlite::params![child.project, child.id], |row| row.get(0),
        ).map_err(|error| format!("read delivery child revision: {error}"))?;
        let child = NeutralAdmissionService {
            store,
            catalog,
            registry,
        }
        .publish(
            Some(context),
            &child.project,
            &child.id,
            latest,
            child.definition,
        )?;
        attempt.target = Some(ReusableTarget::Subflow {
            publication: PublicationPin {
                reference: PublicationRef {
                    project: child.project.clone(),
                    id: child.id.clone(),
                    revision: child.revision,
                },
                sha256: content_digest(&child)?,
            },
        });
        root.definition.instances[attempt_index].descriptor =
            save_next_operation(store, &draft.project, attempt, catalog, registry)?;
    }
    let mut service = delivery_merge::Install {
        store,
        project: &draft.project,
        catalog,
        registry,
        context,
    };
    if let Some(publication) = publication.as_ref().filter(|_| !next_publish) {
        delivery_publish::remove(&mut root.definition, publication)?;
    }
    delivery_merge::apply(
        &mut service,
        &mut root.definition,
        merge,
        next_target.as_deref(),
        &steps,
    )?;
    if next_publish && !publish_current {
        delivery_publish::apply(&mut service, &mut root.definition, publication)?;
    }
    let next = store.update_neutral_draft(
        &draft.project,
        &draft.id,
        draft.revision,
        draft.name.clone(),
        root.definition,
        draft.editor.clone(),
    )?;
    NeutralAdmissionService {
        store,
        catalog,
        registry,
    }
    .publish_draft(Some(context), &next)?;
    Ok((store.get_neutral_draft(&draft.project, &draft.id)?, scripts))
}

/// Save the operations, publish the attempt subflow, then create and publish
/// the editable root draft. Reinstall replaces stale script text and can configure
/// a missing verifier; existing commands, policies and graph edits are preserved.
pub(super) fn install(
    store: &WorkflowStore,
    project: &str,
    installed: &WorkflowCatalog,
    registry: &HostRegistry<'_>,
    context: &dyn HostContext,
    settings: Settings<'_>,
    replace_scripts: bool,
) -> Result<(NeutralDraft, Vec<String>), String> {
    let existing = store
        .list_neutral_drafts(project)?
        .into_iter()
        .find(|draft| draft.name == NAME);
    if let Some(draft) = &existing
        && draft.latest_published_revision > 0
    {
        let mut catalog = store.build_project_catalog(project, installed, registry)?;
        return configure_installed(
            store,
            draft,
            &mut catalog,
            registry,
            context,
            settings,
            replace_scripts,
        );
    }
    let catalog = |store: &WorkflowStore| store.build_project_catalog(project, installed, registry);
    // Check all occupied IDs before persisting anything. Already published installations bypass this entire preflight.
    let operations = operations(project)?;
    let current = catalog(store)?;
    for operation in &operations {
        if let Some(saved) = current.get(&operation.id)
            && saved != operation
        {
            return Err(format!(
                "plan delivery operation {} version {VERSION} conflicts with the saved descriptor",
                operation.id.name
            ));
        }
    }
    for operation in operations {
        if current.get(&operation.id).is_none() {
            store.save_reusable_operation(project, 0, operation, &current, registry)?;
        }
    }
    let current = catalog(store)?;
    if current.get(&id(ATTEMPT)).is_none() {
        let child = NeutralAdmissionService {
            store,
            catalog: &current,
            registry,
        }
        .publish(
            Some(context),
            project,
            ATTEMPT,
            0,
            attempt(settings.commands)?,
        )?;
        store.save_reusable_operation(project, 0, subflow(&child)?, &current, registry)?;
    }
    let draft = match existing {
        Some(draft) => draft,
        None => store.create_neutral_draft(
            project,
            NAME.into(),
            root()?,
            EditorMetadata {
                labels: [
                    ("correction", "Correction loop: implement, verify, review"),
                    ("deliver", "Deliver one commit"),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
                presets: Default::default(),
            },
        )?,
    };
    let current = catalog(store)?;
    NeutralAdmissionService {
        store,
        catalog: &current,
        registry,
    }
    .publish_draft(Some(context), &draft)?;
    if settings.target.is_some_and(|target| !target.is_empty()) {
        return install(
            store,
            project,
            installed,
            registry,
            context,
            settings,
            replace_scripts,
        );
    }
    Ok((store.get_neutral_draft(project, &draft.id)?, Vec::new()))
}

/// Accept only the embedded candidate verifier and publisher for a fresh run.
/// This checks the script text, not the draft name or authorship.
pub(super) fn require_candidate_scripts(
    closure: &super::neutral::RetainedClosure,
) -> Result<(), String> {
    for (name, embedded) in [
        ("implement", IMPLEMENT_PY),
        ("verify", VERIFY_PY),
        ("review", REVIEW_PY),
        ("deliver", DELIVER_PY),
    ] {
        let saved: Vec<_> = closure
            .descriptors
            .iter()
            .filter(|descriptor| is_step(&descriptor.id, name))
            .collect();
        if saved.is_empty() || saved.iter().any(|descriptor| !matches!(&descriptor.target,
            Some(ReusableTarget::Script { invocation: Invocation::Shell { script, .. } }) if script == embedded))
        {
            use crate::workflows::neutral_api::refusal::DELIVERY_LEGACY_PUBLICATION;
            return Err(format!("{DELIVERY_LEGACY_PUBLICATION}: {name}"));
        }
    }
    for child in &closure.children {
        if delivery_merge::is_shipped(closure, child)? == Some(false) {
            use crate::workflows::neutral_api::refusal::DELIVERY_LEGACY_PUBLICATION;
            return Err(format!("{DELIVERY_LEGACY_PUBLICATION}: merge"));
        }
        if delivery_publish::is_shipped(child)? == Some(false) {
            use crate::workflows::neutral_api::refusal::DELIVERY_LEGACY_PUBLICATION;
            return Err(format!("{DELIVERY_LEGACY_PUBLICATION}: publish"));
        }
    }
    for publication in std::iter::once(&closure.root).chain(&closure.children) {
        for instance in &publication.definition.instances {
            if is_step(&instance.descriptor, "verify")
                && !matches!(
                    instance
                        .config
                        .get("verification_policy")
                        .and_then(Value::as_str),
                    Some("command" | "opt_out")
                )
            {
                return Err(
                    crate::workflows::neutral_api::refusal::DELIVERY_VERIFICATION_REQUIRED.into(),
                );
            }
        }
    }
    Ok(())
}

pub(super) fn require_shipped_steps(
    closure: &super::neutral::RetainedClosure,
) -> Result<(), String> {
    require_candidate_scripts(closure)?;
    let scripts = operations(&closure.root.project)?;
    let mut seen = std::collections::BTreeSet::new();
    for publication in std::iter::once(&closure.root).chain(&closure.children) {
        // Compared as a whole above. The merge repeats the steps of the other graphs.
        if delivery_merge::is_shipped(closure, publication)? == Some(true)
            || delivery_publish::is_shipped(publication)? == Some(true)
        {
            continue;
        }
        for instance in &publication.definition.instances {
            let shipped = closure
                .descriptors
                .iter()
                .find(|d| d.id == instance.descriptor)
                .is_some_and(|d| {
                    if matches!(&d.target, Some(ReusableTarget::Subflow { .. })) {
                        return true;
                    }
                    scripts.iter().any(|script| {
                        script.id.namespace == d.id.namespace
                            && script.id.name == d.id.name
                            && script.target == d.target
                    }) && seen.insert((d.id.namespace.clone(), d.id.name.clone()))
                });
            if !shipped {
                return Err(crate::workflows::neutral_api::refusal::DELIVERY_STEPS_INVALID.into());
            }
        }
    }
    Ok(())
}

pub(super) fn delivery_commands(closure: &super::neutral::RetainedClosure) -> Value {
    let mut commands = serde_json::Map::new();
    for publication in std::iter::once(&closure.root).chain(&closure.children) {
        for instance in &publication.definition.instances {
            if ["implement", "verify", "review"].contains(&instance.descriptor.name.as_str()) {
                if instance.descriptor.name == "verify"
                    && instance
                        .config
                        .get("verification_policy")
                        .and_then(Value::as_str)
                        == Some("opt_out")
                {
                    commands.insert("verify".into(), Value::Null);
                    continue;
                }
                commands.insert(
                    instance.descriptor.name.clone(),
                    instance
                        .config
                        .get("command")
                        .or_else(|| {
                            closure
                                .descriptors
                                .iter()
                                .find(|d| d.id == instance.descriptor)?
                                .config
                                .fields
                                .get("command")?
                                .default
                                .as_ref()
                        })
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            }
        }
    }
    Value::Object(commands)
}

/// A supplied command must agree with the publication, including retained-key retries.
pub(super) fn require_verify_command(
    closure: &super::neutral::RetainedClosure,
    command: &[String],
) -> Result<(), String> {
    let mut found = false;
    for publication in std::iter::once(&closure.root).chain(&closure.children) {
        for instance in &publication.definition.instances {
            if is_step(&instance.descriptor, "verify") {
                found = true;
                if instance
                    .config
                    .get("verification_policy")
                    .and_then(Value::as_str)
                    != Some("command")
                    || instance.config.get("command") != Some(&json!(command))
                {
                    return Err(
                        crate::workflows::neutral_api::refusal::DELIVERY_VERIFICATION_MISMATCH
                            .into(),
                    );
                }
            }
        }
    }
    if !found {
        return Err(crate::workflows::neutral_api::refusal::DELIVERY_VERIFICATION_MISMATCH.into());
    }
    Ok(())
}

/// The story snapshot a run receives: what the implementer and the reviewer read.
pub(crate) fn story_input(project: &str, story: &str) -> Result<Value, String> {
    let backend = crate::stories::story_backend_for(project)?;
    let story = backend.require_unarchived_story(story)?;
    let plan = backend.require_unarchived_plan(&story.plan_id)?;
    if plan.project != project {
        return Err("story belongs to another project".into());
    }
    Ok(json!({
        "id": story.id, "title": story.title, "problem": story.problem.unwrap_or_default(),
        "criteria": story.criteria, "file_scope": story.file_scope, "plan": plan.id, "plan_title": plan.title,
    }))
}
