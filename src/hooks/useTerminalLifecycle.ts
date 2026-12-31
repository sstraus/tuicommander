import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import { createMemo, createSignal } from "solid-js";
import { invoke } from "../invoke";
import { closePanel } from "../panelRouter";
import { appLogger } from "../stores/appLogger";
import { diffTabsStore } from "../stores/diffTabs";
import { editorTabsStore } from "../stores/editorTabs";
import { mdTabsStore } from "../stores/mdTabs";
import { paneLayoutStore } from "../stores/paneLayout";
import { currentBranchKey, repositoriesStore } from "../stores/repositories";
import { settingsStore } from "../stores/settings";
import { tabOrderingStore } from "../stores/tabManager";
import { terminalsStore } from "../stores/terminals";
import { uiStore } from "../stores/ui";
import { readClipboard, writeClipboard } from "../utils/clipboard";
import { getFocusedFrameSelection } from "../utils/focusedSelection";
import { markdownDocumentPanelId } from "../utils/markdownDocumentPanelId";
import { navigateToTerminal } from "../utils/navigateToTerminal";
import { assignTabToActiveGroup } from "../utils/paneTabAssign";
import { isPaneTabLive } from "../utils/paneTabLiveness";
import { forgetSavedTerminal } from "../utils/savedTabs";
import { filterValidTerminals } from "../utils/terminalFilter";
import { clampFontSize, FONT_STEP } from "../utils/terminalZoom";

/** Dependencies injected into useTerminalLifecycle */
export interface TerminalLifecycleDeps {
	pty: {
		canSpawn: () => Promise<boolean>;
		close: (sessionId: string) => Promise<void>;
	};
	dialogs: {
		confirmCloseTerminal: (name: string) => Promise<boolean>;
		confirmSaveChanges: (fileName: string) => Promise<"confirm" | "cancel" | "discard">;
		confirm: (options: {
			title: string;
			message: string;
			okLabel?: string;
			cancelLabel?: string;
			kind?: "info" | "warning" | "error";
		}) => Promise<boolean>;
	};
	setStatusInfo: (msg: string) => void;
	getDefaultFontSize: () => number;
}

