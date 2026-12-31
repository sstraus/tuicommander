//! Admit lifecycle receipts from the OS-bound outer terminal agent.
//! Native session/turn correlation runs after this boundary, not instead of it.

use super::screen;
use crate::terminal_grid::TermEvent;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Instance {
    pub pid: u32,
    pub started: u64,
}

/// Inputs are OS process facts, independent of receipt contents.
pub(super) trait Processes {
    fn instance(&mut self, pid: u32) -> Option<Instance>;
    fn agent(&mut self, pid: u32) -> Option<bool>;
    fn tree(&mut self) -> Option<&HashMap<u32, Vec<u32>>>;
    fn prompt_shell(&mut self, pid: u32) -> Option<bool>;
}

#[derive(Default)]
pub(super) struct NativeProcesses {
    tree: std::sync::OnceLock<Option<HashMap<u32, Vec<u32>>>>,
}

impl Processes for NativeProcesses {
    fn instance(&mut self, pid: u32) -> Option<Instance> {
        let started = tuic_ipc::writer::started(pid).filter(|started| *started > 0)?;
        Some(Instance { pid, started })
    }

    fn agent(&mut self, pid: u32) -> Option<bool> {
        screen::process_name_from_pid(pid)
            .map(|name| screen::classify_agent_name_or_path(&name).is_some())
    }

    fn prompt_shell(&mut self, pid: u32) -> Option<bool> {
        #[cfg(not(windows))]
        {
            use tuic_core::process_info::{NativeProcessSource, ProcessSource};
            let process = NativeProcessSource.info(pid)?;
            Some(screen::is_prompt_shell_process(
                &screen::native_process_tree_entry(&process, std::time::SystemTime::now()),
            ))
        }
        #[cfg(windows)]
        {
            screen::process_name_from_pid(pid)
                .map(|name| matches!(name.trim_end_matches(".exe"), "cmd" | "powershell" | "pwsh"))
        }
    }

    fn tree(&mut self) -> Option<&HashMap<u32, Vec<u32>>> {
        self.tree.get_or_init(screen::process_parent_map).as_ref()
    }
}

#[derive(Default)]
pub(super) struct Admission {
    owner: Option<Instance>,
    identified: bool,
    live: bool,
}

impl Admission {
    pub fn owner_pid(&self) -> Option<u32> {
        self.owner.map(|owner| owner.pid)
    }

    pub fn anonymous(&self) -> bool {
        !self.identified
    }

    /// Keep a living outer agent even when a nested agent takes the foreground.
    /// A failed inspection is not proof of exit and cannot reopen legacy input.
    pub fn refresh(
        &mut self,
        root: u32,
        foreground: Option<u32>,
        shell_root: bool,
        processes: &mut dyn Processes,
    ) {
        if shell_root && foreground == Some(root) && processes.prompt_shell(root) == Some(true) {
            *self = Self::default();
            return;
        }
        if let Some(owner) = self.owner {
            match (processes.instance(owner.pid), processes.agent(owner.pid)) {
                (Some(current), Some(true)) if current == owner => {
                    self.live = true;
                    return;
                }
                (Some(current), _) if current != owner => {}
                (Some(_), Some(false)) => {}
                _ => {
                    let gone = processes.tree().is_some_and(|tree| {
                        !tree.contains_key(&owner.pid)
                            && !tree.values().any(|children| children.contains(&owner.pid))
                    });
                    if !gone {
                        self.live = false;
                        return;
                    }
                }
            }
            *self = Self::default();
        }
        // Root first: direct launch and shell exec retain their launch identity.
        if processes.agent(root) == Some(true) {
            self.owner = processes.instance(root);
            self.live = self.owner.is_some();
            return;
        }
        let Some(foreground) = foreground else { return };
        let Some(tree) = processes.tree().cloned() else {
            return;
        };
        // Prove the foreground belongs to this PTY's launch tree, then inspect
        // that ancestry root-first. A nested foreground never becomes the owner.
        let mut path = vec![foreground];
        while path.last() != Some(&root) {
            let pid = *path.last().unwrap();
            let Some(parent) = tree
                .iter()
                .find_map(|(parent, children)| children.contains(&pid).then_some(*parent))
            else {
                return;
            };
            if path.contains(&parent) || path.len() >= 64 {
                return;
            }
            path.push(parent);
        }
        for pid in path.into_iter().rev() {
            if processes.agent(pid) == Some(true) {
                self.owner = processes.instance(pid);
                self.live = self.owner.is_some();
                return;
            }
        }
        // A foreground wrapper can remain the process-group leader. Find its
        // rootmost agent, refusing ambiguous sibling agents rather than guessing.
        let mut level = vec![foreground];
        let mut seen = HashSet::new();
        for _ in 0..16 {
            let mut candidates = Vec::new();
            let mut next = Vec::new();
            for pid in level {
                if !seen.insert(pid) {
                    continue;
                }
                if seen.len() > 256 {
                    return;
                }
                if processes.agent(pid) == Some(true) {
                    if let Some(instance) = processes.instance(pid) {
                        candidates.push(instance);
                    }
                } else if let Some(children) = tree.get(&pid) {
                    next.extend(children);
                }
            }
            match candidates.as_slice() {
                [owner] => {
                    self.owner = Some(*owner);
                    self.live = true;
                    return;
                }
                [] => {}
                _ => return,
            }
            if next.is_empty() {
                return;
            }
            level = next;
        }
    }

