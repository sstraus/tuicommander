//! Target choices for the existing Automations editor; execution stays in its dispatcher.
use super::model::AutomationTarget;
use serde::Serialize;

#[derive(Serialize)]
pub(crate) struct TargetChoice {
    pub key: String,
    pub label: String,
    pub target: AutomationTarget,
    pub repository: Option<String>,
}

pub(crate) fn list() -> Result<Vec<TargetChoice>, String> {
    let mut choices = vec![TargetChoice {
        key: "agent".into(),
        label: "Agent".into(),
        target: AutomationTarget::Agent,
        repository: None,
    }];
    for bot in crate::bots::list_at(&crate::db::path(crate::db::TUIC_DB), false)
        .map_err(|error| format!("{error:?}"))?
    {
        choices.push(TargetChoice {
            key: bot.id.clone(),
            label: format!("Bot › {}", bot.definition.name),
            target: AutomationTarget::Bot { id: bot.id },
            repository: None,
        });
    }
    let store = crate::workflows::WorkflowStore::open()?;
    for project in crate::config::local_repository_paths() {
        for (name, publication) in store.latest_automation_publications(&project)? {
            choices.push(TargetChoice {
                key: format!(
                    "workflow:{}:{}:{}",
                    publication.project, publication.id, publication.revision
                ),
                label: format!("Workflow › {name} · {project}"),
                repository: Some(project.clone()),
                target: AutomationTarget::Workflow {
                    publication,
                    inputs: Default::default(),
                    subject: None,
                },
            });
        }
    }
    Ok(choices)
}

use super::{
    completion::Observation,
    dispatcher::LaunchRequest,
    run::{RunStatus, TargetBinding},
};
use crate::{
    state::AppState,
    workflows::{
        NeutralStatus, RunStore,
        neutral_api::model::{NeutralAction, NeutralReply},
    },
};
use std::sync::Arc;

pub(crate) async fn launch(
    state: &Arc<AppState>,
    request: &LaunchRequest,
) -> Result<TargetBinding, String> {
    match &request.target {
        AutomationTarget::Agent => Err("Agent target uses the managed launch service".into()),
        AutomationTarget::Bot { id } => {
            let (live, turn_id) = crate::bots::runtime::BotRuntime::submit_bound(
                state,
                id.clone(),
                request.prompt.clone(),
            )
            .await
            .map_err(|error| format!("{error:?}"))?;
            Ok(TargetBinding::Bot {
                bot_id: id.clone(),
                connection_id: live.connection_id,
                session_id: live.session_id,
                turn_id,
            })
        }
        AutomationTarget::Workflow {
            publication,
            inputs,
            subject,
        } => {
            let state = state.clone();
            let project = publication.project.clone();
            let start = crate::workflows::neutral::NeutralStartRequest {
                handoff: Default::default(),
                publication: publication.clone(),
                request_id: format!("automation:{}", request.run_id),
                inputs: inputs.clone(),
                subject: subject.clone(),
                limits: crate::workflows::neutral::NeutralLimits {
                    max_activations: 100,
                    max_concurrency: 4,
                    max_duration_ms: request.max_duration_secs.saturating_mul(1000),
                    effect_quotas: Default::default(),
                },
            };
            tokio::task::spawn_blocking(move || {
                let reply = crate::workflows::neutral_api::neutral_action(
                    &state,
                    &project,
                    NeutralAction::Start { request: start },
                    Some(crate::workflows::NativeCaller::Owner),
                )?;
                let NeutralReply::Inspection(view) = reply else {
                    return Err("Workflow start returned no inspection".into());
                };
                let run_id = view["snapshot"]["run"]["id"]
                    .as_str()
                    .ok_or("Workflow start returned no run id")?;
                Ok(TargetBinding::Workflow {
                    project,
                    run_id: run_id.into(),
                })
            })
            .await
            .map_err(|error| error.to_string())?
        }
    }
}

