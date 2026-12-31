# Command Palette & Agents tab

## Command Palette

In the desktop app, open the palette with `Cmd+P` (macOS) / `Ctrl+P` (Windows/Linux). In browser mode, use the magnifying-glass button at the right of the toolbar; this remains reliable when the browser reserves or swallows the shortcut. The command palette gives you fast access to the actions available in the current client mode.

### How It Works

1. Press `Cmd/Ctrl+P` in the desktop app, or click the browser toolbar button — the palette opens with a search input focused
2. Type to filter actions by name or category (substring match, case-insensitive)
3. Navigate with `↑` / `↓` arrow keys
4. Press `Enter` to execute the selected action
5. Press `Escape` or click outside the palette to close

### What You See

Each row shows:

- **Action label** — What the action does (e.g., "Git panel", "New terminal tab")
- **Category badge** — The action's category (Terminal, Panels, Git, Navigation, Zoom, Split Panes, File Browser)
- **Keybinding hint** — The assigned keyboard shortcut, if any

### Search Behavior

Filtering matches against the action label and its category simultaneously. Typing "git" surfaces all Git actions; typing "panel" surfaces all panel-toggle actions regardless of category. There is no minimum query length — results update on every keystroke.

### Recency Ranking

When the search box is empty, recently used actions float to the top, ordered by most recent first. Remaining actions are sorted alphabetically. The ranking persists across palette opens so your most-used commands are always one keystroke away.

### Mouse Support

Hovering over a row highlights it (same as keyboard selection). Clicking a row executes the action immediately.

### Project Progress

Run **Open Terminal Progress** to open the active terminal's journal in a dialog.
Use the selector to inspect another terminal or the whole repository.
This action is available in desktop and browser mode. The same dialog opens from
the always available **Terminal Progress** entry in the notification bell, or
with `Cmd/Ctrl+Shift+P`. The bell badge counts unread outcomes. Use **Mark as read**
in the bell’s Progress section to clear that count without opening or deleting the journal.

### Powered by the Action Registry

The palette is auto-populated from `actionRegistry.ts`. The desktop app exposes the complete registered action set. Browser mode uses an explicit allowlist and omits actions that require native dialogs, detached OS windows, the native updater, desktop-only MCP configuration, or user-plugin management. This fail-closed policy prevents a newly added desktop action from appearing in the browser before it has a working web or HTTP implementation. Browser-capable plugin actions appear alongside built-in ones.

### Search Modes

The command palette supports three search prefixes:

| Prefix | Mode | Description |
|--------|------|-------------|
| `!` | Filename search | Search files by name (min 1 char) |
| `?` | Content search | Search inside file contents (min 3 chars) |
| `~` | Terminal search | Search across all open terminal buffers (min 3 chars) |

- Leading spaces after the prefix are ignored (`~ error` = `~error`)
- File results show as a flat list with file path
- Content matches include line number and highlighted match text
- Terminal matches include terminal name, line number, and highlighted match text
- Press `Enter` or click to open the file in an editor tab, or navigate to the terminal match
- Terminal match navigation switches to the correct tab/pane and scrolls to the matched line
- Delete the prefix to return to command mode
- Search runs with a 300ms debounce
- Footer shows `!`, `?`, and `~` hints when in command mode
- In browser mode, filename and content searches use the same backend over HTTP. Each content search carries a random correlation ID local to the requesting page, so another window or panel cannot inject results into the palette

If no repository is selected, file/content modes show "No repository selected".
If no terminals are open, terminal mode shows "No terminals open".

### Discoverable Search Commands

You can also access search modes via explicit commands in the palette:

| Command | Action |
|---------|--------|
| Search Terminals | Opens palette with `~ ` prefix |
| Search Files | Opens palette with `! ` prefix |
| Search in File Contents | Opens palette with `? ` prefix |

These appear as regular commands in the palette — type "Search" to find them.

### Paste a work-item URL

Paste an issue, pull request or ticket URL into the palette. When an installed work-item plugin recognises it, the palette shows one entry above the commands:

- **Open worktree &lt;branch&gt; (&lt;key&gt;)** — a worktree is already linked to that item; the palette switches to it and creates nothing.
- **Start work on &lt;key&gt;: &lt;title&gt;** — creates a worktree for the item in the active repository and opens an agent with the item as a draft brief. Review the brief and press Enter to send it.

With no work-item plugin installed, a pasted URL is searched like any other text.

---

## Agents tab

Open it with `Cmd+Shift+A`, or click the **Agents** ticker in the status bar. You can also focus the ticker and press Enter or Space. Its cycle badge still advances to the next ticker.

The right panel has two tabs. **Inbox** lists what needs you. **Agents** shows every session of every repository in one tree, and stays open while you work. Use the button in the panel header to move both tabs to a separate window.

### What you see

- **Bots**: each bot with its workers
- **Agents**: each coordinator with its workers under it, then the other agents. A worker that waits for you or is blocked stays under its coordinator
- **Terminals**: shells without an agent

Each row shows the name, the state, the repository, the branch, the agent type, the intent and the time since the last activity. If there is no intent, it shows your last prompt. More lines show the current task, the running sub-tasks and the last error.

Click a row to open its terminal. Click the globe on a top-level row to add the terminal to the Global Workspace or remove it. Click an arrow to fold a block or a group.

The footer counts the terminals and the ones that work. **Recent runs** opens the runs in the Automations window. If the health of the agents cannot be read, a line with **Refresh health** shows at the top.
