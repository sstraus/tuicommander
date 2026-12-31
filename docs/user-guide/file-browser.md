# File Browser & Code Editor

## File Browser Panel

The inline panel stays ready for one minute after closing. After that it releases its file listings and reloads them on reopening, remembering your location and expanded folders. On reopening, the File Browser returns the same top file or folder to its previous position once the tree has loaded. If that row no longer exists, it uses the nearest available scroll position. Detached windows are unaffected.


Drop files from Finder onto a folder or empty panel space to transfer them into that directory. A remote repository always receives a copy over its connected daemon; your Mac originals stay in place. Confirm directory recursion before copying folders. Existing destination names are skipped, as with local drops. Uploads are limited to 256 MiB (including archive overhead) and 10,000 entries per top-level source; symlinks and special files are not uploaded. The remote destination must be inside a registered repository. Executable scripts keep their safe permission bits, and filenames follow the destination platform rules. Slow uploads continue while data arrives; 30 seconds without data aborts the transfer.

Toggle with `Cmd+E` or the folder icon in the status bar. The file browser shows the directory tree of the active repository (or linked worktree when on a worktree branch).

The file browser, Markdown viewer, and Diff panels are mutually exclusive — opening one closes any other that is open.

The file browser opens in tree view by default. Use the toolbar buttons to switch between the tree and flat list. Your choice is saved.

### Navigation

- **Arrow keys** (`Up` / `Down`) — Move selection
- **Enter** — Open a file or enter a directory
- **Backspace** — Go up to the parent directory
- **`..` row** — Click to go up one level (appears when inside a subdirectory)
- **Breadcrumb bar** — Click any path segment to jump directly to that directory; click the root `/` to return to the repo root

Symbolic links show a link icon, target path and target kind (directory, file, or unavailable). The link text length is not shown as a file size. Links are followed wherever they point, also to another volume: you can open, edit, create and delete files through a linked directory or file. Typed and requested paths stay relative to the repository: absolute paths, drive or network paths and a `..` that climbs above the repository root are refused. The `.tuic-start-work.md` Tasks template is the exception: its text goes to an agent without a click, so a link out of the repository is refused.

Delete removes the selected symbolic link, including an unavailable link, without deleting its target or target contents. A failed deletion shows the backend error in a persistent error notification.

Directories are listed first, then files. The entry count is shown as a badge in the panel header.

### Sorting

Click the funnel icon in the toolbar to switch sort order:

| Mode | Order |
|------|-------|
| **Name** (default) | Directories first, then alphabetical |
| **Date** | Directories first, then newest modified first |

### Live Refresh

Successful drops refresh the listing and expanded tree folders immediately, including the source after a move and transfers accepted in the confirmation dialog.

The panel watches the current directory and each visible expanded tree folder for filesystem changes. Files and folders created, deleted, or renamed outside the app appear automatically without manual refresh. This also applies to non-Git folders and nested Git repositories. Collapsed folders reload when expanded again, so they do not retain changes missed while unwatched.

### Git Status Indicators

The panel header shows a legend for git status colors:

| Color | Label | Meaning |
|-------|-------|---------|
| Orange | mod | Modified (unstaged changes) |
| Green | staged | Staged for commit |
| Blue | new | Untracked (new file) |

File and directory names inherit these colors based on their git status. Gitignored entries are shown in a dimmed style.

### View Modes

The file browser supports two view modes, toggled via toolbar buttons:

| Mode | Description |
|------|-------------|
| **List** (default) | Flat directory listing with breadcrumb navigation and `..` parent entry |
| **Tree** | Collapsible hierarchy with lazy-loaded subdirectories. Expand folders by clicking the chevron |

Switching to tree mode resets to the repository root regardless of the current flat-mode subdirectory. When a search query is active, the view always shows flat results.

### Filename Search

Type in the search box to search recursively across the entire repository by filename. Supports `*` and `**` glob wildcards (e.g., `*.ts`, `src/**/*.test.ts`). Results appear with their full path. Clear the query with the `×` button or by emptying the input.

The search icon button to the left of the input toggles between **filename mode** (file icon) and **content mode** (magnifier icon).

### Content Search

Switch to content mode (magnifier icon) to search inside file contents across the repository. Results are grouped by file, showing the matching line number and a highlighted excerpt. Highlights remain aligned on lines containing accented text, symbols, or emoji. Click any result to open the file in the editor, jumping to that line.

Content search options (shown when in content mode):

| Toggle | Meaning |
|--------|---------|
| **Aa** (case icon) | Match case |
| **`.*`** (regex icon) | Use regular expression |
| **`\|ab\|`** (word icon) | Match whole word |

A status bar below the search box shows match counts, files searched, files skipped (binary/large), and a "results limited" notice when the result set is truncated. Search begins after a short debounce and requires at least 3 characters.

### File Operations (Context Menu)

