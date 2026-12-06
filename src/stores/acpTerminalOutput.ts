import type { AcpTerminal } from "../types/acp";

/**
 * The most output one agent-owned terminal keeps, in UTF-8 bytes.
 *
 * ACP v2 has no `outputByteLimit` field: the agent owns the terminal and the
 * client decides how much it retains. This constant is that limit. Older bytes
 * are dropped first, at a character boundary, as the v1 limit specified.
 */
export const TERMINAL_OUTPUT_BYTE_LIMIT = 262_144;

const encoder = new TextEncoder();

function decodeBase64(data: string): Uint8Array {
	try {
		return Uint8Array.from(atob(data), (char) => char.charCodeAt(0));
	} catch {
		// Not base64: the standard requires it, so the chunk carries nothing readable.
		return new Uint8Array();
	}
}

/** Keep the newest `TERMINAL_OUTPUT_BYTE_LIMIT` bytes, cut at a character boundary. */
function capped(bytes: Uint8Array): { output: string; truncated: boolean } {
	let start = Math.max(0, bytes.length - TERMINAL_OUTPUT_BYTE_LIMIT);
	const truncated = start > 0;
	// A UTF-8 continuation byte is 10xxxxxx: skip to the next character start.
	while (truncated && start < bytes.length && (bytes[start] & 0xc0) === 0x80) start += 1;
	return { output: new TextDecoder().decode(bytes.subarray(start)), truncated };
}

function join(left: Uint8Array, right: Uint8Array): Uint8Array {
	const joined = new Uint8Array(left.length + right.length);
	joined.set(left);
	joined.set(right, left.length);
	return joined;
}

/** Fold one `terminal_update` or `terminal_output_chunk` into its terminal. */
export function foldTerminal(terminals: Record<string, AcpTerminal>, update: Record<string, unknown>): void {
	const terminalId = typeof update.terminalId === "string" ? update.terminalId : "";
	if (!terminalId) return;
	const terminal = (terminals[terminalId] ??= { output: "", truncated: false });
	if (update.sessionUpdate === "terminal_output_chunk") {
		if (typeof update.data !== "string") return;
		const chunk = decodeBase64(update.data);
		// The retained output is at most the limit, so encoding it is bounded.
		// A character split across two chunks decodes as U+FFFD; ego sends whole text.
		const next = capped(join(encoder.encode(terminal.output), chunk));
		terminal.output = next.output;
		terminal.truncated ||= next.truncated;
		return;
	}
	// `terminal_update` is a patch: an absent key keeps its value.
	if (typeof update.command === "string") terminal.command = update.command;
	if (typeof update.cwd === "string") terminal.cwd = update.cwd;
	const output = update.output as { data?: unknown } | null | undefined;
	if (output && typeof output.data === "string") {
		// An authoritative replacement snapshot of the output.
		const next = capped(decodeBase64(output.data));
		terminal.output = next.output;
		terminal.truncated = next.truncated;
	}
	const exit = update.exitStatus as AcpTerminal["exitStatus"] | null | undefined;
	if (exit && typeof exit === "object") terminal.exitStatus = exit;
}
