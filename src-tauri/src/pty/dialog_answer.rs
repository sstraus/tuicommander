//! The Yes or No of a person, given to the dialog that the screen shows now.

use crate::state::AppState;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The wanted row must stay selected this long before Enter. Claude 2.1.358 can
/// move its selection back to "No, exit" 150 ms after a key, and it ignores Enter up
/// to 200 ms after a paint (`claude-2.1.358-startup-ignored-answer-3815.md`).
const SETTLE: Duration = Duration::from_millis(300);

/// Shorter than the limit of `run_bounded_pty_input`, so the caller gets this verdict.
pub(crate) const ANSWER_LIMIT: Duration = Duration::from_millis(1500);

const POLL: Duration = Duration::from_millis(20);

/// The option rows of an open dialog, counted from the first option.
struct Choice {
    question: String,
    selected: usize,
    wanted: usize,
}

/// Whether an option label is the plain Yes or No of its dialog. The labels of a choice
/// that asks no yes-or-no question are not in the lists: "Trust all and continue" of the
/// Codex hook review, and both models of the Codex model choice.
fn means(label: &str, yes: bool) -> bool {
    let (word, labels): (&str, &[&str]) = if yes {
        ("Yes", &["Trust and continue"])
    } else {
        (
            "No",
            &["Back to Agent Command Center", "Continue without trusting"],
        )
    };
    // ego writes its labels in lower case.
    label
        .split_at_checked(word.len())
        .is_some_and(|(start, rest)| {
            start.eq_ignore_ascii_case(word) && (rest.is_empty() || rest.starts_with(','))
        })
        || labels.iter().any(|known| label.starts_with(known))
}

/// The one row that passes the test; two such rows are no certain answer.
fn only(options: &[String], test: impl Fn(&str) -> bool) -> Option<usize> {
    let mut found = options.iter().enumerate().filter(|&(_, row)| test(row));
    let (index, _) = found.next()?;
    found.next().is_none().then_some(index)
}

/// The text of a row without its selection marker.
fn unmarked(row: &str) -> &str {
    super::selected_choice(row).unwrap_or(row).trim()
}

/// The label of an option row, without the number that Codex puts before it.
fn label(row: &str) -> &str {
    let text = unmarked(row);
    match text.split_once(". ") {
        Some((number, label)) if number.parse::<u8>().is_ok() => label,
        _ => text,
    }
}

/// `None` unless the screen shows one selected row and one row that means the answer.
/// The options are the block of rows above the confirmation footer.
fn read_choice(rows: &[String], agent: Option<&str>, yes: bool) -> Option<Choice> {
    let dialog = super::first_run_dialog_text(rows).filter(|dialog| agent == Some(dialog.agent))?;
    let (footer, ..) = super::claude_hooks::confirmation_footer(rows)?;
    let last = rows[..footer]
        .iter()
        .rposition(|row| !row.trim().is_empty())?;
    let first = rows[..last]
        .iter()
        .rposition(|row| row.trim().is_empty())
        .map_or(0, |blank| blank + 1);
    let options = &rows[first..=last];
    Some(Choice {
        // Without the marker, so the text stays the same when the selection moves.
        question: dialog
            .text
            .lines()
            .map(unmarked)
            .collect::<Vec<_>>()
            .join("\n"),
        selected: only(options, |row| super::selected_choice(row).is_some())?,
        wanted: only(options, |row| means(label(row), yes))?,
    })
}

/// Whether a confirmation dialog with a selected option owns the bottom of the screen.
/// Its marker looks like a composer prompt, but the phone must show the whole dialog,
/// also one whose title no reader knows.
pub(crate) fn dialog_is_open(rows: &[String]) -> bool {
    super::claude_hooks::confirmation_footer(rows).is_some_and(|(footer, ..)| {
        rows[..footer]
            .iter()
            .any(|row| super::selected_choice(row).is_some())
    })
}

/// Whether an open dialog would take a typed reply as keys: its Enter confirms the
/// selected option, and its first letter can be the key of another one. Every path that
/// types the text of a person asks here first: the reply, the raw composer text, the Yes
/// and No keys and speech.
pub(crate) fn typed_reply_would_select(state: &AppState, sid: &str) -> bool {
    choice_owns_keys(state, sid)
        || question_is_unread(state, sid)
        || super::injection::opencode_dialog_is_open(state, sid)
        || super::startup_dialog::reply_would_select(state, sid)
}

