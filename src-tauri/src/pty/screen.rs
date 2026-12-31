use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AgentScreenActivity {
    Working,
    Ready,
    Interrupted,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProcessTreeEntry {
    pub(crate) pid: u32,
    pub(super) parent_pid: u32,
    pub(super) name: String,
    pub(crate) command: String,
    /// Seconds this process has been alive, when the platform snapshot reports
    /// it. `None` on Windows, whose `PROCESSENTRY32` carries no creation time —
    /// see [`started_with_agent`] for what the absence costs.
    pub(super) age_seconds: Option<u64>,
    /// The platform could have reported argv but did not for this process
    /// (native snapshot: another user's process, typically root under `sudo`).
    /// `command` is then empty and must be read as UNKNOWN, not as "no
    /// arguments". Never set by the `ps` parser or on Windows (whose ToolHelp
    /// snapshot never had argv, and keeps its established name-only rules).
    pub(super) argv_unknown: bool,
}

#[derive(Default)]
struct ProcessSnapshotState {
    /// Token of the enumeration that produced `current`.
    generation: u64,
    /// Token of the latest enumeration that started, published or still running.
    begun: u64,
    pub(super) current: Option<Arc<Vec<ProcessTreeEntry>>>,
}

/// The latest process snapshot, numbered by when its enumeration STARTED.
///
/// A probe armed while an enumeration is in flight must not be satisfied by
/// that snapshot: it may predate what the probe waits to observe. The probe
/// boundary is the latest started token, and only a later token passes it.
#[derive(Default)]
pub(crate) struct ProcessSnapshotCache {
    state: parking_lot::RwLock<ProcessSnapshotState>,
}

impl ProcessSnapshotCache {
    /// Number an enumeration that is about to start.
    pub(super) fn begin_enumeration(&self) -> u64 {
        let mut state = self.state.write();
        state.begun = state.begun.wrapping_add(1);
        state.begun
    }

    /// Publish the result of the enumeration numbered `token`; an older result
    /// never replaces a newer one.
    pub(super) fn publish(&self, token: u64, snapshot: Option<Vec<ProcessTreeEntry>>) {
        let mut state = self.state.write();
        if token <= state.generation {
            return;
        }
        state.generation = token;
        state.current = snapshot.map(Arc::new);
    }

    /// Start and publish in one step, for a snapshot that is already in hand.
    #[cfg(test)]
    pub(super) fn store(&self, snapshot: Option<Vec<ProcessTreeEntry>>) {
        let token = self.begin_enumeration();
        self.publish(token, snapshot);
    }

    pub(super) fn load(&self) -> Option<(u64, Arc<Vec<ProcessTreeEntry>>)> {
        let state = self.state.read();
        Some((state.generation, Arc::clone(state.current.as_ref()?)))
    }

    /// Boundary for arming a probe: the latest enumeration that has started.
    fn latest_started_token(&self) -> u64 {
        self.state.read().begun
    }
}

fn normalized_process_name(value: &str) -> &str {
    value
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(value)
        .trim_end_matches(".exe")
}

/// Apply the same basename/path convention used by `process_name_from_pid`.
/// Claude's installer notably uses a version number as the executable basename,
/// so the containing `claude/versions/` path is authoritative.
pub(super) fn classify_agent_name_or_path(value: &str) -> Option<&'static str> {
    let normalized = value.trim_end_matches(" (deleted)").to_ascii_lowercase();
    let basename = normalized_process_name(&normalized);
    classify_agent(basename).or_else(|| {
        // Claude installs version-number executables under this exact layout.
        // Arbitrary agent-named ancestors do not identify the running program.
        let parts: Vec<_> = normalized.split(['/', '\\']).collect();
        let tail = parts.as_slice();
        if tail.len() >= 3
            && tail[tail.len() - 3] == "claude"
            && tail[tail.len() - 2] == "versions"
            && basename.starts_with(|c: char| c.is_ascii_digit())
            && basename.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            Some("claude")
        } else {
            None
        }
    })
}

fn is_persistent_agent_helper(process: &ProcessTreeEntry) -> bool {
    is_persistent_agent_helper_with_command_line(process, cfg!(not(windows)))
}

pub(super) fn is_standalone_timed_caffeinate(command: &str) -> bool {
    let mut argv = command.split_whitespace();
    let executable = argv.next().map(normalized_process_name).unwrap_or("");
    if executable != "caffeinate" {
        return false;
    }
    let first = argv.next();
    let second = argv.next();
    let third = argv.next();
    if argv.next().is_some() {
        return false;
    }
    let positive_timeout = |value: &str| value.parse::<u64>().is_ok_and(|seconds| seconds > 0);
    matches!((first, second, third), (Some("-i"), Some("-t"), Some(value)) if positive_timeout(value))
        || matches!((first, second, third), (Some("-t"), Some(value), Some("-i")) if positive_timeout(value))
}

/// Language servers an agent starts on its first LSP tool call. They arrive long
/// after the startup window and idle until the session ends, so only the name
/// can tell them from work.
fn is_language_server(name: &str) -> bool {
    matches!(
        name,
        "sourcekit-lsp"
            | "rust-analyzer"
            | "gopls"
            | "clangd"
            | "typescript-language-server"
            | "pyright-langserver"
            | "basedpyright-langserver"
            | "jdtls"
            | "lua-language-server"
    )
}

pub(super) fn is_persistent_agent_helper_with_command_line(
    process: &ProcessTreeEntry,
    command_line_authoritative: bool,
) -> bool {
    let name = process.name.to_ascii_lowercase();
    let name = normalized_process_name(&name);
    let command = process.command.to_ascii_lowercase();
    let mut argv = command.split_whitespace();
    let executable = argv.next().map(normalized_process_name).unwrap_or("");
    let script = argv.next().map(normalized_process_name).unwrap_or("");
    matches!(name, "mdkb" | "tuic-bridge" | "node_repl")
        || is_language_server(name)
        || (command_line_authoritative
            && (matches!(executable, "mdkb" | "tuic-bridge" | "node_repl")
                || is_language_server(executable)
                || (matches!(executable, "node" | "nodejs")
                    && script.trim_end_matches(".js") == "node_repl")
                || is_standalone_timed_caffeinate(&command)))
}

/// How long after the agent's own start a descendant may appear and still count
/// as session plumbing rather than work.
///
/// Measured against a live 14-session instance: every integration daemon came up
/// within 18s of its agent (`codex-code-mode-host` 12–18s, MCP servers 0–10s),
/// while work spawned by a turn was hundreds to thousands of seconds younger
/// than its agent. 60s sits in that gap with room for a cold MCP start.
pub(super) const AGENT_STARTUP_WINDOW_SECS: u64 = 60;

/// Whether `descendant` came up alongside the agent instead of being spawned by
/// a turn.
///
/// [`is_persistent_agent_helper`] answers the same question by name, and a name
/// list cannot keep up: `codex-code-mode-host` arrived with Codex 0.149.0, and
/// an MCP server started through `npm exec` reports as `npm` — a name that must
/// stay meaningful because a turn also runs npm. Both pinned every session on
/// this machine to `working` forever, because `background_work` outranks both
/// `completion_declared` and an idle shell in the agent-state ladder.
///
/// Age is the property that actually separates the two, and it needs no
/// per-tool knowledge. When either age is missing this returns false, leaving
/// the name list as the sole rule — which is exactly the Windows behaviour, and
/// errs toward reporting work rather than hiding it.
///
/// A shell handed a command (`zsh -c …`) is never plumbing, whatever its age:
/// agents run every tool command that way (Claude `/bin/zsh -c source …`,
/// Codex `bash -lc …`), while integration daemons are executed directly. Without
/// this, a background command a turn starts in the agent's first minute reads as
/// plumbing for its whole life, and a managed child that ends its turn to wait on
/// it gets a false `ended_without_result` (story 3609: Claude run_in_background
/// 57 s after launch). Per-session pid memory cannot fix that case: the task
/// prompt is in argv, so the first turn runs from launch and no moment exists
/// where the daemons are up and turn work is not.
// DEFERRED (2026-08-23) — a daemon that dies and respawns mid-session escapes
// this window and is then counted as work for the rest of the session. Measured
// once over the live 14-session instance: 1 session, whose
// `codex-code-mode-host` had restarted 2494s after its agent. The remaining 13
// were classified correctly, against 14 wrong before the window existed. Do not
// reach for a wider window, that is the same name-list mistake measured in
// seconds.
//
// DEFERRED (2026-12-20) — what remains of the first-minute blind spot: work a
// turn starts in the first 60s WITHOUT a shell (a direct exec) still reads as
// plumbing, and an MCP server configured as `sh -c …` reads as work. Neither
// was seen live: on 2026-12-20 every shell child of every running agent was a
// tool shell, and no daemon was launched through one.
fn started_with_agent(descendant: &ProcessTreeEntry, agent_age_seconds: Option<u64>) -> bool {
    let (Some(agent_age), Some(descendant_age)) = (agent_age_seconds, descendant.age_seconds)
    else {
        return false;
    };
    agent_age.saturating_sub(descendant_age) <= AGENT_STARTUP_WINDOW_SECS
        && !is_shell_running_command(descendant)
}

pub(super) fn agent_process_root(
    session_root: u32,
    agent_type: &str,
    processes: &[ProcessTreeEntry],
) -> Option<u32> {
    let mut children = std::collections::HashMap::<u32, Vec<&ProcessTreeEntry>>::new();
    let mut by_pid = std::collections::HashMap::<u32, &ProcessTreeEntry>::new();
    for process in processes {
        children
            .entry(process.parent_pid)
            .or_default()
            .push(process);
        by_pid.insert(process.pid, process);
    }
    by_pid.get(&session_root)?;
    let mut queue = std::collections::VecDeque::from([session_root]);
    while let Some(pid) = queue.pop_front() {
        if let Some(process) = by_pid.get(&pid) {
            let executable_arg = process.command.split_whitespace().next().unwrap_or("");
            if classify_agent_name_or_path(&process.name) == Some(agent_type)
                || classify_agent_name_or_path(executable_arg) == Some(agent_type)
            {
                return Some(pid);
            }
        }
        if let Some(descendants) = children.get(&pid) {
            queue.extend(descendants.iter().map(|process| process.pid));
        }
    }
    // A configured custom alias may have no classifiable executable path. The
    // process-group leader is then the established foreground-process fallback;
    // descendants, rather than the alias process itself, represent background work.
    Some(session_root)
}

/// Return whether `root_pid` owns at least one meaningful live descendant.
/// Helper roots and their entire subtrees are ignored: integration daemons are
/// session plumbing, not evidence that the agent still owns autonomous work.
/// A daemon is recognised either by name ([`is_persistent_agent_helper`]) or by
/// having started with the agent ([`started_with_agent`]).
pub(super) fn has_meaningful_descendant(root_pid: u32, processes: &[ProcessTreeEntry]) -> bool {
    let mut children = std::collections::HashMap::<u32, Vec<&ProcessTreeEntry>>::new();
    let mut agent_age = None;
    for process in processes {
        children
            .entry(process.parent_pid)
            .or_default()
            .push(process);
        if process.pid == root_pid {
            agent_age = process.age_seconds;
        }
    }
    let mut stack = vec![root_pid];
    while let Some(parent) = stack.pop() {
        let Some(descendants) = children.get(&parent) else {
            continue;
        };
        for descendant in descendants {
            if is_persistent_agent_helper(descendant) || started_with_agent(descendant, agent_age) {
                continue;
            }
            return true;
        }
    }
    false
}

pub(super) fn background_work_from_snapshot(
    session_root: u32,
    agent_type: &str,
    processes: &[ProcessTreeEntry],
) -> Option<bool> {
    let agent_root = agent_process_root(session_root, agent_type, processes)?;
    Some(has_meaningful_descendant(agent_root, processes))
}

/// A process-list row for tests outside this module, which cannot name its fields.
/// Every caller is a unix-only test; an ungated helper is dead code on Windows.
#[cfg(all(test, unix))]
pub(crate) fn test_process_entry(
    pid: u32,
    parent_pid: u32,
    name: &str,
    command: &str,
    age_seconds: u64,
) -> ProcessTreeEntry {
    ProcessTreeEntry {
        pid,
        parent_pid,
        name: name.into(),
        command: command.into(),
        age_seconds: Some(age_seconds),
        argv_unknown: false,
    }
}

/// Read-only power policy query. Reuse the established helper exclusions without
/// changing terminal working/idle state (idle ego turns keep that distinction).
pub(crate) fn sleep_work_in_snapshot(
    state: &AppState,
    session_id: &str,
    identity: &str,
    agent_type: &str,
    processes: &[ProcessTreeEntry],
) -> bool {
    let detached_runner = processes.iter().any(|process| {
        // Borrow the recorded argv; do not duplicate the machine inventory for
        // every idle agent. The shared predicate owns runner/session matching.
        crate::idle_close::live_bg_runner_for_session(
            std::slice::from_ref(&process.command),
            session_id,
        ) || crate::idle_close::live_bg_runner_for_session(
            std::slice::from_ref(&process.command),
            identity,
        )
    });
    detached_runner
        || session_foreground_pid(state, session_id)
            .and_then(|root| background_work_from_snapshot(root, agent_type, processes))
            .unwrap_or(true)
}

