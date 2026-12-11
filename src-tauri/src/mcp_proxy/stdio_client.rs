//! Stdio MCP client — connects to an upstream MCP server by spawning a local process.
//!
//! Implements the MCP client side of the stdio transport:
//! newline-delimited JSON-RPC over stdin/stdout.
//!
//! - stderr from the child process goes to the app log (never parsed as protocol).
//! - Respawn is rate-limited to prevent tight loops on crashing servers.
//! - Env vars from the upstream config are merged with the inherited environment,
//!   so PATH and other vars work correctly in release builds launched from Finder.

use crate::mcp_proxy::http_client::{MAX_TOOL_LIST_PAGES, UpstreamToolDef, parse_tools_page};
use serde::Serialize;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{http_client::UpstreamError, registry::ProxyCallError};

use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};

use crate::cli::expand_tilde;

const MIN_RESPAWN_INTERVAL: Duration = Duration::from_secs(5);
const PROTOCOL_VERSION: &str = "2025-11-25";

/// `timeout_secs = 0` means "no timeout" (see `UpstreamMcpServer::timeout_secs`);
/// a year is a deadline no call reaches.
const NO_TIMEOUT: Duration = Duration::from_secs(365 * 24 * 60 * 60);

/// How many trailing stderr lines a failed request quotes.
const STDERR_TAIL_LINES: usize = 8;

/// The longest stderr line kept or logged; the rest of the line is drained.
const MAX_STDERR_LINE_BYTES: usize = 4 * 1024;

/// How many stdout lines the reader may hold ahead of the caller, and how many
/// bytes those lines may weigh in total.
///
/// Nothing drains this queue between calls, so the bound is what keeps an
/// upstream that chatters while idle from growing TUIC's memory without limit.
/// Both limits are needed: a line count alone bounds nothing, because one line
/// can be arbitrarily long.
const MAX_QUEUED_LINES: usize = 256;
const MAX_QUEUED_BYTES: usize = 8 * 1024 * 1024;

/// The longest single line the reader will assemble. A JSON-RPC message this
/// large is not something we can act on, and a child that never sends a newline
/// would otherwise grow one `String` until the process dies.
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Why a read gave up.
enum ReadEnd {
    /// The deadline passed. The queue may still hold lines — being out of time
    /// outranks having something to parse, or an upstream that refills the queue
    /// faster than we drain it would keep the call alive forever.
    Timeout,
    Cancelled,
    /// The child's stdout reached EOF, or the client was torn down.
    Closed,
}

/// Bounded queue between the stdout reader thread and the caller.
///
/// **Lossy on purpose.** Blocking the reader when the queue is full parks the
/// child on its stdout write, and a child that is not reading its stdin can then
/// park *us* in `write_line` — with the request not yet sent, no deadline is
/// armed and neither side can move again. Dropping the oldest line instead keeps
/// the pipe drained. What is dropped is what `rpc` discards anyway: messages
/// that arrived while nothing was waiting for them. A reply lost to a genuine
/// flood surfaces as the timeout the call already has.
struct LineQueue {
    inner: std::sync::Mutex<LineQueueState>,
    ready: std::sync::Condvar,
}

#[derive(Default)]
struct LineQueueState {
    lines: std::collections::VecDeque<String>,
    bytes: usize,
    closed: bool,
    dropped: u64,
}

impl LineQueue {
    fn new() -> Self {
        Self {
            inner: std::sync::Mutex::new(LineQueueState::default()),
            ready: std::sync::Condvar::new(),
        }
    }

    /// Queue one line, evicting the oldest until it fits. Returns false once the
    /// queue is closed, which is the reader thread's signal to stop.
    fn push(&self, line: String) -> bool {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return false;
        }
        // The newest line is always kept, even when it alone exceeds the byte
        // budget: dropping it would lose the reply we are most likely waiting for.
        while !state.lines.is_empty()
            && (state.lines.len() >= MAX_QUEUED_LINES
                || state.bytes + line.len() > MAX_QUEUED_BYTES)
        {
            if let Some(old) = state.lines.pop_front() {
                state.bytes -= old.len();
                state.dropped += 1;
            }
        }
        state.bytes += line.len();
        state.lines.push_back(line);
        drop(state);
        self.ready.notify_one();
        true
    }

    /// Stop the reader and wake anyone waiting.
    fn close(&self) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        drop(state);
        self.ready.notify_all();
    }

    /// How many lines were dropped to keep the queue inside its bounds.
    fn dropped(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).dropped
    }

    fn recv_deadline(
        &self,
        deadline: Instant,
        cancel: Option<&AtomicBool>,
    ) -> Result<String, ReadEnd> {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                return Err(ReadEnd::Cancelled);
            }
            // The deadline is checked before the queue on purpose — see `Timeout`.
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ReadEnd::Timeout);
            }
            if let Some(line) = state.lines.pop_front() {
                state.bytes -= line.len();
                return Ok(line);
            }
            if state.closed {
                return Err(ReadEnd::Closed);
            }
            state = self
                .ready
                .wait_timeout(
                    state,
                    if cancel.is_some() {
                        remaining.min(Duration::from_millis(25))
                    } else {
                        remaining
                    },
                )
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

/// Split `pipe` into lines, keeping at most `cap` bytes of each.
///
/// Lines are assembled with a byte cap rather than through `BufRead::lines`,
/// which grows one `String` until it finds a newline: a child that never sends
/// one is otherwise an out-of-memory kill with no bound in sight. Bytes past the
/// cap are read and discarded, so the pipe keeps draining.
///
/// `on_line` gets the kept bytes of each line and whether the line was longer;
/// it returns false to stop. On EOF or a read error, returns the unterminated
/// rest the same way.
fn read_capped_lines(
    pipe: impl std::io::Read,
    cap: usize,
    stream: &str,
    mut on_line: impl FnMut(Vec<u8>, bool) -> bool,
) -> (Vec<u8>, bool) {
    let mut reader = BufReader::new(pipe);
    let mut line: Vec<u8> = Vec::new();
    let mut overflowed = false;
    loop {
        let (consumed, complete) = {
            let available = match reader.fill_buf() {
                Ok([]) => break, // EOF
                Ok(buf) => buf,
                Err(e) => {
                    tracing::warn!(source = "mcp_proxy", "{stream} read failed: {e}");
                    break;
                }
            };
            let (chunk, complete) = match available.iter().position(|b| *b == b'\n') {
                Some(i) => (&available[..i], true),
                None => (available, false),
            };
            let room = cap - line.len();
            overflowed |= chunk.len() > room;
            line.extend_from_slice(&chunk[..chunk.len().min(room)]);
            (chunk.len() + usize::from(complete), complete)
        };
        reader.consume(consumed);
        if complete && !on_line(std::mem::take(&mut line), std::mem::take(&mut overflowed)) {
            break;
        }
    }
    (line, overflowed)
}

/// Pump the child's stdout into a bounded queue so `read_line` can wait with a
/// deadline. The thread ends on EOF — `shutdown_internal` killing the child, or
/// the child exiting on its own — or when the queue is closed.
fn spawn_stdout_reader(stdout: impl std::io::Read + Send + 'static) -> std::sync::Arc<LineQueue> {
    let queue = std::sync::Arc::new(LineQueue::new());
    let reader_queue = queue.clone();
    std::thread::spawn(move || {
        // An unterminated last line is never a reply: it is dropped.
        read_capped_lines(stdout, MAX_LINE_BYTES, "stdout", |line, overflowed| {
            // The kept head of an over-long line is a line nobody sent.
            if overflowed {
                tracing::warn!(
                    source = "mcp_proxy",
                    "dropped a stdout line over {MAX_LINE_BYTES} bytes"
                );
                return true;
            }
            // Invalid UTF-8 is not something the protocol can recover from.
            let Ok(text) = String::from_utf8(line) else {
                tracing::warn!(
                    source = "mcp_proxy",
                    "stdout line is not valid UTF-8; closing the reader"
                );
                return false;
            };
            reader_queue.push(text)
        });
        reader_queue.close();
    });
    queue
}

