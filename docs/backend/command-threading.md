# Command threading

## Bot CRUD

`bot_contract`, `create_bot`, `get_bot`, `list_bots`, `update_bot` and `delete_bot` are async. IPC and HTTP share these functions; each dispatches SQLite work through `tokio::task::spawn_blocking`, never the desktop main thread. New-bot default working-folder creation runs in that same blocking operation; the record commits only after its folder is created.

## Session Chat Send now

`send_queued_agent_command_now` is async. Both IPC and HTTP run the shared blocking queue claim and native submission on `tokio::task::spawn_blocking`. In the interrupt mode the command returns after the Escape write: the queue flush on the next idle edge types the prompt, so no command waits for idle evidence. The background mode sleeps the native key and submit gaps, and the idle flush writes to the PTY, so neither runs on a UI thread or a Tokio worker.

## Plugin discovery

`list_user_plugins` is async and runs the complete manifest scan and payload
hashing through `spawn_blocking_fs`. The HTTP route awaits this same command;
neither transport reads plugin files on the IPC thread or a Tokio worker.
Targeted discovery logs the plugin ID and manifest failure reason before
skipping an invalid manifest, as full discovery does.

## Agent run configuration discovery

`list_agent_run_configs` reads the saved profiles on the blocking pool. HTTP
awaits that command, and MCP uses the same reader on its agent handler pool.

## Plugin settings

`plugin_settings_action` is async. Service reads and locked transactions run through spawn_blocking; apply only publishes the existing plugin reload event. Existing synchronous plugin registration performs its small private-file migration before granting capabilities.

Where a `#[tauri::command]` runs, and how to decide for a new one.

## The rule

A command declared as a plain `fn` gets `ExecutionContext::Blocking` and runs
**inline in the IPC handler**. On macOS that is the main thread, so anything slow
in it freezes the WebView — not "makes the app feel slow", freezes it, cursor and
all, until the call returns.

A command declared `async fn` runs on the Tokio executor instead. That takes it
off the UI thread, but an `async fn` full of `std::fs` calls still parks a Tokio
worker for the whole operation. Blocking work needs `spawn_blocking` **as well**.

So there are three placements, and the choice is not a style preference:

| Shape | Runs on | Use for |
|---|---|---|
| `fn` | IPC thread (macOS main thread) | Work bounded by a few µs: a cached getter, an atomic load, a pure transform |
| `async fn` | Tokio executor | Work that awaits, or that is bounded and short |
| `async fn` + `spawn_blocking` | Blocking pool | Filesystem, subprocesses, locks that a busy thread may hold, anything unbounded |

`fs::spawn_blocking_fs` is the helper for the third row. It flattens the
`JoinError` into the closure's own `Result<T, String>`, so the caller sees the
error the operation actually produced rather than an opaque join failure.

## IPC and HTTP must agree

Every command has an HTTP twin. Both transports drive the *same* work, so both
must make the same threading decision — otherwise the same operation blocks a
Tokio worker over HTTP while running fine over IPC, or vice versa, and the
divergence is invisible until someone profiles the transport nobody tested.

The way to keep them in step is structural, not disciplinary: **the HTTP route
calls the command**, and the command owns the `spawn_blocking`. A route that
reaches past the command into a `*_impl` has opted out of the guarantee and needs
a comment saying why.

The terminal grid reads are the one place that cannot follow that shape. Their
commands are `#[cfg(feature = "desktop")]` and the routes also compile into the
headless `tuic-remote` binary, so the route physically cannot call the command.
There the shared unit moves one level down: both call `pty::vt_try_read`, which
owns the `spawn_blocking`. Same guarantee, one layer lower.

Before story 607-f483 the two had drifted in both directions: `search_files`
offloaded over HTTP but not over IPC, while `search_content_all` offloaded over
IPC but not over HTTP.

## Agent session discovery (2026-10-19)

`discover_agent_session` is async and moves all filesystem and process reads to
`spawn_blocking`. Its HTTP route awaits the same command. The synchronous
`discover_agent_session_blocking` service remains available to the subagent-map
and suspended-session paths, which already run on blocking owners.

