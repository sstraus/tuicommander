//! Logical-line reply markers. Physical row reconstruction belongs to the terminal.

use regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Patterns {
    anchor: String,
    title: String,
    answer: String,
    bullets: String,
    answer_prefix: String,
    suggest: String,
}

/// The typed, compiled Rust view of the grammar shared with the frontend.
pub struct ReplyGrammar {
    pub bullets: String,
    pub intent_anchor: Regex,
    pub intent_line: Regex,
    pub intent_title: Regex,
    pub intent_answer: Regex,
    pub answer_prefix: Regex,
    pub suggest_line: Regex,
    pub(crate) terminal_suggest: Regex,
}

impl ReplyGrammar {
    pub fn shared() -> &'static Self {
        static GRAMMAR: LazyLock<ReplyGrammar> = LazyLock::new(|| {
            let patterns: Patterns = serde_json::from_str(include_str!("intent_marker.json"))
                .expect("reply marker grammar");
            let compile = |pattern: &str| Regex::new(pattern).expect("reply marker regex");
            // In the terminal, the closing bracket ends the token even if the row has a tail.
            let terminal_suggest = patterns
                .suggest
                .strip_suffix(r"[\t ]*$")
                .expect("suggest line ending");
            ReplyGrammar {
                bullets: patterns.bullets,
                intent_anchor: compile(&patterns.anchor),
                intent_line: compile(&format!(r"(?m){}[\t ]+(.+)$", patterns.anchor)),
                intent_title: compile(&patterns.title),
                intent_answer: compile(&patterns.answer),
                answer_prefix: compile(&patterns.answer_prefix),
                suggest_line: compile(&patterns.suggest),
                terminal_suggest: compile(&format!("(?m){terminal_suggest}")),
            }
        });
        &GRAMMAR
    }

    /// Parse the bracket contents, without changing row recognition or ownership.
    pub fn suggestion_items(inner: &str) -> Option<Vec<&str>> {
        let items: Vec<_> = inner
            .split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        (2..=4).contains(&items.len()).then_some(items)
    }
}
