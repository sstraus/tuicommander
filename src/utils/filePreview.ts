import { filePreviewRegistry } from "../plugins/filePreviewRegistry";
import { editorTabsStore } from "../stores/editorTabs";
import { mdTabsStore } from "../stores/mdTabs";
import { locateFile, repositoriesStore } from "../stores/repositories";

/** Classification of how a file should be opened in the UI. */
export type FileOpenTarget = "markdown" | "preview" | "editor";

const MD_EXTS = new Set(["md", "mdx"]);
const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "ico", "bmp"]);
const PREVIEW_EXTS = new Set([
	...IMAGE_EXTS,
	// Documents
	"pdf",
	"html",
	"htm",
	// Video
	"mp4",
	"webm",
	"mov",
	"ogg",
	// Audio
	"mp3",
	"wav",
	"flac",
	"aac",
	"m4a",
]);

/** Extract lowercase extension from a file path (without the dot). */
function extOf(filePath: string): string {
	const dot = filePath.lastIndexOf(".");
	return dot === -1 ? "" : filePath.slice(dot + 1).toLowerCase();
}

/** True for image files, which the preview tab serves through the asset protocol. */
export function isImageFile(filePath: string): boolean {
	return IMAGE_EXTS.has(extOf(filePath));
}

/** Classify how a file should be opened based on its extension. */
export function classifyFile(filePath: string): FileOpenTarget {
	const ext = extOf(filePath);
	if (MD_EXTS.has(ext)) return "markdown";
	if (PREVIEW_EXTS.has(ext)) return "preview";
	return "editor";
}

/**
 * Open a file using the best available handler:
 * 1. Plugin file preview (if registered and no line target)
 * 2. Markdown tab for .md/.mdx
 * 3. HTML preview for media/document files
 * 4. CodeMirror editor (fallback)
 */
export function openFileAction(
	filePath: string,
	repoPath: string,
	fsRoot?: string,
	// The backend serialises an absent line as JSON null; treat it like undefined.
	line?: number | null,
	onEditorTab?: (tabId: string) => void,
	col?: number,
	openingRepoPath?: string,
): void {
	const hasLine = line != null;
	if (!hasLine) {
		const handler = filePreviewRegistry.getHandler(filePath);
		if (handler) {
			handler.onOpen({ filePath, repoPath, fsRoot: fsRoot || repoPath });
			return;
		}
	}

	// Each store deactivates the other panes when it activates a tab
	// (tabManager.activatePaneExclusively), so no hand-rolled setActive(null) here.
	const target = classifyFile(filePath);
	if (target === "markdown" && !hasLine) {
		mdTabsStore.add(repoPath, filePath, fsRoot);
	} else if (target === "preview" && !hasLine) {
		mdTabsStore.addHtmlPreview(repoPath, filePath, fsRoot);
	} else {
		const tabId = editorTabsStore.add(repoPath, filePath, line ?? undefined, {
			fsRoot: fsRoot || repoPath,
			initialCol: col,
			openingRepoPath,
		});
		onEditorTab?.(tabId);
	}
}

/** Open a resolved absolute file path clicked in terminal output. */
export function openTerminalFilePath(
	absolutePath: string,
	onEditorTab?: (tabId: string) => void,
	line?: number,
	col?: number,
	openingRepoPath = repositoriesStore.state.activeRepoPath ?? undefined,
): void {
	const { repoPath, fsRoot, filePath } = locateFile(absolutePath);
	openFileAction(filePath, repoPath, fsRoot, line, onEditorTab, col, openingRepoPath);
}
