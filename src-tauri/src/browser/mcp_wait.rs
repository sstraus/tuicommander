//! Waiting for the page: an element to be actionable (visible, enabled,
//! stable) and `wait` conditions. Timeouts are typed errors, never hangs.
use super::mcp_cdp::{self, Rect, Result};
use super::mcp_guard::McpError;
use chromiumoxide::Page;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::Instant;

pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(60);

/// `timeout_ms` of the arguments, bounded to 60 s.
pub(crate) fn timeout_of(args: &Value) -> Duration {
    args["timeout_ms"]
        .as_u64()
        .map_or(DEFAULT_TIMEOUT, |ms| Duration::from_millis(ms.min(60_000)))
}

/// Scrolls the element into view and waits until it is visible, enabled and
/// holds still for two polls. Returns its box in CSS pixels.
pub(crate) async fn actionable(page: &Page, backend: i64, timeout: Duration) -> Result<Rect> {
    // Fails with `browser_stale_ref` when the node left the document.
    mcp_cdp::object_of(page, backend).await?;
    let _ = mcp_cdp::scroll_into_view(page, backend).await;
    let deadline = Instant::now() + timeout;
    let mut last: Option<Rect> = None;
    loop {
        let reason = match mcp_cdp::bounds(page, backend).await? {
            Some(rect) if rect.width >= 1.0 && rect.height >= 1.0 => {
                let enabled = mcp_cdp::call_on(
                    page,
                    backend,
                    "function(){return this.disabled!==true&&this.getAttribute('aria-disabled')!=='true'}",
                    vec![],
                )
                .await?;
                if enabled == Value::Bool(true) {
                    if last == Some(rect) {
                        return Ok(rect);
                    }
                    last = Some(rect);
                    "still moving"
                } else {
                    "disabled"
                }
            }
            _ => "not visible",
        };
        if Instant::now() >= deadline {
            return Err(if reason == "still moving" {
                McpError::new("browser_timeout", "the element kept moving")
            } else {
                McpError::new(
                    "browser_not_interactable",
                    format!("the element is {reason}"),
                )
                .with(json!({"reason": reason}))
            });
        }
        tokio::time::sleep(POLL).await;
    }
}

/// `wait {text | url | selector | load}`: polls the page until the condition holds.
pub(crate) async fn wait_for(page: &Page, args: &Value) -> Result<()> {
    let deadline = Instant::now() + timeout_of(args);
    loop {
        let expression = if let Some(text) = args["text"].as_str() {
            format!(
                "document.body&&document.body.innerText.includes({})",
                serde_json::to_string(text).unwrap_or_default()
            )
        } else if let Some(url) = args["url"].as_str() {
            format!(
                "location.href.includes({})",
                serde_json::to_string(url).unwrap_or_default()
            )
        } else if let Some(selector) = args["selector"].as_str() {
            format!(
                "!!document.querySelector({})",
                serde_json::to_string(selector).unwrap_or_default()
            )
        } else if args["load"].as_bool() == Some(true) {
            "document.readyState==='complete'".to_string()
        } else {
            return Err(McpError::new(
                "browser_error",
                "wait needs text, url, selector or load",
            ));
        };
        if mcp_cdp::evaluate(page, &expression)
            .await
            .is_ok_and(|v| v == Value::Bool(true))
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(McpError::new(
                "browser_timeout",
                "the condition did not hold in time",
            ));
        }
        tokio::time::sleep(POLL).await;
    }
}
