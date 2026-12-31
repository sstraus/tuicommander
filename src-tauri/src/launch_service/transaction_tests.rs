use super::*;
use crate::mcp_http::launch_transaction::http;
use axum::{Json, extract::State};
use std::net::SocketAddr;
#[cfg(unix)]
use tuic_ipc::paths::CanonicalPath as _;

const PARENT: &str = "550e8400-e29b-41d4-a716-446655440b01";
fn state() -> Arc<AppState> {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    crate::mcp_http::mcp_transport_session_agent::handle_agent_unified(
        &state,
        addr(),
        &json!({
            "action":"register", "tuic_session": PARENT, "name":"parent"
        }),
        Some("launch-tests"),
    );
    state.orchestrator_peers.insert(PARENT.into());
    state
}
fn addr() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}
fn request() -> Value {
    json!({"idempotency_key":"retry", "parent_session_id":PARENT,
        "name":"stable-child", "keep_open":true,
        "workspace":{"existing_path":std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()},
        "spawn":{"binary_path":"/bin/sh", "prompt":"perform task", "args":["-c", "exec cat", "{prompt}"]}})
}
#[cfg(unix)]
fn close(state: &Arc<AppState>, id: &str) {
    crate::mcp_http::mcp_transport_session_agent::handle_session(
        state,
        &json!({"action":"kill", "session_id":id}),
        None,
    );
}
#[cfg(unix)]
fn repo(root: &std::path::Path) -> PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        vec!["init"],
        vec!["config", "user.email", "test@test.com"],
        vec!["config", "user.name", "Test"],
        vec!["commit", "--allow-empty", "-m", "test fixture"],
    ] {
        crate::git_cli::git_cmd(&repo).args(args).run().unwrap();
    }
    repo
}

/// A repository setup script that stops until the test opens it, so a test can act while
/// a launch creates its worktree. The timeout is a hang bound, not a latency assertion.
#[cfg(unix)]
struct SetupGate {
    started: PathBuf,
    release: PathBuf,
}
#[cfg(unix)]
impl SetupGate {
    fn install(root: &std::path::Path) -> Self {
        let gate = Self {
            started: root.join("setup.started"),
            release: root.join("setup.release"),
        };
        assert!(
            tuic_ipc::process::background_command("mkfifo")
                .arg(&gate.release)
                .status()
                .unwrap()
                .success()
        );
        let defaults = crate::config::RepoDefaultsConfig {
            setup_script: format!(
                "printf started > '{}'; read release < '{}'",
                gate.started.display(),
                gate.release.display()
            ),
            ..Default::default()
        };
        crate::config::save_repo_defaults(crate::config::RepoDefaultsConfig::default(), defaults)
            .unwrap();
        gate
    }
    async fn reached(&self) {
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !self.started.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("setup did not reach its gate");
    }
    async fn open(self) {
        tokio::task::spawn_blocking(move || std::fs::write(self.release, b"release\n"))
            .await
            .unwrap()
            .unwrap();
    }
}

// Catches: retry after workspace checkpoint allocates another checkout or starts in the parent.
#[cfg(unix)]
#[tokio::test]
async fn launch_transaction_retries_after_worktree_checkpoint_without_fallback() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let repo = repo(root.path());
    let state = state();
    let mut request = request();
    request["workspace"] = json!({"repo_path":repo, "branch":"feat/launch-fixture"});
    assert!(
        execute_inner(&state, addr().into(), &request, Fault::AfterWorktree)
            .await
            .unwrap_err()
            .contains("injected")
    );
    assert!(state.session_maps.sessions.is_empty());
    let worktrees =
        tuic_git::worktree::get_worktree_paths(repo.to_string_lossy().into_owned()).unwrap();
    let selected = worktrees
        .values()
        .find(|workspace| workspace.branch == "feat/launch-fixture")
        .unwrap();
    let result = execute(&state, addr().into(), &request).await;
    assert!(result.get("error").is_none(), "{result}");
    assert_eq!(result["workspace_path"], selected.path);
    assert_ne!(result["workspace_path"], repo.to_string_lossy().as_ref());
    assert!(result["warm_artifacts"]["status"].is_string());
    assert_eq!(state.session_maps.sessions.len(), 1);
    close(&state, result["session_id"].as_str().unwrap());
}

// Catches: a child exists but the receipt checkpoint was lost, so retry spawns twice.
#[cfg(unix)]
#[tokio::test]
async fn launch_transaction_recovers_child_before_receipt_checkpoint() {
    let state = state();
    let request = request();
    assert!(
        execute_inner(&state, addr().into(), &request, Fault::AfterChild)
            .await
            .unwrap_err()
            .contains("injected")
    );
    let child = state
        .session_maps
        .sessions
        .iter()
        .next()
        .unwrap()
        .key()
        .clone();
    let result = execute(&state, addr().into(), &request).await;
    assert_eq!(result["session_id"], child);
    assert_eq!(result["status"], "prompt_delivered");
    assert_eq!(
        result["prompt_delivery"], "delivered",
        "the retained PTY brief receipt proves argv handoff"
    );
    assert_eq!(state.session_maps.sessions.len(), 1);
    close(&state, &child);
}

