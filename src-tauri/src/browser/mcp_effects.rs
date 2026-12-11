//! What an agent action did to the page, so the agent rarely needs a second
//! snapshot: url/title changes, new tabs (popups), downloads, console errors,
//! the page delta and whether the page settled. Also feeds the console ring.
use super::mcp_cdp::{self, Result};
use super::mcp_guard::McpError;
use super::mcp_snapshot::{self, Options};
use super::mcp_state::AgentState;
use super::page_state::PageState;
use super::service::Tab;
use crate::AppState;
use crate::app_event_bus::SharedAppEventReceiver;
use crate::state::AppEvent;
use chromiumoxide::Page;
use chromiumoxide::cdp::js_protocol::runtime::{EventConsoleApiCalled, EventExceptionThrown};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// How long the page may stay quiet-but-loading before the action reports `settled: false`.
const SETTLE_LIMIT: Duration = Duration::from_secs(3);
const QUIET: Duration = Duration::from_millis(250);

/// Keeps the console ring of one tab (errors and warnings only).
pub(crate) async fn console_listen(page: Page, pages: Arc<PageState>) {
    let (Ok(mut calls), Ok(mut thrown)) = (
        page.event_listener::<EventConsoleApiCalled>().await,
        page.event_listener::<EventExceptionThrown>().await,
    ) else {
        return;
    };
    loop {
        tokio::select! {
            Some(call) = calls.next() => {
                let level = call.r#type.as_ref();
                if matches!(level, "error" | "warning" | "assert") {
                    let text = call.args.iter().map(|a| a.value.as_ref().map_or_else(|| a.description.clone().unwrap_or_default(), |v| v.to_string())).collect::<Vec<_>>().join(" ");
                    pages.agent.push_console(level, text);
                }
            }
            Some(error) = thrown.next() => {
                pages.agent.push_console("exception", error.exception_details.text.clone());
            }
            else => break,
        }
    }
}

type Net<T> = chromiumoxide::listeners::EventStream<T>;

/// The Network domain's event streams of one page. Created before the first
/// navigation so the page's own load is recorded.
pub(crate) struct NetworkStreams {
    started: Net<chromiumoxide::cdp::browser_protocol::network::EventRequestWillBeSent>,
    responded: Net<chromiumoxide::cdp::browser_protocol::network::EventResponseReceived>,
    finished: Net<chromiumoxide::cdp::browser_protocol::network::EventLoadingFinished>,
    failed: Net<chromiumoxide::cdp::browser_protocol::network::EventLoadingFailed>,
}

pub(crate) async fn network_streams(page: &Page) -> Option<NetworkStreams> {
    use chromiumoxide::cdp::browser_protocol::network::EnableParams;
    page.execute(EnableParams::default()).await.ok()?;
    Some(NetworkStreams {
        started: page.event_listener().await.ok()?,
        responded: page.event_listener().await.ok()?,
        finished: page.event_listener().await.ok()?,
        failed: page.event_listener().await.ok()?,
    })
}

/// Keeps the network ring of one tab.
pub(crate) async fn network_pump(mut streams: NetworkStreams, pages: Arc<PageState>) {
    let ring = &pages.agent.network;
    loop {
        tokio::select! {
            Some(e) = streams.started.next() => ring.lock().unwrap().started(e.request_id.inner(), &e.request.method, &e.request.url, *e.timestamp.inner()),
            Some(e) = streams.responded.next() => ring.lock().unwrap().responded(e.request_id.inner(), e.response.status, &e.response.mime_type),
            Some(e) = streams.finished.next() => ring.lock().unwrap().finished(e.request_id.inner(), e.encoded_data_length, *e.timestamp.inner(), false),
            Some(e) = streams.failed.next() => ring.lock().unwrap().finished(e.request_id.inner(), 0.0, *e.timestamp.inner(), true),
            else => break,
        }
    }
}

/// Collects the effects of one action. Start it before acting.
pub(crate) struct Collector {
    events: SharedAppEventReceiver,
    tab_id: u64,
    url: String,
    title: String,
    console_mark: u64,
    /// The page as the agent would see it before acting (full tree, refs stable).
    baseline: Option<mcp_snapshot::Snapshot>,
}

impl Collector {
    pub(crate) async fn start(state: &Arc<AppState>, tab_id: u64, tab: &Tab) -> Self {
        Self {
            events: state.event_bus.subscribe_shared(),
            tab_id,
            url: tab.page.url().await.ok().flatten().unwrap_or_default(),
            title: tab
                .page
                .get_title()
                .await
                .ok()
                .flatten()
                .unwrap_or_default(),
            console_mark: tab.pages.agent.console_seq(),
            baseline: full_snapshot(&tab.page, &tab.pages.agent).await,
        }
    }