/// Interactive shells, and the privilege wrappers that exist only to start one.
/// `login` and `doas` are here for the same reason as `sudo`/`su`: on their own
/// they are not work, they are the two hops between the outer prompt and the
/// inner one.
const PROMPT_SHELL_NAMES: &[&str] = &[
    "sh", "bash", "zsh", "fish", "dash", "ksh", "mksh", "csh", "tcsh", "ash",
];
const PROMPT_SHELL_WRAPPERS: &[&str] = &["sudo", "su", "doas", "login"];

/// Whether this process is a shell sitting at a prompt rather than running a
/// script. A login shell reports as `-zsh`, so the leading dash is stripped;
/// `-c` means the shell was handed a command and is therefore work.
pub(super) fn is_prompt_shell_process(process: &ProcessTreeEntry) -> bool {
    let name = process.name.to_ascii_lowercase();
    let name = normalized_process_name(&name)
        .trim_start_matches('-')
        .to_string();
    if PROMPT_SHELL_WRAPPERS.contains(&name.as_str()) {
        return true;
    }
    if !PROMPT_SHELL_NAMES.contains(&name.as_str()) {
        return false;
    }
    // A shell whose argv could not be read may be `bash -c 'long job'` under
    // sudo. Calling it a prompt would clear BUSY on running work, so the
    // unknown case does not override (the conservative direction).
    if process.argv_unknown {
        return false;
    }
    !is_shell_running_command(process)
}

/// Whether this is a shell that was handed a command (`-c`, alone or in a
/// clustered option such as `-lc`) rather than one waiting at a prompt.
fn is_shell_running_command(process: &ProcessTreeEntry) -> bool {
    let name = process.name.to_ascii_lowercase();
    let name = normalized_process_name(&name).trim_start_matches('-');
    PROMPT_SHELL_NAMES.contains(&name)
        && process.command.split_whitespace().skip(1).any(|argument| {
            argument
                .strip_prefix('-')
                .is_some_and(|flags| !flags.starts_with('-') && flags.contains('c'))
        })
}

/// Whether the PTY's foreground process group is nothing but shells.
///
/// OSC 133 marks a command busy once and clears it once, so an interactive
/// subshell (`sh`, `sudo su`, `bash -l`) latches the outer shell BUSY for its
/// entire life — the inner shell has no integration of its own and never emits
/// the closing marker. The user is looking at an idle prompt while the tab says
/// working, which is what this repairs.
///
/// The whole subtree must qualify, not just its root: `sudo dd …` is a wrapper
/// with real work underneath it, and `sudo` on macOS allocates its own PTY, so
/// the inner shell is only reachable through the parent chain.
pub(super) fn foreground_group_at_prompt(root_pid: u32, processes: &[ProcessTreeEntry]) -> bool {
    let mut children = std::collections::HashMap::<u32, Vec<&ProcessTreeEntry>>::new();
    let mut root = None;
    for process in processes {
        children
            .entry(process.parent_pid)
            .or_default()
            .push(process);
        if process.pid == root_pid {
            root = Some(process);
        }
    }
    let Some(root) = root else {
        return false;
    };
    let mut stack = vec![root];
    while let Some(process) = stack.pop() {
        if !is_prompt_shell_process(process) {
            return false;
        }
        if let Some(descendants) = children.get(&process.pid) {
            stack.extend(descendants.iter().copied());
        }
    }
    true
}

/// An abandoned terminal must own only an interactive shell, never a script or
/// any descendant (including a quiet background job). Unknown argv fails closed.
pub(crate) fn abandoned_shell_process(root_pid: u32, processes: &[ProcessTreeEntry]) -> bool {
    let Some(root) = processes.iter().find(|p| p.pid == root_pid) else {
        return false;
    };
    is_prompt_shell_process(root)
        && !root.command.is_empty()
        && root.command.split_whitespace().skip(1).all(|arg| {
            matches!(
                arg,
                "-l" | "-i" | "-il" | "-li" | "--login" | "--noprofile" | "--norc"
            )
        })
        && !processes.iter().any(|p| p.parent_pid == root_pid)
}

/// The pid whose process tree represents this session's foreground work.
pub(crate) fn session_foreground_pid(state: &AppState, session_id: &str) -> Option<u32> {
    let entry = state.session_maps.sessions.get(session_id)?;
    let session = entry.value().lock();
    #[cfg(not(windows))]
    {
        session.master.process_group_leader().map(|pid| pid as u32)
    }
    #[cfg(windows)]
    {
        session._child.process_id()
    }
}

/// Cheap precondition for the nested-prompt probe: a plain shell, currently
/// BUSY, silent long enough that no running command would still be quiet.
/// Shared by the probe itself and by the process-snapshot demand check, so the
/// snapshot is only enumerated while a session could actually use it.
pub(super) fn prompt_probe_applies(state: &AppState, session_id: &str) -> bool {
    if state
        .session_maps
        .session_states
        .get(session_id)
        .is_none_or(|session| session.agent_type.is_some())
    {
        return false;
    }
    if state
        .session_maps
        .shell_states
        .get(session_id)
        .is_none_or(|shell| shell.load(std::sync::atomic::Ordering::Acquire) != SHELL_BUSY)
    {
        return false;
    }
    let last_ms = state
        .session_maps
        .last_output_ms
        .get(session_id)
        .map(|ts| ts.load(std::sync::atomic::Ordering::Relaxed))
        .unwrap_or(0);
    last_ms != 0 && now_epoch_ms().saturating_sub(last_ms) >= SHELL_PROMPT_PROBE_SILENCE_MS
}

/// Whether an explicit OSC 133 busy marker should be overruled because the
/// session is parked at a nested shell prompt. Must be evaluated before the
/// SilenceState lock is taken: it locks the PtySession to read the foreground
/// process group.
pub(super) fn explicit_busy_is_a_nested_prompt(state: &AppState, session_id: &str) -> bool {
    if !prompt_probe_applies(state, session_id) {
        return false;
    }
    let Some((_, processes)) = state.process_snapshot_cache.load() else {
        return false;
    };
    let Some(root_pid) = session_foreground_pid(state, session_id) else {
        return false;
    };
    foreground_group_at_prompt(root_pid, &processes)
}

/// The `ps` command line the fallback runs.
#[cfg(not(windows))]
pub(super) fn process_tree_snapshot_command() -> std::process::Command {
    // macOS comm truncates an absolute executable path before its basename.
    // ucomm retains short helper names even when argv starts in Application Support.
    let columns = if cfg!(target_os = "macos") {
        "pid=,ppid=,etime=,ucomm=,args="
    } else {
        "pid=,ppid=,etime=,comm=,args="
    };
    let mut command = tuic_ipc::process::background_command("ps");
    command.args(["-ww", "-axo", columns]);
    command
}

/// The shared process-tree snapshot (unix).
///
/// Native first (`tuic_core::process_info`): sandboxed hosts refuse to exec the
/// setuid `ps`. `ps` remains a FALLBACK, taken only when the native enumeration
/// failed, or when a process in TUIC's own subtree — where every PTY session
/// lives — could be listed but its argv or start time could not be read (a
/// root process under `sudo`: `ps` is setuid root and can read it, an
/// unprivileged native caller cannot). The fallback's first use per reason is
/// logged once. If `ps` cannot run either, the native entries are used with
/// `argv_unknown` set, which the consumers treat conservatively.
// DEFERRED (2026-10-09): keep the `ps` fallback for this
// release; remove it once the native path has soaked and the warning has
// never been seen (docs/backend/pty.md).
#[cfg(not(windows))]
pub(crate) fn process_tree_snapshot() -> Option<Vec<ProcessTreeEntry>> {
    process_tree_snapshot_from(
        &tuic_core::process_info::NativeProcessSource,
        std::process::id(),
        std::time::SystemTime::now(),
        ps_process_tree_snapshot,
    )
}

/// Why a native snapshot was not enough on its own.
#[cfg(not(windows))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PsFallbackReason {
    /// The native process-table enumeration itself failed.
    EnumerationFailed,
    /// A process in TUIC's subtree has unreadable argv or start time.
    UnreadableDescendant,
}

#[cfg(not(windows))]
pub(super) fn process_tree_snapshot_from(
    source: &dyn tuic_core::process_info::ProcessSource,
    own_pid: u32,
    now: std::time::SystemTime,
    ps_fallback: impl FnOnce(PsFallbackReason) -> Option<Vec<ProcessTreeEntry>>,
) -> Option<Vec<ProcessTreeEntry>> {
    let native = source.snapshot(true);
    let reason = match &native {
        None => Some(PsFallbackReason::EnumerationFailed),
        Some(processes) => tuic_core::process_info::first_unreadable_in_subtree(processes, own_pid)
            .map(|_| PsFallbackReason::UnreadableDescendant),
    };
    if let Some(reason) = reason
        && let Some(entries) = ps_fallback(reason)
    {
        return Some(entries);
    }
    let entries = native?
        .iter()
        .map(|process| native_process_tree_entry(process, now))
        .collect();
    valid_process_snapshot(true, entries)
}

/// Map a native process onto the snapshot shape the consumers were written
/// against (`ps -o comm=,args=`): `name` is argv[0] when readable (macOS `ps`
/// prints argv[0]-derived text, `-zsh` for a login shell), else the executable
/// path, else the kernel short name; `command` is argv joined with spaces.
#[cfg(not(windows))]
pub(super) fn native_process_tree_entry(
    process: &tuic_core::process_info::ProcInfo,
    now: std::time::SystemTime,
) -> ProcessTreeEntry {
    ProcessTreeEntry {
        pid: process.pid,
        parent_pid: process.ppid,
        name: process.display_name(),
        command: process
            .argv
            .as_ref()
            .map(|argv| argv.join(" "))
            .unwrap_or_default(),
        age_seconds: process.age_seconds(now),
        argv_unknown: process.argv.is_err(),
    }
}

/// Whether the `ps` fallback may run now.
///
/// `unavailable` is set once `ps` can never be spawned here — the exec is denied (a
/// sandbox: EPERM/EACCES) or there is no `ps` (ENOENT) — so every later fallback is
/// skipped instead of failing the same exec each second. A transient spawn failure
/// (EAGAIN under a process limit, EINTR, ENOMEM) does not set it.
///
/// A `ps` that started but exited unsuccessfully (killed, a transient table-read
/// failure) does not prove it can never run again, so it only arms a cooldown:
/// `retry_after_secs` (unix seconds) keeps a persistently failing `ps` from being
/// exec'd every second while a later snapshot can still try again.
#[cfg(not(windows))]
pub(super) struct PsFallbackState {
    pub(super) unavailable: std::sync::atomic::AtomicBool,
    pub(super) retry_after_secs: std::sync::atomic::AtomicU64,
}

#[cfg(not(windows))]
impl PsFallbackState {
    pub(super) const fn new() -> Self {
        Self {
            unavailable: std::sync::atomic::AtomicBool::new(false),
            retry_after_secs: std::sync::atomic::AtomicU64::new(0),
        }
    }
}

/// How long an unsuccessfully exited `ps` is left alone before the next attempt.
#[cfg(not(windows))]
const PS_FALLBACK_RETRY_COOLDOWN_SECS: u64 = 60;

#[cfg(not(windows))]
static PS_FALLBACK: PsFallbackState = PsFallbackState::new();

#[cfg(not(windows))]
fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
#[cfg(not(windows))]
static PS_FALLBACK_WARNED_ENUMERATION: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
#[cfg(not(windows))]
static PS_FALLBACK_WARNED_UNREADABLE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The `ps` fallback for [`process_tree_snapshot`]. The one place production
/// code still execs `ps` (allow-listed in `scripts/check-no-process-exec.mjs`).
#[cfg(not(windows))]
pub(super) fn ps_process_tree_snapshot(reason: PsFallbackReason) -> Option<Vec<ProcessTreeEntry>> {
    use std::sync::atomic::Ordering;
    if PS_FALLBACK.unavailable.load(Ordering::Relaxed)
        || unix_now_secs() < PS_FALLBACK.retry_after_secs.load(Ordering::Relaxed)
    {
        return None;
    }
    let warned = match reason {
        PsFallbackReason::EnumerationFailed => &PS_FALLBACK_WARNED_ENUMERATION,
        PsFallbackReason::UnreadableDescendant => &PS_FALLBACK_WARNED_UNREADABLE,
    };
    if !warned.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            source = "process_snapshot",
            ?reason,
            "native process snapshot insufficient; falling back to `ps` (logged once per reason)"
        );
    }
    run_ps_fallback(&PS_FALLBACK, unix_now_secs(), || {
        process_tree_snapshot_command().output()
    })
}

