import { type Component, createEffect, createMemo, createSignal, For, on, onCleanup, Show, untrack } from "solid-js";
import { createStore, produce } from "solid-js/store";
import type { ContentSearchOptions } from "../../hooks/useFileBrowser";
import { useFileBrowser } from "../../hooks/useFileBrowser";
import { onFolderDropComplete } from "../../hooks/useFileDrop";
import { initMouseDrag, isHoldPointer } from "../../hooks/useMouseDrag";
import { useSmartPrompts } from "../../hooks/useSmartPrompts";
import { t } from "../../i18n";
import { invoke, listen } from "../../invoke";
import { getModifierSymbol } from "../../platform";
import { appLogger } from "../../stores/appLogger";
import { diffTabsStore } from "../../stores/diffTabs";
import { markInternalDragEnd, markInternalDragStart, startNativeDrag } from "../../stores/dragDrop";
import { editorTabsStore } from "../../stores/editorTabs";
import { mdTabsStore } from "../../stores/mdTabs";
import { repositoriesStore } from "../../stores/repositories";
import { toastsStore } from "../../stores/toasts";
import { uiStore } from "../../stores/ui";
import type { ContentMatch, DirEntry } from "../../types/fs";
import { cx } from "../../utils";
import { onClickKeyDown } from "../../utils/a11y";
import { copyPathToClipboard } from "../../utils/clipboard";
import { openLocalPath } from "../../utils/openUrl";
import { freeCopyName, isAbsolutePath, joinPath, pathStartsWith, replaceBasename } from "../../utils/pathUtils";
import { fileContextSmartMenuItem } from "../../utils/promptContext";
import { ConfirmDialog } from "../ConfirmDialog";
import { ContextMenu, type ContextMenuItem, createContextMenu } from "../ContextMenu";
import { PromptDialog } from "../PromptDialog";
import g from "../shared/git-status.module.css";
import p from "../shared/panel.module.css";
import { Button } from "../ui/Button";
import { Dropdown } from "../ui/Dropdown";
import { Input } from "../ui/Input";
import { PanelResizeHandle } from "../ui/PanelResizeHandle";
import { PanelWindowControls } from "../ui/PanelWindowControls";
import s from "./FileBrowserPanel.module.css";
import { FileIcon } from "./FileIcon";
import { fileTooltip, formatSize, getStatusClass } from "./fileUtils";
import { TreeNode } from "./TreeNode";

type SearchMode = "filename" | "content";
type SortMode = "name" | "date";
type FileClipboard = { entry: Pick<DirEntry, "name" | "path">; mode: "copy" | "cut"; sourceRoot: string };

interface ScrollPosition {
	top: number;
	anchor?: { path: string; offset: number };
}

function readScroll(content: HTMLDivElement): ScrollPosition {
	const top = content.scrollTop;
	const edge = content.getBoundingClientRect().top + content.clientTop;
	const rows = content.querySelectorAll<HTMLElement>("[data-browser-row]");
	let low = 0;
	let high = rows.length;
	while (low < high) {
		const mid = (low + high) >>> 1;
		if (rows[mid].getBoundingClientRect().bottom <= edge) low = mid + 1;
		else high = mid;
	}
	const row = rows[low];
	return {
		top,
		anchor: row ? { path: row.dataset.browserRow!, offset: row.getBoundingClientRect().top - edge } : undefined,
	};
}

export interface FileBrowserView {
	root: string | null;
	subdir: string;
	query: string;
	searchMode: SearchMode;
	sortBy: SortMode;
	options: [boolean, boolean, boolean];
	expanded: Set<string>;
	selectedPath: string | undefined;
	scroll: ScrollPosition;
	clipboard: FileClipboard | null;
	searchNonce: number;
	rootToSubdir: Map<string, string>;
	rootToSearchQuery: Map<string, string>;
}

export interface FileBrowserPanelProps {
	initialView?: FileBrowserView;
	onSaveView?: (view: FileBrowserView) => void;
	onRetainChange?: (retain: boolean) => void;
	visible: boolean;
	repoPath: string | null;
	/** Effective filesystem root (worktree path when on a linked worktree) */
	fsRoot?: string | null;
	onClose: () => void;
	onFileOpen: (repoPath: string, filePath: string, line?: number) => void;
	mode?: "inline" | "detached";
}

/** SVG icons for content search toggle buttons (same as SearchBar) */
const CaseSensitiveIcon = () => (
	<svg viewBox="0 0 16 16" fill="currentColor">
		<path d="M8.854 11.702h-1l-.816-2.159H3.772l-.768 2.16H2L5.09 4h.76l3.004 7.702zm-2.27-3.074L5.452 5.549a1.635 1.635 0 01-.066-.252h-.02a1.674 1.674 0 01-.07.256L4.17 8.628h2.415zM13.995 11.7v-.73c-.37.47-.955.792-1.705.792-1.2 0-2.088-.797-2.088-1.836 0-1.092.855-1.792 2.156-1.867l1.636-.09v-.362c0-.788-.49-1.257-1.328-1.257-.678 0-1.174.31-1.399.778h-.91c.153-.95 1.085-1.635 2.333-1.635 1.39 0 2.227.79 2.227 2.04V11.7h-.922z" />
	</svg>
);

const WholeWordIcon = () => (
	<svg viewBox="0 0 16 16" fill="currentColor">
		<path d="M2 6h1v7H2V6zm5.38 4.534h-.022c-.248.371-.7.596-1.205.596C5.344 11.13 4.7 10.48 4.7 9.6c0-.925.604-1.46 1.703-1.522l1-.052V7.72c0-.547-.336-.87-.918-.87-.514 0-.836.22-1.002.563H4.59c.156-.734.808-1.253 1.866-1.253 1.117 0 1.825.6 1.825 1.548v3.023h-.9v-.197zM5.604 9.6c0 .37.283.64.674.64.548 0 .96-.373.96-.836v-.45l-.864.046c-.57.034-.77.256-.77.6zM10.552 6.26c.467 0 .824.186 1.078.54V4h.904v8.73h-.9v-.65c-.258.456-.66.72-1.158.72C9.546 12.8 8.8 11.88 8.8 10.52c0-1.37.74-2.26 1.752-2.26zm.18.816c-.647 0-1.038.56-1.038 1.44s.39 1.46 1.048 1.46c.647 0 1.043-.57 1.043-1.45s-.396-1.45-1.053-1.45z" />
		<path d="M1 13h14v1H1z" />
	</svg>
);

const RegexIcon = () => (
	<svg viewBox="0 0 16 16" fill="currentColor">
		<path d="M10.012 2h.976v3.113l2.56-1.557.486.885L11.47 6l2.564 1.559-.486.885-2.56-1.557V10h-.976V6.887l-2.56 1.557-.486-.885L9.53 6 6.966 4.441l.486-.885 2.56 1.557V2zM2 10h4v4H2v-4z" />
	</svg>
);

/** Filename mode icon — simple "F" in a doc shape */
const FilenameModeIcon = () => (
	<svg viewBox="0 0 16 16" fill="currentColor">
		<path d="M4 2h5l3 3v9H4V2zm1 1v10h6V6H9V3H5zm1.5 4h3v1h-3V7zm0 2h3v1h-3V9z" />
	</svg>
);

/** Content mode icon — magnifier with lines */
const ContentModeIcon = () => (
	<svg viewBox="0 0 16 16" fill="currentColor">
		<path d="M11.5 7a4.5 4.5 0 1 0-1.77 3.56l3.35 3.36.71-.71-3.36-3.35A4.48 4.48 0 0 0 11.5 7zM7 10.5a3.5 3.5 0 1 1 0-7 3.5 3.5 0 0 1 0 7zM5 6h4v1H5V6zm0 2h4v1H5V8z" />
	</svg>
);

