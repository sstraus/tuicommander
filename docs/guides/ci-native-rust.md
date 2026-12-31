# Native Rust CI

Layout, caches, sccache and release-candidate selection of `ci.yml`. The overview and the
other workflows are in [Continuous Integration](ci.md).

## Native Rust jobs

`ci.yml` builds each native OS once and tests it in parallel:

| Job | What it does |
|---|---|
| `Rust (Linux-x64)` | Clippy, `cargo nextest`, doctests (one runner, no archive) |
| `Remote daemon (no-default-features)` | `tuic-remote` check and the headless suite |
| `Rust (macOS-ARM Clippy)`, `Rust (Windows-x64 Clippy)` | desktop embedding check, Windows library compile check, Clippy |
| `Rust (macOS-ARM archive)`, `Rust (Windows-x64 archive)` | one `cargo nextest archive` of the whole workspace, the built fixture executables and the real relay, uploaded as an artifact |
| `Native tests (<OS> <n>/4)` | restores the archive on the same OS and runs `--partition hash:<n>/4`; no toolchain is installed |
| `Rust (macOS-ARM)`, `Rust (Windows-x64)` | the required check names. Each fails unless every lane and partition of its OS passed and all four partitions saw the same suite |

The first partition lists the unpartitioned selection from the extracted archive.
Each partition uploads the tests it ran in nextest's JUnit format, even when a
test fails. The result job compares the four reports to the listing by binary ID
and test name before it checks the lane and partition results. The comparison
fails on a missing or repeated test, even if the total has not changed. It
excludes ignored tests and setup scripts. A failed lane or partition fails the
required check of its own OS.

Each OS has its own lane, partition and result jobs in `ci.yml`; the step lists are
YAML aliases, so an edit reaches both. When one matrix held both systems, `needs`
made the Windows partitions wait for the macOS lanes: 35 to 95 minutes in 12 of
the 21 baseline runs with a passing Windows archive (2026-12-31).

On a pull request, the `Change plan` job skips the Rust jobs when every changed
path is one that no Rust build, test or job script reads. The rules are the lists in
`scripts/ci/change_plan.py`: root documents, `assets/`, `docs/` (except the page that
a Rust test embeds), `ideas/`, `website/`, the workflow contract tests, and `.tsx`,
`.css` and `.test.ts` files under `src/`. Any other path, an empty diff or a failed
plan runs everything. Pushes to `main` and `release/**` ignore the plan, so `main`
always runs the full suite. A skipped `Rust (Linux-x64)` still reports its name, and
GitHub counts it as passed; the macOS and Windows checks run and accept skipped lanes
only when the plan says so. `scripts/ci/tests/test_change_plan.py` fails when a Rust
source names a file that a rule ignores.

If a partition is interrupted, rerun only that job: it downloads the original
archive (retained 7 days) and does not rebuild. If the archive expired, rerun the
archive lane and its partitions. The partition verifies that the archive has the
same native input key; its producer commit can differ when only unread paths
changed. Native archives set `GGML_NATIVE=OFF`, clear only restored
`whisper-rs-sys` build outputs and fingerprints (the dependency does not track
changes to that environment variable), and check the Windows ggml libraries
with `scripts/check-ggml-x86-baseline.sh`. An archive must not inherit the
producer CPU's instruction set: its partitions can run on different CPUs.
The runtime dictation backend test remains selected and exercises the real ggml
registry on each consuming platform.

The fixture setup scripts accept `TUIC_PREBUILT_FIXTURE_DIR`
and the relay setup accepts `TUIC_RELAY_BIN`, so a partition builds nothing.

Clippy runs with `dictation` (Linux adds `ipc-mock-test`), the tests with
`dictation,test-fixtures`. Clippy and the test build compile different artifact
sets (check against test builds) and share only build scripts and proc macros,
and `test-fixtures` is an empty feature that only gates the two fixture
binaries, so the feature difference costs no dependency rebuild. Aligning them
would lint the fixture binaries, which fail `clippy::zombie_processes` today
(`tests/fixtures/mcp_fixture_server.rs:277` spawns an orphan on purpose); that
cleanup is a separate change. On Linux both Clippy and the tests enable
`ipc-mock-test`, which compiles the nine mock-IPC tests that no other lane runs
(repository HTTP-versus-IPC parity, the native one-shot dispatch, the desktop
watcher event, the generated settings command). The macOS and Windows lanes do
not enable it: those tests exercise Rust and Tauri mock-runtime logic that has no
OS dependency. The release-candidate filter also selects all nine when the tests
are compiled. Headless coverage stays in the Remote daemon job. Two tests keep a
generated-IPC half behind `ipc-mock-test`
(`branches_detail_http_and_ipc_entry_share_cached_json_until_invalidation` and the
`agent_run_configs` case); their HTTP half always ran, their IPC half now runs on
Linux only.

## Caches and sccache

Measured on run `47536246755` (green, docs-only change; every job restored no
useful cache) and the repository cache list on 2026-12-05:

| Job | sccache hits | Note |
|---|---|---|
| Linux Rust | 1065 of 3950 requests (32%) | no cache errors |
| macOS | 2 of 1773 (0.14%) | 5 C/C++ cache errors |
| macOS Clippy | 11 of 806 (1.6%) | |
| Windows | 37 of 2362 (1.9%) | linked binaries and proc macros are not cacheable |
| Remote daemon | 4 of 1777 (0.2%) | |

