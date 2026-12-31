//! Pure freshness and failure policy, shared by every quota owner.
//!
//! No clock, lock or IO here: the registry passes `now_ms` in, so every rule
//! below is testable with plain values.

use super::{Fingerprint, QuotaError, QuotaSnapshot, QuotaState};

/// Minimum cooldown after a 429; an explicit longer provider cooldown is authoritative.
pub(crate) const RATE_LIMIT_MIN_SECS: u64 = 120;
/// First and maximum cooldown after a network failure, in seconds.
pub(crate) const NETWORK_FIRST_SECS: u64 = 60;
pub(crate) const NETWORK_MAX_SECS: u64 = 600;

/// Auth state of a key after a 401/403.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum AuthBlock {
    /// No auth failure recorded.
    #[default]
    Clear,
    /// Blocked; the owner had no fingerprint at the failure.
    Blocked,
    /// Blocked at this credential fingerprint; a different one unblocks.
    BlockedAt(Fingerprint),
}

impl AuthBlock {
    pub(crate) fn is_blocked(&self) -> bool {
        !matches!(self, Self::Clear)
    }
}

/// Everything the registry knows about one subscription key.
#[derive(Debug, Clone, Default)]
pub(crate) struct Entry {
    pub snapshot: Option<QuotaSnapshot>,
    pub used_this_launch: bool,
    pub account_number: Option<u64>,
    pub inventory_reason: Option<String>,
    pub last_attempt_ms: Option<u64>,
    pub reason_code: Option<String>,
    pub message: Option<String>,
    // Identity is retained only while this owner's credential fingerprint is unchanged.
    pub identity: Option<(String, Fingerprint, u64)>,
    pub published: Option<super::QuotaView>,
    /// No active read before this wall-clock instant (ms since the epoch).
    pub backoff_until_ms: Option<u64>,
    pub network_failures: u32,
    /// Actual consecutive transient reads, not scheduler skips or view refreshes.
    pub transient_failures: u32,
    pub auth: AuthBlock,
    pub contract_error: Option<String>,
    pub unavailable: Option<String>,
    pub last_forced_ms: Option<u64>,
}

/// What an active read is allowed to do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadDecision {
    Skip,
    Read,
    /// Blocked by an auth failure: read only if the credential changed.
    CheckFingerprint,
}

pub(crate) fn is_fresh(entry: &Entry, now_ms: u64, cadence_ms: u64) -> bool {
    entry
        .snapshot
        .as_ref()
        .is_some_and(|s| now_ms.saturating_sub(s.observed_at_ms) < cadence_ms)
}

fn in_backoff(entry: &Entry, now_ms: u64) -> bool {
    entry.backoff_until_ms.is_some_and(|until| now_ms < until)
}

pub(crate) fn decide(entry: &Entry, now_ms: u64, cadence_ms: u64, force: bool) -> ReadDecision {
    if in_backoff(entry, now_ms) {
        return ReadDecision::Skip;
    }
    if entry.auth.is_blocked() {
        return ReadDecision::CheckFingerprint;
    }
    if !force && is_fresh(entry, now_ms, cadence_ms) {
        return ReadDecision::Skip;
    }
    ReadDecision::Read
}

/// Newest value wins, whatever its source. Returns true when stored.
/// A newer value proves the credential works, so it clears an auth block
/// and a contract error; a running rate-limit cooldown still applies.
pub(crate) fn accept(entry: &mut Entry, mut snapshot: QuotaSnapshot) -> bool {
    if let Some(current) = entry.snapshot.as_ref() {
        let keep_current_detail = match (&current.detail, &snapshot.detail) {
            (Some(old), Some(new)) => old.observed_at_ms() > new.observed_at_ms(),
            (Some(_), None) => true,
            _ => false,
        };
        if current.observed_at_ms >= snapshot.observed_at_ms {
            if !keep_current_detail && let Some(detail) = snapshot.detail {
                let current = entry.snapshot.as_mut().expect("snapshot present");
                current.detail = Some(detail);
                entry.auth = AuthBlock::Clear;
                entry.contract_error = None;
                entry.unavailable = None;
                return true;
            }
            return false;
        }
        if keep_current_detail {
            snapshot.detail = current.detail.clone();
        }
    }
    entry.snapshot = Some(snapshot);
    clear_non_backoff_diagnostic(entry);
    entry.transient_failures = 0;
    entry.auth = AuthBlock::Clear;
    entry.contract_error = None;
    entry.unavailable = None;
    true
}

/// Recovery does not end an active-read cooldown or erase its cause.
pub(crate) fn clear_non_backoff_diagnostic(entry: &mut Entry) {
    if entry.backoff_until_ms.is_none() {
        entry.reason_code = None;
        entry.message = None;
    }
}

/// Passive readings may reuse a proven identity, never one from changed credentials.
pub(crate) fn observe_owner(
    entry: &mut Entry,
    observed: Option<QuotaSnapshot>,
    fingerprint: Option<Fingerprint>,
) -> bool {
    if entry
        .identity
        .as_ref()
        .is_some_and(|(_, saved, _)| Some(saved) != fingerprint.as_ref())
    {
        entry.identity = None;
        entry.snapshot = None;
    }
    let Some(mut snapshot) = observed else {
        return false;
    };
    if snapshot.account.is_none()
        && let Some((account, _, verified_at)) = &entry.identity
        && snapshot.observed_at_ms >= *verified_at
    {
        snapshot.account = Some(account.clone());
    }
    accept(entry, snapshot)
}

