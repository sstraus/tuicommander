//! Bounded transport retry inside one claimed effect. Unknown writes never repeat.
use crate::plugin_http::HttpResponse;
use std::future::Future;
use std::time::Duration;
use tokio::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RetryClass {
    Transient,
    RateLimited,
    Permanent,
}

fn classify(result: &Result<HttpResponse, String>) -> RetryClass {
    match result {
        Ok(reply) if reply.status == 429 => RetryClass::RateLimited,
        Ok(reply) if matches!(reply.status, 408 | 500 | 502 | 503 | 504) => RetryClass::Transient,
        Err(_) => RetryClass::Transient,
        _ => RetryClass::Permanent,
    }
}

/// The run observer also drops this future at the run deadline. This smaller
/// budget bounds retries even when an adapter is called outside the actor.
pub(super) async fn request<F, Fut>(read_only: bool, mut send: F) -> Result<HttpResponse, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<HttpResponse, String>>,
{
    if !read_only {
        // A transport error or an arbitrary HTTP status is not a no-write proof.
        return send().await;
    }
    let deadline = Instant::now() + Duration::from_secs(300);
    for attempt in 0..3 {
        let result = tokio::time::timeout_at(deadline, send())
            .await
            .map_err(|_| "HTTP read retry budget elapsed".to_owned())?;
        let delay = match classify(&result) {
            RetryClass::Permanent => return result,
            RetryClass::RateLimited => result
                .as_ref()
                .ok()
                .and_then(|reply| {
                    reply
                        .headers
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
                })
                .and_then(|(_, value)| value.parse::<u64>().ok())
                .map(Duration::from_secs)
                .unwrap_or(Duration::from_millis(250 << attempt)),
            RetryClass::Transient => Duration::from_millis(250 << attempt),
        }
        .max(Duration::from_millis(100));
        let Some(next) = Instant::now().checked_add(delay) else {
            return result;
        };
        if attempt == 2 || next >= deadline {
            return result;
        }
        tokio::time::sleep_until(next).await;
    }
    unreachable!("bounded retry returns its last response")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn reply(status: u16, retry_after: Option<&str>) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status,
            headers: retry_after
                .map(|value| HashMap::from([("Retry-After".into(), value.into())]))
                .unwrap_or_default(),
            body: "{}".into(),
        })
    }

    // Catches: ignoring Retry-After, retrying an uncertain mutation, retrying a
    // permanent refusal, or running beyond the attempt/time budget.
    #[tokio::test(start_paused = true)]
    async fn classified_read_retry_honors_delay_and_never_repeats_a_write() {
        let start = Instant::now();
        let mut reads = 0;
        let read = request(true, || {
            reads += 1;
            std::future::ready(reply(if reads == 1 { 429 } else { 200 }, Some("2")))
        })
        .await
        .unwrap();
        assert_eq!(read.status, 200);
        assert_eq!(reads, 2);
        assert_eq!(Instant::now() - start, Duration::from_secs(2));
        let mut writes = 0;
        let write = request(false, || {
            writes += 1;
            std::future::ready(reply(500, None))
        })
        .await
        .unwrap();
        assert_eq!(write.status, 500);
        assert_eq!(writes, 1);
        for (status, hint, expected) in [(403, None, 1), (503, None, 3), (429, Some("301"), 1)] {
            let mut calls = 0;
            request(true, || {
                calls += 1;
                std::future::ready(reply(status, hint))
            })
            .await
            .unwrap();
            assert_eq!(calls, expected);
        }

        // Exercise the actual installed HTTP host and actor, not just the
        // classification helper: the retried read must finish its run. A six-
        // second hint exceeds the gateway's own five-second read retry ceiling,
        // so only this adapter's retry can consume the second response.
        tokio::time::resume();
        use super::super::neutral_effects::EffectOutcome;
        use super::super::neutral_execution::NeutralStatus;
        use super::super::neutral_http_fixture as http;
        use super::super::neutral_runtime::NeutralHost;
        use serde_json::json;
        use std::sync::Arc;
        use tokio::sync::Notify;
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(dir.path().into());
        let (state, base, server) = http::server(
            dir.path(),
            vec![
                (429, json!({}), Some("6")),
                (200, json!({"value": 9}), None),
            ],
        )
        .await;
        let fixture = http::fixture(
            state,
            &base,
            http::operation(&base, false),
            http::contract(false),
        );
        let finished = tokio::time::timeout(Duration::from_secs(15), http::run(&fixture))
            .await
            .unwrap();
        assert_eq!(
            finished.status,
            NeutralStatus::Completed {
                outcome: "done".into()
            }
        );
        assert_eq!(finished.outputs.unwrap().values["value"], json!(9));
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|request| request.starts_with("GET ")));

        let (state, base, server) = http::server(dir.path(), vec![(500, json!({}), None)]).await;
        let mut operation = http::operation(&base, false);
        operation.method = "POST".into();
        let fixture = http::fixture(state, &base, operation, http::contract(false));
        let effect = http::claimed(&fixture);
        let notify = Arc::new(Notify::new());
        fixture.owner.observe_neutral_future(
            effect.key.fence.run.clone(),
            &effect,
            "fixture-write".into(),
            fixture.host.invoke_effect(effect.clone()),
            notify.clone(),
        );
        tokio::time::timeout(Duration::from_secs(10), notify.notified())
            .await
            .unwrap();
        let retained = fixture
            .owner
            .store
            .neutral_execution(&effect.key.fence.run)
            .unwrap();
        assert!(matches!(
            retained
                .effect(&effect.key)
                .unwrap()
                .observation
                .as_ref()
                .unwrap()
                .outcome,
            EffectOutcome::Uncertain { .. }
        ));
        let writes = server.await.unwrap();
        assert_eq!(writes.len(), 1);
        assert!(writes[0].starts_with("POST "));
    }
}
