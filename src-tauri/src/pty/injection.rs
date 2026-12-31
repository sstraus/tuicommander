use super::*;

/// One guarded retry transaction shared by MCP, HTTP and desktop IPC.
pub(crate) fn force_retry_provider_recovery(
    state: &AppState,
    session_id: &str,
) -> Result<(), String> {
    let transaction = state.input_transaction(session_id);
    let _input = transaction.lock();
    let recovering = state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| {
            session.agent_type.as_deref() == Some("ego") && session.provider_recovery.is_some()
        });
    if !recovering {
        return Err("Session is not an ego terminal in provider recovery".into());
    }
    if state
        .session_maps
        .input_buffers
        .get(session_id)
        .is_some_and(|buffer| !buffer.lock().content().is_empty())
    {
        return Err("Session composer is not empty".into());
    }
    write_agent_command_to_pty(state, session_id, "/retry")
}

pub(super) struct ParentLifecycleDispatch {
    pub(super) parent_id: String,
    pub(super) message_id: String,
    message_timestamp: u64,
    pub(super) framed: String,
    child: crate::state::NoticeChild,
}

/// Render one lifecycle payload as a single human-facing line, without the
/// `[TUIC] ` marker so it also composes into a multi-event summary.
///
/// Shared by the direct framed delivery and the orchestrator summary notice:
/// the two describe the same events from different sources (the payload being
/// enqueued vs. the copy read back out of the inbox) and must never word them
/// differently.
///
/// The result is injected into an agent's composer, so it MUST stay one short
/// line — a multi-line paste submits itself halfway through.
pub(super) fn describe_lifecycle_payload(
    child_session: &str,
    payload: &serde_json::Value,
) -> String {
    let child = short_session(child_session);
    if payload.get("type").and_then(|t| t.as_str()) == Some("capability_denied") {
        let call = [payload["tool"].as_str(), payload["action"].as_str()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        return format!(
            "child agent {child} was refused {call}: it lacks the {} capability",
            payload["capability"].as_str().unwrap_or("required"),
        );
    }
    if payload["type"] == "child_question" {
        let question = payload["question"]
            .as_str()
            .unwrap_or("Inspect the child terminal")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        return format!(
            "child agent {child} asks: {question} — read the child_question mail; keep this attempt open"
        );
    }
    if payload.get("type").and_then(|t| t.as_str()) == Some("child_report") {
        if payload["state"] == "recovering" && payload["recovery"] == "continuing" {
            return format!(
                "child agent {child} has been in provider recovery for five minutes; retries continue — read the child_report mail for the start and provider error"
            );
        }
        if payload["recovery"] == "reprompt" {
            return format!(
                "child agent {child} stopped without a report ({}); TUIC took one automatic reprompt, and reports a second stop",
                payload["state"].as_str().unwrap_or("stopped"),
            );
        }
        if payload["state"] == "not_started" {
            return format!(
                "child agent {child} started no turn for its last typed input; TUIC does not type it again, so check the child"
            );
        }
        return format!(
            "child agent {child} stopped without a RESULT or BLOCKED report ({}) — read the child_report mail",
            payload["state"].as_str().unwrap_or("stopped"),
        );
    }
    if payload.get("type").and_then(|t| t.as_str()) == Some("delivery_failed") {
        return format!(
            "child agent {child} started no turn for your mail ({}); the mail stays in its inbox",
            payload["reason"].as_str().unwrap_or("no_turn_started"),
        );
    }
    if payload.get("type").and_then(|t| t.as_str()) == Some("prompt_delivered") {
        return format!("child agent {child} has taken its initial prompt after all");
    }
    if payload.get("type").and_then(|t| t.as_str()) == Some("prompt_unconfirmed") {
        return format!(
            "child agent {child} had its initial prompt typed, but the submission was not confirmed; it is not retyped, so check the child before re-delivering"
        );
    }
    if payload.get("type").and_then(|t| t.as_str()) == Some("prompt_delivery_failed") {
        return match payload.get("reason").and_then(|r| r.as_str()) {
            Some("startup_dialog") => format!(
                "child agent {child} is stalled on a startup dialog; its prompt is queued and will be typed once it is answered"
            ),
            _ => format!(
                "child agent {child} has not taken its initial prompt yet; it stays queued for the child's next ready window"
            ),
        };
    }
    if payload["type"] == "state_change" && payload["state"] == "error" {
        let flat = payload["error"]
            .as_str()
            .unwrap_or("no message")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let message = if flat.chars().count() > 200 {
            format!("{}…", flat.chars().take(200).collect::<String>())
        } else {
            flat
        };
        return format!("child agent {child} ended its turn with an error: {message}");
    }
    let state_desc = payload
        .get("state")
        .and_then(|s| s.as_str())
        .unwrap_or("changed");
    let prompt_excerpt = payload
        .get("prompt")
        .and_then(|p| p.as_str())
        .map(|p| {
            let flat = p.split_whitespace().collect::<Vec<_>>().join(" ");
            if flat.chars().count() > 120 {
                format!("{}…", flat.chars().take(120).collect::<String>())
            } else {
                flat
            }
        })
        .filter(|p| !p.is_empty());
    match (
        payload.get("exit_code").and_then(|c| c.as_i64()),
        prompt_excerpt,
    ) {
        (Some(code), _) => format!("child agent {child} {state_desc} (exit {code})"),
        (None, Some(prompt)) => format!(
            "child agent {child} is now {state_desc} — answer it with session action=input: {prompt}"
        ),
        (None, None) => format!("child agent {child} is now {state_desc}"),
    }
}

/// The parent notice for a turn that ended without a completion declaration.
/// A refused turn (OSC 7770 `state=error`) ends on the same edge as an idle
/// one: report it as error with the agent's message, never as idle.
pub(super) fn turn_end_payload(state: &AppState, session_id: &str) -> serde_json::Value {
    let refusal = state
        .session_maps
        .session_states
        .get(session_id)
        .filter(|session| session.agent_error)
        .map(|session| session.last_error.clone());
    match refusal {
        Some(error) => serde_json::json!({
            "type": "state_change",
            "state": "error",
            "session_id": session_id,
            "error": error,
        }),
        None => serde_json::json!({
            "type": "state_change",
            "state": "idle",
            "session_id": session_id,
        }),
    }
}

/// Raw state edges stay in the inbox when a stop/question report owns their
/// notice. The automatic retry of a refused turn stays there too: only the
/// refusal that ends the task is typed. Select from the recorded edge, not the
/// child's later task status.
fn is_parent_notice(payload: &serde_json::Value) -> bool {
    match (payload["type"].as_str(), payload["state"].as_str()) {
        (
            Some("state_change"),
            Some("idle" | "completed" | "awaiting_input" | "recovering" | "recovery-ended"),
        ) => false,
        (Some("state_change"), Some("error")) => payload["obligation_open"] != true,
        (Some("state_change"), Some("exited")) => {
            payload["exit_reason"] != "idle_close" && payload["dead_report"] != true
        }
        (Some("child_report"), Some("error")) => payload["recovery"] != "retry",
        _ => true,
    }
}

/// Store lifecycle mail without taking the parent's PTY lifecycle lock.
/// Turn-end paths call this while holding the child's SilenceState transaction.
pub(super) fn enqueue_state_change_to_parent(
    state: &AppState,
    session_id: &str,
    payload: serde_json::Value,
) -> Option<ParentLifecycleDispatch> {
    let parent_id = state
        .session_maps
        .session_parent
        .get(session_id)
        .map(|e| e.value().clone())?;
    enqueue_state_change(state, parent_id, session_id, payload)
}

/// For a caller that holds the parent itself: a suspended child has no parent link.
pub(super) fn enqueue_state_change(
    state: &AppState,
    parent_id: String,
    session_id: &str,
    mut payload: serde_json::Value,
) -> Option<ParentLifecycleDispatch> {
    if parent_id == session_id {
        return None;
    }
    if payload["type"] == "state_change" && payload["state"] == "error" {
        let peer = crate::mcp_http::session::live_tuic_sessions_by_pty(state)
            .remove(session_id)
            .unwrap_or_else(|| session_id.into());
        payload["obligation_open"] = crate::agent_health::obligation_open(state, &peer).into();
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let msg = crate::state::AgentMessage {
        id: format!("tuic-auto-{}-{}", session_id, uuid::Uuid::new_v4()),
        from_tuic_session: session_id.to_string(),
        from_name: "tuic".to_string(),
        content: serde_json::to_string(&payload).unwrap_or_default(),
        timestamp: now_ms,
        report: None,
        delivered_via_channel: false,
    };
    let message_id = msg.id.clone();
    // DEFERRED (2026-08-05) — this push does not take PEER_IDENTITY_BIND_LOCK, so a
    // lifecycle notice resolved against a parent that is being retired
    // (retire_repaired_phantom_identity) can still land in a drained inbox. The
    // peer-to-peer `send` path was serialized against the retire in story 546-33cb;
    // this one needs the resolution of `parent_id` and the push to share that guard
    // too. Left out of that story's scope deliberately — it needs its own repro,
    // since the parent id here comes from session_parent rather than a caller.
    let message_timestamp = state.push_agent_inbox(&parent_id, msg);
    if !is_parent_notice(&payload) {
        return None;
    }
    let framed = format!(
        "[TUIC] {}",
        describe_lifecycle_payload(session_id, &payload)
    );
    let dispatch = ParentLifecycleDispatch {
        parent_id: parent_id.clone(),
        message_id: message_id.clone(),
        message_timestamp,
        framed,
        child: crate::state::NoticeChild {
            session: session_id.to_string(),
            ends: matches!(
                payload["state"].as_str(),
                Some("closed" | "exited" | "dead")
            ),
            question: (payload["type"] == "child_question")
                .then(|| payload["question_id"].as_str().map(str::to_owned))
                .flatten(),
        },
    };
    // Role selection and ownership are deliberately deferred together until
    // after the child lifecycle lock is released. Splitting those decisions
    // allowed a concurrent orchestrator-role removal to create a generic wake
    // and an ordinary payload delivery for the same buffered notification.
    Some(dispatch)
}

/// Wake/dispatch only after the child lifecycle lock has been released. This
/// may acquire the parent's SilenceState lock through terminal delivery.
pub(super) fn dispatch_parent_lifecycle(state: &AppState, dispatch: ParentLifecycleDispatch) {
    if route_registered_orchestrator_mail(
        state,
        &dispatch.parent_id,
        &dispatch.message_id,
        dispatch.message_timestamp,
    )
    .is_some()
    {
        return;
    }
    let live_pty = state.live_pty_for_peer(&dispatch.parent_id);
    if state.assign_agent_delivery(
        &dispatch.parent_id,
        &dispatch.message_id,
        live_pty.is_some(),
    ) != crate::state::AgentDeliveryAssignment::Terminal
    {
        return;
    }
    // The identity may differ from its PTY key (respawned or resumed tab).
    let target = live_pty.as_deref().unwrap_or(&dispatch.parent_id);
    let outcome = deliver_entry_to_managed_pty(
        state,
        target,
        crate::state::PendingInjection::child_notice(dispatch.framed, dispatch.child),
    );
    settle_terminal_delivery(state, &dispatch.parent_id, &dispatch.message_id, outcome);
}

/// Push a state_change message and wake the parent when no child lifecycle
/// transaction is active (for example, process exit and direct test helpers).
pub(crate) fn push_state_change_to_parent(
    state: &Arc<AppState>,
    session_id: &str,
    payload: serde_json::Value,
) {
    if let Some(dispatch) = enqueue_state_change_to_parent(state, session_id, payload) {
        // The inbox push above already happened on this thread — that is the
        // authoritative copy an `agent wait` can observe. Only the terminal wake
        // is deferred, because it is the part that sleeps the Ctrl-U gap, and
        // both live producers here are tokio workers (the session-state
        // accumulator and the reader thread's exit path).
        let state = Arc::clone(state);
        spawn_injection_job(move || dispatch_parent_lifecycle(&state, dispatch));
    }
}

/// Nudge one stalled worker through its terminal. Never stops the PTY: only an
/// explicit parent decision does (story 2748).
pub(crate) fn nudge_stalled_pty(state: &Arc<AppState>, session_id: &str, delay: u64) {
    let minutes = delay / 60_000;
    nudge_pty(
        state,
        session_id,
        format!(
            "[TUIC] No output or report for {minutes} min. Send your parent a progress, BLOCKED or RESULT report."
        ),
    );
}

/// Type one TUIC notice into a worker's terminal when the composer is free
/// (queued until then). The line is the whole notice: an inbox copy would stay
/// unread and hold a finished child open (story 3770).
pub(crate) fn nudge_pty(state: &Arc<AppState>, session_id: &str, framed: String) {
    let state = Arc::clone(state);
    let session_id = session_id.to_string();
    spawn_injection_job(move || {
        deliver_notice_to_managed_pty(&state, &session_id, &framed);
    });
}

/// Emit the single exceptional-path notification for an initial prompt that has
/// not reached the child's composer yet.
///
/// The prompt is deliberately NOT dropped. A child that stalls on a startup
/// dialog ("Do you trust the contents of this directory?") is not a child whose
/// task is void — once the dialog is answered it reaches a ready prompt and the
/// queued entry is typed. Removing the marker here (as this used to) reported
/// the failure *and* silently discarded the work, so nothing retried and the
/// child sat idle as if it had been spawned with nothing to do.
///
/// `notified` keeps the watchdog one-shot without that loss, and the payload
/// carries both the detected cause and the prompt itself so a parent that
/// prefers to re-deliver by hand has the text.
pub(crate) fn notify_initial_prompt_timeout_if_pending(
    state: &Arc<AppState>,
    session_id: &str,
) -> bool {
    let prompt = {
        let Some(mut pending) = state.pending_initial_prompts.get_mut(session_id) else {
            return false;
        };
        if pending.notified {
            return false;
        }
        pending.notified = true;
        pending.prompt.clone()
    };
    let Some(parent_id) = state
        .session_maps
        .session_parent
        .get(session_id)
        .map(|entry| entry.value().clone())
    else {
        tracing::warn!(session = %session_id, "Initial prompt delivery timed out without a registered parent");
        return false;
    };
    let now_ms = now_epoch_ms();
    // Dialog detection, rather than reporting every stall as a bare timeout: a
    // confident question is the one cause the server can name, and it is the
    // one that resolves by itself the moment a human answers it.
    let reason = if blocked_on_confident_question(state, session_id) {
        "startup_dialog"
    } else {
        "timeout"
    };
    let payload = serde_json::json!({
        "type": "prompt_delivery_failed",
        "reason": reason,
        "session_id": session_id,
        // The prompt is still queued for the child's next ready window; a parent
        // that wants to re-deliver it itself does not have to have kept a copy.
        "retrying": true,
        "prompt": prompt,
    });
    let message_id = format!("tuic-auto-prompt-{session_id}-{now_ms}");
    let message_timestamp = state.push_agent_inbox(
        &parent_id,
        crate::state::AgentMessage {
            id: message_id.clone(),
            from_tuic_session: session_id.to_string(),
            from_name: "tuic".to_string(),
            content: serde_json::to_string(&payload).unwrap_or_default(),
            timestamp: now_ms,
            report: None,
            delivered_via_channel: false,
        },
    );
    if route_registered_orchestrator_mail(state, &parent_id, &message_id, message_timestamp)
        .is_some()
    {
        return true;
    }
    let live_pty = state.live_pty_for_peer(&parent_id);
    if state.assign_agent_delivery(&parent_id, &message_id, live_pty.is_some())
        != crate::state::AgentDeliveryAssignment::Terminal
    {
        return true;
    }
    let target_pty = live_pty.unwrap_or_else(|| parent_id.clone());
    // Fired from a tokio watchdog task, so the wake goes to the injection worker.
    let framed = format!(
        "[TUIC] {}",
        describe_lifecycle_payload(session_id, &payload)
    );
    let state = Arc::clone(state);
    spawn_injection_job(move || {
        let outcome = deliver_notice_to_managed_pty(&state, &target_pty, &framed);
        settle_terminal_delivery(&state, &parent_id, &message_id, outcome);
    });
    true
}

/// Tell the parent that a prompt it was warned about has now been typed.
///
/// Only emitted after a `prompt_delivery_failed` notice for the same child: an
/// orchestrator that was told the task never landed must not be left believing
/// that. Silence would be the worse of the two lies, because the only recovery
/// it leaves is re-delivering a prompt that is already running.
/// Correct an earlier `prompt_delivery_failed` (`retrying: true`) once the prompt
/// was typed but the screen did not confirm the submission: it will not be typed
/// again, so a parent must check the child before re-delivering it.
fn notify_initial_prompt_unconfirmed(state: &AppState, session_id: &str) {
    if let Some(dispatch) = enqueue_state_change_to_parent(
        state,
        session_id,
        serde_json::json!({
            "type": "prompt_unconfirmed",
            "session_id": session_id,
            "retrying": false,
        }),
    ) {
        dispatch_parent_lifecycle(state, dispatch);
    }
}

fn notify_initial_prompt_delivered(state: &AppState, session_id: &str) {
    if let Some(dispatch) = enqueue_state_change_to_parent(
        state,
        session_id,
        serde_json::json!({
            "type": "prompt_delivered",
            "session_id": session_id,
        }),
    ) {
        dispatch_parent_lifecycle(state, dispatch);
    }
}

/// First 8 chars of a session UUID, for compact human-facing labels.
fn short_session(session_id: &str) -> &str {
    session_id.get(..8).unwrap_or(session_id)
}

/// Whether a framed peer message should be typed into `session_id` right now
/// rather than queued. True only for an agent session that is idle and not
/// blocked on a *confident* user-facing question — writing into a busy Ink TUI
/// can corrupt its render, and writing into a plain shell would execute the
/// message as a command.
///
/// The gate is `question_confident`, NOT `awaiting_input`: agents that idle at
/// a ready prompt (codex) sit permanently at `awaiting_input=true` via the
/// low-confidence silence heuristic, which would starve delivery forever
/// (story 091). Confident questions (Ink footer, cliclack `◆ …?`, "Action
/// Required" titles) still block injection so a peer message never answers a
/// real approval prompt.
pub(super) fn idle_is_confirmed(state: &AppState, session_id: &str) -> bool {
    if codex_start_is_unreported(state, session_id)
        || super::first_turn::dialog_holds_prompt(state, session_id)
    {
        return false;
    }
    let confirmed = state
        .session_maps
        .silence_states
        .get(session_id)
        .map(|sl| sl.lock().idle_confirmed())
        .unwrap_or(false);
    if confirmed {
        return true;
    }
    let agent_type = state
        .session_maps
        .session_states
        .get(session_id)
        .and_then(|s| s.agent_type.clone());
    // Preserve legacy behavior for agents without a verified ready-screen
    // adapter. Hook-enabled variants become confirmed via explicit Stop; the
    // remaining heuristics cannot yet provide a stronger proof.
    !has_ready_screen_adapter(agent_type.as_deref())
}

/// Whether an agent owns this session's composer. Injection is agent-only: in a
/// plain shell the idle atom says nothing about what holds stdin, so typed text
/// would reach whatever program is running rather than the shell.
const CODEX_AUTOMATIC_PENDING: &str = "codex_verified_thread_unavailable";

pub(crate) fn is_codex_session(state: &AppState, session_id: &str) -> bool {
    state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.agent_type.as_deref() == Some("codex"))
}

/// A spawned Codex draws its composer before it reads input: one capture shows
/// the composer 11.5 s before `OSC 7501 state=idle`, its first state report
/// (`codex-0.169-stop-hook-continuation-3160.tcap`). While the first prompt of a
/// version that reports waits, only a report proves readiness. The delivery
/// warning of the watchdog (`notified`) ends the wait if the report never comes.
fn codex_start_is_unreported(state: &AppState, session_id: &str) -> bool {
    let waiting = state
        .pending_initial_prompts
        .get(session_id)
        .is_some_and(|pending| !pending.notified);
    waiting && codex_has_not_reported(state, session_id)
}

/// Whether a Codex that reports its state has sent no report yet.
pub(super) fn codex_has_not_reported(state: &AppState, session_id: &str) -> bool {
    is_codex_session(state, session_id)
        && state
            .session_maps
            .silence_states
            .get(session_id)
            .is_some_and(|silence| !silence.lock().native_state_received())
        && state
            .grid
            .vt_log_buffers
            .get(session_id)
            .is_some_and(|vt| vt.lock().with_screen_rows(codex_banner_reports_start))
}

/// Whether the start banner names a Codex that reports its state. The captures of
/// 0.156.1 to 0.162.1 hold no `OSC 7501` report; those of 0.163.0 and later do. A
/// Codex without a report or a readable banner keeps the ready composer as proof.
pub(super) fn codex_banner_reports_start(rows: &[String]) -> bool {
    const FIRST_REPORTING: semver::Version = semver::Version::new(0, 163, 0);
    rows.iter()
        .filter_map(|row| row.split_once("OpenAI Codex (v")?.1.split_once(')'))
        .filter_map(|(version, _)| semver::Version::parse(version).ok())
        .any(|version| version >= FIRST_REPORTING)
}

/// The inbox owns notices; the existing queue and runner receipt own completions.
/// Neither is permission to type into an unverified Codex composer.
fn is_codex_automatic_entry(codex: bool, entry: &crate::state::PendingInjection) -> bool {
    entry.held_for_codex()
        || (codex
            && (entry.automatic_origin().is_some()
                || matches!(entry, crate::state::PendingInjection::Notice { .. })))
}

fn has_drainable_queued_input(state: &AppState, session_id: &str) -> bool {
    let codex = is_codex_session(state, session_id);
    state
        .pending_injections
        .get(session_id)
        .is_some_and(|queue| {
            queue
                .iter()
                .any(|entry| queued_entry_hold_reason(state, session_id, codex, entry).is_none())
        })
}

fn session_is_agent(state: &AppState, session_id: &str) -> bool {
    state
        .session_maps
        .session_states
        .get(session_id)
        .map(|s| s.agent_type.is_some())
        .unwrap_or(false)
}

/// Whether a confident user-facing question currently owns this composer — the
/// startup trust dialog, an approval prompt, an Ink footer choice. Named
/// separately from `should_inject_now` because the prompt-delivery watchdog
/// reports it as a cause, not merely as a reason to wait.
pub(crate) fn blocked_on_confident_question(state: &AppState, session_id: &str) -> bool {
    state
        .session_maps
        .session_states
        .get(session_id)
        .map(|s| s.question_confident)
        .unwrap_or(false)
}

pub(crate) fn should_inject_now(state: &AppState, session_id: &str) -> bool {
    submission_ready(state, session_id, false, false)
}

fn human_reply_waiting(state: &AppState, session_id: &str) -> bool {
    state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.awaiting_input)
}

