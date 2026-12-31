//! The GitHub review operations against the real provider gateway: the PR read
//! that decides between a write and `stale` must reach GitHub, not the cache.
use super::neutral_effects::{EffectObservation, EffectOutcome, NeutralEffect};
use super::neutral_execution::{NeutralResult, NeutralStatus};
use super::neutral_github_review::{self as github, Operation};
use super::pr_review_workflow_tests::current_fixture;
use crate::github_pr_api::PrApi;
use crate::github_pr_api::test_support::GatewayApi;
use crate::provider_gateway::contracts::Origin;
use serde_json::{Value, json};

const REPO: &str = "octo-org/example";
const PR: &str = "/repos/octo-org/example/pulls/1347";

/// The snapshot and review effects of one run that published on head `a`.
async fn effects() -> (NeutralEffect, NeutralEffect) {
    let f = current_fixture();
    let run = f.poll(Some('a'))[0].run_id.clone().unwrap();
    assert_eq!(
        f.drive(&run).await,
        NeutralStatus::Completed {
            outcome: "published".into()
        }
    );
    let effects: Vec<_> = f
        .owner
        .store
        .neutral_execution(&run)
        .unwrap()
        .effects
        .into_values()
        .collect();
    let find = |op| {
        let id = github::descriptor(op).id;
        effects
            .iter()
            .find(|e| e.invocation.descriptor.id == id)
            .cloned()
            .unwrap()
    };
    (find(Operation::Snapshot), find(Operation::Review))
}

fn pr(effect: &NeutralEffect, head: &str) -> String {
    json!({
        "number": 1347, "state": "open", "title": "Found a bug", "body": "Fix it",
        "head": {"sha": head}, "base": {"sha": effect.invocation.inputs["base"]},
    })
    .to_string()
}

fn outcome(observation: &EffectObservation) -> &str {
    match &observation.outcome {
        EffectOutcome::Completed {
            result: NeutralResult::Completed { outcome, .. },
        } => outcome,
        other => panic!("expected a completed outcome: {other:?}"),
    }
}

/// Prime the gateway cache with the PR on `head`, then move GitHub to `moved`.
async fn primed_then_moved(
    server: &mut mockito::Server,
    api: &GatewayApi<'_>,
    effect: &NeutralEffect,
    moved: &str,
) -> mockito::Mock {
    let old = server
        .mock("GET", PR)
        .with_body(pr(
            effect,
            effect.invocation.inputs["head"].as_str().unwrap(),
        ))
        .expect(1)
        .create_async()
        .await;
    // The start path's own read fills the cache with the captured head.
    api.rest("GET", "pulls/1347", Value::Null).await.unwrap();
    old.assert_async().await;
    old.remove_async().await;
    server
        .mock("GET", PR)
        .with_body(pr(effect, moved))
        .expect(1)
        .create_async()
        .await
}

fn api<'a>(state: &'a crate::AppState, server: &mockito::Server) -> GatewayApi<'a> {
    GatewayApi {
        state,
        account: crate::github::github_com_account(state),
        base: format!("{}/repos/{REPO}", server.url()),
        origin: Origin::background("test.neutral_github_review"),
    }
}

// Catches: the stale-head guard reading a cached PR snapshot and posting a
// review on a head that moved after the snapshot.
#[tokio::test]
async fn review_probe_reads_a_moved_head_past_a_primed_cache_and_never_posts() {
    let (_, review) = effects().await;
    let mut server = mockito::Server::new_async().await;
    let state = crate::state::tests_support::make_test_app_state();
    let api = api(&state, &server);
    let post = server
        .mock("POST", format!("{PR}/reviews").as_str())
        .expect(0)
        .create_async()
        .await;
    let moved = primed_then_moved(&mut server, &api, &review, &"b".repeat(40)).await;

    let observation = github::execute(&api, REPO, &review, &|| Ok(()))
        .await
        .unwrap();

    assert_eq!(outcome(&observation), "stale");
    moved.assert_async().await;
    post.assert_async().await;
}