    /// Waits for the page to settle, then reports. A dialog or file chooser opened by
    /// the action is an error, not an effect: the agent must answer it first.
    pub(crate) async fn finish(mut self, tab: &Tab) -> Result<Value> {
        let (mut loading, mut settled) = (false, true);
        let deadline = tokio::time::Instant::now() + SETTLE_LIMIT;
        let mut report = Effects::default();
        loop {
            while let Ok(event) = self.events.try_recv() {
                report.take(self.tab_id, &event.event, &mut loading);
            }
            if report.dialog.is_some() || report.chooser.is_some() {
                break;
            }
            if !loading && report.quiet_for(QUIET) {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                settled = !loading;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if let Some(dialog) = report.dialog {
            return Err(McpError::new(
                "browser_dialog_opened",
                "the action opened a JavaScript dialog; answer it with dialog",
            )
            .with(json!({"dialog": dialog})));
        }
        if report.chooser.is_some() {
            return Err(McpError::new(
                "browser_file_chooser_opened",
                "the action opened a file chooser, which was closed; use upload with the repository paths",
            ));
        }
        let url = tab.page.url().await.ok().flatten().unwrap_or_default();
        let title = tab
            .page
            .get_title()
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let mut effects = json!({"settled": settled, "loading": loading});
        if url != self.url {
            effects["url"] = json!({"from": self.url, "to": url});
        }
        if title != self.title {
            effects["title"] = json!({"from": self.title, "to": title});
        }
        if !report.new_tabs.is_empty() {
            effects["new_tabs"] = json!(report.new_tabs);
        }
        if !report.downloads.is_empty() {
            effects["downloads"] = json!(report.downloads);
        }
        let errors: Vec<String> = tab
            .pages
            .agent
            .console_since(self.console_mark)
            .into_iter()
            .filter(|e| e.level != "warning")
            .map(|e| e.text)
            .collect();
        if !errors.is_empty() {
            effects["console_errors"] = json!(errors);
        }
        effects["page"] = page_effect(self.baseline.as_ref(), &tab.page, &tab.pages.agent).await;
        Ok(effects)
    }
}

async fn full_snapshot(page: &Page, agent: &AgentState) -> Option<mcp_snapshot::Snapshot> {
    let nodes = mcp_cdp::fetch_ax(page).await.ok()?;
    Some(agent.adopt(
        mcp_snapshot::build(&nodes, Options::default(), None),
        Options::default(),
        false,
    ))
}

/// `"unchanged"`, or the snapshot lines added or replaced (with refs) and how many left.
/// Compared on the full tree, whatever mode the agent's own snapshot used.
async fn page_effect(
    before: Option<&mcp_snapshot::Snapshot>,
    page: &Page,
    agent: &AgentState,
) -> Value {
    let (Some(before), Some(after)) = (before, full_snapshot(page, agent).await) else {
        return json!("unchanged");
    };
    match mcp_snapshot::delta(before, &after) {
        None => json!("unchanged"),
        Some((lines, removed)) => json!({"changed": lines, "removed": removed}),
    }
}

#[derive(Default)]
struct Effects {
    dialog: Option<Value>,
    chooser: Option<Value>,
    new_tabs: Vec<Value>,
    downloads: Vec<Value>,
    last_event: Option<tokio::time::Instant>,
}

impl Effects {
    fn quiet_for(&self, quiet: Duration) -> bool {
        self.last_event.is_none_or(|t| t.elapsed() >= quiet)
    }

    fn take(&mut self, tab_id: u64, event: &AppEvent, loading: &mut bool) {
        let AppEvent::BrowserTab { tab_id: id, event } = event else {
            return;
        };
        if *id != tab_id {
            return;
        }
        self.last_event = Some(tokio::time::Instant::now());
        match event["type"].as_str() {
            Some("navigated") => *loading = event["loading"] == true,
            Some("dialog") => self.dialog = Some(event.clone()),
            Some("file_chooser") => self.chooser = Some(event.clone()),
            Some("popup") => self.new_tabs.push(json!({"tab_id": event["tabId"], "url": event["url"], "opener": tab_id.to_string()})),
            Some("download") if event["state"] == "started" || event["state"] == "completed" => {
                self.downloads.push(json!({"filename": event["filename"], "state": event["state"], "path": event["path"]}));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "mcp_effects_tests.rs"]
mod tests;
