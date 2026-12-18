//! Credential management for upstream MCP servers via OS keyring.
//!
//! Credentials are stored in the platform-specific secure store:
//! - macOS: Keychain
//! - Windows: Credential Manager
//! - Linux: keyutils / Secret Service
//!
//! The config file (`mcp-upstreams.json`) never contains secrets — only the
//! upstream name identifies a vault entry containing the secret and its saved origin.
//!
//! ## Storage format
//!
//! The keyring stores a single string per upstream name. Two formats are
//! supported:
//! - **Legacy**: a plain string (not valid JSON object) → interpreted as a
//!   static Bearer token.
//! - **Structured**: a JSON object with `"type": "bearer"` or
//!   `"type": "oauth2"` discriminant → deserialized into [`StoredCredential`].

use serde::{Deserialize, Serialize};

use crate::credentials::Credential;

// ---------------------------------------------------------------------------
// Credential types
// ---------------------------------------------------------------------------

/// Token set obtained via OAuth 2.1 Authorization Code + PKCE flow.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct OAuthTokenSet {
    pub(crate) access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) refresh_token: Option<String>,
    /// Unix timestamp (seconds) when `access_token` expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) expires_at: Option<i64>,
    /// Token endpoint URL for refresh requests.
    pub(crate) token_endpoint: String,
    /// OAuth client ID used during the flow.
    pub(crate) client_id: String,
    /// OAuth client secret for confidential clients (DCR-obtained or manual).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) client_secret: Option<String>,
    /// Space-separated scopes granted by the AS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scope: Option<String>,
    /// RFC 8707 resource indicator used at token exchange. Replayed on refresh
    /// so the AS rebinds the new token to the same resource; without this we
    /// risk drift when the caller's MCP URL differs from the canonical
    /// resource. Optional for backward compatibility with tokens stored before
    /// this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) resource: Option<String>,
}

/// Credential stored in the OS keyring, tagged by type.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum StoredCredential {
    Bearer { token: String },
    Oauth2(OAuthTokenSet),
}

impl StoredCredential {
    /// Return the access/bearer token string regardless of variant.
    pub(crate) fn access_token(&self) -> &str {
        match self {
            Self::Bearer { token } => token,
            Self::Oauth2(set) => &set.access_token,
        }
    }
}

/// Check whether an [`OAuthTokenSet`] token is still valid.
///
/// `expires_in` is OPTIONAL in RFC 6749 §5.1 — some ASes legitimately omit it.
/// When `expires_at` is `None` we cannot know when to refresh, so we trust the
/// token until the upstream returns 401 (at which point the proxy transitions
/// into `NeedsAuth` and the user is prompted). Returning `false` here would
/// force a refresh on every request and, when no refresh token is held, loop
/// the call path into a storm of failed re-exchanges.
///
/// Returns `true` unless:
/// - current time is within 60 seconds of a known `expires_at`
pub(crate) fn is_token_valid(token_set: &OAuthTokenSet) -> bool {
    const EXPIRY_MARGIN_SECS: i64 = 60;
    match token_set.expires_at {
        None => true,
        Some(exp) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            now + EXPIRY_MARGIN_SECS < exp
        }
    }
}

/// Parse a raw keyring string into a [`StoredCredential`].
///
/// - If the string parses as a JSON object with a `"type"` field → structured
///   credential.
/// - Otherwise → legacy plain Bearer token.
pub(crate) fn parse_credential(raw: &str) -> StoredCredential {
    if let Ok(cred) = serde_json::from_str::<StoredCredential>(raw) {
        return cred;
    }
    // Raw looks like structured JSON but failed to parse — likely a corrupted
    // keyring entry (schema drift, truncated write). Warn so the user can spot
    // it in logs; the Bearer fallback keeps the caller usable.
    let trimmed = raw.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        tracing::warn!(
            target: "mcp_oauth",
            "Keyring credential looks like JSON but failed to parse — falling back to legacy Bearer"
        );
    }
    StoredCredential::Bearer {
        token: raw.to_string(),
    }
}

