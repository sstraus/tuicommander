//! A bounded wake hint for the existing grid serializer, not another send path.
use parking_lot::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// How long after a keystroke the ticker treats output as its echo. The load
/// floor in the ticker stays armed for the same window, so the two must agree.
pub(super) const INPUT_WINDOW_MS: u64 = 150;
const INPUT_WINDOW: Duration = Duration::from_millis(INPUT_WINDOW_MS);
/// Rolling window of the off-tick wake quota.
const QUOTA_WINDOW: Duration = Duration::from_millis(100);
const BYPASS_SENDS: usize = 4;
const MIN_SPACING: Duration = Duration::from_millis(8);

#[derive(Default)]
pub(crate) struct InputFramePriority {
    inner: Mutex<PriorityState>,
    ticker: OnceLock<std::thread::Thread>,
}

#[derive(Default)]
struct PriorityState {
    generation: u64,
    expires: Option<Instant>,
    output: u64,
    pending: bool,
    // Rolling quota: new input must not replenish it during an output flood.
    sent: [Option<Instant>; BYPASS_SENDS],
}

#[derive(Clone, Copy)]
pub(super) struct PriorityRequest {
    output: u64,
    /// Earliest off-tick wake that spacing and the rolling quota allow.
    pub(super) ready_at: Instant,
    expires: Instant,
}

impl PriorityRequest {
    /// The off-tick wake, if the quota admits one before the echo expires.
    pub(super) fn wake_at(&self) -> Option<Instant> {
        (self.ready_at < self.expires).then_some(self.ready_at)
    }
}

impl PriorityState {
    fn request(&self, now: Instant, last_sent: Option<Instant>) -> Option<PriorityRequest> {
        let expires = self.expires?;
        if !self.pending || now >= expires {
            return None;
        }
        let mut ready_at = now;
        if let Some(last) = last_sent {
            ready_at = ready_at.max(last + MIN_SPACING);
        }
        if let Some(oldest) = self.sent[0] {
            ready_at = ready_at.max(oldest + QUOTA_WINDOW);
        }
        Some(PriorityRequest {
            output: self.output,
            ready_at,
            expires,
        })
    }
}

impl InputFramePriority {
    pub(super) fn bind_ticker(&self) {
        let _ = self.ticker.set(std::thread::current());
    }

    pub(super) fn arm(&self, now: Instant) {
        let mut state = self.inner.lock();
        state.generation = state.generation.wrapping_add(1).max(1);
        // An earlier echo that is not sent yet keeps its exemption: only
        // output left over from an expired window is dropped.
        if state.expires.is_none_or(|end| now >= end) {
            state.pending = false;
        }
        state.expires = Some(now + INPUT_WINDOW);
    }

    pub(super) fn generation(&self) -> u64 {
        self.inner.lock().generation
    }

    /// Called only after the reader applied a chunk that began after input.
    pub(super) fn applied(&self, generation: u64, now: Instant) {
        let mut state = self.inner.lock();
        if generation == 0
            || generation != state.generation
            || state.expires.is_none_or(|end| now >= end)
        {
            return;
        }
        state.output = state.output.wrapping_add(1);
        let wake = !state.pending;
        state.pending = true;
        let eligible = state
            .request(now, None)
            .is_some_and(|request| request.ready_at <= now);
        drop(state);
        if wake
            && eligible
            && let Some(ticker) = self.ticker.get()
        {
            // unpark retains one token if the reader wins the park race.
            ticker.unpark();
        }
    }

    pub(super) fn request(
        &self,
        now: Instant,
        last_sent: Option<Instant>,
    ) -> Option<PriorityRequest> {
        self.inner.lock().request(now, last_sent)
    }

    /// Consume quota only after the shared serializer cut a frame. A newer
    /// reader notification must survive a send of the preceding snapshot.
    pub(super) fn sent(
        &self,
        request: PriorityRequest,
        now: Instant,
        bypassed: bool,
    ) -> Option<Instant> {
        let mut state = self.inner.lock();
        if state.output == request.output {
            state.pending = false;
        }
        if bypassed {
            state.sent.rotate_left(1);
            state.sent[BYPASS_SENDS - 1] = Some(now);
        }
        // Newer reader work can arrive while the old request is pending, so
        // applied() deliberately coalesces its wake. Keep its bounded retry on
        // the existing ticker rather than stranding it until a periodic tick.
        state
            .request(now, Some(now))
            .and_then(|next| next.wake_at())
    }
}

/// What the ticker does with a dirty frame once the gate let it through.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum FrameSend {
    Wait,
    /// `bypass` spends one off-cadence send from the rolling input quota.
    Send {
        bypass: bool,
    },
}

