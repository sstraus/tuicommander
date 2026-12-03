//! Manual PR review start: binding selection, refusals and the head GitHub
//! reports at the moment of the request, on the real PR review template.
use super::neutral::NeutralStartRequest;
use super::neutral_execution::NeutralStatus;
use super::neutral_pr_review::{self as pr, PullRequestUrl};
use super::pr_review_workflow_tests::{Fixture, fixture};
use crate::workflows::neutral_api::refusal::{self, Refusal, classify};
use serde_json::json;

const URL: &str = "https://github.com/octo-org/example/pull/1347";

async fn request(f: &Fixture) -> Result<NeutralStartRequest, String> {
    let pull = pr::parse_url(URL)?;
    let binding = pr::select(
        pr::bindings(&f.workflows, &f.project, &pull.repository)?,
        &pull.repository,
        None,
    )?;
    pr::start_request(
        f.github.as_ref(),
        &f.workflows,
        &f.catalog,
        &f.handlers,
        &f.project,
        &binding,
        &pull,
    )
    .await
}

fn move_head(f: &Fixture, head: char) {
    f.github.state.lock().head = head.to_string().repeat(40);
}

// Catches: a manual review of an old head — the start reusing the head the
// poller retained (or a head the page had loaded) after a push GitHub already
// reports, so the review lands on a commit that is no longer the PR head.
#[tokio::test]
async fn a_manual_review_reviews_the_head_github_reports_at_the_request() {
    let f = fixture();
    f.poll(Some('a'));
    move_head(&f, 'b');
    let request = request(&f).await.unwrap();
    assert_eq!(request.inputs["head"], json!("b".repeat(40)));
    let run = f
        .owner
        .start_neutral(&f.workflows, &request, &f.catalog, &f.handlers)
        .unwrap();
    assert_eq!(
        f.drive(&run.id).await,
        NeutralStatus::Completed {
            outcome: "published".into()
        }
    );
    assert!(f.github.reviewed_heads().contains(&"b".repeat(40)));
}

// Catches: a second click on the same head starting a second run, which posts
// a second COMMENT review on that head; and a push reusing the old run.
#[tokio::test]
async fn the_same_head_keeps_the_request_identity_and_a_push_changes_it() {
    let f = fixture();
    f.poll(Some('a'));
    let first = request(&f).await.unwrap();
    assert_eq!(first, request(&f).await.unwrap());
    move_head(&f, 'c');
    let pushed = request(&f).await.unwrap();
    assert_ne!(first.request_id, pushed.request_id);
}

// Catches: a project without a PR review binding for the repository starting
// another workflow, or failing as a server fault instead of a refusal the UI
// can show.
#[test]
fn a_repository_without_a_binding_refuses_as_not_found() {
    let f = fixture();
    let error = pr::select(
        pr::bindings(&f.workflows, &f.project, "octo-org/other").unwrap(),
        "octo-org/other",
        None,
    )
    .unwrap_err();
    assert!(
        error.starts_with(refusal::PR_REVIEW_NOT_CONFIGURED),
        "{error}"
    );
    assert_eq!(classify(&error), Some(Refusal::NotFound));
    assert_eq!(
        pr::targets(&f.workflows, &f.project, "octo-org/other")
            .unwrap()
            .len(),
        0
    );
}

