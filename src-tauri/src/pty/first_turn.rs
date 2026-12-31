//! Whether a managed child has started its first turn.
//!
//! Until then a quiet screen is not a finished turn: a startup dialog, known or
//! not, can hold the first prompt. Such a child is `starting`, or it waits for
//! the user.

use super::{AgentScreenActivity, SilenceState, startup_dialog};
use crate::state::{AppState, StartupDialogHold};
use std::sync::Arc;
use std::time::Instant;

/// `dialog_kind` of a startup screen that no adapter knows.
pub(super) const UNRECOGNISED: &str = "unrecognised";

/// How long a program may be busy with its own startup before the user hears of it.
/// The recorded waits: Codex 22 to 25 seconds, the sign-in of Antigravity 3 to 8.
pub(super) const STARTUP_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether the first prompt of a managed child is not submitted yet. A prompt
/// that TUIC types is queued until then; its record survives a cleared queue, so
/// the record alone is no proof. Without a queued prompt the proof of a start is a
/// busy hook, a working screen or a ready composer, so only an interactive launch
/// with a first prompt, of an agent with a screen adapter, can be judged.
pub(crate) fn pending(state: &AppState, sid: &str) -> bool {
    let silence = state
        .session_maps
        .silence_states
        .get(sid)
        .map(|entry| Arc::clone(entry.value()));
    match silence {
        Some(silence) => pending_locked(state, sid, &silence.lock()),
        None => state.pending_initial_prompts.contains_key(sid),
    }
}

/// [`pending`] for a caller that holds the lifecycle lock.
pub(super) fn pending_locked(state: &AppState, sid: &str, silence: &SilenceState) -> bool {
    let prompt_queued = state.pending_initial_prompts.contains_key(sid)
        && super::queued_command_count(state, sid) > 0;
    prompt_queued
        || (on_unread_screen(state, sid, silence)
            && silence.last_hook_busy_offset.is_none()
            && silence.last_working_screen_offset == 0)
}

/// Whether an unread screen proves that no composer is there. That needs a screen
/// adapter whose ready composer is a committed capture. OpenCode 2.5.1 is recorded
/// at 80 columns only, so a ready composer of another width can look like an unread
/// screen; the rows of pi are transcribed (#3872-991a).
fn reads_startup_composer(agent_type: Option<&str>) -> bool {
    matches!(
        agent_type,
        Some("claude" | "codex" | "agy" | "grok" | "goose" | "ego")
    )
}

/// A managed child of a known agent whose screen shows neither a composer nor work.
fn on_unread_screen(state: &AppState, sid: &str, silence: &SilenceState) -> bool {
    let expects_first_turn = state
        .managed_first_run
        .get(sid)
        .is_some_and(|managed| managed.expects_first_turn);
    expects_first_turn
        && silence.cached_screen_activity == AgentScreenActivity::Unknown
        && state
            .session_maps
            .session_states
            .get(sid)
            .is_some_and(|session| reads_startup_composer(session.agent_type.as_deref()))
}

/// Whether automated input would reach a startup screen that TUIC cannot read.
pub(super) fn screen_refuses_input(state: &AppState, sid: &str) -> bool {
    let silence = state
        .session_maps
        .silence_states
        .get(sid)
        .map(|entry| Arc::clone(entry.value()));
    silence.is_some_and(|silence| {
        let silence = silence.lock();
        on_unread_screen(state, sid, &silence) && pending_locked(state, sid, &silence)
    })
}

/// Whether a startup dialog still holds the first prompt. A ready composer from
/// before the dialog proves nothing: after the dialog the composer must be
/// stable again, and a Codex that reports its state must report first. Recorded
/// on 0.180.0: the report came 0.66 s after the dialog closed, and a prompt typed
/// before it was lost (#3851-e996).
pub(super) fn dialog_holds_prompt(state: &AppState, sid: &str) -> bool {
    let hold = state
        .pending_initial_prompts
        .get(sid)
        .map(|pending| pending.dialog);
    match hold {
        None | Some(StartupDialogHold::None) => false,
        Some(StartupDialogHold::Open) => true,
        Some(StartupDialogHold::ClosedAt(at)) => {
            let ready_for = at.elapsed();
            ready_for < super::AGENT_READY_CONFIRM
                || (ready_for < crate::launch_service::identity::INITIAL_PROMPT_DELIVERY_TIMEOUT
                    && super::injection::codex_has_not_reported(state, sid))
        }
    }
}

/// Note a wait report of the program itself. True when its question has no text yet
/// and [`watch_startup_screen`] asks instead, with the text of the screen: Grok and
/// Antigravity report `blocked` for their trust question, and Antigravity also while
/// it signs in by itself (#3881-1f6c). While `asked_at` is set, a choice dialog that a
/// parser reads gets its full text, and the mail to the parent, from there too. The
/// first-run dialogs that TUIC knows by name have a text of their own.
pub(super) fn note_wait_report(state: &AppState, sid: &str, waits: bool) -> bool {
    let asks =
        waits
            && screen_refuses_input(state, sid)
            && state.grid.vt_log_buffers.get(sid).is_some_and(|grid| {
                super::first_run_dialog_text(&grid.lock().screen_rows()).is_none()
            });
    if let Some(mut managed) = state.managed_first_run.get_mut(sid) {
        managed.asked_at = asks.then(|| managed.asked_at.unwrap_or_else(Instant::now));
    }
    asks
}

