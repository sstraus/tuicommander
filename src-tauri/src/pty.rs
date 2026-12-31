use parking_lot::Mutex;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use serde::Serialize;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
#[cfg(feature = "desktop")]
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

use crate::input_line_buffer::{InputAction, InputLineBuffer};
use crate::output_parser::{OutputParser, ParsedEvent};
use crate::state::{
    AppState, ChangedRow, EscapeAwareBuffer, FirstRunAnswer, MAX_CONCURRENT_SESSIONS,
    OrchestratorStats, PendingReplies, PtyConfig, PtySession, Utf8ReadBuffer,
};
#[cfg(test)]
use crate::state::{OUTPUT_RING_BUFFER_CAPACITY, OutputRingBuffer};
use crate::worktree::{
    WorktreeConfig, WorktreeResult, create_worktree_with_stale_recovery, remove_worktree_internal,
};

#[cfg(test)]
mod background_completion_tests;
mod bg_wake_diagnostics;
mod claude_hooks;
mod codex_tools;
pub(crate) mod dialog_answer;
mod ego_events;
pub(crate) mod first_turn;
pub(crate) mod frame_priority;
mod grok_hooks;
mod hook_inbox;
mod injection;
mod lifecycle;
pub(crate) mod login_refusal;
mod native_wait;
#[cfg(test)]
mod native_wait_tests;
#[cfg(test)]
mod ordering_seams;
mod screen;
pub(crate) mod startup_dialog;
mod writer;

pub(crate) use hook_inbox::{HookDelivery, HookInbox, HookStamp, deliver_hook_frames};
pub(crate) use injection::*;
pub(crate) use lifecycle::*;
pub(crate) use screen::*;

#[cfg(all(test, unix))]
mod child_reaping_tests;
#[cfg(feature = "desktop")]
mod commands;
#[cfg(all(test, unix))]
mod terminal_reply_tests;
#[cfg(feature = "desktop")]
pub(crate) use commands::*;

/// Capacity of the per-session raw-byte flight recorder (story 056-7545).
/// 2 MiB ≈ several minutes of heavy agent output — enough to capture the
/// corruption window when a duplication shows up in the wild.
const PTY_RAW_RING_CAP: usize = 2 * 1024 * 1024;

/// One watcher-line batch per this window. Each batch is a Tauri event the
/// WebView main thread must deserialize and dispatch; per-chunk emission
/// starved the event loop under an output flood (`yes`), so keydown never ran
/// and Ctrl+C never reached write_pty.
const WATCHER_LINE_WINDOW: std::time::Duration = std::time::Duration::from_millis(100);

/// Emit early once this much text is batched, so a flood cannot grow the batch
/// without bound.
const WATCHER_BATCH_CAP: usize = 256 * 1024;

/// One "this session produced output" pulse per this window.
///
/// DROPPING PULSES INSIDE THE WINDOW IS CORRECT, and that is what separates this
/// from the `pty-output` throttle deleted in `cda39f31`. That one dropped chunks
/// of a byte stream whose reassembler (`LineBuffer`) carried a partial line
/// across the gap, so a drop spliced the tail of one chunk onto the head of a
/// later one and produced a line that never existed (audit F1). This pulse
/// carries no payload and is idempotent: "output happened" does not accumulate,
/// so N pulses in a window and one pulse in a window mean the same thing.
/// Nothing reassembles it, nothing can be spliced, and there is no state to
/// carry across a dropped pulse.
///
/// So do NOT "fix" this into a coalescer with a buffer behind it. There is
/// nothing for such a buffer to hold.
///
/// One per second, not the old ten: the only consumers are a last-seen timestamp
/// rendered at second resolution and a boolean unread flag that latches on the
/// first pulse.
const ACTIVITY_PULSE_WINDOW: std::time::Duration = std::time::Duration::from_secs(1);

/// Publish the native owner's open request id (`agent_question`) and its
/// payload card (`agent_hook_payload`). Written only on change, so a chunk
/// does not take the session-state write lock. A card belongs to one request
/// and never changes, so its id is the whole comparison.
fn publish_wait_request(
    state: &AppState,
    session_id: &str,
    request: Option<&str>,
    card: Option<&crate::agent_hook_payload::QuestionCard>,
) {
    let card_id = card.map(|card| card.request_id.as_str());
    let changed = state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|s| {
            s.wait_request.as_deref() != request
                || s.wait_card.as_ref().map(|card| card.request_id.as_str()) != card_id
        });
    if changed && let Some(mut session) = state.session_maps.session_states.get_mut(session_id) {
        session.wait_request = request.map(str::to_owned);
        session.wait_card = card.cloned().map(std::sync::Arc::new);
    }
}

/// Tell this session's frontends that output is flowing. Payload-free by design
/// — see [`ACTIVITY_PULSE_WINDOW`].
///
/// Dual-emitted because there is no bus→window forwarder: the desktop Tauri
/// event and the bus push are two separate writes of one signal. Desktop reads
/// `pty-activity-{id}`, browser/PWA reads the `{"type":"activity"}` frame on the
/// session WebSocket, and both arrive through `subscribePty` on the frontend.
fn emit_pty_activity(state: &AppState, session_id: &str) {
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        let _ = app.emit(
            &format!("pty-activity-{session_id}"),
            serde_json::json!({ "session_id": session_id }),
        );
    }
    state.emit_pty_event(crate::state::AppEvent::PtyActivity {
        session_id: session_id.to_string(),
    });
}

/// Rate limiter for [`emit_pty_activity`], owned by the PTY reader thread.
///
/// A struct rather than a bare `Option<Instant>` in the read loop so the
/// throttle can be driven by a test: the loop itself needs a live PTY, but the
/// decision of when a pulse is due does not.
struct ActivityPulse {
    last: Option<std::time::Instant>,
}

impl ActivityPulse {
    fn new() -> Self {
        Self { last: None }
    }

    /// Emit a pulse if one is due. `None` fires immediately, so a session that
    /// emits one short burst and then goes quiet still reports it.
    fn pulse(&mut self, state: &AppState, session_id: &str) {
        if self
            .last
            .is_none_or(|t| t.elapsed() >= ACTIVITY_PULSE_WINDOW)
        {
            emit_pty_activity(state, session_id);
            self.last = Some(std::time::Instant::now());
        }
    }
}

/// Push one batch of assembled lines to the frontends of this session.
fn emit_watcher_lines(
    state: &AppState,
    session_id: &str,
    lines: Vec<crate::output_watchers::WatcherLine>,
) {
    if lines.is_empty() {
        return;
    }
    #[cfg(feature = "desktop")]
    {
        if let Some(app) = state.app_handle.read().as_ref() {
            let _ = emit_desktop_watcher_lines(app, session_id, &lines);
        }
    }
    // The bus carries the same batch to browser/PWA clients over their session
    // WebSocket and to the SSE stream. Those are bounded broadcast channels: a
    // client that lags far enough behind loses events, and nothing replays them.
    // Batching is what keeps that theoretical — a session emits at most ten of
    // these per second regardless of how many lines match — but a browser
    // watcher is best-effort where a desktop one is not.
    state.emit_pty_event(crate::state::AppEvent::PluginWatcherLines {
        session_id: session_id.to_string(),
        lines: lines.into(),
    });
}

#[cfg(feature = "desktop")]
fn emit_desktop_watcher_lines<R: tauri::Runtime>(
    app: &AppHandle<R>,
    session_id: &str,
    lines: &[crate::output_watchers::WatcherLine],
) -> tauri::Result<()> {
    app.emit(
        &format!("pty-watcher-lines-{session_id}"),
        crate::output_watchers::WatcherLines { session_id, lines },
    )
}

/// Assemble the lines of one PTY chunk and match them against the plugin
/// OutputWatchers. Runs on the reader thread: the WebView is woken for the
/// lines that matched instead of ANSI-stripping and regex-testing every line on
/// the thread that paints the terminal (audit F3).
///
/// Rust is the only line assembler. When no watcher is registered the chunk
/// still goes through [`StreamLines`], because a watcher that registers
/// mid-line must still see that line whole — with two assemblers the line was
/// split between them and seen by neither.
fn assemble_watcher_lines(
    state: &AppState,
    session_id: &str,
    chunk: &str,
    lines: &mut crate::output_watchers::StreamLines,
    batcher: &parking_lot::Mutex<crate::output_watchers::WatcherLineBatcher>,
    eof: bool,
) {
    // One read lock for the whole chunk: the compiled set and its "I still need
    // every line" answer must come from the same snapshot, or a line published
    // between the two is matched by neither side.
    let watchers = state.plugin_output_watchers.read();
    if watchers.is_idle() {
        drop(watchers);
        lines.push_discarding(chunk);
        return;
    }
    let needs_all = watchers.needs_all_lines();
    let mut assembled = lines.push(chunk);
    // At end of stream the unterminated tail is a line too: `printf DONE` put
    // `DONE` on the wire and then exited, and nothing is coming to close it.
    if eof && let Some(tail) = lines.flush() {
        assembled.push(tail);
    }
    let mut pending = Vec::new();
    for raw_line in assembled {
        let text = crate::output_watchers::clean_line(&raw_line);
        let matched_ids = watchers.matching_ids(&text);
        if matched_ids.is_empty() && !needs_all {
            continue;
        }
        pending.push(crate::output_watchers::WatcherLine { text, matched_ids });
    }
    drop(watchers);
    if pending.is_empty() {
        return;
    }

    let now = std::time::Instant::now();
    // Emit under the batcher lock: releasing it between take and emit lets the
    // frame ticker interleave and deliver an older tail after a newer batch.
    let mut batch = batcher.lock();
    for line in pending {
        if let Some(due) = batch.push(line, now) {
            emit_watcher_lines(state, session_id, due);
        }
    }
    drop(batch);
}

/// macOS thread QoS for the interactive terminal path.
///
/// `lower_pty_child_priority` nices compiler/test workloads *down*, but on
/// Apple Silicon the scheduler is QoS-band driven: nice only reorders threads
/// *within* a band, so under a saturating `cargo build` our PTY reader, frame
/// ticker, and keystroke-write threads — all at default QoS — still waited
/// behind the compiler's many default-QoS worker threads. Raising our own
/// threads to USER_INTERACTIVE puts the interactive path in a higher band, the
/// lever that keeps typing/echo responsive under load (the native trick AppKit
/// apps get for free on the foreground GUI thread).
///
/// macOS-only: Linux/Windows have no per-thread QoS equivalent that helps here
/// (raising priority needs privilege); there we rely on lowering children.
#[cfg(target_os = "macos")]
mod thread_qos {
    use std::os::raw::{c_int, c_uint};

    /// `QOS_CLASS_USER_INTERACTIVE` from `<sys/qos.h>`.
    const QOS_CLASS_USER_INTERACTIVE: c_uint = 0x21;

    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(qos_class: c_uint, relative_priority: c_int) -> c_int;
        // NOT cfg(test): this was test-only when the only reader was a test probe,
        // but `QosBoost` reads the class in every build to restore it afterwards.
        // Leaving the gate on compiled fine under `cargo test` and broke clippy,
        // the release build and the headless `tuic-remote` binary.
        fn pthread_get_qos_class_np(
            thread: libc::pthread_t,
            qos_class: *mut c_uint,
            relative_priority: *mut c_int,
        ) -> c_int;
    }

    /// Raise the calling thread to USER_INTERACTIVE QoS. Best-effort: a failure
    /// leaves the thread at its current QoS (degraded latency, not broken), so
    /// the non-zero return is intentionally ignored.
    pub(super) fn raise_self_to_user_interactive() {
        set_self_qos(QOS_CLASS_USER_INTERACTIVE, 0);
    }

    fn set_self_qos(class: c_uint, relative_priority: c_int) {
        // SAFETY: extern "C" call with scalar args; affects only the calling thread.
        unsafe {
            pthread_set_qos_class_self_np(class, relative_priority);
        }
    }

    /// Read back the calling thread's QoS class and relative priority.
    fn current_qos() -> (c_uint, c_int) {
        let mut class: c_uint = 0;
        let mut rel: c_int = 0;
        // SAFETY: out-params point to valid stack locals; pthread_self is always valid.
        unsafe {
            pthread_get_qos_class_np(libc::pthread_self(), &mut class, &mut rel);
        }
        (class, rel)
    }

    #[cfg(test)]
    pub(super) fn current_qos_class() -> c_uint {
        current_qos().0
    }

    /// The full pair, so a test can prove the restore is exact rather than
    /// merely landing back in the same band.
    #[cfg(test)]
    pub(super) fn current_qos_pair() -> (c_uint, c_int) {
        current_qos()
    }

    /// Raises the calling thread to USER_INTERACTIVE for as long as it lives, then
    /// puts the thread back exactly where it was found.
    ///
    /// For a thread the process owns end to end — the PTY reader, the frame ticker
    /// — the plain raise is right and this is unnecessary. It exists for work that
    /// runs on a *borrowed* thread: a keystroke served by the tokio blocking pool
    /// hands its thread back when it is done, and an unrestored bump leaves that
    /// thread in the interactive band for whatever unrelated blocking work lands on
    /// it next. A few keystrokes and the pool the terminal competes against is the
    /// pool the terminal promoted.
    pub(super) struct QosBoost {
        previous: (c_uint, c_int),
    }

    impl QosBoost {
        pub(super) fn user_interactive() -> Self {
            let previous = current_qos();
            raise_self_to_user_interactive();
            Self { previous }
        }
    }

    impl Drop for QosBoost {
        fn drop(&mut self) {
            set_self_qos(self.previous.0, self.previous.1);
        }
    }
}

/// Raise the calling thread's scheduling QoS for the interactive terminal I/O
/// path. macOS-only (see [`thread_qos`]); a no-op on other platforms.
#[cfg(target_os = "macos")]
fn raise_thread_for_interactive_io() {
    thread_qos::raise_self_to_user_interactive();
}

#[cfg(not(target_os = "macos"))]
fn raise_thread_for_interactive_io() {}

/// Raise the calling thread for the duration of the returned guard, then put it
/// back. Use this — never the bare raise — on a thread the caller does not own,
/// such as one borrowed from the tokio blocking pool. See [`thread_qos::QosBoost`].
#[cfg(target_os = "macos")]
#[must_use = "the QoS is restored when the guard drops; dropping it immediately bumps nothing"]
fn interactive_io_boost() -> thread_qos::QosBoost {
    thread_qos::QosBoost::user_interactive()
}

/// The guard the other platforms have nothing to restore into. It exists so the
/// call reads identically everywhere and `#[must_use]` keeps meaning "hold this",
/// rather than degrading to a unit that a caller binds and clippy rejects.
#[cfg(not(target_os = "macos"))]
pub(crate) struct QosBoost;

#[cfg(not(target_os = "macos"))]
#[must_use = "the QoS is restored when the guard drops; dropping it immediately bumps nothing"]
fn interactive_io_boost() -> QosBoost {
    QosBoost
}

// Re-export from chrome module for use by this module and tests.
use crate::chrome::is_chrome_row;
use alacritty_terminal::vte;

use crate::chrome::{is_prompt_line, is_separator_line};

/// How many bottom screen rows to check when verifying a question candidate.
/// Wide enough to cover agent footer layouts (mode line, spinner, Wiz HUD,
/// suggest/intent blocks, trailing disclaimer text) that push the actual
/// question several rows above the prompt box.
const SCREEN_VERIFY_ROWS: usize = 20;

struct TimerIdleTransition {
    transitioned: bool,
    force_cleared_subtasks: bool,
    /// A stable Ready level still drives queued-command flushing.
    screen_confirms_idle: bool,
    /// Only a new confirmation grants another orchestrator wake budget.
    screen_newly_confirms_idle: bool,
    // Returned provenance is inspected by regression tests; production uses the transition result.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "test-observed transition provenance")
    )]
    evidence: Option<Evidence>,
    /// Terminal wake for the parent. The caller queues it on the injection
    /// worker: it sleeps the Enter gaps, which must not block a timer task.
    parent_dispatch: Option<injection::ParentLifecycleDispatch>,
}

/// Did this chunk produce real output rather than repaint rows already there?
/// Alternate-screen and inline-TUI sessions skip log capture, so their total is
/// frozen and "did not grow" is not evidence of a repaint (review #33).
fn vt_output_grew(vt: &crate::state::VtLogBuffer, total: usize, last_total: usize) -> bool {
    vt.is_alternate_screen() || vt.is_mouse_reporting() || total > last_total
}

fn try_timer_idle_transition(
    state: &AppState,
    silence: &Arc<Mutex<SilenceState>>,
    session_id: &str,
    screen_activity: AgentScreenActivity,
    agent_type: Option<&str>,
    evidence_turn_epoch: Option<u64>,
) -> TimerIdleTransition {
    let lifecycle = Arc::clone(silence);
    // Read the foreground process group before taking the lifecycle lock: the
    // probe locks the PtySession, which the reader thread holds while it takes
    // this same SilenceState.
    let nested_prompt = agent_type.is_none() && explicit_busy_is_a_nested_prompt(state, session_id);
    let (
        transitioned,
        force_cleared_subtasks,
        screen_confirms_idle,
        screen_newly_confirms_idle,
        evidence,
        parent_dispatch,
    ) = {
        let mut silence = silence.lock();
        if evidence_turn_epoch.is_some_and(|observed| {
            state
                .session_maps
                .session_states
                .get(session_id)
                .is_some_and(|session| session.turn_epoch != observed)
        }) {
            return TimerIdleTransition {
                transitioned: false,
                force_cleared_subtasks: false,
                screen_confirms_idle: false,
                screen_newly_confirms_idle: false,
                evidence: None,
                parent_dispatch: None,
            };
        }

        // Native turn truth is independent of the temporary BUSY claim used
        // to serialize Enter delivery. A local command may consume that Enter
        // without starting a model turn; only its stable empty composer can
        // release the transport claim while the native producer remains idle.
        let native_idle_claim = silence.native_state.activity() == Some(SHELL_IDLE)
            && silence.busy_source_is("user-submit");
        // Neither Codex nor Claude sends its Stop hook when Esc cancels a turn
        // or a permission dialog is rejected. Their recorded interrupt banner
        // confirms the interrupt or dialog answer we saw written.
        let banner_interrupted = matches!(agent_type, Some("codex" | "claude"))
            && screen_activity == AgentScreenActivity::Interrupted
            && (silence.interrupt_pending() || silence.dialog_answer_pending());
        if agent_type.is_some()
            && silence.native_state.activity().is_some()
            && !native_idle_claim
            && !banner_interrupted
        {
            if agent_type == Some("ego")
                && screen_activity == AgentScreenActivity::Ready
                && silence.injection_delivery_uncertain
            {
                silence.recover_uncertain_injection_on_empty_composer();
            }
            return TimerIdleTransition {
                transitioned: false,
                force_cleared_subtasks: false,
                screen_confirms_idle: silence.idle_confirmed(),
                screen_newly_confirms_idle: false,
                evidence: None,
                parent_dispatch: None,
            };
        }
        let idle_was_confirmed = silence.idle_confirmed();
        let legacy_submission_stale = screen_activity == AgentScreenActivity::Unknown
            && agent_type == Some("claude")
            && silence.unacknowledged_submission_is_stale();
        let protocol_stale =
            screen_activity == AgentScreenActivity::Ready && silence.protocol_busy_is_stale();
        let screen_confirms_idle = if native_idle_claim {
            if screen_activity == AgentScreenActivity::Ready
                && !silence.injection_delivery_uncertain
            {
                let since = *silence
                    .screen_ready_pending_since
                    .get_or_insert_with(std::time::Instant::now);
                since.elapsed() >= AGENT_READY_CONFIRM
            } else {
                silence.screen_ready_pending_since = None;
                false
            }
        } else {
            match screen_activity {
                AgentScreenActivity::Ready
                    if agent_type == Some("ego") && silence.injection_delivery_uncertain =>
                {
                    silence.recover_uncertain_injection_on_empty_composer()
                }
                AgentScreenActivity::Ready if protocol_stale => {
                    tracing::warn!(
                        session_id = %session_id,
                        activity_source = "protocol-stale",
                        "authoritative busy signal became stale on a stable ready screen"
                    );
                    silence
                        .evidence
                        .force_idle(EvidenceRank::Process, "protocol-stale");
                    true
                }
                AgentScreenActivity::Ready => silence.note_ready_screen(),
                AgentScreenActivity::Interrupted => silence.note_interrupted_screen(),
                AgentScreenActivity::Unknown => {
                    silence.note_unknown_screen();
                    false
                }
                AgentScreenActivity::Working => false,
            }
        };
        let screen_newly_confirms_idle = screen_confirms_idle && !idle_was_confirmed;
        let observed_shell = state
            .session_maps
            .shell_states
            .get(session_id)
            .map(|atom| atom.load(std::sync::atomic::Ordering::Acquire));
        // A headless agent spawn never typed a launch line, so no shell edge
        // ever marked it BUSY: the atom is still SHELL_NULL and a TUI that
        // paints no working screen (Gemini) would never reach IDLE. For an
        // agent session a screen-confirmed Ready is the same evidence that
        // releases BUSY, so it releases NULL too. A plain shell
        // (`agent_type == None`) keeps NULL until its own OSC 133 edge.
        let is_busy = observed_shell == Some(SHELL_BUSY)
            || (observed_shell == Some(SHELL_NULL) && agent_type.is_some() && screen_confirms_idle);
        let released_from = observed_shell.unwrap_or(SHELL_NULL);
        if !is_busy && screen_confirms_idle && !idle_was_confirmed {
            tracing::debug!(
                session_id,
                queued_commands = queued_command_count(state, session_id),
                "Ready confirmed after shell became idle"
            );
        }
        if !is_busy || screen_activity == AgentScreenActivity::Working {
            return TimerIdleTransition {
                transitioned: false,
                force_cleared_subtasks: false,
                screen_confirms_idle,
                screen_newly_confirms_idle,
                evidence: None,
                parent_dispatch: None,
            };
        }

        let hold_for_ready_confirmation = matches!(
            screen_activity,
            AgentScreenActivity::Ready | AgentScreenActivity::Interrupted
        ) && !screen_confirms_idle;
        let probe = if screen_confirms_idle && !native_idle_claim {
            foreground_probe(state, session_id, &lifecycle)
        } else {
            ForegroundProbe::Open
        };
        let decision = if legacy_submission_stale
            || (screen_confirms_idle && probe != ForegroundProbe::Pending)
        {
            IdleDecision::yes(evidence_turn_epoch)
        } else if screen_confirms_idle
            || (silence.explicit_busy() && !nested_prompt)
            || hold_for_ready_confirmation
            || silence.is_api_retry_active()
        {
            IdleDecision::NO
        } else {
            should_transition_idle(state, session_id)
        };
        if !decision.should_transition {
            return TimerIdleTransition {
                transitioned: false,
                force_cleared_subtasks: false,
                screen_confirms_idle,
                screen_newly_confirms_idle,
                evidence: None,
                parent_dispatch: None,
            };
        }
        if native_idle_claim {
            silence
                .evidence
                .force_idle(EvidenceRank::Protocol, "hook-idle");
        } else if probe == ForegroundProbe::Quiet {
            // The probe looked at the process table and found nothing left
            // running under the agent. That outranks the ready screen that
            // asked for it, so the turn closes on `activity_source=process`
            // rather than on `agent-ready-screen` (#771-4733) — a reader can
            // now tell a close backed by a live process observation from a
            // `protocol-stale` give-up and from a bare silence timeout.
            //
            // `force_idle`, like the two screen adapters: the `else if` chain
            // above already decided this transition is allowed, so the generic
            // busy-rank gate in `record_idle` must not re-reject it.
            silence
                .evidence
                .force_idle(EvidenceRank::Process, "process");
        }
        if legacy_submission_stale {
            silence
                .evidence
                .force_idle(EvidenceRank::Process, "submission-stale");
        } else if !screen_confirms_idle {
            // Silence-timeout evidence, forced in regardless of rank: the
            // `else if` chain above (mirroring the old checks exactly, incl.
            // `nested_prompt`) already decided this is allowed, so the generic
            // busy-rank gate in `record_idle` must not re-reject it.
            let source = if agent_type.is_none() {
                "silence-timeout-shell"
            } else {
                "silence-timeout-agent"
            };
            silence.evidence.force_idle(EvidenceRank::Silence, source);
        }
        let evidence = match decide(&silence.evidence, true, std::time::Instant::now()) {
            Some(Transition::ToIdle(evidence)) => Some(evidence),
            _ => None,
        };
        let (transitioned, parent_dispatch) = try_shell_transition_locked(
            ShellTransitionRequest {
                state,
                session_id,
                expected: released_from,
                new: SHELL_IDLE,
                notify_parent: !native_idle_claim,
                observed_turn_epoch: decision.turn_epoch,
            },
            Some(&mut silence),
            || {},
        );
        (
            transitioned,
            decision.force_cleared_subtasks,
            screen_confirms_idle,
            screen_newly_confirms_idle,
            evidence,
            parent_dispatch,
        )
    };
    TimerIdleTransition {
        transitioned,
        force_cleared_subtasks,
        screen_confirms_idle,
        screen_newly_confirms_idle,
        evidence,
        parent_dispatch,
    }
}

fn completion_adjusted_screen_activity(
    state: &AppState,
    silence: &Arc<Mutex<SilenceState>>,
    session_id: &str,
    screen_activity: AgentScreenActivity,
) -> AgentScreenActivity {
    if screen_activity != AgentScreenActivity::Working {
        return screen_activity;
    }
    // Claude may declare completion before running a blocking Stop hook, while
    // keeping an active phase marker on screen for minutes. That live marker
    // reopens the same turn in `apply_working_evidence`; only adapters whose
    // completed screen can retain a stale Working row need this downgrade.
    if state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.agent_type.as_deref() == Some("claude"))
    {
        return AgentScreenActivity::Working;
    }
    let silence = silence.lock();
    if silence
        .evidence
        .busy
        .is_some_and(|busy| busy.rank > EvidenceRank::Screen)
    {
        return AgentScreenActivity::Working;
    }
    if state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| silence.completion_declared_for_epoch(session.turn_epoch))
    {
        AgentScreenActivity::Ready
    } else {
        screen_activity
    }
}