Right-click any entry to open the context menu:

| Action | Shortcut | Notes |
|--------|----------|-------|
| Copy Path | — | Copies the full absolute path to the clipboard |
| Copy | `Cmd+C` | Files only; stores file in the internal clipboard |
| Cut | `Cmd+X` | Files only; cut entries are shown dimmed |
| Paste | `Cmd+V` | Pastes into the current directory; disabled when clipboard is empty |
| Rename… | — | Opens a rename dialog; enter the new name and confirm |
| Delete | — | Requires confirmation; directories are deleted recursively |
| Add to .gitignore | — | Appends the entry's path to `.gitignore`; disabled if already ignored |

The keyboard shortcuts (`Cmd+C`, `Cmd+X`, `Cmd+V`) also work when the file browser has focus, without opening the context menu.

Cut + Paste performs a move (rename). Copy + Paste duplicates the file into the current directory. Pasting into the same directory where the file already exists is a no-op.

### Opening Files

- **Click a file** — Opens it in the code editor (see below), or in the Markdown viewer if the extension is `.md` or `.mdx`
- **Click a content search result** — Opens the file and jumps to the matching line number

### Panel Resize

Drag the left edge of the panel to resize it. Range: 200–800 px.

---

## Code Editor

Clicking a non-Markdown file opens it in an in-app code editor tab in the main tab area, alongside terminal tabs.

### Features

- **Syntax highlighting** — Auto-detected from file extension; disabled for files larger than 500 KB
- **Line numbers**, bracket matching, active line highlight, indentation support
- **Save** — `Cmd+S` saves the file when the editor tab is focused
- **Wrap lines** — Click the wrap button in the editor header or press `Alt+Z` (`Option+Z` on macOS). Text, logs, unknown file types, and Markdown start wrapped; code starts unwrapped. The choice is remembered separately for text and code files on this client.
- **Open links** — Hold `Cmd` (macOS) or `Ctrl` (Windows/Linux) to underline a link, then click it. HTTP(S) URLs open in the system browser. Markdown links and absolute, `~/`, file-relative, or repository-relative paths open in TUICommander. Add `:line` to jump to a source line. Directories open in the File Browser; a missing path shows a toast.

### Read-Only Mode

Click the padlock icon in the editor tab header to toggle read-only mode. When locked, the file cannot be edited.

### Unsaved Changes

An unsaved-changes dot appears in both the tab bar and the editor header when the file has been modified but not saved.

### Disk Conflict Detection

If the file changes on disk while you have unsaved edits, a conflict banner appears with two options:

- **Reload** — Discard local edits and load the disk version
- **Keep mine** — Dismiss the banner; the next save overwrites the disk version

When the editor has no unsaved changes, files reload silently when they change on disk.

---

## Markdown Viewer

`.md` and `.mdx` files open in the Markdown viewer panel instead of the code editor. The viewer renders Markdown with syntax-highlighted code blocks.

Links in rendered Markdown stay inside TUICommander: file links open a Markdown or media preview when supported, otherwise the code editor; directory links open the File Browser. `#heading` scrolls within a document, and `file.rs:42` or `file.rs#L42` opens the editor at that line. Relative paths resolve from the Markdown file, including percent-encoded spaces and local symlinks; a direct UNC/network href (`\\server\share\doc.md`, `//server/share/doc.md`) and a custom-scheme link (`editor://…`, `smb://…`) open with the system handler only after you click it and confirm the exact target in a dialog. TUICommander never probes the network host before that. Missing files show a toast. Web and email links open with the system handler; `javascript:`, `data:` and similar WebView schemes stay blocked.

See [ai-agents.md](ai-agents.md) for how AI-generated plan files are detected and surfaced as a one-click shortcut to open in the viewer.

Browser and phone previews of explicitly opened HTML files load local images through the authenticated image route, including images outside open repositories. Markdown previews still load local images only from open repositories and their linked worktrees; images outside those roots show “Image unavailable: outside open repositories.” Relative CSS and nested local pages load on desktop only. In browser and phone HTML previews, relative iframes show an empty page; absolute HTTPS iframe URLs are unchanged.

Filename searches share a path-only inventory per repository. Repeated queries
filter it in memory; result sizes and timestamps are read from disk for matches.
Repository events invalidate the inventory, and a 60-second reconciliation
bound covers roots without a repository watcher. Cold queries share one build
per repository. Up to eight repository inventories are retained, with ten-minute
idle eviction.

Markdown image paths can use `.` and `..` to refer to images next to the document or in parent folders. The desktop preview resolves these segments before creating the local asset URL.

### File path headers

Editor, Markdown, preview, file history and blame headers use the same path display. Home
paths use `~`. If a path does not fit, the start is hidden so the filename and last folders
stay visible. Hover shows the complete path; Copy Path keeps the complete home-shortened
path. Windows paths and paths outside home keep their spelling.
