//! Saved keys: when one is used without a question, and where its value may appear.
use super::vault::{Change, Source};
use super::*;
#[cfg(unix)]
use crate::AppState;
use std::sync::Arc;

const VALUE: &str = "vault-canary-3694";

fn change(json: serde_json::Value) -> Change {
    serde_json::from_value(json).unwrap()
}

fn add(name: &str) {
    vault::apply(change(serde_json::json!({
        "action": "add", "name": name,
        "source": {"kind": "value", "value": VALUE},
    })))
    .unwrap();
}

/// A damaged or partial document written around the vault, as disk damage would.
#[cfg(unix)]
fn store_raw(name: &str, document: &str) {
    crate::credentials::set(crate::credentials::Credential::VaultKey(name), document).unwrap();
}

// Catches: a saved key replaced without its value rules, a name that
// shadows TUIC's own variables, and a second key that overwrites the first.
#[test]
fn invalid_keys_are_refused_and_an_existing_key_is_kept() {
    add("T_KEEP");
    let value = |text: &str| serde_json::json!({"kind": "value", "value": text});
    for (name, source) in [
        ("T_KEEP", value("replacement")),
        ("NOT=ENV", value("v")),
        ("TUIC_SESSION", value("v")),
        ("T_EMPTY", value("")),
        (
            "T_REF",
            serde_json::json!({"kind": "one_password", "reference": "--help", "account": null}),
        ),
        (
            "T_REF",
            serde_json::json!({"kind": "one_password", "reference": "op://v/i/f", "account": "--config=/x"}),
        ),
    ] {
        assert!(
            vault::apply(change(serde_json::json!({
                "action": "add", "name": name, "source": source,
            })))
            .is_err(),
            "{name}"
        );
    }
    let Source::Value { .. } = &vault::load().unwrap()["T_KEEP"].source else {
        panic!("the source changed");
    };
    assert_eq!(
        vault::load().unwrap()["T_KEEP"]
            .source
            .resolve(&NoProvider)
            .unwrap()
            .as_str(),
        VALUE
    );
    assert!(!vault::load().unwrap().contains_key("T_REF"));
}

struct NoProvider;
impl provider::SecretProvider for NoProvider {
    fn resolve(
        &self,
        _: &provider::SecretRef,
    ) -> Result<Zeroizing<String>, provider::ProviderError> {
        Err(provider::ProviderError::Locked)
    }
}

// Catches: an agent that adds a key over HTTP, from another window, with a
// guessed nonce or through a normal secret form.
#[tokio::test]
async fn only_the_private_window_changes_the_vault() {
    use axum::{body::Body, extract::ConnectInfo, http::Request};
    use tower::ServiceExt;
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let form = state
        .secrets
        .open_with_sink(Form::vault(true), Some(Sink::Vault))
        .unwrap();
    let label = format!("secret-{}", form.id);
    let attempt = |label: &str, nonce: &str| {
        vault_window::change_native(
            &state,
            label,
            nonce,
            change(serde_json::json!({
                "action": "add", "name": "T_WINDOW",
                "source": {"kind": "value", "value": VALUE},
            })),
        )
    };
    assert!(attempt(&label, &form.nonce).is_err(), "no native window");
    *state.secrets.window.lock() = Some(label.clone());
    assert!(attempt("main", &form.nonce).is_err());
    assert!(attempt(&label, "guessed").is_err());
    let router = crate::mcp_http::build_router(state.clone(), false, true).layer(axum::Extension(
        ConnectInfo("127.0.0.1:12345".parse::<std::net::SocketAddr>().unwrap()),
    ));
    let submission = serde_json::json!({
        "nonce": form.nonce, "status": "stored", "values": {"T_WINDOW": VALUE}, "template": null,
    });
    for (method, path, body, expected) in [
        (
            "GET",
            format!("/secrets/forms/{}", form.nonce),
            String::new(),
            404,
        ),
        (
            "POST",
            "/secrets/forms/submit".into(),
            submission.to_string(),
            400,
        ),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected);
    }
    assert!(!vault::load().unwrap().contains_key("T_WINDOW"));
    let view = attempt(&label, &form.nonce).unwrap_or_else(|error| panic!("{error}"));
    let view = serde_json::to_string(&view).unwrap();
    assert!(view.contains("T_WINDOW") && !view.contains(VALUE), "{view}");
    *state.secrets.window.lock() = None;
    state.secrets.clear();
    assert!(
        attempt(&label, &form.nonce).is_err(),
        "the closed window still writes"
    );
}