Ego discovery caches the binding by sessions root and pid. A cache hit reads only
the bound lease and checks its pid and writer lock. Ego leaves its lease file
behind after exit, and its heartbeat is written at acquisition rather than
renewed, so matching pid text alone cannot validate a cache hit after pid reuse.
An unlocked, missing, corrupt or changed-pid lease invalidates the cache. A miss
scans the store and chooses the matching pid with the latest heartbeat, as before.
Only a binding with a held writer lock is cached. No filesystem work runs while
the cache mutex is held.

### Transport regression (2040-16b2)

The retained 2026-10-19 09:00 macOS sample shows the native main thread inside
`discover_agent_session` → `ego_session_for_pid` → filesystem reads. A synchronous
scan blocks shared IPC dispatch, including input and frame receipts from other
sessions. This is evidence of a shared-thread delay, not proof that every
historical frame-gate warning came from discovery.

The Unix regression uses an 800 ms FIFO-backed lease read, continuous terminal
output, real kernel PTY echo and a second session's production frame ticker.
Echo and the second frame consumer must progress within 200 ms of the read
starting. The test exercises the HTTP route on a single-thread async runtime;
it protects the shared async discovery boundary, not native WebKit
keyboard-to-paint timing. The same regression fails before 2057 moved discovery
to the blocking pool.

## Audit (2026-08-18)

### Application launchers (2026-10-11)

`open_in_app`, `open_in_custom`, the Design Mode Chrome/Edge launcher and the
macOS microphone settings opener use
`tuic_core::child_reaping::spawn_reaped`. A named thread owns process creation
and the subsequent OS wait. The caller receives the spawn result and returns
while the application is still running; it does not wait for application exit.
Creating the thread before the child prevents a thread creation failure from
abandoning a child. Spawn errors reach the launcher caller, and wait errors are
logged without command arguments. This lifecycle is shared by IPC and HTTP
callers. Design Mode does not rely on Tokio orphan collection: its wait owner
continues after the launch runtime ends, including for a short-lived browser
handoff to an existing profile. It does not replace PTY child ownership or kill
launched applications.

### Remote update (2026-09-26)

`prepare_remote_update` and `update_and_restart_remote` are async commands.
Their HTTP routes call the same `remote_update` service. Binary reads and writes
use Tokio files and bounded streaming; network probes, asset retrieval, upload
and restart verification await without blocking the IPC main thread.

### Native stories (2026-09-25)

`story_action_command` is `async fn` and offloads SQLite and ownership resolution with `spawn_blocking`. The headless-compatible `/stories/action` route offloads the same shared Rust service independently; the MCP `workflow action=story` entry runs it through the existing blocking handler. This keeps disk I/O off the macOS IPC thread and Tokio workers.

391 `#[tauri::command]` declarations, 222 of them syntactically sync. Most are
correctly sync — cached getters, atomic reads, in-memory state. What follows is
the part of the inventory that matters, so this class of bug does not regrow
unnoticed.

### Moved off the UI thread in this story

`fs.rs`: `write_file`, `write_file_if_unchanged`, `create_file`, `create_directory`, `delete_path`, `rename_path`,
`copy_path`, `copy_path_abs`, `move_path_abs`, `add_to_gitignore`,
`fs_read_file`, `list_directory`, `search_files`.
`work_items/start_work_prompt.rs`: `build_start_work_prompt` uses the same
`spawn_blocking_fs` lane to read and expand repository brief templates.
`markdown_review.rs`: `markdown_review_changed_lines` checks saved text against disk and computes zero-context buffer diffs on the blocking pool.

`lib.rs`: `read_file`, `read_editor_file`, `read_external_file`,
`read_editor_file_external`, `write_external_file`.
`ai_agent/tools.rs`: `read_file`, `write_file`, `edit_file`, `list_files`,
`search_files`, `search_code` — routed through `blocking_fs_tool()`, which is a
table rather than six match arms precisely so a test can assert the routing.

