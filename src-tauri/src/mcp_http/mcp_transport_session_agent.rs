use crate::launch_service::description::PtyDescriptionUpdate;
use crate::launch_service::spawn::spawn_with_identity;
use crate::pty::resolve_shell;
use crate::{AppState, MAX_CONCURRENT_SESSIONS};
#[cfg(test)]
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use uuid::Uuid;

use super::mcp_agent_action::AgentAction;
use super::mcp_session_action::SessionAction;
use super::mcp_transport::insert_optional_value;
use super::mcp_transport::to_json_or_error;
use super::mcp_transport_ancillary::resolve_mcp_origin_pty;
use super::mcp_transport_ancillary::resolve_mcp_origin_session;
use super::mcp_transport_peer::handle_typed_messaging;
use crate::launch_service::identity::TASK_POLL_INTERVAL_MS;
use crate::launch_service::identity::caller_task_identities;
use serde::Deserialize;

/// Translate special key names to terminal escape sequences
pub(super) fn translate_special_key(key: &str) -> Option<&'static str> {
    match key {
        "enter" | "return" => Some("\r"),
        "tab" => Some("\t"),
        "escape" | "esc" => Some("\x1b"),
        "backspace" => Some("\x7f"),
        "delete" => Some("\x1b[3~"),
        "up" => Some("\x1b[A"),
        "down" => Some("\x1b[B"),
        "right" => Some("\x1b[C"),
        "left" => Some("\x1b[D"),
        "home" => Some("\x1b[H"),
        "end" => Some("\x1b[F"),
        "ctrl+c" => Some("\x03"),
        "ctrl+d" => Some("\x04"),
        "ctrl+z" => Some("\x1a"),
        "ctrl+l" => Some("\x0c"),
        "ctrl+a" => Some("\x01"),
        "ctrl+e" => Some("\x05"),
        "ctrl+k" => Some("\x0b"),
        "ctrl+u" => Some("\x15"),
        "ctrl+w" => Some("\x17"),
        "ctrl+r" => Some("\x12"),
        "ctrl+p" => Some("\x10"),
        "ctrl+n" => Some("\x0e"),
        _ => None,
    }
}

pub(super) fn uses_agent_command_injection(
    agent_type: Option<&str>,
    key_seq: Option<&str>,
) -> bool {
    agent_type.is_some_and(crate::agent::prompt_prefill_only) && key_seq == Some("\r")
}

/// Extract action from args, returning a guidance error if missing
pub(crate) fn require_action<'a>(
    args: &'a serde_json::Value,
    tool: &str,
    available: &str,
) -> Result<&'a str, serde_json::Value> {
    args["action"]
        .as_str()
        .ok_or_else(|| serde_json::json!({"error": format!("Missing 'action'. Available actions for '{}': {}", tool, available)}))
}

/// Extract the session reference from args and resolve it to the live PTY key.
///
/// Callers hold whichever name they were given: the PTY key, the `$TUIC_SESSION`
/// a desktop tab persists, or the short repo alias the tab menu shows. All three
/// address one terminal — see [`AppState::resolve_session_ref`].
///
/// A reference that resolves to nothing is handed back unchanged rather than
/// rejected here. An exited session keeps its output buffers as a tombstone while
/// its `sessions` entry is gone, so `action=output` on a dead child must still
/// reach the handler that can answer it — and that handler owns the
/// "Session not found" wording.
fn resolve_session_id(state: &AppState, reference: &str) -> Result<String, serde_json::Value> {
    state
        .resolve_session_ref_checked(reference)
        .map_err(|error| serde_json::json!({"error": error}))
        .map(|resolved| resolved.unwrap_or_else(|| reference.to_string()))
}

fn session_address_required(action: &str) -> serde_json::Value {
    serde_json::json!({"error": format!(
        "Action '{action}' requires 'session_id' — a PTY id, a tuic_session, or an alias such as 'tu-1'. Get valid values with session action='list'"
    )})
}

/// Parse the optional PTY description field. Omitted means unchanged; null or
/// an empty/whitespace-only string clears the current description.
pub(super) fn description_update(text: Option<&str>, provided: bool) -> PtyDescriptionUpdate {
    match text.map(str::trim) {
        Some(text) => PtyDescriptionUpdate::Set((!text.is_empty()).then(|| text.to_owned())),
        None if provided => PtyDescriptionUpdate::Set(None),
        None => PtyDescriptionUpdate::Unchanged,
    }
}

fn apply_pty_description(state: &AppState, session_id: &str, description: PtyDescriptionUpdate) {
    if let PtyDescriptionUpdate::Set(description) = description {
        state.set_pty_description(session_id, description);
    }
}

/// Default `wait` timeout when the caller omits `timeout_ms`.
pub(super) const WAIT_DEFAULT_MS: u64 = 60_000;
/// Advertised cap on a single server-side wait — the number in the tool schema.
pub(super) const WAIT_MAX_MS: u64 = 300_000;
/// Headroom between the advertised cap and the wait we actually run.
///
/// A client aborts its own `tools/call` on a deadline of its own, and at least
/// one shipping client (Codex) uses exactly 300s — the same round number as our
/// cap. A wait that runs the full `WAIT_MAX_MS` therefore answers right on that
/// deadline and loses the race every time, turning the advertised maximum into a
/// guaranteed error instead of `{timed_out:true}`. The bridge already reserves
/// the same margin on its own response deadline. Kept client-agnostic on
/// purpose: a per-client table would have to be maintained against every client
/// release, and a wait that ends 5s early is indistinguishable to the caller.
const WAIT_CLIENT_DEADLINE_MARGIN_MS: u64 = 5_000;
/// The wait actually run for a caller asking for the cap or more.
pub(super) const WAIT_EFFECTIVE_MAX_MS: u64 = WAIT_MAX_MS - WAIT_CLIENT_DEADLINE_MARGIN_MS;

/// Resolve the effective wait timeout: default when absent/zero, capped so the
/// reply beats the caller's own tool-call deadline.
pub(super) fn clamp_wait_timeout(requested: Option<u64>) -> u64 {
    match requested {
        Some(ms) if ms > 0 => ms.min(WAIT_EFFECTIVE_MAX_MS),
        _ => WAIT_DEFAULT_MS,
    }
}

/// Whether a session's blocking-wait condition is currently satisfied.
/// `until` is "idle" (shell idle) or "exited" (process gone / exit code recorded).
pub(super) fn session_wait_met(state: &AppState, session_id: &str, until: &str) -> bool {
    match until {
        // `exit_codes` is recorded by `mark_session_exited` and kept for the
        // tombstone TTL. Using only this signal avoids a false "exited" for a
        // never-created (typo'd) session id, which would otherwise return met
        // immediately because it isn't in `sessions`.
        "exited" => {
            state.session_maps.exit_codes.contains_key(session_id)
                && !crate::pty::ended_by_suspend(state, session_id)
        }
        // Default and "idle": shell state reached IDLE.
        _ => state
            .session_maps
            .shell_states
            .get(session_id)
            .map(|a| a.load(std::sync::atomic::Ordering::Relaxed) == crate::pty::SHELL_IDLE)
            .unwrap_or(false),
    }
}

fn session_wait_response(
    state: &AppState,
    session_id: &str,
    until: &str,
    met: bool,
) -> serde_json::Value {
    if !met {
        return serde_json::json!({
            "met": false,
            "timed_out": true,
            "until": until,
        });
    }
    let shell_state = state
        .session_maps
        .shell_states
        .get(session_id)
        .and_then(|value| {
            crate::pty::shell_state_wire(value.load(std::sync::atomic::Ordering::Relaxed))
        });
    let mut response = serde_json::json!({
        "met": true,
        "timed_out": false,
        "until": until,
    });
    let object = response
        .as_object_mut()
        .expect("session wait response is an object");
    insert_optional_value(
        object,
        "shell_state",
        shell_state.map(|value| serde_json::Value::String(value.to_string())),
    );
    insert_optional_value(
        object,
        "exit_code",
        state
            .session_maps
            .exit_codes
            .get(session_id)
            .map(|entry| serde_json::Value::from(*entry.value())),
    );
    insert_optional_value(
        object,
        "exit_reason",
        state
            .session_maps
            .exit_reasons
            .get(session_id)
            .map(|entry| serde_json::Value::from(entry.value().clone())),
    );
    response
}

/// Suspend through the durable Rust owner, including when no UI is attached.
pub(super) async fn handle_session_suspend(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let reference = match parse_session_action(args) {
        Ok(SessionAction::Suspend { session_id }) => session_id,
        Ok(_) => return serde_json::json!({"error":"Expected session action 'suspend'"}),
        Err(error) => return error,
    };
    let resolved = match resolve_session_id(state, &reference) {
        Ok(id) => id,
        Err(e) => return e,
    };
    let session_id = resolved.as_str();
    // Self-suspend guard: mirror close — an agent must not end its own session.
    if let Some(sid) = mcp_session_id
        && let Some(own_pty) = state.mcp.to_session.get(sid)
        && own_pty.value() == session_id
    {
        return serde_json::json!({"error": "Cannot suspend own session."});
    }
    // An exited session keeps its `session_states` entry (and the agent state it died in)
    // until SessionClosed, so that entry alone would let the busy rule pass for a dead PTY.
    if state.session_maps.exit_codes.contains_key(session_id) {
        return serde_json::json!({"error": "Cannot suspend: session has exited"});
    }
    let Some(ss) = state.session_state_with_shell(session_id) else {
        return serde_json::json!({"error": "Session not found"});
    };
    if let Some(reason) = suspend_refusal(&ss) {
        return serde_json::json!({"error": format!("Cannot suspend: {reason}")});
    }
    let state = state.clone();
    let session_id = session_id.to_owned();
    match tokio::task::spawn_blocking(move || {
        crate::suspended_sessions::suspend_with_reason(
            &state,
            &session_id,
            &serde_json::Value::Null,
            "user",
            true,
        )
    })
    .await
    {
        Ok(Ok(_)) => serde_json::json!({"ok": true}),
        Ok(Err(reason)) => serde_json::json!({"error": format!("Cannot suspend: {reason}")}),
        Err(error) => serde_json::json!({"error": format!("Cannot suspend: {error}")}),
    }
}

