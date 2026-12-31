use super::*;
use crate::state::AppState;
use std::sync::Arc;

pub(crate) struct NativeEffects(pub Arc<AppState>);

fn destination(path: &str) -> Result<String, String> {
    let path = Path::new(path)
        .canonicalize_verbatim()
        .map_err(|e| format!("resolve automation destination: {e}"))?;
    if !path.is_dir() || crate::git::resolve_git_dir(&path).is_none() {
        return Err("Automation destination is not a Git workspace".into());
    }
    Ok(path.to_string_lossy().into_owned())
}

impl DispatchEffects for NativeEffects {
    fn validate_run_config(&self, definition: &AutomationDefinition) -> Result<(), String> {
        if definition.target.is_agent() {
            crate::config::load_agents_config().require_named_run_config(&definition.run_config)?;
        }
        Ok(())
    }

    async fn workspace(
        &self,
        definition: &AutomationDefinition,
        id: &str,
    ) -> Result<ResolvedWorkspace, String> {
        let repository = destination(&definition.repository)?;
        match &definition.workspace {
            Workspace::Existing => Ok(ResolvedWorkspace {
                path: repository,
                id: None,
            }),
            Workspace::NewPerRun { base_branch } => {
                let workspace = crate::launch_service::workspace::create_daemon_worktree(
                    &self.0,
                    &repository,
                    &format!("automation/{id}"),
                    Some(base_branch),
                )
                .await?;
                Ok(ResolvedWorkspace {
                    path: destination(&workspace.path)?,
                    id: Some(workspace.id),
                })
            }
        }
    }

    async fn launch(&self, request: LaunchRequest) -> Result<LaunchBinding, String> {
        if !request.target.is_agent() {
            let binding = super::super::targets::launch(&self.0, &request).await?;
            return Ok(LaunchBinding {
                target_binding: Some(binding),
                session_id: String::new(),
                task_id: String::new(),
            });
        }
        let state = self.0.clone();
        tokio::task::spawn_blocking(move || {
            if destination(&request.workspace)? != request.workspace {
                return Err("Automation destination changed before launch".into());
            }
            let spawned = crate::launch_service::managed::launch_named(
                &state,
                &request.run_config,
                &format!("Automation {} ({})", request.name, request.run_id),
                &request.prompt,
                &request.workspace,
                &request.run_id,
            )?;
            let session = spawned["session_id"]
                .as_str()
                .ok_or("Managed launch returned no session id; not retried")?;
            let Some(task) = spawned["task_id"].as_str() else {
                crate::launch_service::managed::stop(&state, session)?;
                return Err("Managed launch returned no task id; owned child stopped".into());
            };
            Ok(LaunchBinding {
                target_binding: None,
                session_id: session.into(),
                task_id: task.into(),
            })
        })
        .await
        .map_err(|e| format!("Automation launch task: {e}"))?
    }

    fn publish(&self, run: &AutomationRun) {
        use crate::automations::completion::CompletionEffects;
        crate::automations::completion::NativeCompletion(&self.0).publish(run);
    }

    async fn stop(&self, binding: &LaunchBinding) -> Result<(), String> {
        if let Some(target) = &binding.target_binding {
            let state = self.0.clone();
            let target = target.clone();
            return tokio::task::spawn_blocking(move || {
                super::super::targets::stop(&state, &target)
            })
            .await
            .map_err(|error| error.to_string())?;
        }
        crate::launch_service::managed::stop(&self.0, &binding.session_id)
    }
}
