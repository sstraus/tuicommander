# GitHub Integration

TUICommander monitors your GitHub PRs and CI status automatically.

PR creation, issue creation, and review submission use the repository's selected account over HTTP, including GitHub Enterprise. These writes do not require an installed `gh` executable.

## Authentication

TUICommander needs a GitHub token to access PRs and CI status. You have two options:

### Option 1: OAuth Login (Recommended)

1. Open **Settings > Git & GitHub**
2. Click **"Login with GitHub"**
3. A code appears — it's auto-copied to your clipboard
4. Your browser opens GitHub's authorization page
5. Paste the code and authorize
6. Done — the token is stored securely in your OS keyring

Settings shows the requested scopes before login, using the same scope list as the login request. This method automatically requests the correct scopes (`repo` and `project`) and works with private repositories and organization repos.

### Option 2: Environment variable

Set `GH_TOKEN` or `GITHUB_TOKEN` before you start TUICommander. A macOS app started from the Dock or Finder does not see variables from your shell profile, so OAuth login is the practical choice there.

### Option 3: gh CLI login (on by default)

When `gh` is installed and logged in to github.com, TUICommander uses its login by default. The **GitHub Authentication** card shows a **Use gh CLI login** toggle (on by default) to turn it off. When `gh` is missing or not logged in, the card says so instead of showing the toggle.

With the toggle on, TUICommander runs `gh auth token --hostname github.com` (no shell, 5-second limit) and keeps the result in memory. It reads gh again on **Refresh status** and after GitHub rejects the token. Use it when an organization restricts OAuth app access: repositories that the TUICommander OAuth token cannot see stay visible through the gh login. When gh fails, hangs or prints nothing, TUICommander uses the next token source and the card says why. The token is never logged or shown; the account card shows **gh CLI login** as the source.


OAuth credentials show **Logout**. It removes the stored OAuth token and falls back to an environment token, if present. Environment credentials show **Switch to OAuth** and **Disconnect**. Disconnect stops using the default account until you log in again or restart the app; it does not remove your environment variables.

### Token Priority

When multiple sources are available, TUICommander uses this priority:

1. `GH_TOKEN` environment variable
2. `GITHUB_TOKEN` environment variable
3. gh CLI login (only when **Use gh CLI login** is on)
4. OAuth token (from Settings login)

## Multiple Accounts (github.com + GitHub Enterprise)

TUICommander is account-centric: you can monitor repos across **several GitHub accounts at once** — additional github.com logins and GitHub Enterprise Server (GHE) instances — and bind each repo to the account that should monitor it. If you only use one github.com account, nothing changes; skip this section.

### Adding accounts

Open **Settings > Git & GitHub > Additional GitHub Accounts**. The account you logged in with above is your default.

- **Another github.com account** — click **"Add another github.com account"** and complete the device flow (same as the primary login).
- **GitHub Enterprise Server** — under **"Add Enterprise account"**, enter the host (e.g. `github.mycompany.com`) and a **Personal Access Token** with `repo` scope, then click **Add account**. The PAT is validated against your GHE server and stored in the OS keyring. (GHE uses a PAT because there is no per-host OAuth App.)

Each account shows its login, avatar, and a source badge. Remove an account to delete its token, its repo bindings, and its cached state.

### Binding repos to accounts

Open **Settings > Git & GitHub > Repository Bindings**. Each workspace repo shows how it resolves:

- **Bound** — the repo is monitored by the shown account. Click **Unbind** to detach it.
- **Needs binding** — the repo matches more than one account or GitHub remote. TUICommander does **not** guess `origin`; pick the right account/remote from the chooser to bind it.
- **Needs account** — a github.com repo with no account configured yet; add one first.

A repo with exactly one matching account/remote resolves automatically without a saved binding. Repository Bindings stays hidden in this single-account setup. A fork and an upstream repository on the same account still require a remote choice because they have different PRs and issues. Worktrees share their main checkout's binding.

### How multiple accounts behave