/// [`ps_process_tree_snapshot`]'s spawn, latch and clock, all injected so the
/// latch rule is testable without exec'ing anything.
#[cfg(not(windows))]
pub(super) fn run_ps_fallback(
    state: &PsFallbackState,
    now_secs: u64,
    spawn: impl FnOnce() -> std::io::Result<std::process::Output>,
) -> Option<Vec<ProcessTreeEntry>> {
    use std::sync::atomic::Ordering;
    let output = match spawn() {
        Ok(output) => output,
        Err(error) => {
            let permanent = matches!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::NotFound
            );
            if permanent {
                if !state.unavailable.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        source = "process_snapshot",
                        %error,
                        "`ps` fallback cannot run; using the native snapshot with unknown argv"
                    );
                }
            } else {
                tracing::debug!(
                    source = "process_snapshot",
                    %error,
                    "`ps` fallback failed to spawn this time; will retry"
                );
            }
            return None;
        }
    };
    // A `ps` that started but exited unsuccessfully (killed, a table-read failure) is not
    // proof it can never run: arm a cooldown rather than latching it off for the process
    // lifetime, so a persistently failing `ps` is not exec'd every second but a later
    // snapshot (and a recovered `ps`) still gets another try.
    if !output.status.success() {
        let until = now_secs.saturating_add(PS_FALLBACK_RETRY_COOLDOWN_SECS);
        if state.retry_after_secs.swap(until, Ordering::Relaxed) <= now_secs {
            tracing::warn!(
                source = "process_snapshot",
                status = %output.status,
                cooldown_secs = PS_FALLBACK_RETRY_COOLDOWN_SECS,
                "`ps` fallback exited unsuccessfully; using the native snapshot with unknown argv until the cooldown ends"
            );
        }
    }
    parse_process_tree_snapshot(
        output.status.success(),
        &String::from_utf8_lossy(&output.stdout),
    )
}

/// Fresh process inventory for the idle-close guard. Detached `tuic bg`
/// runners are outside the agent's PTY process tree.
pub(crate) fn live_bg_runner_commands() -> Option<Vec<String>> {
    process_tree_snapshot().map(|processes| {
        processes
            .into_iter()
            .map(|process| process.command)
            .collect()
    })
}

#[cfg(not(windows))]
pub(super) fn parse_process_tree_snapshot(
    success: bool,
    text: &str,
) -> Option<Vec<ProcessTreeEntry>> {
    if !success {
        return None;
    }
    let mut result = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (pid, rest) = take_process_snapshot_field(line)?;
        let (parent_pid, rest) = take_process_snapshot_field(rest)?;
        let (elapsed, rest) = take_process_snapshot_field(rest)?;
        let (name, command) = take_process_snapshot_field(rest)?;
        result.push(ProcessTreeEntry {
            pid: pid.parse().ok()?,
            parent_pid: parent_pid.parse().ok()?,
            name: name.to_string(),
            command: command.trim_start().to_string(),
            age_seconds: parse_elapsed_time(elapsed),
            argv_unknown: false,
        });
    }
    (!result.is_empty()).then_some(result)
}

/// Parse the POSIX `ps -o etime` field — `[[dd-]hh:]mm:ss` — into seconds.
///
/// Returns `None` for anything else so an unparsed field degrades to "age
/// unknown" rather than to a fabricated age. `ps` always emits at least
/// `mm:ss`, so a lone number is not a valid reading.
#[cfg(not(windows))]
pub(super) fn parse_elapsed_time(value: &str) -> Option<u64> {
    let (days, clock) = match value.split_once('-') {
        Some((days, clock)) => (days.parse::<u64>().ok()?, clock),
        None => (0, value),
    };
    let mut seconds: u64 = 0;
    let mut fields = 0;
    for field in clock.split(':') {
        seconds = seconds
            .checked_mul(60)?
            .checked_add(field.parse::<u64>().ok()?)?;
        fields += 1;
    }
    (2..=3).contains(&fields).then_some(days * 86400 + seconds)
}

#[cfg(not(windows))]
fn take_process_snapshot_field(value: &str) -> Option<(&str, &str)> {
    let value = value.trim_start();
    let end = value.find(char::is_whitespace).unwrap_or(value.len());
    (end > 0).then(|| (&value[..end], &value[end..]))
}

#[cfg(windows)]
pub(crate) fn process_tree_snapshot() -> Option<Vec<ProcessTreeEntry>> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32, Process32First, Process32Next, TH32CS_SNAPPROCESS,
    };

    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return None;
        }
        let mut result = Vec::new();
        let mut entry: PROCESSENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32>() as u32;
        if Process32First(snapshot, &mut entry) == 0 {
            CloseHandle(snapshot);
            return valid_process_snapshot(false, result);
        }
        loop {
            let name_bytes: Vec<u8> = entry
                .szExeFile
                .iter()
                .take_while(|&&byte| byte != 0)
                .map(|&byte| byte as u8)
                .collect();
            let name = String::from_utf8_lossy(&name_bytes).into_owned();
            result.push(ProcessTreeEntry {
                pid: entry.th32ProcessID,
                parent_pid: entry.th32ParentProcessID,
                command: String::new(),
                name,
                age_seconds: None,
                argv_unknown: false,
            });
            if Process32Next(snapshot, &mut entry) == 0 {
                break;
            }
        }
        CloseHandle(snapshot);
        valid_process_snapshot(true, result)
    }
}

pub(super) fn valid_process_snapshot(
    enumeration_succeeded: bool,
    processes: Vec<ProcessTreeEntry>,
) -> Option<Vec<ProcessTreeEntry>> {
    (enumeration_succeeded && !processes.is_empty()).then_some(processes)
}

pub(super) fn emit_suggest_event(
    state: &AppState,
    session_id: &str,
    turn_epoch: u64,
    items: Vec<String>,
) {
    let parsed = ParsedEvent::Suggest { items };
    if let Ok(mut json) = serde_json::to_value(&parsed) {
        if let Some(object) = json.as_object_mut() {
            object.insert("_turn_epoch".to_string(), turn_epoch.into());
        }
        #[cfg(feature = "desktop")]
        if let Some(app) = state.app_handle.read().as_ref() {
            let _ = app.emit(&format!("pty-parsed-{session_id}"), &json);
        }
        state.emit_pty_event(crate::state::AppEvent::PtyParsed {
            session_id: session_id.to_string(),
            parsed: json.into(),
        });
    }
}

pub(super) fn set_background_work_for_epoch(
    state: &AppState,
    session_id: &str,
    observed_turn_epoch: u64,
    snapshot_generation: u64,
    active: bool,
) -> bool {
    set_background_work_for_epoch_with_hook(
        state,
        session_id,
        observed_turn_epoch,
        snapshot_generation,
        active,
        || {},
    )
}

pub(super) fn set_background_work_for_epoch_with_hook<F: FnOnce()>(
    state: &AppState,
    session_id: &str,
    observed_turn_epoch: u64,
    snapshot_generation: u64,
    active: bool,
    after_lifecycle_snapshot: F,
) -> bool {
    let Some(silence) = state
        .session_maps
        .silence_states
        .get(session_id)
        .map(|entry| Arc::clone(entry.value()))
    else {
        return false;
    };
    after_lifecycle_snapshot();
    let mut silence_state = silence.lock();
    let still_owns_lifecycle = state
        .session_maps
        .silence_states
        .get(session_id)
        .is_some_and(|current| Arc::ptr_eq(current.value(), &silence));
    if !still_owns_lifecycle || !state.session_maps.shell_states.contains_key(session_id) {
        return false;
    }
    let Some(mut session) = state.session_maps.session_states.get_mut(session_id) else {
        return false;
    };
    if session.turn_epoch != observed_turn_epoch
        || snapshot_generation <= session.background_snapshot_generation
    {
        return false;
    }
    let reconciled_probe = if session.has_pending_background_probe() {
        let Some(boundary) = session.background_probe_after_generation else {
            return false;
        };
        if snapshot_generation <= boundary {
            return false;
        }
        session.background_probe_turn_epoch = None;
        session.background_probe_after_generation = None;
        session.background_probe_satisfied_turn_epoch = Some(observed_turn_epoch);
        true
    } else if !session.background_work {
        return false;
    } else {
        false
    };
    session.background_snapshot_generation = snapshot_generation;
    if session.background_work == active {
        if !reconciled_probe || active {
            return true;
        }
    } else {
        session.background_work = active;
    }
    drop(session);

    let mut parent_dispatch = None;
    let settled_idle = silence_state.native_state.activity().is_none()
        && !active
        && state
            .session_maps
            .shell_states
            .get(session_id)
            .is_some_and(|shell| shell.load(Ordering::Acquire) == SHELL_IDLE);
    if settled_idle {
        let completion = silence_state.drain_pending_suggest_with_epoch();
        match completion {
            Some((turn_epoch, items)) if turn_epoch == observed_turn_epoch => {
                if !silence_state.pending_suggest_emitted {
                    emit_suggest_event(state, session_id, turn_epoch, items);
                }
                parent_dispatch = enqueue_state_change_to_parent(
                    state,
                    session_id,
                    serde_json::json!({
                        "type": "state_change",
                        "state": "completed",
                        "session_id": session_id,
                    }),
                );
            }
            Some((turn_epoch, _)) => {
                if silence_state.completion_turn_epoch == turn_epoch {
                    silence_state.completion_declared = false;
                    silence_state.completion_turn_epoch = 0;
                }
            }
            None if first_turn::pending_locked(state, session_id, &silence_state) => {}
            None => {
                parent_dispatch = enqueue_state_change_to_parent(
                    state,
                    session_id,
                    turn_end_payload(state, session_id),
                );
            }
        }
    }
    drop(silence_state);
    // The process-snapshot verdict and its probe are snapshot inputs written
    // off-lane: without this pulse a quiet agent keeps its stale working state.
    state.touch_session_inputs(session_id);
    if let Some(dispatch) = parent_dispatch {
        dispatch_parent_lifecycle(state, dispatch);
    }
    if settled_idle {
        reevaluate_orchestrator_mail_wake(state, session_id);
    }
    true
}

/// What the foreground probe knows about the current turn.
///
/// It used to be a bare `bool` meaning "satisfied or not applicable", which
/// gated the idle transition while recording nothing (#771-4733). The gate is
/// only two of the three answers; the third is a real observation of the
/// process table and belongs in the evidence model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ForegroundProbe {
    /// A process snapshot taken after the probe was armed was reconciled
    /// inside this turn, and it found no meaningful live descendant under the
    /// agent's process root. The agent owns nothing that is still running —
    /// [`EvidenceRank::Process`] evidence, not a gate result.
    Quiet,
    /// The gate is open without a process observation: either the session has
    /// no agent process to probe at all, or the reconciled snapshot still
    /// shows work under the agent root. Neither held the transition before
    /// this change and neither holds it now.
    Open,
    /// No snapshot newer than the arming boundary has landed yet. One is now
    /// armed for this turn; hold the transition until it reconciles.
    Pending,
}

pub(super) fn foreground_probe(
    state: &AppState,
    session_id: &str,
    silence: &Arc<Mutex<SilenceState>>,
) -> ForegroundProbe {
    let still_owns_lifecycle = state
        .session_maps
        .silence_states
        .get(session_id)
        .is_some_and(|current| Arc::ptr_eq(current.value(), silence));
    if !still_owns_lifecycle || !state.session_maps.shell_states.contains_key(session_id) {
        return ForegroundProbe::Pending;
    }
    let Some(mut session) = state.session_maps.session_states.get_mut(session_id) else {
        return ForegroundProbe::Pending;
    };
    if session.agent_type.is_none() {
        return ForegroundProbe::Open;
    }
    let turn_epoch = session.turn_epoch;
    if session.background_probe_satisfied_turn_epoch == Some(turn_epoch) {
        // `background_work` is the verdict of the snapshot that satisfied the
        // probe (`set_background_work_for_epoch_with_hook`). Only its negative
        // is an observation worth ranking: a tree that still shows work says
        // nothing about *this* turn ending, and it never held the transition.
        return if session.background_work {
            ForegroundProbe::Open
        } else {
            ForegroundProbe::Quiet
        };
    }
    let arming = !session.has_pending_background_probe();
    if arming {
        session.background_probe_turn_epoch = Some(turn_epoch);
        session.background_probe_after_generation =
            Some(state.process_snapshot_cache.latest_started_token());
    }
    drop(session);
    if arming {
        state.touch_session_inputs(session_id);
    }
    ForegroundProbe::Pending
}

/// Invalidate only the process-snapshot boundary for the current working
/// episode. The caller must hold this session's SilenceState lifecycle lock.
pub(super) fn invalidate_background_probe_boundary_locked(state: &AppState, session_id: &str) {
    let Some(mut session) = state.session_maps.session_states.get_mut(session_id) else {
        return;
    };
    let was_pending = session.has_pending_background_probe();
    session.background_probe_turn_epoch = None;
    session.background_probe_after_generation = None;
    session.background_probe_satisfied_turn_epoch = None;
    drop(session);
    if was_pending {
        state.touch_session_inputs(session_id);
    }
}

