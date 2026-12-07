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
