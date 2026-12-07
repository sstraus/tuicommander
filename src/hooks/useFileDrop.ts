import { createEffect, createSignal, onCleanup } from "solid-js";
import { invoke } from "../invoke";
import { isWindows } from "../platform";
import { appLogger } from "../stores/appLogger";
import {
	clearDropPayload,
	dragDropStore,
	isInternalDrag,
	markInternalDragEnd,
	markInternalDragStart,
	tauriPhysicalToCss,
} from "../stores/dragDrop";
import { repositoriesStore } from "../stores/repositories";
import { terminalsStore } from "../stores/terminals";
import { toastsStore } from "../stores/toasts";
import { isTauri, rpc } from "../transport";
import { classifyFile, openFileAction } from "../utils/filePreview";
import { pathStartsWith, pathStripPrefix } from "../utils/pathUtils";
import { getShellFamily, type ShellFamily } from "../utils/sendCommand";
import { dispatchNativeFileDropTarget } from "./nativeFileDropTargets";

// Re-export for existing callsites that import from useFileDrop
export { isInternalDrag, markInternalDragEnd, markInternalDragStart };

/** Classify a file path for opening — delegates to shared utility.
 *  @deprecated Use classifyFile from utils/filePreview instead */
export function classifyDroppedFile(filePath: string): "markdown" | "editor" {
	const target = classifyFile(filePath);
	return target === "markdown" ? "markdown" : "editor";
}

/**
 * Resolve repoPath and relative filePath for a dropped absolute path.
 * If the file is inside the active repo, returns [repoPath, relativePath].
 * Otherwise returns ["", absolutePath] for standalone opening.
 */
function resolveRepoPaths(absolutePath: string): [repoPath: string, filePath: string] {
	const activeRepo = repositoriesStore.state.activeRepoPath;
	if (activeRepo && pathStartsWith(absolutePath, activeRepo)) {
		return [activeRepo, pathStripPrefix(absolutePath, activeRepo)!];
	}
	return ["", absolutePath];
}

/**
 * Quote a path for the terminal's shell when writing it to a PTY.
 * POSIX shells get a backslash before every unsafe character. cmd and PowerShell
 * get double quotes, because a backslash is a path separator there and `:` is a
 * drive letter; a Windows path cannot contain `"`.
 */
export function quoteDroppedPath(path: string, family: ShellFamily): string {
	const windowsNative = family === "windows-native" || (family === "unknown" && isWindows());
	if (windowsNative) return `"${path}"`;
	return path.replace(/([^A-Za-z0-9_\-.~/])/g, "\\$1");
}

/** Write absolute paths to the active terminal as a bracketed paste (like Cmd+V). */
async function writePathsToTerminal(paths: string[]): Promise<boolean> {
	const active = terminalsStore.getActive();
	if (!active?.sessionId || !terminalsStore.state.activeId) return false;
	const family = await getShellFamily(active.sessionId);
	const joined = paths.map((p) => quoteDroppedPath(p, family)).join(" ");
	const bracketed = `\x1b[200~${joined}\x1b[201~`;
	rpc("write_pty", { sessionId: active.sessionId, data: bracketed }).catch((err) => {
		appLogger.error("terminal", "Failed to write dropped file paths", err);
	});
	return true;
}

/** Open absolute paths as editor / markdown tabs. */
export function openPathsAsTabs(paths: string[]): void {
	for (const filePath of paths) {
		const [repoPath, relPath] = resolveRepoPaths(filePath);
		openFileAction(relPath, repoPath);
	}
	appLogger.info("app", `Opened ${paths.length} file(s) via drag & drop`);
}

/**
 * Hit-test the element under a Tauri drop event position.
 * `tauriPhysicalToCss` handles the per-platform coordinate space.
 */
function elementAtDropPoint(rawX: number, rawY: number): Element | null {
	const { x, y } = tauriPhysicalToCss(rawX, rawY);
	return document.elementFromPoint(x, y);
}

/**
 * Walk up from `el` looking for an ancestor declaring `data-drop-target`.
 * Returns the element and its associated data (absolute path for folder drops).
 */