pub(super) fn arm_explicit_idle_background_probe(
    state: &AppState,
    session_id: &str,
    turn_epoch: u64,
) {
    let Some(mut session) = state.session_maps.session_states.get_mut(session_id) else {
        return;
    };
    if session.agent_type.is_none() || session.turn_epoch != turn_epoch {
        return;
    }
    session.background_probe_turn_epoch = Some(turn_epoch);
    session.background_probe_after_generation =
        Some(state.process_snapshot_cache.latest_started_token());
    session.background_probe_satisfied_turn_epoch = None;
    drop(session);
    state.touch_session_inputs(session_id);
}

pub(super) fn refresh_background_work(state: &AppState, session_id: &str) {
    let agent_type = state
        .session_maps
        .session_states
        .get(session_id)
        .and_then(|session| session.agent_type.clone());
    let observed_turn_epoch = state
        .session_maps
        .session_states
        .get(session_id)
        .map(|session| session.turn_epoch);
    let root_pid = session_foreground_pid(state, session_id);
    let (Some(root_pid), Some(agent_type), Some(observed_turn_epoch)) =
        (root_pid, agent_type, observed_turn_epoch)
    else {
        return;
    };
    refresh_background_work_from_cached_snapshot(
        state,
        session_id,
        root_pid,
        &agent_type,
        observed_turn_epoch,
        state.process_snapshot_cache.load(),
    );
}

pub(super) fn refresh_background_work_from_cached_snapshot(
    state: &AppState,
    session_id: &str,
    root_pid: u32,
    agent_type: &str,
    observed_turn_epoch: u64,
    cached: Option<(u64, Arc<Vec<ProcessTreeEntry>>)>,
) -> bool {
    let Some((generation, processes)) = cached else {
        return false;
    };
    let Some(active) = background_work_from_snapshot(root_pid, agent_type, &processes) else {
        return false;
    };
    set_background_work_for_epoch(state, session_id, observed_turn_epoch, generation, active)
}

pub(super) fn process_snapshot_is_demanded(state: &AppState) -> bool {
    state.session_maps.session_states.iter().any(|session| {
        (if session.agent_type.is_some() {
            session.has_pending_background_probe() || session.background_work
        } else {
            prompt_probe_applies(state, session.key())
        }) && state
            .session_maps
            .silence_states
            .contains_key(session.key())
            && state.session_maps.shell_states.contains_key(session.key())
    })
}

fn reconcile_process_snapshot_demand(state: &AppState) {
    let sessions: Vec<String> = state
        .session_maps
        .session_states
        .iter()
        .filter(|session| {
            session.agent_type.is_some()
                && (session.has_pending_background_probe() || session.background_work)
                && state
                    .session_maps
                    .silence_states
                    .contains_key(session.key())
                && state.session_maps.shell_states.contains_key(session.key())
        })
        .map(|session| session.key().clone())
        .collect();
    for session_id in sessions {
        refresh_background_work(state, &session_id);
    }
}

pub(super) fn refresh_process_snapshot_if_demanded<F>(state: &AppState, enumerate: F) -> bool
where
    F: FnOnce() -> Option<Vec<ProcessTreeEntry>>,
{
    if !process_snapshot_is_demanded(state) {
        return false;
    }
    let token = state.process_snapshot_cache.begin_enumeration();
    state.process_snapshot_cache.publish(token, enumerate());
    reconcile_process_snapshot_demand(state);
    true
}

/// Enumerate the OS process table at most once per lifecycle cadence on
/// Tokio's blocking pool while a probe or tracked child needs reconciliation.
/// Every demanding session reads the resulting app-wide cache.
pub(crate) fn spawn_process_snapshot_refresher(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_scan: Option<std::time::Instant> = None;
        loop {
            interval.tick().await;
            let due = process_snapshot_due(
                process_snapshot_is_urgent(&state),
                last_scan.map(|at| at.elapsed()),
            );
            let refresh_state = Arc::clone(&state);
            let scanned = tokio::task::spawn_blocking(move || {
                let scanned = due
                    && refresh_process_snapshot_if_demanded(&refresh_state, process_tree_snapshot);
                super::bg_wake_diagnostics::capture_overdue_bg_wakes(
                    &refresh_state,
                    std::time::Instant::now(),
                    process_tree_snapshot,
                );
                scanned
            })
            .await
            .unwrap_or(false);
            if scanned {
                last_scan = Some(std::time::Instant::now());
            }
        }
    });
}

/// Cadence of the process-table scan while only tracked background work asks
/// for it. A scan lists every process on the machine (`ps -axo`, about 60 ms and
/// 250 KB for 1058 processes), and an agent can keep background work for hours.
/// The end of background work may show up this much later; probes stay at 1 s.
pub(super) const BACKGROUND_WORK_SCAN_INTERVAL: std::time::Duration =
    std::time::Duration::from_secs(5);

/// A pending background probe or a nested-prompt probe waits for the scan, so it
/// gets the 1 s tick. Tracked background work alone does not.
fn process_snapshot_is_urgent(state: &AppState) -> bool {
    state.session_maps.session_states.iter().any(|session| {
        (if session.agent_type.is_some() {
            session.has_pending_background_probe()
        } else {
            prompt_probe_applies(state, session.key())
        }) && state
            .session_maps
            .silence_states
            .contains_key(session.key())
            && state.session_maps.shell_states.contains_key(session.key())
    })
}

pub(super) fn process_snapshot_due(
    urgent: bool,
    since_last_scan: Option<std::time::Duration>,
) -> bool {
    urgent || since_last_scan.is_none_or(|elapsed| elapsed >= BACKGROUND_WORK_SCAN_INTERVAL)
}

/// The live `›` composer row of a Codex screen.
pub(super) fn find_codex_prompt_row(rows: &[String]) -> Option<usize> {
    // Codex 0.180.0 wraps a long status line, so its footer has no fixed height
    // (#3869-8477). The limit keeps the search near the bottom of the screen.
    const MAX_FOOTER_ROWS: usize = 8;

    let content_end = rows
        .iter()
        .rposition(|row| !row.trim().is_empty())
        .map_or(0, |last| last + 1);
    let footer_rows = rows[..content_end]
        .iter()
        .rev()
        .take(MAX_FOOTER_ROWS)
        .take_while(|row| !row.trim().is_empty())
        .count();
    // The composer, a blank row and the footer.
    let window = (footer_rows + 2).max(4);
    let index = find_live_prompt_row(rows, window, |row| {
        let t = row.trim_start();
        matches!(t.chars().next(), Some('\u{203A}' | '\u{00BB}'))
            && !t.starts_with("\u{203A}\u{203A}")
    })?;
    // From the fourth row up, a `›` is the composer only when Codex's layout follows
    // it: a blank row, then the footer. Output rows below a `›` mean it is a history
    // row, so a footer of more than two rows must also be one block of indented rows.
    let layout_follows = match &rows[index + 1..content_end] {
        [] | [_] | [_, _] => true,
        [blank, _, _] => blank.trim().is_empty(),
        [blank, footer @ ..] => {
            let footer_block = blank.trim().is_empty()
                && footer
                    .iter()
                    .all(|row| row.starts_with("  ") && !row.trim().is_empty());
            // A framed input box is proof enough, whatever stands below it.
            footer_block
                || crate::chrome::find_input_box_prompt_row(&rows[..content_end]) == Some(index)
        }
    };
    layout_follows.then_some(index)
}

/// Inspect Codex's live prompt neighborhood on the UNFILTERED screen.
///
/// `find_chrome_cutoff` cannot be used here: Codex separators delimit tool
/// output from summaries, not its prompt box. When a recent separator sits
/// above `• Working`, the generic cutoff intentionally trims the whole region
/// and used to hide the strongest activity signal from both reader and timer.
/// Restricting the match to a few rows immediately above the lowest `›` prompt
/// prevents a historical Working line elsewhere in the viewport from latching
/// the session busy.
pub(super) fn detect_codex_screen_activity(rows: &[String]) -> AgentScreenActivity {
    const PROMPT_NEIGHBORHOOD: usize = 6;

    // The `›` of a startup dialog marks an option, not the composer.
    if claude_hooks::confirmation_footer(rows).is_some() {
        return AgentScreenActivity::Unknown;
    }
    let Some(prompt_idx) = find_codex_prompt_row(rows) else {
        return AgentScreenActivity::Unknown;
    };
    let start = prompt_idx.saturating_sub(PROMPT_NEIGHBORHOOD);
    let neighborhood = &rows[start..prompt_idx];

    if neighborhood
        .iter()
        .any(|row| crate::chrome::is_working_status_row(row))
    {
        return AgentScreenActivity::Working;
    }
    if neighborhood
        .iter()
        .any(|row| row.trim_start().starts_with("■ Conversation interrupted"))
    {
        return AgentScreenActivity::Interrupted;
    }
    AgentScreenActivity::Ready
}

/// Find a prompt only in the current bottom chrome zone.
///
/// The rendered viewport includes transcript history, so a whole-screen search
/// can mistake an old submitted prompt or markdown quote for the live composer.
/// Prefer the structurally detected input box (including tall custom HUDs); if
/// no box can be identified, accept only the final `window` non-padding rows: Codex
/// draws the composer, a blank row and a footer of variable height, so its window
/// follows the footer; every other agent passes three.
fn find_live_prompt_row<F>(rows: &[String], window: usize, is_prompt: F) -> Option<usize>
where
    F: Fn(&str) -> bool,
{
    let content_end = rows
        .iter()
        .rposition(|row| !row.trim().is_empty())
        .map_or(0, |index| index + 1);
    if content_end == 0 {
        return None;
    }
    if let Some(prompt) = crate::chrome::find_input_box_prompt_row(&rows[..content_end])
        && is_prompt(&rows[prompt])
    {
        return Some(prompt);
    }
    (content_end.saturating_sub(window)..content_end)
        .rev()
        .find(|&index| is_prompt(&rows[index]))
}

/// Claude's composer row: the bare `❯`, or `❯` over the dim placeholder hint a
/// fresh session shows (`❯ Try "fix typecheck errors"`, the gap is a no-break
/// space). Missing the hint row left a freshly launched Claude BUSY for as long
/// as it sat unused (#1864-23d0).
fn is_claude_composer_row(row: &str) -> bool {
    let row = row.trim();
    row == "\u{276F}"
        || row
            .strip_prefix('\u{276F}')
            .map(str::trim_start)
            .is_some_and(|hint| hint.starts_with("Try \""))
}

fn is_claude_interrupted_row(row: &str) -> bool {
    row.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{23BF}')
        .starts_with("Interrupted \u{b7} What should Claude do instead?")
}

/// Claude's active status is presence-based because current Claude versions can
/// keep the empty composer visible while a long tool call is still running.
/// The live marker is deliberately semantic rather than glyph-only: an animated
/// spinner prefix plus an ellipsis in the phase name (`✽ Nucleating… (3m 50s)`)
/// means active, while completed summaries (`✻ Sautéed for 1m 25s`), HUD bars,
/// hints, and banner art remain inert. This also holds BUSY when DEC 2026 frame
/// coalescing makes consecutive spinner paints text-identical.
pub(super) fn detect_claude_screen_activity(rows: &[String]) -> AgentScreenActivity {
    let content_end = rows
        .iter()
        .rposition(|row| !row.trim().is_empty())
        .map_or(0, |idx| idx + 1);
    let chrome_start = content_end.saturating_sub(crate::chrome::CHROME_SCAN_ROWS);
    let prompt_idx = rows[chrome_start..content_end]
        .iter()
        .rposition(|row| is_claude_composer_row(row))
        .map(|idx| chrome_start + idx);
    let activity_end = prompt_idx.unwrap_or(content_end);
    let activity_start = activity_end.saturating_sub(crate::chrome::CHROME_SCAN_ROWS);
    if rows[activity_start..activity_end].iter().any(|row| {
        crate::chrome::is_spinner_row(row)
            && row.contains('\u{2026}')
            && row.contains('(')
            && row.contains(')')
    }) {
        return AgentScreenActivity::Working;
    }
    // Claude renders `⎿ Interrupted · What should Claude do instead?` when Esc
    // or a rejected permission dialog ends the turn; it fires no Stop hook.
    // Only the last transcript row above the composer counts: blank rows, the
    // `─` frame and the finished-turn summary (`✻ Churned for 4s`, a spinner row
    // that is not working, see above) sit between them. A banner further up is
    // an earlier turn and must not hide a later one that ended normally.
    if prompt_idx.is_some()
        && rows[activity_start..activity_end]
            .iter()
            .rev()
            .find(|row| {
                let t = row.trim();
                !t.is_empty()
                    && !t.chars().all(|c| c == '\u{2500}')
                    && !crate::chrome::is_spinner_row(row)
            })
            .is_some_and(|row| is_claude_interrupted_row(row))
    {
        return AgentScreenActivity::Interrupted;
    }
    if prompt_idx.is_some() {
        AgentScreenActivity::Ready
    } else {
        AgentScreenActivity::Unknown
    }
}