// Catches: guessing between two PR review workflows of one repository — the
// start picking the first binding instead of refusing with the choices.
#[test]
fn several_bindings_refuse_until_the_caller_names_one() {
    let f = fixture();
    let mut second = pr::bindings(&f.workflows, &f.project, "octo-org/example").unwrap()[0]
        .draft
        .clone();
    second.id = "second-review".into();
    f.workflows
        .save_neutral_trigger_binding(&f.project, 0, second, &f.catalog, &f.handlers)
        .unwrap();
    let candidates = || pr::bindings(&f.workflows, &f.project, "octo-org/example").unwrap();
    let error = pr::select(candidates(), "octo-org/example", None).unwrap_err();
    assert!(error.starts_with(refusal::PR_REVIEW_AMBIGUOUS), "{error}");
    assert!(error.contains("pr-review-binding") && error.contains("second-review"));
    assert_eq!(classify(&error), Some(Refusal::Conflict));
    let chosen = pr::select(candidates(), "octo-org/example", Some("second-review")).unwrap();
    assert_eq!(chosen.draft.id, "second-review");
    let listed = pr::targets(&f.workflows, &f.project, "octo-org/example").unwrap();
    assert_eq!(listed.len(), 2);
    assert!(
        listed
            .iter()
            .any(|t| t.binding_id == "second-review" && !t.enabled)
    );
}

// Catches: an issue URL, a non-https page or a malformed number starting a
// review of whatever pull request carries the parsed number.
#[test]
fn only_a_pull_request_url_names_a_pull_request() {
    assert_eq!(
        pr::parse_url("https://github.com/Octo-Org/Example/pull/1347/files?w=1").unwrap(),
        PullRequestUrl {
            host: "github.com".into(),
            repository: "octo-org/example".into(),
            number: 1347,
        }
    );
    for url in [
        "https://github.com/octo-org/example/issues/1347",
        "http://github.com/octo-org/example/pull/1347",
        "https://github.com/octo-org/example/pull/0",
        "https://github.com/octo-org/example/pull/x",
        "https://github.com/octo-org/pull/1347",
        "not a url",
    ] {
        let error = pr::parse_url(url).unwrap_err();
        assert_eq!(classify(&error), Some(Refusal::Invalid), "{url}: {error}");
    }
}

// Catches: absent or revoked provenance crossing the start gate, or an exact
// supported replay allocating a fresh run and posting a second review.
#[tokio::test]
async fn manual_review_start_provenance_preserves_exact_terminal_receipt() {
    use super::{NativeCaller, neutral_api::run_action};
    use crate::agent_capabilities::CapabilitySet;
    use crate::workflows::neutral_api::model::{NeutralAction, NeutralReply};
    use std::sync::Arc;

    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = project.path().canonicalize().unwrap();
    let f = super::pr_review_workflow_tests::manual_start_fixture(path.to_str().unwrap());
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    f.attach_native_provenance(&state);
    {
        let mut pr = f.github.state.lock();
        pr.head = "a".repeat(40);
        pr.base = "b".repeat(40);
    }
    let start = |request, caller: &str| {
        run_action(
            &state,
            &f.project,
            NeutralAction::Start { request },
            Some(NativeCaller::Agent(caller.into())),
        )
    };
    let request_id_prefix = "pr-review:";
    let runs = || {
        f.owner
            .store
            .neutral_runs_with_request_prefix(&f.project, request_id_prefix)
            .unwrap()
    };
    let first = request(&f).await.unwrap();
    assert_eq!(first.inputs["head"], json!("a".repeat(40)));
    assert_eq!(first.inputs["base"], json!("b".repeat(40)));
    assert!(
        matches!(start(first.clone(), "unbound"), Err(e) if e == "native caller has no backend capability binding")
    );
    assert_eq!(runs(), [] as [(String, String); 0]);
    assert_eq!(f.github.review_posts(), [] as [String; 0]);

    state
        .agent_capabilities
        .insert("managed".into(), CapabilitySet::default());
    let NeutralReply::Inspection(first_reply) = start(first, "managed").unwrap() else {
        panic!("expected inspection");
    };
    let id = first_reply["snapshot"]["run"]["id"].as_str().unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let changed = f.owner.neutral_effect_updates.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let snapshot = f.owner.store.neutral_execution(id).unwrap();
            if snapshot.status != NeutralStatus::Running {
                break snapshot;
            }
            changed.await;
        }
    })
    .await
    .expect("local review completes");
    assert_eq!(
        completed.status,
        NeutralStatus::Completed {
            outcome: "published".into()
        }
    );
    let terminal = f.owner.store.neutral_inspection_view(id, 0, 500).unwrap();
    let exact = request(&f).await.unwrap();
    let NeutralReply::Inspection(replay) = start(exact.clone(), "managed").unwrap() else {
        panic!("expected inspection");
    };
    assert_eq!(replay["snapshot"], terminal["snapshot"]);
    assert_eq!(replay["events"], terminal["events"]);
    state.agent_capabilities.remove("managed");
    assert!(matches!(start(exact, "managed"), Err(e) if e == "native caller binding revoked"));
    move_head(&f, 'c');
    assert!(
        matches!(start(request(&f).await.unwrap(), "unbound"), Err(e) if e == "native caller has no backend capability binding")
    );
    assert_eq!(runs().len(), 1);
    assert_eq!(f.github.review_posts(), ["a".repeat(40)]);
}

