# Git Worktrees

TUICommander uses Git worktrees to give each branch an isolated working directory. History and diffs support both SHA-1 and SHA-256 repositories. CI checks and pull request reviews use the full commit ID.

## What Are Worktrees?

Git worktrees let you check out multiple branches simultaneously, each in its own directory. Instead of stashing or committing before switching branches, each branch has its own complete copy of the files.

## How TUICommander Uses Them

When you click a non-main branch in the sidebar:

1. TUICommander creates a git worktree for that branch
2. A terminal opens in the worktree directory
3. You work independently without affecting other branches

Main branches (main, master, develop) use the original repository directory — no worktree is created.

When an agent creates a worktree without spawning a separate session, its tab
stays associated with that worktree during repository refreshes. This changes
sidebar placement while preserving the shell's working directory. An explicit
worktree declaration also survives restart when a saved agent tab is restored.
Removing the worktree also removes its saved placement declaration, so a recycled
checkout does not leave an agent pointed at the old directory.

Suspended tabs still own their checkout. Close or resume and move these tabs before
removing, archiving, or recycling that checkout. Cleanup names the suspended tab
and refuses even a forced removal; recycling skips it. A removed checkout also
loses its old Worktrees bell offer, so that offer cannot open the obsolete path.

Worktree removal uses the same checkout identity as the sidebar. A symbolic branch name remains addressable even when Git reports its target branch. Deleting that alias after removal preserves the target branch. If a branch was renamed externally, refresh the repository before removal; the directory name does not define its identity.

## Unrelated histories

A branch with no common ancestor with the default branch shows **Unrelated history** in compact and rich sidebar rows. The repository and its other branches still load normally. In compact rows, a dirty-file badge keeps its count and opens Changes, including when the only changes are untracked files. This is not a failed refresh or merged work. Keep the branch when removing its checkout. Branch deletion requires an archive at the current tip so the independent history remains recoverable.

## Worktree Storage Strategies

Configure where worktrees are stored (Settings → Git & GitHub → Worktree Defaults → Storage):

| Strategy | Location | Use case |
|----------|----------|----------|
| **Sibling** (default) | `{repo_parent}/{repo_name}__wt/` | Keeps worktrees near the repo |
| **App directory** | `~/Library/Application Support/tuicommander/worktrees/{repo_name}/` | Centralised storage |
| **Inside repo** | `{repo_path}/.worktrees/` | Self-contained, add to `.gitignore` |
| **Claude Code default** | `{repo_path}/.claude/worktrees/` | Compatible with Claude Code's native `EnterWorktree` |

Override per-repo in Settings → Repository → Worktree.

## Warm Linked Worktrees

`git worktree add` checks out the tracked files and nothing else, so every
ignored build directory is missing and the first build is a full one.
TUICommander asks git which directories the parent ignores and copies them into
the new worktree copy-on-write, at the same near-zero disk cost. It is
language-agnostic — `node_modules`, `target`, `.venv`, `dist`, `vendor` and
anything else your `.gitignore` covers, except `.tmp` and `.mdkb` directories —
and it copies **directories only**: an
ignored *file* such as `.env` stays where it is, because materialising a
credential into a new workspace is not a convenience.

A moved cargo target directory keeps its cache. A CMake one does not:
`CMakeCache.txt` records the directory it was configured in, so anything built
through CMake (whisper.cpp here) reconfigures and rebuilds in the new worktree.

Warming is best-effort. Git has already produced a complete worktree by the time
it runs, so a copy that fails costs build time and nothing else — creation still
succeeds and the response carries a warning naming the directory that stayed
cold. Measured on this repository: **~38 s for 30 GB across 80k files**
(`node_modules` 19.5 s, `src-tauri/target` 17.4 s, everything else under 0.3 s).
For desktop, HTTP, and MCP creation, wait until the workspace's warm status is
`done` or `failed` before installing dependencies or building. When creation
runs a configured setup script through HTTP or MCP, it finishes before the copy
starts. Desktop setup and warming can overlap.