`list_directory` is the one that looks harmless and is not: it runs
`git status --porcelain` as a subprocess for the requested subdir.

`pty.rs`, the terminal grid reads: `terminal_styled_rows`,
`terminal_scroll_info`, `terminal_search`,
`terminal_search_buffer`, `terminal_get_row_text`, `terminal_get_logical_line`,
`terminal_get_selection_text`, `terminal_get_lines`, `terminal_get_cursor_line`,
`terminal_hyperlink_span` — all through `pty::vt_try_read`, and their HTTP twins in `mcp_http/session.rs` with them. The unused `read_vt_log`, `terminal_get_block_rows` and `terminal_hyperlink_at` commands were removed in #2115-1333.

`pty.rs`, the grid mutations that answer with a frame: `terminal_request_frame`,
`terminal_scroll` and `terminal_exit_alt_screen`. A live sample caught
`terminal_request_frame` serializing on the main thread while the reader held
the vt lock. The first two share `pty::grid_full_frame` / `pty::grid_scroll`
with their HTTP routes. Two hops for one session can run in either order, which
is safe for these: a full frame and the alt-screen exit are idempotent, and the
relative scrolls the UI sends (scroll-to-bottom, selection edge scroll) move in
one direction at a time. `get_session_foreground_process` and
`get_session_leaf_pid` (process-table syscalls) moved with them.

Every one of them moved, including the single-row reads. The cost that matters
is not the work the closure does, it is the wait for the vt mutex, which the PTY
reader holds through a whole `serialize_dirty_rows`. A one-cell read waits
exactly as long as a whole-scrollback search, so a line drawn between "cheap"
and "expensive" reads would only rot.

Their return type changed from `T` to `Result<T, String>`, which is what an
`async fn` borrowing `State<'_, _>` requires. An `invoke` that used to always
resolve can now reject, on a failed blocking-pool task.

That is not a new failure mode — `transport.ts` throws on any non-2xx, so the
browser path has always had a rejection to handle — but three frontend callers
turned out never to have handled it, and desktop had been hiding that:

- `CanvasTerminal.tsx`, the debounced search refresh, fire-and-forget from a timer
- `CommandOverview.tsx`, `getCommandText(...).then(setCommandText)` with no catch
- `useTerminalContextMenus.ts`, "Copy Block Output" — it awaits, but `ContextMenu`
  invokes the async action and discards the promise

Each now catches and logs. `terminal_search_buffer` was already safe: its only
consumer aggregates with `Promise.allSettled`.

`plugin_pty.rs`: `plugin_read_session_output` went the same way. It was already
`async`, so it was never on the IPC thread — but its body took the same vt mutex
inline, which parks a Tokio worker instead. It is the clearest example of why
row two of the table above is not enough on its own. Its capability check stays
on the caller's thread deliberately: a plugin without `pty:read` should be
refused without occupying a pool slot.

The cold-start follow-up (`606-fe99`) moved the splash-gating config loaders to
async wrapper commands in `lib.rs`: repositories, UI preferences, notifications,
repo settings/defaults, prompt library, notes, activity, keybindings, agent
config, and provider registry. The wrappers use unique Rust names and preserve
the existing IPC names with `#[tauri::command(rename = "...")]` while running the
file-locked loaders on the blocking pool. `load_config` is also async but reads
the cached `AppState`, so it
does not need a blocking hop. This makes the frontend `Promise.allSettled`
hydration genuinely concurrent rather than a queue of synchronous IPC handlers.

The same follow-up made `detect_all_agent_binaries` async with one blocking-pool
task per non-empty binary, and moved `detect_orphan_worktrees` onto the blocking
pool. Its HTTP route now awaits the command directly, so both transports share
the placement. The startup CLI version probes and atomic replacement also run in
a detached blocking task instead of inside Tauri `setup`.

Agent binary detection and terminal launch-argument preparation also use async
commands that offload CLI lookup, version and bounded `--help` probes to the
blocking pool. Their HTTP counterparts await the same commands, leaving Tokio
workers free while a configured CLI takes time to answer.
Each `--help` probe owns a process group on Unix or a Job Object on Windows,
so timeout cleanup includes descendants of a launcher script. A timeout is
cached as unsupported for that binary's path, size and modification time;
quick inconclusive exits remain retryable after a short cooldown.

