# Git Operations

Terminal placement uses a valid caller-bound `declaredWorktrees` association when
one exists, otherwise reported cwd. Creating a checkout through `git -C` does not
move the caller's process or its tab into that checkout. An explicit declaration
moves only its tab; saved-terminal restoration, reconnect and OSC 7 retain that
placement without changing shell cwd. Legacy `placementPath` alone is not authority.

**Modules:** `src-tauri/crates/tuic-git/src/{git,git_cli,git_graph,git_locks,git_reads,worktree,cow}.rs` (domain), `src-tauri/src/{git,git_graph,worktree}.rs` (app adapters)

The `tuic-git` crate owns Git subprocesses, reads, branch operations, worktree operations, and artifact warming. It depends on `tuic-core` for path spelling. The root app retains Tokio scheduling, `AppState` caches, configuration lookup, Tauri commands, and event emission; its adapters re-export the moved domain items at their former crate paths. The domain crate has no normal Tokio or Tauri dependency. The root `worktree.rs` adapter also fetches complete, paginated merged GitHub PR evidence over account-aware HTTP GraphQL and passes the response to `tuic-git` for SHA and ancestry verification. Workspace removal and MCP `branch_delete` both use that boundary.

Workflow launch uses `validate_branch_worktree_path`: the canonical path must identify a registered isolated branch checkout outside the archive pool, with no Git operation in progress. Detached-orphan removal uses the separate `validate_worktree_path` guard, which continues to refuse attached branch checkouts. Launch authorization never grants removal permission (#1883-eba0).

Worktree allocation finds registrations under `git rev-parse --git-common-dir`, resolved from the base repository. This supports normal, bare and linked-worktree bases. Each registration must still match the requested checkout path before TUIC writes its allocation marker; foreign and unregistered checkouts remain rejected. Keep and Reset Keep try the same common-directory lock used by archive and verify checkout identity before committing the lease change. A busy repository fails the request without delaying Keep in another repository.

Automatic merged-worktree archive and safe orphan cleanup wait five minutes after the last TUIC allocation marker was written. The marker lives in the Git worktree administration directory, so reusing an older checkout starts a new window. Missing or unreadable allocation age prevents unattended cleanup; explicit removal remains available. Automatic archive and confirmed safe-batch archive take the same exclusive lock on the Git worktree registration and hold it through the archive hook and move. PTY and ACP sessions in that checkout hold shared locks for their lifetime, including on standby hosts. A host crash releases its locks without waiting for a heartbeat or expiry. A fresh branch created from the default tip by SHA is classified as in sync, not as merged work.

Orphan scans and orphan removal share the temporary-path policy in
`tuic_core::temp_paths`. OS/environment temp roots, `~/Gits/.tmp` and Unix
`/tmp`, `/private/tmp`, `/var/folders`, `/private/var/folders` are excluded
before per-checkout assessment. Component matching checks registered and resolved
paths, including existing ancestors of missing checkouts. The path validator and
low-level orphan remover recheck the exclusion, so stale or confirmed requests
cannot remove temporary detached checkouts. Detached sidebar inventory is
independent: it can display these checkouts without authorizing cleanup.

Worktree removal verifies checkout and submodule safety before asking Git to unregister it. Git can return `Directory not empty` after removing the registration and some files. In that state, the removal call finishes deleting the known checkout directory and only then compares and deletes the branch ref. A failed cleanup reports the remaining path; an unregistered directory without TUIC ownership evidence is never recursively deleted.

Git **writes** are performed by shelling out to the `git` CLI via the unified `git_cli` module. Git **reads** go through the reversible `GitReads` port (see below), which serves some ops from in-process gix and the rest from the same CLI. The `git_cli::git_cmd(path)` builder provides consistent error handling, binary resolution, and credential prompt suppression across all callsites.

Windows checkout comparisons use `tuic-core::path_spelling::portable_spelling`: native and verbatim paths match Git's forward-slash paths. Unix backslashes remain literal filename bytes. Worktree creation passes its destination to Git in this same portable spelling, including the retry for an existing branch; filesystem state retains native paths. Git subprocesses enable `core.longpaths` on Windows, including deep submodule preservation refs. Worktree scripts use the same enriched PATH as Git subprocesses; the Windows search includes the standard Git installation and its `.exe` filename. Hook PATH entries use native Windows separators, put the resolved Git directory first, and remove case-insensitive duplicates. The hook keeps whole directories in precedence order up to cmd.exe's 8191 UTF-16-unit environment-value limit; later directories beyond that limit are omitted.

When Git Bash resolves Git for Windows' internal `ucrt64/bin/git.exe` or
`mingw64/bin/git.exe`, worktree scripts put that installation's `cmd/git.exe`
launcher first instead. The launcher initializes its own runtime environment.
Custom executables and installations without that launcher keep their selected
path. The bounded hook PATH and user script remain unchanged.

Fresh workspace safety reads share one porcelain status and HEAD between the
dirty count, fingerprint and merge classification. A live staged-index scan
checks for mode `160000` before running recursive submodule status. A checkout
without gitlinks has an empty submodule contribution to the same fingerprint;
real gitlinks still use Git's recursive status and recovery inventory. The absence
of `.gitmodules` alone never permits skipping that inventory.

Worktree creation resolves an explicit start ref to a commit before mutation.
The original ref retains Git upstream tracking. The branch-collision retry may reuse an
existing branch only when its tip matches the explicit base; it never resets that
branch. Requests without an explicit base keep the existing-branch fallback.
The app adapters capture `base_commit` from the allocated checkout before setup
scripts run and return it over IPC, HTTP and MCP.

## Async Execution & Caching

The root Git adapters run blocking domain operations inside `tokio::task::spawn_blocking`; the domain crate does not own a runtime. All Tauri git commands are `async` and run git subprocesses inside `tokio::task::spawn_blocking`. This prevents blocking Tokio worker threads during I/O-heavy operations like `git diff`, `git log`, or `git fetch`.

Git data is cached with a 60s TTL in `GitCacheState` (`state.rs`), one `moka::sync::Cache<String, Arc<T>>` per result type keyed by repo path. `moka`'s `get_with`/`try_get_with` **coalesce concurrent identical loads to a single computation** — replacing the previous hand-rolled `DashMap<String,(T,Instant)>` whose check-then-compute-then-set pattern had a TOCTOU race that let a `repo-changed` burst fan out N duplicate computes. `sync::Cache` is used (not `future::Cache`) because every loader is blocking git work run on the blocking pool; the sync `*_cached` helpers keep working without async (`git.rs::cached_get`/`cached_try` wrap the pattern). `github_repo_cooldown` stays a plain `DashMap` — it is a cooldown set, not a TTL value cache.

The shared worktree inventory resolves the canonical repository and archive pool only inside its cache loader. Worktree-storage override lookup tries the exact repository key first, then compares portable Windows spellings, so a canonical verbatim root and a registered drive path select the same override. Async refresh and synchronous MCP cache hits do not reload storage settings. After a durable repositories or repo-defaults save, the shared Settings publication seam compares storage defaults and normalized overrides with its last snapshot. A storage change invalidates the inventory and dependent diff-stat caches; unrelated edits and unchanged storage settings retain them. Invalidation is conservative across repositories (at most 256 entries per cache), not a per-repository settings scan on each hit.

The `repo_watcher` (FSEvents on macOS, inotify on Linux) monitors the working tree with per-category debounce (Git/WorkTree/Config) and invalidates aggregate repository caches on file system changes (which also clears the prompt `var_cache` for the repo), so git data refreshes immediately instead of waiting for TTL expiry. On macOS/Windows it registers a single recursive watch (near-zero cost at the OS level); on Linux it splits into pruned non-recursive watches over the working tree (skipping `ALWAYS_EXCLUDED_DIRS` and gitignored paths, adding watches for newly created dirs from the event callback) plus targeted `.git` watches (root non-recursive for HEAD/index/sentinels, `refs` and `worktrees` recursive — never `objects`/`logs`), because a recursive inotify watch would walk and watch every subtree (`node_modules`, `target`, `.git/objects`) and flood the callback (issue #82). Each **linked worktree gets its own watch**: its working tree usually lives outside the repo root (the `Sibling`/`AppDir` storage strategies), so the root's watch never sees it, and the git-state fingerprint is computed from the main checkout's index + porcelain status, so a worktree-local edit leaves it identical and the emit is suppressed. Without those watches an agent editing a worktree produced no event at all and the branch's sidebar diff badge stayed stale until the user selected the branch. The roots come from `.git/worktrees/*/gitdir` (`linked_worktree_roots`) and are re-synced by `sync_worktree_watches` on every git-state change — worktree add/remove is part of the fingerprint, so it always rides an emit and needs no watcher restart. `classify_path` matches worktree roots *before* the repo root, so a worktree stored inside the repo (`.worktrees/`, `.claude/worktrees/` — usually gitignored) is not dropped as noise. The watcher respects `.gitignore` rules and hot-reloads them when `.gitignore` is modified. The 60s TTL serves as a safety net for missed watcher events. Most IPC calls for git data hit the cache (~0.2ms) instead of spawning a git subprocess (~20-30ms).

**Sidebar monitoring:** `get_repo_diff_stats` uses the same single-flight repository cache for progressive loading and `get_repo_summary`. Working-tree events invalidate it, so dirty badges read current checkout state. Monitoring derives unstaged line totals and porcelain dirty records from one gix status traversal per checkout. Untracked files affect dirty count only. A status-entry error retains partial diff totals but sends dirty counting through its fresh CLI fallback. Monitoring counts porcelain dirty records through gix (staged plus unstaged modifications to one tracked path count once; untracked records count separately, including a file also staged for deletion); sparse checkouts and submodules retain the existing CLI fallback. It does not compute the removal fingerprint or recursive submodule recovery inventory. Cleanup and removal continue to call the fresh lifecycle preflight. A bounded monitoring-only cache retains each successful checkout diff/dirty pair for at most five minutes on macOS/Windows, only after complete recursive watches are armed. Raw callbacks invalidate the owning checkout before ignore filters; linked admin index/HEAD events use the checkout's resolved Git directory. Generation checks reject results superseded during a scan. Windows `Modify(Any)` notifications on existing mapped directories under the common `.git` or below checkout roots preserve status snapshots and watch authority: recursive child file/index/ref/config events carry the actual changes, including tracked files in ignored-looking directories. Checkout roots and unmapped paths retain conservative identity handling. Directory create/remove/rename, missing paths, and rescan still revoke trust where required. Normal linked-worktree inventory growth does not revoke existing watches, including when the bounded cache has evicted the main entry; the new checkout starts fresh and gets reuse only after its own watch is armed. Config, attributes, excludes and index/HEAD metadata signatures cover dependencies outside working-tree events. Watch loss, root replacement, stop and partial registration disable reuse until watches are re-established. Linux keeps fresh status reads because its pruned watches can omit tracked files in ignored/excluded directories. Sparse/submodule and failed status reads never reuse snapshots. Explicit Git operations invalidate their checkout; broad watcher refreshes preserve unchanged siblings. The fingerprint's main-checkout CLI status uses `--no-optional-locks` to avoid optional index writes.

**Submodules in monitoring:** Git, not gix, reads the status of a checkout with submodules, and `monitoring_status` keeps that answer like a gix answer. Its signature includes the HEAD, branch tip, index and configuration of each submodule, and an event in the checkout's own `modules` folder retires the answer. When a submodule can change where the watch does not look, there is no signature and each refresh asks Git: a git folder outside the checkout and its `modules` folder, a linked worktree of the submodule, a nested submodule, or a configuration with includes or its own ignore files. Sparse checkouts, and Linux, where the watch is not complete, also ask Git or gix at each refresh.

PR proof is reapplied on each repository stats refresh and is not stored in the ref-keyed local integration cache, so an upstream lookup can recover without local refs moving.

A sidebar refresh uses `monitoring_ref_keys` to share one ref snapshot. The cold read enumerates refs once; later reads retain ref targets and reflog hashes. A complete main-checkout watcher forwards changed paths to this snapshot, so a branch-only event refreshes that ref and its own reflog without probing sibling signatures. Watch startup uses signature validation until a delivered event confirms the stream is live. Watch errors, incomplete watches and standalone callers use mtime/size signatures; changed loose refs are resolved individually, while a changed packed-ref file rebuilds the shared targets. Unchanged HEAD/config and reflog contents are not reopened. Directory-level events conservatively validate signatures. A sibling branch tip is not part of another branch's key. All remote refs remain dependencies because any remote may prove containment. Repository handles come from the shared gix handle cache. This does not cache dirty-state scans or the worktree inventory across refreshes. The existing per-repository coordinator keeps one active refresh and one pending trailing request; Git events use the existing 500 ms debounce. A pending shared-ref/configuration or linked-HEAD change bypasses the base-checkout fingerprint, which cannot observe a sibling commit. Other no-op Git events retain the fingerprint guard.

Workspace id lookup for lifecycle inspection and removal uses the same fresh `GitReads.worktree_inventory` as sidebar discovery, not a second porcelain-derived identity map. This preserves literal symbolic branch names from checkout HEAD. Removal can also resolve missing registrations and pooled checkouts. Branch compare-and-delete does not dereference symbolic refs, so removing an alias never deletes its target.

Worktree inventory reuses its root repository handle and reads each checkout’s admin HEAD directly. It does not open a full repository for the main checkout or each linked checkout. Detached rebase checkouts still recover their branch from Git’s operation files; missing and archived checkouts remain excluded.

Dirty-state and lifecycle monitoring also reuse cached gix handles. The handle cache checks configuration mtime/size signatures before reuse, including loaded sources, standard user configuration, explicit includes and worktree configuration. A changed signature reopens the handle; unchanged checks do not reopen Git configuration. Branch-conditional includes also track symbolic HEAD. A configuration source modified during loading prevents reuse of that snapshot.

Merged classifications have a separate bounded cache keyed by repository refs, symbolic HEAD, Git configuration and branch reflogs. File saves and the repository cache TTL do not rerun `cherry`, integration history or `merge-tree`; moving a ref recomputes classification. This eliminates the integration-process fan-out across active worktrees. Git subprocess counts for unsupported gix checkouts remain dependent on the fallback reads.

**Watcher-miss observability:** each cache's `moka` eviction listener increments a shared `ttl_fallbacks` counter only on `RemovalCause::Expired` (TTL aged out without the watcher invalidating first) — explicit invalidations do not count. A rising counter means the watcher likely missed events; it is surfaced in the `cpu_watchdog` HEALTH/CPU-SPIKE snapshots as `git_cache_ttl_fallbacks`.

Internal callers that need synchronous access use `_impl` suffixes (e.g. `get_diff_stats_impl`) to avoid double `spawn_blocking` nesting.

## GitReads Port (gix migration)

Read operations go through a reversible `GitReads` port (`src-tauri/crates/tuic-git/src/git_reads.rs`) so individual ops can be served by in-process **gix** (gitoxide 0.89) instead of shelling out, removing the process spawn + FD + stdout-parse cost on hot paths. `CliGitReads` delegates to the existing `git_cmd`-based functions; `GixGitReads` implements the same trait with a `moka` handle cache (`ThreadSafeRepository` per path → thread-local `Repository` per call). `GitReadsRouter` (the global `git_reads()`) dispatches each op to its backend via a per-op `PerOpBackend`.

**An op is flipped to gix only behind a byte-for-byte parity ("shootout") test** comparing gix output to the CLI on a fixture repo. Where gix cannot match git's exact output, the adapter retains its CLI fallback.

| Op | Backend | Notes |
|----|---------|-------|
| `branches_detail` | **gix** | `references()` → shorten / peel / committer ISO8601 / author / summary / upstream. ahead/behind via the `ahead_behind` backend. |
| `ahead_behind` | **gix** | `rev_parse_single`, then **identical tips short-circuit to `(0, 0)` with no walk**; otherwise two `with_hidden` revwalks (counts are order-independent; handles no-common-ancestor). `branches_detail` asks this once per branch, and a branch level with its upstream is the common case, so the short-circuit is what keeps that fan-out off `O(branches x history)`. |
| `worktree_paths` | **gix** | `worktrees()` + main worktree; paths canonicalized to match `git worktree list` real paths. Warm status is attached after backend selection so CLI and gix return the same checkout data. |
| `blame` | **gix** | `blame_file()`; **renamed-history files fall back to CLI** (gix blame lacks `-C`/`-M` rename following). |
| `commit_log`, `graph_commits` | **gix** | gix has no built-in topo sort, so `gix_topo_order` reproduces `git log --topo-order` (Kahn seeded by commit-date) and `gix_decorations` reproduces `%D` byte-for-byte (reverse-refname order, `tag:` prefix, `HEAD -> branch`). `author_date` UTC is normalized to git's `Z`. |
| `status_counts` | **gix** | `repo.status()` items mapped to staged/changed counts (TreeIndex = staged; IndexWorktree Change/IntentToAdd/untracked/conflict = changed; `NeedsUpdate` skipped). **sparse-checkout / submodule → CLI fallback.** |
| `diff_stats` | **gix** (worktree) | unstaged worktree-vs-index `--shortstat` via per-blob `imara` (Myers + slider), binary excluded. Staged (`--cached`) and commit (`hash^..hash`) modes → CLI; sparse/submodule/error → CLI. |

**All 8 read ops are served by gix**, each gated by a byte-for-byte shootout test; the gix adapters fall back to the CLI internally for their unsupported edge cases (sparse/submodule, renamed-history blame, staged/commit diff). `Backend::Cli` is retained in `PerOpBackend` as a per-op rollback lever. The lever is temporary: after **2026-12-05**, if the shootout tests have stayed green and no op has been rolled back, `Backend::Cli` and its router arms are deleted (`CliGitReads` itself stays — the gix fallbacks and the shootout tests both use it).

The 0.85 → 0.89 dependency migration retains these operations, features and fallbacks. The cached repository-open error uses the unified `gix::Error` type. Upstream raises its minimum Rust version to 1.88, below this repository's CI compiler. Repository, status, blame and worktree facade calls keep the same inputs; worktree proxy paths are now anchored to the repository's opening directory. The existing CLI parity tests remain the behavior contract on macOS, Linux and Windows.

The displayed unified diff/patch (`get_git_diff`), stash, reflog, and **all writes/auth stay on the CLI permanently** — they are not part of the port. The `gix` dependency uses `default-features = false` with only `["sha1","revision","status","blame","blob-diff","dirwalk","parallel"]` (pure Rust, no C toolchain).

When the linked-worktree content index reads `git diff --name-only -z` or
`git ls-files -z`, NUL delimits paths. An embedded newline is part of the name.

## Monitoring Git Concurrency

Background repo-monitoring refreshes — `get_repo_summary_impl`, `get_repo_structure_impl`, and `get_repo_diff_stats_impl` — each fan out git subprocesses (worktree-list, `branch --merged`, per-worktree diffs). On a `repo-changed` burst across many registered repos this is unbounded and can spike concurrent git pipes past the OS file-descriptor limit (EMFILE) while flooding the main thread with IPC.

Each of these entry points acquires one permit from `AppState.monitoring_git_sem` (`MONITORING_GIT_CONCURRENCY = 8`) for the whole refresh, capping concurrent background refreshes to 8. Gating is per-function (not per-spawn) and deadlock-free because these entry points never call each other. **Operational git** (commit/push/stage/checkout/diff-on-click) is never gated — only monitoring work is throttled.

## Subprocess Helper (`git_cli.rs`)

Every git subprocess invocation goes through `git_cmd(cwd: &Path) -> GitCmd`. The builder provides three execution modes:

| Method | Use Case |
|--------|----------|
| `run()` | Strict — returns `Err(GitError)` on non-zero exit |
| `run_silent()` | Optional — returns `None` on any error |
| `run_raw()` | Full control — returns raw `Output` regardless of exit code |

`GitError` implements `Into<String>` for seamless use in Tauri command returns.

### Deadlines

`.timeout(Duration)` kills the invocation when it outlives the deadline and returns
`GitError::TimedOut` (`run_silent()` turns that into `None`, with a warning). Without
it a git call waits forever, which is right for the local reads that dominate this
module and wrong for anything that can block on something outside this machine —
a network `fetch`, or a user-supplied setup script.

The deadline path pipes stdout/stderr, nulls stdin (matching `Command::output()`, so a
child cannot park on a read of the app's own stdin) and drains the pipes on two reader
threads, so a child that fills a pipe buffer cannot deadlock against our own wait. On
timeout the child is killed **and reaped** (no zombie), but the reader threads are
deliberately not joined: a killed git can leave a grandchild (credential helper,
`core.askpass`) holding the write end open, and joining would reintroduce the unbounded
wait the deadline exists to prevent.

Two deadlines are in force:

| Constant | Value | Applies to |
|----------|-------|------------|
| `git_cli::FETCH_TIMEOUT` | 180s | Every `git fetch`: `conflict_assist.rs` (base refspec + PR head), `github.rs` `local_pr_diff` (base, `refs/pull/N/head`, head fallback), `worktree.rs` `fetch_if_remote` |
| `worktree::SCRIPT_TIMEOUT` | 900s | The user's worktree setup and archive/delete scripts, via `run_shell_script`. A timeout ends the script's process group (Unix; SIGTERM, then SIGKILL after 2 s for what is left) or `taskkill /T` while the shell is alive (Windows; descendants of an already-exited parent can survive), so a descendant that left the group survives; a finished script returns within about 2 s even if a background job still holds its output |

Both are deliberately generous. A fetch is the only git call that waits on something
off this machine (`GIT_TERMINAL_PROMPT=0` stops git's own prompt but not a blocking
`credential.helper`, a half-open TCP connection or a wedged mount); 180s clears a
dual-stack connect timeout, so an unreachable host still reports git's own error rather
than ours, and leaves room for a large branch delta on a slow link. The script deadline
is not there to bound how long a build may take — 900s sits above any plausible
cold-cache install-and-build — but to end the script that will never finish. Killing
work that would have succeeded is a worse outcome than waiting for it.

### Stale `index.lock` reclaim

`git_cmd()` reclaims a `.git/index.lock` left by a crashed process, gated by **two**
independent checks — age **and** ownership:

1. **Age** (`is_index_lock_stale`): a 0-byte lock is stale after 5s (git crashed
   before writing the new index); a non-empty one after 30s (index written, rename
   never happened).
2. **Ownership** (`probe_index_lock_owner`): `lsof -w -t -- <lock>`. If any live
   process still holds the lock open, it is kept whatever its age. Age alone cannot
   tell a crashed git from a merely slow one, and on a large monorepo an `add`/`stash`
   index write can outrun the threshold — deleting the lock under it corrupts the
   index.

The lock is located through `resolve_git_dir()`, not by joining `.git` to the cwd. In
a linked worktree `.git` is a **file** holding `gitdir: <path>`, so the naive join
traverses a file and the sweep returned before looking at anything — inert in every
worktree, which is where most of TUIC's work happens.

The `lsof` fork happens only for a lock the age rule has already condemned, never on
the hot path of an ordinary git call, and it carries a 2s deadline of its own — it
runs inside `git_cmd`, so an `lsof` stuck on a wedged network mount would otherwise
wedge every git call in the app.

The probe answers with a `LockOwnership`: `HeldBy(pids)` keeps the lock, `Unowned` is
the only outcome that licenses a delete, and `Unknown` carries **why** it has no
answer — `Unavailable` (no `lsof`, exec refused, an `lsof` that ran and failed,
non-unix) or `DeadlineExceeded` (installed, working, slower than the deadline).

`classify_owner_probe` reads that answer from **stdout and stderr, never the exit
code**. Measured on macOS lsof 4.91, "nobody has this file open" and "lsof could not
stat the path" both exit 1 with empty stdout; only stderr separates them, and `-w`
does not hide it (it silences warnings, not status errors). So: PIDs win outright — a
complaint never outranks an answer, and `HeldBy` is the safe direction; otherwise a
non-empty stderr is a probe that ran and *failed*, which is `Unknown`; silence with no
PIDs is the real "no match". Letting a failed probe land in `Unowned` would be a
fail-open with no log and no name, which is the failure this whole enum exists to
prevent.

Both `Unknown` arms **fail closed** (Boss's decision, 2026-09-07, #694-4fcc): with no
answer the lock is **kept**, logged at `warn`. The two costs are not symmetric — a
stranded repo is recoverable by hand, a corrupted index is not — and the age rule
alone cannot tell a crashed git from a merely slow one. Measured `lsof` latency on
this hardware ranges 0.32s–3.7s against a 2s deadline, so `DeadlineExceeded` is a
routine outcome, not an exotic one; treating it as permission to delete was the
sharpest edge of the old policy.

"Kept" is not "kept forever". The escape hatch is a second, much stronger rule for a
lock **no probe can adjudicate**: age at `UNADJUDICATED_LOCK_STALE_SECS` (1 hour),
far above the 30s ordinary threshold. The hazard fail-closed guards against is a git
that is merely *slow*, and the slowest legitimate index write is seconds — a process
holding `index.lock` for an hour is dead, not slow. This matters most exactly where
the probe can never work: on a host with no `lsof`, `Unavailable` is permanent, and
without the hatch a crash-orphaned lock would outlive the process that left it and
nothing could ever clear it. Evidence still outranks age at every age — `HeldBy`
returns before the hatch is considered.

On Windows there is no probe at all (`Unavailable` always), so an `index.lock` is now
reclaimed only via the hatch. That is safe rather than merely tolerable: Windows
refuses to unlink a file another process holds open, so the OS enforces the same rule
the probe does on unix.

## Copy provenance and cleanup

Warming can select an ignored directory in the source that is not ignored on an
older destination branch. Those copied files then look like new untracked work.
`copy_provenance.rs` snapshots their regular-file SHA-256 hashes before copying,
checks both copies after copying, and atomically stores a receipt in the linked
checkout's Git administrative directory. The receipt binds the source and
checkout paths and the Git administrative identity. Registered archive moves keep
that identity; a new registration cannot reuse another checkout's receipt. It is not stored in the working tree and does not change Git's
index or ignore rules. Existing destinations and symlinks do not receive proof.
Ignored destination caches keep normal Git semantics and are not hashed or added
to the receipt. The existing copy settings do not change this selection path.

Fresh lifecycle inspection and final no-force removal use the same classification.
Only a non-ignored untracked file with matching receipt, current source and current
destination hashes is an unchanged copy. Modified, missing, symlinked, unreadable,
source-changed and new payload files still block cleanup. A failed or partial copy
cannot publish proof for different bytes. A missing receipt never grants an
exemption; a malformed or unreadable receipt makes safety unknown. There is no
standalone file-deletion pass: the existing removal path still requires commit
integration, exact checkout identity, no live or suspended users, lock handling,
submodule preservation and its final fresh checks. Warming and removal retain
the existing warm lock and cancellation token.

Removal previews include `copied_files` with a path and classification. Untracked
files in an older checkout without a receipt use `uncertain-no-copy-proof`.
Equality with today's source does not establish historical origin. Inspection
never writes a receipt or deletes legacy files. Copy proof is deliberately not
reconstructed from a later source comparison.

## Linked-worktree warming (`cow.rs`)

Every managed workspace is a linked Git worktree. After Git creates the clean
checkout, `cow.rs` asks Git for ignored directories and copy-on-write copies
those directories from the parent. It excludes every `.tmp` or `.mdkb` path component,
tracked paths, ignored files, nested repositories, and any directory containing
the destination. Tauri `bundle.externalBin` entries additionally select their
target-triple sidecar files by configuration, rather than by hard-coded names.
Each sidecar copy lands only in a new worktree path; clonefile creates a separate inode, and warming skips an existing destination. The source executable is never opened for writing by this path.
Submodules initialise from the parent checkout first (with the configured remote
as fallback), so unpublished pinned objects remain usable; failures are returned
as workspace warnings.

HTTP, MCP, and desktop IPC creation return while copy-on-write warming is pending. Their
instructions say to wait before running a build; `GET /worktrees/paths?path=<repo>`
and IPC `get_worktree_paths` report each workspace's `warm_artifacts.status`
(`pending`, `done`, or `failed`). HTTP and MCP run a configured setup script
before warming. Desktop IPC currently starts warming before its frontend setup
script, so those two operations can overlap. Pending is recorded before
the setup script starts. If creation is cancelled during setup, the status
becomes `failed` instead of remaining `pending`. Removing or archiving a
worktree waits for an active copy, clears its warm state, and prevents a queued
copy from recreating the old path. Before Git removes a worktree, the removal
path restores owner write permission only inside that checkout, plus owner
search permission on directories before descending into them. This lets Git
remove ignored directories with modes such as `0644` without leaving a
half-deleted, unregistered worktree. Symlinks are not followed, and unreadable
directories still stop preparation before Git unregisters the checkout. A leftover path without Git registration is
reported with its path instead of being treated as a successful removal.

If Git has already unregistered a checkout but its directory remains, removal
still clears a pending warm token before attempting directory cleanup. A path
without a Git registration or a TUIC warm token is left untouched.

Archiving refuses a locked or missing checkout before moving it. It renames the
checkout into `__archived`, runs `git worktree repair`, and repairs initialized
submodule gitfiles and `core.worktree` paths. The Git administration directory,
HEAD, and reflogs remain registered; the workspace mapper hides archived paths
from active UI listings. A repair failure rolls the checkout back to its old
path. Allocation or rename-journal failures also restore the original path and
allocation state. The archive path is never unlocked and never pruned.

Orphan pruning accepts only a registered detached linked checkout with no Git
operation in progress. Immediately before removal it checks detached HEAD
reachability against all durable refs with `git for-each-ref --contains`; a
commit reachable only from the worktree HEAD/reflog is kept for recovery.

The Ask-mode cleanup dialog uses a separate automatic-removal assessment:
tracked and untracked changes, and commits reachable only from tags, make the
checkout unsafe for the countdown. Ignored files are allowed. The same check
runs again for an agent's remove answer and immediately before an automatic
removal; the dialog lists each unsafe reason. Clients poll and settle the
opaque generation they reviewed. Keep reserves that generation, then validates
the checkouts and writes the leases without holding a pending-map shard.

Non-force removal first requires a clean checkout and submodules, no Git
operation in progress, and a HEAD matching the captured branch tip. Git needs
one `--force` to remove a populated submodule even when it is clean; TUICommander
uses it only after checking submodule status and rechecking dirtiness immediately
before removal. A separate, confirmed lock override bypasses the lock during
removal; dirty-file `force` alone does not bypass a lock. Before removal, every
initialized submodule's HEAD and refs are copied into preserved refs in the
main checkout's module repository under a unique namespace. Before fetching,
the destination must resolve as that initialized module's Git root inside the
main checkout, with a Git directory distinct from the superproject's. An
uninitialized module or a misplaced `.git` file stops removal without deleting
the source checkout. Every stash and
reflog tip also gets a durable preserved ref, including older stash entries and
commits that have fallen off a branch. A missing checkout's module bundle
includes reflog objects before Git removes its registration. Missing-checkout
module destinations are resolved from each owning main module's `.gitmodules`
name-to-path mapping, including nested modules. Missing, duplicate, empty, absolute,
or parent-traversing paths stop cleanup before pruning; admin names are not a fallback. If preservation
fails, removal stops. For a deinitialized module, the leftover Git directory is
located by its configured `.gitmodules` name, including nested names that
differ from checkout paths; any retained admin state stops removal. The checkout is checked again after preservation,
immediately before Git removes it. Removing one checkout does not prune unrelated missing worktree registrations. A missing registered checkout requires force confirmation before preserving module refs and pruning its registration; a lock still needs a separate override. The normal workspace list hides missing checkouts. An
uninitialized submodule without Git state is safe to remove. The lifecycle preflight identifies a missing registered checkout explicitly; desktop and HTTP removal require a separate missing-checkout confirmation and recheck that the directory has not reappeared. Force confirmation
can carry a fingerprint of checkout status per path, HEAD, and submodule refs, rechecked
under the removal lock. The status portion records Git's per-path porcelain
entries, not the contents of a file that was already dirty. Branch deletion in
either mode uses the captured OID in a compare-and-delete operation. If proof
fails or the branch moves, removal reports a warning and keeps the ref. For
branch deletion, it checks the default branch's ancestry. A clean branch
whose commits were squash- or rebase-merged can also pass when `git cherry`
reports no unique patches. `git cherry` and context-free twin comparisons do not cover merge resolution
changes; a virtual no-op merge can cover the final tree instead. Content-based
proofs require a nonempty delta from the merge base. An empty start commit alone
is not integration evidence, even when a virtual merge leaves the default tree
unchanged. Actual ancestry and verified merged-PR evidence still apply. The removal
result names the matching rule.

Default-branch resolution uses only verified local Git refs, without a fetch:
the main checkout branch's explicit `branch.<name>.tuicommander-base`, then
local `main`, then local `master`, then `origin/HEAD` (local branch when present,
otherwise the remote-tracking ref), then the main checkout's attached HEAD branch. A linked
checkout never supplies the fallback HEAD. If none resolves to a commit,
lifecycle inspection blocks removal with an actionable reason; the sidebar
shows **No base branch**, with the full reason in its tooltip. Each branch-name
tooltip includes the status diagnostic once. Main checkouts do not show removal
warnings, because the sidebar cannot remove them.

The checked-out main worktree branch is another integration target: if it
contains the candidate tip, removal records `integration_ancestry` even when
the remote default branch is behind. Otherwise, a merged GitHub PR can prove
a squash merge when its fetched head contains the local tip. Open or closed
unmerged PRs, mismatched heads, and unavailable API data never prove deletion.
The request uses the repository-bound GitHub account and host. An incomplete
pagination read is unknown and is not cached; monitoring reuses definitive
answers for 300 seconds, while removal always asks again.
MCP worktree listing uses local monitoring proofs keyed by current refs without
resolving the full worktree inventory again for each entry. It reads GitHub proof
from the existing definitive-answer cache only; a miss stays locally unproven and
never starts network I/O. Background monitoring may populate the cache, while
destructive preflights still ask freshly. Its dirt,
fingerprint and submodule fields are still inspected freshly. A checkout HEAD
that differs from its branch ref bypasses the proof cache; destructive lifecycle
preflights always bypass it.
MCP `branch_integrations` and `branch_integration`, the branch panel's merged
set, and workspace lifecycle share `classify_branch_merge` in `tuic-git`.
Ancestry, base, reflog, branch-config, subject, changed-path and remote-containment
reads run in process (gix). Only a branch that no ancestry proof settles runs the
content heuristics. They first ask for the Git facts they need; the classifier then
fetches them for all pending branches at once: one `merge-tree --stdin`, one
`diff-tree | patch-id --stable` (the `git cherry` comparison) and one zero-context
`diff-tree --stdin`. The process count does not grow with the branch count (#3024-58fe).
A merge that must merge a submodule pointer runs in its own `merge-tree` process,
because `merge-tree --stdin` (Git 2.54, 2.56) crashes on the next merge and loses every
result; a failed shared run is retried one pair per process. The in-process work
still takes seconds over hundreds of branches (19.6 s for 759 local branches of this
repository on 2026-11-13), so `branches_detail`
carries no merged flag; the branch panel requests `get_merged_branches` (every local
branch) after the list renders. `get_repo_structure` classifies only the checked-out
workspace branches (`get_merged_workspace_branches_impl`, its own cache), so a restart
does not run the heuristics over every local branch (#3021-3a69).
An empty or absent branch reflog is normal after expiry or when reflogs are disabled.
The classifier returns `unknown` without an error or merge proof for that branch;
repository structure and sibling branch classifications still load on repeated
refreshes. This verdict does not authorize branch deletion.
The integration query does not treat `in_sync` as merged and supplies no proof
for it. Explicitly finished empty checkouts can still be recycled; that marker
is allocation consent, not merge evidence. Orphan discovery excludes detached
checkouts whose HEAD is the tip of a non-default local branch. Detection fails
closed if Git cannot inspect that tip or the branch refs. Automatic-removal
safety repeats the same exclusion against current refs, so a branch restored
after discovery protects its checkout from a stale cleanup proposal.
The classifier also recognises clean virtual merges whose tree equals the
default target, and exact same-subject twin patches with unchanged added and
removed lines. A squash message is corroborating evidence only. The
`content_superset` heuristic requires an exact-tip archive before deletion;
worktree removal rechecks it after the archive hook. Safe branch-panel
deletion uses this classifier and compare-and-delete instead of Git's
upstream-dependent `branch -d`. Explicit force deletion retains `branch -D`.
The integration tests cover ancestry, patch equivalence, no-op merges,
thresholds and known limits.

Keeping the branch skips branch-deletion proof while retaining dirty-work,
submodule, operation, and lock checks.

MCP `repo action=branch_delete` applies the same merge classification to a
local branch with no checkout. It refuses the current and default branches,
checks every worktree record, and accepts ancestry in the checked-out
integration branch or patch equivalence against that branch when GitHub PR
proof is unavailable. The ref is removed with its captured OID as the expected
old value, so an advanced branch remains intact. Remote refs are untouched.
For archived deletion, the domain result captures the exact primary or
tip-suffixed archive ref before deleting the branch; MCP returns that ref so
restoring it recovers the deleted tip.

`probe_cow_support` performs a real copy against the source/destination pair so
an unsupported filesystem produces one warning instead of one failure per
ignored directory. The probe and copy primitive share `COW_COPY_FLAGS` (macOS
`cp -c`, then GNU `cp --reflink=always`); neither may silently fall back to a
byte-for-byte recursive copy. Warming is best-effort: failure leaves a complete,
valid, cold linked worktree.
After each copy, warming adds owner write permission to cloned files and
directories. It does not follow symlinks or change the source checkout, so
sealed ignored evidence remains available and the new worktree stays removable.

Shared-store linking checks the main checkout with `git check-ignore` before adding a root-anchored entry to the common `info/exclude`. This file is shared by all worktrees: adding an entry is safe only for a store the main checkout already ignores. Stores not ignored there are skipped with a warning. A worktree-local negation also prevents linking. Existing paths are never replaced. No `extensions.worktreeConfig` or `core.excludesFile` configuration is changed.

## Tauri Commands

### Repository Info

| Command | Signature | Description |
|---------|-----------|-------------|
| `get_repo_info` | `(path: String) -> RepoInfo` | Get repo name, branch, status, initials |
| `get_git_branches` | `(path: String) -> Vec<Value>` | List all branches (sorted by rules below) |
| `check_is_main_branch` | `(branch: String) -> bool` | Check if branch is main/master/develop/trunk |
| `get_initials` | `(name: String) -> String` | Generate 2-char initials from repo name |

### Diff Operations

| Command | Signature | Description |
|---------|-----------|-------------|
| `get_git_diff` | `(path: String) -> String` | Full git diff (staged + unstaged) |
| `get_diff_stats` | `(path: String) -> DiffStats` | Addition/deletion counts |
| `get_changed_files` | `(path: String) -> Vec<ChangedFile>` | List changed files with per-file stats (single subprocess call) |
| `get_file_diff` | `(path: String, file: String) -> String` | Diff for a single file |

### Repository Summary

| Command | Signature | Description |
|---------|-----------|-------------|
| `get_repo_summary` | `(repo_path: String) -> RepoSummary` | Aggregate snapshot: worktree paths, merged branches, diff stats, timestamps, workspace lifecycle |
| `get_repo_structure` | `(repo_path: String) -> RepoStructure` | Fast: worktree paths + merged branches only |
| `get_repo_diff_stats` | `(repo_path: String) -> RepoDiffStats` | Slow: per-worktree diff stats, last commit timestamps, and workspace-id lifecycle verdicts |

Lifecycle is backend-authored from the exact checkout `HEAD`. Linked worktrees
report dirty state, default-branch ancestry, and removal safety. Any failed check
serializes as `unknown`, never as clean or safe.
When branch deletion is requested, worktree removal checks this verdict before
touching the checkout. Without force, an unmerged branch or unknown verdict
stops the combined operation and leaves the worktree in place. With force,
removal may discard dirty checkout files, but an unmerged branch is retained
with a warning.

The shared classifier also reports `pushed_unmerged` when the exact tip is reachable from any remote-tracking ref, regardless of branch name or configured upstream. `branch_integration.proof` and the removal result name the containing `refs/remotes/<remote>/<branch>` ref. Lifecycle, workspace-list and sidebar monitoring reuse this classifier; the monitoring key includes all remote-tracking refs so a fetch invalidates stale verdicts. This permits worktree removal with local branch deletion, while standalone integrated-branch deletion keeps its existing merge/archive policy.

Removal captures the containing remote ref and its OID after the cleanup script. One `git update-ref --stdin` transaction verifies that proof OID and compare-deletes the captured local branch tip under the same ref locks. If cleanup prunes the proof or a concurrent fetch replaces or conflicts with it, the checkout is removed but the local branch is preserved, and the result includes a branch-deletion warning.

When removal would delete an unmerged branch, the error card offers **Remove worktree, keep branch**. The action reruns lifecycle checks and confirmation with branch deletion disabled for that removal only; the repository setting stays unchanged.

The frontend uses `get_repo_structure` (Phase 1) and `get_repo_diff_stats` (Phase 2) for progressive loading — UI rows appear immediately, stats fill in later. Refresh is single-flight per repository, with at least five seconds between automatic refresh starts. Requests inside that window join one trailing refresh at the window end, which reads the latest state. Requests during an active pass request one subsequent pass; repositories have independent windows. Explicit repository additions, branch checkouts and merge cleanup refreshes bypass the waiting window for the affected repository while preserving single-flight reads. Sidebar badges can lag by up to five seconds plus the backend read duration. This guarantees that sustained filesystem events cannot repeatedly cancel Phase 1 and leave deleted worktrees in the persisted sidebar cache. `get_repo_summary` remains for backward compatibility.

### Branch Operations

| Command | Signature | Description |
|---------|-----------|-------------|
| `rename_branch` | `(path, old_name, new_name) -> ()` | Rename a branch |
| `update_from_base` | `(path, branch, strategy?) -> String` | Fetch base ref (if remote) and rebase or merge the branch onto it. On conflict, reports `(aborted)` only after `git rebase/merge --abort` succeeds; if abort fails, the error says the repo may still be conflicted and includes the manual abort command. |
| `start_conflict_assist` | `(repo_path, pr_number) -> ConflictAssistResult` | Creates a PR-head worktree and rebases it. A conflict-free result is `clean` only after a successful origin refresh; stale tracking or local fallback results are `clean_unverified` with `base_source` and `base_warning`. |
| `get_branch_base` | `(path, branch) -> Option<String>` | Read stored base ref from `git config branch.<name>.tuicommander-base` |
| `git_apply_reverse_patch` | `(path, patch) -> ()` | Apply a reverse patch for hunk/line-level restore |

## Data Types

### RepoInfo

```rust
struct RepoInfo {
    path: String,        // Repository path
    name: String,        // Repository name (from directory)
    initials: String,    // 2-char initials (e.g., "TC" for tuicommander)
    branch: String,      // Current branch name
    status: String,      // "clean", "dirty", or "conflict"
    is_git_repo: bool,   // Whether path is a git repository
}
```

`status` is the **same verdict the git panel shows**: `get_repo_info_impl` reads it
from `git_reads().status_counts()`, so the repo badge no longer forks a
`git status --porcelain` of its own beside the panel's `--porcelain=v2` read. One
status source per repo, one set of semantics (`status_counts_from_porcelain_v2` in
`git.rs`): `conflict` when a porcelain-v2 `u ` (unmerged) record is present, `dirty`
when anything is staged or changed, `clean` otherwise. Codes are read positionally,
so a file named `UUID.md` does not mark the repository as conflicted.

A repo git cannot read reports `unknown`, never `clean` — a green tick on an
unreadable repo is a silent failure.

**Still separate:** the repo watcher's git-state fingerprint (`repo_watcher.rs`)
runs its own `status --porcelain` v1, and `get_working_tree_status` runs its own
`--porcelain=v2 --branch --show-stash` because it needs the per-file entries that
`StatusCounts` discards.

### DiffStats

```rust
struct DiffStats {
    additions: i32,
    deletions: i32,
}
```

### ChangedFile

```rust
struct ChangedFile {
    path: String,       // Relative file path
    status: String,     // "M" (modified), "A" (added), "D" (deleted), etc.
    additions: u32,     // Lines added
    deletions: u32,     // Lines deleted
}
```

### RepoStructure

```rust
struct RepoStructure {
    worktree_paths: HashMap<String, String>,  // branch → worktree path
    merged_branches: Vec<String>,             // workspace branches merged into default
}
```

### RepoDiffStats

```rust
struct RepoDiffStats {
    diff_stats: HashMap<String, DiffStats>,       // worktree_path → additions/deletions
    last_commit_ts: HashMap<String, Option<i64>>,  // branch → unix timestamp (seconds)
}
```

## Utility Functions

### `get_repo_initials(name: &str) -> String`

Generates 2-character initials from a repository name:
- Split on hyphens, underscores, dots, spaces
- If multiple words: first letter of first two words (e.g., "tuicommander" → "TC")
- If single word: first two letters (e.g., "react" → "RE")
- Always uppercase

### `is_main_branch(branch_name: &str) -> bool`

Returns `true` for: `main`, `master`, `develop`, `trunk`, `dev`.

### `sort_branches(branches: &mut [Value])`

Sorts branches by priority:
1. Currently active branch (always first)
2. Main branches (main, master, develop)
3. Open PR branches (alphabetical)
4. Feature branches without PRs (alphabetical)
5. Merged/closed PR branches (alphabetical, always last)

## Workflow integration receipts

The workflow service checks both merge parents and compares the canonical merge tree with `git merge-tree --write-tree` for those exact parents before running pinned post-integration checks. A merge that adds unrelated content or drops checked source changes cannot receive an integration receipt. This verification requires Git >= 2.38; older installations receive an explicit version requirement. A conflicted merge is rejected with an explicit request for human review or a separately verified artifact; the current receipt path does not grant either exception.

The `run_git_command` IPC command and `/repo/run-git` HTTP route share one argument policy, checked before Git starts. The first argument must be an allowlisted subcommand, so global options such as `-c` or `--exec-path` cannot precede it. After the subcommand, normal Git options are accepted (for example `log --oneline`, `push --force-with-lease`); each argument stays one argv entry and `--` ends option parsing as in Git. Generic `branch` deletion (`-d`, `-D`, `--delete` and its abbreviations, short clusters such as `-fd`) is refused: branch deletion goes through the dedicated owner described below, and `worktree` is not allowlisted. On TCP listeners the HTTP route also requires authentication and a trusted origin; the local socket transport relies on the OS user. Network commands share the 180 s `FETCH_TIMEOUT`.

Force branch deletion first preserves the exact tip at `refs/archive/<branch>` and uses an expected-old-tip ref deletion. If `refs/archive/<branch>` already holds a different tip, the tip is archived at `refs/archive/<branch>-<sha7>` instead; an archive already at the same tip is reused. A checkout of the branch refuses deletion.

Stale creation recovery deletes only unregistered directories without a Git checkout. A sanitized-name collision with a registered worktree fails, preserving clean, dirty, and detached checkouts. Plain orphan directories can be recreated as worktrees.

The changed-file diff adapter reads raw status and numstat together with NUL
delimiters. This keeps one Git subprocess per request while returning actual
line counts and literal rename destinations for working-tree, staged and commit scopes.

Working-tree changed-file listings read untracked names with
`git ls-files --others --exclude-standard -z`. Nonempty NUL records are
used literally, including tabs, newlines and boundary spaces, so line counts
and file-diff consumers open the actual file. Staged and committed scopes
do not include untracked files.


Automation worktree cleanup (#1623-8b2a): Automation runs retain automation/run IDs and the exact created workspace path and ID in their saved snapshot, including after definition deletion. Worktree cleanup is explicit and limited to final runs. The backend resolves the saved identity and rechecks shared Git integration/archive proof, dirt, submodule commits and live sessions; it never forces removal or closes sessions. Shared `automation_action` actions `worktree_preview` and `cleanup_worktree` accept a saved run `id` on IPC, HTTP, MCP and CLI.

### Finished checkout recycling

Workspace creation writes a durable `reserved` allocation marker in the linked checkout
Git administration directory before it returns. Only explicit archive or safe removal
writes `finished`; merged ancestry or missing sessions alone does not release a checkout.
Creation can rename and reuse a finished checkout from the same repository when Git
proves it clean and integrated, with no unpushed submodule commits, lock, operation,
pending warm, or live session. Recycling uses ordinary Git cleanliness, not the
copy-proof cleanup exemption: non-ignored copied payloads prevent reuse so the next
allocation cannot inherit their receipt. Ignored artifacts stay in place. Git registration and
submodule paths are repaired. The old workspace removal event precedes the new creation
event. A durable `tuic-worktree-renames.jsonl` journal lets external registry consumers
reconcile paths. Each record, including its newline, is serialized before the
append so parallel archive workers do not interleave JSON fragments. Allocation uses a blocking OS file lock in the Git common directory;
concurrent creates wait, and a process exit releases the lock. A failed recycle restores
the old checkout path, registration, branch and finished allocation state before returning
the error. Live sessions prevent recycling; fingerprint-confirmed forced deletion keeps
the existing deletion contract.

The existing removal/creation events are the frontend rename boundary; clients do not
need a separate `worktree_rename` response listener. The shared backend removal
notification retracts restore rows and declarations in the locked repository file,
even with no connected frontend. It announces the changed repository snapshot.
Frontend removal retracts saved peer placement declarations together with the old
sidebar workspace. Live PTY working
directories do not move with sidebar placement. The allocation guard excludes live
sessions rooted in the candidate checkout or its descendants.

Suspended checkout ownership uses the durable `suspended-sessions.json` records,
not just live PTYs. Both cwd descendants and worktree placement hold the checkout.
Shared allocation skips these users; removal, archive, branch deletion and orphan
cleanup refuse them even after force or session confirmation. Storage read errors
fail closed. Lifecycle removal retires matching core worktree bell offers.

### Worktree removal and terminal ownership

Frontend removal events, post-merge cleanup and refresh pruning share cwd-based
terminal cleanup. Workspace terminal arrays are a display index, not authority to
close a PTY. The cleanup reads each terminal's current reported cwd immediately
before closing it and uses directory-boundary, separator-independent containment.
Missing cwd is not permission to close. Surviving tabs from a removed row are
reconciled to their cwd workspace or parked in the Global Workspace.

Creation alone remains cwd-based. Explicit caller declarations override cwd only
for display placement, never terminal cleanup. A declaration must match an existing
workspace id and checkout path; removal retracts it. An undeclared repo-root session waits
for the root workspace to be discovered rather than joining the selected linked
worktree.

Explicit worktree removal uses the same current-cwd terminal cleanup as removal
events and refresh. Sidebar membership does not authorize closing a PTY. Tabs
outside the removed checkout are rehomed after successful removal.

### Checkout discovery inventory

CLI and Gix return branch-addressed `worktree_paths` plus a separate `detached_worktrees` list. Detached records contain the path, full HEAD SHA, seven-character `short_head`, directory name and `state: "detached"`. They do not create workspace IDs. The root adapter supplies the effective configured worktree base’s `__archived` pool. Live discovery also hides checkouts directly under another `__archived` directory when their Git administration directory contains TUIC’s `finished` allocation marker. This keeps externally created and former-storage archives hidden after a storage change without hiding unrelated directories with that name. Unfiltered inventory still includes archives for removal. Gix resolves the common Git directory before finding the main checkout. CLI discovery reads NUL-delimited `git worktree list --porcelain -z`, so newline paths remain intact.

### Worktree discovery diagnostics

The additive inventory also returns `worktree_diagnostics` records with `path`, nullable `branch`, `state` (`missing` or `duplicate_branch`), and `guidance`. Bare repository metadata is not a checkout and does not produce a missing-checkout diagnostic, including when inventory starts from a linked checkout backed by a bare common directory. Missing or broken checkouts never enter the selectable map. Discovery does not prune registrations. A forced duplicate branch keeps one deterministic primary checkout (lexicographically smallest path); additional paths become read-only diagnostics. Legacy lifecycle resolution uses the same primary ordering so an action does not target a different duplicate. Workspace IDs do not change.

Synchronous and asynchronous inventory cache loaders retain only successful reads. MCP repository listings report `worktree_error` on discovery failure; ACP workspace snapshots report `worktreeError`. Bisect recovers `BISECT_START` only when it resolves to an existing local branch. Rebase recovery uses the shared Git directory resolver, including relative gitdir paths and the main checkout.

Unavailable detached registrations are excluded from automatic orphan cleanup in both Ask and On modes, including the Ask countdown. They remain repair diagnostics until restored or explicitly removed. Safe-only removal rechecks availability, so a directory moved after assessment cannot be pruned automatically. Explicit user-confirmed removal remains available.

### Archive workspace checklist

The fresh removal preview includes `archive_checklist`: pass/fail labels, the
Delete verdict and action explanations. It reuses lifecycle dirt, merge proof,
submodule hazards and live-cwd ownership. A default-integration-ref `rev-list`
adds the missing commit count. Unknown inspection never passes. Permanent Delete
recomputes the verdict before mutation and also requires zero remaining live
sessions. The dialog can offer Delete for an otherwise eligible checkout with
active PTYs; the UI rechecks and closes only reviewed sessions before requesting
deletion. Suspended or unknown users still block deletion. Explicit Archive uses the existing
fingerprint-confirmed finalization path and retains dirty files and unmerged refs.

## Archived checkout retention

`tuic_git::worktree::archive_worktree` records archive Unix seconds and the exact canonical checkout path/branch/tip in the per-checkout Git admin `tuic-archive.json`, after the archive script and move. It also preserves the tip in `refs/archive/`. The app resolves `archive_retention_days` from repository override → `.tuic.json` → global default (0/Off), then calls the domain sweep during repository refresh. The sweep and recycling share the allocation lock. Only finished, registered immediate `__archived` children with matching metadata qualify; legacy records fail closed. A fake clock drives real Git boundary tests. Non-force `git worktree remove` rechecks safety and removes registration without pruning unrelated entries. Dirty files, live sessions, locks and changed recovery evidence prevent removal.

WF07 adds an opt-in typed native integration saga. It checks a pinned two-parent merge object before publishing it, serializes by canonical Git common directory, and keeps proof debt and cleanup independent. Exact-tip archives and TUIC non-force removal protect source workspaces. See [Native integration](workflows.md#opt-in-native-integration-wf07) for rollout, conflict and recovery rules.
### Unrelated branch histories

The integration classifier checks for a common ancestor before computing a
branch delta. A `git merge-base` exit status of 1 means that the two histories
are unrelated. It supplies no content-integration proof, but does not fail the
repository's merged-branch inventory. Other Git failures still propagate.
If no default candidate shares an ancestor, branch queries and workspace lifecycle/monitoring return `commit_status: "unrelated_history"`, even without a reflog. This is a successful classification, not a refresh error, and cached PR metadata cannot turn it into merged work. Compact and rich sidebar rows show **Unrelated history**. Worktree removal must keep its branch; standalone branch deletion requires an existing exact-tip archive. A candidate with shared ancestry still permits normal integration proofs.

## Backend cleanup policy

`worktree_policy` owns cleanup eligibility, Keep leases, automatic archive retries and timing. A 60-second backend clock runs in desktop and headless hosts for watched repositories. Each checkout gets at most two archive attempts with fresh proof; a changed tip stops the retry. The lifecycle response includes the reason of a refusal without writing a SQLite Keep lease. A refusal lives in the same scheduler process only and belongs to one branch tip. Other checkouts are inspected normally. Archive retention runs on the same clock, not on a UI refresh.

An idle repository must cost almost nothing, whatever the number of its worktrees; `an_idle_repository_with_100_worktrees_starts_almost_no_git` guards fewer than 10 git processes per minute. The clock therefore asks in this order, and the steps before the attempt start no git in a checkout: the merged verdict from the ref-keyed monitoring cache, the Keep lease rows, live sessions, the creator session, the stored refusal. A checkout whose creator session lives waits for that session without a retry time; the next tick after its exit makes the attempt. Any other refusal, and a merged checkout that is not eligible, is tried again after 10 minutes, and an identical result doubles that wait up to 160 minutes. A moved tip starts from the beginning. The attempt itself keeps its complete fresh proof. A tick sends one repository change, and only when a displayed reason changed.

Human Keep choices from orphan review and PR cleanup share fingerprint-bound, 24-hour rows in `tuic.sqlite3`. Reset Keep deletes the shared row. A changed known fingerprint or expiry releases the lease. Expired and unconditional leases need no Git fingerprint scan. Unreadable state does not revoke Keep, and an automatic retry lease for a different fingerprint cannot overwrite a human Keep. Orphan review validates all listed checkouts and writes their leases in one transaction. If a checkout moved or was replaced, start a new review; none of that dialog's leases were written. Post-merge branch deletion with Keep detaches HEAD without changing its commit, so the existing lease does not need a second write. Keep writes and automatic archive share the Git common-directory lock. Before moving a checkout, the archive checks its lease again under that lock. The sidebar reads `cleanup_keeps` and temporary `archive_refusals` from the repository snapshot. Removal review reads `cleanup_decision` from the lifecycle response. Automatic finalization, orphan removal and automatic PR deletion consult the same owner.

`post_merge_cleanup` accepts typed steps and returns ordered `{ id, error, note }` reports. The backend stops at the first failure, never deletes a fork PR's origin branch, and preserves an unchecked worktree step. The app, PR detail and sidebar use one `usePostMergeCleanup` controller. No client builds Git cleanup commands.

### Archive dialog review

The removal preflight adds read-only review data to `archive_checklist`: checkout/repository/workspace identity, dirty entries from the existing changed-file reader, commit summaries using the same integration refs as the count, and session names. Lists are capped at 50 files and 20 commits; remainder text is backend-authored. Missing optional arrays mean the inspection was unavailable, not an empty list. Diffs and commit files load lazily through the existing `get_file_diff` and `get_changed_files` transports. Review fields do not change removal eligibility or the final mutation recheck.
