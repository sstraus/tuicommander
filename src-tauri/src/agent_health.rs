//! Silence alarms and bounded recovery share the existing maintenance sweep.
// DEFERRED (2026-11-02) — automatic model retries require provider-owned HTTP
// status and replay-safety facts. Recovery snapshots describe an outage, not
// safe delivery; resubmitting terminal input could duplicate side effects.
// The one retry of a refused managed-child turn (story 3016) is not a replay:
// it types `continue`, a new turn in which the agent decides what to redo.
use crate::{AppState, agent_stage::AgentReportView};
use std::{
    collections::HashMap,
    sync::{Arc, atomic::Ordering},
};

/// What moves when a session progresses on its terminal. Discrete events
/// without terminal output (a hook post, an accepted report) restart the
/// silence window through [`Tracker::restart`] instead.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Activity {
    epoch: u64,
    input: u64,
    output: u64,
}

struct Silence {
    activity: Activity,
    since: u64,
    flagged: bool,
}

struct ProviderRecoveryAlarm {
    /// First observed sweep time is a Unix timestamp for the parent.
    started_at_ms: u64,
    /// The maintenance sweep supplies awake time, which never mixes with epoch time.
    awake_since: Option<u64>,
    reported: bool,
}

#[derive(Default)]
pub(crate) struct Tracker {
    seen: HashMap<String, Silence>,
    /// How long the terminal of each live session shows the same stop.
    stops: HashMap<String, (StopKey, u64)>,
    /// Awake time of the last sweep, the clock of `stops`.
    swept_at: u64,
    /// One clock and report per continuous outage, not per retry attempt.
    provider_recoveries: HashMap<String, ProviderRecoveryAlarm>,
    /// Parent mails per child whose turn check is still open (story 3015).
    /// The stop report waits for that verdict.
    delivery_checks: HashMap<String, usize>,
    /// A question is not a terminal report: each request on an attempt can notify.
    questions: HashMap<String, (String, String)>,
    /// Sessions whose last turn ended in an outage, by terminal.
    outages: HashMap<String, Outage>,
}

/// The wait before each wake after an outage. The last one repeats: an outage can
/// be long, and nothing is typed unless something waits for the agent.
const OUTAGE_WAKE_MS: [u64; 5] = [60_000, 120_000, 300_000, 600_000, 900_000];

#[derive(Default)]
struct Outage {
    wakes: usize,
    /// When the next wake may go; unset while the turn of the last one runs.
    due: Option<u64>,
}

/// The report a managed child owes its parent (story 3014). Each parent mail or
/// submission opens one; a RESULT- or BLOCKED-class mail, or TUIC's own
/// `child_report`, closes it. So a parent gets at most one report per task.
/// Before that report, TUIC takes at most one automatic recovery step per
/// obligation (story 3016); a new obligation gets a new step.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Owed {
    Open,
    Reported,
    Settled,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Obligation {
    pub(crate) opened_by: String,
    pub(crate) status: Owed,
    pub(crate) recovered: bool,
    #[serde(default)]
    pub(crate) unknown: bool,
}

impl Obligation {
    pub(crate) fn open(opened_by: &str) -> Self {
        Self {
            opened_by: opened_by.into(),
            status: Owed::Open,
            recovered: false,
            unknown: false,
        }
    }
}

/// Backend-owned task and hold metadata shared by saved and suspended tabs.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct ManagedSessionState {
    #[serde(default)]
    pub(crate) child_obligation: Option<Obligation>,
    #[serde(default)]
    pub(crate) keep_open: bool,
    /// See `AppState::spawned_agents`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) spawned: bool,
}

impl ManagedSessionState {
    pub(crate) fn capture(state: &AppState, peer: &str, pty: Option<&str>, managed: bool) -> Self {
        Self {
            child_obligation: managed.then(|| {
                state
                    .child_obligations
                    .get(peer)
                    .map(|entry| entry.value().clone())
                    .unwrap_or_else(|| Obligation::open(SPAWN_OBLIGATION))
            }),
            keep_open: state.keep_open_sessions.contains(peer)
                || pty.is_some_and(|pty| state.keep_open_sessions.contains(pty)),
            spawned: state.spawned_agents.contains(peer),
        }
    }

    pub(crate) fn legacy_unknown() -> Self {
        let mut obligation = Obligation::open(SPAWN_OBLIGATION);
        obligation.unknown = true;
        Self {
            child_obligation: Some(obligation),
            ..Default::default()
        }
    }

    pub(crate) fn restore(&self, state: &AppState, peer: &str, pty: Option<&str>) {
        if let Some(obligation) = &self.child_obligation {
            state
                .child_obligations
                .entry(peer.to_owned())
                .or_insert_with(|| obligation.clone());
        }
        if self.spawned {
            state.spawned_agents.insert(peer.to_owned());
        }
        if self.keep_open {
            state.keep_open_sessions.insert(peer.to_owned());
            if let Some(pty) = pty {
                state.keep_open_sessions.insert(pty.to_owned());
            }
        }
    }
}

pub(crate) fn obligation_unknown(state: &AppState, peer: &str) -> bool {
    state
        .child_obligations
        .get(peer)
        .is_some_and(|obligation| obligation.unknown)
}

