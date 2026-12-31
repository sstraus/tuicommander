// Catches: the grouped MCP path wraps neutral replies in Result::Ok, reshapes
// snake_case fields, loses ordinal maps, or accepts grants from tool arguments.
#[cfg(unix)]
#[tokio::test]
async fn neutral_transport_mcp_drafts_share_the_desktop_contract_without_result_wrapping() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = project
        .path()
        .canonical_path()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let state = test_state();
    state
        .mcp
        .to_session
        .insert("neutral-mcp".into(), TEST_UUID_A.into());
    insert_managed_test_session(&state, "neutral-pty", &path);
    state.bind_live_pty(TEST_UUID_A, "neutral-pty");
    crate::repo_watcher::start_watching(&path, &state).unwrap();
    let definition = serde_json::json!({"control":{"nodes":{"start":{"type":"start"},"end":{"type":"end","outcome":"done"}},"edges":{"start":{"next":"end"}}},"inputs":{"fields":{}},"outputs":{"fields":{}},"outcomes":["done"],"subject":null,"instances":[],"input_bindings":{},"conditions":{},"collections":{},"loops":{},"forks":{},"output_bindings":{},"subflows":[]});
    let reply = super::super::mcp_transport_ancillary::handle_workflow(
        &state,
        loopback_addr().into(),
        &serde_json::json!({"action":"neutral","input":{"action":"create_draft","name":"MCP neutral","definition":definition}}),
        Some("neutral-mcp"),
    );
    assert_eq!(reply["type"], "draft", "{reply}");
    assert!(reply.get("Ok").is_none());
    let action =
        serde_json::from_value(serde_json::json!({"action":"get_draft","id":reply["value"]["id"]}))
            .unwrap();
    let direct = serde_json::to_value(
        crate::workflows::neutral_api::neutral_action(&state, &path, action, None).unwrap(),
    )
    .unwrap();
    assert_eq!(direct, reply);
    let forged = super::super::mcp_transport_ancillary::handle_workflow(
        &state,
        loopback_addr().into(),
        &serde_json::json!({"action":"neutral","input":{"action":"catalog","grants":["write"]}}),
        Some("neutral-mcp"),
    );
    assert!(
        forged["error"]
            .as_str()
            .unwrap()
            .contains("invalid workflow action")
    );
}

// Catches: neutral MCP discovery loses exact action schemas or advertises
// internal completion/reconciliation commands as public caller operations.
#[test]
fn neutral_transport_schema_keeps_typed_definitions_and_private_effect_observations() {
    let schema = serde_json::to_value(schemars::schema_for!(
        crate::workflows::neutral_api::model::NeutralAction
    ))
    .unwrap();
    let encoded = schema.to_string();
    for field in [
        "catalog",
        "create_draft",
        "clone_publication",
        "save_script",
        "ScriptSource",
        "ScriptPolicy",
        "preview",
        "expected_revision",
        "input_bindings",
        "approved",
        "resolve_mutation",
        "evidence",
        "NeutralDefinition",
        "ActivityDescriptor",
    ] {
        assert!(encoded.contains(field), "missing {field}");
    }
    for forbidden in [
        "\"observe\"",
        "\"grants\"",
        "\"capability_grants\"",
        "\"stop_proof\"",
    ] {
        assert!(!encoded.contains(forbidden), "private command {forbidden}");
    }
    assert!(
        serde_json::from_value::<crate::workflows::neutral_api::model::NeutralAction>(
            serde_json::json!({"action":"complete","run_id":"forged"})
        )
        .is_err()
    );
    let grouped = super::super::mcp_transport_ancillary::workflow_action_schema().to_string();
    assert!(grouped.contains("NeutralAction"));
}

// Catches: a direct MCP caller without a managed origin being passed through
// to the neutral start handler as an owner or as a guessed session.
#[test]
fn manual_review_start_provenance_rejects_direct_mcp_without_origin() {
    let state = test_state();
    let reply = super::super::mcp_transport_ancillary::handle_workflow(
        &state,
        loopback_addr().into(),
        &serde_json::json!({"action":"neutral","input":{
            "action":"start_pr_review", "pull_request":"https://github.com/octo-org/example/pull/1347",
            "binding":"pr-review-binding"
        }}),
        Some("unregistered-mcp"),
    );
    assert_eq!(
        reply,
        serde_json::json!({
            "error": "neutral workflow requires a bound live managed session with a project. Ask the project owner to use Review with workflow in the PR details.",
            "code": "pr_review_caller_unbound",
            "effect": "not_started",
            "retryable": false,
        })
    );
}