Copy-on-write warming needs filesystem support (APFS, Btrfs, XFS with reflink…) and both
directories on the same volume. TUICommander never trusts the filesystem *name*
for this — it makes a real copy-on-write copy of one file and looks at whether it
worked, trying macOS `clonefile` and then a reflink copy. Where neither works,
creation still succeeds with one warning and a cold worktree.
Copied files and directories gain owner write permission in the new worktree,
even when ignored build evidence is read-only in the source. Symlinks are not
followed, and the source permissions and contents stay unchanged.

## Creating Worktrees

### From the `+` Button (with prompt)

Click `+` next to a repository name. A dialog opens where you can:
- Type a new branch name (creates branch + worktree)
- Select an existing branch from the list
- Choose a "Start from" base ref (default branch, or any local branch)
- Generate a random sci-fi name

### From the `+` Button (instant mode)

When "Prompt on create" is off (Settings → Git & GitHub → Worktree Defaults), clicking `+` instantly creates a linked worktree with an auto-generated name based on the default branch.

The default branch is the main checkout's explicitly configured base when it
resolves to a commit. Otherwise, TUICommander uses local `main`, then local
`master`, then the remote HEAD branch, then the main checkout's attached branch. This also supports repositories with no remote and
a non-standard base branch. Linked worktrees do not supply the fallback branch.

### From Branch Right-Click (quick-clone)

Right-click any non-main branch without a worktree → **Create Worktree**. This creates a new branch named `{source}--{random-name}` based on the selected branch, with a worktree directory.

Every creation path uses the same linked-worktree implementation. The parent’s
tracked and untracked changes stay in the parent; only Git-ignored directories
are considered for warming.

## Worktree Settings

Global defaults apply to all repos. Per-repo overrides take precedence when set.

### Global Defaults (Settings → Git & GitHub → Worktree Defaults)

| Setting | Options | Default |
|---------|---------|---------|
| **Storage** | Sibling / App directory / Inside repo / Claude Code default | Sibling |
| **Prompt on create** | On / Off | On |
| **Delete branch on remove** | On / Off | On |
| **Auto-archive merged** | On / Off | Off — archives a clean merged worktree, then deletes its branch (the tip stays recoverable under `refs/archive/`); a locked or dirty one stays and its row says why |
| **Archived worktree retention (days)** | 0 (Off) or a positive number of days | Off |
| **Orphan cleanup** | Ask before removing / Auto-remove / Keep | Ask |
| **Safe orphan countdown** (Expert Mode) | 5 / 10 / 20 / 30 seconds | 10 seconds |
| **PR merge strategy** | Merge / Squash / Rebase | Merge |
| **After merge** | Archive / Delete / Ask | Archive |

Automatic archive runs after the repository lifecycle refresh. It inspects each linked
checkout with fresh backend proof, including PR-only merges that local ancestry does
not report as merged. Missing, failed, stale or unsafe proof keeps the checkout.
Dirty or untracked files, submodule hazards, open sessions and locks still block
automatic cleanup; the backend checks again before it acts, without force.

Each inspection records the exact workspace, branch tip, integration base, proof
source and time, separately from a cleanup decision. The decision is one of
merged (eligible), uncertain, unmerged or safety-blocked. Proof older than 60
seconds, or without a named tip, base and source, is uncertain and never eligible.
The archive call carries the inspected checkout fingerprint, so changed work is
refused. A failed archive is retried once, after a new inspection that must show
the same tip and still be eligible. A recreated workspace is inspected again and
never skipped because an earlier one with the same id was archived.

