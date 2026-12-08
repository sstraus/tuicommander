//! The GitHub client's one path to the wire. Every REST and GraphQL send goes
//! through `AppState.gateway`, so one budget per (account, bucket) sees all
//! traffic and a limit learned on one path blocks the others.

use bytes::Bytes;
use reqwest::header::HeaderMap;
use tuic_gateway::invalidate::Signal;
use tuic_gateway::model::{
    AccountKey, Effect, GatewayError, GatewayRequest, GatewayResponse, Provider,
};
use tuic_gateway::ports::SignalSink;
use tuic_gateway::routes::Tag;
use url::Url;

use crate::provider_gateway::contracts::Origin;
pub(crate) use crate::provider_gateway::contracts::into_response;
use crate::provider_gateway::contracts::refusal_message;

use crate::github::BranchPrStatus;
use crate::github_account::GitHubAccount;
use crate::state::{AppState, GitCache, GitCacheState};

/// Buckets that pace the poller's cadence.
const POLLER_BUCKETS: [&str; 2] = ["graphql", "core"];

pub(super) fn account_key(account: &GitHubAccount) -> Result<AccountKey, String> {
    let api_base = Url::parse(&account.host.rest_base())
        .map_err(|e| format!("Invalid GitHub API base for {}: {e}", account.host.as_str()))?;
    Ok(AccountKey {
        account_id: account.id.clone(),
        api_base,
    })
}

/// A GET or HEAD reads; every other REST method writes.
pub(super) fn method_effect(method: &reqwest::Method) -> Effect {
    if matches!(*method, reqwest::Method::GET | reqwest::Method::HEAD) {
        Effect::Read
    } else {
        Effect::Write
    }
}

/// A GraphQL document reads only when it is plainly a query (`query ...` or
/// the `{ ... }` shorthand); anything else counts as a write, so a mutation is
/// never retried, always spaced and always raises its write signal. A read is
/// still not cached: it carries a body (the /graphql route has no
/// invalidation tags, so a cached read would survive a REST write).
pub(super) fn graphql_effect(query: &str) -> Effect {
    let doc = query.trim_start();
    let keyword = doc
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or_default();
    if doc.starts_with('{') || keyword == "query" {
        Effect::Read
    } else {
        Effect::Write
    }
}

/// One request through the gateway. The caller states its effect; a read
/// without a body is cacheable, a write never caches.
#[allow(clippy::too_many_arguments)] // The request fields plus its caller and effect.
pub(super) async fn execute(
    state: &AppState,
    account: &GitHubAccount,
    origin: Origin,
    method: reqwest::Method,
    url: Url,
    headers: HeaderMap,
    body: Option<Bytes>,
    effect: Effect,
) -> Result<GatewayResponse, GatewayError> {
    let account = account_key(account).map_err(GatewayError::Transport)?;
    state
        .gateway
        .gateway
        .execute(GatewayRequest {
            provider: Provider::GitHub,
            account,
            method,
            url,
            headers,
            body,
            effect,
            channel: origin.channel,
            freshness: origin.freshness,
            caller: origin.caller,
        })
        .await
}

/// One GET whose body the caller reads as it arrives: never buffered whole and
/// never cached, in memory or on disk. The account's budget, failure memory
/// and metrics still see it.
pub(super) async fn execute_stream(
    state: &AppState,
    account: &GitHubAccount,
    origin: Origin,
    request: reqwest::Request,
) -> Result<reqwest::Response, String> {
    let account = account_key(account)?;
    let opened = state
        .gateway
        .gateway
        .execute_stream(GatewayRequest {
            provider: Provider::GitHub,
            account,
            method: request.method().clone(),
            url: request.url().clone(),
            headers: request.headers().clone(),
            body: None,
            effect: Effect::Read,
            channel: origin.channel,
            freshness: origin.freshness,
            caller: origin.caller,
        })
        .await
        .map_err(|e| error_message(&e))?;
    Ok(crate::provider_gateway::direct::streamed(opened))
}

