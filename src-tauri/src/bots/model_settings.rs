//! Model and reasoning effort of a bot. A change is for the open session. A stored default
//! holds over a new session and a restart, and the default Auto selects the model when a
//! session opens.
use super::{
    credit::{self, Credit},
    runtime, *,
};
use crate::{
    AppState,
    acp::{schema, *},
    acp_chat::ChatAgent,
};
use std::{cmp::Ordering, collections::BTreeMap, sync::Arc};

const MODEL: &str = "model";
const EFFORT: &str = "thought_level";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Choice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredDefault {
    /// Select the model again when a session opens. `choice` then holds the last selection.
    #[serde(default)]
    auto: bool,
    choice: Choice,
    /// What the bot ran with before the user stored a default, for when it is removed.
    #[serde(default)]
    before: Choice,
}

/// A choice of the user that ends with `session`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionChoice {
    session: String,
    /// What the bot returns to.
    before: Choice,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelSettings {
    /// Each program has its own models.
    #[serde(default)]
    defaults: BTreeMap<ChatAgent, StoredDefault>,
    /// The last model that the bot used with each ego account. The vendor names the account,
    /// because ego uses one account of each vendor.
    #[serde(default)]
    used: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_choice: Option<SessionChoice>,
}

impl ModelSettings {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn choice_in(&self, session: &str) -> Option<&SessionChoice> {
        self.session_choice
            .as_ref()
            .filter(|choice| choice.session == session)
    }

    /// Whether Auto decides the model of `session`. A model that the user selected afterwards
    /// replaces it for that session only.
    fn auto_in(&self, agent: ChatAgent, session: &str) -> bool {
        self.defaults.get(&agent).is_some_and(|entry| entry.auto)
            && self.choice_in(session).is_none()
    }

    fn is_default(&self, agent: ChatAgent, session: &str, current: &Choice) -> bool {
        self.auto_in(agent, session)
            || self
                .defaults
                .get(&agent)
                .is_some_and(|entry| !entry.auto && entry.choice == *current)
    }

    /// Store `choice` as the default. It is then no longer a choice for one session.
    fn store(&mut self, agent: ChatAgent, session: &str, auto: bool, choice: Choice) {
        let before = match (self.defaults.remove(&agent), self.choice_in(session)) {
            (Some(stored), _) => stored.before,
            (None, Some(ended)) => ended.before.clone(),
            (None, None) => choice.clone(),
        };
        self.remember(agent, choice.model.as_deref());
        let stored = StoredDefault {
            auto,
            choice,
            before,
        };
        self.defaults.insert(agent, stored);
        self.session_choice = None;
    }

    fn choose_for(&mut self, session: &str, before: Choice) {
        if self.choice_in(session).is_none() {
            self.session_choice = Some(SessionChoice {
                session: session.into(),
                before,
            });
        }
    }

    fn remember(&mut self, agent: ChatAgent, model: Option<&str>) {
        if agent == ChatAgent::Ego
            && let Some(model) = model
        {
            self.used.insert(credit::vendor(model).into(), model.into());
        }
    }
}

/// One option of the session: its id, its current value and the values that it offers.
struct Offer {
    id: String,
    current: String,
    values: Vec<String>,
}

impl Offer {
    /// Programs name their options in their own way; the category is the same for all.
    fn find(options: &[schema::SessionConfigOption], category: &str) -> Option<Self> {
        options.iter().find_map(|option| {
            let option = serde_json::to_value(option).ok()?;
            if option["category"] != category {
                return None;
            }
            let mut values = Vec::new();
            for entry in option["options"].as_array()? {
                let group = entry["options"].as_array();
                for choice in group.map_or(std::slice::from_ref(entry), Vec::as_slice) {
                    values.extend(choice["value"].as_str().map(str::to_owned));
                }
            }
            Some(Self {
                id: option["configId"].as_str()?.into(),
                current: option["currentValue"].as_str()?.into(),
                values,
            })
        })
    }
}

