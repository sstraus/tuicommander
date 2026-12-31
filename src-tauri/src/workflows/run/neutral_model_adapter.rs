//! Exact ACP requests; interrupted turns continue only as explicit new prompts.
use super::factory_credentials::FactoryCredentials;
use super::neutral_effects::{EffectCommand, EffectKey, NeutralEffect};
use super::neutral_model_request::ModelRequest;
use super::neutral_model_tools::ModelSession;
use super::runtime::RuntimeOwner;
use crate::acp::oneshot::{Refusal, Step, TurnCollector};
use crate::acp::schema as acp;
use crate::acp::{
    AcpClientEvent, AcpClientManager, AcpConnectRequest, AcpSessionAuthority, EgoAcpConfig,
    INITIALIZE_TIMEOUT, McpBridgeHost,
};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};

const CANCEL_DISPATCH_TIMEOUT: Duration = Duration::from_secs(1);
const CANCEL_TURN_GRACE: Duration = Duration::from_secs(1);
const CANCEL_TRANSPORT_TIMEOUT: Duration = Duration::from_secs(5);
/// The observer must outlive every shutdown stage, including scheduling slack.
pub(super) const CANCEL_OBSERVATION_TIMEOUT: Duration = CANCEL_DISPATCH_TIMEOUT
    .saturating_add(CANCEL_TURN_GRACE)
    .saturating_add(CANCEL_TRANSPORT_TIMEOUT)
    .saturating_add(Duration::from_secs(1));

impl RuntimeOwner {
    /// The installed backend supplies the runtime, workspace and scoped host.
    /// This entry has no argv, PTY, fallback model, provider retry or broad MCP.
    pub(super) async fn run_model_activity(
        self: &Arc<Self>,
        manager: &AcpClientManager,
        effect: &NeutralEffect,
        runtime: &EgoAcpConfig,
        root: PathBuf,
        credentials: &FactoryCredentials,
    ) -> Result<ModelRun, String> {
        let mut request = model_request(effect)?;
        let run = self.store.neutral_run(&effect.key.fence.run)?;
        request.instructions = run.request.handoff.prompt(&request.instructions, None)?;
        request.validate(runtime)?;
        if effect.model_session.is_some()
            || effect.tool.is_some()
            || !effect.dispatched
            || effect.preparation.model_tools.is_none()
        {
            return Err(
                "model requires a fresh dispatched parent with retained tool policy".into(),
            );
        }
        let host = super::neutral_model_mcp::ModelMcpHost::new(self, effect.key.clone())?;
        run_model_request(
            manager,
            &request,
            runtime,
            root,
            Some((credentials, self, &effect.key.fence.run)),
            || self.admit_model_launch(&effect.key),
            host,
            |session| {
                self.neutral_effect_command(
                    &effect.key.fence.run,
                    EffectCommand::BindModel {
                        key: effect.key.clone(),
                        session,
                    },
                )
                .map(|_| ())
            },
        )
        .await
    }
}

/// A cancel settles an unbound model effect only while its invoke in this
/// process has not passed the launch gate; the gate and the cancel share a lock.
impl RuntimeOwner {
    pub(super) fn model_launch_pending(&self, key: &EffectKey) {
        self.model_launches.lock().insert(key.digest.clone(), false);
    }

    fn admit_model_launch(&self, key: &EffectKey) -> bool {
        self.model_launches
            .lock()
            .get_mut(&key.digest)
            .map(|launched| *launched = true)
            .is_some()
    }

    /// True only when the invoke never reached the transport launch.
    pub(super) fn withdraw_model_launch(&self, key: &EffectKey) -> bool {
        self.model_launches.lock().remove(&key.digest) == Some(false)
    }

    pub(super) fn finish_model_launch(&self, key: &EffectKey) {
        self.model_launches.lock().remove(&key.digest);
    }
}

impl RuntimeOwner {
    async fn model_connection_env(
        &self,
        credentials: &FactoryCredentials,
        run: &str,
        model: &str,
    ) -> Result<Option<BTreeMap<String, String>>, String> {
        if !credentials.enabled() {
            return Ok(None);
        }
        // Split the literal ACP config value, never a profile or default model.
        let (provider, _) = model
            .split_once('/')
            .filter(|(provider, name)| !provider.is_empty() && !name.is_empty())
            .filter(|_| !model.chars().any(|c| c.is_whitespace() || c.is_control()))
            .ok_or("model unavailable: explicit provider/model required for factory launch")?;
        if provider != "openai-codex" {
            return Ok(None);
        }
        let check_live = || {
            let snapshot = self.store.neutral_execution(run)?;
            if snapshot.status != super::neutral_execution::NeutralStatus::Running
                || super::store::now_ms() >= snapshot.deadline_ms
            {
                return Err("workflow credential launch requires a live run".to_owned());
            }
            Ok(())
        };
        check_live()?;
        let env = credentials.connection_env(run).await?;
        // Cancellation/expiry may commit while node resolution is in flight.
        check_live()?;
        Ok(env)
    }
}

