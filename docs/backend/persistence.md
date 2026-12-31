# Persistence

**Module:** `src-tauri/src/db/` (`mod.rs`, `tuic.rs`, `legacy.rs`, `retention.rs`, `retention/files.rs`, `retention/instances.rs`)

TUIC keeps its SQLite data in the app config directory (`config::config_dir()`,
the same directory as `config.json`), never in a repository. Stories 3104-2fd1,
3105-d266 and 3106-327c (2026-11-21) set the layout below.

## Rules

- Durable, low-write data lives in **one** file, `tuic.sqlite3`.
- Only a high-volume append log gets its own `<name>.sqlite3`.
- Every database file uses the `.sqlite3` extension.
- Every store opens its file through `db::open` (WAL, 5 s busy timeout,
  foreign keys, a held idle connection that keeps the WAL alive, and
  `auto_vacuum=INCREMENTAL` on a new file) or `db::open_with`, which also
  applies the file's versioned migration list once per process. A read-only
  probe uses `db::open_read_only`.
- A schema change appends a migration to the file's `Schema`; a shipped
  migration is never edited. A file whose `user_version` is newer than the
  build's list is refused, never written.
- Every store has a retention rule for closed and dead records (below), and a
  new store must add one.
- Nothing reads across files today. A future cross-file read uses `ATTACH`,
  never a second copy of the data.

## Bot working folders

A new bot without a chosen folder gets `bot-workspaces/<bot-id>` beside
`tuic.sqlite3`. Its absolute path is saved in the existing bot document; no table,
store or migration is added. Existing saved paths and the legacy home default
remain unchanged. The bot record commits only after its default folder is created.
These folders can contain user work: bot deletion and retention do not remove them.
The user removes their files when no longer needed.

## Files

| File | Owning modules | What it saves | Write rate | Size before 2026-11-21 |
|---|---|---|---|---|
| `tuic.sqlite3` | `stories/store*`, `workflows/store.rs`, `workflows/{activity_preset,reusable_operation,neutral_publication,trigger_bindings}.rs`, `workflows/neutral_api/drafts.rs`, `mcp_http/launch_transaction.rs`, `mcp_http/mcp_usage_rollup.rs`, `work_item_visits.rs`, `worktree_policy.rs`, `bots.rs`, `timeline/`, `secrets/vault_uses.rs` | Native plans and stories, workflow definitions, managed launch records, daily MCP usage | Per user action; MCP usage every 30 s | 2.8 MB across the 4 old files |
| `progress.sqlite3` | `progress/store.rs` | Progress journal entries, views, contextual replies | Every agent progress line | 61 MB |
| `automation_runs.sqlite3` | `automations/store*` | Automation run ledger, schedule cursors, notification deliveries | Every run transition | 24 MB |
| `workflow_runs.sqlite3` | `workflows/run/*` (schema: `db/workflow_runs.rs`) | Neutral workflow runs, events, effect resources, native batch and policy ledgers, trigger state | Every run event | 0.2 MB |
| `mail.sqlite3` | `mail_subscriptions.rs` | Durable peer-mail journal and subscriptions | Every peer message | 33 MB |
| `tunnel_audit.sqlite3` | `tunnels/audit.rs` | SSH tunnel lifecycle events | Every tunnel state change | 4 MB |
| `provider_cache.sqlite3` | `provider_gateway/l2_sqlite.rs` | zstd-compressed provider response bodies and validators (L2 of the gateway cache) | Write-behind batch every 2 s | new |

`tuic.sqlite3` holds one migration list, `db::TUIC_SCHEMA` in `db/tuic.rs`.
Each log file declares its own `Schema` beside its store.

`provider_cache.sqlite3` is not an append log: it is a disposable, high-volume
cache with constant churn and rows of up to 2 MiB, so it stays out of the
durable `tuic.sqlite3`. It is the one file whose `user_version` mismatch is
resolved by deleting the file (the content is refetchable) instead of refusing
it. It never stores `Authorization`, cookie or token headers, nor a URL that
carries a credential. Story 3131-92ad (2026-11-22).

