//! Tab registry and operations behind the six `browser_*` commands. Tauri
//! commands and HTTP routes both call these, so the two transports cannot
//! drift.
use super::events::{self, BrowserEvent};
use super::input_bridge::{self, InputState};
use super::page_state::PageState;
use super::page_wiring;
use super::port::BrowserError;
use super::process::TabId;
use super::screencast::{self, Frame, Relay, Viewport};
use super::screencast_cdp::ChromePort;
use super::shared;
use super::{dialogs, downloads, file_chooser, nav_events, popups};
use crate::AppState;
use chromiumoxide::Page;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::{Mutex as AsyncMutex, mpsc};

pub(crate) struct Tab {
    relay: Relay,
    pub(crate) page: Page,
    pub(crate) input: AsyncMutex<InputState>,
    pub(crate) pages: Arc<PageState>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Tab {
    /// Makes the screencast pick up a changed viewport (it restarts only when its input changes).
    pub(crate) fn restart_stream(&self) {
        if let Some(user) = self.pages.agent.emulation.user() {
            self.relay.viewport(Viewport {
                width: 0,
                height: 0,
                dpr: user.dpr,
            });
            self.relay.viewport(user);
        }
    }
}

/// Tab ids are strings on the wire.
pub(crate) fn parse_id(id: &str) -> Result<u64, String> {
    id.parse()
        .map_err(|_| format!("invalid browser tab id {id:?}"))
}

static TABS: LazyLock<Mutex<HashMap<u64, Arc<Tab>>>> = LazyLock::new(Mutex::default);
/// The tab an agent of a repository drives by default: the last one opened or selected.
static CURRENT: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(Mutex::default);
static CONSENT: LazyLock<super::mcp_guard::Consent> = LazyLock::new(Default::default);

/// The owner's agent-consent choices (see `mcp_guard::Consent`).
pub(crate) fn consent() -> &'static super::mcp_guard::Consent {
    &CONSENT
}

pub(crate) fn entry(id: u64) -> Option<Arc<Tab>> {
    TABS.lock().unwrap().get(&id).cloned()
}

/// Tabs of one repository, oldest first.
pub(crate) fn tabs_of_repo(repo: &str) -> Vec<(u64, Arc<Tab>)> {
    let mut tabs: Vec<_> = TABS
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, t)| t.pages.agent.repo.as_deref() == Some(repo))
        .map(|(id, t)| (*id, t.clone()))
        .collect();
    tabs.sort_by_key(|(id, _)| *id);
    tabs
}

pub(crate) fn set_current(repo: &str, id: u64) {
    CURRENT.lock().unwrap().insert(repo.to_string(), id);
}

/// The repository's current tab, falling back to its newest one.
pub(crate) fn current_of(repo: &str) -> Option<u64> {
    let current = CURRENT
        .lock()
        .unwrap()
        .get(repo)
        .copied()
        .filter(|id| entry(*id).is_some());
    current.or_else(|| tabs_of_repo(repo).last().map(|(id, _)| *id))
}

/// What `browser_open` resolves to on both transports: `{tabId}` or
/// `{error:{code,message}}` (code `browser_not_installed`).
#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum OpenResult {
    Opened {
        #[serde(rename = "tabId")]
        tab_id: String,
    },
    Failed {
        error: OpenError,
    },
}

#[derive(Serialize)]
pub(crate) struct OpenError {
    pub code: &'static str,
    pub message: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NavigateTarget {
    pub url: Option<String>,
    /// `back`, `forward` or `reload`.
    pub action: Option<String>,
}

fn tab(id: u64) -> Result<Arc<Tab>, String> {
    TABS.lock()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| format!("browser tab {id} not found"))
}

