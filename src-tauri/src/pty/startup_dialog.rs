//! Typed startup confirmations from the shared native dialog readout.

use crate::state::{AppState, FirstRunAnswer, ManagedFirstRun};
use std::io::Write as _;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ManagedAnswer {
    Trust,
    Imports,
}

impl ManagedAnswer {
    pub fn progress(self, managed: &mut ManagedFirstRun) -> &mut FirstRunAnswer {
        match self {
            Self::Trust => &mut managed.trust,
            Self::Imports => &mut managed.imports,
        }
    }
}

#[derive(Clone)]
pub(super) struct Readout {
    pub text: String,
    pub agent: &'static str,
    pub kind: Option<&'static str>,
    pub managed_answer: Option<ManagedAnswer>,
    /// A footer the managed policy may answer (`claude_hooks::confirmation_footer`).
    pub managed_footer: bool,
    pub selected: bool,
}

impl Readout {
    pub fn startup(&self, agent: Option<&str>) -> Option<&Self> {
        (agent == Some(self.agent) && self.selected && self.kind.is_some()).then_some(self)
    }

    pub fn managed_policy(&self, agent: Option<&str>, answer_trust: bool) -> Option<ManagedAnswer> {
        if !self.managed_footer || agent != Some("claude") {
            return None;
        }
        self.managed_answer
            .filter(|answer| *answer != ManagedAnswer::Trust || answer_trust)
    }
}

/// The folder that the trust picker of Claude 2.1.358 names, or `None` for the
/// earlier picker. A long path wraps with `│` before each row, so the caller
/// compares it without whitespace.
pub(super) fn trust_folder(text: &str) -> Option<String> {
    let (_, rest) = text.split_once("Trust this folder?")?;
    let (folder, _) = rest.split_once("Files here can run code")?;
    Some(
        folder
            .lines()
            .map(|row| without_whitespace(row.trim_start().trim_start_matches('│')))
            .collect(),
    )
}

pub(super) fn without_whitespace(text: &str) -> String {
    text.split_whitespace().collect()
}

/// One phrase classifier supplies both notification kinds and the unchanged
/// managed-answer policy. Recognition alone never grants an answer.
pub(super) fn classify(text: &str) -> (Option<&'static str>, Option<ManagedAnswer>) {
    let flat = text.replace('\n', " ");
    if flat.contains("Is this a project you created or one you trust?") {
        let managed = flat
            .contains("Quick safety check:")
            .then_some(ManagedAnswer::Trust);
        if managed.is_some() || flat.contains("Accessing workspace:") {
            return (Some("workspace_trust"), managed);
        }
    }
    if flat.contains("Adding a new directory:")
        && flat.contains("Is this a directory you created or one you trust?")
    {
        (Some("additional_directory_trust"), None)
    } else if flat.contains("Allow external CLAUDE.md file imports?") {
        (Some("external_imports"), Some(ManagedAnswer::Imports))
    } else if flat.contains("Folder access") && flat.contains("Trust this folder?") {
        (Some("workspace_trust"), None)
    } else if flat.contains("Trust this folder?") && flat.contains("Yes, I trust this folder") {
        // Claude 2.1.358 asks the same question with this text.
        (Some("workspace_trust"), Some(ManagedAnswer::Trust))
    } else if flat.contains("Hooks need review")
        && flat.contains("Review hooks")
        && flat.contains("Trust all and continue")
        && flat.contains("Continue without trusting")
    {
        (Some("hook_trust"), None)
    } else if flat.contains("Try new model") && flat.contains("Use existing model") {
        // A model choice belongs to the user: never a managed answer.
        (Some("new_model"), None)
    } else {
        (None, None)
    }
}