A detached HEAD does not mean that a branch was deleted. Cleanup excludes a
checkout when a non-default local branch still points at its HEAD. Cleanup also
ignores checkouts under temporary roots: the OS temporary directory, `TMPDIR`,
`TMP`, `TEMP`, `~/Gits/.tmp`, and (on Unix) `/tmp`, `/private/tmp`,
`/var/folders` and `/private/var/folders`. Both registered and resolved paths are
checked, including missing paths below symlinked directories. These checkouts
are never offered for orphan removal or removed by orphan cleanup, even after
a previous review. They remain visible as read-only detached rows in the sidebar;
visibility does not grant cleanup permission. Outside temporary roots, a missing
checkout directory remains eligible for registration cleanup. Detached checkouts
without that branch protection retain the dirty-file, operation and live-session
checks. Clean, reachable checkouts without live sessions are removed silently;
other candidates require review in Ask mode. Choosing **Keep** snoozes the review
for 24 hours in the same app or browser profile, including after restart. A
changed checkout fingerprint can trigger an earlier review. If the checkout
becomes safe for automatic cleanup, the snooze does not block it. An agent can answer an open review through MCP
`repo action=orphan_cleanup_answer path=<repo> decision=remove|keep`; the backend
checks removal again. **Keep** applies to all checkouts in the review or none of them. If a checkout moved or was replaced, refresh the repository and review the current checkouts again. A confirmed dirty checkout is removed only when its reviewed fingerprint still matches. The fingerprint includes collapsed ignored path names, but does not detect edits within an already-dirty file or new entries inside an already-ignored directory. The final check and Git removal are not atomic. Dirty orphan removal is available only through the desktop confirmation path. A failed removal shows its error and is not offered again until the fingerprint changes or the app restarts. If no Git reference protects the detached HEAD commit, the review explains why removal is blocked and asks you to create a branch or tag for that commit before retrying. It still reports local changes: a ref protects the commit, not uncommitted changes. Save those separately before removing the checkout.

If an orphan Keep fails, the status line shows the error. Refresh the
repository to review the current checkouts and try again.

The scan runs during repository refresh, not on a dedicated orphan timer. It
runs at startup and after repository operations or `repo-changed` events. Event
refreshes are debounced for 500 ms (1000 ms if already refreshing), with automatic
starts at least five seconds apart per repository; explicit UI operations can
refresh sooner. Opening Worktree Manager also scans the displayed repositories
and rescans when their revision changes.

### Per-Repository Overrides (Settings → Repository → Worktree)

Each setting can use the global default or be overridden for a specific repository.

## Merge & Archive

Right-click a worktree branch → **Merge & Archive** to:

1. Merge the branch into the main branch
2. Handle the worktree based on the "After merge" setting:
   - **Archive**: Moves the worktree directory to `__archived/` — the whole directory, uncommitted changes included. Its Git checkout, HEAD, reflog, and initialized submodules remain usable; it is hidden from the sidebar. A locked worktree, or one with a rebase, merge, cherry-pick, revert or bisect in progress, is left untouched.
   - **Delete**: Removes the worktree and branch entirely. Anything not committed is gone
   - **Ask**: Merge succeeds, then you choose what to do

If the branch has an open pull request, TUICommander asks GitHub to merge the reviewed head. If that merge fails, TUICommander keeps the worktree and does not retry with local Git.

A local merge uses `--no-edit` for a clean fast-forward or merge commit. If conflicts are detected, TUICommander attempts `git merge --abort` and leaves the worktree intact. If that abort fails, the error message tells you the repository may still be conflicted and includes the manual abort command. For this explicit UI request, TUICommander allows a merge commit when histories diverge: it passes `--no-ff` when `merge.ff` is false, otherwise `--ff`. This policy overrides fast-forward flags in `branch.<name>.mergeOptions`; Git still interprets the other options, including commit messages. TUICommander does not parse those options.

### Uncommitted work in the worktree

The **Archive workspace** dialog lets you expand each failed check to review uncommitted files, commits outside the integration refs, and open sessions. Expand a file for a read-only inline diff, or a commit for its changed files and diffs. **Open in Git panel** closes the dialog and selects that workspace; **Go to tab** focuses an available session. Lists show up to 50 files and 20 commits, with an explicit remainder. Passing and unavailable checks stay plain rows. Archive/Delete decisions and their backend recheck are unchanged.

Before manual removal, the confirmation distinguishes a branch with no commits of its own from one whose commits were merged. It names live terminal sessions and counts uncommitted and untracked files. Confirming still allows removal; review the warnings before proceeding. Automatic PR-close deletion keeps a worktree with live sessions or local changes and logs why it was skipped.

Both **Archive** and **Delete** remove the worktree, so one-click cleanup asks before merging when the worktree is not known to be clean or has a live terminal session. The confirmation names the sessions and what happens to the files: archived files travel to `__archived/`, deleted files do not come back. If the check itself cannot run, cleanup stops. Post-merge cleanup uses the same review before moving or deleting the checkout.

