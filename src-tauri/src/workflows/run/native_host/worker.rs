use super::super::native_worker::{self, Action, Request};
use super::super::neutral_execution::NeutralStatus;
use super::*;
use crate::launch_service::transaction as launch_transaction;

impl NativeHost {
    pub(super) fn worker_stop(&self, effect: NeutralEffect) -> ObservationFuture {
        let owner = self.state.clone();
        Box::pin(async move {
            if !effect.dispatched {
                return Err("worker stop requires a dispatched effect".into());
            }
            let state = owner.upgrade().ok_or("worker daemon unavailable")?;
            native_worker::stop_attempt(&state, &effect.invocation).await
        })
    }

    pub(super) fn worker(&self, effect: NeutralEffect, action: Action) -> ObservationFuture {
        let owner = self.state.clone();
        let bound = self.binding(&effect.invocation);
        Box::pin(async move {
            let now = super::super::store::now_ms();
            // Only launch needs current caller/workspace authority. Cleanup is
            // scoped to the immutable launch key even if that binding disappeared.
            let state = owner.upgrade().ok_or("worker daemon unavailable")?;
            let request = Request::parse(&effect.invocation.inputs)?;
            if matches!(action, Action::Launch) {
                let bound = bound?;
                bound
                    .context
                    .current(Some(crate::agent_capabilities::Capability::Operator))?;
                let execution = bound.store.neutral_execution(&effect.key.fence.run)?;
                if execution.status != NeutralStatus::Running
                    || now >= execution.deadline_ms
                    || !effect.dispatched
                    || execution.effect(&effect.key)? != &effect
                {
                    return Err("worker launch requires the exact live dispatched attempt".into());
                }
                if let Some(runtime) = &request.runtime {
                    runtime.refuse_worker_start()?;
                }
                let workspace = request.workspace(bound.context.workspace_path())?;
                let prompt = execution
                    .run
                    .request
                    .handoff
                    .prompt(&request.prompt, None)?;
                if let Some(allocation) = super::super::native_fanout::allocation_for(
                    &bound.store,
                    &effect.key.fence.run,
                    &workspace,
                )? {
                    if allocation.released || !request.stop_on_report {
                        return Err("run-owned fan-out workers require an unreleased checkout and stop_on_report".into());
                    }
                    for previous in execution.effects.values().filter(|previous| {
                        previous.key != effect.key
                            && super::super::native_worker::owns(previous)
                            && previous.dispatched
                    }) {
                        let previous_request = Request::parse(&previous.invocation.inputs)?;
                        if previous_request.workspace_id != workspace {
                            continue;
                        }
                        if previous.observation.as_ref().is_none_or(|o| !o.stopped) {
                            return Err("owning worker still holds its checkout; correction requires stop proof".into());
                        }
                        launch_transaction::stop_worker(
                            &state,
                            &effect.key.fence.run,
                            &previous.key.digest,
                        )
                        .await?
                        .ok_or("previous owning worker process-exit proof absent")?;
                    }
                }
                launch_transaction::launch_worker(
                    &state,
                    &effect.key.digest,
                    launch_transaction::WorkerRun {
                        id: effect.key.fence.run.clone(),
                        project: execution.publication.project.clone(),
                    },
                    &request.profile,
                    &workspace,
                    &request.name,
                    &prompt,
                )
                .await?;
            }
            native_worker::observe(&state, &effect, &request, action, now).await
        })
    }
}