/// A static startup screen may arrive before the first foreground PID probe.
/// Run the shared readout once identity is confirmed; no repaint is required.
/// A managed dialog painted before identity enters the same answer policy here
/// as on the reader path.
pub(super) fn recover_after_identity(state: &AppState, sid: &str, agent: &str) {
    let Some(rows) = state
        .grid
        .vt_log_buffers
        .get(sid)
        .map(|grid| grid.lock().screen_rows())
    else {
        return;
    };
    let Some(dialog) =
        super::first_run_dialog_text(&rows).filter(|dialog| dialog.startup(Some(agent)).is_some())
    else {
        return;
    };
    let managed_policy = state
        .managed_first_run
        .get(sid)
        .and_then(|managed| dialog.managed_policy(Some(agent), managed.answer_trust));
    // The map guard is released above: the answer takes the entry mutably.
    if managed_policy.is_some()
        && super::managed_first_run_dialog(state, sid, Some(agent), &rows, Some(&dialog)).is_none()
    {
        return;
    }
    publish_question(state, sid, agent, &dialog.text, dialog.kind);
}

/// Whether TUIC is answering a first-run dialog of this managed child. Queued
/// input waits meanwhile: its Enter would confirm the dialog.
pub(super) fn managed_answer_in_progress(state: &AppState, sid: &str) -> bool {
    state
        .managed_first_run
        .get(sid)
        .is_some_and(|managed| managed.trust.in_progress() || managed.imports.in_progress())
}

/// Whether the dialog on the live screen is one that TUIC is answering. Claude
/// reports `blocked` right after it paints the trust dialog, in a chunk that changes
/// no row, and TUIC reads no text from that report. It is not a question for the
/// user: when TUIC gives up, `advance_managed_answer` asks with the text (#3878-5e9b).
pub(super) fn answers_open_dialog(state: &AppState, sid: &str) -> bool {
    managed_answer_in_progress(state, sid)
        && state.grid.vt_log_buffers.get(sid).is_some_and(|grid| {
            super::first_run_dialog_text(&grid.lock().screen_rows())
                .is_some_and(|dialog| dialog.managed_answer.is_some())
        })
}

/// Whether the Enter of a typed reply would confirm an option of an open startup
/// dialog. These dialogs have no `choice_prompt`, and Codex selects its first
/// option, so a typed "no" could trust a folder or a hook (#3875-119b). The live
/// screen also covers a dialog that TUIC is still answering or has not reported.
pub(super) fn reply_would_select(state: &AppState, sid: &str) -> bool {
    let Some((agent, reported, agy_waits)) =
        state.session_maps.session_states.get(sid).map(|session| {
            (
                session.agent_type.clone(),
                session
                    .startup_dialog
                    .as_ref()
                    .map(|dialog| dialog.kind == super::first_turn::UNRECOGNISED),
                // agy reports a wait also for a picker that its reader cannot read, for
                // example the folder trust in a narrow terminal, where a row wraps.
                session.agent_type.as_deref() == Some("agy")
                    && session.question_confident
                    && session.dialog_waits(),
            )
        })
    else {
        return false;
    };
    if reported == Some(false) {
        return true;
    }
    let Some(rows) = state
        .grid
        .vt_log_buffers
        .get(sid)
        .map(|grid| grid.lock().screen_rows())
    else {
        return false;
    };
    let dialog =
        super::first_run_dialog_text(&rows).filter(|dialog| agent.as_deref() == Some(dialog.agent));
    if dialog
        .as_ref()
        .is_some_and(|dialog| dialog.startup(agent.as_deref()).is_some())
    {
        return true;
    }
    // A dialog that only its footer identifies is a question without a kind.
    (dialog.is_some() || reported == Some(true) || agy_waits) && shows_option_list(&rows)
}

/// Whether a screen that no adapter knows shows a selected row with other options:
/// on the same row, directly below it, or within two rows at the same indent. A
/// marker row without them can be a text field. A list that marks its selection in
/// another way, for example only with a colour, is not found.
fn shows_option_list(rows: &[String]) -> bool {
    let indent = |row: &str| row.chars().take_while(|c| c.is_whitespace()).count();
    let is_text =
        |row: &str| !row.trim().is_empty() && !row.trim_start().starts_with(['─', '━', '═']);
    rows.iter().enumerate().any(|(index, row)| {
        let Some(choice) = super::selected_choice(row).map(str::trim_end) else {
            return false;
        };
        if choice.is_empty() {
            return false;
        }
        let column = row.trim_end().chars().count() - choice.chars().count();
        let first = index.saturating_sub(2);
        choice.contains("  ")
            || rows.get(index + 1).is_some_and(|below| is_text(below))
            || rows[first..rows.len().min(index + 3)]
                .iter()
                .any(|near| is_text(near) && indent(near) == column)
    })
}