### Retired files

No data was migrated (Boss, 2026-11-21). At startup `AppState::new` calls
`db::legacy::remove_retired_files`, which deletes these files with their
`-wal`, `-shm` and `-journal` companions, logs the list once, and creates
`tuic.sqlite3`:

- always: `stories.sqlite3`, `workflows.sqlite3`, `managed-launches.sqlite`,
  `mcp_usage.sqlite3`, `mail-subscriptions.db`, `tunnel_audit.db`, and every
  `*.legacy-workflows.bak` copy, and the unused `ai-sessions/` directory;
- only while `tuic.sqlite3` does not exist yet: `progress.sqlite3`,
  `automation_runs.sqlite3`, `workflow_runs.sqlite3` (same name, old layout).

### Files TUIC does not own

Excluded from these rules and never opened through `db::open`:

- agent session stores such as Claude's `sessions.db`, read by
  `agent_session.rs`;
- plugin data a plugin writes through `plugin_fs.rs` (any name it chooses);
- the mdkb index, owned by the mdkb daemon.

### Client-side stores

The WebView and the mobile PWA keep unsent composer text in browser storage.
This storage stays on the device that typed it; the backend never reads it.

| Store | Holds | Retention |
|---|---|---|
| IndexedDB `tuic-ai-chat-parked-drafts`, store `active` | The text, images and files a composer has not sent, per session (`src/stores/promptDraft.ts`) | 7 days from the last save; pruned when the database opens. Sending or clearing the composer deletes the entry. |
| IndexedDB `tuic-ai-chat-parked-drafts`, store `drafts` | A draft the user parked by hand, per session | None. The user unparks or discards it; Reset clears the store. |
| localStorage `tuic-mobile-dictation-partial:<session>` | The mobile terminal composer text, typed or dictated (`src/mobile/utils/dictationPartial.ts`) | 7 days from the last save; pruned on load. Sending or clearing deletes the key. |

## Tables and retention

"Read after close" says whether anything reads a record once it is closed.
Every table below has at least one production reader (audited 2026-11-21 by
`FROM`/`JOIN` sites outside tests), so no table or column was dropped. Two
pieces of unread code were removed instead: the tunnel audit time-range query
and the tunnel retention-on-connect.

### `tuic.sqlite3`