/// The agent declared a question with a progress report. It asks for another
/// conversational turn and owns no native keys, so it closes no delivery gate.
fn waiting_on_progress_report(state: &AppState, session_id: &str) -> bool {
    state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.declared_question.is_some())
}

/// Native controls which make an automated submit unsafe. A prose question or
/// a progress-tool wait owns no modal controls; confirmed idle still gates it.
pub(crate) fn agent_submission_prompt_kind(
    state: &AppState,
    session_id: &str,
) -> Option<&'static str> {
    let (confident, choice_kind, ego) =
        state
            .session_maps
            .session_states
            .get(session_id)
            .map(|session| {
                let ego = session.agent_type.as_deref() == Some("ego");
                let kind = session.choice_prompt.as_ref().map(|choice| {
                    if ego && choice.selection_mode.is_none() {
                        "approval"
                    } else {
                        "choice"
                    }
                });
                (session.question_confident, kind, ego)
            })?;
    if choice_kind.is_some() {
        return choice_kind;
    }
    confident.then_some(if ego { "free_text" } else { "question" })
}

/// The agent refused its last turn (OSC 7770 `state=error`): every automated
/// wake would repeat the refusal, so only user input may reach it.
fn agent_refused_turn(state: &AppState, session_id: &str) -> bool {
    state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.agent_error)
}

fn submission_ready(
    state: &AppState,
    session_id: &str,
    human_reply: bool,
    user_command: bool,
) -> bool {
    if !session_is_agent(state, session_id) {
        return false;
    }
    if !human_reply && !user_command && agent_refused_turn(state, session_id) {
        return false;
    }
    if state
        .session_maps
        .session_states
        .get(session_id)
        .is_none_or(|session| {
            session.spawn_root_role == crate::state::SpawnRootRole::Unknown
                || session.foreground_input_blocked
        })
    {
        return false;
    }
    let idle = state
        .session_maps
        .shell_states
        .get(session_id)
        .map(|a| a.load(std::sync::atomic::Ordering::Relaxed) == SHELL_IDLE)
        .unwrap_or(false);
    let blocked_on_question = state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.choice_prompt.is_some() || session.question_confident)
        || super::startup_dialog::managed_answer_in_progress(state, session_id)
        || super::first_turn::screen_refuses_input(state, session_id);
    // A native question may keep its shell BUSY. Human answers are not idle
    // work: the awaiting flag itself grants this one explicit input path.
    let answering_question = human_reply && human_reply_waiting(state, session_id);
    (answering_question || (idle && idle_is_confirmed(state, session_id)))
        && !state
            .session_maps
            .silence_states
            .get(session_id)
            .is_some_and(|silence| silence.lock().injection_delivery_uncertain)
        && (human_reply || !blocked_on_question)
        && !opencode_dialog_is_open(state, session_id)
        && !has_partial_user_input(state, session_id)
}

/// True while the user has characters sitting in the composer. Injecting then
/// would splice our text into what they are typing.
pub(crate) fn has_partial_user_input(state: &AppState, session_id: &str) -> bool {
    let tracked_draft = state
        .session_maps
        .input_buffers
        .get(session_id)
        .is_some_and(|buffer| !buffer.lock().is_empty());
    if !tracked_draft {
        return false;
    }
    let observed_input = state
        .session_maps
        .silence_states
        .get(session_id)
        .and_then(|silence| silence.lock().last_input_at);
    if ego_has_fresh_empty_composer(state, session_id)
        && let Some(buffer) = state.session_maps.input_buffers.get(session_id)
    {
        let mut buffer = buffer.lock();
        // Raw writers stamp before feeding this editor. If one started since
        // the screen check, retain its edit; if it starts after this check, its
        // feed follows this reset under the same editor mutex.
        let current_input = state
            .session_maps
            .silence_states
            .get(session_id)
            .and_then(|silence| silence.lock().last_input_at);
        if current_input == observed_input {
            *buffer = InputLineBuffer::new();
        }
        return !buffer.is_empty();
    }
    true
}

/// The write-side editor cannot observe text discarded by an agent. Only ego's
/// native adapter proves an empty composer (including wrapped-draft rejection).
/// Reconcile the tracked editor only while its input stamp is unchanged, so
/// bookkeeping for the next accepted command cannot inherit discarded text.
/// Re-derive the answer at the post-CAS claim check as well.
fn ego_has_fresh_empty_composer(state: &AppState, session_id: &str) -> bool {
    if !state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| {
            session.agent_type.as_deref() == Some("ego") && session.choice_prompt.is_none()
        })
    {
        return false;
    }
    let Some(input_age_ms) = state
        .session_maps
        .last_input_ms
        .get(session_id)
        .map(|last| now_epoch_ms().saturating_sub(last.load(Ordering::Acquire)))
    else {
        return false;
    };
    let Some(output_age) = state
        .session_maps
        .silence_states
        .get(session_id)
        .map(|silence| silence.lock().last_chunk_at.elapsed())
    else {
        return false;
    };
    // Strict ordering fails closed for same-millisecond writes/repaints. Require
    // the repaint itself to settle, not merely silence over a pre-input screen.
    if output_age < AGENT_READY_CONFIRM || input_age_ms <= output_age.as_millis() as u64 {
        return false;
    }
    let Some(input_at) = state
        .session_maps
        .silence_states
        .get(session_id)
        .and_then(|silence| silence.lock().last_input_at)
    else {
        return false;
    };
    state.grid.vt_log_buffers.get(session_id).is_some_and(|vt| {
        let vt = vt.lock();
        // Epoch ages and repaired idle clocks can only delay recovery. Only
        // a child-painted composer row after input authorizes it.
        vt.last_composer_paint_at()
            .is_some_and(|output_at| output_at > input_at)
            && vt.with_screen_rows(|rows| {
                detect_agent_screen_activity_at(Some("ego"), rows, Some(vt.grid_columns()))
                    == AgentScreenActivity::Ready
            })
    })
}

/// Reserve an idle agent composer for one injected command.
///
/// `should_inject_now` is only a snapshot. The agent may become busy between
/// that read and the PTY write, so the final IDLE→BUSY transition must be an
/// atomic compare-exchange. A lost race leaves the message queued instead of
/// typing it into an active composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct InjectionClaim {
    pub(super) token: u64,
    /// The claim moved the atom IDLE→BUSY. A mid-turn voice claim
    /// (`claim_composer_for_human_input`) did not, so its rollback must not hand a
    /// working agent an idle edge it never had.
    took_idle: bool,
}

pub(super) fn claim_idle_for_injection(
    state: &AppState,
    session_id: &str,
) -> Option<InjectionClaim> {
    claim_idle_for_submission(state, session_id, false, false)
}

fn claim_idle_for_submission(
    state: &AppState,
    session_id: &str,
    human_reply: bool,
    user_command: bool,
) -> Option<InjectionClaim> {
    if state.session_maps.steering_sessions.contains(session_id) {
        return None;
    }
    claim_ready_composer(state, session_id, human_reply, user_command)
}

fn claim_ready_composer(
    state: &AppState,
    session_id: &str,
    human_reply: bool,
    user_command: bool,
) -> Option<InjectionClaim> {
    if !submission_ready(state, session_id, human_reply, user_command) {
        return None;
    }
    if human_reply && human_reply_waiting(state, session_id) {
        return claim_composer_for_human_input(state, session_id);
    }
    let prior_idle_confirmed = state
        .session_maps
        .silence_states
        .get(session_id)
        .map(|silence| silence.lock().idle_confirmed())
        .unwrap_or(false);
    if !try_shell_transition(state, session_id, SHELL_IDLE, SHELL_BUSY, true) {
        return None;
    }
    finish_idle_claim(state, session_id, prior_idle_confirmed)
}

/// The half of an idle claim after IDLE→BUSY is ours.
fn finish_idle_claim(
    state: &AppState,
    session_id: &str,
    prior_idle_confirmed: bool,
) -> Option<InjectionClaim> {
    // The composer is re-read after the atom is ours: `should_inject_now` was a
    // snapshot, and the user can start typing in between. Revert before the
    // claim exists so no spurious busy/idle pair reaches the UI.
    if has_partial_user_input(state, session_id) {
        try_shell_transition(state, session_id, SHELL_BUSY, SHELL_IDLE, true);
        return None;
    }
    let token = state
        .session_maps
        .silence_states
        .get(session_id)
        .map(|silence| silence.lock().begin_injection_claim(prior_idle_confirmed))
        .unwrap_or(0);
    emit_shell_state(state, session_id, "busy");
    Some(InjectionClaim {
        token,
        took_idle: true,
    })
}

/// Reserve an agent's composer for explicit human input, busy or not.
///
/// An idle agent is claimed exactly as the queue claims it, minus the
/// confirmed-idle requirement. A working agent keeps its BUSY atom — it is
/// working — so the claim token alone orders writers: it is refused while
/// another claim is live or an earlier write is uncertain.
///
/// DEFERRED (2026-09-23) — the idle path above does not check for a live
/// mid-turn claim, so if the agent goes idle during a mid-turn voice write, a
/// queue flush can claim IDLE→BUSY and type its entry in the same few ms. The
/// writer mutex keeps the bytes unspliced; only the order of the two
/// submissions can swap. Byte serialization does not guarantee submission
/// ordering; that remains a separate claim-lifecycle limitation.
fn claim_composer_for_human_input(state: &AppState, session_id: &str) -> Option<InjectionClaim> {
    let prior_idle_confirmed = state
        .session_maps
        .silence_states
        .get(session_id)
        .map(|silence| silence.lock().idle_confirmed())
        .unwrap_or(false);
    if try_shell_transition(state, session_id, SHELL_IDLE, SHELL_BUSY, true) {
        return finish_idle_claim(state, session_id, prior_idle_confirmed);
    }
    let busy = state
        .session_maps
        .shell_states
        .get(session_id)
        .is_some_and(|atom| atom.load(std::sync::atomic::Ordering::Acquire) == SHELL_BUSY);
    if !busy {
        return None;
    }
    let token = state
        .session_maps
        .silence_states
        .get(session_id)?
        .lock()
        .begin_mid_turn_injection_claim()?;
    let claim = InjectionClaim {
        token,
        took_idle: false,
    };
    if has_partial_user_input(state, session_id) {
        rollback_injection_claim(state, session_id, claim);
        return None;
    }
    Some(claim)
}

pub(super) fn rollback_injection_claim(
    state: &AppState,
    session_id: &str,
    claim: InjectionClaim,
) -> bool {
    if !claim.took_idle {
        if let Some(silence) = state.session_maps.silence_states.get(session_id) {
            silence.lock().release_injection_claim(claim.token);
        }
        return false;
    }
    let owns_claim = state
        .session_maps
        .silence_states
        .get(session_id)
        .and_then(|silence| silence.lock().rollback_injection_claim(claim.token))
        .is_some();
    if !owns_claim {
        return false;
    }
    if try_shell_transition(state, session_id, SHELL_BUSY, SHELL_IDLE, true) {
        emit_shell_state(state, session_id, "idle");
        true
    } else {
        false
    }
}

pub(super) fn mark_injection_uncertain(state: &AppState, session_id: &str, claim: InjectionClaim) {
    if let Some(silence) = state.session_maps.silence_states.get(session_id) {
        silence.lock().mark_injection_uncertain(claim.token);
    }
}

pub(super) fn mark_orchestrator_notice_uncertain(
    state: &AppState,
    session_id: &str,
    claim: InjectionClaim,
) {
    if let Some(silence) = state.session_maps.silence_states.get(session_id) {
        silence
            .lock()
            .mark_orchestrator_notice_uncertain(claim.token);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AgentSubmissionWrite {
    Complete {
        acknowledgement_offset: u64,
    },
    Rejected {
        reason: &'static str,
        composer_state: &'static str,
        /// What is parked ahead of this submission, for `queued_commands_pending`.
        /// Empty for every other reason.
        pending: Vec<PendingInjectionSummary>,
    },
    Failed(String),
    Uncertain(String),
}

/// One parked entry, as a rejected submission reports it.
///
/// `queued_commands_pending` used to be a bare string against a `queued_commands`
/// count that deliberately excluded server entries, so a caller looking at an
/// empty composer and an empty Compose queue had nothing to act on. The blocker
/// now names itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PendingInjectionSummary {
    pub id: u64,
    pub kind: &'static str,
    /// First line, truncated. Enough to recognise the entry; the full text is on
    /// the Compose queue listing.
    pub preview: String,
}

/// Read-only queue diagnosis for session inventory, including server wake entries.
pub(crate) fn queued_submission_blocker(
    state: &AppState,
    session_id: &str,
) -> Option<&'static str> {
    let codex = is_codex_session(state, session_id);
    let queue = state.pending_injections.get(session_id)?;
    let Some(head) = queue
        .iter()
        .find(|entry| queued_entry_hold_reason(state, session_id, codex, entry).is_none())
    else {
        return queue
            .front()
            .and_then(|entry| queued_entry_hold_reason(state, session_id, codex, entry));
    };
    let user_command = matches!(head, crate::state::PendingInjection::UserCommand { .. });
    drop(queue);
    agent_composer_rejection(state, session_id, false, user_command).map(|(reason, _)| reason)
}

const PENDING_PREVIEW_MAX_CHARS: usize = 80;