/// Timer ticks (about one second each) that a typed key may stay without an effect
/// before the dialog becomes a question.
pub(super) const ANSWER_PATIENCE_TICKS: u8 = 10;

/// Whether the trust picker selects "Yes". The lowest selection on the screen is the
/// live one: an older copy of the dialog can stand above it, for example after a resize.
pub(super) fn trust_yes_selected(rows: &[String]) -> bool {
    rows.iter()
        .rev()
        .find_map(|row| super::selected_choice(row))
        .is_some_and(|choice| choice.starts_with("Yes, I trust"))
}

enum Step {
    Wait,
    Type(&'static [u8]),
    Ask,
}

/// The next state of one answer, from what the screen shows now.
///
/// A key that shows no effect can still wait in the queue of a slow Claude. The trust
/// picker wraps: a second Down then selects "No, exit" again, and a second Enter
/// reaches the next screen (measured on 2.1.358, #3884-8b84). So a key is typed again
/// only when the screen proves that Claude read the one before.
fn next_step(
    kind: ManagedAnswer,
    answer: FirstRunAnswer,
    open: bool,
    default_selected: bool,
    yes_selected: bool,
) -> (FirstRunAnswer, Step) {
    use FirstRunAnswer::{Done, Entered, Painted, Selecting, Settled, Unseen};
    let down = |retried| {
        let next = Selecting {
            retried,
            moved: false,
            ticks: 0,
        };
        (next, Step::Type(b"\x1b[B"))
    };
    match answer {
        Unseen | Done => (answer, Step::Wait),
        Painted | Settled if !open => (Unseen, Step::Wait),
        _ if !open => (Done, Step::Wait),
        Painted => (Settled, Step::Wait),
        Settled if default_selected => match kind {
            ManagedAnswer::Trust => down(false),
            ManagedAnswer::Imports => {
                let next = Entered {
                    retried: false,
                    ticks: 0,
                };
                (next, Step::Type(b"\r"))
            }
        },
        Selecting { retried, .. } if yes_selected => {
            (Entered { retried, ticks: 0 }, Step::Type(b"\r"))
        }
        // Claude moved the selection to "Yes" and then back.
        Selecting {
            retried: false,
            moved: true,
            ..
        }
        | Entered { retried: false, .. }
            if kind == ManagedAnswer::Trust && default_selected =>
        {
            down(true)
        }
        Selecting {
            retried,
            moved,
            ticks,
        } if ticks < ANSWER_PATIENCE_TICKS => {
            let next = Selecting {
                retried,
                moved,
                ticks: ticks + 1,
            };
            (next, Step::Wait)
        }
        Entered { retried, ticks } if ticks < ANSWER_PATIENCE_TICKS => {
            let next = Entered {
                retried,
                ticks: ticks + 1,
            };
            (next, Step::Wait)
        }
        _ => (Done, Step::Ask),
    }
}

/// One tick of the session timer for the answer to a managed first-run dialog.
///
/// Claude 2.1.358 ignores an Enter in the first 200 ms after the paint, and it
/// moves the trust selection back to "No, exit" in that time; an Enter right
/// after that ends the child. So the first key waits for the second tick, at
/// least one tick interval after the paint, and every key needs a screen that
/// proves it. When the trust selection went back, it is answered once more; a dialog
/// that stays open is then a question. Recorded in
/// `claude-2.1.358-startup-ignored-answer-3815.tcap`.
pub(super) fn advance_managed_answer(state: &AppState, sid: &str) {
    if !managed_answer_in_progress(state, sid) {
        return;
    }
    let agent = state
        .session_maps
        .session_states
        .get(sid)
        .and_then(|session| session.agent_type.clone());
    // Before the rows: the reader can paint and note a newer screen from here on.
    let Some((answer_trust, trust, imports)) = state
        .managed_first_run
        .get(sid)
        .map(|managed| (managed.answer_trust, managed.trust, managed.imports))
    else {
        return;
    };
    let rows = state
        .grid
        .vt_log_buffers
        .get(sid)
        .map(|grid| grid.lock().screen_rows());
    let (Some(agent), Some(rows), Some(writer)) = (agent, rows, state.pty_writer(sid)) else {
        return;
    };
    let dialog = super::first_run_dialog_text(&rows);
    let open = dialog.as_ref().and_then(|dialog| {
        let kind = dialog.managed_policy(Some(&*agent), answer_trust)?;
        let default = super::managed_default_selected(state, sid, &rows, dialog, kind);
        Some((kind, default, trust_yes_selected(&rows)))
    });
    // Another producer is typing: look again at the next tick.
    let transaction = state.input_transaction(sid);
    let Some(_input) = transaction.try_lock() else {
        return;
    };
    let Some(mut writer) = writer.try_lock() else {
        return;
    };
    let mut ask = false;
    for (kind, before) in [
        (ManagedAnswer::Trust, trust),
        (ManagedAnswer::Imports, imports),
    ] {
        let (default, yes) = match open {
            Some((shown, default, yes)) if shown == kind => (default, yes),
            _ => (false, false),
        };
        let is_open = open.is_some_and(|(shown, ..)| shown == kind);
        let step = {
            let Some(mut managed) = state.managed_first_run.get_mut(sid) else {
                return;
            };
            let answer = kind.progress(&mut managed);
            // The reader saw a newer screen than these rows: decide at the next tick.
            if *answer != before {
                continue;
            }
            let (next, step) = next_step(kind, *answer, is_open, default, yes);
            *answer = next;
            step
        };
        match step {
            Step::Wait => {}
            Step::Ask => ask = true,
            Step::Type(key) => {
                {
                    let mut revision = state
                        .session_maps
                        .composer_revisions
                        .entry(sid.into())
                        .or_insert((0, true));
                    revision.0 += 1;
                    revision.1 = key.ends_with(b"\r");
                }
                state.retire_turn_interrupt(sid);
                if let Err(error) = writer.write_all(key).and_then(|()| writer.flush()) {
                    if let Some(mut revision) = state.session_maps.composer_revisions.get_mut(sid) {
                        revision.1 = false;
                    }
                    tracing::warn!(source = "terminal", session_id = sid, %error, "Could not answer a managed first-run dialog");
                }
            }
        }
    }
    drop(writer);
    if ask && let Some(dialog) = dialog {
        publish_question(state, sid, &agent, &dialog.text, dialog.kind);
    }
}

/// The rows of a dialog as one bounded text, without blank rows and indents.
pub(super) fn joined_text(rows: &[String]) -> String {
    let text = rows
        .iter()
        .map(|row| row.trim())
        .filter(|row| !row.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    text.chars()
        .take(super::FIRST_RUN_DIALOG_TEXT_MAX)
        .collect()
}

/// Report an open startup dialog as a question without a new chunk.
pub(super) fn publish_question(
    state: &AppState,
    sid: &str,
    agent: &str,
    text: &str,
    kind: Option<&str>,
) {
    let turn_epoch = {
        let Some(session) = state.session_maps.session_states.get(sid) else {
            return;
        };
        if session.agent_type.as_deref() != Some(agent)
            || (session.awaiting_input && session.question_text.as_deref() == Some(text))
        {
            return;
        }
        session.turn_epoch
    };
    let parsed = serde_json::json!({
        "type": "question", "prompt_text": text, "confident": true,
        "dialog_kind": kind, "_turn_epoch": turn_epoch,
    });
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        use tauri::Emitter;
        let _ = app.emit(&format!("pty-parsed-{sid}"), &parsed);
    }
    state.emit_pty_event(crate::state::AppEvent::PtyParsed {
        session_id: sid.to_string(),
        parsed: parsed.into(),
    });
}