/// Spawn the silence-detection timer thread. Shared by desktop and headless readers.
///
/// Two strategies run in priority order:
/// 1. **Screen-based**: read the terminal screen, find the last chat line above the
///    prompt box (delimited by two separator lines), check if it ends with `?`.
/// 2. **Chunk-based fallback**: use `check_silence()` with `pending_question_line`
///    for agents that don't have a prompt box (plain shell, etc.).
fn spawn_silence_timer(
    silence: Arc<Mutex<SilenceState>>,
    running: Arc<AtomicBool>,
    session_id: String,
    state: Arc<AppState>,
) {
    tokio::spawn(async move {
        // Track the inter-tick gap in WALL-CLOCK time, not `Instant`.
        // `should_transition_idle` measures idle elapsed against the wall clock
        // (`last_output_ms` is epoch millis), so sleep detection MUST use the
        // same clock. On macOS, `Instant` (mach_absolute_time) does not advance
        // while the system is asleep — an Instant-based gap stays ~1s across a
        // lid-close sleep and never detects the wake, letting the wall-clock
        // jump fire a false busy→idle (completion sound) on every terminal.
        let mut last_tick_ms = now_epoch_ms();
        while running.load(Ordering::Relaxed) {
            tokio::time::sleep(SILENCE_CHECK_INTERVAL).await;
            if !running.load(Ordering::Relaxed) {
                break;
            }

            // Sleep-wake detection: if the wall-clock gap between consecutive
            // ticks is much larger than SILENCE_CHECK_INTERVAL, the system was
            // asleep (lid closed) or the clock stepped. Reset timestamps so
            // stale elapsed times don't trigger false idle transitions /
            // completion sounds.
            let epoch_now = now_epoch_ms();
            let tick_gap = std::time::Duration::from_millis(epoch_now.saturating_sub(last_tick_ms));
            last_tick_ms = epoch_now;
            if tick_gap >= SLEEP_WAKE_GAP {
                tracing::info!(
                    source = "silence_timer",
                    session_id = %session_id,
                    gap_secs = tick_gap.as_secs(),
                    "Sleep-wake detected — resetting timestamps"
                );
                if let Some(ts) = state.session_maps.last_output_ms.get(&session_id) {
                    ts.store(epoch_now, std::sync::atomic::Ordering::Release);
                }
                {
                    let mut sl = silence.lock();
                    let now = std::time::Instant::now();
                    sl.last_output_at = now;
                    sl.last_chunk_at = now;
                    if sl.injection_delivery_uncertain {
                        // Resetting clocks is not a new composer repaint.
                        sl.injection_uncertain_since = Some(now);
                        sl.screen_ready_pending_since = None;
                    }
                }
                continue;
            }

            if orchestrator_recipient_for_pty(&state, &session_id)
                .and_then(|recipient| state.orchestrator_wake_needed_through(&recipient))
                .is_some()
            {
                silence.lock().expire_orchestrator_notice_uncertainty();
            }

            // Discovery must not depend on a frontend polling the desktop IPC.
            // Headless/manual launches need the same parser and mail eligibility.
            refresh_session_agent(&state, &session_id);
            startup_dialog::advance_managed_answer(&state, &session_id);
            first_turn::watch_startup_screen(&state, &session_id);
            crate::session_wake::observe_resumed(&state, &session_id);

            // Reconcile high-confidence screen evidence before the silence
            // fallback. Working here means Codex's presence-based status line
            // (the only screen classifier that returns Working, #446-596f); it
            // runs regardless of current state so it repairs an already-false-
            // idle session instead of merely keeping a pre-existing BUSY alive.
            // Claude/Gemini BUSY is movement-driven in the reader.
            let idle_evidence_turn_epoch = state
                .session_maps
                .session_states
                .get(&session_id)
                .map(|session| session.turn_epoch);
            let agent_type = state
                .session_maps
                .session_states
                .get(&session_id)
                .and_then(|s| s.agent_type.clone());
            // Reused from the reader chunk path (#744-138c) instead of a fresh
            // `detect_agent_screen_activity` call: with no chunk having
            // arrived since the last classification, the screen the function
            // would see is byte-identical, so the cached verdict is the same
            // answer, not a stale one. Keeps the classifier to at most one
            // call per session per `SILENCE_CHECK_INTERVAL` (previously two:
            // one here, one in the reader).
            let screen_activity = silence.lock().cached_screen_activity;
            let screen_activity =
                completion_adjusted_screen_activity(&state, &silence, &session_id, screen_activity);
            let tracked_background_work = state
                .session_maps
                .session_states
                .get(&session_id)
                .is_some_and(|session| session.background_work);
            let shell_is_busy = state
                .session_maps
                .shell_states
                .get(&session_id)
                .is_some_and(|shell| shell.load(Ordering::Acquire) == SHELL_BUSY);
            if tracked_background_work
                || (shell_is_busy
                    && matches!(
                        screen_activity,
                        AgentScreenActivity::Ready | AgentScreenActivity::Interrupted
                    ))
            {
                refresh_background_work(&state, &session_id);
            }
            if confirm_codex_stop(&state, &silence, &session_id, screen_activity) {
                // As after a hook idle in the reader: queued input may now go out.
                flush_pending_injections(&state, &session_id);
            }
            if screen_activity == AgentScreenActivity::Working {
                apply_working_evidence(&state, &silence, &session_id, epoch_now, "working-screen");
            } else {
                // Evidence mutation, silence decision, and BUSY→IDLE CAS share
                // one lifecycle transaction. A new submitted epoch therefore
                // wins before any stale Ready/Interrupted/Unknown evidence can
                // alter its SilenceState.
                let mut transition = try_timer_idle_transition(
                    &state,
                    &silence,
                    &session_id,
                    screen_activity,
                    agent_type.as_deref(),
                    idle_evidence_turn_epoch,
                );
                if let Some(dispatch) = transition.parent_dispatch.take() {
                    let state = Arc::clone(&state);
                    injection::spawn_injection_job(move || {
                        injection::dispatch_parent_lifecycle(&state, dispatch)
                    });
                }
                if transition.transitioned {
                    if transition.force_cleared_subtasks {
                        emit_active_subtasks(&state, &session_id, 0, "");
                    }
                    emit_shell_state(&state, &session_id, "idle");
                    reevaluate_orchestrator_mail_wake(&state, &session_id);
                    flush_pending_injections(&state, &session_id);
                } else if transition.screen_confirms_idle && !shell_is_busy {
                    // Silence can mark the shell idle before the Ready screen
                    // stabilizes. That later confirmation has no second shell
                    // edge, so it must retry the existing self-guarded flush.
                    if transition.screen_newly_confirms_idle {
                        reevaluate_orchestrator_mail_wake(&state, &session_id);
                    } else if let Some(recipient) =
                        orchestrator_recipient_for_pty(&state, &session_id)
                    {
                        // A stable Ready level may chase leftovers, but must not
                        // undo the NotStarted cap for an unchanged composer.
                        chase_orchestrator_mail_wake(&state, &recipient);
                    }
                    if queued_command_count(&state, &session_id) > 0 {
                        flush_pending_injections(&state, &session_id);
                    }
                }
            }

            // Update startup grace state (checks if output has settled).
            {
                let mut sl = silence.lock();
                sl.check_startup_settle();
                if sl.is_startup_grace() {
                    continue; // Still in startup burst — suppress question detection
                }
            }

            // Tool-error turn-end: `Error: Exit code N` + silence + idle shell =
            // fire playError. Re-read the shell state: the idle transition above
            // may have happened in this tick. Checked before question detection —
            // a tool error is not a question.
            let turn_ended = state
                .session_maps
                .shell_states
                .get(&session_id)
                .is_some_and(|shell| shell.load(Ordering::Acquire) != SHELL_BUSY);
            if let Some(text) = silence.lock().check_tool_error(turn_ended) {
                let parsed = ParsedEvent::ToolError { matched_text: text };
                if let Ok(json) = serde_json::to_value(&parsed) {
                    #[cfg(feature = "desktop")]
                    if let Some(app) = state.app_handle.read().as_ref() {
                        let _ = app.emit(&format!("pty-parsed-{session_id}"), &json);
                    }
                    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                        session_id: session_id.clone(),
                        parsed: json.into(),
                    });
                }
            }

            // Suggest turn-end: drain parked `suggest:` items once the shell
            // has transitioned to IDLE. The reader parks them at parse time
            // (see write_pty's emit loop); gating the drain on shell_state ==
            // IDLE makes the frontend's `pendingSuggest` race impossible —
            // the event physically cannot reach the UI before idle.
            emit_pending_suggest_if_idle(&state, &silence, &session_id);
            emit_open_intent_if_idle(&state, &silence, &session_id);

            // Retraction is a reconciliation loop, not part of the one-shot
            // question-emission gate. Once a low-confidence wait has fired,
            // `question_already_emitted` is true by design; gating this check on
            // `is_silent()` made the documented backstop unreachable forever.
            let quiet_for_retraction = silence.lock().is_quiet_for_question_retraction();
            if quiet_for_retraction {
                let active_question =
                    state
                        .session_maps
                        .session_states
                        .get(&session_id)
                        .and_then(|s| {
                            (s.awaiting_input && !s.question_confident && s.choice_prompt.is_none())
                                .then(|| s.question_text.clone())
                                .flatten()
                        });
                if let Some(active_question) = active_question {
                    let still_current =
                        state
                            .grid
                            .vt_log_buffers
                            .get(&session_id)
                            .is_some_and(|vt| {
                                vt.lock().with_screen_rows(|rows| {
                                    match current_chat_question(rows) {
                                        CurrentChatQuestion::PromptAnchored(Some(current)) => {
                                            current.trim() == active_question.trim()
                                        }
                                        CurrentChatQuestion::PromptAnchored(None) => false,
                                        CurrentChatQuestion::NoPromptAnchor => false,
                                    }
                                })
                            });
                    if !still_current {
                        emit_question_cleared_if_stale(&state, &session_id);
                    }
                }
            }

            // Chat-question heuristics, like open-dialog recovery in the reader,
            // require a live agent. Its old title can remain above the returned
            // shell prompt and must not become a new wait after ten quiet seconds.
            if agent_type.is_none() {
                silence.lock().clear_stale_question();
                emit_question_cleared_if_stale(&state, &session_id);
                continue;
            }

            // Check temporal conditions first (shared by both strategies).
            // Snapshot the epoch while holding the lifecycle mutex shared with
            // `note_submitted_input`. If input begins after this point, the
            // accumulator rejects the old-epoch Question; if it began before,
            // `suppress_user_input` makes `is_silent` false.
            let (is_silent, question_turn_epoch) = {
                let sl = silence.lock();
                let epoch = state
                    .session_maps
                    .session_states
                    .get(&session_id)
                    .map(|session| session.turn_epoch)
                    .unwrap_or(0);
                (sl.is_silent(), epoch)
            };
            if !is_silent {
                continue;
            }

            // Strategy 1: screen-based — walk upward from the prompt box looking
            // for the most recent plausible question within a bounded window.
            // This is robust to trailing non-question text between the question
            // and the prompt box (e.g. "(stopping here — waiting for your answer)").
            let current_question = state.grid.vt_log_buffers.get(&session_id).map(|vt| {
                // Keep an owned snapshot so the question scan and trace run without the VT lock.
                let rows = vt.lock().screen_rows();
                let question = current_chat_question(&rows);
                tracing::trace!(
                    session_id = %session_id,
                    found = matches!(&question, CurrentChatQuestion::PromptAnchored(Some(_))),
                    "DIAG silence_timer: screen strategy"
                );
                question
            });

            // Strategy 2: chunk-based fallback — pending_question_line + screen verify.
            let prompt_text = match current_question {
                Some(CurrentChatQuestion::PromptAnchored(Some(line))) => line,
                // A current prompt exists and later non-question content is above
                // the historical candidate. That is decisive turn-order evidence:
                // never let the fallback dig through it to resurrect an old `?`.
                Some(CurrentChatQuestion::PromptAnchored(None)) => {
                    silence.lock().clear_stale_question();
                    emit_question_cleared_if_stale(&state, &session_id);
                    continue;
                }
                Some(CurrentChatQuestion::NoPromptAnchor) | None => {
                    let question = silence.lock().check_silence();
                    match question {
                        Some(ref text) => {
                            let on_screen = state
                                .grid
                                .vt_log_buffers
                                .get(&session_id)
                                .map(|vt| {
                                    vt.lock().with_screen_rows(|rows| {
                                        verify_question_on_screen(rows, text, SCREEN_VERIFY_ROWS)
                                    })
                                })
                                .unwrap_or(false);
                            tracing::debug!(
                                session_id = %session_id,
                                question = %text,
                                on_screen = on_screen,
                                "silence_timer: chunk fallback"
                            );
                            if !on_screen {
                                silence.lock().clear_stale_question();
                                emit_question_cleared_if_stale(&state, &session_id);
                                continue;
                            }
                            text.clone()
                        }
                        None => {
                            tracing::trace!(
                                session_id = %session_id,
                                "silence_timer: silent but no question candidate"
                            );
                            emit_question_cleared_if_stale(&state, &session_id);
                            continue;
                        }
                    }
                }
            };

            // Suppress heuristics only after a hook marker was observed at
            // runtime. A persisted config flag alone can be stale after a failed
            // install or an agent-version change.
            let hook_configured = state
                .session_maps
                .session_states
                .get(&session_id)
                .map(|s| s.hook_instrumented)
                .unwrap_or(false);
            if hook_configured && silence.lock().native_state_received() {
                silence.lock().clear_stale_question();
                continue;
            }

            // Emit question event.
            silence.lock().mark_emitted(&prompt_text);
            let parsed = ParsedEvent::Question {
                prompt_text: prompt_text.clone(),
                confident: false,
            };
            if let Ok(mut json) = serde_json::to_value(&parsed) {
                if let Some(object) = json.as_object_mut() {
                    object.insert("_turn_epoch".to_string(), question_turn_epoch.into());
                }
                #[cfg(feature = "desktop")]
                if let Some(app) = state.app_handle.read().as_ref() {
                    let _ = app.emit(&format!("pty-parsed-{session_id}"), &json);
                }
                state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                    session_id: session_id.clone(),
                    parsed: json.into(),
                });
            }
        }
    });
}

// ---------------------------------------------------------------------------
// ChunkProcessor: shared output processing logic for desktop & headless readers
// ---------------------------------------------------------------------------

/// Extract a clean prompt from grok's "⚠ Action Required" OSC 0 title.
/// Strips the leading warning / "Action Required" marker, the spinner braille
/// frame, and separators, leaving the human-readable action description.
/// `"⚠ Action Required - ⠙ - Running: echo x - Execute Shell …"` → `"Running: echo x - Execute Shell …"`.
fn clean_action_required_title(title: &str) -> String {
    let after = title.split("Action Required").nth(1).unwrap_or(title);
    let cleaned = after
        .trim_start_matches(|c: char| {
            c == '-' || c == ' ' || ('\u{2800}'..='\u{28FF}').contains(&c)
        })
        .trim();
    if cleaned.is_empty() {
        "grok is awaiting approval".to_string()
    } else {
        cleaned.to_string()
    }
}

/// Record what ego's coarse `state=` frame says about its owned work: busy
/// holds it, idle and error settle it. The only writer of
/// `native_owned_work`; a change pulses the publisher.
fn note_ego_owned_work(state: &AppState, session_id: &str, payload: &str) {
    let owned = match payload {
        "busy" => true,
        "idle" | "error" => false,
        _ => return,
    };
    let changed = state
        .session_maps
        .silence_states
        .get(session_id)
        .is_some_and(|silence| {
            let mut silence = silence.lock();
            std::mem::replace(&mut silence.native_owned_work, owned) != owned
        });
    if changed {
        state.touch_session_inputs(session_id);
    }
}

/// Keep the error text of a Program Status report (base64 `msg`) and whether the
/// same input can succeed later. The report itself then marks the failed turn.
fn note_program_error(state: &AppState, session_id: &str, encoded: &str) {
    use base64::Engine;
    let message = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .filter(|message| !message.is_empty())
        .map(|message| message.replace(char::is_control, " "));
    if let Some(mut session) = state.session_maps.session_states.get_mut(session_id) {
        session.agent_error_transient = message
            .as_deref()
            .is_some_and(crate::output_parser::is_transient_api_error);
        if message.is_some() {
            session.last_error = message;
        }
    }
}

/// Map a TUIC `state=` verb to the awaiting-input `ParsedEvent` it implies.
///
/// busy/idle shell transitions are handled by `handle_tuic_state`; this covers
/// only the separate `awaiting_input` field, which is driven by Question /
/// UserInput events in `state.rs`:
/// - `awaiting` → confident `Question` (sets `awaiting_input` + `question_confident`)
/// - `busy`     → `UserInput` clear (hook busy is authoritative — clears an awaiting
///   set by a prior `PreToolUse(AskUserQuestion)`; empty content never overwrites
///   `last_prompt`). Fires on every tool call too, so it carries no prompt row
///   (`line = -1`).
/// - `prompt`   → same clear, sent only by the user-prompt-submit hook, and the only
///   one that carries the prompt row for the scrollbar marker
/// - `idle`     → same clear, including a modal that opens and closes in one chunk
/// - `error`    → same clear: a refused turn has no open wait
/// - anything else (unknown) → `None`
fn tuic_state_awaiting_event(payload: &str, line: i64) -> Option<ParsedEvent> {
    match payload {
        "awaiting" => Some(ParsedEvent::Question {
            prompt_text: String::new(),
            confident: true,
        }),
        "busy" | "idle" | "error" => Some(ParsedEvent::UserInput {
            content: String::new(),
            line: -1,
        }),
        // `line` is the absolute prompt row (history_size + cursor row) at the
        // submit — the row the user's prompt sits on. Carried so the frontend can
        // mark user-prompt lines on the scrollbar.
        "prompt" => Some(ParsedEvent::UserInput {
            content: String::new(),
            line,
        }),
        _ => None,
    }
}

/// Whether `agent_type`'s config enables native-hook instrumentation. Resolved
/// once when the session's agent type becomes known (config changes apply on the
/// next agent launch, matching when the hooks themselves take effect).
pub(crate) fn hook_instrumented_for(
    agents: &crate::config::AgentsConfig,
    agent_type: Option<&str>,
) -> bool {
    hook_instrumented_on(
        agents,
        agent_type,
        !crate::agent_hook::hooks_supported_on_host(),
    )
}

fn hook_instrumented_on(
    agents: &crate::config::AgentsConfig,
    agent_type: Option<&str>,
    unsupported_host: bool,
) -> bool {
    let Some(agent_type) = agent_type else {
        return false;
    };
    // ego emits OSC 7770 natively: there is no hook to install or disable.
    if agent_type == "ego" {
        return true;
    }
    if unsupported_host {
        return false;
    }
    let settings = agents.agents.get(agent_type);
    if matches!(agent_type, "claude" | "codex") {
        settings
            .and_then(|s| s.native_status_signals)
            .unwrap_or(true)
    } else {
        settings
            .and_then(|s| s.hook_instrumentation)
            .unwrap_or(false)
    }
}

/// Events carried by the RAW byte stream, before any VT rendering — sequences
/// the vt100/alacritty parsers consume and that are therefore invisible in the
/// clean rows every other parser reads.
///
/// Deliberately separate from the clean-row parsers: everything appended here
/// skips `suppress_heuristic_question`. That filter exists to stop regex
/// *guesses* from double-firing against the hook's `state=awaiting`; the OSC 777
/// parser accepts only unambiguous permission or approval wording. Claude's
/// generic idle notification is not a question. Plan and skill Ink pickers
/// without a hook state use the visible footer's presence recovery instead.
///
/// Shared with the fixture harness (`awaiting_signal_fixtures`) so a test can
/// never assert against a composition that production does not run.
fn raw_stream_events(carry: &mut String, data: &str, out: &mut Vec<ParsedEvent>) {
    let combined = if carry.is_empty() {
        std::borrow::Cow::Borrowed(data)
    } else {
        let mut joined = std::mem::take(carry);
        joined.push_str(data);
        std::borrow::Cow::Owned(joined)
    };
    if let Some(evt) = crate::output_parser::parse_osc94(&combined) {
        out.push(evt);
    }
    out.extend(crate::output_parser::parse_osc777_notifies(&combined));
    *carry = unterminated_osc_tail(&combined);
}

/// Longest suffix of a chunk that opens an OSC sequence but never closes it.
///
/// Only an *unterminated* tail is carried, so a sequence can be matched once and
/// only once: a complete one leaves nothing behind. A tail longer than
/// [`MAX_RAW_CARRY`] is dropped rather than grown without bound — at that length
/// it is not a notification, it is a payload we do not parse (or a stream that
/// never terminates it), and holding it would pin memory for the session.
fn unterminated_osc_tail(data: &str) -> String {
    // Anchored on the last ESC, not on the last `ESC]`: a read can end on the
    // ESC itself, with the `]` arriving in the next chunk. Anchoring on the
    // pair dropped that ESC and left the next chunk starting at `]777;…`,
    // which is no longer an escape sequence at all.
    let Some(start) = data.rfind('\x1b') else {
        return String::new();
    };
    let tail = &data[start..];
    // A lone trailing ESC may still become an OSC introducer.
    if tail == "\x1b" {
        return tail.to_string();
    }
    // Anything else that is not an OSC introducer (CSI, ST, charset select) is
    // consumed by the VT parser, not by us.
    if !tail.starts_with("\x1b]") {
        return String::new();
    }
    // BEL, or ST (ESC backslash) — the ESC of an ST is not the introducer's own.
    if tail.contains('\x07') || tail[1..].contains("\x1b\\") {
        return String::new();
    }
    if tail.len() > MAX_RAW_CARRY {
        return String::new();
    }
    tail.to_string()
}

/// Cap for [`unterminated_osc_tail`]. Comfortably above any OSC we parse: the
/// longest observed notify body is under 60 bytes.
const MAX_RAW_CARRY: usize = 512;

/// Record an `intent:` marker as a Progress journal entry.
///
/// Silent on every skip. Three of them are ordinary and none is the user's
/// problem: collection is off, the session is not inside a registered project,
/// or the text does not survive validation. A missing project is deliberately
/// NOT resolved to the focused UI repository — that files one agent's work
/// under whatever the human happened to be looking at.
///
/// The write is synchronous. This runs on the PTY reader thread, which is not
/// the async executor, and an intent arrives a few times a minute against a
/// sub-millisecond WAL insert.
fn record_intent_in_journal(state: &AppState, session_id: &str, text: &str) -> bool {
    let (agent_type, agent_name) = crate::progress::session_identity(state, session_id);
    if !crate::progress::progress_tracking_enabled(state, agent_type.as_deref()) {
        return true;
    }
    let Some(project) = crate::progress::project_for_session(state, session_id) else {
        return true;
    };
    match crate::progress::record_intent(
        state,
        Some(&project),
        text,
        agent_name,
        agent_type.as_deref(),
        Some(session_id),
    ) {
        Ok(entry) => {
            crate::mcp_http::mcp_transport::emit_progress_entry(state, entry);
            true
        }
        Err(error) => {
            tracing::warn!(
            source = "progress",
            session_id = %session_id,
            error = %error,
            "intent: not recorded in the Progress journal"
            );
            false
        }
    }
}

fn publish_intent_event(state: &AppState, session_id: &str, event: &ParsedEvent, turn_epoch: u64) {
    let ParsedEvent::Intent { text, .. } = event else {
        return;
    };
    if !record_intent_in_journal(state, session_id, text) {
        return;
    }
    state.note_marker(session_id, crate::state::MarkerKind::Intent);
    if let Ok(mut json) = serde_json::to_value(event) {
        if let Some(object) = json.as_object_mut() {
            object.insert("_turn_epoch".to_string(), turn_epoch.into());
        }
        #[cfg(feature = "desktop")]
        if let Some(app) = state.app_handle.read().as_ref() {
            let _ = app.emit(&format!("pty-parsed-{session_id}"), &json);
        }
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: session_id.to_string(),
            parsed: json.into(),
        });
    }
}

/// Whether a heuristic `Question` event should be suppressed for this session.
/// Hook-instrumented agents report awaiting via OSC 7770 (`state=awaiting`), so
/// the silence/regex question heuristics would only double-fire. Only `Question`
/// is suppressed — idle/busy transitions and every other event pass through.
fn suppress_heuristic_question(hook_instrumented: bool, event: &ParsedEvent) -> bool {
    hook_instrumented && matches!(event, ParsedEvent::Question { .. })
}

/// Restore the awaiting badge while an Ink dialog is still open on screen.
///
/// The badge is `SessionState.awaiting_input`, driven by events; the dialog is a
/// screen condition that outlives them. A multi-question `AskUserQuestion` is the
/// case where the two part ways: answering sub-question 1 clears the badge, and
/// sub-question 2 repaints its title and options but NOT the footer row — the one
/// row `parse_clean_lines` needs to see change in order to fire again. The result
/// is a tab reading "working" while the agent waits.
///
/// Presence of the footer is the entire signal. Nothing structural is read: title,
/// option list and the `⊠ … ✓ Submit` tab bar all move as the wizard advances,
/// while the footer is byte-identical throughout — useless as a change signal,
/// exact as a presence one.
///
/// Returns an event only when the badge is actually off, so this is one event per
/// spurious clear, never one per repaint. A live `choice_prompt` owns the awaiting
/// state through its own resolve path and is left alone.
///
/// `question_this_tick` is the same rule read one step earlier. `awaiting_input`
/// comes from `SessionState`, which this tick's events have not reached yet, so on
/// the FIRST sub-question — the footer row genuinely changed, `parse_clean_lines`
/// parsed the real question, badge still off — both fire. Two `Question` events
/// land, and the accumulator keeps the LAST `prompt_text`: the tab then shows
/// `⊠ … ✓ Submit` where the question should be. Not exotic, this is every
/// non-hook `AskUserQuestion`'s opening frame.
///
/// `open_dialog` is the text of a dialog without an Ink footer: a managed child's
/// first-run dialog that TUIC does not answer (`managed_first_run_dialog`), or an
/// OpenCode permission request. It is reported the same way, with its text, so
/// the parent sees the block.
fn rearm_awaiting_for_open_dialog(
    screen: &[String],
    awaiting_input: bool,
    has_choice_prompt: bool,
    question_this_tick: bool,
    open_dialog: Option<&str>,
) -> Option<ParsedEvent> {
    if awaiting_input || has_choice_prompt || question_this_tick {
        return None;
    }
    open_dialog
        .or_else(|| crate::output_parser::ink_dialog_footer(screen))
        .map(|prompt| ParsedEvent::Question {
            prompt_text: prompt.to_string(),
            confident: true,
        })
}

/// Upper bound of the dialog text reported to a parent.
const FIRST_RUN_DIALOG_TEXT_MAX: usize = 2000;

/// Shared first-run readout. The managed-footer bit limits the managed answer
/// to the footers of the dialogs it has always answered.
fn first_run_dialog_text(screen: &[String]) -> Option<startup_dialog::Readout> {
    let (footer, agent, managed_footer) = claude_hooks::confirmation_footer(screen)?;
    let top = if agent == "codex" {
        screen[..footer].iter().rposition(|row| {
            let row = row.trim();
            matches!(row, "Folder access" | "Hooks need review") || row.starts_with("Meet ")
        })?
    } else {
        screen[..footer]
            .iter()
            .rposition(|row| row.trim_start().starts_with('─'))
            .map_or(0, |rule| rule + 1)
    };
    let text = startup_dialog::joined_text(&screen[top..footer]);
    if text.is_empty() {
        return None;
    }
    let (kind, managed_answer) = startup_dialog::classify(&text);
    Some(startup_dialog::Readout {
        text,
        agent,
        kind,
        managed_answer,
        managed_footer,
        selected: screen[top..footer]
            .iter()
            .any(|row| selected_choice(row).is_some()),
    })
}

/// The choice text of a row that carries the selection marker.
fn selected_choice(row: &str) -> Option<&str> {
    let row = row.trim_start();
    row.strip_prefix('❯')
        .or_else(|| row.strip_prefix('›'))
        .or_else(|| row.strip_prefix('>'))
        .map(str::trim_start)
}

/// The external CLAUDE.md imports dialog with its default `No` still selected.
fn managed_claude_imports_dialog(screen: &[String]) -> bool {
    screen
        .iter()
        .any(|row| startup_dialog::classify(row).1 == Some(startup_dialog::ManagedAnswer::Imports))
        && screen.iter().any(|row| {
            selected_choice(row).is_some_and(|c| c.starts_with("No, disable external imports"))
        })
}

/// The text of a managed child's first-run dialog (agent spawn or workflow
/// launch: both register in `managed_first_run`) that the caller reports as a
/// wait. `None` while TUIC answers it: Claude's workspace trust (unless opted
/// out) and external imports (= No), from their default selection.
/// `startup_dialog::advance_managed_answer` types the keys. A dialog that is
/// open after TUIC is done with it is reported like any other.
fn managed_first_run_dialog(
    state: &AppState,
    session_id: &str,
    agent_type: Option<&str>,
    screen: &[String],
    dialog: Option<&startup_dialog::Readout>,
) -> Option<String> {
    let mut managed = state.managed_first_run.get_mut(session_id)?;
    let dialog = dialog.filter(|dialog| dialog.managed_footer)?;
    if let Some(kind) = dialog.managed_policy(agent_type, managed.answer_trust) {
        let answer = kind.progress(&mut managed);
        if *answer == FirstRunAnswer::Unseen {
            *answer = if managed_default_selected(state, session_id, screen, dialog, kind) {
                FirstRunAnswer::Painted
            } else {
                FirstRunAnswer::Done
            };
        }
        // "Yes" can be gone again before the next timer tick.
        if let FirstRunAnswer::Selecting { moved, .. } = answer {
            *moved |= startup_dialog::trust_yes_selected(screen);
        }
        if *answer != FirstRunAnswer::Done {
            return None;
        }
    }
    Some(dialog.text.clone())
}

/// Whether the dialog still has the default selection that the policy starts
/// from. A changed selection belongs to a person.
fn managed_default_selected(
    state: &AppState,
    session_id: &str,
    screen: &[String],
    dialog: &startup_dialog::Readout,
    kind: startup_dialog::ManagedAnswer,
) -> bool {
    match kind {
        startup_dialog::ManagedAnswer::Trust => {
            managed_claude_trust_dialog(screen)
                && names_launch_folder(state, session_id, &dialog.text)
        }
        startup_dialog::ManagedAnswer::Imports => managed_claude_imports_dialog(screen),
    }
}

/// The trust picker of Claude 2.1.358 names its folder: answer only for the
/// folder that TUIC opened. The earlier picker is matched by its own question.
fn names_launch_folder(state: &AppState, session_id: &str, dialog: &str) -> bool {
    use tuic_ipc::paths::CanonicalPath as _;
    if !dialog.contains("Trust this folder?") {
        return true;
    }
    let Some(folder) = startup_dialog::trust_folder(dialog) else {
        return false;
    };
    let launch = state
        .session_maps
        .sessions
        .get(session_id)
        .and_then(|session| session.lock().initial_cwd.clone());
    launch.is_some_and(|cwd| {
        let real = std::path::Path::new(&cwd)
            .canonical_path()
            .map(|path| path.to_string_lossy().into_owned());
        std::iter::once(cwd)
            .chain(real.ok())
            .any(|path| startup_dialog::without_whitespace(&path) == folder)
    })
}

