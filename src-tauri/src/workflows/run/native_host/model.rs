use super::super::neutral_effects::{EffectObservation, EffectOutcome};
use super::super::neutral_model_adapter::ModelRun;
use super::*;

impl NativeHost {
    pub(super) fn cancel_model(&self, effect: NeutralEffect) -> ObservationFuture {
        let binding = self.binding(&effect.invocation);
        let state = self.state.upgrade();
        Box::pin(async move {
            let bound = binding?;
            let state = state.ok_or("native provider owner unavailable")?;
            let run = bound.store.neutral_execution(&effect.key.fence.run)?;
            let original = run.effect(&effect.key)?;
            if !original.cancel_started
                || original.invocation != effect.invocation
                || original.model_session != effect.model_session
            {
                return Err("model cancellation differs from its original bound effect".into());
            }
            let Some(session) = original.model_session.as_ref() else {
                let owner = state.workflow_runtime.neutral_owner()?;
                if !owner.withdraw_model_launch(&effect.key) {
                    return Err("model cancellation has no bound transport stop evidence".into());
                }
                return Ok(EffectObservation {
                    outcome: EffectOutcome::Completed {
                        result: super::super::neutral_execution::NeutralResult::Failed {
                            diagnostic: "model activity cancelled before its transport launched"
                                .into(),
                        },
                    },
                    stopped: true,
                });
            };
            super::super::neutral_model_adapter::stop_model_transport(&state.acp, session).await?;
            Ok(EffectObservation {
                outcome: EffectOutcome::Completed {
                    result: super::super::neutral_execution::NeutralResult::Failed {
                        diagnostic: "model activity cancelled; original ACP transport stopped"
                            .into(),
                    },
                },
                stopped: true,
            })
        })
    }

    pub(super) fn reconcile_model(&self, effect: NeutralEffect) -> ObservationFuture {
        if effect.model_session.is_none() {
            // The session binds before the prompt: nothing was sent, so there is
            // nothing to continue. Keep the original diagnostic for the operator.
            let observation = effect
                .observation
                .clone()
                .filter(|o| matches!(o.outcome, EffectOutcome::Uncertain { .. }))
                .unwrap_or(EffectObservation {
                    outcome: EffectOutcome::Uncertain {
                        diagnostic: "model request ended before its session was bound".into(),
                    },
                    stopped: false,
                });
            return Box::pin(async move { Ok(observation) });
        }
        let binding = self.binding(&effect.invocation);
        let preparation = self.prepare(&effect.invocation);
        Box::pin(async move {
            let bound = binding?;
            if preparation? != effect.preparation {
                return Err("model continuation current preparation differs".into());
            }
            let state = bound
                .context
                .current(Some(crate::agent_capabilities::Capability::Operator))?;
            let runtime = crate::acp_commands::ego_config(&state).map_err(|e| e.message)?;
            let owner = state.workflow_runtime.neutral_owner()?;
            let output = owner
                .resume_model_activity(
                    &state.acp,
                    &effect,
                    &runtime,
                    bound.context.workspace_path().into(),
                    &state.workflow_runtime.factory_credentials,
                )
                .await?;
            Self::model_observation(&bound, &effect, output)
        })
    }
}

impl NativeHost {
    pub(super) fn invoke_model(
        &self,
        effect: NeutralEffect,
        prepared: Result<(NativeBinding, Arc<AppState>), String>,
    ) -> ObservationFuture {
        // Registered at dispatch, before the task runs: a cancel that aborts the
        // task before its launch gate can then prove that nothing launched.
        if let Ok((_, state)) = &prepared
            && let Ok(owner) = state.workflow_runtime.neutral_owner()
        {
            owner.model_launch_pending(&effect.key);
        }
        Box::pin(async move {
            let (bound, state) = prepared?;
            bound
                .context
                .current(Some(crate::agent_capabilities::Capability::Operator))?;
            if let Some(exhausted) = super::super::native_role_budget::admit(&bound, &effect)? {
                return Ok(exhausted);
            }
            let runtime = crate::acp_commands::ego_config(&state).map_err(|e| e.message)?;
            let owner = state.workflow_runtime.neutral_owner()?;
            if effect.invocation.descriptor.handler.name == super::super::native_agent::HANDLER {
                let source = super::super::native_agent::source(&effect.invocation)?;
                bound
                    .context
                    .require_artifact(&source.commit, &source.tree)?;
            }
            let run = owner
                .run_model_activity(
                    &state.acp,
                    &effect,
                    &runtime,
                    bound.context.workspace_path().into(),
                    &state.workflow_runtime.factory_credentials,
                )
                .await;
            // An error keeps the stage for the cancel that settles the run.
            if run.is_ok() {
                owner.finish_model_launch(&effect.key);
            }
            match run? {
                ModelRun::Output(output) => Self::model_observation(&bound, &effect, output),
                ModelRun::NotLaunched { diagnostic } => Ok(EffectObservation {
                    outcome: EffectOutcome::Completed {
                        result: super::super::neutral_execution::NeutralResult::Failed {
                            diagnostic: format!("model not launched: {diagnostic}"),
                        },
                    },
                    stopped: true,
                }),
            }
        })
    }
}

impl NativeHost {
    /// Both fresh and recovered turns return the same source-bound role report.
    pub(in crate::workflows::run) fn model_observation(
        bound: &NativeBinding,
        effect: &NeutralEffect,
        output: BTreeMap<String, Value>,
    ) -> Result<super::super::neutral_effects::EffectObservation, String> {
        let role = effect.invocation.descriptor.handler.name == super::super::native_agent::HANDLER;
        let output = if role {
            super::super::native_agent::report(bound, effect, output)?
        } else {
            serde_json::to_value(output).map_err(|e| e.to_string())?
        };
        Ok(super::super::neutral_http::completed(BTreeMap::from([(
            if role { "report" } else { "result" }.into(),
            output,
        )])))
    }
}
