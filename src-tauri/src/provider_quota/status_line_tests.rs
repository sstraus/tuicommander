use super::*;
#[cfg(unix)]
use std::sync::Arc;

const STDIN: &str = include_str!("fixtures/claude-status-line-stdin.json");

fn stdin_for(project: &Path) -> String {
    // Spliced into JSON string values, so a Windows path's `\` is escaped.
    let spelled = serde_json::to_string(&project.to_string_lossy()).unwrap();
    STDIN.replace("\"/work/project\"", &spelled)
}

// Catches: the user status line disappears or changes behind the relay — the
// wrong settings source wins, stdin is altered (trailing newline lost) or the
// command runs without the session's cwd. Drives the generated `claude.json`
// command through the production router on a Unix socket, as Claude runs it.
#[cfg(unix)]
#[tokio::test]
async fn relayed_status_line_output_matches_user_command() {
    use std::io::Write;
    use std::process::Stdio;

    let dir = crate::test_support::short_socket_tempdir();
    let config = dir.path().join("claude config");
    let project = dir.path().join("project");
    let tuic = dir.path().join("tuic");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.json"),
        r#"{"statusLine":{"type":"command","command":"printf user-level"}}"#,
    )
    .unwrap();
    // Project settings outrank user settings; this is the command Claude runs.
    let user_command = r#"printf 'SL['; cat; printf '] %s' "$PWD""#;
    std::fs::write(
        project.join(".claude/settings.json"),
        serde_json::json!({"statusLine": {"type": "command", "command": user_command, "padding": 2}})
            .to_string(),
    )
    .unwrap();
    crate::agent_hook_launch::regenerate_launch_assets(&tuic).unwrap();
    let settings: Value =
        serde_json::from_slice(&std::fs::read(tuic.join("agent-hooks/claude.json")).unwrap())
            .unwrap();
    assert_eq!(
        settings["statusLine"].as_object().unwrap().len(),
        2,
        "only type and command, so the user's padding and refreshInterval apply"
    );
    let relay = settings["statusLine"]["command"]
        .as_str()
        .unwrap()
        .to_owned();

    std::fs::write(
        config.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"status-line-fixture"}}"#,
    )
    .unwrap();
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    state.provider_quota.register_owner(
        crate::provider_quota::adapters::claude_code_with_credentials(|key| {
            std::fs::read_to_string(Path::new(&key.credential).join(".credentials.json"))
                .map_err(|error| crate::provider_quota::QuotaError::Contract(error.to_string()))
        }),
    );
    crate::provider_quota::adapters::register(&state.provider_quota);
    let mut changes = state.provider_quota.subscribe();
    let socket = dir.path().join("q.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let router = crate::mcp_http::build_router(state.clone(), false, false);
    tokio::spawn(async move { axum::serve(listener, router).await });

    let stdin = format!("{}\n\n", stdin_for(&project).trim_end());
    let run = |command: String, relayed: bool| {
        let (project, config, socket, stdin) = (
            project.clone(),
            config.clone(),
            socket.clone(),
            stdin.clone(),
        );
        tokio::task::spawn_blocking(move || {
            let mut child = tuic_ipc::process::background_command("/bin/sh");
            child
                .args(["-c", &command])
                .current_dir(&project)
                .env("CLAUDE_CONFIG_DIR", &config)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
            if relayed {
                child
                    .env("TUIC_SESSION", "tab-1")
                    .env("TUIC_SOCKET", &socket);
            }
            let mut child = child.spawn().unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(stdin.as_bytes())
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success());
            output.stdout
        })
    };
    let expected = run(user_command.to_owned(), false).await.unwrap();
    let actual = run(relay, true).await.unwrap();
    assert!(
        String::from_utf8_lossy(&expected).contains("}\n\n] "),
        "the fixture must end in newlines, or exact stdin is not tested"
    );
    assert_eq!(
        String::from_utf8_lossy(&actual),
        String::from_utf8_lossy(&expected),
        "the relay must print exactly what the user's status line prints"
    );

    let key = SubscriptionKey::new("claude-code", "anthropic", config.to_string_lossy());
    let snapshot = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(snapshot) = state.provider_quota.get(&key).snapshot {
                break snapshot;
            }
            changes.recv().await.unwrap();
        }
    })
    .await
    .expect("relayed windows reach the registry asynchronously");
    let used: Vec<_> = snapshot.windows.iter().map(|w| w.used_percent).collect();
    assert_eq!(used, [11.0, 29.0]);
    assert_eq!(snapshot.source, QuotaSource::Passive);
}

// Catches: a status line with `refreshInterval` repeats one payload every few
// seconds; stamping each repeat with the arrival time would keep an hours-old
// value fresh forever and suppress the active read.
#[test]
fn repeated_status_line_payload_keeps_its_first_observation_time() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let config = dir.path().to_string_lossy().into_owned();
    let body = stdin_for(dir.path());
    let first = relay(&body, &config, "/home/user", 1_000);
    let key = first.changed.expect("first payload is stored");
    assert!(
        relay(&body, &config, "/home/user", 900_000)
            .changed
            .is_none()
    );
    let owner = crate::provider_quota::adapters::claude_code();
    let observed = owner
        .observed(&key)
        .expect("observed() returns relayed windows");
    assert_eq!(observed.observed_at_ms, 1_000);
    assert_eq!(
        observed.windows[1].resets_at.as_deref(),
        Some("2026-11-15T15:00:00+00:00")
    );
    let changed = body.replace("\"used_percentage\": 11", "\"used_percentage\": 12");
    assert!(
        relay(&changed, &config, "/home/user", 950_000)
            .changed
            .is_some()
    );
    assert_eq!(owner.observed(&key).unwrap().observed_at_ms, 950_000);
}