/// Log each stderr line of an upstream and keep the last few for error messages.
///
/// Each line is cut at `MAX_STDERR_LINE_BYTES`, so the tail and every log
/// record stay bounded however much a child writes without a newline.
fn forward_stderr(
    stderr: impl std::io::Read + Send + 'static,
    upstream: String,
    tail: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
) {
    std::thread::spawn(move || {
        let mut keep = |line: Vec<u8>, overflowed: bool| {
            let mut line = String::from_utf8_lossy(&line).into_owned();
            if line.trim().is_empty() {
                return true;
            }
            if overflowed {
                line.push_str(" [truncated]");
            }
            tracing::warn!(source = "mcp_proxy", upstream = %upstream, "stderr: {line}");
            let mut tail = tail.lock().unwrap_or_else(|e| e.into_inner());
            if tail.len() == STDERR_TAIL_LINES {
                tail.pop_front();
            }
            tail.push_back(line);
            true
        };
        let (rest, overflowed) =
            read_capped_lines(stderr, MAX_STDERR_LINE_BYTES, "stderr", &mut keep);
        keep(rest, overflowed);
    });
}

/// One line to write to the child's stdin, plus the slot its outcome goes into.
struct WriteJob {
    line: String,
    done: std::sync::mpsc::SyncSender<Result<(), String>>,
}

/// How a write ended when it did not succeed.
#[derive(Debug, PartialEq, Eq)]
enum WriteEnd {
    /// The pipe reported an error.
    Failed(String),
    /// The deadline passed with the write still parked.
    Timeout,
    /// The writer thread is gone.
    WriterGone,
}

/// Pump lines into the child's stdin from a dedicated thread.
///
/// `write_all` on a pipe blocks until the child reads, and a child that stopped
/// reading its stdin never lets it return. The caller is a blocking-pool thread
/// holding this client's mutex, so that one write wedges the whole upstream for
/// the life of the process — and the deadline cannot help, because it only ever
/// covered the reply. Handing the write to a thread makes it interruptible: the
/// caller waits on a channel, and the shutdown that follows a timeout kills the
/// child, which fails the parked write and releases this thread.
fn spawn_stdin_writer(
    mut stdin: impl std::io::Write + Send + 'static,
) -> std::sync::mpsc::SyncSender<WriteJob> {
    // Depth 1: one caller holds `&mut self` and waits for its own outcome, so
    // there is never more than one job outstanding.
    let (tx, rx) = std::sync::mpsc::sync_channel::<WriteJob>(1);
    std::thread::spawn(move || {
        while let Ok(job) = rx.recv() {
            let result = stdin
                .write_all(job.line.as_bytes())
                .and_then(|()| stdin.flush())
                .map_err(|e| e.to_string());
            // The caller may already have given up on this write; its receiver
            // is then gone and there is nobody to tell.
            let _ = job.done.send(result);
        }
        // Dropping `stdin` closes the pipe — the EOF the child waits for.
    });
    tx
}

/// Hand `line` to the writer thread and wait for its outcome until `deadline`.
fn write_through(
    tx: &std::sync::mpsc::SyncSender<WriteJob>,
    line: String,
    deadline: Instant,
) -> Result<(), WriteEnd> {
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
    tx.send(WriteJob {
        line,
        done: done_tx,
    })
    .map_err(|_| WriteEnd::WriterGone)?;
    match done_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(WriteEnd::Failed(e)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(WriteEnd::Timeout),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(WriteEnd::WriterGone),
    }
}

/// Stops a stdio upstream's process tree without the client mutex, which a
/// call in flight holds for its whole deadline (a year when `timeout_secs` is 0).
/// The child runs in its own process group (Unix) or job object (Windows), so
/// the kill also reaches descendants that hold the inherited pipes and would
/// otherwise keep the reader threads blocked (story 3312-ba04).
#[derive(Clone, Default)]
pub(crate) struct StdioStop(std::sync::Arc<std::sync::Mutex<StopState>>);

#[derive(Default)]
struct StopState {
    stopped: bool,
    /// The current child's owned tree.
    tree: Option<crate::process_tree::ProcessTree>,
}

impl StdioStop {
    fn state(&self) -> std::sync::MutexGuard<'_, StopState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Refuse every later spawn, so a call queued behind a disconnect cannot
    /// respawn the upstream.
    pub(crate) fn refuse_spawns(&self) {
        self.state().stopped = true;
    }

    fn is_stopped(&self) -> bool {
        self.state().stopped
    }

    /// Own the tree of a new child. Kills it and returns false when spawns were
    /// refused while it started.
    fn adopt(&self, tree: crate::process_tree::ProcessTree) -> bool {
        let mut state = self.state();
        if state.stopped {
            return false;
        }
        state.tree = Some(tree);
        true
    }

    /// Kill whatever is left of the current tree.
    pub(crate) fn kill_tree(&self) {
        drop(self.state().tree.take());
    }
}

/// Config for a stdio-based upstream MCP server.
#[derive(Debug, Clone)]
pub(crate) struct StdioConfig {
    pub(crate) name: String,
    pub(crate) command: String,
    pub(crate) args: Vec<String>,
    pub(crate) env: std::collections::HashMap<String, String>,
    pub(crate) cwd: Option<String>,
    /// Deadline for one complete request exchange (write plus response).
    pub(crate) timeout: Duration,
}

/// Client for a single upstream MCP server over stdio (spawned process).
pub(crate) struct StdioMcpClient {
    config: StdioConfig,
    /// Running child process (if connected).
    child: Option<std::process::Child>,
    /// Response lines pumped off the child's stdout by a dedicated reader thread.
    /// Reading through a queue instead of straight off the pipe is what makes
    /// the deadline in `read_line` possible: a blocking `BufRead::read_line` on a
    /// mute upstream is uninterruptible, and the caller is a blocking-pool thread
    /// holding this client's mutex. The queue closes when stdout hits EOF.
    stdout_rx: Option<std::sync::Arc<LineQueue>>,
    /// Queue into the writer thread that owns the child's stdin. Writing through
    /// a thread instead of straight into the pipe is what makes the deadline in
    /// `write_line` possible — see `spawn_stdin_writer`. Dropping this sender is
    /// what closes stdin, one hop later than dropping the handle itself.
    stdin_tx: Option<std::sync::mpsc::SyncSender<WriteJob>>,
    /// When was the last spawn attempted (for rate limiting).
    last_spawn: Option<Instant>,
    /// Consecutive failed health RPCs, never ordinary tool-call failures.
    failed_health_probes: u8,
    /// JSON-RPC request counter.
    request_id: u64,
    /// The last lines the current child wrote to stderr, quoted when it dies.
    stderr_tail: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
    /// Kills the current process tree from outside the mutex around this client.
    stop: StdioStop,
}

impl StdioMcpClient {
    /// Create a new stdio MCP client (not yet connected).
    pub(crate) fn new(config: StdioConfig) -> Self {
        Self {
            config,
            child: None,
            stdout_rx: None,
            stdin_tx: None,
            last_spawn: None,
            failed_health_probes: 0,
            request_id: 0,
            stderr_tail: Default::default(),
            stop: StdioStop::default(),
        }
    }

    /// The handle that stops this client's process tree without its mutex.
    pub(crate) fn stop_handle(&self) -> StdioStop {
        self.stop.clone()
    }

