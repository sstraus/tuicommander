//! Canonical, non-secret account inventory shared by every transport.
use super::*;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct QuotaAccount {
    #[serde(flatten)]
    pub view: QuotaView,
    /// Real credential sources, each with its independent access state.
    pub aliases: Vec<QuotaView>,
}

impl QuotaRegistry {
    pub(crate) fn accounts(&self) -> Vec<QuotaAccount> {
        let mut groups = std::collections::BTreeMap::<String, Vec<QuotaView>>::new();
        for view in self.all() {
            // Only these owners publish the same proven subscription identity.
            let codex = view.key.provider == "openai-codex"
                || (view.key.owner == "ego" && view.key.provider == "openai");
            let group = if codex
                && let Some(account) = view.snapshot.as_ref().and_then(|s| s.account.as_ref())
            {
                format!("codex:{account}")
            } else {
                format!(
                    "key:{}",
                    serde_json::to_string(&view.key).expect("key serializes")
                )
            };
            groups.entry(group).or_default().push(view);
        }
        let mut accounts: Vec<_> = groups
            .into_values()
            .map(|mut aliases| {
                aliases.sort_by(|a, b| a.key.cmp(&b.key));
                // Prefer a usable observation; never add balances from aliases together.
                let mut view = aliases
                    .iter()
                    .max_by_key(|view| {
                        (
                            matches!(view.state, QuotaState::Fresh),
                            view.snapshot.as_ref().map_or(0, |s| s.observed_at_ms),
                        )
                    })
                    .expect("nonempty group")
                    .clone();
                view.account_number = aliases.iter().find_map(|alias| alias.account_number);
                view.used_this_launch = aliases.iter().any(|alias| alias.used_this_launch);
                view.session_ids = aliases
                    .iter()
                    .flat_map(|alias| alias.session_ids.clone())
                    .collect();
                view.session_ids.sort();
                view.session_ids.dedup();
                QuotaAccount { view, aliases }
            })
            .collect();
        accounts.sort_by(|a, b| a.aliases[0].key.cmp(&b.aliases[0].key));
        accounts
    }

    pub(crate) fn account(&self, key: &SubscriptionKey) -> Option<QuotaAccount> {
        self.accounts()
            .into_iter()
            .find(|account| account.aliases.iter().any(|alias| &alias.key == key))
    }
}
