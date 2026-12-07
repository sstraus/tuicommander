# Local delta against drag 2.1.1

**Temporary fork.** Upstream: https://github.com/crabnebula-dev/drag-rs, base
version crates.io `drag` 2.1.1 (Apache-2.0 OR MIT; license files kept unchanged). Vendored on 2026-11-29 because 2.1.1 is the latest release and
its Linux backend still needs gtk-rs 0.18, while Tauri 2.13 (wry 0.58, tao 0.38)
uses gtk-rs 0.19. `gtk-sys` declares `links = "gtk-3"`, and Cargo allows only one
package with that key, so the two lines cannot both be in the graph.

## Changes

1. `Cargo.toml`: Linux `gtk`, `gdk` and `gdkx11` raised from 0.18 to 0.19.
2. `Cargo.toml`: dev-dependencies (`tao` 0.34, `wry` 0.54, `winit`, `tauri`)
   removed. The examples and tests that used them are not in the published
   crate, and the old `tao`/`wry` would bring gtk-rs 0.18 back.
3. `src/platform_impl/gtk/mod.rs`: one import. glib 0.22 (the glib line of
   gtk-rs 0.19) no longer exports `ObjectExt` from its root, so
   `glib::{ObjectExt, …}` became `glib::{prelude::ObjectExt, …}`.
4. Packaging files removed: `.cargo_vcs_info.json`, `.cargo-ok`, `Cargo.lock`
   and `Cargo.toml.orig`.

macOS and Windows code is unchanged.

## Return to upstream

DEFERRED (2026-11-29): return to crates.io `drag` when a release depends on
`gtk >= 0.19`; then delete `src-tauri/patches/drag` and its `[patch.crates-io]`
line in `src-tauri/Cargo.toml`, and run `cargo update -p drag`. Keep the delta
above minimal so that the revert stays a dependency swap. Tracked in
`issues-to-monitor.md` (main checkout).