A branch can be integrated even when its original commits are absent from
main: squash merges and rebased copies change commit IDs. TUICommander checks
patches, the result of a virtual merge, and revised copies with matching
subjects. MCP exposes the reason with `repo branch_integration` or
`repo branch_integrations`. A branch that only follows its base is `in_sync`,
not integrated: its query returns `integrated: false` and no merge proof. A content-based result still needs a recovery ref
at `refs/archive/<branch>` pointing to the current tip before safe branch
deletion; incomplete or uncertain changes remain protected. If a branch reflog
is empty or absent, its origin is unknown. The repository still loads, but that
branch has no merge proof and safe branch deletion is refused.

The automatic sweep never asks. It archives only a branch whose own commits are merged, when the worktree is clean and has no live sessions. An empty start commit is not proof of a merge: a fresh agent worktree stays available even before its session starts. Content comparisons require changes from the branch point; actual ancestry or a verified merged PR can still prove integration. The sweep keeps other worktrees and names the reason in the status line. If an automatic archive attempt still fails after retrying, the Merged badge's tooltip shows why. This is not a manual Keep: the temporary reason expires and is not saved across backend restarts.

Removing a worktree without force also refuses uncommitted changes when the
branch will be kept, including changes inside submodules. It stops if a Git operation is in progress. If an archive
script adds a commit after the removal check, the worktree can be removed, but
the branch stays and the result warns that the branch changed.
The confirmation lists submodule commits absent from remote-tracking branches.
A worktree clones each submodule from the main checkout, so a commit on any
branch or remote-tracking branch of that submodule in the main checkout is not listed.
A changed checkout status, HEAD, or submodule ref after force confirmation stops removal
for a fresh review. The status check tracks which paths are dirty, not further
edits to a path that was already dirty. Initialized submodule refs, stash entries,
and reflog-only commits are preserved in the main checkout's module repository
before removal. If the main checkout's copy of a
submodule is uninitialized or points at the wrong Git repository, removal stops
and leaves the worktree available for recovery. If the checkout directory is already missing, the confirmation identifies the stale Git registration and needs no fabricated dirty-file fingerprint. Cleanup skips the archive script because its working directory is gone. A lock requires a separate override. TUICommander preserves registered submodule refs before pruning, including modules whose configured names differ from their checkout paths. Each destination must have one valid path in its owning main module's `.gitmodules`; missing or malformed mappings stop cleanup and retain the registration.

If Git has already removed the registration but left a directory behind, cleanup
still cancels any pending build-input warming before reporting a directory error.

Deinitialized submodules with retained Git history also block removal, even when
their Git module name differs from the checkout path or they are nested.

When using **Ask** mode, the cleanup dialog detects uncommitted changes and auto-stashes them during the branch switch. An "Unstash after switch" checkbox lets you restore changes on the target branch. That stash covers the **base repository**; the warning under the worktree step is about the branch's own directory, which is a different place.

### Archive Script

A per-repo lifecycle hook that runs **before** a worktree is archived or deleted. Configure it in Settings → Repository → Scripts tab, or via `.tuic.json` (`archive_script` field).

- The script runs in the worktree directory that is about to be removed
- If the script exits with a non-zero code, the archive/delete operation is **blocked** and an error is shown
- Use cases: backing up local data, cleaning up resources, notifying external systems
- The script is invoked via the platform shell (`sh -c` on macOS/Linux, `cmd /C` on Windows)

## Moving Terminals Between Worktrees

Right-click a terminal tab → **Move to Worktree** to move it to a different worktree. The terminal will `cd` into the target worktree path, and the tab automatically reassigns to the new branch in the sidebar.

Also available via **Command Palette** — type "move to worktree" to see available targets for the active terminal.

## Removing Worktrees

If another tool removes a worktree or deletes its directory, the sidebar refreshes automatically. A missing directory can still have a Git registration. Check worktree diagnostics before you remove that registration.

- **Sidebar `×` button** on a non-main branch — Removes worktree and branch entry
- **Right-click → Delete Worktree** — Context menu option
- Both prompt for confirmation

The **Archive workspace?** dialog lists three safety checks: uncommitted files,
commits absent from the named base branch, and open terminals or agents. Each check
has a green pass or red fail mark. Failed checks show counts and explain what
Delete would lose or interrupt. Unknown state never counts as a pass.

