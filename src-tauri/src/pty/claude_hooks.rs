//! Correlate native Claude permission receipts without clearing unrelated dialogs.

use base64::Engine;
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};

/// What the `Stop` or `StopFailure` receipt says about the turn that it ends.
#[derive(Debug, Default, PartialEq)]
pub(super) struct TurnEnd {
    /// The native error kind of a turn that failed.
    pub(super) failure: Option<String>,
    /// A background subagent still works. It has no process of its own, and it
    /// can run for a long time without a tool call.
    pub(super) subagent_running: bool,
}

#[derive(Deserialize)]
struct Receipt {
    session_id: String,
    prompt_id: Option<String>,
    hook_event_name: String,
    tool_use_id: Option<String>,
    tool_name: Option<String>,
    tool_input: Option<serde_json::Value>,
    notification_type: Option<String>,
    agent_id: Option<String>,
    error: Option<String>,
    #[serde(default)]
    tool_calls: Vec<BatchTool>,
    #[serde(default)]
    background_tasks: Vec<BackgroundTask>,
}

#[derive(Deserialize)]
struct BackgroundTask {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    status: String,
}

#[derive(Deserialize)]
struct BatchTool {
    tool_use_id: String,
}

struct Tool {
    id: String,
    name: String,
    input: serde_json::Value,
    permission_requested: bool,
}

#[derive(Default)]
pub(super) struct ClaudeHooks {
    session: Option<String>,
    prompt: Option<String>,
    pending: VecDeque<Tool>,
    /// The open question or permission wait, and the finished tool ids.
    wait: super::native_wait::NativeWait,
    elicitation: bool,
    /// Base64 pieces of receipts still being written, by hook pid.
    pieces: HashMap<String, String>,
    /// Live tool calls of the current prompt, for the tool readout.
    pub(super) tools: crate::agent_tool_readout::ToolReadout,
    /// The end of the turn in the last receipt, until the reader takes it.
    turn_end: Option<TurnEnd>,
}

impl ClaudeHooks {
    pub(super) fn take_turn_end(&mut self) -> Option<TurnEnd> {
        self.turn_end.take()
    }

    pub(super) fn awaiting(&self) -> bool {
        self.wait.is_open() || self.elicitation
    }

    /// The native tool call id of the open wait, if any.
    pub(super) fn wait_request(&self) -> Option<&str> {
        self.wait.request()
    }

    /// The payload card of the open wait; never one of a settled request.
    pub(super) fn wait_card(&self) -> Option<&crate::agent_hook_payload::QuestionCard> {
        self.wait.card()
    }

    /// One pending Bash call, owned by this prompt and the open native wait.
    /// Never guess between parallel calls, even if the wait names one of them.
    pub(super) fn approval_command(&self) -> Option<&str> {
        let tool = self.pending.front().filter(|_| self.pending.len() == 1)?;
        if self.elicitation
            || !tool.permission_requested
            || self.wait.request() != Some(tool.id.as_str())
            || tool.name != "Bash"
        {
            return None;
        }
        tool.input
            .get("command")?
            .as_str()
            .filter(|s| !s.trim().is_empty())
    }

    pub(super) fn clear(&mut self) {
        self.pending.clear();
        self.wait.reset();
        self.prompt = None;
        self.elicitation = false;
        self.tools.clear();
    }

    pub(super) fn resolve_permission_input(&mut self) -> bool {
        let Some(index) = self.pending.iter().position(|tool| {
            Some(tool.id.as_str()) == self.wait.request()
                && !matches!(tool.name.as_str(), "AskUserQuestion" | "ExitPlanMode")
        }) else {
            return false;
        };
        let tool = self.pending.remove(index).unwrap();
        self.wait.settle(&tool.id)
    }

