//! The optional last step of a story delivery: merge the reviewed commit into the
//! local branch that the Owner named for the project. The branch is part of the
//! published workflow, so the delivery permission of a revision covers it.
use super::RunStore;
use super::delivery_checkout;
use super::neutral::RetainedClosure;
use super::neutral_effects::{EffectObservation, EffectOutcome, NeutralEffect};
use super::neutral_execution::NeutralResult;
use super::plan_delivery::{
    self, activity, field, id, input, is_step, output, save_next_operation, subflow, workspace,
};
use crate::workflows::WorkflowStore;
use crate::workflows::catalog::{
    ActivityDescriptor, ActivityInstance, HandlerRef, WorkflowCatalog,
};
use crate::workflows::neutral_admission::{HostContext, HostRegistry, NeutralAdmissionService};
use crate::workflows::neutral_publication::{NeutralDefinition, NeutralPublication};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(super) const SCRIPT: &str =
    include_str!("../../../resources/workflow-scripts/plan-delivery/merge.py");
const STEP: &str = "merge";
/// Subflow, loop scope and root node of the step.
pub(super) const INTEGRATION: &str = "delivery-integration";
const MERGED: &str = "delivery-merged";
const TARGET: &str = "target_branch";
/// Merge attempts while the target keeps moving. The last one does not check a
/// combination again, because no merge would follow.
const MAX_MERGES: u32 = 3;

pub(super) fn operation(project: &str) -> Result<ActivityDescriptor, String> {
    let mut operation = plan_delivery::script(
        project,
        &plan_delivery::Step {
            name: STEP,
            purpose: "Merge the reviewed commit into the local target branch; never push",
            script: SCRIPT,
            inputs: json!({"candidate": field("object"), "retries": field("integer")}),
            outputs: json!({
                "commit": field("string"), "changed": field("array"), "diagnostic": field("string"),
                "retries": field("integer"),
            }),
            command: None,
            mutation: Some(
                "Compare the target branch with candidate.commit: if they are equal, the merge is complete; otherwise the target is unchanged",
            ),
            outcomes: &["merged", "moved", "refused"],
            timeout_secs: 300,
        },
    )?;
    operation.config.fields.insert(
        TARGET.into(),
        serde_json::from_value(field("string")).map_err(|e| e.to_string())?,
    );
    Ok(operation)
}

/// The steps of the installed delivery that check a combined commit again.
pub(super) struct Steps {
    pub verify: ActivityInstance,
    pub review: ActivityInstance,
    pub deliver: ActivityInstance,
}

impl Steps {
    pub(super) fn find<'a>(
        instances: impl Iterator<Item = &'a ActivityInstance>,
    ) -> Result<Self, String> {
        let instances: Vec<_> = instances.collect();
        let step = |name: &str| {
            instances
                .iter()
                .find(|instance| is_step(&instance.descriptor, name))
                .map(|instance| (*instance).clone())
                .ok_or(format!("conflict: delivery step {name} is missing"))
        };
        Ok(Self {
            verify: step("verify")?,
            review: step("review")?,
            deliver: step("deliver")?,
        })
    }
}

