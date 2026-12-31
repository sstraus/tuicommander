//! Session stages are a projection of current facts, never mutable workflow state.
use crate::{
    AppState,
    agent_report::{AgentReport, ReportState, WaitFor},
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone)]
pub(crate) struct AcceptedReport {
    launch_work_item: Option<crate::bots::work::WorkItemRef>,
    report: Option<AgentReport>,
    at: u64,
    message_id: String,
    binding: Option<(String, Option<u64>)>,
}

#[derive(Default)]
pub(crate) struct Reports {
    pub(crate) health: Mutex<crate::agent_health::Tracker>,
    reports: Mutex<HashMap<String, AcceptedReport>>,
    failed_input: Mutex<HashMap<String, u64>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub(crate) struct AgentReportView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<AgentReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_message_id: Option<String>,
    pub stage: Option<String>,
    pub stalled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage_reason: Option<String>,
}

impl Reports {
    pub(crate) fn input_failed(&self, state: &AppState, pty: &str) {
        let epoch = state
            .session_maps
            .session_states
            .get(pty)
            .map(|s| s.turn_epoch)
            .unwrap_or(0);
        self.failed_input.lock().insert(pty.into(), epoch);
        crate::boss_attention::changed(state);
    }

    /// Mail insertion calls this once; reads, ACK and eviction do not change it.
    pub(crate) fn accept(&self, state: &AppState, message: &crate::state::AgentMessage) {
        let Some(report) = &message.report else {
            return;
        };
        let accepted = Self::prepare(state, &message.from_tuic_session, report.clone());
        self.commit(state, &message.from_tuic_session, &message.id, accepted);
        crate::boss_attention::changed(state);
    }

    pub(crate) fn prepare(state: &AppState, peer: &str, report: AgentReport) -> AcceptedReport {
        let binding = state.live_pty_for_peer(peer).map(|pty| {
            let epoch = state
                .session_maps
                .session_states
                .get(&pty)
                .map(|s| s.turn_epoch)
                .unwrap_or(0);
            (pty, Some(epoch))
        });
        AcceptedReport {
            launch_work_item: None,
            report: Some(report),
            at: 0,
            message_id: String::new(),
            binding,
        }
    }

    pub(crate) fn commit(
        &self,
        state: &AppState,
        peer: &str,
        message_id: &str,
        mut accepted: AcceptedReport,
    ) {
        // A report is activity. Rows and Boss attention re-read at once
        // (`boss_attention::changed`); an ended stall publishes itself.
        if let Some((pty, _)) = &accepted.binding {
            crate::agent_health::restart_silence(state, pty);
        }
        let mut reports = self.reports.lock();
        accepted.at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        accepted.message_id = message_id.into();
        if let Some(previous) = reports.get(peer)
            && previous.binding.as_ref().map(|(pty, _)| pty)
                == accepted.binding.as_ref().map(|(pty, _)| pty)
            && accepted.report.as_ref().is_some_and(|report| {
                report.state == ReportState::Progress
                    && (report.work_item.is_none() || report.work_item == previous.launch_work_item)
            })
        {
            accepted.launch_work_item = previous.launch_work_item.clone();
        }
        reports.insert(peer.into(), accepted);
    }

    /// Progress keeps the process assignment unless it names another item.
    /// Other reports end it; report references retain their input-epoch scope.
    pub(crate) fn seed_work_item(
        &self,
        peer: &str,
        pty: &str,
        work_item: Option<&crate::bots::work::WorkItemRef>,
    ) {
        if let Some(work_item) = work_item {
            self.reports
                .lock()
                .entry(peer.into())
                .or_insert_with(|| AcceptedReport {
                    launch_work_item: Some(work_item.clone()),
                    report: None,
                    at: 0,
                    message_id: String::new(),
                    binding: Some((pty.into(), None)),
                });
        }
    }

    /// The last typed report of this peer says that it waits.
    pub(crate) fn last_is_waiting(&self, peer: &str) -> bool {
        self.reports
            .lock()
            .get(peer)
            .and_then(|accepted| accepted.report.as_ref())
            .is_some_and(|report| report.state == ReportState::Waiting)
    }

    /// Retained for the parent's post-mortem notice, not a live ownership claim.
    pub(crate) fn last_work_item(
        &self,
        state: &AppState,
        peer: &str,
    ) -> Option<crate::bots::work::WorkItemRef> {
        let accepted = self.reports.lock().get(peer).cloned()?;
        Self::current_work_item(state, accepted)
    }

    fn current_work_item(
        state: &AppState,
        accepted: AcceptedReport,
    ) -> Option<crate::bots::work::WorkItemRef> {
        if accepted.binding.as_ref().is_some_and(|(pty, epoch)| {
            epoch.is_some_and(|epoch| {
                state
                    .session_maps
                    .session_states
                    .get(pty)
                    .map(|s| s.turn_epoch)
                    != Some(epoch)
            })
        }) {
            return accepted.launch_work_item;
        }
        accepted
            .report
            .and_then(|report| report.work_item)
            .or(accepted.launch_work_item)
    }

