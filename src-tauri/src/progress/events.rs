//! Publication of committed progress entries across application transports.
use crate::AppState;
#[cfg(feature = "desktop")]
use tauri::Emitter;

/// Announce a committed entry on both transports and hand back its receipt.
/// Shared by the reporting tool and `intent:` capture: one entry, one push,
/// whichever half of the journal wrote it.
pub(crate) fn emit_progress_entry(
    state: &AppState,
    entry: crate::progress::ProgressEntry,
) -> crate::progress::ProgressReceipt {
    emit_progress_entry_with_acp(state, entry, None)
}

pub(crate) fn emit_progress_entry_with_acp(
    state: &AppState,
    entry: crate::progress::ProgressEntry,
    acp_session_id: Option<&str>,
) -> crate::progress::ProgressReceipt {
    let receipt = crate::progress::ProgressReceipt { id: entry.id };
    let mut payload = serde_json::json!({ "entry": &entry });
    if let Some(session_id) = acp_session_id {
        payload["acpSessionId"] = serde_json::json!(session_id);
    }
    let repo_path = entry.project.clone();
    // There is no bus→window forwarder: producers dual-emit (AGENTS.md).
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        let _ = app.emit(
            "progress-recorded",
            serde_json::json!({"repo_path": &repo_path, "payload": &payload}),
        );
    }
    let _ = state
        .event_bus
        .send(crate::state::AppEvent::ProgressRecorded { repo_path, payload });
    // A terminal that reports done or hands work off has moved on from any
    // question it raised with `blocked`. The accumulator clears only that
    // source; a later `blocked` re-arms by replacing the question text.
    if matches!(
        entry.kind,
        crate::progress::ProgressKind::Done | crate::progress::ProgressKind::Delegated
    ) && let Some(session_id) = entry.pty_id.as_deref()
        && state.session_maps.sessions.contains_key(session_id)
    {
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: session_id.to_string(),
            parsed: serde_json::json!({"type": "progress-superseded"}).into(),
        });
    }
    receipt
}

/// Journal a spawn or a send as a hand-off between two terminals, for the
/// Progress Flow view.
///
/// Silent on every skip, like `intent:` capture: collection is off, the sender
/// is in no registered project, or the sender is not a terminal. `from_peer` is
/// a peer identity and is walked back to the PTY it runs in.
pub(crate) fn journal_hand_off(
    state: &AppState,
    kind: crate::progress::ProgressKind,
    from_peer: &str,
    to_pty: &str,
    to_name: Option<&str>,
    text: &str,
) {
    let Some(from_pty) = state.live_pty_for_peer(from_peer) else {
        return;
    };
    match crate::progress::record_hand_off(state, kind, &from_pty, to_pty, to_name, text) {
        Ok(entry) => {
            emit_progress_entry(state, entry);
        }
        Err(error) => tracing::debug!(
            source = "progress",
            from = %from_pty,
            to = %to_pty,
            error = %error,
            "hand-off not recorded in the Progress journal"
        ),
    }
}
