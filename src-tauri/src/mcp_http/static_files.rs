#[cfg(feature = "desktop")]
use axum::http::{HeaderMap, StatusCode, header};
#[cfg(feature = "desktop")]
use axum::response::{IntoResponse, Redirect, Response};
#[cfg(debug_assertions)]
use tuic_ipc::paths::CanonicalPath as _;

#[cfg(feature = "desktop")]
use include_dir::{Dir, include_dir};

/// Frontend dist/ embedded at compile time for single-binary distribution.
/// Only compiled in desktop builds — the remote binary omits the ~5MB frontend.
#[cfg(all(feature = "desktop", not(test)))]
pub(super) static FRONTEND_DIST: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../dist");

// HTTP unit tests exercise transport semantics with fixed shells, not a worktree's
// ignored Vite bundle. Production embedding is checked separately.
#[cfg(all(feature = "desktop", test))]
pub(super) static FRONTEND_DIST: Dir<'_> =
    include_dir!("$CARGO_MANIFEST_DIR/src/mcp_http/fixtures/frontend");

/// In debug builds, the dist/ directory on disk at compile-time location is checked first.
/// This lets `pnpm build` (or `vite build --watch`) update the remote UI without a Rust recompile.
#[cfg(all(feature = "desktop", debug_assertions, not(test)))]
const DEV_DIST_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../dist");

#[cfg(all(feature = "desktop", debug_assertions, test))]
const DEV_DIST_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/mcp_http/fixtures/frontend"
);

/// Serve embedded static files from dist/ with correct MIME types.
/// Unknown paths fall back to index.html for SPA client-side routing.
#[cfg(feature = "desktop")]
pub(super) async fn serve_static(
    axum::extract::Path(path): axum::extract::Path<String>,
) -> Response {
    serve_file(&path)
}

/// Serve the root: redirect mobile browsers to /mobile, otherwise index.html.
#[cfg(feature = "desktop")]
pub(super) async fn serve_index(headers: HeaderMap) -> Response {
    if is_mobile_user_agent(&headers) {
        return Redirect::to("/mobile").into_response();
    }
    serve_file("index.html")
}

/// Check if the User-Agent indicates a mobile device.
#[cfg(feature = "desktop")]
fn is_mobile_user_agent(headers: &HeaderMap) -> bool {
    let ua = match headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
    {
        Some(s) => s,
        None => return false,
    };
    // Phone-only: "Mobile" covers iPhone and Android phones.
    // Tablets (iPad, Android tablets) get the desktop UI — their screens are large enough.
    // Note: modern iPad UA doesn't contain "iPad" anyway (it mimics desktop Safari).
    ua.contains("Mobile")
}

/// Determine which SPA shell to serve as fallback for client-side routing.
/// Paths starting with "mobile" use mobile.html; everything else uses index.html.
#[cfg(feature = "desktop")]
fn spa_fallback_file(path: &str) -> &str {
    // The login page is a standalone file, not the SPA: it must load without
    // the app bundle, which an unauthenticated device may not fetch.
    if path == "mobile/login" {
        "mobile-login.html"
    } else if path == "mobile" || path.starts_with("mobile/") {
        "mobile.html"
    } else {
        "index.html"
    }
}

