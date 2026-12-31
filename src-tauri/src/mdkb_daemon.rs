use anyhow::{Result, bail};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::Mutex;

use crate::mdkb_client::{MdkbClient, MdkbPing};
use crate::plugin_exec::installed_copies;

const DAEMON_SPAWN_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// A liveness probe runs on a much shorter leash than a query: it gates the
/// shared `MdkbDaemon` lock, and `wait_for_compatible_daemon` budgets its whole
/// poll loop at `DAEMON_SPAWN_TIMEOUT` — a probe allowed to run to the query
/// deadline would blow that budget on its first iteration.
const PING_TIMEOUT: Duration = Duration::from_secs(2);

/// Every installed copy is asked for its version, so one that hangs must not
/// hold back the others.
const VERSION_TIMEOUT: Duration = Duration::from_secs(2);

/// Ask a candidate daemon whether it is alive and what it is.
///
/// Every caller drops the client when this fails, so a probe cut short by its
/// own deadline can never leave a half-read stream in the cache.
async fn probe(client: &mut MdkbClient) -> Result<MdkbPing> {
    match tokio::time::timeout(PING_TIMEOUT, client.ping_info()).await {
        Ok(ping) => ping,
        Err(_) => bail!("mdkb: ping timed out after {}s", PING_TIMEOUT.as_secs()),
    }
}

/// The daemon that answers on the socket now, with its version.
async fn running_daemon(path: Option<PathBuf>) -> Option<(MdkbClient, MdkbPing)> {
    let mut client = MdkbClient::connect_to(path).await.ok()?;
    let ping = probe(&mut client).await.ok()?;
    ping.pong.then_some((client, ping))
}

/// Ends the connection and returns the program of the daemon behind it.
fn close(client: MdkbClient) -> Option<PathBuf> {
    client.peer_executable()
}

/// The version that `bin --version` prints, without the program name.
async fn version_of(bin: &Path) -> Option<String> {
    let output = tuic_ipc::process::background_tokio_command(bin)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let version = stdout.trim();
    let version = version.strip_prefix("mdkb ").unwrap_or(version);
    (!version.is_empty()).then(|| version.to_string())
}

fn parse_version(version: &str) -> Option<semver::Version> {
    semver::Version::parse(version.split_whitespace().next()?).ok()
}

/// The newest of the installed copies, and how many different ones there are.
/// A copy that does not answer in time is skipped, one without a readable
/// version loses, and equal versions keep the search order.
///
/// The daemon is shared by every program of the user, so the search order alone
/// must not decide: it puts Homebrew before `~/.local/bin`, and an old Homebrew
/// copy would then own the daemon.
async fn newest_copy(copies: Vec<PathBuf>) -> Option<(PathBuf, Option<String>, usize)> {
    let mut seen = std::collections::HashSet::new();
    let mut distinct = Vec::new();
    for path in copies {
        if seen.insert(tuic_ipc::paths::canonical_path(&path).unwrap_or_else(|_| path.clone())) {
            match tokio::time::timeout(VERSION_TIMEOUT, version_of(&path)).await {
                Ok(version) => distinct.push((path, version)),
                Err(_) => tracing::warn!(
                    source = "mdkb",
                    path = %path.display(),
                    "mdkb copy skipped: no version within {}s",
                    VERSION_TIMEOUT.as_secs()
                ),
            }
        }
    }
    let count = distinct.len();
    // `max_by` keeps the last of equal items, hence the reversed order.
    distinct
        .into_iter()
        .rev()
        .max_by(|(_, a), (_, b)| {
            let (a, b) = (
                a.as_deref().and_then(parse_version),
                b.as_deref().and_then(parse_version),
            );
            match (&a, &b) {
                (Some(a), Some(b)) => a.cmp_precedence(b),
                _ => a.is_some().cmp(&b.is_some()),
            }
        })
        .map(|(path, version)| (path, version, count))
}

pub struct MdkbDaemon {
    client: Option<MdkbClient>,
    binary_path: Option<PathBuf>,
    cached_version: Option<String>,
    /// False in a named instance (`make agent-test`) and in tests: the daemon
    /// belongs to the real user profile, so they use it as it is.
    may_restart: bool,
    /// Lists the installed copies. Tests replace it, so that a failing test can
    /// never reach the real mdkb and restart the daemon of the user.
    find_copies: Box<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
    socket_path: Box<dyn Fn() -> Option<PathBuf> + Send + Sync>,
}

