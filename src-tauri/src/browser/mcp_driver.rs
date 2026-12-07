//! The browser an agent drives: `CdpDriver` for the embedded tab (everything)
//! and `ExtensionDriver` for the user's external browser through Design Mode
//! (navigate, reload, screenshot, eval, errors; the rest is unsupported there).
use super::mcp_act::{self, Actor};
use super::mcp_cdp::{self, Result, fail};
use super::mcp_effects::Collector;
use super::mcp_guard::{self, McpError};
use super::mcp_snapshot::{self, Options};
use crate::AppState;
use futures_util::future::lazy;
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) fn unsupported() -> McpError {
    McpError::new(
        "unsupported_on_external_browser",
        "the browser bound through the Design Mode extension supports navigate, reload, screenshot, eval and errors only",
    )
}

pub(crate) trait BrowserDriver {
    fn navigate(&self, url: &str) -> impl Future<Output = Result<Value>> + Send;
    fn reload(&self) -> impl Future<Output = Result<Value>> + Send;
    fn screenshot(&self, args: &Value) -> impl Future<Output = Result<Value>> + Send;
    fn eval(&self, args: &Value) -> impl Future<Output = Result<Value>> + Send;
    fn errors(&self) -> impl Future<Output = Result<Value>> + Send;
    fn snapshot(&self, _args: &Value) -> impl Future<Output = Result<Value>> + Send {
        async { Err(unsupported()) }
    }
    /// Everything else: click, fill, type, press, wait, back, text, read, console, dialog ...
    fn act(&self, _action: &str, _args: &Value) -> impl Future<Output = Result<Value>> + Send {
        async { Err(unsupported()) }
    }
}

/// An embedded tab of the caller's repository.
pub(crate) struct CdpDriver<'a> {
    pub actor: Actor<'a>,
}

const READ_MARKDOWN: &str = include_str!("js/read_markdown.js");

fn options_of(args: &Value) -> Options {
    Options {
        interactive: args["interactive"] == true,
        urls: args["urls"] == true,
        depth: args["depth"].as_u64().map_or(0, |d| d as usize),
    }
}

fn paged(text: &str, args: &Value, extra: Value) -> Result<Value> {
    let offset = args["offset"].as_u64().map_or(0, |o| o as usize);
    let (page, next) =
        mcp_snapshot::page(text, offset).map_err(|m| McpError::new("browser_error", m))?;
    let mut out = json!({"evidence": crate::design_mode::extension::fenced(page), "total_bytes": text.len(), "next_offset": next});
    if let (Some(map), Some(more)) = (out.as_object_mut(), extra.as_object()) {
        map.extend(more.clone());
    }
    Ok(out)
}

impl CdpDriver<'_> {
    fn page(&self) -> &chromiumoxide::Page {
        &self.actor.tab.page
    }

    async fn nav(&self, work: impl Future<Output = Result<()>>) -> Result<Value> {
        let collector = Collector::start(self.actor.state, self.actor.id, self.actor.tab).await;
        work.await?;
        Ok(json!({"ok": true, "effects": collector.finish(self.actor.tab).await?}))
    }
}

impl CdpDriver<'_> {
    /// Device emulation. The agent's override wins over the canvas size until
    /// `reset` (see `mcp_viewport`).
    async fn viewport(&self, args: &Value) -> Result<Value> {
        use chromiumoxide::cdp::browser_protocol::emulation::{
            ClearDeviceMetricsOverrideParams, SetDeviceMetricsOverrideParams,
            SetTouchEmulationEnabledParams,
        };
        let page = self.page();
        let emulation = &self.actor.tab.pages.agent.emulation;
        if args["reset"] == true {
            emulation.set(None);
            page.execute(ClearDeviceMetricsOverrideParams::default())
                .await
                .map_err(fail)?;
            page.execute(SetTouchEmulationEnabledParams::new(false))
                .await
                .map_err(fail)?;
            self.actor.tab.restart_stream();
            return Ok(json!({"ok": true, "viewport": "reset to the tab size"}));
        }
        let dim = |key: &str| {
            args[key]
                .as_u64()
                .filter(|v| (1..=10_000).contains(v))
                .map(|v| v as u32)
                .ok_or_else(|| McpError::new("browser_error", format!("{key} must be 1..10000")))
        };
        let value = super::mcp_viewport::Override {
            width: dim("width")?,
            height: dim("height")?,
            scale: args["scale"].as_f64().unwrap_or(0.0).clamp(0.0, 4.0),
            mobile: args["mobile"] == true,
        };
        emulation.set(Some(value));
        let params = SetDeviceMetricsOverrideParams::builder()
            .width(i64::from(value.width))
            .height(i64::from(value.height))
            .device_scale_factor(value.scale)
            .mobile(value.mobile)
            .build()
            .map_err(fail)?;
        page.execute(params).await.map_err(fail)?;
        let mut touch = SetTouchEmulationEnabledParams::new(value.mobile);
        touch.max_touch_points = value.mobile.then_some(5);
        page.execute(touch).await.map_err(fail)?;
        self.actor.tab.restart_stream();
        Ok(
            json!({"ok": true, "viewport": {"width": value.width, "height": value.height, "scale": value.scale, "mobile": value.mobile}}),
        )
    }
}

