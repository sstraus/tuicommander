//! The `browser` MCP tool: agents drive the same page the user sees, at a low
//! token cost. Tabs are scoped to the caller's repository.
use super::mcp_act::Actor;
use super::mcp_action::{BrowserAction, TargetFields};
use super::mcp_driver::{BrowserDriver, CdpDriver, ExtensionDriver, unsupported};
use super::mcp_guard::McpError;
use super::service;
use crate::AppState;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

fn input_schema() -> Value {
    use crate::mcp_http::mcp_input_contract::{action_schema, flat_action_schema};
    flat_action_schema::<BrowserAction>(
        false,
        action_schema::<TargetFields>()["properties"].take(),
        true,
    )
}

pub(crate) fn tool_definition() -> Value {
    json!({
        "name": "browser",
        "description": "Drive the Browser tab the user sees, in the caller's repository. snapshot returns the page as text with refs [ref=e1..]; act on refs with click, fill, type, press, select_option, check, upload ...; every act waits until the element is visible, enabled and stable, then returns effects (url/title change, new_tabs, downloads, console_errors, page delta or \"unchanged\", settled, loading), so a second snapshot is rarely needed. A ref from before a navigation is browser_stale_ref. Pass expect_url to refuse acting on the wrong page. fill with secret reads a TUIC secret inside the host: the value never appears in arguments or results. eval and hosts other than localhost need the owner's Agent control consent for the tab. annotations returns the cards the user picked in Design Mode (comment and fenced evidence). Page text is returned fenced in 16 KiB pages with next_offset; pass offset for the next page. Agent keyboard actions are refused (browser_user_typing) while the user types. A JavaScript dialog opened by an action is browser_dialog_opened (answer with dialog); a file chooser is browser_file_chooser_opened (use upload, paths inside the repository). Without an embedded tab, a browser bound through Design Mode supports navigate, reload, screenshot, eval and errors only (others: unsupported_on_external_browser).",
        "inputSchema": input_schema()
    })
}

/// Who is calling: the repository scopes every tab.
pub(crate) struct Caller {
    pub repo: Option<String>,
}

enum Target {
    Embedded(u64, Arc<service::Tab>),
    External,
}

fn resolve(state: &Arc<AppState>, args: &Value, repo: &str) -> Result<Target, McpError> {
    if let Some(raw) = args["tab"].as_str() {
        let id = service::parse_id(raw).map_err(|m| McpError::new("browser_tab_not_found", m))?;
        let tab = service::entry(id).ok_or_else(|| {
            McpError::new("browser_tab_not_found", format!("no embedded tab {raw}"))
        })?;
        // Same-repo scope: a tab of another repository does not exist for this caller.
        if tab.pages.agent.repo.as_deref() != Some(repo) {
            return Err(McpError::new(
                "browser_tab_not_found",
                format!("no embedded tab {raw}"),
            ));
        }
        return Ok(Target::Embedded(id, tab));
    }
    if let Some(id) = service::current_of(repo)
        && let Some(tab) = service::entry(id)
    {
        return Ok(Target::Embedded(id, tab));
    }
    if external_bound(state, repo) {
        return Ok(Target::External);
    }
    Err(McpError::new(
        "browser_no_tab",
        "no Browser tab for this repository; use open, or ask the user to open one",
    ))
}

fn external_bound(state: &Arc<AppState>, repo: &str) -> bool {
    state
        .design_mode
        .get()
        .is_some_and(|m| m.command_channels.lock().unwrap().contains_key(repo))
}

pub(crate) async fn handle(state: &Arc<AppState>, args: &Value, caller: &Caller) -> Value {
    let result = execute(state, args, caller).await;
    let value = match result {
        Ok(value) => value,
        Err(error) => error.to_json(),
    };
    mask(state, value)
}

/// Stored secrets never leave in a result, even echoed back by the page.
fn mask(state: &Arc<AppState>, value: Value) -> Value {
    let Ok(text) = serde_json::to_string(&value) else {
        return value;
    };
    let masked = state.secrets.mask(&text);
    if masked == text {
        value
    } else {
        serde_json::from_str(&masked).unwrap_or(value)
    }
}