/// `session action=wait` — block (server-side) until the session is idle or has
/// exited, or the timeout elapses. Replaces an LLM polling loop (each poll is a
/// full model turn) with one cheap blocking call.
pub(super) async fn handle_session_wait(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> serde_json::Value {
    let (reference, until, timeout_ms) = match parse_session_action(args) {
        Ok(SessionAction::Wait {
            session_id,
            until,
            timeout_ms,
        }) => (session_id, until, timeout_ms),
        Ok(_) => return serde_json::json!({"error":"Expected session action 'wait'"}),
        Err(error) => return error,
    };
    let session_id = match resolve_session_id(state, &reference) {
        Ok(id) => id,
        Err(e) => return e,
    };
    let until = until.as_deref().unwrap_or("idle");
    if !matches!(until, "idle" | "exited") {
        return serde_json::json!({"error": "wait 'until' must be 'idle' or 'exited'"});
    }
    let timeout_ms = clamp_wait_timeout(timeout_ms);
    // Answer an already-satisfied wait first, before the liveness guard below.
    // `mark_session_exited` records the exit code and THEN drops the `sessions`
    // entry, so a just-reaped child satisfies `until=exited` from its tombstone
    // while failing that guard — checking liveness first turned the one outcome
    // `until=exited` exists to report into `Unknown session`. This path
    // subscribes to nothing, so it cannot leak a channel either.
    if session_wait_met(state, &session_id, until) {
        return session_wait_response(state, &session_id, until, true);
    }
    // Reject an unknown session BEFORE subscribing. `subscribe_pty_events` uses
    // the DashMap entry API, so it CREATES a 256-slot broadcast channel for
    // whatever id it is handed. Session teardown reaps that entry — but only for
    // ids that were ever real sessions, so a caller passing made-up ids grew
    // `pty_event_channels` with entries nothing will ever remove. It also spared
    // the caller a pointless full-timeout block on a session that cannot exist.
    if !state.session_maps.sessions.contains_key(&session_id) {
        return serde_json::json!({
            "error": format!("Unknown session \"{session_id}\"")
        });
    }
    // Subscribe, then re-read state. This closes the lost-wake window without
    // polling: a transition landing between the fast path above and this
    // subscription is still visible in state, while any later one is retained by
    // the per-session event receiver.
    let mut events = state.subscribe_pty_events(&session_id);
    if session_wait_met(state, &session_id, until) {
        return session_wait_response(state, &session_id, until, true);
    }
    let woke = tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), async {
        loop {
            match events.recv().await {
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    if session_wait_met(state, &session_id, until) {
                        return true;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return false,
            }
        }
    })
    .await
    .unwrap_or(false);
    // Re-check at the timeout boundary so a simultaneous transition wins over
    // a spurious timed_out response.
    let met = woke || session_wait_met(state, &session_id, until);
    session_wait_response(state, &session_id, until, met)
}

/// Upper bound of `input` with `wait_ms`.
pub(super) const INPUT_READ_MAX_MS: u64 = 30_000;
/// Output silence that counts as "the command finished printing".
const INPUT_READ_QUIET_MS: u64 = 400;
const INPUT_READ_CHECK_MS: u64 = 50;
/// Bytes of new output `input` with `wait_ms` returns at most.
const INPUT_READ_MAX_BYTES: u64 = 64 * 1024;
const INPUT_READ_ROWS: u16 = 50;
const INPUT_READ_COLS: u16 = 200;

/// `input` with `wait_ms`: type into a shell, wait until it stops printing, and
/// return what it printed. Fuses the observed `input` → `wait` → `output` loop.
/// Quiet output, not shell state, decides: right after the write the shell still
/// reads idle, and a shell without integration never reports busy at all.
pub(super) async fn handle_session_input_and_read(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let action = match parse_session_action(args) {
        Ok(action @ SessionAction::Input { .. }) => action,
        Ok(_) => return serde_json::json!({"error":"Expected session action 'input'"}),
        Err(error) => return error,
    };
    let SessionAction::Input {
        session_id: reference,
        wait_ms,
        ..
    } = &action
    else {
        unreachable!()
    };
    let session_id = match resolve_session_id(state, reference) {
        Ok(id) => id,
        Err(error) => return error,
    };
    let is_agent = state
        .session_maps
        .session_states
        .get(&session_id)
        .is_some_and(|session| session.agent_type.is_some());
    if is_agent {
        return serde_json::json!({
            "error": "wait_ms reads a shell's output; an agent composer takes action=submit",
            "code": "invalid_arguments", "effect": "not_started", "retryable": false
        });
    }
    let wait_ms = wait_ms
        .unwrap_or(INPUT_READ_MAX_MS)
        .clamp(1, INPUT_READ_MAX_MS);
    // Everything the terminal prints after this offset answers the command.
    let start = submission_output_offset(state, &session_id).unwrap_or(0);
    let wire = args.clone();
    let written = {
        let state = state.clone();
        let sid = mcp_session_id.map(str::to_owned);
        crate::pty::run_bounded_pty_input(move || {
            Ok(handle_session_unpaged(
                &state,
                &action,
                &wire,
                sid.as_deref(),
            ))
        })
        .await
        .unwrap_or_else(|error| serde_json::json!({"error": error}))
    };
    if written.get("error").is_some() {
        return written;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
    let quiet = std::time::Duration::from_millis(INPUT_READ_QUIET_MS);
    let mut last = submission_output_offset(state, &session_id);
    let mut last_change = std::time::Instant::now();
    let mut settled = false;
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(INPUT_READ_CHECK_MS)).await;
        let now = submission_output_offset(state, &session_id);
        if now != last {
            last = now;
            last_change = std::time::Instant::now();
        } else if last_change.elapsed() >= quiet {
            settled = true;
            break;
        }
    }
    // A short command's output stays on screen and never reaches the scrollback a
    // cursor delta reads, so render the new bytes (secret masking included) in a
    // scratch terminal and return its text.
    let raw = session_output(
        state,
        &serde_json::json!({"action": "output", "session_id": session_id, "format": "raw",
            "from_byte": start, "limit": INPUT_READ_MAX_BYTES}),
    );
    let mut scratch = crate::state::VtLogBuffer::new(INPUT_READ_ROWS, INPUT_READ_COLS, 10_000);
    scratch.process(raw["data"].as_str().unwrap_or_default().as_bytes());
    let mut lines: Vec<String> = scratch.lines().iter().map(|line| line.text()).collect();
    lines.extend(scratch.screen_rows());
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    let output = lines
        .iter()
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::json!({
        "ok": true, "settled": settled, "output": output,
        "truncated": raw["has_more"].as_bool().unwrap_or(false),
    })
}

const SUBMIT_ACK_DEFAULT_MS: u64 = 3_000;
pub(super) const SUBMIT_ACK_MIN_MS: u64 = 250;
const SUBMIT_ACK_MAX_MS: u64 = 10_000;
const SUBMIT_ACK_CHECK_MS: u64 = 10;

struct StartedSubmission {
    pub(super) submission_id: String,
    pub(super) session_id: String,
    pub(super) turn_epoch: u64,
    acknowledgement_offset: u64,
    pub(super) timeout_ms: u64,
    pub(super) text: String,
}

enum BeginSubmission {
    Response(serde_json::Value),
    Started(StartedSubmission),
}

fn submission_turn_epoch(state: &AppState, session_id: &str) -> u64 {
    state
        .session_maps
        .session_states
        .get(session_id)
        .map(|session| session.turn_epoch)
        .unwrap_or(0)
}

fn submission_output_offset(state: &AppState, session_id: &str) -> Option<u64> {
    state
        .session_maps
        .output_buffers
        .get(session_id)
        .map(|buffer| buffer.lock().total_written)
}

fn begin_session_submit(
    state: &Arc<AppState>,
    reference: &str,
    text: &str,
    timeout_ms: Option<u64>,
    human_reply: bool,
) -> BeginSubmission {
    let session_id = match resolve_session_id(state, reference) {
        Ok(id) => id,
        Err(error) => return BeginSubmission::Response(error),
    };
    if text.is_empty() {
        return BeginSubmission::Response(
            serde_json::json!({"error":"Action 'submit' requires non-empty 'input'"}),
        );
    }
    let transaction = state.input_transaction(&session_id);
    let _input = transaction.lock();
    let retained = match crate::session_wake::retained(&session_id) {
        Ok(record) => record,
        Err(error) => return BeginSubmission::Response(serde_json::json!({"error": error})),
    };
    if retained.is_some() {
        return BeginSubmission::Response(
            match crate::session_wake::ensure_live(state, &session_id).and_then(|live| {
                crate::pty::enqueue_user_command(state, &live, text, None)
                    .map(|queued| (live, queued))
            }) {
                Ok((live, queued)) => {
                    let peer =
                        crate::launch_service::session::live_tuic_session_for_pty(state, &live)
                            .unwrap_or_else(|| live.clone());
                    state.open_child_obligation(&peer, &Uuid::new_v4().to_string());
                    serde_json::json!({"status": "resuming", "session_id": live, "accepted": queued.accepted})
                }
                Err(error) => serde_json::json!({"status": "resume_failed", "error": error}),
            },
        );
    }
    if state.session_maps.sessions.contains_key(&session_id)
        && let Err(error) = crate::session_wake::ensure_live(state, &session_id)
    {
        return BeginSubmission::Response(serde_json::json!({"error": error}));
    }
    let submission_id = Uuid::new_v4().to_string();
    let turn_epoch = submission_turn_epoch(state, &session_id);
    if !state.session_maps.sessions.contains_key(&session_id) {
        return BeginSubmission::Response(serde_json::json!({
            "status": "rejected",
            "submission_id": submission_id,
            "submitted": false,
            "write_state": "not_started",
            "acknowledged": false,
            "retry_safe": true,
            "reason": "session_not_found",
            "detail": crate::pty::agent_submission_rejection_detail(state, &session_id, "session_not_found"),
            "turn_epoch": turn_epoch,
            "composer_state": "unknown",
        }));
    }
    if submission_output_offset(state, &session_id).is_none() {
        return BeginSubmission::Response(serde_json::json!({
            "status": "rejected",
            "submission_id": submission_id,
            "submitted": false,
            "write_state": "not_started",
            "acknowledged": false,
            "retry_safe": true,
            "reason": "observation_unavailable",
            "detail": crate::pty::agent_submission_rejection_detail(state, &session_id, "observation_unavailable"),
            "turn_epoch": turn_epoch,
            "composer_state": "unknown",
        }));
    }

    let write = if human_reply {
        crate::pty::write_human_reply_to_pty(state, &session_id, text)
    } else {
        crate::pty::write_agent_submission_to_pty(state, &session_id, text)
    };
    match write {
        crate::pty::AgentSubmissionWrite::Rejected {
            reason,
            composer_state,
            pending,
        } => {
            let mut response = serde_json::json!({
            "status": "rejected",
            "submission_id": submission_id,
            "submitted": false,
            "write_state": "not_started",
            "acknowledged": false,
            "retry_safe": true,
            "reason": reason,
            "detail": crate::pty::agent_submission_rejection_detail(state, &session_id, reason),
            "turn_epoch": submission_turn_epoch(state, &session_id),
            "composer_state": composer_state,
            // What is actually parked ahead of this submission, by id and kind.
            // Delete an entry with the queued-commands endpoint to unblock the
            // composer; a bare `queued_commands_pending` against an empty
            // Compose list left a caller retrying with nothing to act on.
            "pending": pending,
            });
            if matches!(reason, "awaiting_input" | "selection_required")
                && let Some(kind) = crate::pty::agent_submission_prompt_kind(state, &session_id)
            {
                response["prompt_kind"] = serde_json::json!(kind);
            }
            if human_reply
                && reason == "selection_required"
                && let Some(option) =
                    crate::pty::dialog_answer::named_option(state, &session_id, text)
            {
                response["option"] = serde_json::json!(option);
            }
            BeginSubmission::Response(response)
        }
        crate::pty::AgentSubmissionWrite::Failed(detail) => {
            state.agent_reports.input_failed(state, &session_id);
            BeginSubmission::Response(serde_json::json!({
                "status": "write_failed",
                "submission_id": submission_id,
                "submitted": false,
                "write_state": "not_started",
                "acknowledged": false,
                "retry_safe": true,
                "reason": "pty_write_failed",
                "detail": detail,
                "turn_epoch": submission_turn_epoch(state, &session_id),
                "composer_state": "empty",
            }))
        }
        crate::pty::AgentSubmissionWrite::Uncertain(detail) => {
            state.agent_reports.input_failed(state, &session_id);
            BeginSubmission::Response(serde_json::json!({
                "status": "write_uncertain",
                "submission_id": submission_id,
                "submitted": false,
                "write_state": "uncertain",
                "acknowledged": false,
                "retry_safe": false,
                "reason": "pty_write_uncertain",
                "detail": detail,
                "turn_epoch": submission_turn_epoch(state, &session_id),
                "composer_state": "unknown",
            }))
        }
        crate::pty::AgentSubmissionWrite::Complete {
            acknowledgement_offset,
        } => {
            // Reuse the same FSM path as raw MCP/HTTP input. The text and CR are
            // bookkeeping boundaries only; the framed PTY bytes were written once
            // above. This advances the authoritative turn epoch exactly once.
            crate::pty_capture::record_input(&session_id, text.as_bytes());
            crate::pty_capture::record_input(&session_id, b"\r");
            super::session::apply_input_bookkeeping(state, &session_id, text);
            super::session::apply_input_bookkeeping(state, &session_id, "\r");
            let timeout_ms = timeout_ms
                .unwrap_or(SUBMIT_ACK_DEFAULT_MS)
                .clamp(SUBMIT_ACK_MIN_MS, SUBMIT_ACK_MAX_MS);
            BeginSubmission::Started(StartedSubmission {
                submission_id,
                session_id: session_id.clone(),
                turn_epoch: submission_turn_epoch(state, &session_id),
                acknowledgement_offset,
                timeout_ms,
                text: text.to_string(),
            })
        }
    }
}

