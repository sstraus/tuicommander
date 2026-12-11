//! Design Mode on the embedded Browser tab: the user arms one pick, clicks the
//! canvas, and the element becomes a card in the TUIC side panel. The page
//! evidence is `extract.js` run through `Runtime.callFunctionOn`, the same
//! function and the same payload fields as the extension; cards go to the agent
//! through `send::send`, so the Markdown idle gate and the repository scope
//! rules are the extension's. See docs/design/design-mode-v2.md section 2.
use super::payload::{one_line, safe_url};
use crate::AppState;
use crate::browser::events::{self, BrowserEvent};
use crate::browser::input::{PointerKind, UiInput};
use crate::browser::service::{self, Tab};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const EXTRACT: &str = include_str!("extract.js");
const MAX_CARDS: usize = 32;
const MAX_COMMENT_BYTES: usize = 4096;

struct Card {
    id: String,
    raw: Value,
    comment: String,
}

#[derive(Default)]
struct Inner {
    armed: bool,
    /// The click that picked also releases: that release never reaches the page.
    swallow_up: bool,
    cards: Vec<Card>,
    next_id: u64,
}

/// Per-tab pick state: armed flag and the pending cards.
#[derive(Default)]
pub(crate) struct DesignState(Mutex<Inner>);

/// What the input path does with a pointer event while a pick is armed.
#[derive(Debug, PartialEq)]
pub(crate) enum Route {
    Pass,
    Swallow,
    Pick { x: f64, y: f64 },
}

/// A card as the side panel shows it. Page text is bounded and one line.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct CardView {
    pub id: String,
    pub tag: String,
    pub selector: String,
    pub url: String,
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct DesignView {
    pub armed: bool,
    pub cards: Vec<CardView>,
}

impl DesignState {
    /// Cheap check for the hot input path: only an armed pick needs the event parsed.
    pub(crate) fn active(&self) -> bool {
        let inner = self.0.lock().unwrap();
        inner.armed || inner.swallow_up
    }

    /// One pick per arm: the first left press disarms.
    pub(crate) fn route(&self, input: &UiInput) -> Route {
        let UiInput::Pointer {
            kind, x, y, button, ..
        } = input
        else {
            return Route::Pass;
        };
        let mut inner = self.0.lock().unwrap();
        match kind {
            PointerKind::Down if inner.armed && *button == crate::browser::input::Button::Left => {
                inner.armed = false;
                inner.swallow_up = true;
                Route::Pick { x: *x, y: *y }
            }
            PointerKind::Up if inner.swallow_up => {
                inner.swallow_up = false;
                Route::Swallow
            }
            _ => Route::Pass,
        }
    }

    pub(crate) fn set_armed(&self, on: bool) {
        let mut inner = self.0.lock().unwrap();
        inner.armed = on;
        if !on {
            inner.swallow_up = false;
        }
    }

    pub(crate) fn add(&self, raw: Value) -> Result<(), String> {
        super::extension::pick_evidence(&raw)?;
        let mut inner = self.0.lock().unwrap();
        if inner.cards.len() >= MAX_CARDS {
            return Err(format!("At most {MAX_CARDS} cards; send or remove some"));
        }
        inner.next_id += 1;
        let id = format!("c{}", inner.next_id);
        inner.cards.push(Card {
            id,
            raw,
            comment: String::new(),
        });
        Ok(())
    }

    fn edit<T>(
        &self,
        id: &str,
        work: impl FnOnce(&mut Vec<Card>, usize) -> T,
    ) -> Result<T, String> {
        let mut inner = self.0.lock().unwrap();
        let at = inner
            .cards
            .iter()
            .position(|card| card.id == id)
            .ok_or("No such card")?;
        Ok(work(&mut inner.cards, at))
    }

    pub(crate) fn comment(&self, id: &str, comment: &str) -> Result<(), String> {
        if comment.len() > MAX_COMMENT_BYTES {
            return Err("Comment exceeds 4 KiB".into());
        }
        self.edit(id, |cards, at| cards[at].comment = comment.to_owned())
    }

    pub(crate) fn remove(&self, id: &str) -> Result<(), String> {
        self.edit(id, |cards, at| drop(cards.remove(at)))
    }

    pub(crate) fn view(&self) -> DesignView {
        let inner = self.0.lock().unwrap();
        DesignView {
            armed: inner.armed,
            cards: inner
                .cards
                .iter()
                .map(|card| CardView {
                    id: card.id.clone(),
                    tag: one_line(card.raw["tagName"].as_str().unwrap_or(""), 32),
                    selector: one_line(card.raw["selector"].as_str().unwrap_or(""), 200),
                    url: safe_url(card.raw["url"].as_str().unwrap_or("")).unwrap_or_default(),
                    comment: card.comment.clone(),
                })
                .collect(),
        }
    }

