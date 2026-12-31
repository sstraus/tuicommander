//! Session lifecycle effects shared by typed callers and transport adapters.
use crate::state::{OUTPUT_RING_BUFFER_CAPACITY, VT_LOG_BUFFER_CAPACITY};
use crate::{AppState, OutputRingBuffer, PtySession};
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::Ordering;
#[cfg(feature = "desktop")]
use tauri::Emitter;

/// Why a session must not be suspended now, or None. Ending the PTY mid-turn would
/// cut the agent's work or an unanswered question. The UI applies the same rule to
/// the tab (`suspendRefusal` in src/utils/suspendTerminal.ts).
pub(crate) fn suspend_refusal(ss: &crate::state::SessionState) -> Option<&'static str> {
    if ss.awaiting_input {
        return Some("waiting for input");
    }
    if ss.queued_commands > 0 {
        return Some("queued commands pending");
    }
    if ss.agent_type.is_some() {
        // The snapshot reports a finished turn with a live job as `working` too.
        let working = matches!(ss.agent_state.as_deref(), Some("working" | "starting"))
            && crate::state::SessionActivity::of(ss) != crate::state::SessionActivity::Background;
        if ss.has_pending_background_probe() || working {
            return Some("agent working");
        }
        if ss.background_work {
            return Some("background job running");
        }
    } else if ss.shell_state.as_deref() == Some("busy") {
        return Some("command running");
    }
    None
}

/// The close reason of a suspended session. It has no PTY, so `session_id` is its
/// stable identity. Clients remove the suspended tab only on this reason: every
/// other close can be the end of the PTY that the suspend itself stopped.
pub(crate) const SUSPENDED_CLOSED: &str = "suspended_closed";

/// There is no bus-to-window forwarder, so a close is published on both.
pub(crate) fn emit_session_closed(
    state: &AppState,
    session_id: &str,
    reason: &str,
    agent_type: Option<&str>,
) {
    #[cfg(feature = "desktop")]
    let agent_type = agent_type.map(str::to_owned).or_else(|| {
        state
            .session_maps
            .session_states
            .get(session_id)
            .and_then(|session| session.agent_type.as_deref().map(str::to_owned))
    });
    #[cfg(not(feature = "desktop"))]
    let _ = agent_type;
    state.emit_pty_event(crate::state::AppEvent::SessionClosed {
        session_id: session_id.to_string(),
        reason: reason.to_string(),
    });
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        let _ = app.emit(
            "session-closed",
            serde_json::json!({ "session_id": session_id, "reason": reason, "agent_type": agent_type }),
        );
    }
}

/// Close is idempotent and preserves the post-mortem tombstone.
pub(crate) fn close(state: &Arc<AppState>, session_id: &str, reason: &str) {
    let already_exited = !state.session_maps.sessions.contains_key(session_id)
        && state.grid.vt_log_buffers.contains_key(session_id);
    let _ = crate::pty::close_pty_core_with_reason(state, session_id, false, reason);
    // Closing a post-mortem tab is distinct from ending its former live process.
    if already_exited {
        emit_session_closed(state, session_id, "closed", None);
    }
    // SIMP-1: drain HTML tabs registered by this session and emit close.
    emit_close_html_tabs(state.as_ref(), session_id);
}

pub(crate) fn stop(state: &Arc<AppState>, session_id: &str) -> Result<(), String> {
    if crate::pty::kill_pty_core(state, session_id) {
        // SIMP-1: drain HTML tabs registered by this session and emit close.
        emit_close_html_tabs(state, session_id);
        Ok(())
    } else {
        Err("Session not found".into())
    }
}

/// SIMP-1: Drain registered HTML tabs for a closing/killed/exited session and
/// emit `close-html-tabs` to the frontend. SIL-3: log a warning if the emit
/// fails (don't drop silently — orphan tabs in UI hint at a missing app handle
/// or a broken event channel).
///
/// Shared by `session(close)`, `session(kill)`, and `pty::mark_session_exited`
/// (natural exit) so all three exit paths drain `session_html_tabs` identically.
pub(crate) fn emit_close_html_tabs(state: &AppState, session_id: &str) {
    let Some((_, tab_ids)) = state.session_maps.session_html_tabs.remove(session_id) else {
        return;
    };
    let _ = state.event_bus.send(crate::state::AppEvent::CloseHtmlTabs {
        tab_ids: tab_ids.clone(),
    });
    #[cfg(feature = "desktop")]
    #[allow(clippy::collapsible_if)]
    if let Some(app) = state.app_handle.read().as_ref() {
        if let Err(err) = app.emit("close-html-tabs", serde_json::json!({ "tab_ids": tab_ids })) {
            tracing::warn!(
                source = "session",
                session_id = %session_id,
                tab_count = tab_ids.len(),
                error = %err,
                "failed to emit close-html-tabs — frontend tabs may be orphaned"
            );
        }
    }
}