fn summarize_pending_injections(
    state: &AppState,
    session_id: &str,
) -> Vec<PendingInjectionSummary> {
    state
        .pending_injections
        .get(session_id)
        .map(|queue| {
            queue
                .iter()
                .map(|entry| PendingInjectionSummary {
                    id: entry.id(),
                    kind: entry.kind(),
                    preview: truncate_chars(
                        entry.text().lines().next().unwrap_or_default(),
                        PENDING_PREVIEW_MAX_CHARS,
                    ),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    format!("{}…", text.chars().take(max).collect::<String>())
}

/// Whether an OpenCode dialog owns the keys. It has no `choice_prompt`, and its Enter
/// confirms the selected option, which starts at `Allow once`: a typed "no" would
/// approve the request. The live screen also covers a question that the TUIC plugin
/// reported, and a dialog that shows no wait because its text is not readable.
pub(super) fn opencode_dialog_is_open(state: &AppState, session_id: &str) -> bool {
    let opencode = state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.agent_type.as_deref() == Some("opencode"));
    opencode
        && state.grid.vt_log_buffers.get(session_id).is_some_and(|vt| {
            crate::output_parser::opencode_dialog_owns_keys(&vt.lock().screen_rows())
        })
}

fn agent_composer_rejection(
    state: &AppState,
    session_id: &str,
    human_reply: bool,
    user_command: bool,
) -> Option<(&'static str, &'static str)> {
    if !state.session_maps.sessions.contains_key(session_id) {
        return Some(("session_not_found", "unknown"));
    }
    if !session_is_agent(state, session_id) {
        return Some(("not_managed_agent", "unknown"));
    }
    if has_partial_user_input(state, session_id) {
        return Some(("partial_composer", "partial"));
    }
    if human_reply && super::dialog_answer::typed_reply_would_select(state, session_id) {
        return Some(("selection_required", "empty"));
    }
    if !human_reply
        && (agent_submission_prompt_kind(state, session_id).is_some()
            || opencode_dialog_is_open(state, session_id))
    {
        return Some(("awaiting_input", "empty"));
    }
    if !human_reply && !user_command && agent_refused_turn(state, session_id) {
        return Some(("agent_error", "empty"));
    }
    if !submission_ready(state, session_id, human_reply, user_command) {
        return Some(("agent_not_ready", "empty"));
    }
    None
}

/// Explain a safe submission refusal without changing delivery or composer state.
pub(crate) fn agent_submission_rejection_detail(
    state: &AppState,
    session_id: &str,
    reason: &str,
) -> String {
    match reason {
        "session_not_found" => "The PTY session is closed or unknown. List sessions and choose a live terminal.".into(),
        "observation_unavailable" => "The PTY output observer is not available, so submission cannot be acknowledged. Wait for session initialization or choose a live terminal.".into(),
        "not_managed_agent" => {
            let foreground = session_leaf_pid(state, session_id)
                .and_then(process_name_from_pid)
                .unwrap_or_else(|| "unknown (process lookup unavailable)".into());
            format!("No supported agent has been detected in this PTY; foreground process: {foreground}. Start a supported agent and wait for backend detection, or launch a custom wrapper through an agent run configuration. TUIC_SESSION identifies the terminal, not an agent.")
        }
        "partial_composer" => "The composer contains unfinished user input. Submit or clear that input before sending another command.".into(),
        "selection_required" => "This question requires an option selection. Open the question and use its answer controls.".into(),
        "awaiting_input" => "An approval or question owns the composer. Have the user answer it, or use an explicit human reply; automated submit must wait.".into(),
        "agent_error" => {
            let error = state.session_maps.session_states.get(session_id)
                .and_then(|session| session.last_error.clone())
                .unwrap_or_else(|| "no message".into());
            format!("The agent refused its last turn ({error}), and an automated submission would repeat it. The user must fix the cause in the terminal; automated input resumes after a submitted user line or a new agent turn.")
        }
        "agent_not_ready" => {
            if state.session_maps.session_states.get(session_id).is_some_and(|session| {
                session.spawn_root_role == crate::state::SpawnRootRole::Unknown || session.foreground_input_blocked
            }) {
                return "The owning process cannot accept unattended input: its root role or foreground is unavailable, or a direct agent child owns the terminal. Wait for the agent to regain foreground or use its authoritative daemon connection.".into();
            }

            if state.session_maps.silence_states.get(session_id)
                .is_some_and(|silence| silence.lock().injection_delivery_uncertain)
            {
                "A previous PTY write has an uncertain outcome. Inspect terminal output and wait for confirmed readiness; do not resend text that may already have reached the agent.".into()
            } else if human_reply_waiting(state, session_id) {
                "The agent is waiting for input, but its question composer could not be claimed. Inspect the question and use its answer controls.".into()
            } else if state.session_maps.shell_states.get(session_id)
                .is_some_and(|shell| shell.load(Ordering::Acquire) == SHELL_BUSY)
            {
                "The agent is still busy or starting. Wait for its idle composer or Stop signal before submitting.".into()
            } else {
                "The backend has not confirmed a ready agent composer. Bring the normal prompt into view or wait for an agent idle hook; then retry.".into()
            }
        }
        "queued_commands_pending" => "Earlier commands still own the delivery queue. Wait for them to drain or inspect and remove unwanted queued entries before submitting.".into(),
        "claim_lost" => "The composer changed while submission was claiming it. Wait for confirmed readiness and retry this unwritten command.".into(),
        _ => "The terminal could not safely accept input. Inspect its state and output before retrying.".into(),
    }
}

/// Describe why a terminal could not receive an inbox wake; never drains a queue.
pub(crate) fn agent_mail_wake_detail(state: &AppState, session_id: &str) -> String {
    if is_codex_session(state, session_id) {
        return format!(
            "The Codex recipient was NOT told about this mail: it stays unread in its inbox and starts no turn. To make it act, call session action=submit session_id={session_id} with input that tells it to read agent action=inbox."
        );
    }
    let reason = agent_composer_rejection(state, session_id, false, false)
        .map(|(reason, _)| agent_submission_rejection_detail(state, session_id, reason))
        .unwrap_or_else(|| "The terminal wake path is unavailable. Inspect the recipient's lifecycle before retrying.".into());
    format!(
        "{reason} Mail remains in the inbox; the recipient can read it with agent action=inbox or wait."
    )
}

pub(super) fn agent_submission_rejection(
    state: &AppState,
    session_id: &str,
    human_reply: bool,
) -> Option<(&'static str, &'static str)> {
    if let Some(rejection) = agent_composer_rejection(state, session_id, human_reply, true) {
        return Some(rejection);
    }
    // An agent's submit is an automated wake. A queued Compose command shares
    // its flags in the composer checks above, so the refusal gate sits here.
    // After a lost connection an explicit submit is the way to continue. Queued
    // wakes stay parked: each idle edge would type them again while it is down.
    if !human_reply
        && state
            .session_maps
            .session_states
            .get(session_id)
            .is_some_and(|session| session.failure_repeats())
    {
        return Some(("agent_error", "empty"));
    }
    // Readiness is checked BEFORE the queue, and the order is the fix. An agent
    // whose idle is unconfirmed can never drain its queue — `flush_pending_injections`
    // is gated on the same predicate — so reporting `queued_commands_pending`
    // named the symptom and hid the cause, and the caller retried submit for
    // minutes against a queue that by construction could not move.
    // `agent_not_ready` is the truth, and it is the state that actually changes.
    // A confident question belongs to the human. Its parked automated entries
    // cannot drain until the answer clears the question, and must not prevent
    // that answer from reaching the composer. A direct answer to a progress-tool
    // wait has the same priority over parked automated entries.
    // The same holds for automated entries parked behind a failed turn.
    if !(waiting_on_progress_report(state, session_id)
        || agent_refused_turn(state, session_id)
        || (human_reply
            && (human_reply_waiting(state, session_id)
                || blocked_on_confident_question(state, session_id))))
    {
        // The agent IS ready, so anything still parked can be typed right now.
        // Level-triggered: the BUSY→IDLE edge that normally drains this queue may
        // already have passed, and nothing else would fire it. Draining here is the
        // same write the transition would have made, one item per idle window.
        if has_drainable_queued_input(state, session_id) {
            flush_pending_injections_blocking(state, session_id);
        }
        if has_drainable_queued_input(state, session_id) {
            return Some(("queued_commands_pending", "empty"));
        }
    }
    // Re-read: a flush that emptied the queue typed one entry and left the
    // session BUSY, so the caller is now waiting on that turn, not on a queue.
    if !submission_ready(state, session_id, human_reply, true) {
        return Some(("agent_not_ready", "empty"));
    }
    None
}

/// The line that an agent gets when its turn ended in an outage and something waits
/// for it: unread mail, or a notice that the failed turn holds. `None` while nothing
/// waits or the composer cannot take a line.
pub(crate) fn outage_wake(state: &AppState, session_id: &str) -> Option<&'static str> {
    let failed = state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.failed_in_outage());
    if !failed || is_codex_session(state, session_id) {
        return None;
    }
    let recipient = state
        .peer_identity_for_live_pty(session_id)
        .unwrap_or_else(|| session_id.to_owned());
    let read = state
        .agent_read_cursor
        .get(&recipient)
        .map_or(0, |cursor| *cursor);
    let unread: Vec<_> = state.agent_inbox.get(&recipient).map_or(vec![], |inbox| {
        inbox
            .iter()
            .filter(|message| message.timestamp > read)
            .cloned()
            .collect()
    });
    let mail_waits = unread.iter().any(|message| {
        let routine = message
            .id
            .starts_with(crate::state::LIFECYCLE_MSG_ID_PREFIX)
            && serde_json::from_str(&message.content)
                .is_ok_and(|payload| !is_parent_notice(&payload));
        !routine && crate::agent_health::mail_is_current(state, message)
    });
    let text = if mail_waits {
        PEER_MAIL_WAKE
    } else if state
        .pending_injections
        .get(session_id)
        .is_some_and(|queue| queue.iter().any(|entry| entry.text() != PEER_MAIL_WAKE))
    {
        // The held notice follows at the end of this turn.
        crate::agent_health::RETRY_INPUT
    } else {
        return None;
    };
    agent_submission_rejection(state, session_id, false)
        .is_none()
        .then_some(text)
}

/// Type the wake of [`outage_wake`].
pub(crate) fn type_outage_wake(state: &Arc<AppState>, session_id: &str) {
    type_recovery_line(state, session_id, || outage_wake(state, session_id));
}

/// Type one line that restarts a failed turn. `line` runs under the input transaction,
/// so a second owner that is due at the same time sees what the first one did. The write
/// takes the path of an explicit submit, which refuses a draft, a dialog and a composer
/// that is not ready.
///
/// True when nothing was written because a dialog or a turn holds the composer for now:
/// the caller can try again. A draft is not such a case, because the user has taken over.
pub(crate) fn type_recovery_line(
    state: &Arc<AppState>,
    session_id: &str,
    line: impl FnOnce() -> Option<&'static str>,
) -> bool {
    let transaction = state.input_transaction(session_id);
    let _input = transaction.lock();
    let Some(text) = line() else {
        return false;
    };
    match write_agent_submission_to_pty(state, session_id, text) {
        AgentSubmissionWrite::Complete { .. } => {
            tracing::info!(session_id, text, "Recovery line typed");
            crate::pty::record_automatic_line(state, session_id, text.into(), -1);
            false
        }
        AgentSubmissionWrite::Rejected { reason, .. } => {
            tracing::debug!(session_id, text, reason, "Recovery line not typed");
            matches!(reason, "awaiting_input" | "agent_not_ready" | "claim_lost")
        }
        AgentSubmissionWrite::Failed(error) | AgentSubmissionWrite::Uncertain(error) => {
            tracing::warn!(session_id, text, error, "Recovery line not confirmed");
            false
        }
    }
}

/// Atomically submit automated idle input without discarding a user draft.
pub(crate) fn send_agent_input_if_empty_blocking(
    state: &Arc<AppState>,
    session_id: &str,
    text: &str,
) -> Result<bool, String> {
    let transaction = state.input_transaction(session_id);
    let _input = transaction.lock();
    if text.is_empty()
        || state
            .session_maps
            .session_states
            .get(session_id)
            .is_some_and(|session| {
                // A keepalive is not an explicit submit: it waits for a failed turn too.
                session.awaiting_input || session.declared_question.is_some() || session.agent_error
            })
    {
        return Ok(false);
    }
    // Do not drain somebody else's queue as a side effect of a keepalive.
    if state
        .pending_injections
        .get(session_id)
        .is_some_and(|queue| !queue.is_empty())
    {
        return Ok(false);
    }
    match write_agent_submission_to_pty(state, session_id, text) {
        AgentSubmissionWrite::Complete { .. } => {
            crate::mcp_http::session::apply_input_bookkeeping(state, session_id, text);
            crate::mcp_http::session::apply_input_bookkeeping(state, session_id, "\r");
            Ok(true)
        }
        AgentSubmissionWrite::Rejected { .. } => Ok(false),
        AgentSubmissionWrite::Failed(error) | AgentSubmissionWrite::Uncertain(error) => Err(error),
    }
}

/// Claim and write one MCP-managed agent command without queueing it.
///
/// This is the ordering half of `session action=submit`. The caller owns the
/// existing input-bookkeeping FSM and the bounded acknowledgement wait after a
/// complete write. Rejections happen before the first byte. Once the claim is
/// held, concurrent peer delivery observes BUSY and queues behind this command.
pub(crate) fn write_agent_submission_to_pty(
    state: &AppState,
    session_id: &str,
    text: &str,
) -> AgentSubmissionWrite {
    write_submission_to_pty(state, session_id, text, false)
}

/// An explicit human answer may claim a waiting question's composer, busy or idle; an
/// automated agent submission continues to wait for that question to clear.
pub(crate) fn write_human_reply_to_pty(
    state: &AppState,
    session_id: &str,
    text: &str,
) -> AgentSubmissionWrite {
    write_submission_to_pty(state, session_id, text, true)
}

fn write_submission_to_pty(
    state: &AppState,
    session_id: &str,
    text: &str,
    human_reply: bool,
) -> AgentSubmissionWrite {
    if let Some((reason, composer_state)) =
        agent_submission_rejection(state, session_id, human_reply)
    {
        return AgentSubmissionWrite::Rejected {
            reason,
            composer_state,
            pending: summarize_pending_injections(state, session_id),
        };
    }
    let Some(claim) = claim_idle_for_submission(state, session_id, human_reply, true) else {
        let (reason, composer_state) = agent_submission_rejection(state, session_id, human_reply)
            .unwrap_or(("claim_lost", "unknown"));
        return AgentSubmissionWrite::Rejected {
            reason,
            composer_state,
            pending: summarize_pending_injections(state, session_id),
        };
    };

    let question = human_reply
        .then(|| {
            state
                .session_maps
                .session_states
                .get(session_id)
                .and_then(|session| session.declared_question.clone())
        })
        .flatten();
    let (outcome, acknowledgement_offset) =
        write_agent_command_with_boundary(state, session_id, text);
    match outcome {
        InjectionOutcome::Submitted => {
            // Terminal movement during the split write can invalidate the claim;
            // that is independent evidence, not a reason to discard a completed
            // write. Clear the token when it is still ours. The MCP caller advances
            // the turn through InputLineBuffer exactly once.
            if let Some(silence) = state.session_maps.silence_states.get(session_id) {
                silence.lock().commit_injection_claim(claim.token);
            }
            if human_reply {
                state.settle_declared_question(session_id, question.as_ref());
            }
            AgentSubmissionWrite::Complete {
                acknowledgement_offset,
            }
        }
        InjectionOutcome::NotStarted(error) => {
            rollback_injection_claim(state, session_id, claim);
            AgentSubmissionWrite::Failed(error)
        }
        InjectionOutcome::Uncertain(error) => {
            mark_injection_uncertain(state, session_id, claim);
            AgentSubmissionWrite::Uncertain(error)
        }
    }
}

/// Multiline text is pasted as one event so embedded newlines are not Enter.
pub(super) fn injection_payload(text: &str) -> String {
    if text.contains('\n') {
        bracketed_payload(text)
    } else {
        text.to_string()
    }
}

fn bracketed_payload(text: &str) -> String {
    format!("\x1b[200~{text}\x1b[201~")
}

/// Paste into an agent composer without clearing or submitting existing input.
pub(crate) fn prefill_agent_input(
    state: &Arc<AppState>,
    session_id: &str,
    text: &str,
) -> Result<(), String> {
    if !session_is_agent(state, session_id) {
        return Err("Session is not running an agent".into());
    }
    crate::mcp_http::session::write_pty_input_parts(
        state,
        session_id,
        &["\x1b[200~", text, "\x1b[201~"],
    )
}

/// Keep Ctrl-U separate from the paste. Separate flushes alone do not
/// guarantee separate reads in the agent.
pub(crate) fn injection_clear_gap() -> std::time::Duration {
    std::time::Duration::from_millis(SUBMIT_TABLE.clear_gap_ms)
}

// A Codex stop hook delayed Working by four seconds. A live Claude notice took
// 3.8 seconds to leave its internal queue after Enter. Allow both delayed
// agents to publish a positive signal before reporting uncertain delivery.
const DELAYED_AGENT_QUEUED_SUBMISSION_CONFIRMATION: std::time::Duration =
    std::time::Duration::from_secs(6);

/// Per-agent submit recipe: payload form, Enter gap and the signal that
/// confirms the turn started. One table for every injection path.
///
/// Measured live 2026-10-02 in a PTY driven with the exact injection bytes
/// (Ctrl-U, 50ms, payload, gap, CR). `ok` = the turn started on the first Enter.
///
/// | agent    | version | plain, short (<= 200 chars) | plain, 1000-2000 chars | bracketed paste |
/// |----------|---------|-----------------------------|------------------------|-----------------|
/// | codex    | 0.159.0 | ok at 0/50/200ms | Enter SWALLOWED at 200ms (1000, 1400, 2000 chars); ok at 600ms gap | ok at 0ms (190, 1000 chars) and 50ms (2000) |
/// | claude   | 2.1.286 | CR swallowed at 0ms ("Removed 1 invisible character"); ok at 50ms | ok at 50ms | ok at 0/50ms |
/// | grok     | 1.0.44  | ok at 0ms | ok at 50ms | ok at 0/50ms |
/// | pi       | 0.84.2  | ok at 0ms | ok at 50ms | ok at 0/50ms |
/// | opencode | 1.18.30 | ok at 50ms | ok at 50ms | ok at 50ms |
/// | goose    | 1.49.0  | ok at 50ms | ok at 50ms | ok at 50ms |
/// | agy      | 1.5.10  | one 86-char submit accepted (`agy-1.5.10-trust-turn.tcap`); gaps not measured |
/// | amp, cursor, droid | not verified: UNVERIFIED |
///
/// Ground truth of the probe was an answer token that exists only if the turn
/// ran; the `confirmation` signals below were NOT re-measured against the screen
/// classifiers (the adapters keep their own captured fixtures). opencode needs
/// `OPENCODE_DISABLE_AUTOUPDATE=true` under such a probe: its "Update Available"
/// modal turns an injected Enter into "Confirm".
///
/// Codex consumes a long plain write as a paste burst and keeps ingesting for
/// hundreds of milliseconds (a 1967-char brief took ~680ms in the real capture
/// `codex-0.159-long-brief-swallowed-enter.tcap`); an Enter that lands inside
/// that burst becomes part of the paste and the text stays in the composer.
/// Codex 0.174.0 also swallowed short plain input at 50ms; it submitted at 200ms.
/// A fixed gap cannot cover a payload whose ingestion time grows with its
/// length, so a Codex payload over the scalar limit in the table (or multiline)
/// is a bracketed paste: Codex takes it as one paste event and the later CR is
/// an ordinary Enter. Short text stays plain: Codex's approval and choice
/// overlays act on key presses and ignore a paste event.
///
/// The frontend imports this table at bundle time; no request is needed to
/// frame live input or schedule Enter.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmitTable {
    clear_gap_ms: u64,
    fallback: AgentSubmitProfile,
    rules: Vec<SubmitRule>,
}

