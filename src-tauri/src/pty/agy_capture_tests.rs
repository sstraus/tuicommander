// agy 1.5.10, recorded 2026-11-22 through `scripts/agent_capture` (isolated
// debug daemon, throwaway workspace). See `fixtures/agent_prompts/agy-1.5.10.md`.

/// Screen verdicts of a capture, `Unknown` dropped and repeats folded, split at
/// each recorded user input.
fn activity_between_inputs(fixture: &str, agent: &str) -> Vec<Vec<AgentScreenActivity>> {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture)).unwrap();
    let (rows, cols) = capture.geometry.expect("real recorded geometry");
    let mut vt_log = crate::state::VtLogBuffer::new(rows, cols, 2000);
    let mut phases = vec![Vec::new()];
    for record in &capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            phases.push(Vec::new());
            continue;
        }
        vt_log.process(&record.data);
        let activity = detect_agent_screen_activity_at(
            Some(agent),
            &vt_log.screen_rows(),
            Some(usize::from(cols)),
        );
        let phase = phases.last_mut().unwrap();
        if activity != AgentScreenActivity::Unknown && phase.last() != Some(&activity) {
            phase.push(activity);
        }
    }
    phases
}

/// Catches: the trust picker's `> Yes, I trust this folder` row read as a ready
/// composer, and the composer that stays visible during a turn read as Ready.
#[test]
fn agy_trust_turn_capture_is_ready_only_at_the_composer() {
    use AgentScreenActivity::{Ready, Working};
    let phases = activity_between_inputs("agy-1.5.10-trust-turn.tcap", "agy");
    // Inputs: Enter on the trust picker, the prompt text, Enter.
    assert_eq!(phases.len(), 4);
    assert_eq!(phases[0], [], "the trust picker is not a composer");
    assert_eq!(phases[1], [Ready], "trusted workspace, empty composer");
    assert_eq!(
        phases[2],
        [],
        "the text and its Enter were written together"
    );
    assert_eq!(
        phases[3],
        [Ready, Working, Ready],
        "the draft echo, one turn, then the empty composer"
    );
}

/// Catches: `Model unavailable … retrying` rows, drawn above a visible empty
/// composer for minutes, read as a finished turn.
#[test]
fn agy_model_retry_capture_stays_working_after_submit() {
    let phases = activity_between_inputs("agy-1.5.10-model-unavailable.tcap", "agy");
    let after_submit = phases.last().unwrap();
    assert_eq!(
        after_submit[..2],
        [AgentScreenActivity::Ready, AgentScreenActivity::Working]
    );
    assert!(
        !after_submit[2..].contains(&AgentScreenActivity::Ready),
        "the retry loop never returned to the composer: {after_submit:?}"
    );
}

/// What a client sees at each recorded user input: the open picker, if any.
fn agy_prompts_at_inputs(
    fixture: &str,
) -> (Vec<Option<crate::output_parser::ChoicePromptPayload>>, bool) {
    let mut prompts = Vec::new();
    let mut final_awaiting = false;
    replay_native_question(fixture, "agy", |record, session| {
        if record.direction == crate::pty_capture::CaptureDirection::Input {
            assert_eq!(session.awaiting_input, session.choice_prompt.is_some());
            prompts.push(session.choice_prompt.clone());
        }
        final_awaiting = session.awaiting_input;
    });
    (prompts, final_awaiting)
}

fn agy_labels(prompt: &crate::output_parser::ChoicePromptPayload) -> Vec<&str> {
    prompt
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect()
}

/// Catches: an agy session that waits on its workspace-trust picker while the
/// tab shows idle.
#[tokio::test]
async fn agy_trust_picker_awaits_until_enter() {
    let (prompts, final_awaiting) = agy_prompts_at_inputs("agy-1.5.10-trust-turn.tcap");
    let trust = prompts[0]
        .as_ref()
        .expect("trust picker at the first Enter");
    assert_eq!(trust.title, "Do you trust the contents of this project?");
    assert_eq!(agy_labels(trust), ["Yes, I trust this folder", "No, exit"]);
    assert!(trust.options[0].highlighted && trust.options[1].destructive);
    assert_eq!(
        trust.selection_mode,
        Some(crate::output_parser::ChoiceSelectionMode::NavigateEnter)
    );
    assert_eq!(prompts[1..], [None, None], "Enter settled the picker");
    assert!(!final_awaiting);
}

/// Catches: a command approval that leaves the session working with no wait,
/// or a wait that survives the approving Enter.
#[tokio::test]
async fn agy_command_approval_awaits_with_the_command_and_retracts() {
    let (prompts, final_awaiting) = agy_prompts_at_inputs("agy-1.5.10-command-approval.tcap");
    // Inputs: trust Enter, prompt text, Enter, approval Enter.
    assert_eq!(prompts.len(), 4);
    let approval = prompts[3]
        .as_ref()
        .expect("approval picker at the last Enter");
    assert_eq!(approval.title, "Run this command? date -u");
    assert_eq!(
        agy_labels(approval),
        [
            "Yes, run command",
            "Yes, and always allow in this conversation for commands that start with 'date'",
            "Yes, and always allow for commands that start with 'date' (Persist to settings.json)",
            "No, cancel",
        ]
    );
    assert!(approval.options[3].destructive);
    assert_eq!(approval.amend_key.as_deref(), Some("amend"));
    assert!(!final_awaiting, "the approving Enter retracts the wait");
}