/// The ticker's rate policy, separate from OS thread scheduling.
///
/// A periodic tick always carries a pending echo (output applied after input),
/// so the rate floors never delay it by more than one tick. The rolling quota
/// bounds only off-tick wakes, which a ready echo may take between ticks.
/// Synchronized-update expiry is a protocol deadline and never waits either.
pub(super) fn frame_send(
    sync_timeout_flush: bool,
    floor_pending: bool,
    periodic_tick: bool,
    echo: Option<PriorityRequest>,
    now: Instant,
) -> FrameSend {
    let off_cadence = floor_pending || !periodic_tick;
    if sync_timeout_flush || !off_cadence || (periodic_tick && echo.is_some()) {
        return FrameSend::Send { bypass: false };
    }
    if echo.is_some_and(|request| request.ready_at <= now) {
        FrameSend::Send { bypass: true }
    } else {
        FrameSend::Wait
    }
}

/// The frame-dirty flag plus the wake that lets the ticker park without a timeout.
///
/// Every writer that sets it (reader, scroll, subscribe, resync) unparks the
/// ticker, so an idle PTY needs no periodic wake. Keep `store(true)` the only way
/// to arm it: a writer that bypassed this type would leave the terminal unpainted.
#[derive(Default)]
pub(crate) struct FrameDirty {
    flag: std::sync::atomic::AtomicBool,
    ticker: OnceLock<std::thread::Thread>,
}

impl FrameDirty {
    pub(crate) fn new(value: bool) -> Self {
        Self {
            flag: std::sync::atomic::AtomicBool::new(value),
            ticker: OnceLock::new(),
        }
    }

    pub(crate) fn bind_ticker(&self) {
        let _ = self.ticker.set(std::thread::current());
    }

    pub(crate) fn load(&self, order: std::sync::atomic::Ordering) -> bool {
        self.flag.load(order)
    }

    pub(crate) fn swap(&self, value: bool, order: std::sync::atomic::Ordering) -> bool {
        self.flag.swap(value, order)
    }

    pub(crate) fn store(&self, value: bool, order: std::sync::atomic::Ordering) {
        self.flag.store(value, order);
        if value {
            self.wake();
        }
    }

    /// unpark keeps one token when the ticker has not parked yet.
    pub(crate) fn wake(&self) {
        if let Some(ticker) = self.ticker.get() {
            ticker.unpark();
        }
    }
}

/// How long the ticker may sleep. `None` parks until a writer wakes it.
/// Any outstanding debt keeps the 16 ms cadence (or the earlier priority retry).
pub(crate) struct TickerDebt {
    pub(crate) dirty: bool,
    pub(crate) sync_active: bool,
    pub(crate) watcher_batch: bool,
    pub(crate) terminal_replies: bool,
    pub(crate) priority_retry: Option<Instant>,
}