- Each account polls independently with its own rate-limit budget and circuit breaker, so a rate limit or auth failure on one account never stalls the others.
- **Limitation:** CI Auto-Heal (which shells out to `gh`) is disabled for GHE-bound repos and shows a clear message. PRs, CI status, issues, merge, and approve all work against bound GHE repos.

## Requirements

- GitHub authentication (see above)
- Repository with a GitHub remote

## PR Monitoring

After GitHub grants Event Streams preview access, enable **GitHub PR event streams**
in **Settings → Application → All settings (Expert)**. It is off by default.
When enabled, visible GitHub.com repositories receive PR review, merge, push,
conflict and check-suite hints over a native connection. TUIC then fetches the
latest state. It does not need a webhook or a
running CLI command. Other accounts and Enterprise hosts continue to poll.

When every open PR has a live stream, periodic reconciliation can run less often.
New PRs and issues are still discovered by polling. Connection errors,
preview refusal, and subscription capacity limits preserve normal polling.
Streams close when you turn the setting off, when a repository or window is
hidden, when its PR closes, and when TUIC stops. Commit statuses and conversation comments still rely on polling.


When you have a branch with an open pull request, the sidebar shows:

### PR Badge

A colored badge next to the branch name showing the PR number:

| Color | State |
|-------|-------|
| Green | Open PR |
| Purple | Merged |
| Red | Closed |
| Gray/dim | Draft |

Click the PR badge to open the PR tab of the git panel.

### CI Ring

A circular indicator showing CI check status:

| Segment | Color | Meaning |
|---------|-------|---------|
| Green arc | — | Passed checks |
| Red arc | — | Failed checks |
| Yellow arc | — | Pending checks |

The ring segments are proportional to the number of checks in each state. Click to see detailed CI check information.

### Diff Stats

Per-branch addition/deletion counts shown as `+N / -N` next to the branch name.

## PR Tab

Click a PR badge or CI ring to open the **PR** tab of the git panel. It follows the focused worktree. When you open it for another branch, the header names that branch until you focus another worktree. Shows:

- **PR title and number** with link to GitHub
- **Author and timestamps** (created, last updated)
- **State indicators:**
  - Draft/Open/Merged/Closed
  - Merge readiness (Ready to merge, Has conflicts, Behind base, Blocked)
  - Review decision (Approved, Changes requested, Review required)
- **CI check details** — Individual check names and status
- **Labels** — With GitHub-matching colors
- **Line changes** — Total additions and deletions
- **Commit count**
- **Comments and review threads** — Opens this exact PR in Tasks, selects its provider account and scrolls to Comments. The unresolved-threads count is also a button for this route. Normal comments, review summaries and review threads stay in the existing Tasks detail. The first review-thread page loads automatically; use **Load more comments** for later pages.

When you change PRs, the previous conversation and its thread actions are hidden until the selected PR loads. The comment box cannot send until that PR resolves.

If GitHub Work is not loaded, **Comments on GitHub** opens the PR conversation in your browser instead. The thread-count button uses the same fallback. In a Tasks PR detail, **Open branch _name_** returns to its existing sidebar branch/worktree. This action is absent if no matching workspace exists.

**Review with workflow** (open PRs, sidebar popover and Tasks PR detail) starts the project's published PR review workflow for that PR now. The workflow is the one bound to a GitHub `pull_request` trigger for the repository in the Workflow Designer; the binding need not be enabled. TUICommander reads the current head and base from GitHub at the click, so a push since the page loaded is reviewed. Asking again for the same head shows the run that already reviews it. With several bound workflows, choose one first. Without one the button is disabled and says why. **Open run** opens that run in Workflows → Preview & runs.

