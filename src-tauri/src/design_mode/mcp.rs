//! Agent-facing Design Mode lifecycle uses the same core as HTTP and IPC.
use crate::AppState;
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) async fn handle(state: &Arc<AppState>, args: &Value) -> Value {
    #[cfg(feature = "desktop")]
    let result = execute(state, args).await;
    #[cfg(not(feature = "desktop"))]
    let result: Result<Value, String> = {
        let _ = (state, args);
        Err("Design Mode requires the desktop host".into())
    };
    result.unwrap_or_else(|error| json!({"error":error}))
}

#[cfg(feature = "desktop")]
async fn execute(state: &Arc<AppState>, args: &Value) -> Result<Value, String> {
    let required = |key: &str| {
        args[key]
            .as_str()
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("{key} is required"))
    };
    let optional = |key: &str| -> Result<Option<String>, String> {
        match args.get(key) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(format!("{key} must be a string")),
        }
    };
    match args["action"].as_str() {
        Some("start") => {
            let reference = required("session_id")?;
            let (browser, url) = (optional("browser")?, optional("url")?);
            let session = state
                .resolve_session_ref_checked(&reference)?
                .ok_or("Agent session no longer exists")?;
            super::start(state, session, browser, url).await
        }
        Some("stop") => super::stop(state, &required("repo_path")?).await,
        Some(action @ ("reload" | "navigate" | "screenshot" | "errors" | "eval")) => {
            let repo = required("repo_path")?;
            // An embedded Browser tab of the repository takes the action; the extension path is unchanged.
            if let Some(result) =
                crate::browser::mcp::embedded_design_action(state, &repo, action, args).await
            {
                return result;
            }
            let fields = match action {
                "navigate" => json!({"url":required("url")?}),
                "eval" => {
                    let mut fields = json!({"script":required("script")?});
                    if let Some(offset) = args.get("result_offset") {
                        fields["result_offset"] = offset.clone();
                    }
                    fields
                }
                "screenshot" => {
                    let mut fields = json!({});
                    for key in ["format", "quality", "max_long_edge"] {
                        if let Some(value) = args.get(key) {
                            fields[key] = value.clone();
                        }
                    }
                    fields
                }
                _ => json!({}),
            };
            super::browser_command(state, &repo, action, fields).await
        }
        Some("status") => Ok(json!(super::statuses(state).await)),
        _ => Err("Choose Design Mode start, stop, status, reload or navigate".into()),
    }
}

/// Fallback for clients that cache schemas: dispatch still rejects an unarmed caller.
pub(crate) fn owns_repo(state: &Arc<AppState>, session: Option<&str>, repo: &str) -> bool {
    #[cfg(feature = "desktop")]
    {
        state.design_mode.get().is_some_and(|manager| {
            manager
                .command_channels
                .lock()
                .unwrap()
                .get(repo)
                .is_some_and(|channel| Some(channel.session_id.as_str()) == session)
        })
    }
    #[cfg(not(feature = "desktop"))]
    {
        let _ = (state, session, repo);
        false
    }
}

pub(crate) fn visible_to(state: &Arc<AppState>, session: Option<&str>) -> bool {
    #[cfg(feature = "desktop")]
    {
        let Some(session) = session else {
            return false;
        };
        state.design_mode.get().is_some_and(|manager| {
            manager
                .command_channels
                .lock()
                .unwrap()
                .values()
                .any(|channel| channel.session_id == session)
        })
    }
    #[cfg(not(feature = "desktop"))]
    {
        let _ = (state, session);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn mcp_rejects_invalid_start_fields_without_launching() {
        // Catches: omitted or incorrectly typed fields reaching native launch.
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        for (args, expected) in [
            (json!({"action":"start"}), "session_id is required"),
            (json!({"action":"stop"}), "repo_path is required"),
            (
                json!({"action":"unknown"}),
                "Choose Design Mode start, stop, status, reload or navigate",
            ),
            (
                json!({"action":"navigate","url":"http://localhost/"}),
                "repo_path is required",
            ),
            (
                json!({"action":"navigate","repo_path":"/r"}),
                "url is required",
            ),
            (
                json!({"action":"start","session_id":"missing","url":4}),
                "url must be a string",
            ),
        ] {
            #[cfg(not(feature = "desktop"))]
            let expected = "Design Mode requires the desktop host";
            assert_eq!(handle(&state, &args).await["error"], expected, "{args}");
        }
    }
    #[tokio::test]
    async fn mcp_status_reads_the_shared_empty_lifecycle() {
        // Catches: status adapter inventing a different lifecycle snapshot.
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        #[cfg(feature = "desktop")]
        assert_eq!(handle(&state, &json!({"action":"status"})).await, json!([]));
        #[cfg(not(feature = "desktop"))]
        assert!(
            handle(&state, &json!({"action":"status"}))
                .await
                .get("error")
                .is_some()
        );
    }

    // Catches: an unarmed or different agent inheriting another session's browser tool.
    #[cfg(feature = "desktop")]
    #[tokio::test]
    async fn tool_visibility_tracks_arm_rebind_and_stop() {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        assert!(!visible_to(&state, Some("one")));
        let manager = super::super::manager(&state).await;
        manager.arm_extension("/repo".into(), "one".into()).await;
        assert!(visible_to(&state, Some("one")));
        assert!(!visible_to(&state, Some("two")));
        assert!(!owns_repo(&state, Some("one"), "/other"));
        manager.arm_extension("/repo".into(), "two".into()).await;
        assert!(!visible_to(&state, Some("one")));
        assert!(owns_repo(&state, Some("two"), "/repo"));
        manager.stop("/repo").await.unwrap();
        assert!(!visible_to(&state, Some("two")));
    }
}
