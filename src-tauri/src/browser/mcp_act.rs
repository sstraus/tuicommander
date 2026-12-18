//! Actions an agent performs on the shared page. Each runs the same contract:
//! guards, actionability, the action, then its `effects`.
use super::events::{self, BrowserEvent};
use super::input_bridge;
use super::mcp_cdp::{self, Rect, Result, fail};
use super::mcp_effects::Collector;
use super::mcp_guard::{McpError, contain_uploads, user_is_typing};
use super::mcp_wait::{self, actionable, timeout_of};
use super::service::Tab;
use crate::AppState;
use chromiumoxide::cdp::browser_protocol::dom::{BackendNodeId, SetFileInputFilesParams};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

/// Who is acting and on what.
pub(crate) struct Actor<'a> {
    pub state: &'a Arc<AppState>,
    pub id: u64,
    pub tab: &'a Arc<Tab>,
    /// The caller's repository root: uploads stay inside it.
    pub root: Option<&'a Path>,
}

/// Actions that type into the page: refused while the user types.
const KEYBOARD: &[&str] = &["fill", "type", "press", "insert_text"];

pub(crate) fn is_keyboard(action: &str) -> bool {
    KEYBOARD.contains(&action)
}

/// `(key, code, modifiers)` of a spec like `Control+Shift+a`.
pub(crate) fn key_spec(spec: &str) -> (String, String, u8) {
    let mut parts: Vec<&str> = spec.split('+').collect();
    let key = if spec.ends_with("++") {
        "+"
    } else {
        parts.pop().unwrap_or("")
    };
    let mods = parts
        .iter()
        .fold(0u8, |m, p| match p.to_ascii_lowercase().as_str() {
            "alt" | "option" => m | 1,
            "control" | "ctrl" => m | 2,
            "meta" | "cmd" | "command" => m | 4,
            "shift" => m | 8,
            _ => m,
        });
    let code = match key {
        k if k.chars().count() == 1 && k.chars().all(|c| c.is_ascii_alphabetic()) => {
            format!("Key{}", k.to_ascii_uppercase())
        }
        k if k.chars().count() == 1 && k.chars().all(|c| c.is_ascii_digit()) => format!("Digit{k}"),
        " " => "Space".to_string(),
        k if k.chars().count() == 1 => String::new(),
        named => named.to_string(),
    };
    (key.to_string(), code, mods)
}

