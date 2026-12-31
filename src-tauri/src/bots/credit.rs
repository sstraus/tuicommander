//! Known credit of the ego accounts, from the quota that TUIC already holds. Reading it never
//! contacts a provider.
use crate::provider_quota::{QuotaState, QuotaView, WindowKind};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Credit {
    /// Percent left in the window that ends first for the bot.
    pub(super) left: f64,
    pub(super) window: WindowKind,
}

/// The vendor whose account serves an ego model, which is written `route/model`.
pub(super) fn vendor(model: &str) -> &str {
    match model.split_once('/').map_or(model, |(route, _)| route) {
        "openai-codex" => "openai",
        "xai-oauth" => "xai",
        "minimax-oauth" => "minimax",
        route => route,
    }
}

/// The credit that ego would spend for each vendor. A vendor without a known value is absent.
pub(super) fn by_vendor(views: &[QuotaView], home: &str, now_ms: i64) -> BTreeMap<String, Credit> {
    let mut accounts = BTreeMap::<&str, Vec<&QuotaView>>::new();
    for view in views {
        let key = &view.key;
        if key.owner == "ego" && key.credential == home && key.connection.is_some() {
            accounts.entry(&key.provider).or_default().push(view);
        }
    }
    accounts
        .into_iter()
        .filter_map(|(provider, accounts)| {
            let account = match accounts.as_slice() {
                [only] => only,
                // ego uses the account with the lowest number; without all numbers TUIC
                // cannot tell which one that is.
                several => {
                    several
                        .iter()
                        .map(|view| Some((view.account_number?, view)))
                        .collect::<Option<Vec<_>>>()?
                        .into_iter()
                        .min_by_key(|(number, _)| *number)?
                        .1
                }
            };
            Some((provider.to_owned(), of_account(account, now_ms)?))
        })
        .collect()
}

fn of_account(view: &QuotaView, now_ms: i64) -> Option<Credit> {
    if !matches!(
        view.state,
        QuotaState::Fresh | QuotaState::Stale | QuotaState::Backoff { .. }
    ) {
        return None;
    }
    let windows = &view.snapshot.as_ref()?.windows;
    windows
        .iter()
        // A window of one model says nothing about the account.
        .filter(|window| window.model.is_none())
        .map(|window| {
            let reset = window
                .resets_at
                .as_deref()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| at.timestamp_millis() <= now_ms);
            Credit {
                left: if reset {
                    100.0
                } else {
                    (100.0 - window.used_percent).max(0.0)
                },
                window: window.kind,
            }
        })
        .min_by(|a, b| a.left.total_cmp(&b.left))
}