**Cancel**, **Delete**, and **Archive** remain visible. **Archive** moves the whole
checkout into the archive pool and keeps its local branch and uncommitted changes.
It does not merge unmerged commits. **Delete** removes the checkout and local branch;
it requires a clean and integrated checkout with no unpushed submodule commits.
Open terminals or agents trigger a warning, not a block. After you confirm,
TUICommander closes only the reviewed sessions it can identify in that window.
The backend rechecks before deleting and refuses if any session is still open.
Suspended tabs still block Delete. The commit check
passes when the commits are contained in the default integration refs (merge or
fast-forward), or when a squash or rebase merge put their changes there with a
content proof that branch deletion accepts. In the second case the check reads
"All changes are in … (squash merge)" and Delete states that the original commits
are not kept.

When the commits are not proven integrated (for example a squash merge with review
edits, a GitLab or Gitea merge, or a moved main), Delete stays off and the middle
button becomes **Remove, keep branch**. It removes only the checkout folder: the
local branch, its commits and any `refs/archive/` recovery ref stay, so nothing is
lost. It needs no uncommitted changes (tracked or untracked), no open terminal,
agent or suspended tab, and no unpushed submodule commits. The backend checks
these again before it removes the folder. Branch deletion still needs integration
proof (merge, patch equivalence, squash proof or a merged PR).
Enter selects Archive; Escape cancels. Explicit keep-branch removal and missing
checkout registration cleanup retain their separate removal confirmations.

Cancelling or failing the initial confirmation keeps the workspace and its terminals. You can retry removal; duplicate requests for the same workspace remain serialized.

Removing a worktree:
1. Closes all terminals associated with that branch
2. Checks checkout and submodule state, restores owner write permission inside the worktree and owner search permission on directories before traversing them, then runs `git worktree remove` to clean up; a clean populated submodule needs one `--force` after a fresh safety check. If permission repair fails, the checkout stays registered and the error names its path. If Git unregisters the checkout but leaves files behind, TUICommander finishes removing that known checkout before it can delete the branch. If that cleanup fails, the error names the remaining directory.
3. Removes the branch entry from the sidebar
4. If branch deletion was requested, checks for unmerged commits before removing the worktree. An unmerged branch blocks a normal removal. A confirmed dirty-file removal can remove the checkout, but keeps an unmerged branch and reports a warning. Merge it first, or turn off **Delete branch on remove** to keep the branch.
5. If Git rejects branch deletion after removal despite the preflight check, shows a status message that the worktree was removed and the branch was kept.

Immediately before removal, TUICommander refreshes the backend lifecycle verdict
for the exact workspace id. Dirty files require an explicit destructive
confirmation; `Unknown` blocks removal. Commits live in the parent object store,
and a clean worktree with unmerged commits is marked `Unmerged` in the sidebar.
The proof also accepts a tip contained in the main checkout's current branch,
or a merged GitHub PR whose verified head contains the local tip after a squash.
An open or closed unmerged PR, or a PR head behind the local tip, is insufficient.
Turning off **Delete branch on remove** keeps the branch without needing merge
proof, while the clean-checkout and lock checks still apply.

For a local branch that has no worktree, agents can use MCP
`repo action=branch_delete` with the repository path and branch name. It
deletes only the local ref after proving its commits are in the checked-out
integration branch, including equivalent patches from a squash merge. A
checked-out, current, default, unmerged, or changed branch is kept; no remote
branch is deleted.

## Worktree Manager Panel

Open the Worktree Manager with `Cmd+Shift+W` (or via the Command Palette → "Worktree Manager"). It shows a unified view of all worktrees across your repositories.

### What It Shows

Each worktree row displays:
- **Branch name** and **repository badge**
- **Lifecycle badges** — dirty working-tree state and whether the worktree is `Merged` or `Unknown`, from the same progressive refresh used by the sidebar
- **Dirty status** — file additions/deletions, or "clean"
- **PR state** — open (with PR number), merged, or closed
- **Last commit timestamp** — relative time since last activity
- **Main badge** — marks the main branch (actions disabled)