/// The exact native binding supplies completion, never a later turn on the same bot.
pub(crate) fn observe(state: &Arc<AppState>, binding: &TargetBinding) -> Observation {
    let status = match binding {
        TargetBinding::Bot { bot_id, connection_id, session_id, turn_id } => {
            let retained = match crate::bots::history::settled_turn_at(&crate::db::path(crate::db::TUIC_DB), bot_id, *connection_id, *turn_id) {
                Ok(event) => event,
                Err(error) => {
                    tracing::warn!(source="automations",%bot_id,error=%error,"Cannot read bot completion evidence");
                    return Observation { live: true, ..Default::default() };
                }
            };
            if let Some(event) = retained {
                return Observation { native_status: Some(match event {
                    crate::acp::AcpClientEvent::TurnSettled { stop_reason: agent_client_protocol::v2::schema::StopReason::EndTurn, .. } => RunStatus::Completed,
                    _ => RunStatus::Failed,
                }), ..Default::default() };
            }
            state.acp.snapshot(*connection_id).ok()
            .and_then(|snapshot| snapshot.attachments.into_iter().find(|attachment| attachment.session_id.to_string() == *session_id))
            .and_then(|attachment| {
                let turn = attachment.active_turn.as_ref().filter(|turn| turn.turn_id == *turn_id)?;
                Some(match turn.state {
                    crate::acp::AcpTurnState::Settled => {
                        if turn.stop_reason == Some(agent_client_protocol::v2::schema::StopReason::EndTurn) { RunStatus::Completed } else { RunStatus::Failed }
                    }
                    _ if !attachment.pending_permission_ids.is_empty() || !attachment.pending_elicitation_ids.is_empty() => RunStatus::NeedsYou,
                    _ => RunStatus::Running,
                })
            }).unwrap_or(RunStatus::Unknown)
        },
        TargetBinding::Workflow { run_id, .. } => match RunStore::open().and_then(|store| {
            let run = store.neutral_execution(run_id)?;
            Ok(match run.status {
                NeutralStatus::Completed { .. } => RunStatus::Completed,
                NeutralStatus::Failed { .. } | NeutralStatus::Limited { .. } => RunStatus::Failed,
                NeutralStatus::Expired => RunStatus::TimedOut,
                NeutralStatus::Cancelled => RunStatus::Interrupted,
                NeutralStatus::Running => {
                    if store.attention_items()?.iter().any(|item| matches!(&item.target,
                        Some(crate::boss_attention::AttentionTarget::Workflow { run_id: id }) if id.as_str() == run_id.as_str())) {
                        RunStatus::NeedsYou
                    } else { RunStatus::Running }
                }
            })
        }) { Ok(status) => status, Err(error) => {
            tracing::warn!(source="automations",%run_id,%error,"Cannot read workflow completion evidence");
            return Observation { live: true, ..Default::default() };
        } },
    };
    Observation {
        native_status: Some(status),
        ..Default::default()
    }
}

/// Called from the existing blocking completion/API boundary.
pub(crate) fn stop(state: &Arc<AppState>, binding: &TargetBinding) -> Result<(), String> {
    match binding {
        TargetBinding::Bot {
            connection_id,
            session_id,
            turn_id,
            ..
        } => {
            // Lost and settled bindings have nothing left to cancel; never stop a replacement turn.
            if !matches!(
                observe(state, binding).native_status,
                Some(RunStatus::Running | RunStatus::NeedsYou)
            ) {
                return Ok(());
            }
            tokio::runtime::Handle::current()
                .block_on(state.acp.cancel_turn(
                    *connection_id,
                    session_id.clone().into(),
                    *turn_id,
                ))
                .map_err(|error| format!("{error:?}"))
        }
        TargetBinding::Workflow { project, run_id } => {
            let run = RunStore::open()?.neutral_execution(run_id)?;
            if run.status != NeutralStatus::Running {
                return Ok(());
            }
            crate::workflows::neutral_api::neutral_action(
                state,
                project,
                NeutralAction::Cancel {
                    run_id: run_id.clone(),
                    command_id: format!("automation-cancel:{run_id}"),
                    expected_sequence: run.sequence,
                },
                Some(crate::workflows::NativeCaller::Owner),
            )
            .map(|_| ())
        }
    }
}

#[cfg(test)]
mod completion_evidence_tests {
    use super::*;

    // Catches a failed durable read becoming a terminal Unknown when no live binding remains.
    #[test]
    fn unreadable_bot_history_keeps_completion_inconclusive() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().to_owned());
        let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
            root.path(),
        ));
        let path = root.path().join(crate::db::TUIC_DB);
        crate::bots::list_at(&path, false).unwrap();
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute("DROP TABLE bot_history", [])
            .unwrap();
        let observed = observe(
            &state,
            &TargetBinding::Bot {
                bot_id: "missing-bot".into(),
                connection_id: crate::acp::AcpConnectionId::new(),
                session_id: "lost-session".into(),
                turn_id: crate::acp::AcpTurnId::new(),
            },
        );
        assert_eq!((observed.native_status, observed.live), (None, true));
    }
}