/// Claude puts the prompt of a turn cancelled before its first output back into
/// the composer, so the composer row carries text and is not `Ready`. The row
/// belongs to Claude, not a user draft, only where the caller proved no draft
/// existed before its own Esc (#2913-8d0a).
pub(super) fn claude_composer_holds_text(rows: &[String]) -> bool {
    find_live_prompt_row(rows, 3, |row| {
        row.trim()
            .strip_prefix('\u{276F}')
            .map(str::trim_start)
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with("Try \""))
    })
    .is_some()
}

fn is_agy_rule_row(row: &str) -> bool {
    let row = row.trim_end();
    row.chars().count() >= 20 && row.chars().all(|c| c == '\u{2500}')
}

/// The live agy composer: a `>` row with a rule above it and a rule within
/// four rows below it (a draft can wrap). The echo of a submitted prompt in the
/// transcript has a rule above it only. Returns the prompt row and the lower rule.
fn find_agy_composer(rows: &[String], content_end: usize) -> Option<(usize, usize)> {
    let prompt = crate::chrome::find_input_box_prompt_row(&rows[..content_end])?;
    let text = rows[prompt].trim_end();
    if !(text == ">" || text.starts_with("> "))
        || prompt == 0
        || !is_agy_rule_row(&rows[prompt - 1])
    {
        return None;
    }
    let bottom =
        (prompt + 1..content_end.min(prompt + 5)).find(|&index| is_agy_rule_row(&rows[index]))?;
    Some((prompt, bottom))
}

/// Recorded from agy 1.5.10 (`agy-1.5.10-*.tcap`). The composer stays on the
/// screen while a turn runs, so the prompt alone does not mean ready: the hint
/// row below the composer reads `esc to cancel` for the whole turn, dialogs
/// included, and `? for shortcuts` (or nothing, with a draft) when the composer
/// is ready. The workspace-trust, approval and question pickers draw a `> `
/// cursor row with no rules around it; that row is not a composer.
///
/// agy has a user status-line command. Its rows are not recorded, so the hint
/// is read from every row below the composer, and from the last three rows when
/// a dialog replaces the composer.
pub(super) fn detect_agy_screen_activity(rows: &[String]) -> AgentScreenActivity {
    let content_end = rows
        .iter()
        .rposition(|row| !row.trim().is_empty())
        .map_or(0, |index| index + 1);
    let composer = find_agy_composer(rows, content_end);
    let hint_start = composer.map_or(content_end.saturating_sub(3), |(_, bottom)| bottom + 1);
    if rows[hint_start..content_end]
        .iter()
        .any(|row| row.starts_with("esc to cancel"))
    {
        AgentScreenActivity::Working
    } else if composer.is_some() {
        AgentScreenActivity::Ready
    } else {
        AgentScreenActivity::Unknown
    }
}

/// True for grok's composer row. Builds from 0.2.11x draw it inside a rounded box
/// (`│ ❯                    │`); earlier builds emitted a bare `❯ Ask anything`. Missing the
/// boxed form left the session stuck BUSY for the whole process, because Ready never fired.
fn is_grok_composer_row(row: &str) -> bool {
    let trimmed = row.trim_start();
    let inner = trimmed
        .strip_prefix('\u{2502}')
        .unwrap_or(trimmed)
        .trim_start();
    let mut chars = inner.chars();
    chars.next() == Some('\u{276F}') && chars.next().is_none_or(char::is_whitespace)
}

/// Grok keeps its composer visible while a turn is running, so the prompt
/// alone is not enough to declare the session ready. Its turn-status row is
/// structurally stronger: it starts with the animated braille spinner already
/// recognized by `is_spinner_row` and disappears when the turn completes.
fn detect_grok_screen_activity(rows: &[String]) -> AgentScreenActivity {
    let content_end = rows
        .iter()
        .rposition(|row| !row.trim().is_empty())
        .map_or(0, |idx| idx + 1);
    let chrome_start = content_end.saturating_sub(crate::chrome::CHROME_SCAN_ROWS);
    let footer = &rows[chrome_start..content_end];

    if footer.iter().any(|row| crate::chrome::is_spinner_row(row)) {
        return AgentScreenActivity::Working;
    }
    if footer.iter().any(|row| is_grok_composer_row(row)) {
        AgentScreenActivity::Ready
    } else {
        AgentScreenActivity::Unknown
    }
}

/// True for pi's bottom status row: `↑1.3k ↓1.8k … 3.4%/272k (auto)   (openai) gpt-5.6-sol • medium`.
/// The context-usage `N%/Nk` pair plus the ` • ` model separator is unique to that row and
/// present in every state, so it identifies a pi screen without asserting readiness.
pub(super) fn is_pi_status_row(row: &str) -> bool {
    let trimmed = row.trim();
    if !trimmed.contains(" \u{2022} ") {
        return false;
    }
    // `%/` only ever appears in the context gauge (`3.4%/272k`).
    let Some(pos) = trimmed.find("%/") else {
        return false;
    };
    trimmed[..pos]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_ascii_digit())
}

/// pi keeps its composer, separators and status row on screen for the whole turn, and the
/// composer carries no prompt glyph (it is a bare reverse-video cursor block), so readiness
/// cannot be read from a prompt char. What does change is the composer row itself: while a
/// turn runs it is replaced by an animated ` ⠏ Working...` row that `is_spinner_row` already
/// recognises. Ready is therefore "this is a pi screen and nothing is spinning".
fn detect_pi_screen_activity(rows: &[String]) -> AgentScreenActivity {
    let content_end = rows
        .iter()
        .rposition(|row| !row.trim().is_empty())
        .map_or(0, |idx| idx + 1);
    let chrome_start = content_end.saturating_sub(crate::chrome::CHROME_SCAN_ROWS);
    let footer = &rows[chrome_start..content_end];

    if footer.iter().any(|row| crate::chrome::is_spinner_row(row)) {
        return AgentScreenActivity::Working;
    }
    if footer.iter().any(|row| is_pi_status_row(row)) {
        AgentScreenActivity::Ready
    } else {
        AgentScreenActivity::Unknown
    }
}

/// True for a row of OpenCode's composer frame: the heavy vertical `┃` (U+2503)
/// running down the left edge of the prompt box.
fn is_opencode_frame_row(row: &str) -> bool {
    row.trim_start().starts_with('\u{2503}')
}

/// True for the row that closes OpenCode's composer frame: `╹` (U+2579) followed by a
/// run of `▀` (U+2580). Present in every OpenCode state — welcome, mid-turn, finished.
fn is_opencode_frame_close_row(row: &str) -> bool {
    row.trim_start()
        .strip_prefix('\u{2579}')
        .is_some_and(|rest| rest.starts_with("\u{2580}\u{2580}\u{2580}\u{2580}"))
}

/// OpenCode is a full-screen Bubble Tea TUI, so neither of the two generic signals works:
/// it paints no prompt glyph (`❯`/`›`/`>`), and its activity indicator is a `⬝`/`■`
/// progress bar rather than anything `is_spinner_row` recognises. What IS stable across
/// every state is the composer frame — `┃` rows closed by a `╹▀▀▀…` run — with the status
/// bar painted underneath it. OpenCode only offers `esc interrupt` in that status bar while
/// a turn is running (verified live on v1.18.5 across the model phase AND a tool phase, at
/// both 120 and 62 columns), so Ready is "this is an OpenCode screen and nothing down there
/// is offering an interrupt".
///
/// Declaring Ready additionally requires the status bar's `ctrl+p commands` hint, which is
/// present in every state: without it a frame whose status bar has not been painted yet
/// would read Ready mid-turn — exactly the false idle that lets auto-standby SIGSTOP a live
/// session. The interrupt hint is checked first so a working screen is never downgraded.
#[cfg(test)]
pub(super) fn detect_opencode_screen_activity(rows: &[String]) -> AgentScreenActivity {
    detect_opencode_screen_activity_at(rows, None)
}

/// `columns` is the terminal width when the caller knows it; the `--mini` adapter
/// needs it to tell a status row from tool output on a screen too narrow to paint one.
fn detect_opencode_screen_activity_at(
    rows: &[String],
    columns: Option<usize>,
) -> AgentScreenActivity {
    const STATUS_BAR_HINT: &str = "ctrl+p commands";
    const INTERRUPT_HINT: &str = "esc interrupt";

    let Some(close_idx) = rows
        .iter()
        .rposition(|row| is_opencode_frame_close_row(row))
    else {
        return detect_opencode_mini_screen_activity(rows, columns);
    };
    if !rows[..close_idx]
        .iter()
        .any(|row| is_opencode_frame_row(row))
    {
        return AgentScreenActivity::Unknown;
    }
    let status_bar = &rows[close_idx + 1..];

    if status_bar.iter().any(|row| row.contains(INTERRUPT_HINT)) {
        return AgentScreenActivity::Working;
    }
    if status_bar.iter().any(|row| row.contains(STATUS_BAR_HINT)) {
        AgentScreenActivity::Ready
    } else {
        AgentScreenActivity::Unknown
    }
}

/// The idle composer of the OpenCode 2.5.1 mini interface, recorded at 80 columns in
/// `opencode-2.5.1-mini-spawn-3872.tcap` and `opencode-2.5.1-mini-permission-3872.tcap`:
///
/// ```text
/// ┃ Ask anything, / for commands, @ for context…
///
/// Build · m1 · Fake · ctrl+p menu
/// ```
///
/// A running turn puts `esc interrupt` or `esc stop` first in the same row; the caller
/// checks that before. The glyph of the turn stands before every such hint, so a row that
/// does not start with a letter or digit is not Ready, also with an unknown hint. The
/// composer row and the blank row prove that the last row is not tool output. A draft in
/// the composer stays Ready, as for Codex.
///
/// OpenCode leaves the menu hint out when it does not fit, one column below the full row
/// (recorded from 10 to 56 columns with two model names, see
/// `opencode-2.5.1-mini-dialog-words-30-columns-3907.md`).
/// Without `columns` a row without the hint can be half painted, so it proves nothing.
/// A row cut with `…` stays unread: it can hide `Default model`.
///
/// DEFERRED (2026-12-28) — `Default model` stands there until the model is loaded, so it
/// is not Ready. No recording shows whether it stays without a configured model.
fn is_opencode_menu_composer(rows: &[String], columns: Option<usize>) -> bool {
    const MENU_HINT: &str = " \u{00B7} ctrl+p menu";

    let Some(status) = rows.iter().rposition(|row| !row.trim().is_empty()) else {
        return false;
    };
    let [.., composer, gap] = &rows[..status] else {
        return false;
    };
    let row = rows[status].trim_end();
    let hint_does_not_fit = columns
        .is_some_and(|columns| row.chars().count() + MENU_HINT.chars().count() > columns)
        && !row.contains('…');
    let shown = match row.strip_suffix(MENU_HINT) {
        Some(shown) => shown,
        None if hint_does_not_fit => row,
        None => return false,
    };
    let parts: Vec<&str> = shown.split(" \u{00B7} ").collect();
    let [_agent, model @ ..] = parts.as_slice() else {
        return false;
    };
    composer.starts_with('\u{2503}')
        && gap.trim().is_empty()
        && row.starts_with(char::is_alphanumeric)
        && !model.is_empty()
        && !model.contains(&"Default model")
}