| Table | Saves | Read after close | Rule |
|---|---|---|---|
| `vault_uses` | Register of saved-key uses: time, key name, session, masked argv and directory. Never a value | Yes: last use in Settings > Vault | Delete 90 days after the use, in the daily cleanup |
| `bots` | Bot identity, harness run configuration, engagement scope, working folder (home when absent; migration `KEEP_LAST_FOLDER` gives a 2.1.6 bot the folder of its last start), notes path, pause flag, contract version and session-binding chain | Yes: direct read and `includeDeleted` list | Soft-delete; remove strictly more than 30 days after `deleted_ms` in the daily cleanup. Live records remain; deleting again does not restart the window. Active types are unique; deleted history does not reserve a type. |
| `bot_history`, `bot_read_cursors`, `bot_runtime` | Session-attributed ACP events, hidden automatic native-tool authority receipts (effective tool/action names, one per batch member in one transaction), rotation dividers, deduplicated interruption notices (captured on normal Quit or startup), unread cursor, saved launch and refusal/fault | Yes: bot history API; deleted history remains readable | Owned by `bots` with cascading foreign keys; expire with the bot strictly after its 30-day deleted-history window. Live bot history remains user data: no age or count limit deletes it, and the read path returns one page at a time instead (see the `bot_history` paging contract in `docs/api/http-api.md`). Measured growth: about 1.4 KB of database per entry (28 MB for 20,000 synthetic entries). |
| `plans`, `stories`, `story_notes` | Native plans, stories, notes | Yes: story UI and API | Keep (user data) |
| `story_transitions`, `archive_history` | Transition and archive provenance | Yes: `transition_history`, `archive_history` API | Keep |
| `story_ingest` | mdkb projection revisions and tombstones | Yes: ingest sweep | Keep (one row per story) |
| `workflow_story_proposals`, `workflow_plan_proposals`, `external_story_execution`, `external_story_transitions` | Native workflow proposals, external execution state and transition history | Yes: idempotency on retry | Keep |
| `activity_presets`, `reusable_operations`, `neutral_workflow_drafts`, `neutral_workflow_presentation`, `neutral_workflow_publications`, `neutral_trigger_bindings` | Workflow definitions | Yes | Keep (user data) |
| `launches` | Managed launch identity, digest and stage (`updated_ms`), including proof that an explicitly stopped workflow worker is gone | Yes: retry with the same `launch_id` | Delete `retention.launch_days` (30) after the last update once the ordinary launch is `created` or `blocked`, or the workflow worker report intake is sealed |
| `workflow_worker_reports` | First typed report for the managed worker launch key | Yes: replay the original message ID and payload | Cascades when retention removes its launch |
| `mcp_usage_daily` | Per-day MCP call counts | Yes: Settings > MCP > Usage (7 days) | Delete days older than `retention.mcp_usage_days` (90) |
| `timeline_events` | Bell history rows: agent completions, git, PR and plugin events (migration 5; `dedup_key` unique index, migration 6; system error acknowledgments, migration 7) | Yes: the bell timeline | Delete rows older than `retention.timeline_days` (30); no exception for closed terminals. Worker session-to-run bindings are projected from the managed launch journal and follow launch retention. |
| `telegram_last_sender` | Peer ID and name of the last agent that wrote to the phone | Yes: route of a phone message with no other recipient | One row, overwritten |
| `telegram_kept` | Phone messages that no agent read yet | Yes: delivery when an agent returns or registers, and again when its agent ended or TUICommander restarted before the agent read it | At most 100 waiting and 100 delivered unread rows; a row is deleted when the agent read or answered it, or when its chat left the allowlist |
| `work_item_visits` | Last visit of each issue or PR panel: comment count and time (migration 2) | Yes: the next visit's "N new" mark | Delete visits older than `retention.work_item_visit_days` (90); the next visit then marks nothing new |

### Logs

| File / table | Saves | Read after close | Rule |
|---|---|---|---|
| `neutral_github_sources` | Per GitHub resource: last snapshot, generation, current events, projects that admitted them, time it became unavailable | Yes: the next poll's change detection and new-binding baselines | Delete a row unavailable (`unavailable_since`) for more than 7 days with no unadmitted event for an enabled project and no waiting intent or running run referencing it (`prune_github_sources`, each poll). An issue that reopens later is seen as opened (new) |
| `progress` `entries` | Progress lines | Yes: Progress panel paging | Delete after `retention.progress_days` (30), except a `blocked` entry that is still the newest of its terminal (an open question) |
| `progress` `reply_context`, `progress_replies` | Question context and reply receipts | Only with their entry | Deleted with their entry |
| `progress` `pty_views`, `project_views` | Last-viewed markers | Yes: unread divider | Delete when not viewed within the window (project rows only once the project has no entries) |
| `automation_runs` `automation_runs`, `automation_deliveries` | Run snapshots and notification receipts | Yes: history and summary | Delete runs finished more than `retention.automation_run_days` (90) ago; open statuses (`reserved`, `prechecking`, `running`, `needs_you`) are never deleted; deliveries cascade |
| `automation_runs` `automation_cursors` | Last consumed occurrence per automation | Yes: prevents replaying a consumed schedule | Keep (one row per automation) |
| `workflow_runs` (all tables, including `native_worker_allocations` and `native_worker_merges`) | Neutral run events, event-linked mail intents, and native ledgers | Yes: run replay derives status from events | Keep: a run's closed state is derived, not stored, and the file is small. Run summaries are a cache of that state; their `quiescent` flag (ended, every dispatched effect settled or resolved) only lets startup skip runs with nothing to recover. Mail intents and escalation records share event retention; their settlement is dispatch bookkeeping, not a delivery receipt. Trigger mapping waits retain exact per-binding events until intent reservation or until their binding is disabled/removed; an enabled failing binding keeps its retry evidence. |
| `mail` `mail_events`, `mail_heads`, `mail_subscriptions`, `workflow_reads` | Peer mail per recipient, newest 1000 | Yes: subscription inbox | A recipient is dead when it received nothing for `retention.mail_days` (14) and none of its subscriptions has unacknowledged mail; its rows in these tables are deleted |
| `mail` `workflow_mail_receipts` | Workflow event key, exact initiating session, and SHA-256 of rendered content; no body | Yes: deduplication of durable workflow acceptance | Keep for the journal database lifetime. Neither the 1000-message cap nor inactive-recipient cleanup removes receipts. Receipt pruning would need a matching end to all retries for the associated intents. |
| `provider_cache` `l2_entries` | Provider response bodies, validators, TTL state | Yes: the L1-miss read path | Self-managed by `tuic_gateway::l2` (not the daily job): at start and every 5 min, delete rows unused for 7 days, then least recently used rows until the stored bytes fit 256 MiB; `incremental_vacuum` after; an account's rows are deleted on logout |
| `tunnel_audit` `tunnel_events` | Tunnel events | Yes: Tunnels panel (last 20) | Delete after `retention.tunnel_audit_days` (30) |