// Catches: delivery timeout is labelled ready/delivered, or retry types the initial prompt again.
#[cfg(unix)]
#[tokio::test]
async fn launch_transaction_delivery_failure_keeps_one_queued_prompt() {
    let state = state();
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let mut request = request();
    let binary = crate::test_support::fake_ssh_script(
        "launch-delivery-failure",
        "if [ \"$1\" = '--help' ]; then printf '%s\\n' '--no-alt-screen'; else read unused; fi",
        "if \"%1\"==\"--help\" (echo --no-alt-screen) else (set /p HOLD=)",
    );
    request["spawn"]["agent_type"] = json!("codex");
    request["spawn"]["binary_path"] = json!(binary);
    request["spawn"]["args"] = json!(["--profile", "fixture"]);
    let result = execute_inner(&state, addr().into(), &request, Fault::DuringDelivery)
        .await
        .unwrap();
    assert_eq!(result["status"], "blocked");
    assert_eq!(result["prompt_delivery"], "queued");
    assert_eq!(result["ready"], false);
    let child = result["session_id"].as_str().unwrap();
    let before = state.pending_injections.get(child).unwrap().len();
    let again = execute(&state, addr().into(), &request).await;
    assert_eq!(again["launch_id"], result["launch_id"]);
    assert_eq!(state.pending_injections.get(child).unwrap().len(), before);
    assert_eq!(before, 1);
    close(&state, child);
}

// Catches: a parentless run never arms the deferred initial-prompt watchdog.
#[cfg(unix)]
#[tokio::test]
async fn launch_transaction_owned_prompt_timeout_reports_blocked_without_requeue() {
    let state = state();
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let binary = crate::test_support::fake_ssh_script(
        "launch-owned-prompt-timeout",
        "if [ \"$1\" = '--help' ]; then printf '%s\\n' '--no-alt-screen'; else read unused; fi",
        "if \"%1\"==\"--help\" (echo --no-alt-screen) else (set /p HOLD=)",
    );
    let mut request = request();
    request["parent_session_id"] = json!("automation:watchdog-regression");
    request["spawn"]["agent_type"] = json!("codex");
    request["spawn"]["binary_path"] = json!(binary);
    request["spawn"]["args"] = json!(["--profile", "fixture"]);
    let first = execute_owned(&state, addr().into(), &request).await;
    assert_eq!(first["status"], "created", "{first}");
    assert_eq!(first["prompt_delivery"], "queued");
    let child = first["session_id"].as_str().unwrap();
    assert!(!state.session_maps.session_parent.contains_key(child));
    tokio::time::pause();
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(31)).await;
    tokio::task::yield_now().await;
    let after = execute_owned(&state, addr().into(), &request).await;
    let queued = state.pending_injections.get(child).unwrap().len();
    let children = state.session_maps.sessions.len();
    close(&state, child);
    assert_eq!(after["status"], "blocked", "{after}");
    assert_eq!(after["prompt_delivery"], "queued");
    assert_eq!(after["ready"], false);
    assert_eq!(
        after["reason"],
        "initial prompt delivery timed out; prompt remains queued"
    );
    assert_eq!(after["session_id"], first["session_id"]);
    assert_eq!(queued, 1);
    assert_eq!(children, 1);
}

// Catches: conflicting retry key silently changes model, name, hold policy or checkout.
#[cfg(unix)]
#[tokio::test]
async fn launch_transaction_conflicting_key_never_spawns_or_falls_back() {
    let state = state();
    let request = request();
    let first = execute(&state, addr().into(), &request).await;
    assert!(first.get("error").is_none(), "{first}");
    for field in ["name", "keep_open", "workspace", "spawn"] {
        let mut conflict = request.clone();
        conflict[field] = match field {
            "keep_open" => json!(false),
            "workspace" => json!({"existing_path":"/missing"}),
            "spawn" => json!({"prompt":"another task"}),
            _ => json!("different-child"),
        };
        let result = execute(&state, addr().into(), &conflict).await;
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("idempotency_conflict"),
            "{result}"
        );
    }
    assert_eq!(state.session_maps.sessions.len(), 1);
    close(&state, first["session_id"].as_str().unwrap());
}

// Catches: deterministic binary refusal falls back to a default agent/checkout on retry.
#[tokio::test]
async fn launch_transaction_deterministic_refusal_is_retained() {
    let state = state();
    let mut request = request();
    request["spawn"]["binary_path"] = json!("not-absolute");
    let first = execute(&state, addr().into(), &request).await;
    assert_eq!(first["status"], "blocked");
    assert!(first["reason"].as_str().unwrap().contains("absolute"));
    let again = execute(&state, addr().into(), &request).await;
    assert_eq!(first, again);
    assert!(state.session_maps.sessions.is_empty());
    let read = execute(
        &state,
        addr().into(),
        &json!({"launch_id":first["launch_id"]}),
    )
    .await;
    assert_eq!(read, first);
}

// Catches: journal restart drops key tombstones and creates a replacement child.
#[tokio::test]
async fn launch_transaction_interrupted_side_effect_blocks_without_retry() {
    let state = state();
    let request = request();
    for stage in ["worktree_started", "spawn_started"] {
        let mut request = request.clone();
        request["idempotency_key"] = json!(stage);
        let parsed = crate::mcp_http::launch_transaction::parse(request.clone()).unwrap();
        let key = hash(&serde_json::to_vec(&("peer", PARENT, stage)).unwrap());
        let record = Record {
            launch_id: uuid::Uuid::new_v4().to_string(),
            owner_scope: Some(PARENT.into()),
            pty_process_id: None,
            digest: hash(
                &serde_json::to_vec(&canonical(serde_json::to_value(parsed).unwrap())).unwrap(),
            ),
            session_id: uuid::Uuid::new_v4().to_string(),
            stage: stage.into(),
            workspace_path: None,
            child: None,
            prompt_handoff: false,
            reason: None,
            revision: 0,
            worker: None,
        };
        let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
        journal.reserve(&key, record.clone()).unwrap();
        drop(journal);
        let result = execute(&state, addr().into(), &request).await;
        assert_eq!(result["status"], "blocked");
        assert_eq!(result["session_id"], record.session_id);
        assert_eq!(result["launch_id"], record.launch_id);
        assert!(state.session_maps.sessions.is_empty());
    }
}

