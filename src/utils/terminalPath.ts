/** Backslash-escape a path for a terminal paste, the way a file dropped on a
 *  terminal arrives: agents and shells both read `Application\ Support`.
 *  DEFERRED (2026-11-23) — `useFileDrop.ts` keeps its own copy (`shellQuote`);
 *  moving it here touches D&D code, which needs Boss's approval. */
export function escapeTerminalPath(path: string): string {
	return path.replace(/([^A-Za-z0-9_\-.~/])/g, "\\$1");
}