pub(super) async fn handle_session_submit(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    human_reply: bool,
) -> serde_json::Value {
    let (reference, input, timeout_ms, description) = match parse_session_action(args) {
        Ok(SessionAction::Submit {
            session_id,
            input,
            timeout_ms,
            pty_description,
        }) => (
            session_id,
            input,
            timeout_ms,
            description_update(
                pty_description.as_deref(),
                args.get("pty_description").is_some(),
            ),
        ),
        Ok(_) => return serde_json::json!({"error":"Expected session action 'submit'"}),
        Err(error) => return error,
    };
    submit_session(
        state,
        reference,
        input,
        timeout_ms,
        description,
        human_reply,
    )
    .await
}

pub(super) async fn submit_session(
    state: &Arc<AppState>,
    reference: String,
    input: String,
    timeout_ms: Option<u64>,
    pty_description: PtyDescriptionUpdate,
    human_reply: bool,
) -> serde_json::Value {
    let blocking_state = Arc::clone(state);
    let begin = match tokio::task::spawn_blocking(move || {
        begin_session_submit(&blocking_state, &reference, &input, timeout_ms, human_reply)
    })
    .await
    {
        Ok(begin) => begin,
        Err(error) => {
            return serde_json::json!({
                "error": format!("tool handler failed to complete: {error}")
            });
        }
    };
    finish_session_submit(state, begin, pty_description).await
}

async fn finish_session_submit(
    state: &Arc<AppState>,
    begin: BeginSubmission,
    pty_description: PtyDescriptionUpdate,
) -> serde_json::Value {
    let started = match begin {
        BeginSubmission::Response(response) => return response,
        BeginSubmission::Started(started) => started,
    };
    // The coordinator answers a BLOCKED child through the terminal.
    let peer =
        crate::launch_service::session::live_tuic_session_for_pty(state, &started.session_id)
            .unwrap_or_else(|| started.session_id.clone());
    state.open_child_obligation(&peer, &started.submission_id);
    apply_pty_description(state, &started.session_id, pty_description);

    let deadline =
        tokio::time::Instant::now() + std::time::Duration::from_millis(started.timeout_ms);
    loop {
        let current_epoch = submission_turn_epoch(state, &started.session_id);
        if current_epoch != started.turn_epoch {
            return serde_json::json!({
                "status": "superseded",
                "submission_id": started.submission_id,
                "submitted": true,
                "write_state": "complete",
                "acknowledged": false,
                "retry_safe": false,
                "reason": "turn_epoch_changed",
                "turn_epoch": started.turn_epoch,
                "current_turn_epoch": current_epoch,
                "composer_state": "cleared",
            });
        }
        if let Some(output_offset) = submission_output_offset(state, &started.session_id)
            && output_offset > started.acknowledgement_offset
            // A repaint that still shows the text in the composer is not a turn.
            && !crate::pty::composer_retains_text(state, &started.session_id, &started.text)
        {
            return serde_json::json!({
                "status": "acknowledged",
                "submission_id": started.submission_id,
                "submitted": true,
                "write_state": "complete",
                "acknowledged": true,
                "retry_safe": false,
                "turn_epoch": started.turn_epoch,
                "composer_state": "cleared",
                "acknowledgement": {
                    "kind": "terminal_movement",
                    "screen_state": crate::pty::agent_submission_ack_kind(state, &started.session_id),
                    "output_offset": output_offset,
                },
            });
        }
        if !state
            .session_maps
            .sessions
            .contains_key(&started.session_id)
        {
            let mut response = serde_json::json!({
                "status": "session_ended",
                "submission_id": started.submission_id,
                "submitted": true,
                "write_state": "complete",
                "acknowledged": false,
                "retry_safe": false,
                "reason": "session_ended_before_ack",
                "turn_epoch": started.turn_epoch,
                "composer_state": "unknown",
            });
            if let Some(exit_code) = state.session_maps.exit_codes.get(&started.session_id) {
                response["exit_code"] = serde_json::json!(*exit_code.value());
            }
            return response;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return serde_json::json!({
                "status": "ack_timeout",
                "submission_id": started.submission_id,
                "submitted": true,
                "write_state": "complete",
                "acknowledged": false,
                "retry_safe": false,
                "reason": "no_terminal_movement_after_enter",
                "turn_epoch": started.turn_epoch,
                "composer_state": "cleared",
                "timeout_ms": started.timeout_ms,
                "output_offset": submission_output_offset(state, &started.session_id),
            });
        }
        tokio::time::sleep(std::time::Duration::from_millis(
            SUBMIT_ACK_CHECK_MS.min((deadline - now).as_millis().max(1) as u64),
        ))
        .await;
    }
}

/// A read is literal only when the caller asks for it AND the owner granted it
/// for this session through the desktop control (#2643-6b38). The argument
/// alone never disables pattern redaction.
fn literal_read(state: &AppState, session_id: &str, literal: Option<bool>) -> bool {
    literal == Some(true) && state.secrets.literal_reads_granted(session_id)
}

/// Literal text keeps only the registered and session-scoped secret masking.
fn mask_literal(state: &AppState, session_id: &str, text: &str) -> String {
    String::from_utf8_lossy(
        &state
            .secrets
            .mask_session_preserving_offsets(session_id, text.as_bytes()),
    )
    .into_owned()
}

/// Secrets the terminal knows whole, so that a read showing only a fragment of
/// one can still scrub it: the retained log (cached until it changes), and the
/// screen with the history rows that wrap into it.
fn terminal_secrets(buf: &mut crate::state::VtLogBuffer) -> Arc<Vec<String>> {
    let mut secrets = buf.cached_log_secrets(|buf| {
        crate::redaction::secrets_in(&crate::redaction::join_wrapped_rows(
            buf.retained_text_rows(),
        ))
    });
    let screen_secrets = buf.with_screen_rows(|rows| {
        let wraps = buf.screen_row_wraps();
        let screen_rows = rows
            .iter()
            .map(|row| std::borrow::Cow::Borrowed(row.as_str()))
            .zip(wraps.iter().copied());
        let screen = crate::redaction::join_wrapped_rows(screen_rows.clone());
        let screen_context = format!("{}{screen}", buf.screen_head_context());
        let mut screen_secrets = crate::redaction::secrets_in(&screen_context);
        // A PEM footer can still be on screen while its header/body are in history.
        // Join both only for that boundary; ordinary polling keeps the log cache.
        if screen_context.contains("-----END ") && screen_context.contains("PRIVATE KEY-----") {
            screen_secrets.extend(crate::redaction::secrets_in(
                &crate::redaction::join_wrapped_rows(buf.retained_text_rows().chain(screen_rows)),
            ));
        }
        screen_secrets
    });
    if !screen_secrets.is_empty() {
        Arc::make_mut(&mut secrets).extend(screen_secrets);
    }
    secrets
}

/// Redact the raw byte stream of a session. Patterns alone miss a token that
/// the line editor redrew across a wrap (the pieces sit between cursor moves),
/// so every secret found in the whole ring or on the terminal grid is also
/// scrubbed wherever a fragment of it survives in `window`. (#1281-10e6)
fn redact_raw_output(
    state: &Arc<AppState>,
    session_id: &str,
    bytes: &[u8],
    window: std::ops::Range<usize>,
    mut known: Vec<String>,
    paged: bool,
) -> String {
    if let Some(vt) = state.grid.vt_log_buffers.get(session_id) {
        let terminal_known = terminal_secrets(&mut vt.lock());
        known.extend(terminal_known.iter().cloned());
    }
    if !paged {
        return state.secrets.mask(&crate::redaction::redact_secrets(
            &crate::redaction::scrub_fragments(&String::from_utf8_lossy(&bytes[window]), &known),
        ));
    }
    let masked = state.secrets.mask_preserving_offsets(bytes);
    let context = String::from_utf8_lossy(&masked);
    let redacted = crate::redaction::mask_raw_context(&context, &known);
    // Lossy decoding can expand invalid source bytes. Translate source-byte
    // boundaries after registry masking, before the length-preserving redaction.
    let start = String::from_utf8_lossy(&masked[..window.start]).len();
    let end = String::from_utf8_lossy(&masked[..window.end]).len();
    redacted[start..end].to_owned()
}