/// Stop only the retained transport; a notification alone is not stop proof.
pub(super) async fn stop_model_transport(
    manager: &AcpClientManager,
    session: &ModelSession,
) -> Result<(), String> {
    session.validate()?;
    let id = serde_json::from_value(serde_json::json!(session.connection))
        .map_err(|e| format!("model connection identity: {e}"))?;
    let snapshot = manager.snapshot(id).map_err(|e| e.message)?;
    if snapshot.generation != session.generation
        || !snapshot
            .attachments
            .iter()
            .any(|a| a.session_id.to_string() == session.session)
    {
        return Err("model cancellation transport/session generation differs".into());
    }
    if snapshot.settlement.is_none() {
        let mut events = manager
            .subscribe(id, snapshot.latest_sequence + 1)
            .map_err(|e| e.message)?;
        // A failed or unacknowledged cancel still requires transport shutdown.
        let _ = tokio::time::timeout(
            CANCEL_DISPATCH_TIMEOUT,
            manager.cancel(id, acp::SessionId::new(session.session.clone())),
        )
        .await;
        let _ = tokio::time::timeout(CANCEL_TURN_GRACE, async {
            loop {
                let current = manager.snapshot(id).map_err(|e| e.message)?;
                if current.settlement.is_some()
                    || current.attachments.iter().all(|a| a.active_turn.is_none())
                {
                    return Ok::<(), String>(());
                }
                events
                    .recv()
                    .await
                    .ok_or("model event stream closed")?
                    .map_err(|e| e.message)?;
            }
        })
        .await;
    }
    let stopped = tokio::time::timeout(CANCEL_TRANSPORT_TIMEOUT, manager.kill(id))
        .await
        .map_err(|_| "original model transport stop deadline expired".to_owned())?
        .map_err(|e| e.message)?;
    if stopped.connection_id != id || stopped.generation != session.generation {
        return Err("model transport stop evidence differs from its bound generation".into());
    }
    Ok(())
}

/// A model request either ran, or was refused before any process launched.
pub(super) enum ModelRun {
    Output(BTreeMap<String, Value>),
    NotLaunched { diagnostic: String },
}

/// The request with a pre-launch refusal reported as an error.
pub(super) async fn run_request(
    manager: &AcpClientManager,
    request: &ModelRequest,
    runtime: &EgoAcpConfig,
    root: PathBuf,
    credentials: Option<(&FactoryCredentials, &RuntimeOwner, &str)>,
    host: Arc<dyn McpBridgeHost>,
    bind: impl FnOnce(ModelSession) -> Result<(), String>,
) -> Result<BTreeMap<String, Value>, String> {
    match run_model_request(
        manager,
        request,
        runtime,
        root,
        credentials,
        || true,
        host,
        bind,
    )
    .await?
    {
        ModelRun::Output(output) => Ok(output),
        ModelRun::NotLaunched { diagnostic } => Err(diagnostic),
    }
}

