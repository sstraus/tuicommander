//! BM25-powered search index for MCP tool definitions.
//!
//! Shared infrastructure used by:
//! - MCP tool collapsing (Speakeasy pattern: search_tools / get_tool_schema / call_tool)
//! - Command palette relevance ranking
//! - File search (future)

use bm25::{Language, SearchEngineBuilder, SearchResult};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// A single indexed tool entry.
#[derive(Debug, Clone)]
pub struct ToolEntry {
    /// Tool name (e.g., "session", "okm__get_claudecode_overview")
    pub name: String,
    /// The one action this entry covers, for a tool discovered per action.
    pub action: Option<String>,
    /// One-line description (first sentence)
    pub summary: String,
    /// Full tool definition (name + description + inputSchema), or one action's slice
    pub definition: Value,
    /// Whether ranking and name terms can reach the entry. A tool discovered per
    /// action keeps an unranked whole entry for exact `select:` and schema lookup.
    pub ranked: bool,
}

/// One document to index.
#[derive(Debug, Clone)]
pub struct IndexDoc {
    definition: Value,
    action: Option<String>,
    ranked: bool,
    /// Ranking text, when it differs from the definition's description.
    text: Option<String>,
    /// Result summary, when the description's first sentence does not tell entries apart.
    summary: Option<String>,
}

impl IndexDoc {
    /// A whole tool that ranking can reach.
    pub fn whole(definition: Value) -> Self {
        Self {
            definition,
            action: None,
            ranked: true,
            text: None,
            summary: None,
        }
    }

    /// A whole tool that only exact selection and schema lookup can reach.
    pub fn unranked(definition: Value) -> Self {
        Self {
            definition,
            action: None,
            ranked: false,
            text: None,
            summary: None,
        }
    }

    /// One action of a tool, ranked on that action's own text: directives every
    /// action shares do not tell actions apart, so they stay out of the ranking.
    pub fn action(definition: Value, action: &str, text: String, summary: String) -> Self {
        Self {
            definition,
            action: Some(action.to_owned()),
            ranked: true,
            text: Some(text),
            summary: Some(summary),
        }
    }
}

/// BM25 search index over MCP tool definitions.
pub struct ToolSearchIndex {
    engine: bm25::SearchEngine<u32>,
    entries: Vec<ToolEntry>,
    generation: String,
}

/// Extract the first sentence from a description string.
fn first_sentence(desc: &str) -> String {
    // Split on ". " or "\n" to get the first sentence
    let end = desc
        .find(". ")
        .map(|i| i + 1)
        .or_else(|| desc.find('\n'))
        .unwrap_or(desc.len());
    desc[..end].trim().to_string()
}

impl ToolSearchIndex {
    /// Build a new index from an array of MCP tool definition objects.
    ///
    /// Each object is expected to have `name` (string) and `description` (string) fields.
    pub fn build(tools: &[Value]) -> Self {
        Self::build_docs(tools.iter().cloned().map(IndexDoc::whole).collect())
    }

