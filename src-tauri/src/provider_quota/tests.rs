use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::*;

const CADENCE_MS: u64 = 300_000;
const T0: u64 = 1_794_450_000_000;

struct ManualClock(AtomicU64);

impl ManualClock {
    fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Owner double: counts active reads, answers from a script, and can be
/// slowed down so concurrent callers really overlap.
struct FakeOwner {
    clock: Arc<ManualClock>,
    reads: AtomicUsize,
    answers: parking_lot::Mutex<VecDeque<Result<(), QuotaError>>>,
    observed: parking_lot::Mutex<Option<QuotaSnapshot>>,
    fingerprint: parking_lot::Mutex<Option<String>>,
    /// Signed-in account; `None` falls back to the credential fingerprint.
    identity: parking_lot::Mutex<Option<String>>,
    /// Account named by active readings.
    account: Option<String>,
    /// Credential and identity fingerprints the owner switches to during a read.
    relogin_during_read: parking_lot::Mutex<Option<(String, String)>>,
    delay: Duration,
}

impl FakeOwner {
    fn new(clock: Arc<ManualClock>) -> Self {
        Self {
            clock,
            reads: AtomicUsize::new(0),
            answers: Default::default(),
            observed: Default::default(),
            fingerprint: parking_lot::Mutex::new(Some("login-1".into())),
            identity: Default::default(),
            account: None,
            relogin_during_read: Default::default(),
            delay: Duration::ZERO,
        }
    }

    fn answer(&self, result: Result<(), QuotaError>) {
        self.answers.lock().push_back(result);
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

impl QuotaOwner for FakeOwner {
    fn owner(&self) -> &'static str {
        "fake"
    }

    fn observed(&self, _key: &SubscriptionKey) -> Option<QuotaSnapshot> {
        self.observed.lock().clone()
    }

    fn read<'a>(
        &'a self,
        _key: &'a SubscriptionKey,
    ) -> BoxFuture<'a, Result<QuotaSnapshot, QuotaError>> {
        Box::pin(async move {
            self.reads.fetch_add(1, Ordering::SeqCst);
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            if let Some((credential, identity)) = self.relogin_during_read.lock().take() {
                *self.fingerprint.lock() = Some(credential);
                *self.identity.lock() = Some(identity);
            }
            let answer = self.answers.lock().pop_front().unwrap_or(Ok(()));
            answer.map(|()| QuotaSnapshot {
                account: self.account.clone(),
                ..snapshot(self.clock.now_ms(), 40.0, QuotaSource::Active)
            })
        })
    }

    fn credential_fingerprint(&self, _key: &SubscriptionKey) -> Option<Fingerprint> {
        self.fingerprint.lock().clone()
    }

    fn identity_fingerprint(&self, key: &SubscriptionKey) -> Option<Fingerprint> {
        self.identity
            .lock()
            .clone()
            .or_else(|| self.credential_fingerprint(key))
    }
}

fn snapshot(observed_at_ms: u64, used: f64, source: QuotaSource) -> QuotaSnapshot {
    QuotaSnapshot {
        windows: vec![QuotaWindow::from_duration(used, Some(18_000), None, None).unwrap()],
        detail: None,
        plan: Some("pro".into()),
        credits: None,
        account: None,
        observed_at_ms,
        source,
    }
}

fn key(credential: &str) -> SubscriptionKey {
    SubscriptionKey::new("fake", "anthropic", credential)
}

fn setup(owner: impl FnOnce(&mut FakeOwner)) -> (Arc<ManualClock>, Arc<FakeOwner>, QuotaRegistry) {
    let clock = Arc::new(ManualClock(AtomicU64::new(T0)));
    let mut fake = FakeOwner::new(clock.clone());
    owner(&mut fake);
    let fake = Arc::new(fake);
    let registry = QuotaRegistry::new(clock.clone(), QuotaConfig::default());
    registry.register_owner(fake.clone());
    (clock, fake, registry)
}

/// Catches: missing single-flight — ticker, dashboard and mobile each read on a cold key.
#[tokio::test]
async fn cold_key_with_concurrent_readers_fetches_once() {
    let (_, owner, registry) = setup(|o| o.delay = Duration::from_millis(30));
    let k = key("~/.claude-private");
    let views = futures_util::future::join_all((0..8).map(|_| registry.ensure(&k))).await;
    assert_eq!(owner.reads(), 1);
    assert!(
        views.iter().all(|v| v.state == QuotaState::Fresh),
        "{views:?}"
    );
}