**Follow a PR until it can merge.** In the Workflow Designer, start from the **GitHub PR merge readiness** template. It reads one exact PR head twelve times, five minutes apart, and ends when GitHub accepts the merge, when checks fail, when the approval is missing or when the head changes. It asks you before it reruns failed jobs (once) or updates an old branch, and asks you to release a held check on GitHub. It never merges. Bind it to a `pull_request` trigger, or save it as a subflow and use it after your review. Set the run duration limit to several hours, for example 480 minutes (`"max_duration_ms": 28800000` in a trigger). The waits alone take 55 minutes and the time until you answer a question counts too; with the default limit (10 minutes for **Start run**, 60 for a trigger) the run can expire without a result.

## PR Notifications (Toolbar Bell)

Click a PR notification to open that PR’s comments and review threads in Tasks. The notification keeps its PR URL, so a later PR on the same branch does not change the destination. Native OS PR notices use the same route. If the provider is unavailable, the PR conversation opens on GitHub.

When any branch has a PR event that needs attention, a bell icon with a count badge appears in the toolbar.

**Click the bell** to see all active notifications in a popover list. Each notification shows the repo, branch, and event type.

### Notification Types

| Type | Meaning |
|------|---------|
| Merged | PR was merged |
| Closed | PR was closed without merge |
| Conflicts | Merge conflicts detected |
| CI Failed | One or more CI checks failed |
| Changes Req. | Reviewer requested changes |
| Ready | PR is ready to merge (all checks pass, approved) |

### Interacting with Notifications

- **Click a notification item** — Opens that PR conversation in Tasks
- **Click the dismiss (x) button** on an item — Dismiss that single notification
- **Click "Dismiss All"** — Clear all notifications at once

### OS Notifications

While TUICommander is in the background, **ready**, **CI failed**, **changes requested** and **merged** transitions also raise an operating-system notification showing `repo #number: title`. On macOS, clicking it opens the PR on GitHub. The same event delivered twice within two minutes notifies once. Turn it off in **Settings > Notifications > Pull Requests**.

### PR Badge on Sidebar Branches

Click the colored PR status badge on any branch in the sidebar to open the PR tab for that branch. The PR title stays visible while the tab scrolls. Auto-show opens the tab once per branch visit and never replaces another open right-side panel.

## Polling

GitHub data is polled automatically:

- **Active window:** Every 60 seconds (backs off to 120 s when the rate-limit budget runs low, up to 300 s)
- **Hidden window:** Every 2 minutes (reduced to save API budget)
- **API budget:** one batched GraphQL query per repository per poll. Measured with `rateLimit(dryRun: true)`: 2 points for 1 repository and 6 for 6 (5 before the unresolved-thread count was added), i.e. about 360 points/hr for 6 repositories at 60 s (GitHub limit: 5,000/hr). Unresolved threads are read as a plain `isResolved` flag (first 50 per PR); reading the thread comments in the batch would have cost 17 points for 1 repository and 51 for 6, so the bot/human split is fetched per PR, on demand, when the PR panel opens.

Polling starts automatically when a repository with a GitHub remote is active.

## Readiness Verdict

The sidebar badge, the PR panel chip and the Ops dashboard all show one verdict, computed in a single function (`src/utils/prReadiness.ts`). First match wins: Draft, Merged, Closed, Conflicts, Checking (GitHub still computing mergeability), CI Failed, Changes Req., Comments (unresolved review threads), Review, CI Running, Ready (approved, mergeable, nothing outstanding), otherwise Open.

The PR panel also shows the number of unresolved review threads, split into human and bot threads (a bot is a GitHub App/bot author; the author of a thread is the author of its first comment). Counts cover the first 50 threads of a PR.

## Merge State Classification

| State | Label | Meaning |
|-------|-------|---------|
| MERGEABLE + CLEAN | Ready to merge | All checks pass, no conflicts |
| MERGEABLE + UNSTABLE | Checks failing | Mergeable but some checks fail |
| CONFLICTING | Has conflicts | Merge conflicts with base branch |
| BEHIND | Behind base | Base branch has newer commits |
| BLOCKED | Blocked | Branch protection prevents merge |
| DRAFT | Draft | PR is in draft state |

## CI Auto-Heal