/// One merge attempt. When the target moved, the combined change passes the same
/// verification, review and commit steps, and the next attempt merges that commit.
fn definition(
    target: &str,
    merge: &ActivityDescriptor,
    steps: &Steps,
) -> Result<NeutralDefinition, String> {
    let mut merge_step = activity(STEP, None);
    merge_step["descriptor"] = json!(merge.id);
    merge_step["config"][TARGET] = json!(target);
    let constant = |value: Value| json!({"source": "constant", "value": value});
    let is_true = |activity: usize, field: &str| {
        json!({
            "operator": "compare", "comparison": "equal", "left": output(activity, field),
            "right": constant(json!(true)),
        })
    };
    serde_json::from_value(json!({
        // `state` is loop-carried only; the attempt does not read it.
        "inputs": {"fields": {
            "story": field("object"), "candidate": field("object"), "state": field("string"),
            "retries": field("integer"),
        }},
        "subject": workspace(),
        "outputs": {"fields": {
            "candidate": field("object"), "state": field("string"), "retries": field("integer"),
        }},
        "outcomes": ["attempted"],
        "instances": [merge_step, steps.verify, steps.review, steps.deliver],
        "input_bindings": {
            "0": {"candidate": input("candidate"), "retries": input("retries")},
            "1": {"story": input("story"), "changed": output(0, "changed")},
            "2": {"story": input("story"), "changed": output(0, "changed"),
                "verification": {"source": "object", "fields": {
                    "passed": output(1, "passed"), "report": output(1, "report"),
                    "candidate": output(1, "candidate"),
                }}},
            "3": {"story": input("story"), "changed": output(0, "changed"),
                "reviewed": output(2, "reviewed"), "candidate": output(1, "candidate")},
        },
        "output_bindings": {
            "candidate": output(1, "candidate"), "state": constant(json!("moved")),
            "retries": output(0, "retries"),
        },
        "end_output_bindings": {
            "merged": {"candidate": input("candidate"), "state": constant(json!("merged")),
                "retries": input("retries")},
            "stopped": {"candidate": input("candidate"), "state": constant(json!("stopped")),
                "retries": input("retries")},
        },
        "conditions": {"verified": is_true(1, "passed"), "approved": is_true(2, "approved")},
        "collections": {}, "loops": {}, "forks": {}, "subflows": [],
        "control": {
            "nodes": {
                "start": {"type": "start"},
                "merge": {"type": "activity", "activity": 0},
                "verify": {"type": "activity", "activity": 1},
                "verified": {"type": "condition", "condition": "verified"},
                "review": {"type": "activity", "activity": 2},
                "approved": {"type": "condition", "condition": "approved"},
                "deliver": {"type": "activity", "activity": 3},
                "merged": {"type": "end", "outcome": "attempted"},
                "stopped": {"type": "end", "outcome": "attempted"},
                "again": {"type": "end", "outcome": "attempted"},
            },
            "edges": {
                "start": {"next": "merge"},
                "merge": {"merged": "merged", "moved": "verify", "refused": "stopped"},
                "verify": {"ok": "verified"},
                "verified": {"true": "review", "false": "stopped", "unknown": "stopped"},
                "review": {"ok": "approved"},
                "approved": {"true": "deliver", "false": "stopped", "unknown": "stopped"},
                "deliver": {"ok": "again", "refused": "stopped"},
            },
        },
    }))
    .map_err(|e| e.to_string())
}

fn target_of(definition: &NeutralDefinition) -> Option<&str> {
    definition
        .instances
        .iter()
        .find(|instance| is_step(&instance.descriptor, STEP))?
        .config
        .get(TARGET)?
        .as_str()
}

/// The local branch that this publication merges into; none for a delivery that
/// ends on its own branch.
pub(super) fn target(closure: &RetainedClosure) -> Option<&str> {
    closure
        .children
        .iter()
        .find_map(|child| target_of(&child.definition))
}

/// `None` for any other subflow. The checks of a combined commit must be the
/// checks that the Owner sees for the first commit.
pub(super) fn is_shipped(
    closure: &RetainedClosure,
    child: &NeutralPublication,
) -> Result<Option<bool>, String> {
    let Some(target) = target_of(&child.definition) else {
        return Ok(None);
    };
    let shipped = operation(&closure.root.project)?;
    let Some(merge) = closure.descriptors.iter().find(|saved| {
        is_step(&saved.id, STEP) && saved.target == shipped.target && saved.config == shipped.config
    }) else {
        return Ok(Some(false));
    };
    let steps = Steps::find(
        std::iter::once(&closure.root)
            .chain(closure.children.iter().filter(|other| *other != child))
            .flat_map(|publication| &publication.definition.instances),
    )?;
    Ok(Some(child.definition == definition(target, merge, &steps)?))
}

/// An installed optional last step of a root graph.
pub(super) struct Installed {
    pub index: usize,
    descriptor: ActivityDescriptor,
    pub child: NeutralPublication,
}

impl Installed {
    pub(super) fn find(
        store: &WorkflowStore,
        root: &NeutralPublication,
        step: &str,
        catalog: &WorkflowCatalog,
        handlers: &BTreeSet<HandlerRef>,
    ) -> Result<Option<Self>, String> {
        let Some((index, instance)) = root
            .definition
            .instances
            .iter()
            .enumerate()
            .find(|(_, instance)| is_step(&instance.descriptor, step))
        else {
            return Ok(None);
        };
        let descriptor = catalog
            .get(&instance.descriptor)
            .ok_or("missing delivery descriptor")?
            .clone();
        let Some(crate::workflows::catalog::ReusableTarget::Subflow { publication }) =
            &descriptor.target
        else {
            return Err(format!("conflict: the step {step} is not a subflow"));
        };
        let child = store.get_neutral_publication(
            &root.project,
            &publication.reference.id,
            publication.reference.revision,
            catalog,
            handlers,
        )?;
        Ok(Some(Self {
            index,
            descriptor,
            child,
        }))
    }