### Orphan removal (1638-c94c)

`remove_orphan_worktree` now uses `async fn` and `spawn_blocking` for its entire
shared removal helper, including path validation, live-session safety checks,
git subprocesses, recursive deletion and cache invalidation. Its HTTP route
already used the blocking pool. Arguments, safety rules and result shapes are
unchanged. The module-boundary regression checks the desktop command placement.

Retained macOS logs show a heartbeat gap on 2026-10-13 while sequential worktree
removals ran on `ThreadId(01)`. This is correlation, not a captured replay or
proof that this command caused that historical gap. Live desktop confirmation
requires Boss to restart the build; no second desktop instance was launched.

### Known gaps, with reasons

| Command | Why it is still where it is |
|---|---|
| `fs_transfer_remote_paths` (`remote_transfer.rs`) | Async IPC/HTTP coordinator. Source enumeration, tar production and receiver extraction run on the blocking pool; HTTP and archive spooling are streamed asynchronously. |
| `fs_transfer_paths` (`fs.rs`) | Still sync, so its recursive directory copy runs on the main thread. It is the backend of a drag-drop, and the D&D surface needs Boss's approval before it is touched. Conversion is mechanical when that comes — see the `DEFERRED` note at the site. |
| `resolve_terminal_path` (`fs.rs`) | A single `canonicalize` + `is_dir`. Microseconds on a local disk; a stale network mount could stall it, which is a real but unobserved risk. Its batched sibling `resolve_terminal_paths` — the one a terminal screen actually calls, with tens of candidates — **is** on the blocking pool, so the risk that scaled with candidate count is gone. |
| `resolve_markdown_link` (`fs.rs`) | `async fn` using `spawn_blocking_fs` for canonicalization of the source, target and root. UNC paths return `external` before any filesystem probe. |
| `warm_content_index` (`fs.rs`) | `warm_index` is an in-memory config read plus a map entry plus a spawn — the build itself already runs in the background. It fires on every repo switch, so it stays cheap by design: the `index_strategy` gate and `ensure_index`'s dedup both short-circuit before any work. |
| `set_ansi_colors` (`pty.rs`) | Locks *every* vt buffer in a loop on the IPC thread, so the stall grows with session count. Same reordering objection as the row below, and it fires once, when the user picks a theme. |
| `terminal_scroll_to` (`pty.rs`) | Still takes the vt lock inline. Two `spawn_blocking` hops for one session can run in either order, and `terminal_scroll_to(line)` is absolute, so reordering lands the viewport on the wrong line. It needs the coalescing `terminal_scroll_to_offset` already has — which is also why it is the cold path, since the wheel and the scrollbar drag go through the offset command and never touch this lock. |
| Remaining commands in `worktree.rs`, `tuic_cli.rs`, `tunnels/`, `dictation/`, `plugins.rs`, `agent.rs` | Sync commands still run git subprocesses, keyring calls, hardware enumeration and recursive deletes. `detect_orphan_worktrees`, `detect_all_agent_binaries` and the four named in the 2026-09-12 sweep below are no longer in this set; the other commands remain a starting list for the next sweep. |

## Post-merge cleanup (2026-09-12)

The dialog froze the window for the whole run, and the reason was the drift this
document predicts: **every HTTP twin was already on the blocking pool while the
IPC command was a plain `fn`.** Four commands moved to `async fn` +
`spawn_blocking`, one per step of the dialog:

| Command | What it does inline |
|---|---|
| `switch_branch` (`worktree.rs`) | stash + checkout, and it can wait on the index lock |
| `delete_local_branch` (`worktree.rs`) | `git branch -d`, cascading into a worktree removal |
| `finalize_merged_worktree` (`worktree.rs`) | moves a directory (archive) or deletes one |
| `close_pty` (`pty/commands.rs`) | two 100 ms `sleep` deadlines waiting for the child, then an optional recursive delete |