/// A child without a recorded opening still owes a report for its spawn task.
pub(crate) const SPAWN_OBLIGATION: &str = "spawn";
/// Quiet time before an idle or refused turn counts as a real stop: long
/// enough for consecutive turns and queued wakes to start, short enough that
/// the parent learns of the stop in seconds instead of the 30-minute stall.
const IDLE_STOP_MS: u64 = 15_000;
/// A dialog is a blocked state, not silence; it only has to persist one sweep.
const DIALOG_STOP_MS: u64 = 5_000;
/// Wait before the one automatic retry of a refused turn: a provider outage
/// or rate limit seldom clears within the 15 s idle window.
const RETRY_STOP_MS: u64 = 60_000;
/// What a refused turn is retried with: the same new turn a user would type.
pub(crate) const RETRY_INPUT: &str = "continue";

#[derive(Clone, Debug, PartialEq, Eq)]
struct StopKey {
    stop: &'static str,
    epoch: u64,
    input: u64,
    /// A new parent starts a new stop: it owes the whole delay to that parent.
    managed: bool,
}

impl Tracker {
    pub(crate) fn stalled(&self, pty: &str, activity: &Activity) -> bool {
        self.seen
            .get(pty)
            .is_some_and(|s| s.flagged && s.activity == *activity)
    }

    /// True when this ended a flagged stall. Private: [`restart_silence`] is
    /// the only writer, because the change must reach the publisher.
    fn restart(&mut self, pty: &str) -> bool {
        self.seen.remove(pty).is_some_and(|s| s.flagged)
    }

    fn observe(&mut self, pty: &str, activity: Activity, now: u64, delay: u64) -> bool {
        let silence = self.seen.entry(pty.into()).or_insert_with(|| Silence {
            activity: activity.clone(),
            since: now,
            flagged: false,
        });
        if silence.activity != activity {
            *silence = Silence {
                activity,
                since: now,
                flagged: false,
            };
        }
        if !silence.flagged && now.saturating_sub(silence.since) >= delay {
            silence.flagged = true;
            return true;
        }
        false
    }
}

/// Start a new clock only when the observed value changes. Callers own their
/// separate timer maps and decide what elapsed time means.
pub(crate) fn stable_since<K: PartialEq + Clone>(
    seen: &mut HashMap<String, (K, u64)>,
    id: &str,
    value: K,
    now: u64,
) -> u64 {
    let entry = seen
        .entry(id.into())
        .or_insert_with(|| (value.clone(), now));
    if entry.0 != value {
        *entry = (value, now);
    }
    entry.1
}

/// A hook post or an accepted report is activity with no terminal output: the
/// silence of `pty` starts again at the next sweep. Ending a flagged stall
/// moves the published `stalled`, so the setter pulses the publisher.
pub(crate) fn restart_silence(state: &AppState, pty: &str) {
    if state.agent_reports.health.lock().restart(pty) {
        state.touch_session_inputs(pty);
    }
}

/// A stall the sweep has already flagged for the current activity of `pty`.
#[cfg(test)]
pub(crate) fn flag_stall_for_test(state: &AppState, pty: &str, epoch: u64) {
    let activity = activity(state, pty, epoch);
    state.agent_reports.health.lock().seen.insert(
        pty.into(),
        Silence {
            activity,
            since: 0,
            flagged: true,
        },
    );
}

pub(crate) fn configured_delay_ms() -> u64 {
    std::env::var("TUIC_AGENT_STALL_MINUTES")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(30)
        .saturating_mul(60_000)
}

/// One silence rule for every agent session (story 3050): only an agent that
/// claims to work can stall. An idle agent waits for its user, and the stop of
/// a managed child is reported by [`report_stops`]. `queued` counts: commands
/// queue behind a busy agent, the stall nudge included.
pub(crate) fn eligible(view: &AgentReportView) -> bool {
    matches!(
        view.stage.as_deref(),
        Some("working" | "queued" | "stalled")
    )
}

/// A worker that holds a BLOCKED report for its parent is waiting for it,
/// not silent, until the parent answers (story 2748). Background work is not
/// exempt: a hung command must still reach the parent, which decides the stop.
// DEFERRED (2026-12-25) — generic parent mail has no handled-decision
// acknowledgement for a bounded BLOCKED reminder. Bot hand receipts already
// remind once through their disposition contract; choose the generic contract first.
fn waiting(state: &AppState, peer: &str) -> bool {
    state
        .child_obligations
        .get(peer)
        .is_some_and(|o| o.status == Owed::Blocked)
}

pub(crate) fn activity(state: &AppState, pty: &str, epoch: u64) -> Activity {
    Activity {
        epoch,
        input: state
            .session_maps
            .last_input_ms
            .get(pty)
            .map(|t| t.load(Ordering::Acquire))
            .unwrap_or(0),
        output: state
            .session_maps
            .last_output_ms
            .get(pty)
            .map(|t| t.load(Ordering::Acquire))
            .unwrap_or(0),
    }
}

/// Every live session with the identity its rows report, managed or opened by
/// hand. A session without a registered identity is addressed by its PTY id,
/// as `live_pty_for_peer` resolves it.
fn live_sessions(state: &AppState) -> Vec<(String, String)> {
    let by_pty = crate::mcp_http::session::live_tuic_sessions_by_pty(state);
    let ptys: Vec<String> = state
        .session_maps
        .sessions
        .iter()
        .map(|s| s.key().clone())
        .collect();
    ptys.into_iter()
        .map(|pty| {
            (
                by_pty.get(&pty).cloned().unwrap_or_else(|| pty.clone()),
                pty,
            )
        })
        .collect()
}