#[cfg(unix)]
fn delivery_bot_input(path: &str) -> crate::bots::BotInput {
    serde_json::from_value(serde_json::json!({
        "name":"Orchestrator", "botType":"orchestrator", "harness":"ego",
        "runConfig":{"name":"bot", "command":"ego", "args":["acp"]},
        "repositoryScope":"all_registered_read_write", "workingFolder":path,
        "notesFolder":path, "boundary":"Deliver locally", "triggersPaused":true,
        "contractVersion":"1", "currentSessionBinding":TEST_UUID_A
    }))
    .unwrap()
}

// N2 transport/persistence seam: catches bot self-allow, cross-project limit
// reuse, refused starts installing policy, and form saves/deletion losing pins.
#[cfg(unix)]
#[tokio::test]
async fn delivery_limit_mcp_refusals_and_bot_persistence() {
    use crate::bots::DeliveryLimit;
    use crate::workflows::neutral_api::refusal;
    assert_eq!(
        refusal::classify(refusal::DELIVERY_LIMIT_DENIED),
        Some(refusal::Refusal::Forbidden)
    );
    assert_eq!(
        refusal::classify(refusal::DELIVERY_LIMIT_OWNER),
        Some(refusal::Refusal::Forbidden)
    );
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let other = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = project
        .path()
        .canonical_path()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let other = other
        .path()
        .canonical_path()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    crate::config::replace_repositories_for_test(
        serde_json::json!({"repos":{&path:{}, &other:{}}}),
    )
    .unwrap();
    let input = delivery_bot_input(&path);
    let db = crate::db::path(crate::db::TUIC_DB);
    let bot = crate::bots::create_at(&db, input.clone(), 1).unwrap();
    let state = test_state();
    state
        .mcp
        .to_session
        .insert("delivery-mcp".into(), TEST_UUID_A.into());
    insert_managed_test_session(&state, "delivery-pty", &path);
    state.bind_live_pty(TEST_UUID_A, "delivery-pty");
    crate::repo_watcher::start_watching(&path, &state).unwrap();
    let call = |input: serde_json::Value, selected: &str| {
        super::super::mcp_transport_ancillary::handle_workflow(
            &state,
            loopback_addr().into(),
            &serde_json::json!({"action":"neutral", "path":selected, "input":input}),
            Some("delivery-mcp"),
        )
    };
    let start = serde_json::json!({"action":"start_delivery", "story":"story", "key":"same", "verify_command":["git","diff","--check"]});
    assert_eq!(
        call(start.clone(), &path),
        serde_json::json!({"error":refusal::DELIVERY_LIMIT_DENIED})
    );
    assert_eq!(
        crate::workflows::WorkflowStore::open()
            .unwrap()
            .list_neutral_drafts(&path)
            .unwrap()
            .len(),
        0
    );
    let direct = crate::workflows::neutral_api::neutral_action(
        &state,
        &path,
        serde_json::from_value(serde_json::json!({"action":"delivery_limit", "allow":true}))
            .unwrap(),
        Some(crate::workflows::NativeCaller::Agent(TEST_UUID_A.into())),
    )
    .err()
    .unwrap();
    let own = super::super::mcp_transport_ancillary::handle_workflow(
        &state,
        loopback_addr().into(),
        &serde_json::json!({"action":"neutral", "input":{"action":"delivery_limit", "allow":true}}),
        Some("delivery-mcp"),
    );
    assert_eq!(direct, refusal::DELIVERY_LIMIT_OWNER);
    assert_eq!(
        own,
        serde_json::json!({"error":refusal::DELIVERY_LIMIT_OWNER})
    );
    let pin = DeliveryLimit {
        id: "delivery".into(),
        revision: 7,
        ..Default::default()
    };
    crate::bots::set_delivery_limit(&bot.id, &path, Some(pin.clone())).unwrap();
    assert_eq!(
        call(start, &other),
        serde_json::json!({"error":refusal::DELIVERY_LIMIT_DENIED})
    );
    assert_eq!(
        crate::workflows::WorkflowStore::open()
            .unwrap()
            .list_neutral_drafts(&other)
            .unwrap()
            .len(),
        0
    );
    let mut edited = input;
    edited.name = "Renamed".into();
    edited.current_session_binding = Some("rotated".into());
    crate::bots::update_at(&db, &bot.id, edited.clone(), 2).unwrap();
    assert_eq!(
        crate::bots::get_at(&db, &bot.id).unwrap().delivery_limits,
        [(path.clone(), pin)].into()
    );
    crate::bots::delete_at(&db, &bot.id, 3).unwrap();
    assert_eq!(
        crate::bots::get_at(&db, &bot.id)
            .unwrap()
            .delivery_limits
            .len(),
        0
    );
    let replacement = crate::bots::create_at(&db, edited, 4).unwrap();
    assert_eq!(replacement.delivery_limits.len(), 0);
}

