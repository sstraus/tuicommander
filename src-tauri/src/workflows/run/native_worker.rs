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

pub(super) const HANDLER: &str = "native.agent.worker";
pub(super) const TICK_MS: i64 = 500;

pub(super) fn owns(effect: &NeutralEffect) -> bool {
    effect.invocation.descriptor.handler.name == HANDLER
}

pub(super) struct Request {
    pub profile: String,
    pub workspace_id: String,
    pub prompt: String,
    pub name: String,
    pub idle_ms: i64,
    pub overall_ms: i64,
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
        Ok(Self {
            profile: string("run_config", 256)?,
            workspace_id: id,
            prompt: string("prompt", 60 * 1024)?,
            name: if inputs.contains_key("name") {
                string("name", 256)?.trim().into()
            } else {
                "Workflow worker".into()
            },
            idle_ms: duration("idle_ms")?,
            overall_ms: duration("overall_ms")?,
        })
    }

    pub(super) fn workspace(&self, project: &Path) -> Result<String, String> {
        let path = Path::new(&self.workspace_id);
        if !path.is_absolute() {
            return Err("worker workspace must be absolute".into());
        }
        let path = path
            .canonicalize()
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
                .canonicalize()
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
    Request::parse(&invocation.inputs)?;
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

fn completed(outcome: &str, receipt: Value, stopped: bool) -> EffectObservation {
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

/// A worker absent from live inventory holds nothing to stop: inside one process a
/// session leaves it only through kill or close, and a TUIC restart ends its PTY.
async fn stop(state: &Arc<AppState>, receipt: &launch::WorkerReceipt) -> Result<(), String> {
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
        return Ok(failed(
            if cancel {
                "workflow worker abandoned before a launch receipt was recorded"
            } else {
                "workflow worker lost: no matching session receipt; no replacement launched"
            },
            true,
        ));
    };
    let output = |report: Option<&launch::WorkerReport>| {
        json!({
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
        completed(outcome, output(Some(report)), stopped)
    };
    if cancel {
        stop(state, &receipt).await?;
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
            stopped: !receipt.live,
        });
    }
    if let Some(report) = &receipt.report {
        launch::worker_receipt(state, attempt, now, true).await?;
        return Ok(report_outcome(report, !receipt.live));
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
        Some("idle_without_report")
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
            return Ok(report_outcome(report, !sealed.live));
        }
        stop(state, &sealed).await?;
        return Ok(completed(outcome, output(None), true));
    }
    if !receipt.live {
        return Ok(failed(
            "workflow worker lost: session is not in live inventory; no replacement launched",
            true,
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