/// The origin and secret are one vault write: config edits cannot rebind it.
#[derive(Serialize, Deserialize)]
struct OriginBoundCredential {
    origin: String,
    value: String,
}

fn credential_origin(url: &str) -> Result<String, String> {
    let url = reqwest::Url::parse(url).map_err(|_| "Invalid credential origin URL")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("Credential origin must be HTTP or HTTPS".into());
    }
    Ok(url.origin().ascii_serialization())
}

/// Resolve a secret only for the origin selected when the secret was saved.
/// Old unbound entries require re-saving or re-authorization, never lazy binding.
pub(crate) fn read_credential_for_url(name: &str, url: &str) -> Result<Option<String>, String> {
    let Some(raw) = crate::credentials::get(Credential::McpUpstream(name))? else {
        return Ok(None);
    };
    let bound: OriginBoundCredential = serde_json::from_str(&raw).map_err(
        |_| "Stored credential has no origin binding. Save the credential or authorize again.",
    )?;
    if bound.origin != credential_origin(url)? {
        return Err("Stored credential origin differs from the upstream URL. Save a credential for this provider or authorize again.".into());
    }
    Ok(Some(bound.value))
}

pub(crate) fn save_credential_for_url(name: &str, value: &str, url: &str) -> Result<(), String> {
    let bound = OriginBoundCredential {
        origin: credential_origin(url)?,
        value: value.into(),
    };
    let raw =
        serde_json::to_string(&bound).map_err(|_| "Failed to serialize upstream credential")?;
    save_upstream_credential(name, &raw)
}

pub(crate) fn read_stored_credential_for_url(
    name: &str,
    url: &str,
) -> Result<Option<StoredCredential>, String> {
    Ok(read_credential_for_url(name, url)?.map(|raw| parse_credential(&raw)))
}

/// Presence check used to enable OAuth discovered during the handshake.
/// Resolution and origin validation still happen in HttpMcpClient.
pub(crate) fn has_upstream_credential(name: &str) -> Result<bool, String> {
    Ok(crate::credentials::get(Credential::McpUpstream(name))?.is_some())
}

/// Save an [`OAuthTokenSet`] to the keyring as a structured JSON blob.
pub(crate) fn save_oauth_tokens(
    upstream_name: &str,
    token_set: &OAuthTokenSet,
    upstream_url: &str,
) -> Result<(), String> {
    let cred = StoredCredential::Oauth2(token_set.clone());
    let json = serde_json::to_string(&cred)
        .map_err(|e| format!("Failed to serialize OAuth tokens: {e}"))?;
    save_credential_for_url(upstream_name, &json, upstream_url)
}

/// Validate that an upstream name is safe for use as a keyring key.
/// Must match `[a-z0-9_-]+` (same rule as upstream config validation).
fn validate_keyring_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Upstream name must not be empty".to_string());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        return Err(format!(
            "Upstream name '{name}' is invalid: must contain only lowercase letters, digits, hyphens, and underscores"
        ));
    }
    Ok(())
}

/// Read a credential for an upstream MCP server.
/// Returns `None` if no credential is stored (not an error).
#[cfg(test)]
pub(crate) fn read_upstream_credential(upstream_name: &str) -> Result<Option<String>, String> {
    Ok(
        crate::credentials::get(Credential::McpUpstream(upstream_name))?.map(|raw| {
            serde_json::from_str::<OriginBoundCredential>(&raw)
                .map(|bound| bound.value)
                .unwrap_or(raw)
        }),
    )
}

pub(crate) fn save_upstream_credential(upstream_name: &str, token: &str) -> Result<(), String> {
    crate::credentials::set(Credential::McpUpstream(upstream_name), token)
}

pub(crate) fn delete_upstream_credential(upstream_name: &str) -> Result<(), String> {
    crate::credentials::delete(Credential::McpUpstream(upstream_name))
}

// ---------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------

pub(crate) fn save_mcp_upstream_credential(
    name: String,
    token: String,
    header: Option<crate::mcp_upstream_config::UpstreamHeader>,
    url: String,
) -> Result<(), String> {
    save_mcp_upstream_credential_with_replace(name, token, header, url, false)
}

