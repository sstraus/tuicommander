import { toggleHandsFreeConversation } from "../actions/handsFreeConversation";
import type { ActionName } from "../keybindingDefaults";
import { normalizeCombo } from "../keybindingDefaults";
import { lastMenuActionTime } from "../menuDedup";
import { isMacOS, isQuickSwitcherActive } from "../platform";
import { pluginRegistry } from "../plugins/pluginRegistry";
import { dictationStore } from "../stores/dictation";
import { globalWorkspaceStore } from "../stores/globalWorkspace";
import { keybindingsStore } from "../stores/keybindings";
import { paneLayoutStore } from "../stores/paneLayout";
import { progressStore } from "../stores/progress";
import { settingsStore } from "../stores/settings";
import { terminalsStore } from "../stores/terminals";
import { isTauri } from "../transport";
import { globalWorkspaceTabIds } from "../utils/paneTabOrder";

/**
 * Normalized combos that are reserved by browsers and should not be intercepted
 * when running in browser mode (non-Tauri). These would block essential browser
 * functionality like page refresh, new tab, close tab, etc.
 */
const BROWSER_RESERVED_COMBOS = new Set([
	normalizeCombo("Cmd+R"), // refresh
	normalizeCombo("Cmd+Shift+R"), // hard refresh
	normalizeCombo("Cmd+T"), // new tab
	normalizeCombo("Cmd+W"), // close tab
	normalizeCombo("Cmd+N"), // new window
	normalizeCombo("Cmd+L"), // address bar
	normalizeCombo("Cmd+Shift+T"), // reopen closed tab
	normalizeCombo("Cmd+P"), // print dialog
	normalizeCombo("Cmd+Shift+A"), // search tabs (Chrome)
]);

/** All action callbacks the keyboard shortcut handler needs */
export interface ShortcutHandlers {
	zoomIn: () => void;
	zoomOut: () => void;
	zoomReset: () => void;
	zoomInAll: () => void;
	zoomOutAll: () => void;
	zoomResetAll: () => void;
	createNewTerminal: () => void;
	closeTerminal: (id: string, skipConfirm?: boolean) => void;
	reopenClosedTab: () => void;
	navigateTab: (direction: "prev" | "next") => void;
	focusLastTerminal: () => void;
	historyBack: () => void;
	historyForward: () => void;
	jumpWaitingTerminal: () => void;
	clearTerminal: () => void;
	refreshTerminal: () => void;
	terminalIds: () => string[];
	handleTerminalSelect: (id: string) => void;
	handleSplit: (direction: "vertical" | "horizontal") => void;
	handleRunCommand: (forceDialog: boolean) => void;
	/** Reload the active web/preview tab. Returns false when there is none. */
	reloadActiveTab: () => boolean;
	switchToBranchByIndex: (index: number) => void;
	isQuickSwitcherOpen: () => boolean;
	toggleMarkdownPanel: () => void;
	toggleSidebar: () => void;
	toggleSettings: () => void;
	toggleTaskQueue: () => void;
	toggleGitOpsPanel: () => void;
	toggleHelpPanel: () => void;
	toggleIdeasPanel: () => void;
	toggleFileBrowserPanel: () => void;
	requestFileBrowserContentSearch: () => void;
	toggleOutlinePanel: () => void;
	askSideQuestion: () => void;
	findInTerminal: () => void;
	toggleCommandPalette: () => void;
	toggleActivityDashboard: () => void;
	toggleWorktreeManager: () => void;
	toggleBranchSwitcher: () => void;
	toggleErrorLog: () => void;
	toggleBranchesTab: () => void;
	toggleAiChatPanel: () => void;
	toggleMcpPopup: () => void;
	clearScrollback: () => void;
	scrollToTop: () => void;
	scrollToBottom: () => void;
	scrollPageUp: () => void;
	scrollPageDown: () => void;
	toggleZoomPane: () => void;
	toggleFocusMode: () => void;
	closeActivePane?: () => void;
	closeActiveTabOrPane: () => void;
	togglePromptLibrary: () => void;
	toggleDiffScroll: () => void;
	toggleGlobalWorkspace: () => void;
	openFile: () => void;
	newFile: () => void;
	openFolder: () => void;
	openPath: () => void;
	openSecondaryWindow: () => void;
	toggleCommandOverview: () => void;
	openTasks: () => void;
	openBrowser: () => void;
	toggleComposePanel: () => void;
	detachActivityDashboard: () => void;
	toggleProcessManager: () => void;
	toggleGenerators: () => void;
	showRemoteQr: () => void;
	blockPrev: () => void;
	blockNext: () => void;
	blockFoldToggle: () => void;
	blockSearchToggle: () => void;
	/** Fire a smart prompt whose configured shortcut matches `combo`. Returns
	 *  true if a prompt was found and triggered. Built-in actions take precedence. */
	runSmartPromptByCombo: (combo: string) => boolean;
}