/// The one site that decides whether a model process may have launched.
#[allow(clippy::too_many_arguments)] // The launch gate sits between resolution and launch.
pub(super) async fn run_model_request(
    manager: &AcpClientManager,
    request: &ModelRequest,
    runtime: &EgoAcpConfig,
    root: PathBuf,
    credentials: Option<(&FactoryCredentials, &RuntimeOwner, &str)>,
    admit: impl FnOnce() -> bool,
    host: Arc<dyn McpBridgeHost>,
    bind: impl FnOnce(ModelSession) -> Result<(), String>,
) -> Result<ModelRun, String> {
    request.validate(runtime)?;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(request.limits.timeout_ms);
    let env = match credentials {
        Some((credentials, owner, run)) => {
            match owner
                .model_connection_env(credentials, run, &request.model)
                .await
            {
                Ok(env) => env,
                // Resolution precedes the launch: a refusal leaves nothing to stop.
                Err(diagnostic) => return Ok(ModelRun::NotLaunched { diagnostic }),
            }
        }
        None => None,
    };
    if !admit() {
        return Ok(ModelRun::NotLaunched {
            diagnostic: "model activity cancelled before its transport launched".into(),
        });
    }
    let connection = manager
        .connect_mediated(
            runtime,
            AcpConnectRequest {
                root: root.clone(),
                env,
            },
            Duration::from_millis(request.limits.timeout_ms).min(INITIALIZE_TIMEOUT),
            uuid::Uuid::new_v4().to_string(),
            host,
        )
        .await
        .map_err(|e| e.message)?;
    let id = connection.connection_id;
    let result = tokio::time::timeout_at(deadline, async {
        let mut events = manager
            .subscribe(id, connection.latest_sequence + 1)
            .map_err(|e| e.message)?;
        let attachment = manager
            .new_session(
                id,
                AcpSessionAuthority {
                    cwd: root,
                    additional_directories: vec![],
                    mcp_servers: vec![],
                },
            )
            .await
            .map_err(|e| e.message)?;
        let session = attachment.session_id;
        for (option, wanted) in [("model", &request.model), ("effort", &request.effort)] {
            loop {
                let snapshot = manager.snapshot(id).map_err(|e| e.message)?;
                let attached = snapshot
                    .attachments
                    .iter()
                    .find(|a| a.session_id == session)
                    .ok_or("model attachment disappeared")?;
                if let Some(error) = &attached.config_failure {
                    return Err(format!("model unavailable: {error}"));
                }
                if let Some(offered) = attached.config_select_values(option) {
                    let offered: Vec<_> = offered.collect();
                    if !offered.contains(&wanted.as_str()) {
                        return Err(format!(
                            "model unavailable: config option {option:?} does not offer {wanted:?}; offered values: {offered:?}"
                        ));
                    }
                    break;
                }
                // Only a wake-up: the next snapshot holds what the event reports.
                events
                    .recv()
                    .await
                    .ok_or("model connection ended while waiting for settings")?
                    .map_err(|e| e.message)?;
            }
            manager
                .set_config_option(
                    id,
                    acp::SetSessionConfigOptionRequest::new(
                        session.clone(),
                        acp::SessionConfigId::new(option),
                        acp::SessionConfigOptionValue::Id { value: acp::SessionConfigValueId::new(
                            wanted.clone(),
                        ) },
                    ),
                )
                .await
                .map_err(|e| e.message)?;
        }
        let snapshot = manager.snapshot(id).map_err(|e| e.message)?;
        let attached = snapshot
            .attachments
            .iter()
            .find(|a| a.session_id == session)
            .ok_or("model attachment disappeared")?;
        if !current(&attached.config_options, "model", &request.model)
            || !current(&attached.config_options, "effort", &request.effort)
        {
            return Err("model unavailable: exact settings were not acknowledged".into());
        }
        bind(ModelSession {
            connection: id.to_string(),
            session: session.to_string(),
            generation: connection.generation,
        })?;
        manager
            .prompt(
                id,
                session.clone(),
                vec![acp::ContentBlock::Text(acp::TextContent::new(
                    request.prompt()?,
                ))],
            )
            .await
            .map_err(|e| e.message)?;
        let mut collector = TurnCollector::default();
        let mut bytes = 0usize;
        while let Some(event) = events.recv().await {
            let event = event.map_err(|e| e.message)?;
            if event
                .session_id
                .as_ref()
                .is_some_and(|other| other != &session)
            {
                continue;
            }
            if let AcpClientEvent::SessionUpdate { update } = &event.event
                && let acp::SessionUpdate::AgentMessageChunk(chunk) = update.as_ref()
                && let acp::ContentBlock::Text(text) = &chunk.content
            {
                bytes = bytes
                    .checked_add(text.text.len())
                    .ok_or("model output size overflow")?;
                if bytes > request.limits.max_output_bytes {
                    return Err("model output exceeds its declared byte limit".into());
                }
            }
            match collector.observe(&event.event) {
                Step::Continue => {}
                Step::Done => break,
                Step::Refuse(Refusal::Permission(request)) => {
                    manager
                        .respond_permission(
                            id,
                            request,
                            acp::RequestPermissionOutcome::Cancelled(
                                acp::CancelledPermissionOutcome::new(),
                            ),
                        )
                        .await
                        .map_err(|e| e.message)?;
                }
                Step::Refuse(Refusal::Elicitation(request)) => {
                    manager
                        .respond_elicitation(id, request, acp::ElicitationAction::Cancel)
                        .await
                        .map_err(|e| e.message)?;
                }
            }
        }
        if let Some(error) = collector.failure() {
            return Err(error.message.clone());
        }
        let turn = collector.finish().ok_or("model turn did not settle")?;
        if turn.stop_reason != acp::StopReason::EndTurn || turn.declined != 0 {
            return Err("model turn did not complete without refused requests".into());
        }
        request.output(&turn.text)
    })
    .await
    .map_err(|_| "model unavailable or request exceeded its declared time limit".to_owned())
    .and_then(|result| result);
    // Await the manager's owned shutdown. Its transport settlement is not
    // represented here as OS process/workspace reconciliation evidence.
    let shutdown = manager.disconnect(id).await.map_err(|e| e.message);
    match (result, shutdown) {
        (Ok(value), Ok(_)) => Ok(ModelRun::Output(value)),
        (Err(error), _) => Err(error),
        (_, Err(error)) => Err(format!("model shutdown unconfirmed: {error}")),
    }
}

fn current(options: &[acp::SessionConfigOption], id: &str, wanted: &str) -> bool {
    options.iter().any(|option| {
        serde_json::to_value(option)
            // ACP v2 names the option `configId` on the wire.
            .is_ok_and(|value| value["configId"] == id && value["currentValue"] == wanted)
    })
}

pub(super) fn model_request(effect: &NeutralEffect) -> Result<ModelRequest, String> {
    super::native_agent::request(&effect.invocation)
}