/// OpenCode's `--mini` interface, which `agent_hook_launch` adds to every launch,
/// has no composer frame. Its only fixed element is a status row at the bottom,
/// captured live on 1.18.30 (replayed from the fixtures, and re-observed in tmux at
/// 120, 64 and 40 columns):
///
/// ```text
/// fresh:    ` BUILD                                                       ctrl+p cmd`
/// ready:    ` BUILD                                 52.9K (26%) · ctrl+p cmd`
/// working:  ` BUILD  ⬝⬝⬝■■■■■ esc interrupt                      ctrl+p cmd`
/// narrow:   ` BUILD`   /   ` BUILD  ⬝⬝■■■■■■ esc interrupt`
/// ```
///
/// A false Ready feeds standby/SIGSTOP and types the queue into a live turn, so Ready
/// accepts exactly the observed shapes and nothing wider: an uppercase label followed
/// by `ctrl+p cmd`, by `<usage> (<n>%) · ctrl+p cmd`, or by nothing for the `BUILD` and
/// `PLAN` primary agents of the narrow layout. A progress bar glyph or `esc interrupt`
/// marks a running turn (the bar is painted before its text and the text is cut at
/// narrow widths). Every other last row, such as tool output opening with an uppercase
/// word and a number, is Unknown.
///
/// DEFERRED (2026-10-01) — forms never observed stay Unknown, which delays the queue
/// instead of typing into a live turn: a cost token (`$0.12`, a free local model prints
/// none), a lowercase `k`, a user-defined agent label shown bare at narrow width.
/// Widen only from a live capture of the form. Below 46 columns OpenCode paints no
/// status row at all, so screen evidence cannot release the queue there: it drains
/// only once the pane is widened.
///
/// 2.5.1 paints another status row, see `is_opencode_menu_composer`.
fn detect_opencode_mini_screen_activity(
    rows: &[String],
    columns: Option<usize>,
) -> AgentScreenActivity {
    // 2.5.1 writes the short form where the long one does not fit, also next to
    // `ctrl+p menu` (`opencode-2.5.1-mini-44-columns-3910.tcap`).
    const INTERRUPT_HINTS: [&str; 2] = ["esc interrupt", "esc stop"];
    const BAR_GLYPHS: [char; 2] = ['\u{2B1D}', '\u{25A0}'];
    const BARE_LABELS: [&str; 2] = ["BUILD", "PLAN"];
    // Narrowest width at which OpenCode 1.18.30 paints the status row: ` BUILD` shows from
    // 46 columns up (verified at 46..63 in tmux) and is absent at 45 and below, so a
    // `BUILD` or `PLAN` line on a narrower screen is tool output.
    const MIN_STATUS_ROW_COLUMNS: usize = 46;

    let Some(status) = rows.iter().rev().find(|row| !row.trim().is_empty()) else {
        return AgentScreenActivity::Unknown;
    };
    // A running turn is recognised before the label gate: the hint and the bar are
    // distinctive, and an agent name with a dot or space must not read Unknown mid-turn.
    if INTERRUPT_HINTS.iter().any(|hint| status.contains(hint)) || status.contains(BAR_GLYPHS) {
        return AgentScreenActivity::Working;
    }
    if is_opencode_menu_composer(rows, columns) {
        return AgentScreenActivity::Ready;
    }
    if columns.is_some_and(|columns| columns < MIN_STATUS_ROW_COLUMNS) {
        return AgentScreenActivity::Unknown;
    }
    let mut tokens = status.split_whitespace();
    let Some(label) = tokens.next() else {
        return AgentScreenActivity::Unknown;
    };
    let is_label = label.chars().count() >= 2
        && label.starts_with(|c: char| c.is_ascii_uppercase())
        && label
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !is_label {
        return AgentScreenActivity::Unknown;
    }
    // `52.9K`: digits with at most one dot and an optional K/M/B suffix.
    let is_usage = |token: &str| {
        let number = token.strip_suffix(['K', 'M', 'B']).unwrap_or(token);
        number.starts_with(|c: char| c.is_ascii_digit())
            && number.ends_with(|c: char| c.is_ascii_digit())
            && number.chars().all(|c| c.is_ascii_digit() || c == '.')
            && number.matches('.').count() <= 1
    };
    // `(26%)`
    let is_percent = |token: &str| {
        token
            .strip_prefix('(')
            .and_then(|inner| inner.strip_suffix("%)"))
            .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
    };
    let rest: Vec<&str> = tokens.collect();
    let is_status_row = match rest.as_slice() {
        [] => BARE_LABELS.contains(&label),
        ["ctrl+p", "cmd"] => true,
        [usage, percent, "\u{00B7}", "ctrl+p", "cmd"] => is_usage(usage) && is_percent(percent),
        _ => false,
    };
    if is_status_row {
        AgentScreenActivity::Ready
    } else {
        AgentScreenActivity::Unknown
    }
}

/// goose keeps a one-line composer footer at the bottom of the screen and swaps
/// it for a spinner row while a turn runs. Captured live on goose 1.49.0 at 120
/// columns (#699-c6e0), the two states are:
///
/// ```text
/// ready:    > Enter to send · Ctrl+J newline
/// working:  ◓  Merging memory matrices...  (Ctrl+C to interrupt)
/// ```
///
/// After Ctrl+C the composer placeholder changes, and `Enter to send` is gone
/// (#1301-87fd):
///
/// ```text
/// > Interrupted, what should goose work on instead?
/// ```
///
/// Neither generic signal works here. The spinner glyph cycles `◐◓◒`, which
/// `is_spinner_row` does not recognise, and the message beside it is whimsical
/// and changes between turns — "Merging memory matrices…" is one of a set, so
/// matching it would pin the adapter to a string goose is free to reword. What
/// does not move is the **hint** at each end: `Ctrl+C to interrupt` appears only
/// while a turn can be interrupted, and `Enter to send` (or the post-Ctrl+C
/// `Interrupted, what should goose work on instead?` placeholder) only when the
/// composer is accepting input.
///
/// The lowest hint row wins, so a working screen is never downgraded by a hint
/// above its spinner, and Ready demands the composer footer rather than merely the absence of a
/// spinner — a half-painted screen must read Unknown, not idle. A false Ready is
/// the expensive direction: it is what lets auto-standby SIGSTOP a live turn.
fn detect_goose_screen_activity(rows: &[String]) -> AgentScreenActivity {
    const INTERRUPT_HINT: &str = "Ctrl+C to interrupt";
    const COMPOSER_HINTS: [&str; 2] = [
        "Enter to send",
        "Interrupted, what should goose work on instead?",
    ];

    let content_end = rows
        .iter()
        .rposition(|row| !row.trim().is_empty())
        .map_or(0, |idx| idx + 1);
    let chrome_start = content_end.saturating_sub(crate::chrome::CHROME_SCAN_ROWS);
    let footer = &rows[chrome_start..content_end];

    // The lowest hint row decides: after Ctrl+C the spinner row stays on screen
    // above the new composer, so the interrupt hint alone is stale there.
    let lowest_hint = footer.iter().rev().find_map(|row| {
        if row.contains(INTERRUPT_HINT) {
            Some(AgentScreenActivity::Working)
        } else if COMPOSER_HINTS.iter().any(|hint| row.contains(hint)) {
            Some(AgentScreenActivity::Ready)
        } else {
            None
        }
    });
    lowest_hint.unwrap_or(AgentScreenActivity::Unknown)
}

/// ego's native composer has one status row immediately above a column-zero
/// `>` prompt. Only an empty composer is Ready; retained or wrapped drafts and
/// modal rows fail closed. Shapes are recorded in ego-composer-1957.tcap.
fn detect_ego_screen_activity(rows: &[String]) -> AgentScreenActivity {
    let Some((prompt, working)) = crate::chrome::find_ego_composer(rows) else {
        return AgentScreenActivity::Unknown;
    };
    if working {
        AgentScreenActivity::Working
    } else if rows[prompt].trim_end() == ">" {
        AgentScreenActivity::Ready
    } else {
        AgentScreenActivity::Unknown
    }
}

/// #744-138c: call counter so a test can measure that the reader chunk path
/// and the silence timer no longer each classify the screen independently —
/// see `cached_screen_activity`. Not gated behind `#[cfg(test)]` on the
/// counter itself (the increment is one relaxed atomic add, negligible), only
/// the accessor used to read it is test-only.
static SCREEN_CLASSIFY_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(super) fn screen_classify_calls() -> usize {
    SCREEN_CLASSIFY_CALLS.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
pub(super) fn detect_agent_screen_activity(
    agent_type: Option<&str>,
    rows: &[String],
) -> AgentScreenActivity {
    detect_agent_screen_activity_at(agent_type, rows, None)
}

/// [`detect_agent_screen_activity`] with the terminal width, for the adapters whose
/// reading depends on it.
pub(super) fn detect_agent_screen_activity_at(
    agent_type: Option<&str>,
    rows: &[String],
    columns: Option<usize>,
) -> AgentScreenActivity {
    SCREEN_CLASSIFY_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    match agent_type {
        Some("claude") => detect_claude_screen_activity(rows),
        Some("codex") => detect_codex_screen_activity(rows),
        Some("agy") => detect_agy_screen_activity(rows),
        Some("grok") => detect_grok_screen_activity(rows),
        Some("pi") => detect_pi_screen_activity(rows),
        Some("opencode") => detect_opencode_screen_activity_at(rows, columns),
        Some("goose") => detect_goose_screen_activity(rows),
        Some("ego") => detect_ego_screen_activity(rows),
        _ => AgentScreenActivity::Unknown,
    }
}

/// Classify the existing screen signal for an MCP submission receipt.
/// Raw-output movement is checked by the caller first; `terminal_output` means
/// the child moved but its agent adapter has no stronger current-state label.
pub(crate) fn agent_submission_ack_kind(state: &AppState, session_id: &str) -> &'static str {
    let agent_type = state
        .session_maps
        .session_states
        .get(session_id)
        .and_then(|session| session.agent_type.clone());
    let activity = state
        .grid
        .vt_log_buffers
        .get(session_id)
        .map(|vt| {
            let vt = vt.lock();
            vt.with_screen_rows(|rows| {
                detect_agent_screen_activity_at(
                    agent_type.as_deref(),
                    rows,
                    Some(vt.grid_columns()),
                )
            })
        })
        .unwrap_or(AgentScreenActivity::Unknown);
    match activity {
        AgentScreenActivity::Working => "working_screen",
        AgentScreenActivity::Ready => "ready_screen",
        AgentScreenActivity::Interrupted => "interrupted_screen",
        AgentScreenActivity::Unknown => "terminal_output",
    }
}

/// Agents listed here recover to idle from the screen. An agent that is MISSING here and
/// whose foreground command is long-lived stays busy for the whole process, because OSC 133
/// marks that command busy once and nothing else ever clears it (#523-1df4, #534-e30c,
/// #535-d4f5).
///
/// DEFERRED (2026-08-02, narrowed 2026-09-07) — amp, cursor and droid were audited for
/// the same failure while fixing opencode and could NOT be verified: none of those three
/// binaries is installed on this machine, and an adapter written from documentation
/// instead of a live capture is how grok first shipped green tests over a UI that stayed
/// stuck BUSY. Give each one an adapter only after capturing its real screens.
/// **goose left this list on 2026-09-07** — it was installed,
/// captured live at 1.49.0, and now has `detect_goose_screen_activity`.
///
/// **The remaining three cannot be excused instead of adapted, and that is proved rather
/// than assumed.** An agent needs no entry here only if something else returns it to idle:
/// either a protocol signal, or a foreground command short-lived enough that OSC 133
/// clears on its own. Checked 2026-09-07, both routes are shut for all three:
/// `HOOK_SUPPORT` in `src/agents.ts` is `false` for amp, cursor and droid, so no explicit
/// Stop ever sets `idle_confirmed`; and each launches as a long-lived interactive process
/// (`amp "{prompt}"`, `cursor-agent`, `droid`), which is exactly the shape the paragraph
/// above describes as latching busy forever. `pi` is the contrast that proves the rule —
/// also `HOOK_SUPPORT: false`, and it is in the list precisely because a screen adapter is
/// the only thing that can idle it. So the three need captures from installed binaries; no
/// amount of static analysis substitutes for that.
pub(crate) fn has_ready_screen_adapter(agent_type: Option<&str>) -> bool {
    matches!(
        agent_type,
        Some("claude" | "codex" | "agy" | "grok" | "pi" | "opencode" | "goose" | "ego")
    )
}

/// Script interpreters that execute an agent CLI in their own process image.
/// For these the executable path names the interpreter, not the tool the user
/// launched, so the real identity has to come from argv[0]. Windows exposes no
/// argv in its process snapshot, so only the macOS and Linux arms use this.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn is_script_interpreter(name: &str) -> bool {
    matches!(
        name,
        "node" | "bun" | "deno" | "python" | "python3" | "ruby" | "perl"
    )
}

/// The agent named by a process's `argv[0]`, when it names one. Used only when the
/// executable path is unreadable (unlinked image, sandbox denial), where the kernel name
/// alone may be truncated or a version number.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn agent_from_argv0(pid: u32) -> Option<String> {
    let argv0 = crate::process_env::read_process_argv0(pid)?;
    classify_agent_name_or_path(&argv0).map(str::to_string)
}

