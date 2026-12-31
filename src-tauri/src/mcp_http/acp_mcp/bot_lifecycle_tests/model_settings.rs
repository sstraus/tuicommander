use super::*;
use crate::bots::model_settings::{Command, execute};
use crate::provider_quota::{QuotaSnapshot, QuotaSource, QuotaWindow, SubscriptionKey};

const SOL: &str = "openai-codex/gpt-6.2-sol";
const LUNA: &str = "openai-codex/gpt-6-luna";
const OPUS: &str = "anthropic/claude-opus-5-6";
const SONNET: &str = "anthropic/claude-sonnet-5-6";
const EGO_HOME: &str = "/ego-home";

/// The options that ego publishes, reduced to the two of the window.
fn options(model: &str, effort: &str) -> Value {
    let offered = |values: &[&str]| -> Vec<Value> {
        values
            .iter()
            .map(|value| json!({"value":value,"name":value}))
            .collect()
    };
    json!([
        {"type":"select","configId":"model","name":"Model","category":"model",
            "currentValue":model,"options":offered(&[SOL, LUNA, OPUS, SONNET])},
        {"type":"select","configId":"effort","name":"Reasoning effort","category":"thought_level",
            "currentValue":effort,"options":offered(&["low", "medium", "high"])}
    ])
}

fn opens_with(method: &str, session: &str, model: &str, effort: &str) -> Vec<Value> {
    let mut params = bot_tools();
    if method == "session/resume" {
        params["sessionId"] = json!(session);
    }
    vec![
        json!({"step":"expect","method":method,"capture":"open","params":params}),
        json!({"step":"respond","to":"open","result":{
            "sessionId":session,"configOptions":options(model, effort)}}),
    ]
}

/// ego must receive `option = value`; it then runs with `model` and `effort`.
fn sets(session: &str, option: &str, value: &str, model: &str, effort: &str) -> Vec<Value> {
    vec![
        json!({"step":"expect","method":"session/set_config_option","capture":"set",
            "params":{"sessionId":session,"configId":option,"value":value}}),
        json!({"step":"respond","to":"set","result":{"configOptions":options(model, effort)}}),
    ]
}

/// The prompt number `number` of the process, from the request to its end.
fn answers(session: &str, prompt: Option<&str>, number: u8) -> Vec<Value> {
    vec![
        takes_prompt(session, prompt),
        update(session, "running"),
        inserts_prompt(number),
        update(session, "idle"),
    ]
}

/// TUIC closes the old session after the settings of the new one and before its first prompt.
fn replaces(old: &str, new: &str, number: u8) -> Vec<Value> {
    let mut steps = vec![
        json!({"step":"expect","method":"session/close","capture":"close","params":{"sessionId":old}}),
        json!({"step":"respond","to":"close","result":{}}),
    ];
    steps.extend(answers(new, None, number));
    steps
}

impl Fixture {
    async fn models(&self, action: Value) -> Value {
        let mut input = action;
        input["id"] = json!(self.id);
        let command: Command = serde_json::from_value(input).unwrap();
        serde_json::to_value(execute(&self.state, command).await.unwrap()).unwrap()
    }

    /// The model and the effort of the open session.
    fn runs_with(&self) -> [String; 2] {
        let live = self.live();
        let snapshot = self.state.acp.snapshot(live.connection_id).unwrap();
        let attachment = snapshot
            .attachments
            .iter()
            .find(|attachment| attachment.session_id.to_string() == live.session_id)
            .unwrap();
        let options = serde_json::to_value(&attachment.config_options).unwrap();
        [0, 1].map(|index| options[index]["currentValue"].as_str().unwrap().to_owned())
    }

    async fn rotated(&self, session: &str) {
        until(|| BotRuntime::at_rest(&self.state, &self.live())).await;
        let live = BotRuntime::rotate(&self.state, self.id.clone())
            .await
            .unwrap();
        assert_eq!(live.session_id, session);
        self.settled(session, 1).await;
    }

