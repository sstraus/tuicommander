//! Per-tab state of the agent tool: the refs of the last snapshot (cleared by
//! navigation), the console ring, and when the user last typed.
use super::mcp_guard::McpError;
use super::mcp_snapshot::{Options, Snapshot};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Instant;

const CONSOLE_KEEP: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConsoleEntry {
    pub seq: u64,
    pub level: String,
    pub text: String,
}

#[derive(Default)]
pub(crate) struct AgentState {
    /// The repository the tab belongs to: only agents of that repository may drive it.
    pub repo: Option<String>,
    refs: Mutex<Refs>,
    console: Mutex<(u64, VecDeque<ConsoleEntry>)>,
    pub network: Mutex<super::mcp_network::Ring>,
    pub emulation: std::sync::Arc<super::mcp_viewport::Emulation>,
    last_user_key: Mutex<Option<Instant>>,
}

/// Refs are stable for a page: a node keeps its `eN` across snapshots, so a
/// delta never renumbers what the agent already holds. Navigation resets them.
#[derive(Default)]
struct Refs {
    by_ref: HashMap<String, i64>,
    by_backend: HashMap<i64, String>,
    next: u64,
    last: Option<(Snapshot, Options)>,
}

impl AgentState {
    pub(crate) fn new(repo: Option<String>) -> Self {
        Self {
            repo,
            ..Self::default()
        }
    }

    /// Gives the snapshot's interactive nodes their stable refs and remembers it.
    /// `remember`: this is the agent's own snapshot (the base of its next `delta`);
    /// effect snapshots only keep refs stable.
    pub(crate) fn adopt(
        &self,
        mut snapshot: Snapshot,
        options: Options,
        remember: bool,
    ) -> Snapshot {
        let mut refs = self.refs.lock().unwrap();
        let provisional = std::mem::take(&mut snapshot.refs);
        for line in &mut snapshot.lines {
            let Some(old) = line.reference.take() else {
                continue;
            };
            let backend = provisional[&old];
            let stable = match refs.by_backend.get(&backend) {
                Some(existing) => existing.clone(),
                None => {
                    refs.next += 1;
                    let name = format!("e{}", refs.next);
                    refs.by_backend.insert(backend, name.clone());
                    refs.by_ref.insert(name.clone(), backend);
                    name
                }
            };
            snapshot.refs.insert(stable.clone(), backend);
            line.reference = Some(stable);
        }
        if remember {
            refs.last = Some((snapshot.clone(), options));
        }
        snapshot
    }

    pub(crate) fn previous(&self) -> Option<(Snapshot, Options)> {
        self.refs.lock().unwrap().last.clone()
    }

    /// Navigation: every ref of the old page is gone.
    pub(crate) fn invalidate(&self) {
        *self.refs.lock().unwrap() = Refs::default();
    }

    pub(crate) fn backend_of(&self, reference: &str) -> Result<i64, McpError> {
        self.refs
            .lock()
            .unwrap()
            .by_ref
            .get(reference)
            .copied()
            .ok_or_else(|| {
                McpError::new(
                    "browser_stale_ref",
                    format!("ref {reference} is not on the current page; take a new snapshot"),
                )
            })
    }

    pub(crate) fn push_console(&self, level: &str, text: String) {
        let mut guard = self.console.lock().unwrap();
        guard.0 += 1;
        let seq = guard.0;
        guard.1.push_back(ConsoleEntry {
            seq,
            level: level.to_string(),
            text,
        });
        while guard.1.len() > CONSOLE_KEEP {
            guard.1.pop_front();
        }
    }

    pub(crate) fn console_seq(&self) -> u64 {
        self.console.lock().unwrap().0
    }

    pub(crate) fn console_since(&self, seq: u64) -> Vec<ConsoleEntry> {
        self.console
            .lock()
            .unwrap()
            .1
            .iter()
            .filter(|e| e.seq > seq)
            .cloned()
            .collect()
    }

    pub(crate) fn note_user_key(&self, now: Instant) {
        *self.last_user_key.lock().unwrap() = Some(now);
    }

    pub(crate) fn last_user_key(&self) -> Option<Instant> {
        *self.last_user_key.lock().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(backends: &[i64]) -> Snapshot {
        let mut snapshot = Snapshot::default();
        for (i, b) in backends.iter().enumerate() {
            let name = format!("e{}", i + 1);
            snapshot.refs.insert(name.clone(), *b);
            snapshot.lines.push(super::super::mcp_snapshot::Line {
                key: format!("n{b}"),
                text: "- button".into(),
                reference: Some(name),
            });
        }
        snapshot
    }

    // Catches: a ref from the previous page acting on whatever now has that number.
    #[test]
    fn navigation_invalidates_every_ref() {
        let state = AgentState::default();
        state.adopt(snap(&[11]), Options::default(), true);
        assert_eq!(state.backend_of("e1"), Ok(11));
        state.invalidate();
        assert_eq!(
            state.backend_of("e1").unwrap_err().code,
            "browser_stale_ref"
        );
    }

    // Catches: a later snapshot renumbering nodes, so an old ref clicks a different element.
    #[test]
    fn a_node_keeps_its_ref_across_snapshots() {
        let state = AgentState::default();
        state.adopt(snap(&[11, 12]), Options::default(), true);
        let later = state.adopt(snap(&[12, 13]), Options::default(), true);
        assert_eq!(
            later.lines[0].reference.as_deref(),
            Some("e2"),
            "12 stays e2"
        );
        assert_eq!(later.lines[1].reference.as_deref(), Some("e3"), "13 is new");
        assert_eq!(
            state.backend_of("e1"),
            Ok(11),
            "an unlisted node keeps its ref until it leaves the DOM"
        );
    }

    // Catches: an old console error reported as an effect of the next action.
    #[test]
    fn console_since_returns_only_newer_entries() {
        let state = AgentState::default();
        state.push_console("error", "old".into());
        let mark = state.console_seq();
        state.push_console("error", "new".into());
        let entries = state.console_since(mark);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].text, "new");
    }
}