    pub(super) fn target(&self) -> Option<&str> {
        target_of(&self.child.definition)
    }

    /// The installed subflow is what this version would install for these steps.
    pub(super) fn is_current(
        &self,
        catalog: &WorkflowCatalog,
        steps: &Steps,
    ) -> Result<bool, String> {
        let shipped = operation(&self.child.project)?;
        let merge = self
            .child
            .definition
            .instances
            .iter()
            .filter(|instance| is_step(&instance.descriptor, STEP))
            .find_map(|instance| catalog.get(&instance.descriptor))
            .filter(|saved| saved.target == shipped.target && saved.config == shipped.config);
        match (self.target(), merge) {
            (Some(target), Some(merge)) => {
                Ok(self.child.definition == definition(target, merge, steps)?)
            }
            _ => Ok(false),
        }
    }
}

pub(super) fn is_integration(instance: &ActivityInstance) -> bool {
    is_step(&instance.descriptor, INTEGRATION)
}

/// Add, update or remove the step in a root graph that is about to be published.
pub(super) fn apply(
    service: &mut Install<'_>,
    root: &mut NeutralDefinition,
    installed: Option<Installed>,
    target: Option<&str>,
    steps: &Steps,
) -> Result<(), String> {
    let Some(target) = target else {
        return installed.map_or(Ok(()), |installed| {
            remove(
                root,
                installed.index,
                INTEGRATION,
                MERGED,
                INTEGRATION,
                (MERGED, "true"),
            )
        });
    };
    let shipped = operation(service.project)?;
    let saved = service
        .catalog
        .descriptors()
        .filter(|saved| {
            is_step(&saved.id, STEP)
                && ActivityDescriptor {
                    id: shipped.id.clone(),
                    ..(*saved).clone()
                } == shipped
        })
        .max_by_key(|saved| saved.id.version)
        .cloned();
    let merge = match saved {
        Some(saved) => saved,
        None => {
            let id = service.save(shipped)?;
            service.catalog.get(&id).cloned().ok_or("merge step lost")?
        }
    };
    let next = definition(target, &merge, steps)?;
    if installed
        .as_ref()
        .is_some_and(|installed| installed.child.definition == next)
    {
        return Ok(());
    }
    let descriptor = service.publish(
        INTEGRATION,
        "Merge into the local target branch; check a combined commit again",
        next,
        installed.as_ref(),
    )?;
    match installed {
        Some(installed) => root.instances[installed.index].descriptor = descriptor,
        None => insert(root, json!(descriptor))?,
    }
    Ok(())
}

/// What saving and publishing need; the installer already holds all of it.
pub(super) struct Install<'a> {
    pub store: &'a WorkflowStore,
    pub project: &'a str,
    pub catalog: &'a mut WorkflowCatalog,
    pub registry: &'a HostRegistry<'a>,
    pub context: &'a dyn HostContext,
}

impl Install<'_> {
    fn save(
        &mut self,
        operation: ActivityDescriptor,
    ) -> Result<crate::workflows::catalog::DescriptorId, String> {
        save_next_operation(
            self.store,
            self.project,
            operation,
            self.catalog,
            self.registry,
        )
    }

    /// Publish the next revision of a last step and save the operation that runs it.
    pub(super) fn publish(
        &mut self,
        step: &str,
        purpose: &str,
        definition: NeutralDefinition,
        installed: Option<&Installed>,
    ) -> Result<crate::workflows::catalog::DescriptorId, String> {
        let latest = self
            .store
            .connect()?
            .query_row(
                "SELECT COALESCE(MAX(revision),0) FROM neutral_workflow_publications WHERE project=?1 AND id=?2",
                rusqlite::params![self.project, step],
                |row| row.get(0),
            )
            .map_err(|error| format!("read the revision of {step}: {error}"))?;
        let child = NeutralAdmissionService {
            store: self.store,
            catalog: self.catalog,
            registry: self.registry,
        }
        .publish(Some(self.context), self.project, step, latest, definition)?;
        let mut descriptor = subflow(&child)?;
        descriptor.id = installed.map_or_else(|| id(step), |old| old.descriptor.id.clone());
        descriptor.purpose = purpose.into();
        self.save(descriptor)
    }
}