/** Terminal lifecycle management: zoom, create/close, navigate, clipboard */
export function useTerminalLifecycle(deps: TerminalLifecycleDeps) {
	const [closedTabs, setClosedTabs] = createSignal<Array<{ name: string; fontSize: number; cwd: string | null }>>([]);

	const activeFontSize = () => {
		const active = terminalsStore.getActive();
		return active?.fontSize ?? deps.getDefaultFontSize();
	};

	const setZoom = (fontSize: number) => {
		const activeId = terminalsStore.state.activeId;
		if (!activeId) return;
		const clamped = clampFontSize(fontSize);
		terminalsStore.setFontSize(activeId, clamped);
	};

	const zoomIn = () => setZoom(activeFontSize() + FONT_STEP);
	const zoomOut = () => setZoom(activeFontSize() - FONT_STEP);
	const zoomReset = () => setZoom(deps.getDefaultFontSize());

	const setZoomAll = (getFontSize: (current: number) => number) => {
		for (const id of terminalsStore.getIds()) {
			const current = terminalsStore.state.terminals[id]?.fontSize ?? deps.getDefaultFontSize();
			const clamped = clampFontSize(getFontSize(current));
			terminalsStore.setFontSize(id, clamped);
		}
	};
	const zoomInAll = () => setZoomAll((cur) => cur + FONT_STEP);
	const zoomOutAll = () => setZoomAll((cur) => cur - FONT_STEP);
	const zoomResetAll = () => setZoomAll(() => deps.getDefaultFontSize());

	const createNewTerminal = async () => {
		const canSpawn = await deps.pty.canSpawn();
		if (!canSpawn) {
			deps.setStatusInfo("Max sessions reached (50)");
			return;
		}

		const activeTerminal = terminalsStore.getActive();
		const id = terminalsStore.add({
			sessionId: null,
			fontSize: activeTerminal?.fontSize ?? deps.getDefaultFontSize(),
			name: terminalsStore.nextDefaultName(),
			cwd: activeTerminal?.cwd ?? repositoriesStore.state.activeRepoPath ?? null,
			awaitingInput: null,
		});

		assignTabToActiveGroup(id, "terminal");
		terminalsStore.setActive(id);
		return id;
	};

	/** After closing a non-terminal tab, select a sibling on the same branch or fall back to the last terminal */
	/** Remove a tab from its pane group; if the group has no live content left, collapse the split.
	 *  A tab whose content never made it into (or was removed from) its owning store — e.g. a
	 *  tmux-shim-materialized terminal killed outside the normal close path, or a diff/markdown/
	 *  editor tab whose store entry was dropped by some other code path — is a ghost: it can never
	 *  be closed by the user (no tab strip entry, no close button), so a raw tabs.length check can
	 *  never reach zero and the pane gets stuck open forever. Ghosts don't count as live content
	 *  for this check (see isPaneTabLive's doc comment). This only re-evaluates a group when ANOTHER
	 *  of its tabs is closed — a solo-ghost group with no live sibling to ever trigger a close needs
	 *  the separate terminalsStore.onRemove sweep wired in utils/paneTabLiveness.ts. */
	const removeTabFromPane = (tabId: string) => {
		const containingGroup = paneLayoutStore.getGroupForTab(tabId);
		if (!containingGroup) return;
		paneLayoutStore.removeTab(containingGroup, tabId);
		const updated = paneLayoutStore.state.groups[containingGroup];
		const hasLiveContent = updated?.tabs.some(isPaneTabLive);
		if (!updated || !hasLiveContent) {
			paneLayoutStore.closePane(containingGroup);
		}
	};

	const selectAfterNonTerminalClose = (
		store: {
			getIds: () => string[];
			getVisibleIds: (key: string | null) => string[];
			setActive: (id: string | null) => void;
		},
		closedId: string,
	) => {
		const branchKey = currentBranchKey() ?? null;
		const remaining = store.getVisibleIds(branchKey).filter((i) => i !== closedId);
		if (remaining.length > 0) {
			handleTerminalSelect(remaining.at(-1)!);
		} else {
			// No more tabs of this type — return to last terminal on active branch (never pick orphans)
			const activeRepo = repositoriesStore.getActive();
			const branchTerminals = activeRepo?.activeWorkspaceId
				? (activeRepo.workspaces[activeRepo.activeWorkspaceId]?.terminals ?? [])
				: [];
			const nextTerminal = branchTerminals.length > 0 ? branchTerminals.at(-1)! : null;
			if (nextTerminal) {
				handleTerminalSelect(nextTerminal);
			}
		}
	};

	const closeTerminal = async (id: string, skipConfirm = false) => {
		if (id.startsWith("diff-")) {
			selectAfterNonTerminalClose(diffTabsStore, id);
			diffTabsStore.remove(id);
			removeTabFromPane(id);
			return;
		}

		if (id.startsWith("md-")) {
			const panelId = markdownDocumentPanelId(id);
			if (uiStore.isDetached(panelId)) {
				uiStore.clearDetached(panelId);
				try {
					await closePanel(panelId);
				} catch (error) {
					appLogger.warn("app", "Failed to close detached Markdown window", error);
				}
			}
			if (mdTabsStore.state.activeId === id || !mdTabsStore.get(id)) {
				selectAfterNonTerminalClose(mdTabsStore, id);
			}
			mdTabsStore.remove(id);
			removeTabFromPane(id);
			return;
		}

		if (id.startsWith("edit-")) {
			const tab = editorTabsStore.get(id);
			if (!skipConfirm && tab?.isDirty) {
				const choice = await deps.dialogs.confirmSaveChanges(tab.fileName);
				// Cancel keeps the tab open; Save persists then closes; Don't Save discards.
				if (choice === "cancel") return;
				if (choice === "confirm") {
					const handle = editorTabsStore.getHandle<{ save?: () => Promise<void> }>(id);
					if (handle?.save) await handle.save();
				}
			}
			selectAfterNonTerminalClose(editorTabsStore, id);
			editorTabsStore.remove(id);
			removeTabFromPane(id);
			return;
		}

		const terminal = terminalsStore.get(id);
		if (!terminal) return;

		// Confirm only when a non-shell process is running (claude, htop, node, etc.).
		// Plain idle shells close immediately. We ask the backend for the foreground
		// process name — if it's a shell (zsh/bash/fish), it returns null.
		if (!skipConfirm && terminal.sessionId && settingsStore.state.confirmBeforeClosingTab) {
			try {
				const fg = await invoke<string | null>("has_foreground_process", { sessionId: terminal.sessionId });
				if (fg) {
					const confirmed = await deps.dialogs.confirmCloseTerminal(terminal.name);
					if (!confirmed) return;
				}
			} catch {
				// Backend call failed (session already gone) — close without confirmation
			}
		}

		if (terminalsStore.isDetached(id)) {
			const windowLabel = terminalsStore.state.detachedWindows[id];
			terminalsStore.reattach(id);
			if (windowLabel) {
				WebviewWindow.getByLabel(windowLabel)
					.then((w) => w?.close())
					.catch((err) =>
						appLogger.warn("terminal", `Failed to close floating window ${windowLabel} on tab close`, err),
					);
			}
		}

		setClosedTabs((prev) => [
			...prev.slice(-9),
			{ name: terminal.name, fontSize: terminal.fontSize, cwd: terminal.cwd },
		]);

		if (terminal.sessionId) {
			try {
				await deps.pty.close(terminal.sessionId);
			} catch (err) {
				appLogger.error("terminal", "Failed to close PTY", err);
			}
		}

		// Remove terminal tab from its pane group (if any)
		removeTabFromPane(id);
		let survivorId: string | null = null;
		const activeGroup = paneLayoutStore.getActiveGroup();
		const termTab = activeGroup?.tabs.find((t) => t.type === "terminal");
		if (termTab) survivorId = termTab.id;

		forgetSavedTerminal(id);
		const owner = repositoriesStore.findOwnerForTerminal(id);
		if (owner) {
			repositoriesStore.removeTerminalFromWorkspace(owner.repoPath, owner.workspaceId, id);
		}
		const activeRepo = repositoriesStore.getActive();

		const wasActive = terminalsStore.state.activeId === id;
		terminalsStore.remove(id);

		// Focus the next tab when closing the active one — handleTerminalSelect
		// sets activeId AND calls ref.focus() (terminalsStore.remove sets activeId to null).
		// Only select terminals from the same branch to avoid cross-repo activation.
		if (wasActive) {
			const branchTerminals = activeRepo?.activeWorkspaceId
				? (activeRepo.workspaces[activeRepo.activeWorkspaceId]?.terminals ?? [])
				: [];
			const nextId = survivorId ?? (branchTerminals.length > 0 ? branchTerminals.at(-1)! : null);
			if (nextId) {
				// Defer one frame: SolidJS renders the next terminal on remove(),
				// but ref.focus() inside handleTerminalSelect needs the DOM node present.
				// Guard: the target may have been closed by a concurrent close-all loop.
				requestAnimationFrame(() => {
					if (
						terminalsStore.get(nextId) ||
						nextId.startsWith("diff-") ||
						nextId.startsWith("md-") ||
						nextId.startsWith("edit-")
					) {
						handleTerminalSelect(nextId);
					}
				});
			}
		}
	};

	/** Editor tabs the tab bar shows for the current branch — bulk closes never reach other repos. */
	const scopedEditorIds = () => {
		const repoPath = repositoriesStore.state.activeRepoPath;
		return editorTabsStore.getVisibleIds(currentBranchKey() ?? (repoPath ? `${repoPath}|` : null));
	};

	/** One at a time through closeTerminal so each dirty tab gets its save prompt. */
	const closeEditorTabs = async (ids: string[]) => {
		for (const id of ids) await closeTerminal(id);
	};

	const closeOtherTabs = async (keepId: string) => {
		if (keepId.startsWith("diff-")) {
			for (const id of diffTabsStore.getIds()) {
				if (id !== keepId) {
					diffTabsStore.remove(id);
				}
			}
			diffTabsStore.setActive(keepId);
			handleTerminalSelect(keepId);
			return;
		}
		if (keepId.startsWith("md-")) {
			for (const id of mdTabsStore.getIds()) {
				if (id !== keepId) {
					mdTabsStore.remove(id);
				}
			}
			mdTabsStore.setActive(keepId);
			handleTerminalSelect(keepId);
			return;
		}
		if (keepId.startsWith("edit-")) {
			await closeEditorTabs(scopedEditorIds().filter((id) => id !== keepId));
			editorTabsStore.setActive(keepId);
			handleTerminalSelect(keepId);
			return;
		}
		const ids = filterValidTerminals(repositoriesStore.getActiveTerminals(), terminalsStore.getIds());
		const results = await Promise.allSettled(ids.filter((id) => id !== keepId).map((id) => closeTerminal(id, true)));
		for (const result of results) {
			if (result.status === "rejected") {
				appLogger.warn("terminal", "closeOtherTabs: failed to close terminal", result.reason);
			}
		}
		handleTerminalSelect(keepId);
	};

	const closeTabsToRight = async (afterId: string) => {
		const store = afterId.startsWith("diff-") ? diffTabsStore : afterId.startsWith("md-") ? mdTabsStore : null;
		if (afterId.startsWith("edit-")) {
			const ids = scopedEditorIds();
			const activeId = editorTabsStore.state.activeId;
			const toClose = ids.slice(ids.indexOf(afterId) + 1);
			await closeEditorTabs(toClose);
			// Keep the anchor tab focused when the active tab was among those closed
			if (activeId !== null && toClose.includes(activeId) && !editorTabsStore.get(activeId)) {
				handleTerminalSelect(afterId);
			}
			return;
		}
		if (store) {
			const ids = store.getIds();
			const idx = ids.indexOf(afterId);
			const toRemove = ids.slice(idx + 1);
			const activeId = store.state.activeId;
			const wasActiveRemoved = activeId !== null && toRemove.includes(activeId);
			for (const id of toRemove) {
				store.remove(id);
			}
			// remove() nulls activeId when it closes the active tab — keep the anchor tab focused
			if (wasActiveRemoved) handleTerminalSelect(afterId);
			return;
		}
		const ids = filterValidTerminals(repositoriesStore.getActiveTerminals(), terminalsStore.getIds());
		const idx = ids.indexOf(afterId);
		const results = await Promise.allSettled(ids.slice(idx + 1).map((id) => closeTerminal(id, true)));
		for (const result of results) {
			if (result.status === "rejected") {
				appLogger.warn("terminal", "closeTabsToRight: failed to close terminal", result.reason);
			}
		}
	};

	const reopenClosedTab = async () => {
		const closed = closedTabs();
		if (closed.length === 0) return;

		const last = closed.at(-1)!;
		setClosedTabs((prev) => prev.slice(0, -1));

		const canSpawn = await deps.pty.canSpawn();
		if (!canSpawn) {
			deps.setStatusInfo("Max sessions reached (50)");
			return;
		}

		const id = terminalsStore.add({
			sessionId: null,
			fontSize: last.fontSize,
			name: last.name,
			cwd: last.cwd,
			awaitingInput: null,
		});

		terminalsStore.setActive(id);
	};

	/** Terminal IDs for the active branch (memoized) */
	const terminalIds = createMemo(() => {
		return filterValidTerminals(repositoriesStore.getActiveTerminals(), terminalsStore.getIds());
	});

	/** Tab IDs that prev/next cycles through. Terminals only by default; when the
	 *  `tabCyclingAllTypes` setting is on, include diff/md/editor tabs too, ordered
	 *  via the shared tabOrdering primitive (same one TabBar uses in free mode). */
	const cycleTabIds = (): string[] => {
		const terminals = terminalIds();
		if (!settingsStore.state.tabCyclingAllTypes) return terminals;
		const branchKey = currentBranchKey() ?? null;
		const union = new Set<string>([
			...terminals,
			...diffTabsStore.getVisibleIds(branchKey),
			...mdTabsStore.getVisibleIds(branchKey),
			...editorTabsStore.getVisibleIds(branchKey),
		]);
		return tabOrderingStore.getOrdered(union);
	};

	const navigateTab = (direction: "prev" | "next") => {
		const ids = cycleTabIds();
		if (ids.length <= 1) return;

		const activeId =
			terminalsStore.state.activeId ||
			diffTabsStore.state.activeId ||
			mdTabsStore.state.activeId ||
			editorTabsStore.state.activeId ||
			"";
		const currentIndex = ids.indexOf(activeId);
		if (currentIndex === -1) return;

		let newIndex: number;
		if (direction === "prev") {
			newIndex = currentIndex === 0 ? ids.length - 1 : currentIndex - 1;
		} else {
			newIndex = currentIndex === ids.length - 1 ? 0 : currentIndex + 1;
		}

		handleTerminalSelect(ids[newIndex]);
	};

	const clearTerminal = () => {
		const active = terminalsStore.getActive();
		if (active?.ref) {
			active.ref.clear();
		}
	};

	const refreshTerminal = () => {
		const active = terminalsStore.getActive();
		if (active?.ref) {
			active.ref.refresh();
		}
	};

	const clearScrollback = () => {
		const active = terminalsStore.getActive();
		if (active?.ref) {
			active.ref.clear();
		}
	};

	const scrollToTop = () => terminalsStore.getActive()?.ref?.scrollToTop();
	const scrollToBottom = () => terminalsStore.getActive()?.ref?.scrollToBottom();
	const scrollPageUp = () => terminalsStore.getActive()?.ref?.scrollPages(-1);
	const scrollPageDown = () => terminalsStore.getActive()?.ref?.scrollPages(1);

	const copyFromTerminal = async () => {
		try {
			// A focused panel iframe (plugin dashboard, HTML preview) owns its own
			// selection and wins outright — the active terminal may still be holding a
			// stale highlight from before the user switched tabs.
			// Otherwise prefer xterm's selection (canvas-rendered, invisible to DOM),
			// then fall back to host DOM selection (code editor, diff panels, etc.).
			const active = terminalsStore.getActive();
			const rawSel = getFocusedFrameSelection() || active?.ref?.getSelection() || window.getSelection()?.toString();
			const selection = rawSel
				? rawSel
						.split("\n")
						.map((l) => l.trimEnd())
						.join("\n")
				: "";
			if (selection) {
				await writeClipboard(selection);
				deps.setStatusInfo("Copied to clipboard");
			}
		} catch (err) {
			appLogger.error("terminal", "Failed to copy", err);
		}
	};

	const pasteToTerminal = async () => {
		try {
			const text = await readClipboard();
			const active = terminalsStore.getActive();
			if (active?.ref && text) {
				active.ref.paste(text);
			}
		} catch (err) {
			appLogger.error("terminal", "Failed to paste", err);
		}
	};

	/** Guard against cross-repo terminal activation from stray DOM focus events.
	 *  Hidden terminals (display:none) can receive xterm focus events — block those
	 *  and restore focus to the legitimate active terminal. */
	const handleTerminalFocus = (id: string) => {
		const activeTerminals = repositoriesStore.getActiveTerminals();
		if (activeTerminals.length > 0 && !activeTerminals.includes(id)) {
			appLogger.warn("terminal", `handleTerminalFocus BLOCKED: ${id} not in active branch`, { activeTerminals });
			terminalsStore.getActive()?.ref?.focus();
			return;
		}
		terminalsStore.setActive(id);
		activateInPaneGroup(id, "terminal");
	};

	/** Activate a tab inside its pane group when split is on.
	 *  Orphan tabs (not in any group) are left alone — they render
	 *  full-screen via the flat rendering path in TerminalArea. */
	const activateInPaneGroup = (id: string, _type: "terminal" | "markdown" | "diff" | "editor") => {
		if (!paneLayoutStore.isSplit()) return;
		const groupId = paneLayoutStore.getGroupForTab(id);
		if (groupId) {
			paneLayoutStore.setActiveGroup(groupId);
			paneLayoutStore.setActiveTab(groupId, id);
		}
	};

	const handleTerminalSelect = (id: string) => {
		// Each setActive deactivates the other panes itself (activatePaneExclusively).
		if (id.startsWith("diff-")) {
			diffTabsStore.setActive(id);
			activateInPaneGroup(id, "diff");
		} else if (id.startsWith("md-")) {
			mdTabsStore.setActive(id);
			activateInPaneGroup(id, "markdown");
		} else if (id.startsWith("edit-")) {
			editorTabsStore.setActive(id);
			activateInPaneGroup(id, "editor");
		} else {
			navigateToTerminal(id);
		}
	};

	return {
		activeFontSize,
		zoomIn,
		zoomOut,
		zoomReset,
		zoomInAll,
		zoomOutAll,
		zoomResetAll,
		createNewTerminal,
		closeTerminal,
		closeOtherTabs,
		closeTabsToRight,
		reopenClosedTab,
		navigateTab,
		clearTerminal,
		refreshTerminal,
		clearScrollback,
		scrollToTop,
		scrollToBottom,
		scrollPageUp,
		scrollPageDown,
		copyFromTerminal,
		pasteToTerminal,
		handleTerminalFocus,
		handleTerminalSelect,
		terminalIds,
	};
}
