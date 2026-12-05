use super::install::{Executable, InstallError};
use super::port::{BrowserError, LaunchSpec, Launcher, Session, launch_args};
use super::process::{BrowserProcess, TabId};
use super::reap::{ReapPlan, plan};
use futures_util::future::lazy;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

#[derive(Default)]
struct Log {
    launches: AtomicUsize,
    reaps: AtomicUsize,
    shutdowns: AtomicUsize,
    pages_opened: AtomicUsize,
    pages_closed: AtomicUsize,
    specs: std::sync::Mutex<Vec<(PathBuf, PathBuf)>>,
}

#[derive(Clone, Default)]
struct Fake(Arc<Log>);
struct FakeSession(Arc<Log>);

impl Launcher for Fake {
    type Page = usize;
    type Session = FakeSession;
    fn reap_profile(&self, _: &Path) -> impl Future<Output = bool> + Send {
        lazy(move |_| {
            self.0.reaps.fetch_add(1, SeqCst);
            false
        })
    }
    async fn launch(&self, spec: &LaunchSpec) -> Result<FakeSession, BrowserError> {
        self.0.launches.fetch_add(1, SeqCst);
        self.0
            .specs
            .lock()
            .unwrap()
            .push((spec.executable.clone(), spec.profile.clone()));
        tokio::task::yield_now().await;
        Ok(FakeSession(self.0.clone()))
    }
}

impl Session for FakeSession {
    type Page = usize;
    fn new_page(&self, _: &str) -> impl Future<Output = Result<usize, BrowserError>> + Send {
        lazy(move |_| Ok(self.0.pages_opened.fetch_add(1, SeqCst)))
    }
    async fn close_page(&self, _: &usize) {
        self.0.pages_closed.fetch_add(1, SeqCst);
    }
    async fn shutdown(&self) {
        self.0.shutdowns.fetch_add(1, SeqCst);
    }
}

const GRACE: Duration = Duration::from_secs(60);

fn process() -> (BrowserProcess<Fake>, Arc<Log>) {
    let fake = Fake::default();
    let log = fake.0.clone();
    let resolve = Arc::new(|| {
        Ok(Executable {
            path: "/bin/chrome".into(),
            kind: None,
        })
    });
    (
        BrowserProcess::with(fake, "/cfg/browser/profile".into(), resolve, GRACE),
        log,
    )
}

async fn advance(by: Duration) {
    // Let a just-spawned timer task register its deadline before time moves.
    for _ in 0..5 {
        tokio::task::yield_now().await;
    }
    tokio::time::advance(by).await;
    for _ in 0..5 {
        tokio::task::yield_now().await;
    }
}

// Catches: the browser starting before any tab exists, or a second tab spawning a second process.
#[tokio::test(start_paused = true)]
async fn launches_on_first_open_and_second_open_reuses_the_process() {
    let (browser, log) = process();
    assert_eq!(
        log.launches.load(SeqCst),
        0,
        "nothing starts at construction"
    );
    let (first, _) = browser.open_tab("about:blank").await.unwrap();
    let (second, _) = browser.open_tab("about:blank").await.unwrap();
    assert_ne!(first, second);
    assert_eq!(log.launches.load(SeqCst), 1);
    assert_eq!(log.pages_opened.load(SeqCst), 2);
    let specs = log.specs.lock().unwrap();
    assert_eq!(
        specs[0],
        (
            PathBuf::from("/bin/chrome"),
            PathBuf::from("/cfg/browser/profile")
        )
    );
}

// Catches: two concurrent first opens racing past each other into two browsers.
#[tokio::test(start_paused = true)]
async fn concurrent_first_opens_start_one_process() {
    let (browser, log) = process();
    let (a, b) = tokio::join!(browser.open_tab("a"), browser.open_tab("b"));
    a.unwrap();
    b.unwrap();
    assert_eq!(log.launches.load(SeqCst), 1);
}

// Catches: stopping the browser the moment the last tab closes, or never stopping it.
#[tokio::test(start_paused = true)]
async fn last_close_stops_the_process_after_the_grace_and_not_before() {
    let (browser, log) = process();
    let (one, _) = browser.open_tab("a").await.unwrap();
    let (two, _) = browser.open_tab("b").await.unwrap();
    browser.close_tab(one).await;
    advance(GRACE * 2).await;
    assert_eq!(log.shutdowns.load(SeqCst), 0, "another tab is still open");
    browser.close_tab(two).await;
    advance(GRACE - Duration::from_secs(1)).await;
    assert_eq!(log.shutdowns.load(SeqCst), 0, "still inside the grace");
    advance(Duration::from_secs(2)).await;
    assert_eq!(log.shutdowns.load(SeqCst), 1);
    assert!(!browser.is_running().await);
    // The next open starts a fresh process.
    browser.open_tab("c").await.unwrap();
    assert_eq!(log.launches.load(SeqCst), 2);
}

// Catches: a reopen inside the grace leaving the timer armed, which then kills the new tab's browser.
#[tokio::test(start_paused = true)]
async fn reopen_cancels_the_grace_timer() {
    let (browser, log) = process();
    let (tab, _) = browser.open_tab("a").await.unwrap();
    browser.close_tab(tab).await;
    advance(GRACE - Duration::from_secs(5)).await;
    browser.open_tab("b").await.unwrap();
    advance(GRACE * 3).await;
    assert_eq!(log.shutdowns.load(SeqCst), 0);
    assert_eq!(log.launches.load(SeqCst), 1, "reused, not restarted");
    assert!(browser.is_running().await);
}