Eligible orphan worktrees outside temporary roots (detached HEAD or deleted branch) appear at the bottom with a warning badge and a **Prune** button. Prune refuses a Git operation in progress and keeps detached commits that have no durable branch, tag, or other ref. Create a ref for that commit before retrying if you want to keep the commit and remove the checkout.

### Filtering

- **Repo pills** — Click a repository name to filter by repo (appears when you have multiple repos)
- **Text search** — Type in the search field to filter branches by name
- Filters compose: selecting a repo and typing text shows only matching branches in that repo

### Single-Row Actions

Each worktree row has action buttons (visible on the right):
- **`>_`** — Open a terminal in the worktree directory
- **`✔`** — Merge the branch into main and archive (disabled for main branches)
- **`✕`** — Delete the worktree and branch (disabled for main branches)

### Batch Operations

Select multiple worktrees using the checkboxes (shown when more than one selectable worktree exists). A batch bar appears with:
- **Merge & Archive (N)** — Merges and archives all selected branches
- **Delete (N)** — Deletes all selected worktrees

Use the **Select All** checkbox in the toolbar to toggle all non-main worktrees.

### Archived worktrees

**Show archived worktrees** lists every checkout under `__archived/` for the
repositories in view, with its size, branch and `git status` lines. Ignored files
show as `!!` lines. Ignored files that are not build output (for example
`.env.local` or a local database) are also named on their own line, because the
removal deletes them. Ignored paths that are unmodified copy-on-write clones are
named on a separate line: they share every block with their source and hold no
data of their own. Ignored paths that are byte for byte the same paths in the
main checkout are named on a third line. A checkout that must stay
shows its reason: uncommitted changes, a lock, an open terminal or agent, hidden
index flags, or a detached commit on no ref. **Remove archived worktrees (N)** asks
one confirmation with the total size, then removes the other checkouts without
force. Branches, their commits and archive refs are kept; ignored files go with the
folder. The result lists each path Git refused and why. The same action is
available as `GET /worktrees/archived`, `POST /worktrees/archived/remove` and MCP
`repo action=archived_list|archived_remove`.

New worktrees share existing `stories`, `plans`, and `ideas` directories through symlinks only when the main checkout already ignores each store. TUICommander adds a root-anchored, symlink-compatible Git exclude when needed, so directory-only ignore patterns do not produce a dirty badge. An unignored store is not linked and produces a creation warning; its files remain visible to Git in the main checkout. Existing worktrees are not changed.

## MCP Worktree Creation (AI Agents)

AI agents connected via MCP can create worktrees using `repo action=worktree_create`.

Because nothing enforces how an agent treats a workspace, the response also
carries instructions stating that tracked changes were not carried over,
identifying warmed build directories, and explaining that refs and objects are
shared with the parent.

When TUICommander receives a worktree creation event while the active terminal is running an agent, the confirmation offers **Open Worktree**. Accepting selects an existing terminal in the new worktree or creates one when needed. The running agent stays in its original terminal, branch, and working directory; TUICommander does not relabel or interrupt it.

### Claude Code — Agent Bridge

Claude Code cannot change its working directory mid-session. When CC creates a worktree via MCP, the response includes a `cc_agent_hint` field with:

- `worktree_path` — Absolute path to the worktree directory
- `suggested_prompt` — Instructions for spawning a subagent that works in the worktree using absolute paths

CC should spawn a subagent (Agent tool) with the suggested prompt. The subagent uses Read, Edit, Glob, Grep with absolute file paths and `cd <path> && ...` for shell commands.

### Other MCP Clients

Non-Claude Code MCP clients receive the standard `{worktree_path, branch}` response without the `cc_agent_hint` field. These clients can change into the worktree directory directly.

## External Worktree Detection

TUICommander monitors `.git/worktrees/` for changes. Worktrees created outside the app (via CLI or other tools) are detected and appear in the sidebar after the next refresh.
If a session starts in a new sibling worktree before that refresh, TUICommander refreshes its registered repository and places the tab under the new worktree.

## Branch Switching

Switching branches in TUICommander does not change the working directory of existing terminals. Each branch's terminals stay in their worktree path.

