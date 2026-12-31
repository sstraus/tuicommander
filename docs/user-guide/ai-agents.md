# AI Agents

TUICommander detects, monitors, and manages AI coding agents running in your terminals.

On macOS, if an update removes a running agent's executable, detection falls back
to its current OS process name. A recognized agent name keeps normal input
readiness checks; TUIC does not trust a stale agent identity or bypass a dialog.

Aider is no longer an agent harness. An `aider` command runs as a plain terminal command. Old settings remain readable, but Aider profiles are excluded from agent pickers and managed peer launches.

## Supported Agents

| Agent | Binary | Resume Command | Session Binding |
|-------|--------|----------------|-----------------|
| Claude Code | `claude` | `claude --resume` (session list) | `claude --resume $TUIC_SESSION` |
| Codex CLI | `codex` | `codex resume` (session list) | `codex resume $TUIC_SESSION` |
| Antigravity CLI | `agy` | `agy` (no conversation) | `agy --conversation <discovered-id>` |
| OpenCode | `opencode` | `opencode -c` | — |
| Amp *(limited support, need more tests)* | `amp` | `amp threads continue` | — |
| Cursor Agent *(limited support, need more tests)* | `cursor-agent` | `cursor-agent resume` | — |
| Droid (Factory) *(limited support, need more tests)* | `droid` | — | — |
| Goose | `goose` | `goose session --resume` | `goose session --resume --name $TUIC_SESSION` |
| Grok | `grok` | `grok` (no conversation) | `grok --resume <discovered id>` |
| pi | `pi` | `pi --continue` | — |
| ego (terminal CLI) | `ego` | `ego resume` | `ego resume <discovered id>` |

Ego session discovery uses its per-PID index and validates the active writer
lease. Older ego versions without this index retain lease-based discovery.
Invalid index entries never select another conversation.

### Claude MCP profiles

At startup, the primary TUICommander instance repairs its MCP bridge in the
default Claude config, an existing `~/.claude-private/.claude.json`, and profiles
selected by inherited `CLAUDE_CONFIG_DIR` or Claude agent/run-config environment
settings. Use absolute profile paths (or `~/…`). Custom remote transports and
disabled integrations are preserved. A project `.mcp.json` entry is unnecessary
when the user profile already contains TUICommander; remove obsolete duplicate
entries pointing into a build target directory. Startup logs name any configured
absolute bridge path that is missing or not executable.

### Native scrollback on launch

**Prevent alternate screen** in Settings → AI → Agents is enabled by default for every agent. TUIC applies Claude Code's `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1` and `CLAUDE_CODE_DISABLE_AGENT_VIEW=1` environment controls when enabled. A terminal that enters the alternate screen within its first seconds raises a warning toast naming the session and the fix. Codex and Grok receive `--no-alt-screen` when their installed CLI advertises it in `--help`; OpenCode receives `--mini` when its CLI lists that flag, or the `mini` subcommand when its CLI lists that instead (2.5.1). OpenCode 2.5.1 `mini` accepts no project directory and no `--auto`, so a launch with one of them stays in the full interface, which uses the alternate screen. On Windows, the probe selects an executable `.exe` or `.cmd` launcher ahead of an extensionless npm shell shim. TUICommander checks the executable with a two-second deadline and shares concurrent checks. A timed-out check is not retried until that binary changes; a quick inconclusive exit is retried after a short cooldown. Older versions still start without an unsupported option. Existing flags are not duplicated. On Unix, the PATH shim also removes repeated native screen flags after shell alias expansion, before the real executable starts. Arguments after `--` stay unchanged. Absolute executable paths bypass this shim. Integration scripts and shim hard links are refreshed when TUIC creates a new shell; an app update does not replace functions already loaded in an existing shell. Rust applies the same policy to structured IPC, HTTP and MCP launches and exports it to new TUIC shells, where zsh, bash and fish wrappers apply it to commands typed manually. `command <agent>` bypasses those wrappers, but not the launch-instructions shim. Reopen an existing shell after changing the setting. In typed OpenCode commands, `--mini` applies to interactive launches (bare, options or a project path), and skips all recorded subcommands and aliases, including `mcp list` and `run`. Goose wrappers omit TUIC `--name` when arguments include `--no-session`, `--name NAME`, `--name=NAME`, `-n NAME`, `-nNAME`, `--path PATH`, `--path=PATH`, `--resume` or `-r`. Normal `session` and `run` launches retain tab naming.

Cursor enables fullscreen only when requested, and pi defaults to regular TUI mode. Other agents without a documented alternate-screen control keep their own defaults. If an agent enters the alternate screen despite these defaults, TUICommander records one warning for that session with the agent name and detected version.

To allow alternate screen, turn off **Prevent alternate screen** for that agent. The preference applies to new TUIC agent launches and new shells. An explicit `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN` value in a Claude command's environment retains precedence.

### Startup updates for managed Codex peers

Managed MCP Codex spawns pass `-c check_for_update_on_startup=false` so an available update does not park a child at the Update now / Skip prompt. This applies to the launch; it does not change the user's saved Codex configuration.

### Workspace trust for managed spawns

**Accept workspace trust for managed spawns** is on by default for Claude Code, Codex and ego in Settings → AI → Agents. When an agent starts another agent through TUICommander's `agent spawn` action in a new folder, the child starts without waiting for a workspace trust answer. Codex receives a trust setting for that one launch and folder, including when a custom launcher forwards its arguments to Codex. TUICommander answers Claude Code's initial trust picker only when it shows the expected question with **No, exit** selected. For the **Trust this folder?** question of Claude Code 2.1.358, the named folder must also be the one that TUICommander opened for the child. It also answers Claude Code's external `CLAUDE.md` imports question with **No, disable external imports**. Workflow-launched agents get the same answers. Any other first-run dialog is left open and reported to the parent as a wait with the dialog text. ego receives `--trust-workspace`, and ego remembers that answer for the folder. When TUICommander resumes an ego agent that another agent started, it receives the same option if its conversation is known and the folder is the one where it already worked. Codex and Claude Code keep their saved trust configuration unchanged.

