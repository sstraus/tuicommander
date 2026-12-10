//! Existing PR updates retain the create-only publication/recovery owner.
use super::{EffectKey, GitHubRequest, NativeBinding, NativeFailure, branch_head};
use crate::github_pr_api::{PrApi, RepoApi};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::workflows::run) struct PrHeadLease {
    pub number: u64,
    pub head: String,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn publish(
    bound: &NativeBinding,
    key: &EffectKey,
    request: &GitHubRequest,
    api: &RepoApi<'_>,
    remote: &str,
    branch: &str,
    lease: Option<&PrHeadLease>,
) -> Result<(), NativeFailure> {
    let path = bound.context.workspace_path();
    super::super::check::git_output(path, &["check-ref-format", &format!("refs/heads/{branch}")])?;
    let source = super::source::current(&bound.store, &key.fence.run, request)?;
    if let Some(lease) = lease {
        let observed = api.read_current(&format!("pulls/{}", lease.number)).await?;
        if observed["state"] != "open"
            || observed["head"]["sha"] != lease.head
            || observed["head"]["ref"] != branch
            || observed["head"]["repo"]["full_name"] != request.repository
            || branch_head(api, branch).await? != lease.head
        {
            return Err(NativeFailure::Refused(
                "PR branch differs from the expected head lease".into(),
            ));
        }
        super::review::source_base(source.as_ref(), &observed)?;
    }
    let token = api.write_token().await?;
    // Record before sending so a poll racing the response cannot supersede us.
    if let (Some(lease), Some(source)) = (lease, &source) {
        bound
            .store
            .record_self_head(&source.receipt, &lease.head, &request.commit, &key.digest)?;
    }
    let action = match lease {
        Some(lease) => super::Transfer::Update {
            branch,
            commit: &request.commit,
            expected: &lease.head,
        },
        None => super::Transfer::Create {
            branch,
            commit: &request.commit,
        },
    };
    // A lost transport reply may have pushed: keep its claim and reconcile only.
    super::transfer(path, remote, &token, action).map_err(NativeFailure::Uncertain)?;
    if branch_head(api, branch)
        .await
        .map_err(NativeFailure::Uncertain)?
        != request.commit
    {
        return Err(NativeFailure::Uncertain("GitHub pushed ref differs".into()));
    }
    Ok(())
}
