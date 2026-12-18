//! Finds the Chromium browser to run.
//!
//! Order: the `TUIC_DESIGN_CHROME` override, then Chrome, Edge, Chromium, then a
//! Chrome for Testing build the user downloaded (`cft`).
use std::fmt;
use std::path::{Path, PathBuf};

/// Names the browser family of an executable, in resolution order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum BrowserKind {
    /// Google Chrome, including Canary.
    Chrome,
    Edge,
    Chromium,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Executable {
    pub path: PathBuf,
    /// `None` when the user pointed `TUIC_DESIGN_CHROME` at it.
    pub kind: Option<BrowserKind>,
}

/// No browser found. The UI shows `Display` as the install guidance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InstallError {
    NotInstalled,
}

impl InstallError {
    /// Stable code for the UI to branch on.
    pub(crate) fn code(&self) -> &'static str {
        "browser_not_installed"
    }
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "No Chrome, Edge or Chromium browser was found. Install Google Chrome \
             (https://www.google.com/chrome/) or Microsoft Edge, or set TUIC_DESIGN_CHROME \
             to the path of a Chromium-based browser executable.",
        )
    }
}

impl std::error::Error for InstallError {}

pub(crate) fn kind_of(path: &Path) -> BrowserKind {
    let name = path.to_string_lossy().to_lowercase();
    if name.contains("edge") {
        BrowserKind::Edge
    } else if name.contains("chromium") {
        BrowserKind::Chromium
    } else {
        BrowserKind::Chrome
    }
}

/// Resolves from the real environment and file system.
pub(crate) fn resolve() -> Result<Executable, InstallError> {
    resolve_in(
        std::env::var_os("TUIC_DESIGN_CHROME").map(PathBuf::from),
        platform_candidates(),
        Path::is_file,
    )
    .or_else(|missing| with_downloaded(missing, super::cft::current()))
}

/// The downloaded build is a last resort: used only when nothing is installed.
pub(crate) fn with_downloaded(
    missing: InstallError,
    downloaded: Option<PathBuf>,
) -> Result<Executable, InstallError> {
    downloaded
        .map(|path| Executable {
            path,
            kind: Some(BrowserKind::Chrome),
        })
        .ok_or(missing)
}

/// A valid override wins; a missing one falls through, as in Design Mode.
/// Otherwise the first existing candidate of the best-ranked family wins.
pub(crate) fn resolve_in(
    explicit: Option<PathBuf>,
    mut candidates: Vec<PathBuf>,
    exists: impl Fn(&Path) -> bool,
) -> Result<Executable, InstallError> {
    if let Some(path) = explicit.filter(|path| exists(path)) {
        return Ok(Executable { path, kind: None });
    }
    // Stable: within a family the platform order is kept.
    candidates.sort_by_key(|path| kind_of(path));
    candidates
        .into_iter()
        .find(|path| exists(path))
        .map(|path| Executable {
            kind: Some(kind_of(&path)),
            path,
        })
        .ok_or(InstallError::NotInstalled)
}

/// The override first, then the platform list. Design Mode picks from this in
/// list order, so its behaviour must not change.
pub(crate) fn chrome_candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(explicit) = std::env::var_os("TUIC_DESIGN_CHROME") {
        paths.push(PathBuf::from(explicit));
    }
    paths.extend(platform_candidates());
    paths
}

pub(crate) fn platform_candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(target_os = "macos")]
    {
        for app in [
            "Google Chrome",
            "Chromium",
            "Microsoft Edge",
            "Google Chrome Canary",
        ] {
            paths.push(PathBuf::from(format!(
                "/Applications/{app}.app/Contents/MacOS/{app}"
            )));
        }
    }
    #[cfg(target_os = "linux")]
    {
        for binary in [
            "google-chrome-stable",
            "google-chrome",
            "chromium",
            "chromium-browser",
            "microsoft-edge-stable",
            "microsoft-edge",
        ] {
            for folder in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
                paths.push(folder.join(binary));
            }
        }
        paths.push(PathBuf::from("/opt/google/chrome/chrome"));
    }
    #[cfg(target_os = "windows")]
    {
        for root in ["HKCU", "HKLM"] {
            let key =
                format!(r"{root}\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe");
            if let Ok(output) = tuic_ipc::process::background_command("reg")
                .args(["query", &key, "/ve"])
                .output()
                && output.status.success()
            {
                let listing = String::from_utf8_lossy(&output.stdout);
                for line in listing.lines() {
                    if let Some((_, path)) = line.split_once("REG_SZ") {
                        paths.push(PathBuf::from(path.trim()));
                    }
                }
            }
        }
        for root in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
            if let Some(dir) = std::env::var_os(root) {
                paths.push(PathBuf::from(&dir).join("Google/Chrome/Application/chrome.exe"));
                paths.push(PathBuf::from(dir).join("Microsoft/Edge/Application/msedge.exe"));
            }
        }
    }
    paths
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;
