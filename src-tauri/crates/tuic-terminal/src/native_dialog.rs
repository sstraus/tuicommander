//! Native answer-frame recognition shared by parsing, chrome and input bookkeeping.
use crate::{chrome::is_separator_line, output_parser::ChoiceSelectionMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Question,
    Permission,
    Elicitation,
}

#[derive(Clone, Copy, Debug)]
pub struct NativeDialog {
    pub kind: DialogKind,
    pub footer: usize,
    pub title: Option<usize>,
    pub options: Option<usize>,
    pub selection_mode: Option<ChoiceSelectionMode>,
    /// The selected row is the text field of a question: a digit goes into the text.
    pub text_row: bool,
}

/// The historical column-zero footer remains valid without a complete frame.
/// Indented/arrow-first forms require the native frame, not trimmed prose.
pub fn legacy_question_footer(row: &str) -> bool {
    (row.starts_with("Enter to select") || row.starts_with("enter to select"))
        && !crate::output_parser::line_is_diff_or_code_context(row)
}

pub fn has_footer_action(row: &str, action: &str) -> bool {
    row.split(['·', '|', '•'])
        .any(|part| part.trim().eq_ignore_ascii_case(action))
}

/// Permission frames expose cancel plus confirm or amend; contextual hints may follow.
pub fn permission_footer(row: &str) -> bool {
    has_footer_action(row, "esc to cancel")
        && (has_footer_action(row, "tab to amend") || has_footer_action(row, "enter to confirm"))
}

/// The hint that Claude adds on the text row of a question.
fn edits_text(row: &str) -> bool {
    row.split('·')
        .any(|part| part.trim().starts_with("ctrl+g to edit"))
}

/// The footer that starts at `index` and its last row. Below 61 columns Claude breaks the
/// footer of the text row, which is the longest one, onto a second row.
fn footer_row(rows: &[impl AsRef<str>], index: usize) -> (std::borrow::Cow<'_, str>, usize) {
    let row = rows[index].as_ref();
    if edits_text(row)
        && !has_footer_action(row, "esc to cancel")
        && let Some(rest) = rows.get(index + 1).map(|rest| rest.as_ref().trim())
    {
        return (format!("{} {rest}", row.trim_end()).into(), index + 1);
    }
    (row.into(), index)
}