pub(crate) fn save_mcp_upstream_credential_with_replace(
    name: String,
    token: String,
    header: Option<crate::mcp_upstream_config::UpstreamHeader>,
    url: String,
    replace: bool,
) -> Result<(), String> {
    crate::config::ConfigFile::<crate::mcp_upstream_config::UpstreamMcpConfig>::new(
        crate::mcp_upstream_config::UPSTREAMS_FILE,
    )
    .update_with_strict(|config| {
        if !replace && header.is_none() && config.servers.iter().any(|s| s.name == name) {
            return Err(
                "Upstream already exists; saving its credential requires an explicit edit".into(),
            );
        }
        write_credential(&name, &token, header.as_ref(), &url, replace)?;
        Ok(((), false))
    })
}

/// Caller holds the upstream config lock, including across vault check/write.
pub(crate) fn write_credential(
    name: &str,
    token: &str,
    header: Option<&crate::mcp_upstream_config::UpstreamHeader>,
    url: &str,
    replace: bool,
) -> Result<String, String> {
    validate_keyring_name(name)?;
    let key = if let Some(header) = header {
        header.validate()?;
        reqwest::header::HeaderValue::from_str(token)
            .map_err(|_| "Invalid custom header value".to_string())?;
        header.credential_key(name)
    } else {
        name.to_string()
    };
    if !replace && crate::credentials::get(Credential::McpUpstream(&key))?.is_some() {
        return Err(
            "Upstream credential already exists; replacement requires an explicit edit".into(),
        );
    }
    save_credential_for_url(&key, token, url)
        .map_err(|_| "Failed to save upstream credential".to_string())?;
    Ok(key)
}

#[cfg(feature = "desktop")]
pub(crate) mod commands {
    #[tauri::command]
    pub(crate) fn save_mcp_upstream_credential(
        name: String,
        token: String,
        header: Option<crate::mcp_upstream_config::UpstreamHeader>,
        url: String,
        replace: Option<bool>,
        state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    ) -> Result<(), String> {
        super::save_with_refresh(&state, name, token, header, url, replace.unwrap_or(false))
    }

    #[tauri::command]
    pub(crate) fn delete_mcp_upstream_credential(
        name: String,
        header: Option<crate::mcp_upstream_config::UpstreamHeader>,
        state: tauri::State<'_, std::sync::Arc<crate::AppState>>,
    ) -> Result<(), String> {
        super::delete_with_refresh(&state, name, header)
    }
}

pub(crate) fn save_with_refresh(
    state: &crate::AppState,
    name: String,
    token: String,
    header: Option<crate::mcp_upstream_config::UpstreamHeader>,
    url: String,
    replace: bool,
) -> Result<(), String> {
    if replace {
        save_mcp_upstream_credential_with_replace(name, token, header, url, true)
    } else {
        save_mcp_upstream_credential(name, token, header, url)
    }?;
    crate::settings_changes::publish_change(state, "upstreams", true);
    Ok(())
}

pub(crate) fn delete_with_refresh(
    state: &crate::AppState,
    name: String,
    header: Option<crate::mcp_upstream_config::UpstreamHeader>,
) -> Result<(), String> {
    delete_mcp_upstream_credential(name, header)?;
    crate::settings_changes::publish_change(state, "upstreams", true);
    Ok(())
}