/// Describe a page of retained output and the existing action that continues it.
fn add_output_page_metadata(
    response: &mut serde_json::Value,
    action: &SessionAction,
    start: u64,
    next: u64,
    total: u64,
    oldest: u64,
) {
    let SessionAction::Output {
        format,
        since_cursor,
        from_byte,
        from_line,
        session_id,
        limit,
        ..
    } = action
    else {
        unreachable!("page metadata is only produced for session output");
    };
    let raw = format.as_deref() == Some("raw");
    let position_key = if raw { "from_byte" } else { "from_line" };
    let requested = since_cursor.or(if raw { *from_byte } else { *from_line });
    let missed = requested.map_or(0, |offset| oldest.saturating_sub(offset));
    let has_more = next < total;
    let omitted_tail_history = requested.is_none() && start > oldest;
    response["start_offset"] = start.into();
    response["oldest_offset"] = oldest.into();
    response["has_more"] = has_more.into();
    response["next_cursor"] = if has_more {
        next.into()
    } else {
        serde_json::Value::Null
    };
    response["truncated"] = (has_more || omitted_tail_history || missed > 0).into();
    if missed > 0 {
        response["missed_count"] = missed.into();
    }
    if has_more || omitted_tail_history {
        let mut request = serde_json::json!({
            "action": "output", "session_id": session_id,
            "limit": limit.unwrap_or(50).max(1),
        });
        if raw {
            request["format"] = "raw".into();
        }
        request[position_key] = if has_more { next.into() } else { oldest.into() };
        response["continuation"] = format!(
            "Output truncated to a retained window. Fetch {} with session {}; do not rerun the command. Positions may expire when the buffer evicts output.",
            if has_more { "the next page" } else { "older output" }, request
        ).into();
    } else if missed > 0 {
        response["continuation"] = "Requested output was evicted; no further retained page is available. The missing output cannot be recovered from this buffer.".into();
    }
}

pub(super) fn session_output(state: &Arc<AppState>, args: &serde_json::Value) -> serde_json::Value {
    handle_session(state, args, None)
}

/// Actions whose `SessionAction` variant requires `session_id`, read from the
/// derived schema so the repair guidance follows the enum.
static ADDRESSED_SESSION_ACTIONS: std::sync::LazyLock<Vec<String>> =
    std::sync::LazyLock::new(|| {
        let schema = super::mcp_input_contract::action_schema::<SessionAction>();
        schema["oneOf"]
            .as_array()
            .expect("tagged session action enum")
            .iter()
            .filter(|variant| {
                variant["required"]
                    .as_array()
                    .is_some_and(|required| required.iter().any(|field| field == "session_id"))
            })
            .filter_map(|variant| variant["properties"]["action"]["const"].as_str())
            .map(str::to_owned)
            .collect()
    });

/// The parts of a rejected session call that select its repair guidance.
#[derive(Deserialize)]
struct RejectedSessionCall {
    action: String,
    #[serde(default)]
    session_id: Option<serde_json::Value>,
}

pub(super) fn parse_session_action(
    args: &serde_json::Value,
) -> Result<SessionAction, serde_json::Value> {
    SessionAction::deserialize(args).map_err(|error| {
        // Preserve session address guidance without relaxing the typed action schema.
        if let Ok(RejectedSessionCall { action, session_id }) =
            RejectedSessionCall::deserialize(args)
            && !matches!(session_id, Some(serde_json::Value::String(_)))
            && ADDRESSED_SESSION_ACTIONS.contains(&action)
        {
            return session_address_required(&action);
        }
        serde_json::json!({"error": error.to_string()})
    })
}

pub(crate) fn handle_session(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let action = match parse_session_action(args) {
        Ok(action) => action,
        Err(error) => return error,
    };
    if let SessionAction::Output {
        session_id,
        literal,
        ..
    } = &action
    {
        let budget = match super::response_pages::budget(args) {
            Ok(budget) => budget,
            Err(error) => return error,
        };
        if let Some(budget) = budget {
            // A literal snapshot must not be continued once the owner revokes it.
            let literal = resolve_session_id(state, session_id)
                .is_ok_and(|id| literal_read(state, &id, *literal));
            let operation = format!(
                "output:{}:{}:{literal}",
                args["connection_id"], args["session_id"]
            );
            return state
                .mcp
                .response_pages
                .lock()
                .page(
                    mcp_session_id.unwrap_or("ipc"),
                    &operation,
                    args,
                    budget,
                    || handle_session_unpaged(state, &action, args, mcp_session_id),
                )
                .0;
        }
    }
    handle_session_unpaged(state, &action, args, mcp_session_id)
}