pub(crate) fn sweep(state: &Arc<AppState>, now: u64, delay: u64) {
    let peers = live_sessions(state);
    let live: std::collections::HashSet<_> = peers.iter().map(|(_, pty)| pty.as_str()).collect();
    state
        .agent_reports
        .health
        .lock()
        .seen
        .retain(|pty, _| delay > 0 && live.contains(pty.as_str()));
    if delay == 0 {
        return;
    }
    for (peer, pty) in peers {
        if state.session_maps.exit_codes.contains_key(&pty) {
            continue;
        }
        let snapshot = state.session_state_with_shell(&pty);
        let view = state
            .agent_reports
            .view(state, &pty, Some(&peer), snapshot.as_ref());
        if !eligible(&view) || waiting(state, &peer) {
            state.agent_reports.health.lock().seen.remove(&pty);
            continue;
        }
        let epoch = |s: Option<&crate::state::SessionState>| s.map_or(0, |s| s.turn_epoch);
        let key = activity(state, &pty, epoch(snapshot.as_ref()));
        let newly_stalled = state
            .agent_reports
            .health
            .lock()
            .observe(&pty, key, now, delay);
        if newly_stalled {
            // `stalled` is an input written by this sweep: every client renders
            // it from the published session state.
            state.touch_session_inputs(&pty);
            // Parent mail and the nudge belong to managed children only.
            if !state.session_maps.session_parent.contains_key(&pty) {
                continue;
            }
            let reported = state
                .child_obligations
                .get(&peer)
                .is_some_and(|o| o.status == Owed::Reported);
            // A worker that already reported RESULT would only resend it, TUIC
            // never types a notice into a Codex composer, and a worker whose
            // caller has not registered cannot address a parent. That caller
            // still gets the mail below: a stall is flagged once, and its
            // placeholder inbox moves to it when it registers.
            let nudge =
                !reported && state.has_parent(&pty) && !crate::pty::is_codex_session(state, &pty);
            // Recovery never stops the PTY: silence is not proof of a hang, and
            // a stop loses work in progress. Nudge the worker, tell the parent,
            // and leave the stop to an explicit parent decision.
            crate::pty::push_state_change_to_parent(
                state,
                &pty,
                serde_json::json!({
                    "type":"state_change", "state":"stalled", "reason":"no_report_or_output",
                    "session_id":pty, "tuic_session":peer, "threshold_ms":delay,
                    "recovery":if nudge { "nudged_worker" } else { "parent_decides" },
                    "background_work":snapshot.as_ref().is_some_and(|s| s.background_work),
                    "stop":format!("session action=kill session_id={pty}"),
                }),
            );
            if nudge {
                crate::pty::nudge_stalled_pty(state, &pty, delay);
            }
        }
    }
}

/// The stop state of a managed child. An idle composer with background work
/// is not a stop, but an explicit dialog or error can still be reported.
/// An idle agent whose typed input is still unconfirmed is `not_started`: TUIC
/// has no proof of a turn that could end. The mark is not proof of the reverse:
/// other evidence, such as an explicit idle frame, can clear it before the first
/// turn, and then the idle agent counts as `ended_without_result`.
/// Queued input defers a quiet turn end, never an explicit refusal or dialog.
fn stop_key(state: &AppState, pty: &str) -> Option<StopKey> {
    let snapshot = state.session_state_with_shell(pty)?;
    let stop = match snapshot.agent_state.as_deref()? {
        "awaiting_input" => "blocked_dialog",
        "error" => "error",
        "idle" | "completed" if snapshot.background_work => return None,
        "idle" | "completed"
            if state
                .session_maps
                .silence_states
                .get(pty)
                .is_some_and(|silence| silence.lock().injection_delivery_uncertain) =>
        {
            "not_started"
        }
        "idle" | "completed" => "ended_without_result",
        _ => return None,
    };
    if matches!(stop, "ended_without_result" | "not_started")
        && crate::pty::queued_command_count(state, pty) > 0
    {
        return None;
    }
    // Output is not activity here: a user status line or a waiting dialog
    // repaints by itself. A new turn moves the agent state, epoch or input.
    Some(StopKey {
        stop,
        managed: state.has_parent(pty),
        epoch: snapshot.turn_epoch,
        input: state
            .session_maps
            .last_input_ms
            .get(pty)
            .map(|t| t.load(Ordering::Acquire))
            .unwrap_or(0),
    })
}

/// The stop that `pty` shows now and the sweep time since which it shows it.
fn observe_stop(state: &AppState, pty: &str, now: u64) -> Option<(StopKey, u64)> {
    let key = (!state.session_maps.exit_codes.contains_key(pty))
        .then(|| stop_key(state, pty))
        .flatten();
    let mut tracker = state.agent_reports.health.lock();
    let Some(key) = key else {
        tracker.stops.remove(pty);
        return None;
    };
    let since = stable_since(&mut tracker.stops, pty, key.clone(), now);
    Some((key, since))
}