// N2 refusal-to-Needs-you seam. Catches: a refused start that leaves the Owner
// without an item, a repeat that opens a second one, an answer that grants the
// permission, and an Owner Allow that leaves the item open or the bot asleep.
#[cfg(unix)]
#[tokio::test]
async fn refused_delivery_opens_one_owner_item_and_allow_wakes_the_bot_once() {
    use crate::bots::questions::{answer, projection_at};
    use crate::workflows::{NativeCaller, neutral_api::refusal};
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = project
        .path()
        .canonical_path()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    crate::config::replace_repositories_for_test(serde_json::json!({"repos":{&path:{}}})).unwrap();
    let db = crate::db::path(crate::db::TUIC_DB);
    let bot = crate::bots::create_at(&db, delivery_bot_input(&path), 1).unwrap();
    let state = test_state();
    crate::workflows::WorkflowRuntime::own_for_test(&state);
    state
        .mcp
        .to_session
        .insert("delivery-mcp".into(), TEST_UUID_A.into());
    insert_managed_test_session(&state, "delivery-pty", &path);
    state.bind_live_pty(TEST_UUID_A, "delivery-pty");
    crate::repo_watcher::start_watching(&path, &state).unwrap();
    let start = || {
        super::super::mcp_transport_ancillary::handle_workflow(
            &state,
            loopback_addr().into(),
            &serde_json::json!({"action":"neutral", "path":path, "input":{
                "action":"start_delivery", "story":"story", "key":"same"
            }}),
            Some("delivery-mcp"),
        )
    };
    let owner = |revision: i64, command: Option<&[&str]>| {
        let action = serde_json::from_value(serde_json::json!({
            "action":"delivery_limit", "allow":true,
            "expected_revision":revision, "verify_command":command
        }))
        .unwrap();
        let reply = crate::workflows::neutral_api::neutral_action(
            &state,
            &path,
            action,
            Some(NativeCaller::Owner),
        )
        .unwrap();
        serde_json::to_value(reply).unwrap()["value"]["allowed"].clone()
    };
    let refused = serde_json::json!({"error":refusal::DELIVERY_LIMIT_DENIED});
    let pending = || projection_at(&db).unwrap().0;
    let mail = || {
        state
            .agent_inbox
            .get(&bot.id)
            .map_or_else(Vec::new, |mail| {
                mail.iter().map(|m| m.content.clone()).collect::<Vec<_>>()
            })
    };
    let action = "In Stories, open the story's Delivery workflow section, check the commands and select \"Allow\". An answer here does not grant the permission.";

    assert_eq!(start(), refused);
    assert_eq!(start(), refused);
    let items = pending();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].project, path);
    assert_eq!(items[0].title, "Orchestrator › Delivery permission");
    assert_eq!(
        items[0].detail,
        format!(
            "Allow story delivery in {path} (not installed yet: enter the project test command first). {action}"
        )
    );

    let ticket = items[0].id.strip_prefix("bot-question:").unwrap();
    answer(&state, ticket, "Yes").unwrap();
    assert_eq!(pending().len(), 0);
    assert!(
        crate::bots::get_at(&db, &bot.id)
            .unwrap()
            .delivery_limits
            .is_empty()
    );
    assert_eq!(start(), refused);
    assert_eq!(pending().len(), 1);
    assert_eq!(mail().len(), 1);
    // Catches: the bot settles the open request from a chat "yes", so the item
    // disappears without an Allow and the later Allow wakes nobody.
    let open = pending()[0].id.replace("bot-question:", "");
    let _ = crate::bots::questions::settle_at(&db, &bot.id, &open, "Yes", 5);
    assert_eq!(pending().len(), 1);

    assert_eq!(owner(0, Some(&["git", "diff", "--check"])), true);
    assert_eq!(pending().len(), 0);
    assert_eq!(owner(1, None), true);
    assert_eq!(mail().len(), 2);
    assert!(mail()[1].contains(&format!(
        "The Owner allowed story delivery in {path}, revision 1."
    )));
    // The permission check passes; this fixture has no such story to deliver.
    assert_ne!(start(), refused);
    assert_eq!(pending().len(), 0);

    assert_eq!(owner(1, Some(&["git", "status"])), false);
    // Catches: a permission for an earlier revision reads as if none was given.
    let older = "Your permission covers revision 1. Revision 2 needs a new \"Allow\".";
    assert_eq!(
        start(),
        serde_json::json!({"error":format!("{} {}", refusal::DELIVERY_LIMIT_DENIED, older.replace("Your", "The Owner's"))})
    );
    assert_eq!(
        pending()[0].detail,
        format!("{older} Allow story delivery in {path} (revision 2). {action}")
    );
    assert_eq!(owner(2, None), true);
    assert_eq!(pending().len(), 0);
    assert_eq!(mail().len(), 3);
}