/// Catches: network reads while the harness already reports a current value.
#[tokio::test]
async fn fresh_passive_value_suppresses_active_read() {
    let (_, owner, registry) = setup(|o| {
        *o.observed.get_mut() = Some(snapshot(T0 - 1_000, 13.0, QuotaSource::Passive));
    });
    let view = registry.ensure(&key("~/.codex")).await;
    assert_eq!(owner.reads(), 0);
    assert_eq!(view.state, QuotaState::Fresh);
    assert_eq!(view.snapshot.unwrap().source, QuotaSource::Passive);
}

/// Witness which thread ran the synchronous observer without sleeping.
struct ObservedThreadOwner(std::thread::ThreadId);

impl QuotaOwner for ObservedThreadOwner {
    fn owner(&self) -> &'static str {
        "fake"
    }

    fn observed(&self, _key: &SubscriptionKey) -> Option<QuotaSnapshot> {
        assert_ne!(
            std::thread::current().id(),
            self.0,
            "observed() ran on the async worker"
        );
        Some(snapshot(T0 - 1_000, 13.0, QuotaSource::Passive))
    }

    fn read<'a>(
        &'a self,
        _key: &'a SubscriptionKey,
    ) -> BoxFuture<'a, Result<QuotaSnapshot, QuotaError>> {
        Box::pin(async { Err(QuotaError::Unavailable("unused".into())) })
    }
}

/// Catches: a blocking directory walk in `observed()` running inline on the
/// tokio worker and stalling every other task for its duration (review #63).
#[tokio::test(flavor = "current_thread")]
async fn blocking_observed_does_not_stall_the_runtime() {
    let clock = Arc::new(ManualClock(AtomicU64::new(T0)));
    let registry = QuotaRegistry::new(clock, QuotaConfig::default());
    registry.register_owner(Arc::new(ObservedThreadOwner(std::thread::current().id())));
    let view = registry.ensure(&key("~/.codex")).await;
    assert_eq!(view.state, QuotaState::Fresh);
    assert_eq!(view.snapshot.unwrap().source, QuotaSource::Passive);
}

/// Catches: no fresh value after the harness has been idle for a long time.
#[tokio::test]
async fn stale_key_of_idle_harness_triggers_one_active_read() {
    let (_, owner, registry) = setup(|o| {
        *o.observed.get_mut() = Some(snapshot(T0 - 2 * CADENCE_MS, 13.0, QuotaSource::Passive));
    });
    registry.bind("tab-1", key("~/.codex"));
    registry.tick(&[]).await;
    registry.tick(&[]).await;
    assert_eq!(owner.reads(), 1);
    let view = registry.get(&key("~/.codex"));
    assert_eq!(view.state, QuotaState::Fresh);
    assert_eq!(view.snapshot.unwrap().source, QuotaSource::Active);
}

/// Catches: 401 hammering — an expired login read on every pass (2026-11-12 ego badge).
#[tokio::test]
async fn auth_failure_blocks_reads_until_credential_changes() {
    let (clock, owner, registry) = setup(|_| {});
    owner.answer(Err(QuotaError::Auth("401".into())));
    let k = key("default");
    assert_eq!(registry.ensure(&k).await.state, QuotaState::AuthInvalid);
    for _ in 0..5 {
        clock.advance(CADENCE_MS);
        registry.ensure(&k).await;
    }
    assert_eq!(
        owner.reads(),
        1,
        "no read while the same credential is invalid"
    );
    *owner.fingerprint.lock() = Some("login-2".into());
    assert_eq!(registry.ensure(&k).await.state, QuotaState::Fresh);
    assert_eq!(owner.reads(), 2);
}

/// Catches: an expired token blocking reads like a 401, so the badge says
/// "auth invalid" and the value stays frozen after the agent renews it.
#[tokio::test]
async fn expired_token_keeps_last_value_and_reads_again_after_renewal() {
    let (clock, owner, registry) = setup(|_| {});
    let k = key("default");
    assert_eq!(registry.ensure(&k).await.state, QuotaState::Fresh);
    clock.advance(CADENCE_MS);
    owner.answer(Err(QuotaError::CredentialExpired));
    let expired = registry.ensure(&k).await;
    assert_eq!(expired.state, QuotaState::Stale);
    assert_eq!(expired.snapshot.unwrap().windows[0].used_percent, 40.0);
    // Same fingerprint: the agent renewed the token without a new login.
    clock.advance(CADENCE_MS);
    assert_eq!(registry.ensure(&k).await.state, QuotaState::Fresh);
    assert_eq!(owner.reads(), 3);
}

/// Catches: a key with no value yet hiding why it has none while the token is expired.
#[tokio::test]
async fn expired_token_without_a_value_names_the_wait() {
    let (_, owner, registry) = setup(|_| {});
    owner.answer(Err(QuotaError::CredentialExpired));
    let view = registry.ensure(&key("default")).await;
    assert_eq!(
        view.state,
        QuotaState::Unavailable {
            reason: "waiting for the agent to renew its login".into()
        }
    );
}

