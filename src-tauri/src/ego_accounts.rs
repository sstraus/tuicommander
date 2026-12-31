//! `ego auth status --json`: which numbered account of each provider is signed in.
//!
//! ego prints `{v, credentials:[{provider, connection, present, account,
//! quota_reason}]}`. The number is what `ego auth login PROVIDER --account N`
//! takes, so it is the only identity kept; the connection id stays in ego.
//! Nothing here reads a credential: ego reports presence and a local expiry.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Inventory {
    #[serde(default)]
    credentials: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    provider: Option<String>,
    account: Option<u32>,
    #[serde(default)]
    present: bool,
    quota_reason: Option<String>,
}

/// What a person needs to decide between nothing, Login and Renew.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EgoAccountState {
    SignedIn,
    /// ego's local check found the access token past its expiry. ego may still
    /// refresh it on its next run; Renew is offered, not demanded.
    Expired,
    /// The account is configured and ego holds no credential for it.
    Missing,
}

/// One numbered account of a provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EgoAccount {
    pub number: u32,
    pub state: EgoAccountState,
}

/// Accounts per provider, each list sorted by number.
///
/// A row without a provider or a number (a stored credential no configured
/// connection names) is dropped: `--account N` cannot address it.
pub(crate) fn parse(raw: &str) -> Result<BTreeMap<String, Vec<EgoAccount>>, serde_json::Error> {
    let inventory: Inventory = serde_json::from_str(raw)?;
    let mut accounts: BTreeMap<String, Vec<EgoAccount>> = BTreeMap::new();
    for row in inventory.credentials {
        let (Some(provider), Some(number)) = (row.provider, row.account) else {
            continue;
        };
        let state = if !row.present {
            EgoAccountState::Missing
        } else if row.quota_reason.as_deref() == Some("credential_expired") {
            EgoAccountState::Expired
        } else {
            EgoAccountState::SignedIn
        };
        accounts
            .entry(provider)
            .or_default()
            .push(EgoAccount { number, state });
    }
    for list in accounts.values_mut() {
        list.sort_by_key(|account| account.number);
    }
    Ok(accounts)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: an expired account read as signed in, a missing one read as
    // expired, an unnumbered orphan offered for `--account`, or accounts
    // listed in ego's connection-id order instead of by number.
    #[test]
    fn groups_numbered_accounts_by_provider_with_their_state() {
        // Shape recorded from ego's own status JSON contract test (ego 1529).
        let raw = r#"{"v":1,"credentials":[
            {"provider":"anthropic","connection":"zz","present":true,"account":2,"quota_reason":"credential_expired"},
            {"provider":"anthropic","connection":"aa","present":true,"account":1,"quota_reason":null},
            {"provider":"openai","connection":"key_absent","present":false,"account":1,"quota_reason":"api_key"},
            {"provider":"openai","connection":"key_present","present":true,"account":2,"quota_reason":"api_key"},
            {"connection":"orphan","present":true,"account":null,"quota_reason":"no_quota_source"}
        ]}"#;
        let expected = BTreeMap::from([
            (
                "anthropic".to_string(),
                vec![
                    EgoAccount {
                        number: 1,
                        state: EgoAccountState::SignedIn,
                    },
                    EgoAccount {
                        number: 2,
                        state: EgoAccountState::Expired,
                    },
                ],
            ),
            (
                "openai".to_string(),
                vec![
                    EgoAccount {
                        number: 1,
                        state: EgoAccountState::Missing,
                    },
                    EgoAccount {
                        number: 2,
                        state: EgoAccountState::SignedIn,
                    },
                ],
            ),
        ]);
        assert_eq!(parse(raw).unwrap(), expected);
    }
}