// N2 bot authority seam. Catches: a bot that can start a delivery in another
// project but not stop it, a bot that stops a run of someone else or keeps the
// authority after the Owner withdraws the permission, one that loses its own
// delivery when it changes its program, an inspect reply that
// offers an action which the call then refuses, and one that does not say that
// the bot can no longer stop a delivery which goes on.
#[cfg(unix)]
#[tokio::test]
async fn bot_cancels_only_the_delivery_it_started_in_another_project() {
    use crate::workflows::{NativeCaller, neutral_api::refusal};
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let folder = || {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = dir.path().canonical_path().unwrap();
        (dir, path.to_string_lossy().into_owned())
    };
    let ((_home, home), (_other, other)) = (folder(), folder());
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.name", "Delivery fixture"],
        vec!["config", "user.email", "fixture@example.invalid"],
        vec!["config", "commit.gpgsign", "false"],
        vec!["config", "core.hooksPath", ""],
        vec!["commit", "-q", "--allow-empty", "-m", "base"],
    ] {
        let status = tuic_ipc::process::background_command("git")
            .args(&args)
            .current_dir(&other)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
    crate::config::replace_repositories_for_test(
        serde_json::json!({"repos":{&home:{}, &other:{}}}),
    )
    .unwrap();
    let db = crate::db::path(crate::db::TUIC_DB);
    let bot = crate::bots::create_at(&db, delivery_bot_input(&home), 1).unwrap();
    let state = test_state();
    crate::workflows::WorkflowRuntime::own_for_test(&state);
    state
        .mcp
        .to_session
        .insert("delivery-mcp".into(), TEST_UUID_A.into());
    insert_managed_test_session(&state, "delivery-pty", &home);
    state.bind_live_pty(TEST_UUID_A, "delivery-pty");
    crate::repo_watcher::start_watching(&home, &state).unwrap();
    let stories = crate::stories::StoryStore::open().unwrap();
    let plan = stories
        .create_plan(crate::stories::NewPlan {
            project: other.clone(),
            title: "Delivery plan".into(),
            source: "plans/delivery.md".into(),
        })
        .unwrap();
    let story = |title: &str| {
        stories
            .create_story(crate::stories::NewStory {
                plan_id: plan.id.clone(),
                title: title.into(),
                criteria: vec!["done".into()],
                priority: 2,
                story_type: None,
                origin: crate::stories::StoryOrigin::Native,
                file_scope: vec![],
            })
            .unwrap()
            .id
    };
    let call = |path: Option<&str>, input: serde_json::Value| {
        let mut args = serde_json::json!({"action":"neutral", "input":input});
        if let Some(path) = path {
            args["path"] = path.into();
        }
        super::super::mcp_transport_ancillary::handle_workflow(
            &state,
            loopback_addr().into(),
            &args,
            Some("delivery-mcp"),
        )
    };
    let owner = |input: serde_json::Value| {
        let reply = crate::workflows::neutral_api::neutral_action(
            &state,
            &other,
            serde_json::from_value(input).unwrap(),
            Some(NativeCaller::Owner),
        )
        .unwrap();
        serde_json::to_value(reply).unwrap()["value"].clone()
    };
    let cancel = |view: &serde_json::Value| {
        serde_json::json!({"action":"cancel", "run_id":view["run_id"],
            "command_id":"stop", "expected_sequence":view["event_cursor"]})
    };
    let inspect = |run: &serde_json::Value| {
        call(
            Some(&other),
            serde_json::json!({"action":"inspect", "run_id":run}),
        )["value"]
            .clone()
    };
    let allowed = owner(serde_json::json!({"action":"delivery_limit", "allow":true,
        "expected_revision":0, "verify_command":["git","diff","--check"]}));
    assert_eq!(allowed["allowed"], true);

    // Nothing in this test awaits, so no run actor starts a delivery script.
    let own = call(
        Some(&other),
        serde_json::json!({"action":"start_delivery", "story":story("Own"), "key":"one"}),
    )["value"]
        .clone();
    assert_eq!(own["status"]["type"], "running", "{own}");
    assert_eq!(
        own["next_actions"],
        serde_json::json!(["inspect", "cancel"])
    );
    let foreign = owner(serde_json::json!({
        "action":"start_delivery", "story":story("Foreign"), "key":"one"
    }));
    let foreign = inspect(&foreign["snapshot"]["run"]["id"]);
    assert_eq!(foreign["status"]["type"], "running", "{foreign}");
    assert_eq!(foreign["next_actions"], serde_json::json!(["inspect"]));
    assert_eq!(foreign["stop_refused"], refusal::BOT_RUN_FOREIGN);
    assert_eq!(
        call(Some(&other), cancel(&foreign)),
        serde_json::json!({"error":refusal::BOT_RUN_FOREIGN})
    );
    assert_eq!(inspect(&foreign["run_id"])["status"]["type"], "running");

    // No other run action gets the path.
    assert_eq!(
        call(
            Some(&other),
            serde_json::json!({"action":"events", "run_id":own["run_id"]})
        ),
        serde_json::json!({"error":"workflow path is only available to bots for start_delivery, start_pr_review, delivery_runs, inspect, cancel and resolve_mutation"})
    );

    let limit = crate::bots::get_at(&db, &bot.id).unwrap().delivery_limits[&other].clone();
    assert_eq!(own.get("stop_refused"), None);
    let run_id = own["run_id"].as_str().unwrap();
    let reason = format!("{}{run_id}", refusal::BOT_DELIVERY_WITHDRAWN);
    let mut outdated = limit.clone();
    outdated.revision += 1;
    for (case, pin) in [("withdrawn", None), ("other revision", Some(outdated))] {
        crate::bots::set_delivery_limit(&bot.id, &other, pin).unwrap();
        let view = inspect(&own["run_id"]);
        assert_eq!(view["status"]["type"], "running", "{case}");
        assert_eq!(view["next_actions"], serde_json::json!(["inspect"]));
        assert_eq!(view["stop_refused"], reason, "{case}");
        assert_eq!(
            call(Some(&other), cancel(&own)),
            serde_json::json!({"error":reason}),
            "{case}"
        );
    }
    crate::bots::set_delivery_limit(&bot.id, &other, Some(limit)).unwrap();

    // The bot changes its program, so the session that started the run is replaced.
    let mut changed = crate::bots::get_at(&db, &bot.id).unwrap().definition;
    changed.harness = "claude".into();
    changed.current_session_binding = Some("claude-session".into());
    let changed = crate::bots::update_at(&db, &bot.id, changed, 2).unwrap();
    assert_eq!(changed.previous_bindings, [TEST_UUID_A]);
    state
        .mcp
        .to_session
        .insert("delivery-mcp".into(), bot.id.clone());
    state.bind_live_pty(&bot.id, "delivery-pty");
    assert_eq!(
        inspect(&own["run_id"])["next_actions"],
        serde_json::json!(["inspect", "cancel"])
    );

    let stopped = call(Some(&other), cancel(&own));
    assert_eq!(stopped["value"]["status"]["type"], "cancelled", "{stopped}");
    assert_eq!(inspect(&own["run_id"])["status"]["type"], "cancelled");
}