## Files in the data directory

Every file rule deletes through `db::retention::files::remove`, which refuses a
path that is not strictly inside the data directory (`config::config_dir()`),
also after resolving symlinks in its parents; a symlink is deleted, never its
target. Story 3106-327c (2026-11-21).

| Path | Saves | Rule |
|---|---|---|
| `instances/*` | Config directory of an isolated instance (`make agent-test`, `make test`, checks) | Delete when no process holds its `instance.lock` and its newest top-level change is older than `retention.instance_days` (3). The daily instance is the data directory itself, never a child of `instances/`. The instance's keychain entry is left alone |
| `agent-capabilities/<identity>.json` | Fixed capability set of a spawned agent | Delete when the identity is not live or suspended and the file is older than `retention.session_file_days` (30). Loading a record for a restored tab refreshes its age. A missing record grants no `operator`, so a deletion can only narrow access |
| `bg-wakes/<session>.json` | Background-runner wake status of a session | Same rule as `agent-capabilities/` |
| `captures/` | PTY `.tcap` captures and frame workload recordings | Delete after `retention.capture_days` (14) |
| `mcp-bridge/<sha256>/` | Installed bridge revisions agent configs point at | Keep the current revision (the copy of the bundled bridge, else the newest valid copy) and any revision touched within `retention.bridge_revision_days` (7); delete the rest. Each run touches `last-current` in the current revision, so a replaced revision is counted from when it stopped being current, not from its installation. A config root TUIC does not discover (a private `CLAUDE_CONFIG_DIR`) can still name a deleted revision; 0 days keeps every revision |
| `ai-sessions/` | Nothing: its writer was removed in a961a079f5 and nothing reads it | Deleted at startup by `db::legacy` |
| `design-mode/<repo hash>/` | Design-mode browser profile, one per repository (logins, cookies) | Kept: deleting it signs the user out of the pages they design against |
| `note-images/<note>/` | Images pasted into notes | Kept: user data, deleted with its note |

"Live" means a PTY session, a bound `TUIC_SESSION` identity or a capability set
held in memory, plus every entry of `suspended-sessions.json`. The startup run
skips `agent-capabilities/` and `bg-wakes/`, because restored tabs have not
respawned yet; the daily runs apply them. When `suspended-sessions.json`
cannot be read, those two rules are skipped.

## Cleanup job