impl BrowserDriver for CdpDriver<'_> {
    async fn navigate(&self, url: &str) -> Result<Value> {
        super::self_origin::check(self.actor.state, url)
            .map_err(|message| McpError::new(super::self_origin::CODE, message))?;
        let url = mcp_guard::authorize_navigate(url, super::service::consent(), self.actor.id)?;
        self.nav(async { self.page().goto(url.as_str()).await.map(drop).map_err(fail) })
            .await
    }

    async fn reload(&self) -> Result<Value> {
        self.nav(async { self.page().reload().await.map(drop).map_err(fail) })
            .await
    }

    async fn screenshot(&self, args: &Value) -> Result<Value> {
        use base64::Engine;
        let webp = args["format"].as_str() != Some("png");
        let quality = args["quality"].as_i64().unwrap_or(25).clamp(1, 100);
        let shot =
            mcp_cdp::screenshot(self.page(), webp, quality, args["full_page"] == true).await?;
        let capture = crate::design_mode::captures::Capture::from_data_url(
            &shot.data_url,
            crate::design_mode::captures::MAX_PNG_BYTES,
        )
        .map_err(|m| McpError::new("browser_error", m))?;
        Ok(
            json!({"format": capture.format, "quality": webp.then_some(quality), "bytes": capture.bytes.len(), "mediaType": capture.media_type,
            "image": {"type":"image","mimeType":capture.media_type,"data": base64::engine::general_purpose::STANDARD.encode(&capture.bytes)}}),
        )
    }

    async fn eval(&self, args: &Value) -> Result<Value> {
        let url = self.page().url().await.ok().flatten().unwrap_or_default();
        mcp_guard::authorize_eval(&url, super::service::consent(), self.actor.id)?;
        let value = match (args["function"].as_str(), args["script"].as_str()) {
            (Some(function), _) => {
                let backend = match args["ref"].as_str() {
                    Some(r) => Some(self.actor.tab.pages.agent.backend_of(r)?),
                    None => None,
                };
                match backend {
                    Some(b) => mcp_cdp::call_on(self.page(), b, function, vec![]).await?,
                    None => mcp_cdp::evaluate(self.page(), &format!("({function})()")).await?,
                }
            }
            (None, Some(script)) => mcp_cdp::evaluate(self.page(), script).await?,
            _ => {
                return Err(McpError::new(
                    "browser_error",
                    "eval needs function or script",
                ));
            }
        };
        let text = crate::redaction::redact_secrets(&serde_json::to_string(&value).map_err(fail)?);
        paged(&text, args, json!({}))
    }

    fn errors(&self) -> impl Future<Output = Result<Value>> + Send {
        // Read the live console when this future is polled, not when it is made.
        lazy(move |_| {
            let entries = self.actor.tab.pages.agent.console_since(0);
            let text = entries
                .iter()
                .map(|e| format!("[{}] {}", e.level, e.text))
                .collect::<Vec<_>>()
                .join("\n");
            paged(
                if text.is_empty() {
                    "No captured page errors"
                } else {
                    &text
                },
                &json!({}),
                json!({"count": entries.len()}),
            )
        })
    }

    async fn snapshot(&self, args: &Value) -> Result<Value> {
        let options = options_of(args);
        let within = match args["selector"].as_str() {
            Some(selector) => Some(
                mcp_cdp::query_selector(self.page(), selector)
                    .await?
                    .ok_or_else(|| {
                        McpError::new(
                            "browser_not_interactable",
                            format!("no element matches {selector:?}"),
                        )
                        .with(json!({"reason":"selector matched nothing"}))
                    })?,
            ),
            None => None,
        };
        let nodes = mcp_cdp::fetch_ax(self.page()).await?;
        let agent = &self.actor.tab.pages.agent;
        let before = agent.previous();
        let snapshot = agent.adopt(mcp_snapshot::build(&nodes, options, within), options, true);
        if args["delta"] == true
            && let Some((before, _)) = before
        {
            return Ok(match mcp_snapshot::delta(&before, &snapshot) {
                None => json!({"snapshot": "unchanged"}),
                Some((lines, removed)) => {
                    json!({"snapshot": crate::design_mode::extension::fenced(&lines), "removed": removed})
                }
            });
        }
        paged(
            &mcp_snapshot::render(&snapshot),
            args,
            json!({"url": self.page().url().await.ok().flatten()}),
        )
    }

    async fn act(&self, action: &str, args: &Value) -> Result<Value> {
        let page = self.page();
        match action {
            "back" | "forward" | "text" | "read" | "console" | "dialog" | "network"
            | "viewport" | "annotations" => {}
            _ => return mcp_act::run(&self.actor, action, args).await,
        }
        match action {
            "back" | "forward" => {
                let script = format!("history.{action}()");
                self.nav(async { mcp_cdp::evaluate(page, &script).await.map(drop) })
                    .await
            }
            "text" => {
                let backend = self
                    .actor
                    .tab
                    .pages
                    .agent
                    .backend_of(args["ref"].as_str().unwrap_or(""))?;
                let text = mcp_cdp::call_on(
                    page,
                    backend,
                    "function(){return this.innerText||this.value||''}",
                    vec![],
                )
                .await?;
                paged(text.as_str().unwrap_or(""), args, json!({}))
            }
            "read" => {
                let text = mcp_cdp::evaluate(page, READ_MARKDOWN).await?;
                paged(
                    text.as_str().unwrap_or(""),
                    args,
                    json!({"url": page.url().await.ok().flatten(), "format": "markdown"}),
                )
            }
            "network" => {
                let limit = args["limit"].as_u64().unwrap_or(50) as usize;
                let ring = self.actor.tab.pages.agent.network.lock().unwrap();
                let rows: Vec<_> = ring
                    .last(limit)
                    .into_iter()
                    .map(|r| json!({"method": r.method, "url": r.url, "status": r.status, "mime": r.mime, "bytes": r.bytes, "ms": r.ms, "failed": r.failed}))
                    .collect();
                Ok(json!({"requests": rows}))
            }
            "viewport" => self.viewport(args).await,
            "annotations" => self
                .actor
                .tab
                .pages
                .design
                .annotations()
                .map_err(|m| McpError::new("browser_error", m)),
            "console" => {
                let limit = args["limit"].as_u64().unwrap_or(50) as usize;
                let all = self.actor.tab.pages.agent.console_since(0);
                let tail: Vec<_> = all
                    .iter()
                    .rev()
                    .take(limit)
                    .rev()
                    .map(|e| json!({"level": e.level, "text": e.text}))
                    .collect();
                Ok(json!({"entries": tail}))
            }
            _ => {
                let id = self
                    .actor
                    .tab
                    .pages
                    .dialogs
                    .current_id()
                    .ok_or_else(|| McpError::new("browser_dialog_open", "no dialog is open"))?;
                let accept = args["accept"] == true || args["dismiss"] != true;
                super::dialogs::answer(
                    page,
                    &self.actor.tab.pages,
                    &id,
                    accept,
                    args["text"].as_str().map(str::to_owned),
                )
                .await
                .map_err(fail)?;
                Ok(json!({"ok": true}))
            }
        }
    }
}

