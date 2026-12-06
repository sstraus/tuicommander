//! Plan and story delivery, built only from neutral catalog nodes: a bounded
//! correction loop (implement, verify, review) and one delivery commit.
//!
//! Every step is an ordinary saved script operation or subflow, so the
//! Designer edits the published definition like any other neutral workflow.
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
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::PathBuf;

/// Draft name; the installer finds an existing installation by it.
pub(crate) const NAME: &str = "Plan and story delivery";
/// Every run of this workflow carries `<prefix><story id>:<caller key>` as its
/// request identity, so a story lists and resumes its own runs.
pub(crate) const RUN_PREFIX: &str = "story-delivery:";
const NAMESPACE: &str = "delivery";
const ATTEMPT: &str = "delivery-attempt";
/// Attempts before the loop is exhausted; the Designer can change it.
const MAX_ATTEMPTS: u32 = 3;

const EGO_WORKSPACE: &[&str] = &["ego", "run", "--sandbox", "workspace", "-"];
const EGO_READ_ONLY: &[&str] = &["ego", "run", "--sandbox", "ro", "-"];
// Whitespace errors only. The project check command is set in the Designer.
const GIT_CHECK: &[&str] = &["git", "diff", "--check", "HEAD"];

/// The external commands each step runs in the workspace. The prompt goes to
/// stdin of the implementer and the reviewer.
#[derive(Clone, Debug)]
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
            verify: owned(GIT_CHECK),
            review: owned(EGO_READ_ONLY),
        }
    }
}

const SCRIPT_DIRECTORY: &str = "resources/workflow-scripts/plan-delivery";
// The candidate verifier and publisher: a fresh run requires exactly these.
const VERIFY_SHA256: &str = "e42b8697392597b97a7590eac2f6ecb6d3d6cbf06bef321f3404a2178e598bf7";
const DELIVER_SHA256: &str = "2abdd0009ec5d47b8415134aee3674e0b55ae0acbfa62f8ea807ae6efb1b6b1f";

pub(super) enum ScriptSource {
    Packaged(PathBuf),
    // Temporary compatibility for the release channel that still installs a
    // bare daemon. Desktop builds never carry or use this copy.
    #[cfg(not(feature = "desktop"))]
    LegacyBareDaemon,
}

impl ScriptSource {
    pub(super) fn for_runtime(state: &crate::state::AppState) -> Result<Self, String> {
        #[cfg(feature = "desktop")]
        {
            use tauri::Manager;
            let handle = state.app_handle.read();
            // A unit test has no Tauri application; the crate holds the same files.
            #[cfg(test)]
            if handle.is_none() {
                return Ok(Self::Packaged(
                    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(SCRIPT_DIRECTORY),
                ));
            }
            let app = handle
                .as_ref()
                .ok_or("plan delivery needs the application resource directory")?;
            let root = app
                .path()
                .resource_dir()
                .map_err(|e| format!("plan delivery resource directory: {e}"))?;
            Ok(Self::Packaged(root.join(SCRIPT_DIRECTORY)))
        }
        #[cfg(not(feature = "desktop"))]
        {
            let _ = state;
            let executable =
                std::env::current_exe().map_err(|e| format!("locate plan delivery daemon: {e}"))?;
            let directory = executable
                .parent()
                .ok_or("plan delivery daemon has no parent directory")?
                .join(SCRIPT_DIRECTORY);
            match std::fs::symlink_metadata(&directory) {
                Ok(_) => Ok(Self::Packaged(directory)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::LegacyBareDaemon),
                Err(e) => Err(format!(
                    "inspect plan delivery resources {}: {e}",
                    directory.display()
                )),
            }
        }
    }

