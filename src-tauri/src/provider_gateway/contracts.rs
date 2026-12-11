//! Provider-neutral app request origin and response/refusal conversions.

use tuic_gateway::model::{CallerId, Channel, Freshness, GatewayError, GatewayResponse};

/// Who sends a request and how urgent it is. Every send names one, so the
/// gateway's per-caller view and its load shedding see real traffic.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Origin {
    pub caller: CallerId,
    pub channel: Channel,
    pub freshness: Freshness,
}

impl Origin {
    /// A user action: never shed.
    pub(crate) const fn interactive(caller: &'static str) -> Self {
        Self {
            caller: CallerId(caller),
            channel: Channel::Interactive,
            freshness: Freshness::Default,
        }
    }

    /// A read a visible panel waits on.
    pub(crate) const fn visible(caller: &'static str) -> Self {
        Self {
            caller: CallerId(caller),
            channel: Channel::Visible,
            freshness: Freshness::Default,
        }
    }

    /// Polling and monitoring: the first traffic shed under pressure.
    pub(crate) const fn background(caller: &'static str) -> Self {
        Self {
            caller: CallerId(caller),
            channel: Channel::Background,
            freshness: Freshness::Default,
        }
    }

    /// The same caller for a read that a write decides on: only the provider
    /// answers it, never the cache (`Freshness::Current`).
    pub(crate) const fn current(self) -> Self {
        Self {
            freshness: Freshness::Current,
            ..self
        }
    }
}

/// The typed refusal the UI reads, identical over IPC and HTTP: `rate-limit:`
/// followed by `{kind, bucket, retry_at (epoch ms), message}`. The prefix stays
/// first so the poller and the breaker keep classifying on it.
fn limit_message(
    kind: &str,
    bucket: &str,
    retry_at: std::time::SystemTime,
    message: String,
) -> String {
    let retry_at = retry_at
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let payload = serde_json::json!({
        "kind": kind,
        "bucket": bucket,
        "retry_at": retry_at,
        "message": message,
    });
    format!("rate-limit:{payload}")
}

/// The text of a limit, a shed or a failure, naming `label` as the provider.
pub(crate) fn refusal_message(label: &str, error: &GatewayError) -> String {
    let wait = |at: std::time::SystemTime| {
        at.duration_since(std::time::SystemTime::now())
            .map_or(0, |d| d.as_secs())
    };
    match error {
        GatewayError::RateLimited {
            bucket, retry_at, ..
        } => limit_message(
            "rate_limited",
            &bucket.0,
            *retry_at,
            format!(
                "{label} {} limit reached, retry in {}s",
                bucket.0,
                wait(*retry_at)
            ),
        ),
        GatewayError::Shed {
            bucket,
            retry_at,
            level,
        } => limit_message(
            "shed",
            &bucket.0,
            *retry_at,
            format!(
                "{label} {} quota is {level:?}, retry in {}s",
                bucket.0,
                wait(*retry_at)
            ),
        ),
        GatewayError::Transport(message) => format!("{label} request failed: {message}"),
        GatewayError::Cancelled => format!("{label} request cancelled"),
    }
}

/// Hand a gateway response back as the `reqwest::Response` the REST callers
/// already read their own status and body from.
pub(crate) fn into_response(response: GatewayResponse) -> Result<reqwest::Response, String> {
    let mut rebuilt = axum::http::Response::builder()
        .status(response.status)
        .body(reqwest::Body::from(response.body))
        .map_err(|e| format!("Failed to rebuild GitHub response: {e}"))?;
    *rebuilt.headers_mut() = response.headers;
    Ok(reqwest::Response::from(rebuilt))
}
