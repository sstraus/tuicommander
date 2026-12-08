import { type Component, createMemo, createSignal, For, Show } from "solid-js";
import { useNativeKeyCombo } from "../../../hooks/useNativeKeyCombo";
import { t } from "../../../i18n";
import { type ActionName, normalizeCombo } from "../../../keybindingDefaults";
import { getModifierSymbol, isMacOS } from "../../../platform";
import { appLogger } from "../../../stores/appLogger";
import { keybindingsStore } from "../../../stores/keybindings";
import { settingsStore } from "../../../stores/settings";
import { isTauri } from "../../../transport";
import { comboToDisplay, keyFor } from "../../../utils/hotkey";
import { keyEventToCombo, validateGlobalHotkeyCombo } from "../../../utils/keyRecorder";
import { KeyComboCapture } from "../../shared/KeyComboCapture";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";
import { ContextualHelp } from "../ContextualHelp";
import s from "../Settings.module.css";
import { SectionCard, SettingPageHeader, SettingRow } from "../SettingsPrimitives";
import w from "./WorkspaceTabs.module.css";

/**
 * Guard that remembers the pre-capture global-hotkey value and restores it
 * when the capture session ends without a successful `onChange`. Escape (or
 * any other blur) in the KeyComboCapture widget emits onCapturingChange(false)
 * without a preceding onChange — without this guard the hotkey cleared at the
 * start of the session never comes back and the user silently loses their
 * configured hotkey (story 1280-6717).
 *
 * Pure — takes the current/setter as a port so unit tests can drive it
 * without Solid or settings-store internals.
 */
export function createGlobalHotkeyCaptureGuard(api: {
	getCurrent: () => string | null;
	setCurrent: (value: string | null) => Promise<void>;
}) {
	let savedValue: string | null = null;
	let sessionActive = false;
	let sawChangeThisSession = false;
	return {
		async onCapturingChange(capturing: boolean): Promise<void> {
			if (capturing) {
				sessionActive = true;
				sawChangeThisSession = false;
				savedValue = api.getCurrent();
				if (savedValue !== null) {
					await api.setCurrent(null);
				}
				return;
			}
			// capture ended
			if (!sessionActive) return; // stray false — ignore
			const toRestore = savedValue;
			sessionActive = false;
			savedValue = null;
			if (!sawChangeThisSession && toRestore !== null) {
				await api.setCurrent(toRestore);
			}
		},
		notifyChange(): void {
			sawChangeThisSession = true;
		},
	};
}

interface ShortcutEntry {
	action?: ActionName;
	keys: string;
	description: string;
}

interface ShortcutSection {
	title: string;
	shortcuts: ShortcutEntry[];
}