// Catches: overlapping public retries both gain creation authority and spawn children.
#[cfg(unix)]
#[tokio::test]
async fn launch_transaction_overlapping_requests_create_one_child() {
    let state = state();
    let request = request();
    let (first, second) = tokio::join!(
        execute(&state, addr().into(), &request),
        execute(&state, addr().into(), &request),
    );
    assert!(first.get("error").is_none(), "{first}");
    assert!(second.get("error").is_none(), "{second}");
    let child = first["session_id"].as_str().unwrap();
    let children = state.session_maps.sessions.len();
    let tasks = state.tasks.live_ids_for_session(child);
    close(&state, child);
    assert_eq!(first["launch_id"], second["launch_id"]);
    assert_eq!(first["session_id"], second["session_id"]);
    assert_eq!(first["child"]["task_id"], second["child"]["task_id"]);
    assert_eq!(children, 1, "only one public request may create a PTY");
    assert_eq!(tasks.len(), 1, "only one spawn may acquire a task handle");
}

// Catches: output or a generic idle shell is treated as native agent readiness.
#[cfg(unix)]
#[tokio::test]
async fn launch_transaction_output_alone_never_proves_ready() {
    let state = state();
    let result = execute(&state, addr().into(), &request()).await;
    assert_eq!(result["status"], "prompt_delivered");
    assert_eq!(result["ready"], false);
    close(&state, result["session_id"].as_str().unwrap());
}

// Catches: keyed retries deliver the task to two children, as unkeyed spawn retries do.
#[cfg(unix)]
#[tokio::test]
async fn launch_transaction_retry_measurement_reduces_two_children_to_one() {
    let state = state();
    let request = request();
    let mut legacy = request["spawn"].clone();
    legacy["action"] = json!("spawn");
    legacy["cwd"] = request["workspace"]["existing_path"].clone();
    let mut old_children = Vec::new();
    for _ in 0..2 {
        let result = crate::mcp_http::mcp_transport_session_agent::handle_agent_with_parent_cwd(
            &state,
            addr().into(),
            &legacy,
            Some("launch-tests"),
            None,
        );
        assert!(result.get("error").is_none(), "{result}");
        old_children.push(result["session_id"].as_str().unwrap().to_owned());
    }
    assert_eq!(state.session_maps.sessions.len(), 2);
    assert_ne!(old_children[0], old_children[1]);
    for child in old_children {
        close(&state, &child);
    }
    assert!(state.session_maps.sessions.is_empty());
    let first = execute(&state, addr().into(), &request).await;
    let again = execute(&state, addr().into(), &request).await;
    assert_eq!(first["session_id"], again["session_id"]);
    assert_eq!(state.session_maps.sessions.len(), 1);
    close(&state, first["session_id"].as_str().unwrap());
}

// Catches: recovery fabricates delivery when both the journal result and PTY brief receipt are absent.
#[cfg(unix)]
#[tokio::test]
async fn launch_transaction_missing_brief_receipt_stays_unknown() {
    let state = state();
    let request = request();
    assert!(
        execute_inner(&state, addr().into(), &request, Fault::AfterChild)
            .await
            .is_err()
    );
    let child = state
        .session_maps
        .sessions
        .iter()
        .next()
        .unwrap()
        .key()
        .clone();
    // Inject loss of the optional PTY receipt at the same pre-checkpoint boundary.
    state
        .session_maps
        .sessions
        .get(&child)
        .unwrap()
        .lock()
        .launch_receipt = None;
    let result = execute(&state, addr().into(), &request).await;
    assert_eq!(result["session_id"], child);
    assert_eq!(result["prompt_delivery"], "unknown");
    assert_eq!(result["status"], "created");
    assert_eq!(result["ready"], false);
    assert_eq!(state.session_maps.sessions.len(), 1);
    close(&state, &child);
}

