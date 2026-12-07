//! Current-document coordinates for saved text edits, independent of repository history.
use gix::diff::blob::{Algorithm, InternedInput, diff_with_slider_heuristics};

/// Inline changed text only while it stays a short excerpt: past this the
/// prompt costs more than the agent reading the ranges itself.
const MAX_INLINE_LINES: usize = 20;
const MAX_INLINE_BYTES: usize = 1500;

/// The changed part of a saved document, in current-file coordinates.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ChangedLines {
    /// Compact one-based inclusive ranges; deletions name the surviving adjacent line.
    pub ranges: String,
    /// The current text of every changed line, or `None` when the change is too
    /// large to inline or removes lines (new text cannot show what disappeared).
    pub lines: Option<Vec<ChangedLine>>,
}

/// One changed line: its one-based number in the current file and its text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ChangedLine {
    pub line: u32,
    pub text: String,
}

pub fn changed_lines(before: &str, after: &str) -> Option<ChangedLines> {
    let input = InternedInput::new(before, after);
    let diff = diff_with_slider_heuristics(Algorithm::Myers, &input);
    let last_line = u32::try_from(after.lines().count())
        .unwrap_or(u32::MAX)
        .max(1);
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    let mut removes_lines = false;
    for hunk in diff.hunks() {
        removes_lines |= hunk.before.len() > hunk.after.len();
        // A deletion has no new lines: include its surviving neighbour, including at EOF.
        let start = if hunk.after.is_empty() {
            hunk.after.start.max(1)
        } else {
            hunk.after.start.saturating_add(1)
        }
        .min(last_line);
        let end = hunk.after.end.max(start).min(last_line);
        if let Some(previous) = ranges
            .last_mut()
            .filter(|previous| start <= previous.1.saturating_add(1))
        {
            previous.1 = previous.1.max(end);
        } else {
            ranges.push((start, end));
        }
    }
    if ranges.is_empty() {
        return None;
    }
    let lines = (!removes_lines)
        .then(|| inline_lines(after, &ranges))
        .flatten();
    let ranges = ranges
        .into_iter()
        .map(|(start, end)| {
            if start == end {
                start.to_string()
            } else {
                format!("{start}-{end}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    Some(ChangedLines { ranges, lines })
}

fn inline_lines(after: &str, ranges: &[(u32, u32)]) -> Option<Vec<ChangedLine>> {
    let current: Vec<&str> = after.lines().collect();
    let mut lines = Vec::new();
    let mut bytes = 0;
    for &(start, end) in ranges {
        for line in start..=end {
            let text = current.get(line as usize - 1)?.trim_end_matches('\r');
            bytes += text.len();
            if lines.len() == MAX_INLINE_LINES || bytes > MAX_INLINE_BYTES {
                return None;
            }
            lines.push(ChangedLine {
                line,
                text: text.to_owned(),
            });
        }
    }
    Some(lines)
}
