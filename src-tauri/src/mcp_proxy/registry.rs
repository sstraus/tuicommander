//! Upstream MCP registry — central hub that manages upstream connections,
//! aggregates their tools with namespace prefixes, and routes tool calls.
//!
//! # Architecture
//!
//! Each upstream server is tracked as an `UpstreamEntry` inside a `DashMap`.
//! The registry is stored in `AppState` as `Arc<UpstreamRegistry>` so it can be
//! shared across the HTTP handler layer and background tasks.
//!
//! # Tool namespace
//!
//! Tools are exposed with the prefix `{upstream_name}__{tool_name}`. Clients
//! call `aggregated_tools()` to get the full merged list, and `proxy_tool_call()`
//! to route a prefixed call to the correct upstream.
//!
//! # Circuit breaker (per upstream)
//!
//! - 3 consecutive failures → circuit opens (backoff starts at 1s, capped at 60s)
//! - Exhausted retries mark the entry `Failed` with a 10-minute recovery backoff.
//! - Background task runs `health_check` every 60s on every Ready upstream.

use crate::mcp_proxy::http_client::{HttpMcpClient, UpstreamError, UpstreamToolDef};
use crate::mcp_proxy::stdio_client::{StdioMcpClient, StdioStop};
use crate::mcp_upstream_config::{FilterMode, UpstreamMcpServer, UpstreamTransport};
use dashmap::DashMap;
use serde_json::Value;
use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
// tokio::sync::RwLock used inline for UpstreamClient::Http

// ---------------------------------------------------------------------------
// Circuit breaker constants
// ---------------------------------------------------------------------------

/// Consecutive failures before the circuit opens.
const CB_THRESHOLD: u32 = 3;
/// Initial backoff when the circuit opens (1 second).
const CB_BASE_MS: f64 = 1_000.0;
/// Maximum backoff cap (60 seconds).
const CB_MAX_MS: f64 = 60_000.0;
/// After this many total retries from CircuitOpen, mark the entry Failed.
const CB_MAX_RETRIES: u32 = 10;
/// Backoff armed once an upstream is exhausted (`Failed`). Recovery after
/// sleep/wake still happens, but an upstream that has already burned
/// `CB_MAX_RETRIES` must not be re-probed as often as a healthy one — which is
/// what happened while `Failed` was the only status with no backoff at all.
const CB_FAILED_MS: f64 = 600_000.0;

/// Background health check interval.
const HEALTH_CHECK_INTERVAL: Duration = Duration::from_secs(60);

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

pub(crate) type MacControlCancel = Arc<std::sync::atomic::AtomicBool>;

tokio::task_local! {
    pub(crate) static MACCONTROL_CANCEL: Option<MacControlCancel>;
}

/// Dispatch failures retain whether a tool could have started; prose is not an effect contract.
#[derive(Debug, Clone)]
pub(crate) struct ProxyCallError {
    pub(crate) message: String,
    pub(crate) effect: &'static str,
}

impl From<String> for ProxyCallError {
    fn from(message: String) -> Self {
        Self {
            message,
            effect: "not_started",
        }
    }
}

/// Lifecycle status of a single upstream connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UpstreamStatus {
    /// Initial state while `initialize()` is in progress.
    Connecting,
    /// Handshake complete — tools are available.
    Ready,
    /// Circuit breaker has opened due to failures; will retry after backoff.
    CircuitOpen,
    /// Disabled by the user in config (`enabled: false`).
    Disabled,
    /// Permanently failed after `CB_MAX_RETRIES` consecutive circuit re-opens.
    Failed,
    /// Upstream returned a 401/challenge; we have flagged it as needing auth
    /// and are waiting for the user to click "Authorize". Tool calls are
    /// rejected with -32001 until a user-initiated OAuth flow succeeds.
    ///
    /// Distinct from `Authenticating` so the UI can tell apart
    /// "auto-detected, waiting for consent" from "user clicked Authorize,
    /// flow in progress" and render the right button.
    NeedsAuth,
    /// OAuth flow in progress — tool calls are rejected with -32001.
    Authenticating,
}

impl UpstreamStatus {
    /// Whether the upstream's tools stay in the merged `tools/list`.
    ///
    /// `CircuitOpen` is a transient health flap that heals within minutes. Hiding
    /// the tools for it would make every MCP client see its server vanish and
    /// return (a `tools/list_changed` each way), and an agent reading that notice
    /// asks the user to reconnect TUIC. The tools stay listed; a call during the
    /// open circuit answers "temporarily unavailable, retry".
    fn lists_tools(&self) -> bool {
        matches!(self, UpstreamStatus::Ready | UpstreamStatus::CircuitOpen)
    }
}

/// Internal state protected by a single mutex to avoid race conditions
/// between failure_count, retry_count, and open_until writes.
struct CircuitBreakerState {
    failure_count: u32,
    retry_count: u32,
    open_until: Option<Instant>,
}

/// Per-upstream circuit breaker.
struct CircuitBreaker {
    state: parking_lot::Mutex<CircuitBreakerState>,
}

impl CircuitBreaker {
    fn new() -> Self {
        Self {
            state: parking_lot::Mutex::new(CircuitBreakerState {
                failure_count: 0,
                retry_count: 0,
                open_until: None,
            }),
        }
    }

    /// Returns `true` if the circuit is currently open (backoff active).
    fn is_open(&self) -> bool {
        self.state
            .lock()
            .open_until
            .map(|until| Instant::now() < until)
            .unwrap_or(false)
    }

    /// Record success — resets failure count and closes the circuit.
    fn record_success(&self) {
        let mut s = self.state.lock();
        s.failure_count = 0;
        s.retry_count = 0;
        s.open_until = None;
    }

    /// Record failure. Returns `true` if we have hit `CB_MAX_RETRIES`.
    fn record_failure(&self) -> bool {
        let mut s = self.state.lock();
        s.failure_count += 1;
        if s.failure_count >= CB_THRESHOLD {
            s.retry_count += 1;
            if s.retry_count > CB_MAX_RETRIES {
                // Arm the Failed backoff on the way out. Returning without touching
                // `open_until` left the last CircuitOpen window to expire and never
                // be replaced, so the health checker probed a hopeless upstream on
                // every tick forever.
                s.open_until = Some(Instant::now() + Duration::from_millis(CB_FAILED_MS as u64));
                s.failure_count = 0;
                return true; // caller should transition to Failed
            }
            // Backoff based on retry_count (circuit re-opens), not cumulative failures.
            // Reset failure_count so the next half-open window gets CB_THRESHOLD
            // fresh attempts before re-opening.
            let delay_ms =
                (CB_BASE_MS * 2_f64.powf(s.retry_count.saturating_sub(1) as f64)).min(CB_MAX_MS);
            s.open_until = Some(Instant::now() + Duration::from_millis(delay_ms as u64));
            s.failure_count = 0;
        }
        false
    }

    /// A failed recovery probe of a `Failed` upstream: it stays exhausted and
    /// waits out another Failed backoff. Only a successful probe resets it.
    fn record_failed_recovery(&self) {
        let mut s = self.state.lock();
        s.failure_count = 0;
        s.open_until = Some(Instant::now() + Duration::from_millis(CB_FAILED_MS as u64));
    }
}

/// Per-upstream call metrics (lock-free counters).
pub(crate) struct UpstreamMetrics {
    pub(crate) call_count: AtomicU32,
    pub(crate) error_count: AtomicU32,
    /// Last observed round-trip latency in milliseconds (0 = never called).
    pub(crate) last_latency_ms: AtomicU32,
}

impl UpstreamMetrics {
    fn new() -> Self {
        Self {
            call_count: AtomicU32::new(0),
            error_count: AtomicU32::new(0),
            last_latency_ms: AtomicU32::new(0),
        }
    }

    /// Snapshot metrics for serialization.
    pub(crate) fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "call_count": self.call_count.load(Ordering::Relaxed),
            "error_count": self.error_count.load(Ordering::Relaxed),
            "last_latency_ms": self.last_latency_ms.load(Ordering::Relaxed),
        })
    }
}

/// Client variant — wraps either transport behind a Mutex for interior mutability.
///
/// The stdio variant uses `Arc<std::sync::Mutex<…>>` so that the Arc can be
/// cloned into `spawn_blocking` closures without any unsafe lifetime extension.
pub(crate) enum UpstreamClient {
    Http(Box<tokio::sync::RwLock<HttpMcpClient>>),
    /// The stop handle kills the process tree without the mutex, which a call in
    /// flight holds.
    Stdio(Arc<std::sync::Mutex<StdioMcpClient>>, StdioStop),
}

/// One upstream server tracked in the registry.
pub(crate) struct UpstreamEntry {
    pub(crate) config: UpstreamMcpServer,
    pub(crate) status: parking_lot::RwLock<UpstreamStatus>,
    /// Cached tool list (set on successful initialize / health-check).
    pub(crate) tools: parking_lot::RwLock<Vec<UpstreamToolDef>>,
    pub(crate) metrics: UpstreamMetrics,
    /// Last error message (for diagnostics in the UI).
    pub(crate) last_error: parking_lot::RwLock<Option<String>>,
    client: UpstreamClient,
    cb: CircuitBreaker,
}

