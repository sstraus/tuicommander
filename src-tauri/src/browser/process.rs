//! One shared headless browser for every Browser tab. It starts on the first
//! open, is reused by later tabs, and stops 60 s after the last tab closes or
//! when the app exits.
use super::install::{self, Executable, InstallError};
use super::port::{BrowserError, LaunchSpec, Launcher, Session};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

/// How long an idle browser lingers, so closing and reopening a tab is instant.
pub(crate) const GRACE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TabId(pub u64);

type Resolver = Arc<dyn Fn() -> Result<Executable, InstallError> + Send + Sync>;

struct State<L: Launcher> {
    session: Option<Arc<L::Session>>,
    tabs: HashMap<TabId, L::Page>,
    next_tab: u64,
    grace: Option<JoinHandle<()>>,
    /// Bumped by every open: a timer that already woke checks it under the lock.
    epoch: u64,
}

struct Inner<L: Launcher> {
    launcher: L,
    resolve: Resolver,
    profile: PathBuf,
    grace: Duration,
    state: Mutex<State<L>>,
}

pub(crate) struct BrowserProcess<L: Launcher>(Arc<Inner<L>>);

impl<L: Launcher> Clone for BrowserProcess<L> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

/// The one profile all tabs share.
pub(crate) fn profile_dir() -> PathBuf {
    crate::config::config_dir().join("browser").join("profile")
}

impl<L: Launcher> BrowserProcess<L> {
    pub(crate) fn new(launcher: L, profile: PathBuf) -> Self {
        Self::with(launcher, profile, Arc::new(install::resolve), GRACE)
    }

    pub(crate) fn with(launcher: L, profile: PathBuf, resolve: Resolver, grace: Duration) -> Self {
        Self(Arc::new(Inner {
            launcher,
            resolve,
            profile,
            grace,
            state: Mutex::new(State {
                session: None,
                tabs: HashMap::new(),
                next_tab: 1,
                grace: None,
                epoch: 0,
            }),
        }))
    }

    /// Opens a tab, starting the browser if none runs. Returns the CDP page handle.
    pub(crate) async fn open_tab(&self, url: &str) -> Result<(TabId, L::Page), BrowserError> {
        let inner = &self.0;
        // Held across the launch: two first opens must not start two browsers.
        let mut state = inner.state.lock().await;
        state.epoch += 1;
        if let Some(timer) = state.grace.take() {
            timer.abort();
        }
        let session = match &state.session {
            Some(session) => session.clone(),
            None => {
                let executable = (inner.resolve)()?.path;
                inner.launcher.reap_profile(&inner.profile).await;
                let spec = LaunchSpec {
                    executable,
                    profile: inner.profile.clone(),
                };
                let session = Arc::new(inner.launcher.launch(&spec).await?);
                state.session = Some(session.clone());
                session
            }
        };
        match session.new_page(url).await {
            Ok(page) => {
                let id = TabId(state.next_tab);
                state.next_tab += 1;
                state.tabs.insert(id, page.clone());
                Ok((id, page))
            }
            Err(error) => {
                self.arm_grace(&mut state);
                Err(error)
            }
        }
    }

    /// Registers a page the browser opened itself (a popup) as a tab.
    pub(crate) async fn adopt_tab(&self, page: L::Page) -> TabId {
        let mut state = self.0.state.lock().await;
        let id = TabId(state.next_tab);
        state.next_tab += 1;
        state.tabs.insert(id, page);
        id
    }

    /// The running browser, if any.
    pub(crate) async fn session(&self) -> Option<Arc<L::Session>> {
        self.0.state.lock().await.session.clone()
    }

    /// Closes a tab; the last one starts the grace timer.
    pub(crate) async fn close_tab(&self, id: TabId) {
        let mut state = self.0.state.lock().await;
        let Some(page) = state.tabs.remove(&id) else {
            return;
        };
        if let Some(session) = state.session.clone() {
            session.close_page(&page).await;
        }
        self.arm_grace(&mut state);
    }

    /// Stops the browser now (app exit). Safe to call with nothing running.
    pub(crate) async fn shutdown(&self) {
        let mut state = self.0.state.lock().await;
        state.epoch += 1;
        if let Some(timer) = state.grace.take() {
            timer.abort();
        }
        state.tabs.clear();
        if let Some(session) = state.session.take() {
            session.shutdown().await;
        }
    }

    /// `shutdown`, but a browser that does not stop within `limit` is killed
    /// through its profile's lock (only the process proven to run this profile).
    pub(crate) async fn shutdown_bounded(&self, limit: Duration) {
        if tokio::time::timeout(limit, self.shutdown()).await.is_err() {
            self.0.launcher.reap_profile(&self.0.profile).await;
        }
    }

    pub(crate) async fn is_running(&self) -> bool {
        self.0.state.lock().await.session.is_some()
    }

    fn arm_grace(&self, state: &mut State<L>) {
        if !state.tabs.is_empty() || state.session.is_none() {
            return;
        }
        if let Some(timer) = state.grace.take() {
            timer.abort();
        }
        let this = self.clone();
        let epoch = state.epoch;
        state.grace = Some(tokio::spawn(async move {
            tokio::time::sleep(this.0.grace).await;
            let mut state = this.0.state.lock().await;
            if state.epoch != epoch || !state.tabs.is_empty() {
                return;
            }
            state.grace = None;
            if let Some(session) = state.session.take() {
                session.shutdown().await;
            }
        }));
    }
}
