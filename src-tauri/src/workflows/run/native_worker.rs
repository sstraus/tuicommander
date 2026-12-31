//! A visible worker is an owned effect, not a mediated model session.
use super::neutral_effects::{EffectObservation, EffectOutcome, EffectPreparation, NeutralEffect};
use super::neutral_execution::NeutralResult;
use super::neutral_runtime::NeutralInvocation;
use crate::agent_report::ReportState;
use crate::launch_service::{managed as managed_launch, transaction as launch};
use crate::state::AppState;
use crate::workflows::data_reference::DataReference;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, sync::Arc};
use tuic_ipc::paths::CanonicalPath as _;

pub(super) const HANDLER: &str = "native.agent.worker";
pub(super) const STOP_HANDLER: &str = "native.agent.worker.stop";
pub(super) const TICK_MS: i64 = 500;

pub(super) fn observes_worker(effect: &NeutralEffect) -> bool {
    matches!(
        effect.invocation.descriptor.handler.name.as_str(),
        HANDLER | STOP_HANDLER
    )
}

pub(super) fn target_attempt(inputs: &BTreeMap<String, Value>) -> Result<&str, String> {
    inputs
        .get("attempt")
        .and_then(Value::as_str)
        .filter(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or_else(|| "worker stop requires the exact attempt digest".into())
}

pub(super) fn owns(effect: &NeutralEffect) -> bool {
    effect.invocation.descriptor.handler.name == HANDLER
}

pub(super) struct Request {
    pub profile: String,
    pub runtime: Option<super::native_runtime::WorkflowRuntime>,
    pub workspace_id: String,
    pub prompt: String,
    pub name: String,
    pub idle_ms: i64,
    pub overall_ms: i64,
    pub stop_on_report: bool,
}

impl Request {
    pub(super) fn parse(inputs: &BTreeMap<String, Value>) -> Result<Self, String> {
        let string = |key: &str, max: usize| -> Result<String, String> {
            inputs
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty() && s.len() <= max)
                .map(str::to_owned)
                .ok_or_else(|| format!("worker {key} requires 1..={max} bytes"))
        };
        let duration = |key: &str| -> Result<i64, String> {
            inputs
                .get(key)
                .and_then(Value::as_i64)
                .filter(|ms| (1..=86_400_000).contains(ms))
                .ok_or_else(|| format!("worker {key} requires 1..=86400000 milliseconds"))
        };
        let DataReference::Workspace { id } = DataReference::parse(
            inputs
                .get("workspace")
                .ok_or("worker workspace is required")?,
        )?
        else {
            return Err("worker requires a workspace reference".into());
        };
        let runtime = inputs
            .get("runtime")
            .map(|value| {
                serde_json::from_value::<super::native_runtime::WorkflowRuntime>(value.clone())
                    .map_err(|error| format!("invalid worker runtime: {error}"))
            })
            .transpose()?;
        let profile = if let Some(runtime) = &runtime {
            runtime.validate()?;
            if inputs.contains_key("run_config") {
                return Err("worker requires either runtime or run_config, not both".into());
            }
            String::new()
        } else {
            string("run_config", 256)?
        };
        Ok(Self {
            profile,
            runtime,
            workspace_id: id,
            prompt: string("prompt", 60 * 1024)?,
            name: if inputs.contains_key("name") {
                string("name", 256)?.trim().into()
            } else {
                "Workflow worker".into()
            },
            idle_ms: duration("idle_ms")?,
            overall_ms: duration("overall_ms")?,
            stop_on_report: match inputs.get("stop_on_report") {
                None => false,
                Some(Value::Bool(value)) => *value,
                _ => return Err("worker stop_on_report must be boolean".into()),
            },
        })
    }

    pub(super) fn workspace(&self, project: &Path) -> Result<String, String> {
        let path = Path::new(&self.workspace_id);
        if !path.is_absolute() {
            return Err("worker workspace must be absolute".into());
        }
        let path = path
            .canonicalize_verbatim()
            .map_err(|e| format!("worker workspace: {e}"))?;
        if crate::git::resolve_git_dir(&path).is_none() {
            return Err("worker workspace is not an existing Git checkout root".into());
        }
        let common = |cwd: &Path| -> Result<_, String> {
            let raw = super::check::git_output(
                cwd,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            )?;
            Path::new(&raw)
                .canonicalize_verbatim()
                .map_err(|e| format!("worker Git identity: {e}"))
        };
        if common(&path)? != common(project)? {
            return Err("worker workspace belongs to a different repository".into());
        }
        path.into_os_string()
            .into_string()
            .map_err(|_| "worker workspace requires a UTF-8 path".into())
    }
}