/// Reports that the server dropped the request, which hyper does on a client disconnect.
#[cfg(unix)]
struct RequestDropped(std::sync::Arc<tokio::sync::Notify>);
#[cfg(unix)]
impl Drop for RequestDropped {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

// Catches: a client that stops waiting ends the launch after its worktree exists, and
// the identical retry only reports an uncertain worktree (#3817-96a8).
#[cfg(unix)]
#[tokio::test]
async fn launch_survives_a_client_that_disconnects_during_worktree_creation() {
    use tokio::io::AsyncWriteExt as _;
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let repo = repo(root.path());
    let gate = SetupGate::install(root.path());
    let state = state();
    let mut request = request();
    request["workspace"] = json!({"repo_path":repo, "branch":"feat/slow-launch"});

    let dropped = std::sync::Arc::new(tokio::sync::Notify::new());
    let signal = dropped.clone();
    let router =
        crate::mcp_http::build_router(state.clone(), false, true).layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let signal = signal.clone();
                async move {
                    let _dropped = RequestDropped(signal);
                    next.run(request).await
                }
            },
        ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let body = request.to_string();
    let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
    client
        .write_all(
            format!(
                "POST /agents/launch HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    // The order is: setup entered -> client gone -> request dropped by the server ->
    // setup released -> identical retry.
    gate.reached().await;
    drop(client);
    let request_dropped =
        tokio::time::timeout(std::time::Duration::from_secs(60), dropped.notified()).await;
    gate.open().await;
    request_dropped.expect("the server kept the request of a client that left");

    let retry = execute(&state, addr().into(), &request).await;
    let mut other = request.clone();
    other["idempotency_key"] = json!("another-launch");
    let other = execute(&state, addr().into(), &other).await;
    let children: Vec<String> = state
        .session_maps
        .sessions
        .iter()
        .map(|entry| entry.key().clone())
        .collect();
    for child in &children {
        close(&state, child);
    }
    server.abort();
    assert_eq!(retry["status"], "prompt_delivered", "{retry}");
    assert_eq!(children, [retry["session_id"].as_str().unwrap()]);
    let worktrees =
        tuic_git::worktree::get_worktree_paths(repo.to_string_lossy().into_owned()).unwrap();
    let created: Vec<_> = worktrees
        .values()
        .filter(|workspace| workspace.branch == "feat/slow-launch")
        .map(|workspace| workspace.path.as_str())
        .collect();
    assert_eq!(created, [retry["workspace_path"].as_str().unwrap()]);
    assert_eq!(
        other["status"], "blocked",
        "another launch took the worktree: {other}"
    );
}

// Catches: a parent that closes during worktree creation still gets a child, which can
// then hold a capability that the parent did not have.
#[cfg(unix)]
#[tokio::test]
async fn launch_starts_no_child_for_a_parent_that_closed_during_setup() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let repo = repo(root.path());
    let gate = SetupGate::install(root.path());
    let state = state();
    let mut request = request();
    request["workspace"] = json!({"repo_path":repo, "branch":"feat/orphan-launch"});
    let (launch_state, launch_request) = (state.clone(), request.clone());
    let launch =
        tokio::spawn(async move { execute(&launch_state, addr().into(), &launch_request).await });
    gate.reached().await;
    state.peer_agents.remove(PARENT);
    gate.open().await;
    let first = launch.await.unwrap();
    let retry = execute(&state, addr().into(), &request).await;
    let children = state.session_maps.sessions.len();
    for child in state
        .session_maps
        .sessions
        .iter()
        .map(|entry| entry.key().clone())
        .collect::<Vec<_>>()
    {
        close(&state, &child);
    }
    assert_eq!(children, 0, "{first}");
    assert_eq!(first["status"], "blocked");
    assert_eq!(
        first["reason"],
        "the parent closed during the launch; no child was started"
    );
    let worktrees =
        tuic_git::worktree::get_worktree_paths(repo.to_string_lossy().into_owned()).unwrap();
    assert!(
        worktrees
            .values()
            .any(|workspace| first["workspace_path"] == workspace.path),
        "the receipt must name the kept worktree: {first}"
    );
    assert_eq!(retry["reason"], first["reason"]);
}

// Catches: a worktree exists but its checkpoint was lost, so retry allocates/falls back.
#[cfg(unix)]
#[tokio::test]
async fn launch_transaction_partial_worktree_creation_never_retries_or_uses_parent() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let repo = repo(root.path());
    let state = state();
    let mut request = request();
    request["workspace"] = json!({"repo_path":repo, "branch":"feat/partial-launch-fixture"});
    assert!(
        execute_inner(&state, addr().into(), &request, Fault::AfterWorktreeEffect)
            .await
            .unwrap_err()
            .contains("injected")
    );
    let first_paths =
        tuic_git::worktree::get_worktree_paths(repo.to_string_lossy().into_owned()).unwrap();
    assert_eq!(
        first_paths
            .values()
            .filter(|entry| entry.branch == "feat/partial-launch-fixture")
            .count(),
        1
    );
    let result = execute(&state, addr().into(), &request).await;
    assert_eq!(result["status"], "blocked");
    assert!(
        result["reason"]
            .as_str()
            .unwrap()
            .contains("worktree_creation_uncertain")
    );
    assert!(state.session_maps.sessions.is_empty());
    assert_eq!(
        tuic_git::worktree::get_worktree_paths(repo.to_string_lossy().into_owned())
            .unwrap()
            .len(),
        first_paths.len()
    );
}

// Catches: HTTP starts another transaction or bypasses the shared refusal contract.
#[tokio::test]
async fn launch_transaction_http_and_mcp_read_the_same_durable_refusal() {
    let state = state();
    let mut request = request();
    request["spawn"]["binary_path"] = json!("not-absolute");
    let Json(first) = http(State(state.clone()), addr().into(), Json(request.clone())).await;
    request["action"] = json!("launch");
    let mcp = crate::mcp_http::mcp_transport::handle_mcp_tool_call_with_context(
        &state,
        addr().into(),
        "agent",
        &request,
        Some("launch-tests"),
        None,
    )
    .await;
    assert_eq!(first, mcp);
    assert_eq!(first["status"], "blocked");
    let Json(read) = http(
        State(state.clone()),
        addr().into(),
        Json(json!({"launch_id":first["launch_id"]})),
    )
    .await;
    assert_eq!(first, read);
    assert!(state.session_maps.sessions.is_empty());
}

