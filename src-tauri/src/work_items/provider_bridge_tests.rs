use super::*;
use crate::work_items::demo::demo_provider;
use std::{sync::atomic::Ordering, time::Duration};
use tokio::time::Instant;

/// With one connected client.
fn state() -> Arc<AppState> {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    state.sse_client_count.store(1, Ordering::Relaxed);
    state
}
fn read() -> ProviderRequest {
    let snapshot: super::super::protocol::WorkItemProviderSnapshot =
        serde_json::from_str(include_str!("demo.json")).unwrap();
    ProviderRequest::Detail {
        reference: snapshot.items[0].item.reference.clone(),
    }
}

// Catches: cancelled MCP requests leaking pending reply channels indefinitely.
#[tokio::test]
async fn work_item_bridge_cancellation_removes_pending_request() {
    let state = state();
    let mut events = state.event_bus.subscribe();
    let worker = tokio::spawn({
        let state = state.clone();
        async move { request(&state, read()).await }
    });
    events.recv().await.unwrap();
    assert_eq!(state.work_item_requests.len(), 1);
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    assert!(state.work_item_requests.is_empty());
}

// Catches: a queued write dispatching after the user disables writes but before a frontend claims it.
#[tokio::test]
async fn work_item_bridge_revoked_opt_in_prevents_claiming_a_write() {
    let state = state();
    state.config.write().mcp_work_item_writes = true;
    let mut events = state.event_bus.subscribe();
    let ProviderRequest::Detail { reference } = read() else {
        unreachable!()
    };
    let provider = demo_provider();
    let before = provider.detail(&reference).unwrap();
    let worker = tokio::spawn({
        let state = state.clone();
        let reference = reference.clone();
        async move {
            request(
                &state,
                ProviderRequest::Act {
                    reference,
                    operation: WorkItemAction::Comment("unsent".into()),
                },
            )
            .await
        }
    });
    let AppEvent::WorkItemProviderRequest { request_id, .. } = events.recv().await.unwrap() else {
        panic!("wrong event")
    };
    state.config.write().mcp_work_item_writes = false;
    assert!(
        execute(&state, BridgeInput::Claim { request_id })
            .unwrap()
            .is_null()
    );
    assert!(worker.await.unwrap().is_err());
    assert_eq!(provider.detail(&reference).unwrap(), before);
    assert!(state.work_item_requests.is_empty());
}

/// The answer to `request` and the time that it took, when a client claims it after four
/// seconds and completes it at `reply`.
async fn claimed(sent: ProviderRequest, reply: Option<Duration>) -> (Result<Value, String>, u64) {
    let state = state();
    state.config.write().mcp_work_item_writes = true;
    let mut events = state.event_bus.subscribe();
    let started = Instant::now();
    let client = async {
        let AppEvent::WorkItemProviderRequest { request_id, .. } = events.recv().await.unwrap()
        else {
            panic!("wrong event")
        };
        tokio::time::sleep_until(started + Duration::from_secs(4)).await;
        let claim = BridgeInput::Claim {
            request_id: request_id.clone(),
        };
        assert!(!execute(&state, claim).unwrap().is_null());
        if let Some(reply) = reply {
            tokio::time::sleep_until(started + reply).await;
            let value = "detail".into();
            execute(&state, BridgeInput::Complete { request_id, value }).unwrap();
        }
    };
    let (answer, ()) = tokio::join!(request(&state, sent), client);
    (answer, started.elapsed().as_secs())
}

// Contract: without a client a request is refused at once; when no client claims it, it is
// refused after five seconds and never runs later. Catches: a bot that waits 30 seconds for
// each issue and reads about a write that nobody made.
#[tokio::test(start_paused = true)]
async fn work_item_bridge_refuses_a_request_without_a_provider() {
    let state = state();
    let mut events = state.event_bus.subscribe();
    let started = Instant::now();
    assert_eq!(
        request(&state, read()).await.unwrap_err(),
        "No open TUICommander window or browser with a work-item provider took this request within 5 seconds. Nothing was read or changed. Try once more; if it fails again, no provider is set up."
    );
    assert_eq!(started.elapsed().as_secs(), 5);
    let AppEvent::WorkItemProviderRequest { request_id, .. } = events.recv().await.unwrap() else {
        panic!("wrong event")
    };
    let late = execute(&state, BridgeInput::Claim { request_id }).unwrap();
    assert!(late.is_null());

    state.sse_client_count.store(0, Ordering::Relaxed);
    let started = Instant::now();
    assert_eq!(
        request(&state, read()).await.unwrap_err(),
        "No work-item provider is available: no TUICommander window or browser is open. Nothing was read or changed."
    );
    assert_eq!(started.elapsed(), Duration::ZERO);
}

// Contract: one client with the provider is enough, and a claimed request keeps its 30
// seconds; only a write says that it may have completed. Catches: the short limit applied to
// a slow provider.
#[tokio::test(start_paused = true)]
async fn work_item_bridge_waits_for_a_client_that_claimed() {
    let slow = Some(Duration::from_secs(20));
    assert_eq!(claimed(read(), slow).await, (Ok("detail".into()), 20));
    assert_eq!(
        claimed(read(), None).await,
        (Err("Work-item provider timed out".into()), 30)
    );
    let ProviderRequest::Detail { reference } = read() else {
        unreachable!()
    };
    let write = ProviderRequest::Act {
        reference,
        operation: WorkItemAction::Comment("sent".into()),
    };
    assert_eq!(
        claimed(write, None).await,
        (Err("Work-item provider timed out; a dispatched write may have completed, read before retrying".into()), 30)
    );
}

// Contract: an issue URL that the first client does not know goes to the other clients under
// the same id; one client alone gets no second offer. Catches: a window with another provider
// that takes the URL and hides the client that could answer.
#[tokio::test(start_paused = true)]
async fn work_item_bridge_offers_an_unknown_url_to_the_other_clients() {
    let unknown = "Work-item provider unavailable or request failed";
    for (clients, replies, expected, seconds) in [
        (2, vec![Value::Null, "demo".into()], Ok("demo".into()), 0),
        (2, vec![Value::Null, Value::Null], Err(unknown.into()), 0),
        (2, vec![Value::Null], Err(unknown.into()), 5),
        (1, vec![Value::Null], Err(unknown.into()), 0),
    ] {
        let state = state();
        state.sse_client_count.store(clients, Ordering::Relaxed);
        let mut events = state.event_bus.subscribe();
        let started = Instant::now();
        let url = "https://example.test/1".into();
        let client = async {
            let mut ids = Vec::new();
            for value in replies {
                let AppEvent::WorkItemProviderRequest { request_id, .. } =
                    events.recv().await.unwrap()
                else {
                    panic!("wrong event")
                };
                ids.push(request_id.clone());
                let claim = BridgeInput::Claim {
                    request_id: request_id.clone(),
                };
                assert!(!execute(&state, claim).unwrap().is_null());
                execute(&state, BridgeInput::Complete { request_id, value }).unwrap();
            }
            ids.dedup();
            ids.len()
        };
        let (answer, ids) =
            tokio::join!(request(&state, ProviderRequest::ResolveUrl { url }), client);
        assert_eq!((answer, ids), (expected, 1));
        assert_eq!(started.elapsed().as_secs(), seconds);
    }
}