/// Catches: a blank badge, or a retry inside the server's retry-after, after a 429.
#[tokio::test]
async fn rate_limit_keeps_last_value_and_honours_retry_after() {
    let (clock, owner, registry) = setup(|_| {});
    let k = key("default");
    registry.ensure(&k).await;
    clock.advance(CADENCE_MS);
    owner.answer(Err(QuotaError::RateLimited {
        retry_after_secs: Some(600),
    }));
    let view = registry.ensure(&k).await;
    let until_ms = clock.now_ms() + 600_000;
    assert_eq!(view.state, QuotaState::Backoff { until_ms });
    assert!(view.snapshot.is_some(), "last good value is kept");
    clock.advance(599_000);
    registry.ensure(&k).await;
    assert_eq!(owner.reads(), 2);
    clock.advance(2_000);
    registry.ensure(&k).await;
    assert_eq!(owner.reads(), 3);
}

/// Catches: alarming on the first two failed quota reads or counting skipped reads.
#[tokio::test]
async fn retry_warning_starts_on_third_actual_transient_read() {
    let (clock, owner, registry) = setup(|_| {});
    let k = key("retry-display");
    registry.ensure(&k).await;
    clock.advance(CADENCE_MS);
    for (index, error) in [
        QuotaError::Network("offline".into()),
        QuotaError::RateLimited {
            retry_after_secs: Some(120),
        },
        QuotaError::Network("offline again".into()),
    ]
    .into_iter()
    .enumerate()
    {
        owner.answer(Err(error));
        let view = registry.ensure(&k).await;
        assert_eq!(view.retry_warning, index == 2, "failure {}", index + 1);
        assert!(view.snapshot.is_some(), "keep the last credits reading");
        assert_eq!(
            serde_json::to_value(&view).unwrap()["retry_warning"],
            index == 2
        );
        for _ in 0..4 {
            assert_eq!(registry.ensure(&k).await.retry_warning, index == 2);
        }
        assert_eq!(owner.reads(), index + 2, "backoff reads must be skipped");
        clock.advance(600_000);
    }
    registry.ensure(&k).await;
    assert!(
        !registry.get(&k).retry_warning,
        "successful read resets the series"
    );
    clock.advance(CADENCE_MS);
    owner.answer(Err(QuotaError::Network("new series".into())));
    assert!(!registry.ensure(&k).await.retry_warning);
}

/// Catches: freshness hiding the third failed manual read even though no read recovered.
#[tokio::test]
async fn forced_read_warning_does_not_wait_for_cached_quota_to_expire() {
    let (clock, owner, registry) = setup(|_| {});
    let k = key("forced-retry-display");
    registry.ensure(&k).await;
    // Respect the refresh dedup interval after the initial successful read.
    for (index, elapsed) in [60_000, 60_000, 120_000].into_iter().enumerate() {
        clock.advance(elapsed);
        owner.answer(Err(QuotaError::Network("offline".into())));
        let view = registry.refresh(&k).await.unwrap();
        assert_eq!(view.state, QuotaState::Fresh);
        assert_eq!(view.retry_warning, index == 2);
    }
    assert_eq!(owner.reads(), 4);
}

/// Catches: passive recovery retaining a prior warning, or an old observation
/// falsely clearing a genuine run of failed quota reads.
#[tokio::test]
async fn newer_passive_quota_resets_retry_display_without_shortening_backoff() {
    let (clock, owner, registry) = setup(|_| {});
    let k = key("passive-retry-display");
    registry.ensure(&k).await;
    clock.advance(CADENCE_MS);
    for _ in 0..3 {
        owner.answer(Err(QuotaError::Network("offline".into())));
        registry.ensure(&k).await;
        clock.advance(600_000);
    }
    owner.answer(Err(QuotaError::Network("still offline".into())));
    assert!(registry.ensure(&k).await.retry_warning);
    assert!(!registry.observe(&k, snapshot(T0 - 1, 1.0, QuotaSource::Passive)));
    assert!(registry.get(&k).retry_warning);
    // Newer than the stored value, but still stale: freshness cannot hide an early read.
    assert!(registry.observe(
        &k,
        snapshot(clock.now_ms() - CADENCE_MS - 1, 12.0, QuotaSource::Passive)
    ));
    let recovered = registry.get(&k);
    assert!(!recovered.retry_warning);
    assert!(matches!(recovered.state, QuotaState::Backoff { .. }));
    let reads = owner.reads();
    registry.ensure(&k).await;
    assert_eq!(
        owner.reads(),
        reads,
        "passive recovery must not force another read"
    );
}