#[derive(serde::Deserialize)]
struct SubmitRule {
    agents: Vec<String>,
    #[serde(flatten)]
    profile: AgentSubmitProfile,
}

static SUBMIT_TABLE: std::sync::LazyLock<SubmitTable> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("agent_submit_profile.json"))
        .expect("bundled agent submit profile")
});

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AgentSubmitProfile {
    enter_gap_ms: u64,
    paste: Option<PasteLimit>,
    confirmation: SubmitConfirmation,
}

#[derive(serde::Deserialize)]
struct PasteLimit {
    unit: PasteUnit,
    above: usize,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum PasteUnit {
    Scalars,
    Bytes,
}

impl AgentSubmitProfile {
    pub(super) fn payload(&self, text: &str) -> String {
        if self.paste.as_ref().is_some_and(|paste| match paste.unit {
            PasteUnit::Scalars => text.chars().nth(paste.above).is_some(),
            // Claude lost the beginning of a recorded long dictation paste;
            // use bytes, so multibyte dictation is framed before that boundary.
            PasteUnit::Bytes => text.len() > paste.above,
        }) {
            bracketed_payload(text)
        } else {
            injection_payload(text)
        }
    }

    pub(super) fn enter_gap(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.enter_gap_ms)
    }
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum SubmitConfirmation {
    WorkingScreen,
    HookOnly,
    LegacyWrite,
}

pub(super) fn agent_submit_profile(agent_type: Option<&str>) -> &'static AgentSubmitProfile {
    if let Some(agent) = agent_type
        && let Some(rule) = SUBMIT_TABLE
            .rules
            .iter()
            .find(|rule| rule.agents.iter().any(|label| label == agent))
    {
        return &rule.profile;
    }
    &SUBMIT_TABLE.fallback
}

pub(super) fn injection_enter_gap(agent_type: Option<&str>) -> std::time::Duration {
    agent_submit_profile(agent_type).enter_gap()
}

pub(crate) fn sleep_agent_enter_gap(agent_type: Option<&str>) {
    std::thread::sleep(injection_enter_gap(agent_type));
}

/// One piece of injection work, handed off by a caller that must not block.
type InjectionJob = Box<dyn FnOnce() + Send + 'static>;

/// The thread that pays the Ctrl-U gap so tokio workers do not.
///
/// Three producers reach injection from a tokio worker — the session-state
/// accumulator, the per-session silence timer, and the `agent wait` guard's
/// `Drop` — and each would park that worker for two gaps (~100ms: one before
/// the text, one before the Enter) per message. They enqueue here instead.
///
/// ONE thread, not one per job, and that is the whole design: lifecycle
/// notifications for a parent (`idle` → `completed` → `exited`) must reach its
/// composer in the order they were produced, and a thread per job would let
/// `exited` overtake `idle`. A single FIFO consumer preserves the ordering the
/// callers used to get for free by being synchronous.
///
/// The channel is unbounded on purpose: a bounded one could block the very
/// caller this exists to unblock, and a job may enqueue more work re-entrantly
/// (a delivery that transitions a session re-runs the flush).
static INJECTION_QUEUE: LazyLock<std::sync::mpsc::Sender<InjectionJob>> = LazyLock::new(|| {
    let (tx, rx) = std::sync::mpsc::channel::<InjectionJob>();
    std::thread::Builder::new()
        .name("tuic-injection".to_string())
        .spawn(move || {
            for job in rx {
                job();
            }
        })
        .expect("injection worker thread");
    tx
});

/// Block until every injection enqueued before this call has run.
///
/// The worker is FIFO, so a job that signals us cannot run ahead of the ones
/// queued before it. Tests asserting on the *result* of a detached injection
/// need this; polling for the effect instead turns each such assertion into a
/// timing race that reports a scheduling delay as a delivery bug.
#[cfg(test)]
pub(crate) fn wait_for_injection_queue() {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_injection_job(move || {
        let _ = tx.send(());
    });
    rx.recv().expect("injection worker must drain");
}

/// Run `job` on the injection worker instead of the calling thread.
pub(crate) fn spawn_injection_job(job: impl FnOnce() + Send + 'static) {
    // The receiver lives for the process, so this can only fail if the worker
    // panicked. Running the job inline would reintroduce exactly the block this
    // exists to remove, so report the loss instead of hiding it in a stall.
    if INJECTION_QUEUE.send(Box::new(job)).is_err() {
        tracing::error!("injection worker is gone; a queued injection was dropped");
    }
}

/// Write prompt text and a submitting Enter to an agent PTY using the exact
/// framing and timing required by raw-mode TUIs. The caller owns bookkeeping:
/// peer delivery records a synthetic submission, while MCP session input feeds
/// the original text and Enter through its input-state FSM. One writer guard
/// spans the real scheduling gap, so another producer cannot splice the line.
pub(crate) fn write_agent_command_to_pty(
    state: &AppState,
    session_id: &str,
    text: &str,
) -> Result<(), String> {
    match write_agent_command_with_boundary(state, session_id, text).0 {
        InjectionOutcome::Submitted => Ok(()),
        InjectionOutcome::NotStarted(error) | InjectionOutcome::Uncertain(error) => Err(error),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum InjectionOutcome {
    Submitted,
    NotStarted(String),
    Uncertain(String),
}

pub(super) fn write_all_with_progress(
    writer: &mut dyn Write,
    bytes: &[u8],
    prior_bytes_written: usize,
) -> Result<(), (usize, String)> {
    let mut written = 0usize;
    while written < bytes.len() {
        match writer.write(&bytes[written..]) {
            Ok(0) => {
                return Err((
                    prior_bytes_written + written,
                    "Write failed: writer returned zero bytes".to_string(),
                ));
            }
            Ok(n) => written += n,
            Err(error) => {
                return Err((
                    prior_bytes_written + written,
                    format!("Write failed: {error}"),
                ));
            }
        }
    }
    Ok(())
}

fn write_agent_command_with_boundary(
    state: &AppState,
    session_id: &str,
    text: &str,
) -> (InjectionOutcome, u64) {
    write_agent_command_with_submit_key(state, session_id, text, b"\r")
}

fn write_agent_command_with_submit_key(
    state: &AppState,
    session_id: &str,
    text: &str,
    submit_key: &[u8],
) -> (InjectionOutcome, u64) {
    write_command_with_origin(state, session_id, text, submit_key, None)
}

/// Native stop observation and automatic delivery share the PTY writer lock:
/// either the delivery starts first, or the revoked origin writes no bytes.
pub(super) fn revoke_background_completion_origin(state: &AppState, session_id: &str) {
    let writer = state.pty_writer(session_id);
    let _writer = writer.as_ref().map(|writer| writer.lock());
    if let Some(mut session) = state.session_maps.session_states.get_mut(session_id) {
        session.background_wake_origin = crate::state::BackgroundWakeOrigin::default();
    }
}

#[cfg(all(test, unix))]
mod background_completion_write_tests {
    use super::*;

    // Catches: stop wins after queue claim but the serialized write still
    // clears the composer, types the old result or sends Enter.
    #[test]
    fn revoked_origin_writes_no_clear_payload_or_enter() {
        let state = crate::state::tests_support::make_test_app_state();
        let sid = "revoked-completion-write";
        crate::test_support::agent_session(&state, sid, SHELL_IDLE);
        let bytes = crate::test_support::insert_recording_session(&state, sid);
        let origin = state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .background_wake_origin
            .0
            .clone();
        revoke_background_completion_origin(&state, sid);
        let (outcome, _) =
            write_command_with_origin(&state, sid, "OLD-RESULT", b"\r", Some(&origin));
        assert!(matches!(outcome, InjectionOutcome::NotStarted(_)));
        assert!(
            bytes.lock().unwrap().is_empty(),
            "a revoked result wrote PTY bytes"
        );
    }
}

fn write_command_with_origin(
    state: &AppState,
    session_id: &str,
    text: &str,
    submit_key: &[u8],
    origin: Option<&str>,
) -> (InjectionOutcome, u64) {
    let transaction = state.input_transaction(session_id);
    let _input = transaction.lock();
    let agent_type = state
        .session_maps
        .session_states
        .get(session_id)
        .and_then(|session| session.agent_type.clone());
    let profile = agent_submit_profile(agent_type.as_deref());
    let payload = profile.payload(text);
    let writer = match state.pty_writer(session_id) {
        Some(writer) => writer,
        None => {
            return (
                InjectionOutcome::NotStarted("Session not found".to_string()),
                0,
            );
        }
    };
    // One writer guard spans payload, scheduling gap, and Enter. The injection
    // claim orders managed peers; this mutex also keeps raw/UI writers from
    // splicing bytes into the command while the child is allowed to consume the
    // payload as a separate read.
    let mut writer = writer.lock();
    if origin.is_some() && is_codex_session(state, session_id) {
        return (
            InjectionOutcome::NotStarted(CODEX_AUTOMATIC_PENDING.into()),
            0,
        );
    }
    if origin.is_some_and(|origin| !automatic_completion_is_current(state, session_id, origin)) {
        return (
            InjectionOutcome::NotStarted("Automatic completion retained after stop".into()),
            0,
        );
    }
    {
        let mut revision = state
            .session_maps
            .composer_revisions
            .entry(session_id.into())
            .or_insert((0, true));
        revision.0 += 1;
        revision.1 = false;
    }
    state.retire_turn_interrupt(session_id);
    // Ctrl-U first, alone: see `injection_payload`. It types nothing, so a
    // failure before the first text byte cannot make a retry type the command
    // twice — hence it reports `NotStarted` and the text write counts from zero.
    if let Err((_, error)) = write_all_with_progress(writer.as_mut(), b"\x15", 0) {
        return (InjectionOutcome::NotStarted(error), 0);
    }
    if let Err(error) = writer.flush() {
        return (
            InjectionOutcome::NotStarted(format!("Flush failed: {error}")),
            0,
        );
    }
    std::thread::sleep(injection_clear_gap());
    if let Err((written, error)) = write_all_with_progress(writer.as_mut(), payload.as_bytes(), 0) {
        return (
            if written == 0 {
                InjectionOutcome::NotStarted(error)
            } else {
                InjectionOutcome::Uncertain(error)
            },
            0,
        );
    }
    if let Err(error) = writer.flush() {
        return (
            InjectionOutcome::Uncertain(format!("Flush failed: {error}")),
            0,
        );
    }

    // Blocks the calling thread, under the writer guard, for the whole gap. Both
    // properties are load-bearing and neither is negotiable here: the child only
    // reads the CR as a submit when it arrives in a separate `read()`, and
    // `agent_submission_writer_lock_prevents_raw_input_splicing` pins the byte
    // sequence this guard protects. A caller that must not block therefore does
    // not shorten the gap — it stops being the thread that waits, by handing the
    // whole sequence to `INJECTION_QUEUE`.
    std::thread::sleep(profile.enter_gap());

    // Exclude payload echo already observable before Enter. The async handler
    // checks this boundary only after the complete Enter write returns; movement
    // beyond it is child PTY output, never TUICommander's own turn bookkeeping.
    let acknowledgement_offset = state
        .session_maps
        .output_buffers
        .get(session_id)
        .map(|buffer| buffer.lock().total_written)
        .unwrap_or(0);
    if let Err((_, error)) = write_all_with_progress(writer.as_mut(), submit_key, payload.len()) {
        return (InjectionOutcome::Uncertain(error), acknowledgement_offset);
    }
    if let Err(error) = writer.flush() {
        return (
            InjectionOutcome::Uncertain(format!("Flush failed: {error}")),
            acknowledgement_offset,
        );
    }

    if submit_key == b"\r" {
        if let Some(buffer) = state.session_maps.input_buffers.get(session_id) {
            buffer.lock().feed("\x15");
        }
        if let Some(mut revision) = state.session_maps.composer_revisions.get_mut(session_id) {
            revision.1 = true;
        }
    }
    (InjectionOutcome::Submitted, acknowledgement_offset)
}

/// The submit rule for flush and MCP submit (queued input, brief): write, wait
/// for the child to confirm the turn started, and send at most one more Enter
/// when the composer still holds the text. Lifecycle notices and voice are
/// write-only and never reach this function. Returns the outcome and how the
/// retry went (`none`, `confirmed`, `unconfirmed`).
fn submit_and_confirm(
    state: &AppState,
    session_id: &str,
    text: &str,
    origin: Option<&str>,
    question: Option<&crate::state::DeclaredQuestion>,
) -> (InjectionOutcome, &'static str) {
    let initial_screen = agent_submission_ack_kind(state, session_id);
    let legacy_write = state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| {
            matches!(
                agent_submit_profile(session.agent_type.as_deref()).confirmation,
                SubmitConfirmation::LegacyWrite
            )
        });
    let (write_outcome, acknowledgement_offset) = {
        let transaction = state.input_transaction(session_id);
        let _input = transaction.lock();
        if !declared_question_is_current(state, session_id, question) {
            return (
                InjectionOutcome::NotStarted("question_changed".into()),
                "none",
            );
        }
        write_command_with_origin(state, session_id, text, b"\r", origin)
    };
    let mut enter_retry = "none";
    let outcome = if write_outcome == InjectionOutcome::Submitted
        && !legacy_write
        && !wait_for_queued_submission(state, session_id, acknowledgement_offset, initial_screen)
    {
        // An automatic completion never retries Enter after an uncertain
        // delivery: a user stop may have revoked its authority in the meantime.
        if origin.is_none()
            && retry_enter_for_retained_composer(state, session_id, text, initial_screen)
        {
            enter_retry = "confirmed";
            InjectionOutcome::Submitted
        } else {
            if composer_retains_text(state, session_id, text) {
                enter_retry = "unconfirmed";
            }
            InjectionOutcome::Uncertain(
                "Enter was written, but agent submission was not confirmed".into(),
            )
        }
    } else {
        write_outcome
    };
    (outcome, enter_retry)
}

pub(super) fn commit_injection_claim(state: &AppState, session_id: &str, claim: InjectionClaim) {
    let committed = state
        .session_maps
        .silence_states
        .get(session_id)
        .map(|silence| silence.lock().commit_injection_claim(claim.token))
        .unwrap_or(false);
    if committed {
        // The next native prompt is TUIC's, not the user's.
        if let Some(mut session) = state.session_maps.session_states.get_mut(session_id) {
            session.unread_submit_at = None;
        }
        note_submitted_input(state, session_id);
    }
}

/// What an ambiguous write is allowed to do next.
///
/// Retrying a peer message risks typing it twice; an orchestrator notice is
/// either payload-free or a re-derivable state summary, so it is idempotent
/// enough to retry. This used to be inferred by comparing the text against
/// `PEER_MAIL_WAKE` — which silently stopped covering the notice once
/// it could also be a lifecycle summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClaimedInjectionKind {
    Message,
    OrchestratorNotice,
}

fn run_claimed_injection(
    state: &AppState,
    session_id: &str,
    text: &str,
    claim: InjectionClaim,
    kind: ClaimedInjectionKind,
) -> InjectionOutcome {
    // Write-only on purpose: notices (lifecycle, wake, mail, urgent) and voice
    // turns run on the single FIFO `tuic-injection` worker or a caller that must
    // not stall, and a silent agent would hold it for the whole confirmation
    // window. Confirmation belongs to `flush_pending_injections_blocking` and
    // MCP submit.
    let outcome = write_agent_command_with_boundary(state, session_id, text).0;
    apply_claimed_injection_outcome(state, session_id, text, claim, outcome, kind)
}

/// The payload-free notice used by normal peer mail. Urgent mail forces steering.
///
/// It is a pointer, not the message. Typing the payload itself was the whole
/// defect: a recipient's TUI cannot tell an injected line from something its
/// user typed, so mail arrived as keystrokes in the composer — rendered as
/// literal prompt text by one agent, and left sitting unsubmitted (composer
/// "partial") by another. The inbox is where mail lives; this line only tells
/// the recipient to go read it.
pub(crate) const PEER_MAIL_WAKE: &str =
    "[TUIC] message available — read it with: agent action=inbox";

/// Forced steering owns the next ready edge, not an ordinary queue position.
/// The reservation spans cancellation and idle confirmation so a FIFO drain or
/// mail wake cannot steal the interrupted composer's first input (#2773-3f33).
struct SteerReservation<'a> {
    state: &'a AppState,
    session_id: &'a str,
}

impl Drop for SteerReservation<'_> {
    fn drop(&mut self) {
        self.state
            .session_maps
            .steering_sessions
            .remove(self.session_id);
    }
}

fn reserve_steer<'a>(
    state: &'a AppState,
    session_id: &'a str,
) -> Result<SteerReservation<'a>, &'static str> {
    interrupt_mail_safety(state, session_id)?;
    if !state
        .session_maps
        .steering_sessions
        .insert(session_id.to_string())
    {
        return Err("composer_in_flight");
    }
    Ok(SteerReservation { state, session_id })
}