    /// One entrance for tty and HTTP receipts. The boolean accompanies display
    /// events whose lifecycle side effects must be suppressed in identified mode.
    pub fn receive(&mut self, event: TermEvent) -> Option<(TermEvent, bool)> {
        match event {
            TermEvent::Tuic {
                verb,
                payload,
                line,
            } if verb == "writer" => {
                if payload.len() > 24 * 1024 {
                    return None;
                }
                let mut fields = payload.splitn(4, ':');
                if fields.next()? != "1" {
                    return None;
                }
                let pid = fields.next()?;
                if !pid.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                let pid: u32 = pid.parse().ok()?;
                let verb = fields.next()?;
                let payload = fields.next()?;
                if pid == 0
                    || !matches!(verb, "state" | "agent-event" | "error" | "ego-recovery")
                    || !self.live
                    || self.owner_pid() != Some(pid)
                {
                    return None;
                }
                self.identified = true;
                Some((
                    TermEvent::Tuic {
                        verb: verb.into(),
                        payload: payload.into(),
                        line,
                    },
                    true,
                ))
            }
            TermEvent::Tuic { .. } if !self.anonymous() => None,
            event => Some((event, self.anonymous())),
        }
    }
}

#[cfg(test)]
#[derive(Clone)]
pub(super) struct RecordedProcesses {
    pub root: u32,
    pub foreground: Option<u32>,
    pub shell_root: bool,
    pub entries: Vec<(u32, u32, u64, bool)>,
    tree: HashMap<u32, Vec<u32>>,
}

#[cfg(test)]
impl RecordedProcesses {
    pub fn new(
        root: u32,
        foreground: Option<u32>,
        shell_root: bool,
        entries: Vec<(u32, u32, u64, bool)>,
    ) -> Self {
        let mut tree: HashMap<u32, Vec<u32>> = HashMap::new();
        for (pid, parent, _, _) in &entries {
            tree.entry(*parent).or_default().push(*pid);
        }
        Self {
            root,
            foreground,
            shell_root,
            entries,
            tree,
        }
    }
}

#[cfg(test)]
impl Processes for RecordedProcesses {
    fn prompt_shell(&mut self, pid: u32) -> Option<bool> {
        self.agent(pid)
            .map(|agent| pid == self.root && self.shell_root && !agent)
    }
    fn instance(&mut self, pid: u32) -> Option<Instance> {
        let (_, _, started, _) = self.entries.iter().find(|entry| entry.0 == pid)?;
        Some(Instance {
            pid,
            started: *started,
        })
    }
    fn agent(&mut self, pid: u32) -> Option<bool> {
        self.entries
            .iter()
            .find(|entry| entry.0 == pid)
            .map(|entry| entry.3)
    }
    fn tree(&mut self) -> Option<&HashMap<u32, Vec<u32>>> {
        Some(&self.tree)
    }
}