/// `repo_path` is accepted for the contract; it will scope the tab to a repo
/// once the UI keys tabs by branch. An empty `url` opens `about:blank`.
pub(crate) async fn open(
    state: &Arc<AppState>,
    url: &str,
    repo_path: Option<&str>,
) -> Result<OpenResult, String> {
    let url = if url.is_empty() { "about:blank" } else { url };
    if super::self_origin::check(state, url).is_err() {
        return Ok(OpenResult::Failed {
            error: OpenError {
                code: super::self_origin::CODE,
                message: super::self_origin::MESSAGE.to_owned(),
            },
        });
    }
    let (TabId(id), page) = match shared().open_tab("about:blank").await {
        Ok(opened) => opened,
        Err(BrowserError::NotInstalled(missing)) => {
            return Ok(OpenResult::Failed {
                error: OpenError {
                    code: missing.code(),
                    message: missing.to_string(),
                },
            });
        }
        Err(other) => return Err(other.to_string()),
    };
    // Hooks run on new documents: wire the blank page, then go where asked.
    register(state, id, page.clone(), repo_path.map(str::to_owned)).await?;
    if url != "about:blank" {
        page.goto(url).await.map_err(|e| e.to_string())?;
    }
    Ok(OpenResult::Opened {
        tab_id: id.to_string(),
    })
}

/// Wires a page (hooks, bindings, streams, page events) and registers it as tab `id`.
async fn register(
    state: &Arc<AppState>,
    id: u64,
    page: Page,
    repo: Option<String>,
) -> Result<(), String> {
    let input = InputState::default();
    let pages = Arc::new(PageState::new(repo.clone()));
    let relay = screencast::spawn(|relay| {
        ChromePort::new(page.clone(), relay, pages.agent.emulation.clone())
    });
    let wiring = page_wiring::install(state.clone(), id, &page, input.gate.clone())
        .await
        .map_err(|error| format!("browser page wiring failed: {error}"))?;
    let mut tasks = vec![
        wiring,
        tokio::spawn(nav_events::listen(
            state.clone(),
            id,
            page.clone(),
            pages.clone(),
        )),
        tokio::spawn(super::mcp_effects::console_listen(
            page.clone(),
            pages.clone(),
        )),
        tokio::spawn(dialogs::listen(
            state.clone(),
            id,
            page.clone(),
            pages.clone(),
        )),
        tokio::spawn(file_chooser::listen(
            state.clone(),
            id,
            page.clone(),
            pages.clone(),
        )),
    ];
    if let Some(streams) = super::mcp_effects::network_streams(&page).await {
        tasks.push(tokio::spawn(super::mcp_effects::network_pump(
            streams,
            pages.clone(),
        )));
    }
    if let Some(session) = shared().session().await {
        let own = page.target_id().inner().clone();
        let popups = session.notices.popups.subscribe();
        tasks.push(tokio::spawn(popups::listen(state.clone(), id, own, popups)));
        let downloads = session.notices.downloads.subscribe();
        tasks.push(tokio::spawn(downloads::listen(
            state.clone(),
            id,
            page.clone(),
            downloads,
        )));
    }
    let entry = Tab {
        relay,
        page,
        input: AsyncMutex::new(input),
        pages,
        tasks,
    };
    TABS.lock().unwrap().insert(id, Arc::new(entry));
    if let Some(repo) = repo {
        set_current(&repo, id);
    }
    Ok(())
}

