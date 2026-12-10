import { marked, type Tokens } from "marked";
import { locateFile } from "../../stores/repositories";
import { getRepoConnection } from "../../transportRuntime";
import { readBrowserFileBlob } from "../../utils/browserFileBlob";
import { isAbsolutePath, normalizePathSegments, pathStripPrefix } from "../../utils/pathUtils";

/** A browser download is buffered in memory; native copies do not need this ceiling. */
export const MAX_BROWSER_RESULT_BYTES = 64 * 1024 * 1024;

export function projectChatResultFiles(body: string): { body: string; paths: string[] } {
	if (!body.includes("chat-file")) return { body, paths: [] };
	const paths = new Set<string>();
	const ranges: [number, number][] = [];
	let cursor = 0;
	for (const token of marked.lexer(body)) {
		const start = body.indexOf(token.raw, cursor);
		if (start < 0) break;
		cursor = start + token.raw.length;
		if (token.type !== "code") continue;
		const code = token as Tokens.Code;
		if (code.lang !== "chat-file" || !/\n {0,3}(?:`{3,}|~{3,})\s*$/.test(code.raw)) continue;
		const path = code.text.trim();
		if (!path || path.length > 4096 || /[\r\n\x00]/.test(path) || !isAbsolutePath(path) || /^[\\/]{2}/.test(path))
			continue;
		if (paths.size < 16) paths.add(normalizePathSegments(path));
		ranges.push([start, cursor]);
	}
	// Keep source line numbers for reply checkboxes and table actions. Token
	// gaps (such as reference definitions) are still part of the prose.
	let text = body;
	for (const [start, end] of ranges.reverse()) {
		text = text.slice(0, start) + text.slice(start, end).replace(/[^\n]/g, "") + text.slice(end);
	}
	return { body: text, paths: [...paths] };
}

export function chatResultFileLocation(path: string, connectionId: string | undefined, workspaceRoot?: string) {
	const location = locateFile(path);
	if (location.fsRoot)
		return location.filePath && getRepoConnection(location.repoPath) === connectionId ? location : null;
	// A host-owned conversation root may not be a registered repository.
	if (connectionId || !workspaceRoot || !isAbsolutePath(workspaceRoot)) return null;
	const fsRoot = normalizePathSegments(workspaceRoot);
	const filePath = pathStripPrefix(normalizePathSegments(path), fsRoot);
	return filePath ? { fsRoot, filePath, repoPath: fsRoot } : null;
}

/** Use the existing bounded binary browser read rather than the text/editor API. */
export async function downloadChatResultFile(
	location: NonNullable<ReturnType<typeof chatResultFileLocation>>,
	connectionId: string | undefined,
	name: string,
	size: number,
): Promise<void> {
	const blob = await readBrowserFileBlob(location.fsRoot, location.filePath, connectionId, {
		maxBytes: MAX_BROWSER_RESULT_BYTES,
		expectedSize: size,
	});
	const download = URL.createObjectURL(blob);
	const anchor = document.createElement("a");
	anchor.href = download;
	anchor.download = name;
	anchor.click();
	setTimeout(() => URL.revokeObjectURL(download), 1000);
}