If a branch changes inside an existing linked worktree, its terminal sessions remain open and the sidebar updates their workspace to the new branch. Removing or recycling a worktree closes only terminals whose current working directory is inside that checkout. A repo-root terminal is never closed merely because a stale sidebar row lists it. Creating or declaring a worktree does not move the caller's tab unless its working directory is in that checkout. Reload and saved-tab restore also use the terminal's working directory, not an old worktree declaration. If a saved tab belongs to another workspace, restoring it does not activate it in the selected workspace or retain it in that workspace's pane layout. The selected workspace shows its own tabs or its normal empty state.

When you switch branches:
- Previous branch's terminals are hidden (but remain alive)
- New branch's terminals are shown
- If the new branch has no terminals, a fresh one is created

Force-deleting a branch preserves its tip at `refs/archive/<branch>`. It refuses a branch checked out in any worktree and never replaces a different existing archive: a reused branch name is archived as `refs/archive/<branch>-<sha7>`.

Worktree names that sanitize to an existing checkout name produce an error when they target a different branch. TUICommander keeps that checkout and its uncommitted files.

Automatic sidebar refreshes are spaced at least five seconds apart for each repository. Changes during that window are collected into one refresh at its end, so the final update is retained. Badges can lag by five seconds plus the time needed to read Git state.

Explicit repository additions, branch checkouts and merge cleanup refresh the affected repository immediately, while still waiting for any active refresh to finish.

### Reuse of finished worktrees

A safe removal keeps a clean, integrated checkout in the archive area for reuse.
A later worktree creation can reuse it under the new branch name without copying
ignored build artifacts. Freshly created worktrees stay reserved even before a session
starts. Dirty, unmerged, locked, and live worktrees are not reused. Proven copied
files that Git still lists as untracked permit safe cleanup but prevent reuse;
the new allocation must not inherit the old copy receipt.

The remove confirmation says so: for such a checkout it reads "Archive workspace?"
with an Archive button and states that the local branch is kept. The archived
checkout still holds the branch.

### Detached checkouts

A checkout without a branch remains visible in the sidebar. Its row shows the directory name, short commit SHA and **detached**. The row is informational: it cannot select a branch or run branch actions. A repository header shows the detached count even when its rows are folded. Checkouts in TUIC’s configured recycling pool stay out of the active inventory. Checkouts archived by TUIC outside that pool also stay hidden, including after you change the storage setting. An unrelated folder named `__archived` does not hide worktrees.

### Worktree discovery diagnostics

Missing or moved registrations appear as one compact row each: a warning icon, the worktree name and a short label (`link broken` or `folder missing`). The full path and guidance are in the tooltip. A `link broken` row (the folder exists but its `.git` pointer is dead) has a **Repair** button that runs `git worktree repair <path>` from the main checkout. A `folder missing` row has a **Prune** button; it asks for a second click to confirm, drops only the registration and never deletes files. A failed action shows its error under the row. Discovery never prunes automatically.

If `git worktree add --force` puts a branch in several checkouts, the lexicographically smallest path keeps the existing branch workspace. Other checkouts appear as read-only diagnostics. Use a distinct branch when you need an independent selectable workspace. Bisect and rebase keep the original branch identity when Git records it.

Unavailable detached registrations are excluded from automatic orphan cleanup in both Ask and On modes, including the Ask countdown. They remain repair diagnostics until restored or explicitly removed. Safe-only removal rechecks availability, so a directory moved after assessment cannot be pruned automatically. Explicit user-confirmed removal remains available.

Bare repository metadata does not appear as a missing checkout. Linked checkouts from a bare repository remain available; deleted or broken linked checkouts still show repair guidance.

## Archived worktree retention

Set **Archived worktree retention (days)** in Settings → Git & GitHub → Worktree Defaults, or override it in the repository Worktree page. `0` is **Off** and is the global default. An empty repository field inherits the global setting (or `.tuic.json` value). The stored field is `archive_retention_days`.

Cleanup runs on the backend cleanup clock, even if automatic archive is off. A UI refresh does not start it. At N × 86400 elapsed seconds, a recorded archive becomes eligible. The archive operation writes Unix seconds, checkout path, branch and tip to `tuic-archive.json` in the checkout’s Git administration directory. Later writes and directory modification times do not reset this age. Existing archives without a valid record are kept, not assigned a guessed date.

