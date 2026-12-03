# TUICommander Release Runbook

Use this runbook for stable and versioned beta releases. `master` remains private
on Gitea; GitHub `main` contains only public snapshots. The shared publication
policy (`~/Gits/PUBLIC-RELEASES.md`) and the snapshot tool own the exclusion rules.
Keep public source, build and test inputs, user documentation, license and notices.
Keep internal plans, stories, review evidence and agent instructions private.

## 1. Prepare and review on private master

- [ ] Compare changes with the previous public release. Apply the [documentation
  sync matrix](sync-matrix.md) to user-visible changes. Check affected README
  sections, install and update instructions, guides, screenshots, commands,
  defaults, platform claims, compatibility notes and migration steps.
- [ ] Run `make bump V=x.y.z`. It updates version files, `CHANGELOG.md` and
  `SPEC.md`, then generates release notes. Review the notes and the versioned
  changelog; check breaking changes, fixes and `### Community` contributor PR
  links. Remove internal-only references from new public prose.
- [ ] Commit the reviewed source on `master` with a clean working tree. Prepare
  a separate JSON object with the groups `Breaking changes`, `New features`,
  and `Fixes`, each an array of public-facing sentences. The generated
  `release-notes.json` is not the input for this step.

## 2. Prepare and inspect the public candidate

```sh
make github-release RELEASE_PHASE=prepare V=x.y.z RELEASE_NOTES=/absolute/path/to/groups.json
```

This refreshes the local public `origin/main` tracking ref, creates a local
snapshot and runs the shared guard. **It does not push.** Keep the returned JSON
with `commit`, `tree`, `source`, `parent` and `ref`. In the examples below,
`$candidate` is that full `commit` SHA. Use the same SHA throughout; running
`prepare` again can create a different commit.

- [ ] Inspect the diff and file inventory against the returned public parent.
  Confirm build, test and docs inputs survived the filter and internal material
  did not. The automated path and secret checks do not replace this review.
- [ ] Build the public documentation from a disposable export of **that
  snapshot**, not the private checkout. Run `make docs` in the export and
  inspect the rendered book. Preview the website if it changed. Check changed
  relative links and images against the export, including links from README and
  the changelog; links to filtered private paths must not ship. Check examples
  and platform instructions against the candidate. Record results with the SHA.

## 3. Optional private CI precheck

With authorization to use the private CI sandbox and its hosted runner budget:

```sh
make github-release RELEASE_PHASE=precheck V=x.y.z RELEASE_COMMIT="$candidate"
```

`precheck` pushes only to the shared **private** CI sandbox, not to the public
repository. Coordinate its use. Save the returned `ci_commit` as `$ci_commit`
and wait for the sandbox `ci.yml` push-to-main run to complete. The sandbox
commit has different ancestry but the same tree as the candidate.

```sh
make github-release RELEASE_PHASE=verify V=x.y.z RELEASE_COMMIT="$candidate" RELEASE_CI_COMMIT="$ci_commit"
```

`verify` runs the shared push checks in dry-run mode. It requires successful
private CI on the exact candidate tree and returns the CI run ID. It does not
update public refs. Record the snapshot SHA, public diff, approved notes,
documentation checks and CI run ID. A different tree needs new private CI
when using this route. If public `main` moves, stop and verify a refreshed
candidate.

## 4. Publish, integrate, tag and verify

The owner's request to publish a version covers its candidate push,
integration, and tag. Do not request separate approvals or involve other
people. A pull request is not part of the personal release flow unless the
owner explicitly requests one.

1. If using the private precheck route, run:

   ```sh
   make github-release RELEASE_PHASE=publish V=x.y.z RELEASE_COMMIT="$candidate" RELEASE_CI_COMMIT="$ci_commit"
   ```

   It rechecks CI and pushes only `release/<version>`; it never regenerates the
   candidate from the current `HEAD`. For a public-CI-only release, push only
   the guarded candidate ref, then use the workflow below.
2. Wait for public push CI to pass on the exact snapshot. Fast-forward public
   `main` to that commit. If an enabled rule prevents it, report the concrete
   blocker; do not rewrite history or recruit a reviewer.
3. Tag the verified snapshot:

   ```sh
   make github-release RELEASE_PHASE=tag V=x.y.z RELEASE_COMMIT="$candidate"
   ```

   The target refuses unless public `main` equals the candidate. The `Release`
   workflow builds and publishes the release. Do not create a second release.
4. Verify the workflow finished successfully and check the published version,
   notes, platform installers, remote daemon assets, signatures and signed
   updater manifest. Apply any version-specific checks below. Check the expected
   stable or beta update channel and website deployment for the changes shipped.
   Close the matching milestone if present and create the next one.