// Catches: remote callers create a durable reservation before the localhost refusal.
#[tokio::test]
async fn launch_transaction_remote_refusal_has_no_side_effects() {
    let state = state();
    let result = execute(
        &state,
        "192.168.1.2:1"
            .parse::<std::net::SocketAddr>()
            .unwrap()
            .into(),
        &request(),
    )
    .await;
    assert!(result["error"].as_str().unwrap().contains("localhost"));
    assert_eq!(
        crate::db::open(&state.data_dir.join(crate::db::TUIC_DB))
            .unwrap()
            .query_row("SELECT count(*) FROM launches", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(state.session_maps.sessions.is_empty());
}

// Catches: automation and MCP child creation diverge on stable naming/keep-open, or automation retries spawn twice.
#[cfg(unix)]
#[tokio::test]
async fn automation_and_mcp_launch_share_name_hold_and_retry_policy() {
    use crate::automations::dispatcher::{DispatchEffects, LaunchRequest, native::NativeEffects};
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let repo = repo(root.path()).canonical_path().unwrap();
    let config = serde_json::from_value(json!({"launch_instructions":"", "agents":{"agy":{
        "run_configs":[{"name":"fixture-profile", "command":"/bin/sh", "args":["-c", "exec cat", "{prompt}"]}]
    }}})).unwrap();
    crate::config::save_agents_config(crate::config::AgentsConfig::default(), config).unwrap();
    let state = state();
    let effects = NativeEffects(state.clone());
    let automation = LaunchRequest {
        target: Default::default(),
        max_duration_secs: 3600,
        run_id: "same-run".into(),
        name: "fixture".into(),
        run_config: "fixture-profile".into(),
        workspace: repo.to_string_lossy().into_owned(),
        prompt: "perform task".into(),
    };
    let automated = effects.launch(automation.clone()).await.unwrap();
    let mut request = request();
    request["name"] = json!("Automation fixture (same-run)");
    request["workspace"] = json!({"existing_path":repo});
    request["spawn"] = json!({"agent_type":"fixture-profile", "prompt":"perform task"});
    request["action"] = json!("launch");
    let mcp = crate::mcp_http::mcp_transport::handle_mcp_tool_call_with_context(
        &state,
        addr().into(),
        "agent",
        &request,
        Some("launch-tests"),
        None,
    )
    .await;
    let child = mcp["session_id"].as_str().unwrap();
    let auto_name = state
        .session_maps
        .sessions
        .get(&automated.session_id)
        .unwrap()
        .lock()
        .display_name
        .clone();
    let mcp_name = state
        .session_maps
        .sessions
        .get(child)
        .unwrap()
        .lock()
        .display_name
        .clone();
    assert_eq!(auto_name, mcp_name);
    assert!(state.keep_open_sessions.contains(child));
    assert!(
        state.keep_open_sessions.contains(&automated.session_id),
        "automation must use the same explicit hold policy as MCP"
    );
    let retry = effects.launch(automation).await.unwrap();
    assert_eq!(automated.session_id, retry.session_id);
    assert_eq!(
        state.session_maps.sessions.len(),
        2,
        "one automation child and one separately keyed MCP child"
    );
    close(&state, &automated.session_id);
    close(&state, child);
}

// Catches: a child whose turn was refused (ego `state=error`) is reported as
// prompt_delivered, so its parent waits on a child that waits on it (#3013-b714).
#[cfg(unix)]
#[test]
fn launch_receipt_reports_a_refused_child_as_blocked_with_its_error() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let child = "launch-refused-child";
    let _bytes = crate::test_support::insert_recording_session(&state, child);
    crate::test_support::agent_session(&state, child, crate::pty::SHELL_IDLE);
    {
        let mut session = state.session_maps.session_states.get_mut(child).unwrap();
        session.agent_type = Some("ego".into());
        session.agent_error = true;
        session.last_error = Some("this model refuses the history".into());
    }
    let record: Record = serde_json::from_value(json!({
        "launch_id": "launch-refused", "digest": "d", "session_id": child,
        "stage": "created", "prompt_handoff": true, "revision": 1,
    }))
    .unwrap();
    let result = json!(receipt(&state, &record));
    assert_eq!(result["status"], "blocked", "{result}");
    assert_eq!(result["last_error"], "this model refuses the history");
    assert!(
        result["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("this model refuses the history")),
        "{result}"
    );
}

// Catches: application launch/stop still requires a transport JSON dispatcher or fake address.
#[cfg(unix)]
#[tokio::test]
async fn application_launch_records_and_stops_without_a_transport() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let request = Request {
        idempotency_key: "application-only".into(),
        parent_session_id: "application-test".into(),
        name: "application-child".into(),
        keep_open: true,
        workspace: Workspace::Existing(Existing {
            existing_path: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        }),
        spawn: json!({"binary_path":"/bin/sh", "prompt":"perform task",
            "args":["-c", "exec cat", "{prompt}"]}),
        spawn_request: crate::launch_service::spawn::SpawnRequest {
            binary_path: Some("/bin/sh".into()),
            args: Some(vec!["-c".into(), "exec cat".into(), "{prompt}".into()]),
            ..crate::launch_service::spawn::SpawnRequest::new(
                crate::launch_service::spawn::SpawnOrigin::Managed,
                "perform task".into(),
            )
        },
    };
    let launched = launch(&state, Authority::Internal, request, false)
        .await
        .unwrap();
    assert!(launched.live, "{launched:?}");
    let stored = read(&state, &launched.launch_id).await.unwrap().unwrap();
    assert_eq!(stored.session_id, launched.session_id);
    assert_eq!(stored.stage, "created");
    let stopped = super::super::managed::stop(&state, &launched.session_id);
    assert_eq!(stopped, Ok(()));
    assert!(
        !state
            .session_maps
            .sessions
            .contains_key(&launched.session_id)
    );
    let retained = read(&state, &launched.launch_id).await.unwrap().unwrap();
    assert_eq!(retained.launch_id, launched.launch_id);
    assert!(!retained.live);
    super::super::managed::close(&state, &launched.session_id).unwrap();
}

// Catches: launch A holds a global lock through setup, blocking worker B's
// receipt; also catches a duplicate A escaping keyed exclusion while A waits.
#[cfg(unix)]
#[tokio::test]
async fn gated_launch_allows_unrelated_receipts_and_excludes_duplicate_child() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let repository = repo(root.path());
    let repository = repository.to_string_lossy().into_owned();
    let agents = serde_json::from_value(json!({"launch_instructions":"", "agents":{"agy":{
        "run_configs":[{"name":"receipt-worker", "command":"/bin/sh", "args":["-c", "exec cat", "{prompt}"]}]
    }}})).unwrap();
    crate::config::save_agents_config(crate::config::AgentsConfig::default(), agents).unwrap();
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    launch_worker(
        &state,
        "receipt-b",
        WorkerRun {
            id: "run-b".into(),
            project: repository.clone(),
        },
        "receipt-worker",
        &repository,
        "worker-b",
        "perform task",
    )
    .await
    .unwrap();
    let before = worker_receipt(&state, "receipt-b", 100, false)
        .await
        .unwrap()
        .unwrap();
    super::super::managed::stop(&state, &before.session_id).unwrap();
    let key_b = launch_key(false, "workflow-worker", "receipt-b");
    let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
    let before = journal.by_key(&key_b).unwrap().unwrap();

    let gate = SetupGate::install(root.path());
    let input = Request {
        idempotency_key: "gated-a".into(),
        parent_session_id: "application-test".into(),
        name: "gated-child".into(),
        keep_open: true,
        workspace: Workspace::New(New {
            repo_path: repository,
            branch: "gated-a".into(),
            base_ref: None,
        }),
        spawn: json!({"binary_path":"/bin/sh", "prompt":"perform task",
            "args":["-c", "exec cat", "{prompt}"]}),
        spawn_request: crate::launch_service::spawn::SpawnRequest {
            binary_path: Some("/bin/sh".into()),
            args: Some(vec!["-c".into(), "exec cat".into(), "{prompt}".into()]),
            ..crate::launch_service::spawn::SpawnRequest::new(
                crate::launch_service::spawn::SpawnOrigin::Managed,
                "perform task".into(),
            )
        },
    };
    let first_state = Arc::clone(&state);
    let first_input = input.clone();
    let first =
        tokio::spawn(
            async move { launch(&first_state, Authority::Internal, first_input, false).await },
        );
    // The oracle below is ordered events: script entry -> B's receipt -> release ->
    // A's child.
    gate.reached().await;
    let second_state = Arc::clone(&state);
    let second =
        tokio::spawn(async move { launch(&second_state, Authority::Internal, input, false).await });
    tokio::task::yield_now().await;
    let receipt_before_release = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        let updated = worker_receipt(&state, "receipt-b", 100, true)
            .await?
            .ok_or("worker receipt disappeared")?;
        let after_write = journal.by_key(&key_b)?.ok_or("launch disappeared")?;
        worker_receipt(&state, "receipt-b", 100, true)
            .await?
            .ok_or("worker receipt disappeared")?;
        let after_read = journal.by_key(&key_b)?.ok_or("launch disappeared")?;
        let stored = read(&state, &before.launch_id).await?;
        Ok::<_, String>((updated, after_write, after_read, stored))
    })
    .await;
    // Always release the real setup process, including when the regression
    // causes the receipt hang bound to expire.
    gate.open().await;
    let first = first.await.unwrap().unwrap();
    let second = second.await.unwrap().unwrap();
    let children = state.session_maps.sessions.len();
    let tasks = state.tasks.live_ids_for_session(&first.session_id).len();
    super::super::managed::stop(&state, &first.session_id).unwrap();
    let (updated, after_write, after_read, stored) = receipt_before_release
        .expect("B's receipt waited for A's setup gate")
        .unwrap();
    assert_eq!(updated.session_id, before.session_id);
    assert_eq!(after_write.revision, before.revision + 1);
    assert_eq!(
        after_read.revision, after_write.revision,
        "unchanged receipts must not write"
    );
    assert!(stored.is_some());
    assert_eq!(first.session_id, second.session_id);
    assert_eq!(first.launch_id, second.launch_id);
    assert_eq!(children, 1, "duplicate A created a second child");
    assert_eq!(tasks, 1, "duplicate A created a second task");
}