/// Look up the process name for a given PID using OS-native syscalls.
/// On macOS uses `proc_pidpath` with a current-name fallback for unlinked images;
/// on Linux resolves `/proc/{pid}/exe` with a comm fallback.
/// Returns None if the lookup fails.
#[cfg(target_os = "macos")]
pub(crate) fn process_name_from_pid(pid: u32) -> Option<String> {
    // `proc_pidpath`, shared with the process-tree snapshot. An updater can unlink a live
    // image, and a sandbox can deny the lookup; either makes the path unavailable. Fall back
    // to the current kernel name (`proc_name`) rather than a cached pre-exec agent identity.
    // A non-UTF-8 path is decoded lossily so it still reaches classification instead of
    // silently ending the lookup.
    let path = match tuic_core::process_info::exe(pid) {
        Some(p) => p.to_string_lossy().into_owned(),
        None => {
            let mut buf = [0u8; libc::MAXPATHLEN as usize];
            // SAFETY: proc_name writes at most buf.len() bytes into this stack buffer.
            let ret =
                unsafe { libc::proc_name(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
            if ret <= 0 {
                return None;
            }
            let name = String::from_utf8_lossy(&buf[..ret as usize]).into_owned();
            // The kernel name is short and can be a version number (a native Claude install
            // runs a numeric executable), so it cannot always name the agent. argv[0] keeps
            // the name the user launched; use it only to recognise an agent, never to rename
            // an ordinary process.
            if classify_agent_name_or_path(&name).is_none()
                && let Some(agent) = agent_from_argv0(pid)
            {
                return Some(agent);
            }
            name
        }
    };
    let path = path.as_str();
    if let Some(agent_type) = classify_agent_name_or_path(path) {
        return Some(agent_type.to_string());
    }
    let basename = normalized_process_name(path);
    // An npm-installed agent CLI (pi ships as a node script) reports the node
    // binary here, so classify_agent would never see the tool's own name and the
    // session stayed an unclassified shell — no ready-screen adapter, stuck BUSY.
    // Only interpreters pay the extra syscall; every native binary returns above.
    if is_script_interpreter(basename)
        && let Some(argv0) = crate::process_env::read_process_argv0(pid)
    {
        if let Some(agent_type) = classify_agent_name_or_path(&argv0) {
            return Some(agent_type.to_string());
        }
        return Some(normalized_process_name(&argv0).to_string());
    }
    Some(basename.to_string())
}

#[cfg(target_os = "linux")]
pub(crate) fn process_name_from_pid(pid: u32) -> Option<String> {
    // Native Claude installs a numeric executable; comm alone cannot name it.
    // Keep comm/process-title discovery when readlink is denied or the path
    // describes an interpreter instead of the agent it is hosting.
    if let Some(path) = tuic_core::process_info::exe(pid)
        && let Some(agent) = classify_agent_name_or_path(&path.to_string_lossy())
    {
        return Some(agent.to_string());
    }
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    // Readlink denied and a numeric/version comm: argv[0] may still name the agent.
    if classify_agent_name_or_path(&comm).is_none()
        && let Some(agent) = agent_from_argv0(pid)
    {
        return Some(agent);
    }
    // See the macOS arm: an npm-installed agent CLI reports its interpreter here,
    // so fall back to argv[0] to recover the tool's own name.
    if is_script_interpreter(&comm)
        && let Some(argv0) = crate::process_env::read_process_argv0(pid)
    {
        return Some(normalized_process_name(&argv0).to_string());
    }
    Some(comm)
}

#[cfg(windows)]
pub(crate) fn process_name_from_pid(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32, Process32First, Process32Next, TH32CS_SNAPPROCESS,
    };

    // SAFETY: CreateToolhelp32Snapshot/Process32First/Process32Next are Windows API
    // functions that operate on a process snapshot handle. We zero-initialize the
    // PROCESSENTRY32 struct and set dwSize before use (required by the API). The
    // snapshot handle is closed via CloseHandle before returning. All pointer
    // arguments point to stack-local owned memory with valid lifetimes.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return None;
        }

        let mut entry: PROCESSENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32>() as u32;

        let mut found = None;
        if Process32First(snapshot, &mut entry) != 0 {
            loop {
                if entry.th32ProcessID == pid {
                    // szExeFile is a [i8; 260] (MAX_PATH) null-terminated C string
                    let name_bytes: Vec<u8> = entry
                        .szExeFile
                        .iter()
                        .take_while(|&&b| b != 0)
                        .map(|&b| b as u8)
                        .collect();
                    // Use from_utf8_lossy to handle non-ASCII process names
                    // (e.g. apps with accented characters) instead of silently dropping them
                    let name = String::from_utf8_lossy(&name_bytes);
                    // Strip .exe suffix for consistent matching with classify_agent
                    let name = name.strip_suffix(".exe").unwrap_or(&name).to_string();
                    found = Some(name);
                    break;
                }
                if Process32Next(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }

        CloseHandle(snapshot);
        found
    }
}

static FOREGROUND_PROBE_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Discover and record the foreground agent for desktop and headless consumers.
/// Identity alone never confirms readiness or bypasses the composer guards.
/// Returns the effective foreground detection, not the retained session identity:
/// a shell foreground returns None even while a startup preset remains armed.
pub(crate) fn refresh_session_agent(state: &AppState, session_id: &str) -> Option<String> {
    let (generation, detected, fg_is_shell, input_blocked, fg_name) = {
        let entry = state.session_maps.sessions.get(session_id)?;
        let session = entry.value().lock();
        let generation = FOREGROUND_PROBE_GENERATION.fetch_add(1, Ordering::Relaxed);
        let role = state
            .session_maps
            .session_states
            .get(session_id)
            .map(|s| s.spawn_root_role)
            .unwrap_or_default();
        let root = session._child.process_id();
        #[cfg(not(windows))]
        let foreground = session.master.process_group_leader().map(|pid| pid as u32);
        #[cfg(windows)]
        let foreground = root.and_then(deepest_descendant_pid);
        match (role, root, foreground) {
            (crate::state::SpawnRootRole::Shell, Some(root), Some(fg)) => {
                let at_root = fg == root;
                let name = process_name_from_pid(fg);
                // exec replaces the shell's image without changing its PID.
                // Root equality proves shell return only if it is not an agent.
                let detected = name.as_deref().and_then(classify_agent).map(str::to_string);
                let fg_is_shell = at_root && name.is_some() && detected.is_none();
                // DEFERRED (2026-10-03) — retain identity but hold input on a
                // lookup error until the next refresh. A per-PID name cache
                // needs exec-aware invalidation: an unchanged PID can now own
                // a different image, so blindly retaining readiness is unsafe.
                (
                    generation,
                    detected,
                    fg_is_shell,
                    name.is_none(),
                    name.unwrap_or_else(|| "unavailable".into()),
                )
            }
            (crate::state::SpawnRootRole::DirectProgram, Some(root), Some(fg)) => {
                let name = process_name_from_pid(root);
                let detected = name.as_deref().and_then(classify_agent).map(str::to_string);
                (
                    generation,
                    detected,
                    false,
                    fg != root || name.is_none(),
                    name.unwrap_or_else(|| "unavailable".into()),
                )
            }
            _ => {
                tracing::warn!(
                    session_id,
                    "Foreground root role or PID unavailable; unattended agent input is held"
                );
                (generation, None, false, true, "unavailable".into())
            }
        }
    };

    apply_foreground_agent_observation(
        state,
        session_id,
        generation,
        detected,
        fg_is_shell,
        input_blocked,
        fg_name,
    )
}

/// Apply only observations newer than the last committed OS snapshot. Keeping
/// sampling and application separate makes the cross-caller ordering explicit.
pub(super) fn apply_foreground_agent_observation(
    state: &AppState,
    session_id: &str,
    generation: u64,
    detected: Option<String>,
    fg_is_shell: bool,
    input_blocked: bool,
    fg_name: String,
) -> Option<String> {
    // Serialize native receipt retirement with the identity commit, using the
    // reader's lifecycle -> session-map lock order. Release it before grid work.
    let lifecycle = state
        .session_maps
        .silence_states
        .get(session_id)
        .map(|entry| Arc::clone(entry.value()));
    let mut native_owner = lifecycle.as_ref().map(|silence| silence.lock());
    let (effective, identity_changed, blocked_changed) = {
        let mut entry = state.session_maps.session_states.get_mut(session_id)?;
        if generation <= entry.foreground_probe_generation {
            return entry.foreground_probe_result.clone();
        }
        entry.foreground_probe_generation = generation;
        let blocked_changed = entry.foreground_input_blocked != input_blocked;
        entry.foreground_input_blocked = input_blocked;
        // Non-shell helpers do not prove that the agent exited.
        let effective = detected.clone().or_else(|| {
            if fg_is_shell {
                None
            } else {
                entry.agent_type.as_deref().map(str::to_owned)
            }
        });
        entry.foreground_probe_result = effective.clone();
        if detected.is_none()
            && !fg_is_shell
            && effective.is_none()
            && !entry.unknown_foreground_warned
        {
            entry.unknown_foreground_warned = true;
            tracing::warn!(session_id, foreground_process = %fg_name, "Unrecognized non-shell foreground process; if this is an agent, Enter uses the safe gap");
        }
        if let Some(agent) = detected.as_ref() {
            if entry.agent_type.as_deref() != Some(agent.as_str()) {
                entry.agent_type_from_run_config = false;
            }
            entry.agent_foreground_observed = true;
        } else if !fg_is_shell && entry.agent_type_from_run_config && effective.is_some() {
            // Any non-shell carrying a preset counts, including unknown wrappers.
            // direnv/nvm startup helpers may disarm early: fail closed rather than
            // allow unattended submit into the returned shell.
            entry.agent_foreground_observed = true;
        }
        let next = if fg_is_shell {
            if entry.agent_type_from_run_config && !entry.agent_foreground_observed {
                entry.agent_type.as_deref()
            } else {
                entry.agent_type_from_run_config = false;
                None
            }
        } else {
            effective.as_deref()
        };
        let changed = entry.agent_type.as_deref() != next;
        if changed {
            let next: Option<Arc<str>> = next.map(Arc::from);
            // Initial discovery may follow the first native frame. Only a
            // known identity changing retires its delivered native authority.
            if entry.agent_type.is_some()
                && let Some(silence) = native_owner.as_mut()
            {
                silence.native_state = NativeActivity::Unseen;
                silence.hook_turns = false;
            }
            entry.telegram_registration_lifetime = None;
            if next.as_deref() != Some("codex") || entry.agent_type.is_some() {
                entry.codex_binding = None;
            }
            if next.is_none() {
                entry.agent_intent = None;
                entry.current_task = None;
                // Agent-owned state must not outlive the agent: the plain shell
                // would never enter standby or idle-close, and the next agent in
                // this PTY would start red (review #101, #102).
                entry.background_work = false;
                entry.background_probe_turn_epoch = None;
                entry.background_probe_after_generation = None;
                entry.background_probe_satisfied_turn_epoch = None;
                entry.agent_error = false;
                entry.agent_error_transient = false;
                entry.turn_failure = None;
                entry.subagent_running = false;
                entry.declared_question = None;
                entry.last_error = None;
                // A confirmed shell return ends the agent's question lifetime,
                // including confident dialogs that screen absence cannot clear.
                // Queue under the observation lock, through the shared reducer.
                state.emit_pty_event(crate::state::AppEvent::PtyParsed {
                    session_id: session_id.to_string(),
                    parsed: serde_json::json!({
                        "type": "protocol-question-cleared",
                        "source": "agent-exit",
                        "_turn_epoch": entry.turn_epoch,
                    })
                    .into(),
                });
            }
            entry.agent_type = next;
            // Observation needs saved hook settings, not the launch migrations.
            // Never wait on the config writer with lifecycle and session locks held.
            entry.hook_instrumented = entry.agent_type.as_deref().is_some_and(|agent| {
                hook_instrumented_for(&crate::config::read_agents_config(), Some(agent))
            });
        }
        (effective, changed, blocked_changed)
    };
    drop(native_owner);
    if identity_changed && let Some(agent) = effective.as_deref() {
        super::startup_dialog::recover_after_identity(state, session_id, agent);
    }
    // Identity and the blocked foreground are snapshot inputs written off-lane.
    if identity_changed || blocked_changed {
        state.touch_session_inputs(session_id);
    }

    // The screen may already be quiet when the process is discovered. Its
    // cached shell-era verdict is not evidence about the newly known agent.
    // Use the reader's grid -> silence lock order; future chunks share the cache.
    if identity_changed && let Some(vt) = state.grid.vt_log_buffers.get(session_id) {
        let mut vt = vt.lock();
        // Keep the observation pinned while recovering the display so an older
        // shell result cannot reset a newly discovered agent. A newer shell
        // observation must still let the pending shell recovery finish.
        {
            let entry = state.session_maps.session_states.get(session_id)?;
            if entry.foreground_probe_generation != generation
                && (effective.is_some() || entry.agent_type.is_some())
            {
                return entry.foreground_probe_result.clone();
            }
            // The agent that hid the cursor is gone, so its DECTCEM hide no
            // longer has an owner: a main-screen agent that crashed or exited
            // without CSI ?25h would leave the shell prompt cursorless.
            let recovery: &[u8] = if entry.agent_type.is_some() {
                b""
            } else if vt.is_alternate_screen() {
                b"\x1b[?1049l\x1b[?1047l\x1b[?47l\x1b[?25h\x1b[0m"
            } else if !vt.is_cursor_visible() {
                b"\x1b[?25h"
            } else {
                b""
            };
            if !recovery.is_empty() {
                // Display-only recovery: never send these sequences to shell
                // stdin. This must not depend on a mounted desktop terminal.
                vt.force_stop_sync_if_buffered();
                vt.process_local(recovery);
                if let Some(dirty) = state.grid.frame_dirty.get(session_id) {
                    dirty.store(true, Ordering::Relaxed);
                }
            }
        }
        let activity = vt.with_screen_rows(|rows| {
            detect_agent_screen_activity_at(effective.as_deref(), rows, Some(vt.grid_columns()))
        });
        let offset = state
            .session_maps
            .output_buffers
            .get(session_id)
            .map(|buffer| buffer.lock().total_written)
            .unwrap_or(0);
        if let Some(silence) = state.session_maps.silence_states.get(session_id) {
            silence.lock().record_screen_activity(activity, offset);
        }
    }

    effective
}

/// Walk the process tree from `root_pid` and return the deepest descendant PID.
/// On Windows, this finds the "foreground" process in a PTY session by following
/// Normalize a path by resolving `.` and `..` components logically
/// (without requiring the path to exist on disk).
pub(super) fn normalize_path(path: &std::path::Path) -> std::path::PathBuf {
    let mut result = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                result.pop();
            }
            std::path::Component::CurDir => {}
            other => result.push(other),
        }
    }
    result
}