impl UpstreamEntry {
    fn new(config: UpstreamMcpServer, client: UpstreamClient) -> Self {
        let status = if config.enabled {
            UpstreamStatus::Connecting
        } else {
            UpstreamStatus::Disabled
        };
        Self {
            config,
            status: parking_lot::RwLock::new(status),
            tools: parking_lot::RwLock::new(Vec::new()),
            metrics: UpstreamMetrics::new(),
            last_error: parking_lot::RwLock::new(None),
            client,
            cb: CircuitBreaker::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

/// Central registry for all upstream MCP connections.
pub(crate) struct UpstreamRegistry {
    /// `upstream_name` → entry
    entries: DashMap<String, Arc<UpstreamEntry>>,
    pub(crate) settings_publisher: parking_lot::RwLock<crate::settings::changes::Publisher>,
    /// Broadcast bus for emitting upstream status change events (optional).
    event_bus: parking_lot::RwLock<Option<crate::app_event_bus::AppEventBus>>,
    /// MCP tools_changed signal — fired when upstream tool availability changes.
    mcp_tools_tx: parking_lot::RwLock<Option<tokio::sync::broadcast::Sender<()>>>,
    /// OAuth flow orchestrator. Stored as `Weak` to avoid an `Arc` cycle since
    /// `AppState` holds both the registry and the flow manager as `Arc`s.
    oauth_flow:
        parking_lot::RwLock<Option<std::sync::Weak<crate::mcp_oauth::flow::OAuthFlowManager>>>,
    /// Set once boot-time `auto_connect_saved_upstreams` has registered every
    /// configured upstream (their async `initialize` may still be in flight).
    initial_connect_complete: std::sync::atomic::AtomicBool,
    /// Set once the first `tools/list` has waited for upstreams to settle (or
    /// timed out). After this, `await_initial_settle` is a no-op — the boot
    /// race window is over and we never block `tools/list` again.
    initial_settle_done: std::sync::atomic::AtomicBool,
}

impl UpstreamRegistry {
    pub(crate) fn new() -> Self {
        Self {
            entries: DashMap::new(),
            settings_publisher: Default::default(),
            event_bus: parking_lot::RwLock::new(None),
            mcp_tools_tx: parking_lot::RwLock::new(None),
            oauth_flow: parking_lot::RwLock::new(None),
            initial_connect_complete: std::sync::atomic::AtomicBool::new(false),
            initial_settle_done: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Insert a fake Ready upstream with the given tools. Test-only.
    #[cfg(test)]
    pub(crate) fn inject_ready_upstream(&self, name: &str, tool_names: &[&str]) {
        self.inject_ready_http_upstream(name, &format!("http://127.0.0.1:1/{name}"), tool_names);
    }

    /// Insert a Ready HTTP upstream backed by a caller-supplied test server.
    #[cfg(test)]
    pub(crate) fn inject_ready_http_upstream(&self, name: &str, url: &str, tool_names: &[&str]) {
        use crate::mcp_proxy::http_client::{HttpMcpClient, UpstreamToolDef};
        let config = UpstreamMcpServer {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.to_string(),
            transport: UpstreamTransport::Http {
                url: url.to_string(),
            },
            enabled: true,
            timeout_secs: 10,
            headers: vec![],
            tool_filter: None,
            auth: None,
        };
        let client = HttpMcpClient::new(name.to_string(), url.to_string(), 10, false);
        let entry = Arc::new(UpstreamEntry::new(
            config,
            UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(client))),
        ));
        *entry.tools.write() = tool_names
            .iter()
            .map(|tn| UpstreamToolDef {
                original_name: tn.to_string(),
                definition: serde_json::json!({
                    "name": tn,
                    "description": "test tool",
                    "inputSchema": { "type": "object", "properties": {} }
                }),
            })
            .collect();
        *entry.status.write() = UpstreamStatus::Ready;
        self.entries.insert(name.to_string(), entry);
    }

    /// Wire the event bus so status changes emit SSE events.
    pub(crate) fn set_event_bus(&self, bus: crate::app_event_bus::AppEventBus) {
        *self.event_bus.write() = Some(bus);
    }

    /// Wire the OAuth flow orchestrator. Called from `lib.rs` after `AppState`
    /// is assembled; stores a `Weak` to avoid an `Arc` cycle.
    pub(crate) fn set_oauth_flow_manager(
        &self,
        mgr: Arc<crate::mcp_oauth::flow::OAuthFlowManager>,
    ) {
        *self.oauth_flow.write() = Some(Arc::downgrade(&mgr));
    }

    fn oauth_flow(&self) -> Option<Arc<crate::mcp_oauth::flow::OAuthFlowManager>> {
        self.oauth_flow.read().as_ref().and_then(|w| w.upgrade())
    }

    /// Fetch an entry by name. Used by the OAuth command layer when it needs
    /// to read the upstream's config (URL, auth) before starting a flow.
    pub(crate) fn entry(&self, name: &str) -> Option<Arc<UpstreamEntry>> {
        self.entries.get(name).map(|e| Arc::clone(e.value()))
    }

    /// Transition an upstream to `Authenticating`. No-op if it's already in
    /// that state. Emits an `UpstreamStatusChanged` event.
    pub(crate) fn set_authenticating(&self, name: &str) {
        if let Some(entry) = self.entries.get(name) {
            let mut status = entry.status.write();
            if *status == UpstreamStatus::Authenticating {
                return;
            }
            *status = UpstreamStatus::Authenticating;
            drop(status);
            self.emit_status_change(name, "authenticating");
        }
    }

    /// Transition an upstream out of `Authenticating` back to `Failed` after
    /// a user-initiated cancel. No-op if the upstream is not currently in
    /// the authenticating state.
    pub(crate) fn cancel_authenticating(&self, name: &str) {
        if let Some(entry) = self.entries.get(name) {
            let mut status = entry.status.write();
            if *status != UpstreamStatus::Authenticating {
                return;
            }
            *status = UpstreamStatus::Failed;
            drop(status);
            self.emit_status_change(name, "failed");
        }
    }

    /// Transition an upstream from `Authenticating` back to `NeedsAuth` when
    /// the OAuth setup (DCR / discovery) fails before reaching the browser.
    /// Lets the user retry rather than landing on a terminal `Failed` state.
    pub(crate) fn rollback_authenticating(&self, name: &str) {
        if let Some(entry) = self.entries.get(name) {
            let mut status = entry.status.write();
            if *status != UpstreamStatus::Authenticating {
                return;
            }
            *status = UpstreamStatus::NeedsAuth;
            drop(status);
            self.emit_status_change(name, "needs_auth");
        }
    }

    /// Emit an `McpOAuthStart` event — called by the Tauri command layer
    /// once `start_flow` has returned an authorization URL for the frontend
    /// to open in the user's browser.
    pub(crate) fn emit_oauth_start(&self, name: &str, authorization_url: &str) {
        if let Some(bus) = self.event_bus.read().as_ref() {
            let _ = bus.send(crate::state::AppEvent::McpOAuthStart {
                name: name.to_string(),
                authorization_url: authorization_url.to_string(),
            });
        }
    }

    /// Wire the MCP tools_changed signal so upstream changes notify MCP clients.
    pub(crate) fn set_mcp_tools_tx(&self, tx: tokio::sync::broadcast::Sender<()>) {
        *self.mcp_tools_tx.write() = Some(tx);
    }

    /// Publish an upstream status change on the event bus only. The merged tool
    /// list is untouched, so no `tools/list_changed` goes out.
    fn emit_status_event(&self, name: &str, status: &str) {
        if let Some(bus) = self.event_bus.read().as_ref() {
            let _ = bus.send(crate::state::AppEvent::UpstreamStatusChanged {
                name: name.to_string(),
                status: status.to_string(),
            });
        }
    }

    /// Emit an upstream status change event (fire-and-forget).
    pub(crate) fn emit_status_change(&self, name: &str, status: &str) {
        self.emit_status_event(name, status);
        // Status changes to/from Ready affect the merged tool list.
        // Authenticating is transient — tools haven't changed, skip notification.
        // circuit_open is transient too: the tools stay listed (see `lists_tools`).
        let status_lower = status.to_ascii_lowercase();
        if matches!(
            status_lower.as_str(),
            "ready" | "error" | "disconnected" | "failed"
        ) && let Some(tx) = self.mcp_tools_tx.read().as_ref()
        {
            let _ = tx.send(());
        }
    }

    /// Mark boot-time auto-connect as complete: every configured upstream has
    /// been registered (async `initialize` may still be running).
    pub(crate) fn mark_initial_connect_complete(&self) {
        self.initial_connect_complete
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// Block (bounded) until first-boot upstream initialization has settled,
    /// then serve `tools/list`.
    ///
    /// Without this, Claude Code connects to the bridge and lists tools before
    /// the async upstream `initialize` finishes, receives a list missing the
    /// upstream-proxied tools, and never refetches — CC ignores
    /// `notifications/tools/list_changed` (anthropics/claude-code#4118), so the
    /// stale list sticks until the user forces a refresh. We wait until
    /// auto-connect has registered every upstream AND none is still `Connecting`
    /// (i.e. all reached `Ready`/`Failed`/`NeedsAuth`/…), bounded by `timeout`.
    ///
    /// The `initial_settle_done` latch makes subsequent calls a no-op once a
    /// settle has been observed; `connect_upstream` re-arms it when an upstream
    /// is added after boot so its tools aren't missed on the next `tools/list`.
    //
    // DEFERRED (2026-06-13) — concurrent callers during the boot window each spin
    // their own 50ms poll loop instead of sharing one wake signal. The timeout
    // bounds each caller's wait, not the number of concurrent polling loops.
    // A shared wake signal would avoid repeating this work across clients.
    pub(crate) async fn await_initial_settle(&self, timeout: std::time::Duration) {
        use std::sync::atomic::Ordering;
        if self.initial_settle_done.load(Ordering::Acquire) {
            return;
        }
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let settled = self.initial_connect_complete.load(Ordering::Acquire)
                && !self
                    .entries
                    .iter()
                    .any(|e| matches!(*e.value().status.read(), UpstreamStatus::Connecting));
            if settled {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!(
                    source = "mcp_registry",
                    "tools/list settle wait timed out — serving a possibly-partial upstream tool list"
                );
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        self.initial_settle_done.store(true, Ordering::Release);
    }

    // -----------------------------------------------------------------------
    // Aggregation
    // -----------------------------------------------------------------------

    /// Returns all tools from `Ready` upstreams, prefixed with `{upstream}__`.
    ///
    /// Tool filter (allow / deny patterns) is applied per upstream config.
    pub(crate) fn aggregated_tools(&self) -> Vec<Value> {
        self.aggregated_tools_for_repo(None)
    }

    /// Like [`aggregated_tools`] but optionally restricted to a per-repo
    /// allowlist of upstream names (`mcp_upstreams` from repo settings).
    ///
    /// When `allowed_upstreams` is `None`, all globally-enabled upstreams are
    /// returned (current behavior). When `Some(&[...])`, only upstreams whose
    /// name appears in the list are included.
    pub(crate) fn aggregated_tools_for_repo(
        &self,
        allowed_upstreams: Option<&[String]>,
    ) -> Vec<Value> {
        let mut result = Vec::new();
        for entry_ref in self.entries.iter() {
            let entry = entry_ref.value();
            if !entry.status.read().lists_tools() {
                continue;
            }
            // Per-repo upstream allowlist filter
            if let Some(allowed) = allowed_upstreams
                && !allowed.iter().any(|a| a == &entry.config.name)
            {
                continue;
            }
            let tools = entry.tools.read();
            for tool in tools.iter() {
                if !apply_filter(&tool.original_name, &entry.config) {
                    continue;
                }
                let prefixed_name = format!("{}__{}", entry.config.name, tool.original_name);
                let mut def = tool.definition.clone();
                if let Some(obj) = def.as_object_mut() {
                    obj.insert("name".to_string(), Value::String(prefixed_name));
                }
                result.push(def);
            }
        }
        result
    }

    // -----------------------------------------------------------------------
    // Routing
    // -----------------------------------------------------------------------

    /// Route a `{upstream_name}__{tool_name}` call to the correct upstream.
    ///
    /// Returns the upstream's response or an error string.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn proxy_tool_call(
        &self,
        prefixed_name: &str,
        args: Value,
    ) -> Result<Value, String> {
        self.proxy_tool_call_for_repo(prefixed_name, Cow::Owned(args), None)
            .await
            .map_err(|error| error.message)
    }

    /// Like [`proxy_tool_call`] but optionally restricted to a per-repo
    /// allowlist. When `allowed_upstreams` is `Some`, rejects calls to
    /// upstreams not in the list.
    pub(crate) async fn proxy_tool_call_for_repo(
        &self,
        prefixed_name: &str,
        args: Cow<'_, Value>,
        allowed_upstreams: Option<&[String]>,
    ) -> Result<Value, ProxyCallError> {
        let (upstream_name, tool_name) = split_prefixed_name(prefixed_name)?;

        // Per-repo upstream allowlist: reject calls to upstreams not enabled for this project
        if let Some(allowed) = allowed_upstreams
            && !allowed.iter().any(|a| a == upstream_name)
        {
            return Err(
                format!("Upstream '{upstream_name}' is not enabled for this project").into(),
            );
        }

        // Clone before dispatch so the map read guard does not prevent
        // disconnect from removing this entry while a tool is in flight.
        let entry = self
            .entries
            .get(upstream_name)
            .map(|entry| Arc::clone(entry.value()))
            .ok_or_else(|| format!("Unknown upstream '{upstream_name}'"))?;

        // Re-apply the allow/deny filter at call time. Listing already excludes
        // filtered tools from discovery, but with the collapsed meta-tool API
        // an agent can call any tool by exact name — so the filter must also
        // gate dispatch, not just enumeration.
        if !apply_filter(tool_name, &entry.config) {
            return Err(format!(
                "Tool '{tool_name}' on upstream '{upstream_name}' is blocked by its allow/deny filter"
            ).into());
        }

        // Block calls while backoff is active, upstream permanently failed, or authenticating
        if entry.cb.is_open() {
            return Err(format!(
                "Upstream '{upstream_name}' is temporarily unavailable (circuit open, backoff active) — retry in a minute"
            )
            .into());
        }
        {
            let status = entry.status.read().clone();
            if status == UpstreamStatus::Failed {
                return Err(format!(
                    "Upstream '{upstream_name}' has failed — restart the server or reconnect"
                )
                .into());
            }
            if matches!(
                status,
                UpstreamStatus::Authenticating | UpstreamStatus::NeedsAuth
            ) {
                return Err(format!(
                    "{{\"code\":-32001,\"message\":\"Upstream '{upstream_name}' is awaiting OAuth authentication\"}}"
                ).into());
            }
        }

        entry.metrics.call_count.fetch_add(1, Ordering::Relaxed);
        let t0 = Instant::now();
        let cancel = if upstream_name == "maccontrol" && tool_name == "do" {
            MACCONTROL_CANCEL.try_with(Clone::clone).ok().flatten()
        } else {
            None
        };
        let result = dispatch_tool_call(&entry.client, tool_name, args, cancel).await;
        let elapsed_ms = t0.elapsed().as_millis().min(u32::MAX as u128) as u32;
        entry
            .metrics
            .last_latency_ms
            .store(elapsed_ms, Ordering::Relaxed);

        match result {
            Ok(v) => {
                entry.cb.record_success();
                // Recover from CircuitOpen → Ready on success
                let prev = entry.status.read().clone();
                if prev == UpstreamStatus::CircuitOpen {
                    *entry.status.write() = UpstreamStatus::Ready;
                    self.emit_status_event(upstream_name, "ready");
                }
                Ok(v)
            }
            Err(UpstreamError::Cancelled(e)) => Err(e),
            Err(UpstreamError::NeedsOAuth) => {
                // Don't trip the circuit breaker — this is an auth state, not a failure.
                // Flag as NeedsAuth and wait for the user to click "Authorize"; never
                // auto-open a browser (RFC 8252 §8.11, guards against a compromised
                // upstream steering the user to an attacker-controlled AS).
                self.mark_needs_auth(&entry, upstream_name);
                Err(ProxyCallError {
                    message: format!(
                        "{{\"code\":-32001,\"message\":\"Upstream '{upstream_name}' is awaiting OAuth authentication\"}}"
                    ),
                    effect: "unknown",
                })
            }
            Err(e) => {
                entry.metrics.error_count.fetch_add(1, Ordering::Relaxed);
                let exhausted = entry.cb.record_failure();
                if exhausted {
                    *entry.status.write() = UpstreamStatus::Failed;
                    self.emit_status_change(upstream_name, "failed");
                } else if entry.cb.is_open() {
                    let prev = entry.status.read().clone();
                    if prev != UpstreamStatus::CircuitOpen {
                        *entry.status.write() = UpstreamStatus::CircuitOpen;
                        self.emit_status_change(upstream_name, "circuit_open");
                    }
                }
                Err(ProxyCallError {
                    message: e.to_string(),
                    effect: "unknown",
                })
            }
        }
    }

    /// Transition an upstream into `NeedsAuth` — the auto-detected "awaiting
    /// user consent" state. Does **not** spawn the OAuth flow; the browser
    /// must only open after an explicit user click (frontend calls
    /// [`start_mcp_upstream_oauth`](crate::mcp_oauth::commands::start_mcp_upstream_oauth)).
    fn mark_needs_auth(&self, entry: &Arc<UpstreamEntry>, name: &str) {
        let bus = self.event_bus.read().clone();
        mark_entry_needs_auth(entry, name, bus.as_ref());
    }

    /// Called by the OAuth command layer once tokens have been successfully
    /// exchanged and persisted. Transitions the upstream back to `Connecting`
    /// and spawns [`initialize_entry_with_oauth`] to resume the handshake.
    ///
    /// If the upstream is not in the live registry (e.g. app was restarted
    /// after the config was saved but before the entry was loaded), it is
    /// loaded from disk and connected first.
    #[allow(dead_code)] // invoked from Tauri command layer (#1198)
    pub(crate) async fn on_oauth_complete(&self, upstream_name: &str) -> Result<(), String> {
        // Snapshot the entry in a single lookup. A `contains_key` + later
        // `.get().unwrap()` would panic if a concurrent `disconnect_upstream`
        // removed the entry in the gap (OAuth-complete and user disconnect race).
        let entry = match self
            .entries
            .get(upstream_name)
            .map(|e| Arc::clone(e.value()))
        {
            Some(entry) => entry,
            None => {
                tracing::warn!(
                    source = "mcp_registry",
                    name = upstream_name,
                    "on_oauth_complete: entry not in registry, loading from config"
                );
                let config: crate::mcp_upstream_config::UpstreamMcpConfig =
                    crate::config::load_json_config(crate::mcp_upstream_config::UPSTREAMS_FILE);
                let server = config
                    .servers
                    .into_iter()
                    .find(|s| s.name == upstream_name)
                    .ok_or_else(|| {
                        format!("Upstream '{upstream_name}' not found in config or registry")
                    })?;
                self.connect_upstream(server, None).await?;
                // connect_upstream spawns initialize which will pick up the OAuth token
                return Ok(());
            }
        };

        *entry.status.write() = UpstreamStatus::Connecting;
        self.emit_status_change(upstream_name, "connecting");

        let name = upstream_name.to_string();
        let bus_snapshot = self.event_bus.read().clone();
        let flow_snapshot = self.oauth_flow();
        let tools_tx_snapshot = self.mcp_tools_tx.read().clone();
        tokio::spawn(async move {
            initialize_entry_with_oauth(
                &entry,
                &name,
                bus_snapshot.as_ref(),
                flow_snapshot,
                tools_tx_snapshot.as_ref(),
            )
            .await;
        });
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Lifecycle
    // -----------------------------------------------------------------------

    /// Register and connect an upstream server.
    ///
    /// Returns an error if `name` collides with an existing entry or if the
    /// config is self-referential (proxy pointing to itself).
    ///
    /// Stays `async` with nothing to await on purpose: it ends in `tokio::spawn`,
    /// which panics outside a runtime. `async fn` makes "a runtime exists here" a
    /// compile-time fact — the same invariant `disconnect_upstream` has to state
    /// in prose because it is sync and does run from non-runtime contexts.
    #[allow(clippy::unused_async_trait_impl)]
    pub(crate) async fn connect_upstream(
        &self,
        config: UpstreamMcpServer,
        self_port: Option<u16>,
    ) -> Result<(), String> {
        let name = config.name.clone();
        tracing::info!(source = "mcp_registry", %name, enabled = config.enabled, "connect_upstream called");

        if self.entries.contains_key(&name) {
            return Err(format!("Upstream '{name}' already registered"));
        }

        // Circular proxy guard
        if let UpstreamTransport::Http { ref url } = config.transport
            && let Some(port) = self_port
            && crate::mcp_upstream_config::is_self_referential(url, port)
        {
            return Err(format!(
                "Upstream '{name}' points to TUIC itself — circular proxy"
            ));
        }

        let client = build_client(&name, &config, self.settings_publisher.read().clone())?;
        let entry = Arc::new(UpstreamEntry::new(config.clone(), client));
        self.entries.insert(name.clone(), Arc::clone(&entry));

        if !config.enabled {
            return Ok(());
        }

        // Re-arm the settle gate when an upstream is connected after boot-time
        // auto-connect already settled. The gate is otherwise one-shot, so a
        // runtime-added upstream's `initialize` would race the next `tools/list`
        // and its tools would be missing until a manual refresh.
        if self
            .initial_connect_complete
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.initial_settle_done
                .store(false, std::sync::atomic::Ordering::Release);
        }

        // Run initialize in background (don't block the caller).
        // Snapshot the event bus sender and flow manager (if any) so the
        // spawned task can emit events and trigger OAuth without a reference
        // back to the registry.
        let entry_clone = Arc::clone(&entry);
        let name_clone = name.clone();
        let bus_snapshot = self.event_bus.read().clone();
        let flow_snapshot = self.oauth_flow();
        let tools_tx_snapshot = self.mcp_tools_tx.read().clone();
        tokio::spawn(async move {
            initialize_entry_with_oauth(
                &entry_clone,
                &name_clone,
                bus_snapshot.as_ref(),
                flow_snapshot,
                tools_tx_snapshot.as_ref(),
            )
            .await;
        });

        Ok(())
    }

    /// Remove an upstream and shut it down.
    pub(crate) fn disconnect_upstream(&self, name: &str) -> Result<(), String> {
        let (_, entry) = self
            .entries
            .remove(name)
            .ok_or_else(|| format!("Upstream '{name}' not found"))?;

        // Fire-and-forget shutdown for stdio. `shutdown()` blocks up to 2s
        // (graceful child wait + SIGKILL fallback), so run it on a detached
        // thread — this keeps the async callers (reconnect/apply_config_diff)
        // off that stall. `std::thread` (not `spawn_blocking`) because this fn
        // is sync and also runs from non-runtime contexts (tests, config
        // reconcile), where `spawn_blocking` would panic for lack of a runtime.
        if let UpstreamClient::Stdio(ref mutex, ref stop) = entry.client {
            stop.refuse_spawns();
            let (mutex, stop) = (std::sync::Arc::clone(mutex), stop.clone());
            std::thread::spawn(move || {
                // A call in flight holds the mutex for its whole deadline (a year
                // with `timeout_secs = 0`): kill its process tree so it ends.
                let client = match mutex.try_lock() {
                    Ok(client) => Some(client),
                    Err(std::sync::TryLockError::WouldBlock) => {
                        stop.kill_tree();
                        mutex.lock().ok()
                    }
                    Err(std::sync::TryLockError::Poisoned(_)) => None,
                };
                if let Some(mut client) = client {
                    client.shutdown();
                }
            });
        }
        // HTTP clients don't hold persistent connections — nothing to clean up.

        // The aggregated tool list just shrank — notify MCP clients so they
        // refresh their cached schemas (otherwise CC keeps offering tools from
        // a server we just toggled off).
        self.emit_status_change(name, "disconnected");

        Ok(())
    }

    /// `(name, tool count)` of every `Ready` upstream, sorted by name and
    /// restricted to `allowed` when a per-repo allowlist applies. Counts the
    /// tools that survive the upstream's own filter, like `aggregated_tools`.
    pub(crate) fn ready_upstreams(&self, allowed: Option<&[String]>) -> Vec<(String, usize)> {
        let mut result: Vec<(String, usize)> = self
            .entries
            .iter()
            .filter(|e| *e.value().status.read() == UpstreamStatus::Ready)
            .filter(|e| allowed.is_none_or(|a| a.iter().any(|n| n == &e.value().config.name)))
            .map(|e| {
                let entry = e.value();
                let tools = entry.tools.read();
                let n = tools
                    .iter()
                    .filter(|t| apply_filter(&t.original_name, &entry.config))
                    .count();
                (entry.config.name.clone(), n)
            })
            .collect();
        result.sort();
        result
    }

    /// Names of all registered upstreams.
    #[allow(dead_code)]
    pub(crate) fn upstream_names(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.key().clone()).collect()
    }

    /// Status of a specific upstream.
    #[allow(dead_code)]
    pub(crate) fn status(&self, name: &str) -> Option<UpstreamStatus> {
        self.entries.get(name).map(|e| e.status.read().clone())
    }

    /// Returns a JSON snapshot of all upstream statuses and metrics.
    pub(crate) fn status_snapshot(&self) -> serde_json::Value {
        let upstreams: Vec<serde_json::Value> = self
            .entries
            .iter()
            .map(|entry_ref| {
                let e = entry_ref.value();
                let status_str = match *e.status.read() {
                    UpstreamStatus::Connecting => "connecting",
                    UpstreamStatus::Ready => "ready",
                    UpstreamStatus::CircuitOpen => "circuit_open",
                    UpstreamStatus::Disabled => "disabled",
                    UpstreamStatus::Failed => "failed",
                    UpstreamStatus::Authenticating => "authenticating",
                    UpstreamStatus::NeedsAuth => "needs_auth",
                };
                let transport_info = match &e.config.transport {
                    UpstreamTransport::Http { url } => serde_json::json!({
                        "type": "http",
                        "url": url,
                    }),
                    UpstreamTransport::Stdio {
                        command, args, cwd, ..
                    } => serde_json::json!({
                        "type": "stdio",
                        "command": command,
                        "args": args,
                        "cwd": cwd,
                    }),
                };
                let tools_read = e.tools.read();
                let tool_names: Vec<&str> = tools_read
                    .iter()
                    .map(|t| t.original_name.as_str())
                    .collect();
                serde_json::json!({
                    "name": entry_ref.key(),
                    "status": status_str,
                    "transport": transport_info,
                    "tool_count": tools_read.len(),
                    "tools": tool_names,
                    "metrics": e.metrics.snapshot(),
                    "last_error": *e.last_error.read(),
                })
            })
            .collect();
        serde_json::json!({ "upstreams": upstreams })
    }

    // -----------------------------------------------------------------------
    // Background health check
    // -----------------------------------------------------------------------

    // -----------------------------------------------------------------------
    // Config diff (hot-reload)
    // -----------------------------------------------------------------------

    /// Apply a config diff to the live registry without restarting the server.
    ///
    /// - Removed servers → disconnect
    /// - Added servers → connect
    /// - Changed servers (same id, different config) → disconnect + reconnect
    pub(crate) async fn apply_config_diff(
        &self,
        old: &crate::mcp_upstream_config::UpstreamMcpConfig,
        new: &crate::mcp_upstream_config::UpstreamMcpConfig,
        self_port: u16,
    ) {
        use std::collections::HashMap;

        let old_by_id: HashMap<&str, &crate::mcp_upstream_config::UpstreamMcpServer> =
            old.servers.iter().map(|s| (s.id.as_str(), s)).collect();
        let new_by_id: HashMap<&str, &crate::mcp_upstream_config::UpstreamMcpServer> =
            new.servers.iter().map(|s| (s.id.as_str(), s)).collect();

        // Disconnect removed or changed servers
        for (id, old_server) in &old_by_id {
            let should_disconnect = match new_by_id.get(id) {
                None => true, // removed
                Some(new_server) => server_config_changed(old_server, new_server),
            };
            if should_disconnect {
                let _ = self.disconnect_upstream(&old_server.name);
            }
        }

        // Connect new or changed servers
        for new_server in &new.servers {
            let old = old_by_id.get(new_server.id.as_str());
            let should_connect = match old {
                None => true, // new
                Some(old_server) => server_config_changed(old_server, new_server),
            };
            if should_connect
                && let Err(e) = self
                    .connect_upstream(new_server.clone(), Some(self_port))
                    .await
            {
                tracing::error!(source = "mcp_registry", name = %new_server.name, "Failed to connect upstream: {e}");
            }
        }
    }

    // -----------------------------------------------------------------------
    // Background health check
    // -----------------------------------------------------------------------

    /// Spawn the background health-check task.
    ///
    /// The task runs every `HEALTH_CHECK_INTERVAL` and calls `health_check()`
    /// on every `Ready` upstream. Failures update the circuit breaker.
    // DEFERRED (2026-09-06) — story #672-c1a3 asked this loop to start/stop
    // based on need. `run_health_checks` already no-ops when the registry has
    // zero upstreams. The task still wakes and snapshots shared state on each
    // tick, but sends no upstream probes for an empty registry. This does not
    // implement the requested need-based lifecycle or establish that a polling
    // loop is appropriate for other background tasks.
    pub(crate) fn spawn_health_checker(registry: Arc<UpstreamRegistry>) {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(HEALTH_CHECK_INTERVAL).await;
                run_health_checks(&registry).await;
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Helpers (module-private)
// ---------------------------------------------------------------------------

/// Whether a config edit needs the live client rebuilt. Every field that
/// `build_client` reads belongs here, or the edit stays invisible until restart.
fn server_config_changed(old: &UpstreamMcpServer, new: &UpstreamMcpServer) -> bool {
    old.name != new.name
        || old.transport != new.transport
        || old.enabled != new.enabled
        || old.timeout_secs != new.timeout_secs
        || old.tool_filter != new.tool_filter
        || old.auth != new.auth
        || old.headers != new.headers
}

/// Build the appropriate client variant from the upstream config.
fn build_client(
    name: &str,
    config: &UpstreamMcpServer,
    publisher: crate::settings::changes::Publisher,
) -> Result<UpstreamClient, String> {
    match &config.transport {
        UpstreamTransport::Http { .. } => {
            let client = HttpMcpClient::from_config(
                name.to_string(),
                &config.transport,
                config.timeout_secs,
                config.auth.is_some(),
            )
            .ok_or_else(|| format!("Failed to build HTTP client for '{name}'"))?
            .with_headers(config.headers.clone())
            .with_settings_publisher(publisher);
            Ok(UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(
                client,
            ))))
        }
        UpstreamTransport::Stdio { .. } => {
            let client = StdioMcpClient::from_upstream_config(
                name.to_string(),
                &config.transport,
                config.timeout_secs,
            )
            .ok_or_else(|| format!("Failed to build stdio client for '{name}'"))?;
            let stop = client.stop_handle();
            Ok(UpstreamClient::Stdio(
                Arc::new(std::sync::Mutex::new(client)),
                stop,
            ))
        }
    }
}

/// Parse `{upstream}__{tool}` — returns `(upstream_name, tool_name)`.
fn split_prefixed_name(prefixed: &str) -> Result<(&str, &str), String> {
    prefixed.split_once("__").ok_or_else(|| {
        format!("Tool name '{prefixed}' lacks upstream prefix (expected '{{upstream}}__{{tool}}')")
    })
}

/// Check whether a tool passes the upstream's allow/deny filter.
fn apply_filter(tool_name: &str, config: &UpstreamMcpServer) -> bool {
    let Some(ref filter) = config.tool_filter else {
        return true; // no filter → allow all
    };
    let matches = filter.patterns.iter().any(|p| {
        // Simple glob: trailing `*` prefix match, else exact match
        if let Some(prefix) = p.strip_suffix('*') {
            tool_name.starts_with(prefix)
        } else {
            tool_name == p
        }
    });
    match filter.mode {
        FilterMode::Allow => matches,
        FilterMode::Deny => !matches,
    }
}

/// Dispatch a tool call to the concrete client type.
async fn dispatch_tool_call(
    client: &UpstreamClient,
    tool_name: &str,
    args: Cow<'_, Value>,
    cancel: Option<MacControlCancel>,
) -> Result<Value, UpstreamError> {
    match client {
        UpstreamClient::Http(rwlock) => {
            let args = args.as_ref();
            // Try with read lock first — allows concurrent tool calls
            let result = {
                let guard = rwlock.read().await;
                guard.call_tool(tool_name, args).await
            };
            if matches!(result, Err(UpstreamError::SessionLost(_))) {
                // Repair the session for future calls, not by resending this tool.
                // A fresh OAuth challenge must still move the entry to NeedsAuth.
                match rwlock.write().await.initialize().await {
                    Err(UpstreamError::NeedsOAuth) => return Err(UpstreamError::NeedsOAuth),
                    Err(error) => {
                        tracing::debug!(source = "mcp_registry", %error, "Upstream session repair failed")
                    }
                    Ok(_) => {}
                }
            }
            result
        }
        UpstreamClient::Stdio(mutex, _) => {
            // StdioMcpClient is sync — clone the Arc and run in a blocking thread.
            let arc = Arc::clone(mutex);
            let tool_name = tool_name.to_string();
            let args = args.into_owned();
            tokio::task::spawn_blocking(move || {
                let mut guard = arc
                    .lock()
                    .map_err(|e| format!("Stdio client mutex poisoned: {e}"))?;
                guard.call_tool_with_cancel(&tool_name, args, cancel.as_deref())
            })
            .await
            .map_err(|e| UpstreamError::Other(format!("spawn_blocking panicked: {e}")))?
        }
    }
}

/// Flag an upstream as `NeedsAuth` without starting the OAuth flow.
///
/// Used by auto-detection paths (init, health check, tool call) to park the
/// upstream in "awaiting user consent" and emit `UpstreamStatusChanged` so the
/// UI renders the Authorize button. The browser is only opened after the
/// user's explicit click (the frontend then invokes `start_mcp_upstream_oauth`,
/// which runs `start_oauth_flow`). Idempotent if already NeedsAuth/Authenticating.
fn mark_entry_needs_auth(
    entry: &Arc<UpstreamEntry>,
    name: &str,
    bus: Option<&crate::app_event_bus::AppEventBus>,
) {
    {
        let mut status = entry.status.write();
        if matches!(
            *status,
            UpstreamStatus::NeedsAuth | UpstreamStatus::Authenticating
        ) {
            return;
        }
        *status = UpstreamStatus::NeedsAuth;
    }
    if let Some(sender) = bus {
        let _ = sender.send(crate::state::AppEvent::UpstreamStatusChanged {
            name: name.to_string(),
            status: "needs_auth".to_string(),
        });
    }
}

/// Run the MCP initialize sequence for an entry and update its status.
/// On a `NeedsOAuth` result, the entry is flagged as `NeedsAuth` and the user
/// must explicitly click "Authorize" in the UI — the browser is never opened
/// automatically (RFC 8252 §8.11).
async fn initialize_entry_with_oauth(
    entry: &Arc<UpstreamEntry>,
    name: &str,
    bus: Option<&crate::app_event_bus::AppEventBus>,
    flow_mgr: Option<Arc<crate::mcp_oauth::flow::OAuthFlowManager>>,
    tools_tx: Option<&tokio::sync::broadcast::Sender<()>>,
) {
    let result: Result<Vec<UpstreamToolDef>, UpstreamError> = match &entry.client {
        UpstreamClient::Http(rwlock) => {
            let mut guard = rwlock.write().await;
            // If an OAuth token exists in the keyring (e.g. from a just-completed
            // flow), ensure the client knows to include it. The client may have
            // been built with has_auth=false when the upstream config had no
            // explicit `auth` section (OAuth was discovered via 401 challenge).
            if crate::mcp_upstream_credentials::has_upstream_credential(name).unwrap_or(false) {
                guard.enable_auth();
            }
            guard.initialize().await
        }
        UpstreamClient::Stdio(mutex, _) => {
            let arc = Arc::clone(mutex);
            tokio::task::spawn_blocking(move || {
                let mut guard = arc.lock().map_err(|e| e.to_string())?;
                guard.spawn_and_initialize()
            })
            .await
            .unwrap_or_else(|e| Err(format!("spawn_blocking error: {e}")))
            .map_err(UpstreamError::Other)
        }
    };

    let status_str = match result {
        Ok(tools) => {
            let tool_count = tools.len();
            *entry.tools.write() = tools;
            *entry.status.write() = UpstreamStatus::Ready;
            *entry.last_error.write() = None;
            tracing::info!(source = "mcp_registry", %name, tool_count, "Initialized (Ready)");
            "ready"
        }
        Err(UpstreamError::NeedsOAuth) => {
            tracing::info!(
                source = "mcp_registry",
                %name,
                "Upstream requires OAuth authentication — awaiting user consent"
            );
            *entry.last_error.write() = None;
            let _ = flow_mgr; // flow is only started after user click, never here
            mark_entry_needs_auth(entry, name, bus);
            return;
        }
        Err(UpstreamError::AuthFailed)
            if matches!(
                entry.config.auth,
                Some(crate::mcp_upstream_config::UpstreamAuth::OAuth2 { .. })
            ) =>
        {
            // An OAuth token existed but the server rejected it with a plain 401
            // (no `WWW-Authenticate` challenge) and the single force-refresh
            // didn't recover it — the refresh token is expired/revoked too. Drop
            // the dead token and re-enter "awaiting user consent" so the UI shows
            // "Authorize", instead of parking the upstream in a silent red
            // failure the user can't act on (re-saving the same config wouldn't
            // help either, since the stale token would just be reused).
            if let Err(e) = crate::mcp_upstream_credentials::delete_upstream_credential(name) {
                tracing::warn!(source = "mcp_registry", %name, "Failed to clear rejected OAuth token: {e}");
            } else if let Some(manager) = &flow_mgr {
                manager.settings_publisher.read().publish("upstreams", true);
            }
            tracing::info!(
                source = "mcp_registry",
                %name,
                "OAuth token rejected and refresh failed — awaiting re-authorization"
            );
            *entry.last_error.write() = None;
            let _ = flow_mgr; // flow is only started after user click, never here
            mark_entry_needs_auth(entry, name, bus);
            return;
        }
        Err(e) => {
            let e_str = e.to_string();
            *entry.last_error.write() = Some(e_str.clone());
            let exhausted = entry.cb.record_failure();
            if exhausted {
                tracing::error!(source = "mcp_registry", %name, "Failed permanently: {e_str}");
                *entry.status.write() = UpstreamStatus::Failed;
                "failed"
            } else if entry.cb.is_open() {
                tracing::warn!(source = "mcp_registry", audience = "diagnostic", %name, "Initialization failed (circuit open): {e_str}");
                *entry.status.write() = UpstreamStatus::CircuitOpen;
                "circuit_open"
            } else {
                tracing::warn!(source = "mcp_registry", %name, "Initialization failed: {e_str}");
                "connecting"
            }
        }
    };

    if let Some(sender) = bus {
        let _ = sender.send(crate::state::AppEvent::UpstreamStatusChanged {
            name: name.to_string(),
            status: status_str.to_string(),
        });
    }
    if let Some(tx) = tools_tx {
        let _ = tx.send(());
    }
}

/// Decide whether this tick should probe an upstream.
///
/// Probe Ready upstreams, CircuitOpen with expired backoff, stuck Connecting,
/// and Failed entries (allows recovery after sleep/wake or transient outages).
fn should_probe(status: &UpstreamStatus, cb: &CircuitBreaker) -> bool {
    match status {
        UpstreamStatus::Ready => true,
        UpstreamStatus::CircuitOpen => !cb.is_open(),
        UpstreamStatus::Connecting => true,
        UpstreamStatus::Failed => !cb.is_open(),
        UpstreamStatus::Disabled => false,
        UpstreamStatus::Authenticating => false,
        UpstreamStatus::NeedsAuth => false,
    }
}

/// Run health checks on Ready and recoverable CircuitOpen upstreams.
async fn run_health_checks(registry: &UpstreamRegistry) {
    // Snapshot the bus once so each spawned task gets a clone without holding the lock.
    let bus_snapshot = registry.event_bus.read().clone();
    let flow_snapshot = registry.oauth_flow();
    let tools_tx_snapshot = registry.mcp_tools_tx.read().clone();

    for entry_ref in registry.entries.iter() {
        let status = entry_ref.status.read().clone();
        if !should_probe(&status, &entry_ref.cb) {
            continue;
        }
        let entry = Arc::clone(entry_ref.value());
        let name = entry_ref.key().clone();
        let bus = bus_snapshot.clone();
        let flow = flow_snapshot.clone();
        let tools_tx = tools_tx_snapshot.clone();
        let needs_recovery = status != UpstreamStatus::Ready;
        tokio::spawn(async move {
            // For stuck Connecting entries, re-run full initialization
            if status == UpstreamStatus::Connecting {
                initialize_entry_with_oauth(&entry, &name, bus.as_ref(), flow, tools_tx.as_ref())
                    .await;
                return;
            }

            match health_check_entry(&entry).await {
                Ok(tools) => {
                    // Always refresh the tool list (fixes "0 tools" after recovery)
                    let old_count = entry.tools.read().len();
                    let new_count = tools.len();
                    // Names and definitions, not the count: a renamed tool keeps the count.
                    let tools_changed = *entry.tools.read() != tools;
                    *entry.tools.write() = tools;

                    entry.cb.record_success();
                    *entry.last_error.write() = None;
                    if needs_recovery {
                        *entry.status.write() = UpstreamStatus::Ready;
                        tracing::info!(source = "mcp_registry", %name, "Recovered (Ready) with {new_count} tools");
                        if let Some(ref sender) = bus {
                            let _ = sender.send(crate::state::AppEvent::UpstreamStatusChanged {
                                name: name.clone(),
                                status: "ready".to_string(),
                            });
                        }
                    } else if tools_changed {
                        tracing::info!(source = "mcp_registry", %name, "Tool list refreshed: {old_count} → {new_count}");
                    }
                    if (tools_changed || !status.lists_tools())
                        && let Some(ref tx) = tools_tx
                    {
                        let _ = tx.send(());
                    }
                }
                Err(UpstreamError::NeedsOAuth) => {
                    tracing::info!(
                        source = "mcp_registry",
                        %name,
                        "Health check received OAuth challenge — awaiting user consent"
                    );
                    let _ = flow; // flow is only started after user click, never here
                    mark_entry_needs_auth(&entry, &name, bus.as_ref());
                }
                Err(e) => {
                    let e_str = e.to_string();
                    *entry.last_error.write() = Some(e_str.clone());
                    // A Failed upstream leaves Failed only through a successful
                    // probe. Treating its failed probe as a fresh failure opened the
                    // circuit, which re-lists the dead tools (#3169-b29c).
                    let exhausted = if status == UpstreamStatus::Failed {
                        entry.cb.record_failed_recovery();
                        true
                    } else {
                        entry.cb.record_failure()
                    };
                    let new_status = if exhausted {
                        // Only log on first transition to Failed, not on repeated probe failures
                        if status != UpstreamStatus::Failed {
                            tracing::error!(source = "mcp_registry", %name, "Health check failed permanently: {e_str}");
                        }
                        UpstreamStatus::Failed
                    } else {
                        // Only log on transition into CircuitOpen; repeated probe failures
                        // while already open are coalesced by the ring buffer but we want
                        // to avoid generating the warn at all once the circuit is open.
                        if status != UpstreamStatus::CircuitOpen {
                            tracing::warn!(source = "mcp_registry", audience = "diagnostic", %name, "Health check failed — circuit opening: {e_str}");
                        }
                        UpstreamStatus::CircuitOpen
                    };
                    *entry.status.write() = new_status.clone();
                    if let Some(ref sender) = bus {
                        let status_str = match new_status {
                            UpstreamStatus::Failed => "failed",
                            _ => "circuit_open",
                        };
                        let _ = sender.send(crate::state::AppEvent::UpstreamStatusChanged {
                            name: name.clone(),
                            status: status_str.to_string(),
                        });
                    }
                    if status.lists_tools() != new_status.lists_tools()
                        && let Some(ref tx) = tools_tx
                    {
                        let _ = tx.send(());
                    }
                }
            }
        });
    }
}

/// Perform a health check on a single entry.
/// Returns the refreshed tool list on success, or a typed error on failure.
async fn health_check_entry(entry: &UpstreamEntry) -> Result<Vec<UpstreamToolDef>, UpstreamError> {
    match &entry.client {
        UpstreamClient::Http(rwlock) => {
            let result = rwlock.read().await.health_check().await;
            match result {
                // The upstream restarted and forgot the session: repeat the handshake
                // here, since the circuit and Failed gates keep calls from doing it.
                Err(UpstreamError::SessionLost(_)) => rwlock.write().await.initialize().await,
                other => other,
            }
        }
        UpstreamClient::Stdio(mutex, _) => {
            let arc = Arc::clone(mutex);
            tokio::task::spawn_blocking(move || {
                arc.lock().map_err(|e| e.to_string())?.health_check()
            })
            .await
            .unwrap_or_else(|e| Err(format!("spawn_blocking error: {e}")))
            .map_err(UpstreamError::Other)
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp_upstream_config::{
        FilterMode, ToolFilter, UpstreamMcpServer, UpstreamTransport,
    };

    // -----------------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------------

    fn http_server_config(name: &str, url: &str) -> UpstreamMcpServer {
        UpstreamMcpServer {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.to_string(),
            transport: UpstreamTransport::Http {
                url: url.to_string(),
            },
            enabled: true,
            timeout_secs: 10,
            headers: vec![],
            tool_filter: None,
            auth: None,
        }
    }

    /// The fixture MCP server beside the unit-test binary (see the stdio client tests).
    fn fixture_server() -> std::path::PathBuf {
        let mut fixture = std::env::current_exe().unwrap();
        fixture.pop();
        if fixture.file_name().is_some_and(|name| name == "deps") {
            fixture.pop();
        }
        fixture.push(format!(
            "tuic-mcp-fixture-server{}",
            std::env::consts::EXE_SUFFIX
        ));
        assert!(
            fixture.is_file(),
            "fixture server must be built by nextest setup"
        );
        fixture
    }

    fn http_server_config_disabled(name: &str, url: &str) -> UpstreamMcpServer {
        let mut cfg = http_server_config(name, url);
        cfg.enabled = false;
        cfg
    }

    // -----------------------------------------------------------------------
    // split_prefixed_name
    // -----------------------------------------------------------------------

    #[test]
    fn split_valid_prefix() {
        let (up, tool) = split_prefixed_name("myserver__do_thing").unwrap();
        assert_eq!(up, "myserver");
        assert_eq!(tool, "do_thing");
    }

    #[test]
    fn split_invalid_prefix_returns_err() {
        assert!(split_prefixed_name("nodoubleunderscore").is_err());
    }

    #[test]
    fn split_takes_first_double_underscore() {
        // Tool name itself contains __ — only split on first occurrence
        let (up, tool) = split_prefixed_name("upstream__tool__with__underscores").unwrap();
        assert_eq!(up, "upstream");
        assert_eq!(tool, "tool__with__underscores");
    }

    // -----------------------------------------------------------------------
    // apply_filter
    // -----------------------------------------------------------------------

    fn config_with_filter(mode: FilterMode, patterns: &[&str]) -> UpstreamMcpServer {
        UpstreamMcpServer {
            id: "test".to_string(),
            name: "test".to_string(),
            transport: UpstreamTransport::Http {
                url: "http://localhost/mcp".to_string(),
            },
            enabled: true,
            timeout_secs: 10,
            headers: vec![],
            tool_filter: Some(ToolFilter {
                mode,
                patterns: patterns.iter().map(|s| s.to_string()).collect(),
            }),
            auth: None,
        }
    }

    #[test]
    fn filter_no_filter_allows_all() {
        let cfg = http_server_config("s", "http://x");
        assert!(apply_filter("anything", &cfg));
    }

    #[test]
    fn filter_allow_exact_match() {
        let cfg = config_with_filter(FilterMode::Allow, &["read_file"]);
        assert!(apply_filter("read_file", &cfg));
        assert!(!apply_filter("write_file", &cfg));
    }

    #[test]
    fn filter_allow_glob_prefix() {
        let cfg = config_with_filter(FilterMode::Allow, &["read_*"]);
        assert!(apply_filter("read_file", &cfg));
        assert!(apply_filter("read_dir", &cfg));
        assert!(!apply_filter("write_file", &cfg));
    }

    #[test]
    fn filter_deny_blocks_match() {
        let cfg = config_with_filter(FilterMode::Deny, &["dangerous_*"]);
        assert!(!apply_filter("dangerous_rm", &cfg));
        assert!(apply_filter("safe_read", &cfg));
    }

    // -----------------------------------------------------------------------
    // aggregated_tools
    // -----------------------------------------------------------------------

    fn make_tool_def(name: &str) -> UpstreamToolDef {
        UpstreamToolDef {
            original_name: name.to_string(),
            definition: serde_json::json!({
                "name": name,
                "description": "test tool",
                "inputSchema": { "type": "object", "properties": {} }
            }),
        }
    }

    /// Wait until the first upstream reports `status` (setup bound, not the behaviour under test).
    async fn wait_for_upstream_status(registry: &UpstreamRegistry, status: &str) {
        tokio::time::timeout(Duration::from_secs(60), async {
            while registry.status_snapshot()["upstreams"][0]["status"] != status {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("upstream never reached {status}"));
    }

    fn ready_entry(name: &str, tools: Vec<UpstreamToolDef>) -> (String, Arc<UpstreamEntry>) {
        let config = http_server_config(name, "http://example.com/mcp");
        // Build a dummy HTTP client (won't be called in aggregation tests)
        let client = HttpMcpClient::new(
            name.to_string(),
            "http://example.com/mcp".to_string(),
            10,
            false,
        );
        let entry = Arc::new(UpstreamEntry::new(
            config,
            UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(client))),
        ));
        *entry.tools.write() = tools;
        *entry.status.write() = UpstreamStatus::Ready;
        (name.to_string(), entry)
    }

    #[test]
    fn aggregated_tools_empty_when_no_upstreams() {
        let registry = UpstreamRegistry::new();
        assert_eq!(registry.aggregated_tools(), [] as [serde_json::Value; 0]);
    }

    #[test]
    fn aggregated_tools_prefixes_names() {
        let registry = UpstreamRegistry::new();
        let (name, entry) = ready_entry("myserver", vec![make_tool_def("do_thing")]);
        registry.entries.insert(name, entry);

        let tools = registry.aggregated_tools();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "myserver__do_thing");
    }

    #[test]
    fn aggregated_tools_preserve_upstream_description_without_tuic_preamble() {
        let registry = UpstreamRegistry::new();
        let mut tool = make_tool_def("do_thing");
        tool.definition["description"] =
            Value::String("Search the upstream index once.".to_string());
        let (name, entry) = ready_entry("myserver", vec![tool]);
        registry.entries.insert(name, entry);

        let tools = registry.aggregated_tools();
        assert_eq!(tools.len(), 1);
        let desc = tools[0]["description"].as_str().unwrap();
        assert_eq!(desc, "Search the upstream index once.");
        assert!(!desc.contains("TUICommander"));
        assert!(!desc.contains("TUIC Protocol"));
        assert!(!desc.contains("Required Output Markers"));
    }

    #[test]
    fn aggregated_tools_merges_multiple_upstreams() {
        let registry = UpstreamRegistry::new();
        let (n1, e1) = ready_entry("alpha", vec![make_tool_def("tool_a")]);
        let (n2, e2) = ready_entry("beta", vec![make_tool_def("tool_b")]);
        registry.entries.insert(n1, e1);
        registry.entries.insert(n2, e2);

        let tools = registry.aggregated_tools();
        assert_eq!(tools.len(), 2);
        let names: Vec<String> = tools
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        assert!(names.contains(&"alpha__tool_a".to_string()));
        assert!(names.contains(&"beta__tool_b".to_string()));
    }

    #[test]
    fn aggregated_tools_skips_non_ready() {
        let registry = UpstreamRegistry::new();
        let (name, entry) = ready_entry("offline", vec![make_tool_def("tool")]);
        *entry.status.write() = UpstreamStatus::Failed;
        registry.entries.insert(name, entry);

        assert_eq!(registry.aggregated_tools(), [] as [serde_json::Value; 0]);
    }

    /// A health flap must not look like a vanished server: the tools stay listed
    /// while the circuit is open. Catches `tools/list` dropping an upstream on
    /// every flap, which clients report as "MCP server disconnected".
    #[test]
    fn aggregated_tools_keeps_tools_of_a_circuit_open_upstream() {
        let registry = UpstreamRegistry::new();
        let (name, entry) = ready_entry("flappy", vec![make_tool_def("tool")]);
        *entry.status.write() = UpstreamStatus::CircuitOpen;
        registry.entries.insert(name, entry);

        let tools = registry.aggregated_tools();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "flappy__tool");
    }

    /// A call while the circuit is open says the upstream is temporarily
    /// unavailable and worth retrying, not that TUIC lost it.
    #[tokio::test]
    async fn proxy_tool_call_on_an_open_circuit_says_retry() {
        let registry = UpstreamRegistry::new();
        let (name, entry) = ready_entry("flappy", vec![make_tool_def("tool")]);
        for _ in 0..CB_THRESHOLD {
            entry.cb.record_failure();
        }
        assert!(entry.cb.is_open(), "setup: the breaker must be open");
        *entry.status.write() = UpstreamStatus::CircuitOpen;
        registry.entries.insert(name, entry);

        let err = registry
            .proxy_tool_call("flappy__tool", serde_json::json!({}))
            .await
            .expect_err("open circuit must refuse the call");
        assert!(err.contains("temporarily unavailable"), "{err}");
        assert!(err.contains("retry"), "{err}");
    }

    /// `circuit_open` is a transient health state: it must reach the event bus
    /// but never make clients refetch `tools/list`.
    #[test]
    fn circuit_open_status_change_does_not_signal_tools_changed() {
        let registry = UpstreamRegistry::new();
        let (tx, mut rx) = tokio::sync::broadcast::channel::<()>(4);
        registry.set_mcp_tools_tx(tx);

        registry.emit_status_change("flappy", "circuit_open");
        assert!(
            rx.try_recv().is_err(),
            "circuit_open must not emit list_changed"
        );

        registry.emit_status_change("flappy", "failed");
        assert!(
            rx.try_recv().is_ok(),
            "failed removes the tools and must emit it"
        );
    }

    /// The health tick that finds an upstream down changes nothing in
    /// `tools/list`: Ready → circuit_open sends no signal. The recovery
    /// direction is covered by
    /// `circuit_open_recovery_with_renamed_tool_signals_tools_changed`.
    #[tokio::test]
    async fn health_flap_does_not_signal_tools_changed() {
        let registry = UpstreamRegistry::new();
        let bus = crate::app_event_bus::AppEventBus::new(16);
        let mut events = bus.subscribe();
        registry.set_event_bus(bus);
        let (tx, mut rx) = tokio::sync::broadcast::channel::<()>(4);
        registry.set_mcp_tools_tx(tx);
        // Nothing listens on port 1, so the probe fails.
        let config = http_server_config("flappy", "http://127.0.0.1:1/mcp");
        let client = HttpMcpClient::new(
            "flappy".to_string(),
            "http://127.0.0.1:1/mcp".to_string(),
            2,
            false,
        );
        let entry = Arc::new(UpstreamEntry::new(
            config,
            UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(client))),
        ));
        *entry.tools.write() = vec![make_tool_def("tool")];
        *entry.status.write() = UpstreamStatus::Ready;
        registry.entries.insert("flappy".to_string(), entry);

        run_health_checks(&registry).await;
        tokio::time::timeout(Duration::from_secs(30), events.recv())
            .await
            .expect("the failed probe must publish a status change")
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(
            registry.status_snapshot()["upstreams"][0]["status"],
            "circuit_open"
        );
        assert!(
            rx.try_recv().is_err(),
            "Ready → circuit_open leaves tools/list unchanged"
        );
        assert_eq!(registry.aggregated_tools().len(), 1);
    }

    /// A dead upstream that already reached `Failed` stays `Failed` when its
    /// recovery probe fails. Catches the failed probe moving it to CircuitOpen,
    /// which re-lists the dead tools and sends list_changed, and the later
    /// CircuitOpen → Failed step that removes them again: every ~13 minutes
    /// Claude Code reported "MCP server disconnected" for all proxied tools.
    #[tokio::test]
    async fn failed_upstream_stays_hidden_when_its_recovery_probe_fails() {
        let registry = UpstreamRegistry::new();
        let bus = crate::app_event_bus::AppEventBus::new(16);
        let mut events = bus.subscribe();
        registry.set_event_bus(bus);
        let (tx, mut rx) = tokio::sync::broadcast::channel::<()>(16);
        registry.set_mcp_tools_tx(tx);
        // Nothing listens on port 1, so every probe fails.
        let config = http_server_config("dead", "http://127.0.0.1:1/mcp");
        let client = HttpMcpClient::new(
            "dead".to_string(),
            "http://127.0.0.1:1/mcp".to_string(),
            2,
            false,
        );
        let entry = Arc::new(UpstreamEntry::new(
            config,
            UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(client))),
        ));
        *entry.tools.write() = vec![make_tool_def("tool")];
        exhaust(&entry.cb);
        *entry.status.write() = UpstreamStatus::Failed;
        registry
            .entries
            .insert("dead".to_string(), Arc::clone(&entry));