Turn this setting off for an agent if you want to answer its normal trust question during managed spawns. Terminals that you open yourself always use the agent's normal trust behavior.

## Agent Detection

When hooks report the end of a turn, a program status report about a running background shell does not start a new turn. You can submit input and the agent can receive mail.

A supported agent started by hand in a terminal is detected from its foreground process on macOS, Linux and Windows. The backend records that identity in both desktop and headless builds, without requiring an open UI. HTTP and desktop foreground queries use the same detection logic. `TUIC_SESSION` identifies the terminal; it does not turn a plain shell into an agent. An agent stops being eligible when its foreground returns to a shell. Configured launch presets remain available during startup until a non-shell foreground is first observed, including a custom wrapper; startup helpers can intentionally disarm the preset early to prevent unattended shell input; after that they are also revoked on return to a shell. Transient tool subprocesses preserve agent identity. Submission and mail wake still require a ready composer with no partial user input or approval prompt.

TUICommander auto-detects which agent is running in each terminal by matching output patterns. Detection uses agent-specific status line markers:

- **Claude Code**: Middle dot `·` (U+00B7), dingbat asterisks `✢` `✳` `✶` `✻` `✽` (U+2720–273F), or ASCII `*`
- **Copilot CLI**: Therefore sign `∴` (U+2234), filled circle `●` (U+25CF), empty circle `○` (U+25CB)
- **Amazon Q / Cline**: Braille spinners `⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏`
- **Codex CLI**: Bullets `•` `◦`

When detected:

- The **status bar** shows the agent's brand logo and name
- The **tab indicator** updates to reflect agent state
- Rate limit and question detection activate for that provider's patterns

Binary detection uses `resolve_cli()` — Rust probes well-known directories so agents are found even in release builds where the user's shell PATH isn't available.

### Unconfirmed ego input

If an ego input write is unconfirmed, TUICommander does not send that payload
again. A new, stable empty ego composer can restore readiness and release later
queued commands and background completion wakes. Retained draft text still
blocks injection. A blocked raw write reports uncertainty after two seconds;
it can still complete, so do not resend it automatically. Session close remains
available without waiting for that writer.

### AI Chat state

AI Chat does not use terminal detection. Its state comes from ego over ACP, and
the desktop panel, a browser and the phone show the same state:

- **Working** while a turn runs, while a tool call of that turn runs, or while
  an ego child of that chat runs. A durable child can keep a chat working after
  its turn ended; you can still send the next prompt.
- **Waiting for you** while a permission or a question is open. Answering,
  rejecting, Stop and an ego exit each remove the wait. An answered question
  does not come back when the panel reconnects.
- **Idle** otherwise. A chat that you stopped is marked interrupted.

A child in one chat never marks another chat as working. Child state needs an
ego that advertises it (ego 0.4.1 or later); an older ego shows turn and tool
state only.

## Rate Limit Detection

When an agent hits a rate limit, TUICommander detects it from terminal output:

- **Status bar warning** — Shows a badge with the number of rate-limited sessions and a countdown timer
- **Per-session tracking** — Each session's rate limit is tracked independently with automatic cleanup when expired
- **Provider-specific patterns** — Custom regex for Claude ("overloaded", "rate limit"), Google APIs ("429", "quota exceeded"), OpenAI ("too many requests"), and generic patterns

## Question Detection

When an agent asks an interactive question (Y/N, multiple choice, numbered options), TUICommander:

1. Changes the **tab indicator** to a `?` icon
2. Shows a **prompt overlay** with keyboard navigation:
   - `↑/↓` to navigate options
   - `Enter` to select
   - Number keys `1-9` for numbered options
   - `Escape` to dismiss
3. Plays a **notification sound** (if enabled in Settings → Notifications)

For unrecognized agents, silence-based detection kicks in — if the terminal stops producing output for 10 seconds after a line ending with `?`, it's treated as a potential prompt. User-typed lines ending with `?` are suppressed from question detection for 500ms (echo window) to avoid false positives from PTY echo.

## Launch Instructions (TUIC Output Markers)

TUICommander generates a launch playbook through the agent's native instruction channel: Markers, Working with the user, Waiting and long work, Git and worktrees, Process safety, and Children. The Markers module asks agents to place `💬 ` at the start of a new line for each directly answering sentence, or after a list-item prefix. A marker after prose on the same line is literal text, not an answer marker. The Children module is included only for spawned children; children do not receive follow-up suggestions. MCP initialize instructions retain live discovery, but do not repeat playbook obligations for launch-capable agents. Other clients retain the MCP marker fallback. When mdkb is installed, the launch playbook also carries a fixed "Code search" rule that tells the agent to search with MDKB first; without mdkb it is absent. TUICommander checks once when it writes the launch files (startup, settings change, mdkb install or uninstall). The playbook of a top-level agent also carries the chart rule: numbers compared across items or over time go in a fenced `chart` block that is readable as text in any terminal and that chat draws as a chart. Spawned children do not receive it.

The **Waiting and long work** module runs long work in the background and continues ready, non-overlapping work. The agent yields only when a background result blocks its next useful action and no independent work remains, or it needs your answer. A yield reports what is running and what the result unblocks, without a completion claim or follow-up suggestions. The agent uses the launched mechanism's completion wake, never polling or sleeping to wait. Terminal submissions still send text and Enter together in one call.

The **Git and worktrees** module routes delegated or parallel work through TUIC
`agent action=spawn`/`launch`, not client-native subagents such as Claude Code
Agent/Task. The CC-only `cc_agent_hint` isolated-task path remains the exception.
Clients without a launch instruction channel receive the delegation rule in MCP
instructions instead. The Children module still forbids further delegation.

| Agent | Channel |
|---|---|
| Claude Code | `--append-system-prompt-file <config-dir>/agent-hooks/instructions-claude.md` |
| Codex | `-c developer_instructions="<text>"` (a TOML string) |
| Grok | `--rules=<text>` |
| OpenCode | environment variable `OPENCODE_CONFIG_CONTENT={"instructions":["<file>"]}` |
| Goose | `goose session --system=<text>` |
| pi | `--append-system-prompt <file>` |
| ego | `--append-system @<file>` |