/** Keys that are modifiers only — not real shortcut targets */
const modifierKeys = new Set(["control", "meta", "alt", "shift"]);

/**
 * Shift changes the character produced by a key (e.g. Shift+[ → {).
 * Map shifted characters back to their unshifted base so combos match
 * the binding definitions which use the unshifted key name.
 */
const SHIFTED_KEY_MAP: Record<string, string> = {
	"{": "[",
	"}": "]",
	"+": "=",
	"~": "`",
	"!": "1",
	"@": "2",
	"#": "3",
	$: "4",
	"%": "5",
	"^": "6",
	"&": "7",
	"*": "8",
	"(": "9",
	")": "0",
	_: "-",
	"|": "\\",
	":": ";",
	'"': "'",
	"<": ",",
	">": ".",
	"?": "/",
};

/**
 * Convert a KeyboardEvent into a normalized combo string that matches our keybinding format.
 * "Cmd" maps to the platform primary modifier: metaKey on macOS, ctrlKey on Windows/Linux.
 * "Ctrl" is the literal Control key on macOS (separate from Cmd).
 * On macOS bare Ctrl+letter must NOT match "Cmd+key" shortcuts — those are terminal
 * control codes (Ctrl+A = SOH, Ctrl+E = ENQ, etc.) that must reach the PTY.
 * Ctrl+non-letter (e.g. Ctrl+Tab) is safe and gets the "ctrl" modifier.
 */
export function eventToCombo(e: KeyboardEvent): string {
	const parts: string[] = [];
	const mac = isMacOS();
	const primaryMod = mac ? e.metaKey : e.ctrlKey;
	if (primaryMod) parts.push("cmd");
	// On macOS, expose Ctrl as a separate "ctrl" modifier (for Ctrl+Tab etc.)
	if (mac && e.ctrlKey && !e.metaKey) parts.push("ctrl");
	if (e.altKey) parts.push("alt");
	if (e.shiftKey) parts.push("shift");

	// For modifier-only keydowns (e.g. pressing Shift alone), key would be "Shift"
	// — skip those since they're not real shortcuts
	let key = e.key.toLowerCase();
	if (modifierKeys.has(key)) return "";

	// On macOS, Option modifies the character (Cmd+Alt+A → "å"). When Alt is
	// held, derive letter/digit keys from e.code so combos match binding defs.
	if (e.altKey && e.code) {
		if (e.code.length === 4 && e.code.startsWith("Key")) {
			key = e.code.charAt(3).toLowerCase();
		} else if (e.code.length === 6 && e.code.startsWith("Digit")) {
			key = e.code.charAt(5);
		}
	}

	// Un-shift the key so combos match binding definitions
	if (e.shiftKey && SHIFTED_KEY_MAP[key]) {
		key = SHIFTED_KEY_MAP[key];
	}

	parts.sort();
	parts.push(key);
	return parts.join("+");
}