// Catches retained execution/publication copies or event pages leaking into the
// default MCP answer. Eleven events mirror the retained delivery capture.
#[test]
fn inspect_default_keeps_decision_fields_under_eight_kib() {
    let reply = retained_inspection();
    let view = crate::workflows::neutral_api::agent_view::inspection(reply, false);
    assert!(serde_json::to_vec(&view).unwrap().len() <= 8192);
    assert_eq!(view["value"]["run_id"], "retained-run");
    assert_eq!(
        view["value"]["status"],
        serde_json::json!({"type":"running"})
    );
    assert_eq!(view["value"]["current_node"], "implement");
    assert_eq!(
        view["value"]["reason"],
        "Inspect the diff before reconciliation"
    );
    assert_eq!(
        view["value"]["next_actions"],
        serde_json::json!(["inspect", "events", "cancel"])
    );
    assert_eq!(view["value"]["event_cursor"], 11);
    assert_eq!(view["value"].get("snapshot"), None);
    assert_eq!(view["value"].get("events"), None);
}

// Catches a full request being silently compacted, or MCP defaults leaking into
// the shared backend reply which desktop, phone and HTTP readers consume.
#[test]
fn inspect_full_preserves_the_complete_retained_reply() {
    let reply = retained_inspection();
    assert_eq!(
        crate::workflows::neutral_api::agent_view::inspection(reply.clone(), true),
        reply
    );
    for (fields, expected) in [
        (serde_json::json!({}), false),
        (serde_json::json!({"full":true}), true),
    ] {
        let mut input = serde_json::json!({"action":"inspect","run_id":"retained-run"});
        input
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let action: crate::workflows::neutral_api::model::NeutralAction =
            serde_json::from_value(input).unwrap();
        let crate::workflows::neutral_api::model::NeutralAction::Inspect { full, .. } = action
        else {
            panic!("inspect action")
        };
        assert_eq!(full, expected);
    }
}

