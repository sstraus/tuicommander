# Contributing to TUICommander

Thanks for your interest in contributing! This guide covers what we expect from pull requests.

## Scope

Check existing issues and keep each pull request focused on one change.

## Development Setup

```bash
# Prerequisites: Node.js 24+, Rust stable, platform dependencies (see README)
pnpm install --frozen-lockfile
cd src-tauri && cargo build

# Run the app in development mode (installs the git hooks on first run)
make dev
```

On macOS, `make dev` also requires Python 3. It launches a stable executable
copy outside Cargo/mbx targets; see [Development Setup](docs/guides/development-setup.md).

`make check` also needs two cargo subcommands:

```bash
cargo install cargo-nextest cargo-audit
```

## Quality Gates

New or changed behavior needs automated coverage. Add a regression test for a bug fix. Use Vitest for frontend behavior and Rust tests for backend behavior.
### Commands

```sh
make fmt
make check
```

The [Makefile](Makefile) defines the aggregate and its individual checks.

Cargo owns the executables in `src-tauri/target/`: sidecar staging never
copies back into that directory. `pnpm build:sidecar` builds the CLI and bridge
with Cargo and stages them in `src-tauri/binaries/` for development and
packaging. `build.rs` disables only tauri-build's reverse sidecar copy;
`tauri.conf.json` and CLI packaging overrides keep the bundle entries.

For a single check, take its command from the `check` target. Prefix standalone test commands with `scripts/with-test-tmp.sh` from the
repository root (`../scripts/with-test-tmp.sh` from `src-tauri/`). It creates
a per-run directory under `.tmp/tuic-tests/` and removes it when the command
ends, including when a test fails. `make check`, `make test-shell`, `make cov`, and
`make mutants` do this automatically. `make dev` and `cargo run` retain their
normal runtime temporary directory.

When `src-tauri/src/design_mode/extract.js` changes, run `TUIC_DESIGN_BROWSER=/path/to/browser-stealth/ab-stealth.sh scripts/with-test-tmp.sh pnpm test:design-mode-browser`; this test requires real Chromium and is not in CI.

`make mutants RANGE=<base>` uses `cargo-mutants` (`cargo install --locked cargo-mutants`).

The Makefile prefixes each gate with `rtk`, an optional output compactor, when
it is on your `PATH`. It is not a project dependency: with `rtk` absent every
gate runs raw and unfiltered. Use `make RTK= check` to bypass it even when it
is installed.

### Review requirements

Avoid unchecked type assertions and silent error handling. CI must pass before merge.

### Code Style

- Match the style of surrounding code. Consistency within a file matters more than any external style guide.
- Rust: `cargo clippy --release -- -D warnings` must be clean — that is the exact gate in `make check`.
- TypeScript: `tsc --noEmit` must be clean. No `any` types.
- Use `appLogger` for logging, never `console.log`.

## PR Guidelines

### Commit Messages

We use [Conventional Commits](https://www.conventionalcommits.org/):

```
feat(terminal): add scrollback search
fix(sidebar): prevent double-click race on rename
refactor(config): extract settings validation
```

### PR Description

Include:
- **Summary:** What changed and why (not how -- the diff shows how).
- **Test plan:** Checklist of what was tested, both automated and manual.

Each commit with a user-visible change must include its entry under `[Unreleased]` in `CHANGELOG.md`. Its union merge driver preserves concurrent entries; review their ordering and remove duplicates before landing. Record checks that need real hardware or a restarted build in the ignored local manual ledger, not in product files. See [Local development artifacts](docs/guides/local-artifacts.md) for its location and the public-contributor fallback.

## License

By contributing, you agree that your contributions will be licensed under the project's [Apache 2.0 License](LICENSE).
