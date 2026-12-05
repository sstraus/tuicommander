//! The `browser` MCP tool: agents drive the same page the user sees, at a low
//! token cost. Tabs are scoped to the caller's repository.
use super::mcp_act::Actor;
use super::mcp_driver::{BrowserDriver, CdpDriver, ExtensionDriver, unsupported};
use super::mcp_guard::McpError;
use super::service;
use crate::AppState;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) const ACTIONS: &str = "tabs, current, open, select, close, navigate, back, forward, reload, snapshot, read, text, screenshot, click, fill, type, press, hover, focus, check, select_option, drag, upload, scroll, mouse, insert_text, wait, console, errors, network, viewport, dialog, annotations, eval";

pub(crate) fn tool_definition() -> Value {
    json!({
        "name": "browser",
        "description": "Drive the Browser tab the user sees, in the caller's repository. snapshot returns the page as text with refs [ref=e1..]; act on refs with click, fill, type, press, select_option, check, upload ...; every act waits until the element is visible, enabled and stable, then returns effects (url/title change, new_tabs, downloads, console_errors, page delta or \"unchanged\", settled, loading), so a second snapshot is rarely needed. A ref from before a navigation is browser_stale_ref. Pass expect_url to refuse acting on the wrong page. fill with secret reads a TUIC secret inside the host: the value never appears in arguments or results. eval and hosts other than localhost need the owner's Agent control consent for the tab. annotations returns the cards the user picked in Design Mode (comment and fenced evidence). Page text is returned fenced in 16 KiB pages with next_offset; pass offset for the next page. Agent keyboard actions are refused (browser_user_typing) while the user types. A JavaScript dialog opened by an action is browser_dialog_opened (answer with dialog); a file chooser is browser_file_chooser_opened (use upload, paths inside the repository). Without an embedded tab, a browser bound through Design Mode supports navigate, reload, screenshot, eval and errors only (others: unsupported_on_external_browser).",
        "inputSchema": {"type":"object","additionalProperties":false,"required":["action"],"properties":{
            "action":{"type":"string","enum": ACTIONS.split(", ").collect::<Vec<_>>()},
            "tab":{"type":"string","description":"Embedded tab id from tabs; default: the repository's current tab"},
            "url":{"type":"string","description":"http, https or file URL (navigate, open)"},
            "ref":{"type":"string","description":"Element ref from the last snapshot, e.g. e3"},
            "from":{"type":"string"},"to":{"type":"string"},
            "value":{"type":"string","description":"Text for fill, or the value/label for select_option"},
            "secret":{"type":"string","description":"Name of a TUIC secret to fill; the host reads it, never pass the value"},
            "text":{"type":"string"},"key":{"type":"string","description":"Key or chord, e.g. Enter, Control+a"},
            "paths":{"type":"array","items":{"type":"string"},"description":"Absolute file paths inside the caller's repository (upload)"},
            "expect_url":{"type":"string","description":"Refuse unless the page URL contains this"},
            "selector":{"type":"string"},"interactive":{"type":"boolean"},"delta":{"type":"boolean"},"depth":{"type":"integer","minimum":0},"urls":{"type":"boolean"},
            "offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1},"timeout_ms":{"type":"integer","minimum":1},
            "dx":{"type":"number"},"dy":{"type":"number"},"x":{"type":"number"},"y":{"type":"number"},
            "button":{"type":"string","enum":["left","middle","right"]},"double":{"type":"boolean"},"modifiers":{"type":"array","items":{"type":"string"}},
            "on":{"type":"boolean"},"label":{"type":"string"},"accept":{"type":"boolean"},"dismiss":{"type":"boolean"},
            "load":{"type":"boolean"},"function":{"type":"string"},"script":{"type":"string"},
            "full_page":{"type":"boolean"},"format":{"type":"string","enum":["webp","png"]},"quality":{"type":"integer","minimum":1,"maximum":100},
            "background":{"type":"boolean","default":true},
            "width":{"type":"integer","minimum":1,"maximum":10000},"height":{"type":"integer","minimum":1,"maximum":10000},"scale":{"type":"number","minimum":0,"maximum":4},"mobile":{"type":"boolean"},"reset":{"type":"boolean","description":"viewport: drop the emulation and return to the tab size"}
        }}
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
    let action = args["action"]
        .as_str()
        .ok_or_else(|| McpError::new("browser_error", "action is required"))?;
    let repo = caller.repo.as_deref().ok_or_else(|| {
        McpError::new(
            "browser_denied",
            "the browser tool needs a caller bound to a repository",
        )
    })?;
    match action {
        "tabs" | "current" => return Ok(tabs(repo, action == "current")),
        "open" => return open(state, args, repo).await,
        "select" | "close" => return select_or_close(state, args, repo, action).await,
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
            dispatch(&driver, action, args).await
        }
        Target::External => {
            dispatch(
                &ExtensionDriver {
                    state: state.clone(),
                    repo: repo.to_owned(),
                },
                action,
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
    let result = dispatch(&driver, action, &args).await;
    Some(result.map_err(|e| e.message))
}

async fn dispatch<D: BrowserDriver>(
    driver: &D,
    action: &str,
    args: &Value,
) -> Result<Value, McpError> {
    match action {
        "navigate" => {
            driver
                .navigate(
                    args["url"]
                        .as_str()
                        .ok_or_else(|| McpError::new("browser_error", "url is required"))?,
                )
                .await
        }
        "reload" => driver.reload().await,
        "screenshot" => driver.screenshot(args).await,
        "eval" => driver.eval(args).await,
        "snapshot" => driver.snapshot(args).await,
        "errors" => driver.errors().await,
        a if ACTIONS.split(", ").any(|known| known == a) => driver.act(a, args).await,
        _ => Err(unsupported()),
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

async fn open(state: &Arc<AppState>, args: &Value, repo: &str) -> Result<Value, McpError> {
    let url = args["url"].as_str().unwrap_or("about:blank");
    if url != "about:blank" {
        // A new tab has no owner consent yet: only local pages open directly.
        super::mcp_guard::authorize_navigate(url, service::consent(), 0)?;
    }
    let before = service::current_of(repo);
    let opened = service::open(state, url, Some(repo)).await;
    // `background` (default): the page never becomes the repository's current tab.
    if args["background"] != false
        && let Some(previous) = before
    {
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
    action: &str,
) -> Result<Value, McpError> {
    let Target::Embedded(id, _) = resolve(state, args, repo)? else {
        return Err(unsupported());
    };
    if action == "select" {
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