/** Dispatch an action to the appropriate handler. Returns true if handled. */
function dispatchAction(action: ActionName, handlers: ShortcutHandlers): boolean {
	switch (action) {
		// Zoom
		case "zoom-in":
			handlers.zoomIn();
			return true;
		case "zoom-out":
			handlers.zoomOut();
			return true;
		case "zoom-reset":
			handlers.zoomReset();
			return true;
		case "zoom-in-all":
			handlers.zoomInAll();
			return true;
		case "zoom-out-all":
			handlers.zoomOutAll();
			return true;
		case "zoom-reset-all":
			handlers.zoomResetAll();
			return true;

		// Terminal management
		case "new-terminal":
			handlers.createNewTerminal();
			return true;
		case "close-terminal": {
			handlers.closeActiveTabOrPane();
			return true;
		}
		case "reopen-closed-tab":
			handlers.reopenClosedTab();
			return true;
		case "clear-terminal":
			handlers.clearTerminal();
			return true;
		case "refresh-terminal":
			handlers.refreshTerminal();
			return true;

		// Split panes
		case "split-vertical":
			handlers.handleSplit("vertical");
			return true;
		case "split-horizontal":
			handlers.handleSplit("horizontal");
			return true;

		// Run command
		case "run-command":
			handlers.handleRunCommand(false);
			return true;
		case "edit-command":
			handlers.handleRunCommand(true);
			return true;
		case "reload-tab":
			return handlers.reloadActiveTab();

		// Panel toggles
		case "toggle-markdown":
			handlers.toggleMarkdownPanel();
			return true;
		case "toggle-notes":
			handlers.toggleIdeasPanel();
			return true;
		case "toggle-file-browser":
			handlers.toggleFileBrowserPanel();
			return true;
		case "toggle-file-browser-content-search":
			handlers.requestFileBrowserContentSearch();
			return true;
		case "toggle-outline":
			handlers.toggleOutlinePanel();
			return true;
		case "ask-side-question":
			handlers.askSideQuestion();
			return true;
		case "toggle-settings":
			handlers.toggleSettings();
			return true;
		case "toggle-task-queue":
			handlers.toggleTaskQueue();
			return true;
		case "toggle-sidebar":
			handlers.toggleSidebar();
			return true;
		case "toggle-git-ops":
			handlers.toggleGitOpsPanel();
			return true;
		case "toggle-help":
			handlers.toggleHelpPanel();
			return true;
		case "find-in-terminal":
			handlers.findInTerminal();
			return true;
		case "command-palette":
			handlers.toggleCommandPalette();
			return true;
		case "progress":
			progressStore.toggle();
			return true;
		case "activity-dashboard":
			handlers.toggleActivityDashboard();
			return true;
		case "worktree-manager":
			handlers.toggleWorktreeManager();
			return true;
		case "quick-branch-switch":
			handlers.toggleBranchSwitcher();
			return true;
		case "toggle-error-log":
			handlers.toggleErrorLog();
			return true;
		case "toggle-branches-tab":
			handlers.toggleBranchesTab();
			return true;
		case "toggle-ai-chat":
			if (settingsStore.isAiChatEnabled()) handlers.toggleAiChatPanel();
			return true;
		case "toggle-mcp-popup":
			handlers.toggleMcpPopup();
			return true;
		case "clear-scrollback":
			handlers.clearScrollback();
			return true;
		case "scroll-to-top":
			handlers.scrollToTop();
			return true;
		case "scroll-to-bottom":
			handlers.scrollToBottom();
			return true;
		case "scroll-page-up":
			handlers.scrollPageUp();
			return true;
		case "scroll-page-down":
			handlers.scrollPageDown();
			return true;
		case "zoom-pane":
			handlers.toggleZoomPane();
			return true;
		case "toggle-focus-mode":
			handlers.toggleFocusMode();
			return true;
		case "prompt-library":
			handlers.togglePromptLibrary();
			return true;
		case "toggle-diff-scroll":
			handlers.toggleDiffScroll();
			return true;
		case "toggle-global-workspace":
			handlers.toggleGlobalWorkspace();
			return true;
		case "open-file":
			handlers.openFile();
			return true;
		case "new-file":
			handlers.newFile();
			return true;
		case "open-folder":
			handlers.openFolder();
			return true;
		case "open-path":
			handlers.openPath();
			return true;
		case "open-secondary-window":
			handlers.openSecondaryWindow();
			return true;
		case "command-overview":
			handlers.toggleCommandOverview();
			return true;
		case "open-tasks":
			handlers.openTasks();
			return true;
		case "open-browser":
			handlers.openBrowser();
			return true;
		case "toggle-compose-panel":
			handlers.toggleComposePanel();
			return true;
		case "answers-only":
			terminalsStore.toggleAnswersOnly();
			return true;
		case "toggle-hands-free":
			if (dictationStore.state.enabled) void toggleHandsFreeConversation();
			return true;
		case "detach-activity-dashboard":
			handlers.detachActivityDashboard();
			return true;
		case "block-fold-toggle":
			handlers.blockFoldToggle();
			return true;
		case "block-prev":
			handlers.blockPrev();
			return true;
		case "block-next":
			handlers.blockNext();
			return true;
		case "block-search-toggle":
			handlers.blockSearchToggle();
			return true;

		// Tab navigation
		case "prev-tab":
			handlers.navigateTab("prev");
			return true;
		case "next-tab":
			handlers.navigateTab("next");
			return true;
		case "focus-last-terminal":
			handlers.focusLastTerminal();
			return true;
		case "history-back":
			handlers.historyBack();
			return true;
		case "history-forward":
			handlers.historyForward();
			return true;
		case "jump-waiting-terminal":
			handlers.jumpWaitingTerminal();
			return true;

		default: {
			// switch-tab-N
			const tabMatch = action.match(/^switch-tab-(\d)$/);
			if (tabMatch) {
				const index = parseInt(tabMatch[1], 10) - 1;
				selectTabByIndex(handlers, index);
				return true;
			}

			// switch-branch-N
			const branchMatch = action.match(/^switch-branch-(\d)$/);
			if (branchMatch) {
				handlers.switchToBranchByIndex(parseInt(branchMatch[1], 10));
				return true;
			}

			return false;
		}
	}
}

