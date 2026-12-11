import submitTable from "../../src-tauri/src/pty/agent_submit_profile.json";
import { isWindows } from "../platform";
import { appLogger } from "../stores/appLogger";
import { rpc } from "../transport";

/** Shell family classification from the Rust PTY layer.
 *  Serialized as kebab-case to match `serde(rename_all = "kebab-case")`. */
export type ShellFamily = "posix" | "windows-native" | "unknown";

/** Per-session cache of the resolved shell family. Queried once on first
 *  use and reused afterwards — the shell doesn't change mid-session. */
const shellFamilyCache = new Map<string, ShellFamily>();

export const AGENT_ENTER_GAP_MS = submitTable.clearGapMs;
export const UNVERIFIED_ENTER_GAP_MS = submitTable.fallback.enterGapMs;

const profiles = new Map(submitTable.rules.flatMap((rule) => rule.agents.map((agent) => [agent, rule] as const)));

/** Encode pasted text identically for submission and review-only dictation. */
export function agentInputPayload(text: string, agentType?: string | null): string {
	const paste = agentType ? profiles.get(agentType)?.paste : undefined;
	const bracketed =
		text.includes("\n") ||
		(paste?.unit === "scalars" && [...text].length > paste.above) ||
		(paste?.unit === "bytes" && new TextEncoder().encode(text).length > paste.above);
	return bracketed ? `\x1b[200~${text}\x1b[201~` : text;
}

const delay = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms));

/** Keep Enter in its own read after the last input write. */
export function waitForAgentEnterGap(agentType?: string | null): Promise<void> {
	const profile = agentType ? profiles.get(agentType) : undefined;
	return delay(profile?.enterGapMs ?? UNVERIFIED_ENTER_GAP_MS);
}

/** Fetch (and cache) the shell family for a PTY session. Returns "unknown"
 *  if the backend can't tell us — `sendCommand` then falls back to the
 *  platform heuristic. */
export async function getShellFamily(sessionId: string): Promise<ShellFamily> {
	const cached = shellFamilyCache.get(sessionId);
	if (cached) return cached;
	try {
		const family = await rpc<ShellFamily | null>("get_session_shell_family", { sessionId });
		const resolved: ShellFamily = family ?? "unknown";
		shellFamilyCache.set(sessionId, resolved);
		return resolved;
	} catch (err) {
		appLogger.warn("terminal", "Failed to query shell family; falling back to platform heuristic", err);
		return "unknown";
	}
}

/** Drop a session's cached entry. Call on session close so a reused
 *  session id (unlikely but possible) doesn't keep a stale classification. */
export function clearShellFamilyCache(sessionId: string): void {
	shellFamilyCache.delete(sessionId);
}

/** Send a command to a PTY session with split writes.
 *
 *  Splits into separate writes:
 *  1. Ctrl-U + text (clears any existing input, then types the command) — with
 *     an agent attached, Ctrl-U and text are two writes a real gap apart
 *  2. \r (Enter — sent separately)
 *
 *  The Ctrl-U prefix is required for Ink-based agents (Claude Code, Codex, etc.)
 *  which ignore Ctrl-U when bundled with text in raw mode, and is desirable for
 *  POSIX shells with readline (bash/zsh/fish) where it cancels any pending input.
 *
 *  On native Windows shells (cmd.exe, PowerShell) without a detected agent,
 *  Ctrl-U is not a line-kill control code and is echoed literally (e.g. "§cmd"
 *  or "^Ucmd"), breaking the command. We skip the prefix in that case.
 *
 *  Critical: git-bash on Windows runs bash/readline — same needs as a POSIX
 *  shell on Linux. The `shellFamily` argument resolves the ambiguity; when
 *  omitted we fall back to `isWindows()` (safe for cmd/PowerShell, wrong for
 *  git-bash — callers should provide shellFamily whenever possible).
 *
 *  @param writeFn      Function that writes raw data to the PTY.
 *  @param text         Command text to inject (without trailing newline).
 *  @param agentType    Detected agent in the PTY (null = plain shell).
 *  @param shellFamily  Classification of the session's underlying shell.
 *  @param submit       When false, the text is typed but the trailing Enter is
 *                      withheld so the user reviews and executes it manually.
 *                      Used by reviewable Smart Prompts and by suggestion chips
 *                      carrying shell metacharacters (spoofable via OSC 7770
 *                      from untrusted output). Default true.
 *  @param sessionId    PTY to probe when the foreground agent type is unknown.
 *  @param clearInput   When false, no Ctrl-U is sent and the text is appended to the
 *                      existing input (dictation: Ctrl-U also wipes pasted images). Default true.
 */