        // The first probe after the backoff and three further ones.
        for probe in 1..=4 {
            entry.cb.state.lock().open_until = Some(Instant::now() - Duration::from_secs(1));
            run_health_checks(&registry).await;
            tokio::time::timeout(Duration::from_secs(30), events.recv())
                .await
                .unwrap_or_else(|_| panic!("probe {probe} must publish its status"))
                .unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(
                registry.status("dead"),
                Some(UpstreamStatus::Failed),
                "probe {probe}: a failed probe must keep the upstream Failed"
            );
            assert!(
                registry.aggregated_tools().is_empty(),
                "probe {probe}: a Failed upstream must not list its tools"
            );
            assert!(
                rx.try_recv().is_err(),
                "probe {probe}: a failed probe must not send list_changed"
            );
            assert!(
                !should_probe(&UpstreamStatus::Failed, &entry.cb),
                "probe {probe}: the failed probe must re-arm the Failed backoff"
            );
        }
    }

    /// An upstream that comes back from an open circuit with a different tool
    /// set must still signal, even when the tool count is unchanged. Catches the
    /// recovery path comparing only counts: clients and the search index keep a
    /// renamed tool that no longer exists and never learn the new name.
    /// A second flap that comes back with the same tools must stay silent:
    /// catches a recovery that signals unconditionally, which makes clients
    /// drop the upstream's tools on every flap.
    #[tokio::test]
    async fn circuit_open_recovery_with_renamed_tool_signals_tools_changed() {
        let fixture = fixture_server();
        let mut config = http_server_config_disabled("renamed", "");
        config.transport = UpstreamTransport::Stdio {
            command: fixture.to_string_lossy().into_owned(),
            args: vec!["env-tool-name".into()],
            env: [("TUIC_TEST_ENV_VAR".to_string(), "new_name".to_string())].into(),
            cwd: None,
        };
        let registry = UpstreamRegistry::new();
        registry.connect_upstream(config, None).await.unwrap();
        let entry = Arc::clone(registry.entries.get("renamed").unwrap().value());
        // Listed while open with the tool set from before the outage; backoff expired.
        *entry.tools.write() = vec![make_tool_def("old_name")];
        *entry.status.write() = UpstreamStatus::CircuitOpen;
        assert!(!entry.cb.is_open(), "setup: the probe must run");
        let (tx, mut rx) = tokio::sync::broadcast::channel::<()>(4);
        registry.set_mcp_tools_tx(tx);

        run_health_checks(&registry).await;
        wait_for_upstream_status(&registry, "ready").await;

        assert_eq!(registry.aggregated_tools()[0]["name"], "renamed__new_name");
        // The status is written before the signal is sent: wait, do not poll once.
        assert!(
            tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .is_ok(),
            "a recovered upstream whose tools changed must emit list_changed"
        );

        // Same flap again, the tools this time unchanged.
        *entry.status.write() = UpstreamStatus::CircuitOpen;
        run_health_checks(&registry).await;
        wait_for_upstream_status(&registry, "ready").await;
        assert!(
            tokio::time::timeout(Duration::from_millis(500), rx.recv())
                .await
                .is_err(),
            "a recovery with identical tools must not emit list_changed"
        );
        registry.disconnect_upstream("renamed").unwrap();
    }

    #[test]
    fn aggregated_tools_applies_deny_filter() {
        let registry = UpstreamRegistry::new();
        let config = config_with_filter(FilterMode::Deny, &["secret_*"]);
        let name = config.name.clone(); // "test"
        let client = HttpMcpClient::new(name.clone(), "http://x/mcp".to_string(), 10, false);
        let entry = Arc::new(UpstreamEntry::new(
            config,
            UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(client))),
        ));
        *entry.tools.write() = vec![make_tool_def("secret_key"), make_tool_def("safe_read")];
        *entry.status.write() = UpstreamStatus::Ready;
        registry.entries.insert(name.clone(), entry);

        let tools = registry.aggregated_tools();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], format!("{name}__safe_read"));
    }

    // -----------------------------------------------------------------------
    // proxy_tool_call filter enforcement
    // -----------------------------------------------------------------------

    /// With the Speakeasy `call_tool` meta-tool, agents can invoke any upstream
    /// tool by exact name — discovery no longer gates dispatch. The filter
    /// must therefore be re-checked on the call path, otherwise a known denied
    /// tool name bypasses the allow/deny list.
    #[tokio::test]
    async fn proxy_tool_call_rejects_denied_tool_by_name() {
        let registry = UpstreamRegistry::new();
        let config = config_with_filter(FilterMode::Deny, &["secret_*"]);
        let name = config.name.clone();
        let client = HttpMcpClient::new(name.clone(), "http://x/mcp".to_string(), 10, false);
        let entry = Arc::new(UpstreamEntry::new(
            config,
            UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(client))),
        ));
        *entry.tools.write() = vec![make_tool_def("secret_key"), make_tool_def("safe_read")];
        *entry.status.write() = UpstreamStatus::Ready;
        registry.entries.insert(name.clone(), entry);

        let err = registry
            .proxy_tool_call(&format!("{name}__secret_key"), serde_json::json!({}))
            .await
            .expect_err("denied tool must be blocked at call time");
        assert!(
            err.contains("blocked by its allow/deny filter"),
            "unexpected error: {err}"
        );
    }

    // -----------------------------------------------------------------------
    // CircuitBreaker
    // -----------------------------------------------------------------------

    #[test]
    fn cb_starts_closed() {
        let cb = CircuitBreaker::new();
        assert!(!cb.is_open());
    }

    #[test]
    fn cb_opens_after_threshold() {
        let cb = CircuitBreaker::new();
        for _ in 0..CB_THRESHOLD {
            cb.record_failure();
        }
        assert!(cb.is_open());
    }

    #[test]
    fn cb_resets_on_success() {
        let cb = CircuitBreaker::new();
        for _ in 0..CB_THRESHOLD {
            cb.record_failure();
        }
        cb.record_success();
        assert!(!cb.is_open());
        assert_eq!(cb.state.lock().failure_count, 0);
    }

    #[test]
    fn cb_exhausts_after_max_retries() {
        let cb = CircuitBreaker::new();
        // Each "cycle" = CB_THRESHOLD failures to open the circuit (retry_count += 1).
        // After opening, failure_count resets to 0, so the next cycle needs
        // CB_THRESHOLD fresh failures. Exhaustion fires when retry_count > CB_MAX_RETRIES.
        for cycle in 1..=(CB_MAX_RETRIES + 1) {
            // Clear backoff so we can record new failures
            cb.state.lock().open_until = None;
            for j in 0..CB_THRESHOLD {
                let exhausted = cb.record_failure();
                let should_exhaust = cycle > CB_MAX_RETRIES && j == CB_THRESHOLD - 1;
                assert_eq!(exhausted, should_exhaust, "cycle {cycle}, failure {j}");
            }
        }
    }

    #[test]
    fn cb_resets_failure_count_on_open() {
        let cb = CircuitBreaker::new();
        // Accumulate CB_THRESHOLD failures to open the circuit
        for _ in 0..CB_THRESHOLD {
            cb.record_failure();
        }
        assert!(cb.is_open());
        // failure_count should be reset so the next half-open window
        // gets CB_THRESHOLD fresh attempts before re-opening
        assert_eq!(cb.state.lock().failure_count, 0);
    }

    /// Drive a breaker all the way to exhaustion (the `Failed` transition).
    fn exhaust(cb: &CircuitBreaker) {
        for cycle in 1..=(CB_MAX_RETRIES + 1) {
            cb.state.lock().open_until = None;
            for _ in 0..CB_THRESHOLD {
                if cb.record_failure() {
                    return;
                }
            }
            assert!(cycle <= CB_MAX_RETRIES, "should have exhausted by now");
        }
    }

    // -----------------------------------------------------------------------
    // Health-check probe scheduling (F61)
    // -----------------------------------------------------------------------

    /// A permanently dead upstream used to be re-probed on every 60s tick while a
    /// merely flaky one was throttled — the backoff applied to the recoverable
    /// case and not to the hopeless one. Exhaustion must arm a backoff at least as
    /// long as the worst CircuitOpen one, and the probe must honour it.
    #[test]
    fn a_failed_upstream_is_throttled_at_least_as_hard_as_a_circuit_open_one() {
        let cb = CircuitBreaker::new();
        exhaust(&cb);
        assert!(
            cb.is_open(),
            "exhaustion must leave a backoff armed, not clear the field"
        );
        assert!(
            !should_probe(&UpstreamStatus::Failed, &cb),
            "a Failed upstream must respect its backoff"
        );

        let remaining = cb
            .state
            .lock()
            .open_until
            .map(|until| until.saturating_duration_since(Instant::now()))
            .expect("open_until must be set");
        assert!(
            remaining.as_millis() as f64 >= CB_MAX_MS,
            "Failed backoff {remaining:?} must be at least the CircuitOpen cap of {CB_MAX_MS}ms"
        );
    }

    /// Recovery after sleep/wake or a transient outage still has to happen — the
    /// backoff delays the probe, it does not cancel it.
    #[test]
    fn a_failed_upstream_is_probed_again_once_its_backoff_expires() {
        let cb = CircuitBreaker::new();
        exhaust(&cb);
        cb.state.lock().open_until = Some(Instant::now() - Duration::from_secs(1));
        assert!(should_probe(&UpstreamStatus::Failed, &cb));
    }

    #[test]
    fn probe_skips_states_that_wait_on_the_user() {
        let cb = CircuitBreaker::new();
        assert!(should_probe(&UpstreamStatus::Ready, &cb));
        assert!(should_probe(&UpstreamStatus::Connecting, &cb));
        assert!(should_probe(&UpstreamStatus::CircuitOpen, &cb));
        assert!(!should_probe(&UpstreamStatus::Disabled, &cb));
        assert!(!should_probe(&UpstreamStatus::NeedsAuth, &cb));
        assert!(!should_probe(&UpstreamStatus::Authenticating, &cb));
    }

    // -----------------------------------------------------------------------
    // connect / disconnect (sync parts only — async parts use tokio)
    // -----------------------------------------------------------------------

    #[test]
    fn disconnect_returns_err_for_unknown() {
        let registry = UpstreamRegistry::new();
        assert!(registry.disconnect_upstream("unknown").is_err());
    }

    #[tokio::test]
    async fn connect_disabled_upstream_stays_disabled() {
        let registry = UpstreamRegistry::new();
        // Use a non-existent URL — disabled so initialize is never called
        let cfg = http_server_config_disabled("disabled", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(cfg, None).await.unwrap();

        assert_eq!(registry.status("disabled"), Some(UpstreamStatus::Disabled));
    }

    #[tokio::test]
    async fn connect_duplicate_returns_err() {
        let registry = UpstreamRegistry::new();
        let cfg1 = http_server_config_disabled("dup", "http://127.0.0.1:1/mcp");
        let cfg2 = http_server_config_disabled("dup", "http://127.0.0.1:2/mcp");
        registry.connect_upstream(cfg1, None).await.unwrap();
        assert!(registry.connect_upstream(cfg2, None).await.is_err());
    }

    #[tokio::test]
    async fn connect_self_referential_rejected() {
        let registry = UpstreamRegistry::new();
        let cfg = http_server_config("self", "http://127.0.0.1:9999/mcp");
        let err = registry
            .connect_upstream(cfg, Some(9999))
            .await
            .unwrap_err();
        assert!(err.contains("circular"), "got: {err}");
    }

    #[tokio::test]
    async fn disconnect_after_connect() {
        let registry = UpstreamRegistry::new();
        let cfg = http_server_config_disabled("toremove", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(cfg, None).await.unwrap();
        assert!(registry.status("toremove").is_some());
        registry.disconnect_upstream("toremove").unwrap();
        assert!(registry.status("toremove").is_none());
    }

    #[tokio::test]
    async fn await_initial_settle_fast_when_complete_and_idle() {
        // Boot finished, nothing connecting → first tools/list must not block.
        let registry = UpstreamRegistry::new();
        registry.mark_initial_connect_complete();
        let start = tokio::time::Instant::now();
        registry
            .await_initial_settle(std::time::Duration::from_secs(5))
            .await;
        assert!(
            start.elapsed() < std::time::Duration::from_millis(100),
            "no connecting upstreams → settle immediately"
        );
    }

    #[tokio::test]
    async fn await_initial_settle_times_out_then_latches() {
        // auto-connect never completes (e.g. wedged) → tools/list must still be
        // served after the bounded timeout, and the latch makes later calls free.
        let registry = UpstreamRegistry::new();
        let start = tokio::time::Instant::now();
        registry
            .await_initial_settle(std::time::Duration::from_millis(150))
            .await;
        assert!(
            start.elapsed() >= std::time::Duration::from_millis(150),
            "must wait out the timeout before serving"
        );
        let second = tokio::time::Instant::now();
        registry
            .await_initial_settle(std::time::Duration::from_secs(5))
            .await;
        assert!(
            second.elapsed() < std::time::Duration::from_millis(50),
            "latch set after first wait → subsequent calls are no-ops"
        );
    }

    #[tokio::test]
    async fn disconnect_emits_tools_changed_signal() {
        // Regression: toggling an upstream off in McpPopup must invalidate the
        // MCP client's cached tool list. The signal is what the SSE
        // `notifications/tools/list_changed` stream is wired to.
        let registry = UpstreamRegistry::new();
        let (tx, mut rx) = tokio::sync::broadcast::channel::<()>(4);
        registry.set_mcp_tools_tx(tx);

        let cfg = http_server_config_disabled("toggle-off", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(cfg, None).await.unwrap();
        // connect of a disabled upstream skips initialize and emits no signal
        assert!(
            rx.try_recv().is_err(),
            "no signal expected from disabled connect"
        );

        registry.disconnect_upstream("toggle-off").unwrap();

        assert!(
            rx.try_recv().is_ok(),
            "disconnect_upstream must emit mcp_tools_changed so connected MCP clients refresh"
        );
    }

    #[tokio::test]
    async fn registry_respawns_an_exited_stdio_upstream() {
        // Catches health checks treating a dead child as a failing endpoint forever.
        let fixture = fixture_server();
        let mut config = http_server_config("respawn", "");
        config.transport = UpstreamTransport::Stdio {
            command: fixture.to_string_lossy().into_owned(),
            args: vec!["crash-on-call".into()],
            env: Default::default(),
            cwd: None,
        };
        let registry = UpstreamRegistry::new();
        let (tx, mut rx) = tokio::sync::broadcast::channel(16);
        registry.set_mcp_tools_tx(tx);
        registry.connect_upstream(config, None).await.unwrap();
        tokio::time::timeout(Duration::from_secs(60), rx.recv())
            .await
            .unwrap()
            .unwrap();
        let before = registry
            .proxy_tool_call("respawn__probe", serde_json::json!({}))
            .await
            .unwrap();
        let crash = registry
            .proxy_tool_call("respawn__probe", serde_json::json!({"crash": true}))
            .await;
        assert!(crash.unwrap_err().contains("closed stdout"));
        for _ in 0..2 {
            assert!(
                registry
                    .proxy_tool_call("respawn__probe", serde_json::json!({}))
                    .await
                    .is_err()
            );
        }
        wait_for_upstream_status(&registry, "circuit_open").await;
        assert_eq!(
            registry.status_snapshot()["upstreams"][0]["status"],
            "circuit_open"
        );
        // The production health interval is 60s; respect the real 5s spawn limiter
        // without changing its state or manufacturing a dead client.
        tokio::time::sleep(Duration::from_secs(5)).await;
        run_health_checks(&registry).await;
        wait_for_upstream_status(&registry, "ready").await;
        assert_eq!(
            registry.status_snapshot()["upstreams"][0]["status"],
            "ready",
            "health tick must respawn the exited child without manual reconnect"
        );
        assert!(registry.status_snapshot()["upstreams"][0]["last_error"].is_null());
        let after = registry
            .proxy_tool_call("respawn__probe", serde_json::json!({}))
            .await
            .unwrap();
        assert_ne!(
            before["content"][0]["text"], after["content"][0]["text"],
            "the response must come from a fresh process"
        );
        assert_eq!(registry.aggregated_tools().len(), 1);
        registry.disconnect_upstream("respawn").unwrap();
    }

    // Catches: the health tick never re-initializing a lost HTTP session, so an
    // upstream that restarted (404 on the old session) stays Failed forever.
    #[tokio::test]
    async fn health_tick_re_initializes_a_session_the_upstream_forgot() {
        use axum::{
            Json, http::HeaderMap, http::StatusCode, response::IntoResponse, routing::post,
        };
        let app = axum::Router::new().route(
            "/mcp",
            post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                let id = body["id"].clone();
                let method = body["method"].as_str().unwrap_or("").to_owned();
                let session = headers
                    .get("mcp-session-id")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                match method.as_str() {
                    "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
                    "initialize" => (
                        [("mcp-session-id", "fresh")],
                        Json(serde_json::json!({"jsonrpc":"2.0","id":id,"result":{}})),
                    )
                        .into_response(),
                    // The restarted server only knows the session it just issued.
                    _ if session.as_deref() == Some("fresh") => Json(serde_json::json!({
                        "jsonrpc":"2.0","id":id,
                        "result":{"tools":[{"name":"t","inputSchema":{"type":"object"}}]}
                    }))
                    .into_response(),
                    _ => StatusCode::NOT_FOUND.into_response(),
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let registry = UpstreamRegistry::new();
        let config = http_server_config("restarted", &url);
        let mut client = HttpMcpClient::new("restarted".to_string(), url, 5, false);
        client.set_session_id_for_test("stale");
        let entry = Arc::new(UpstreamEntry::new(
            config,
            UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(client))),
        ));
        *entry.status.write() = UpstreamStatus::Ready;
        registry
            .entries
            .insert("restarted".to_string(), Arc::clone(&entry));

        run_health_checks(&registry).await;
        // The probe fails once on the stale session and must repair it in the same tick.
        tokio::time::timeout(Duration::from_secs(30), async {
            while entry.tools.read().is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the probe must re-initialize and list the tools");
        assert_eq!(registry.status("restarted"), Some(UpstreamStatus::Ready));
        assert!(entry.last_error.read().is_none());
    }

    #[tokio::test]
    async fn health_check_failure_records_last_error() {
        // Regression: the Err arm of the health check must bind the error, log it,
        // and write entry.last_error so the failure reason surfaces in the status
        // snapshot the UI reads. Previously the error was discarded (Err(_)), leaving
        // stale/empty diagnostics after an upstream went down.
        let registry = UpstreamRegistry::new();
        let name = "unreachable".to_string();
        // Loopback port 1 refuses connections fast → deterministic health-check failure.
        let url = "http://127.0.0.1:1/mcp";
        let config = http_server_config(&name, url);
        let client = HttpMcpClient::new(name.clone(), url.to_string(), 2, false);
        let entry = Arc::new(UpstreamEntry::new(
            config,
            UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(client))),
        ));
        *entry.status.write() = UpstreamStatus::Ready;
        assert!(
            entry.last_error.read().is_none(),
            "precondition: no error recorded yet"
        );
        registry.entries.insert(name.clone(), Arc::clone(&entry));

        // run_health_checks spawns a detached probe task; poll until it records.
        run_health_checks(&registry).await;
        let mut recorded = None;
        for _ in 0..100 {
            if let Some(e) = entry.last_error.read().clone() {
                recorded = Some(e);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let recorded = recorded.expect("health-check failure must record last_error");
        assert!(
            !recorded.is_empty(),
            "recorded error must be non-empty: {recorded}"
        );

        // The failure reason must be visible in the status snapshot the UI reads.
        let snap = registry.status_snapshot();
        let upstream = &snap["upstreams"][0];
        assert_eq!(upstream["name"], name);
        assert_eq!(
            upstream["last_error"].as_str(),
            Some(recorded.as_str()),
            "snapshot must surface the recorded failure reason"
        );
    }

    // -----------------------------------------------------------------------
    // Authenticating state
    // -----------------------------------------------------------------------

    #[test]
    fn status_snapshot_includes_authenticating() {
        let registry = UpstreamRegistry::new();
        let (name, entry) = ready_entry("auth-test", vec![]);
        *entry.status.write() = UpstreamStatus::Authenticating;
        registry.entries.insert(name, entry);

        let snap = registry.status_snapshot();
        let upstreams = snap["upstreams"].as_array().unwrap();
        assert_eq!(upstreams.len(), 1);
        assert_eq!(upstreams[0]["status"], "authenticating");
    }

    #[test]
    fn aggregated_tools_skips_authenticating() {
        let registry = UpstreamRegistry::new();
        let (name, entry) = ready_entry("auth-skip", vec![make_tool_def("tool")]);
        *entry.status.write() = UpstreamStatus::Authenticating;
        registry.entries.insert(name, entry);

        assert_eq!(registry.aggregated_tools(), [] as [serde_json::Value; 0]);
    }

    #[tokio::test]
    async fn proxy_tool_call_rejects_authenticating_with_32001() {
        let registry = UpstreamRegistry::new();
        let config = http_server_config_disabled("auth-block", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(config, None).await.unwrap();
        // Transition to Authenticating
        if let Some(entry) = registry.entries.get("auth-block") {
            *entry.status.write() = UpstreamStatus::Authenticating;
        }

        let err = registry
            .proxy_tool_call("auth-block__some_tool", serde_json::json!({}))
            .await
            .expect_err("should reject during auth");
        assert!(
            err.contains("-32001"),
            "expected -32001 error code, got: {err}"
        );
        assert!(
            err.contains("OAuth authentication"),
            "expected auth message, got: {err:?}"
        );
    }

    // -----------------------------------------------------------------------
    // OAuth integration (#1197)
    // -----------------------------------------------------------------------

    #[test]
    fn set_oauth_flow_manager_stores_weak_ref() {
        let registry = UpstreamRegistry::new();
        assert!(registry.oauth_flow().is_none());

        let flow = Arc::new(crate::mcp_oauth::flow::OAuthFlowManager::new());
        registry.set_oauth_flow_manager(flow.clone());
        assert!(registry.oauth_flow().is_some());

        // Dropping the only strong ref makes the weak upgrade return None.
        drop(flow);
        assert!(registry.oauth_flow().is_none());
    }

    // -----------------------------------------------------------------------
    // Consent gate (#1267-d522): auto-detected NeedsOAuth must NOT open the
    // browser; it parks the upstream in NeedsAuth awaiting a user click.
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn mark_entry_needs_auth_transitions_to_needs_auth() {
        let registry = UpstreamRegistry::new();
        let cfg = http_server_config_disabled("needs-auth-1", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(cfg, None).await.unwrap();
        let entry = Arc::clone(registry.entries.get("needs-auth-1").unwrap().value());

        let tx = crate::app_event_bus::AppEventBus::new(4);
        let mut rx = tx.subscribe();
        super::mark_entry_needs_auth(&entry, "needs-auth-1", Some(&tx));

        assert_eq!(*entry.status.read(), UpstreamStatus::NeedsAuth);
        match rx.recv().await.expect("status event") {
            crate::state::AppEvent::UpstreamStatusChanged { name, status } => {
                assert_eq!(name, "needs-auth-1");
                assert_eq!(status, "needs_auth");
            }
            other => panic!("expected UpstreamStatusChanged, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn mark_entry_needs_auth_is_idempotent() {
        let registry = UpstreamRegistry::new();
        let cfg = http_server_config_disabled("needs-auth-idem", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(cfg, None).await.unwrap();
        let entry = Arc::clone(registry.entries.get("needs-auth-idem").unwrap().value());
        *entry.status.write() = UpstreamStatus::NeedsAuth;

        let tx = crate::app_event_bus::AppEventBus::new(4);
        let mut rx = tx.subscribe();
        super::mark_entry_needs_auth(&entry, "needs-auth-idem", Some(&tx));

        // Second call on an already-NeedsAuth entry must be silent.
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn mark_entry_needs_auth_noop_when_already_authenticating() {
        // A user-initiated flow in progress must not be downgraded to NeedsAuth
        // by a concurrent auto-detection path.
        let registry = UpstreamRegistry::new();
        let cfg = http_server_config_disabled("needs-auth-active", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(cfg, None).await.unwrap();
        let entry = Arc::clone(registry.entries.get("needs-auth-active").unwrap().value());
        *entry.status.write() = UpstreamStatus::Authenticating;

        let tx = crate::app_event_bus::AppEventBus::new(4);
        let mut rx = tx.subscribe();
        super::mark_entry_needs_auth(&entry, "needs-auth-active", Some(&tx));

        assert_eq!(*entry.status.read(), UpstreamStatus::Authenticating);
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn proxy_tool_call_rejects_needs_auth_with_32001() {
        let registry = UpstreamRegistry::new();
        let config = http_server_config_disabled("needs-auth-block", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(config, None).await.unwrap();
        if let Some(entry) = registry.entries.get("needs-auth-block") {
            *entry.status.write() = UpstreamStatus::NeedsAuth;
        }

        let err = registry
            .proxy_tool_call("needs-auth-block__some_tool", serde_json::json!({}))
            .await
            .expect_err("should reject while awaiting user consent");
        assert!(
            err.contains("-32001"),
            "expected -32001 error code, got: {err}"
        );
        assert!(
            err.contains("OAuth authentication"),
            "expected auth message, got: {err:?}"
        );
    }

    #[test]
    fn status_snapshot_serializes_needs_auth() {
        let registry = UpstreamRegistry::new();
        let (name, entry) = ready_entry("needs-auth-snap", vec![]);
        *entry.status.write() = UpstreamStatus::NeedsAuth;
        registry.entries.insert(name, entry);

        let snap = registry.status_snapshot();
        let upstreams = snap["upstreams"].as_array().unwrap();
        assert_eq!(upstreams[0]["status"], "needs_auth");
    }

    #[tokio::test]
    async fn on_oauth_complete_transitions_to_connecting() {
        let registry = UpstreamRegistry::new();
        let cfg = http_server_config_disabled("auth-done", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(cfg, None).await.unwrap();
        {
            let entry = registry.entries.get("auth-done").unwrap();
            *entry.status.write() = UpstreamStatus::Authenticating;
        }

        registry.on_oauth_complete("auth-done").await.unwrap();
        assert_eq!(
            registry.status("auth-done"),
            Some(UpstreamStatus::Connecting)
        );
    }

    #[tokio::test]
    async fn cancel_authenticating_transitions_to_failed() {
        let registry = UpstreamRegistry::new();
        let cfg = http_server_config_disabled("cancel-auth", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(cfg, None).await.unwrap();
        {
            let entry = registry.entries.get("cancel-auth").unwrap();
            *entry.status.write() = UpstreamStatus::Authenticating;
        }

        let tx = crate::app_event_bus::AppEventBus::new(4);
        let mut rx = tx.subscribe();
        registry.set_event_bus(tx);
        registry.cancel_authenticating("cancel-auth");
        assert_eq!(registry.status("cancel-auth"), Some(UpstreamStatus::Failed));

        match rx.try_recv().unwrap() {
            crate::state::AppEvent::UpstreamStatusChanged { name, status } => {
                assert_eq!(name, "cancel-auth");
                assert_eq!(status, "failed");
            }
            other => panic!("expected UpstreamStatusChanged, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn cancel_authenticating_is_noop_when_not_authenticating() {
        let registry = UpstreamRegistry::new();
        let cfg = http_server_config_disabled("cancel-noop", "http://127.0.0.1:1/mcp");
        registry.connect_upstream(cfg, None).await.unwrap();
        // Default status is Connecting
        let tx = crate::app_event_bus::AppEventBus::new(4);
        let mut rx = tx.subscribe();
        registry.set_event_bus(tx);
        registry.cancel_authenticating("cancel-noop");
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn on_oauth_complete_returns_err_for_unknown_upstream() {
        let registry = UpstreamRegistry::new();
        assert!(registry.on_oauth_complete("nope").await.is_err());
    }

    #[tokio::test]
    async fn upstream_names_lists_all() {
        let registry = UpstreamRegistry::new();
        let c1 = http_server_config_disabled("a", "http://127.0.0.1:1/mcp");
        let c2 = http_server_config_disabled("b", "http://127.0.0.1:2/mcp");
        registry.connect_upstream(c1, None).await.unwrap();
        registry.connect_upstream(c2, None).await.unwrap();
        let mut names = registry.upstream_names();
        names.sort();
        assert_eq!(names, vec!["a", "b"]);
    }

    // -----------------------------------------------------------------------
    // aggregated_tools_for_repo — per-project upstream filtering
    // -----------------------------------------------------------------------

    #[test]
    fn aggregated_tools_for_repo_filters_by_allowlist() {
        let registry = UpstreamRegistry::new();
        let (n1, e1) = ready_entry("server-a", vec![make_tool_def("tool_a")]);
        let (n2, e2) = ready_entry("server-b", vec![make_tool_def("tool_b")]);
        registry.entries.insert(n1, e1);
        registry.entries.insert(n2, e2);

        let allowed = vec!["server-a".to_string()];
        let tools = registry.aggregated_tools_for_repo(Some(&allowed));
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "server-a__tool_a");
    }

    #[test]
    fn aggregated_tools_for_repo_none_returns_all() {
        let registry = UpstreamRegistry::new();
        let (n1, e1) = ready_entry("server-a", vec![make_tool_def("tool_a")]);
        let (n2, e2) = ready_entry("server-b", vec![make_tool_def("tool_b")]);
        registry.entries.insert(n1, e1);
        registry.entries.insert(n2, e2);

        let tools = registry.aggregated_tools_for_repo(None);
        assert_eq!(tools.len(), 2);
    }

    #[test]
    fn aggregated_tools_for_repo_empty_allowlist_returns_none() {
        let registry = UpstreamRegistry::new();
        let (n1, e1) = ready_entry("server-a", vec![make_tool_def("tool_a")]);
        registry.entries.insert(n1, e1);

        let allowed: Vec<String> = vec![];
        let tools = registry.aggregated_tools_for_repo(Some(&allowed));
        assert_eq!(tools, [] as [serde_json::Value; 0]);
    }

    #[tokio::test]
    async fn proxy_tool_call_for_repo_rejects_disabled_upstream() {
        let registry = UpstreamRegistry::new();
        let (name, entry) = ready_entry("blocked-server", vec![make_tool_def("some_tool")]);
        registry.entries.insert(name, entry);

        let allowed = vec!["other-server".to_string()];
        let err = registry
            .proxy_tool_call_for_repo(
                "blocked-server__some_tool",
                Cow::Owned(serde_json::json!({})),
                Some(&allowed),
            )
            .await
            .expect_err("should reject upstream not in allowlist");
        assert_eq!(err.effect, "not_started");
        assert!(
            err.message.contains("not enabled"),
            "expected 'not enabled' message, got: {err:?}"
        );
    }

    #[tokio::test]
    async fn proxy_tool_call_for_repo_none_allows_all() {
        let registry = UpstreamRegistry::new();
        let (name, entry) = ready_entry("any-server", vec![make_tool_def("some_tool")]);
        registry.entries.insert(name, entry);

        // With None allowlist, should NOT reject (will fail at actual call since
        // there's no real upstream, but it should not be a filter error)
        let result = registry
            .proxy_tool_call_for_repo(
                "any-server__some_tool",
                Cow::Owned(serde_json::json!({})),
                None,
            )
            .await;
        // Either Ok (unlikely without real server) or Err that's NOT about filtering
        if let Err(e) = result {
            assert_eq!(e.effect, "unknown");
            assert!(
                !e.message.contains("not enabled"),
                "should not be filtered: {e:?}"
            );
        }
    }

    // -----------------------------------------------------------------------
    // Tool-call failure recovery
    // -----------------------------------------------------------------------

    /// A scripted HTTP upstream that counts `tools/call` effects. After the
    /// effect it answers with a JSON-RPC error that names a connection, or, with
    /// `drop_after_effect`, closes the connection before any response.
    async fn effect_counting_upstream(
        drop_after_effect: bool,
    ) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let effects = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&effects);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let counter = Arc::clone(&counter);
                tokio::spawn(async move {
                    // One request per connection: every response closes it.
                    let mut request = Vec::new();
                    let mut buf = [0u8; 4096];
                    let body = loop {
                        let n = socket.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        request.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&request).into_owned();
                        let Some(end) = text.find("\r\n\r\n") else {
                            continue;
                        };
                        let length = text[..end]
                            .lines()
                            .find_map(|line| {
                                let line = line.to_ascii_lowercase();
                                line.strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if text.len() >= end + 4 + length {
                            break text[end + 4..end + 4 + length].to_string();
                        }
                    };
                    let request: Value = serde_json::from_str(&body).unwrap();
                    let id = request["id"].clone();
                    let reply = match request["method"].as_str() {
                        Some("initialize") => {
                            serde_json::json!({"jsonrpc":"2.0","id":id,"result":{}})
                        }
                        Some("tools/list") => {
                            serde_json::json!({"jsonrpc":"2.0","id":id,"result":{"tools":[]}})
                        }
                        Some("tools/call") => {
                            counter.fetch_add(1, Ordering::SeqCst);
                            if drop_after_effect {
                                return;
                            }
                            serde_json::json!({"jsonrpc":"2.0","id":id,"error":{
                                "code":-32000,"message":"connection lost after updating item"
                            }})
                        }
                        _ => {
                            let _ = socket
                                .write_all(b"HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                                .await;
                            return;
                        }
                    };
                    let reply = reply.to_string();
                    let response = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nmcp-session-id: s1\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        (url, effects)
    }

    // Catches a replay of a tool that already ran (story 3311-3925): an upstream
    // error that mentions a connection, or a connection lost after the request
    // was sent, says nothing about whether the tool ran, so it is never retried.
    #[tokio::test]
    async fn a_failed_http_tool_call_is_never_replayed() {
        for drop_after_effect in [false, true] {
            let (url, effects) = effect_counting_upstream(drop_after_effect).await;
            let registry = UpstreamRegistry::new();
            let client = HttpMcpClient::new("counter".to_string(), url.clone(), 5, false);
            let entry = Arc::new(UpstreamEntry::new(
                http_server_config("counter", &url),
                UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(client))),
            ));
            *entry.status.write() = UpstreamStatus::Ready;
            registry.entries.insert("counter".to_string(), entry);

            let result = registry
                .proxy_tool_call("counter__update", serde_json::json!({}))
                .await;

            assert!(result.is_err(), "drop_after_effect={drop_after_effect}");
            assert_eq!(
                effects.load(Ordering::SeqCst),
                1,
                "the tool ran more than once (drop_after_effect={drop_after_effect})"
            );
        }
    }

    // A server that rejects an old session with 400 still needs a handshake,
    // but that handshake must not resend the failed tool call.
    async fn session_repair_fixture(challenge: bool) -> (UpstreamRegistry, Arc<AtomicU32>) {
        use axum::{
            Json, http::HeaderMap, http::StatusCode, response::IntoResponse, routing::post,
        };
        use serde_json::json;

        let calls = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&calls);
        let app = axum::Router::new().route(
            "/mcp",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let count = Arc::clone(&count);
                async move {
                    let id = &body["id"];
                    let fresh = headers
                        .get("mcp-session-id")
                        .is_some_and(|id| id == "fresh");
                    match body["method"].as_str() {
                        Some("initialize") if challenge => (
                            StatusCode::UNAUTHORIZED,
                            [("www-authenticate", "Bearer realm=\"test\"")],
                        )
                            .into_response(),
                        Some("initialize") => (
                            [("mcp-session-id", "fresh")],
                            Json(json!({"jsonrpc":"2.0","id":id,"result":{}})),
                        )
                            .into_response(),
                        Some("notifications/initialized") => StatusCode::ACCEPTED.into_response(),
                        Some("tools/list") if fresh => Json(json!({
                            "jsonrpc":"2.0","id":id,"result":{"tools":[]}
                        }))
                        .into_response(),
                        Some("tools/call") => {
                            count.fetch_add(1, Ordering::SeqCst);
                            if fresh {
                                Json(json!({"jsonrpc":"2.0","id":id,"result":{"content":[]}}))
                                    .into_response()
                            } else {
                                StatusCode::BAD_REQUEST.into_response()
                            }
                        }
                        _ => StatusCode::BAD_REQUEST.into_response(),
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let registry = UpstreamRegistry::new();
        let mut client = HttpMcpClient::new("counter".into(), url.clone(), 5, false);
        client.set_session_id_for_test("stale");
        let entry = Arc::new(UpstreamEntry::new(
            http_server_config("counter", &url),
            UpstreamClient::Http(Box::new(tokio::sync::RwLock::new(client))),
        ));
        *entry.status.write() = UpstreamStatus::Ready;
        registry.entries.insert("counter".into(), entry);

        (registry, calls)
    }

    #[tokio::test]
    async fn http_400_repairs_the_session_without_replaying_the_tool() {
        use serde_json::json;
        let (registry, calls) = session_repair_fixture(false).await;
        let error = registry
            .proxy_tool_call("counter__update", json!({}))
            .await
            .unwrap_err();
        assert!(error.contains("400"), "{error}");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "failed call was replayed");
        let result = registry
            .proxy_tool_call("counter__update", json!({}))
            .await
            .unwrap();
        assert_eq!(result, json!({"content":[]}));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn oauth_challenge_during_session_repair_marks_needs_auth_without_replay() {
        let (registry, calls) = session_repair_fixture(true).await;
        let error = registry
            .proxy_tool_call("counter__update", serde_json::json!({}))
            .await
            .unwrap_err();
        assert!(error.contains("awaiting OAuth authentication"), "{error}");
        assert_eq!(registry.status("counter"), Some(UpstreamStatus::NeedsAuth));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "failed call was replayed");
    }

    // Catches a disconnect that waits behind the request it must stop (story
    // 3312-ba04): a call with no deadline holds the client mutex the shutdown
    // needs, and a descendant that holds the inherited pipes keeps the reader
    // blocked after the direct child dies.
    #[cfg(unix)]
    #[tokio::test]
    async fn disconnect_stops_a_call_in_flight_and_its_process_tree() {
        let mut config = http_server_config("stuck", "");
        config.timeout_secs = 0;
        config.transport = UpstreamTransport::Stdio {
            command: fixture_server().to_string_lossy().into_owned(),
            args: vec!["mute-with-descendant".into()],
            env: Default::default(),
            cwd: None,
        };
        let registry = Arc::new(UpstreamRegistry::new());
        let (tx, mut rx) = tokio::sync::broadcast::channel(16);
        registry.set_mcp_tools_tx(tx);
        registry.connect_upstream(config, None).await.unwrap();
        tokio::time::timeout(Duration::from_secs(60), rx.recv())
            .await
            .unwrap()
            .unwrap();

        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let pid_file = dir.path().join("pids");
        let call = tokio::spawn({
            let registry = Arc::clone(&registry);
            let args = serde_json::json!({"pid_file": pid_file});
            async move { registry.proxy_tool_call("stuck__hang", args).await }
        });
        // Setup bound: the fixture writes the file once the call is in flight.
        let pids: Vec<i32> = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Ok(text) = std::fs::read_to_string(&pid_file) {
                    break text
                        .split_whitespace()
                        .map(|pid| pid.parse().unwrap())
                        .collect();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the call must reach the fixture");

        registry.disconnect_upstream("stuck").unwrap();
        let returned = tokio::time::timeout(Duration::from_secs(10), call)
            .await
            .is_ok();
        let alive = |pid: i32| {
            // A Linux runner may not promptly reap an orphan. A zombie has
            // already exited and does not hold any pipe descriptors.
            #[cfg(target_os = "linux")]
            if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                return !stat
                    .rsplit_once(") ")
                    .is_some_and(|(_, rest)| rest.starts_with('Z'));
            }
            (unsafe { libc::kill(pid, 0) }) == 0
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while pids.iter().any(|&pid| alive(pid)) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let survivors: Vec<i32> = pids.iter().copied().filter(|&pid| alive(pid)).collect();
        // Clean up before asserting: a blocked call would otherwise keep the
        // runtime waiting on its blocking thread after the failure.
        for &pid in &survivors {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        assert!(
            returned,
            "disconnect must end the call in flight; surviving child/descendant: {survivors:?}"
        );
        assert!(
            survivors.is_empty(),
            "child and descendant must exit: {survivors:?}"
        );
    }
}
