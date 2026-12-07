//! The agent's view of a page: the accessibility tree as compact text lines,
//! with refs `e1..eN` for the nodes an agent can act on. Pure: the CDP side
//! (`mcp_cdp.rs`) only converts `Accessibility.getFullAXTree` into `AxNode`s.
use std::collections::{HashMap, HashSet};

/// One page of snapshot or eval text, in bytes.
pub(crate) const PAGE_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Default)]
pub(crate) struct AxNode {
    pub id: String,
    pub parent: Option<String>,
    pub role: String,
    pub name: String,
    pub value: String,
    pub url: Option<String>,
    pub backend_id: Option<i64>,
    pub ignored: bool,
    pub disabled: bool,
    pub checked: Option<String>,
    pub children: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Options {
    /// Only the nodes an agent can act on, flat.
    pub interactive: bool,
    /// Show the page links' targets.
    pub urls: bool,
    /// Tree depth limit (0 = unlimited).
    pub depth: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    /// Identity across snapshots (the DOM node when there is one).
    pub key: String,
    pub text: String,
    pub reference: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Snapshot {
    pub lines: Vec<Line>,
    /// `e1` -> backend DOM node id.
    pub refs: HashMap<String, i64>,
}

const INTERACTIVE: &[&str] = &[
    "button",
    "link",
    "textbox",
    "searchbox",
    "combobox",
    "checkbox",
    "radio",
    "switch",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "tab",
    "option",
    "slider",
    "spinbutton",
    "treeitem",
    "listbox",
];
/// Roles that only wrap content: their children are shown, they are not.
const TRANSPARENT: &[&str] = &[
    "generic",
    "none",
    "presentation",
    "InlineTextBox",
    "LineBreak",
    "ListMarker",
];

pub(crate) fn is_interactive(role: &str) -> bool {
    INTERACTIVE.contains(&role)
}

fn quote(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    format!("\"{}\"", clean.replace('"', "'"))
}

/// Builds the snapshot. `within` limits it to the subtree of a DOM node.
pub(crate) fn build(nodes: &[AxNode], options: Options, within: Option<i64>) -> Snapshot {
    let by_id: HashMap<&str, &AxNode> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let roots: Vec<&AxNode> = nodes
        .iter()
        .filter(|n| n.parent.as_deref().is_none_or(|p| !by_id.contains_key(p)))
        .collect();
    let mut out = Snapshot::default();
    let mut counter = 0;
    let mut stack: Vec<(&AxNode, usize, bool)> = roots
        .iter()
        .rev()
        .map(|n| (*n, 0, within.is_none()))
        .collect();
    let mut seen = HashSet::new();
    while let Some((node, depth, inside)) = stack.pop() {
        if !seen.insert(node.id.as_str()) {
            continue;
        }
        let inside = inside || (within.is_some() && node.backend_id == within);
        let shown = !node.ignored && !TRANSPARENT.contains(&node.role.as_str());
        let next_depth = if shown { depth + 1 } else { depth };
        if shown && inside && (options.depth == 0 || depth < options.depth) {
            let interactive = is_interactive(&node.role);
            if !options.interactive || interactive {
                let indent = if options.interactive { 0 } else { depth };
                let mut text = format!("{}- {}", "  ".repeat(indent), node.role);
                if !node.name.is_empty() {
                    text.push(' ');
                    text.push_str(&quote(&node.name));
                }
                if !node.value.is_empty() {
                    text.push_str(&format!(" value={}", quote(&node.value)));
                }
                if let Some(checked) = &node.checked {
                    text.push_str(&format!(" checked={checked}"));
                }
                if node.disabled {
                    text.push_str(" disabled");
                }
                if options.urls
                    && let Some(url) = &node.url
                {
                    text.push_str(&format!(" url={url}"));
                }
                let mut reference = None;
                if interactive && let Some(backend) = node.backend_id {
                    counter += 1;
                    let name = format!("e{counter}");
                    out.refs.insert(name.clone(), backend);
                    reference = Some(name);
                }
                let key = node
                    .backend_id
                    .map_or_else(|| format!("ax{}", node.id), |b| format!("n{b}"));
                out.lines.push(Line {
                    key,
                    text,
                    reference,
                });
            }
        }
        for child in node.children.iter().rev() {
            if let Some(child) = by_id.get(child.as_str()) {
                stack.push((child, next_depth, inside));
            }
        }
    }
    out
}

pub(crate) fn render(snapshot: &Snapshot) -> String {
    snapshot
        .lines
        .iter()
        .map(|l| match &l.reference {
            Some(r) => format!("{} [ref={r}]", l.text),
            None => l.text.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Lines new or changed since `before`, and how many lines are gone. `None`
/// when nothing changed: the agent rarely needs a second snapshot.
pub(crate) fn delta(before: &Snapshot, after: &Snapshot) -> Option<(String, usize)> {
    let old: HashMap<&str, &str> = before
        .lines
        .iter()
        .map(|l| (l.key.as_str(), l.text.as_str()))
        .collect();
    let now: HashSet<&str> = after.lines.iter().map(|l| l.key.as_str()).collect();
    let changed: Vec<&Line> = after
        .lines
        .iter()
        .filter(|l| old.get(l.key.as_str()) != Some(&l.text.as_str()))
        .collect();
    let removed = before
        .lines
        .iter()
        .filter(|l| !now.contains(l.key.as_str()))
        .count();
    if changed.is_empty() && removed == 0 {
        return None;
    }
    let text = changed
        .iter()
        .map(|l| match &l.reference {
            Some(r) => format!("{} [ref={r}]", l.text),
            None => l.text.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    Some((text, removed))
}

/// The page of `text` starting at `offset`, cut on a UTF-8 boundary, and the next offset.
pub(crate) fn page(text: &str, offset: usize) -> Result<(&str, Option<usize>), String> {
    if offset > text.len() || !text.is_char_boundary(offset) {
        return Err(format!(
            "invalid_offset: use a next_offset value up to {}",
            text.len()
        ));
    }
    let mut end = (offset + PAGE_BYTES).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Ok((&text[offset..end], (end < text.len()).then_some(end)))
}

#[cfg(test)]
#[path = "mcp_snapshot_tests.rs"]
mod tests;