/// Look up a file and return it with the correct content-type.
/// In debug builds: reads from disk so pnpm build is reflected immediately.
/// In release builds: uses embedded bytes (no filesystem dependency).
#[cfg(feature = "desktop")]
fn serve_file(path: &str) -> Response {
    #[cfg(debug_assertions)]
    {
        let base = match std::path::Path::new(DEV_DIST_PATH).canonicalize_verbatim() {
            Ok(p) => p,
            Err(_) => std::path::PathBuf::from(DEV_DIST_PATH),
        };
        let candidate = base.join(path);
        if let Ok(canonical) = candidate.canonicalize_verbatim()
            && canonical.starts_with(&base)
            && let Ok(bytes) = std::fs::read(&canonical)
        {
            let mime = mime_guess::from_path(path)
                .first_or_octet_stream()
                .to_string();
            let cc = cache_control_for(path).to_string();
            return (
                StatusCode::OK,
                [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, cc)],
                bytes,
            )
                .into_response();
        }
        // path not found on disk → SPA fallback from disk
        let fallback = spa_fallback_file(path);
        let fallback_path = base.join(fallback);
        if let Ok(bytes) = std::fs::read(&fallback_path) {
            return (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "text/html".to_string()),
                    (header::CACHE_CONTROL, "no-cache".to_string()),
                ],
                bytes,
            )
                .into_response();
        }
        // fall through to embedded (e.g. dist/ not yet built)
    }

    serve_embedded_file(path)
}

/// Return the appropriate `Cache-Control` value for a given static file path.
#[cfg(feature = "desktop")]
pub(super) fn cache_control_for(path: &str) -> &'static str {
    // HTML shells: always revalidate so the browser picks up new versions
    if path.ends_with(".html") || path == "index" || path == "mobile" {
        return "no-cache";
    }
    // Service worker: must revalidate (browser caps at 24h anyway)
    if path == "sw.js" {
        return "no-cache";
    }
    // PWA manifest: must pick up changes immediately
    if path == "mobile-manifest.json" {
        return "no-cache";
    }
    // Login script: unhashed and security-relevant, so a fix must reach phones at once
    if path == "mobile-login.js" {
        return "no-cache";
    }
    // Hashed assets (Vite output): immutable, cache forever
    if path.starts_with("assets/") {
        return "public, max-age=31536000, immutable";
    }
    // Everything else (icons, fonts, etc.): reasonable TTL
    "public, max-age=86400"
}

#[cfg(feature = "desktop")]
fn serve_embedded_file(path: &str) -> Response {
    if let Some(file) = FRONTEND_DIST.get_file(path) {
        let mime = mime_guess::from_path(path)
            .first_or_octet_stream()
            .to_string();
        let cc = cache_control_for(path).to_string();
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, cc)],
            file.contents(),
        )
            .into_response()
    } else {
        // SPA fallback: serve the appropriate shell for the requested path
        let fallback = spa_fallback_file(path);
        if let Some(index) = FRONTEND_DIST.get_file(fallback) {
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "text/html".to_string()),
                    (header::CACHE_CONTROL, "no-cache".to_string()),
                ],
                index.contents(),
            )
                .into_response()
        } else {
            StatusCode::NOT_FOUND.into_response()
        }
    }
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use super::*;

    #[test]
    fn html_files_get_no_cache() {
        assert_eq!(cache_control_for("index.html"), "no-cache");
        assert_eq!(cache_control_for("mobile.html"), "no-cache");
    }

    #[test]
    fn sw_js_gets_no_cache() {
        assert_eq!(cache_control_for("sw.js"), "no-cache");
    }

    #[test]
    fn manifest_gets_no_cache() {
        assert_eq!(cache_control_for("mobile-manifest.json"), "no-cache");
    }

    #[test]
    fn hashed_assets_get_immutable() {
        assert_eq!(
            cache_control_for("assets/index-abc123.js"),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(
            cache_control_for("assets/style-def456.css"),
            "public, max-age=31536000, immutable"
        );
    }

    #[test]
    fn other_files_get_one_day() {
        assert_eq!(cache_control_for("favicon.ico"), "public, max-age=86400");
        assert_eq!(cache_control_for("robots.txt"), "public, max-age=86400");
    }

    #[test]
    fn spa_fallback_routes() {
        assert_eq!(spa_fallback_file("mobile"), "mobile.html");
        assert_eq!(spa_fallback_file("mobile/settings"), "mobile.html");
        assert_eq!(spa_fallback_file("mobile/login"), "mobile-login.html");
        assert_eq!(spa_fallback_file("some/deep/route"), "index.html");
        assert_eq!(spa_fallback_file(""), "index.html");
    }
}