// Catches: a launch checkpoint retries its stale JSON after a receipt wins the
// revision race, losing the worker's close evidence or failing the launch.
#[tokio::test]
async fn launch_checkpoint_preserves_a_concurrent_worker_receipt() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
    let key = launch_key(false, "workflow-worker", "checkpoint-race");
    let mut checkpoint = journal
        .reserve(
            &key,
            Record {
                launch_id: "checkpoint-race".into(),
                owner_scope: Some("workflow-worker".into()),
                pty_process_id: None,
                digest: "request-digest".into(),
                session_id: "not-started".into(),
                stage: "reserved".into(),
                workspace_path: None,
                child: None,
                prompt_handoff: false,
                reason: None,
                revision: 0,
                worker: Some(WorkerEvidence::new(WorkerRun {
                    id: "run-a".into(),
                    project: "/repo".into(),
                })),
            },
        )
        .unwrap();
    // The receipt derives absent inventory from the real AppState and commits
    // its close evidence through the same revision-checked production writer.
    let observed = worker_receipt(&state, "checkpoint-race", 100, true)
        .await
        .unwrap()
        .unwrap();
    assert!(observed.not_started);
    checkpoint.stage = "selected".into();
    journal.save(&key, &mut checkpoint).unwrap();
    let stored = journal.by_key(&key).unwrap().unwrap();
    assert_eq!(stored.stage, "selected");
    assert_eq!(stored.revision, 2);
    assert!(
        stored.worker.unwrap().closed,
        "checkpoint lost the receipt's close evidence"
    );
}

// Catches: the launch schema advertises spawn={work_item} without prompt, but
// the launch parser still demands spawn.prompt and refuses the reference-only launch.
#[test]
fn launch_accepts_reference_only_spawn_advertised_by_schema() {
    let mut request = request();
    request["spawn"] = json!({"binary_path":"/bin/sh",
        "work_item":{"source":"story","id":"3488-b7a6"},
        "engagement_note":"Focus on the launch boundary"});
    let parsed = crate::mcp_http::launch_transaction::parse(request).map(|parsed| {
        (
            parsed.spawn_request.prompt,
            serde_json::to_value(parsed.spawn_request.handoff).unwrap(),
        )
    });
    assert_eq!(
        parsed,
        Ok((
            "Work on the referenced item.".to_owned(),
            json!({"work_item":{"source":"story","id":"3488-b7a6"},
                "engagement_note":"Focus on the launch boundary"}),
        ))
    );
}

#[cfg(test)]
pub(crate) async fn execute(state: &Arc<AppState>, caller: Authority, args: &Value) -> Value {
    execute_inner(state, caller, args, Fault::None)
        .await
        .unwrap_or_else(|error| json!({"error": error}))
}