/// Only the first, default-No workspace trust picker of a managed Claude child.
/// Require the question and both choices on the rendered screen so ordinary
/// permission prompts, chat text and a manually changed selection stay intact.
fn managed_claude_trust_dialog(screen: &[String]) -> bool {
    let text = screen.join(" ");
    if startup_dialog::classify(&text).1 != Some(startup_dialog::ManagedAnswer::Trust) {
        return false;
    }
    let yes = screen
        .iter()
        .position(|row| row.trim_start().starts_with("Yes,"));
    let selected_no = screen
        .iter()
        .position(|row| selected_choice(row).is_some_and(|choice| choice.contains("No, exit")));
    matches!((yes, selected_no), (Some(yes), Some(no)) if no < yes)
}

#[cfg(test)]
mod managed_claude_trust_tests {
    use super::managed_claude_trust_dialog;

    #[test]
    fn leaves_other_questions_and_changed_selections_untouched() {
        for rows in [
            vec!["Allow this command?", "  Yes, allow", "❯ No, exit"],
            vec![
                "Quick safety check: Is this a project you created or one you trust?",
                "❯ Yes, I trust this folder",
                "  No, exit",
            ],
            vec![
                "Quick safety check: Is this a project you created or one you trust?",
                "❯ No, exit",
            ],
        ] {
            assert!(
                !managed_claude_trust_dialog(
                    &rows.into_iter().map(str::to_string).collect::<Vec<_>>()
                ),
                "must not answer a different or manually changed choice"
            );
        }
    }
}

#[cfg(test)]
type AfterIdentitySample = Box<dyn FnOnce(Option<&Arc<str>>) + Send>;

/// Per-session mutable state for processing PTY output chunks.
/// Holds dedup state, parser, and session CWD for PlanFile resolution.
/// Used by `spawn_reader_thread`.
struct ChunkProcessor {
    claude_hooks: claude_hooks::ClaudeHooks,
    grok_hooks: grok_hooks::GrokHooks,
    codex_tools: codex_tools::CodexTools,
    ego_events: ego_events::EgoEvents,
    writer_admission: writer::Admission,
    #[cfg(test)]
    writer_processes: Option<writer::RecordedProcesses>,
    /// `agent-tool` frames of the managed Pi extension and OpenCode plugin.
    agent_tools: crate::agent_tool_readout::ToolReadout,
    /// The tool readout last published, so only a change is sent.
    published_tool: Option<String>,
    /// The ego children and turn outcome last published, so only a change is sent.
    published_children: Vec<String>,
    published_outcome: Option<String>,
    secret_mask: crate::secrets::StreamMask,
    masked_data: Option<String>,
    /// An explicit idle marker asks the reader to flush after publishing this chunk.
    queued_idle_flush: bool,
    parser: OutputParser,
    intent_break_parser: vte::Parser,
    /// Dedup: only emit StatusLine when task_name actually changes *within a
    /// turn*, stored as `(turn_epoch, task_name)`. The epoch is part of the key
    /// because agents may name every turn identically — Codex always reports
    /// "Working" — and a session-lifetime dedup would then swallow the status
    /// line of every turn after the first. The suppressed event is the only
    /// thing that clears the previous turn's `suggested_actions`, which
    /// `session_state_with_shell` treats as a completion marker, so a working
    /// agent would stay reported as completed/idle for the rest of the session.
    last_status_task: Option<(u64, String)>,
    /// Dedup: don't re-emit the same question prompt_text
    last_question_text: Option<String>,
    claude_draft_wait: bool,
    claude_deferred_protocol_wait: bool,
    /// Tail of the previous chunk holding an OSC sequence the read split in
    /// half. A PTY read boundary falls wherever the kernel decides, so a chunk
    /// can end mid-escape; the raw-stream parsers match on complete sequences
    /// only (correctly — a truncated one must never match, or its fields would
    /// run on into unrelated later output), so without this the signal is simply
    /// lost. Observed: an Ink repaint split `ESC]777;notify;…BEL` and the
    /// awaiting badge never lit. Bounded by [`MAX_RAW_CARRY`].
    raw_carry: String,
    /// Dedup: last emitted ChoicePrompt signature (title + option keys).
    /// Prevents re-emit on repaint while the dialog stays on screen.
    last_choice_prompt_sig: Option<String>,
    /// Whether a published slash menu still needs an explicit retraction.
    slash_menu_visible: bool,
    /// A busy hook cleared the choice; wait for a dialog-row repaint before
    /// admitting the same signature again, so stale screen cells cannot re-arm it.
    choice_prompt_needs_repaint: bool,
    /// Input answered the last published choice. Enter in a form with several answers can
    /// also move to its Submit row, and the form stays open (#3897-57d6).
    choice_input_resolved: bool,
    /// The last painted Claude question had its text row selected.
    choice_text_row: bool,
    /// Title of the Codex question whose notes are open on the screen. Its end may clear
    /// only this question.
    codex_notes_question: Option<String>,
    /// Session CWD for resolving relative plan-file paths
    session_cwd: Option<String>,
    /// Plan files awaiting creation on disk (agent announces before writing).
    /// Tuples of (absolute_path, deadline). Checked each chunk until file appears
    /// or 10s deadline expires. Already-emitted paths tracked for dedup.
    pending_planfiles: Vec<(String, std::time::Instant)>,
    /// Plan file paths already emitted — prevents re-emitting on spinner redraws.
    emitted_planfiles: std::collections::HashSet<String>,
    /// Plan file paths that exhausted their retry window without appearing on
    /// disk. Tombstoned so a still-on-screen reference (re-parsed every chunk)
    /// is not re-queued forever — that was a source of endless retry-log spam.
    gaveup_planfiles: std::collections::HashSet<String>,
    /// Tracks whether the terminal is in alternate screen buffer mode.
    /// Set on ESC[?1049h, cleared on ESC[?1049l.
    pub(crate) in_alt_buffer: bool,
    /// Structured terminal mode with nesting depth and app detection.
    terminal_mode: crate::ai_agent::tui_detect::TerminalMode,
    /// Last VtLogBuffer total_lines observed — distinguishes a chunk that
    /// scrolled in new output from one that only repainted existing rows.
    last_vt_log_total: usize,
    /// Report a TUIC-managed agent entering alternate screen only once per PTY.
    alt_screen_warned: bool,
    /// The startup toast fires only for an alternate-screen entry before this instant.
    startup_deadline: std::time::Instant,
    /// The startup toast is shown once per PTY.
    alt_screen_toasted: bool,
    /// TUIC_SESSION UUID for this PTY, passed to the agent hook receivers.
    tuic_session: Option<String>,
    /// Absolute buffer line of the last heuristic agent-block start.
    /// Used to emit AgentBlock end when the next block starts or agent exits.
    last_agent_block_line: Option<usize>,
    /// Edge-detect an "Action Required" OSC 0 title so a permission prompt fires
    /// the question notification exactly once (the title repaints every spinner
    /// tick). Agent-agnostic: any agent that puts "Action Required" in its title
    /// (grok, Codex, …) drives this. True while the last title signalled
    /// awaiting-approval.
    title_awaiting: bool,
    /// Question raised by Codex's approval title. A later cancellation may
    /// clear only this question, even if another confident question arrived.
    codex_approval_question: Option<String>,
    /// A cancellation row painted since the current Codex approval began.
    codex_approval_canceled: bool,
    /// Question raised from an OpenCode permission dialog on the screen. Its end
    /// may clear only this question.
    opencode_permission_question: Option<String>,
    /// Reusable screen snapshot handed to the post-lock consumers
    /// (`parse_slash_menu`, `parse_choice_prompt`, the question-dedup absence
    /// check and `rearm_awaiting_for_open_dialog`). Retained across chunks so
    /// the snapshot reuses the row `String` allocations instead of allocating
    /// one per visible row on every chunk that moved anything.
    screen_buf: Vec<String>,
    /// Deterministically interleave foreground retirement after reader sampling.
    #[cfg(test)]
    after_identity_sample: Option<AfterIdentitySample>,
}

/// A terminal that enters the alternate screen this soon after spawn is treated
/// as starting there; later entries are ordinary full-screen apps (vim, less).
const ALT_SCREEN_STARTUP_WINDOW: std::time::Duration = std::time::Duration::from_secs(15);

/// Toast attributed to `session_id`, on the desktop window and the event bus.
fn emit_session_toast(
    state: &AppState,
    session_id: &str,
    title: &str,
    message: String,
    level: &str,
) {
    crate::state::notify_user(
        state,
        crate::state::AppEvent::McpToast {
            title: title.into(),
            message: Some(message),
            level: level.into(),
            sound: None,
            urgency: "normal".into(),
            origin_repo_path: None,
            origin_session_id: Some(session_id.into()),
            question_id: None,
        },
    );
}

fn alt_screen_toast_message(label: &str, agent_type: Option<&str>) -> String {
    let fix = match agent_type {
        Some("claude") => {
            "Set CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 and CLAUDE_CODE_DISABLE_AGENT_VIEW=1 (or disableAgentView in settings)."
        }
        Some("codex" | "grok") => "Start it with --no-alt-screen.",
        Some("opencode") => {
            "Start it with \"opencode mini\", or with --mini if \"opencode --help\" lists that flag."
        }
        _ => "Check the program for a no-alternate-screen option.",
    };
    format!(
        "{label} switched to the alternate screen at startup. This breaks native scrollback and TUIC agent state detection. {fix}"
    )
}

impl ChunkProcessor {
    /// Publish the open native request and its card of whichever owner holds one.
    fn publish_wait(&self, state: &AppState, session_id: &str) {
        let claude = (!self.claude_draft_wait).then_some(&self.claude_hooks);
        let wait_request = claude
            .and_then(claude_hooks::ClaudeHooks::wait_request)
            .or(self.codex_tools.wait_request())
            .or(self.ego_events.wait_request());
        let wait_card = claude
            .and_then(claude_hooks::ClaudeHooks::wait_card)
            .or(self.codex_tools.wait_card())
            .or(self.ego_events.wait_card());
        publish_wait_request(state, session_id, wait_request, wait_card);
        let command = claude.and_then(claude_hooks::ClaudeHooks::approval_command);
        let changed = state
            .session_maps
            .session_states
            .get(session_id)
            .is_some_and(|s| {
                s.choice_prompt.as_ref().is_some_and(|p| {
                    let expected = (s.agent_type.as_deref() == Some("claude") && s.awaiting_input)
                        .then_some(command)
                        .flatten();
                    p.command.as_deref() != expected
                })
            });
        if !changed {
            return;
        }
        if let Some(mut session) = state.session_maps.session_states.get_mut(session_id) {
            let command = (session.agent_type.as_deref() == Some("claude")
                && session.awaiting_input)
                .then_some(command)
                .flatten();
            if let Some(prompt) = &mut session.choice_prompt {
                prompt.command = command.map(str::to_owned);
            }
            session.name_choice_dialog();
        }
        // A client that keeps the old name gets `choice_changed` for each answer.
        state.touch_session_inputs(session_id);
    }

    /// The newest live native tool of whichever owner holds one, as a
    /// `ToolActivity` event when it differs from the last one published.
    fn publish_tool(&mut self) -> Option<ParsedEvent> {
        let tool = self
            .claude_hooks
            .tools
            .current()
            .or(self.codex_tools.tools.current())
            .or(self.grok_hooks.tools.current())
            .or(self.ego_events.tools.current())
            .or(self.agent_tools.current())
            .map(str::to_owned);
        if tool == self.published_tool {
            return None;
        }
        self.published_tool = tool.clone();
        Some(ParsedEvent::ToolActivity { name: tool })
    }

    /// Apply one ego `agent-event` frame. Its turn frames own the shell state
    /// (#3064-3141): `turn_start` is busy, `turn_end` is idle even when ego
    /// still owns work, because ego's composer takes input again. A compaction
    /// scope holds busy across its checkpoint turn. Returns true when the frame
    /// ended foreground activity here.
    fn receive_ego_background_event(
        &mut self,
        state: &AppState,
        session_id: &str,
        payload: &str,
    ) -> bool {
        let session_active = self.ego_events.session_active();
        let before = self.ego_events.stop_generation();
        let edge = self.ego_events.receive(payload);
        if session_active && !self.ego_events.session_active() {
            // session_end retires owned work before its following coarse idle,
            // which no longer belongs to an active native session.
            note_ego_owned_work(state, session_id, "idle");
        }
        if self.ego_events.stop_generation() != before {
            revoke_background_completion_origin(state, session_id);
        }
        match edge {
            Some(ego_events::TurnEdge::Started) => {
                // A compaction is no turn: a due retry follows it.
                if !self.ego_events.compacting() {
                    crate::api_retry::note_turn_started(state, session_id);
                }
                self.handle_tuic_state("busy", session_id, state)
            }
            Some(ego_events::TurnEdge::CompactionEnded) => {
                self.handle_tuic_state("idle", session_id, state);
                return true;
            }
            // Native turn_end closes ordinary and owned-work turns alike.
            // ContextOverflow has its own edge: the producer keeps foreground
            // busy until compaction or the ready composer's error settles it.
            Some(ego_events::TurnEdge::Ended) if !self.ego_events.compacting() => {
                self.retire_tools();
                let activity = if self.ego_events.outcome() == Some("failed") {
                    if let Some(mut session) = state.session_maps.session_states.get_mut(session_id)
                    {
                        session.agent_error_transient = self.ego_events.provider_failed();
                    }
                    "error"
                } else {
                    "idle"
                };
                self.handle_tuic_state(activity, session_id, state);
                return true;
            }
            _ => {}
        }
        false
    }

    /// The native children in flight (ego and Codex, #2635-8052) and the last
    /// ego turn outcome, each as an event when it differs from the last one
    /// published.
    fn publish_ego_turn(&mut self) -> impl Iterator<Item = ParsedEvent> {
        let mut children = self.ego_events.children();
        children.extend(self.codex_tools.children().map(str::to_owned));
        let children = (children != self.published_children).then(|| {
            self.published_children = children.clone();
            ParsedEvent::ChildActivity { children }
        });
        let outcome = self.ego_events.outcome().map(str::to_owned);
        let outcome = (outcome != self.published_outcome).then(|| {
            self.published_outcome = outcome.clone();
            ParsedEvent::TurnOutcome { outcome }
        });
        children.into_iter().chain(outcome)
    }

    /// A coarse idle, prompt or shell return ends every tool call of the turn.
    fn retire_tools(&mut self) {
        self.claude_hooks.tools.clear();
        self.codex_tools.tools.clear();
        self.grok_hooks.tools.clear();
        self.ego_events.tools.clear();
        self.agent_tools.clear();
    }

    fn should_warn_alt_screen(&mut self, agent_type: Option<&str>, alt_screen: bool) -> bool {
        if agent_type.is_none() || !alt_screen || self.alt_screen_warned {
            return false;
        }
        self.alt_screen_warned = true;
        true
    }

    /// True once per PTY, when the screen is alternate on the first startup-window chunk that shows it.
    fn should_toast_alt_screen(&mut self, alt_screen: bool) -> bool {
        if !alt_screen
            || self.alt_screen_toasted
            || std::time::Instant::now() > self.startup_deadline
        {
            return false;
        }
        self.alt_screen_toasted = true;
        true
    }

    fn new(session_cwd: Option<String>, tuic_session: Option<String>) -> Self {
        Self {
            claude_hooks: claude_hooks::ClaudeHooks::default(),
            grok_hooks: grok_hooks::GrokHooks::default(),
            codex_tools: codex_tools::CodexTools::default(),
            ego_events: ego_events::EgoEvents::default(),
            writer_admission: writer::Admission::default(),
            #[cfg(test)]
            writer_processes: None,
            agent_tools: crate::agent_tool_readout::ToolReadout::default(),
            published_tool: None,
            published_children: Vec::new(),
            published_outcome: None,
            queued_idle_flush: false,
            secret_mask: crate::secrets::StreamMask::default(),
            masked_data: None,
            parser: OutputParser::new(),
            intent_break_parser: vte::Parser::new(),
            last_status_task: None,
            last_question_text: None,
            claude_draft_wait: false,
            claude_deferred_protocol_wait: false,
            raw_carry: String::new(),
            last_choice_prompt_sig: None,
            slash_menu_visible: false,
            choice_prompt_needs_repaint: false,
            choice_input_resolved: false,
            choice_text_row: false,
            codex_notes_question: None,
            session_cwd,
            pending_planfiles: Vec::new(),
            emitted_planfiles: std::collections::HashSet::new(),
            gaveup_planfiles: std::collections::HashSet::new(),
            in_alt_buffer: false,
            terminal_mode: crate::ai_agent::tui_detect::TerminalMode::Shell,
            last_vt_log_total: 0,
            alt_screen_warned: false,
            startup_deadline: std::time::Instant::now() + ALT_SCREEN_STARTUP_WINDOW,
            alt_screen_toasted: false,
            tuic_session,
            last_agent_block_line: None,
            title_awaiting: false,
            codex_approval_question: None,
            codex_approval_canceled: false,
            opencode_permission_question: None,
            screen_buf: Vec::new(),
            #[cfg(test)]
            after_identity_sample: None,
        }
    }

    /// Handle OSC 7770 `state=idle|busy|prompt|error` from the TUIC protocol.
    fn handle_tuic_state(&self, payload: &str, session_id: &str, state: &AppState) {
        let (target, label) = match payload {
            // A refused turn has ended: the shell is idle, the agent is not.
            "idle" | "error" => (SHELL_IDLE, "idle"),
            "busy" | "prompt" => (SHELL_BUSY, "busy"),
            _ => return,
        };
        if payload == "prompt" {
            confirm_unread_answer(state, session_id);
            crate::api_retry::note_turn_started(state, session_id);
        }
        // Mark the refusal before the idle edge below: that edge starts the
        // queue flush and the orchestrator wake, which must already see it.
        // Idle keeps the mark, because ego repaints a refused composer with
        // `state=error`, not idle. A started turn or prompt clears it.
        if payload != "idle"
            && let Some(mut session) = state.session_maps.session_states.get_mut(session_id)
        {
            session.agent_error = payload == "error";
            // The receipt of the same failed turn can arrive before its report.
            if payload != "error" {
                session.agent_error_transient = false;
                session.turn_failure = None;
            }
            // A finished subagent starts a turn with its result. Its own tool
            // calls publish busy, so busy does not prove that it finished.
            if payload == "prompt" {
                session.subagent_running = false;
            }
            // Native busy is evidence that the harness really started work. A
            // submitted prompt (or idle after a failed turn) is not recovery.
            // ego has no spinner StatusLine, so relying on that event alone
            // leaves its successful later turns permanently red.
            if payload == "busy" {
                session.last_error = None;
            }
        }
        transition_explicit_shell_state(state, session_id, target, label, true);
    }

    /// Apply shell activity transitions from OSC 133 markers.
    fn handle_osc133_event(
        &mut self,
        command: char,
        _params: &str,
        session_id: &str,
        state: &AppState,
    ) {
        match command {
            'A' => {
                self.grok_hooks = grok_hooks::GrokHooks::default();
                self.codex_tools = codex_tools::CodexTools::default();
                // The agent is gone: its open question requests went with it.
                self.claude_hooks.clear();
                self.ego_events.clear();
                note_ego_owned_work(state, session_id, "idle");
                self.agent_tools.clear();
                crate::codex_binding::revoke(state, session_id);
                transition_explicit_shell_state(state, session_id, SHELL_IDLE, "idle", false);
            }
            'C' => {
                transition_explicit_shell_state(state, session_id, SHELL_BUSY, "busy", false);
            }
            _ => {}
        }
    }

    /// Classify an inline TUI (mouse reporting on the primary screen) the same
    /// way `observe_alt_buffer` classifies `1049h`. Alt-screen nesting still owns
    /// `terminal_mode` once `1049h` has been seen; this only covers the
    /// `grok --no-alt-screen` case that never sends it.
    fn apply_inline_tui_mode(
        &mut self,
        alt_screen: bool,
        mouse_reporting: bool,
        agent_type: Option<&str>,
    ) {
        if alt_screen || self.in_alt_buffer {
            return;
        }
        if mouse_reporting {
            if !self.terminal_mode.is_fullscreen() {
                self.terminal_mode = crate::ai_agent::tui_detect::TerminalMode::FullscreenTui {
                    app_hint: agent_type.map(str::to_string),
                    depth: 1,
                };
            }
            return;
        }
        if matches!(
            self.terminal_mode,
            crate::ai_agent::tui_detect::TerminalMode::FullscreenTui { depth: 1, .. }
        ) {
            self.terminal_mode = crate::ai_agent::tui_detect::TerminalMode::Shell;
        }
    }

    /// Track terminal mode without changing the bytes sent to output watchers.
    fn observe_alt_buffer(&mut self, data: &str) {
        if data.contains("\x1b[?1049h") {
            self.in_alt_buffer = true;
            self.terminal_mode = self.terminal_mode.on_alt_enter();
        } else if data.contains("\x1b[?1049l") {
            self.in_alt_buffer = false;
            self.terminal_mode = self.terminal_mode.on_alt_exit();
        }
    }

    /// Resolve a relative plan-file path to absolute using session CWD.
    /// Returns None if the path is relative and no CWD is available.
    fn resolve_planfile_path(&self, path: &str) -> Option<String> {
        // Both shapes of absolute: `Path::is_absolute` covers `C:\…` on Windows
        // but not a leading `/`, and the agents that emit these lines write
        // either one there. Joining an absolute path onto the session cwd would
        // produce a path that does not exist.
        if path.starts_with('/') || std::path::Path::new(path).is_absolute() {
            Some(path.to_string())
        } else if let Some(ref cwd) = self.session_cwd {
            let joined = std::path::PathBuf::from(cwd).join(path);
            Some(normalize_path(&joined).to_string_lossy().into_owned())
        } else {
            None
        }
    }