`db::retention::start` runs at startup (desktop and headless boot, once the
`AppState` exists) and every 24 hours on a `db-retention` thread. It reads
`retention` from `config.json` each time, applies every database rule in its
own transaction, runs `PRAGMA incremental_vacuum` and a truncating WAL
checkpoint on a file it shrank, skips files that do not exist, then applies the
file rules above. It logs one line per store: `Cleanup removed N from <store>`.
A rule set to 0 days is disabled. Rules: `db/retention.rs`,
`db/retention/files.rs`, `db/retention/instances.rs`; tests:
`db/retention/tests.rs`, `db/retention/files_tests.rs`.

Workflow worker launch records can also retain an ACP transport discriminator and
its connection/generation/attachment identity. They use the existing `launches` and
`workflow_worker_reports` rows and the same retention rule, not a second store.
Only a sealed, confirmed shutdown sets the durable worker stop proof; an absent ACP
manager entry does not prove exit.

### Worktree Keep retention

`worktree_cleanup_keeps` in `tuic.sqlite3` is the only persisted Keep owner. Its key is repository plus checkout path; each row binds the checkout fingerprint, expiry and whether the user chose Keep. Human leases last 24 hours. Automatic refusal backoff lasts ten minutes and cannot shorten a human lease. Expired rows are removed on access and every profile-owner cleanup clock tick, including rows for closed repositories. A known changed fingerprint removes its old row; unreadable state keeps the lease until expiry.

### Native workflow binding provenance

`neutral_native_bindings` stores backend-created caller provenance and the
original capability ceiling, workspace identity and named checks in the existing
workflow run ledger. It has one row per run and a cascading run foreign key;
there is currently no run-retention policy, so completed and dead run rows and
their provenance remain stored. A run deletion cascades to its provenance. It is not a
client-writeable authorization document. Restore requires the same project and
current Agent registration; missing or revoked Agents remain unbound.

Worker fan-out allocation and integration intents live beside the neutral run
ledger. Owners are unique per run; each stopped worker attempt has at most one
merge intent. Receipts replace pending intents without append growth. Rows retain
the run's audit/recovery history and cascade when that run is deleted. Inspection
reports unresolved allocation intents and retained registered checkouts; a terminal
run alone is not permission to remove either checkout data or recovery evidence.

### Bot request receipts

`bot_requests` in `tuic.sqlite3` stores the request text, source object, bot and
execution state. It has a cascading bot foreign key and inherits the existing
bot lifetime: bot cleanup removes request rows with the deleted bot after the
normal 30-day history period. There is no separate snapshot or request-retention
job. The SQLite autoincrement sequence prevents reuse of an `R-n` receipt.

Direct-hand attempts live inside that row's `source_json.attempt`; there is no
new database, mail archive or retention job. Intended worker and attempt ids are
written before spawn. The ordered question/answer exchange retains only its explicit
text and attribution. There is no decision ledger, saved wake or reminder. Unknown
fields from the old ledger are ignored on load, without a migration. Hand state
is projected from dispatch and live evidence without writes; a missing worker
after restart remains visible with a reason until the request is closed. Updates merge into the
current receipt inside an immediate transaction so a fast question cannot be
overwritten by dispatch acknowledgement. Workflow attempt ownership remains in
the existing workflow ledger.


Bot-budget removal migrates existing bot documents without `dailyBudget`, clears only obsolete budget refusals, and drops the former cost-rollup table and columns. History and pause state stay intact.

### Optional bot questions

`bot_questions` lives in `tuic.sqlite3`. It stores the bound bot/session, question,
first answer, optional answer labels (at most eight), an optional `delivery` JSON object (the project, revision, plan and story of a delivery permission request), and mail-delivery state. The ticket ID is the normal-mail receipt
ID, so a retry does not file another answer. Answered rows expire after 30 days.
The bot foreign key cascades when retained bot cleanup deletes its owner.
Unanswered rows remain available while their bot is retained; the attention
projection limits delivered answers to the most recent 20. Bot settlement after a chat reply saves the answer, answer time and delivered state in one update, without sending mail or replacing a prior answer.