// Catches: an idle Claude tab on the same account re-sends the rate_limits of its
// last response on every refresh. Stored as the newest value, that stale payload
// rolls the quota view back to a lower percent of the same window, and it flips
// back and forth while several tabs share one account.
#[test]
fn stale_status_line_from_an_idle_session_does_not_roll_the_quota_back() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let config = dir.path().to_string_lossy().into_owned();
    let payload = |five_hour: u32| {
        format!(
            r#"{{"rate_limits":{{"five_hour":{{"used_percentage":{five_hour},"resets_at":1794519600}},"seven_day":{{"used_percentage":29,"resets_at":1794754800}}}}}}"#
        )
    };
    let busy_tab = relay(&payload(60), &config, "/nonexistent-home", 2_000);
    let key = busy_tab.changed.expect("the first payload is stored");
    // The idle tab still holds the value of its last response, same window.
    relay(&payload(40), &config, "/nonexistent-home", 3_000);
    let observed = crate::provider_quota::adapters::claude_code()
        .observed(&key)
        .expect("relayed value");
    assert_eq!(
        observed.windows[0].used_percent, 60.0,
        "a lower percent for the same resets_at is an older reading"
    );
}

// Catches a quota fingerprint read holding the HTTP command reply, or publishing
// passive quota before its identity check; the gate is an owned credential socket.
#[cfg(unix)]
#[tokio::test]
async fn relay_replies_while_identity_is_blocked_then_publishes_latest_quota() {
    use axum::{body::Body, http::Request};
    use tokio::io::AsyncWriteExt;
    use tower::ServiceExt;

    let dir = crate::test_support::short_socket_tempdir();
    std::fs::write(
        dir.path().join("settings.json"),
        r#"{"statusLine":{"command":"printf fixture-status"}}"#,
    )
    .unwrap();
    let listener = tokio::net::UnixListener::bind(dir.path().join("credential.sock")).unwrap();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let (entered, started) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let mut first = Some((entered, released));
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            if let Some((entered, released)) = first.take() {
                let _ = entered.send(());
                let _ = released.await;
            }
            stream
                .write_all(br#"{"claudeAiOauth":{"accessToken":"fixture-account"}}"#)
                .await
                .unwrap();
        }
    });
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    state.provider_quota.register_owner(
        crate::provider_quota::adapters::claude_code_with_credentials(|key| {
            use std::io::Read;
            let mut stream = std::os::unix::net::UnixStream::connect(
                Path::new(&key.credential).join("credential.sock"),
            )
            .map_err(|e| crate::provider_quota::QuotaError::Contract(e.to_string()))?;
            let mut credential = String::new();
            stream
                .read_to_string(&mut credential)
                .map_err(|e| crate::provider_quota::QuotaError::Contract(e.to_string()))?;
            Ok(credential)
        }),
    );
    let app = crate::mcp_http::build_router(state.clone(), false, false);
    let request = |percent: u32| {
        Request::post("/sessions/tab-fixture/claude-status-line")
            .header("x-claude-config-dir", dir.path().to_str().unwrap())
            .header("x-home", dir.path().to_str().unwrap())
            .body(Body::from(stdin_for(dir.path()).replace(
                "\"used_percentage\": 11",
                &format!("\"used_percentage\": {percent}"),
            )))
            .unwrap()
    };
    let mut changes = state.provider_quota.subscribe();
    let mut reply = tokio::spawn(app.clone().oneshot(request(11)));
    tokio::time::timeout(std::time::Duration::from_secs(5), started)
        .await
        .expect("fixture reader must reach its gate")
        .unwrap();
    let response = tokio::time::timeout(std::time::Duration::from_secs(2), &mut reply).await;
    if response.is_err() {
        drop(release);
        let _ = reply.await;
        server.abort();
        panic!("the user's command reply waited for the credential gate");
    }
    let response = response.unwrap().unwrap().unwrap();
    let body = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    assert_eq!(body.as_ref(), b"printf fixture-status");
    let key = SubscriptionKey::new("claude-code", "anthropic", dir.path().to_string_lossy());
    assert!(
        state.provider_quota.get(&key).snapshot.is_none(),
        "quota must not be attributed before the identity check completes"
    );
    // Distinct observation times, rather than a sub-millisecond timestamp tie.
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    for percent in 12..=20 {
        let response = app.clone().oneshot(request(percent)).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(body.as_ref(), b"printf fixture-status");
    }
    drop(release);
    let latest = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let view = changes.recv().await.unwrap();
            if view.snapshot.as_ref().is_some_and(|snapshot| {
                (snapshot.windows[0].used_percent - 20.0).abs() < f64::EPSILON
            }) {
                break view;
            }
        }
    })
    .await
    .expect("coalesced quota work must publish the newest update");
    let snapshot = latest.snapshot.unwrap();
    assert_eq!(
        snapshot
            .windows
            .iter()
            .map(|w| w.used_percent)
            .collect::<Vec<_>>(),
        [20.0, 29.0]
    );
    assert_eq!(snapshot.source, QuotaSource::Passive);
    server.abort();
}
