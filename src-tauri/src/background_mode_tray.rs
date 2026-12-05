//! Tray status is read from the backend accumulator, never a renderer cache.
use crate::AppState;
use crate::state::SessionState;
use std::sync::atomic::{AtomicU64, Ordering};

/// Working and awaiting counts over the states the session accumulator last
/// published. The accumulator is their only writer, so the tray reads two
/// numbers instead of rebuilding every session snapshot on the main thread.
#[derive(Default)]
pub(crate) struct TrayCounts {
    /// `working << 32 | awaiting`, so a reader never sees half an update.
    packed: AtomicU64,
    /// Syncs requested, so tests can count them without an `AppHandle`.
    #[cfg(test)]
    pub(crate) scheduled: std::sync::atomic::AtomicUsize,
}

impl TrayCounts {
    fn get(&self) -> (u32, u32) {
        let packed = self.packed.load(Ordering::Acquire);
        ((packed >> 32) as u32, packed as u32)
    }

    /// Recount from the published states. True when the pair moved.
    pub(crate) fn record<'a>(&self, published: impl Iterator<Item = &'a SessionState>) -> bool {
        let (mut working, mut awaiting) = (0u32, 0u32);
        for session in published {
            match session.agent_state.as_deref() {
                Some("working") => working += 1,
                Some("awaiting_input") => awaiting += 1,
                _ => {}
            }
        }
        let packed = (u64::from(working) << 32) | u64::from(awaiting);
        self.packed.swap(packed, Ordering::AcqRel) != packed
    }
}

/// Ask the event loop to re-render the tray.
pub(crate) fn schedule_sync(state: &AppState) {
    #[cfg(test)]
    state.tray_counts.scheduled.fetch_add(1, Ordering::Relaxed);
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        desktop::schedule_sync(app);
    }
}

pub(crate) fn status(state: &AppState) -> (String, bool) {
    let (working, awaiting) = state.tray_counts.get();
    (
        format!("{working} working · {awaiting} awaiting"),
        awaiting > 0,
    )
}

#[cfg(feature = "desktop")]
#[path = "background_mode_tray_desktop.rs"]
pub(crate) mod desktop;