`telegram_questions` in the same database stores the question source, bot alias,
private chat/message IDs and displayed text. It routes bot-ticket and progress
answers after restart without a registered Telegram agent. The existing source
record still owns answer state. The five-second question sweep edits answered or
removed sources and removes their keyboards, then deletes the receipt immediately. Open receipts stay while their source question waits. A repeat sends a new alert, clears the older buttons and retains only the newest message ID. A quoted question footer lets a reply to an older notice answer the question or receive a closed notice without a history table. No credentials are stored.

Automation native bindings stay in the existing `automation_runs` record and
follow its existing retention policy; no additional scheduler or run database
is introduced.

Bot definitions retain optional `boundary` text inside the existing document JSON
(no new table or database). Old definitions deserialize with an empty boundary;
existing bot deletion/retention rules apply. Workspace crew and gate cards are
read-only projections over session state and the workflow ledger, not new stores.

### Hand-to receipts (2.1.6)

Hand-to receipts reuse `bot_requests.source_json` for source reference, repository,
branch, target, engagement note and native dispatch identity/error. Final dispatch
metadata and request state update in one transaction. Failure appends a Needs-you
history entry in that transaction. Existing request ownership and bot retention
apply; direct agent requests are owned by the Orchestrator.

### Remote Automation webhook credentials (2.1.6)

`automations/webhook.rs` owns `automation_webhooks` in shared `tuic.sqlite3`.
One row per explicitly enabled definition stores its generated HMAC secret and
last accepted positive sequence, not a delivery log. Conditional SQL advances
the sequence only after authentication, so concurrent copies cannot both pass.
Disable or definition deletion deletes the row. Enable/rotate issues a new secret
and resets the sequence; old signatures cannot become valid again. There are no
closed rows or replay-expiry windows. Payloads live only in the existing
Automation run snapshots and follow their existing history retention.

## Custom mods

`custom_mod_approvals` in `tuic.sqlite3` stores a mod’s approved hash, source (for the review diff) and approval time. Directory reconciliation removes the row when the file is deleted.

Bot history indexes cover retained event connection/sequence, connection/turn and session/turn lookups. Hand receipts index their source hand path. These indexes add no second history store and follow the existing bot-owned deletion retention.

Bot pause refusals and recorder faults are derived from the bot and `fault` on
read. The existing `refusal` column retains only the last launch error; admission
and definition edits no longer save another copy of derived refusal state.

`bot_runtime.launch_stale` marks definition edits that require a refreshed next-launch snapshot. The prior `launch_json` remains readable for pending-settings comparisons until a successful replacement snapshot commits.

### Factory merge authority

`neutral_native_bindings.provenance` in the shared run ledger retains an optional
`factory_merge_grant` (`repository` and the sole `pr.merge_pr` action). It belongs
to the original Owner/project/run binding. Old rows deserialize as no grant;
keyed start replay cannot add, replace or remove it. Existing run-ledger retention
applies. No extra store or credential persistence is introduced (3589-4185).

