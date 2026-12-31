//! Read-only project facts over the same Git and GitHub adapters as the views.
use crate::AppState;
use crate::github_pr_api::{PrApi, RepoApi};
use crate::provider_gateway::contracts::Origin;
use serde_json::{Value, json};
use std::path::Path;

pub(super) async fn handle(state: &AppState, action: super::mcp_repo_action::RepoAction) -> Value {
    use super::mcp_repo_action::RepoAction;
    let path = match &action {
        RepoAction::GithubIssues { path }
        | RepoAction::PullRequests { path }
        | RepoAction::PullRequest { path, .. }
        | RepoAction::PullRequestReviews { path, .. }
        | RepoAction::Commit { path, .. } => path,
        _ => return json!({"error": "Not a project fact action"}),
    };
    let path = match project_path(path) {
        Ok(path) => path,
        Err(error) => return json!({"error": error}),
    };
    let result = async {
        match action {
            RepoAction::GithubIssues { .. } => issues(state, path).await,
            RepoAction::PullRequests { .. } => pull_requests(state, path).await,
            RepoAction::PullRequest { number, .. } => pull_request(state, &path, number).await,
            RepoAction::PullRequestReviews {
                number,
                review_id,
                page,
                ..
            } => reviews(state, &path, number, review_id, page).await,
            RepoAction::Commit {
                git_ref,
                include_diff,
                ..
            } => tokio::task::spawn_blocking(move || {
                commit(&path, &git_ref, include_diff.unwrap_or(false))
            })
            .await
            .map_err(|error| error.to_string())?,
            _ => unreachable!("fact action checked above"),
        }
    }
    .await;
    result.unwrap_or_else(|error| json!({"error": error}))
}

fn project_path(path: &str) -> Result<String, String> {
    super::mcp_transport_catalogue::validate_mcp_repo_path(path)
        .map_err(|error| error.to_string())?;
    crate::bots::registered_project(path)
        .map(|path| path.to_string_lossy().into_owned())
        .ok_or_else(|| "Project facts require a registered repository path; use repo list".into())
}

async fn issues(state: &AppState, path: String) -> Result<Value, String> {
    let mut results =
        crate::github::get_all_issues_impl(std::slice::from_ref(&path), "all", state).await?;
    results
        .remove(&path)
        .ok_or_else(|| "GitHub issue enumeration is unavailable for this project".to_owned())
        .and_then(|issues| super::mcp_work_item::untrusted(issues, "GitHub issues"))
}

async fn pull_requests(state: &AppState, path: String) -> Result<Value, String> {
    let mut results =
        crate::github::get_all_pr_statuses_impl(std::slice::from_ref(&path), false, state).await?;
    results
        .remove(&path)
        .ok_or_else(|| "GitHub pull request enumeration is unavailable for this project".to_owned())
        .and_then(|pull_requests| {
            super::mcp_work_item::untrusted(pull_requests, "GitHub pull requests")
        })
}

fn select_fields(value: &Value, fields: &[&str]) -> Value {
    Value::Object(
        fields
            .iter()
            .filter_map(|field| {
                value
                    .get(*field)
                    .map(|value| ((*field).to_owned(), value.clone()))
            })
            .collect(),
    )
}

fn review_evidence(value: &Value) -> Value {
    let mut result = select_fields(
        value,
        &[
            "id",
            "html_url",
            "state",
            "body",
            "commit_id",
            "submitted_at",
        ],
    );
    result["user"] = select_fields(&value["user"], &["login"]);
    result
}

async fn pull_request(state: &AppState, path: &str, number: i64) -> Result<Value, String> {
    if number <= 0 {
        return Err("number must be positive".into());
    }
    let api = RepoApi::resolve(state, path, Origin::interactive("mcp.repo.pull_request")).await?;
    let result = api
        .rest("GET", &format!("pulls/{number}"), Value::Null)
        .await?;
    let mut evidence = select_fields(
        &result,
        &[
            "number",
            "title",
            "html_url",
            "state",
            "merged",
            "merged_at",
            "closed_at",
            "draft",
        ],
    );
    evidence["user"] = select_fields(&result["user"], &["login"]);
    for side in ["head", "base"] {
        evidence[side] = select_fields(&result[side], &["sha", "ref"]);
        evidence[side]["repo"] = select_fields(&result[side]["repo"], &["full_name"]);
    }
    super::mcp_work_item::untrusted(evidence, "GitHub pull request")
}

async fn reviews(
    state: &AppState,
    path: &str,
    number: i64,
    review_id: Option<u64>,
    page: Option<u32>,
) -> Result<Value, String> {
    let page = page.unwrap_or(1);
    if number <= 0 || page == 0 || review_id == Some(0) {
        return Err("number, review_id and page must be positive".into());
    }
    let api = RepoApi::resolve(
        state,
        path,
        Origin::interactive("mcp.repo.pull_request_reviews"),
    )
    .await?;
    let endpoint = match review_id {
        Some(id) => format!("pulls/{number}/reviews/{id}"),
        None => format!("pulls/{number}/reviews?per_page=100&page={page}"),
    };
    let result = api.rest("GET", &endpoint, Value::Null).await?;
    if review_id.is_some() {
        return super::mcp_work_item::untrusted(review_evidence(&result), "GitHub review");
    }
    let rows = result
        .as_array()
        .ok_or("GitHub reviews response is not an array")?;
    let evidence: Vec<_> = rows.iter().map(review_evidence).collect();
    let mut result = super::mcp_work_item::untrusted(evidence, "GitHub reviews")?;
    result["next_page"] = json!(if rows.len() == 100 {
        page.checked_add(1)
    } else {
        None
    });
    Ok(result)
}