    /// Collect one `<tab>:<hook pid>:<piece>` frame; an empty piece ends a receipt.
    pub(super) fn receive(&mut self, payload: &str, owner: Option<&str>) -> Option<&'static str> {
        let mut fields = payload.splitn(3, ':');
        let (sender, writer, piece) = (fields.next()?, fields.next()?, fields.next()?);
        if owner != Some(sender) || writer.is_empty() || writer.len() > 32 {
            return None;
        }
        if !piece.is_empty() {
            if self.pieces.len() == 16 && !self.pieces.contains_key(writer) {
                self.pieces.clear(); // Hooks that died mid-receipt.
            }
            let encoded = self.pieces.entry(writer.to_owned()).or_default();
            encoded.push_str(piece);
            if encoded.len() > 1024 * 1024 {
                self.pieces.remove(writer);
            }
            return None;
        }
        let encoded = self.pieces.remove(writer)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .ok()?;
        let receipt: Receipt = serde_json::from_slice(&bytes).ok()?;
        if receipt.agent_id.is_some()
            || receipt.session_id.is_empty()
            || receipt.session_id.len() > 256
        {
            return None;
        }
        if receipt.hook_event_name == "UserPromptSubmit" {
            self.clear();
            self.session = Some(receipt.session_id);
            self.prompt = receipt.prompt_id;
            return None; // The same command carries the existing state=prompt marker.
        }
        if self.session.as_deref() != Some(&receipt.session_id)
            || self.prompt.is_none()
            || (receipt.prompt_id != self.prompt
                && !matches!(
                    receipt.hook_event_name.as_str(),
                    "Elicitation" | "ElicitationResult"
                ))
        {
            return None;
        }
        match receipt.hook_event_name.as_str() {
            "PreToolUse" => {
                let id = receipt.tool_use_id?;
                if id.is_empty()
                    || id.len() > 256
                    || self.wait.is_retired(&id)
                    || self.pending.iter().any(|tool| tool.id == id)
                {
                    return None;
                }
                if let Some(name) = receipt.tool_name.as_deref() {
                    self.tools.start(&id, name);
                }
                let input = receipt.tool_input?;
                if serde_json::to_vec(&input).ok()?.len() > 16 * 1024 {
                    return None;
                }
                if self.pending.len() == 64 {
                    let index = self
                        .pending
                        .iter()
                        .position(|tool| Some(tool.id.as_str()) != self.wait.request())?;
                    self.pending.remove(index);
                }
                let name = receipt.tool_name?;
                let question = matches!(name.as_str(), "AskUserQuestion" | "ExitPlanMode");
                let card = question
                    .then(|| crate::agent_hook_payload::claude_card(&name, &id, &input))
                    .flatten();
                self.pending.push_back(Tool {
                    id: id.clone(),
                    name,
                    input,
                    permission_requested: false,
                });
                if question && !self.awaiting() && self.wait.open(id, card) {
                    Some("awaiting")
                } else {
                    None
                }
            }
            "Elicitation" => {
                self.elicitation = true;
                Some("awaiting")
            }
            "ElicitationResult" => {
                self.elicitation = false;
                (!self.awaiting()).then_some("busy")
            }
            "PermissionRequest" if !self.awaiting() => {
                // Native 2.1.314 omits tool_use_id on PermissionRequest. Match its
                // exact input to an unresolved PreToolUse in the same prompt.
                let tool = self.pending.iter_mut().rev().find(|tool| {
                    Some(&tool.name) == receipt.tool_name.as_ref()
                        && Some(&tool.input) == receipt.tool_input.as_ref()
                })?;
                tool.permission_requested = true;
                let id = tool.id.clone();
                self.wait.open(id, None).then_some("awaiting")
            }
            "Notification"
                if receipt.notification_type.as_deref() == Some("permission_prompt")
                    && !self.awaiting() =>
            {
                let id = self.pending.back()?.id.clone();
                self.wait.open(id, None).then_some("awaiting")
            }
            "PostToolUse" | "PostToolUseFailure" | "PostToolBatch" => {
                // A refused call never executes, so only its batch may report
                // settlement. The same native ids own all three end receipts.
                let ids = if receipt.hook_event_name == "PostToolBatch" {
                    receipt
                        .tool_calls
                        .into_iter()
                        .map(|tool| tool.tool_use_id)
                        .collect()
                } else {
                    vec![receipt.tool_use_id?]
                };
                let mut settled = false;
                for id in ids {
                    self.tools.end(&id);
                    let Some(index) = self.pending.iter().position(|tool| tool.id == id) else {
                        continue;
                    };
                    self.pending.remove(index);
                    if self.wait.settle(&id) {
                        settled = true;
                    } else {
                        self.wait.retire(id);
                    }
                }
                (settled && !self.awaiting()).then_some("busy")
            }
            // The coarse `state=idle` of the same command moves the shell. Of a
            // failure, only the native error kind counts, never the message: a
            // healthy turn can quote it.
            event @ ("Stop" | "StopFailure") => {
                self.turn_end = Some(TurnEnd {
                    failure: (event == "StopFailure").then(|| {
                        receipt
                            .error
                            .filter(|kind| !kind.is_empty() && kind.len() <= 64)
                            .unwrap_or_else(|| "unknown".into())
                    }),
                    subagent_running: receipt
                        .background_tasks
                        .iter()
                        .any(|task| task.kind == "subagent" && task.status == "running"),
                });
                None
            }
            _ => None,
        }
    }
}

