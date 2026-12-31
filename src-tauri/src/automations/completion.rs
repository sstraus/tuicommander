//! Reconcile durable runs against host-owned evidence, including after bus lag.
use super::{
    run::{AutomationRun, RunDetails, RunStatus},
    store::RunStore,
};
use crate::{
    state::{AppEvent, AppState},
    tasks::TaskStatus,
};

/// All observations are scoped to the binding persisted by dispatch.
#[derive(Default)]
pub(crate) struct Observation {
    pub native_status: Option<RunStatus>,
    pub task: Option<TaskStatus>,
    pub task_unknown_exit: bool,
    pub live: bool,
    pub awaiting: bool,
    /// The agent ran a turn, ended it and has nothing left to wait for.
    pub turn_ended: bool,
    /// The agent itself reported that its login is unavailable.
    pub login_unavailable: bool,
    /// The error kind of the last turn, when the agent ended it as failed.
    pub turn_failure: Option<String>,
    pub exit: Option<i32>,
    /// The newest report. A blocked report counts only while its question is open.
    pub progress: Option<crate::progress::ProgressKind>,
    pub output: Option<String>,
    pub reason: Option<String>,
}

pub(crate) trait CompletionEffects {
    fn observe(&self, run: &AutomationRun) -> Observation;
    fn stop(&self, run: &AutomationRun) -> Result<(), String>;
    fn publish(&self, run: &AutomationRun);
    /// Close completed opted-in run sessions whose close waited for their children
    /// or for a draft of the user.
    fn settle_deferred_closes(&self) {}
}

/// The runtime has one monitor, and final ledger transitions reject late signals.
pub(crate) fn reconcile(
    runs: &RunStore,
    effects: &impl CompletionEffects,
    now: i64,
) -> Result<(), String> {
    let mut stop_errors = Vec::new();
    for run in runs.open_runs()? {
        let observed = effects.observe(&run);
        let expired = now >= run.deadline_ms.unwrap_or_else(|| deadline(&run));
        let evidence = matches!(run.status, RunStatus::Running | RunStatus::NeedsYou)
            .then(|| classify(&observed))
            .flatten();
        // The agent stays alive at its prompt after a refused login, and nothing
        // in this run can sign it in, so waiting for the deadline only hides why.
        let refused = observed.login_unavailable
            && evidence.is_some_and(|status| status != RunStatus::Completed);
        let failed_turn = observed
            .turn_failure
            .as_deref()
            .filter(|_| observed.turn_ended && evidence == Some(RunStatus::Failed));
        if (expired || refused || failed_turn.is_some())
            && let Err(error) = effects.stop(&run)
        {
            stop_errors.push(format!("Run {}: {error}", run.id));
            continue;
        }
        let next = if refused || failed_turn.is_some() {
            Some(RunStatus::Failed)
        } else if expired {
            Some(RunStatus::TimedOut)
        } else {
            evidence
        };
        let Some(next) = next else { continue };
        if next == run.status {
            continue;
        }
        let saved = runs.transition(
            &run.id,
            next,
            RunDetails {
                stdout: (!next.is_open()).then_some(observed.output).flatten(),
                reason: Some(observed.reason.unwrap_or_else(|| {
                    if refused {
                        return format!(
                            "Login unavailable for saved profile '{}'. Sign in with that profile, then retry",
                            run.definition.run_config
                        );
                    }
                    if let Some(kind) = failed_turn {
                        return format!("The agent ended its turn with an error: {kind}");
                    }
                    match next {
                        RunStatus::Completed => {
                            "Completion confirmed by task, progress, finished turn or known process exit"
                        }
                        RunStatus::Failed => "Owned task or process failed",
                        RunStatus::NeedsYou => "Owned agent requires input",
                        RunStatus::TimedOut => "Maximum duration expired; owned session stopped",
                        RunStatus::Unknown => {
                            "Completion evidence lost or unverifiable; not retried"
                        }
                        _ => "Owned agent resumed",
                    }
                    .into()
                })),
                ..Default::default()
            },
            now.max(run.updated_ms),
        )?;
        effects.publish(&saved);
    }
    effects.settle_deferred_closes();
    if stop_errors.is_empty() {
        Ok(())
    } else {
        Err(stop_errors.join("; "))
    }
}

fn deadline(run: &AutomationRun) -> i64 {
    run.created_ms.saturating_add(
        i64::try_from(run.definition.max_duration_secs.saturating_mul(1000)).unwrap_or(i64::MAX),
    )
}