/// Resolve one PTY without allocating a reverse map. A registered identity
/// takes precedence over the fallback bound under the PTY's own key.
pub(crate) fn live_tuic_session_for_pty(state: &AppState, session_id: &str) -> Option<String> {
    let mut has_fallback = false;
    for entry in state.session_maps.live_pty_by_tuic_session.iter() {
        if entry.value() != session_id {
            continue;
        }
        if entry.key() != session_id {
            return Some(entry.key().clone());
        }
        has_fallback = true;
    }
    has_fallback.then(|| session_id.to_owned())
}

/// Publish PTY creation to the native frontend at the same boundary for both transports.
#[cfg(feature = "desktop")]
pub(crate) fn emit_native_agent_session_created(
    emit: impl FnOnce(&str, serde_json::Value),
    state: &AppState,
    session_id: &str,
    cwd: Option<&str>,
    agent_type: Option<&str>,
    display_name: Option<&str>,
    parent_session: Option<&str>,
) {
    emit(
        "session-created",
        serde_json::json!({
            "session_id": session_id,
            "tuic_session": live_tuic_session_for_pty(state, session_id),
            "cwd": cwd,
            "agent_type": agent_type,
            "display_name": display_name,
            "parent_session": parent_session,
        }),
    );
}

/// Wire a freshly spawned PTY into `AppState`: the session handle, its terminal
/// alias, the spawn metrics, the output ring, the VT screen **at the geometry the
/// PTY was actually opened with**, the idle clock, the grid-watch channel, and
/// the `SessionCreated` broadcast.
///
/// Three spawn paths need exactly this block — `spawn_pty_session`, the MCP
/// `agent spawn` handler, and `POST /agents` — and open-coding it three times let
/// them drift: two built the VT screen at a hardcoded 24x220 while handing the
/// child the caller's rows/cols, so every screen scrape (agent-state detection,
/// choice prompts, the chrome cutoff) parsed a grid the child had never drawn
/// into. Taking `rows`/`cols` here makes that class of mismatch unrepresentable.
///
/// A caller that pre-seeds `session_states` or queues injections must do so
/// **before** calling: this emits `SessionCreated`, and the reader thread the
/// caller starts afterwards is what consumes them.
///
/// Returns the folder of the session under the registered name of its project; a
/// caller announces that one, not the folder it was asked for.
#[expect(
    clippy::too_many_arguments,
    reason = "PTY registration boundary preserves explicit session metadata"
)]
pub(crate) fn register_pty_session(
    state: &AppState,
    session_id: &str,
    mut session: PtySession,
    rows: u16,
    cols: u16,
    agent_type: Option<String>,
    requested_alias: Option<&str>,
    parent_session: Option<String>,
) -> Option<String> {
    for folder in [&mut session.cwd, &mut session.initial_cwd]
        .into_iter()
        .flatten()
    {
        *folder = crate::progress::ownership::registered_folder_name(folder);
    }
    let cwd = session.cwd.clone();
    let display_name = session.display_name.clone();

    state
        .session_maps
        .sessions
        .insert(session_id.to_string(), Mutex::new(session));
    state.metrics.total_spawned.fetch_add(1, Ordering::Relaxed);
    state
        .metrics
        .active_sessions
        .fetch_add(1, Ordering::Relaxed);

    state.session_maps.output_buffers.insert(
        session_id.to_string(),
        Mutex::new(OutputRingBuffer::new(OUTPUT_RING_BUFFER_CAPACITY)),
    );
    state.grid.vt_log_buffers.insert(
        session_id.to_string(),
        Mutex::new(state.new_vt_log_buffer(rows, cols, VT_LOG_BUFFER_CAPACITY)),
    );
    state
        .session_maps
        .last_output_ms
        .insert(session_id.to_string(), std::sync::atomic::AtomicU64::new(0));
    // Without this `GET /sessions/{id}/stream?format=grid` finds no entry and
    // silently closes the socket.
    state
        .grid
        .watch
        .insert(session_id.to_string(), crate::grid_watch::new_grid_watch());

    // Broadcast to SSE/WebSocket consumers before the reader thread starts.
    state.emit_pty_event(crate::state::AppEvent::SessionCreated {
        session_id: session_id.to_string(),
        tuic_session: live_tuic_session_for_pty(state, session_id),
        cwd: cwd.clone(),
        agent_type,
        display_name,
        parent_session,
    });
    // After `SessionCreated`: on the bus a consumer learns that a session exists
    // before an event about it. That ordering holds on the bus only — the desktop
    // `term-alias-assigned` window emit fires here, before either caller's desktop
    // `session-created`, and the UI relies on `terminalsStore.applyAlias`
    // retaining an alias for a session it has not bound yet.
    state.assign_term_alias(session_id, requested_alias);
    cwd
}