    /// Build from an `UpstreamMcpServer` config.
    pub(crate) fn from_upstream_config(
        name: String,
        transport: &crate::mcp_upstream_config::UpstreamTransport,
        timeout_secs: u32,
    ) -> Option<Self> {
        match transport {
            crate::mcp_upstream_config::UpstreamTransport::Stdio {
                command,
                args,
                env,
                cwd,
            } => Some(Self::new(StdioConfig {
                name,
                command: command.clone(),
                args: args.clone(),
                env: env.clone(),
                cwd: cwd.clone(),
                timeout: match timeout_secs {
                    0 => NO_TIMEOUT,
                    secs => Duration::from_secs(secs as u64),
                },
            })),
            crate::mcp_upstream_config::UpstreamTransport::Http { .. } => None,
        }
    }

    /// Spawn the process and perform the MCP initialize handshake.
    /// Returns the tool definitions exposed by the server.
    pub(crate) fn spawn_and_initialize(&mut self) -> Result<Vec<UpstreamToolDef>, String> {
        // Rate limit: don't spawn more than once every MIN_RESPAWN_INTERVAL
        if let Some(last) = self.last_spawn {
            let elapsed = last.elapsed();
            if elapsed < MIN_RESPAWN_INTERVAL {
                return Err(format!(
                    "Upstream '{}' respawning too fast ({}ms since last spawn, min {}ms)",
                    self.config.name,
                    elapsed.as_millis(),
                    MIN_RESPAWN_INTERVAL.as_millis()
                ));
            }
        }

        if self.stop.is_stopped() {
            return Err(format!("Upstream '{}' was disconnected", self.config.name));
        }

        // Tear down any previous process
        self.shutdown_internal();

        self.last_spawn = Some(Instant::now());

        // Build the command with a sanitized environment.
        // We clear the parent env to prevent credential leakage (ANTHROPIC_API_KEY,
        // AWS_SECRET_ACCESS_KEY, etc.) to potentially untrusted MCP server processes,
        // then re-add only the variables needed for normal operation.
        let command = expand_tilde(&self.config.command);
        let args: Vec<String> = self.config.args.iter().map(|a| expand_tilde(a)).collect();
        let mut cmd = std::process::Command::new(&command);
        cmd.args(&args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());

        // Pipe stderr on every platform and log it: Windows has no console to inherit
        // (CREATE_NO_WINDOW), and elsewhere an inherited stderr never reaches the app log.
        cmd.stderr(std::process::Stdio::piped());

        crate::cli::apply_no_window(&mut cmd);
        // After `apply_no_window`: on Windows this sets the creation flags too.
        let mut tree = crate::process_tree::ProcessTree::prepare(&mut cmd).map_err(|e| {
            format!(
                "Upstream '{}': failed to prepare the process tree: {e}",
                self.config.name
            )
        })?;

        cmd.env_clear();

        // Re-add safe passthrough variables needed by child processes
        const SAFE_ENV_KEYS: &[&str] = &[
            "HOME", "USER", "LANG", "LC_ALL", "TMPDIR", "TEMP", "TMP", "SHELL", "TERM",
        ];
        for key in SAFE_ENV_KEYS {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }

        // PATH needs augmentation: Tauri GUI processes launched from Finder/Dock
        // inherit a minimal PATH that misses common dev tool locations like
        // Homebrew and ~/.cargo/bin. Upstream MCP binaries (e.g. `mdkb`) fail
        // to spawn as a result. Prepend common dev bin dirs when they exist,
        // then append the inherited PATH.
        let mut path_parts: Vec<std::path::PathBuf> = Vec::new();
        #[cfg(target_os = "macos")]
        let candidate_prefixes: &[&str] = &[
            "/opt/homebrew/bin",
            "/opt/homebrew/sbin",
            "/usr/local/bin",
            "/usr/local/sbin",
        ];
        #[cfg(target_os = "linux")]
        let candidate_prefixes: &[&str] = &["/usr/local/bin", "/usr/local/sbin", "/snap/bin"];
        #[cfg(target_os = "windows")]
        let candidate_prefixes: &[&str] = &[];
        for p in candidate_prefixes {
            let pb = std::path::PathBuf::from(p);
            if pb.is_dir() {
                path_parts.push(pb);
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            for sub in &[".cargo/bin", ".local/bin", ".bun/bin", "bin"] {
                let pb = std::path::PathBuf::from(&home).join(sub);
                if pb.is_dir() {
                    path_parts.push(pb);
                }
            }
        }
        if let Some(inherited) = std::env::var_os("PATH") {
            path_parts.extend(std::env::split_paths(&inherited));
        }
        if let Ok(joined) = std::env::join_paths(&path_parts) {
            cmd.env("PATH", joined);
        }

        // Apply user-configured env overrides on top of the safe set
        for (k, v) in &self.config.env {
            cmd.env(k, v);
        }

        if let Some(ref cwd) = self.config.cwd {
            cmd.current_dir(expand_tilde(cwd));
        }

        let mut child = cmd.spawn().map_err(|e| {
            format!(
                "Upstream '{}': failed to spawn '{}': {e}",
                self.config.name, command
            )
        })?;
        if let Err(e) = tree.assign(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "Upstream '{}': failed to contain the process tree: {e}",
                self.config.name
            ));
        }
        if !self.stop.adopt(tree) {
            let _ = child.wait();
            return Err(format!("Upstream '{}' was disconnected", self.config.name));
        }

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("Upstream '{}': failed to get stdout", self.config.name))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| format!("Upstream '{}': failed to get stdin", self.config.name))?;

        self.stderr_tail = Default::default();
        if let Some(stderr) = child.stderr.take() {
            forward_stderr(stderr, self.config.name.clone(), self.stderr_tail.clone());
        }

        self.stdout_rx = Some(spawn_stdout_reader(stdout));
        self.stdin_tx = Some(spawn_stdin_writer(stdin));
        self.child = Some(child);

        // MCP handshake
        let tools = self.do_initialize()?;
        Ok(tools)
    }

    /// Send the MCP initialize handshake and return tool definitions.
    fn do_initialize(&mut self) -> Result<Vec<UpstreamToolDef>, String> {
        // Send initialize
        self.rpc(
            "initialize",
            &serde_json::json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {
                    "name": "tuicommander",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        )?;

        // Send notifications/initialized (fire-and-forget — no response expected)
        let _ = self.send_notification("notifications/initialized", serde_json::json!({}));

        self.list_tools()
    }

    /// Read every page of `tools/list`. An error reply or a reply without a
    /// `result.tools` array fails the listing: an empty list would be stored and
    /// the upstream marked Ready with no tools.
    fn list_tools(&mut self) -> Result<Vec<UpstreamToolDef>, String> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_TOOL_LIST_PAGES {
            let params = match &cursor {
                Some(cursor) => serde_json::json!({ "cursor": cursor }),
                None => serde_json::json!({}),
            };
            let resp = self.rpc("tools/list", &params)?;
            let (page, next) = parse_tools_page(resp)
                .map_err(|e| format!("Upstream '{}': {e}", self.config.name))?;
            tools.extend(page);
            match next {
                Some(next) if cursor.as_ref() != Some(&next) => cursor = Some(next),
                _ => return Ok(tools),
            }
        }
        tracing::warn!(
            upstream = %self.config.name,
            "tools/list still paginating after {MAX_TOOL_LIST_PAGES} pages; keeping what was read"
        );
        Ok(tools)
    }

    /// Call a tool on the upstream server.
    ///
    /// A child that exited (crash, SIGTERM after a reinstall) is respawned here,
    /// through the same throttle as every other spawn: at most one attempt per
    /// `MIN_RESPAWN_INTERVAL`, and the registry's circuit breaker stops calls
    /// from reaching a crash-looping upstream at all.
    #[cfg(test)]
    pub(crate) fn call_tool(&mut self, tool_name: &str, args: Value) -> Result<Value, String> {
        self.call_tool_with_cancel(tool_name, args, None)
            .map_err(|e| e.to_string())
    }

    pub(crate) fn call_tool_with_cancel(
        &mut self,
        tool_name: &str,
        args: Value,
        cancel: Option<&AtomicBool>,
    ) -> Result<Value, UpstreamError> {
        let stopped = || cancel.is_some_and(|flag| flag.load(Ordering::Acquire));
        if stopped() {
            return Err(maccontrol_cancelled(
                "Request cancelled before dispatch",
                "not_started",
            ));
        }
        if !self.is_alive() {
            self.spawn_and_initialize().map_err(|e| {
                format!(
                    "Upstream '{}' process is not running and could not be restarted: {e}",
                    self.config.name
                )
            })?;
        }
        #[derive(Serialize)]
        struct ToolCall<'a> {
            name: &'a str,
            arguments: &'a Value,
        }
        let mut resp = self.rpc_with_cancel(
            "tools/call",
            &ToolCall {
                name: tool_name,
                arguments: &args,
            },
            cancel,
        )?;
        let result = resp.as_object_mut().and_then(|body| body.remove("result"));
        Ok(result.unwrap_or(resp))
    }

    /// Check if alive and refresh the tool list. Used for health checks.
    pub(crate) fn health_check(&mut self) -> Result<Vec<UpstreamToolDef>, String> {
        if !self.is_alive() {
            // Health probes are the recovery path, not only a liveness report.
            // Keep respawns under the same mutex and rate limit as initial setup.
            return self.spawn_and_initialize();
        }
        match self.list_tools() {
            Ok(tools) => {
                self.failed_health_probes = 0;
                Ok(tools)
            }
            Err(error) => {
                self.failed_health_probes += 1;
                if self.failed_health_probes >= 2 {
                    // A slow tool's reply timeout must not kill its process.
                    // Repeated failed health probes, however, must not keep
                    // reusing a live but unresponsive child forever. The next
                    // probe reinitializes through the existing spawn throttle.
                    tracing::warn!(
                        upstream = %self.config.name,
                        "two consecutive health probes failed; retiring stdio upstream"
                    );
                    self.shutdown_internal();
                }
                Err(error)
            }
        }
    }

    /// Check if the child process is still running.
    pub(crate) fn is_alive(&mut self) -> bool {
        match &mut self.child {
            None => false,
            Some(child) => {
                // try_wait returns None if still running, Some(status) if exited
                match child.try_wait() {
                    Ok(None) => true, // still running
                    Ok(Some(_)) | Err(_) => {
                        // exited or error
                        self.child = None;
                        self.stdin_tx = None;
                        if let Some(queue) = self.stdout_rx.take() {
                            queue.close();
                        }
                        false
                    }
                }
            }
        }
    }

    /// Gracefully shut down the child process.
    /// Closes stdin, waits up to 2s for voluntary exit, then kills; then kills
    /// descendants left in its process tree.
    pub(crate) fn shutdown(&mut self) {
        self.shutdown_internal();
    }

    fn shutdown_internal(&mut self) {
        self.failed_health_probes = 0;
        // Close stdin first — signals EOF to the child
        drop(self.stdin_tx.take());
        if let Some(queue) = self.stdout_rx.take() {
            queue.close();
        }

        if let Some(mut child) = self.child.take() {
            // Wait up to 2s for voluntary exit
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break, // exited voluntarily
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    _ => {
                        // Kill the whole tree while the child still holds its pid.
                        self.stop.kill_tree();
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
        // Descendants that outlived a voluntary exit still hold the pipes.
        self.stop.kill_tree();
    }

    /// Send a JSON-RPC request and read the response, matching by `id`.
    /// Server notifications (messages without an `id` field) are skipped.
    fn rpc(&mut self, method: &str, params: &impl Serialize) -> Result<Value, String> {
        self.rpc_with_cancel(method, params, None)
            .map_err(|e| e.to_string())
    }

    fn rpc_with_cancel(
        &mut self,
        method: &str,
        params: &impl Serialize,
        cancel: Option<&AtomicBool>,
    ) -> Result<Value, UpstreamError> {
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return Err(maccontrol_cancelled(
                "Request cancelled before dispatch",
                "not_started",
            ));
        }
        #[derive(Serialize)]
        struct Request<'a, P> {
            jsonrpc: &'static str,
            id: u64,
            method: &'a str,
            params: &'a P,
        }
        self.request_id += 1;
        let id = self.request_id;
        let body = Request {
            jsonrpc: "2.0",
            id,
            method,
            params,
        };

        // One deadline for the whole exchange — the write and every line read
        // while waiting for the reply — rather than by a message count: counting
        // made a chatty upstream fail a call it had answered correctly, because a
        // backlog it produced while nothing was listening was charged against the
        // budget meant for the reply. It starts before the write because a child
        // that stopped reading its stdin blocks there, not at the reply.
        let deadline = Instant::now() + self.config.timeout;
        self.write_line(&body, deadline)?;

        // Loop until we get a response with matching id — skip notifications
        // and log messages the server may send in between.
        loop {
            let Some(msg) = self.read_line(deadline, cancel)? else {
                let notice = serde_json::json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId": id}});
                let message =
                    match self.write_line(&notice, Instant::now() + Duration::from_secs(1)) {
                        Ok(()) => "Cancellation sent; MacControl effects may already have occurred",
                        Err(_) => "Could not deliver cancellation; MacControl effects are unknown",
                    };
                return Err(maccontrol_cancelled(message, "unknown"));
            };
            match msg.get("id") {
                Some(resp_id) if resp_id.as_u64() == Some(id) => {
                    if let Some(error) = msg.get("error") {
                        return Err(format!(
                            "Upstream '{}' {method} error: {error}",
                            self.config.name
                        )
                        .into());
                    }
                    return Ok(msg);
                }
                Some(_) => {
                    tracing::debug!(
                        upstream = %self.config.name,
                        "Skipping response with mismatched id (expected {id}): {msg}"
                    );
                }
                None => {
                    tracing::debug!(
                        upstream = %self.config.name,
                        "Skipping server notification while waiting for id {id}: {msg}"
                    );
                }
            }
        }
    }

    /// Send a notification (no response expected).
    fn send_notification(&mut self, method: &str, params: Value) -> Result<(), String> {
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        });
        let deadline = Instant::now() + self.config.timeout;
        self.write_line(&body, deadline)
    }

    /// Write a JSON value as a newline-delimited line to stdin, waiting until
    /// `deadline` for the child to take it.
    ///
    /// A write timeout tears the client down: the frame may be partial, and
    /// killing the child unblocks the writer thread still parked on the pipe.
    fn write_line(&mut self, value: &impl Serialize, deadline: Instant) -> Result<(), String> {
        let tx = self
            .stdin_tx
            .clone()
            .ok_or_else(|| format!("Upstream '{}': stdin not available", self.config.name))?;

        let mut line = serde_json::to_string(value).map_err(|e| {
            format!(
                "Upstream '{}': failed to serialize request: {e}",
                self.config.name
            )
        })?;
        line.push('\n');

        match write_through(&tx, line, deadline) {
            Ok(()) => Ok(()),
            Err(WriteEnd::Failed(e)) => Err(format!(
                "Upstream '{}': failed to write to stdin: {e}",
                self.config.name
            )),
            Err(WriteEnd::Timeout) => {
                tracing::warn!(
                    upstream = %self.config.name,
                    "upstream stopped reading its stdin; tearing it down"
                );
                self.shutdown_internal();
                Err(format!(
                    "Upstream '{}': timed out writing the request — the server stopped reading its stdin",
                    self.config.name
                ))
            }
            Err(WriteEnd::WriterGone) => Err(format!(
                "Upstream '{}': stdin writer stopped",
                self.config.name
            )),
        }
    }

    /// Read a newline-delimited JSON response from stdout, waiting until
    /// `deadline` for it.
    ///
    /// A reply timeout ends this request, not the process: a healthy tool may
    /// still be working. `rpc` matches monotonically increasing request ids, so
    /// a late reply is discarded rather than returned as the next call's result.
    /// This does not cancel or retry the action; its external outcome is unknown.
    fn read_line(
        &mut self,
        deadline: Instant,
        cancel: Option<&AtomicBool>,
    ) -> Result<Option<Value>, String> {
        let rx = self
            .stdout_rx
            .as_ref()
            .ok_or_else(|| format!("Upstream '{}': stdout not available", self.config.name))?;

        loop {
            let line = match rx.recv_deadline(deadline, cancel) {
                Ok(line) => line,
                Err(ReadEnd::Cancelled) => return Ok(None),
                Err(ReadEnd::Timeout) => {
                    let dropped = rx.dropped();
                    let message = format!(
                        "Upstream '{}': timed out after {}ms waiting for a response",
                        self.config.name,
                        self.config.timeout.as_millis()
                    );
                    tracing::warn!(
                        source = "mcp_proxy",
                        upstream = %self.config.name,
                        dropped,
                        "{message}"
                    );
                    return Err(message);
                }
                Err(ReadEnd::Closed) => {
                    let message = format!(
                        "Upstream '{}': server closed stdout (process may have crashed){}",
                        self.config.name,
                        self.stderr_summary()
                    );
                    // A child without stdout can never answer again. Retire it now,
                    // so the next call sees it dead and respawns it, instead of
                    // racing the exit and writing into a process that is going away.
                    self.shutdown_internal();
                    return Err(message);
                }
            };

            // A server that prints a banner or a log line on stdout breaks the spec but
            // still answers: skip what is not JSON and keep waiting for the reply.
            match serde_json::from_str(line.trim()) {
                Ok(value) => return Ok(Some(value)),
                Err(e) if line.trim().is_empty() => drop(e),
                Err(e) => tracing::warn!(
                    source = "mcp_proxy",
                    upstream = %self.config.name,
                    "ignoring a non-JSON stdout line: {e} ({:.200})",
                    line.trim()
                ),
            }
        }
    }

    /// The child's last stderr lines, as a suffix for an error message.
    fn stderr_summary(&self) -> String {
        let tail = self.stderr_tail.lock().unwrap_or_else(|e| e.into_inner());
        if tail.is_empty() {
            String::new()
        } else {
            let lines: Vec<&str> = tail.iter().map(String::as_str).collect();
            format!("; stderr: {}", lines.join(" | "))
        }
    }
}