pub(super) fn edit(
    root: &mut NeutralDefinition,
    change: impl FnOnce(&mut Value) -> Option<()>,
) -> Result<(), String> {
    let mut value = serde_json::to_value(&*root).map_err(|e| e.to_string())?;
    change(&mut value).ok_or(
        "conflict: the delivery graph was changed around its deliver step; restore it in Designer before you change the target branch or the publication",
    )?;
    *root = serde_json::from_value(value).map_err(|e| e.to_string())?;
    Ok(())
}

/// Where a last step goes: after the commit on the delivery branch.
pub(super) struct Place {
    pub node: String,
    pub done: String,
    pub refused: String,
    /// The source of the reviewed candidate.
    pub candidate: Value,
}

/// `None` when the graph around the `deliver` step is not the shipped one, or when
/// one of `names` is already in use.
pub(super) fn place(graph: &Value, names: &[&str]) -> Option<Place> {
    let deliver = graph["instances"].as_array()?.iter().position(|instance| {
        serde_json::from_value(instance["descriptor"].clone())
            .is_ok_and(|descriptor| is_step(&descriptor, "deliver"))
    })?;
    let control = &graph["control"];
    let node = control["nodes"]
        .as_object()?
        .iter()
        .find(|(_, node)| node["type"] == "activity" && node["activity"] == json!(deliver))?
        .0
        .clone();
    let edge = |outcome: &str| control["edges"][&node][outcome].as_str().map(str::to_owned);
    let (done, refused) = (edge("ok")?, edge("refused")?);
    if control["nodes"][&done]["outcome"] != "delivered"
        || names.iter().any(|name| !control["nodes"][name].is_null())
    {
        return None;
    }
    Some(Place {
        candidate: graph["input_bindings"][deliver.to_string()]["candidate"].clone(),
        node,
        done,
        refused,
    })
}

/// Between the commit on the delivery branch and the `delivered` end.
fn insert(root: &mut NeutralDefinition, descriptor: Value) -> Result<(), String> {
    let index = root.instances.len();
    edit(root, |graph| {
        let Place {
            node,
            done,
            refused,
            candidate,
        } = place(graph, &[INTEGRATION, MERGED])?;
        let mut step = activity(INTEGRATION, None);
        step["descriptor"] = descriptor;
        graph["instances"].as_array_mut()?.push(step);
        graph["input_bindings"][index.to_string()] = json!({"story": input("story")});
        graph["loops"][INTEGRATION] = json!({
            "body": index,
            "max_iterations": MAX_MERGES,
            "carried": {"fields": {
                "candidate": field("object"), "state": field("string"), "retries": field("integer"),
            }},
            "initial": {
                "candidate": candidate, "state": {"source": "constant", "value": "moved"},
                "retries": {"source": "constant", "value": MAX_MERGES - 1},
            },
            "result": {
                "candidate": output(index, "candidate"), "state": output(index, "state"),
                "retries": output(index, "retries"),
            },
        });
        let state_is = |left: Value, state: &str| {
            json!({
                "operator": "compare", "comparison": "equal", "left": left,
                "right": {"source": "constant", "value": state},
            })
        };
        graph["conditions"][INTEGRATION] = state_is(output(index, "state"), "moved");
        graph["conditions"][MERGED] = state_is(
            json!({"source": "scope_output", "scope": INTEGRATION, "field": "state"}),
            "merged",
        );
        let control = &mut graph["control"];
        control["nodes"][INTEGRATION] =
            json!({"type": "loop", "scope": INTEGRATION, "condition": INTEGRATION});
        control["nodes"][MERGED] = json!({"type": "condition", "condition": MERGED});
        control["edges"][&node]["ok"] = json!(INTEGRATION);
        control["edges"][INTEGRATION] = json!({
            "complete": MERGED, "exhausted": refused, "unknown": refused, "failed": refused,
        });
        control["edges"][MERGED] = json!({"true": done, "false": refused, "unknown": refused});
        Some(())
    })
}