/// Whether Codex took the prompt and keeps it until its own startup ends, for
/// example behind slow MCP servers: the last row is `Waiting for startup  · esc
/// cancel`. It asks nothing. It is no proof of a started turn either: Codex 0.180.0
/// reports `state=idle` while the row is still there (#3880-c92a).
fn codex_holds_prompt(agent: &str, rows: &[String]) -> bool {
    agent == "codex"
        && rows
            .iter()
            .rev()
            .map(|row| row.trim())
            .find(|row| !row.is_empty())
            .is_some_and(|row| {
                row.starts_with("Waiting for startup") && row.ends_with("esc cancel")
            })
}

/// Whether ego still starts by itself. It ends each line that it writes, such as its logo,
/// its settings, the echo of the first prompt and the replay of a session, and its first
/// composer comes only later (0.5.9). A question of ego leaves the cursor behind its text.
/// Claude 2.1.358 and Codex 0.180.0 paint their start screen and their composer at once
/// (#3925-3f69, #3943-0620).
fn ego_starts(agent: &str, cursor_row: &str) -> bool {
    agent == "ego" && cursor_row.trim().is_empty()
}

/// One tick of the session timer for a managed child before its first turn. A
/// quiet screen without a composer is a question for the user: TUIC reports its
/// text and types nothing.
pub(super) fn watch_startup_screen(state: &AppState, sid: &str) {
    let Some(asked_at) = state
        .managed_first_run
        .get(sid)
        .map(|managed| managed.asked_at)
    else {
        return;
    };
    let Some(silence) = state
        .session_maps
        .silence_states
        .get(sid)
        .map(|entry| Arc::clone(entry.value()))
    else {
        return;
    };
    let (activity, unread, quiet, quiet_for, last_chunk_at) = {
        let silence = silence.lock();
        (
            silence.cached_screen_activity,
            on_unread_screen(state, sid, &silence) && pending_locked(state, sid, &silence),
            silence.is_quiet_for_question_retraction(),
            silence.last_output_at.elapsed(),
            silence.last_chunk_at,
        )
    };
    let Some((agent, dialog, awaiting, has_choice, input_blocked, turn_epoch)) =
        state.session_maps.session_states.get(sid).map(|session| {
            (
                session.agent_type.clone(),
                session.startup_dialog.clone(),
                session.awaiting_input,
                session.choice_prompt.is_some(),
                session.foreground_input_blocked,
                session.turn_epoch,
            )
        })
    else {
        return;
    };
    if let Some(mut pending) = state.pending_initial_prompts.get_mut(sid) {
        pending.dialog = match (pending.dialog, activity) {
            (StartupDialogHold::Open, AgentScreenActivity::Ready) => {
                StartupDialogHold::ClosedAt(Instant::now())
            }
            (StartupDialogHold::ClosedAt(_), AgentScreenActivity::Unknown) => {
                StartupDialogHold::Open
            }
            (_, AgentScreenActivity::Unknown) if dialog.is_some() => StartupDialogHold::Open,
            (hold, _) => hold,
        };
    }
    let reported = dialog.filter(|dialog| dialog.kind == UNRECOGNISED);
    // A program that says it waits needs only a finished paint. One that repaints all
    // the time, for example with a spinner, is asked for once after the startup limit.
    // A spinner chunk is no output for the silence clock, so only the chunk clock counts.
    let quiet = asked_at.map_or(quiet, |at| {
        last_chunk_at.elapsed() >= super::AGENT_READY_CONFIRM
            || (reported.is_none() && at.elapsed() >= STARTUP_LIMIT)
    });
    if activity != AgentScreenActivity::Unknown {
        // The reader clears it on a ready composer; a first turn can also start
        // without one.
        if let Some(dialog) = reported {
            state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                session_id: sid.to_string(),
                parsed: serde_json::json!({
                    "type": "protocol-question-cleared",
                    "expected_question_text": dialog.text,
                    "_turn_epoch": turn_epoch,
                })
                .into(),
            });
        }
        return;
    }
    if !unread
        || !quiet
        || input_blocked
        // The parser of a choice dialog knows only its title, not the folder.
        || (awaiting && reported.is_none() && !(has_choice && asked_at.is_some()))
        || startup_dialog::managed_answer_in_progress(state, sid)
        // A draft in the composer hides it from the screen adapter.
        || super::has_partial_user_input(state, sid)
    {
        return;
    }
    let (Some(agent), Some((rows, cursor_row))) = (
        agent,
        state.grid.vt_log_buffers.get(sid).map(|grid| {
            let grid = grid.lock();
            (grid.screen_rows(), grid.grid_get_cursor_line())
        }),
    ) else {
        return;
    };
    let starts = codex_holds_prompt(&agent, &rows)
        || (asked_at.is_none() && ego_starts(&agent, &cursor_row));
    if starts && quiet_for < STARTUP_LIMIT {
        return;
    }
    let text = startup_dialog::joined_text(&rows);
    if !text.is_empty() {
        startup_dialog::publish_question(state, sid, &agent, &text, Some(UNRECOGNISED));
    }
}