pub(crate) fn delete_mcp_upstream_credential(
    name: String,
    header: Option<crate::mcp_upstream_config::UpstreamHeader>,
) -> Result<(), String> {
    validate_keyring_name(&name)?;
    let key = if let Some(header) = header {
        header.validate()?;
        header.credential_key(&name)
    } else {
        name
    };
    delete_upstream_credential(&key).map_err(|_| "Failed to delete upstream credential".to_string())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: publishing before vault persistence, failing to publish clears, or IPC/HTTP owner drift.
    #[tokio::test]
    #[serial_test::serial]
    async fn legacy_upstream_owner_rejection_and_clear_publish_only_durable_changes() {
        let tmp = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(tmp.path().to_path_buf());
        crate::credentials::reset_test_faults();
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        let mut events = state.event_bus.subscribe();
        let save = |name: &str| {
            save_with_refresh(
                &state,
                name.into(),
                "legacy-owner-canary".into(),
                None,
                "https://example.com/mcp".into(),
                false,
            )
        };
        assert!(save("../invalid").is_err());
        assert!(events.try_recv().is_err());
        crate::credentials::MOCK_FAIL_WRITES.store(true, std::sync::atomic::Ordering::SeqCst);
        let rejected = save("legacy-owner-refresh");
        crate::credentials::reset_test_faults();
        assert!(rejected.is_err());
        assert!(events.try_recv().is_err());
        save("legacy-owner-refresh").unwrap();
        let first = events.try_recv().unwrap();
        delete_with_refresh(&state, "legacy-owner-refresh".into(), None).unwrap();
        let second = events.try_recv().unwrap();
        let (
            crate::state::AppEvent::SettingsChanged(first),
            crate::state::AppEvent::SettingsChanged(second),
        ) = (first, second)
        else {
            panic!("expected settings changes")
        };
        assert_eq!(first.section, "upstreams");
        assert_eq!(second.section, "upstreams");
        assert!(first.persisted && first.applied && second.persisted && second.applied);
        assert!(first.generation < second.generation);
        assert!(events.try_recv().is_err());
        assert!(
            !serde_json::to_string(&(first, second))
                .unwrap()
                .contains("legacy-owner-canary")
        );
    }

    // Catches: a duplicate add replacing the existing upstream's vault entry
    // before config validation rejects the duplicate name.
    #[test]
    #[serial_test::serial]
    fn duplicate_upstream_credential_write_preserves_existing_secret() {
        let tmp = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(tmp.path().to_path_buf());
        let name = "duplicate-add-regression";
        let original_url = "https://original.example/mcp";
        save_credential_for_url(name, "original-secret", original_url).unwrap();

        let result = save_mcp_upstream_credential(
            name.into(),
            "replacement-secret".into(),
            None,
            "https://different.example/mcp".into(),
        );

        assert_eq!(
            read_credential_for_url(name, original_url).unwrap(),
            Some("original-secret".into()),
            "a rejected add must preserve the original secret and origin",
        );
        assert!(result.is_err(), "replacement requires an explicit edit");
        delete_upstream_credential(name).unwrap();
    }

    // Catches: same-origin duplicate writes replacing OAuth, or the explicit
    // edit path becoming unable to replace a credential after safe defaults.
    #[test]
    #[serial_test::serial]
    fn same_origin_duplicate_requires_explicit_credential_replacement() {
        let tmp = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(tmp.path().to_path_buf());
        let name = "explicit-replacement-regression";
        let url = "https://example.com/mcp";
        save_oauth_tokens(name, &sample_oauth_token_set(), url).unwrap();
        let original = read_credential_for_url(name, url).unwrap();
        assert!(
            save_mcp_upstream_credential(name.into(), "replacement".into(), None, url.into())
                .is_err()
        );
        assert_eq!(read_credential_for_url(name, url).unwrap(), original);
        save_mcp_upstream_credential_with_replace(
            name.into(),
            "replacement".into(),
            None,
            url.into(),
            true,
        )
        .unwrap();
        assert_eq!(
            read_credential_for_url(name, url).unwrap().as_deref(),
            Some("replacement")
        );
        delete_upstream_credential(name).unwrap();
    }

    // These tests interact with the real OS keyring. Write tests are #[ignore]
    // because macOS prompts for Keychain access interactively, blocking CI/automated runs.
    // Run manually with: cargo test mcp_upstream_credentials -- --ignored

    const TEST_UPSTREAM: &str = "tuicommander-test-upstream-credential";

    #[test]
    fn read_nonexistent_returns_none() {
        let result = read_upstream_credential("nonexistent-upstream-that-does-not-exist-xyz");
        match result {
            Ok(None) => {} // Expected: no credential stored
            Ok(Some(_)) => panic!("Expected None for nonexistent credential"),
            Err(e) => {
                // On systems without a keyring backend, this may error — skip gracefully
                eprintln!("Skipping test (no keyring backend): {e}");
            }
        }
    }

    #[test]
    #[ignore = "requires interactive Keychain access on macOS"]
    fn save_read_delete_round_trip() {
        let token = "test-token-abc123";

        // Save
        match save_upstream_credential(TEST_UPSTREAM, token) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("Skipping test (no keyring backend): {e}");
                return;
            }
        }

        // Read back
        let read = read_upstream_credential(TEST_UPSTREAM).unwrap();
        assert_eq!(read, Some(token.to_string()));

        // Delete
        delete_upstream_credential(TEST_UPSTREAM).unwrap();

        // Verify deleted
        let after_delete = read_upstream_credential(TEST_UPSTREAM).unwrap();
        assert_eq!(after_delete, None);
    }

    // -- validate_keyring_name --

    #[test]
    fn valid_keyring_names() {
        assert!(validate_keyring_name("my-server").is_ok());
        assert!(validate_keyring_name("server_1").is_ok());
        assert!(validate_keyring_name("a").is_ok());
        assert!(validate_keyring_name("abc-def_123").is_ok());
    }

    #[test]
    fn empty_keyring_name_rejected() {
        assert!(validate_keyring_name("").is_err());
    }

    #[test]
    fn uppercase_keyring_name_rejected() {
        assert!(validate_keyring_name("MyServer").is_err());
    }

    #[test]
    fn keyring_name_with_spaces_rejected() {
        assert!(validate_keyring_name("my server").is_err());
    }

    #[test]
    fn keyring_name_with_path_separators_rejected() {
        assert!(validate_keyring_name("../etc/passwd").is_err());
    }

    #[test]
    fn keyring_name_with_special_chars_rejected() {
        assert!(validate_keyring_name("server;drop").is_err());
    }

    #[test]
    fn delete_nonexistent_is_idempotent() {
        let result = delete_upstream_credential("nonexistent-upstream-that-does-not-exist-xyz");
        match result {
            Ok(()) => {} // Expected: idempotent
            Err(e) => {
                eprintln!("Skipping test (no keyring backend): {e}");
            }
        }
    }

    // -- StoredCredential / OAuthTokenSet tests --

    fn sample_oauth_token_set() -> OAuthTokenSet {
        OAuthTokenSet {
            access_token: "eyJhbGciOiJSUzI1NiJ9.test".to_string(),
            refresh_token: Some("dGVzdC1yZWZyZXNo".to_string()),
            expires_at: Some(1_700_000_000),
            token_endpoint: "https://auth.example.com/token".to_string(),
            client_id: "tuic-client-abc".to_string(),
            client_secret: None,
            scope: Some("read write".to_string()),
            resource: Some("https://api.example.com".to_string()),
        }
    }

    #[test]
    fn stored_credential_bearer_serde_round_trip() {
        let cred = StoredCredential::Bearer {
            token: "sk-test-123".to_string(),
        };
        let json = serde_json::to_string(&cred).unwrap();
        let parsed: StoredCredential = serde_json::from_str(&json).unwrap();
        assert_eq!(cred, parsed);
        assert!(json.contains(r#""type":"bearer""#));
    }

    #[test]
    fn stored_credential_oauth2_serde_round_trip() {
        let cred = StoredCredential::Oauth2(sample_oauth_token_set());
        let json = serde_json::to_string(&cred).unwrap();
        let parsed: StoredCredential = serde_json::from_str(&json).unwrap();
        assert_eq!(cred, parsed);
        assert!(json.contains(r#""type":"oauth2""#));
    }

    #[test]
    fn stored_credential_oauth2_without_optionals() {
        let set = OAuthTokenSet {
            access_token: "token".to_string(),
            refresh_token: None,
            expires_at: None,
            token_endpoint: "https://auth.example.com/token".to_string(),
            client_id: "client".to_string(),
            client_secret: None,
            scope: None,
            resource: None,
        };
        let cred = StoredCredential::Oauth2(set);
        let json = serde_json::to_string(&cred).unwrap();
        // Optionals should be omitted
        assert!(!json.contains("refresh_token"));
        assert!(!json.contains("expires_at"));
        assert!(!json.contains("scope"));
        assert!(!json.contains("\"resource\""));
        // Round-trip
        let parsed: StoredCredential = serde_json::from_str(&json).unwrap();
        assert_eq!(cred, parsed);
    }

    #[test]
    fn parse_credential_plain_string_becomes_bearer() {
        let cred = parse_credential("sk-my-static-token");
        assert_eq!(
            cred,
            StoredCredential::Bearer {
                token: "sk-my-static-token".to_string()
            }
        );
    }

    #[test]
    fn parse_credential_json_bearer() {
        let json = r#"{"type":"bearer","token":"sk-structured"}"#;
        let cred = parse_credential(json);
        assert_eq!(
            cred,
            StoredCredential::Bearer {
                token: "sk-structured".to_string()
            }
        );
    }

    #[test]
    fn parse_credential_json_oauth2() {
        let set = sample_oauth_token_set();
        let json = serde_json::to_string(&StoredCredential::Oauth2(set.clone())).unwrap();
        let cred = parse_credential(&json);
        assert_eq!(cred, StoredCredential::Oauth2(set));
    }

    #[test]
    fn parse_credential_malformed_json_becomes_bearer() {
        // A JSON array is not a valid StoredCredential
        let cred = parse_credential("[1,2,3]");
        assert_eq!(
            cred,
            StoredCredential::Bearer {
                token: "[1,2,3]".to_string()
            }
        );
    }

    #[test]
    fn parse_credential_empty_string_becomes_bearer() {
        let cred = parse_credential("");
        assert_eq!(
            cred,
            StoredCredential::Bearer {
                token: String::new()
            }
        );
    }

    #[test]
    fn access_token_returns_correct_value() {
        let bearer = StoredCredential::Bearer {
            token: "bearer-tok".to_string(),
        };
        assert_eq!(bearer.access_token(), "bearer-tok");

        let oauth = StoredCredential::Oauth2(sample_oauth_token_set());
        assert_eq!(oauth.access_token(), "eyJhbGciOiJSUzI1NiJ9.test");
    }

    #[test]
    fn is_token_valid_no_expiry_returns_true() {
        // RFC 6749 §5.1: expires_in is OPTIONAL. ASes that omit it must not
        // force a refresh on every request — we trust the token until the
        // upstream returns 401 and we transition into NeedsAuth.
        let mut set = sample_oauth_token_set();
        set.expires_at = None;
        assert!(is_token_valid(&set));
    }

    #[test]
    fn is_token_valid_expired_returns_false() {
        let mut set = sample_oauth_token_set();
        // Set expiry to 1970 — definitely expired
        set.expires_at = Some(100);
        assert!(!is_token_valid(&set));
    }

    #[test]
    fn is_token_valid_within_margin_returns_false() {
        let mut set = sample_oauth_token_set();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        // Expires in 30 seconds — within 60s margin
        set.expires_at = Some(now + 30);
        assert!(!is_token_valid(&set));
    }

    #[test]
    fn is_token_valid_future_returns_true() {
        let mut set = sample_oauth_token_set();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        // Expires in 5 minutes — well beyond margin
        set.expires_at = Some(now + 300);
        assert!(is_token_valid(&set));
    }

    #[test]
    #[ignore = "requires interactive Keychain access on macOS"]
    fn overwrite_credential() {
        let token_v1 = "token-v1";
        let token_v2 = "token-v2";

        match save_upstream_credential(TEST_UPSTREAM, token_v1) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("Skipping test (no keyring backend): {e}");
                return;
            }
        }

        // Overwrite
        save_upstream_credential(TEST_UPSTREAM, token_v2).unwrap();

        // Read latest
        let read = read_upstream_credential(TEST_UPSTREAM).unwrap();
        assert_eq!(read, Some(token_v2.to_string()));

        // Cleanup
        delete_upstream_credential(TEST_UPSTREAM).unwrap();
    }
}
