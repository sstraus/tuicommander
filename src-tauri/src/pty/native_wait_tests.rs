//! One hook sequence through each of the four native receivers (#3281-3a0d).
//!
//! The receivers decode different wire formats, but a wait is one rule: a
//! duplicate open changes nothing, a settled id never opens again, and only
//! the open id settles. The test drives the same normalized sequence through
//! Claude, Grok, Codex and ego and compares the open wait after each step and
//! the awaiting/settled signal each receiver publishes. ego publishes no
//! signal here: its awaiting comes from coarse `state=` frames.

use super::{claude_hooks::ClaudeHooks, codex_tools, ego_events::EgoEvents, grok_hooks::GrokHooks};
use base64::Engine;
use serde_json::{Value, json};

const OWNER: &str = "tab";
const SESSION: &str = "native-session";
const TURN: &str = "turn-1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Open(&'static str),
    Settle(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Signal {
    Opened,
    Settled,
    Busy,
    Nothing,
}

fn b64(value: &Value) -> String {
    base64::engine::general_purpose::STANDARD.encode(value.to_string())
}

/// Feed one Claude receipt as its two generated frames: the piece, then the end.
fn claude(hooks: &mut ClaudeHooks, receipt: Value) -> Option<&'static str> {
    let piece = format!("{OWNER}:42:{}", b64(&receipt));
    assert_eq!(hooks.receive(&piece, Some(OWNER)), None);
    hooks.receive(&format!("{OWNER}:42:"), Some(OWNER))
}

fn claude_signal(signal: Option<&str>) -> Signal {
    match signal {
        Some("awaiting") => Signal::Opened,
        Some("busy") => Signal::Settled,
        None => Signal::Nothing,
        Some(other) => panic!("unexpected claude signal {other}"),
    }
}

fn run_claude(steps: &[Step]) -> Vec<(Option<String>, Signal)> {
    let mut hooks = ClaudeHooks::default();
    let prompt =
        json!({"session_id": SESSION, "prompt_id": TURN, "hook_event_name": "UserPromptSubmit"});
    assert_eq!(claude(&mut hooks, prompt), None);
    steps
        .iter()
        .map(|step| {
            let receipt = match *step {
                Step::Open(id) => json!({
                    "session_id": SESSION, "prompt_id": TURN, "hook_event_name": "PreToolUse",
                    "tool_use_id": id, "tool_name": "AskUserQuestion",
                    "tool_input": {"questions": [{"question": "Proceed?", "options": [{"label": "Yes"}]}]},
                }),
                Step::Settle(id) => json!({
                    "session_id": SESSION, "prompt_id": TURN, "hook_event_name": "PostToolUse",
                    "tool_use_id": id, "tool_name": "AskUserQuestion",
                }),
            };
            let signal = claude_signal(claude(&mut hooks, receipt));
            (hooks.wait_request().map(str::to_owned), signal)
        })
        .collect()
}

fn grok(hooks: &mut GrokHooks, receipt: Value) -> Signal {
    match hooks.receive(&format!("{OWNER}:{}", b64(&receipt)), Some(OWNER)) {
        Some("awaiting") => Signal::Opened,
        Some("busy") => Signal::Busy,
        None => Signal::Nothing,
        Some(other) => panic!("unexpected grok signal {other}"),
    }
}

fn run_grok(steps: &[Step]) -> Vec<(Option<String>, Signal)> {
    let mut hooks = GrokHooks::default();
    let prompt =
        json!({"hookEventName": "user_prompt_submit", "sessionId": SESSION, "promptId": TURN});
    assert_eq!(
        hooks.receive(&format!("{OWNER}:{}", b64(&prompt)), Some(OWNER)),
        Some("prompt")
    );
    steps
        .iter()
        .map(|step| {
            let signal = match *step {
                // A Grok permission wait is its tool start, then the notification.
                Step::Open(id) => {
                    grok(
                        &mut hooks,
                        json!({"hookEventName": "pre_tool_use", "sessionId": SESSION, "promptId": TURN, "toolUseId": id, "toolName": "bash"}),
                    );
                    grok(
                        &mut hooks,
                        json!({"hookEventName": "notification", "sessionId": SESSION, "notificationType": "permission_prompt"}),
                    )
                }
                Step::Settle(id) => match grok(
                    &mut hooks,
                    json!({"hookEventName": "post_tool_use", "sessionId": SESSION, "promptId": TURN, "toolUseId": id}),
                ) {
                    Signal::Busy => Signal::Settled,
                    other => other,
                },
            };
            (hooks.wait_request().map(str::to_owned), signal)
        })
        .collect()
}