Actions log fetching uses the repository account on github.com or GitHub Enterprise and does not require the GitHub CLI. It keeps failure tails and stops the log sweep after 60 seconds.

In either PR detail view, open **More actions (⋯)** and select **Auto-heal CI: off** to enable it. Enable auto-heal on a blocked PR to send failed GitHub Actions or configured CircleCI job logs to the agent terminal assigned to that branch. A completed failed job can trigger healing while other jobs in the same workflow are still running. The displayed three-attempt budget counts only prompts successfully delivered to the agent; log-fetch and terminal-delivery errors do not consume it.

Auto-heal reads failing checks directly from the selected or local head commit, including external CI links. It uses the repository's GitHub account and reads every check page before discarding older reruns; the number of open PRs does not limit this lookup.

Set a read-only CircleCI token in **Settings > Git & GitHub > CircleCI**. The token is never shown again. The Log button on a failed CircleCI check also works for remote-only PRs.

## Review State Classification

| Decision | Label |
|----------|-------|
| APPROVED | Approved |
| CHANGES_REQUESTED | Changes requested |
| REVIEW_REQUIRED | Review required |

## Auto-Delete Branch on PR Close

When a PR is merged or closed on GitHub, TUICommander can automatically clean up the corresponding local branch. Configure per-repo in **Settings > Repository Settings** or set a global default in **Settings > Git & GitHub > Pull Requests > Auto-Delete on PR Close**.

| Mode | Behavior |
|------|----------|
| **Off** (default) | No action taken |
| **Ask** | Shows a confirmation dialog before deleting |
| **Auto** | Deletes silently, only when a fresh inspection proves the branch merged and the checkout safe; otherwise keeps it and says why |

**Safety guarantees:**
- The default/main branch is never deleted
- A closed PR is not proof of a merge: a closed-unmerged PR keeps its branch in Auto mode
- Uncommitted or untracked files, unpushed submodule commits, live sessions and an unproven or unknown merge state keep the checkout; nothing is forced
- Ask mode re-inspects after you confirm and refuses to delete if the branch tip, local state or sessions changed while the dialog was open
- If a branch has a linked worktree, the worktree is removed first

