//! SIGTERM, SIGINT and SIGHUP end the app through its normal exit path.
//! Without a handler the default action kills the process at once, so
//! `RunEvent::Exit` never runs and children it would stop (the headless
//! browser, SSH tunnels, ego) outlive the app. `make agent-test-stop` and a
//! plain `kill` send SIGTERM (agent-test exit status 143 proved it).
//!
//! The first signal requests a graceful exit with an explicit code, which the
//! background-mode veto (`background_mode::prevent_exit`, only for `code ==
//! None`, i.e. a window close) does not apply to. A second signal of any kind
//! exits at once, and a watchdog exits after `DEADLINE` if the graceful path
//! hangs. Window close and Cmd+Q are untouched.
#[cfg(any(unix, test))]
use std::time::Duration;

/// How long the graceful exit may take before the watchdog ends the process.
#[cfg(any(unix, test))]
pub(crate) const DEADLINE: Duration = Duration::from_secs(10);

#[cfg(any(unix, test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// First signal: ask the app to exit and arm the watchdog.
    RequestExit,
    /// Repeated signal: leave now with the conventional `128 + signal` status.
    ExitNow(i32),
}

/// `seen` counts signals including this one; `code` is `128 + signal`.
#[cfg(any(unix, test))]
pub(crate) fn on_signal(seen: u32, code: i32) -> Action {
    if seen <= 1 {
        Action::RequestExit
    } else {
        Action::ExitNow(code)
    }
}

/// The watchdog's verdict once the graceful exit had `elapsed` to finish.
#[cfg(any(unix, test))]
pub(crate) fn watchdog(elapsed: Duration) -> Option<()> {
    (elapsed >= DEADLINE).then_some(())
}

#[cfg(unix)]
pub(crate) fn install(app: tauri::AppHandle) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tokio::signal::unix::{SignalKind, signal};
    let seen = Arc::new(AtomicU32::new(0));
    for (kind, code) in [
        (SignalKind::terminate(), 143),
        (SignalKind::interrupt(), 130),
        (SignalKind::hangup(), 129),
    ] {
        let app = app.clone();
        let seen = seen.clone();
        // `signal` needs a reactor; `setup` runs on the main thread without one.
        tauri::async_runtime::spawn(async move {
            let Ok(mut stream) = signal(kind) else {
                return;
            };
            // Keep listening: tokio swallows every later signal once installed.
            while stream.recv().await.is_some() {
                match on_signal(seen.fetch_add(1, Ordering::SeqCst) + 1, code) {
                    Action::RequestExit => {
                        tracing::info!(
                            source = "app",
                            signal = code - 128,
                            "Exit requested by signal"
                        );
                        arm_watchdog(code);
                        // An explicit code: `prevent_exit` only vetoes `None`.
                        app.exit(0);
                    }
                    Action::ExitNow(code) => {
                        tracing::warn!(
                            source = "app",
                            signal = code - 128,
                            "Repeated signal: exiting now"
                        );
                        crate::app_logger::flush_logs_on_exit();
                        // Skipping `RunEvent::Exit` must not orphan the browser.
                        let _ = tokio::time::timeout(
                            Duration::from_secs(2),
                            crate::browser::kill_shared_profile_owner(),
                        )
                        .await;
                        std::process::exit(code)
                    }
                }
            }
        });
    }
}

#[cfg(unix)]
fn arm_watchdog(code: i32) {
    let start = std::time::Instant::now();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(250));
            if watchdog(start.elapsed()).is_some() {
                std::process::exit(code);
            }
        }
    });
}

#[cfg(not(unix))]
pub(crate) fn install(_app: tauri::AppHandle) {}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a second SIGTERM swallowed because the first handler task already returned.
    #[test]
    fn a_second_signal_exits_at_once() {
        assert_eq!(on_signal(1, 143), Action::RequestExit);
        assert_eq!(on_signal(2, 143), Action::ExitNow(143));
        assert_eq!(on_signal(3, 130), Action::ExitNow(130));
    }

    // Catches: a hung or vetoed graceful exit keeping the process alive forever.
    #[test]
    fn the_watchdog_ends_a_graceful_exit_that_outlives_the_deadline() {
        assert!(watchdog(DEADLINE - Duration::from_millis(1)).is_none());
        assert!(watchdog(DEADLINE).is_some());
    }

    // Catches: a signal exit vetoed by background mode (hidden window) because it was
    // requested without an explicit code, as a window close is.
    #[test]
    fn background_mode_does_not_veto_an_explicit_exit_code() {
        assert!(crate::background_mode::prevent_exit(None, true));
        assert!(!crate::background_mode::prevent_exit(Some(0), true));
    }
}