export function getShortcutSections(): ShortcutSection[] {
	const mod = getModifierSymbol();
	const editKey = keyFor("edit-command");
	return [
		{
			title: t("helpPanel.terminal", "Terminal"),
			shortcuts: [
				{
					action: "new-terminal",
					keys: keyFor("new-terminal"),
					description: t("helpPanel.newTerminalTab", "New terminal tab"),
				},
				{
					action: "close-terminal",
					keys: keyFor("close-terminal"),
					description: t("helpPanel.closeTerminalTab", "Close terminal tab"),
				},
				{
					action: "run-command",
					keys: keyFor("run-command"),
					description: editKey
						? t("helpPanel.runSavedCommand", `Run saved command (${editKey} to edit)`)
						: t("helpPanel.runSavedCommandNoEdit", "Run saved command"),
				},
				{ action: "edit-command", keys: keyFor("edit-command"), description: "Edit saved command" },
				{ action: "reload-tab", keys: keyFor("reload-tab"), description: "Reload active tab" },
				{
					action: "reopen-closed-tab",
					keys: keyFor("reopen-closed-tab"),
					description: t("helpPanel.reopenClosedTab", "Reopen closed tab"),
				},
				{
					keys: keyFor("switch-tab-1", `${mod}1-9`),
					description: t("helpPanel.switchToTab", "Switch to tab by number"),
				},
				{ keys: isMacOS() ? "⌃⇧Tab" : "Ctrl+Shift+Tab", description: t("helpPanel.previousTab", "Previous tab") },
				{ keys: isMacOS() ? "⌃Tab" : "Ctrl+Tab", description: t("helpPanel.nextTab", "Next tab") },
				{
					action: "clear-terminal",
					keys: keyFor("clear-terminal"),
					description: t("helpPanel.clearTerminal", "Clear terminal"),
				},
				{
					action: "find-in-terminal",
					keys: keyFor("find-in-terminal"),
					description: t("helpPanel.findInContent", "Find in content"),
				},
				{ keys: `${mod}G`, description: t("helpPanel.findNext", "Find next match") },
				{ keys: `${isMacOS() ? "⌘⇧G" : "Shift+F3"}`, description: t("helpPanel.findPrevious", "Find previous match") },
				{ keys: `${mod}C`, description: t("helpPanel.copySelection", "Copy selection") },
				{ keys: `${mod}V`, description: t("helpPanel.pasteToTerminal", "Paste to terminal") },
				{ action: "scroll-to-top", keys: keyFor("scroll-to-top"), description: "Scroll to top" },
				{ action: "scroll-to-bottom", keys: keyFor("scroll-to-bottom"), description: "Scroll to bottom" },
				{ action: "scroll-page-up", keys: keyFor("scroll-page-up"), description: "Scroll page up" },
				{ action: "scroll-page-down", keys: keyFor("scroll-page-down"), description: "Scroll page down" },
				{ action: "zoom-pane", keys: keyFor("zoom-pane"), description: "Toggle zoom pane" },
				{
					action: "refresh-terminal",
					keys: keyFor("refresh-terminal"),
					description: "Refresh terminal (fix glyphs)",
				},
				{ action: "block-prev", keys: keyFor("block-prev"), description: "Previous command block" },
				{ action: "block-next", keys: keyFor("block-next"), description: "Next command block" },
				{ action: "block-fold-toggle", keys: keyFor("block-fold-toggle"), description: "Toggle block fold" },
				{ action: "block-search-toggle", keys: keyFor("block-search-toggle"), description: "Search in block" },
				{ action: "answers-only", keys: keyFor("answers-only"), description: "Toggle answers-only view" },
			],
		},
		{
			title: t("helpPanel.zoom", "Zoom"),
			shortcuts: [
				{ action: "zoom-in", keys: keyFor("zoom-in"), description: t("helpPanel.zoomIn", "Zoom in") },
				{ action: "zoom-out", keys: keyFor("zoom-out"), description: t("helpPanel.zoomOut", "Zoom out") },
				{ action: "zoom-reset", keys: keyFor("zoom-reset"), description: t("helpPanel.resetZoom", "Reset zoom") },
				{
					action: "zoom-in-all",
					keys: keyFor("zoom-in-all"),
					description: t("helpPanel.zoomInAll", "Zoom in all tabs"),
				},
				{
					action: "zoom-out-all",
					keys: keyFor("zoom-out-all"),
					description: t("helpPanel.zoomOutAll", "Zoom out all tabs"),
				},
				{
					action: "zoom-reset-all",
					keys: keyFor("zoom-reset-all"),
					description: t("helpPanel.resetZoomAll", "Reset zoom all tabs"),
				},
			],
		},
		{
			title: t("helpPanel.panels", "Panels"),
			shortcuts: [
				{
					action: "toggle-markdown",
					keys: keyFor("toggle-markdown"),
					description: t("helpPanel.toggleMarkdownPanel", "Toggle markdown panel"),
				},
				{
					action: "toggle-file-browser",
					keys: keyFor("toggle-file-browser"),
					description: t("helpPanel.toggleFileBrowser", "Toggle file browser"),
				},
				{
					action: "toggle-settings",
					keys: keyFor("toggle-settings"),
					description: t("helpPanel.openSettings", "Open settings"),
				},
				{
					action: "toggle-task-queue",
					keys: keyFor("toggle-task-queue"),
					description: t("helpPanel.toggleTaskQueue", "Toggle task queue"),
				},
				{ action: "toggle-error-log", keys: keyFor("toggle-error-log"), description: "Toggle error log" },
				...(settingsStore.isAiChatEnabled()
					? [{ action: "toggle-ai-chat" as const, keys: keyFor("toggle-ai-chat"), description: "Toggle AI Chat" }]
					: []),
				{ action: "toggle-mcp-popup", keys: keyFor("toggle-mcp-popup"), description: "Toggle MCP popup" },
				{ action: "worktree-manager", keys: keyFor("worktree-manager"), description: "Worktree manager" },
				{ action: "clear-scrollback", keys: keyFor("clear-scrollback"), description: "Clear scrollback" },
				{
					action: "toggle-notes",
					keys: keyFor("toggle-notes"),
					description: t("helpPanel.toggleIdeasPanel", "Toggle ideas panel"),
				},
				{
					action: "toggle-help",
					keys: keyFor("toggle-help"),
					description: t("helpPanel.toggleHelpPanel", "Toggle help panel"),
				},
				{
					action: "command-palette",
					keys: keyFor("command-palette"),
					description: t("helpPanel.commandPalette", "Command palette"),
				},
				{ action: "progress", keys: keyFor("progress"), description: "Open Terminal Progress" },
				{
					action: "activity-dashboard",
					keys: keyFor("activity-dashboard"),
					description: t("helpPanel.activityDashboard", "Activity dashboard"),
				},
				{ action: "prompt-library", keys: keyFor("prompt-library"), description: "Prompt library" },
				{
					action: "toggle-global-workspace",
					keys: keyFor("toggle-global-workspace"),
					description: "Toggle global workspace",
				},
				{
					action: "toggle-focus-mode",
					keys: keyFor("toggle-focus-mode"),
					description: "Focus mode (hide sidebar & panels)",
				},
				{ action: "command-overview", keys: keyFor("command-overview"), description: "Command overview" },
				{ action: "open-tasks", keys: keyFor("open-tasks"), description: "Open Tasks" },
				{ action: "open-browser", keys: keyFor("open-browser"), description: "Open Browser tab" },
				{ action: "toggle-outline", keys: keyFor("toggle-outline"), description: "Toggle outline panel" },
				{
					action: "ask-side-question",
					keys: keyFor("ask-side-question"),
					description: "Ask the agent a side question",
				},
				{ action: "toggle-compose-panel", keys: keyFor("toggle-compose-panel"), description: "Toggle compose panel" },
				{ action: "toggle-tunnels", keys: keyFor("toggle-tunnels"), description: "SSH Tunnels" },
				{
					action: "toggle-hands-free",
					keys: keyFor("toggle-hands-free"),
					description: "Start/stop hands-free conversation",
				},
				{
					action: "open-secondary-window",
					keys: keyFor("open-secondary-window"),
					description: "Open secondary window",
				},
			],
		},
		{
			title: t("helpPanel.git", "Git"),
			shortcuts: [
				{ action: "toggle-git-ops", keys: keyFor("toggle-git-ops"), description: t("helpPanel.gitPanel", "Git Panel") },
				{ action: "toggle-branches-tab", keys: keyFor("toggle-branches-tab"), description: "Branches" },
				{ action: "quick-branch-switch", keys: keyFor("quick-branch-switch"), description: "Quick branch switch" },
				{ action: "toggle-diff-scroll", keys: keyFor("toggle-diff-scroll"), description: "Diff scroll view" },
			],
		},
		{
			title: t("helpPanel.splitPanes", "Split Panes"),
			shortcuts: [
				{
					action: "split-vertical",
					keys: keyFor("split-vertical"),
					description: t("helpPanel.splitVertically", "Split vertically (side by side)"),
				},
				{
					action: "split-horizontal",
					keys: keyFor("split-horizontal"),
					description: t("helpPanel.splitHorizontally", "Split horizontally (stacked)"),
				},
				{
					keys: "\u2325\u2190/\u2192",
					description: t("helpPanel.navigatePanesVertical", "Navigate panes (vertical split)"),
				},
				{
					keys: "\u2325\u2191/\u2193",
					description: t("helpPanel.navigatePanesHorizontal", "Navigate panes (horizontal split)"),
				},
				{
					action: "close-terminal",
					keys: keyFor("close-terminal"),
					description: t("helpPanel.closeActivePane", "Close active pane (or tab if single)"),
				},
			],
		},
		{
			title: t("helpPanel.sidebarNavigation", "Sidebar & Navigation"),
			shortcuts: [
				{
					action: "focus-last-terminal",
					keys: keyFor("focus-last-terminal"),
					description: "Return to last terminal",
				},
				{
					action: "history-back",
					keys: keyFor("history-back"),
					description: "Back in terminal history",
				},
				{
					action: "history-forward",
					keys: keyFor("history-forward"),
					description: "Forward in terminal history",
				},
				{
					action: "jump-waiting-terminal",
					keys: keyFor("jump-waiting-terminal"),
					description: "Jump to waiting terminal",
				},
				{ action: "process-manager", keys: keyFor("process-manager"), description: "Process Manager" },
				{
					action: "detach-activity-dashboard",
					keys: keyFor("detach-activity-dashboard"),
					description: "Open Activity Dashboard in separate window",
				},
				{
					action: "toggle-sidebar",
					keys: keyFor("toggle-sidebar"),
					description: t("helpPanel.toggleSidebar", "Toggle sidebar"),
				},
				{
					keys: keyFor("switch-branch-1", `${mod}^1-9`),
					description: t("helpPanel.quickSwitchBranch", "Quick switch to branch"),
				},
				{ keys: `Hold ${mod}^`, description: t("helpPanel.showQuickSwitcher", "Show quick switcher") },
				{
					keys: t("helpPanel.dragRepo", "Drag repo"),
					description: t("helpPanel.reorderRepos", "Reorder repos or move between groups"),
				},
				{ keys: t("helpPanel.dragGroup", "Drag group"), description: t("helpPanel.reorderGroups", "Reorder groups") },
				{
					keys: t("helpPanel.rightClickGroup", "Right-click group"),
					description: t("helpPanel.renameColorDelete", "Rename, change color, delete"),
				},
			],
		},
		{
			title: t("helpPanel.fileBrowserEditor", "File Browser & Editor"),
			shortcuts: [
				{
					action: "toggle-file-browser",
					keys: keyFor("toggle-file-browser"),
					description: t("helpPanel.toggleFileBrowser", "Toggle file browser"),
				},
				{
					action: "toggle-file-browser-content-search",
					keys: keyFor("toggle-file-browser-content-search"),
					description: "Search file contents",
				},
				{ action: "open-file", keys: keyFor("open-file"), description: "Open file…" },
				{ action: "new-file", keys: keyFor("new-file"), description: "New file…" },
				{ action: "open-folder", keys: keyFor("open-folder"), description: "Open folder…" },
				{ action: "open-path", keys: keyFor("open-path"), description: "Open path…" },
				{ keys: "\u2191/\u2193", description: t("helpPanel.navigateFileList", "Navigate file list (when focused)") },
				{ keys: "Enter", description: t("helpPanel.openFile", "Open file or enter directory") },
				{ keys: "Backspace", description: t("helpPanel.goToParent", "Go to parent directory") },
				{ keys: `${mod}S`, description: t("helpPanel.saveFile", "Save file (when editor focused)") },
			],
		},
		{
			title: t("helpPanel.voiceDictation", "Voice Dictation"),
			shortcuts: [
				{
					keys: "Hold F5",
					description: t("helpPanel.pushToTalk", "Push-to-talk, works globally (configurable in Settings)"),
				},
				{
					keys: t("helpPanel.holdMicBtn", "Hold Mic btn"),
					description: t("helpPanel.statusBarMic", "StatusBar mic button (hold to record)"),
				},
			],
		},
		{
			title: t("helpPanel.generators", "Generators"),
			shortcuts: [{ action: "open-generators", keys: keyFor("open-generators"), description: "Open generators" }],
		},
		{
			title: t("helpPanel.remote", "Remote"),
			shortcuts: [
				{ action: "show-remote-qr", keys: keyFor("show-remote-qr"), description: "QR for Remote Mobile Connection" },
			],
		},
	];
}