/// Catches: the native question form missing from clients, and a wait that
/// clears on the arrow key instead of the selecting Enter.
#[tokio::test]
async fn agy_native_question_awaits_through_navigation_until_enter() {
    let (prompts, final_awaiting) = agy_prompts_at_inputs("agy-1.5.10-question.tcap");
    // Inputs: trust Enter, prompt text, Enter, Down, Enter.
    assert_eq!(prompts.len(), 5);
    let question = prompts[3].as_ref().expect("question form at the arrow key");
    assert_eq!(question.title, "Select a colour:");
    assert_eq!(
        agy_labels(question),
        ["red", "green", "blue", "Write-in..."]
    );
    assert!(question.options[0].highlighted);
    // Cursor movement does not publish the prompt again; the wait must hold.
    assert_eq!(
        prompts[4].as_ref(),
        Some(question),
        "still open at the selecting Enter"
    );
    assert!(!final_awaiting);
}

/// Catches: an approval in a narrow terminal that no reader finds, because agy wraps its
/// labels at column 0 and cuts its footer at the width of the terminal.
#[tokio::test]
async fn agy_narrow_command_approval_shows_every_whole_label() {
    let mut last = None;
    replay_native_question(
        "agy-1.6.1-command-approval-40-columns-3893.tcap",
        "agy",
        |_, session| last = Some(session.clone()),
    );
    let last = last.unwrap();
    assert!(last.awaiting_input, "{last:?}");
    let approval = last.choice_prompt.expect("open command approval");
    assert_eq!(approval.title, "Run this command? date -u");
    assert_eq!(
        agy_labels(&approval),
        [
            "Yes, run command",
            "Yes, and always allow in this conversation for commands that start with 'date'",
            "Yes, and always allow for commands that start with 'date' (Persist to settings.json)",
            "No, cancel",
        ]
    );
    assert!(approval.options[0].highlighted && approval.options[3].destructive);
}

/// Catches: the approval of a tool, which has no `Requesting permission for:` row, missing
/// from clients, or its wait surviving the granting Enter.
#[tokio::test]
async fn agy_narrow_tool_approval_awaits_until_enter() {
    let mut at_enter = None;
    let mut last = None;
    replay_native_question(
        "agy-1.6.1-tool-approval-40-columns-3893.tcap",
        "agy",
        |record, session| {
            if record.direction == crate::pty_capture::CaptureDirection::Input {
                at_enter = Some(session.clone());
            }
            last = Some(session.clone());
        },
    );
    let at_enter = at_enter.unwrap();
    assert!(at_enter.awaiting_input, "{at_enter:?}");
    let approval = at_enter.choice_prompt.expect("open tool approval");
    assert_eq!(
        approval.title,
        "Grant requested permission? tool:ask_question"
    );
    assert_eq!(
        agy_labels(&approval),
        [
            "Yes, grant permission",
            "Yes, and always grant permission for 'tool:ask_question' in this conversation",
            "Yes, and always grant permission for 'tool:ask_question' (Persist to settings.json)",
            "No, deny permission",
            "No, and always deny permission for 'tool:ask_question' in this conversation",
            "No, and always deny permission for 'tool:ask_question' (Persist to settings.json)",
        ]
    );
    assert_eq!(
        approval
            .options
            .iter()
            .map(|option| option.destructive)
            .collect::<Vec<_>>(),
        [false, false, false, true, true, true]
    );
    let last = last.unwrap();
    assert!(
        !last.awaiting_input && last.choice_prompt.is_none(),
        "{last:?}"
    );
}

/// Catches: a question on a phone-wide terminal without a text and without buttons, because
/// agy wraps its title and its labels at column 0.
#[tokio::test]
async fn agy_narrow_question_shows_the_whole_title_and_labels_until_enter() {
    let mut at_inputs = Vec::new();
    let mut last = None;
    replay_native_question(
        "agy-1.6.4-question-40-columns-3916.tcap",
        "agy",
        |record, session| {
            if record.direction == crate::pty_capture::CaptureDirection::Input {
                at_inputs.push(session.clone());
            }
            last = Some(session.clone());
        },
    );
    // Inputs: prompt text, Enter, the granting Enter, Down, Enter.
    assert_eq!(at_inputs.len(), 5);
    let open = &at_inputs[3];
    assert!(open.awaiting_input, "{open:?}");
    let question = open.choice_prompt.as_ref().expect("question at Down");
    assert_eq!(
        question.title,
        "Which storage backend should the new service use for its long term data?"
    );
    assert_eq!(
        agy_labels(question),
        [
            "PostgreSQL with one schema for each customer",
            "SQLite with one file for each customer",
            "Plain files",
            "Write-in...",
        ]
    );
    assert!(question.options[0].highlighted);
    assert!(at_inputs[4].awaiting_input, "still open at the last Enter");
    let last = last.unwrap();
    assert!(
        !last.awaiting_input && last.choice_prompt.is_none(),
        "{last:?}"
    );
}