    /// A bot whose first session runs with `SOL` and `medium`, then serves `steps`.
    async fn started_with(steps: Vec<Value>) -> Self {
        let bot = Self::new();
        let mut definition = bot.bot().definition;
        definition
            .run_config
            .env
            .insert("EGO_HOME".into(), EGO_HOME.into());
        bot.save(definition).await;
        let mut all = opens_with("session/new", "ego-1", SOL, "medium");
        all.extend(answers("ego-1", Some("Plan the release"), 1));
        all.extend(steps);
        bot.next_process("ego", &all);
        BotRuntime::submit_bound(&bot.state, bot.id.clone(), "Plan the release".into())
            .await
            .unwrap();
        bot.settled("ego-1", 1).await;
        bot
    }

    /// The process ends, and TUIC starts again.
    async fn restarted(&mut self, steps: &[Value]) {
        self.state.acp.shutdown_all().await;
        self.state = Self::state_in(self._scratch.path());
        self.next_process("ego", steps);
        BotRuntime::ensure(&self.state, self.id.clone())
            .await
            .unwrap();
    }

    fn credit(&self, provider: &str, account: &str, number: u64, used: f64) {
        let mut key = SubscriptionKey::new("ego", provider, EGO_HOME);
        key.connection = Some(account.into());
        let quota = &self.state.provider_quota;
        quota.account_metadata(&key, Some(number), None, true);
        let week = QuotaWindow::from_duration(used, Some(7 * 86_400), None, None).unwrap();
        assert!(quota.observe(
            &key,
            QuotaSnapshot {
                windows: vec![week],
                detail: None,
                plan: None,
                credits: None,
                account: None,
                observed_at_ms: crate::db::retention::now_ms().try_into().unwrap(),
                source: QuotaSource::Passive,
            },
        ));
    }
}

// Contract: a choice reaches the open session at once and ends with it; a stored default
// holds over a rotation and a restart. Catches: a choice that needs a new session, a choice
// that leaks into the next session or over a restart, a default that is lost at either, and a
// save of the bot form that removes the default.
#[tokio::test]
async fn a_choice_ends_with_its_session_and_a_default_stays() {
    bounded(async {
        // The next prompt of the same session runs with the choice.
        let mut steps = sets("ego-1", "model", OPUS, OPUS, "medium");
        steps.extend(answers("ego-1", Some("Go on"), 2));
        // A new session starts from the first model again.
        steps.extend(opens_with("session/new", "ego-2", OPUS, "medium"));
        steps.extend(sets("ego-2", "model", SOL, SOL, "medium"));
        steps.extend(replaces("ego-1", "ego-2", 3));
        steps.extend(sets("ego-2", "model", OPUS, OPUS, "medium"));
        steps.extend(sets("ego-2", "effort", "high", OPUS, "high"));
        // The default, on a session that ego opens with its own settings.
        steps.extend(opens_with("session/new", "ego-3", SOL, "medium"));
        steps.extend(sets("ego-3", "model", OPUS, OPUS, "medium"));
        steps.extend(sets("ego-3", "effort", "high", OPUS, "high"));
        steps.extend(replaces("ego-2", "ego-3", 4));
        steps.extend(sets("ego-3", "model", LUNA, LUNA, "high"));
        let mut bot = Fixture::started_with(steps).await;

        let view = bot.models(json!({"action":"setModel","model":OPUS})).await;
        assert_eq!(
            view,
            json!({"autoOffered":true,"auto":false,"isDefault":false,"pick":null})
        );
        BotRuntime::submit_bound(&bot.state, bot.id.clone(), "Go on".into())
            .await
            .unwrap();
        bot.settled("ego-1", 2).await;
        assert_eq!(bot.live().session_id, "ego-1");
        bot.rotated("ego-2").await;
        assert_eq!(bot.runs_with(), [SOL, "medium"]);

        bot.models(json!({"action":"setModel","model":OPUS})).await;
        bot.models(json!({"action":"setEffort","effort":"high"}))
            .await;
        let view = bot.models(json!({"action":"setDefault","on":true})).await;
        assert_eq!(view["isDefault"], true);
        // The form does not know this setting.
        let mut renamed = bot.bot().definition;
        renamed.name = "renamed".into();
        bot.save(renamed).await;
        bot.rotated("ego-3").await;
        assert_eq!(bot.runs_with(), [OPUS, "high"]);

        // Another choice turns the switch off, and the default returns at the restart.
        let view = bot.models(json!({"action":"setModel","model":LUNA})).await;
        assert_eq!(view["isDefault"], false);
        let mut steps = opens_with("session/resume", "ego-3", LUNA, "high");
        steps.extend(sets("ego-3", "model", OPUS, OPUS, "high"));
        steps.extend(sets("ego-3", "model", LUNA, LUNA, "high"));
        bot.restarted(&steps).await;
        assert_eq!(bot.runs_with(), [OPUS, "high"]);
        let view = bot.models(json!({"action":"get"})).await;
        assert_eq!(view["isDefault"], true);

        // Without a default, a choice does not survive a restart either: the bot returns to
        // what it ran with before.
        let view = bot.models(json!({"action":"setDefault","on":false})).await;
        assert_eq!(view["isDefault"], false);
        bot.models(json!({"action":"setModel","model":LUNA})).await;
        let mut steps = opens_with("session/resume", "ego-3", LUNA, "high");
        steps.extend(sets("ego-3", "model", SOL, SOL, "high"));
        steps.extend(sets("ego-3", "effort", "medium", SOL, "medium"));
        bot.restarted(&steps).await;
        assert_eq!(bot.runs_with(), [SOL, "medium"]);
        assert_eq!(bot.live().session_id, "ego-3");
        bot.end_process().await;
    })
    .await;
}

