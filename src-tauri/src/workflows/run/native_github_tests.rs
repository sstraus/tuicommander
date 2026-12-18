//! Explicitly authorized private sandbox test, never part of unattended runs.
use super::check::git_output;
use super::native_github::{GitHubAction, GitHubReceipt, GitHubRequest};
use super::native_github_git::{Transfer, absent, transfer};
use super::native_test_support::Fixture;
use super::neutral_effects::{EffectObservation, EffectOutcome};
use super::neutral_execution::NeutralResult;
use crate::github_pr_api::{PrApi, RepoApi};
use crate::provider_gateway::contracts::Origin;
use futures_util::FutureExt;
use serde_json::Value;

async fn action(f: &Fixture, request: &GitHubRequest) -> Result<GitHubReceipt, String> {
    let run = f.start("publication.github", serde_json::to_value(request).unwrap());
    let waiting = f.dispatch(&run).await;
    let effect = waiting
        .effects
        .values()
        .next()
        .ok_or("publication effect absent")?;
    if effect.dispatched || effect.question.is_none() {
        return Err("publication bypassed exact approval".into());
    }
    let approved = f.approve(&waiting);
    let completed = f.dispatch(&approved).await;
    match &completed
        .effects
        .values()
        .next()
        .ok_or("publication effect absent")?
        .observation
    {
        Some(EffectObservation {
            stopped: true,
            outcome:
                EffectOutcome::Completed {
                    result: NeutralResult::Completed { outputs, .. },
                },
        }) => serde_json::from_value(outputs["receipt"].clone()).map_err(|e| e.to_string()),
        observation => Err(format!("publication did not complete: {observation:?}")),
    }
}