Resume launches get the flag too. Headless one-shot forms (`claude -p`, `codex exec`, `grok -p`, `goose run`, `opencode run`, `pi -p`, `ego run`) and non-session subcommands do not. When you pass the same flag yourself, TUIC does not add a second one.

Open **Settings → Agents → Launch instructions** to select generated modules. Each supported agent has its own switches. A global off switch is a ceiling: an agent cannot re-enable that module. **Turn all launch instructions off** suppresses modules and user additions; an empty additions field adds nothing.

Select **Add instructions**, or **Add instructions for `<agent>`**, to edit user additions. These fields never contain a copied default. TUIC appends the global additions after enabled modules, then appends the agent additions. Changes save on blur. **Clear global additions** and **Clear agent additions** remove only that layer. `{VER}` becomes the running TUIC version. Generated updates continue to reach agents with custom additions.

The effective preview uses the selected machine, module switches, additions and marker flags. It stays unavailable while that machine loads or fails; another machine's preview is never reused. Root previews omit Children. Managed child launches use separate `instructions-<agent>-child` files so concurrent root launches do not overwrite their instructions.

On the first load after upgrading, TUIC removes exact saved copies of the old marker default (including rendered versions), retains real custom text as additions, and converts legacy empty replacements to explicit off. The migration runs once.

TUIC writes the effective text to `<config-dir>/agent-hooks/instructions-<agent>.md` (`.toml` for Codex) at startup, on every agent launch and when you save the agent settings.

**Scope:** agents that TUIC starts (Run, MCP/HTTP spawns, worktree launches) get the flag. In a TUIC shell on macOS and Linux, TUIC puts a shim directory first on `PATH` (`shell-integration/bin`). The shim adds the same flag and runs the next real binary on `PATH`, so a typed agent, an alias, and a wrapper script that runs the agent by name all get the instructions. The prompt hook of zsh, bash and fish moves the shim directory back to the front of `PATH` if your shell startup files prepend another directory. OpenCode gets `OPENCODE_CONFIG_CONTENT` instead, which also reaches an absolute-path launch. These agents have no env var or config file that appends instructions without side effects, so they use the shim: claude, codex, grok, goose, pi and ego. A shim-served agent launched by absolute path, and every typed launch on Windows or WSL, bypasses launch injection. MCP does not restore the playbook for a recognized launch-capable agent. The shim never adds a flag that you already pass. Agent names in the Unix shim directory are hard links to one script, so launchers that canonicalise executable paths retain the agent name. New shell launches replace legacy symlinks atomically. Unchanged installs retain the executable inode; a script update refreshes all agent links. The shim directory must support hard links. If installation fails, TUIC logs the error and does not prepend that directory to the new shell's `PATH`.

### Independent headless ego advisors

Use `ego run - < brief.md > answer.md` for a headless stdin prompt. A bare
`ego -` selects a prompt source, not the headless driver. TUIC does not change
ego retry defaults or add retry flags: explicit headless runs keep their finite
default (zero retries), and caller-supplied `--retry N` remains unchanged.

On macOS and Linux, the shim isolates `ego run` and ego session launches whose
stdin or stdout is not a terminal. They receive no implicit parent launch
instructions, attachment grant or `TUIC_SESSION`. A process boundary also stops
MCP ancestry recovery from binding their bridge to the parent terminal. Explicit
`--append-system` and `--read-only-dir` arguments remain unchanged.

Direct terminal launches retain their context. For a deliberately hosted,
redirected peer, supply its valid host identity and `TUIC_EGO_HOSTED=1` on that
invocation. The shim consumes this one-launch opt-in; later tools do not inherit
it. The host remains responsible for assigning a distinct peer identity when
appropriate. Administrative commands and ACP keep their existing pass-through
behavior. These rules apply to the Unix PATH shim, not absolute-path launches or
native Windows launches.

## Native Hook Instrumentation