/// Whether a choice dialog is open and its empty text field is not the selected row.
fn choice_owns_keys(state: &AppState, sid: &str) -> bool {
    state
        .session_maps
        .session_states
        .get(sid)
        .is_some_and(|session| session.choice_prompt.is_some())
        // A reply would join a text that is already in the field.
        && !claude_selected_row(state, sid).is_some_and(|(row, _)| names_text_row(&row.label))
}

/// The label of the text row of a Claude question while its field is empty. A question
/// with several answers draws a checkbox before it.
fn names_text_row(label: &str) -> bool {
    label
        .trim_start_matches("[ ] ")
        .starts_with("Type something")
}

/// The selected option of the live Claude question, and whether it is the text row.
/// The stored dialog is not enough: it does not follow the movement of the selection.
fn claude_selected_row(
    state: &AppState,
    sid: &str,
) -> Option<(crate::output_parser::ChoiceOption, bool)> {
    use crate::output_parser::{ParsedEvent, parse_claude_ask_user_question};
    if state
        .session_maps
        .session_states
        .get(sid)
        .is_none_or(|session| session.agent_type.as_deref() != Some("claude"))
    {
        return None;
    }
    let rows = state.grid.vt_log_buffers.get(sid)?.lock().screen_rows();
    let ParsedEvent::ChoicePrompt { options, .. } = parse_claude_ask_user_question(&rows)? else {
        return None;
    };
    let text_row = tuic_terminal::native_dialog::read_native_dialog(&rows)
        .is_some_and(|dialog| dialog.text_row);
    let row = options.into_iter().find(|option| option.highlighted)?;
    Some((row, text_row))
}

/// The key of the text row of the live Claude question while that row is selected: any
/// digit goes into its text (`claude-2.1.358-question-text-row-60-columns-3897.tcap`).
pub(crate) fn claude_text_row_key(state: &AppState, sid: &str) -> Option<String> {
    claude_selected_row(state, sid)
        .filter(|(_, text_row)| *text_row)
        .map(|(row, _)| row.key)
}

/// Whether `key` opens the text field of a Claude question with one answer. That is no
/// answer: the question stays open, and it ends when it leaves the screen.
pub(crate) fn key_opens_text_row(state: &AppState, sid: &str, key: &str) -> bool {
    let Some(label) = state
        .session_maps
        .session_states
        .get(sid)
        .filter(|session| session.agent_type.as_deref() == Some("claude"))
        .and_then(|session| {
            let prompt = session.choice_prompt.as_ref()?;
            let one_answer = prompt.selection_mode
                == Some(crate::output_parser::ChoiceSelectionMode::NavigateEnter);
            let mut options = prompt.options.iter().filter(|_| one_answer);
            Some(options.find(|option| option.key == key)?.label.clone())
        })
    else {
        return false;
    };
    names_text_row(&label) || claude_text_row_key(state, sid).as_deref() == Some(key)
}

/// The option of the open choice dialog that the text of a person names without doubt.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct NamedOption {
    /// The caller answers only this dialog: the next one can have the same keys.
    pub dialog_id: Option<String>,
    pub key: String,
}