fn maccontrol_cancelled(message: &str, effect: &'static str) -> UpstreamError {
    UpstreamError::Cancelled(ProxyCallError {
        message: message.into(),
        effect,
    })
}

impl Drop for StdioMcpClient {
    fn drop(&mut self) {
        self.shutdown_internal();
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;

    /// The fixture MCP server, beside the test binary that is asking for it.
    ///
    /// `CARGO_BIN_EXE_*` exists for integration tests, and these are unit tests
    /// inside the lib, so the path is derived: a unit-test binary lives in
    /// `<target>/<profile>/deps/` and the package's binaries one level up.
    ///
    /// Cargo builds a package's binaries only when an integration test or a
    /// bench is selected, so plain `cargo test --lib`/`cargo nextest run --lib`
    /// leaves this one unbuilt. The nextest `fixture-bins-unix`/`-windows`
    /// setup scripts (`.config/nextest.toml`) build it once before the run
    /// starts; building it here on demand used to race under nextest, which
    /// runs one process per test (ten nested `cargo build`s hit the same
    /// cargo lock and each waited out its own 120s timeout).
    fn fixture_server() -> PathBuf {
        let mut dir = std::env::current_exe().expect("the test binary's own path");
        dir.pop();
        if dir.file_name().is_some_and(|name| name == "deps") {
            dir.pop();
        }
        let exe = dir.join(format!(
            "tuic-mcp-fixture-server{}",
            std::env::consts::EXE_SUFFIX
        ));
        assert!(
            exe.exists(),
            "{} was not built; it is a [[bin]] of this package",
            exe.display(),
        );
        exe
    }

    /// A config that runs the fixture MCP server in one of its named scenarios.
    ///
    /// This used to write a `#!/bin/sh` script to `$TMPDIR` and run
    /// `sh <script>` — deliberately, so the exec was of a warm system binary
    /// and the never-before-seen file was only *read*, macOS scanning a fresh
    /// executable on its first exec at a measured 0.31s against 0.013s. The
    /// fixture server keeps that property for a different reason: it is one
    /// binary, built once by cargo and exec'd by every test, so only the first
    /// exec in a suite can pay a scan at all. See `shared_post_checkout_hook`
    /// in worktree.rs for the measurements.
    fn make_config_for_scenario(scenario: &str) -> StdioConfig {
        StdioConfig {
            name: "test".to_string(),
            command: fixture_server().to_string_lossy().into_owned(),
            args: vec![scenario.to_string()],
            env: HashMap::new(),
            cwd: None,
            timeout: Duration::from_secs(30),
        }
    }

    #[test]
    fn initialize_offers_legacy_protocol_revision_over_stdio() {
        let config = make_config_for_scenario("protocol-offer-probe");
        let mut client = StdioMcpClient::new(config);

        let tools = client.spawn_and_initialize().unwrap();
        assert_eq!(tools[0].original_name, "legacy");
        client.shutdown();
    }

    #[test]
    fn spawn_and_initialize_returns_tools() {
        let config = make_config_for_scenario("minimal");
        let mut client = StdioMcpClient::new(config);

        let tools = client.spawn_and_initialize().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].original_name, "echo");
        assert!(client.is_alive());