export async function sendCommand(
	writeFn: (data: string) => Promise<void>,
	text: string,
	agentType?: string | null,
	shellFamily?: ShellFamily,
	submit = true,
	sessionId?: string,
	clearInput = true,
): Promise<void> {
	let unknownForeground = false;
	let foregroundProbeFailed = false;
	if (!agentType && sessionId) {
		try {
			unknownForeground = Boolean(await rpc<string | null>("has_foreground_process", { sessionId }));
		} catch (err) {
			appLogger.warn("terminal", "Failed to identify foreground process; keeping a safe Enter gap", err);
			foregroundProbeFailed = true;
		}
	}
	const agentInput = Boolean(agentType) || unknownForeground;
	const skipPrefix = !agentInput && isWindowsNative(shellFamily);
	const prefix = skipPrefix || !clearInput ? "" : "\x15";
	const payload = agentInputPayload(text, agentType);
	if (agentInput) {
		// Ctrl-U must reach an agent in its own read. Claude Code treats a long
		// input chunk as a paste: a Ctrl-U inside it is stripped as an invisible
		// character, and Claude then refuses the Enter that follows ("review and
		// press Enter to send") — dictated text sat unsent even with a 500ms gap.
		if (prefix) {
			await writeFn(prefix);
			await delay(AGENT_ENTER_GAP_MS);
		}
		await writeFn(payload);
	} else {
		await writeFn(prefix + payload);
	}
	if (!submit) return;
	// Two writes are not two reads. Keep a scheduling gap for raw-mode agents.
	if (agentInput || foregroundProbeFailed) await waitForAgentEnterGap(agentType);
	await writeFn("\r");
}

/** Shell metacharacters that enable command chaining, substitution, redirection,
 *  or embedded newlines (Enter). A suggestion chip (OSC 7770 `suggest=`) can be
 *  emitted by ANY terminal output, including an untrusted file or log the user
 *  merely displayed. When a chip's text contains one of these, the caller should
 *  withhold auto-Enter (`sendCommand(..., submit=false)`) so a click can never
 *  silently execute a chained/redirected command — the user reviews it first.
 *  Plain-prose suggestions ("Run tests", "Fix the bug") contain none of these
 *  and keep the one-click behaviour. This is content-based, NOT a provenance
 *  gate, so legitimate shell-integration suggestions still work. */
const SHELL_METACHARACTERS = /[;&|`$<>\n\r]/;

export function containsShellMetacharacters(text: string): boolean {
	return SHELL_METACHARACTERS.test(text);
}

/** Decide whether a clicked suggestion chip (OSC 7770 `suggest=`) should
 *  auto-submit (send the trailing Enter) or just type the text for review.
 *
 *  The shell-injection guard only applies to SHELLS: in a shell, newlines and
 *  metacharacters (`;&|`, `<>`, `$\``) chain/redirect commands, so an untrusted
 *  chip must not silently execute. For an AGENT (codex, claude, …) a chip is
 *  plain prompt text — nothing is dangerous, and a multi-line prompt MUST submit
 *  (withholding Enter leaves it dangling; Codex then treats a manual Enter as a
 *  newline, not submit). So: agent → always submit; shell → gate on metachars. */
export function shouldAutoSubmitSuggestion(agentType: string | null | undefined, text: string): boolean {
	return agentType ? true : !containsShellMetacharacters(text);
}

/** Send a single raw character/escape sequence to a PTY running a TUI dialog
 *  in raw stdin mode (Claude Code edit-confirm, bash-confirm, apply-patch, ...).
 *
 *  Unlike `sendCommand`, this writes EXACTLY the bytes provided — no Ctrl-U
 *  prefix, no trailing `\r`. Adding either breaks raw-mode dialog parsers:
 *  Claude Code reads one key and interprets trailing bytes as the next prompt,
 *  Codex aborts on unexpected input. This is the intended counterpart to
 *  `sendCommand` for the ChoicePrompt / numbered-option path.
 *
 *  Intentionally a one-liner over `writeFn` so the call site is centralized
 *  (grep-able, uniform logging) and the AGENTS.md "never raw text+\r" rule
 *  still routes through a named helper even for single-key writes.
 */
export async function sendPtyKey(writeFn: (data: string) => Promise<void>, key: string): Promise<void> {
	await writeFn(key);
}

/** True when the session runs a native Windows shell (cmd / PowerShell).
 *  POSIX shells (incl. git-bash on Windows) return false so they still
 *  receive the Ctrl-U prefix.
 *  When shellFamily is omitted/unknown, fall back to the platform heuristic. */
function isWindowsNative(shellFamily: ShellFamily | undefined): boolean {
	if (shellFamily === "windows-native") return true;
	if (shellFamily === "posix") return false;
	return isWindows();
}