The GitHub cache quota is 10 GB per repository and was 8.9 GB used (1479
entries): four target-dir caches of 0.9 to 3 GB, one pair for each branch that ran
(a pull request and release candidate 8), plus 1491 small sccache objects (1.2
GB). Caches are scoped to a branch and fall back to the default branch only, and
`main` held none. Every candidate therefore built cold, saved a copy of the
target dir that no later candidate could restore, and evicted older entries.

Decisions:

- Pass artifacts can restore an unchanged native archive or a passing partition's
  JUnit inventory across SHAs. Aggregates still validate the current results.
- Compiler stores stay outside the source checkout. Each default-branch lane
  seeds one immutable local sccache blob, with a checked size limit per lane.
  Cargo target directories, registry archives and per-object GHA stores are not
  retained. Candidates restore the default-branch seed but never save a copy.
  A default-branch job without an existing seed attempts to save after success
  or failure, but not cancellation; an empty or oversized store is not saved.
  This is a compiler-only seed, separate from the nextest test archive. There
  is no `rust-cache` target-directory cache or `cache-on-failure` option in this
  layout. Missing compiler seeds rebuild normally and do not skip any check.
- The six CI slots and eight package/daemon slots total at most 9.51 decimal GB
  per compiler generation. Other workflows and old generations must be included
  in the hosted repository-usage measurement.
- See [Progressive successful-job reuse](ci.md#progressive-successful-job-reuse)
  for input manifests, the comparison override and artifact propagation, and
  [Candidate cache reuse and budget](ci.md#candidate-cache-reuse-and-budget)
  for the default-branch warming procedure.
- Warm hit rate and per-job wall times remain open evidence for the next 2.1.6
  candidate. This is not a claim that the fixed seed size already achieves the
  greater-than-70-percent target.

## Release candidates run a platform selection

A push to `release/**` runs `ci.yml` with the Rust selection in
`src-tauri/.config/nextest-release-filter.txt` (passed as `-E`), and skips Vitest.
Pull requests, `main` and nightly run the whole suite as before. To measure a
full-versus-selected control on the same candidate SHA, dispatch `ci.yml` on its
candidate ref with `full_selection=true`. This runs the full Rust and Vitest
selection without changing the candidate or publishing packages. The input is
false by default; ordinary release pushes keep the selected tests.


The wave validation on master already ran the full Rust and Vitest suites on the
same code. A candidate adds native test archives on macOS and Windows, the platform
dependent tests, a smoke set, and the public snapshot build. The selection is the
CLI, bridge, IPC, git, core, dictation and test-support crates; the integration
binaries; the main crate's PTY, shell integration, agent hooks, plugin
exec and filesystem, tunnels, watchers, config, worktree, remote runtime and native
desktop modules; and, as the smoke set, `tuic-ansi`, the HTTP auth module and the
app state. Doctests and the headless suite are not part of that filter. Release
candidates skip Linux Clippy, doctests and fixture-setup self-checks, plus the two standalone
native Clippy lanes; PR/main and the full-selection control keep them. The
headless suite still runs in its separate job. The archive
still compiles every test binary, because compilation, not test execution, is
the time Cargo cannot skip. A new platform dependent module belongs in the filter
file in the commit that adds it.

### Archive timeout and retry evidence (3345-c950, 3400-b4bb)

Run `50396112241` attempt 1 cancelled its cold macOS ARM archive at **120:27**;
attempt 2 completed that archive in **86:58**. The archive limit is now 180 minutes,
leaving **59:33** beyond the observed cancellation. This protects a slow cold
build from the old two-hour cutoff; it does not prove its remaining compile time.
The bounded default-branch compiler seed and weekly main run remain in place.
No cache hit is a prerequisite for publication and no extra cache-warming run
belongs on the release critical path. Cold completion, warm hit rate and total
release wall time still need hosted evidence.

The macOS archive log shows where the cold time goes: in run `50396112241`
attempt 2 the dependency and workspace-crate compiles before the root
`tuicommander` crate took 11 minutes, and the root crate units (lib, two bins,
lib test) took 73 minutes of the 83:55 build. A compiler seed can only save the
first part, because the root crate changes with every commit. The archive build
passes `--timings` and the macOS job uploads `cargo-timings-macos` (7 days) so a
hosted run can show what dominates those units.

The first timings artifact (run `52906680940`) shows the library and its
unit-test build running together for 58 minutes on a 7 GB runner. Measured alone
on an M4 Max, the library compile peaks at 12.3 GiB and the unit-test compile
at 17.6 GiB (peak footprint); the largest step is the collection of generic
instances, before code generation, so profile settings do not lower it. The
macOS lane therefore builds the library, binaries and integration tests first,
and the unchanged archive command then compiles the unit tests alone. The two
timings reports in the artifact belong to these two steps.

The two Clippy jobs in that run took **36:14** (macOS) and **41:06** (Windows):
removing them from the candidate saves **77:20 job-minutes** at that workload,
not 77 minutes of wall time, because they ran concurrently with archives and
packages. The frontend receipt reduction removes three empty shard jobs.
Use [the fast regression command](../release-checklist.md#fast-release-regressions-before-export)
before exporting; reuse the already-green master wave rather than running it again.