/// A draft in the live composer, not a submitted echo or highlighted option.
pub(super) fn composer_has_draft(screen: &[String]) -> bool {
    let Some(prompt) = crate::chrome::find_input_box_prompt_row(screen) else {
        return false;
    };
    prompt > 0
        && crate::chrome::is_separator_line(&screen[prompt - 1])
        && screen[prompt]
            .strip_prefix('❯')
            .is_some_and(|text| !text.trim().is_empty())
}

/// Last-row confirmation controls shared by startup text and answer readout.
/// Claude 2.1.358 writes them in lower case. The boolean marks the footers
/// eligible for managed answers: `esc to cancel` and the external imports footer
/// (`esc to disable`). The added-directory footer (`esc to exit`) is not.
pub(super) fn confirmation_footer(screen: &[String]) -> Option<(usize, &'static str, bool)> {
    let footer = screen.iter().rposition(|row| !row.trim().is_empty())?;
    let row = screen[footer].trim_end();
    let indent = row.len() - row.trim_start().len();
    let text = row.trim_start().to_ascii_lowercase();
    if indent <= 3 && text.starts_with("enter to confirm · esc to cancel")
        || text == "enter to confirm · esc to disable"
    {
        Some((footer, "claude", true))
    } else if text == "enter to confirm · esc to exit" {
        Some((footer, "claude", false))
    } else if matches!(
        text.as_str(),
        "enter continue · esc back · ^c quit"
            | "enter continue · esc back · ⌃c quit"
            | "enter confirm · esc skip"
            | "enter/esc confirm · ^c quit"
            | "enter/esc confirm · ⌃c quit"
    ) {
        Some((footer, "codex", false))
    } else {
        None
    }
}

/// Restrict release to native answer controls, above any live composer or HUD.
pub(super) fn has_answer_footer(screen: &[String]) -> bool {
    if let Some((footer, "claude", _)) = confirmation_footer(screen)
        && screen[..footer]
            .iter()
            .any(|row| super::selected_choice(row).is_some())
    {
        return true;
    }
    tuic_terminal::native_dialog::read_native_dialog(screen).is_some()
        || permission_choices(screen).is_some()
}

