//! Typed startup confirmations from the shared native dialog readout.

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ManagedAnswer {
    Trust,
    Imports,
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
    } else if flat.contains("Hooks need review")
        && flat.contains("Review hooks")
        && flat.contains("Trust all and continue")
        && flat.contains("Continue without trusting")
    {
        (Some("hook_trust"), None)
    } else {
        (None, None)
    }
}

/// A static startup screen may arrive before the first foreground PID probe.
/// Run the shared readout once identity is confirmed; no repaint is required.
/// A managed dialog painted before identity is answered here, under the same
/// policy and once-only flags as the reader path.
pub(super) fn recover_after_identity(state: &crate::state::AppState, sid: &str, agent: &str) {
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
    let turn_epoch = {
        let Some(session) = state.session_maps.session_states.get(sid) else {
            return;
        };
        if session.agent_type.as_deref() != Some(agent)
            || (session.awaiting_input && session.question_text.as_deref() == Some(&dialog.text))
        {
            return;
        }
        session.turn_epoch
    };
    let parsed = serde_json::json!({
        "type": "question", "prompt_text": dialog.text, "confident": true,
        "dialog_kind": dialog.kind, "_turn_epoch": turn_epoch,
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