/// Catches: delayed login/schema errors accidentally hidden by transient tolerance.
#[tokio::test]
async fn auth_and_contract_failures_remain_immediate_without_retry_warning() {
    for error in [
        QuotaError::Auth("401".into()),
        QuotaError::Contract("changed".into()),
    ] {
        let (clock, owner, registry) = setup(|_| {});
        let k = key("immediate");
        registry.ensure(&k).await;
        for _ in 0..2 {
            clock.advance(600_000);
            owner.answer(Err(QuotaError::Network("offline".into())));
            registry.ensure(&k).await;
        }
        clock.advance(600_000);
        owner.answer(Err(error));
        let view = registry.ensure(&k).await;
        assert!(matches!(
            view.state,
            QuotaState::AuthInvalid | QuotaState::ContractError { .. }
        ));
        assert!(!view.retry_warning);
        clock.advance(600_000);
        *owner.fingerprint.lock() = Some("login-2".into());
        owner.answer(Err(QuotaError::Network("new series".into())));
        let new_series = registry.ensure(&k).await;
        assert_eq!(
            owner.reads(),
            5,
            "the new transient read must actually happen"
        );
        assert!(
            !new_series.retry_warning,
            "non-transient failure breaks the series"
        );
    }
}

/// Catches: background reads for keys whose tabs are closed.
#[tokio::test]
async fn unbound_key_is_not_scheduled() {
    let (clock, owner, registry) = setup(|_| {});
    registry.observe(
        &key("other"),
        snapshot(T0 - 2 * CADENCE_MS, 1.0, QuotaSource::Passive),
    );
    registry.bind("tab-1", key("bound"));
    registry.tick(&[]).await;
    assert_eq!(owner.reads(), 1, "only the bound key is read");
    registry.unbind("tab-1");
    clock.advance(CADENCE_MS);
    registry.tick(&[]).await;
    assert_eq!(owner.reads(), 1);
}

/// Catches: an older passive value (old rollout) replacing a newer read.
#[tokio::test]
async fn older_observation_never_replaces_a_newer_value() {
    let (_, _, registry) = setup(|_| {});
    let k = key("~/.codex");
    assert!(registry.observe(&k, snapshot(T0, 20.0, QuotaSource::Active)));
    assert!(!registry.observe(&k, snapshot(T0 - 60_000, 5.0, QuotaSource::Passive)));
    let used = registry.get(&k).snapshot.unwrap().windows[0].used_percent;
    assert!((used - 20.0).abs() < f64::EPSILON);
}

/// Catches: a changed response schema still shown as the old number.
#[tokio::test]
async fn contract_error_hides_the_stale_value() {
    let (clock, owner, registry) = setup(|_| {});
    let k = key("default");
    registry.ensure(&k).await;
    clock.advance(CADENCE_MS);
    owner.answer(Err(QuotaError::Contract("missing five_hour".into())));
    let view = registry.ensure(&k).await;
    assert!(view.snapshot.is_none());
    assert!(matches!(view.state, QuotaState::ContractError { .. }));
}

/// Catches: the legacy API_CACHE re-seeding a key that holds a contract verdict, which
/// clears the verdict and returns the old quota as a success.
#[tokio::test]
async fn legacy_cache_seeds_only_an_empty_entry() {
    let (clock, owner, registry) = setup(|_| {});
    let k = key("default");
    assert!(
        registry.accepts_legacy_seed(&k),
        "a never-read key is empty"
    );
    registry.ensure(&k).await;
    clock.advance(CADENCE_MS);
    owner.answer(Err(QuotaError::Contract("missing five_hour".into())));
    registry.ensure(&k).await;
    assert!(
        !registry.accepts_legacy_seed(&k),
        "a contract verdict must not be overwritten from the legacy cache"
    );
}

/// Catches: a weekly window shown as five-hour because a provider calls it "primary",
/// or a durationless percentage mislabeled as a credit quantity.
/// Codex reported its 10080-minute window as `primary` on 2026-11-12.
#[test]
fn windows_are_classified_by_duration_not_field_name() {
    let codex_primary = QuotaWindow::from_duration(13.0, Some(10_080 * 60), None, None).unwrap();
    assert_eq!(
        (codex_primary.kind, codex_primary.label.as_str()),
        (WindowKind::Weekly, "7d")
    );
    for (seconds, kind) in [
        (3 * HOUR, WindowKind::FiveHour),
        (8 * HOUR, WindowKind::FiveHour),
        (8 * HOUR + 1, WindowKind::Other),
        (5 * DAY, WindowKind::Weekly),
        (9 * DAY + 1, WindowKind::Other),
        (30 * DAY, WindowKind::Monthly),
    ] {
        assert_eq!(classify(Some(seconds)), kind, "{seconds} s");
    }
    let usage = QuotaWindow::from_duration(26.0, None, None, None).unwrap();
    assert_eq!(
        (usage.kind, usage.label.as_str()),
        (WindowKind::Other, "usage")
    );
    assert!(QuotaWindow::from_duration(f64::NAN, Some(18_000), None, None).is_none());
}