fn current(options: &[schema::SessionConfigOption]) -> Choice {
    let value = |category| Offer::find(options, category).map(|offer| offer.current);
    Choice {
        model: value(MODEL),
        effort: value(EFFORT),
    }
}

pub(super) fn current_model(options: &[schema::SessionConfigOption]) -> Option<String> {
    current(options).model
}

/// What Auto selects for a new session, and why.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Pick {
    model: String,
    #[serde(flatten)]
    credit: Credit,
}

/// The model of the account with the most known credit: the one that the bot used last with
/// that account, else the first of the list. Nothing when no credit is known.
fn pick(
    offered: &[String],
    current: Option<&str>,
    used: &BTreeMap<String, String>,
    credits: &BTreeMap<String, Credit>,
) -> Option<Pick> {
    let present = current.map(credit::vendor);
    let mut best: Option<(&str, &str, Credit)> = None;
    for model in offered {
        let vendor = credit::vendor(model);
        let Some(credit) = credits.get(vendor) else {
            continue;
        };
        // On equal credit the bot stays on its account.
        let better =
            best.as_ref()
                .is_none_or(|(_, held, most)| match credit.left.total_cmp(&most.left) {
                    Ordering::Greater => true,
                    Ordering::Equal => present == Some(vendor) && *held != vendor,
                    Ordering::Less => false,
                });
        if better {
            best = Some((model, vendor, *credit));
        }
    }
    let (first, vendor, credit) = best?;
    let model = used
        .get(vendor)
        .filter(|model| offered.contains(model))
        .cloned()
        .unwrap_or_else(|| first.into());
    Some(Pick { model, credit })
}

fn credits(state: &AppState, bot: &Bot) -> BTreeMap<String, Credit> {
    let home = bot
        .definition
        .run_config
        .env
        .get("EGO_HOME")
        .cloned()
        .or_else(|| std::env::var("EGO_HOME").ok())
        .or_else(|| dirs::home_dir().map(|home| home.join(".ego").to_string_lossy().into_owned()));
    home.map_or_else(BTreeMap::new, |home| {
        credit::by_vendor(
            &state.provider_quota.all(),
            &home,
            crate::db::retention::now_ms(),
        )
    })
}

/// Set the model and the effort of `session` before it receives any prompt.
///
/// `model` is what the bot runs with when the user stored nothing: the model of its saved
/// settings, or in a rotation the model of the old session.
pub(super) async fn apply(
    state: &AppState,
    id: &str,
    connection: AcpConnectionId,
    session: &str,
    agent: ChatAgent,
    resumed: bool,
    model: Option<String>,
) -> Result<(), BotError> {
    let key = id.to_owned();
    let bot = runtime::db(move |path| get_at(path, &key)).await?;
    let settings = &bot.model_settings;
    // During a start or a rotation the binding is still the session that the user knows.
    let ended = bot
        .definition
        .current_session_binding
        .as_deref()
        .and_then(|binding| settings.choice_in(binding));
    let chosen = match (settings.defaults.get(&agent), ended) {
        (Some(stored), _) => {
            let mut choice = stored.choice.clone();
            if stored.auto
                && !resumed
                && runtime::offered_option(state, connection, session, MODEL)
                    .await?
                    .is_some()
                && let Some(offer) =
                    Offer::find(&session_options(state, connection, session)?, MODEL)
                && let Some(pick) = pick(
                    &offer.values,
                    choice.model.as_deref(),
                    &settings.used,
                    &credits(state, &bot),
                )
            {
                choice.model = Some(pick.model);
            }
            set_offered(state, id, connection, session, &choice).await?;
            true
        }
        (None, Some(ended)) => {
            set_offered(state, id, connection, session, &ended.before).await?;
            true
        }
        (None, None) => {
            runtime::apply_model(state, connection, session, model).await?;
            false
        }
    };
    // Without a choice of the user there is nothing to keep.
    if !chosen {
        return Ok(());
    }
    let now = current(&session_options(state, connection, session)?);
    change(id, move |settings| {
        settings.remember(agent, now.model.as_deref());
        if let Some(stored) = settings.defaults.get_mut(&agent)
            && stored.auto
            && now.model.is_some()
        {
            stored.choice.model = now.model;
        }
        // The resumed session has its earlier model again. A new session has another id.
        if resumed {
            settings.session_choice = None;
        }
    })
    .await?;
    Ok(())
}