`close_pty` is the one to keep in mind: the cost is per session and the cleanup
closes a workspace's terminals in a loop, so the freeze grew with the number of
tabs on the branch. `run_git_command` — pull, push, stash pop — was already
async and correct.

Two source-scan tests lock it in, in the shape `lib.rs` already uses for the
splash-gating loaders: `post_merge_cleanup_commands_never_run_on_the_ipc_thread`
(`worktree.rs`) and `close_pty_never_runs_on_the_ipc_thread` (`pty/tests.rs`).
Each asserts the `async fn` signature **and** a `spawn_blocking` in the body,
because row two of the table above is not enough on its own.

## Stale-temp repository repair (2026-09-13)

`list_stale_temp_repository_candidates` and `repair_stale_temp_repositories`
(`config.rs`, story 763-d219) are plain sync `fn`, matching `save_repositories`
exactly rather than the async splash-gating loaders above: both do the same
class of work `save_repositories` already does inline on the IPC thread — a
`ConfigFile` file-locked JSON read (and, for repair, a write) — and neither is
part of the parallel boot hydration `606-fe99` moved off it. They are also
low-frequency, user-explicit actions (a preview shown once, a repair confirmed
once), not something that fires per-keystroke or per-frame. Left inline as a
deliberate, documented choice rather than converted preemptively; revisit
together with `save_repositories` if repository writes are ever swept onto the
blocking pool.

## Managed workspace removal (2026-09-12)

MCP `repo worktree_remove` used to call the blocking removal core directly from
its async native-tool handler. Removing a linked worktree can recursively
delete large ignored build artifacts, so it may take tens of seconds. The
native MCP path now uses `spawn_blocking`, matching both the
Tauri command and HTTP route. The bridge gives create and remove the same 305 s
workspace-operation response deadline; its ordinary 10 s deadline cannot report
a removal failure while the backend is still deleting the workspace.

## Workspace lifecycle preflight (2026-09-13)

`get_workspace_lifecycle` is `async fn` and moves its Git status, ref mirror,
rev-list, and merge-base work to `spawn_blocking`. Its HTTP twin does the same.
Repository-wide lifecycle snapshots run inside the existing progressive Phase 2
blocking tasks and monitoring semaphore; no Git subprocess runs on the WebView
IPC thread.

### Comments that asserted a cost the code did not have

Three were found and corrected. They are recorded because a wrong comment is
worse than no comment — each one had already talked a reader out of checking:

- `mcp_http/fs_routes.rs` — "a single `read_dir` + sort, which completes in
  microseconds". It runs `git status` as a subprocess.
- `mcp_http/fs_routes.rs` — the BM25 path is an "in-memory query (fast, stays on
  the executor)". Its grep phase opens up to 50 files.
- `fs.rs` — "BM25 phase: get top-ranked files (~1ms)". Nothing bounds it; the
  cost is proportional to the index.

Private secret entry: `secret_form_bootstrap` is a short synchronous identity
check; `secret_form_submit` is async. MCP request/consent waits on a oneshot
without holding the blocking pool. Run uses Tokio child pipes; no PTY or shell.
`set_terminal_literal_reads` is synchronous: one in-memory set update, no I/O.

`get_prompt_receipt` is async and uses `spawn_blocking` for the metadata read and MCP receipt adoption. It performs no file reads on the IPC path; explicit instruction file snapshots happen at launch.

### ego perimeter commands (2026-10-06)

`ego_perimeter`, `ego_set_perimeter_roots`, and `ego_set_perimeter_network`
are async IPC handlers. IPC and HTTP call the same `ego_cli::perimeter` core,
which awaits `tokio::process::Command` and reads ego's JSON. TUIC performs no
configuration-file rewrite or provider request on this surface.

### Native clipboard (2026-10-10)

`write_clipboard_text` and `read_clipboard_text` are desktop-only async commands.
They create and access arboard inside `spawn_blocking`, including the lock that
serializes clipboard operations. The managed clipboard stays alive between calls
so Linux retains ownership of copied text. Clipboard and worker failures return
`Err(String)`. Browser clients use `navigator.clipboard`; these commands have no
HTTP routes because remote clients must not access the host pasteboard.

