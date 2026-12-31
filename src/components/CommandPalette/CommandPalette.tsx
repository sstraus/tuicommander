import { type Component, createEffect, createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import type { ActionEntry } from "../../actions/actionRegistry";
import { appLogger } from "../../stores/appLogger";
import { commandPaletteStore } from "../../stores/commandPalette";
import { mdTabsStore } from "../../stores/mdTabs";
import { registerModal } from "../../stores/modalStack";
import { paneLayoutStore } from "../../stores/paneLayout";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import type { TerminalMatch } from "../../types";
import type { ContentMatch, DirEntry } from "../../types/fs";
import { buildIndex } from "../../utils/bm25";
import { contentSearchEmptyMessage } from "../../utils/contentSearch";
import { isImeComposing } from "../../utils/enterKey";
import { openFileAction } from "../../utils/filePreview";
import { pathBasename } from "../../utils/pathUtils";
import { addressOf } from "../BrowserTab/url";
import { FileIcon } from "../FileBrowserPanel/FileIcon";
import shared from "../shared/dialog.module.css";
import { Input } from "../ui/Input";
import s from "./CommandPalette.module.css";

export interface CommandPaletteProps {
	actions: ActionEntry[];
	/** Browser clients expose only actions whose implementation is available over HTTP or in the web UI. */
	browserMode?: boolean;
	/** Entries for a pasted work-item URL (see `urlPaste.ts`), listed above the commands. */
	urlActions?: (text: string, signal: AbortSignal) => Promise<ActionEntry[]>;
}

/**
 * Browser action availability is opt-in. New desktop/native actions stay hidden
 * until their HTTP or browser implementation has been verified explicitly.
 */
const BROWSER_ACTION_IDS = new Set([
	"start-design-mode-edge",
	"start-design-mode-chrome",
	"stop-design-mode",
	"new-terminal",
	"close-terminal",
	"reopen-closed-tab",
	"clear-terminal",
	"refresh-terminal",
	"find-in-terminal",
	"run-command",
	"edit-command",
	"prev-tab",
	"next-tab",
	"focus-last-terminal",
	"history-back",
	"history-forward",
	"jump-waiting-terminal",
	"zoom-in",
	"zoom-out",
	"zoom-reset",
	"zoom-in-all",
	"zoom-out-all",
	"zoom-reset-all",
	"toggle-markdown",
	"toggle-settings",
	"toggle-task-queue",
	"toggle-notes",
	"toggle-help",
	"toggle-file-browser",
	"toggle-outline",
	"toggle-file-browser-content-search",
	"toggle-diff-scroll",
	"toggle-git-ops",
	"toggle-branches-tab",
	"toggle-global-workspace",
	"split-vertical",
	"split-horizontal",
	"toggle-sidebar",
	"activity-dashboard",
	"worktree-manager",
	"quick-branch-switch",
	"toggle-error-log",
	"toggle-ai-chat",
	"clear-scrollback",
	"scroll-to-top",
	"scroll-to-bottom",
	"scroll-page-up",
	"scroll-page-down",
	"zoom-pane",
	"toggle-focus-mode",
	"prompt-library",
	"open-path",
	"command-overview",
	"toggle-tunnels",
	"process-manager",
	"open-generators",
	"block-prev",
	"block-next",
	"block-fold-toggle",
	"block-search-toggle",
	"answers-only",
	"toggle-compose-panel",
	"toggle-hands-free",
	"progress",
	"automations",
	"bots",
	"architect",
	"plans-stories",
	"workflows",
	"reset-panel-sizes",
	"search-terminals",
	"search-files",
	"search-file-contents",
]);

const BROWSER_ACTION_PREFIXES = [
	"open-bot:",
	"hand-to:",
	"switch-repo:",
	"unpark-repo:",
	"park-group:",
	"unpark-group:",
	"move-to-worktree:",
	"smart:",
	"plugin-action:",
];

export function isBrowserCommandPaletteAction(action: ActionEntry): boolean {
	return BROWSER_ACTION_IDS.has(action.id) || BROWSER_ACTION_PREFIXES.some((prefix) => action.id.startsWith(prefix));
}

/**
 * `ActionEntry.label` is typed `string`, but the list is assembled from data this
 * process does not fully control — a repo record read from disk, or a plugin
 * action registered across the iframe/postMessage boundary — so a corrupt or
 * missing label can still reach here as `undefined`. `baseSort` below calls
 * `.localeCompare` on every label unconditionally; an invalid one used to crash
 * the whole palette (and, via the ErrorBoundary, the app) instead of just that
 * one row (#763-d219). Logged once per offending id so a corrupt source is
 * visible without spamming on every keystroke's re-sort.
 */
const loggedInvalidLabelActionIds = new Set<string>();

function sanitizedActionLabel(action: ActionEntry): string {
	if (typeof action.label === "string" && action.label.length > 0) return action.label;
	if (!loggedInvalidLabelActionIds.has(action.id)) {
		loggedInvalidLabelActionIds.add(action.id);
		appLogger.error("app", "Command palette action has an invalid label; falling back to its id", {
			id: action.id,
			label: action.label,
		});
	}
	return action.id || "(unnamed action)";
}

export const CommandPalette: Component<CommandPaletteProps> = (props) => {
	let modalRoot: HTMLDivElement | undefined;
	const [selectedIndex, setSelectedIndex] = createSignal(0);
	let inputRef: HTMLInputElement | undefined;
	let listRef: HTMLDivElement | undefined;

	const isOpen = () => commandPaletteStore.state.isOpen;
	const mode = () => commandPaletteStore.mode();
	const searchQuery = () => commandPaletteStore.searchQuery();
	const availableActions = createMemo(() => {
		const base = props.browserMode ? props.actions.filter(isBrowserCommandPaletteAction) : props.actions;
		return base.map((action) => {
			const label = sanitizedActionLabel(action);
			return label === action.label ? action : { ...action, label };
		});
	});

	/**
	 * Rebuild the BM25 index whenever the action list changes. The corpus is
	 * small (~100 items) so building per change is cheap and keeps scoring
	 * allocation-free per keystroke.
	 */
	const bm25Index = createMemo(() =>
		buildIndex(availableActions().map((a) => ({ item: a, text: `${a.label} ${a.category} ${a.keywords ?? ""}` }))),
	);

	// A pasted URL is offered to plugin resolvers; their entries lead the list.
	const [urlEntries, setUrlEntries] = createSignal<ActionEntry[]>([]);
	createEffect(() => {
		const query = commandPaletteStore.state.query;
		setUrlEntries([]);
		if (!props.urlActions || mode() !== "command" || !/^\s*https?:\/\//i.test(query)) return;
		const controller = new AbortController();
		onCleanup(() => controller.abort());
		props
			.urlActions(query, controller.signal)
			.then((entries) => {
				if (!controller.signal.aborted) setUrlEntries(entries);
			})
			.catch((err) => appLogger.warn("app", "Pasted URL could not be resolved", err));
	});

	/**
	 * Empty query → recent actions first, then alphabetical.
	 * Non-empty query → BM25 ranked; ties and non-matches fall back to the
	 * recency/alphabetical order so frequently used commands stay reachable.
	 */
	const rankedActions = createMemo(() => {
		if (mode() !== "command") return [];
		const query = commandPaletteStore.state.query;
		const recent = commandPaletteStore.state.recentActions;

		const baseSort = (a: ActionEntry, b: ActionEntry) => {
			const aRecent = recent.indexOf(a.id);
			const bRecent = recent.indexOf(b.id);
			if (aRecent !== -1 && bRecent !== -1) return aRecent - bRecent;
			if (aRecent !== -1) return -1;
			if (bRecent !== -1) return 1;
			return a.label.localeCompare(b.label);
		};

		if (!query.trim()) {
			return availableActions().toSorted(baseSort);
		}

		const ranked = bm25Index().score(query);
		// Stable tiebreaker: equal scores fall back to recency + alphabetical.
		return ranked
			.sort((a, b) => {
				if (b.score !== a.score) return b.score - a.score;
				return baseSort(a.item, b.item);
			})
			.map((r) => r.item);
	});

	// A typed address (with or without scheme) opens a Browser tab. Desktop only:
	// the browser runs on the host, so a browser client has no Browser tab.
	const addressEntry = createMemo((): ActionEntry[] => {
		if (props.browserMode || mode() !== "command") return [];
		const url = addressOf(commandPaletteStore.state.query);
		if (!url) return [];
		return [
			{
				id: `open-address:${url}`,
				label: `Open ${url} in a Browser tab`,
				category: "Browser",
				keybinding: "",
				execute: () => mdTabsStore.addBrowser(url, repositoriesStore.state.activeRepoPath ?? undefined),
			},
		];
	});

	const filteredActions = createMemo(() => [...urlEntries(), ...addressEntry(), ...rankedActions()]);

	/** Item count for the current mode */
	const itemCount = () => {
		switch (mode()) {
			case "filename":
				return commandPaletteStore.state.filenameResults.length;
			case "content":
				return commandPaletteStore.state.contentResults.length;
			case "terminal":
				return commandPaletteStore.state.terminalResults.length;
			default:
				return filteredActions().length;
		}
	};

	// Reset selection when query or result lists change
	createEffect(() => {
		void commandPaletteStore.state.query;
		void commandPaletteStore.state.contentResults.length;
		void commandPaletteStore.state.terminalResults.length;
		setSelectedIndex(0);
	});

	// Focus input when opened
	createEffect(() => {
		if (isOpen()) {
			const frame = requestAnimationFrame(() => inputRef?.focus());
			onCleanup(() => cancelAnimationFrame(frame));
		}
	});

	// Scroll selected item into view
	createEffect(() => {
		const idx = selectedIndex();
		if (!listRef) return;
		const item = listRef.children[idx] as HTMLElement | undefined;
		item?.scrollIntoView({ block: "nearest" });
	});

	const executeAction = (action: ActionEntry) => {
		// One entry per typed address: recording it would fill the recent list with URLs.
		if (!action.id.startsWith("open-address:")) commandPaletteStore.recordUsage(action.id);
		commandPaletteStore.close();
		action.execute();
	};

	/** Open file in the appropriate tab based on extension */
	const openFile = (repoPath: string, filePath: string, line?: number) => {
		openFileAction(filePath, repoPath, undefined, line);
	};

	const openFileEntry = (entry: DirEntry) => {
		const repoPath = repositoriesStore.state.activeRepoPath ?? "";
		commandPaletteStore.close();
		openFile(repoPath, entry.path);
	};

	const openContentMatch = (match: ContentMatch) => {
		// Cross-repo results carry their own repo_path; fall back to the active repo.
		const repoPath = match.repo_path ?? repositoriesStore.state.activeRepoPath ?? "";
		commandPaletteStore.close();
		openFile(repoPath, match.path, match.line_number);
	};

	/** Navigate to a terminal match: switch tab/pane, scroll to line, focus */
	const navigateToTerminalMatch = (match: TerminalMatch) => {
		const { terminalId, lineIndex } = match;
		commandPaletteStore.close();
		terminalsStore.setActive(terminalId);
		// Activate the pane group containing this terminal
		const groupId = paneLayoutStore.getGroupForTab(terminalId);
		if (groupId) paneLayoutStore.setActiveGroup(groupId);
		// Scroll after a tick to ensure terminal is mounted/focused
		requestAnimationFrame(() => {
			const term = terminalsStore.state.terminals[terminalId];
			term?.ref?.scrollToLine(lineIndex);
			term?.ref?.focus();
		});
	};

	// Keyboard navigation
	createEffect(() => {
		if (!isOpen()) return;

		// Escape-to-close is handled centrally (stores/modalStack): registering routes
		// Escape to close AND stops it reaching the terminal underneath. Arrow/Enter
		// navigation is still handled by the local listener below.
		registerModal(
			() => commandPaletteStore.close(),
			() => modalRoot,
		);

		const handleKeydown = (e: KeyboardEvent) => {
			if (isImeComposing(e)) return;
			const count = itemCount();

			switch (e.key) {
				case "ArrowDown":
					e.preventDefault();
					e.stopPropagation();
					setSelectedIndex((i) => Math.min(i + 1, count - 1));
					break;
				case "ArrowUp":
					e.preventDefault();
					e.stopPropagation();
					setSelectedIndex((i) => Math.max(i - 1, 0));
					break;
				case "Enter":
					e.preventDefault();
					e.stopPropagation();
					if (mode() === "filename") {
						const entry = commandPaletteStore.state.filenameResults[selectedIndex()];
						if (entry) openFileEntry(entry);
					} else if (mode() === "content") {
						const match = commandPaletteStore.state.contentResults[selectedIndex()];
						if (match) openContentMatch(match);
					} else if (mode() === "terminal") {
						const match = commandPaletteStore.state.terminalResults[selectedIndex()];
						if (match) navigateToTerminalMatch(match);
					} else {
						const action = filteredActions()[selectedIndex()];
						if (action) executeAction(action);
					}
					break;
			}
		};

		document.addEventListener("keydown", handleKeydown, true);
		onCleanup(() => document.removeEventListener("keydown", handleKeydown, true));
	});

	/** Render a match line with the matched text highlighted */
	const renderMatchLine = (match: {
		line_text?: string;
		lineText?: string;
		match_start?: number;
		matchStart?: number;
		match_end?: number;
		matchEnd?: number;
	}) => {
		const text = match.line_text ?? match.lineText ?? "";
		const start = match.match_start ?? match.matchStart ?? 0;
		const end = match.match_end ?? match.matchEnd ?? 0;
		const before = text.slice(0, start);
		const highlighted = text.slice(start, end);
		const after = text.slice(end);
		return (
			<span class={s.matchLine}>
				{before}
				<mark class={s.matchHighlight}>{highlighted}</mark>
				{after}
			</span>
		);
	};

	const placeholder = () => {
		switch (mode()) {
			case "filename":
				return "Search files by name...";
			case "content":
				return "Search file contents... (min 3 chars)";
			case "terminal":
				return "Search terminal output... (min 3 chars)";
			default:
				return "Type a command...";
		}
	};

	const hasActiveRepo = () => !!repositoriesStore.state.activeRepoPath;
	const allReposContent = () => commandPaletteStore.state.contentAllRepos;
	/** Content search is runnable when scanning all repos, or with an active repo */
	const canSearchContent = () => allReposContent() || hasActiveRepo();

	return (
		<Show when={isOpen()}>
			<div class={shared.overlayTop} onClick={() => commandPaletteStore.close()}>
				<div
					ref={modalRoot}
					id="command-palette"
					class={s.palette}
					role="dialog"
					aria-modal="true"
					aria-label="Command palette"
					onClick={(e) => e.stopPropagation()}
				>
					<div class={s.search}>
						<Input
							ref={inputRef}
							type="text"
							aria-label="Command palette search"
							placeholder={placeholder()}
							value={commandPaletteStore.state.query}
							onInput={(e) => commandPaletteStore.setQuery(e.currentTarget.value)}
						/>
					</div>

					<div class={s.list} ref={listRef}>
						{/* Filename search mode (! prefix) */}
						<Show when={mode() === "filename"}>
							<Show when={!hasActiveRepo()}>
								<div class={s.empty}>No repository selected</div>
							</Show>
							<Show when={hasActiveRepo() && searchQuery().length < 1}>
								<div class={s.empty}>Type a filename to search</div>
							</Show>
							<Show
								when={
									hasActiveRepo() &&
									searchQuery().length >= 1 &&
									commandPaletteStore.state.filenameSearching &&
									commandPaletteStore.state.filenameResults.length === 0
								}
							>
								<div class={s.empty}>Searching...</div>
							</Show>
							<Show
								when={
									hasActiveRepo() &&
									searchQuery().length >= 1 &&
									!commandPaletteStore.state.filenameSearching &&
									commandPaletteStore.state.filenameResults.length === 0
								}
							>
								<div class={s.empty}>No files found</div>
							</Show>
							<For each={commandPaletteStore.state.filenameResults}>
								{(entry, idx) => (
									<div
										class={`${s.item} ${idx() === selectedIndex() ? s.selected : ""}`}
										onClick={() => openFileEntry(entry)}
										onMouseEnter={() => setSelectedIndex(idx())}
									>
										<FileIcon name={entry.name} isDir={entry.is_dir} class={s.entryIcon} />
										<span class={s.itemLabel}>{entry.name}</span>
										<span class={s.contentPath}>{entry.path}</span>
									</div>
								)}
							</For>
						</Show>

						{/* Content search mode (? prefix) */}
						<Show when={mode() === "content"}>
							<label class={s.scopeToggle}>
								<input
									type="checkbox"
									checked={allReposContent()}
									onChange={(e) => commandPaletteStore.setContentAllRepos(e.currentTarget.checked)}
								/>
								Search all repos
							</label>
							<Show when={!canSearchContent()}>
								<div class={s.empty}>No repository selected</div>
							</Show>
							<Show when={canSearchContent() && searchQuery().length < 3}>
								<div class={s.empty}>Type at least 3 characters after ?</div>
							</Show>
							<Show
								when={
									canSearchContent() &&
									searchQuery().length >= 3 &&
									commandPaletteStore.state.contentSearching &&
									commandPaletteStore.state.contentResults.length === 0
								}
							>
								<div class={s.empty}>Searching...</div>
							</Show>
							<Show
								when={
									canSearchContent() &&
									searchQuery().length >= 3 &&
									!commandPaletteStore.state.contentSearching &&
									commandPaletteStore.state.contentResults.length === 0 &&
									!commandPaletteStore.state.contentError
								}
							>
								{/* A cross-repo search can only cover repos whose index is built.
								    Saying "No results" while N repos went unsearched is a lie, and so
								    was the old "still indexing, retry shortly" — most pending repos are
								    queued for nothing. The backend reports which ones are actually
								    building; `contentSearchEmptyMessage` spends that count. */}
								<div class={s.empty}>
									{contentSearchEmptyMessage({
										reposSearched: commandPaletteStore.state.contentReposSearched,
										reposPending: commandPaletteStore.state.contentReposPending,
										reposIndexing: commandPaletteStore.state.contentReposIndexing,
									})}
								</div>
							</Show>
							<Show when={commandPaletteStore.state.contentError}>
								<div class={s.empty}>Error: {commandPaletteStore.state.contentError}</div>
							</Show>
							<For each={commandPaletteStore.state.contentResults}>
								{(match, idx) => (
									<div
										class={`${s.item} ${s.contentItem} ${idx() === selectedIndex() ? s.selected : ""}`}
										onClick={() => openContentMatch(match)}
										onMouseEnter={() => setSelectedIndex(idx())}
									>
										<span class={s.contentPath}>
											{match.path}:{match.line_number}
											<Show when={match.repo_path}>
												<span class={s.repoBadge}>{pathBasename(match.repo_path ?? "")}</span>
											</Show>
										</span>
										{renderMatchLine(match)}
									</div>
								)}
							</For>
						</Show>

						{/* Terminal buffer search mode (~ prefix) */}
						<Show when={mode() === "terminal"}>
							<Show when={Object.keys(terminalsStore.state.terminals).length === 0}>
								<div class={s.empty}>No terminals open</div>
							</Show>
							<Show when={Object.keys(terminalsStore.state.terminals).length > 0 && searchQuery().length < 3}>
								<div class={s.empty}>Type at least 3 characters after ~</div>
							</Show>
							<Show
								when={
									Object.keys(terminalsStore.state.terminals).length > 0 &&
									searchQuery().length >= 3 &&
									commandPaletteStore.state.terminalSearching &&
									commandPaletteStore.state.terminalResults.length === 0
								}
							>
								<div class={s.empty}>Searching...</div>
							</Show>
							<Show
								when={
									Object.keys(terminalsStore.state.terminals).length > 0 &&
									searchQuery().length >= 3 &&
									!commandPaletteStore.state.terminalSearching &&
									commandPaletteStore.state.terminalResults.length === 0
								}
							>
								<div class={s.empty}>No results</div>
							</Show>
							<For each={commandPaletteStore.state.terminalResults}>
								{(match, idx) => (
									<div
										class={`${s.item} ${s.contentItem} ${idx() === selectedIndex() ? s.selected : ""}`}
										onClick={() => navigateToTerminalMatch(match)}
										onMouseEnter={() => setSelectedIndex(idx())}
									>
										<span class={s.contentPath}>
											{match.terminalName} :{match.lineIndex}
										</span>
										{renderMatchLine(match)}
									</div>
								)}
							</For>
						</Show>

						{/* Command mode */}
						<Show when={mode() === "command"}>
							<Show when={filteredActions().length === 0}>
								<div class={s.empty}>No matching commands</div>
							</Show>
							<For each={filteredActions()}>
								{(action, idx) => (
									<div
										class={`${s.item} ${idx() === selectedIndex() ? s.selected : ""}`}
										onClick={() => executeAction(action)}
										onMouseEnter={() => setSelectedIndex(idx())}
									>
										<span class={s.itemLabel}>{action.label}</span>
										<span class={s.category}>{action.category}</span>
										<Show when={action.keybinding}>
											<kbd class={s.keybinding}>{action.keybinding}</kbd>
										</Show>
									</div>
								)}
							</For>
						</Show>
					</div>

					<div class={s.footer}>
						<span class={s.footerHint}>
							<kbd>↑↓</kbd> navigate
						</span>
						<span class={s.footerHint}>
							<kbd>↵</kbd> {mode() === "command" ? "execute" : "open"}
						</span>
						<span class={s.footerHint}>
							<kbd>esc</kbd> close
						</span>
						<span
							class={`${s.footerHint} ${s.footerHintClickable}`}
							onClick={() => {
								commandPaletteStore.setQuery("! ");
								inputRef?.focus();
							}}
						>
							<kbd>!</kbd> files
						</span>
						<span
							class={`${s.footerHint} ${s.footerHintClickable}`}
							onClick={() => {
								commandPaletteStore.setQuery("? ");
								inputRef?.focus();
							}}
						>
							<kbd>?</kbd> content
						</span>
						<span
							class={`${s.footerHint} ${s.footerHintClickable}`}
							onClick={() => {
								commandPaletteStore.setQuery("~ ");
								inputRef?.focus();
							}}
						>
							<kbd>~</kbd> terminals
						</span>
					</div>
				</div>
			</div>
		</Show>
	);
};