/// An agent that ended its turn to wait on its own `tuic bg` job, on a background
/// subagent or on a background command of the agent (a hooked agent reads idle
/// then) has not stopped. An unreadable process list cannot prove that none runs. A background
/// command started in the agent's first minute counts too: the startup window
/// never exempts a tool shell (`started_with_agent`).
fn waits_on_own_work(
    state: &AppState,
    peer: &str,
    pty: &str,
    processes: &mut dyn FnMut() -> Option<Vec<crate::pty::ProcessTreeEntry>>,
) -> bool {
    crate::idle_close::bg_wake_blocks_close(peer)
        || state
            .session_maps
            .session_states
            .get(pty)
            .is_some_and(|session| session.subagent_running)
        || processes().is_none_or(|processes| {
            let agent = state
                .session_maps
                .session_states
                .get(pty)
                .and_then(|s| s.agent_type.clone())
                .unwrap_or_default();
            crate::pty::sleep_work_in_snapshot(state, pty, peer, &agent, &processes)
        })
}

/// True when the agent of `pty` ran a turn and ended it with nothing left to do:
/// the silent turn end of [`report_stops`], for a session that owes no report.
/// An idle screen without a turn (a prompt not taken yet) is not such an end.
pub(crate) fn turn_finished(
    state: &AppState,
    pty: &str,
    processes: &mut dyn FnMut() -> Option<Vec<crate::pty::ProcessTreeEntry>>,
) -> bool {
    let Some(key) = stop_key(state, pty).filter(|key| key.stop == "ended_without_result") else {
        return false;
    };
    let settled = {
        let tracker = state.agent_reports.health.lock();
        tracker.stops.get(pty).is_some_and(|(seen, since)| {
            *seen == key && tracker.swept_at.saturating_sub(*since) >= IDLE_STOP_MS
        })
    };
    let ran_a_turn = || {
        crate::pty::agent_turn_started_after(state, pty, 0)
            || state
                .session_state_with_shell(pty)
                .is_some_and(|s| s.agent_state.as_deref() == Some("completed"))
    };
    if !settled || !ran_a_turn() {
        return false;
    }
    let peer = crate::launch_service::session::live_tuic_session_for_pty(state, pty)
        .unwrap_or_else(|| pty.to_owned());
    !waits_on_own_work(state, &peer, pty, processes) && stop_key(state, pty).as_ref() == Some(&key)
}

/// Send one typed `child_report` for each managed child that stopped while it
/// still owes its parent a report (story 3014). Runs on the maintenance sweep;
/// `processes` is the machine process list, read only for a due idle stop.
pub(crate) fn report_stops(
    state: &Arc<AppState>,
    now: u64,
    processes: &mut dyn FnMut() -> Option<Vec<crate::pty::ProcessTreeEntry>>,
) {
    let (children, others): (Vec<_>, Vec<_>) = live_sessions(state)
        .into_iter()
        .partition(|(_, pty)| state.has_parent(pty));
    {
        let mut tracker = state.agent_reports.health.lock();
        tracker.swept_at = now;
        tracker
            .stops
            .retain(|pty, _| children.iter().chain(&others).any(|(_, live)| live == pty));
        tracker
            .outages
            .retain(|pty, _| children.iter().chain(&others).any(|(_, live)| live == pty));
        tracker
            .questions
            .retain(|peer, _| children.iter().any(|(child, _)| child == peer));
        tracker
            .provider_recoveries
            .retain(|pty, _| children.iter().any(|(_, live)| live == pty));
    }
    for (_, pty) in children.iter().chain(&others) {
        wake_after_outage(state, pty, now);
    }
    // A session without a parent owes no report; `turn_finished` reads its clock.
    for (_, pty) in others {
        observe_stop(state, &pty, now);
    }
    for (peer, pty) in children {
        // A resumed agent's startup output also reads as working: only a new
        // task or the child's own mail settles an unknown obligation.
        if obligation_unknown(state, &peer) {
            continue;
        }
        if report_provider_recovery(state, &peer, &pty, now) {
            // Recovery owns its retries; never synthesize a stop or a new turn.
            state.agent_reports.health.lock().stops.remove(&pty);
            continue;
        }
        let Some((key, since)) = observe_stop(state, &pty, now) else {
            continue;
        };
        let step = match key.stop {
            // TUIC never types a notice into a Codex composer: report at once.
            "ended_without_result" if !crate::pty::is_codex_session(state, &pty) => {
                Some("reprompt")
            }
            "error" => Some("retry"),
            _ => None,
        }
        .filter(|_| recovery_available(state, &peer));
        let delay = match (key.stop, step) {
            ("blocked_dialog", _) => DIALOG_STOP_MS,
            ("error", Some(_)) => RETRY_STOP_MS,
            ("not_started", _) => {
                crate::launch_service::identity::INITIAL_PROMPT_DELIVERY_TIMEOUT.as_millis() as u64
            }
            _ => IDLE_STOP_MS,
        };
        if now.saturating_sub(since) < delay
            || (key.stop != "blocked_dialog" && !obligation_open(state, &peer))
            || state
                .agent_reports
                .health
                .lock()
                .delivery_checks
                .contains_key(&peer)
        {
            continue;
        }
        if matches!(key.stop, "ended_without_result" | "not_started")
            && waits_on_own_work(state, &peer, &pty, processes)
        {
            continue;
        }
        if stop_key(state, &pty).as_ref() != Some(&key) {
            continue;
        }
        let snapshot = state
            .session_maps
            .session_states
            .get(&pty)
            .map(|s| s.clone());
        if key.stop == "blocked_dialog" {
            if let Some(snapshot) = state.session_state_with_shell(&pty) {
                report_question(state, &peer, &pty, &snapshot);
            }
            continue;
        }
        let detail = serde_json::json!({
            "reason": snapshot.as_ref().and_then(|s| s.last_error.clone()),
        });
        let Some(step) = step else {
            if key.stop == "not_started" {
                // The obligation stays open, so this stop has no other end: it
                // is never due again until the child's state or input changes.
                state
                    .agent_reports
                    .health
                    .lock()
                    .stops
                    .insert(pty.clone(), (key.clone(), u64::MAX));
            }
            send_child_report(
                state,
                &ChildReportIdentity::capture(state, &peer, &pty),
                &pty,
                key.stop,
                detail,
                None,
            );
            continue;
        };
        // The step restarts the stop window: a step that never reached the
        // composer is a second failure one window later, not a loop.
        state
            .agent_reports
            .health
            .lock()
            .stops
            .insert(pty.clone(), (key.clone(), now));
        let identity = ChildReportIdentity::capture(state, &peer, &pty);
        if step == "reprompt" && state.agent_reports.last_is_waiting(&peer) {
            reprompt_waiting_child(state, identity, pty, detail);
            continue;
        }
        send_child_report(state, &identity, &pty, key.stop, detail, Some(step));
        if step == "reprompt" {
            crate::pty::nudge_pty(state, &pty, REPROMPT.into());
        } else {
            retry_refused_turn(state, &pty);
        }
    }
}

