# Plan delivery script resources

These files contain the exact version-1 Python source for the saved
`delivery` operations. `implement.py` invokes the implementer, `verify.py` runs
the configured check command, `review.py` invokes the reviewer, and `deliver.py`
commits the reviewed changes or returns a refusal. `merge.py` is installed only when the
project has a local target branch: it merges the reviewed commit into it and never pushes. Each file is standalone:
execution receives JSON on stdin, writes one versioned result to stdout, and
uses stderr for diagnostics. The common prelude is repeated to preserve the
existing source bytes and to avoid a live import from the workspace at runtime.
Do not run these scripts directly on a working project to test them; some of
them can change files or create a Git commit.

## Packaging boundary

- Desktop: `src-tauri/tauri.conf.json` lists all five files in `bundle.resources`.
  Tauri places the listed paths under its resource directory. On macOS this is
  `TUICommander.app/Contents/Resources`, included in the app bundle and its
  updater archive. The website's macOS installer extracts that whole archive.
  Windows and Linux desktop paths should be resolved through Tauri's resource
  API, not guessed from the current directory or the project path.
- Headless: `src-tauri/Cargo.toml` defines the separate `tuic-remote` binary.
  `.github/workflows/remote-daemon.yml`, used by stable and nightly, builds it
  without default features and uploads it and `tuic-bridge` as loose binaries.
  It does not use the Tauri resource bundle or publish this directory.

## Stage a headless package locally

From the checkout, pass both already-built binaries for the **same target**:

```sh
python3 scripts/workflow-e2e/stage-headless-package.py \
  path/to/tuic-remote path/to/tuic-bridge path/to/new-package-directory
```

Use the `.exe` input names for Windows. Archive or move that directory as a
unit. In the installed layout, the daemon and bridge are at its root beside
`resources/workflow-scripts/plan-delivery/`. The daemon resolves resources
relative to its executable, not its working directory or the project.

On first installation of the workflow in a project, the daemon reads the four
packaged files of the default workflow, checks their version-1 SHA-256 hashes, and captures the UTF-8
source in the ordinary pinned script descriptors. Existing published installs
and resumed runs do not revisit the files. A partial or corrupted package is
an error, not a reason to substitute script text. An entirely absent script
directory in a bare headless install still uses the frozen previous v1 source
until the distribution channel ships the package. Desktop uses only the Tauri
bundle resources.

## Production integration (not activated here)

In `.github/workflows/remote-daemon.yml`, stage both matrix binaries with this
script, archive the staged directory per target, and publish it on both stable
and nightly. Keep the current loose assets while downloaders still use them.
Update asset resolution (`src-tauri/src/remote_deploy/assets.rs`), SSH
on-connect deployment and service install/update (`remote_deploy/mod.rs` and
`remote_deploy/service.rs`), and direct daemon replacement (`remote_update.rs`)
to install and replace the complete extracted tree, not copy the daemon out by
itself. Update operator instructions for manual installs as well. Run
`scripts/workflow-e2e/plan_delivery_package.py` against the target build in CI
(or the equivalent smoke on the installed tree) before uploading it. Only
retire the legacy fallback once supported install/update paths supply the
resources.

Changing a script or descriptor contract requires a new descriptor version and
an explicit graph/publication update. A fresh installation will not reuse a
conflicting saved v1 script, or rewrite a published graph or existing run.