    fn capture(&self, step: &Step) -> Result<String, String> {
        let (bytes, label) = match self {
            Self::Packaged(directory) => {
                let path = directory.join(format!("{}.py", step.name));
                let label = path.display().to_string();
                let error = |e: std::io::Error| format!("read plan delivery resource {label}: {e}");
                if !std::fs::metadata(&path).map_err(error)?.is_file() {
                    return Err(format!(
                        "plan delivery resource {label} is not a regular file"
                    ));
                }
                let mut bytes = Vec::new();
                std::fs::File::open(&path)
                    .map_err(error)?
                    .take(crate::workflows::catalog::MAX_REUSABLE_SCRIPT_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(error)?;
                (bytes, label)
            }
            #[cfg(not(feature = "desktop"))]
            Self::LegacyBareDaemon => (
                legacy::source(step.name).into_bytes(),
                format!("legacy {}.py", step.name),
            ),
        };
        if hex::encode(Sha256::digest(&bytes)) != step.sha256 {
            return Err(format!(
                "plan delivery resource {label} does not match the pinned version {VERSION} source"
            ));
        }
        String::from_utf8(bytes)
            .map_err(|e| format!("plan delivery resource {label} is not UTF-8: {e}"))
    }
}

#[cfg(not(feature = "desktop"))]
#[path = "plan_delivery_legacy.rs"]
mod legacy;

/// Saved reusable-operation versions are sequential, so a fresh project can
/// only start at version 1.
// DEFERRED (2026-11-28) — an installation saved before the candidate-tree
// scripts keeps its old version 1 rows: a fresh start refuses its publication
// (DELIVERY_LEGACY_PUBLICATION) and a partial install refuses the conflict.
// Upgrading it needs a version 2 save over the existing version 1 rows.
const VERSION: u32 = 1;

fn id(name: &str) -> DescriptorId {
    DescriptorId {
        namespace: NAMESPACE.into(),
        name: name.into(),
        version: VERSION,
    }
}

fn field(kind: &str) -> Value {
    json!({"value_type": kind, "required": true, "default": null})
}

fn workspace() -> Value {
    json!({"required": true, "fields": {"fields": {"workspace": field("workspace_reference")}}})
}

struct Step {
    name: &'static str,
    purpose: &'static str,
    sha256: &'static str,
    inputs: Value,
    outputs: Value,
    command: Option<&'static [&'static str]>,
    /// Present for a step that writes the workspace: the manual recovery note.
    mutation: Option<&'static str>,
    outcomes: &'static [&'static str],
    timeout_secs: u32,
}

fn script(project: &str, step: &Step, source: &ScriptSource) -> Result<ActivityDescriptor, String> {
    let mut config = serde_json::Map::new();
    if let Some(command) = step.command {
        config.insert(
            "command".into(),
            json!({"value_type": "array", "required": true, "default": command}),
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
        // The run holds the workspace from its first edit until it ends, so
        // two story deliveries never interleave on one working tree.
        // DEFERRED (2026-11-24) — parallel story delivery in one project needs
        // an isolated checkout per run (batch template work); until then the
        // runs of one project deliver one after another.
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
            script: source.capture(step)?,
            version: 1,
        },
        &policy,
    )
}

/// The four saved script operations of the workflow.
pub(super) fn operations(
    project: &str,
    source: &ScriptSource,
) -> Result<Vec<ActivityDescriptor>, String> {
    [
        Step {
            name: "implement",
            purpose: "Implement the story in the workspace with an agent command",
            sha256: "6804f3dfaebb28f3b07e25bf88b55a39ab665cc9f100f6449d8cad6edf7f9dd9",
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
            sha256: VERIFY_SHA256,
            inputs: json!({"changed": field("array")}),
            outputs: json!({"passed": field("boolean"), "report": field("string"),
                "candidate": field("object")}),
            command: Some(GIT_CHECK),
            mutation: None,
            outcomes: &["ok"],
            timeout_secs: 1800,
        },
        Step {
            name: "review",
            purpose: "Review the uncommitted change against the story with an agent command",
            sha256: "55d914a95d13ae05b7434ca32012655422207db879e4c89d33ed69378da4dbef",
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
            sha256: DELIVER_SHA256,
            inputs: json!({
                "story": field("object"), "changed": field("array"), "reviewed": field("object"),
                "candidate": field("object"),
            }),
            outputs: json!({"commit": field("string"), "diagnostic": field("string")}),
            command: None,
            mutation: Some("Read git log for the story delivery commit before any new run"),
            outcomes: &["ok", "refused"],
            timeout_secs: 120,
        },
    ]
    .iter()
    .map(|step| script(project, step, source))
    .collect()
}