pub(super) fn prepare(invocation: &NeutralInvocation) -> Result<EffectPreparation, String> {
    if invocation.descriptor.handler.name == STOP_HANDLER {
        target_attempt(&invocation.inputs)?;
    } else {
        let request = Request::parse(&invocation.inputs)?;
        if let Some(runtime) = &request.runtime {
            runtime.refuse_worker_start()?;
        }
    }
    // The effect owns this launch and never writes the workspace itself. The
    // managed launcher applies the same profile and capability policy as automation.
    Ok(EffectPreparation {
        mutation: false,
        resources: Default::default(),
        approval: None,
        model_tools: None,
        hold_resources_for_run: false,
    })
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Launch,
    Observe,
    Cancel,
}

fn completed(
    descriptor: &crate::workflows::catalog::ActivityDescriptor,
    outcome: &str,
    receipt: Value,
    stopped: bool,
) -> EffectObservation {
    if !descriptor.outcomes.contains(outcome) {
        return failed(format!("worker ended with {outcome}: {receipt}"), stopped);
    }
    EffectObservation {
        outcome: EffectOutcome::Completed {
            result: NeutralResult::Completed {
                outcome: outcome.into(),
                outputs: BTreeMap::from([("receipt".into(), receipt)]),
            },
        },
        stopped,
    }
}

fn failed(diagnostic: impl Into<String>, stopped: bool) -> EffectObservation {
    EffectObservation {
        outcome: EffectOutcome::Completed {
            result: NeutralResult::Failed {
                diagnostic: diagnostic.into(),
            },
        },
        stopped,
    }
}

pub(super) async fn stop_attempt(
    state: &Arc<AppState>,
    invocation: &NeutralInvocation,
) -> Result<EffectObservation, String> {
    let attempt = target_attempt(&invocation.inputs)?;
    match launch::stop_worker(state, &invocation.fence.run, attempt).await? {
        Some(receipt) => Ok(completed(&invocation.descriptor, "stopped", receipt, true)),
        None => Ok(failed("unknown workflow worker attempt in this run", true)),
    }
}

/// Terminal lifecycle fences new dispatch. Use the launch journal's exact stop
/// proof, not inventory or a completed effect, before releasing the checkout.
pub(super) async fn release_workspace(
    state: &Arc<AppState>,
    run: &super::neutral_execution::NeutralExecution,
) -> Result<Value, String> {
    if matches!(run.status, super::neutral_execution::NeutralStatus::Running) {
        return Err("workspace release requires a terminal workflow run".into());
    }
    let mut workers = Vec::new();
    for effect in run.effects.values() {
        if !effect.dispatched && effect.reruns == 0 {
            continue;
        }
        match effect.invocation.descriptor.handler.name.as_str() {
            STOP_HANDLER => {} // The operation only stops a worker already in this ledger.
            HANDLER => workers.push(&effect.key.digest),
            // A mutation resolution carries its own stop proof.
            _ if effect.resources_released() => {}
            _ => {
                return Err(
                    "workflow effect is not settled and stopped for workspace release".into(),
                );
            }
        }
    }
    let mut receipts = Vec::with_capacity(workers.len());
    for attempt in workers {
        let receipt = launch::stop_worker(state, &run.run.id, attempt)
            .await?
            .ok_or("workflow worker has no matching process-exit receipt")?;
        receipts.push(receipt);
    }
    Ok(
        json!({"run_id": run.run.id, "workspace": run.run.request.publication.project,
        "released": true, "workers": receipts}),
    )
}

/// PTY teardown follows its existing live owner. ACP always uses the attempt journal:
/// missing attachment inventory is not proof that its supervised process stopped.
async fn stop(
    state: &Arc<AppState>,
    receipt: &launch::WorkerReceipt,
    run: &str,
    attempt: &str,
) -> Result<(), String> {
    if receipt.acp {
        launch::stop_worker(state, run, attempt)
            .await?
            .ok_or("worker ACP stop proof absent")?;
        return Ok(());
    }
    if !receipt.live {
        return Ok(());
    }
    let state = state.clone();
    let session = receipt.session_id.clone();
    tokio::task::spawn_blocking(move || managed_launch::stop(&state, &session))
        .await
        .map_err(|e| e.to_string())?
}