/// Give `session`, a fork, the model and the effort of the session with `options`.
pub(super) async fn inherit(
    state: &AppState,
    id: &str,
    connection: AcpConnectionId,
    session: &str,
    options: &[schema::SessionConfigOption],
) -> Result<(), BotError> {
    set_offered(state, id, connection, session, &current(options)).await
}

/// Select `choice` as far as the session offers it. A model that the account lost must not
/// stop the bot; the window then shows the real one and **Set as default** is off.
async fn set_offered(
    state: &AppState,
    id: &str,
    connection: AcpConnectionId,
    session: &str,
    choice: &Choice,
) -> Result<(), BotError> {
    runtime::offered_option(state, connection, session, MODEL).await?;
    // The model comes first: it decides which efforts the program offers.
    for (category, value) in [(MODEL, &choice.model), (EFFORT, &choice.effort)] {
        let Some(value) = value else { continue };
        let options = session_options(state, connection, session)?;
        match Offer::find(&options, category) {
            Some(offer) if offer.current == *value => {}
            Some(offer) if offer.values.contains(value) => {
                set(state, connection, session, &offer.id, value).await?;
            }
            _ => {
                tracing::warn!(source="bots",bot_id=%id,category,%value,"The bot session does not offer the stored choice")
            }
        }
    }
    Ok(())
}

async fn set(
    state: &AppState,
    connection: AcpConnectionId,
    session: &str,
    option: &str,
    value: &str,
) -> Result<Vec<schema::SessionConfigOption>, BotError> {
    state
        .acp
        .set_config_option(
            connection,
            schema::SetSessionConfigOptionRequest::new(
                session.to_string(),
                schema::SessionConfigId::new(option),
                schema::SessionConfigOptionValue::id(schema::SessionConfigValueId::new(value)),
            ),
        )
        .await
        .map_err(runtime::acp_error)
}

fn session_options(
    state: &AppState,
    connection: AcpConnectionId,
    session: &str,
) -> Result<Vec<schema::SessionConfigOption>, BotError> {
    state
        .acp
        .snapshot(connection)
        .map_err(runtime::acp_error)?
        .attachments
        .into_iter()
        .find(|attachment| attachment.session_id.to_string() == session)
        .map(|attachment| attachment.config_options)
        .ok_or(BotError::NotFound)
}

async fn change(
    id: &str,
    change: impl FnOnce(&mut ModelSettings) + Send + 'static,
) -> Result<Bot, BotError> {
    let id = id.to_owned();
    runtime::db(move |path| {
        let mut conn = connect(path)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(store_error)?;
        let mut bot = read(&tx, &id)?;
        if bot.deleted_ms.is_some() {
            return Err(BotError::NotFound);
        }
        change(&mut bot.model_settings);
        tx.execute(
            "UPDATE bots SET document_json=?2 WHERE id=?1",
            params![id, serde_json::to_string(&bot).map_err(store_error)?],
        )
        .map_err(store_error)?;
        tx.commit().map_err(store_error)?;
        Ok(bot)
    })
    .await
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Command {
    Get {
        id: String,
    },
    SetModel {
        id: String,
        model: String,
    },
    SetEffort {
        id: String,
        effort: String,
    },
    /// Auto is always a stored default: it only acts when a session opens.
    SetAuto {
        id: String,
    },
    SetDefault {
        id: String,
        on: bool,
    },
}

impl Command {
    fn id(&self) -> &str {
        match self {
            Self::Get { id }
            | Self::SetModel { id, .. }
            | Self::SetEffort { id, .. }
            | Self::SetAuto { id }
            | Self::SetDefault { id, .. } => id,
        }
    }
}

/// What the session settings window shows besides the options of the session.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct View {
    /// Only ego chooses between accounts.
    auto_offered: bool,
    auto: bool,
    is_default: bool,
    /// The model that a session opened now gets from Auto. Absent when Auto is off, and when
    /// no credit is known: the bot then keeps its model.
    pick: Option<Pick>,
}