/// Catches a newly bound or unbound session remaining stale in frontend stores.
#[test]
fn binding_changes_publish_in_order_without_duplicates() {
    let (_, _, registry) = setup(|_| {});
    let mut changes = registry.subscribe_bindings();
    let first = key("first");
    let second = key("second");
    registry.bind("session", first.clone());
    assert_eq!(registry.get(&first).session_ids, vec!["session"]);
    registry.bind("session", first.clone());
    registry.bind("session", second.clone());
    registry.unbind("session");
    assert_eq!(registry.get(&second).session_ids, Vec::<String>::new());
    registry.unbind("session");
    assert_eq!(changes.try_recv().unwrap().key, Some(first));
    assert_eq!(changes.try_recv().unwrap().key, Some(second));
    assert_eq!(changes.try_recv().unwrap().key, None);
    assert!(changes.try_recv().is_err());
}

// Catches a new passive window discarding independently timed active details.
#[test]
fn passive_snapshot_keeps_previous_active_detail() {
    let key = key("detail-merge");
    let registry = QuotaRegistry::default();
    let mut active = snapshot(100, 41.0, QuotaSource::Active);
    let response: crate::claude_usage::UsageApiResponse =
        serde_json::from_str(include_str!("fixtures/anthropic-usage.json")).unwrap();
    active.detail = Some(QuotaDetail::Claude {
        observed_at_ms: 100,
        response,
    });
    assert!(registry.observe(&key, active));
    assert!(registry.observe(&key, snapshot(200, 42.0, QuotaSource::Passive)));
    let current = registry.get(&key).snapshot.unwrap();
    assert_eq!(current.windows[0].used_percent, 42.0);
    assert!(matches!(
        current.detail,
        Some(QuotaDetail::Claude {
            observed_at_ms: 100,
            ..
        })
    ));
}

// Catches an active read arriving after a newer passive window losing its detail.
#[test]
fn older_window_can_supply_newer_active_detail() {
    let key = key("detail-order");
    let registry = QuotaRegistry::default();
    registry.observe(&key, snapshot(300, 42.0, QuotaSource::Passive));
    let mut active = snapshot(200, 41.0, QuotaSource::Active);
    active.detail = Some(QuotaDetail::Claude {
        observed_at_ms: 200,
        response: serde_json::from_str(include_str!("fixtures/anthropic-usage.json")).unwrap(),
    });
    assert!(registry.observe(&key, active.clone()));
    let current = registry.get(&key).snapshot.unwrap();
    assert_eq!(current.windows[0].used_percent, 42.0);
    assert_eq!(current.detail, active.detail);
    active.detail = Some(QuotaDetail::Claude {
        observed_at_ms: 100,
        response: crate::claude_usage::UsageApiResponse::default(),
    });
    assert!(!registry.observe(&key, active));
    assert_eq!(registry.get(&key).snapshot.unwrap().detail, current.detail);
}

fn recorded_quota() -> crate::codex_usage::CodexUsageApiResponse {
    let mut body: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/openai-codex-usage.json")).unwrap();
    body["additional_rate_limits"] = serde_json::json!([]);
    serde_json::from_value(body).unwrap()
}