// Catches: the MCP adapter returns typed guidance only for a missing origin,
// but sends the legacy error when it resolves a live session with no binding.
#[cfg(unix)]
#[tokio::test]
async fn manual_review_start_provenance_types_resolved_mcp_without_capability() {
    use axum::{Json, Router, http::StatusCode, routing::any};
    use std::{net::SocketAddr, sync::Arc, time::Duration};

    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = project.path().canonicalize().unwrap();
    super::check::git_output(&path, &["init", "-q"]).unwrap();
    super::check::git_output(
        &path,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/octo-org/example.git",
        ],
    )
    .unwrap();
    let f = super::pr_review_workflow_tests::manual_start_fixture(path.to_str().unwrap());
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    state.config.write().mcp_capabilities.denied = Vec::new();
    f.attach_native_provenance(&state);
    {
        let mut pr = f.github.state.lock();
        pr.head = "a".repeat(40);
        pr.base = "b".repeat(40);
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    // Existing cfg(test) loopback switch, not an actual credential.
    *state.github.token.write() = Some(format!(
        "test-native-uncertain-loopback:{}",
        listener.local_addr().unwrap().port()
    ));
    let github = f.github.clone();
    let router = Router::new().route(
        "/repos/octo-org/example/pulls/1347",
        any(move |method: axum::http::Method| {
            let github = github.clone();
            async move {
                github
                    .handle(method.as_str(), "pulls/1347", serde_json::Value::Null)
                    .map(Json)
                    .map_err(|error| (StatusCode::BAD_REQUEST, error))
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await });

    const PEER: &str = "1e00f40d-bef1-43ed-834f-8ae115ddd736";
    crate::state::tests_support::insert_dummy_session(&state, "pr-review-pty");
    crate::state::tests_support::set_session_cwd(&state, "pr-review-pty", &f.project);
    state.bind_live_pty(PEER, "pr-review-pty");
    state
        .mcp
        .to_session
        .insert("pr-review-mcp".into(), PEER.into());
    crate::repo_watcher::start_watching(&f.project, &state).unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(10), crate::mcp_http::mcp_transport::handle_mcp_tool_call(
        &state,
        SocketAddr::from(([127, 0, 0, 1], 9876)),
        "workflow",
        &json!({"action":"neutral","input":{"action":"start_pr_review","pull_request":URL,"binding":"pr-review-binding"}}),
        Some("pr-review-mcp"),
    )).await;
    server.abort();
    assert_eq!(
        reply.expect("local MCP fixture completes"),
        json!({
            "error": "native caller has no backend capability binding. Ask the project owner to use Review with workflow in the PR details.",
            "code": "pr_review_caller_unbound",
            "effect": "not_started",
            "retryable": false,
        })
    );
    assert_eq!(
        f.owner
            .store
            .neutral_runs_with_request_prefix(&f.project, "pr-review:")
            .unwrap(),
        [] as [(String, String); 0]
    );
    assert_eq!(f.github.review_posts(), [] as [String; 0]);
}
