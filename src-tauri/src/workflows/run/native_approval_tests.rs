//! Declined and author-timed questions route without dispatch.
use super::native_test_support::Fixture;
use super::neutral_runtime::NeutralHost;
use crate::workflows::neutral_host::NeutralCatalogHost;
use serde_json::json;

// Catches a declined inbox approval failing the run, an author timeout waiting
// until the run deadline, or a missing timeout silently opting into expiration.
#[test]
fn native_approval_routes_decline_and_expiration_without_auto_approval() {
    use super::neutral::{NeutralLimits, NeutralStartRequest};
    use super::neutral_effects::{EffectCommand, NeutralEffect};
    use super::neutral_execution::{NeutralExecutionCommand, NeutralStatus};
    use super::neutral_execution_tests::step;
    use crate::workflows::catalog::{ActivityInstance, ObjectSchema};
    use crate::workflows::neutral_control::{ControlGraph, ControlNode};
    use crate::workflows::neutral_publication::PublicationRef;
    use std::collections::{BTreeMap, BTreeSet};
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let f = Fixture::new();
    for (outcome, timeout) in [
        ("declined", Some(1000)),
        ("expired", Some(1000)),
        ("waiting", None),
    ] {
        let (_, _, template, _) = super::neutral_execution_tests::fixture(20, false);
        let mut definition = template.publication.definition.clone();
        let project = f.context.workspace_path().to_string_lossy().into_owned();
        let catalog = f.host.catalog(&project).unwrap();
        let descriptor = super::native_approval::descriptor();
        definition.inputs = ObjectSchema::default();
        definition.subject = None;
        definition.outputs = ObjectSchema::default();
        definition.output_bindings.clear();
        definition.input_bindings.clear();
        definition.instances = vec![ActivityInstance {
            descriptor: descriptor.id.clone(),
            execution_policy: "local".into(),
            config: timeout
                .map(|ms| BTreeMap::from([("timeout_ms".into(), json!(ms))]))
                .unwrap_or_default(),
        }];
        definition.input_bindings.insert(
            0,
            BTreeMap::from([(
                "text".into(),
                crate::workflows::data_binding::DataSource::Constant {
                    value: json!("Continue?"),
                },
            )]),
        );
        definition.conditions.clear();
        definition.collections.clear();
        definition.forks.clear();
        definition.loops.clear();
        definition.outcomes =
            BTreeSet::from(["complete".into(), "declined".into(), "expired".into()]);
        let mut nodes = BTreeMap::from([
            ("start".into(), ControlNode::Start),
            ("work".into(), ControlNode::Activity { activity: 0 }),
        ]);
        for name in ["complete", "declined", "expired"] {
            nodes.insert(
                name.into(),
                ControlNode::End {
                    outcome: name.into(),
                },
            );
        }
        definition.control = ControlGraph {
            nodes,
            edges: BTreeMap::from([
                (
                    "start".into(),
                    BTreeMap::from([("next".into(), "work".into())]),
                ),
                (
                    "work".into(),
                    BTreeMap::from([
                        ("complete".into(), "complete".into()),
                        ("declined".into(), "declined".into()),
                        ("expired".into(), "expired".into()),
                    ]),
                ),
            ]),
        };
        let workflows = crate::workflows::WorkflowStore::open_at(
            &f.dir.path().join(format!("approval-{outcome}.sqlite3")),
        )
        .unwrap();
        let publication = super::native_test_support::publish_native_fixture(
            &workflows,
            f.host.as_ref(),
            &catalog,
            &project,
            "approval",
            0,
            definition,
        )
        .unwrap();
        let run = f
            .owner
            .start_neutral(
                &workflows,
                &NeutralStartRequest {
                    handoff: Default::default(),
                    publication: PublicationRef {
                        project: project.clone(),
                        id: publication.id,
                        revision: publication.revision,
                    },
                    request_id: outcome.into(),
                    inputs: BTreeMap::new(),
                    subject: None,
                    limits: NeutralLimits {
                        max_activations: 20,
                        max_concurrency: 1,
                        max_duration_ms: 60_000,
                        effect_quotas: Default::default(),
                    },
                },
                &catalog,
                &f.host.registry().available_handlers(),
            )
            .unwrap();
        f.host
            .bind_run(&f.owner.store, &run.id, f.context.clone())
            .unwrap();
        let at = super::store::now_ms();
        let run = f.owner.store.neutral_execution(&run.id).unwrap();
        let run = step(&f.owner, &run, "enter", at);
        let run = step(&f.owner, &run, "prepare", at);
        let invocation = super::native_agent_test_support::invocation(&run);
        let preparation = f.host.prepare(&invocation).unwrap();
        let deadline = preparation.approval.as_ref().unwrap().deadline_ms;
        if timeout.is_some() {
            assert!(deadline < run.deadline_ms);
        } else {
            assert_eq!(deadline, run.deadline_ms);
        }
        let effect = NeutralEffect::prepare(invocation, preparation).unwrap();
        let key = effect.key.clone();
        let run = f
            .owner
            .neutral_command_at(
                &run.run.id,
                "question",
                run.sequence,
                NeutralExecutionCommand::Effect {
                    command: EffectCommand::Prepare {
                        effect: Box::new(effect),
                    },
                },
                at,
            )
            .unwrap();
        let command = if outcome == "declined" {
            EffectCommand::Answer {
                key,
                revision: 1,
                approved: false,
            }
        } else {
            EffectCommand::ExpireQuestion { key }
        };
        let when = if outcome == "declined" {
            at
        } else {
            deadline.min(at + 2000)
        };
        let next = f.owner.neutral_command_at(
            &run.run.id,
            "answer",
            run.sequence,
            NeutralExecutionCommand::Effect { command },
            when,
        );
        if outcome == "waiting" {
            assert!(next.is_err());
            continue;
        }
        let next = next.unwrap();
        let next = step(&f.owner, &next, "route", when);
        let next = step(&f.owner, &next, "finish", when);
        assert!(
            matches!(next.status,NeutralStatus::Completed { ref outcome, .. } if outcome == if timeout.is_some() && when == deadline { "expired" } else { "declined" })
        );
        assert!(!next.effects.values().any(|e| e.dispatched));
    }
}