// Catches a terminal answer losing its outcome/commit/error, or offering cancel
// after the run has ended. Failure and limited status retain their diagnostics.
#[test]
fn inspect_terminal_decisions_keep_outcomes_and_refusals() {
    for status in [
        serde_json::json!({"type":"completed","outcome":"ok"}),
        serde_json::json!({"type":"failed","diagnostic":"verification failed"}),
        serde_json::json!({"type":"limited","reason":"activation budget"}),
    ] {
        let mut reply = retained_inspection();
        reply["value"]["snapshot"]["status"] = status.clone();
        reply["value"]["snapshot"]["effects"] = serde_json::json!({});
        reply["value"]["progress"]["next_actions"] = serde_json::json!(["inspect", "events"]);
        reply["value"]["snapshot"]["outputs"] = serde_json::json!({"commit":"abc123"});
        let out = crate::workflows::neutral_api::agent_view::inspection(reply, false);
        assert_eq!(out["value"]["outcome"], status["outcome"]);
        assert_eq!(out["value"]["error"], status["diagnostic"]);
        assert_eq!(out["value"]["reason"], status["reason"]);
        assert_eq!(out["value"]["commit"], "abc123");
        assert_eq!(
            out["value"]["next_actions"],
            serde_json::json!(["inspect", "events"])
        );
    }
}

// Catches delivery's commit being lost because its root has no output bindings:
// the useful receipt is in the completed effect, not snapshot.outputs.
#[test]
fn inspect_finished_delivery_keeps_the_effect_commit_without_output_payloads() {
    let mut reply = retained_inspection();
    reply["value"]["snapshot"]["status"] =
        serde_json::json!({"type":"completed","outcome":"delivered"});
    reply["value"]["snapshot"]["outputs"] = serde_json::json!({});
    reply["value"]["progress"]["next_actions"] = serde_json::json!(["inspect", "events"]);
    reply["value"]["snapshot"]["effects"]["original"]["observation"] = serde_json::json!({"stopped":true,
        "outcome":{"type":"completed","result":{"type":"completed","outcome":"delivered",
            "outputs":{"commit":"delivered-sha","report":"unneeded report ".repeat(2000)}}}});
    let out = crate::workflows::neutral_api::agent_view::inspection(reply, false);
    assert_eq!(out["value"]["commit"], "delivered-sha");
    assert_eq!(out["value"]["outcome"], "delivered");
    assert_eq!(
        out["value"]["next_actions"],
        serde_json::json!(["inspect", "events"])
    );
    assert!(serde_json::to_vec(&out).unwrap().len() <= 8192);
}

