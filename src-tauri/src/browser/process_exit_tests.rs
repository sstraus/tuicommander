use super::port::{BrowserError, LaunchSpec, Launcher, Session};
use super::process::BrowserProcess;
use futures_util::future::{lazy, ready};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

/// A browser whose graceful shutdown never returns.
#[derive(Clone, Default)]
struct Hung(Arc<AtomicUsize>);
struct HungSession;

impl Launcher for Hung {
    type Page = ();
    type Session = HungSession;
    fn reap_profile(&self, _: &Path) -> impl Future<Output = bool> + Send {
        lazy(move |_| {
            self.0.fetch_add(1, SeqCst);
            true
        })
    }
    fn launch(
        &self,
        _: &LaunchSpec,
    ) -> impl Future<Output = Result<HungSession, BrowserError>> + Send {
        ready(Ok(HungSession))
    }
}

impl Session for HungSession {
    type Page = ();
    fn new_page(&self, _: &str) -> impl Future<Output = Result<(), BrowserError>> + Send {
        ready(Ok(()))
    }
    async fn close_page(&self, _: &()) {}
    async fn shutdown(&self) {
        std::future::pending::<()>().await;
    }
}

fn running() -> (BrowserProcess<Hung>, Arc<AtomicUsize>) {
    let fake = Hung::default();
    let reaps = fake.0.clone();
    let resolve = Arc::new(|| {
        Ok(super::install::Executable {
            path: "/bin/chrome".into(),
            kind: None,
        })
    });
    (
        BrowserProcess::with(fake, "/profile".into(), resolve, Duration::from_secs(60)),
        reaps,
    )
}

// Catches: app exit hanging or leaving the browser alive when its graceful shutdown never completes.
#[tokio::test(start_paused = true)]
async fn exit_kills_the_browser_when_graceful_shutdown_hangs() {
    let (process, reaps) = running();
    process.open_tab("about:blank").await.unwrap();
    // The reap before launch counted once.
    let before = reaps.load(SeqCst);
    process.shutdown_bounded(Duration::from_secs(5)).await;
    assert_eq!(
        reaps.load(SeqCst),
        before + 1,
        "the exit path must kill the profile's browser"
    );
}

// Catches: killing a browser that already stopped cleanly (a second, needless signal).
#[tokio::test(start_paused = true)]
async fn a_clean_shutdown_does_not_kill_again() {
    let (process, reaps) = running();
    let before = reaps.load(SeqCst);
    process.shutdown_bounded(Duration::from_secs(5)).await;
    assert_eq!(reaps.load(SeqCst), before);
}