pub(super) async fn observe(
    state: &Arc<AppState>,
    effect: &NeutralEffect,
    request: &Request,
    action: Action,
    now: i64,
) -> Result<EffectObservation, String> {
    let attempt = &effect.key.digest;
    let cancel = matches!(action, Action::Cancel);
    let Some(receipt) = launch::worker_receipt(state, attempt, now, cancel).await? else {
        return Ok(completed(
            &effect.invocation.descriptor,
            "lost",
            json!({"attempt": attempt, "diagnostic": if cancel {
                "workflow worker abandoned before a launch receipt was recorded"
            } else {
                "workflow worker lost: no matching session receipt; no replacement launched"
            }}),
            true,
        ));
    };
    let output = |report: Option<&launch::WorkerReport>| {
        json!({
            "workspace": {"reference":"workspace", "id":request.workspace_id},
            "attempt":attempt, "session_id":receipt.session_id,"tuic_session":receipt.tuic_session,"report":report
        })
    };
    let report_outcome = |report: &launch::WorkerReport, stopped| {
        let outcome = match report.report.state {
            ReportState::Ready => "ready",
            ReportState::Blocked => "blocked",
            ReportState::Failed => "failed",
            _ => unreachable!("only terminal reports are admitted"),
        };
        let mut receipt = output(Some(report));
        if report.report.state == ReportState::Ready {
            let (commit, tree) = super::check::staged_artifact(Path::new(&request.workspace_id))?;
            receipt["artifact"] = json!({"commit":commit, "tree":tree});
        }
        Ok::<_, String>(completed(
            &effect.invocation.descriptor,
            outcome,
            receipt,
            stopped,
        ))
    };
    if cancel {
        if request.stop_on_report {
            launch::stop_worker(state, &effect.key.fence.run, attempt)
                .await?
                .ok_or("worker process-exit proof absent")?;
        } else {
            stop(state, &receipt, &effect.key.fence.run, attempt).await?;
        }
        if let Some(EffectObservation {
            outcome: EffectOutcome::Completed { result },
            ..
        }) = &effect.observation
        {
            return Ok(EffectObservation {
                outcome: EffectOutcome::Completed {
                    result: result.clone(),
                },
                stopped: true,
            });
        }
        return Ok(failed("workflow worker stopped", true));
    }
    if let Some(EffectObservation {
        outcome: EffectOutcome::Completed { result },
        ..
    }) = &effect.observation
    {
        // The graph may have advanced on the report. Observe stop without
        // replacing the already-retained result, even if its source aged out.
        return Ok(EffectObservation {
            outcome: EffectOutcome::Completed {
                result: result.clone(),
            },
            stopped: receipt.stop_proven(),
        });
    }
    if let Some(report) = &receipt.report {
        launch::worker_receipt(state, attempt, now, true).await?;
        if request.stop_on_report {
            launch::stop_worker(state, &effect.key.fence.run, attempt)
                .await?
                .ok_or("worker process-exit proof absent")?;
        }
        return report_outcome(report, request.stop_on_report || receipt.stop_proven());
    }
    if receipt.not_started {
        launch::worker_receipt(state, attempt, now, true).await?;
        return Ok(failed(
            "managed worker launch did not start; inspect its launch receipt",
            true,
        ));
    }
    let expired = |start: i64, duration: i64| now >= start.saturating_add(duration);
    let outcome = if receipt.exited {
        Some("exit_without_report")
    } else if receipt
        .idle_since_ms
        .is_some_and(|ms| expired(ms, request.idle_ms))
    {
        Some(match receipt.attention.as_deref() {
            Some("awaiting_input")
                if effect
                    .invocation
                    .descriptor
                    .outcomes
                    .contains("needs_input") =>
            {
                "needs_input"
            }
            Some("error")
                if effect
                    .invocation
                    .descriptor
                    .outcomes
                    .contains("agent_error") =>
            {
                "agent_error"
            }
            _ => "idle_without_report",
        })
    } else if expired(receipt.started_ms, request.overall_ms) {
        Some("overall_timeout")
    } else {
        None
    };
    if let Some(outcome) = outcome {
        let sealed = launch::worker_receipt(state, attempt, now, true)
            .await?
            .ok_or("worker launch receipt unavailable")?;
        if let Some(report) = &sealed.report {
            if request.stop_on_report {
                launch::stop_worker(state, &effect.key.fence.run, attempt)
                    .await?
                    .ok_or("worker process-exit proof absent")?;
            }
            return report_outcome(report, request.stop_on_report || sealed.stop_proven());
        }
        if request.stop_on_report {
            launch::stop_worker(state, &effect.key.fence.run, attempt)
                .await?
                .ok_or("worker process-exit proof absent")?;
        } else {
            stop(state, &sealed, &effect.key.fence.run, attempt).await?;
        }
        return Ok(completed(
            &effect.invocation.descriptor,
            outcome,
            output(None),
            true,
        ));
    }
    if !receipt.live {
        return Ok(completed(
            &effect.invocation.descriptor,
            "lost",
            output(None),
            receipt.stop_proven(),
        ));
    }
    Ok(EffectObservation {
        stopped: false,
        outcome: EffectOutcome::Pending {
            handle: receipt.session_id,
        },
    })
}

#[cfg(all(test, unix))]
mod tests;