fn handle_session_unpaged(
    state: &Arc<AppState>,
    action: &SessionAction,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    match action {
        SessionAction::ForceRetry {
            session_id: reference,
        } => {
            let session_id = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(error) => return error,
            };
            match crate::pty::force_retry_provider_recovery(state, &session_id) {
                Ok(()) => serde_json::json!({"submitted": true, "session_id": session_id}),
                Err(error) => serde_json::json!({"error": error}),
            }
        }
        SessionAction::DeclareWorktree {
            session_id,
            worktree_path,
        } => {
            let Some(peer) = resolve_mcp_origin_session(state, mcp_session_id) else {
                return serde_json::json!({"error": "declare_worktree requires an authenticated managed caller"});
            };
            let Some(pty) = resolve_mcp_origin_pty(state, mcp_session_id) else {
                return serde_json::json!({"error": "declare_worktree requires the caller's live terminal"});
            };
            if args.get("session_id").is_some() && session_id.as_deref() != Some(pty.as_str()) {
                return serde_json::json!({"error": "declare_worktree cannot target another session"});
            }
            match super::session_placement::declare_worktree(state, &peer, &pty, worktree_path) {
                Ok(payload) => to_json_or_error(payload),
                Err(error) => serde_json::json!({"error": error}),
            }
        }
        SessionAction::List {
            session_id,
            connection_id,
            compact,
            ..
        } => {
            // Inventory uses the merged mirror snapshot, not the command proxy.
            let mut connection_id = connection_id.clone();
            let scoped_session = if let Some(reference) = session_id.as_deref() {
                match super::remote_mcp_sessions::resolve_address(
                    state,
                    reference,
                    connection_id.as_deref(),
                ) {
                    Some(Ok((host, reference))) => {
                        connection_id = Some(host);
                        Some(reference)
                    }
                    Some(Err(error)) => return error,
                    None => match resolve_session_id(
                        state,
                        reference.strip_prefix("local/").unwrap_or(reference),
                    ) {
                        Ok(id) => Some(id),
                        Err(error) => return error,
                    },
                }
            } else if args.get("session_id").is_some() {
                // Direct adapters historically treat explicit null as a missing address.
                return session_address_required("list");
            } else {
                None
            };
            let caller_tuic = mcp_session_id
                .and_then(|sid| state.mcp.to_session.get(sid))
                .map(|entry| entry.value().clone());
            // Resolve, do not compare. A desktop tab persists its own
            // `$TUIC_SESSION`, which is never the key its PTY was filed under, so
            // `caller_tuic == pty_id` answered false for every tab — the one case
            // the flag exists for, since an orchestrator that cannot recognise its
            // own terminal can close itself.
            let caller_pty = caller_tuic
                .as_deref()
                .and_then(|tuic| state.live_pty_for_peer(tuic));
            // One pass instead of one scan per row: a per-session reverse lookup
            // would be quadratic in the session cap for a list every orientation
            // call reads.
            //
            // A session opened with no caller identity is bound under its own PTY
            // key as a fallback, so a real `$TUIC_SESSION` outranks that entry
            // whichever order the map is walked — otherwise the field would depend
            // on hash order.
            let tuic_by_pty = super::session::live_tuic_sessions_by_pty(state);
            let mut sessions: Vec<serde_json::Value> = state
                .session_maps
                .sessions
                .iter()
                .filter(|entry| scoped_session.as_ref().is_none_or(|id| entry.key() == id))
                .map(|entry| entry.key().clone())
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|id| {
                    let entry = state.session_maps.sessions.get(&id)?;
                    let s = entry.value().lock();
                    #[cfg(not(windows))]
                    let pgid = s.master.process_group_leader();
                    #[cfg(windows)]
                    let pgid = s._child.process_id();
                    #[cfg(not(windows))]
                    let process_name =
                        pgid.and_then(|p| crate::pty::process_name_from_pid(p as u32));
                    #[cfg(windows)]
                    let process_name = pgid.and_then(crate::pty::process_name_from_pid);
                    let display_name = s.display_name.clone();
                    let cwd = s.cwd.clone();
                    let worktree_path = s
                        .worktree
                        .as_ref()
                        .map(|worktree| worktree.path.to_string_lossy().to_string());
                    let worktree_branch = s
                        .worktree
                        .as_ref()
                        .and_then(|worktree| worktree.branch.clone());
                    // Snapshot validation re-reads the PTY's process and cwd.
                    drop(s);
                    drop(entry);
                    let session_state = state.session_state_with_shell(&id);
                    let shell_state = session_state
                        .as_ref()
                        .and_then(|snapshot| snapshot.shell_state.clone());
                    let agent_state = session_state
                        .as_ref()
                        .and_then(|snapshot| snapshot.agent_state.clone());
                    let background_work = session_state
                        .as_ref()
                        .is_some_and(|snapshot| snapshot.background_work);
                    let alias = state
                        .session_maps
                        .term_aliases
                        .get(&id)
                        .map(|e| e.value().clone());
                    #[cfg(unix)]
                    let standby = state
                        .session_maps
                        .standby_sessions
                        .contains_key(id.as_str());
                    #[cfg(not(unix))]
                    let standby = false;
                    let mut session = serde_json::json!({
                        "session_id": id,
                        "is_caller": caller_pty.as_deref() == Some(id.as_str()),
                    });
                    let object = session
                        .as_object_mut()
                        .expect("session list entry is an object");
                    // Both flags are false for nearly every session, and an omitted
                    // field already reads as "not the case" everywhere else in this
                    // payload.
                    insert_optional_value(
                        object,
                        "background_work",
                        background_work.then_some(serde_json::Value::Bool(true)),
                    );
                    insert_optional_value(
                        object,
                        "standby",
                        standby.then_some(serde_json::Value::Bool(true)),
                    );
                    insert_optional_value(
                        object,
                        "provider_recovery",
                        session_state
                            .as_ref()
                            .and_then(|snapshot| snapshot.provider_recovery.as_ref())
                            .and_then(|recovery| serde_json::to_value(recovery).ok()),
                    );
                    insert_optional_value(object, "alias", alias.map(serde_json::Value::String));
                    insert_optional_value(
                        object,
                        "tuic_session",
                        tuic_by_pty.get(&id).cloned().map(serde_json::Value::String),
                    );
                    insert_optional_value(
                        object,
                        "display_name",
                        display_name.map(serde_json::Value::String),
                    );
                    insert_optional_value(
                        object,
                        "pty_description",
                        state
                            .session_maps
                            .pty_descriptions
                            .get(&id)
                            .map(|value| serde_json::Value::String(value.value().clone())),
                    );
                    insert_optional_value(object, "cwd", cwd.map(serde_json::Value::String));
                    insert_optional_value(
                        object,
                        "worktree_path",
                        worktree_path.map(serde_json::Value::String),
                    );
                    insert_optional_value(
                        object,
                        "worktree_branch",
                        worktree_branch.map(serde_json::Value::String),
                    );
                    insert_optional_value(
                        object,
                        "foreground_process",
                        process_name.map(serde_json::Value::String),
                    );
                    insert_optional_value(
                        object,
                        "shell_state",
                        shell_state.map(serde_json::Value::String),
                    );
                    insert_optional_value(
                        object,
                        "agent_state",
                        agent_state.map(serde_json::Value::String),
                    );
                    let queued = crate::pty::queued_command_count(state, &id);
                    if queued > 0 {
                        session["queued_commands"] = serde_json::json!(queued);
                        if let Some(reason) = crate::pty::queued_submission_blocker(state, &id) {
                            session["queue_blocker"] = serde_json::json!(reason);
                        }
                    }
                    if let Some(snapshot) = session_state
                        .as_ref()
                        .filter(|snapshot| snapshot.last_activity_ms > 0)
                    {
                        session["last_activity_ms"] = serde_json::json!(snapshot.last_activity_ms);
                    }
                    state
                        .agent_reports
                        .view(
                            state,
                            &id,
                            tuic_by_pty.get(&id).map(String::as_str),
                            session_state.as_ref(),
                        )
                        .extend(&mut session);
                    Some(session)
                })
                .collect();
            match crate::suspended_sessions::list_ended(state) {
                Ok(records) => sessions.extend(records.into_values().map(|record| {
                    serde_json::json!({
                        "session_id": record.session_id, "tuic_session": record.tuic_session,
                        "alias": record.alias, "name": record.name, "cwd": record.cwd,
                        "agent_type": record.agent_type, "state": "hibernated", "is_caller": false,
                    })
                })),
                Err(error) => return serde_json::json!({"error": error}),
            }
            for row in crate::remote_mirror::mirrored_rows(state) {
                let mut value = to_json_or_error(&row);
                value["is_caller"] = serde_json::json!(false);
                if let Some(remote_state) = row.state.as_ref() {
                    if remote_state.last_activity_ms > 0 {
                        value["last_activity_ms"] =
                            serde_json::json!(remote_state.last_activity_ms);
                    }
                    if let Some(shell_state) = remote_state.shell_state.as_ref() {
                        value["shell_state"] = serde_json::json!(shell_state);
                    }
                    if let Some(agent_state) = remote_state.agent_state.as_ref() {
                        value["agent_state"] = serde_json::json!(agent_state);
                    }
                }
                if let Some(host) = row.connection_id.as_deref() {
                    value["address"] = serde_json::json!(format!("{host}/{}", row.session_id));
                }
                sessions.push(value);
            }
            if let Some(host) = connection_id.as_deref() {
                if host != "local" && state.remote.base_url(host).is_none() {
                    return serde_json::json!({"error":format!("Remote connection '{host}' is unavailable"),"connection_id":host});
                }
                sessions.retain(|row| {
                    if host == "local" {
                        row.get("connection_id").is_none()
                    } else {
                        row["connection_id"] == host
                    }
                });
            }
            if let Some(id) = scoped_session {
                sessions.retain(|row| {
                    [
                        "session_id",
                        "tuic_session",
                        "address",
                        "alias",
                        "display_name",
                        "name",
                    ]
                    .iter()
                    .any(|key| row[*key] == id)
                        || row["session_id"]
                            .as_str()
                            .is_some_and(|value| value.starts_with(&id))
                });
                if sessions.len() > 1 {
                    return serde_json::json!({"error":"Session address is ambiguous"});
                }
                if sessions.is_empty() {
                    return serde_json::json!({"error":"Session not found"});
                }
            }
            if *compact == Some(true) {
                sessions = sessions
                    .iter()
                    .map(super::response_pages::compact)
                    .collect();
            }
            serde_json::json!(sessions)
        }
        SessionAction::Create {
            rows,
            cols,
            shell,
            cwd,
        } => {
            if state.session_maps.sessions.len() >= MAX_CONCURRENT_SESSIONS {
                return serde_json::json!({"error": "Max concurrent sessions reached"});
            }
            let rows = rows.unwrap_or(24) as u16;
            let cols = cols.unwrap_or(80) as u16;
            if let Err(msg) = super::validate_terminal_size(rows, cols) {
                return serde_json::json!({"error": msg});
            }
            let shell = resolve_shell(shell.clone());
            let cwd = cwd.clone();

            match super::session::spawn_pty_session(
                state.clone(),
                shell,
                cwd,
                rows,
                cols,
                None,
                super::session::RequestedIdentity::default(),
            ) {
                Ok(session_id) => serde_json::json!({"session_id": session_id}),
                Err((_, body)) => {
                    serde_json::json!({"error": body.0.get("error").and_then(|v| v.as_str()).unwrap_or("spawn failed")})
                }
            }
        }
        SessionAction::Input {
            session_id: reference,
            input,
            special_key,
            pty_description,
            ..
        } => {
            let resolved = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(e) => return e,
            };
            let session_id = resolved.as_str();
            let text = input.as_deref().unwrap_or("");
            let key_seq: Option<&str> = if let Some(key) = special_key.as_deref() {
                match translate_special_key(key) {
                    Some(seq) => Some(seq),
                    None => {
                        return serde_json::json!({"error": format!("Unknown special key: {}", key)});
                    }
                }
            } else {
                None
            };
            let pty_description = description_update(
                pty_description.as_deref(),
                args.get("pty_description").is_some(),
            );
            if text.is_empty()
                && key_seq.is_none()
                && matches!(&pty_description, PtyDescriptionUpdate::Unchanged)
            {
                return serde_json::json!({"error": "Action 'input' requires 'input' (text), 'special_key', or 'pty_description'"});
            }
            if text.is_empty() && key_seq.is_none() {
                if !state.session_maps.sessions.contains_key(session_id) {
                    return serde_json::json!({"error": "Session not found"});
                }
                apply_pty_description(state, session_id, pty_description);
                return serde_json::json!({"ok": true});
            }
            let agent_type = state
                .session_maps
                .session_states
                .get(session_id)
                .and_then(|s| s.agent_type.clone());

            // Submitting text to a prefill-only agent is not a generic text+key
            // pair. Codex/OpenCode require Ctrl-U framing, bracketed paste for
            // multiline prompts, and a real scheduling gap before CR. Reuse the
            // peer-injection recipe without changing Claude's working input path.
            if !text.is_empty() && uses_agent_command_injection(agent_type.as_deref(), key_seq) {
                if let Err(e) = crate::pty::write_agent_command_to_pty(state, session_id, text) {
                    return serde_json::json!({"error": e});
                }
                crate::pty_capture::record_input(session_id, text.as_bytes());
                crate::pty_capture::record_input(session_id, b"\r");
                super::session::apply_input_bookkeeping(state, session_id, text);
                super::session::apply_input_bookkeeping(state, session_id, "\r");
                apply_pty_description(state, session_id, pty_description);
                return serde_json::json!({"ok": true});
            }

            // Non-agent sessions and non-Enter special keys retain raw pair
            // semantics under one lock so concurrent writers cannot interleave.
            match (text.is_empty(), key_seq) {
                (false, Some(seq)) => {
                    if let Err(e) = super::session::write_pty_input_pair(
                        state,
                        session_id,
                        text,
                        seq,
                        agent_type.as_deref(),
                    ) {
                        return serde_json::json!({"error": e});
                    }
                }
                (false, None) => {
                    if let Err(e) = super::session::write_pty_input(state, session_id, text) {
                        return serde_json::json!({"error": e});
                    }
                }
                (true, Some(seq)) => {
                    if let Err(e) = super::session::write_pty_input(state, session_id, seq) {
                        return serde_json::json!({"error": e});
                    }
                }
                (true, None) => unreachable!("checked above: text.is_empty() && key_seq.is_none()"),
            }
            apply_pty_description(state, session_id, pty_description);
            serde_json::json!({"ok": true})
        }
        SessionAction::Submit { .. } => serde_json::json!({
            "error": "Action 'submit' requires the asynchronous MCP dispatch path"
        }),
        SessionAction::Output {
            session_id: reference,
            format,
            since_cursor,
            from_line,
            from_byte,
            literal,
            limit,
            ..
        } => {
            let resolved = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(e) => return e,
            };
            let session_id = resolved.as_str();
            let limit = (limit.unwrap_or(50) as usize).max(1);
            let literal = literal_read(state, session_id, *literal);

            // Resolve the session's lifecycle state.
            //
            // A session can be in four observable states here:
            //   1. Live       — present in `state.session_maps.sessions`, child still running
            //   2. Draining   — present in `state.session_maps.sessions`, child already exited
            //   3. Tombstoned — absent from `state.session_maps.sessions` but buffers still present
            //                   (reader thread called `mark_session_exited` on EOF;
            //                   reaped by `spawn_tombstone_sweeper` after TTL)
            //   4. Unknown    — no trace at all; either never existed or already reaped
            //
            // `exited` is only true for (2) and (3) — cases where we have evidence
            // the process actually terminated. (4) returns a structured error.
            let session_entry = state.session_maps.sessions.get(session_id);
            let buffers_present = state.grid.vt_log_buffers.contains_key(session_id)
                || state.session_maps.output_buffers.contains_key(session_id);

            let (exited, exit_code): (bool, Option<i64>) = if let Some(entry) = &session_entry {
                match entry.lock()._child.try_wait() {
                    Ok(Some(status)) => {
                        let code = if let Some(sig) = status.signal() {
                            128 + crate::pty::parse_signal_number(sig) as i64
                        } else {
                            status.exit_code() as i64
                        };
                        (true, Some(code))
                    }
                    _ => (false, None),
                }
            } else if buffers_present {
                // Tombstoned — the reader thread captured the exit code if it could.
                (
                    true,
                    state
                        .session_maps
                        .exit_codes
                        .get(session_id)
                        .map(|e| *e.value() as i64),
                )
            } else {
                // Unknown — no session entry, no buffers, no tombstone.
                (false, None)
            };
            drop(session_entry);
            // Default: serve clean rows from VtLogBuffer (no strip_ansi needed).
            // Pass format="raw" to get the raw ring buffer content with ANSI.
            if format.as_deref() != Some("raw") {
                let vt_log = match state.grid.vt_log_buffers.get(session_id) {
                    Some(b) => b,
                    None => {
                        return serde_json::json!({
                            "error": "Session not found",
                            "reason": "session_not_found_or_reaped"
                        });
                    }
                };
                #[cfg(all(test, not(feature = "heap-profile")))]
                let start = super::output_poll_probe::before_lock();
                let mut buf = vt_log.lock();
                #[cfg(all(test, not(feature = "heap-profile")))]
                let _probe = {
                    if start.is_none() {
                        super::output_poll_probe::after_lock();
                    }
                    start.map(super::output_poll_probe::held)
                };
                let total = buf.total_lines();
                let oldest = buf.oldest_offset();
                let scrollback_lines = total - oldest;

                // Delta read: if since_cursor provided, return only new scrollback lines.
                if let Some(since) = since_cursor.map(|v| v as usize) {
                    let (log_lines, start, new_cursor) = buf.lines_since_logical(since, limit);
                    // Redaction applies to all three reads below — delta, absolute
                    // and raw ring. `format=raw` keeps ANSI; it is not an opt-out
                    // of redaction, and `data_length` reports what was returned.
                    let rows = log_lines.iter().map(|ll| (ll.text(), ll.wrapped));
                    let data = if literal {
                        mask_literal(
                            state,
                            session_id,
                            &crate::redaction::join_wrapped_rows(rows),
                        )
                    } else {
                        let known = terminal_secrets(&mut buf);
                        crate::redaction::redact_wrapped_rows(rows, &known)
                    };
                    let mut response = serde_json::json!({"data": data, "data_length": data.len(), "cursor": new_cursor, "scrollback_lines": scrollback_lines, "oldest_offset": oldest, "exited": exited, "literal": literal});
                    add_output_page_metadata(
                        &mut response,
                        action,
                        start as u64,
                        new_cursor as u64,
                        total as u64,
                        oldest as u64,
                    );
                    insert_optional_value(
                        response
                            .as_object_mut()
                            .expect("output response is an object"),
                        "exit_code",
                        exit_code.map(serde_json::Value::from),
                    );
                    return response;
                }

                // Absolute positioning: from_line overrides the default tail window.
                let offset = if let Some(from) = from_line.map(|v| v as usize) {
                    from.max(oldest)
                } else {
                    total.saturating_sub(limit)
                };
                let (log_lines, start, page_end) = buf.lines_since_logical(offset, limit);
                let mut all_lines: Vec<(String, bool)> =
                    log_lines.iter().map(|ll| (ll.text(), ll.wrapped)).collect();
                // Only append screen rows for an omitted offset. An explicit
                // integer spelling that the legacy decoder ignores still requests history only.
                if args["from_line"].is_null() {
                    buf.with_screen_rows(|rows| {
                        let wraps = buf.screen_row_wraps();
                        // Apply the cutoff to the same rows that have wrap metadata.
                        let rows = &rows[..rows.len().min(wraps.len())];
                        let cutoff =
                            crate::chrome::find_empty_input_box_cutoff(rows).unwrap_or(rows.len());
                        all_lines.extend(
                            rows[..cutoff]
                                .iter()
                                .zip(wraps)
                                .filter(|(row, _)| !row.is_empty())
                                .map(|(row, wrapped)| (row.clone(), wrapped)),
                        );
                    });
                }
                let data = if literal {
                    mask_literal(
                        state,
                        session_id,
                        &crate::redaction::join_wrapped_rows(all_lines),
                    )
                } else {
                    let known = terminal_secrets(&mut buf);
                    crate::redaction::redact_wrapped_rows(all_lines, &known)
                };
                let mut response = serde_json::json!({"data": data, "data_length": data.len(), "cursor": total, "total_written": total, "scrollback_lines": scrollback_lines, "oldest_offset": oldest, "exited": exited, "literal": literal});
                add_output_page_metadata(
                    &mut response,
                    action,
                    start as u64,
                    page_end as u64,
                    total as u64,
                    oldest as u64,
                );
                insert_optional_value(
                    response
                        .as_object_mut()
                        .expect("output response is an object"),
                    "exit_code",
                    exit_code.map(serde_json::Value::from),
                );
                return response;
            }
            let ring = match state.session_maps.output_buffers.get(session_id) {
                Some(r) => r,
                None => {
                    return serde_json::json!({
                        "error": "Session not found",
                        "reason": "session_not_found_or_reaped"
                    });
                }
            };
            // Read the whole ring: the `limit` window may cut a secret in two,
            // and the half left in the window can only be scrubbed if the
            // redaction has seen the other half.
            let (all_bytes, total_written, ring_secrets) = {
                let mut ring = ring.lock();
                let (all_bytes, total_written) = ring.read_last(usize::MAX);
                let secrets = ring.cached_secrets(|| {
                    crate::redaction::secrets_in(&String::from_utf8_lossy(&all_bytes))
                });
                (all_bytes, total_written, secrets)
            };
            let oldest = total_written.saturating_sub(all_bytes.len() as u64);
            let requested = since_cursor.or(*from_byte);
            let offset = requested
                .unwrap_or_else(|| total_written.saturating_sub(limit as u64))
                .clamp(oldest, total_written);
            let mut start = (offset - oldest) as usize;
            let mut end = start.saturating_add(limit).min(all_bytes.len());
            // Source-byte cursors must not split a UTF-8 codepoint across pages.
            // A caller's mid-codepoint start rounds down; our next cursor always
            // points past the whole codepoint. Raw invalid bytes remain lossy text.
            while start > 0 && start < all_bytes.len() && all_bytes[start] & 0xc0 == 0x80 {
                start -= 1;
            }
            while end < all_bytes.len() && all_bytes[end] & 0xc0 == 0x80 {
                end += 1;
            }
            let data = if literal {
                // Mask registered values over the whole ring before slicing, so a
                // page boundary cannot split one into an unmasked fragment.
                let masked = state
                    .secrets
                    .mask_session_preserving_offsets(session_id, &all_bytes);
                String::from_utf8_lossy(&masked[start..end]).into_owned()
            } else {
                redact_raw_output(
                    state,
                    session_id,
                    &all_bytes,
                    start..end,
                    ring_secrets,
                    requested.is_some(),
                )
            };
            let mut response = serde_json::json!({"data": data, "data_length": data.len(), "cursor": oldest + end as u64, "total_written": total_written, "exited": exited, "literal": literal});
            add_output_page_metadata(
                &mut response,
                action,
                oldest + start as u64,
                oldest + end as u64,
                total_written,
                oldest,
            );
            insert_optional_value(
                response
                    .as_object_mut()
                    .expect("output response is an object"),
                "exit_code",
                exit_code.map(serde_json::Value::from),
            );
            response
        }
        SessionAction::Resize {
            rows,
            cols,
            session_id: reference,
        } => {
            let resolved = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(e) => return e,
            };
            let session_id = resolved.as_str();
            let rows = rows.unwrap_or(24) as u16;
            let cols = cols.unwrap_or(80) as u16;
            if let Err(msg) = super::validate_terminal_size(rows, cols) {
                return serde_json::json!({"error": msg});
            }
            // Same core as HTTP resize_session: grid before SIGWINCH, same-dims no-op.
            match crate::pty::resize_session_core(state, session_id, rows, cols, "mcp") {
                Ok(Some(frame)) => crate::pty::send_grid_frame(state, session_id, frame),
                Ok(None) => {}
                Err(e) if e.starts_with("Session not found") => {
                    return serde_json::json!({"error": "Session not found"});
                }
                Err(e) => return serde_json::json!({"error": format!("Resize failed: {}", e)}),
            }
            serde_json::json!({"ok": true})
        }
        SessionAction::Rename {
            name,
            is_custom,
            session_id: reference,
        } => {
            let resolved = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(e) => return e,
            };
            let session_id = resolved.as_str();
            let name = match Some(name.trim()) {
                Some(n) if !n.is_empty() => n.to_string(),
                _ => {
                    return serde_json::json!({"error": "name (non-empty string) is required for action=rename"});
                }
            };
            if name.chars().count() > 256 || name.chars().any(char::is_control) {
                return serde_json::json!({"error": "name must be one line of at most 256 characters without control characters"});
            }
            let is_custom = is_custom.unwrap_or(true);
            if !state.rename_session_from_backend(session_id, name, is_custom) {
                return serde_json::json!({"error": "Session not found"});
            }
            serde_json::json!({"ok": true})
        }
        SessionAction::Close {
            session_id: reference,
        } => {
            let mut resolved = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(e) => return e,
            };
            let mut suspended = None;
            if !state.session_maps.sessions.contains_key(&resolved) {
                suspended = match crate::session_wake::retained(reference) {
                    Ok(record) => record,
                    Err(error) => return serde_json::json!({"error": error}),
                };
                // The old PTY id of a session that already runs again names the new PTY.
                if let Some(live) = suspended
                    .as_ref()
                    .and_then(|record| state.live_pty_for_peer(&record.tuic_session))
                {
                    resolved = live;
                }
            }
            let session_id = resolved.as_str();
            // Self-close guard: prevent an agent from closing its own session.
            if let Some(sid) = mcp_session_id
                && let Some(own_pty) = state.mcp.to_session.get(sid)
                && own_pty.value() == session_id
            {
                return serde_json::json!({"error": "Cannot close own session. Use exit to terminate yourself."});
            }
            if !state.session_maps.sessions.contains_key(session_id) {
                // Before the tombstone: a suspended session leaves one under its old PTY id.
                if let Some(record) = suspended {
                    return match super::suspended_routes::forget(state, &record.tuic_session) {
                        Ok(true) => serde_json::json!({"ok": true}),
                        Ok(false) => {
                            serde_json::json!({"error": "Session changed during the close; try again"})
                        }
                        Err(error) => serde_json::json!({"error": error}),
                    };
                }
                if !state.grid.vt_log_buffers.contains_key(session_id) {
                    return serde_json::json!({"error": "Session not found"});
                }
            }
            let reason = if args.get("reason").and_then(|v| v.as_str()) == Some(IDLE_CLOSE_REASON) {
                IDLE_CLOSE_REASON
            } else {
                "close_requested"
            };
            crate::launch_service::session::close(state, session_id, reason);
            serde_json::json!({"ok": true})
        }
        SessionAction::KeepOpen {
            enabled,
            session_id: reference,
        } => {
            let resolved = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(error) => return error,
            };
            let enabled = *enabled;
            if !state.session_maps.session_parent.contains_key(&resolved) {
                return serde_json::json!({"error": "keep_open applies only to managed child sessions"});
            }
            state.set_keep_open(&resolved, enabled);
            serde_json::json!({"ok": true, "keep_open": enabled})
        }
        SessionAction::Kill {
            session_id: reference,
        } => {
            let resolved = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(e) => return e,
            };
            let session_id = resolved.as_str();
            // Self-kill guard: mirror the close branch — an agent must not SIGKILL itself.
            if let Some(sid) = mcp_session_id
                && let Some(own_pty) = state.mcp.to_session.get(sid)
                && own_pty.value() == session_id
            {
                return serde_json::json!({"error": "Cannot kill own session. Use exit to terminate yourself."});
            }
            match crate::launch_service::session::stop(state, session_id) {
                Ok(()) => serde_json::json!({"ok": true}),
                Err(error) => serde_json::json!({"error": error}),
            }
        }

        SessionAction::Pause {
            session_id: reference,
        } => {
            let resolved = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(e) => return e,
            };
            let session_id = resolved.as_str();
            let entry = match state.session_maps.sessions.get(session_id) {
                Some(e) => e,
                None => return serde_json::json!({"error": "Session not found"}),
            };
            entry.lock().paused.store(true, Ordering::Relaxed);
            serde_json::json!({"ok": true})
        }
        SessionAction::Resume {
            session_id: reference,
        } => {
            let resolved = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(e) => return e,
            };
            let session_id = resolved.as_str();
            let entry = match state.session_maps.sessions.get(session_id) {
                Some(e) => e,
                None => return serde_json::json!({"error": "Session not found"}),
            };
            entry.lock().paused.store(false, Ordering::Relaxed);
            serde_json::json!({"ok": true})
        }
        SessionAction::Status {
            session_id: reference,
        } => {
            match crate::session_wake::retained(reference) {
                Ok(Some(record)) if state.live_pty_for_peer(&record.tuic_session).is_none() => {
                    return serde_json::json!({"state": "hibernated", "tuic_session": record.tuic_session, "agent_type": record.agent_type});
                }
                Err(error) => return serde_json::json!({"error": error}),
                Ok(_) => {}
            }
            let resolved = match resolve_session_id(state, reference) {
                Ok(id) => id,
                Err(e) => return e,
            };
            let session_id = resolved.as_str();
            match state.session_state_with_shell(session_id) {
                Some(ss) => {
                    let exit_code = state
                        .session_maps
                        .exit_codes
                        .get(session_id)
                        .map(|e| *e.value());
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64;
                    let since_ms = state
                        .session_maps
                        .shell_state_since_ms
                        .get(session_id)
                        .map(|a| a.load(std::sync::atomic::Ordering::Relaxed))
                        .unwrap_or(0);
                    let elapsed = if since_ms > 0 {
                        now_ms.saturating_sub(since_ms)
                    } else {
                        0
                    };
                    let is_idle = ss.shell_state.as_deref() == Some("idle");
                    let is_busy = ss.shell_state.as_deref() == Some("busy");
                    let delivery_uncertain = state
                        .session_maps
                        .silence_states
                        .get(session_id)
                        .map(|silence| silence.lock().injection_delivery_uncertain)
                        .unwrap_or(false);
                    #[cfg(unix)]
                    let standby = state.session_maps.standby_sessions.contains_key(session_id);
                    #[cfg(not(unix))]
                    let standby = false;
                    let peer = state.peer_agents.iter().find_map(|p| {
                        (state.live_pty_for_peer(p.key()).as_deref() == Some(session_id))
                            .then(|| p.key().clone())
                    });
                    let report_view =
                        state
                            .agent_reports
                            .view(state, session_id, peer.as_deref(), Some(&ss));
                    let mut response = serde_json::json!({
                        "session_id": session_id,
                        "background_work": ss.background_work,
                        "provider_recovery": ss.provider_recovery,
                        "awaiting_input": ss.awaiting_input,
                        "rate_limited": ss.rate_limited,
                        "delivery_uncertain": delivery_uncertain,
                        "last_activity_ms": ss.last_activity_ms,
                        "standby": standby,
                    });
                    let object = response
                        .as_object_mut()
                        .expect("session status response is an object");
                    insert_optional_value(
                        object,
                        "shell_state",
                        ss.shell_state.map(serde_json::Value::String),
                    );
                    insert_optional_value(
                        object,
                        "agent_state",
                        ss.agent_state.map(serde_json::Value::String),
                    );
                    insert_optional_value(
                        object,
                        "agent_type",
                        ss.agent_type.as_deref().map(serde_json::Value::from),
                    );
                    insert_optional_value(
                        object,
                        "exit_code",
                        exit_code.map(serde_json::Value::from),
                    );
                    insert_optional_value(
                        object,
                        "idle_since_ms",
                        (is_idle && elapsed > 0).then(|| serde_json::json!(elapsed)),
                    );
                    insert_optional_value(
                        object,
                        "busy_duration_ms",
                        (is_busy && elapsed > 0).then(|| serde_json::json!(elapsed)),
                    );
                    report_view.extend(&mut response);
                    response
                }
                None => serde_json::json!({"error": format!("Session '{}' not found", session_id)}),
            }
        }
        _ => serde_json::json!({"error":"Action requires the async session handler"}),
    }
}

