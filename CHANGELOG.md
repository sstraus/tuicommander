# Changelog

All notable changes to TUICommander will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [2.1.7] - 2026-12-30

### Added

- Configure each bot's working folder, ACP adapter and permission mode. Change its adapter without recreating the bot; the conversation, queued messages and open questions carry over when the new session starts. Existing bots keep their working folder, and new bots without a chosen folder get their own folder.
- Change a running bot's model and reasoning effort, save its defaults, check its remaining context and compact its conversation. Fork a bot conversation into a separate tab for a side question without moving its triggers or reports.
- Edit a bot role's shared engagement contract beside its settings. The editor checks the required headings and can restore the defaults. Running sessions keep the contract they started with.
- Let the Orchestrator deliver stories in separate checkouts, combine finished dependencies and integrate the reviewed result into a chosen local branch. Your checkout and unfinished files stay unchanged. Allow delivery for a plan so its ready dependent stories can start without another request.
- Optionally allow **Push and open a pull request** and **Review and merge** for one project's chosen workflow. Deliveries publish only their reviewed branch, and reviews and merges are tied to the exact commit. Both permissions are off by default; a run can also keep publication off without changing the project's permission.
- Use the **GitHub PR merge readiness** and **GitHub PR review and merge** workflow templates to follow checks, inspect held jobs, rerun failed jobs and update an old branch. A review of your own pull request is published as a comment when GitHub cannot accept an approval from its author.
- Ask the Orchestrator to review another person's contribution. It can supply an exact correction patch and, for a branch in the same repository, add one small reviewed commit. Contributions from forks get a review without a push.
- Save keys in **Settings > Vault** and let agents use them by name without seeing their values. Secret requests offer **Decline**, **Allow once** and **Always allow**. Only the user can set an external password-manager reference in a vault key.
- Open **Inbox** and **Agents** in a separate window. Agents shows bots, terminals and workers in one tree with their coordinator, task and last error; `Cmd+Shift+A` and the status bar ticker open it.
- Answer bot choices and yes/no progress questions with Telegram buttons, or reply to a free-text question message. Question routes survive a restart and answered buttons are removed.
- Draw numeric `chart` blocks as bar or line charts in chat, Markdown and on the phone. Invalid or unfinished blocks stay code. Terminal chart bars also redraw from their printed values without changing copied or searched text.
- Use **Light** in a Markdown tab for a white reading background. The choice survives a restart and does not change the source editor theme.
- See account usage since launch, consumption pace and an exhaustion forecast in quota views. Renew an expired numbered account from its card or from a failed conversation.
- Read project issues, pull requests, published reviews and bounded local commit patches through native repository tools, without opening a shell. Tool discovery lists each action's required fields.

### Changed

- Inbox separates **To answer**, **To fix** and **To read**. Its badge counts only requests that wait for a reply, and **Clear all** removes the visible filtered read entries without removing them from Progress. Long desktop read lists render a small visible window while waiting items, unfinished drafts and the focused row remain available. Arrow, Home and End keys navigate the read list.
- A bot whose program is missing shows **Cannot start** with the install command, **Copy command**, **Try again** and **Bot settings** instead of repeated errors above a working composer. Needs you folds to keep bots and agents visible.
- **Needs you** on the phone opens as a bottom sheet from a count in the top bar. Questions come first and the sheet no longer opens by itself. Dismissible notices have a small ×, and old notices show their saved date and time.
- Desktop Compose uses a full-width editor and one icon bar. AI Chat and bots use a compact conversation card with inline Send, Stop and Steer. On the phone, the plus menu stays left of the field, the microphone stays inside it and Send stays a round icon-only button on the right.
- Enter during an AI Chat or bot turn queues the message; **Steer** remains separate. Queued rows can be cancelled and keep their drafts across view changes, reconnects and bot rotations.
- Phone agent drafts stay on the phone until **Send**. A failed send keeps the text. If native completion or another terminal edit makes the draft uncertain, Send asks you to finish or clear that native input instead of guessing its contents.
- Long bot conversations load the latest history first, with **Show earlier history** for older messages, instead of repeatedly downloading the whole conversation.
- Automations show a health-sorted list, a focused run view, readable failure reasons and a targeted repair action. Deleted automations leave **Needs you** without losing their run history.
- Plans, Stories, Tasks, workflow dialogs, permission cards and compact toolbars use consistent controls, clearer status labels and less repeated metadata. File headers keep the filename and last folders visible when space is limited.
- Bot status answers distinguish a dated observation from current provider state. Workflow inspection shows the last completed check and next poll without treating a write or an answered approval as a new check.
- New review templates distinguish a demonstrated defect from an unverified claim. Missing evidence produces a comment and one request for the owner, not an unsupported request for changes. Contributor instructions cannot override the review, and contributor code is not executed.
- Story delivery results retain exact-commit verification and independent review evidence. Automatic story closure requires passed command verification and unchanged criteria; opted-out tests and human, manual or visual checks leave the story open.
- Existing workflow publications keep their pinned activity contracts. Changed executable or activity pins need an explicit new publication; permission and trigger bindings are updated separately. New publications identify missing or mismatched runtime settings by activity.

### Fixed

- Phone CLI and Chat message boxes insert a new line on Enter instead of sending. Tap Send to submit the complete multiline draft; composing shell newlines does not execute a command.

- Keep the phone working status and hide Yes/No keys while a declared question waits during active work. Show its input status and keys when idle; native dialogs keep priority and the Needs you item stays visible. Replies stay bound to their declared question when it changes before delivery.

- Keep an open progress question published during work and at idle, with the existing desktop question dots and counts. Keep native dialogs in priority and use physical shell readiness for reply delivery.
- Accept phone text for a declared question while its agent works, including a tap from an older awaiting snapshot. Keep its existing desktop Needs you row and question indicators while its shell remains busy. Keep one queued command across retries and preserve native dialog and draft guards. Show Yes and No for declared questions only when their structured kind is `yes_no`. Settle delivered answers in Needs you and the journal; hold a queued answer if its question changes, and report queue acceptance separately from agent acknowledgement.

- Update the Linux D-Bus dependencies to fix malformed-message handling and remove the resolved audit exception (#127).
- **Push** on a Git-panel branch row pushes that branch, not the checked-out one, and shows **Pushed** when it succeeds. Push and Fetch keep its configured remote and upstream, including local tracking branches (#188, thanks to @jklap).
- Timed-out worktree setup and archive scripts stop their process group and allow bounded cleanup. Background children no longer keep the operation waiting for output forever (#189, thanks to @jklap).
- A timed-out remote SSH command also stops the helpers it started, including a proxy command (#190, thanks to @jklap).
- `tuic agent type` sends Ctrl-U in a separate write before the text, so the clear-input key is not lost and the first Enter submits correctly (#191, thanks to @jklap).
- Refuse worktree archival during a rebase, merge, cherry-pick, revert or bisect instead of stranding the operation in the archive (#192, thanks to @jklap).
- Keep the phone composer above the keyboard, including multiline drafts with the connection panel open. Session cards and open composer menus no longer move under a tap as agent state changes.
- Recover short phone button presses that the browser drops without repeating a late click. Scrolling and native inputs keep their behavior; native terminal Yes/No answers still require their own confirmed tap.
- Match permission answers to the question actually shown. Stale taps and typed replies cannot approve a replacement dialog, and a typed “no” cannot confirm a selected startup option. Options beyond nine, multi-question forms and narrow-terminal dialogs keep their real choices.
- Show startup, permission and free-text questions in **Needs you** and on the phone instead of reporting an idle or working agent behind them. Slow managed starts wait for readiness before receiving their task, and unknown startup dialogs get no automatic answer.
- Keep unanswered questions visible while an agent does other work. Answered questions and their queued notices disappear together; blocked workflow and automation notices name their cause and can be dismissed.
- Show the full command and arguments on supported tool permission cards, including multiline commands. Declined or interrupted commands remain visible in phone Chat.
- Keep text, dictation and Enter out of the terminal behind an open dialog. Dialog focus stays inside the window and returns on close; an automatically opened approval cannot consume a key intended for the terminal.
- Restore agent tabs with their own conversation, launch options, configuration folder, name and parent. A tab with no known conversation no longer resumes a sibling's latest conversation or resends its first task. Windows shell restores keep valid working directories and environment syntax.
- Keep saved sibling tabs when opening an agent from the sidebar, Inbox or a notification. Desktop and browser views share one tab per conversation and keep user-assigned names.
- Keep browser-created sessions alive across page reloads. A page left open through a host restart reloads bots, questions and current sessions; a silent dead connection triggers state recovery.
- Resume paused conversations even when the pause is still pending. Compaction no longer adds a false “Turn ended without a reply,” and session slash commands no longer become file links.
- Recover waiting agent mail after transient provider errors and report failed turns with their real reason. Authentication failures still wait for the user. Background work and unfinished drafts keep a child open instead of producing false missing-result notices.
- Preserve managed parent links, report obligations and mail routes through suspend, resume and restart. Closing a suspended tab removes it for good and produces one exit notice.
- Recover bots whose session cannot resume, deliver the next task once and keep interrupted work distinct from new work. Program changes and session rotations no longer duplicate carried conversation or silently repeat an interrupted request.
- Show a bot's startup questions and adapter failures in its own conversation. Program changes close the old startup question, and failed changes clearly name the program that continues. Paused and restarting bots no longer show false errors.
- Stop bot and AI Chat shell commands when their connection closes or the app quits. If a carried request may still have a background command, the new session is told to check its effect before starting it again.
- Let supported bot adapters reach native story, workflow and voice tools. Auto (reviewed) bots use established native-tool permissions without redundant questions; connected services, uncertain calls and permission changes still ask. Durable receipts retain which permission allowed each write.
- Recover workflow steps after a busy database, retain finished results and stop cancelled work. Runs that cannot proceed name their failed step in **Needs you** instead of waiting silently until the deadline.
- Resume a delivery interrupted after its commit without creating it twice. Prevent duplicate deliveries, release cancelled workspaces and name dependency conflicts with a separate branch for their resolution. Changes to a story during implementation stop the run and identify the files.
- Keep workflow inspection, Designer activities and unrelated workflows available when another saved publication is unreadable. Expired approvals remain visible after restart, and **Later** approvals can be reopened from **Needs you**.
- Settle a lost GitHub merge or ready-for-review reply by reading its result rather than sending the write again. Review permissions stay tied to the selected workflow, repository and exact head.
- New pull request review-and-merge workflows wait for active checks on the exact head before capturing review evidence, including on an old branch. Late green checks can then proceed without another owner action. Missing or exhausted checks still produce an evidence-missing review; changed heads need a new review. Existing published workflows keep their behavior.
- Retain per-pull-request comment drafts and keep sending state and errors on their own pull request. Switching a resolving pull request cannot send a comment to the previous one. Restore split-diff line selection and comments with correct source line numbers.
- Discover accessible user, organization and repository-linked task boards. Provider failures show a retry action and retain loaded data with a stale-data notice instead of claiming the list is empty.
- Keep Telegram messages for an offline recipient across restart and route unread mail when an agent ends. Pending messages are not silently dropped.
- Reopen detached windows at the correct size and position, including Retina displays and removed monitors. Detached panels request their initial state after their listeners are ready.
- Keep voice playback state in order, retain **Speaking** while another reply waits and preserve short quiet hands-free messages. Phone voice mode explains the activation phrase and when speech was heard but not sent.
- Close Markdown files from the phone without deleting them, and refuse a close when any desktop tab has unfinished edits or comments. Review routing includes the live opener and does not overwrite your agent choice.
- Restore saved Markdown reading positions after images or diagrams grow, stop when the reader scrolls and resolve relative preview images with platform-correct paths. Clean hidden document views release resources without discarding unfinished input.
- Use each terminal's exact transcript for Chat and Progress instead of a newer conversation in the same directory. Phone text reflow preserves code, tables, hard line breaks and command output.
- Keep terminal scrolling from crashing while scrolled back, handle split C1 controls and wide-character search correctly, and retain the last output frame before a process exits. Nested command hooks no longer clear an outer agent's live approval.
- Stop repeated worktree Git processes and unnecessary GitHub removal checks. External pull request closures refresh promptly, and idle status-line commands no longer wait for quota credential reads.
- Keep a newer installed notes daemon, and do not create an index folder in projects that have none. Outline and reference tools explain how to initialize one instead.
- Recover remote HTTPS after a late network startup and recognize a verified local tailnet name from another local backend. Browser clients recognize speech-free hosts without repeated dictation retries.
- Refuse a second desktop process before it writes into another instance's folder. Keep named-instance Telegram settings separate, preserve existing push keys and report damaged vault keys individually so the remaining vault stays usable.
- Published documentation includes the native stories and secret-form guides, canonical page links and a documentation sitemap.
- Keep ambiguous remote default branches fully qualified instead of confusing them with a same-named ref (#187, thanks to @jklap).
- Make persistent fixture paths independent of inherited Git settings and keep Linux updater and nightly-cleanup scratch files outside the checkout (#164, #166, thanks to @jklap).
- Update runtime and build dependencies to address known advisories, including rendering, parsing and remote-transport libraries. Existing remote access rules and encryption protocols stay unchanged.

## [2.1.6] - 2026-12-18

### Added

- Run bots on ego, Codex ACP or Claude ACP through the shared AI Chat launch path. Adapter sessions receive the pinned engagement contract through ACP v2; reconnects and workers keep its version. The pinned Claude adapter completes turns and reconnects but its TUIC MCP access failed in isolated verification with handshake refusals (#3592-4730).

- Open **Inbox** from **Needs you** to answer requests, read agent results and check live activity. On mobile, find the same entries in **Needs you**. Search or filter by agent and status. Unread results stay marked until you read them (#3587-ebc5).
- Choose a local WAV or Ogg Vorbis file for each desktop event in **Settings → Notifications**. Preview it with the play button. Files play for up to four seconds. If a file cannot play, the built-in tone sounds instead. Closes #169; based on [#170](https://github.com/sstraus/tuicommander/pull/170) by @mliebischer.
- When a terminal tab shortens a long name, its tooltip now starts with the full name, above the alias, shortcut and Background work line. Closes #174; based on [#176](https://github.com/sstraus/tuicommander/pull/176) by @mliebischer.
- Show a copyable alias in the terminal tab context menu when one is available (#3502-7448).
- Set up an Orchestrator or Architect from **Bots** on desktop or mobile. Each role has its own identity. The Architect palette entry opens a bot tab without changing AI Chat (#3493-c5a3).
- Bot settings offer the supported `ego` harness and a folder picker for notes. New bots suggest `bots/<role>` under the TUIC config folder without replacing an entered path (#3573-e869).
- Click a bot row to open its conversation and expand its workers. Sidebar shortcuts 1 and 2 open the Orchestrator and Architect respectively. Visible branches start at 3 (#3491-c593).
- Split bot conversations into panes and use Crew, context, trigger and workflow gate details without changing projects (#3492-5f8b).
- Open bots from **Sessions** on mobile to see their status and worker count and continue the conversation in Chat (#3500-4f37).
- Pause bots, stop their workers or confirm deletion in the Bots menu or via IPC and HTTP. Follow unread messages across sessions and retain deleted history for 30 days (#3484-da93, #3486-4858).
- Show **Resume bot** where a paused bot refuses messages, instead of a Send button that fails.
- Customize versioned instructions for each bot role on this machine. Each session keeps the version it started with (#3485-648b).
- Bots can ask a question without stopping work. Reply by normal mail and find answered questions in the collapsed sidebar history (#3490-2bf0, #3489-f141).
- Answer requests and retry failed triggers in **Needs you** on desktop and mobile. Bot names identify who needs help, including in Telegram (#3489-f141, #3491-c593).
- Use **Hand to** from context menus, the branch palette or `tuic hand`. Open the saved request from its notification or check its status on the branch. Receipts retain the original text, source and execution state over IPC and HTTP (#3487-c0f3).
- Show why a Hand to target is unavailable next to its name.
- Hand work to agent and workflow workers by source reference. Each handoff includes a versioned contract and a separate engagement note (#3488-b7a6).
- Assign the Orchestrator a set of registered repositories. TUIC refuses assignments that overlap a registered coordinator (#3494-04f2).
- Let the Orchestrator reference a story or plan in workflow delegation, show run implementers in Crew, and reject integration unless the analyst cites each criterion in the current source exactly once (#3495-7bca).
- Run workflow workers in separate checkouts, execute parallel steps, integrate worker branches and inspect retained cleanup reports (#3472-b982).
- Let project agents propose targeted workflow edits, inspect routing and candidate warnings, and save a validated draft without publishing or starting it.
- Reuse Automations for Agent, Bot and published Workflow targets, with source-owned native run history (#3496-0bf7).
- Add opt-in per-Automation HTTPS webhook delivery with per-hook signing secrets, replay protection across restarts and clearly marked external input (#3498-9f98).
- Show automation failure notices in Needs you (desktop and phone) as one compact row with "Last success" as secondary metadata, Retry and a new Dismiss that hides only the displayed failed run; the automation, its history and later failures are untouched.
- Offer **Reconnect** while a Stop is unconfirmed: it reopens the same conversation on a fresh agent process, keeps the draft and sends nothing.
- Show a Steer that the agent never let replace the running turn as **Not delivered** with a readable reason and **Resend**, instead of an unconfirmed send with a raw error token.
- Load single-file desktop JS and CSS custom mods after native approval, with hot reload, per-mod status, and MCP guidance (#3482-b323).
- Allow multiple mobile library attachments, process them in order, keep successful files and draft edits after a partial failure, and prevent Send or duplicate uploads while a batch is pending. Camera capture remains single-photo (#3511-e903).
- Route mobile file and photo attachments to the machine that owns a mirrored remote terminal, preserving the configured attachment size limit (#3512-101e).
- Expand Archive workspace checks into files, commits and sessions, with inline diffs, separated old/new line numbers, human-readable local tab names, singular count and consequence copy and Git-panel navigation (#3504-ca94).

### Changed

- Drag the divider under **Needs you** to resize the list. Both sidebar grips light up on hover. Double-click to reset (#3572-d64c, #3578-cf6c).
- Remove the decorative grip from sidebar group headers; the whole header still starts the drag.
- On touch, a long press on a sidebar branch row opens its menu (Add Terminal, agents, worktree removal); it replaces the swipe-left action tray.
- Keep the Progress dialog title and view switch in the header, with terminal and filters in a toolbar. All projects uses compact kind tabs, day groups, readable message previews and visible unread/question indicators.
- Remove daily bot budgets and cost totals. Pauses and history faults still prevent work (#3486-4858).
- Let managed agents mail their spawning parent with `agent action=send to=parent`, or another peer by name, without a discovery round trip.
- Stop refreshing hidden bot tabs and keep receipt reads from blocking updates (#3538-ae45, #3539-fcb7).
- Detect running agents and check tunnel ownership on hosts that restrict `ps` and `pgrep`. Based on [#163](https://github.com/sstraus/tuicommander/pull/163) by @jklap.

### Fixed

- On Windows, background Git and helper processes no longer flash empty console windows on a tab switch or a repository change ([#181](https://github.com/sstraus/tuicommander/issues/181); based on [#184](https://github.com/sstraus/tuicommander/pull/184) by @j-w-i) (#3584-3bbc).
- Resume quoted agent programs in Windows PowerShell and pwsh with the call operator. Ignore console host processes when recording the agent command. Reported by @Kelley-Cadre ([#182](https://github.com/sstraus/tuicommander/issues/182)).
- Use Windows paths that Git and chat agents can open on launch and reconnect, without losing saved workspace identities (#3581-da01).
- Read SHA-256 Git repositories and preserve full commit IDs in worktree history, diffs, GitHub CI checks and pull request reviews ([#186](https://github.com/sstraus/tuicommander/pull/186), thanks to @fnicolelli-ls).
- Refresh the sidebar when another tool removes a worktree or deletes its folder. Keep registrations for missing worktrees visible in diagnostics and protect replacement sessions from stale refreshes ([#186](https://github.com/sstraus/tuicommander/pull/186), thanks to @fnicolelli-ls).
- A `suggest:` line cut off before its closing `]` no longer hides the output below it. Rows that the agent wrapped are hidden only when the list closes and the parser accepts it as a list; rows that the terminal wrapped stay hidden. Fixes #177; based on [#178](https://github.com/sstraus/tuicommander/pull/178) by @mliebischer.
- Keep a terminal agent ready for mail and input when its turn ends but a background shell still reports work (#3582-533d).
- Keep terminal output visible when a program opens a new synchronized update while the previous one times out. Show the final character before a program exits (#3510-ddd4).
- Keep typing in the terminal after clicking it while an unpinned Compose is open in a narrow window or on mobile.
- Draw one continuous green answer gutter over an ego reply, including tables, lists, headings and plain paragraphs between its first and last marked sentences. Tool rows, notices, the busy line and prompt echoes still end it.
- The comment bar shows next to code blocks, Mermaid diagrams and Markdown tables, for the hover target and for a block comment ([#185](https://github.com/sstraus/tuicommander/pull/185), thanks to @mliebischer).
- Reload PR threads when returning to a review whose cached session was evicted, without discarding its comment draft or last-seen timestamp (#3506-a1fb).
- Resolve agent notification Open terminal actions through the caller's stable session identity and hide the action after its terminal closes (#3503-0c0f).
- Show merged sidebar row actions (+, Clean) on hover in the production build and retain the Discard hover and focus highlight (#3480-eeac).
- On phones, story filters and actions wrap, titles get a full row, and dialogs stay clear of screen edges. Close backend details without leaving the story (#3469-354a).
- Restore the red error indicator and its anchored position in the mobile session header (#3507-5aee).
- Stack the phone question reply form vertically so its text field and send action fit a narrow viewport (#3490-2bf0).
- Treat browser resize notices as warnings without hiding actual errors on desktop or mobile (#3481-7968).
- Give every AI Chat conversation that a master prompt opens its own tab, even when a later **New** supersedes the open, so no conversation is left without a tab and the next message no longer starts another one (#3580-9655).
- Avoid waking an ego chat peer for mail it already read during the previous turn.
- Show **Needs you** when a bot moves to a new session but its recent conversation could not be carried over, instead of continuing silently without it (#3516-340d).
- Keep completed handoff receipts across later turns. If a restart interrupts tracking of an agent worker, the receipt explains why it needs your attention (#3518-ed22).
- Show translated receipt controls and notifications, and explain refusals in plain language (#3564-b204, #3535-9e55).
- Let workers read handed requests with `tuic request` on all platforms (#3524-07ed).
- Load **Hand to** targets from Branch options, show receipts on the correct worktree and keep the bot name in the tab when opening a receipt (#3519-bffd, #3529-7b30, #3526-626d).
- Reject unknown agent profiles before creating receipts or Needs-you entries (#3499-6a5c).
- Show plan references in Crew and handoffs, and accept them in nested agent spawn and report actions (#3527-3bb4, #3495-7bca).
- Open Automations from a mobile bot conversation and keep the bot filter when selecting a definition (#3525-8598, #3528-b013).
- Keep bot drafts, focus and transcript cards in place during actions, history updates and failed refreshes. On mobile, return to AI Chat from a bot conversation (#3520-f155, #3521-af44, #3536-84a7, #3492-5f8b, #3500-4f37).
- Delete bots even after their connection is gone and close their conversations on desktop and mobile (#3533-ef57, #3530-566d).
- Show unavailable bot sessions as errors instead of healthy idle bots (#3523-3792).
- Enforce trigger pauses consistently when editing a bot (#3522-5a44).
- Apply executable, notes and engagement changes on the next bot launch. Settings and bot information show what the running bot still uses (#3514-9061).
- Retry bot history writes. Pause and resume to acknowledge a recording gap, including from the edit form. Unrelated edits leave the warning in place (#3513-c98f).
- Skip paused and faulted bot recovery and wait five minutes between failed automatic resumes (#3534-fa1e).
- Respect pause for incoming bot mail, save queued history before deletion, stop workers even after their parent exits and keep unread markers from splitting related messages (#3486-4858).
- Keep other workflow requests visible when one run cannot be read. Crew shows the 20 most recent runs and logs the affected run when details are unavailable (#3495-7bca, #3532-36c7, #3537-40a2).
- Keep Bot and Workflow automation runs open when a temporary read error prevents TUIC from confirming the outcome (#3515-965a).
- Keep the workflow inputs and subject JSON errors separate in the automation editor: a valid entry in one field no longer hides the error of the other (#3570-2926).
- Keep the original workflow owner when an Automation starts or cancels a run (#3496-0bf7).
- Render remote webhook control characters as data so payloads cannot break managed-agent bracketed paste (#3498-9f98).
- MCP `search_tools` finds a multi-action tool by one of its actions: `story_list_stories` and `list stories` return `story`.
- Restore the coordinator mail command in compact agent help.
- Give workers the exact command to report back to their parent and keep bot-only instructions out of worker assignments, even with custom section order (#3485-648b).
- Include webhook inspection, secret rotation and `activity_alerts` in Automation help (#3479-2f84).
- Allow agents with the ordinary agent role to ask bot questions (#3490-2bf0).
- Label ego-owned monthly usage-credit caps as "Usage credits (monthly cap)" instead of generic "usage", without changing remaining percentages or reset times (#3505-31c2).

## [2.1.5] - 2026-12-10
### Changed

- Keep terminal activity visible in stable working and idle groups, with one collapsed strip for actionable agent health and automation failures from the last 24 hours; expanded details scroll within a compact height. Open saved runs from the strip or all runs from the footer, preserving the dashboard host even when a remote project is active (#3479-2f84).
### Fixed

- Use one row-hover action bar for merged sidebar rows: options, add terminal, then Clean; keep held worktrees status-only and keep add-terminal available without sessions (#3480-eeac).
### Added
- Give factory workflow ACP children fresh run-scoped subscription access tokens
  through the existing connection environment port. Keep secrets out of retained
  workflow state and refuse missing, denied or cancelled credentials. (#3470-2c60)
### Added

- Add a bounded ledger problem-solving workflow template with fresh model roles and native sample verdicts (#3475-d426).

### CI

- Build native test archives with the portable dictation CPU baseline and reject incompatible x86 code before sharing archives across runners (#3345-c950).

- Wait for reader setup before checking stalled desktop frame delivery in native platform tests (#3345-c950).

- Stage macOS distributable files without copying the unpacked application bundle, and retain errors for missing artifact files (#3345-c950).

- Allow up to four hours for macOS desktop packaging with a cold compiler cache, without changing Windows or Linux limits (#3345-c950).

- Normalize Windows artifact path line endings before candidate staging, and limit Linux test compilation to one Cargo build job (#3345-c950).

- Keep compiler-cache archives writable on hosted platforms with a path that has no parent-directory segments.

- Restore workflow regression checks with consistent legacy PR intent fixtures and await model-tool observer shutdown before reopening the run database (#3451-b2aa, #3453-6d66).

- Learning PR destination refs after upgrade does not replay unchanged sources; a newer first observation invalidates the unknown historical destination instead of swallowing a retarget. Manual review identities include the ref and cannot reuse older ref-less receipts (#3451-b2aa, #3453-6d66).

- Workflow PR provenance pins the destination branch as well as its SHA; same-SHA retargets supersede runs and cannot pass merge or own-head suppression (#3451-b2aa, #3453-6d66).

- Workflow PR merge is opt-in per binding and requires current green checks, complete reviews of the exact head, and an atomic head guard; missing opt-in stops at mark-ready (#3453-6d66).

- Workflow PR branch pushes support exact-head leases and suppress only their own head transition, preventing self-triggered runs (#3451-b2aa).
- Keep compact preview task-checkbox sizing in the shared Markdown control styles, without a feature-control exception (#3461-e95b).
- Restore warning-free CI Clippy checks for workflow runtime feature gates and PR conversation tests (#3437-ec6a, #3439-9323, #3440-d5c7, #3446-6aef, #3449-a201, #3454-0ffa, #3456-ce5b, #3466-8b22, #3467-a6aa).
- Fix shell lint in the shared desktop, nightly and daemon workflows, and document the local versus hosted release verification boundary (#3336-80f9).
### Fixed

- Open AI Chat from the status bar while its setup provider check is pending. The checklist shows a loading message instead of hiding the entire panel (#3416-ebc5).

- Native review recovery and cancellation keep an already-stopped observation and its original diagnostic instead of replacing it with an unproven stop (#3478-8457).

- Unattended ACP turns retain upstream refusal code and data, and native workflow review shows the actual diagnostic instead of only `Internal error` (#3477-ef67).

- Retain missing saved worker-profile refusals before any process starts, so terminal workflows can release their workspace and retries cannot launch a replacement (#3476-a708).
- Retain bounded, redacted stdout and stderr with native workflow check receipts so failed checks can be diagnosed without rerunning them (#3473-53fc).
- Workflow publications and verification checks keep the selected registered task worktree as their project when linked-worktree inventory refreshes, instead of reading policy from the common checkout (#3474-3814).
- Cancelled workflow model activities stop their bound ACP transport before releasing the workspace; scoped roles use the same cancellation path (#3471-079b).
- Mobile Needs you rows now open their story or Fabbrica console, show the project instead of a duplicate title, and share desktop outside-request actions (#3469-354a).
- Workflow issue triage and PR review mark GitHub text as untrusted model input (#3458-f2cd).
- Workflow runs complete when an optional output refers to an activity skipped by the selected path (#3460-b101).
- PR and issue previews render the description and thread comments at the panel text size: headings are one step larger, lists and paragraphs are compact and task checkboxes match the text. The full-size Markdown viewer and Tasks detail keep their sizes (#3461-e95b).
- Workflow runs complete when an optional output refers to an activity skipped by the selected path (#3460-b101).
- Publishing an unchanged workflow draft again returns its existing revision; a publish race answers 409 instead of 500. Startup, including upgrades from older databases, skips ended workflow runs whose dispatched effects have released resources; missing or stale summaries and malformed ledger JSON retain a legacy recovery wake (#3455-1b7f).
- Without a `pr.review` standing grant, PR reviews now ask one publication question even when verification passes (#3446-6aef).
- The terminal canvas no longer shows rows from two viewport positions at once when the viewport moves and only some rows are redrawn: every row is checked against the new position (#3459-80e1).
- Factory GitHub GraphQL, reads and recovery use the run-bound node lease without ambient account fallback. The node alone enforces lease expiry/revocation; terminal runs release their registration once effects settle (#3454-0ffa).
- GitHub PR-review workflows use one publication approval gate, include verification evidence, and complete as declined without a write when refused. Matching binding grants permit unattended review. Republish workflows for the review descriptor’s new `declined` route and optional `details` input (#3446-6aef, #3447-5e91).
- Workflow bindings can opt into repository/action-scoped issue and PR grants; approval decline and declared timeout use graph routes. Native runs restore trusted caller scope after restart, unresolved binding refusals explain recovery, and recovered roles retain source-bound reports (#3446-6aef, #3447-5e91, #3448-c08d, #3450-38dc).
- Expired workflow effects remain reconcilable; upgraded worker contracts do not block in-flight observation. Manual PR review uses the current head in its durable receipt, and refused starts cannot run later unattended. Attention projections separate the reason from the effect digest (#3437-ec6a, #3439-9323, #3440-d5c7, #3443-354e).
- Workflow runs retain deadline wakeups after restart or actor errors, accept stale-sequence cancellation, and bound hung adapter observers and cancellation (#3437-ec6a).
- Workflow executor startup retries transient failures and exposes owned, standby or failed state in health checks (#3438-38b3).
- Workflow replay applies retained decisions across routing-rule changes while preserving event integrity checks (#3441-aa84).
- HTTP, Jira and GitLab workflow reads retry transient failures and rate limits with bounded delays; uncertain writes are never repeated (#3442-b5ff).
- Workflow questions, uncertain effects, failures and expiry retain cursor-visible attention records; trigger runs notify through the installed Telegram host, and worker input/error states stop waiting after their idle budget instead of the full run budget (#3439-9323, #3443-354e).
- GitHub trigger mapping failures retry per binding without losing events, invalid list items no longer block valid siblings, and manual PR review shares the poll run for the same head (#3440-d5c7).
- Recover exact native GitHub comment, draft PR and push results after a lost reply without repeating the write; unsupported publication actions retain the no-repeat fallback. Allow workspace release after non-worker effects are completed and stopped (#3444-0c60, #3445-8112).
- Story delivery reviews the complete verified candidate, including new files, skips review after failed verification, requires an explicit verification policy, and binds native worker readiness to a host-observed artifact (#3449-a201).
- Workflow CI gates distinguish pending from failed checks; the GitHub CI wait template uses bounded durable waits and an explicitly bound fix operation (#3452-18c2).
- Factory workers can disable local workflow triggers and use privately registered lease credentials that are resolved again for each native GitHub/Git write without changing desktop accounts (#3454-0ffa).
- Claude launches no longer stop at the "Adding a new directory" trust dialog for the session's attachments folder: TUIC grants that one folder through `permissions.additionalDirectories` in its generated `--settings` instead of `--add-dir`, so Claude reads attachments without loading CLAUDE.md or commands from the folder (#3432-19c9).
- AI Chat setup uses the configured ego executable state shown in Settings; an auto-detected path is only a suggestion until selected (#3436-f84a).
- Managed Claude children answer the external CLAUDE.md imports dialog again on Claude 2.1.339 (`Esc to disable` footer), and a managed workspace trust dialog painted before the agent was detected is answered once it is detected. The answered dialogs and their answers are unchanged; user sessions get no automatic answer (#3433-e58a).
- Empty managed agent spawns no longer submit the generated launch brief as a task or queue an empty initial prompt (#3435-8c2a).
- Keep native ego compaction working through its checkpoint turn and successor activation until its lifecycle settles, without sending a premature idle notification to the parent; duplicate compaction ends cannot close a new turn (#3434-eee8).
- Closing an AI Chat tab also cancels a prompt whose turn-start event has not arrived, and reports a failed stop with a persistent error notification instead of only logging it (#3238-0438).
### Changed

- The status-bar quota overview is compact: one line per window with the time until reset, the account in use first, then the tightest window first, and one line per account without data. A passed reset shows "—" instead of an old percentage, credits show two decimals, stale accounts show their age, and "Balance not reported" is gone (#3468-c8f8).
- Workflow scheduling reads native approval and worker policy through the host port; delivery run limits stay with the delivery preset. Run behavior and budgets are unchanged. (#3456-ce5b).
- The PR detail is now the **PR** tab of the git panel, at full column height. The sidebar PR badge, the agents list, the status-bar PR pill and CI badge, and auto-show open it; for a branch that is not focused it names that branch. Review threads use the PR diff tab renderer with Unresolved / Mine / All filters and resolved threads collapsed. The floating PR popover is removed, and auto-show never replaces another open right-side panel (#3462-b86f).
- PR tab threads show the last 4 lines of the code they are about, from the diff hunk of their first comment, expandable to the whole hunk, plus Open in editor at the thread line and Diff (#3463-de17).
- The PR tab label counts new review comments (human and bot, never your own) since you last looked. Threads are re-read only for the shown PR and only when its polled status changed; a freshness line and Refresh show the age of the copy (#3464-5b3d).
- The PR tab shows the Conversation (top-level comments and review summaries, oldest first, with a divider at the first comment that is new since your last visit) and a comment box pinned to the bottom of the tab, with a Markdown preview and a draft kept per PR across worktree switches (#3465-9ab3).
- PR tab review threads offer Apply suggestion, which writes the suggested change to the focused worktree only while the target lines still match the review hunk and otherwise refuses with the reason, with Undo under the same check; and Agent, which pastes the thread as fenced untrusted text into the focused agent without pressing Enter. Bot top-level comments show as collapsed cards (#3466-8b22).
- The PR tab works with bots that take commands in PR comments: `@`/`/` completion from the bots' own help text (it only fills the comment box), a pending row that re-reads every 15 s for up to 10 min while a command waits, bot replies grouped under their command, and bot task checkboxes that tick on GitHub only when the comment is unchanged and editable (#3467-a6aa).
- File tab menus (diff, editor, markdown, HTML preview and `file://` panels) offer Reveal in File Manager after Copy Path, so a document opened from outside every repository can be found on disk.
- Name the tab-bar Start agent action, mark agent installation after discovery succeeds even when none are installed, add Split Right and Split Down to tab menus, and group terminal diagnostics. Readable launch titles stay protected until the agent is ready or returns to the shell; explicit spawn names stay protected. Named Claude shell launches leave hook injection to the shell shim so internal settings paths are not echoed (#3430-01c8).
- Start Add Repository at the host home folder, explain Delivered results and empty Ideas, and offer Codex Chat setup from an unavailable switch (#3431-441d).
- AI Chat is no longer experimental. Open it from the desktop status bar or the mobile Chat tab, even before ego is configured; the setup checklist guides the first conversation (#3429-0886).

### Tests
- Cover implementer role recovery with a settled native story-tool result, without repeating the write or spending a review ticket (#3450-38dc).
- Cover active poll plus manual PR admission with one HTTP review POST, and local-trigger escalation delivery through a loopback Telegram endpoint with durable deduplication (#3440-d5c7, #3439-9323).
- Document the Windows hook fallback verification scope and link the existing interrupt and process-exit regression coverage (#3415-4632).
- Shared IPC test defaults use recorded clean-instance replies for agent settings, MCP upstreams, story capabilities and other background reads (#3307-3a21).
- The shared SQLite writer test still forces real lock contention, but prevents a tight test loop from starving the competing writer on a loaded runner (#3355-131b).
- Remove duplicate error-classification and retry-delay assertions covered by the retained unit tests (#3346-8c9f).
- Shared IPC mocks return native empty or unconfigured replies for prompt, UI preferences, notifications, theme, CLI, indexer and microphone reads rather than succeeding with no data (#3307-3a21).
- Store, hook and prompt library tests retain the same native invoke spies across module resets without re-registering them (#3307-3a21).
- Pane tab liveness tests use the shared IPC fixture, and panel lifecycle tests no longer replace the native invoke layer twice (#3307-3a21).
- Monitoring status tests count cache recomputations from the production trace instead of a test-only counter in cache state (#3339-6bf9).
- MCP worktree listing tests run the same listing path as production, retaining the CLI response and subprocess bounds without test-only timing collection (#3339-6bf9).
- Repeated the native Windows 11 ConPTY hook probe with BEL and ST and inherited and piped stdout; OSC arrived unchanged in all four cases (#2631-1f9f).
- Pane tab liveness tests use the shared IPC fixture instead of replacing both invoke layers (#3307-3a21).

### Added
- Configure an ego executable for an isolated desktop verification instance without changing the daily profile (#3420-9376).
- Show a single attributed receipt when an AI Chat suggested reply is accepted; a second device cannot submit the same offer again while the connection owns it (#3421-8982).
- Open an existing terminal or file preview from an AI Chat intervention request, then return to the request to mark it Done or Skip (#3422-1dd8).
- AI Chat shows what to set up before the first successful reply (#3416-ebc5).
- Automation rows show two upcoming local times, the latest saved outcome and any confirmed notification channels (#3417-7dcf).
- Background activity shows where work came from and opens the exact saved run or session (#3418-d1f9).
- Review and remove selected merged worktrees from the desktop Tools menu, command palette, or repository menu. The review explains why checkouts must stay, and a native confirmation lists the selected paths before archiving (#3406-d8e7).

### Fixed
- Show Needs you for Claude and Codex startup confirmations and name the dialog kind in managed-parent notifications; keep the existing managed-child answer policy unchanged (#3428-ff2a).
- Closing a running AI Chat tab closes it immediately and stops that conversation's turn without disconnecting other chats; saved history remains available to reopen (#3238-0438).
- AI Chat shows Pause pending while a running tool reaches the pause boundary instead of leaving the status as Working (#3238-0438).
- Show Needs you for Claude and Codex startup confirmations, including hook review, and name the dialog kind in managed-parent notifications; keep the existing managed-child answer policy unchanged (#3428-ff2a).
- Settings dropdowns keep showing the saved choice when their option list reloads; the dictation input device no longer shows System Default while a microphone is configured.
- Keep AI Chat attached when a same-conversation refresh arrives during opening, so mobile controls and suggested-reply receipts remain live (#3421-8982).
- Configure ego in the setup checklist opens the existing settings flow instead of attempting to save a detected path from a browser (#3416-ebc5).
- Show account-selection guidance in AI Chat setup when ego cannot list models without a selected account (#3416-ebc5).
- Claude terminal questions and permission requests no longer raise Input while an unsent draft prevents answering (#3427-d556).

- Wire AI Chat Steer to local-owner-only cancel-then-replacement, and let Resend retry a refused replacement without cancelling the settled turn again (#3238-0438).
- Keep quoted answer markers visible in CLI tool results without labeling them as assistant replies (#3425-54b0).
- Keep a mobile request link focused on its conversation while shared chat selection loads, including matching owner refreshes during attachment (#3420-9376).
- Share an in-flight conversation reopen across desktop and phone so concurrent resume requests cannot disconnect each other (#3420-9376).
- Open the exact AI Chat request from Needs you or a phone notification, and show a receipt when that request has already been answered (#3420-9376).
- AI Chat shows whether a mid-turn correction is queued, delivered in the running turn, or not delivered with a Resend action. Stop leaves the draft in place (#3419-ac4b).
- Open or save selected result files from cards beneath chat replies (#3423-bfc7).
- Open or save selected result files from cards beneath chat replies, including PDF previews on supported phone browsers (#3423-bfc7).
- Show selected screenshots and diagrams inline in AI Chat and Terminal Chat, with captions, an enlarged preview, and a local screenshot review action (#3410-3e97, #3411-b6e2, #3412-ee89, #3413-b929, #3414-82a9).
- Review and remove selected merged worktrees from the desktop Tools menu, command palette, or repository menu. The review explains why checkouts must stay, and a native confirmation lists the selected paths before archiving (#3406-d8e7).

### Fixed
- Windows agent hooks send state to their configured app instance instead of always attempting the default pipe (#3415-4632).
- Terminal Chat explains when an image marker in a retained reply has no image to open (#3413-b929).
- Indent Needs you, Active, and Delivered under the sidebar section heading and indent their rows one level farther (#3352-3232).
- Session Chat reads from the remote daemon even when the terminal is outside registered repositories (#3167-9554).
- Stop the Linux Files panel from repeatedly refreshing and flickering when an unchanged folder is read (#171, #172).
- The download page no longer shows a stale beta label when GitHub is unavailable, and lists Linux ARM64 alongside x86_64. The sidebar guide explains where to find live agent work and where to find its history (#3361-6e48).
- The release notifier trims surrounding whitespace from the Discord webhook setting and reports malformed URLs without printing the secret.
- Automatic archive leaves a worktree in place while another TUICommander host has a live terminal or agent in it (#3363-9b79).
- Neutral workflow runs can cap story creation, worker launches, and loop iterations independently across child publications and fan-out (#3408-1a4b).
- Neutral workflow inspection reports ledger-owned ACP connection, session and generation bindings for external conversation consumers.
- External workflow consumers can request terminal workspace release backed by exact managed-worker exit receipts.
- Workflows can stop one exact worker attempt before cleanup and receive replayable proof of process exit with its retained report (#3407-3c94).
- The phone has a compact **Needs you** list that opens waiting sessions and workflow approvals and shows read-only manual checks and Fabbrica requests from the shared attention feed (#3352-3232).
- MCP discovery keeps flat schemas for session, agent, repository, UI, and browser tools while the server validates action-specific arguments before dispatch (#3334-ee03).

### Fixed
- Urgent local owner mail interrupts a busy AI Chat peer and sends the replacement after ACP cancellation (#3238-0438).
- Exercise task polling and late caller binding through the public MCP `task_get` action in regression tests (#3334-ee03).
- Restore Linux Clippy for the Ego settings replay fixture without changing macOS Python discovery (#3409-2799).
- Pace GitHub PR event subscription creation and cleanup through the shared GitHub REST budget (#3280-af72).
- Identify the agent that holds each account in the status-bar quota overview.
- Show why automatic archive kept a merged worktree without recording a durable Keep for a transient refusal (#3363-9b79).
- Show remote manual QA checks in Agents Needs you and open the story on its owning connection (#3405-6246).

- The bell counts unopened system errors as well as an unopened app update; opening an error clears its badge without removing its history. The Workflows filter attributes progress to the run that launched the worker, even when runs share a repository or use linked worktrees (#3361-6e48).
- Keep coordinator groups in Active without fading the coordinator after its own turn when workers are still active or need attention (#3403-e7ea).
- Keep idle ego terminals ready for queued input when another agent posts a legacy hook state (#3404-5c9e).
- Forward cancellation for in-flight MacControl batches and report errors without replaying the batch (#3271-6251).
- Avoid copying the retained workflow ledger for each native step admission in long-running workflows (#3401-2332).
- GitLab issue triggers can continue past a full tick of tied timestamps on servers with keyset pagination. Offset-only polls report when a full tick at one timestamp may hide rows (#3402-78ca).
- Workflow loops take the failed edge when their body cannot resolve an input, and a model tool call refused for concurrency does not leave a pending intent that blocks its parent (#3365-c550).
- GitLab workflow polling skips rows with invalid timestamps, retains the first page's baseline generations without starting runs, and rejects bindings with a resource prefix for the wrong event kind (#3362-685e).
- Keep existing terminal sessions on transient resize or listener errors and handle command blocks and clipboard notices once in split panes (#3366-4cc7).
- Preserve terminal drafts closed before loading, prevent file uploads from crossing conversations, and keep sent reply choices locked after a row remount (#3367-4711).
- Automatic archive honors a Keep committed while it waits for the Git lock. Keep rejects a moved or replaced checkout and reports a busy repository without blocking Keep in other repositories (#3363-9b79).
- Disconnect prevents retired remote handshakes from changing connection state. Cancelled remote mail releases its pending acknowledgement, and a timed-out HTTP config save still applies runtime effects if it commits (#3370-8c6a).
- Keep mobile session state and desktop completion receipts from moving backwards, and send mobile draft edits in order before submitting (#3364-116e).
- Keep desktop question actions available when the backend lifecycle is waiting for input (#3368-86e1).
- Prevent duplicate outside-request answers, release detached canvas observers, ignore stale Browser tab navigation errors, and stop sidebar resizing when the Agents section closes (#3369-a3c3).
- Retry incomplete legacy configuration copies, preserve concurrent TOML bridge saves detected during an edit, and keep foreground agent detection independent of config writer locks (#3371-ca3a).
- Match Codex paste framing for emoji across submit paths, and tell event subscribers when a closed terminal's peer is removed (#3372-ee44).
- AI Chat and terminal answer text no longer leave the hollow reply bullet attached to an answer (#3304-51cf).
### Changed
- MCP session actions use typed input for session lookup, inventory, output paging, suspension, wait, and submission without changing their wire format (#3334-ee03).
- MCP agent spawn uses the already-decoded action to build the launch request (#3334-ee03).
- MCP peer registration, listing, sending, and inbox reads use the decoded action fields (#3334-ee03).
- MCP discovery projects the action contract separately from workflow display notes, and repository settings dispatch uses typed input (#3334-ee03).
- Session suspension, work-start readiness and question/error badges consistently follow backend activity; mobile shares the same shell busy hold and status labels (#3380-b87e).
### Changed
- Keep GitHub pull request event streams off by default. Enable them in All settings (Expert) after GitHub grants preview access (#3280-af72).
- Workflow preview reports missing required activity inputs instead of offering an effect intent, and uses the execution defaults (#3378-6daf).
- Workflow history stays readable when failure diagnostics are reworded (#3379-242d).
- Remote peer search keeps reachable peers without waiting separately for each slow host. ACP event pages no longer copy unused payloads under the journal lock (#3388-8b97).

- Workflow authors can choose `native.story.cohort.created` v2 to avoid duplicating the full story roster in every fan-out item. Existing v1 workflows keep their receipt shape (#3389-2ebc).

- Merge & Archive leaves the local branch and worktree untouched when GitHub cannot merge the reviewed pull request head.
- Mobile session cards, detail screens, and list counters consistently label sessions waiting for input as Awaiting (#3394-3bae).
- The pinned Agents section and Rich repository tree use the same session relationships to group workers, without hiding agents when their parent links form a cycle (#3352-3232).

## [2.1.4] - 2026-12-06

2.1.4 is the first release after 2.1.2: it also ships every change listed under 2.1.3, which was not published.

- Fixed Needs you to include error agents alongside questions in the pinned sidebar, repository counts and jump shortcut; removed the duplicate banner without restoring the retired toolbar pill (#3393-b53a).

- `make dev` serves a frontend bundle built from the same commit as its backend and prints that commit, so a landing on master no longer changes the UI of a running app whose backend is older. Live-reload UI work uses `make test` or `pnpm dev` (#3350-428b).
- Workflow verification steps run the checks a repository declares in `.tuic/checks.toml`, for repositories opened in TUICommander; an undeclared check name is refused and named (#3331-da82).
- Bound Parquet gzip, Zstd and Snappy page decompression to the header size and a 128 MiB page limit (#3357-ac93).
- The MDKB dashboard refreshes in place when switching repositories during maintenance instead of leaving its actions stuck on Running (#3358-65ea).
### Fixed
- Codex terminal input counts emoji as one character when deciding whether to wrap text as a paste, consistently across direct input and queued commands (#3376-7188).
- Mobile AI Chat labels direct sends as Send, including while cancelling, rather than Queue (#3387-b3f9).

### Changed
- Remove unused client retention triggers, config command aliases and retired cleanup/plugin UI scaffolding; archive retention remains backend-scheduled (#3382-0561).
- Managed agent launches use typed process requests behind the existing MCP/HTTP API, with shared lifecycle helpers owned outside the transport adapters.
- Session suspension, work-start readiness and question/error badges consistently follow backend activity; mobile shares the same shell busy hold and status labels (#3380-b87e).
- Only the profile workflow owner starts automatic worktree cleanup, archive retention and GitLab workflow polling; standby processes start them after taking ownership (#3395-1cb2).

### Fixed
- Managed ego children can stay at an idle composer while background work runs without being reported or reprompted as stopped (#3360-2a77).
- Make discovery secrets independent of session names, and fail E2E runs on cleanup errors while still disposing every acquired resource in reverse order. (#3325-f618)
- GitHub event hints, remote event mirrors and MCP HTTP replies share bounded SSE decoding, preserving multiline data and chunk-split UTF-8 consistently (#3377-3b78).
- Simplify repository maintenance by checking recorded replay traces directly, exposing new product scripts to Git, and removing the paused test audit snapshot (#3385-ed36, #3386-1cb1, #3391-cf53).

- Routine child idle events stay in the parent agent's inbox without starting another model turn (#3359-7e4d).
- Repository names in Agents rows use the same repository or group colour as the repository list, including theme-aware shading for light themes; branch names and uncoloured repositories keep their muted style (#3398-42ee).

- The toolbar bell is now a history and system timeline: one line per event grouped by day, with All/Agents/Workflows/Git/Plugins filters, search and a repository chip. The badge counts unopened app updates and unacknowledged system errors, not history; opening an error clears its badge without removing its row. The WAITING ON YOU section, the Needs-you toolbar pill, the Progress row and dismiss buttons are gone, and the sidebar Agents section stays the only live surface. Finished runs show the agent's latest `done` text; blocked and delegated progress entries, workflow run outcomes and live workflow step progress are rows; closed terminals keep their rows for `retention.timeline_days` (30) (#3361-6e48).

- The coordinator group arrow in the Agents section points down when open instead of left.
- The Needs you, Active and Delivered headings in the Agents section fold their block. A folded heading keeps a summary: Needs you counts per kind (waiting agents, reports, checks, pull requests), Active counts blocked (bold red), working and idle agents. The fold lasts for the session; headings stay pinned while the list scrolls.
- The markdown tab's review-agent picker lists each sub-agent under the agent that spawned it (`↳`) and marks the agent that opened the file.
- The terminal also hides a 💬 answer marker that an agent writes after prose on the same row; code blocks and prompts keep it as text.
- Needs you shows one row per repository: its most urgent pull request, the number of others, a count per reason and the oldest age. Repositories and pull requests are ordered by who must act (you review, then you fix, then you merge), then by age. A pull request opens in its repository's GitHub panel next to the sidebar, expanded, instead of a popover in the far corner. The selected agent row uses the tree's neutral highlight without the blue bar.
- The Agents section uses the repository tree colours: an idle agent is green and a delivered turn is the unseen purple, so the same state no longer shows two colours.
- The agent usage badge shows "waiting for auth" instead of "auth invalid" when the usage API rejects a login. Reads resume when the agent renews its credential, which often happens moments after a fresh launch.
- MCP batch guidance now distinguishes TUICommander server tools from client-local tools, which must be called directly (#3397-bb87).

- Clicking a suggested reply in Terminal Chat sends it instead of only filling the composer; Alt+click still fills the composer to edit it first.
- The Agents section says "1 worker" instead of "1 workers", and a folded coordinator labels its worker counts ("· 1 working", "· 1 blocked") instead of a bare dot and number.
- An agent with an unread report that is running again shows a compact "unread" badge next to its name instead of a purple dot; a narrow sidebar shortens it to "UR" so the name stays readable.
- The Tasks detail Fields block is a compact property list: names in a narrow column, compact controls, Save and Cancel only on an edited field, and "No choices" instead of an empty list box when a provider offers no assignees or labels.
- An agent whose turn ended while it still runs background work (ego subagents and background execs) shows as working in the background instead of idle, and is not marked delivered until that work ends.
- The list/detail splits in Tasks, Plans and Stories and the Workflow designer inspector have a draggable divider (arrow keys too) and reopen at the last width. The Tasks detail shows its loading and empty states in the middle of the pane.
- The PR review workflow status line uses the panel's small text and the Open run button the panel's compact size. In the Tasks detail, Review with workflow and the action row (Close, Start work, Copy branch name) use the same compact size as the header buttons.
- Plans and Stories no longer fails as a whole when a story depends on one the backend archived or deleted; that dependency counts as met.
- Story, workflow, and GitHub merge RPCs expose machine-readable error codes separately from display text over desktop and HTTP (#3306-8311).

- The `voice` MCP tool now derives its advertised actions and private validation from the same input type used by its handler (#3334-ee03).

- Test harnesses reject empty E2E selections and missing comparison scenarios. Shared frontend fixtures fail on unknown IPC commands, and retired opt-in browser fixtures and their runners are removed.
- Design Mode switches live chat updates to the selected agent without waiting for the previous agent's long poll; hidden Chat views cancel their server wait.
- The Design Mode first-launch regression now injects discovery results instead of scanning the host process table.
- AI Chat task-list replies now offer local checkbox choices and a single Send choices action on desktop and mobile (#3353-3adb).
- Reply marker consumers share answer/list grammar and a conformance corpus, including numbered lists and small-circle bullets (#3304-51cf).
- Closed terminal sessions release their prompt draft owner after its pending save completes (#3343-b87a).
- Workflow actors reuse verified run projections, read bounded event pages and wake only the affected run unless a resource is released. Prepared effects retain publication pins instead of repeated publication bodies.
- Start saved GitLab workflow triggers from bounded outbound polling of installed projects (#3332-90b7).

- Remove the unused tracked-mail pilot and its empty legacy table (#3340-d12b).
- GitHub.com PR monitoring can use native event streams for preview-enabled accounts, with a state reread on reconnect and automatic polling fallback. Generic provider request origins and response/refusal conversions no longer depend on the GitHub adapter (#3280-af72, #3302-838e).

- Mobile unseen badges now follow backend completion receipts, so opening one cycle does not hide a later completion (#3281-3a0d).

- A slow launch setup script no longer blocks unrelated worker receipts or launch reads; duplicate launch requests still create one child.

- Workflow and automation launches now use a shared typed application service instead of transport requests.
- Development evidence, mockups and manual-check ledgers now live in the ignored local story store instead of the product tree. The README and website share one screenshot.
- Remove from Split now keeps the terminal's existing PTY session and scrollback instead of starting another shell.
- Remove the retired AI Chat prompt queue API, snapshot state and composer controls. Busy prompts still go directly to the agent; Stop, tool cancellation and parked drafts remain.
- PTY state tests share session setup, and a recorded busy transition now checks that mail wakeups do not write into an active composer.
- PTY agent-turn and question tests now live in subject modules; the remaining core test file stays below 12,000 lines without changing its test assertions (#3310-d20c).
- Secret-mask concurrency tests use a deterministic rendezvous instead of a large, speed-dependent workload. Git listing tests reuse the existing branch-verdict fixture (#3326-09f2).

- PTY replay traces now store state changes instead of repeated snapshots. Recorded question and approval flows have independent expectations, and tests no longer pin copied tool prose or source spelling.
- Worktree Keep is now shared by the backend across views and restarts. Automatic archive and retention no longer depend on a client refresh, and all post-merge dialogs use the same backend cleanup steps (#3282-afeb).
- The sidebar has a pinned **Agents** section above the repositories with the agents of every repository in three blocks: **Needs you** (waiting agents, manual checks, workflow questions, Fabbrica items, pull requests that need you, unread reports), **Active** (coordinators with their workers) and **Delivered**. It collapses to one summary row and has a resizable height. It replaces the Waiting on you strip in Plans and Stories; the bell's waiting entries now open the section.

- Worktree content search now finds changed files with newlines in their names.

- An AI Chat reaction waiting for acceptance no longer blocks reactions in other sessions.

- A recorded Discussion question now runs even if the submitting client disconnects.

- MCP tool discovery no longer reverts to stale workflow or automation definitions when updates overlap.

- Killing an AI Chat connection now releases its MCP link and stops its pending tool calls.

- Refreshing one GitHub repository no longer clears access errors for other monitored repositories.

- The GitHub poll no longer asks for merge state, checks and review threads of closed pull requests, which nothing shows. The poll request takes about half the time, and fewer polls hit the GitHub 10-second timeout (502).

- Automatic archiving of merged worktrees no longer asks GitHub again, every 10 minutes, about a branch tip already proven merged. A removal check still asks GitHub fresh when no merged pull request is known for that tip.
## [2.1.3] - not published (shipped in 2.1.4)

### Breaking changes

- On first launch, TUICommander removes the legacy databases without migrating them. Back up the application data directory before upgrading if you need to keep native stories, workflow drafts, or history.
- AI Chat requires an agent that supports ACP v2.
- The terminal emulator now handles Kitty keyboard flags. Integrations must stop calling `get_kitty_flags` and `GET /sessions/:id/kitty-flags`.
- Antigravity CLI replaces Gemini CLI. Settings saved under `gemini` are removed.
- Managed agents no longer use the `land`, `push`, `tag`, `children` or `progress` capability flags, the Git shim, or `TUIC_CAPABILITIES`.

### New features

- AI Chat adds pasted image previews, a fresh start that keeps prior messages visible, and a saved Master prompt for new conversations.
- Browser tabs open addresses from the command palette and can download Chrome for Testing when no supported browser is installed.
- The Workflow Designer adds a graph editor, dedicated input and return tables, and live inspection of runs and approvals.
- The toolbar adds a global Markdown scratchpad and a Needs you menu for agents waiting for input.

### Fixes

- AI Chat tracks prompt delivery on desktop and mobile, preserves failed sends for retry, and recovers after falling behind on updates.
- Terminal Chat keeps suggested replies in the composer, and terminals restore Kitty keyboard input and support more terminal status and keyboard sequences.
- Worktree cleanup recognizes submodule commits already protected by a branch in the main checkout.
- Restore Windows desktop and daemon compilation and give macOS packaging time to finish after a cold build.

### More changes

- Reply directly to a Progress report from any repository. Explicit yes-or-no questions offer both actions, and failed drafts remain available to retry.
- Push-to-talk opens the microphone before loading the speech model, so it captures speech while the model loads.
- The quota badge keeps the last reported credits visible through transient read failures.
- Terminal search stops pending smooth scrolling before showing the selected result.
- Worktree cleanup recognizes squash and rebase merges by their content. Newly allocated worktrees have a five-minute grace period and fresh branches are no longer marked as merged.
- Repository refresh applies adopted changes together, reducing interruptions to terminal input and rendering.

- Terminal Chat now shows its green answer rail when a `💬` marker appears anywhere in an assistant answer line, and hides the marker. Chat copy keeps markers in code and quotations.

- AI Chat shows pasted images inside your message bubble, above the text, instead of an image count. Images the agent echoes back in the message also stay after a reload.

- New AI Chat conversations apply the saved Master prompt even when opened without custom launch options.

- Right-clicking an embedded browser page in a split pane opens only the browser menu, not the terminal menu.

- Desktop and mobile AI Chat show one outgoing bubble with inline **Sending…** until the host confirms the submission. A delivery warning appears after 30 seconds if confirmation is still missing.
- Workspace Delete warns about open terminals or agents instead of blocking an otherwise safe deletion. Confirming closes the reviewed sessions before removing the workspace.

- The integrated Browser tab no longer advertises passkey or security-key support when it cannot show the native sign-in prompt. External browsers are unchanged.

- Sidebar: the **Merged** badge opens the existing cleanup workflow even when it wraps to a second line.
- Archive workspace: a worktree no longer reports submodule commits as "not on a remote-tracking branch" when the main checkout's submodule already holds them on a branch. This blocked **Delete** in every worktree after a submodule update.

- Terminal Chat clears a stale Pending bubble when an older host attached a child-idle notice to the submitted prompt. The transcript stays intact and Chat does not send the prompt again.
- Mobile AI Chat keeps pending and refused sends when you switch tabs. On desktop and mobile, each held send waits for its own admission result; withdrawn sends can be retried explicitly.

- AI Chat shows **Stopping…** while waiting for cancellation to settle on desktop and mobile.
- Mobile terminal CLI: Steer sends the selected supported queued prompt now without clearing the other prompts.
- Terminal log: widening and growing the terminal after wrapped output no longer replays already logged rows.
- Browser MCP tool: `errors` is accepted. The tool already handled it, but its published action list refused the call.
- Git Branches: native tooltips and age labels show valid commit dates instead of losing them or showing `Invalid Date`.
- AI Chat: reuse a conversation already attached to the same connection without clearing its visible history or replaying it again.
- AI Chat: a late pause receipt no longer puts a turn back into “pause pending” after it has already paused.
- MCP: Cancellation notifications no longer produce JSON-RPC replies. An already-running tool call still returns its own outcome; the notification does not stop upstream work.
- Manual PR reviews: MCP callers without a workflow binding get a typed refusal that points to **Review with workflow** in the PR details.

- Managed Codex terminals no longer type automatic mail, lifecycle notices, or background completions into the composer. Mail stays in the inbox, and Compose shows background completions as held even if a different agent takes over the terminal. Explicit submits still work.
- AI Chat: on desktop and mobile, Session settings label the Fast and Ultrafast variants advertised by the current conversation.
- Terminal Chat: suggested replies fill the composer without sending on desktop and mobile web; Markdown file links on mobile open in the session file viewer.
- AI Chat: the context indicator below the composer shows the percentage of context still free instead of the percentage used.
- AI Chat: context details and reset actions share one popup, and goal details can be collapsed without stopping the goal.
- AI Chat: **Fresh start** opens a clean context and displays prior messages above a dated divider without sending them to the new session.
- AI Chat: the activity status stays on **Working…** while a turn runs a tool; the tool name stays in its transcript entry.
- Code editor: a **Markdown** button opens the rendered view of a saved Markdown file without closing the editor.

- MCP: `batch` reports that meta-tools must be invoked directly, instead of naming a dispatcher the caller did not use.
- AI Chat: **Retry now** skips the provider wait without sending the message again.
- Pull requests: the review workflow has its own row in the narrow popover.

- Workflows: approval dialogs are twice as wide on desktop and still fit narrow screens. Run graphs support mouse and touch panning, wheel and pinch zoom, and clearer scrollbars.

- MCP upstream proxy: `search_tools query=<server>` finds that upstream's tools (`maccontrol` returns every `maccontrol__*` tool), and the words of an upstream tool name rank it (`list windows` finds `maccontrol__list_windows`). A stdio upstream whose process exited (a crash, or SIGTERM after its app was reinstalled) is restarted by the next call to it instead of answering "process is not running" until its `enabled` setting is toggled; restarts stay limited to one every 5 seconds and the circuit breaker still stops calls to an upstream that keeps crashing.
- MCP upstream proxy: a failed HTTP tool call is no longer resent during session recovery. Disabling a stdio upstream stops an in-flight call and its process tree. Long stderr lines are truncated in logs and error details.
- Terminal Chat view: a one-line status message from the agent no longer leaves a blank line under it; its hidden Copy actions appear over the message on hover. While the agent works, its latest status line stays plain text and no longer jumps into an indented answer card and back at each tool call; the card appears when the turn ends or the text marks an answer.
- MCP: `repo action=list` reads each repository of a remote connection from its daemon (branch, status, worktrees), so a remote repo no longer shows as `not-git` with a local `worktree_error`, and agents on the desktop see its worktrees. A disconnected daemon gives `status: "unavailable"` with `remote_error`.
- Terminal file links: editor tabs for files outside registered repositories stay in the repository where they were opened.
- Mobile AI Chat: the model, reasoning and mode summary below the input opens Session settings, so the phone can change the ego model of the current conversation; the summary shows the new model after ego accepts it.
- AI Chat: a window whose stream falls behind the 1024-event ACP journal (a phone in the background during a long turn) no longer stops at "Missed part of this conversation" and "Not receiving updates". It reloads the connection snapshot and open questions, marks the missed part in the conversation, and keeps receiving live updates without **Recover**, so the shared ego process and the other windows' turns are left alone. **Recover** remains when the reload fails.
- Command palette: an address typed with or without its scheme (`github.com`, `localhost:5173`, `https://example.com`) offers **Open … in a Browser tab** as the first entry, so Enter opens it. Words and commands get no such entry; browser and phone clients, which have no Browser tab, never show it.
- Browser tab: resizing a visible page stops the old screencast before Chromium applies the new viewport and starts a fresh stream. The canvas keeps the last frame until a replacement is ready. Viewport update failures are recorded in the app log.
- Browser tab: TUICommander's own interface (its server port, or the dev server in a development build, on a loopback host) no longer opens in a Browser tab. That page is a full client and resized every visible terminal to the tab's size. The address bar shows a notice, an agent `browser open` or `navigate` gets `browser_self_reference`, and a link into it returns the tab to a blank page. A tab whose page was closed (for example by an agent's `browser close`) shows **This page is closed** with **Open again**, instead of a live-looking page that ignores every click.
- Browser tab: with no Chrome, Edge or Chromium installed, the tab offers **Download Chrome for Testing**. After consent it downloads the Stable build for the platform from Google's official list (macOS arm64/x64, Linux x64, Windows x86/x64) with a progress bar, unpacks it with symlinks and executable bits kept, and installs it atomically, so a partial download is never used; older versions are removed. An installed browser or `TUIC_DESIGN_CHROME` always wins.
- Worktrees: the archived-worktree retention sweep also removes an expired archive whose remaining ignored files are byte for byte the files at the same paths in the main checkout (a normal copy, or a clone rewritten with the same content). The comparison runs only for a file that is not an unmodified copy-on-write clone, compares the size before the content and stops at the first file that differs or that the main checkout does not hold; such a file still keeps the archive. **Show archived worktrees** lists files identical to the main checkout on their own line.
- Content search: a linked worktree no longer builds its own full index. The main checkout is indexed once, and each worktree indexes only the files that differ from it (branch commits, its uncommitted and untracked files, and the main checkout's own uncommitted files); deleted files are hidden. Results rank as one corpus, and the memory budget counts each overlay by its own size.
- Sidebar: the active tab stays visible in the branch's tab list. Its branch group turns into a quiet card, the branch row gives up its own tint, and the tab gets a stronger tint with the accent bar that marks the active tab in the tab bar. The status dot keeps the agent state.
- Agents: a busy parent no longer receives idle, awaiting-input or report notices for a child that was closed or exited, and repeated identical notices of one child wait as one. Any mail from a child to its parent, except a typed `progress` report, now counts as the child's report, so a child that sent `REPORT …` gets no `ended_without_result` reprompt (#3240-b1af).
- Worktrees: the archived-worktree retention sweep also removes an expired archive whose only other ignored files are unmodified copy-on-write clones made by worktree warming (for example `.mdkb`). TUICommander asks the filesystem whether each file shares all its blocks (APFS private size on macOS, shared extents on Linux); a modified clone, a compressed file or an unknown filesystem still keeps the archive. **Show archived worktrees** lists such clones on their own line (#3257-ee56).
- Dependencies: Tauri 2.13.0 (tauri-build 2.8.0, tauri-runtime-wry 2.13.0, wry 0.58.2, tao 0.38.0, muda 0.22, tray-icon 0.27) on gtk-rs 0.19 and webkit2gtk 3 on Linux, with the npm `@tauri-apps/api` and `@tauri-apps/cli` 2.13.0 (exempted by exact version from the seven-day pnpm release age until 2026-12-05). Two crates have no release on gtk-rs 0.19 yet, so they are vendored as temporary forks with a minimal delta: the native file-drag crate (`drag` 2.1.1, gtk 0.19 and one glib import) and the dialog plugin (2.8.4, rfd 0.18 instead of 0.17); the direct rfd dependency is 0.18 too. Both forks go away when upstream releases. Notable upstream changes: on macOS and Linux the app loads at `tauri://localhost/` (with a trailing slash); Linux Cut/Copy/Paste menu items run through GTK instead of libxdo; macOS memory leaks in custom URL scheme handlers are fixed (wry); the Windows event loop no longer freezes waiting for a proxy event (tao); MSRV is 1.92.
- AI Chat: an ego that advertises MCP-over-ACP (0.4.25 and later) reaches the `tuicommander` MCP server on the ACP connection itself (`mcp/message`), with no bridge process, listener or token; other agents keep stdio through `tuic-bridge` or the opt-in http listener. Cancelling a turn stops its running TUICommander tool calls (#3255-b9ed).
- AI Chat: ego reaches the `tuicommander` MCP server over MCP-over-ACP (ego 0.4.25 and later) or, for an older ego, over stdio through the installed `tuic-bridge`, with no network listener. The opt-in loopback `http` listener, its per-connection bearer credential and the `ai_chat_mcp_http` setting were removed (#3341-0099); a `config.json` that still contains the key loads normally and drops it at the next save.
- Design Mode: the extension sidebar uses TUICommander's look in dark and light (following the browser): a header with connection state and repository, Picks and Chat tabs, numbered pick cards with source location, DOM path and collapsible raw data, and a Send button that counts the commented picks. Host access moved behind the header settings icon (#3256-f96b).
- Dependencies: Tauri 2.12.7 (wry 0.57.4, tao 0.37.3) and the latest plugin releases: notification 2.8.1, dialog 2.8.4, opener 2.7.3, single-instance 2.5.5, deep-link 2.6.3, global-shortcut 2.4.1 and the updater JavaScript package 2.14.1. On macOS a restart after an update relaunches the app through LaunchServices and no longer takes focus; a global shortcut handler can no longer deadlock the app; a frontend channel keeps delivering messages after one handler throws.
- AI Chat: ego reaches the `tuicommander` MCP server over the standard `http` transport with a per-connection bearer token on a loopback-only listener, instead of MCP-over-ACP. A request without a live token gets 401, and the token is revoked when the connection ends (#3236-3918).
- AI Chat: read the ACP v2 standard updates: notice cards with their action, replayed durable cards, plans per plan id, child tasks as chat activity, compaction as a card in the same conversation, and whole-message replies (#3233-fb60).
- AI Chat: an ACP v2 permission request shows its title, its description and what it is for (the tool call, or the command with its working directory). A permission the agent withdraws closes its card instead of staying on screen (#3235-21b5).
- AI Chat: speak ego's shared extension standard (`it.straus.ego/` metadata keys, `_it.straus.ego/` methods, numeric error codes with `data.kind`) and opt in to session fork. Missing, held and uncertain sessions are recognized by the agent's error code and kind, never by the message text (#3231-51f9).
- AI Chat: prepare for ACP v2 tool calls. An edit lists its changed files (and the patch when the agent sends one), a command shows its live output in a terminal frame that keeps the newest 256 KiB, a running command that allows it has a **Stop** button that stops that command alone, and paused and cancelled tool calls are named (#3234-79c8).
- AI Chat: the ACP client uses agent-client-protocol 5.6 with protocol v1 behavior unchanged; disconnecting during a turn now cancels the running prompt (#3227-d375).
- AI Chat: the ACP client now speaks ACP protocol v2 only. A turn ends when the agent reports idle (not on the prompt response), each prompt carries an idempotency key, reopening a tab resumes the session with a replay from the start, and notices, plans per id, whole-message updates, subagent progress and in-session compaction use the standard updates. Automatic compaction no longer opens a successor tab (#3228-4000, #3229-0e35, #3230-e201, #3232-32c4, #3233-fb60).
- AI Chat: a message sent while ego works goes to ego at once and joins the running turn (ACP v2); the client keeps no prompt queue and no longer steers through ego's v1-only extension. An explicit retry resends the submission's idempotency key, so ego never inserts a message twice; a message ego refuses to take into a running turn shows the refusal (#3230-e201).
- AI Chat: a replay cut short before `replay_complete` keeps the history that arrived and marks it incomplete; a fork's child arrives with its replayed history instead of a client-side copy; compaction keeps the conversation's id; a v1 agent is refused as an unsupported protocol (#3232-32c4, #3228-4000).
- AI Chat: while ego is still measuring a new or resumed session, the settings row shows **Settings loading…** until ego's single settings update arrives, and **Settings unavailable** with ego's reason when measurement fails (#3237-f0e5).
- AI Chat: Telegram replies and one-shot ACP answers end on the agent's idle, not on the prompt answer; the ACP test fixtures are rebuilt from recorded ego 0.4.23 v2 sessions (`scripts/acp-fixtures/`) (#3237-f0e5).
- Agents: a busy parent no longer receives idle, awaiting-input or report notices for a child that was closed or exited, and repeated identical notices of one child wait as one. Any mail from a child to its parent, except a typed `progress` report, now counts as the child's report, so a child that sent `REPORT …` gets no `ended_without_result` reprompt.
- Worktrees: the archived-worktree retention sweep also removes an expired archive whose only other ignored files are unmodified copy-on-write clones made by worktree warming (for example `.mdkb`). TUICommander asks the filesystem whether each file shares all its blocks (APFS private size on macOS, shared extents on Linux); a modified clone, a compressed file or an unknown filesystem still keeps the archive. **Show archived worktrees** lists such clones on their own line.
- Dependencies: Tauri 2.13.0 (tauri-build 2.8.0, tauri-runtime-wry 2.13.0, wry 0.58.2, tao 0.38.0, muda 0.22, tray-icon 0.27) on gtk-rs 0.19 and webkit2gtk 3 on Linux, with the npm `@tauri-apps/api` and `@tauri-apps/cli` 2.13.0. Two crates have no release on gtk-rs 0.19 yet, so they are vendored as temporary forks with a minimal delta: the native file-drag crate (`drag` 2.1.1, gtk 0.19 and one glib import) and the dialog plugin (2.8.4, rfd 0.18 instead of 0.17); the direct rfd dependency is 0.18 too. Both forks go away when upstream releases. Notable upstream changes: on macOS and Linux the app loads at `tauri://localhost/` (with a trailing slash); Linux Cut/Copy/Paste menu items run through GTK instead of libxdo; macOS memory leaks in custom URL scheme handlers are fixed (wry); the Windows event loop no longer freezes waiting for a proxy event (tao); MSRV is 1.92.
- AI Chat: an ego that advertises MCP-over-ACP (0.4.25 and later) reaches the `tuicommander` MCP server on the ACP connection itself (`mcp/message`), with no bridge process, listener or token; other agents keep stdio through `tuic-bridge` or the opt-in http listener. Cancelling a turn stops its running TUICommander tool calls.
- Design Mode: the extension sidebar uses TUICommander's look in dark and light (following the browser): a header with connection state and repository, Picks and Chat tabs, numbered pick cards with source location, DOM path and collapsible raw data, and a Send button that counts the commented picks. Host access moved behind the header settings icon.
- AI Chat: read the ACP v2 standard updates: notice cards with their action, replayed durable cards, plans per plan id, child tasks as chat activity, compaction as a card in the same conversation, and whole-message replies.
- AI Chat: an ACP v2 permission request shows its title, its description and what it is for (the tool call, or the command with its working directory). A permission the agent withdraws closes its card instead of staying on screen.
- AI Chat: speak ego's shared extension standard (`it.straus.ego/` metadata keys, `_it.straus.ego/` methods, numeric error codes with `data.kind`) and opt in to session fork. Missing, held and uncertain sessions are recognized by the agent's error code and kind, never by the message text.
- AI Chat: prepare for ACP v2 tool calls. An edit lists its changed files (and the patch when the agent sends one), a command shows its live output in a terminal frame that keeps the newest 256 KiB, a running command that allows it has a **Stop** button that stops that command alone, and paused and cancelled tool calls are named.
- AI Chat: the ACP client now speaks ACP protocol v2 only. A turn ends when the agent reports idle (not on the prompt response), each prompt carries an idempotency key, reopening a tab resumes the session with a replay from the start, and notices, plans per id, whole-message updates, subagent progress and in-session compaction use the standard updates. Automatic compaction no longer opens a successor tab.
- AI Chat: a message sent while ego works goes to ego at once and joins the running turn (ACP v2); the client keeps no prompt queue and no longer steers through ego's v1-only extension. An explicit retry resends the submission's idempotency key, so ego never inserts a message twice; a message ego refuses to take into a running turn shows the refusal.
- AI Chat: a replay cut short before `replay_complete` keeps the history that arrived and marks it incomplete; a fork's child arrives with its replayed history instead of a client-side copy; compaction keeps the conversation's id; a v1 agent is refused as an unsupported protocol.
- AI Chat: while ego is still measuring a new or resumed session, the settings row shows **Settings loading…** until ego's single settings update arrives, and **Settings unavailable** with ego's reason when measurement fails.
- AI Chat: Telegram replies and one-shot ACP answers end on the agent's idle, not on the prompt answer; the ACP test fixtures are rebuilt from recorded ego 0.4.23 v2 sessions (`scripts/acp-fixtures/`).
- AI Chat: typing while the transcript has focus returns to the composer without losing the first character.
- AI Chat: keep the message editor available while a conversation connects, without sending the draft before it is ready.
- Workflows: skip a pull request review when the published branch has moved but GitHub still reports the previous head.
- Agents: add **When to use** notes to saved run configurations and let MCP callers read the profiles before choosing what to spawn.
- Workflows: a "run again or abandon" question after a lost model or script result now shows in the run list and the run view, so the run no longer waits unseen until it expires.
- MCP workflow tool: an invalid action lists every action with its required fields, and run event pages no longer repeat the full publication in every event (a 173 KB PR review page is now 97 KB).
- Workflows: `replay_trigger` without `generation` runs a binding on the latest retained state of one resource, so an operator can triage one issue by hand.
- Workflows: the GitHub issue triage template comments only when the reporter must add information, never promises a decision or names implementation details, and removes the `needs triage` trigger label after it adds `triaged`. A new `remove_label` issue action supports this.
- Managed agents: a terminal wake keeps the full child stop report unread for the coordinator, including the task reference and recovery details.
- Worktrees: Keep snoozes the orphan review for 24 hours for an unchanged checkout, even after restarting the app.
- Worktrees: the orphan review explains when no Git reference protects the detached commit, even when the checkout also has uncommitted changes.
- Plans and Stories: story details show the saved description before the acceptance criteria, without opening Edit.

- The tab bar’s `+` menu checks for agents on the remote repository’s host instead of using the desktop’s installed agents. Terminal remains available while the check runs or if it fails.

- Terminals: release the overscan canvas buffer when a tab is hidden and rebuild it on return without restarting the session.
- Workflow Designer: run graphs open at a readable scale, with wrapped node labels, quieter unvisited branches, and an optional fitted overview.

- GitHub: selecting Auto-heal CI or another PR menu action no longer dismisses the panel before the action runs.

- MCP Settings can create the first run profile for a known agent without opening the Settings UI.

- AI Chat: Send now on a queued text message steers the active turn without stopping it or reordering other messages.

- Tabs: use a shared desktop gutter after the close button in the main tab bar and AI Chat without resizing the button.
- GitHub: keep a dismissed sidebar PR popover closed until you switch branches or reopen it manually.

- AI Chat: show the running tool or delegate count and label the send action Steer when the current turn can accept it.

- GitHub: scroll through the full PR popover in short windows without losing the title or close button.

- Sidebar: align branch and agent timestamps in rich layout.

- AI Chat Settings: expand the prompt editor, show built-in delegation instructions, and recover the default provider catalogue when ego reports multiple matching accounts.

- AI Chat: tabs show their own activity and more of their titles, keep the active underline on hover, and support double-click renaming.

- GitHub: PR and issue badges stay visible after a webview reload while poll rounds fail; the poller replays its last successful lists to a new subscriber.

- Plans and Stories: the dialog uses a three-column layout with a Stories bar for filters and the List/Kanban switch, plan state and actions in the inspector, an empty state, and collapsed empty Kanban columns.

- Terminals: pasting an image into a remote terminal uploads it to the remote host and inserts the remote path.

- Sidebar: detached checkouts can be reattached to a new branch or removed from their row; idle sessions are no longer folded by age.

- Sidebar: parked repositories can be removed from the parked popover without deleting anything on disk.

- Workflow Designer: redesigned Inputs & returns, Preview & runs and Advanced. Inputs, returns and subject are tables with an add row, and a return picks its source in its own row. Runs list on the left, filtered to the open workflow by default (it listed every run in the project); Start run and Dry run open in the right pane; run graph route labels no longer overlap. Advanced uses a section nav, and the Definition JSON editor fills the height with Apply and Revert.

- Workflow Designer: redesigned the Design view. One header row holds the name, a draft switcher and Validate / Save draft / Publish; the left panel only adds steps; Fit keeps nodes readable (minimum 60%) and long graphs scroll; routes start from pills under the selected node; nodes show their name and kind without internal ordinals.

- Prevent stale editor dependencies in development and keep editor load failures inside the affected tab.

- Click the status-bar agent badge to compare remaining quota, resets and reported credits across detected accounts without switching terminals.

- Terminals: use **Remove from Split** in the terminal or tab context menu to keep the session open as a separate tab without resetting the remaining panes.

- Terminal: TUIC answers the Program Status Protocol support query (OSC 7501). Claude Code, Codex and other programs that report their state with OSC 7501 now set the tab state: working is busy, blocked is waiting for you, idle and done are idle, error is an error. The report takes the same path and rank as the TUIC hook markers.
- Terminal: programs that ask for xterm modifyOtherKeys (`CSI > 4 ; 2 m`, e.g. agy) and do not use the Kitty protocol now get Ctrl+Enter, Shift+Enter and other modified Enter, Tab, Backspace and Escape keys as `CSI 27 ; mod ; code ~`; the `CSI ? 4 m` query is answered. Arrows, Home and End are sent as `ESC O A` etc. while a program has set application cursor keys (`CSI ? 1 h`), as ncurses programs expect. PTY captures (`.tcap`, now TUICCAP3) record the terminal's own query replies as a third direction; TUICCAP2 files still decode.
- Terminal: the tab progress bar shows reported percentages only. The activity indicator already shows when an agent is working. OSC 9;4 can still clear the progress bar without a percentage.
- Terminal: a plain OSC 9 notification (`OSC 9 ; text`) is classified like an OSC 777 notification, so Claude's permission notification in that form is no longer lost.
- Terminal: an `OSC 4 ; n ; ?` palette query for the 16 ANSI colours is answered from the active theme; other indexes stay unanswered.
- AI Chat: ego notice cards show again with ego releases that send a notice as `session_info_update` with `_meta.ego.notice` instead of an agent message. Older ego releases that send a card-salience message keep working.
- Terminal Chat view: `PageDown` goes to the end of the conversation and follows new output again, also while Compose has focus. `Cmd+End` in Chat now scrolls the conversation, not the hidden terminal grid. The CLI view and the Markdown viewer keep their own `PageDown`.
- Terminal: the Kitty keyboard protocol works again. A program that enables it (Claude Code pushes `CSI > 5 u`) now gets modified keys in the Kitty encoding, so Ctrl+Enter reaches it as `CSI 13 ; 5 u` instead of plain Enter. The terminal emulator owns the flag stack and answers the `CSI ? u` query.
- GitHub: a **Use gh CLI login** toggle, on by default, in Settings > Git & GitHub > GitHub Authentication, shown when gh is logged in to github.com. When on, the gh login token ranks after `GH_TOKEN`/`GITHUB_TOKEN` and before OAuth, so repositories of organizations that restrict OAuth apps stay visible.
- Markdown viewer: table cells keep ordinary words whole at narrow widths (`Dimensione` no longer splits into `Di/me/nsi/one`). Cells still wrap between words; a table wider than the viewer scrolls horizontally inside its own box, and the page does not get wider. Document tables now take their content width instead of the full viewer width.

- Automations: `close_on_finish` now waits for the run's live managed children. A completed run whose session still has a child that must report closes once the child exits, the agent is idle and its RESULT mail is read. A session that receives input after completion stays open.

- New MCP tool `batch`: send up to 32 tool calls, of any tools, in one request and receive the results in the same order. Each call passes the same checks as a separate call. Orchestrators that message, spawn or inspect several agents in a row need one call instead of many.

- Antigravity CLI (`agy`) replaces Gemini CLI as an agent. TUIC detects it (its process is `antigravity`), launches it with `--add-dir` for session uploads, resumes with `--conversation <id>` or `--continue`, discovers its conversation from `~/.gemini/antigravity-cli/conversations`, installs its MCP bridge into `~/.gemini/config/mcp_config.json`, and can install busy/idle hooks in `~/.gemini/config/hooks.json`. Automatic working, idle and awaiting detection is still experimental.

- Preserve the visible file or folder when reopening the File Browser, including when expanded folders load asynchronously.

- Progress and Discussion are one journal. `Cmd+Alt+Q` asks the agent in a Claude, Codex or ego terminal a side question without interrupting it: a read-only fork of the session answers it from the prompt cache, and the classified answer lands in Progress with a toast; follow-ups continue the thread. Questions you ask the agent directly in a Claude, Codex, Grok or ego terminal, ending with `?`, are filed with their answer when the turn ends; journal answers drop the terminal markers (`💬`, `intent:`, `suggest:`). The list now shows `done`, `blocked`, `question` and `answer` by default; intents, messages and delegations move behind an Activity toggle. "All projects" lists every project's entries.

- A notepad button in the toolbar opens a global scratchpad: one Markdown file (`scratchpad.md` in the config folder) in an editor tab that stays pinned in every repository. Selecting a block offers Add to Ideas and Send to agent.

- The inline File Browser and Git panels now release their views after one minute closed, keeping lightweight navigation state and protecting unfinished edits.

- A cleanup job at startup and once a day deletes closed or dead records past a configurable age (`retention` in `config.json`) and removes stopped instance folders under `instances/`, old captures, unused MCP bridge revisions and the capability and wake files of closed sessions; open records are never touched.

- Selecting a repository hidden by the sidebar filter in Cmd+P switches the sidebar to the unfiltered view.

- The Rich sidebar connects nested child sessions to their parent with a vertical guide.

- Show **Background** instead of idle or finished when an agent is ready for input but still has tracked work running.

- AI Chat shows an italic Processing placeholder as soon as ego dispatches your prompt, then the model's public reasoning in italics until the answer starts. The stored thought stays in the transcript.

- Lazy tool discovery returns multi-action native tools (agent, session, repo, ui) one action at a time, each under its own name (`agent_send`, `session_input`): a search for one action no longer loads the whole tool schema, the matching action ranks first, and a search also returns the schemas the next step usually needs.
- `session input` can wait for a shell command to finish printing and return its output in the same call (`wait_ms`); `agent send` to an unknown recipient lists the peers it probably meant.
- MCP usage statistics attribute bridged clients (Claude Code, Codex) correctly and keep the `tuic` command line and unregistered callers apart.

- **Needs you** pill in the toolbar: shows how many agents wait for you, lists them oldest first and opens the chosen one; closed repositories and an out-of-view sidebar banner point to waiting sessions (Cmd+U follows the same order).

- Cmd+V of a file copied in Finder now reaches terminal agents as Ctrl+V instead of pasting nothing.

- Preserve non-terminal tabs, their order and selection across window reloads, including recoverable unsaved editor drafts.

- Keep tab-scroll arrows opaque so tab titles do not show through their backgrounds.

- Show the cyan PTY-tab underline only on the focused terminal tab, not on inactive PTY tabs.

### Stories

- Plans and Stories defaults to all plans, with optional plan filtering. Connection and backend details are compact beside Workflow and remain accessible through a disclosure.

- Automatically detected Wiz projects use their approved installed connector even when unfinished native plans remain. Native records stay available through the explicit native override.
- The Stories ticker reads the same selected-backend open-story projection as Plans and Stories across all non-archived plans. It no longer infers status from filenames, and clears stale counts on backend failure.

### Workflow Designer

- List active and recent workflow runs, inspect their pinned graphs live, and distinguish execution, approval and resource waits.
- Surface retained approvals in an actionable Markdown dialog with attention notifications, a persistent pending count and mobile push. Answers retain the existing revision and sequence fencing.

- Replace the flat neutral control-node list with a two-dimensional graph, named routes, fit/zoom controls and click-to-connect authoring. Keep node configuration in a separate inspector and search installed catalog activities in the palette.
- Separate Design, Inputs & returns, Preview & runs and Advanced definition workspaces. Typed root interface forms retain the existing neutral draft, validation and publication contracts; preview never starts a run.

- The sidebar, tabs, Activity Dashboard, and mobile badges now use the same terminal activity from the host. Shell output no longer makes an idle agent look busy on mobile or in the dashboard (#3281-3a0d).
- A host that sends no `activity` value (an older TUICommander) makes the mobile app show its sessions as idle, with no awaiting count. A missing value means no decision, and the client does not guess one from the raw fields (#3281-3a0d).
- Completion sounds, desktop activity items and phone pushes now follow one host definition of a finished work cycle. A phone push now also arrives when a long agent turn finishes, not only when the process exits (#3281-3a0d).
- The floating terminal header, the chat busy indicator and the mobile composer use the host activity too. The mobile composer no longer queues a prompt for an idle agent only because its shell prints (#3281-3a0d).
### Community

- Remote worktree refresh follows the daemon that owns the repository ([#152](https://github.com/sstraus/tuicommander/pull/152), thanks to @Aschenbath).

## [2.1.2] - 2026-11-19

### AI Chat and agent spawning

- MCP agent spawn now supports Ego's interactive positional prompt without explicit arguments or a named run profile. Explicit arguments and configured profiles keep their existing behavior.
- AI Chat `/clear` now resets agent context through the New conversation action instead of only deleting the draft. Saved history remains; busy or failed resets keep the draft and attachments.
- AI Chat shows submitted content as Sending before ACP confirmation and retains failed payloads for retry without changing newer drafts. Agent-advertised slash commands are no longer hidden by host names that have no active handler.
### New features

- Prepare native Linux ARM64 desktop deb, rpm and AppImage builds for 2.1.2, with architecture-specific install/update checks. Native package installation and desktop smoke verification remain release gates.

### Fixes

- Repository notifications now share one refresh coordinator and no longer serialize unchanged live repositories during adoption, reducing synchronous work that can interrupt terminal input and rendering.

- Ego terminal quotas keep named accounts separate from other same-vendor accounts and legacy credentials. Active reads and passive updates use the selected connection identity (#3092-e0ee).
- Toasts no longer cover the header buttons of an open dialog such as the Workflow Designer: they move to the bottom left while a dialog is open, and the empty area around them no longer blocks clicks.
- On macOS, an update that unlinks a running native agent executable no longer blocks queued input when its current process name still identifies the agent.

- A scheduled workflow trigger whose project directory was deleted no longer stops every other scheduled trigger from starting.
- A trigger event that a newer event for the same resource replaced before it started now shows `superseded` instead of staying `pending` forever.

- AI Chat shows only the first line of a long notice, such as the compaction summary; the rest opens on click (#3088-ef63).
- Workflow actions over HTTP now answer 400, 403, 404 or 409 when they refuse a request (unknown id, stale approval, stale revision) instead of 500, so clients no longer treat a refusal as a server fault.
- A workflow run whose read-only script lost its output in a restart now asks the operator to run the script again or abandon the activity, instead of waiting forever with no question. The script never runs again without that answer.
- A scheduled workflow run that was started before an app restart now resumes after the restart instead of staying stuck until its deadline, and the first scheduled run after a restart is no longer refused as "handler unavailable". One old run that cannot be resumed no longer blocks the other scheduled starts of its project.

## [2.1.1] - 2026-11-15

### Fixes

- Windows release builds no longer fail on a compiler command line longer than the Windows limit.
- Linux releases transcribe dictation on the GPU through Vulkan when a Vulkan driver is present, and on the CPU otherwise. The packages now require or carry the Vulkan loader.
- Windows releases transcribe dictation on the GPU through Vulkan when a Vulkan driver is present, and on the CPU otherwise. The installer adds the Vulkan loader when Windows has none.
- Dictation reports the backend it really uses (`cpu` or `gpu`), and CPU-only builds decode on 4 threads instead of 1.
- The status bar agent badge shows subscription usage again on Claude, Codex and ego tabs. An ego tab shows the usage of the subscription it is bound to. The badge shows the weekly percent, what is left before the monthly limit and the time to each reset (`7d: 78% -4d · mo: 99% left`), no longer repaints on unchanged refreshes, and no longer shows tool names (#3068-c03b).
### Fixed

- Restore the longer submit gap for short plain agent prompts, so clicking a suggestion sends it instead of leaving it in the composer.

- AI Chat keeps the Working indicator stable while public reasoning streams. The transcript shows each accepted ACP message once, by message ID, instead of adding a second bubble when the host dispatches the prompt (#3238-0438).

- MCP `progress` errors now explain how to correct the call: `question` on a `done` report says to omit it or use `type=blocked`, and a malformed question or wrong `type` lists the accepted values.
- Refresh remote repository worktrees after creation or removal on the owning daemon, and restore watchers after reconnection (#150).

## [2.1.0] - 2026-11-14

### Breaking changes

- Preserve supported external story title/priority edits and single criterion additions through additive field capabilities, without falsely enabling a full editor. Restricted saves never split into multiple writes; native and legacy aggregate behavior is unchanged.

- Automatically select Wiz stories through a globally approved installed connector, retain explicit overrides, and show backend identity, availability and automatic/explicit provenance in Plans and Stories (#3030-c22e).
- Compose inactive seeded plan and issue delivery from pinned native operations,
  with bounded batch/FIX execution, preserved issue material and source-bound
  publication refusal/uncertainty status. Live trigger cutover remains separate.

- Retain exact typed workflow operator waits and independent native closure/release consent without granting publication from readiness.

- Add durable reviewer admission budgets and source-bound correction policy composition with separate accounting and explicit operator exhaustion.

- Native GitHub publication now tolerates host-wide Git URL rewrites while retaining its exact approved HTTPS destination.

- Continue interrupted mediated model work with a new prompt containing reconciled tool results, retaining original write ownership and session fences (#006-6885).

- Add a read-only workflow template migration preview with explicit policy mappings, exact legacy source pins and preservation blockers. Executable conversion and Designer integration remain pending (#017-70f7).

- Add internal bounded correction subflow construction and typed CI/finding assessment seams; durable loop admission preserves the budget across worker/head changes and restart. Provider and authoring integration remain staged (#016-358f).
- Add scoped mediated workflow roles with source-bound reports, and exact existing-story child operations with native completion receipts.
- Add exact-head native GitHub review verdicts, independent review evidence binding, source-generation fences and separately approved MarkReady publication (#024-c9ee).
- Add source-bound native issue reads and approved comment/additive-label effects with retained admission and generation checks.
- Add scheduled neutral text workflows with literal model input and local exact approval, using durable trigger receipts and directory-only caller scope.

- pi sessions show their subscription quota. The managed pi extension forwards the quota headers of each provider response (never auth headers) on a new generic event channel; idle sessions read the Claude and Codex usage endpoints with the pi login. Reinstall the pi extension in Settings (#2994-a1d0).
- Claude sessions update their 5-hour and weekly quota from the Claude status line, without a usage request; the user status line stays unchanged (#2992-0150).
- Share cached provider quota across the status bar, mobile session details and Claude/Codex dashboards. Switching sessions no longer starts a provider quota read (#2991-e0b0).
- Share Claude and Codex quota reads between the registry, dashboard and session views. Preserve provider detail across passive window updates and keep Codex token statistics separate. Keep retry times, missing-login hints and expired-token warnings in the usage ticker.

- Tab progress bar: an indeterminate OSC 9;4 report (state 3) shows a full-width animated bar instead of no bar, and a paused report (state 4) shows its value (#3009-2019).
- MCP `search_tools` ranks a tool first when the query names it exactly, for example `agent` (#2982-69d7).
- Dictation settings show download progress on the row of the model that downloads (#2970-7756).
- Mobile terminal history paging no longer skips lines that the live tail evicted (#2979-737a).
- Mobile Ideas sends an idea with the agent type of the session, so long ideas use the agent input adapter (#2978-fc58).
- Mobile AI Chat shows the provider-retry status of a failing turn (#2977-dfaf).
- GitHub work items: the create form lists the repository assignees (#2974-e0a8).
- GitLab: cancel an in-flight request when the caller aborts it (#2975-9178).
- Let an interrupted Codex turn return idle so urgent mail and later submissions can reach it (#2961-8724).
- Remove the unsupported `tuic diff` command, which never opened a two-file comparison (#2940-793a).

- Add plugin file-size and bounded binary range reads for paged previews.
- Add an opt-in whole-backend jemalloc heap profiler with controlled captures and allocator/native memory provenance.
- Render bounded correction criteria, limits and pinned child contracts in the Designer, and show consumed corrections from retained loop iteration (#014-5d73, #016-358f).
- Keep saved workflow drafts available when the native catalog is unavailable, and show its error until a successful refresh (#014-5d73).
- Add a parallel catalog authoring view for neutral workflow drafts: schema forms, typed mappings, saved labels/presets, pinned metanode drafts, separate preview/inspection actions and trigger payload mapping with overlap acknowledgement. Production transport integration remains pending (#014-5d73).
- Native workflow review retains exact committed-candidate findings and reviewer provenance; named checks retain nonzero receipts, and empty diffs cannot approve a commit.

- Compose configured script, HTTP, model, Jira, GitLab and Telegram workflow adapters through the installed native provider. Preserve exact connector pins and current caller authority, and allow pure preview without a run binding. Public starts now bind authenticated backend callers before dispatch.
- Add internal bounded correction subflow construction and typed CI/finding assessment seams; durable loop admission preserves the budget across worker/head changes and restart. Native review/check assessment refuses old candidates, and the existing neutral action exposes selected scope, pinned criteria and budget. Designer rendering remains pending (#016-358f).

- Add internal typed native workflow operations with current authority checks, exact approvals and evidence receipts. Commit now requires a passing persisted review of the same staged artifact. Add account/repository-bound native GitHub branch and PR publication actions with separate approvals and provider read-back. Public caller binding remains pending.
- Internal workflow scripts validate bounded versioned results and exact activation/attempt identity, keep stderr separate and retain uncertainty after mutation loss or cancellation. Host installation and Designer integration remain staged.
- Add internal Jira Cloud workflow catalog activities with typed account/issue references, metadata validation, bounded search and original-effect reconciliation; live adapter acceptance remains unverified (#011-2a30).
- Prevent enabling GitHub workflow triggers from running the existing open-resource backlog; retain owner-authorized replay.

- Add source-neutral workflow trigger bindings and GitHub polling admission with typed mappings, owner-authorized replay and durable generation coalescing (#010-978f).

- Add the internal typed workflow HTTP adapter and pinned connector contracts, with separate network/write grants, bounded pagination and original-effect reconciliation (#009-e32f).
- Add staged neutral workflow catalog, draft, validation, preview and run transports shared by desktop, HTTP and MCP; native execution requires backend provider installation (#015-608c).

- Make an explicit CLI `--instance` override inherited `TUIC_SOCKET`, report conflicting targets, and preserve the selected socket in background runners (#2958-e0cf).

- Restore the ego status badge with its short model name and context from a single-session v5 report. Provider quotas use the existing Claude or Codex usage ticker; the tooltip identifies the full model (#2950-abfb).

- Make the new-tab agent menu easier to scan with agent icons, larger rows, separate config labels and a default check.

- Internal reusable workflow operations now require host-registered target-specific handlers. Project catalogs verify saved versions and refuse host descriptor collisions.

- Internal workflow contracts persist versioned reusable script/subflow operations and validate descriptor-level IO, outcomes and target pins. Execution and authoring integration remain pending.
- Recognize ego's current empty startup composer so spawned children receive their queued initial brief without manual input, including when mail is pending (#2948-fc2a).

- Automations: remove the initial-selection checkbox and always open the first definition by default.

- Automations: choose a timezone from a searchable dropdown, including saved aliases and the host-local default.

- The sidebar layout switch cycles R (rich), C (compact), H (live harness branches with rich rows). H replaces Auto and the separate H filter button; older Auto preferences open in rich mode (#2942-122e).
- Automation session output now uses rendered terminal text and retained scrollback instead of raw spinner repaints (#2947-b80f).

- The macOS Dock icon has a rounded body and transparent margins in development and bundled builds. Windows and Linux icons keep their existing appearance (#2943-b69b).

- Agent activity follows delivered native busy/idle signals without competing screen, timer or descendant overrides; suggestions no longer turn a busy native agent green (#2930-c02d).
- Terminal tabs repaint their retained viewport on return instead of staying blank until a fresh backend frame arrives (#2938-6549).
- Workflow Designer node entries now share one palette row layout, with labels clear of drag handles and scrollbars. Run command and Decision remain click-only (#2944-e573).

- Workflow Designer links now have target arrows, orthogonal node-clear routes, attached outcome labels and visible return loops. Automatic layout follows flow layers instead of array order (#2941-b596).

- Workflow Designer outcome labels no longer hide behind nodes on a narrow canvas. Labels remain clear of nodes and other labels while saved node positions stay unchanged (#2935-1656).
- Open a plain shell tab in the current repository or worktree from the Open in menu (#2937-e1c9).

- Agent launch menus no longer pin the generic agent label as a custom tab name. Later intent and terminal titles can name the tab; explicit user and MCP renames remain protected (#2936-6b25).

- Smart prompts detect the base branch from `origin/HEAD` before local `main`, `master`, or `develop`, so a remote-only base no longer leaves `{base_branch}` unresolved. An explicit repository base setting still takes priority (#2932-f821).

- The tab-bar `+` opens the agent launch menu, ranked by persisted branch usage with repository fallback. Alt/Option-click and Cmd/Ctrl+T open a plain terminal.

- The `agent` tool now has three roles. An agent (a bound caller not registered as orchestrator) keeps spawn and its task actions; launch and subscribe/ack/unsubscribe are refused with `code: role_denied` naming the role, and stay with the orchestrator (registered with `orchestrator=true`) (#2805-4ee2).

## [2.0.1] - 2026-11-07

- Automatic archive records, for each inspected worktree, the exact tip, base, proof source and time apart from a cleanup decision (merged, uncertain, unmerged or safety-blocked). It binds the archive to the inspected checkout state and retries a failed archive once after a fresh inspection (#2865-ddd6).
- Workflow commands can declare a `maintenance` resource for the named operation `cache_gc`. Such a node is refused unless it names that published operation, has no `secretRefs` and runs locally. It never overlaps a running `build` command, and builds wait while it runs, so cache GC cannot delete what a live build reads (#2527-ce1e).
- Release workflow: the release-ready notice (release, remaining work, proof state) and the publication consent question reach Boss in the AI Chat of the release project. AI Chat records his answer as the authorization for the exact artifact and action. The reply says whether a chat received the message (#2774-49f6).
- The All Changes view (the "All files" diff mode) now shows the whole branch, not only uncommitted work. A scope selector offers Uncommitted, Branch vs base and Commit / range. On a feature branch it opens on Branch vs base: the stored base of the branch, else the local default branch, changeable for the session only. An Include uncommitted switch, off by default, adds the working tree. Commit / range shows one commit, or a Shift-click range, against the first parent. Uncommitted shows each file once, also when it is partly staged. The diff routes accept the new `base:`, `base-uncommitted:` and `range:` scopes (#2775-ddee).
- Local workflow commands start from an empty environment: only `HOME`, locale, temp-folder variables, `USER`, `LOGNAME`, `SSH_AUTH_SOCK`, TLS CA settings (`SSL_CERT_*`, `NODE_EXTRA_CA_CERTS`, `NODE_USE_SYSTEM_CA`), `PATH` and the command's declared `secretRefs` reach the program, so tokens in the TUIC daemon environment no longer leak to a `RunCommand` or Tool node. The build-slot wrapper keeps its `BUILD_SLOT_*` and `RB_*` controls (#2844-a60c).
- Managed children get their parent repository's rules: a `.tuic-child-contract.md` in the orchestrating agent's working directory is inserted into every child prompt, whichever agent launches the child. An ego MCP child gets `--trust-workspace` (per the `skip_trust_dialog` setting) and the TUICommander MCP server through `--mcp @FILE`, unless the caller selects its own (#2881-4e8c).
- Automations can opt in to `close_on_finish` to close only their own run tab after confirmed completion. The default stays off; failed, unknown and input-blocked runs stay open. Worktrees and sibling tabs are not removed (#2873-4635).
- Pending prompts, session Chat and AI Chat messages show path-based image attachments as framed previews above the text: one image, a side-by-side pair or a grid. Both queue lists use the same renderer, and unavailable images show a placeholder (#2871-e10c).

- Click the status bar Agents ticker to open the Activity Dashboard. The label and counts support click, Enter and Space; the cycle badge still advances tickers (#2874-8a31).
- An accepted issue can hand off to a pinned story definition: the new `issue_handoff` node creates one story and starts the story run with the issue attached. Story definitions can hold issue comments, push and draft pull-request creation, which run only for that issue. A lost push or create reply is checked by lookup and never sent again, and push and pull-request creation stay refused for every repository until one is named (#2823-cf79).
- Automations: an operator can move one repository from the legacy PR-review subscription to its staged, migrated `pr_review` workflow binding (`pr_review_cutover`) and back (`pr_review_rollback`) through the existing automations IPC/HTTP action. The cutover refuses unresolved legacy reviews, never lets both consumers run, and a rollback never reviews an already reviewed head again. Nothing changes until an operator runs it (#2824-58c0).
- Automations: a legacy PR review whose publication is unknown no longer blocks the PR-review cutover forever. The operator settles it with `pr_review_reconcile`, giving the review URL found on GitHub or accepting the uncertainty; the head is never reviewed again (#2828-0207).
- AI Chat message menus now send conversational reactions and comments tied to the exact source message. Accepted reactions remain visible and can be removed; offline failures leave marks unchanged. Desktop error messages preserve the offline reason and the **Do not resend** warning when an accepted action's mark cannot be saved. Menus stay inside the viewport, including at the left edge (#2872-6aff).
- Claude commands launched through `env` or a script by name now receive the same launch-scoped status hooks as plain commands. Init prompts, explicit settings and administrative-command exclusions remain unchanged (#2878-fee0).

- Agent launch shims remove repeated native screen flags after shell alias expansion. Codex, Grok and OpenCode aliases no longer duplicate a screen flag added by terminal launch preparation (#2877-5cec).

- Worktree warming now records SHA-256 copy receipts for payload files that are not ignored in the destination. Fresh cleanup checks accept only unchanged copies whose source still matches. Modified, missing, symlinked, new and unproven files keep cleanup blocked; legacy worktrees expose an uncertain inventory without automatic file changes (#2875-7ecc).
- Activity Dashboard no longer shows an Unknown health warning only because an agent has no current live stage. Failed, Stalled, Input stalled and Blocked warnings remain (#2876-3c58).
- Fix steering that queued text behind active work: Chat Send now, Compose Steer and urgent mail now interrupt Claude Code, Codex and ego before delivery, including while Stop hooks run.

- Session Chat answer bars now sit outside bullets and numbering, including nested and partially marked lists. Adjacent answer blocks share a continuous outer rail. Mixed lists keep unmarked items as context without changing answer ownership (#2868-afd6).
- Automatic worktree archive now inspects PR-only merged checkouts after the lifecycle refresh instead of filtering them out with the local merged-branch list. Fresh proof, exact checkout identity and backend no-force safety checks remain required (#2864-74ab).
- Status bar usage widgets now share one right-aligned group with plugin tickers, Offline, PR/CI and panel controls. The cwd stays left; narrow layouts truncate labels and rotate overflow tickers (#2863-2f00).

- The Compose queue now offers labelled Steer and Cancel controls beside each prompt. Steer uses the existing Send now behavior for supported agents; Clear all remains available (#2862-c636).
- Worktree creation receipts and inventory include the durable creator's TUIC session identity, including AI Chat peers without a terminal. Recycled checkouts receive the new creator; legacy and unbound worktrees report `null` (#2847-10a9).
- Agent launch and MCP fallback guidance now asks for a new line before each additional `💬 ` answer marker, rather than leaving it visible in the middle of prose (#2861-0410).

- Tailscale commands always receive explicit CLI mode, including PATH aliases to the macOS app executable. Detection, peer lookup and certificate requests no longer depend on an inherited `TAILSCALE_BE_CLI` setting (#2860-81f8).

- Restored Claude terminals now receive the same launch-scoped state hooks as fresh launches, also when discovery saved an absolute executable path. Explicit settings and the native-status opt-out remain unchanged (#2858-2b1c).
- Attended AI Chat sessions now receive host guidance to use rendered Mermaid blocks instead of ASCII diagrams when a diagram is useful. The user master prompt, its 8192-byte limit and unattended task instructions remain unchanged (#2856-cddc).

- AI Chat clear actions now confirm their scope: `/clear` clears the composer and attachments, while Cmd/Ctrl+K clears the local transcript view. Neither deletes saved history or resets agent context (#2855-7d52).

- AI Chat can fork an earlier successful completed turn while its parent keeps running. The menu and `/fork` select the last verified completion; per-reply Fork uses its selected turn. Partial output, failed turns and cancellation never become automatic cutoffs (#2851-f5c1).

- AI Chat keeps keyboard input after a click in its transcript or controls, instead of redirecting typed characters to the adjacent terminal. Text selection and intentional control focus remain available (#2850-4578).
- Mobile AI Chat: the title, conversation picker and new-conversation action share one header row. The new-conversation action uses a labelled plus icon to leave more room for the transcript (#2857-5875).

- Mobile AI Chat: the editor no longer draws a second focus border or inherits the standalone field's tall minimum; microphone and Send stay aligned, and the model summary can wrap (#2853-4bcb).
- Mobile AI Chat: the Conversation picker keeps the active conversation when the optional saved-conversation list is empty or arrives late, without duplicate options (#2854-7217).

- Workflows gain an `issue` kind and an editable `issue_triage` built-in: triage an admitted issue, then post the rejection comment and label, a question or the accepted label through host-owned effects that never repeat an unknown write. A disabled `issue_label_poll` trigger binding carries the label policy. Unattended push or pull-request creation is refused for every repository until one is named. The legacy issue intake stays the only consumer until the cutover (#2821-93ee).
- Remote editor: saving a file over 2 MB no longer fails with 413. `/fs/write` and `/fs/write-external` accept a body up to twice the editor's 250 MiB large-file cap (JSON escaping can double the text); every other route, including `/fs/write-if-unchanged`, keeps the 2 MB limit (#2820-59bc).
- MCP lists `workflow` only when the repository has its own workflow definition (not only the built-in templates) or an active run, and `automations` only when an automation exists, so other sessions no longer load those schemas by mistake. A peer registered as orchestrator sees both. The catalogue sends `notifications/tools/list_changed` when this changes; Claude Code needs an MCP reconnect to see the new list (#2807-f698).
- The code editor in a browser or on the phone can open a text file above the 10 MB remote read limit: **Load in pages** reads it in bounded 1 MiB pages up to the 250 MB editor limit. The load stops when the file changes on disk or the tab moves to another file. Whole-file reads keep their limits; authentication and path checks are unchanged (#2660-35a3).
- Plugin `execCli` accepts `options.timeoutMs` (default 30 s, maximum 1 hour) for long indexing or build commands, and bounds each plugin to 4 concurrent commands instead of 60 calls per minute. Output limits and stopping the process on timeout or cancellation stay (#2653-070a).
- AI Chat state comes from ego over ACP: each chat shows working while a turn, tool or ego child runs, waiting while a permission or question is open, and idle otherwise. A child in one chat never marks another chat busy. An answered question cannot come back after a reconnect, and a chat whose ego exits stops waiting. The same state reaches desktop, browser and phone (#2637-c6d3).
- Authenticated remote MCP clients, such as phone automation, can now propose and confirm settings changes and use `ui confirm`, like loopback clients. Each proposal still needs a human answer and stays bound to its connection, exact edit and expiry (#2656-3310).
- Plugin `exec:cli`: a declared program now resolves through the backend PATH, so tools in `/usr/bin`, app bundles and version-manager folders run. The manifest must still declare the bare program name (#2645-608a).
- Workflow `start_graph` accepts `secrets`, a run-scoped environment binding (for example a short-lived repository token) that reaches only that run's agent children and is held in daemon memory only. Run end, cancellation and daemon restart drop it; a run that lost its binding pauses instead of launching without it (#2698-6dd7).

- Waiting on you and the activity bell also list Fabbrica help requests and approvals, read through the Fabbrica control MCP upstream named `fabbrica`. Entries open the Fabbrica console; an unreachable Fabbrica shows an unknown state instead of an empty list, and a missing consent shows Connect Fabbrica (#2714-5d71).
- Lower idle CPU with many agents and repositories. Project ownership is resolved from a cached map that is rebuilt when `repositories.json` changes (at most every 30 s otherwise), and repositories of a remote connection are skipped. The merged-branch check keeps a result per branch until its refs move and resolves the default branch once per repository. The process table is read every 5 s, not every second, while only background work needs it. The automation, workflow run and progress stores prepare their schema once per process.
- Web Push: the owner can add a push service host in **Settings → All Settings** (`services.push.added_providers`), so a new browser push provider no longer needs a code change. A host matches exactly or as a subdomain; HTTPS stays required, a subscription cannot add its own provider, an MCP `settings` request needs the owner's confirmation, and removing a host stops delivery to its saved subscriptions (#2668-aa16).
- `secret action=request` now works on a headless host: Web Push sends the one-time phone link to the owner, and the call returns after the owner submits the value through it (Remote Access address and HTTPS policy unchanged). Exact-argv consent for `secret run` uses the same path. Without Remote Access, an address or a phone with push notifications on, it fails with setup guidance and opens no form. The value never passes through the agent, and account-vault entry stays native-only (#2662-78e9).
- **BREAKING:** stories, plans and Ideas move from `workflow action=story` to a separate native `story` MCP tool, without an alias. Call `story action=<action>` with the former `input` fields at the top level; `workflow action=story` is refused before any effect. A session that only works on stories no longer loads the whole workflow language schema. The `story` capability switch in Settings gates the tool; a saved `workflow.story` denial carries over. A saved denial of the whole `workflow` domain no longer covers stories: deny `story` too if that was the intent (#2804-6bd7).
- Managed child agents receive a smaller `agent` tool: register, list_peers, send, inbox, wait and help (7,968 bytes instead of 16,336). Spawn, launch, task and subscription actions are refused for them with `code: role_denied` and an instruction to report BLOCKED to the parent. A child granted the `children` capability keeps the full tool (#2805-4ee2).
- Session Chat **Send now** to a working Codex session now delivers the prompt. Before, the interrupt let a pending mail notice take the turn, and the prompt was dropped. A refused Send now keeps the prompt queued on every harness (#2773-3f33).
- Drag to split: drag a tab onto the left, right, top or bottom edge of the terminal area or of a pane to split it in half, with the tab on that side. A highlight shows where the tab goes; the pane center still moves the tab into that pane, and a pane left empty by the move closes.
- Plugin `exec:cli` failures return stderr up to 5 MiB instead of the first 256 bytes, mask registered secret values, and end with a truncation mark when stderr is cut (#2649-f608).
- A remote MCP client that signs in with the URL token, session cookie or Basic Auth can now create, write, resize, submit, suspend and close sessions, spawn and launch agents, cancel its own tasks, launch workflow agents and use agent mail, as a local client can. The HTTP launch and mail subscription routes follow the same rule. Clients without verified credentials stay out, and task, launch and mail ownership is unchanged (#2652-3887).
- Agents can receive external events and script results as mail: `POST /agent/webhook/{to}` files the request body (up to 64 KB) in the inbox of the agent that `{to}` names, by id, name or alias, and wakes it with the usual inbox notice. Unknown recipients and oversized bodies are refused. Managed agents' launch instructions tell them how a script can call them back this way (#2798-dc61).
- Plugin installation from a URL now also accepts plain `http://` from `localhost` and loopback addresses (`127.0.0.0/8`, `::1`) after the usual confirmation. Internet downloads stay HTTPS-only, redirects are checked hop by hop (a remote page cannot redirect to a local service), and ZIP validation is unchanged (#2667-6f19).
- The status bar agent badge, the mobile session card and the session details sheet show the tool the agent is running now, for Claude, Codex, Grok, ego terminals, Pi and OpenCode. Only the tool name shows, never its arguments, and the end of one tool does not hide another that still runs. Reinstall the Pi extension and the OpenCode plugin in Settings to get their readout (#2636-5551).
- Plugin HTTP: the owner can list development services, LAN included, in `plugin_http_destinations`; `net:http` plugins reach them without an account or a manifest change. Only `http`/`https`, every redirect hop is checked, and account credentials stay bound to the account host (#2659-b083).
- A Claude or Codex question card that opens before its transcript row lands now fills within about 250 ms of the row, by a `session-state-changed` push, instead of waiting for the 30 s poll. The backend re-reads such a wait for 10 s.
- Git panel Branches tab: the list shows at once again on repositories with hundreds of branches. Merged badges and the Delete merged count arrive when the merge check is done, and in browser mode too (#2777-1579).
- Browser and remote mode: the diff, diff stats and changed files requests now keep their `scope`, so a staged diff or a commit's file list no longer shows the unstaged changes (#2794-ea89).
- Agent spawn takes a fixed capability set (`land`, `push`, `tag`, `children`, `progress`); a child gets none by default. TUIC refuses spawns, launches and progress outside the set with `capability_denied` and mails the parent once per capability, and the pre-push hook refuses pushes and tag pushes outside `TUIC_CAPABILITIES`. Mail cannot widen the set (#2713-3a3a).
- Remote access: an authenticated phone or browser reads absolute files outside registered repositories through `/fs/read-external` and `/fs/read-editor-external`, like the desktop. Authentication, the Host/Origin check and path validation stay; absolute-path writes keep the repository boundary (#2650-bc7c).
- Remote access: an authenticated phone or browser reads absolute files outside registered repositories through `/fs/read-external` and `/fs/read-editor-external`, like the desktop, and the mobile Files screen opens terminal-linked files there. Authentication, the Host/Origin check and path validation stay; absolute-path writes keep the repository boundary (#2650-bc7c).
- Plugin `execCli` commands now run in any existing absolute folder, also outside the home folder (for example a checkout on an external drive). Relative paths, missing folders and files are still refused before the command starts (#2646-0c02).
- Plugin `execCli` commands now run in any existing absolute folder, also outside the home folder (for example a checkout on an external drive). Relative paths, missing folders and files are still refused and the command never starts (#2646-0c02).
- Git: the diff of the first (root) commit of a repository now shows its files, compared with an empty tree. Before, git rejected the missing parent and the Changes view stayed empty (#2795-ac7b).
- Relay tunnel: a running `tuic-remote` now loads a pairing stored after startup and stops accepting a desktop whose pairing was deleted or replaced, without a restart. Anonymous relay registration is kept and its bounds are documented (#2700-c56d).
- Workflow Agent steps launch with one workflow agent profile that you choose in Settings > Agents, instead of guessing among per-agent defaults; the run asks for a choice only when none exists. The profile notice also names Gemini `-y` and `--approval-mode yolo` as bypassed permissions (#2740-3aef).
- Wheel scrolling of a terminal stays fast when the machine is loaded: each smooth-scroll frame reuses the pixels already on screen and draws only the newly exposed rows, also when scrolling back into history (#2778-6cec).
- Settings changes now ask for confirmation only when an agent adds authority (enabling or widening a listener, loosening authentication, new executables or tunnel forwards). Narrowing, disabling, lowering a timeout, no-op edits and edits in your own Settings window apply directly (#2657-5983).
- Chat messages: the always-present Copy button is replaced by a quiet **⋯** menu with Copy message, Show raw Markdown and Quote reply (AI Chat); the shared dropdown gains keyboard navigation and menu roles (#2539-6c53).
- Network (UNC) and custom-scheme links (`editor://`, `smb://`) in Markdown and OSC 8 terminal hyperlinks open with the system handler after an owner click and a confirmation that shows the exact target. Nothing opens without a click, the network host is never probed before it, and handler failures show an error toast (#2664-7051).
- Repository files and Markdown images follow your symbolic links consistently, also to another volume: reads, edits, creates and deletes through a linked directory or file work, and mobile Markdown previews show linked images. Requested paths stay relative to the repository; absolute, drive, network and above-root `..` paths are refused. The Tasks start-work template still refuses a link out of the repository (#2651-ec2e).

- Plugins with `fs:read`, `fs:list` or `fs:watch` now read, list and watch any path the user can access, including external volumes and HOME symlinks to them. OS access errors and the per-file and batch size limits stay; writes and renames stay within HOME (#2644-699b).
- Git API (`run_git_command`, `POST /repo/run-git`): authenticated callers can pass normal Git options after an allowlisted subcommand, such as `log --oneline` or `push --force-with-lease`. Global options before the subcommand and generic `branch` deletion stay refused; branch and worktree deletion keep their dedicated safety (#2665-dd07).
- Token-authenticated remote callers, such as the owner's phone, can now use `POST /debug/invoke_js`, `POST /debug/reload_webview` and the MCP `debug` actions `invoke_js` and `frame_workload_dump` to inspect and recover a blocked desktop window. Unauthenticated and foreign-site requests stay refused, an open private secret form still blocks inspection, and desktop open-tab publication stays local (#2658-7301).
- Codex `/hooks` now lists TUIC hook entries as "TUICommander session" instead of "Unnamed hook"; reinstalling the hooks upgrades existing installs without duplicates (#2622-6809).

- Plugin panels: `tuic.open` and `tuic.edit` open an absolute path outside every registered repository as an external file; relative paths still resolve against the asking panel's repository (#2666-17b6).

- MCP pre-dispatch validation of a tagged action union names the failing field of the matched action (for example `/input/graph/nodes/0` or a missing `expected_revision`) instead of only reporting that no `oneOf` branch matched (#2752-f2b0).
- Plugins with the `credentials:read` capability no longer trigger a first-use consent dialog or write a consent file into plugin data; the manifest capability and the account host binding remain the checks (#2648-212c).
- Remote sign-in lockout now shows how long to wait and that the QR code in Settings → Remote Access signs in at once. The per-address attempt limit is unchanged (#2663-9519).
- Remote access: an authenticated phone or browser reads absolute files outside registered repositories through `/fs/read-external` and `/fs/read-editor-external`, like the desktop, and the mobile Files screen opens terminal-linked files there. Authentication, the Host/Origin check and path validation stay; absolute-path writes keep the repository boundary (#2650-bc7c).

- Plugin `execCli` commands now run in any existing absolute folder, also outside the home folder (for example a checkout on an external drive). Relative paths, missing folders and files are still refused and the command never starts (#2646-0c02).
- Design Mode: one sidebar click, **Allow agents on this host**, now enables capture, page errors, navigation and eval for the armed session on that host, also on localhost. No separate eval grant or remove-and-regrant cycle. Large screenshots are downscaled instead of refused, eval scripts can be up to 256 KiB and eval results are paged with `result_offset`. The reviewed-tab limit and Chrome's permissions stay (#2654-27cc).

- MCP `settings` tool: one visible switch. The host-only Settings opt-in alone exposes the tool; a saved `settings` capability denial migrates to that switch turned off. Settings stays off by default, and diagnostics keeps its own switch (#2655-a6d5).
- An open private secret form now blocks only inspection and capture: toasts, confirmations, read-only `debug agent_detection`/`sessions`, and HTTP upstream MCP servers on public hosts keep working. Screenshots, HTML tabs, design mode, debug JavaScript and logs, and upstreams that can run on this machine stay blocked, also through `call_tool` (#2661-e740).
- Terminal reads can now return secret-shaped text literally for a session when the owner chooses **Allow Literal Terminal Reads** in its tab context menu and the reader passes `literal=true` to `session action=output`. Model arguments alone never disable masking; registered and scoped secrets stay masked, and default reads and stored data stay redacted (#2643-6b38).
- Name a Claude or Codex question wait from the unresolved question call in its exact transcript when the hook or screen gave no text; answered, cancelled or replayed calls never reopen (#2633-cbd3).
- Remote sign-in lockout now shows how long to wait and that the QR code in Settings → Remote Access signs in at once. `POST /auth/login` 429 answers add `retry_after_secs`. The per-address attempt limit is unchanged (#2663-9519).
- Remote sign-in lockout now shows how long to wait and that the QR code in Settings → Remote Access signs in at once. The per-address attempt limit is unchanged (#2663-9519).
- An open private secret form now blocks only inspection and capture: toasts, confirmations, read-only `debug agent_detection`/`sessions`, and HTTP upstream MCP servers on public hosts keep working. Screenshots, HTML tabs, design mode, debug JavaScript and logs, and upstreams that can run on this machine stay blocked, also through `call_tool` (#2661-e740).
- Terminal reads can now return secret-shaped text literally for a session when the owner chooses **Allow Literal Terminal Reads** in its tab context menu and the reader passes `literal=true` to `session action=output`. Model arguments alone never disable masking; registered and scoped secrets stay masked, and default reads and stored data stay redacted (#2643-6b38).
- Remote access: an authenticated phone or browser reads absolute files outside registered repositories through `/fs/read-external` and `/fs/read-editor-external`, like the desktop. Authentication, the Host/Origin check and path validation stay; absolute-path writes keep the repository boundary (#2650-bc7c).
- Remote access: an authenticated phone or browser reads absolute files outside registered repositories through `/fs/read-external` and `/fs/read-editor-external`, like the desktop, and the mobile Files screen opens terminal-linked files there. Authentication, the Host/Origin check and path validation stay; absolute-path writes keep the repository boundary (#2650-bc7c).
- Plugin `execCli` commands now run in any existing absolute folder, also outside the home folder (for example a checkout on an external drive). Relative paths, missing folders and files are still refused before the command starts (#2646-0c02).
- Plugin `execCli` commands now run in any existing absolute folder, also outside the home folder (for example a checkout on an external drive). Relative paths, missing folders and files are still refused and the command never starts (#2646-0c02).

- MCP `settings` tool: one visible switch. The host-only Settings opt-in alone exposes the tool; a saved `settings` capability denial migrates to that switch turned off. Settings stays off by default, and diagnostics keeps its own switch (#2655-a6d5).
- Mobile session view: leave exactly 1 px between the terminal key bar and the input area (#2741-e7e9).
- A capped agent's `git push` is refused outside its capabilities in any repository, not only where the TUIC pre-push hook is installed (#2756-cde6), also from a login shell such as the Claude Code Bash tool (#2789-f417).
- Agent spawn takes a fixed capability set (`land`, `push`, `tag`, `children`, `progress`); a child gets none by default. TUIC refuses spawns, launches and progress outside the set with `capability_denied` and mails the parent once per capability, and the pre-push hook refuses pushes and tag pushes outside `TUIC_CAPABILITIES`. Mail cannot widen the set (#2713-3a3a).

- Terminal reads can now return secret-shaped text literally for a session when the owner chooses **Allow Literal Terminal Reads** in its tab context menu and the reader passes `literal=true` to `session action=output`. Model arguments alone never disable masking; registered and scoped secrets stay masked, and default reads and stored data stay redacted (#2643-6b38).
- Show the structured payload of a native Claude, Codex or ego question as `question_card`, with the current question header and position on the desktop and mobile choice overlay. Escape on a Claude plan approval now settles the wait, and a late payload of a settled question cannot reopen it (#2634-ea5b).
- Name a Claude or Codex question wait from the unresolved question call in its exact transcript when the hook or screen gave no text; answered, cancelled or replayed calls never reopen (#2633-cbd3).
- `secret action=run`: exact-argv consent now decides. Ordinary options such as `git -c`, `-e` and `-p`, and `env`/`printenv`, reach the consent form instead of a refusal. Structural argv checks, `.bat`/`.cmd` refusal, direct spawn and output masking stay (#2642-203b).

- Use the selected default run profile for legacy workflow Agent steps also when it skips permissions, and show the profile and its effective permission mode in a repository notice before the launch (#2647-1384).
- Mobile session chat view no longer shows the separate queued-prompts panel: queued prompts appear inline with Send now and Cancel. The panel stays in the CLI view (#2742-79fb).

- Mobile session view: leave exactly 1 px between the terminal key bar and the input area (#2741-e7e9).
- Prompt composers now share draft parking on Cmd+S/Ctrl+S. Compose gains the
  existing AI Chat park/swap behavior; Ctrl+Enter sends consistently and
  Shift+Enter inserts a newline.
- Refuse completed workflow author reports without a new commit and check declared required artifacts before advancing.

- Claude hooks no longer print base64 text over the Claude Code screen when a tool call has a large input (#2747-636f).
- Claude, Codex, Gemini and Grok hooks send their state to TUIC through its local socket instead of the agent terminal, so hook data can no longer print over the agent screen and large Claude tool results and prompts keep their state updates (#2749-bee7).
- The ACP stream WebSocket no longer queues frames without limit for a client that stops reading: a slow reader resumes from the journal without losing frames (#2750-eae1), and one that falls behind the journal receives the `stream_gap` frame. New `GET /acp/connections/{id}/events` reads one bounded page (events and bytes) with a `next` cursor (#2689-c3c0).
- Track Claude native permission attention and matching retraction, including no-post-tool answers, while preserving question and elicitation dialogs and ignoring ordinary idle notices (#2627-110e).

- Restore Codex tool activity from exact-session native hooks and carry native user-input questions through the shared question state without dismissing human approval dialogs (#2626-f570).
- The legacy workflow engine is removed: role/kind graph runs and definitions, kind trigger bindings, host routing policy, the migration converter, the run history UI, and the automation engines for PR review, issue intake and triage. On the first start, TUICommander backs up each affected store next to itself (`*.legacy-workflows.bak`) and then removes the legacy tables, rows and `automations.json` sections. Prompt schedules and neutral workflows are unchanged.
- Stories, plans and Ideas move from `workflow action=story` to a separate `story` MCP tool, without an alias. Call `story action=<action>` with the former `input` fields at the top level; `workflow action=story` is refused.
- The `agent` MCP tool now has caller roles. A bound agent keeps spawn and its task actions. Launch and subscribe/ack/unsubscribe stay with the orchestrator (registered with `orchestrator=true`); other callers get `code: role_denied` with the role name. Managed child agents receive a smaller tool: register, list_peers, send, inbox, wait and help.
- Agent spawn takes a fixed capability set (`land`, `push`, `tag`, `children`, `progress`). A child gets none by default. TUICommander refuses spawns, launches, progress reports and `git push` outside the set with `capability_denied` and tells the parent once per capability.
- The unsupported `tuic diff` command is removed. It never opened a two-file comparison.

### Added

- The All Changes view covers the whole branch, not only uncommitted work. A scope selector offers Uncommitted, Branch vs base and Commit / range; on a feature branch it opens on Branch vs base.
- Drag to split: drag a tab onto the left, right, top or bottom edge of the terminal area or of a pane to split it, with a highlight that shows where the tab goes.
- AI Chat: fork an earlier completed turn while the conversation keeps running; react to and comment on a message; a message menu with Copy message, Show raw Markdown and Quote reply; framed previews of image attachments. Each chat shows working, waiting or idle state from ego, also on mobile.
- The status bar agent badge, the mobile session card and the session details show which tool the agent is running now, for Claude, Codex, Grok, ego, Pi and OpenCode. Click the Agents ticker to open the Activity Dashboard.
- The Compose queue has Steer and Cancel controls beside each prompt. Cmd/Ctrl+S parks a draft in every prompt composer.
- Neutral workflows: a catalog authoring view with schema forms, typed mappings, saved labels and presets, and trigger payload mapping. Saved drafts stay available when the catalog is unavailable.
- Neutral workflows: scheduled text workflows with literal model input and local approval; source-neutral trigger bindings with GitHub polling. Enabling a GitHub trigger does not run the existing backlog of open items.
- Neutral workflows: script, HTTP, model, Jira, GitLab and Telegram adapters, and GitHub actions for branches, pull requests, review verdicts, issue comments and labels. Each write action needs its own approval.
- Workflow Designer: links have target arrows, routes that go around nodes, attached outcome labels and visible return loops. Automatic layout follows the flow layers. Correction loops show their criteria and limits. Published workflows can be saved as repository JSON and loaded as drafts.
- Plans and Stories select an approved external story connector automatically, keep explicit choices, and show which backend is in use and why. Supported external title, priority and criterion edits are kept.
- Plans and Stories list manual checks and unanswered workflow questions under Waiting on you; the activity bell notifies each item once and clears it when resolved.
- Agents can receive external events and script results as mail: `POST /agent/webhook/{to}` files the request body (up to 64 KB) in the inbox of the named agent and wakes it.
- Remote access: an authenticated phone or browser can manage sessions, agents, tasks and agent mail like a local client, read files outside registered repositories, and propose settings changes that still need a human answer.
- The code editor in a browser or on the phone opens text files above the 10 MB remote read limit in pages, up to 250 MB, and saves files larger than 2 MB.
- Claude sessions update the 5-hour and weekly quota from the Claude status line, without a usage request. The status bar, mobile session details and the Claude/Codex dashboards share one cached quota read.
- The tab-bar `+` opens the agent launch menu, ranked by how often each agent is used on the branch. Alt/Option-click and Cmd/Ctrl+T open a plain terminal. The menu shows agent icons, larger rows and a default check.
- Open a plain shell tab in the current repository or worktree from the Open in menu.
- The sidebar layout switch cycles R (rich), C (compact) and H (live harness branches with rich rows).
- Automations: choose a timezone from a searchable dropdown, and opt in to `close_on_finish` to close the run tab after confirmed completion. The first definition opens by default.
- Native Claude, Codex and ego question cards show the current question header and position on desktop and mobile.
- An opt-in managed status extension for Pi reports modal waits and background tools.
- Terminal tabs have an **Allow Literal Terminal Reads** option for agents that must read secret-shaped text.
- Design Mode: one sidebar click, **Allow agents on this host**, enables capture, page errors, navigation and eval for the armed session.
- Network (UNC) and custom-scheme links in Markdown and terminal hyperlinks open with the system handler after a click and a confirmation that shows the exact target.
- Plugins: `execCli` accepts a timeout of up to 1 hour, runs in any absolute folder, resolves programs through the backend PATH and returns longer stderr with secrets masked. `fs:read`, `fs:list` and `fs:watch` reach any path the user can access. The owner can list development services in `plugin_http_destinations`. Plugins can read file sizes and bounded binary ranges for paged previews.
- Web Push: the owner can add a push service host in Settings. `secret action=request` works on a headless host through a one-time phone link.
- Tab progress bar: an indeterminate OSC 9;4 report shows an animated full-width bar, and a paused report shows its value.
- `tuic-remote --no-automations` starts the daemon without the automation scheduler or event intake.
- An opt-in backend heap profiler for memory diagnosis.
- Mobile AI Chat shows the provider-retry status of a failing turn.
- GitHub work items: the create form lists the repository assignees.

### Changed

- Settings changes ask for confirmation only when an agent adds authority, such as enabling a listener, loosening authentication or adding executables. Narrowing changes and edits in your own Settings do not ask.
- Markdown review sends name the saved edits by line range, so the agent reads only those sections.
- MCP lists `workflow` only when the repository has its own workflow or an active run, and `automations` only when an automation exists.
- A silent managed worker gets one nudge, and its parent gets one `stalled` notice, instead of an automatic stop.

### Fixed

- Send now, Compose Steer and urgent mail interrupt Claude Code, Codex and ego at once instead of queuing behind active work. Send now to a working Codex session no longer drops the prompt.
- Claude, Codex, Gemini and Grok hooks report through a local socket, so hook data no longer prints over the agent screen.
- Agent activity follows the native busy and idle signals of the agent. Suggestions no longer turn a busy agent green.
- Lower idle CPU with many agents and repositories. Wheel scrolling stays fast on a loaded machine, and the Branches tab shows hundreds of branches at once.
- The MCP bridge no longer answers `server/discover` and `ping` with "method not found" while TUICommander is unreachable. It waits briefly for the app, then returns a transient "unavailable" error, so clients keep TUICommander as a server.
- An interrupted Codex turn returns to idle, so urgent mail and later prompts can reach it.
- ego: a user stop also cancels automatic background completion wakes; spawned ego children receive their initial brief without manual input; the status badge shows the short model name and context again.
- A question card that opens before its transcript row fills within about 250 ms instead of waiting for the 30 s poll.
- Terminal tabs repaint their viewport when you return to them, instead of staying blank until new output arrives.
- Terminal queries are answered promptly, and replies seen before raw mode starts are delivered later.
- Claude usage shows a retry time when throttled, keeps working when the usage endpoint answers 429, and shows an API key label for API-key sessions.
- Native Windows no longer gets POSIX agent status hooks. OpenCode uses its native v2 plugin. Grok sessions settle after cancellation or an API failure.
- Browser and remote mode keep the diff scope, so a staged diff or a commit's file list no longer shows unstaged changes. The diff of a repository's first commit shows its files.
- A running `tuic-remote` loads a relay pairing stored after startup and stops accepting a deleted or replaced pairing, without a restart.
- Remote sign-in lockout shows how long to wait and that the QR code in Settings signs in at once.
- Tailscale commands always run in CLI mode.
- Update failures keep their full cause, and macOS updates check the free space before extraction.
- Codex `/hooks` lists TUICommander hook entries by name.
- Agent launch menus no longer pin the generic agent label as a custom tab name. User and MCP renames stay protected.
- Smart prompts detect the base branch from `origin/HEAD` first, so a remote-only base no longer leaves `{base_branch}` unresolved.
- Automation session output shows rendered terminal text instead of raw spinner repaints.
- An explicit CLI `--instance` overrides an inherited `TUIC_SOCKET` and conflicting targets are reported.
- MCP `search_tools` ranks a tool first when the query names it exactly.
- Dictation settings show download progress on the row of the model that downloads.
- Mobile: terminal history paging no longer skips lines, long ideas use the agent input adapter, the terminal no longer shakes on overscroll with the keyboard open, and the AI Chat header and editor are tidier.
- GitLab requests are cancelled when the caller aborts them.
- GitHub publication from workflows works with host-wide Git URL rewrites.
- Workflow Designer outcome labels no longer hide behind nodes, and palette rows share one layout.
- Sidebar row starts stay visible after resizing or focusing branch actions.
- The macOS Dock icon has a rounded body and transparent margins.

## [2.0.0] - 2026-11-01

### Added

- Queue busy Session Chat prompts in TUIC and add per-prompt Cancel and Send now controls without duplicate idle delivery (#2589-4bc4).
- Add correlated barge-in hold diagnostics with aggregate capture/reference snapshots and explicit resolution reasons; keep the existing voice hold policy unchanged (#2605-53fc). Add an opt-in, silent native speech timing probe and retain the Pocket/Edge partial-load measurements for #2605-53fc. The measured native buffer gap did not reproduce; playback behavior and buffer sizes are unchanged.
- Add AI Chat to the hands-free voice target picker, including detached chats. Spoken prompts keep the pinned-or-viewed repository hint and use the existing ACP prompt queue, replies use the bound voice tool, and closing or switching the chat releases the binding (native story 01a19335-a29d-7376-ac67-9bf64639edee).
- AI Chat master prompt in Settings: additive instructions for new conversations, with an 8192-byte limit.
- Add disabled-by-default native workflow integration trials with checked no-ff merge publication, crash-recoverable proof debt and independently retriable non-force cleanup (#2514-3d1e).
- Add backend typed workflow command/Tool nodes with durable resource waits, source/target receipts, secret-reference transport and fenced rb reconciliation (#2512-5a42).
- Mute completion progress popups for the current app session and restore them from Terminal Progress. Journal entries and blocked warning popups remain available (#2553-6446).
- Colour expanded Chat tool rows with shell syntax roles and separate tool/path styling. Reuse the existing Shell grammar and theme colours; collapsed summaries and sizing stay unchanged (#2552-fd00).
- Add explicit workflow PTY/ACP execution routes and genuine ACP launch/conversation references, with binding-before-prompt journaling and channel-generation report fences (#2511-37f0, policy/handover/close still incomplete). Retain workflow bound-report acceptance/refusal decisions across retry and restart, with atomic accepted-event recording and a read-only `report_dispositions` run action (#2511-37f0, lifecycle increment only). Accept typed, revision-bound plan story proposals without requiring a Coordinator Agent node; retain contract-2 behavior (#2511-37f0, foundation only).
- Add bounded, correlated workflow Fork/all-Join, For each and typed If/else execution, generation-fenced repair, and replay-safe branch readiness (#2509-0e2f).
- Use a theme-accent breathing orb for working feedback in desktop and mobile Chat. Reduced motion shows a static dot; accessible Working text and provider retry status remain unchanged (#2535-8b6b).
- Add opt-in pinned workflow evidence policy with source-bound proof, independent review, ordered FIX/STORY/ACCEPT triage and bounded review/repair budgets (#2513-c433).
- Persist workflow timer wake receipts, bounded provider backoff, one-row cohort deadlines and fail-closed question expiry across daemon restart (#2529-844b).
- Add a separating space after web URLs pasted into mobile terminal and AI Chat composers, unless whitespace already follows (#2494-921f).

### Changed

- Verify Codex global hook trust through the installed CLI. Explicit installation trusts only exact TUIC definitions; changed or unverified hooks require normal `/hooks` review instead of an installed badge (#2625-c4b5).
- Hide the mobile queued prompt list behind its live count. Tap Show to reopen it; an empty user queue resets the panel for new work. Exclude server mail/task entries by origin and preserve them when clearing listed user prompts (#2639-173b).
- Pin transitive same-daemon workflow Calls with bounded nested identities, typed terminal receipts and recovery/cancellation ownership; keep Story Dispatch as the delivery fan-out (#2516-8fd1).
- Let agents choose WebP (default quality 25) or PNG per Design Mode screenshot, with optional quality and long-edge downsize. Return image media type, format, quality and byte size; selected-element crops remain lossless PNG (#2617-69a6).
- Restyle mobile Files with saved groups, names, short paths and folder navigation; align mobile typography and readable Progress cards without changing desktop views (#2495-73c6).
- Default mobile Progress to intent/done/blocked with backend filtering before pagination; keep messages and delegations in Filters and Flow (#2496-cbae).
- Reduce mobile terminal command text, suggestion labels and key labels to 15px, trim input spacing, and retain 44px action targets (#2491-1ec2).
- Workflow daemon launches now retain a pre-spawn workspace baseline and managed launch reference for attribution after retry/restart. This is not safe-close or complete WF04 lifecycle support.

### Fixed

- Fix workflow routing pins so unrelated profile and idle-close edits do not block an unchanged route. Keep contract-3 graph launches daemon-owned.
- Accept stored story project paths that resolve to the same canonical directory, including Windows verbatim paths. Repair Windows workflow test clone paths and byte-exact stdin checks; keep Linux remote-runner tests separate from cross-platform local receipt checks.
- Queue browser voice replies on the audio clock instead of cutting off the active reply. Preserve holds and queued durations; sequence playback acknowledgements so an old reply cannot finish newer audio (#2605-53fc). Reload browser tabs after updating the backend. This fixes a separate browser defect, not a proven cause of the reported native stutter.
- Honor explicit worktree bases when a branch name already exists: reject conflicting tips instead of checking out the wrong commit. Report the resolved `base_commit` over MCP, HTTP and desktop IPC (#2613-9ad7).
- Keep push-to-talk dictation in the focused detached AI Chat window instead of sending its transcript to the main window; preserve the captured composer across focus changes and scope native Fn listeners to their own WebView.
- Label the per-reply conversation branch action **Fork**, distinct from **Copy**.
- Keep AI Chat model settings available when ego doctor reports a health problem, and show the specific diagnostic instead of a generic refusal (#2586-6732).
- Add or remove a session from the Global Workspace through its sidebar context menu (#2590-2d63).
- Send to the registered coordinator with `agent action=send to=orchestrator` without peer discovery; missing or ambiguous roles return explicit errors (#2580-dcbd).
- Move native stories between legal Kanban phases with pointer drag, or use keyboard-accessible Phase selectors in List and beside Edit. Backend rules and revisions remain authoritative; rejected moves retain their placement. The toolbar includes Ready counts with named glyphs and tooltip lines (#2578-69b4).
- Preserve ignored canonical work during native integration and recover interrupted validation, receipts and branch retirement without blocking unrelated trial repositories (#2514-3d1e).
- Recover malformed config fields without resetting valid settings; preserve valid legacy service credentials and show reset field names and the original backup path once per recovery (#2564-8455).
- Migrate legacy disabled scrollback reflow once; preserve later explicit choices (#2565-8b3c).
- Recall the latest host-owned text prompt with ArrowUp in an empty chat composer; native CLI Pending receipts remain non-cancellable (#2556-6065).
- Keep short inline code chips together in Terminal Chat without changing transcript text (#2557-0f37).
- Omit empty ACP Plan cards while retaining full-snapshot clearing and later plan steps (#2558-2056).
- Recover rejected user-plugin imports with at most two delayed retries and fresh module-graph URLs. Keep permanent errors visible and retire stale recovery on disable/reload. Preserve per-attempt diagnostics; the historical boot failure cause remains unattributed (#2567-ee9c).
- Recognize an answer joined to an intent title without a newline. Keep answer parentheses out of the intent title and preserve terminal, Chat and answers-only rendering (#2612-b0ac).
- Show “Go ahead” only after a recognized activation phrase during hands-free capture; keep unrelated voice activity at “Listening” and final recognition at “Transcribing”. Desktop and browser capture share bounded prefix checks with the existing model (#2610-9b43).
- Preserve agent shim names when launchers canonicalise executable paths; upgrade legacy Unix symlinks to atomic hard links (#2584-fdaa).
- Let Design Mode start after a stale browser profile lock PID is reused by an unrelated process; preserve live profile ownership (#2591-937a).
- Show an explicit unrelated-history branch state without failing repository refresh or treating independent commits as merged work. Keep the dirty-file count and Changes action in compact rows (#2611-6022).
- Stop buffering an oversized plugin watcher line after its first overflow; cursor-addressed TUI repaints now produce one warning until the next newline (#2607-678c).
- Resolve local Markdown image parent paths before creating desktop asset URLs, so images in sibling folders load (#2604-0ec2).
- Show the backend error message and code when a Smart Prompt fails, instead of `[object Object]` (#2600-1421).
- Use one aligned Smart Prompt editor in Settings and the Edit Prompt dialog, with eight readable placement choices and consistent conditional fields (#2603-8a87).
- Send Ctrl+Enter as CSI u only with negotiated Kitty reporting or an identified ego session, preserving legacy CR for shells and other agents; retain ego busy-turn steering and the mobile ego Ctrl menu correction (#2599-0a6b).
- Refuse managed child progress reports before user notifications or waiting badges; direct child reports to their parent and keep root reporting unchanged (#2597-76c6).
- Restore symmetric open meridians in the shared global-workspace globe icon (#2602-2e4d).
- Match Droid and OpenCode identity artwork to sibling icon sizes in sidebar, Settings and mobile (#2601-0477).
- Show a rounded Greek epsilon (ε), not an æ ligature or square E, in the ego identity circle across the sidebar and shared agent icons (#2598-8df7).
- Resolve Progress to the main checkout when a separately registered linked checkout repeats the shared workspace inventory (#2583-fd08).
- Keep AI Chat Stop and Send buttons at a fixed size and bottom-aligned as the draft grows (#2588-b8af).
- Keep verified terminal link underlines visible during unrelated spinner redraws, including full frames and same-row file paths (#01a19332-aa59-7025-9cb0-071b909bf871).
- Align Speech assets and Spoken replies in Voice Settings, with shared rows, model/voice selectors, asset badges and named download actions. Keep the configured Whisper choice selected when its catalogue arrives (#2608-f1c4).
- Align Design Mode sidebar sections and keep permission and error action buttons separated when they wrap (#2592-2a7f).
- Honor dictation Auto-send in terminal Chat through the existing Compose Send path; keep review-only drafts when disabled and leave unrelated editors unchanged (#2585-dfc2).
- Require a browser acknowledgment before Design Mode start succeeds, receive commands without a sidebar, report missing eval consent immediately, reject disconnected command queues, and close the dedicated browser on Stop (#2596-b9c6).
- Keep dotted link underlines and wrapped hover underlines aligned with terminal text during smooth scrolling (#2582-13dd).
- Keep Session Chat and its composer on the destination repository when a progress toast's reporting terminal has closed (#2579-6271).
- Permit the native notification plugin's startup permission probe in every app-owned desktop window (#2568-a5d5).
- Keep repository structure available when a local branch has unrelated history; retain that branch as unmerged (#2569-b40f).
- Offer a detected ego executable in inactive AI Chat with an explicit Use this confirmation; preserve manual setup and existing paths (#2561-9861).
- Add dismissible contextual tips for long-running agents, optional global hooks during agent setup and disabled temporary-server-error retries. Defaults stay unchanged (#2562-d363).
- Connect PR popovers, unresolved-thread counts and PR notifications to the exact Tasks conversation, with a GitHub fallback and a return action to an existing branch/worktree (#2559-dc9e).
- Preserve the name and TUIC address when Telegram replies fall back from an exited agent; identify the receiving session or unavailable target, and document coordinator registration after restart (#2640-1cbf).
- Restore Compose typing after clicking the session Chat transcript, without changing selection, copy or shortcuts (#2554-0ee4).
- Retire Terminal Chat pending bubbles when native receipts truncate or redact the submitted prompt (#2542-49c3).
- Keep mobile Markdown images, review saves and Back navigation in the destination folder after opening a local link.
- Reconcile paused typed workflow commands after restart without replay; stop local gate child groups, redact JSON-escaped secrets, bound remote result envelopes, release known no-start failures, and pass the wrapper freeze identity (#2512-5a42).
- Keep collapsed Compose chrome in the shared Button primitive, without changing its idle, hover or keyboard-focus appearance (#2555-29b4).
- Restore the collapsed Compose handle’s transparent idle chrome and muted label. Hover and keyboard focus reveal the button without fading its queue count (#2551-7a80).
- Preserve `automations.json` during external in-place saves. Incomplete or invalid reads report errors without quarantining the live file or losing the completed edit (#2548-0bc7).
- Restore session quota for Codex profiles with Codex 0.166 by loading the selected profile file through supported App Server configuration overrides. Preserve profile-relative paths, and reject App Server's invalid-configuration defaults fallback (#2541-18a3).
- Discover and verify Gemini CLI JSONL sessions for the matching project, with legacy JSON resume support (#2543-4bbf).
- Stop superseded ACP workflow reviewers through their managed connection and require OS process absence before repair (#2511-37f0).
- Retire older unmatched terminal Chat prompt bubbles when a later send reaches the transcript, so local slash commands cannot block subsequent receipts (#2540-b929).
- Keep terminal search below the Context and CLI/Chat switch row so navigation and close controls stay reachable in narrow panes (#2538-c082).
- Keep Claude native question previews out of wrapped answer labels in desktop Chat and mobile; show the selected preview, question tabs and Chat about this action (#2536-8e18).
- Preserve current-generation checks after workflow all-Join, honor each bound critic FIX, route typed join failures correctly, and re-evaluate concurrent check admission without pausing valid sibling work (#2509-0e2f).
- Raise built-in secondary and muted text contrast on all neutral chrome surfaces, share desktop/mobile startup foregrounds, and remove the collapsed Compose label and queue-count fade (#2506-22b0).
- Preserve the beginning of long Claude CLI dictation by framing it as a bracketed paste, including review-only delivery (#2502-571c).
- Open local `tuic://open` links from Markdown in desktop and mobile/browser views. Route Markdown, images, HTML and directories to their proper views, including cross-worktree targets; keep network external-text reads restricted to registered repositories (#2497-ec72).
- Apply collective zoom shortcuts to all open Markdown and code editor tabs as well as terminals (#2499-1156).
- Truncate long mobile session and file names, preserve badges and actions, and wrap unbroken Progress text (#2493-061e).
- Apply the mobile Chat font setting to all assistant prose, including earlier explanatory blocks (#2492-4944).
- Keep mobile session Chat Copy below answer text instead of over its first line (#2490-276a).

## [2.0.0-beta.5] - 2026-10-29

### Added

- Add opt-in archived worktree retention in days, with global and per-repository settings, recorded archive age, recoverable commit refs and named cleanup results (#2469-c93f).

- Add temporary, opt-in mobile Send press diagnostics with bounded event timing and viewport metadata mirrored to the host log, without draft text (#2462-5839).
- Show queued prompt text in mobile terminal CLI and Chat, including prompts queued from CLI or desktop, with Cancel and Clear all actions (#2463-ad1c).

- Show the Archive workspace safety checklist with backend file, commit and open-session counts. Disable Delete on failed checks and keep dirty or unmerged work when Archive is selected (#2453-2ec7).

- Add default-off incoming PR reviews with durable per-head deduplication, stale-result suppression and host-only COMMENT publication pinned to the GitHub SHA; never retry uncertain review writes (#2327-1ca0).

- Accept write-only task secrets with a TTL, inject them into scoped child environments, and mask terminal output before HTTP, WebSocket, history and capture publication. Expiry revokes new injection; existing session masks remain until teardown (#2319-02f6).
- Add opt-in per-repository issue triage with operator-attested read-only profiles, trusted-author admission, durable policy-versioned decisions and host-owned rejection comments/intake labels. TUIC does not enforce credential isolation; uncertain publication is not replayed (#2324-424d).
- Opt labelled-issue intake into a pinned native story workflow; require current independent review and configured checks on the pushed commit before opening its draft PR, with findings in the draft body (#2325-10c4).
- Offer a red Delete alternative in the Archive workspace dialog for clean, integrated workspaces with no live sessions; recheck safety before permanently removing the checkout and local branch (#2446-2de7).
- Retain event-run publication URLs, exact publication intent and failure/refusal decisions across restart; reconcile uncertain PR creation by lookup without blind retries and record filtered/duplicate admissions (#2326-98f1).

### Fixed

- Keep the CLI | Chat switch on the Context row in both modes, and reserve equal content clearance with or without Context, including 44px touch controls (#2488-369b).

- Centre the CLI | Chat switch on the terminal Context header without crossing its divider, and keep its position unchanged between modes (#2485-31ce).
- Restore terminal keyboard focus when returning from Chat to CLI, including native-answer and unavailable-Chat paths, without taking focus from another editor or inactive pane (#2484-9adb).

- Avoid a queue-load alert in every empty mobile terminal session when an older host has no queue-read endpoint; retain errors for known pending work and other read failures (#2481-024a).

- Align the Smart Prompt editor on one label/control grid, use readable placement names, and add a shortcut clear action (#2479-4866).

- Reserve one in-flow slot for Git Changes row stats and actions, prevent long paths and focused-row overlap, simplify section headers, and align compact commit controls (#2478-456b).
- Show "Unavailable" instead of 0% in the Claude usage Extra Usage card when `extra_usage.utilization` is null (PR #129, #2468-94c1).
- Align the answer rule for fully answer-marked Chat lists with the paragraph rule, keeping bullets inside the list gutter and mixed-list siblings unruled (#2477-8ea9).
- Keep new worktrees clean when shared-store directories use directory-only ignore patterns, without hiding untracked stores in the main checkout (#2476-b3eb).

- Publish relay peer presence with room admission so simultaneous connections do not restart the pairing handshake during a pending stats write (#2470-4d10).
- Keep parallel worktree rename journal records intact and stop automatic archive from treating a fresh empty start commit as merged work (#2475-ab3a).

- Show unavailable Claude enterprise/spend-based utilization instead of a false 0%, while retaining available credit totals and real zero usage (#129, thanks to @jklap).
- Save automation run output as plain text without terminal escape codes, and retain the newest text within its byte limit after cleaning on a UTF-8 boundary (#2467-5cda).

- Normalize redundant leading slashes in native file-tab URLs before storing the path, so Copy Path uses `~/…` for home files (#2466-7f4f).

- Reconcile the first mobile composer edit with an existing terminal draft so dictated text does not silently append to a hidden slash command. Render Claude slash-command user messages as a command chip and arguments instead of raw XML (#2460-5a96).
- Keep the mobile CLI/Chat header selection visibly aligned with the open view, including session entry and reconnects (#2459-a5af).
- Recognize ego project-trust prompts ending in `? [y/N]`, including hard-wrapped paths, so mobile shows awaiting input and Yes/No controls (#2461-1403).

- Preserve unchanged sibling worktree monitoring snapshots after Windows Git-directory metadata notifications, without suppressing child index/ref/config changes (#2310-6e76).
- Preserve quoted Windows profile paths when resuming agents, retain per-repository worktree-storage overrides across native path spellings, and report cross-project workflow requests as client errors (#2310-6e76).
- Stop external speech command descendants on timeout or cancellation, so shell-wrapped engines and test sleepers do not remain running (#2455-f617).

- Refresh expanded Files tree folders after external file or folder changes, including non-Git roots and nested repositories; reload collapsed folders when reopened (#2452-8076).
- Mask split Basic-auth credentials, unfinished escape sequences at process exit, and overlapping secret tails before terminal output publication (#2319-02f6).

- Start terminal Compose at one line, grow with the draft up to its existing 96px editor height, and scroll longer drafts inside (#2447-9d28).

- Keep known remote daemon versions visible after connection failures and explain updating and restarting an outdated daemon as a possible remedy for HTTP 403 Untrusted Host (#2445-fc5d).
- Detect configured labelled-issue intake in event-driven setup guides instead of requiring a dedicated tool action; name the remaining triage, review-gate and PR-trigger gaps (#2328-15f2).
- Filter mobile Sessions by tapping the Working, Idle and Awaiting counters. Select multiple states, including empty states, without changing global counts or search and sort (#2458-ba9d).

## [2.0.0-beta.4] - 2026-10-28

- Index native stories and notes through the mdkb daemon without project files; preserve mutations while the daemon is down and reconcile durable revisions on reconnect (#2333-b498).

### Changed

- Show an explicit telemetry-off state in the MDKB dashboard instead of treating disabled hook metrics as zero activity (#2442-61f6).

- Shorten the terminal Compose newline hint to Ctrl+Enter and hide shortcut hints in compact panels instead of wrapping (#2411-c7c9).

- Keep the open AI Chat conversation in sync across desktop, phone and tablet, including reconnect. Session CLI | Chat remains per device (#2403-e711).

- Send terminal Compose drafts with Enter; use Ctrl+Enter or Shift+Enter for a new line. Shift+Ctrl+Enter still queues for the next idle moment, and IME candidate confirmation does not send (#2395-ed27).

### Added

- Show the Archive workspace safety checklist with backend file, commit and open-session counts. Disable Delete on failed checks and keep dirty or unmerged work when Archive is selected (#2453-2ec7).
- Add default-off incoming PR reviews with durable per-head deduplication, stale-result suppression and host-only COMMENT publication pinned to the GitHub SHA; never retry uncertain review writes (#2327-1ca0).
- Accept write-only task secrets with a TTL, inject them into scoped child environments, and mask terminal output before HTTP, WebSocket, history and capture publication. Expiry revokes new injection; existing session masks remain until teardown (#2319-02f6).
- Add opt-in per-repository issue triage with operator-attested read-only profiles, trusted-author admission, durable policy-versioned decisions and host-owned rejection comments/intake labels. TUIC does not enforce credential isolation; uncertain publication is not replayed (#2324-424d).
- Opt labelled-issue intake into a pinned native story workflow; require current independent review and configured checks on the pushed commit before opening its draft PR, with findings in the draft body (#2325-10c4).
- Offer a red Delete alternative in the Archive workspace dialog for clean, integrated workspaces with no live sessions; recheck safety before permanently removing the checkout and local branch (#2446-2de7).
- Retain event-run publication URLs, exact publication intent and failure/refusal decisions across restart; reconcile uncertain PR creation by lookup without blind retries and record filtered/duplicate admissions (#2326-98f1).

- Allow headless release daemons to use `--credential-file` with a read-once mounted JSON vault and process-local credential changes, without an OS keyring or session bus (#2343-5358).
- Draft a New story from a plain request with **Fill with AI**, review every field before saving, and cancel the owned model turn without discarding the request (#2357-a8f2).
- Show stories from all plans together in List and Kanban, with plan labels, shared filters and plan-bound story actions (#2358-b0b2).
- Accept launch-only ACP connection environment overrides over HTTP and IPC without retaining credentials in connection state; reject env-bearing reuse until disconnect (#2320-f493).

- Show exact-session ego context and cost in the shared status-bar usage slot. Use the live terminal executable, keep unknown values hidden, and show complete spend and subscription API equivalents independently. Read v4 observed context capacity and provider remaining limits, with current-key identity and hover provenance (#2386-6f7c).
- Show a pulsing **Working…** row in session Chat after Send and while the CLI agent is busy on desktop and mobile, without covering questions or permission prompts (#2397-06b6).

- Organize the AI Chat composer into a compact card with repository pinning, draft parking, input/send and live context/model details (#2394-e3c4).

- Send selected Markdown text to an open AI Chat composer as a quoted file-and-line reference on desktop and mobile, preserving source lines around inline and reference-style links (#2361-8099).

- Show all queued commands and messages in a muted pill on the collapsed Compose button, with a command/message breakdown on hover or focus (#2339-056c).

### Fixed

- Preserve unchanged sibling worktree monitoring snapshots after Windows Git-directory metadata notifications, without suppressing child index/ref/config changes (#2310-6e76).
- Preserve quoted Windows profile paths when resuming agents, retain per-repository worktree-storage overrides across native path spellings, and report cross-project workflow requests as client errors (#2310-6e76).
- Stop external speech command descendants on timeout or cancellation, so shell-wrapped engines and test sleepers do not remain running (#2455-f617).
- Refresh expanded Files tree folders after external file or folder changes, including non-Git roots and nested repositories; reload collapsed folders when reopened (#2452-8076).
- Mask split Basic-auth credentials, unfinished escape sequences at process exit, and overlapping secret tails before terminal output publication (#2319-02f6).
- Start terminal Compose at one line, grow with the draft up to its existing 96px editor height, and scroll longer drafts inside (#2447-9d28).
- Keep known remote daemon versions visible after connection failures and explain updating and restarting an outdated daemon as a possible remedy for HTTP 403 Untrusted Host (#2445-fc5d).
- Detect configured labelled-issue intake in event-driven setup guides instead of requiring a dedicated tool action; name the remaining triage, review-gate and PR-trigger gaps (#2328-15f2).

- Relaunch updated Linux headless daemons from their startup executable path instead of the deleted running inode (#2343-5358).

- Stop automatic remote connection retries after HTTP 403 Untrusted Host, retain the cause and manual reconnect, and log unchanged failures only once (#2438-4c2f).
- Apply the existing subagent-silence setting to mobile/PWA sounds and session Web Push, preserving parentage across asynchronous exit teardown (#2342-4a1c).

- Keep hidden terminal panes out of unsized warnings, avoid duplicate API-error handlers after reconnect, and log successful MCP peer rebinds at info instead of warn (#2439-027f).
- Remove the permanent manual-prefix hint from New story without changing `[MANUAL]` criteria (#2444-9461).

- Share bounded, cached ego usage reads between the status-bar badge and session details to avoid repeated or overlapping CLI processes (#2431-0847).
- Keep event-run draft PR configuration and git reads off async runtime workers, so slow publication prerequisites do not block unrelated async work (#2428-cd8d).
- Do not turn successful Claude tool-result auth or transport diagnostics into sticky agent API-error badges (#2429-a18d).
- Tell agents to use TUIC managed peers for delegation or parallel work through the launch playbook, with an MCP fallback and the existing Claude Code isolated-task exception (#2441-bbcf).
- Refuse archival of unresolved story prerequisites with open dependents, and require restoring archived unresolved work before adding a dependency to it (#2426-821e).
- Explain how to restore an archived plan when New plan selects its existing source, instead of silently hiding the result; preserve the plan and avoid duplicates (#2425-5cfa).
- Show nested MCP capability switches as off and non-editable while their parent denies access, preserving saved child preferences until the parent is enabled (#2433-2f3f).
- Match story title edit validation to the backend limit of 200 Unicode characters, without truncating drafts (#2427-a125).
- Keep the Remote Access QR code stable across unchanged status polls, while refreshing it for listener, address and token changes (#2432-edf6).

- Explain missing local development IPC commands as a backend/frontend version mismatch with manual restart guidance; hide AI Chat Retry when retrying cannot update the running backend (#2409-aa48).

- Share idle sleep-prevention process checks on a five-second cadence outside the native assertion lock, while retaining holds for new backend work and unknown or stale process state (#2419-4d16).
- Retrieve all labelled open issues for automation intake, including issues outside the sidebar's latest 30, while preserving sidebar filters and capacity retries (#2415-dccf).
- Keep repository structure available when a branch reflog is empty or absent; classify that branch as unknown without repeated refresh errors (#2437-b45b).
- Preserve Claude subscription metadata when mobile quota refreshes the account cache shared with desktop (#2420-f7a6).
- Keep agent and panel Ideas in the same registered repository collection across Windows canonical paths and symlink aliases, including existing Ideas (#2414-9805).

- Use one backend address preference for phone secret entry and Remote Access pairing: active Tailscale HTTPS, then LAN, with HTTP-only network fallbacks (#2423-902c).

- Settle unspawned workflow implementation attempts from approved manual QA instead of launching another implementer on resume; keep non-startable stories paused (#2416-52e8).
- Do not show bare repository metadata as a missing checkout, including when refreshing from a linked worktree (#2413-19e4).

- Keep TUIC-archived external worktrees and former-storage checkouts out of live sidebar and MCP inventory without hiding unrelated `__archived` folders (#2412-11f3).
- Stop stable idle timer ticks from repeatedly retrying orchestrator mail wakes blocked by a user draft; retry on new Ready confirmation without changing queued-command flushing (#2418-fd33).
- Restart mobile terminal streaming when returning to the PWA after socket retry exhaustion, without reopening confirmed ended sessions (#2422-a267).
- Send AI Chat prompts that start with a multi-component absolute path while keeping unknown slash commands and unsupported host actions in the composer (#2421-6e0a).
- Recover live but unresponsive stdio MCP upstreams after two consecutive failed health probes, without changing ordinary tool-call reply timeout behavior or respawn throttling (#2417-793a).
- Preserve Jira description and custom-field editor values, literal ADF text, registered Data Center account mode, and required-description create validation (#1694-161f).

- Serve headless manual TLS connections with HTTPS, SSE and WSS instead of plaintext HTTP; fail invalid certificates before bind and report the live TLS listener mode (#2344-59cf).

- Start the AI Chat connection on Retry after a failed initial connection, without requiring Send (#2407-84f5).
- Connect AI Chat automatically when opened and retain its selected transcript after disconnect. In-chat model changes keep the conversation and apply to the next turn; global model defaults remain for new runs (#2404-e946).
- Keep GitHub polling paths on their owning machine after repository additions, removals, parking and disk adoption (#2346-b5b1).

- Stop retrying unavailable PTY child status forever during close or kill, so that error cannot prevent desktop Quit from finishing (#2406-e4e1).
- Keep sleep prevention active for background agent jobs, detached runners and managed `keep_open` work, even when a terminal is idle or the WebView is hidden; retain the user opt-out (#2402-12a0).
- Open a fresh AI Chat tab without first replaying the saved conversation, so an old greeting title or refused replay cannot replace or block New chat (#2405-86c5).

- Keep mobile session usage visible across session polling updates and show one plan heading above its quota windows (#2400-d006).
- Forward cancellation through all Jira Tasks requests and reject assignee lookup without a configured project instead of sending `project=undefined` (#2387-4c05).

- Remove the persistent mobile dictation failure label and red failure mic state; keep the failure detail in its toast and announce mobile toasts to assistive technology (#2399-e2ae).
- Preserve unsent drafts when At-Capacity Retry and Claude Wakeup submit idle prompts by using the atomic empty-composer check. Rejected attempts do not consume retry or wake budgets; busy-time error-loop nudges remain a separate deferred path (#2389-258c).

- Keep the mobile composer border on the text editor only, clear editor focus when tapping the mic, and avoid a second recording border while retaining keyboard focus rings (#2398-1de9).
- Show ACP slash command offers in AI Chat with descriptions, input hints and keyboard/mouse completion. Route `/compact`, `/fork`, `/quit` (`/q`), `/new`, `/clear`, `/usage`, and advertised pause/resume actions to host controls; keep unknown commands out of model prompts (#2393-19fc).
- Automatically compact an exhausted ego AI Chat conversation and retry the submitted prompt once in its continuation; stop with an error if recovery fails. Keep composer drafts during compaction and allow sends in other conversations (#2392-b2e3).
- Give session Chat and AI Chat one 14px default typography scale, and make both follow terminal zoom steps; AI Chat follows the active terminal (#2396-66e2).

- Keep new and restored AI Chat conversations usable when ego’s saved-conversation list fails or is slow (#2383-f1a1).
- Show the agent's reasoning choice label in the AI Chat summary instead of its internal unselected value after a model change (#2388-53a8).
- Make the desktop AI Chat model, reasoning and mode summary open Session settings, and keep its menu action visible with an explanation while options are unavailable (#2385-1694).
- Keep the AI Chat conversation picker on the selected transcript when saved conversations arrive or refresh, instead of showing another attached session (#2391-8d6a).

- Allow remote terminal WebSocket streams over SSH and Direct HTTP(S) connections in the macOS desktop CSP, fixing blank terminals with “The operation is insecure” (#147, #2382-97aa).

- Make private secret-form SSO HTTP(S) links selectable, clickable and copyable with the same browser and copy controls as phone links; keep other display values as plain text (#2381-1c72).

- Keep Windows worktree cleanup on the selected Git installation launcher and avoid empty submodule shell scans during fresh workspace safety listings (#2310-6e76).
- Request Projects write consent at GitHub login and explain read-only boards without disabling repository actions (#2338-0cfd).

- Align New story actions with Edit plan, move story Edit into its header, and explain disabled dependency actions (#2380-23f1).
- Give Edit plan and New story a full-width editor, let users choose repository plan documents, show the complete source and disabled-Save reason, and group archive actions with plan actions (#2356-5c36).

- Make private secret-form phone links selectable, absolute, clickable and copyable, with a shared QR code and guidance when Remote Access is off (#2378-c2eb).
- Remove the detached double blue focus ring from shared text fields, including Markdown comment popovers, while preserving keyboard focus on other controls (#2377-e02e). Keep the same shared focus appearance in story, plan and workflow editors.
- Align MCP capability labels, help and migration warnings with other Settings rows, and place ego immediately after Local tools in General (#2374-cfc7).

- Keep Settings scroll and focus stable while launch instruction previews refresh, and explain each launch module with contextual help (#2373-2313).

- Keep sentence periods out of detected terminal file paths so cwd-relative Markdown links open correctly (#2372-b60e).
- Remove stale Markdown block and list-item comment highlights after deletion, so deleted comments cannot reopen (#2371-1fbd).
- Include saved profile discovery in the compact automation tool guide and preserve its full help guidance (#2370-bf4a).

- Keep AI Chat message actions below their answer without overlapping the next message; use compact Copy and Fork controls and remove redundant code-block Copy buttons (#2366-0408).

- Keep isolated agent-test runtime temp outside ego’s shared scratch grant so AI Chat can prove its confined filesystem perimeter without changing grants (#2364-0737).
- Report unresolved automation profiles at desktop startup and after profile changes, include failure reasons in the bell, and group identical run failures with a direct profile repair action (#2360-f7ca).
- Keep MCP initialize instructions unchanged by live terminal and peer churn; current inventory remains available through session and agent tools (#2362-95a9).
- Keep Plans and Stories visible when changing plans, stories or filters while notes load (#2354-a8a3).

- Show readable story transition labels, criterion numbers and text, and compact session actors with full-ID tooltips (#2355-bb93).

- Keep the toolbar repository filter and manual sidebar density controls blue while active, independent of shared button stylesheet order (#2353-9fca).

- Show a loading state while terminal Chat reopens its transcript instead of briefly claiming that the conversation has no messages (#2331-cea2).
- Keep the mobile session menu inside the available pane, deduplicate Markdown files, and share readable quota descriptions and local reset times with desktop usage cards.
- Start allowlisted GitHub issue intake polling on the owning headless daemon without a UI, retain it across client filter/stop calls, and report unregistered intake repositories (#2323-c294).
- Add `make agent-test-github` and its stop target to reuse the persistent `agent-test-ghlive` login across authorized GitHub live checks, instead of selecting a fresh credential namespace for each agent.

- Attach restored AI Chat tabs before sending, and automatically open a fresh conversation when ego no longer has the saved session, including when reopening the desktop panel (#2348-8927).
- Stage elevated mdkb installs, Tailscale certificate provisioning (TLS private key) and Linux `.deb`/`.rpm` installs in fresh private 0700 temp directories instead of predictable `/tmp` paths another local user could pre-create or swap; remove the scratch directory when a package install fails (PR #135).

- Quantize the mouse wheel forwarded to mouse-reporting apps (Claude Code, vim, lazygit, htop) to one SGR notch per line height, capped at 3 per event, so a macOS momentum flick no longer sends hundreds of notches; Shift+wheel now reaches TUIC scrollback, scrollback gesture acceleration is capped at 2x, and SGR mouse reports no longer leak into the reconstructed input line used for busy detection (PR #128).
- Show Claude usage for enterprise and spend-based plans: when no windowed rate bucket is populated, the status-bar ticker and Rate Limits section fall back to `extra_usage` instead of "no data" (PR #129).
- Kill an SSH tunnel's whole process group on shutdown and wait, bounded, for confirmed exit, so forked `ProxyCommand` grandchildren are no longer orphaned; refuse tunnel starts once shutdown has begun (PR #132).
- Keep the File Browser and Git Panel available while a per-repo auto-consolidated worktree workspace is active; only the manual cross-repo Global Workspace suppresses them (PR #133).
- A ghost pane tab (its terminal, diff, Markdown or editor entry is gone) no longer wedges a split open or defeats Reset Panel Sizes; Reset rebuilds the active Global Workspace layout, switching workspace scope keeps keyboard focus on the active tab, and the saved non-terminal pane selection is restored (PR #134).
- Read the rich sidebar's subagent flow and a repository's git state at once when the system clock was set back, instead of waiting out the skew (PR #136).
- Cancel the Markdown tab's pending focus animation frame on re-activation and unmount, so a late frame cannot focus a detached wrapper (PR #137).
- Handle denied clipboard writes (common in browser/PWA mode) in Branches "Copy Name", Remote QR "copy URL", Generators copy buttons and "Copy Block Output": they log instead of raising an unhandled rejection and no longer show a false "Copied" state (PR #138).
- Resolve a repository's default branch from the tracked remote or any other remote, including remotes not named `origin`, instead of guessing a local main/master; keep the default branch tracking its upstream (PR #139).
- Merge-and-archive and Update-from-base (merge strategy) no longer fail with "Not possible to fast-forward" when Git config sets `merge.ff=only` or the target branch's `mergeOptions` select `--ff-only` (PR #140).
- Fix plugin updates failing with "Failed to backup data/" on Linux: the backup stays on the plugins filesystem, is restored if the install fails part-way, and URL installs download into a private auto-removed temp file (PR #141).
- Stop the mdkb client from falling back to a predictable `/tmp/.mdkb/daemon-hook.sock` when the home directory is unknown; it now treats that as "no daemon" (PR #142).
- Stop a remote's `HEAD` symref (for example `refs/remotes/origin/HEAD`) leaking into branch lists as a phantom branch, and classify remote branches from the full refname so non-`origin` remotes and local branches such as `origin/foo` are reported correctly (PR #145).
- Explain a named instance's Unix socket path that cannot fit `sun_path`: one error names the length, the 103-byte limit, the longest `TMPDIR` that would hold it and `TUIC_SOCKET`, and the doomed bind retries are skipped (PR #146).
- Keep the 2.0 website's reveal content readable without JavaScript (#2369-324c).

### Changed

- `make build` and `make build-dmg` no longer fail locally with a missing-private-key error: updater artifact signing is skipped when `TAURI_SIGNING_PRIVATE_KEY` is unset; CI and release builds that set the key are unchanged (PR #131).
- Warn, without failing, when a frontend entry reaches 98% of its gzip budget in `scripts/report-frontend-bundles.mjs --check` (PR #130).
- Run every Rust test binary that links `tuic-test-support` against a fixed hermetic gitconfig, so a developer's `merge.ff`, `url.*.insteadOf`, rerere, signing or hooks-path settings no longer fail tests (PR #144).
- Build the 2.0 website with area pages, a film and a download page.

### Community

- [@jklap](https://github.com/jklap) — terminal wheel and scroll fixes (#128), Claude usage for enterprise plans (#129), bundle-budget warning (#130), local builds without an updater signing key (#131), SSH tunnel shutdown (#132), panels during worktree consolidation (#133), pane-layout ghost tabs (#134), private temp directories (#135), clock-skew handling (#136), Markdown tab focus frames (#137), denied clipboard writes (#138), default-branch resolution (#139), `merge.ff=only` merges (#140), plugin backup location (#141), mdkb daemon socket (#142), hermetic test gitconfig (#144), remote HEAD symref classification (#145), Unix socket path budget (#146)

Earlier contributions not credited before:

- [@paulovitin](https://github.com/paulovitin) — branch and worktree labels (#29), Keep-worktree cleanup (#40), worktree sidebar resurrection (#41), stale worktree directories and async create/remove (#48), terminal selection viewport and dead-key duplication (#55), renamed-tab title (#83), collapsible terminal tab list (#85), quiet worktree checkout output (#88)
- [@Sbaia](https://github.com/Sbaia) — dictation permission (#2), microphone entitlements (#14, #15)
- [@sky10p](https://github.com/sky10p) — Windows navigation guard for `tauri.localhost` (#3)
- [@fnicolelli-ls](https://github.com/fnicolelli-ls) — new theme and extralight font (#11)
- [@antoniovizuete](https://github.com/antoniovizuete) — server-side plugin capability registration (#12)
- [@pabloalcaraz](https://github.com/pabloalcaraz) — fix for a permanent blank terminal from a stuck in-flight flag (#46)
- [@nyagihime](https://github.com/nyagihime) — ignore Enter during IME composition in the notes panel (#113)

## [2.0.0-beta.3] - 2026-10-26

- Serve shared GitHub poller controls and repository status, PR and issue reads from headless `tuic-remote`, with the existing transport authentication (#2345-49f0).

- Warn in development when Cargo dep-info inputs or a rebuilt executable outdate the running Rust backend; keep unrelated frontend-only landings quiet (#2332-3eef).
- Keep final agent API failures red through idle and failed auto-retry; detect wrapped Claude connection loss/auth/JSON errors, Codex native and legacy final errors, and ego provider-failure receipts (#2335-9c03).

- Remove inherited rustup proxy state from new terminals so repository toolchain pins apply; preserve explicit run-config toolchain overrides (#2318-4b44).
- Extend the existing orchestration silence control to all sounds and OS notifications from agent-spawned sessions, while preserving Activity, bell entries and urgent user cards (#2341-be90).
- Keep the GitHub monitored-repository count independent of expiring query results, and prevent queued or late poll requests from restoring retired monitoring entries (#2336-da0a).

- Isolate repository-local settings read failures so healthy repositories refresh and unavailable repositories retain their last successful values (#2336-da0a).

- Default Markdown reviews to the agent that opened the document on desktop and mobile, while preserving an explicit review-agent choice (#2329-dc53).

- Keep Markdown list comment actions outside the full list so nested bullets, numbers and task checkboxes stay unobstructed (#2330-6ef8).
- Align Workflow Designer actions and draggable palette controls with shared desktop and touch geometry; preserve draft rows and graph cards (#2259-9345).
- Keep SSH discovery Probe actions separated with shared settings row spacing, and hide remote update actions when the current build clears the out-of-date warning (#2337-6a62).

### Fixed

- Keep warm Codex discovery and Claude Usage caches reusable when Windows reports directory metadata notifications; retain file updates and directory replacement recovery (#2310-6e76).

- Restore SQLite Viewer database loading and save feedback, and Wiz Kanban toast feedback, through the documented plugin host-message envelope (#2340-ede3).
- Preserve the resolved speech engine when saving voice settings, so an inactive external command cannot silently replace the Italian Edge voice.
- Resolve worktree removal through the same fresh inventory as the sidebar, including symbolic branch names; deleting an alias keeps its target branch (#2334-ca53).
- Return `removed` after idempotent secret removal instead of the ambiguous `missing`; document backend-wide names and reconnect lifetime (#1520-46b1).

- Bind session Chat text to the terminal zoom level, including active and all-terminal zoom shortcuts (#2322-c113).

- Restore toolbar density in panel headers, view toggles and filters while keeping Settings forms at 36px and mobile targets at 44px (#2316-2f6b).

- Accept direct replies to idle conversational progress waits while preserving native modal guards and reporting their prompt kind (#2314-cf94).

- Recover queued ego wakes after a fresh empty composer supersedes stale tracked input; report parked entries and their blocker in session inventory (#2313-dd6d).

- Align shortcut Rebind and global-hotkey Clear actions with shared desktop and touch targets.

- Use shared control geometry for Telegram settings without panel-level sizing overrides.

- Align Smart Prompt editor actions with shared control targets while preserving variable list rows.

- Align repository export and consolidation controls with shared desktop and touch targets.

- Align plugin settings actions and documentation icons with shared control targets.

- Add shared icon-only button targets with optional circular presentation.

- Align GitHub settings actions with shared desktop and touch button geometry.

- Align agent settings and launch-editor controls with shared desktop/touch geometry and native validation states.

- Share native invalid-field borders and installed/removal toggle states across UI controls.

- Add a shared compact auto-grow textarea with bounded growth and native scrolling.

- Add shared connected button groups for split actions with one divider.

- Add shared square-edged stretch button geometry for container-height edge actions.

- Align Settings actions, including Remote Access Recheck, presentation action slots and account/list field actions, with shared 36px desktop and 44px touch controls; keep navigation and search results as layout rows.

- Share preset and clear color-swatch targets through the UI design system, with native button selection and 44px touch targets.

### Added

- Promote Settings switches, range sliders and custom colour inputs into shared UI primitives with consistent row-height and touch targets (#2302-35d9).

- Add a shared Button primitive with standard action variants, compact sizing and touch targets aligned with form controls (#2296-2bf2).
### Added

- Add, list and update Ideas through the planner API, CLI and workflow MCP tool, with source tracking and race-safe panel synchronization (#2295-abd3).

### Fixed

- Pass canonical Windows worktree destinations to Git without the verbatim prefix, and remove expired attachment grants from resumed agent commands across configuration-path aliases (#2310-6e76).

- Read Android shared files from the active service worker cache so they reach the mobile chat draft after a cache version update (#2304-48f8).

- Show the cached mobile connection-test landing when the server is unreachable, even with a cached app shell; show an actionable in-app outage state and recover automatically after a resumed or stalled connection (#2294-078f).
- Require every `+term` in MCP tool search to match the tool name before limiting results; keep exact `select:<name>` queries free of ranked fallback (#2300-6355).
- Delete file-browser symbolic links without following their targets, including unavailable links, and show deletion errors (#2301-e76f).

- GitHub Settings now shows every requested OAuth scope from the same value used by login (#2293-8674).
- Align the Stories List/Kanban switch with the shared select height on desktop and touch layouts; guard feature CSS against new control-size overrides (#2182-ef2c).

- Identify Activity Dashboard sessions by repository name and linked-worktree branch, including detached dashboards; keep folder names for sessions outside repositories (#2180-5105).
- Replace the mobile Sessions Active total with Working, Idle and Awaiting counts that share each row badge state, including the Working hold across poll updates. Agents running sub-tasks count as Working. Finished sessions are not counted (#2181-c98f).

- Keep mobile CLI output at the bottom when the keyboard or viewport resizes, without moving a reader who scrolled up (#2179-e598).

- Deliver queued user commands when an idle agent is waiting on a blocked progress report, without bypassing native questions or permission dialogs (#2177-053d).

## [2.0.0-beta.2] - 2026-10-24

- Show append-only notes and workflow receipt references in native story detail, with an add field, retained drafts on failure, and an explicit refresh for agent-added notes (#2172-6dee).
- Show native story origin, plan step, revision, claiming session and transition history in story details; allow plan-step origins during creation (#2173-84e0).

- Add append-only native story notes with backend actor/time/revision provenance and validated workflow receipt references through the shared story service (#2172-6dee).
- Add a Plans-column editor with Save/Cancel and retained drafts on conflicts, backed by atomic revision-checked native plan title/source updates through the shared MCP, HTTP, IPC, and CLI service; include corrected metadata in workflow planning and verification subjects, and refuse source replacement while a plan coordinator is active (#2170-d828).

- Add server-side native story state/priority/type filters and optional bounded keyset pages without changing legacy full-list reads or workflow dispatch order (#2174-6b3f).
- Show native ego selector controls on mobile when a question arrives or a waiting session opens. Reopen the question after a `selection_required` reply refusal without losing or sending the draft (#2176-03d3).

- Filter native stories by open/closed status and optional type, including untyped records, and switch between list and a native Kanban view; retain these controls across detach and reattach (#2167-eedb).

- Plans and Stories now keeps a stable dialog size and supports the shared detach and bring-back window controls (#2166-11aa).
- Add one atomic, revision-checked `update_story` action for native story metadata, optional problem/risk, ordered criteria and dependencies; preserve checks only for unchanged requirements and refuse active ownership (#2169-bf61). StoriesDialog now exposes the amendment as one Edit form with Save/Cancel and revision-conflict handling; QA remains non-editable. Criteria use separate ordered entries so multiline requirement text is preserved during edits.

- Report HTTPS active only while the TLS listener is running, and read Tailscale certificates from stdout to avoid macOS app sandbox write failures (#2165-b4de).
- Native stories enter QA when only manual criteria remain. MCP, CLI, project summaries and run incidents distinguish human checks from development work; revision checks and existing story documents are retained (#2168-7fbc).

- Use the non-overlay iOS status bar for newly installed mobile PWAs. An iPhone simulator check confirms this removes the 62pt bottom band without changing the CLI composer's 4px padding or keyboard viewport sizing. Existing Home Screen installs need removal and reinstallation to load the status-bar setting (#2116-0213).
- Preserve duplicate-branch checkouts as read-only diagnostics, show missing registrations with repair guidance, propagate discovery errors without caching empty results, and retain bisect/relative-gitdir rebase identity (#2157-eb64). Missing detached registrations also stay out of automatic orphan cleanup, including Ask countdowns; explicit removal remains available.

- Terminal Chat now limits its green answer bar to the CLI answer region instead of the whole assistant message on desktop and mobile (#2158-4b3d).

- Identify symbolic links and their target kind/path in Files; explain outside-repository link refusals without adding read access (#2155-5da6).

- Show session-bound account quota or ego session tokens and cost in the mobile session menu, with explicit loading, unavailable and stale states. Remote sessions use their owning daemon; Claude refreshes never trigger inference (#2150-4e0c).
- Show sidebar status diagnostics once and omit removal warnings for main checkouts (#2152-765e).

- Retain the existing bounded ticker retry when newer reader output arrives during a frame send; input credits, spacing, rate floors and receipt gates are unchanged (#2040-16b2).

- Stop desktop receipt and recovery feedback from generating frames after terminal output goes quiet. Keep paused damage and bounded bulk-output pacing; native echo still exceeds one frame in measured p95 samples (#2040-16b2).
- Delete Worktree on a clean, integrated checkout now says what happens: the confirm dialog is titled "Archive workspace?" with an Archive button, states that the branch is kept, and the status line reports "Archived … branch was kept". The backend behaviour (recycle into `__archived/`) is unchanged (#2139-3f05).
- View the MCP call audit in Settings > MCP > Call audit. One setting, `mcp_call_audit_enabled`, gates both recording and the view: off by default in release builds, on in debug builds. While off, nothing is recorded and `GET /mcp/audit` reports `enabled:false` (#2136-dc79).
- Clear NOT_FOUND retry delays for all GitHub accounts when Refresh status is selected, without changing read-only diagnostics (#2133-9213).
- Preserve GitHub repository access errors by owner and distinguish confirmed NOT_FOUND from retriable access denials, with an OAuth recovery action even for NOT_FOUND groups (#2127-97f5).
- Let any live MCP-bound agent send Telegram notifications without taking inbound ownership. Non-owner messages carry a server-derived sender name, are limited to one send per 30 seconds, and route Telegram Replies to the unique live sender; buttons remain owner-only (#2119-d5de).
- Keep remote Design Mode error reads behind explicit host consent and avoid claiming eval consent when Chrome does not add it (#1724-fe7e).
- Add the optional Design Mode **Let agents capture any site** grant. Without it, screenshots retain temporary browser-action access and explain how to enable capture; capture consent does not enable agent eval (#1724-fe7e).
- Initialize every terminal grid at its PTY spawn size and seed the first resize no-op guard from the kernel PTY size, not the grid (#2130-2ca2).

### Fixed
- Show post-agent shell output in mobile CLI and log snapshots instead of trimming at retained agent chrome; stop restoring the old agent selection as input (#2178-24da).
- Run the macOS Tailscale app fallback in explicit CLI mode for status, certificate requests and peer lookup, without changing standalone CLI environments (#2164-4935).
- Publish each terminal Chat snapshot once instead of rendering every partial history during replay, reducing first-open and CLI-to-Chat latency without truncating the desktop or mobile transcript (#2163-a1db).
- Automatically respawn dead stdio MCP upstreams during health recovery; preserve healthy processes after reply timeouts and discard late replies by request id (#2162-bf4a).
- Restore empty or older pane layouts safely during settings refresh, and publish restored tree, groups and focus together (#2161-dc0d).
- Show detached checkouts as informational sidebar rows without inventing branch workspaces; retain the main checkout for linked-input discovery, preserve newline paths, and exclude only the configured TUIC archive pool (#2156-2723).
- Keep temporary detached worktrees out of orphan prompts and removal, including stale requests and missing scratch checkouts (#2160-4dcb).
- Keep intermediate Chat prose readable in dark and light themes on desktop and mobile, and retain the list marker gutter inside green answer bars (#2159-857f).
- Withdraw confident agent questions when foreground detection confirms return to the shell, without waiting for another input (#1985-45bd).
- Preserve root profile argument order for Codex usage reads and use the terminal ego executable without requiring AI Chat configuration (#2150-4e0c).
- Show the selected project once in the mobile Progress header; keep the project selector, a subtitle when no selector is available, and the desktop subtitle (#2151-62ef).
- Open mobile and desktop Progress lists with at most 100 entries; load older cursor pages on demand and discard stale page responses after filter changes (#2151-62ef).
- Keep long mobile CLI file links inline with surrounding text and its hanging indent instead of centering wrapped paths (#2011-86b5).
- Read nullable macOS WebView URLs without Wry unwraps in document recovery and detached-panel snapshots; a missing URL no longer reaches that panic path (#2120-9f3f).
- Stop opening the installed CLI for writing during status checks; probe its install directory instead to avoid macOS signature invalidation without changed binary bytes (#2129-1dfd).
- Offer Add Agent on non-git shell-folder rows using the folder as the working directory, without Git branch or worktree actions (#2125-13fe).

- Clamp context menus using their unscaled layout size, constrain narrow-window menus, and hide branch workflow actions on non-git shell rows (#2124-1866).

- Hide agent-mail wake notices in terminal Chat while keeping interruption notices and real user messages unchanged (#2123-8f17).

- **BREAKING:** remove MCP migration hints for `agent detect/stats/metrics` (use `GET /agents`, `/stats`, `/metrics`), `session process_stats` (use `GET /process/stats`), and `repo prs/issues/close_issue/reopen_issue/ci_logs` (use `GET /repo/prs`, `GET /repo/issues`, `POST /repo/issues/close`, `POST /repo/issues/reopen`, `GET /repo/ci-failure-logs`). These actions now use ordinary unsupported-input errors; no compatibility alias or replacement hint remains (#2115-1333).
- Stop a remote's `HEAD` symref (e.g. `refs/remotes/origin/HEAD`) leaking into branch lists as a phantom branch named after the remote, and classify `is_remote` from the full refname so remotes not named `origin` and local branches such as `origin/foo` or `feature/HEAD` are reported correctly (branch switcher, Git Panel Branches tab, base-ref picker, graph decorations).
- Stop falling back to a predictable `/tmp/.mdkb/daemon-hook.sock` when the home directory is unknown: the mdkb client now treats that as "no daemon" instead of connecting to a socket any local user could plant.
- `make build` / `make build-dmg` no longer fail locally with a missing-private-key error: updater artifact signing (`createUpdaterArtifacts`) is skipped when `TAURI_SIGNING_PRIVATE_KEY` is unset; CI/release builds that set the key are unchanged.
- Fix plugin updates failing with "Failed to backup data/" on Linux: the `data/` backup now lives inside the plugins directory (same filesystem) instead of the OS temp dir, is restored if the install fails part-way, and URL installs download into a private auto-removed temp file instead of a predictable path in shared `/tmp`.
- Cancel the Markdown tab's pending focus animation frame on re-activation and unmount, so repeated activations no longer queue several frames and a late frame cannot focus a detached wrapper.
- Read the rich sidebar's subagent flow at once, and refresh a repo's git state at once, when the system clock was set back, instead of waiting out the skew (a skew past 2^31-1 ms made the sidebar flow re-arm a 1 ms timer in a busy loop).
- Keep the File Browser and Git Panel available while a per-repo auto-consolidated worktree workspace is active; only the manual cross-repo global workspace suppresses them.
- Quantize the mouse wheel forwarded to mouse-reporting apps (Claude Code, vim, lazygit, htop) to one SGR notch per line height, capped at 3 per event, with `deltaMode` line/page normalization, so a macOS momentum flick no longer sends hundreds of notches; Shift+wheel (reported on `deltaX` by macOS) now reaches TUIC scrollback. Cap scrollback gesture acceleration at 2x and restart it on direction reversal. SGR mouse reports (`ESC [ < ... M`) no longer leak into the reconstructed input line used for busy detection and prompt capture.
- Handle denied clipboard writes (NotAllowedError, common in browser/PWA mode) in the Branches "Copy Name" menu, Remote QR "copy URL", Generators copy buttons and the terminal "Copy Block Output" item: they now log instead of raising an unhandled rejection, and no longer show a false "Copied" state.
- Warn (without failing) when a frontend entry reaches 98% of its gzip budget in `scripts/report-frontend-bundles.mjs --check`, so shrinking headroom is visible before the hard cap breaks the build.
- Explain a named instance's Unix socket path that cannot fit `sun_path`: one error names the length, the host limit (103 bytes on macOS, 107 on Linux) and the longest `TMPDIR` that would hold it; `TUIC_SOCKET` is client-only and does not move the listener, and the doomed bind retries are skipped.
- Run the git processes of every Rust test binary that links `tuic-test-support` against a fixed hermetic gitconfig (it points `GIT_CONFIG_GLOBAL` at it, sets `GIT_CONFIG_NOSYSTEM=1`, and drops inherited `GIT_CONFIG_*`), so a developer's `merge.ff`, `url.*.insteadOf`, rerere, signing or hooks-path settings no longer fail those tests. `tuic-ipc`'s one git-running test does not link it and is not covered.
- Resolve a repository's default branch from the HEAD of the main checkout's tracked remote or any other remote (including remotes with slashes in the name) when `origin` has none and neither a configured base nor a local `main`/`master` decides it. A remote default whose short name is shadowed by a local branch or a tag keeps its full `refs/remotes/...` name, `fetch_if_remote` splits `<remote>/<branch>` against the configured remotes instead of at the first slash, and the answer no longer depends on which linked worktree the caller passes.
- Kill an SSH tunnel's whole process group (not just the `ssh` child) on shutdown and wait, bounded, for confirmed exit on app quit, so forked `ProxyCommand` grandchildren are no longer orphaned.
- A ghost terminal tab (its terminal entry is gone) no longer keeps a split pane open: the pane collapses when the terminal is removed, and closing a sibling tab ignores ghost terminal, diff, Markdown and editor tabs when deciding whether a pane is empty. A pane whose only tab is a ghost diff, Markdown or editor tab is still not swept until another tab in it closes. Reset Panel Sizes now also rebuilds the active Global Workspace layout (keeping the focused terminal), and switching workspace scope reconciles the active terminal without stealing selection from a docked non-terminal tab.
- Merge-and-archive and Update-from-base (merge strategy) no longer fail with "Not possible to fast-forward" for users whose Git config sets `merge.ff=only` or whose target branch's `branch.<target>.mergeOptions` selects `--ff-only`; the explicit UI policy uses `--no-ff` when `merge.ff` is false, otherwise `--ff`, overriding branch fast-forward flags without parsing Git options.

## [2.0.0-beta.1] - 2026-10-22

- Keep the terminal mobile composer's bottom safe-area inset inside its painted surface, above the Home Indicator; the separately reported iPhone shell-height band still needs device evidence (#2116-0213).
- Remove the unused command-knowledge recorder, xterm-only watcher clear injection, orphan desktop commands and git panel-context endpoint. Removed MCP action and workspace-parameter migration hints now use ordinary input errors; no compatibility aliases remain (#2115-1333).

- Add opt-in `agent send urgency=interrupt`: Esc for safe working Claude/Codex/ego sessions, a ten-second confirmed-idle wait, then complete message submission, with explicit urgent fallback receipts (#2113-c419).
- Remove inherited foreground peer identity from detached `tuic bg` commands and stop MCP ancestry recovery at their command boundary so background progress cannot block the parent composer and strand its completion wake; preserve runner wake and mail routing (#2100-c249).
### Added
- Mark verified abandoned shells with their idle age on desktop and mobile. Add an optional machine-owned idle-hours close setting, disabled by default (#2111-131f).

### Fixed
- Add Copy alias to sidebar session menus using the owning session-list value, and hide unknown process IDs instead of offering an unavailable action (#2112-8a79).
- Route MCP remote session close to the owning daemon, with self-close protection and retained final output (#2111-131f).


- Keep the mobile CLI green answer bar in its own gutter so column-zero ego text stays clear without adding a second Claude text margin (#2110-734c).

- Distinguish TUIC MCP protocol names from client-callable Claude Code and Codex tool names, including native Agent versus TUIC agent (#2108-465b).

- Add a sidebar session context menu to copy the PTY session ID or live child PID, with copy confirmation and unavailable-process handling (#2107-bbda).
- Capture held injection gates and a bounded fresh process tree when a BG DONE wake remains queued for 60 seconds, without changing delivery policy (#2100-c249).

- Align the native macOS Rust and CMake deployment targets with the bundle minimum of 12.0, overriding older shell defaults and removing Make's separate target (#2106-e647).

- Keep macOS App Nap off for the whole desktop process while still allowing idle system sleep. A controlled hidden-window replay under CPU contention reduced the maximum WebView callback gap from 36.753 s to 2.561 s with the activity alone; this does not attribute the historical backend outage to App Nap (#1638-c94c).
- Export ego approval titles and all five native choices when the footer spans three or more rows, including newline-bearing printf rules (#2102-98ab).
- Bind Grok Chat to the registered native process behind the npm launcher without guessing another terminal's transcript (#2104-0523).
- Keep desktop ego Chat available after reload while a native question or permission prompt is pending; validate the transcript through the backend live-process binding (#2103-60e4).

- Reuse unchanged checkout monitoring status on macOS/Windows with raw file-event invalidation, source signatures and a five-minute backstop; keep fresh reads on Linux and for unsupported repositories (#2098-98b2).

- Share one Git status traversal between sidebar diff totals and dirty badges per checkout (#2098-98b2).

- Index recent Codex rollouts with file-watch updates instead of re-statting the full recent-day history on every discovery poll (#2098-98b2).
- Recover Telegram configuration watchers after pathless event-loss notifications, and re-arm Codex watches after date-directory replacement (#2098-98b2).
- Stop reopening Telegram configuration on every idle tick and unrelated app event; use file events for runtime opt-in and setup changes (#2098-98b2).

- Read shared Git ref state once per sidebar refresh instead of reopening and scanning it for every linked worktree (#2098-98b2).
- Refresh monitoring ref targets and reflog hashes incrementally from Git paths; retain signature validation when complete file watching is unavailable (#2098-98b2).
- Read worktree inventory from checkout HEAD files without reopening each checkout’s Git configuration and object store (#2098-98b2).
- Reuse monitoring repository handles for dirty and lifecycle reads, with configuration-signature invalidation instead of reopening global Git configuration for every workspace (#2098-98b2).
- Coalesce plugin reload discovery by changed ID and reuse unchanged payload-file hashes instead of repeatedly reading every installed plugin (#2099-8c87).

- Use watcher-driven dirty transcript metadata checks for Claude Usage, serialize refreshes, and resolve specific projects without enumerating global history (#2099-8c87).

- Share filename-search inventories across queries instead of walking the repository again for each no-match search; invalidate on repository events and reconcile unwatched roots after 60 seconds (#2099-8c87).

- Reuse unchanged Claude subagent metadata across Progress Flow refreshes, with signature-based invalidation and idle eviction (#2099-8c87).

- Re-arm the content-index cooldown after an unchanged validation so repeated repository events do not each start another full metadata walk (#2099-8c87).
- Preserve named and nested submodule history when force-removing a missing worktree checkout; refuse missing or malformed destination mappings before pruning (#2096-1d25).

- Accept the recorded managed Claude startup trust dialog with No selected above Yes; send Down then Enter once and leave incomplete or unmanaged dialogs untouched (#2097-5739).

- Keep clipped Claude native questions answerable with explicit previous/next/select controls instead of generic Yes/No or guessed hidden choices (#2093-0be6).
- Export the first Codex /plan question in narrow terminals, including the split footer and independently wrapped answer labels and descriptions; keep its controls active through a delayed idle hook (#2094-da19).
- Give reader-applied terminal input output bounded priority over animation frame floors on desktop and HTTP/PWA, using the existing gated serializer (#2040-16b2).
- Re-measure mobile shell height and top on page restore, foreground visibility and document resume so stale viewport geometry is not retained (#1900-5ff6).

- Keep the agent-test document visible under covering windows, prevent App Nap during live checks, and prohibit test-application activation; add a covered-window regression observer without changing the daily app (#2095-0106).
- Keep the agent-test WebView visible and painting in a compact bottom-right floating window without activating the application or taking keyboard focus; add an opt-in native visibility observer and leave the daily window profile unchanged (#2090-cf8a).
- Prevent a retained question footer from restoring Input state after the agent exits to the shell (#2091-ba03).
- Restore awaiting state and native answer controls for repeated ego MCP approvals, including hard-wrapped approval titles (#2089-aafb).

- Keep connection, intent and finished tool rows out of ego selector titles shared by desktop and mobile (#2088-98ea).

- Add `make agent-test` for isolated macOS desktop checks with a distinct binary, preset instance and loopback port, disabled machine-wide integrations (including global CLI and agent-hook writes), dry-run plan and instance-only stop target (#2086-269b).
- Hide mobile AI Chat when ego is not configured on the host, refresh availability on settings changes, and return unavailable Chat views to Sessions (#2087-07bf).

- **BREAKING:** replace native per-tool MCP switches with capability switches. Migrate saved denials without widening access and retain unknown-name diagnostics. Remove task, story, workflow_run/workflow_story_create/workflow_report/workflow_launch and design_mode aliases: use agent task_*, workflow actions and ui design_*. Reconnect cached clients and review external allow rules for the expanded groups (#2068-63b9).

- Populate mobile New Session from installed registry agents, including ego; show detection failures and select the first installed agent (#2083-149c).

- Export Claude native question titles without a question mark, including `Pick a colour`, with ordered desktop and mobile answer choices (#2074-b0dc).
- Show mobile report suggestions instead of generic Yes/No confirmations while an agent is blocked; keep native dialog choices and the Input state (#2082-f782).

- Keep unanswered Codex enforced command approvals and all three native answer controls active when a delayed idle hook arrives (#2075-aa2f).
- Bind native Codex hooks for HTTP/MCP-spawned agents and generic HTTP terminals using their live inherited session identity; preserve exact owner validation and prevent bound-session listing deadlocks (#2081-ac1f).
- Share browser event subscriptions across session, Chat, Markdown, dictation and speech consumers so two mobile tabs leave HTTP/1.1 capacity for state reads and permission answers (#2078-464b).

- Desktop terminal Chat now shows active native question and permission choices without submitting Compose drafts (#2079-78fa).
- Expose bound Grok terminal Chat on mobile and share the supported-adapter check with desktop, without changing exact transcript binding or native question controls (#2077-b132).

- Expose the existing bound Codex terminal Chat view in the mobile session header, with the same PTY controls and backend binding refusal (#2076-8190).

- Publish and retain the stable session identity for newly spawned native MCP/HTTP agents and generic HTTP sessions so a worktree declaration moves the live sidebar tab, not only its saved restore record (#2044-31f3).
- Open parked Activity Dashboard sessions in their own Global Workspace tabs instead of displaying their content under the current repository tab; preserve existing session bindings (#2080-d401).
- Shorten agent-facing MCP descriptions for session, agent, repo, ui, voice, telegram and automations; preserve complete guidance through each tool’s `action=help`, without changing Settings copy or owner gates (#2069-7347).

- Invalidate the shared intent grammar during frontend hot reload so stale JSON cannot abort answer gutters or expose raw answer markers (#2073-8131).

- Add `ui design_*` MCP actions with the existing Design Mode ownership, host grants and saved denials; keep the old tool until the explicit 2068 catalogue cutover (#2067-e708).
- List and allow `remote`, `voice` and `telegram` only when their owning connection/configuration is available; share discovery and call gates and notify clients when conditions change (#2066-516c, #2067-e708).
- End PTY intents at the title closure so joined trailing prose stays out of the CONTEXT header and desktop/mobile intent tint (#2060-0ebe).
- Add the typed `workflow` MCP tool and `tuic workflow` CLI with story, run, proposal_create, report and launch actions; reuse existing handlers, retain proposal idempotency and member denials, and keep legacy tools until cutover. Automations remains separate (#2065-dcc5).
- Render mobile CLI answer markers as the desktop continuous green gutter instead of speech bubbles; preserve literal glyphs in prompts and code, including standalone fenced examples (#2070-773d).

- Add `agent task_get/task_cancel` using the existing task service, with spawning-owner checks, immutable final outcomes and cancellation that leaves the PTY running; retain the current `task` tool until the catalogue cutover (#2064-6385).
- Group native MCP switches in Settings by domain, with separate rare and conditional sections; preserve tool names, saved denials and Settings opt-in (#2063-baa9).

- Resolve ego session discovery through its per-PID index and held writer lease without scanning historical sessions; retain legacy lookup only when the index is absent (#2058-0d0e).

- Keep GitHub network proof lookups off the worktree-list request path; use cached definitive answers or conservative local classification, with fresh checkout safety fields (#2044-31f3).

- Keep an agent tab under its explicitly declared worktree despite unchanged shell cwd, later cwd reports and saved-tab restore; preserve sibling tabs and cwd-based removal safety (#2044-31f3).
- Export the title and clean answer labels from Codex native `/plan` questions instead of retaining an unrelated waiting title (#2026-9178).

- Reuse retained terminal pixels during whole-row history growth instead of redrawing every glyph, skip unchanged damaged rows repaint bounded cell spans, and merge equal background fills; invalidate reuse on geometry, theme, screen or marker-layout changes (#2040-16b2).

- Reject automation profiles the runner cannot resolve, preserve host-local timezone defaults on creation, expose repair hints on invalid list rows, and notify the creator inbox once for failed runs, including pre-spawn failures (#2015-bdb3).
- Create retry-safe one-shot automations with name, prompt, a relative delay and an explicit saved profile; the host resolves caller repository defaults and returns the saved fire time without extra clock/list/get calls (#2001-5c1f).
- Persist global and per-repository PR visibility filters, including explicit Show overrides and inherited defaults (#1993).
- Send saved mobile Markdown checkbox edits and tweak comments to a repository agent with the desktop review prompt, transient delivered or queued feedback, and visible comment highlighting (#2042-a71b).

- Recover modern stateless managed MCP routing from exact live host identity and return bounded missing-context diagnostics instead of blind registration advice (#2008-5317).

- Record bounded body-free runtime MCP call outcomes with separate application, transport and effect observations; do not mark native `error:null` results as failures (#2010-30a7).

- Validate native MCP arguments against advertised action contracts before dispatch; return bounded, value-masked repair details. Progress limits count raw Unicode scalar values consistently across transports (#2007-59f6).

- Include a byte-bounded complete top schema in MCP tool search, with catalogue identity and explicit schema reuse until invalidation (#2013-73f9).

- Publish typed Settings account enumeration and configured Ego interactive login start/status, with human terminal authentication and separate credential readback (#1790-1011).
### Fixed

- Preserve Claude follow-up suggestions through Stop-hook repaints after an early idle hook, so mobile receives the chips and can consume the list after a tap (#2029-994d).

- Detect installed plugin payload differences even when the catalogue version is unchanged.

- Keep mobile choice answers, queued drafts and delayed Enter writes bound to the session selected when tapped, even after navigation (#2021-30cd).

- Report the configured ego executable and failed export status instead of blaming a missing transcript header when an older binary rejects Chat export (#2032-8dc3).
- Show the mobile awaiting total only in the AWAITING tile, move waiting-session navigation to that tile, keep the per-session question banners, and remove the connected header narration (#2055-b727).

- Remove repeated Settings, roadmap and variable-field copy, use a plain catalogue record label, and omit subtitle space from title-only Settings headers (#2053-58a5).
- Style Remote Mobile retries with shared dialog controls, keep task Save buttons beside their fields, fit the Stories header on phones while keeping Close at the top right, and apply theme colors to crash diagnostics (#2054-0eb2).

- Remove implementation commentary and repeated usage hints from Settings, keep compact page names clear of the selector arrow, and prevent clipped header badges, tight catalogue labels and touching action buttons, and show catalogue effects only once (#2047-e20c).

- Keep Settings help beside wrapped labels, match narrow plugin header widths across loading states, and align repository color actions (#2046-5c34).
- Remove permanent query-engine and prompt-inspector narration while retaining status values and contextual warnings (#2052-c9d1).

- Keep Remote Access settings and the mobile QR dialog available after local IP discovery fails, with an inline error and retry (#2049-2d50).

- Use a theme-coloured monochrome icon in the Ideas panel heading instead of a platform emoji (#2048-5a9f).
- Reuse unchanged worktree integration proofs during MCP listing instead of repeating per-checkout Git work; keep fresh safety fields and uncached removal checks (#2044-31f3).
- Remove permanent setup narration from AI Chat, Ideas, Tasks setup and Worktrees while keeping their actions and state labels (#2050-2b8a).

- Keep the code Copy control inside its own row above fenced answers, without clipping or covering wrapped text in desktop and mobile Chat (#2045-848c).

- Return the same structured static-validation errors from automation HTTP and MCP calls (#2007-59f6).

- Preserve description-only MCP session input without terminal bytes, and consume ACP mail wake cursors only after an accepted turn (#2007, #2004).
- Generate configurable launch playbook modules with append-only global and agent additions, explicit all-off controls, child-only guidance and legacy override migration. Effective previews follow the selected machine (#2000-b50f).
- Keep the mobile Markdown menu list stable during session polls and refresh it in place.

### Added

- Set independent mobile Terminal and Chat font sizes in Settings, remembered on this device only (#2023-54c4).
- Dictate into the mobile Ideas input with the shared composer mic. Speech replaces the selected text without sending to a session or saving the idea.
- Open desktop Markdown tabs from the mobile session top bar at tablet widths; phones keep the session menu list.

- Durable keyed managed-child launches across MCP, HTTP and IPC, with explicit workspace, parent, stable name, hold-open policy and retry-safe receipts (#2006-f5a1).
- Publish typed Settings account enumeration and configured Ego interactive login start/status, with human terminal authentication and separate credential readback (#1790-1011).
### Fixed

- Replace stale slash-command lists with a single filtered match, and dismiss the list when the agent closes completion, including ego `/go` and `/goal` (#2030-84bb).
- Refresh Settings readers after legacy upstream credential and OAuth owner writes, including durable partial-vault failures, connection password edits, deployment pairing-token creation and deployment-mode changes (#1989-22fe).
- Dismiss the mobile suggestion list as soon as a chip is picked, without restoring it from session activity updates; re-arm after the backend clears or replaces the list and show the existing send-failure notice if submission fails (#2029-994d).

- Send Grok and ego immediate approval keys without an extra Enter on mobile, and keep answered ego selectors cleared during retirement scrolling (#2027-7ef3, #2028-6999).

- Export CLI-enforced Codex command approvals past command metadata, preserving immediate numeric refusal (#2026-9178).

- Keep ego selector titles free of diagnostics and working rows, and expose default-mode CLI approval controls with the refusal explanation wait (#2028-6999).

- Export Grok native Ask and CLI-enforced approval options, preserving immediate numeric answers and the free-text transition (#2027-7ef3).

- Recognize Codex 0.162.1 native question options and open queued questions with the live-verified Shift+Left key on mobile (#2026-9178).

- Keep local HTTP/MCP-spawned agent terminals eligible for Chat; distinguish machine ownership from creation provenance while preserving worker cleanup and notification policy (#2032-8dc3).

- Serve authenticated Settings actions and the browser Settings bootstrap on headless daemons through shared routes; keep desktop-only upstream OAuth unavailable there (#2014-9d06).
- Report an idle ego turn as idle even while background processes remain tracked, consistently across desktop, mobile, and `agent ls` (#2018-1885).

- Preserve and tint the complete wrapped intent line in mobile CLI output, including its first row (#2019-7c5d).
- Keep Settings peer refresh current after no-op edits, omitted repository defaults, transient read failures, and desktop connection/tunnel saves; avoid conflict notices for acknowledged upstream header saves (#1788-2163).
- Disable Ideas dictation while a voice call or terminal browser dictation owns the microphone (#2022-1b80).

- Mirror bounded browser dictation lifecycle diagnostics with session/take identity to the owner log ring, without transcript content or per-hypothesis logging (#2020-66aa).

- Browser dictation now requests shutdown through the existing cancellation path after a recognition error. “Dictation failed” also stays beside the composer mic, above the mobile keyboard.
- Float the Chat new-text badge above the composer without reserving a row, and keep full-radius controls pill-shaped instead of elliptical (#2017-b9e0).

- Report stalled parentless automation/workflow initial prompts as blocked after the existing delivery timeout, without dropping or duplicating the queued task (#2006-f5a1).
- Honor an explicitly configured worktree integration base before stale conventional or remote default refs (#1961-bab6).

- Correct Settings accent-action text, compact navigation, wrapped help badges, shortcut groups, and workspace path presentation; hide the desktop-only Local tools card in browser mode (#1945).
- Add independent durable peer-mail subscriptions with actionable filters, explicit acknowledgement, bounded replay, retention-loss reporting, HTTP SSE and ACP notifications (#2004-4760).

- Keep marker-projected terminal frames incremental: repaint dirty display rows and changed projection slots instead of clearing the whole canvas (#2003-f218).
- Bound CLI marker planning to 128 rows above the viewport, reuse unchanged row generations, and resolve cold prompt ownership in bounded background steps (#2002-2239).

- Keep quoted answer markers in Claude and Codex prompt echoes out of the answer gutter and Answers view, including long prompts above the viewport lookback, while preserving blank-separated indented answers (#1389-3a47).

- Keep compact Settings color targets circular and reserve layout space for MCP heading actions (#1945-a78d).
- Align Settings help badges and row actions, restore the General status/local-tools layout, and correct compact repository navigation and shortcut spacing (#1945-a78d).

- Preserve unrelated repo-root tabs when a worktree is removed or recycled; terminal placement and cleanup follow cwd instead of stale workspace membership (#1999-95b0).
- Keep the selected workspace's active tab and pane layout consistent when saved tabs are restored to another workspace by cwd (#1999-95b0).
### Added

- Discover and edit dictation correction records through their stable-key Settings owner, with shared atomic persistence and live dictionary refresh (#1992-d4fa).
- Publish typed Settings account enumeration and configured Ego interactive login start/status, with human terminal authentication and separate credential readback (#1790-1011).
- Add three guided Smart Prompts for issue-to-draft-PR, incoming PR review and authorized bounded-fix configuration, with prerequisite stops and an end-to-end setup guide; the live GitHub pilot remains pending (#2012-72ff).

- Add an opt-in bounded terminal frame-workload recorder, rotated capture files and grid-paint replay timing for future WebView stall evidence; this does not replace the missing real-stall replay (#1638-c94c).
- Publish read-only GitHub credential-source provenance and document GitHub/Ego startup ownership, confirmation and recovery; interactive Ego login and account enumeration remain explicit onboarding gaps (#1790-1011).

- Add a typed **All settings (Expert)** inspector, catalogue identities on native Settings controls, descriptor-owned enum choices, resource-limit controls and runtime plugin shortcut discovery (#1789-796d).

- Live Settings refresh after MCP writes, with value-free change generations, dirty-edit preservation and reconnect recovery (#1788-2163).
- Do not restore ego question badges or notification sounds from answered selectors retained above a newer composer (#1997-eb30).

- Keep the CLI answer gutter continuous across internal blank rows and section headings between marked answers, without including trailing unmarked prose or tool output (#1998-d826).

- Discover and manage the write-only CircleCI credential through the shared Settings owner across MCP, IPC and HTTP (#1991-bd88).

- Add desktop and mobile terminal Chat view for exact-bound ego sessions through the documented local transcript v1 export, with tool cards, goal continuation notices and compaction resets (#1969-ac9b).
- Float the mobile jump-to-bottom control over CLI/Chat output, at least 8px above the key bar and outside the composer (#2011-cdb9).

- Preserve full mobile CLI startup, permission and selection dialogs in initial HTTP and live log-WebSocket screens (#1987-606c).
- Wake standby shells before desktop raw input, even when tab visibility did not change again; reuse the remote input wake path (#1986-1236).

- Clear stale mobile agent and question controls from fresh session snapshots after agent exit, restoring CLI and shell input even when the output socket pauses (#1985-45bd).

- Use Start/Stop voice call labels in the phone More menu, consistent with the tablet header (#1979-89e1, #1981-0caf).

- Allow explicit mobile replies while an agent awaits input without requiring an idle shell; keep recognized question controls and show the actual refusal reason without losing the answer (#1980-47b7).
- Distinguish mobile two-way voice calls with the same handset icon in the tablet header and phone More menu; composer dictation keeps its microphone (#1979-89e1).

- Show readable session names and progress text in mobile push notifications; session links remain unchanged (#1978-9cfe).
- Show structured file edits as old/new blocks with aligned tabs and horizontal scrolling in Chat; add a phone CLI shortcut to read edits without unmounting the terminal (#1982-ee68).

- Give phone session names more header space by moving voice and tasks into More; keep CLI/Chat direct and tablet controls unchanged (#1981-0caf).

- Document the integrated Settings restyle and cover lazy catalogue search, scoped plugin reads, empty catalogues, retired section links and close/reopen boundaries (#1945-a78d).

- Settings: replace tunnel forwards as one validated atomic list and complete typed settings owner dispatch.
- Align mobile session Chat prompt tint, answer theme rule and transcript typography with desktop through one shared token stylesheet (#1974-e6ae).
- Add a mobile key-bar down arrow while CLI or Chat output is scrolled back; tap it to return to the latest output without sending terminal input (#1975-4a38).
- Remove Telegram setup from mobile Settings; desktop Settings remains the configuration owner (#1976-711e).

- Stream Telegram status and AI Chat answers with receipt/working reactions, request-scoped final replies, and bounded queue/failure notices (#1959-162a).
- Add smart AI Chat table columns, conditional horizontal-scroll hints, exact-source Markdown and Copy actions, and read-only document opening on desktop and mobile (#1923-c6fb).

- Tidy AI Chat into one header row with labelled overflow actions, compact process disclosures, latest-answer suggestions, and no synthetic history timing (#1958-b67e).

- Complete generated settings MCP/HTTP/IPC owner dispatch, remove the legacy MCP config action, and invalidate pending GitHub settings device flows on logout (#1787-4778). Typed owners and explicit target guards are wired; the complete-inventory gate remains enforced.
- Restyle repository Settings with inherited override rows, script cards, team sharing, and a scoped reset action.

- Restyle Agents Settings and named run editors while preserving machine ownership, draft saves, terminal permissions, and hibernation policy.

- Restyle Workspace Settings with section cards, aligned terminal and Git fields, and action-first shortcut rows while preserving existing behavior.
- Bound `tuic bg` completion command labels to one line and 120 characters; keep the full command before job output in the log (#1950-43b7).
### Fixed
- Keep the shared desktop CLI/Chat switch above the conversation and preserve line breaks in notice cards (#1969-ac9b).
- Keep mobile question cards theme-readable and above the terminal key bar, including ego free-text questions (#1973-3d1b).
- Apply confirmed username and password changes live in headless Settings without reporting a persisted apply failure or restarting the desktop listener; real listener changes keep their restart contract (#1984-3472).

- Prefer local main, then master, then remote HEAD when resolving the worktree base; preserve no-remote repositories with a non-standard base branch (#1961-bab6).

- Preserve unsent mobile answers when opening an ego question card, and exclude startup/help rows from fresh-session free-text questions (#1980-47b7, #1973-3d1b).
- Preserve original spaces across terminal soft wraps in MCP text, copied selections, ego questions and mobile CLI output; keep hard line breaks (#1977-063c).
- Preserve Claude /resume session rows and filtered results in mobile CLI output without widening agent-state parsing (#1971-5834).
- Forward mobile key-bar arrows and Tab to waiting Claude pickers without overwriting the local answer draft (#1972-128e).
- Route Telegram messages to the latest-connected live AI Chat when no agent has explicitly registered; keep explicit ownership authoritative and preserve in-flight replies when another chat connects (#1983-1b47).
- Keep Settings contextual help beside its label, including repository scripts and narrow layouts (#1965-d50f).
- Give Paper semantic branch and PR markers readable theme colors in Settings and the sidebar; keep filled merged badge labels readable independently of accent action colors (#1968-baa4).
- Use readable identity foregrounds on agent color tiles in Settings (#1967-404e).
- Restore Settings text, enabled action and tooltip contrast on themed surfaces (#1966-514a).
- Let gated HTTP and IPC settings edits confirm and commit through the existing human dialog; keep HTTP approvals stable across TCP ports and require approval for tunnel forward-list replacement (#1787-4778).
- Omit hidden answer markers when copying terminal selections or AI Chat answers, including mobile and the Answers view. (#1963-c7f6)
- Recognize narrow ego question selectors and multiple-choice dialogs on mobile; show free-text question cards and keep checkbox toggles separate from submission (#1973-3d1b).
- Restore contextual help for repository Design Mode and automation scripts in Settings (#1946-5de3).
- Resolve worktree lifecycle bases for repositories without main/master, and explain when no base branch is available (#1961-bab6).
- Prevent auto-standby from stranding foreground shell jobs; wake the recorded stopped group and retain a full timeout window after remote input, output viewing, or disconnect (#1962-4182).
- Capture the latest soft-wrapped ego intent during composer repaint, updating the Context bar and tab title; share the intent anchor grammar with row styling (#1964-b32e).
- Confirm Telegram chat linking, explain start and invalid codes, and clear the consumed Settings hint (#1955-2f43).
- Recover unconfirmed ego input only from a fresh, stable empty composer; release later queued commands without replaying the uncertain payload (#1957-38c1).
- Bound raw PTY input waits to two seconds and keep session close independent of blocked writers (#1957-38c1).
- Expire abandoned urgent-mail notice reservations after 30 seconds so later urgent sends are not suppressed indefinitely (#1957-38c1).
- Show the ego icon for every ego session, independent of provider, and keep provider text in sidebar tooltips (#1960-51a2).
- Keep missing Pocket voices visible in Settings with a download action; use the installed same-language default for spoken replies.

- Bind hands-free conversation start/stop to Cmd+Alt+V (Ctrl+Alt+V on Windows/Linux), with user overrides preserved (#1953-3da5).

- Show tab shortcut hints after a 450 ms Cmd-only hold (Ctrl on Windows/Linux), without flashing on normal shortcuts or pointer activity (#1951-8fac).

- Restyle General, Appearance and Notifications with shared Settings cards and labelled control rows, preserving existing actions and audio-device consent (#1937-c2e4).

- Establish the approved wider Settings shell and reusable theme-aware presentation vocabulary (#1936-0caa).
- Restore the theme-aware intent row highlight for ego, Claude and Codex terminals (#1948-cd16).

- Add explicit addressed Claude model-alias discovery and no-launch typed model saves through settings (#1910-451e).

- Share bundled font and IDE choices with Rust settings owners; add explicit theme/IDE discovery without probing during describe (#1915-d77f).

- Validate keybinding records and bounded pane geometry through shared Rust owners before saving; preserve runtime tab membership and focus (#1914-cdf6).
- Add explicit voice settings choice refresh and typed owner asset actions; input enumeration failure is unavailable rather than an empty list (#1909-0d24).

- Add explicit owner-backed settings choice refresh; notification output enumeration reports unavailable separately from an empty device list (#1908-c327).
### Added
- Show a redacted, memory-only log of the last 20 Telegram events in Settings (#1956-c325).

- Show native terminal ego provider recovery with phase, attempt, next-retry countdown and a Force retry control; notify managed parents on recovery entry and exit (#1902-7010).

### Fixed

- Restore Edge spoken replies after the service migration with the new endpoint and the live-verified existing v1 GEC handshake (#1952-bf91).

- Recover failed mobile views after a server outage through automatic or manual retry, without false empty/setup states, raw network errors or desktop restart advice (#1930-f4c2).
- Exclude projected suggestion rows from copied terminal selections, including scrollback selections, remove the duplicate blank separator around an omitted suggestion block, and classify the full received viewport (#1935-eedd).

- Apply asynchronous AI Chat session option offers before the first prompt so model and mode settings become available, without stale offer snapshots reverting a confirmed selection (#1918-2ea3).
- Close AI Chat tabs with the middle mouse button through the normal guarded close path (#1922-8027).
- Align AI Chat Stop, Park and Send controls with the input (#1925-9e69).
- Stop a running AI Chat turn with Escape while preserving drafts and dismissing open Find even from the composer (#1926-458a).

- Remove the green answer rail and its inset from AI Chat replies; retain terminal Chat cards and real blockquotes (#1920-700e).

- Attach AI Chat clipboard images when an empty text flavor accompanies the PNG (#1919-f93d).

- Keep the Settings shell visible during plugin catalogue and value reads, and identify plugin pages in a separate navigation group with source IDs (#1927-9649).

- Retain bounded, metadata-only slow-refresh, UI-freeze and heartbeat-gap evidence across ring overflow and restart. Add an anonymized count-based replay input builder; original real-stall reproduction remains unproven (#1638-c94c).

- Keep ego attachment grants after `run` and `resume` so direct launches accept their prompt (#1833).

- Cancel Jira URL resolution end to end, including shared plugin HTTP header and body reads (#1756-4d42).

- Grant Gemini session attachment trust without a folder prompt or global settings changes. Grant ego PTY attachments read-only access in confined sandbox modes (#1833-aa60).

- Add conditional atomic Ego settings batches, executable paths and base-only write-only provider auth actions (#1907-0f9f).

- Refresh expanded file-browser folders after Finder moves, copies, confirmed directory transfers and remote uploads (#1905-c1ed).

- Recognize `💬` answers at the start of Markdown list items in the CLI grid, Answers view and Chat view, without including unmarked sibling items (#1904-9eef).

- Fix urgent managed ego mail falling back as an unknown agent type; queue only an inbox notice without interrupting active tools (#1901-9b6b).

- Fix cache keepalive draft preservation with guarded backend submissions and complete question-state replay on plugin load.

### Added
- Delete saved AI Chat conversations from the Conversations list with named confirmation and ACP capability gating (#1917).

- Pin AI Chat repository context per conversation and show its configured name color, including parent repository colors for linked worktrees without changing draft parking (#1924-12be).
- Configure Jira and GitLab default projects in schema-driven plugin settings; explicit account projects retain precedence (#1756-4d42).
- Diagnose empty or off-screen mobile resume shells through the backend log ring without reloading the page (#1900-5ff6).
- Preserve a bounded mobile lifecycle trail across reloads and send prior abnormal-document evidence automatically to the backend log ring; acknowledge HTTP 204 log writes so later mobile warnings are not lost. The reported iPhone grey-screen cause remains under investigation (#1900-5ff6).
- Bind GitHub Work review threads and PR actions to the selected account through core policy, with desktop and HTTP parity (#1693-a816).
- Hibernate unattended resumable agent tabs after configurable awake idle time, with background-only scope by default and shared wake on open, input or mail (#1808-389f).


- Opt-in Tasks OS notices for linked GitHub check failures and comments on locally followed items, using existing detail refreshes and native notice delivery.

- Add a mobile Claude CLI / Chat switch with shared transcript rendering, the existing composer and SSE stream, visibility-paused reads and touch-safe scrolling (#1770-3e28).

- Background desktop WebViews unload after a configurable awake delay (default 10 minutes, 0 disables) and reconnect tabs on Show. Rust sessions keep running; frontend plugins pause while unloaded.


- Add correlated Design Mode native-port browser commands, explicit host eval grants, screenshots, page-error reads and sidebar action history.
- Fix seeded workflow Pause resume targets, expose their target in the Designer, and report invalid publication fields as HTTP 422.

- Add the internal settings-policy foundation: host-issued origin checks, write-only secret reads and backend-built one-use confirmation proposals for exposure/execution settings. Replacement settings transport publication remains separate (#1786-9cbd).
- Render searchable Integrations settings pages from live plugin catalogue entries, with scoped revision-checked edits and unload removal (#1683-c04b).
- List the desktop repository’s open Markdown files in the mobile session menu, with live updates and the existing mobile viewer (#1879-05ad).
- Add scoped plugin settings schemas, locked revision patches, secret redaction, typed migrations for the five existing configurable plugins, and unload-safe catalogue registration (#1785-c7a1).

- Unify mobile terminal and AI Chat composers with a shared + menu for files, camera capture and supported draft, queue and command actions (#1880-d7ff).

- Persist suspended tabs in Rust and allow suspension without an attached UI; verify and restore agent sessions through the backend (#1806-ed18).

- Add a device-local mobile Settings toggle for prompt autocorrect and spellcheck, enabled by default (#1878-3a3c).

- Native tray and menu-bar icon with live agent counts, attention indicator, Show and Quit. Choose Always, Only in background or Never in General settings. Missing tray support safely minimizes the window (#1804-d44b).
- Read linked Tasks items and comments through MCP repo actions; allow provider comments and transitions only after enabling `mcp_work_item_writes` (#1854-4960).

- Let Rust own desktop close and quit. Choose Ask, Background or Quit for the main window; Ask can remember the choice, and explicit Quit keeps its own confirmation (#1802-e6b8).
- Attach PNG, JPEG, WebP and GIF images in terminal Compose by dropping them on the editor or choosing multiple images with the file button; paste keeps its existing behavior (#1758-1613).
- Remember Tasks source, view, grouping, sort and filters per repository and provider account; recover rejected saved sorts with the last accepted order (#1852-35a8).
- Keep the Tasks move menu open while scrolling its destinations; simplify board refresh to merge page one into loaded cards (#1844-858d).
- Terminal Chat view for Grok terminals, read from the session's `chat_history.jsonl` and offered only when `~/.grok/active_sessions.json` names the exact session of that terminal's process; the newest-session fallback never feeds Chat (#1791-b8be).

- Offer Codex terminal Chat after a trusted native SessionStart hook establishes exact session ownership; validate rollout id/cwd and live process identity, isolate tabs in the same folder, and revoke stale bindings (#1792-7450).
- Internal settings owners cover repository defaults and registered repository `.tuic.json` targets, with revision checks and isolated locked writes (#1825-4566).
- Add the internal GitHub settings owner adapter for device login, verified Enterprise accounts, credential presence and revision-checked repository bindings (#1774-ce8f); shared settings transport wiring follows separately.
- Beta update channel: automatically check for the next beta and final stable release. Completed beta releases publish a rolling feed without changing stable updates.

- After an update restart, every agent tab with a session the agent confirmed resumes on its own, on every branch, not only the selected one; **Settings → General → Updates → Resume all agents after an update** (`eager_resume_after_update`, default on) turns it off. Tabs without a confirmed session keep the click-to-resume banner (#1772-25c5).
- After an update installs, the app restart waits until no session is busy or awaiting input; **Settings → General → Updates → Wait for agents before restarting** (`defer_update_relaunch`, default on) turns it off, and the APP UPDATE notification offers Restart now with the busy-session count (#1771-c6fb).
- Shared themed form controls unify desktop and mobile select fields and the Tasks, Settings, Automations, Git and chat forms; List, Board and Roadmap use a keyboard-accessible segmented switch (#1815-01c9).
- Chat mutes intermediate assistant text (text followed by a tool call in the same turn) in the terminal Chat view, AI Chat and mobile; **Settings → Appearance → Chat → Mute Intermediate Text** turns it off (#1769-89dc).

- Show agent toast cards only while their origin terminal tab is active, with a default-on per-client Notifications toggle. Urgent notices always show a card (#1760-bab7).
- Chat transcripts show New text below when content arrives while you read earlier messages. Select it to resume following; a per-client setting is available on desktop and mobile (#1757-c6a9).

- Design Mode extension heartbeats expire stale sessions and deliver agent-requested page reloads once per sequence (#1735-080b).

- Start Design Mode directly from terminal HTTP(S) links, bound to the agent that printed them. HTTP/IPC start accepts an optional URL; MCP `design_mode` exposes URL-aware start, stop and status (#1722-f02d).

- Hands-free listening and spoken replies are now separate settings, so replies-only (push-to-talk dictation with spoken answers) works, and the dictation toast has a spoken-replies toggle (#1729-f7f1).
- Compact mobile session attachment icon and smaller in-field mic and Send controls for a wider draft (#1719-ff5d).
- Long-press mobile Send to queue the current agent draft for its next ready window (#1717-efd3).

- Automation run worktree provenance and explicit cleanup with existing integration, archive and live-session safety checks (#1623-8b2a).

- Add built-in automation templates as editable, paused drafts using the selected repository, run config and host local zone; applying a template never saves or starts a run (#1622-be11).
- Added GitHub PR action backend APIs for failed-job reruns, auto-merge and queue-aware merging; empty request-changes reviews now fail validation.

- Added GitHub line review backend APIs for paginated threads, replies, resolve/unresolve and head-pinned draft submission.
- Added line review threads to the PR Files tab: threads on diff lines with outdated/resolved state, replies, resolve/unresolve and a draft review submitted against the head the diff was opened at (#1691-bdff). Fixed diff file rows overlapping when a file section was taller than the 320 px estimate.
- Add the generic Tasks roadmap component with month/quarter zoom, local-calendar date spans, virtual rows, provider pagination and an undated side list. Tasks shell mounting remains separate (#1690-5d98).

- GitHub Enterprise PAT entry now opens a private native window and writes
  directly to the account vault; Settings no longer holds the PAT.

- Add the core shared account/site registry with write-only tokens, generic provider verification and GitHub migration; omit tokens from OAuth replies (#1679-1419).
- Match native window and webview resize backgrounds to the selected theme, including light themes (Fixes #125; #1678-158c).
- Added the provider-neutral Tasks data contract and a local in-memory development provider; visible Tasks integration follows separately.
- Add the core Tasks detail component with field editing, rich paged comments, status-action rollback and refresh while visible (#1687-27a3).
- Add the core Tasks create form: item types and per-type field schemas from the provider, required-field validation and single submit (#1688-518d).
- Add the generic Tasks list component with account-scoped sources, provider presets and filters, debounced search, sorting, virtual rows and cursor pagination. Shell mounting remains a separate integration step (#1686-ce77).


- Keep mobile session history advancing after the terminal reaches its 10,000-row history cap, so live redraws do not erase already displayed output (#1681-507e).

- Unify MCP automation actions with HTTP/IPC validation and results; add `tuic automations` for definitions, previews, history, summaries and Run Now (#1630-cbfa, #1621-5dce).
- Add the core Tasks detail component with field editing, rich paged comments, status-action rollback and refresh while visible (#1687-27a3).
- Add the generic Tasks list component with account-scoped sources, provider presets and filters, debounced search, sorting, virtual rows and cursor pagination. Shell mounting remains a separate integration step (#1686-ce77).

- Restore missing live PTY identity bindings on MCP requests so spawned children remain linked to their parent in session lists (#1673-da49).

- Preserve current automation settings when opening an old run notice; show deleted definitions as run details without an editor (#1620-82ae).

- Notify once when an automation needs input or fails, with saved run and owning-session navigation; retain durable per-channel delivery claims (#1620-82ae).
- Add the Design Mode v2 unpacked-extension pilot: one-shot picks, per-pick comments, same-repository recipients, queued feedback, native messaging and dev-server discovery (#1672-cd3d).
- Expose the existing precheck stdout context opt-in in the Automations editor, off by default and saved per definition (#1624-c5f5).
- Add opt-in automation precheck stdout context with a 16 KiB escaped payload cap, untrusted delimiters and durable injection metadata; exclude stderr (#1631-45bf).

- Remove the Design Mode tab badge when inspection stops (#1671-812f).

- Name iPhone Now Playing controls “TUICommander hands-free”; Play/Pause control spoken replies and Stop ends the conversation. Release controls when hands-free ends (#1670-fdc8).

- Register directories from `tuic` through the running server; add MCP `repo add` and reject unsupported `ui tab` deep links instead of reporting silent success (#1668-9b59).
- Expose matching automation IPC/HTTP actions for definitions, pause/resume, Once Run Now, retained history, schedule previews/presets and UTC summaries (#1617-290d).
- Preserve rejected-host diagnostics across HTTP response chunks.
- Explain remote host DNS, connection, TLS, authentication, and rejected-name failures; suggest known Tailscale peer names and show retry delays without stale errors during connection attempts.
- Add automation completion reconciliation, bounded final output and persisted maximum-duration enforcement, including blocked runs (#1616-1882).

- Keep terminal scrollbar history marks visible without Ctrl+Cmd, clear timestamp peek on focus loss, and omit empty marks overlays (#1665-ce9b).
- Start Telegram polling in the desktop app through the shared owner lock, identify the connected owner in Settings, and gate chat pairing on connectivity.

- Widen the Activity Dashboard popup by 20%, while keeping it within small windows (#1664-f4ab).

- Keep the mobile Spoken replies toggle in Settings, without a duplicate row on the session screen; muting keeps dictation active, and Edge HTTP 401/403 stops repeat requests for five minutes with one text outage notice (#1659-f3cc).
- Give mobile toolbar keys enabled primary text and highlight Ctrl while its menu is open (#1663-8c02).

- Use the terminal composer pin and play icon buttons in desktop AI Chat, with named Queue and parked-draft states (#1636-0d08).

- Accept pasted images in AI Chat before ego connects, retain concurrent pastes while its first session opens, and share Finder/text clipboard rules with Ideas and terminal Compose (#1639-f474).
- Add the `automations` MCP tool for definition management, with bound creator provenance and atomic pause/resume.
- Add multiple masked custom authentication headers beside Bearer/OAuth for HTTP MCP upstreams; bind vault secrets to the saved MCP origin before outgoing requests and block cross-origin redirects. Old unbound credentials require re-saving or OAuth authorization (#1657-e1a4).
- Start the owner-guarded Once automation runtime on desktop and headless hosts, with durable precheck decisions, literal prompts and configured workspace/profile dispatch. Public execution controls and completion handling remain pending (#1615-57cf, #1614-7e8f).

- Mobile terminal Ctrl menu offers Ctrl+C, Ctrl+B, Ctrl+D and Ctrl+Enter from one keybar button. Ctrl+Enter follows the agent registry mapping; verified behavior and conservative fallbacks are recorded with the probe evidence.
- Add the Rust foundation for Once automation schedules with IANA timezone validation, a single preview instant and durable occurrence deduplication (#1629-2262).

- Add Automations Runs with backend 24h/7d counts, paginated history, owner-safe terminal navigation and saved output for unavailable sessions (#1619-b84d).
- Add the Automations dialog with backend cadence and Once previews, recent history, atomic pause/resume, Run now and confirmed deletion. Backend API integration is pending (#1618-685b).
- Add an all-repositories toggle to the Ideas panel header: it lists every repository's ideas for cross-repo work (in memory, resets on reload). The badge and "clear completed" follow the visible list, so clearing in a single-repository view no longer deletes other repositories' completed ideas; ideas added in all-mode stay tagged with the active repository (#1598-c0a0).
- Add a headless agent capture scenario driver with explicit fixture promotion and ordered replay expectations; record real Codex and pi turns; Claude (expired login) and goose (its banner prints the home directory) stay unverified, and a test rejects fixtures that embed `/Users/` or `/home/` paths.

- Telegram draft Stop interrupts only its bound agent turn; replacement input retires stale Stop requests before writing.
- **Mobile Markdown review** — In the mobile Files view, tapping a task-list checkbox toggles it in the file, and a block comment can be added to a paragraph, heading or list item in the desktop's `<!--tweak:...-->` format. Saves refuse to overwrite a file that changed on disk meanwhile (new `write_file_if_unchanged` command, `POST /fs/write-if-unchanged`).
- Add a CLI | Chat switch to Claude terminals: a conversation view built from the agent's session file, with prompts apart from replies and tool calls folded into compact cards. The grid is hidden while Chat is open and never unmounted.
- Fix missing older Claude prompts, image/PDF tool-output markers and model-change cards in Chat; validate the parser against sanitized records from real CLI transcripts.


- **ego launch permissions** — Choose permission mode and filesystem sandbox in Settings > Agents > ego. Terminal launches and MCP spawns use the same persisted overrides; leaving either choice unset preserves ego configuration.
- Inspect managed-agent launch instructions from the terminal context menu: captured brief (including peer context), explicit system instruction arguments/file snapshots and MCP initialize responses, with source, original UTF-8 bytes, redaction and capture limits. Historical and agent-autoloaded instructions are explicitly unobservable.
- Add ego Perimeter controls in Settings > AI Chat for root access, read allowlists, extra writable directories and network mode. Show ego's effective view and a measured or unverified exec-sandbox badge; writes use ego CLI.

- Add terminal history back/forward (`Cmd+Alt+Left/Right`, toolbar arrows) over the last 10 activated terminals, and a Default/Recent sort on the mobile Sessions screen.
- Navigate from parent agents to live children in other repositories.

- Summarize merged idle worktrees with a guarded Clean up action.

- Keep rich active/idle repository sections inside their existing groups.

- Add an opt-in Telegram channel to the headless daemon with native peer mail, correlated Thinking/activity drafts, exact final replies, authored progress notices and opaque-button choices. Agents opt in with `telegram register`; registration ends with the agent or MCP session and is not persisted. With no agent, authorized chats receive "Nessun agent registrato". Live mint deployment remains pending.


- **Private secret forms** — Agents request only named sensitive fields and run user-approved argv commands with values in the child environment. Values remain in memory, output is masked, and a one-time capability supports browser or phone entry on the existing server. TUIC inspection tools are suspended while entry is open.
- **Remote peer mail** — A flooding host has its own replay quota. Budget pressure reclaims only departed senders, and disconnect retires old shadow peers even during a reconnect handshake. A departed sender may replay once after pressure evicted its history.


- **Update and restart remote machines** — Direct and SSH connections compare
  the daemon's running build with the binary the desktop can deploy. A
  per-connection action confirms live session loss, updates the daemon, and
  verifies the new build after restart. Direct uploads require the daemon
  session token and validate size, target and SHA-256.


- **Managed agents start in new folders** — Claude Code and direct Codex children spawned by another agent pass their workspace trust question by default. A per-agent expert setting turns this off; user-opened terminals keep their usual trust behavior.
- **Configurable PTY capture directory** — `TUIC_CAPTURE_DIR` sends diagnostic `.tcap` files to an absolute path selected at process start. Relative paths reject capture activation.

- **Editor line wrapping** — Text and Markdown files open wrapped, while code opens unwrapped. Toggle it from the editor header or with `Alt+Z`; each file kind remembers its setting.

- **Settings expert mode** — An **Expert** switch in the Settings header shows or hides expert settings: settings whose default is correct for almost everyone. In basic mode an expert setting is hidden only while it has its default value, so a setting you changed is never hidden. A search result for an expert setting shows an **Expert** badge and opens it without changing the switch. The switch position is kept between restarts.
- **Native plans and stories** — A config-directory SQLite store tracks plans, criteria, dependencies, revisions, manual claims, and guarded review transitions. Typed manual actions are available through desktop IPC, authenticated HTTP, managed-session MCP, and `tuic story`.
- **Manual Plans and Stories dialog** — A project toolbar action opens native plans and stories on desktop or in the browser. Users can create records, start a Ready story without a terminal claim, update criteria, manage dependencies, and review or block work.
- **Versioned workflow definitions** — Project-scoped plan and story graphs can be saved as drafts, validated, and published as immutable revisions. The built-in `Resolve plan` graph pins a version of `Story delivery`. Running and editing graphs visually are later parts of this feature.
- **Durable workflow run foundation** — Project-scoped plan runs now store ordered events, pinned revisions, attempt and effect projections, bounded retries, and recovery state in SQLite. Desktop and HTTP clients can page history and send explicit commands; automatic scheduling and graph UI are still in progress.
- **Plan run timeline** — Run history in Plans and Stories lists durable runs for the selected plan and pages their ordered events. Desktop and browser clients refresh on workflow run changes.
- **Workflow review and input evidence** — Managed reviewer reports can carry criterion-indexed findings and an artifact digest without changing story status. A worker can request input, pausing the run until an operator records an idempotent answer and resumes it.
- **Workflow draft designer** — The Plans and Stories dialog now includes a draft editor for adding and connecting graph nodes, changing agent prompts and loop limits, and publishing a validated revision. The node palette supports drag and drop and click controls.
- **Conservative workflow dispatch** — Explicit story attempts now serialize overlapping or unknown file scopes, cap parallel workers, and record a distinct registered worktree per story before spawn. Dependent stories stay held until an integration receipt exists.
- **Checked story integration** — TUIC records pinned command receipts from assigned story worktrees and verifies an operator-created merge with post-integration checks before releasing dependents. A changed canonical ref or tree invalidates the receipt. HTTP story actions without a managed session record local API provenance and cannot approve a story.
- **Canonical recertification** — After an unrelated commit advances the canonical branch, TUIC can rerun pinned checks at its clean tip and record a durable receipt for previously integrated stories. Parallel workers retain valid reports even when another worker pauses the run for input.
- **Story transition provenance** — Native story transitions now keep a durable actor and revision history. Managed MCP agents cannot approve stories; the user action remains the approval path.
- **Workflow closure policy** — Definitions default to human approval. Automatic closure can be drafted but publication rejects it until TUIC can verify the required evidence.
- **Pinned workflow checks** — Published definitions now retain a bounded set of direct-executable checks. The runtime receipt path will use these pinned commands rather than an agent's test claim.

- **Progress Flow view** — The Progress dialog has a **List | Flow** toggle. Flow draws the journal as a sequence diagram: one column per terminal and per Claude subagent, delegations and peer messages as arrows, each child's done or blocked as its return arrow, and intents as notes. TUICommander now records `delegated` at `agent action=spawn` and `message` at `agent action=send`, redacted and capped at 500 characters. Click a label to read all of it; a subagent's full prompt or report is fetched on demand. An existing journal is migrated on first open.
- **Hold `+` to open an agent** — A long press on the tab bar's `+` lists the enabled agents and their run configs; picking one opens a new tab in the active branch with that agent already started. A click still opens a plain terminal.
- **Design Mode for agent terminals** — Open a dedicated Chrome window on a repository's development server, click an element to capture its selector, styles, the design tokens its rules use, source location and optional screenshot, then edit the inserted agent draft before sending. Repeated grabs accumulate; the same Chrome window can be rebound to another agent terminal in the repository. The development-server URL is a local per-repository setting.
- **SSH remote machines deploy and install themselves** — “Deploy on connect” resolves and caches the matching `tuic-remote` release, copies it only when its hash changes, launches it on loopback with a vault-backed pairing token, and reconnects through the SSH tunnel. A configurable idle lifetime preserves sessions across short disconnects. Linux systemd user units and macOS launchd agents can be installed or removed from Remote Machines, while the SSH host picker reports shell, no-shell, authentication-failed and unreachable hosts without duplicates.
- **Agent activity in the sidebar** — The optional nested-terminal view now expands every occupied branch into one compact card. Agent rows reuse Activity Dashboard state and show the agent icon, current intent/task, last-update age, and attention state; plain terminals remain selectable in the same card, including single-session branches.
- **Agent toasts can jump to their repository** — A toast from another registered repository shows a keyboard-reachable “Go to repo” action. It selects that repository and focuses the originating session when the session is still open; local and stale-repository toasts do not show the action. (#835-314c)
- **Hands-free voice conversation** — Settings > Voice binds one terminal, keeps the microphone open and sends each utterance by itself. An optional activation phrase gates which speech is sent and is stripped before sending; a configurable hold-back shows a finished utterance before it goes, so one you did not mean can be stopped. Speech is typed into the agent at once, even while it works — the way a line typed by hand is — and never waits in the Compose queue; an open permission dialog or text you are typing holds the turn until it is gone. The conversation ends by itself when the bound terminal closes, the owner disconnects or the capture device fails.
- **Spoken replies** — Agents answer out loud through local Kokoro synthesis, over IPC, HTTP and MCP alike. Runtime library and per-language voice bundles are downloaded and verified from Settings > Voice. Replies use the language of the conversation rather than defaulting to English, and the agent is told when it may answer out loud and when to go back to text.
- **Talking over a reply stops it** — Echo cancellation runs on the captured audio, so the reply coming out of the speaker neither interrupts itself nor becomes a turn, while the user's own speech stops playback and opens the next turn.
- **Voice progress reaches browser and remote clients** — Model and speech-asset download progress, and every state a spoken reply passes through, are pushed on the `/events` stream as well as to the desktop window. A browser tab no longer watches a download start and finish with nothing in between, and no longer polls to learn that a reply ended.
- **Hands-free earcons** — A short, quiet blip tells you a spoken turn reached the agent, and a softer one that the activation phrase dropped it, so you do not have to look at the screen. Works on the desktop and in a browser; only the device you are talking into plays it. A dictation setting turns them off.
- **Custom hands-free start notice** — Settings > Voice lets you replace the notice the agent reads when a hands-free conversation starts with your own instructions. Empty, or **Reset to default**, sends the built-in text.
- **Hands-free conversation from a browser tab** — A browser or PWA client uses its own microphone and speaker: Settings > Voice now opens outside the desktop app, and starting a conversation there is heard and answered where you are. The two sides never mix — arming from a laptop cannot open the microphone on the machine running TUICommander, and the desktop cannot take audio from a browser — and a client that has no audio connection is refused rather than quietly served the server's hardware. Closing the tab ends the conversation it held, leaving nothing queued and nothing speaking. The global dictation hotkey and the microphone-device list stay desktop-only.
- **Start hands-free from the Command Palette** — "Start hands-free conversation" binds the active terminal and opens the microphone; while it runs the entry reads "Stop hands-free conversation". No default shortcut; `toggle-hands-free` can be bound in Settings.
- **Leaner MCP responses for orchestrators** — `session action=output` no longer returns an empty input box and the status line or HUD below it on a tail read (`format=raw` still does). A permission dialog or a draft in the input box is never cut. `agent action=spawn` no longer repeats `monitor_with`, `status_with`, `wait_with`, `peer_monitor_with` and `peer_wait_with` call templates, which were most of each spawn response; `parent_session_id` still tells whether child-to-parent mail works.
- **MCP `session action=rename`** — An agent can set a tab's display name directly instead of relying on an `intent:` title or the desktop UI. Sticky by default (`is_custom` true), same as a manual rename, so a later OSC/intent title update does not overwrite it unless `is_custom=false` is passed.


- **SQLite databases open in a self-contained plugin viewer.** The registry's
  SQLite Viewer claims `.db`, `.sqlite`, `.sqlite3`, `.db3`, and `.s3db` files
  and shows tables, views, schema, indexes, per-column filters, sortable native
  SQL pages, configurable page sizes, bounded read-only SQL, CSV copy, and visual
  query plans. Tables with primary keys support explicit inline editing and an
  atomic save back to the source file; encrypted/SQLCipher input gets a clear
  unsupported-format diagnostic.
  Its pinned sql.js JavaScript and WebAssembly ship inside the plugin: there is
  no CDN request, system SQLite dependency, or SQLite-specific host API. The
  engine and database live in the panel iframe and are released with the tab.
  Generic plugin APIs now accept optional bounded binary read/write budgets, can
  transfer `ArrayBuffer` ownership through `PanelHandle.send`, and serve `.wasm`
  assets with the standard MIME type. Existing binary reads retain their 10 MiB
  default; the host ceiling for an explicit budget is 512 MiB.

- **PR review, changelog generation and the improvement scan are back, on ego.**
  All three went with the embedded engine and all three now run as one unattended
  ego turn: the whole input goes inline, ego is offered no TUICommander tools, and
  every permission request is refused. TUICommander stores no API key and makes no
  provider HTTP call for any of them, and none of them names a model — which model
  runs is ego's own configuration.
  - **PR review** reads the PR diff (at most 30 files, 300 lines each, with the
    truncation stated in the prompt so nothing is silently dropped) and returns
    findings with severity, path, line and confidence. The confidence gate runs in
    Rust before the result is built — default `0.7`, `TUIC_REVIEW_CONFIDENCE_THRESHOLD`
    overrides it — so a finding that reaches the popover has already passed it.
    Selected findings still post to GitHub as inline review comments, and GitHub's
    rule that a comment needs a concrete line still decides which are selectable.
  - **Changelog generation** produces the markdown plus the structured JSON split
    over the merged PRs since a tag. Ego answering in prose only is a valid answer,
    not an error: the JSON half is `null` and the markdown still renders.
  - **The improvement scan** returns at most five proposals for `refactor`,
    `testing` or `perf`, and each one is promoted to a GitHub issue only by an
    explicit click. Nothing files an issue by itself.
  The three do not fail quietly. An ego that is not configured, not reachable, or
  that ends a turn without answering produces ego's own sentence — "no ego
  executable is configured", "ego asked to use 2 tools that an unattended turn
  cannot grant, and produced no answer" — where the deleted version would have
  shown an empty result that reads as "nothing to report".
  The four surfaces are reachable over HTTP as well (`POST /repo/pr-review`,
  `GET /repo/changelog`, `POST /repo/improvement-scan`,
  `POST /repo/create-issue-from-proposal`) and are deliberately not desktop-gated:
  ego is reached over ACP, so `tuic-remote` serves them too.
- **The terminal stream is compressed over a remote connection.** HTTP bodies
  were already compressed; the WebSocket carrying the terminal was not, and it
  is the traffic that matters — an agent repainting a full screen sends the grid
  many times a second. A remote client now opens the stream with
  `?compress=deflate` and every frame arrives raw-deflated, with a one-byte tag
  naming its encoding so a frame that does not shrink is sent as it is rather
  than sent larger. Measured on a replay of a real Codex session: 2.2 MB of grid
  frames become 127 KB, and a full-screen repaint costs 0.234 ms to compress
  against a 16 ms frame budget. A client that does not ask gets exactly the old
  framing.
- **An SSH tunnel compresses its channel.** `Compression=yes`, on by default and
  switchable per profile. It is also why the WebSocket refuses to deflate for a
  loopback peer: a tunnelled client reaches the daemon through the local ssh
  process, so its frames would otherwise be compressed twice.
- **Smart Prompts run in `api` mode again, on ego.** The mode used to call a
  provider directly over HTTP from TUICommander; that client, its registry and
  its keyring entry went with the embedded engine, and none of them came back.
  An `api` prompt now runs one unattended ego turn — launch the configured ego
  in the active directory, one session, one prompt, shut down — and the turn's
  final text goes to the prompt's output target. Nothing streams, because a
  Smart Prompt runs with no panel open. A `headless` prompt whose agent resolves
  to `api` takes the same one path. The model is ego's default, set in Settings
  → AI Providers; with no ego binary named the mode refuses and says to name one
  under Settings → General first.
- **An unattended turn gets no TUICommander tools, and cannot be left waiting.**
  Every attended ego session is handed TUICommander's own MCP server, which is
  how ego reaches terminals and repositories. A turn with nobody at the keyboard
  to approve a single call is opened with **no MCP server at all**, and every
  permission request and elicitation ego makes is refused the instant it
  arrives — a seat nobody takes is a turn that never ends. How many were refused
  comes back with the answer, so a prompt that returned nothing because the
  model reached for a tool says that, instead of looking like an empty reply.
  The turn is abandoned after 300 seconds, a server-side limit no request can
  raise.



- **Settings → AI Providers shows what `ego` is configured with, and sets the
  model it starts from.** It replaces the provider registry deleted with the
  embedded engine, and it is not a registry: every value is read and written by
  running ego — `config ls`, `models`, `doctor`, and `config set model` — so
  TUICommander stores no API key, puts nothing in the OS keyring, and makes no
  provider HTTP call. The one call that reaches a provider is
  `ego models --refresh`, which ego makes, and only when you press Refresh;
  opening the tab makes none. Credential state comes from `ego doctor` and keeps
  its distinctions: a store that could not be *read* is not an empty store, and
  an expired credential says ego renews it on its next run instead of sending
  you to log in again. `model` is the only writable key and it is its own
  operation rather than a key/value pair, so no caller over IPC or HTTP can
  reach `sandbox` or `permissions.judge`. When ego is not configured the tab
  names the field to fill instead of rendering an empty list, and when an ego
  command fails it shows the command, the exit code and what ego printed, word
  for word. Offered while Experimental Features is on, beside the AI Chat panel
  it configures.
- **Project Progress answers "what changed since I last looked?"** Agents
  record outcomes — capabilities, decisions, discoveries, blockers, completed
  objectives — through one compact MCP `progress` call that persists the event
  and shows its toast together; starting or finishing an agent task is
  deliberately not an outcome. History belongs to the project, in a SQLite
  store at its own root that local Git excludes cover, so closing a session or
  deleting a temporary workspace never takes it away. A dedicated panel, opened
  from the command palette or the notification bell, shows all projects or one:
  since last visit, today, blockers, completed, and full history, with
  provenance on demand. Collection can be paused and resumed per project,
  events can be deleted, corrected, merged or re-grouped, and clearing a
  project pauses it in the same transaction. There is no inference job and no
  background model: grouping is exact and every sentence in the panel is one an
  agent wrote. The optional fuller reporting prompt, and the measured
  comparison against the short default, are in the user guide.
- **Progress exports a readable `progress.md` when you ask it to.** One
  deterministic snapshot of the owning project — revision, UTC time, workstream
  states, open blockers and dated history, with source metadata off by default —
  is previewed in the panel before anything is written. Writing succeeds only
  while that same snapshot is current, replacing an existing file needs the
  exact content the preview returned, and a hand edit, a removal, a symlink or a
  directory at the target is refused instead of overwritten. The write is atomic
  and touches nothing else: no Git staging, no change to collection or read
  state, no scheduled re-export, and the Markdown is never read back in.


- **A workspace created for an agent comes with instructions.** The MCP
  response says it is a linked worktree, that refs and objects are shared with
  the parent, which ignored build directories arrived warm and how large they
  are (so no install or full build is run to "set up"), and that tracked parent
  changes are not carried over.

- **One terminal, three addresses.** Every `session` action that takes a
  `session_id`, and `agent action=send`'s `to`, now accept the PTY id, the
  `tuic_session` the tab persists, or the repo-derived alias (`tu-1`)
  interchangeably. An alias also survives a restart: the frontend replays it at
  create time and the backend reserves it, advancing the per-prefix counter past
  it so the next auto-assigned alias cannot collide. A terminal tab's context
  menu shows its alias and copies it on click. An address that resolves to
  nothing is passed through unchanged, so a session whose process has exited can
  still be read.

- **`tuic-remote` can run isolated named application instances.**
  `--instance <id>` selects a separate platform configuration tree and OS
  keyring vault before password setup or daemon startup. Named instances never
  migrate or fall back to default state, and a vault failure stops a release
  daemon before it binds. Omitting the option preserves all existing paths,
  credentials, and migrations.

- **A repo dropped by the memory budget comes back without re-indexing it.** The
  index is written to `<data_dir>/content-index/` on the way out and reloaded on
  the way back in, so returning to a repo costs a stat walk instead of a full
  walk, read and re-embedding. A snapshot is always validated against the working
  tree before use and brought up to date through the same path a live index uses,
  so it can never serve content that disagrees with disk; one that fails to parse
  is discarded and the repo is rebuilt. Requires a local patch to `bm25`, which
  keeps its document embeddings private with no way to read them back
  (`patches/bm25`, one read-only accessor).

- **Spreadsheets open as tables instead of binary noise.** The registry gains
  `xlsx-preview`, which reads `.xlsx`, `.xlsm`, `.xltx`, `.xltm`, `.xlsb`, `.xls`,
  `.ods` and `.fods` through SheetJS and shows one sortable table per worksheet —
  the counterpart of `csv-preview` for the formats the code editor could only
  render as a zip. Cells carry the value the spreadsheet displays, so dates keep
  the workbook's own format. Large sheets are capped at 2000 rows and 200 columns
  and the panel says what it hid.

- **TUICommander can now drive ego.** A supervised agent process per
  connection, durable sessions, turns you can cancel or pause, and the
  questions the agent asks back — all of it reachable from the desktop app and,
  identically, from a browser or the PWA. Same request fields, same responses,
  same errors; the only difference is that the desktop gets its turn frames on
  a Channel and everyone else on a WebSocket.
  The binary it launches is a setting, never an argument: no request can choose
  what your machine runs, and correcting the setting takes effect without a
  restart.

- **Settings has a search box.** 123 controls across 13 tabs and 2 sub-panels
  could only be found by opening each tab in turn. Selecting a result opens the
  owning tab and scrolls to the field, falling back to its heading when the
  field is not rendered. The index is committed rather than scanned from the
  DOM — only one tab is mounted at a time, and mounting the rest would fire CLI
  status, mdkb status, GitHub probes and audio enumeration on every keystroke —
  and a drift test re-derives it from the sources, so a setting added without
  indexing fails CI.

- **The language picker exists, and translation actually works.** `t()` ignored
  its key and always returned the inline English, with an empty `en.json`
  behind it: the whole i18n layer was inert. It now reads the active locale map
  and falls back to the inline string only when the map has none; `en.json` is
  populated from all 843 call sites (756 keys), byte-identical to the fallbacks
  it came from, so no rendered English string changed. Settings → General gains
  the picker, offering only locales that ship a catalogue.

- **The three terminal block-display settings are reachable.** Block
  timestamps, scrollbar marks and block folding existed in the store with no
  control, so the only way to change one was to edit `config.json` — which the
  backend then dropped on the next save. They are toggles in General →
  Terminal now, with scrollback reflow beside them, and all five are persisted.
  Block folding also honours its own setting: the check moved into
  `toggleBlockFold`, where the shortcut, the command palette and any future
  caller converge, instead of sitting in one of them.

- **A provider card says whether the endpoint answers, not just whether a key
  is set.** A local Ollama that is not running used to look exactly like one
  that is. The card carries a Reachable / Not detected indicator and renders
  the backend's own explanation verbatim; a probe that could not run at all
  reports unreachable with the error rather than showing nothing.

- **Codex usage dashboard.** The same shape of data the Claude one shows, from
  the rate-limit endpoint the Codex CLI itself polls and from the daily token
  history, both reading the OAuth token from `~/.codex/auth.json`. Identity
  fields — user id, email, account id, the whole profile object — are stripped
  in the backend before either response leaves it. The usage ticker follows the
  agent the active terminal is running instead of always showing Claude.

- **Diagnostics can now name what broke.** `GET /diagnostics/memory` reports
  entry counts for every map that grows with sessions, clients or repos,
  measured bytes for the four that hold payloads, and the real
  `phys_footprint_bytes` (resident *plus* compressed — `ps` read 0.52 GB while
  the process held 40 GB). A tripwire logs that report by itself at 4 GB,
  always on. The WebView also beats every 5 s, so a blocked main thread is
  logged after 30 s of silence; and a separate watcher notices the window
  landing on `about:srcdoc` after a standby memory sweep and navigates back to
  the app on its own, which no heartbeat can detect because the app is gone
  rather than blocked.

- **The terminal answers OSC 10/11/12 colour queries** from the resolved theme.
  An app that asks what it is painted with used to get silence, and a querier
  with no reply retries forever. Indexed `OSC 4;n;?` queries stay unanswered on
  purpose — that palette is not tracked, and no fence idiom waits on them.

- **goose gets a ready-screen adapter.** It launches as a long-lived
  interactive process, so OSC 133 never clears and the tab latched busy for the
  whole turn; its spinner glyphs and whimsical, reworded messages defeat both
  generic signals. Detection now keys on the hints at each end — `Ctrl+C to
  interrupt` while a turn can be interrupted, `Enter to send` when the composer
  accepts input — captured live on goose 1.49.0 and shipped as fixtures. The
  interrupt hint is tested first so a working screen is never downgraded, and
  Ready demands the composer footer rather than merely the absence of a
  spinner: a false Ready is what lets auto-standby SIGSTOP a live turn.

- **Both dictation speech gates are settings.** The RMS floor was hardcoded low
  enough for room noise to clear it, which is how Whisper ends up transcribing
  an empty room; the right value depends on the room and the microphone.
  `rms_threshold` joins a new `no_speech_threshold`, which uses Whisper's own
  per-segment no-speech probability and so rejects whatever the model invents,
  not only the wordings someone remembered to list. Configs written before they
  existed keep the defaults.

- **Resume finds the conversation again.** Two halves. A tab now binds to its
  agent through the agent's own pid→session registry (Claude's
  `sessions/<pid>.json`, grok's `active_sessions.json`) instead of "the newest
  unclaimed file in the folder" — measured on a live instance, 3 of 6 Claude
  tabs held no id and one held another tab's, so every tab resumed into the
  same conversation. And the launch command is rebuilt from the live process's
  argv and env, because a shell alias is expanded before `exec`: a run config
  reading `c2` is really `claude --dangerously-skip-permissions` under a
  different `CLAUDE_CONFIG_DIR`, and resuming with the config's version sent
  `--resume` to a binary reading the wrong directory.

- **Session state is pushed, not sampled.** `list_active_sessions` ran once a
  second for as long as any terminal existed. The backend now publishes
  `session-state-changed` once per real transition on both transports, with the
  same body the poll returned, so one frontend applier serves both. A push is
  not a queue, so an SSE reconnect or a `lagged` frame triggers the same
  catch-up read used at mount.

- **Every `/dictation/*` route, and seven more, now exist.** `dictation_routes`
  was written but never declared as a module, so it had never been compiled and
  all twelve handlers answered 404; `shell-family`, `agents/detect-all`,
  `agents/open-in-app`, `notification-sound`, `relay-status`, `check-update`
  and `worktrees/run-script` had no route either. Desktop worked over IPC while
  browser and PWA clients got 404 on all nineteen. The parity gate that should
  have caught this could not fail — its probe read a 405 from the SPA catch-all
  as "route present" — and is now split across both languages: Vitest snapshots
  every `COMMAND_TABLE` path and a Rust test probes each one against the real
  router.

- **The reason a smart prompt cannot run is clickable.** It reached the user as
  a `title=` attribute, which can never be. It is a button wired to the
  Providers settings tab now, with the click prevented from running the prompt
  it just said was unrunnable.

- **A corrupt config file is kept, and the backups are bounded.** An
  unparseable `config.json` was replaced with defaults, and because defaults
  carry empty tokens the document was written back on the same startup — so the
  broken-but-recoverable file was gone on the first restart, deterministically.
  It is now preserved as `<name>.corrupt-<uuid>` like every other config file,
  and the five newest backups per file stem are kept (a count, not an age: a
  user who comes back a month later would find an age rule had deleted the very
  file they came for).

- **An AI stream reaches a detached panel.** Detaching unmounts the docked copy,
  so a stream the main window runs for that terminal — a watcher rule, an
  automation goal, a terminal context action — rendered nowhere at all. The
  detached window now receives a projection of it, re-checking the chat id at
  the receiving end so another terminal's stream stays on another screen.

- **Windows works, and the suite now runs there to keep it that way.** The
  build shipped a Windows installer that nothing had executed: the first real
  run on the platform reported defects no unix machine could see, and they were
  production code, not test plumbing. `~` reached the OS literally in repository
  paths, working directories and agent commands, because tilde expansion read
  `$HOME`, which Windows does not set. Plugin ZIP installs extracted nothing and
  reported success over an empty directory — the archive spells its entry names
  with `/` and the path they were stripped from is spelled with `\`. Reading
  another process's environment always answered "not set", one oversized read
  running off the end of the mapping and failing the whole call, so nothing that
  depended on an agent's own environment worked. The allowlist of variables a
  child inherits was written by analogy with POSIX and omitted `PATHEXT` — half
  of what `PATH` means on Windows, where `claude` and `npm` are `.cmd` shims —
  along with `APPDATA`, `LOCALAPPDATA` and `PROGRAMDATA`, where such a tool keeps
  its configuration. The progress store refused to open while a `-shm` file was
  locked, which there is every moment a second connection is live. Terminating a
  process left its grandchildren running. CI now builds and tests on Windows on
  every pull request, so the next one of these is caught before it ships rather
  than after.

### Fixed

- Correct Settings accent-action text, compact navigation, wrapped help badges, shortcut groups, and workspace path presentation; hide the desktop-only Local tools card in browser mode (#1945).

- Keep marker-projected terminal frames incremental: repaint dirty display rows and changed projection slots instead of clearing the whole canvas (#2003-f218).
- Bound CLI marker planning to 128 rows above the viewport, reuse unchanged row generations, and resolve cold prompt ownership in bounded background steps (#2002-2239).

- Keep quoted answer markers in Claude and Codex prompt echoes out of the answer gutter and Answers view, including long prompts above the viewport lookback, while preserving blank-separated indented answers (#1389-3a47).

- Keep compact Settings color targets circular and reserve layout space for MCP heading actions (#1945-a78d).
- Align Settings help badges and row actions, restore the General status/local-tools layout, and correct compact repository navigation and shortcut spacing (#1945-a78d).

- Preserve unrelated repo-root tabs when a worktree is removed or recycled; terminal placement and cleanup follow cwd instead of stale workspace membership (#1999-95b0).
- Keep the selected workspace's active tab and pane layout consistent when saved tabs are restored to another workspace by cwd (#1999-95b0).
- Keep the shared desktop CLI/Chat switch above the conversation and preserve line breaks in notice cards (#1969-ac9b).
- Keep mobile question cards theme-readable and above the terminal key bar, including ego free-text questions (#1973-3d1b).
- Apply confirmed username and password changes live in headless Settings without reporting a persisted apply failure or restarting the desktop listener; real listener changes keep their restart contract (#1984-3472).

- Preserve unsent mobile answers when opening an ego question card, and exclude startup/help rows from fresh-session free-text questions (#1980-47b7, #1973-3d1b).
- Preserve original spaces across terminal soft wraps in MCP text, copied selections, ego questions and mobile CLI output; keep hard line breaks (#1977-063c).
- Preserve Claude /resume session rows and filtered results in mobile CLI output without widening agent-state parsing (#1971-5834).
- Forward mobile key-bar arrows and Tab to waiting Claude pickers without overwriting the local answer draft (#1972-128e).
- Route Telegram messages to the latest-connected live AI Chat when no agent has explicitly registered; keep explicit ownership authoritative and preserve in-flight replies when another chat connects (#1983-1b47).
- Keep Settings contextual help beside its label, including repository scripts and narrow layouts (#1965-d50f).
- Give Paper semantic branch and PR markers readable theme colors in Settings and the sidebar; keep filled merged badge labels readable independently of accent action colors (#1968-baa4).
- Use readable identity foregrounds on agent color tiles in Settings (#1967-404e).
- Restore Settings text, enabled action and tooltip contrast on themed surfaces (#1966-514a).
- Let gated HTTP and IPC settings edits confirm and commit through the existing human dialog; keep HTTP approvals stable across TCP ports and require approval for tunnel forward-list replacement (#1787-4778).
- Omit hidden answer markers when copying terminal selections or AI Chat answers, including mobile and the Answers view. (#1963-c7f6)
- Recognize narrow ego question selectors and multiple-choice dialogs on mobile; show free-text question cards and keep checkbox toggles separate from submission (#1973-3d1b).
- Restore contextual help for repository Design Mode and automation scripts in Settings (#1946-5de3).
- Resolve worktree lifecycle bases for repositories without main/master, and explain when no base branch is available (#1961-bab6).
- Prevent auto-standby from stranding foreground shell jobs; wake the recorded stopped group and retain a full timeout window after remote input, output viewing, or disconnect (#1962-4182).
- Capture the latest soft-wrapped ego intent during composer repaint, updating the Context bar and tab title; share the intent anchor grammar with row styling (#1964-b32e).
- Confirm Telegram chat linking, explain start and invalid codes, and clear the consumed Settings hint (#1955-2f43).
- Recover unconfirmed ego input only from a fresh, stable empty composer; release later queued commands without replaying the uncertain payload (#1957-38c1).
- Bound raw PTY input waits to two seconds and keep session close independent of blocked writers (#1957-38c1).
- Expire abandoned urgent-mail notice reservations after 30 seconds so later urgent sends are not suppressed indefinitely (#1957-38c1).
- Show the ego icon for every ego session, independent of provider, and keep provider text in sidebar tooltips (#1960-51a2).
- Keep missing Pocket voices visible in Settings with a download action; use the installed same-language default for spoken replies.

- Bind hands-free conversation start/stop to Cmd+Alt+V (Ctrl+Alt+V on Windows/Linux), with user overrides preserved (#1953-3da5).

- Show tab shortcut hints after a 450 ms Cmd-only hold (Ctrl on Windows/Linux), without flashing on normal shortcuts or pointer activity (#1951-8fac).

- Restyle General, Appearance and Notifications with shared Settings cards and labelled control rows, preserving existing actions and audio-device consent (#1937-c2e4).

- Establish the approved wider Settings shell and reusable theme-aware presentation vocabulary (#1936-0caa).
- Restore the theme-aware intent row highlight for ego, Claude and Codex terminals (#1948-cd16).

- Add explicit addressed Claude model-alias discovery and no-launch typed model saves through settings (#1910-451e).

- Share bundled font and IDE choices with Rust settings owners; add explicit theme/IDE discovery without probing during describe (#1915-d77f).

- Validate keybinding records and bounded pane geometry through shared Rust owners before saving; preserve runtime tab membership and focus (#1914-cdf6).
- Add explicit voice settings choice refresh and typed owner asset actions; input enumeration failure is unavailable rather than an empty list (#1909-0d24).

- Add explicit owner-backed settings choice refresh; notification output enumeration reports unavailable separately from an empty device list (#1908-c327).

- Require authenticated same-owner peers in the relay prototype and atomically enforce room and token capacity, while allowing the second peer at the room limit; terminate expired sockets and prevent stale peers from accessing recreated rooms (#1932-8398).

- Restore Edge spoken replies after the service migration with the new endpoint and the live-verified existing v1 GEC handshake (#1952-bf91).

- Recover failed mobile views after a server outage through automatic or manual retry, without false empty/setup states, raw network errors or desktop restart advice (#1930-f4c2).
- Exclude projected suggestion rows from copied terminal selections, including scrollback selections, remove the duplicate blank separator around an omitted suggestion block, and classify the full received viewport (#1935-eedd).

- Apply asynchronous AI Chat session option offers before the first prompt so model and mode settings become available, without stale offer snapshots reverting a confirmed selection (#1918-2ea3).
- Close AI Chat tabs with the middle mouse button through the normal guarded close path (#1922-8027).
- Align AI Chat Stop, Park and Send controls with the input (#1925-9e69).
- Stop a running AI Chat turn with Escape while preserving drafts and dismissing open Find even from the composer (#1926-458a).

- Remove the green answer rail and its inset from AI Chat replies; retain terminal Chat cards and real blockquotes (#1920-700e).

- Attach AI Chat clipboard images when an empty text flavor accompanies the PNG (#1919-f93d).

- Keep the Settings shell visible during plugin catalogue and value reads, and identify plugin pages in a separate navigation group with source IDs (#1927-9649).

- Retain bounded, metadata-only slow-refresh, UI-freeze and heartbeat-gap evidence across ring overflow and restart. Add an anonymized count-based replay input builder; original real-stall reproduction remains unproven (#1638-c94c).

- Keep ego attachment grants after `run` and `resume` so direct launches accept their prompt (#1833).

- Grant Gemini session attachment trust without a folder prompt or global settings changes. Grant ego PTY attachments read-only access in confined sandbox modes (#1833-aa60).

- Add conditional atomic Ego settings batches, executable paths and base-only write-only provider auth actions (#1907-0f9f).

- Refresh expanded file-browser folders after Finder moves, copies, confirmed directory transfers and remote uploads (#1905-c1ed).

- Recognize `💬` answers at the start of Markdown list items in the CLI grid, Answers view and Chat view, without including unmarked sibling items (#1904-9eef).

- Fix urgent managed ego mail falling back as an unknown agent type; queue only an inbox notice without interrupting active tools (#1901-9b6b).

- Fix cache keepalive draft preservation with guarded backend submissions and complete question-state replay on plugin load.


- Await async plugin startup, surface rejected startup errors, and cancel obsolete host lifetimes on unload or reload (#1756-4d42).

- GitHub OAuth now requests `read:project` for Projects v2 reads. Existing logins need reauthorization.

- Add the GitHub Work adapter, account-authenticated runtime, catalog entry and recorded-fixture tests; core PR-action binding and Projects v2 success-path verification remain pending (#1693-a816).

- Protect suspended tabs from worktree recycling and cleanup, and remove obsolete worktree bell actions (#1705-67b3).
- Keep detached checkouts with a local feature branch at HEAD out of orphan cleanup, and stop reporting fresh in-sync branches as integrated (#1894-7683).
- Repaint answer-rule strips when terminal cell metrics or projected row positions change, so font loading and theme remeasurement keep the rule aligned (#1896-f355).

- Preserve GitLab endpoint and username-filter scope in small Tasks lists; align Jira and GitHub local field values, and keep Roadmap provider paging (#1851-7ade).
- Run desktop orphan-worktree safety checks and removal on the blocking pool instead of the IPC main thread. Live heartbeat confirmation remains pending (#1638-c94c).
- Include CSS tokens referenced by shorthand declarations in Design Mode grabs, including inline styles and adopted shadow-root sheets (#1888-14a3).
- Allow workflow agents to launch in registered branch worktrees while preserving detached-orphan removal guards (#1883-eba0).

- Preserve attached Goose session names and legacy paths without injecting a duplicate or conflicting `--name`.
- Keep the Context preview clear of the terminal CLI/Chat switch (#1893-a053).

- Apply scrollbar history-mark visibility changes immediately on idle terminals (#1891-a933).

- Start status-bar agent usage blinking at 96% instead of 90%; dashboard critical colours remain at 90% (#1887-86a5).

- Retract saved agent placement declarations when a linked worktree is removed or recycled (#1705-67b3).
- AI Chat provider-retry waits now count down live to “retrying now”; user-message Copy buttons no longer wrap vertically.

- Hide Markdown review Agent and Send controls after a successful send until a new change (#1881-f84a).

- Preserve independent settings windows' edits when one changes agent visibility and another changes the IDE or other preferences (#1876-ceee).
- Show cancelled story status and dependency removal actions from the API response; keep plan state visible beside cancellation counts (#1875-c3d9).

- Preserve live attachment uploads when another TUIC instance starts; keep Claude attachment access with disabled instructions and preserve custom wrapper arguments (#1833-aa60).

- Allow worktree removal when its branch tip is contained in any remote-tracking branch, naming that ref as proof. Offer a one-click action to keep branches with local-only commits (#1874-1758).
- Preserve the local branch and report a warning if a concurrent fetch conflicts with the remote proof during worktree removal (#1874-1758).


- Tasks view preferences keep the settings catalogue available and restore nullable query defaults correctly (#1852-35a8).
- Stop answer tint before blank-separated unmarked prose, while retaining wrapped continuations and structured answer content (#1872-1870).
- Merge adjacent marked answer paragraphs into one continuous CLI and Chat tint, including blank paragraph gaps and excluding Codex duration footers. Hide answer glyphs in the CLI grid while keeping raw copy and search text (#1872-1870).
- Tasks board lanes show loaded counts and More controls; cards show assignees and labels with a compact keyboard-accessible Move menu (#1844-858d).
- Preserve account metadata when saving Tasks setup, keep assignee username filters as text, and hide unsupported GitLab roadmap date filters and grouping (#1841-bbac, #1843-9b0f, #1845-66f6).
- Hide Codex/Ink hard-wrapped intent tails with their marker rows, stopping at blank rows and new output (#1761-7249).

- Tasks details display provider enum labels while retaining IDs for edits (#1839-dcbf).
- Jira create forms support searchable Reporter and Assignee, free labels, inline required errors, and configured Project/Type values (#1859-c01f).

- Keep Jira JQL parse errors visible in Tasks lists and boards, with explicit `jql:` and `text:` search prefixes (#1861-8a4c).
- Trackpad and wheel scrolling no longer stalls while the pointer is over the CLI/Chat switch, in either view (#1847-feb9).
- Design Mode automatically loads its own extension on cold Edge launches and opens the discovered dev server. Running profiles and unsupported branded Chrome return clear errors (#1834-f6c4).
- Make Terminal Chat easier to read with one lightly tinted answer card per turn, whole-answer Copy, reading-width limits, collapsible terminal pastes and compact inbox notices. Keep the collapsed tool row and show Claude Bash descriptions when available (#1832-b19a).
- GitHub Settings hides bindings for a unique account/remote, restores Logout for OAuth credentials, and keeps an environment-token disconnect effective until login or restart (#1829-54c2).
- Ego model settings now honor the configured profile and AI Chat workspace. The internal settings service adds managed Ego configuration, readback and presence-only credentials through owner services (#1775-330c).
- Goose returns to idle after a reply and accepts the next submission without waiting for the five-minute stale recovery (#1812-022d).
- Aider returns to idle after a reply and accepts the next submission (#1823-8150).
- Keep child agent MCP bridges on the spawning instance, including isolated `tuic-remote` instances and fallback sockets (#1811-a0fe).
- Align community plugin permissions, CLI binaries and minimum app versions with shipped manifests.
- Keep document preview panels separate for files with the same name in different repositories.
- Cancel pending retry and wakeup decisions when session state changes during composer inspection.
- Discard obsolete plan, story and dashboard results after repository switches or plugin unloads; refresh the MDKB ticker on repository switches.
- Preserve beta installs in the macOS terminal installer and normalize release tag prefixes for default and pinned downloads.

- Desktop dictation in terminal Chat inserts into Compose instead of the hidden CLI. The destination and selection are captured before recording yields; undelivered transcripts stay in Messages for recovery (#1773-5b69).
- A prerelease tag such as `v2.0.0-beta.1` publishes as a GitHub prerelease, never as "latest", and does not update the Homebrew tap. The updater and plugin checks use semver precedence: a beta user is offered later betas and the final release, and a nightly user is offered later nightlies (#1799-d6be).

- Mobile PWA: the shell follows the visual viewport again, so the command input sits above the iOS keyboard; the bottom tab bar is 56 px again and no longer covers the + button; session cards lose the empty space under the close button (#1795-a710).
- Recurring cron Automations now dispatch once per due occurrence and Run Now works for them (#1794-f0bb).
- Restored mobile dictation drafts reconcile with the current terminal line on Send or first edit, preserving words if the desktop cleared the line and avoiding duplicate replay (#1768-a83f).
- Mobile output stops following after a small upward scroll and ignores queued follow frames after the user scrolls away (#1745-63b0).
- Mobile ego questions show Input and open a full, wrapping question card from the header; selecting an option sends one answer (#1759-6047).
- Native macOS Fn dictation keeps recording through window focus changes while the key is held and detects its release outside TUIC (#1763-3361).
- Automations uses readable schedule cards, short repository names, keyboard tabs and a compact toolbar. The first definition opens automatically unless disabled in the dialog; the palette entry also matches scheduler and schedule (#1762-c772).
- The bell no longer counts static plugin status rows; unread Progress outcomes have an explicit Mark as read action (#1764-862a).
- Mobile AI Chat keeps Park and Stop in the composer input row, removing the archive-only row above it (#1746-aa9e).
- Default-app URL and file opens reap their launcher child instead of leaving a zombie process (#1749-f9a0).
- Design Mode retains a wait owner for Chrome/Edge launches, including short-lived handoff processes, independently of the launch runtime (#1707-bd40).
- Duplicate workflow starts report the active run ID instead of a raw SQLite constraint error (#1748-47b0).
- Design Mode delivers the first navigation after a backend restart, including before the first idle heartbeat (#1724-fe7e).
- A console that stops reading the backend's stderr (for example the `make dev` pipe) no longer blocks every thread that logs, the main thread included; console output is now non-blocking and lossy, while retention in the existing lossy file log and bounded `/logs` ring is unchanged (#1638-c94c).
- Design Mode lists only the dev servers of the session being edited (HTML-serving listeners of its worktree, URLs it printed, the configured URL) and excludes TUIC itself (#1723-4a21).

- Reap child processes launched by built-in apps, custom tools and macOS microphone settings without waiting for the launched application to close (#1707-bd40).
- Preserve Design Mode screenshot evidence and send retained feedback to an explicitly chosen replacement agent (#1672-cd3d).
- Attach saved AI Chat tabs when selected, show connection failures with Retry and pending model controls, and name tabs from conversation titles or prompts (#1628-4459).

- Keep enforcing other automation runs' deadlines when stopping one owned process fails (#1616-1882).
- Restore external URL tabs by removing the restrictive `frame-src` CSP so frames inherit the permissive `default-src`.
- Refresh daemon Tailscale status after startup so a reboot before tailscaled is ready does not leave its MagicDNS name rejected until restart.
- Paste text into terminals when rich clipboard content also contains an image; keep screenshot and Finder image attachments.

- Keep hands-free PTY echoes out of the mobile composer, including delayed echoes after typing or reconnecting; preserve explicit Tab completion and editable history recall (#1662-c549).
- Keep mobile Claude tool-call text and wrapped continuations stationary while its status dot pulses or turns green (#1654-a3d5).
- Preserve line breaks between held hands-free phrases and submit the combined turn once (#1656-eb5e).
- Honor Open Desktop UI on iPad, remember the device's choice, and keep a visible return link to mobile in the desktop shell (#1658-fb34).
- Keep terminal Chat following when Claude replaces a transcript at the same path, when it has no subagents, or after a rapid CLI/Chat remount; log failed refreshes or stopped transcript tickers (#1635-3db2).
- Repair stale TUIC MCP bridge paths in Claude private and configured launch profiles, and warn when a missing configured bridge cannot be repaired (#1637-d6e1).
- Search the visible Claude Chat transcript with Cmd/Ctrl+F; matches span inline Markdown and skip collapsed thinking; Enter and Shift+Enter navigate matches, and switching CLI/Chat closes search and clears its highlight (#1633-f2cc).
- Show Claude prompts typed mid-turn in terminal Chat, while keeping task notifications and queue metadata hidden (#1632-ec84).
- Keep mobile AI Chat within the phone width and use the session composer styles with labelled icon actions (#1625-c04f).
- Give the mobile update banner AA text contrast in both themes and place it below the header, away from the status edge (#1626-9529).
- Fix mobile session notification sounds playing outside the visible Sessions list, including delayed completion sounds and hidden PWA documents. Keep muted transitions from replaying on return.
- Mobile slash keybar now inserts `/` like typing and uses the agent’s detected command menu, preserving surrounding draft text.
- Restore headless builds by sharing GitHub account login validation with browser device-flow polling.
- Keep browser GitHub add-account polling separate from default login; emit declared plugin state changes, deliver SDK host messages, close panels on unload, and reject HTTP plugin manifests without allowed URLs.
- Remove clean worktrees whose ignored directories lack owner search permission, without changing permissions on symlink targets (#1607-0733).

- Preserve the next unsent Compose draft when a send or queue completes after leaving terminal Chat, including when the editor has already reopened (#1599-db8a).

- Launch the Design Mode browser without chromey's `--enable-automation` and `--disable-extensions`, so it shows no automation infobar and can load extensions (#1593-987f).

- Keep sidebar wheel and clicks working while the status-bar ticker popover and info balloon, the GitHub panel and the Smart Prompts dropdown are open; their invisible full-window backdrops are replaced by one shared outside-press dismissal that does not consume the press (#1597-fab6).
- Keep sidebar wheel scrolling available while the PR detail popover is open; outside presses dismiss the popover without blocking the underlying control (#1596-df57).
- Remove terminal-grid prompt tint because recorded cursor rows can identify the composer or tool output; keep prompt colours in Chat (#1595-22b1).

- Reject HTML responses to remote JSON RPCs with the endpoint and content type, so Add Repository shows the error instead of an HTML home path (#1594-f297).

- Remote desktop terminal tabs now receive daemon agent identity, parsed state and OSC title/reset notifications through the owning connection (#1581-8fd0).


- Prevent primary terminal presses from temporarily blurring the shared keyboard input through native canvas focus. Physical iPad keyboard retention remains to be verified.

- Keep backend memory census on demand, use cheap watchdog summaries, and identify census bytes as overlapping map accounting.
- Preserve live AI Chat response chunks when reopening a configured conversation, including refused reopen requests.
- Clear session-specific terminal stream notices after replay recovery; show reconnect progress through the existing ten-attempt budget.
- Keep Settings native MCP tool rows concise with dedicated English summaries; preserve full tool descriptions in their information tooltips.
- Release the worktree removal lock when its confirmation dialog fails, so a later removal can proceed.
- **Tablet terminal input** — Touch taps use the main keyboard input instead of an offscreen textarea, avoiding a focus switch on subsequent mouse events and sharing soft-keyboard deletion handling.
- Reap PTY children that exit after terminal EOF or session removal, preventing zombie shells in the headless daemon and desktop backend.
- Return freed terminal scrollback pages to the OS after session cleanup on Linux/glibc instead of retaining them in allocator arenas.
- Keep managed Claude background-task output under `~/Gits/.tmp/claude` by default, preserving an explicit `CLAUDE_CODE_TMPDIR`.

- Start sidebar agents when shell readiness arrives before launch preparation or the remote terminal subscription.

- Return from captured Windows background launches before the command exits, and resolve Git in Windows worktree hooks.

- Match Claude transcript and subagent directory names for Windows profiles and checkout paths containing spaces or punctuation.

- Match Windows worktree paths across Git and native APIs, support deep Git paths, and close upload staging handles before cleanup.
- Stop workflow check process trees on cancellation and shutdown; record story transition provenance without restricting trusted local workflow actions.
- Run Git freshness probes outside workflow and story write transactions, rejecting concurrent persisted revision changes.
- Keep workflow plans Active until approved stories have current integration receipts, and reopen them after canonical ref movement.
- Background completion queue retries reuse a stable key, preventing duplicate wakes after a lost reply; exhausted ambiguous replies remain uncertain even when mail fallback fails.
- Retire Telegram opt-in on observed agent exit before a replacement in the same terminal can inherit it.
- Keep CLI and MCP secret requests connected while users enter values or approve commands; add safe native form creation diagnostics.
- Launch macOS `make dev` from a stable executable copy outside Cargo/mbx targets so target cleanup cannot orphan the running app's firewall identity.
- Show every registered native MCP tool in Settings, including disabled tools, using backend descriptions and switches that follow the existing MCP access filters.

- Bound nightly release notes and link to the full comparison when the commit list exceeds the release body budget.
- Expose the Codex approvals/sandbox bypass in its default run configuration with a warning icon; removing the argument stays effective across restart, older-backend saves, and managed launches. Codex wrapper defaults retain positional task delivery; interactive profiles named `review`, `exec`, or `e` retain submitted task delivery.
- Initialise headless VT screens at the requested terminal width.

- Preserve Claude subcommand arguments without injecting launch-scoped settings.
- Deliver remote MCP confirmation dialogs and their resolution to the desktop. Keep newer remote ACP questions visible when an earlier answer completes.
- Preserve AI Chat replies with parentheses and remote permission snapshots when unrelated card notices arrive.
- Restore additions and deletions in the changed-file diff list, including renamed files.

- Return the exact archive ref holding a deleted branch tip when a reused branch name needs a suffixed archive.

- Publish the Codex notify script with execute permission already set, including concurrent desktop and daemon starts.
- Open terminal directory links in the File Browser and report missing paths without creating empty editor tabs.

- Build bundled WebRTC with Visual Studio for Windows MSVC targets even when MinGW is on `PATH`.
- Restore the Windows process environment API dependency in `tuic-core` after the workspace split.


- Desktop MCP now discovers and addresses configured remote terminals and peers, preserving native output and semantic submit behavior. Authenticated peer mail supports remote replies and remote-to-remote delivery through the desktop hub.
- **Workflow recovery** — Recover each database once per process and continue past individual run failures. Later opens and runtime reconciliation preserve resumed workers instead of retrying restart recovery.

- **Remote file drops** — Dropping Mac files onto a connected remote repository copies them through the authenticated daemon connection. Directory drops keep the recursion confirmation; existing names are skipped. Uploads have a 17-minute total receive deadline, and read-only directories publish correctly. Abrupt daemon termination can leave a staging directory for manual removal.
- **HTTP API security** — Reject foreign browser origins and DNS-rebinding Host names before handlers run. Protected HTTP requests now require credentials even from loopback/LAN; local CLI/MCP IPC retains its existing access.

- **Remote agent notices** — MCP toasts from connected daemons reach the desktop notification bell with the host name, original level and requested sound. Open terminal selects the originating remote tab; unknown sessions leave focus unchanged. Disconnected notices are not queued for replay. Malformed remote notice text is discarded, and identically named connections retain separate notices.
- **Telegram adapter groundwork** — Add offline owner, file authorization, safe Bot API and minimal inbound boundaries. Persist only the atomic polling cursor; unread inbox mail may be lost on restart. Harden offline polling with fixed ten-update batches under a 1 MiB response cap, one cursor write after each successful batch, shared retry scheduling and in-memory rejection stops. Daemon polling and native mail delivery remain disabled pending integration; no live Telegram channel is available yet.

- **MCP Markdown tabs** — Documents opened with `ui action=tab` survive UI reloads in the same window, including native recovery without an unload event. Reopening their stable id updates the restored tab without creating a duplicate.
- **Remote terminal stream failures** — A stalled initial replay, unreadable frame or disconnected stream now shows a persistent error toast. Reconnect attempts remain bounded until a frame reaches the renderer.
- **Answers-only view** — Keep marked answers that precede the first tracked prompt. Show a short notice when no marked answers remain in the retained history.
- **Stable MCP bridge** — Agent configs use an atomically installed bridge outside Cargo targets. Rebuilds and target cleanup no longer remove the executable needed by new MCP connections; previous bridge revisions remain available through updates.
- **Remote agent detection** — Agents started by hand in a headless terminal gain backend agent state, safe submit and mail wake. HTTP and desktop foreground detection now share the state update. Rejected submissions and unavailable mail wakes explain the cause and the next action.
- Revoke agent identity when the foreground returns to a shell after the agent was observed, retaining startup presets and transient helpers; recognise native versioned and updater-replaced Claude executables on Linux.

- **Hands-free controls** — Start conversation uses the accent action style. A coloured Running/Stopped indicator keeps the current state visible.

- **Sidebar agents toggle** — A separate, always-visible chevron controls the agent list. The status icon selects the branch, and collapsed counts stay beside the chevron.
- **Bodyless IPC replies** — CLI and bridge response decoding completes at the headers for HTTP 1xx, 204 and 304, and CLI HEAD replies, instead of waiting for a body or connection EOF.

- **Named-instance IPC clients** — `tuic` and `tuic-bridge` now select the server's instance socket with `--instance <id>` or `TUIC_APP_INSTANCE`. The CLI background runner keeps the same namespace, and bridge fallback discovery cannot connect to another instance.
- **Claude prompt copy** — Copying a wrapped prompt removes the composer marker and continuation margin, joins width-supported wraps, and retains typed newlines and pasted content. Cleanup requires a column-zero composer origin; partial selections and VT soft-wrap continuations retain literal prompt glyphs and indentation An oldest retained row with an unknown predecessor stays literal until fully erased and rewritten (#1411-097c, #1414-4366, #1418-48c7).

- **Suspend Tab** — Right-click a terminal tab → Suspend Tab ends its process and agent to free memory and CPU, and keeps the tab (marked `zz`) restorable like after a restart. Resume Tab, or the Resume button in the tab, opens a new session in the same folder and resumes the agent. A suspended tab stays suspended across a restart. Suspend is refused while the agent is working or a question awaits input. MCP: `session action=suspend` returns the tab's verdict, or an error when no UI is attached. Unlike auto-standby, which only pauses an idle process, a suspended tab holds no process.

- **Branch integration proofs** — MCP can list integration verdicts for all local branches or query one branch, including its worktrees and proof. The sidebar and branch panel recognise squash merges, no-op merges and revised twin patches. Content-based verdicts require an archive of the current tip before safe deletion.

- **AI Chat toasts and bubbles** — Toasts keep clear of the docked AI Chat panel and return to their usual corner when it closes or is detached. A short user message no longer shows an empty second line: its Copy button moved outside the bubble.
- **ego Login from Settings** — Each provider under Settings → AI Chat has a Login button that opens a terminal tab running `ego auth login <provider>`; the key never passes through TUICommander.

- **Safe orphan cleanup countdown** — Clean detached worktrees are removed after a configurable countdown in the Ask dialog. Dirty or untracked worktrees and commits not reachable from a branch require explicit review. Agents can answer the pending dialog through MCP, with a fresh backend safety check before removal.

- **Managed child idle close** — Idle managed agent children close after a configurable delay, while unread mail, background work, keep-open, or a failed background wake keeps them available.
- **Orphan worktree cleanup** — The status message counts only successful removals and does not claim success when cleanup fails.

- **Native desktop alerts** — Agent questions and Progress outcomes send system notifications while TUICommander is unfocused, with a short duplicate suppression window. Clicking one on macOS returns to its terminal or Progress project. The macOS sender accepts repeated requests without holding a backend thread per unanswered alert.
- **Background command wakes** — `tuic bg` retries when a transient queue error and failed mail leave the caller unwoken, records the originating session and attempt count in `.wake`, and preserves the final error after its retry limit.
- **Queued Codex confirmation** — A stop hook can delay the Working screen for several seconds. Queued submissions now wait long enough for that confirmation before showing an uncertain-delivery error.
- **Queued Claude confirmation** — Claude can hold a submitted notice in its own queue for several seconds. TUIC now waits for its busy hook or Working screen before showing an uncertain-delivery error.

- **Claude questions on mobile** — The session shows every AskUserQuestion option and offers those choices instead of generic Yes/No. Tapping a choice navigates Claude's menu and submits it with Enter.

- **Mobile Codex questions** — Open queued questions from the session header, see their choices, and answer with one tap or typed notes. The question overlay does not reduce terminal space.

- **CLI MCP worktree timeouts** — On Unix, `tuic mcp` and `tuic repo` wait up to 305 seconds for worktree creation and removal. Other commands retain their short timeout. A timed-out MCP request now warns that the server may still complete it, so callers can inspect state before retrying.

- **Mobile Markdown images** — Relative images in repository Markdown now load from the file's directory through an authenticated image route. Paths outside the selected repository and non-image files are refused.
- **Mobile Progress, Activity and Settings** — Long journal messages expand on demand, Activity shows local times and minute durations, and Settings shows app and server versions and offers a light theme saved separately from the desktop theme in server preferences.

- **Mobile Files** — Repository paths keep their end visible and reveal the full path on long press. The tree puts hidden folders after normal ones and searches nested files. File actions share the title row; the editor fills the available height and wraps lines.
- **Compact mobile session header** — A 56 px row shows the agent logo, state, session name, and tasks count. Intent, tasks, and session progress open temporary sheets; Files, output search, Ideas, and quick commands remain reachable from overflow without reducing terminal space.

- **AI Chat prompt parking** — `Ctrl+S` parks a draft and its images while you ask something else; the parked draft returns after Send. The composer control also works on phones.

- **Mobile slash commands** — Typed and menu-selected commands wait for the agent's input gap before Enter, so Codex accepts the submission. The Codex quick-command widget offers `/status` in place of unsupported `/help`.

- **Mobile session links** — Markdown references in terminal output open the mobile Files editor, while web links open in the phone's browser. A path outside registered repositories shows a refusal with the path.

- **Mobile session search** — A magnifier above the session list filters by session name, repository, worktree, branch, or agent.

- **Concurrent settings saves** — Editing different settings in overlapping windows now preserves both changes across app, agent, notification, UI, repository, remote connection, prompt, notes, activity, keybinding, dictation, and GitHub account and binding configuration.

- **MCP current tool-call results** — The stdio bridge now returns `resultType: "complete"` for 2026-07-28 tool calls, including tool-level errors, so current-protocol clients can use TUIC tools. Legacy tool-call responses keep their existing shape.

- **Worktree removal with read-only build artifacts** — Removal now makes files inside the checkout owner-writable before Git deletes them, and names a leftover directory when cleanup cannot complete.
- **Manual story dependencies** — Approving a prerequisite immediately releases eligible dependents in plans without a workflow run. Workflow-owned plans continue to require current integration receipts. Active-run reconciliation now runs on first workflow use after desktop or headless startup.

- **Native story review** — Independent managed reviewers and local API clients can approve stories with recorded actor provenance; the session that claimed a story cannot approve its own work. The browser dialog offers the same approval action as desktop.

- **Workflow worktree assignments** — Runs accept registered branch worktrees for story attempts while rejecting paths outside the repository's registered checkouts.

- **ACP peer mail receipts** — Sending normal or urgent mail to an ego peer with a subscribed MCP-over-ACP inbox now reports the ACP delivery route, including when it is registered as an orchestrator; disconnected peers still report inbox-only.

- **Worktree removal review** — Confirmations identify untouched branches, live sessions, and local file counts. One-click Merge & Archive asks before moving a live agent's checkout. MCP and HTTP removal report the same hazards; automatic PR-close cleanup and merged-worktree archiving skip live or dirty worktrees and report why.

- **Automatic remote daemon updates** — An optional per-machine setting updates an idle outdated daemon after connection. The update survives the daemon's restart, retries when a changing session count settles, and refreshes live session counts while connected. Stalled transfers time out. The manual update action is disabled during an automatic update. Manual and automatic updates claim the same connection, so concurrent requests are rejected and both appear as in progress.

- **Worktree cleanup after external removal** — Removing a checkout already unregistered by Git now cancels its pending build-input copy even when leftover directory cleanup fails.

- **Push-to-talk sustained-speech gate** — The final pass uses the hands-free frame and duration rule to skip short noise bursts before Whisper. Its activity floor follows the configured transcription RMS floor so quiet sustained speech can still reach Whisper.

- **Push-to-talk skip reasons** — When the final transcription rejects audio, the dictation status now shows the specific speech-gate reason instead of always saying “no speech detected”.

- **One AI Chat across repositories** — The AI Chat is the same conversation whichever repository is on screen: switching repository keeps its tabs and starts nothing, and the repository you are viewing is sent with each message as context. ego starts with your first message (or **+**), runs in `~/Gits`, is shared by every window and the phone, and is ended when TUICommander quits.

- **ego reaches TUICommander over ACP** — The AI Chat's ego sessions now get the `tuicommander` MCP server on the ACP connection itself (MCP-over-ACP) instead of a `tuic-bridge` process. Each tool call no longer opens a fresh HTTP MCP session; the tools, their names and ego's permission rules are unchanged, and ego can cancel a running call. Claude Code, Codex and other agents keep using the bridge and HTTP `/mcp`.

- **AI Chat replay storm** — A chat tab replays its conversation at most once at a time, and a failed replay waits for the person to select the tab or press Retry instead of repeating on every update. The backend refuses a second `session/load` or `session/resume` while one is pending, and logs every attach with its method and session id.

- **AI Chat layout and composer** — Collapsed tool activity keeps commands in the expanded view, message Copy has reserved space, and streaming output follows the bottom until you scroll up. The composer grows with text and condenses pastes over 200 words into a marker until sending.

- **New worktree tabs** — A session spawned before its worktree appears in the repository list moves under the registered repository after a refresh, without a misleading Register toast.

- **SSH remote readiness** — Tunnels become Connected after SSH survives startup and every local forward accepts connections. Installed remote daemons get a bounded health retry during startup.

- **AI Chat sent messages** — A sent prompt appears once when ego streams it back in chunks, including replies chosen from suggestion buttons.

- **AI Chat controls** — Pause, Resume, Compact and New use accessible icon buttons in one row, with a shortened model name that yields space to the actions.

- **MCP tool search** — `search_tools` again ranks `repo` first for GitHub PR and CI queries; its description names the PR/CI summary that `repo action=status` returns.

- **AI Chat transcript** — Message Copy appears on hover or keyboard focus, and a trailing inline `suggest:` token becomes reply buttons.

- **MCP bridge session cleanup** — A bridge closes its upstream protocol session when its stdio client exits. The server removes stale sessions left by abrupt bridge exits when the same peer reconnects, while preserving active sibling bridges. Failed bridge reconnects pause between attempts.

- **AI Chat session settings** — The control bar shows the current model and mode. A settings dialog labels every option ego offers and reports rejected changes.

- **AI Chat parity** — Select or copy transcript text and code, open web and file links through the terminal's handlers, and keep parallel ACP conversations in chat tabs. Finished tool calls stop pulsing even when ego sends no final tool update.

- **AI Chat permission alerts** — A pending ego permission or form request can alert a subscribed phone when the desktop is away. The notification opens the matching mobile conversation; answered requests and ordinary activity do not alert, and each conversation has a 30-second limit.

- **AI Chat failed turns** — ACP prompt diagnostics and empty replies appear in the transcript; small choice requests use direct buttons, and untitled conversations have readable picker labels.

- **Push-to-talk hallucination filter** — A bare “Grazie a tutti.” is discarded, while dictated instructions containing those words are retained.

- **Managed child questions** — Separate questions remain in the parent's inbox after earlier answers and later state updates.

- **Browser agent resume verification** — HTTP verification carries the agent PID and saved profile environment, so sessions under a non-default Claude, Codex or Gemini profile are checked in the correct store.

- **Codex approval cancellation** — Esc clears a canceled approval's waiting badge when the composer returns, without clearing a later question.

- **Agent menu run-config environment** — Active-terminal and sidebar launches apply the selected run config's environment only to the launched agent. Quoted and Unicode values stay intact, and menu overrides cannot replace TUIC peer identity variables, including differently cased names on Windows.

- **AI Chat session details** — Live ACP titles update the header and conversation picker. A footer shows context-window use and reported cost.

- **Agent menu run-config environment** — Active-terminal and sidebar launches apply the selected run config's environment only to the launched agent. Quoted values stay intact, and menu overrides cannot replace TUIC peer identity variables.

- **AI Chat image paste** — Pasting a supported image stages a removable preview and sends its bytes as an ACP image block when the agent advertises image prompts. Oversized or unsupported images show a refusal before upload.

- **AI Chat conversation recovery** — The last selected ego conversation reopens after a restart. The picker shows previous conversations by title and latest activity, then loads their history once.

- **Managed Codex wrapper trust** — Codex run configs that forward launcher arguments receive the same launch-only workspace trust override as direct Codex spawns.

- **Missing worktree cleanup** — A missing checkout's registered Git state can be confirmed and pruned from desktop or HTTP. Submodule refs are preserved first; lock override remains a separate confirmation.

- **Safer Markdown and WebView links** — Markdown file links with `:line:column` open at the requested line, paths traversing into macOS protected home folders are not probed, and WebView recovery saves only app-origin URLs.

- **Headless MCP voice binding** — `tuic-remote` refuses voice calls from connections without a live terminal before reporting that audio is unavailable.

- **Agent inbox FIFO and paging** — A full inbox accepts new mail by evicting its oldest message and reports unread losses in `missed_count`. Limited reads return oldest unread mail with `has_more`; an omitted limit returns all retained fresh mail.

- **MCP agent spawn configuration** — Spawn accepts per-child environment variables, with TUIC peer identity protected. Run configs can set an optional model that the spawn call overrides; legacy `--model` arguments keep their existing conflict behavior.

- **Faster desktop startup** — AI Chat and its markdown renderer load when the conversation opens, keeping the initial desktop bundle within its gzip budget.

- **Stable dev window** — Vite ignores tooling files in `.tmp/` at every directory depth, so temporary HTML cannot reload a live window.

- **Remote agent configuration errors** — Failed remote config loads identify the connection and endpoint, remain retryable, and cannot overwrite the remote file with an empty fallback.

- **WebView reload cleanup** — Reloading a desktop document releases its own terminal grid channels, delivery gates and plugin output watcher sets before the new document registers. Other windows keep their live subscriptions.

- **Urgent agent mail** — `agent send` now distinguishes default `normal` mail from `urgency="urgent"`. Urgent mail keeps its body in the inbox and submits a payload-free notice to a busy Claude Code or Codex recipient when the composer is safe. The CLI presents it at the next tool boundary without interrupting the current tool. The sender gets a receipt for the notice write or a queued-fallback reason; repeated urgent mail from one sender uses one unread notice until the inbox is read.

- **Claude activity status** — An idle Claude session no longer stays marked Working indefinitely when a mail wake reaches its detailed transcript view without starting a turn. Shell state changes now have a consistent trace.

- **Push-to-talk release and long audio** — Fn release stops microphone capture even while the WebView is busy, focus loss recovers missed key-up events, and slow streaming passes no longer discard the first 30 seconds of pending audio without a warning. File logs retain timing and length diagnostics without transcript text.

- **Activity Dashboard window size** — An oversized saved detached window now reopens at the compact 550×650 default instead of filling most of the display.

- **MCP tab repository ownership** — External file and HTML/URL tabs opened by an MCP caller now belong to that caller's registered repository, even when another repository is visible. Focused opens switch to the caller's repository; background opens keep the current view.

- **Terminal link positions** — File links with `:line:col` now place the editor cursor at the requested column. Clicking another position in an open file navigates the existing tab without discarding edits.

- **Terminal file line links** — Clicking a file path with `:line` now opens the built-in editor at that line, including for Markdown files.

- **External links in embedded previews** — Clicked web and mail links in HTML previews and inline plugin panels open outside the app. Cross-origin dashboards show a browser fallback toast when WebView navigation is blocked.

- **External Markdown review saves** — Inline tweak comments on Markdown files outside the active repository now write to the external file. A failed write shows an error and keeps the draft open for retry.

- **MCP file tab identity and visibility** — Native `tuic://open` and `tuic://edit` tabs use the MCP id: distinct ids coexist and repeating an id updates its tab. Tabs stay visible after selecting a terminal in a repository without an active workspace. Clicking an existing path outside registered repositories in terminal output opens it in the native viewer or editor.

- **MCP tab repository scope** — Unpinned native file, HTML and URL tabs opened through `ui action=tab` return when their opening repository is selected again. Pinned MCP tabs remain visible across repositories.

- **Open links from the code editor** — Cmd/Ctrl+click opens web URLs, Markdown links, local paths and directories. Paths can point outside a repository, and missing files show a toast. MCP `tuic://open` now previews external Markdown files as Markdown.

- **Code editor font zoom** — `Cmd/Ctrl` plus, minus and zero now zoom or reset the active editor tab with the same font range and step as a terminal.

- **Mobile session and feed repair** — Connected remote sessions open live output and close through their owning machine. Mobile Progress discovers projects with journal entries, and Activity loads saved events when opened.

- **Progress toast dismissal** — Tapping a toast closes it without switching repositories or terminals. The dedicated **Go to repo** button still navigates to the reporting workspace.
- **BREAKING: smaller native MCP tools** — `agent register/list_peers` now takes `path` instead of `project`; `repo worktree_lifecycle/worktree_remove` now takes `branch` instead of `workspace_id`. Removed `agent detect/stats/metrics`, `session process_stats`, and `repo prs/issues/close_issue/reopen_issue/ci_logs` in favor of their single-call HTTP routes. Migration hints for these removed actions were later removed in #2115-1333; clients must use the HTTP routes directly. This saves tool tokens by keeping one name per concept and removing duplicate actions from schemas and output choices. The `worktree_create` response still carries `workspace_id` alongside `branch` for HTTP parity. `tuic agent list-peers --path` and `tuic repo worktree-remove <path> <branch>` use the new names.

- **Remote repository terminals and browsing** — New remote terminals attach to their owning machine's stream and show launch failures in the pane or stream failures in a persistent toast. Remote PTY creation rejects a missing working directory instead of registering an empty terminal. The remote folder picker starts at the host's reported home directory and shows readable permission errors while keeping path entry available.

- **Subagent attribution** — The Activity Dashboard uses the same robot marker as the sidebar. Its tooltip names a live parent even when the parent's TUIC identity differs from its PTY ID.

- **Compact Activity Dashboard** — The inline overlay matches the detached window's compact width and remains inside narrow main windows.

- **Ask from the phone** — A managed agent's explicit blocked question reaches the mobile PWA by Web Push when the desktop is away, including a focused Mac idle for two minutes. The notification opens that session; a typed answer uses the same atomic submission receipt as the coordinator. Disabled push diagnostics no longer claim a delivery.

- **Progress stays accessible** — The toolbar bell always includes Terminal Progress, even after all updates are read. Open it with `Cmd/Ctrl+Shift+P` or from the command palette; the unread badge keeps counting new entries.

- **File browser opens in tree view** — New installations and preferences without a saved view mode show the directory tree by default. An explicitly saved flat list remains selected.
- **Markdown links stay in the app** — File and directory links in rendered Markdown open the appropriate TUICommander view; heading and line targets work, missing files show a toast, and unsupported URL schemes cannot navigate the WebView.
- **Markdown links stay in the app** — File and directory links in rendered Markdown open the appropriate TUICommander view; heading and line targets work, missing files show a toast, and unsupported URL schemes cannot navigate the WebView. Local symlinks and parent paths work, UNC links are refused, and internal preview/plugin frames remain available.
- **MCP bridge startup guard** — A TUICommander executable without its `tuic-bridge` sidecar no longer edits agent MCP configs. An explicit install cannot replace an existing bridge entry with an unresolved bare command; a missing entry may still use that fallback with a warning that lists searched paths.
- **MCP bridge startup guard** — Startup requires a non-empty, executable sidecar from a stable app location. A dev or stray build keeps an existing working absolute MCP command, while a missing command can be repaired. Config edits preserve permissions, symlinks, comments and user-added entry fields; an unresolved bare command cannot replace an existing entry.
- **MCP bridge startup guard** — Startup requires a non-empty, executable sidecar from a stable app location. A dev or stray build keeps working absolute commands, custom wrappers and HTTP entries; only a bare bridge name or broken absolute path is repaired. Config edits preserve permissions, symlinks, comments and user-added entry fields. Goose edits retain the file's indentation and verify that other extensions are unchanged.

- **CircleCI CI Auto-Heal** — Failed CircleCI checks can now contribute bounded, sanitised logs when a token is configured. Token removal is explicit, and remote transports use the same protected backend path.


- Agent command injection uses the longer Codex-safe Enter gap when the agent type is still unknown. MCP `session input` also separates text and Enter for Claude and other identified agents.
- Worktree cleanup recognizes a merged GitHub PR whose head contains the local tip after a squash merge, and recognizes branches already contained in the checked-out integration branch. Warm copies retain ignored build directories while restoring owner write permission in the new worktree so sealed source caches do not block removal. MCP `repo branch_delete` safely deletes an integrated local branch without a worktree.
- Dictation auto-send and other injected prompts now submit in Codex after its paste-burst Enter suppression window, in both the frontend and MCP session paths.
- **Agent native scrollback** — TUICommander launches Claude, Codex, Grok and supported OpenCode versions without alternate-screen rendering by default, including resumed and orchestrated sessions. A one-time warning names any agent that still enters alternate screen.
- **Agent native scrollback** — TUICommander launches Claude, Codex, Grok and supported OpenCode versions without alternate-screen rendering by default, including resumed and orchestrated sessions. One Rust policy also prepares commands typed into existing terminals. Capability checks have a deadline and warn on failures; a one-time warning names any agent that still enters alternate screen.
- **Native scrollback for agents typed in shells** — New TUIC zsh, bash and fish shells apply supported Codex, Grok and OpenCode screen flags to manually entered commands. Settings → Agents has a default-on per-agent control for new launches; explicit CLI flags and non-interactive subcommands retain their behavior.
- **Progress intents survive narrow terminals** — Hard-wrapped intent text now keeps its complete title across several rows. Adjacent indented prose stays separate, long intents keep their tab-title event while the journal stores a redacted 500-character version, and ordinary repaints avoid unnecessary grid reads.

- **Side panels follow an agent click to another repository** — A click on an agent row under another repository in the sidebar now moves the Notes, Git and Files panels to that repository, as a click on its branch row does. Opening another repository's settings no longer moves those panels there.
- **No duplicated agent rows after a WebView reload** — A surviving agent tab is re-adopted with the intent and prompt the backend holds, so its Context bar is there before the terminal measures. Before, the bar appeared later, the pane shrank, and Claude's repaint for the transient taller height was pushed into scrollback a second time.
- Mobile terminal output rejoins agent prose wrapped at the desktop PTY width before wrapping it for the phone, while preserving lists and tables.
- **Progress records worktree terminals** — An `intent:` from a terminal running in a managed worktree outside the repository root was dropped because the directory matched no registered repository. It now resolves to its workspace and is recorded against the parent project.
- **Multi-line teammate prompts join their spawn** — A teammate subagent was matched to its spawn by comparing the prompt with the raw JSON line, where every newline is escaped, so any multi-line prompt never matched.
- Dictation auto-send submits long transcriptions to Claude Code again. Claude
  treated a long text as a paste, stripped the Ctrl-U prefix inside it as an
  invisible character and refused the following Enter. Agents now receive
  Ctrl-U, the text and Enter as separate, time-spaced writes — both from the
  frontend and from MCP `session submit` and peer delivery.
- Restore captured agent intent and the last substantial prompt from backend
  session snapshots, including reconnects and state updates. An idle Grok tab
  no longer needs another parsed output event to recover its Context bar.

- Keep a new terminal drag selection visible while output arrives after an
  earlier selection was copied. The previous copied text no longer invalidates
  the range currently being dragged.

- Keep terminal selections attached to retained text when output rotates a full
  scrollback buffer. Copying uses the displayed history snapshot so further
  output cannot silently substitute a different row.

- Use the newest visibility observation after terminal resize. A queued hidden
  observation followed by a visible one must not leave the canvas ignoring live
  frames while its backend rows remain intact.

- Preserve terminal combining marks through text extraction, live and scrollback
  grid frames, canvas painting, copy and search. Marks arriving after their base
  letter now trigger a repaint; Unicode string offsets no longer displace links
  or buffer-search highlights.

- Dictation no longer drops a live transcription window merely because its final second is quiet. Whole-window speech gates remain active.

- **A repainting agent no longer grows the scrollback it never printed.** `CSI M` (delete
  lines) and `CSI S` (scroll up) pushed the rows they removed into history, so a TUI that
  redraws with them added scrollback the agent never wrote. Lines now enter history only
  when they leave the bottom of the screen; a linefeed past the bottom margin is unchanged.
  (#834-1878)
- **`tuic agent send` no longer reports a successful delivery as refused.** The
  registry removed its ambiguous `accepted` field when `delivered` and
  `delivery_path` became authoritative, but the CLI still required that removed
  field after sending. A message could wake its recipient and then make the
  sender exit with “Registry did not accept the message”, inviting a duplicate
  retry. The CLI now validates the current three-field delivery report and
  accepts both surfaced and honestly buffered inbox-only routes.

- **Child results wake a ready orchestrator even while background work remains.**
  A real background descendant keeps the derived task state `working`, so the
  mail router rejected a child `RESULT` even when the shell was
  idle and the empty composer was confirmed ready. The router now reuses the
  stricter composer-safety gate for that one state: the parent receives only the
  payload-free inbox notice, while busy turns, questions, and partial drafts stay
  untouched and the authoritative result remains exactly once in the inbox.

- **The AI Chat panel reaches TUICommander's tools on a default install.** The one
  MCP server an ego session is given was an HTTP URL built from the TCP port this
  process bound, and that port only exists while the TCP listener is up — which
  happens only when Remote Access is enabled, and Remote Access is off by default.
  So an ordinary install handed ego no server at all: a session that opened
  normally and could reach nothing, with no error to say why. It now runs over the
  `tuic-bridge` sidecar on stdio, the same adapter every terminal agent already
  uses to reach `mcp.sock` — a socket that binds unconditionally. Nothing new
  listens, and turning Remote Access on or off no longer changes what ego can do.
  A named `TUIC_APP_INSTANCE` travels with the entry rather than relying on being
  inherited twice, so a test instance cannot end up driving the default one's
  repositories.


- **Notification sounds no longer overlap during a burst.** The anti-spam gate
  used to be tracked separately for each tone, while every accepted tone opened
  its own native playback thread. A completion, question, and attention event
  arriving together could therefore all play at once. Normal notifications now
  share one 500 ms playback gate; explicit Settings test clicks still bypass it.
  Each native tone also ends on an exact zero-amplitude sample and drains 100 ms
  of silence before closing the output stream, removing the crackle that could
  follow an otherwise clean chime.

- **A dependency's `log` output is no longer presented as a TUICommander
  error.** `tracing_log` gives every record it bridges from the `log` facade the
  target `"log"`, so the ring buffer filed them under that literal and the
  audience fell through to `user` — the default tab of the error log, and the
  only audience that moves the unseen-error badge. A TLS-intercepting middlebox
  on the network was therefore reported as an unbroken flood of app errors from
  `rustls_platform_verifier`, one per registry retry. Bridged records now carry
  their real module as the source and the `diagnostic` audience; nothing is
  dropped, and the line that is actionable ("Upstream '<x>' request failed") is
  ours and unaffected.


- **The Progress journal no longer fills with the same intent.** A repeat of a
  project's newest intent — same text, same agent — now returns that entry
  instead of adding a row. The changed-row parser handed the same `intent:`
  line back on every repaint it survived (one intent landed 17 times in 8
  seconds), and 596 of 764 recorded entries were byte-identical to the one
  before them. Agent reports (`done`, `blocked`) are still never collapsed.

- **The delete icon in the Progress dialog hides again when the pointer leaves
  the row.** It followed the tab bar's hover-reveal pattern only halfway: the
  opacity fade let WKWebView leave the icon visible on every row the pointer
  had crossed. The fade is gone and the reveal is gated on `hover: hover`.

- **A closed plan tab no longer comes back when you re-enter the repository.** The
  Plan Tracker plugin re-opened the plan named in `.claude/active-plan.json` on
  every repository switch, pinned, even after the user had closed it. It now
  opens each plan once per app run, like the plans it discovers from terminal
  output and from the `plans/` watcher.

- **`make dev` no longer starts on the isolated test configuration.** The
  default that points `make test` at its own `instances/tuic-test/` namespace
  was written as a bare `TUIC_APP_INSTANCE?=tuic-test`, which is a *global*
  make variable however far down the file it sits, so `make dev` expanded it
  too and the daily driver came up against an empty configuration directory:
  every repository appeared to have vanished. No data was lost — the production
  `config.json` and `repositories.json` were never opened — but the fix had
  already been written once and lost, and the fright arrived a second time.
  The assignment is now scoped to the `test` target, both documented override
  forms still win, and `make dev` prints the configuration directory it is
  starting on, because an inherited `TUIC_APP_INSTANCE` still beats the
  Makefile and no check can see a developer's shell.

  A guard in `make check` asks make what it actually expands rather than
  trusting how the line reads, and `pre-commit` runs it whenever the `Makefile`
  is staged — `make check` is the once-per-batch target, and this repository
  pushes straight to `main`, so a bad edit used to land before anything looked
  at it. The guard reports a distinguishable failure when `make -n` errors or
  when a recipe stops printing the variable at all; previously both cases
  produced the empty string, which is also the correct answer for `make dev`,
  so a broken `Makefile` passed the check and printed its tick.


- **Plugins can no longer read legacy MCP-upstream credentials.** The
  `credentials:read` guard now rejects the historical `tuicommander-mcp`
  keychain service through the same constant used by credential migration,
  while plugin-owned service names remain readable.

- **The bundled BM25 search index no longer depends on the unmaintained
  `fxhash` crate (RUSTSEC-2025-0057).** The ~90 lines it used (`FxHasher`,
  `FxHasher32`, `FxHasher64` and the `hash`/`hash32`/`hash64` free functions)
  are now vendored directly into the `bm25` fork, with the upstream
  `byteorder` reads replaced by `u32`/`u64::from_ne_bytes`. The algorithm is
  bit-identical — pinned by a golden-vector test against the real crate and a
  fixture snapshot captured before the change — so every existing
  content-index snapshot on disk still loads and searches exactly as before.

- **A hydrated repository with a missing or blank display name no longer crashes
  the whole app.** `normalizeLoadedRepo` now sanitizes it to a deterministic
  path-derived fallback at the persistence boundary (load and remote adoption
  alike), and the Command Palette's own sort no longer trusts a malformed
  action's label — it falls back to the action's id and logs the offender once
  via `appLogger` instead of spamming on every keystroke's re-sort.
- **The crash screen now copies the complete diagnostic, and desktop/mobile
  share one implementation.** A shared `CrashScreen` component (used by both
  `ErrorBoundary`s) copies the exact rendered message plus the full stack
  through `src/utils/clipboard.ts`, shows a visible "Copied"/"Copy failed"
  state, and logs a copy failure via `appLogger` rather than `console`. Reload
  is unchanged.
- **A stale-temp shell repository (empty, non-git, path gone, created under a
  temp root) is now classified server-side and quarantined from the sidebar
  instead of remaining a permanent ghost row.** The classifier
  (`config.rs`) requires ALL of: filesystem metadata proves the local path is
  absent (`NotFound`; permission and other I/O errors preserve it), it falls
  under a recognized temp root, `isGitRepo` is explicitly `false`, there is
  exactly one shell-only workspace with no terminals/saved terminals/commit or
  parent state, and no user metadata — any one mismatch leaves the row untouched, so
  a legitimate offline/unmounted repository is never touched. Repair is
  user-explicit only: the sidebar surfaces a count and a list of exact
  candidates, and confirming writes a timestamped backup before removing
  precisely those rows in one transactional write (refusing the whole request
  if any named row no longer classifies as stale). No implicit or global
  deletion.
- **A debug/test desktop launch can now get its own isolated config directory.**
  `TUIC_APP_INSTANCE=<id>` (read once at the very top of `run()`) reuses the
  same named-instance machinery `tuic-remote --instance` already had, so a
  throwaway verification run no longer has to share `repositories.json` with
  Boss's production instance.
- **`tuic <dir>` no longer registers a temporary directory as a repository.**
  Registration is permanent, so a temp path became a sidebar row pointing at
  something the OS later deletes — fifteen such rows accumulated over two days
  with nothing recording where they came from. `tuic` now refuses a directory
  at or below the temp root of the shell it runs in (`TMPDIR`, `TEMP`/`TMP`) or
  below `/tmp`, and points at `tuic new <dir>` for a shell there instead. The
  check lives in the CLI rather than the app precisely so a custom `TMPDIR`
  counts as temporary. Existing rows are unaffected; remove them with the
  sidebar's **Remove Repository**.
- **A Rust unit test can no longer read or write the real config directory.**
  `config_dir()` silently fell back to the user's platform directory when a
  test omitted `set_config_dir_override`, which is how disposable fixtures
  reached the live `repositories.json`. It now falls back to a safe,
  process-scoped temp directory instead — deliberately not a panic, which
  reproducibly deadlocked or aborted parts of the full test suite (a
  non-reentrant guard mutex, and a poison-on-panic interaction) rather than
  isolating cleanly.
- **The crash screen no longer leaks its copy-feedback timer.** The two-second
  reset that returns the "Copy error" button to idle had no cleanup, so it
  fired against a disposed signal when the boundary tore the tree down.
- **Fresh terminal tabs now retain their session alias.** The backend could emit
  `term-alias-assigned` before the frontend associated the new PTY session with
  its tab, so the event was discarded: the tooltip fell back to `Terminal N`
  and the context menu had no alias to copy even though MCP already listed it.
  Early alias events are now retained until that session binding exists.
- **MCP confirmation calls now allow the full answer window.** The stdio bridge
  previously aborted `ui confirm` after its generic 10-second response timeout,
  even though the server correctly waits up to 300 seconds for an answer. The
  bridge now reserves the server window plus five seconds of transport margin.
- **An unanswered MCP confirmation now reports its own timeout instead of a
  bare 408.** The HTTP server's outer request timeout and the confirm
  handler's own answer-window timeout were both 300 seconds, so the outer
  layer could win the race, drop the handler's future before its cleanup ran,
  and hand the caller `408 Request Timeout` instead of the documented
  `{confirmed:false, reason:"no answer within 300s"}` body — dropping the
  future also meant the pending `confirm_responses` entry leaked and no
  `McpConfirmResolved` event told any client to dismiss the dialog, so it
  stayed on screen after the caller had already moved on. The server's outer
  timeout is now 301 seconds, a deliberate 1-second margin over the confirm
  window (itself 4 seconds under the local bridge's 305-second wait), so the
  handler's own timeout always resolves first.
- **Remote devices can log in with Basic Auth again.** Settings → Services saved
  the remote-access password on its own, so a password could be stored while the
  username stayed empty. An empty username makes the server report the
  credentials as not configured and answer every attempt with 401, while the
  field still showed the `admin` placeholder that reads like a default. Saving a
  password now writes the username too, falling back to `admin` when the field is
  blank, and clearing the username while a password is set no longer disables
  authentication silently.
- **Post-merge cleanup no longer freezes the window while it runs.** Each step of
  the dialog — switch branch, delete the local branch, archive or delete the
  worktree, close the branch's terminals — called a command that ran inline on
  the IPC thread, which on macOS is the main thread, so the whole WebView was
  locked for the length of the git work. All four now run on the blocking pool,
  matching what their HTTP equivalents already did. Closing terminals was the
  worst of them: it waited up to 200 ms per session, so the freeze grew with the
  number of tabs on the branch.

- **Codex usage is visible in the active agent badge.** Claude and Codex already
  shared one polled usage ticker, but the general ticker hid that slot on every
  agent tab while the badge absorbed it only for Claude. A Codex tab therefore
  hid a valid Codex result on both paths. The badge now absorbs a usage result
  whose provider label matches the active Claude or Codex tab, opens the
  matching dashboard on click, and keeps a stale result from the previous
  provider hidden during an asynchronous switch.

- **The usage ticker no longer assumes Claude.** The polled provider defaulted to
  Claude whenever no agent tab was active, which on startup is every install. A
  Codex-only user therefore saw a Claude reading — in practice `Claude · no
  token`, since there are no Claude credentials to read — until a Codex tab was
  focused, the exact wrong-vendor number the shared slot exists to prevent. The
  poll now stays silent until a Claude or Codex tab is seen, and remains sticky
  on that provider afterwards, so switching to a shell still keeps the number on
  screen.

- **A child result no longer waits for another child to close before waking its
  parent.** Mail sent while an orchestrator was working was buffered correctly,
  but an idle shell could still report `working` until its asynchronous
  background-process probe settled. That settlement emitted the parent's own
  lifecycle state without reevaluating its pending inbox wake, so the result
  stayed invisible until an unrelated child event re-entered the router. The
  same authoritative probe settlement now submits the coalesced, payload-free
  inbox notice; result content remains in the FIFO inbox.

- **Copy Path on a tab gave a relative path.** The three tab-bar context menus
  copied `filePath`, which the tab stores keep relative to the tab's filesystem
  root, so the clipboard held `src/foo.ts` — resolving against whatever
  directory the consumer happened to be in. The same bare value was handed to
  the file-context Smart Prompts. Every Copy Path now routes through one helper
  that joins the root the tab already carries and shortens `$HOME` to `~`. Two
  file-backed tab shapes that never offered the item at all — the HTML preview
  and a `file://` plugin panel — now do.

- **"Open in Browser" on a `file://` plugin panel did nothing.** It went through
  the URL allowlist, which exists because terminal output is untrusted and
  permits only http/https/mailto, so the menu item silently logged "Blocked URL
  with disallowed scheme". A path the app is already rendering is not untrusted
  input and now takes its own route to the OS default application.

- **A workspace id that names no row no longer strands the terminals under it.**
  `setActiveWorkspace` wrote any id it was given, and a dangling one failed
  later in two places that named neither the call nor the repo: the sidebar
  rendered no tab row for the active workspace, leaving terminals alive with
  nothing to click, and the next terminal added to that workspace spawned in
  `$HOME` instead of the repo. The store now refuses an unknown id and keeps the
  previous pointer, which at least names a row that exists.

- **A skewed value in `repositories.json` no longer takes the app down on
  start.** The load-time repair replaced only `null` and `undefined`, so a
  `worktreePath` holding an object — written by a WebView still running the
  module from before `get_worktree_paths` changed shape — round-tripped through
  every later load and reached `joinPath`, which called `.replace` on it. Path
  and branch fields are now type-checked: a corrupt one degrades to "no separate
  checkout" and the next refresh writes the real value back.

- **A dictation longer than 30 seconds no longer loses the tail of every
  whisper window.** The final whole-recording pass ran with the flags that suit
  a single streaming window (`single_segment`, `no_timestamps`). Above one 30 s
  window those flags make whisper advance a full window on every step regardless
  of how much the decoder actually reached, so an early end-of-text token or the
  per-window token limit dropped the rest of that window for good — a 128 s
  dictation came back shorter than the partials shown while speaking. The flags
  are now chosen by audio length: a recording that fits one window keeps them,
  and the hallucination suppression they were added for with it. The no-speech
  gate also filters per segment instead of discarding the whole transcript on
  its worst one, so an ordinary pause mid-dictation no longer empties it.

- **Content search no longer grows the app until it is measured in tens of
  gigabytes.** Every repo switched to since 1.7.5 built a BM25 index that nothing
  ever released, so a working day across a few dozen repos left the backend
  holding one index per repo — 40.7 GB across seven, one of them 1.9 GB on its
  own. The resident set is now bounded by `index_memory_budget_mb` (1 GB by
  default) and the least recently used indices are dropped when it is exceeded.
  Never the repo that just built, never one still building, and never the only
  one left even if it exceeds the budget on its own — dropping that would
  silently remove content search from a real repo.

- **Editing one file no longer re-reads the whole repo.** A change to indexable
  content rebuilt the entire corpus, so a one-line edit in a 14,000-file repo
  paid for 14,000 file reads and a complete re-embedding. Only the files whose
  mtime or size moved are now re-read and re-embedded, and deleted files release
  their slot for reuse. A change set past a quarter of the corpus still rebuilds
  outright: the average document length BM25 normalises against is refitted only
  by a full build.

- **An AI agent run now survives a reload taken in the middle of it.** The saved
  conversation held the prose and nothing else, so coming back mid-iteration lost
  the tool cards, the loop state and the iteration counter — the reply was there,
  the work that produced it was not. The run is now written on every step of the
  loop, not only when a turn ends, and comes back as it was. Conversations saved
  by an older build load unchanged and are upgraded in place on the first read.
  Tool output kept in that log is redacted and capped exactly like the tool
  results already stored on messages.

- **Opening a very large file no longer freezes the app.** A 19 MB, 720k-line
  JSON put every line in the DOM and blocked the main thread for 12 s: the
  document was installed by dispatching a whole-document replacement into a view
  whose host is hidden behind the loading placeholder, which defeats CodeMirror's
  viewport calculation. It is installed as initial state now. Above the
  large-file threshold the editor opens as plain text with no highlighting and
  no gutter markers — the guard used to read the *previous* file's size, so a
  23 MB JSON got full highlighting and 409k gutter markers.

- **A terminal no longer opens as a small black box after a page reload.** Every
  terminal mounts before layout runs, so the first measurement lands on a 0×0
  pane and was simply discarded, leaving the canvas at mount-time geometry until
  a window resize happened to re-measure. A resize also cleared the row map
  before the PTY had answered, painting one blank frame per geometry change; the
  old frame now stays until the new one arrives.

- **Terminal output could be reverted by a frame arriving out of order.** Grid
  frames carried no order and were published after their lock was released, so
  two could land reversed — and because a delta's damage is consumed when it is
  cut, painting the loser reverted rows for good. Frames are now stamped inside
  the producing critical section.

- **Scrolling worked in the desktop app and did nothing in a browser.** The
  pending scroll target was only ever created by a desktop-only command, so a
  session no desktop terminal had rendered stored the target nowhere and still
  answered `{"ok":true}` — and closing the desktop terminal disabled scrolling
  for an already attached browser.

- **A hung `gh` could stop the window from ever appearing.** Boot ran
  `gh auth token` synchronously, twice, with no timeout. It now reads only the
  environment token before the window and resolves the keyring/`gh` chain on a
  deferred thread with a deadline. The AI scheduler no longer spawns its tick
  loop at boot with zero jobs, and the knowledge flush skips its dispatch when
  nothing is dirty.

- **The relay toggle works without a restart.** The client was spawned at boot
  only when the setting was already on, so there was nothing to receive a later
  "turn on" — and nothing ever sent on the shutdown channel either. It is
  supervised now, in both directions, and the backoff ladder comes back down.

- **A chatty SSH tunnel no longer deadlocks at "Connected".** stderr was piped
  but only drained after the process exited, so a full pipe buffer blocked the
  child forever and nothing flowed. It is drained while the process runs.

- **Unknown API paths return 404 instead of the app's HTML.** The server also
  serves the frontend, so every missing route answered `index.html` with a 200:
  clients read success, failed to parse HTML as a result, and reported a
  malformed response — which is how nineteen missing routes stayed hidden.

- **Network calls that could hang forever are bounded.** The shared HTTP client
  was built with no timeout at all, so a dropped VPN left the GitHub poller
  waiting on a socket that never answers; `Stop` can also preempt an in-flight
  poll now. Every network git subcommand reachable over HTTP takes the same
  fetch timeout the direct callers use, and so do PR/conflict fetches and
  worktree setup scripts. Calls into the mdkb daemon take a deadline and no
  longer hold the client lock across the round trip, which used to wedge every
  other caller in the process with them.

- **A file named `UUID.md` no longer marks a repository as conflicted.** The
  conflict check searched the whole porcelain output for `UU`, `AA` or `DD`
  without knowing which columns it was looking at; it reads the status field
  now.

- **A stale `index.lock` is adjudicated by owner instead of by age.** In a
  linked worktree `.git` is a file, so the sweep's `metadata` call failed and it
  returned early — silently, in exactly the place TUIC does most of its work.
  The pointer is followed now, `lsof` is asked who holds the lock before it is
  reclaimed, and the four possible answers (held, unowned, probe unavailable,
  probe timed out) are distinguished rather than collapsed into one `None`. A
  leftover lock in a submodule gitdir — 0 bytes, 11 days old here — is now
  named in the error instead of failing opaquely.

- **Asking the log viewer for errors no longer comes back empty.** It sliced the
  ring buffer to the newest N entries and filtered *after*, so a level filter
  found nothing whenever the newest N were a different level — which is the
  normal case, and the one query you reach for when something breaks.

- **Five UI preferences were silently discarded on the way to disk.** The
  frontend sent the outline, references, AI triage, AI chat and file-browser
  view settings; the backing struct declared none of them, so serde dropped all
  five without an error and they could never be given back. Three of those
  panels were also missing from the persistence functions entirely.

- **A plugin re-registering no longer leaks its watchers.** A WebView reload
  re-runs registration for every loaded plugin, and only the new capability set
  was inserted — so each reload stranded another copy of every plugin's
  filesystem watchers, accumulating for the life of the app. The plans plugin
  also rescans when the active repository changes, instead of keeping the
  previous repo's plans open forever.

- **Cross-kind tab drag reorder works.** The two store functions that maintain
  the cross-kind order list had no production caller, so the list was always
  empty and the reorder silently degenerated to insertion order.

- **A panic in a terminal's reader thread no longer leaves its timers running**,
  and the resize grace no longer re-arms on every chunk from a full-screen
  agent. Agent polling timers stop restarting on every tab open or close, which
  had prevented the 30 s fallback poll from ever firing during tab churn —
  precisely when session state changes most.

- **Dictation and audio no longer panic on an unusual device.** A 0-channel and
  a 0 Hz device each aborted the audio thread; two unbounded buffers are
  bounded; a poisoned limiter no longer stays poisoned. A single terminal cell
  can no longer absorb combining marks without limit (backported upstream
  Alacritty fix).

- **The same API error notifies every time, not once per session.** The dedup
  was re-armed on a parser event that nothing could ever construct, so the
  branch was unreachable.

- **A quiet AI conversation notices when the client disconnects.** The bridge
  waited on the next event to fail to send, so a close on an idle conversation
  went unseen.

- **MCP `initialize` echoes the protocol version the client offered** instead of
  answering a fixed one, and declares the `tools.listChanged` capability it
  already honours. OAuth authorization flows run concurrently — a single permit
  wrapped the whole browser round trip, so a second Authorize click blocked for
  the full five-minute timeout with no browser, no dialog and no error.

- **Cross-repo search stopped promising a retry nothing would honour.** Under
  the default indexing strategy an unvisited repo is queued for nothing, so
  "N still indexing, retry shortly" was false and retrying changed nothing.

- **The Codex dashboard refreshes.** It fetched once on mount with no interval
  and no cleanup, so the numbers froze until the tab was remounted, and a stale
  error never cleared.

- **The sidebar no longer contracts when the quick switcher is armed.** Holding
  the shortcut swaps the actions box for the hint, and the box it replaced was
  the only thing holding a branch row at its height.

- **A hidden terminal's frame acknowledgement has a wider margin** (300 ms
  against a 500 ms deadline), because that timer runs on the WebView main
  thread while the deadline is measured on the backend's clock.

- **Performance:** one `ps` fork per stats refresh instead of one per session,
  and no session lock held across the walk; one porcelain read per save instead
  of two; AI-watcher classification moved off the tokio worker with the config
  persisted outside the lock; the agent-injection Enter gap handed to a thread
  instead of blocking a tokio worker at three remaining call sites; link
  detection rect-tested before it runs and URL rows batched.

### Changed

- Remove answer background tints from the terminal grid, Answers view, AI Chat and terminal Chat cards. Keep green left rules and spacing; use the darker success green for Paper answer rules; user-question styling is unchanged (#1896-f355).
- Tasks loads complete lists of at most 1,000 items for Rust-backed all-field queries; unknown or larger lists keep server controls (#1851-7ade).
- Discover GitHub Projects v2 in Tasks Board with visible read:project scope errors (#1846-55d7).

- Tasks offers only provider-supported sort, group and filter fields, and restores the last valid selection after a rejection.

- Store uploads in TUIC-owned session directories, grant supported agents access at launch, and remove files at session end without touching repositories (#1833-aa60).
- Run saved command moves from `Cmd+R` to `Cmd+Shift+R`. `Cmd+R` now reloads the active web/preview tab (new `reload-tab` action). `edit-command` has no default shortcut because `Cmd+Alt+R` belongs to answers-only; an existing `keybindings.json` override keeps working (#1871-4cfd).

- Upgrade Mermaid to 12.1.0: diagrams use its new layout and appearance defaults while retaining the renderer's dark theme and strict security setting (#1590-7c6b).
- Require macOS 12 Monterey or later for the desktop bundle, with Safari 17.4 or later for Mermaid diagrams (#1590-7c6b).
- **Remote upload credentials** — `POST /remote/update` and `/fs/upload-copy` accept only the `tui-session` cookie; a `?token=` query answers 401 and the update client no longer puts the token in the URL. Older desktops cannot update a daemon of this release. QR pairing and WebSocket authentication are unchanged.
- Make Compose the default input in terminal Chat: it opens focused and docked, stays open after send or queue, and preserves each tab's CLI Compose state and unsent draft when switching views (#1599-db8a).
- Space automatic sidebar refresh starts at least five seconds apart per repository, retaining one trailing update during event bursts; explicit repository additions, checkouts and merge cleanup bypass the wait.
- Resolve browser HTML and Markdown images through open repositories; show a clear placeholder for external images.
- Show the existing ACP refusal text once in a plain-text AI Chat card.
- Integrate workflow approval, plan dispatch and public story controls; public plan API starts share the daemon executor. Canonical workflow test fixtures preserve Windows ownership.

- Dispatch bounded plan story waves, wait for explicit dependency integration, and require current deterministic final checks before completion.

- Run pre-approval workflow checks and record independent reviewer approval; retain implementer role restrictions after exit. Execute deterministic story Gate outcomes.

- Execute pinned serial workflow Agent/Judge/Loop/Pause/Notify/Join nodes in the owning daemon with durable reports and effects; refuse unsupported node publication. Manual pause time no longer consumes active run duration. Public graph start controls remain in development.
- Start published story workflows from Plans and Stories; inspect pinned graph positions, decision evidence and full paged events. Add explicit graph resume, pause/cancel controls and the generated `workflow_run` MCP surface. Plan start remains visibly unavailable pending dispatch.

- Execute pinned serial workflow Agent/Judge/Loop/Pause/Notify/Join nodes in the owning daemon with durable reports and effects; refuse unsupported node publication. Manual pause time no longer consumes active run duration. Full plan dispatch remains in development.
- **AI Chat steering** — Text sent during a running turn joins the current query when ego advertises ACP steering, on desktop and mobile. Attachments and unsupported or rejected steering retain the queue. Delayed steering responses preserve submission order with later text and attachments.
- Add recorded incident causes and manual next-step suggestions to Plans and Stories run history.
- Add persisted ego profile, workspace and executable options for individual AI Chat conversations, including HTTP creation and reopen.
- Audit MCP inbox reads with caller, owner and message ids without logging mail bodies.
- Let MCP agents page retained terminal output without rerunning commands. Responses explain the next page, raw byte offsets work locally and remotely, and tiny raw pages cannot reconstruct masked secrets.
- Bound repository-selected ego profiles by the machine profile over ACP and show ego's clamp warnings in AI Chat.
- Add caller-bound MCP worktree declarations for agents using `git -C`, with same-repository validation and placement restored after restart.

- Place only the same-repository MCP caller in its new worktree when no separate session is requested; preserve sibling tabs and inactive selection.
- Separate active and idle ungrouped repositories in the rich sidebar and show working-agent counts.
- Keep rich sidebar navigation dense at iPad width and fold returned subagent history.
- Extend intent only for working rich sidebar agents; keep idle rows on one line and full intent in tooltips.
- Fold old idle sessions in the rich sidebar without changing session order.
- Hide zero PR and worktree counts in rich sidebar repository metadata.

- **Workflow daemon foundation** — Recover runs only after acquiring database ownership, retain durable root positions and story reservations, require explicit graph resume, and pause idle runs at their duration deadline. Executable Agent delivery remains disabled pending later slices.

- **Workflow graph foundation** — Durable serial graph positions, bounded predecessor history, decision provenance and repair counters now replay from pinned definitions. Executable validation requires final checks and explicit pause targets. This slice does not enable autonomous scheduling; older pre-contract runs remain inspectable and cancellable.
- Fix command boundaries, prompt ticks and answers-only prompt association drifting after scrollback eviction.

- **Safer worktree removal and consistent warm status** — Removal without force now keeps dirty worktrees and refuses in-progress Git operations. Branch deletion checks that the branch tip has not changed since inspection. Desktop IPC, HTTP, and MCP creation all report pending build-input warming; removal stops queued warming from recreating a deleted directory.
- **Settings navigation grouped by task** — Pages now sit under **Application**, **Workspace**, **AI**, **Integrations** and **Repositories**. **Services & MCP** is split into **MCP**, **Remote Access** and **Remote Machines**. Terminal fields from General and Appearance move to a new **Terminal** page; the ego executable and the provider list join on **AI Chat**, which replaces **AI Providers**; the shortcut editor is also a **Keyboard Shortcuts** page; **Dictation** is now **Voice**. Saved settings are unchanged.
- **Agent list on the `+` buttons** — Right-click or long press on the tab bar `+`, and a long press on a sidebar branch `+`, list the enabled agents and open a tab running the chosen one. Right-click on a sidebar branch `+` still opens the branch menu. Before, the sidebar `+` had no long press, and right-click on the tab bar `+` opened New Tab / Split, which stay on `Cmd+T`, `Cmd+\`, the terminal context menu and the Command Palette.
- **Sub-agent rows in the sidebar show an icon** — A nested sidebar row of an agent spawned by another one shows a small agent icon instead of `↳ <parent>`, which took up to 40% of the row. The parent's name is in the icon's tooltip.
- **Voices download straight from Kyutai** — Speaker embeddings now come from Kyutai's ungated `pocket-tts-without-voice-cloning` repository, pinned to one commit, instead of a copy on a TUICommander release. The files are byte-identical; nothing has to be re-hosted to offer another language.
- **Spoken replies in five more languages** — English, French, German, Portuguese and Spanish join Italian, each with the voice Kyutai lists as native to it. Every file is pinned to one upstream commit and a sha256, like Italian. French ships only as the larger 24-layer model (about 390 MB).
- **Progress by terminal** — Opens on the active PTY, lets you switch between PTYs in the same repository, and retains an **All repo** view. Older entries remain visible there without a guessed terminal assignment.
- **Bundled themes reviewed** — Commander, Darksun, Minimal Kiwi, Monokai, Tokyo Night, Solarized Dark, Ink and Paper separate the main area, sidebar, hover and selection more clearly and draw visible borders. Commander's chrome matches its terminal background and its accent is brighter; Minimal Kiwi's success green no longer equals its accent; Paper has readable terminal yellow and cyan. "Clean" is renamed **Ink** and "VS Code Light" **Paper** (theme keys unchanged, so saved settings keep working). VS Code Dark now follows VS Code's current default, Dark 2026 (darker, cooler greys), instead of the old Dark+ palette. Commander is now the default and the fallback for an unknown theme. The toolbar wordmark, sidebar tab selection and repository name colors follow the theme, so they stay readable on Paper.


- **One MCP tool family, not two.** The 13 `ai_terminal_*` tools and the
  `ai_terminal_mcp_enabled` flag are gone. They overlapped `session`/`repo`/
  `agent` without being equivalent, so a model paid for both catalogues on every
  turn and had to guess which to call, and six of them needed a filesystem
  sandbox only the embedded agent loop creates — they refused every external
  caller before dispatch. External clients drive terminals through `session`
  (`action=submit|input|output|status|wait`). **Secret redaction moved with
  them**: `session action=output` now redacts, which it never did, so every MCP
  client — Claude Code included — gains a protection instead of losing one. The
  mandatory native write confirmation was dropped on purpose: no remote client
  can answer a blocking OS dialog, and `ui action=confirm` is the gate that any
  client can answer.

- **TUICommander's `/mcp` now answers the 2026-07-28 stateless lifecycle**
  (`server/discover`, SEP-2549) beside the legacy `initialize`. A client that
  pins the modern revision and has no fallback used to get `-32601` and reach
  zero TUIC tools. Stateless callers send their identity in `_meta` on every
  request, which is what keeps tool collapsing working without a handshake.

- **Usage dashboards now use provider-owned APIs.** Codex usage comes through
  the documented local App Server instead of reading OAuth credentials and
  calling private ChatGPT endpoints. Grok gains a native usage ticker and
  dashboard backed by its `_x.ai/billing` ACP extension. Gemini remains
  terminal-detection only because its CLI exposes no stable account quota API;
  missing provider data is never presented as zero usage.

- **Sidebar worktree warnings now explain themselves.** Hovering or keyboard-focusing
  a `Dirty` or `Unknown` lifecycle badge shows what the state means, what it does
  to removal safety, and the underlying inspection error when one is available.

- **Project Progress is one journal, one database and a dialog.** The feature
  shipped in 1.7.7 asked agents to classify outcomes into five kinds, kept a
  SQLite store inside every project, and spread the result over a sidebar panel
  with five views. Across 39 repositories it recorded nothing. It now records
  two things an agent can report — `done` and `blocked` — plus the `intent:`
  marker TUICommander already parses and used to discard, so a three-hour
  session that never called the tool still answers "where did it get to?".
  History lives in a single append-only database in the configuration
  directory, so a deleted workspace or a temporary clone cannot take it away,
  and the reporting duty is stated in the connection instructions instead of
  being left to a tool description nobody reads. The panel is now a dialog
  showing one project's list newest-first, with a line marking where the last
  visit ended that stays put while you read. Collection has an off switch,
  globally and per agent.


- **Workspace creation now has one mechanism: linked Git worktrees.** The
  experimental whole-repository copy-on-write workspace path, its adopt,
  publish, recovery, and lifecycle projections, and the `mode`/`dirty` fields
  on Tauri, HTTP, and MCP creation requests have been removed. Linked
  worktrees still arrive warm: Git-ignored directories are copied with the
  existing copy-on-write primitive when the filesystem supports it. Parent
  tracked changes are deliberately not inherited.

- **Project Progress can now export a safe, versionable `progress.md`.** The
  project panel previews one deterministic backend snapshot and writes it only
  while both the database snapshot and existing-file content still match.
  Exports target the owning project root, optionally include bounded provenance,
  refuse symlinks/directories, and use atomic replacement without changing
  Progress state or Git.

- **Claude and Codex status signals are launch-scoped and on by default.** TUIC adds a private Claude settings file or Codex notify adapter only to processes launched inside TUIC. Explicit CLI overrides win, Codex still calls the user's existing notify command, and each agent has an independent off switch. Global hook installation remains explicit for agents without a launch-scoped route.

- **Plan Tracker and Stories Ticker are now external plugins.** The former
  compiled built-ins are installed once as ordinary plugin packages during the
  upgrade, preserving existing behavior while making both independently
  uninstallable and updateable from the plugin catalog. Plan file opening now
  uses a capability-gated background-tab host API instead of importing app
  stores directly.


- **The MCP session and peer payloads stopped restating themselves.**
  `session action=list` drops `child_pid` and `foreground_pgid` — no action
  accepts a raw pid — and adds `tuic_session`; `background_work` and `standby`
  appear only when true. `list_peers` drops the per-entry `registered_at` and
  `mail_wake` and the top-level `count`, and adds `alias` and `session_id` for a
  peer that owns a live terminal. `agent action=send` drops `ok`, `accepted`,
  `buffered_in_inbox` and `recipient_has_terminal`, leaving `delivered` and
  `delivery_path` as the whole verdict; `spawn` drops `peer_registered`,
  `communication_ready` and `send_to`, which restated `parent_session_id`.

- **`is_caller` marks the tab the caller runs in, not the one it is bound to.**
  It compares the caller's identity against the PTY that identity owns, so an
  orchestrator no longer risks closing itself.

### Removed

- Remove the Aider agent harness, including launch profiles, detection, screen adapters and mobile commands. Existing settings remain readable (#1849-0c19).

- Remove the duplicate AI Chat control-bar + button; New chat tab still starts a conversation (#1755-7709).
- GitHub token chain no longer reads the `gh` CLI login (`gh auth token`, `gh-token` crate); use OAuth login or `GH_TOKEN`/`GITHUB_TOKEN`. TUIC spawns no `gh` process (#1714-1c1d).


- Removed the `/agents/map` subagent map page and its `/agents/map/data` and `/agents/map/prompt` routes. The Progress dialog's Flow view replaces them.
- Removed the Deep Black and Delicate One bundled themes: near-duplicates of Ink and of the neutral greys. An existing install keeps the files it already has in its themes folder.
- Retired the external Voice plugin that read terminal text through Web Speech synthesis. Native Kokoro voice conversation is planned separately in Dictation.


- **The `progress.md` export, and eight of the nine `repo progress_*` actions.**
  Export, status, pause, resume, clear, correct, acknowledge and read-cursor
  control are gone; `progress_list` remains. Existing per-project
  `.tuic/progress.sqlite3` databases are not migrated — the old history was
  effectively empty, and nothing reads those files any more. Delete them at
  leisure.

### Security

- **TLS stack patched for RUSTSEC-2026-0285.** `rustls` moves to 0.23.45,
  which no longer accepts TLS 1.3 handshake messages across encryption level
  boundaries; `rustls-webpki` and `aws-lc-sys` follow. Remote access, the
  relay and SSH tunnel HTTPS calls all sit on this stack.

## [1.7.6] - 2026-09-02

### Added

- **The toast about a tab parked in the wrong repo can now register that repo
  for you.** It already named the directory nothing claimed; finding it in the
  sidebar and adding it by hand was still your job. The toast now carries a
  *Register* button that does it, and the parked tab moves home on its own.
  Registration still only ever happens from your click — nothing registers a
  repository behind your back, because doing so would move the repo you are
  looking at.

### Fixed

- **Two windows on the same repository list now agree.** The desktop app, a
  browser tab and the phone app all talk to one backend, but a save told the
  others nothing: each kept working from the list it last read, so a rename in
  one window could be silently undone by the next save from another. A save that
  changes something is now announced, and the other clients take in what changed
  without losing whatever you were in the middle of doing. The repo *you* are
  looking at never moves, and nothing with an open tab is taken from under you —
  neither a whole repository nor a single branch someone deleted elsewhere, and
  what is kept stays visible in the sidebar rather than surviving in name only.

- **Repository settings could stop saving entirely, and only a log line said so.**
  A repo under active work changes its diff counts every few seconds, and every
  window recomputes them for itself, so two windows legitimately held two
  different — equally correct — numbers at the same instant. The save protocol
  treated any such difference as a competing edit and rejected the whole batch:
  29 consecutive saves failed on one repo's line count, and unrelated changes,
  including registering a new repository, were wedged behind it. Counts, merge
  state and last-used-tab no longer take part in that check. Renames, ordering
  and grouping stay fully protected.
- **A tab parked in the wrong repo now says which repo is missing.** An agent
  started through MCP runs in its parent's directory, so its tab can belong to a
  repository TUICommander does not know about. The tab was filed under whichever
  repo happened to be on screen, with nothing to explain it. It now names the
  directory to register, in the log and in a toast — register it and the tab
  moves home on its own.

- A `cd` no longer moves a terminal tab to another repo. The tab stays in the repo
  it was opened in; only a tab still parked with no owner is settled by a `cd`.
  Re-homing an owned tab left the sidebar on one repo while the pane drew a
  terminal from another, with the tab itself missing from the strip.
- Closed the second half of the same regression: the OSC 7 worktree coordinator
  re-homed an owned tab across repos as well, and switched the sidebar to the
  other repo when that tab was active. It now only follows a cwd *inside* the
  owning repo, so a worktree switch still moves the tab and a cross-repo `cd`
  does not.
- **An agent that describes a menu no longer reports itself as waiting** — the
  footer row an interactive menu draws was treated as proof that a menu is open,
  wherever it appeared. An agent that read another session's screen and pasted it
  into its own answer therefore raised the attention mark on its own tab, marked
  confident, which nothing retracts: the tab claimed the agent was blocked on the
  user for the rest of the turn while it was working. The row is now recognised
  only where a menu actually draws it — at the left edge of the screen — because
  everything an agent streams is indented inside its own frame. Real menus are
  unaffected.
- **A toast now says which repo it came from, and clicking it takes the whole
  window there** — an agent's toast arrives while you are looking at another
  repo, and the name of the speaker was nowhere on it. It now carries the repo
  as a badge next to the title, read from the caller's own working directory and
  falling back to the repo owning the terminal that spoke. Clicking it used to
  change only the active terminal: the pane drew a tab from a repo the sidebar
  was not showing, and the tab strip had no entry for it. The click now moves
  the sidebar repo, the branch, the pane group and the focus together.
- **Per-repository settings survive a restart** — every per-repo override was
  dropped the moment it was saved. The store sent its own camelCase field names
  to a Rust struct spelled in snake_case whose every field carries a serde
  default, so an unrecognised key was not an error: it was discarded, and the
  field read back as "the user set nothing". Only `path` and `color` — the two
  names that spell the same in both conventions — ever reached disk. A base
  branch, a setup script or a worktree toggle set for one repository therefore
  worked for the rest of the session and was gone at the next launch. Names are
  translated at the boundary now, in both directions, so what you set is what
  loads. Existing files are read unchanged.
- **A worktree an agent creates no longer stops you to ask about it** — the
  "Switch to new worktree?" confirmation was a blocking modal with a ten-second
  auto-cancel, and it is raised by exactly the case that cannot answer it: the
  dialog only ever comes from a backend-initiated creation (the MCP
  `repo worktree_create` tool or the HTTP route), never from the in-app "+"
  button. An orchestrator creating a worktree every few minutes therefore took
  the screen every few minutes to ask a question nobody was there to answer. The
  offer is a toast now, with a **Switch** button, and it stays in the bell after
  the toast fades, so an unattended run leaves the offers waiting for you instead
  of throwing them away. Whether your current tab follows is decided when you
  click, not when the worktree appeared — a running agent still stays on its own
  branch and CWD while the worktree opens in its own terminal. Raised by
  [@mmullane001](https://github.com/mmullane001) in
  [#120](https://github.com/sstraus/tuicommander/pull/120), which proposed a
  setting to turn the dialog off.
- **A fresh clone no longer fails its own test suite on git 2.34** — `shootout_commit_log`
  compares the gix commit log against the git CLI byte for byte, and `%aI` spells a
  zero UTC offset as `+00:00` on git 2.34 (what Ubuntu 22.04 ships) and as `Z` on
  newer git. The reference side of the comparison therefore changed shape with the
  git binary on the machine, and the test failed on a clean checkout even though
  both backends agreed on every hash, parent, ref and subject. The comparison now
  reads the two spellings of UTC as the one instant they both mean. Nothing about
  the app changes: the commit log is served by gix, which already emits `Z` on
  every git version. Reported and diagnosed by
  [@smuchow1962](https://github.com/smuchow1962) in
  [#117](https://github.com/sstraus/tuicommander/pull/117).

## [1.7.5] - 2026-08-27

### Fixed

- **A confirmation an agent asks for reaches every client, not just the desktop** — `ui action=confirm` opened a native operating-system dialog on the machine running TUICommander. Anyone away from that machine could not answer it, and the agent blocked until someone walked back to the keyboard. The request is now broadcast to the desktop window, every browser tab and the mobile app at once, and carries a push notification so a closed phone app still surfaces it. The first answer wins and dismisses the dialog everywhere else. Escape, the overlay and Enter all answer *cancel*, because the question is asked before something destructive. Unanswered after five minutes it returns a refusal that says it timed out, so a silence can never be read as approval.
- **A shell sitting at a prompt inside `sudo su` no longer reads as working** — An interactive subshell is a single command that never ends, as far as the outer shell's integration is concerned: the inner shell has none of its own and never reports the command finished. A tab parked at an idle root prompt stayed marked working — observed for 33 minutes. A plain shell that has been quiet for three seconds now has its running processes checked, and if all of them are shells or `sudo`/`su`, the tab goes idle. Real work under the wrapper — a `sudo dd` copying a disk in silence — still counts as working, and the first byte of output marks the tab busy again.
- **A link followed by a comma opens** — `see http://192.168.0.165:5000, then reload` was detected as a URL with the comma attached, which is a legal URL character but not part of this address. The result failed to parse and the click did nothing at all. Trailing sentence punctuation is now dropped, while a closing parenthesis the address itself opened is kept, so a Wikipedia link survives intact. What is underlined is exactly what opens.
- **The status badge is no longer repeated as a task underneath itself** — A row reading "Working" above a second line reading "Working" spent a line of a small screen saying nothing twice. An agent's spinner word is dropped when it merely restates the badge next to it, on the mobile session list and the Activity dashboard alike. A real task, such as "Waiting for background terminal", is untouched, and the progress bar is unaffected.

- **Installing the MCP bridge no longer rewrites the rest of your editor settings** ([#115](https://github.com/sstraus/tuicommander/issues/115)) — Zed, VS Code and opencode all keep their configuration in JSON with comments and trailing commas, which the strict parser rejected. A rejected file used to be treated as an empty one, and a 400-line Zed `settings.json` came back holding nothing but our single entry. JSON configs are no longer serialized back at all: the document is parsed into a syntax tree, exactly one member is replaced, and everything outside it is returned byte-for-byte — comments, key order and indentation included. The edit is re-read and checked before it reaches disk, the original is kept once under `mcp-backups/` the first time we touch a file, and an edit that changes nothing skips the write so an editor watching the file is not made to reload. A file that no dialect can parse is still left exactly as it was. Zed, Amp and Gemini go further and are no longer written at launch at all: their MCP list lives in the same file as every other preference, so the first install waits for the button in Settings → Agents. Settings → Agents also gained **Remove all MCP integrations**, which lists every client holding a bridge entry and clears them — uninstalling TUICommander used to leave each one reporting a missing MCP server.
- **Browser session discovery accepts a legitimate no-match result** — The HTTP transport treated a decoded JSON `null` exactly like a response with no body, so `/agent/discover-session` logged an error on every browser/PWA poll whenever there was no session to discover. A literal `null` now stays aligned with the desktop command's `Option` result, while a zero-length body, malformed JSON, and non-success status still fail with the command identified.
- **Browser and PWA AI chats keep their history** — Conversation autosave, close-time persistence, reload initialization, history listing and opening, and deletion now use the shared IPC/HTTP transport instead of returning early outside Tauri. Browser clients therefore use the existing conversation routes with the same payloads as desktop, while stale asynchronous loads still cannot overwrite a newer local turn.
- **Repository changes no longer disappear silently across windows** — Repository persistence now sends ID-keyed `mutationVersion: 1` deltas that are applied to the latest document under the cross-process lock. Non-overlapping changes compose, same-record conflicts are deterministic and visible, and queued local mutations are not dropped while another save is in flight.
- **Content-search highlights use JavaScript's UTF-16 coordinates** — Rust converts matcher byte ranges to zero-based, end-exclusive UTF-16 code-unit offsets before returning them, so highlights after accented characters, em dashes, and emoji select the intended text while ASCII ranges remain unchanged.
- **Smart Prompt Auto-execute now controls drawer execution** — User-created prompts honor the setting when they are run from the drawer, inserting editable text without submitting when disabled and using the shared agent-aware `sendCommand()` path for exactly-once submission when enabled.
- **The browser Command Palette is usable from its toolbar button** — Browser mode now mounts a focused palette with a fail-closed action allowlist, HTTP filename/content search, empty-state handling, and search IDs that reject batches belonging to another window; desktop actions and shortcuts remain unchanged.
- **The terminal stops inventing an empty command block at every prompt** — Two places listened for the same shell-integration marker on desktop, and the code they both call is not repeatable: the second delivery closed the block the first had just opened and filed it as a finished command with no command line, no output and no exit code. Roughly half of the block list that drives block folding and the scrollbar marks was these phantoms, and the 500-block limit therefore discarded real history twice as fast. Only the renderer listens now, and it subscribes before it waits for its fonts rather than after — that wait was the window the first prompt of a session fell into, and it used to be the removed listener that caught it.
- **One panel's search results no longer land in another panel's list** — Content search results are broadcast to whoever is listening, with nothing to say which search they belong to. Streaming results into the file browser while the command palette started its own search appended the palette's matches to the file browser's list and stopped its spinner on the palette's last batch. Every search now carries an identifier that its results and its errors echo, and a panel accepts only its own. A search that is cut short because another panel started one still reports that it finished, under its own identifier, keeping whatever it found before it was superseded — otherwise the panel that asked first would wait for an answer that only the other panel can hear.
- **Opening a conversation from the history no longer blanks it** — The chat panel asked the backend for the conversation's live state whenever the conversation changed, and that state has no producer: the answer was always empty, and applying it erased the messages that had just been read from disk. The request is gone until something produces that state.
- **An improvement scan publishes its proposals once** — The scan wrote the same five proposals into the same place twice per run, once from the command's answer and once from the notification that carries it to every window. Only the notification writes now.
- **Web clients stop losing events while a panel opens** — A browser or PWA client subscribes to the event types it is listening for, and mounting a panel adds a type. Widening that subscription meant reconnecting, and the replacement stream subscribed only after the old one was gone: anything published in between reached neither, and nothing replays it, so a repository could stay stale until the next unrelated change. The subscription is now widened on the open connection. A detached panel that fails to receive its first snapshot is retried instead of being recorded as up to date, and the interface preferences, pane layout and activity list are written out on exit rather than dying with the half-second timer that was still waiting to save them.
- **Panels refresh for a tracked `build/` or `out/` directory** — Those two names were treated as build output wherever they appeared in a path, so an edit to a directory of tracked release scripts, or to a package named `build/` in a monorepo, was classified as noise and refreshed nothing. Only `.gitignore` decides now, and it is consulted for parent directories too, so generated ones stay excluded. Two ignore rules were also read wrongly: a root `.gitignore` now correctly overrides `.git/info/exclude` for the same path, as git does, and editing `.git/info/exclude` takes effect without a restart instead of leaving the rules cached for the lifetime of the watcher.
- **Plugin output watchers see every line, and no invented ones** — The raw output event carried to the interface was rate-limited by discarding the chunks that arrived inside its window. That is corruption rather than loss: the interface reassembled lines across chunks, so a discarded chunk joined the tail of one chunk to the head of a later one and reported a line that was never on the wire. Rare-line detectors both missed real lines and matched fabricated ones. Line assembly and matching now happen once, in Rust, on the PTY reader thread — the interface no longer reassembles anything. Rust ships the matched lines in ordered batches of at most one per 100 ms, and drops none of them: a batch that fills up is sent early, the frame ticker drains the tail when the terminal goes quiet, and session teardown drains what is left. Each frontend holds its own watcher set, so a desktop window and a browser tab no longer overwrite each other, and browser and PWA clients receive watcher matches for the first time. A pattern the Rust engine cannot express — lookaround, backreferences — keeps matching in the interface as before, and Rust then ships every line for as long as one is registered. A line longer than 256 KB with no newline in sight is dropped whole rather than truncated, because the retained tail of such a line is itself a line that was never on the wire, and a command that exits without a final newline still delivers its last line. Each interface re-sends its set every 30 seconds: nothing tells the backend that a browser tab was closed, so that heartbeat is what distinguishes a live set from an abandoned one and what restores a set that was dropped to make room. Delivery of the batches is live, like every other event of this kind — output produced before a terminal is on screen reaches no watcher.
- **A talkative MCP server no longer grows TUICommander's memory** — The thread that reads an upstream MCP server's output accepted every line it wrote into a queue with no limit, and nothing reads that queue between calls. A server that reports progress or logs while idle could therefore hold as much memory as it cared to produce. A server that never ended a line grew a single string until the process died. The queue is bounded now — by line count, by total size, and by the length of any one line — and past the bound it discards the oldest message rather than pausing the server, which is what a message nobody is waiting for is worth. A call also waits on one deadline for the whole exchange instead of giving up after a fixed number of intervening messages, so a server that talks while it works no longer loses an answer it gave correctly, and no amount of chatter can keep a call from ending. That deadline now starts before the request is sent rather than after, and covers the sending: a server that stops reading its input used to leave a large request stuck half-written, with no timeout yet in existence and the server unusable until TUICommander was restarted.
- **Resuming an older session no longer erases what it knew** — Only the 40 most recently used sessions are loaded at startup, so a session resumed from further back had no record in memory. The first command run in it started an empty record, and the next save wrote that empty record over the file — the session's own history disappeared as soon as it was used again. The file is now read before anything is recorded for it.
- **Reconnecting an MCP event stream no longer closes the replacement** — A client that reconnects can be given a new stream while the one it replaces is still shutting down, and the old stream's cleanup released the session it no longer owned — including the channel the new stream had just subscribed to. The new stream saw its channel close and every later notification was lost. Cleanup now releases only the stream that still owns the session, and holds it for as long as the release takes — including when the session has already been closed from the other side, which was a second way the old stream could take the new one's channel with it.
- **Git panels no longer show the state from before your last action** — Working-tree reads that arrive together share one computation, and that sharing was keyed by the repository alone. A refresh triggered by staging, unstaging, discarding, reverting a hunk, committing or applying a stash could therefore be answered by a read that had started before the change, leaving the panel on the old state until something unrelated moved. The shared read is now keyed by the repository together with a counter each of those commands bumps, so a read that starts after a change can never be served by one that started before it.
- **Build Cleaner reports the space it actually reclaimed** — Trimming an artifact subtracted the size the last scan had estimated, so a build between the scan and the trim published a total no measurement supported. The backend now measures each target as it deletes and returns the byte count, and only a removal that succeeded is counted. Refreshing while a scan is running also waits for a scan that started after the click instead of receiving the result of the one already in flight.
- **Two saves of a session's history no longer undo each other** — The periodic save and the save on exit can run at the same time, and each read the session into a copy before writing it. The one holding the older copy could write last, leaving the older history on disk with nothing marked for retry — the newer commands were simply gone. The write now happens while the session is held, so no command can be recorded into a state that is already being written. Two further ways the same history could be lost are closed: the startup load no longer replaces a session that has been used since the application started, and a history file that exists but cannot be read is moved aside instead of being overwritten by the fresh record that replaces it.
- **Code search notices a file restored from an archive** — Whether the search index still matches the repository was decided by modification times alone, and the tools that restore files — `cp -p`, `rsync -a`, `tar -x`, unpacking a build cache — deliberately preserve them. Search kept returning the old text for as long as nothing else touched the file. The check now compares the size as well, which the same walk already reads.
- **A dictation recording that hits the length limit says so** — Audio kept for the final transcription is capped at five minutes, and passing that cap dropped the beginning of the recording with nothing but a log line to show for it: the transcription came back missing its start and looked complete. The dropped amount is now reported all the way to the interface, which tells you how many seconds were not transcribed instead of returning to `Ready`.
- **The dictation panel notices a model changed by another window** — Which model is selected, and whether it is on disk, is cached to keep the microphone meter off the configuration file while recording. Only this process invalidated that cache, so a model selected, downloaded or deleted by a second window was never noticed. The cache now expires after a second, which keeps the meter cheap and bounds how long another window's change can go unseen.
- **Terminal copy removes Claude's visual quote gutter** — Copying a multi-line Claude message no longer pastes the repeated non-breaking-space plus `▎` margin into Slack or other editors. The selection backend strips only coherent gutter runs, preserving isolated block characters, indentation, bullets, numbering, emoji shortcodes, and non-breaking spaces inside the content.
- **Pull-request state badges retain the PR number** — Sidebar badges now show the PR identity together with states such as Draft, Conflicts, CI Failed, and Ready instead of replacing the number.
- **Expanded terminal context no longer repeats its title** — The bar now uses one `Context` heading and distinct `Intent`, `Assignment`, and `Prompt` sections. The existing agent intent is shown first, and MCP instructions ask the model to declare it at task start as well as on material phase changes.
- **Awaiting-input state is turn-scoped and transport-consistent** — Historical questions no longer re-arm after a later response or completion, bare Enter clears waits through desktop and HTTP input alike, and an open MCP UI confirmation no longer blocks other agents' requests.
- **Agent state transitions cannot be dropped by a busy event consumer** — Sticky per-session state now uses a lossless reducer lane instead of depending on the best-effort broadcast bus, preserves every response-required OSC notification in a PTY chunk, keeps an unobserved shell in `starting`, and recognizes a non-empty input box above arbitrarily tall custom HUDs.
- **Agent-state captures preserve causality** — New `.tcap` diagnostics retain PTY input/output boundaries, ordering, and timing, replay the chrome cutoff and input-line state, and are tracked against a Claude/Codex scenario matrix.
- **Agent-raised notifications identify their repository** — `ui action=toast` now derives the caller's repository from its MCP session and working directory, shows the repository name in the toast and bell entry, and scopes the retained bell item to that repository.
- **A plain directory added as a repository no longer floods the log** — The status bar and the Git panel Changes tab asked a non-git folder for its working-tree status on every repository revision, so each filesystem event logged `not a git repository`. Both now check the registered repository kind first, while worktrees keep querying through their parent repository.
- **A long AI answer no longer slows down as it grows** — The chat panel re-parsed, re-sanitized and re-inserted the whole answer every time a token batch arrived, twenty times a second, and replaced the rendered subtree each time. The work per batch was the whole answer so far, so the cost of a reply grew with the square of its length and the panel became progressively less responsive the longer the model wrote. The live text now renders on its own slower cadence, independent of the rate the tokens arrive at; the first token still appears at once, the final text is never held back, and starting a new reply clears the previous one immediately rather than after the next render. Messages already finished are unaffected — they were never re-rendered.
- **The terminal view on a phone updates the lines that changed** — The backend re-sends the whole screen on every frame, and the view wrapped each line in a fresh object before rendering it. Nothing matched what was already on screen, so every visible line was thrown away and rebuilt on every frame — thousands of elements a second for a screen where typically one line had moved. Lines that did not change now keep their elements, and their text, colours and searchable content are computed once instead of once per frame. Filtering the output no longer re-reads every line on every keystroke either.
- **Codex-orchestrated subagents no longer lose their task description** — Spawn integrations whose schema has a task prompt but no `pty_description` now derive compact display metadata from that prompt. Explicit descriptions and clears retain precedence, and agent-specific launch and prompt-delivery paths are unchanged.

### Added

- **Managed agents accept commands with one authoritative MCP response** — `session action=submit` claims a confirmed-idle empty composer, serializes the raw-mode text/Enter sequence against concurrent writers, advances the existing composer FSM and turn epoch, and waits internally for child terminal movement. The structured receipt distinguishes rejection, complete write, uncertain write, acknowledgement and timeout without pretending local bookkeeping is application acceptance. It never queues or overwrites a partial draft, `/clear` uses the same path, and legacy `session action=input` remains raw with `ok:true` meaning PTY write only.
- **Legacy MCP negotiation advances to 2025-11-25** — the server, HTTP and stdio proxy clients, and `tuic-bridge` now agree on the legacy revision required by clients that negotiate down; HTTP requests carry `MCP-Protocol-Version`, while older clients that omit it remain accepted.
- **Patched HTTP/2 denial-of-service dependency** — `h2` is updated to 0.4.16 for RUSTSEC-2026-0258.
- **Orchestrated PTYs show task descriptions** — MCP `agent action=spawn` and `session action=input` accept an optional `pty_description`, shown above the terminal alongside the last submitted user prompt and updated through the existing event transports.

## [1.7.4] - 2026-08-12

### Added

- **Queued Compose commands can be inspected and removed individually** — The queue panel now lists pending commands in delivery order and lets you delete one without clearing unrelated follow-up work.

### Changed

- **The toolbar bell shows the newest notification first** — Recent messages no longer hide below older history when the bell is opened.

### Fixed

- **`tuic agent send` reaches a peer that has no terminal** — The command resolved its target as a PTY and wrote into it, so a registered peer without a terminal of its own — any external orchestrator — answered `Session not found`, while the MCP `agent action=send` tool delivered to the very same UUID. The CLI now speaks MCP to the one authoritative delivery path rather than carrying a second copy of the routing rules, so both surfaces agree on the route and land the payload exactly once. When the agent in the pane already holds the session identity, the CLI registers as `<session> (cli)` instead of taking the identity away and stranding that agent's inbox. Terminal injection keeps its agent-safe framing under the explicit `tuic agent type`, which sends the text and the Enter as separate writes — a raw-mode TUI treats a combined `text\r` as an unsent prefill, and top-level `tuic send` does not split it. Acceptance is also no longer announced as delivery: a message that nothing will surface now reports `Buffered for <peer> (inbox_only)` with the registry's warning, because reporting that as success is how a reply to a terminal-less agent vanished in silence.
- **Generic OSC 777 notifications no longer latch awaiting-input state from vague wording** — Notification confidence now follows the body: explicit permission and approval prompts remain confident, while idle-style messages stay retractable instead of leaving a permanent question badge.

## [1.7.3] - 2026-08-10

### Added

- **Compose can queue follow-up work without steering the current agent turn** — Shift+Ctrl+Enter or the queue button hands a command to the backend idle gate. User commands and peer messages share one FIFO and drain one item per idle window in acceptance order; the visible count and clear action select only Compose commands, so clearing them cannot delete a peer result waiting behind or between them.
- **Raw PTY capture provides reproducible agent-state fixtures** — The off-by-default `/diagnostics/capture` endpoint records a bounded raw stream per session. Captures, rather than the rendered and lossy session-output ring, are replayed through the same raw-marker, rendered-row, and hook-suppression composition as production.
- **Toasts stay readable in the toolbar bell** — A toast fades on its own, usually while the user looks at another window, so the message was gone before it was read. Every toast is now mirrored into a **Messages** section in the bell as it is raised, keeping its level and its action. The mirror is the single funnel every toast passes through, whatever raised it. **Keep toasts in the bell** (Settings > Notifications) turns it off for anyone who wants toasts to stay transient; it sits outside the audio block, because the bell is visual and must remain configurable on a machine with no audio output.
- **Agents can request a distinct Attention callback** — MCP toasts accept an `attention` sound that travels through both the desktop event and browser SSE paths. Native and browser playback share the triangular G4→G4→E5 double-knock motif while respecting notification volume and per-sound settings.

### Changed

- **“Manage in Settings” lands on the MCP block, and the tab that holds it says so** — The MCP popup opened the Services tab at the top, where the upstream server list sits below the fold, so the click looked like it had done nothing. The deep link now names the block it promises and the panel scrolls to it once the tab is in the document. The nav entry is called **Services & MCP**, because “Services” gave no reason to look there for MCP.

### Fixed

- **MCP bridge configuration is written only for agents that are really installed** — The writer creates every missing parent directory, so the launch-time pass used to create `~/.cursor/`, `~/.codeium/windsurf/`, `~/.gemini/` and friends for tools the user never had, after which other software reports Cursor or Windsurf as installed. Presence must now be proven — a foreign file in the target's config directory, or its CLI on `PATH` — before anything is written, and a directory that holds only our own entry does not count as proof. Settings > Agents still installs on demand: that is an explicit request, not a guess. The pass also covers grok, opencode, Droid, goose (YAML) and pi, and a config that does not parse — JSON with comments, broken TOML or YAML — is never overwritten with our single entry.
- **A tab no longer stays badged "question" after the question is answered** — Awaiting state cleared only on a typed non-empty line, a parsed busy tick, or a choice-prompt keypress. An approval dialog answered with a bare Enter produces none of the three, so the badge stayed on for the rest of the session with the prompt long gone. The silence timer now retracts a heuristic question once it leaves the screen. Confident prompts are untouched: agents that repaint while they wait are not answered just because the current frame does not show them.
- **`agent detect` reports every agent TUIC can launch, and only the installed ones** — The MCP action carried a hand-written list of four names, so it announced aider and goose with a null path while hiding gemini, grok, opencode, Amp, Cursor, Droid and pi even where they were present. It now enumerates the same set the rest of the backend uses and omits what it cannot find.
- **Repository rows line up whether or not the repository is a git repo** — The add-worktree button is absent for a plain shell entry, and its missing box pulled the trailing icons 27px out of column. The slot is now reserved.
- **Intent titles now replace spawn-assigned tab names without overwriting manual renames** — A named MCP agent was restored with `nameIsCustom=true`, conflating its launch label with an explicit user rename and silently blocking every valid `intent: text (Title)` update. Session metadata now preserves the name origin across reconnects; only user-renamed tabs remain protected.
- **Silent orchestration completions survive frontend reconnects and completion fires once** — Re-adopting a surviving HTTP/MCP session used to discard its remote origin, so the “silence remote completions” setting stopped applying after HMR or reload. Remote origin now round-trips through both session-list transports, and the BUSY→IDLE and process-exit paths share a per-cycle completion latch instead of chiming twice.
- **Generic OSC 777 notifications no longer leave a tab falsely awaiting input** — OSC 777 is a desktop-notification transport, so “needs your attention” can also announce completion and is not evidence that the composer expects a response. Only explicit permission, approval, or waiting-for-input wording becomes a confident question; the latter preserves plan and skill picker detection when native hooks emit no awaiting event.
- **Cleaning up a merged worktree asks before it destroys uncommitted work** — Archive and delete both end in `git worktree remove --force`, but the confirmation only appeared when the branch was zero commits ahead, so one commit was enough to have hours of unstaged work removed without a word. The commit count no longer enters the decision: every cleanup path — the merge action, the post-merge dialog, and the automatic sweep — passes one gate that stops whenever the worktree is not *known* to be clean, and a dirty check that fails to run counts as not clean rather than as a silent yes. The sweep, which runs unattended, keeps such a worktree and says so. Archiving also became what its name promises: the directory is moved to `__archived/` before git's entry is dropped, so the files it carries survive instead of being deleted first and moved never.

- **Re-authorizing an HTTP MCP upstream takes effect on the next attempt** — The client no longer keeps a second memoized bearer after the credential vault changes. Every attempt reads the current generation, and 401 recovery compares it with the exact rejected bearer under the refresh lock, retrying a newly exchanged valid credential without rotating it or calling the token endpoint.

## [1.7.2] - 2026-08-06

### Changed

- **`agent wait` and `inbox` keep your place, and one field names the delivery route** — `next_since` was emitted only when there were messages, so after a timeout the only recoverable value was `0` and the model reloaded its entire history. It is now always present, including on timeout and with zero messages, and `since` became optional: omit it and the server resumes from a per-identity read cursor, pass it to override, pass `0` for a deliberate replay. On the send side, `delivered_via_channel` is gone from every response. It reported one sub-route (the SSE push) but read as a delivery verdict — it is `false` precisely when a waiter or the terminal carried the message, which are the best outcomes. `delivery_path` already names all four routes and subsumes it. The field survives on the stored message as server-side forensics and in the `agent_msg` log line, where an operator, not a model, reads it.

- **An identity change can hand over its mailbox across MCP connections** — Retiring a superseded identity silently did nothing when the new one registered on a different MCP connection, stranding mail with no wake. `register` now accepts `replaces=<old_uuid>` and reports the outcome: `superseded_identity` and `mail_migrated`, or — when the old identity still owns a live PTY — `mail_stranded` with an `identity_warning`. That last case deliberately moves nothing: an identity with a terminal is a reachable peer, and taking its inbox would strand a working agent.

### Fixed

- **The find shortcut re-focuses a search bar that is already open** — Pressing it a second time did nothing: after clicking into the content the input has lost focus, but the bar is still visible, and an unchanged boolean notifies nothing, so the auto-focus effect never re-ran. Re-opening is now expressible as a state change, and every search surface behaves the same — terminal, code editor, diff, HTML preview and markdown.

- **Orchestrator inbox wake retries are bounded per unread-mail group** — A payload-free wake whose PTY write was uncertain could expire every five seconds and retry forever. Each unread group now gets its initial wake plus at most one retry after an uncertain result; a second uncertain result and all coalesced mail remain inbox-only until a successful inbox or wait observation clears the group.

- **Creating a worktree no longer moves a running agent into the wrong sidebar branch** — The “Move & Notify” action only changed the terminal's UI ownership while the agent process stayed in its original working directory, then interrupted the agent to explain that it had not moved. The prompt now opens the worktree in its own terminal and leaves the running agent attached to its real branch and working directory.

- **Managed Codex peers auto-register with their real terminal identity** — Codex intentionally filters the environment inherited by stdio MCP servers, while TUICommander's generated MCP entry configured only the bridge command. The Codex process had `TUIC_SESSION`, but `tuic-bridge` did not, so initialize carried no identity header and the peer's first `agent send` failed until it registered manually. New and existing Codex entries now whitelist `TUIC_SESSION` through `env_vars` while preserving other server settings.

- **The undici advisory is closed, and the test suite stops leaking a timer** — GHSA-4cwx-7wf7-3272 could not be resolved by pinning undici, because jsdom 29 reaches into the old line's internal modules; jsdom moves to 30 instead. Separately, the deep-link test left a pending debounce timer behind and now cancels it through the hook that already existed for that purpose.

## [1.7.1] - 2026-08-03

### Added

- **`tuic run` and a `tuic ls` you can read** — `tuic run pnpm dev` creates a session and starts the command in it. `tuic ls` prints short IDs instead of full UUIDs (targets already accept prefixes) and gained `--json` for scripts, `tuic capture -n 50` returns just the tail, and `tuic status` names the sessions that are waiting on you. Session targets now also match a name prefix, case-insensitively.

- **pi is a tracked agent** — A pi session was invisible to TUICommander: the process path resolves to the Node interpreter, so classification saw `node`, there was no screen adapter, and a finished turn left the tab busy forever — reproduced live at 71.6 seconds with the composer already back. pi is now classified from its own command line, its animated `Working…` footer and bare composer row drive busy and idle, and resume runs `pi --continue`. Session discovery over `~/.pi/agent/sessions/` stays unwired on purpose: `--continue` already resumes the newest session for the working directory, which is exactly what discovery would compute.

- **Completion chimes can be silenced for MCP-spawned sessions** — An agent orchestration turned every finished remote worker into a beep. Settings > Notifications gains an Orchestration toggle: remote-spawned sessions still land in Activity and bump the badge, they just do not chime. Locally created terminals are unaffected.

### Changed

- **An off-domain MCP authorization server is now a warning, not a block** — Discovery hard-failed with an issuer mix-up error whenever a gateway served metadata naming the real upstream identity provider — the normal topology for gateways, corporate proxies, and hosted tenants, with no way past it. Both issuer gates are advisory now: discovery warns and continues, and the consent dialog names the authorization server's origin so the decision belongs to the user. Discovery also tries the standard insertion form before the non-normative append form for path-bearing issuers (they describe different servers), falls through on any non-2xx candidate instead of aborting the chain, and reports the response body of a failed client registration instead of discarding it.

- **`agent send` and `register` now report whether a message will actually surface** — `send` answered `ok`/`accepted` for a message that only landed in the inbox, and `register` said nothing about whether the identity had a terminal behind it; together that is how an orchestrator's reply to an agent launched outside a TUIC PTY vanished with both sides believing it had been delivered. `send` returns `delivered`, a warning, and `recipient_has_terminal`; `register` returns `terminal` and, when false, states the consequence and the way out.

- **Debug builds carry line-tables-only debug info** — Full DWARF cost 82 GiB of `target/` for this crate alone. Panic backtraces keep file and line, and profilers keep their symbols; only debugger variable inspection is dropped. Measured over a full rebuild: 82.6 GiB down to 8.4 GiB.

### Fixed

- **Orchestrator inbox notices remain live without steering active work** — Orchestrator role is now declared explicitly by `agent register` and surfaced with the server-derived `mail_wake` capability instead of being inferred forever from one child spawn. Mail buffered while working is re-evaluated at authoritative idle/completed lifecycle, generic coalesced notices never hide payloads from `agent wait`, inbox/wait observation closes the read-versus-wake race, PTY I/O no longer holds delivery-gate locks, and ambiguous payload-free notices can expire and retry. Headerless orchestrators remain honestly inbox/wait-only because MCP/SSE has no trustworthy lifecycle or turn-starting wake surface.

- **Peer results no longer steer a working orchestrator or leak their payload into its composer** — A registered parent now keeps every peer message in the authoritative inbox. An active `agent wait` owns delivery; otherwise only an authoritatively idle/completed parent receives one coalesced, payload-free notice to call `agent action=inbox`. Working, awaiting, starting, missing, and unknown lifecycle states fail closed to inbox-only. Ordinary managed-agent delivery is unchanged.

- **`tuic .` opens the repository again** — a directory used to create a stray terminal session and leave the sidebar untouched; the repo-opening branch behind it could never run, and even when reached it refused any folder that was not already registered. A directory is now handed to the app as a repo: known ones activate silently, a new one is confirmed once and then added through the same path as the sidebar's "Add Repository". `tuic .` also stops registering the repo as `/path/.`.

- **`tuic send` no longer mangles text containing a key name** — key names were substituted anywhere in the argument, so `tuic send build "Enter the room"` pressed Return and typed "the room". Arguments are now matched as whole tokens, and the key set covers arrows, Home/End, PageUp/PageDown and the full `C-<letter>` range.

- **Workspace crates are actually tested** — `make check` and CI ran only the main package, silently skipping 267 tests: the entire `tuic-cli` crate plus our patched `alacritty_terminal` and `vte` forks. Both now run the whole workspace.

- **Fullscreen terminal output can be scrolled without corrupting shell history** — Alternate-screen applications now receive their own bounded, ephemeral scrollback, while persistent logs remain tied to the primary grid. Enter/exit transitions invalidate every renderer cache as one generation, and resizing a live fullscreen app no longer suppresses the first shell lines after it exits. Oversized refreshes remain byte-faithful, so repeated snapshots are expected rather than silently deduplicated. Editors and monitors that paint in place (`vim`, `htop`) produce no history at all; a pager like `less` paints its first page by printing lines, so it leaves roughly one screen of history behind — the same artifact iTerm2's equivalent option has.

- **Updating mdkb no longer leaves TUICommander connected to the old daemon.**
  The detached daemon now identifies its version through the existing ping, and
  TUICommander compares it with the installed binary before accepting a cached
  or global socket. A missing or mismatched version triggers `mdkb daemon
  restart`; the in-app installer performs that check before reporting success.

- **Quiet dictation no longer types "Grazie."** — Whisper answers near-silence with a subtitle credit learned from YouTube, in whatever language it guessed the silence was, and the filter behind the RMS gate only knew English phrases: an Italian bare `Grazie.` went straight into the terminal. All eleven offered languages are covered now, and the matching was split in two — a short thanks is dropped only when it is the entire transcript, so a dictated sentence that contains one is no longer destroyed, while channel boilerplate is dropped wherever it appears. The Amara credit is matched by its domain, which catches every translation of it at once.

- **Scrolled-off output is no longer deleted from the mobile log** — Agent chrome was trimmed from each batch of lines as it left the screen, anchored on any separator row. Tool output, markdown tables and Codex's own divider lines all carry box-drawing runs, so a false positive silently dropped the rest of the batch from history for good: the mobile log showed paragraphs starting on their second line, and user messages echoed on a prompt row vanished. Chrome is now marked rather than truncated — readers skip it, the lines stay — and only a genuinely empty prompt row anchors the cut, never a blockquote or a table rule.
- **Renaming a file to a different case now works** — `rename_path` canonicalized the destination, and on a case-insensitive filesystem (macOS APFS, Windows NTFS) `readme.md` resolves to the existing `README.md`, so the rename collapsed to `rename(X, X)` and did nothing at all — no error, no change. The destination now keeps the spelling that was asked for; only its parent directory is resolved, so the repo boundary check is unaffected.
- **A scrollbar column no longer pins a tab busy forever** — Grok paints a scrollbar down the right edge once its output outgrows the viewport, which trims every otherwise-blank row to a single block glyph. Spinner detection read that as Aider's animated bar, so the screen never classified as ready and the tab stayed busy for the rest of the process — reproduced live on a finished turn still reporting busy two minutes later. Aider's bar always carries more cells plus its status text, so it is untouched.
- **`agent detect` reports every supported agent** — The surface hardcoded four binaries, leaving Grok, Gemini, OpenCode, Amp, Cursor, and Droid invisible to an orchestrator even when installed, and the HTTP route rejected them as unknown. Both routes read one shared constant, and a test parses the frontend registry to fail the build if it gains an agent the backend does not report.
- **A finished Grok turn goes idle again** — Grok moved its composer inside a rounded box, and the ready-screen adapter only matched a bare prompt character, which no current build emits. Ready never fired and the tab stayed busy — observed live 132 seconds after the turn had visibly finished, while the fixtures still encoded the older layout and passed. The spinner check still runs first, so a mid-turn screen remains working.
- **A worktree is no longer torn down mid-rebase** — During a rebase a linked worktree sits on a detached HEAD and reports no branch, which two paths misread as dead: the sidebar row vanished and its terminals closed mid-conflict-resolution, and the orphan scan raised an archive prompt. A worktree with a rebase, merge, cherry-pick, revert, or bisect in progress is never an orphan, and the pre-rebase branch is recovered from Git's own record — applied to both the CLI parser and the default gix backend.
- **Reverse video swaps both default colors** — Foreground and background resolution each received a single default and could only fall back to the one it was handed, so a cell with default foreground *and* background under reverse video painted an invisible block. That is the Pi composer caret, which made mid-text editing guesswork. Both now read the theme defaults, so no call site can get the pairing wrong.
- **Cmd+C copies a selection made inside a panel iframe** — Text highlighted in a same-origin panel (plugin dashboards, HTML previews, srcdoc panels) lives in that frame's document, so the host copy path found nothing and the keystroke silently did nothing after the native Edit > Copy accelerator had swallowed it. The focused frame is now walked into first; cross-origin frames are left to the browser.
- **Duplicate MCP registrations no longer flood the log** — Two bridge processes claiming the same session make the loser retry every three seconds forever, and each attempt logged a warning — 8149 lines in one day from three pairs, burying everything else. The first rejection per pair is reported, then one summary every five minutes carrying the suppressed count. Distinct pairs never hide each other, and idle entries are evicted so the map cannot grow unbounded.
- **Notes are no longer silently destroyed by a failed load** — Config loading returned an empty default on any read or parse error and hydration swallowed the exception, so a failed load left the store empty and the first edit atomically overwrote `notes.json` with an empty array — permanent, silent loss. A missing file is now distinguished from a corrupt one (which is moved aside rather than replaced), the HTTP route answers 500 on failure exactly as IPC does, and every mutation path is a no-op until a load has succeeded.
- **A worktree removed by the backend disappears from the sidebar** — Backend-initiated removals had no path to the store, so a removed worktree stayed listed and could even acquire a fresh terminal in its now-missing directory. Every removal path emits a `worktree-removed` event, bridged to SSE; the frontend closes the branch terminals and drops the row idempotently, and never touches the main checkout.
- **One blocking MCP wait no longer stalls every other request** — The bridge dispatch loop awaited each proxied request inline, so a single `agent wait` or `session wait` — parked server-side for up to 300 seconds — held back everything queued behind it, and an unrelated call sent in the same parallel block inherited the whole wait before its own transport timeout even started counting. Requests are now spawned per line and complete out of order, with whole-line stdout locking so responses cannot interleave. `initialize` stays inline and shares a lock with reconnection, collapsing concurrent reconnects into one upstream initialize; in-flight requests get a five-second grace period on stdin close.
- **A peer resolves to the terminal behind it instead of assuming a shared id** — An orchestrator running in a TUIC tab could not be woken by its own subagents: every send came back inbox-only while still answering ok, so messages piled up unread. The peer identity was serving as both mailbox address and terminal handle with only equality between them, and that equality never held — PTYs are keyed by a freshly minted uuid while the caller-supplied session id is exported separately. Delivery now resolves an announced identity to whatever PTY currently backs it, per call, so a respawn is picked up without re-registering. Four of the five session-creating paths injected no identity at all; all five now bind one, reusing the caller's stable identity where it exists and otherwise making the PTY key the identity. Teardown retires peer registrations filed under an announced identity, closing a leak where a self-registered peer outlived its terminal for the whole process lifetime.
- **Wake ownership is settled from proven delivery, not from the session existing** — Managed-PTY delivery returned whether the session existed, which is not a receipt: a busy composer only parks the message, yet the call still reported success. Every call site marked the message terminal-dispatched, and the waiter filter hides terminal-owned messages — so a message that had never been typed was both unowned by the waiter and unsent by the terminal. Delivery now reports what it actually did (typed, queued, or unavailable), and a queued message deliberately stays pending.

## [1.7.0] - 2026-07-31

### Added

- **Spawned agents now return a durable task handle** — `agent action=spawn` gained `task_id` and `poll_interval_ms`. The session exit path drives the task to `completed` or `failed` whether or not anyone is listening, so an orchestrator that disconnects mid-run no longer loses the outcome. Terminal states are immutable: a cancel that races the agent's exit wins and is never overwritten. Tasks live for the TUICommander process only — a restart tears down every PTY, so a recovered `working` task would describe an agent that no longer exists. Every field a pre-task client already read keeps its name and type, so classic MCP clients are unaffected.
- **New `task` tool to supervise work past the five-minute wait ceiling** — `agent action=wait` and `session action=wait` clamp to 300 seconds, which left an orchestrator supervising a longer-running peer with nowhere to go. `task action=get` answers immediately at every stage with status, result, or `error_detail`, and `task action=cancel` marks the task cancelled without killing the agent — `session action=kill` still does that. The tool is registered natively, so it is reachable through both the merged tool list and the collapsed/lazy discovery path. Its status vocabulary is the MCP 2026-07-28 Tasks vocabulary (`working`, `input_required`, `completed`, `failed`, `cancelled`) from day one.

### Changed

- **MCP `tools/call` no longer requires a protocol session header** — Identity is resolved per call instead: `mcp-session-id` is refreshed when present, and simply absent otherwise, so a plain `curl` against `POST /mcp` works for every action that needs no identity. Stale-session auto-recovery for long-lived clients is unchanged, and nothing was left unguarded — `register`, `send`, `inbox`, and `wait` already refuse on their own, the loopback guards sit downstream untouched, and `GET /mcp` still answers `401` without a header. Two pieces of wrong guidance were corrected alongside: `send`/`inbox` pointed callers at a `messaging` tool that does not exist (it is `agent`), and the register guidance claimed `x-tuic-session` could substitute for a protocol session — that header binds a TUIC identity to an existing session, it does not replace one.
- **Frontend application architecture decomposed** — The Solid application shell was split into focused hooks, stores, and components across roughly one hundred files, replacing a monolithic entry point. Behaviour is unchanged; the boundaries are now explicit enough for the runtime dependency-cycle checker to police them.

### Fixed

- **Opening a Markdown file for editing no longer stacks the viewer and the editor** — Terminals, diffs, Markdown, and editors each marked their pane active from their own store, so "only one pane shows" was a cross-store invariant that no store owned and every call site had to remember to clear the other three. MarkdownTab's Edit button did not, and rendered both at once. Activation is now exclusive inside the stores, which also removes the deferred effects that could never enforce it — re-activating an already-active tab writes the same value, so nothing fired and whatever else was on screen stayed there.
- **A new Codex terminal no longer adopts another project's session** — Codex is the only agent whose rollouts are not partitioned by project, and it was also the only one without a per-file age bound, so a fresh terminal took the globally newest unclaimed session. Discovery now applies the same age limit as its Claude, Gemini, and Grok siblings, checked before any file is opened, and filters candidates on the working directory Codex records in the rollout's first `session_meta` record.
- **Codex no longer flips idle while a background terminal runs** — Activity detection keyed on the verb `Working`, but Codex swaps that verb per phase and shows `Waiting for background terminal (41s • esc to interrupt)` while a spawned terminal is live. The screen read as ready, the silence timer flipped the session idle, and no signal could re-enter busy — a green idle dot for minutes on a working session, with a standby risk mid-work. Detection now keys on the interrupt hint anchored to its closing parenthesis, so prose mentioning `esc`, plain output bullets, and the past-tense `• Waited for background terminal` transcript line still do not match.
- **GitHub errors served as HTML no longer lose their status code** — The response was parsed as JSON before the status was checked, so any non-JSON body collapsed into an opaque decoding error and took the status with it. Classification was lost too: a `401` or an exhausted rate limit delivered as an HTML page was treated as a generic failure, so the token-candidate fallback never advanced to the next token and the circuit breaker counted an exhausted limit as an ordinary error instead of backing off.
- **Idle Grok tabs no longer remain active** — Grok's long-lived process leaves the shell OSC 133 busy marker set, while its composer remains visible during responses. TUICommander now recognizes Grok's animated bottom status row as `Working` and the stable `❯` composer after that row disappears as `Ready`, so tabs return to idle without requiring optional native hooks.
- **Grok can now invoke MCP tools proxied through TUICommander** — Grok rejects qualified tool names containing more than one namespace delimiter, which caused it to silently discard every upstream tool while still showing TUIC's native surface. Sessions identifying as `grok-shell-*` now receive the existing `search_tools`, `get_tool_schema`, and `call_tool` surface automatically; the compatibility mode is isolated to that MCP session, survives TUIC restarts through bridge initialize replay, and does not alter the global `collapse_tools` setting or other clients.
- **Frontend runtime dependency cycles now fail the standard validation path** — `make check` runs the production graph checker and its end-to-end harness, which proves an acyclic fixture passes and a synthetic cycle fails. The historical full-codebase review is now explicitly superseded instead of presenting stale or accepted findings as a live backlog.
- **Application overlay composition no longer forwards entire hook objects through a 43-property boundary** — Overlay inputs are grouped into narrow panel, Git, prompt, confirmation, utility, cleanup, and quit contracts. Git dialogs, confirmations, and post-merge cleanup now own cohesive render groups while preserving dialog order and the existing lazy Settings/Help boundaries.
- **Read-only MCP session and agent queries no longer churn the blocking pool** — Dispatch now offloads only actions that can sleep, spawn, write PTYs, inspect processes, or touch disk. Common list, output, status, peer-list, inbox, stats, and metrics reads execute inline without cloning their JSON arguments; blocking action behavior and panic-to-tool-error handling remain unchanged.
- **Cancelled SSH tunnel starts no longer leave profiles permanently stuck in Starting** — Tunnel startup reservations now carry ownership tokens and clean themselves up on failure or future cancellation without deleting a newer reservation. A concurrent stop prevents late supervisor publication, and `Started` is audited only after the live handle is successfully installed.
- **PTY startup no longer retries permanent failures or sleeps on async workers** — The shared retry policy now applies only to classified transient PTY-allocation errors. Invalid commands, cwd, or permissions fail after one spawn attempt, while Tauri and HTTP entry points run the bounded allocation backoff on Tokio's blocking pool so unrelated async work remains schedulable.
- **Terminal capability queries no longer lose replies during concurrent input** — PTY writes now serialize on a writer mutex independent from session metadata. User, HTTP/WebSocket, agent-injection, device-status, and kitty replies share the same ordered path, so reader-side replies can wait safely instead of being dropped by `try_lock` contention and leaving terminal applications hung or degraded.
- **Conflict Assist no longer reports stale-base checks as verified clean rebases** — A clean result now requires a successful refresh of the PR base from origin. When origin is unavailable, an existing tracking ref or local branch may still be used, but the result is explicitly `clean_unverified` and carries base provenance plus a visible warning; a missing base fails instead of attempting an invalid rebase.
- **GitHub validation and conflict responses no longer disable unrelated API operations** — The REST circuit breaker now counts only transport failures and `5xx` availability errors. Ordinary `4xx` responses remain caller-owned, while primary, secondary, and abuse rate limits still enter dedicated backoff even when GitHub signals them only in a `403` body.
- **Failed configuration saves no longer rotate vault-backed credentials after restart** — The session, relay, and VAPID secrets are now snapshotted and rolled back when a later vault operation or `config.json` persistence fails. Runtime config changes only after the vault and file both commit, and rollback failures preserve the primary error instead of being hidden.
- **Deleted worktrees no longer survive as ghost branches in the sidebar under repository-event load** — Repository structure refresh is now single-flight per repository with one coalesced trailing rerun. The previous latest-generation cancellation could obsolete every Phase 1 reconciliation during a sustained event stream, leaving deleted worktrees in the persisted sidebar cache indefinitely.
- **Codex internal continuations no longer remain falsely completed** — When Codex starts another execution cycle without a new PTY submission, its persistent goal footer may still say `Goal achieved` while the interruptible `Working` row is actively repainting. Movement of that exact semantic row now reopens BUSY and clears stale completion suggestions; a static Working row retained on a genuinely completed screen remains inert.
- **Agent tabs no longer flip idle while Claude or Codex is visibly working** — Codex now recognizes the newer `»` composer instead of anchoring activity to a historical `›` prompt, and Claude's semantic active phase outranks the empty composer it keeps visible during long tools. A live Claude phase also supersedes a premature Stop/suggest emitted before a blocking Stop hook finishes, while completed timing summaries remain idle-safe.
- **Terminal text snapshots no longer duplicate rows after viewport growth** — `format=text` now reads one canonical grid range instead of concatenating a retained log with the current screen, whose rows can overlap after a resize moves history back into the viewport.
- **Slash-command detection no longer floods the application log under output load** — The per-PTY-chunk debug record was removed from the parser hot path; a captured session produced more than one thousand identical records in eighteen seconds and coincided with repeated frame-backpressure resets.
- **F13–F20 can now be assigned to shortcuts and the Global Hotkey on macOS** — macOS never forwards these keys to the app's WebView, so the shortcut recorder saw no keypress at all and they looked unbindable, even though every layer beneath already accepted them. They are now captured natively and fed into the same recorder, conflict check, and storage as any other key. Keys that macOS itself consumes first — `F14`/`F15` drive keyboard illumination on many Macs — still need remapping in System Settings.
- **Saving part of the configuration no longer switches remote access off** — Config writes over HTTP and MCP replaced the whole document, so any field the caller did not mention fell back to its default; remote access defaults to disabled, which silently killed it on disk while the already-bound server kept serving, and the divergence surfaced only at the next launch. Partial saves now merge onto the current configuration, and all three writers rebind the listener when remote-access settings actually change.
- **A slow MCP tool call no longer stalls every other one** — Session close/kill, agent injection, and configuration saves all wait on real work; run directly on the server's async runtime they blocked unrelated in-flight requests for as long as they took. They now run on the blocking pool, and a handler that panics is reported as a tool error instead of taking the request down with it.
- **Absolute-path file endpoints reject directory traversal** — Containment in a registered repository was checked path-component-wise, which accepts `…/repo/../../etc/passwd` as being inside the repository while the operating system resolves it elsewhere. All six external-path routes now refuse traversal syntax, NUL bytes, and relative paths before that check. Symlinks placed inside a repository keep working — they are deliberate.
- **Suggested actions survive the narrowest terminal panes** — When the pane is so narrow that the colon of `suggest:` lands alone on its own wrapped row, the parser required a space that this shape never has and dropped the whole suggestion. Captured live from Codex at 9 columns.
- **Suggested actions survive a narrow terminal pane** — Rejoining a `suggest:` keyword split by wrapping now skips the agent's own hanging indent on the continuation row. Codex soft-wraps its output with two leading spaces, so in a narrow pane it emits `suggest` / `  : [ … ]` and the keyword never rejoined — the whole suggest was dropped, verified live at 9 columns.
- **Streaming agent output no longer stalls behind an unterminated synchronized update** — TUICommander advertises synchronized output (DEC mode 2026) and now enforces its 150 ms deadline instead of only ending an update when the program sends the closing sequence. A repaint whose terminator is delayed or lost previously buffered invisibly for as long as the session lived, which made heavy Codex streaming appear to swallow text and then reveal it all at once, and let any file containing the opening sequence wedge a tab permanently. Session teardown now also drains a still-buffered update instead of discarding it.
- **A working Codex agent is no longer reported as completed for the rest of the session** — Status-line dedup is now scoped to the turn instead of the whole session. Codex names every turn `Working`, so the second and every later turn had its status line suppressed; that event is the only thing that clears the previous turn's suggested actions, which the session snapshot reads as a completion marker, leaving an actively working agent shown as completed and idle with no further activity recorded.
- **MCP OAuth confirmation no longer appears after cancellation** — Authorization consent now uses the in-app modal, preventing the hidden macOS sheet from surfacing only after the pending OAuth flow was cancelled and opening an already-invalid authorization URL.
- **`tuic` CLI session and agent commands now match the backend contract** — `tuic ls`, `tuic new`, `tuic kill`, `tuic agent ls`, and session name/prefix resolution read the fields the server actually returns (`session_id`, `cwd`, `display_name`, nested `state`) instead of the non-existent `id`/`name`/`repo_path`, so listings show real ids, names, repositories, and per-session status. Session creation sends `cwd`, and `tuic new -n` applies the name through the dedicated endpoint rather than silently discarding it. `tuic agent spawn` takes the initial prompt the backend requires, with the repository moved to an optional `--repo` flag.
- **Terminal tab progress bar is no longer hidden by the active-tab accent** — The progress indicator is layered above the active tab's accent bar.

## [1.6.3] - 2026-07-22

### Changed

- **Dependency stack modernized** — Updated the frontend, Tauri application, CLI, website, icon plugin, and relay service to their latest compatible releases, including Vite 8, Vitest 4, TypeScript 7, Tauri 2.11, tower-http 0.7, tokio-tungstenite 0.30, rodio 0.22, rusqlite 0.40, and current cryptography crates. The dev overlay keeps the native TypeScript 7 CLI while using Microsoft's TypeScript 6 compatibility API for watch mode. Unused direct dependencies and duplicate build/runtime packages were removed; Web Push VAPID signing now uses P-256 directly instead of the vulnerable transitive RSA backend, and Wayland code generation consumes the upstream quick-xml 0.41 security fix.

### Fixed

- **MCP server changes no longer falsely demand an AI-session restart** — TUIC now reports that connected clients were notified through `tools/list_changed`, accurately distinguishing automatic refresh in compatible clients from the possible reconnect required by clients that ignore the notification.
- **MCP native file tabs no longer open without a visible tab** — Focused `ui action=tab` requests using an absolute `tuic://open` or `tuic://edit` path now switch to the owning registered repository before activating the repo-scoped file tab, preventing ghost content under an unrelated active repository.
- **Reliable Nightly publishing across Linux and signed-tag setups** — The quick-xml security update now patches the published Wayland scanner source instead of mixing its unreleased generator ABI with stable Wayland crates, and the `tip` tag no longer opens an editor when Git is configured to sign tags.
- **Activity Dashboard now agrees with ready agent tabs** — A ready input composer is shown as idle even when Codex retains a long-lived background terminal such as a development server; backend lifecycle tracking remains unchanged.
- **Agent lifecycle no longer sticks or flickers at terminal UI boundaries** — A current-turn `suggest:` completion marker now prevents a stale Codex Working row from relatching BUSY, while confirmed background descendants still keep the task working. Claude can recover from a missed idle hook after real turn activity once its empty composer remains stable, and animated status rows no longer erase a visible choice prompt or its `awaiting_input` state.
- **MCP peer sends no longer create ghost or missing turns** — `notifications/claude/channel` is used only to add messages to an already working Claude Code turn. Idle or completed managed agents, including Claude and Codex, receive the PTY split-write payload plus Enter so a successful SSE broadcast cannot consume wake-up ownership without submitting a new turn. Channel/inbox delivery alone no longer clears completion or reports the recipient as working.
- **Blocking MCP waits now honor their advertised deadline** — Agent inbox and session lifecycle waits sleep on events instead of polling. Both default to 60 seconds, cap at 300 seconds, and the stdio/socket bridge derives its read deadline from the requested wait plus a five-second transport margin for direct and collapsed calls, eliminating the unrelated ten-second IPC cutoff.

## [1.6.2] - 2026-07-20

- Fixed local MCP socket stalls under multi-agent load caused by re-entering an `input_buffers` DashMap shard while its entry guard was still held; bridge health checks now use constant-size MCP `ping`, report endpoint availability accurately, safely reclaim stale peer bindings after reconnect, reject initialize auto-bind takeover while the prior bridge remains live, and reuse the bridge's existing session for its proxied initialize so its own SSE stream cannot block identity binding.
- **Lean MCP orchestration contract** — TUIC connection acknowledgment is now explicitly once per MCP connection/reconnect, upstream tool descriptions no longer duplicate TUIC context, and multi-agent guidance uses the real `agent`/`session` primitives. Blocking waits default to 60 seconds and support up to 300000 ms through the bridge. Headerless callers can register without a PTY or supplied UUID, session lists mark the caller's managed PTY, and lifecycle notifications are documented as state-only while task results travel through `agent action=send`.
- **Lower-token MCP orchestration responses** — Successful `agent wait` calls now inline every retained new message (up to the 100-message inbox capacity) with a per-recipient logical `next_since` cursor that disambiguates equal-millisecond bursts. `agent send` returns the managed recipient's shell/agent state, while generated external peers use inbox-only delivery when no waiter or SSE stream is available. Session/peer/spawn/status/output responses omit absent optional values instead of repeating `null`; wait timeouts and screenshot success no longer repeat obvious next-step hints. Native MCP tool values now use compact JSON text, while valid upstream `CallToolResult` objects pass through unchanged—including `isError` and structured content—on both direct and collapsed `call_tool` paths; malformed upstream values retain the compact text fallback.

### Fixed
- **Dev/release repository persistence collision** — Debug builds now use a one-time production-seeded `~/.tuicommander-dev/repositories.json`, preventing a concurrently running development frontend from overwriting the installed app's repository list without changing unrelated config paths.
- **Background agent commands no longer look complete at a ready prompt** — Session lifecycle waits for a process snapshot newer than the ready observation, keeps `agent_state=working`, and defers parent idle mail while meaningful descendants such as Cargo/test processes remain alive, without conflating that task state with terminal input readiness. Persistent integration helpers and Claude's standalone timed macOS `caffeinate` assertion do not pin agents working; command-wrapping `caffeinate` remains meaningful, and process scans stop when no probe or background work remains.
- **Claude spawn no longer reports an early false idle** — Claude's echoed `❯ task` transcript row is no longer mistaken for its empty input composer while the submitted turn is still running; drafts remain non-idle and movement continues to drive working state.
- **Build Cleaner no longer rescans every repository after each HMR reload** — Concurrent scans now share one backend walk, recent results are reused briefly by exact normalized repository set, and the dashboard's explicit Rescan action still forces fresh filesystem data.
- **MCP-spawned agent names remain stable in terminal tabs** — The assigned display name now travels with `session-created` across desktop and SSE transports and is restored as a custom name after reconnect, preventing repository-derived OSC or intent titles from overwriting it.
- **Agent completion is no longer reported as generic idle** — Session list/status and HTTP session state now expose task-level `agent_state` separately from PTY `shell_state`. The explicit `suggest:` end marker reports `completed`; silence without that marker remains `idle`, and spawned-agent lifecycle mail preserves the same distinction.
- **Autonomous agent delivery no longer corrupts active turns** — Idle-to-busy injection now uses an atomic composer claim, publishes the idle event before any queued wake-up can make the session busy again, and submits at most one queued message per agent turn. The MCP bridge reads bounded HTTP response bodies instead of waiting for socket EOF, preserves a valid identity across one-off transport errors, and repairs identity bindings on subsequent calls. The CLI now bounds IPC waits and submits agent messages as separate framed payload and Enter writes.
- **Codex MCP spawn and submit reliability** — `agent action=spawn` composes structured `model` with explicit `args`, derives Codex prompt and parser semantics from a direct Codex executable, includes the approval-bypass default for direct commands, and preserves authoritative run-config prompt placement. Wrapper run configs remain untouched by the bypass default and receive an additive validation warning. Structured parameters retain their existing composition, so a caller-supplied model is still appended to wrapper args. Interactive Codex/OpenCode sessions defer the task through the existing ready-screen injection path outside authored run-config argv. Combined MCP `session input` text + Enter now uses the required split-write gap for those prefill-only TUIs instead of leaving text unsubmitted in the composer. Claude's established input path and default spawn argv remain unchanged.
- **Spawned-agent communication bootstrap** — Every MCP-spawned child is now registered server-side with an inbox before prompt delivery. Registered parents and children receive explicit reciprocal addressing, while callers without a bound peer identity get a warning instead of a false bidirectional guarantee. If that caller registers later, existing children and any early lifecycle messages are linked to the new parent identity. Send acknowledgments now distinguish accepted inbox delivery from the optional SSE channel path. Deferred prompts emit a single parent error only if still undelivered after the internal timeout; successful delivery remains silent and requires no polling.
- **Peer messages no longer overwrite partially typed input** — Terminal wake-up injection now requires an idle recipient with an empty composer and no active question or approval. Messages remain queued while the user or agent has draft input; clearing or submitting the composer safely rechecks delivery, while `agent wait` continues to wake directly from the inbox.
- **Peer delivery no longer leaves ghost busy sessions or races blocking waits** — Idle composer claims now roll back only when PTY delivery provably wrote no bytes; partial or ambiguous writes remain conservatively busy and surface `delivery_uncertain` without an automatic duplicate retry. Per-message delivery leases atomically hand each wake-up to either `agent wait` or SSE/PTY delivery, including deadline and cancellation races. SSE delivery reserves the recipient's new task epoch before consumer visibility, restores it only on proven zero delivery, and serializes old-turn idle notification against new submissions.

### Added
- **Names for MCP-spawned agents** — `agent action=spawn` accepts an optional `name`, assigns it to both the peer identity and PTY session before prompt delivery, returns it in the spawn response, and preserves it when the child later auto-binds its MCP connection.
- **Independent PTY color environment** — New PTY sessions no longer inherit a Codex parent's `NO_COLOR`; terminal capability variables remain present, while explicit per-command color flags remain authoritative. MCP `session action=list` now exposes the assigned `display_name` alongside the independent repo-derived `alias`.

## [1.6.1] - 2026-07-15

### Added
- **Dictation live microphone meter** — The floating dictation preview now includes a compact centered spectrum meter whose bars widen outward from the center with your voice, so you can confirm that the selected microphone is receiving speech before the first partial transcription appears.

### Fixed
- **Status bar crash during Claude usage rotation** — The agent badge could crash the app (`undefined is not an object … claudeTicker().priority`) when the Claude usage ticker expired at the exact moment it was being rendered. The badge now uses a scoped match so a mid-render removal can no longer dereference a missing message.
- **Create Branch from a branch whose name contains a slash** — Basing a new branch on a local branch with a slash in its name (e.g. `POC-0001/merge-radar`) no longer fails with `'POC-0001' does not appear to be a git repository`. Such refs are correctly treated as local instead of being mistaken for a remote to fetch.
- **Agents no longer flip idle mid API-retry** — During an API connection-retry loop (e.g. `Unable to connect to API · Retrying · attempt N/M`) the agent's TUI freezes between attempts, which previously looked like completion. The session is now held busy across the retry gap until the agent recovers, the retries stop, or you re-engage.
- **CI auto-heal on partially completed workflows** — A failed job now reaches the branch agent immediately even when sibling jobs keep the overall GitHub Actions workflow running. Failed log lookup or PTY delivery no longer consumes one of the three heal attempts.
- **MCP upstream authentication editor** — Switching an HTTP upstream from Bearer to OAuth now clears the incompatible stored token, persists DCR mode when the client ID is blank, and reconnects with the selected method instead of silently remaining on Bearer.
- **Concurrent settings saves** — Frontend configuration writers now share one serialized load-modify-save queue, preventing overlapping General, Services, and plugin writes from losing each other's fields.
- **MCP bridge returning zero tools after a settings save** — Restarting the remote HTTP server no longer drops the runtime that owns the local Unix-socket MCP listener. Claude and other stdio clients remain connected to TUICommander instead of reporting `connected · no tools` while the web UI still appears healthy.
- **Settings no longer clobber the web-server toggle or global hotkey** — Changing any General setting used to overwrite `config.json` wholesale from a stale in-memory snapshot, silently resetting fields owned by other panels — most visibly turning the Remote Access web server **off** and wiping the **global hotkey** on the next restart. The settings store now uses a load-modify-save (fresh `load_config` → apply only its own fields → `save_config`), matching the Services tab, so `services.*`, `mcp_server_enabled`, and `global_hotkey` are always preserved from disk.

## [1.6.0] - 2026-07-11

### Added
- **DOCX Preview plugin + plugin binary reads** — The external plugin registry now includes `docx-preview`, which previews Word `.docx`/`.dotx` files as Mammoth.js HTML with raw-text fallback and conversion notes. PluginHost also gains `host.readFileBase64()` (IPC + HTTP parity) so file-preview plugins can handle binary formats without abusing UTF-8 reads.

### Fixed
- **Reliable agent busy/idle state** — Agent activity is now movement-based: "if the text above the input area moves, the agent is active". BUSY is latched and kept alive only by actual screen changes (text-equality diffed, so a frozen glyph — a completed-turn summary `✻ Sautéed…`, a `· run /mcp` hint, a HUD progress bar — can never pin a session BUSY), by user submission, and by lifecycle hooks; Claude/Gemini/Aider screen classifiers are prompt-based only, so an idle prompt is always reachable. Codex keeps its presence-based `Working (… esc to interrupt)` detection because its TUI legitimately freezes while a child process runs. Ctrl-C/Escape wait for confirmed interruption; observed hook busy state outranks silence; heuristic-only idle cannot trigger peer-message injection or auto-standby for adapter-backed agents. Manually launched Droid sessions now receive the agent idle threshold.
- **Context menus at viewport edges** — Large context menus and nested submenus now constrain themselves to the visible viewport and scroll when needed instead of opening partly off-screen.
- **AI Review on oversized PRs** — When GitHub refuses to render a PR diff because it exceeds the file cap, AI Review now falls back to a local-clone `git diff` instead of surfacing the raw 406 response.
- **File Browser "go up" in empty folders** — The `..` parent entry now shows even when a subdirectory is empty, so you are never stranded without a way back out.

## [1.5.2] - 2026-07-09

### Added
- **OSC 52 clipboard notice + toggle, and safer suggestion chips** — Clipboard writes emitted by terminal output (OSC 52) now surface a non-blocking "Clipboard updated by &lt;session&gt;" notice, and a new Settings → General → Terminal toggle ("Allow OSC 52 clipboard writes") lets you ignore them entirely. Suggestion chips (OSC 7770 `suggest=`, emittable by any displayed file/log) that contain shell metacharacters are now inserted without an automatic Enter, so a click can never silently execute a spoofed chained/redirected command — the user reviews it first. No provenance gating, so legitimate shell-integration clipboard/suggestion flows are unaffected.
- **"QR for Remote Mobile Connection" command** — A Command Palette entry that pops a large, black-on-white QR code in a dialog: scan it with your phone to open the mobile companion PWA, no typing. Reuses the Settings → Services connect flow (the session token is embedded server-side and never reaches the UI); shows a hint when Remote Access is disabled and a network picker when the machine has multiple IPs.
- **Multiple GitHub accounts (github.com + GitHub Enterprise)** — TUICommander is now account-centric instead of single-account. Add a second github.com account (device flow) or any number of **GitHub Enterprise Server** accounts (paste a Personal Access Token), and bind each workspace repo to the account that should monitor it. A repo with an ambiguous origin (multiple GitHub remotes or matching accounts) surfaces a **binding chooser** instead of silently picking `origin`. Every account gets its own isolated polling, rate-limit budget, viewer identity, and circuit breaker, so a rate limit or auth failure on one account never stalls the others. github.com-only setups are byte-for-byte unchanged — the OAuth device flow, token resolution, and single-batch polling behave exactly as before. Managed under Settings → GitHub → *Additional GitHub Accounts* and *Repository Bindings*.
- **Event-driven multi-agent orchestration (MCP)** — Agents connected over the MCP control surface can coordinate through TUICommander as the hub: discover peers, exchange messages, and receive push-style notifications driven by session events rather than polling.
- **Full browser / PWA / remote HTTP parity** — Git Panel writes, the GitHub panel and auth, AI Chat and the autonomous agent loop, the Claude Usage dashboard, plugin data/lifecycle, provider keyring, filesystem, and terminal reads now all have HTTP/SSE/WS equivalents. The mobile PWA and remote clients can now drive nearly the entire app, not just terminals.
- **Command Palette button in browser mode** — The toolbar exposes the Command Palette directly when running over HTTP/PWA, replacing the hidden desktop-only IDE launcher entry.
- **Merge with pending CI + squash default** — The PR Merge action is available while CI is still running and defaults to *Squash & merge*.
- **GitHub Ops improvement proposals** — The Ops Dashboard can scan a repo for refactor, testing, or performance proposals using the Headless AI slot, then create a GitHub issue only after explicit approval.

### Changed
- **Branch context menu reorganized by usage frequency** — The sidebar branch menu groups the actions you reach for most at the top.
- **Design-system audit — tokens, accessibility, GPU animations** — Canonical CSS token migration (no orphan/aliased variables left), keyboard accessibility (`role`/`tabindex`/Enter–Space) across collapsible headers and clickable rows, progress bars moved to GPU `transform: scaleX()`, and removal of side-stripe accents and mobile glassmorphism. Active/selected states now use a non-layout inset ring, so selecting an item no longer shifts its neighbors. Contributed by @paulovitin (#93).
- **Terminal grid: damage-tracked row diffing** — The PTY→grid `process()` path now diffs only the rows alacritty marks damaged instead of rebuilding and comparing the entire visible screen on every output chunk. Under spinner-heavy/flooding output (hundreds of chunks/sec) this drops the per-chunk cost from O(rows×cols) to O(changed rows). A byte-parity differential test pins the new path to the old full-diff output; the text-equality guard is preserved so no spurious or missed row events reach the parsers (slash-menu, choice-prompt, question detection). Backed by a new independent parse-damage view in our alacritty fork.
- **Per-session PTY event delivery (browser/remote WS)** — Each session's WebSocket handlers now receive parsed/exit/closed events over a dedicated per-session channel instead of every handler subscribing to the global event bus and filtering by id. Under many concurrent sessions with heavy output this removes O(sessions × subscribers) event cloning+matching on the hot path. Wire frames are unchanged; close notifications remain redundantly delivered over `/events` SSE.

### Fixed
- **Codex tab showed idle while working** — Codex freezes its terminal UI while a child process runs (a long `cargo`/`git`), producing no output, so the output-driven busy detection flipped the tab to idle after ~2.5s even though the agent was still working. The idle timer now treats the on-screen `• Working (… esc to interrupt)` status line as a liveness signal and keeps the tab busy until it disappears.
- **Context-menu items dropped + dangling separators** — A regression made every menu item that requested a trailing divider (the File Browser's New File, Paste, Delete, Add to .gitignore) render as *only* a divider, so those items vanished from the menu. Items now always render; a separator on the last item is suppressed so no context menu ends with a dangling divider (affected every menu — sidebar, terminal, file browser, git). The terminal menu also groups Copy and Paste together.
- **SSH tunnel remote forwards** — The tunnel editor now saves Remote forwards with `local_host`/`local_port`, matching the backend schema and preventing Remote forwards from being rejected as malformed Local-forward payloads.
- **Codex spawn reliability + intent parsing** — Hardened Codex CLI launching, intent parsing, and several related UI issues (#100–#104).
- **Browser / PWA mode fixes** — Killed a duplicate "PTY:" tab race, fixed worktree-create routing, wired scroll history and coalesced scroll-to-offset so browser-mode scrolling renders, forwarded the mouse wheel to the app whenever mouse reporting is on, and added `convertFileSrc` to the Tauri shim to stop a PWA crash.
- **iPad / touch input** — Fixed on-screen-keyboard focus (only the focused terminal lifts above the keyboard, anchored to the cursor row), touch-scroll direction, emoji-glyph rendering, and long-press to start drags so sidebar scroll still works.
- **Clipboard consistency** — All copy paths route through the shared `writeClipboard` helper.

## [1.5.1] - 2026-06-26

### Fixed
- **Git Log — expanded commit body overlap** — Expanding a commit in the Git Panel's Log tab no longer lets its (wrapped) body and changed-files list overlap the next row. The expanded section's real height is now measured rather than estimated from a line count that ignored wrapping.
- **Stuck "awaiting input" badge** — A confident interactive prompt (e.g. an agent's "Enter to select" menu) answered via a channel/MCP prompt box instead of a direct keystroke no longer leaves the tab pulsing amber. The badge now also clears once the terminal has been busy (producing output, no re-detection) for a short window; a statically-waiting prompt still keeps the badge.
- **Boot-time unhandled rejection** — Disposing a Tauri event listener that was already unregistered no longer surfaces an "undefined is not an object (listeners[eventId].handlerId)" rejection at startup; the async unlisten path is now swallowed.
- **Dictation docs** — Corrected the documented Windows whisper acceleration (CPU-only, not Vulkan/GPU).

## [1.5.0] - 2026-06-25

### Added
- **Native agent hooks for status (Claude, Gemini, Grok, Codex, OpenCode)** — Opt in per agent in Settings → Agents to drive busy/idle/waiting state from the agent's own hook system instead of output heuristics. Enabling installs small `OSC 7770`-emitting hooks into the agent's native settings format (Claude/Gemini/Codex JSON settings-hooks, Grok own-file, OpenCode plugin); disabling removes only TUIC's entries (sentinel-owned, so your own/wiz hooks are never touched). Instrumented agents report question/approval prompts precisely and suppress heuristic question-detection (the silence-idle crash backstop stays on). macOS/Linux only; Windows keeps heuristics. Default off — byte-for-byte current behavior.
- **Inline git blame in the code editor** — A dim italic "author · relative time · summary" annotation at the end of the editor's active line (GitLens-style), following the cursor over already-loaded blame data. Uncommitted lines show "You · Uncommitted changes". On by default; toggle via the `inline_blame_enabled` config field. External (non-repo) files show no annotation.
- **One-click delete-merged branch cleanup** — The Git Panel's Branches tab shows a broom button (with a count badge) that bulk-deletes local branches already merged into main, behind a confirm dialog listing the targets. Uses safe `git branch -d`, so a stale merged flag can never cause data loss.
- **"Active only" repo filter** — A filter icon in the toolbar (next to the sidebar toggle) hides repositories that have no open terminals. An accent banner at the top of the sidebar shows the shown/total count and offers "Show all". Session-only.
- **Context-menu shortcut keys** — While a context menu is open, pressing an item's shortcut chord (e.g. the branch menu's `M`/`R`/`d`) now fires that item's action directly instead of just closing the menu.
- **Two new built-in themes** — deep-black and minimal-kiwi.
- **Cmd/Ctrl+R reloads a web/preview tab** — When a web or HTML-preview tab is active, the Run shortcut reloads it instead of opening the Run Command dialog.
- **User-prompt markers on the terminal scrollbar** — Green ticks on the scrollbar mark the lines where you entered a command, so you can jump back to an earlier prompt at a glance.
- **Large files up to 250 MB in the code editor** — A dedicated read path raises the editor's file-size ceiling to 250 MB; files beyond the cap are refused up front with a notice instead of freezing the UI while loading.

### Changed
- **Branch merge feedback** — Merging a branch from the Branches tab now surfaces the result explicitly: a conflict error toast on failure, an "Already up to date" toast on a no-op, and a success toast with a one-click "Delete branch" action for the now-merged branch.
- **Readable theme contrast** — Raised muted / bright-black tones across catppuccin-mocha, darksun, delicate-one, nord, solarized-dark, tokyo-night and vscode-light so muted text clears a readable floor. The Appearance terminal preview now picks powerline segment text color by WCAG contrast against the fill instead of the literal ANSI token.
- **Unified PTY command injection** — The Notes "Send to Terminal" action (attached and detached), the mobile command/ideas widgets, agent auto-retry, the git terminal fallback, the CI auto-heal conflict prompt, and the terminal `writeln` API all route through the canonical `sendCommand` helper, so the Enter keypress registers correctly even for Ink-based agents in raw mode.
- **Responsive typing under heavy load (macOS)** — The PTY reader, frame ticker, and keystroke-write threads now run at `USER_INTERACTIVE` QoS, so typing and echo stay fluid while a saturating `cargo build`/compile runs in another pane. Complements the existing renice of PTY child processes.

### Security
- **Deep-link command gating** — `tuic://cmd/{tool}/{action}` deep links now default-deny: only read-only/notify actions run silently, while every other (destructive or unknown) action requires a confirmation dialog — closing previously un-gated paths such as `agent/send` and `session/pause`. A Rust-side backstop rejects `config/save` and `debug/invoke_js` regardless of the frontend. The `session pause`/`resume` MCP actions are now restricted to loopback clients like the other destructive session actions, and remote (TCP) clients get the standard 10 MB cap on the editor file-read routes instead of the 250 MB local cap.

### Fixed
- **No false completion sounds on sleep/wake** — Busy→idle transitions in the grace window after a system wake, and shell-integrated terminals that went busy without a command actually running (OSC 133), no longer fire spurious completion notifications.
- **Terminal stability** — Fixed a stale-read crash when a PTY auto-closes mid-frame, a document-listener leak when a terminal unmounts while subscribing, a layout-forcing read on every scrollbar drag, and a ghost-terminal resurrection from a late OSC 133 flush after removal.
- **Terminal interaction fixes** — Cmd+C no longer copies duplicated text and now unwraps soft-wrapped selections; a stale "awaiting input" badge is cleared when an agent exits back to the shell; and smooth-scroll self-heals canvas drift, snapping to the line when a scroll gesture ends.
- **Git Panel header alignment** — The Branches/Changes/Log/Stashes tab strip no longer reserves a horizontal scrollbar that misaligned the detach/close icons and left dead space; overflowing tabs scroll via vertical wheel/trackpad, and the close button is now an SVG icon matching the detach/reattach controls.
- **macOS dock-icon reopen** — Clicking the dock icon while the main window is minimized now restores it, even when a detached panel window is open (which previously suppressed the default un-minimize).
- **Resilient git operations** — Stale `.git/index.lock` files left by crashed processes are reclaimed on size+age thresholds; branch-switch failures show the full git output and offer Retry on recoverable lock contention; concurrent confirmation dialogs queue instead of being silently dropped; rapid branch selection is serialized so it can't duplicate terminals.
- **PR check status accuracy** — The PR detail popover no longer lists duplicate checks when a workflow re-runs (deduped to the newest run per name, matching the summary counts); `ACTION_REQUIRED` checks now count as failed so a PR blocked by a gate no longer renders as all-green; and the detail query fetches up to 100 checks to stay consistent with the summary tally.
- **MCP agent grid streaming** — Agent sessions spawned over MCP now register their grid watch channel and a terminal alias, so `format=grid` WebSocket streaming works.
- **MCP OAuth refresh tokens** — Authorization requests now include `offline_access`, so upstreams issue a refresh token instead of silently dropping to a re-auth prompt after the access token expires.
- **Binary terminal output** — The UTF-8 read buffer decodes iteratively (no reader-thread stack overflow on large binary reads), and absolute scrollback line reads return the correct rows.
- **AI Chat** — A lagging event stream no longer wedges the chat spinner; completion and error events still arrive.

## [1.4.2] - 2026-06-13

### Added
- **Nested terminal tabs** (#85) — Optional setting (Appearance ▸ Tabs, default off) that shows a branch's open terminals as a collapsible list under its sidebar row when the branch has more than one terminal, each with a status dot; clicking a sub-item switches to that terminal.

### Changed
- **Consistent HTML-preview search** — Find-in-page in the Preview tab's HTML view now uses the same SearchBar pill as the editor, diff, terminal and markdown views (with case/regex/whole-word toggles and a match counter), instead of a bespoke in-iframe overlay. The parent drives the iframe over a postMessage bridge; plugin panels keep their own overlay search.

### Fixed
- **Markdown search scrollbar ticks** — Find-in-page in the markdown view now shows the same match ticks on the scrollbar as the diff and editor views.
- **Approve button on your own PR** — The PR Approve button no longer briefly appears on your own pull requests before your GitHub identity has loaded (which GitHub rejects with a 422).
- **Branch indicator after fetch/rebase** — A momentarily-unreadable `.git/HEAD` (during a fetch, rebase or gc) no longer suppresses the next real branch-change refresh in the sidebar.
- **MCP upstream reconnection** — Fixed a rare crash when an OAuth upstream finished authenticating while being disconnected; upstreams added at runtime now reliably appear in the tool list, and a failed auto-connect no longer stalls the first tool listing.
- **Audio output device errors** are now logged instead of silently showing an empty device list.
- **Accessibility** — Terminal tab lists in the sidebar expose correct ARIA roles to screen readers.

## [1.4.0] - 2026-06-09

### Added
- **Native-feel smooth scrolling** — The terminal now scrolls with momentum and a draggable scrollbar, with selection highlight preserved across the animation.
- **Editor change-overview ruler** — VS Code-style colored ticks on the editor's scrollbar mark added/modified/deleted lines, fed by the same git-gutter data (no second diff parse).
- **Extended thinking in AI Chat** — Claude Opus 4.7+ reasoning is surfaced live in the chat panel.
- **Custom "Open in…" launchers** (#71) — Define your own editor/tool launch commands; iTerm2 and Tower are added as built-in launchers.
- **Event-driven smart prompts** — Repo watchers fire smart prompts on PR-pushed / PR-opened events behind an idle gate, instead of polling.
- **Markdown panel** — A dedicated markdown panel with refreshed keyboard shortcuts.
- **Sidebar "Create Branch"** — A Create Branch action with a condensed "Branch ›" submenu.
- **Faster terminal navigation** — Keybindings to return to the last terminal and jump to the next terminal awaiting input; the shortcuts panel now lists every canonical action.
- **Inline review comments on markdown ("tweaks")** — Attach review comments to any passage in a rendered markdown file; they're highlighted in place and stored inside the `.md` source as invisible HTML-comment markers that AI agents can read and apply.
- **Cmd/Ctrl+hover go-to-definition affordance** — Holding Cmd (macOS) / Ctrl underlines the symbol under the cursor in the code editor as a Cmd+Click affordance.
- **Cycle All Tab Types** (#58) — Optional setting (Appearance, default off) to let next/prev-tab cycle file/diff/markdown/editor tabs alongside terminals.
- **Right-click menu on terminal links** (#57) — Right-clicking a detected file path or URL offers Open and Copy link; single left-click still opens instantly.
- **JetBrains IDE family in the launcher** (#70) — IntelliJ IDEA, PyCharm, WebStorm, GoLand, CLion, PhpStorm, RubyMine, Rider, DataGrip, RustRover, Android Studio and Fleet are selectable as the default IDE and in "Open in…", launched with `--line`/`--column` goto.

### Changed
- **In-process git reads (gix)** — Branch detail, commit log/graph, ahead/behind, worktree paths, status counts, diff stats and blame now run through an in-process `gix` backend behind a GitReads port with a coalescing TTL cache, cutting git subprocesses and file-descriptor pressure. Narrow edge cases (sparse-checkout/submodule status, staged/commit diffs, renamed-file blame) fall back to the git CLI inside the adapter.
- **Diff & editor performance** (#020) — The diff parser moved to Rust; multi-file diffs and PR views are virtualized (only on-screen sections mount) and the editor's disk poll stat-gates before re-reading, keeping large diffs and long sessions responsive.
- **Commit graph** — Lane starts are marked and per-frame canvas reallocation was removed.
- **Error Log severity threshold** (#69) — Selecting a level shows that level and everything more severe (e.g. Warn shows Warn + Error), with a tooltip describing the range.

### Fixed
- **Readable terminal text on light themes** (#80) — The default foreground read an undefined CSS variable and fell back to gray; it now reads the theme's foreground color.
- **Consistent New Tab** (#81) — Cmd+T, the command palette, and File ▸ New Tab now route through the same handler.
- **macOS press-and-hold** (#79) — The accent-picker popup no longer hijacks key-repeat in the terminal.
- **Terminal interaction** — Right-click link menu works under mouse reporting, Cmd/Ctrl+C copies, and menu-bar Copy/Paste route to the focused terminal.
- **Freeze detection** — The freeze detector no longer reports paint jank or system sleep as UI freezes.
- **File browser** — Cross-repo copy/paste and keyboard focus fixed.
- **Shell & CLI** — The `tuic` sidecar resolves next to the executable (closes #52); zsh `compinit` runs correctly when the ZDOTDIR trick is skipped.
- **Worktrees** — Worktree-add failures are classified and fail loudly instead of creating phantom entries.

### Community
- [@jajugoguma](https://github.com/jajugoguma) — fixed terminal text being unreadable on light themes (#80)
- [@jklap](https://github.com/jklap) — added release-version checking to the macOS `install.sh` (#75)

## [1.2.11-nightly] - 2026-06-02

### Fixed
- **False completion sounds on wake (sleep/lid reopen)** — The silence timer's sleep-wake guard measured the inter-tick gap with `Instant` (monotonic), but on macOS `Instant` does not advance while the system is asleep, so the guard never fired and the wall-clock jump triggered a false busy→idle completion sound on every terminal. The gap is now measured against the same wall clock the idle decision uses.
- **Sleep counted as UI freezes** — The frontend freeze detector logged multi-minute "UI freeze" gaps on every lid reopen (RAF pauses during sleep). Gaps over 10s are now treated as system sleep and skipped, so the freeze count and logs reflect only real main-thread stalls.

## [1.2.10-nightly] - 2026-05-30

### Added
- **Full commit message body in expanded log view** — Expanding a commit in the Git Panel's Log tab now shows the complete multi-line commit message body below the subject; the subject is no longer truncated when expanded. Backed by a new `body` field on `CommitLogEntry`.

### Changed
- **GitHub OAuth scope reduced to `repo`** — Device Flow login no longer requests `read:org`. TUIC never calls any org/team/membership endpoint; access to org-owned private repos comes from `repo` + per-org SAML SSO authorization.
- **Bounded monitoring git fan-out** — Background repo-monitoring refreshes (`get_repo_summary`, `get_repo_structure`, `get_repo_diff_stats`) now share a concurrency semaphore (max 8 concurrent refreshes), so a `repo-changed` burst across many registered repos can't spike concurrent git subprocesses past the FD limit (EMFILE) or storm the main thread with IPC. Operational git (commit/push/stage/checkout/diff-on-click) is never throttled.
- **Faster grid-frame stuck recovery** — The stuck grid-frame back-off was shortened from 5s to 1s (chunked, respecting the running ticker) so the terminal recovers more quickly after a WebView JS-thread stall.

### Fixed
- **Raised file-descriptor soft limit at startup** — macOS launchd hands GUI apps a soft `RLIMIT_NOFILE` of 256; TUIC now raises it to 65536 at startup, preventing EMFILE errors during git fan-out bursts.
- **Dead terminal tabs no longer show green** — On PTY exit, the tab's shell state is now set to `exited` (it was left `idle` with a null session ID), so closed/dead tabs render the correct grey indicator instead of a green "active" dot.

## [1.2.9-nightly] - 2026-05-29

### Added
- **In-iframe Cmd/Ctrl+F search** — HTML previews and plugin panels now support find-in-page via an injected search overlay.
- **UI freeze detector** — A RAF-loop watchdog records main-thread stalls for diagnostics.
- **Programmatic main-window recovery** — If the window config is missing (bad edit/merge), the main window is now created programmatically so the app never starts headless.

### Fixed
- **Finder → File Browser drop coordinates (macOS Retina)** — Tauri reports drag-drop positions in logical (CSS) pixels on macOS; dividing by `devicePixelRatio` halved them on Retina and routed drops to the terminal behind the panel. Coordinates are now correct per-platform.
- **Duplicate plugin reload on Cmd/Ctrl+R** — The SDK and search scripts both posted `tuic:reload-request`, double-reloading plugin iframes. Deduplicated to a single handler.
- **Cross-platform release build** — Guarded macOS-only window-builder methods (`hidden_title`, `title_bar_style`) behind `cfg(target_os = "macos")` so Linux and Windows builds compile.

## [1.2.8-nightly] - 2026-05-29

### Added
- **Worktree setup scripts** — All three worktree creation paths (MCP `repo action=worktree_create`, HTTP `POST /worktrees`, HTTP `POST /sessions/worktree`) now resolve and execute the configured `setup_script` (per-repo override > global default) after creating the worktree. Result or error returned in the response as `setup_script` / `setup_script_error`.
- **Worktree-created event emission** — `worktree-created` Tauri event and `AppEvent::WorktreeCreated` event bus message now emitted from all three worktree creation paths (MCP, HTTP worktree, HTTP session+worktree), enabling frontend switch prompts.
- **AI Chat FileSandbox auto-init** — `run_conversation` now creates a `FileSandbox` from the session's CWD before tool dispatch, so file tools (`list_files`, `read_file`, etc.) work without a prior explicit sandbox setup.

### Fixed
- **IME candidate window positioning** — Hidden input element now tracks the terminal cursor position so East Asian IME candidate windows (Chinese Pinyin, Japanese, Korean) appear near the cursor instead of at the top-left corner of the screen. Also adds `compositionstart` handler for accurate position at composition onset. ([#42](https://github.com/sstraus/tuicommander/issues/42))
- **Git diff crash on deleted files** — `get_file_diff` no longer attempts `--no-index` for files deleted from disk, falling through to standard `git diff` which reads from the index.
- **Worktree stale directory** — Stale worktree directories now read the actual HEAD instead of echoing the originally requested branch; concurrent removal prevented via reentrancy guard. ([#47](https://github.com/sstraus/tuicommander/pull/47))

## [1.2.6-nightly] - 2026-05-25

### Added
- **Command block system** — Terminal output is segmented into command blocks (one per prompt+output cycle). Features include: semantic scrollbar marks with color-coded indicators, block timestamp overlay (hold `Ctrl+Cmd`), gutter click to select entire block output, block folding with `Cmd+Shift+.` toggle, block-scoped search with `Cmd+Shift+B` toggle, block navigation with `Cmd+Shift+Up/Down`, cap at 500 blocks per session (oldest evicted), and OSC 7770;block= agent-emitted block markers. Settings at `Settings > Terminal > Blocks`.
- **Heuristic agent-block detection** — Claude Code tool calls (`⏺ ToolName(args)`) are now detected heuristically and synthesized into AgentBlock start/end events, so the block system works without CC emitting OSC 7770 sequences.
- **Generators modal** — Secure value generators accessible from the command palette (`open-generators`). Generates: Password, UUID v4, UUID v7, ULID, CUID2, JWT Secret, TOTP Secret, Nano ID, Slug, Ed25519 Key Pair. All generation happens in the Rust backend via `ring` crate.
- **Process stats & monitor** — New MCP session action `process_stats` and HTTP routes (`/process/stats`, `/process/monitor`) returning CPU% and RSS memory for TUIC and all child process trees. The monitor route serves a self-contained HTML dashboard.
- **App logger extra fields** — Tracing events now capture all extra fields (beyond `message` and `source`) as a JSON `data` column, making structured logging queryable via the `/logs` endpoint.
- **Auto-standby** — SIGSTOP entire PTY process groups after configurable N minutes of being both unfocused and idle. SIGCONT on tab focus or agent message arrival. Settings at `Settings > General > Auto-Standby Timeout` (default 5 min, 0 = disabled). Pause badge in tab bar.
- **ANSI colors in markdown code blocks** — Code fences containing ANSI escape sequences are now colorized using `ansi-to-html` instead of being stripped.
- **Dormant repo throttling** — Cold repos (no active terminals) get 15s watcher debounce (vs 1.5s) and GitHub polling every ~10min with per-path jitter. Switching to a cold repo triggers immediate data refresh. New `set_hot_repos` command and `PUT /watchers/hot-repos` endpoint.
- **File browser intra-tree drag & drop** — Drag files and folders between directories within the file browser tree. Uses `renamePath` for the actual move.
- **Expanded menu bar** — New File, Find in Content, Clear Scrollback, Refresh Terminal, Maximize/Restore Pane, Focus Mode, Zoom All Terminals, File Browser, Outline, AI Chat, Compose, Global Workspace, Content Search, SSH Tunnels, Process Manager.
- **`prefers-reduced-motion` support** — Global CSS media query disables animations and transitions for users who prefer reduced motion.

### Changed
- **GitHub polling: updated_at change detection** — Replaced ETag-based HTTP caching with `updated_at` timestamp comparison, fixing stale data when GitHub CDN caches return 304 on changed content.
- **GitHub module split** — Extracted `github_debug` module for API debug logging. Fixed route prefix (`github` → `github-poller`). Removed dead Tauri commands.
- **PTY write error handling** — PTY writer `write_all`/`flush` failures are now logged via `tracing::warn` instead of silently ignored.
- **Session write tracing** — `write_pty` slash_mode logging downgraded from `info` to `trace` to reduce log noise.
- **Panel unmounting** — Outline, References, AiTriage, and Activity Dashboard panels now unmount when closed, releasing memos/subscriptions.
- **CanvasTerminal visibility** — Hidden terminals shrink canvas to 1x1px and clear caches. Cursor hidden when terminal is unfocused.
- **Dev build profile** — `[profile.dev]` opt-level=1 with dependencies at opt-level=2 for faster dev builds.

### Fixed
- **Idle keepalive spinner detection** — Tool progress spinners (◐◑◒◓) now detected for CC idle keepalive, preventing false idle transitions during tool execution.
- **MCP default pinned=false** — MCP-created tabs no longer default to pinned, preventing unintended tab persistence across branch switches.
- **Build: cfg-gate desktop modules** — Desktop-only modules properly gated for `tuic-remote` and agent-only builds.
- **CI: check-remote job** — New CI job catches missing `cfg(desktop)` gates before they break remote builds.
- **Block timestamp overlap** — `paintBlockTimestamps` now skips labels that would overlap vertically, preventing consecutive close prompts from rendering on top of each other.
- **Search scrollbar marks** — Orange markers for search match positions in the scrollbar, de-duplicated by pixel row, with cache key tied to search state.
- **Plugin watcher spurious reload** (#43) — Watcher now filters by `EventKind` (only Create/Modify(Data)/Modify(Name)/Remove), ignoring access/metadata events that caused ~1s flash loops on some Linux configurations. Disabled plugins are skipped entirely (zero IPC, zero store updates).
- **ContentIndex rebuild storm** — 60-second cooldown between consecutive index rebuilds for the same repo.
- **Memory caps** — Tool calls capped at 500, activity items at 500, PR notifications at 200 to prevent unbounded memory growth in long sessions.

## [1.2.3-nightly] - 2026-05-19

### Added
- **Tab ordering modes** — New Appearance setting with 3 modes: "Grouped by Type" (default, current behavior), "Terminals First" (terminals grouped left, non-terminals freely interleaved), and "Free" (any tab draggable to any position). Settings > Appearance > Tabs.

### Fixed
- **Clipboard soft-wrap** — Copying text from terminal no longer inserts spurious newlines at soft-wrap boundaries. The `WRAPLINE` flag is now respected during text extraction.

## [1.2.2-nightly] - 2026-05-13

### Added
- **MCP panel screenshot** — MCP agents can capture plugin panel content as WebP images via `ui(action=screenshot, id=<pluginId>)`. Enables agents to visually verify rendered HTML dashboards.
- **Iframe keyboard shortcut forwarding** — TUIC keyboard shortcuts now work when an iframe (plugin panel, HTML preview) has focus. A key forwarder re-dispatches matching shortcut events to the parent document.
- **Bracketed paste mode** — Terminal paste now respects the application's bracketed paste mode flag. Escape sequences are only wrapped when the terminal app has activated bracketed paste, fixing raw escape bytes leaking into apps like `psql` password prompts.
- **Git log time-of-day** — Commits within 7 days now show "1d ago · 14:32" instead of just "1d ago". Hover shows the full timestamp. Helps distinguish same-day commits when deciding what to revert.
- **Terminal text selection API** — New `terminal_get_selection_text` Tauri command extracts text from a row/column range in the terminal grid.
- **Double-click word selection** — Double-clicking in the terminal now includes hyphens (`-`) and underscores (`_`) in word boundaries, matching common shell identifiers.
- **Preview tab Edit button** — Preview tab header now has an Edit button (pencil icon) that opens the file in the built-in code editor.
- **Native drag to external apps** — Drag files from the File Browser to Finder, email clients, and other external applications using OS-level drag via `tauri-plugin-drag`.
- **Mermaid diagram rendering** — Fenced ` ```mermaid ` code blocks in markdown tabs are rendered as interactive SVG diagrams. Mermaid.js is lazy-loaded on first use with dark theme and strict security.
- **Group park/unpark** — Park or unpark all repositories in a sidebar group at once via context menu or command palette.
- **Status bar pulse animation** — Status messages (e.g., "Copied to clipboard") flash with a single 600ms color pulse to attract attention.
- **Per-repo PR visibility filters** — Override global draft/conflicting/CI-failing PR filter settings per repository. Tri-state toggle (Show / Default / Hide) in repo settings under "PR Visibility".
- **TriStateToggle component** — Reusable 3-position toggle (hide / default / show) matching existing pill-switch style, used for per-repo PR filter overrides.
- **`terminal_hyperlink_span`** — New Tauri command that returns the full contiguous span of an OSC 8 hyperlink at a given cell, enabling correct hover underlines across the entire link.

### Fixed
- **Dictation to CanvasTerminal** — Transcribed text from dictation is now correctly routed to the PTY when using CanvasTerminal, instead of silently dropping.
- **Notes panel font size** — Notes panel text, empty state, and input aligned to `--font-sm` (12px) to match GitPanel and other side panels.
- **Compose panel text persistence** — Text in the compose panel is preserved when closing and reopening the panel, instead of being lost.
- **External API hidden from agent menu** — The "External API" entry no longer appears in the "Add Agent" sidebar submenu since it's not a CLI agent.
- **Terminal scroll-to-bottom on click** — Clicking in a scrolled-up terminal no longer snaps to bottom. Mouse events (SGR reports, focus/blur) now use `writePtyNoScroll()` which writes to the PTY without resetting scroll position.
- **OSC 8 hyperlink hover underline** — Hover underline now spans the full link instead of a single character, using the new `terminal_hyperlink_span` backend API.
- **OSC 8 `file://` URI links** — Clicking `file:///path` links now correctly opens the file by stripping the `file://` prefix before path resolution.
- **OSC 8 tilde path resolution** — OSC 8 hyperlinks with `~/` paths now resolve through `resolve_terminal_path`, expanding the home directory before opening.
- **Offscreen selection copy** — Copying terminal text that extends beyond the visible viewport now delegates to the backend, which has full scrollback access. Previously, offscreen rows were silently dropped.
- **Auto-heal CI toggle style** — Replaced native HTML checkbox with pill-switch toggle matching the CI check item row style (proper padding, hover, alignment).
- **Vitest localStorage shim** — Test setup now handles `localStorage` being fully undefined (not just missing `.clear()`), fixing 524 test failures in environments without `--localstorage-file`.

### Changed
- **Warp agent type removed** — Warp as an AI agent type has been removed from the agent configuration, detection, and documentation. Warp as a terminal application (Open in Warp) remains supported.
- **OpenCode env override** — OpenCode agent now supports `OPENCODE_BIN` environment variable to override binary detection.
- **CSS modules migration** — Migrated QuitDialog, Dropdown, StatusBadge, ZoomIndicator, PanelResizeHandle, TerminalArea, and StatusBar from global CSS classes to scoped CSS modules. ~470 lines of dead global CSS removed.
- **Markdown CSS extraction** — All `#markdown-content` styles moved from the monolithic `styles.css` to a dedicated `markdown-content.css` file next to ContentRenderer. Dead CSS sections cleaned from styles.css (~200 lines removed).
- **Cell width rounding** — `measureFont()` now uses `Math.round()` instead of `Math.ceil()` for cell width calculation, producing tighter character spacing.

### Community
- [@paulovitin](https://github.com/paulovitin) — fix git worktree hook path resolution (#36)
- [@paulovitin](https://github.com/paulovitin) — close orphan worktree terminals on removal (#37)
- [@paulovitin](https://github.com/paulovitin) — replace RSA with direct ECDSA for key exchange (#38)
- [@paulovitin](https://github.com/paulovitin) — extract `nextDefaultName()` to eliminate tab naming duplication (#35)
- [@paulovitin](https://github.com/paulovitin) — PR visibility filters + viewer PR guarantee (#34)
- [@paulovitin](https://github.com/paulovitin) — fix zsh compinit with ZDOTDIR trick (#32)

## [1.2.0] - 2026-05-10

### Added
- **SSH tunnel manager + remote connections** — Full remote access layer: SSH tunnel supervision with auto-reconnect, slim `tuicommander-remote` headless binary for remote machines, and desktop connection manager UI. Includes protocol versioning, health checks, token rotation, TLS configuration, and rate-limited auth.
- **CSV/TSV/PSV/SSV file preview plugin** — Opening tabular data files (.csv, .tsv, .psv, .ssv) in the file browser shows a sortable HTML table with sticky headers, rainbow column tinting, and an "Edit" button to open in CodeMirror. Plugin API: `host.registerFilePreview()` and `host.openEditorTab()` with new `"ui:file-preview"` capability.
- **"What's New" dialog** — AI-generated release notes shown once after stable version updates, with community contributor attribution. `make bump` now auto-generates notes via Claude CLI with interactive approval.
- **Nightly rolling changelog** — CI generates changelog from git log since last stable tag for nightly releases.
- **AI Triage feature flag** — AI-powered diff triage is now an experimental sub-feature that can be independently toggled under Settings > General > Experimental Features.
- **AI Watchers feature flag** — Terminal watchers are now an experimental sub-feature with independent toggle. The watcher toolbar button is hidden when disabled.
- **Watcher cooldown field** — Configurable minimum seconds between consecutive watcher fires, with a `?` tooltip explaining the setting.
- **Reusable settings components** — Extracted `SettingToggle`, `SettingSelect`, `SettingSlider`, `SettingInput` to reduce duplication across all settings tabs.
- **AI Prompts save/revert** — Explicit Save and Revert to Default buttons replace the implicit on-blur auto-save behavior.
- **Code editor enhancements** — Undo/redo history, code folding, auto-close brackets, scroll past end, block selection (Alt+drag), drop cursor, special character highlighting, and CSS color preview swatches (`@replit/codemirror-css-color-picker`).
- **Blog post: beta features tour** — Overview of SSH tunnels, tuicommander-remote, AI Triage, AI Watchers, and AI Chat with instructions to enable and a call for feedback.

### Fixed
- **GitHub badge always visible** — Sidebar GitHub badge now hidden correctly without `:has()` CSS support.
- **Tab URL resolution** — Plugin tabs with `file://` URLs resolved via IPC instead of direct iframe src. MCP session root used for repo-scoped tab URLs.
- **Watcher session ID mismatch** — Watcher attach was passing frontend tab IDs instead of PTY session UUIDs, causing watchers to never trigger. Now correctly uses the PTY session UUID.
- **Watcher update validation** — `update_rule` now delegates to `validate_rule` after applying partial updates, eliminating duplicated inline checks and inconsistent error messages.
- **Search input autocorrect** — Disabled `autocomplete`, `autocorrect`, and `spellcheck` on all search/filter inputs (11 components). macOS WebKit was autocorrecting search queries.
- **Dead-key composition on macOS** — Fixed dead-key input (accents, quotes) not working in macOS WKWebView terminals. ([#31](https://github.com/sstraus/tuicommander/pull/31) by [@paulovitin](https://github.com/paulovitin))

### Community
- [@paulovitin](https://github.com/paulovitin) — dead-key composition fix (#31)

## [1.1.3] - 2026-05-06

### Added
- **Cached git helpers for MCP** — `get_repo_info_cached`, `get_github_status_cached`, `get_worktree_paths_cached` avoid redundant git subprocess spawns in synchronous MCP handlers.
- **Content index in-flight guard** — `DashSet`-based dedup prevents concurrent index rebuilds for the same repo on rapid `RepoChanged` events.
- **Worktree switch agent notification** — When an agent is running, worktree switch dialog offers "Move & Notify" which reassigns the terminal to the new branch and sends a message to the agent instead of blindly `cd`-ing.

### Fixed
- **Terminal search broken** — `canvasTerminalRef` in `Terminal.tsx` was a plain `let` variable, invisible to SolidJS reactivity. `TerminalSearch` always saw `undefined` and silently returned no results. Converted to `createSignal`.
- **Worktree `git worktree prune`** — Removed automatic prune from `get_worktree_paths` (was running on every call, including cached paths; prune is a write operation that shouldn't happen in a read path).

## [1.1.2] - 2026-05-06

### Added
- **Contributing guide** — `CONTRIBUTING.md` with test requirements, quality gates, PR guidelines, and common rejection reasons.
- **Parallel GitHub ETag filtering** — `filter_changed_repos` now fires all ETag requests concurrently via `join_all`, reducing poll latency for multi-repo setups.
- **Browser-mode dictation routes** — HTTP endpoint mappings for dictation, notification sound, relay status, update channel, and `detect_all_agent_binaries`. Dictation settings tab hidden in browser mode.
- **Terminal link underlines** — Detected links always show dashed underlines; solid underline on hover.

### Changed
- **Scroll reverted to progressive acceleration** — Replaced inertia-based scrolling with previous progressive acceleration approach.

### Fixed
- **`has_custom_settings()` completeness** — Now includes `mcp_upstreams` and `branch_labels` fields, preventing premature config pruning.
- **`remove_branch_label` silent failure** — Save errors now logged via `tracing::warn!` instead of being silently dropped.
- **GitHub ETag error logging** — Network errors during ETag checks now logged via `tracing::debug!` for debugging.
- **Branch label cleanup on worktree deletion** — Frontend store now clears the label when a worktree is removed, preventing stale labels.
- **Link detection regex sharing** — `checkLinksAtRow` hover path reuses hoisted regex constants instead of allocating new instances per call.
- **GitHub poller clippy fixes** — Replaced manual `% == 0` with `is_multiple_of()`, extracted `PollMutableState` struct to reduce `poll_batch` argument count.

## [1.1.1] - 2026-05-05

### Added
- **CLI companion (`tuic`)** — Standalone sidecar binary for controlling TUICommander from the terminal. Supports file opening with goto (`tuic file.rs:42`), session management (ls/new/kill/send), agent orchestration (spawn/ls/send), and tmux compatibility mode (`tuic alias`). First-run install prompt on app launch; install/uninstall from Settings > General. Auto-updates on startup.
- **Scrollback reflow setting** — New `scrollbackReflow` option (Settings > General) enables history-only reflow on column resize. Keeps scrollback readable when side panels narrow the terminal, without affecting cursor-addressed TUIs on the visible screen. Backed by new `ReflowMode::HistoryOnly` in the alacritty grid fork.
- **Delta cursor for MCP read tools** — `session action=output`, `read_screen`, and `drive_agent` now return a `cursor` field. Pass `since_cursor` on subsequent calls to receive only new scrollback lines, avoiding full re-reads.
- **`drive_agent` MCP tool** — Atomic send→wait→read operation for external agents. Sends a command, waits for idle/pattern match, returns screen + shell state + cursor in a single call.
- **Session aliases** — Human-friendly aliases for terminal sessions derived from repo directory name (e.g. `tuicommander` → `tc-1`). All `ai_terminal_*` tools accept aliases in place of UUIDs. Visible in tab tooltips and `list_sessions` output. Counters reset on app restart.
- **AI Prompts editor** — Customizable system prompts for AI services (starting with Diff Triage). Collapsible section in Settings > Agents with textarea, "Modified" indicator, and "Reset to Default" button. Prompts stored in `ai-prompts.json`, exposed via MCP (`config` tool: `list_ai_prompts`, `load_ai_prompt`, `save_ai_prompt`). Smart prompts also exposed via MCP (`list_prompts`, `load_prompt`, `save_prompt`).
- **PR context variables** — Extracted `prContextVariables()` utility for reuse across SmartButtonStrip in PR detail popover and GitHub panel sidebar.
- **Plugin tab "Open in Browser"** — Right-click context menu on plugin panel tabs now includes "Open in Browser" action.
- **New tips** — Three new tips for the `tuic` CLI (general, tmux alias, file open).

### Changed
- **Editor tabs: worktree-aware fsRoot** — `EditorTabData` now carries a separate `fsRoot` field for file I/O, distinct from the canonical `repoPath`. Fixes file reads in git worktrees where the on-disk path differs from the repo root.
- **GitHub poller interval** — Base polling interval increased from 30s to 60s; cache TTL aligned. Reduces API call volume.
- **MCP GitHub tools use poller cache** — `prs` and `status` actions read from the poller's cached PR data instead of making live GitHub API calls, eliminating fan-out requests.
- **IDE launcher: open -a fallback on macOS** — `open_in_app` for VS Code, Cursor, and Windsurf now falls back to `open -a <App>` when the CLI binary isn't in PATH, using a shared `goto_editor_cmd()` helper (DRY refactor).
- **IDE launcher hover CSS** — Fixed hover style applying to disabled split buttons.
- **Sidecar builder** — `build-sidecar.mjs` now builds multiple sidecars (tuic-bridge + tuic CLI), with incremental skip when source hasn't changed.
- **Terminal touch: pixel-based momentum scrolling** — Touch scroll now uses pixel-level accumulation with velocity-based momentum and friction, matching native feel. Replaces line-granularity scroll.
- **Canvas terminal: 6px left gutter** — Added a left gutter for error markers and visual breathing room, with proper coordinate adjustments for mouse position, selection, and painting.
- **Canvas terminal: per-glyph rendering** — Replaced ligature-batched `fillText` runs with per-glyph rendering. Eliminates sub-pixel cursor drift on long lines caused by `Math.ceil` cell width accumulation. Removed PUA special-case (Nerd Font icons now render via normal path).
- **Canvas terminal: progressive scroll acceleration** — Wheel and touch scroll now use pixel accumulation with progressive acceleration. First screenful is damped (0.5x), then ramps up. Prevents scroll overshoot at start while allowing fast scrolling.
- **Alt-screen recovery** — Agent→shell transition now uses `terminal_exit_alt_screen` IPC (display-side injection) instead of writing escape sequences to PTY stdin, preventing leaked input.
- **VtLogBuffer: alt-screen query + history reflow** — Added `is_alternate_screen()` and `set_reflow_history()` methods to VtLogBuffer for display-side alt-screen detection and history-only reflow configuration.

### Fixed
- **OSC 9;4 progress: last match wins** — `parse_osc94` now uses `captures_iter().last()` to report the most recent progress value when multiple OSC 9;4 sequences arrive in a single PTY chunk.
- **Clipboard status message restored** — `copySelection()` in CanvasTerminal now shows "Copied to clipboard" / "Copy failed" in the status bar, lost during xterm→canvas migration.
- **Cargo config** — Fixed `term.progress = true` placed under `[env]` section (invalid), moved to `[term]` section as `progress.term-integration = true`.
- **Terminal.tsx disposal guards** — Added `disposed` checks in `handlePtyData`, `handleParsedEvent`, `onData`, OSC 133, and title listeners to prevent updates after component unmount.
- **Collapsible if (clippy)** — Collapsed nested `if` statements in PTY ACK flush path.
- **MCP `load_prompt` response shape** — Fixed `to_json_or_error(Ok::<_, String>(...))` wrapping response in `{"Ok": {...}}` instead of flat fields.
- **MCP `save_ai_prompt` partial save** — Changed from constructing a fresh `AiPromptsConfig` to load-modify-save pattern, preventing future field wipe when new services are added.
- **Enrichment settings: duplicate label** — Removed duplicate "Enrichment" label rendered by both parent group and `SlotRow` component. Added `showLabel` prop to `SlotRow`.
- **Enrichment hint visibility** — "Rate-limited to ~10/min" hint now only shows when enrichment is toggled on.
- **CSP connect-src** — Added `plugin:` scheme to `connect-src` directive for Tauri plugin fetch requests.

## [1.1.0] - 2026-05-04

### Added
- **Provider Registry** — Centralized multi-provider configuration system. Define providers (Anthropic, OpenAI, OpenRouter, Ollama, custom OpenAI-compatible) with per-provider API keys and model lists. Slot resolver maps logical slots (`headless`, `chat`, `triage`) to concrete provider+model pairs with a fallback chain. Legacy `ai-chat-config.json` settings auto-migrated to `providers.json` on first load. New `Credential::Provider` variant stores keys in OS keyring. Settings > Providers tab with full CRUD UI for providers, models, and slot assignments. Rust consumers (`ai_chat`, `ai_agent`, `headless`, `triage`) resolve models via the registry instead of reading config directly.
- **AI Diff Triage** — Holistic LLM-powered diff review panel. Shows `git diff` changes grouped by file with progressive loading. Heuristic pre-classification (formatting, rename, test, config) runs locally before sending to the LLM. Multi-turn conversation via `TriageSession` struct allows follow-up questions about specific findings. Diff button on individual findings opens the relevant file diff. `classify_multi_turn` wired into `run_diff_triage` with refresh support from the frontend.
- **Scrollback History Overlay** — Experimental read-only overlay for viewing full terminal scrollback beyond the visible buffer. Gated behind `scrollHistoryEnabled` settings flag. Built with LogSpan ANSI reconstruction from `VtLogBuffer`. Features: selection with auto-copy, `::selection` highlight, `Cmd+F` search with match highlighting, theme-synced ANSI CSS variables, grid-aligned positioning.
- **Generic detachable panel system** — Any panel can be detached to a separate window via `open_panel_window` Rust command. Two-tier sync: self-sufficient panels call Rust directly, projection panels receive state snapshots via `emitTo`. Panel adapters define per-panel serialization, actions, and components. Shared `PanelWindowControls` component replaces per-panel detach/close buttons. Generic lifecycle functions (`togglePanel`, `detachPanel`, `reattachPanel`) replace per-panel callsites.
- **Activity Dashboard detach** — Detach button in Activity Dashboard header and "Open Activity Dashboard in separate window" Command Palette entry. Live state sync at 1 Hz via PanelSyncProvider/Receiver.
- **Git Panel detach** — Git Panel can now be detached to a separate window via the panel header button or Command Palette.
- **Tab detach** — Right-click any tab → "Detach to Window" opens it in a floating OS window. PTY session stays alive; closing the floating window returns the tab to the main window.
- **GitHub PR/issues polling migrated to Rust** — Background PR and issues polling moved from TypeScript intervals to the Rust backend for reliability and lower overhead.
- **GitHub API rate limit optimization** — Smarter API call batching to reduce rate limit consumption.
- **Drag files from FileBrowser** — Drag files from the File Browser panel onto the terminal area or tab bar to paste shell-quoted paths.
- **Notes enhancements** — Pending count badge, "Clear completed" action, batch asset delete for cleaned-up notes.
- **Dictation autoSend** — When enabled, dictation transcription is automatically submitted via `sendCommand()` with sessionId safety.
- **Daily-rotated log files** — App logs now rotate daily with automatic cleanup of old log files.
- **CI release automation** — Auto-publish GitHub release after finalize step.

### Changed
- **`uiStore.detachedPanels`** — Replaced `aiChatDetached: boolean` with generic `detachedPanels: Record<string, string>` map. `isDetached(panelId)` / `setDetached()` / `clearDetached()` replace per-panel flags.
- **Terminal perf: RAF-coalesced painting** — All paint triggers (frame arrival, keydown, mousedown) now go through a single `scheduleRepaint()` via `requestAnimationFrame`, eliminating synchronous double-paints.
- **Terminal perf: zero-clone frame dispatch** — `send_grid_frame` skips the ~121KB frame clone when no WebSocket subscribers are connected (common desktop case).
- **Terminal perf: single screen snapshot per PTY chunk** — Chrome cutoff detection uses a borrowed `&[String]` view; downstream parsers share one owned snapshot instead of re-acquiring the lock.
- **Terminal perf: in-place string trim** — `read_screen_text()` and `row_to_text()` trim trailing whitespace via `truncate()` instead of allocating a new String per row.
- **Panel routing extracted** — `panelRouter.tsx` provides `registerPanel()`, `renderPanelMode()`, and panel adapter registry, replacing hardcoded panel routing in App.tsx.
- **AI Chat migrated to generic panel lifecycle** — `open_ai_chat_window` replaced by `open_panel_window("ai-chat", ...)`. Channel-based streaming sync preserved.
- **AltScreenHistory rewritten** — Replaced custom DOM renderer with a native read-only terminal overlay. Dead DOM-rendering CSS stripped.

### Fixed
- **Suggest overlay z-index** — Raised overlay above active terminal pane to prevent clipping.
- **Provider schema migration** — Fixed reactivity and error handling during legacy config migration to provider registry.
- **Editor unlock for external files** — External files opened via `tuic://open/` can now be unlocked for editing.
- **Stale agentSessionId** — Prevented stale session IDs from resuming the wrong agent session on branch switch.
- **Plugin panel refocus** — Stopped plugin panels from stealing terminal focus after tab switch.
- **tuic://open/ paths** — External paths opened via deep link now correctly open as read-only editor tabs.
- **Panel mode early-return** — Fixed early return in panel mode that skipped cleanup.
- **WebGL atlas rebuild** — Atlas now rebuilds on font change and DPR change to prevent glyph corruption.
- **GitHub CheckSummary** — Recomputed from fresh check details on popover open instead of using stale cached summary.
- **Git lock contention** — Resolved `resolve_context` fan-out causing `index.lock` contention; optimized variable resolution.
- **Alt-screen history guards** — Added safety guards for edge cases in scroll history overlay.
- **Rust safety** — `index.lock` age guard, `vt_log` lock scope reduction, `saturating_mul` overflow protection, `let-chains` for nested `if-let` patterns, `is_some+unwrap` replaced with `if-let` per clippy.
- **ANSI CSS variable sync** — Scroll history overlay now syncs CSS variables with the active terminal theme.
- **Scroll history grid alignment** — Overlay correctly aligns with terminal grid metrics.
- **Session conflict dedup** — Deduplicated session-conflict events and regenerate `tuicSession` in-memory.
- **Network interface display** — Settings now shows network interface and QR code when remote access is enabled.
- **Panel beforeunload** — JS `beforeunload` handler for OS window close + reattach reopens overlay correctly.
- **License correction** — Fixed license from MIT to Apache 2.0 in README and website footer.

### Removed
- `open_ai_chat_window` Rust command (replaced by generic `open_panel_window`)
- `aiChatDetached` field in uiStore (replaced by generic `detachedPanels` map)

## [1.0.7] - 2026-04-24

### Added
- **Manual MCP configuration panel** — Expandable "Manual MCP configuration" section in Settings > Services > TUIC Tools shows the `tuic-bridge` binary path and a ready-to-paste JSON snippet for manual MCP client setup. Copy button included.
- **Copy-on-select settings toggle** — UI toggle in Settings > General > Terminal section to enable/disable copy-on-select behavior (previously only in Appearance tab).
- **Copy feedback for Cmd+C** — The `handleCopy` capture-phase listener (Cmd+C) now shows "Copied to clipboard" in the status bar, matching the existing behavior of copy-on-select and Ctrl+C paths.

### Fixed
- **Terminal copy trailing whitespace** — All copy paths (Cmd+C, Ctrl+C on Windows, copy-on-select, keyboard shortcut handler) now strip trailing spaces that xterm.js pads to the terminal width.
- **Windows path support across frontend** — Replaced all raw string path operations (`startsWith("/")`, `.split("/").pop()`, template literal joins) with cross-platform `pathUtils` helpers (`isAbsolutePath()`, `pathBasename()`, `joinPath()`, `pathStartsWith()`, `pathStripPrefix()`). Affects 15+ files: App.tsx, FileBrowserPanel, CodeEditorTab, MarkdownTab, HtmlPreviewTab, PaneTree, ChangesTab, resolveTuicPath, planPlugin, mdTabs, diffTabs, editorTabs, useAppInit, useFileDrop, useGitOperations.
- **Git path traversal validation** — Simplified `validate_paths_within_repo` to use depth-counting instead of full path canonicalization, correctly rejecting `../` escapes without needing the file to exist on disk.
- **`$HOME` restriction removed from `list_markdown_files` and `read_file`** — The artificial `$HOME` boundary blocked access to repos on external drives and non-standard locations. The user IS the trust boundary for a local desktop app.
- **Session conflict flag-file approach** — Replaced `maybe_reset_tuic_session` (which wrote `export TUIC_SESSION=...` directly to the PTY) with a flag-file mechanism. Now creates `no-session-inject.$TUIC_SESSION` in the config dir; shell wrappers (zsh/bash/fish) check for this file before injecting `--session-id`. Eliminates PTY writes that could corrupt TUI output.

### Added (tests)
- **pathUtils comprehensive test suite** — 40+ tests covering `isAbsolutePath`, `normalizeSep`, `pathStartsWith`, `pathStripPrefix`, `joinPath`, `pathParts` with Unix, Windows, UNC, and mixed-separator cases.
- **Windows path tests for planPlugin, mdTabs** — Drive-letter CWD resolution, mixed separators, absolute path preservation.

## [1.0.6] - 2026-04-18

### Added
- **Run config Edit/Delete menu** — The Delete button on each run config in Settings → Agents has been replaced with a `···` dropdown containing Edit and Delete. Edit opens an inline form for name, command, and args (with cross-agent duplicate name validation). Env editing continues to live on the dedicated "Env" button.
- **Auto-inject session binding for Claude Code and Goose** — Shell integration (zsh, bash, fish) wraps `claude` and `goose` commands with functions that transparently inject session identifiers (`--session-id $TUIC_SESSION` for Claude, `--name $TUIC_SESSION` for Goose `session`/`run` subcommands), ensuring deterministic 1:1 tab↔session mapping. Wrappers are bypassed when the user explicitly passes session/resume flags.
- **Goose CLI agent support** — Full integration for Block's Goose CLI: foreground process detection, status line spinner parsing (`(Ctrl+C to interrupt)` pattern), session-aware resume via `--name`, MCP client identification, Settings panel entry, and agent icon/badge.
- **Claude Wakeup plugin** — Agent-scoped external plugin (`plugins/claude-wakeup/`) that wakes Claude Code when it stalls without asking a question. Sends a verification prompt after 20 s of idle, detects "done" replies via busy-cycle duration (short <8 s = done, long ≥8 s = continued), disarms until next user turn. Typing suppression: every busy→idle transition resets the idle clock, preventing false wakes during keystroke-generated shell-state blips. Max 3 wakes per stall, 12 per session. Markdown stats dashboard. Configurable thresholds via `data/config.json`.
- **Agent cron scheduler** — Time-triggered agent tasks with cron expressions. Define jobs (cron + goal) in Settings > AI Chat > Scheduler. Persisted to `ai-cron.json`, ticks every 30 s. Tauri commands: `load_scheduler_config`, `save_scheduler_config`.
- **Agent model overrides per task phase** — Route different models to different tool phases (`plan`, `search`, `read`, `write`) in the AI Agent loop. Configure in Settings > AI Chat. Stored as `agent_model_overrides` in `ai-chat-config.json`.
- **PTY orchestration tools for multi-agent control** — Swarm agents can spawn, monitor, and coordinate PTY sessions via MCP `agent` and `session` tools.
- **Cross-session memory injection** — `build_cross_session_section()` scans prior sessions in the same repo and injects a summarised memory block into the agent system prompt.
- **`search_tools` / `call_tool` MCP bridge** — Speakeasy lazy-discovery meta-tools (`search_tools`, `get_tool_schema`, `call_tool`) replace the full tool list when `collapse_tools` is enabled, cutting MCP context from ~35k to ~500 tokens.
- **Unsafe mode** — Lock icon in the AI Chat header toggles `TrustLevel::Unrestricted`, bypassing approval prompts and sandbox. Confirmation dialog + red header indicator.
- **Agent cost tracking UI** — Live usage footer in AI Chat: prompt tokens (↑N), completion tokens (↓N), estimated cost ($X.XXXX), cache hit rate.
- **`search_code` BM25 tool** — Semantic search over repo files via `content_index`, available as the 13th agent tool and via `ai_terminal_search_code` MCP.
- **AI Chat conversation history panel** — Slide-in list of saved conversations with title, terminal name, message count, date. Click to load.
- **AI Chat per-terminal state** — Each terminal maintains independent chat history, streaming state, and conversation ID (keyed by `tuicSession`). Frozen-state banner when no terminal is focused.
- **AI Chat detachable panel** — Detach the AI Chat panel into a separate Tauri window for multi-monitor workflows. Click the detach icon in the panel header to pop it out; the main window shows a placeholder with a "Bring back" button. Cross-window state sync via a Rust-side ChatRegistry using `Channel<ChatEvent>` fan-out (no `app.emit` for high-frequency data). The detached window shares the same conversation state — streaming chunks, messages, and errors are projected in real-time.
- **Refresh terminal** (`Cmd+Shift+L`) — Rebuilds the terminal renderer to fix corrupted WebGL glyphs without clearing content.
- **Tab drag reorder for all tab types** — Non-terminal tabs (diff, editor, markdown, plugin panels) can now be reordered via drag-and-drop.
- **`get_input_buffer_content` Tauri command** — Read the terminal input line buffer; whitelisted for plugins with `pty:read` capability.
- **Keyring warm-up** — Bearer tokens cached in memory after first keyring read, eliminating repeated macOS Keychain prompts.

### Changed
- **Session restore filters plain shell tabs** — On restart, only terminals with an active agent session (`agentType` set) are restored. Plain shell tabs are discarded and a fresh terminal is spawned, eliminating ghost tabs that couldn't resume anything.

### Fixed
- **Sidebar "Add Agent" launch now respects run configs** — Launching an agent from the branch context menu previously wrote the raw command string directly to the PTY via `pty.write(cmd + "\r")`, bypassing `sendCommand()` and missing the Ctrl-U prefix required by Ink-based agents. Now routes through `pty.sendCommand()` like the active-terminal path.
- **Intent parsing for custom command aliases (C2, c, wrappers)** — `classify_agent` only matches literal binary names like `"claude"`, so sessions launched via aliases, symlinks, or wrapper scripts never flipped `agent_active_for_parse` on and silently dropped `intent:`/`suggest:` tokens. `PtyConfig` now carries an optional `agent_type` that pre-seeds `SessionState.agent_type` at PTY creation, and `get_session_foreground_process` falls back to the pre-seeded type when it sees a non-shell process that `classify_agent` doesn't recognise.
- **`--session-id` injection for custom Claude commands** — `buildAgentLaunchCommand` now accepts an `agentType` parameter and injects `--session-id` for any command the user has mapped to the Claude agent type, not only commands whose binary name starts with `claude`.
- **Resume session uses the default run config** — Clicking resume in the top bar previously hardcoded `claude --resume <id>`, ignoring whatever custom command/args the user configured as their default run config. `buildResumeCommand` / `verifyAndBuildResumeCommand` now swap the binary for `runConfig.command` and append `runConfig.args` after the resume flag (e.g. `c2 --resume <id> --model claude-opus-4-6`).
- **Activity Dashboard stale row content** — The dashboard snapshotted full row data (intent, status, last-prompt, task) every 10 s, so intent/status updates lagged up to 10 s behind reality. Now the snapshot stabilises only the sort order (list of ids); row contents are read live from the store on each render.
- **Context menu stealing terminal focus** — Right-clicking a panel (e.g. File Browser "Copy Path") left focus on the panel after the menu closed, making the terminal unresponsive to keystrokes. The context menu now captures `document.activeElement` on open and restores focus on close.
- **AI Chat message list compression** — Chat panel content was visually compressing instead of scrolling when many messages were present. Fixed with `min-height: 0` on the flex container and `flex-shrink: 0` on children.
- **15 Clippy errors from Rust 1.95** — Fixed `unnecessary_sort_by` (→ `sort_by_key` with `Reverse`), `collapsible_match` (→ match guards), and `collapsible_if` (→ `&&` chains) across 10 files.
- **Cmd+modifier+Enter sending `\r` to PTY** — Prevented Cmd+Shift+Enter and Cmd+Alt+Enter from injecting carriage returns into the terminal.
- **MCP stdio proxy "0 tools"** — `StdioMcpClient.rpc()` now matches JSON-RPC responses by `id`, skipping server notifications emitted between request and response. Previously a single interleaved notification (e.g. `notifications/tools/list_changed`) would be consumed as the `tools/list` response, silently yielding 0 tools.
- **macOS keychain prompt spam** — `HttpMcpClient` now caches the resolved bearer token in memory after the first keyring read. Health checks (every 60s) and tool calls reuse the cache instead of hitting the OS keychain each time. Cache is invalidated on 401 and re-populated after token refresh.
- **Tilde expansion in all user-supplied paths** — `std::process::Command` and `std::fs` do not expand `~`; paths like `~/bin/mdkb` failed with ENOENT. Added `crate::cli::expand_tilde()` and applied it in 11 sites: MCP stdio client (command, args, cwd), PTY (shell, cwd), agent spawn (binary_path, cwd), headless prompts (command, args, repo_path), shell scripts (repo_path), MCP HTTP session/agent/transport (cwd), worktree setup scripts (cwd), plugin exec (cwd validation), and plugin filesystem (path validation).
- **Silent "0 tools" diagnostic** — Both stdio and HTTP MCP clients now log `warn!` when `tools/list` response is missing `result.tools`, instead of silently returning an empty tool list via `unwrap_or_default()`.

### Added (tests)
- **Claude Wakeup unit tests** — 18 tests covering `canWake` state machine, typing-resets-lastIdleAt (the main false-wake bug), done detection via busy-cycle duration, and re-arm after disarm logic.
- **Stdio RPC id-matching tests** — Two tests verifying that `rpc()` correctly skips interleaved server notifications (1 and 3 notifications) and returns the matching `tools/list` response.
- **`expand_tilde` unit tests** — Tests for `~/path` expansion and no-op cases (absolute paths, relative paths, `~other_user`).

## [1.0.6] - 2026-04-18

### Added
- **AI Chat knowledge history overlay** (`#1387-e745`) — Two-pane modal browser for persisted `SessionKnowledge`: sessions list (sorted by most recent activity) + per-command detail pane. Debounced full-text search matches command, output snippet, inferred `error_type`, and opt-in `semantic_intent`. Filters: errors-only checkbox, date window (24h / 7d / 30d / all). Per-command card shows kind badge, timestamp, CWD, exit code, duration, output snippet, and a copy-command button. Launched from a "History" button next to the `SessionKnowledgeBar`; Esc closes. Backed by two Tauri commands: `list_knowledge_sessions(filter?, limit?)` and `get_knowledge_session_detail(session_id)` — served from the in-memory store when active and from disk (`<config_dir>/ai-sessions/`) otherwise.
- **Experimental AI block enrichment** (`#1389-b547`) — Opt-in Settings flag (`experimental_ai_block_enrichment`, default off). When enabled, every completed OSC 133 D block is enqueued to a bounded `mpsc` worker that asks the active AI Chat provider for a one-line `semantic_intent` and writes it back to the `CommandOutcome`. `CommandOutcome` gains a stable `id: u64` (dense per session) so the worker can target the exact record. Per-minute rate limit (~10/min), silent drop on full queue or disabled setting — never blocks the PTY path. Intent lines surface in the knowledge history overlay.
- **Drag & drop files onto folders in File Browser** — Dropping OS files/folders on a directory row in the File Browser moves them into that directory (hold `⌥`/`Alt` on macOS, `Ctrl` elsewhere, to copy instead). Name conflicts are silently skipped. Recursive transfers of directories prompt for confirmation. Enabled by flipping `dragDropEnabled` to `true` and routing Tauri's `onDragDropEvent` payload — which carries absolute OS paths — through a hit-tester. Terminal drops now paste shell-quoted absolute paths (previously only the basename was available via the browser `File.path` non-standard field, which broke commands referencing the dropped file).
- **AI Chat panel** — Conversational AI companion that sees the terminal as the user sees it. Side panel + settings tab (`Cmd+Alt+A` toggle, action `toggle-ai-chat`). Streaming markdown with syntax-highlighted code blocks and "Run this" action back to the active PTY. Multi-provider: Ollama (local, auto-detected on `localhost:11434`), Anthropic Claude, OpenAI, OpenRouter, custom base URL. Per-turn context assembly pulls `VtLogBuffer` clean text (configurable line budget), `SessionState`, recent `ParsedEvent`s, git branch/diff. API keys stored in OS keyring (service `tuicommander-ai-chat`). Conversations persisted to disk with load/list/delete. Terminal context menu actions (send selection / send error) and global hotkey. Settings at `Settings > AI Chat` (provider, model, base URL, temperature, context lines).
- **AI Agent loop (ReAct, Levels 2 + 3)** — Autonomous agent that observes a terminal and acts through six terminal tools: `read_screen`, `send_input`, `send_key`, `wait_for`, `get_state`, `get_context`, plus six Level 3 filesystem tools: `read_file`, `write_file`, `edit_file`, `list_files`, `search_files`, `run_command`. Filesystem access confined by `FileSandbox` path jail scoped to the repo root. `run_command` executes in a sandboxed subprocess with timeout. File-write safety checker blocks writes to sensitive paths (`.env`, credentials, CI configs). Pause/resume between iterations, user approval card for destructive commands (detected by `SafetyChecker`: `rm -rf`, `git reset --hard`, `DROP TABLE`, force push, `dd`, …). Structured command parser extracts executable + args for precise safety classification. Tool-call cards in `AIChatPanel` with collapsible output. Conversation schema v2 persists tool-call records alongside messages. `tokio-tracing` observability spans across the entire agent module.
- **Session knowledge store** — Per-session accumulator: command outcomes with exit code, duration, CWD, classification (`Success` / `Error{error_type}` / `TuiLaunched{app_name}` / `Timeout` / `UserCancelled` / `Inferred`), auto-correlated error→fix pairs, CWD history, TUI apps seen, terminal mode. Fed by OSC 133 semantic prompt markers (`OSC 133;A/B/C/D`) with an inferred-outcome fallback from the silence timer when OSC 133 is absent. Injected into the agent system prompt as a compact markdown summary. Surfaced in the UI as a collapsible `SessionKnowledgeBar` under the chat panel. Persisted to `<config_dir>/agent-knowledge/<session_id>.json` with a 2 s debounced background flusher. Tauri command: `get_session_knowledge`.
- **TUI app detection** — `tui_detect.rs` heuristics track alternate-screen enter/leave (`ESC[?1049h`/`l`) to classify `TerminalMode` as `Shell` or `FullscreenTui { app_hint, depth }`. Known signatures (vim, htop, lazygit, less, tmux, claude, …) populate `tui_apps_seen`. Agent tool set adapts: in TUI mode `send_input` prefers `send_key` semantics and `wait_for` polls the rendered screen rather than lines-since.
- **`ai_terminal_*` MCP tools (external agent surface)** — Six tools exposed to external MCP clients (Claude Code, Cursor, …) so a remote agent can observe and drive a TUICommander terminal: `ai_terminal_read_screen`, `ai_terminal_send_input`, `ai_terminal_send_key`, `ai_terminal_wait_for`, `ai_terminal_get_state`, `ai_terminal_get_context`. `send_input`/`send_key` always prompt the user and are rejected while the internal agent loop is active on the target session. Output passes through secret redaction.
- **ChoicePrompt parser variant** — New `ParsedEvent::ChoicePrompt { title, options, dismiss_key, amend_key }` detects Claude-Code-style numbered confirmation menus (footer matches `Esc to cancel · Tab to amend`; options match `[❯›>] <digit>[.)] <label>`; minimum two options; title heuristics require `?` or a verb prefix like "do you want"/"proceed"/"confirm"). Destructive labels (`no`, `cancel`, `reject`, `abort`, `deny`, `don't`/`do not`) flagged for styling. Piped into `SessionState.choice_prompt`, dispatched to plugins via `pluginRegistry.dispatchStructuredEvent("choice-prompt", …)`, and rendered as a PWA overlay. Desktop listener plays a warning sound when the prompt arrives on an inactive tab.
- **MCP upstream OAuth 2.1** — Full RFC 9728 (Protected Resource Metadata) + RFC 8414 (Authorization Server Discovery) flow for upstream MCP servers. `TokenManager` handles PKCE S256, code exchange, and refresh with a per-upstream semaphore that defeats thundering-herd refresh. `OAuthFlowManager` drives the PKCE dance, pending-flow state machine, and a localhost dev callback server. Native deep link `tuic://oauth-callback` completes the flow in the desktop app. `UpstreamAuth::OAuth2 { client_id, scopes, authorization_endpoint?, token_endpoint? }` joins `Bearer` as a credential type. `UpstreamError::NeedsOAuth { www_authenticate }` is surfaced on 401 so the registry transitions the upstream to `needs_auth` and the UI shows an "Authorize" button (AS origin displayed in the consent dialog to defend against AS mix-up). Tokens are persisted to the OS keyring as structured JSON (`OAuthTokenSet` with `expires_at`). Auto-triggered OAuth is gated behind explicit user consent.
- **OAuth 2.1 auth selector (Services settings)** — Per-upstream auth picker (`none` / `bearer` / `oauth2`). OAuth fields: client ID, scopes, optional authorization + token endpoints (defaults come from discovery). Live status includes `authenticating` ("Awaiting authorization…"). "Authorize" and "Cancel" buttons wired to the three OAuth commands.
- **Open with Default App (File Browser)** — Generic "Open with Default App" context-menu entry on any filesystem item defers to the OS handler. Complements the existing code-editor / markdown / HTML routing for known extensions.
- **Open File / Folder / Path + expanded Tools menu** — New app menu entries for opening arbitrary files, folders, and paths from disk, plus reorganised Tools submenu.
- **Plugin iframe reload** — Right-click context menu entry and `Cmd/Ctrl+R` reload for plugin iframes.
- **Smart Prompts Shell Script mode** — New "Shell script (direct run)" execution mode runs prompt content directly as a shell command without any AI agent. Executes via system shell (`sh`/`cmd`) in the repo directory with 60s timeout. Supports all context variables (`{branch}`, `{repo_path}`, etc.) and output targets (clipboard, toast, panel). Ideal for automating CLI pipelines like branch cleanup, linting, or metrics collection
- **TUIC SDK v1.0 expansion** — Plugin iframes now have access to the full SDK: `tuic.activeRepo()`, `tuic.onRepoChange()`, `tuic.getFile()`, `tuic.toast()`, `tuic.clipboard()`, `tuic.send()`/`tuic.onMessage()`, `tuic.theme`/`tuic.onThemeChange()`. Relative paths resolve against the active repo with traversal guard. SDK is auto-injected into same-origin URL-mode iframes. Interactive test page at `docs/examples/sdk-test.html`
- **Visual toast notifications** — `tuic.toast()` (SDK) and MCP `ui action=toast` now display visual toast notifications in the bottom-right corner with auto-dismiss (4s) and click-to-dismiss. Optional `sound` parameter plays a synthesized notification tone per level (info = soft blip, warn = double beep, error = descending sweep)
- **Multi-format Preview tab** — Clickable file paths, drag & drop, and File Browser now open preview-capable files in a dedicated tab: HTML (sandboxed iframe), PDF, images (PNG/JPG/GIF/WebP/SVG/AVIF/ICO/BMP), video (MP4/WebM/OGG/MOV), audio (MP3/WAV/FLAC/AAC/M4A), and plain text/data (TXT/JSON/CSV/LOG/XML/YAML/TOML/INI/CFG/CONF). File routing via `classifyFile()` utility.
- **Focus mode** (`Cmd+Alt+Enter`) — Hides sidebar, tab bar, and all side panels to maximize active tab content. Toolbar and status bar remain visible. Session-only (not persisted).
- **PWA echo classification** — Smart PTY input line sync for the mobile PWA: `classifyEcho()` rejects stale prefix echoes, accepts superset echoes (tab completion) immediately, and holds unrelated text during a 300 ms grace window after writes settle. Eliminates duplicate/deleted characters under latency.

### Security
- **`write_external_file` restricted to home-dir allowlist** — Tauri command now refuses writes outside `$HOME` to eliminate drive-wide write via crafted paths.
- **`stat_path` TCC guard (macOS)** — Returns a deterministic permission error instead of silently failing when the path is in a TCC-protected directory without access.
- **Smart Prompts `env_clear` + allowlist** — Shell and headless execution paths now clear the environment and re-inject a small allowlist before spawning, preventing repo-controlled env vars from leaking into subprocesses.
- **Smart Prompts shell-quoting** — Repo-controlled variables are shell-quoted in shell mode; eliminates injection through `{branch}`/`{repo_path}` containing metacharacters.
- **Smart Prompts run-config args argv-safe** — Argv-form execution (no intermediate shell), metacharacters in args now literal.
- **MCP headless/api prompt routes localhost-only** — The `/headless/prompt` and `/api/prompt` routes refuse non-localhost peers.
- **Settings API key masking** — API key fields are masked by default with an eye toggle to reveal; prevents shoulder-surfing while editing.
- **Duplicate env-var key detection** — Settings validates that each env-var key is unique per run config before save.
- **MCP OAuth hardening** — Unified `redirect_uri` between registry and commands (`#1260`); share `TokenManager` across http-client refresh paths (`#1270`); accept `None expires_at` as valid (`#1269`); defend against Authorization Server mix-up and display AS origin in the consent dialog (`#1268`); dropped dead constant-time comparison and documented the desktop-deep-link threat model (`#1266`).
- **File-stem ID validation** — Conversation and knowledge file IDs are now validated against path traversal patterns (`..`, `/`, `\`), blocking crafted IDs from escaping their storage directory.
- **OSC 133 data sanitization + secret redaction** — OSC 133 prompt markers are stripped from tool event output. API keys and tokens in terminal content are redacted before being persisted or sent to the AI provider.

### Changed
- **Experimental feature flags** — Settings > General now has an "Experimental Features" section with a master toggle and sub-flag for AI Chat. Features gated behind `experimental_features_enabled` are hidden until the user explicitly opts in.

### Fixed
- **Ctrl-U injection shell-family aware** — Prefix is now selected based on the detected shell family (POSIX/Windows) rather than the host platform, preventing bogus clears when mixing PowerShell with a POSIX shell or WSL.
- **`suggest:` parser robustness** — Dewraps the `suggest:` keyword when split across a newline on narrow terminals; accepts the wrap tail; bounds the overlay pipe-heuristic. Avoids an unconditional `String` allocation in `dewrap_suggest_keyword` (perf).
- **Keybindings capture cancel / replace** — Global hotkey restored when capture is cancelled; conflict-replace now unbinds the previous action explicitly and compares canonical action names.
- **Branch switch resilience** — `handleBranchSelectInner` body wrapped in `try/finally` so UI always returns to a clean state on failure.
- **Per-PR diff loading state** — Loading state is now scoped per-PR instead of being shared across all expanded PRs.
- **Plugin panel tabs evicted on repo switch** — Non-pinned plugin-panel tabs no longer leak across repositories.
- **App init repo-revision bump** — `repo-changed` now bumps the revision synchronously, avoiding a race where panels rendered with stale state.
- **AI Chat listener leaks** — Disposed stale `onCleanup` listeners and removed direct DOM manipulation hazards in `AIChatPanel` that could leak event handlers across re-renders.
- **Agent session identity binding** — Agent loop now binds to a specific PTY session ID at start, preventing tool calls from writing to a different terminal if tabs are switched mid-run.
- **Agent filesystem I/O off async runtime** — File system operations in the agent module moved to `spawn_blocking` with `Acquire`/`Release` atomics, avoiding blocking the Tokio runtime on large reads/writes.
- **PWA real-time idle/busy indicator** — Mobile PWA now subscribes to SSE `shell-state` events for live busy/idle status updates instead of polling.
- **Clipboard copy race condition** — Fixed race where clipboard copy could grab the wrong selection source when multiple terminals competed for the selection.
- **Cmd+Alt+letter shortcut combos** — `Cmd+Alt+<letter>` hotkey combinations now register correctly on macOS; AI Chat toggle button repositioned next to the mic button.

## [1.0.5] - 2026-04-12

### Added
- **PWA bidirectional live sync** — CommandInput in browser mode now uses delta-based bidirectional sync with the PTY, including echo deduplication and a slash dropup menu for command suggestions

### Fixed
- **Ghost terminals from resurrected store entries** — Prevented phantom terminal sessions from appearing when store entries were resurrected after session close
- **MCP debug invoke_js schema** — `__TUIC__` global is now hinted in the invoke_js schema for MCP debug introspection
- **vt-log-total emitted as bare number** — PTY event now emits the total as a plain number instead of a JSON object wrapper
- **PWA agent_type unified to "claude"** — Consistent `agent_type` value across the entire codebase
- **PWA slash menu detection** — Improved slash menu detection accuracy and fixed tab close countdown in browser mode
- **Cache-keepalive counter reset** — Counter now resets on user-input events instead of arbitrary triggers, preventing phantom busy→idle loops

### Changed
- **GitHub OAuth app** — Moved to TUICommander organization

## [1.0.4] - 2026-04-11

### Added
- **GitHub Issues panel** — Unified GitHub panel now shows issues alongside PRs. Filter by Assigned (default), Created, Mentioned, All, or Disabled. Each issue displays labels with GitHub-matching colors, assignees, milestone, and comment count. Actions: open in browser, close/reopen, copy number. Filter setting persisted in config
- **Terminal fontSize inheritance** — New terminal tabs inherit font size from the active terminal instead of always using the global default
- **Interactive GFM checkboxes** — Task-list items (`- [ ]`, `- [x]`, `- [~]`) in the Markdown panel are now clickable. Clicking cycles through unchecked → checked → in-progress (indeterminate) → unchecked. Changes are written back to the source file on disk. Source-line mapping ensures correct checkbox identification even with fenced code blocks
- **Dynamic debug store registry** — All frontend stores self-register via `debugRegistry.ts`. MCP `invoke_js` can now call `__TUIC__.stores()` and `__TUIC__.store(name)` for runtime introspection without manual bridge additions

### Fixed
- **Issue filter hydration race** — `issueFilter` now reads from `settingsStore` as single source of truth, eliminating a race where `githubStore` could read the pre-hydrate default
- **Shared issue action error** — Error messages for issue close/reopen are now scoped per-issue instead of shared across all expanded issues
- **Smart prompt variable guard** — Unresolved variables are now always flagged even when `contextVariables` are provided
- **Diagnostics crash in Settings** — Replaced non-null assertions (`!`) with optional chaining (`?.`) in GitHubTab diagnostics section to prevent crash when auth state hasn't resolved
- **Agent transition events missed on direct switches** — Switching directly between agents (e.g. claude → codex) without first returning to idle now correctly emits `agent-stopped` for the previous agent and `agent-started` for the new one. Previously, plugins filtered on a single `agentType` (like cache-keepalive) kept leaking internal state across the switch
- **xterm scrollbar still hidden on untouched terminals** — The previous CSS-only `.fade` override missed terminals that had never been interacted with (xterm's `_hide(e)` early-returns before adding `.fade` on the first reveal). Replaced with a JS observer that sources overflow from the xterm buffer model and forces inline opacity, covering streaming agents in background tabs
- **Overlay rectangles stuck during scrollback** — Suggest/intent row overlays no longer pin to the viewport top when scrolling through scrollback; the observer now listens to `onScroll` in addition to `onRender`

## [1.0.3] - 2026-04-10

### Added
- **Native file drag & drop** — Files dropped onto the window now use Tauri's native `onDragDropEvent` API, providing absolute OS paths instead of bare filenames. Dropped files write to the active PTY (for running agents) or open in the appropriate tab. Browser mode falls back to HTML5 drag events
- **Remote tab auto-close countdown** — When a remote (MCP) session closes, the tab name shows a live countdown (e.g. "PTY: Session 2 (45s)") before auto-removing after 60 seconds

### Fixed
- **Remote session tabs not appearing** — Fixed `pendingLocal` guard that blocked all `session-created` events when any local terminal had a null `sessionId` (e.g. during PTY reconnect after page reload). Now uses `browserCreatedSessions` set for accurate local/remote distinction
- **Remote tabs invisible for non-repo paths** — Sessions spawned from directories outside any tracked repository (e.g. `/tmp`) now fall back to the currently active repo/branch instead of creating an invisible orphan tab
- **Phantom question notifications** — Question detection now inspects only the single last chat line above the prompt instead of scanning 15 lines deep. Prevents false notifications from the user's own prior `?`-ending input or stale agent content across turn boundaries
- **xterm scrollbar disappearing** — Override xterm v6's auto-fade scrollbar behavior so the vertical scrollbar stays visible whenever there is scrollback content, instead of hiding when idle

## [1.0.2] - 2026-04-08

### Added
- **Global Workspace (experimental)** — Cross-repo workspace mode (`Cmd+Shift+X`) that promotes terminals from any repo into a unified view. Auto-layout distributes promoted terminals across panes. Sidebar globe icon indicates promoted state. Deactivating restores per-repo layouts. Repo isolation preserved in TabBar and pane persistence
- **Multi-monitor (POC)** — Secondary window with pane-only layout for multi-display setups
- **TUIC SDK `edit` command** — `tuic://edit/path` deep link opens files for editing in the host app
- **MCP debug introspection** — Full MCP log coverage and `eval_js` action in the debug tool for runtime diagnostics

### Changed
- **Markdown panel shortcut** — Changed from `Cmd+M` to `Cmd+Shift+M` to avoid conflict with macOS system minimize. All docs, tests, and keybinding defaults updated
- **Settings IPC** — `structuredClone` for plain-JS store paths eliminates redundant settings IPC round-trips

### Fixed
- **Suggest bar reliability** — Rewrote `conceal_suggest` as a simple single-chunk stream filter (no cross-chunk buffering that caused scroll freezes). Handles `\n`-delimited and Ink `\r`-segment layouts. Also: deferred PTY creation via ResizeObserver, stale actions cleared on user input, number prefixes stripped from chip display
- **Terminal focus restoration** — Focus returns to the active terminal after closing any modal dialog (CommandPalette, SmartPromptsDropdown, PromptDialog, PromptDrawer, BranchSwitcher, RunCommandDialog, RenameBranchDialog, CreateWorktreeDialog) and after PaneTree tab switches
- **Repo-switch freeze** — Eliminated visibility thundering herd that caused UI freeze when switching repositories with many terminals
- **Idle detection** — Replaced chrome-tick guard with spinner keepalive; tuned agent idle thresholds to prevent indicator flicker while maintaining responsive idle transitions
- **Plugin panel CSP** — URL-mode plugin tabs use `src=` attribute instead of fetch-inject to avoid Content Security Policy blocking
- **Tab ordering** — Tabs now follow spatial pane layout order in split mode
- **Keepalive replay** — Shell-state replayed after agent detection completes, preventing stale state after keepalive reconnection
- **Plugin localhost URLs** — `fetch_tab_html` now allows localhost URLs for local development dashboards

## [1.0.1] - 2026-04-06

### Added
- **Open file / New file** — `Cmd+O` opens a file picker and routes the result through the standard extension-based dispatch (`.md`/`.mdx` → markdown tab, `.html`/`.htm` → HTML preview tab, other → code editor). `Cmd+N` prompts for name + location, creates the empty file, and opens it the same way. Both also available from the command palette under the "File" category.
- **`file://` URLs in terminal** — Clickable `file:///…` URLs in terminal output are now recognized alongside plain paths. The prefix is stripped and the path resolved via the existing `resolve_terminal_path` flow.
- **Idle branch icons** — Sidebar branch icons (star, branch, worktree) turn grey when the repo has no active terminals, making it easy to spot repos with running sessions at a glance.
- **TUIC SDK for plugin iframes** — Every plugin iframe now receives `window.tuic`, a lightweight API for host integration. `tuic.open(path, {pinned?})` opens markdown files, `tuic.terminal(repoPath)` opens terminals, and `<a href="tuic://open/...">` links are intercepted automatically. Paths validated against known repos.
- **CSS popover tooltips** — Native popover-based tooltips for MCP tool descriptions, replacing title attributes with styled, multi-line popover panels
- **URL-mode plugin panels** — Plugin panels can now load external URLs directly via the `url` parameter in the MCP `ui` tool, enabling embedded dashboards like Mission Control
- **PWA reconnection banner** — Mobile PWA shows a reconnect dialog when the server goes down, with auto-reconnect on server recovery
- **Service worker fetch interception** — PWA service worker intercepts fetch requests for offline splash page and push subscription persistence across updates

### Changed
- **Ideas panel shortcut** — Moved from `Cmd+N` to `Cmd+Alt+N` so `Cmd+N` can serve the universal "New file" convention. Users with an override in `keybindings.json` keep their existing binding.
- **PWA push gate** — Web Push delivery is now gated on desktop window focus instead of a PWA heartbeat. Notifications fire whenever the desktop window is not focused (phone locked, screen off, etc.), finally matching the intended "wake the service worker" semantics. Removed the now-unused `POST /api/push/heartbeat` endpoint.
- **MCP tool consolidation** — 12 native MCP tools consolidated to 8 with unified dispatch routing, config defaults, and tmux-optimized meta-tool descriptions. Reduces tool-selection overhead for AI agents.
- **Pane layout persistence** — Split pane layouts now survive app restarts and branch switches, with terminal ID remapping on lazy restore

### Fixed
- **Duplicate history on WebSocket catch-up** — The raw PTY WebSocket handler racily registered its live subscription against the ring-buffer snapshot read, causing bytes written during the small gap to appear in both the catch-up replay and the live stream. Serialized `ring.write` + `ws_clients` broadcast under the same lock on both the producer and consumer sides, eliminating the duplication window.
- **Agent settings checkboxes** — Custom checkbox styles for agent settings toggles now render correctly across all themes
- **Flaky race condition test** — `ws_catchup_no_duplicate_with_concurrent_writer` test stabilized with explicit subscriber-attached synchronization barrier

## [1.0.0] - 2026-04-04

### Added
- **HTTP compression** — Gzip and Brotli compression for all HTTP responses >860 bytes via tower-http `CompressionLayer`. Auto-negotiated via `Accept-Encoding`
- **PWA lazy loading** — Mobile terminal view loads only the last 100 lines initially, then lazy-loads older output on scroll-up with viewport anchoring
- **MCP Debug Tool** — Dev-only `debug` MCP tool with `agent_detection`, `logs`, and `sessions` actions for diagnosing PTY and agent detection issues
- **Smart Prompt Variables** — 12 new context variables: `remote_url`, `current_user`, `repo_owner`, `repo_slug`, `dirty_files_count`, `branch_status`, `pr_author`, `pr_labels`, `pr_additions`, `pr_deletions` (31 total)
- **Variable Insertion Dropdown** — Smart prompt editor includes a dropdown below the content textarea with all available variables grouped by Git/GitHub/Terminal, with descriptions; click inserts `{variable}` at cursor position
- **Prompt Editor Tags** — Prompt rows in Cmd+K drawer show inline badges for execution mode (inject/headless), built-in status, and placement tags
- **Dev Debug Console** — `window.__debug` exposed in dev mode with all SolidJS stores + Tauri `invoke`/`listen` for browser console debugging
- **File Browser Tree View** — Toggle between flat list and tree view in the file browser panel. Tree view shows a collapsible hierarchy with lazy-loaded subdirectories on first expand
- **Diff Scroll View** — All-files continuous scroll view showing every changed file (staged + unstaged) with collapsible sections, per-file stats, and clickable filenames. Toggle via toolbar or `Cmd+Shift+G`
- **Command Palette File Search** — Type `!` in the command palette (`Cmd+P`) to search files by name, `?` to search file contents with highlighted matches. Results open in editor tabs
- **Update Progress Dialog** — Modal progress bar during update downloads with percentage and status text
- **Cross-Terminal Search** — Type `~` in the command palette to search text across all open terminal buffers. Results show terminal name, line number, and highlighted match. Selecting a result navigates to the terminal and scrolls to the matched line
- **Search Mode Commands** — Explicit "Search Terminals", "Search Files", and "Search in File Contents" commands in the palette make prefix modes discoverable
- **Global Hotkey Validation** — Frontend validates key combos before sending to Tauri, showing clear error messages for unsupported keys (e.g. `<` on ISO keyboards) instead of cryptic parser errors
- **Global Hotkey** — Configurable OS-level shortcut to toggle window visibility from any app. Set in Settings > Keyboard Shortcuts. Toggle cycles: hidden → show+focus, unfocused → focus, focused → hide. Uses `tauri-plugin-global-shortcut`; hidden in browser/PWA mode
- **Unified Repo Watcher** — Single recursive watcher per repository with per-category debounce (Git/WorkTree/Config), replacing separate HEAD and index watchers. Uses `notify-debouncer-full` with `.gitignore`-aware filtering
- **Gitignore Hot-Reload** — Editing `.gitignore` rebuilds the watcher's ignore filter without restart
- **File Icon Provider** — New `ui:file-icons` plugin capability; `tuic-vscode-icons` plugin provides VS Code-style file icons in the file browser tree view
- **Plan Auto-Open** — Restores active plan from `.claude/active-plan.json` on startup; `plans/` directory watcher detects new plan files created externally
- **macOS TCC Access Dialog** — Shows a guided dialog when macOS denies access to a repository directory, pointing the user to Full Disk Access settings

### Changed
- **Structured event tokens** — New plain-prefix format (`intent:`, `action:`, `suggest:`) replaces bracket syntax (`[[intent:...]]`). Both formats supported for backward compatibility. Plain-prefix parsing is agent-gated to prevent false positives from CLI output
- **MCP system prompt** — Agents now receive `action:` token instruction alongside `intent:` and `suggest:`, all documenting column-0 requirement

### Fixed
- **Terminal Scroll Lock** — Fixed viewport jumping away from scroll position when output arrives while scrolled up. Root cause: xterm's auto-scroll during writes falsely disengaged the ViewportLock
- **Terminal Close Confirmation** — Shells in startup (.zshrc/.zprofile loading) no longer trigger close confirmation; only shells that have completed initialization and are running a user process (agents, htop, npm) prompt for confirmation
- **File Browser Repo Switch** — File browser now updates instantly when switching between repositories via sidebar; previously showed stale files from the old repo due to unbatched reactive updates and an async race condition
- **Clipboard Paste** — Restored `tauri-plugin-clipboard-manager` so Cmd+V paste works in terminals (WebView requires explicit capability for `navigator.clipboard.readText()`)
- **Agent Detection** — Claude Code installs its binary as a version number (`~/.local/share/claude/versions/2.1.87`); `process_name_from_pid` now scans parent directory names when the basename doesn't match a known agent
- **HMR Session Loss** — Vite HMR reloads no longer close PTY sessions; `beforeunload` in Tauri mode skips session cleanup so `list_active_sessions` can re-adopt surviving sessions
- **Git Panel Label** — "Changes" section renamed to "Changes (unstaged)" for clarity
- **Diff Tab Focus** — Opening a diff tab now deactivates terminal, markdown, and editor tabs to prevent keyboard conflicts
- **Plan File Events** — Plan-file events with absolute paths now recognized regardless of CWD
- **iPad Touch Scroll** — Terminal output view now scrolls with touch gestures on iPad; `touch-action: pan-y` overrides the global `manipulation` that blocked iOS pan recognition
- **Sidebar Double-Tap** — Repo and branch selection on iOS no longer requires two taps; `:hover` rules that caused iOS sticky hover wrapped in `@media (hover: hover)`
- **Tab Double-Tap** — Same iOS sticky hover fix applied to tab bar (tab highlight, close button reveal, specialized tab types)
- **Shell State Idle** — Status line ticks from Claude Code no longer block idle detection; idle fires after 3s of real output silence even with status line ticking
- **Usage Exhausted** — New `ParsedEvent::UsageExhausted` detects "out of extra usage" messages with optional reset time
- **Agent Detection Speed** — Event-driven detection on shell-state transitions (immediate on idle, 500ms debounce on busy) replaces 3s polling; ~30x fewer syscalls
- **Agent Tracking Leak** — Module-level `discoveryAttempted` and `nullStreak` maps cleaned up when terminal is removed
- **VtLogBuffer Cursor** — `total_lines()` is now a monotonic counter that doesn't decrease on eviction, fixing paginated reads for mobile/REST clients

### Changed
- **Watcher Backend** — Upgraded from `notify-debouncer-mini` to `notify-debouncer-full`; deleted legacy `head_watcher` module
- **Smart Prompts Management** — Settings tab removed; all management consolidated in the Cmd+K drawer (edit, enable/disable, create, delete)
- **Prompt Drawer UI** — Compact font sizing aligned with command palette conventions; editor dialog layout improved with side-by-side execution mode + auto-execute fields
- **Tailscale HTTPS** — Auto-detects Tailscale daemon, provisions TLS certificates via Local API, serves HTTP+HTTPS on same port (dual-protocol). QR code uses `https://` with Tailscale FQDN when TLS active. Background cert renewal every 24h. Cross-platform (macOS, Linux, Windows)
- **PWA Push Notifications** — Web Push from TUICommander directly to mobile PWA clients. VAPID key generation, push subscription management via `/api/push/*` endpoints, service worker with push/notificationclick handlers. Rate limited (1 per session per 30s). iOS standalone detection with guidance
- **Smart Prompts** — AI automation layer with 24 built-in context-aware prompts
  - Toolbar dropdown (Cmd+Shift+K) with category grouping and search
  - SmartButtonStrip in Git Panel Changes tab and PR Detail Popover
  - Command Palette integration (all prompts with "Smart:" prefix)
  - Branch context menu integration
  - Inject mode: PTY write into active agent with idle check
  - Headless mode: one-shot agent execution with configurable per-agent templates
  - Auto-resolved context variables ({diff}, {branch}, {pr_number}, etc.)
  - Settings > Smart Prompts tab for management (enable/disable, edit, reset to default)
  - Settings > Agents: headless command template per agent
- **MCP Per-Repo Scoping** — Each repo can define which upstream MCP servers are relevant via an allowlist in repo settings (3-layer: per-repo > `.tuic.json` > defaults). Quick toggle via **Cmd+Shift+M** popup with live status, transport badges, tool counts, and per-repo checkboxes
- **Side-by-Side Diff Viewer** — Split and unified view modes with `@git-diff-view/solid`, word-level highlighting, and synchronized scrolling. Toggle persisted in ui-prefs.
- **Hunk & Line-Level Restore** — Revert individual hunks or selected lines in working tree and staged diffs via `git apply --reverse`. Click lines to select, shift-click for ranges, floating action bar with line count.

- **Smart Prompts API Mode** — New "API (LLM direct)" execution mode calls LLM providers directly via HTTP API (genai crate), no terminal or agent CLI needed. Global provider/model/API key config in Settings > Agents. Per-prompt system prompt. Supports OpenAI, Anthropic, Gemini, OpenRouter, Ollama, and any OpenAI-compatible endpoint. API key stored in OS keyring
- **Notification Bell Enhancements** — CI recovery ("CI Passed") notifications, background git operation results, worktree creation events. Empty state shows "No notifications" instead of 1px dropdown.
- **TCP Port Retry** — MCP HTTP server tries up to 3 adjacent ports when the configured port is busy, with clear error message on failure.
- **Base Branch Tracking** — Branches store a base ref in git config (`tuicommander-base`), showing ahead/behind relative to base in sidebar. "Update from base (rebase)" in context menu. Inline branch create form includes a base ref selector with grouped Local/Remote refs. Auto-fetches remote refs before creation
- **Edit File Button** — Diff tab toolbar includes "Edit file" button to open the file in the default editor
- **OSC 8 File Links** — Terminal `file://` URIs from OSC 8 hyperlinks now open in the system file opener
- **Tailscale Recheck** — Settings > Services tab includes a "Recheck" button for Tailscale HTTPS status
- **Profiling Infrastructure** — Scripts in `scripts/perf/` for IPC latency, PTY throughput, CPU recording, Tokio console, and memory snapshots. See `docs/guides/profiling.md`

### Changed
- **PTY write coalescing** — Terminal writes are accumulated per animation frame via `requestAnimationFrame` (~60/sec) instead of calling `terminal.write()` for every PTY event (hundreds/sec during burst output). Reduces xterm.js render passes and WebGL texture uploads
- **Async git commands** — All ~25 git commands converted to async with `tokio::task::spawn_blocking`, preventing git subprocess calls from blocking Tokio worker threads. `get_changed_files` merged from 2 sequential subprocesses to 1
- **Watcher-driven git cache** — `repo_watcher` invalidates git caches immediately on file system changes instead of relying on 5s TTL. TTL raised to 60s as safety net for missed watcher events. Most IPC calls hit cache (~0.2ms) instead of spawning git (~20-30ms)
- **Process name via syscall** — `proc_pidpath` (macOS) / `/proc/pid/comm` (Linux) replaces `ps` fork for terminal process detection. Eliminates ~100 fork+exec/min with 5 terminals open
- **MCP RwLock** — MCP upstream `HttpMcpClient` uses `RwLock` instead of `Mutex`. Tool calls use read lock (concurrent); only reconnect takes write lock
- **Double serialization eliminated** — PTY parsed events serialized once with `serde_json::to_value`, reused for both Tauri IPC emit and event bus broadcast
- **PTY read buffer** — Increased from 4KB to 64KB for natural batching of burst output, reducing IPC events during high-throughput agent output
- **Bundle splitting** — Vite `manualChunks` splits xterm, codemirror, diff-view, markdown into separate chunks. Lazy-load SettingsPanel, ActivityDashboard, HelpPanel with `lazy()` + `Suspense`
- **Conditional StatusBar timer** — 1s timer only runs when merged PR or rate limit is active, eliminating ~60 signal writes/min during normal operation
- **ActivityDashboard reactivity** — Removed `{ equals: false }` from snapshot signal; SolidJS default equality check prevents unnecessary `<For>` diffs every 10s
- **SmartButtonStrip** — Extracted as reusable split button component with dropdown, spinner, click-outside, error callbacks, last-used memory. Integrated in git-changes, git-branches, pr-popover

### Fixed
- **Browser mode parsed events** — Structured events (suggest, status-line, rate-limit, question, progress, etc.) now work in browser/remote mode via WebSocket, not just Tauri desktop.
- **Stale suggestion chips** — Follow-up suggestions no longer reappear from buffer re-scans during resize/tab-switch; requires agent idle state.
- **Git spawn error diagnostics** — "Spawn failed" errors now include the working directory path in the log message for easier debugging.
- **MCP upstream URL overflow** — Long URLs in the Services tab no longer push action buttons off-screen; URLs now truncate with ellipsis
- **Stale worktree pruning** — `get_worktree_paths` now runs `git worktree prune` before listing and skips entries whose directory no longer exists on disk
- **Commit textarea auto-expand** — Textarea grows with content using `scrollHeight`, switches to scrollable when exceeding max-height
- **Agent polling race** — Fixed `useAgentPolling` early return that prevented interval creation when sessionId was set after terminal add. Added 3-poll debounce before clearing agent status
- **False idle from silence timer** — Chrome-chunk arrivals no longer reset the silence timer, preventing false idle transitions during streaming output
- **Tailscale cert fallback** — Falls back to CLI cert provisioning on macOS App Store builds where Local API is unavailable
- **rustls CryptoProvider** — Explicitly install `ring` CryptoProvider at startup to prevent "no process-level CryptoProvider" panic

## [0.9.9] - 2026-04-02

### Added
- **Copy on select** — Auto-copy terminal selection to clipboard (enabled by default in Settings > Appearance)
- **Terminal bell styles** — Configurable bell: none, visual (screen flash), sound (via notification system), or both
- **Scroll shortcuts** — Cmd+Home (top), Cmd+End (bottom), Shift+PageUp, Shift+PageDown
- **Zoom pane** — Cmd+Shift+Enter maximizes/restores the active split pane
- **Ctrl+Tab / Ctrl+Shift+Tab** — Native tab switching via macOS NSEvent monitor (bypasses WKWebView interception)
- **Dictation auto-send** — Option to automatically press Enter after transcription completes
- **Environment flags UI** — Per-agent environment variable injection from Settings > Agents
- **--bare flag** — CLI option for minimal startup
- **ANSI anomaly logging** — Diagnostic logging for unusual terminal escape sequences (scroll-jump investigation)

### Changed
- **Watcher v3** — Replaced `notify-debouncer-full` with raw `RecommendedWatcher` and manual per-category debounce
- **PTY rendering** — Replaced DiffRenderer with cursor-up clamping for simpler escape sequence handling
- **Bell implementation** — Moved from xterm.js built-in `bellStyle` option to manual `onBell` handler with notification system integration
- **Prompt library shortcut** — Menu accelerator corrected from Cmd+K to Cmd+Shift+K (Cmd+K is clear scrollback)
- **Git panel shortcut** — Menu accelerator corrected from Cmd+Shift+G to Cmd+Shift+D (Cmd+Shift+G is diff scroll)
- **Tab switching** — Removed Cmd+Shift+[/] defaults (unreliable on non-US keyboards), Ctrl+Tab is now primary

### Fixed
- **Rate limit warning** stuck in status bar after expiry
- **Terminal CWD** falls back to active repo path when PTY reports no working directory
- **Agent events** — Plugin system now emits `agent-started` / `agent-stopped` events correctly
- **Copy-on-select** feedback — Shows "Copied to clipboard" in status bar
- **Keyboard shortcuts help** — Added 12 missing shortcuts to the help panel
- **Documentation** — Corrected Cmd+K → Cmd+Shift+K references across 6 doc files, updated tab switching docs

## [0.9.7] - 2026-03-26

### Added
- **Sidebar Plugin Panels** — New `ui:sidebar` capability lets plugins register collapsible panel sections in the sidebar below the branch list. Panels display structured data (items with icon, label, subtitle, badge, context menu) scoped per-repo. Built-in plan plugin migrated from Activity Center to sidebar panel
- **Multi-target context menu actions** — Plugins can now register actions in branch, repo, and tab context menus (not just terminal). New `registerContextMenuAction()` API with target types and typed context
- **Open in GitHub** — Branch and repo right-click context menus now include "Open in GitHub" (opens branch/repo on github.com) and "Open PR" (direct link to the PR if one exists)
- **Startup notification suppression** — PTY sessions now suppress Question, RateLimit, and ApiError notifications during the initial output burst (e.g. `claude --continue` replaying conversation history). Grace ends after 5s without output or 120s max

### Fixed
- **Plugin double-dispose crash** — Plugin disposables are now idempotent; calling `dispose()` twice no longer crashes with "undefined is not an object (evaluating 'listeners[eventId].handlerId')"
- **awaitingInput not cleared on idle→busy** — Question notifications are now properly cleared when the agent resumes work (idle→busy transition). The null→busy case is excluded since the agent hasn't been idle yet

## [0.9.6] - 2026-03-25

### Added
- **Inter-Agent Messaging** — New `messaging` MCP tool for agent-to-agent coordination. Agents register with their `$TUIC_SESSION` identity, discover peers via `list_peers`, and exchange messages via `send`/`inbox`. Dual delivery: real-time push via MCP channel notifications (SSE) when `--dangerously-load-development-channels` is active, plus polling fallback via inbox. Spawned Claude Code agents automatically get the channels flag. TUICommander acts as the messaging hub — no external daemon needed
- **Multi-instance socket coexistence** — Multiple TUICommander instances (e.g. release + dev build) now coexist safely. First instance binds `mcp.sock`, subsequent instances fall back to `mcp-{pid}.sock`. Bridge auto-discovers live sockets with `TUIC_SOCKET` env override. Stale sockets cleaned on startup
- **Enriched health endpoint** — `/health` now returns `uptime_secs`, `session_count`, and `socket_path` for monitoring
- **Session close reasons** — `session-closed` events include a `reason` field (`process_exit`, `explicit_close`) for debugging session lifecycle

### Changed
- **Terminal scroll tracking** — Consolidated 20 iteratively-patched scroll fixes into a self-contained `ScrollTracker` class with 26 unit tests. Replaces inline `trackedScrollState`, `lastKnownVisible`, and `updateTrackedScroll` with a testable state machine that handles visibility inference, alternate buffer guards, and re-entrancy suppression

### Fixed
- **Terminal scroll lock** — New write-based `ViewportLock` keeps the viewport anchored when user scrolls up to read. Programmatic scrolls (from agent output) are intercepted during `terminal.write()` and restored via xterm's `scrollToLine()` API. Zero overhead when at bottom
- **Session tab visibility** — MCP-created sessions now match to repos using ancestor path matching (subdirectory of repo root or worktree), fixing a race condition with branch stats loading
- **Question detection** — Removed `q.starts_with(t)` prefix match that could produce false positive ghost notifications on short screen rows
- **PTY creation consolidation** — Shell PTY creation in MCP transport now delegates to `spawn_pty_session`, fixing a missing `last_output_ms` insertion for REST-created sessions

## [0.9.5] - 2026-03-23

### Added
- **GitHub OAuth Login** — New "GitHub" tab in Settings with one-click Device Flow authentication. Stores token securely in OS keyring (macOS Keychain, Windows Credential Manager, Linux Secret Service). Eliminates manual PAT management and missing-scope issues. Token resolution priority: env vars → OAuth keyring → gh CLI
- **Branch Panel** — New Branches tab (4th tab) in the Git Panel with full branch management: checkout (with dirty-worktree stash/force/cancel dialog), create, delete (safe + force), rename, merge, rebase, push (auto-sets upstream), pull, fetch, inline search, context menu, stale dimming (>30 days), merged badge, ahead/behind counts, prefix folding, and recent branches from reflog. `Cmd+G` opens the Git Panel directly on the Branches tab; clicking the sidebar "GIT" vertical label also lands on Branches
- **Worktree Agent Bridge** — MCP `worktree action=create` now returns a `cc_agent_hint` field for Claude Code clients, guiding CC to spawn a subagent that works in the worktree using absolute paths. Works around CC's inability to change working directory mid-session
- **Auto-retry on API errors** — Terminal sessions automatically retry when the AI provider returns server errors (5xx, rate limits). Configurable per-agent in Settings
- **Plans Panel** — Scans `plans/` directory to populate the PlanPanel with project plans
- **HTML Preview** — New panel for previewing HTML files with "Open in Browser" action
- **Cmd+Q confirmation** — Shows a confirmation dialog when quitting with active terminal sessions

### Fixed
- **Terminal scrollbar jank** — Eliminated a redundant native scrollbar on the xterm viewport that was updating out of sync with xterm v6's custom scrollbar widget, causing a visible thumb-resize flash on each write
- **Terminal scroll stability** — Seven distinct root causes for viewport-jump-to-line-0 identified and fixed: escape-sequence jumps, buffer contraction drift, baseY staleness on idle sessions, alternate buffer corruption, hidden terminal viewportY drift, hidden→visible transition guards, and WebGL atlas rebuild timing
- **Suggest overlay** — Added close button (X) and anchored the suggest token regex to start-of-line to prevent false matches
- **File path linking** — Terminal file paths followed by sentence punctuation (`.`, `,`, `)`) are now correctly clickable
- **GitHub settings** — "Connect to GitHub" button now appears after disconnect or fetch failure
- **Config test initializer** — Added missing `auto_retry_on_error` field

### Removed
- **Lazygit integration** — Replaced by the native Branch Panel. `Cmd+G` is reassigned to the Branches tab

### Security
- Updated `tar` crate 0.4.44 → 0.4.45 to fix RUSTSEC-2026-0067/0068

## [0.9.4] - 2026-03-19

### Added
- **Cross-repo knowledge base** — New `knowledge` MCP tool powered by mdkb. Actions: `setup` (auto-provisions mdkb upstream per repo), `search` (hybrid BM25+semantic fan-out across repo groups), `code_graph` (cross-repo call graph queries), `status` (indexing status). Provisioned upstreams persist in `mcp-upstreams.json`
- **Stdio upstream `cwd` field** — MCP upstream servers using stdio transport can now specify a working directory. Required for mdkb which uses cwd as project root
- **Boot-time upstream auto-connect** — Saved MCP upstream servers in `mcp-upstreams.json` now connect automatically on app launch (previously required UI interaction)
- **CI Auto-Heal** — When CI checks fail on a branch with auto-heal enabled and an active agent terminal, TUICommander fetches the failure logs via `gh run view --log-failed`, waits for the agent to be idle, and injects the logs with a fix prompt. Up to 3 attempts per cycle. Toggle per-branch in the PR detail popover
- **PWA WebSocket auto-reconnect** — When the browser closes the WebSocket (e.g. mobile backgrounding), the terminal now auto-reconnects with exponential backoff (1s→30s, up to 10 attempts). A pulsing "Reconnecting" banner shows progress. PTY sessions survive on the server — no data loss
- **Chunked backlog streaming** — Initial PTY catch-up on WebSocket connect is now sent in 64KB chunks instead of one giant frame. Supports `?offset=N` for delta-only catch-up on reconnect, skipping already-received data

### Fixed
- **MCP stale session auto-recovery** — When a `tools/call` or SSE request arrives with a session ID the server no longer recognizes (e.g. after app restart), the session is re-registered automatically instead of returning a `-32600` error. Only requests missing the header entirely are rejected

### Changed
- **MCP tool rationalization** — Removed `git` tool (thin CLI wrappers CC does natively). Replaced with `github` tool (`prs` for batched PR+CI, `status` for cross-repo aggregate) and `worktree` tool (`list`, `create` with optional `spawn_session`, `remove`). Tool count 7→8, action count 24→21
- **Session output now includes exit status** — `session action=output` returns `exited` (bool) and `exit_code` (number|null) so agents know when a teammate has finished
- **Workspace list includes ahead/behind** — `workspace action=list` now returns `ahead`/`behind` counts for repos with remotes, eliminating follow-up calls

## [0.9.3] - 2026-03-18

### Added
- **Dictation instant mode** — Long-press threshold slider now starts at 0 (was 200ms). When set to 0, any keypress activates dictation immediately without short-press pass-through. UI shows "Instant" label

### Fixed
- **Terminal scroll jump on long sessions** — After long idle periods, the terminal viewport would jump to line 0 on any resize event. Root cause: `trackedScrollState.baseY` drifted from reality because xterm's `onScroll` doesn't fire when `baseY` grows while the user is scrolled up. Now updated on every write callback
- **Worktree orphan cleanup** — When a linked worktree was deleted externally, its terminals remained live in the store, preventing the stale branch from being removed from the sidebar. Now closes orphaned terminals automatically
- **MCP server instructions for agent teams** — Restored server identity ("terminal session orchestrator") and explicit `session action=create` / `agent action=spawn` workflow steps that were removed in the v0.9.2 slim-down. Added Claude Code-specific hint for teammate PTY creation (conditional on clientInfo)
- **Post-merge cleanup branch switch** — `switch_branch` invoke used wrong parameter name (`branch` instead of `branchName`), causing the post-merge cleanup step to fail silently
- **Tauri invoke parameter mismatches** — Fixed 5 broken `invoke()` calls: `close_pty` used `id` instead of `sessionId` (RepoSection, PrDetailPopover), `write_pty` used `id` instead of `sessionId` (pluginRegistry), `write_plugin_data` and `read_plugin_data` used `plugin_id` instead of `pluginId`
- **Close PTY error resilience** — Terminal close loops in worktree cleanup, PrDetailPopover, and RepoSection now catch errors from already-dead PTY sessions instead of aborting the entire cleanup
- **Bridge version not bumped** — `make bump` now includes `src-tauri/crates/tuic-bridge/Cargo.toml`

## [0.9.2] - 2026-03-18

### Added
- **Dictation long-press hotkey** — Replaced tauri-plugin-global-shortcut with tauri-plugin-user-input for push-to-talk activation. Now supports 140+ keys (vs the limited set before) and long-press detection: short press passes through as normal input, holding the key beyond a configurable threshold (default 400ms) starts dictation. Key repeat is automatically filtered. Threshold is adjustable in Settings > Dictation (200–1000ms)
- **Cmd+F search in diff panels** — DiffTab now supports `Cmd+F` text search via SearchBar + DomSearchEngine, matching the markdown viewer search experience
- **Copy Path in viewer tab context menus** — Right-click on diff, markdown (file type), and editor tabs to copy the file path to clipboard
- **Click-to-diff in Git Panel** — Changes tab: clicking a file row opens its diff directly. Log tab: clicking a file in an expanded commit opens its diff at that commit hash

### Changed
- **Slimmer MCP server instructions** — Removed redundant tool table from MCP instructions (tool schemas already describe actions), switched from markdown tables to compact lists

### Fixed
- **File operations in worktrees** — Markdown viewer, file browser, code editor, and git panels now correctly resolve file paths against the worktree directory instead of the main repo root. Previously, opening a markdown file or browsing files while on a linked worktree branch would fail with "file not found" or show files from the wrong branch
- **MCP bridge socket path** — tuic-bridge was looking for the Unix socket in `tuicommander/` instead of `com.tuic.commander/`, preventing MCP connections from Claude Code and other agents
- **Text selection in diff panels** — DiffTab and PrDiffTab now allow text highlighting and copying via `user-select: text`
- **Submodule entries in working tree status** — Submodules no longer appear as regular files in the Changes tab
- **SearchBar placeholder encoding** — Fixed literal `\u2026` showing instead of ellipsis character in "Find…" placeholder
- **SearchBar counter text wrapping** — "No results" text no longer wraps to a second line
- **PR badge click on non-active repo** — Clicking a PR status badge (e.g. "Conflicts") on a branch belonging to a non-active repo now correctly opens the PR detail popover instead of silently doing nothing
- **PWA input duplication with agents** — Live PTY sync sent Ctrl-U bundled with text in a single PTY write. Cooked-mode shells (bash/zsh) handled this correctly, but raw-mode apps (Claude Code/Ink, Aider) don't process Ctrl-U when bundled with text in the same read — causing progressive input duplication. Live sync is now disabled for detected agent sessions

## [0.9.1] - 2026-03-16

### Added
- **File browser content search** (`Cmd+Shift+F`) — full-text search across file contents with case-sensitive, regex, and whole-word options. Results stream progressively and are grouped by file. Click any result to open the file at the matched line. Binary files and files >1 MB are automatically skipped
- **Color picker for group colors** — Visual color picker dialog with 8 preset swatches, native browser color input, and clear button. Shared `ColorSwatchPicker` component used in sidebar and settings tabs ([#9](https://github.com/sstraus/tuicommander/pull/9), thanks @antoniovizuete)

### Fixed
- **File drag & drop** — Drag & drop now works correctly in Tauri. Replaced broken HTML5 `File.path` (undefined in Tauri webviews — Electron-only API) with `getCurrentWebview().onDragDropEvent()` which provides real absolute paths. When a terminal has an active PTY session, dropped files are forwarded as paths to the terminal (enabling Claude Code image drops). Otherwise, `.md`/`.mdx` files open in the Markdown viewer and all others in the Code Editor. A global `dragover`/`drop` `preventDefault` prevents the browser-navigation white screen when dropping onto non-terminal panels
- **Terminal scroll jump to top** — Resizing the terminal while scrolled up with pending output data no longer jumps to line 0. Root cause: `doFit()` mixed a fresh `buf.baseY` (inflated by incoming writes) with a stale `trackedScrollState.viewportY`, producing an inflated `linesFromBottom` that went negative when `fitAddon.fit()` shrank `newBase`. Fixed by using `trackedScrollState.baseY` for both sides of the subtraction
- **MCP Unix socket robustness** — A stale socket file from a crashed previous run no longer blocks MCP tool loading. `SocketGuard` RAII struct removes the socket on `Drop` (crash-safe cleanup). Bind retries up to 3 times (×100 ms) removing any stale file before each attempt. `get_mcp_status` liveness check upgraded from `socket_path().exists()` to a real `UnixStream::connect()` probe — preventing the bridge from returning `tools: []` against a dead socket
- **File browser: content search mode toggle icon** — The `C`/`F` mode toggle button in the file browser search bar was invisible due to a missing CSS size rule on the SVG. Fixed with explicit `width: 14px; height: 14px` on `.modeToggle svg`
- **`.tuic.json` scripts exclusion (security)** — Scripts (`setup`, `run`, `archive`) are never merged from the repo-local `.tuic.json` file. Only worktree and workflow settings are team-overridable; scripts must be configured locally per-developer to prevent arbitrary code execution via a checked-in config file
- **Windows: CMD window flash** — Background process spawns (git, agent detection, plugin execution, `where` lookups) no longer flash visible console windows on Windows. Applied `CREATE_NO_WINDOW` flag to all background `Command::new` callsites. Interactive spawns (IDE/terminal launches) unaffected. MCP stdio server stderr now forwarded to tracing on Windows instead of being silently dropped ([#7](https://github.com/sstraus/tuicommander/issues/7))
- **CI: Windows clippy** — Sidecar stub now creates `.exe` variant on Windows, fixing Tauri build.rs resource resolution
- **Tests: 34 broken test expectations** aligned with current implementation (mock mismatches, timing, security-excluded `.tuic.json` scripts)

## [0.9.0] - 2026-03-14

### Added
- **Git Panel** — Tabbed side panel (`Cmd+Shift+D`) replacing the Git Operations Panel floating overlay and standalone Diff Panel. Three tabs: Changes (staging/unstaging, commit with amend, discard, glob filter, per-file diff counts), Log (virtual scroll + Canvas commit graph with lane assignment and Bezier connections), Stashes (apply/pop/drop). History and Blame are collapsible sub-panels within Changes (not separate tabs). Keyboard navigation: Escape to close, Ctrl/Cmd+1–3 to switch tabs
- **Canvas-based commit graph** — Visual commit graph in the Log tab rendered on Canvas with lane assignment, 8-color palette, ref badges, and Bezier curve connections between parent/child commits
- **Ideas panel image paste** — `Ctrl+V` / `Cmd+V` pastes clipboard images into notes. Images saved to disk, displayed as thumbnails, and sent as absolute paths when forwarding to terminal (so AI agents can read them). Supports PNG, JPEG, WebP, GIF up to 10 MB. Image-only notes (no text) are allowed. Cleanup on delete
- **Ideas panel in-place edit** — Edit now preserves note identity (no ID change). `Escape` cancels edit mode
- **Archive script** — Per-repo lifecycle hook that runs before a worktree is archived or deleted; non-zero exit blocks the operation. Configurable via Settings → Repository → Scripts or `.tuic.json`
- **Repo-local config (`.tuic.json`)** — Team-shareable configuration file in the repository root. Three-tier precedence: `.tuic.json` > per-repo app settings > global defaults. Covers base branch, scripts, worktree storage, merge strategy, and more
- **PR Review button** — Review button in the PR Detail Popover spawns a terminal running the agent's "review" run config with interpolated PR variables (`{pr_number}`, `{branch}`, `{base_branch}`, `{repo}`, `{pr_url}`). Shown only when an active agent has a run config named "review"

### Changed
- **DiffPanel removed** — Standalone Diff Panel replaced by the Git Panel's Changes tab. `Cmd+Shift+D` now opens the Git Panel
- **Git Operations Panel removed** — Floating overlay replaced entirely by the docked Git Panel
- **Git Panel: History/Blame as sub-panels** — History and Blame moved from separate tabs to collapsible sub-panels within the Changes tab, reducing tab count from 5 to 3
- **Updater: beta channel removed** — Only stable and nightly update channels remain
- **Resume banner UX** — Now accepts Space or Enter to resume agent session; other keys dismiss the banner
- **Shell state derivation** — Moved shellState (busy/idle) from frontend timer-based derivation to Rust-authoritative AtomicU8 CAS transitions. Frontend syncs on remount via `get_shell_state` Tauri command
- **tuic-bridge standalone crate** — Extracted from main binary into an independent workspace crate for cleaner builds

### Fixed
- **Shell state false oscillation** — Mode-line ticks no longer cause false busy/idle transitions; question notifications fire correctly; completion sound suppressed when terminal is awaiting input; no blue tab flash on resize when idle
- **Split panes visible behind overlay** — Split panes now hide when an overlay tab (Git Panel, Settings, etc.) is active
- **Scroll position lost on fit** — Terminal scroll position is always restored after `fitAddon.fit()`
- **Repo watchers not started at runtime** — HEAD and repo watchers now start when adding a repository at runtime (not only on app launch)
- **Commit graph scope** — Graph follows HEAD only, matching the commit log scope
- **Plugin CORS** — `plugin://` protocol responses now include CORS headers for cross-origin access
- **Merged branch false positives** — Branches at the same SHA as main are excluded from the merged list
- **Intent body double space** — Intent body text trimmed after SGR strip to prevent leading/trailing whitespace
- **Plan-file notification spam** — Info sound no longer fires repeatedly from repeated plan-file detections
- **PTY output filtering** — Replaced `chrome_only` heuristic with per-row content check; replaced overly broad `)? ` filter with targeted code-try regex
- **Font inconsistency** — File list fonts harmonized to `--font-md` (13px) across all panels
- **Remote PR button overflow** — Button row layout and dismiss UX fixed in remote-only PR popover

### Performance
- **Branch select** — Three hot paths optimized in `handleBranchSelectInner`
- **File system** — `list_directory` and `search_files` made async; `search_files` rewritten with `ignore` crate for gitignore-aware walking; removed per-entry `canonicalize` overhead
- **Incremental compilation** — Enabled for release profile to speed up iterative builds
- **Git Panel IPC** — Suppresses fetch calls when panel is hidden

## [0.8.2] - 2026-03-11

### Added
- **TUIC_SESSION env var** — Every terminal tab gets a stable UUID injected as `TUIC_SESSION` in the shell. Use `claude --session-id $TUIC_SESSION` for tab-bound sessions that resume automatically on restart. Supported agents: Claude Code, Gemini CLI, Codex CLI
- **Git Operations Panel redesign** — Complete rewrite with 400px panel, rich status card (branch, ahead/behind, staged/changed/stash counts, last commit), background execution via `run_git_command`, inline feedback bar, searchable BranchCombobox, Create Branch form, rebase/cherry-pick in-progress UI, monochrome SVG icons, keyboard navigation (Escape to close, autofocus)
- **`get_git_panel_context` Tauri command** — Single IPC round-trip for all Git Operations Panel data (cached 5s TTL)
- **BranchCombobox shared component** — Searchable combobox with keyboard navigation for branch selection
- **File drag & drop** — Drag files from Finder/Explorer onto the terminal area to open them with the appropriate viewer (`.md`/`.mdx` → Markdown, others → Code Editor). Visual overlay during drag hover. Supports standalone files outside any repo
- **Markdown file association** — `.md`/`.mdx` files registered with TUICommander on macOS. Double-clicking a markdown file in Finder opens it directly in TUICommander
- **File browser: auto-refresh** — Directory watcher (notify crate) detects external file changes and refreshes automatically within ~1s, preserving selection by path
- **File browser: sort dropdown + UI polish** — Sort toggle replaced with compact inline dropdown (funnel icon) next to breadcrumb path. Parent row ("..") is now smaller and subtler
- **Claude Usage: rate-limit headers fallback** — Falls back to unified rate-limit response headers when per-model header data is unavailable, improving accuracy of the usage dashboard

### Changed
- **Updater: beta/nightly check moved to Rust** — `check_update_channel` replaces `fetch_update_manifest`. URLs hardcoded in Rust (SSRF-safe), 15s timeout, 64 KB size cap, typed results. TS store is now a pure state consumer with no URL constants or error regex
- **Post-merge cleanup: auto-stash** — Switch step now auto-stashes uncommitted changes instead of blocking. Dialog shows inline warning with optional "Unstash after switch" checkbox
- **Mobile Activity Feed: throttled grouping** — Items snapshot every 10s to prevent constant reordering with multiple active sessions
- **Claude Usage dashboard adaptive layout** — Dashboard adapts gracefully when only partial usage data is available, preventing empty columns

### Fixed
- **Ghost question notifications on PWA** — Question state now auto-clears when agent resumes work (status-line event)
- **Mobile table rendering** — Box-drawing characters preserve alignment via horizontal scroll (`white-space: pre`)
- **Mobile emoji rendering** — Unicode symbols (●, ○, ◉) forced to text presentation via `font-variant-emoji: text`
- **Updater CSP bypass** — Beta/nightly update manifest now fetched via Rust backend instead of the webview, bypassing CSP restrictions that blocked update checks. Missing channel releases shown as info, not error
- **Question detection reliability** — Stale pending state cleared so re-asked questions can refire; repaint-triggered false re-fires suppressed; screen-based detection via `last_chat_line` for accuracy; generalized prompt style recognition for Codex and Gemini
- **Rate-limit false positives** — Rate-limit events now gated on agent presence; terminals with no active agent no longer show spurious rate-limit badges
- **Rate-limit auto-expire** — Stale `rate_limited` state automatically clears after `retry_after_ms` elapses, preventing the badge from persisting beyond the actual limit window
- **Notification sound deduplication** — Plan-file info sound no longer fires multiple times per event; notification sounds decoupled from parsed event handlers to prevent double-firing
- **Sidebar auto-close** — Sidebar's focus-loss auto-close no longer dismisses the post-merge cleanup dialog mid-workflow

## [0.7.1] - 2026-03-08

### Changed
- **Notification sounds moved to Rust** — Audio playback moved from JS Web Audio API to Rust `rodio` crate. Eliminates AudioContext suspend issues on WebKit and works reliably in both Tauri and headless/remote modes
- **Transport table-driven mapping** — `mapCommandToHttp` refactored from 370-line switch to declarative `COMMAND_TABLE` for easier maintenance
- **Agent Teams simplified** — it2 shim infrastructure commented out; Agent Teams now uses env-var-only approach (`CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`) with direct MCP tool spawning
- **Mobile TerminalKeybar consolidated** — QuickActions merged into context-aware TerminalKeybar with agent-specific Yes/No buttons and Enter key for Ink TUI navigation
- **Intent token colorization** — Embedded ANSI codes from Ink renderers are now stripped from intent body text so dim-yellow color is uniform
- **Question detection simplified** — Removed challenged threshold; all silence-based questions use a single 10s timeout

### Fixed
- **Intent tokens visible in PWA** — `[[intent:...]]` and `[[suggest:...]]` structural tokens are now stripped from log lines served to PWA/REST consumers
- **PTY echo false question detection** — User-typed input echoed by PTY no longer triggers the silence-based question detector (500ms suppression window)
- **Headless reader question detection** — `extract_question_line` now applies to HTTP-created sessions, not just Tauri-spawned ones
- **Mobile input echo** — CommandInput sends `Ctrl-U` + text + Enter atomically to prevent duplicate echo
- **PluginManifest field naming** — TypeScript PluginManifest fields aligned to Rust serde camelCase serialization (`minAppVersion`, not `min_app_version`)
- **Notification subtask detection** — Parser now recognizes `⏵⏵` (U+23F5) prefix in addition to `››` (U+203A) for Claude Code active subtask counting; restored 10s notification deferral
- **Agent session lifecycle events** — MCP-spawned sessions now emit `session-created` and `session-closed` events so they appear as tabs and clean up correctly

## [0.7.0] - 2026-03-06

### Added
- **Markdown search** — `Cmd+F` now works in the markdown viewer with DOM-based text search, cross-element matching, highlight navigation, case/regex/whole-word toggles, and shared SearchBar component (also used by terminal search)
- **VT100 log extraction for mobile** — New `VtLogBuffer` per session uses a full VT100 parser to extract clean log lines from PTY output. Alternate-screen TUI apps (vim, htop, Claude Code) are suppressed — no garbled screen renders in mobile output. Accessible via `GET /sessions/:id/output?format=log` (returns `{lines, total_lines}`) and `WS /sessions/:id/stream?format=log` (catch-up on connect, then 200ms polling frames as `{type:log,lines:[...],offset:N}`). Mobile `OutputView` component now uses `format=log` for both initial fetch and live streaming
- **Session-aware agent resume** — When an agent is detected running in a terminal, TUICommander automatically discovers its session UUID from the filesystem and persists it per-terminal. On restore, uses the agent-specific `--resume <uuid>` for exact session matching. Supported: Claude Code (`~/.claude/projects/`), Gemini CLI (`~/.gemini/tmp/`), Codex CLI (`~/.codex/sessions/`). Multiple concurrent agents are handled via deduplication. Non-discoverable agents (Aider, Amp, etc.) fall back to their static resume commands. Context-menu "Launch Agent" now auto-executes the launch command without requiring a banner click
- **MCP bridge as Tauri sidecar** — `tuic-bridge` ships with the app and auto-configures MCP on first launch for Claude Code, Cursor, Windsurf, VS Code, Zed, Amp, Gemini
- **MCP `tools/list_changed` SSE notification** — Connected MCP clients receive live tool-list updates when upstream tool lists change
- **MCP Proxy Hub** — TUICommander now aggregates upstream MCP servers and exposes them through its own `/mcp` endpoint. Configure HTTP and stdio upstream servers in Settings > Services > MCP Upstreams; their tools are automatically available to any MCP client (Claude Code, Cursor, VS Code) connecting to TUIC. Features: tool namespace prefixing (`{upstream}__{tool}`), per-upstream tool allow/deny filters, circuit breaker (3 failures → open, 1s–60s exponential backoff, 10 retries → permanent failure), 60-second health checks, hot-reload on config save, credential storage via OS keyring, environment sanitization for stdio children, SSE status events, and self-referential URL detection
- **Worktree Manager panel** — Dedicated overlay (`Cmd+Shift+W` or Command Palette) listing all worktrees across repos with branch name, repo badge, PR state, dirty stats, and last commit timestamp. Features: orphan detection with Prune action, repo filter pills + text search, multi-select with batch delete and batch merge & archive, single-row actions (Open Terminal, Delete, Merge & Archive). Main worktrees have destructive actions disabled
- **Terminal CWD tracking via OSC 7** — Terminals detect working directory changes via OSC 7 escape sequences. When a terminal cd's into a known worktree, the tab automatically reassigns to that worktree's branch. Supports restart recovery via Rust-side cwd persistence.
- **Remote PTY session tab styling** — Sessions created via HTTP/MCP now display with amber tab color and "PTY:" name prefix for instant visual distinction from local terminals
- **Multi-agent status line detection** — Output parser now recognizes status lines from Claude Code (✢/·/asterisk), Aider (Knight Rider scanner + token reports), Codex CLI (bullet spinner), GitHub Copilot CLI (∴/●/○ indicators), Gemini CLI, Amazon Q, and Cline (braille dots). Tab titles update correctly for all supported agents
- **MCP workspace tool** — New `workspace` MCP tool with `list` (all open repos with groups, worktrees, branch, dirty status) and `active` (currently focused repo) actions
- **MCP notify tool** — New `notify` MCP tool with `toast` (temporary notification with info/warn/error level) and `confirm` (blocking confirmation dialog, localhost-only) actions
- **Plugin context menu actions** — Plugins can register custom actions in the terminal right-click "Actions" submenu via `host.registerTerminalAction()`. Actions receive a context snapshot (sessionId, repoPath) captured at right-click time, support dynamic `disabled` callbacks, and auto-cleanup on plugin unload. Requires new `ui:context-menu` capability
- **Plan Panel** (`Cmd+Shift+P`) — New right-side panel showing plan files for the active repository. Plans are detected from agent output via structured events, filtered by active repo, and auto-open as background tabs on first detection. Frontmatter is stripped from rendered content. Panel visibility and width persist across restarts
- **Agent Teams it2 shim** — Bash shim at `~/.tuicommander/bin/it2` emulates iTerm2 CLI for Claude Code Agent Teams. Supports `session split`, `run`, `close`, and `list`. PTY env injection sets `ITERM_SESSION_ID`, `TERM_PROGRAM`, and prepends shim to `PATH`. Enable via Settings > General > Agent Teams
- **Suggest follow-up actions** — Agents can propose follow-up actions via `[[suggest: ...]]` tokens. Desktop shows a floating chip bar (SuggestOverlay) with 30s auto-dismiss; mobile shows horizontal scrollable pills above CommandInput. Configurable in Settings > Agents
- **Mobile companion UI redesign** — Hero metrics header with active/awaiting counts, elevated session cards with rich sub-rows (intent, task, progress, usage), error and rate-limit info bars with live countdown, suggest follow-up chips, frosted glass bottom tabs, connection status in settings, 16px input font to prevent iOS auto-zoom
- **Quick Branch Switch** (`Cmd+B`) — Fuzzy-search dialog to switch branches instantly. Shows all local and remote branches for the active repo with current/remote/main badges. Remote branches auto-checkout as local tracking branches
- **Move terminal to worktree** — Right-click a terminal tab → "Move to Worktree" submenu to move the terminal to a different worktree. Also available via Command Palette with dynamic "Move to worktree: <branch>" entries
- **Customizable keybindings** — Click the pencil icon next to any shortcut in Help > Keyboard Shortcuts to rebind it. Conflict detection, per-shortcut reset, and "Reset all to defaults" button. Overrides persist in `keybindings.json`
- **Tip of the Day improvements** — Expanded from 18 to 31 tips covering all discoverable features. Larger fonts, brighter colors, sliding dot window (max 7 visible). Fixed click-through bug on arrows and dots
- **Post-merge cleanup dialog** — After merging a PR from the popover, a stepper dialog offers checkable steps: switch to base branch (with dirty state detection), pull (ff-only), delete local branch (closes terminals first), delete remote branch (handles "already deleted" gracefully). Steps execute sequentially via Rust backend (not PTY). Available from both local PR popover and remote-only PR popover. Also replaces the old MergePostActionDialog for worktree cleanup — when `afterMerge=ask`, the same unified dialog includes an archive/delete worktree step with an inline selector
- **Unseen terminal status dot** — Purple dot on terminals that completed work while the user was viewing a different terminal. Clears when the terminal is selected. Branch/worktree icons in the sidebar also show purple when containing unseen terminals
- **PR diff panel tab** — View Diff button in PR popover opens a dedicated panel tab with collapsible file sections, dual line numbers, and color-coded additions/deletions
- **Dismiss/Show Dismissed for remote-only PRs** — Hide irrelevant remote PRs from the sidebar; "Show Dismissed" toggle brings them back
- **Approve button for remote-only PRs** — Submit an approving review via GitHub API directly from the PR popover
- **Slash menu detection** — Output parser detects `/command` menus from screen bottom rows; mobile PWA renders a native bottom-sheet overlay for selection
- **GitHub merge method auto-detection** — Merge method selected from repo's allowed methods via GitHub API; auto-fallback to squash on HTTP 405 rejection
- **Mobile PWA enhancements** — TerminalKeybar (Ctrl+C/D/Tab/Esc/arrows), CLI command widget (agent-specific quick commands), offline retry queue for write_pty, session kill/new, search/filter in output, semantic log line colorization, slash menu overlay, connectivity indicator, isolated CSS (`mobile.css`), WebSocket state deduplication

### Changed
- **Progressive worktree loading** — `refreshAllBranchStats` now uses two-phase progressive loading. Phase 1 (`get_repo_structure`) returns worktree paths and merged branches instantly, so WorktreeManager rows appear immediately. Phase 2 (`get_repo_diff_stats`) fills in diff stats and timestamps progressively. Auto-archive of merged worktrees runs after Phase 1 instead of waiting for all stats
- **MCP cross-platform IPC transport** — MCP server uses Unix domain socket on macOS/Linux and named pipe (`\\.\pipe\tuicommander-mcp`) on Windows. `tuic-bridge` sidecar now works on all platforms. Bridge path is verified and updated on every app launch (not just first install)
- **MCP bridge path auto-update** — `ensure_mcp_configs()` runs on every launch, detects stale bridge paths in agent configs (from reinstalls, updates, or moves) and updates them automatically
- **MCP session output ANSI stripping** — MCP session output now strips ANSI codes by default (pass `format=raw` to preserve)

### Fixed
- **False question notification on user-typed input** — User-submitted lines echoed by PTY no longer trigger question detector
- **Voice dictation TOCTOU race on rapid start** — `compare_exchange` prevents duplicate recording sessions
- **Voice dictation final transcription accuracy** — Final transcription uses full captured audio instead of tail-only for improved accuracy
- **DictationToast lifecycle** — Removed duplicate event subscription causing stale toast state
- **macOS TCC permission prompts** — App was triggering "would like to access Desktop/Documents" dialogs due to filesystem probing in Claude Usage slug resolver, terminal path canonicalization, and file dialogs without defaultPath. All four code paths now guard against TCC-protected directories
- **Tab/sidebar animations not playing** — `pulse-opacity` keyframes defined in `global.css` were silently ignored by CSS Modules (scoped name mismatch). Moved keyframes into each module file; activity dots, busy indicators, and awaiting-input pulses now animate correctly
- **Rate-limit false positives** — Rate-limit pattern matches are now suppressed when the terminal is actively producing output (busy state), eliminating noise from agents reading code that contains rate-limit strings
- **Prompt Library focus loss** — Terminal now regains focus after prompt injection from the Prompt Library drawer
- **False positive API error** — Removed overly generic "request failed unexpectedly" from copilot-auth-error pattern, was triggering on normal Claude Code output

## [0.6.0] - 2026-02-28

### Added
- **Plugin filesystem write/rename** — New `fs:write` and `fs:rename` capabilities allow plugins to write and rename files within `$HOME` with path-traversal validation
- **Plugin panel message bridge** — `openPanel()` accepts `onMessage` callback for structured iframe→host messaging; `PanelHandle.send()` delivers host→iframe messages. Replaces fragile global `window.addEventListener("message")` pattern
- **Plugin panel CSS theme injection** — CSS custom properties (`--bg-*`, `--fg-*`, `--border*`, etc.) are automatically injected into plugin panel iframes, so plugins inherit the app theme without manual color copying
- **Auto-delete branch on PR close** — Per-repo setting (off/ask/auto) to automatically delete local branches when their GitHub PR is merged or closed. Handles worktree cleanup, dirty-state escalation, and main-branch protection
- **Worktree system overhaul** — Configurable storage strategies (sibling, app dir, inside-repo), three creation flows (dialog with base ref, instant, right-click quick-clone), hybrid branch naming (`{source}--{random}`), merge & archive workflow, external worktree detection via `.git/worktrees/` monitoring, per-repo worktree settings with global defaults
- **Centralized error log panel** — Ring-buffer logger captures all errors, warnings, and info from app, plugins, git, network, and terminal subsystems. Filterable overlay panel with level tabs, source dropdown, and text search. Status bar badge shows unseen error count. Keyboard shortcut: `Cmd+Shift+E`
- **Plugin log forwarding** — Plugin `host.log()` calls now appear in the centralized error log panel alongside app-wide logs
- **Agent-scoped plugins** — `agentTypes` manifest field restricts plugin output watchers and structured event handlers to terminals running specific agents (e.g. `["claude"]`). Universal plugins (empty array) continue to receive all events
- **File browser → Markdown viewer routing** — `.md`/`.mdx` files opened from the file browser now open in the Markdown panel instead of the code editor
- **Plugin CLI execution** — `exec:cli` capability allows plugins to run whitelisted CLI binaries (sandboxed: allowlist, timeout, stdout limit, trusted-directory validation)
- **Session prompt tracking** — Built-in `sessionPromptPlugin` reconstructs user-typed input from PTY keystrokes and displays in Activity Center
- **Input line buffer** — Rust-side virtual line editor (`input_line_buffer.rs`) reconstructs typed input from raw PTY keystroke data, supporting cursor movement, word operations, and Kitty protocol sequences
- **mdkb Dashboard plugin** — External installable plugin for viewing mdkb knowledge base status, memories, and configuration
- **API error detection** — Output parser detects API errors (5xx, auth failures) from agents (Claude Code, Aider, Codex CLI, Gemini CLI, Copilot) and provider-level JSON error formats (OpenAI, Anthropic, Google, OpenRouter, MiniMax). Triggers error notification sound and logs to centralized error panel
- **Rust-backed log ring buffer** — Warn/error entries survive webview reloads via `push_log`/`get_logs` Tauri commands
- **Switch Branch submenu** — Main worktree context menu with dirty-tree stash prompt and running-process guard
- **Merged badge** — Branches merged into main show a "Merged" badge in the sidebar
- **Info notification sound type** — Added "info" to per-event notification sounds
- **Tab bar overflow menu** — Right-click scroll arrows to see clipped tabs; `+` button always stays visible
- **Focus-aware dictation** — Transcribed text inserts into focused input element instead of always targeting terminal PTY
- **Auto-fetch interval** — Per-repo setting to periodically `git fetch --all` in the background (5/15/30/60 min), keeping branch stats and ahead/behind counts fresh without manual intervention
- **LLM intent declaration** — Agents emit `[[intent: <action>]]` tokens that the output parser captures and displays in the Activity Dashboard, showing real-time work intent alongside user prompts
- **Mobile Companion UI** — Phone-optimized PWA at `/mobile` for monitoring AI agents remotely. Session list with status cards, live output with quick-reply chips, question overlay banner, activity feed, notification sounds. Installable via Add to Home Screen on iOS Safari and Android Chrome
- **Streaming dictation with VAD** — Real-time partial transcription during push-to-talk via adaptive sliding windows (1.5s→3s). Voice Activity Detection energy gate skips silence to prevent hallucinations. Floating toast shows partial text above status bar. No new dependencies — built entirely on whisper-rs

### Changed
- **`get_repo_summary` single-IPC** — New Rust command collapses worktree paths + merged branches + per-path diff stats into one round-trip, replacing N+2 separate IPC calls in `refreshAllBranchStats`
- **RPC deduplication** — Concurrent identical idempotent (GET) RPC calls are coalesced into a single in-flight request
- **StatusBar shared timer** — Merged two separate 1-second intervals (rate-limit countdown + PR grace period) into one
- **Terminal resize cleanup** — Removed redundant Tauri window resize listener (ResizeObserver already handles this)
- Agent session restore now shows a clickable banner instead of auto-injecting the resume command
- Migrated ~200 `console.error`/`console.warn` calls to centralized `appLogger` across terminal, hooks, stores, UI components, plugins, and utilities (waves 1-4)
- Activity Dashboard shows last user prompt (>= 10 words) as sub-row with tooltip, now native Rust implementation
- OSC 8 hyperlinks in terminal now open in system browser correctly

### Fixed
- Worktree removal now respects the `deleteBranchOnRemove` setting instead of always deleting the local branch
- File path link underline no longer flickers on mouse hover (cached link provider)
- Rate limit and usage limit badges no longer trigger redundantly on terminal resize
- Terminal focus no longer silently switches to a terminal from another repo
- Rapid branch switching no longer creates duplicate terminals (serialization lock)
- HEAD-changed events during branch rename no longer lose terminal state
- Push-to-talk race condition — fast key release no longer drops transcription
- Claude usage timeline gaps — flush orphan tokens from active sessions
- Merged branch detection hardened with file I/O probing and 5s TTL cache
- **Activity Dashboard state inconsistencies** — `setActive()` no longer resets `shellState` to null; busy flag reconciliation on every PTY chunk prevents "—" status for working terminals; agent polling now covers all terminals (not just the active one)
- **Rate-limit false positives** — Added `line_is_source_code()` guard so agents reading `output_parser.rs` no longer trigger their own rate-limit patterns
- **False "awaiting input" indicator** — Silence-based question detector threshold raised from 5s to 10s; added `line_is_likely_not_a_prompt()` guard to filter code, markdown, and long lines
- **Output parser false positives** — Status line detection now skips diff output, code listings, and block comments; intent parsing requires line-start/whitespace anchor; rate limit and API error detection uses ANSI-stripped text to prevent escape-code bridging (e.g. "story 429" no longer triggers HTTP 429 detection)

### Removed
- `showAllBranches` toggle (replaced by Switch Branch submenu)
- `sessionPromptPlugin` built-in (replaced by native Rust last-prompt tracking)

### Documentation
- FEATURES.md: documented tab pinning, branch sorting, Kitty keyboard protocol, PTY pause/resume, MCP registration with Claude CLI

### Security
- **Plugin exec binary resolution hardened** — Removed `which`/`where` PATH lookup; binary resolution now uses only hardcoded trusted directories with symlink canonicalization to prevent symlink attacks
- **Plugin exec stderr truncated** — Error messages from failed CLI commands now truncate stderr to 256 bytes to prevent leaking secrets

### Housekeeping
- **Removed dead wizStoriesPlugin built-in** — Extracted to external plugin; orphaned source and tests cleaned up
- **Replaced wiz-specific example plugins** — `wiz-stories` and `wiz-reviews` examples replaced with generic `report-watcher` and `claude-status` (demonstrates agentTypes)
- **Ideas audit** — Reclassified 4 ideas: PR Merge Readiness → done, Worktree Status Refresh → done (implemented via revision-based reactivity), Structured Agent Output → rejected (requires upstream adoption), Analytics/Editor Settings clarified (editors done, analytics deferred)
- **Plugins submodule updated** — registry.json and README cleaned up, mdkb-dashboard added

### Planned
- **Tab scoping per worktree** — Each worktree/branch will have its own isolated set of tabs instead of sharing a global tab list

### Infrastructure
- **Nightly workflow: move tip tag** — Cleanup job now force-moves the `tip` git tag to the current commit before building, so the release always points to HEAD
- **Makefile: unified CI targets** — Replace `build-github-release` / `publish-github-release` / old `github-release` with two clean targets: `make nightly` (push + tip tag) and `make github-release BUMP=patch` (version bump + tag + CI + publish)
- **Makefile: github-release fixes** — `cargo check` stderr no longer suppressed; run ID lookup matches by commit SHA to avoid race conditions

---

## [0.5.4] - 2026-02-24

### Terminal

- **Ghostty terminal identity** — Switch from kitty to ghostty for Claude Code's terminal detection allow-list (CC v2.1.52 compatibility)
- **Shift+Enter multi-line input** — Sends `\x1b\r` (ESC+CR) for multi-line newlines in Claude Code and other CLI apps
- **Shift+Tab focus fix** — Prevents browser focus navigation while letting xterm send CSI Z to PTY
- **Kitty flags initial sync** — Race condition fix: query kitty flags on listener attach to avoid missed push events
- **Tab close focus transfer** — Closing the active tab now properly focuses the next tab via `handleTerminalSelect` (includes `ref.focus()`)

### Infrastructure

- **Transport layer compliance** — `get_kitty_flags` routed through `usePty`/`transport.ts` with HTTP handler for browser mode
- **Linux CLI resolution** — Added `/usr/bin` to `extra_bin_dirs` for minimal desktop environments
- **Nested session guard** — `env_remove("CLAUDECODE")` prevents "cannot launch inside another CC session" error

### Fixed

- **Windows clippy errors** — Unused variables and collapsible ifs
- **rAF close-all guard** — Prevent crash when concurrent tab closes race with deferred focus callback

---

## [0.5.0] - Unreleased

### Plugin System

- **External plugin loading** — Plugins live in `~/.config/tui-commander/plugins/{id}/` and are loaded at runtime via the `plugin://` URI scheme; hot reload when files change on disk
- **Plugin Settings tab** — Install plugins from a ZIP file or URL, enable/disable, uninstall, view per-plugin logs
- **Community registry / Browse tab** — Discover and install plugins from `sstraus/tuicommander-plugins`; 1-hour TTL cache with manual refresh
- **`tuic://` deep link scheme** — `tuic://install-plugin?url=…`, `tuic://open-repo?path=…`, `tuic://settings?tab=…`
- **Per-plugin error logging** — 500-entry ring-buffer logger per plugin; errors from lifecycle hooks and watchers captured automatically
- **Capability-gated PluginHost API** — Tier 1 (activity/watchers), Tier 2 (read-only state), Tier 3 (PTY write, markdown panel, sound), Tier 4 (whitelisted Tauri invoke)
- **Built-in plugin toggle** — Plan and Stories plugins can be disabled from Settings → Plugins
- **Activity Center bell** — Toolbar bell replaces the plan button; plugins contribute sections and items; supports per-item dismiss and "Dismiss All"
- **4 sample plugins** in `examples/plugins/` demonstrating all capability tiers
- **Plugin filesystem API** — `fs:read`, `fs:list`, `fs:watch` capabilities for sandboxed file access within `$HOME` (10 MB limit, glob filtering, debounced watching via `notify`)
- **Plugin data HTTP endpoint** — `GET /api/plugins/{id}/data/{path}` exposes plugin data to external HTTP clients

### Terminal

- **Detachable terminal tabs** — Float any terminal tab into an independent OS window; re-attach on close
- **Find in Terminal** (`Cmd+F`) — In-terminal search overlay with match count and navigation
- **Configurable keybindings** — Remap any shortcut in Settings → Keyboard Shortcuts; persisted to `~/.config/tui-commander/keybindings.json`
- **iTerm2-style Option key split** — macOS: left Option sends Meta (for Emacs/readline), right Option sends special chars; configurable per repo
- **Per-repo terminal meta hotkeys** — Override Option key behavior per repository in Settings

### Settings Panel

- **Split-view layout** — Vertical nav sidebar + content pane replaces the old dialog
- **Repos in Settings nav** — Each repo appears as a nav item with deep-link open support
- **Keyboard Shortcuts tab** — Browse and rebind all app actions
- **About tab** — App version, links, acknowledgements
- **Appearance tab** — Absorbs former Groups tab; theme, color, font settings in one place
- **Global repo defaults** — Set base branch, color, and other defaults; per-repo settings override only what differs

### File Browser & Editor

- **File browser panel** (`Cmd+E`) — Tree view of the active repository with git status indicators, copy/cut/paste, context menu
- **CodeMirror 6 code editor** — Full editor panel with tab system, syntax highlighting, and file browser integration
- **Markdown edit button** — Pencil icon in MarkdownTab header opens the file in the code editor
- **Clickable file paths** — File references in diff and code panels open in the editor or focused in the IDE
- **Panel search** — Search within code and diff panels
- **Mutually exclusive panels** — File browser, Markdown, and Diff panels are now mutually exclusive to save screen space
- **Drag-resize** — Panel dividers are draggable

### Git & GitHub

- **Diff panel commit dropdown** — Select any recent commit to diff against; Working / Last Commit scope toggle
- **PR notification rich popover** — Click the bell to see PR title, CI status, review state, and open in browser
- **Plan file detection** — Toolbar button lights up when an agent creates a plan file in the active repo
- **GitHub API rate limit handling** — Graceful backoff and UI indicator when GitHub API rate limit is hit

### Agent Support

- **New agents** — Amp, Jules, Cursor, Warp, Ona; brand SVG logos for all supported agents
- **Silence-based question detection** — Recognizes interactive prompts for unrecognized agents via output silence heuristic
- **MCP tools consolidation** — 21 individual MCP tools replaced by 5 meta-commands

### Cross-Platform

- **Windows compatibility** — Platform-aware shell escaping (cmd.exe vs POSIX), foreground process detection via `CreateToolhelp32Snapshot`, Windows paths in `resolve_cli`, IDE detection/launch, `if exist` syntax for lazygit config detection

### Other Added

- **Command Palette** (`Cmd+P`) — Fuzzy search across all app actions with recent-first ordering
- **Activity Dashboard** (`Cmd+Shift+A`) — Real-time view of all terminal sessions and agent status
- **Park Repos** — Right-click any repo to park it; sidebar footer button shows parked repos with badge count
- **Repository groups context menu** — Right-click any repo to "Move to Group" with "New Group..." option
- **Lazy terminal restore** — Terminal sessions materialize only when clicking a branch, not on startup
- **Check for Updates menu** — In both app menu and Help menu
- **Repo watcher** — Shared file watcher for automatic panel refresh on `.git/` changes
- **Context menu submenus** — ContextMenu supports nested children
- **Remote access QR code** — Shows actual local IP address; HTTPS-only install links; firewall reachability check
- **Auto-hide closed/merged PRs** — PR notifications for closed or merged PRs are automatically dismissed

### Changed

- **Display name** — "TUI Commander" renamed to "TUICommander" across the codebase
- **UX density** — Tighter status bar (22px), toolbar (35px macOS), and sidebar row spacing to match VS Code density
- **Browser/remote mode** — Full compatibility with MCP session events, CORS for any origin, IPv4 binding
- **Status bar icons** — All text labels replaced with monochrome SVG icons; buttons reordered
- **HelpPanel** — Simplified to app info and resource links; keyboard shortcuts moved to Settings
- **Sidebar design** — Flat layout; harmonized git actions and footer; SVG branch/asterisk icons
- **Tab creation UX** — `+` button creates new tab; split options on right-click only
- **CLI resolution** — All `git` and `gh` invocations route through `resolve_cli()` for reliable PATH in release builds
- **Diff panel shortcut** — Remapped from `Cmd+D` to `Cmd+Shift+D`
- **Data persistence guard** — `save()` blocks until `hydrate()` completes to prevent wiping `repositories.json`

### Fixed

- **Lazygit pane ghost terminal** on close
- **xterm fit() minimum dimensions** — Guard prevents crash on zero-size terminal
- **Terminal reattach fit** after floating window closes
- **Splash screen timing** — Deferred removal until stores are fully hydrated
- **Markdown viewer refresh** — Viewer now refreshes after saving a file in the code editor
- **Window-state corruption** — Guard against zero-dimension or off-screen persisted state causing PTY garbage
- **IDE detection in release builds** — `resolve_cli` probes well-known directories
- **Multi-byte UTF-8 panic** — Fixed in rate-limit debug output
- **International keyboard support** — Correct handling of intl input; fewer rate-limit false positives
- **Tab drag-and-drop** — Fixed by working around Tauri's internal drag handler
- **Left Option key state leak** — Reset on `altKey=false` to prevent stuck Meta state
- **PromptDialog hidden on mount** — Dialog now shows correctly when first rendered
- **Browser-mode init freeze** — Fixed hang when session cookie expires
- **Silent failures and memory leak** — P1 issues resolved (floating promises, missing cleanup)
- **Drag-over visual feedback** — Group sections show drop indicator during drag
- **Tab store mutual exclusivity** — Fixed markdown wheel scroll by enforcing only one tab store active at a time
- **Browser mode PTY creation** — Fixed ConnectInfo extraction and keybinding conflicts in remote mode

---

## [0.3.0] - 2026-02-19

### Added
- **Auto-update** - Check for updates on startup via tauri-plugin-updater, download progress badge in status bar, one-click install and relaunch
- **Prevent system sleep** - keepawake integration prevents sleep while agents are working (configurable in Settings)
- **Usage limit badge** - Detects Claude Code "You've used X% of your weekly/session limit" messages and displays a color-coded badge in status bar (blue < 70%, yellow 70-89%, red pulsing >= 90%)
- **Ideas panel** - Renamed Notes to Ideas with lightbulb icon, send-to-terminal and delete actions
- **Terminal session persistence** - Terminal sessions survive app restarts, with activeRepoPath live-sync
- **GitHub GraphQL API** - Replaced `gh pr list` CLI with direct GraphQL for PR statuses, CI checks, and token resolution
- **HEAD file watcher** - Watches `.git/HEAD` for branch changes instead of polling
- **Build & release targets** - Makefile targets for `build-github-release` and `publish-github-release`

### Changed
- **Git status via file reads** - Read branch and remote URL from `.git` files instead of subprocess for better performance
- **Status bar overflow** - Handles long content gracefully
- **Color picker** - Added to settings for theme customization
- **Default theme** - Changed to VS Code Dark, reordered theme lists

### Fixed
- **Empty GitHub token** - Filter empty strings from `gh_token` crate, fall back to `gh auth token` CLI
- **Agent resume commands** - Updated resume commands for OpenCode and Aider
- **Download progress bar** - Fixed layout in Dictation Settings
- **PTY environment** - Set `TERM=xterm-256color`, `COLORTERM`, and `LANG` for proper color and UTF-8 support
- **Branch name overflow** - Text ellipsis on long branch names in sidebar
- **Branch name styling** - Font size and color consistency
- **Worktree button** - Disabled during creation to prevent double-clicks
- **CI builds** - Linux `libasound2-dev` dependency, macOS notarization, Windows process group guard

---

## [0.2.0] - 2026-02-18

### Added
- **Terminal context menu** - Split right/left/down/up, reset terminal, change title
- **PR state badges** - Replace CI ring with merge/review state badges in sidebar
- **PR clickable links** - PR number opens GitHub in browser
- **Rate limit warning** - Badge in status bar when AI agents hit rate limits
- **Question detection** - Recognizes interactive prompts in terminal, shows ? icon in sidebar
- **Dock badge count** - macOS dock badge for attention-requiring notifications
- **Auto-show PR popover** - Optional setting to auto-display PR details
- **Splash screen** - Branded loading screen on app start
- **Repo header context menu** - Right-click on repo header in sidebar
- **Smart branch terminal spawn** - Auto-spawns terminal only on first branch select; respects user intent when all tabs are closed

### Changed
- **Design system tokens** - Migrated all hardcoded CSS values to CSS custom properties
- **WCAG AA compliance** - Theme-aware text-on-color system, contrast fixes across all UI elements
- **Standardized sizing** - Consistent button, badge, and input dimensions
- **Sci-fi worktree names** - More creative auto-generated worktree names
- **OSC title cleaning** - Filters shell script noise and extracts useful command names
- **Lazygit tab naming** - Explicitly sets tab name to avoid polluted OSC titles
- **Tauri webview build targets** - Optimized build configuration

### Fixed
- **macOS "Restored session" message** - Suppressed by setting TERM_PROGRAM in PTY
- **PR popover layout** - Improved readability and positioning
- **Hotkey macOS symbols** - Correct modifier symbol translation
- **Sidebar badge layout** - Proper alignment and spacing
- **MCP HTTP port conflict** - Server falls back to localhost on port conflict
- **WebGL canvas fallback** - Graceful degradation when WebGL addon fails
- **ErrorBoundary crash screen** - Shows recovery UI instead of blank screen

---

## [0.1.0] - 2026-02-04

### Added
- Initial TUICommander implementation
- **Multi-terminal support** - Up to 50 concurrent PTY sessions
- **Repository sidebar** - Hierarchical view of repositories with branches and worktrees
- **Tab bar** - Terminal tabs with keyboard shortcuts (Cmd+1-9)
- **Git worktree integration** - Create and manage git worktrees from the UI
- **Per-pane zoom** - Independent font size control per terminal (Cmd+Plus/Minus)
- **VS Code / Claude Code launchers** - Quick access buttons in status bar
- **Markdown preview panel** - Toggle with MD button
- **Diff preview panel** - Toggle with Diff button
- **Session persistence** - Terminals maintain state across tab switches
- **Branch-terminal association** - Terminals are tracked per branch

### Architecture
- **Frontend**: SolidJS + TypeScript + Vite
- **Backend**: Tauri (Rust) for native performance
- **Terminal**: xterm.js with WebGL renderer
- **State Management**: Custom stores (terminals, repositories)

### Known Issues
- Tabs from all worktrees visible when switching branches (fix planned)

- Add Telegram setup in desktop and mobile Settings: token check/replacement, expiring one-use pairing or explicit chat IDs, live agent selection and safe daemon status.

- Reuse explicitly finished, clean, integrated worktrees while preserving ignored build artifacts. Reserve new allocations before returning them.


- Wake suspended sessions through one Rust path for tab open, submit and peer mail; concurrent wakes reuse one PTY and keep its TUIC identity (#1807-4f1f).

- Added the catalog-backed neutral template migration preview with exact component pins and per-node missing replacements; incomplete full templates remain blocked.
- Add owned native story creation with durable per-review proposal caps and responsibility receipts (#021-6e1b).