    /// Drain pending plan files: emit event for files that now exist, drop expired ones.
    fn check_pending_planfiles(&mut self, session_id: &str, state: &AppState) {
        if self.pending_planfiles.is_empty() {
            return;
        }
        let now = std::time::Instant::now();
        let mut i = 0;
        while i < self.pending_planfiles.len() {
            let (ref path, deadline) = self.pending_planfiles[i];
            if now > deadline {
                tracing::debug!("[plan-file] Retry expired (10s), dropping: {path}");
                let path = self.pending_planfiles.swap_remove(i).0;
                // Tombstone so the still-visible reference isn't re-queued forever.
                self.gaveup_planfiles.insert(path);
                continue;
            }
            if std::path::Path::new(path).is_file() {
                let path = self.pending_planfiles.swap_remove(i).0;
                tracing::info!("[plan-file] Retry succeeded: {path}");
                self.emitted_planfiles.insert(path.clone());
                let evt = ParsedEvent::PlanFile { path };
                if let Ok(json) = serde_json::to_value(&evt).map(std::sync::Arc::new) {
                    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                        session_id: session_id.to_string(),
                        parsed: std::sync::Arc::clone(&json),
                    });
                    #[cfg(feature = "desktop")]
                    if let Some(a) = state.app_handle.read().as_ref() {
                        let _ = a.emit(
                            "pty-parsed",
                            serde_json::json!({
                                "session_id": session_id,
                                "parsed": &*json,
                            }),
                        );
                    }
                }
                continue;
            }
            i += 1;
        }
    }

    /// Process a chunk of PTY output.
    /// Handles: VT log buffer, ring buffer, WebSocket broadcast, event parsing,
    /// dedup, resize-grace filtering, PlanFile resolution, event emission,
    /// silence state, last_output_ms, and shell state transitions.
    ///
    /// Returns true when the chunk was non-empty, i.e. the caller should hand
    /// the SAME borrowed bytes to the output watchers. It used to return an owned
    /// copy of the chunk, which allocated and memcpy'd up to 64 KB per PTY read
    /// for a value the caller already held.
    /// `app` is Some for desktop mode (emits Tauri IPC), None for headless.
    fn process_chunk(
        &mut self,
        data: &str,
        silence: &Arc<Mutex<SilenceState>>,
        session_id: &str,
        state: &AppState,
    ) -> bool {
        self.masked_data = self
            .secret_mask
            .push(data, state.secrets.pty_needles(session_id));
        // Own the sanitized bytes locally while mutating the parser. Restore
        // them for watcher/diagnostic consumers after processing.
        let masked = self.masked_data.take();
        let processed = self.process_safe_chunk(
            masked.as_deref().unwrap_or(data),
            silence,
            session_id,
            state,
            true,
        );
        self.masked_data = masked;
        processed
    }

    /// Process OSC 7770 frames that an agent hook posted to the local API
    /// (#2749-bee7). They are not terminal output: they skip the secret mask,
    /// the output ring, the WebSocket byte stream and the raw-stream parsers.
    fn process_hook_frames(
        &mut self,
        frames: &str,
        silence: &Arc<Mutex<SilenceState>>,
        session_id: &str,
        state: &AppState,
    ) {
        self.process_safe_chunk(frames, silence, session_id, state, false);
    }

    fn refresh_writer(&mut self, state: &AppState, session_id: &str) {
        #[cfg(test)]
        if let Some(processes) = self.writer_processes.as_mut() {
            self.writer_admission.refresh(
                processes.root,
                processes.foreground,
                processes.shell_root,
                processes,
            );
            return;
        }
        let Some(entry) = state.session_maps.sessions.get(session_id) else {
            return;
        };
        let session = entry.lock();
        let Some(root) = session._child.process_id() else {
            return;
        };
        #[cfg(not(windows))]
        let foreground = session.master.process_group_leader().map(|pid| pid as u32);
        #[cfg(windows)]
        let foreground = screen::deepest_descendant_pid(root);
        drop(session);
        let shell_root = state
            .session_maps
            .session_states
            .get(session_id)
            .is_some_and(|session| session.spawn_root_role == crate::state::SpawnRootRole::Shell);
        self.writer_admission.refresh(
            root,
            foreground,
            shell_root,
            &mut writer::NativeProcesses::default(),
        );
    }

    fn process_safe_chunk(
        &mut self,
        data: &str,
        silence: &Arc<Mutex<SilenceState>>,
        session_id: &str,
        state: &AppState,
        terminal_output: bool,
    ) -> bool {
        if data.is_empty() {
            return false;
        }

        // Check pending plan files: emit if file appeared, drop if deadline expired.
        self.check_pending_planfiles(session_id, state);

        // Take a fresh shared identity before the vt_log lock, without copying
        // its text or holding a session_states shard during screen classification.
        let agent_type = state
            .session_maps
            .session_states
            .get(session_id)
            .and_then(|s| s.agent_type.clone());

        #[cfg(test)]
        if let Some(after_sample) = self.after_identity_sample.take() {
            after_sample(agent_type.as_ref());
        }

        // The screen snapshot is refilled in place: `screen_rows()` is
        // `prev_rows.clone()`, one allocation per visible row per chunk. Taking
        // the buffer out of `self` keeps the later `&mut self` uses (parser,
        // dedup markers) borrow-checkable; it is put back at the end.
        let mut screen_buf = std::mem::take(&mut self.screen_buf);
        let mut ego_question_rows = None;
        let mut unexpected_alt_screen = false;
        let mut startup_alt_screen = false;
        let mut choice_changed_rows = Vec::new();

        // Feed raw data into the VT100 log buffer (Kitty keyboard sequences included).
        // `total_lines` comes back with it: a chunk that grew the buffer produced
        // real output, a chunk that did not merely repainted the screen.
        let (
            changed_rows,
            vt_output_grew,
            term_events,
            screen_present,
            screen_activity,
            cursor_row,
            logical_prefix,
            physical_prefix,
            history_size,
            intent_origin,
            intent_candidate,
        ): VtProcessResult = if let Some(vt_log) = state.grid.vt_log_buffers.get(session_id) {
            let mut vt = vt_log.lock();
            let mut changed = vt.process(data.as_bytes());
            // Publish the real sync state (a nested BSU keeps it open) so the
            // frame ticker knows whether this session can have a stalled
            // synchronized update worth taking the lock for.
            if let Some(flag) = state.grid.sync_update_active.get(session_id) {
                flag.store(vt.is_sync_update_active(), Ordering::Relaxed);
            }
            let total = vt.total_lines();
            unexpected_alt_screen =
                self.should_warn_alt_screen(agent_type.as_deref(), vt.is_alternate_screen());
            startup_alt_screen = self.should_toast_alt_screen(vt.is_alternate_screen());
            let hist = vt.grid_history_size();
            let intent_origin = vt.grid_screen_origin();
            // Did this chunk produce real output, or merely repaint rows that were
            // already there (SIGWINCH reflow, cursor blink, statusline)? In the
            // PRIMARY screen a repaint never grows the durable log while real work
            // scrolls new lines into it, so the total answers the question.
            //
            // In the ALTERNATE screen it cannot: `VtLogBuffer::process` skips log
            // capture entirely while alt is active, so the total is frozen however
            // much the agent writes, and "did not grow" is not evidence of a
            // repaint. Nothing is lost by reporting growth there — the only reader
            // is the resize-grace extension below, which covers a reflow, and the
            // grid performs no reflow in alt (`VtLogBuffer::resize` picks
            // `ReflowMode::None`). Reading a frozen total as a repaint instead
            // re-armed the grace on every chunk, so a single resize suppressed
            // low-confidence questions, rate-limit and API-error events and the
            // BUSY transition until the agent paused for a full second.
            let vt_output_grew = vt_output_grew(&vt, total, self.last_vt_log_total);
            self.last_vt_log_total = self.last_vt_log_total.max(total);
            // Grid is the source of truth for mouse DECSET (including combined
            // `?1000;1002;1006h`). String-matching the chunk would miss grok.
            self.apply_inline_tui_mode(
                vt.is_alternate_screen(),
                vt.is_mouse_reporting(),
                agent_type.as_deref(),
            );
            let tevts = vt.grid_drain_events();
            // Did ANYTHING on screen move? Taken before the chrome filter below,
            // because that filter drops rows under the input-area border and a
            // choice dialog can render there.
            //
            // DEFERRED (2026-09-06) — moving this AFTER the chrome filter was
            // proposed to stop a 1 Hz status line paying for the snapshot, and
            // it is wrong: Claude Code renders its slash menu BELOW the input
            // box, so on a slash-menu tick every changed row is under the
            // cutoff and the menu would never be parsed. Reproduced — flipping
            // the two lines turns `chunk_path_scenarios_emit_the_same_events`
            // from `["slash-menu"]` into `[]`. Any future attempt needs a
            // per-consumer gate, not one shared flag.
            let any_row_changed = !changed.is_empty();
            if self.last_choice_prompt_sig.is_some() {
                choice_changed_rows.extend(changed.iter().map(|row| row.row_index));
            }

            // ONE borrow of the rendered screen, shared by all three consumers
            // below (chrome cutoff, screen classification, snapshot refill).
            // They used to take three independent `screen_rows_ref()` borrows
            // and the last one cloned.
            let screen_ref = vt.screen_rows_ref();

            // Filter out changed rows below the input area border (horizontal rule).
            // Claude Code (and similar agents) render a quota/budget status bar below
            // the input box separator. Those rows are cosmetic chrome — processing them
            // resets the silence timer and causes false busy→idle→question transitions.
            //
            // `retain` in place: the filter used to rebuild the whole Vec even
            // when the cutoff dropped nothing.
            // Goose appends the reply BELOW their submitted `> prompt`;
            // it has no fixed input-area border. Trimming there erases the
            // reply's activity evidence and strands user-submit BUSY
            // (#1812-022d).
            let chrome_cutoff = if !matches!(agent_type.as_deref(), Some("goose"))
                && let Some(screen) = screen_ref
                && !changed.is_empty()
            {
                // Fails OPEN by contract: no anchor found is `None`, and `None`
                // must mean "parse everything", never "parse nothing".
                crate::chrome::find_agent_chrome_cutoff(screen, agent_type.as_deref())
            } else {
                None
            };
            if let Some(cutoff) = chrome_cutoff {
                changed.retain(|r| r.row_index < cutoff);
            }
            let changed = changed;

            // Screen classification runs on EVERY chunk, borrowed, never cloned: a
            // repaint that is byte-identical produces no changed rows, and holding
            // BUSY through exactly that case (a frozen spinner, DEC 2026 frame
            // coalescing) is the point of `detect_agent_screen_activity`.
            let screen_activity = screen_ref
                .map(|rows| {
                    detect_agent_screen_activity_at(
                        agent_type.as_deref(),
                        rows,
                        Some(vt.grid_columns()),
                    )
                })
                .unwrap_or(AgentScreenActivity::Unknown);

            // ONE snapshot per tick, cloned into the retained buffer and handed
            // to every post-lock consumer. A slash menu or a choice dialog
            // cannot have appeared on a screen where nothing moved, so a chunk
            // that changed no row skips the snapshot entirely — that is the
            // per-chunk hot path.
            //
            // `any_row_changed` is deliberately the PRE-cutoff answer: Claude
            // Code renders its slash menu BELOW the input-box chrome, so gating
            // on the trimmed rows would stop the menu being seen at all
            // (proved by `chunk_path_scenarios_emit_the_same_events`).
            let screen_present = match screen_ref.filter(|_| any_row_changed) {
                Some(rows) => {
                    screen_buf.truncate(rows.len());
                    for (slot, row) in screen_buf.iter_mut().zip(rows) {
                        slot.clear();
                        slot.push_str(row);
                    }
                    screen_buf.extend(rows[screen_buf.len().min(rows.len())..].iter().cloned());
                    true
                }
                None => false,
            };
            // Ego selectors are terminal-soft-wrapped, not prose paragraphs.
            // Join from grid metadata before the parser loses the boundary.
            if screen_present && agent_type.as_deref() == Some("ego") {
                ego_question_rows = Some(
                    crate::redaction::join_wrapped_rows(
                        screen_buf.iter().zip(vt.screen_row_wraps()),
                    )
                    .split('\n')
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
                );
            }
            let cursor_row = vt.cursor_point().0;
            let logical_prefix = vt.logical_prefix_at_cursor();
            let physical_prefix = vt.physical_prefix_at_cursor();
            let intent_candidate = agent_type.as_ref().and_then(|_| {
                // A repaint can change many rows below the same anchor. Cache
                // its result for this tick, including rejected candidates.
                let mut cache = std::collections::HashMap::new();
                changed.iter().rev().find_map(|row| {
                    // A later read may update only an indented continuation.
                    // Search its bounded predecessors for the unchanged anchor.
                    (row.row_index
                        .saturating_sub(crate::output_parser::MAX_INTENT_CONTINUATION_ROWS)
                        ..=row.row_index)
                        .rev()
                        .find_map(|anchor_row| {
                            if screen_ref.is_some_and(|screen| {
                                !screen
                                    .get(anchor_row)
                                    .is_some_and(|text| text.contains("intent:"))
                            }) {
                                return None;
                            }
                            let cached = cache.entry(anchor_row).or_insert_with(|| {
                                #[cfg(test)]
                                INTENT_CANDIDATE_GRID_READS
                                    .with(|reads| reads.set(reads.get() + 1));
                                let mut line = vt.logical_line_at_row(anchor_row)?;
                                if chrome_cutoff.is_some_and(|cutoff| line.end_row >= cutoff) {
                                    return None;
                                }
                                if crate::output_parser::structured_token_anchor(&line.text)
                                    != Some(crate::output_parser::StructuredTokenAnchor::Intent)
                                {
                                    return None;
                                }
                                let anchor_text = line.text.clone();
                                let mut block = anchor_text.clone();
                                let mut continuation_ends = Vec::new();
                                let mut physical_widths = Vec::new();
                                physical_widths.push(
                                    screen_ref
                                        .and_then(|screen| screen.get(line.end_row))
                                        .map_or_else(
                                            || {
                                                unicode_width::UnicodeWidthStr::width(
                                                    anchor_text.as_str(),
                                                )
                                            },
                                            |row| {
                                                unicode_width::UnicodeWidthStr::width(
                                                    row.trim_end(),
                                                )
                                            },
                                        ),
                                );
                                let mut next = line.end_row + 1;
                                // DEFERRED (2026-09-25) — Stop at the chrome cutoff once a
                                // production-path test captures a task panel under an intent.
                                for _ in 0..crate::output_parser::MAX_INTENT_CONTINUATION_ROWS {
                                    if crate::output_parser::intent_row_is_complete(&block) {
                                        break;
                                    }
                                    if chrome_cutoff.is_some_and(|cutoff| next >= cutoff) {
                                        break;
                                    }
                                    #[cfg(test)]
                                    INTENT_CONTINUATION_GRID_READS
                                        .with(|reads| reads.set(reads.get() + 1));
                                    let Some(continuation) = vt.logical_line_at_row(next) else {
                                        break;
                                    };
                                    if continuation.start_row != next {
                                        break;
                                    }
                                    block.push('\n');
                                    block.push_str(&continuation.text);
                                    continuation_ends.push(continuation.end_row);
                                    physical_widths.push(
                                        screen_ref
                                            .and_then(|screen| screen.get(continuation.end_row))
                                            .map_or_else(
                                                || {
                                                    unicode_width::UnicodeWidthStr::width(
                                                        continuation.text.as_str(),
                                                    )
                                                },
                                                |row| {
                                                    unicode_width::UnicodeWidthStr::width(
                                                        row.trim_end(),
                                                    )
                                                },
                                            ),
                                    );
                                    let (joined, absorbed) =
                                        crate::output_parser::dewrap_intent_continuation_with_rows(
                                            &block,
                                            Some((vt.grid_columns(), &physical_widths)),
                                        );
                                    if absorbed != continuation_ends.len() {
                                        break;
                                    }
                                    if crate::output_parser::intent_row_is_complete(
                                        joined.lines().next().unwrap_or_default(),
                                    ) {
                                        break;
                                    }
                                    next = continuation.end_row + 1;
                                }
                                let (dewrapped, absorbed) =
                                    crate::output_parser::dewrap_intent_continuation_with_rows(
                                        &block,
                                        Some((vt.grid_columns(), &physical_widths)),
                                    );
                                line.text =
                                    dewrapped.lines().next().unwrap_or_default().to_string();
                                if absorbed > 0 {
                                    line.end_row = continuation_ends[absorbed - 1];
                                }
                                Some((line, anchor_text))
                            });
                            let (line, anchor_text) = cached.as_ref()?;
                            (line.start_row..=line.end_row)
                                .contains(&row.row_index)
                                .then(|| (line.clone(), anchor_text.clone()))
                        })
                })
            });

            (
                changed,
                vt_output_grew,
                tevts,
                screen_present,
                screen_activity,
                Some(cursor_row),
                logical_prefix,
                physical_prefix,
                hist,
                intent_origin,
                intent_candidate,
            )
        } else {
            (
                Vec::new(),
                false,
                Vec::new(),
                false,
                AgentScreenActivity::Unknown,
                None,
                None,
                None,
                0,
                0,
                None,
            )
        };

        // Read once: managed policy and user notification consume the same rows.
        let first_run = screen_present
            .then(|| first_run_dialog_text(&screen_buf))
            .flatten();
        let managed_dialog = managed_first_run_dialog(
            state,
            session_id,
            agent_type.as_deref(),
            &screen_buf,
            first_run.as_ref(),
        );
        let unanswered_first_run_dialog = first_run.as_ref().filter(|dialog| {
            if state.managed_first_run.contains_key(session_id) && dialog.managed_footer {
                managed_dialog.is_some()
            } else {
                dialog.startup(agent_type.as_deref()).is_some()
            }
        });

        let opencode_permission = (screen_present && agent_type.as_deref() == Some("opencode"))
            .then(|| crate::output_parser::opencode_dialog_text(&screen_buf))
            .flatten();

        if startup_alt_screen {
            let label = state
                .session_maps
                .sessions
                .get(session_id)
                .and_then(|entry| entry.lock().display_name.clone())
                .unwrap_or_else(|| session_id.to_string());
            emit_session_toast(
                state,
                session_id,
                "Terminal is on the alternate screen",
                alt_screen_toast_message(&label, agent_type.as_deref()),
                "warn",
            );
        }

        if unexpected_alt_screen {
            let agent = agent_type.as_deref().unwrap_or("unknown").to_string();
            let session_id = session_id.to_string();
            std::thread::spawn(move || {
                let version = crate::agent::detect_agent_binary_sync(agent.clone())
                    .version
                    .unwrap_or_else(|| "unknown".to_string());
                tracing::warn!(
                    source = "terminal",
                    session_id,
                    agent,
                    version,
                    "Agent entered alternate screen despite native scrollback default"
                );
            });
        }

        // Nothing is emitted for scrollback growth. There was a throttled
        // `pty-vt-log-total-{session_id}` here whose comment claimed the frontend
        // listened for it and refreshed the scrollback overlay; no such listener
        // ever existed on either transport. `Manager::emit` serializes the
        // payload before it consults the listener registry, so a dead event is
        // not free — and a comment describing a consumer that is not there costs
        // more, because the next reader builds the frontend half rather than
        // deleting the emit. The overlay reads the totals when it fetches a
        // chunk. `last_vt_log_total` stays: `vt_output_grew` is a real reader.

        // Input bookkeeping runs outside this reader. Drain its actual choice
        // resolution before a following native request can choose a new owner.
        let choice_input_resolved =
            std::mem::take(&mut silence.lock().choice_input_resolved_pending);
        self.choice_input_resolved |= choice_input_resolved;
        if choice_input_resolved && self.claude_hooks.resolve_permission_input() {
            // Native waits have empty text: screen absence cannot retire that
            // dedup marker because every row contains the empty string.
            self.last_question_text = None;
        }

        // Handle terminal events from alacritty (title, clipboard, PTY writes, OSC 133, TUIC)
        let mut tuic_events: Vec<ParsedEvent> = Vec::new();
        let mut claude_protocol_awaiting = false;
        // The last `program-status` report of this chunk: does the program wait?
        let mut program_waits = None;
        // Lifecycle markers retract recovery; they do not announce it. Track the
        // pending snapshot too, since these events are published after this loop.
        let mut recovery_active = state
            .session_maps
            .session_states
            .get(session_id)
            .is_some_and(|session| session.provider_recovery.is_some());
        let mut explicit_idle_in_chunk = false;
        if !term_events.is_empty() {
            use crate::terminal_grid::{Osc133Event, TermEvent};
            // Query replies must not wait for process-tree inspection. Their
            // grid flags are already visible to the input writer at this point.
            if (!self.writer_admission.anonymous()
                || term_events
                    .iter()
                    .any(|event| matches!(event, TermEvent::Tuic { verb, .. } if verb == "writer")))
                && term_events.iter().any(|event| {
                    matches!(
                        event,
                        TermEvent::Tuic { .. }
                            | TermEvent::Osc133 { .. }
                            | TermEvent::Title(_)
                            | TermEvent::ResetTitle
                    )
                })
            {
                self.refresh_writer(state, session_id);
            }
            for evt in term_events {
                let Some((evt, lifecycle_admitted)) = self.writer_admission.receive(evt) else {
                    continue;
                };
                match evt {
                    TermEvent::Bell => {
                        state.emit_pty_event(crate::state::AppEvent::PtyBell {
                            session_id: session_id.to_string(),
                        });
                        #[cfg(feature = "desktop")]
                        if let Some(a) = state.app_handle.read().as_ref() {
                            let _ = a.emit(&format!("pty-bell-{session_id}"), ());
                        }
                    }
                    TermEvent::PtyWrite(response) => {
                        // Four substring scans of a terminal reply, for a
                        // diagnostic error line only. Behind the toggle.
                        if crate::cpu_watchdog::diagnostic_mode()
                            && (response.contains("\x1b[?1049")
                                || response.contains("\x1b[?1047")
                                || response.contains("\x1b[?47l")
                                || response.contains("\x1b[?25h"))
                        {
                            tracing::error!(source = "terminal", session_id = %session_id,
                                "PtyWrite contains DEC private mode sequences! response={:?}",
                                response.as_bytes().iter().take(200).collect::<Vec<_>>());
                        }
                        write_terminal_reply(state, session_id, response.as_bytes(), "PtyWrite");
                    }
                    TermEvent::Title(title) => {
                        #[cfg(feature = "desktop")]
                        if let Some(a) = state.app_handle.read().as_ref() {
                            let _ = a.emit(&format!("pty-title-{session_id}"), &title);
                        }
                        // Some agents signal an awaiting-approval permission prompt by
                        // putting "Action Required" in their OSC 0 title (grok prefixes
                        // "⚠ Action Required - ⠙ - Running: echo … - Execute Shell …";
                        // Codex uses "[ . ] Action Required | …"). Agent-agnostic: any
                        // such title drives this. The title repaints every spinner tick,
                        // so edge-detect the false→true transition and fire the question
                        // exactly once.
                        // DEFERRED (2026-06-11) — grok 0.2.45 in always-approve mode
                        // emits titles like "Run Shell Command echo … - grok" with NO
                        // "Action Required" prefix (verified live). The prefix may be
                        // version/permission-mode specific; the on-screen "◆ …?" prompt
                        // (cliclack path in output_parser) covers real approvals. Re-verify
                        // grok's title in default (non-always-approve) mode before removing.
                        let title_awaiting = title.contains("Action Required");
                        if lifecycle_admitted && title_awaiting && !self.title_awaiting {
                            if agent_type.as_deref() == Some("codex") {
                                // The turn continued past the held Stop into a human wait.
                                silence.lock().codex_stop_requested_at = None;
                            }
                            if self.last_choice_prompt_sig.is_none() {
                                let prompt_text = clean_action_required_title(&title);
                                if agent_type.as_deref() == Some("codex") {
                                    self.codex_approval_question = Some(prompt_text.clone());
                                    self.codex_approval_canceled = false;
                                }
                                tuic_events.push(ParsedEvent::Question {
                                    prompt_text,
                                    confident: true,
                                });
                            }
                        }
                        if lifecycle_admitted {
                            self.title_awaiting = title_awaiting;
                        }
                        state.emit_pty_event(crate::state::AppEvent::PtyTitle {
                            session_id: session_id.to_string(),
                            title,
                        });
                    }
                    TermEvent::ResetTitle => {
                        state.emit_pty_event(crate::state::AppEvent::PtyTitle {
                            session_id: session_id.to_string(),
                            title: String::new(),
                        });
                        #[cfg(feature = "desktop")]
                        if let Some(a) = state.app_handle.read().as_ref() {
                            let _ = a.emit(&format!("pty-title-{session_id}"), "");
                        }
                        if lifecycle_admitted {
                            self.title_awaiting = false;
                        }
                    }
                    TermEvent::ClipboardStore(text) => {
                        #[cfg(feature = "desktop")]
                        if let Some(a) = state.app_handle.read().as_ref() {
                            let _ = a.emit(&format!("pty-clipboard-store-{session_id}"), &text);
                        }
                    }
                    TermEvent::Osc133 {
                        command,
                        params,
                        line,
                    } => {
                        explicit_idle_in_chunk |= lifecycle_admitted && command == 'A';
                        if lifecycle_admitted && command == 'A' && recovery_active {
                            recovery_active = false;
                            tuic_events.push(ParsedEvent::ProviderRecovery { recovery: None });
                        }
                        state
                            .session_maps
                            .has_osc133_integration
                            .insert(session_id.to_string(), ());
                        if lifecycle_admitted {
                            self.handle_osc133_event(command, &params, session_id, state);
                        }
                        // Dual-emitted: there is no bus→window forwarder, so the
                        // desktop event and the bus push are two separate writes of
                        // one signal. The bus copy is what gives a browser/PWA
                        // client its command blocks, gutter marks and Cmd+Up/Down
                        // navigation, through the `osc133` grid-WS frame.
                        let exit_code = parse_osc133_exit_code(command, &params);
                        #[cfg(feature = "desktop")]
                        if let Some(a) = state.app_handle.read().as_ref() {
                            let _ = a.emit(
                                &format!("pty-osc133-{session_id}"),
                                &Osc133Event {
                                    marker: command.to_string(),
                                    line,
                                    exit_code,
                                },
                            );
                        }
                        state.emit_pty_event(crate::state::AppEvent::PtyOsc133 {
                            session_id: session_id.to_string(),
                            marker: command.to_string(),
                            line,
                            exit_code,
                        });
                    }
                    TermEvent::Osc7(url) => {
                        #[allow(clippy::collapsible_if)]
                        if let Ok(cwd) = parse_osc7_cwd(&url) {
                            if let Some(entry) = state.session_maps.sessions.get(session_id) {
                                entry.lock().cwd = Some(cwd.clone());
                            }
                            // `{ cwd }` rather than a bare string so this payload
                            // is identical to the `cwd` grid-WS frame — a WS frame
                            // must carry a `type` discriminator and therefore
                            // cannot be a bare string. Same shape on both
                            // transports means no branch in CanvasTerminal.
                            #[cfg(feature = "desktop")]
                            if let Some(a) = state.app_handle.read().as_ref() {
                                let _ = a.emit(
                                    &format!("pty-cwd-{session_id}"),
                                    serde_json::json!({ "cwd": cwd }),
                                );
                            }
                            state.emit_pty_event(crate::state::AppEvent::PtyCwd {
                                session_id: session_id.to_string(),
                                cwd,
                            });
                        }
                    }
                    TermEvent::Tuic {
                        verb,
                        payload,
                        line,
                    } => match verb.as_str() {
                        // A report cannot open a turn that hooks close: Claude
                        // reports `working` while a background shell runs after
                        // its Stop hook, at an idle composer (#3582-533d).
                        "program-status" if payload == "busy" && silence.lock().hook_turns => {}
                        "claude-hook" if agent_type.as_deref() == Some("claude") => {
                            let activity = self
                                .claude_hooks
                                .receive(&payload, self.tuic_session.as_deref());
                            if let Some(end) = self.claude_hooks.take_turn_end()
                                && let Some(mut session) =
                                    state.session_maps.session_states.get_mut(session_id)
                            {
                                session.turn_failure = end.failure;
                                session.subagent_running = end.subagent_running;
                            }
                            if let Some(activity) = activity {
                                self.handle_tuic_state(activity, session_id, state);
                                tuic_events
                                    .extend(tuic_state_awaiting_event(activity, line as i64));
                            }
                        }
                        "state" | "program-status"
                            if agent_type.as_deref() == Some("claude")
                                && payload == "busy"
                                && self.claude_hooks.awaiting() =>
                        {
                            // Another tool cannot resolve the permission owner.
                        }
                        "grok-hook" if agent_type.as_deref() == Some("grok") => {
                            if let Some(activity) = self
                                .grok_hooks
                                .receive(&payload, self.tuic_session.as_deref())
                            {
                                explicit_idle_in_chunk |= activity == "idle";
                                if self.grok_hooks.take_failure()
                                    && let Some(mut session) =
                                        state.session_maps.session_states.get_mut(session_id)
                                {
                                    session.turn_failure = Some("unknown".into());
                                }
                                self.handle_tuic_state(activity, session_id, state);
                                // Queue every clear, including idle, in receipt order.
                                // The accumulator may not have applied an earlier wait yet.
                                if let Some(event) = tuic_state_awaiting_event(
                                    if activity == "idle" { "busy" } else { activity },
                                    line as i64,
                                ) {
                                    tuic_events.push(event);
                                }
                            }
                        }
                        "state" | "program-status"
                            if agent_type.as_deref() == Some("grok")
                                && self.grok_hooks.active() =>
                        {
                            // Inherited coarse hooks cannot correlate their tool/turn.
                        }
                        // A plain shell tab learns `agent_type` only on the 1 s
                        // silence tick, so ego's first frames arrive before it.
                        "agent-event" if matches!(agent_type.as_deref(), None | Some("ego")) => {
                            // Turn frames own busy and idle; coarse frames own the wait.
                            explicit_idle_in_chunk |=
                                self.receive_ego_background_event(state, session_id, &payload);
                        }
                        "agent-tool"
                            if matches!(agent_type.as_deref(), Some("pi" | "opencode")) =>
                        {
                            // Metadata only: the coarse state frames own busy and idle.
                            crate::agent_tool_readout::receive_frame(
                                &mut self.agent_tools,
                                &payload,
                                self.tuic_session.as_deref(),
                            );
                        }
                        "pi-event" if agent_type.as_deref() == Some("pi") => {
                            // Metadata only: quota headers, never busy, idle or awaiting.
                            crate::provider_quota::pi::receive_event(
                                &state.provider_quota,
                                session_id,
                                &payload,
                                self.tuic_session.as_deref(),
                            );
                        }
                        // The refusal text of ego's next `state=error` (`;` sent as `,`).
                        "error" if matches!(agent_type.as_deref(), None | Some("ego")) => {
                            if let Some(mut session) =
                                state.session_maps.session_states.get_mut(session_id)
                            {
                                session.last_error = Some(payload.clone());
                            }
                        }
                        // The cause of the `program-status` error that follows.
                        // ego names its own cause in the `error` frame above.
                        "program-error"
                            if agent_type.as_deref().is_some_and(|agent| agent != "ego") =>
                        {
                            note_program_error(state, session_id, &payload);
                        }
                        "ego-recovery" if agent_type.as_deref() == Some("ego") => {
                            if let Some(event) =
                                crate::output_parser::parse_provider_recovery(&payload)
                            {
                                if let ParsedEvent::ProviderRecovery { recovery } = &event {
                                    recovery_active = recovery.is_some();
                                }
                                tuic_events.push(event);
                            }
                        }
                        "codex-session" => {
                            // A Codex child's own prompt carries the lead's session
                            // id and the child's rollout: never rebind Chat to it.
                            if !codex_tools::CodexTools::is_child_identity(
                                &payload,
                                self.tuic_session.as_deref(),
                            ) {
                                crate::codex_binding::receive(
                                    state,
                                    session_id,
                                    self.tuic_session.as_deref(),
                                    &payload,
                                );
                            }
                            self.codex_tools
                                .observe_identity(&payload, self.tuic_session.as_deref());
                        }
                        "codex-tool" if agent_type.as_deref() == Some("codex") => {
                            let native_session =
                                state.session_maps.session_states.get(session_id).and_then(
                                    |session| {
                                        session
                                            .codex_binding
                                            .as_ref()
                                            .map(|binding| binding.session_id.clone())
                                    },
                                );
                            let activity = self.codex_tools.receive(
                                &payload,
                                self.tuic_session.as_deref(),
                                native_session.as_deref(),
                            );
                            match activity {
                                Some(codex_tools::Activity::Question(prompt_text)) => {
                                    tuic_events.push(ParsedEvent::Question {
                                        prompt_text,
                                        confident: true,
                                    });
                                }
                                Some(codex_tools::Activity::Busy) => {
                                    // Tool noise must not dismiss an existing native or screen approval.
                                    let waiting = self.codex_tools.awaiting()
                                        || state
                                            .session_maps
                                            .session_states
                                            .get(session_id)
                                            .is_some_and(|session| session.awaiting_input);
                                    if !waiting {
                                        self.handle_tuic_state("busy", session_id, state);
                                    }
                                }
                                Some(
                                    activity @ (codex_tools::Activity::Answered
                                    | codex_tools::Activity::Ended),
                                ) => {
                                    let activity =
                                        if matches!(activity, codex_tools::Activity::Ended) {
                                            "idle"
                                        } else {
                                            "busy"
                                        };
                                    explicit_idle_in_chunk |= activity == "idle";
                                    self.handle_tuic_state(activity, session_id, state);
                                    // Queue in wire order even if the accumulator has not seen the question yet.
                                    tuic_events.extend(tuic_state_awaiting_event("busy", -1));
                                }
                                Some(codex_tools::Activity::Settled) => {
                                    // The lead stopped earlier; its last child ends the turn.
                                    // An open human wait is not touched.
                                    explicit_idle_in_chunk = true;
                                    self.handle_tuic_state("idle", session_id, state);
                                }
                                None => {}
                            }
                        }
                        "state" | "program-status"
                            if !terminal_output && agent_type.as_deref() == Some("ego") =>
                        {
                            // Ego has no installed hook. A nested agent's legacy
                            // prompt must not take over ego's native PTY lifecycle.
                        }
                        "state" | "program-status" => {
                            if verb == "state" && matches!(payload.as_str(), "busy" | "prompt") {
                                silence.lock().hook_turns = true;
                            }
                            if agent_type.as_deref() == Some("codex") {
                                if payload == "awaiting" {
                                    silence.lock().codex_stop_requested_at = None;
                                }
                                // A Codex child's prompt is not a lead turn (#2635-8052).
                                if payload == "prompt" && self.codex_tools.take_child_prompt() {
                                    continue;
                                }
                                // Live children keep a lead that already stopped busy.
                                if payload == "idle" && self.codex_tools.hold_for_children() {
                                    continue;
                                }
                            }
                            if agent_type.as_deref() == Some("claude") && payload == "idle" {
                                self.claude_hooks.clear();
                            }
                            // Codex can emit completion while an approval or /plan
                            // question is still unanswered. Require the same currently
                            // rendered dialog and its active controls. Real answer input
                            // retires the controls before subsequent idle is accepted.
                            let open_codex_dialog = !self.codex_tools.awaiting()
                                && payload == "idle"
                                && agent_type.as_deref() == Some("codex")
                                && state
                                    .session_maps
                                    .session_states
                                    .get(session_id)
                                    .is_some_and(|session| {
                                        session.awaiting_input
                                            && session.choice_prompt.as_ref().is_some_and(|prompt| {
                                                matches!(
                                                    crate::output_parser::parse_choice_prompt(&screen_buf),
                                                    Some(ParsedEvent::ChoicePrompt { title, .. })
                                                        if title == prompt.title
                                                )
                                            })
                                    });
                            if open_codex_dialog {
                                tracing::warn!(
                                    session_id,
                                    "Ignoring delayed idle while native Codex dialog is unanswered"
                                );
                                continue;
                            }
                            // Native ego foreground ownership begins at its first
                            // turn or compaction, not session_start: startup still
                            // reaches the ready composer through coarse idle.
                            // After that boundary, nested coarse frames cannot
                            // replace the native foreground lifecycle.
                            let ego_session = matches!(agent_type.as_deref(), None | Some("ego"))
                                && self.ego_events.session_active();
                            let ego_turns = ego_session && self.ego_events.foreground_owned();
                            // After ContextOverflow the native turn is closed,
                            // but foreground work waits for compaction admission.
                            // If admission fails, ego's ready composer reports error.
                            let ego_composer_error = ego_turns
                                && payload == "error"
                                && !self.ego_events.turn_active()
                                && !self.ego_events.compacting();
                            let coarse_shell = !ego_turns || ego_composer_error;
                            if coarse_shell {
                                if matches!(payload.as_str(), "idle" | "prompt" | "error") {
                                    self.codex_tools.clear();
                                    self.retire_tools();
                                }
                                explicit_idle_in_chunk |=
                                    matches!(payload.as_str(), "idle" | "error");
                            }
                            // Coarse owned work belongs to the native session,
                            // including busy emitted before its first turn_start.
                            if ego_session {
                                note_ego_owned_work(state, session_id, &payload);
                                // Retain refusal metadata without closing an open
                                // native turn before its matching turn_end.
                                if ego_turns
                                    && payload == "error"
                                    && let Some(mut session) =
                                        state.session_maps.session_states.get_mut(session_id)
                                {
                                    session.agent_error = true;
                                }
                            }
                            // A Codex Stop-hook idle only requests the stop (#3160-8006).
                            let held_stop =
                                payload == "idle" && defer_codex_stop(state, session_id);
                            if coarse_shell && !held_stop {
                                self.handle_tuic_state(&payload, session_id, state);
                            }
                            if matches!(payload.as_str(), "busy" | "idle" | "error")
                                && recovery_active
                            {
                                recovery_active = false;
                                tuic_events.push(ParsedEvent::ProviderRecovery { recovery: None });
                            }
                            if agent_type.as_deref() == Some("claude") {
                                match payload.as_str() {
                                    "awaiting" => claude_protocol_awaiting = true,
                                    "busy" | "idle" | "prompt" | "error" => {
                                        claude_protocol_awaiting = false;
                                        self.claude_deferred_protocol_wait = false;
                                    }
                                    _ => {}
                                }
                            }
                            if verb == "program-status" {
                                program_waits = Some(payload == "awaiting");
                            }
                            if let Some(evt) = tuic_state_awaiting_event(&payload, line as i64) {
                                tuic_events.push(evt);
                            }
                        }
                        "suggest" => {
                            // Tolerate an optional `[ … ]` wrapper so this OSC
                            // channel accepts the same payload as the text token
                            // (`suggest: [ A | B | C ]`).
                            let inner = payload.trim();
                            let inner = inner.strip_prefix('[').unwrap_or(inner);
                            let inner = inner.strip_suffix(']').unwrap_or(inner);
                            let items: Vec<String> = inner
                                .split('|')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            if !items.is_empty() {
                                tuic_events.push(ParsedEvent::Suggest { items });
                            }
                        }
                        "intent" => {
                            let (text, title) = if let Some(paren_start) = payload.rfind('(') {
                                let desc = payload[..paren_start].trim().to_string();
                                let t = payload[paren_start + 1..]
                                    .trim_end_matches(')')
                                    .trim()
                                    .to_string();
                                (desc, if t.is_empty() { None } else { Some(t) })
                            } else {
                                (payload.clone(), None)
                            };
                            if let Some(event) = silence.lock().accept_intent(text, title) {
                                tuic_events.push(event);
                            }
                        }
                        "block" => {
                            let (action, exit_code) =
                                if let Some(rest) = payload.strip_prefix("end;") {
                                    ("end".to_string(), rest.parse::<i32>().ok())
                                } else {
                                    (payload.clone(), None)
                                };
                            if action == "start" || action == "end" {
                                tuic_events.push(ParsedEvent::AgentBlock {
                                    action,
                                    line: line as i64,
                                    exit_code,
                                });
                            }
                        }
                        _ => {}
                    },
                    TermEvent::MouseCursorDirty | TermEvent::CursorBlinkingChange => {}
                }
            }
        }

        // Write to ring buffer and broadcast to WebSocket clients while
        // holding the ring lock. Serializing these two steps prevents a race
        // with WS catch-up: a newly-connecting handler that also takes
        // ring.lock() for its snapshot cannot observe a state where the byte
        // is in the ring but also still queued for live delivery, which
        // would cause the catch-up and the live stream to replay the same
        // bytes to the client.
        let mut output_offset_after_chunk = 0;
        if let Some(ring) = state.session_maps.output_buffers.get(session_id) {
            let mut ring_guard = ring.lock();
            if terminal_output {
                ring_guard.write(data.as_bytes());
                crate::state::broadcast_to_ws_clients(&state.ws_clients, session_id, data);
            }
            output_offset_after_chunk = ring_guard.total_written;
            drop(ring_guard);
        }

        // Parse events: OSC 9;4 progress from raw stream, others from clean rows.
        // One critical section for every flag this chunk reads out of
        // SilenceState — `hook_state_seen` used to take the lock a second time
        // a few lines below, for a single bool.
        let (
            in_resize_grace,
            in_startup_grace,
            parser_dedup_reset,
            native_turn_source,
            hook_state_seen,
        ) = {
            let mut sl = silence.lock();
            (
                sl.is_resize_grace(),
                sl.is_startup_grace(),
                sl.take_parser_dedup_reset(),
                sl.native_state.activity().is_some(),
                sl.native_state_received(),
            )
        };
        // A line was submitted since the last chunk: the same API error or
        // session conflict recurring now is a new failure, not a repaint.
        if parser_dedup_reset {
            self.parser.reset_input_dedup();
        }
        let suppress_notifications = in_resize_grace || in_startup_grace;
        // Claude's blocked report can precede both the preview and the native
        // permission receipt. Hold either signal while its draft blocks answers.
        let claude_wait = agent_type.as_deref() == Some("claude")
            && (self.claude_hooks.wait_request().is_some()
                || claude_protocol_awaiting
                || self.claude_deferred_protocol_wait);
        let was_deferred = self.claude_draft_wait;
        self.claude_draft_wait = claude_wait
            && (was_deferred || claude_hooks::composer_has_draft(&screen_buf))
            && !claude_hooks::has_answer_footer(&screen_buf);
        self.claude_deferred_protocol_wait = self.claude_draft_wait
            && (claude_protocol_awaiting || self.claude_deferred_protocol_wait);
        if was_deferred && claude_wait && !self.claude_draft_wait {
            self.last_question_text = None;
            tuic_events.extend(tuic_state_awaiting_event("awaiting", -1));
        }
        // After this chunk's hook receipts: name the request a live wait belongs to.
        self.publish_wait(state, session_id);
        let mut events = tuic_events;
        // The watcher asks only on a screen that this chunk leaves unread.
        let screen_asks = program_waits.is_some_and(|waits| {
            let unread = screen_activity == AgentScreenActivity::Unknown;
            first_turn::note_wait_report(state, session_id, waits && unread)
        });
        // The plugin of OpenCode reports a permission without its text; the screen has it.
        let permission_has_text = if screen_present {
            opencode_permission.is_some()
        } else {
            self.opencode_permission_question.is_some()
        };
        if screen_asks
            || permission_has_text
            || (claude_protocol_awaiting && startup_dialog::answers_open_dialog(state, session_id))
        {
            events.retain(|event| {
                !matches!(event, ParsedEvent::Question { prompt_text, .. } if prompt_text.is_empty())
            });
        }
        events.extend(self.publish_tool());
        events.extend(self.publish_ego_turn());
        // Hook-instrumented sessions get awaiting from OSC 7770; drop heuristic
        // (regex) Question events from the parser so they don't double-fire.
        let hook_instrumented = state
            .session_maps
            .session_states
            .get(session_id)
            .map(|s| s.hook_instrumented)
            .unwrap_or(false)
            && hook_state_seen;
        // Capture tap: off by default, one relaxed atomic load when it is.
        // Recorded before any parsing so a fixture replays exactly the bytes
        // the detectors saw, chunk boundaries included — those boundaries are
        // themselves a failure mode (a split OSC matches nothing).
        if crate::pty_capture::is_enabled() {
            let capture_geometry = state.grid.vt_log_buffers.get(session_id).map(|vt| {
                let vt = vt.lock();
                (vt.grid_screen_lines() as u16, vt.grid_columns() as u16)
            });
            crate::pty_capture::record_with_geometry(session_id, data.as_bytes(), capture_geometry);
        }

        if terminal_output {
            let mut raw = Vec::new();
            raw_stream_events(&mut self.raw_carry, data, &mut raw);
            if !self.writer_admission.anonymous() {
                raw.clear();
            }
            // A desktop notification (OSC 777 or OSC 9) only names that the
            // agent waits. When a native dialog or another confident wait is
            // already live, the screen or a hook owns it with the real title;
            // the generic body must not relabel it (claude-narrow-2093: "Pick a
            // colour?" became "Claude needs your permission").
            if self.last_choice_prompt_sig.is_some()
                || silence.lock().awaiting_rank() == Some(EvidenceRank::Protocol)
            {
                raw.retain(|e| !matches!(e, ParsedEvent::Question { .. }));
            }
            events.extend(raw);
        }
        let agent_active_for_parse = state
            .session_maps
            .session_states
            .get(session_id)
            .map(|s| s.agent_type.is_some())
            .unwrap_or(false);
        let mut breaks = IntentBreaks::default();
        if agent_active_for_parse
            && (intent_candidate.is_some() || silence.lock().open_intent.is_some())
        {
            self.intent_break_parser
                .advance(&mut breaks, data.as_bytes());
        }
        let mut intent_events = Vec::new();
        if agent_active_for_parse {
            let candidate = intent_candidate.and_then(|(line, anchor_text)| {
                let ParsedEvent::Intent { text, title } =
                    crate::output_parser::parse_intent(&line.text, true)?
                else {
                    return None;
                };
                Some((line, anchor_text, text, title))
            });
            let mut sl = silence.lock();
            let mut candidate_grew = false;
            let mut same_anchor_repaint = false;
            if let Some((line, anchor_text, text, title)) = candidate {
                candidate_grew = sl.open_intent.as_ref().map_or(!breaks.strong, |open| {
                    text.starts_with(&open.text) && text.len() > open.text.len()
                });
                same_anchor_repaint = sl
                    .open_intent
                    .as_ref()
                    .is_some_and(|open| open.anchor_text == anchor_text);
                let compatible = sl.open_intent.as_ref().is_some_and(|open| {
                    text.starts_with(&open.text)
                        || open.text.starts_with(&text)
                        || same_anchor_repaint
                });
                if sl.open_intent.is_some()
                    && !compatible
                    && let Some(event) = sl.close_open_intent()
                {
                    intent_events.push(event);
                }
                // Ink can erase the continuation row, briefly paint the next
                // paragraph there, then move the intact anchor up one row and
                // finish its title. Keep the longer candidate during that gap.
                if let Some(title) = title {
                    sl.open_intent = None;
                    if let Some(event) = sl.accept_intent(text, Some(title)) {
                        intent_events.push(event);
                    }
                } else if sl.last_intent.as_ref() != Some(&(text.clone(), None))
                    && !(same_anchor_repaint
                        && sl
                            .open_intent
                            .as_ref()
                            .is_some_and(|open| !text.starts_with(&open.text)))
                {
                    let start_row = if same_anchor_repaint {
                        sl.open_intent
                            .as_ref()
                            .map_or(intent_origin + line.start_row, |open| open.start_row)
                    } else {
                        intent_origin + line.start_row
                    };
                    sl.open_intent = Some(OpenIntent {
                        text,
                        anchor_text,
                        start_row,
                        end_row: start_row + line.end_row.saturating_sub(line.start_row),
                    });
                }
            }
            let close = sl.open_intent.as_ref().is_some_and(|open| {
                let end_row = open.end_row.saturating_sub(intent_origin);
                let prose_below = !candidate_grew
                    && !same_anchor_repaint
                    && changed_rows.iter().any(|row| {
                        row.row_index > end_row
                            && !row.text.trim().is_empty()
                            && !is_chrome_row(&row.text)
                            && crate::output_parser::structured_token_anchor(&row.text).is_none()
                    });
                let broken_line = breaks.any
                    && !candidate_grew
                    && !same_anchor_repaint
                    && cursor_row.is_some_and(|row| row > end_row);
                let replaced = !same_anchor_repaint
                    && changed_rows.iter().any(|row| {
                        intent_origin + row.row_index == open.start_row
                            && crate::output_parser::structured_token_anchor(&row.text)
                                != Some(crate::output_parser::StructuredTokenAnchor::Intent)
                    });
                (prose_below || broken_line || replaced) && !incomplete_intent_title(&open.text)
                    || explicit_idle_in_chunk
            });
            if close && let Some(event) = sl.close_open_intent() {
                intent_events.push(event);
            }
        }
        // Cursor-completeness guard: parse a suggest token from the bounded grid
        // prefix through the cursor, never from stale cells to its right. When a
        // soft-wrapped continuation changes in a later chunk, replace its whole
        // physical range with one synthetic logical row so the unchanged anchor
        // remains available to the existing parser. Intent capture is handled
        // by the open state above.
        let mut structured_rows = None;
        let structured_prefix = logical_prefix
            .filter(|prefix| crate::output_parser::structured_token_anchor(&prefix.text).is_some())
            .or_else(|| {
                physical_prefix.filter(|prefix| {
                    self.parser
                        .is_complete_suggest(&prefix.text, agent_active_for_parse)
                })
            });
        if let Some(prefix) = structured_prefix {
            let intersects = changed_rows
                .iter()
                .any(|row| (prefix.start_row..=prefix.end_row).contains(&row.row_index));
            if intersects
                && let Some(anchor) = crate::output_parser::structured_token_anchor(&prefix.text)
            {
                let complete_suggest = anchor
                    == crate::output_parser::StructuredTokenAnchor::Suggest
                    && self
                        .parser
                        .is_complete_suggest(&prefix.text, agent_active_for_parse);
                let mut rows: Vec<_> = changed_rows
                    .iter()
                    .filter(|row| !(prefix.start_row..=prefix.end_row).contains(&row.row_index))
                    .cloned()
                    .collect();
                if complete_suggest {
                    rows.push(crate::state::ChangedRow {
                        row_index: prefix.start_row,
                        text: prefix.text,
                    });
                    rows.sort_by_key(|row| row.row_index);
                }
                structured_rows = Some(rows);
            }
        } else if let Some(cursor_row) = cursor_row
            && changed_rows.iter().any(|row| {
                row.row_index == cursor_row
                    && crate::output_parser::structured_token_anchor(&row.text).is_some()
            })
        {
            structured_rows = Some(
                changed_rows
                    .iter()
                    .filter(|row| row.row_index != cursor_row)
                    .cloned()
                    .collect(),
            );
        }
        let rows = structured_rows.as_deref().unwrap_or(&changed_rows);
        // Claude redraws earlier responses while submitting the next composer,
        // and ego scrolls them up as the follow-up turn streams: a previous
        // turn's `suggest:` row is re-parsed as a fresh suggestion and declares
        // the new turn complete before it has worked (#2924-b811). Only
        // suggestions below the latest submitted prompt belong to this turn.
        // Exclude the live input box so an unsent draft is not a boundary.
        let suggest_prompt_glyph = match agent_type.as_deref() {
            Some("claude") => Some('❯'),
            Some("ego") => Some('>'),
            Some("opencode") => Some('›'),
            _ => None,
        };
        let suggest_floor = suggest_prompt_glyph
            .filter(|_| screen_present)
            .and_then(|glyph| {
                let end =
                    crate::chrome::find_agent_chrome_cutoff(&screen_buf, agent_type.as_deref())
                        .unwrap_or(screen_buf.len());
                screen_buf[..end].iter().rposition(|row| {
                    row.strip_prefix(glyph)
                        .is_some_and(|draft| !draft.trim().is_empty())
                })
            });
        events.extend(
            self.parser
                .parse_clean_lines_with_suggest_floor(rows, agent_active_for_parse, suggest_floor)
                .into_iter()
                .filter(|e| !suppress_heuristic_question(hook_instrumented, e)),
        );
        events.extend(intent_events);

        // Heuristic agent-block detection for Claude Code tool calls.
        // CC renders tool calls as `⏺ ToolName(args)` — detect these and
        // synthesize AgentBlock start/end events so the block system works
        // without CC emitting OSC 7770;block= sequences.
        if !agent_active_for_parse && let Some(prev) = self.last_agent_block_line.take() {
            events.push(ParsedEvent::AgentBlock {
                action: "end".into(),
                line: prev as i64,
                exit_code: None,
            });
        }
        if agent_active_for_parse {
            for row in &changed_rows {
                if is_cc_tool_call_header(&row.text) {
                    let abs_line = history_size + row.row_index;
                    if Some(abs_line) == self.last_agent_block_line {
                        continue;
                    }
                    if let Some(prev) = self.last_agent_block_line {
                        events.push(ParsedEvent::AgentBlock {
                            action: "end".into(),
                            line: prev as i64,
                            exit_code: None,
                        });
                    }
                    events.push(ParsedEvent::AgentBlock {
                        action: "start".into(),
                        line: abs_line as i64,
                        exit_code: None,
                    });
                    self.last_agent_block_line = Some(abs_line);
                }
            }
        }

        // The snapshot was refilled once inside the vt_log lock scope above and
        // is handed to every consumer below as one borrowed slice.
        let screen_cache: Option<&[String]> = screen_present.then_some(screen_buf.as_slice());

        // Slash menu detection — use full screen rows (not chrome-trimmed).
        // Claude Code v2.1+ renders autocomplete items BELOW the prompt chrome,
        // so trimming to above-chrome would discard the menu. parse_slash_menu
        // scans bottom-up, skips empty rows, and stops at the first non-matching
        // row (separator/chrome), so it safely finds items regardless of position.
        let slash_on = state
            .session_maps
            .slash_mode
            .get(session_id)
            .is_some_and(|v| v.load(std::sync::atomic::Ordering::Relaxed));
        if let Some(screen) = screen_cache {
            let menu = slash_on
                .then(|| crate::output_parser::parse_slash_menu(screen))
                .flatten();
            if let Some(event) = menu {
                self.slash_menu_visible = true;
                events.push(event);
            } else if self.slash_menu_visible {
                // Exact commands and zero matches close completion without a
                // submitted line. Retract once, not on every busy output chunk.
                self.slash_menu_visible = false;
                events.push(ParsedEvent::SlashMenu { items: Vec::new() });
            }
        }

        // Native receipts own permission/history heuristics, not strict Ask forms.
        // Filter heuristic events before adding independently validated native dialogs.
        if agent_type.as_deref() == Some("grok")
            && self.grok_hooks.active()
            && !self.grok_hooks.awaiting()
        {
            events.retain(|event| {
                !matches!(
                    event,
                    ParsedEvent::Question { .. } | ParsedEvent::ChoicePrompt { .. }
                )
            });
        }

        // ChoicePrompt detection — numbered confirmation dialogs rendered below
        // the prompt line (edit-confirm, bash-confirm, apply-patch). Runs on
        // every chunk (unlike slash_menu which is gated by slash_mode) because
        // these dialogs appear asynchronously when the agent requests input.
        // Parser uses a strict shape (title with ?/verb + ≥2 numbered options)
        // so false-positive cost is low. Dedup via last_choice_prompt_sig
        // guards against repaint re-emission.
        if events
            .iter()
            .any(|event| matches!(event, ParsedEvent::UserInput { .. }))
        {
            self.choice_prompt_needs_repaint = true;
        }
        let text_row_before = self.choice_text_row;
        let mut closed_notes = None;
        if let Some(screen) = screen_cache {
            self.choice_text_row = agent_type.as_deref() == Some("claude")
                && tuic_terminal::native_dialog::read_native_dialog(screen)
                    .is_some_and(|dialog| dialog.text_row);
            let choice = if agent_type.as_deref() == Some("claude") {
                crate::output_parser::parse_claude_ask_user_question(screen)
                    .or_else(|| crate::output_parser::parse_choice_prompt(screen))
            } else if agent_type.as_deref() == Some("ego") {
                let rows = ego_question_rows.as_deref().unwrap_or(screen);
                crate::output_parser::parse_ego_question(rows)
                    .or_else(|| crate::output_parser::parse_ego_approval(rows))
            } else if agent_type.as_deref() == Some("grok") {
                let permission_or_legacy = !self.grok_hooks.active() || self.grok_hooks.awaiting();
                crate::output_parser::parse_grok_question(screen)
                    .filter(|event| {
                        permission_or_legacy
                            || match event {
                                ParsedEvent::Question { .. } => true, // Strict Ask free-text form.
                                ParsedEvent::ChoicePrompt { options, .. } => {
                                    options.last().is_some_and(|option| option.key == "z")
                                }
                                _ => false,
                            }
                    })
                    .or_else(|| {
                        permission_or_legacy
                            .then(|| crate::output_parser::parse_choice_prompt(screen))
                            .flatten()
                    })
            } else if agent_type.as_deref() == Some("agy") {
                crate::output_parser::parse_agy_dialog(screen)
            } else if agent_type.as_deref() == Some("codex") {
                crate::output_parser::parse_choice_prompt(screen)
                    .or_else(|| crate::output_parser::parse_codex_question_notes(screen))
            } else {
                crate::output_parser::parse_choice_prompt(screen)
            };
            if agent_type.as_deref() == Some("codex") {
                let notes = match &choice {
                    Some(ParsedEvent::Question { prompt_text, .. }) => Some(prompt_text.clone()),
                    _ => None,
                };
                closed_notes = std::mem::replace(&mut self.codex_notes_question, notes)
                    .filter(|_| choice.is_none());
                if closed_notes.is_some() {
                    self.last_question_text = None;
                }
            }
            // A native radio form can switch to free text without leaving the
            // question. Retire old buttons before publishing the text-only wait.
            if matches!(choice, Some(ParsedEvent::Question { .. }))
                && self.last_choice_prompt_sig.take().is_some()
            {
                // The form can open its text field again with the same title.
                self.last_question_text = None;
                events.push(ParsedEvent::ChoiceCleared);
            }
            match choice {
                Some(evt) => events.push(evt),
                // Dialog is no longer on screen — retire its dedup signature so the
                // same dialog is detected again the next time it appears, instead of
                // being swallowed for the rest of the session.
                None => {
                    self.choice_prompt_needs_repaint = false;
                    self.choice_input_resolved = false;
                    if self.last_choice_prompt_sig.take().is_some() {
                        events.push(ParsedEvent::ChoiceCleared);
                    }
                    // A ready composer shares the empty `>` shape. Only enrich
                    // an existing confident ego wait, after retiring an old selector.
                    if agent_type.as_deref() == Some("ego") {
                        let confident_wait = events
                            .iter()
                            .rev()
                            .find_map(|event| match event {
                                ParsedEvent::Question { confident, .. } => Some(*confident),
                                ParsedEvent::UserInput { .. } => Some(false),
                                _ => None,
                            })
                            .unwrap_or_else(|| {
                                state
                                    .session_maps
                                    .session_states
                                    .get(session_id)
                                    .is_some_and(|session| {
                                        session.awaiting_input
                                            && session.question_confident
                                            && session.choice_prompt.is_none()
                                    })
                            });
                        if confident_wait
                            && let Some(question) =
                                crate::output_parser::parse_ego_free_text_question(screen)
                        {
                            events.push(question);
                        }
                    }
                }
            }
        }

        // Retire the question dedup as soon as its prompt leaves the screen. The
        // marker exists only to stop an Ink menu repaint from re-notifying while
        // the SAME prompt is still displayed; it used to live for the session's
        // lifetime, and since every Ink footer is the byte-identical
        // "Enter to select · ↑/↓ to navigate · Esc to cancel", the first menu of a
        // session permanently swallowed every later one — the awaiting badge was a
        // one-shot per session. Screen absence is the real end-of-prompt signal:
        // the user answering, the agent withdrawing the prompt, and a repaint that
        // scrolls it away all collapse into it.
        if let Some(screen) = screen_cache {
            let prompt_gone = self.last_question_text.as_deref().is_some_and(|last| {
                // The title of the open notes can stand on several rows.
                self.codex_notes_question.as_deref() != Some(last)
                    && !screen.iter().any(|row| row.contains(last))
            });
            if prompt_gone {
                self.last_question_text = None;
            }
        }

        // Re-arm awaiting while an Ink dialog is still on screen.
        //
        // `parse_clean_lines` only sees CHANGED rows, and the footer row is
        // byte-identical across the sub-questions of a multi-question
        // AskUserQuestion ("⊠ CLI.md · □ Exit codes · ✓ Submit"). Answering the
        // first sub-question clears awaiting; the second one repaints its title
        // and options but NOT the footer, so nothing ever set it again and the tab
        // read "working" while the agent sat blocked on the user.
        //
        // Presence of the footer is the whole signal — no title, option or tab-bar
        // parsing, none of which survives the wizard advancing. It re-arms only
        // when the badge is actually off, so a repaint cannot storm: one event per
        // spurious clear, never one per frame. This applies to hooked sessions
        // too: later busy hooks can clear awaiting while the dialog stays open,
        // and a multi-question tool emits its awaiting hook only once.
        // A returned shell can retain the agent's footer above its prompt. Only
        // a live agent identity makes those retained rows an open agent dialog.
        if agent_type.is_some()
            && let Some(screen) = screen_cache
        {
            let (awaiting, has_choice) = state
                .session_maps
                .session_states
                .get(session_id)
                .map(|s| (s.awaiting_input, s.choice_prompt.is_some()))
                .unwrap_or((false, false));
            // The accumulator has not seen this chunk yet. Respect its LAST
            // awaiting mutation: an earlier Question or ChoicePrompt followed
            // by hook-busy's UserInput no longer protects the badge from being cleared.
            let pending_awaiting = events.iter().rev().find_map(|event| match event {
                ParsedEvent::Question { .. } | ParsedEvent::ChoicePrompt { .. } => Some(true),
                ParsedEvent::UserInput { .. } | ParsedEvent::ChoiceCleared => Some(false),
                _ => None,
            });
            let needs_name = unanswered_first_run_dialog.is_some_and(|dialog| {
                state
                    .session_maps
                    .session_states
                    .get(session_id)
                    .is_none_or(|session| {
                        session.question_text.as_deref() != Some(dialog.text.as_str())
                    })
            }) || opencode_permission.as_ref().is_some_and(|text| {
                // Another request took the place of the one that is reported, or the
                // plugin reported the wait before the dialog was painted.
                self.opencode_permission_question
                    .as_ref()
                    .is_some_and(|reported| reported != text)
                    || state
                        .session_maps
                        .session_states
                        .get(session_id)
                        .is_some_and(|session| {
                            session.question_text.as_deref().is_some_and(str::is_empty)
                        })
            });
            if unanswered_first_run_dialog.is_some() {
                // The live native controls supply the one question for this tick.
                events.retain(|event| !matches!(event, ParsedEvent::Question { .. }));
            }
            if let Some(evt) = rearm_awaiting_for_open_dialog(
                screen,
                pending_awaiting.unwrap_or(awaiting) && !needs_name,
                has_choice && unanswered_first_run_dialog.is_none(),
                pending_awaiting == Some(true) && unanswered_first_run_dialog.is_none(),
                unanswered_first_run_dialog
                    .map(|dialog| dialog.text.as_str())
                    .or(opencode_permission.as_deref()),
            ) {
                if opencode_permission.is_some() {
                    self.opencode_permission_question = opencode_permission.clone();
                }
                // Clear the dedup: the badge is off, so this event must reach state.
                self.last_question_text = None;
                events.push(evt);
            }
        }

        let regex_found_question = if suppress_notifications {
            false
        } else {
            events
                .iter()
                .any(|e| matches!(e, ParsedEvent::Question { .. }))
        };

        // Read the turn epoch once so every event in this chunk is attributed to
        // the same turn, and per-turn dedup cannot straddle a boundary mid-chunk.
        let turn_epoch = state
            .session_maps
            .session_states
            .get(session_id)
            .map(|session| session.turn_epoch)
            .unwrap_or(0);

        // Emit events with dedup, grace filtering, and PlanFile resolution.
        for event in &events {
            if self.claude_draft_wait
                && matches!(
                    event,
                    ParsedEvent::Question { .. } | ParsedEvent::ChoicePrompt { .. }
                )
            {
                continue;
            }
            // During startup/resize grace, suppress low-confidence notifications to
            // avoid boot-noise false positives — but let CONFIDENT questions through.
            // An agent can signal an approval prompt via its "Action Required" title
            // (confident), yet its continuous animation keeps resetting last_output,
            // so the startup grace never settles by silence and would otherwise
            // suppress the approval prompt for the full 120s safety cap.
            let suppress_this = suppress_notifications
                && match event {
                    ParsedEvent::Question { confident, .. } => !*confident,
                    // Native ego provider termination is a lifecycle receipt,
                    // not retained screen text resurrected by startup/resize.
                    ParsedEvent::ApiError { pattern_name, .. }
                        if pattern_name == "ego-provider-failure" =>
                    {
                        false
                    }
                    ParsedEvent::RateLimit { .. } | ParsedEvent::ApiError { .. } => true,
                    _ => false,
                };
            if suppress_this {
                continue;
            }

            // Count what the model actually emitted, at the funnel every parsed
            // event passes through. Counted here rather than at emission because a
            // suggest parked for a turn that ends early is still a marker the
            // agent produced (#4421).
            match event {
                ParsedEvent::Intent { .. } => {
                    publish_intent_event(state, session_id, event, turn_epoch);
                    continue;
                }
                ParsedEvent::Suggest { .. } => {
                    state.note_marker(session_id, crate::state::MarkerKind::Suggest)
                }
                _ => {}
            }

            // A session conflict printed at the shell prompt is the agent's
            // own exit message, not agent output to forward.
            if matches!(event, ParsedEvent::AgentSessionConflict { .. })
                && matches!(
                    self.terminal_mode,
                    crate::ai_agent::tui_detect::TerminalMode::Shell
                )
            {
                continue;
            }

            // Suggest: park in SilenceState and defer emission until silence
            // confirms the turn has ended. The frontend used to buffer these
            // events in `pendingSuggest` to compensate for suggest arriving
            // before `shell-state: idle`; gating the emission backend-side
            // removes the race and simplifies the Terminal event handler.
            if let ParsedEvent::Suggest { items } = event {
                let mut silence_state = silence.lock();
                silence_state.mark_suggest_candidate(items.clone(), turn_epoch);
                continue;
            }

            // Dedup status-line: skip only a repeat within the same turn.
            if let ParsedEvent::StatusLine { task_name, .. } = event {
                let seen = (turn_epoch, task_name.clone());
                if self.last_status_task.as_ref() == Some(&seen) {
                    continue;
                }
                self.last_status_task = Some(seen);
            }

            // Dedup question: skip if same prompt_text already emitted. Retired as
            // soon as the prompt leaves the screen (see the screen-absence reset
            // above), so this guards one pending prompt, not the whole session.
            if let ParsedEvent::Question { prompt_text, .. } = event {
                // Empty ego/Grok/Pi native titles are awaiting markers, not screen
                // content. Each marker establishes a wait independently of the
                // previous dialog's presence, shape or repaint bookkeeping.
                if self.last_question_text.as_deref() == Some(prompt_text.as_str())
                    && !(prompt_text.is_empty()
                        && (agent_type.as_deref() == Some("ego")
                            || agent_type.as_deref() == Some("pi")
                            || (agent_type.as_deref() == Some("grok")
                                && self.grok_hooks.awaiting())))
                {
                    continue;
                }
                self.last_question_text = Some(prompt_text.clone());
            }

            // Dedup choice-prompt: skip if same (title + option keys) already emitted.
            // Signature keeps option order and checkbox labels, but ignores highlighted drift so cursor
            // movement within the dialog doesn't re-fire. Retired when the dialog
            // leaves the screen (see the parse site above).
            if let ParsedEvent::ChoicePrompt {
                title,
                options,
                selection_mode,
                ..
            } = event
            {
                let mut sig = format!(
                    "{}|{}",
                    title,
                    options
                        .iter()
                        .map(|o| o.key.as_str())
                        .collect::<Vec<_>>()
                        .join(","),
                );
                if *selection_mode == Some(crate::output_parser::ChoiceSelectionMode::ToggleEnter) {
                    sig.push('|');
                    sig.push_str(
                        &options
                            .iter()
                            .map(|o| o.label.as_str())
                            .collect::<Vec<_>>()
                            .join("|"),
                    );
                }
                let dialog_row_repainted = choice_changed_rows.iter().any(|&row_index| {
                    screen_cache
                        .and_then(|screen| screen.get(row_index))
                        .is_some_and(|row| {
                            row.contains(title)
                                || options.iter().any(|option| row.contains(&option.label))
                        })
                });
                // Ego emits awaiting for each native question. After busy has
                // retired an answer, scrolling its retained rows is not a new
                // wait. A fresh protocol question can still restore the same
                // signature; other agents retain their screen-only recovery.
                let repaint_can_rearm = agent_type.as_deref() != Some("ego")
                    || events
                        .iter()
                        .rev()
                        .find_map(|event| match event {
                            ParsedEvent::Question { confident, .. } => Some(*confident),
                            ParsedEvent::UserInput { .. } => Some(false),
                            _ => None,
                        })
                        .unwrap_or_else(|| {
                            silence.lock().awaiting_rank() == Some(EvidenceRank::Protocol)
                        });
                // The digit of the text row only selects that row, and Enter in its empty
                // field does nothing.
                let form_stays_open = self.choice_input_resolved
                    && (*selection_mode
                        == Some(crate::output_parser::ChoiceSelectionMode::ToggleEnter)
                        || self.choice_text_row
                        || text_row_before);
                if self.last_choice_prompt_sig.as_deref() == Some(sig.as_str())
                    && !((self.choice_prompt_needs_repaint || form_stays_open)
                        && dialog_row_repainted
                        && repaint_can_rearm)
                {
                    continue;
                }
                self.last_choice_prompt_sig = Some(sig);
                self.choice_prompt_needs_repaint = false;
                self.choice_input_resolved = false;
            }

            // Resolve relative plan-file paths to absolute using session CWD.
            // If the file doesn't exist yet (agent announces before writing),
            // queue it for retry — checked each chunk for up to 10 seconds.
            let resolved = if let ParsedEvent::PlanFile { path } = event {
                match self.resolve_planfile_path(path) {
                    Some(p)
                        if self.emitted_planfiles.contains(&p)
                            || self.gaveup_planfiles.contains(&p) =>
                    {
                        // Already emitted, or it exhausted its retry window — skip
                        // (spinner redraws re-parse the same on-screen line).
                        continue;
                    }
                    Some(p) if std::path::Path::new(&p).is_file() => {
                        tracing::info!("[plan-file] Detected: {p} (cwd={:?})", self.session_cwd);
                        self.emitted_planfiles.insert(p.clone());
                        Some(ParsedEvent::PlanFile { path: p })
                    }
                    Some(p) => {
                        // File not on disk yet — queue for retry if not already pending
                        if !self.pending_planfiles.iter().any(|(pp, _)| pp == &p) {
                            tracing::debug!(
                                "[plan-file] Queued for retry: {p} (cwd={:?})",
                                self.session_cwd
                            );
                            let deadline =
                                std::time::Instant::now() + std::time::Duration::from_secs(10);
                            self.pending_planfiles.push((p, deadline));
                        }
                        continue;
                    }
                    None => {
                        tracing::warn!(
                            "[plan-file] Cannot resolve relative path: {path} (cwd={:?})",
                            self.session_cwd
                        );
                        continue;
                    }
                }
            } else {
                None
            };

            let emit_event = resolved.as_ref().unwrap_or(event);

            // Serialize agent-owned waits against foreground retirement. Parsing
            // uses a pre-grid identity snapshot; shell return may revoke it while
            // this chunk is being processed. Enqueue under the same identity lock
            // as exit withdrawal so neither transport can re-arm a retired agent.
            let _identity_guard = if agent_type.is_some()
                && matches!(
                    emit_event,
                    ParsedEvent::Question { .. } | ParsedEvent::ChoicePrompt { .. }
                ) {
                let Some(session) = state.session_maps.session_states.get(session_id) else {
                    continue;
                };
                if session.agent_type != agent_type {
                    continue;
                }
                Some(session)
            } else {
                None
            };

            // Serialize once, reuse for both broadcast and Tauri IPC
            if let Ok(mut json) = serde_json::to_value(emit_event) {
                if let Some(object) = json.as_object_mut() {
                    object.insert("_turn_epoch".to_string(), turn_epoch.into());
                    if matches!(emit_event, ParsedEvent::ChoicePrompt { .. })
                        && agent_type.as_deref() == Some("claude")
                        && _identity_guard.as_ref().is_some_and(|s| {
                            s.wait_request.as_deref() == self.claude_hooks.wait_request()
                        })
                        && let Some(command) = self.claude_hooks.approval_command()
                    {
                        object.insert("command".into(), command.into());
                    }
                    if let ParsedEvent::Question { prompt_text, .. } = emit_event
                        && let Some(dialog) = unanswered_first_run_dialog
                        && dialog.text == *prompt_text
                        && dialog.startup(agent_type.as_deref()).is_some()
                        && let Some(kind) = dialog.kind
                    {
                        object.insert("dialog_kind".to_string(), kind.into());
                    }
                }
                #[cfg(feature = "desktop")]
                if let Some(app) = state.app_handle.read().as_ref() {
                    let _ = app.emit(&format!("pty-parsed-{session_id}"), &json);
                }
                state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                    session_id: session_id.to_string(),
                    parsed: json.into(),
                });
            }
        }

        if screen_present
            && unanswered_first_run_dialog.is_none()
            && matches!(
                screen_activity,
                AgentScreenActivity::Ready | AgentScreenActivity::Interrupted
            )
            && let Some(prompt) =
                state
                    .session_maps
                    .session_states
                    .get(session_id)
                    .and_then(|session| {
                        session
                            .startup_dialog
                            .as_ref()
                            .filter(|dialog| {
                                session.question_text.as_deref() == Some(dialog.text.as_str())
                            })
                            .map(|dialog| dialog.text.clone())
                    })
        {
            // A later tool question is not ours to clear.
            state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                session_id: session_id.to_string(),
                parsed: serde_json::json!({
                    "type": "protocol-question-cleared",
                    "expected_question_text": prompt,
                    "_turn_epoch": turn_epoch,
                })
                .into(),
            });
        }

        // The dialog can also close without a typed line, for example when the
        // request is answered from another client.
        let closed_permission = (screen_present && opencode_permission.is_none())
            .then(|| self.opencode_permission_question.take())
            .flatten();
        if let Some(prompt) = closed_permission.or(closed_notes) {
            state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                session_id: session_id.to_string(),
                parsed: serde_json::json!({
                    "type": "protocol-question-cleared",
                    "expected_question_text": prompt,
                    "_turn_epoch": turn_epoch,
                })
                .into(),
            });
        }

        // Codex can cancel an approval with Esc without emitting a typed line
        // or protocol busy marker. The title has left Action Required and the
        // recorded screen shows the cancellation above its ready composer.
        // Carry the originating prompt so a later, different question cannot
        // be cleared. Require a newly painted cancellation as well: old ones
        // remain in the transcript when another approval opens.
        if agent_type.as_deref() == Some("codex")
            && self.codex_approval_question.is_some()
            && changed_rows
                .iter()
                .any(|row| row.text.contains("You canceled the request"))
        {
            self.codex_approval_canceled = true;
        }
        let canceled_codex_approval = if agent_type.as_deref() == Some("codex")
            && !self.title_awaiting
            && self.codex_approval_canceled
            && matches!(
                screen_activity,
                AgentScreenActivity::Ready | AgentScreenActivity::Interrupted
            )
            && screen_cache.is_some_and(|screen| {
                screen
                    .iter()
                    .any(|row| row.contains("You canceled the request"))
            })
            && !events.iter().any(|event| {
                matches!(
                    event,
                    ParsedEvent::Question { .. } | ParsedEvent::ChoicePrompt { .. }
                )
            }) {
            self.codex_approval_question
                .as_deref()
                .and_then(|expected| {
                    state
                        .session_maps
                        .session_states
                        .get(session_id)
                        .and_then(|session| {
                            (session.awaiting_input
                                && session.question_confident
                                && session.question_text.as_deref() == Some(expected))
                            .then(|| (expected.to_string(), session.turn_epoch))
                        })
                })
        } else {
            None
        };
        if let Some((expected_question_text, turn_epoch)) = canceled_codex_approval {
            self.codex_approval_question = None;
            self.codex_approval_canceled = false;
            state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                session_id: session_id.to_string(),
                parsed: serde_json::json!({
                    "type": "protocol-question-cleared",
                    "expected_question_text": expected_question_text,
                    "_turn_epoch": turn_epoch,
                })
                .into(),
            });
        }

        // Claude prints this tool result when Esc dismisses AskUserQuestion,
        // and `User rejected Claude's plan:` when Esc refuses ExitPlanMode
        // (2.1.316, `claude-plan-reject-2634.tcap`). A bare Esc has no
        // line-input event and Claude sends no PostToolUse or Stop, so its
        // confident notification otherwise stays latched after the completed
        // turn. Require the newly painted result and a ready composer; a
        // dialog still on screen must retain its badge, including while Claude
        // repaints its status line.
        let declined_screen = agent_type.as_deref() == Some("claude")
            && screen_activity == AgentScreenActivity::Ready
            && changed_rows.iter().any(|row| {
                (row.text.contains("User declined") && row.text.contains("answer questions"))
                    || row.text.contains("User rejected Claude's plan")
            })
            && screen_cache.is_some_and(|screen| {
                // Ink can leave the old footer below the ready composer. The
                // choice parser has already retired it when no dialog remains.
                crate::output_parser::ink_dialog_footer(screen).is_none()
                    || events
                        .iter()
                        .any(|event| matches!(event, ParsedEvent::ChoiceCleared))
            })
            && !events.iter().any(|event| {
                matches!(
                    event,
                    ParsedEvent::Question { .. } | ParsedEvent::ChoicePrompt { .. }
                )
            });
        let declined_session = declined_screen
            .then(|| state.session_maps.session_states.get(session_id))
            .flatten()
            .filter(|session| session.awaiting_input && session.question_confident)
            .map(|session| {
                // A live choice overlay owns its own clear; only the shell
                // state below is ours then.
                let question = if session.choice_prompt.is_none() {
                    session.question_text.clone()
                } else {
                    None
                };
                (question, session.turn_epoch)
            });
        if let Some((question, turn_epoch)) = declined_session {
            self.claude_hooks.clear();
            self.publish_wait(state, session_id);
            if let Some(event) = self.publish_tool()
                && let Ok(mut json) = serde_json::to_value(event)
            {
                if let Some(object) = json.as_object_mut() {
                    object.insert("_turn_epoch".to_string(), turn_epoch.into());
                }
                #[cfg(feature = "desktop")]
                if let Some(app) = state.app_handle.read().as_ref() {
                    let _ = app.emit(&format!("pty-parsed-{session_id}"), &json);
                }
                state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                    session_id: session_id.to_string(),
                    parsed: json.into(),
                });
            }
            if let Some(expected_question_text) = question {
                state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                    session_id: session_id.to_string(),
                    parsed: serde_json::json!({
                        "type": "protocol-question-cleared",
                        "expected_question_text": expected_question_text,
                        "_turn_epoch": turn_epoch,
                    })
                    .into(),
                });
            }
            // Esc ends the turn without a Stop hook (live capture: busy, busy,
            // awaiting, then nothing), so the hook-driven BUSY would stay latched
            // with the queue stuck until the next input. The ready composer under
            // the fresh cancellation is the Stop it never sent.
            transition_explicit_shell_state(state, session_id, SHELL_IDLE, "idle", true);
        }

        // Update silence state for fallback question detection.
        let has_status_line = events
            .iter()
            .any(|e| matches!(e, ParsedEvent::StatusLine { .. }));
        let last_q_line = extract_question_line(&changed_rows);
        // A chunk is chrome-only when no real output reached the screen.
        // Path 0: changed_rows is empty — nothing visible happened (cursor
        //   blink, OSC title update, mouse report, SGR-only sequence). Must
        //   count as chrome-only or these periodic re-emits latch the shell
        //   state to busy forever during genuine idle.
        // Path 1: every row has a chrome marker (is_chrome_row).
        // Path 2: parse_status_line detected a spinner pattern (Gemini braille,
        //   Goose status text) AND no row contains real agent output. A row is
        //   "real output" if it is not chrome and not blank — this prevents
        //   has_status_line from suppressing chunks that mix spinner + output.
        let all_chrome_markers = changed_rows.iter().all(|r| is_chrome_row(&r.text));
        let has_suggest = events
            .iter()
            .any(|e| matches!(e, ParsedEvent::Suggest { .. }))
            || rows.iter().any(|row| {
                self.parser
                    .is_complete_suggest(&row.text, agent_active_for_parse)
            });
        let no_real_output = changed_rows.iter().all(|r| {
            is_chrome_row(&r.text)
                || r.text.trim().is_empty()
                || crate::chrome::is_separator_line(&r.text)
                || crate::chrome::is_prompt_line(&r.text)
                // Suggest tokens are protocol markers, not real agent output.
                // Without this, a visible suggest row makes the chunk look like
                // "real output" and increments the question staleness counter.
                || (has_suggest && is_suggest_row(&r.text))
        });
        let chrome_only = !regex_found_question
            && last_q_line.is_none()
            && (changed_rows.is_empty()
                || all_chrome_markers
                || ((has_status_line || has_suggest) && no_real_output));
        // Suggest-only: chunk produced only Suggest events (no real text).
        let suggest_only = has_suggest
            && !regex_found_question
            && last_q_line.is_none()
            && !has_status_line
            && no_real_output;
        // Tool-error detection: scan visible rows for `Error: Exit code N`
        // emitted by Claude Code / Codex at the end of a failing tool call.
        // Fires playError() via silence_timer when followed only by chrome
        // until SILENCE_TOOL_ERROR_THRESHOLD elapses (= turn ended on error).
        //
        // The scan is two regexes per changed row and it used to run INSIDE the
        // SilenceState critical section, holding the lock the silence timer and
        // every sibling reader contend for while it matched. Only its verdict
        // needs the lock.
        let mut error_line: Option<String> = None;
        let mut retry_seen = false;
        for row in changed_rows.iter() {
            if is_retry_line(&row.text) {
                retry_seen = true;
            } else if is_tool_error_line(&row.text) {
                error_line = Some(row.text.trim().to_string());
            }
        }
        {
            let mut sl = silence.lock();
            // Shared with the silence timer (#744-138c): the screen has not
            // changed since this classification unless a later chunk arrives
            // to overwrite it, so the timer reuses this instead of calling
            // `detect_agent_screen_activity` itself — see `cached_screen_activity`.
            sl.record_screen_activity(screen_activity, output_offset_after_chunk);
            sl.on_chunk(
                regex_found_question,
                last_q_line,
                has_status_line,
                chrome_only,
                suggest_only,
            );

            if retry_seen {
                // Agent is auto-retrying a failed API call — hold BUSY across the
                // frozen gap between attempts. Takes precedence over the recovery
                // clear below: the retry line IS real output but is not recovery.
                sl.mark_api_retry();
            } else if let Some(line) = error_line {
                sl.mark_tool_error_candidate(line);
            } else if !chrome_only {
                // Real output without an error/retry line → agent recovered/continued.
                sl.clear_tool_error_on_recovery();
            }
        }

        // Screen activity is evaluated on the full, unfiltered snapshot. The
        // generic chrome cutoff is a presentation/logging boundary and must not
        // erase agent-specific liveness evidence (Codex tool separators are the
        // canonical counterexample).
        // `screen_activity` was classified inside the vt_log lock above, from a
        // borrowed screen — see the note there.
        let working_status_moved = changed_rows
            .iter()
            .any(|row| crate::chrome::is_working_status_row(&row.text));
        let apply_working =
            screen_activity == AgentScreenActivity::Working && !explicit_idle_in_chunk;
        let working_source = if working_status_moved {
            "working-screen-movement"
        } else {
            "working-screen"
        };
        let can_reopen_completed = apply_working && {
            let working_agent_type = state
                .session_maps
                .session_states
                .get(session_id)
                .and_then(|session| session.agent_type.clone());
            working_agent_type.as_deref() == Some("claude")
                || (working_agent_type.as_deref() == Some("codex")
                    && working_source == "working-screen-movement")
        };

        // Stamp last_output_ms for real output and for active spinner repaints.
        // Spinner rows (dingbats ✻, braille ⠋) prove the agent is
        // alive even though they are chrome-only — keeping the timestamp fresh
        // prevents should_transition_idle from firing mid-think.
        //
        // Spinner detection runs on the SAME post-cutoff `changed_rows` as
        // everything else. Real spinners (Gemini braille,
        // Claude `✻ Thinking…`) all render ABOVE the input separator and LEAD
        // their row, so they survive the chrome cutoff and still keep the agent
        // alive here. A status-line HUD's `█░` progress bar or a `·`-bearing
        // footer is NOT a spinner (`is_spinner_row` requires the glyph to lead
        // the line, #446-596f), so it can never keep a session busy even if it
        // renders above the cutoff.
        let has_spinner = chrome_only
            && changed_rows
                .iter()
                .any(|r| crate::chrome::is_spinner_row(&r.text));
        //
        // This, the resize-grace re-arm and the BUSY gate below all read or
        // write the same SilenceState, and each used to take the lock for
        // itself. They are one critical section now; nothing between them
        // touches SilenceState (`stamp_last_output_now` writes an AppState
        // atomic, `begin_suggest_working_turn` the parser), and the ordering
        // inside the section is the ordering the three had.
        let real_activity = (!chrome_only || has_spinner) && !explicit_idle_in_chunk;
        // The working-evidence gate (turn_completed/explicit_idle blocking a
        // stale Working row, unless `can_reopen_completed`) folded in here so
        // this is the ONLY SilenceState lock in the chunk path — previously
        // `apply_working_evidence` took its own separate lock ahead of this
        // one (DEFERRED 2026-09-06). Working evidence and real/spinner
        // activity are both one-shot busy evidence (see the comment on
        // `apply_working_evidence`): recorded to win THIS chunk's CAS via
        // `decide()`, then cleared so they cannot block a later, unrelated
        // idle-evidence recording (e.g. the silence-timeout fallback for a
        // plain shell or an agent with no OSC133/hook integration).
        let (in_resize_grace_after, evidence_snapshot, working_applied, reopened_completion) = {
            let mut sl = silence.lock();
            let mut working_applied = false;
            let mut reopened_completion = false;
            if apply_working && sl.native_state.activity().is_none() {
                let turn_completed = state
                    .session_maps
                    .session_states
                    .get(session_id)
                    .is_some_and(|session| sl.completion_settled_for_epoch(session.turn_epoch));
                let blocked = (turn_completed || sl.explicit_idle()) && !can_reopen_completed;
                if !blocked {
                    let reopen = can_reopen_completed && (turn_completed || sl.explicit_idle());
                    if reopen {
                        // Claude can emit Stop/suggest before a blocking Stop hook
                        // finishes; Codex can start an internal continuation
                        // without a PTY submission. Current semantic movement is
                        // stronger than either stale boundary.
                        sl.reopen_suggest_completion();
                        reopened_completion = true;
                    }
                    sl.note_working_screen();
                    invalidate_background_probe_boundary_locked(state, session_id);
                    let rank = if reopen {
                        EvidenceRank::Protocol
                    } else {
                        EvidenceRank::Screen
                    };
                    sl.evidence.record_busy(rank, working_source);
                    working_applied = true;
                }
            }
            let activity_source = if has_spinner {
                "spinner-active"
            } else {
                "real-activity"
            };
            // Arbitrate BEFORE updating activity metadata: those updates clear
            // idle evidence. Doing them first bypasses record_busy's rank gate
            // and lets decorative repaints reopen a hook-completed turn.
            if real_activity
                && sl.native_state.activity().is_none()
                && (sl.evidence.busy.is_some()
                    || sl
                        .evidence
                        .record_busy(EvidenceRank::Screen, activity_source))
            {
                if has_spinner {
                    sl.note_working_screen();
                } else {
                    sl.note_real_activity();
                }
                invalidate_background_probe_boundary_locked(state, session_id);
            }
            // SIGWINCH reflow repaints content rows for longer than the initial 1s
            // resize grace, but a reflow never grows the buffer — it only repaints
            // existing rows. While such pure-repaint chunks keep arriving within the
            // grace window, re-arm the grace so a resize never flips an idle agent to
            // busy. A growing chunk (genuine new output) is NOT extended, so real work
            // started right after a resize still registers as busy. An already-busy
            // session is unaffected (idle transitions are silence-timer only).
            //
            // The extension has no stop condition of its own — each qualifying chunk
            // pushes the deadline a full RESIZE_GRACE forward — so `vt_output_grew`
            // is the ONLY thing that ends it. It must stay a signal that a working
            // agent actually trips; see its definition for why the alternate screen
            // needs its own answer rather than the durable-log total.
            if !vt_output_grew && sl.is_resize_grace() {
                sl.on_resize();
            }
            (
                sl.is_resize_grace(),
                sl.evidence.clone(),
                working_applied,
                reopened_completion,
            )
        };
        if working_applied {
            stamp_last_output_now(state, session_id, now_epoch_ms());
        }
        if reopened_completion
            && let Some(mut session) = state.session_maps.session_states.get_mut(session_id)
        {
            session.suggested_actions = None;
        }
        if real_activity {
            stamp_last_output_now(state, session_id, now_epoch_ms());
        }

        // Suggest dedup is intentionally not reset on submission: the previous
        // marker may repaint while still visible. Once this turn has real
        // working evidence, however, an identical terminal marker is a valid
        // new completion. Update the parser after this chunk was parsed so a
        // stale marker repainted alongside the first activity remains ignored.
        if !explicit_idle_in_chunk
            && (screen_activity == AgentScreenActivity::Working || !chrome_only || has_spinner)
            && let Some(turn_epoch) = state
                .session_maps
                .session_states
                .get(session_id)
                .map(|session| session.turn_epoch)
        {
            self.parser.begin_suggest_working_turn(turn_epoch);
        }

        // Shell state: reader transitions → BUSY on real output OR active spinner.
        // Idle transitions are handled exclusively by the silence timer to
        // eliminate the two-path race that caused 15+ fix/revert cycles.
        // Load `prev` and drop the shell_states Ref before try_shell_transition (which
        // re-gets the same key): holding a Ref across that second get risks the CONC-C
        // re-entrant-read deadlock (story 099-6526).
        //
        // Working-evidence's CAS is unconditional once recorded (matching the
        // old `apply_working_evidence`, which was never gated by resize grace);
        // real/spinner activity's CAS keeps its own resize-grace gate.
        let prev = if !native_turn_source
            && (working_applied || (real_activity && !in_resize_grace_after))
        {
            state
                .session_maps
                .shell_states
                .get(session_id)
                .map(|atom| atom.load(std::sync::atomic::Ordering::Acquire))
        } else {
            None
        };
        if let Some(prev) = prev
            && let Some(Transition::ToBusy) = decide(
                &evidence_snapshot,
                prev == SHELL_BUSY,
                std::time::Instant::now(),
            )
            && try_shell_transition(state, session_id, prev, SHELL_BUSY, true)
        {
            emit_shell_state(state, session_id, "busy");
        }
        if working_applied || real_activity {
            // One-shot: this evidence must not persist to block a later,
            // unrelated idle-evidence recording (silence-timeout fallback,
            // ready-screen confirmation) — see the comment above.
            let mut silence = silence.lock();
            if silence.evidence.busy.is_some_and(|busy| {
                busy.source == working_source
                    || busy.source == "spinner-active"
                    || busy.source == "real-activity"
            }) {
                silence.evidence.busy = None;
            }
        }

        // Update terminal mode in SessionState when it changes.
        // Detect TUI app from visible screen rows while in alternate buffer.
        if self.terminal_mode.is_fullscreen() {
            let row_texts = changed_rows.iter().map(|row| row.text.as_str());
            if let Some(app) = crate::ai_agent::tui_detect::detect_app_from_rows(row_texts) {
                self.terminal_mode = self.terminal_mode.with_app_hint(app.to_string());
            }
        }
        if let Some(mut entry) = state.session_maps.session_states.get_mut(session_id) {
            let new_mode = if self.terminal_mode.is_fullscreen() {
                Some(self.terminal_mode.clone())
            } else {
                None
            };
            if entry.terminal_mode != new_mode {
                entry.terminal_mode = new_mode;
            }
        }

        self.screen_buf = screen_buf;
        self.queued_idle_flush |= explicit_idle_in_chunk;
        true
    }
}