Only registered, completed checkouts immediately inside `__archived/`, at their recorded path, can be deleted. Active checkouts outside this folder are never retention candidates. Locked archives, live sessions, changed tips, missing commit recovery refs, index flags that can hide local edits (`skip-worktree` or `assume-unchanged`), and failed Git safety checks are kept. Ignored build output does not keep an archive: it is regenerable and goes with the folder. Build output is every ignored path under a directory named `target`, `node_modules`, `dist`, `build` or `.tmp`, at any depth. An ignored file that is still an unmodified copy-on-write clone does not keep an archive either: worktree warming clones ignored directories (for example `.mdkb`), and an unchanged clone shares every block with its source, so the removal loses no data. TUICommander asks the filesystem, not a record: on macOS (APFS) the file must report zero private bytes, on Linux every extent must be marked shared. A clone changed in the archive, a compressed file, or any file on a filesystem that cannot answer counts as holding its own data. Such a file gets a second check: it does not keep the archive when the main checkout (the checkout that owns the Git common directory) holds a regular file at the same path with the same size and the same content. TUICommander compares the size first and reads the content only when the sizes match. A file that differs, a file the main checkout does not hold, a link in the main checkout, and every such file of a bare repository count as unique data. Any ignored file with unique data (for example `.env.local`, a local database or local configuration that differs from the main checkout) keeps the archive, and the status line names the first such path found. The check reads plain files first and stops at the first file that holds unique data. Measured 2026-11-29 on three warmed worktrees of this repository (51 or 52 ignored paths outside build output): 9 to 27 ms for all paths, against 124 to 555 ms for the `git status` call that lists them; a 1.5 GB directory of plain copies identical to the main checkout took 0.24 to 0.55 s with the files in the page cache. Links to the shared `stories`, `plans` and `ideas` stores do not count. Use **Remove archived worktrees** in the Worktree Manager to review and remove such an archive yourself. A branch-tip archive ref does not recover uncommitted files: dirty archives are kept because Archive does not create a dirty-file recovery snapshot. Submodules can also cause Git to refuse removal. Cleanup does not force deletion and does not run the archive script again.

The status line names deleted archives and retained archives with their reasons. Removal also removes the corresponding Git worktree registration. `refs/archive/<branch>` (or its collision-safe SHA suffix) stays, so committed work remains recoverable with Git. If a parent archive ref blocks a nested branch name, a deterministic flat `refs/tuic-archive/<sha256>` fallback preserves that branch and tip instead. Retention never deletes local branches or archive refs.

### Native workflow integration trials

The WF07 backend trial is disabled by default for each repository. Enable it only in an isolated trial clone until repository-specific parity approval. Integration and cleanup are separate: a merged story can retain proof debt or a workspace that needs attention. Cleanup keeps unknown or dirty work, checks successor/process ownership, and archives the exact branch tip before TUIC removes a clean workspace. This backend action does not add a sidebar click action. See [Native integration](../backend/workflows.md#opt-in-native-integration-wf07).

### Explicit bases in automation

For MCP `repo action=worktree_create`, set `base_ref` to a commit, branch or tag.
Pass `branch` with a short name for the task (for example `fix/<topic>`); without it, TUIC generates a random adjective-character name.
Check the returned `base_commit` before using the checkout as test evidence.
An invalid base fails without creating a branch or checkout. If the requested
branch already exists at a different commit, choose another branch name; TUIC
will not ignore the base or reset existing work.

### Shared Keep and cleanup clock

Keep is shared by every view connected to the same host and survives a restart. It holds the inspected checkout for 24 hours, unless its known fingerprint changes or you use **Reset Keep**. A Keep from PR cleanup also stops automatic merged-worktree archiving. If a worktree operation is already in progress, retry Keep or Reset Keep after it finishes. If the checkout moved, refresh before trying again. A client refresh does not start archive work. Desktop and headless hosts check watched repositories every minute; refused checkouts wait ten minutes before another inspection. Existing allocation-age, live-session, dirty-file and merge-proof checks still apply. Automatic archive also respects live terminal and agent sessions opened in the checkout by a standby host.