/// Offer waiting mail again to an agent whose turn ended on a network or server
/// error (story 3953). The other wakes stay held behind the failed turn, because each
/// idle edge would type them again during the outage.
fn wake_after_outage(state: &Arc<AppState>, pty: &str, now: u64) {
    let in_outage = state
        .session_maps
        .session_states
        .get(pty)
        .is_some_and(|s| s.failed_in_outage());
    let idle = state
        .session_maps
        .shell_states
        .get(pty)
        .is_some_and(|s| s.load(Ordering::Acquire) == crate::pty::SHELL_IDLE);
    if !idle {
        return;
    }
    {
        let mut health = state.agent_reports.health.lock();
        if !in_outage {
            health.outages.remove(pty);
            return;
        }
        let outage = health.outages.entry(pty.to_owned()).or_default();
        let wait = OUTAGE_WAKE_MS[outage.wakes.min(OUTAGE_WAKE_MS.len() - 1)];
        if now < *outage.due.get_or_insert(now + wait) {
            return;
        }
    }
    if crate::api_retry::is_pending(state, pty) || crate::pty::outage_wake(state, pty).is_none() {
        return;
    }
    if let Some(outage) = state.agent_reports.health.lock().outages.get_mut(pty) {
        outage.wakes += 1;
        outage.due = None;
    }
    let (state, pty) = (Arc::clone(state), pty.to_owned());
    crate::pty::spawn_injection_job(move || crate::pty::type_outage_wake(&state, &pty));
}

/// True while the child is in live provider recovery. The existing maintenance
/// sweep, not provider/model output, delivers one parent alarm at five minutes.
fn report_provider_recovery(state: &Arc<AppState>, peer: &str, pty: &str, now: u64) -> bool {
    let recovery = (!state.session_maps.exit_codes.contains_key(pty))
        .then(|| {
            state
                .session_maps
                .session_states
                .get(pty)
                .and_then(|snapshot| snapshot.provider_recovery.clone())
        })
        .flatten();
    let Some(recovery) = recovery else {
        state
            .agent_reports
            .health
            .lock()
            .provider_recoveries
            .remove(pty);
        return false;
    };
    let started_at = {
        let mut tracker = state.agent_reports.health.lock();
        // The first sweep starts a host-observed alarm rather than claiming
        // an unseen outage age.
        let alarm = tracker
            .provider_recoveries
            .entry(pty.to_owned())
            .or_insert_with(|| ProviderRecoveryAlarm {
                started_at_ms: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
                awake_since: None,
                reported: false,
            });
        let since = *alarm.awake_since.get_or_insert(now);
        if alarm.reported || now.saturating_sub(since) < 5 * 60 * 1000 {
            return true;
        }
        alarm.reported = true;
        alarm.started_at_ms
    };
    // This is a notice on the existing parent channel, not the terminal RESULT:
    // do not close the child's obligation or submit input to its busy composer.
    crate::pty::push_state_change_to_parent(
        state,
        pty,
        serde_json::json!({
            "type": "child_report", "state": "recovering", "session_id": pty,
            "tuic_session": peer,
            "name": state.peer_agents.get(peer).map(|child| child.name.clone()),
            "recovery": "continuing",
            "detail": {
                "started_at_ms": started_at,
                "cause": recovery.cause.unwrap_or_else(|| "Provider error unavailable: this ego snapshot has no cause.".into()),
            },
        }),
    );
    true
}