/// Idle wait of a steer. The MCP bridge abandons a reply after 10 s, so the wait
/// must end well before it and let the caller read the delivery path (#2906-1916).
const STEER_IDLE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Steer a working ego with its negotiated Ctrl+Enter action. Other sessions
/// cancel, confirm idle, then submit; never send bare Enter to a busy composer.
pub(crate) fn deliver_interrupting_mail(
    state: &AppState,
    session_id: &str,
    text: &str,
) -> Result<(), &'static str> {
    let transaction = state.input_transaction(session_id);
    let reservation = {
        let _input = transaction.lock();
        if is_codex_session(state, session_id) {
            interrupt_mail_safety(state, session_id)?;
            return Err(CODEX_AUTOMATIC_PENDING);
        }
        reserve_steer(state, session_id)?
    };
    deliver_reserved_steer(&reservation, text, false, None)
}

/// `user_command` marks the user's own queued text, which may reach an agent
/// that refused its last turn; automated mail may not.
fn deliver_reserved_steer(
    reservation: &SteerReservation<'_>,
    text: &str,
    user_command: bool,
    question: Option<&crate::state::DeclaredQuestion>,
) -> Result<(), &'static str> {
    let SteerReservation { state, session_id } = *reservation;
    let transaction = state.input_transaction(session_id);
    {
        let _input = transaction.lock();
        interrupt_mail_safety(state, session_id)?;
        if !declared_question_is_current(state, session_id, question) {
            return Err("question_changed");
        }
        if !submission_ready(state, session_id, false, user_command) {
            if state
                .session_state_with_shell(session_id)
                .is_none_or(|session| match session.agent_state.as_deref() {
                    Some("working") => false,
                    // A declared question is published over the turn that still runs.
                    Some("awaiting_input") => {
                        session.declared_question.is_none()
                            || session.shell_state.as_deref() != Some("busy")
                    }
                    _ => true,
                })
            {
                return Err("recipient_not_ready");
            }
            let ego_busy_steer = state
                .session_maps
                .session_states
                .get(session_id)
                .is_some_and(|session| session.agent_type.as_deref() == Some("ego"))
                && state
                    .grid
                    .vt_log_buffers
                    .get(session_id)
                    .is_some_and(|vt| vt.lock().is_keyboard_disambiguation_enabled());
            if ego_busy_steer {
                let Some(claim) = claim_composer_for_human_input(state, session_id) else {
                    return Err("composer_in_flight");
                };
                // ego negotiates Kitty disambiguation and decodes CSI 13;5u as
                // Ctrl+Enter: admit the payload and steer, rather than user-stop.
                // Requires ego to submit nonempty idle Ctrl+Enter too: the
                // turn can finish during the write gap. Older ego leaves a
                // newline in that race. Never append CR: it can answer a modal.
                let outcome =
                    write_agent_command_with_submit_key(state, session_id, text, b"\x1b[13;5u").0;
                return match apply_claimed_injection_outcome(
                    state,
                    session_id,
                    text,
                    claim,
                    outcome,
                    ClaimedInjectionKind::Message,
                ) {
                    InjectionOutcome::Submitted => Ok(()),
                    InjectionOutcome::NotStarted(_) => Err("write_not_started"),
                    InjectionOutcome::Uncertain(_) => Err("write_uncertain"),
                };
            }
            let already_interrupted = state
                .session_maps
                .silence_states
                .get(session_id)
                .is_some_and(|silence| silence.lock().interrupt_pending());
            if !already_interrupted {
                write_interrupt(state, session_id)?;
            }
        }
    }
    let deadline = std::time::Instant::now() + STEER_IDLE_WAIT;
    let mut restored_prompt_cleared = false;
    loop {
        // Raw user input remains available while cancellation settles.
        {
            // A FIFO flush can briefly hold this lock without owning input.
            // Serialize with it instead of misreporting a lost force request.
            let _input = transaction.lock();
            interrupt_mail_safety(state, session_id)?;
            if !declared_question_is_current(state, session_id, question) {
                return Err("question_changed");
            }
            if let Some(claim) = claim_ready_composer(state, session_id, false, user_command) {
                return match run_claimed_injection(
                    state,
                    session_id,
                    text,
                    claim,
                    ClaimedInjectionKind::Message,
                ) {
                    InjectionOutcome::Submitted => Ok(()),
                    InjectionOutcome::NotStarted(_) => Err("write_not_started"),
                    InjectionOutcome::Uncertain(_) => Err("write_uncertain"),
                };
            }
        }
        if !restored_prompt_cleared && claude_restored_prompt_on_screen(state, session_id) {
            // Claude restored the cancelled prompt into the composer, which keeps
            // the screen from reading Ready. Clear it once; it is Claude's text,
            // because interrupt_mail_safety refused any tracked user draft.
            let _input = transaction.lock();
            interrupt_mail_safety(state, session_id)?;
            state
                .write_pty_parts(session_id, &[b"\x15"])
                .map_err(|_| "interrupt_write_failed")?;
            restored_prompt_cleared = true;
        }
        if std::time::Instant::now() >= deadline {
            return Err("idle_timeout");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn claude_restored_prompt_on_screen(state: &AppState, session_id: &str) -> bool {
    state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.agent_type.as_deref() == Some("claude"))
        && state
            .grid
            .vt_log_buffers
            .get(session_id)
            .is_some_and(|vt| vt.lock().with_screen_rows(claude_composer_holds_text))
}

/// Write Esc into a working CLI under a composer claim. The caller holds the
/// input transaction and has already proved the turn is working.
fn write_interrupt(state: &AppState, session_id: &str) -> Result<(), &'static str> {
    let Some(claim) = claim_composer_for_human_input(state, session_id) else {
        return Err("composer_in_flight");
    };
    if let Err(reason) = interrupt_mail_safety(state, session_id) {
        rollback_injection_claim(state, session_id, claim);
        return Err(reason);
    }
    // Arm intent before the child can repaint its interrupted screen.
    if let Some(silence) = state.session_maps.silence_states.get(session_id) {
        silence.lock().note_interrupt_requested();
    }
    let written = state.write_pty_parts(session_id, &[b"\x1b"]);
    rollback_injection_claim(state, session_id, claim);
    written.map_err(|_| "interrupt_write_failed")
}

fn interrupt_mail_safety(state: &AppState, session_id: &str) -> Result<(), &'static str> {
    if !state.session_maps.sessions.contains_key(session_id) {
        return Err("recipient_exited");
    }
    let Some(session) = state.session_maps.session_states.get(session_id) else {
        return Err("recipient_not_ready");
    };
    if !matches!(
        session.agent_type.as_deref(),
        Some("claude" | "codex" | "ego")
    ) {
        return Err("unknown_agent_type");
    }
    if session.question_confident {
        return Err("dialog_open");
    }
    if session.foreground_input_blocked
        || session.spawn_root_role == crate::state::SpawnRootRole::Unknown
    {
        return Err("recipient_not_ready");
    }
    drop(session);
    if has_partial_user_input(state, session_id) {
        return Err("composer_has_user_text");
    }
    Ok(())
}

/// Longest self-acknowledging summary we are willing to type into a composer.
/// Past this the notice stops being a cheap one-liner, so we fall back to the
/// generic wake — which is always correct, just one `inbox` call more expensive.
const ORCHESTRATOR_SUMMARY_MAX_CHARS: usize = 240;

/// Render the reserved wake group as a self-contained notice, or `None` when
/// the recipient must be sent to its inbox instead.
///
/// Why this exists: an orchestrator's inbox is dominated by server-authored
/// lifecycle notifications (`idle`, `completed`, `exited`) whose entire payload
/// is a state name. Making the orchestrator spend a tool call to discover
/// "child 8c26 went idle, then exited(0)" is pure round-trip with no
/// information gain, and it happens once per finished child.
///
/// Why it is conditional — the group must be lifecycle-only:
///   1. Peer `send` payloads are agent-authored, arbitrary length and
///      arbitrary content. They stay out of the composer, full stop (that is
///      the invariant `assign_orchestrator_delivery_with_wake_outcome` exists
///      to protect).
///   2. A partial summary would be worse than none: the recipient, satisfied
///      by what it read, would never call `inbox` and would silently lose the
///      messages the summary omitted. So a single non-lifecycle message in the
///      window disqualifies the whole group rather than being skipped. A child
///      report also needs an inbox read: its summary omits the task and evidence.
pub(super) fn summarize_lifecycle_group(
    state: &AppState,
    recipient: &str,
    group: crate::state::OrchestratorWakeGroup,
) -> Option<String> {
    let mut parts = Vec::new();
    {
        let inbox = state.agent_inbox.get(recipient)?;
        for message in inbox.iter().filter(|message| {
            message.timestamp > group.observed_through && message.timestamp <= group.wake_through
        }) {
            if !message
                .id
                .starts_with(crate::state::LIFECYCLE_MSG_ID_PREFIX)
            {
                return None;
            }
            let payload = serde_json::from_str::<serde_json::Value>(&message.content).ok()?;
            if !is_parent_notice(&payload) {
                continue;
            }
            if payload["type"] == "child_report" {
                return None;
            }
            parts.push(describe_lifecycle_payload(
                &message.from_tuic_session,
                &payload,
            ));
        }
    }
    if parts.is_empty() {
        return None;
    }
    let summary = format!("[TUIC] {}", parts.join("; "));
    (summary.chars().count() <= ORCHESTRATOR_SUMMARY_MAX_CHARS).then_some(summary)
}

/// Whether a managed agent may safely receive a new, payload-free mail turn.
///
/// Canonical idle/completed lifecycle remains sufficient. A derived `working`
/// state can also be safe when it comes only from background work: in that
/// case the stricter composer gate proves the shell is idle, readiness is
/// confirmed, and neither a question nor partial input owns the composer.
/// Other lifecycle states fail closed.
pub(crate) fn managed_mail_wake_allowed(state: &AppState, session_id: &str) -> bool {
    if state.session_maps.steering_sessions.contains(session_id) {
        return false;
    }
    let Some(session) = state.session_state_with_shell(session_id) else {
        return false;
    };
    if session.agent_type.as_deref() == Some("codex") {
        return false;
    }
    let lifecycle_allows = match session.agent_state.as_deref() {
        Some("idle" | "completed") => true,
        // A declared question stays open for days if nobody answers: its owner
        // must still hear its children. A native dialog keeps the composer.
        Some("awaiting_input") => {
            waiting_on_progress_report(state, session_id) && should_inject_now(state, session_id)
        }
        Some("working") => {
            session.background_work
                && !session.has_pending_background_probe()
                && should_inject_now(state, session_id)
        }
        _ => false,
    };
    // An owner command at the FIFO head owns this idle edge: the flush that
    // follows types it. The wake stays owed and the next idle edge carries it.
    lifecycle_allows && !owner_command_at_queue_head(state, session_id)
}

fn owner_command_at_queue_head(state: &AppState, session_id: &str) -> bool {
    let codex = is_codex_session(state, session_id);
    state
        .pending_injections
        .get(session_id)
        .is_some_and(|queue| {
            matches!(
                queue
                    .iter()
                    .find(
                        |entry| queued_entry_hold_reason(state, session_id, codex, entry).is_none()
                    ),
                Some(crate::state::PendingInjection::UserCommand { .. })
            )
        })
}

/// One shot for durable-only workflow mail. Do not use the legacy inbox
/// delivery gate, enqueue a notice, or resubmit after an ambiguous write.
pub(crate) fn wake_workflow_mail(
    state: &AppState,
    recipient: &str,
) -> crate::mail_subscriptions::WorkflowMailWake {
    use crate::mail_subscriptions::WorkflowMailWake;

    fn exact_pty(state: &AppState, recipient: &str) -> Option<String> {
        // Never look up a display name, alias, or another peer on this PTY.
        state
            .peer_agents
            .contains_key(recipient)
            .then(|| state.live_pty_for_peer(recipient))
            .flatten()
    }

    let Some(pty) = exact_pty(state, recipient) else {
        return WorkflowMailWake::InboxOnly;
    };
    if !managed_mail_wake_allowed(state, &pty) {
        return WorkflowMailWake::InboxOnly;
    }
    let Some(claim) = claim_idle_for_injection(state, &pty) else {
        return WorkflowMailWake::InboxOnly;
    };
    // Recheck after taking the composer claim. Never follow a changed binding:
    // this attempt is pinned to a PTY instance, whose key is not reused.
    if exact_pty(state, recipient).as_deref() != Some(pty.as_str()) {
        rollback_injection_claim(state, &pty, claim);
        return WorkflowMailWake::InboxOnly;
    }
    const NOTICE: &str = "[TUIC] workflow update — read with agent action=inbox subscription_id=workflow. If needed, first use agent action=subscribe subscription_id=workflow filter=workflow for a managed agent, or the existing actionable filter for an orchestrator.";
    match run_claimed_injection(state, &pty, NOTICE, claim, ClaimedInjectionKind::Message) {
        InjectionOutcome::Submitted => WorkflowMailWake::WakeRouted,
        InjectionOutcome::NotStarted(_) => WorkflowMailWake::InboxOnly,
        InjectionOutcome::Uncertain(_) => WorkflowMailWake::WakeUnknown,
    }
}

/// Submit one notification only when the registered parent's lifecycle or
/// confirmed-ready composer says that a new turn is safe. Unlike ordinary
/// managed-peer delivery, a lost readiness race is never queued.
///
/// The line is either a self-acknowledging lifecycle summary (see
/// `summarize_lifecycle_group`) or the payload-free generic wake.
fn submit_orchestrator_mail_wake(
    state: &AppState,
    session_id: &str,
    recipient: &str,
    group: crate::state::OrchestratorWakeGroup,
) -> crate::state::OrchestratorWakeAttemptOutcome {
    use crate::state::OrchestratorWakeAttemptOutcome;

    if !managed_mail_wake_allowed(state, session_id) {
        return OrchestratorWakeAttemptOutcome::NotStarted;
    }
    #[cfg(unix)]
    if let Err(error) = wake_session(state, session_id) {
        tracing::debug!(session = %session_id, error, "Orchestrator mail wake failed");
    }
    let Some(claim) = claim_idle_for_injection(state, session_id) else {
        return OrchestratorWakeAttemptOutcome::NotStarted;
    };
    let summary = summarize_lifecycle_group(state, recipient, group);
    let text = summary.as_deref().unwrap_or(PEER_MAIL_WAKE);
    match run_claimed_injection(
        state,
        session_id,
        text,
        claim,
        ClaimedInjectionKind::OrchestratorNotice,
    ) {
        // An uncertain write must NOT acknowledge: the cursor may only advance
        // behind a line we know reached the composer.
        InjectionOutcome::Submitted if summary.is_some() => {
            OrchestratorWakeAttemptOutcome::SummarySubmitted
        }
        InjectionOutcome::Submitted => OrchestratorWakeAttemptOutcome::Submitted,
        InjectionOutcome::NotStarted(_) => OrchestratorWakeAttemptOutcome::NotStarted,
        InjectionOutcome::Uncertain(_) => OrchestratorWakeAttemptOutcome::Uncertain,
    }
}

/// Route mail for a peer that has authoritatively acted as an orchestrator by
/// spawning a managed child: coalesced wakes, a self-acknowledging lifecycle
/// summary where the window allows one, and a strict no-queue policy.
///
/// Returns `None` for ordinary managed agents, which take the simpler
/// SSE-channel-or-`PEER_MAIL_WAKE` route. Both keep the same invariant — the
/// payload never reaches a composer — so what differs is only how the wake is
/// batched, not what a recipient may be shown.
pub(crate) fn route_registered_orchestrator_mail(
    state: &AppState,
    recipient: &str,
    message_id: &str,
    message_timestamp: u64,
) -> Option<crate::state::OrchestratorDeliveryAssignment> {
    if !state.orchestrator_peers.contains(recipient) {
        return None;
    }
    let pty_session = state.live_pty_for_peer(recipient);
    let wake_allowed = pty_session
        .as_deref()
        .is_some_and(|session_id| managed_mail_wake_allowed(state, session_id));
    let assignment = state.assign_orchestrator_delivery_with_wake_outcome(
        recipient,
        message_id,
        message_timestamp,
        wake_allowed,
        |group| match pty_session.as_deref() {
            Some(session_id) => submit_orchestrator_mail_wake(state, session_id, recipient, group),
            None => crate::state::OrchestratorWakeAttemptOutcome::NotStarted,
        },
    );
    // A self-acknowledging notice covers only the window it reserved. Mail that
    // landed while it was being typed keeps `orchestrator_wake_needed_through`
    // set, and nothing else would surface it: the idle/completed transition that
    // normally drives `reevaluate_orchestrator_mail_wake` has already happened.
    // Chase it here instead. Bounded: each pass spends one of
    // ORCHESTRATOR_WAKE_ATTEMPT_LIMIT attempts, and no budget is granted inside
    // one delivery, so the recursion stops at the limit.
    if assignment == crate::state::OrchestratorDeliveryAssignment::WakeSummarySubmitted
        && pty_session.is_some()
    {
        chase_orchestrator_mail_wake(state, recipient);
    }
    Some(assignment)
}

/// Retry buffered orchestrator mail when the managed PTY has reached a
/// canonical idle/completed lifecycle. Busy and unknown states remain inbox-only.
pub(super) fn orchestrator_recipient_for_pty(
    state: &AppState,
    pty_session: &str,
) -> Option<String> {
    if state.orchestrator_peers.contains(pty_session) {
        Some(pty_session.to_string())
    } else {
        state.orchestrator_peers.iter().find_map(|peer| {
            let peer_id = peer.key();
            (state.live_pty_for_peer(peer_id).as_deref() == Some(pty_session))
                .then(|| peer_id.clone())
        })
    }
}

pub(super) fn reevaluate_orchestrator_mail_wake(state: &AppState, pty_session: &str) {
    let Some(recipient) = orchestrator_recipient_for_pty(state, pty_session) else {
        return;
    };
    // An idle edge is new evidence, not a repeat of the attempt that failed to
    // start: re-arm before chasing, or a single unclaimable composer silences
    // every later retry for the rest of the session.
    state.rearm_orchestrator_wake_budget(&recipient);
    chase_orchestrator_mail_wake(state, &recipient);
}