## Publish an existing public candidate with TUICommander

Install or update the project workflow without starting a run:

```sh
node scripts/release-workflow.mjs "$TUIC_SOCKET" "$PWD" /absolute/path/to/tools/release/snapshot.py
```

Start **TUICommander release** with `version`, the full `commit` SHA, and the
public `branch` (`release/<version>` or `fix/release-<version>-public`). The
candidate must already be available locally and on `sstraus/tuicommander`.
The workflow never reads the development branch, creates a candidate, or sends
it to another repository. For this route use only the public GitHub Actions CI;
do not run the private precheck described in the legacy CLI procedure above.

1. Wait for the candidate's public `ci.yml` push run to pass. Fast-forward
   public `main` to that exact candidate and resume the workflow.
2. The workflow verifies public push CI for the exact branch and SHA. The tag
   step checks that `main` equals the candidate and creates the version tag
   without requesting a second approval.
3. After the tag-triggered release passes, verify signatures and platform checks
   from this runbook. Continue so TUIC can verify the published asset inventory.

The workflow stops on a failed check. It does not retry writes automatically.

## Recover a blocked release

**Stop publication when a required check fails. Let independent jobs finish.**
Publish one complete release only after all required checks and assets for the
same snapshot have passed. Do not publish a subset of platforms.

1. Record the version, full candidate SHA, public parent, Actions run ID and
   attempt, and each required job's result. Identify the failed phase: setup,
   compilation or linking, fixture preparation, tests, cache upload, packaging,
   signing, or asset verification. A timeout is not a test failure, and passing
   tests do not make a cancelled required job green.
2. If the cause is transient and the SHA is unchanged, rerun only the failed or
   cancelled job or partition when Actions permits it. Confirm the rerun uses
   the same SHA and that its input artifacts still exist. Keep successful
   results from the same SHA. If the required producer artifact is missing,
   rerun that producer and its affected consumers, not unrelated platforms.
3. If a source, test or workflow change is necessary, prepare a new snapshot.
   Check the fix on the affected platform first. Then run all required checks
   for the new SHA. Do not count checks from the old SHA toward the new one.
   Recheck the public parent, snapshot guard and local proof; use only an
   admitted candidate ref. If no ref is admitted, report the exact guard
   failure. Do not overwrite an old candidate ref or bypass a hook.
4. Resume integration and tagging only after public CI passes. Confirm public
   `main` equals the verified SHA before tagging.
   If packaging or signing fails, keep the release in draft and retry the
   affected job for that tag, with its dependencies as needed. Recheck the
   complete asset inventory, signatures and updater manifest before promotion.
5. After publication, verify the released assets and the expected update
   channel. Record which attempts or artifacts were reused and which checks
   were repeated. If a check cannot run, record the blocker; do not mark it as
   passed.

### Implement resumable native CI

This is a rollout plan, not a claim that the current release workflow supports
checkpointing. Start with macOS ARM64 and keep the pilot separate from an
in-flight release. Do not remove the current release checks during the pilot.

1. **Measure the baseline.** Use Actions step timestamps and a Cargo timings
   report. Record queue time, cache hit or miss, setup, compile/link, fixture
   preparation, test execution, and archive/cache transfer separately. On the
   local Mac use the same command, profile, features and target; report whether
   the run is cold or warm. Do not compare a warm app build with a cold full
   CI suite.
2. **Separate checks from test compilation.** Give Clippy and the desktop
   embedding check their own job budget. Build the test binaries once on the
   native runner. Upload the Nextest archive before test execution, with any
   fixture and relay binaries not provided by the archive. Record the commit,
   target, profile, features, toolchain and artifact checksums. Fail clearly if
   the archive cannot be published within the job budget.
3. **Run native partitions from that archive.** Restore the artifact, check its
   identity and checksums, and execute on the target OS and architecture. Make
   fixture setup consume the prepared binaries, not invoke Cargo again. Use
   non-overlapping, exhaustive partitions, disable matrix fail-fast, and make
   the final check require success from every partition and other mandatory
   job. A failed, cancelled, skipped or missing partition must not pass that
   check. Retain archives long enough to retry a release candidate.
4. **Prove recovery before adoption.** Deliberately interrupt one partition on
   a disposable run. Verify the final check stays blocked, other results are
   retained, and only the interrupted partition needs to rerun on the same
   SHA without compiling. Compare the partition inventory against the full
   suite and check that each test is assigned exactly once. Exercise a missing
   or mismatched archive as well. Consider test-level resume only if whole
   partitions are still too costly, and verify that a job can save its progress
   before the runner's hard timeout.