With Codex global hooks installed and trusted, native tool start/end events restore Working for the exact terminal session. Native `request_user_input` hooks provide the question text and clear Input on their matching result, a new prompt, stop, interruption or session end. Native terminal rendering still supplies answer controls. Other tools do not dismiss an open human approval. Codex 0.166.0 does not identify permission ownership in hooks, so TUIC does not consume `PermissionRequest`; existing human-approval detection stays active. After updating TUIC, update and trust the changed hook definitions in `/hooks`. Codex `SubagentStart`/`SubagentStop` hooks keep a native child roster per terminal (#2635-8052): a lead that stops while children still work stays Working until the last child stops, and the session's `native_children` lists them (shared with ego children). Progress Flow draws each live child as a Running column under its terminal; the column goes away when the roster drops the child. A child's own prompt never moves the lead turn or rebinds Chat to the child transcript. A new lead prompt, interruption, session end or exit clears the roster, so a missing child stop cannot hold later turns; within one turn the five-minute stale-completion backstop bounds it. Grok child hooks are not wired yet.


Claude and Codex status signals are enabled by default and scoped to each TUIC launch. Claude receives an additional `--settings <config-dir>/agent-hooks/claude.json`; a TUIC session launch instead receives the same hooks as one inline settings document that also lists the session's attachments folder in `permissions.additionalDirectories` (#3432-19c9); on macOS and Linux, the PATH shim applies this to named launches and resumes, including `env CLAUDE_CONFIG_DIR=… claude` and script wrappers. The shim consumes the hook-setting environment variable before running an agent, so later tool subprocesses do not inherit this implicit policy; Codex receives `-c notify=["<config-dir>/agent-hooks/codex-notify.sh"]`. Restored and discovered Claude launches use the same settings, including when the saved command names an absolute executable. Explicit `--settings`, `--settings=…`, `--bare`, administrative commands and the native-status opt-out keep their existing behavior. The Codex adapter emits idle on `agent-turn-complete` and then chains the user's configured `notify` command with the original JSON payload. No global agent configuration is written by this default path.

After a completion hook, decorative terminal animation and redraws keep the
session idle. New input and recognized active work can start another turn.

An open interactive selection dialog restores the question badge even when
hooks are enabled and another hook cleared it before you answered.

Disable this per agent with **Settings → Agents → Native status signals** to restore screen-only heuristics. Codex, Antigravity, Grok, and OpenCode have a separate, explicit **Install hooks globally** toggle.

Instead of inferring busy/idle/waiting from terminal output, TUICommander can drive an agent's status directly from the agent's **own hook system**.

When enabled, TUIC writes small shell hooks into the agent's settings file that emit `OSC 7770;state=…` on each lifecycle event (busy on prompt/tool start, `awaiting` on an approval/question prompt, idle on stop). The session state then follows the hooks precisely, and the heuristic question-detection above is suppressed for that agent. Screen and ordinary silence cannot override a protocol-held turn. If its completion signal is lost, a stable Ready screen plus five minutes without PTY output recovers the session and writes a `protocol-stale` warning.

For OpenCode 2.2.3 and later, update the managed plugin and launch `opencode --standalone` in the TUIC terminal. This starts a private native server for this terminal only. In 2.2.3 the server inherits the terminal. In 2.5.1 the server has no terminal, so the plugin writes to the terminal of its parent process, the OpenCode interface. The shared background service cannot attribute its events to one terminal, so the plugin stays inactive there. Native question forms and permission requests set Input; answering or cancelling restores the current execution state without waiting for another tool. Concurrent requests keep Input until each owned wait settles. Execution success, failure, interruption, session deletion and plugin/location shutdown clear the affected waits. Native session and request ids stay separate from the TUIC tab id. The older named-function plugin is reported as outdated and needs an update; it does not load on this CLI.

For Claude, `awaiting` also covers **MCP elicitation** — the dialog an MCP server raises to ask you for input (`MCP server "…" requests your input`, with Accept/Decline). It arrives through Claude's `Elicitation` event and is retracted by `ElicitationResult`; no screen scraping is involved, because that dialog matches none of the question heuristics.

**Ownership is safe and reversible.** Each managed hook carries a `# tuic-managed-hook` sentinel; enabling installs only TUIC's entries and disabling removes only them — your own (and wiz/mdkb) hooks in the same file are never touched. The toggle is the source of truth; the effect applies on the agent's **next launch** (hooks are read at startup).

| Agent | Hooks | Status |
|-------|-------|--------|
| Claude | `~/.claude/settings.json` | Supported |
| Antigravity | `~/.gemini/config/hooks.json` (TUIC owns only the `tuic-status` hook name) | Supported: busy on `PreInvocation`, idle on `Stop` |
| Codex | `~/.codex/hooks.json` + `~/.codex/config.toml` (`[features] hooks = true`) | Supported |
| Grok | `~/.grok/hooks/tuic.json` (own file) | Supported |
| OpenCode | `~/.config/opencode/plugin/tuic.ts` (Bun/TS plugin) | Supported |
| pi | `~/.pi/agent/extensions/tuic.ts` (marked extension) | Supported on macOS/Linux; Pi 0.84.2 API recorded |
| Others (Amp, Cursor, Goose, Droid) | — | No TUIC-managed hook system — stays heuristic |

Pi uses **Install hooks globally** to install one owned extension. If
`PI_CODING_AGENT_DIR` selects another agent directory in TUIC's environment,
that directory contains `extensions/tuic.ts` instead. An unmarked file is never
overwritten or removed. Restart Pi to load a changed extension.

Pi agent and tool callbacks report busy; agent end reports idle. Extension
`select`, `confirm`, `input`, `editor` and `custom` dialogs report awaiting
until their promises settle. Answer, rejection, Escape and exceptions all
restore the current run state. Tool activity cannot clear a still-open dialog.
Session replacement and extension shutdown drop old waits. Model selection
alone does not start work. Print and RPC UI methods are not PTY modal owners.

> **Platform note:** On native Windows the generated hooks run the bundled `tuic.exe agent-state <verb> [state]` instead of POSIX `sh` (#2632-97ef). It reads the hook event from stdin (at most 768 KiB; a larger event sends only its coarse state), builds the same OSC 7770 frames, and posts them over the named pipe to `POST /sessions/{TUIC_SESSION}/hook`. When no TUIC answers, or the TUIC that owns the pipe does not know the session, the frames go in-band to the console (`CONOUT$`), which ConPTY delivers unchanged. Posts carry the hook's process-start monotonic clock, so a late hook cannot revive a settled turn. Codex `notify` runs `tuic.exe agent-state codex-notify -- <your notify>` and chains your own notify command. When `tuic.exe` is not next to the application, or its path holds `"`, `%`, `!`, `$` or a backtick, hooks stay unsupported: hook state returns `unsupported`, setters reject changes before any write, and Settings hides the controls. Saved preferences and existing hooks remain intact. Not yet verified on Windows hardware: the shell each agent uses for hook commands (`cmd` and `sh` accept the quoted path; PowerShell needs `&`), and end-to-end latency. ego keeps native PTY OSC signals and its separate ACP path.

### Current tool readout

While an agent runs a tool, the status bar agent badge shows the tool name after a dot (for example `claude · Bash`). The mobile session details sheet shows it as **Current tool**; the session card does not show it, so the session list does not move while agents work. The name comes only from verified native metadata of the terminal's own session: Claude, Codex and Grok hooks, ego terminal events, and the managed Pi extension and OpenCode plugin. TUIC shows only the name, at most 64 characters, and never the tool arguments. When several tools run at the same time, the newest one shows. The end of one tool removes only that tool. A turn end, a cancelled turn, a session end, a shell return or an idle prompt removes all of them. The readout never changes Working, Idle or Input. agy and ego AI Chat show no tool readout. After updating TUIC, reinstall the Pi extension and the OpenCode plugin in Settings (they show **Outdated**) to get their readout.

Open the agent badge to compare remaining quota and credits. Each account names the agent that holds it, so accounts from the same provider are easier to distinguish. For ego-owned Anthropic accounts, **Usage credits (monthly cap)** identifies the extra-usage spending cap, separately from the included five-hour and weekly limits. Percentages in this overview are **remaining**: 100% means all or nearly all remains after rounding, not that the account is blocked. Each row keeps its own provider-reported reset time. When ego reports an account's access expired and ego has not refreshed it, the row offers **Renew account N**: it runs `ego auth login <provider> --account N --renew` in a terminal tab, where you complete the login, and reads that account's quota again when the command exits.

Quota bars on desktop and phone compare the share used with the share of the window elapsed. Green means a pace at or below 1.0; amber means above 1.0 through 1.25; red means above 1.25 or no quota left. During the first 10% of a window, or when the duration or reset is unavailable, the color stays based on percent left: green above 30%, amber at 30% or less, red at zero. A thin vertical tick marks the ideal remaining quota at an even pace; it is hidden when window timing is unavailable. The percentage tooltip says whether the quota lasts until reset, or when it is projected to run out and how early. Expired readings stay unknown.

pi sessions signed in to Claude Pro/Max or ChatGPT (Codex) show that subscription quota in the status bar. The managed Pi extension sends TUIC the quota headers of each model response, never a token or cookie. When the session is idle for a while, TUIC reads the usage endpoint with the pi login in `~/.pi/agent/auth.json` (or `PI_CODING_AGENT_DIR`). The quota appears after the first model response of the session. GitHub Copilot quota is not available yet. Reinstall the Pi extension in Settings after updating TUIC.

### Claude approval commands

When a matched permission request proves which pending Bash command owns the
approval, the desktop and phone card shows the whole command with its line breaks
in a small scroll box. Paths and command text are not rewritten. If only a
notification opened the wait, the command is unknown, or several tools are pending,
no command is shown. This readout does not change the approval keys or permissions.

### ego terminal questions

Question titles exclude preceding diagnostics and working rows. Native single-choice and checkbox questions keep their existing selection behavior. A CLI-enforced command approval exposes the native approval keys; choosing **no** opens the explanation prompt, where Enter alone refuses the command.

### Grok native questions

Grok Ask selectors expose numbered answers and the `z` free-text action to desktop and mobile. Numbered replies submit immediately. The CLI-enforced command approval also exposes its native numeric options; refusing a command clears the controls. These tool approvals are distinct from a model asking whether it may run a command.

### Codex native questions

Codex 0.162.1 queues native questions before showing their options. Use **Open Codex question** on mobile, or Shift+Left in the terminal. A numbered key answers once; Ctrl+] skips, and Shift+Right returns to the main prompt. Open questions supply the same title and options to desktop and mobile.

Codex `/plan` questions also export named choices in narrow panes. The native
footer can span three rows, and wrapped descriptions stay separate from answer
labels. An unanswered question keeps Input state through a delayed idle hook;
answering it clears the controls. Only visible native options are exported.

CLI-enforced command approvals are separate from native questions. Their title and numeric controls are available to desktop and mobile; a numeric refusal submits immediately, and Escape cancels.

### Codex hook trust

Codex global hook installation uses the installed CLI's `hooks/list` and
`config/batchWrite` APIs. Codex 0.166.0 is verified. An explicit install/update
trusts only exact TUIC definitions, using identities and hashes returned by
Codex, then reads them back. Status checks never grant trust. User hook trust
and unrelated configuration remain unchanged.

**Hooks: review in /hooks** means that current trust cannot be verified. Open
`/hooks` in Codex, review the current definitions, and reopen the agent settings.
Missing CLI support, changed definitions, write conflicts and failed readback
never count as installed. The setting targets the host's `CODEX_HOME`, or
`~/.codex` when unset. It verifies the base configuration, not every named
profile; review profile-specific hooks in that profile. Trust review is setup,
not a terminal permission wait. Launch-scoped completion notifications remain
separate and enabled by default.

### Codex terminal Chat

Codex terminals offer **CLI | Chat** after trusted native hooks identify their
own conversation. Install or update TUIC's Codex hooks through the existing
hook-instrumentation setting/API, enable native hooks in Codex, and accept
Codex's hook trust prompt before launching a new session. Codex 0.162.1 is
verified. The launch-scoped status notification alone cannot enable Chat.

Each tab reads only the rollout whose native session id and cwd match that tab.
An ID inferred from the newest file, including a restored resume ID, never
enables Chat. Missing/untrusted hooks, unsupported versions, Windows and remote
terminals leave Chat unavailable. Session replacement resets the conversation;
process exit or return to the shell retracts the binding.

## Usage Limit Tracking

For Claude Code, TUICommander detects weekly and session usage limit messages from terminal output:

- **Unified agent badge** — When Claude is the active agent, the status bar shows a single badge combining the agent icon with usage data. The badge displays rate limit countdowns (when rate-limited), Claude Usage API data (5h/7d utilization percentages), or terminal-detected usage limits, in that priority order.
  - Blue: < 70% utilization
  - Yellow: 70–95%
  - Red (pulsing): >= 96%
- Clicking the badge opens the Claude Usage Dashboard.

The API quota follows the focused Claude session's `CLAUDE_CONFIG_DIR`. Switching between Claude sessions using different accounts updates the badge. If the session's profile or its credentials cannot be read, the badge shows unknown rather than the default account's quota.

This helps you pace your usage across the week.

## Codex session quota

Codex session quota follows the live process's `HOME`, `CODEX_HOME` and selected
profile. For `--profile work`, TUIC reads `<CODEX_HOME>/work.config.toml` and passes
its TOML values to `codex app-server` through `-c` overrides. Codex 0.166 rejects
`--profile` for App Server. Codex still loads its base configuration and owns
credential access and token refresh. Before serialization, TUIC resolves Codex's
path-valued fields against the selected profile file's directory, including nested
agent, skill, provider-auth, workspace-root and OTEL TLS paths. Absolute paths and
`~` home paths keep their meaning. Commands, arguments and unknown fields are not
rebased. An unreadable or invalid selected profile, or an App Server warning that
it discarded the configuration, shows unavailable usage instead of silently
querying the default configuration.

## Claude Usage Dashboard

A native feature (not a plugin) that provides detailed analytics for your Claude Code usage. Enable it in **Settings** > **Agents** > expand **Claude Code** > **Features** > **Usage Dashboard**.

When enabled, TUICommander polls the Claude API every 5 minutes and shows:

- **Rate limits** — 5-hour and 7-day utilization bars with reset countdowns. Color-coded: green (OK), yellow (70%+), red (90%+). Enterprise/spend-based plans don't populate these named buckets — the badge and dashboard fall back to that plan's own usage figure instead of showing "no data." Missing usage percentages show as unavailable, not 0%; available credit totals remain visible.
- **Usage Over Time** — 7-day token usage chart (input vs. output tokens) with hover tooltips.
- **Insights** — Session count, message counts, input/output/cache token totals.
- **Activity heatmap** — 52-week GitHub-style heatmap of daily message counts with per-project drill-down on hover.
- **Model usage** — Breakdown by model (messages, input, output, cache created, cache read).
- **Per-project breakdown** — All projects ranked by token usage. Click a project to filter the dashboard to that project.

The dashboard opens as a tab in the Activity Center. You can also reach it by clicking the Claude usage badge in the status bar.
When opened from the badge, its rate-limit data uses that session's credential profile. Sessions with a nonempty `ANTHROPIC_API_KEY` or `ANTHROPIC_AUTH_TOKEN` show a neutral **API key** label instead of subscription usage. TUICommander does not read OAuth credentials or call the usage API for these sessions, even when `CLAUDE_CONFIG_DIR` is set. The transcript-based charts and project statistics currently scan the default Claude projects directory.

If the usage API returns HTTP 429, the badge immediately shows **rate-limited, retry HH:MM**, using the host's local time. It does not wait inside the request or send a generating fallback request. The account profile shares a two-to-five-minute cooldown with mobile quota reads; other profiles remain independent. This temporary throttle does not mean the plan lacks usage reporting.

## Agent Teams

Agent Teams lets Claude Code spawn teammate agents as TUIC terminal tabs. Enable it in **Settings** > **Agents** > **Agent Teams**.

When enabled, PTY sessions receive the `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` environment variable, which unlocks Claude Code's `TeamCreate`, `TaskCreate`, and `SendMessage` tools. Agent spawning uses direct MCP tool calls (`agent spawn`) — the earlier it2 shim approach (iTerm2 CLI emulation) is deprecated.

Spawned sessions automatically emit lifecycle events (`session-created`, `session-closed`) so they appear as tabs and clean up on exit.

## TUICommander Agents vs Codex Internal Subagents

This comparison primarily concerns Codex internal subagents. For substantial or
long-running work, prefer agents spawned through TUICommander. Codex coordinates an
internal subagent inside the parent conversation and runtime. A TUICommander agent
runs in its own managed process and session, with a visible terminal and a stable
address that the parent or user can use later.

| Concern | Codex internal subagent | TUICommander agent |
|---------|-------------------------|---------------------|
| **Control** | Controlled through the parent conversation | Visible session with explicit status, input, interrupt, close, and kill controls |
| **Parent interruption** | Its lifecycle remains coupled to the parent runtime | Continues independently after spawn; its terminal and task handle remain available |
| **Context** | May inherit parent conversation history | Receives only the assigned brief and files it reads |
| **Worker output** | Final output normally returns directly to the parent context | Terminal output stays outside the parent context until explicitly requested |
| **Handoff** | Returned through Codex's internal collaboration mechanism | Worker sends a concise result or blocker through the TUICommander inbox |
| **Recovery** | Depends on Codex's internal subagent lifecycle | Parent can reconnect, inspect task state, read the inbox, or resume supported agent sessions |
| **User visibility** | Usually summarized by the parent | Full terminal and lifecycle state remain observable and controllable |

Each worker performs its own model inference and consumes tokens in its own context.
TUICommander does not reduce total model-token usage: MCP calls, briefs, messages,
and handoffs also consume coordination tokens. The gain is operational efficiency.
The parent can assign a focused context, let the worker continue when the parent turn
or window stops, supervise it directly, and retrieve only the result needed for
coordination. Unread terminal output does not enter the parent context, but this does
not make the worker's inference cheaper.

The terminal display itself has no model-token cost; it is rendered locally. A
provider-wide quota or outage can still affect every agent using that provider.
Recovery after a process or application restart depends on the selected agent's
documented session-resume support.

Codex internal subagents remain useful for short, tightly coupled work whose result
is needed immediately in the current turn. TUICommander agents are more operationally
efficient for parallel work that benefits from independent context, persistent
supervision, direct human control, and selective result collection. Claude Code's
native Agent Teams use a separate lifecycle described in [Agent Teams](agent-teams.md).

## Session Binding (TUIC_SESSION)

Every terminal tab has a stable UUID that persists across app restarts. This UUID is injected into the PTY shell as the `TUIC_SESSION` environment variable.

### How It Works

1. When a terminal tab is created, a UUID is generated via `crypto.randomUUID()`
2. The UUID is saved with the tab and restored when the app restarts
3. On PTY creation, the UUID is injected as `TUIC_SESSION=<uuid>` in the shell environment
4. Agents can use `$TUIC_SESSION` for session-specific operations

### Use Cases

**Automatic session binding (Claude Code):**

Shell integration automatically injects `--session-id $TUIC_SESSION` into every `claude` invocation via a shell function wrapper. You don't need to pass it manually — just type `claude` and the session is bound to this tab. The wrapper is bypassed when you explicitly pass `--session-id`, `--resume`, or `--continue`.

```bash
# These are equivalent — the wrapper handles it transparently:
claude                              # wrapper adds --session-id $TUIC_SESSION
claude --session-id $TUIC_SESSION   # explicit, wrapper bypassed
```

Claude Code stores the session locally. When you restart TUICommander and switch to this branch, the session resumes automatically via `claude --resume <uuid>`.

Goose returns to idle after a reply when its ready composer appears, so you can send the next prompt without waiting for stale-state recovery.


**Automatic session binding (Goose):**

Shell integration injects `--name $TUIC_SESSION` into `goose session` and `goose run` subcommands. The wrapper is bypassed when you explicitly pass `--name`, `-n`, `--resume`, or `-r`.

```bash
# These are equivalent:
goose session "fix the bug"                               # wrapper adds --name $TUIC_SESSION
goose session --name $TUIC_SESSION "fix the bug"          # explicit, wrapper bypassed
```

**Antigravity CLI session binding:**

TUICommander discovers agy's native conversation ID from the file name in
`~/.gemini/antigravity-cli/conversations/<id>.db`; `TUIC_SESSION` is not the agy
conversation ID. Restore verifies the file exists before using
`agy --conversation <discovered-id>`. The files name no project, so discovery is
heuristic (newest unclaimed, last five minutes), also with a single tab.

**Custom scripts that persist state per-tab:**

```bash
# Use TUIC_SESSION as a stable key for any tab-specific state
echo "Last run: $(date)" > "/tmp/tuic-$TUIC_SESSION.log"
```

### Automatic Resume

On Windows, TUIC ignores console host processes when it records the command to resume. PowerShell and pwsh use `&` to run a quoted executable path, including a path with spaces. Background Git and helper commands do not open console windows. Chat launches and reconnects use paths that external programs can open without changing the saved workspace identity.

When TUICommander restores saved terminals after a restart, only tabs that had an active agent session (`agentType` set) are restored. Plain shell tabs are discarded and a fresh terminal is spawned instead. A saved agent tab stays saved until its live tab replaces it or you close the tab. This includes a tab whose resume offer you have not answered, and a tab that is still open after its agent process ended. A page or window reload shows the live tabs again and offers the other saved agent tabs of the open branch next to them. For agent tabs, TUICommander checks whether the session file exists on disk before deciding the resume strategy:

Resume command reconstruction removes expired TUIC attachment-directory grants. It resolves the configuration root on both sides, so a native Windows path or a configuration-directory alias does not retain an old grant. User-supplied directory grants stay unchanged.

1. **Verified session** — If the terminal's saved agent session ID maps to an existing session file (e.g. `~/.claude/projects/…/<uuid>.jsonl`), the agent resumes with that agent's ID-specific command. On Windows, Claude's project slug replaces the drive colon with a dash: `C:\Users\foo\bar` becomes `C--Users-foo-bar`.
2. **No saved session ID** — Claude and Codex show their session list for the folder. Grok and Antigravity have no command for such a list: they start without a conversation, and you pick one in the agent. TUICommander does not open the last session of the folder for these agents, because it can belong to another tab. OpenCode, Amp, Cursor and pi, which have no session tracking, continue their last session
3. **Saved ID no longer verifies** — Refuses automatic resume instead of opening an unrelated last session

The resume command honours the agent's **default run config**: TUICommander swaps the binary in the resume command (`claude`) for the run config's `command` (e.g. `c2`) and appends the run config's args after the resume flag. So a user with the default run config `c2 --model claude-opus-4-6` will resume with `c2 --resume <uuid> --model claude-opus-4-6`, not `claude --resume <uuid>`.

### UI Agent Spawn

When you spawn an agent via the context menu or command palette, TUICommander automatically uses the tab's `TUIC_SESSION` as the `--session-id`. This ensures the spawned session is bound to the tab and will resume correctly on restart.

Sidebar agent launches wait for shell readiness and submit once, even if the first idle event arrives before the command is prepared or the terminal subscribes. Remote repositories use the owning daemon's run configurations, environment and launch-scoped hook paths; desktop profile paths are not copied to that machine.

The active-terminal and sidebar agent menus apply the selected run configuration's environment to that agent launch. The values do not persist in the tab's shell for later commands. `TUIC_SESSION` and `TUIC_PARENT` remain controlled by TUICommander, including differently cased names on Windows. Windows menu launches preserve Unicode characters in environment values and commands.

When the run config's command is a custom alias, symlink, or wrapper (e.g. `c2`, `c`), the foreground-process name no longer matches `"claude"` in `classify_agent`. TUICommander compensates by pre-seeding the session's `agent_type` from the run config at PTY creation time, so intent/suggest parsing and tab-title binding work from the first output line. The foreground-process detector also falls back to the pre-seeded type whenever it sees a non-shell process it doesn't recognise, which covers aliases and wrapper scripts without requiring every name to be hardcoded.

## The embedded agent loop is gone

Unsafe mode, the per-conversation cost footer, per-phase model overrides and the
cron scheduler all belonged to TUICommander's own ReAct loop, which was deleted
in #784-0aec. `ego` runs its own loop over ACP and reaches terminals from
outside, through the `session` MCP tool family — so none of those controls has a
TUICommander-side equivalent any more. Nothing on this page below is affected:
it describes PTY agents (Claude Code, Codex, Antigravity, …), which are unchanged.

## Sleep Prevention

When agents are actively working, TUICommander can keep your machine awake:

- Enable in **Settings** → **General** → **Power Management** → **Prevent sleep when busy**
- Uses the `keepawake` system integration
- Automatically releases when all agents are idle

## Environment Flags

Per-agent environment variables can be injected into every new terminal session. Configure in Settings > Agents > expand an agent > Environment Flags.

This is useful for enabling feature flags (e.g., `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`) without manually running `export` commands. Flags are organized by category with toggle, enum, and number types.

## Tips

- **Multiple agents on the same repo** — Use split panes (`Cmd+\`) to run two agents side by side on the same branch
- **Different agents per branch** — Each worktree is independent, so you can run Claude on one branch and Codex on another
- **Monitor all at once** — Use the **Agents** tab (`Cmd+Shift+A`) to see every agent and its workers in one tree

### ego launch permissions

In **Settings > Agents > ego**, choose a permission mode and filesystem sandbox for new terminal launches and managed spawns. **Use ego configuration** leaves that option unchanged. Mode choices are Read-only (`plan`), Ask (`default`), Auto-edit (`edits`), Auto reviewed (`auto`), and Full access (`yolo`). Sandbox choices are Read-only (`ro`) and Workspace writes (`workspace`). The selected choices replace matching raw launch flags. AI Chat uses separate ACP settings.

## Inspect launch instructions

Right-click a terminal and select **Inspect Launch Instructions…**. Expand a section to read its captured text, source and original UTF-8 byte size. Secrets use the same redaction policy as logs. A queued brief is not yet sent; reopen the inspector after submission to read its updated state.

Capture starts with new managed launches after the backend update. It includes the final brief with TUIC peer context, `--system-prompt`/`--append-system-prompt` values, snapshots of explicitly supplied `--system-prompt-file`/`--append-system-prompt-file` files, and TUIC MCP initialize responses. File snapshots show the bytes available to TUIC before spawn, not confirmation of what the agent read. Shell-launched agents, older sessions and independently loaded files such as AGENTS.md are **Not observable by TUIC**. TUIC does not reconstruct them from current settings.

Redacted text is limited to 32 KiB per section and 64 KiB across 16 captured sections. Larger text is labeled truncated; missing, non-regular, non-UTF-8 or over-1-MiB instruction files are labeled unavailable. Byte counts describe the original payload, not the shorter redacted preview. A reconnecting MCP bridge does not add rows: the row **MCP initialize instructions** holds the newest response and shows how many times it was served and when it was last seen. Served rows never use the 16-section limit, so launch sections stay visible. If the receipt cannot be read, the dialog shows the reason from the backend. Receipts survive a frontend reload, but not session closure or a backend restart.

### Answer a startup dialog on mobile

When an agent asks at its start, for example **Trust this folder?**, the key bar offers **Yes** and **No**. Each button selects the option that means it and confirms it. If the options do not say yes or no, the button types nothing and shows a message: use the arrow keys and Enter of the key bar.

### Answer terminal ego questions on mobile

The startup `Trust project files in …? [y/N]` prompt also shows **Input** and the key bar offers **Yes** and **No**. Each button sends the corresponding letter followed by Enter, including when the project path wraps across terminal rows.

When ego waits for your answer, the session shows **Input** and the full question opens above the composer. For a single-choice question, tap one option. For a multiple-choice question, tap the options to toggle their checkmarks, then tap **Submit answers**. For a free-text question, such as `What should it do instead?` after a refused permission, type your reply in the composer and tap **Send**. The card floats above the terminal; tap the header icon again to close it. Suggestions from the previous reply stay hidden while an answer is pending.

Ego terminal intents use the same marker grammar as Claude and Codex. A new
`intent: description (Title)` replaces the Context bar intent and, when intent
titles are enabled and the tab is not user-renamed, the tab title. Soft-wrapped
ego output is not hidden by an earlier submitted prompt during composer repaint.

## Settings startup and Ego transport

Assisted configuration uses the published Settings owner contract, not agent-session keystrokes or direct credential-file edits. Ego AI Chat uses ACP; a missing settings owner or ACP capability does not select a PTY fallback. Typed Settings `begin_login` opens a human-operated terminal using the configured Ego executable/workspace. `login_status` reads credential presence after termination; an exited command is not proof of authentication. See [Settings startup workflows](../backend/settings-startup.md#ego).

### Usage in the mobile session menu

Open **More session actions** to load usage for that session. Claude and Codex
show **Account quota** and reported reset times for the live session profile.
These are shared account windows, not the selected model's session spend. If Claude
rate-limits a mobile quota refresh, mobile and desktop reads share a 2–5 minute
backoff for that account profile. The menu shows stale cached quota, or
**Usage not available** when no cached quota exists; other profiles are not
blocked. Mobile quota reads do not generate messages.

ego shows **Session usage** from its own durable ledger, with **Cost** when
reported. Terminal usage uses the terminal executable and does not require the
AI Chat ego executable setting. **API-equivalent estimate** is a subscription estimate, not money
spent. Unknown/partial costs retain their reasons. Session totals can include
more than one model; the model label is ego's latest admitted model.

The menu shows **Usage: loading…**, **Usage not available**, or an explicit
stale label as applicable. **Model unavailable** means no verified model is
available; it does not substitute a global default. The old terminal warning
percentage is not presented as a fresh usage measurement. Remote sessions
read their owning daemon's usage. No local account is used for a remote PTY.


### Ego terminal usage (#2386-6f7c)

Ego terminal usage uses the exact live pid lease and `ego usage --json` v3 or v4. The shared badge shows observed context tokens, the observed context capacity when present, complete monetary spend, and complete subscription API-price equivalents. Spend and equivalents remain separate. Version 4 also shows explicitly reported remaining requests, tokens, input tokens, output tokens, or USD. Session observations must match the exact provider/model; a current OpenRouter credential balance is labelled `openrouter key`, not session spend. The hover text includes each limit's observation time, source, and reported reset. Unknown fields stay hidden; TUIC does not calculate remaining balances from limit minus usage or borrow another provider account. The executable comes from the live terminal, not the AI Chat setting.

## Grok completion and permission state

Grok native hooks report cancellation and API failure as idle. Only `Notification(permission_prompt)` opens a confident permission wait; idle and task-complete notifications do not. Matching tool success, tool failure or denial clears the wait, as do a new prompt, stop, cancellation and session exit. Updating hooks replaces only the TUIC-owned file and takes effect on the next Grok launch.

### Claude permission attention

Claude native status hooks mark a tool permission as waiting for input. Ordinary idle notifications do not request attention. Answering, refusing or cancelling the native dialog clears that wait, including responses that produce no post-tool event. Background tool activity preserves an open question, plan or elicitation dialog. New hook registrations apply to new agent launches; global installation preserves user-owned hooks. Native Windows hook availability remains unchanged.
