//! The real launcher: chromey starts the browser and speaks CDP over the
//! loopback port Chrome picks (`--remote-debugging-port=0`). chromey has no
//! pipe transport (S0), and this is the path Design Mode v1 already uses.
use super::port::{BrowserError, LaunchSpec, Launcher, Session, launch_args};
use super::session_notices::{self, Notices};
use chromiumoxide::{Browser, BrowserConfig, Page};
use futures_util::StreamExt;
use std::path::Path;
use std::sync::Arc;

pub(crate) struct ChromeLauncher;

pub(crate) struct ChromeSession {
    browser: Arc<tokio::sync::Mutex<Browser>>,
    handler: tokio::task::JoinHandle<()>,
    pub(crate) notices: Notices,
}

fn config(spec: &LaunchSpec) -> Result<BrowserConfig, BrowserError> {
    BrowserConfig::builder()
        // The headless flag comes from `launch_args`; chromey adds none in head mode.
        .with_head()
        .chrome_executable(&spec.executable)
        .user_data_dir(&spec.profile)
        .disable_default_args()
        .args(launch_args())
        .build()
        .map_err(BrowserError::Launch)
}

impl Launcher for ChromeLauncher {
    type Page = Page;
    type Session = ChromeSession;

    async fn reap_profile(&self, profile: &Path) -> bool {
        super::reap::reap(profile).await
    }

    async fn launch(&self, spec: &LaunchSpec) -> Result<ChromeSession, BrowserError> {
        std::fs::create_dir_all(&spec.profile).map_err(|e| BrowserError::Launch(e.to_string()))?;
        let (browser, mut handler) = Browser::launch(config(spec)?)
            .await
            .map_err(|e| BrowserError::Launch(e.to_string()))?;
        let handler = tokio::spawn(async move { while handler.next().await.is_some() {} });
        let browser = Arc::new(tokio::sync::Mutex::new(browser));
        let downloads = super::downloads::downloads_dir();
        let notices = session_notices::start(browser.clone(), &downloads)
            .await
            .map_err(BrowserError::Launch)?;
        Ok(ChromeSession {
            browser,
            handler,
            notices,
        })
    }
}

impl Session for ChromeSession {
    type Page = Page;

    async fn new_page(&self, url: &str) -> Result<Page, BrowserError> {
        self.browser
            .lock()
            .await
            .new_page(url)
            .await
            .map_err(|e| BrowserError::Page(e.to_string()))
    }

    async fn close_page(&self, page: &Page) {
        let _ = page.clone().close().await;
    }

    async fn shutdown(&self) {
        let mut browser = self.browser.lock().await;
        let _ = browser.close().await;
        let _ = browser.kill().await;
        self.handler.abort();
        self.notices.tasks.iter().for_each(|task| task.abort());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: the real adapter re-enabling the automation infobar or dropping headless
    // mode when chromey's builder defaults change.
    #[test]
    fn config_is_headless_new_with_the_dedicated_profile_and_no_automation() {
        let spec = LaunchSpec {
            executable: "/bin/chrome".into(),
            profile: "/cfg/browser/profile".into(),
        };
        let debug = format!("{:?}", config(&spec).unwrap());
        assert!(debug.contains("/cfg/browser/profile"), "{debug}");
        assert!(!debug.contains("enable-automation"), "{debug}");
        assert!(debug.contains("headless=new"), "{debug}");
    }

    // Catches: the integrated browser advertising WebAuthn without a visible native dialog.
    #[test]
    fn config_disables_webauthn_in_the_integrated_browser() {
        let spec = LaunchSpec {
            executable: "/bin/chrome".into(),
            profile: "/cfg/browser/profile".into(),
        };
        let debug = format!("{:?}", config(&spec).unwrap());
        assert!(
            debug.contains("--disable-blink-features=WebAuth"),
            "{debug}"
        );
    }
}