#[cfg(test)]
async fn execute_inner(
    state: &Arc<AppState>,
    caller: Authority,
    args: &Value,
    fault: Fault,
) -> Result<Value, String> {
    execute_scoped(state, caller, args, fault, true).await
}

/// Database-owned automation/workflow runs have an owner scope, not a fake peer.
/// Only in-process callers can use this entry; transport requests require a peer.
#[cfg(test)]
#[cfg_attr(windows, allow(dead_code))]
async fn execute_owned(state: &Arc<AppState>, caller: Authority, args: &Value) -> Value {
    execute_scoped(state, caller, args, Fault::None, false)
        .await
        .unwrap_or_else(|error| json!({"error":error}))
}

#[cfg(test)]
async fn execute_scoped(
    state: &Arc<AppState>,
    caller: Authority,
    args: &Value,
    fault: Fault,
    require_peer: bool,
) -> Result<Value, String> {
    if !caller.is_owner() {
        return Err(
            "Managed launch is restricted to localhost or authenticated connections".into(),
        );
    }
    if let Some(id) = args.get("launch_id") {
        let id = id.as_str().ok_or("launch_id must be a string")?;
        if args.as_object().is_none_or(|map| {
            map.keys()
                .any(|key| !matches!(key.as_str(), "launch_id" | "action"))
        }) {
            return Err("launch_id reads cannot include launch mutations".into());
        }
        return read(state, id)
            .await?
            .map(|receipt| json!(receipt))
            .ok_or_else(|| "Unknown launch_id".into());
    }
    let mut body = args.clone();
    if let Some(map) = body.as_object_mut() {
        map.remove("action");
    }
    let request = crate::mcp_http::launch_transaction::parse(body)?;
    execute_request(state, caller, request, fault, require_peer, None)
        .await
        .map(|receipt| json!(receipt))
}

