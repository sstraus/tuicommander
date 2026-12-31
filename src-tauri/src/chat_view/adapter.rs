//! Source-specific parsing; all adapters emit the same ACP updates.

use serde_json::Value;

use super::Agent;
use super::claude::{AdapterStats, ClaudeAdapter};
use super::codex::CodexAdapter;
use super::ego::EgoAdapter;
use super::grok::GrokAdapter;

pub(super) enum TranscriptAdapter {
    Claude(ClaudeAdapter),
    Codex(CodexAdapter),
    Grok(GrokAdapter),
    Ego(EgoAdapter),
}

impl TranscriptAdapter {
    pub(super) fn for_agent(agent: Agent) -> Self {
        match agent {
            Agent::Codex => Self::Codex(CodexAdapter::default()),
            Agent::Claude => Self::Claude(ClaudeAdapter::default()),
            Agent::Grok => Self::Grok(GrokAdapter::default()),
            Agent::Ego => Self::Ego(EgoAdapter::default()),
        }
    }

    pub(super) fn absorb(&mut self, line: &str) -> Vec<Value> {
        let mut updates = match self {
            Self::Claude(adapter) => adapter.absorb(line),
            Self::Codex(adapter) => adapter.absorb(line),
            Self::Grok(adapter) => adapter.absorb(line),
            Self::Ego(adapter) => adapter.absorb(line),
        };
        for update in &mut updates {
            project_text(update);
        }
        updates
    }

    pub(super) fn stats(&self) -> AdapterStats {
        match self {
            Self::Claude(adapter) => adapter.stats,
            Self::Codex(adapter) => adapter.stats,
            Self::Grok(adapter) => adapter.stats,
            Self::Ego(adapter) => adapter.stats,
        }
    }
}

/// A presentation projection, after format decoding. The decoded original remains
/// available for Copy; tool output and literal examples are not rewritten.
fn project_text(update: &mut Value) {
    if !matches!(update["sessionUpdate"].as_str(), Some("user_message_chunk"))
        || update["content"]["type"] != "text"
    {
        return;
    }
    let Some(text) = update["content"]["text"].as_str() else {
        return;
    };
    let Some(inner) = standalone_paste(text) else {
        return;
    };
    let inner = inner.to_owned();
    let original = text.to_owned();
    update["content"]["text"] = Value::String(inner);
    update["_meta"]["it.straus.tuicommander/originalText"] = Value::String(original);
}

fn standalone_paste(text: &str) -> Option<&str> {
    let envelope = text.trim_matches(['\r', '\n']);
    let rest = envelope.strip_prefix("<pasted_content id=\"")?;
    let (id, rest) = rest.split_once("\">")?;
    if id.is_empty()
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    let body = rest.strip_suffix(&format!("</pasted_content id=\"{id}\">"))?;
    // Only the separators belonging to the envelope are removed. Blank lines
    // within the pasted text, including an intentional first/last line, survive.
    let body = body
        .strip_prefix("\r\n")
        .or_else(|| body.strip_prefix('\n'))?;
    body.strip_suffix("\r\n")
        .or_else(|| body.strip_suffix('\n'))
}