/// Claude's permission row can wrap the always-allow path. Preserve those rows
/// as one label so production input bookkeeping has the native refusal key.
pub(super) fn permission_choices(screen: &[String]) -> Option<crate::output_parser::ParsedEvent> {
    crate::output_parser::parse_choice_prompt(screen).filter(|event| matches!(event,
        crate::output_parser::ParsedEvent::ChoicePrompt { title, .. } if title == "Do you want to proceed?"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorded_receipts() -> Vec<serde_json::Value> {
        serde_json::from_str(include_str!("../fixtures/claude_hooks_3755/withdrawn.json")).unwrap()
    }

    fn receive(hooks: &mut ClaudeHooks, receipt: &serde_json::Value) -> Option<&'static str> {
        let encoded = base64::engine::general_purpose::STANDARD.encode(receipt.to_string());
        assert_eq!(
            hooks.receive(
                &format!("capture-owner:42:{encoded}"),
                Some("capture-owner")
            ),
            None
        );
        hooks.receive("capture-owner:42:", Some("capture-owner"))
    }

    // Catches: a denied tool has no post-tool receipt and keeps the remaining turn waiting.
    #[test]
    fn withdrawn_permission_batch_returns_to_busy_before_the_next_tool() {
        let mut hooks = ClaudeHooks::default();
        let observed: Vec<_> = recorded_receipts()
            .iter()
            .map(|receipt| {
                let activity = receive(&mut hooks, receipt);
                (
                    receipt["hook_event_name"].as_str().unwrap().to_string(),
                    activity,
                    hooks.awaiting(),
                )
            })
            .collect();
        assert_eq!(
            observed,
            [
                ("SessionStart".into(), None, false),
                ("UserPromptSubmit".into(), None, false),
                ("PreToolUse".into(), None, false),
                ("PermissionRequest".into(), Some("awaiting"), true),
                ("PostToolBatch".into(), Some("busy"), false),
                ("PreToolUse".into(), None, false),
                ("PostToolUse".into(), None, false),
                ("PostToolBatch".into(), None, false),
                ("Stop".into(), None, false),
            ]
        );
    }

    // Catches: completion of a parallel tool, or a foreign batch, dismisses a live question.
    #[test]
    fn unrelated_batches_preserve_the_permission_owner() {
        let receipts = recorded_receipts();
        let mut hooks = ClaudeHooks::default();
        for receipt in &receipts[..4] {
            receive(&mut hooks, receipt);
        }
        // Reorder real same-prompt tool B receipts ahead of tool A's settlement.
        for receipt in &receipts[5..8] {
            assert_eq!(
                (receive(&mut hooks, receipt), hooks.awaiting()),
                (None, true)
            );
        }
        let mut foreign = receipts[4].clone();
        foreign["prompt_id"] = "another-prompt".into();
        assert_eq!(
            (receive(&mut hooks, &foreign), hooks.awaiting()),
            (None, true)
        );
        assert_eq!(
            (receive(&mut hooks, &receipts[4]), hooks.awaiting()),
            (Some("busy"), false)
        );
        assert_eq!(
            (receive(&mut hooks, &receipts[4]), hooks.awaiting()),
            (None, false)
        );
        assert_eq!(
            (receive(&mut hooks, &receipts[3]), hooks.awaiting()),
            (None, false)
        );
    }

    // Catches: an empty, malformed or unrelated batch is treated as a blanket clear.
    #[test]
    fn batch_without_the_owned_tool_keeps_waiting() {
        let receipts = recorded_receipts();
        let mut hooks = ClaudeHooks::default();
        for receipt in &receipts[..4] {
            receive(&mut hooks, receipt);
        }
        for calls in [
            serde_json::json!([]),
            serde_json::json!([{}]),
            serde_json::json!([{"tool_use_id":"another-tool"}]),
        ] {
            let mut batch = receipts[4].clone();
            batch["tool_calls"] = calls;
            assert_eq!(
                (receive(&mut hooks, &batch), hooks.awaiting()),
                (None, true)
            );
        }
        assert_eq!(
            (receive(&mut hooks, &receipts[4]), hooks.awaiting()),
            (Some("busy"), false)
        );
    }
}
