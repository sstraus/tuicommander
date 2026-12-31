//! Binding-opt-in merge; provider policy is read before a SHA-guarded write.
use super::approval::{Head, allowed, review_is_enough};
use super::{GitHubRequest, NativeBinding, NativeFailure};
use crate::github_pr_api::{PrApi, RepoApi};
use serde_json::{Value, json};

// GitHub's published schema defines CLEAN as mergeable/passing commit status,
// reviewDecision as the branch review policy, and latestReviews per user.
pub(in crate::workflows::run) const POLICY: &str = r#"query WorkflowMergePolicy($owner:String!,$name:String!,$number:Int!) {
  repository(owner:$owner,name:$name) { pullRequest(number:$number) {
    number state isDraft headRefOid baseRefOid baseRefName mergeStateStatus reviewDecision
    headRefName headRepository { nameWithOwner }
    commits(last:1) { nodes { commit { oid statusCheckRollup { state } } } }
    latestReviews(first:100) { nodes { state commit { oid } } pageInfo { hasNextPage } }
  } }
}"#;

pub(in crate::workflows::run) fn require_opt_in(
    bound: &NativeBinding,
    invocation: &crate::workflows::run::neutral_runtime::NeutralInvocation,
) -> Result<(), String> {
    if !bound.context.standing_covered(&bound.store, invocation)? {
        return Err("PR merge is disabled: the originating binding or factory project must opt in to pr.merge_pr, or the Owner must allow the bot to review and merge; stop at mark-ready".into());
    }
    Ok(())
}

/// The backend projection of a current provider policy read. Null or truncated
/// evidence is not permission, even for an account allowed to bypass protection.
struct Evidence<'a> {
    head: Option<&'a str>,
    state: Option<&'a str>,
    draft: Option<bool>,
    merge_state: Option<&'a str>,
    check_state: Option<&'a str>,
    check_head: Option<&'a str>,
    commit_count: Option<usize>,
    review_decision: Option<&'a str>,
    more_reviews: Option<bool>,
    reviews: Option<Vec<(Option<&'a str>, Option<&'a str>)>>,
}
impl<'a> Evidence<'a> {
    fn read(value: &'a Value) -> Self {
        let reviews = &value["latestReviews"];
        let commits = &value["commits"]["nodes"];
        Self {
            head: value["headRefOid"].as_str(),
            state: value["state"].as_str(),
            draft: value["isDraft"].as_bool(),
            merge_state: value["mergeStateStatus"].as_str(),
            check_state: commits[0]["commit"]["statusCheckRollup"]["state"].as_str(),
            check_head: commits[0]["commit"]["oid"].as_str(),
            commit_count: commits.as_array().map(Vec::len),
            review_decision: value["reviewDecision"].as_str(),
            more_reviews: reviews["pageInfo"]["hasNextPage"].as_bool(),
            reviews: reviews["nodes"].as_array().map(|nodes| {
                nodes
                    .iter()
                    .map(|review| (review["state"].as_str(), review["commit"]["oid"].as_str()))
                    .collect()
            }),
        }
    }
    fn require(&self, head: &str) -> Result<(), String> {
        self.require_green(head)?;
        self.require_approved(head)
    }
    fn require_green(&self, head: &str) -> Result<(), String> {
        if self.head != Some(head) || self.state != Some("OPEN") || self.draft != Some(false) {
            return Err("PR merge head moved, is closed, or is still draft".into());
        }
        if self.merge_state != Some("CLEAN")
            || self.check_state != Some("SUCCESS")
            || self.check_head != Some(head)
            || self.commit_count != Some(1)
        {
            return Err("PR merge requires current green checks and a clean merge policy".into());
        }
        Ok(())
    }
    fn require_approved(&self, head: &str) -> Result<(), String> {
        let reviews = self
            .reviews
            .as_ref()
            .ok_or("PR merge review evidence absent")?;
        if self.review_decision != Some("APPROVED")
            || self.more_reviews != Some(false)
            || reviews.len() > 100
            || !reviews
                .iter()
                .any(|(state, commit)| *state == Some("APPROVED") && *commit == Some(head))
            || reviews.iter().any(|(state, commit)| match state {
                Some("APPROVED") => *commit != Some(head),
                Some("COMMENTED" | "DISMISSED") => false,
                _ => true,
            })
        {
            return Err("PR merge requires complete, approving reviews of this exact head".into());
        }
        Ok(())
    }
}