/// The user's external browser bound through the Design Mode extension.
pub(crate) struct ExtensionDriver {
    pub state: Arc<AppState>,
    pub repo: String,
}

impl ExtensionDriver {
    async fn command(&self, action: &str, fields: Value) -> Result<Value> {
        crate::design_mode::browser_command(&self.state, &self.repo, action, fields)
            .await
            .map_err(|m| McpError::new("browser_error", m))
    }
}

impl BrowserDriver for ExtensionDriver {
    async fn navigate(&self, url: &str) -> Result<Value> {
        crate::design_mode::navigate(&self.state, &self.repo, url)
            .await
            .map_err(|m| McpError::new("browser_denied", m))
    }

    async fn reload(&self) -> Result<Value> {
        crate::design_mode::reload(&self.state, &self.repo)
            .await
            .map_err(|m| McpError::new("browser_error", m))
    }

    async fn screenshot(&self, args: &Value) -> Result<Value> {
        let mut fields = json!({});
        for key in ["format", "quality", "max_long_edge"] {
            if let Some(value) = args.get(key) {
                fields[key] = value.clone();
            }
        }
        self.command("screenshot", fields).await
    }

    async fn eval(&self, args: &Value) -> Result<Value> {
        let script = args["script"]
            .as_str()
            .or(args["function"].as_str())
            .ok_or_else(|| McpError::new("browser_error", "eval needs script"))?;
        let mut fields = json!({"script": script});
        if let Some(offset) = args.get("offset") {
            fields["result_offset"] = offset.clone();
        }
        self.command("eval", fields).await
    }

    async fn errors(&self) -> Result<Value> {
        self.command("errors", json!({})).await
    }
}