Automation run repair provenance (#3621-0bbe): `snapshot_json.cause_code` is an
optional structured enum assigned by dispatch or the status transition and
retained with the existing automation run snapshot. Old records deserialize
without it. This adds no table, database or retention policy; existing run
retention also removes the cause. IPC and HTTP return the same saved field.

### Coordinator roles on saved terminal tabs

`src/utils/savedTabs.ts` owns which tabs `savedTerminals` holds. Only a live tab or a
closed tab removes a record; a client that lost its session keeps the saved agent.
A record's `sessionId` names the PTY that its agent fields were read from. A client that
did not restore the tab sees only a shell while another client holds the resume offer, so
it clears the saved agent only after that agent ran in the same PTY. The client that did
restore the tab keeps the record until the resumed agent runs, or the resume check finds
nothing to resume; a check that fails is not
an answer. A dismissed offer is saved at once.
`nameIsCustom` and `nameFromSpawn` record who set the tab name, so that a restored tab
keeps a user or spawn name when the resumed agent sends its own title. The frontend sends
both to the new PTY with `set_session_name`, so a phone and a window reload show that name.

The existing `repositories.json` tab snapshots retain declared coordinator roles in
`savedTerminals[].orchestrator` (`name`, `project`), keyed by the tab's `tuicSession`.
Saved tabs also retain the existing managed parent link in `parentTuicSession`.
The adjacent `managedSessionState` field contains one report obligation with an
`open`, `reported`, `settled` or `blocked` status, its opening task, its recovery step and
`keep_open`. Its `spawned` mark says that another agent started it; it is also saved
for a tab without a parent, because the resume reads it. The status replaces separate reported and BLOCKED hold records. Saved and
suspended tabs share this backend-owned field set and the same capture/restore
owner. Snapshot saves replace client values; intent comparisons exclude these
backend fields. Startup seeds the field set before PTY maintenance. Legacy tabs
without it have an unknown obligation: TUIC neither reprompts nor idle-closes them
until an accepted new task or the child's own mail to its parent establishes state.
Startup restores parent links before mail routing starts, so a child
in another project still reaches its coordinator through managed ancestry.
Ordinary PTY restore and suspended resume use the same backend parent lookup.
Both IPC and HTTP restore set `TUIC_PARENT` after launch environment values and
bind the parent to the new PTY key, which automatic stopped-child reports use.
Frontend parent fields and child launch environment values cannot set that link.
The frontend reads the saved parent only to restore tab nesting and silencing.
Application quit marks PTY closure as `app_quit` and retains backend parent and
role, obligation, and hold metadata until the final tab snapshot is saved. An ordinary child close
removes its parent instead, so a later save cannot restore the closed link.
An old reader reaching EOF cannot retire a stable peer bound to a replacement PTY.
The backend supplies role metadata from registered roles on save. Registration
also updates an already saved tab, including role removal from a superseded
identity, because unchanged frontend snapshots send no save request. Both operations use the existing
saved coordinator role lock so an older snapshot cannot undo a new declaration. Frontend
intent comparisons exclude the metadata so its omission cannot cause a save conflict.
Startup restores the peer mailbox and role from these saved declarations, not from
names or agent activity. A tab without the metadata restores without a role. A plain
shell tab with no agent type restores no role unless it is suspended. Closing a
suspended tab also retires its in-memory role and mailbox when no live PTY owns it.
The record has the same lifetime as the saved tab: removing the tab removes the
only durable role record. No separate role file, table or retention clock is added.

Suspended managed tabs retain the backend parent, optional report obligation and `keep_open` policy in `suspended-sessions.json`. Resume restores these values for the same stable peer; client tab metadata does not supply them.

`workflow_reads` holds the single saved workflow read position per recipient for
ACP inbox recovery. A missing row starts at that recipient's present journal end.
Fresh workflow acceptance creates it before append, so a completion accepted before
watcher startup remains eligible. Reads advance it by the exact workflow message
IDs, never by a wake attempt. It is a separate table because older builds insert into
`mail_heads` by position. The mail cleanup deletes rows of recipients without a
`mail_heads` row.

### Bot model settings

`bots.document_json` also stores `modelSettings`, absent until the user makes a choice:
`defaults` (for each program `{auto, choice, before}`), `used` (the last model for each ego
vendor) and `sessionChoice` (a choice that ends with its session). It is not part of `BotInput`,
so a save of the form keeps it. It follows the retention of its bot.

### Bot delivery pins

The existing `bots.document_json` stores `deliveryLimits`, a map from canonical
registered project path to `{id, revision, publish?, review?}`; the optional fields are
absent while off. It has no separate table or database.
Only the workflow Owner actions change it; ordinary BotInput replacement and
session rotation preserve it. Bot deletion clears the map before the existing
30-day deleted-history retention applies.

### Automatic authority evidence

Native Auto permission decisions retain a hidden `automaticAuthority` entry in
`bot_history`, under the same bot foreign key and deleted-history retention.
The entry stays server-side and is retained by the simulation recorder from
the database, but creates no chat section or unread marker. It is not an Owner answer.
Workflow write-time grants retain `automatic_authority` in the exact effect's
existing run ledger; replay restores it and normal run retention removes it.
No separate database or retention job is added.