impl TickerDebt {
    pub(crate) fn wake_at(&self, next_tick: Instant) -> Option<Instant> {
        if let Some(retry) = self.priority_retry {
            return Some(retry.min(next_tick));
        }
        (self.dirty || self.sync_active || self.watcher_batch || self.terminal_replies)
            .then_some(next_tick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pre_input_chunk_cannot_spend_the_echo_priority() {
        let priority = InputFramePriority::default();
        let now = Instant::now();
        let before = priority.generation();
        priority.arm(now);
        priority.applied(before, now);
        assert!(priority.request(now, None).is_none());
        priority.applied(priority.generation(), now);
        assert!(priority.request(now, None).is_some());
    }

    #[test]
    fn repeated_input_cannot_replenish_the_rolling_send_budget() {
        let priority = InputFramePriority::default();
        let now = Instant::now();
        for ms in [0, 8, 16, 24] {
            let at = now + Duration::from_millis(ms);
            priority.arm(at);
            priority.applied(priority.generation(), at);
            let request = priority.request(at, None).unwrap();
            assert_eq!(request.ready_at, at);
            priority.sent(request, at, true);
        }
        let at = now + Duration::from_millis(32);
        priority.arm(at);
        priority.applied(priority.generation(), at);
        assert_eq!(
            priority.request(at, None).unwrap().ready_at,
            now + QUOTA_WINDOW
        );
    }

    #[test]
    fn expired_priority_cannot_bypass_background_floors() {
        let priority = InputFramePriority::default();
        let now = Instant::now();
        priority.arm(now);
        priority.applied(priority.generation(), now);
        assert!(priority.request(now + INPUT_WINDOW, None).is_none());
    }

    /// Catches: a retained retry bypassing spacing, replenishing spent credits,
    /// or resurrecting a hint whose remaining window cannot admit another send.
    #[test]
    fn retained_send_retry_preserves_spacing_quota_and_expiry() {
        let mut failures = Vec::new();
        for (spent, at_ms, expected_ms) in [
            (false, 32, Some(40)),
            (true, 32, Some(100)),
            (false, 145, None),
        ] {
            let priority = InputFramePriority::default();
            let start = Instant::now();
            priority.arm(start);
            if spent {
                for ms in [0, 8, 16, 24] {
                    let at = start + Duration::from_millis(ms);
                    priority.applied(priority.generation(), at);
                    let request = priority.request(at, None).unwrap();
                    priority.sent(request, at, true);
                }
            }
            let at = start + Duration::from_millis(at_ms);
            if spent {
                // A new keystroke extends expiry, but not the rolling quota.
                priority.arm(at);
            }
            priority.applied(priority.generation(), at);
            let previous = priority.request(at, None).unwrap();
            priority.applied(priority.generation(), at);
            let actual = priority.sent(previous, at, false);
            let expected = expected_ms.map(|ms| start + Duration::from_millis(ms));
            if actual != expected {
                failures.push(format!(
                    "spent={spent}, send at {at_ms}ms: expected {expected:?}, got {actual:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn priority_coalesces_output_and_preserves_newer_applied_damage() {
        let priority = InputFramePriority::default();
        let now = Instant::now();
        priority.arm(now);
        let generation = priority.generation();
        priority.applied(generation, now);
        let request = priority.request(now, Some(now)).unwrap();
        assert_eq!(request.ready_at, now + MIN_SPACING);
        priority.applied(generation, now);
        // Catches: preserving newer pending work but losing its ticker retry
        // after its wake was coalesced into the send still in progress.
        assert_eq!(
            priority.sent(request, now, true),
            Some(now + Duration::from_millis(8))
        );
        assert!(priority.request(now, None).is_some());
        let newer = priority.request(now, None).unwrap();
        assert_eq!(priority.sent(newer, now + MIN_SPACING, true), None);
        assert!(priority.request(now + MIN_SPACING, None).is_none());
    }

    fn ms(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    /// Spends the rolling quota with off-tick sends of output read after input.
    fn spend_quota_with_output(priority: &InputFramePriority, start: Instant) {
        for at in [0, 8, 16, 24].map(|t| ms(start, t)) {
            priority.applied(priority.generation(), at);
            let request = priority.request(at, None);
            assert_eq!(
                frame_send(false, false, false, request, at),
                FrameSend::Send { bypass: true }
            );
            priority.sent(request.unwrap(), at, true);
        }
    }

    /// Catches: agent output that arrives after the key spends the four
    /// bypasses, so the echo then pays the 50 ms load floor.
    #[test]
    fn echo_frame_is_not_floored_after_output_spent_the_bypass_quota() {
        let priority = InputFramePriority::default();
        let start = Instant::now();
        priority.arm(start);
        spend_quota_with_output(&priority, start);
        priority.applied(priority.generation(), ms(start, 45));
        let tick = ms(start, 48);
        // The last frame went out at +24 ms: a 50 ms floor is still pending.
        let request = priority.request(tick, Some(ms(start, 24)));
        assert_eq!(
            frame_send(false, true, true, request, tick),
            FrameSend::Send { bypass: false }
        );
    }

    /// Catches: the exemption expiring at 100 ms while the 150 ms load floor
    /// stays armed, so a late echo gets no priority at all.
    #[test]
    fn echo_late_in_the_throttle_window_is_not_floored() {
        let priority = InputFramePriority::default();
        let start = Instant::now();
        priority.arm(start);
        priority.applied(priority.generation(), ms(start, 120));
        let tick = ms(start, 125);
        let request = priority.request(tick, Some(ms(start, 100)));
        assert_eq!(
            frame_send(false, true, true, request, tick),
            FrameSend::Send { bypass: false }
        );
    }

    /// Catches: arm() clearing `pending`, so a second key cancels the
    /// priority of the first key's echo that is not sent yet.
    #[test]
    fn second_key_keeps_the_first_echo_exempt() {
        let priority = InputFramePriority::default();
        let start = Instant::now();
        priority.arm(start);
        priority.applied(priority.generation(), ms(start, 10));
        priority.arm(ms(start, 12));
        let tick = ms(start, 16);
        let request = priority.request(tick, Some(start));
        assert_eq!(
            frame_send(false, true, true, request, tick),
            FrameSend::Send { bypass: false }
        );
    }

    /// Catches: the echo exemption opening an unbounded off-tick frame burst.
    #[test]
    fn off_tick_wakes_stay_bounded_to_four_per_window() {
        let priority = InputFramePriority::default();
        let start = Instant::now();
        priority.arm(start);
        spend_quota_with_output(&priority, start);
        let at = ms(start, 32);
        // A new key must not replenish the quota either.
        priority.arm(at);
        priority.applied(priority.generation(), at);
        let request = priority.request(at, Some(ms(start, 24)));
        assert_eq!(frame_send(false, true, false, request, at), FrameSend::Wait);
        assert_eq!(
            frame_send(false, false, false, request, at),
            FrameSend::Wait
        );
    }
}
