//! Optional Chrome for Testing: a Chromium build the user agrees to download
//! when no browser is installed. The resolver (`install::resolve`) uses it
//! only after every installed browser and the override came up empty.
//!
//! Layout under `<config>/browser/chrome-for-testing/`: one directory per
//! version, plus `.partial-*` scratch directories. A build is extracted into a
//! scratch directory and renamed to its version directory in one step, so a
//! version directory is always complete. Older versions are pruned.
use serde::Deserialize;
use std::fs;
use std::io::{Read, Seek};
use std::path::{Component, Path, PathBuf};

/// The official "last known good" endpoint, with download URLs per platform.
pub(crate) const MANIFEST_URL: &str = "https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json";

const PARTIAL_PREFIX: &str = ".partial-";

/// Where downloaded builds live.
pub(crate) fn root() -> PathBuf {
    crate::config::config_dir()
        .join("browser")
        .join("chrome-for-testing")
}

/// The Chrome for Testing platform key, or why there is none.
pub(crate) fn platform_key_of(os: &str, arch: &str) -> Result<&'static str, String> {
    match (os, arch) {
        ("macos", "aarch64") => Ok("mac-arm64"),
        ("macos", "x86_64") => Ok("mac-x64"),
        ("linux", "x86_64") => Ok("linux64"),
        ("windows", "x86_64") => Ok("win64"),
        ("windows", "x86") => Ok("win32"),
        _ => Err(format!(
            "Chrome for Testing has no build for {os} on {arch}. Install Chrome, Edge or \
             Chromium instead."
        )),
    }
}

pub(crate) fn platform_key() -> Result<&'static str, String> {
    platform_key_of(std::env::consts::OS, std::env::consts::ARCH)
}

/// The browser executable inside an extracted build, relative to its directory.
pub(crate) fn executable_rel(key: &str) -> PathBuf {
    match key {
        "mac-arm64" | "mac-x64" => {
            let app = "Google Chrome for Testing";
            PathBuf::from(format!("chrome-{key}/{app}.app/Contents/MacOS/{app}"))
        }
        "win32" | "win64" => PathBuf::from(format!("chrome-{key}/chrome.exe")),
        _ => PathBuf::from(format!("chrome-{key}/chrome")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pick {
    pub version: String,
    pub url: String,
}

#[derive(Deserialize)]
struct Manifest {
    channels: std::collections::HashMap<String, Channel>,
}

#[derive(Deserialize)]
struct Channel {
    version: String,
    downloads: Downloads,
}

#[derive(Deserialize)]
struct Downloads {
    #[serde(default)]
    chrome: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    platform: String,
    url: String,
}

/// The Stable build for `key` out of the endpoint's JSON.
pub(crate) fn pick(json: &str, key: &str) -> Result<Pick, String> {
    let manifest: Manifest = serde_json::from_str(json)
        .map_err(|e| format!("Unreadable Chrome for Testing list: {e}"))?;
    let stable = manifest
        .channels
        .get("Stable")
        .ok_or("The Chrome for Testing list has no Stable channel")?;
    let entry = stable
        .downloads
        .chrome
        .iter()
        .find(|entry| entry.platform == key)
        .ok_or_else(|| format!("The Stable build has no download for {key}"))?;
    if !entry.url.starts_with("https://") {
        return Err("The Chrome for Testing list names a non-HTTPS download".into());
    }
    Ok(Pick {
        version: stable.version.clone(),
        url: entry.url.clone(),
    })
}

fn version_key(name: &str) -> Vec<u64> {
    name.split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

fn is_partial(name: &str) -> bool {
    name.starts_with(PARTIAL_PREFIX)
}

/// The newest complete downloaded build under `root`.
pub(crate) fn current_in(root: &Path, key: &str) -> Option<PathBuf> {
    let mut versions: Vec<String> = fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !is_partial(name))
        .collect();
    versions.sort_by_key(|name| std::cmp::Reverse(version_key(name)));
    versions
        .into_iter()
        .map(|name| root.join(name).join(executable_rel(key)))
        .find(|path| path.is_file())
}

pub(crate) fn current() -> Option<PathBuf> {
    current_in(&root(), platform_key().ok()?)
}

/// A fresh scratch directory for one download.
pub(crate) fn new_partial(root: &Path, version: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(root)?;
    let dir = root.join(format!("{PARTIAL_PREFIX}{version}-{}", std::process::id()));
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir(&dir)?;
    Ok(dir)
}

/// Makes the extracted build `version` current, then removes older versions
/// and every scratch directory.
pub(crate) fn promote(root: &Path, partial: &Path, version: &str, key: &str) -> Result<(), String> {
    let extracted = partial.join("extracted");
    if !extracted.join(executable_rel(key)).is_file() {
        return Err("The downloaded archive has no browser executable".into());
    }
    let target = root.join(version);
    if target.exists() {
        fs::remove_dir_all(&target).map_err(|e| format!("Cannot replace {version}: {e}"))?;
    }
    fs::rename(&extracted, &target).map_err(|e| format!("Cannot install {version}: {e}"))?;
    prune(root, version);
    Ok(())
}

/// Keeps `keep`; removes every other version and every `.partial-*` directory.
pub(crate) fn prune(root: &Path, keep: &str) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_str() != Some(keep) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// A symlink target must stay inside the archive: relative, never above the root.
fn symlink_target_stays_inside(link: &Path, target: &str) -> bool {
    let target = Path::new(target);
    if target.is_absolute() {
        return false;
    }
    let mut depth = link.parent().map_or(0, |p| p.components().count()) as i64;
    for part in target.components() {
        match part {
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            _ => return false,
        }
        if depth < 0 {
            return false;
        }
    }
    true
}

/// Extracts a zip, keeping symlinks and the executable bit. The macOS bundle
/// depends on both.
pub(crate) fn extract_zip(reader: impl Read + Seek, dest: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(reader).map_err(|e| format!("Invalid archive: {e}"))?;
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|e| format!("Invalid archive: {e}"))?;
        let Some(relative) = file.enclosed_name() else {
            return Err("Unsafe path in archive".to_string());
        };
        let out = dest.join(&relative);
        if file.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mode = file.unix_mode().unwrap_or(0o644);
        if mode & 0o170000 == 0o120000 {
            let mut target = String::new();
            file.read_to_string(&mut target)
                .map_err(|e| e.to_string())?;
            if !symlink_target_stays_inside(&relative, &target) {
                return Err(format!("Unsafe symlink in archive: {}", relative.display()));
            }
            link(&target, &out)?;
            continue;
        }
        let mut sink = fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut file, &mut sink).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&out, fs::Permissions::from_mode(mode & 0o777))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn link(target: &str, out: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, out).map_err(|e| e.to_string())
}

// DEFERRED (2026-11-29) — Windows archives carry no symlinks; skip them there
// rather than create a plain copy that would diverge from the target.
#[cfg(not(unix))]
fn link(_target: &str, _out: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
#[path = "cft_tests.rs"]
mod tests;