5. **Keep cache writes off the required check's critical path.** Benchmark a
   trusted default-branch cache writer and restore-only candidate jobs. Key
   reusable outputs by compatible platform, toolchain, lockfile, profile,
   features and native inputs. A cache miss must still run every check. Measure
   download and extraction against saved compile/link time, and verify the
   cold fallback. Cache entries improve future builds; a release attempt uses
   the verified archive, not a cache hit, as proof of its test inputs.
6. **Expand only after measuring.** Compare the time to a green candidate,
   recovery time after interruption, and runner minutes before extending the
   pilot to Windows or Linux. Benchmark native versus cross-compilation for
   the Linux ARM64 daemon separately; use the same inputs and run the same
   native smoke test against both resulting artifacts. Keep native desktop
   checks and packaging unless an alternative proves equivalent coverage and
   a measurable benefit.

## Prereleases (betas)

After publication, `release.yml` calls `notify-tap.yml` directly with the published
tag and prerelease flag. It uses the existing `HOMEBREW_TAP_TOKEN` to dispatch
`release-published` to `sstraus/homebrew-tap` with `repo` and `version`. The notifier
accepts stable `v*` releases only; beta and nightly releases do not update the tap.
It also listens for releases published outside the release workflow.
The direct call is required because [GitHub suppresses workflow runs for release
events created with `GITHUB_TOKEN`](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow).

Use `make bump V=2.0.0-beta.1` and the same snapshot, PR, and post-integration tagging steps for `v2.0.0-beta.1`. `scripts/release-flags.sh` makes `release.yml` publish any version with a `-` suffix as a prerelease that is never "latest", and `notify-tap.yml` skips prereleases. The stable updater endpoint (`releases/latest/download/latest.json`) and the install scripts read "latest", so stable users stay on stable. After every completed versioned beta release, the finalization job copies its signed `latest.json` to the rolling `beta` prerelease (never latest). Installers remain on the immutable versioned release. Settings → General → Expert Mode → Update Channel → Beta checks this feed automatically and also checks stable, so testers receive the next beta and the final release. New beta installations default to Beta; an existing saved channel is preserved, so existing users who install a beta must choose Beta once. Beta updates open the versioned download page; final stable updates install in-app. Nightly behavior is unchanged. An older beta finishing later cannot replace a newer feed. No beta is published if the versioned release or its manifest is incomplete.

The macOS terminal installer preserves an installed Beta or Nightly channel when no version is given. Use `install.sh beta` or `install.sh nightly` to select one explicitly, or pass a version with or without a single `v` prefix to pin it. A default stable install resolves GitHub's latest stable tag. Beta downloads use the immutable tag named by the rolling manifest.

## GitHub Issue Management

- **Labels**: Use `type:`, `P0-P3:`, `area:`, `effort:` prefixes. Apply `needs triage` to new issues.
- **Milestones**: Assign issues to version milestones (v0.4.0, v1.0.0, etc.)
- **Issue templates**: Bug reports and feature requests use `.github/ISSUE_TEMPLATE/*.yml` forms
- **Token for project ops**: Use `GH_TOKEN=$GH_STRAUS gh ...` when commands need the `project` scope (the default `gh auth` token only has `repo` + `workflow`)

## Daily public nightlies

Run `make nightly` only for an approved private `master` commit. It snapshots
`refs/heads/master` even when invoked from another clean branch, creating one snapshot per
local calendar day, parented to public `origin/nightly` (public `origin/main` for
the first nightly), removes private paths through the shared policy, and pushes
only the `nightly` branch and its moving `nightly` tag. `tip` is no longer used.
A repeated or earlier date is refused. `NIGHTLY_DATE=YYYY-MM-DD` selects an
explicit date. The workflow builds the exact public snapshot across desktop,
daemon, and release-note jobs, including manual dispatches.

Both targets require Python 3 and the orchestrator snapshot tool at
`~/Gits/personal/orchestrator/tools/release/snapshot.py`; `SNAPSHOT_TOOL` can select
another installed copy. The tool owns exclusion policy, ancestry validation,
secret scanning, and public push checks. Neither target pushes development `master`.

## Private and public branch reconciliation

The canonical local development branch is `master`, tracking `private/master` on
Gitea. GitHub's `origin/main` is the public release line; do not merge, rebase or
reset private `master` onto it after a release PR. Publication refreshes the
public tracking refs but does not import public changes into the private branch.
An external PR or web edit must be reviewed and imported separately (normally by
cherry-picking its actual change), without cherry-picking an entire release
snapshot. Preserve these imported changes in the next public snapshot.
Use `scripts/with-test-tmp.sh python3 scripts/test_release_targets.py` to exercise
these targets against disposable local bare remotes with the shared tool installed.