impl MdkbDaemon {
    /// Runs no program: the app state is built with it, and an installed copy
    /// that hangs must not stop the app start. The first use selects a copy.
    pub fn new() -> Self {
        Self {
            client: None,
            binary_path: None,
            cached_version: None,
            may_restart: !cfg!(test) && crate::app_instance::current_app_instance().is_default(),
            find_copies: Box::new(|| installed_copies("mdkb")),
            socket_path: Box::new(MdkbClient::socket_path),
        }
    }

    /// Take the newest installed copy. Without any copy the last known path
    /// stays.
    async fn select_binary(&mut self) {
        let copies = (self.find_copies)();
        let Some((path, version, count)) = newest_copy(copies).await else {
            return;
        };
        tracing::info!(
            source = "mdkb",
            path = %path.display(),
            version = version.as_deref().unwrap_or("unknown"),
            reason = if count > 1 { "newest installed copy" } else { "only installed copy" },
            copies = count,
            "mdkb program selected"
        );
        self.binary_path = Some(path);
        self.cached_version = version;
    }

    /// Look for mdkb when no copy is selected yet or the selected file is gone,
    /// for example after `brew uninstall` while another copy is installed.
    pub async fn refresh_missing_binary(&mut self) {
        if !self.is_available() {
            self.select_binary().await;
        }
    }

    pub fn is_available(&self) -> bool {
        self.binary_path.as_ref().is_some_and(|p| p.exists())
    }

    pub fn is_connected(&self) -> bool {
        self.client.is_some()
    }

    pub fn binary_path(&self) -> Option<&std::path::Path> {
        self.binary_path.as_deref()
    }

    pub fn version(&self) -> Option<String> {
        self.cached_version.clone()
    }

    /// Take a live, compatible client *out* of the cache.
    ///
    /// Owned, not `&mut` borrowed out of the shared lock's guard: the borrow is
    /// what used to keep the mutex alive for the whole RPC. The caller runs its
    /// query with the lock dropped and hands the client back with
    /// `release_client`.
    pub async fn acquire_client(&mut self) -> Result<MdkbClient> {
        self.refresh_missing_binary().await;

        if let Some(mut client) = self.client.take()
            && let Ok(ping) = probe(&mut client).await
            && self.accepts(&ping)
        {
            return Ok(client);
        }

        // The connection to a refused daemon closes here, before a restart.
        let refused = match running_daemon((self.socket_path)()).await {
            Some((client, ping)) if self.accepts(&ping) => return Ok(client),
            running => running.is_some(),
        };
        if refused {
            // The selection can be hours old: never replace a daemon on the
            // word of a copy that was changed or removed since. Then ask the
            // daemon again, because another program can have replaced it.
            self.select_binary().await;
            if let Some((client, ping)) = running_daemon((self.socket_path)()).await {
                if self.accepts(&ping) {
                    return Ok(client);
                }
                return self.replace_daemon(client, ping).await;
            }
        }

        self.spawn_daemon()?;
        let (client, _) = self.wait_for_compatible_daemon().await?;
        Ok(client)
    }

    /// Restart an older daemon with the selected copy, and log both sides.
    async fn replace_daemon(&self, old: MdkbClient, ping: MdkbPing) -> Result<MdkbClient> {
        let shown = |path: Option<PathBuf>| {
            path.map_or_else(|| "unknown".to_string(), |p| p.display().to_string())
        };
        let old_path = shown(close(old));
        let old_version = ping.version.as_deref().unwrap_or("unknown");
        let new_path = shown(self.binary_path.clone());
        tracing::info!(
            source = "mdkb",
            old_version,
            old_path,
            new_version = self.cached_version.as_deref().unwrap_or("unknown"),
            new_path,
            "Restarting the older mdkb daemon"
        );
        let restarted = match self.restart_daemon().await {
            Ok(()) => self.wait_for_compatible_daemon().await,
            Err(e) => Err(e),
        };
        match restarted {
            Ok((client, now)) => {
                let new_path = shown(client.peer_executable());
                tracing::info!(
                    source = "mdkb",
                    old_version,
                    old_path,
                    new_version = now.version.as_deref().unwrap_or("unknown"),
                    new_path,
                    "mdkb daemon restarted"
                );
                Ok(client)
            }
            Err(e) => {
                tracing::warn!(
                    source = "mdkb",
                    old_version,
                    old_path,
                    new_path,
                    "mdkb daemon restart failed: {e}"
                );
                Err(e)
            }
        }
    }

