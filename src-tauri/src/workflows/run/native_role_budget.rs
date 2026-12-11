//! A policy-bound role spends the same reviewer budget as the native review.
use super::{native_host::NativeBinding, neutral_effects::*, neutral_execution::NeutralResult};
use std::collections::BTreeMap;

pub(super) fn admit(
    bound: &NativeBinding,
    effect: &NeutralEffect,
) -> Result<Option<EffectObservation>, String> {
    if effect.invocation.descriptor.handler.name != super::native_agent::HANDLER
        || !effect.invocation.instance.config.contains_key("policy")
    {
        return Ok(None);
    }
    match super::native_review_policy::reserve(&bound.context, &bound.store, &effect.key) {
        Ok(_) => Ok(None),
        Err(reason) if reason == "independent reviewer admission budget exhausted" => {
            Ok(Some(EffectObservation {
                stopped: true,
                outcome: EffectOutcome::Completed {
                    result: NeutralResult::Completed {
                        outcome: "exhausted".into(),
                        outputs: BTreeMap::from([(
                            "report".into(),
                            serde_json::json!({
                                "effect":effect.key,"admission_exhausted":true
                            }),
                        )]),
                    },
                },
            }))
        }
        Err(reason) => Err(reason),
    }
}

/// Resolve the terminal budget marker only from its exact original role effect.
pub(super) fn exhausted(bound: &NativeBinding, effect: &NeutralEffect) -> Result<bool, String> {
    let value = &effect.invocation.inputs["report"];
    if value["admission_exhausted"] != true {
        return Ok(false);
    }
    let key: EffectKey =
        serde_json::from_value(value["effect"].clone()).map_err(|e| e.to_string())?;
    if key.fence.run != effect.key.fence.run {
        return Err("foreign exhausted role".into());
    }
    let run = bound.store.neutral_execution(&key.fence.run)?;
    let original = run.effect(&key)?;
    if original.invocation.descriptor.handler.name != super::native_agent::HANDLER
        || super::native_review_policy::policy(&original.invocation.instance)?
            != super::native_review_policy::policy(&effect.invocation.instance)?
        || !matches!(&original.observation,Some(EffectObservation{stopped:true,outcome:EffectOutcome::Completed{
            result:NeutralResult::Completed{outputs,..}
        }}) if outputs.get("report")==Some(value))
    {
        return Err("exhausted role marker differs from original observation".into());
    }
    let source = super::native_agent::source(&original.invocation)?;
    let state: crate::workflows::correction::CorrectionState =
        serde_json::from_value(effect.invocation.inputs["state"].clone())
            .map_err(|e| e.to_string())?;
    if effect.invocation.inputs["context"]["origin"].as_str() != Some(source.origin.as_str())
        || source.commit != state.artifact.head
        || source.tree != state.artifact.material_digest
        || source.generation != state.artifact.generation.to_string()
    {
        return Err("exhausted role source is stale".into());
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::{
        native_agent_test_support::role_run_custom,
        native_test_support::Fixture,
        neutral_execution::{NeutralExecution, NeutralStatus},
        neutral_execution_tests::step,
        neutral_runtime::{NeutralHost, NeutralInvocation},
    };
    use super::*;
    use crate::workflows::{neutral_control::ControlNode, review_policy::ReviewAdmissionPolicy};
    use serde_json::json;

    fn dispatched(f: &Fixture, run: &NeutralExecution) -> (NeutralExecution, NeutralEffect) {
        let (activity, attempt) = run.pending_invocations()[0];
        let invocation = NeutralInvocation {
            fence: attempt.fence.clone(),
            publication: run.publication.clone(),
            descriptor: run.descriptor(activity).unwrap().clone(),
            instance: {
                let mut instance = run.publication.definition.instances[activity].clone();
                instance.config = run
                    .descriptor(activity)
                    .unwrap()
                    .config
                    .resolve(&instance.config, "role config")
                    .unwrap();
                instance
            },
            inputs: attempt.inputs.clone(),
            subject: attempt.subject.clone(),
        };
        let preparation = f.host.prepare(&invocation).unwrap();
        let effect = NeutralEffect::prepare(invocation, preparation).unwrap();
        f.owner
            .neutral_effect_command(
                &run.run.id,
                EffectCommand::Prepare {
                    effect: Box::new(effect.clone()),
                },
            )
            .unwrap();
        let run = f
            .owner
            .neutral_effect_command(
                &run.run.id,
                EffectCommand::Dispatch {
                    key: effect.key.clone(),
                },
            )
            .unwrap();
        let effect = run.effect(&effect.key).unwrap().clone();
        (run, effect)
    }

    // Catches budget exhaustion taking the graph's ordinary complete route.
    #[test]
    fn exhausted_role_does_not_route_as_complete() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().into());
        let f = Fixture::new();
        let (_protocol, runtime) = super::super::neutral_model_adapter_tests::fixture("{}", false);
        let mut policy = ReviewAdmissionPolicy {
            scope: "role-budget".into(),
            evidence: Default::default(),
        };
        policy.evidence.max_reviews = 1;
        policy.evidence.max_repairs = 0;
        let run = role_run_custom(
            &f,
            "reviewer",
            &runtime,
            super::super::NativeCaller::Owner,
            None,
            |definition| {
                definition.instances[0]
                    .config
                    .insert("policy".into(), json!(policy));
                definition.instances.push(definition.instances[0].clone());
                definition
                    .input_bindings
                    .insert(1, definition.input_bindings[&0].clone());
                definition
                    .control
                    .nodes
                    .insert("second".into(), ControlNode::Activity { activity: 1 });
                definition.control.nodes.insert(
                    "budget".into(),
                    ControlNode::End {
                        outcome: "budget".into(),
                    },
                );
                definition.outcomes.insert("budget".into());
                definition
                    .control
                    .edges
                    .get_mut("work")
                    .unwrap()
                    .insert("complete".into(), "second".into());
                definition
                    .control
                    .edges
                    .get_mut("work")
                    .unwrap()
                    .insert("exhausted".into(), "budget".into());
                definition.control.edges.insert(
                    "second".into(),
                    [
                        ("complete".into(), "done".into()),
                        ("exhausted".into(), "budget".into()),
                    ]
                    .into(),
                );
            },
        );
        let (mut run, effect) = dispatched(&f, &run);
        let bound = f.host.binding(&effect.invocation).unwrap();
        assert!(admit(&bound, &effect).unwrap().is_none());
        run = f
            .owner
            .neutral_effect_command(
                &run.run.id,
                EffectCommand::Observe {
                    key: effect.key,
                    observation: EffectObservation {
                        stopped: true,
                        outcome: EffectOutcome::Completed {
                            result: NeutralResult::Completed {
                                outcome: "complete".into(),
                                outputs: [("report".into(), json!({"review":"first"}))].into(),
                            },
                        },
                    },
                },
            )
            .unwrap();
        for n in 0..5 {
            if !run.pending_invocations().is_empty() {
                break;
            }
            run = step(
                &f.owner,
                &run,
                &format!("second-role-{n}"),
                super::super::store::now_ms(),
            );
        }
        let (mut run, effect) = dispatched(&f, &run);
        let observation = admit(&bound, &effect)
            .unwrap()
            .expect("second role exceeds one-review budget");
        assert!(
            matches!(&observation.outcome, EffectOutcome::Completed { result:NeutralResult::Completed { outcome,.. } } if outcome=="exhausted")
        );
        run = f
            .owner
            .neutral_effect_command(
                &run.run.id,
                EffectCommand::Observe {
                    key: effect.key,
                    observation,
                },
            )
            .unwrap();
        for n in 0..5 {
            if run.status != NeutralStatus::Running {
                break;
            }
            run = step(
                &f.owner,
                &run,
                &format!("finish-role-{n}"),
                super::super::store::now_ms(),
            );
        }
        assert_eq!(
            run.status,
            NeutralStatus::Completed {
                outcome: "budget".into()
            }
        );
    }

    // Catches old pinned definitions failing as a generic fault, or an open
    // run silently accepting the changed worker/role outcome contract.
    #[tokio::test]
    async fn obsolete_worker_and_role_contracts_require_republication() {
        use crate::workflows::{
            WorkflowStore, catalog::WorkflowCatalog, neutral_host::NeutralCatalogHost,
        };
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().into());
        let f = Fixture::new();
        let (_protocol, runtime) = super::super::neutral_model_adapter_tests::fixture("{}", false);
        let run = role_run_custom(
            &f,
            "reviewer",
            &runtime,
            super::super::NativeCaller::Owner,
            None,
            |_| {},
        );
        let mut old = run.descriptor(0).unwrap().clone();
        old.outcomes.remove("exhausted");
        let mut old_catalog = WorkflowCatalog::new();
        old_catalog.register(old.clone()).unwrap();
        let handlers = [old.handler.clone()].into();
        let mut definition = run.publication.definition.clone();
        definition
            .control
            .edges
            .get_mut("work")
            .unwrap()
            .remove("exhausted");
        let workflows = WorkflowStore::open_at(&f.dir.path().join("old-role.sqlite3")).unwrap();
        let publication = workflows
            .publish_test_workflow(
                &run.publication.project,
                "old-role-contract",
                0,
                definition,
                &old_catalog,
                &handlers,
            )
            .unwrap();
        let catalog = f.host.catalog(&run.publication.project).unwrap();
        let error = workflows
            .get_neutral_publication(
                &publication.project,
                &publication.id,
                publication.revision,
                &catalog,
                &handlers,
            )
            .unwrap_err();
        assert_eq!(
            crate::workflows::neutral_api::refusal::classify(&error),
            Some(crate::workflows::neutral_api::refusal::Refusal::Conflict)
        );
        assert!(
            error.contains("old-role-contract@1") && error.contains("republish"),
            "{error}"
        );
        let mut request = run.run.request.clone();
        request.publication.id = publication.id;
        request.publication.revision = publication.revision;
        request.request_id = "old-contract-run".into();
        let retained = f
            .owner
            .start_neutral(&workflows, &request, &old_catalog, &handlers)
            .unwrap();
        f.host
            .bind_run(&f.owner.store, &retained.id, f.context.clone())
            .unwrap();
        let retained = f.owner.store.neutral_execution(&retained.id).unwrap();
        let retained = step(
            &f.owner,
            &retained,
            "old-enter",
            super::super::store::now_ms(),
        );
        let retained = step(
            &f.owner,
            &retained,
            "old-activation",
            super::super::store::now_ms(),
        );
        let invocation = super::super::native_agent_test_support::invocation(&retained);
        let error = f.host.prepare(&invocation).unwrap_err();
        assert!(
            error.starts_with("conflict:")
                && error.contains("old-role-contract@1")
                && error.contains("republish")
        );
        let mut invocation = invocation;
        let mut worker = crate::workflows::native_operation_catalog()
            .unwrap()
            .descriptors()
            .find(|descriptor| descriptor.handler.name == super::super::native_worker::HANDLER)
            .unwrap()
            .clone();
        for outcome in ["needs_input", "agent_error", "lost"] {
            worker.outcomes.remove(outcome);
        }
        invocation.descriptor = worker;
        assert!(
            f.host
                .prepare(&invocation)
                .unwrap_err()
                .contains("republish")
        );
    }
}