    /// The `picks` body of `send::send`, with the ids it covers.
    fn picks(&self) -> (Vec<String>, Vec<Value>) {
        let inner = self.0.lock().unwrap();
        let ids = inner.cards.iter().map(|card| card.id.clone()).collect();
        let picks = inner
            .cards
            .iter()
            .map(|card| json!({"comment": card.comment, "raw": card.raw}))
            .collect();
        (ids, picks)
    }

    fn drop_sent(&self, ids: &[String]) {
        self.0
            .lock()
            .unwrap()
            .cards
            .retain(|card| !ids.contains(&card.id));
    }

    /// What the `browser` tool `annotations` action returns: the pending cards
    /// with page text fenced and bounded exactly as in the feedback prompt.
    pub(crate) fn annotations(&self) -> Result<Value, String> {
        let inner = self.0.lock().unwrap();
        let mut cards = Vec::new();
        for card in &inner.cards {
            let comment = crate::redaction::redact_secrets(&card.comment);
            cards.push(json!({
                "id": card.id,
                "comment": super::extension::fenced(&comment),
                "evidence": super::extension::pick_evidence(&card.raw)?,
            }));
        }
        Ok(json!({"count": cards.len(), "cards": cards}))
    }
}

fn announce(state: &Arc<AppState>, tab_id: u64, tab: &Tab, error: Option<String>) {
    let view = tab.pages.design.view();
    events::emit(
        state,
        tab_id,
        &BrowserEvent::Design {
            armed: view.armed,
            cards: view.cards,
            error,
        },
    );
}

/// `DOM.getNodeForLocation` on the clicked point, then `extract.js` on that node.
async fn extract_at(tab: &Tab, x: f64, y: f64) -> Result<Value, String> {
    use chromiumoxide::cdp::browser_protocol::dom::GetNodeForLocationParams;
    let mut params = GetNodeForLocationParams::new(x.round() as i64, y.round() as i64);
    params.include_user_agent_shadow_dom = Some(false);
    let node = tab.page.execute(params).await.map_err(|e| e.to_string())?;
    let backend = *node.result.backend_node_id.inner();
    crate::browser::mcp_cdp::call_on(&tab.page, backend, EXTRACT, vec![])
        .await
        .map_err(|e| e.message)
}

/// A user pointer event on the canvas. `true`: the pick consumed it.
pub(crate) async fn route_input(
    state: &Arc<AppState>,
    tab_id: u64,
    tab: &Tab,
    input: &Value,
) -> bool {
    if !tab.pages.design.active() {
        return false;
    }
    let Ok(parsed) = serde_json::from_value::<UiInput>(input.clone()) else {
        return false;
    };
    match tab.pages.design.route(&parsed) {
        Route::Pass => false,
        Route::Swallow => true,
        Route::Pick { x, y } => {
            let error = match extract_at(tab, x, y).await {
                Ok(raw) => tab.pages.design.add(raw).err(),
                Err(error) => Some(error),
            };
            announce(state, tab_id, tab, error);
            true
        }
    }
}

/// The one command behind IPC `browser_design` and `POST /browser/tabs/{id}/design`.
pub(crate) async fn command(
    state: &Arc<AppState>,
    tab_id: u64,
    command: Value,
) -> Result<Value, String> {
    let tab = service::entry(tab_id).ok_or_else(|| format!("browser tab {tab_id} not found"))?;
    let design = &tab.pages.design;
    let text = |key: &str| command[key].as_str().ok_or(format!("{key} is required"));
    match command["op"].as_str() {
        Some("state") => {}
        Some("arm") => design.set_armed(command["on"] == true),
        Some("comment") => design.comment(text("id")?, text("comment")?)?,
        Some("remove") => design.remove(text("id")?)?,
        Some("agents") => {
            let repo = tab
                .pages
                .agent
                .repo
                .as_deref()
                .ok_or("This tab has no repository")?;
            let agents = crate::mcp_http::design_review_agents(state, std::path::Path::new(repo))?;
            return Ok(json!({"agents": agents}));
        }
        Some("send") => send(state, &tab, text("sessionId")?).await?,
        _ => return Err("Unknown design command".into()),
    }
    announce(state, tab_id, &tab, None);
    serde_json::to_value(design.view()).map_err(|e| e.to_string())
}

async fn send(state: &Arc<AppState>, tab: &Tab, session: &str) -> Result<(), String> {
    let repo = tab
        .pages
        .agent
        .repo
        .clone()
        .ok_or("This tab has no repository")?;
    let (ids, picks) = tab.pages.design.picks();
    if picks.is_empty() {
        return Err("No cards to send".into());
    }
    let body = json!({
        "repoPath": repo, "sessionId": session, "picks": picks,
        "idempotencyKey": uuid::Uuid::new_v4().to_string(),
    });
    super::send::send(state.clone(), body).await?;
    tab.pages.design.drop_sent(&ids);
    Ok(())
}

// DEFERRED (2026-11-29) — a screenshot crop per card (the extension attaches one) and
// the hover highlight while armed (`Overlay.highlightNode`); the headless page draws no
// overlay into the screencast. Neither is needed to pick, comment and send.

#[cfg(test)]
#[path = "embedded_tests.rs"]
mod tests;
