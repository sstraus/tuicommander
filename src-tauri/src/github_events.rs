//! GitHub.com PR event hints use a waitlist-only public preview. Accounts without
//! access get HTTP 403; opting them in costs one subscription POST per eligible
//! open PR per attempt without reducing polling. Polling remains the source of
//! truth for discovery, reconciliation, UI state, and notifications.
//!
//! The create response includes `events_url`. The client currently builds the
//! documented stream path from the subscription ID on the GitHub API host.
//! Review the preview terms and the stream URL contract in March 2027.
//! Protocol: https://docs.github.com/en/integrations/how-tos/using-github-event-streams
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tuic_gateway::{invalidate::Signal, model::Provider, routes::Tag};

use super::{BranchPrStatus, Origin, PolledRepo};
use crate::github_account::GitHubAccount;
use crate::provider_gateway::direct::Direct;
use crate::sse::{Decoder, Frame};
use crate::state::AppState;

const EVENTS: [&str; 5] = [
    "com.github.pull_request.review.submitted.v1",
    "com.github.pull_request.state.changed.v1",
    "com.github.pull_request.head.changed.v1",
    "com.github.pull_request.merge_conflict.v1",
    "com.github.pull_request.check_suite.status.changed.v1",
];
pub(crate) const RECONCILE_INTERVAL: Duration = Duration::from_secs(300);
const ORIGIN: Origin = Origin::background("github.events");

/// Covered paths still discover new PRs and issue changes only through polling, so the
/// longer interval stays close to the normal cadence.
const COVERED_RECONCILE_INTERVAL: Duration = Duration::from_secs(120);
/// A subscription that lives shorter than this is treated as a failed creation.
const MIN_SUBSCRIPTION_LIFETIME: Duration = Duration::from_secs(300);

/// Live coverage slows only reconciliation; an absent/failed stream never does.
pub(crate) fn reconciliation_due(covered: bool, elapsed: Option<Duration>) -> bool {
    !covered || elapsed.is_none_or(|elapsed| elapsed >= COVERED_RECONCILE_INTERVAL)
}

/// Remaining lifetime, or `None` when `expires_at` is unparseable or under the floor.
fn usable_lifetime(expires_at: &str, now: chrono::DateTime<chrono::Utc>) -> Option<Duration> {
    let at = chrono::DateTime::parse_from_rfc3339(expires_at).ok()?;
    (at.with_timezone(&chrono::Utc) - now)
        .to_std()
        .ok()
        .filter(|lifetime| *lifetime >= MIN_SUBSCRIPTION_LIFETIME)
}

#[derive(Clone)]
struct Target {
    account: GitHubAccount,
    owner: String,
    repo: String,
    number: i32,
}
impl Target {
    fn key(&self) -> String {
        format!(
            "{}:{}/{}/{}",
            self.account.id, self.owner, self.repo, self.number
        )
    }
}

struct Worker {
    number: i32,
    paths: Arc<parking_lot::RwLock<Vec<String>>>,
    live: Arc<AtomicBool>,
    cancel: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
pub(crate) struct Streams {
    workers: HashMap<String, Worker>,
    // Do not recreate an idempotent subscription until its old DELETE completes.
    retiring: HashMap<String, tokio::task::JoinHandle<()>>,
}
impl Streams {
    pub(crate) fn sync(
        &mut self,
        state: &Arc<AppState>,
        repos: Vec<PolledRepo>,
        snapshots: &HashMap<String, Vec<BranchPrStatus>>,
        notices: &mpsc::Sender<Vec<String>>,
    ) {
        let mut desired: BTreeMap<String, (Target, Vec<String>)> = BTreeMap::new();
        for (path, account, owner, repo) in repos {
            if account.host.as_str() != "github.com" {
                continue;
            }
            for pr in snapshots
                .get(&path)
                .into_iter()
                .flatten()
                .filter(|pr| pr.state == "OPEN")
            {
                let expected_url = format!("https://github.com/{owner}/{repo}/pull/{}", pr.number);
                if !pr.url.eq_ignore_ascii_case(&expected_url) {
                    continue;
                }
                let target = Target {
                    account: account.clone(),
                    owner: owner.clone(),
                    repo: repo.clone(),
                    number: pr.number,
                };
                desired
                    .entry(target.key())
                    .or_insert_with(|| (target, Vec::new()))
                    .1
                    .push(path.clone());
            }
        }
        // Match the server's per-account capacity before retiring old workers.
        let mut counts = HashMap::<String, usize>::new();
        desired.retain(|_, (target, _)| {
            let count = counts.entry(target.account.id.clone()).or_default();
            *count += 1;
            *count <= 100
        });
        self.retiring.retain(|_, task| !task.is_finished());
        let removed: Vec<_> = self
            .workers
            .keys()
            .filter(|key| !desired.contains_key(*key) || self.workers[*key].task.is_finished())
            .cloned()
            .collect();
        for key in removed {
            let worker = self.workers.remove(&key).expect("known worker");
            worker.live.store(false, Ordering::Release);
            let _ = worker.cancel.send(());
            self.retiring.insert(key, worker.task);
        }
        for (key, (target, paths)) in desired {
            if self.retiring.contains_key(&key) {
                continue;
            }
            if let Some(worker) = self.workers.get(&key) {
                *worker.paths.write() = paths;
                continue;
            }
            let paths = Arc::new(parking_lot::RwLock::new(paths));
            let live = Arc::new(AtomicBool::new(false));
            let (cancel, stopped) = oneshot::channel();
            let task = tokio::spawn(run(
                state.clone(),
                target.clone(),
                paths.clone(),
                live.clone(),
                notices.clone(),
                stopped,
            ));
            self.workers.insert(
                key,
                Worker {
                    number: target.number,
                    paths,
                    live,
                    cancel,
                    task,
                },
            );
        }
    }

