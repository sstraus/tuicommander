//! Value-free invalidation cursor. CAS revisions remain owned by each store.
#[derive(Clone, Debug, serde::Serialize)]
pub struct SettingsChanged {
    pub section: String,
    pub generation: u64,
    pub persisted: bool,
    pub applied: bool,
}

static GENERATION: parking_lot::Mutex<u64> = parking_lot::const_mutex(0);

pub(crate) fn current_generation() -> u64 {
    *GENERATION.lock()
}

/// Mint the next host-wide settings generation and send every event of that
/// write inside `send`. The lock is held across mint and send, so delivery
/// order equals generation order: clients drop a generation at or below the
/// last one they saw, and a later generation sent first would hide an earlier
/// write from them. `send` must only queue events, never announce again.
pub(crate) fn announce<R>(send: impl FnOnce(u64) -> R) -> R {
    let mut generation = GENERATION.lock();
    *generation += 1;
    send(*generation)
}

/// Shared by facade commits and the pre-existing AppConfig owner save seam.
/// This cursor never fingerprints credentials or changes an owner's CAS revision.
pub(crate) fn publish_change(state: &crate::AppState, section: &str, applied: bool) -> u64 {
    // Registration has its own announcer: one write, one generation, carried by both
    // `repositories-changed` and the `settings-changed` of this section.
    if section == "repositories_registration" {
        return state.notify_repositories_changed();
    }
    if matches!(section, "repositories" | "repo_defaults") {
        state.git_cache.refresh_worktree_storage_settings();
    }
    announce(|generation| {
        state.publish_settings_changed(SettingsChanged {
            section: section.to_owned(),
            generation,
            persisted: true,
            applied,
        });
        generation
    })
}

/// Host-scoped invalidation authority for background owners. No global registry
/// and no strong cycle back from an upstream client to its AppState.
#[derive(Clone, Default)]
pub(crate) struct Publisher(std::sync::Weak<crate::AppState>);
impl Publisher {
    pub(crate) fn new(state: &std::sync::Arc<crate::AppState>) -> Self {
        Self(std::sync::Arc::downgrade(state))
    }
    pub(crate) fn publish(&self, section: &str, applied: bool) {
        if let Some(state) = self.0.upgrade() {
            publish_change(&state, section, applied);
        }
    }
}

#[cfg(test)]
mod tests {
    // Catches: facade and legacy owner notices fail to invalidate the MCP catalogue.
    #[test]
    fn conditional_owner_settings_changes_notify_tools() {
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        let mut notices = state.mcp.tools_changed.subscribe();
        for section in ["voice", "telegram"] {
            super::Publisher::new(&state).publish(section, true);
            assert!(notices.try_recv().is_ok(), "{section}");
        }
        super::Publisher::new(&state).publish("appearance", true);
        assert!(notices.try_recv().is_err());
    }

    // Catches: background invalidation authority retaining the host or bypassing its shared publisher.
    #[test]
    fn background_publishers_use_host_generation_without_retaining_host() {
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        state.wire_event_bus();
        let mut events = state.event_bus.subscribe();
        state
            .mcp
            .oauth_flow_manager
            .settings_publisher
            .read()
            .publish("upstreams", true);
        state
            .mcp
            .upstream_registry
            .settings_publisher
            .read()
            .publish("upstreams", false);
        let notices: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| match event {
                crate::state::AppEvent::SettingsChanged(notice) => Some(notice),
                _ => None,
            })
            .collect();
        assert_eq!(notices.len(), 2);
        assert!(notices[0].generation < notices[1].generation);
        assert!(
            notices
                .iter()
                .all(|notice| notice.section == "upstreams" && notice.persisted)
        );
        assert!(notices[0].applied);
        assert!(!notices[1].applied);
        let publisher = state
            .mcp
            .oauth_flow_manager
            .settings_publisher
            .read()
            .clone();
        let weak = std::sync::Arc::downgrade(&state);
        drop(state);
        assert!(
            weak.upgrade().is_none(),
            "background publisher must not retain AppState"
        );
        publisher.publish("upstreams", true);
    }

    // Catches: a registration commit through the facade announcing `settings-changed`
    // only, so a client that listens to `repositories-changed` keeps the old repository set.
    #[test]
    fn registration_publish_also_announces_repositories_changed() {
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        let mut events = state.event_bus.subscribe();

        super::publish_change(&state, "repositories_registration", true);

        let seen: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert!(
            seen.iter()
                .any(|e| matches!(e, crate::state::AppEvent::RepositoriesChanged { .. })),
            "repositories-changed must accompany the registration settings change"
        );
    }

    // Catches: a writer minting generation N+1 and sending it before another
    // writer sends N, so a client fence (`generation <= last` drops) discards N
    // and never reads that write.
    #[test]
    fn concurrent_announcers_deliver_generations_in_order() {
        use crate::state::AppEvent;
        use tokio::sync::broadcast::error::TryRecvError;
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        let mut events = state.event_bus.subscribe();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = {
            let done = done.clone();
            std::thread::spawn(move || {
                let (mut last, mut seen, mut reversed) = (0u64, 0usize, Vec::new());
                loop {
                    let generation = match events.try_recv() {
                        Ok(AppEvent::SettingsChanged(notice)) => notice.generation,
                        Ok(AppEvent::RepositoriesChanged { generation }) => generation,
                        Ok(_) | Err(TryRecvError::Lagged(_)) => continue,
                        Err(TryRecvError::Empty)
                            if !done.load(std::sync::atomic::Ordering::SeqCst) =>
                        {
                            std::thread::yield_now();
                            continue;
                        }
                        Err(_) => break,
                    };
                    seen += 1;
                    // Both notices of one repositories write share a generation.
                    if generation < last {
                        reversed.push((last, generation));
                    }
                    last = last.max(generation);
                }
                (seen, reversed)
            })
        };
        let writers: Vec<_> = (0..8)
            .map(|i| {
                let state = state.clone();
                std::thread::spawn(move || {
                    for _ in 0..2000 {
                        if i % 2 == 0 {
                            state.notify_repositories_changed();
                        } else {
                            super::publish_change(&state, "agents", true);
                        }
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        let (seen, reversed) = reader.join().unwrap();
        assert!(seen > 0);
        assert!(
            reversed.is_empty(),
            "{} generations delivered after a newer one, first {:?}",
            reversed.len(),
            reversed.first()
        );
    }
}