/// Whether the session's line discipline would swallow a reply written now.
///
/// **Measured 2026-09-07** (capture `f2bddfb0`, frames 25-35): Claude Code
/// emits `ESC[c` *before* it switches the tty out of cooked mode, so our
/// `ESC[?6c` was painted as the literal text `^[[?6c` at the top of the startup
/// banner and never delivered. Claude, having received nothing, re-queried
/// 100ms later from raw mode and got a clean answer. Withholding the premature
/// reply avoids the echo, but it must be queued: not every querier retries.
///
/// **The predicate is `ICANON`, not `ECHO`, and the difference is load-bearing.**
/// `ECHO` decides whether the bytes are *also* painted on screen; `ICANON`
/// decides whether they are *delivered at all*, because a canonical-mode read
/// blocks until a newline that a terminal reply never contains. In cbreak
/// (`ICANON` off, `ECHO` on) the reply reaches the querier immediately — ugly,
/// but read. Gating on `ECHO` there would withhold a reply nothing else will
/// resend and hang the querier, trading a cosmetic defect for a hang.
///
/// A failure to look the tty up answers "no": the old behaviour was to always
/// write, and a reply we cannot prove is undeliverable is better sent than lost.
#[cfg(not(windows))]
fn tty_would_swallow_reply(state: &AppState, session_id: &str) -> bool {
    let Some(entry) = state.session_maps.sessions.get(session_id) else {
        return false;
    };
    let Some(fd) = entry.value().lock().master.as_raw_fd() else {
        return false;
    };
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: `fd` is the live PTY master owned by the session we just locked,
    // and `tcgetattr` only writes through the pointer when it returns 0.
    if unsafe { libc::tcgetattr(fd, termios.as_mut_ptr()) } != 0 {
        return false;
    }
    unsafe { termios.assume_init() }.c_lflag & libc::ICANON != 0
}