pub fn read_native_dialog(rows: &[impl AsRef<str>]) -> Option<NativeDialog> {
    for footer in (0..rows.len()).rev() {
        let (row, last_footer_row) = footer_row(rows, footer);
        let row = row.as_ref();
        let legacy = legacy_question_footer(row);
        let mut toggle = has_footer_action(row, "space to toggle");
        let text_row = edits_text(row)
            || has_footer_action(row, "↑/↓ to navigate")
                && has_footer_action(row, "enter to submit");
        let native_kind = if row.starts_with("  ")
            && !row.starts_with("   ")
            && has_footer_action(row, "esc to cancel")
            // A narrow footer of the text row has no room for the arrows.
            && (text_row
                || has_footer_action(row, "↑/↓ to navigate")
                    && (toggle
                        || has_footer_action(row, "enter to select")
                        || has_footer_action(row, "enter to confirm")))
        {
            Some((DialogKind::Question, 2))
        } else if row.starts_with(' ') && !row.starts_with("  ") && permission_footer(row) {
            Some((DialogKind::Permission, 1))
        } else if row.starts_with("  ")
            && !row.starts_with("   ")
            && has_footer_action(row, "enter to submit")
            && has_footer_action(row, "esc to cancel")
        {
            Some((DialogKind::Elicitation, 2))
        } else {
            None
        };
        if !legacy && native_kind.is_none() {
            continue;
        }
        if legacy {
            return Some(NativeDialog {
                kind: DialogKind::Question,
                footer,
                title: None,
                options: None,
                selection_mode: Some(ChoiceSelectionMode::NavigateEnter),
                text_row: false,
            });
        }
        let (kind, indent) = native_kind?;
        // Every frame can close with one labelled horizontal rule. A step shorter
        // than the one it replaces leaves blank rows above that rule.
        // A composer/HUD or any other content below still owns the screen.
        let mut below = rows[last_footer_row + 1..]
            .iter()
            .map(|row| row.as_ref().trim_end())
            .filter(|row| !row.is_empty())
            .peekable();
        below.next_if(|row| row.starts_with("────") && row.ends_with('─'));
        if below.next().is_some() {
            continue;
        }
        let separator = rows[..footer].iter().rposition(|r| {
            let r = r.as_ref();
            !r.starts_with(char::is_whitespace)
                && is_separator_line(r)
                && r.chars()
                    .all(|c| matches!(c, '─' | '━' | '═' | '—' | '╌' | '╍'))
        });
        let start = if kind == DialogKind::Elicitation {
            let header = rows[..footer].iter().rposition(|row| {
                let Some(counter) = row.as_ref().strip_prefix("  Field ") else {
                    return false;
                };
                let counter = counter.trim_end();
                // Cursor navigation adds this validation summary to the Field header.
                let counter = if let Some((counter, unanswered)) = counter.split_once(" (") {
                    let Some(unanswered) = unanswered.strip_suffix(" required unanswered)") else {
                        return false;
                    };
                    if !unanswered.parse::<usize>().is_ok_and(|count| count > 0) {
                        return false;
                    }
                    counter
                } else {
                    counter
                };
                let Some((current, total)) = counter.split_once('/') else {
                    return false;
                };
                matches!((current.parse::<usize>(), total.parse::<usize>()),
                    (Ok(current), Ok(total)) if current > 0 && current <= total)
            })?;
            header + 1
        } else if let Some(separator) = separator {
            separator + 1
        } else if kind == DialogKind::Question
            && rows[..footer]
                .iter()
                .find(|r| !r.as_ref().trim().is_empty())
                .is_some_and(|r| r.as_ref().starts_with("  Ask "))
        {
            // A short terminal can scroll the separator offscreen, but retains the header.
            0
        } else {
            continue;
        };
        let mut selected = false;
        let mut first_option = None;
        let mut count = 0;
        for (index, row) in rows.iter().enumerate().take(footer).skip(start) {
            let row = row.as_ref();
            let leading = row.len() - row.trim_start().len();
            selected |= leading == indent && row.trim_start().starts_with(['❯', '›', '>']);
            let option = if leading == indent {
                row.trim_start()
                    .strip_prefix(['❯', '›', '>', '↑', '↓'])
                    .and_then(|text| text.strip_prefix(' '))
            } else if leading == indent + 2 {
                Some(row.trim_start())
            } else {
                None
            };
            if option
                .and_then(|text| text.split_once(". "))
                .is_some_and(|(key, label)| {
                    let numbered = !key.is_empty()
                        && key.bytes().all(|b| b.is_ascii_digit())
                        && !label.is_empty();
                    toggle |= numbered && (label.starts_with("[ ] ") || label.starts_with("[✔] "));
                    numbered
                        && (kind != DialogKind::Elicitation
                            || key.parse::<usize>() == Ok(count + 1))
                })
            {
                first_option.get_or_insert(index);
                count += 1;
            }
        }
        if !selected || count < 2 {
            continue;
        }
        let first = first_option?;
        let title = if kind == DialogKind::Elicitation {
            (start..first).find(|&index| !rows[index].as_ref().trim().is_empty())
        } else {
            (start..first)
                .rev()
                .find(|&index| !rows[index].as_ref().trim().is_empty())
        };
        let Some(title) = title else {
            continue;
        };
        if kind == DialogKind::Question
            && !rows[start..title]
                .iter()
                .any(|r| r.as_ref().starts_with("  Ask "))
        {
            continue;
        }
        return Some(NativeDialog {
            kind,
            footer,
            title: Some(title),
            options: Some(first),
            selection_mode: (kind != DialogKind::Permission).then_some(if toggle {
                ChoiceSelectionMode::ToggleEnter
            } else {
                ChoiceSelectionMode::NavigateEnter
            }),
            text_row: kind == DialogKind::Question && text_row,
        });
    }
    None
}