/// Take out the loop `scope` and the condition `gate`. Everything that led to the
/// node `entry` then leads where the edge `exit` did.
pub(super) fn remove(
    root: &mut NeutralDefinition,
    index: usize,
    scope: &str,
    gate: &str,
    entry: &str,
    exit: (&str, &str),
) -> Result<(), String> {
    let last = index + 1 == root.instances.len();
    edit(root, |graph| {
        let done = graph["control"]["edges"][exit.0][exit.1]
            .as_str()?
            .to_owned();
        for edges in graph["control"]["edges"].as_object_mut()?.values_mut() {
            for next in edges.as_object_mut()?.values_mut() {
                if next == entry {
                    *next = json!(done);
                }
            }
        }
        for name in [scope, gate] {
            graph["control"]["nodes"].as_object_mut()?.remove(name)?;
            graph["control"]["edges"].as_object_mut()?.remove(name)?;
            graph["conditions"].as_object_mut()?.remove(name)?;
        }
        graph["loops"].as_object_mut()?.remove(scope)?;
        graph["input_bindings"]
            .as_object_mut()?
            .remove(&index.to_string())?;
        // A later instance would change its number.
        last.then(|| graph["instances"].as_array_mut()?.pop())??;
        Some(())
    })
}

/// A name that the merge can use: an existing local branch of the project.
pub(super) fn validate_target(project: &str, target: &str) -> Result<(), String> {
    use crate::workflows::neutral_api::refusal::DELIVERY_TARGET_INVALID;
    crate::git::validate_branch_name(target)
        .map_err(|error| format!("{DELIVERY_TARGET_INVALID}: {error}"))?;
    target_tip(Path::new(project), target)
        .map(|_| ())
        .map_err(|_| format!("{DELIVERY_TARGET_INVALID}: {target}"))
}

/// Only for the exact name: `rev-parse` also resolves `main~1`, and `Main` on a
/// case-insensitive disk, but the merge would then work on another branch.
pub(super) fn target_tip(project: &Path, target: &str) -> Result<String, String> {
    let name = format!("refs/heads/{target}");
    super::check::git_output(
        project,
        &["for-each-ref", "--format=%(objectname) %(refname)", &name],
    )?
    .lines()
    .filter_map(|line| line.split_once(' '))
    .find_map(|(commit, found)| (found == name).then(|| commit.to_owned()))
    .ok_or(format!("the local target branch {target} does not exist"))
}

fn is_merge(effect: &NeutralEffect) -> bool {
    is_step(&effect.invocation.descriptor.id, STEP)
}

/// Checked again immediately before each merge: a permission or a target branch
/// that the user changed during the run stops it.
pub(super) fn refusal(
    store: &RunStore,
    effect: &NeutralEffect,
) -> Result<Option<EffectObservation>, String> {
    if !is_merge(effect) {
        return Ok(None);
    }
    let run = store.neutral_run(&effect.key.fence.run)?;
    let publication = &run.request.publication;
    let reason = if !run
        .request
        .request_id
        .starts_with(plan_delivery::RUN_PREFIX)
    {
        "only a story delivery can merge into the target branch"
    } else if !super::neutral_api::delivery_is_published(
        &publication.project,
        &publication.id,
        publication.revision,
    )? {
        "the delivery workflow of this project changed after this run started. Start the story again with a new key"
    } else if run.initiating_session.is_some()
        && !crate::bots::list_at(&crate::db::path(crate::db::TUIC_DB), false)
            .map_err(|e| e.to_string())?
            .iter()
            .any(|bot| {
                bot.delivery_limits
                    .get(&publication.project)
                    .is_some_and(|limit| limit.pins(&publication.id, publication.revision))
            })
    {
        "the delivery permission for this project was withdrawn. The commit stays on its delivery branch"
    } else {
        return Ok(None);
    };
    Ok(Some(completed(effect, "refused", "", reason)))
}

fn completed(
    effect: &NeutralEffect,
    outcome: &str,
    commit: &str,
    diagnostic: &str,
) -> EffectObservation {
    EffectObservation {
        outcome: EffectOutcome::Completed {
            result: NeutralResult::Completed {
                outcome: outcome.into(),
                outputs: BTreeMap::from([
                    ("commit".into(), json!(commit)),
                    ("changed".into(), json!([])),
                    ("diagnostic".into(), json!(diagnostic)),
                    (
                        "retries".into(),
                        effect.invocation.inputs["retries"].clone(),
                    ),
                ]),
            },
        },
        stopped: true,
    }
}