/// Consume a native question without changing its wait or the work obligation.
/// The snapshot publisher invokes this on the first structured card; the stable
/// dialog sweep invokes the same path for agents without structured questions.
pub(crate) fn report_question(
    state: &Arc<AppState>,
    peer: &str,
    pty: &str,
    snapshot: &crate::state::SessionState,
) {
    if !snapshot.awaiting_input || !state.has_parent(pty) {
        return;
    }
    let (question, text) = question_identity(snapshot);
    // The publisher calls this on every snapshot of a waiting child; a question
    // already notified needs no database transaction.
    if state
        .agent_reports
        .health
        .lock()
        .questions
        .get(peer)
        .is_some_and(|(_, notified)| *notified == question)
    {
        return;
    }
    let obligation = state
        .child_obligations
        .get(peer)
        .map(|o| o.opened_by.clone())
        .unwrap_or_else(|| SPAWN_OBLIGATION.into());
    let source = format!("session:{peer}/question:{question}");
    let (receipt, attempt) = match crate::bots::handoff_attempts::question_at(
        &crate::db::path(crate::db::TUIC_DB),
        peer,
        &question,
        &text,
        &source,
        crate::db::retention::now_ms(),
    ) {
        Ok(Some((_, _, false))) => return,
        Ok(Some((receipt, attempt, true))) => (Some(receipt), attempt),
        Ok(None) => (None, obligation),
        Err(error) => {
            tracing::error!(%peer, %error, "Cannot retain child question; leaving fallback armed");
            return;
        }
    };
    {
        let mut health = state.agent_reports.health.lock();
        let key = (attempt.clone(), question.clone());
        if health.questions.get(peer) == Some(&key) {
            return;
        }
        health.questions.insert(peer.into(), key);
    }
    crate::pty::push_state_change_to_parent(
        state,
        pty,
        serde_json::json!({
            "type":"child_question", "state":"blocked_dialog", "session_id":pty,
            "tuic_session":peer, "receipt":receipt, "attempt":attempt, "question_id":question,
            "question":text, "source_ref":source,
            "name":state.peer_agents.get(peer).map(|p| p.name.clone()),
            "detail":{"on":text},
        }),
    );
    crate::boss_attention::changed(state);
}

/// A queued native-question wake must not answer a question already settled.
pub(crate) fn question_is_current(state: &AppState, pty: &str, question: &str) -> bool {
    let peer = crate::mcp_http::session::live_tuic_sessions_by_pty(state)
        .get(pty)
        .cloned()
        .unwrap_or_else(|| pty.into());
    if matches!(
        crate::bots::handoff_attempts::question_pending_at(
            &crate::db::path(crate::db::TUIC_DB),
            &peer,
            question
        ),
        Ok(Some(false))
    ) {
        return false;
    }
    state.session_state_with_shell(pty).is_some_and(|snapshot| {
        snapshot.awaiting_input && question_identity(&snapshot).0 == question
    })
}

/// The question id and text of a waiting child. A dialog without a structured
/// wait request is keyed by its turn epoch and text.
fn question_identity(snapshot: &crate::state::SessionState) -> (String, String) {
    let text = snapshot
        .question_card
        .as_ref()
        .map(|card| card.text())
        .filter(|text| !text.trim().is_empty())
        .or_else(|| snapshot.question_text.clone())
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| "The child is waiting on a dialog; inspect its terminal.".into());
    let id = snapshot
        .wait_request
        .clone()
        .unwrap_or_else(|| format!("dialog:{}:{text}", snapshot.turn_epoch));
    (id, text)
}

pub(crate) fn mail_is_current(state: &AppState, message: &crate::state::AgentMessage) -> bool {
    mail_content_is_current(state, &message.id, &message.content)
}

pub(crate) fn mail_content_is_current(state: &AppState, id: &str, content: &str) -> bool {
    if !id.starts_with(crate::state::LIFECYCLE_MSG_ID_PREFIX) {
        return true;
    }
    let Ok(payload) = serde_json::from_str::<serde_json::Value>(content) else {
        return true;
    };
    if payload["type"] != "child_question" {
        return true;
    }
    match (
        payload["session_id"].as_str(),
        payload["question_id"].as_str(),
    ) {
        (Some(pty), Some(question)) => question_is_current(state, pty, question),
        _ => false,
    }
}

pub(crate) fn obligation_open(state: &AppState, peer: &str) -> bool {
    state
        .child_obligations
        .get(peer)
        .is_none_or(|obligation| obligation.status == Owed::Open && !obligation.unknown)
}

fn recovery_available(state: &AppState, peer: &str) -> bool {
    state
        .child_obligations
        .get(peer)
        .is_none_or(|obligation| !obligation.recovered && !obligation.unknown)
}

const REPROMPT: &str = "[TUIC] Your turn ended without a RESULT or BLOCKED report to your parent. Continue the task, or send that report now.";

/// The mail that a waiting child read can be an acknowledgement. The child gets
/// the reprompt first, and the parent hears of it if the child ends silently
/// again. A reprompt that was not typed, for example behind a draft, stays
/// queued and hides that second end from `stop_key`: the parent is told at once.
fn reprompt_waiting_child(
    state: &Arc<AppState>,
    identity: ChildReportIdentity,
    pty: String,
    detail: serde_json::Value,
) {
    state
        .child_obligations
        .entry(identity.peer.clone())
        .or_insert_with(|| Obligation::open(SPAWN_OBLIGATION))
        .recovered = true;
    let state = Arc::clone(state);
    crate::pty::spawn_injection_job(move || {
        let outcome = crate::pty::deliver_notice_to_managed_pty(&state, &pty, REPROMPT);
        if outcome != crate::pty::PtyDelivery::Typed {
            send_child_report(
                &state,
                &identity,
                &pty,
                "ended_without_result",
                detail,
                Some("reprompt"),
            );
        }
    });
}