/// `None` unless exactly one option has the text as its key or its label. A yes is only
/// the plain "Yes", because the other forms also allow later requests. A no is the only
/// option that starts with "No".
pub(crate) fn named_option(state: &AppState, sid: &str, text: &str) -> Option<NamedOption> {
    use crate::output_parser::{ChoiceOption, ChoiceSelectionMode};
    let session = state.session_maps.session_states.get(sid)?;
    let choice = session.choice_prompt.as_ref()?;
    // One key does not answer these forms. A typed text names only an option that its own
    // key answers.
    let answers_with_key = match choice.selection_mode {
        None => true,
        Some(ChoiceSelectionMode::NavigateEnter) => {
            matches!(
                session.agent_type.as_deref(),
                Some("claude" | "codex" | "ego")
            )
        }
        Some(ChoiceSelectionMode::ToggleEnter | ChoiceSelectionMode::NavigateOnly) => false,
    };
    if !answers_with_key {
        return None;
    }
    let one = |test: &dyn Fn(&ChoiceOption) -> bool| {
        let mut found = choice.options.iter().filter(|option| test(option));
        let option = found.next()?;
        found.next().is_none().then_some(option)
    };
    let text = text.trim();
    let option = match text.to_ascii_lowercase().as_str() {
        "yes" | "y" => one(&|option| option.label.eq_ignore_ascii_case("yes")),
        "no" | "n" => one(&|option| means(&option.label, false)),
        _ => one(&|option| option.key.eq_ignore_ascii_case(text))
            .or_else(|| one(&|option| option.label.eq_ignore_ascii_case(text))),
    }?;
    // Only arrows reach these: a number above 9, and the row of Codex that opens a field
    // for notes.
    let needs_arrows = option.key.parse::<u32>().is_ok_and(|number| number > 9)
        || (session.agent_type.as_deref() == Some("codex")
            && matches!(option.label.as_str(), "Other" | "None of the above"));
    (!option.key.is_empty() && !needs_arrows).then(|| NamedOption {
        dialog_id: choice.dialog_id.clone(),
        key: option.key.clone(),
    })
}

/// The keys for a tapped option that its own key does not choose: arrows from the row that is
/// selected on the screen now, and the key that confirms. The stored dialog does not follow
/// the arrow keys, and most lists wrap at both ends (`*-stale-selection-3681.tcap`), so no
/// client can count them. `None` when the parts go to the agent as they are.
pub(crate) fn live_selection_answer(
    state: &AppState,
    sid: &str,
    parts: &[impl AsRef<str>],
    signed: bool,
) -> Result<Option<Vec<String>>, String> {
    use crate::output_parser::{ChoiceOption, ChoiceSelectionMode, ParsedEvent};
    const UP: &str = "\x1b[A";
    const DOWN: &str = "\x1b[B";
    let Some((agent, stored)) = state
        .session_maps
        .session_states
        .get(sid)
        .filter(|_| signed)
        .and_then(|session| {
            let prompt = session
                .choice_prompt
                .clone()
                .or_else(|| crate::agent_hook_payload::phone_choice_prompt(&session))?;
            Some((session.agent_type.clone(), prompt))
        })
    else {
        return Ok(None);
    };
    let agent = agent.as_deref().unwrap_or_default();
    let changed = || "choice_changed".to_owned();
    let toggles = stored.selection_mode == Some(ChoiceSelectionMode::ToggleEnter);
    let [key] = parts else {
        // A page from before this rule counted the arrows itself. Only the Submit row of a
        // Claude form is safe to reach that way, because Down stops there.
        let submits = toggles
            && parts.split_last().is_some_and(|(last, downs)| {
                last.as_ref() == "\r" && downs.iter().all(|part| part.as_ref() == DOWN)
            });
        let counted = parts
            .first()
            .is_some_and(|part| [UP, DOWN].contains(&part.as_ref()));
        return if counted && !submits {
            Err(changed())
        } else {
            Ok(None)
        };
    };
    let key = key.as_ref();
    let Some(wanted) = stored.options.iter().position(|option| option.key == key) else {
        return Ok(None);
    };
    let label = stored.options[wanted].label.as_str();
    // The agents read single digits, so "10" would answer option 1.
    let has_digit = key.parse::<u32>().is_ok_and(|number| number <= 9);
    let confirm = match stored.selection_mode {
        Some(ChoiceSelectionMode::ToggleEnter) if !has_digit => " ",
        Some(ChoiceSelectionMode::NavigateEnter) => {
            let key_answers = match agent {
                // The key of this row is invented: Claude draws no number there.
                "claude" => label != "Chat about this",
                "codex" | "ego" => true,
                // The folder trust ignores digits, and those of a question are not recorded.
                "agy" => stored.amend_key.is_some(),
                _ => false,
            };
            if has_digit && key_answers {
                return Ok(None);
            }
            "\r"
        }
        // Tab opens the notes of the selected option.
        None if agent == "codex" && matches!(label, "Other" | "None of the above") => "\t",
        _ => return Ok(None),
    };
    let (rows, wraps) = state
        .grid
        .vt_log_buffers
        .get(sid)
        .map(|grid| {
            let grid = grid.lock();
            (grid.screen_rows(), grid.screen_row_wraps())
        })
        .ok_or_else(changed)?;
    // The general reader calls option 1 selected when no row has a marker. That is a guess,
    // and arrows from it could answer another option.
    let marked = |row: &String| {
        let number = row.trim_start().strip_prefix(['❯', '›']);
        number.is_some_and(|rest| rest.trim_start().starts_with(|c: char| c.is_ascii_digit()))
    };
    let general =
        || crate::output_parser::parse_choice_prompt(&rows).filter(|_| rows.iter().any(marked));
    let live = match agent {
        "agy" => crate::output_parser::parse_agy_dialog(&rows),
        "claude" => crate::output_parser::parse_claude_ask_user_question(&rows).or_else(general),
        "ego" => {
            // As the reader of the stored dialog does.
            let joined = crate::redaction::join_wrapped_rows(rows.iter().zip(wraps));
            let rows: Vec<String> = joined.split('\n').map(str::to_owned).collect();
            crate::output_parser::parse_ego_question(&rows)
        }
        _ => general(),
    };
    let Some(ParsedEvent::ChoicePrompt { title, options, .. }) = live else {
        return Err(changed());
    };
    // The stored text of a wrapped row can have other spaces.
    let words = |text: &str| text.split_whitespace().collect::<String>();
    let same = |(a, b): (&ChoiceOption, &ChoiceOption)| words(&a.label) == words(&b.label);
    if words(&title) != words(&stored.title)
        || options.len() != stored.options.len()
        || !options.iter().zip(&stored.options).all(same)
    {
        return Err(changed());
    }
    let selected = options
        .iter()
        .position(|option| option.highlighted)
        .ok_or_else(changed)?;
    let arrow = if wanted < selected { UP } else { DOWN };
    let mut keys = vec![arrow.to_owned(); wanted.abs_diff(selected)];
    keys.push(confirm.to_owned());
    Ok(Some(keys))
}

