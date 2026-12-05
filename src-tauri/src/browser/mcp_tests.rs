use super::*;
use crate::state::tests_support::make_test_app_state;

fn state() -> Arc<AppState> {
    Arc::new(make_test_app_state())
}

fn caller(repo: &str) -> Caller {
    Caller {
        repo: Some(repo.into()),
    }
}

fn code(value: &Value) -> &str {
    value["error"]["code"].as_str().unwrap_or("")
}

// Catches: an unbound caller (no repository) driving a tab, or the denial arriving untyped.
#[tokio::test]
async fn a_caller_without_a_repository_is_denied() {
    let result = handle(
        &state(),
        &json!({"action":"snapshot"}),
        &Caller { repo: None },
    )
    .await;
    assert_eq!(code(&result), "browser_denied");
}

// Catches: an agent assuming a tab that does not exist and getting a silent success.
#[tokio::test]
async fn without_any_tab_or_bound_browser_the_error_is_browser_no_tab() {
    let result = handle(&state(), &json!({"action":"snapshot"}), &caller("/repo")).await;
    assert_eq!(code(&result), "browser_no_tab");
    let missing = handle(
        &state(),
        &json!({"action":"click","tab":"41","ref":"e1"}),
        &caller("/repo"),
    )
    .await;
    assert_eq!(code(&missing), "browser_tab_not_found");
}

// Catches: a repository bound only to the extension being asked for a snapshot or a click it cannot serve.
#[tokio::test]
async fn an_extension_bound_repository_refuses_what_only_the_embedded_tab_can_do() {
    let state = state();
    crate::design_mode::manager(&state)
        .await
        .arm_extension("/repo".into(), "agent".into())
        .await;
    for action in ["snapshot", "click", "fill", "type", "press", "wait", "back"] {
        let result = handle(
            &state,
            &json!({"action":action,"ref":"e1","url":"http://localhost/"}),
            &caller("/repo"),
        )
        .await;
        assert_eq!(
            code(&result),
            "unsupported_on_external_browser",
            "{action}: {result}"
        );
    }
    // The supported ones reach the extension driver (here: not connected, so a typed error from it).
    let navigate = handle(
        &state,
        &json!({"action":"navigate","url":"https://example.com/"}),
        &caller("/repo"),
    )
    .await;
    assert_eq!(
        code(&navigate),
        "browser_denied",
        "remote host rule of Design Mode: {navigate}"
    );
}

// Catches: a stored secret echoed back through page text in a tool result.
#[tokio::test]
async fn results_never_carry_a_stored_secret() {
    let state = state();
    state.secrets.insert_for_test("login", "hunter2-hunter2");
    let masked = mask(
        &state,
        json!({"evidence":"the page says hunter2-hunter2 here"}),
    );
    assert!(!masked.to_string().contains("hunter2-hunter2"), "{masked}");
    assert!(state.secrets.value("login").is_some());
    assert!(state.secrets.value("other").is_none());
}

// Catches: the schema advertising an action the dispatcher does not know (or the reverse).
#[test]
fn the_schema_lists_exactly_the_dispatched_actions() {
    let definition = tool_definition();
    let listed: Vec<&str> = definition["inputSchema"]["properties"]["action"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(listed, ACTIONS.split(", ").collect::<Vec<_>>());
}

// Catches: a Step 8 action missing from the tool (the whole action set, annotations included).
#[test]
fn the_action_set_covers_plan_step_8() {
    for action in [
        "tabs",
        "open",
        "select",
        "close",
        "current",
        "navigate",
        "back",
        "forward",
        "reload",
        "snapshot",
        "read",
        "text",
        "screenshot",
        "click",
        "fill",
        "type",
        "press",
        "hover",
        "focus",
        "check",
        "select_option",
        "drag",
        "upload",
        "scroll",
        "mouse",
        "insert_text",
        "wait",
        "console",
        "network",
        "dialog",
        "viewport",
        "annotations",
        "eval",
    ] {
        assert!(ACTIONS.split(", ").any(|a| a == action), "{action}");
    }
}