/// PID of a session's deepest foreground process — the agent itself, not the
/// shell that launched it.
///
/// On Unix the process group leader answers it directly; on Windows there is no
/// such notion, so the process tree is walked. Both the Tauri command and the
/// HTTP handler call this rather than keeping a copy of the split.
pub(crate) fn session_leaf_pid(state: &AppState, session_id: &str) -> Option<u32> {
    let entry = state.session_maps.sessions.get(session_id)?;
    let session = entry.value().lock();
    #[cfg(not(windows))]
    {
        let pgid = session.master.process_group_leader()?;
        u32::try_from(pgid).ok()
    }
    #[cfg(windows)]
    {
        deepest_descendant_pid(session._child.process_id()?)
    }
}

#[cfg(windows)]
pub(crate) fn deepest_descendant_pid(root_pid: u32) -> Option<u32> {
    let processes = process_tree_snapshot()?;
    windows_foreground_leaf(
        root_pid,
        processes
            .iter()
            .map(|p| (p.pid, p.parent_pid, p.name.as_str())),
    )
}

#[cfg(any(windows, test))]
pub(crate) fn windows_console_host(program: &str) -> bool {
    let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
    name.eq_ignore_ascii_case("conhost.exe") || name.eq_ignore_ascii_case("OpenConsole.exe")
}

// A console host can be either a sibling or a child of the foreground process.
// The walk stops at an agent: its only child is a tool it runs (a hidden
// console helper, a shell command), never the process to resume.
#[cfg(any(windows, test))]
fn windows_foreground_leaf<'a>(
    root: u32,
    processes: impl Iterator<Item = (u32, u32, &'a str)>,
) -> Option<u32> {
    let mut children = std::collections::HashMap::new();
    let mut agents = std::collections::HashSet::new();
    for (pid, parent, name) in processes {
        if !windows_console_host(name) {
            children
                .entry(parent)
                .and_modify(|only| *only = None)
                .or_insert(Some(pid));
        }
        // Same spelling as `process_name_from_pid` hands to `classify_agent`.
        if classify_agent(name.strip_suffix(".exe").unwrap_or(name)).is_some() {
            agents.insert(pid);
        }
    }
    let mut pid = root;
    // A reused PID can make a parent chain cyclic. Never persist that snapshot.
    for _ in 0..=children.len() {
        if agents.contains(&pid) {
            return Some(pid);
        }
        match children.get(&pid) {
            Some(Some(child)) => pid = *child,
            _ => return Some(pid),
        }
    }
    None
}

#[test]
fn windows_console_helpers_do_not_replace_the_agent() {
    // Synthetic process rows from the reported parent/child cases, not a guest capture.
    let rows = [
        (2, 1, "claude.exe"),
        (3, 1, "CONHOST.EXE"),
        (4, 2, "OpenConsole.exe"),
    ];
    assert_eq!(windows_foreground_leaf(1, rows.into_iter()), Some(2));
    assert_eq!(
        windows_foreground_leaf(1, rows.into_iter().chain([(5, 1, "other.exe")])),
        Some(1)
    );
}

#[test]
fn windows_leaf_stops_at_the_agent_over_its_only_child() {
    // Recorded on the mini x64 guest in interactive session 1, tuic-remote at
    // 5b4a5418f3 (story 3585): Win32_Process rows under tuic-remote PID 5224 while
    // the agent ran one hidden console child (cmd) or one same-console child (pwsh).
    let cmd_hidden_child = [
        (8600, 5224, "conhost.exe"),
        (6444, 5224, "conhost.exe"),
        (6616, 5224, "cmd.exe"),
        (1612, 6616, "claude.exe"),
        (7888, 1612, "PING.EXE"),
        (7772, 7888, "conhost.exe"),
    ];
    assert_eq!(
        windows_foreground_leaf(6616, cmd_hidden_child.into_iter()),
        Some(1612)
    );
    let pwsh_same_console_child = [
        (8600, 5224, "conhost.exe"),
        (10140, 5224, "conhost.exe"),
        (9948, 5224, "pwsh.exe"),
        (9884, 9948, "claude.exe"),
        (9512, 9884, "PING.EXE"),
    ];
    assert_eq!(
        windows_foreground_leaf(9948, pwsh_same_console_child.into_iter()),
        Some(9884)
    );
    // A non-agent command still resolves to its deepest single descendant.
    let shell_command = [(6616, 5224, "cmd.exe"), (7888, 6616, "PING.EXE")];
    assert_eq!(
        windows_foreground_leaf(6616, shell_command.into_iter()),
        Some(7888)
    );
}

/// Map a process name to a known agent type, or None for non-agent processes.
///
/// A versioned basename counts as the tool. grok 1.0.5 installs
/// `~/.grok/bin/grok` as a symlink to `grok-1.0.5`, and `proc_pidpath` resolves
/// the link, so the foreground process reads `grok-1.0.5`. Against an
/// exact-match table that is None: the session gets no `agent_type`, so
/// `has_ready_screen_adapter` is false and the OSC 133 busy bit set once by the
/// long-lived `grok` command is never cleared — the tab stays working for the
/// whole process. An agent that renames its binary per release must not be able
/// to un-detect itself.
pub(crate) fn classify_agent(process_name: &str) -> Option<&'static str> {
    exact_agent_name(process_name).or_else(|| exact_agent_name(strip_version_suffix(process_name)))
}

/// Drop a trailing `-<version>` from an executable basename (`grok-1.0.5` →
/// `grok`). The suffix must start with a digit, so a hyphenated tool name
/// (`cursor-agent`) keeps its own identity.
fn strip_version_suffix(name: &str) -> &str {
    match name.rsplit_once('-') {
        Some((base, suffix)) if suffix.starts_with(|c: char| c.is_ascii_digit()) => base,
        _ => name,
    }
}

fn exact_agent_name(process_name: &str) -> Option<&'static str> {
    match process_name {
        "claude" => Some("claude"),
        // `agy` is a wrapper that execs the `antigravity` binary, so the live
        // process of an agy tab is named `antigravity`.
        "agy" | "antigravity" => Some("agy"),
        "opencode" => Some("opencode"),
        "codex" => Some("codex"),
        "amp" => Some("amp"),
        "cursor-agent" => Some("cursor"),
        "goose" => Some("goose"),
        "grok" => Some("grok"),
        "droid" => Some("droid"),
        "pi" => Some("pi"),
        // The terminal CLI only: the AI Chat ego runs over ACP with no PTY, so no
        // process tree of a terminal session ever reaches this name for it.
        "ego" => Some("ego"),
        _ => None,
    }
}

/// Per-process resource usage for the process manager modal.
#[derive(Clone, Serialize)]
pub(crate) struct ProcessStats {
    pub(crate) session_id: Option<String>,
    pub(crate) name: String,
    pub(crate) pid: u32,
    pub(crate) rss_kb: u64,
    pub(crate) cpu_pct: f32,
}

/// Collect CPU/memory stats for TUIC itself and all PTY child process trees.
pub(crate) fn collect_process_stats(state: &AppState) -> Vec<ProcessStats> {
    let mut pids: Vec<(Option<String>, String, u32)> = Vec::new();

    // TUIC's own process
    let own_pid = std::process::id();
    pids.push((None, "TUICommander".to_string(), own_pid));

    // One process-table query serves every session below.
    let parent_map = process_parent_map();

    // Collect child PIDs from all PTY sessions
    for entry in state.session_maps.sessions.iter() {
        let session_id = entry.key().clone();
        let session = entry.value().lock();
        let display = session
            .display_name
            .clone()
            .unwrap_or_else(|| session_id.chars().take(8).collect());

        #[cfg(not(windows))]
        let child_pid = session.master.process_group_leader().map(|p| p as u32);
        #[cfg(windows)]
        let child_pid = session._child.process_id();
        drop(session);

        if let Some(pid) = child_pid {
            pids.push((Some(session_id.clone()), display.clone(), pid));
            // Walk descendants out of the shared map
            for dpid in parent_map
                .as_ref()
                .map(|map| descendants_from_parent_map(map, pid))
                .unwrap_or_default()
            {
                let name = process_name_from_pid(dpid).unwrap_or_else(|| format!("pid:{dpid}"));
                pids.push((Some(session_id.clone()), name, dpid));
            }
        }
    }

    if pids.is_empty() {
        return vec![];
    }

    let pid_list: Vec<u32> = pids.iter().map(|(_, _, p)| *p).collect();
    let stats_map = query_process_stats(&pid_list);

    pids.into_iter()
        .map(|(sid, name, pid)| {
            let (rss_kb, cpu_pct) = stats_map.get(&pid).copied().unwrap_or((0, 0.0));
            ProcessStats {
                session_id: sid,
                name,
                pid,
                rss_kb,
                cpu_pct,
            }
        })
        .collect()
}

/// Map every live process onto its children, from a SINGLE OS query.
///
/// The process-manager refresh walks one subtree per session. Querying the
/// table inside that loop forked `ps` once per session — N+1 forks per refresh,
/// each one taken while the session lock was held. One shared map serves every
/// root, so the cost no longer scales with the number of sessions.
pub(crate) fn process_parent_map() -> Option<std::collections::HashMap<u32, Vec<u32>>> {
    // Native (`tuic_core::process_info`), not `ps -eo pid,ppid`: sandboxed
    // hosts refuse to exec the setuid `ps`, which emptied the modal there.
    #[cfg(not(windows))]
    {
        tuic_core::process_info::parent_map(&tuic_core::process_info::NativeProcessSource)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap.is_null() {
            return None;
        }
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut parent_map: std::collections::HashMap<u32, Vec<u32>> =
            std::collections::HashMap::new();
        if unsafe { Process32FirstW(snap, &mut entry) } != 0 {
            loop {
                parent_map
                    .entry(entry.th32ParentProcessID)
                    .or_default()
                    .push(entry.th32ProcessID);
                if unsafe { Process32NextW(snap, &mut entry) } == 0 {
                    break;
                }
            }
        }
        let _ = unsafe { CloseHandle(snap) };
        (!parent_map.is_empty()).then_some(parent_map)
    }
}

/// Every transitive descendant of `root`, excluding the root itself.
///
/// `seen` guards the walk: the table comes from the OS, and a self-parented row
/// would otherwise spin forever inside a stats refresh.
pub(crate) fn descendants_from_parent_map(
    parent_map: &std::collections::HashMap<u32, Vec<u32>>,
    root: u32,
) -> Vec<u32> {
    let mut result = Vec::new();
    let mut seen = std::collections::HashSet::from([root]);
    let mut stack = vec![root];
    while let Some(pid) = stack.pop() {
        let Some(children) = parent_map.get(&pid) else {
            continue;
        };
        for &child in children {
            if seen.insert(child) {
                result.push(child);
                stack.push(child);
            }
        }
    }
    result
}

/// Query RSS (KB) and CPU% for a batch of PIDs on Unix, natively.
///
/// CPU% is the process-lifetime average (CPU time over wall time since the
/// process started) — Linux `ps -o %cpu` semantics. A pid whose usage cannot be
/// read (gone, or on macOS owned by another user, e.g. under `sudo`) is absent
/// and reports as 0 KB / 0%.
#[cfg(not(windows))]
pub(super) fn query_process_stats(pids: &[u32]) -> std::collections::HashMap<u32, (u64, f32)> {
    tuic_core::process_info::usage_stats(
        &tuic_core::process_info::NativeProcessSource,
        pids,
        std::time::SystemTime::now(),
    )
}

/// Query RSS (KB) and CPU% for a batch of PIDs on Windows.
#[cfg(windows)]
pub(super) fn query_process_stats(pids: &[u32]) -> std::collections::HashMap<u32, (u64, f32)> {
    let mut map = std::collections::HashMap::new();
    for &pid in pids {
        if let Some((rss, cpu)) = query_single_process_windows(pid) {
            map.insert(pid, (rss, cpu));
        }
    }
    map
}

#[cfg(windows)]
fn query_single_process_windows(pid: u32) -> Option<(u64, f32)> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
    };
    let handle = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut mem_info: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    mem_info.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let ok = unsafe {
        GetProcessMemoryInfo(
            handle,
            &mut mem_info,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    };
    let _ = unsafe { CloseHandle(handle) };
    if ok == 0 {
        return None;
    }
    let rss_kb = mem_info.WorkingSetSize / 1024;
    Some((rss_kb as u64, 0.0))
}