// Catches: closing an unknown or already closed tab arming a timer that stops a busy browser.
#[tokio::test(start_paused = true)]
async fn closing_an_unknown_tab_changes_nothing() {
    let (browser, log) = process();
    browser.open_tab("a").await.unwrap();
    browser.close_tab(TabId(999)).await;
    advance(GRACE * 2).await;
    assert_eq!(log.shutdowns.load(SeqCst), 0);
    assert_eq!(log.pages_closed.load(SeqCst), 0);
}

// Catches: app exit leaving the browser running, or a pending timer shutting it down twice.
#[tokio::test(start_paused = true)]
async fn app_exit_stops_the_process_once() {
    let (browser, log) = process();
    let (tab, _) = browser.open_tab("a").await.unwrap();
    browser.close_tab(tab).await;
    browser.shutdown().await;
    assert_eq!(log.shutdowns.load(SeqCst), 1);
    advance(GRACE * 2).await;
    assert_eq!(
        log.shutdowns.load(SeqCst),
        1,
        "the cancelled timer must not fire again"
    );
    browser.shutdown().await;
    assert_eq!(log.shutdowns.load(SeqCst), 1, "nothing running is a no-op");
}

// Catches: a crashed run's orphan holding the profile because no reap ran before the launch.
#[tokio::test(start_paused = true)]
async fn the_profile_is_reaped_before_the_first_launch_only() {
    let (browser, log) = process();
    browser.open_tab("a").await.unwrap();
    browser.open_tab("b").await.unwrap();
    assert_eq!(log.reaps.load(SeqCst), 1);
}

// Catches: a missing browser being swallowed instead of surfacing the install guidance.
#[tokio::test(start_paused = true)]
async fn missing_browser_is_the_typed_install_error() {
    let resolve = Arc::new(|| Err(InstallError::NotInstalled));
    let browser = BrowserProcess::with(Fake::default(), "/p".into(), resolve, GRACE);
    let error = browser.open_tab("a").await.unwrap_err();
    assert_eq!(
        error,
        BrowserError::NotInstalled(InstallError::NotInstalled)
    );
    assert!(!browser.is_running().await);
}

// Catches: the launch flags re-enabling the automation infobar or letting tabs freeze when unfocused.
#[test]
fn launch_args_are_headless_new_without_automation() {
    let args = launch_args();
    assert!(args.contains(&"--headless=new".to_string()));
    assert!(args.contains(&"--remote-debugging-port=0".to_string()));
    for flag in [
        "--disable-renderer-backgrounding",
        "--disable-background-timer-throttling",
        "--disable-backgrounding-occluded-windows",
        "--no-first-run",
        "--no-default-browser-check",
    ] {
        assert!(args.contains(&flag.to_string()), "{flag}");
    }
    assert!(!args.iter().any(|a| a.contains("enable-automation")));
    assert!(
        !args.iter().any(|a| a.starts_with("--user-data-dir")),
        "adapter owns the profile"
    );
}

const PROFILE: &str = "/cfg/browser/profile";

fn argv(profile: &str) -> impl Fn(u32) -> Option<Vec<String>> {
    let profile = profile.to_string();
    move |_| {
        Some(vec![
            "chrome".into(),
            "--headless=new".into(),
            format!("--user-data-dir={profile}"),
        ])
    }
}

// Catches: an orphan of a crashed run keeping the profile because its lock is never acted on.
#[test]
fn live_orphan_owning_the_profile_is_terminated() {
    assert_eq!(
        plan(Some("host-4242"), "host", argv(PROFILE), Path::new(PROFILE)),
        ReapPlan::Terminate(4242)
    );
}

// Catches: killing an unrelated process that reused the pid of a dead browser after a reboot.
#[test]
fn a_pid_running_another_profile_is_never_signalled() {
    assert_eq!(
        plan(
            Some("host-4242"),
            "host",
            argv("/elsewhere"),
            Path::new(PROFILE)
        ),
        ReapPlan::Nothing
    );
    assert_eq!(
        plan(Some("host-4242"), "host", |_| None, Path::new(PROFILE)),
        ReapPlan::Nothing
    );
}

// Catches: reaping a lock held on another host, or acting on a lock that does not parse.
#[test]
fn foreign_host_and_malformed_locks_are_left_alone() {
    let live = argv(PROFILE);
    assert_eq!(
        plan(Some("other-4242"), "host", &live, Path::new(PROFILE)),
        ReapPlan::Nothing
    );
    for bad in ["host-abc", "host-0", "nohyphen", "host-99999999999"] {
        assert_eq!(
            plan(Some(bad), "host", &live, Path::new(PROFILE)),
            ReapPlan::Nothing,
            "{bad}"
        );
    }
    assert_eq!(
        plan(None, "host", &live, Path::new(PROFILE)),
        ReapPlan::Nothing
    );
}

// Catches: the profile directory moving out of the TUIC config dir or splitting per tab.
#[test]
fn profile_is_one_directory_under_the_config_dir() {
    let profile = super::process::profile_dir();
    assert!(profile.starts_with(crate::config::config_dir()));
    assert!(profile.ends_with("browser/profile"));
}

// A real-browser smoke test needs an installed Chrome and a display-less launch.
#[tokio::test]
#[ignore = "needs an installed Chrome, Edge or Chromium"]
async fn real_browser_opens_and_closes_a_tab() {
    let profile = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let browser = BrowserProcess::new(super::cdp::ChromeLauncher, profile.path().join("p"));
    let (tab, _page) = browser.open_tab("about:blank").await.expect("launch");
    browser.close_tab(tab).await;
    browser.shutdown().await;
}