    pub(crate) fn covered(&self, path: &str, prs: &[BranchPrStatus]) -> bool {
        let open: Vec<_> = prs.iter().filter(|pr| pr.state == "OPEN").collect();
        !open.is_empty()
            && open.iter().all(|pr| {
                self.workers.values().any(|worker| {
                    !worker.task.is_finished()
                        && worker.number == pr.number
                        && worker.paths.read().iter().any(|p| p == path)
                        && worker.live.load(Ordering::Acquire)
                })
            })
    }

    pub(crate) async fn stop(self) {
        let mut tasks: Vec<_> = self.retiring.into_values().collect();
        for worker in self.workers.into_values() {
            let _ = worker.cancel.send(());
            tasks.push(worker.task);
        }
        for task in tasks {
            let _ = task.await;
        }
    }
}

#[derive(serde::Deserialize)]
struct Subscription {
    id: String,
    expires_at: String,
}

async fn request(
    state: &AppState,
    target: &Target,
    method: reqwest::Method,
    path: &str,
    body: Option<serde_json::Value>,
) -> Result<reqwest::Response, String> {
    let token = token(state, &target.account).await?;
    let mut request = super::github_rest_request(
        &state.http_client,
        method,
        &target.account.host,
        path,
        &token,
        "application/vnd.github+json",
    );
    if let Some(body) = body {
        request = request.json(&body);
    }
    super::send_rest_with_breaker(state, &target.account, ORIGIN.current(), request)
        .await
        .map_err(|error| error.to_string())
}

async fn token(state: &AppState, account: &GitHubAccount) -> Result<String, String> {
    if account.is_ambient_default() {
        state.github.token.read().clone()
    } else {
        super::resolve_token_for_account_async(account).await.0
    }
    .ok_or_else(|| "GitHub event stream has no account token".to_string())
}

enum SubscribeError {
    Refused(String),
    Retry(String),
}

async fn create(state: &AppState, target: &Target) -> Result<Subscription, SubscribeError> {
    let response = request(state, target, reqwest::Method::POST, "/event-subscriptions", Some(serde_json::json!({
        "resource_url": format!("https://github.com/{}/{}/pull/{}", target.owner, target.repo, target.number),
        "event_types": EVENTS,
    }))).await.map_err(SubscribeError::Retry)?;
    if matches!(response.status().as_u16(), 403 | 404 | 410 | 422) {
        return Err(SubscribeError::Refused(format!(
            "GitHub subscription refused ({})",
            response.status()
        )));
    }
    if !response.status().is_success() {
        return Err(SubscribeError::Retry(format!(
            "GitHub subscription refused ({})",
            response.status()
        )));
    }
    response
        .json()
        .await
        .map_err(|error| SubscribeError::Retry(error.to_string()))
}

async fn delete(state: &AppState, target: &Target, subscription: &Subscription) {
    let result = request(
        state,
        target,
        reqwest::Method::DELETE,
        &format!("/event-subscriptions/{}", subscription.id),
        None,
    )
    .await;
    match result {
        Ok(response)
            if response.status().is_success()
                || response.status() == reqwest::StatusCode::NOT_FOUND => {}
        Ok(response) => {
            tracing::warn!(source="github", status=%response.status(), "PR subscription deletion refused; server expiry remains in effect")
        }
        Err(error) => {
            tracing::warn!(source="github", %error, "Cannot delete PR event subscription; server expiry remains in effect")
        }
    }
}

async fn changed(
    state: &AppState,
    target: &Target,
    paths: &parking_lot::RwLock<Vec<String>>,
    notices: &mpsc::Sender<Vec<String>>,
) {
    if let Ok(account) = super::gateway::account_key(&target.account) {
        state
            .gateway
            .gateway
            .invalidate(&Signal::RepoChanged {
                tags: vec![
                    Tag::repo(&account.account_id, &target.owner, &target.repo),
                    Tag::pr(
                        &account.account_id,
                        &target.owner,
                        &target.repo,
                        target.number as u64,
                    ),
                ],
                account,
            })
            .await;
    }
    let paths = paths.read().clone();
    let _ = notices.send(paths).await;
}

async fn run(
    state: Arc<AppState>,
    target: Target,
    paths: Arc<parking_lot::RwLock<Vec<String>>>,
    live: Arc<AtomicBool>,
    notices: mpsc::Sender<Vec<String>>,
    mut stopped: oneshot::Receiver<()>,
) {
    let mut seen = Seen::default();
    let jitter = Duration::from_millis(u64::from(target.number.unsigned_abs() % 1000));
    loop {
        // Let POST finish before observing cancellation, so its id can be deleted.
        let mut retry_delay = RECONCILE_INTERVAL;
        match create(&state, &target).await {
            Ok(subscription) => {
                let Some(expires) = usable_lifetime(&subscription.expires_at, chrono::Utc::now())
                else {
                    tracing::debug!(
                        source = "github",
                        "PR event subscription has no usable expiry; using polling"
                    );
                    delete(&state, &target, &subscription).await;
                    live.store(false, Ordering::Release);
                    tokio::select! { _ = &mut stopped => return, _ = tokio::time::sleep(retry_delay + jitter) => {} }
                    continue;
                };
                let renew_at =
                    tokio::time::Instant::now() + expires.saturating_sub(Duration::from_secs(60));
                let mut cancelled = false;
                let mut refused = false;
                loop {
                    let outcome = tokio::select! {
                        _ = &mut stopped => { cancelled = true; break; }
                        _ = tokio::time::sleep_until(renew_at) => break,
                        result = listen(&state, &target, &subscription, &paths, &live, &notices, &mut seen) => result,
                    };
                    live.store(false, Ordering::Release);
                    match outcome {
                        Ok(StreamEnd::Recreate) => break,
                        Ok(StreamEnd::Refused) => {
                            refused = true;
                            break;
                        }
                        Err(error) => {
                            tracing::debug!(source="github", %error, "PR event stream disconnected; polling remains active")
                        }
                        Ok(StreamEnd::Reconnect) => {}
                    }
                    tokio::select! {
                        _ = &mut stopped => { cancelled = true; break; }
                        _ = tokio::time::sleep_until(renew_at) => break,
                        _ = tokio::time::sleep(Duration::from_secs(30) + jitter) => {}
                    }
                }
                // The listen future is dropped before DELETE: deleting alone does
                // not close GitHub's open streams.
                live.store(false, Ordering::Release);
                delete(&state, &target, &subscription).await;
                if cancelled {
                    return;
                }
                if refused {
                    let _ = stopped.await;
                    return;
                }
                retry_delay = Duration::from_secs(1);
            }
            Err(SubscribeError::Refused(error)) => {
                tracing::debug!(source="github", %error, "PR event subscription refused; using polling until visibility changes");
                let _ = stopped.await;
                return;
            }
            Err(SubscribeError::Retry(error)) => {
                tracing::debug!(source="github", %error, "PR event subscription unavailable; using polling")
            }
        }
        live.store(false, Ordering::Release);
        // Renewal is attempted a minute early; all other failed creations and
        // access refusals cool down without increasing the polling interval.
        let delay = retry_delay + jitter;
        tokio::select! { _ = &mut stopped => return, _ = tokio::time::sleep(delay) => {} }
    }
}

enum StreamEnd {
    Reconnect,
    Recreate,
    Refused,
}

async fn listen(
    state: &AppState,
    target: &Target,
    subscription: &Subscription,
    paths: &parking_lot::RwLock<Vec<String>>,
    live: &AtomicBool,
    notices: &mpsc::Sender<Vec<String>>,
    seen: &mut Seen,
) -> Result<StreamEnd, String> {
    let token = token(state, &target.account).await?;
    let request = super::github_rest_request(
        &state.http_client,
        reqwest::Method::GET,
        &target.account.host,
        &format!("/event-subscriptions/{}/events", subscription.id),
        &token,
        "text/event-stream",
    );
    let mut response = Direct::new(ORIGIN, Provider::GitHub, &target.account.id)
        .timeout(Duration::from_secs(24 * 60 * 60))
        .stream_via(&state.gateway.gateway, request)
        .await?;
    if matches!(response.status().as_u16(), 403 | 404 | 410 | 422) {
        return Ok(StreamEnd::Refused);
    }
    if !response.status().is_success() {
        return Err(format!(
            "GitHub event stream refused ({})",
            response.status()
        ));
    }
    if !response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/event-stream"))
    {
        return Err("GitHub event stream did not return SSE".to_string());
    }
    // No replay exists. Fetch state after every successful attach, not just events.
    changed(state, target, paths, notices).await;
    live.store(true, Ordering::Release);
    let mut decoder = Decoder::new(64 * 1024);
    loop {
        // GitHub sends a heartbeat within 15s. A silent socket is not coverage.
        let chunk = tokio::time::timeout(Duration::from_secs(45), response.chunk())
            .await
            .map_err(|_| "GitHub event heartbeat timed out".to_string())?
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "GitHub event stream ended".to_string())?;
        for frame in decoder.push(&chunk)? {
            if frame.event == "github.stream.end" {
                let payload: serde_json::Value =
                    serde_json::from_str(&frame.data).map_err(|error| error.to_string())?;
                return Ok(
                    if payload.get("outcome").and_then(|v| v.as_str()) == Some("subscription_ended")
                    {
                        StreamEnd::Recreate
                    } else {
                        StreamEnd::Reconnect
                    },
                );
            }
            if seen.hint(frame) {
                changed(state, target, paths, notices).await;
            }
        }
    }
}