    /// Put a client back so the next query reuses the connection.
    ///
    /// Unconditional, including after a failed query. A client abandoned
    /// mid-exchange refuses every later call outright, so the next
    /// `acquire_client` probe discards it and reconnects — caching it costs one
    /// cheap, non-blocking probe, whereas dropping it here would turn every
    /// later query into a fresh connect.
    ///
    /// Concurrent callers each get their own connection — the second one finds
    /// an empty cache and dials again — so the last release wins and the other
    /// connection closes. Queries no longer queue behind each other, and the
    /// cache stays a one-slot reuse hint, not a pool.
    pub fn release_client(&mut self, client: MdkbClient) {
        self.client = Some(client);
    }

    pub async fn ensure_running(&mut self) -> Result<&mut MdkbClient> {
        let client = self.acquire_client().await?;
        Ok(self.client.insert(client))
    }

    /// Whether to use the running daemon as it is.
    fn accepts(&self, ping: &MdkbPing) -> bool {
        ping.pong && (!self.may_restart || self.is_compatible(ping))
    }

    /// Only a daemon older than the installed copy is incompatible. A newer one
    /// was started by another program from a newer copy. A daemon that reports
    /// no version predates the version field; versions that cannot be compared
    /// are no reason to replace a daemon that answers.
    fn is_compatible(&self, ping: &MdkbPing) -> bool {
        if !ping.pong {
            return false;
        }
        let Some(installed) = self.cached_version.as_deref() else {
            return true;
        };
        let Some(running) = ping.version.as_deref() else {
            return false;
        };
        match (parse_version(running), parse_version(installed)) {
            (Some(running), Some(installed)) => {
                running.cmp_precedence(&installed) != Ordering::Less
            }
            _ => true,
        }
    }

    /// Not `async`: `--detach` means we spawn and walk away, and
    /// `tokio::process::Command::spawn` is itself synchronous.
    fn spawn_daemon(&self) -> Result<()> {
        let bin = self
            .binary_path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("mdkb binary not found on PATH"))?;