fn activity(name: &str, command: Option<&[String]>) -> Value {
    json!({
        "descriptor": id(name),
        "config": command.map_or(json!({}), |c| json!({"command": c})),
        "execution_policy": "local",
    })
}

fn output(activity: usize, field: &str) -> Value {
    json!({"source": "activity_output", "activity": activity, "field": field})
}

fn input(field: &str) -> Value {
    json!({"source": "workflow_input", "field": field})
}

/// One attempt: implement, verify, then review the uncommitted change.
pub(crate) fn attempt(commands: &Commands) -> Result<NeutralDefinition, String> {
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
            activity("verify", Some(&commands.verify)),
            activity("review", Some(&commands.review)),
        ],
        "input_bindings": {
            "0": {
                "story": input("story"), "findings": input("findings"), "changed": input("changed"),
            },
            "1": {"changed": output(0, "changed")},
            "2": {"story": input("story"), "changed": output(0, "changed"),
                "verification": {"source": "object", "fields": {
                "passed": output(1, "passed"), "report": output(1, "report"),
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
        "conditions": {}, "collections": {}, "loops": {}, "forks": {}, "subflows": [],
        "control": {
            "nodes": {
                "start": {"type": "start"},
                "implement": {"type": "activity", "activity": 0},
                "verify": {"type": "activity", "activity": 1},
                "review": {"type": "activity", "activity": 2},
                "end": {"type": "end", "outcome": "attempted"},
            },
            "edges": {
                "start": {"next": "implement"},
                "implement": {"ok": "verify"},
                "verify": {"ok": "review"},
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
                "changed": {"source": "scope_output", "scope": "correction", "field": "changed"},
                "reviewed": {"source": "scope_output", "scope": "correction", "field": "reviewed"},
                "candidate": {"source": "scope_output", "scope": "correction", "field": "candidate"},
            },
        },
        "output_bindings": {},
        "loops": {"correction": {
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
                "correction": {"type": "loop", "scope": "correction", "condition": "needs_correction"},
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

/// Save the operations, publish the attempt subflow, then create and publish
/// the editable root draft. An existing published installation is returned
/// unchanged, so Designer edits are never overwritten.
pub(super) fn install(
    store: &WorkflowStore,
    project: &str,
    installed: &WorkflowCatalog,
    registry: &HostRegistry<'_>,
    context: &dyn HostContext,
    commands: &Commands,
    source: impl FnOnce() -> Result<ScriptSource, String>,
) -> Result<NeutralDraft, String> {
    let existing = store
        .list_neutral_drafts(project)?
        .into_iter()
        .find(|draft| draft.name == NAME);
    if let Some(draft) = &existing
        && draft.latest_published_revision > 0
    {
        return Ok(draft.clone());
    }
    let catalog = |store: &WorkflowStore| store.build_project_catalog(project, installed, registry);
    // Read all four files and check all occupied IDs before persisting
    // anything. Already published installations bypass this entire preflight.
    let operations = operations(project, &source()?)?;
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
        .publish(Some(context), project, ATTEMPT, 0, attempt(commands)?)?;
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
    store.get_neutral_draft(project, &draft.id)
}

/// Accept only the embedded candidate verifier and publisher for a fresh run.
/// This checks the pinned script digests, not the draft name or authorship.
pub(super) fn require_candidate_scripts(
    closure: &super::neutral::RetainedClosure,
) -> Result<(), String> {
    for (name, digest) in [("verify", VERIFY_SHA256), ("deliver", DELIVER_SHA256)] {
        if !closure.descriptors.iter().any(|descriptor| {
            descriptor.id == id(name)
                && matches!(&descriptor.target,
                    Some(ReusableTarget::Script { invocation: Invocation::Shell { script, .. } })
                        if hex::encode(Sha256::digest(script.as_bytes())) == digest)
        }) {
            use crate::workflows::neutral_api::refusal::DELIVERY_LEGACY_PUBLICATION;
            return Err(format!("{DELIVERY_LEGACY_PUBLICATION}: {name}"));
        }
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
