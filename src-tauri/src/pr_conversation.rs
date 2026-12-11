//! Conversational bots in a PR conversation: the commands bots advertise, which
//! bot replies answer which command, and the one write the PR tab makes into a
//! bot's comment (ticking a task checkbox).
//!
//! Every body is untrusted. Parsing only fills the comment box or groups
//! comments for display; nothing here runs a command.
use crate::provider_gateway::contracts::Origin;
use crate::{
    github_pr_api::{PrApi, RepoApi},
    state::AppState,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Commands kept per bot; help comments can list hundreds of options.
const MAX_COMMANDS_PER_BOT: usize = 40;
/// Longest command or description kept, in characters.
const MAX_TEXT_CHARS: usize = 120;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConversationComment {
    pub id: String,
    pub login: String,
    pub bot: bool,
    pub body: String,
    pub created_at: String,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BotCommand {
    /// The bot's mention handle (`[bot]` suffix stripped).
    pub bot: String,
    /// What the composer inserts, e.g. `@reviewer full review` or `/recheck`.
    pub command: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReplyLink {
    pub reply_id: String,
    pub command_id: String,
    /// `quote`: the reply quotes the command or links it. `order`: it only came
    /// next in time from the addressed bot, a weak match shown as "grouped".
    pub matched: &'static str,
    /// The reply asks the commander something back.
    pub asks: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommandEntry {
    /// The comment that addressed a bot.
    pub comment_id: String,
    pub bot: String,
    pub author: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConversationView {
    /// Mention handles of the bots that posted on this PR, first seen first.
    pub bots: Vec<String>,
    pub commands: Vec<BotCommand>,
    pub addressed: Vec<CommandEntry>,
    pub replies: Vec<ReplyLink>,
}

/// `review-bot[bot]` -> `review-bot`.
fn handle(login: &str) -> &str {
    login.strip_suffix("[bot]").unwrap_or(login)
}

fn clip(text: &str) -> String {
    let flat = text
        .split_whitespace()
        .map(|w| w.chars().filter(|c| !c.is_control()).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ");
    match flat.char_indices().nth(MAX_TEXT_CHARS) {
        Some((cut, _)) => flat[..cut].to_owned(),
        None => flat,
    }
}

/// Inline code spans of one line with the text after each span.
fn code_spans(line: &str) -> Vec<(&str, &str)> {
    let mut spans = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('`') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('`') else { break };
        spans.push((&after[..close], &after[close + 1..]));
        rest = &after[close + 1..];
    }
    spans
}

/// The text after a command span, up to the next span: `| Rerun all |` -> `Rerun all`.
fn description(after: &str) -> String {
    let until_next = after.split('`').next().unwrap_or_default();
    clip(until_next.trim_matches(|c: char| c.is_whitespace() || "|-:–—".contains(c)))
}

/// Commands a bot advertises in its own comments: inline code that starts with
/// `@<its handle>` or with `/word`.
fn commands_in(comment: &ConversationComment) -> Vec<BotCommand> {
    let bot = handle(&comment.login);
    let mention = format!("@{bot}");
    let mut found = Vec::new();
    for line in comment.body.lines() {
        for (code, after) in code_spans(line) {
            let code = code.trim();
            let slash = code.starts_with('/')
                && code[1..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic());
            let mentions = code == mention || code.starts_with(&format!("{mention} "));
            if slash || mentions {
                found.push(BotCommand {
                    bot: bot.to_owned(),
                    command: clip(code),
                    description: description(after),
                });
            }
        }
    }
    found
}

/// True when `body` mentions `@bot` as a whole word, or starts a line with one
/// of the bot's advertised slash commands.
fn addresses(body: &str, bot: &str, slash: &[&str]) -> bool {
    let mention = format!("@{bot}");
    let mentioned = body.match_indices(&mention).any(|(at, _)| {
        let next = body[at + mention.len()..].chars().next();
        let prev = body[..at].chars().next_back();
        !next.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_')
            && !prev.is_some_and(|c| c.is_alphanumeric())
    });
    mentioned
        || body.lines().any(|line| {
            let first = line.split_whitespace().next().unwrap_or_default();
            slash.contains(&first)
        })
}

fn asks(reply: &str, commander: &str) -> bool {
    let text = reply.trim_end();
    text.ends_with('?') || addresses(text, commander, &[])
}

/// Analyse a conversation, oldest first. Bots are whoever posted with a bot
/// account; there is no built-in list of bots or commands.
pub(crate) fn analyze(mut comments: Vec<ConversationComment>) -> ConversationView {
    comments.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    let mut bots: Vec<String> = Vec::new();
    let mut commands: Vec<BotCommand> = Vec::new();
    for comment in comments.iter().filter(|c| c.bot) {
        let bot = handle(&comment.login).to_owned();
        if !bots.contains(&bot) {
            bots.push(bot.clone());
        }
        for command in commands_in(comment) {
            let per_bot = commands.iter().filter(|c| c.bot == command.bot).count();
            if per_bot < MAX_COMMANDS_PER_BOT
                && !commands
                    .iter()
                    .any(|c| c.bot == command.bot && c.command == command.command)
            {
                commands.push(command);
            }
        }
    }
    let mut addressed = Vec::new();
    let mut replies = Vec::new();
    // The open command per bot: the last comment that addressed it.
    let mut open: Vec<(String, &ConversationComment)> = Vec::new();
    for comment in &comments {
        if comment.bot {
            let bot = handle(&comment.login);
            if let Some((_, command)) = open.iter().find(|(b, _)| b == bot) {
                let first_line = command.body.lines().next().unwrap_or_default().trim();
                let quotes = comment.body.lines().any(|l| {
                    l.trim_start().starts_with('>')
                        && !first_line.is_empty()
                        && l.contains(first_line)
                }) || command
                    .url
                    .as_deref()
                    .is_some_and(|url| !url.is_empty() && comment.body.contains(url));
                replies.push(ReplyLink {
                    reply_id: comment.id.clone(),
                    command_id: command.id.clone(),
                    matched: if quotes { "quote" } else { "order" },
                    asks: asks(&comment.body, &command.login),
                });
            }
        }
        for bot in &bots {
            if comment.bot && handle(&comment.login) == bot {
                continue;
            }
            let slash: Vec<&str> = commands
                .iter()
                .filter(|c| &c.bot == bot && c.command.starts_with('/'))
                .filter_map(|c| c.command.split_whitespace().next())
                .collect();
            if addresses(&comment.body, bot, &slash) {
                open.retain(|(b, _)| b != bot);
                open.push((bot.clone(), comment));
                addressed.push(CommandEntry {
                    comment_id: comment.id.clone(),
                    bot: bot.clone(),
                    author: comment.login.clone(),
                    created_at: comment.created_at.clone(),
                });
            }
        }
    }
    ConversationView {
        bots,
        commands,
        addressed,
        replies,
    }
}

#[cfg_attr(feature = "desktop", tauri::command)]
pub(crate) async fn pr_conversation_view(comments: Vec<ConversationComment>) -> ConversationView {
    analyze(comments)
}

#[derive(Deserialize)]
pub(crate) struct ViewBody {
    comments: Vec<ConversationComment>,
}

/// HTTP twin of [`pr_conversation_view`].
pub(crate) async fn view_endpoint(
    axum::Json(body): axum::Json<ViewBody>,
) -> axum::response::Response {
    crate::mcp_http::json_result::<ConversationView>(Ok(analyze(body.comments)))
}

/// Flip the task checkbox on line `line` (0-based) between `[ ]` and `[x]`.
/// Only that line changes; any other line or mark is refused.
pub(crate) fn toggle_task_line(body: &str, line: usize) -> Result<String, String> {
    let mut lines: Vec<&str> = body.split('\n').collect();
    let target = lines
        .get(line)
        .ok_or_else(|| format!("Line {line} is not in the comment"))?;
    let trimmed = target.trim_start();
    let indent = target.len() - trimmed.len();
    let bullet = trimmed
        .chars()
        .next()
        .filter(|c| matches!(c, '-' | '*' | '+'))
        .ok_or("That line is not a task checkbox")?;
    let rest = trimmed[1..].trim_start();
    let gap = trimmed.len() - 1 - rest.len();
    let flipped = if let Some(tail) = rest.strip_prefix("[ ]") {
        format!("[x]{tail}")
    } else if let Some(tail) = rest
        .strip_prefix("[x]")
        .or_else(|| rest.strip_prefix("[X]"))
    {
        format!("[ ]{tail}")
    } else {
        return Err("That line is not a two-state task checkbox".into());
    };
    let updated = format!(
        "{}{bullet}{}{flipped}",
        &target[..indent],
        &trimmed[1..=gap]
    );
    lines[line] = &updated;
    Ok(lines.join("\n"))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CheckboxToggle {
    pub repo_path: String,
    /// REST id of a top-level PR (issue) comment.
    pub comment_id: String,
    /// The body the user saw; the write is refused when the comment changed since.
    pub expected_body: String,
    pub line: usize,
}

/// Re-read the comment, refuse when it changed or the viewer may not edit it,
/// then write the body with one checkbox flipped. Returns the written body.
pub(crate) async fn toggle_checkbox(
    api: &impl PrApi,
    toggle: &CheckboxToggle,
) -> Result<String, String> {
    if toggle.comment_id.is_empty() || !toggle.comment_id.chars().all(|c| c.is_ascii_digit()) {
        return Err("Only a top-level PR comment can be edited here".into());
    }
    let endpoint = format!("issues/comments/{}", toggle.comment_id);
    let current = api.read_current(&endpoint).await?;
    let body = current["body"].as_str().unwrap_or_default();
    if body.replace("\r\n", "\n") != toggle.expected_body.replace("\r\n", "\n") {
        return Err(
            "The comment changed since it was shown; it was not edited. Refresh and try again"
                .into(),
        );
    }
    let node = current["node_id"]
        .as_str()
        .ok_or("GitHub response missing comment node id")?;
    let rights = api
        .graphql(
            "query CommentRights($id:ID!) { node(id:$id) { ... on IssueComment { viewerCanUpdate } } }",
            json!({ "id": node }),
        )
        .await?;
    if rights["data"]["node"]["viewerCanUpdate"].as_bool() != Some(true) {
        return Err("You cannot edit this comment on GitHub".into());
    }
    let updated = toggle_task_line(&body.replace("\r\n", "\n"), toggle.line)?;
    let written = api
        .rest("PATCH", &endpoint, json!({ "body": updated }))
        .await?;
    written["body"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "GitHub did not confirm the edit".into())
}

pub(crate) async fn toggle_impl(
    toggle: CheckboxToggle,
    state: &AppState,
) -> Result<String, String> {
    let api = RepoApi::resolve(
        state,
        &toggle.repo_path,
        Origin::interactive("pr_conversation.toggle_impl"),
    )
    .await?;
    toggle_checkbox(&api, &toggle).await
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn toggle_pr_comment_checkbox(
    toggle: CheckboxToggle,
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<String, String> {
    toggle_impl(toggle, &state).await
}

#[cfg(test)]
#[path = "pr_conversation_tests.rs"]
mod tests;