    /// Build from explicit documents, some of them per action.
    pub fn build_docs(docs: Vec<IndexDoc>) -> Self {
        let generation = Self::docs_generation(&docs);
        let mut entries = Vec::with_capacity(docs.len());
        let mut corpus = Vec::with_capacity(docs.len());

        for doc in docs {
            let name = doc.definition["name"].as_str().unwrap_or("").to_string();
            let desc = doc.definition["description"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let summary = doc.summary.clone().unwrap_or_else(|| first_sentence(&desc));

            // BM25 corpus entry: combine name and description for searchability.
            // An action document adds its action words; an unranked one is empty.
            corpus.push(match (&doc.action, doc.ranked) {
                (_, false) => String::new(),
                (Some(action), true) => format!(
                    "{} {} {}",
                    name,
                    action.replace('_', " "),
                    doc.text.as_deref().unwrap_or(&desc)
                ),
                // An upstream tool `<server>__<tool_name>` is one word to the
                // tokenizer (`_` joins words), so its server and tool words are
                // added separately: otherwise `maccontrol` or `list windows`
                // never reach `maccontrol__list_windows`.
                (None, true) if name.contains("__") => {
                    format!("{} {} {}", name, name.replace('_', " "), desc)
                }
                (None, true) => format!("{} {}", name, desc),
            });

            entries.push(ToolEntry {
                name,
                action: doc.action,
                summary,
                definition: doc.definition,
                ranked: doc.ranked,
            });
        }

        let engine = SearchEngineBuilder::<u32>::with_corpus(Language::English, corpus).build();

        Self {
            engine,
            entries,
            generation,
        }
    }

    /// Content identity of a document set; equal to [`Self::catalogue_generation`]
    /// for whole tools only.
    pub fn docs_generation(docs: &[IndexDoc]) -> String {
        if docs.iter().all(|doc| doc.action.is_none() && doc.ranked) {
            let tools: Vec<Value> = docs.iter().map(|doc| doc.definition.clone()).collect();
            return Self::catalogue_generation(&tools);
        }
        let identity: Vec<Value> = docs
            .iter()
            .map(|doc| serde_json::json!([doc.definition, doc.action, doc.ranked]))
            .collect();
        Self::catalogue_generation(&identity)
    }

    /// Opaque content identity. Rebuilding an unchanged catalogue preserves admissions.
    pub fn catalogue_generation(tools: &[Value]) -> String {
        hex::encode(Sha256::digest(
            serde_json::to_vec(tools).expect("JSON tool definitions serialize"),
        ))
    }

    pub fn generation(&self) -> &str {
        &self.generation
    }

    /// Rank plain words with BM25; require every `+term` in the tool name.
    /// `select:<name>` performs exact selection without ranked fallback.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&ToolEntry> {
        if limit == 0 {
            return Vec::new();
        }
        let query = query.trim();
        if let Some(name) = query.strip_prefix("select:") {
            let name = name.trim();
            let exact = self.entries.iter().find(|e| e.name == name);
            // An action entry is named `<tool>_<action>`; `select:<tool>.<action>`,
            // `<tool>/<action>` and `<tool> <action>` name the same entry.
            let action = || {
                let (tool, action) = name.rsplit_once(['.', '/', ' '])?;
                let (tool, action) = (tool.trim(), action.trim());
                self.entries.iter().find(|e| {
                    e.action.as_deref() == Some(action) && e.name == format!("{tool}_{action}")
                })
            };
            return exact.or_else(action).into_iter().collect();
        }

        let mut required = Vec::new();
        let mut optional = Vec::new();
        for word in query.split_whitespace() {
            match word.strip_prefix('+').filter(|term| !term.is_empty()) {
                Some(term) => required.push(term.to_lowercase()),
                None => optional.push(word),
            }
        }
        if required.is_empty() {
            // A word that is a tool's exact name selects that tool first: BM25 alone
            // ranks short descriptions that mention the word ("agent") above the
            // tool's own longer description.
            // A query word naming the tool, or all words of an action's name,
            // outranks description matches: BM25 alone ranks short descriptions that
            // mention the word above the entry it names. Equal keys keep BM25 order;
            // unscored named entries follow in catalogue order.
            let words: Vec<String> = optional.iter().map(|w| w.to_lowercase()).collect();
            let key = |e: &ToolEntry| -> usize {
                // An action entry `<tool>_<action>` answers to its tool's name.
                let tool_name = e
                    .action
                    .as_deref()
                    .and_then(|action| e.name.strip_suffix(&format!("_{action}")))
                    .unwrap_or(&e.name)
                    .to_lowercase();
                // An upstream tool `<server>__<tool>` answers to its server's name.
                let server = tool_name.split_once("__").map(|(server, _)| server);
                // A whole multi-action tool (`story`) answers to its actions as a
                // per-action entry does: `story_list_stories` or `list stories`.
                let actions: Vec<&str> = match e.action.as_deref() {
                    Some(action) => vec![action],
                    None => e.definition["inputSchema"]["properties"]["action"]["enum"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect(),
                };
                let tool = usize::from(
                    words.contains(&tool_name)
                        || server.is_some_and(|server| words.iter().any(|w| w == server))
                        || actions.iter().any(|action| {
                            words.contains(&format!("{tool_name}_{}", action.to_lowercase()))
                        }),
                );
                let action = actions
                    .iter()
                    .map(|action| {
                        let parts: Vec<String> = action.split('_').map(str::to_lowercase).collect();
                        if parts.iter().all(|part| words.contains(part)) {
                            parts.len()
                        } else {
                            0
                        }
                    })
                    .max()
                    .unwrap_or(0);
                tool + action
            };
            let ranked: Vec<&ToolEntry> = self
                .engine
                .search(query, self.entries.len())
                .into_iter()
                .filter_map(|r: SearchResult<u32>| self.entries.get(r.document.id as usize))
                .filter(|e| e.ranked)
                .collect();
            let mut results: Vec<&ToolEntry> = ranked.clone();
            for entry in self.entries.iter().filter(|e| e.ranked && key(e) > 0) {
                if !results.iter().any(|e| std::ptr::eq(*e, entry)) {
                    results.push(entry);
                }
            }
            // Stable: BM25 order, then catalogue order, within one key.
            results.sort_by_key(|e| std::cmp::Reverse(key(e)));
            results.truncate(limit);
            return results;
        }

        let matches: Vec<bool> = self
            .entries
            .iter()
            .map(|entry| {
                let name = entry.name.to_lowercase();
                entry.ranked && required.iter().all(|term| name.contains(term))
            })
            .collect();
        let rank_query = if optional.is_empty() {
            required.join(" ")
        } else {
            optional.join(" ")
        };
        // Search the whole corpus before filtering: a description-only hit
        // must not consume the requested limit and hide a valid name match.
        let ranked = self.engine.search(&rank_query, self.entries.len());
        let mut seen = vec![false; self.entries.len()];
        let mut results = Vec::new();
        for hit in ranked {
            let id = hit.document.id as usize;
            if matches[id] {
                seen[id] = true;
                results.push(&self.entries[id]);
                if results.len() == limit {
                    return results;
                }
            }
        }
        // Plain words are optional. Name matches without a BM25 token hit
        // (including alias substrings) remain eligible in catalogue order.
        results.extend(
            self.entries
                .iter()
                .enumerate()
                .filter(|(id, _)| matches[*id] && !seen[*id])
                .map(|(_, entry)| entry)
                .take(limit - results.len()),
        );
        results
    }

    /// Get the full tool definition by exact name match.
    pub fn get_schema(&self, name: &str) -> Option<&Value> {
        self.entries
            .iter()
            .find(|e| e.name == name && e.action.is_none())
            .map(|e| &e.definition)
    }

    /// Get all indexed tool entries (for help/listing).
    #[cfg(test)]
    pub fn entries(&self) -> &[ToolEntry] {
        &self.entries
    }

    /// Number of indexed tools.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index is empty.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_tools() -> Vec<Value> {
        vec![
            json!({
                "name": "session",
                "description": "Manage PTY terminal sessions.\n\nActions: list, create, input, output, resize, close, kill, pause, resume.",
                "inputSchema": { "type": "object", "properties": { "action": { "type": "string" } }, "required": ["action"] }
            }),
            json!({
                "name": "repo",
                "description": "Repository and version control operations. Query workspace repos, GitHub PR/CI status, and manage git worktrees for parallel work.\n\nActions: list, active, prs, status, worktree_list, worktree_create, worktree_remove.",
                "inputSchema": { "type": "object", "properties": { "action": { "type": "string" } }, "required": ["action"] }
            }),
            json!({
                "name": "agent",
                "description": "AI agent orchestration and inter-agent messaging. Spawn agents, detect running agents, and coordinate via message passing.\n\nActions: spawn, detect, stats, metrics, register, list_peers, send, inbox.",
                "inputSchema": { "type": "object", "properties": { "action": { "type": "string" } }, "required": ["action"] }
            }),
            json!({
                "name": "ui",
                "description": "Control the TUICommander UI: open panel tabs, show toast notifications, or prompt for user confirmation.\n\nActions: tab, toast, confirm.",
                "inputSchema": { "type": "object", "properties": { "action": { "type": "string" } }, "required": ["action"] }
            }),
            json!({
                "name": "config",
                "description": "Read or write app configuration. Actions: get, save.",
                "inputSchema": { "type": "object", "properties": { "action": { "type": "string" } }, "required": ["action"] }
            }),
            json!({
                "name": "plugin_dev_guide",
                "description": "Returns comprehensive plugin authoring reference: manifest format, PluginHost API, structured event types, and working examples.",
                "inputSchema": { "type": "object", "properties": {}, "required": [] }
            }),
            json!({
                "name": "debug",
                "description": "Dev-only diagnostics for debugging TUICommander internals.",
                "inputSchema": { "type": "object", "properties": { "action": { "type": "string" } }, "required": ["action"] }
            }),
            json!({
                "name": "okm__get_claudecode_overview",
                "description": "[via okm] Analytics dashboard for ClaudeCode usage, costs, and trends.",
                "inputSchema": { "type": "object", "properties": { "start_date": { "type": "string" }, "end_date": { "type": "string" } }, "required": ["start_date", "end_date"] }
            }),
        ]
    }