// Catches: a run admitted on a new head whose snapshot read gets the cached
// old head, so it ends superseded and the new head is never reviewed.
#[tokio::test]
async fn snapshot_reads_the_admitted_head_past_a_primed_cache_of_the_old_head() {
    let (snapshot, _) = effects().await;
    let mut server = mockito::Server::new_async().await;
    let state = crate::state::tests_support::make_test_app_state();
    let api = api(&state, &server);
    let head = snapshot.invocation.inputs["head"]
        .as_str()
        .unwrap()
        .to_owned();
    // The cache holds an older head; GitHub already shows the admitted one.
    let old = server
        .mock("GET", PR)
        .with_body(pr(&snapshot, &"0".repeat(40)))
        .create_async()
        .await;
    api.rest("GET", "pulls/1347", Value::Null).await.unwrap();
    old.remove_async().await;
    let current = server
        .mock("GET", PR)
        .with_body(pr(&snapshot, &head))
        .expect(1)
        .create_async()
        .await;
    let compare = server
        .mock("GET", mockito::Matcher::Regex(r"/compare/".into()))
        .with_body(r#"{"files":[]}"#)
        .create_async()
        .await;

    let observation = github::execute(&api, REPO, &snapshot, &|| Ok(()))
        .await
        .unwrap();

    assert_eq!(outcome(&observation), "ok");
    current.assert_async().await;
    compare.assert_async().await;
}

/// The review effect against a GitHub that shows the captured head and
/// answers the review POST with `status` and `body`.
async fn post_answered(status: usize, body: &str) -> Result<EffectObservation, String> {
    let (_, review) = effects().await;
    let mut server = mockito::Server::new_async().await;
    let state = crate::state::tests_support::make_test_app_state();
    let api = api(&state, &server);
    let head = review.invocation.inputs["head"]
        .as_str()
        .unwrap()
        .to_owned();
    server
        .mock("GET", PR)
        .with_body(pr(&review, &head))
        .create_async()
        .await;
    let post = server
        .mock("POST", format!("{PR}/reviews").as_str())
        .with_status(status)
        .with_body(body)
        .expect(1)
        .create_async()
        .await;
    let observed = github::execute(&api, REPO, &review, &|| Ok(())).await;
    post.assert_async().await;
    observed
}

fn failed(observation: &EffectObservation) -> &str {
    assert!(observation.stopped, "a definite refusal stops the effect");
    match &observation.outcome {
        EffectOutcome::Completed {
            result: NeutralResult::Failed { diagnostic },
        } => diagnostic,
        other => panic!("expected a definite failure: {other:?}"),
    }
}

// Catches: a definite provider refusal (validation 422, permission 403)
// classified as an uncertain mutation that leaves the run running.
#[tokio::test]
async fn review_post_refused_with_4xx_is_a_definite_failure_with_the_reason() {
    let observation = Box::pin(post_answered(
        422,
        r#"{"message":"Unprocessable Entity","errors":["Review Can not request changes on your own pull request"]}"#,
    ))
    .await
    .unwrap();
    let diagnostic = failed(&observation);
    assert!(diagnostic.contains("422"), "{diagnostic}");
    assert!(diagnostic.contains("own pull request"), "{diagnostic}");

    let observation = Box::pin(post_answered(
        403,
        r#"{"message":"Resource not accessible by integration"}"#,
    ))
    .await
    .unwrap();
    assert!(failed(&observation).contains("403"));
}

// Catches: a server error after the POST was sent taken as proof that no
// review exists, so reconciliation is skipped and a review may be duplicated.
#[tokio::test]
async fn review_post_answered_with_5xx_stays_uncertain() {
    let observed = Box::pin(post_answered(502, r#"{"message":"Bad Gateway"}"#)).await;
    assert!(observed.is_err(), "{observed:?}");
}

// Catches: a refused review POST leaving the run at the publish node until its
// deadline instead of ending it.
#[tokio::test]
async fn a_refused_review_ends_the_run_promptly() {
    let f = current_fixture();
    f.github.state.lock().review_refusal = Some(crate::github::http_error_message(
        reqwest::StatusCode::UNPROCESSABLE_ENTITY,
        br#"{"message":"Unprocessable Entity","errors":["Review Can not request changes on your own pull request"]}"#,
    ));
    let run = f.poll(Some('a'))[0].run_id.clone().unwrap();
    // The outer hang bound: the pre-fix run never ends on its own.
    let status = tokio::time::timeout(std::time::Duration::from_secs(60), f.drive(&run))
        .await
        .expect("the run reaches a terminal state");
    assert!(
        matches!(&status, NeutralStatus::Failed { diagnostic } if diagnostic.contains("own pull request")),
        "{status:?}"
    );
    assert_eq!(f.github.reviewed_heads(), Vec::<String>::new());
}

// Replay recorded Actions nodes. The additional response OID/app fields and
// CircleCI StatusContext are offline contract fixtures, not live captures.
mod check_gate {
    use super::*;
    use futures_util::future::lazy;
    use std::{
        collections::{BTreeMap, VecDeque},
        sync::Mutex,
    };

    const HEAD: &str = "6c5ad57264cc153ae583ed774d3f36b69992812f";
    const MOVED: &str = "0b60f44e817a3239f9fcc021e618b5af2e360108";
    const ACTIONS: &str = "GHA and Python";
    const CIRCLE: &str = "ci/circleci: tests";
    const NODES: &str = "/data/repository/object/statusCheckRollup/contexts/nodes";

    struct Replay {
        heads: Mutex<VecDeque<&'static str>>,
        pages: Mutex<VecDeque<Option<Result<Value, String>>>>,
    }

    impl PrApi for Replay {
        async fn graphql(&self, query: &str, variables: Value) -> Result<Value, String> {
            assert!(query.contains("object(oid:$oid)"));
            assert_eq!(variables["owner"], "curl");
            assert_eq!(variables["name"], "curl");
            assert_eq!(variables["oid"], HEAD);
            let reply = self
                .pages
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected page");
            match reply {
                Some(result) => result,
                None => std::future::pending().await,
            }
        }

        async fn rest(&self, method: &str, endpoint: &str, _: Value) -> Result<Value, String> {
            panic!(
                "gate must use only the uncached PR probe and GraphQL rollup: {method} {endpoint}"
            );
        }

        fn read_current(
            &self,
            endpoint: &str,
        ) -> impl Future<Output = Result<Value, String>> + Send {
            lazy(move |_| {
                assert_eq!(endpoint, "pulls/23347");
                let head = self
                    .heads
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("unexpected probe");
                Ok(json!({"state":"open", "head":{"sha":head}}))
            })
        }
    }

    fn actions(name: &str) -> Value {
        let pages: Vec<Value> = serde_json::from_str(include_str!(
            "../../../fixtures/github-ci/rollup-curl-23347.json"
        ))
        .unwrap();
        let mut node = pages[0]
            .pointer(NODES)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["name"] == name)
            .unwrap()
            .clone();
        node["checkSuite"] = json!({"app":{"slug":"github-actions"}});
        node
    }

    fn circle(state: &str) -> Value {
        json!({"__typename":"StatusContext", "context": CIRCLE, "state":state,
            "targetUrl":"https://circleci.com/gh/curl/curl/42?utm_source=github"})
    }

    fn page(head: &str, nodes: Vec<Value>) -> Value {
        json!({"data":{"repository":{"object":{"oid":head,"statusCheckRollup":{
            "contexts":{"nodes":nodes,"pageInfo":{"hasNextPage":false,"endCursor":null}}
        }}}}})
    }

    async fn gate() -> NeutralEffect {
        let (mut effect, _) = effects().await;
        effect.invocation.descriptor = github::descriptor(Operation::CheckGate);
        effect.invocation.inputs = [
            ("repository".into(), json!("curl/curl")),
            ("number".into(), json!(23347)),
            ("head".into(), json!(HEAD)),
            (
                "required_checks".into(),
                json!([
                    {"provider":"github_actions", "name": ACTIONS},
                    {"provider":"circleci", "name": CIRCLE},
                ]),
            ),
        ]
        .into();
        effect.preparation = github::prepare(&effect.invocation).unwrap();
        assert!(!effect.preparation.mutation);
        effect
    }

    async fn run(
        effect: &NeutralEffect,
        heads: &[&'static str],
        pages: Vec<Option<Result<Value, String>>>,
    ) -> (String, Value) {
        let api = Replay {
            heads: Mutex::new(heads.iter().copied().collect()),
            pages: Mutex::new(pages.into()),
        };
        let observed = github::execute(&api, "curl/curl", effect, &|| Ok(()))
            .await
            .unwrap();
        assert!(api.heads.into_inner().unwrap().is_empty());
        assert!(api.pages.into_inner().unwrap().is_empty());
        // Check the serialized observation used by the run effect ledger.
        let retained: EffectObservation =
            serde_json::from_value(serde_json::to_value(observed).unwrap()).unwrap();
        let EffectOutcome::Completed {
            result: NeutralResult::Completed { outcome, outputs },
        } = retained.outcome
        else {
            panic!("gate returned no retained evidence")
        };
        assert_eq!(outputs["evidence"]["head"], HEAD);
        (outcome, outputs["evidence"].clone())
    }

    // Catches pending observations taking the fix branch, failed checks being
    // ignored, and a pending-only graph running past its ten-poll bound.
    #[tokio::test]
    async fn ci_wait_pending_then_passed_or_failed_routes_the_bound_fix() {
        let effect = gate().await;
        let (pending, _) = run(
            &effect,
            &[HEAD, HEAD],
            vec![Some(Ok(page(
                HEAD,
                vec![actions(ACTIONS), circle("PENDING")],
            )))],
        )
        .await;
        let (passed, _) = run(
            &effect,
            &[HEAD, HEAD],
            vec![Some(Ok(page(
                HEAD,
                vec![actions(ACTIONS), circle("SUCCESS")],
            )))],
        )
        .await;
        let (failed, _) = run(
            &effect,
            &[HEAD, HEAD],
            vec![Some(Ok(page(
                HEAD,
                vec![actions(ACTIONS), circle("FAILURE")],
            )))],
        )
        .await;
        assert_eq!(
            (&*pending, &*passed, &*failed),
            ("pending", "passed", "failed")
        );
        for (observations, expected, fix_count) in [
            (vec![pending.clone(), passed], "passed", 0),
            (vec![pending.clone(), failed], "fix_started", 1),
            (vec![pending; 10], "timeout", 0),
        ] {
            use super::super::neutral_execution::{
                NeutralExecutionCommand as Command, NeutralStatus,
            };
            use super::super::neutral_execution_tests::{fixture_with_limits, step};
            use crate::workflows::catalog::{DescriptorId, ObjectSchema};
            use crate::workflows::data_binding::DataSource;
            let template = crate::workflows::neutral_api::templates::templates()
                .unwrap()
                .into_iter()
                .find(|t| t.key == "github-ci-wait")
                .unwrap();
            let (_dir, owner, mut execution, _) = fixture_with_limits(
                super::super::neutral::NeutralLimits {
                    max_activations: 100,
                    max_concurrency: 1,
                    max_duration_ms: 600000,
                    effect_quotas: Default::default(),
                },
                false,
                |definition, catalog, _| {
                    let original_inputs = definition.inputs.clone();
                    *definition = template.definition;
                    definition.inputs = original_inputs;
                    for bindings in definition.input_bindings.values_mut() {
                        for (name, source) in bindings {
                            *source = DataSource::Constant {
                                value: effect.invocation.inputs[name].clone(),
                            };
                        }
                    }
                    catalog
                        .register(effect.invocation.descriptor.clone())
                        .unwrap();
                    let mut fix = effect.invocation.descriptor.clone();
                    fix.id = DescriptorId {
                        namespace: "project".into(),
                        name: "ci.fix".into(),
                        version: 1,
                    };
                    fix.inputs.fields.remove("required_checks");
                    fix.outputs = ObjectSchema::default();
                    fix.outcomes = ["ok".into()].into();
                    catalog.register(fix).unwrap();
                },
            );
            let mut at = execution.deadline_ms - 600000;
            let mut polls = 0;
            let mut fixes = 0;
            for ordinal in 0..100 {
                if execution.status != NeutralStatus::Running {
                    break;
                }
                if let Some(attempt) = execution.attempt.as_ref().filter(|a| a.result.is_none()) {
                    let (outcome, outputs) = if execution.node == "fix" {
                        fixes += 1;
                        ("ok".into(), BTreeMap::new())
                    } else {
                        let outcome = observations[polls].clone();
                        polls += 1;
                        (outcome, [("evidence".into(), json!({}))].into())
                    };
                    execution = owner
                        .neutral_command_at(
                            &execution.run.id,
                            &format!("complete-{ordinal}"),
                            execution.sequence,
                            Command::Complete {
                                fence: attempt.fence.clone(),
                                outcome,
                                outputs,
                            },
                            at,
                        )
                        .unwrap();
                } else {
                    at = execution.wait_due_ms.unwrap_or(at);
                    execution = step(&owner, &execution, &format!("step-{ordinal}"), at);
                }
            }
            assert_eq!(
                execution.status,
                NeutralStatus::Completed {
                    outcome: expected.into()
                }
            );
            assert_eq!(polls, observations.len());
            assert_eq!(fixes, fix_count);
        }
    }

    #[tokio::test]
    async fn check_gate_requires_both_exact_provider_names_and_successes() {
        let mut effect = gate().await;
        let good = actions(ACTIONS);
        let mut failed = actions("checksrc");
        failed["name"] = json!(ACTIONS); // fault: current attempt failed
        let mut queued = good.clone();
        queued["status"] = json!("QUEUED");
        queued["conclusion"] = Value::Null;
        let mut wrong_app = good.clone();
        wrong_app["checkSuite"]["app"]["slug"] = json!("third-party");
        for (nodes, expected, statuses) in [
            (
                vec![good.clone(), circle("SUCCESS")],
                "passed",
                ["success", "success"],
            ),
            (
                vec![good.clone(), circle("PENDING")],
                "pending",
                ["success", "queued"],
            ),
            (
                vec![good.clone(), circle("FAILURE")],
                "failed",
                ["success", "failed"],
            ),
            (
                vec![failed, circle("SUCCESS")],
                "failed",
                ["failed", "success"],
            ),
            (
                vec![good.clone(), queued, circle("SUCCESS")],
                "blocked",
                ["ambiguous", "success"],
            ),
            (
                vec![wrong_app, circle("SUCCESS")],
                "blocked",
                ["unknown", "success"],
            ),
            (
                vec![good, actions("proselint")],
                "pending",
                ["success", "missing"],
            ),
        ] {
            let (outcome, evidence) =
                run(&effect, &[HEAD, HEAD], vec![Some(Ok(page(HEAD, nodes)))]).await;
            assert_eq!(outcome, expected);
            assert_eq!(evidence["observed_head"], HEAD);
            assert_eq!(evidence["checks"][0]["status"], statuses[0]);
            assert_eq!(evidence["checks"][1]["status"], statuses[1]);
            if expected == "passed" {
                assert_eq!(
                    evidence["checks"][1]["link"],
                    "https://circleci.com/gh/curl/curl/42"
                );
            }
        }
        effect
            .invocation
            .inputs
            .insert("required_checks".into(), json!([]));
        assert!(github::prepare(&effect.invocation).is_err());
    }

    #[tokio::test]
    async fn check_gate_rejects_a_moved_pr_and_wrong_commit_successes() {
        let effect = gate().await;
        let (outcome, evidence) = run(&effect, &[MOVED], vec![]).await;
        assert_eq!(outcome, "stale");
        assert_eq!(evidence["observed_head"], MOVED);
        let nodes = vec![actions(ACTIONS), circle("SUCCESS")];
        let (outcome, evidence) = run(
            &effect,
            &[HEAD, MOVED],
            vec![Some(Ok(page(HEAD, nodes.clone())))],
        )
        .await;
        assert_eq!(outcome, "stale");
        assert_eq!(evidence["observed_head"], MOVED);
        assert_eq!(evidence["checks"], json!([]));
        let (outcome, _) = run(&effect, &[HEAD], vec![Some(Ok(page(MOVED, nodes)))]).await;
        assert_eq!(outcome, "unavailable");
    }

    #[tokio::test]
    async fn check_gate_never_uses_a_partial_or_timed_out_rollup() {
        let effect = gate().await;
        let mut first = page(HEAD, vec![actions(ACTIONS), circle("SUCCESS")]);
        first["data"]["repository"]["object"]["statusCheckRollup"]["contexts"]["pageInfo"] =
            json!({"hasNextPage":true,"endCursor":"another-page"});
        for (reply, expected) in [
            (Some(Err("provider down".into())), "unavailable"),
            (None, "timeout"),
        ] {
            tokio::time::pause();
            let (outcome, evidence) =
                run(&effect, &[HEAD], vec![Some(Ok(first.clone())), reply]).await;
            tokio::time::resume();
            assert_eq!(outcome, expected);
            assert_eq!(evidence["checks"], json!([]));
        }
    }
}
