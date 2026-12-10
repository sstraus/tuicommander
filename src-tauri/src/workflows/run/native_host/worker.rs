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
                let workspace = request.workspace(bound.context.workspace_path())?;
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
                    &request.prompt,
                )
                .await?;
            }
            native_worker::observe(&state, &effect, &request, action, now).await
        })
    }
}