async fn cleanup(
    api: &RepoApi<'_>,
    path: &std::path::Path,
    remote: &str,
    branch: &str,
    commit: &str,
) -> Result<(), String> {
    let mut errors = Vec::new();
    let prs = api
        .rest(
            "GET",
            &format!("pulls?state=open&head={}:{branch}&per_page=100", api.owner),
            Value::Null,
        )
        .await;
    let prs = match prs {
        Ok(value) => value.as_array().cloned().unwrap_or_else(|| {
            errors.push("cleanup PR list missing".into());
            Vec::new()
        }),
        Err(error) => {
            errors.push(error);
            Vec::new()
        }
    };
    for pr in &prs {
        if pr["head"]["ref"] == branch
            && pr["head"]["sha"] == commit
            && let Some(number) = pr["number"].as_u64()
            && let Err(error) = api
                .rest(
                    "PATCH",
                    &format!("pulls/{number}"),
                    serde_json::json!({"state":"closed"}),
                )
                .await
        {
            errors.push(error);
        }
    }
    // Attempt branch cleanup even if PR closure failed; exact lease protects a
    // ref that somebody else changed after this test created it.
    match absent(path, remote, &api.token, branch) {
        Ok(true) => {}
        Ok(false) => {
            if let Err(error) = transfer(
                path,
                remote,
                &api.token,
                Transfer::Delete { branch, commit },
            ) {
                errors.push(error);
            }
        }
        Err(error) => errors.push(error),
    }
    if !absent(path, remote, &api.token, branch)? {
        errors.push("sandbox branch cleanup not observed".into());
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

// Catches publication without exact approvals, destination/artifact drift, and
// intent-only receipts by reading actual sandbox branch/PR/comment state.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires explicitly authorized private GitHub sandbox and command-only GH_TOKEN"]
async fn native_github_live_sandbox_publication() {
    let token = std::env::var("GH_TOKEN").expect("authorized command-only GH_TOKEN required");
    assert_ne!(token, "");
    let f = Fixture::new();
    *f.state.github.token.write() = Some(token);
    let path = f.context.workspace_path();
    let remote = "https://github.com/sstraus/tuic-e2e-sandbox.git";
    git_output(path, &["remote", "add", "origin", remote]).unwrap();
    let api = RepoApi::resolve(
        &f.state,
        &path.to_string_lossy(),
        Origin::interactive("test.native_github_live_sandbox_publication"),
    )
    .await
    .unwrap();
    assert_eq!(
        format!("{}/{}", api.owner, api.repo),
        "sstraus/tuic-e2e-sandbox"
    );
    // RepoApi::rest is for repository subresources and appends a slash.
    // The repository metadata endpoint itself requires the root without it.
    let request = crate::github::github_rest_request(
        &f.state.http_client,
        reqwest::Method::GET,
        &api.account.host,
        &format!("/repos/{}/{}", api.owner, api.repo),
        &api.token,
        crate::github::GITHUB_JSON,
    );
    let response = crate::github::send_rest_with_breaker(
        &f.state,
        &api.account,
        crate::provider_gateway::contracts::Origin::interactive("test"),
        request,
    )
    .await
    .unwrap();
    assert!(
        response.status().is_success(),
        "sandbox repository preflight refused"
    );
    let metadata: Value = response.json().await.unwrap();
    assert_eq!(metadata["private"], true);
    let base = metadata["default_branch"].as_str().unwrap();
    transfer(path, remote, &api.token, Transfer::Fetch(base)).unwrap();
    git_output(path, &["reset", "--hard", "FETCH_HEAD"]).unwrap();
    let branch = format!("wer-native-{}", uuid::Uuid::new_v4());
    let file = format!("{branch}.txt");
    std::fs::write(
        path.join(&file),
        "Authorized native workflow publication evidence\n",
    )
    .unwrap();
    git_output(path, &["add", "--", &file]).unwrap();
    let commit = tuic_git::git::git_commit_blocking(
        path.to_string_lossy().into_owned(),
        "test: verify native workflow publication".into(),
        Some(false),
    )
    .unwrap();
    let tree = git_output(path, &["rev-parse", "HEAD^{tree}"]).unwrap();
    let request = GitHubRequest {
        source_intent: None,
        account: api.account.id.clone(),
        repository: "sstraus/tuic-e2e-sandbox".into(),
        commit: commit.clone(),
        tree,
        action: GitHubAction::PushBranch {
            pr: None,
            branch: branch.clone(),
        },
    };
    let scenario = async {
        if !absent(path, remote, &api.token, &branch)? {
            return Err("unique sandbox branch unexpectedly exists".into());
        }
        action(&f, &request).await?;
        let mut next = request.clone();
        next.action = GitHubAction::OpenPr {
            branch: branch.clone(),
            base: base.into(),
            title: format!("Native workflow evidence {branch}"),
            body: "Authorized isolated workflow test; closed and cleaned by the test.".into(),
        };
        let opened = action(&f, &next).await?;
        let number = opened.number.ok_or("PR number absent")?;
        let url = opened.url.ok_or("PR URL absent")?;
        println!("NATIVE_GITHUB_PR_NUMBER={number} NATIVE_GITHUB_PR_URL={url}");
        next.action = GitHubAction::Comment {
            number,
            body: format!("Native exact approved publication receipt for {commit}"),
        };
        let comment = action(&f, &next).await?;
        if comment.number.is_none() || comment.url.is_none() {
            return Err("comment provider evidence absent".into());
        }
        next.action = GitHubAction::ClosePr { number };
        action(&f, &next).await?;
        next.action = GitHubAction::DeleteBranch {
            branch: branch.clone(),
        };
        action(&f, &next).await?;
        Ok::<_, String>((number, url))
    };
    let result = std::panic::AssertUnwindSafe(scenario).catch_unwind().await;
    let cleanup_result = cleanup(&api, path, remote, &branch, &commit).await;
    assert!(
        cleanup_result.is_ok(),
        "sandbox cleanup failed: {cleanup_result:?}"
    );
    match result {
        Ok(Ok((number, url))) => {
            println!("NATIVE_GITHUB_CLEANED_PR={number} URL={url} BRANCH={branch} COMMIT={commit}")
        }
        Ok(Err(error)) => panic!("native sandbox publication failed after cleanup: {error}"),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// Catches: a user-level `url.<ssh>.insteadOf https://<host>/` rewrite (a common
/// setup, present in Boss's global Git config for github.com) makes every native
/// GitHub branch push, delete and ls-remote refuse before any network action, so
/// publication works only under the isolated empty test Git configuration.
/// Offline: the remote is the closed loopback discard port.
#[test]
fn github_transfer_is_not_refused_by_a_user_level_url_rewrite() {
    const CHILD: &str = "TUIC_TEST_GITHUB_GLOBAL_CONFIG";
    let Some(root) = std::env::var_os(CHILD) else {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let inherited = std::env::var_os("GIT_CONFIG_GLOBAL");
        let read_global = || {
            tuic_ipc::process::background_command("git")
                .args(["config", "--global", "--list"])
                .output()
                .unwrap()
        };
        let before = read_global();
        let output = tuic_ipc::process::background_command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "workflows::run::native_github_tests::github_transfer_is_not_refused_by_a_user_level_url_rewrite",
                "--nocapture",
            ])
            .env(CHILD, root.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        drop(root);
        // Catches a deleted fixture config leaking into a later raw Git command.
        assert_eq!(std::env::var_os("GIT_CONFIG_GLOBAL"), inherited);
        let after = read_global();
        assert_eq!(after.status, before.status);
        assert!(after.stdout == before.stdout && after.stderr == before.stderr);
        return;
    };
    let root = std::path::PathBuf::from(root);
    // The test constructor replaces inherited Git config with a process-owned
    // file. Configure that child's file instead of changing the parent's env.
    let configured = tuic_ipc::process::background_command("git")
        .args([
            "config",
            "--global",
            "url.git@127.0.0.1:.insteadOf",
            "https://127.0.0.1:9/",
        ])
        .output()
        .unwrap();
    assert!(configured.status.success());
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let init = tuic_ipc::process::background_command("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(init.success());
    let error = transfer(
        &repo,
        "https://127.0.0.1:9/owner/repo.git",
        "not-a-token",
        Transfer::Inspect("main"),
    )
    .expect_err("nothing listens on the loopback discard port");
    assert_ne!(
        error, "Git URL rewrite configuration refuses native publication",
        "a user-level URL rewrite must not disable native publication"
    );
}

// Catches a created PR being marked uncertain because GitHub represents its
// empty body as null. No provider response fixture or live success is claimed.
#[test]
fn github_empty_pr_body_null_readback_is_accepted() {
    for body in [Value::Null, serde_json::json!("")] {
        let observed =
            serde_json::json!({"state":"open","base":{"ref":"main"},"title":"Draft","body":body});
        super::native_github::verify_open_pr(&observed, "main", "Draft", "").unwrap();
        assert!(
            super::native_github::verify_open_pr(&observed, "main", "Draft", "required text")
                .is_err()
        );
    }
    let observed = serde_json::json!({"state":"open","base":{"ref":"main"},"title":"Draft","body":"different"});
    assert!(super::native_github::verify_open_pr(&observed, "main", "Draft", "").is_err());
}

// Catches HTTPS being redirected to SSH or a different host despite token scoping.
#[test]
fn github_literal_remote_overrides_host_rewrites_for_fetch_and_push() {
    use super::native_github_git::publication_git;
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = root.path();
    git_output(path, &["init", "-q"]).unwrap();
    let remote = "https://github.com/owner/repo.git";
    for (key, value) in [
        ("url.git@github.com:.insteadOf", "https://github.com/"),
        ("url.ssh://elsewhere/.pushInsteadOf", "https://github.com/"),
        ("remote.publication.url", remote),
    ] {
        git_output(path, &["config", key, value]).unwrap();
    }
    for args in [
        vec!["remote", "get-url", "publication"],
        vec!["remote", "get-url", "--push", "publication"],
    ] {
        let output = publication_git(path, remote, "not-a-token")
            .args(args)
            .run_raw()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), remote);
    }
    git_output(path, &["config", "url.ssh://elsewhere/.insteadOf", remote]).unwrap();
    assert_eq!(
        transfer(path, remote, "not-a-token", Transfer::Inspect("main")).unwrap_err(),
        "Competing exact Git URL rewrite refuses native publication"
    );
}

// Catches a local gateway refusal being persisted as an uncertain write.
#[tokio::test]
async fn native_publication_persists_pre_http_shed_as_definite_failure() {
    use super::neutral_execution::NeutralStatus;
    use axum::{Json, Router, routing::any};
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let f = Fixture::new();
    let path = f.context.workspace_path();
    let (commit, tree) = super::check::staged_artifact(path).unwrap();
    git_output(
        path,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/fixture/shed.git",
        ],
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    *f.state.github.token.write() = Some(format!(
        "test-native-shed-loopback:{}",
        listener.local_addr().unwrap().port()
    ));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    let reset = (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 60)
        .to_string();
    let router = Router::new().fallback(any(
        move |method: axum::http::Method, uri: axum::http::Uri| {
            let record = Arc::clone(&record);
            let reset = reset.clone();
            let sha = commit.clone();
            async move {
                record
                    .lock()
                    .unwrap()
                    .push((method.to_string(), uri.path().to_owned()));
                (
                    [
                        ("x-ratelimit-limit", "100".to_owned()),
                        ("x-ratelimit-remaining", "10".to_owned()),
                        ("x-ratelimit-reset", reset),
                    ],
                    Json(json!({"head":{"sha":sha,"repo":{"full_name":"fixture/shed"}}})),
                )
            }
        },
    ));
    let run = f.start(
        "publication.github",
        json!(GitHubRequest {
            account: crate::github::github_com_account(&f.state).id,
            repository: "fixture/shed".into(),
            commit: git_output(path, &["rev-parse", "HEAD"]).unwrap(),
            tree,
            source_intent: None,
            action: GitHubAction::ClosePr { number: 9 },
        }),
    );
    let test = async {
        let waiting = f.dispatch(&run).await;
        let key = waiting
            .effects
            .values()
            .next()
            .expect("native approval")
            .key
            .clone();
        assert!(!waiting.effect(&key).unwrap().dispatched);
        let approved = f.approve(&waiting);
        f.dispatch(&approved).await;
        let recorded = f.owner.store.neutral_execution(&run.run.id).unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![("GET".into(), "/repos/fixture/shed/pulls/9".into())],
            "the prerequisite read reached HTTP but the write did not"
        );
        let observed = recorded
            .effect(&key)
            .unwrap()
            .observation
            .as_ref()
            .expect("durable effect observation");
        let EffectObservation {
            stopped: true,
            outcome:
                EffectOutcome::Completed {
                    result: NeutralResult::Failed { diagnostic },
                },
        } = observed
        else {
            panic!("expected stopped and definitively failed effect: {observed:?}");
        };
        let payload: Value = serde_json::from_str(
            diagnostic
                .strip_prefix("rate-limit:")
                .expect("gateway diagnostic"),
        )
        .unwrap();
        assert_eq!(payload["kind"], "shed");
        assert!(payload["message"].as_str().unwrap().contains("Tight"));
        let now = super::store::now_ms();
        assert!(now < recorded.deadline_ms);
        assert!(
            matches!(recorded.status, NeutralStatus::Failed { .. }),
            "workflow did not fail before its deadline: {:?}",
            recorded.status
        );
    };
    tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(10), test) => result.expect("native publication fixture timed out"),
        result = axum::serve(listener, router) => panic!("loopback fixture stopped: {result:?}"),
    }
}

