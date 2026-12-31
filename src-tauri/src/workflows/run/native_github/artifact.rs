//! What proves that a publication names the exact artifact it was approved for.
//! The proof is read again after the write, except the one that cannot change.
use super::{EffectKey, GitHubAction, GitHubReceipt, GitHubRequest, NativeBinding, source};
use crate::github_pr_api::PrApi;
use crate::workflows::run::{
    RunStore, delivery_checkout,
    neutral_effects::{EffectObservation, EffectOutcome, NeutralEffect},
    neutral_execution::NeutralResult,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Artifact {
    /// The project folder is at the commit, without other changes.
    Folder,
    /// This story delivery published the commit on its own branch.
    Delivery,
    /// The commit is on GitHub; the project folder is at another one.
    Remote,
}

impl Artifact {
    /// A pull request review run reads its head from GitHub, so its merge, its
    /// mark-ready and its branch removal need no folder at that commit.
    pub(super) fn read(
        bound: &NativeBinding,
        key: &EffectKey,
        request: &GitHubRequest,
    ) -> Result<Self, String> {
        let run = &key.fence.run;
        bound.context.current(None)?;
        bound.context.git_workspace()?;
        if let Some(delivery) = delivery_checkout::published(&bound.store, run)? {
            require_delivery(&delivery, request)?;
            return Ok(Self::Delivery);
        }
        match bound
            .context
            .require_artifact(&request.commit, &request.tree)
        {
            Ok(()) => Ok(Self::Folder),
            Err(_)
                if matches!(
                    request.action,
                    GitHubAction::MarkReady { .. }
                        | GitHubAction::MergePr { .. }
                        | GitHubAction::DeleteBranch { .. }
                ) && source::is_pull_request_run(&bound.store, run)? =>
            {
                Ok(Self::Remote)
            }
            Err(error) => Err(error),
        }
    }

    /// The part of the proof that only GitHub has, and what a branch removal needs.
    /// A commit never changes its tree.
    pub(super) async fn require_remote(
        self,
        api: &impl PrApi,
        bound: &NativeBinding,
        key: &EffectKey,
        request: &GitHubRequest,
    ) -> Result<(), String> {
        let run = &key.fence.run;
        if let GitHubAction::DeleteBranch { branch } = &request.action
            && (self == Self::Remote
                || source::is_pull_request_run(&bound.store, run)?
                    && source::is_strict(&bound.store, run)?)
        {
            require_merged_delivery_branch(bound, run, request, branch)?;
        }
        if self != Self::Remote {
            return Ok(());
        }
        let commit = api
            .read_current(&format!("git/commits/{}", request.commit))
            .await?;
        if commit["sha"] != request.commit || commit["tree"]["sha"] != request.tree {
            return Err("GitHub commit differs from approved artifact".into());
        }
        Ok(())
    }

    pub(super) fn require_current(
        self,
        bound: &NativeBinding,
        key: &EffectKey,
        request: &GitHubRequest,
    ) -> Result<(), String> {
        if self == Self::Remote {
            return Ok(());
        }
        if Self::read(bound, key, request)? != self {
            return Err("native artifact is stale".into());
        }
        Ok(())
    }
}

/// A delivery sends only its reviewed commit, creates only its own branch, opens
/// its pull request and marks one ready. An update of an open pull request has its
/// own head lease.
fn require_delivery(
    delivery: &delivery_checkout::Published,
    request: &GitHubRequest,
) -> Result<(), String> {
    if delivery.commit != request.commit || delivery.tree != request.tree {
        return Err("publication differs from the commit that this delivery reviewed".into());
    }
    match &request.action {
        GitHubAction::PushBranch { branch, pr: None } | GitHubAction::OpenPr { branch, .. } => {
            if *branch != delivery.branch {
                return Err("a delivery publishes only its own branch".into());
            }
            Ok(())
        }
        GitHubAction::PushBranch { pr: Some(_), .. } | GitHubAction::MarkReady { .. } => Ok(()),
        _ => Err("a delivery only pushes, opens a pull request or marks it ready".into()),
    }
}

/// A review run removes a branch only after its own merge of that commit, and
/// only a branch that a story delivery of this project created on GitHub.
fn require_merged_delivery_branch(
    bound: &NativeBinding,
    run: &str,
    request: &GitHubRequest,
    branch: &str,
) -> Result<(), String> {
    let same = |receipt: &GitHubReceipt| {
        receipt.account == request.account && receipt.repository == request.repository
    };
    let merged = receipts(&bound.store, run)?.iter().any(|receipt| {
        same(receipt)
            && receipt.commit == request.commit
            && matches!(receipt.action, GitHubAction::MergePr { .. })
    });
    if !merged {
        return Err("branch removal requires the merge of its commit by this run".into());
    }
    let project = bound.context.workspace_path().to_string_lossy();
    for id in delivery_checkout::runs_of_branch(&bound.store, &project, branch)? {
        if receipts(&bound.store, &id)?.iter().any(|receipt| {
            same(receipt)
                && matches!(&receipt.action, GitHubAction::PushBranch { branch: pushed, pr: None } if pushed == branch)
        }) {
            return Ok(());
        }
    }
    Err("branch removal requires a branch that a story delivery created".into())
}

/// What the stopped, successful publications of a run did on GitHub.
pub(in crate::workflows::run) fn receipts(
    store: &RunStore,
    run: &str,
) -> Result<Vec<GitHubReceipt>, String> {
    Ok(store
        .neutral_execution(run)?
        .effects
        .values()
        .filter_map(receipt)
        .collect())
}

/// What one stopped, successful publication did.
pub(in crate::workflows::run) fn receipt(effect: &NeutralEffect) -> Option<GitHubReceipt> {
    if effect.invocation.descriptor.handler.name != "native.publication.github" {
        return None;
    }
    let Some(EffectObservation {
        stopped: true,
        outcome:
            EffectOutcome::Completed {
                result: NeutralResult::Completed { outputs, .. },
            },
    }) = &effect.observation
    else {
        return None;
    };
    serde_json::from_value(outputs.get("receipt")?.clone()).ok()
}