fn run_codex(steps: &[Step]) -> Vec<(Option<String>, Signal)> {
    let mut tools = codex_tools::CodexTools::default();
    let prompt =
        json!({"session_id": SESSION, "turn_id": TURN, "hook_event_name": "UserPromptSubmit"});
    tools.observe_identity(&format!("{OWNER}:{}", b64(&prompt)), Some(OWNER));
    steps
        .iter()
        .map(|step| {
            let receipt = match *step {
                Step::Open(id) => json!({
                    "session_id": SESSION, "turn_id": TURN, "hook_event_name": "PreToolUse",
                    "tool_use_id": id, "tool_name": "request_user_input",
                    "tool_input": {"questions": [{"question": "Proceed?"}]},
                }),
                Step::Settle(id) => json!({
                    "session_id": SESSION, "turn_id": TURN, "hook_event_name": "PostToolUse",
                    "tool_use_id": id, "tool_name": "request_user_input",
                }),
            };
            let signal = match tools.receive(
                &format!("{OWNER}:{}", b64(&receipt)),
                Some(OWNER),
                Some(SESSION),
            ) {
                Some(codex_tools::Activity::Question(_)) => Signal::Opened,
                Some(codex_tools::Activity::Answered) => Signal::Settled,
                // Tool activity, not a wait signal: Claude and Grok publish it elsewhere.
                Some(codex_tools::Activity::Busy) => Signal::Nothing,
                None => Signal::Nothing,
                Some(_) => panic!("unexpected codex activity"),
            };
            (tools.wait_request().map(str::to_owned), signal)
        })
        .collect()
}

fn ego_frame(event: &str, id: Option<&str>) -> String {
    b64(&json!({
        "version": 1, "agent": "ego", "session": SESSION, "turn": TURN,
        "event": event, "id": id,
        "data": {"kind": "question", "question": "Proceed?", "options": [{"label": "Yes"}]},
    }))
}

fn run_ego(steps: &[Step]) -> Vec<Option<String>> {
    let mut events = EgoEvents::default();
    events.receive(&ego_frame("session_start", None));
    events.receive(&ego_frame("turn_start", None));
    steps
        .iter()
        .map(|step| {
            match *step {
                Step::Open(id) => events.receive(&ego_frame("modal_open", Some(id))),
                Step::Settle(id) => events.receive(&ego_frame("modal_end", Some(id))),
            };
            events.wait_request().map(str::to_owned)
        })
        .collect()
}

/// Catches: one receiver copy that drifts from the others, for example a
/// duplicate hook delivery that publishes a second question, or a late replay
/// of a settled request that opens its wait again.
#[test]
fn four_native_receivers_reduce_one_hook_sequence_to_the_same_wait() {
    use Step::*;
    let steps = [
        Open("q"),
        Open("q"), // duplicate delivery of the open request
        Settle("q"),
        Open("q"),   // late replay of the settled request
        Settle("r"), // settle of a request that is not open
        Open("r"),
        Settle("r"),
    ];
    let q = || Some("q".to_owned());
    let r = || Some("r".to_owned());
    let expected = vec![
        (q(), Signal::Opened),
        (q(), Signal::Nothing),
        (None, Signal::Settled),
        (None, Signal::Nothing),
        (None, Signal::Nothing),
        (r(), Signal::Opened),
        (None, Signal::Settled),
    ];
    assert_eq!(run_claude(&steps), expected, "claude");
    assert_eq!(run_grok(&steps), expected, "grok");
    assert_eq!(run_codex(&steps), expected, "codex");
    let waits: Vec<_> = expected.into_iter().map(|(wait, _)| wait).collect();
    assert_eq!(run_ego(&steps), waits, "ego");
}