/** Reset icon (counter-clockwise arrow) */
const ResetIcon = () => (
	<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor">
		<path d="M8 3a5 5 0 1 0 4.546 2.914.5.5 0 1 1 .908-.418A6 6 0 1 1 8 2v1z" />
		<path d="M8 4.466V.534a.25.25 0 0 1 .41-.192l2.36 1.966a.25.25 0 0 1 0 .384L8.41 4.658A.25.25 0 0 1 8 4.466z" />
	</svg>
);

export const KeyboardShortcutsTab: Component = () => {
	const [filter, setFilter] = createSignal("");
	// editingAction holds either a static ActionName or a plugin-namespaced
	// dynamic action (`plugin:<id>:<cmd>`), so it's typed as string.
	const [editingAction, setEditingAction] = createSignal<string | null>(null);
	const [conflict, setConflict] = createSignal<{ action: string; combo: string } | null>(null);
	let inputRef: HTMLInputElement | undefined;

	const filteredSections = createMemo(() => {
		// Read version for reactivity
		keybindingsStore.version;
		const q = filter().toLowerCase();
		if (!q) return getShortcutSections();

		return getShortcutSections()
			.map((section) => ({
				...section,
				shortcuts: section.shortcuts.filter(
					(sc) => sc.keys.toLowerCase().includes(q) || sc.description.toLowerCase().includes(q),
				),
			}))
			.filter((section) => section.shortcuts.length > 0);
	});

	/** Dynamic plugin-registered commands, rendered in a dedicated section */
	const pluginCommandRows = createMemo(() => {
		// Read version for reactivity
		keybindingsStore.version;
		return keybindingsStore.getDynamicActions().map((dyn) => {
			const combo = keybindingsStore.getKeyForAction(dyn.action);
			return {
				action: dyn.action,
				label: dyn.label,
				pluginId: dyn.pluginId,
				keys: combo ? comboToDisplay(combo) : "",
			};
		});
	});

	function startEditing(action: string) {
		setConflict(null);
		setEditingAction(action);
	}

	function cancelEditing() {
		setEditingAction(null);
		setConflict(null);
	}

	/**
	 * Apply a recorded combo to the action being edited.
	 *
	 * Shared by the DOM keydown path and the native path (`useNativeKeyCombo`), so that
	 * F13-F20 — which macOS never delivers to the WebView — go through the exact same
	 * conflict check and persistence as every other key.
	 */
	async function applyCapturedCombo(combo: string) {
		const action = editingAction();
		if (!action) return;

		const normalized = normalizeCombo(combo);
		const existingAction = keybindingsStore.getActionForCombo(normalized);
		if (existingAction && canonicalActionId(existingAction) !== canonicalActionId(action)) {
			setConflict({ action: existingAction, combo });
			return;
		}

		await keybindingsStore.setOverride(action, combo);
		cancelEditing();
	}

	useNativeKeyCombo(
		() => editingAction() !== null,
		(combo) => {
			void applyCapturedCombo(combo);
		},
	);

	async function handleKeyDown(e: KeyboardEvent) {
		const action = editingAction();
		if (!action) return;

		e.preventDefault();
		e.stopPropagation();

		// Escape cancels
		if (e.key === "Escape") {
			cancelEditing();
			return;
		}

		const combo = keyEventToCombo(e);
		if (!combo) return; // modifier-only

		await applyCapturedCombo(combo);
	}

	/**
	 * Canonicalise an action id before comparing against another. Action ids
	 * flow in from different producers (static ACTION_NAMES, plugin registry,
	 * persisted user overrides) and a case-sensitive === miss would let a
	 * near-duplicate slip past the conflict guard (story 1279-ff10).
	 */
	function canonicalActionId(id: string): string {
		return id.trim().toLowerCase();
	}

	async function confirmConflictReplace() {
		const action = editingAction();
		const conf = conflict();
		if (!action || !conf) return;

		// Explicit unbind of the displaced action — don't rely on rebuildMaps'
		// first-writer-wins to hide the old binding (story 1279-ff10).
		await keybindingsStore.unbind(conf.action);
		await keybindingsStore.setOverride(action, conf.combo);
		cancelEditing();
	}

	// --- Global Hotkey helpers ---
	const [globalHotkeyError, setGlobalHotkeyError] = createSignal<string | null>(null);

	/** Convert DOM-style combo (Cmd+X, Ctrl+X) to Tauri Shortcut::from_str format.
	 *  Keeps Cmd and Ctrl distinct — no CommandOrControl merging. */
	function comboToTauri(combo: string): string {
		return combo.replace(/\bCmd\b/g, "Super").replace(/\bCtrl\b/g, "Control");
	}

	/** Convert Tauri format back to display format */
	function tauriToDisplay(combo: string): string {
		return combo.replace(/\bSuper\b/g, "Cmd").replace(/\bControl\b/g, "Ctrl");
	}

	async function handleGlobalHotkeyChange(combo: string) {
		setGlobalHotkeyError(null);
		// Tell the capture guard a new value was accepted so the subsequent
		// onCapturingChange(false) doesn't restore the pre-capture value.
		globalHotkeyGuard.notifyChange();
		try {
			const validated = validateGlobalHotkeyCombo(combo);
			await settingsStore.setGlobalHotkey(comboToTauri(validated));
		} catch (err) {
			const msg = err instanceof Error ? err.message : String(err);
			setGlobalHotkeyError(msg);
			appLogger.error("config", "Failed to register", err);
		}
	}

	async function clearGlobalHotkey() {
		setGlobalHotkeyError(null);
		try {
			await settingsStore.setGlobalHotkey(null);
		} catch (err) {
			appLogger.error("config", "Failed to clear", err);
		}
	}

	/**
	 * Guard that temporarily unregisters the global hotkey on capture start and
	 * restores it if the user cancels (Escape, blur) without setting a new one.
	 * See createGlobalHotkeyCaptureGuard above for the rationale (story 1280-6717).
	 */
	const globalHotkeyGuard = createGlobalHotkeyCaptureGuard({
		getCurrent: () => settingsStore.state.globalHotkey,
		setCurrent: (value) => settingsStore.setGlobalHotkey(value),
	});

	async function handleGlobalCapturingChange(capturing: boolean) {
		try {
			await globalHotkeyGuard.onCapturingChange(capturing);
		} catch (err) {
			appLogger.warn("config", "Failed to update global hotkey during capture transition", err);
		}
	}

	return (
		<div class={`${s.section} ${w.page}`}>
			<SettingPageHeader
				title={t("settings.keyboardShortcuts", "Keyboard Shortcuts")}
				description="Find actions and customize their keyboard bindings."
				scope="This client"
				breadcrumb="Workspace / Keyboard Shortcuts"
			/>

			<SectionCard title="Prompt composers">
				<p>
					Enter or Ctrl+Enter sends. Shift+Enter adds a newline. Cmd+S or Ctrl+S parks, restores or swaps the draft
					without sending.
				</p>
				<p>
					These keys apply in Compose, AI Chat and the mobile terminal composer. Terminal keys and ordinary text fields
					keep their own behavior.
				</p>
			</SectionCard>

			<Show when={isTauri()}>
				<SectionCard title="Global Hotkey">
					<SettingRow
						label={t("settings.globalHotkey", "Global Hotkey (Toggle Window)")}
						hint={t(
							"settings.globalHotkeyHint",
							"Set an OS-level shortcut to show/hide TUICommander from any application.",
						)}
						error={globalHotkeyError() ?? undefined}
					>
						{() => (
							<>
								<div
									role="group"
									aria-label="Global Hotkey (Toggle Window)"
									style={{ display: "flex", "align-items": "center", gap: "8px" }}
								>
									<KeyComboCapture
										settingId="app.global_hotkey"
										value={settingsStore.state.globalHotkey ? tauriToDisplay(settingsStore.state.globalHotkey) : ""}
										onChange={handleGlobalHotkeyChange}
										placeholder={t("settings.globalHotkeyPlaceholder", "Click to set hotkey")}
										onCapturingChange={handleGlobalCapturingChange}
									/>
									<Show when={settingsStore.state.globalHotkey}>
										<Button
											data-setting-id="keybindings.bindings.{action}.key"
											class={w.secondaryButton}
											onClick={clearGlobalHotkey}
										>
											{t("settings.clear", "Clear")}
										</Button>
									</Show>
								</div>
							</>
						)}
					</SettingRow>
				</SectionCard>
			</Show>

			<SectionCard title="Shortcut groups">
				<div class={w.shortcutSearch}>
					<Input
						data-non-setting="Filter keyboard shortcut rows"
						ref={inputRef}
						type="text"
						placeholder={t("helpPanel.searchPlaceholder", "Search shortcuts...")}
						value={filter()}
						onInput={(e) => setFilter(e.currentTarget.value)}
					/>
				</div>
				<For each={filteredSections()}>
					{(section) => (
						<div class={w.shortcutCategory}>
							<label>{section.title}</label>
							<table class={w.shortcuts}>
								<For each={section.shortcuts}>
									{(shortcut) => (
										<tr style={{ cursor: "default" }}>
											<td style={{ padding: "4px 8px", "font-size": "var(--font-base)", color: "var(--fg-primary)" }}>
												{shortcut.description}
											</td>
											<td style={{ width: "140px", padding: "4px 8px", "vertical-align": "middle" }}>
												<Show
													when={editingAction() === shortcut.action}
													fallback={
														<div class={w.binding}>
															<kbd
																style={{
																	display: "inline-block",
																	padding: "2px 8px",
																	background:
																		shortcut.action && keybindingsStore.isOverridden(shortcut.action)
																			? "var(--accent-subtle, rgba(100, 149, 237, 0.15))"
																			: "var(--bg-tertiary)",
																	border: "1px solid var(--border)",
																	"border-radius": "var(--radius-md)",
																	"font-family": "var(--font-mono)",
																	"font-size": "var(--font-sm)",
																	color:
																		shortcut.action && keybindingsStore.isOverridden(shortcut.action)
																			? "var(--accent)"
																			: "var(--fg-secondary)",
																}}
															>
																{shortcut.keys || "Not set"}
															</kbd>
															<Show when={shortcut.action}>
																<Button
																	data-setting-id="keybindings.bindings.{action}.key"
																	onClick={() => startEditing(shortcut.action!)}
																	title="Edit shortcut"
																>
																	Rebind
																</Button>
																<Show when={keybindingsStore.isOverridden(shortcut.action!)}>
																	<button
																		data-setting-id="keybindings.bindings.{action}.key"
																		onClick={() => keybindingsStore.resetAction(shortcut.action!)}
																		title="Reset to default"
																		style={{
																			background: "none",
																			border: "none",
																			cursor: "pointer",
																			color: "var(--fg-muted)",
																			padding: "2px",
																			"border-radius": "var(--radius-sm)",
																			display: "flex",
																			"align-items": "center",
																			opacity: "0.5",
																			transition: "opacity 0.15s",
																		}}
																		onMouseEnter={(e) => {
																			e.currentTarget.style.opacity = "1";
																		}}
																		onMouseLeave={(e) => {
																			e.currentTarget.style.opacity = "0.5";
																		}}
																	>
																		<ResetIcon /> Reset
																	</button>
																</Show>
															</Show>
															<Show when={!shortcut.action}>
																<span class={w.rebindSlot} aria-hidden="true" />
															</Show>
														</div>
													}
												>
													<RecordingIndicator
														conflict={conflict()}
														onKeyDown={handleKeyDown}
														onCancel={cancelEditing}
														onConfirmReplace={confirmConflictReplace}
													/>
												</Show>
											</td>
										</tr>
									)}
								</For>
							</table>
						</div>
					)}
				</For>
			</SectionCard>
			<Show when={pluginCommandRows().length > 0}>
				<div class={w.shortcutCategory}>
					<label>{t("helpPanel.pluginCommands", "Plugin Commands")}</label>
					<ContextualHelp label={t("helpPanel.pluginCommands", "Plugin Commands")} />
					<table class={w.shortcuts}>
						<For each={pluginCommandRows()}>
							{(cmd) => (
								<tr style={{ cursor: "default" }}>
									<td style={{ padding: "4px 8px", "font-size": "var(--font-base)", color: "var(--fg-secondary)" }}>
										<span style={{ color: "var(--fg-muted)", "font-size": "var(--font-sm)", "margin-right": "6px" }}>
											[{cmd.pluginId}]
										</span>
										{cmd.label}
									</td>
									<td style={{ width: "140px", padding: "4px 8px", "vertical-align": "middle" }}>
										<Show
											when={editingAction() === cmd.action}
											fallback={
												<div class={w.binding}>
													<kbd
														style={{
															display: "inline-block",
															padding: "2px 8px",
															background: keybindingsStore.isOverridden(cmd.action)
																? "var(--accent-subtle, rgba(100, 149, 237, 0.15))"
																: "var(--bg-tertiary)",
															border: "1px solid var(--border)",
															"border-radius": "var(--radius-md)",
															"font-family": "var(--font-mono)",
															"font-size": "var(--font-sm)",
															color: keybindingsStore.isOverridden(cmd.action)
																? "var(--accent)"
																: "var(--fg-secondary)",
														}}
													>
														{cmd.keys || t("helpPanel.unbound", "unbound")}
													</kbd>
													<button
														data-setting-id="keybindings.bindings.{action}.key"
														onClick={() => startEditing(cmd.action)}
														title="Edit shortcut"
														style={{
															background: "none",
															border: "none",
															cursor: "pointer",
															color: "var(--fg-muted)",
															padding: "2px",
															"border-radius": "var(--radius-sm)",
															display: "flex",
															"align-items": "center",
															opacity: "0.5",
														}}
													>
														Rebind
													</button>
													<Show when={keybindingsStore.isOverridden(cmd.action)}>
														<button
															data-setting-id="keybindings.bindings.{action}.key"
															onClick={() => keybindingsStore.resetAction(cmd.action)}
															title="Reset to default"
															style={{
																background: "none",
																border: "none",
																cursor: "pointer",
																color: "var(--fg-muted)",
																padding: "2px",
																"border-radius": "var(--radius-sm)",
																display: "flex",
																"align-items": "center",
																opacity: "0.5",
															}}
														>
															<ResetIcon /> Reset
														</button>
													</Show>
												</div>
											}
										>
											<RecordingIndicator
												conflict={conflict()}
												onKeyDown={handleKeyDown}
												onCancel={cancelEditing}
												onConfirmReplace={confirmConflictReplace}
											/>
										</Show>
									</td>
								</tr>
							)}
						</For>
					</table>
				</div>
			</Show>

			<Show when={filteredSections().length === 0}>
				<p class={s.hint} style={{ "text-align": "center", padding: "20px 0" }}>
					{t("helpPanel.noResults", "No shortcuts match your search")}
				</p>
			</Show>

			<div style={{ "margin-top": "16px", "text-align": "right" }}>
				<button
					data-setting-id="keybindings.bindings.{action}.key"
					class={s.hint}
					onClick={() => keybindingsStore.resetAll()}
					style={{
						background: "none",
						border: "1px solid var(--border)",
						"border-radius": "var(--radius-md)",
						padding: "4px 12px",
						color: "var(--fg-secondary)",
						cursor: "pointer",
						"font-size": "var(--font-sm)",
					}}
				>
					{t("helpPanel.resetAllDefaults", "Reset all to defaults")}
				</button>
			</div>
		</div>
	);
};