/// Resolve once, then read the subject and optional patch from that exact object.
/// No fetch, checkout, external diff or text conversion is needed for evidence.
fn commit(path: &str, reference: &str, include_diff: bool) -> Result<Value, String> {
    if reference.is_empty() || reference.starts_with('-') || reference.contains('\0') {
        return Err("reference must name a local Git commit or branch".into());
    }
    let repo = Path::new(path);
    let revision = format!("{reference}^{{commit}}");
    let commit = crate::git_cli::git_cmd(repo)
        .args(["rev-parse", "--verify", "--end-of-options", &revision])
        .run()
        .map_err(|error| error.to_string())?
        .stdout
        .trim()
        .to_owned();
    let subject = crate::git_cli::git_cmd(repo)
        .args(["show", "--no-patch", "--format=%s", &commit, "--"])
        .run()
        .map_err(|error| error.to_string())?
        .stdout
        .trim_end()
        .to_owned();
    let mut result = json!({"reference": reference, "commit": commit, "subject": subject});
    if include_diff {
        let mut diff = crate::git_cli::git_cmd(repo)
            .args([
                "show",
                "--format=",
                "--diff-merges=first-parent",
                "--no-ext-diff",
                "--no-textconv",
                &commit,
                "--",
            ])
            .run()
            .map_err(|error| error.to_string())?
            .stdout;
        const DIFF_LIMIT_BYTES: usize = 32 * 1024;
        const TRUNCATION_MARKER: &str = "\n[diff truncated]\n";
        let truncated = diff.len() > DIFF_LIMIT_BYTES;
        if truncated {
            let mut end = DIFF_LIMIT_BYTES - TRUNCATION_MARKER.len();
            while !diff.is_char_boundary(end) {
                end -= 1;
            }
            diff.truncate(end);
            diff.push_str(TRUNCATION_MARKER);
        }
        result["diff"] = json!(diff);
        result["diff_truncated"] = json!(truncated);
        result["diff_limit_bytes"] = json!(DIFF_LIMIT_BYTES);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Inputs: an ordinary clean two-parent merge, metadata-only read, and a
    // patch above 32 KiB with multibyte text. Catches empty merge patches and
    // unbounded or invalid UTF-8 output at the MCP response seam.
    #[test]
    fn commit_patch_uses_first_parent_and_marks_bounded_utf8_output() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let repo = root.path();
        let git = |args: &[&str]| crate::git_cli::git_cmd(repo).args(args).run().unwrap();
        git(&["init", "--object-format=sha1", "-b", "main"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "commit.gpgsign", "false"]);
        git(&["config", "core.abbrev", "7"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["config", "diff.noprefix", "false"]);
        std::fs::write(repo.join("base.txt"), "base\n").unwrap();
        git(&["add", "base.txt"]);
        git(&["commit", "-m", "base"]);
        git(&["checkout", "-b", "side"]);
        std::fs::write(repo.join("side.txt"), "side\n").unwrap();
        git(&["add", "side.txt"]);
        git(&["commit", "-m", "side"]);
        git(&["checkout", "main"]);
        git(&["merge", "--no-ff", "side", "-m", "merge"]);

        let path = repo.to_str().unwrap();
        let result = commit(path, "HEAD", true).unwrap();
        assert_eq!(
            select_fields(&result, &["diff", "diff_truncated", "diff_limit_bytes"]),
            json!({
                "diff": "diff --git a/side.txt b/side.txt\nnew file mode 100644\nindex 0000000..2299c37\n--- /dev/null\n+++ b/side.txt\n@@ -0,0 +1 @@\n+side\n",
                "diff_truncated": false,
                "diff_limit_bytes": 32768,
            })
        );
        assert_eq!(commit(path, "HEAD", false).unwrap().get("diff"), None);

        std::fs::write(repo.join("big.txt"), format!("{}\n", "λ".repeat(20000))).unwrap();
        git(&["add", "big.txt"]);
        git(&["commit", "-m", "large patch"]);
        let result = commit(path, "HEAD", true).unwrap();
        let diff = result["diff"].as_str().unwrap();
        assert_eq!(
            json!({
                "truncated": result["diff_truncated"],
                "limit": result["diff_limit_bytes"],
                "within_limit": diff.len() <= 32768,
                "marker": diff.ends_with("\n[diff truncated]\n"),
                "changed_file": diff.starts_with("diff --git a/big.txt b/big.txt\n"),
            }),
            json!({"truncated": true, "limit":32768, "within_limit":true, "marker":true, "changed_file":true})
        );
    }
}