/// Record the outcome of one active read.
pub(crate) fn apply(
    entry: &mut Entry,
    result: Result<QuotaSnapshot, QuotaError>,
    now_ms: u64,
    cadence_ms: u64,
    fingerprint: Option<Fingerprint>,
) {
    entry.last_attempt_ms = Some(now_ms);
    entry.backoff_until_ms = entry.backoff_until_ms.filter(|until| *until > now_ms);
    let diagnostic = match &result {
        Ok(_) => None,
        Err(QuotaError::CredentialExpired) => Some((
            "credential_expired",
            "Saved access has expired; waiting for the owning agent to renew it".to_owned(),
        )),
        Err(QuotaError::Auth(message)) => Some(("auth_invalid", message.clone())),
        Err(QuotaError::Network(message)) => Some(("network", message.clone())),
        Err(QuotaError::Contract(message)) => Some(("contract_error", message.clone())),
        Err(QuotaError::Unavailable(message)) => Some(("no_quota_source", message.clone())),
        Err(QuotaError::SourceUnavailable { reason, message }) => {
            Some((reason.as_str(), message.clone()))
        }
        Err(QuotaError::RateLimited { .. }) => Some((
            "rate_limited",
            "Provider rate limit; waiting for retry time".to_owned(),
        )),
    };
    entry.reason_code = diagnostic.as_ref().map(|(code, _)| (*code).into());
    entry.message = diagnostic.map(|(_, message)| message);
    match result {
        Ok(snapshot) => {
            entry.backoff_until_ms = None;
            entry.network_failures = 0;
            entry.transient_failures = 0;
            entry.auth = AuthBlock::Clear;
            entry.contract_error = None;
            entry.unavailable = None;
            accept(entry, snapshot);
        }
        Err(QuotaError::RateLimited { retry_after_secs }) => {
            entry.transient_failures = entry.transient_failures.saturating_add(1);
            let secs = retry_after_secs
                .unwrap_or(RATE_LIMIT_MIN_SECS)
                .max(RATE_LIMIT_MIN_SECS);
            entry.backoff_until_ms = Some(now_ms.saturating_add(secs.saturating_mul(1000)));
        }
        Err(QuotaError::Auth(_)) => {
            entry.transient_failures = 0;
            entry.auth = fingerprint.map_or(AuthBlock::Blocked, AuthBlock::BlockedAt);
        }
        // No request was made: keep the last value (it ages to stale) and read
        // again once the agent has renewed its token.
        Err(QuotaError::CredentialExpired) => {
            entry.transient_failures = 0;
            entry.unavailable = Some("waiting for the agent to renew its login".into());
        }
        Err(QuotaError::Network(_)) => {
            entry.transient_failures = entry.transient_failures.saturating_add(1);
            entry.network_failures = entry.network_failures.saturating_add(1);
            let shift = (entry.network_failures - 1).min(4);
            let secs = (NETWORK_FIRST_SECS << shift).min(NETWORK_MAX_SECS);
            entry.backoff_until_ms = Some(now_ms.saturating_add(secs.saturating_mul(1000)));
        }
        Err(QuotaError::Contract(message)) => {
            entry.transient_failures = 0;
            // A changed schema must not keep showing an old number as current.
            entry.snapshot = None;
            entry.contract_error = Some(message);
            entry.backoff_until_ms = Some(now_ms + cadence_ms);
        }
        Err(QuotaError::Unavailable(reason))
        | Err(QuotaError::SourceUnavailable {
            message: reason, ..
        }) => {
            entry.transient_failures = 0;
            entry.snapshot = None;
            entry.auth = AuthBlock::Clear;
            entry.contract_error = None;
            entry.unavailable = Some(reason);
            entry.backoff_until_ms = Some(now_ms + cadence_ms);
        }
    }
}

pub(crate) fn state(entry: &Entry, now_ms: u64, cadence_ms: u64) -> QuotaState {
    if entry.auth.is_blocked() {
        return QuotaState::AuthInvalid;
    }
    if let Some(message) = &entry.contract_error {
        return QuotaState::ContractError {
            message: message.clone(),
        };
    }
    if is_fresh(entry, now_ms, cadence_ms) {
        return QuotaState::Fresh;
    }
    // A later observation recovers the reading, not permission to read actively.
    if entry.snapshot.as_ref().is_some_and(|snapshot| {
        entry
            .last_attempt_ms
            .is_none_or(|attempt| snapshot.observed_at_ms > attempt)
    }) {
        return QuotaState::Stale;
    }
    if let Some(until_ms) = entry.backoff_until_ms.filter(|until| now_ms < *until)
        && entry.unavailable.is_none()
    {
        return QuotaState::Backoff { until_ms };
    }
    if entry.snapshot.is_some() {
        return QuotaState::Stale;
    }
    QuotaState::Unavailable {
        reason: entry
            .unavailable
            .clone()
            .unwrap_or_else(|| "no value yet".into()),
    }
}
