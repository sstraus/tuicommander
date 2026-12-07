//! A Browser tab never loads TUICommander's own interface. That page is a full
//! client: it mounts every terminal at the tab's size and resizes the shared PTYs
//! to it. Measured 2026-11-30: `localhost:9876` in an 800x600 tab set every
//! visible session to 20x22.
use crate::AppState;
use url::{Host, Url};

pub(crate) const CODE: &str = "browser_self_reference";
pub(crate) const MESSAGE: &str =
    "TUICommander cannot open its own interface in a Browser tab: it would resize your terminals.";

/// The ports this instance serves its interface on: the HTTP server and, in a
/// development build, the Vite dev server.
pub(crate) fn ports(state: &AppState) -> Vec<u16> {
    // Only a development build adds the dev server port.
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut ports = vec![state.config.read().services.server.port];
    #[cfg(debug_assertions)]
    if let Some(app) = state.app_handle.read().as_ref()
        && let Some(port) = app
            .config()
            .build
            .dev_url
            .as_ref()
            .and_then(|url| url.port_or_known_default())
    {
        ports.push(port);
    }
    ports
}

/// True for an http(s) URL on a loopback host and one of `ports`.
// DEFERRED (2026-11-30) — a LAN or tailnet name of this machine on the server
// port is not recognised; it needs the bound interface addresses.
pub(crate) fn is_self(url: &str, ports: &[u16]) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let loopback = match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => false,
    };
    loopback
        && url
            .port_or_known_default()
            .is_some_and(|port| ports.contains(&port))
}

pub(crate) fn check(state: &AppState, url: &str) -> Result<(), String> {
    if is_self(url, &ports(state)) {
        Err(MESSAGE.to_owned())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::is_self;

    // Catches: a spelling of the own origin that slips past the guard and lets
    // the interface resize every terminal again.
    #[test]
    fn every_loopback_spelling_of_the_own_port_is_self() {
        for url in [
            "http://localhost:9876/",
            "http://LOCALHOST:9876/#/workspace",
            "http://localhost.:9876/",
            "http://app.localhost:9876/",
            "http://127.0.0.1:9876/sessions",
            "http://127.1.2.3:9876/",
            "http://0.0.0.0:9876/",
            "http://[::1]:9876/",
            "https://localhost:9876/",
            "http://127.0.0.1:1421/",
        ] {
            assert!(is_self(url, &[9876, 1421]), "{url}");
        }
    }

    // Catches: a guard so wide it blocks the local dev servers and sites the tab exists for.
    #[test]
    fn other_ports_hosts_and_schemes_are_not_self() {
        for url in [
            "http://localhost:3000/",
            "http://localhost/",
            "http://localhost.evil.example:9876/",
            "http://192.168.1.10:9876/",
            "https://example.com/",
            "file:///Users/me/index.html",
            "about:blank",
            "not a url",
        ] {
            assert!(!is_self(url, &[9876, 1421]), "{url}");
        }
    }
}