/// Re-offer an outstanding wake on the budget the recipient already has. Unlike
/// [`reevaluate_orchestrator_mail_wake`] this grants nothing, so it is what a
/// caller inside one delivery uses to chase its own leftovers.
pub(super) fn chase_orchestrator_mail_wake(state: &AppState, recipient: &str) {
    let Some(needed_through) = state.orchestrator_wake_needed_through(recipient) else {
        return;
    };
    let _ = route_registered_orchestrator_mail(
        state,
        recipient,
        "tuic-orchestrator-mail-notice",
        needed_through,
    );
}

pub(super) fn apply_claimed_injection_outcome(
    state: &AppState,
    session_id: &str,
    text: &str,
    claim: InjectionClaim,
    outcome: InjectionOutcome,
    kind: ClaimedInjectionKind,
) -> InjectionOutcome {
    match &outcome {
        InjectionOutcome::Submitted => {
            commit_injection_claim(state, session_id, claim);
            if state
                .pending_initial_prompts
                .get(session_id)
                .is_some_and(|pending| pending.prompt == text)
            {
                // Delivery finally happened. If the watchdog already told the
                // parent it had not, close that loop rather than leaving the
                // parent holding a failure notice for work that is now running.
                let notified = state
                    .pending_initial_prompts
                    .remove(session_id)
                    .is_some_and(|(_, pending)| pending.notified);
                if let Some(session) = state.session_maps.sessions.get(session_id)
                    && let Some(receipt) = &mut session.lock().launch_receipt
                {
                    receipt.mark_brief_sent();
                }
                if notified {
                    notify_initial_prompt_delivered(state, session_id);
                }
            }
        }
        InjectionOutcome::NotStarted(error) => {
            tracing::debug!(session = %session_id, error, "agent command injection did not start");
            rollback_injection_claim(state, session_id, claim);
        }
        InjectionOutcome::Uncertain(error) => {
            tracing::warn!(session = %session_id, error, "agent command injection outcome uncertain; preserving busy state");
            // The text was typed and its queue entry is gone, so nothing retypes it.
            // Keeping the marker would hold the stage at initial_prompt_pending while
            // the agent works and leave a parent believing a retry is coming.
            if state
                .pending_initial_prompts
                .get(session_id)
                .is_some_and(|pending| pending.prompt == text)
                && state
                    .pending_initial_prompts
                    .remove(session_id)
                    .is_some_and(|(_, pending)| pending.notified)
            {
                notify_initial_prompt_unconfirmed(state, session_id);
            }
            match kind {
                ClaimedInjectionKind::OrchestratorNotice => {
                    mark_orchestrator_notice_uncertain(state, session_id, claim)
                }
                ClaimedInjectionKind::Message => mark_injection_uncertain(state, session_id, claim),
            }
        }
    }
    outcome
}

fn requeue_injection_front(
    state: &AppState,
    session_id: &str,
    injection: crate::state::PendingInjection,
) {
    state
        .pending_injections
        .entry(session_id.to_string())
        .or_default()
        .push_front(injection);
}

/// What actually became of a peer message handed to the terminal path.
///
/// The distinction is the whole point: `Queued` is NOT delivery. The composer was
/// busy, so the message only sits in `pending_injections` until the next BUSY→IDLE
/// transition — and a teardown before that flush drops the queue (see the tombstone
/// cleanup). Collapsing this into "the session still exists" is what let a caller
/// mark a never-typed message `TerminalDispatched`, which the waiter filter then
/// hides, stranding it in the inbox with nothing left to surface it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PtyDelivery {
    /// Written into the composer and submitted, or written ambiguously enough that
    /// a retry would risk duplicating it. Either way the terminal owns it.
    Typed,
    /// Parked in `pending_injections`; nothing reached the terminal yet.
    Queued,
    /// Not an agent, or the session is gone — the terminal path cannot take it.
    Unavailable,
}

/// Type a server-authored notice into a recipient's terminal, waking it. Injects
/// immediately when the recipient is an idle agent; otherwise queues it to flush
/// on the recipient's next BUSY→IDLE transition. No-op for non-agent sessions.
/// Mail wakes and lifecycle notices have an authoritative copy in an inbox; a
/// `nudge_pty` line has none, so dropping it loses it.
///
/// `framed` is a notice, never a peer payload: the payload-free `PEER_MAIL_WAKE`
/// or a child lifecycle summary. Peer `send` content stays in the inbox — see
/// `PendingInjection`.
#[cfg(test)]
pub(crate) fn deliver_notice_to_pty(
    state: &AppState,
    session_id: &str,
    framed: &str,
) -> PtyDelivery {
    deliver_entry_to_pty(
        state,
        session_id,
        crate::state::PendingInjection::notice(framed),
    )
}

/// A child's lifecycle notice describes a live child. Once TUIC records the
/// child's close or exit, only the notice of that end may still reach the
/// parent: the authoritative copies stay in the parent's inbox (story 3240).
fn child_notice_is_current(state: &AppState, entry: &crate::state::PendingInjection) -> bool {
    entry.notice_child().is_none_or(|child| {
        child.ends
            || (child.question.as_deref().is_none_or(|question| {
                crate::agent_health::question_is_current(state, &child.session, question)
            }) && state.session_maps.sessions.contains_key(&child.session)
                && !state.session_maps.exit_codes.contains_key(&child.session)
                && !state.session_maps.exit_reasons.contains_key(&child.session))
    })
}

/// Park a notice behind a busy recipient. A parked notice of the same child
/// with the same text already owes that wake, and an end notice supersedes
/// every earlier notice of its child, so one child never queues a run of
/// parent turns (story 3240).
fn park_notice(state: &AppState, session_id: &str, entry: crate::state::PendingInjection) {
    let mut queue = state
        .pending_injections
        .entry(session_id.to_string())
        .or_default();
    if let Some(child) = entry.notice_child() {
        queue.retain(|queued| {
            queued.notice_child().is_none_or(|parked| {
                parked.session != child.session || !(child.ends || queued.text() == entry.text())
            })
        });
    }
    queue.push_back(entry);
}

fn deliver_entry_to_pty(
    state: &AppState,
    session_id: &str,
    entry: crate::state::PendingInjection,
) -> PtyDelivery {
    // Never queue for a non-agent — shells and dead sessions have no wake path.
    if !session_is_agent(state, session_id) || !child_notice_is_current(state, &entry) {
        return PtyDelivery::Unavailable;
    }
    if is_codex_automatic_entry(is_codex_session(state, session_id), &entry) {
        return PtyDelivery::Unavailable;
    }
    let framed = entry.text().to_owned();
    let framed = framed.as_str();
    // Inbox observation can win after terminal assignment but before this
    // handoff. Do not recreate a wake that the read already cancelled.
    if framed == PEER_MAIL_WAKE && state.mail_wake_is_obsolete(session_id) {
        return PtyDelivery::Typed;
    }
    if let Some(claim) = claim_idle_for_injection(state, session_id) {
        if matches!(
            run_claimed_injection(
                state,
                session_id,
                framed,
                claim,
                ClaimedInjectionKind::Message
            ),
            InjectionOutcome::NotStarted(_)
        ) {
            requeue_injection_front(state, session_id, entry);
            return PtyDelivery::Queued;
        }
        // Submitted, or Uncertain — an ambiguous write must not be retried, so the
        // terminal keeps ownership either way.
        PtyDelivery::Typed
    } else {
        // One parked mail wake covers the whole inbox: the recipient answers it
        // by reading every message. Pushing one per sender would type the same
        // pointer N times and, worse, keep the queue non-empty for N idle
        // windows — the state that blocks `submit`.
        let already_parked = framed == PEER_MAIL_WAKE
            && state
                .pending_injections
                .get(session_id)
                .is_some_and(|queue| queue.iter().any(|entry| entry.text() == PEER_MAIL_WAKE));
        if !already_parked {
            park_notice(state, session_id, entry);
        }
        // CONC-A (story 101-20e3): the should_inject_now read above and this push are
        // not atomic vs a concurrent BUSY→IDLE flush. If the silence timer transitions
        // the session to idle and drains the (still-empty) queue in the window between
        // them, our message would sit queued until the NEXT idle cycle — exactly the
        // auto-wake this feature exists to deliver. Re-flush after enqueuing: if the
        // session went idle during the window, flush_pending_injections (self-guarded
        // by should_inject_now) delivers it ourselves. A double flush is harmless — it
        // drains under a get_mut write lock, so the racing flush that loses just finds
        // an empty queue.
        // Blocking on purpose: the emptiness check below IS the return value.
        flush_pending_injections_blocking(state, session_id);
        // That flush drains the whole queue under a write lock, so an empty queue
        // means everything — ours included — reached the composer. A non-empty
        // queue may still hold this message, and reporting Queued in the ambiguous
        // case is the safe direction: the worst outcome is that teardown later
        // hands a message the waiter can still see, instead of losing it.
        if state
            .pending_injections
            .get(session_id)
            .is_some_and(|queue| !queue.is_empty())
        {
            PtyDelivery::Queued
        } else {
            PtyDelivery::Typed
        }
    }
}

/// Settle wake ownership from what the terminal path actually did.
///
/// `Queued` deliberately does nothing, and that is the fix: the message stays
/// `TerminalPending`, which is the truthful state — the terminal owns it and will
/// type it on the next idle transition, but nothing has been typed yet. Marking it
/// `TerminalDispatched` here (as every call site used to, because the old boolean
/// only meant "the session exists") claimed a delivery that had not happened.
pub(crate) fn settle_terminal_delivery(
    state: &AppState,
    tuic_session: &str,
    message_id: &str,
    outcome: PtyDelivery,
) {
    match outcome {
        PtyDelivery::Typed => state.mark_terminal_delivery_dispatched(tuic_session, message_id),
        PtyDelivery::Queued => {}
        PtyDelivery::Unavailable => state.release_terminal_delivery(tuic_session, message_id),
    }
}

/// Deliver only while the recipient still has a managed PTY and agent state.
/// Reports what the terminal path actually did, so the caller can keep wake
/// ownership only for a message that truly reached the composer. `Unavailable`
/// means teardown won the race and the authoritative inbox copy must stay
/// available to `agent wait`.
pub(crate) fn deliver_notice_to_managed_pty(
    state: &AppState,
    session_id: &str,
    framed: &str,
) -> PtyDelivery {
    deliver_entry_to_managed_pty(
        state,
        session_id,
        crate::state::PendingInjection::notice(framed),
    )
}

fn deliver_entry_to_managed_pty(
    state: &AppState,
    session_id: &str,
    entry: crate::state::PendingInjection,
) -> PtyDelivery {
    let available = state.session_maps.sessions.contains_key(session_id)
        && state
            .session_maps
            .session_states
            .get(session_id)
            .is_some_and(|session| session.agent_type.is_some());
    if !available {
        return PtyDelivery::Unavailable;
    }
    let outcome = deliver_entry_to_pty(state, session_id, entry);
    // Teardown can still win between the check above and the write.
    if state.session_maps.sessions.contains_key(session_id) {
        outcome
    } else {
        PtyDelivery::Unavailable
    }
}

/// `flush_pending_injections_blocking` off the calling thread.
///
/// This is the entry point for every caller that runs on a tokio worker — the
/// session-state accumulator, the silence timer, desktop input bookkeeping.
/// The flush waits for agent acknowledgement as well as the Enter gaps. Give
/// each pending session its own worker so one silent agent cannot delay a
/// different session or ordered lifecycle notices on `INJECTION_QUEUE`.
/// Each idle edge with pending input may start another short-lived worker;
/// there is no global thread cap. A blocked claim returns immediately, while
/// the successful claim waits for the agent-specific acknowledgement bound.
///
/// Callers that must observe the result before returning — `deliver_notice_to_pty`
/// reads the queue to tell `Typed` from `Queued` — call the blocking form directly.
/// The OSC reader schedules this only after it publishes the current chunk;
/// confirmation needs that reader to remain free for the child's next chunk.
pub(crate) fn flush_pending_injections(
    state: &Arc<AppState>,
    session_id: &str,
) -> Option<std::thread::JoinHandle<()>> {
    if state
        .pending_injections
        .get(session_id)
        .is_none_or(|pending| pending.is_empty())
    {
        return None;
    }
    let state = Arc::clone(state);
    let session_id = session_id.to_string();
    match std::thread::Builder::new()
        .name("tuic-queued-submit".into())
        .spawn(move || flush_pending_injections_blocking(&state, &session_id))
    {
        Ok(worker) => Some(worker),
        Err(error) => {
            tracing::error!(%error, "queued injection worker could not start");
            None
        }
    }
}

/// Codex can swallow the Enter of a queued command (paste-burst suppression)
/// and keep the text in its composer. True when the tail of `text` is still on
/// the tracked screen, or a paste placeholder holds the composer. Only Codex is probed:
/// an Enter on its empty composer is a no-op, so a stale echo of already-submitted text costs nothing.
pub(crate) fn composer_retains_text(state: &AppState, session_id: &str, text: &str) -> bool {
    let is_codex = state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.agent_type.as_deref() == Some("codex"));
    if !is_codex {
        return false;
    }
    let squash = |value: &str| {
        value
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
    };
    let squashed = squash(text);
    let chars: Vec<char> = squashed.chars().collect();
    let tail: String = chars[chars.len().saturating_sub(COMPOSER_TAIL_CHARS)..]
        .iter()
        .collect();
    if tail.is_empty() {
        return false;
    }
    state.grid.vt_log_buffers.get(session_id).is_some_and(|vt| {
        // Copy the rows so composer matching and normalization run without the VT lock.
        let rows = vt.lock().screen_rows();
        squash(&composer_rows(&rows).join("\n")).contains(&tail)
            || composer_holds_paste_placeholder(&rows)
    })
}

/// A long paste collapses to a placeholder that never shows the text. It sits inline
/// in a wrapped composer, on a continuation row rather than the `›` row. With a live
/// `›` row found, only that composer block counts (a stale placeholder in history
/// must not draw a second Enter). A composer wrapped past the prompt window has no
/// findable `›` row, so the bottom rows are searched instead.
pub(super) fn composer_holds_paste_placeholder(rows: &[String]) -> bool {
    composer_rows(rows)
        .iter()
        .any(|row| row.contains(CODEX_PASTE_PLACEHOLDER))
}

/// The rows that can hold the composer text. With a live `›` row found, only its
/// block counts: Codex echoes accepted text as `› <text>` in the transcript above
/// an empty composer, and that echo is not retained text. A composer wrapped past
/// the prompt window has no findable `›` row, so the bottom rows are used instead.
fn composer_rows(rows: &[String]) -> Vec<&str> {
    if let Some(prompt) = find_codex_prompt_row(rows) {
        return rows[prompt..]
            .iter()
            .enumerate()
            .take_while(|(offset, row)| *offset == 0 || !row.trim().is_empty())
            .map(|(_, row)| row.as_str())
            .collect();
    }
    let mut bottom: Vec<&str> = rows
        .iter()
        .rev()
        .filter(|row| !row.trim().is_empty())
        .take(COMPOSER_BOTTOM_ROWS)
        .map(String::as_str)
        .collect();
    bottom.reverse();
    bottom
}

/// What Codex shows in its composer in place of a long pasted text.
const CODEX_PASTE_PLACEHOLDER: &str = "[Pasted Content";

/// Non-empty bottom rows searched for the paste placeholder: a wrapped composer plus its footer.
const COMPOSER_BOTTOM_ROWS: usize = 8;

/// Number of trailing characters of a queued command searched for on screen.
const COMPOSER_TAIL_CHARS: usize = 32;

/// One bare Enter for a composer that still holds the queued text after an
/// unconfirmed submission. Never repeated: the caller reports uncertainty when
/// this returns false.
pub(super) fn retry_enter_for_retained_composer(
    state: &AppState,
    session_id: &str,
    text: &str,
    initial_screen: &'static str,
) -> bool {
    let transaction = state.input_transaction(session_id);
    let _input = transaction.lock();
    if !composer_retains_text(state, session_id, text) {
        return false;
    }
    let Some(writer) = state.pty_writer(session_id) else {
        return false;
    };
    let offset = state
        .session_maps
        .output_buffers
        .get(session_id)
        .map(|buffer| buffer.lock().total_written)
        .unwrap_or(0);
    {
        let mut writer = writer.lock();
        {
            let mut revision = state
                .session_maps
                .composer_revisions
                .entry(session_id.into())
                .or_insert((0, true));
            revision.0 += 1;
            revision.1 = false;
        }
        state.retire_turn_interrupt(session_id);
        if write_all_with_progress(writer.as_mut(), b"\r", 0).is_err() || writer.flush().is_err() {
            return false;
        }
    }
    if let Some(mut revision) = state.session_maps.composer_revisions.get_mut(session_id) {
        revision.1 = true;
    }
    wait_for_queued_submission(state, session_id, offset, initial_screen)
}

/// A PTY write only proves that Enter reached the master. Wait for output from
/// the child and a working-screen or agent-hook signal before settling a queued
/// command. A silent or unrecognised composer remains uncertain, so its text
/// cannot be automatically replayed into a possibly active turn.
fn wait_for_queued_submission(
    state: &AppState,
    session_id: &str,
    offset: u64,
    initial_screen: &'static str,
) -> bool {
    if !state.grid.vt_log_buffers.contains_key(session_id)
        || !state.session_maps.output_buffers.contains_key(session_id)
    {
        return false;
    }
    let agent_type = state
        .session_maps
        .session_states
        .get(session_id)
        .and_then(|session| session.agent_type.clone());
    let profile = agent_submit_profile(agent_type.as_deref());
    let confirmation_window = if matches!(agent_type.as_deref(), Some("codex" | "claude")) {
        DELAYED_AGENT_QUEUED_SUBMISSION_CONFIRMATION
    } else {
        std::time::Duration::from_secs(1)
    };
    let deadline = std::time::Instant::now() + confirmation_window;
    loop {
        let output_advanced = state
            .session_maps
            .output_buffers
            .get(session_id)
            .is_some_and(|buffer| buffer.lock().total_written > offset);
        if output_advanced {
            let hook_busy = state
                .session_maps
                .silence_states
                .get(session_id)
                .is_some_and(|silence| {
                    let silence = silence.lock();
                    silence.busy_source_is("hook-busy")
                        || silence.last_hook_busy_offset.is_some_and(|at| at >= offset)
                });
            let screen_state = agent_submission_ack_kind(state, session_id);
            let fresh_working_transition = state
                .session_maps
                .silence_states
                .get(session_id)
                .is_some_and(|silence| {
                    let silence = silence.lock();
                    silence.last_ready_screen_offset > offset
                        && silence.last_working_screen_offset > silence.last_ready_screen_offset
                });
            // A Working screen recorded after the Enter boundary proves the turn
            // started even when a later screen (question overlay, ready) already
            // replaced it before this observer ran.
            let working_since_enter = state
                .session_maps
                .silence_states
                .get(session_id)
                .is_some_and(|silence| silence.lock().last_working_screen_offset > offset);
            let screen_confirms = match profile.confirmation {
                SubmitConfirmation::WorkingScreen if initial_screen != "working_screen" => {
                    screen_state == "working_screen" || working_since_enter
                }
                SubmitConfirmation::WorkingScreen => {
                    screen_state == "working_screen" && fresh_working_transition
                }
                SubmitConfirmation::HookOnly | SubmitConfirmation::LegacyWrite => false,
            };
            if hook_busy || screen_confirms {
                return true;
            }
        }
        if !state.session_maps.sessions.contains_key(session_id) {
            return false;
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return false;
        }
        std::thread::sleep((deadline - now).min(std::time::Duration::from_millis(25)));
    }
}

