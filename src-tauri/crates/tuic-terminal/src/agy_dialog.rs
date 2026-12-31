use crate::output_parser::{ChoiceOption, ChoiceSelectionMode, ParsedEvent};

const TRUST: &str = "  ↑/↓ Navigate · enter Confirm";
/// The approval of a tool has only the first two of these hints.
const APPROVAL: &str = "  ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command";
const QUESTION: &str = "  ↑/↓ Navigate · enter Select · esc Skip";

/// The dialog that a navigation footer belongs to. agy cuts the footer at the width of
/// the terminal; a rest that fits two dialogs names none.
fn footer_kind(row: &str) -> Option<&'static str> {
    let row = row.trim_end();
    if !row.starts_with("  ↑/↓ Navigate · ") {
        return None;
    }
    let mut kinds = [TRUST, APPROVAL, QUESTION]
        .into_iter()
        .filter(|kind| kind.starts_with(row));
    kinds.next().filter(|_| kinds.next().is_none())
}

fn joined(rows: &[String]) -> String {
    rows.iter()
        .map(|row| row.trim())
        .collect::<Vec<_>>()
        .join(" ")
}

/// agy pickers: workspace trust, the approval of a command or a tool, and the native
/// question form (recorded in `agy-1.5.10-*.tcap`, `agy-1.6.1-*-3893.tcap` and
/// `agy-1.6.4-question-40-columns-3916.tcap`). All end
/// with a navigation footer that starts at column 2, followed by at most one hint and
/// mode row. Enter selects the highlighted row. The digit 4 of a command approval declines it
/// at once (`agy-1.6.1-approval-stale-selection-3681.tcap`), and the folder trust ignores
/// digits; the other digits are not recorded. A label of an approval or a question form that
/// does not fit continues at column 0, and so does the title of a question form.
pub fn parse_agy_dialog(screen_rows: &[String]) -> Option<ParsedEvent> {
    lazy_static::lazy_static! {
        static ref OPTION_RE: regex::Regex =
            regex::Regex::new(r"^(> |  )(?:([1-9]\d*)\. )?(\S.*?)\s*$").unwrap();
        static ref CONTINUATION_RE: regex::Regex = regex::Regex::new(r"^[^\s>]").unwrap();
        static ref QUESTION_RE: regex::Regex =
            regex::Regex::new(r"^Question [1-9]\d*/[1-9]\d*: (\S.*?)\s*$").unwrap();
    }
    let blank = |index: usize| screen_rows[index].trim().is_empty();
    let content_end = screen_rows.iter().rposition(|row| !row.trim().is_empty())? + 1;
    let (footer, kind) = (content_end.saturating_sub(2)..content_end)
        .rev()
        .find_map(|index| Some((index, footer_kind(&screen_rows[index])?)))?;

    let mut end = footer;
    while end > 0 && blank(end - 1) {
        end -= 1;
    }
    if end == footer {
        return None;
    }
    // The approval question sits directly above its options, so the option block starts
    // at option 1, or without numbers below the first row that is not an option.
    let numbered = kind != TRUST;
    let mut first = end;
    let mut label_end = end;
    let mut options: Vec<ChoiceOption> = Vec::new();
    while first > 0 && !(numbered && options.last().is_some_and(|option| option.key == "1")) {
        let row = &screen_rows[first - 1];
        let Some(caps) = OPTION_RE
            .captures(row)
            .filter(|caps| caps.get(2).is_some() == numbered)
        else {
            if numbered && CONTINUATION_RE.is_match(row) {
                first -= 1;
                continue;
            }
            break;
        };
        let mut label = caps[3].to_owned();
        if first < label_end {
            label.push(' ');
            label.push_str(&joined(&screen_rows[first..label_end]));
        }
        label_end = first - 1;
        options.push(ChoiceOption {
            key: caps
                .get(2)
                .map_or_else(String::new, |key| key.as_str().to_owned()),
            highlighted: &caps[1] == "> ",
            destructive: label == "No" || label.starts_with("No, "),
            label,
            hint: None,
        });
        first -= 1;
    }
    options.reverse();
    for (index, option) in options.iter_mut().enumerate() {
        let key = (index + 1).to_string();
        if option.key.is_empty() {
            option.key = key;
        } else if option.key != key {
            return None;
        }
    }
    if options.len() < 2 || options.iter().filter(|option| option.highlighted).count() != 1 {
        return None;
    }

    // Paragraphs above the options, nearest first.
    let mut cursor = first;
    let mut paragraph = || {
        while cursor > 0 && blank(cursor - 1) {
            cursor -= 1;
        }
        let end = cursor;
        while cursor > 0 && !blank(cursor - 1) {
            cursor -= 1;
        }
        (cursor < end).then(|| &screen_rows[cursor..end])
    };
    let nearest = paragraph()?;
    let title = if kind == QUESTION {
        if !nearest.iter().all(|row| CONTINUATION_RE.is_match(row)) {
            return None;
        }
        QUESTION_RE.captures(&joined(nearest))?[1].to_owned()
    } else if kind == APPROVAL {
        let question = joined(nearest);
        if !question.ends_with('?') || nearest[0].starts_with(' ') {
            return None;
        }
        let subject = match paragraph()? {
            [header, command @ ..]
                if header.trim_end() == "Requesting permission for:" && !command.is_empty() =>
            {
                command
            }
            tool @ [first, ..]
                if question == "Grant requested permission?" && first.starts_with("tool:") =>
            {
                tool
            }
            _ => return None,
        };
        format!("{question} {}", joined(subject))
    } else {
        // Trust: `Do you trust …?`, a blank row, then one explanation row.
        let [_explanation] = nearest else { return None };
        let [question] = paragraph()? else {
            return None;
        };
        if !question.starts_with("Do you trust ") || !question.trim_end().ends_with('?') {
            return None;
        }
        question.trim_end().to_owned()
    };
    Some(ParsedEvent::ChoicePrompt {
        title,
        options,
        selection_mode: Some(ChoiceSelectionMode::NavigateEnter),
        dismiss_key: (kind != TRUST).then(|| "cancel".to_owned()),
        amend_key: (kind == APPROVAL).then(|| "amend".to_owned()),
    })
}