    #[test]
    fn search_terminal_session_returns_session_first() {
        let index = ToolSearchIndex::build(&sample_tools());
        let results = index.search("terminal session", 3);
        assert!(!results.is_empty(), "Expected at least one result");
        assert_eq!(results[0].name, "session");
    }

    #[test]
    fn search_github_pr_returns_repo_first() {
        let index = ToolSearchIndex::build(&sample_tools());
        let results = index.search("github PR status", 3);
        assert!(!results.is_empty());
        assert_eq!(results[0].name, "repo");
    }

    #[test]
    fn search_analytics_returns_okm() {
        let index = ToolSearchIndex::build(&sample_tools());
        let results = index.search("analytics costs", 3);
        assert!(!results.is_empty());
        assert_eq!(results[0].name, "okm__get_claudecode_overview");
    }

    #[test]
    fn search_plugin_authoring_returns_plugin_dev_guide() {
        let index = ToolSearchIndex::build(&sample_tools());
        let results = index.search("plugin authoring", 3);
        assert!(!results.is_empty());
        assert_eq!(results[0].name, "plugin_dev_guide");
    }

    // Catches `search_tools query=<upstream server>` returning nothing: the
    // tokenizer kept `maccontrol__list_windows` as one word, so neither the
    // server name nor the tool's own words reached the upstream tools.
    #[test]
    fn upstream_server_name_and_tool_words_find_its_tools() {
        let mut tools = sample_tools();
        for name in [
            "maccontrol__do",
            "maccontrol__help",
            "maccontrol__list_windows",
        ] {
            tools.push(json!({
                "name": name,
                "description": "Test tool.",
                "inputSchema": { "type": "object", "properties": {} }
            }));
        }
        let index = ToolSearchIndex::build(&tools);
        for query in ["maccontrol", "MacControl"] {
            let mut names: Vec<_> = index
                .search(query, 3)
                .iter()
                .map(|e| e.name.as_str())
                .collect();
            names.sort_unstable();
            assert_eq!(
                names,
                [
                    "maccontrol__do",
                    "maccontrol__help",
                    "maccontrol__list_windows"
                ],
                "query: {query}"
            );
        }
        let results = index.search("list windows", 3);
        assert_eq!(results[0].name, "maccontrol__list_windows");
        let results = index.search("maccontrol__list_windows", 3);
        assert_eq!(results[0].name, "maccontrol__list_windows");
    }