/// Type one `continue` into a child whose turn was refused, through the agent
/// writer that the provider-recovery retry uses. Only while the refusal still
/// holds an idle, empty composer: never over a new turn or a user's draft.
fn retry_refused_turn(state: &Arc<AppState>, pty: &str) {
    let state = Arc::clone(state);
    let pty = pty.to_owned();
    crate::pty::spawn_injection_job(move || {
        let transaction = state.input_transaction(&pty);
        let _input = transaction.lock();
        let refused = state
            .session_maps
            .session_states
            .get(&pty)
            .is_some_and(|s| s.agent_error);
        let idle = state
            .session_maps
            .shell_states
            .get(&pty)
            .is_some_and(|s| s.load(Ordering::Acquire) == crate::pty::SHELL_IDLE);
        let drafting = state
            .session_maps
            .input_buffers
            .get(&pty)
            .is_some_and(|buffer| !buffer.lock().content().is_empty());
        if !refused || !idle || drafting {
            return;
        }
        match crate::pty::write_agent_command_to_pty(&state, &pty, RETRY_INPUT) {
            // Recording the line clears the refusal mark and starts the turn.
            Ok(()) => crate::pty::record_automatic_line(&state, &pty, RETRY_INPUT.into(), -1),
            Err(error) => tracing::warn!(session_id = %pty, %error, "child retry not typed"),
        }
    });
}

/// Identity needed after SessionClosed and live binding teardown.
pub(crate) struct ChildReportIdentity {
    pub(crate) peer: String,
    agent: Option<Arc<str>>,
    name: Option<String>,
    pub(crate) work_item: Option<crate::bots::work::WorkItemRef>,
}

impl ChildReportIdentity {
    fn capture(state: &AppState, peer: &str, pty: &str) -> Self {
        Self {
            peer: peer.to_owned(),
            agent: state
                .session_maps
                .session_states
                .get(pty)
                .and_then(|s| s.agent_type.clone()),
            name: state.peer_agents.get(peer).map(|p| p.name.clone()),
            work_item: state.agent_reports.last_work_item(state, peer),
        }
    }

    pub(crate) fn for_exit(state: &AppState, pty: &str) -> Self {
        let peer = crate::mcp_http::session::live_tuic_sessions_by_pty(state)
            .remove(pty)
            .unwrap_or_else(|| pty.to_owned());
        Self::capture(state, &peer, pty)
    }
}

/// Report an unrequested process exit while the stable peer owes a report.
pub(crate) fn report_exit(
    state: &Arc<AppState>,
    pty: &str,
    exit_code: Option<i32>,
    identity: &ChildReportIdentity,
) -> bool {
    let reported = identity.agent.is_some()
        && state.session_maps.session_parent.contains_key(pty)
        && !state.session_maps.exit_reasons.contains_key(pty)
        && send_child_report(
            state,
            identity,
            pty,
            "dead",
            serde_json::json!({ "exit_code": exit_code }),
            None,
        );
    // Suspend ends a process, not its task. A late EOF must not erase the
    // obligation restored on its replacement PTY.
    if !state
        .session_maps
        .exit_reasons
        .get(pty)
        .is_some_and(|reason| matches!(reason.value().as_str(), "suspended" | "app_quit"))
    {
        state.child_obligations.remove(&identity.peer);
    }
    reported
}

/// Terminal and automatic-step `child_report` mail. Closing the obligation first makes
/// the report at most one per task, whichever stop reaches it. With a recovery
/// `step`, the mail is a notice of that step instead: the obligation stays open
/// and records the step, so the next stop is the report. `not_started` also keeps
/// it open: a child that starts later still owes the report of that turn.
fn send_child_report(
    state: &Arc<AppState>,
    identity: &ChildReportIdentity,
    pty: &str,
    stop: &str,
    detail: serde_json::Value,
    step: Option<&str>,
) -> bool {
    let peer = &identity.peer;
    let (opened_by, recovery) = {
        let mut obligation = state
            .child_obligations
            .entry(peer.to_owned())
            .or_insert_with(|| Obligation::open(SPAWN_OBLIGATION));
        if obligation.status != Owed::Open || obligation.unknown {
            return false;
        }
        let recovery = match step {
            Some(step) => {
                obligation.recovered = true;
                step
            }
            None if stop == "not_started" => "none",
            None => {
                obligation.status = Owed::Settled;
                if obligation.recovered {
                    "exhausted"
                } else {
                    "none"
                }
            }
        };
        (obligation.opened_by.clone(), recovery)
    };
    let resume_id = state
        .suspend_metadata
        .get(pty)
        .and_then(|m| m["agentSessionId"].as_str().map(str::to_owned));
    crate::pty::push_state_change_to_parent(
        state,
        pty,
        serde_json::json!({
            "type": "child_report", "state": stop,
            "session_id": pty, "tuic_session": peer,
            "name": identity.name,
            "work_item": identity.work_item,
            "obligation": opened_by,
            "recovery": recovery,
            "detail": detail,
            "last_text": last_text(state, pty, identity.agent.as_deref()),
            "resume": { "agent": identity.agent, "id": resume_id, "tuic_session": peer },
        }),
    );
    true
}

const LAST_TEXT_BYTES: usize = 2048;