use crate::launch_service::session::suspend_refusal;

/// Use the same close path as `session action=close`, including frontend events.
/// Logged as the close cause when the idle sweep, not a client, closes a session.
const IDLE_CLOSE_REASON: &str = "idle_close";

pub(crate) fn close_idle_managed_session(state: &Arc<AppState>, session_id: &str) {
    let result = handle_session(
        state,
        &serde_json::json!({"action": "close", "session_id": session_id, "reason": IDLE_CLOSE_REASON}),
        None,
    );
    if result.get("error").is_some() {
        tracing::warn!(session_id, %result, "idle-close session close failed");
    }
}

#[cfg(test)]
pub(super) fn handle_agent(
    state: &Arc<AppState>,
    addr: SocketAddr,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    handle_agent_with_parent_cwd(state, addr.into(), args, mcp_session_id, None)
}

#[cfg(test)]
pub(crate) fn handle_agent_with_parent_cwd(
    state: &Arc<AppState>,
    caller: super::guards::CallerAuthority,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
    managed_parent_cwd: Option<&str>,
) -> serde_json::Value {
    handle_agent_unified_with_parent_cwd(state, caller, args, mcp_session_id, managed_parent_cwd)
}

fn execute_spawn_request(
    state: &Arc<AppState>,
    caller: super::guards::CallerAuthority,
    request: crate::launch_service::spawn::SpawnRequest,
    mcp_session_id: Option<&str>,
    managed_parent_cwd: Option<&str>,
) -> serde_json::Value {
    super::spawn_adapter::response(spawn_with_identity(
        state,
        caller.into(),
        &request,
        mcp_session_id,
        managed_parent_cwd,
        None,
    ))
}