/** Inline recording indicator shown when editing a shortcut */
const RecordingIndicator: Component<{
	conflict: { action: string; combo: string } | null;
	onKeyDown: (e: KeyboardEvent) => void;
	onCancel: () => void;
	onConfirmReplace: () => void;
}> = (props) => {
	// Auto-focus and attach keydown listener.
	//
	// A11y limitation: onBlur on the capture div cancels the session, and the
	// Replace button below uses onMouseDown (not onClick) so the mouse path
	// works without blurring. That means keyboard users cannot Tab→Space to
	// Replace — the Tab fires onBlur first. Fixing this requires either a
	// containing element that owns focus or a conflict-confirm modal; both are
	// larger refactors. Captured here as tech debt.
	// DEFERRED (2026-10-25) — Chromium geometry fixture observes an unfocused recorder after
	// Rebind activation; investigate capture focus separately from the audited button sizing.
	const handleMount = (el: HTMLDivElement) => {
		el.focus();
	};

	return (
		<div style={{ display: "flex", "flex-direction": "column", gap: "4px" }}>
			<div
				ref={handleMount}
				tabIndex={0}
				onKeyDown={props.onKeyDown}
				onBlur={props.onCancel}
				style={{
					display: "inline-flex",
					"align-items": "center",
					padding: "2px 8px",
					background: "var(--bg-tertiary)",
					border: "2px solid var(--accent)",
					"border-radius": "var(--radius-md)",
					"font-family": "var(--font-mono)",
					"font-size": "var(--font-sm)",
					color: "var(--accent)",
					animation: "pulse-opacity 1.5s ease-in-out infinite",
					outline: "none",
					"min-width": "80px",
					"white-space": "nowrap",
				}}
			>
				{props.conflict ? comboToDisplay(props.conflict.combo) : t("helpPanel.pressKey", "Press a key...")}
			</div>
			<Show when={props.conflict}>
				<div
					style={{
						"font-size": "var(--font-xs)",
						color: "var(--warning)",
						display: "flex",
						"align-items": "center",
						gap: "4px",
					}}
				>
					<span>Already used by "{props.conflict!.action}"</span>
					<button
						data-setting-id="keybindings.bindings.{action}.key"
						onMouseDown={(e) => {
							e.preventDefault();
							props.onConfirmReplace();
						}}
						style={{
							background: "none",
							border: "1px solid var(--warning)",
							"border-radius": "var(--radius-sm)",
							padding: "0 4px",
							color: "var(--warning)",
							cursor: "pointer",
							"font-size": "var(--font-xs)",
						}}
					>
						Replace
					</button>
				</div>
			</Show>
		</div>
	);
};