/// Output-ring position of a session: the boundary that a later busy edge of
/// the agent is compared with.
pub(crate) fn output_offset(state: &AppState, session_id: &str) -> u64 {
    state
        .session_maps
        .output_buffers
        .get(session_id)
        .map(|buffer| buffer.lock().total_written)
        .unwrap_or(0)
}

/// True when the agent itself started a turn after `offset`: its own output
/// moved, and a native busy hook or a Working screen was recorded past the
/// boundary. The same evidence confirms a queued submission. TUIC's own
/// submission bookkeeping is not evidence (story 3015).
pub(crate) fn agent_turn_started_after(state: &AppState, session_id: &str, offset: u64) -> bool {
    output_offset(state, session_id) > offset
        && state
            .session_maps
            .silence_states
            .get(session_id)
            .is_some_and(|silence| {
                let silence = silence.lock();
                silence.last_hook_busy_offset.is_some_and(|at| at >= offset)
                    || silence.last_working_screen_offset > offset
            })
}

/// Why a mail wake typed or queued for an idle agent started no turn.
pub(crate) fn mail_wake_failure_reason(state: &AppState, session_id: &str) -> &'static str {
    if !state.session_maps.sessions.contains_key(session_id)
        || state.session_maps.exit_codes.contains_key(session_id)
    {
        return "exited";
    }
    let awaiting = state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.awaiting_input);
    if state
        .pending_injections
        .get(session_id)
        .is_some_and(|queue| queue.iter().any(|entry| entry.text() == PEER_MAIL_WAKE))
    {
        return if awaiting {
            "awaiting_input"
        } else {
            "agent_not_ready"
        };
    }
    if state
        .session_maps
        .silence_states
        .get(session_id)
        .is_some_and(|silence| silence.lock().injection_delivery_uncertain)
    {
        return "composer_not_confirmed";
    }
    "no_turn_started"
}

/// The other background completions that wait with `head`, in queue order. One model
/// turn reads them all; one turn for each delays the last by the length of the queue.
/// Empty unless `head` is a completion itself. The origin decides, never the text, so a
/// command of a person stays in the queue, in its order.
fn take_waiting_completions(
    queue: &mut std::collections::VecDeque<crate::state::PendingInjection>,
    head: &crate::state::PendingInjection,
) -> Vec<crate::state::PendingInjection> {
    let Some(origin) = head.automatic_origin() else {
        return Vec::new();
    };
    let (joined, rest): (Vec<_>, Vec<_>) = queue
        .drain(..)
        .partition(|entry| entry.automatic_origin() == Some(origin) && !entry.held_for_codex());
    queue.extend(rest);
    joined
}

/// Drain and inject any messages queued for a session that can receive them now.
/// Self-guarded by `should_inject_now`: skips (leaves queued) unless the session
/// is an idle agent not blocked on a confident question, so a peer message never
/// answers a user-facing approval prompt and never corrupts a busy TUI. Called
/// from the BUSY→IDLE transition, the post-enqueue race re-check, and the
/// unblock path when a confident question clears while the agent is idle.
pub(crate) fn flush_pending_injections_blocking(state: &AppState, session_id: &str) {
    if state
        .pending_injections
        .get(session_id)
        .is_none_or(|pending| pending.is_empty())
    {
        return;
    }
    // Order the short claim/pop boundary with explicit Send now. Release before
    // confirmation so native answers and raw input can still take the composer.
    let transaction = state.input_transaction(session_id);
    let input = transaction.lock();
    if state.session_maps.steering_sessions.contains(session_id) {
        return;
    }
    // A failed write can put a notice back after the inbox read removed the
    // queued copy. Revalidate on flush, rather than waking for already-read mail.
    if state.mail_wake_is_obsolete(session_id)
        && let Some(mut queue) = state.pending_injections.get_mut(session_id)
    {
        queue.retain(|entry| entry.text() != PEER_MAIL_WAKE);
    }
    // Recheck under the existing input transaction: arrival-time admission
    // cannot authorize delivery after Escape or a later explicit turn.
    // A notice parked while its child lived is stale once the child ended.
    // Child snapshots read this map too; validate without a queue shard guard.
    let queued = state
        .pending_injections
        .get(session_id)
        .map(|queue| queue.clone())
        .unwrap_or_default();
    let stale: std::collections::HashSet<_> = queued
        .iter()
        .filter(|entry| {
            !child_notice_is_current(state, entry)
                || entry.automatic_origin().is_some_and(|origin| {
                    !automatic_completion_is_current(state, session_id, origin)
                })
        })
        .map(|entry| entry.id())
        .collect();
    if !stale.is_empty()
        && let Some(mut queue) = state.pending_injections.get_mut(session_id)
    {
        queue.retain(|entry| !stale.contains(&entry.id()));
    }
    let queued_before = queued_command_count(state, session_id);
    let snapshot = state.session_state_with_shell(session_id);
    let agent_state = snapshot
        .as_ref()
        .and_then(|session| session.agent_state.as_deref())
        .unwrap_or("unknown");
    let shell_state = snapshot
        .as_ref()
        .and_then(|session| session.shell_state.as_deref())
        .unwrap_or("unknown");
    // Bind the permission to this exact entry. A concurrent removal must
    // not transfer a user reply's permission to a server-authored notice.
    // While the agent refused its turn, automated entries cannot drain, so the
    // first user command goes ahead of them instead of waiting behind them.
    let refused = agent_refused_turn(state, session_id);
    let codex = is_codex_session(state, session_id);
    if codex && let Some(mut queue) = state.pending_injections.get_mut(session_id) {
        for entry in queue.iter_mut() {
            entry.hold_completion_for_codex();
        }
    }
    let Some((head_id, queued_user_command)) =
        state.pending_injections.get(session_id).and_then(|queue| {
            let is_user = |entry: &&crate::state::PendingInjection| {
                matches!(entry, crate::state::PendingInjection::UserCommand { .. })
            };
            let eligible = || {
                queue.iter().filter(|entry| {
                    queued_entry_hold_reason(state, session_id, codex, entry).is_none()
                })
            };
            let head = if refused {
                eligible().find(is_user).or_else(|| eligible().next())
            } else {
                eligible().next()
            };
            head.map(|head| (head.id(), is_user(&head)))
        })
    else {
        return;
    };
    let claim = match claim_idle_for_submission(state, session_id, false, queued_user_command) {
        Some(claim) => claim,
        None => {
            let defer_reason = if !session_is_agent(state, session_id) {
                "not_agent"
            } else if shell_state != "idle" {
                "shell_not_idle"
            } else if !idle_is_confirmed(state, session_id) {
                "idle_unconfirmed"
            } else if blocked_on_confident_question(state, session_id) {
                "confident_question"
            } else if has_partial_user_input(state, session_id) {
                "partial_composer"
            } else {
                "claim_lost"
            };
            tracing::info!(
                session_id,
                agent_state,
                shell_state,
                defer_reason,
                queued_before,
                queued_after = queued_before,
                typed = "no",
                submitted = false,
                enter_separate = "not_sent",
                "queue delivery attempt deferred"
            );
            return;
        }
    };
    let codex = is_codex_session(state, session_id);
    let pending = state
        .pending_injections
        .get_mut(session_id)
        .and_then(|mut queue| {
            let index = queue.iter().position(|entry| entry.id() == head_id)?;
            (queued_entry_hold_reason(state, session_id, codex, &queue[index]).is_none()
                && (refused
                    || queue.iter().take(index).all(|entry| {
                        queued_entry_hold_reason(state, session_id, codex, entry).is_some()
                    })))
            .then(|| {
                let head = queue.remove(index)?;
                let joined = take_waiting_completions(&mut queue, &head);
                Some((head, joined))
            })
            .flatten()
        });
    let Some((mut injection, mut joined)) = pending else {
        rollback_injection_claim(state, session_id, claim);
        tracing::info!(
            session_id,
            agent_state,
            shell_state,
            queued_before,
            queued_after = queued_command_count(state, session_id),
            typed = "no",
            submitted = false,
            enter_separate = "not_sent",
            "queue delivery attempt lost to another flush"
        );
        return;
    };
    drop(input);
    let joined_completions = joined.len();
    let text = std::iter::once(&injection)
        .chain(&joined)
        .map(|entry| entry.text())
        .collect::<Vec<_>>()
        .join("\n");
    let (outcome, enter_retry) = submit_and_confirm(
        state,
        session_id,
        &text,
        injection.automatic_origin(),
        injection.held_question(),
    );
    if matches!(&outcome, InjectionOutcome::NotStarted(reason) if reason == CODEX_AUTOMATIC_PENDING)
    {
        injection.hold_completion_for_codex();
        for entry in &mut joined {
            entry.hold_completion_for_codex();
        }
    }
    let outcome = apply_claimed_injection_outcome(
        state,
        session_id,
        &text,
        claim,
        outcome,
        ClaimedInjectionKind::Message,
    );
    // The end of a `tuic bg` job uses the same queue, but it is not an answer.
    if queued_user_command
        && injection.automatic_origin().is_none()
        && matches!(outcome, InjectionOutcome::Submitted)
    {
        state.settle_declared_question(session_id, injection.declared_question());
    }
    let (typed, submitted, enter_separate) = match outcome {
        InjectionOutcome::Submitted => ("yes", true, "sent"),
        InjectionOutcome::NotStarted(_) => ("no", false, "not_sent"),
        InjectionOutcome::Uncertain(_) => ("uncertain", false, "uncertain"),
    };
    if matches!(outcome, InjectionOutcome::NotStarted(_))
        && injection
            .automatic_origin()
            .is_none_or(|origin| automatic_completion_is_current(state, session_id, origin))
    {
        for entry in joined.into_iter().rev() {
            requeue_injection_front(state, session_id, entry);
        }
        requeue_injection_front(state, session_id, injection);
    }
    if let InjectionOutcome::Uncertain(ref reason) = outcome {
        let title = "Agent input was not confirmed";
        let message = format!(
            "Do not retype this message. Check the agent transcript and composer; if the text remains in the composer, press Enter once. {reason}"
        );
        emit_session_toast(state, session_id, title, message, "error");
    }
    tracing::info!(
        session_id,
        agent_state,
        shell_state,
        queued_before,
        queued_after = queued_command_count(state, session_id),
        typed,
        submitted,
        enter_separate,
        enter_retry,
        joined_completions,
        "queue delivery attempt"
    );
}

/// Everything still parked for a session, of any kind.
///
/// Counting only `UserCommand` here is what made a stuck queue undiagnosable: a
/// single server entry blocked `submit` with `queued_commands_pending` while the
/// Compose badge read 0 and the listing was empty, so there was nothing to see
/// and nothing to delete. Every parked entry is now counted, listed and
/// removable; `kind` is what tells them apart.
pub(crate) fn queued_command_count(state: &AppState, session_id: &str) -> usize {
    state
        .pending_injections
        .get(session_id)
        .map(|queue| queue.len())
        .unwrap_or(0)
}

/// One parked entry, as the Compose panel lists it.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct QueuedCommand {
    pub id: u64,
    pub text: String,
    /// `user_command`, `notice` or `initial_prompt` — see `PendingInjection`.
    pub kind: &'static str,
    /// What Send now does for this harness; absent when it has no Send now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub send_now: Option<SendNowMode>,
    /// A deliberate hold, not an idle gate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_reason: Option<&'static str>,
}

/// Supported steer actions all interrupt; no harness may use plain busy Enter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SendNowMode {
    Interrupt,
}

pub(crate) fn send_now_mode(agent_type: Option<&str>) -> Option<SendNowMode> {
    match agent_type {
        Some("claude" | "codex" | "ego") => Some(SendNowMode::Interrupt),
        _ => None,
    }
}

fn declared_question_is_current(
    state: &AppState,
    session_id: &str,
    expected: Option<&crate::state::DeclaredQuestion>,
) -> bool {
    expected.is_none_or(|expected| {
        state
            .session_maps
            .session_states
            .get(session_id)
            .is_some_and(|session| {
                session
                    .declared_question
                    .as_ref()
                    .is_none_or(|question| question.id == expected.id)
            })
    })
}

fn queued_entry_hold_reason(
    state: &AppState,
    session_id: &str,
    codex: bool,
    entry: &crate::state::PendingInjection,
) -> Option<&'static str> {
    if is_codex_automatic_entry(codex, entry) {
        Some(CODEX_AUTOMATIC_PENDING)
    } else if !declared_question_is_current(state, session_id, entry.held_question()) {
        Some("question_changed")
    } else {
        None
    }
}