/// Poll or cancel a task handle. Non-blocking by design: this is what lifts the
/// 300s ceiling on `agent wait`, so it must never wait on anything itself.
fn handle_task(
    state: &Arc<AppState>,
    caller: super::guards::CallerAuthority,
    task_id: &str,
    cancel: bool,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    let caller_tuic: Option<String> =
        mcp_session_id.and_then(|sid| state.mcp.to_session.get(sid).map(|e| e.value().clone()));
    let identities = caller_task_identities(caller_tuic.as_deref(), mcp_session_id);

    // A task handle is a capability over a spawned agent, so ownership is checked
    // before any state is returned or mutated — one agent must not be able to
    // inspect or cancel another's children.
    let rec = match state.tasks.get(task_id) {
        Some(rec) if identities.contains(&rec.owner) => rec,
        Some(_) => {
            return serde_json::json!({"error": "task_id is not owned by the calling identity"});
        }
        None => return serde_json::json!({"error": "unknown or expired task_id"}),
    };

    if cancel {
        // Same owner authority as `agent spawn`; ownership was checked above.
        if !caller.is_owner() {
            return serde_json::json!({
                "error": "Task cancellation is restricted to localhost or authenticated connections"
            });
        }
        return match state.tasks.cancel(&rec.task_id) {
            Ok(()) => serde_json::json!({
                "task_id": rec.task_id,
                "status": crate::tasks::TaskStatus::Cancelled.as_str(),
                "cancelled": true,
                "note": "The agent process is untouched — use session(action=kill) to stop it.",
            }),
            // Already finished: report the state that stands rather than an error,
            // so a cancel racing the agent's exit is not a failure for the caller.
            Err(crate::tasks::TaskError::Terminal(status)) => serde_json::json!({
                "task_id": rec.task_id,
                "status": status.as_str(),
                "cancelled": false,
                "note": "Task already finished; terminal states are immutable.",
            }),
            Err(crate::tasks::TaskError::NotFound) => {
                serde_json::json!({"error": "unknown or expired task_id"})
            }
        };
    }

    // Absent optional fields are omitted, not null — same convention as session
    // and agent responses.
    let mut response = serde_json::json!({
        "task_id": rec.task_id,
        "status": rec.status.as_str(),
        "poll_interval_ms": TASK_POLL_INTERVAL_MS,
    });
    let obj = response
        .as_object_mut()
        .expect("literal above is an object");
    if let Some(message) = rec.status_message {
        obj.insert("status_message".to_string(), serde_json::json!(message));
    }
    if let Some(result) = rec.result {
        obj.insert("result".to_string(), result);
    }
    if let Some(error) = rec.error {
        obj.insert("error_detail".to_string(), serde_json::json!(error));
    }
    response
}

/// Merged agent tool: original agent actions + messaging actions.
#[cfg(test)]
pub(crate) fn handle_agent_unified(
    state: &Arc<AppState>,
    addr: SocketAddr,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
) -> serde_json::Value {
    handle_agent_unified_with_parent_cwd(state, addr.into(), args, mcp_session_id, None)
}