pub(crate) async fn execute(state: &Arc<AppState>, input: Command) -> Result<View, BotError> {
    let id = input.id().to_owned();
    // A start and a rotation also set the model; a choice made during one follows it.
    let lock = state.bots.lock(&id);
    let _guard = match &input {
        Command::Get { .. } => None,
        _ => Some(lock.lock().await),
    };
    let live = runtime::live_connection(state, &id).ok_or_else(|| BotError::InvalidInput {
        error: "the bot has no open session; send it a message first".into(),
    })?;
    let (connection, session) = (live.connection_id, live.session_id);
    let key = id.clone();
    let (mut bot, agent) = runtime::db(move |path| {
        let bot = get_at(path, &key)?;
        let agent = runtime::program_at(path, &bot)?;
        Ok((bot, agent))
    })
    .await?;
    let mut options = session_options(state, connection, &session)?;
    let before = current(&options);
    let offered = |options: &[schema::SessionConfigOption], category| {
        Offer::find(options, category).ok_or_else(|| BotError::InvalidInput {
            error: "the bot session does not offer this setting".into(),
        })
    };
    let auto = bot.model_settings.auto_in(agent, &session);
    match input {
        Command::Get { .. } => {}
        Command::SetModel { model, .. } => {
            let option = offered(&options, MODEL)?.id;
            options = set(state, connection, &session, &option, &model).await?;
            let session = session.clone();
            bot = change(&id, move |settings| {
                settings.remember(agent, before.model.as_deref());
                settings.remember(agent, Some(&model));
                settings.choose_for(&session, before);
            })
            .await?;
        }
        Command::SetEffort { effort, .. } => {
            let option = offered(&options, EFFORT)?.id;
            options = set(state, connection, &session, &option, &effort).await?;
            let session = session.clone();
            bot = change(&id, move |settings| {
                match settings.defaults.get_mut(&agent) {
                    // Auto selects only the model.
                    Some(stored) if auto => stored.choice.effort = Some(effort),
                    _ => settings.choose_for(&session, before),
                }
            })
            .await?;
        }
        Command::SetAuto { .. } => {
            if agent != ChatAgent::Ego {
                return Err(BotError::InvalidInput {
                    error: "only a bot on ego can choose between accounts".into(),
                });
            }
            let session = session.clone();
            bot = change(&id, move |settings| {
                settings.store(agent, &session, true, before);
            })
            .await?;
        }
        Command::SetDefault { on: true, .. } => {
            let session = session.clone();
            bot = change(&id, move |settings| {
                settings.store(agent, &session, auto, before);
            })
            .await?;
        }
        Command::SetDefault { on: false, .. } => {
            let session = session.clone();
            bot = change(&id, move |settings| {
                if let Some(stored) = settings.defaults.remove(&agent) {
                    settings.session_choice = Some(SessionChoice {
                        session,
                        before: stored.before,
                    });
                }
            })
            .await?;
        }
    }
    let now = current(&options);
    let settings = &bot.model_settings;
    let auto = settings.auto_in(agent, &session);
    Ok(View {
        auto_offered: agent == ChatAgent::Ego,
        auto,
        is_default: settings.is_default(agent, &session, &now),
        pick: auto
            .then(|| Offer::find(&options, MODEL))
            .flatten()
            .and_then(|offer| {
                pick(
                    &offer.values,
                    now.model.as_deref(),
                    &settings.used,
                    &credits(state, &bot),
                )
            }),
    })
}

#[cfg(test)]
#[path = "model_settings_tests.rs"]
mod tests;
