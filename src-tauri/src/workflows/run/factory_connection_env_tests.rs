//! Real ACP children assert the connection environment, not an internal label.
use super::*;
use crate::workflows::run::{
    native_test_support::Fixture,
    neutral_execution::NeutralExecutionCommand,
    neutral_model_adapter::run_request,
    neutral_model_adapter_tests::{NoTools, fixture, request},
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

// Catches missing propagation, crossover/caching, stale lease launch,
// secret persistence/error disclosure, and fresh launch after cancellation/restart.
#[tokio::test]
async fn workflow_connection_env_is_run_scoped_fresh_refused_and_redacted() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let f = Fixture::new();
    let run = super::tests::live_factory_run(&f, 's');
    let credentials = &f.state.workflow_runtime.factory_credentials;
    let socket_dir = crate::test_support::short_socket_tempdir();
    let socket = socket_dir.path().join("node.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    credentials.configure(socket.clone()).unwrap();
    let reply = Arc::new(parking_lot::Mutex::new((
        "200 OK",
        json!({"token":"subscription-marker-first"}).to_string(),
    )));
    let calls = Arc::new(parking_lot::Mutex::new(Vec::<Value>::new()));
    let node = tokio::spawn({
        let reply = reply.clone();
        let calls = calls.clone();
        async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                assert_eq!(line, "POST /credential HTTP/1.1\r\n");
                let mut size = None;
                loop {
                    line.clear();
                    stream.read_line(&mut line).await.unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.strip_prefix("Content-Length: ") {
                        size = Some(value.trim().parse::<usize>().unwrap());
                    }
                }
                let mut body = vec![0; size.unwrap()];
                stream.read_exact(&mut body).await.unwrap();
                calls.lock().push(serde_json::from_slice(&body).unwrap());
                let (status, body) = reply.lock().clone();
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
                stream.shutdown().await.unwrap();
            }
        }
    });
    let (protocol, runtime) = fixture("{\"next\":7}", false);
    let original = std::fs::read_to_string(protocol.path().join("scenario.jsonl")).unwrap();
    // One run, two new connections: a cached token fails the second child's oracle.
    for marker in ["subscription-marker-first", "subscription-marker-refreshed"] {
        *reply.lock() = ("200 OK", json!({"token":marker}).to_string());
        let step = json!({"step":"expect_env","name":"OPENAI_CODEX_ACCESS_TOKEN","value":marker});
        std::fs::write(
            protocol.path().join("scenario.jsonl"),
            format!("{step}\n{original}"),
        )
        .unwrap();
        let result = run_request(
            &crate::acp::AcpClientManager::new(),
            &request(),
            &runtime,
            protocol.path().into(),
            Some((credentials, &f.owner, &run.run.id)),
            Arc::new(NoTools),
            |_| Ok(()),
        )
        .await
        .unwrap();
        assert_eq!(result, BTreeMap::from([("next".into(), json!(7))]));
    }
    assert_eq!(calls.lock().len(), 2);
    assert!(calls.lock().iter().all(|call| call == &json!({"kind":"openai-codex", "repository":"owner/repo", "bearer":"fb1_factory-fixture-bearer"})));
    // Foreign project/request/run references must fail before resolution.
    let reference = format!("fbl1_{}", "s".repeat(43));
    let mut foreign = run.run.request.clone();
    foreign.publication.project.push_str("/foreign");
    assert!(credentials.admit(Some(&reference), &foreign).is_err());
    foreign = run.run.request.clone();
    foreign.request_id.push_str("foreign");
    assert!(credentials.admit(Some(&reference), &foreign).is_err());
    assert!(
        credentials
            .bind(Some(&reference), &run.run.request, "foreign-run")
            .is_err()
    );
    // A second legitimate run gets its own resolution, never the first token.
    let other = f.start(
        "publication.github",
        run.run.request.inputs["request"].clone(),
    );
    let other_reference = format!("fbl1_{}", "t".repeat(43));
    credentials
        .register(Registration {
            reference: other_reference.clone(),
            bearer: "fb1_other-run-fixture".into(),
            request_id: other.run.request.request_id.clone(),
            project: other.run.request.publication.project.clone(),
            repository: "owner/repo".into(),
            expires_at_ms: 0,
        })
        .unwrap();
    credentials
        .bind(Some(&other_reference), &other.run.request, &other.run.id)
        .unwrap();
    *reply.lock() = (
        "200 OK",
        json!({"token":"subscription-marker-other-run"}).to_string(),
    );
    let step = json!({"step":"expect_env", "name":"OPENAI_CODEX_ACCESS_TOKEN", "value":"subscription-marker-other-run"});
    std::fs::write(
        protocol.path().join("scenario.jsonl"),
        format!("{step}\n{original}"),
    )
    .unwrap();
    run_request(
        &crate::acp::AcpClientManager::new(),
        &request(),
        &runtime,
        protocol.path().into(),
        Some((credentials, &f.owner, &other.run.id)),
        Arc::new(NoTools),
        |_| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(
        calls.lock().last().unwrap()["bearer"],
        "fb1_other-run-fixture"
    );
    // Expired/cancelled/quarantined leases are node refusals, never ambient fallback.
    let unavailable = crate::acp::EgoAcpConfig {
        executable: protocol.path().join("must-not-spawn"),
        ..runtime.clone()
    };
    for reason in ["expired", "cancelled", "quarantined"] {
        *reply.lock() = (
            "403 Forbidden",
            format!("{reason}: subscription-marker-refusal"),
        );
        let error = run_request(
            &crate::acp::AcpClientManager::new(),
            &request(),
            &unavailable,
            protocol.path().into(),
            Some((credentials, &f.owner, &run.run.id)),
            Arc::new(NoTools),
            |_| panic!("refused credentials must not bind"),
        )
        .await
        .unwrap_err();
        assert_eq!(error, "workflow subscription credential is unavailable");
    }
    let inspection = f
        .owner
        .store
        .neutral_inspection_view(&run.run.id, 0, 100)
        .unwrap()
        .to_string();
    for secret in [
        "subscription-marker",
        "fb1_factory-fixture-bearer",
        &reference,
    ] {
        assert!(
            !inspection.contains(secret),
            "retained inspection must redact credentials"
        );
    }
    let before = calls.lock().len();
    f.owner
        .neutral_command(
            &run.run.id,
            "cancel-fixture",
            f.owner
                .store
                .neutral_execution(&run.run.id)
                .unwrap()
                .sequence,
            NeutralExecutionCommand::Cancel,
        )
        .unwrap();
    let error = run_request(
        &crate::acp::AcpClientManager::new(),
        &request(),
        &unavailable,
        protocol.path().into(),
        Some((credentials, &f.owner, &run.run.id)),
        Arc::new(NoTools),
        |_| panic!("cancelled run must not bind"),
    )
    .await
    .unwrap_err();
    assert_eq!(error, "workflow credential launch requires a live run");
    assert_eq!(
        calls.lock().len(),
        before,
        "cancelled run must not resolve again"
    );
    // Cancellation refuses fresh launch even while an original effect is still
    // unsettled. Exercise full settlement separately through the native owner:
    // the node refuses GitHub credentials before any provider request is sent.
    let waiting = f.dispatch(&other).await;
    let approved = f.approve(&waiting);
    let terminal = f.dispatch(&approved).await;
    assert_ne!(
        terminal.status,
        crate::workflows::run::neutral_execution::NeutralStatus::Running
    );
    assert!(terminal.effects.values().all(|effect| effect.settled()));
    assert!(
        credentials
            .admit(Some(&other_reference), &other.run.request)
            .is_err(),
        "full terminal settlement releases registration"
    );
    assert_eq!(calls.lock().last().unwrap()["kind"], "github");
    let after_settlement = calls.lock().len();
    let restarted = FactoryCredentials::default();
    restarted.configure(socket).unwrap();
    assert_eq!(
        restarted.connection_env(&other.run.id).await.unwrap_err(),
        "workflow subscription credential is unavailable"
    );
    assert_eq!(
        calls.lock().len(),
        after_settlement,
        "restart cannot reconstruct a live registration"
    );
    node.abort();
    assert!(node.await.unwrap_err().is_cancelled());
}