/// Serialize a terminal-generated protocol reply with every other PTY write.
///
/// The writer has its own mutex, separate from the session metadata. Waiting
/// here is safe: the reader remains able to drain PTY output even when another
/// thread is blocked in a kernel write, so the old session-lock deadlock cannot
/// occur and mandatory replies are never discarded merely due to contention.
///
/// Replies wait in reader order while the tty is canonical. The frame ticker
/// retries them independently of output, since the child may silently go raw
/// and wait for its reply. See [`tty_would_swallow_reply`].
fn write_terminal_reply(state: &AppState, session_id: &str, response: &[u8], kind: &str) {
    if !state.session_maps.sessions.contains_key(session_id) {
        return;
    }
    let entry = state
        .session_maps
        .terminal_replies
        .entry(session_id.to_string())
        .or_default();
    let mut pending = entry.lock();
    let foreground = foreground_pgid(state, session_id);
    if !pending.bytes.is_empty() && pending.owner_pgid != foreground {
        pending.bytes.clear();
    }
    if pending.bytes.is_empty() {
        pending.owner_pgid = foreground;
    }
    pending.bytes.extend_from_slice(response);
    drain_terminal_replies(state, session_id, &mut pending, kind);
}

fn flush_terminal_replies(state: &AppState, session_id: &str) {
    let Some(entry) = state.session_maps.terminal_replies.get(session_id) else {
        return;
    };
    let mut pending = entry.lock();
    if !pending.bytes.is_empty() {
        drain_terminal_replies(state, session_id, &mut pending, "queued reply");
    }
}

