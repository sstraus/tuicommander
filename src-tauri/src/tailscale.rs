//! Tailscale detection and TLS certificate provisioning.
//!
//! Detects Tailscale daemon status, FQDN, and HTTPS capability.
//! Provisions TLS certificates via the Tailscale Local API.

use serde::Deserialize;
use std::path::PathBuf;

const CERT_IO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Tailscale daemon state detected at runtime.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "state")]
pub(crate) enum TailscaleState {
    /// Tailscale binary not found on this system.
    NotInstalled,
    /// Binary found but daemon is not running or unreachable.
    NotRunning,
    /// Daemon running. FQDN and HTTPS availability reported.
    Running { fqdn: String, https_enabled: bool },
}

/// Subset of `tailscale status --json` we care about.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StatusJson {
    backend_state: Option<String>,
    #[serde(rename = "Self")]
    self_node: Option<SelfNode>,
    cert_domains: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SelfNode {
    #[serde(rename = "DNSName")]
    dns_name: String,
    #[serde(default, rename = "TailscaleIPs")]
    tailscale_ips: Option<Vec<std::net::IpAddr>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PeerStatusJson {
    backend_state: Option<String>,
    peer: Option<std::collections::HashMap<String, PeerNode>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PeerNode {
    #[serde(default)]
    host_name: String,
    #[serde(default, rename = "DNSName")]
    dns_name: String,
}

/// Match an advertised peer, never guess a tailnet suffix.
pub(crate) fn peer_fqdn_from_status(bytes: &[u8], host: &str) -> Option<String> {
    let status: PeerStatusJson = serde_json::from_slice(bytes).ok()?;
    if status.backend_state.as_deref() != Some("Running") || host.contains('.') {
        return None;
    }
    let peers = status.peer?;
    let mut matches = peers.values().filter_map(|peer| {
        let fqdn = strip_trailing_dot(&peer.dns_name);
        ((peer.host_name.eq_ignore_ascii_case(host)
            || fqdn
                .split('.')
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case(host)))
            && is_valid_fqdn(&fqdn)
            && fqdn.ends_with(".ts.net"))
        .then_some(fqdn)
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(crate) async fn peer_fqdn(host: &str) -> Option<String> {
    // Bound recovery lookup: kill a hung CLI instead of holding up a connection.
    let mut command = tokio::process::Command::from(status_command()?);
    command.kill_on_drop(true);
    let output = tokio::time::timeout(std::time::Duration::from_secs(2), command.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    peer_fqdn_from_status(&output.stdout, host)
}

/// Find the Tailscale CLI binary path.
pub(crate) fn find_binary() -> Option<PathBuf> {
    // Try PATH first (works on all platforms if installed properly)
    if let Ok(output) =
        tuic_ipc::process::background_command(if cfg!(windows) { "where" } else { "which" })
            .arg("tailscale")
            .output()
        && output.status.success()
    {
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !path.is_empty() {
            return Some(PathBuf::from(path));
        }
    }

    // Platform-specific fallback locations
    #[cfg(target_os = "macos")]
    {
        let app_path = PathBuf::from("/Applications/Tailscale.app/Contents/MacOS/Tailscale");
        if app_path.exists() {
            return Some(app_path);
        }
    }

    #[cfg(target_os = "windows")]
    {
        let prog = PathBuf::from(r"C:\Program Files\Tailscale\tailscale.exe");
        if prog.exists() {
            return Some(prog);
        }
        let prog86 = PathBuf::from(r"C:\Program Files (x86)\Tailscale\tailscale.exe");
        if prog86.exists() {
            return Some(prog86);
        }
    }

    None
}

/// Measured macOS standalone backend; other platforms keep their default source.
const SECOND_BACKEND_SOCKET: &str = "/var/run/tailscaled.socket";

/// Where this process listens. It decides which addresses prove that a backend is ours.
enum Listener {
    /// `tuic-remote --bind <address>`.
    #[cfg(any(not(feature = "desktop"), test))]
    Address(std::net::IpAddr),
    /// The desktop listens on every interface; holds the addresses assigned to them.
    #[cfg(any(feature = "desktop", test))]
    Wildcard(Vec<std::net::IpAddr>),
}

/// Detect the local backend for the desktop, which listens on every interface.
#[cfg(feature = "desktop")]
pub(crate) fn detect() -> TailscaleState {
    detect_for_listener(&Listener::Wildcard(crate::assigned_ip_addresses()))
}

/// Detect the local backend that owns a specific tailnet listener address.
#[cfg(not(feature = "desktop"))]
pub(crate) fn detect_for_bind(bind: std::net::IpAddr) -> TailscaleState {
    detect_for_listener(&Listener::Address(bind))
}

fn detect_for_listener(listener: &Listener) -> TailscaleState {
    let Some(binary) = find_binary() else {
        return TailscaleState::NotInstalled;
    };
    detect_for_listener_with(listener, |socket| {
        let mut command = cli_command(&binary);
        if let Some(socket) = socket {
            // The CLI needs about 2 s to give up on a missing socket, longer than
            // the whole detection may take.
            if !cfg!(target_os = "macos") || !std::path::Path::new(socket).exists() {
                return None;
            }
            command.arg(format!("--socket={socket}"));
        }
        command.args(["status", "--json"]);
        match command.output() {
            Ok(output) => output.status.success().then_some(output.stdout),
            Err(error) => {
                tracing::warn!(source = "tailscale", "Failed to run tailscale CLI: {error}");
                None
            }
        }
    })
}

/// A backend is ours when it is Running and one of its own addresses belongs to the
/// listener; the default backend wins. Without an owner, a tailnet bind address has no
/// identity, and every other listener keeps the default backend's answer.
fn detect_for_listener_with(
    listener: &Listener,
    mut status: impl FnMut(Option<&str>) -> Option<Vec<u8>>,
) -> TailscaleState {
    let default = status(None);
    let default_state = default
        .as_deref()
        .map_or(TailscaleState::NotRunning, parse_status_json);
    let (addresses, unowned) = match listener {
        #[cfg(any(not(feature = "desktop"), test))]
        Listener::Address(bind) => {
            if !crate::mcp_http::auth::is_tailscale_ip(&bind.to_string()) {
                return default_state;
            }
            (std::slice::from_ref(bind), TailscaleState::NotRunning)
        }
        #[cfg(any(feature = "desktop", test))]
        Listener::Wildcard(assigned) => (assigned.as_slice(), default_state.clone()),
    };
    let is_ours = |bytes: &[u8], state: &TailscaleState| {
        matches!(state, TailscaleState::Running { .. })
            && serde_json::from_slice::<StatusJson>(bytes)
                .ok()
                .and_then(|status| status.self_node?.tailscale_ips)
                .is_some_and(|ips| ips.iter().any(|ip| addresses.contains(ip)))
    };
    if default
        .as_deref()
        .is_some_and(|bytes| is_ours(bytes, &default_state))
    {
        return default_state;
    }
    let Some(second) = status(Some(SECOND_BACKEND_SOCKET)) else {
        return unowned;
    };
    let second_state = parse_status_json(&second);
    if !is_ours(&second, &second_state) {
        return unowned;
    }
    match listener {
        #[cfg(any(not(feature = "desktop"), test))]
        Listener::Address(_) => second_state,
        #[cfg(any(feature = "desktop", test))]
        Listener::Wildcard(_) => without_https(second_state),
    }
}

/// `provision_cert` asks the default backend, which cannot issue a certificate for
/// the name of another one. The desktop starts TLS from this flag, so it stays on HTTP.
#[cfg(any(feature = "desktop", test))]
fn without_https(state: TailscaleState) -> TailscaleState {
    static REASON_LOGGED: std::sync::Once = std::sync::Once::new();
    match state {
        TailscaleState::Running {
            fqdn,
            https_enabled: true,
        } => {
            REASON_LOGGED.call_once(|| {
                tracing::info!(
                    source = "tailscale",
                    %fqdn,
                    "HTTPS stays off: this name comes from the second Tailscale backend, and certificates come only from the default one"
                );
            });
            TailscaleState::Running {
                fqdn,
                https_enabled: false,
            }
        }
        other => other,
    }
}

/// Build every Tailscale invocation through the same process boundary.
fn cli_command(binary: &std::path::Path) -> std::process::Command {
    let mut command = tuic_ipc::process::background_command(binary);
    // PATH can name a symlink to the macOS app executable, so its spelling
    // cannot identify CLI mode. Set it for every child, not the parent process.
    command.env("TAILSCALE_BE_CLI", "1");
    command
}

/// Detection and peer advice use the same CLI and status source.
fn status_command() -> Option<std::process::Command> {
    let mut command = cli_command(&find_binary()?);
    command.args(["status", "--json"]);
    Some(command)
}

/// Parse the JSON output from `tailscale status --json`.
pub(crate) fn parse_status_json(json_bytes: &[u8]) -> TailscaleState {
    let status: StatusJson = match serde_json::from_slice(json_bytes) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(source = "tailscale", "Failed to parse status JSON: {e}");
            return TailscaleState::NotRunning;
        }
    };

    // Check backend state
    match status.backend_state.as_deref() {
        Some("Running") => {}
        _ => return TailscaleState::NotRunning,
    }

    // Extract FQDN from Self.DNSName, strip trailing dot, validate characters
    let fqdn = match status.self_node {
        Some(node) => strip_trailing_dot(&node.dns_name),
        None => return TailscaleState::NotRunning,
    };
    if !is_valid_fqdn(&fqdn) {
        tracing::warn!(source = "tailscale", %fqdn, "FQDN contains invalid characters, ignoring");
        return TailscaleState::NotRunning;
    }

    // Check if HTTPS certs are available
    let https_enabled = status
        .cert_domains
        .as_ref()
        .is_some_and(|domains| !domains.is_empty());

    TailscaleState::Running {
        fqdn,
        https_enabled,
    }
}

/// Strip trailing dot from DNS name (e.g. "host.ts.net." → "host.ts.net").
fn strip_trailing_dot(name: &str) -> String {
    name.strip_suffix('.').unwrap_or(name).to_string()
}

/// Validate that a DNS name contains only safe characters (prevents CRLF injection in HTTP requests).
fn is_valid_fqdn(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// Provision a TLS certificate from the Tailscale Local API.
///
/// Returns (cert_pem, key_pem) as byte vectors.
/// Uses platform-specific transport:
/// - Unix: HTTP over Unix socket at /var/run/tailscale/tailscaled.sock
/// - Windows/macOS: `tailscale cert` CLI (PEM read from stdout)
pub(crate) async fn provision_cert(fqdn: &str) -> anyhow::Result<(Vec<u8>, Vec<u8>)> {
    #[cfg(unix)]
    {
        // Try Unix socket first (Linux with tailscaled); fall back to CLI (macOS App Store).
        let socket_path = std::path::Path::new("/var/run/tailscale/tailscaled.sock");
        if tokio::fs::metadata(socket_path).await.is_ok() {
            provision_cert_unix(fqdn).await
        } else {
            provision_cert_cli(fqdn).await
        }
    }
    #[cfg(windows)]
    {
        provision_cert_cli(fqdn).await
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(anyhow::anyhow!(
            "TLS certificate provisioning is not supported on this platform"
        ))
    }
}

/// Provision cert via Tailscale Local API over Unix socket.
#[cfg(unix)]
async fn provision_cert_unix(fqdn: &str) -> anyhow::Result<(Vec<u8>, Vec<u8>)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixStream;

    tokio::time::timeout(CERT_IO_TIMEOUT, async {
        let socket_path = "/var/run/tailscale/tailscaled.sock";
        let mut stream = UnixStream::connect(socket_path)
            .await
            .map_err(|e| anyhow::anyhow!("Cannot connect to Tailscale socket at {socket_path}: {e}"))?;

        // Request cert PEM
        let cert_req = format!(
            "GET /localapi/v0/cert/{fqdn}?type=cert HTTP/1.1\r\nHost: local-tailscaled.sock\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(cert_req.as_bytes()).await?;
        stream.shutdown().await?;

        let mut cert_response = Vec::new();
        stream.read_to_end(&mut cert_response).await?;
        let cert_pem = extract_http_body(&cert_response)?;

        // New connection for key
        let mut stream = UnixStream::connect(socket_path).await?;
        let key_req = format!(
            "GET /localapi/v0/cert/{fqdn}?type=key HTTP/1.1\r\nHost: local-tailscaled.sock\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(key_req.as_bytes()).await?;
        stream.shutdown().await?;

        let mut key_response = Vec::new();
        stream.read_to_end(&mut key_response).await?;
        let key_pem = extract_http_body(&key_response)?;

        Ok((cert_pem, key_pem))
    })
    .await
    .map_err(|_| anyhow::anyhow!("Tailscale certificate socket request timed out"))?
}

/// Provision cert via `tailscale cert` CLI.
/// Used on macOS App Store (no Unix socket), Windows, and any Unix system
/// where the tailscaled socket is not present.
async fn provision_cert_cli(fqdn: &str) -> anyhow::Result<(Vec<u8>, Vec<u8>)> {
    let binary = find_binary().ok_or_else(|| anyhow::anyhow!("Tailscale binary not found"))?;

    // The signed macOS app CLI is sandboxed and cannot write into the
    // caller's temp directory. Read PEM from stdout instead; no private key
    // touches disk, and the same flags work with the standalone CLI.
    let cert_pem = cert_cli_pem(&binary, fqdn, "--cert-file=-").await?;
    let key_pem = cert_cli_pem(&binary, fqdn, "--key-file=-").await?;

    Ok((cert_pem, key_pem))
}

/// Request one PEM stream. Setting just one output flag suppresses the other
/// file entirely (the CLI defaults to files only when both flags are unset).
async fn cert_cli_pem(
    binary: &std::path::Path,
    fqdn: &str,
    output_flag: &str,
) -> anyhow::Result<Vec<u8>> {
    let mut command = tokio::process::Command::from(cert_command(binary, fqdn, output_flag));
    command.kill_on_drop(true);
    let output = tokio::time::timeout(CERT_IO_TIMEOUT, command.output())
        .await
        .map_err(|_| anyhow::anyhow!("tailscale cert timed out"))??;
    if !output.status.success() {
        anyhow::bail!(
            "tailscale cert failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(output.stdout)
}

fn cert_command(binary: &std::path::Path, fqdn: &str, output_flag: &str) -> std::process::Command {
    let mut command = cli_command(binary);
    command.args(["cert", output_flag, fqdn]);
    command
}

/// Background loop that re-provisions the TLS certificate every 24 hours.
///
/// The Tailscale Local API automatically issues a fresh cert when the current
/// one is near expiry, so we simply re-call `provision_cert` periodically and
/// hot-reload via `RustlsConfig::reload_from_pem`.
pub(crate) async fn cert_renewal_loop(
    fqdn: String,
    tls_config: axum_server::tls_rustls::RustlsConfig,
) {
    const CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

    loop {
        tokio::time::sleep(CHECK_INTERVAL).await;

        tracing::info!(source = "tailscale", "Checking TLS cert renewal for {fqdn}");
        match provision_cert(&fqdn).await {
            Ok((cert_pem, key_pem)) => match tls_config.reload_from_pem(cert_pem, key_pem).await {
                Ok(()) => tracing::info!(source = "tailscale", "TLS cert renewed for {fqdn}"),
                Err(e) => tracing::error!(source = "tailscale", "TLS reload failed: {e}"),
            },
            Err(e) => {
                tracing::warn!(
                    source = "tailscale",
                    "Cert renewal failed (will retry in 24h): {e}"
                );
            }
        }
    }
}

/// Extract HTTP response body from raw HTTP/1.1 response bytes.
#[cfg(unix)]
fn extract_http_body(response: &[u8]) -> anyhow::Result<Vec<u8>> {
    // Find the \r\n\r\n separator between headers and body
    let separator = b"\r\n\r\n";
    let pos = response
        .windows(4)
        .position(|w| w == separator)
        .ok_or_else(|| anyhow::anyhow!("Malformed HTTP response: no header/body separator"))?;

    let headers = String::from_utf8_lossy(&response[..pos]);

    // Check for non-200 status
    if let Some(status_line) = headers.lines().next()
        && !status_line.contains("200")
    {
        anyhow::bail!("Tailscale Local API error: {status_line}");
    }

    Ok(response[pos + 4..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNING_STATUS: &str = r#"{
        "Version": "1.94.1",
        "BackendState": "Running",
        "Self": {
            "DNSName": "myhost.tail-abc123.ts.net.",
            "HostName": "myhost",
            "OS": "macOS",
            "Online": true,
            "TailscaleIPs": ["100.80.90.53"]
        },
        "CertDomains": ["myhost.tail-abc123.ts.net"]
    }"#;

    const RUNNING_NO_HTTPS: &str = r#"{
        "Version": "1.94.1",
        "BackendState": "Running",
        "Self": {
            "DNSName": "dgqt92cjfp.tail911da.ts.net.",
            "HostName": "DGQT92CJFP",
            "OS": "macOS",
            "Online": true,
            "TailscaleIPs": ["100.80.90.53"]
        },
        "CertDomains": null
    }"#;

    const STOPPED_STATUS: &str = r#"{
        "Version": "1.94.1",
        "BackendState": "Stopped"
    }"#;

    /// Catches PATH aliases to the app binary relying on inherited CLI mode.
    #[test]
    fn every_tailscale_command_enables_cli_mode() {
        for binary in [
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            "/Users/test/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            "/opt/homebrew/bin/tailscale",
            "/usr/bin/tailscale",
            r"C:\Program Files\Tailscale\tailscale.exe",
            "/usr/local/bin/Tailscale",
            "/Applications/Other.app/Contents/MacOS/Tailscale",
        ] {
            let command = cli_command(std::path::Path::new(binary));
            assert_eq!(command.get_program(), std::ffi::OsStr::new(binary));
            assert_eq!(
                command
                    .get_envs()
                    .find(|(key, _)| *key == "TAILSCALE_BE_CLI")
                    .and_then(|(_, value)| value),
                Some(std::ffi::OsStr::new("1")),
                "explicit CLI mode missing for {binary}"
            );
        }
    }

    /// Catches loss of CLI mode or arguments when cert/peer commands become async.
    #[test]
    fn async_command_preserves_bundle_cli_mode_and_arguments() {
        let mut command = cli_command(std::path::Path::new(
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        ));
        command.args(["status", "--json"]);
        let command = tokio::process::Command::from(command);
        assert_eq!(
            command.as_std().get_args().collect::<Vec<_>>(),
            ["status", "--json"]
        );
        assert_eq!(
            command
                .as_std()
                .get_envs()
                .find(|(key, _)| *key == "TAILSCALE_BE_CLI")
                .and_then(|(_, value)| value),
            Some(std::ffi::OsStr::new("1"))
        );
    }

    /// Catches file output returning to the sandboxed app CLI, which fails EPERM.
    #[test]
    fn cert_commands_read_one_pem_stream_without_file_writes() {
        let binary = std::path::Path::new("/Applications/Tailscale.app/Contents/MacOS/Tailscale");
        for output_flag in ["--cert-file=-", "--key-file=-"] {
            let command = cert_command(binary, "host.ts.net", output_flag);
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                ["cert", output_flag, "host.ts.net"]
            );
            assert!(
                command
                    .get_envs()
                    .any(|(key, value)| key == "TAILSCALE_BE_CLI"
                        && value == Some(std::ffi::OsStr::new("1")))
            );
        }
    }

    #[test]
    fn short_name_advice_uses_recorded_peer_not_local_tailnet_guess() {
        // Recorded from tailscale status --json on 2026-10-10; only needed fields retained.
        let bytes = include_bytes!("fixtures/tailscale-peer-status.json");
        assert_eq!(
            peer_fqdn_from_status(bytes, "mac-mint").as_deref(),
            Some("mac-mint.tail911da.ts.net")
        );
        assert_eq!(
            peer_fqdn_from_status(bytes, "MAC-MINT").as_deref(),
            Some("mac-mint.tail911da.ts.net")
        );
        assert_eq!(peer_fqdn_from_status(bytes, "unknown-peer"), None);
        assert_eq!(peer_fqdn_from_status(bytes, "mac-mint.example.net"), None);
        let mut status: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        status["BackendState"] = "Stopped".into();
        assert_eq!(
            peer_fqdn_from_status(&serde_json::to_vec(&status).unwrap(), "mac-mint"),
            None
        );
    }

    /// Catches wrong-backend identity and keeps the existing exact Host boundary.
    #[tokio::test]
    async fn listener_backend_identity_preserves_exact_host_boundary() {
        use axum::{
            body::Body,
            http::{Request, StatusCode},
        };
        use tower::ServiceExt;

        let needs_login =
            br#"{"BackendState":"NeedsLogin","Self":{"DNSName":"","TailscaleIPs":null}}"#;
        assert_eq!(
            serde_json::from_slice::<StatusJson>(needs_login)
                .unwrap()
                .self_node
                .unwrap()
                .tailscale_ips,
            None
        );
        let inactive = br#"{"BackendState":"NeedsLogin","Self":{"DNSName":"inactive.tail911da.ts.net.","TailscaleIPs":["100.90.100.15"]}}"#;
        let owner = br#"{"BackendState":"Running","Self":{"DNSName":"macmini.tail911da.ts.net.","TailscaleIPs":["100.90.100.15","fd7a:115c:a1e0::15"]}}"#;
        let other = br#"{"BackendState":"Running","Self":{"DNSName":"other.tail911da.ts.net.","TailscaleIPs":["100.90.100.16"]}}"#;
        let stopped = br#"{"BackendState":"Stopped"}"#;
        for (case, bind, default, socket, expected_name) in [
            (
                "two backends",
                "100.90.100.15",
                &needs_login[..],
                Some(&owner[..]),
                Some("macmini.tail911da.ts.net"),
            ),
            (
                "inactive named backend",
                "100.90.100.15",
                &inactive[..],
                Some(&owner[..]),
                Some("macmini.tail911da.ts.net"),
            ),
            (
                "single default backend",
                "100.90.100.15",
                &owner[..],
                None,
                Some("macmini.tail911da.ts.net"),
            ),
            (
                "single socket backend",
                "100.90.100.15",
                &stopped[..],
                Some(&owner[..]),
                Some("macmini.tail911da.ts.net"),
            ),
            (
                "IPv6 owner",
                "fd7a:115c:a1e0::15",
                &needs_login[..],
                Some(&owner[..]),
                Some("macmini.tail911da.ts.net"),
            ),
            (
                "non-tailnet preserves default",
                "127.0.0.1",
                &owner[..],
                Some(&other[..]),
                Some("macmini.tail911da.ts.net"),
            ),
            (
                "non-tailnet does not add socket identity",
                "192.168.1.15",
                &needs_login[..],
                Some(&owner[..]),
                None,
            ),
            (
                "no backend running",
                "100.90.100.15",
                &needs_login[..],
                Some(&stopped[..]),
                None,
            ),
            (
                "no matching owner",
                "100.90.100.15",
                &other[..],
                Some(&stopped[..]),
                None,
            ),
        ] {
            let detected =
                detect_for_listener_with(&Listener::Address(bind.parse().unwrap()), |path| {
                    match path {
                        None => Some(default.to_vec()),
                        Some("/var/run/tailscaled.socket") => socket.map(<[u8]>::to_vec),
                        Some(path) => panic!("unexpected backend socket {path}"),
                    }
                });
            assert_eq!(
                detected,
                expected_name.map_or(TailscaleState::NotRunning, |fqdn| TailscaleState::Running {
                    fqdn: fqdn.into(),
                    https_enabled: false
                }),
                "{case}"
            );
            let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
            *state.tailscale_state.write() = detected;
            let app = crate::mcp_http::build_remote_router(state);
            for host in [
                "macmini.tail911da.ts.net",
                "inactive.tail911da.ts.net",
                "other.tail911da.ts.net",
                "attacker.example",
                "*.tail911da.ts.net",
                "alias-to-listener.example",
            ] {
                let request = Request::get("/health")
                    .header("host", host)
                    .body(Body::empty())
                    .unwrap();
                let response = app.clone().oneshot(request).await.unwrap();
                assert_eq!(
                    response.status(),
                    if Some(host) == expected_name {
                        StatusCode::OK
                    } else {
                        StatusCode::FORBIDDEN
                    },
                    "{case}: {host}"
                );
            }
        }
    }

    /// Catches a desktop that refuses the name of its second backend, or trusts a name
    /// whose address is not assigned to this machine.
    #[tokio::test]
    async fn wildcard_listener_trusts_only_a_running_backend_of_this_machine() {
        use axum::{
            body::Body,
            http::{Request, StatusCode},
        };
        use tower::ServiceExt;

        let needs_login =
            br#"{"BackendState":"NeedsLogin","Self":{"DNSName":"","TailscaleIPs":null}}"#;
        let own = br#"{"BackendState":"Running","Self":{"DNSName":"macmini.tail911da.ts.net.","TailscaleIPs":["100.90.100.15","fd7a:115c:a1e0::15"]},"CertDomains":["macmini.tail911da.ts.net"]}"#;
        let own_stopped = br#"{"BackendState":"Stopped","Self":{"DNSName":"macmini.tail911da.ts.net.","TailscaleIPs":["100.90.100.15"]}}"#;
        let other = br#"{"BackendState":"Running","Self":{"DNSName":"other.tail911da.ts.net.","TailscaleIPs":["100.90.100.16"]},"CertDomains":["other.tail911da.ts.net"]}"#;
        let ipv4 = &["192.168.1.15", "100.90.100.15"][..];
        let ipv6 = &["192.168.1.15", "fd7a:115c:a1e0::15"][..];
        let lan = &["192.168.1.15"][..];
        let own_name = "macmini.tail911da.ts.net";
        let other_name = "other.tail911da.ts.net";
        // (case, assigned addresses, default backend, second backend, name and HTTPS)
        for (case, assigned, default, second, expected) in [
            (
                "second backend, IPv4",
                ipv4,
                &needs_login[..],
                Some(&own[..]),
                Some((own_name, false)),
            ),
            (
                "second backend, IPv6",
                ipv6,
                &needs_login[..],
                Some(&own[..]),
                Some((own_name, false)),
            ),
            (
                "second backend of another machine",
                ipv4,
                &needs_login[..],
                Some(&other[..]),
                None,
            ),
            (
                "second backend without an assigned address",
                lan,
                &needs_login[..],
                Some(&own[..]),
                None,
            ),
            (
                "second backend stopped",
                ipv4,
                &needs_login[..],
                Some(&own_stopped[..]),
                None,
            ),
            ("one backend", ipv4, &own[..], None, Some((own_name, true))),
            (
                "default backend wins",
                &["100.90.100.15", "100.90.100.16"][..],
                &own[..],
                Some(&other[..]),
                Some((own_name, true)),
            ),
            (
                "default without an assigned address stays as before",
                lan,
                &own[..],
                None,
                Some((own_name, true)),
            ),
        ] {
            let assigned = assigned.iter().map(|ip| ip.parse().unwrap()).collect();
            let detected =
                detect_for_listener_with(&Listener::Wildcard(assigned), |path| match path {
                    None => Some(default.to_vec()),
                    Some("/var/run/tailscaled.socket") => second.map(<[u8]>::to_vec),
                    Some(path) => panic!("unexpected backend socket {path}"),
                });
            assert_eq!(
                detected,
                expected.map_or(TailscaleState::NotRunning, |(fqdn, https_enabled)| {
                    TailscaleState::Running {
                        fqdn: fqdn.into(),
                        https_enabled,
                    }
                }),
                "{case}"
            );
            let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
            *state.tailscale_state.write() = detected;
            let app = crate::mcp_http::build_remote_router(state);
            for host in [
                own_name,
                other_name,
                "attacker.example",
                "*.tail911da.ts.net",
            ] {
                let request = Request::get("/health")
                    .header("host", host)
                    .body(Body::empty())
                    .unwrap();
                let response = app.clone().oneshot(request).await.unwrap();
                assert_eq!(
                    response.status(),
                    if expected.is_some_and(|(name, _)| name == host) {
                        StatusCode::OK
                    } else {
                        StatusCode::FORBIDDEN
                    },
                    "{case}: {host}"
                );
            }
        }
    }

    #[test]
    fn parse_status_running_with_https() {
        let state = parse_status_json(RUNNING_STATUS.as_bytes());
        assert_eq!(
            state,
            TailscaleState::Running {
                fqdn: "myhost.tail-abc123.ts.net".to_string(),
                https_enabled: true,
            }
        );
    }

    #[test]
    fn parse_status_running_no_https() {
        let state = parse_status_json(RUNNING_NO_HTTPS.as_bytes());
        assert_eq!(
            state,
            TailscaleState::Running {
                fqdn: "dgqt92cjfp.tail911da.ts.net".to_string(),
                https_enabled: false,
            }
        );
    }

    #[test]
    fn parse_status_stopped() {
        let state = parse_status_json(STOPPED_STATUS.as_bytes());
        assert_eq!(state, TailscaleState::NotRunning);
    }

    #[test]
    fn parse_status_invalid_json() {
        let state = parse_status_json(b"not json at all");
        assert_eq!(state, TailscaleState::NotRunning);
    }

    #[test]
    fn fqdn_trailing_dot_stripped() {
        assert_eq!(strip_trailing_dot("host.ts.net."), "host.ts.net");
    }

    #[test]
    fn fqdn_no_trailing_dot_unchanged() {
        assert_eq!(strip_trailing_dot("host.ts.net"), "host.ts.net");
    }

    #[test]
    fn parse_status_empty_cert_domains() {
        let json = r#"{
            "Version": "1.94.1",
            "BackendState": "Running",
            "Self": { "DNSName": "host.ts.net.", "HostName": "host", "OS": "linux", "Online": true, "TailscaleIPs": [] },
            "CertDomains": []
        }"#;
        let state = parse_status_json(json.as_bytes());
        assert_eq!(
            state,
            TailscaleState::Running {
                fqdn: "host.ts.net".to_string(),
                https_enabled: false,
            }
        );
    }

    #[test]
    fn parse_real_status_format() {
        // Test with the full real format from `tailscale status --json`
        let json = r#"{
            "Version": "1.94.1-t62c6f1cd7-g09fea6572",
            "TUN": true,
            "BackendState": "Running",
            "HaveNodeKey": true,
            "AuthURL": "",
            "TailscaleIPs": ["100.80.90.53", "fd7a:115c:a1e0::c601:5a3a"],
            "Self": {
                "ID": "nsCqCKSu4721CNTRL",
                "PublicKey": "nodekey:abc123",
                "HostName": "DGQT92CJFP",
                "DNSName": "dgqt92cjfp.tail911da.ts.net.",
                "OS": "macOS",
                "UserID": 52479562055421475,
                "TailscaleIPs": ["100.80.90.53", "fd7a:115c:a1e0::c601:5a3a"],
                "Online": true,
                "ExitNode": false
            },
            "MagicDNSSuffix": "tail911da.ts.net",
            "CertDomains": null
        }"#;
        let state = parse_status_json(json.as_bytes());
        assert_eq!(
            state,
            TailscaleState::Running {
                fqdn: "dgqt92cjfp.tail911da.ts.net".to_string(),
                https_enabled: false,
            }
        );
    }

    #[test]
    fn fqdn_validation() {
        assert!(is_valid_fqdn("host.ts.net"));
        assert!(is_valid_fqdn("my-host.tail-abc.ts.net"));
        assert!(!is_valid_fqdn("host\r\n.ts.net"));
        assert!(!is_valid_fqdn("host ts.net"));
        assert!(!is_valid_fqdn(""));
    }

    #[test]
    fn parse_status_rejects_invalid_fqdn() {
        let json = r#"{
            "Version": "1.94.1",
            "BackendState": "Running",
            "Self": { "DNSName": "host\r\nevil.ts.net.", "HostName": "host", "OS": "linux", "Online": true, "TailscaleIPs": [] },
            "CertDomains": ["host.ts.net"]
        }"#;
        let state = parse_status_json(json.as_bytes());
        assert_eq!(state, TailscaleState::NotRunning);
    }

    #[cfg(unix)]
    #[test]
    fn extract_http_body_success() {
        let response =
            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n-----BEGIN CERTIFICATE-----\nMIIB";
        let body = extract_http_body(response).unwrap();
        assert_eq!(body, b"-----BEGIN CERTIFICATE-----\nMIIB");
    }

    #[cfg(unix)]
    #[test]
    fn extract_http_body_error_status() {
        let response = b"HTTP/1.1 500 Internal Server Error\r\n\r\nerror details";
        let result = extract_http_body(response);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("500"));
    }

    #[cfg(unix)]
    #[test]
    fn extract_http_body_no_separator() {
        let response = b"garbage data without headers";
        let result = extract_http_body(response);
        assert!(result.is_err());
    }
}
