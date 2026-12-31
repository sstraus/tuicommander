//! Automatic decisions are evidence, never answers attributed to the Owner.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AutomaticAuthority {
    pub bot: Option<String>,
    pub run: Option<String>,
    pub effect: Option<String>,
    pub tool: String,
    pub rule: String,
    pub binding: Option<String>,
    pub revision: Option<i64>,
    pub repository: Option<String>,
    pub at_ms: i64,
}

pub(super) fn record_native(
    bot: &super::Bot,
    tools: &[String],
    rule: &str,
    arguments: &serde_json::Value,
) -> Result<(), super::BotError> {
    let mut conn = super::connect(&crate::db::path(crate::db::TUIC_DB))?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(super::store_error)?;
    let now = chrono::Utc::now().timestamp_millis();
    for tool in tools {
        let authority = AutomaticAuthority {
            bot: Some(bot.id.clone()),
            run: None,
            effect: None,
            tool: tool.clone(),
            rule: rule.into(),
            binding: bot.definition.current_session_binding.clone(),
            revision: None,
            repository: arguments
                .get("repository")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            at_ms: now,
        };
        super::history::append(
            &tx,
            &bot.id,
            bot.definition
                .current_session_binding
                .as_deref()
                .unwrap_or_default(),
            super::history::HistoryContent::AutomaticAuthority { authority },
            now,
        )?;
    }
    tx.commit().map_err(super::store_error)
}