/// A popup page becomes a tab of its own. Boxed: `register` starts the popup
/// listener, which calls this, and an opaque `async fn` cycle cannot prove `Send`.
pub(crate) fn adopt(
    state: Arc<AppState>,
    page: Page,
    repo: Option<String>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, String>> + Send>> {
    Box::pin(async move {
        let TabId(id) = shared().adopt_tab(page.clone()).await;
        register(&state, id, page, repo).await?;
        Ok(id)
    })
}

/// The owner's Agent control switch: consent for agents on the page's current host
/// (`eval`, remote navigation). Native window only; see `mcp_guard::Consent`.
pub(crate) async fn set_agent_control(tab_id: u64, on: bool) -> Result<(), String> {
    let page = tab(tab_id)?.page.clone();
    let url = page.url().await.ok().flatten().unwrap_or_default();
    let host = url::Url::parse(&url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .ok_or("this page has no host to allow")?;
    CONSENT.set(tab_id, &host, on);
    Ok(())
}

pub(crate) async fn file_chooser_reply(
    tab_id: u64,
    id: &str,
    paths: Option<Vec<String>>,
) -> Result<(), String> {
    let entry = tab(tab_id)?;
    file_chooser::reply(&entry.page, &entry.pages, id, paths).await
}

pub(crate) async fn close(state: &Arc<AppState>, tab_id: u64) -> Result<(), String> {
    let removed = TABS.lock().unwrap().remove(&tab_id);
    CONSENT.forget_tab(tab_id);
    CURRENT.lock().unwrap().retain(|_, id| *id != tab_id);
    if let Some(entry) = removed {
        entry.relay.stop();
        entry.tasks.iter().for_each(|task| task.abort());
        shared().close_tab(TabId(tab_id)).await;
        events::emit(state, tab_id, &BrowserEvent::Closed { reason: None });
    }
    Ok(())
}

/// Zero width or height hides the tab and stops the screencast.
pub(crate) fn resize(tab_id: u64, width: u32, height: u32, dpr: f64) -> Result<(), String> {
    tab(tab_id)?.relay.viewport(Viewport { width, height, dpr });
    Ok(())
}

pub(crate) fn drawn(tab_id: u64, seq: u32) -> Result<(), String> {
    tab(tab_id)?.relay.drawn(seq);
    Ok(())
}

pub(crate) async fn input(
    state: &Arc<AppState>,
    tab_id: u64,
    input: serde_json::Value,
) -> Result<(), String> {
    let entry = tab(tab_id)?;
    // An armed Design Mode pick takes the click; the page never sees it.
    if crate::design_mode::embedded::route_input(state, tab_id, &entry, &input).await {
        return Ok(());
    }
    let mut input_state = entry.input.lock().await;
    input_bridge::dispatch(
        &mut input_state,
        &entry.page,
        &entry.pages,
        state,
        tab_id,
        input,
    )
    .await
}

pub(crate) async fn navigate(
    state: &AppState,
    tab_id: u64,
    target: NavigateTarget,
) -> Result<(), String> {
    let page = tab(tab_id)?.page.clone();
    let result = match (target.url, target.action.as_deref()) {
        (Some(url), None) => {
            super::self_origin::check(state, &url)?;
            page.goto(url).await.map(drop)
        }
        (None, Some("reload")) => page.reload().await.map(drop),
        (None, Some("back")) => page.evaluate("history.back()").await.map(drop),
        (None, Some("forward")) => page.evaluate("history.forward()").await.map(drop),
        _ => return Err("navigate needs a url or an action of back, forward, reload".into()),
    };
    result.map_err(|e| e.to_string())
}

/// The frame stream of a tab. The screencast runs only while a subscription
/// lives: dropping it (WS closed, desktop channel gone) stops the stream, and a
/// new one resumes it with a fresh frame. A new subscriber replaces the old one.
pub(crate) struct Subscription {
    pub frames: mpsc::UnboundedReceiver<Frame>,
    relay: Relay,
    sink: screencast::WeakFrameSink,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(sink) = self.sink.upgrade() {
            self.relay.detach(sink);
        }
    }
}

pub(crate) fn subscribe(tab_id: u64) -> Result<Subscription, String> {
    let relay = tab(tab_id)?.relay.clone();
    let (sink, frames) = mpsc::unbounded_channel();
    let weak = sink.downgrade();
    relay.attach(sink);
    Ok(Subscription {
        frames,
        relay,
        sink: weak,
    })
}

/// Ends the current subscription (desktop channels have no close event).
pub(crate) fn unsubscribe(tab_id: u64) -> Result<(), String> {
    tab(tab_id)?.relay.release();
    Ok(())
}

/// Starts the consented Chrome for Testing download in the background and
/// returns at once; progress arrives as `chrome_download` events (tab id 0).
/// A second call while one runs is a no-op.
pub(crate) fn start_chrome_download(state: &Arc<AppState>) -> Result<(), String> {
    super::cft::platform_key()?;
    let Some(slot) = super::cft_download::claim() else {
        return Ok(());
    };
    let state = state.clone();
    tauri::async_runtime::spawn(async move {
        let _slot = slot;
        let send = |update: super::cft_download::Update| {
            events::emit(
                &state,
                0,
                &BrowserEvent::ChromeDownload {
                    state: update.state.into(),
                    received: update.received,
                    total: update.total,
                    message: update.message,
                },
            );
        };
        let outcome = super::cft_download::run(&send).await;
        send(match outcome {
            Ok(()) => super::cft_download::Update {
                state: "completed",
                received: 0,
                total: 0,
                message: None,
            },
            Err(message) => super::cft_download::Update {
                state: "failed",
                received: 0,
                total: 0,
                message: Some(message),
            },
        });
    });
    Ok(())
}
