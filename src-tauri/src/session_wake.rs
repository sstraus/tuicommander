//! The shared transition from a retained or standby session to one live PTY.
use crate::{AppState, suspended_sessions};
use axum::Json;
use std::sync::Arc;

const UNKNOWN_CONVERSATION: &str = "The conversation of this suspended agent is unknown, so it was not resumed: the user must open its tab";

/// Resolve durable addresses without treating external ACP peers as terminals.
pub(crate) fn retained(
    reference: &str,
) -> Result<Option<suspended_sessions::SuspendedSession>, String> {
    let matches: Vec<_> = suspended_sessions::list()?
        .into_values()
        .filter(|record| {
            record.tuic_session == reference
                || record.session_id == reference
                || record.alias.as_deref() == Some(reference)
        })
        .collect();
    if matches.len() > 1 {
        return Err("Ambiguous suspended session reference".into());
    }
    Ok(matches.into_iter().next())
}

/// Wake without a person: mail, submit, a queued command. The text goes into the resumed
/// conversation, so an agent resumes only when its saved conversation is verified.
pub(crate) fn ensure_live(state: &Arc<AppState>, reference: &str) -> Result<String, String> {
    wake(state, reference, false)
}

/// The user resumes the tab and sees which conversation opens.
pub(crate) fn resume_for_user(state: &Arc<AppState>, reference: &str) -> Result<String, String> {
    wake(state, reference, true)
}

/// The suspend lock serializes wake and suspend; the live map is checked inside it.
/// A second caller therefore receives the first caller's PTY, not a second spawn.
fn wake(state: &Arc<AppState>, reference: &str, by_user: bool) -> Result<String, String> {
    let _guard = state.suspend_lock.lock();
    let resolved = state
        .resolve_session_ref_checked(reference)?
        .unwrap_or_else(|| reference.into());
    if state.session_maps.sessions.contains_key(&resolved) {
        #[cfg(unix)]
        crate::pty::wake_session(state, &resolved)?;
        return Ok(resolved);
    }
    let record = retained(reference)?.ok_or("Session not found")?;
    let identity = record.tuic_session.as_str();
    // The record outlives the spawn until the agent is ready, so an old PTY key
    // can still reach it while the replacement already runs.
    if let Some(live) = state.live_pty_for_peer(identity) {
        return Ok(live);
    }
    if !std::path::Path::new(&record.cwd).is_dir() {
        return Err(format!(
            "Resume working directory is unavailable: {}",
            record.cwd
        ));
    }
    let command = if record.agent_type.is_some() {
        let resolution = crate::session_resume::resolve(&record.resume_request(state));
        let command = resolution.cmd.ok_or("no resumable agent session")?;
        if !resolution.verified && !by_user {
            return Err(UNKNOWN_CONVERSATION.into());
        }
        Some(command)
    } else {
        None
    };
    if state.session_maps.sessions.len() >= crate::MAX_CONCURRENT_SESSIONS {
        return Err("Max concurrent sessions reached".into());
    }
    // Marks the resume as unproven until `confirm_resumed` retires the record.
    state.hibernated_peers.insert(identity.to_owned());
    let session_id = crate::mcp_http::session::spawn_retained_pty_session(
        state.clone(),
        record.clone(),
        command,
    )
    .map_err(|(_, Json(error))| error.to_string())?;
    state.tasks.rebind_session(&record.session_id, &session_id);
    Ok(session_id)
}

/// The stable identity of a live PTY whose suspended record is still retained.
fn unproven_identity(state: &AppState, session_id: &str) -> Option<String> {
    if state.hibernated_peers.is_empty() {
        return None;
    }
    crate::launch_service::session::live_tuic_session_for_pty(state, session_id)
        .filter(|identity| state.hibernated_peers.contains(identity))
}

/// Session tick: once a resumed session is ready, retire its record off-thread.
pub(crate) fn observe_resumed(state: &Arc<AppState>, session_id: &str) {
    if unproven_identity(state, session_id).is_none()
        || !crate::pty::resumed_session_ready(state, session_id)
    {
        return;
    }
    let (state, session_id) = (state.clone(), session_id.to_owned());
    tokio::task::spawn_blocking(move || {
        if let Err(error) = confirm_resumed(&state, &session_id) {
            tracing::warn!(%session_id, %error, "Cannot retire the record of a resumed session");
        }
    });
}

fn confirm_resumed(state: &Arc<AppState>, session_id: &str) -> Result<(), String> {
    let _guard = state.suspend_lock.lock();
    let Some(identity) = unproven_identity(state, session_id) else {
        return Ok(());
    };
    let running = state
        .session_maps
        .sessions
        .get(session_id)
        .is_some_and(|session| matches!(session.lock()._child.try_wait(), Ok(None)));
    // A Windows host shell outlives an agent that failed to start in it.
    let lost_agent = suspended_sessions::list()?
        .get(&identity)
        .is_some_and(|record| record.agent_type.is_some())
        && state
            .session_maps
            .session_states
            .get(session_id)
            .is_none_or(|session| session.agent_type.is_none());
    if !running || lost_agent {
        return Ok(());
    }
    suspended_sessions::remove(&identity)?;
    state.hibernated_peers.remove(&identity);
    crate::mcp_http::mcp_transport_peer::announce_unread_mail(state, &identity);
    Ok(())
}

/// The resumed process ended by itself before it was ready. Its record is still
/// on disk: publish it before the exit events, so clients keep the tab suspended.
pub(crate) fn republish_failed_resume(state: &AppState, session_id: &str) {
    if state.session_maps.exit_reasons.contains_key(session_id) {
        return;
    }
    let Some(identity) = unproven_identity(state, session_id) else {
        return;
    };
    match suspended_sessions::list() {
        Ok(records) => {
            if let Some(record) = records.get(&identity) {
                state.notify_session_suspended(record);
            }
        }
        Err(error) => {
            tracing::error!(%session_id, %error, "Cannot read the record of a failed resume")
        }
    }
}