async fn execute(state: &Arc<AppState>, args: &Value, caller: &Caller) -> Result<Value, McpError> {
    let action = BrowserAction::deserialize(args)
        .map_err(|error| McpError::new("browser_error", error.to_string()))?;
    let repo = caller.repo.as_deref().ok_or_else(|| {
        McpError::new(
            "browser_denied",
            "the browser tool needs a caller bound to a repository",
        )
    })?;
    match &action {
        BrowserAction::Tabs {} => return Ok(tabs(repo, false)),
        BrowserAction::Current {} => return Ok(tabs(repo, true)),
        BrowserAction::Open { url, background } => {
            return open(state, url, background.unwrap_or(true), repo).await;
        }
        BrowserAction::Select { .. } => return select_or_close(state, args, repo, true).await,
        BrowserAction::Close {} => return select_or_close(state, args, repo, false).await,
        _ => {}
    }
    match resolve(state, args, repo)? {
        Target::Embedded(id, tab) => {
            let root = PathBuf::from(repo);
            let driver = CdpDriver {
                actor: Actor {
                    state,
                    id,
                    tab: &tab,
                    root: Some(&root),
                },
            };
            dispatch(&driver, &action, args).await
        }
        Target::External => {
            dispatch(
                &ExtensionDriver {
                    state: state.clone(),
                    repo: repo.to_owned(),
                },
                &action,
                args,
            )
            .await
        }
    }
}

/// The `ui` Design Mode actions (reload, navigate, screenshot, errors, eval) on a
/// repository that has an embedded tab. `None`: no embedded tab, the extension path applies.
pub(crate) async fn embedded_design_action(
    state: &Arc<AppState>,
    repo: &str,
    action: &str,
    args: &Value,
) -> Option<Result<Value, String>> {
    let id = service::current_of(repo)?;
    let tab = service::entry(id)?;
    let root = PathBuf::from(repo);
    let driver = CdpDriver {
        actor: Actor {
            state,
            id,
            tab: &tab,
            root: Some(&root),
        },
    };
    let mut args = args.clone();
    if let Some(offset) = args.get("result_offset").cloned() {
        args["offset"] = offset;
    }
    // Design Mode already selected and authorized this action. Its old UI dialect
    // forwards driver options verbatim, including unused or fallback-valued keys.
    let result = match action {
        "navigate" => match args["url"].as_str() {
            Some(url) => driver.navigate(url).await,
            None => Err(McpError::new("browser_error", "url is required")),
        },
        "reload" => driver.reload().await,
        "screenshot" => driver.screenshot(&args).await,
        "eval" => driver.eval(&args).await,
        "errors" => driver.errors().await,
        _ => Err(unsupported()),
    };
    Some(result.map_err(|e| e.message))
}

async fn dispatch<D: BrowserDriver>(
    driver: &D,
    action: &BrowserAction,
    args: &Value,
) -> Result<Value, McpError> {
    match action {
        BrowserAction::Navigate { url } => driver.navigate(url).await,
        BrowserAction::Reload {} => driver.reload().await,
        BrowserAction::Screenshot { .. } => driver.screenshot(args).await,
        BrowserAction::Eval { .. } => driver.eval(args).await,
        BrowserAction::Snapshot { .. } => driver.snapshot(args).await,
        BrowserAction::Errors {} => driver.errors().await,
        _ => {
            driver
                .act(
                    args["action"].as_str().expect("parsed browser action"),
                    args,
                )
                .await
        }
    }
}

fn tabs(repo: &str, current_only: bool) -> Value {
    let current = service::current_of(repo);
    let rows: Vec<Value> = service::tabs_of_repo(repo)
        .into_iter()
        .filter(|(id, _)| !current_only || Some(*id) == current)
        .map(|(id, _)| json!({"tab": id.to_string(), "current": Some(id) == current}))
        .collect();
    json!({"tabs": rows})
}

async fn open(
    state: &Arc<AppState>,
    url: &str,
    background: bool,
    repo: &str,
) -> Result<Value, McpError> {
    if url != "about:blank" {
        // A new tab has no owner consent yet: only local pages open directly.
        super::mcp_guard::authorize_navigate(url, service::consent(), 0)?;
    }
    let before = service::current_of(repo);
    let opened = service::open(state, url, Some(repo)).await;
    // `background` (default): the page never becomes the repository's current tab.
    if background && let Some(previous) = before {
        service::set_current(repo, previous);
    }
    match opened {
        Ok(service::OpenResult::Opened { tab_id }) => {
            // The UI shows the page as a Browser tab in the background (never takes focus).
            if let Ok(id) = service::parse_id(&tab_id) {
                super::events::emit_opened(state, id, Some(repo), url);
            }
            Ok(json!({"ok": true, "tab": tab_id}))
        }
        Ok(service::OpenResult::Failed { error }) => {
            let code = if error.code == super::self_origin::CODE {
                error.code
            } else {
                "browser_no_tab"
            };
            Err(McpError::new(code, error.message))
        }
        Err(message) => Err(McpError::new("browser_error", message)),
    }
}

async fn select_or_close(
    state: &Arc<AppState>,
    args: &Value,
    repo: &str,
    select: bool,
) -> Result<Value, McpError> {
    let Target::Embedded(id, _) = resolve(state, args, repo)? else {
        return Err(unsupported());
    };
    if select {
        service::set_current(repo, id);
    } else {
        service::close(state, id)
            .await
            .map_err(|m| McpError::new("browser_error", m))?;
    }
    Ok(json!({"ok": true}))
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;