    /// Reuse the assignment binding; a new PTY input must not inherit an old report.
    pub(crate) fn work_item(
        &self,
        state: &AppState,
        peer: &str,
    ) -> Option<crate::bots::work::WorkItemRef> {
        let accepted = self.reports.lock().get(peer).cloned()?;
        if let Some((pty, _)) = &accepted.binding {
            if state.live_pty_for_peer(peer).as_deref() != Some(pty.as_str())
                || state.session_maps.exit_codes.contains_key(pty)
            {
                return None;
            }
        } else if state
            .acp
            .peer_snapshot(peer)
            .is_none_or(|snapshot| snapshot.settlement.is_some())
        {
            return None;
        }
        Self::current_work_item(state, accepted)
    }

    pub(crate) fn view(
        &self,
        state: &AppState,
        pty: &str,
        peer: Option<&str>,
        snapshot: Option<&crate::state::SessionState>,
    ) -> AgentReportView {
        let mut view = AgentReportView::default();
        if let Some(accepted) = peer.and_then(|peer| self.reports.lock().get(peer).cloned())
            && let Some(report) = accepted.report
        {
            // Match both the live assignment (PTY) and its submitted-input epoch.
            // An absent initial accumulator is epoch zero, not a timestamp guess.
            view.report_at = Some(accepted.at);
            view.report_message_id = Some(accepted.message_id.clone());
            let epoch = snapshot.map(|s| s.turn_epoch).unwrap_or(0);
            if accepted
                .binding
                .as_ref()
                .is_some_and(|(id, turn)| id == pty && turn.unwrap_or(0) == epoch)
            {
                view.report = Some(report);
                view.report_at = Some(accepted.at);
                view.report_message_id = Some(accepted.message_id);
            }
        }
        if !state.session_maps.sessions.contains_key(pty)
            || state.session_maps.exit_codes.contains_key(pty)
            || peer.is_none_or(|peer| state.live_pty_for_peer(peer).as_deref() != Some(pty))
        {
            return view;
        }
        let report = view.report.as_ref();
        let wait = report.and_then(|r| r.wait_for);
        let report_state = report.map(|r| r.state);
        // Ordered rule table: first match wins. progress is intentionally absent.
        let failed_input = self.failed_input.lock().get(pty).copied()
            == Some(snapshot.map(|s| s.turn_epoch).unwrap_or(0));
        let uncertain_input = state
            .session_maps
            .silence_states
            .get(pty)
            .is_some_and(|s| s.lock().injection_delivery_uncertain);
        let rules = [
            (
                failed_input || uncertain_input,
                "undelivered_input",
                "input_write_failed_or_uncertain",
            ),
            (
                state.pending_initial_prompts.contains_key(pty),
                "undelivered_input",
                "initial_prompt_pending",
            ),
            (
                wait == Some(WaitFor::Boss),
                "waiting_on_boss",
                "report_waiting_boss",
            ),
            (
                snapshot.is_some_and(|s| s.awaiting_input || s.choice_prompt.is_some()),
                "waiting_on_boss",
                "native_question",
            ),
            (
                wait == Some(WaitFor::Review) || report_state == Some(ReportState::Ready),
                "waiting_on_review",
                "report_ready_or_review",
            ),
            (
                wait == Some(WaitFor::Dependency)
                    || matches!(
                        report_state,
                        Some(ReportState::Blocked | ReportState::Failed | ReportState::Dropped)
                    ),
                "blocked",
                "report_blocked",
            ),
            (
                snapshot.is_some_and(|s| s.provider_recovery.is_some()),
                "recovering",
                "provider_recovery",
            ),
            (
                snapshot.is_some_and(|s| s.queued_commands > 0),
                "queued",
                "commands_queued",
            ),
            (
                // Owned background work at the ready composer is idle for display
                // (story 3185); `background_work` stays published for Suspend safety.
                snapshot.is_some_and(|s| {
                    matches!(s.agent_state.as_deref(), Some("idle" | "completed"))
                }),
                "idle",
                "agent_idle",
            ),
            (
                snapshot.is_some_and(|s| s.agent_state.as_deref() == Some("working")),
                "working",
                "agent_working",
            ),
        ];
        if let Some((_, stage, reason)) = rules.into_iter().find(|(matches, _, _)| *matches) {
            view.stage = Some(stage.into());
            view.stage_reason = Some(reason.into());
        }
        // One silence rule for every session (story 3050): the snapshot carries
        // the stall; it overrides a working or queued stage, never a wait.
        if crate::agent_health::eligible(&view) && snapshot.is_some_and(|s| s.stalled) {
            view.stage = Some("stalled".into());
            view.stage_reason = Some("silent_past_threshold".into());
            view.stalled = true;
        }
        view
    }
}

impl AgentReportView {
    pub(crate) fn extend(&self, value: &mut serde_json::Value) {
        if let (Some(target), Ok(serde_json::Value::Object(fields))) =
            (value.as_object_mut(), serde_json::to_value(self))
        {
            target.extend(fields);
        }
    }
}
