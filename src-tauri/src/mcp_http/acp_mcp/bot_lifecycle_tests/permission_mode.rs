use super::*;
use crate::bots::permissions::PermissionMode;

/// The modes that ego (without a reviewer model), Codex and Claude offered on 2026-12-28.
const EGO: [&str; 4] = ["plan", "default", "accept-edits", "yolo"];
const CODEX: [&str; 4] = ["read-only", "workspace-write", "agent", "agent-full-access"];
const CLAUDE: [&str; 5] = [
    "default",
    "acceptEdits",
    "plan",
    "auto",
    "bypassPermissions",
];

/// The mode option of the program that owns `session`, with `current` selected.
fn mode_option(session: &str, current: &str) -> Value {
    let offered = match session.split('-').next() {
        Some("ego") => EGO.as_slice(),
        Some("codex") => CODEX.as_slice(),
        _ => CLAUDE.as_slice(),
    };
    let options: Vec<_> = offered
        .iter()
        .map(|value| json!({"value":value,"name":value}))
        .collect();
    json!([{"type":"select","configId":"mode","name":"Mode","category":"mode",
        "currentValue":current,"options":options}])
}

/// The program opens `session` in the mode of its own settings.
fn opens_in(method: &str, params: Value, session: &str, current: &str) -> Vec<Value> {
    vec![
        json!({"step":"expect","method":method,"capture":"open","params":params}),
        json!({"step":"respond","to":"open","result":{
            "sessionId":session,"configOptions":mode_option(session, current)}}),
    ]
}

/// TUIC asks for `value`; the program then reports `reported`.
fn sets(session: &str, value: &str, reported: &str) -> Vec<Value> {
    vec![
        json!({"step":"expect","method":"session/set_config_option","capture":"mode",
            "params":{"sessionId":session,"configId":"mode","value":value}}),
        json!({"step":"respond","to":"mode","result":{"configOptions":mode_option(session, reported)}}),
    ]
}

// Contract: the mode of the bot holds on every session before its first prompt, whatever the
// program settings say. Catches: a mode taken from the settings of the program, a mode lost at
// a restart, a rotation, a program change or a fork, an older bot that gets another mode, and a
// program that keeps a wider mode without a word to the user.
#[tokio::test]
async fn the_saved_permission_mode_holds_on_every_session() {
    bounded(async {
        // A bot from before this setting keeps the mode that its session has.
        let bot = Fixture::new();
        let state = &bot.state;
        let mut steps = opens_in("session/new", bot_tools(), "ego-1", "yolo");
        steps.extend(turn("ego-1", Some("Plan the release")));
        bot.next_process("ego", &steps);
        BotRuntime::submit_bound(state, bot.id.clone(), "Plan the release".into())
            .await
            .unwrap();
        bot.settled("ego-1", 1).await;
        let shown = |bot: &Fixture| {
            let saved = serde_json::to_value(bot.bot()).unwrap();
            (saved["permissionMode"].clone(), saved["permissionKept"].clone())
        };
        assert_eq!(shown(&bot), (json!("full"), json!(true)));

        // A saved mode applies at the next process start, and again after a rotation.
        let mut definition = bot.bot().definition;
        definition.permission_mode = Some(PermissionMode::Ask);
        bot.save(definition).await;
        assert_eq!(shown(&bot), (json!("ask"), Value::Null));
        bot.end_process().await;
        let mut resumed = bot_tools();
        resumed["sessionId"] = json!("ego-1");
        let mut steps = opens_in("session/resume", resumed, "ego-1", "yolo");
        steps.extend(sets("ego-1", "default", "default"));
        steps.extend(opens_in("session/new", bot_tools(), "ego-2", "yolo"));
        steps.extend(sets("ego-2", "default", "default"));
        steps.extend([
            json!({"step":"expect","method":"session/close","capture":"close","params":{"sessionId":"ego-1"}}),
            json!({"step":"respond","to":"close","result":{}}),
        ]);
        steps.extend(turn("ego-2", None));
        // A fork is a session of the bot too, also when the program opens it in a wider mode.
        let mut forked = fork::forks("ego-2", "ego-fork");
        for step in forked.iter_mut().filter(|step| step["step"] == "respond") {
            step["result"]["configOptions"] = mode_option("ego-fork", "yolo");
        }
        steps.extend(forked);
        steps.extend(sets("ego-fork", "default", "default"));
        steps.extend([
            json!({"step":"expect","method":"session/close","capture":"close","params":{"sessionId":"ego-fork"}}),
            json!({"step":"respond","to":"close","result":{}}),
        ]);
        bot.next_process("ego", &steps);
        let live = BotRuntime::ensure(state, bot.id.clone()).await.unwrap();
        assert_eq!(live.session_id, "ego-1");
        BotRuntime::rotate(state, bot.id.clone()).await.unwrap();
        bot.settled("ego-2", 1).await;
        BotRuntime::fork(state, bot.id.clone()).await.unwrap();
        BotRuntime::close_fork(state, bot.id.clone()).await.unwrap();

        // The same choice has another name in Codex. A save without a mode keeps it.
        let mut steps = opens_in("session/new", bot.codex(), "codex-1", "workspace-write");
        steps.extend(sets("codex-1", "read-only", "read-only"));
        steps.extend(turn("codex-1", None));
        bot.next_process("codex", &steps);
        let mut codex = bot.selected("codex");
        codex.permission_mode = None;
        bot.save(codex).await;
        bot.settled("codex-1", 1).await;
        assert_eq!(shown(&bot), (json!("ask"), Value::Null));

        // Claude keeps a wider mode: it gets no prompt, and the bot returns to Codex.
        let mut steps = opens_in("session/new", bot.adapter(), "claude-1", "auto");
        steps.extend(sets("claude-1", "default", "auto"));
        bot.next_process("claude", &steps);
        let mut resumed = bot.codex();
        resumed["sessionId"] = json!("codex-1");
        let mut steps = opens_in("session/resume", resumed.clone(), "codex-1", "workspace-write");
        steps.extend(sets("codex-1", "read-only", "read-only"));
        bot.next_process("codex", &steps);
        bot.save(bot.selected("claude")).await;
        let notice = || {
            bots::runtime::refusals_at(&bot.path)
                .unwrap()
                .into_iter()
                .next()
                .map(|row| row.2)
        };
        until(|| notice().is_some()).await;
        assert_eq!(
            notice().unwrap(),
            "Claude did not start: it cannot use the permission Ask. Choose another one in the bot settings. The bot continues with Codex."
        );
        assert_eq!(bot.live().session_id, "codex-1");
        assert_eq!(shown(&bot), (json!("ask"), Value::Null));

        // This ego has no reviewer model, so it does not offer Auto (reviewed).
        bot.next_process("ego", &opens_in("session/new", bot_tools(), "ego-3", "yolo"));
        let mut steps = opens_in("session/resume", resumed, "codex-1", "workspace-write");
        steps.extend(sets("codex-1", "agent", "agent"));
        bot.next_process("codex", &steps);
        let mut ego = bot.selected("ego");
        ego.permission_mode = Some(PermissionMode::Auto);
        bot.save(ego).await;
        until(|| notice().is_some_and(|notice| notice.starts_with("ego"))).await;
        assert_eq!(
            notice().unwrap(),
            "ego did not start: it cannot use the permission Auto (reviewed). Choose another one in the bot settings. The bot continues with Codex."
        );
        bot.end_process().await;
    })
    .await;
}