// Catches: one damaged key that hides the others from the person, that cannot be replaced
// or deleted, that a new key overwrites, or whose document reaches a list.
#[cfg(unix)]
#[tokio::test]
async fn a_damaged_key_is_listed_and_can_be_replaced_or_deleted() {
    let state = crate::state::tests_support::make_test_app_state();
    let form = state
        .secrets
        .open_with_sink(Form::vault(false), Some(Sink::Vault))
        .unwrap();
    let label = format!("secret-{}", form.id);
    *state.secrets.window.lock() = Some(label.clone());
    let source = serde_json::json!({"kind": "value", "value": "replacement"});
    let window = |json: serde_json::Value| {
        vault_window::change_native(&state, &label, &form.nonce, change(json))
            .map(|view| serde_json::to_value(view).unwrap())
    };
    let listed = || {
        let overview = serde_json::to_value(vault_window::overview(&state)).unwrap();
        assert_eq!(overview["readable"], true);
        assert!(!overview.to_string().contains(VALUE), "{overview}");
        overview["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|key| (key["name"].to_string(), key["damaged"] == true))
            .collect::<Vec<_>>()
    };
    let damage = || store_raw("T_DAMAGED", &format!(r#"{{"source":"{VALUE}"}}"#));
    let names = |damaged| {
        vec![
            (r#""T_DAMAGED""#.to_owned(), damaged),
            (r#""T_GOOD""#.to_owned(), false),
        ]
    };
    add("T_GOOD");
    damage();
    assert_eq!(listed(), names(true));
    let view = window(serde_json::json!({"action": "read"})).unwrap();
    assert_eq!(
        view["keys"][0],
        serde_json::json!({"name": "T_DAMAGED", "source": "damaged", "saved_ms": null})
    );
    assert_eq!(view["keys"][1]["source"], "value");
    assert!(
        window(serde_json::json!({"action": "add", "name": "T_DAMAGED", "source": source}))
            .is_err()
    );
    assert_eq!(listed(), names(true));

    window(serde_json::json!({"action": "replace", "name": "T_DAMAGED", "source": source}))
        .unwrap();
    assert_eq!(listed(), names(false));
    assert_eq!(
        vault::load().unwrap()["T_DAMAGED"]
            .source
            .resolve(&NoProvider)
            .unwrap()
            .as_str(),
        "replacement"
    );

    damage();
    window(serde_json::json!({"action": "delete", "name": "T_DAMAGED"})).unwrap();
    assert_eq!(listed(), names(false)[1..]);
    assert!(vault::load().unwrap().contains_key("T_GOOD"));
    *state.secrets.window.lock() = None;
}

// Catches: the register keeping rows past 90 days or losing a newer one.
#[test]
fn the_register_keeps_ninety_days() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = dir.path().join(crate::db::TUIC_DB);
    let conn = crate::db::open_with(&path, &crate::db::TUIC_SCHEMA).unwrap();
    let day = 86_400_000_i64;
    let now = 400 * day;
    for (key, age) in [("OLD", 91), ("FRESH", 89)] {
        conn.execute(
            "INSERT INTO vault_uses (used_ms,key_name,session_id,argv,cwd)
             VALUES (?1,?2,'s','[]','/')",
            rusqlite::params![now - age * day, key],
        )
        .unwrap();
    }
    crate::db::retention::run(
        dir.path(),
        &Default::default(),
        now,
        &crate::db::retention::InUse::default(),
    );
    let left: Vec<String> = conn
        .prepare("SELECT key_name FROM vault_uses")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(left, ["FRESH"]);
}

#[cfg(unix)]
mod session {
    use super::*;

    #[derive(Clone, Default)]
    struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    async fn secret(
        state: &Arc<AppState>,
        args: serde_json::Value,
        connection: Option<&str>,
    ) -> serde_json::Value {
        handle_secret(state, &args, connection, true).await
    }

    // Catches: the value of a saved key in a tool result, an error, a log line, the
    // Settings list or the register; a use without a register row; a question for a
    // command that uses only saved keys; a form value that leaves without a question
    // because a saved key is in the same command; and a saved key used from another
    // machine.
    #[tokio::test]
    async fn an_agent_uses_a_saved_key_at_once_and_never_sees_its_value() {
        let logs = Capture::default();
        let writer = logs.clone();
        let _logging = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_writer(move || writer.clone())
                .with_max_level(tracing::Level::TRACE)
                .finish(),
        );
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().join("config"));
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        state.config.write().services.server.enabled = false;
        state.mcp.to_session.insert("mcp".into(), "session".into());
        add("T_RUN");
        state.secrets.insert_for_test("T_FORM", "form-canary-3694");

        let list = secret(&state, serde_json::json!({"action": "list"}), Some("mcp")).await;
        assert_eq!(
            list,
            serde_json::json!({"status": "ok", "keys": [{"name": "T_RUN"}]})
        );
        let started = root.path().join("started");
        let script = format!(
            "touch '{}'; echo \"$T_RUN {VALUE}\"; echo \"$T_RUN\" >&2",
            started.display()
        );
        let run = |keys: &[&str]| {
            serde_json::json!({
                "action": "run", "names": keys, "argv": ["/bin/sh", "-c", script], "cwd": "/",
            })
        };
        let absent = secret(&state, run(&["T_ABSENT"]), Some("mcp")).await;
        assert_eq!(absent["status"], "missing", "{absent}");
        let remote = handle_secret(&state, &run(&["T_RUN"]), Some("mcp"), false).await;
        assert_eq!(remote["status"], "local_only", "{remote}");
        // The person is asked about the form value, and this host has no way to ask.
        let mixed = secret(&state, run(&["T_RUN", "T_FORM"]), Some("mcp")).await;
        assert!(
            mixed["error"]
                .as_str()
                .is_some_and(|error| error.contains("Remote Access is off")),
            "{mixed}"
        );
        assert!(!started.exists(), "a refused command started");

        let done = secret(&state, run(&["T_RUN"]), Some("mcp")).await;
        assert_eq!(
            done,
            serde_json::json!({
                "status": "completed", "exit_code": 0,
                "stdout": "[REDACTED] [REDACTED]\n", "stderr": "[REDACTED]\n",
            })
        );
        assert!(started.exists());
        let overview = serde_json::to_value(vault_window::overview(&state)).unwrap();
        for reply in [&list, &absent, &remote, &mixed, &done, &overview] {
            assert!(!reply.to_string().contains(VALUE), "{reply}");
        }

        let conn = crate::db::open(&state.data_dir.join(crate::db::TUIC_DB)).unwrap();
        let rows: Vec<(String, String, String)> = conn
            .prepare("SELECT key_name, session_id, argv FROM vault_uses")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(rows.len(), 1, "only the command that ran is a use");
        assert_eq!(
            (rows[0].0.as_str(), rows[0].1.as_str()),
            ("T_RUN", "session")
        );
        assert!(rows[0].2.contains("[REDACTED]") && !rows[0].2.contains(VALUE));
        let logged = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert!(!logged.contains(VALUE), "value in logs");
    }

    // Catches: an unreadable store or a damaged entry reported as "no such key", a
    // command that starts without its key, a damaged entry explained as a locked store,
    // or a hint that quotes the damaged document.
    #[tokio::test]
    async fn an_unreadable_vault_refuses_with_its_reason() {
        use std::sync::atomic::Ordering;
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        add("T_LOCKED");
        let run = serde_json::json!({
            "action": "run", "names": ["T_LOCKED"], "argv": ["/bin/echo"], "cwd": "/",
        });
        let list = serde_json::json!({"action": "list"});
        let refused = |reply: serde_json::Value| {
            assert_eq!(reply["status"], "vault_unreadable", "{reply}");
        };
        crate::credentials::MOCK_FAIL_READS.store(true, Ordering::SeqCst);
        let replies = [
            secret(&state, run.clone(), Some("mcp")).await,
            secret(&state, list.clone(), Some("mcp")).await,
        ];
        crate::credentials::MOCK_FAIL_READS.store(false, Ordering::SeqCst);
        crate::credentials::reset_test_faults();
        assert_eq!(
            replies[0]["hint"],
            "The key store cannot be read: it is locked, refused access or its file is damaged. The command did not start. Unlock the store or allow access, then try again. The TUIC log names the reason."
        );
        replies.into_iter().for_each(refused);

        store_raw("T_DAMAGED", &format!(r#"{{"source":"{VALUE}"}}"#));
        let damaged = secret(&state, run, Some("mcp")).await;
        assert_eq!(
            damaged["hint"],
            "The key store can be read, but a saved key in it is damaged. The command did not start. Trying again does not help. The TUIC log names the damaged key. Until it is repaired, request the values in a private form."
        );
        refused(damaged);
        refused(secret(&state, list, Some("mcp")).await);
        crate::credentials::delete(crate::credentials::Credential::VaultKey("T_DAMAGED")).unwrap();
    }
}