        tuic_ipc::process::background_tokio_command(bin)
            .args(["serve", "--daemon", "--detach"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;

        Ok(())
    }

    async fn restart_daemon(&self) -> Result<()> {
        let bin = self
            .binary_path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("mdkb binary not found on PATH"))?;

        let status = tuic_ipc::process::background_tokio_command(bin)
            .args(["daemon", "restart"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await?;
        if !status.success() {
            bail!("mdkb daemon restart failed with status {status}");
        }
        Ok(())
    }

    async fn wait_for_compatible_daemon(&self) -> Result<(MdkbClient, MdkbPing)> {
        let deadline = tokio::time::Instant::now() + DAEMON_SPAWN_TIMEOUT;

        while tokio::time::Instant::now() < deadline {
            if let Some((client, ping)) = running_daemon((self.socket_path)()).await
                && self.accepts(&ping)
            {
                return Ok((client, ping));
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }

        bail!(
            "mdkb daemon did not start within {}s",
            DAEMON_SPAWN_TIMEOUT.as_secs()
        );
    }
}

pub type SharedMdkbDaemon = Mutex<MdkbDaemon>;

pub fn create_shared_daemon() -> SharedMdkbDaemon {
    Mutex::new(MdkbDaemon::new())
}

/// Run one query against the shared daemon, holding the lock only either side
/// of it.
///
/// The whole point is the gap in the middle: the lock is dropped before `f`
/// runs, so a query stuck on a silent daemon cannot make unrelated callers wait
/// out its deadline. Daemon startup stays exclusive on purpose — two callers
/// must not race two spawns — so a caller can still wait on a cold spawn. What
/// it can no longer wait on is somebody else's RPC.
///
/// `f` takes the client and gives it back, whatever the query did, so the
/// connection returns to the cache on the failure path as well as the happy
/// one.
///
/// `what` names the command for the log line. An absent daemon is routine and
/// logs at debug; a daemon that answered badly is not, and logs at warn.
pub async fn with_client<T, F, Fut>(shared: &SharedMdkbDaemon, what: &str, f: F) -> Option<T>
where
    F: FnOnce(MdkbClient) -> Fut,
    Fut: std::future::Future<Output = (MdkbClient, Result<T>)>,
{
    // Scoped so the guard is gone before `f` runs. Do not flatten this into a
    // single statement: the point of the function is the lock NOT being held
    // across the await below.
    let client = {
        let mut daemon = shared.lock().await;
        match daemon.acquire_client().await {
            Ok(client) => client,
            Err(e) => {
                tracing::debug!("mdkb unavailable: {e}");
                return None;
            }
        }
    };

    let (client, result) = f(client).await;
    shared.lock().await.release_client(client);

    match result {
        Ok(value) => Some(value),
        Err(e) => {
            tracing::warn!("{what} failed: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_without_binary_is_not_available() {
        // In test env, mdkb may or may not be installed
        let daemon = MdkbDaemon {
            client: None,
            binary_path: None,
            cached_version: None,
            may_restart: true,
            find_copies: Box::new(Vec::new),
            socket_path: Box::new(|| None),
        };
        assert!(!daemon.is_available());
    }

    #[test]
    fn new_with_binary_is_available() {
        // Use a path guaranteed to exist
        let daemon = MdkbDaemon {
            client: None,
            binary_path: Some(PathBuf::from(env!("CARGO_MANIFEST_DIR"))),
            cached_version: None,
            may_restart: true,
            find_copies: Box::new(Vec::new),
            socket_path: Box::new(|| None),
        };
        assert!(daemon.is_available());
    }

    #[test]
    fn stale_cached_path_not_available() {
        let daemon = MdkbDaemon {
            client: None,
            binary_path: Some(PathBuf::from("/nonexistent/mdkb")),
            cached_version: None,
            may_restart: true,
            find_copies: Box::new(Vec::new),
            socket_path: Box::new(|| None),
        };
        assert!(!daemon.is_available());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ensure_running_without_binary_uses_existing_daemon() {
        let (path, server) = spawn_probeable_server().await;
        let mut daemon = MdkbDaemon {
            client: None,
            binary_path: None,
            cached_version: None,
            may_restart: true,
            find_copies: Box::new(Vec::new),
            socket_path: Box::new(move || Some(path.clone())),
        };
        let ping = daemon
            .ensure_running()
            .await
            .unwrap()
            .ping_info()
            .await
            .unwrap();
        assert!(ping.pong);
        assert_eq!(ping.version.as_deref(), Some("9.8.7"));
        assert!(daemon.is_connected());

        daemon.client = None;
        server.await.unwrap();
        assert_eq!(
            daemon.ensure_running().await.unwrap_err().to_string(),
            "mdkb binary not found on PATH"
        );
    }

    #[tokio::test]
    async fn spawn_daemon_fails_when_no_binary() {
        let daemon = MdkbDaemon {
            client: None,
            binary_path: None,
            cached_version: None,
            may_restart: true,
            find_copies: Box::new(Vec::new),
            socket_path: Box::new(|| None),
        };
        let err = daemon.spawn_daemon().unwrap_err();
        assert!(err.to_string().contains("not found"));
    }

    #[test]
    fn installed_version_rejects_old_or_unidentified_daemon() {
        let daemon = MdkbDaemon {
            client: None,
            binary_path: Some(PathBuf::from("/tmp/mdkb")),
            cached_version: Some("3.7.11".to_string()),
            may_restart: true,
            find_copies: Box::new(Vec::new),
            socket_path: Box::new(|| None),
        };

        assert!(daemon.is_compatible(&MdkbPing {
            pong: true,
            version: Some("3.7.11".to_string()),
        }));
        assert!(!daemon.is_compatible(&MdkbPing {
            pong: true,
            version: Some("3.7.10".to_string()),
        }));
        assert!(!daemon.is_compatible(&MdkbPing {
            pong: true,
            version: None,
        }));
    }

    /// A fake `mdkb` that prints `version` and records every other call.
    #[cfg(unix)]
    fn fake_mdkb(dir: &Path, version: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        std::fs::create_dir_all(dir).unwrap();
        let bin = dir.join("mdkb");
        let calls = dir.join("calls");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'mdkb {version}'; exit 0; fi\necho \"$@\" >> '{}'\n",
                calls.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }

    /// The daemon answers version 9.8.7. A program with an older installed copy
    /// keeps it, and a named instance keeps it even with a newer copy.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_running_daemon_is_not_replaced_by_an_older_copy_or_a_named_instance() {
        for (installed, may_restart) in [("4.1.0", true), ("99.0.0", false)] {
            let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
            let bin = fake_mdkb(dir.path(), installed);
            let (path, _server) = spawn_probeable_server().await;
            let stream = tokio::net::UnixStream::connect(&path).await.unwrap();
            let mut daemon = MdkbDaemon {
                client: Some(MdkbClient::from_stream(stream, Duration::from_secs(5))),
                binary_path: Some(bin),
                cached_version: Some(installed.to_string()),
                may_restart,
                find_copies: Box::new(Vec::new),
                socket_path: Box::new(|| None),
            };

            let mut client = daemon.acquire_client().await.unwrap();

            let ping = client.ping_info().await.unwrap();
            assert_eq!(ping.version.as_deref(), Some("9.8.7"));
            let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap_or_default();
            assert_eq!(calls, "", "installed {installed}: mdkb must not be run");
        }
    }

    /// The first copy in search order is old (Homebrew), the second is newer.
    /// When the selected file disappears, the next use takes what is left.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_newest_installed_copy_is_selected_whatever_the_search_order() {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let old = fake_mdkb(&dir.path().join("homebrew"), "4.9.0");
        let new = fake_mdkb(&dir.path().join("local"), "4.10.0");
        let installed = [old.clone(), new.clone()];
        let mut daemon = MdkbDaemon {
            client: None,
            binary_path: None,
            cached_version: None,
            may_restart: true,
            find_copies: Box::new(move || {
                installed.iter().filter(|p| p.exists()).cloned().collect()
            }),
            socket_path: Box::new(|| None),
        };

        daemon.refresh_missing_binary().await;
        assert_eq!(daemon.binary_path(), Some(new.as_path()));
        assert_eq!(daemon.version().as_deref(), Some("4.10.0"));

        std::fs::remove_file(&new).unwrap();
        daemon.refresh_missing_binary().await;
        assert_eq!(daemon.binary_path(), Some(old.as_path()));
        assert_eq!(daemon.version().as_deref(), Some("4.9.0"));
    }

    /// A daemon that passes the liveness probe and then stalls on the query.
    /// This is the shape the story is about: alive enough to be cached, silent
    /// once it matters. `stall` never answers; anything else is an RPC error.
    #[cfg(unix)]
    async fn spawn_probeable_server() -> (PathBuf, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = crate::test_support::short_socket_tempdir();
        let sock_path = dir.path().join("probeable.sock");
        let listener = tokio::net::UnixListener::bind(&sock_path).unwrap();
        let path = sock_path.clone();

        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            loop {
                let mut hdr = [0u8; 4];
                if stream.read_exact(&mut hdr).await.is_err() {
                    break;
                }
                let mut body = vec![0u8; u32::from_le_bytes(hdr) as usize];
                if stream.read_exact(&mut body).await.is_err() {
                    break;
                }
                let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let id = req.get("id").cloned().unwrap_or(serde_json::Value::Null);
                let response = match req.get("method").and_then(serde_json::Value::as_str) {
                    Some("ping") => serde_json::json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {"pong": true, "version": "9.8.7"}
                    }),
                    // Read the request, answer nothing, ever.
                    Some("stall") => {
                        std::future::pending::<()>().await;
                        unreachable!()
                    }
                    other => serde_json::json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": {"code": -32601, "message": format!("unknown tool: {other:?}")}
                    }),
                };
                let bytes = serde_json::to_vec(&response).unwrap();
                stream
                    .write_all(&(bytes.len() as u32).to_le_bytes())
                    .await
                    .unwrap();
                stream.write_all(&bytes).await.unwrap();
            }
            drop(dir);
        });

        tokio::time::sleep(Duration::from_millis(10)).await;
        (path, handle)
    }

    /// A shared daemon with no local binary — so nothing can be spawned — whose
    /// cache already holds a client pointed at `path`.
    #[cfg(unix)]
    async fn shared_daemon_on(path: &std::path::Path, deadline: Duration) -> SharedMdkbDaemon {
        let stream = tokio::net::UnixStream::connect(path).await.unwrap();
        Mutex::new(MdkbDaemon {
            client: Some(MdkbClient::from_stream(stream, deadline)),
            binary_path: None,
            cached_version: None,
            may_restart: true,
            find_copies: Box::new(Vec::new),
            socket_path: Box::new(|| None),
        })
    }

    /// A caller stuck in an RPC must not make unrelated callers wait out its
    /// deadline.
    ///
    /// Note the boundary: this is NOT "nothing ever serialises". Daemon startup
    /// is legitimately exclusive — two callers must not race two spawns — so a
    /// second caller can still wait on `wait_for_compatible_daemon`. A cold
    /// spawn wait is not a regression against this test.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_stuck_query_does_not_hold_the_shared_lock() {
        const QUERY_DEADLINE: Duration = Duration::from_secs(2);

        let (path, _server) = spawn_probeable_server().await;
        let shared = shared_daemon_on(&path, QUERY_DEADLINE).await;

        let stuck = with_client(&shared, "stuck", |mut client| async move {
            let result = client.call("stall", serde_json::json!({})).await;
            (client, result)
        });

        let unrelated = async {
            // Long enough for the stuck caller to clear `acquire_client` and be
            // sitting in its RPC, short enough to stay well inside its deadline.
            tokio::time::sleep(Duration::from_millis(150)).await;
            let started = tokio::time::Instant::now();
            let _guard = shared.lock().await;
            let waited = started.elapsed();
            assert!(
                waited < Duration::from_millis(300),
                "unrelated caller waited {waited:?} on someone else's RPC"
            );
        };

        let (stuck_result, ()) = tokio::join!(stuck, unrelated);
        assert!(stuck_result.is_none(), "the stuck query must give up");
    }

    /// A query that fails must still hand the connection back, or every later
    /// query silently degrades into a reconnect — one regression traded for
    /// another.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_query_hands_the_connection_back() {
        let (path, _server) = spawn_probeable_server().await;
        let shared = shared_daemon_on(&path, Duration::from_secs(5)).await;

        let out = with_client(&shared, "failing", |mut client| async move {
            let result = client.call("no_such_method", serde_json::json!({})).await;
            (client, result)
        })
        .await;

        assert!(out.is_none(), "an RPC error must not read as a result");
        assert!(
            shared.lock().await.is_connected(),
            "the client must go back in the cache after a failed query"
        );
    }

    /// A silent daemon must not pin the shared lock for a query deadline.
    /// The client is handed a deliberately long query deadline: only the
    /// probe's own leash can make this return.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_liveness_probe_gives_up_long_before_a_query_would() {
        let (path, _server) = crate::mdkb_client::tests::spawn_silent_server().await;
        let stream = tokio::net::UnixStream::connect(&path).await.unwrap();
        let mut client = MdkbClient::from_stream(stream, Duration::from_secs(30));

        let outcome = tokio::time::timeout(PING_TIMEOUT * 2, probe(&mut client)).await;

        let err = outcome
            .expect("a probe gates the shared daemon lock; it must never run to a query deadline")
            .unwrap_err();
        assert!(err.to_string().contains("timed out"), "err: {err}");
    }

    #[test]
    fn daemon_without_local_binary_accepts_any_live_version() {
        let daemon = MdkbDaemon {
            client: None,
            binary_path: None,
            cached_version: None,
            may_restart: true,
            find_copies: Box::new(Vec::new),
            socket_path: Box::new(|| None),
        };
        assert!(daemon.is_compatible(&MdkbPing {
            pong: true,
            version: None,
        }));
    }
}
