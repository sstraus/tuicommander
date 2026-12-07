//! Compact storage only; transport events and their semantic hashes stay stable.
//! Retained v1 bodies still decode without rewriting their decisions or hashes.
use super::super::neutral::{NeutralEvent, NeutralRun};
use super::super::neutral_execution::{NeutralAttemptFence, NeutralExecution};
use crate::workflows::catalog::{ActivityDescriptor, ActivityInstance, content_digest};
use crate::workflows::neutral_publication::{PublicationPin, PublicationRef};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const INVOCATIONS: [&str; 2] = [
    "/kind/command/command/effect/invocation",
    "/kind/decision/decision/effect/invocation",
];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PinnedInvocation {
    publication_pin: PublicationPin,
    contract: PinnedContract,
    fence: NeutralAttemptFence,
    inputs: BTreeMap<String, Value>,
    subject: Option<BTreeMap<String, Value>>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
enum PinnedContract {
    Activity {
        activity: usize,
    },
    // Tool contracts live in the retained parent model policy, not the authored
    // graph. Keep that small contract; replay still checks it against the parent.
    ModelTool {
        descriptor: Box<ActivityDescriptor>,
        instance: ActivityInstance,
    },
}

pub(in super::super) fn encode(
    event: &NeutralEvent,
    snapshot: &NeutralExecution,
) -> Result<String, String> {
    let mut value = serde_json::to_value(event).map_err(|e| e.to_string())?;
    let mut compact = false;
    for path in INVOCATIONS {
        let effect_path = path
            .strip_suffix("/invocation")
            .ok_or("invalid invocation path")?;
        let model_tool = value
            .pointer(effect_path)
            .and_then(|effect| effect.get("tool"))
            .is_some_and(|tool| !tool.is_null());
        let Some(invocation) = value.pointer_mut(path) else {
            continue;
        };
        let original: super::super::neutral_runtime::NeutralInvocation =
            serde_json::from_value(invocation.clone()).map_err(|e| e.to_string())?;
        let contract = if model_tool {
            PinnedContract::ModelTool {
                descriptor: Box::new(original.descriptor.clone()),
                instance: original.instance.clone(),
            }
        } else {
            let (activity, _) = snapshot.pending_attempt(&original.fence)?;
            PinnedContract::Activity { activity }
        };
        *invocation = serde_json::to_value(PinnedInvocation {
            publication_pin: PublicationPin {
                reference: PublicationRef {
                    project: original.publication.project.clone(),
                    id: original.publication.id.clone(),
                    revision: original.publication.revision,
                },
                sha256: content_digest(&original.publication)?,
            },
            contract,
            fence: original.fence,
            inputs: original.inputs,
            subject: original.subject,
        })
        .map_err(|e| e.to_string())?;
        compact = true;
    }
    if compact {
        value
            .as_object_mut()
            .ok_or("neutral event is not an object")?
            .insert("storage_version".into(), Value::from(1));
        serde_json::to_string(&value)
    } else {
        serde_json::to_string(event)
    }
    .map_err(|e| format!("encode neutral event storage: {e}"))
}

pub(in super::super) fn decode(document: &str, run: &NeutralRun) -> Result<NeutralEvent, String> {
    let mut value: Value = serde_json::from_str(document).map_err(|e| e.to_string())?;
    if value.get("storage_version").is_none() {
        return serde_json::from_value(value)
            .map_err(|e| format!("decode retained neutral event: {e}"));
    }
    let storage_version = value
        .as_object_mut()
        .ok_or("neutral event is not an object")?
        .remove("storage_version");
    if storage_version != Some(Value::from(1)) {
        return Err("unsupported neutral event storage version".into());
    }
    let mut event = value;
    for path in INVOCATIONS {
        let Some(invocation) = event.pointer_mut(path) else {
            continue;
        };
        let pinned: PinnedInvocation = serde_json::from_value(invocation.clone())
            .map_err(|e| format!("decode pinned neutral invocation: {e}"))?;
        let publication = std::iter::once(&run.closure.root)
            .chain(&run.closure.children)
            .find(|publication| {
                publication.project == pinned.publication_pin.reference.project
                    && publication.id == pinned.publication_pin.reference.id
                    && publication.revision == pinned.publication_pin.reference.revision
            })
            .ok_or("pinned neutral publication absent from retained closure")?;
        if content_digest(publication)? != pinned.publication_pin.sha256 {
            return Err("pinned neutral publication integrity mismatch".into());
        }
        let (descriptor, instance) = match pinned.contract {
            PinnedContract::Activity { activity } => {
                let mut instance = publication
                    .definition
                    .instances
                    .get(activity)
                    .ok_or("pinned neutral activity absent")?
                    .clone();
                let descriptor = run
                    .closure
                    .descriptors
                    .iter()
                    .find(|descriptor| descriptor.id == instance.descriptor)
                    .ok_or("pinned neutral descriptor absent")?;
                instance.config = descriptor.config.resolve(&instance.config, "config")?;
                (descriptor.clone(), instance)
            }
            PinnedContract::ModelTool {
                descriptor,
                instance,
            } => (*descriptor, instance),
        };
        *invocation = serde_json::to_value(super::super::neutral_runtime::NeutralInvocation {
            publication: std::sync::Arc::new(publication.clone()),
            descriptor: descriptor.clone(),
            instance,
            fence: pinned.fence,
            inputs: pinned.inputs,
            subject: pinned.subject,
        })
        .map_err(|e| e.to_string())?;
    }
    serde_json::from_value(event).map_err(|e| format!("decode expanded neutral event: {e}"))
}

#[cfg(test)]
mod tests;