#[derive(Default)]
struct Seen {
    ids: HashSet<String>,
    order: VecDeque<String>,
}
impl Seen {
    fn hint(&mut self, frame: Frame) -> bool {
        EVENTS.contains(&frame.event.as_str()) && self.accept(frame.id)
    }

    fn accept(&mut self, id: String) -> bool {
        if id.is_empty() {
            return true;
        }
        if !self.ids.insert(id.clone()) {
            return false;
        }
        self.order.push_back(id);
        if self.order.len() > 256
            && let Some(old) = self.order.pop_front()
        {
            self.ids.remove(&old);
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    // Catches: failed/refused subscriptions retain the covered-repo delay.
    // These are scheduler inputs, not invented GitHub response fixtures.
    #[test]
    fn subscription_limit_refusal_falls_back_to_normal_interval() {
        assert!(!reconciliation_due(true, Some(Duration::from_secs(60))));
        assert!(reconciliation_due(false, Some(Duration::from_secs(60))));
        assert!(reconciliation_due(true, None));
        assert!(reconciliation_due(true, Some(Duration::from_secs(120))));
        assert!(!reconciliation_due(true, Some(Duration::from_secs(119))));
    }

    // Catches: an unparseable or short expires_at giving a zero lifetime, so the worker
    // POSTs and DELETEs a subscription every second and drains the core rate limit.
    #[test]
    fn unusable_expiry_is_not_a_subscription_lifetime() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(usable_lifetime("not a date", now), None);
        assert_eq!(usable_lifetime("2026-01-01T00:01:00Z", now), None);
        assert_eq!(usable_lifetime("2025-12-31T00:00:00Z", now), None);
        assert_eq!(
            usable_lifetime("2026-01-01T01:00:00Z", now),
            Some(Duration::from_secs(3600))
        );
    }

    // Catches: duplicate hint IDs request another state transition. Actual UI
    // transitions are still derived from detect_transitions on poll snapshots.
    #[test]
    fn duplicate_event_emits_single_transition() {
        let mut seen = Seen::default();
        let hints = (0..2)
            .filter(|_| {
                seen.hint(Frame {
                    id: "same-event".into(),
                    event: EVENTS[1].into(),
                    data: String::new(),
                })
            })
            .count();
        assert_eq!(hints, 1);
        assert!(seen.hint(Frame {
            id: "next-event".into(),
            event: EVENTS[1].into(),
            data: String::new()
        }));
    }

    // Catches: a reconnect drops the reread because the previous hint ID was
    // already seen. Attach calls changed directly, independently of event IDs.
    #[tokio::test]
    async fn reconnect_triggers_state_reread() {
        let state = crate::state::tests_support::make_test_app_state();
        let target = Target {
            account: GitHubAccount::github_com(
                crate::github_account::AccountKind::GithubComEnv,
                None,
            ),
            owner: "owner".into(),
            repo: "repo".into(),
            number: 1,
        };
        let paths = parking_lot::RwLock::new(vec!["/monitored".into()]);
        let (tx, mut rx) = mpsc::channel(4);
        changed(&state, &target, &paths, &tx).await;
        changed(&state, &target, &paths, &tx).await;
        assert_eq!(rx.try_recv().unwrap(), vec!["/monitored"]);
        assert_eq!(rx.try_recv().unwrap(), vec!["/monitored"]);
        assert!(rx.try_recv().is_err());
    }
}
