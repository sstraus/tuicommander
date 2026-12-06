//! Ports the process lifecycle depends on, so tests drive it with a fake browser.
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BrowserError {
    NotInstalled(super::install::InstallError),
    Launch(String),
    Page(String),
}

impl fmt::Display for BrowserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled(error) => error.fmt(f),
            Self::Launch(why) => write!(f, "Cannot start the browser: {why}"),
            Self::Page(why) => write!(f, "Browser page failed: {why}"),
        }
    }
}

impl std::error::Error for BrowserError {}

impl From<super::install::InstallError> for BrowserError {
    fn from(error: super::install::InstallError) -> Self {
        Self::NotInstalled(error)
    }
}

pub(crate) struct LaunchSpec {
    pub executable: PathBuf,
    /// The one shared profile, under the TUIC config dir.
    pub profile: PathBuf,
}

/// Flags for the browser, never `--enable-automation` (the infobar) or
/// `--disable-extensions`. The profile is not here: the adapter passes it
/// from `LaunchSpec::profile`. Headless `new` mode, CDP on a free loopback
/// port (read back from the browser), and tabs that keep running unfocused.
pub(crate) fn launch_args() -> Vec<String> {
    [
        "--headless=new",
        // The streamed page cannot show Chromium's native passkey dialog.
        "--disable-blink-features=WebAuth",
        "--hide-scrollbars",
        "--mute-audio",
        "--remote-debugging-port=0",
        // Retina sharpness (measured, docs/design/native-browser-s0.md): a per-page
        // device scale factor override yields CSS-pixel frames; the browser-wide one
        // yields physical-pixel frames at an unchanged CSS layout.
        "--force-device-scale-factor=2",
        "--disable-renderer-backgrounding",
        "--disable-background-timer-throttling",
        "--disable-backgrounding-occluded-windows",
        "--no-first-run",
        "--no-default-browser-check",
    ]
    .map(String::from)
    .to_vec()
}

/// Starts browsers. `Page` is the CDP page handle later steps drive.
pub(crate) trait Launcher: Send + Sync + 'static {
    type Page: Clone + Send + Sync + 'static;
    type Session: Session<Page = Self::Page>;

    /// Ends a browser of a crashed run that still owns `profile`.
    /// Returns whether one was ended.
    fn reap_profile(&self, profile: &Path) -> impl Future<Output = bool> + Send;

    fn launch(
        &self,
        spec: &LaunchSpec,
    ) -> impl Future<Output = Result<Self::Session, BrowserError>> + Send;
}

/// One running browser process.
pub(crate) trait Session: Send + Sync + 'static {
    type Page;

    fn new_page(&self, url: &str) -> impl Future<Output = Result<Self::Page, BrowserError>> + Send;
    fn close_page(&self, page: &Self::Page) -> impl Future<Output = ()> + Send;
    /// Ends the process and waits for it.
    fn shutdown(&self) -> impl Future<Output = ()> + Send;
}
