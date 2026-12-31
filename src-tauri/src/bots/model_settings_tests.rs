use super::*;
use crate::provider_quota::{
    QuotaRegistry, QuotaSnapshot, QuotaSource, QuotaWindow, SubscriptionKey,
};

const HOUR: i64 = 3600;
const NOW: i64 = 1_800_000_000_000;

fn window(used: f64, hours: i64, resets_at: Option<&str>, model: Option<&str>) -> QuotaWindow {
    QuotaWindow::from_duration(
        used,
        Some(hours * HOUR),
        resets_at.map(Into::into),
        model.map(Into::into),
    )
    .unwrap()
}

fn account(
    quota: &QuotaRegistry,
    provider: &str,
    name: &str,
    number: Option<u64>,
    windows: Vec<QuotaWindow>,
) {
    let mut key = SubscriptionKey::new("ego", provider, "/ego-home");
    key.connection = Some(name.into());
    quota.account_metadata(&key, number, None, true);
    let snapshot = QuotaSnapshot {
        windows,
        detail: None,
        plan: None,
        credits: None,
        account: None,
        observed_at_ms: NOW as u64,
        source: QuotaSource::Passive,
    };
    assert!(quota.observe(&key, snapshot));
}

// Contract: the credit of an account is what is left in its tightest window. Catches: a full
// week that hides an empty five-hour window, the window of one model, a window that ended,
// and an account that TUIC cannot name for sure.
#[test]
fn account_credit_is_the_tightest_window_that_still_runs() {
    let quota = QuotaRegistry::default();
    account(
        &quota,
        "anthropic",
        "main",
        None,
        vec![
            window(5.0, 168, None, None),
            window(70.0, 5, Some("2099-01-01T00:00:00Z"), None),
            window(99.0, 168, None, Some("opus")),
        ],
    );
    account(
        &quota,
        "openai",
        "main",
        Some(1),
        vec![window(90.0, 5, Some("2020-01-01T00:00:00Z"), None)],
    );
    account(
        &quota,
        "gemini",
        "a",
        None,
        vec![window(1.0, 168, None, None)],
    );
    account(
        &quota,
        "gemini",
        "b",
        Some(2),
        vec![window(1.0, 168, None, None)],
    );
    let known =
        |home: &str| serde_json::to_value(credit::by_vendor(&quota.all(), home, NOW)).unwrap();
    assert_eq!(
        known("/ego-home"),
        serde_json::json!({
            "anthropic": {"left": 30.0, "window": "five_hour"},
            "openai": {"left": 100.0, "window": "five_hour"},
        })
    );
    assert_eq!(known("/another-home"), serde_json::json!({}));
}