/// Whether the program reports a question that no reader could read. Its wait has an
/// empty text. The question can be a list with a selected option, so a typed "no" could
/// confirm that option. A question that the program itself describes as text without
/// options takes the reply.
fn question_is_unread(state: &AppState, sid: &str) -> bool {
    let Some(session) = state.session_maps.session_states.get(sid) else {
        return false;
    };
    let asks_for_text = session.wait_card.as_ref().is_some_and(|card| {
        session.wait_request.as_deref() == Some(card.request_id.as_str())
            && !card.questions.is_empty()
            && card.questions.iter().all(|q| q.options.is_empty())
    });
    session.awaiting_input
        && session.choice_prompt.is_none()
        && session
            .question_text
            .as_deref()
            .is_some_and(|text| text.trim().is_empty())
        && !asks_for_text
}

/// One answer: arrows until the wanted row is selected, then Enter.
struct Answer {
    question: String,
    pressed_from: Option<usize>,
    settled_since: Option<Duration>,
}

impl Answer {
    fn new(choice: &Choice) -> Self {
        Self {
            question: choice.question.clone(),
            pressed_from: None,
            settled_since: None,
        }
    }

    /// The key that the current screen allows. A row gets one arrow: an agent that
    /// ignores the key or moves the selection back gets no second one and no Enter.
    fn next_key(&mut self, choice: Option<&Choice>, now: Duration) -> Option<&'static str> {
        let Some(choice) = choice.filter(|choice| choice.question == self.question) else {
            self.settled_since = None;
            return None;
        };
        if choice.selected == choice.wanted {
            let since = *self.settled_since.get_or_insert(now);
            return (now.saturating_sub(since) >= SETTLE).then_some("\r");
        }
        self.settled_since = None;
        if self.pressed_from == Some(choice.selected) {
            return None;
        }
        self.pressed_from = Some(choice.selected);
        Some(if choice.wanted > choice.selected {
            "\x1b[B"
        } else {
            "\x1b[A"
        })
    }
}

