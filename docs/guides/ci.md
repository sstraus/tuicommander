# Continuous Integration

Five GitHub Actions workflows compile Rust:

| Workflow | Trigger | What it compiles |
|---|---|---|
| [`ci.yml`](https://github.com/sstraus/tuicommander/blob/main/.github/workflows/ci.yml) | pull request, push to `main` | clippy + `cargo nextest` + doctests on Linux, `tuic-remote` without the desktop feature, macOS and Windows builds on push |
| [`release.yml`](https://github.com/sstraus/tuicommander/blob/main/.github/workflows/release.yml) | version tag | the signed artifacts users install |
| [`remote-daemon.yml`](https://github.com/sstraus/tuicommander/blob/main/.github/workflows/remote-daemon.yml) | called by `release.yml` and `nightly.yml` | `tuic-remote` and `tuic-bridge` for Linux x64/ARM64, Windows x64 and macOS ARM64, uploaded to the `v*` release or to the rolling `nightly` release |
| [`nightly.yml`](https://github.com/sstraus/tuicommander/blob/main/.github/workflows/nightly.yml) | push to `nightly`, manual dispatch | the rolling `nightly` release |
| [`audit.yml`](https://github.com/sstraus/tuicommander/blob/main/.github/workflows/audit.yml) | Monday 09:00 UTC | nothing — a prebuilt `cargo-audit` runs the advisory scan; accepted advisories live in `src-tauri/.cargo/audit.toml` |

## macOS Nextest recovery pilot

`macos-nextest-pilot.yml` is a manual, non-required workflow. It builds one
native macOS ARM64 archive for the selected commit and runs four independent
partitions from that artifact. The partitions verify the commit and payload
checksums before starting Nextest. They use the archived fixtures and relay
without rebuilding them. The result job requires all four partitions to pass.

After the workflow is available for dispatch, run it on a disposable revision.
Interrupt one partition, rerun that job, and confirm it downloads the original
archive without rebuilding. Compare the four partition inventories with the
full suite before making this a required check. If the archive has expired,
rerun the producer and its consumers. See the
[release recovery checklist](../release-checklist.md#implement-resumable-native-ci).

## Windows build cache experiment

`windows-build-benchmark.yml` is a manual experiment, separate from the required
CI jobs. It compiles the same public snapshot on two Windows runners: first
without a restored target directory, then with `C:/t` restored under an exact,
run-scoped key. Check both jobs recorded the same runner image, commit and tool
versions before comparing them. Compare cold compile against restore, native
cache cleanup and warm compile. Record cache upload separately as the cost to
seed the cache. The final step runs the full suite with its fixtures; it is not a pure test
runtime measurement because Nextest can still invoke Cargo and fixture setup.

Do not reuse the benchmark key in regular CI. If the result justifies adoption,
have a trusted default-branch build save the compatible Windows build cache and
have candidate jobs restore it before Cargo. Use the same target directory and
key inputs (target, toolchains, build profile, features, lockfile and native
build configuration). A cache miss in regular CI must fall back to a full build;
a cache hit must not replace a check or skip tests. The benchmark itself must be
on the public default branch before it can be dispatched there.

## Frontend test shards

CI runs frontend checks once and Vitest on four independent `ubuntu-22.04`
runners with `--shard=1/4` through `--shard=4/4`. Vitest discovers the full
configured file set and partitions it. No test-name filter or exclusion is added.
Each shard retains the four-worker cap, default fork pool, per-file isolation,
`happy-dom` (except explicit per-file environments), setup files and async-leak
detection from `vitest.config.ts`. Coverage is not enabled in CI.

The required check keeps its name, **Frontend (typecheck + tests)**. It always
runs after `frontend-checks` and the complete `frontend-tests` matrix, and accepts
only `success` from both. Failure, cancellation or a skipped dependency fails
the gate. Matrix fail-fast is disabled so other shards can finish and report
failures. Typecheck, shell tests, workflow contracts, tracked-script checks and
third-party notices remain required. Each shard keeps the old 20-minute budget;
the aggregate check has a five-minute budget and runs no tests.

### Duration evidence (story 2347-f621)

Run `40252619205` on `b96b2b0fec` exceeded the old 20-minute frontend job budget
while test output still advanced. Setup and checks used about 33 seconds;
tests ran from 01:07:45 to cancellation at 01:27:26 UTC. This was not an idle
worker hang. The coordinator's local run on the same commit completed in
326.91 seconds (917 files passed, two files skipped; 10910 tests passed, three
skipped). The local machine reports 14 logical CPUs. This public repository's
hosted Linux runner has four vCPUs and 16 GB RAM according to the
[GitHub runner specification](https://docs.github.com/en/actions/reference/runners/github-hosted-runners#standard-github-hosted-runners-for-public-repositories).
The new resource step records actual Node, CPU, parallelism and memory values.

Two earlier frontend jobs did **not** hit the job timeout:

| Commit / run | Vitest duration | Result |
|---|---:|---|
| `d3404c764` / `40193236753` | 1133.59 s | One failed test: `MobileFontSize`, 5000 ms test timeout |
| `72c7c6823` / `40189776374` | 1140.79 s | The same failed test and timeout |

Both completed 912 passing files and 10871 passing tests. The subsequent font
fixture fix `ad834cb712` moves reset module graphs out of the timed assertion.
Sharding does not replace that fix or increase test deadlines.

The 72c7 run attributes tracked time to imports (39%), tests (30%), setup
(14%), environment (11%), transforms (5%) and workers (1%). It evaluated
2739 modules 50769 times, spending 1706.49 aggregate seconds importing. The
local b96 run shows a similar profile: imports 36%, tests 33%, environment
14%, setup 13%, transforms 5%; 2749 modules evaluated 51144 times, with
422.31 aggregate import seconds. These are aggregate worker timings, not wall
time. Expensive repeated isolated evaluation and DOM/setup work are present
on both machines; the config has no CI-only pool, worker or coverage branch.
The evidence supports distributing the work, not disabling isolation or raising
worker counts. It does not isolate CPU speed, contention and verbose reporter
I/O as separate causes of the hardware-dependent slowdown.

The cancelled b96 verbose log has these largest sums of reported individual
test timings per file (not complete file durations, which include imports and
setup):

| File under `src/__tests__/` | Timed test sum |
|---|---:|
| `hooks/useAgentPolling.test.ts` | 112.924 s |
| `stores/repositories.test.ts` | 44.681 s |
| `stores/mdTabs.test.ts` | 44.656 s |
| `stores/terminals.test.ts` | 31.227 s |
| `components/FileBrowserPanel/FileBrowserPanel.test.tsx` | 26.863 s |

The default reporter now emits file-level timings rather than a line for every
passing test. This makes future slow-file analysis direct; no measured speedup
is attributed to the reporter change. Four parallel shards target roughly
5-8 minutes each based on the old 19-minute run, with allowance for imbalance
and cold transforms. This is an estimate, not a CI result. Two consecutive
green runs on main remain the acceptance gate after the coordinator pushes.

Local verification used `CI=true`, the same config and shard arguments, and
an additional JSON reporter to compare executed file sets:

| Shard | Discovered/reported files | Passed tests | Existing skipped tests | Vitest duration |
|---|---:|---:|---:|---:|
| 1/4 | 230 | 2525 | 2 | 75.97 s |
| 2/4 | 230 | 2589 | 0 | 95.78 s |
| 3/4 | 230 | 2687 | 1 | 75.89 s |
| 4/4 | 229 | 3109 | 0 | 86.51 s |

The actual shard file sets are disjoint and their union equals all 919 files
from unfiltered Vitest discovery. Totals match the coordinator's unsharded run:
10910 passed tests and three existing skips. No test was skipped by this change.
The font fixture passes too. Runs were sequential to bound local resource use;
these numbers do not claim a Linux CI pass. Vitest 5 `list --filesOnly` ignores
`--shard`, so do not use it as a shard manifest: compare the JSON reports from
actual runs instead. The workflow contract test also exercises the aggregate
shell command against all 16 pairs of success, failure, cancellation and skip.

## Nightly release ordering

The nightly workflow checks out the public `nightly` snapshot, pins every build
and notes job to that commit, and passes it to the reusable daemon workflow.
`make nightly` publishes that snapshot through the shared squash tool; development
`main` stays private. The cleanup job moves the `nightly` tag, deletes the old release and recreates an
empty prerelease before the desktop and daemon matrices start. Successful daemon
builds can publish even if every desktop build fails. `tauri-action` reuses the
release with that tag and alone writes `latest.json`; daemon uploads contain only
`tuic-remote` and `tuic-bridge` binaries.

### Reruns keep the release (story 3161-17af)

On attempt 2 or later, `cleanup` keeps a `nightly` release published after the
run started, because jobs that passed already uploaded to it. It replaces an
older release and recreates a missing one. GitHub reruns `cleanup` only for
"Re-run all jobs" or when `cleanup` failed. A failed nightly needs a manual
"Re-run failed jobs": a job cannot rerun its own run while that run is in
progress. `.github/workflows/tests/test-nightly-release-cleanup.py` checks the rule.

## Nightly build limits

| Desktop leg | Tauri step | Job |
|---|---:|---:|
| macOS ARM64, Windows x64, Linux x64 | 90 min | 105 min |
| Linux ARM64 | 60 min | 90 min |

The 90-minute steps give a cold build (no Cargo target cache) 50% over the old
60-minute limit. The Actions cache is full (10.99 GB on 2026-11-23), so the Cargo
target cache is often evicted between nightlies. sccache cannot cache the
version-stamped `tuicommander` crate and its thin-LTO link (about 39 of the
44 Cargo minutes on Windows in run `45135610243`). The version-tag release
workflow is unchanged.

Measured Tauri step durations:

| Leg | Run / attempt | Cargo target cache | Tauri step |
|---|---|---|---:|
| Windows x64 | `45135610243` / 1 | Not found | Cancelled at 60m01s |
| Windows x64 | `45135610243` / 2 | Not found | 47m39s |
| Windows x64 | `43585255784` / 1 | Not found | 53m14s |
| Windows x64 | `41352790040` / 1 | Not found | 52m38s |
| Windows x64 | `41289223086`-`43591038382` (5 runs) | Restored | 36m49s-43m48s |
| Linux x64 | `45135610243` / 1 | Not found | 52m12s |
| Linux x64 | `41289223086`-`43591038382` (5 runs) | Not checked | 27m24s-36m30s |
| Linux ARM64 | `45135610243` / 1 | Not found | 49m06s |
| macOS ARM64 | `40706484667` | Not found | Cancelled at 60m01s |
| macOS ARM64 | `40267929758` | Not found | 50m34s |
| macOS ARM64 | `40293763128` | Restored | 32m28s |

Only run `45135610243` builds with `--features vulkan`.

## The Rust toolchain is pinned

Every `dtolnay/rust-toolchain` step takes its version from a workflow-level
`RUST_VERSION` variable:

```yaml
env:
  RUST_VERSION: "1.99.1"

# ...

      - name: Install Rust ${{ env.RUST_VERSION }}
        uses: dtolnay/rust-toolchain@stable
        with:
          toolchain: ${{ env.RUST_VERSION }}
```

The action's `toolchain` input overrides the `@stable` branch default, so the
branch name in `uses:` no longer decides the compiler.

### Why

`@stable` on its own floats. The day rustup publishes a new stable, the compiler
changes under the repository with no commit to point at: fresh clippy lints and
rustfmt reflows become a red `main` for whoever pushes next, not for whoever
wrote the code. That has happened three times — `7db734f9`, `20e58629`, and the
1.98 lints cleared on 2026-08-31 while CI was still green on an older stable, so
the tree failed locally and passed in CI at the same commit.

Pinning also makes the release reproducible: a tag built today and rebuilt in six
months uses the same compiler.

### How to bump the pin

1. Install the target toolchain locally (`rustup toolchain install <version>`)
   and make it the default for this checkout.
2. From `src-tauri/`, confirm both gates are clean:

   ```bash
   cargo clippy --all-targets -- -D warnings
   cargo fmt --check
   ```

   Fix whatever the new compiler flags. This is the work the pin defers to a
   deliberate moment instead of ambushing the next push.
3. Raise `RUST_VERSION` in **all five** workflows — `ci.yml`, `release.yml`,
   `remote-daemon.yml`, `nightly.yml`, `audit.yml` — in a single commit.
4. Push. CI runs on the new toolchain as part of that commit, so any breakage
   lands on its author and is bisectable.

Never raise the pin in one workflow only: `ci.yml` would then vouch for a
compiler that `release.yml` does not use.

> The local `rustc` is not pinned by a `rust-toolchain.toml`, on purpose —
> contributors keep their own rustup default. `cargo fmt --check` and clippy are
> the contract; the CI pin is what makes that contract stable over time.

## Note on clippy scope

CI runs `cargo clippy --workspace --exclude bm25 --all-targets -- -D warnings`.
It includes test and bench code. The vendored `bm25` patch is excluded from
Clippy, but remains in workspace tests.

## Windows library compile check

The Windows CI leg runs `cargo check --locked --manifest-path src-tauri/Cargo.toml --lib --target x86_64-pc-windows-msvc` before Clippy and tests. This check rejects Windows-only source errors, such as unguarded Unix signal constants, without linking a desktop application or test binary.

## Windows CMake debug flags

CI, release and nightly set `CMAKE_C_FLAGS` and `CMAKE_CXX_FLAGS` to `-Z7`
on Windows for sccache-compatible MSVC debug information. MSVC accepts both
slash and dash prefixes. Use the dash form because Git Bash converts `/Z7`
in environment variables into a Windows path before launching native Cargo.
That path reaches the CMake compiler probe as a source filename and fails the
`whisper-rs-sys` build. The Tests step uses Git Bash through
`scripts/with-test-tmp.sh`, so these flags must be safe in both shell paths.

## Windows rustc command length

Release and nightly set `CMAKE_CONFIGURATION_TYPES=Release` on Windows.
`whisper-rs-sys` adds every directory below its CMake build tree as a rustc
`-L` path, and every crate that depends on it gets these paths. The Visual
Studio generator of CMake 4.5 makes `Debug`, `MinSizeRel`, `RelWithDebInfo`
and `Release` folders for each target, also in the `vulkan-shaders-gen`
sub-build (CMake 3.29 does not). With `--features vulkan`, the rustc command
for `tuicommander_lib` in release run 43660914077 was 35,835 characters.
Cargo passes a command that is too long through a response file, but sccache
0.19 expands that file and starts rustc with the full command. Windows accepts
at most 32,767 characters, so the build failed with os error 206 (sccache 0.16
passed the response file through without caching). With only the `Release`
configuration, CMake makes 60 fewer folders and the same command is 28,772
characters. CMake also reads the variable from the environment, so the
`vulkan-shaders-gen` sub-build gets it. A local build without sccache does not
need it.

## Portable whisper.cpp CPU baseline

Release and nightly set `GGML_NATIVE=OFF` on every desktop leg.
`whisper-rs-sys` passes every `GGML_*` environment variable to CMake. With
the ggml default (native on), the x64 builds used the CPU of the GitHub runner
and emitted AVX-512, and dictation crashed on AVX2-only CPUs (issue #151).
With native off, x64 gets SSE4.2, AVX, AVX2, FMA, F16C and BMI2, and no AVX-512.
On macOS only `-march=armv8.4-a` from `CMAKE_C_FLAGS` applies, and every M1
supports it. A native build there takes the features of the runner chip.

`whisper-rs-sys` does not declare `GGML_*` with `rerun-if-env-changed`, so
cargo reuses a restored ggml build that was configured with other flags. The
"Drop cached whisper-rs-sys build" step removes its build-script output and
fingerprints before each build. After the build, the x64 legs run
`scripts/check-ggml-x86-baseline.sh`, which fails when a ggml static library
contains `zmm` registers or when `ggml-cpu` has no `ymm` code (an empty
disassembly).

## Headless workspace scope

The remote job checks `tuic-remote` with `--no-default-features`. Dictation is
already an optional dependency behind `desktop`; the headless daemon does not
use WebRTC. Its workspace test command also excludes `tuic-dictation`, because
`--workspace` selects that desktop-only member independently of feature flags.
The desktop workspace jobs still compile and test dictation with Meson and Ninja.

## Nextest setup scope check

`make test-shell` runs the frontend job's tool-independent shell tests. The
Nextest fixture setup scope check is named `scripts/check-nextest-fixture-scope.sh`
and runs explicitly in the Linux Rust job after workspace tests. That job
installs Nextest and already has the compiled test binaries. The check retains
its positive fixture-consumer and negative non-consumer assertions.

## macOS CI test compilation

The macOS and Windows jobs use the same compiler cache settings and native
compiler flags for the early desktop checks, Clippy and tests. This lets the
first checks populate the compiler cache without changing which targets or
features CI verifies. Cargo still builds distinct feature graphs and profiles.

The macOS cross-platform job has a 90-minute timeout. On `9a49ff1cb`, Clippy
finished in 9m27s and the test build took 67m17s. Nextest fixture setup then
spent 532.140s building the headless fixture binaries. Actual test execution
had only about 4m18s before cancellation, with 6483 of 7391 tests passing.
The longest completed test took 41.268s. This log does not separate compiler
optimization from linking, and does not measure a complete suite duration.

The macOS and Windows Tests steps set `CARGO_PROFILE_TEST_OPT_LEVEL=0` to avoid
optimizing workspace test harnesses. Non-workspace dependencies retain the
inherited `[profile.dev.package."*"]` optimization level of 1. The explicit
`tuic-terminal` test override also stays at 1 for corpus replays. Test selection,
retries, hang detection and the job budget stay the same. This does not change
release builds. The next CI run must measure the compile-time benefit and check
for runtime regressions.

## Fixture build profile and Windows cache

On Windows run `40150611058`, the test build took 45m36s. Nextest setup then
built the fixtures with the dev profile and no default features for 18m15s.
Dev includes debug information that the test profile disables. This second
profile and feature graph prevent reuse of many artifacts from the test build.

Local lib-only fixture setup uses `cargo build --profile test
--no-default-features --features test-fixtures`. Desktop CI runs nextest with
`--features dictation,test-fixtures` and sets
`TUIC_FIXTURE_FEATURES=dictation,test-fixtures`, which selects
`cargo test --workspace --no-run --features dictation,test-fixtures` instead.
The setup script passes that value unchanged. This
matches nextest's workspace test selection, including dev-dependency feature
unification. A binary-only build with `--profile test` does not activate dev
dependencies: under resolver 2 it omits features such as `tokio/test-util` and
`tuic-core/test-support`, so profile and top-level feature alignment alone do
not establish graph reuse.

The CI setup command runs no tests. Integration targets make Cargo build the
normal fixture executables; setup can reuse the workspace artifacts nextest
already built. Both paths put the executables beside the test binary's `deps`
directory under `debug`, so consumer path resolution does not change. Setup
scoping remains unchanged: unrelated lib tests do not build fixtures.
`scripts/check-fixture-build-graph.py` captures each builder's actual command
and compares its resolved package-feature graph with CI's workspace test graph.
It does not replace a full-workspace warm-build measurement on Windows.

That Windows run restored no Cargo target cache. Rust sccache reported 131 hits
and 1291 misses (9.21% hit rate); linked binaries and proc macros were among its
non-cacheable calls. sccache does not replace the Cargo target cache. The Windows
Rust cache now saves after a failed or cancelled job too, so later runs can
restore the existing `C:/t` artifacts instead of depending only on sccache.
These changes do not prove that Windows fits its 90-minute bound: a complete
Windows CI run remains the required runtime evidence.

## Release notes size

The nightly `update-notes` job groups commits since the latest stable tag.
Before publication, `scripts/cap-release-notes.py` limits the notes to 120000
UTF-8 bytes, below GitHub's 125000-character body limit. Oversized notes end at
a complete line and include a link to the full comparison against `main`.
Short notes keep their original contents.

The version-tag workflow uses the matching `CHANGELOG.md` section and a download
legend. It does not use the nightly commit-history notes step.


## Native Linux ARM64 desktop packages (2.1.2)

Release and nightly desktop matrices use `ubuntu-22.04-arm` for native aarch64
builds, alongside the unchanged Ubuntu 22.04 x64, macOS ARM64 and Windows x64
legs. GitHub lists this ARM64 runner in its [hosted runner reference](https://docs.github.com/en/actions/reference/runners/github-hosted-runners).
The runner host selects the Rust target and both bundled `tuic`/`tuic-bridge`
sidecars; this is not the headless remote-daemon build. Node/pnpm build the same
frontend locally on that host. Rust stays pinned to the shared workflow version.

The ARM64 leg uses native Ubuntu `libvulkan-dev`, not the SDK action's
x64 Linux tool binaries. Ubuntu 22.04 does not package `glslc`. The ARM64 step
builds shaderc v2023.8 from an immutable commit and the matching glslang,
SPIRV-Headers and SPIRV-Tools revisions in its `DEPS`. The helper
`scripts/build-linux-arm64-glslc.sh` checks each official source archive's SHA256
before extraction. It also installs pinned Khronos Vulkan-Headers 1.4.309 to
the task SDK prefix: Ubuntu 22.04 headers lack C++ declarations used by whisper.
Only build-time headers change; the SDK links the Ubuntu runtime loader from
`libvulkan-dev`. The helper builds the native compiler with CMake/Ninja and `python-is-python3` (the
shaderc version generator invokes `python`), and compiles a compute shader as
a prerequisite smoke check. No Git dependency-sync script or prebuilt x64
compiler runs. Linux x64 keeps the existing Vulkan SDK action.
It uses the existing Vulkan whisper backend, ALSA audio,
WebRTC audio processing (Meson/Ninja), WebKitGTK 4.1 and GTK 3. `GGML_NATIVE=OFF`
and `-march=armv8-a` keep the CPU baseline independent of the runner's CPU.
Vulkan acceleration needs a compatible device/driver; without a usable device,
whisper uses the CPU. The Vulkan loader is still required to start the app.

The intended ARM64 runtime baseline is Ubuntu 22.04 or a compatible aarch64 GNU
Linux distribution (glibc 2.35+, WebKitGTK 4.1/GTK 3, ALSA and AppIndicator).
The deb/rpm require the distribution Vulkan loader; the AppImage must carry
`libvulkan.so.1`. AppImage mounting requires working FUSE, or use its extraction
mode. An RPM filename does not prove compatibility with an older RHEL release:
its libraries must meet the build baseline. ARM32, musl and older glibc are not
supported by this desktop build.

`scripts/check-linux-desktop-packages.sh` checks the native host/toolchain, ELF
machine types of the desktop and both sidecars, deb/rpm architecture and Vulkan
dependencies, and the extracted payloads of all three package formats. It requires
a nonempty AppImage updater signature and uploads per-architecture SHA256SUMS.
Finalization requires all twelve supported default/format-specific updater
entries in `latest.json`: macOS ARM64 app, Windows x64 NSIS, and Linux x64/ARM64
AppImage/deb/rpm. Each entry needs a nonblank signature and its native package
URL suffix. Parallel Tauri updater writers can lose other platform entries;
missing macOS or Windows entries must block stable publication just as missing
Linux entries do. This validates completeness, not cryptographic signatures. The shell
installer selects `arm64.deb`, `aarch64.rpm` or `aarch64.AppImage` from `uname -m`
and does not fall back to x64. Browser Linux links stay on the asset chooser,
because a browser's OS string does not reliably identify CPU architecture.

**Evidence limit:** these workflow and selection checks are implemented, not a
claim that an ARM64 desktop package has already shipped or launched. Before
2.1.2 publication, record a native ARM64 run, package architecture/dependencies,
artifact SHA256, installation and actual desktop window/terminal smoke. No ARM64
Linux display or produced desktop artifact was available in the implementation
session; a daemon launch or a compile alone does not satisfy this gate.