/// Foreground process group of the session's tty, when the platform reports one.
#[cfg(not(windows))]
fn foreground_pgid(state: &AppState, session_id: &str) -> Option<i32> {
    let entry = state.session_maps.sessions.get(session_id)?;
    entry.value().lock().master.process_group_leader()
}

/// ConPTY has no process groups, so Windows never reports a foreground group.
#[cfg(windows)]
fn foreground_pgid(_state: &AppState, _session_id: &str) -> Option<i32> {
    None
}

fn drain_terminal_replies(
    state: &AppState,
    session_id: &str,
    pending: &mut PendingReplies,
    kind: &str,
) {
    #[cfg(not(windows))]
    if tty_would_swallow_reply(state, session_id) {
        // The asking program is gone once the foreground group changed; what is
        // left would be typed into whatever owns the tty next.
        if pending.owner_pgid.is_some() && foreground_pgid(state, session_id) != pending.owner_pgid
        {
            pending.bytes.clear();
        }
        return;
    }
    // Terminal protocol replies are not replacement user input.
    let result = state
        .pty_writer(session_id)
        .ok_or_else(|| "Session not found".to_string())
        .and_then(|writer| {
            let mut writer = writer.lock();
            writer
                .write_all(&pending.bytes)
                .and_then(|()| writer.flush())
                .map_err(|error| format!("Write failed: {error}"))
        });
    match result {
        // Its own capture direction: a `.tcap` then proves which queries TUIC
        // answered, without passing the reply off as typed input.
        Ok(()) => crate::pty_capture::record_reply(session_id, &pending.bytes),
        Err(error) => tracing::warn!(source = "terminal", session_id = %session_id, %kind, %error,
            "Terminal reply failed"),
    }
    // A failed write may have delivered a prefix; replaying it would duplicate
    // protocol bytes. Keep the existing failure reporting instead of retrying IO.
    pending.bytes.clear();
}

/// Flush remaining bytes at EOF through the normal publication sanitizer.
/// Returns the flushed data (may be empty).
fn flush_eof(
    utf8_buf: &mut Utf8ReadBuffer,
    esc_buf: &mut EscapeAwareBuffer,
    processor: &mut ChunkProcessor,
    silence: &Arc<Mutex<SilenceState>>,
    session_id: &str,
    state: &AppState,
) -> String {
    let utf8_tail = utf8_buf.flush();
    let esc_remaining = if utf8_tail.is_empty() {
        esc_buf.flush()
    } else {
        let mut flushed = esc_buf.push(utf8_tail);
        flushed.push_str(&esc_buf.flush());
        flushed
    };
    processor.process_chunk(&esc_remaining, silence, session_id, state);
    processor.masked_data.take().unwrap_or(esc_remaining)
}

type VtProcessResult = (
    Vec<crate::state::ChangedRow>,
    bool,
    Vec<crate::terminal_grid::TermEvent>,
    // Whether the reusable screen snapshot was refilled this tick.
    bool,
    AgentScreenActivity,
    Option<usize>,
    Option<crate::terminal_grid::LogicalPrefix>,
    Option<crate::terminal_grid::LogicalPrefix>,
    usize,
    usize,
    Option<(crate::terminal_grid::LogicalPrefix, String)>,
);

#[cfg(feature = "dictation")]
pub use tuic_dictation::continuous::{VoiceHold, VoiceWrite};

/// Spawn a reader thread that reads from a PTY, processes output, and emits events.
/// Unified for both desktop (Tauri IPC) and headless (event_bus only) modes.
/// 1-minute system load average divided by the online CPU count — a measure of
/// machine-wide CPU oversubscription (NOT this process's own usage, which the
/// cpu_watchdog covers via getrusage). >= 1.0 means the run queue is as long as
/// there are cores: things are queueing and the WebView main thread gets starved.
/// Used to gate the typing frame-throttle so it only kicks in under real load.
/// Returns 0.0 where unavailable (Windows) — throttle stays off, behaviour unchanged.
#[cfg(unix)]
fn system_load_per_core() -> f64 {
    let mut avg = [0f64; 3];
    let n = unsafe { libc::getloadavg(avg.as_mut_ptr(), 3) };
    if n < 1 {
        return 0.0;
    }
    let ncpu = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    let ncpu = if ncpu < 1 { 1.0 } else { ncpu as f64 };
    avg[0] / ncpu
}

#[cfg(not(unix))]
fn system_load_per_core() -> f64 {
    0.0
}

/// Minimum interval (ms) the grid ticker must wait between frame sends.
/// `0` = no floor (send at the full 16 ms tick / ~60 fps), for short bursts so
/// latency stays low. The two floors give the WebView main thread breathing room:
///  - `input_recent` (user typing under CPU saturation) → ~20 fps, the most
///    aggressive floor, so keystroke dispatch + echo aren't stuck behind output.
///  - sustained animation (grid dirty ≥ 6 consecutive ticks, e.g. a spinner TUI)
///    → ~30 fps.
///
/// Typing wins over sustained because it's the latency-critical case.
fn grid_send_min_interval_ms(input_recent: bool, dirty_run: u32) -> u64 {
    const SUSTAINED_DIRTY_TICKS: u32 = 6;
    const SUSTAINED_MIN_INTERVAL_MS: u64 = 33; // ~30 fps while animating
    const INPUT_MIN_INTERVAL_MS: u64 = 50; // ~20 fps while typing under load
    if input_recent {
        INPUT_MIN_INTERVAL_MS
    } else if dirty_run >= SUSTAINED_DIRTY_TICKS {
        SUSTAINED_MIN_INTERVAL_MS
    } else {
        0
    }
}

/// Stamp the per-session last-input timestamp (epoch ms). Read by the grid
/// ticker to throttle frame sends while the user types under CPU saturation,
/// keeping the WebView/browser main thread free for keystroke dispatch + echo.
/// Called before an interactive PTY write (desktop and HTTP/PWA), so a fast
/// echo cannot beat priority arming. Only reader-applied output wakes the ticker.
pub(crate) fn stamp_input_ms(state: &AppState, session_id: &str) {
    record_input_ms(state, session_id);
    if let Some(priority) = state.grid.input_frame_priority.get(session_id) {
        priority.arm(std::time::Instant::now());
    }
}

/// Timestamp-only bookkeeping after successful writes, including automated input.
/// It must not re-arm priority after the reader already applied a fast echo.
pub(crate) fn record_input_ms(state: &AppState, session_id: &str) {
    if let Some(silence) = state.session_maps.silence_states.get(session_id) {
        silence.lock().last_input_at = Some(std::time::Instant::now());
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    state
        .session_maps
        .last_input_ms
        .entry(session_id.to_string())
        .or_insert_with(|| std::sync::atomic::AtomicU64::new(0))
        .store(now_ms, std::sync::atomic::Ordering::Relaxed);
}

/// Apply the semantic effects of a submitted terminal line for every transport.
/// Empty content is still a submission: bare Enter resolves highlighted choices
/// and confirmation prompts, so it must clear an active wait and advance the
/// turn just like a non-empty reply.
pub(crate) fn record_submitted_line(
    state: &Arc<AppState>,
    session_id: &str,
    content: String,
    line: i64,
) {
    // First: the submission below marks the turn busy and retires the dialog.
    note_answer_to_declared_question(state, session_id, &content);
    record_line(state, session_id, content, line, true);
}

/// How long the native prompt of a submitted line can take to arrive: 39 ms in
/// `claude-2.1.358-recalled-answer-3816.tcap`, more when the machine is loaded.
const NATIVE_PROMPT_WINDOW: std::time::Duration = std::time::Duration::from_secs(5);

/// The user submitted a line. It answers the declared question unless a dialog
/// takes it. A line that starts with a slash can be a path or a command of the
/// client, so it waits for the native prompt like a line without text.
fn note_answer_to_declared_question(state: &AppState, session_id: &str, content: &str) {
    let dialog_answered = state
        .session_maps
        .silence_states
        .get(session_id)
        .is_some_and(|silence| silence.lock().dialog_just_answered());
    let busy = state
        .session_maps
        .shell_states
        .get(session_id)
        .is_some_and(|shell| shell.load(Ordering::Acquire) == SHELL_BUSY);
    let content = content.trim();
    {
        let Some(mut session) = state.session_maps.session_states.get_mut(session_id) else {
            return;
        };
        // An idle agent can also carry a confident reminder, which owns no keys.
        let dialog_takes_it = dialog_answered
            || session.choice_prompt.is_some()
            || (session.question_confident && busy);
        if session.declared_question.is_none() || dialog_takes_it {
            return;
        }
        if content.is_empty() || content.starts_with('/') {
            session.unread_submit_at = Some(std::time::Instant::now());
            return;
        }
    }
    state.answer_declared_question(session_id);
}

/// A native prompt just after the user's own Enter confirms an answer that TUIC
/// could not read or tell from a command. Without that Enter, a wake or a subagent started the turn.
fn confirm_unread_answer(state: &AppState, session_id: &str) {
    let confirmed = state
        .session_maps
        .session_states
        .get_mut(session_id)
        .and_then(|mut session| session.unread_submit_at.take())
        .is_some_and(|at| at.elapsed() < NATIVE_PROMPT_WINDOW);
    if confirmed {
        crate::progress::answer_from_session(state, session_id);
        state.answer_declared_question(session_id);
    }
}

/// TUIC typed this line: it answers nothing, and the native prompt that follows it
/// is not the user's. The mark of an outage stays until the agent starts a turn: a
/// written Enter can stay in the composer, and then the next wake is still due.
pub(crate) fn record_automatic_line(
    state: &Arc<AppState>,
    session_id: &str,
    content: String,
    line: i64,
) {
    if let Some(mut session) = state.session_maps.session_states.get_mut(session_id) {
        session.unread_submit_at = None;
    }
    record_line(state, session_id, content, line, false);
}

fn record_line(state: &Arc<AppState>, session_id: &str, content: String, line: i64, by_user: bool) {
    note_submitted_input(state, session_id);
    state.automation_runtime.note_submitted_input(session_id);
    // A submitted line is user input: it lifts a refused turn's block on
    // automated input before the UserInput event republishes the state. The
    // turn is already busy, so no automated wake can claim the composer first.
    // An automatic line leaves an outage marked: only the agent's own turn ends it.
    if let Some(mut session) = state.session_maps.session_states.get_mut(session_id)
        && (by_user || !session.failed_in_outage())
    {
        session.agent_error = false;
        session.agent_error_transient = false;
        session.turn_failure = None;
    }
    if content.split_whitespace().count() >= 10 {
        state
            .session_maps
            .last_prompts
            .insert(session_id.to_string(), content.clone());
    }
    let parsed = ParsedEvent::UserInput { content, line };
    if let Ok(json) = serde_json::to_value(&parsed).map(std::sync::Arc::new) {
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: session_id.to_string(),
            parsed: std::sync::Arc::clone(&json),
        });
        #[cfg(feature = "desktop")]
        if let Some(app) = state.app_handle.read().as_ref() {
            let _ = app.emit(&format!("pty-parsed-{session_id}"), &*json);
        }
    }
    if let Some(ss) = state.session_maps.silence_states.get(session_id) {
        let mut sl = ss.lock();
        sl.suppress_user_input();
        // The parser's api-error / session-conflict dedup lives in the reader
        // thread and cannot observe this event; park the reset for it.
        sl.request_parser_dedup_reset();
    }
}

