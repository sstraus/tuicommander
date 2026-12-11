//! Apply a review suggestion to a file in a checkout, guarded by the lines the
//! reviewer saw. The suggestion is untrusted bot or human text: it is written only
//! when the target lines still read exactly as in the review hunk, otherwise the
//! write is refused with the reason. Undo is the same edit in reverse, under the
//! same guard, so a later change to those lines is never overwritten.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SuggestionEdit {
    /// Absolute checkout root the file lives in (the focused worktree).
    pub root: String,
    /// Repository-relative path from the review thread.
    pub path: String,
    /// First and last target line, 1-based and inclusive. `end_line = start_line - 1`
    /// names an empty range (an insertion before `start_line`).
    pub start_line: usize,
    pub end_line: usize,
    /// The review hunk; the expected lines are its new-side lines in the range.
    #[serde(default)]
    pub diff_hunk: Option<String>,
    /// Expected lines given directly (undo); wins over `diff_hunk`.
    #[serde(default)]
    pub expected: Option<Vec<String>>,
    pub replacement: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppliedSuggestion {
    pub path: String,
    /// The range the written lines now occupy.
    pub start_line: usize,
    pub end_line: usize,
    /// The lines that were replaced, for undo.
    pub previous: Vec<String>,
    /// The lines that were written.
    pub applied: Vec<String>,
}

fn header_start(header: &str) -> Option<usize> {
    // "@@ -a,b +c,d @@ context" -> c
    let plus = header
        .split_whitespace()
        .find(|part| part.starts_with('+'))?;
    plus[1..].split(',').next()?.parse().ok()
}

/// The new-side lines `start..=end` of a review hunk.
pub(crate) fn hunk_lines(hunk: &str, start: usize, end: usize) -> Result<Vec<String>, String> {
    let mut lines = hunk.lines();
    let mut number = lines
        .next()
        .and_then(header_start)
        .ok_or("The review hunk has no header")?;
    let mut found = Vec::new();
    for line in lines {
        if line.starts_with('-') || line.starts_with('\\') {
            continue;
        }
        if (start..=end).contains(&number) {
            found.push(line.get(1..).unwrap_or_default().to_owned());
        }
        number += 1;
    }
    if found.len() != end + 1 - start {
        return Err(format!(
            "The review hunk does not cover lines {start}-{end}; open the file and edit it by hand"
        ));
    }
    Ok(found)
}

/// Replace lines `start..=end` of `content` when they equal `expected`. Keeps the
/// file's line ending and a missing final newline.
pub(crate) fn replace_lines(
    content: &str,
    start: usize,
    end: usize,
    expected: &[String],
    replacement: &str,
) -> Result<(String, Vec<String>, Vec<String>), String> {
    let eol = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    let strip = |l: &str| l.trim_end_matches('\n').trim_end_matches('\r').to_owned();
    if start == 0 || end + 1 < start || end > lines.len() {
        return Err(format!(
            "Lines {start}-{end} are outside the file ({} lines)",
            lines.len()
        ));
    }
    let current: Vec<String> = lines[start - 1..end].iter().map(|l| strip(l)).collect();
    if current != expected {
        return Err(format!(
            "Lines {start}-{end} changed since the review; the suggestion was not applied"
        ));
    }
    let body = replacement.strip_suffix('\n').unwrap_or(replacement);
    let applied: Vec<String> = if replacement.is_empty() {
        Vec::new()
    } else {
        body.split('\n')
            .map(|l| l.trim_end_matches('\r').to_owned())
            .collect()
    };
    let last_had_eol = end == 0 || end < lines.len() || content.ends_with('\n');
    let mut out = String::with_capacity(content.len() + replacement.len());
    lines[..start - 1].iter().for_each(|l| out.push_str(l));
    for (index, line) in applied.iter().enumerate() {
        out.push_str(line);
        if index + 1 < applied.len() || last_had_eol || end < start {
            out.push_str(eol);
        }
    }
    lines[end..].iter().for_each(|l| out.push_str(l));
    Ok((out, current, applied))
}

/// The file inside `root`; a review path never leaves its checkout.
fn target(root: &str, path: &str) -> Result<PathBuf, String> {
    if !crate::fs::is_absolute_on_any_platform(root) {
        return Err("The checkout root must be an absolute path".into());
    }
    if path.is_empty()
        || crate::fs::is_absolute_on_any_platform(path)
        || path.starts_with(['/', '\\'])
        || path.split(['/', '\\']).any(|part| part == "..")
    {
        return Err(format!("Refused review path {path:?}"));
    }
    Ok(Path::new(root).join(path))
}

pub(crate) fn apply_suggestion(edit: SuggestionEdit) -> Result<AppliedSuggestion, String> {
    let file = target(&edit.root, &edit.path)?;
    let expected = match (edit.expected, edit.diff_hunk.as_deref()) {
        (Some(lines), _) => lines,
        (None, Some(hunk)) => hunk_lines(hunk, edit.start_line, edit.end_line)?,
        (None, None) => return Err("Nothing to compare the target lines with".into()),
    };
    let content =
        std::fs::read_to_string(&file).map_err(|e| format!("Cannot read {}: {e}", edit.path))?;
    let (updated, previous, applied) = replace_lines(
        &content,
        edit.start_line,
        edit.end_line,
        &expected,
        &edit.replacement,
    )?;
    std::fs::write(&file, updated).map_err(|e| format!("Cannot write {}: {e}", edit.path))?;
    let end_line = edit.start_line + applied.len() - 1;
    Ok(AppliedSuggestion {
        path: edit.path,
        start_line: edit.start_line,
        end_line,
        previous,
        applied,
    })
}

async fn apply_blocking(edit: SuggestionEdit) -> Result<AppliedSuggestion, String> {
    tokio::task::spawn_blocking(move || apply_suggestion(edit))
        .await
        .map_err(|e| format!("Suggestion task failed: {e}"))?
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn apply_review_suggestion(
    edit: SuggestionEdit,
) -> Result<AppliedSuggestion, String> {
    apply_blocking(edit).await
}

#[derive(Deserialize)]
pub(crate) struct ApplyBody {
    edit: SuggestionEdit,
}

/// HTTP twin of [`apply_review_suggestion`].
pub(crate) async fn endpoint(axum::Json(body): axum::Json<ApplyBody>) -> axum::response::Response {
    crate::mcp_http::json_result(apply_blocking(body.edit).await)
}

/// One review thread as fenced, untrusted prompt text for an agent.
#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn pr_thread_agent_prompt(thread: serde_json::Value) -> String {
    tuic_git::review_bots::render_thread_prompt(&thread)
}

#[derive(Deserialize)]
pub(crate) struct PromptBody {
    thread: serde_json::Value,
}

/// HTTP twin of [`pr_thread_agent_prompt`].
pub(crate) async fn prompt_endpoint(
    axum::Json(body): axum::Json<PromptBody>,
) -> axum::response::Response {
    crate::mcp_http::json_result::<String>(Ok(pr_thread_agent_prompt(body.thread).await))
}

#[cfg(test)]
#[path = "review_suggestion_tests.rs"]
mod tests;