type DropTargetInfo =
	| { kind: "folder"; absPath: string; connectionId?: string }
	| { kind: "tab-bar" }
	| { kind: "pane" };
function findDropTarget(el: Element | null): DropTargetInfo | null {
	let cur: Element | null = el;
	while (cur) {
		const target = (cur as HTMLElement).dataset?.dropTarget;
		if (target === "folder") {
			const absPath = (cur as HTMLElement).dataset.absPath;
			if (absPath) {
				const owner = cur.closest<HTMLElement>("[data-drop-connection-id]");
				return { kind: "folder", absPath, connectionId: owner?.dataset.dropConnectionId };
			}
		}
		if (target === "tab-bar") return { kind: "tab-bar" };
		if (target === "pane") return { kind: "pane" };
		cur = cur.parentElement;
	}
	return null;
}

export interface FolderDropRequest {
	destDir: string;
	paths: string[];
	mode: "move" | "copy";
	connectionId?: string;
}

const folderDropListeners = new Set<(request: FolderDropRequest) => void>();

/** Observe completed transfers; panels reuse their normal mutation refresh path. */
export function onFolderDropComplete(listener: (request: FolderDropRequest) => void): () => void {
	folderDropListeners.add(listener);
	return () => folderDropListeners.delete(listener);
}

interface FolderDropOpts {
	/** Called when the transfer requires user confirmation (directory, not yet authorized). */
	onNeedsConfirm: (req: FolderDropRequest) => void;
	/** Whether recursive directory transfer is already authorized. */
	allowRecursive: boolean;
}

/**
 * Invoke `fs_transfer_paths` and surface the result via toasts.
 * Returns true if the transfer was attempted (i.e., not deferred for confirm).
 */
async function executeFolderDrop(req: FolderDropRequest, opts: FolderDropOpts): Promise<boolean> {
	try {
		const result = await invoke<{
			moved: number;
			skipped: number;
			errors: string[];
			needs_confirm: boolean;
		}>(req.connectionId ? "fs_transfer_remote_paths" : "fs_transfer_paths", {
			destDir: req.destDir,
			paths: req.paths,
			...(req.connectionId ? { connectionId: req.connectionId } : { mode: req.mode }),
			allowRecursive: opts.allowRecursive,
		});

		if (result.needs_confirm) {
			opts.onNeedsConfirm(req);
			return false;
		}

		if (result.moved > 0) {
			for (const listener of folderDropListeners) listener(req);
		}

		const verb = req.mode === "move" ? "Moved" : "Copied";
		const parts: string[] = [];
		if (result.moved > 0) parts.push(`${verb} ${result.moved}`);
		if (result.skipped > 0) parts.push(`skipped ${result.skipped}`);
		if (result.errors.length > 0) parts.push(`${result.errors.length} error(s)`);
		if (req.connectionId && result.errors[0]) parts.push(result.errors[0]);
		const level: "info" | "warn" | "error" = result.errors.length > 0 ? "warn" : "info";
		toastsStore.add(verb, parts.join(" · ") || "Nothing to do", level);
		if (result.errors.length > 0) {
			appLogger.warn("app", "Drop transfer errors", { errors: result.errors });
		}
		return true;
	} catch (err) {
		appLogger.error("app", "Drop transfer failed", err);
		toastsStore.add("Transfer failed", String(err), "error");
		return true;
	}
}

/** Callback type for pending folder drop confirmation (directory requires allow_recursive). */
type PendingConfirmHandler = (req: FolderDropRequest) => void;
let pendingConfirmHandler: PendingConfirmHandler | null = null;
/** Registered by a confirm dialog host (e.g., App.tsx) at mount time. */
export function setFolderDropConfirmHandler(handler: PendingConfirmHandler | null): void {
	pendingConfirmHandler = handler;
}