        client.shutdown();
        // After shutdown the process should be dead
        assert!(!client.is_alive());
    }

    #[test]
    fn health_probe_recovers_live_unresponsive_stdio_child() {
        // Catches repeatedly probing the same alive but permanently mute child.
        let mut client = StdioMcpClient::new(make_config_for_scenario("mute-health-probes"));
        client.spawn_and_initialize().expect("handshake");
        let old_pid = client
            .call_tool("probe", serde_json::json!({"mute_probes": u64::MAX}))
            .unwrap();
        client.config.timeout = Duration::from_millis(100);
        assert!(client.health_check().unwrap_err().contains("timed out"));
        assert!(
            client.is_alive(),
            "one failed probe must not retire the child"
        );
        assert!(client.health_check().unwrap_err().contains("timed out"));
        assert!(
            !client.is_alive(),
            "two failed probes must retire the stuck child"
        );

        // Recovery still goes through the existing spawn throttle. Wait out its
        // real interval before asking for a replacement, without forging state.
        std::thread::sleep(Duration::from_secs(5));
        client.config.timeout = Duration::from_secs(30);
        let tools = client
            .health_check()
            .expect("fresh handshake restores tools");
        assert_eq!(tools[0].original_name, "probe");
        let new_pid = client.call_tool("probe", serde_json::json!({})).unwrap();
        assert_ne!(old_pid, new_pid, "recovery must replace the stuck process");
    }

    // Catches a dead stdio upstream answering every later call with "process is
    // not running" until a health tick or an enabled toggle respawned it: the
    // next call after the spawn throttle must respawn the child and be served.
    #[test]
    fn call_tool_respawns_an_exited_child() {
        let mut client = StdioMcpClient::new(make_config_for_scenario("crash-on-call"));
        client.spawn_and_initialize().expect("handshake");
        let old_pid = client.call_tool("probe", serde_json::json!({})).unwrap();
        let crash = client.call_tool("probe", serde_json::json!({"crash": true}));
        assert!(crash.unwrap_err().contains("closed stdout"));

        // Inside the spawn throttle the call is refused, not respawned in a loop.
        let throttled = client
            .call_tool("probe", serde_json::json!({}))
            .unwrap_err();
        assert!(throttled.contains("too fast"), "{throttled}");

        // Wait out the real throttle interval rather than forging its state.
        std::thread::sleep(MIN_RESPAWN_INTERVAL);
        let new_pid = client
            .call_tool("probe", serde_json::json!({}))
            .expect("the call after the throttle must respawn the child");
        assert_ne!(old_pid, new_pid, "the call must be served by a new process");
        client.shutdown();
    }

    #[test]
    fn successful_health_probe_resets_failure_streak() {
        // Catches cumulative rather than consecutive failures killing a healthy child.
        let mut client = StdioMcpClient::new(make_config_for_scenario("mute-health-probes"));
        client.spawn_and_initialize().expect("handshake");
        let original = client.call_tool("probe", serde_json::json!({})).unwrap();
        for _ in 0..3 {
            client.config.timeout = Duration::from_secs(30);
            client
                .call_tool("probe", serde_json::json!({"mute_probes": 1}))
                .unwrap();
            client.config.timeout = Duration::from_millis(100);
            assert!(client.health_check().unwrap_err().contains("timed out"));
            assert!(
                client.is_alive(),
                "isolated probe failure must preserve child"
            );
            client.config.timeout = Duration::from_secs(30);
            assert_eq!(client.health_check().unwrap()[0].original_name, "probe");
            assert_eq!(
                client.call_tool("probe", serde_json::json!({})).unwrap(),
                original
            );
        }
    }

    #[test]
    fn call_tool_returns_result() {
        let config = make_config_for_scenario("minimal");
        let mut client = StdioMcpClient::new(config);
        client.spawn_and_initialize().unwrap();

        let result = client
            .call_tool("echo", serde_json::json!({"message": "hello"}))
            .unwrap();

        assert_eq!(result["content"][0]["text"].as_str().unwrap(), "echoed");
    }

    // Catches dropped, flattened, or stringified arguments and a wrapped result.
    #[test]
    fn call_tool_preserves_nested_arguments_over_stdio() {
        let mut client = StdioMcpClient::new(make_config_for_scenario("nested-arguments"));
        client.spawn_and_initialize().unwrap();
        let arguments = serde_json::json!({
            "payload": {"rows": [null, false, 7, {"text": "caffè\n\"quoted\""}]},
            "empty": []
        });
        let result = client.call_tool("echo", arguments.clone()).unwrap();
        assert_eq!(
            result,
            serde_json::json!({"content": [], "structuredContent": arguments, "isError": false})
        );
    }

    // Catches conflating an explicit null with the legacy missing-result fallback.
    #[test]
    fn call_tool_distinguishes_null_from_missing_result() {
        let mut client = StdioMcpClient::new(make_config_for_scenario("result-compatibility"));
        client.spawn_and_initialize().unwrap();

        let null = client
            .call_tool("probe", serde_json::json!({"reply": "null"}))
            .unwrap();
        assert_eq!(null, Value::Null);

        let missing = client
            .call_tool("probe", serde_json::json!({"reply": "missing"}))
            .unwrap();
        assert_eq!(
            missing,
            serde_json::json!({"jsonrpc": "2.0", "id": client.request_id, "legacy": {"kept": true}})
        );
    }

    #[test]
    fn is_alive_returns_false_before_spawn() {
        let config = StdioConfig {
            name: "test".to_string(),
            command: "echo".to_string(),
            args: vec![],
            env: HashMap::new(),
            cwd: None,
            timeout: Duration::from_secs(30),
        };
        let mut client = StdioMcpClient::new(config);
        assert!(!client.is_alive());
    }

    #[test]
    fn is_alive_returns_false_after_process_exits() {
        // Catches mistaking a delayed child exit for a liveness defect.
        for scenario in ["exit-after-handshake", "delayed-exit-after-handshake"] {
            let config = make_config_for_scenario(scenario);
            let mut client = StdioMcpClient::new(config);
            client.spawn_and_initialize().unwrap();

            // Exit is asynchronous; the bound catches a stuck fixture, not slow scheduling.
            let deadline = Instant::now() + Duration::from_secs(10);
            while client.is_alive() {
                assert!(
                    Instant::now() < deadline,
                    "{scenario}: child did not exit within 10 s after the handshake"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn spawn_fails_for_nonexistent_command() {
        let config = StdioConfig {
            name: "bad".to_string(),
            command: "this_command_does_not_exist_xyz_12345".to_string(),
            args: vec![],
            env: HashMap::new(),
            cwd: None,
            timeout: Duration::from_secs(30),
        };
        let mut client = StdioMcpClient::new(config);
        let result = client.spawn_and_initialize();
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("failed to spawn"));
    }

    #[test]
    fn respawn_rate_limit_blocks_too_fast_respawn() {
        let config = StdioConfig {
            name: "test".to_string(),
            command: "this_command_does_not_exist_xyz_12345".to_string(),
            args: vec![],
            env: HashMap::new(),
            cwd: None,
            timeout: Duration::from_secs(30),
        };
        let mut client = StdioMcpClient::new(config);

        // First spawn attempt (will fail but updates last_spawn)
        // We manually set last_spawn to simulate a recent spawn
        client.last_spawn = Some(Instant::now());

        // Second attempt should be blocked by rate limiter
        let result = client.spawn_and_initialize();
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            err.contains("too fast") || err.contains("min"),
            "Expected rate limit error, got: {err}"
        );
    }

    #[test]
    fn shutdown_is_idempotent() {
        let config = make_config_for_scenario("minimal");
        let mut client = StdioMcpClient::new(config);
        client.spawn_and_initialize().unwrap();

        client.shutdown();
        client.shutdown(); // second call should not panic
        assert!(!client.is_alive());
    }

    #[test]
    fn env_vars_are_passed_to_child() {
        // The `env-tool-name` scenario reads `TUIC_TEST_ENV_VAR` and names its
        // one tool after it, so the tool list is the child's view of its own
        // environment.
        let mut env = HashMap::new();
        env.insert(
            "TUIC_TEST_ENV_VAR".to_string(),
            "hello-from-env".to_string(),
        );

        let config = StdioConfig {
            name: "env-test".to_string(),
            env,
            ..make_config_for_scenario("env-tool-name")
        };

        let mut client = StdioMcpClient::new(config);
        let tools = client.spawn_and_initialize().unwrap();
        assert_eq!(tools[0].original_name, "hello-from-env");
        client.shutdown();
    }

    #[test]
    fn from_upstream_config_returns_some_for_stdio() {
        let transport = crate::mcp_upstream_config::UpstreamTransport::Stdio {
            command: "npx".to_string(),
            args: vec![],
            env: HashMap::new(),
            cwd: None,
        };
        let client = StdioMcpClient::from_upstream_config("test".to_string(), &transport, 30);
        assert!(client.is_some());
    }

    #[test]
    fn from_upstream_config_returns_none_for_http() {
        let transport = crate::mcp_upstream_config::UpstreamTransport::Http {
            url: "http://localhost:8080/mcp".to_string(),
        };
        let client = StdioMcpClient::from_upstream_config("test".to_string(), &transport, 30);
        assert!(client.is_none());
    }

    #[test]
    fn rpc_skips_interleaved_notifications() {
        // Server sends a notification after initialized and before the
        // tools/list response — rpc() must skip it and return the correct response.
        let config = make_config_for_scenario("notify-once");
        let mut client = StdioMcpClient::new(config);
        let tools = client.spawn_and_initialize().unwrap();

        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].original_name, "alpha");
        assert_eq!(tools[1].original_name, "beta");
        client.shutdown();
    }

    /// A mute upstream used to park the calling thread inside `read_line`
    /// forever. The stdio client is held behind a mutex and driven from the
    /// blocking pool, so one such call wedges every other call to that upstream
    /// and never gives the pool thread back.
    #[test]
    fn call_tool_gives_up_on_a_mute_upstream() {
        // Handshake answers; `tools/call` is read and deliberately left unanswered.
        //
        // Three bounds, and only the middle one is what this test is about.
        //
        // `handshake` has to *succeed*: it is setup, not subject. It used to share
        // the 300ms below, and a loaded suite pushed the shell server's
        // initialize/tools-list past it — so the test died in `expect("handshake")`,
        // surfaced as "call_tool never returned", and accused the deadline this
        // test exists to prove works. Give setup room; arm the short deadline only
        // once the upstream is up.
        //
        // `harness` is deliberately larger than the other two combined, so the only
        // way it fires is a call that really never returns — which is what its
        // message claims.
        let handshake = Duration::from_secs(10);
        let give_up = Duration::from_millis(300);
        let harness = Duration::from_secs(30);

        let mut config = make_config_for_scenario("mute-tool-call");
        config.timeout = handshake;

        // Drive the call off-thread so a client with no deadline fails the test
        // instead of hanging it.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut client = StdioMcpClient::new(config);
            client.spawn_and_initialize().expect("handshake");
            client.config.timeout = give_up;
            let result = client.call_tool("hang", serde_json::json!({}));
            let _ = tx.send((result, client.is_alive()));
        });

        let (result, still_alive) = rx
            .recv_timeout(harness)
            .expect("call_tool never returned — no read deadline");
        let err = result.expect_err("a mute upstream must not report success");
        assert!(
            err.contains("timed out"),
            "expected a timeout error, got: {err}"
        );
        assert!(
            still_alive,
            "a fully written request timing out must not kill the upstream"
        );
    }

    #[test]
    fn a_late_reply_does_not_kill_the_child_or_answer_the_next_call() {
        // Catches reply-timeout teardown and returning an abandoned call's result.
        let mut client = StdioMcpClient::new(make_config_for_scenario("delayed-tool-call"));
        client.spawn_and_initialize().expect("handshake");
        client.config.timeout = Duration::from_millis(100);
        let result = client.call_tool(
            "echo",
            serde_json::json!({
                "delay_ms": 500, "message": "late first reply"
            }),
        );
        assert!(result.unwrap_err().contains("timed out"));
        assert!(
            client.is_alive(),
            "reply timeout must preserve a healthy child"
        );
        client.config.timeout = Duration::from_secs(30);
        let result = client
            .call_tool(
                "echo",
                serde_json::json!({
                    "delay_ms": 0, "message": "second reply"
                }),
            )
            .unwrap();
        assert_eq!(result["content"][0]["text"], "second reply");
        let tools = client.health_check().expect("same child remains usable");
        assert_eq!(tools[0].original_name, "echo");
        client.shutdown();
    }

    /// The reply may sit behind any amount of server chatter. Bounding that by
    /// a message count meant a healthy upstream that logs while it works failed
    /// a call it had answered correctly; the wait is bounded by the deadline the
    /// read already had, so the number of skipped messages does not matter.
    #[test]
    fn a_chatty_upstream_still_delivers_its_reply() {
        let config = make_config_for_scenario("chatty");
        let mut client = StdioMcpClient::new(config);
        let tools = client
            .spawn_and_initialize()
            .expect("500 notifications must not cost the upstream its reply");

        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].original_name, "delta");
        client.shutdown();
    }

    /// A stdout that never runs out of lines, reporting how much of it the
    /// reader actually pulled.
    struct EndlessLines {
        pulled: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl EndlessLines {
        /// 64 bytes including the newline, so the counts below are in lines.
        const LINE: &'static [u8] =
            b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\",\"p\":0}\n";
    }

    impl std::io::Read for EndlessLines {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = (buf.len() / Self::LINE.len()) * Self::LINE.len();
            if n == 0 {
                return Ok(0);
            }
            for chunk in buf[..n].chunks_mut(Self::LINE.len()) {
                chunk.copy_from_slice(Self::LINE);
            }
            self.pulled
                .fetch_add(n, std::sync::atomic::Ordering::Relaxed);
            Ok(n)
        }
    }

    /// Nothing drains the reader between calls, so an unbounded queue lets an
    /// upstream that chatters while idle grow TUIC's memory for as long as it
    /// keeps talking. The queue drops instead of growing — and drops instead of
    /// parking, because a parked reader parks the child on its stdout write, and
    /// a child that has stopped reading its stdin can then park TUIC in
    /// `write_line` with no deadline armed yet.
    #[test]
    fn an_idle_upstream_that_never_stops_talking_cannot_grow_the_queue() {
        use std::sync::atomic::Ordering;
        let pulled = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let queue = spawn_stdout_reader(EndlessLines {
            pulled: pulled.clone(),
        });

        std::thread::sleep(Duration::from_millis(200));
        let (lines, bytes, dropped) = {
            let state = queue.inner.lock().unwrap();
            (state.lines.len(), state.bytes, state.dropped)
        };
        let read = pulled.load(Ordering::Relaxed) / EndlessLines::LINE.len();

        assert!(
            read > MAX_QUEUED_LINES,
            "the child must have written more than the queue can hold ({read} lines)"
        );
        assert!(
            lines <= MAX_QUEUED_LINES && bytes <= MAX_QUEUED_BYTES,
            "the queue must stay inside its bounds: {lines} lines / {bytes} bytes"
        );
        assert!(dropped > 0, "what did not fit must be counted as dropped");

        // The reader is still running: it drops, it does not park.
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            pulled.load(Ordering::Relaxed) / EndlessLines::LINE.len() > read,
            "a lossy queue must never stop the reader"
        );
        queue.close();
    }

    /// A pipe whose reader never reads: `write_all` parks and does not return.
    struct NeverAccepted {
        entered: std::sync::Arc<std::sync::atomic::AtomicBool>,
        release: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl std::io::Write for NeverAccepted {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.entered
                .store(true, std::sync::atomic::Ordering::Release);
            while !self.release.load(std::sync::atomic::Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A request larger than the pipe buffer parks in `write_all` until the child
    /// reads it, and a child that stopped reading its stdin never does. The caller
    /// is a blocking-pool thread holding the upstream's mutex, so that one write
    /// used to wedge the upstream for the life of the process — the deadline could
    /// not help, because it was only armed after the write returned.
    #[test]
    fn a_request_to_an_upstream_that_stopped_reading_gives_up_on_the_deadline() {
        let entered = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let release = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tx = spawn_stdin_writer(NeverAccepted {
            entered: entered.clone(),
            release: release.clone(),
        });

        let started = Instant::now();
        let outcome = write_through(
            &tx,
            "{}\n".to_string(),
            started + Duration::from_millis(150),
        );

        assert_eq!(outcome, Err(WriteEnd::Timeout));
        assert!(
            entered.load(std::sync::atomic::Ordering::Acquire),
            "the write must actually have been attempted"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the write must end on its deadline, not when the child feels like reading"
        );

        // Let the parked writer thread finish so the test leaves nothing behind.
        release.store(true, std::sync::atomic::Ordering::Release);
    }

    #[test]
    fn a_write_that_the_child_accepts_reports_success_and_sends_the_exact_bytes() {
        /// Shares the written bytes with the test.
        struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Recorder {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let written = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let tx = spawn_stdin_writer(Recorder(written.clone()));

        let deadline = Instant::now() + Duration::from_secs(5);
        assert_eq!(
            write_through(&tx, "{\"id\":1}\n".to_string(), deadline),
            Ok(())
        );
        assert_eq!(
            write_through(&tx, "{\"id\":2}\n".to_string(), deadline),
            Ok(())
        );
        assert_eq!(
            String::from_utf8(written.lock().unwrap().clone()).unwrap(),
            "{\"id\":1}\n{\"id\":2}\n"
        );
    }

    #[test]
    fn a_write_to_a_broken_pipe_reports_the_failure_rather_than_timing_out() {
        struct Broken;
        impl std::io::Write for Broken {
            fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "gone"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let tx = spawn_stdin_writer(Broken);
        let outcome = write_through(
            &tx,
            "{}\n".to_string(),
            Instant::now() + Duration::from_secs(5),
        );
        assert!(
            matches!(outcome, Err(WriteEnd::Failed(ref e)) if e.contains("gone")),
            "got {outcome:?}"
        );
    }

    /// A child that never writes a newline used to grow one `String` for as long
    /// as it kept writing. The line is capped and discarded whole — the retained
    /// tail of an over-long line is itself a line nobody sent.
    #[test]
    fn a_line_that_never_ends_is_dropped_rather_than_grown() {
        struct NeverANewline {
            pulled: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        }
        impl std::io::Read for NeverANewline {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                buf.fill(b'x');
                self.pulled
                    .fetch_add(buf.len(), std::sync::atomic::Ordering::Relaxed);
                Ok(buf.len())
            }
        }
        let pulled = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let queue = spawn_stdout_reader(NeverANewline {
            pulled: pulled.clone(),
        });

        std::thread::sleep(Duration::from_millis(200));
        let (lines, bytes) = {
            let state = queue.inner.lock().unwrap();
            (state.lines.len(), state.bytes)
        };
        assert!(
            pulled.load(std::sync::atomic::Ordering::Relaxed) > MAX_LINE_BYTES,
            "the child must have written past the cap for this to prove anything"
        );
        assert_eq!(
            (lines, bytes),
            (0, 0),
            "an unterminated line must never reach the queue"
        );
        queue.close();
    }

    /// An upstream that refills the queue faster than TUIC drains it kept a call
    /// alive forever when the read preferred a ready line over the clock: every
    /// wait found something to parse, so the timeout arm was never reached.
    #[test]
    fn a_full_queue_does_not_outrank_the_deadline() {
        let queue = LineQueue::new();
        for i in 0..8 {
            assert!(queue.push(format!("{{\"n\":{i}}}")));
        }
        let deadline = Instant::now();
        assert!(
            matches!(queue.recv_deadline(deadline, None), Err(ReadEnd::Timeout)),
            "being out of time outranks having something to parse"
        );
    }

    #[test]
    fn rpc_skips_multiple_notifications() {
        // Server sends 3 notifications before the tools/list response.
        let config = make_config_for_scenario("notify-thrice");
        let mut client = StdioMcpClient::new(config);
        let tools = client.spawn_and_initialize().unwrap();

        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].original_name, "gamma");
        client.shutdown();
    }

    // Catches: one non-JSON stdout line failing the handshake or the pending call.
    #[test]
    fn a_non_json_stdout_line_does_not_fail_the_request_in_flight() {
        let mut client = StdioMcpClient::new(make_config_for_scenario("banner-on-stdout"));

        let tools = client.spawn_and_initialize().unwrap();
        let result = client.call_tool("echo", serde_json::json!({})).unwrap();

        assert_eq!(tools[0].original_name, "echo");
        assert_eq!(result["content"][0]["text"], "ok");
        client.shutdown();
    }

    // Catches: a JSON-RPC error envelope returned as a successful tool result.
    #[test]
    fn a_json_rpc_error_from_tools_call_is_an_error() {
        let mut client = StdioMcpClient::new(make_config_for_scenario("rpc-errors"));
        client.spawn_and_initialize().unwrap();

        let err = client.call_tool("echo", serde_json::json!({})).unwrap_err();

        assert!(err.contains("tool exploded"), "{err}");
        client.shutdown();
    }

    // Catches: an error reply to tools/list becoming an empty tool list that the registry marks Ready.
    #[test]
    fn an_error_reply_to_tools_list_is_not_an_empty_tool_list() {
        let mut client = StdioMcpClient::new(make_config_for_scenario("rpc-errors"));
        client.spawn_and_initialize().unwrap();

        let err = client.health_check().unwrap_err();

        assert!(err.contains("tools unavailable"), "{err}");
        client.shutdown();
    }

    // Catches: tools/list reading only the first page.
    #[test]
    fn tools_list_follows_next_cursor() {
        let mut client = StdioMcpClient::new(make_config_for_scenario("paginated-tools"));

        let names: Vec<_> = client
            .spawn_and_initialize()
            .unwrap()
            .into_iter()
            .map(|tool| tool.original_name)
            .collect();
        let refreshed: Vec<_> = client
            .health_check()
            .unwrap()
            .into_iter()
            .map(|tool| tool.original_name)
            .collect();

        assert_eq!(names, ["alpha", "beta"]);
        assert_eq!(refreshed, names);
        client.shutdown();
    }

    // Catches: `timeout_secs = 0` ("no timeout") becoming a one-second deadline.
    #[test]
    fn a_zero_timeout_means_no_deadline() {
        let transport = crate::mcp_upstream_config::UpstreamTransport::Stdio {
            command: fixture_server().to_string_lossy().into_owned(),
            args: vec!["delayed-tool-call".to_string()],
            env: HashMap::new(),
            cwd: None,
        };
        let mut client =
            StdioMcpClient::from_upstream_config("slow".to_string(), &transport, 0).unwrap();
        client.spawn_and_initialize().unwrap();

        let result = client
            .call_tool(
                "echo",
                serde_json::json!({"delay_ms": 1500, "message": "slow reply"}),
            )
            .unwrap();

        assert_eq!(result["content"][0]["text"], "slow reply");
        client.shutdown();
    }

    // Catches: child stderr lost on macOS/Linux, leaving a start failure with no cause.
    #[test]
    fn a_child_that_dies_at_start_reports_what_it_wrote_to_stderr() {
        let mut client = StdioMcpClient::new(make_config_for_scenario("stderr-then-exit"));

        let err = client.spawn_and_initialize().unwrap_err();

        assert!(err.contains("fatal: bad config"), "{err}");
    }

    // Catches a line-count cap that bounds nothing (story 3314-fe64): the stderr
    // tail kept each line whole, so a 4 MiB line written without a newline
    // across two calls stayed in memory at full size.
    #[test]
    fn a_stderr_flood_is_truncated_and_the_next_call_still_answers() {
        const RETAINED_BOUND: usize = 64 * 1024;
        let mut client = StdioMcpClient::new(make_config_for_scenario("stderr-flood"));
        client.spawn_and_initialize().unwrap();

        client.call_tool("flood", serde_json::json!({})).unwrap();
        let next = client
            .call_tool("flood", serde_json::json!({"end_line": true}))
            .unwrap();
        assert_eq!(next["content"][0]["text"], "ok");

        // Setup bound: the stderr thread publishes the line after the reply.
        let deadline = Instant::now() + Duration::from_secs(10);
        while client.stderr_tail.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let retained: usize = client
            .stderr_tail
            .lock()
            .unwrap()
            .iter()
            .map(String::len)
            .sum();
        assert!(retained > 0, "the flood line must reach the tail");
        assert!(
            retained <= RETAINED_BOUND,
            "the stderr tail retained {retained} bytes"
        );
        client.shutdown();
    }
}