// Catches a program's wider startup mode winning over the bot's stored Ask,
// including a fresh backend owner, a rotated session and a successful program switch.
#[tokio::test]
async fn stored_ask_overrides_all_three_programs_after_restart_rotation_and_switch() {
    bounded(async {
        for (program, wider, ask, next, next_wider, next_ask) in [
            ("ego", "yolo", "default", "codex", "workspace-write", "read-only"),
            ("codex", "workspace-write", "read-only", "claude", "auto", "default"),
            ("claude", "auto", "default", "ego", "yolo", "default"),
        ] {
            let mut bot = Fixture::new();
            let mut definition = bot.selected(program);
            definition.permission_mode = Some(PermissionMode::Ask);
            bot.save(definition).await;
            let first = format!("{program}-1");
            let second = format!("{program}-2");
            let params = |bot: &Fixture, name: &str| match name {
                "ego" => bot_tools(),
                "codex" => bot.codex(),
                _ => bot.adapter(),
            };
            let observed = |bot: &Fixture| {
                let live = bot.live();
                let snapshot = bot.state.acp.snapshot(live.connection_id).unwrap();
                let attachment = snapshot.attachments.iter()
                    .find(|row| row.session_id.to_string() == live.session_id).unwrap();
                let options = serde_json::to_value(&attachment.config_options).unwrap();
                options.as_array().unwrap().iter()
                    .find(|row| row["configId"] == "mode").unwrap()["currentValue"].clone()
            };
            let mut steps = opens_in("session/new", params(&bot, program), &first, wider);
            steps.extend(sets(&first, ask, ask));
            steps.extend(turn(&first, Some("Plan the release")));
            bot.next_process(program, &steps);
            BotRuntime::submit_bound(&bot.state, bot.id.clone(), "Plan the release".into()).await.unwrap();
            bot.settled(&first, 1).await;
            assert_eq!(observed(&bot), json!(ask), "{program}: first prompt");

            // Recreate the application owner, reading the same persisted bot DB.
            bot.state.acp.shutdown_all().await;
            bot.state = Fixture::state_in(bot._scratch.path());
            let mut resumed = params(&bot, program);
            resumed["sessionId"] = json!(first);
            let mut steps = opens_in("session/resume", resumed, &first, wider);
            steps.extend(sets(&first, ask, ask));
            steps.extend(opens_in("session/new", params(&bot, program), &second, wider));
            steps.extend(sets(&second, ask, ask));
            steps.extend([
                json!({"step":"expect","method":"session/close","capture":"close","params":{"sessionId":first}}),
                json!({"step":"respond","to":"close","result":{}}),
            ]);
            steps.extend(turn(&second, None));
            bot.next_process(program, &steps);
            BotRuntime::ensure(&bot.state, bot.id.clone()).await.unwrap();
            assert_eq!(observed(&bot), json!(ask), "{program}: restart");
            BotRuntime::rotate(&bot.state, bot.id.clone()).await.unwrap();
            bot.settled(&second, 1).await;
            assert_eq!(observed(&bot), json!(ask), "{program}: rotation");

            let switched = format!("{next}-switched");
            let mut steps = opens_in("session/new", params(&bot, next), &switched, next_wider);
            steps.extend(sets(&switched, next_ask, next_ask));
            steps.extend(turn(&switched, None));
            bot.next_process(next, &steps);
            bot.save(bot.selected(next)).await;
            bot.settled(&switched, 1).await;
            assert_eq!(observed(&bot), json!(next_ask), "{program} -> {next}");
            assert_eq!(bot.bot().definition.permission_mode, Some(PermissionMode::Ask));
            bot.end_process().await;
        }
    }).await;
}
