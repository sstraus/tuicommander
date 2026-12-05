//! What an agent may do on the user's page: typed errors, the Design Mode
//! consent rule applied to the embedded tab, upload containment and the shared
//! keyboard arbitration. Pure and testable; no browser needed.
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// An agent keyboard action waits this long after the user's last key.
pub(crate) const USER_TYPING_WINDOW: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct McpError {
    pub code: &'static str,
    pub message: String,
    pub data: Value,
}

impl McpError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: Value::Null,
        }
    }

    pub(crate) fn with(mut self, data: Value) -> Self {
        self.data = data;
        self
    }

    pub(crate) fn to_json(&self) -> Value {
        let mut error = json!({"code": self.code, "message": self.message});
        if let (Some(map), Some(extra)) = (error.as_object_mut(), self.data.as_object()) {
            map.extend(extra.clone());
        }
        json!({ "error": error })
    }
}

/// `localhost`, `127.0.0.1` and `[::1]` without credentials: the Design Mode
/// rule for pages an agent may inspect without the owner's consent.
pub(crate) fn is_local(url: &url::Url) -> bool {
    let local = match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
        Some(url::Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        None => false,
    };
    local && url.username().is_empty() && url.password().is_none()
}

/// The owner's "allow agents on this host" choices, per tab and host. Held in
/// memory for the app run, like the extension's session storage. Only the
/// native window can grant (an IPC-only command), never an agent.
#[derive(Default)]
pub(crate) struct Consent(Mutex<HashSet<(u64, String)>>);

impl Consent {
    pub(crate) fn set(&self, tab: u64, host: &str, on: bool) {
        let mut set = self.0.lock().unwrap();
        let key = (tab, host.to_ascii_lowercase());
        if on {
            set.insert(key);
        } else {
            set.remove(&key);
        }
    }

    pub(crate) fn allows(&self, tab: u64, host: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .contains(&(tab, host.to_ascii_lowercase()))
    }

    pub(crate) fn forget_tab(&self, tab: u64) {
        self.0.lock().unwrap().retain(|(t, _)| *t != tab);
    }
}

const CONSENT_HINT: &str =
    "the owner must open Agent control in the Browser tab toolbar for this host";

/// `navigate`: http, https or file only; a host that is not this machine needs consent.
pub(crate) fn authorize_navigate(
    raw: &str,
    consent: &Consent,
    tab: u64,
) -> Result<url::Url, McpError> {
    let url = url::Url::parse(raw)
        .map_err(|_| McpError::new("browser_denied", "navigate needs an absolute URL"))?;
    match url.scheme() {
        "file" => return Ok(url),
        "http" | "https" => {}
        other => {
            return Err(McpError::new(
                "browser_denied",
                format!("{other}: URLs are not allowed; use http, https or file"),
            ));
        }
    }
    if is_local(&url) {
        return Ok(url);
    }
    let host = url.host_str().unwrap_or_default();
    if url.username().is_empty() && url.password().is_none() && consent.allows(tab, host) {
        return Ok(url);
    }
    Err(McpError::new(
        "browser_denied",
        format!("host_denied: {host} needs consent: {CONSENT_HINT}"),
    ))
}

/// `eval` runs agent JavaScript: it needs consent on every host, localhost included.
pub(crate) fn authorize_eval(page_url: &str, consent: &Consent, tab: u64) -> Result<(), McpError> {
    let host = url::Url::parse(page_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    if !host.is_empty() && consent.allows(tab, &host) {
        return Ok(());
    }
    Err(McpError::new(
        "browser_denied",
        format!("eval_not_granted: eval needs consent on {host:?}: {CONSENT_HINT}"),
    ))
}

/// Upload paths must be absolute and, once symlinks are resolved, inside `root`
/// (the caller's repository or worktree). `canonical` resolves a path.
pub(crate) fn contain_uploads(
    paths: &[String],
    root: &Path,
    canonical: impl Fn(&Path) -> Option<std::path::PathBuf>,
) -> Result<Vec<String>, McpError> {
    let denied = |path: &str, why: &str| {
        McpError::new("browser_denied", format!("upload path {path:?} {why}"))
    };
    let root = canonical(root)
        .ok_or_else(|| McpError::new("browser_denied", "the repository root cannot be resolved"))?;
    paths
        .iter()
        .map(|path| {
            if !crate::fs::is_absolute_on_any_platform(path) {
                return Err(denied(path, "must be absolute"));
            }
            let resolved =
                canonical(Path::new(path)).ok_or_else(|| denied(path, "does not exist"))?;
            if !resolved.starts_with(&root) {
                return Err(denied(path, "is outside the repository"));
            }
            Ok(resolved.to_string_lossy().into_owned())
        })
        .collect()
}

/// Agent keyboard actions give way to the user: typing in the last 2 s or an
/// open IME composition.
pub(crate) fn user_is_typing(last_key: Option<Instant>, composing: bool, now: Instant) -> bool {
    composing || last_key.is_some_and(|t| now.saturating_duration_since(t) < USER_TYPING_WINDOW)
}

#[cfg(test)]
#[path = "mcp_guard_tests.rs"]
mod tests;