fn classify(o: &Observation) -> Option<RunStatus> {
    use crate::progress::ProgressKind;
    if let Some(status) = o.native_status {
        return Some(status);
    }
    // Nonzero exit and explicit task failure outrank a previous progress report.
    if o.exit.is_some_and(|code| code != 0) || o.task == Some(TaskStatus::Failed) {
        Some(RunStatus::Failed)
    } else if o.progress == Some(ProgressKind::Done)
        || o.exit == Some(0)
        || (o.task == Some(TaskStatus::Completed) && !o.task_unknown_exit)
    {
        Some(RunStatus::Completed)
    } else if o.task == Some(TaskStatus::Cancelled) || !o.live {
        Some(RunStatus::Unknown)
    } else if o.awaiting
        || o.task == Some(TaskStatus::InputRequired)
        || o.progress == Some(ProgressKind::Blocked)
    {
        Some(RunStatus::NeedsYou)
    } else if o.turn_ended && o.turn_failure.is_some() {
        Some(RunStatus::Failed)
    } else if o.turn_ended {
        Some(RunStatus::Completed)
    } else {
        Some(RunStatus::Running)
    }
}

pub(crate) struct NativeCompletion<'a>(pub &'a std::sync::Arc<AppState>);

impl NativeCompletion<'_> {
    /// A finished turn is the end of a run unless a child still works for it,
    /// mail for it is unread or a provider retry is due: each starts another turn.
    fn turn_ended(&self, session: &str) -> bool {
        !has_live_child(self.0, session)
            && !has_unread_peer_mail(self.0, session)
            && !crate::api_retry::is_pending(self.0, session)
            && crate::agent_health::turn_finished(
                self.0,
                session,
                &mut crate::pty::process_tree_snapshot,
            )
    }

    fn login_unavailable(&self, session: &str) -> bool {
        let Some((refused, agent)) = self
            .0
            .session_maps
            .session_states
            .get(session)
            .map(|state| {
                (
                    state.turn_failure.as_deref() == Some("authentication_failed"),
                    state.agent_type.clone(),
                )
            })
        else {
            return false;
        };
        refused
            || agent.is_some_and(|agent| {
                self.0
                    .grid
                    .vt_log_buffers
                    .get(session)
                    .is_some_and(|buffer| {
                        buffer.lock().with_screen_rows(|rows| {
                            crate::pty::login_refusal::shows_login_refusal(&agent, rows)
                        })
                    })
            })
    }
}

impl CompletionEffects for NativeCompletion<'_> {
    fn observe(&self, run: &AutomationRun) -> Observation {
        if let Some(binding) = &run.target_binding {
            return super::targets::observe(self.0, binding);
        }
        let Some(session) = run.session_id.as_deref() else {
            return Observation::default();
        };
        let task = run
            .task_id
            .as_deref()
            .and_then(|id| self.0.tasks.get(id))
            .filter(|task| task.session_id.as_deref() == Some(session));
        let since = i128::from(run.started_ms.unwrap_or(run.created_ms));
        let reports: Vec<_> = run
            .workspace
            .as_deref()
            .and_then(|workspace| {
                crate::progress::progress_list(
                    workspace,
                    crate::progress::ProgressListInput {
                        pty_id: Some(session.into()),
                        limit: Some(100),
                        ..Default::default()
                    },
                )
                .ok()
            })
            .map(|page| page.entries)
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| i128::from(entry.created_at_ms) >= since)
            .collect();
        let open_question = reports.iter().any(|entry| entry.answered == Some(false));
        let (awaiting, turn_failure) = self
            .0
            .session_maps
            .session_states
            .get(session)
            .map(|s| {
                (
                    s.awaiting_input || s.declared_question.is_some(),
                    s.turn_failure.clone(),
                )
            })
            .unwrap_or_default();
        // The journal keeps the answer of a yes/no question only. The session
        // waits until a free-text question gets its answer.
        let progress = reports
            .iter()
            .map(|entry| entry.kind)
            .find(|kind| {
                matches!(
                    kind,
                    crate::progress::ProgressKind::Done
                        | crate::progress::ProgressKind::Blocked
                        | crate::progress::ProgressKind::Intent
                )
            })
            .filter(|kind| {
                *kind != crate::progress::ProgressKind::Blocked || awaiting || open_question
            });
        Observation {
            native_status: None,
            task: task.as_ref().map(|t| t.status),
            // PTY task completion explicitly permits absent exit codes. Automations
            // require positive evidence instead of inheriting that optimistic default.
            task_unknown_exit: task
                .as_ref()
                .and_then(|t| t.result.as_ref())
                .is_some_and(|r| r.get("exit_code").is_some_and(serde_json::Value::is_null)),
            live: self.0.session_maps.sessions.contains_key(session),
            awaiting,
            turn_failure,
            exit: self
                .0
                .session_maps
                .exit_codes
                .get(session)
                .map(|code| *code),
            login_unavailable: self.login_unavailable(session),
            turn_ended: !open_question && self.turn_ended(session),
            progress,
            reason: None,
            output: self.0.grid.vt_log_buffers.get(session).map(|buffer| {
                let buffer = buffer.lock();
                buffer
                    .grid_get_lines(0, buffer.grid_total_lines())
                    .join("\n")
                    .trim_end()
                    .to_owned()
            }),
        }
    }

    fn stop(&self, run: &AutomationRun) -> Result<(), String> {
        if let Some(binding) = &run.target_binding {
            return super::targets::stop(self.0, binding);
        }
        let Some(session) = run.session_id.as_deref() else {
            return Ok(());
        };
        // A binding is ownership, not an arbitrary session selected by an event.
        if self.0.session_maps.sessions.contains_key(session) {
            crate::launch_service::managed::stop(self.0, session)?;
        }
        if let Some(task) = run.task_id.as_deref()
            && self
                .0
                .tasks
                .get(task)
                .is_some_and(|record| record.session_id.as_deref() == Some(session))
        {
            let _ = self.0.tasks.cancel(task);
        }
        Ok(())
    }

    fn publish(&self, run: &AutomationRun) {
        let store = self.0.automation_runtime.notification_store();
        let notice = store.as_ref().is_some_and(|store| {
            super::notifications::publish(
                self.0,
                store,
                &crate::config::load_notification_config(),
                run,
            )
        });
        emit_run_changed(self.0, run, notice);
        if notice && let Some(store) = store {
            super::notifications::settle(&store, run, "bell", false);
        }
        // The immutable run snapshot owns this policy and this exact PTY binding.
        // Never remove its workspace here.
        if run.status == RunStatus::Completed
            && run.definition.close_on_finish
            && let Some(session) = run.session_id.as_deref()
        {
            // A live child still reports to this session: closing now loses its
            // mail. A draft in the composer is the user's: closing loses it.
            let mut pending = self.0.automation_runtime.pending_closes();
            if has_live_child(self.0, session)
                || crate::pty::has_partial_user_input(self.0, session)
            {
                pending.insert(session.to_owned(), run.id.clone());
            } else {
                close_run_session(self.0, session, &run.id);
            }
        }
    }

    fn settle_deferred_closes(&self) {
        // Decide and close under the pending-close guard: a line submitted after
        // completion removes its entry under the same guard, so it can never be
        // closed by a decision taken before that input was recorded.
        // DEFERRED (2026-11-23) — a write or a child spawn that starts after the
        // final check and before close_pty_core still reaches a closing PTY.
        // Removing that needs a session-lifecycle lock shared by the PTY writer,
        // child registration and close; the immediate close at completion has had
        // the same window since #2873-4635.
        let mut pending = self.0.automation_runtime.pending_closes();
        pending.retain(|session, run_id| {
            if !self.0.session_maps.sessions.contains_key(session) {
                return false;
            }
            if has_live_child(self.0, session)
                || !agent_settled(self.0, session)
                || has_unread_peer_mail(self.0, session)
                || crate::pty::has_partial_user_input(self.0, session)
            {
                return true;
            }
            close_run_session(self.0, session, run_id);
            false
        });
    }
}