// Catches approval actions losing their distinction, and ended uncertain
// mutations losing the key/action needed to record their reconciliation.
#[test]
fn inspect_preserves_backend_approval_and_mutation_resolution_context() {
    let mut reply = retained_inspection();
    reply["value"]["progress"]["approvals"] = serde_json::json!([
        {"key":"approval","question":{"revision":2},"operator_request":null},
        {"key":"question","question":{"revision":3},"operator_request":{"choices":["continue"]}}
    ]);
    reply["value"]["progress"]["next_actions"] =
        serde_json::json!(["inspect", "events", "cancel", "answer", "operator_answer"]);
    let out = crate::workflows::neutral_api::agent_view::inspection(reply.clone(), false);
    assert_eq!(
        out["value"]["next_actions"],
        serde_json::json!(["inspect", "events", "cancel", "answer", "operator_answer"])
    );
    assert_eq!(
        out["value"]["approvals"],
        reply["value"]["progress"]["approvals"]
    );
    reply["value"]["snapshot"]["status"] = serde_json::json!({"type":"cancelled"});
    reply["value"]["progress"]["next_actions"] =
        serde_json::json!(["inspect", "events", "resolve_mutation"]);
    let out = crate::workflows::neutral_api::agent_view::inspection(reply, false);
    assert_eq!(
        out["value"]["next_actions"],
        serde_json::json!(["inspect", "events", "resolve_mutation"])
    );
    assert_eq!(
        out["value"]["effects"][0]["key"],
        serde_json::json!({"digest":"original"})
    );
}

// Catches: a blocked delivery whose default answer shows only "ok"/"refused"
// labels and hides the rejected review or the refusal that blocked it.
#[test]
fn inspect_blocked_delivery_names_why_it_was_blocked() {
    for (outcome, outputs, why) in [
        (
            "ok",
            serde_json::json!({"approved":false,"findings":"Tabs are not counted","reviewed":{}}),
            "Tabs are not counted",
        ),
        (
            "refused",
            serde_json::json!({"commit":"","diagnostic":"HEAD changed after verification"}),
            "HEAD changed after verification",
        ),
    ] {
        let mut reply = retained_inspection();
        reply["value"]["snapshot"]["status"] =
            serde_json::json!({"type":"completed","outcome":"blocked"});
        reply["value"]["snapshot"]["effects"]["original"]["observation"] = serde_json::json!({
            "stopped":true,"outcome":{"type":"completed","result":{
                "type":"completed","outcome":outcome,"outputs":outputs}}});
        let out = crate::workflows::neutral_api::agent_view::inspection(reply, false).to_string();
        assert!(out.contains(why), "missing {why:?} in {out}");
        assert!(out.len() <= 8192);
    }
}

// Catches a handled activity failure being reported as the successful run's
// own error. The activity diagnostic remains available in its named row.
#[test]
fn inspect_completed_run_keeps_handled_failure_only_on_its_effect() {
    let mut reply = retained_inspection();
    reply["value"]["snapshot"]["status"] = serde_json::json!({"type":"completed","outcome":"ok"});
    reply["value"]["snapshot"]["effects"]["original"]["observation"] = serde_json::json!({"stopped":true,
        "outcome":{"type":"completed","result":{"type":"failed","diagnostic":"first attempt failed"}}});
    let out = crate::workflows::neutral_api::agent_view::compact(reply);
    assert_eq!(out["value"]["error"], serde_json::Value::Null);
    assert_eq!(
        out["value"]["effects"][0]["diagnostic"],
        "first attempt failed"
    );
    assert_eq!(out["value"]["effects"][0]["step"], "implement");
}

// Catches cancel/resolve/start receipts bypassing the compact projection merely
// because they have no progress object. Full reads remain explicit inspections.
#[test]
fn inspect_receipts_without_progress_still_omit_snapshot_and_events() {
    let mut reply = retained_inspection();
    reply["value"].as_object_mut().unwrap().remove("progress");
    let out = crate::workflows::neutral_api::agent_view::compact(reply.clone());
    assert_eq!(out["value"]["run_id"], "retained-run");
    assert_eq!(out["value"]["event_cursor"], 11);
    assert_eq!(out["value"]["next_actions"], serde_json::json!(["inspect"]));
    assert_eq!(out["value"].get("snapshot"), None);
    assert_eq!(out["value"].get("events"), None);
    assert!(serde_json::to_vec(&out).unwrap().len() <= 8192);
    assert_eq!(
        crate::workflows::neutral_api::agent_view::inspection(reply.clone(), true),
        reply
    );
}