/// Everything still parked, in delivery order.
pub(crate) fn list_queued_commands(state: &AppState, session_id: &str) -> Vec<QueuedCommand> {
    let send_now = send_now_mode(
        state
            .session_maps
            .session_states
            .get(session_id)
            .and_then(|session| session.agent_type.clone())
            .as_deref(),
    );
    let codex = is_codex_session(state, session_id);
    state
        .pending_injections
        .get(session_id)
        .map(|queue| {
            queue
                .iter()
                .map(|entry| {
                    let held_reason = queued_entry_hold_reason(state, session_id, codex, entry);
                    let held = held_reason.is_some();
                    QueuedCommand {
                        id: entry.id(),
                        text: entry.text().to_string(),
                        kind: if held && entry.automatic_origin().is_some() {
                            "notice"
                        } else {
                            entry.kind()
                        },
                        send_now: if held { None } else { send_now },
                        held_reason,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Drop a single parked entry by id. Returns false when the id is unknown —
/// the entry may have been typed already, which is not an error for the caller.
fn take_queued_command(
    state: &AppState,
    session_id: &str,
    id: u64,
) -> Option<crate::state::PendingInjection> {
    let mut queue = state.pending_injections.get_mut(session_id)?;
    let index = queue.iter().position(|entry| entry.id() == id)?;
    queue.remove(index)
}

pub(crate) fn remove_queued_command(state: &AppState, session_id: &str, id: u64) -> bool {
    take_queued_command(state, session_id, id).is_some()
}

/// Transfer a selected entry out of the FIFO into the shared forced-steer flow.
/// Only a refusal before payload bytes restores it; uncertain writes never retry.
pub(crate) fn send_queued_command_now(
    state: &AppState,
    session_id: &str,
    id: u64,
) -> Result<bool, String> {
    let transaction = state.input_transaction(session_id);
    let (reservation, entry) = {
        let _input = transaction.lock();
        let codex = is_codex_session(state, session_id);
        let held = state.pending_injections.get(session_id).and_then(|queue| {
            queue
                .iter()
                .find(|entry| entry.id() == id)
                .map(|entry| queued_entry_hold_reason(state, session_id, codex, entry))
        });
        match held {
            None => return Ok(false),
            Some(Some(reason)) => return Err(reason.into()),
            Some(None) => {}
        }
        let reservation = reserve_steer(state, session_id).map_err(str::to_string)?;
        let Some(entry) = take_queued_command(state, session_id, id) else {
            return Ok(false);
        };
        (reservation, entry)
    };
    let user_command = matches!(entry, crate::state::PendingInjection::UserCommand { .. });
    match deliver_reserved_steer(
        &reservation,
        entry.text(),
        user_command,
        entry.held_question(),
    ) {
        Ok(()) => {
            if user_command && entry.automatic_origin().is_none() {
                state.settle_declared_question(session_id, entry.declared_question());
            }
            Ok(true)
        }
        Err("write_uncertain") => Err(format!(
            "Steer delivery is uncertain. Check the CLI before retrying. Prompt: {}",
            entry.text()
        )),
        Err(reason) => {
            state
                .pending_injections
                .entry(session_id.to_string())
                .or_default()
                .push_front(entry);
            Err(format!(
                "Steer refused ({reason}). The prompt stays queued."
            ))
        }
    }
}

/// What the idle gate did with a user-composed command.
#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct EnqueuedCommand {
    /// The completion lost wake authority; its runner retains the log and receipt.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub retained: bool,
    /// Accepted now or recognized as an earlier keyed acceptance; not a PTY receipt.
    pub accepted: bool,
    /// The agent was already idle, so the text was typed and submitted at once.
    pub typed: bool,
    /// Commands still waiting, this one included when `typed` is false.
    pub queued: usize,
}

/// Route a user-composed command through the same idle gate peer messages use:
/// typed immediately when the agent is idle, otherwise parked until the next
/// BUSY→IDLE transition. This is the whole point of the Compose panel's enqueue
/// action — the user wants the text delivered *without* steering a running turn.
///
/// The command is always appended before the flush, never handed straight to
/// `deliver_notice_to_pty`: injecting ahead of any accepted peer message or
/// Compose command would reorder delivery. `flush_pending_injections_blocking` pops one
/// typed entry and leaves the session BUSY, so the shared queue drains one item
/// per idle transition and stays FIFO across both producers. Background completions
/// are the exception: see `take_waiting_completions`.
///
/// Agent sessions only (see `session_is_agent`). Keyed retries are recognized
/// atomically with append; keys remain recent after the FIFO drains.
pub(crate) fn enqueue_user_command(
    state: &AppState,
    session_id: &str,
    text: &str,
    idempotency_key: Option<&str>,
) -> Result<EnqueuedCommand, String> {
    enqueue_command_with_origin(state, session_id, text, idempotency_key, None, false)
}

/// Only an explicit answer may wait for its original question instead of a new one.
pub(crate) fn enqueue_declared_reply(
    state: &AppState,
    session_id: &str,
    text: &str,
    idempotency_key: Option<&str>,
) -> Result<EnqueuedCommand, String> {
    enqueue_command_with_origin(state, session_id, text, idempotency_key, None, true)
}

pub(crate) fn enqueue_automatic_completion(
    state: &AppState,
    session_id: &str,
    text: &str,
    idempotency_key: Option<&str>,
    origin: &str,
) -> Result<EnqueuedCommand, String> {
    if origin.is_empty() || origin.len() > 128 {
        return Err("Invalid automatic completion origin".into());
    }
    enqueue_command_with_origin(
        state,
        session_id,
        text,
        idempotency_key,
        Some(origin),
        false,
    )
}

fn automatic_completion_is_current(state: &AppState, session_id: &str, origin: &str) -> bool {
    state
        .session_maps
        .session_states
        .get(session_id)
        .is_some_and(|session| session.background_wake_origin.0 == origin)
}

fn enqueue_command_with_origin(
    state: &AppState,
    session_id: &str,
    text: &str,
    idempotency_key: Option<&str>,
    origin: Option<&str>,
    hold_for_question: bool,
) -> Result<EnqueuedCommand, String> {
    if origin.is_some_and(|origin| !automatic_completion_is_current(state, session_id, origin)) {
        return Ok(EnqueuedCommand {
            accepted: true,
            typed: false,
            retained: true,
            queued: queued_command_count(state, session_id),
        });
    }
    if let Some(key) = idempotency_key
        && (key.is_empty() || key.len() > 128)
    {
        return Err("Invalid idempotency key".into());
    }
    if text.trim().is_empty() {
        return Err("Command text is empty".to_string());
    }
    if !state.session_maps.sessions.contains_key(session_id) {
        return Err("Session not found".to_string());
    }
    if !session_is_agent(state, session_id) {
        return Err("Session is not running an agent".to_string());
    }
    let mut command = match origin {
        Some(origin) => crate::state::PendingInjection::automatic_completion(text, origin),
        None => crate::state::PendingInjection::user_command(text),
    };
    if origin.is_none() {
        command.bind_declared_question(
            state
                .session_maps
                .session_states
                .get(session_id)
                .and_then(|session| session.declared_question.clone()),
            hold_for_question,
        );
    }
    if origin.is_some() && is_codex_session(state, session_id) {
        command.hold_completion_for_codex();
    }
    let (typed, queued) = if let Some(key) = idempotency_key {
        // Hold this per-session entry only through append, never through the
        // blocking flush. Concurrent retries cannot both reserve the same key.
        let mut keys = state
            .recent_queue_keys
            .entry(session_id.to_string())
            .or_default();
        if let Some(recent) = keys.iter().find(|recent| recent.key == key) {
            if let Some(reply) = &recent.reply
                && reply["submitted"] != true
            {
                return Err(reply["detail"]
                    .as_str()
                    .unwrap_or(
                        "The previous send is still being checked. Retry with the same draft.",
                    )
                    .to_owned());
            }
            return Ok(EnqueuedCommand {
                retained: false,
                accepted: true,
                typed: false,
                queued: queued_command_count(state, session_id),
            });
        }
        let id = command.id();
        state
            .pending_injections
            .entry(session_id.to_string())
            .or_default()
            .push_back(command);
        // Bounded in-memory retry window: 128 completions per live PTY.
        if keys.len() == 128 {
            keys.pop_front();
        }
        keys.push_back(crate::state::CommandAcceptance {
            key: key.to_string(),
            reply: None,
        });
        drop(keys);
        flush_pending_injections_blocking(state, session_id);
        let still_parked = state
            .pending_injections
            .get(session_id)
            .is_some_and(|queue| queue.iter().any(|entry| entry.id() == id));
        (!still_parked, queued_command_count(state, session_id))
    } else {
        let (_, typed, queued) = append_and_flush(state, session_id, command);
        (typed, queued)
    };
    // Publish from the post-flush queue, even if the PTY stays silent.
    state.touch_session_inputs(session_id);
    // Read per entry: a refused agent types this command ahead of a parked
    // automated wake, so a non-empty queue does not mean it is still parked.
    // A stop that rotated the origin before delivery drops the parked entry.
    let retained = !typed
        && origin.is_some_and(|origin| !automatic_completion_is_current(state, session_id, origin));
    Ok(EnqueuedCommand {
        retained,
        accepted: true,
        typed,
        queued,
    })
}

/// Transfer the mobile composer's live draft to the existing ready-window queue.
pub(crate) fn enqueue_owned_draft(
    state: &AppState,
    session_id: &str,
    text: &str,
    expected_draft: &str,
    idempotency_key: Option<&str>,
) -> Result<EnqueuedCommand, String> {
    let transaction = state.input_transaction(session_id);
    let _input = transaction.lock();
    if let Some(key) = idempotency_key {
        if key.is_empty() || key.len() > 128 {
            return Err("Invalid idempotency key".into());
        }
        if state
            .recent_queue_keys
            .get(session_id)
            .is_some_and(|keys| keys.iter().any(|recent| recent.key == key))
        {
            return enqueue_user_command(state, session_id, text, Some(key));
        }
    }
    if text.trim().is_empty() || (idempotency_key.is_none() && text != expected_draft.trim()) {
        return Err("Draft does not match queued text".into());
    }
    if !state.session_maps.sessions.contains_key(session_id) {
        return Err("Session not found".into());
    }
    if !session_is_agent(state, session_id) || blocked_on_confident_question(state, session_id) {
        return Err("Session cannot queue a live draft".into());
    }
    let input_entry = state
        .session_maps
        .input_buffers
        .get(session_id)
        .ok_or_else(|| "Composer draft changed".to_string())?;
    let mut input = input_entry.lock();
    if input.content() != expected_draft {
        return Err("Composer draft changed".into());
    }
    state
        .write_pty_parts(session_id, &[b"\x15"])
        .map_err(|error| format!("Queue state uncertain, check the session: {error}"))?;
    input.feed("\x15");
    drop(input);
    // Release the DashMap guard before the ready gate reads input_buffers.
    drop(input_entry);
    crate::pty_capture::record_input(session_id, b"\x15");
    enqueue_user_command(state, session_id, text, idempotency_key)
        .map_err(|error| format!("Queue state uncertain, check the session: {error}"))
}

/// Append one entry and run the idle gate over the queue.
///
/// Returns the entry's id, whether that entry is the one the flush typed, and
/// how many entries remain. Unkeyed enqueue uses this path; keyed enqueue
/// reserves acceptance with append before invoking the same flush.
/// `typed` is read back per entry rather than from an emptied queue:
/// a command behind a peer notice is still parked even though the flush
/// delivered something.
fn append_and_flush(
    state: &AppState,
    session_id: &str,
    injection: crate::state::PendingInjection,
) -> (u64, bool, usize) {
    let id = injection.id();
    state
        .pending_injections
        .entry(session_id.to_string())
        .or_default()
        .push_back(injection);
    // Blocking on purpose: the counts below are read from the post-flush queue.
    flush_pending_injections_blocking(state, session_id);
    let still_parked = state
        .pending_injections
        .get(session_id)
        .is_some_and(|queue| queue.iter().any(|entry| entry.id() == id));
    (id, !still_parked, queued_command_count(state, session_id))
}

/// Type one hands-free turn into an agent's composer now — busy or idle.
///
/// This is the *only* way hands-free speech reaches a model, and it is not the
/// Compose queue: that queue is for "one message, let the agent work, then the
/// next". Speech behaves like a line the user types by hand into a working
/// agent, which the agent queues or takes mid-turn itself (Boss's rule;
/// parking it until idle measured a median 103 s, max 594 s).
///
/// Two holds remain, and they are the reason this is not a raw write: a
/// confident question or a dialog on the live screen (speech must never answer
/// a permission dialog) and a draft in the composer. A held turn stays with the caller. The write itself
/// is the framed path every injection uses (Ctrl-U, text, a separate Enter).
#[cfg(feature = "dictation")]
pub(crate) fn write_voice_turn(
    state: &AppState,
    session_id: &str,
    text: &str,
) -> Result<VoiceWrite, String> {
    if text.trim().is_empty() {
        return Err("Command text is empty".to_string());
    }
    if !session_accepts_voice(state, session_id) {
        return Err(if state.session_maps.sessions.contains_key(session_id) {
            "Session is not running an agent".to_string()
        } else {
            "Session not found".to_string()
        });
    }
    if blocked_on_confident_question(state, session_id)
        || super::dialog_answer::typed_reply_would_select(state, session_id)
    {
        return Ok(VoiceWrite::Held(VoiceHold::Question));
    }
    if has_partial_user_input(state, session_id) {
        return Ok(VoiceWrite::Held(VoiceHold::Draft));
    }
    let Some(claim) = claim_composer_for_human_input(state, session_id) else {
        return Ok(VoiceWrite::Held(
            if has_partial_user_input(state, session_id) {
                VoiceHold::Draft
            } else {
                VoiceHold::InFlight
            },
        ));
    };
    Ok(
        match run_claimed_injection(
            state,
            session_id,
            text,
            claim,
            ClaimedInjectionKind::Message,
        ) {
            InjectionOutcome::Submitted | InjectionOutcome::Uncertain(_) => {
                // The user speaks: the turn answers what the agent asked.
                crate::progress::answer_from_terminal(state, session_id, text);
                state.answer_declared_question(session_id);
                VoiceWrite::Written
            }
            InjectionOutcome::NotStarted(_) => VoiceWrite::Held(VoiceHold::WriteNotStarted),
        },
    )
}

/// Whether a session can take hands-free speech at all.
///
/// The same two conditions `write_voice_turn` enforces, asked *before* arming
/// so an unsupported target is refused where the user can see it rather than
/// after the first utterance. Deliberately not a "can we reach it somehow"
/// check: an ACP target has no PTY composer, and there is no fallback for it.
#[cfg(feature = "dictation")]
pub(crate) fn session_accepts_voice(state: &AppState, session_id: &str) -> bool {
    state.session_maps.sessions.contains_key(session_id) && session_is_agent(state, session_id)
}

/// Drop everything still waiting for this session. Returns the count removed.
///
/// This is the drain a stuck queue needs: leaving server entries behind meant
/// "Clear" emptied the visible list while the composer stayed blocked on what
/// was left. Nothing here is load-bearing — a dropped mail wake costs at most
/// one `agent action=inbox` (the mail itself never left the inbox), and a
/// dropped initial prompt is still on record in `pending_initial_prompts`.
pub(crate) fn clear_queued_commands(state: &AppState, session_id: &str) -> usize {
    state
        .pending_injections
        .get_mut(session_id)
        .map(|mut queue| {
            let before = queue.len();
            queue.clear();
            before
        })
        .unwrap_or(0)
}

/// Bound the caller's wait, not the kernel operation: a timed-out write may
/// still complete. Never report this as a safe-to-retry rejection.
pub(crate) async fn run_bounded_pty_input<T: Send + 'static>(
    write: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    match tokio::time::timeout(
        std::time::Duration::from_secs(2),
        tokio::task::spawn_blocking(write),
    )
    .await
    {
        Ok(result) => result.map_err(|error| format!("PTY input task failed: {error}"))?,
        Err(_) => Err("PTY input timed out; delivery is uncertain and may still complete. Do not resend automatically; inspect the session or close it.".into()),
    }
}

#[cfg(feature = "desktop")]
pub(super) async fn write_pty_parts_off_thread(
    state: Arc<AppState>,
    session_id: String,
    parts: Vec<String>,
    expected_choice_signature: Option<String>,
) -> Result<(), String> {
    run_bounded_pty_input(move || {
        write_pty_parts_blocking(
            &state,
            &session_id,
            &parts,
            expected_choice_signature.as_deref(),
        )
    })
    .await
}

#[cfg(feature = "desktop")]
fn write_pty_parts_blocking(
    state: &Arc<AppState>,
    session_id: &str,
    parts: &[String],
    expected_choice_signature: Option<&str>,
) -> Result<(), String> {
    // Match HTTP input: wake under the visibility lock even if focusing the tab
    // did not produce another visibility transition after it entered standby.
    crate::background_mode::hidden::record_remote_activity(state, session_id);
    let transaction = state.input_transaction(session_id);
    let _input = transaction.lock();
    let signed = expected_choice_signature.is_some();
    let arrows = super::dialog_answer::live_selection_answer(state, session_id, parts, signed)?;
    let parts = arrows.as_deref().unwrap_or(parts);
    // Keystroke delivery to the PTY: run on the high QoS band so the write (and
    // thus the echo round-trip) isn't starved by a saturating build. Scoped, not
    // a bare raise: this thread comes from the shared blocking pool and goes back
    // into it, so an unrestored bump would promote the pool the terminal is
    // trying to out-schedule.
    let _qos = interactive_io_boost();

    let data_len: usize = parts.iter().map(String::len).sum();
    tracing::trace!(session_id = %session_id, data_len, part_count = parts.len(), "write_pty");
    for data in parts {
        if data.contains("\x1b[?1049")
            || data.contains("\x1b[?1047")
            || data.contains("\x1b[?47l")
            || data.contains("\x1b[?25h")
        {
            tracing::error!(source = "terminal", session_id = %session_id,
                "write_pty received DEC private mode sequences! data({} bytes)={:?}",
                data.len(), data.as_bytes().iter().take(200).collect::<Vec<_>>());
        }
    }

    let byte_parts: Vec<&[u8]> = parts.iter().map(|part| part.as_bytes()).collect();
    let t0 = std::time::Instant::now();
    stamp_input_ms(state, session_id);
    state.write_pty_parts_expected(session_id, &byte_parts, expected_choice_signature)?;
    let total_ms = t0.elapsed().as_millis();
    if total_ms > 100 {
        tracing::warn!(session_id = %session_id, total_ms = %total_ms,
            data_len, part_count = parts.len(), "write_pty SLOW — lock or write blocked");
    }

    for data in parts {
        if crate::pty_capture::is_enabled() {
            let capture_geometry = state.grid.vt_log_buffers.get(session_id).map(|vt| {
                let vt = vt.lock();
                (vt.grid_screen_lines() as u16, vt.grid_columns() as u16)
            });
            crate::pty_capture::record_input_with_geometry(
                session_id,
                data.as_bytes(),
                capture_geometry,
            );
        }
        apply_desktop_input_bookkeeping(
            state,
            session_id,
            data,
            expected_choice_signature.is_some(),
        );
    }

    Ok(())
}

#[cfg(feature = "desktop")]
fn apply_desktop_input_bookkeeping(
    state: &Arc<AppState>,
    session_id: &str,
    data: &str,
    native_choice: bool,
) {
    // Stamp last-input time so the grid ticker can throttle frame sends while
    // the user types under CPU saturation (keeps the WebView thread free for
    // keystroke dispatch + echo).
    record_input_ms(state, session_id);
    let line_input =
        crate::state::choice_input_for_line_buffer(state, session_id, data, native_choice);

    // Feed input through the line buffer to reconstruct user-typed lines.
    // Release both the inner mutex and DashMap entry guard before callbacks
    // below. In particular, flush_pending_injections -> should_inject_now
    // reads input_buffers again; retaining input_entry there self-deadlocks
    // this shard and can park the entire IPC Tokio runtime under load.
    let (actions, buffer_empty, buffer_is_slash) = {
        let input_entry = state
            .session_maps
            .input_buffers
            .entry(session_id.to_string())
            .or_insert_with(|| parking_lot::Mutex::new(InputLineBuffer::new()));
        let mut buf = input_entry.lock();
        let actions = buf.feed(line_input);
        // Two bits, not the line: `content()` here collected the whole typed
        // line into a fresh String on every keystroke, to be dropped below.
        (actions, buf.is_empty(), buf.starts_with('/'))
    };
    let mut line_submitted = false;
    for action in actions {
        match action {
            InputAction::Line(content) => {
                line_submitted = true;
                // Keystroke-reconstructed: no grid context, so no prompt row
                // (line = -1). The OSC 7770 busy path supplies an absolute
                // scrollbar marker when available.
                crate::progress::answer_from_terminal(state, session_id, &content);
                record_submitted_line(state, session_id, content, -1);
            }
            InputAction::Interrupt => {
                line_submitted = true;
                if let Some(ss) = state.session_maps.silence_states.get(session_id) {
                    ss.lock().note_interrupt_requested();
                }
            }
        }
    }
    // Codex advertises Escape as its normal interrupt key. A bare Escape is
    // only intent evidence; it never flips idle until the agent redraws an
    // interrupted/ready prompt. CSI-prefixed navigation keys are excluded.
    if data == "\x1b"
        && let Some(ss) = state.session_maps.silence_states.get(session_id)
    {
        ss.lock().note_interrupt_requested();
    }

    // On any line submit (Enter or Ctrl+C) reset the tool-error dedup
    // memory: the user is explicitly engaging again, so a recurrence of
    // the same failure in a later turn must be allowed to notify.
    // Mirrors `OutputParser`'s reset of `last_api_error_match` on UserInput.
    if line_submitted && let Some(ss) = state.session_maps.silence_states.get(session_id) {
        let mut sl = ss.lock();
        sl.reset_tool_error_memory();
        sl.reset_suggest_memory();
    }

    // Track slash command mode: true when the input buffer starts with /
    // Fallback: when ESC is sent before "/" (TerminalKeybar's handleSlash),
    // the InputLineBuffer consumes "/" as an unknown escape-sequence suffix
    // and never inserts it. Detect bare "/" writes that the buffer missed.
    let in_slash = if line_submitted {
        false
    } else {
        buffer_is_slash || (buffer_empty && data == "/")
    };
    // Look up before inserting: `entry` needs an owned key, so the allocation is
    // paid only when the map entry does not already exist.
    match state.session_maps.slash_mode.get(session_id) {
        Some(flag) => flag.store(in_slash, std::sync::atomic::Ordering::Relaxed),
        None => {
            state
                .session_maps
                .slash_mode
                .entry(session_id.to_string())
                .or_insert_with(|| std::sync::atomic::AtomicBool::new(false))
                .store(in_slash, std::sync::atomic::Ordering::Relaxed);
        }
    }

    if buffer_empty {
        flush_pending_injections(state, session_id);
    }
}
