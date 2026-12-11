//! Native Browser tab: an installed Chromium browser run headless, one shared
//! process and profile. Desktop only.
pub(crate) mod cdp;
pub(crate) mod cft;
pub(crate) mod cft_download;
pub(crate) mod clipboard;
mod dialogs;
mod downloads;
pub(crate) mod events;
mod file_chooser;
pub(crate) mod input;
mod input_bridge;
mod input_pointer;
pub(crate) mod install;
mod keymap;
pub(crate) mod mcp;
mod mcp_act;
mod mcp_action;
pub(crate) mod mcp_cdp;
mod mcp_driver;
mod mcp_effects;
mod mcp_guard;
mod mcp_network;
mod mcp_snapshot;
mod mcp_state;
mod mcp_viewport;
mod mcp_wait;
mod nav_events;
pub(crate) mod page_hooks;
mod page_state;
mod page_wiring;
mod pending;
mod popups;
pub(crate) mod port;
pub(crate) mod process;
mod reap;
pub(crate) mod screencast;
pub(crate) mod screencast_cdp;
mod select;
mod self_origin;
pub(crate) mod service;
pub(crate) mod session_notices;
pub(crate) mod tauri_commands;

use std::sync::OnceLock;

/// The app-wide browser. Created on first use, never started until a tab opens.
pub(crate) type SharedProcess = process::BrowserProcess<cdp::ChromeLauncher>;

static SHARED: OnceLock<SharedProcess> = OnceLock::new();

pub(crate) fn shared() -> &'static SharedProcess {
    SHARED.get_or_init(|| process::BrowserProcess::new(cdp::ChromeLauncher, process::profile_dir()))
}

/// Hard exit (a repeated signal skips `RunEvent::Exit`): kill the browser that
/// owns the shared profile. Bounded by the caller.
pub(crate) async fn kill_shared_profile_owner() {
    reap::reap(&process::profile_dir()).await;
}

/// How long app exit waits for a graceful browser shutdown before killing it.
pub(crate) const EXIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// App exit: ends the browser if one runs, killing it when the graceful path
/// hangs. Does nothing when never used.
pub(crate) async fn shutdown_shared_bounded() {
    if let Some(shared) = SHARED.get() {
        shared.shutdown_bounded(EXIT_LIMIT).await;
    }
}

#[cfg(test)]
#[path = "process_tests.rs"]
mod process_tests;

#[cfg(test)]
mod process_exit_tests;
#[cfg(test)]
mod screencast_probe_tests;