/// The agent's last screen text above its input box, at most 2 KB. The status
/// line below the input box is user configuration, not agent output.
fn last_text(state: &AppState, pty: &str, agent: Option<&str>) -> String {
    // Copy the rows so cutoff, joining and clipping run without the VT lock.
    let Some(rows) = state
        .grid
        .vt_log_buffers
        .get(pty)
        .map(|vt| vt.lock().screen_rows())
    else {
        return String::new();
    };
    // These two write the answer below the repeated prompt (#3890-a070).
    let cutoff = match agent {
        Some("opencode" | "goose") => crate::chrome::find_agent_chrome_cutoff(&rows, agent),
        _ => crate::chrome::find_chrome_cutoff(&rows),
    };
    let end = cutoff.unwrap_or(rows.len());
    let text = rows[..end].join("\n");
    let text = text.trim_end();
    let mut start = text.len().saturating_sub(LAST_TEXT_BYTES);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].trim_start_matches('\n').to_owned()
}

/// How long a parent mail to an idle managed child may wait for the child's
/// turn before the parent learns that it did not start one (story 3015).
pub(crate) const MAIL_TURN_DEADLINE: std::time::Duration = std::time::Duration::from_secs(20);

/// One mail from a parent to its idle managed child, waiting for its verdict.
pub(crate) struct MailDelivery {
    pub(crate) peer: String,
    pub(crate) pty: String,
    pub(crate) message_id: String,
    pub(crate) message_timestamp: u64,
    /// Output-ring position before the wake, the busy-edge boundary.
    pub(crate) offset: u64,
}

/// Arm one timer for this mail. A child that starts no turn and reads no mail
/// before `deadline` makes its parent receive one `delivery_failed` notice. The
/// stop report for the child waits for this verdict, so the parent does not
/// read a delivery failure as a finished task.
pub(crate) fn watch_mail_delivery(
    state: &Arc<AppState>,
    delivery: MailDelivery,
    deadline: std::time::Duration,
) -> bool {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return false;
    };
    *state
        .agent_reports
        .health
        .lock()
        .delivery_checks
        .entry(delivery.peer.clone())
        .or_default() += 1;
    let state = Arc::clone(state);
    runtime.spawn(async move {
        tokio::time::sleep(deadline).await;
        settle_mail_delivery(&state, &delivery);
    });
    true
}

fn settle_mail_delivery(state: &Arc<AppState>, delivery: &MailDelivery) {
    {
        let mut tracker = state.agent_reports.health.lock();
        if let Some(count) = tracker.delivery_checks.get_mut(&delivery.peer) {
            *count -= 1;
            if *count == 0 {
                tracker.delivery_checks.remove(&delivery.peer);
            }
        }
    }
    let cursor = state
        .agent_read_cursor
        .get(&delivery.peer)
        .map(|cursor| *cursor)
        .unwrap_or(0);
    if cursor >= delivery.message_timestamp
        || crate::pty::agent_turn_started_after(state, &delivery.pty, delivery.offset)
    {
        return;
    }
    let reason = crate::pty::mail_wake_failure_reason(state, &delivery.pty);
    let pending = state.agent_inbox.get(&delivery.peer).map_or(0, |inbox| {
        inbox.iter().filter(|m| m.timestamp > cursor).count()
    });
    // The child never took this task, so it owes no report for it: the
    // delivery failure replaces the stop report.
    if let Some(mut obligation) = state.child_obligations.get_mut(&delivery.peer)
        && obligation.opened_by == delivery.message_id
        && obligation.status == Owed::Open
    {
        obligation.status = Owed::Settled;
    }
    crate::pty::push_state_change_to_parent(
        state,
        &delivery.pty,
        serde_json::json!({
            "type": "delivery_failed", "reason": reason,
            "message_id": delivery.message_id, "pending": pending,
            "session_id": delivery.pty, "tuic_session": delivery.peer,
            "name": state.peer_agents.get(&delivery.peer).map(|p| p.name.clone()),
        }),
    );
}

/// Retained open obligations are evidence of owed reports, not of worker failure.
pub(crate) fn interrupted_workers(state: &AppState, bot: &str) -> Vec<(String, String)> {
    let mut saved_names = std::collections::HashMap::new();
    if let Some(repos) = crate::config::load_repositories()
        .get_mut("repos")
        .and_then(|v| v.as_object_mut())
    {
        for repo in repos.values_mut() {
            crate::config::visit_saved_terminals(repo, |tab| {
                if let (Some(peer), Some(name)) =
                    (tab["tuicSession"].as_str(), tab["name"].as_str())
                {
                    saved_names.insert(peer.to_owned(), name.to_owned());
                }
            });
        }
    }
    let mut workers = Vec::new();
    for obligation in &state.child_obligations {
        if !matches!(obligation.status, Owed::Open | Owed::Blocked) || obligation.unknown {
            continue;
        }
        let peer = obligation.key();
        if state
            .session_maps
            .session_parent
            .get(peer)
            .is_none_or(|parent| parent.value() != bot)
            || state.live_pty_for_peer(peer).is_some()
            || state
                .acp
                .peer_snapshot(peer)
                .is_some_and(|s| s.settlement.is_none())
        {
            continue;
        }
        let name = state
            .peer_agents
            .get(peer)
            .map(|p| p.name.clone())
            .or_else(|| saved_names.get(peer).cloned())
            .unwrap_or_else(|| peer.clone());
        workers.push((
            serde_json::json!([peer, obligation.opened_by]).to_string(),
            name,
        ));
    }
    workers.sort();
    workers
}