**Retry and Keep:**
- A failed deletion (or an inspection that could not run) is retried up to three times (after 5 s, 30 s and 2 min), each time behind a fresh inspection; a successful deletion is never repeated
- Choosing **Keep** in the Ask dialog is remembered for that PR until you reset it; repeated notifications and a switch to Auto do not override it. The reset is shown on the sidebar row of a checkout marked Keep and only while Keep is set: compact rows show a reset icon, and rich rows show **Reset Keep**. It needs no restart. Pressing it makes the next PR notification for that checkout be handled again by the current Off/Ask/Auto setting (the hook's `resetKeep(repoPath, prNumber)`). Keep is held in memory only, so it also ends when TUIC quits
- While the setting is Off, nothing is recorded, so enabling it later still handles the next notification for that PR

## Remote-Only Pull Requests

When a branch exists only on the remote (not checked out locally) but has an open PR, it still appears in the sidebar with a PR badge. These "remote-only" PRs support inline accordion actions:

- **Checkout** — Creates a local tracking branch from the remote
- **Create Worktree** — Creates a worktree for the branch

### PR Tab Actions

Clicking the PR badge on any branch (local or remote-only) opens the PR tab. Available actions:

| Button | When Shown | What It Does |
|--------|------------|--------------|
| **View Diff** | Always | Opens PR diff in a dedicated panel tab |
| **Merge** | PR is open, approved, CI green | Merges via GitHub API (auto-detects allowed merge method). The merge is pinned to the head commit the panel showed: if the agent pushed since, GitHub refuses and the panel shows "PR head changed" — refresh and review before merging again |
| **Approve** | Remote-only PRs | Submits an approving review via GitHub API |

### Post-Merge Cleanup

After merging a PR from the PR tab, a **cleanup dialog** appears with checkable steps:

1. **Switch to base branch** — if the working directory has uncommitted changes, they are automatically stashed. An inline warning shows with an optional "Unstash after switch" checkbox
2. **Pull base branch** — fast-forward only
3. **Delete local branch** — closes terminals first, refuses to delete default branch
4. **Delete remote branch** — gracefully handles "already deleted"

Steps execute sequentially via the Rust backend (not PTY — your terminal may be occupied by an AI agent). Each step shows live status: pending → running → success/error.

### Dismiss & Show Dismissed

Remote-only PRs can be dismissed from the sidebar to reduce clutter. A "Show Dismissed" toggle in the sidebar reveals them again.

## GitHub Issues

The GitHub panel shows issues alongside PRs in a unified view.

### Issue Filter

Control which issues appear using the filter dropdown in **Settings > Git & GitHub** or directly in the panel:

| Filter | Shows |
|--------|-------|
| **Assigned** (default) | Issues assigned to you |
| **Created** | Issues you opened |
| **Mentioned** | Issues that mention you |
| **All** | All open issues in the repo |
| **Disabled** | Hides the issues section |

The filter setting persists across sessions.

### Issue Details

Expand an issue to see:
- **Labels** with GitHub-matching colors
- **Assignees** and **milestone**
- **Comment count** and **timestamps** (created/updated)

### Issue Actions

| Action | Description |
|--------|-------------|
| Open in GitHub | Opens the issue in your browser |
| Close / Reopen | Changes issue state via GitHub API |
| Copy number | Copies `#123` to clipboard |

### PR Row Actions (panel)

Expand a PR in the GitHub panel for these actions, next to Checkout, Merge and Diff:

| Action | When Shown | What It Does |
|--------|------------|--------------|
| **Update branch** | PR is open and GitHub reports it behind its base | Merges the base branch into the PR branch, pinned to the head the panel showed (refuses with "PR head changed" if the agent pushed meanwhile). The merge commit lands on the remote: pull it in any local clone |
| **Close** | PR is open | Closes the PR without merging, after a confirmation |
| **Copy ref** | PR has a GitHub URL | Copies `owner/repo#number` for pasting into prompts |

Open PRs older than two weeks carry an age marker on the row: `2w`, `1m`, `3m` or `6m`, measured from the creation date.

### PR Diff: collapsed files

In the PR diff tab, lockfiles (`pnpm-lock.yaml`, `Cargo.lock`, ...), generated files (`dist/`, `*.min.js`, `*.snap`, `*.pb.go`, files marked `linguist-generated` in the repo's `.gitattributes`) and test files (`__tests__/`, `*.test.*`, `*_test.go`, ...) start collapsed. The header shows how many are collapsed; click a file header to expand it. `.gitattributes` is read from the local checkout, which stands in for the PR's base when another branch is checked out.

## Panel Keyboard Navigation

The GitHub panel is keyboard-navigable without ever moving focus off the panel itself:

| Key | Action |
|-----|--------|
| ↓ / ↑ | Move between rows, walking across the My Pull Requests, Pull Requests and Issues sections in order. Rows of a collapsed section are skipped. |
| Enter | Expand or collapse the highlighted row |
| Escape | Collapse an expanded issue, or close the panel when nothing is expanded |

Section collapse state is remembered per section and survives closing the panel and restarting the
app (stored in the UI prefs alongside panel widths). A section that has never been toggled keeps its
own default: PR sections start collapsed when empty, Issues starts open.

## Troubleshooting

**No PR data showing:**
1. Check Settings > Git & GitHub — the account must show as signed in
2. Check repository has a GitHub remote (`git remote -v`)
3. Check that the repository is bound to the intended account

**Stale data:**
- Click the refresh button or switch away and back to the branch
- Polling updates every 60 seconds automatically

Merged-PR evidence for worktree and local-branch cleanup uses the GitHub account
and host selected for that repository. It no longer depends on the GitHub CLI
login. If the complete PR history cannot be read, cleanup does not treat that
lookup as proof that a branch was merged.

### Tasks notifications

Settings → Notifications → Tasks has **OS notifications for Tasks**, off by default and independent of the existing PR notification preference. Failed checks on a linked GitHub PR use the existing PR notice once and name the linked Tasks item. Click the notice to open that PR’s Comments section in Tasks, or its GitHub conversation when the provider is not loaded.

Use **Follow task** in an item detail to follow comments locally; use **Unfollow task** to stop. Follow state and the policy are saved in the existing Tasks UI preferences. A first observation establishes a silent baseline. Existing visible detail refreshes (including its 60-second refresh) and provider-bridge detail reads compare authoritative comments; there is no extra background poller. Your own comment action advances the baseline silently. Native notices recheck the Tasks policy after permission is granted and retain the existing background-window policy; browser clients do not send native OS notices.

GitHub provides a full normal-comment count, so an increase is detected even beyond the first page. Jira and GitLab provide paged comment entries: newly observed comments notify when their creation time is newer than the prior baseline, or when a previously unseen comment ID shares its latest timestamp. Unloaded pages, unseen review sources and items that are not refreshed cannot produce a notice. Editing a comment or loading older history does not notify. No Linear provider is shipped, so it is not covered.

Existing GitHub logins with only `read:project` can read Projects but cannot move cards or edit project fields. Log in again from Settings → Git & GitHub to grant `project` read/write consent. Settings explains missing write consent without disconnecting your account. For external tokens, update the token's project permissions; organization approval may also be required. Read-only boards keep their cards and show the permission message. PRs, issues, comments and the sidebar retain their existing access. After a project-specific write denial, grant access and reload Tasks. Credentials are not upgraded automatically.

## Setup through Settings MCP

After you enable the Settings MCP tool in trusted UI, an assistant can discover the published GitHub owner actions. Cloud setup uses device login; you authenticate on GitHub, and the assistant follows the returned flow state and poll interval. Enterprise PAT setup verifies the host/account before storage. A pending or expired flow is not a connected account. [Settings startup workflows](../backend/settings-startup.md#github) documents `list_accounts` for stable account IDs and credential presence, plus `/auth/source` for current credential provenance. Enumeration never returns token values or proves a live account login.

## Persistent PR visibility filters

Global `pr_hide_drafts`, `pr_hide_conflicting` and `pr_hide_ci_failing` values
persist in `config.json` and default to false (show all). Each repository stores
nullable overrides in `repo-settings.json`: null inherits the current global
value, true hides the matching PRs, and false explicitly shows them. Settings
owner transactions preserve unrelated fields, and settings refresh adopts owner
readback without saving it again. The Rust settings catalogue describes both scopes.

### Troubleshoot repository access

Settings > Git & GitHub shows repository access failures by owner and account,
with GitHub's exact message. Reasons distinguish NOT_FOUND, FORBIDDEN and unknown
responses without inferring organization policy from message wording.

For any github.com OAuth failure, select **Grant or request organization access**
to open the authorized TUICommander OAuth app page. This action is also available
for NOT_FOUND because pending organization approval can hide private repositories. After granting access, select **Refresh status** to clear NOT_FOUND retry
delays for all accounts, then wait for the next monitoring poll. Access denials do not require a new
login or a 24-hour wait. Only explicit `NOT_FOUND` responses keep the 24-hour retry
interval. GitHub can use this response for an inaccessible private repository too.

### Shared post-merge cleanup

PR details, the GitHub sidebar and the app cleanup dialog use the same backend step runner. A failed step stops later steps and leaves the dialog open with the error. An unchecked worktree step preserves its checkout when the local branch is deleted. Keep writes the same host-owned, fingerprint-bound lease used by automatic worktree archive; A checkout hook can change that fingerprint when Git detaches the worktree;
the runner refreshes the lease after detaching. If that refresh fails after
branch deletion, the step reports a warning instead of reporting the deletion
as failed. **Reset Keep** clears it for all views.
