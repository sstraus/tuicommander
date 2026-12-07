# Local delta against tauri-plugin-dialog 2.8.4

**Temporary fork.** Upstream: https://github.com/tauri-apps/plugins-workspace
(`plugins/dialog`), base version crates.io `tauri-plugin-dialog` 2.8.4
(Apache-2.0 OR MIT; license files and the upstream `README.md` kept unchanged). Vendored on 2026-11-29 for the move to Tauri 2.13.

Every published 2.x enables the `gtk3` feature by default. That feature turns on
`rfd/gtk3`, and rfd 0.17 depends on `gtk-sys` 0.18. Tauri 2.13 depends on
`gtk-sys` 0.19. Both declare `links = "gtk-3"`, and Cargo allows only one
package with that key, so Tauri 2.13 does not resolve on any host.

## Changes

1. `Cargo.toml`: `rfd` raised from 0.17 to 0.18 (gtk-sys 0.19). This is the same
   one-line change as the open upstream pull request
   tauri-apps/plugins-workspace#3779. The rfd 0.18 changelog lists no API
   removal; the plugin source is unchanged.
2. This file added.
3. Packaging files removed: `.cargo_vcs_info.json`, `.cargo-ok` and
   `Cargo.toml.orig`.

The Linux dialog backend stays GTK3, so dialogs do not change behavior.

## Return to upstream

DEFERRED (2026-11-29): drop this patch when `tauri-plugin-dialog` releases a 2.x
on `rfd >= 0.18` (plugins-workspace#3779); then delete this directory and its
`[patch.crates-io]` line in `src-tauri/Cargo.toml`, and run
`cargo update -p tauri-plugin-dialog`. Tracked in `issues-to-monitor.md` (main
checkout).