/// Whether the strict merge accepts this policy answer for `head`.
pub(in crate::workflows::run) fn mergeable(policy: &Value, head: &str) -> bool {
    Evidence::read(policy).require(head).is_ok()
}

/// The same without the approval, which `approval` can replace.
pub(super) fn green(policy: &Value, head: &str) -> bool {
    Evidence::read(policy).require_green(head).is_ok()
}

/// Whether `head` contains the tip of `base` that GitHub has now.
pub(in crate::workflows::run) async fn contains_base(
    api: &impl PrApi,
    base: &str,
    head: &str,
) -> Result<bool, String> {
    let tip = super::branch_head(api, base).await?;
    let compared = api.read_current(&format!("compare/{tip}...{head}")).await?;
    Ok(compared["behind_by"].as_u64() == Some(0))
}

/// GitHub answers CLEAN for an old branch when the repository does not require a
/// current one. The checks then tested another combination than the merge makes, so
/// a strict run proves itself that the head contains the tip of its base branch.
async fn require_current_base(api: &impl PrApi, base: &str, head: &str) -> Result<(), String> {
    if !contains_base(api, base, head).await? {
        return Err("PR merge requires a branch that contains the tip of its base".into());
    }
    Ok(())
}

pub(super) async fn publish(
    bound: &NativeBinding,
    key: &super::EffectKey,
    request: &GitHubRequest,
    api: &RepoApi<'_>,
    number: u64,
    source: Option<&crate::workflows::run::neutral_trigger_store::TriggerIntent>,
    artifact: super::artifact::Artifact,
) -> Result<Value, NativeFailure> {
    let (owner, name) = request
        .repository
        .split_once('/')
        .ok_or_else(|| "invalid merge repository".to_owned())?;
    let observed = api
        .graphql(POLICY, json!({"owner":owner,"name":name,"number":number}))
        .await?;
    let policy = observed
        .pointer("/data/repository/pullRequest")
        .ok_or_else(|| "merge policy response missing".to_owned())?;
    let evidence = Evidence::read(policy);
    evidence.require_green(&request.commit)?;
    let head = Head {
        account: &request.account,
        repository: &request.repository,
        number,
        commit: &request.commit,
    };
    let run = &key.fence.run;
    let unapproved = evidence.require_approved(&request.commit).err();
    if let Some(missing) = &unapproved
        && !review_is_enough(api, &bound.store, run, &head, policy).await?
    {
        return Err(NativeFailure::Refused(missing.clone()));
    }
    if policy["number"] != number || policy["headRepository"]["nameWithOwner"] != request.repository
    {
        return Err(NativeFailure::Refused(
            "PR merge destination differs".into(),
        ));
    }
    // Use the ordinary exact PR source/base fence as well as policy evidence.
    let pr = super::pr(api, number, request).await?;
    super::review::source_base(source, &pr)?;
    if policy["baseRefOid"] != pr["base"]["sha"] || policy["baseRefName"] != pr["base"]["ref"] {
        return Err(NativeFailure::Refused(
            "PR merge destination ref or commit moved during policy read".into(),
        ));
    }
    super::source::require_issue_ready_base(&bound.store, &key.fence.run, request, source, &pr)?;
    let strict = super::source::is_strict(&bound.store, &key.fence.run)?;
    if strict {
        super::source::require_reviewed(&bound.store, &key.fence.run, request, source, number)?;
    }
    // The branch can move independently of the PR's temporarily stale head.
    let branch = pr["head"]["ref"]
        .as_str()
        .ok_or_else(|| "PR merge branch missing".to_owned())?;
    if super::branch_head(api, branch).await? != request.commit
        || pr["state"] != "open"
        || pr["draft"] != false
    {
        return Err(NativeFailure::Refused(
            "PR merge published head moved or is not ready".into(),
        ));
    }
    if strict {
        let base = pr["base"]["ref"]
            .as_str()
            .ok_or_else(|| "PR merge base branch missing".to_owned())?;
        require_current_base(api, base, &request.commit).await?;
    }
    let snapshot = bound.store.neutral_execution(&key.fence.run)?;
    require_opt_in(bound, &snapshot.effect(key)?.invocation)?;
    // The Owner can withdraw the permission during the reads above.
    if unapproved.is_some() && !(strict && allowed(&bound.store, run, &head)?) {
        return Err(NativeFailure::Refused(
            "PR merge without an approval on GitHub is not allowed now".into(),
        ));
    }
    bound.context.authorize(
        &bound.store,
        key,
        "native.publication.github",
        request,
        None,
    )?;
    artifact.require_current(bound, key, request)?;
    super::source::current(&bound.store, &key.fence.run, request)?;
    let merged = api
        .write_preserving_admission(
            "PUT",
            &format!("pulls/{number}/merge"),
            json!({"sha":request.commit,"merge_method":"merge"}),
        )
        .await
        .map_err(super::write_failure)?;
    if merged["merged"] != true || merged["sha"].as_str().is_none_or(str::is_empty) {
        return Err(NativeFailure::Uncertain(
            "PR merge reply did not prove a merge".into(),
        ));
    }
    let observed = super::pr(api, number, request)
        .await
        .map_err(NativeFailure::Uncertain)?;
    if observed["merged"] != true
        || observed["merge_commit_sha"] != merged["sha"]
        || observed["base"]["ref"] != pr["base"]["ref"]
    {
        return Err(NativeFailure::Uncertain(
            "PR exact-head merge read-back differs".into(),
        ));
    }
    Ok(observed)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Domain policy inputs, not fabricated provider response fixtures. Catches
    // merging an unreviewed/new head, non-green required checks, incomplete
    // reviews and default-on merge despite the binding opt-in requirement.
    #[test]
    fn merge_policy_requires_opt_in_exact_head_checks_and_reviews() {
        let head = "a".repeat(40);
        let other = "b".repeat(40);
        let good = || Evidence {
            head: Some(&head),
            state: Some("OPEN"),
            draft: Some(false),
            merge_state: Some("CLEAN"),
            check_state: Some("SUCCESS"),
            check_head: Some(&head),
            commit_count: Some(1),
            review_decision: Some("APPROVED"),
            more_reviews: Some(false),
            reviews: Some(vec![(Some("APPROVED"), Some(&head))]),
        };
        assert!(good().require(&head).is_ok());
        let mut moved = good();
        moved.head = Some(&other);
        assert!(moved.require(&head).is_err());
        let mut checks = good();
        checks.check_state = Some("FAILURE");
        assert!(checks.require(&head).is_err());
        let mut missing = good();
        missing.review_decision = Some("REVIEW_REQUIRED");
        assert!(missing.require(&head).is_err());
        let mut stale = good();
        stale.reviews.as_mut().unwrap()[0].1 = Some(&other);
        assert!(stale.require(&head).is_err());
        let mut truncated = good();
        truncated.more_reviews = Some(true);
        assert!(truncated.require(&head).is_err());
        let mut draft = good();
        draft.draft = Some(true);
        assert!(draft.require(&head).is_err());
        let mut blocked = good();
        blocked.merge_state = Some("BLOCKED");
        assert!(blocked.require(&head).is_err());
        let mut foreign_checks = good();
        foreign_checks.check_head = Some(&other);
        assert!(foreign_checks.require(&head).is_err());
        let f = crate::workflows::run::native_test_support::Fixture::new();
        let run = f.start(
            "publication.github",
            json!({"account":"fixture","repository":"owner/repo",
            "commit":head,"tree":other,"action":{"type":"merge_pr","number":3}}),
        );
        use crate::workflows::run::neutral_runtime::NeutralHost;
        let invocation = crate::workflows::run::native_agent_test_support::invocation(&run);
        let grant = crate::workflows::trigger::StandingGrant {
            repository: "owner/repo".into(),
            actions: ["pr.merge_pr".into()].into(),
        };
        grant.validate().unwrap();
        assert!(grant.covers(&invocation.descriptor.handler.name, &invocation.inputs));
        let error = f.host.prepare(&invocation).unwrap_err();
        assert!(error.contains("PR merge is disabled"), "{error}");
    }
}