pub(super) fn handle_agent_unified_with_parent_cwd(
    state: &Arc<AppState>,
    caller: super::guards::CallerAuthority,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
    managed_parent_cwd: Option<&str>,
) -> serde_json::Value {
    let action = match AgentAction::deserialize(args) {
        Ok(a) => a,
        Err(error) if args["action"] == "spawn" => {
            return super::spawn_adapter::spawn_decode_error(args, error);
        }
        Err(error) => return serde_json::json!({"error": error.to_string()}),
    };
    match action {
        AgentAction::Question {
            question,
            options,
            id,
            answer,
        } => {
            if !caller.is_owner() {
                return serde_json::json!({"error":"Questions use the same local or authenticated access as normal agent mail"});
            }
            let Some(peer) =
                super::mcp_transport_ancillary::resolve_mcp_origin_session(state, mcp_session_id)
            else {
                return serde_json::json!({"error":"Register the bot MCP connection before asking a question"});
            };
            let path = crate::db::path(crate::db::TUIC_DB);
            let now = crate::db::retention::now_ms();
            let result = match (question, id, answer) {
                (Some(question), None, None) => crate::bots::questions::request_with_options_at(
                    &path, &peer, &question, &options, now,
                )
                .map(|ticket| serde_json::json!({"ticket":ticket})),
                (None, Some(id), Some(answer)) if options.is_empty() => {
                    crate::bots::questions::settle_at(&path, &peer, &id, &answer, now).map(
                        |(ticket, settled)| serde_json::json!({"ticket":ticket,"settled":settled}),
                    )
                }
                _ => {
                    return serde_json::json!({"error":"Supply question to ask, or id and answer to settle"});
                }
            };
            crate::boss_attention::changed(state);
            match result {
                Ok(reply) => reply,
                Err(error) => serde_json::json!({"error":error}),
            }
        }
        AgentAction::TaskGet { task_id } => {
            handle_task(state, caller, &task_id, false, mcp_session_id)
        }
        AgentAction::TaskCancel { task_id } => {
            handle_task(state, caller, &task_id, true, mcp_session_id)
        }
        spawn @ AgentAction::Spawn { .. } => {
            if !caller.is_owner() {
                return serde_json::json!({"error":"Agent spawning is restricted to localhost or authenticated connections"});
            }
            let request = match super::spawn_adapter::into_request(spawn, args) {
                Ok(request) => request,
                Err(error) => return error,
            };
            execute_spawn_request(state, caller, request, mcp_session_id, managed_parent_cwd)
        }
        AgentAction::Quotas {} => {
            if !caller.is_owner() {
                return serde_json::json!({"error":"Quota inventory is restricted to localhost or authenticated connections"});
            }
            to_json_or_error(crate::provider_quota_transport::all(state))
        }
        AgentAction::ListRunConfigs {} => {
            super::mcp_transport::to_json_or_error(crate::config::read_agent_run_configs())
        }
        mail @ (AgentAction::Register { .. }
        | AgentAction::ListPeers { .. }
        | AgentAction::Send { .. }
        | AgentAction::Inbox { .. }) => {
            // Inter-agent messaging needs owner authority: a loopback caller or
            // one with verified credentials (Boss decision L03, 2026-11-01). Peer
            // identity still comes from the caller's own MCP binding.
            if !caller.is_owner() {
                return serde_json::json!({
                    "error": "Inter-agent messaging is restricted to localhost or authenticated connections"
                });
            }
            let direct_local_owner =
                matches!(&mail, AgentAction::Send { .. }) && caller.allows_direct_acp_interrupt();
            handle_typed_messaging(state, mail, args, mcp_session_id, direct_local_owner)
        }
        _ => serde_json::json!({"error":"Action requires the agent transport dispatcher"}),
    }
}

/// The phone retries one acceptance identity across replies and the existing FIFO.
/// Reserve before starting work; a dropped HTTP receiver does not cancel the write
/// or lose its receipt. Rejections before a write release the identity for retry.
pub(super) async fn submit_phone_reply(
    state: &Arc<AppState>,
    session_id: String,
    body: super::SubmitAgentReplyRequest,
) -> serde_json::Value {
    let Some(key) = body.idempotency_key.clone() else {
        if body.composer_action.is_some() {
            return composer_operation(state, session_id, body).await;
        }
        return submit_session(
            state,
            session_id,
            body.input,
            body.timeout_ms,
            PtyDescriptionUpdate::Unchanged,
            true,
        )
        .await;
    };
    if key.is_empty() || key.len() > 128 {
        return serde_json::json!({"submitted":false,"error":"Invalid idempotency key"});
    }
    if !state.session_maps.sessions.contains_key(&session_id) {
        return serde_json::json!({"submitted":false,"retry_safe":true,"reason":"session_not_found"});
    }
    {
        let mut keys = state
            .recent_queue_keys
            .entry(session_id.clone())
            .or_default();
        if let Some(recent) = keys.iter().find(|recent| recent.key == key) {
            return recent.reply.clone().unwrap_or_else(|| {
                serde_json::json!({
                    "status":"accepted", "submitted":true, "acknowledged":false,
                    "retry_safe":false, "reason":"previously_accepted"
                })
            });
        }
        if keys.len() == 128 {
            keys.pop_front();
        }
        keys.push_back(crate::state::CommandAcceptance {
            key: key.clone(),
            reply: Some(serde_json::json!({
                "status":"pending", "submitted":false, "acknowledged":false,
                "retry_safe":false, "reason":"request_in_flight",
                "detail":"The previous send is still being checked. Retry with the same draft."
            })),
        });
    }
    let state = Arc::clone(state);
    // Own the receipt independently of the HTTP connection's lifetime.
    let worker = tokio::spawn(async move {
        let result = if body.composer_action.is_some() {
            composer_operation(&state, session_id.clone(), body).await
        } else {
            submit_session(
                &state,
                session_id.clone(),
                body.input,
                body.timeout_ms,
                PtyDescriptionUpdate::Unchanged,
                true,
            )
            .await
        };
        if let Some(mut keys) = state.recent_queue_keys.get_mut(&session_id) {
            if result["submitted"] == true || result["retry_safe"] == false {
                if let Some(recent) = keys.iter_mut().find(|recent| recent.key == key) {
                    recent.reply = Some(result.clone());
                }
            } else {
                keys.retain(|recent| recent.key != key);
            }
        }
        state
            .recent_queue_keys
            .remove_if(&session_id, |_, keys| keys.is_empty());
        result
    });
    match worker.await {
        Ok(result) => result,
        Err(error) => {
            serde_json::json!({"submitted":false,"retry_safe":false,"detail":error.to_string()})
        }
    }
}

// One transaction covers revision comparison, replacement and the submission claim.
async fn composer_operation(
    state: &Arc<AppState>,
    id: String,
    body: super::SubmitAgentReplyRequest,
) -> serde_json::Value {
    let worker_state = Arc::clone(state);
    let begin = tokio::task::spawn_blocking(move || {
        let state = worker_state;
        let transaction = state.input_transaction(&id);
        let _input = transaction.lock();
        let snapshot = state.composer_snapshot(&id);
        let response = |reason: &str| BeginSubmission::Response(serde_json::json!({
            "submitted":false,"retry_safe":true,"reason":reason,"composer":snapshot,
            "detail":"The host composer changed or is unknown after navigation. Your phone draft was kept; submit or clear the native composer before retrying."
        }));
        if !state.session_maps.sessions.contains_key(&id) { return response("session_not_found"); }
        let action = body.composer_action.as_deref().unwrap_or("snapshot");
        if state.session_maps.session_states.get(&id).is_none_or(|session| session.agent_type.is_none()) { return response("not_agent_session"); }
        if action == "snapshot" { return BeginSubmission::Response(serde_json::json!({"accepted":true,"composer":snapshot})); }
        if !matches!(action, "replace" | "queue" | "reply") { return response("invalid_composer_action"); }
        if action != "replace" && body.input.is_empty() { return response("empty_input"); }
        if snapshot["known"] != true { return response("composer_unknown"); }
        if snapshot["revision"].as_u64() != body.expected_revision { return response("composer_changed"); }
        if crate::pty::dialog_answer::typed_reply_would_select(&state, &id) {
            return if action == "reply" { begin_session_submit(&state, &id, &body.input, body.timeout_ms, true) }
                else { response("selection_required") };
        }
        // The phone may still show the declared question after its owner starts work.
        // Reuse the user queue for that reply; a native dialog still owns its keys.
        let queue_reply = action == "reply"
            && state.session_maps.shell_states.get(&id).is_some_and(|shell| shell.load(std::sync::atomic::Ordering::Relaxed) == crate::pty::SHELL_BUSY)
            && state.session_maps.session_states.get(&id).is_some_and(|session| session.declared_question.is_some() && !session.awaiting_input && session.choice_prompt.is_none());
        let text = snapshot["text"].as_str().unwrap_or("");
        if queue_reply && !text.is_empty() { return response("partial_composer"); }
        let action = if queue_reply { "queue" } else { action };
        let written = if action == "replace" {
            // Clear and text are distinct writes for raw-mode editors, inside one transaction.
            super::session::write_pty_input(&state, &id, "\x15").and_then(|_| {
                std::thread::sleep(crate::pty::injection_clear_gap());
                let payload = if body.input.contains('\n') { format!("\x1b[200~{}\x1b[201~", body.input) } else { body.input.clone() };
                super::session::write_pty_input(&state, &id, &payload)
            })
        } else if !text.is_empty() { super::session::write_pty_input(&state, &id, "\x15") } else { Ok(()) };
        if let Err(detail) = written { return BeginSubmission::Response(serde_json::json!({"submitted":false,"retry_safe":false,"detail":detail})); }
        if action == "reply" { return begin_session_submit(&state, &id, &body.input, body.timeout_ms, true); }
        if action == "queue" {
            let enqueue = if queue_reply { crate::pty::enqueue_declared_reply } else { crate::pty::enqueue_user_command };
            return BeginSubmission::Response(match enqueue(&state, &id, &body.input, None) {
                Ok(queued) => {
                    if queued.accepted {
                        state.session_maps.composer_revisions.entry(id.clone()).or_insert((0, true)).0 += 1;
                    }
                    serde_json::json!({"status":if queued.typed {"submitted"} else {"queued"},"submitted":true,"accepted":queued.accepted,"typed":queued.typed,"acknowledged":false,"queued":queued.queued,"composer":state.composer_snapshot(&id)})
                },
                Err(detail) => serde_json::json!({"submitted":false,"retry_safe":true,"detail":detail,"composer":state.composer_snapshot(&id)})
            });
        }
        BeginSubmission::Response(serde_json::json!({"accepted":true,"composer":state.composer_snapshot(&id)}))
    }).await.unwrap_or_else(|error| BeginSubmission::Response(
        serde_json::json!({"submitted":false,"retry_safe":false,"detail":error.to_string()})
    ));
    finish_session_submit(state, begin, PtyDescriptionUpdate::Unchanged).await
}