/** Dispatch a Tauri drop payload: either folder transfer, terminal paste, or tabs. */
export async function dispatchTauriDrop(paths: string[], x: number, y: number): Promise<void> {
	if (!paths.length) return;

	const el = elementAtDropPoint(x, y);
	if (dispatchNativeFileDropTarget(el, paths, tauriPhysicalToCss(x, y))) return;
	const target = findDropTarget(el);
	if (target?.kind === "folder") {
		const mode: "move" | "copy" = target.connectionId || dragDropStore.copyModifierHeld() ? "copy" : "move";
		await executeFolderDrop(
			{ destDir: target.absPath, paths, mode, connectionId: target.connectionId },
			{
				allowRecursive: false,
				onNeedsConfirm: (req) => {
					if (pendingConfirmHandler) pendingConfirmHandler(req);
					else appLogger.warn("app", "Folder drop needs confirm but no handler registered");
				},
			},
		);
		return;
	}

	if (target?.kind === "tab-bar") {
		openPathsAsTabs(paths);
		return;
	}

	if (target?.kind === "pane") {
		await writePathsToTerminal(paths);
		terminalsStore.getActive()?.ref?.focus();
		return;
	}

	// Drop outside terminal/folder/tab-bar: open files in viewer tabs.
	openPathsAsTabs(paths);
}

/** Confirmation follow-up: re-run transfer with allow_recursive=true. */
export async function confirmFolderDrop(req: FolderDropRequest): Promise<void> {
	await executeFolderDrop(req, {
		allowRecursive: true,
		onNeedsConfirm: () => {
			/* already confirmed */
		},
	});
}

/**
 * Global dispatcher: subscribes to `dragDropStore.dropPayload` and routes each
 * Tauri drop event. Registered once at module load.
 */
let dispatcherRegistered = false;
function registerGlobalDispatcher() {
	if (dispatcherRegistered || !isTauri()) return;
	dispatcherRegistered = true;
	// Use a raw effect at module scope — SolidJS runs it reactively.
	// We still need a root to avoid "computations created outside a createRoot" warnings.
	import("solid-js").then(({ createRoot }) => {
		createRoot(() => {
			createEffect(() => {
				const payload = dragDropStore.dropPayload();
				if (!payload) return;
				// Clear immediately so rapid successive drops each fire the effect anew.
				clearDropPayload();
				void dispatchTauriDrop(payload.paths, payload.position.x, payload.position.y);
			});
		});
	});
}
registerGlobalDispatcher();

/**
 * Hook for the terminal-area drag overlay.
 *
 * Only manages the *visual* state ("drop files here" highlight) via HTML5 drag
 * events scoped to the container. Actual path extraction and routing happens
 * globally via the Tauri onDragDropEvent listener — this hook does not need
 * access to file paths.
 */
export function useFileDrop() {
	const [isDragging, setIsDragging] = createSignal(false);

	/** Only react to drags that carry files (not internal tab/repo drags). */
	const hasFiles = (e: DragEvent) => e.dataTransfer?.types?.includes("Files") ?? false;

	const onDragOver = (e: DragEvent) => {
		if (!hasFiles(e) || isInternalDrag()) return;
		e.preventDefault();
		if (!isDragging()) setIsDragging(true);
	};

	const onDragLeave = (e: DragEvent) => {
		if (!hasFiles(e)) return;
		const container = e.currentTarget as HTMLElement;
		const related = e.relatedTarget as Node | null;
		if (related && container.contains(related)) return;
		setIsDragging(false);
	};

	const onDrop = (e: DragEvent) => {
		if (!hasFiles(e)) return;
		e.preventDefault();
		setIsDragging(false);
		// Path extraction happens via the Tauri listener — nothing to do here.
	};

	let boundEl: HTMLElement | null = null;

	function attachTo(el: HTMLElement) {
		if (boundEl) {
			boundEl.removeEventListener("dragover", onDragOver);
			boundEl.removeEventListener("dragleave", onDragLeave);
			boundEl.removeEventListener("drop", onDrop);
		}
		boundEl = el;
		el.addEventListener("dragover", onDragOver);
		el.addEventListener("dragleave", onDragLeave);
		el.addEventListener("drop", onDrop);
	}

	onCleanup(() => {
		if (boundEl) {
			boundEl.removeEventListener("dragover", onDragOver);
			boundEl.removeEventListener("dragleave", onDragLeave);
			boundEl.removeEventListener("drop", onDrop);
		}
	});

	return { isDragging, attachTo };
}