// Catches UTF-8/escaping inflating an output preview beyond the decision budget,
// or the projection dropping useful small run outputs and activity labels.
#[test]
fn inspect_clips_large_outputs_but_preserves_small_structured_results() {
    let mut reply = retained_inspection();
    reply["value"]["snapshot"]["outputs"] =
        serde_json::json!({"exhausted":true,"reason":"review rejected"});
    reply["value"]["snapshot"]["effects"]["original"]["observation"] = serde_json::json!({"stopped":true,
        "outcome":{"type":"completed","result":{"type":"completed","outcome":"refused",
            "outputs":{"report":"界\n\\\"".repeat(2000)}}}});
    let out = crate::workflows::neutral_api::agent_view::compact(reply);
    assert_eq!(
        out["value"]["outputs"],
        serde_json::json!({"exhausted":true,"reason":"review rejected"})
    );
    assert_eq!(out["value"]["effects"][0]["step"], "implement");
    assert_eq!(out["value"]["effects"][0]["outputs"]["truncated"], true);
    assert!(
        serde_json::to_vec(&out["value"]["effects"][0]["outputs"])
            .unwrap()
            .len()
            <= 512
    );
    assert!(serde_json::to_vec(&out).unwrap().len() <= 8192);
}

// Catches older attempts of a correction loop using the whole output allowance,
// so an exhausted delivery hides the last review that blocked it.
#[test]
fn inspect_exhausted_delivery_shows_the_last_review_before_older_attempts() {
    let mut reply = retained_inspection();
    let row = |activation: u32, step: &str, findings: String| {
        serde_json::json!({"key":{"digest":step,"fence":{"activation":activation}},
            "invocation":{"descriptor":{"id":{"name":step}}},
            "observation":{"stopped":true,"outcome":{"type":"completed","result":{
                "type":"completed","outcome":"ok","outputs":{"findings":findings}}}}})
    };
    let mut effects = serde_json::Map::new();
    for activation in 1..=8 {
        effects.insert(
            format!("a{activation}"),
            row(activation, "older", "old output ".repeat(500)),
        );
    }
    effects.insert("z".into(), row(12, "review", "Tabs are not counted".into()));
    reply["value"]["snapshot"]["status"] =
        serde_json::json!({"type":"completed","outcome":"blocked"});
    reply["value"]["snapshot"]["effects"] = effects.into();
    let out = crate::workflows::neutral_api::agent_view::inspection(reply, false);
    assert_eq!(out["value"]["effects"][0]["step"], "review");
    assert_eq!(
        out["value"]["effects"][0]["outputs"],
        serde_json::json!({"findings":"Tabs are not counted"})
    );
    assert!(serde_json::to_vec(&out).unwrap().len() <= 8192);
}

// Catches the start_delivery receipt losing the scripts its installation replaced.
#[test]
fn inspect_start_receipt_keeps_the_updated_scripts() {
    let mut reply = retained_inspection();
    reply["value"]["updated_scripts"] = serde_json::json!(["verify"]);
    let out = crate::workflows::neutral_api::agent_view::compact(reply);
    assert_eq!(
        out["value"]["updated_scripts"],
        serde_json::json!(["verify"])
    );
}

fn retained_inspection() -> serde_json::Value {
    let retained = "retained publication script ".repeat(1500);
    serde_json::json!({"type":"inspection","value":{
        "snapshot":{"run":{"id":"retained-run","closure":retained},
            "parent":{"run":{"closure":retained}},"status":{"type":"running"},
            "node":"implement","sequence":11,"outputs":null,
            "effects":{"original":{"key":{"digest":"original"},"invocation":{"descriptor":{"id":{"name":"implement"}}},"preparation":{"mutation":true},
                "dispatched":true,"observation":{"stopped":true,"outcome":{"type":"uncertain", "diagnostic":"Inspect the diff before reconciliation"}}}}},
        "events":(0..11).map(|sequence| serde_json::json!({"sequence":sequence,"publication":retained})).collect::<Vec<_>>(),
        "progress":{"node_states":{"implement":"current"},"approvals":[],"resource_waits":[],"binding":{"state":"bound"},"next_actions":["inspect","events","cancel"]}
    }})
}