Automation `automation_action` is async. Shared Rust parsing routes Run Now to
the owner-guarded runtime; definition, history, aggregate and preview work uses
`tokio::task::spawn_blocking`. HTTP calls the same boundary.

The async commands in `github_review_threads` run network work asynchronously; repository account resolution delegates blocking filesystem/credential lookup to the existing resolver.

The `github_pr_action_commands` wrappers are async. GraphQL/REST work stays off the main thread and reuses the existing blocking account resolver.

## Account actions

`accounts::account_action` is async. Shared `execute` moves registry/vault/file-lock work to `spawn_blocking`; token verification awaits bounded HTTP without following redirects. The HTTP account action calls the same service. No account filesystem or keychain work runs on the IPC main thread.

## Merged-PR proof (2026-10-11)

Worktree lifecycle, removal, branch integration/deletion, and sidebar monitoring
pass `AppState` to the account-aware HTTP GraphQL proof. The synchronous domain
callback uses `Handle::block_on` only on `spawn_blocking` threads; the domain crate
remains independent of Tokio. `merge_and_archive_worktree` is now an async Tauri
command and moves its complete merge/cleanup implementation to `spawn_blocking`,
matching its HTTP twin and `finalize_merged_worktree`.

`open_default_app` is async and host-only. It validates the URL or path, builds
the platform launcher, and hands spawn/wait ownership to the shared
`tuic_core::child_reaping::spawn_reaped` thread. It never waits for application
exit on the command caller.

`work_item_provider_bridge` is synchronous: it atomically claims/completes an in-memory request and checks the cached write opt-in. Provider/network work is asynchronous in the frontend adapter; no filesystem or network work runs in this IPC handler.

Desktop close policy: `request_quit` selects a policy action on the main thread without disk I/O. `resolve_close` saves Remember through `spawn_blocking`; real quit closes PTYs through `spawn_blocking` before calling `AppHandle::exit(0)`.

`list_open_markdown_tabs` is async and reads repository configuration through
`spawn_blocking`. `sync_open_markdown_tabs` only updates an in-memory metadata
snapshot and emits invalidation; it does no file I/O.

### Suspended tabs (2026-10-14)

The async `suspended_session_action` command and its HTTP route both call `suspended_routes::dispatch`, which owns `spawn_blocking`. Config locking, agent-store verification, process discovery and PTY creation run on the blocking pool. MCP suspend uses the same blocking Rust owner and never waits for a frontend verdict.

`plugin_github_action` is async: it validates plugin/account identity, loads credentials off the main thread, then calls the existing async B6/B7 services. HTTP uses the same adapter.

`plugin_http_cancel` is an async IPC command (not macOS-main-thread work). It updates the plugin-scoped request registry; fetch observes cancellation while awaiting its full request future.

`force_retry_provider_recovery_command` is async and runs the shared input-lock
transaction and agent command writer in `spawn_blocking`, not on the main thread.

`save_frame_workload` is async. Recording validation, filesystem writes, sync and rotation run inside `spawn_blocking`, never on the desktop IPC thread. HTTP uses the same function and writer admission bound.

### Session usage

`get_session_usage` is async. Profile resolution, exact ego binding and the
normalized snapshot are shared with `GET /sessions/{id}/usage`. Provider/CLI
I/O is bounded and never runs through a synchronous Tauri command on the
macOS main thread.

AI Chat selection: `ai_chat_selection` is async (workspace resolution); `select_ai_chat_conversation` is async and runs the config transaction through `spawn_blocking`, never on the macOS main thread.

`get_ego_usage` is async. It shares the live-terminal source and bounded report reader with session usage; no process wait runs on the macOS UI thread.

## Sleep assertion refresh (2402-12a0)