    #[test]
    fn search_unknown_returns_empty() {
        let index = ToolSearchIndex::build(&sample_tools());
        let results = index.search("unknown xyz123 zzzzz", 3);
        assert!(results.is_empty(), "Expected no results for nonsense query");
    }

    // Catches OR-ing required terms, ignoring alias prefixes, or treating optional words as required.
    #[test]
    fn required_name_terms_all_match_including_alias_prefixes() {
        let mut tools = sample_tools();
        tools[1]["name"] = json!("tuicommander__repo");
        let index = ToolSearchIndex::build(&tools);
        for query in [
            "+tuicommander +repo",
            "+repo +tuicommander status",
            "+TUICOMMANDER +REPO zzzunknown",
        ] {
            let names: Vec<_> = index
                .search(query, 1)
                .iter()
                .map(|e| e.name.as_str())
                .collect();
            assert_eq!(names, ["tuicommander__repo"], "query: {query}");
        }
        assert!(index.search("+tuicommander +session", 10).is_empty());
    }

    // Catches dropping optional-word ranking after required names have been filtered.
    #[test]
    fn optional_words_rank_required_name_matches_before_limit() {
        let index = ToolSearchIndex::build(&sample_tools());
        let results = index.search("+o analytics costs", 1);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "okm__get_claudecode_overview");
    }

    // Catches description-only fallback when a required name has no match.
    #[test]
    fn missing_required_name_never_returns_ranked_fallback() {
        let index = ToolSearchIndex::build(&sample_tools());
        assert!(index.search("+nonexistent terminal session", 10).is_empty());
        assert!(index.search("+terminal", 10).is_empty());
        assert!(index.search("+repo", 0).is_empty());
    }

    // Catches interpreting select as BM25 text, including fallback for absent exact names.
    #[test]
    fn select_name_is_exact_not_a_ranked_query() {
        let index = ToolSearchIndex::build(&sample_tools());
        let names: Vec<_> = index
            .search("select:repo", 10)
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names, ["repo"]);
        assert!(index.search("select:repos", 10).is_empty());
        assert!(index.search("select:repo", 0).is_empty());
    }

    #[test]
    fn get_schema_existing_returns_definition() {
        let index = ToolSearchIndex::build(&sample_tools());
        let schema = index.get_schema("session");
        assert!(schema.is_some());
        let def = schema.unwrap();
        assert_eq!(def["name"], "session");
        assert!(def["inputSchema"].is_object());
    }

    #[test]
    fn get_schema_nonexistent_returns_none() {
        let index = ToolSearchIndex::build(&sample_tools());
        assert!(index.get_schema("nonexistent").is_none());
    }

    #[test]
    fn build_empty_corpus() {
        let index = ToolSearchIndex::build(&[]);
        assert!(index.is_empty());
        assert_eq!(index.len(), 0);
        assert!(index.search("anything", 5).is_empty());
    }

    #[test]
    fn entries_returns_all() {
        let tools = sample_tools();
        let index = ToolSearchIndex::build(&tools);
        assert_eq!(index.len(), tools.len());
        assert_eq!(index.entries().len(), tools.len());
    }

    #[test]
    fn first_sentence_extracts_correctly() {
        assert_eq!(
            first_sentence("Manage PTY terminal sessions.\n\nActions: list, create."),
            "Manage PTY terminal sessions."
        );
        assert_eq!(
            first_sentence("Query GitHub integration: PR statuses, CI rollup, merge readiness."),
            "Query GitHub integration: PR statuses, CI rollup, merge readiness."
        );
        assert_eq!(
            first_sentence("Short desc. More details here."),
            "Short desc."
        );
    }
}