// Contract: Auto selects when a session opens, by the credit of the account that ego uses.
// Catches: a model changed in the middle of the work, the credit of an account that ego does
// not use, a model that the bot never used with that account although it used another one, a
// new selection at a restart, and a selection without any known credit.
#[tokio::test]
async fn auto_selects_the_account_with_the_most_credit_for_a_new_session() {
    bounded(async {
        // The bot used Sonnet, not the first Anthropic model of the list.
        let mut steps = sets("ego-1", "model", SONNET, SONNET, "medium");
        steps.extend(sets("ego-1", "model", SOL, SOL, "medium"));
        // No credit is known: the new session keeps the model.
        steps.extend(opens_with("session/new", "ego-2", OPUS, "medium"));
        steps.extend(sets("ego-2", "model", SOL, SOL, "medium"));
        steps.extend(replaces("ego-1", "ego-2", 2));
        steps.extend(opens_with("session/new", "ego-3", SOL, "medium"));
        steps.extend(sets("ego-3", "model", SONNET, SONNET, "medium"));
        steps.extend(replaces("ego-2", "ego-3", 3));
        let mut bot = Fixture::started_with(steps).await;
        bot.models(json!({"action":"setModel","model":SONNET}))
            .await;
        bot.models(json!({"action":"setModel","model":SOL})).await;
        let auto =
            |pick: Value| json!({"autoOffered":true,"auto":true,"isDefault":true,"pick":pick});
        assert_eq!(
            bot.models(json!({"action":"setAuto"})).await,
            auto(Value::Null)
        );
        bot.rotated("ego-2").await;
        assert_eq!(bot.runs_with(), [SOL, "medium"]);

        // ego uses the OpenAI account with the lowest number, not the one with 99% left.
        bot.credit("openai", "work", 1, 80.0);
        bot.credit("openai", "home", 2, 1.0);
        bot.credit("anthropic", "main", 1, 40.0);
        assert_eq!(
            bot.models(json!({"action":"get"})).await,
            auto(json!({"model":SONNET,"left":60.0,"window":"weekly"}))
        );
        assert_eq!(bot.runs_with(), [SOL, "medium"]);
        bot.rotated("ego-3").await;
        assert_eq!(bot.runs_with(), [SONNET, "medium"]);

        // The restart resumes the session, so it keeps the model of the session.
        bot.restarted(&opens_with("session/resume", "ego-3", SONNET, "medium"))
            .await;
        bot.credit("openai", "work", 1, 0.0);
        bot.credit("anthropic", "main", 1, 90.0);
        assert_eq!(bot.runs_with(), [SONNET, "medium"]);
        let view = bot.models(json!({"action":"get"})).await;
        assert_eq!(view["pick"]["model"], SOL);
        bot.end_process().await;
    })
    .await;
}