// Catches a sent ClosePr write (lost reply, failed read-back) recorded as a
// definite refusal, or repeated on redispatch.
#[derive(Clone, Copy, Debug)]
enum ClosePrFailure {
    LostPatchReply,
    ReadBackNotFound,
}

#[tokio::test]
async fn close_pr_lost_patch_reply_stays_uncertain_without_repeating_patch() {
    exercise_close_pr_uncertainty(ClosePrFailure::LostPatchReply).await;
}

#[tokio::test]
async fn close_pr_failed_readback_stays_uncertain_without_repeating_patch() {
    exercise_close_pr_uncertainty(ClosePrFailure::ReadBackNotFound).await;
}

async fn exercise_close_pr_uncertainty(failure: ClosePrFailure) {
    use super::neutral_runtime::NeutralHost;
    use axum::{
        Json, Router,
        body::Body,
        http::{Method, StatusCode, Uri},
        response::IntoResponse,
        routing::any,
    };
    use serde_json::json;
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    let f = Fixture::new();
    let path = f.context.workspace_path();
    let (commit, tree) = super::check::staged_artifact(path).unwrap();
    git_output(
        path,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/fixture/uncertainty.git",
        ],
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    // Use a separate loopback marker: these PATCHes must stay Interactive.
    *f.state.github.token.write() = Some(format!(
        "test-native-uncertain-loopback:{}",
        listener.local_addr().unwrap().port()
    ));
    let seen = Arc::new(Mutex::new((Vec::new(), false)));
    let router = Router::new().fallback(any({
        let seen = Arc::clone(&seen);
        let sha = commit.clone();
        move |method: Method, uri: Uri, body: bytes::Bytes| {
            let seen = Arc::clone(&seen);
            let sha = sha.clone();
            async move {
                assert_eq!(uri.path(), "/repos/fixture/uncertainty/pulls/9");
                let mut record = seen.lock().unwrap();
                record.0.push(method.clone());
                if method == Method::PATCH {
                    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({"state":"closed"}));
                    record.1 = true; // Commit the simulated provider mutation before replying.
                    return match failure {
                        ClosePrFailure::LostPatchReply => {
                            let chunks = [Ok(bytes::Bytes::from_static(b"{")), Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "fixture cut PATCH response"))];
                            (StatusCode::OK, Body::from_stream(futures_util::stream::iter(chunks))).into_response()
                        }
                        ClosePrFailure::ReadBackNotFound => Json(json!({"state":"closed"})).into_response(),
                    };
                }
                assert_eq!(method, Method::GET);
                if record.1 {
                    return (StatusCode::NOT_FOUND, Json(json!({"message":"fixture read-back unavailable"}))).into_response();
                }
                Json(json!({"state":"open","head":{"sha":sha,"repo":{"full_name":"fixture/uncertainty"}}})).into_response()
            }
        }
    }));
    let run = f.start(
        "publication.github",
        json!(GitHubRequest {
            account: crate::github::github_com_account(&f.state).id,
            repository: "fixture/uncertainty".into(),
            commit,
            tree,
            source_intent: None,
            action: GitHubAction::ClosePr { number: 9 },
        }),
    );
    let test = async {
        let waiting = f.dispatch(&run).await;
        let effect = waiting.effects.values().next().expect("native approval");
        assert!(!effect.dispatched && effect.question.is_some());
        let key = effect.key.clone();
        f.dispatch(&f.approve(&waiting)).await;
        let recorded = f.owner.store.neutral_execution(&run.run.id).unwrap();
        let effect = recorded.effect(&key).unwrap();
        let observation = effect.observation.as_ref().expect("persisted observation");
        let EffectObservation {
            stopped: true,
            outcome: EffectOutcome::Uncertain { diagnostic },
        } = observation
        else {
            panic!("expected persisted uncertainty after PATCH: {observation:?}");
        };
        match failure {
            ClosePrFailure::LostPatchReply => assert_ne!(diagnostic, ""),
            ClosePrFailure::ReadBackNotFound => assert!(
                diagnostic.contains("fixture read-back unavailable"),
                "{diagnostic}"
            ),
        }
        let expected = match failure {
            ClosePrFailure::LostPatchReply => vec![Method::GET, Method::PATCH],
            ClosePrFailure::ReadBackNotFound => vec![Method::GET, Method::PATCH, Method::GET],
        };
        assert_eq!(*seen.lock().unwrap(), (expected.clone(), true));
        f.dispatch(&recorded).await;
        let reconciled = f.host.reconcile(effect.clone()).await.unwrap_err();
        assert!(reconciled.contains("no operation repeated"), "{reconciled}");
        let again = f.owner.store.neutral_execution(&run.run.id).unwrap();
        assert_eq!(
            again.effect(&key).unwrap().observation.as_ref(),
            Some(observation)
        );
        assert_eq!(*seen.lock().unwrap(), (expected, true));
    };
    tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(10), test) => result.expect("ClosePr fixture timed out"),
        result = axum::serve(listener, router) => panic!("loopback fixture stopped: {result:?}"),
    }
}
