use super::*;
use std::path::PathBuf;

fn fs_of(known: &'static [(&'static str, &'static str)]) -> impl Fn(&Path) -> Option<PathBuf> {
    move |p| {
        known
            .iter()
            .find(|(from, _)| Path::new(from) == p)
            .map(|(_, to)| PathBuf::from(to))
    }
}

// Catches: an upload path outside the repository (or a symlink out of it) reaching a page.
#[test]
fn uploads_must_resolve_inside_the_repository() {
    let canonical = fs_of(&[
        ("/repo", "/repo"),
        ("/repo/a.txt", "/repo/a.txt"),
        ("/repo/link", "/etc/passwd"),
        ("/etc/passwd", "/etc/passwd"),
        ("/repo/../etc/passwd", "/etc/passwd"),
        ("/repoX/b.txt", "/repoX/b.txt"),
    ]);
    let root = Path::new("/repo");
    assert!(contain_uploads(&["/repo/a.txt".into()], root, &canonical).is_ok());
    for bad in [
        "/etc/passwd",
        "/repo/link",
        "/repo/../etc/passwd",
        "/repoX/b.txt",
        "relative.txt",
        "/repo/missing",
    ] {
        let error = contain_uploads(&[bad.into()], root, &canonical).unwrap_err();
        assert_eq!(error.code, "browser_denied", "{bad}");
    }
}

// Catches: eval reaching a page the owner never allowed (localhost included).
#[test]
fn eval_needs_consent_on_every_host() {
    let consent = Consent::default();
    assert_eq!(
        authorize_eval("http://localhost:3000/", &consent, 1)
            .unwrap_err()
            .code,
        "browser_denied"
    );
    consent.set(1, "localhost", true);
    assert!(authorize_eval("http://localhost:3000/", &consent, 1).is_ok());
    assert!(
        authorize_eval("http://localhost:3000/", &consent, 2).is_err(),
        "consent is per tab"
    );
    consent.forget_tab(1);
    assert!(authorize_eval("http://localhost:3000/", &consent, 1).is_err());
}

// Catches: a remote or credentialed host reached without consent, or a non-web scheme allowed.
#[test]
fn navigation_follows_the_design_mode_host_rule() {
    let consent = Consent::default();
    for ok in [
        "http://localhost:5173/a",
        "https://127.0.0.1/",
        "http://[::1]:3000/",
        "file:///work/x.html",
    ] {
        assert!(authorize_navigate(ok, &consent, 1).is_ok(), "{ok}");
    }
    for bad in [
        "https://example.com/",
        "http://localhost.evil.com/",
        "http://127.0.0.2/",
        "http://u:p@localhost/",
        "javascript:alert(1)",
        "about:blank",
        "nope",
    ] {
        assert_eq!(
            authorize_navigate(bad, &consent, 1).unwrap_err().code,
            "browser_denied",
            "{bad}"
        );
    }
    consent.set(1, "Example.com", true);
    assert!(authorize_navigate("https://example.com/x", &consent, 1).is_ok());
    assert!(authorize_navigate("https://example.com/x", &consent, 2).is_err());
}

// Catches: agent keystrokes interleaving with the user's typing or an open composition.
#[test]
fn the_user_wins_the_keyboard() {
    let now = Instant::now();
    assert!(!user_is_typing(None, false, now));
    assert!(user_is_typing(
        Some(now - Duration::from_millis(1900)),
        false,
        now
    ));
    assert!(!user_is_typing(
        Some(now - Duration::from_millis(2100)),
        false,
        now
    ));
    assert!(user_is_typing(None, true, now));
}

#[test]
fn errors_serialize_with_their_data() {
    let error = McpError::new("browser_expected_url_mismatch", "wrong page")
        .with(serde_json::json!({"expected":"a","actual":"b","may_have_started":false}));
    assert_eq!(
        error.to_json(),
        serde_json::json!({"error":{"code":"browser_expected_url_mismatch","message":"wrong page","expected":"a","actual":"b","may_have_started":false}})
    );
}