/// The No to an OpenCode permission request: Escape opens its reject step, and Enter
/// rejects there. Enter on the request itself would confirm `Allow once`.
///
/// The step that appears after our Escape proves that the agent read it. A key of another
/// client after that can be an Escape back to the request that is not painted yet, however
/// long the agent stalls, so Enter needs `last_input` unchanged. A No that starts in an
/// open step has no Escape of its own: only the age of the last key protects it.
struct OpencodeNo {
    escaped: bool,
    /// The last key of any client when the answer began to wait for the step.
    last_input: Option<Instant>,
    settled_since: Option<Instant>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum OpencodeNoStep {
    Wait,
    Refuse,
    Key(&'static str),
}

impl OpencodeNo {
    fn new(rows: &[String], last_input: Option<Instant>) -> Option<Self> {
        // In an open step no Escape is due, also not for a request that opens later.
        let escaped = crate::output_parser::opencode_reject_step_is_empty(rows);
        let open = escaped || crate::output_parser::opencode_permission_text(rows).is_some();
        open.then_some(Self {
            escaped,
            last_input,
            settled_since: None,
        })
    }

    /// The caller reports the time of a written Escape in `last_input`.
    fn next(
        &mut self,
        rows: &[String],
        now: Instant,
        last_input: Option<Instant>,
    ) -> OpencodeNoStep {
        let settled = |since: Instant| now.saturating_duration_since(since) >= SETTLE;
        if !self.escaped {
            if !last_input.is_none_or(settled)
                || crate::output_parser::opencode_permission_text(rows).is_none()
            {
                return OpencodeNoStep::Wait;
            }
            self.escaped = true;
            return OpencodeNoStep::Key("\x1b");
        }
        if last_input != self.last_input {
            return OpencodeNoStep::Refuse;
        }
        if !crate::output_parser::opencode_reject_step_is_empty(rows) {
            self.settled_since = None;
            return OpencodeNoStep::Wait;
        }
        if settled(*self.settled_since.get_or_insert(now)) && last_input.is_none_or(settled) {
            OpencodeNoStep::Key("\r")
        } else {
            OpencodeNoStep::Wait
        }
    }
}

/// When a client last wrote a key to the session. The Escape of a Telegram Stop does not
/// count here, but it cannot follow our Escape: that write retires the Stop of the turn.
fn last_input_at(state: &AppState, sid: &str) -> Option<Instant> {
    state
        .session_maps
        .silence_states
        .get(sid)
        .and_then(|silence| silence.lock().last_input_at)
}

/// Answer the open question with Yes or No. `Ok(None)` when the answer is written,
/// `Ok(Some(reason))` with a reason of `agent_submission_rejection_detail` when no
/// Enter was written, because the screen does not prove which row it would confirm.
///
/// Each key is checked and written in one input transaction. The wait between keys
/// holds no lock, because the reader must be able to paint the reaction of the agent.
pub(crate) fn answer_yes_no(
    state: &Arc<AppState>,
    sid: &str,
    yes: bool,
    limit: Duration,
) -> Result<Option<&'static str>, String> {
    let started = Instant::now();
    let mut answer: Option<Answer> = None;
    let mut opencode_no: Option<OpencodeNo> = None;
    loop {
        {
            let transaction = state.input_transaction(sid);
            let _input = transaction.lock();
            if !state.session_maps.sessions.contains_key(sid) {
                return Ok(Some("session_not_found"));
            }
            if super::startup_dialog::managed_answer_in_progress(state, sid) {
                return Ok(Some("agent_not_ready"));
            }
            let agent = state
                .session_maps
                .session_states
                .get(sid)
                .and_then(|session| session.agent_type.clone());
            let rows = state
                .grid
                .vt_log_buffers
                .get(sid)
                .map(|grid| grid.lock().screen_rows())
                .unwrap_or_default();
            if !yes
                && answer.is_none()
                && opencode_no.is_none()
                && agent.as_deref() == Some("opencode")
            {
                opencode_no = OpencodeNo::new(&rows, last_input_at(state, sid));
            }
            let key = if let Some(no) = &mut opencode_no {
                match no.next(&rows, Instant::now(), last_input_at(state, sid)) {
                    OpencodeNoStep::Wait => None,
                    OpencodeNoStep::Refuse => return Ok(Some("selection_required")),
                    OpencodeNoStep::Key(key) => Some(key),
                }
            } else {
                let choice = read_choice(&rows, agent.as_deref(), yes);
                if answer.is_none() {
                    let Some(choice) = &choice else {
                        return answer_without_rows(state, sid, yes);
                    };
                    answer = Some(Answer::new(choice));
                }
                answer
                    .as_mut()
                    .and_then(|answer| answer.next_key(choice.as_ref(), started.elapsed()))
            };
            if let Some(key) = key {
                crate::mcp_http::session::write_pty_input(state, sid, key)?;
                if key == "\r" {
                    return Ok(None);
                }
                if let Some(no) = &mut opencode_no {
                    no.last_input = last_input_at(state, sid);
                }
            }
        }
        if started.elapsed() >= limit {
            return Ok(Some("selection_required"));
        }
        std::thread::sleep(POLL);
    }
}

/// A question whose rows cannot be read. Only a question that takes text gets the
/// letter and Enter; a dialog would confirm its selected row with that Enter.
fn answer_without_rows(
    state: &Arc<AppState>,
    sid: &str,
    yes: bool,
) -> Result<Option<&'static str>, String> {
    let Some((awaiting, dialog, declared_yes_no)) =
        state.session_maps.session_states.get(sid).map(|session| {
            let menu_agent = matches!(
                session.agent_type.as_deref(),
                Some("claude" | "codex" | "opencode")
            );
            (
                session.awaiting_input,
                session.choice_prompt.is_some() || (menu_agent && session.question_confident),
                session.declared_question.as_ref().is_some_and(|question| {
                    question.question == Some(crate::progress::ProgressQuestion::YesNo)
                }),
            )
        })
    else {
        return Ok(Some("agent_not_ready"));
    };
    if dialog || typed_reply_would_select(state, sid) {
        return Ok(Some("selection_required"));
    }
    if declared_yes_no {
        if !state
            .session_maps
            .shell_states
            .get(sid)
            .is_some_and(|shell| {
                shell.load(std::sync::atomic::Ordering::Relaxed) == super::SHELL_IDLE
            })
        {
            return Ok(Some("agent_not_ready"));
        }
        let text = if yes { "Yes" } else { "No" };
        return match super::write_human_reply_to_pty(state, sid, text) {
            super::AgentSubmissionWrite::Complete { .. } => {
                crate::pty_capture::record_input(sid, text.as_bytes());
                crate::pty_capture::record_input(sid, b"\r");
                crate::mcp_http::session::apply_input_bookkeeping(state, sid, text);
                crate::mcp_http::session::apply_input_bookkeeping(state, sid, "\r");
                Ok(None)
            }
            super::AgentSubmissionWrite::Rejected { reason, .. } => Ok(Some(reason)),
            super::AgentSubmissionWrite::Failed(detail)
            | super::AgentSubmissionWrite::Uncertain(detail) => Err(detail),
        };
    }
    if !awaiting {
        return Ok(Some("agent_not_ready"));
    }
    let key = if yes { "y\r" } else { "n\r" };
    crate::mcp_http::session::write_pty_input(state, sid, key)?;
    Ok(None)
}