pub(crate) fn spawn_reader_thread(
    mut reader: Box<dyn Read + Send>,
    paused: Arc<AtomicBool>,
    session_id: String,
    state: Arc<AppState>,
    tuic_session: Option<String>,
) {
    // HTTP/MCP and generic shell spawns already bind the child's inherited
    // TUIC_SESSION before starting this reader. Use that same live identity
    // when the caller has no explicit one, including restored stable identities
    // that differ from the PTY key. Native hook ownership stays fail-closed.
    let tuic_session = tuic_session
        .or_else(|| crate::launch_service::session::live_tuic_session_for_pty(&state, &session_id));
    let silence = Arc::new(Mutex::new(SilenceState::new()));
    let running = Arc::new(AtomicBool::new(true));

    // The map owns this reader's ring through the tombstone lifetime. A late
    // read cannot reinsert it or reach a replacement ring for the same ID.
    let ring = Arc::new(crate::state::PtyRawRing::new(None));
    let ring_ref = Arc::downgrade(&ring);
    state.grid.pty_raw_rings.insert(session_id.clone(), ring);
    let append_raw_ring = move |bytes: &[u8]| {
        if let Some(ring) = ring_ref.upgrade() {
            let mut slot = ring.lock();
            let ring = slot.get_or_insert_with(Default::default);
            ring.extend(bytes);
            if ring.len() > PTY_RAW_RING_CAP {
                let excess = ring.len() - PTY_RAW_RING_CAP;
                ring.drain(..excess);
            }
        }
    };

    state
        .session_maps
        .silence_states
        .insert(session_id.clone(), silence.clone());
    state.session_maps.shell_states.insert(
        session_id.clone(),
        std::sync::atomic::AtomicU8::new(SHELL_NULL),
    );

    spawn_silence_timer(
        silence.clone(),
        running.clone(),
        session_id.clone(),
        state.clone(),
    );

    // Frame ticker: decouples PTY read() from frame serialization.
    // Reader sets dirty flag; ticker serializes+sends on paced or input wakes.
    // Coalesces rapid writes (spinner erase+rewrite) into a single frame.
    let frame_dirty = Arc::new(crate::pty::frame_priority::FrameDirty::new(false));
    state
        .grid
        .frame_dirty
        .insert(session_id.clone(), frame_dirty.clone());
    // Scroll target the ticker consumes, created alongside the dirty flag the
    // same handler sets. It belongs to the session, not to one of its front
    // ends: when the desktop `subscribe_terminal_grid` owned it, a session only
    // a browser had ever rendered had nowhere to record a scroll, and closing
    // the desktop terminal took the entry away from an attached browser.
    state
        .grid
        .pending_scroll
        .insert(session_id.clone(), Arc::new(AtomicI64::new(-1)));
    let input_priority = Arc::new(frame_priority::InputFramePriority::default());
    state
        .grid
        .input_frame_priority
        .insert(session_id.clone(), input_priority.clone());
    let ticker_priority = input_priority.clone();
    let sync_active = Arc::new(AtomicBool::new(false));
    state
        .grid
        .sync_update_active
        .insert(session_id.clone(), sync_active.clone());
    // Shared by the PTY reader (which batches lines) and the frame ticker (which
    // drains a tail the reader cannot: read() blocks, so the last line of a burst
    // would otherwise wait for output that may never come).
    let watcher_batcher = Arc::new(parking_lot::Mutex::new(
        crate::output_watchers::WatcherLineBatcher::new(WATCHER_LINE_WINDOW, WATCHER_BATCH_CAP),
    ));
    let ticker_batcher = watcher_batcher.clone();
    let ticker_running = running.clone();
    let ticker_dirty = frame_dirty.clone();
    let ticker_sync_active = Some(sync_active);
    let ticker_state = state.clone();
    let ticker_sid = session_id.clone();
    let (published, publication) = std::sync::mpsc::channel();
    let ticker = std::thread::spawn(move || {
        // Frame serialize+emit is the Rust side of the echo→render path; keep it
        // in the high QoS band so output stays live under a saturating build.
        raise_thread_for_interactive_io();
        const TICK: std::time::Duration = std::time::Duration::from_millis(16);
        // Safety net: if in_flight stays true for this long (~500 ms),
        // force-reset it so frame delivery resumes. Prevents permanent blank
        // terminal when the frontend fails to ack (crash, corrupt frame, etc.).
        //
        // Hidden desktop subscriptions are excluded before this gate. Only a
        // visible viewport (or a frame already queued before hide) can time out.
        const MAX_IN_FLIGHT_MS: u64 = 500;
        // Send-rate floors live in grid_send_min_interval_ms() (unit-tested).
        // How long after a keystroke the typing-throttle stays armed.
        // The echo exemption in frame_priority expires with the same window.
        const INPUT_THROTTLE_WINDOW_MS: u64 = frame_priority::INPUT_WINDOW_MS;
        const LOAD_SATURATION_RATIO: f64 = 1.0; // 1-min load >= cores
        const LOAD_SAMPLE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
        let mut stuck_since: Option<std::time::Instant> = None;
        let mut dirty_run: u32 = 0;
        let mut last_sent: Option<std::time::Instant> = None;
        let mut last_load_check: Option<std::time::Instant> = None;
        let mut system_saturated = false;
        ticker_priority.bind_ticker();
        ticker_dirty.bind_ticker();
        let mut next_tick = std::time::Instant::now() + TICK;
        let mut priority_retry: Option<std::time::Instant> = None;
        while ticker_running.load(Ordering::Relaxed) {
            // An idle PTY owes nothing: park until the reader, a scroll or a
            // subscribe sets dirty (FrameDirty::store wakes this thread), or the
            // reader exits. Any debt keeps the 16 ms cadence.
            let debt = frame_priority::TickerDebt {
                dirty: ticker_dirty.load(Ordering::Relaxed),
                sync_active: ticker_sync_active
                    .as_ref()
                    .is_some_and(|f| f.load(Ordering::Relaxed)),
                watcher_batch: ticker_batcher.lock().has_pending(),
                terminal_replies: ticker_state
                    .session_maps
                    .terminal_replies
                    .get(&ticker_sid)
                    .is_some_and(|pending| !pending.lock().bytes.is_empty()),
                priority_retry,
            };
            match debt.wake_at(next_tick) {
                Some(wake_at) => std::thread::park_timeout(
                    wake_at.saturating_duration_since(std::time::Instant::now()),
                ),
                None => {
                    if !ticker_running.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::park();
                }
            }
            let now = std::time::Instant::now();
            if !ticker_running.load(Ordering::Relaxed) {
                break;
            }
            let periodic_tick = now >= next_tick;
            priority_retry = None;
            if periodic_tick {
                next_tick = now + TICK;
                // A child can change termios and wait without writing again.
                // Retry before dirty/subscriber guards, including hidden PTYs.
                flush_terminal_replies(&ticker_state, &ticker_sid);
            } else if ticker_priority
                .request(now, last_sent)
                .and_then(|request| request.wake_at())
                .is_none()
            {
                // Spurious/late notifications do not accelerate background output.
                continue;
            }
            // Drain a watcher-line tail the reader left batched. read() blocks, so
            // without this the last line of a burst waits for output that may
            // never arrive and a rare-line watcher matches minutes late. It must
            // run BEFORE the dirty guard below: the tick that clears frame_dirty
            // is usually the one *before* the batching window expires, and every
            // later idle tick would return early and never look at the batch.
            {
                let mut batch = ticker_batcher.lock();
                // Emit under the lock so this tail cannot be interleaved behind a
                // newer batch the reader emits concurrently.
                if let Some(due) = batch.flush_due(std::time::Instant::now()) {
                    emit_watcher_lines(&ticker_state, &ticker_sid, due);
                }
                drop(batch);
            }
            let mut effective_dirty = ticker_dirty.swap(false, Ordering::Relaxed);
            // DEC 2026: the vendored VTE records a 150ms deadline but never fires
            // it, so a synchronized update left open (delayed/lost ESU, or a stream
            // that simply stops mid-update) would buffer forever and wedge the
            // terminal. This is the only wakeup that can end it — no PTY bytes are
            // coming — so it must run BEFORE the non-dirty early return. The
            // atomic hint keeps idle sessions from touching the vt lock at all.
            let mut sync_timeout_flush = false;
            if ticker_sync_active
                .as_ref()
                .is_some_and(|f| f.load(Ordering::Relaxed))
                && let Some(vt) = ticker_state.grid.vt_log_buffers.get(&ticker_sid)
            {
                let mut g = vt.lock();
                if g.flush_sync_timeout_if_needed() {
                    sync_timeout_flush = true;
                    effective_dirty = true;
                }
                // Publish under the vt lock, as the reader does: stored after
                // release, this could overwrite the reader's report of an update
                // it opened in between, and nothing would end that one.
                if let Some(f) = ticker_sync_active.as_ref() {
                    f.store(g.is_sync_update_active(), Ordering::Relaxed);
                }
                drop(g);
                #[cfg(test)]
                if sync_timeout_flush {
                    ordering_seams::reach(ordering_seams::Point::SyncTimeoutFlushed, &ticker_sid);
                }
            }
            if !effective_dirty {
                // Idle tick: leave sustained-animation mode so the next burst
                // (keystroke, fresh output) gets full 60 fps low-latency response.
                dirty_run = 0;
                continue;
            }
            // F28: nobody is looking. Everything below — the vt lock and a full
            // serialize_dirty_rows — would produce bytes that send_grid_frame
            // drops on the floor, which is what a PTY still running behind a
            // closed tab used to pay on every dirty tick.
            //
            // Nothing is lost by skipping. The damage stays on the vt because
            // serialize_dirty_rows is what would have cleared it, and both
            // subscribe paths repaint from scratch anyway: terminal_request_frame
            // forces full damage before serializing, and the WS path
            // (mcp_http/session.rs full_frame_for_single_client) forces it twice
            // and re-arms this ticker.
            //
            // A pending scroll is the one thing that must NOT be skipped with the
            // frame: it is session state, not pixels. `/terminal/scroll-info`,
            // the row reads and the next full frame all answer from the grid's
            // display offset, so a target dropped here would silently disagree
            // with every later read — and an HTTP client that scrolls without
            // holding a grid WebSocket is exactly the browser/PWA case. It costs
            // the vt lock only when a client actually asked for a scroll.
            //
            if !grid_has_subscriber(&ticker_state, &ticker_sid) {
                if let Some(target) = take_pending_scroll(&ticker_state, &ticker_sid)
                    && let Some(vt) = ticker_state.grid.vt_log_buffers.get(&ticker_sid)
                {
                    apply_scroll_target(&mut vt.lock(), target);
                }
                dirty_run = 0;
                continue;
            }
            dirty_run = dirty_run.saturating_add(1);
            // Clone the Arc out so recovery never retains a DashMap shard guard.
            let gate = ticker_state
                .grid
                .gates
                .get(&ticker_sid)
                .filter(|_| {
                    #[cfg(feature = "desktop")]
                    {
                        desktop_grid_visible(&ticker_state, &ticker_sid)
                    }
                    #[cfg(not(feature = "desktop"))]
                    {
                        false
                    }
                })
                .map(|g| Arc::clone(g.value()));
            // The gate belongs to the desktop WebView and to nothing else. It used
            // to stop this tick outright, which is correct only while the desktop
            // is the sole consumer: a browser/PWA client rides a different
            // transport with its own flow control, and a stalled WebView is not
            // its problem. So the stall accounting below still runs — the gate is
            // still what decides whether the desktop CHANNEL gets this frame, in
            // `send_grid_frame` — but it may only stop the tick when there is
            // nobody else to serve.
            let watchers = grid_has_watcher(&ticker_state, &ticker_sid);
            if gate.as_ref().is_some_and(|g| g.is_paused()) {
                stuck_since = None;
                if !watchers {
                    // Keep real damage/debt pending for a late receipt. ACKs
                    // only reopen the gate; they must not manufacture damage.
                    ticker_dirty.store(true, Ordering::Relaxed);
                    if let Some(target) = take_pending_scroll(&ticker_state, &ticker_sid)
                        && let Some(vt) = ticker_state.grid.vt_log_buffers.get(&ticker_sid)
                    {
                        apply_scroll_target(&mut vt.lock(), target);
                    }
                    continue;
                }
            } else if gate.as_ref().is_some_and(|g| !g.is_open()) {
                let now = std::time::Instant::now();
                let since = stuck_since.get_or_insert(now);
                let elapsed = now.duration_since(*since).as_millis() as u64;
                if elapsed > MAX_IN_FLIGHT_MS {
                    if let Some(g) = gate.as_ref() {
                        g.abandon();
                        tracing::warn!(
                            session_id = %ticker_sid,
                            elapsed_ms = elapsed,
                            stuck_count = g.abandoned_count(),
                            watchers,
                            paused = g.is_paused(),
                            "grid frame gate stuck, abandoning the outstanding frame"
                        );
                    }
                    stuck_since = None;
                }
                if !watchers {
                    ticker_dirty.store(true, Ordering::Relaxed);
                    continue;
                }
            } else {
                stuck_since = None;
            }
            // Adaptive frame-rate floor: a TUI that animates continuously (e.g.
            // grok's spinner repaints its whole bordered UI and walks the cursor
            // around every tick) keeps the grid dirty 100% of the time, so the
            // ticker would emit ~50 multi-KB frames/s. The in_flight gate prevents
            // queue overflow but NOT WebView main-thread starvation — it paints
            // flat-out and never yields to input/console, so the UI looks frozen.
            // Once dirtiness is sustained, cap the send rate to ~30 fps to give the
            // JS thread breathing room. Short bursts stay at the full 60 fps tick.
            let now = std::time::Instant::now();
            // Refresh the machine-saturation gate ~once/sec (cheap getloadavg).
            if last_load_check.is_none_or(|t| now.duration_since(t) >= LOAD_SAMPLE_INTERVAL) {
                system_saturated = system_load_per_core() >= LOAD_SATURATION_RATIO;
                last_load_check = Some(now);
            }
            // Typing-under-load throttle: only when saturated AND the user typed
            // recently. now_epoch_ms() is computed only on the saturated path.
            let input_recent = system_saturated && {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                ticker_state
                    .session_maps
                    .last_input_ms
                    .get(&ticker_sid)
                    .map(|ts| {
                        now_ms.saturating_sub(ts.load(Ordering::Relaxed)) < INPUT_THROTTLE_WINDOW_MS
                    })
                    .unwrap_or(false)
            };
            // Output applied after a keystroke (its echo) is exempt from both
            // floors on the periodic tick, so it waits at most one tick even
            // when other output spent the rolling off-tick quota. The floors
            // still pace output read before the key; the ack gate protects
            // the WebView from the extra frames.
            // Pick the send-rate floor: typing-under-load (~20 fps) wins, else the
            // sustained-animation floor (~30 fps), else full 60 fps for short bursts.
            // A sync-timeout flush is a protocol deadline, not animation — the
            // frame-rate floor must not defer it into the next tick.
            let min_interval = if sync_timeout_flush {
                0
            } else {
                grid_send_min_interval_ms(input_recent, dirty_run)
            };
            let floor_pending = min_interval > 0
                && last_sent.is_some_and(|last| {
                    now.duration_since(last).as_millis() < min_interval as u128
                });
            let priority_request = ticker_priority.request(now, last_sent);
            let frame_priority::FrameSend::Send {
                bypass: priority_bypass,
            } = frame_priority::frame_send(
                sync_timeout_flush,
                floor_pending,
                periodic_tick,
                priority_request,
                now,
            )
            else {
                // Retry only a coalescing deadline, never a closed gate. The
                // periodic tick still owns gate/sync maintenance and background frames.
                priority_retry = priority_request.and_then(|request| request.wake_at());
                ticker_dirty.store(true, Ordering::Relaxed);
                continue;
            };
            // The WebView missed frames while its gate was closed and has caught
            // up: those rows went to the WebSocket subscribers and left the shared
            // damage, so a delta now would land on a row map with holes in it.
            // The private repair makes the desktop current for this snapshot.
            // Publish its delta to browser watchers only: offering it to desktop
            // again would close on the repair and recreate the same debt.
            let desktop_owed_full_frame = gate
                .as_ref()
                .is_some_and(|g| g.is_open() && g.take_missed());
            if let Some(vt) = ticker_state.grid.vt_log_buffers.get(&ticker_sid) {
                let mut g = vt.lock();
                if let Some(target) = take_pending_scroll(&ticker_state, &ticker_sid) {
                    apply_scroll_target(&mut g, target);
                }
                let repair = desktop_owed_full_frame.then(|| g.serialize_full_frame());
                let frame = g.serialize_dirty_rows();
                drop(g);
                #[cfg(feature = "desktop")]
                if let Some(repair) = repair {
                    send_desktop_grid_frame(&ticker_state, &ticker_sid, repair);
                }
                #[cfg(not(feature = "desktop"))]
                let _ = repair;
                send_grid_frame_to_consumers(
                    &ticker_state,
                    &ticker_sid,
                    frame,
                    !desktop_owed_full_frame,
                );
                last_sent = Some(now);
                if let Some(request) = priority_request {
                    priority_retry = ticker_priority.sent(request, now, priority_bypass);
                }
            }
        }
        // Final flush after reader exits. Session teardown is the other "no more
        // PTY bytes arrive" case: drain any still-buffered synchronized update
        // BEFORE serializing, or its content is dropped with the session.
        // No watcher-line drain here on purpose: teardown has exactly one owner,
        // the reader's EOF path, which assembles the flush_eof remainder and
        // drains whatever is still batched, in order. A second drain racing from
        // this thread could deliver the older tail after it.
        if let Some(vt) = ticker_state.grid.vt_log_buffers.get(&ticker_sid) {
            let mut g = vt.lock();
            g.force_stop_sync_if_buffered();
            // No later tick can repair missed rows. Make the last frame
            // self-contained, including any damage taken by an ordinary tick.
            if grid_has_subscriber(&ticker_state, &ticker_sid) {
                g.grid_force_full_damage();
            }
            let frame = g.serialize_dirty_rows();
            drop(g);
            #[cfg(feature = "desktop")]
            if desktop_grid_visible(&ticker_state, &ticker_sid) {
                // Queue one last snapshot behind any outstanding IPC frame.
                send_desktop_grid_frame(&ticker_state, &ticker_sid, frame.bytes.clone());
            }
            send_grid_frame_to_consumers(&ticker_state, &ticker_sid, frame, false);
        }
        let _ = published.send(());
        ticker_state.grid.frame_dirty.remove(&ticker_sid);
        ticker_state.grid.sync_update_active.remove(&ticker_sid);
        ticker_state.grid.input_frame_priority.remove(&ticker_sid);
    });

    std::thread::spawn(move || {
        // PTY reader drives byte intake → echo; keep it above default-QoS builds.
        raise_thread_for_interactive_io();
        let sid_for_panic = session_id.clone();
        let state_for_panic = state.clone();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut buf = [0u8; 65536];
            let mut utf8_buf = Utf8ReadBuffer::new();
            let mut esc_buf = EscapeAwareBuffer::new();
            let session_cwd: Option<String> = state
                .session_maps
                .sessions
                .get(&session_id)
                .and_then(|s| s.lock().cwd.clone());
            // Shared with the local API: agent hooks post their frames there
            // instead of the tty (#2749-bee7). Locked per chunk, never across read().
            let processor_cell = HookInbox::register(
                &state,
                &session_id,
                ChunkProcessor::new(session_cwd, tuic_session),
                silence.clone(),
            );
            // Line reassembly for plugin watcher matching. Separate from the VT
            // parser: watchers match the byte stream as it scrolls past, not the
            // screen contents.
            let mut watcher_lines = crate::output_watchers::StreamLines::new();
            let mut activity_pulse = ActivityPulse::new();
            loop {
                while paused.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut processor = processor_cell.lock();
                        // A chunk already being processed before input cannot
                        // consume the new input's wake hint.
                        let input_generation = input_priority.generation();
                        state.metrics.bytes_emitted.fetch_add(n, Ordering::Relaxed);
                        let has_secret_mask = processor.secret_mask.active()
                            || state.secrets.has_pty_secrets(&session_id);
                        // Flight recorder: keep the last PTY_RAW_RING_CAP raw bytes
                        // (pre-transform) so a wild rendering corruption can be
                        // dumped and replayed offline (story 056-7545).
                        if !has_secret_mask {
                            append_raw_ring(&buf[..n]);
                        }
                        let utf8_data = utf8_buf.push(&buf[..n]);
                        let esc_data = esc_buf.push(utf8_data);
                        // Kitty keyboard sequences (CSI > flags u push, CSI < u pop,
                        // CSI = flags ; mode u set, CSI ? u query) stay in the stream:
                        // the VT owns the flag stack, answers the query through
                        // `TermEvent::PtyWrite`, and publishes the active flags in
                        // every frame's `keyboard_flags` for the key encoder.
                        let data = esc_data;

                        if processor.process_chunk(&data, &silence, &session_id, &state) {
                            // The diagnostic ring and watchers must consume the same
                            // sanitized bytes as the terminal and network streams.
                            let safe_data = processor.masked_data.take();
                            let data = safe_data.as_deref().unwrap_or(&data);
                            if has_secret_mask {
                                append_raw_ring(data.as_bytes());
                            }
                            processor.observe_alt_buffer(data);

                            // Plugin OutputWatcher matching. The canvas renders
                            // from grid frames and never read this text; the only
                            // consumer was pluginRegistry, which reassembled lines
                            // in the WebView. It happens here now, on the reader
                            // thread, and only the lines that matter cross the
                            // boundary — throttled but LOSSLESS.
                            //
                            // Losslessness is the point: the original throttle
                            // DROPPED chunks inside its window, which spliced the
                            // tail of one chunk onto the head of a later one and
                            // reported a line that never existed (audit F1).
                            assemble_watcher_lines(
                                &state,
                                &session_id,
                                data,
                                &mut watcher_lines,
                                &watcher_batcher,
                                false,
                            );

                            // "Output happened" for the activity dot and the
                            // last-seen timestamp. Sits here, in the same block the
                            // deleted `pty-output` emit occupied, so it reports on
                            // exactly the chunks that one did — a chunk the
                            // processor swallowed whole was never activity.
                            activity_pulse.pulse(&state, &session_id);
                        }

                        if std::mem::take(&mut processor.queued_idle_flush)
                            && state
                                .pending_injections
                                .get(&session_id)
                                .is_some_and(|queue| !queue.is_empty())
                        {
                            flush_pending_injections(&state, &session_id);
                        }

                        frame_dirty.store(true, Ordering::Relaxed);
                        input_priority.applied(input_generation, std::time::Instant::now());
                    }
                    Err(e) => {
                        tracing::error!(session_id = %session_id, "PTY reader error: {e}");
                        break;
                    }
                }
            }
            if try_shell_transition(&state, &session_id, SHELL_BUSY, SHELL_IDLE, false) {
                emit_shell_state(&state, &session_id, "idle");
                // EOF bypass: should_transition_idle was not called, so force-clear
                // active_sub_tasks to avoid leaving the frontend notification gate
                // in an inconsistent state after process crash/exit.
                let needs_clear = state
                    .session_maps
                    .session_states
                    .get_mut(&session_id)
                    .filter(|e| e.active_sub_tasks > 0)
                    .map(|mut e| {
                        e.active_sub_tasks = 0;
                    })
                    .is_some();
                if needs_clear {
                    emit_active_subtasks(&state, &session_id, 0, "");
                }
            }

            let remaining = flush_eof(
                &mut utf8_buf,
                &mut esc_buf,
                &mut processor_cell.lock(),
                &silence,
                &session_id,
                &state,
            );
            // Stop the ticker only once the EOF remainder is on the grid: its
            // final frame is the last one this session sends.
            running.store(false, Ordering::Relaxed);
            ticker.thread().unpark();
            #[cfg(test)]
            ordering_seams::reach(ordering_seams::Point::ReaderStopped, &session_id);
            // The remainder goes through the assembler, not straight out: it may
            // close a line the last read left partial. Then drain unconditionally
            // — teardown has no later tick to flush the batch.
            assemble_watcher_lines(
                &state,
                &session_id,
                &remaining,
                &mut watcher_lines,
                &watcher_batcher,
                true,
            );
            {
                // Hold the lock across the emit: the ticker may still be running
                // its own flush, and releasing between take and emit would let it
                // deliver an earlier tail after this final batch.
                let mut batch = watcher_batcher.lock();
                if let Some(due) = batch.take() {
                    emit_watcher_lines(&state, &session_id, due);
                }
                drop(batch);
            }

            // Exit releases both subscriptions. Allow one IPC watchdog window
            // for publication, but never join a ticker stuck in a PTY reply write.
            if let Err(error) = publication.recv_timeout(std::time::Duration::from_millis(500)) {
                tracing::warn!(%session_id, %error, "Final grid publication not confirmed before exit");
            }
            crate::session_wake::republish_failed_resume(&state, &session_id);
            state.emit_pty_event(crate::state::AppEvent::PtyExit {
                session_id: session_id.clone(),
            });
            #[cfg(feature = "desktop")]
            if let Some(app) = state.app_handle.read().as_ref() {
                let _ = app.emit(
                    &format!("pty-exit-{session_id}"),
                    serde_json::json!({ "session_id": session_id }),
                );
            }
            tracing::info!(source = "pty", session_id = %session_id, "Session closed: process exited");

            mark_session_exited(&session_id, &state);
        })); // end catch_unwind
        if let Err(panic_info) = result {
            let msg = if let Some(s) = panic_info.downcast_ref::<&str>() {
                s.to_string()
            } else if let Some(s) = panic_info.downcast_ref::<String>() {
                s.clone()
            } else {
                "unknown panic payload".to_string()
            };
            tracing::error!(session_id = %sid_for_panic, "READER THREAD PANICKED: {msg}");
            // The store that ends the frame ticker and the 1 Hz silence timer
            // lives inside the closure above, so a panic skips it: without this
            // the ticker keeps waking ~62 times a second and the tokio timer
            // keeps ticking for the life of the process, and the ticker never
            // reaches the code after its loop that removes this session's
            // grid_frame_dirty / sync_update_active entries.
            running.store(false, Ordering::Relaxed);
            ticker.thread().unpark();
            mark_session_exited(&sid_for_panic, &state_for_panic);
        }
    });
}

/// Consume the coalesced scroll target a client left for this session.
///
/// Both transports write it (`terminal_scroll_to_offset` as a Tauri command and
/// as an HTTP route) without taking the vt lock, and the frame ticker is the only
/// reader — so the swap here is what makes "latest wins" true: whatever arrived
/// since the last tick is applied once, and `-1` means nothing is pending.
/// Nonnegative values are display offsets; <= -2 encodes an all-time row anchor.
fn take_pending_scroll(state: &AppState, session_id: &str) -> Option<i64> {
    let target = state
        .grid
        .pending_scroll
        .get(session_id)?
        .swap(-1, Ordering::Relaxed);
    (target != -1).then_some(target)
}

/// Enqueue an anchored target in the same latest-wins slot as offset requests.
/// -1 is empty, nonnegative values are offsets, <= -2 encode all-time anchors.
/// None follows the tail. Saturation keeps untrusted usize values in range.
pub(crate) fn queue_scroll_anchor(state: &AppState, session_id: &str, anchor: Option<usize>) {
    let target = anchor.map_or(0, |row| -2 - row.min((i64::MAX - 1) as usize) as i64);
    if let Some(pending) = state.grid.pending_scroll.get(session_id) {
        pending.store(target, Ordering::Relaxed);
    }
    if let Some(dirty) = state.grid.frame_dirty.get(session_id) {
        dirty.store(true, Ordering::Relaxed);
    }
}

fn apply_scroll_target(vt: &mut crate::state::VtLogBuffer, target: i64) {
    if target <= -2 {
        vt.grid_scroll_to_anchor(Some((-2 - target) as usize));
    } else {
        vt.grid_scroll_to_offset(target as usize);
    }
}

#[cfg(feature = "desktop")]
fn desktop_grid_visible(state: &AppState, session_id: &str) -> bool {
    state
        .grid
        .channels
        .get(session_id)
        .is_some_and(|ch| ch.visible.load(Ordering::Relaxed))
}

/// Is anyone waiting for this session's grid frames?
///
/// The two consumers `send_grid_frame` knows about: the desktop IPC channel, and
/// the watch that feeds browser/PWA clients. A watch *entry* is not a consumer —
/// the sender outlives its receivers, so the count is what decides.
///
/// Used by the frame ticker to skip the encode entirely rather than serialize a
/// frame `send_grid_frame` would drop. It must stay in step with that function:
/// a consumer this misses is a client that stops repainting.
pub(crate) fn grid_has_subscriber(state: &AppState, session_id: &str) -> bool {
    #[cfg(feature = "desktop")]
    if desktop_grid_visible(state, session_id) {
        return true;
    }
    grid_has_watcher(state, session_id)
}

/// Does this session have a browser/PWA client on the grid WebSocket?
///
/// Narrower than [`grid_has_subscriber`] on purpose: the frame ticker uses this
/// one to decide whether a stalled *desktop* WebView may stop the frames, and a
/// desktop channel is exactly what must not count towards that answer.
fn grid_has_watcher(state: &AppState, session_id: &str) -> bool {
    state
        .grid
        .watch
        .get(session_id)
        .is_some_and(|tx| tx.receiver_count() > 0)
}

/// Repair after a frame lost the ordering race.
///
/// The frame that was dropped carries rows the delivered one does not: the
/// damage behind them was consumed when it was serialized, so nothing will ever
/// send them again. Dropping it silently leaves those rows stale on every client
/// until something else happens to repaint them. Damage the grid again and wake
/// the ticker instead — the next frame is a full one and every transport is
/// whole. Unlike a per-subscriber resync (`serialize_full_frame`), re-damaging is
/// the *right* answer here: the loss is shared, so the repair has to be.
fn repaint_after_reorder(state: &AppState, session_id: &str) {
    tracing::debug!(session_id = %session_id, "grid frame arrived out of order, forcing a full repaint");
    if let Some(vt) = state.grid.vt_log_buffers.get(session_id) {
        vt.lock().grid_force_full_damage();
    }
    if let Some(dirty) = state.grid.frame_dirty.get(session_id) {
        dirty.store(true, Ordering::Relaxed);
    }
}

/// Send a grid frame through the session's channel and close the delivery gate.
/// Also publishes to the watch channel for WebSocket subscribers.
///
/// Frames are serialized under the vt lock and arrive here after it was
/// released, so two producers can reach this point in the opposite order. The
/// `order` the frame carries was stamped inside that critical section and is the
/// only record of which one is newer; a frame that lost the race is dropped here
/// and repaired with a full repaint rather than painted over a newer screen.
pub(crate) fn send_grid_frame(
    state: &AppState,
    session_id: &str,
    frame: crate::grid_gate::GridFrame,
) {
    send_grid_frame_to_consumers(state, session_id, frame, true);
}

/// A private repair already contains this delta's desktop snapshot. Publishing
/// that delta must still advance the browser stream, but cannot create a second
/// desktop delivery or missed-frame debt for content it has just received.
fn send_grid_frame_to_consumers(
    state: &AppState,
    session_id: &str,
    frame: crate::grid_gate::GridFrame,
    send_desktop: bool,
) {
    if frame.is_empty() {
        return;
    }
    let crate::grid_gate::GridFrame { order, bytes } = frame;
    // Give the watch the producer buffer when it has readers. Only dual
    // delivery needs a separate Vec for the desktop's raw IPC response.
    #[cfg(feature = "desktop")]
    let desktop_wants_it = send_desktop && desktop_grid_visible(state, session_id);
    #[cfg(not(feature = "desktop"))]
    let desktop_wants_it = false;

    let frame = match state.grid.watch.get(session_id) {
        Some(watch_tx) => {
            let watched = watch_tx.receiver_count() > 0;
            let (for_watch, for_desktop) = match (watched, desktop_wants_it) {
                (true, true) => {
                    let desktop_bytes = bytes.clone();
                    (Some(bytes), Some(desktop_bytes))
                }
                (true, false) => (Some(bytes), None),
                (false, _) => (None, Some(bytes)),
            };
            // The claim and the publish share one critical section: claiming
            // first and publishing after would let two producers claim in the
            // order they serialized and then publish in the other one.
            if crate::grid_watch::claim_grid_frame(&watch_tx, order, for_watch)
                == crate::grid_gate::FrameOrder::Stale
            {
                repaint_after_reorder(state, session_id);
                return;
            }
            match for_desktop {
                Some(bytes) => bytes,
                None => return,
            }
        }
        None => bytes,
    };

    #[cfg(feature = "desktop")]
    {
        if !send_desktop {
            return;
        }

        // A closed gate means the WebView has not painted the frame before this
        // one. The ticker used to stop entirely here, which held the damage on
        // the vt but starved every browser subscriber; they keep receiving now,
        // so the rows in this frame have already left the shared damage without
        // reaching this channel. Record the debt and let the ticker pay it with a
        // full frame once the gate reopens — sending the delta now would only
        // deepen the backlog this gate exists to drain.
        let stalled = desktop_wants_it && {
            let gate = state.grid.gates.get(session_id);
            match gate.as_deref() {
                Some(gate) if !gate.is_open() => {
                    gate.note_missed();
                    true
                }
                _ => false,
            }
        };
        if stalled {
            // Arm the ticker so the debt is paid even if the session falls silent
            // the instant the WebView recovers: the repair rides a tick, and an
            // undirty session never takes one.
            if let Some(dirty) = state.grid.frame_dirty.get(session_id) {
                dirty.store(true, Ordering::Relaxed);
            }
            return;
        }
        send_desktop_grid_frame(state, session_id, frame);
    }
}

/// Hand `bytes` to the desktop IPC channel and count the frame against the
/// delivery gate. No-op when the session has no desktop channel.
///
/// The broadcast path publishes to browser watchers before handing the desktop
/// copy here. A private recovery frame uses this channel without the browser
/// stream; its matching delta is then published only to browser watchers.
#[cfg(feature = "desktop")]
fn send_desktop_grid_frame(state: &AppState, session_id: &str, bytes: Vec<u8>) {
    let Some(ch) = state.grid.channels.get(session_id) else {
        return;
    };
    if !ch.visible.load(Ordering::Relaxed) {
        return;
    }
    let gate = state.grid.gates.get(session_id);
    if let Some(gate) = gate.as_deref() {
        if gate.is_paused() {
            gate.note_missed();
            return;
        }
        gate.mark_sent();
    }
    // `tauri::ipc::Response` is what keeps this binary. A `Vec<u8>` matches
    // only the blanket `IpcResponse` impl, i.e. `serde_json::to_string`, so a
    // 110 KB frame left Rust as a ~280 KB string of decimal numbers, took the
    // over-threshold path (one extra IPC round trip per frame) and arrived in
    // JS as a `number[]` to be walked back into bytes. `Response` carries the
    // bytes as `Raw` and the frontend already accepts an ArrayBuffer.
    if let Err(error) = ch.channel.send(tauri::ipc::Response::new(bytes)) {
        // A frame that never reached the webview will never be acked, and the
        // counters are absolute: leaving this one counted would put the gate one
        // frame behind for the rest of the session, i.e. every later frame would
        // travel at the ticker's 500 ms give-up rate. Give up on it now instead.
        tracing::debug!(session_id = %session_id, %error, "grid frame send failed");
        if let Some(gate) = gate.as_deref() {
            gate.abandon();
        }
    }
}

// --- Scroll commands ---

// DEFERRED (2026-08-18) — `set_ansi_colors` (above) is the fifth: it locks EVERY
// vt buffer in a loop on the IPC thread, so its stall grows with session count.
// Same reordering objection as below — two concurrent calls could leave some
// buffers on the old palette — and it fires once, when the user picks a theme.

// `terminal_request_frame`, `terminal_scroll` and `terminal_exit_alt_screen`
// mutate on the blocking pool (`grid_full_frame`, `grid_scroll`). A live sample
// caught `terminal_request_frame` serializing on the macOS main thread while
// the reader held the lock. Two hops for one session can run in either order:
// a full frame and the alt-screen exit are idempotent, and two relative scrolls
// in the same direction commute.
//
// DEFERRED (2026-11-24) — `terminal_scroll_to(line)` still takes the vt lock
// inline on the IPC thread. It is absolute, so two reordered hops land the
// viewport on the wrong line; it needs the coalescing
// `terminal_scroll_to_offset` already has. It is the low-frequency path: the
// wheel and the scrollbar drag go through the offset command.

/// Run a read against a session's VT buffer on the blocking pool.
///
/// Every grid read takes the VT mutex, and the PTY reader holds that same mutex
/// through a full `serialize_dirty_rows`. A command that waits for it inline in
/// the IPC handler — on macOS, the main thread — freezes the WebView for the
/// length of someone else's serialize.
///
/// All of them go through here, including the ones that only read a single row.
/// The cost that matters is not the work the closure does, it is the wait for
/// the lock, and a one-cell read waits exactly as long as a whole-scrollback
/// search. A line drawn between "cheap" and "expensive" reads would only rot.
///
/// The lock is taken *inside* the closure, on the pool thread. Taking it before
/// the hop would put the wait straight back on the thread this exists to keep
/// free, which is the whole bug.
///
/// This is the shared unit between the two transports rather than the command:
/// the grid commands are `#[cfg(feature = "desktop")]`, so the HTTP routes —
/// which also compile into the headless `tuic-remote` binary — cannot call them.
/// Both call this instead, so neither transport can quietly go back to blocking.
///
/// `None` means the session is gone, which the desktop commands read as a
/// default and the HTTP routes as a 404.
pub(crate) async fn vt_try_read<T, F>(
    state: &Arc<AppState>,
    session_id: String,
    f: F,
) -> Result<Option<T>, String>
where
    F: FnOnce(&mut crate::state::VtLogBuffer) -> T + Send + 'static,
    T: Send + 'static,
{
    let state = Arc::clone(state);
    tokio::task::spawn_blocking(move || {
        state
            .grid
            .vt_log_buffers
            .get(&session_id)
            .map(|vt| f(&mut vt.lock()))
    })
    .await
    .map_err(|e| format!("terminal read failed: {e}"))
}

/// [`vt_try_read`] for the callers that answer a closed session with a default.
///
/// A tab can be closed while a hover, a selection or a row-cache fill is still
/// in flight; that is a race the frontend already tolerates, not an error worth
/// surfacing.
pub(crate) async fn vt_read<T, F>(
    state: &Arc<AppState>,
    session_id: String,
    f: F,
) -> Result<T, String>
where
    F: FnOnce(&mut crate::state::VtLogBuffer) -> T + Send + 'static,
    T: Default + Send + 'static,
{
    vt_try_read(state, session_id, f)
        .await
        .map(Option::unwrap_or_default)
}

/// Mutate a session's grid on the blocking pool, cut the frame that change
/// produced and publish it. `false` when the session has no grid.
///
/// The frame is sent after the lock is released, like every other producer;
/// `send_grid_frame` repairs a frame that loses that ordering race.
async fn vt_mutate_and_send<F>(
    state: &Arc<AppState>,
    session_id: String,
    f: F,
) -> Result<bool, String>
where
    F: FnOnce(&mut crate::state::VtLogBuffer) -> crate::grid_gate::GridFrame + Send + 'static,
{
    let frame = vt_try_read(state, session_id.clone(), f).await?;
    Ok(frame
        .map(|frame| send_grid_frame(state, &session_id, frame))
        .is_some())
}

/// Repaint every row of a session's grid as one full frame. Shared by the
/// desktop command and the HTTP route.
pub(crate) async fn grid_full_frame(
    state: &Arc<AppState>,
    session_id: String,
) -> Result<bool, String> {
    vt_mutate_and_send(state, session_id, |vt| {
        vt.grid_force_full_damage();
        vt.serialize_dirty_rows()
    })
    .await
}

/// Scroll a session's viewport by `delta` lines. Shared by both transports.
pub(crate) async fn grid_scroll(
    state: &Arc<AppState>,
    session_id: String,
    delta: i32,
) -> Result<bool, String> {
    vt_mutate_and_send(state, session_id, move |vt| {
        vt.grid_scroll(delta);
        vt.serialize_dirty_rows()
    })
    .await
}

// --- Search command ---

// --- Row text command ---

#[cfg(test)]
mod tests;

/// Read-only launch receipt evidence. Silence/output movement alone cannot prove
/// a new agent has reached its native composer.
pub(crate) fn managed_launch_screen_ready(state: &AppState, session_id: &str) -> bool {
    state
        .session_maps
        .silence_states
        .get(session_id)
        .is_some_and(|silence| silence.lock().cached_screen_activity == AgentScreenActivity::Ready)
}

/// A resumed session reached its composer or prompt. Silence alone is not enough
/// for an agent with a screen adapter: a slow start is silent too.
pub(crate) fn resumed_session_ready(state: &AppState, session_id: &str) -> bool {
    let agent_type = state
        .session_maps
        .session_states
        .get(session_id)
        .and_then(|session| session.agent_type.clone());
    if has_ready_screen_adapter(agent_type.as_deref()) {
        return managed_launch_screen_ready(state, session_id)
            || state
                .session_maps
                .silence_states
                .get(session_id)
                .is_some_and(|silence| silence.lock().native_state.activity().is_some());
    }
    state
        .session_maps
        .shell_states
        .get(session_id)
        .is_some_and(|shell| shell.load(Ordering::Acquire) == SHELL_IDLE)
}