/// The user-facing text of a refusal. A limit or a shed starts with
/// `rate-limit:`, the classification the poller and the UI key on.
pub(super) fn error_message(error: &GatewayError) -> String {
    match error {
        GatewayError::Transport(message) => format!("GitHub API request failed: {message}"),
        GatewayError::Cancelled => "GitHub API request cancelled".to_string(),
        limit => refusal_message("GitHub", limit),
    }
}

/// The most constrained quota the poller must pace for: the `graphql` and
/// `core` buckets of every account. `u32::MAX` means no constraint is known.
pub(super) fn min_rate_budget(state: &AppState) -> u32 {
    state
        .gateway
        .gateway
        .bucket_snapshots()
        .iter()
        .filter(|b| POLLER_BUCKETS.contains(&b.bucket.0.as_str()))
        .filter_map(|b| b.remaining)
        .min()
        .unwrap_or(u32::MAX)
}

/// The account's GraphQL bucket is closed: a poll of it would only be refused.
pub(super) fn graphql_closed(state: &AppState, account: &GitHubAccount) -> bool {
    use tuic_gateway::model::Pressure;
    state.gateway.gateway.bucket_snapshots().iter().any(|b| {
        b.account == account.id && b.bucket.0 == "graphql" && b.pressure == Pressure::Exhausted
    })
}

/// A bucket of any account is refusing sends, with a status line for the UI.
pub(crate) fn backoff_status(state: &AppState) -> Option<String> {
    use tuic_gateway::model::Pressure;
    state
        .gateway
        .gateway
        .bucket_snapshots()
        .into_iter()
        .find(|b| b.pressure == Pressure::Exhausted)
        .map(|b| {
            format!(
                "rate-limit: GitHub {} bucket of {} is backing off",
                b.bucket.0, b.account
            )
        })
}

/// A new login may be another identity: forget the account's limits and cache.
pub(crate) async fn reset_account(state: &AppState, account: &GitHubAccount) {
    if let Ok(key) = account_key(account) {
        state.gateway.gateway.reset_account(&key).await;
    }
}

/// Cache the parsed PR status of `path` and remember which repository tag it
/// derives from, so a write the gateway sees can drop it.
pub(crate) fn cache_status(
    state: &AppState,
    account: &GitHubAccount,
    owner: &str,
    repo: &str,
    path: &str,
    statuses: impl Into<std::sync::Arc<Vec<BranchPrStatus>>>,
) {
    let tag = Tag::repo(&account.id, owner, repo);
    state
        .git_cache
        .github_status_repos
        .insert(path.to_string(), tag.as_str().to_string());
    state
        .git_cache
        .github_status
        .insert(path.to_string(), statuses.into());
}

/// `github_status` is the poller's parsed view of PRs, not an HTTP response, so
/// the gateway cache cannot own it. A successful write drops the entries of the
/// repositories it touched: the next read re-parses instead of showing the
/// state from before the write.
pub(crate) struct StatusInvalidator {
    status: GitCache<Vec<BranchPrStatus>>,
    repos: std::sync::Arc<dashmap::DashMap<String, String>>,
}

impl StatusInvalidator {
    pub(crate) fn new(cache: &GitCacheState) -> Self {
        Self {
            status: cache.github_status.clone(),
            repos: cache.github_status_repos.clone(),
        }
    }
}

impl SignalSink for StatusInvalidator {
    fn on_signal(&self, signal: &Signal) {
        let Signal::Wrote { tags, .. } = signal else {
            return;
        };
        let stale: Vec<String> = self
            .repos
            .iter()
            .filter(|e| tags.iter().any(|t| t.as_str() == e.value()))
            .map(|e| e.key().clone())
            .collect();
        for path in stale {
            self.status.invalidate(&path);
            self.repos.remove(&path);
        }
    }
}
