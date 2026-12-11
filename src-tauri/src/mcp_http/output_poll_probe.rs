//! Test-only measurement of the synchronous retained-output mutex scope.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub(super) enum Mode {
    Time,
    Allocations,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Sample {
    pub wait: Duration,
    pub hold: Duration,
    pub calls: usize,
    pub bytes: usize,
}

thread_local! {
    static ARMED: Cell<Option<Mode>> = const { Cell::new(None) };
    static COUNT: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
    static RESULT: Cell<Option<Sample>> = const { Cell::new(None) };
    static AFTER_LOCK: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
}

struct CountingSystem;

#[global_allocator]
static ALLOCATOR: CountingSystem = CountingSystem;

fn record(bytes: usize) {
    let _ = COUNT.try_with(|slot| {
        if let Some((calls, total)) = slot.get() {
            slot.set(Some((calls + 1, total + bytes)));
        }
    });
}

// SAFETY: all pointer/layout operations are forwarded unchanged to System.
unsafe impl GlobalAlloc for CountingSystem {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        record(size);
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

pub(super) fn arm(mode: Mode) {
    assert!(RESULT.take().is_none());
    assert!(ARMED.replace(Some(mode)).is_none());
}

pub(super) fn take() -> Sample {
    RESULT
        .take()
        .expect("request did not reach the instrumented lock on this thread")
}

pub(super) enum Start {
    Time(Instant),
    Allocations,
}

pub(super) fn check_after_lock(check: impl FnOnce() + 'static) {
    assert!(ARMED.get().is_none());
    assert!(AFTER_LOCK.replace(Some(Box::new(check))).is_none());
}

pub(super) fn after_lock() {
    if let Some(check) = AFTER_LOCK.take() {
        check();
    }
}

pub(super) fn before_lock() -> Option<Start> {
    ARMED.take().map(|mode| match mode {
        Mode::Time => Start::Time(Instant::now()),
        Mode::Allocations => Start::Allocations,
    })
}

pub(super) struct Held {
    timing: Option<(Duration, Instant)>,
}

pub(super) fn held(start: Start) -> Held {
    let timing = match start {
        Start::Time(start) => {
            let acquired = Instant::now();
            Some((acquired.duration_since(start), acquired))
        }
        Start::Allocations => {
            COUNT.set(Some((0, 0)));
            None
        }
    };
    Held { timing }
}

impl Drop for Held {
    fn drop(&mut self) {
        // This guard is declared after the mutex guard and drops just before it.
        let sample = match self.timing {
            Some((wait, start)) => Sample {
                wait,
                hold: start.elapsed(),
                ..Sample::default()
            },
            None => {
                let (calls, bytes) = COUNT.take().expect("allocation probe not enabled");
                Sample {
                    calls,
                    bytes,
                    ..Sample::default()
                }
            }
        };
        RESULT.set(Some(sample));
    }
}
