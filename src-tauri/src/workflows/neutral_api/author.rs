//! Agent-authored, inactive drafts. The digest identifies a proposal, not authority to run it.
use super::{
    drafts,
    model::{EditorMetadata, NeutralReply},
    refusal, templates, validation,
};
use crate::workflows::{
    WorkflowStore,
    catalog::{DescriptorId, HandlerRef, WorkflowCatalog, content_digest},
    data_binding::DataSource,
    neutral_control::ControlNode,
    neutral_publication::NeutralDefinition,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Base {
    Definition {
        name: String,
        #[serde(deserialize_with = "super::model::definition_json")]
        definition: Box<NeutralDefinition>,
        #[serde(default)]
        editor: EditorMetadata,
    },
    Template {
        key: String,
        name: String,
    },
    Draft {
        id: String,
        expected_revision: i64,
    },
}
pub(super) struct Request {
    pub base: Base,
    pub edits: Vec<Edit>,
    pub target_operations: Option<Vec<DescriptorId>>,
    pub save_digest: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Edit {
    Route {
        node: String,
        port: String,
        target: String,
    },
    InputDefault {
        field: String,
        value: Value,
    },
    Model {
        node: String,
        branch: Option<String>,
        profile: String,
        model: String,
        effort: String,
    },
    AddInstruction {
        node: String,
        branch: Option<String>,
        text: String,
    },
}
fn apply(
    d: &mut NeutralDefinition,
    editor: &mut EditorMetadata,
    edit: &Edit,
) -> Result<Value, String> {
    match edit {
        Edit::Route { node, port, target } => {
            let dest = d
                .control
                .edges
                .get_mut(node)
                .and_then(|e| e.get_mut(port))
                .ok_or("invalid: unknown node or outcome port")?;
            let previous = std::mem::replace(dest, target.clone());
            Ok(json!({"node":node,"port":port,"from":previous,"to":target}))
        }
        Edit::InputDefault { field, value } => {
            let schema = d
                .inputs
                .fields
                .get_mut(field)
                .ok_or("invalid: unknown workflow input")?;
            if value.is_null() || !schema.value_type.matches(value) {
                return Err("invalid: incorrect input default type".into());
            }
            let previous = schema.default.replace(value.clone());
            Ok(json!({"input":field,"from":previous,"to":value}))
        }
        Edit::Model { node, branch, .. } | Edit::AddInstruction { node, branch, .. } => {
            let i = match (d.control.nodes.get(node), branch) {
                (Some(ControlNode::Activity { activity }), None) => Some(*activity),
                (Some(ControlNode::Fork { scope }), Some(key)) => d
                    .forks
                    .get(scope)
                    .and_then(|f| f.branches.get(key))
                    .map(|b| b.activity),
                _ => None,
            }
            .ok_or("invalid: expected an activity node or a named fork branch")?;
            let request = d
                .instances
                .get_mut(i)
                .filter(|a| {
                    a.descriptor.namespace == "model"
                        && a.descriptor.name == "request"
                        && a.descriptor.version == 1
                })
                .and_then(|a| a.config.get_mut("request"))
                .and_then(Value::as_object_mut)
                .ok_or("invalid: expected model.request v1")?;
            let change = match edit {
                Edit::Model {
                    profile,
                    model,
                    effort,
                    ..
                } => {
                    let mut before = json!({});
                    for (field, v) in [("profile", profile), ("model", model), ("effort", effort)] {
                        if v.trim().is_empty() {
                            return Err(format!("invalid: missing model {field}"));
                        }
                        before[field] = json!(request.insert(field.into(), json!(v)));
                    }
                    json!({"from":before,"edit":edit})
                }
                Edit::AddInstruction { text, .. } => {
                    if text.trim().is_empty() {
                        return Err("invalid: empty instruction".into());
                    }
                    let old = request
                        .get("instructions")
                        .and_then(Value::as_str)
                        .ok_or("invalid: missing model instructions")?;
                    request.insert("instructions".into(), json!(format!("{old}\n{text}")));
                    json!({"edit":edit})
                }
                _ => unreachable!(),
            };
            editor.presets.remove(node);
            Ok(change)
        }
    }
}

// A structural validator cannot tell whether a terminal candidate is the merged one.
fn review(d: &NeutralDefinition) -> Vec<Value> {
    let mut issues = Vec::new();
    let integration = d
        .instances
        .iter()
        .any(|a| a.descriptor.namespace == "native" && a.descriptor.name == "worker.integrate");
    for (i, a) in d.instances.iter().enumerate() {
        let id = &a.descriptor;
        if id.namespace == "model" && id.name == "request" {
            for field in ["profile", "model", "effort"] {
                if a.config
                    .get("request")
                    .and_then(|v| v.get(field))
                    .and_then(Value::as_str)
                    .is_none_or(|v| v.trim().is_empty())
                {
                    issues.push(json!({"activity":i,"code":"missing_model_setting","field":field}));
                }
            }
        }
        if !integration
            || id.namespace != "native"
            || !matches!(id.name.as_str(), "verification.run" | "review.change")
        {
            continue;
        }
        if let Some(DataSource::Object { fields }) =
            d.input_bindings.get(&i).and_then(|m| m.get("request"))
        {
            for field in ["commit", "head", "tree"] {
                if let Some(DataSource::Projection { from, .. }) = fields.get(field)
                    && let DataSource::ActivityOutput { activity, .. } = from.as_ref()
                    && d.instances.get(*activity).is_some_and(|p| {
                        p.descriptor.namespace == "native" && p.descriptor.name == "agent.worker"
                    })
                {
                    issues.push(json!({"activity":i,"field":field,"code":"worker_artifact_with_integration","message":"Check that this step uses the integrated candidate, not an individual worker output."}));
                }
            }
        }
    }
    issues
}

pub(super) fn author(
    store: &WorkflowStore,
    project: &str,
    catalog: &WorkflowCatalog,
    handlers: &BTreeSet<HandlerRef>,
    request: Request,
) -> Result<NeutralReply, String> {
    let Request {
        base,
        edits,
        target_operations,
        save_digest,
    } = request;
    if edits.len() > 64 {
        return Err("invalid: at most 64 edits per proposal".into());
    }
    let (name, mut d, mut editor) = match &base {
        Base::Definition {
            name,
            definition,
            editor,
        } => (name.clone(), definition.as_ref().clone(), editor.clone()),
        Base::Template { key, name } => {
            let t = templates::templates()?
                .into_iter()
                .find(|t| t.key == *key)
                .ok_or("not_found: workflow template")?;
            (name.clone(), t.definition, t.editor)
        }
        Base::Draft {
            id,
            expected_revision,
        } => {
            let draft = store.get_neutral_draft(project, id)?;
            if draft.revision != *expected_revision {
                return Err(refusal::DRAFT_REVISION_CHANGED.into());
            }
            (draft.name, draft.definition, draft.editor)
        }
    };
    drafts::check_draft(&name, &d, &editor)?;
    let mut changes = Vec::new();
    for edit in &edits {
        changes.push(apply(&mut d, &mut editor, edit)?);
        drafts::check_draft(&name, &d, &editor)?;
    }
    let validation = validation::validate(&d, catalog, handlers);
    let mut warnings = review(&d);
    // An advertised inventory can disprove portability, never grant admission.
    let target = target_operations.map(|ops| ops.into_iter().collect::<BTreeSet<_>>());
    if let Some(available) = &target {
        for (i, instance) in d.instances.iter().enumerate() {
            if !available.contains(&instance.descriptor) {
                warnings.push(json!({"code":"missing_target_operation","activity":i,"required":instance.descriptor,"message":"Choose a target with this exact operation or revise the workflow before activation."}));
            }
        }
        if !d.subflows.is_empty() {
            warnings.push(json!({"code":"unverified_target_subflows","message":"Check the pinned child publications separately on the target."}));
        }
    }
    let requirements = d.instances.iter().map(|instance| {
        catalog.get(&instance.descriptor).map(|op| json!({"purpose":op.purpose,"capabilities":op.required_capabilities,"policy":instance.execution_policy}))
    }).collect::<Vec<_>>();
    let digest = content_digest(&(project, &base, &name, &d, &editor, &target, &requirements))?;
    if let Some(expected) = save_digest {
        if expected != digest {
            return Err("conflict: proposal changed; preview again".into());
        }
        if !validation.valid {
            return Ok(NeutralReply::Validation(validation));
        }
        let saved = match base {
            Base::Definition { .. } | Base::Template { .. } => {
                let draft = store.create_neutral_draft(project, name, d, editor)?;
                crate::mcp_http::tool_usage::note_definitions_changed();
                draft
            }
            Base::Draft {
                id,
                expected_revision,
            } => {
                if edits.is_empty() {
                    return Err("invalid: no edits to save".into());
                }
                store.update_neutral_draft(project, &id, expected_revision, name, d, editor)?
            }
        };
        return Ok(NeutralReply::Authored(
            json!({"saved":true,"id":saved.id,"revision":saved.revision,"name":saved.name,"warnings":warnings}),
        ));
    }
    let operations = d
        .instances
        .iter()
        .map(|a| &a.descriptor)
        .collect::<Vec<_>>();
    Ok(NeutralReply::Authored(
        json!({"saved":false,"digest":digest,"name":name,"changes":changes,"validation":validation,"warnings":warnings,"operations":operations,"requirements":requirements,"target_checked":target.is_some(),"control":d.control,"forks":d.forks,"inputs":d.inputs.fields.keys().collect::<Vec<_>>(),"outcomes":d.outcomes}),
    ))
}