## 2.1.2 Linux ARM64 release gate

Story `3084-a4ba` adds the native Linux ARM64 desktop matrix for **2.1.2**, not a
2.1.1 correction. See [the CI platform contract](guides/ci.md#native-linux-arm64-desktop-packages-212).
Do not advertise verified ARM64 desktop support until these checks complete:

- [ ] Run the final release candidate on `ubuntu-22.04-arm`; preserve the package
  gate logs and `SHA256SUMS-Linux-ARM64.txt` (deb/rpm/AppImage).
- [ ] Confirm `latest.json` contains signed `linux-aarch64` and format-specific
  ARM64 URLs, alongside every default/format-specific x64/macOS/Windows target
  required by the finalization gate. Missing macOS/Windows entries must fail too,
  even when all Linux entries survived parallel uploads. No ARM64 URL may
  reference `amd64` or `x86_64`. Verify the signatures using the configured updater
  public key; a nonempty `.sig` alone does not prove cryptographic validity.
- [ ] On actual ARM64 Linux, record `uname -m`, `/etc/os-release`, artifact SHA256,
  package installation, and a desktop window with a working local terminal.
  Exercise update selection and CPU dictation fallback; record Vulkan device
  availability separately. Requires the produced package and a real desktop
  display. This remains unverified; headless daemon output is not a substitute.
- [ ] Reuse the final candidate's impact-selected checks and required batch gates
  for Linux x64, macOS ARM64 and Windows x64. Do not duplicate their full suites.

### Retained native evidence (2026-11-18)

The preserved **internal, unsigned 2.1.1** packages have native aarch64 runtime
evidence. This is prerequisite evidence, not acceptance of a signed 2.1.2 release:

| Format | Native environment | Verified result |
|---|---|---|
| DEB | Ubuntu 22.04.5 ARM64 | Normal dependency-resolving installation, resolved ELF libraries, mapped desktop and actual WebView DOM readiness |
| RPM | Fedora 44 ARM64 | Normal DNF installation, resolved ELF libraries, mapped desktop and actual WebView DOM readiness |
| AppImage | Ubuntu 22.04.5 ARM64 | Original artifact launched with `--appimage-extract-and-run`, mapped desktop and actual WebView DOM readiness |

Runs used disposable containers on native ARM64 hardware with Xvfb, isolated
user directories and read-only input packages. Artifact hashes stayed unchanged.
No host display, keyring, audio device or GPU was passed through. Missing keyring,
tray and portal services produced retained warnings; their behavior is not accepted
by the initial desktop smoke.

The release checks above remain open. These runs do **not** prove the final
2.1.2 pipeline, updater signatures or update selection, local-terminal interaction,
CPU dictation fallback, GPU acceleration, or default FUSE-mounted AppImage launch.
RPM evidence applies to Fedora 44, not every RPM-based distribution. Do not repeat
the internal-package smoke merely to substitute for final-candidate evidence.

For a task-local Linux ARM64 build through mbx, use the checksum-pinned upstream
1.29.1 tool from `bash scripts/stage-linux-arm64-mbx.sh <task>/tools`. Keep the
existing host tool and retained build artifacts unchanged. Version 1.29.1 fixes
loss of colon-bearing Cargo dependency metadata in shell launchers. Use a short,
whitespace-free managed target path and verify the generated launcher names the
pinned mbx directly, with a shebang no longer than 127 bytes. Longer paths fall
back to a shell and can still lose Tauri core metadata on dash.

A tool upgrade alone does not convert older multi-line shell launchers. The
focused native regression fixture is `python3 scripts/check-linux-build-script-env.py
<old-mbx> <fixed-mbx> <new-short-task-directory>`; run it through the build slot
with the native Rust toolchain. It preserves its old view, then changes only its
own build script to make Cargo regenerate the same launcher. It checks two
colon-bearing Tauri names and ordinary core/plugin controls through that actual
launcher. This is not package, installation, desktop or updater validation.
Regeneration of retained application launchers and the next package build need
separate authorization; do not clear a shared cache to force regeneration.
The fixed tool can discard managed incremental state from older tool versions.
The fixture confines this migration to its own cache and preserves its old view;
review the retained application's migration scope before another package run.

ARM64 asset names are `TUICommander_<version>_arm64.deb`,
`TUICommander-<version>-1.aarch64.rpm` and
`TUICommander_<version>_aarch64.AppImage`. Minimum runtime assumptions and package
limitations are in the CI guide above. The shell installer selects the native
architecture; a missing ARM64 asset is an error, never an x64 fallback.
