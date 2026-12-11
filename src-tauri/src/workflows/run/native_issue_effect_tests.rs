//! The issue write's freshness probe against the real provider gateway.
use super::native_git::NativeFailure;
use super::native_issue_effect::{IssueAction, publish_with};
use super::native_issue_tests::{api, approved, setup};
use super::native_test_support::Fixture;
use crate::github_pr_api::PrApi;
use crate::github_pr_api::test_support::GatewayApi;
use crate::provider_gateway::contracts::Origin;
use serde_json::{Value, json};

const ISSUE: &str = "/repos/octo-org/example/issues/1347";

// Catches: an approved comment posted on an edited issue because the
// freshness probe read the gateway cache instead of GitHub.
#[tokio::test]
async fn issue_probe_reads_an_edited_body_past_a_primed_cache_and_never_writes() {
    let f = Fixture::new();
    let (request, run, bound) = setup(
        &f,
        IssueAction::Comment {
            body: "Reason".into(),
        },
    );
    let run = approved(&f, &run).await;
    let key = &run.effects.values().next().unwrap().key;
    let mut server = mockito::Server::new_async().await;
    let state = crate::state::tests_support::make_test_app_state();
    let gateway = GatewayApi {
        state: &state,
        account: crate::github::github_com_account(&state),
        base: format!("{}/repos/octo-org/example", server.url()),
        origin: Origin::background("test.native_issue_effect"),
    };
    let write = server
        .mock("POST", format!("{ISSUE}/comments").as_str())
        .expect(0)
        .create_async()
        .await;
    let admitted = server
        .mock("GET", ISSUE)
        .with_body(api().issue.to_string())
        .create_async()
        .await;
    // The admission-time read leaves the admitted body in the cache.
    gateway
        .rest("GET", "issues/1347", Value::Null)
        .await
        .unwrap();
    admitted.remove_async().await;
    let mut edited = api().issue;
    edited["body"] = json!("New requirements");
    let current = server
        .mock("GET", ISSUE)
        .with_body(edited.to_string())
        .expect(1)
        .create_async()
        .await;

    let result = publish_with(&bound, key, &request, &gateway).await;

    assert!(
        matches!(result, Err(NativeFailure::Refused(_))),
        "{result:?}"
    );
    current.assert_async().await;
    write.assert_async().await;
}

// Catches a lost POST reply causing a second comment or permanent uncertainty.
// The real gateway sees the write fail; recovery reads service evidence only.
#[tokio::test]
async fn lost_comment_reply_recovers_after_store_reopen_without_another_post() {
    let f = Fixture::new();
    let (request, run, bound) = setup(
        &f,
        IssueAction::Comment {
            body: "Reason".into(),
        },
    );
    let run = approved(&f, &run).await;
    let key = &run.effects.values().next().unwrap().key;
    let mut server = mockito::Server::new_async().await;
    let state = crate::state::tests_support::make_test_app_state();
    let gateway = GatewayApi {
        state: &state,
        account: crate::github::github_com_account(&state),
        base: format!("{}/repos/octo-org/example", server.url()),
        origin: Origin::interactive("test.issue_recovery"),
    };
    let marked = format!("Reason\n\n<!-- tuic-effect:{} -->", key.digest);
    let current = server
        .mock("GET", ISSUE)
        .with_body(api().issue.to_string())
        .expect(1)
        .create_async()
        .await;
    let write = server
        .mock("POST", format!("{ISSUE}/comments").as_str())
        .match_body(mockito::Matcher::Json(json!({"body":marked})))
        .with_status(500)
        .with_body("reply lost after create")
        .expect(1)
        .create_async()
        .await;
    let read = server.mock("GET", format!("{ISSUE}/comments?per_page=100&page=1").as_str())
        .with_body(json!([{"id":91,"body":marked,"html_url":"https://github.com/octo-org/example/issues/1347#issuecomment-91"}]).to_string()).expect(2).create_async().await;
    assert!(matches!(
        publish_with(&bound, key, &request, &gateway).await,
        Err(NativeFailure::Uncertain(_))
    ));
    let mut reopened = bound.clone();
    reopened.store = super::RunStore::open_at(bound.store.database_path()).unwrap();
    for _ in 0..2 {
        let receipt = super::native_publication_recovery::recover_issue_comment(
            &reopened, key, &request, &gateway,
        )
        .await
        .unwrap();
        assert_eq!(receipt.provider["id"], 91);
        assert_eq!(receipt.provider["body"], marked);
        assert_eq!(receipt.effect, *key);
    }
    current.assert_async().await;
    write.assert_async().await;
    read.assert_async().await;
}
