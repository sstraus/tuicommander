import { type Component, createEffect, createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { useSmartPrompts } from "../../hooks/useSmartPrompts";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { isDiffStatus } from "../../stores/diffTabs";
import { promptLibraryStore } from "../../stores/promptLibrary";
import { repositoriesStore } from "../../stores/repositories";
import { toastsStore } from "../../stores/toasts";
import { cx, globToRegex } from "../../utils";
import { onClickKeyDown } from "../../utils/a11y";
import { joinPath } from "../../utils/pathUtils";
import { fileContextSmartMenuItem } from "../../utils/promptContext";
import { ConfirmDialog } from "../ConfirmDialog";
import { ContextMenu, type ContextMenuItem, createContextMenu } from "../ContextMenu";
import { SmartButtonStrip } from "../SmartButtonStrip/SmartButtonStrip";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { Textarea } from "../ui/Textarea";
import s from "./ChangesTab.module.css";
import type { OpenDiffFn } from "./GitPanel";
import type { CommitLogEntry, WorkingTreeStatus } from "./types";

/** Unified file entry for rendering */
interface FileEntry {
	path: string;
	status: string;
	additions: number;
	deletions: number;
}

export interface ChangesTabProps {
	onRetainChange?: (retain: boolean) => void;
	repoPath: string | null;
	/** Repo key for store operations (getRevision). Falls back to repoPath. */
	storeRepoPath?: string | null;
	onFileSelect?: (path: string) => void;
	onOpenDiff: OpenDiffFn;
}

// SVG icons as inline components (monochrome, fill="currentColor")
const StageIcon = () => (
	<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor">
		<path d="M8 15a.5.5 0 0 1-.5-.5V7.707L5.354 9.854a.5.5 0 1 1-.708-.708l3-3a.5.5 0 0 1 .708 0l3 3a.5.5 0 0 1-.708.708L8.5 7.707V14.5A.5.5 0 0 1 8 15zM2 2.5a.5.5 0 0 1 .5-.5h11a.5.5 0 0 1 0 1h-11a.5.5 0 0 1-.5-.5z" />
	</svg>
);

const UnstageIcon = () => (
	<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor">
		<path d="M8 1a.5.5 0 0 1 .5.5v6.793l2.146-2.147a.5.5 0 0 1 .708.708l-3 3a.5.5 0 0 1-.708 0l-3-3a.5.5 0 1 1 .708-.708L7.5 8.293V1.5A.5.5 0 0 1 8 1zM2 13.5a.5.5 0 0 1 .5-.5h11a.5.5 0 0 1 0 1h-11a.5.5 0 0 1-.5-.5z" />
	</svg>
);

const DiffIcon = () => (
	<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor">
		<path d="M2 3.5A1.5 1.5 0 0 1 3.5 2h9A1.5 1.5 0 0 1 14 3.5v9a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 12.5v-9zM3.5 3a.5.5 0 0 0-.5.5v9a.5.5 0 0 0 .5.5h9a.5.5 0 0 0 .5-.5v-9a.5.5 0 0 0-.5-.5h-9z" />
		<path d="M8 5a.5.5 0 0 1 .5.5v2h2a.5.5 0 0 1 0 1h-2v2a.5.5 0 0 1-1 0v-2h-2a.5.5 0 0 1 0-1h2v-2A.5.5 0 0 1 8 5z" />
	</svg>
);

const DiscardIcon = () => (
	<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor">
		<path d="M4.646 4.646a.5.5 0 0 1 .708 0L8 7.293l2.646-2.647a.5.5 0 0 1 .708.708L8.707 8l2.647 2.646a.5.5 0 0 1-.708.708L8 8.707l-2.646 2.647a.5.5 0 0 1-.708-.708L7.293 8 4.646 5.354a.5.5 0 0 1 0-.708z" />
	</svg>
);

const CheckIcon = () => (
	<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor">
		<path d="M13.78 4.22a.75.75 0 0 1 0 1.06l-7.25 7.25a.75.75 0 0 1-1.06 0L2.22 9.28a.75.75 0 0 1 1.06-1.06L6 10.94l6.72-6.72a.75.75 0 0 1 1.06 0z" />
	</svg>
);

const SparkleIcon = () => (
	<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor">
		<path d="M8 0l1.5 4.5L14 6l-4.5 1.5L8 12 6.5 7.5 2 6l4.5-1.5L8 0zm4 9l.75 2.25L15 12l-2.25.75L12 15l-.75-2.25L9 12l2.25-.75L12 9z" />
	</svg>
);

/** Map status code to CSS class */
function statusClass(status: string): string {
	switch (status) {
		case "M":
			return s.statusM;
		case "A":
			return s.statusA;
		case "D":
			return s.statusD;
		case "R":
			return s.statusR;
		case "?":
			return s.statusUntracked;
		default:
			return s.statusUntracked;
	}
}

/** Split path into directory and basename, handling both `/` and `\`. */
function splitPath(filePath: string): { dir: string; base: string } {
	const lastSep = Math.max(filePath.lastIndexOf("/"), filePath.lastIndexOf("\\"));
	if (lastSep === -1) return { dir: "", base: filePath };
	return { dir: filePath.slice(0, lastSep + 1), base: filePath.slice(lastSep + 1) };
}

/**
 * True for collapsed untracked-directory entries. `git status` (without
 * `--untracked-files=all`) reports a wholly-untracked directory as a single
 * trailing-slash path (e.g. `providers/`) — that's not a file, so it has no
 * diff. Until the backend expands these into individual files, treat them as
 * non-diffable so a plain click doesn't open an empty "No changes" tab.
 */
export function isDirEntry(filePath: string): boolean {
	return filePath.endsWith("/") || filePath.endsWith("\\");
}

export const ChangesTab: Component<ChangesTabProps> = (props) => {
	const [staged, setStaged] = createSignal<FileEntry[]>([]);
	const [unstaged, setUnstaged] = createSignal<FileEntry[]>([]);
	const [stagedExpanded, setStagedExpanded] = createSignal(true);
	const [unstagedExpanded, setUnstagedExpanded] = createSignal(true);
	const [confirmDiscard, setConfirmDiscard] = createSignal<FileEntry | null>(null);
	const [confirmDiscardAll, setConfirmDiscardAll] = createSignal(false);
	const [focusedIndex, setFocusedIndex] = createSignal(-1);
	const [filterQuery, setFilterQuery] = createSignal("");
	// Multi-select: tracks selected file paths with their section
	const [selectedKeys, setSelectedKeys] = createSignal<Set<string>>(new Set());
	let lastClickedIndex = -1; // anchor for shift-click range select
	const ctxMenu = createContextMenu();
	const [ctxMenuItems, setCtxMenuItems] = createSignal<ContextMenuItem[]>([]);
	/** Repo key for store operations (revision tracking). May differ from repoPath in worktrees. */
	const storeKey = () => props.storeRepoPath || props.repoPath;

	/** Filtered staged files (glob wildcard support) */
	const filteredStaged = createMemo(() => {
		const q = filterQuery().trim();
		if (!q) return staged();
		const re = globToRegex(q);
		return staged().filter((f) => re.test(f.path));
	});

	/** Filtered unstaged files (glob wildcard support) */
	const filteredUnstaged = createMemo(() => {
		const q = filterQuery().trim();
		if (!q) return unstaged();
		const re = globToRegex(q);
		return unstaged().filter((f) => re.test(f.path));
	});

	// Commit section signals
	const [commitMsg, setCommitMsg] = createSignal("");
	const [isAmend, setIsAmend] = createSignal(false);
	const [committing, setCommitting] = createSignal(false);
	const [commitError, setCommitError] = createSignal<string | null>(null);
	const [commitSuccess, setCommitSuccess] = createSignal(false);
	// Stores the user-typed message when switching to amend mode
	let savedDraftMsg = "";
	let successTimeout: ReturnType<typeof setTimeout> | undefined;

	const smartPrompts = useSmartPrompts();
	const { canExecute: canExecPrompt, executeSmartPrompt } = smartPrompts;
	const [generating, setGenerating] = createSignal(false);
	let generateGeneration = 0;
	createEffect(() =>
		props.onRetainChange?.(
			Boolean(commitMsg() || isAmend() || committing() || generating() || confirmDiscard() || confirmDiscardAll()),
		),
	);
	onCleanup(() => props.onRetainChange?.(false));

	// Listen for generated commit messages from headless smart prompts
	const handleCommitMsg = (e: Event) => {
		const detail = (e as CustomEvent<string>).detail;
		if (detail) {
			setCommitMsg(detail.trim());
		}
	};
	window.addEventListener("smart-prompt:commit-message", handleCommitMsg);

	onCleanup(() => {
		if (successTimeout) clearTimeout(successTimeout);
		window.removeEventListener("smart-prompt:commit-message", handleCommitMsg);
	});

	const [statusError, setStatusError] = createSignal<string | null>(null);

	// Fetch working tree status on mount and revision changes
	createEffect(() => {
		const repoPath = props.repoPath;
		if (!repoPath) {
			setStaged([]);
			setUnstaged([]);
			return;
		}

		// Subscribe to revision changes
		void repositoriesStore.getRevision(storeKey() || repoPath);
		setStatusError(null);

		// Plain directories have no git index — asking would fail on every revision bump.
		if (!repositoriesStore.isGitRepo(storeKey() || repoPath)) {
			setStaged([]);
			setUnstaged([]);
			return;
		}

		let cancelled = false;
		onCleanup(() => {
			cancelled = true;
		});

		invoke<WorkingTreeStatus>("get_working_tree_status", { path: repoPath })
			.then((status) => {
				if (cancelled) return;
				setStaged(
					status.staged.map((e) => ({
						path: e.path,
						status: e.status,
						additions: e.additions ?? 0,
						deletions: e.deletions ?? 0,
					})),
				);

				// Combine unstaged (tracked changes) and untracked into one list
				const combined: FileEntry[] = [
					...status.unstaged.map((e) => ({
						path: e.path,
						status: e.status,
						additions: e.additions ?? 0,
						deletions: e.deletions ?? 0,
					})),
					...status.untracked.map((p) => ({ path: p, status: "?", additions: 0, deletions: 0 })),
				];
				setUnstaged(combined);
			})
			.catch((err) => {
				if (cancelled) return;
				appLogger.error("git", "Failed to get working tree status", err);
				setStaged([]);
				setUnstaged([]);
				setStatusError(String(err));
			});
	});

	// --- Actions ---

	async function stageFile(filePath: string) {
		if (!props.repoPath) return;
		try {
			await invoke("git_stage_files", { path: props.repoPath, files: [filePath] });
		} catch (err) {
			appLogger.error("git", `Failed to stage ${filePath}`, err);
			toastsStore.add("Stage failed", `Could not stage "${filePath}": ${String(err)}`, "error", true);
		}
	}

	async function unstageFile(filePath: string) {
		if (!props.repoPath) return;
		try {
			await invoke("git_unstage_files", { path: props.repoPath, files: [filePath] });
		} catch (err) {
			appLogger.error("git", `Failed to unstage ${filePath}`, err);
			toastsStore.add("Unstage failed", `Could not unstage "${filePath}": ${String(err)}`, "error", true);
		}
	}

	async function discardFile(filePath: string) {
		if (!props.repoPath) return;
		try {
			await invoke("git_discard_files", { path: props.repoPath, files: [filePath] });
			// git restore only touches the working tree (not .git/index) for tracked
			// modified files, so repo_watcher routes via WORKING_TREE_DEBOUNCE
			// (1500ms) instead of GIT_STATE_DEBOUNCE (500ms). Bump revision so the
			// UI updates immediately. (#1378-ce1c)
			repositoriesStore.bumpRevision(props.repoPath);
		} catch (err) {
			appLogger.error("git", `Failed to discard ${filePath}`, err);
			toastsStore.add("Discard failed", `Could not discard "${filePath}": ${String(err)}`, "error", true);
		}
	}

	async function stageAll() {
		if (!props.repoPath) return;
		const files = unstaged().map((f) => f.path);
		if (files.length === 0) return;
		try {
			await invoke("git_stage_files", { path: props.repoPath, files });
		} catch (err) {
			appLogger.error("git", "Failed to stage all files", err);
			toastsStore.add("Stage failed", `Could not stage all files: ${String(err)}`, "error", true);
		}
	}

	async function unstageAll() {
		if (!props.repoPath) return;
		const files = staged().map((f) => f.path);
		if (files.length === 0) return;
		try {
			await invoke("git_unstage_files", { path: props.repoPath, files });
		} catch (err) {
			appLogger.error("git", "Failed to unstage all files", err);
			toastsStore.add("Unstage failed", `Could not unstage all files: ${String(err)}`, "error", true);
		}
	}

	async function discardAll() {
		if (!props.repoPath) return;
		// Only discard tracked modified files, not untracked
		const files = unstaged()
			.filter((f) => f.status !== "?")
			.map((f) => f.path);
		if (files.length === 0) return;
		try {
			await invoke("git_discard_files", { path: props.repoPath, files });
			repositoriesStore.bumpRevision(props.repoPath); // see discardFile (#1378-ce1c)
		} catch (err) {
			appLogger.error("git", "Failed to discard all files", err);
			toastsStore.add("Discard failed", `Could not discard all files: ${String(err)}`, "error", true);
		}
	}

	function openDiff(file: FileEntry, section: "staged" | "unstaged") {
		if (!props.repoPath || !isDiffStatus(file.status) || isDirEntry(file.path)) return;
		props.onOpenDiff(
			props.repoPath,
			file.path,
			file.status,
			section === "staged" ? "staged" : undefined,
			file.status === "?" || undefined,
		);
	}

	// --- Multi-select helpers ---

	/** Unique key for a file entry (section:path) to distinguish staged vs unstaged */
	const makeKey = (section: "staged" | "unstaged", path: string) => `${section}:${path}`;

	function handleFileClick(e: MouseEvent, flatIndex: number, section: "staged" | "unstaged", file: FileEntry) {
		const key = makeKey(section, file.path);
		const files = visibleFiles();

		if (e.shiftKey && lastClickedIndex >= 0) {
			// Range select: from lastClickedIndex to flatIndex
			const start = Math.min(lastClickedIndex, flatIndex);
			const end = Math.max(lastClickedIndex, flatIndex);
			const next = new Set(selectedKeys());
			for (let i = start; i <= end; i++) {
				if (i < files.length) next.add(makeKey(files[i].section, files[i].file.path));
			}
			setSelectedKeys(next);
		} else if (e.metaKey || e.ctrlKey) {
			// Toggle select
			const next = new Set(selectedKeys());
			if (next.has(key)) next.delete(key);
			else next.add(key);
			setSelectedKeys(next);
			lastClickedIndex = flatIndex;
		} else {
			// Single select
			setSelectedKeys(new Set([key]));
			lastClickedIndex = flatIndex;
		}
		setFocusedIndex(flatIndex);
	}

	/** Get selected files for a given section */
	function getSelectedInSection(section: "staged" | "unstaged"): string[] {
		const prefix = `${section}:`;
		return [...selectedKeys()].filter((k) => k.startsWith(prefix)).map((k) => k.slice(prefix.length));
	}

	async function stageSelected() {
		if (!props.repoPath) return;
		const files = getSelectedInSection("unstaged");
		if (files.length === 0) return;
		try {
			await invoke("git_stage_files", { path: props.repoPath, files });
			setSelectedKeys(new Set<string>());
		} catch (err) {
			appLogger.error("git", "Failed to stage selected files", err);
			toastsStore.add("Stage failed", `Could not stage selected files: ${String(err)}`, "error", true);
		}
	}

	async function unstageSelected() {
		if (!props.repoPath) return;
		const files = getSelectedInSection("staged");
		if (files.length === 0) return;
		try {
			await invoke("git_unstage_files", { path: props.repoPath, files });
			setSelectedKeys(new Set<string>());
		} catch (err) {
			appLogger.error("git", "Failed to unstage selected files", err);
			toastsStore.add("Unstage failed", `Could not unstage selected files: ${String(err)}`, "error", true);
		}
	}

	async function discardSelected() {
		if (!props.repoPath) return;
		const files = getSelectedInSection("unstaged").filter((p) => {
			const entry = unstaged().find((f) => f.path === p);
			return entry && entry.status !== "?"; // Only discard tracked files
		});
		if (files.length === 0) return;
		try {
			await invoke("git_discard_files", { path: props.repoPath, files });
			setSelectedKeys(new Set<string>());
			repositoriesStore.bumpRevision(props.repoPath); // see discardFile (#1378-ce1c)
		} catch (err) {
			appLogger.error("git", "Failed to discard selected files", err);
			toastsStore.add("Discard failed", `Could not discard selected files: ${String(err)}`, "error", true);
		}
	}

	function buildContextMenuItems(section: "staged" | "unstaged", file: FileEntry): ContextMenuItem[] {
		const sel = selectedKeys();
		const key = makeKey(section, file.path);
		// If right-clicked file is not in selection, select only it
		const effectiveSelection = sel.has(key) ? sel : new Set([key]);
		const stagedPaths = [...effectiveSelection].filter((k) => k.startsWith("staged:"));
		const unstagedPaths = [...effectiveSelection].filter((k) => k.startsWith("unstaged:"));
		const items: ContextMenuItem[] = [];

		if (unstagedPaths.length > 0) {
			const count = unstagedPaths.length;
			items.push({
				label: count > 1 ? `Stage ${count} files` : "Stage",
				shortcut: "Space",
				action: () => {
					if (!sel.has(key)) setSelectedKeys(new Set<string>([key]));
					stageSelected();
				},
			});
		}
		if (stagedPaths.length > 0) {
			const count = stagedPaths.length;
			items.push({
				label: count > 1 ? `Unstage ${count} files` : "Unstage",
				shortcut: "Space",
				action: () => {
					if (!sel.has(key)) setSelectedKeys(new Set<string>([key]));
					unstageSelected();
				},
			});
		}
		if (isDiffStatus(file.status) && !isDirEntry(file.path)) {
			items.push({ label: "View Diff", shortcut: "Enter", action: () => openDiff(file, section) });
		}
		if (unstagedPaths.length > 0) {
			const trackable = unstagedPaths.filter((k) => {
				const p = k.slice("unstaged:".length);
				const entry = unstaged().find((f) => f.path === p);
				return entry && entry.status !== "?";
			});
			if (trackable.length > 0) {
				items.push({ separator: true, label: "", action: () => {} });
				items.push({
					label: trackable.length > 1 ? `Discard ${trackable.length} files` : "Discard changes",
					shortcut: "⌫",
					action: () => {
						if (!sel.has(key)) setSelectedKeys(new Set<string>([key]));
						if (trackable.length === 1) {
							setConfirmDiscard(unstaged().find((f) => f.path === trackable[0].slice("unstaged:".length)) ?? null);
						} else {
							discardSelected();
						}
					},
				});
			}
		}

		// Add to .gitignore
		if (effectiveSelection.size === 1) {
			items.push({ separator: true, label: "", action: () => {} });
			items.push({
				label: "Add to .gitignore",
				action: async () => {
					if (!props.repoPath) return;
					try {
						await invoke("add_to_gitignore", { repoPath: props.repoPath, pattern: file.path });
					} catch (err) {
						appLogger.error("git", "Failed to add to .gitignore", err);
					}
				},
			});
		}

		// Smart prompts with placement="file-context" — only when right-clicked a single file.
		if (effectiveSelection.size === 1) {
			const repoRoot = props.repoPath;
			const abs = repoRoot ? joinPath(repoRoot, file.path) : file.path;
			const smartItem = fileContextSmartMenuItem({ absPath: abs, repoRoot, isDir: false }, smartPrompts, {
				separator: true,
			});
			if (smartItem) items.push(smartItem);
		}

		return items;
	}

	function handleContextMenu(e: MouseEvent, flatIndex: number, section: "staged" | "unstaged", file: FileEntry) {
		e.preventDefault();
		e.stopPropagation();
		// If the right-clicked file is not selected, select only it
		const key = makeKey(section, file.path);
		if (!selectedKeys().has(key)) {
			setSelectedKeys(new Set([key]));
			lastClickedIndex = flatIndex;
		}
		setFocusedIndex(flatIndex);
		setCtxMenuItems(buildContextMenuItems(section, file));
		ctxMenu.open(e);
	}

	async function generateCommitMsg() {
		const prompt = promptLibraryStore.getSmartByPlacement("git-changes").find((p) => p.id === "smart-commit-msg");
		if (!prompt) return;
		const check = canExecPrompt(prompt);
		if (!check.ok) {
			setCommitError(check.reason ?? "Cannot generate commit message");
			return;
		}
		setCommitError(null);
		setGenerating(true);
		const gen = ++generateGeneration;
		try {
			const result = await executeSmartPrompt(prompt);
			if (gen !== generateGeneration) return;
			if (!result.ok) setCommitError(result.reason ?? "Failed to generate commit message");
		} catch (err) {
			if (gen !== generateGeneration) return;
			setCommitError(String(err));
		} finally {
			if (gen === generateGeneration) setGenerating(false);
		}
	}

	function cancelGenerate() {
		generateGeneration++;
		setGenerating(false);
		setCommitError(null);
	}

	async function doCommit() {
		const repoPath = props.repoPath;
		if (!repoPath) return;
		const msg = commitMsg().trim();
		if (!msg && !isAmend()) return;
		if (staged().length === 0 && !isAmend()) return;

		setCommitting(true);
		setCommitError(null);
		setCommitSuccess(false);
		try {
			await invoke<string>("git_commit", {
				path: repoPath,
				message: msg,
				amend: isAmend() || null,
			});
			setCommitMsg("");
			setIsAmend(false);
			savedDraftMsg = "";
			setCommitSuccess(true);
			if (successTimeout) clearTimeout(successTimeout);
			successTimeout = setTimeout(() => setCommitSuccess(false), 3000);
		} catch (err) {
			const errStr = typeof err === "string" ? err : String(err);
			setCommitError(errStr);
			appLogger.error("git", "Commit failed", err);
		} finally {
			setCommitting(false);
		}
	}

	async function toggleAmend() {
		const next = !isAmend();
		if (next) {
			// Save current draft before overwriting with last commit message
			savedDraftMsg = commitMsg();
			if (props.repoPath) {
				try {
					const log = await invoke<CommitLogEntry[]>("get_commit_log", {
						path: props.repoPath,
						count: 1,
					});
					if (log.length > 0) {
						// Amend replaces the whole message: pre-fill the body too, or it is lost.
						setCommitMsg(log[0].body ? `${log[0].subject}\n\n${log[0].body}` : log[0].subject);
					}
				} catch (err) {
					appLogger.error("git", "Failed to fetch last commit for amend", err);
				}
			}
		} else {
			// Restore previously typed message
			setCommitMsg(savedDraftMsg);
			savedDraftMsg = "";
		}
		setIsAmend(next);
		setCommitError(null);
	}

	function handleCommitKeyDown(e: KeyboardEvent) {
		// Cmd+Enter (Mac) or Ctrl+Enter (others) to commit
		if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
			e.preventDefault();
			doCommit();
		}
	}

	function handleConfirmDiscard() {
		const file = confirmDiscard();
		if (file) {
			discardFile(file.path);
			setConfirmDiscard(null);
		}
	}

	function handleConfirmDiscardAll() {
		discardAll();
		setConfirmDiscardAll(false);
	}

	/** Build a flat list of visible file entries for keyboard navigation */
	function visibleFiles(): { file: FileEntry; section: "staged" | "unstaged" }[] {
		const result: { file: FileEntry; section: "staged" | "unstaged" }[] = [];
		if (stagedExpanded()) {
			for (const f of staged()) result.push({ file: f, section: "staged" });
		}
		if (unstagedExpanded()) {
			for (const f of unstaged()) result.push({ file: f, section: "unstaged" });
		}
		return result;
	}

	function handleListKeyDown(e: KeyboardEvent) {
		// Don't intercept keys when typing in input fields (commit textarea, filter input)
		const tag = (e.target as HTMLElement)?.tagName;
		if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;

		const files = visibleFiles();
		if (files.length === 0) return;

		const idx = focusedIndex();

		if (e.key === "ArrowDown") {
			e.preventDefault();
			setFocusedIndex(Math.min(idx + 1, files.length - 1));
			return;
		}
		if (e.key === "ArrowUp") {
			e.preventDefault();
			setFocusedIndex(Math.max(idx - 1, 0));
			return;
		}

		if (idx < 0 || idx >= files.length) return;
		const { file, section } = files[idx];

		if (e.key === " ") {
			e.preventDefault();
			if (section === "unstaged") stageFile(file.path);
			else unstageFile(file.path);
			return;
		}
		if (e.key === "Enter") {
			e.preventDefault();
			openDiff(file, section);
			return;
		}
		if ((e.key === "Delete" || e.key === "Backspace") && section === "unstaged") {
			e.preventDefault();
			setConfirmDiscard(file);
			return;
		}
	}

	// --- Rendering helpers ---

	function renderFileEntry(file: FileEntry, section: "staged" | "unstaged", flatIndex: number) {
		const { dir, base } = splitPath(file.path);
		const key = makeKey(section, file.path);
		return (
			<div
				class={cx(
					s.fileEntry,
					focusedIndex() === flatIndex && s.fileFocused,
					selectedKeys().has(key) && s.fileSelected,
				)}
				title={file.path}
				data-focused={focusedIndex() === flatIndex ? "" : undefined}
				onClick={(e) => {
					handleFileClick(e, flatIndex, section, file);
					// Open diff on plain click (no modifier)
					if (!e.shiftKey && !e.metaKey && !e.ctrlKey) {
						openDiff(file, section);
						props.onFileSelect?.(file.path);
					}
				}}
				onContextMenu={(e) => handleContextMenu(e, flatIndex, section, file)}
			>
				<span class={cx(s.statusBadge, statusClass(file.status))}>{file.status}</span>
				<span class={s.filePath}>
					<Show when={dir}>
						<span class={s.fileDir}>{dir}</span>
					</Show>
					<span class={s.fileBasename}>{base}</span>
				</span>
				<span class={s.rowSlot}>
					<Show when={file.additions > 0 || file.deletions > 0}>
						<span class={s.diffStats}>
							<Show when={file.additions > 0}>
								<span class={s.diffAdd}>+{file.additions}</span>
							</Show>
							<Show when={file.deletions > 0}>
								<span class={s.diffDel}>-{file.deletions}</span>
							</Show>
						</span>
					</Show>
					<span class={s.actions}>
						<Show when={section === "staged"}>
							<Button
								size="compact"
								variant="ghost"
								shape="icon"
								aria-label="Unstage"
								title="Unstage"
								onClick={(e) => {
									e.stopPropagation();
									unstageFile(file.path);
								}}
							>
								<UnstageIcon />
							</Button>
							<Button
								size="compact"
								variant="ghost"
								shape="icon"
								aria-label="Diff"
								title="Diff"
								onClick={(e) => {
									e.stopPropagation();
									openDiff(file, section);
								}}
							>
								<DiffIcon />
							</Button>
						</Show>
						<Show when={section === "unstaged"}>
							<Button
								size="compact"
								variant="ghost"
								shape="icon"
								aria-label="Stage"
								title="Stage"
								onClick={(e) => {
									e.stopPropagation();
									stageFile(file.path);
								}}
							>
								<StageIcon />
							</Button>
							<Show when={file.status !== "?"}>
								<Button
									size="compact"
									variant="ghost"
									shape="icon"
									aria-label="Diff"
									title="Diff"
									onClick={(e) => {
										e.stopPropagation();
										openDiff(file, section);
									}}
								>
									<DiffIcon />
								</Button>
							</Show>
							<Button
								size="compact"
								variant="ghost"
								class={s.discardAction}
								shape="icon"
								aria-label="Discard changes"
								title="Discard changes"
								onClick={(e) => {
									e.stopPropagation();
									setConfirmDiscard(file);
								}}
							>
								<DiscardIcon />
							</Button>
						</Show>
					</span>
				</span>
			</div>
		);
	}

	return (
		<div class={s.container} onKeyDown={handleListKeyDown} tabIndex={-1}>
			{/* Commit section */}
			<Show when={props.repoPath}>
				<div class={s.commitSection} onKeyDown={handleCommitKeyDown}>
					<div class={s.textareaRow}>
						<Textarea
							autoGrow
							class={s.commitTextarea}
							data-focus-target="git-commit"
							data-repo-path={props.repoPath ?? ""}
							placeholder="Commit message..."
							value={commitMsg()}
							onInput={(e) => setCommitMsg(e.currentTarget.value)}
							disabled={committing()}
						/>
						<Button
							aria-busy={generating()}
							onClick={generating() ? cancelGenerate : generateCommitMsg}
							disabled={!generating() && staged().length === 0 && unstaged().length === 0}
							title={generating() ? "Cancel generation" : "Generate commit message"}
						>
							<Show when={generating()} fallback={<SparkleIcon />}>
								<span class={s.spinner} />
							</Show>
						</Button>
					</div>
					<div class={s.commitRow}>
						<Button
							variant="primary"
							size="compact"
							disabled={committing() || (!commitMsg().trim() && !isAmend()) || (staged().length === 0 && !isAmend())}
							onClick={doCommit}
							title="Commit staged changes"
						>
							<Show when={committing()} fallback="Commit">
								<span class={s.spinner} />
								Committing...
							</Show>
						</Button>
						<label class={s.amendLabel}>
							<input
								type="checkbox"
								class={s.amendCheckbox}
								checked={isAmend()}
								onChange={toggleAmend}
								disabled={committing()}
							/>
							Amend
						</label>
						<SmartButtonStrip
							placement="git-changes"
							repoPath={props.repoPath!}
							defaultPromptId="smart-commit"
							onError={(msg) => setCommitError(msg || null)}
						/>
					</div>
					<Show when={commitError()}>
						<div class={s.commitError}>{commitError()}</div>
					</Show>
					<Show when={commitSuccess()}>
						<div class={s.commitSuccess}>
							<CheckIcon /> Committed successfully
						</div>
					</Show>
				</div>
			</Show>

			{/* Empty state */}
			<Show when={!props.repoPath}>
				<div class={s.empty}>No repository selected</div>
			</Show>

			<Show when={props.repoPath && staged().length === 0 && unstaged().length === 0}>
				<div class={s.empty} role={statusError() ? "alert" : undefined}>
					{statusError() ? `Failed to read changes: ${statusError()}` : "No changes"}
				</div>
			</Show>

			{/* Filter input */}
			<Show when={staged().length > 0 || unstaged().length > 0}>
				<div class={s.filterRow}>
					<Input
						type="text"
						class={s.filterInput}
						placeholder="Filter... (*, ** wildcards)"
						value={filterQuery()}
						onInput={(e) => setFilterQuery(e.currentTarget.value)}
						autocomplete="off"
						autocorrect="off"
						spellcheck={false}
					/>
					<Show when={filterQuery()}>
						<Button variant="ghost" aria-label="Clear file filter" onClick={() => setFilterQuery("")}>
							&times;
						</Button>
					</Show>
				</div>
			</Show>

			{/* STAGED section */}
			<Show when={filteredStaged().length > 0}>
				<div
					class={s.sectionHeader}
					role="button"
					tabIndex={0}
					onClick={() => setStagedExpanded((v) => !v)}
					onKeyDown={onClickKeyDown(() => setStagedExpanded((v) => !v))}
				>
					<span class={cx(s.chevron, !stagedExpanded() && s.chevronCollapsed)}>&#x25BC;</span>
					<span class={s.sectionLabel}>Staged</span>
					<span class={s.sectionCount}>
						{filterQuery() ? `${filteredStaged().length}/${staged().length}` : staged().length}
					</span>
					<Button
						size="compact"
						variant="ghost"
						class={s.sectionAction}
						title="Unstage all"
						onClick={(e) => {
							e.stopPropagation();
							unstageAll();
						}}
					>
						Unstage all
					</Button>
				</div>
				<Show when={stagedExpanded()}>
					<For each={filteredStaged()}>{(file, i) => renderFileEntry(file, "staged", i())}</For>
				</Show>
			</Show>

			{/* CHANGES (unstaged + untracked) section */}
			<Show when={filteredUnstaged().length > 0}>
				<div
					class={s.sectionHeader}
					role="button"
					tabIndex={0}
					onClick={() => setUnstagedExpanded((v) => !v)}
					onKeyDown={onClickKeyDown(() => setUnstagedExpanded((v) => !v))}
				>
					<span class={cx(s.chevron, !unstagedExpanded() && s.chevronCollapsed)}>&#x25BC;</span>
					<span class={s.sectionLabel}>Changes</span>
					<span class={s.sectionCount}>
						{filterQuery() ? `${filteredUnstaged().length}/${unstaged().length}` : unstaged().length}
					</span>
					<Button
						size="compact"
						variant="ghost"
						class={s.sectionAction}
						title="Stage all"
						onClick={(e) => {
							e.stopPropagation();
							stageAll();
						}}
					>
						Stage all
					</Button>
					<Button
						size="compact"
						variant="ghost"
						class={s.sectionAction}
						title="Discard all tracked changes"
						onClick={(e) => {
							e.stopPropagation();
							setConfirmDiscardAll(true);
						}}
					>
						Discard all
					</Button>
				</div>
				<Show when={unstagedExpanded()}>
					<For each={filteredUnstaged()}>
						{(file, i) => {
							const offset = stagedExpanded() ? filteredStaged().length : 0;
							return renderFileEntry(file, "unstaged", offset + i());
						}}
					</For>
				</Show>
			</Show>

			{/* Context menu */}
			<ContextMenu
				items={ctxMenuItems()}
				visible={ctxMenu.visible()}
				x={ctxMenu.position().x}
				y={ctxMenu.position().y}
				onClose={ctxMenu.close}
			/>

			{/* Discard single file confirmation */}
			<ConfirmDialog
				visible={confirmDiscard() !== null}
				title="Discard changes"
				message={`Discard all changes to "${confirmDiscard()?.path ?? ""}"?\nThis cannot be undone.`}
				confirmLabel="Discard"
				kind="warning"
				onClose={() => setConfirmDiscard(null)}
				onConfirm={handleConfirmDiscard}
			/>

			{/* Discard all confirmation */}
			<ConfirmDialog
				visible={confirmDiscardAll()}
				title="Discard all changes"
				message="Discard all tracked working tree changes?\nThis cannot be undone."
				confirmLabel="Discard all"
				kind="warning"
				onClose={() => setConfirmDiscardAll(false)}
				onConfirm={handleConfirmDiscardAll}
			/>
		</div>
	);
};

export default ChangesTab;
