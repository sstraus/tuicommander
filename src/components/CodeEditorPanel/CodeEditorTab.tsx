import { closeBrackets, closeBracketsKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import type { LanguageSupport } from "@codemirror/language";
import { bracketMatching, foldGutter, foldKeymap, indentOnInput } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { type Extension, Prec, StateEffect, StateField } from "@codemirror/state";
import {
	crosshairCursor,
	Decoration,
	type DecorationSet,
	drawSelection,
	dropCursor,
	EditorView,
	highlightActiveLine,
	highlightActiveLineGutter,
	highlightSpecialChars,
	keymap,
	lineNumbers,
	rectangularSelection,
	scrollPastEnd,
} from "@codemirror/view";
import { colorPicker } from "@replit/codemirror-css-color-picker";
import { createCodeMirror, createEditorReadonly } from "solid-codemirror";
import { type Component, createEffect, createMemo, createSignal, Match, on, onCleanup, Show, Switch } from "solid-js";
import { useFileBrowser } from "../../hooks/useFileBrowser";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { isMacOS } from "../../platform";
import { isScratchpadPath } from "../../services/scratchpad";
import { appLogger } from "../../stores/appLogger";
import { diffTabsStore } from "../../stores/diffTabs";
import { editorTabsStore } from "../../stores/editorTabs";
import { mdTabsStore } from "../../stores/mdTabs";
import { referencesStore } from "../../stores/references";
import { locateFile, repositoriesStore } from "../../stores/repositories";
import { settingsStore } from "../../stores/settings";
import { toastsStore } from "../../stores/toasts";
import { uiStore } from "../../stores/ui";
import { isTauri } from "../../transport";
import { copyPathToClipboard } from "../../utils/clipboard";
import { classifyFile, openFileAction } from "../../utils/filePreview";
import { handleOpenUrl } from "../../utils/openUrl";
import { type FilePage, PagedReadCancelled, readTextInPages } from "../../utils/pagedTextRead";
import { isAbsolutePath, joinPath, pathDirname } from "../../utils/pathUtils";
import { markPerf } from "../../utils/perfTrace";
import { ContextMenu, createContextMenu } from "../ContextMenu";
import e from "../shared/editor-header.module.css";
import { FilePathLabel } from "../shared/FilePathLabel";
import { createSearchVisibility } from "../shared/SearchBar";
import { Button } from "../ui/Button";
import s from "./CodeEditorTab.module.css";
import { EditorSearch } from "./EditorSearch";
import { editorLinkAt } from "./editorLinks";
import { navigateEditorTo } from "./editorNavigation";
import { type GutterChange, gitChangeGutter, setChangesEffect } from "./gitGutter";
import { type BlameLine, inlineBlame, setBlameEffect, setBlameEnabledEffect } from "./inlineBlame";
import { detectLanguage, editorWrapKind } from "./languageDetection";
import { SelectionActions } from "./SelectionActions";
import { searchOverview } from "./searchOverview";
import { codeEditorTheme } from "./theme";

export interface CodeEditorTabProps {
	id: string;
	repoPath: string;
	/** On-disk root for file I/O (worktree path when active, otherwise repoPath). */
	fsRoot?: string;
	filePath: string;
	initialLine?: number; // Line to select on first mount (1-based)
	initialCol?: number; // Column to select on first mount (1-based)
	externalEditable?: boolean; // External files start unlocked when true, locked (but unlockable) when false
	onClose?: () => void;
}

function wordAtCursor(view: EditorView): string | null {
	const range = wordRangeAt(view, view.state.selection.main.head);
	if (!range) return null;
	return view.state.doc.sliceString(range.from, range.to) || null;
}

/** Large document threshold: above it the editor shows plain text — no syntax
 *  highlighting, no git gutter, no inline blame. Each of those is per-line work
 *  on the main thread (a 23 MB JSON is 409k lines: 409k gutter markers, a Lezer
 *  parse of the whole document), which is what froze the webview for over a
 *  minute. Compared against the content's string length as a byte proxy. */
const LARGE_FILE_BYTES = 500 * 1024;

/** True when a document of `length` characters gets the plain-text treatment. */
export function isLargeDocument(length: number): boolean {
	return length > LARGE_FILE_BYTES;
}

/**
 * The file whose language support to load, or null when there is nothing to
 * highlight: no file, content not loaded yet, or a document too large to parse.
 * Keyed on the loaded content on purpose — deciding from the previous file's
 * content (what the editor held before the read resolved) let a 23 MB JSON
 * open with JSON highlighting because the guard saw an empty string.
 */
export function languageTarget(filePath: string, loading: boolean, length: number): string | null {
	if (!filePath || loading || isLargeDocument(length)) return null;
	return filePath;
}

/**
 * Install an externally loaded document (disk read, reload, agent edit) into a
 * live editor.
 *
 * NEVER dispatch the replacement as a transaction instead. `mapViewport` carries
 * the old viewport across the change, so the `{0, 0}` viewport of the empty
 * document the tab starts with becomes `{0, doc.length}`, and
 * `viewportIsAppropriate` accepts any viewport while the editor has not measured
 * as visible — which it has not, because the "Loading..." placeholder hides it
 * until the read resolves. CodeMirror then renders every line of the document:
 * 720k line elements and a minute-long main-thread block on a 23 MB file.
 *
 * `setState` builds a fresh ViewState whose viewport starts as the first screen
 * of the document. The new state is derived from the live one, so the extension
 * configuration — every compartment solid-codemirror appended, the gutter and
 * blame fields, the undo history — survives the swap.
 */
export function installDocument(view: EditorView, value: string): void {
	const doc = view.state.doc;
	// Length first: comparing a 23 MB document to itself must not stringify it.
	if (doc.length === value.length && doc.toString() === value) return;
	view.setState(view.state.update({ changes: { from: 0, to: doc.length, insert: value } }).state);
}

/** Past this size the editor still opens, but shows a non-blocking "may be slow"
 *  warning. Mirrors the backend's MAX_EDITOR_LARGE_FILE_SIZE hard cap (250 MB),
 *  above which the read is refused entirely. Compared against the content's
 *  string length as a byte proxy — same approximation as LARGE_FILE_BYTES. */
const WARN_FILE_BYTES = 100 * 1024 * 1024;

/** The backend's MAX_EDITOR_LARGE_FILE_SIZE: pages are refused above it too. */
const MAX_EDITOR_FILE_BYTES = 250 * 1024 * 1024;

/** On-disk (mtime, size) of an open file, as last seen. */
export interface DiskStat {
	modifiedAt: number;
	size: number;
}

/**
 * True when a file is unchanged on disk versus the last seen stat. Both mtime
 * AND size must match — size guards against truncate-rewrite saves that can
 * land within the same mtime tick.
 */
export function diskStatUnchanged(last: DiskStat | null, next: DiskStat): boolean {
	return last !== null && next.modifiedAt === last.modifiedAt && next.size === last.size;
}

// --- Cmd+Hover underline (VS Code-style go-to-definition hint) ---

export const setHoverLink = StateEffect.define<{ from: number; to: number } | null>();

const hoverLinkMark = Decoration.mark({ class: "cm-hover-link" });

export const hoverLinkField = StateField.define<DecorationSet>({
	create: () => Decoration.none,
	update(decos, tr) {
		for (const e of tr.effects) {
			if (e.is(setHoverLink)) {
				return e.value ? Decoration.set([hoverLinkMark.range(e.value.from, e.value.to)]) : Decoration.none;
			}
		}
		// Remap decoration positions through document edits — otherwise a stale hover
		// range (e.g. from a previous, larger file) survives a content swap and CodeMirror
		// throws "Position N is out of range" when mapping it against the new document.
		return tr.docChanged ? decos.map(tr.changes) : decos;
	},
	provide: (f) => EditorView.decorations.from(f),
});

const hoverLinkTheme = EditorView.baseTheme({
	".cm-hover-link": {
		textDecoration: "underline",
		cursor: "pointer",
		color: "var(--fg-link, #4fc1ff)",
	},
});

function wordRangeAt(view: EditorView, pos: number): { from: number; to: number } | null {
	const line = view.state.doc.lineAt(pos);
	const text = line.text;
	const col = pos - line.from;
	const wordChars = /[\w$]/;
	let start = col;
	let end = col;
	while (start > 0 && wordChars.test(text[start - 1])) start--;
	while (end < text.length && wordChars.test(text[end])) end++;
	if (start === end) return null;
	return { from: line.from + start, to: line.from + end };
}

function hoverLinkHandlers(): Extension {
	return EditorView.domEventHandlers({
		mousemove(event: MouseEvent, view: EditorView) {
			const modKey = isMacOS() ? event.metaKey : event.ctrlKey;
			if (!modKey) {
				if (view.state.field(hoverLinkField) !== Decoration.none) {
					view.dispatch({ effects: setHoverLink.of(null) });
				}
				return false;
			}
			const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
			if (pos === null) {
				view.dispatch({ effects: setHoverLink.of(null) });
				return false;
			}
			const line = view.state.doc.lineAt(pos);
			const link = editorLinkAt(line.text, pos - line.from);
			const range = link ? { from: line.from + link.from, to: line.from + link.to } : wordRangeAt(view, pos);
			view.dispatch({ effects: setHoverLink.of(range) });
			return false;
		},
		mouseleave(_event: MouseEvent, view: EditorView) {
			view.dispatch({ effects: setHoverLink.of(null) });
			return false;
		},
		keyup(event: KeyboardEvent, view: EditorView) {
			const modKey = isMacOS() ? "Meta" : "Control";
			if (event.key === modKey) {
				view.dispatch({ effects: setHoverLink.of(null) });
			}
			return false;
		},
	});
}

export const CodeEditorTab: Component<CodeEditorTabProps> = (props) => {
	const [langSupport, setLangSupport] = createSignal<LanguageSupport | null>(null);
	/** Signal for external content pushes (disk load/reload) — drives createEditorControlledValue */
	const [code, setCode] = createSignal("");
	/** Mutable ref tracking live editor value without triggering reactivity on every keystroke */
	const initialDraft = editorTabsStore.get(props.id)?.reloadDraft;
	let currentCode = initialDraft?.text ?? "";
	/** Last seen on-disk (mtime, size) — lets checkDiskContent skip the full read when unchanged */
	let lastStat: DiskStat | null = null;
	let loaded = false; // true once the current file was read: an empty file is loaded too
	const [savedContent, setSavedContent] = createSignal("");
	/** Plain-text mode for the loaded document (see LARGE_FILE_BYTES). */
	const largeDoc = createMemo(() => isLargeDocument(savedContent().length));
	const [loading, setLoading] = createSignal(true);
	const [error, setError] = createSignal<string | null>(null);
	/** A failed save: shown in a banner, never in place of the editor (its text is unsaved). */
	const [saveError, setSaveError] = createSignal<string | null>(null);
	/** True when the read failed because the file isn't valid UTF-8 text (binary/non-text file) */
	const [notDisplayable, setNotDisplayable] = createSignal(false);
	/** True when the backend refused the read because the file exceeds the editor size limit.
	 *  The whole file would otherwise cross IPC as one string and freeze the webview. */
	const [tooLarge, setTooLarge] = createSignal(false);
	/** True when the file opened but is large enough that the editor may be slow.
	 *  Non-blocking: the file is loaded normally; this only drives a warning banner. */
	const [largeFile, setLargeFile] = createSignal(false);
	const [isReadOnly, setIsReadOnly] = createSignal(false);
	const wrapKind = createMemo(() => editorWrapKind(props.filePath));
	const wrapEnabled = createMemo(() =>
		wrapKind() === "text" ? uiStore.state.editorWrapText : uiStore.state.editorWrapCode,
	);
	const toggleWrap = () => uiStore.setEditorWrap(wrapKind(), !wrapEnabled());
	/** True when the file changed on disk while editor has unsaved changes */
	const [diskConflict, setDiskConflict] = createSignal(false);
	/** Reactive dirty flag — only transitions on save/load, not every keystroke */
	const [dirty, setDirty] = createSignal(initialDraft !== undefined);
	/** Shared <SearchBar> overlay visibility (replaces CodeMirror's built-in panel) */
	const {
		visible: searchVisible,
		focusToken: searchFocusToken,
		open: openSearchBar,
		close: closeSearchBar,
	} = createSearchVisibility();

	// Expose openSearch to the global Cmd+F router (App.tsx findInTerminal) so the
	// shortcut works even when focus left the CodeMirror content (e.g. while
	// dragging the scrollbar). The CM `Mod-f` keymap only fires with focus inside.
	// save/isDirty let the close-tab flow persist unsaved changes (issue #104)
	// without reaching into this component's internal state.
	editorTabsStore.setHandle(props.id, {
		openSearch: () => openSearchBar(),
		save: () => handleSave(),
		isDirty: () => dirty(),
		goToPosition: (line: number, col?: number) => {
			const view = editorView();
			if (view) navigateEditorTo(view, line, col);
		},
	});
	onCleanup(() => editorTabsStore.clearHandle(props.id));
	/** Current symbol under cursor (for breadcrumb) */
	const [currentSymbol, setCurrentSymbol] = createSignal<string | null>(null);
	let outlineSymbols: { name: string; lineStart: number; lineEnd: number | null }[] = [];
	let outlineGeneration = 0;
	const contextMenu = createContextMenu();
	const fb = useFileBrowser();

	/** True when the file path is absolute (outside the repository) */
	const isExternal = () => isAbsolutePath(props.filePath);

	/** Filesystem root for disk I/O — worktree when active, otherwise canonical repoPath. */
	const fsRoot = () => props.fsRoot ?? props.repoPath;

	/** Absolute path on disk — external files are already absolute, internal ones join fsRoot. */
	const absPath = () => (isExternal() ? props.filePath : `${fsRoot()}/${props.filePath}`);

	/** On-disk (mtime, size) of the open file; null when it cannot be read (TCC-protected
	 *  path, deleted file, network mount), which makes the next disk check a full read. */
	const readStat = (): Promise<DiskStat | null> =>
		invoke<{ exists: boolean; modified_at: number; size: number }>("stat_path", { path: absPath() })
			.then((stat) => (stat.exists ? { modifiedAt: stat.modified_at, size: stat.size } : null))
			.catch(() => null);

	/** Guard: select initialLine only once on first file load */
	let didScrollToInitialLine = false;

	/**
	 * Read file content — uses the editor-specific commands, which allow a far
	 * larger file than the generic markdown/html/plugin readers (the editor keeps
	 * the doc in a CM6 rope and renders only the viewport). Internal vs external
	 * picks the right command.
	 */
	const readContent = async (): Promise<string> => {
		if (isExternal()) {
			return invoke<string>("read_editor_file_external", { path: props.filePath });
		}
		return invoke<string>("read_editor_file", { repoPath: fsRoot(), file: props.filePath });
	};

	// Sync dirty state to tab store for the tab bar indicator
	createEffect(() => {
		editorTabsStore.setDirty(props.id, dirty());
	});

	/** Bumped by every load and on unmount; a paged read stops once its generation is stale. */
	let loadGeneration = 0;
	onCleanup(() => loadGeneration++);
	/** True after the user loaded this file in pages; later re-reads use pages as well. */
	let pagedMode = false;
	/** Browser clients hit a whole-read cap below the editor ceiling; they may ask for pages. */
	const [pagesOffered, setPagesOffered] = createSignal(false);

	/** Read the file one bounded page at a time (explicit request from a browser client). */
	const readContentInPages = (generation: number): Promise<string> =>
		readTextInPages(
			(offset) =>
				isExternal()
					? invoke<FilePage>("read_editor_file_external_page", { path: props.filePath, offset })
					: invoke<FilePage>("read_editor_file_page", { repoPath: fsRoot(), file: props.filePath, offset }),
			{ isCancelled: () => generation !== loadGeneration },
		);

	/** Re-read in the mode the document was opened with. */
	const readCurrentContent = (): Promise<string> => (pagedMode ? readContentInPages(loadGeneration) : readContent());

	const loadFile = async (filePath: string, paged: boolean) => {
		const generation = ++loadGeneration;
		const draft = editorTabsStore.get(props.id)?.reloadDraft;
		pagedMode = paged;
		// Drop the previous file's baseline until the new one is read below.
		lastStat = null;
		loaded = false;
		setLoading(true);
		setError(null);
		setSaveError(null);
		setNotDisplayable(false);
		setTooLarge(false);
		setPagesOffered(false);
		setLargeFile(false);
		if (isExternal() && !props.externalEditable) setIsReadOnly(true);

		try {
			// Baseline the disk stat BEFORE the read: a write landing between the
			// two makes the content newer than the stat, so the next poll re-reads
			// and finds it equal. The other order would miss that write, and no
			// baseline at all re-read the whole file on the first 5s poll.
			lastStat = await readStat();
			const content = paged ? await readContentInPages(generation) : await readContent();
			if (generation !== loadGeneration) return;
			loaded = true;
			markPerf("editor.load", { file: filePath, length: content.length });
			currentCode = draft?.text ?? content;
			setCode(currentCode);
			setSavedContent(content === draft?.text ? content : (draft?.savedContent ?? content));
			setDirty(currentCode !== savedContent());
			if (currentCode === savedContent()) editorTabsStore.setReloadDraft(props.id, undefined);
			setDiskConflict(draft !== undefined && content !== draft.text && content !== draft.savedContent);
			// Large but under the hard cap: open as normal, warn it may be slow.
			setLargeFile(content.length > WARN_FILE_BYTES);

			// Select the requested position on the very first load only.
			if (props.initialLine !== undefined && !didScrollToInitialLine) {
				didScrollToInitialLine = true;
				const targetLine = props.initialLine;
				requestAnimationFrame(() => {
					const view = editorView();
					if (!view) return;
					navigateEditorTo(view, targetLine, props.initialCol);
				});
			}
		} catch (err) {
			if (err instanceof PagedReadCancelled || generation !== loadGeneration) return;
			const msg = String(err);
			// A non-UTF-8 read means the file is binary or otherwise not text.
			setNotDisplayable(/valid UTF-8/i.test(msg));
			// The backend refused an oversized file before reading (size guard).
			const refused = /too large/i.test(msg);
			setTooLarge(refused);
			// Desktop already reads up to the editor ceiling in one call; only a
			// browser client's whole read stops below it, so only it gets pages.
			// Above the editor ceiling pages are refused as well, so do not offer them.
			const pageable = lastStat === null || lastStat.size <= MAX_EDITOR_FILE_BYTES;
			setPagesOffered(refused && !paged && !isTauri() && pageable);
			setError(msg);
			currentCode = draft?.text ?? "";
			setCode(currentCode);
			setSavedContent(draft?.savedContent ?? "");
			setDirty(draft !== undefined);
		} finally {
			if (generation === loadGeneration) setLoading(false);
		}
	};

	// Load file content
	createEffect(
		on(
			() => [fsRoot(), props.filePath] as const,
			([_fsRoot, filePath]) => {
				if (filePath) void loadFile(filePath, false);
			},
		),
	);

	// Fetch outline symbols for breadcrumb (non-blocking)
	createEffect(
		on(
			() => [props.repoPath, props.filePath] as const,
			async ([repoPath, filePath]) => {
				if (!repoPath || !filePath) {
					outlineSymbols = [];
					setCurrentSymbol(null);
					return;
				}
				const gen = ++outlineGeneration;
				try {
					const symbols = await invoke<{ name: string; lineStart: number; lineEnd: number | null }[]>("mdkb_outline", {
						repoPath,
						filePath,
					});
					if (gen === outlineGeneration) outlineSymbols = symbols;
				} catch (err) {
					if (gen === outlineGeneration) outlineSymbols = [];
					appLogger.debug("editor", "mdkb_outline failed", err);
				}
			},
		),
	);

	/** Check disk content and reload or show conflict banner */
	const checkDiskContent = async () => {
		if (!loaded) return;
		try {
			// Cheap metadata probe first: if (mtime,size) is unchanged since the last
			// check there's nothing to do — avoids re-reading the whole file over IPC
			// on every 5s poll / git-revision bump. A null stat falls through to a
			// full read.
			const stat = await readStat();
			if (stat) {
				if (diskStatUnchanged(lastStat, stat)) return;
				lastStat = stat;
			}

			const diskContent = await readCurrentContent();
			if (diskContent === savedContent()) return;

			if (currentCode !== savedContent()) {
				setDiskConflict(true);
			} else {
				currentCode = diskContent;
				setCode(diskContent);
				setSavedContent(diskContent);
				setDirty(false);
			}
		} catch (err) {
			appLogger.debug("app", `checkDiskContent failed (file may be deleted): ${props.filePath}`, err);
		}
	};

	// Re-check file content on git changes (revision signal)
	createEffect(() => {
		const repoPath = props.repoPath;
		if (!repoPath || isExternal()) return;
		const rev = repositoriesStore.getRevision(repoPath);
		if (rev === 0 || !loaded) return;
		void checkDiskContent();
	});

	// Poll for file changes (agent edits, external tools).
	// 5s interval, skip while tab is hidden to avoid competing with terminal I/O.
	createEffect(() => {
		if (!props.filePath) return;
		const timer = setInterval(() => {
			if (document.visibilityState === "hidden") return;
			if (editorTabsStore.state.activeId !== props.id) return;
			void checkDiskContent();
		}, 5000);
		onCleanup(() => clearInterval(timer));
	});

	/** Reload content from disk, discarding local changes */
	const handleReloadFromDisk = async () => {
		try {
			const diskContent = await readCurrentContent();
			currentCode = diskContent;
			setCode(diskContent);
			setSavedContent(diskContent);
			setDirty(false);
			setDiskConflict(false);
		} catch (err) {
			appLogger.error("app", "Failed to reload file", err);
		}
	};

	/** Keep local changes, dismiss the conflict banner (next save will overwrite disk) */
	const handleKeepLocal = () => {
		setDiskConflict(false);
	};

	const { ref, editorView, createExtension } = createCodeMirror({
		onValueChange: (value) => {
			// Initialization installs a document while the loading pane owns input.
			if (loading()) return;
			currentCode = value;
			const nowDirty = value !== savedContent();
			editorTabsStore.setReloadDraft(props.id, nowDirty ? { text: value, savedContent: savedContent() } : undefined);
			if (nowDirty !== dirty()) setDirty(nowDirty);
		},
	});

	// Controlled value — sync external changes into the editor. Deliberately not
	// solid-codemirror's createEditorControlledValue: it dispatches the whole-document
	// replacement into the live view, which is the freeze installDocument avoids.
	createEffect(
		on(editorView, (view) => {
			if (!view) return;
			createEffect(on(code, (value) => installDocument(view, value)));
		}),
	);

	// Read-only mode
	createEditorReadonly(editorView, isReadOnly);

	// Focus the editor when this tab becomes the active one, so keyboard shortcuts
	// (Cmd+F, etc.) work immediately after clicking the tab — without the extra
	// click into the editor body that focusing the tab bar alone would require.
	createEffect(() => {
		if (editorTabsStore.state.activeId !== props.id) return;
		const view = editorView();
		if (!view) return;
		// Defer so the pane's `.active` class is applied (can't focus a hidden node).
		requestAnimationFrame(() => {
			if (editorTabsStore.state.activeId === props.id && !view.hasFocus) view.focus();
		});
	});

	// Git change markers in the gutter (VS Code-style) vs the committed version
	// (HEAD). Refreshes on save (savedContent change) and on repo revision bumps.
	// Worktree-aware: the diff runs in fsRoot(), the on-disk working dir.
	createEffect(() => {
		const view = editorView();
		const repoPath = props.repoPath;
		const rev = repoPath ? repositoriesStore.getRevision(repoPath) : 0;
		const saved = savedContent();
		void rev;
		if (!view) return;
		if (!repoPath || isExternal() || !saved) {
			view.dispatch({ effects: setChangesEffect([]) });
			return;
		}
		void (async () => {
			try {
				const changes = await invoke<GutterChange[]>("get_gutter_changes", {
					path: fsRoot(),
					file: props.filePath,
					scope: "head",
				});
				// The tab may have been swapped/closed during the await.
				if (editorView() !== view) return;
				markPerf("editor.gutter", { file: props.filePath, changes: changes.length });
				view.dispatch({ effects: setChangesEffect(changes) });
			} catch (err) {
				appLogger.debug("editor", "git gutter diff failed", { error: String(err) });
			}
		})();
	});

	// Inline git blame: toggle reactively from settings (off → no annotation).
	createEffect(() => {
		const view = editorView();
		if (!view) return;
		view.dispatch({ effects: setBlameEnabledEffect(settingsStore.state.inlineBlameEnabled) });
	});

	// Inline git blame: fetch HEAD blame on load/save/revision bump — the same
	// triggers as the gutter diff above, NEVER on cursor movement (the ViewPlugin
	// follows the cursor over already-loaded data). Skipped for external files,
	// when there's no repo, or when the feature is disabled.
	createEffect(() => {
		const view = editorView();
		const repoPath = props.repoPath;
		const rev = repoPath ? repositoriesStore.getRevision(repoPath) : 0;
		const saved = savedContent();
		const enabled = settingsStore.state.inlineBlameEnabled;
		void rev;
		if (!view) return;
		// Turning the feature off must drop what is on screen; the other paths
		// clear themselves with the document (see the gutter effect).
		if (!enabled) {
			view.dispatch({ effects: setBlameEffect([]) });
			return;
		}
		if (!repoPath || isExternal() || !saved || largeDoc()) return;
		void (async () => {
			try {
				const lines = await invoke<BlameLine[]>("get_file_blame", {
					path: fsRoot(),
					file: props.filePath,
				});
				// The tab may have been swapped/closed during the await.
				if (editorView() !== view) return;
				markPerf("editor.blame", { file: props.filePath, lines: lines.length });
				view.dispatch({ effects: setBlameEffect(lines) });
			} catch (err) {
				appLogger.debug("editor", "inline blame fetch failed", { error: String(err) });
			}
		})();
	});

	// Base extensions
	createExtension((): Extension => (wrapEnabled() ? EditorView.lineWrapping : []));
	createExtension(codeEditorTheme);
	createExtension(lineNumbers());
	createExtension(history());
	createExtension(foldGutter());
	createExtension(gitChangeGutter());
	createExtension(inlineBlame());
	createExtension(drawSelection());
	createExtension(highlightActiveLine());
	createExtension(highlightActiveLineGutter());
	createExtension(highlightSpecialChars());
	createExtension(dropCursor());
	createExtension(rectangularSelection());
	createExtension(crosshairCursor());
	createExtension(bracketMatching());
	createExtension(closeBrackets());
	createExtension(indentOnInput());
	createExtension(scrollPastEnd());
	createExtension(colorPicker);
	createExtension(
		keymap.of([
			...defaultKeymap,
			...historyKeymap,
			...foldKeymap,
			...closeBracketsKeymap,
			...searchKeymap,
			indentWithTab,
		]),
	);
	createExtension(search());
	createExtension(highlightSelectionMatches());
	createExtension(searchOverview());
	createExtension(
		Prec.high(
			EditorView.domEventHandlers({
				keydown(event) {
					if (event.code !== "KeyZ" || !event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
						return false;
					}
					event.preventDefault();
					event.stopPropagation();
					toggleWrap();
					return true;
				},
			}),
		),
	);
	// Open the shared <SearchBar> overlay instead of CodeMirror's built-in panel.
	// High precedence so these win over searchKeymap's Mod-f (openSearchPanel).
	createExtension(
		Prec.high(
			keymap.of([
				{
					key: "Mod-f",
					run: () => {
						openSearchBar();
						return true;
					},
				},
				{
					key: "Mod-Alt-f",
					run: () => {
						openSearchBar();
						return true;
					},
				},
				{
					key: "Escape",
					run: () => {
						if (!searchVisible()) return false;
						closeSearchBar();
						editorView()?.focus();
						return true;
					},
				},
			]),
		),
	);

	// Cmd+Hover underline (VS Code-style link hint)
	createExtension(hoverLinkField);
	createExtension(hoverLinkTheme);
	createExtension(hoverLinkHandlers());

	// Cmd+Click (Mac) / Ctrl+Click (other) opens links, then falls back to definitions.
	createExtension(
		EditorView.domEventHandlers({
			click(event: MouseEvent, view: EditorView) {
				const modKey = isMacOS() ? event.metaKey : event.ctrlKey;
				if (!modKey) return false;
				const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
				if (pos === null) return false;
				const line = view.state.doc.lineAt(pos);
				const col = pos - line.from;
				const link = editorLinkAt(line.text, col);
				if (link) {
					if (link.web) {
						handleOpenUrl(link.target);
					} else {
						const match = link.target.match(/:(\d+)(?::\d+)?$/);
						const targetLine = match ? Number(match[1]) : undefined;
						const cwd = isAbsolutePath(props.filePath)
							? pathDirname(props.filePath)
							: joinPath(fsRoot(), pathDirname(props.filePath));
						const resolve = (directory: string) =>
							invoke<{ absolute_path: string; is_directory: boolean } | null>("resolve_terminal_path", {
								cwd: directory,
								candidate: link.target,
							});
						void resolve(cwd)
							.then((result) => result ?? (fsRoot() !== cwd ? resolve(fsRoot()) : null))
							.then((result) => {
								if (!result) {
									toastsStore.add("File not found", link.target, "warn");
									return;
								}
								if (result.is_directory) {
									uiStore.setFileBrowserExternalRoot(result.absolute_path);
									uiStore.setFileBrowserPanelVisible(true);
									return;
								}
								const { repoPath, fsRoot: root, filePath } = locateFile(result.absolute_path);
								openFileAction(filePath, repoPath, root, targetLine);
							})
							.catch((error) => appLogger.debug("editor", "Link lookup failed", { error: String(error) }));
					}
					return true;
				}
				invoke<{ filePath: string; line: number } | null>("mdkb_goto_definition", {
					repoPath: props.repoPath,
					filePath: props.filePath,
					line: line.number,
					col,
				})
					.then((result) => {
						if (!result) return;
						openFileAction(result.filePath, props.repoPath, fsRoot(), result.line);
					})
					.catch((e) => appLogger.debug("editor", "go-to-definition failed", { error: String(e) }));
				return true;
			},
		}),
	);

	// Shift+F12 → find references for word under cursor
	createExtension(
		keymap.of([
			{
				key: "Shift-F12",
				run(view: EditorView) {
					const word = wordAtCursor(view);
					if (!word) return false;
					void referencesStore.findReferences(props.repoPath, fsRoot(), word);
					uiStore.setReferencesPanelVisible(true);
					return true;
				},
			},
		]),
	);

	// Reactive language extension
	createExtension((): Extension => langSupport() ?? []);

	// Update breadcrumb on cursor movement
	createExtension(
		EditorView.updateListener.of((update) => {
			if (!update.selectionSet || outlineSymbols.length === 0) return;
			const line = update.state.doc.lineAt(update.state.selection.main.head).number;
			let best: string | null = null;
			for (const sym of outlineSymbols) {
				if (line >= sym.lineStart && (sym.lineEnd === null || line <= sym.lineEnd)) {
					best = sym.name;
				}
			}
			setCurrentSymbol(best);
		}),
	);

	// Surface cursor position to the store for custom-launcher {line}/{column}
	// placeholders. Separate from the breadcrumb listener above, which short-
	// circuits when the file has no outline symbols.
	createExtension(
		EditorView.updateListener.of((update) => {
			if (!update.selectionSet) return;
			const head = update.state.selection.main.head;
			const line = update.state.doc.lineAt(head);
			editorTabsStore.setCursor(props.id, line.number, head - line.from + 1);
		}),
	);

	// Force CodeMirror to recalculate layout when the editor container resizes.
	// The container starts as display:none (.terminal-pane without .active),
	// so CodeMirror computes zero dimensions during initial mount. When the
	// container becomes visible (0→real size), ResizeObserver fires and we
	// tell CodeMirror to re-measure. We also re-measure when loading completes
	// (display:none → visible transition on the editor div itself).
	let editorDiv: HTMLDivElement | undefined;
	createEffect(() => {
		const view = editorView();
		if (!view || !editorDiv) return;
		const ro = new ResizeObserver(() => {
			// Use rAF to ensure the browser has completed the layout pass before
			// CodeMirror measures. Plain requestMeasure() can run too early after
			// a display:none → block transition.
			requestAnimationFrame(() => view.requestMeasure());
		});
		ro.observe(editorDiv);
		onCleanup(() => ro.disconnect());
	});

	// Load language support once the content is in: while a file loads the
	// editor is plain text, so the content lands without a parser attached and
	// the large-document decision is made on the document actually loaded.
	const langTarget = createMemo(() => languageTarget(props.filePath, loading(), savedContent().length));
	createEffect(
		on(langTarget, async (target) => {
			if (!target) {
				setLangSupport(null);
				return;
			}
			const lang = await detectLanguage(target);
			// Another file may have started loading during the import.
			if (target !== props.filePath || loading()) return;
			markPerf("editor.language", { file: target });
			setLangSupport(lang);
		}),
	);

	// Save handler
	const handleSave = async () => {
		if (!dirty() || isReadOnly()) return;
		// Snapshot: text typed while the write is in flight was not written.
		const content = currentCode;
		try {
			if (isExternal()) {
				await invoke("write_external_file", { path: props.filePath, content });
			} else {
				await fb.writeFile(fsRoot(), props.filePath, content);
			}
			setSavedContent(content);
			setDirty(currentCode !== content);
			setSaveError(null);
			// Notify revision-subscribed panels (e.g. MarkdownTab) that a file changed on disk
			if (props.repoPath) {
				repositoriesStore.bumpRevision(props.repoPath);
			}
		} catch (err) {
			appLogger.error("app", "Failed to save file", err);
			setSaveError(String(err));
		}
	};

	// Cmd+S save shortcut
	createEffect(() => {
		const handleKeydown = (e: KeyboardEvent) => {
			const isMeta = e.metaKey || e.ctrlKey;
			if (isMeta && e.key === "s") {
				// Only handle if this tab's container has focus
				const container = document.querySelector(`[data-editor-tab-id="${props.id}"]`);
				if (!container?.contains(document.activeElement)) return;

				e.preventDefault();
				void handleSave();
			}
		};

		document.addEventListener("keydown", handleKeydown);
		onCleanup(() => document.removeEventListener("keydown", handleKeydown));
	});

	return (
		<div class={s.tabContent} data-editor-tab-id={props.id}>
			<div
				class={e.header}
				onContextMenu={(ev) => {
					ev.preventDefault();
					contextMenu.open(ev);
				}}
			>
				<FilePathLabel path={props.filePath} fullPath={absPath()} />
				<Show when={currentSymbol()}>
					<span class={e.breadcrumb} title={currentSymbol()!}>
						<span class={e.breadcrumbSep}>{"›"}</span>
						{currentSymbol()}
					</span>
				</Show>
				<Show when={dirty()}>
					<span class={e.dirtyDot} title={t("codeEditor.unsaved", "Unsaved changes")} />
				</Show>
				<Show when={classifyFile(props.filePath) === "markdown"}>
					<Button
						class={e.btn}
						disabled={loading() || dirty()}
						onClick={() =>
							mdTabsStore.add(
								props.repoPath || editorTabsStore.get(props.id)?.openingRepoPath || "",
								props.filePath,
								fsRoot(),
							)
						}
						title={
							dirty()
								? t("codeEditor.saveBeforeMarkdown", "Save changes before opening the Markdown view")
								: t("codeEditor.openMarkdown", "Open rendered Markdown")
						}
					>
						<svg width="16" height="10" viewBox="0 0 208 128" fill="currentColor" aria-hidden="true">
							<rect x="5" y="5" width="198" height="118" rx="12" fill="none" stroke="currentColor" stroke-width="12" />
							<path d="M30 98V30h20l20 25 20-25h20v68h-20V59L70 84 50 59v39H30zm125 0l-30-33h20V30h20v35h20l-30 33z" />
						</svg>
						{t("codeEditor.markdown", "Markdown")}
					</Button>
				</Show>
				<Button
					class={e.btn}
					variant={wrapEnabled() ? "primary" : "secondary"}
					type="button"
					onClick={toggleWrap}
					aria-label={t("codeEditor.wrapLines", "Wrap lines")}
					aria-pressed={wrapEnabled()}
					title={`${t("codeEditor.wrapLines", "Wrap lines")} (Alt+Z)`}
				>
					<svg
						width="12"
						height="12"
						viewBox="0 0 16 16"
						fill="currentColor"
						stroke="currentColor"
						stroke-width="1.5"
						stroke-linecap="round"
						aria-hidden="true"
					>
						<path fill="none" d="M2 3h12M2 6h12M2 9h9a2 2 0 0 1 0 4H8m0 0 2-2m-2 2 2 2M2 13h3" />
					</svg>
					{t("codeEditor.wrapBtn", "Wrap")}
				</Button>
				<Button
					class={e.btn}
					onClick={() => setIsReadOnly((v) => !v)}
					title={isReadOnly() ? t("codeEditor.unlock", "Unlock editing") : t("codeEditor.lock", "Lock (read-only)")}
					aria-label={
						isReadOnly() ? t("codeEditor.unlock", "Unlock editing") : t("codeEditor.lock", "Lock (read-only)")
					}
				>
					{isReadOnly() ? (
						<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor">
							<path d="M8 1a3 3 0 0 0-3 3v3H4a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V8a1 1 0 0 0-1-1h-1V4a3 3 0 0 0-3-3zm1.5 6H6.5V4a1.5 1.5 0 0 1 3 0v3z" />
						</svg>
					) : (
						<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor">
							<path d="M8 1a3 3 0 0 1 3 3v1h.5a1.5 1.5 0 0 1 1.5 1.5V14a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6.5A1.5 1.5 0 0 1 4.5 5H5V4a3 3 0 0 1 3-3zm1.5 4V4a1.5 1.5 0 0 0-3 0v1h3z" />
						</svg>
					)}
					{isReadOnly() ? t("codeEditor.unlockBtn", "Unlock") : t("codeEditor.lockBtn", "Lock")}
				</Button>
				<Show when={!isExternal() && props.repoPath}>
					<Button
						class={e.btn}
						// Diff against fsRoot (the worktree) where the file actually lives and is
						// modified — props.repoPath is the canonical repo, so on a worktree git diff
						// would run in the wrong tree and report "No changes". (#67)
						onClick={() => diffTabsStore.add(fsRoot(), props.filePath, "M")}
						title={t("codeEditor.viewDiff", "View diff")}
						aria-label={t("codeEditor.viewDiff", "View diff")}
					>
						<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor">
							<path
								d="M2 3h5v1H2zm0 3h5v1H2zm0 3h4v1H2zm7-6h5v1H9zm0 3h5v1H9zm0 3h4v1H9zM7.5 1v14M.5 0v16"
								fill="none"
								stroke="currentColor"
								stroke-width="1"
								opacity="0.5"
							/>
							<path d="M4 12l-2 2 2 2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
							<path d="M12 12l2 2-2 2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
						</svg>
						{t("codeEditor.diffBtn", "Diff")}
					</Button>
				</Show>
				<Show when={!isReadOnly()}>
					<Button
						class={e.btn}
						onClick={handleSave}
						disabled={!dirty()}
						data-ready={dirty() ? "true" : undefined}
						title={`${t("codeEditor.save", "Save")} (${"\u2318"}S)`}
					>
						<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor">
							<path d="M13.354 1.146a.5.5 0 0 1 .146.354v12a1.5 1.5 0 0 1-1.5 1.5h-8A1.5 1.5 0 0 1 2.5 13.5v-11A1.5 1.5 0 0 1 4 1h8.5a.5.5 0 0 1 .354.146L13.354 1.146zM4 2.5a.5.5 0 0 0-.5.5v10.5a.5.5 0 0 0 .5.5h1V10a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v4h1a.5.5 0 0 0 .5-.5V2.207L11.793 2H11v2.5A1.5 1.5 0 0 1 9.5 6h-3A1.5 1.5 0 0 1 5 4.5V2H4zm2 0v2.5a.5.5 0 0 0 .5.5h3a.5.5 0 0 0 .5-.5V2H6zm0 8v4h4v-4H6z" />
						</svg>
						{t("codeEditor.save", "Save")}
					</Button>
				</Show>
			</div>

			<Show when={diskConflict()}>
				<div class={s.conflictBanner}>
					<span>{t("codeEditor.fileChanged", "File changed on disk.")}</span>
					<Button class={e.btn} onClick={handleReloadFromDisk}>
						{t("codeEditor.reload", "Reload")}
					</Button>
					<Button class={e.btn} onClick={handleKeepLocal}>
						{t("codeEditor.keepMine", "Keep mine")}
					</Button>
				</div>
			</Show>

			<Show when={saveError()}>
				<div class={s.conflictBanner} role="alert">
					<span>
						{t("codeEditor.saveFailed", "Save failed:")} {saveError()}
					</span>
					<Button class={e.btn} onClick={() => setSaveError(null)}>
						{t("codeEditor.dismiss", "Dismiss")}
					</Button>
				</div>
			</Show>

			<Show when={largeFile()}>
				<div class={s.conflictBanner}>
					<span>{t("codeEditor.largeFileWarning", "Large file — editing may be slow.")}</span>
					<Button class={e.btn} onClick={() => setLargeFile(false)}>
						{t("codeEditor.dismiss", "Dismiss")}
					</Button>
				</div>
			</Show>

			<Show when={loading()}>
				<div class={s.empty}>{t("codeEditor.loading", "Loading...")}</div>
			</Show>

			<Show when={error()}>
				<Switch
					fallback={
						<div class={s.empty} style={{ color: "var(--error)" }}>
							{t("codeEditor.error", "Error:")} {error()}
						</div>
					}
				>
					<Match when={tooLarge()}>
						<div class={s.notice}>
							<svg class={s.noticeIcon} width="48" height="48" viewBox="0 0 16 16" fill="currentColor">
								<path d="M9.5 1H4a1.5 1.5 0 0 0-1.5 1.5v11A1.5 1.5 0 0 0 4 15h8a1.5 1.5 0 0 0 1.5-1.5V5L9.5 1zM9 2.5 12.5 6H9.5A.5.5 0 0 1 9 5.5V2.5zM5 8.5h6v1H5v-1zm0 2.5h6v1H5v-1zm0-5h2v1H5v-1z" />
							</svg>
							<div class={s.noticeTitle}>{t("codeEditor.tooLargeTitle", "File too large to open")}</div>
							<div class={s.noticeSub}>{error()}</div>
							<Show when={pagesOffered()}>
								<Button class={e.btn} onClick={() => void loadFile(props.filePath, true)}>
									{t("codeEditor.loadInPages", "Load in pages")}
								</Button>
							</Show>
						</div>
					</Match>
					<Match when={notDisplayable()}>
						<div class={s.notice}>
							<svg class={s.noticeIcon} width="48" height="48" viewBox="0 0 16 16" fill="currentColor">
								<path d="M9.5 1H4a1.5 1.5 0 0 0-1.5 1.5v11A1.5 1.5 0 0 0 4 15h8a1.5 1.5 0 0 0 1.5-1.5V5L9.5 1zM9 2.5 12.5 6H9.5A.5.5 0 0 1 9 5.5V2.5zM5 8.5h6v1H5v-1zm0 2.5h6v1H5v-1zm0-5h2v1H5v-1z" />
							</svg>
							<div class={s.noticeTitle}>{t("codeEditor.notDisplayableTitle", "This file can't be displayed")}</div>
							<div class={s.noticeSub}>
								{t("codeEditor.notDisplayableSub", "It looks like a binary or non-text file.")}
							</div>
						</div>
					</Match>
				</Switch>
			</Show>

			{/* Always mount the editor div so solid-codemirror's ref callback fires during
          initial component mount. Wrapping in <Show> defers the ref, causing onMount
          inside createCodeMirror to never fire in production builds — the editorView
          signal stays undefined and content/extensions are never applied.
          The relative wrapper anchors the shared <SearchBar> overlay to the editor
          area (below the header). */}
			<div class={s.editorArea}>
				<div
					class={s.editorContent}
					ref={(el) => {
						editorDiv = el;
						ref(el);
					}}
					style={{
						display: loading() || error() ? "none" : undefined,
						"font-size": `${editorTabsStore.state.tabs[props.id]?.fontSize ?? settingsStore.state.defaultFontSize}px`,
					}}
				/>
				<Show when={isExternal() && isScratchpadPath(props.filePath)}>
					<SelectionActions view={editorView()} />
				</Show>
				<EditorSearch
					visible={searchVisible()}
					focusToken={searchFocusToken()}
					view={editorView()}
					editable={!isReadOnly()}
					onClose={() => {
						closeSearchBar();
						editorView()?.focus();
					}}
				/>
			</div>

			<ContextMenu
				items={[
					{
						label: t("codeEditor.copyPath", "Copy Path"),
						action: () => copyPathToClipboard(absPath()),
					},
					{
						label: "Find References (Shift+F12)",
						action: () => {
							const view = editorView();
							if (!view) return;
							const word = wordAtCursor(view);
							if (!word) return;
							void referencesStore.findReferences(props.repoPath, fsRoot(), word);
							uiStore.setReferencesPanelVisible(true);
						},
					},
				]}
				x={contextMenu.position().x}
				y={contextMenu.position().y}
				visible={contextMenu.visible()}
				onClose={contextMenu.close}
			/>
		</div>
	);
};

export default CodeEditorTab;