export const FileBrowserPanel: Component<FileBrowserPanelProps> = (props) => {
	const mode = () => props.mode ?? "inline";
	const view = props.initialView;
	const root = () => uiStore.state.fileBrowserExternalRoot || props.fsRoot || props.repoPath;
	const restored = view?.root === root() ? view : undefined;
	const [entries, setEntries] = createSignal<DirEntry[]>([]);
	const [loading, setLoading] = createSignal(false);
	const [error, setError] = createSignal<string | null>(null);
	const [currentSubdir, setCurrentSubdir] = createSignal(restored?.subdir ?? ".");
	const [selectedIndex, setSelectedIndex] = createSignal(0);
	const [refreshTrigger, setRefreshTrigger] = createSignal(0);
	const [searchQuery, setSearchQuery] = createSignal(restored?.query ?? "");
	const fb = useFileBrowser();
	/**
	 * Effective filesystem root.
	 *
	 * Priority: uiStore.fileBrowserExternalRoot (set by "Open Folder…" / "Open Path…"
	 * to browse an arbitrary folder outside the active repo) > props.fsRoot (worktree)
	 * > props.repoPath. When external root is set, git status/ignore integration is
	 * best-effort — list_directory still works because it canonicalizes repo_path.
	 */
	// The external folder belongs to the repository it was opened from: picking
	// another repository or worktree returns the browser to it.
	createEffect(
		on(
			() => [props.repoPath, props.fsRoot],
			() => {
				if (!props.onSaveView) uiStore.setFileBrowserExternalRoot(null);
			},
			{ defer: true },
		),
	);

	/** The active markdown-panel tab when a file on disk backs it — a markdown tab
	 * or an HTML preview. The other md types (virtual, plugin panels, dashboards,
	 * pr-diff) carry no path to highlight. */
	const activeMdFileTab = () => {
		const tab = mdTabsStore.getActive();
		return tab && (tab.type === "file" || tab.type === "html-preview") ? tab : null;
	};

	/** Relative path of the file shown in the active editor, diff, markdown or
	 * HTML-preview tab, when it lives under the root this browser shows — for
	 * highlighting it in the tree like VS Code. Editor-first: opening a diff clears
	 * the editor's active id, so editor-first precedence resolves the visible tab
	 * correctly, and the markdown panel is the same fallback the Toolbar uses for
	 * `focusedFilePath`. Null otherwise. */
	const activeFilePath = createMemo(() => {
		const tab = editorTabsStore.getActive() ?? diffTabsStore.getActive() ?? activeMdFileTab();
		if (!tab) return null;
		const r = root();
		const tabFsRoot = "fsRoot" in tab ? tab.fsRoot : tab.repoPath;
		if (tabFsRoot !== r && tab.repoPath !== r) return null;
		return tab.filePath;
	});

	const contextMenu = createContextMenu();
	const smartPrompts = useSmartPrompts();

	// Rename dialog state
	const [renameDialogVisible, setRenameDialogVisible] = createSignal(false);
	const [renameTarget, setRenameTarget] = createSignal<DirEntry | null>(null);

	// Delete confirmation dialog state
	const [deleteDialogVisible, setDeleteDialogVisible] = createSignal(false);
	const [deleteTarget, setDeleteTarget] = createSignal<DirEntry | null>(null);

	// New folder / new file dialog state
	type CreateKind = "folder" | "file";
	const [createDialogVisible, setCreateDialogVisible] = createSignal(false);
	const [createKind, setCreateKind] = createSignal<CreateKind>("folder");
	/** Parent dir the new item is created in, relative to root(). "" = root. */
	const [createParent, setCreateParent] = createSignal<string>("");

	// File clipboard state for copy/cut/paste. `sourceRoot` is the repo the entry
	// was copied from — captured so paste works across different repos (entry.path
	// is relative to its own repo, not the paste destination's).
	const [clipboard, setClipboard] = createSignal<FileClipboard | null>(view?.clipboard ?? null);

	const [searchMode, setSearchMode] = createSignal<SearchMode>(view?.searchMode ?? "filename");
	const [contentSearching, setContentSearching] = createSignal(false);
	/**
	 * Content matches, grouped by file path and built incrementally: a streamed
	 * batch appends to the groups already on screen. Solid's `<For>` keys by
	 * reference, so regrouping into fresh objects on every batch threw away and
	 * rebuilt the whole result list each time — the Command Palette's append-only
	 * result array never does. A store (not a signal) so appending to one group's
	 * `matches` updates that group's rows without touching the outer list.
	 */
	const [contentMatchGroups, setContentMatchGroups] = createStore<{ path: string; matches: ContentMatch[] }[]>([]);
	const [contentMatchCount, setContentMatchCount] = createSignal(0);
	/** Group index per file path, so appending a match is O(1). */
	const groupIndexByPath = new Map<string, number>();

	const resetContentMatches = () => {
		groupIndexByPath.clear();
		setContentMatchGroups([]);
		setContentMatchCount(0);
	};

	const appendContentMatches = (matches: ContentMatch[]) => {
		if (matches.length === 0) return;
		setContentMatchGroups(
			produce((groups) => {
				for (const m of matches) {
					let idx = groupIndexByPath.get(m.path);
					if (idx === undefined) {
						idx = groups.length;
						groupIndexByPath.set(m.path, idx);
						groups.push({ path: m.path, matches: [] });
					}
					groups[idx].matches.push(m);
				}
			}),
		);
		setContentMatchCount((n) => n + matches.length);
	};
	const [contentStats, setContentStats] = createSignal<{
		filesSearched: number;
		filesSkipped: number;
		truncated: boolean;
	}>({ filesSearched: 0, filesSkipped: 0, truncated: false });
	const [caseSensitive, setCaseSensitive] = createSignal(view?.options[0] ?? false);
	const [useRegex, setUseRegex] = createSignal(view?.options[1] ?? false);
	const [wholeWord, setWholeWord] = createSignal(view?.options[2] ?? false);

	// Sort mode: "name" (default, dirs first + alpha) or "date" (dirs first + newest first)
	const [sortBy, setSortBy] = createSignal<SortMode>(view?.sortBy ?? "name");
	const [sortDropdownOpen, setSortDropdownOpen] = createSignal(false);

	// Scroll position cache: saves scrollTop + selectedIndex per subdir path
	const scrollCache = new Map<string, { scrollTop: number; selectedIndex: number }>();
	// Per-root subdir memory: when the user switches repos and comes back, restore
	// the directory they were browsing instead of resetting to root. The panel
	// instance persists across repo switches (only props.repoPath changes), so a
	// component-scoped map survives. (#72)
	const rootToSubdir = view?.rootToSubdir ?? new Map<string, string>();
	// Per-root search filter memory: the filter is scoped to each repo, never shared
	// across them. Saved/restored alongside the subdir on root switch. (#72)
	const rootToSearchQuery = view?.rootToSearchQuery ?? new Map<string, string>();
	let contentRef: HTMLDivElement | undefined;
	let searchInputRef: HTMLInputElement | undefined;
	let pendingScrollRestore: string | null = null;
	let scroll = restored?.scroll ?? { top: 0 };
	let pendingReopenScroll: ScrollPosition | undefined;
	let shown = false;
	const cancelReopenScroll = () => {
		pendingReopenScroll = undefined;
	};
	createEffect(() => {
		const visible = props.visible;
		pendingReopenScroll = visible && !shown && scroll.top > 0 ? scroll : undefined;
		shown = visible;
	});
	let restoreSelection = restored?.selectedPath;
	let selectedPath = restoreSelection;
	let searchNonce = view?.searchNonce ?? 0;

	// Cmd+Shift+F bumps this nonce. Do not replay a consumed request on remount.
	createEffect(() => {
		const nonce = uiStore.state.fileBrowserContentSearchNonce;
		if (nonce === searchNonce) return;
		searchNonce = nonce;
		if (untrack(searchMode) !== "content") {
			setSearchMode("content");
			setSearchResults([]); // clear filename-mode results
			setSelectedIndex(0);
		}
		requestAnimationFrame(() => searchInputRef?.focus());
	});

	const changeSubdir = (newSubdir: string) => {
		cancelReopenScroll();
		if (contentRef) {
			scrollCache.set(currentSubdir(), { scrollTop: contentRef.scrollTop, selectedIndex: selectedIndex() });
		}
		pendingScrollRestore = newSubdir;
		setCurrentSubdir(newSubdir);
		// Keep keyboard focus in the panel after navigating into a directory. Entry
		// rows aren't focusable in WebKit, so a click never grants the panel focus —
		// without this, Cmd+C/X/V (which require panel focus, line ~919) silently
		// no-op after entering a folder.
		document.getElementById("file-browser-panel")?.focus();
	};

	// Tree view state
	const viewMode = () => uiStore.state.fileBrowserViewMode;
	const [expandedDirs, setExpandedDirs] = createSignal<Set<string>>(restored?.expanded ?? new Set());
	const [treeCache, setTreeCache] = createSignal<Map<string, DirEntry[]>>(new Map());

	const toggleExpand = (path: string) => {
		setExpandedDirs((prev) => {
			const next = new Set(prev);
			if (next.has(path)) {
				next.delete(path);
			} else {
				next.add(path);
			}
			return next;
		});
	};

	const onChildrenLoaded = (path: string, children: DirEntry[]) => {
		setTreeCache((prev) => {
			const next = new Map(prev);
			next.set(path, children);
			return next;
		});
	};

	/**
	 * Reveal the active editor file: in tree view, expand its ancestor dirs (loading
	 * children as needed) so the highlighted row is mounted; then scroll it into
	 * view. Flat view only scrolls when the file is in the current listing.
	 * `mode`/`searching` are passed in (already tracked by the effect); tree-state
	 * reads here are untracked to avoid re-triggering on our own expand/load.
	 */
	const revealActiveFile = async (rel: string, mode: string, searching: boolean, cancelled: () => boolean) => {
		const fsRoot = root();
		if (fsRoot && mode === "tree" && !searching) {
			const parts = rel.split("/");
			let acc = "";
			for (let i = 0; i < parts.length - 1; i++) {
				acc = acc ? `${acc}/${parts[i]}` : parts[i];
				if (!treeCache().has(acc)) {
					try {
						const children = await fb.listDirectory(fsRoot, acc);
						if (cancelled()) return;
						onChildrenLoaded(acc, children);
					} catch (err) {
						appLogger.debug("app", "reveal: listDirectory failed", { path: acc, error: String(err) });
						return;
					}
				}
				setExpandedDirs((prev) => (prev.has(acc) ? prev : new Set(prev).add(acc)));
			}
		}
		// Let the newly-expanded rows render, then scroll the active row into view.
		requestAnimationFrame(() => {
			if (cancelled() || pendingReopenScroll) return;
			contentRef?.querySelector(`.${s.entryActive}`)?.scrollIntoView({ block: "nearest" });
		});
	};

	createEffect(() => {
		const rel = activeFilePath();
		const mode = viewMode();
		const searching = !!searchQuery().trim();
		if (!rel || !props.visible) return;
		let cancelled = false;
		onCleanup(() => {
			cancelled = true;
		});
		untrack(() => void revealActiveFile(rel, mode, searching, () => cancelled));
	});

	// Directory watcher revision — bumped when dir-changed event arrives
	const [dirRevision, setDirRevision] = createSignal(0);

	// Track repoPath changes to reset subdir synchronously before fetching
	let lastRepoPath: string | null = restored?.root ?? null;
	// Generation counter: incremented on every effect run so stale async fetches are discarded
	let fetchGeneration = 0;

	// Load entries when visible, repo changes, subdir changes, or repo content changes
	createEffect(() => {
		const gen = ++fetchGeneration;
		if (!props.visible || !root()) {
			setEntries([]);
			return;
		}

		const fsRoot = root()!;

		// Restore subdir when root changes (merged from separate effect to avoid double fetch)
		if (fsRoot !== lastRepoPath) {
			// Remember where we were in the previous root before switching away. (#72)
			if (lastRepoPath !== null) {
				rootToSubdir.set(
					lastRepoPath,
					untrack(() => currentSubdir()),
				);
				rootToSearchQuery.set(
					lastRepoPath,
					untrack(() => searchQuery()),
				);
			}
			lastRepoPath = fsRoot;
			scroll = { top: 0 };
			cancelReopenScroll();
			selectedPath = restoreSelection = undefined;
			scrollCache.clear();
			// Tree state is keyed by repo-relative path, so it would otherwise show the
			// previous repo's children under a same-named node in the new one.
			setTreeCache(new Map());
			setExpandedDirs(new Set<string>());
			pendingScrollRestore = null;
			setCurrentSubdir(rootToSubdir.get(fsRoot) ?? ".");
			setSearchQuery(rootToSearchQuery.get(fsRoot) ?? "");
		}

		const subdir = currentSubdir();
		// Subscribe to repo revision for auto-refresh on git changes
		void (props.repoPath ? repositoriesStore.getRevision(props.repoPath) : 0);
		// Subscribe to dir watcher revision for auto-refresh on filesystem changes
		const dirRev = dirRevision();
		// Also subscribe to manual refresh trigger
		void refreshTrigger();

		// Preserve selection by path on dir-watcher refreshes (dirRev > 0)
		// untrack: reading filteredEntries inside this effect would create a circular
		// dependency (effect sets entries → filteredEntries recomputes → effect re-runs)
		const prevSelectedPath = dirRev > 0 ? untrack(() => filteredEntries()[selectedIndex()]?.path) : undefined;

		// Only show loading spinner on initial load — suppress it on auto-refreshes to
		// avoid visible flicker when the directory content hasn't actually changed.
		const isInitialLoad = untrack(() => entries().length === 0);
		if (isInitialLoad) setLoading(true);
		setError(null);

		(async () => {
			try {
				const result = await fb.listDirectory(fsRoot, subdir);
				// Discard stale results: a newer effect run has already started a fresh fetch
				if (gen !== fetchGeneration) return;
				// Skip re-render when entries are identical: same count and every entry
				// matches on the fields that drive visible state (path, git badge, mtime,
				// ignored flag). New object instances from Rust would otherwise cause a
				// full DOM repaint even when nothing changed.
				const current = untrack(() => entries());
				const changed =
					current.length !== result.length ||
					result.some((e, i) => {
						const c = current[i];
						return (
							e.path !== c.path ||
							e.git_status !== c.git_status ||
							e.modified_at !== c.modified_at ||
							e.is_ignored !== c.is_ignored ||
							e.symlink_target !== c.symlink_target ||
							e.symlink_target_kind !== c.symlink_target_kind
						);
					});
				if (changed) {
					setEntries(result);
					const cached = pendingScrollRestore !== null ? scrollCache.get(pendingScrollRestore) : undefined;
					pendingScrollRestore = null;
					if (cached) {
						setSelectedIndex(Math.min(cached.selectedIndex, result.length - 1));
						requestAnimationFrame(() => {
							if (contentRef) contentRef.scrollTop = cached.scrollTop;
						});
					} else if (prevSelectedPath) {
						const idx = result.findIndex((e) => e.path === prevSelectedPath);
						setSelectedIndex(idx >= 0 ? idx : 0);
					} else {
						setSelectedIndex(0);
					}
				}
			} catch (err) {
				if (gen !== fetchGeneration) return;
				// A remembered subdir may have been deleted while we were away (#72) —
				// fall back to the root instead of stranding the user on an error.
				if (subdir !== ".") {
					rootToSubdir.delete(fsRoot);
					setCurrentSubdir(".");
					return;
				}
				setError(String(err));
				setEntries([]);
			} finally {
				if (gen === fetchGeneration) setLoading(false);
			}
		})();
	});

	// A nonrecursive watch must cover every directory whose children are visible,
	// not just the flat listing. Keep unchanged watches when another node expands.
	const watchedDirs = new Map<string, string>();
	const invalidateDirectory = (subdir: string) => {
		setTreeCache((prev) => {
			if (!prev.has(subdir)) return prev;
			const next = new Map(prev);
			next.delete(subdir);
			return next;
		});
	};
	const stopDirectoryWatch = (path: string) => {
		invoke("stop_dir_watcher", { path }).catch((err) => {
			appLogger.warn("app", `Failed to stop dir watcher for ${path}`, err);
		});
	};
	createEffect(() => {
		if (!props.visible || !root() || searchQuery().trim()) return;
		const unlisten = listen<{ dir_path: string }>("dir-changed", (event) => {
			const subdir = watchedDirs.get(event.payload.dir_path);
			if (subdir === undefined) return;
			if (subdir === currentSubdir()) setDirRevision((n) => n + 1);
			invalidateDirectory(subdir);
		});
		onCleanup(() => unlisten.then((fn) => fn()));
	});

	createEffect(() => {
		const desired = new Map<string, string>();
		const fsRoot = root();
		if (props.visible && fsRoot && !searchQuery().trim()) {
			const subdir = currentSubdir();
			desired.set(subdir === "." || subdir === "" ? fsRoot : joinPath(fsRoot, subdir), subdir);
			if (viewMode() === "tree") {
				const expanded = expandedDirs();
				const cache = treeCache();
				const visit = (children: DirEntry[]) => {
					for (const entry of children) {
						if (!entry.is_dir || !expanded.has(entry.path)) continue;
						desired.set(joinPath(fsRoot, entry.path), entry.path);
						visit(cache.get(entry.path) ?? []);
					}
				};
				visit(entries());
			}
		}
		for (const path of watchedDirs.keys()) {
			if (desired.has(path)) continue;
			watchedDirs.delete(path);
			stopDirectoryWatch(path);
		}
		for (const [path, subdir] of desired) {
			if (watchedDirs.has(path)) continue;
			watchedDirs.set(path, subdir);
			// A collapsed or hidden directory may have changed while unwatched.
			invalidateDirectory(subdir);
			invoke("start_dir_watcher", { path }).catch((err) => {
				appLogger.warn("app", `Dir watcher failed for ${path}: ${err}`);
			});
		}
	});

	onCleanup(() => {
		for (const path of watchedDirs.keys()) stopDirectoryWatch(path);
		watchedDirs.clear();
	});

	// Search results from recursive Rust search (when query is active)
	const [searchResults, setSearchResults] = createSignal<DirEntry[]>([]);
	const [searching, setSearching] = createSignal(false);

	// Debounced recursive filename search — only fires in filename mode
	createEffect(() => {
		if (!props.visible || searchMode() !== "filename") return;
		const q = searchQuery().trim();
		const fsRoot = root();

		if (!q || !fsRoot) {
			setSearchResults([]);
			setSearching(false);
			return;
		}

		setSearching(true);
		let cancelled = false;
		const timer = setTimeout(async () => {
			try {
				const results = await fb.searchFiles(fsRoot, q);
				if (cancelled) return;
				setSearchResults(results);
				setSelectedIndex(0);
			} catch (err) {
				if (cancelled) return;
				appLogger.error("app", "File search failed", err);
				setSearchResults([]);
			} finally {
				if (!cancelled) setSearching(false);
			}
		}, 200);

		onCleanup(() => {
			cancelled = true;
			clearTimeout(timer);
		});
	});

	// Content search — fires when in content mode and query changes
	createEffect(() => {
		if (!props.visible || searchMode() !== "content") return;
		const q = searchQuery().trim();
		const fsRoot = root();

		if (!q || q.length < 3 || !fsRoot) {
			resetContentMatches();
			setContentSearching(false);
			setContentStats({ filesSearched: 0, filesSkipped: 0, truncated: false });
			return;
		}

		// Track current search options as reactive deps
		const opts: ContentSearchOptions = {
			caseSensitive: caseSensitive(),
			useRegex: useRegex(),
			wholeWord: wholeWord(),
		};

		setContentSearching(true);
		resetContentMatches();
		setContentStats({ filesSearched: 0, filesSkipped: 0, truncated: false });

		let cancelled = false;
		let unlistenSearch: (() => void) | null = null;

		const timer = setTimeout(async () => {
			if (cancelled) return;

			try {
				// Subscribing and starting are one call: they share the search's
				// correlation id, without which this panel would collect the
				// command palette's matches too.
				const unlisten = await fb.searchContent(
					fsRoot,
					q,
					{
						onBatch: (batch) => {
							if (cancelled) return;
							appendContentMatches(batch.matches);
							setContentStats({
								filesSearched: batch.files_searched,
								filesSkipped: batch.files_skipped,
								truncated: batch.truncated,
							});
							if (batch.is_final) {
								setContentSearching(false);
							}
						},
						onError: (err) => {
							if (cancelled) return;
							appLogger.error("app", "Content search error", err);
							setContentSearching(false);
						},
					},
					opts,
				);
				if (cancelled) {
					unlisten();
					return;
				}
				unlistenSearch = unlisten;
			} catch (err) {
				if (!cancelled) {
					appLogger.error("app", "Content search failed", err);
					setContentSearching(false);
				}
			}
		}, 500);

		onCleanup(() => {
			cancelled = true;
			clearTimeout(timer);
			unlistenSearch?.();
		});
	});

	/** Visible entries: search results when query active, directory listing otherwise, sorted */
	const filteredEntries = createMemo(() => {
		const raw = searchQuery().trim() ? searchResults() : entries();
		if (sortBy() === "name") return raw; // already sorted by name from Rust
		// Sort by date: dirs first, then newest first
		return raw.toSorted((a, b) => (b.is_dir ? 1 : 0) - (a.is_dir ? 1 : 0) || b.modified_at - a.modified_at);
	});

	createEffect(() => {
		if (!props.visible) return;
		const list = filteredEntries();
		if (list.length === 0) return;
		if (restoreSelection) {
			setSelectedIndex(
				Math.max(
					0,
					list.findIndex((entry) => entry.path === restoreSelection),
				),
			);
			restoreSelection = undefined;
		}
		selectedPath = list[selectedIndex()]?.path;
	});

	// Wait for the restored expanded tree, not merely enough rows to reach the
	// old pixel offset. Late children above the anchor change its position.
	const treeReady = () => {
		if (viewMode() !== "tree" || searchQuery().trim()) return true;
		const expanded = expandedDirs();
		const cache = treeCache();
		const loaded = (list: DirEntry[]): boolean =>
			list.every((entry) => {
				if (!entry.is_dir || !expanded.has(entry.path)) return true;
				const children = cache.get(entry.path);
				return children !== undefined && loaded(children);
			});
		return loaded(entries());
	};
	const restoreViewport = () => {
		const saved = pendingReopenScroll;
		const content = contentRef;
		if (!saved || !content || !props.visible) return;
		const row =
			saved.anchor &&
			Array.from(content.querySelectorAll<HTMLElement>("[data-browser-row]")).find(
				(entry) => entry.dataset.browserRow === saved.anchor?.path,
			);
		const top =
			row && saved.anchor
				? content.scrollTop +
					row.getBoundingClientRect().top -
					content.getBoundingClientRect().top -
					content.clientTop -
					saved.anchor.offset
				: saved.top;
		content.scrollTop = Math.max(0, Math.min(top, content.scrollHeight - content.clientHeight));
		cancelReopenScroll();
		scroll = readScroll(content);
	};
	createEffect(() => {
		if (!props.visible || !pendingReopenScroll || loading() || searching() || contentSearching() || !treeReady())
			return;
		const frame = requestAnimationFrame(restoreViewport);
		onCleanup(() => cancelAnimationFrame(frame));
	});
	createEffect(() => {
		if (!props.visible || !pendingReopenScroll) return;
		// Failed/unreachable children must not keep a restore pending forever.
		const timer = setTimeout(restoreViewport, 5000);
		onCleanup(() => clearTimeout(timer));
	});

	createEffect(() => props.onRetainChange?.(renameDialogVisible() || deleteDialogVisible() || createDialogVisible()));
	onCleanup(() => {
		props.onRetainChange?.(false);
		if (!props.onSaveView) return;
		if (lastRepoPath) {
			rootToSubdir.set(lastRepoPath, currentSubdir());
			rootToSearchQuery.set(lastRepoPath, searchQuery());
		}
		const clip = clipboard();
		props.onSaveView({
			root: lastRepoPath,
			subdir: currentSubdir(),
			query: searchQuery(),
			searchMode: searchMode(),
			sortBy: sortBy(),
			options: [caseSensitive(), useRegex(), wholeWord()],
			expanded: expandedDirs(),
			selectedPath,
			scroll,
			clipboard: clip && { ...clip, entry: { name: clip.entry.name, path: clip.entry.path } },
			searchNonce,
			rootToSubdir,
			rootToSearchQuery,
		});
	});

	/**
	 * Re-read the current directory after a mutation (create, delete, rename,
	 * duplicate, paste).
	 *
	 * The tree cache is dropped too, and deliberately in full rather than for the
	 * one affected parent: every mutation handler calls this, and a per-path
	 * variant only works if all of them pass the right path — the flat list was
	 * refreshing correctly while the tree kept serving stale children precisely
	 * because the tree had no such call at all. Expanded nodes re-read themselves
	 * (see TreeNode's effect), and a mutation is user-initiated and rare, so the
	 * extra listings cost nothing measurable.
	 */
	const refresh = () => {
		setTreeCache(new Map());
		setRefreshTrigger((n) => n + 1);
	};

	onCleanup(
		onFolderDropComplete((request) => {
			const fsRoot = root();
			if (!fsRoot || request.connectionId !== repositoriesStore.getConnectionId(props.repoPath ?? "")) return;
			if (
				pathStartsWith(request.destDir, fsRoot) ||
				(request.mode === "move" && request.paths.some((path) => pathStartsWith(path, fsRoot)))
			) {
				refresh();
			}
		}),
	);

	const navigateInto = (entry: DirEntry) => {
		changeSubdir(entry.path);
	};

	const navigateUp = () => {
		const current = currentSubdir();
		if (current === "." || current === "") return;
		const parts = current.split("/");
		parts.pop();
		changeSubdir(parts.length === 0 ? "." : parts.join("/"));
	};

	const handleEntryClick = (entry: DirEntry) => {
		if (entry.is_dir) {
			navigateInto(entry);
		} else if (root()) {
			props.onFileOpen(root()!, entry.path);
		}
	};

	// Breadcrumb segments from currentSubdir
	const breadcrumbs = () => {
		const subdir = currentSubdir();
		if (subdir === "." || subdir === "") return [];
		return subdir.split("/");
	};

	const handleBreadcrumbClick = (index: number) => {
		const segments = breadcrumbs();
		if (index < 0) {
			changeSubdir(".");
		} else {
			changeSubdir(segments.slice(0, index + 1).join("/"));
		}
	};

	// Context menu actions
	const handleRename = (entry: DirEntry) => {
		setRenameTarget(entry);
		setRenameDialogVisible(true);
	};

	const handleDelete = (entry: DirEntry) => {
		setDeleteTarget(entry);
		setDeleteDialogVisible(true);
	};

	const confirmDelete = async () => {
		const entry = deleteTarget();
		if (!entry || !root()) return;
		setDeleteDialogVisible(false);
		try {
			await fb.deletePath(root()!, entry.path);
			refresh();
		} catch (err) {
			appLogger.error("app", "Failed to delete", err);
			toastsStore.add(t("fileBrowser.deleteFailed", "Delete failed"), String(err), "error");
		}
	};

	/** Compute the parent dir (relative to root) for creating a new item next to `entry`.
	 *  If entry is a folder → create inside it; if file → create as a sibling. */
	const parentDirFor = (entry: DirEntry | null): string => {
		if (!entry) return currentSubdir() === "." ? "" : currentSubdir();
		if (entry.is_dir) return entry.path;
		const idx = entry.path.lastIndexOf("/");
		return idx >= 0 ? entry.path.slice(0, idx) : "";
	};

	const openCreateDialog = (kind: CreateKind, parent: string) => {
		setCreateKind(kind);
		setCreateParent(parent);
		setCreateDialogVisible(true);
	};

	const handleCreateConfirm = async (name: string) => {
		const fsRoot = root();
		if (!fsRoot || !name.trim()) return;
		const parent = createParent();
		const relPath = parent ? `${parent}/${name.trim()}` : name.trim();
		try {
			if (createKind() === "folder") {
				await fb.createDirectory(fsRoot, relPath);
			} else {
				await fb.createFile(fsRoot, relPath);
			}
			refresh();
		} catch (err) {
			appLogger.error("app", `Failed to create ${createKind()}`, err);
			toastsStore.add(t("fileBrowser.createFailed", "Create failed"), String(err), "error");
		}
	};

	const handleDuplicate = async (entry: DirEntry) => {
		if (!root()) return;
		const parent = entry.path.lastIndexOf("/") >= 0 ? entry.path.slice(0, entry.path.lastIndexOf("/")) : "";
		// Free sibling name; the backend still refuses to replace one that appears meanwhile.
		const siblings = new Set(
			entries()
				.filter((e) => e.path.slice(0, Math.max(e.path.lastIndexOf("/"), 0)) === parent)
				.map((e) => e.name),
		);
		const dupName = freeCopyName(entry.name, entry.is_dir, siblings);
		const dupPath = parent ? `${parent}/${dupName}` : dupName;
		try {
			await fb.copyPath(root()!, entry.path, dupPath);
			refresh();
		} catch (err) {
			appLogger.error("app", "Failed to duplicate", err);
			toastsStore.add(t("fileBrowser.duplicateFailed", "Duplicate failed"), String(err), "error");
		}
	};

	const handleRevealInOS = async (entry: DirEntry) => {
		const fsRoot = root();
		if (!fsRoot) return;
		const abs = isAbsolutePath(entry.path) ? entry.path : joinPath(fsRoot, entry.path);
		try {
			const { revealItemInDir } = await import("@tauri-apps/plugin-opener");
			await revealItemInDir(abs);
		} catch (err) {
			appLogger.error("app", "Failed to reveal in file manager", err);
		}
	};

	const handleAddToGitignore = async (entry: DirEntry) => {
		if (!root()) return;
		const pattern = entry.is_dir ? `${entry.path}/` : entry.path;
		try {
			await fb.addToGitignore(root()!, pattern);
			refresh();
		} catch (err) {
			appLogger.error("git", "Failed to add to .gitignore", err);
			toastsStore.add("Add to .gitignore failed", String(err), "error");
		}
	};

	const handleCopy = (entry: DirEntry) => {
		const r = root();
		if (!r) return;
		setClipboard({ entry, mode: "copy", sourceRoot: r });
	};

	const handleCut = (entry: DirEntry) => {
		const r = root();
		if (!r) return;
		setClipboard({ entry, mode: "cut", sourceRoot: r });
	};

	const handlePaste = async () => {
		const clip = clipboard();
		const destRoot = root();
		if (!clip || !destRoot) return;
		const destDir = currentSubdir() === "." ? "" : `${currentSubdir()}/`;
		const destRel = `${destDir}${clip.entry.name}`;

		// Resolve to absolute paths so paste works across different repos: the
		// source belongs to clip.sourceRoot, the destination to the current repo.
		const fromAbs = joinPath(clip.sourceRoot, clip.entry.path);
		const toAbs = joinPath(destRoot, destRel);

		// Avoid pasting a file onto itself
		if (fromAbs === toAbs) return;

		try {
			if (clip.mode === "copy") {
				await fb.copyPathAbs(fromAbs, toAbs);
			} else {
				await fb.movePathAbs(fromAbs, toAbs);
				setClipboard(null);
			}
			refresh();
		} catch (err) {
			appLogger.error("app", `Failed to ${clip.mode === "copy" ? "copy" : "move"}`, err);
			toastsStore.add(
				clip.mode === "copy" ? t("fileBrowser.copyFailed", "Copy failed") : t("fileBrowser.moveFailed", "Move failed"),
				String(err),
				"error",
			);
		}
	};

	const handleRenameConfirm = async (newName: string) => {
		const entry = renameTarget();
		if (!entry || !root()) return;
		// Build new path: same parent directory, new name
		const newPath = replaceBasename(entry.path, newName);
		try {
			await fb.renamePath(root()!, entry.path, newPath);
			refresh();
		} catch (err) {
			appLogger.error("app", "Failed to rename", err);
			toastsStore.add(t("fileBrowser.renameFailed", "Rename failed"), String(err), "error");
		}
	};

	// Pointer-based drag: internal moves via pointer events (HTML5 DnD and
	// startNativeDrag both broken in WKWebView with dragDropEnabled).
	// When the pointer leaves the file browser panel, hands off to native drag
	// for cross-app drops (Finder, Slack, etc.).
	let _ptrSrc: string | null = null;
	let _ptrActive = false;
	let _ptrSuppressClick = false;
	let _ptrHi: HTMLElement | null = null;
	let _ptrGhost: HTMLElement | null = null;
	let _ptrRaf = 0;

	const ptrCleanup = () => {
		if (_ptrRaf) {
			cancelAnimationFrame(_ptrRaf);
			_ptrRaf = 0;
		}
		_ptrHi?.classList.remove("drop-target-hover");
		_ptrHi = null;
		_ptrGhost?.remove();
		_ptrGhost = null;
		document.body.style.cursor = "";
	};

	const findDropFolder = (x: number, y: number, excludeSrc?: string | null): HTMLElement | null => {
		let cur: Element | null = document.elementFromPoint(x, y);
		while (cur) {
			const dt = (cur as HTMLElement).dataset;
			if (dt?.dropTarget === "folder" && dt.absPath && dt.absPath !== excludeSrc) return cur as HTMLElement;
			cur = cur.parentElement;
		}
		return null;
	};

	const ptrHighlight = (x: number, y: number) => {
		const target = findDropFolder(x, y, _ptrSrc);
		if (target === _ptrHi) return;
		_ptrHi?.classList.remove("drop-target-hover");
		_ptrHi = target;
		_ptrHi?.classList.add("drop-target-hover");
	};

	const ptrGhost = (name: string, x: number, y: number) => {
		if (!_ptrGhost) {
			_ptrGhost = document.createElement("div");
			_ptrGhost.className = "ptr-drag-ghost";
			document.body.appendChild(_ptrGhost);
		}
		_ptrGhost.textContent = name;
		_ptrGhost.style.left = `${x + 12}px`;
		_ptrGhost.style.top = `${y - 8}px`;
	};

	// Touch and pen: a swipe is a scroll, never a file move (the move is irreversible).
	// initMouseDrag arms the drag only after a hold and bails out on movement before that.
	const handleHoldDragStart = (absPath: string, e: PointerEvent) => {
		// The hold arms the drag without movement: a release in place or finger jitter
		// (the context-menu gesture) must not drop the file on the folder under the
		// finger, so a drop needs displacement beyond the touch slop and a pointer off
		// the source row (whose nearest folder is the panel root).
		const sourceRow = e.currentTarget as HTMLElement;
		const slop = 10;
		let moved = false;
		const end = () => {
			markInternalDragEnd();
			ptrCleanup();
			_ptrSrc = null;
		};
		initMouseDrag(e, e.currentTarget as HTMLElement, {
			onStart: () => {
				markInternalDragStart();
				_ptrSrc = absPath;
			},
			onMove: (x, y) => {
				if (Math.abs(x - e.clientX) + Math.abs(y - e.clientY) > slop) moved = true;
				ptrHighlight(x, y);
			},
			onDrop: (x, y) => {
				const target = moved && !sourceRow.contains(document.elementFromPoint(x, y)) ? findDropFolder(x, y) : null;
				end();
				if (target?.dataset.absPath) performFileMove(absPath, target.dataset.absPath);
				_ptrSuppressClick = true;
				requestAnimationFrame(() => {
					_ptrSuppressClick = false;
				});
			},
			onCancel: end,
		});
	};

	const handlePointerDragStart = (absPath: string, e: PointerEvent) => {
		if (isHoldPointer(e)) return handleHoldDragStart(absPath, e);
		if (e.button !== 0) return;
		// Must mark before drag threshold — Tauri's onDragDropEvent fires on any pointer
		// hold, and without this flag the OS drop handler in dragDrop.ts would treat an
		// internal file-browser drag as an external Finder drop (wrong dispatch path).
		markInternalDragStart();
		_ptrSrc = absPath;
		_ptrActive = false;
		const startX = e.clientX,
			startY = e.clientY;
		const name = absPath.slice(absPath.lastIndexOf("/") + 1);
		const panel = document.getElementById("file-browser-panel");

		const detachAll = () => {
			document.removeEventListener("pointermove", onMove);
			document.removeEventListener("pointerup", onUp);
			document.removeEventListener("pointercancel", onAbort);
			window.removeEventListener("blur", onAbort);
		};

		const onMove = (me: PointerEvent) => {
			if (!_ptrActive) {
				if (Math.hypot(me.clientX - startX, me.clientY - startY) < 5) return;
				_ptrActive = true;
				document.body.style.cursor = "grabbing";
			}
			if (panel && !panel.contains(document.elementFromPoint(me.clientX, me.clientY))) {
				const src = _ptrSrc;
				detachAll();
				ptrCleanup();
				_ptrSrc = null;
				_ptrActive = false;
				markInternalDragEnd();
				if (src) startNativeDrag([src]);
				return;
			}
			if (!_ptrRaf) {
				_ptrRaf = requestAnimationFrame(() => {
					_ptrRaf = 0;
					ptrHighlight(me.clientX, me.clientY);
					ptrGhost(name, me.clientX, me.clientY);
				});
			}
		};

		const onUp = (ue: PointerEvent) => {
			markInternalDragEnd();
			detachAll();
			ptrCleanup();
			if (_ptrActive && _ptrSrc) {
				const target = findDropFolder(ue.clientX, ue.clientY);
				if (target?.dataset.absPath) performFileMove(_ptrSrc, target.dataset.absPath);
				_ptrSuppressClick = true;
				requestAnimationFrame(() => {
					_ptrSuppressClick = false;
				});
			}
			_ptrSrc = null;
			_ptrActive = false;
		};

		const onAbort = () => {
			markInternalDragEnd();
			detachAll();
			ptrCleanup();
			_ptrSrc = null;
			_ptrActive = false;
		};

		document.addEventListener("pointermove", onMove);
		document.addEventListener("pointerup", onUp);
		document.addEventListener("pointercancel", onAbort);
		window.addEventListener("blur", onAbort);
	};

	const performFileMove = async (sourcePath: string, targetFolderAbsPath: string) => {
		const fsRoot = root();
		if (!fsRoot) return;

		const sourceDir = sourcePath.slice(0, sourcePath.lastIndexOf("/"));
		if (targetFolderAbsPath === sourceDir || targetFolderAbsPath === sourcePath) return;
		if (targetFolderAbsPath.startsWith(`${sourcePath}/`)) return;

		const prefix = fsRoot.endsWith("/") ? fsRoot : `${fsRoot}/`;
		const relSource = sourcePath.startsWith(prefix) ? sourcePath.slice(prefix.length) : sourcePath;
		const fileName = sourcePath.slice(sourcePath.lastIndexOf("/") + 1);
		const relTarget = targetFolderAbsPath.startsWith(prefix)
			? targetFolderAbsPath.slice(prefix.length)
			: targetFolderAbsPath;
		const relDest = `${relTarget}/${fileName}`;

		try {
			await fb.renamePath(fsRoot, relSource, relDest);
			refresh();
		} catch (err) {
			appLogger.error("app", "Failed to move file via drag", err);
		}
	};

	const handleCopyPath = (entry: DirEntry) => {
		const fsRoot = root();
		if (!fsRoot) return;
		copyPathToClipboard(`${fsRoot}/${entry.path}`);
	};

	const getContextMenuItems = (entry: DirEntry): ContextMenuItem[] => {
		const mod = getModifierSymbol();
		const items: ContextMenuItem[] = [];

		// Smart prompts with placement="file-context" — appear first when any exist.
		const fsRoot = root() ?? "";
		const abs = isAbsolutePath(entry.path) ? entry.path : joinPath(fsRoot, entry.path);
		const smartItem = fileContextSmartMenuItem({ absPath: abs, repoRoot: fsRoot, isDir: entry.is_dir }, smartPrompts, {
			separator: true,
		});
		if (smartItem) items.push(smartItem);

		const parentForNew = parentDirFor(entry);
		items.push({
			label: t("fileBrowser.newFolder", "New Folder\u2026"),
			action: () => openCreateDialog("folder", parentForNew),
		});
		items.push({
			label: t("fileBrowser.newFile", "New File\u2026"),
			action: () => openCreateDialog("file", parentForNew),
			separator: true,
		});

		items.push({
			label: t("fileBrowser.copyPath", "Copy Path"),
			action: () => handleCopyPath(entry),
		});

		if (!entry.is_dir) {
			items.push({
				label: t("fileBrowser.copy", "Copy"),
				shortcut: `${mod}C`,
				action: () => handleCopy(entry),
			});
			items.push({
				label: t("fileBrowser.cut", "Cut"),
				shortcut: `${mod}X`,
				action: () => handleCut(entry),
			});
		}

		items.push({
			label: t("fileBrowser.paste", "Paste"),
			shortcut: `${mod}V`,
			action: handlePaste,
			disabled: !clipboard(),
			separator: true,
		});

		if (!entry.is_dir) {
			items.push({
				label: t("fileBrowser.openDefault", "Open with Default App"),
				action: () => {
					const r = root();
					if (!r) return;
					const abs = isAbsolutePath(entry.path) ? entry.path : joinPath(r, entry.path);
					openLocalPath(abs);
				},
				separator: true,
			});
		}

		items.push({
			label: t("fileBrowser.duplicate", "Duplicate"),
			action: () => handleDuplicate(entry),
		});

		items.push({
			label: t("fileBrowser.rename", "Rename\u2026"),
			action: () => handleRename(entry),
		});

		items.push({
			label: t("fileBrowser.delete", "Delete"),
			action: () => handleDelete(entry),
			separator: true,
		});

		items.push({
			label: t("fileBrowser.revealInOS", "Reveal in File Manager"),
			action: () => handleRevealInOS(entry),
		});

		items.push({
			label: t("fileBrowser.addGitignore", "Add to .gitignore"),
			action: () => handleAddToGitignore(entry),
			disabled: entry.is_ignored,
			separator: true,
		});

		return items;
	};

	// Track which entry the context menu is for
	const [contextEntry, setContextEntry] = createSignal<DirEntry | null>(null);

	const handleContextMenu = (e: MouseEvent, entry: DirEntry) => {
		e.preventDefault();
		e.stopPropagation();
		setContextEntry(entry);
		contextMenu.open(e);
	};

	/** Right-click on the empty area (rows stop propagation): menu for the tree root. */
	const getRootContextMenuItems = (): ContextMenuItem[] => {
		const mod = getModifierSymbol();
		const parent = parentDirFor(null);
		return [
			{ label: t("fileBrowser.newFolder", "New Folder\u2026"), action: () => openCreateDialog("folder", parent) },
			{
				label: t("fileBrowser.newFile", "New File\u2026"),
				action: () => openCreateDialog("file", parent),
				separator: true,
			},
			{
				label: t("fileBrowser.paste", "Paste"),
				shortcut: `${mod}V`,
				action: handlePaste,
				disabled: !clipboard(),
			},
		];
	};

	const handleEmptyAreaContextMenu = (e: MouseEvent) => {
		e.preventDefault();
		if (!root()) return;
		setContextEntry(null);
		contextMenu.open(e);
	};

	// Keyboard navigation
	createEffect(() => {
		if (!props.visible) return;

		const handleKeydown = (e: KeyboardEvent) => {
			// Only handle if the panel is focused (not terminal)
			const panel = document.getElementById("file-browser-panel");
			if (!panel?.contains(document.activeElement) && document.activeElement !== panel) return;

			// Let the search input handle its own keyboard events
			const isInputFocused = document.activeElement instanceof HTMLInputElement;

			const isMeta = e.metaKey || e.ctrlKey;
			const list = filteredEntries();

			// Copy/Cut/Paste shortcuts (work even with empty list for paste)
			if (!isInputFocused && isMeta && e.key === "c" && list.length > 0) {
				e.preventDefault();
				const selected = list[selectedIndex()];
				if (selected && !selected.is_dir) handleCopy(selected);
				return;
			}
			if (!isInputFocused && isMeta && e.key === "x" && list.length > 0) {
				e.preventDefault();
				const selected = list[selectedIndex()];
				if (selected && !selected.is_dir) handleCut(selected);
				return;
			}
			if (!isInputFocused && isMeta && e.key === "v") {
				e.preventDefault();
				handlePaste();
				return;
			}

			// Don't capture navigation keys when typing in the search input
			if (isInputFocused) return;
			if (["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "].includes(e.key)) cancelReopenScroll();

			if (list.length === 0) return;

			switch (e.key) {
				case "ArrowUp":
					e.preventDefault();
					setSelectedIndex((i) => Math.max(0, i - 1));
					break;
				case "ArrowDown":
					e.preventDefault();
					setSelectedIndex((i) => Math.min(list.length - 1, i + 1));
					break;
				case "Enter": {
					e.preventDefault();
					const selected = list[selectedIndex()];
					if (selected) handleEntryClick(selected);
					break;
				}
				case "Backspace":
					e.preventDefault();
					navigateUp();
					break;
			}
		};

		document.addEventListener("keydown", handleKeydown);
		onCleanup(() => document.removeEventListener("keydown", handleKeydown));
	});

	// OS file drops are routed by Tauri's onDragDropEvent → dispatchTauriDrop, which
	// hit-tests via elementFromPoint and walks up to the nearest data-drop-target.
	// Marking the panel root as a "folder" target with the current directory means a
	// drop on empty panel space transfers into the current dir; drops on a folder row
	// win because that row is the inner-most match.
	const panelDropDir = () => {
		const dir = root();
		return dir ? joinPath(dir, currentSubdir()) : undefined;
	};

	return (
		<div
			id="file-browser-panel"
			class={cx(s.panel, mode() === "detached" && s.detached, !props.visible && s.hidden)}
			tabIndex={-1}
			data-drop-target={panelDropDir() ? "folder" : undefined}
			data-abs-path={panelDropDir()}
			data-drop-connection-id={repositoriesStore.getConnectionId(props.repoPath ?? "")}
		>
			<Show when={mode() === "inline"}>
				<PanelResizeHandle panelId="file-browser-panel" />
			</Show>
			<div class={p.header}>
				<div class={p.headerLeft}>
					<span class={p.title}>{t("fileBrowser.title", "Files")}</span>
					<Show when={!loading() && entries().length > 0}>
						<span class={p.fileCountBadge}>{entries().length}</span>
					</Show>
					<span class={p.headerSep} />
					<div class={g.legend}>
						<span class={g.legendItem} title={t("fileBrowser.modified", "Modified (unstaged changes)")}>
							<span class={cx(g.dot, g.modified)} /> mod
						</span>
						<span class={g.legendItem} title={t("fileBrowser.staged", "Staged for commit")}>
							<span class={cx(g.dot, g.staged)} /> staged
						</span>
						<span class={g.legendItem} title={t("fileBrowser.untracked", "Untracked (new file)")}>
							<span class={cx(g.dot, g.untracked)} /> new
						</span>
					</div>
				</div>
				<PanelWindowControls panelId="file-browser" mode={mode()} onInlineClose={props.onClose} />
			</div>

			<Show when={uiStore.state.fileBrowserExternalRoot}>
				{(externalRoot) => (
					<div class={s.externalRoot} data-testid="external-root-banner">
						<span class={s.externalRootPath} title={externalRoot()}>
							{externalRoot()}
						</span>
						<Button
							type="button"
							class={s.externalRootBack}
							title={t("fileBrowser.backToRepo", "Back to the active repository")}
							onClick={() => uiStore.setFileBrowserExternalRoot(null)}
						>
							{t("fileBrowser.backToRepoLabel", "Back to repository")}
						</Button>
					</div>
				)}
			</Show>

			{/* Search filter with F/C mode toggle */}
			<div class={s.searchBar}>
				<Button
					shape="icon"
					class={s.modeToggle}
					aria-label={searchMode() === "filename" ? "Switch to content search" : "Switch to filename search"}
					variant={searchMode() === "content" ? "primary" : "ghost"}
					onClick={() => {
						const next = searchMode() === "filename" ? "content" : "filename";
						setSearchMode(next);
						// Clear results from the other mode
						if (next === "content") {
							setSearchResults([]);
						} else {
							resetContentMatches();
							setContentSearching(false);
							setContentStats({ filesSearched: 0, filesSkipped: 0, truncated: false });
						}
						setSelectedIndex(0);
					}}
					title={searchMode() === "filename" ? "Switch to content search" : "Switch to filename search"}
				>
					<Show when={searchMode() === "filename"} fallback={<ContentModeIcon />}>
						<FilenameModeIcon />
					</Show>
				</Button>
				<Input
					ref={searchInputRef}
					type="text"
					class={s.searchField}
					data-focus-target="file-browser-search"
					data-repo-path={props.repoPath ?? ""}
					placeholder={
						searchMode() === "filename"
							? t("fileBrowser.search", "Search files\u2026 (*, ** wildcards)")
							: t("fileBrowser.searchContent", "Search in file contents\u2026")
					}
					value={searchQuery()}
					autocomplete="off"
					autocorrect="off"
					spellcheck={false}
					onInput={(e) => {
						setSearchQuery(e.currentTarget.value);
						setSelectedIndex(0);
					}}
				/>
				<Show when={searchMode() === "content"}>
					<Button
						shape="icon"
						class={s.toggleBtn}
						aria-label="Match Case"
						aria-pressed={caseSensitive()}
						variant={caseSensitive() ? "primary" : "ghost"}
						onClick={() => setCaseSensitive((v) => !v)}
						title="Match Case"
					>
						<CaseSensitiveIcon />
					</Button>
					<Button
						shape="icon"
						class={s.toggleBtn}
						aria-label="Use Regular Expression"
						aria-pressed={useRegex()}
						variant={useRegex() ? "primary" : "ghost"}
						onClick={() => setUseRegex((v) => !v)}
						title="Use Regular Expression"
					>
						<RegexIcon />
					</Button>
					<Button
						shape="icon"
						class={s.toggleBtn}
						aria-label="Match Whole Word"
						aria-pressed={wholeWord()}
						variant={wholeWord() ? "primary" : "ghost"}
						onClick={() => setWholeWord((v) => !v)}
						title="Match Whole Word"
					>
						<WholeWordIcon />
					</Button>
				</Show>
				<Show when={searchQuery()}>
					<Button
						shape="icon"
						aria-label="Clear search"
						variant="ghost"
						onClick={() => {
							setSearchQuery("");
							setSelectedIndex(0);
							resetContentMatches();
							setContentSearching(false);
							setContentStats({ filesSearched: 0, filesSkipped: 0, truncated: false });
						}}
					>
						&times;
					</Button>
				</Show>
			</div>

			{/* Toolbar: breadcrumb + sort */}
			<div class={s.toolbar}>
				<Show when={viewMode() === "flat"}>
					<div class={s.breadcrumb}>
						<span class={s.breadcrumbSegment} onClick={() => handleBreadcrumbClick(-1)}>
							/
						</span>
						<For each={breadcrumbs()}>
							{(segment, index) => (
								<>
									<Show when={index() > 0}>
										<span class={s.breadcrumbSep}>/</span>
									</Show>
									<span
										class={cx(s.breadcrumbSegment, index() === breadcrumbs().length - 1 && s.breadcrumbCurrent)}
										onClick={() => handleBreadcrumbClick(index())}
									>
										{segment}
									</span>
								</>
							)}
						</For>
					</div>
				</Show>
				<div class={s.sortControl}>
					{/* Flat/tree toggle */}
					<Button
						shape="icon"
						aria-label="List view"
						aria-pressed={viewMode() === "flat"}
						variant={viewMode() === "flat" ? "primary" : "ghost"}
						onClick={() => uiStore.setFileBrowserViewMode("flat")}
						title="List view"
					>
						<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor">
							<path d="M2 3h12v1H2zm0 3h12v1H2zm0 3h12v1H2zm0 3h12v1H2z" />
						</svg>
					</Button>
					<Button
						shape="icon"
						aria-label="Tree view"
						aria-pressed={viewMode() === "tree"}
						variant={viewMode() === "tree" ? "primary" : "ghost"}
						onClick={() => {
							uiStore.setFileBrowserViewMode("tree");
							setCurrentSubdir(".");
							setSearchQuery("");
						}}
						title="Tree view"
					>
						<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor">
							<path d="M2 2h3v1H2zm4 2h5v1H6zm4 2h4v1h-4zM6 8h5v1H6zM2 10h3v1H2zm4 2h5v1H6z" />
						</svg>
					</Button>
					<Button
						shape="icon"
						aria-label={`${t("fileBrowser.sortBy", "Sort by")} ${sortBy()}`}
						variant="ghost"
						onClick={() => setSortDropdownOpen((v) => !v)}
						title={`${t("fileBrowser.sortBy", "Sort by")} ${sortBy()}`}
					>
						<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor">
							<path d="M1 2h14L9.5 8.5V13l-3 1.5V8.5z" />
						</svg>
					</Button>
					<Dropdown
						items={[
							{ id: "name", label: t("fileBrowser.sortName", "Name") },
							{ id: "date", label: t("fileBrowser.sortDate", "Date") },
						]}
						selected={sortBy()}
						visible={sortDropdownOpen()}
						onSelect={(id) => {
							setSortBy(id as SortMode);
							setSortDropdownOpen(false);
						}}
						onClose={() => setSortDropdownOpen(false)}
					/>
				</div>
			</div>

			{/* Content search status bar */}
			<Show when={searchMode() === "content" && searchQuery().trim().length >= 3}>
				<div
					class={cx(
						s.searchStatus,
						contentStats().truncated && s.searchStatusTruncated,
						contentSearching() && s.searchStatusSearching,
					)}
				>
					<Show
						when={contentSearching()}
						fallback={
							contentMatchCount() > 0
								? `${contentMatchCount()} match${contentMatchCount() !== 1 ? "es" : ""} in ${contentMatchGroups.length} file${contentMatchGroups.length !== 1 ? "s" : ""}${contentStats().truncated ? " (results limited)" : ""}${contentStats().filesSkipped > 0 ? ` \u00B7 ${contentStats().filesSkipped} skipped` : ""}`
								: "No matches"
						}
					>
						{"Searching\u2026"}
					</Show>
				</div>
			</Show>

			<div
				class={p.content}
				ref={contentRef}
				onScroll={(event) => {
					if (props.visible && !pendingReopenScroll) scroll = readScroll(event.currentTarget);
				}}
				onWheel={cancelReopenScroll}
				onTouchMove={cancelReopenScroll}
				onContextMenu={handleEmptyAreaContextMenu}
			>
				<Show when={loading() || (searching() && searchMode() === "filename")}>
					<div class={s.empty}>
						{searching() ? t("fileBrowser.searching", "Searching\u2026") : t("fileBrowser.loading", "Loading...")}
					</div>
				</Show>

				<Show when={error()}>
					<div class={cx(s.empty, s.error)}>
						{t("fileBrowser.error", "Error:")} {error()}
					</div>
				</Show>

				{/* Content search results */}
				<Show when={searchMode() === "content" && searchQuery().trim().length >= 3}>
					<Show when={!contentSearching() && contentMatchCount() === 0}>
						<div class={s.empty}>{t("fileBrowser.noMatches", "No matches")}</div>
					</Show>
					<For each={contentMatchGroups}>
						{(group) => (
							<div class={s.contentGroup}>
								<div
									class={s.contentGroupHeader}
									data-browser-row={`group:${group.path}`}
									onClick={() => {
										if (root() && group.matches.length > 0) {
											props.onFileOpen(root()!, group.path, group.matches[0].line_number);
										}
									}}
								>
									<span>{group.path}</span>
									<span class={s.contentGroupCount}>
										{group.matches.length} match{group.matches.length !== 1 ? "es" : ""}
									</span>
								</div>
								<For each={group.matches}>
									{(match) => (
										<div
											class={s.contentMatch}
											data-browser-row={`match:${match.path}:${match.line_number}:${match.match_start}`}
											onClick={() => {
												if (root()) {
													props.onFileOpen(root()!, match.path, match.line_number);
												}
											}}
										>
											<span class={s.contentMatchLine}>{match.line_number}</span>
											<span class={s.contentMatchText}>
												{match.match_start > 0 ? match.line_text.slice(0, match.match_start) : ""}
												<span class={s.contentMatchHighlight}>
													{match.line_text.slice(match.match_start, match.match_end)}
												</span>
												{match.match_end < match.line_text.length ? match.line_text.slice(match.match_end) : ""}
											</span>
										</div>
									)}
								</For>
							</div>
						)}
					</For>
				</Show>

				{/* Filename mode: directory listing or filename search results */}
				<Show when={searchMode() === "filename"}>
					{/* Tree view (only when no active search query) */}
					<Show when={viewMode() === "tree" && !searchQuery().trim()}>
						<Show when={!loading() && !error() && filteredEntries().length === 0}>
							<div class={s.empty}>
								{!root()
									? t("fileBrowser.noRepo", "No repository selected")
									: t("fileBrowser.emptyDir", "Empty directory")}
							</div>
						</Show>
						<Show when={!loading() && !error() && filteredEntries().length > 0}>
							<For each={filteredEntries()}>
								{(entry) => (
									<TreeNode
										entry={entry}
										depth={0}
										repoPath={root() ?? ""}
										fsRoot={root() ?? ""}
										activePath={activeFilePath()}
										expandedDirs={expandedDirs()}
										onToggleExpand={toggleExpand}
										onFileOpen={props.onFileOpen}
										onContextMenu={handleContextMenu}
										onPointerDragStart={handlePointerDragStart}
										childrenCache={treeCache()}
										onChildrenLoaded={onChildrenLoaded}
									/>
								)}
							</For>
						</Show>
					</Show>

					{/* Flat list view (default, or when searching) */}
					<Show when={viewMode() === "flat" || searchQuery().trim()}>
						{/* Go up entry when in a subdirectory and not searching — shown even when the
						    directory is empty so the user is never stranded without a way back. */}
						<Show
							when={
								!loading() &&
								!searching() &&
								!error() &&
								!searchQuery().trim() &&
								currentSubdir() !== "." &&
								currentSubdir() !== ""
							}
						>
							<div
								class={cx(s.entry, s.entryParent)}
								role="button"
								tabIndex={0}
								onClick={navigateUp}
								onKeyDown={onClickKeyDown(navigateUp)}
							>
								<span class={s.entryIcon}>
									<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor">
										<path d="M8 2L2 8l6 6V10h6V6H8V2z" />
									</svg>
								</span>
								<span class={s.entryName}>..</span>
							</div>
						</Show>

						<Show when={!loading() && !searching() && !error() && filteredEntries().length === 0}>
							<div class={s.empty}>
								{!root()
									? t("fileBrowser.noRepo", "No repository selected")
									: searchQuery()
										? t("fileBrowser.noMatches", "No matches")
										: t("fileBrowser.emptyDir", "Empty directory")}
							</div>
						</Show>

						<Show when={!loading() && !searching() && !error() && filteredEntries().length > 0}>
							<For each={filteredEntries()}>
								{(entry, index) => {
									const isSearch = !!searchQuery().trim();
									const absPath = () => (isAbsolutePath(entry.path) ? entry.path : joinPath(root() ?? "", entry.path));
									return (
										<div
											class={cx(
												s.entry,
												entry.is_dir && s.entryDir,
												selectedIndex() === index() && s.entrySelected,
												!entry.is_dir && entry.path === activeFilePath() && s.entryActive,
												entry.is_ignored && s.entryIgnored,
												clipboard()?.mode === "cut" &&
													clipboard()?.sourceRoot === root() &&
													clipboard()?.entry.path === entry.path &&
													s.entryCut,
											)}
											data-drop-target={entry.is_dir ? "folder" : undefined}
											data-browser-row={entry.path}
											data-abs-path={entry.is_dir ? absPath() : undefined}
											onPointerDown={(e) => handlePointerDragStart(absPath(), e)}
											onClick={() => {
												if (_ptrSuppressClick) return;
												setSelectedIndex(index());
												handleEntryClick(entry);
											}}
											onContextMenu={(e) => handleContextMenu(e, entry)}
										>
											<FileIcon
												name={entry.name}
												isDir={entry.is_dir}
												isLink={entry.symlink_target_kind !== undefined}
												class={s.entryIcon}
											/>
											<span class={s.entryName} title={fileTooltip(entry)}>
												{isSearch ? entry.path : entry.name}
												<Show when={entry.symlink_target_kind}>
													<span class={s.entryLink}>
														{entry.symlink_target_kind} link → {entry.symlink_target ?? "Target unavailable"}
													</span>
												</Show>
											</span>
											<Show when={entry.git_status}>
												<span class={cx(g.dot, getStatusClass(entry.git_status))} title={entry.git_status} />
											</Show>
											<Show when={!entry.is_dir && !entry.symlink_target_kind && entry.size > 0}>
												<span class={s.entrySize}>{formatSize(entry.size)}</span>
											</Show>
										</div>
									);
								}}
							</For>
						</Show>
					</Show>
				</Show>
			</div>

			{/* Context menu */}
			<ContextMenu
				items={contextEntry() ? getContextMenuItems(contextEntry()!) : getRootContextMenuItems()}
				x={contextMenu.position().x}
				y={contextMenu.position().y}
				visible={contextMenu.visible()}
				onClose={contextMenu.close}
			/>

			{/* Rename dialog */}
			<PromptDialog
				visible={renameDialogVisible()}
				title={t("fileBrowser.renameTitle", "Rename")}
				placeholder={t("fileBrowser.renamePlaceholder", "New name")}
				defaultValue={renameTarget()?.name || ""}
				confirmLabel={t("fileBrowser.renameConfirm", "Rename")}
				onClose={() => setRenameDialogVisible(false)}
				onConfirm={handleRenameConfirm}
			/>

			{/* Delete confirmation dialog */}
			<ConfirmDialog
				visible={deleteDialogVisible()}
				title={deleteTarget()?.is_dir ? "Delete Folder" : "Delete File"}
				message={`Permanently delete "${deleteTarget()?.name ?? ""}"${deleteTarget()?.is_dir ? " and all its contents" : ""}?`}
				confirmLabel="Delete"
				kind="warning"
				onClose={() => setDeleteDialogVisible(false)}
				onConfirm={confirmDelete}
			/>

			{/* Create new folder / file dialog */}
			<PromptDialog
				visible={createDialogVisible()}
				title={
					createKind() === "folder"
						? t("fileBrowser.newFolderTitle", "New Folder")
						: t("fileBrowser.newFileTitle", "New File")
				}
				placeholder={
					createKind() === "folder"
						? t("fileBrowser.newFolderPlaceholder", "Folder name")
						: t("fileBrowser.newFilePlaceholder", "File name")
				}
				confirmLabel={t("fileBrowser.create", "Create")}
				onClose={() => setCreateDialogVisible(false)}
				onConfirm={handleCreateConfirm}
			/>
		</div>
	);
};

export default FileBrowserPanel;