/// `conclude` for a script that this process no longer waits for.
pub(super) async fn recover(
    store: &RunStore,
    adapter: super::neutral_script::ScriptAdapter,
    effect: NeutralEffect,
    unknown: EffectObservation,
) -> EffectObservation {
    if !is_merge(&effect) && !delivery_checkout::is_publication(&effect) {
        return unknown;
    }
    let (store, lost) = (store.clone(), unknown.clone());
    tokio::task::spawn_blocking(move || conclude(&store, &adapter, &effect, unknown))
        .await
        .unwrap_or(lost)
}

/// A merge or a publication can end without its result, for example when its script
/// is killed. The branch itself then shows whether Git moved it. That answer counts
/// only when the original script is proven stopped, and the step is never repeated.
pub(super) fn conclude(
    store: &RunStore,
    adapter: &super::neutral_script::ScriptAdapter,
    effect: &NeutralEffect,
    mut observation: EffectObservation,
) -> EffectObservation {
    let publication = delivery_checkout::is_publication(effect);
    if !is_merge(effect) && !publication {
        return observation;
    }
    // Only Unix can prove the stop without a recorded observation.
    if matches!(observation.outcome, EffectOutcome::Uncertain { .. })
        && (observation.stopped || (cfg!(unix) && adapter.original_stopped(effect).is_ok()))
    {
        let found = if publication {
            delivery_checkout::published_without_result(store, effect)
        } else {
            merged_without_result(store, effect)
        };
        match found {
            Ok(Some(known)) => observation = known,
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(source = "workflows", %error, "Delivery step without a result not checked")
            }
        }
    }
    record(store, effect, &mut observation);
    observation
}

fn merged_without_result(
    store: &RunStore,
    effect: &NeutralEffect,
) -> Result<Option<EffectObservation>, String> {
    let run = store.neutral_run(&effect.key.fence.run)?;
    let project = Path::new(&run.request.publication.project);
    let target = target(&run.closure).ok_or("target branch absent")?;
    let commit = effect.invocation.inputs["candidate"]["commit"]
        .as_str()
        .ok_or("merge candidate absent")?;
    let tip = target_tip(project, target)?;
    if super::check::git_output(project, &["merge-base", "--is-ancestor", commit, &tip]).is_err() {
        return Ok(None);
    }
    Ok(Some(completed(effect, "merged", commit, "")))
}

/// Write the merged commit in the story. The merge is already done, so a story
/// that cannot be written only adds a diagnostic to the step.
fn record(store: &RunStore, effect: &NeutralEffect, observation: &mut EffectObservation) {
    let EffectOutcome::Completed {
        result: NeutralResult::Completed { outcome, outputs },
    } = &mut observation.outcome
    else {
        return;
    };
    if !is_merge(effect) || outcome != "merged" {
        return;
    }
    let noted = (|| {
        let run = store.neutral_run(&effect.key.fence.run)?;
        let target = target(&run.closure).ok_or("target branch absent")?;
        let commit = outputs["commit"].as_str().ok_or("merged commit absent")?;
        let story = run.request.inputs["story"]["id"]
            .as_str()
            .ok_or("delivery story absent")?;
        let backend = crate::stories::story_backend_for(&run.request.publication.project)?;
        let text = format!("Merged commit {commit} into the local branch {target}.");
        let actor = crate::stories::StoryTransitionActor::Workflow {
            run_id: run.id.clone(),
        };
        // A recovered merge can have written its note before the result was lost.
        let noted = backend
            .list_notes(story)?
            .iter()
            .any(|note| note.text == text && note.actor == actor);
        if !noted {
            let revision = backend.get_story(story)?.revision;
            backend.add_note(story, revision, &text, actor, Vec::new())?;
        }
        Ok::<_, String>(())
    })();
    if let Err(error) = noted {
        tracing::warn!(source = "workflows", run = %effect.key.fence.run, %error, "Merged commit not recorded in the story");
        outputs.insert(
            "diagnostic".into(),
            json!(format!(
                "merged, but the story does not record the commit: {error}"
            )),
        );
    }
}

/// The candidate that a finished merge published, after any repeated check.
pub(super) fn merged_candidate(effect: &NeutralEffect) -> Option<&Value> {
    let merged = is_merge(effect)
        && matches!(
            effect.observation.as_ref().map(|seen| &seen.outcome),
            Some(EffectOutcome::Completed {
                result: NeutralResult::Completed { outcome, .. },
            }) if outcome == "merged"
        );
    merged.then(|| effect.invocation.inputs.get("candidate"))?
}