/// The steps of one No to OpenCode on given screens, each with its time and the time of the
/// last key of another client. Our own Escape counts as a key from its step on.
#[cfg(test)]
pub(super) fn opencode_no_steps(
    screens: &[(Duration, Option<Duration>, &[String])],
) -> Vec<OpencodeNoStep> {
    let start = Instant::now();
    let mut own = None;
    let mut no: Option<OpencodeNo> = None;
    let mut steps = Vec::new();
    for &(now, other, rows) in screens {
        let last_input = other.max(own).map(|at| start + at);
        if no.is_none() {
            no = OpencodeNo::new(rows, last_input);
        }
        let no = no.as_mut().expect("an open request or reject step");
        let step = no.next(rows, start + now, last_input);
        if step == OpencodeNoStep::Key("\x1b") {
            own = Some(now);
            no.last_input = Some(start + now);
        }
        steps.push(step);
    }
    steps
}

/// The steps of one answer on given screens, with the time of each screen.
#[cfg(test)]
pub(super) fn keys_for_screens(
    screens: &[(Duration, Vec<String>)],
    agent: &str,
    yes: bool,
) -> Vec<Option<&'static str>> {
    let mut answer: Option<Answer> = None;
    screens
        .iter()
        .map(|(now, rows)| {
            let choice = read_choice(rows, Some(agent), yes);
            if answer.is_none() {
                answer = choice.as_ref().map(Answer::new);
            }
            answer.as_mut()?.next_key(choice.as_ref(), *now)
        })
        .collect()
}