// Catches dashboard/session callers bypassing the shared default credential
// owner and losing flags that are not represented by normalized windows.
#[tokio::test]
async fn registry_and_codex_consumers_share_details() {
    use crate::codex_usage::{CodexUsageApiResponse, session_quota};
    use std::sync::Arc;
    struct Owner(Arc<AtomicUsize>);
    impl QuotaOwner for Owner {
        fn owner(&self) -> &'static str {
            "codex-cli"
        }
        fn unavailable_reason(&self, key: &SubscriptionKey) -> Option<&'static str> {
            key.profile.as_ref().map(|_| "profile not supported")
        }
        fn read<'a>(
            &'a self,
            _: &'a SubscriptionKey,
        ) -> BoxFuture<'a, Result<QuotaSnapshot, QuotaError>> {
            Box::pin(async move {
                self.0.fetch_add(1, Ordering::SeqCst);
                let response: CodexUsageApiResponse = recorded_quota();
                let now = SystemClock.now_ms();
                Ok(QuotaSnapshot {
                    windows: vec![],
                    detail: Some(QuotaDetail::Codex {
                        observed_at_ms: now,
                        response,
                    }),
                    plan: None,
                    credits: None,
                    account: None,
                    observed_at_ms: now,
                    source: QuotaSource::Active,
                })
            })
        }
    }
    let registry = QuotaRegistry::default();
    let calls = Arc::new(AtomicUsize::new(0));
    registry.register_owner(Arc::new(Owner(calls.clone())));
    let key = SubscriptionKey::new("codex-cli", "openai-codex", "/fixture/codex");
    registry.ensure(&key).await;
    let expected: CodexUsageApiResponse = recorded_quota();
    assert_eq!(
        session_quota(&registry, "/fixture/codex", None)
            .await
            .unwrap(),
        expected
    );
    assert_eq!(
        session_quota(&registry, "/fixture/codex", None)
            .await
            .unwrap(),
        expected
    );
    let error = session_quota(&registry, "/fixture/codex", Some("work"))
        .await
        .unwrap_err();
    assert!(error.contains("profile not supported"), "{error}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

// N2 backend/store inventory contract: scope, identity and diagnostics are observable wire data.
#[tokio::test]
async fn account_inventory_preserves_identity_scope_and_diagnostics() {
    let (clock, _, registry) = setup(|_| {});
    let active = key("/active");
    let inactive = key("/inactive");
    registry.bind("active-pty", active.clone());
    registry.tick(&[active.clone(), inactive.clone()]).await;
    registry.unbind("active-pty");
    assert_eq!(
        registry
            .all()
            .iter()
            .map(|view| (
                view.key.credential.clone(),
                view.used_this_launch,
                view.last_attempt_ms,
                view.snapshot.is_some(),
                view.session_ids.clone(),
            ))
            .collect::<Vec<_>>(),
        vec![
            ("/active".into(), true, Some(T0), true, vec![]),
            ("/inactive".into(), false, None, false, vec![]),
        ]
    );
    let mut changes = registry.subscribe();
    clock.advance(CADENCE_MS);
    registry.publish_time_changes();
    let aged = changes.try_recv().unwrap();
    assert_eq!((aged.key, aged.state), (active.clone(), QuotaState::Stale));
    assert_eq!(registry.get(&active).last_attempt_ms, Some(T0));

    let codex = SubscriptionKey::new("codex-cli", "openai-codex", "/codex");
    let mut ego = SubscriptionKey::new("ego", "openai", "/ego");
    ego.connection = Some("account-a".into());
    let mut reading = snapshot(T0, 40.0, QuotaSource::Active);
    reading.account = Some("verified-account".into());
    reading.credits = Some("4478.4219930000".into());
    registry.observe(&codex, reading.clone());
    registry.observe(&ego, reading.clone());
    registry.bind("codex-pty", codex.clone());
    let merged = registry.account(&ego).unwrap();
    assert_eq!(
        (
            merged.aliases.len(),
            merged.view.used_this_launch,
            merged.view.session_ids,
            merged.view.snapshot.unwrap().credits
        ),
        (
            2,
            true,
            vec!["codex-pty".to_owned()],
            Some("4478.4219930000".into())
        )
    );
    let other = SubscriptionKey::new("codex-cli", "openai-codex", "/different");
    reading.account = Some("different-account".into());
    registry.observe(&other, reading.clone());
    assert_eq!(registry.account(&other).unwrap().aliases.len(), 1);

    // T7: retry times are relative to the current clock, so no row filters to None.
    let now = clock.now_ms();
    for (error, code, message, retry) in [
        (
            QuotaError::Auth("HTTP 401".into()),
            "auth_invalid",
            "HTTP 401",
            None,
        ),
        (
            QuotaError::CredentialExpired,
            "credential_expired",
            "Saved access has expired; waiting for the owning agent to renew it",
            None,
        ),
        (
            QuotaError::SourceUnavailable {
                reason: "unsupported_api_key".into(),
                message: "API key has no subscription quota".into(),
            },
            "unsupported_api_key",
            "API key has no subscription quota",
            Some(now + CADENCE_MS),
        ),
        (
            QuotaError::Unavailable("No quota source".into()),
            "no_quota_source",
            "No quota source",
            Some(now + CADENCE_MS),
        ),
        (
            QuotaError::Network("offline".into()),
            "network",
            "offline",
            Some(now + 60_000),
        ),
        (
            QuotaError::RateLimited {
                retry_after_secs: Some(3600),
            },
            "rate_limited",
            "Provider rate limit; waiting for retry time",
            Some(now + 3_600_000),
        ),
        (
            QuotaError::Contract("changed schema".into()),
            "contract_error",
            "changed schema",
            Some(now + CADENCE_MS),
        ),
    ] {
        registry.mutate(&codex, |entry| {
            *entry = policy::Entry {
                snapshot: Some(snapshot(T0, 50.0, QuotaSource::Active)),
                ..Default::default()
            };
            policy::apply(entry, Err(error), now, CADENCE_MS, None);
            true
        });
        let output = registry.get(&codex);
        assert_eq!(
            (
                output.reason_code.as_deref(),
                output.message.as_deref(),
                output.last_attempt_ms,
                output.retry_at_ms
            ),
            (Some(code), Some(message), Some(now), retry)
        );
    }
}

fn passive_account(registry: &QuotaRegistry, key: &SubscriptionKey) -> Option<String> {
    let view = registry.account(key).unwrap().view;
    assert_eq!(view.state, QuotaState::Fresh, "{view:?}");
    view.snapshot.unwrap().account
}

// Catches F2 and the structural T7 sub-test: a token refresh wiped the proven
// account, and an account switch kept attributing passive readings to the old one.
#[tokio::test]
async fn passive_readings_keep_identity_across_token_refresh_not_account_switch() {
    let (clock, owner, registry) = setup(|o| {
        o.account = Some("account-a".into());
        *o.identity.get_mut() = Some("identity-a".into());
    });
    let k = key("/codex");
    registry.ensure(&k).await;

    *owner.fingerprint.lock() = Some("login-2".into());
    clock.advance(CADENCE_MS);
    *owner.observed.lock() = Some(snapshot(clock.now_ms(), 41.0, QuotaSource::Passive));
    registry.ensure(&k).await;
    let after_refresh = passive_account(&registry, &k);

    *owner.identity.lock() = Some("identity-b".into());
    clock.advance(CADENCE_MS);
    *owner.observed.lock() = Some(snapshot(clock.now_ms(), 42.0, QuotaSource::Passive));
    registry.ensure(&k).await;
    let after_switch = passive_account(&registry, &k);

    assert_eq!(
        (after_refresh, after_switch, owner.reads()),
        (Some("account-a".into()), None, 1)
    );
}

// Catches F1: a re-login during an active read turned a good reading into
// `no_quota_source` with a cadence backoff that also blocked refresh.
#[tokio::test]
async fn relogin_during_read_keeps_reading_without_backoff_or_identity() {
    let (clock, owner, registry) = setup(|o| {
        o.account = Some("account-a".into());
        *o.identity.get_mut() = Some("identity-a".into());
        *o.relogin_during_read.get_mut() = Some(("login-2".into(), "identity-b".into()));
    });
    let k = key("/codex");
    let view = registry.ensure(&k).await;
    clock.advance(CADENCE_MS);
    *owner.observed.lock() = Some(snapshot(clock.now_ms(), 41.0, QuotaSource::Passive));
    registry.ensure(&k).await;
    assert_eq!(
        (
            view.state,
            view.reason_code,
            view.retry_at_ms,
            view.snapshot.and_then(|s| s.account),
            passive_account(&registry, &k),
        ),
        (
            QuotaState::Fresh,
            None,
            None,
            Some("account-a".into()),
            None
        )
    );
}

/// Catches: passive recovery erasing a cooldown diagnostic or showing an outage
/// over a reading newer than the failed request, including after that reading ages.
#[tokio::test]
async fn backoff_diagnostics_survive_passive_recovery() {
    let (clock, owner, registry) = setup(|_| {});
    let k = key("backoff-diagnostic");
    owner.answer(Err(QuotaError::RateLimited {
        retry_after_secs: Some(3600),
    }));
    let retry = T0 + 3_600_000;
    for (observed, expected) in [
        (None, QuotaState::Backoff { until_ms: retry }),
        (Some(T0), QuotaState::Backoff { until_ms: retry }),
        (Some(T0 + 1), QuotaState::Stale),
        (Some(T0 + 600_000), QuotaState::Fresh),
    ] {
        if let Some(observed) = observed {
            registry.observe(&k, snapshot(observed, 12.0, QuotaSource::Passive));
        } else {
            registry.ensure(&k).await;
            clock.advance(600_000);
        }
        let view = registry.ensure(&k).await;
        assert_eq!(
            (
                view.state,
                view.reason_code.as_deref(),
                view.message.as_deref(),
                view.retry_at_ms
            ),
            (
                expected,
                Some("rate_limited"),
                Some("Provider rate limit; waiting for retry time"),
                Some(retry)
            )
        );
    }
    assert_eq!(registry.get(&k).last_attempt_ms, Some(T0));
    clock.advance(3_000_000);
    let recovered = registry.ensure(&k).await;
    assert_eq!(
        (
            recovered.state,
            recovered.reason_code,
            recovered.message,
            recovered.retry_at_ms
        ),
        (QuotaState::Fresh, None, None, None)
    );

    for error in [
        QuotaError::CredentialExpired,
        QuotaError::Auth("HTTP 401".into()),
    ] {
        let (_, owner, registry) = setup(|_| {});
        let failed = key("expired-backoff-recovery");
        owner.answer(Err(QuotaError::RateLimited {
            retry_after_secs: Some(3600),
        }));
        registry.ensure(&failed).await;
        // Consume the expired cooldown with a different active failure.
        owner.clock.advance(3_600_000);
        owner.answer(Err(error));
        let failure = registry.ensure(&failed).await;
        assert_eq!(failure.retry_at_ms, None);
        registry.observe(
            &failed,
            snapshot(owner.clock.now_ms() + 1, 21.0, QuotaSource::Passive),
        );
        let recovered = registry.get(&failed);
        assert_eq!(
            (
                recovered.state,
                recovered.reason_code,
                recovered.message,
                recovered.retry_at_ms,
            ),
            (QuotaState::Fresh, None, None, None)
        );
    }

    let inventory = key("inventory-recovery");
    owner.answer(Err(QuotaError::RateLimited {
        retry_after_secs: Some(3600),
    }));
    registry.ensure(&inventory).await;
    let inventory_retry = clock.now_ms() + 3_600_000;
    registry.account_metadata(&inventory, Some(1), None, false);
    assert_eq!(
        registry.get(&inventory).reason_code.as_deref(),
        Some("credential_missing")
    );
    registry.account_metadata(&inventory, Some(1), None, true);
    let recovered = registry.ensure(&inventory).await;
    assert_eq!(
        (
            recovered.state,
            recovered.reason_code.as_deref(),
            recovered.message.as_deref(),
            recovered.retry_at_ms,
        ),
        (
            QuotaState::Backoff {
                until_ms: inventory_retry
            },
            Some("provider_cooldown"),
            Some("Provider cooldown; waiting for retry time"),
            Some(inventory_retry),
        )
    );
    clock.advance(3_600_000);
    registry.account_metadata(&inventory, Some(1), None, false);
    registry.account_metadata(&inventory, Some(1), None, true);
    let recovered = registry.get(&inventory);
    assert_eq!(
        (
            recovered.reason_code,
            recovered.message,
            recovered.retry_at_ms
        ),
        (None, None, None)
    );

    let restored = key("restored-diagnostic");
    registry.restore_backoff(&restored, clock.now_ms() + 3_600_000);
    registry.observe(
        &restored,
        snapshot(clock.now_ms(), 20.0, QuotaSource::Passive),
    );
    clock.advance(CADENCE_MS);
    let view = registry.get(&restored);
    assert_eq!(
        (
            view.state,
            view.reason_code.as_deref(),
            view.message.as_deref()
        ),
        (
            QuotaState::Stale,
            Some("restored_backoff"),
            Some("Saved provider cooldown; waiting for retry time")
        )
    );
}

/// Catches: forced checks silently returning an inventory error without an attempt.
#[tokio::test]
async fn forced_inventory_refresh_attempts_read_or_explains_unavailable() {
    for (reason, error, expected_reason, expected_message, attempted) in [
        ("credential_expired", None, None, None, true),
        (
            "credential_expired",
            Some(QuotaError::CredentialExpired),
            Some("credential_expired"),
            Some("Saved access has expired; waiting for the owning agent to renew it"),
            true,
        ),
        (
            "api_key",
            None,
            Some("api_key"),
            Some("This account uses an API key; subscription quota is not available"),
            false,
        ),
        (
            "no_quota_source",
            None,
            Some("no_quota_source"),
            Some("This account has no supported quota source"),
            false,
        ),
        (
            "credential_missing",
            None,
            Some("credential_missing"),
            Some("No saved credential is present for this configured account"),
            false,
        ),
    ] {
        let (clock, owner, registry) = setup(|_| {});
        let k = key("inventory-check");
        registry.account_metadata(&k, Some(1), Some(reason), true);
        if let Some(error) = error {
            owner.answer(Err(error));
        }
        // Scheduled reads must not turn inventory discovery into background polling.
        assert_eq!(registry.ensure(&k).await.last_attempt_ms, None);
        let checked = registry.refresh(&k).await.unwrap();
        assert_eq!(
            (
                checked.last_attempt_ms,
                checked.reason_code.as_deref(),
                checked.message.as_deref(),
                checked.snapshot.as_ref().map(|s| s.windows[0].used_percent),
            ),
            (
                attempted.then_some(T0),
                expected_reason,
                expected_message,
                expected_reason.is_none().then_some(40.0),
            )
        );
        if expected_reason.is_none() {
            clock.advance(CADENCE_MS);
            let scheduled = registry.ensure(&k).await;
            assert_eq!(
                (scheduled.state, scheduled.last_attempt_ms),
                (QuotaState::Fresh, Some(T0 + CADENCE_MS))
            );
        }
    }
}