`block_sleep` and `unblock_sleep` are async compatibility entry points into the
same backend-owned policy. Both use `spawn_blocking` for process inventory,
locks and the native keepawake transition. Neither accepts a frontend busy flag.
The dedicated `sleep-prevention` thread owns periodic reconciliation even when
no WebView is loaded; it shares the same serialized native guard.

### Story request draft commands

`story_generate_draft` is asynchronous and awaits the existing owned ACP one-shot.
`acp_one_shot_prepare` is asynchronous: reservation expiry uses `tokio::spawn`,
so it must run on Tauri's executor, not the synchronous IPC thread.
`acp_one_shot_cancel` only signals an in-memory watch handle. Neither command
performs filesystem, model or subprocess work on the caller.
The driver keeps connection teardown on its detached task when a caller disappears.

## Event-run draft PR publication

Completed event runs load validated automation definitions and read the workspace
branch with `git rev-parse` through `spawn_blocking`. Filesystem locks and git
process waits do not occupy a Tokio worker. The async continuation resolves the
repository API and publishes the draft with the existing allowlist and branch
checks. Prerequisite errors and blocking-task failures reach the existing
publication warning; this boundary does not add retries or durable outcomes.

## Archive retention

The backend scheduler runs `sweep_archive_retention_impl` on its blocking cleanup tick. Config reads, allocation locking, Git inspection and deletion do not run on the async request executor; no client-triggered retention command or route is exposed.

### AI Chat voice target discovery

`get_voice_targets` is a synchronous read of live ACP attachment snapshots; it performs no filesystem or process I/O. HTTP hands-free disarm uses a blocking worker because an ACP exit notice waits for the existing prompt queue acknowledgement.

`acp_session_set_viewed_repo` is synchronous: it only validates an attached session and updates its in-memory repository hint under the ACP connection lock. It does no filesystem, network or process work. The HTTP handler uses the same manager method.

### AI Chat message actions

`acp_message_action` is async. IPC and HTTP await the same prompt-queue acceptance path;
configuration persistence runs on `spawn_blocking`, not the WebView or a Tokio worker.
`acp_message_reactions` is a synchronous in-memory configuration read with no filesystem or
process I/O. Accepted action ordering is serialized through persistence so desktop and phone
marks follow the same order.

## Waiting items and agent health

`boss_attention` and its headless HTTP twin both run `boss_attention::snapshot` on `spawn_blocking`: native SQLite story/workflow reads and session projection never execute on the IPC thread or a Tokio worker. The command is desktop-gated, so the headless route invokes the shared service directly with the same placement.

### Native update installation

`install_app_update` is async: the verified plugin download runs asynchronously,
then `spawn_blocking` owns archive scanning, filesystem free-space measurement and
the plugin installer. No archive IO or installation runs on the WebView thread.
The calling WebView owns its checked `Update` resource and progress channel.

`workflow_neutral_action` is an async IPC command. It moves neutral authoring,
publication, SQLite reads/writes and run commands into `spawn_blocking`; the
HTTP action uses the same placement and shared backend service. Neither performs
blocking workflow storage on the WebView main thread. MCP's existing synchronous
workflow dispatch calls that same service on its transport execution path.

Plugin `plugin_file_size` and `plugin_read_file_range` are async IPC/HTTP commands. Capability checks run before filesystem work is dispatched through `spawn_blocking_fs`; path canonicalization, stat, seek and exact reads run on the blocking pool.

## Provider quota commands

`get_provider_quotas`, `get_session_quota_binding`, and `refresh_provider_quota` are async Tauri commands. The first two read registry state; refresh awaits the registry's single-flight read and policy. The matching HTTP routes use the same operations.

The local status-line relay returns the user's command after settings resolution,
without awaiting quota processing. One background worker per credential runs the
existing identity-aware quota path and coalesces updates received during a slow
read. macOS `security` reads use the existing bounded-process helper with a
60-second deadline that kills and reaps the direct child.

### Contextual Progress replies

`progress_reply` is an async IPC command. Its persistence and normal peer-mail
operation run in `tokio::task::spawn_blocking`, not on the macOS main thread.
The HTTP route calls the same service and returns the same receipt.