// Catches: spawn/launch lose the reference until a report, story readers confuse it
// with a claim, an exit loses it, or a stale report falls back to the launch item.
#[cfg(unix)]
#[tokio::test]
async fn launch_work_item_projects_before_reports_and_report_replaces_it() {
    use crate::stories::{NewPlan, NewStory, StoryAction, StoryCommand, StoryOrigin, StoryStore};
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(root.path().join("config"));
    let project = repo(root.path());
    let project = project.to_str().unwrap();
    let state = state();
    std::fs::create_dir_all(crate::config::repository_file().parent().unwrap()).unwrap();
    std::fs::write(
        crate::config::repository_file(),
        serde_json::to_vec(&json!({
            "repos":{(project):{"workspaces":{"main":{"worktreePath":project}}}}
        }))
        .unwrap(),
    )
    .unwrap();
    let subdir = std::path::Path::new(project).join("src");
    std::fs::create_dir(&subdir).unwrap();
    let store = StoryStore::open().unwrap();
    let plan = store
        .create_plan(NewPlan {
            project: project.into(),
            title: "Work".into(),
            source: "plans/work.md".into(),
        })
        .unwrap();
    let story = store
        .create_story(NewStory {
            plan_id: plan.id.clone(),
            title: "Assigned work".into(),
            criteria: vec!["Done".into()],
            priority: 2,
            story_type: None,
            origin: StoryOrigin::Native,
            file_scope: vec![],
        })
        .unwrap();
    store
        .transition(&story.id, story.revision, StoryCommand::StartManual)
        .unwrap();
    let item = json!({"source":"story", "id":story.id});
    let bot = crate::bots::create_at(
        &crate::db::path(crate::db::TUIC_DB),
        serde_json::from_value(json!({
            "name":"Build Bot", "botType":"orchestrator", "harness":"ego",
            "runConfig":{"name":"bot", "command":"ego", "args":["acp"], "model":"model-a"},
            "repositoryScope":"all_registered_read_write", "notesFolder":"/notes",
            "triggersPaused":false, "contractVersion":"1"
        }))
        .unwrap(),
        1,
    )
    .unwrap();

    for mode in ["spawn", "launch", "ready"] {
        let worker_name = match mode {
            "spawn" => "direct-child",
            "launch" => "stable-child",
            _ => "ready-child",
        };
        let child = if mode == "launch" {
            let mut input = request();
            input["workspace"]["existing_path"] = json!(project);
            input["spawn"]["work_item"] = item.clone();
            let result = execute(&state, addr().into(), &input).await;
            assert!(result.get("error").is_none(), "{result}");
            result["session_id"].as_str().unwrap().to_owned()
        } else {
            let result = crate::mcp_http::mcp_transport_session_agent::handle_agent_unified(
                &state,
                addr(),
                &json!({"action":"spawn", "name":worker_name,
                    "binary_path":"/bin/sh", "args":["-c", "exec cat", "{prompt}"],
                    "cwd":project, "prompt":"Work", "work_item":item, "keep_open":true}),
                Some("launch-tests"),
            );
            assert!(result.get("error").is_none(), "{result}");
            result["session_id"].as_str().unwrap().to_owned()
        };
        // Contract membership and the configured agent are projection inputs,
        // independent of the shell process used for the launch boundary here.
        {
            let mut session = state.session_maps.session_states.get_mut(&child).unwrap();
            session.engagement_contract = Some(crate::bots::contracts::ContractBinding {
                bot_id: bot.id.clone(),
                bot_type: crate::bots::BotType::Orchestrator,
                version: "1".into(),
                worker: true,
            });
            session.seed_configured_agent(Some("codex".into()));
        }
        let workspace =
            serde_json::to_value(crate::bots::workspace::project(&state, bot.clone()).unwrap())
                .unwrap();
        assert_eq!(workspace["crew"][0]["workItem"], story.id, "{mode}");
        let attention = crate::bots::sidebar::rows_at(
            &crate::db::path(crate::db::TUIC_DB),
            &[],
            std::slice::from_ref(&bot),
            crate::bots::sidebar::workers(&state),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(attention).unwrap()[0]["children"][0]["reference"],
            item,
            "{mode}"
        );
        let read = || {
            serde_json::to_value(
                crate::stories::story_action_for_session(
                    &state,
                    project,
                    StoryAction::GetStory {
                        story_id: story.id.clone(),
                    },
                    None,
                )
                .unwrap(),
            )
            .unwrap()
        };
        let expected_workers = json!([{"tuicSession":child, "name":worker_name}]);
        assert_eq!(read()["value"]["workers"], expected_workers);
        // Catches: list/view projections lose a live worker launched inside a repo subdirectory.
        state.peer_agents.get_mut(&child).unwrap().project =
            Some(subdir.to_string_lossy().into_owned());
        for action in [
            json!({"action":"list_stories", "plan_id":plan.id}),
            json!({"action":"plan_view", "plan_id":plan.id}),
            json!({"action":"filtered_plan_view", "plan_id":plan.id, "filter":{}}),
            json!({"action":"project_story_view", "filter":{}}),
        ] {
            let wire = serde_json::to_value(
                crate::stories::story_action_for_session(
                    &state,
                    project,
                    serde_json::from_value(action.clone()).unwrap(),
                    None,
                )
                .unwrap(),
            )
            .unwrap();
            let stories = if action["action"] == "list_stories" {
                &wire["value"]
            } else {
                &wire["value"]["stories"]
            };
            assert_eq!(stories[0]["workers"], expected_workers, "{action}");
        }
        assert_eq!(read()["value"]["claimSession"], Value::Null);
        assert_eq!(read()["value"]["status"], "in_progress");
        assert!(
            state
                .agent_reports
                .view(
                    &state,
                    &child,
                    Some(&child),
                    state.session_maps.session_states.get(&child).as_deref()
                )
                .report
                .is_none()
        );
        // Initial prompt submission must not discard the spawn reference.
        crate::pty::record_submitted_line(&state, &child, "begin".into(), -1);
        assert_eq!(
            serde_json::to_value(state.agent_reports.work_item(&state, &child)).unwrap(),
            item
        );
        // Catches: progress with an omitted or unchanged reference erases the launch obligation.
        let progress = |reference: Value, report_state: &str| {
            state.push_agent_inbox(
                PARENT,
                crate::state::AgentMessage {
                    id: uuid::Uuid::new_v4().to_string(),
                    from_tuic_session: child.clone(),
                    from_name: "worker".into(),
                    content: "Progress".into(),
                    timestamp: 1,
                    delivered_via_channel: false,
                    report: Some(
                        serde_json::from_value(
                            json!({"state":report_state, "work_item":reference}),
                        )
                        .unwrap(),
                    ),
                },
            );
        };
        for reference in [Value::Null, item.clone()] {
            progress(reference, "progress");
            assert_eq!(
                serde_json::to_value(state.agent_reports.work_item(&state, &child)).unwrap(),
                item
            );
            crate::pty::record_submitted_line(&state, &child, "continue".into(), -1);
            assert_eq!(
                serde_json::to_value(state.agent_reports.work_item(&state, &child)).unwrap(),
                item
            );
            let identity = crate::agent_health::ChildReportIdentity::for_exit(&state, &child);
            assert_eq!(serde_json::to_value(identity.work_item).unwrap(), item);
            assert_eq!(read()["value"]["workers"], expected_workers);
        }
        if mode == "launch" {
            let replacement = json!({"source":"issue", "id":"I-2"});
            progress(replacement.clone(), "progress");
            assert_eq!(
                serde_json::to_value(state.agent_reports.work_item(&state, &child)).unwrap(),
                replacement
            );
            assert!(read()["value"].get("workers").is_none());
            crate::pty::record_submitted_line(&state, &child, "next task".into(), -1);
            assert_eq!(state.agent_reports.work_item(&state, &child), None);
            progress(Value::Null, "progress");
            assert_eq!(state.agent_reports.work_item(&state, &child), None);
        }
        if mode == "ready" {
            progress(Value::Null, "ready");
            assert_eq!(state.agent_reports.work_item(&state, &child), None);
            crate::pty::record_submitted_line(&state, &child, "after final".into(), -1);
            assert_eq!(state.agent_reports.work_item(&state, &child), None);
        }
        if mode == "spawn" {
            let identity = crate::agent_health::ChildReportIdentity::for_exit(&state, &child);
            crate::agent_health::report_exit(&state, &child, Some(1), &identity);
            let notice = state
                .agent_inbox
                .get(PARENT)
                .unwrap()
                .iter()
                .filter_map(|message| serde_json::from_str::<Value>(&message.content).ok())
                .find(|notice| notice["type"] == "child_report" && notice["session_id"] == child)
                .unwrap();
            assert_eq!(notice["work_item"], item);
        }
        close(&state, &child);
        // Catches: explicit teardown sends an exited notice without the open work item.
        let notice = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let notice = state.agent_inbox.get(PARENT).and_then(|inbox| {
                    inbox
                        .iter()
                        .filter_map(|message| serde_json::from_str::<Value>(&message.content).ok())
                        .find(|notice| notice["state"] == "exited" && notice["session_id"] == child)
                });
                if let Some(notice) = notice {
                    break notice;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("exit notice");
        assert_eq!(
            notice["work_item"],
            if mode == "spawn" {
                item.clone()
            } else {
                Value::Null
            }
        );
        assert_eq!(
            store.get_story(&story.id).unwrap().status,
            crate::stories::StoryStatus::InProgress
        );
        assert!(read()["value"].get("workers").is_none());
        // Closed worker state is retained for post-mortem views, not a live crew member.
        state.session_maps.session_states.remove(&child);
    }
}