impl Actor<'_> {
    async fn input(&self, value: Value) -> Result<()> {
        let mut input = self.tab.input.lock().await;
        input_bridge::dispatch_agent(
            &mut input,
            &self.tab.page,
            &self.tab.pages,
            self.state,
            self.id,
            value,
        )
        .await
        .map_err(fail)
    }

    async fn pointer(
        &self,
        kind: &str,
        at: (f64, f64),
        button: &str,
        buttons: u8,
        clicks: u8,
        mods: u8,
    ) -> Result<()> {
        self.input(json!({"type":"pointer","kind":kind,"x":at.0,"y":at.1,"button":button,"buttons":buttons,"clicks":clicks,"mods":mods})).await
    }

    async fn click_at(&self, at: (f64, f64), args: &Value) -> Result<()> {
        let button = args["button"].as_str().unwrap_or("left");
        let mask = match button {
            "right" => 2,
            "middle" => 4,
            _ => 1,
        };
        let mods = args["modifiers"].as_array().map_or(0, |m| {
            m.iter()
                .filter_map(Value::as_str)
                .fold(0, |a, s| a | key_spec(&format!("{s}+x")).2)
        });
        self.pointer("move", at, "none", 0, 0, mods).await?;
        for n in 1..=(if args["double"] == true { 2 } else { 1 }) {
            self.pointer("down", at, button, mask, n, mods).await?;
            self.pointer("up", at, button, 0, n, mods).await?;
        }
        Ok(())
    }

    async fn press(&self, spec: &str) -> Result<()> {
        let (key, code, mods) = key_spec(spec);
        for kind in ["down", "up"] {
            self.input(
                json!({"type":"key","kind":kind,"key":key,"code":code,"repeat":false,"mods":mods}),
            )
            .await?;
        }
        Ok(())
    }

    async fn insert(&self, text: &str) -> Result<()> {
        self.input(json!({"type":"ime","text":text,"done":true}))
            .await
    }

    fn backend(&self, args: &Value, key: &str) -> Result<i64> {
        let reference = args[key]
            .as_str()
            .ok_or_else(|| McpError::new("browser_error", format!("{key} is required")))?;
        self.tab.pages.agent.backend_of(reference)
    }

    async fn target(&self, args: &Value, key: &str) -> Result<(i64, Rect)> {
        let backend = self.backend(args, key)?;
        Ok((
            backend,
            actionable(&self.tab.page, backend, timeout_of(args)).await?,
        ))
    }

    async fn describe(&self, backend: i64) -> String {
        let named = mcp_cdp::call_on(&self.tab.page, backend, "function(){return (this.getAttribute('aria-label')||this.innerText||this.value||this.tagName).toString().trim().slice(0,40)}", vec![]).await;
        named
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// The text to fill: the literal value, or a secret read from the store inside Rust.
    fn fill_text(&self, args: &Value) -> Result<String> {
        if let Some(name) = args["secret"].as_str() {
            return self
                .state
                .secrets
                .value(name)
                .map(|v| v.to_string())
                .ok_or_else(|| {
                    McpError::new(
                        "browser_denied",
                        format!(
                            "secret {name:?} is not available; request it with the secret tool"
                        ),
                    )
                });
        }
        args["value"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| McpError::new("browser_error", "fill needs value or secret"))
    }

    async fn perform(&self, action: &str, args: &Value) -> Result<()> {
        let page = &self.tab.page;
        match action {
            "click" => {
                let (_, r) = self.target(args, "ref").await?;
                self.click_at(r.center(), args).await
            }
            "hover" => {
                let (_, r) = self.target(args, "ref").await?;
                self.pointer("move", r.center(), "none", 0, 0, 0).await
            }
            "focus" => {
                let (b, _) = self.target(args, "ref").await?;
                mcp_cdp::focus(page, b).await
            }
            "fill" => {
                let text = self.fill_text(args)?;
                let (b, _) = self.target(args, "ref").await?;
                mcp_cdp::focus(page, b).await?;
                mcp_cdp::call_on(page, b, "function(){if(this.select)this.select();else{const r=document.createRange();r.selectNodeContents(this);const s=getSelection();s.removeAllRanges();s.addRange(r)}}", vec![]).await?;
                if text.is_empty() {
                    self.press("Backspace").await
                } else {
                    self.insert(&text).await
                }
            }
            "type" | "insert_text" => {
                if args["ref"].is_string() {
                    let (b, _) = self.target(args, "ref").await?;
                    mcp_cdp::focus(page, b).await?;
                }
                self.insert(
                    args["text"]
                        .as_str()
                        .ok_or_else(|| McpError::new("browser_error", "text is required"))?,
                )
                .await
            }
            "press" => {
                if args["ref"].is_string() {
                    let (b, _) = self.target(args, "ref").await?;
                    mcp_cdp::focus(page, b).await?;
                }
                self.press(
                    args["key"]
                        .as_str()
                        .ok_or_else(|| McpError::new("browser_error", "key is required"))?,
                )
                .await
            }
            "check" => {
                let (b, r) = self.target(args, "ref").await?;
                let now = mcp_cdp::call_on(page, b, "function(){return !!this.checked}", vec![])
                    .await?
                    == Value::Bool(true);
                if now != (args["on"] != false) {
                    self.click_at(r.center(), &json!({})).await?;
                }
                Ok(())
            }
            "select_option" => {
                let (b, _) = self.target(args, "ref").await?;
                let wanted = args["value"]
                    .as_str()
                    .or(args["label"].as_str())
                    .ok_or_else(|| {
                        McpError::new("browser_error", "select_option needs value or label")
                    })?;
                let ok = mcp_cdp::call_on(page, b, "function(w){const o=[...this.options].find(o=>o.value===w||o.label===w||o.text===w);if(!o||o.disabled)return false;this.value=o.value;this.dispatchEvent(new Event('input',{bubbles:true}));this.dispatchEvent(new Event('change',{bubbles:true}));return true}", vec![json!(wanted)]).await?;
                if ok == Value::Bool(true) {
                    Ok(())
                } else {
                    Err(McpError::new(
                        "browser_not_interactable",
                        format!("no enabled option {wanted:?}"),
                    )
                    .with(json!({"reason":"no such option"})))
                }
            }
            "drag" => {
                let (_, from) = self.target(args, "from").await?;
                let (_, to) = self.target(args, "to").await?;
                self.pointer("move", from.center(), "none", 0, 0, 0).await?;
                self.pointer("down", from.center(), "left", 1, 1, 0).await?;
                self.pointer("move", to.center(), "left", 1, 0, 0).await?;
                self.pointer("up", to.center(), "left", 0, 1, 0).await
            }
            "upload" => {
                let (b, _) = self.target(args, "ref").await?;
                let paths: Vec<String> = args["paths"]
                    .as_array()
                    .map(|p| {
                        p.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let root = self.root.ok_or_else(|| {
                    McpError::new("browser_denied", "no repository for this caller")
                })?;
                let files = contain_uploads(&paths, root, |p| {
                    tuic_ipc::paths::canonicalize_verbatim(p).ok()
                })?;
                let params = SetFileInputFilesParams::builder()
                    .files(files)
                    .backend_node_id(BackendNodeId::new(b))
                    .build()
                    .map_err(fail)?;
                page.execute(params).await.map(drop).map_err(fail)
            }
            "scroll" => {
                let at = match args["ref"].as_str() {
                    Some(_) => self.target(args, "ref").await?.1.center(),
                    None => (200.0, 200.0),
                };
                self.input(json!({"type":"wheel","x":at.0,"y":at.1,"dx":args["dx"].as_f64().unwrap_or(0.0),"dy":args["dy"].as_f64().unwrap_or(0.0),"mods":0})).await
            }
            "mouse" => {
                let at = (
                    args["x"].as_f64().unwrap_or(0.0),
                    args["y"].as_f64().unwrap_or(0.0),
                );
                match args["action"].as_str().unwrap_or("move") {
                    "click" => self.click_at(at, args).await,
                    "down" => {
                        self.pointer(
                            "down",
                            at,
                            args["button"].as_str().unwrap_or("left"),
                            1,
                            1,
                            0,
                        )
                        .await
                    }
                    "up" => {
                        self.pointer("up", at, args["button"].as_str().unwrap_or("left"), 0, 1, 0)
                            .await
                    }
                    _ => self.pointer("move", at, "none", 0, 0, 0).await,
                }
            }
            "wait" => mcp_wait::wait_for(page, args).await,
            other => Err(McpError::new(
                "browser_error",
                format!("unknown action {other}"),
            )),
        }
    }
}

/// Runs one action under the full contract and returns `{ok, effects}`.
pub(crate) async fn run(actor: &Actor<'_>, action: &str, args: &Value) -> Result<Value> {
    let page = &actor.tab.page;
    if let Some(expected) = args["expect_url"].as_str() {
        let actual = page.url().await.ok().flatten().unwrap_or_default();
        if !actual.contains(expected) {
            return Err(McpError::new(
                "browser_expected_url_mismatch",
                "the page is not the expected one; nothing was done",
            )
            .with(json!({"expected": expected, "actual": actual, "may_have_started": false})));
        }
    }
    if is_keyboard(action) {
        let composing = actor.tab.input.lock().await.composing();
        if user_is_typing(
            actor.tab.pages.agent.last_user_key(),
            composing,
            Instant::now(),
        ) {
            return Err(McpError::new(
                "browser_user_typing",
                "the user is typing in this tab; retry in a moment",
            ));
        }
    }
    let collector = Collector::start(actor.state, actor.id, actor.tab).await;
    let (label, target) = describe_action(actor, action, args).await;
    events::emit(
        actor.state,
        actor.id,
        &BrowserEvent::AgentAction {
            phase: "start".into(),
            label,
            target: target.0,
            pointer: target.1,
        },
    );
    let outcome = actor.perform(action, args).await;
    let effects = match outcome {
        Ok(()) => collector.finish(actor.tab).await,
        Err(error) => Err(error),
    };
    events::emit(
        actor.state,
        actor.id,
        &BrowserEvent::AgentAction {
            phase: "end".into(),
            label: String::new(),
            target: None,
            pointer: None,
        },
    );
    Ok(json!({"ok": true, "effects": effects?}))
}

type Overlay = (Option<Value>, Option<Value>);

/// The pill text and, for ref actions, the highlighted box and ghost pointer.
async fn describe_action(actor: &Actor<'_>, action: &str, args: &Value) -> (String, Overlay) {
    let verb = match action {
        "click" => "clicking",
        "fill" => "filling",
        "hover" => "hovering",
        "type" | "insert_text" => "typing into",
        "press" => "pressing a key in",
        "drag" => "dragging",
        "upload" => "uploading to",
        "scroll" => "scrolling",
        "select_option" => "choosing in",
        "check" => "toggling",
        _ => "working in",
    };
    let Some(backend) = args["ref"]
        .as_str()
        .or(args["from"].as_str())
        .and_then(|r| actor.tab.pages.agent.backend_of(r).ok())
    else {
        return (format!("Agent is {verb} the page"), (None, None));
    };
    let name = actor.describe(backend).await;
    let overlay = mcp_cdp::bounds(&actor.tab.page, backend)
        .await
        .ok()
        .flatten()
        .map(|r| {
            let c = r.center();
            (
                json!({"x":r.x,"y":r.y,"width":r.width,"height":r.height,"ref":args["ref"]}),
                json!({"x":c.0,"y":c.1}),
            )
        });
    let (target, pointer) = overlay.map_or((None, None), |(t, p)| (Some(t), Some(p)));
    (format!("Agent is {verb} “{name}”"), (target, pointer))
}

#[cfg(test)]
#[path = "mcp_act_tests.rs"]
mod tests;