/** Select the tab at `index` (0-based) as displayed: the workspace tabs in the
 *  global workspace, the active branch's terminals otherwise. */
function selectTabByIndex(handlers: ShortcutHandlers, index: number): void {
	const ids = globalWorkspaceTabIds() ?? handlers.terminalIds();
	if (index < ids.length) handlers.handleTerminalSelect(ids[index]);
}

/** Register keyboard shortcuts. Returns cleanup function. */
export function useKeyboardShortcuts(handlers: ShortcutHandlers): () => void {
	const handleKeydown = (e: KeyboardEvent) => {
		// Ctrl+Tab / Ctrl+Shift+Tab — must run BEFORE dedup guard because the native
		// menu accelerator also fires for this combo; we still need preventDefault
		// here to stop the Tab keypress from reaching the terminal.
		// Ctrl+Tab on macOS is handled by a native NSEvent monitor (tab_shortcut.rs)
		// that emits "ctrl-tab" Tauri events. On Win/Linux, JS sees the keydown:
		if (e.ctrlKey && !e.metaKey && !e.altKey && e.key === "Tab") {
			e.preventDefault();
			if (paneLayoutStore.isSplit()) {
				// Cycle tabs within active pane group only
				const group = paneLayoutStore.getActiveGroup();
				if (group && group.tabs.length > 1) {
					const currentIdx = group.tabs.findIndex((t) => t.id === group.activeTabId);
					const delta = e.shiftKey ? -1 : 1;
					const nextIdx = (currentIdx + delta + group.tabs.length) % group.tabs.length;
					paneLayoutStore.setActiveTab(group.id, group.tabs[nextIdx].id);
				}
			} else {
				handlers.navigateTab(e.shiftKey ? "prev" : "next");
			}
			return;
		}

		// Skip if a native menu accelerator already handled this shortcut (dedup guard)
		if (Date.now() - lastMenuActionTime < 200) return;

		// Quick switch to branch by index (Cmd+Ctrl+N on macOS, Ctrl+Alt+N on Win/Linux)
		// This uses platform-specific modifier detection, handled separately
		// The chord's hints are shown on the tabs in the global workspace (App.tsx),
		// so there it selects tab N and never leaves the workspace.
		if (isQuickSwitcherActive(e) && e.key >= "1" && e.key <= "9") {
			e.preventDefault();
			const index = parseInt(e.key, 10);
			if (globalWorkspaceStore.isActive()) selectTabByIndex(handlers, index - 1);
			else handlers.switchToBranchByIndex(index);
			return;
		}

		// The held chord also prefixes configured letter actions (Ctrl+Alt+V on Win/Linux).
		// Numeric branch selection keeps priority above; do not suppress those actions.
		if (handlers.isQuickSwitcherOpen() && !isQuickSwitcherActive(e)) return;

		// Navigate between split panes (Alt+Arrow) — layout-dependent, not configurable
		// Skip when focus is in an input field (Alt+Arrow = move cursor by word on macOS)
		const activeTag = (e.target as HTMLElement)?.tagName;
		const inInputField = activeTag === "INPUT" || activeTag === "TEXTAREA" || activeTag === "SELECT";
		if (e.altKey && !(e.metaKey || e.ctrlKey) && !e.shiftKey && !inInputField) {
			if (paneLayoutStore.isSplit()) {
				const arrowMap: Record<string, "left" | "right" | "up" | "down"> = {
					ArrowLeft: "left",
					ArrowRight: "right",
					ArrowUp: "up",
					ArrowDown: "down",
				};
				const dir = arrowMap[e.key];
				if (dir) {
					e.preventDefault();
					const targetGroupId = paneLayoutStore.navigatePane(dir);
					if (targetGroupId) {
						const group = paneLayoutStore.state.groups[targetGroupId];
						const termTab = group?.tabs.find((t) => t.type === "terminal");
						if (termTab) {
							terminalsStore.setActive(termTab.id);
							requestAnimationFrame(() => terminalsStore.get(termTab.id)?.ref?.focus());
						}
					}
					return;
				}
			}
		}

		// Convert event to normalized combo and look up action
		const combo = eventToCombo(e);
		if (!combo) return;

		// In browser mode, don't intercept combos reserved by the browser
		if (!isTauri() && BROWSER_RESERVED_COMBOS.has(combo)) return;

		// Handle "+" key as alias for "=" in zoom-in (Cmd+= and Cmd++ both zoom in)
		let action = keybindingsStore.getActionForCombo(combo);
		if (!action && e.key === "+" && (e.metaKey || e.ctrlKey)) {
			const altCombo = normalizeCombo("Cmd+=");
			action = keybindingsStore.getActionForCombo(altCombo);
		}

		if (action) {
			// Plugin-registered commands are dispatched through pluginRegistry.
			// Built-in actions go through the static dispatchAction switch.
			if (action.startsWith("plugin:")) {
				if (pluginRegistry.invokePluginCommand(action)) {
					e.preventDefault();
				}
			} else if (dispatchAction(action as ActionName, handlers)) {
				e.preventDefault();
			}
		} else if (handlers.runSmartPromptByCombo?.(combo)) {
			// No built-in/plugin action — try a user-configured smart prompt shortcut.
			// Optional-chained so a stale HMR handlers object (dev hot-reload of this
			// module before App's handlers are recreated) can't hard-crash the session;
			// the field stays required in the interface so real callers must provide it.
			e.preventDefault();
		}
	};

	// Held quick-switcher chords must dispatch before the terminal's target listener.
	const handleQuickSwitcherKeydown = (e: KeyboardEvent) => {
		if (!isQuickSwitcherActive(e)) return;
		handleKeydown(e);
		if (e.defaultPrevented) e.stopPropagation();
	};
	const handleOtherKeydown = (e: KeyboardEvent) => {
		if (!isQuickSwitcherActive(e)) handleKeydown(e);
	};
	document.addEventListener("keydown", handleQuickSwitcherKeydown, true);
	document.addEventListener("keydown", handleOtherKeydown);
	return () => {
		document.removeEventListener("keydown", handleQuickSwitcherKeydown, true);
		document.removeEventListener("keydown", handleOtherKeydown);
	};
}
