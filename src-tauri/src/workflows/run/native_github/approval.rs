//! When the review inside TUIC replaces the approval on GitHub: only for a pull
//! request that has only commits of TUIC, in a review that the Owner allows the bot to
//! merge, and only where the repository requires no approval. What cannot be read
//! counts as a requirement.
use super::{merge, origin};
use crate::github_pr_api::PrApi;
use crate::workflows::run::{RunStore, bot_permission};
use serde_json::{Value, json};

/// Branch protection as a reader of the repository sees it: GitHub shows
/// `branchProtectionRule` only to an administrator. The policy of the merge has the
/// latest review of each person, where a later comment hides a request for changes.
const RULE: &str = r#"query WorkflowApprovalRule($owner:String!,$name:String!,$number:Int!,$ref:String!) {
  repository(owner:$owner,name:$name) {
    ref(qualifiedName:$ref) {
      refUpdateRule { requiredApprovingReviewCount requiresCodeOwnerReviews }
    }
    pullRequest(number:$number) {
      latestOpinionatedReviews(first:100) { nodes { state } pageInfo { hasNextPage } }
    }
  }
}"#;
/// One page. A full page can hide a rule.
const MAX_RULES: usize = 100;

/// The pull request, at the head that the run examined.
pub(in crate::workflows::run) struct Head<'a> {
    pub account: &'a str,
    pub repository: &'a str,
    pub number: u64,
    pub commit: &'a str,
}

/// Whether the review of `run` is enough for the merge that `policy` describes. The
/// merge itself still proves that this run reviewed the head and did not reject it.
pub(in crate::workflows::run) async fn review_is_enough(
    api: &impl PrApi,
    store: &RunStore,
    run: &str,
    head: &Head<'_>,
    policy: &Value,
) -> Result<bool, String> {
    let project = store.neutral_run(run)?.request.publication.project;
    Ok(allowed(store, run, head)?
        && settled(head, policy)
        && approval_is_optional(api, head, policy).await == Some(true)
        && origin::is_own(api, store, &project, head, policy).await?)
}

/// Whether the Owner allows this run to merge the head now.
pub(super) fn allowed(store: &RunStore, run: &str, head: &Head<'_>) -> Result<bool, String> {
    let run = store.neutral_run(run)?;
    bot_permission::reviews(store, &run, head.repository, head.number, head.commit)
}

/// Everything that the merge asks except the approval. GitHub names no decision where
/// it requires no review.
fn settled(head: &Head<'_>, policy: &Value) -> bool {
    merge::green(policy, head.commit)
        && policy["headRepository"]["nameWithOwner"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(head.repository))
        && (policy.get("reviewDecision") == Some(&Value::Null)
            || policy["reviewDecision"] == "APPROVED")
}

/// Whether the base branch requires no approval and no person asks for changes. `None`
/// when GitHub does not let TUIC read that.
async fn approval_is_optional(api: &impl PrApi, head: &Head<'_>, policy: &Value) -> Option<bool> {
    let base = policy["baseRefName"].as_str()?;
    let (owner, name) = head.repository.split_once('/')?;
    let branch = api.read_current(&format!("branches/{base}")).await.ok()?;
    // A name that the URL changes, or a renamed branch, reads another branch.
    if branch["name"] != base {
        return None;
    }
    let rules = api
        .read_current(&format!("rules/branches/{base}?per_page={MAX_RULES}"))
        .await
        .ok()?;
    let answer = api
        .graphql(
            RULE,
            json!({"owner":owner, "name":name, "number":head.number,
                "ref":format!("refs/heads/{base}")}),
        )
        .await
        .ok()?;
    let repository = answer.pointer("/data/repository")?;
    let rule = repository.pointer("/ref/refUpdateRule")?;
    let opinions = repository.pointer("/pullRequest/latestOpinionatedReviews")?;
    let undecided = policy.get("reviewDecision") == Some(&Value::Null);
    Some(unopposed(opinions) && free_of_approval(&branch, rule, &rules, undecided))
}

fn unopposed(opinions: &Value) -> bool {
    opinions["pageInfo"]["hasNextPage"] == false
        && opinions["nodes"].as_array().is_some_and(|reviews| {
            reviews
                .iter()
                .all(|review| matches!(review["state"].as_str(), Some("APPROVED" | "DISMISSED")))
        })
}

/// Each answer must say that no approval is required: the protection of the branch
/// and every ruleset that applies to it. The protection is the one that applies to this
/// account, which can be free of it. A missing count thus proves nothing alone: GitHub
/// must also be `undecided`, without a review decision for the pull request.
fn free_of_approval(branch: &Value, rule: &Value, rules: &Value, undecided: bool) -> bool {
    let Some(rules) = rules.as_array().filter(|rules| rules.len() < MAX_RULES) else {
        return false;
    };
    let protection = match branch["protection"]["enabled"].as_bool() {
        // A protected branch without protection and without a ruleset is not readable.
        Some(false) => branch["protected"] == false || !rules.is_empty(),
        Some(true) => {
            matches!(rule.get("requiredApprovingReviewCount"), Some(count) if *count == 0 || count.is_null() && undecided)
                && rule["requiresCodeOwnerReviews"] == false
        }
        None => false,
    };
    protection
        && rules.iter().all(|rule| match rule["type"].as_str() {
            Some("pull_request") => {
                let asks = &rule["parameters"];
                asks["required_approving_review_count"] == 0
                    && asks["require_code_owner_review"] == false
                    && asks["require_last_push_approval"] == false
                    && asks["require_extra_approval_for_unattributed_changes"] != true
                    && asks
                        .get("required_reviewers")
                        .is_none_or(|teams| teams.as_array().is_some_and(Vec::is_empty))
            }
            Some(_) => true,
            None => false,
        })
}