fn close_run_session(state: &std::sync::Arc<AppState>, session: &str, run_id: &str) {
    if let Err(error) = crate::launch_service::managed::close(state, session) {
        tracing::warn!(source = "automations", %run_id, %error, "Completed run session could not close");
    }
}

/// The PTY key and every `$TUIC_SESSION` bound to it: children and mail name
/// the parent by its peer identity, which differs from the PTY key.
fn identities(state: &AppState, session: &str) -> Vec<String> {
    let mut ids = vec![session.to_owned()];
    ids.extend(
        state
            .session_maps
            .live_pty_by_tuic_session
            .iter()
            .filter(|binding| binding.value() == session)
            .map(|binding| binding.key().clone()),
    );
    ids
}

/// A closed child keeps its `session_parent` entry until its reader publishes
/// `exited`, so liveness is the PTY, not the parent record.
fn has_live_child(state: &AppState, session: &str) -> bool {
    let ids = identities(state, session);
    state.session_maps.session_parent.iter().any(|entry| {
        ids.contains(entry.value())
            && entry.key() != session
            && state.session_maps.sessions.contains_key(entry.key())
    })
}

pub(crate) fn agent_settled(state: &AppState, session: &str) -> bool {
    state
        .session_state_with_shell(session)
        .is_some_and(|snapshot| {
            matches!(snapshot.agent_state.as_deref(), Some("idle" | "completed"))
                && !snapshot.background_work
        })
}

/// Peer mail the run has not read yet (a child's RESULT). TUIC lifecycle notices
/// are framed into the terminal and are not a report the run must read.
fn has_unread_peer_mail(state: &AppState, session: &str) -> bool {
    identities(state, session).iter().any(|id| {
        let cursor = state.agent_read_cursor.get(id).map_or(0, |c| *c);
        state.agent_inbox.get(id).is_some_and(|mail| {
            mail.iter().any(|message| {
                message.timestamp > cursor
                    && !message
                        .id
                        .starts_with(crate::state::LIFECYCLE_MSG_ID_PREFIX)
            })
        })
    })
}

fn emit_run_changed(state: &AppState, run: &AutomationRun, notice: bool) {
    let payload = serde_json::json!({"run": run, "notice": notice});
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        use tauri::Emitter;
        let _ = app.emit("automation-run-changed", &payload);
    }
    let _ = state
        .event_bus
        .send(AppEvent::AutomationRunChanged { payload });
}

#[cfg(test)]
mod tests;
