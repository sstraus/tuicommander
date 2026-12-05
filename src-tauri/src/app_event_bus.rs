//! Shared app-wide event transport. Per-session PTY channels are separate.
//!
//! Every event is allocated once and fanned out as an `Arc`: a production
//! subscriber reads it through [`AppEventBus::subscribe_shared`] and filters on
//! a borrow, so delivery costs one pointer clone per subscriber whatever the
//! payload size. The owned receiver exists for tests only, because it deep-copies
//! the event whenever another subscriber still holds it.
use std::sync::{Arc, OnceLock};

use tokio::sync::broadcast::{self, error};

use crate::state::AppEvent;

pub(crate) struct SharedAppEvent {
    pub(crate) event: AppEvent,
    // Only SSE readers populate this, after their individual filter accepts the event.
    pub(crate) sse_payload: OnceLock<Option<String>>,
}

pub(crate) type SharedAppEventReceiver = broadcast::Receiver<Arc<SharedAppEvent>>;

#[derive(Clone)]
pub(crate) struct AppEventBus(broadcast::Sender<Arc<SharedAppEvent>>);

impl AppEventBus {
    pub(crate) fn new(capacity: usize) -> Self {
        Self(broadcast::channel(capacity).0)
    }

    pub(crate) fn send(&self, event: AppEvent) -> Result<usize, Box<error::SendError<AppEvent>>> {
        self.0
            .send(Arc::new(SharedAppEvent {
                event,
                sse_payload: OnceLock::new(),
            }))
            .map_err(|error| {
                Box::new(error::SendError(
                    Arc::try_unwrap(error.0)
                        .unwrap_or_else(|_| unreachable!())
                        .event,
                ))
            })
    }

    #[cfg(test)]
    pub(crate) fn subscribe(&self) -> AppEventReceiver {
        AppEventReceiver(self.subscribe_shared())
    }

    pub(crate) fn subscribe_shared(&self) -> SharedAppEventReceiver {
        self.0.subscribe()
    }

    pub(crate) fn receiver_count(&self) -> usize {
        self.0.receiver_count()
    }
}

#[cfg(test)]
pub(crate) struct AppEventReceiver(SharedAppEventReceiver);

#[cfg(test)]
impl AppEventReceiver {
    pub(crate) async fn recv(&mut self) -> Result<AppEvent, error::RecvError> {
        self.0.recv().await.map(owned)
    }

    pub(crate) fn try_recv(&mut self) -> Result<AppEvent, error::TryRecvError> {
        self.0.try_recv().map(owned)
    }
}

#[cfg(test)]
fn owned(event: Arc<SharedAppEvent>) -> AppEvent {
    Arc::try_unwrap(event).map_or_else(|shared| shared.event.clone(), |shared| shared.event)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches dropping or replacing the undelivered payload while shrinking the error.
    #[test]
    fn send_without_receivers_returns_the_undelivered_event() {
        let bus = AppEventBus::new(4);
        let payload = serde_json::json!({"message": "undelivered quota update"});
        let error = bus
            .send(AppEvent::ProviderQuotaChanged(payload.clone()))
            .unwrap_err();
        let AppEvent::ProviderQuotaChanged(undelivered) = error.0 else {
            panic!("expected undelivered quota update");
        };
        assert_eq!(undelivered, payload);
    }

    // Catches deep-copying a payload for shared subscribers in mixed fan-out.
    #[test]
    fn shared_receivers_keep_payload_buffer_while_owned_receiver_copies_it() {
        let bus = AppEventBus::new(4);
        let mut first = bus.subscribe_shared();
        let mut second = bus.subscribe_shared();
        let mut owned = bus.subscribe();
        let expected = "provider quota update".repeat(256);
        let payload = serde_json::json!({"message": expected.as_str()});
        let original = payload["message"].as_str().unwrap().as_ptr();

        assert_eq!(
            bus.send(AppEvent::ProviderQuotaChanged(payload)).unwrap(),
            3
        );
        let first = first.try_recv().unwrap();
        let second = second.try_recv().unwrap();
        let owned = owned.try_recv().unwrap();

        assert!(Arc::ptr_eq(&first, &second));
        for event in [&first.event, &second.event] {
            let AppEvent::ProviderQuotaChanged(payload) = event else {
                panic!("expected shared quota update");
            };
            let message = payload["message"].as_str().unwrap();
            assert_eq!(message, expected);
            assert_eq!(message.as_ptr(), original);
        }
        let AppEvent::ProviderQuotaChanged(payload) = owned else {
            panic!("expected owned quota update");
        };
        let message = payload["message"].as_str().unwrap();
        assert_eq!(message, expected);
        assert_ne!(message.as_ptr(), original);
    }
}
