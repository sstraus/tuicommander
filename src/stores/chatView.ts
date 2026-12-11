import { batch } from "solid-js";
import { createStore, produce } from "solid-js/store";
import type { QueuedCommand } from "../hooks/usePty";
import { invoke, listen } from "../invoke";
import type { AcpSessionUpdate } from "../types/acp";
import { remoteEventOrigin } from "../utils/remoteEventOrigin";
import { type AcpTranscriptEntry, acpTranscript } from "./acpTranscript";
import { appLogger } from "./appLogger";
import type { TerminalData } from "./terminals";

/**
 * The transcript view of an agent terminal: what `chat_view_snapshot` returns,
 * folded by the same reducer the AI Chat panel uses.
 *
 * Rust owns the parsing, the bounds and the reset decisions. This file only
 * remembers where the client stopped (`epoch`, `nextSeq`), applies what comes
 * back, and tells a terminal that is not bound apart from one that is.
 */

interface ChatViewSnapshot {
	epoch: number;
	nextSeq: number;
	reset: boolean;
	updates: AcpSessionUpdate[];
	unknownRows: number;
	malformedRows: number;
	/** Rust applies the same cleaning as native user receipts, in request order. */
	pendingTexts?: string[];
}

interface Cursor {
	epoch: number | null;
	nextSeq: number;
}

interface PendingPrompt {
	id: string;
	text: string;
	/** User messages already visible before this send; never match old history. */
	after: number;
}

interface ChatViewState {
	cursors: Record<string, Cursor>;
	/** Why the last read of a terminal found nothing to show. */
	unavailable: Record<string, string>;
	/** UI-only bridge from Send until the next existing activity/transcript update. */
	submissions: Record<string, symbol>;
	pending: Record<string, PendingPrompt[]>;
	queued: Record<string, QueuedCommand[]>;
}

let nextPendingId = 0;

const inFlight = new Map<string, { again: boolean }>();
const watchOwners = new Map<string, symbol>();
const queueReads = new Map<string, symbol>();

const [state, setState] = createStore<ChatViewState>({
	cursors: {},
	unavailable: {},
	submissions: {},
	pending: {},
	queued: {},
});

/** The key a terminal's conversation is filed under in `acpTranscript`. */
export function chatViewKey(sessionId: string): string {
	return `pty:${sessionId}`;
}

/** Claude and ego binding is decided by the backend; other adapters retain their binding gates. */
export type ChatViewWake = (sessionId: string, wake: () => void) => Promise<() => void> | (() => void);

/**
 * The wake for one terminal. A mirrored remote wake keeps the daemon's event
 * name and carries the owning connection, so a local terminal ignores every
 * mirrored wake and a remote terminal hears only its own connection's.
 */
export function chatViewWakeFor(connectionId?: string | null): ChatViewWake {
	return (sessionId, wake) =>
		listen<{ session_id: string; __tuic_origin?: unknown }>("chat-view-changed", (event) => {
			if (event.payload.session_id !== sessionId) return;
			if ((remoteEventOrigin(event.payload)?.connection ?? null) !== (connectionId ?? null)) return;
			wake();
		});
}

const defaultWake: ChatViewWake = chatViewWakeFor();

// Older hosts could type this lifecycle notice just before the human prompt,
// with no delimiter. Compare the receipt without it, but keep the native row
// intact and do not accept arbitrary prefixes or standalone notices.
const legacyChildIdlePrefix = /^\[TUIC\] child agent [0-9a-f]{8} is now idle/;

/** Adapter support is shared by desktop and mobile; binding checks stay separate. */
export function supportsTerminalChatView(agentType: string | null | undefined): boolean {
	return agentType === "claude" || agentType === "grok" || agentType === "codex" || agentType === "ego";
}

export function chatViewAvailability(
	term: Pick<TerminalData, "agentType" | "agentSessionId" | "exactAgentSessionId" | "sessionId"> | undefined,
): { available: true } | { available: false; reason: string } {
	if (!term?.agentType) return { available: false, reason: "No agent is running in this terminal" };
	if (!supportsTerminalChatView(term.agentType))
		return { available: false, reason: "The chat view supports Claude, Grok, Codex and ego only" };
	if (!term.sessionId) return { available: false, reason: "The terminal has no session yet" };
	const boundId = term.agentType === "codex" ? term.exactAgentSessionId : term.agentSessionId;
	// Claude and ego resolve their live binding in chat_view_snapshot. A saved
	// frontend id is neither required nor authoritative after re-adoption.
	if (term.agentType === "codex" && !boundId)
		return {
			available: false,
			reason:
				"Chat needs a verified Codex session. Install hooks in Settings → Agents; if Codex asks for review, use /hooks there. Start or resume the session after setup.",
		};
	if (term.agentType !== "claude" && term.agentType !== "ego" && !boundId)
		return { available: false, reason: "The agent session is not bound to a transcript yet" };
	return { available: true };
}

function isNotBound(error: unknown): string | null {
	const text = error instanceof Error ? error.message : String(error);
	const match = /not_bound: ([^"}]*)/.exec(text);
	return match ? match[1].trim() : null;
}

function warnRefresh(sessionId: string, error: unknown): void {
	appLogger.warn("terminal", "Chat view refresh failed", {
		sessionId,
		error: error instanceof Error ? error.message : String(error),
	});
}

async function readOnce(sessionId: string): Promise<void> {
	const key = chatViewKey(sessionId);
	const cursor = state.cursors[sessionId];
	const owner = watchOwners.get(sessionId);
	// Not watched: nobody asked for this view, or it was closed.
	if (!cursor) return;
	const submitted = [...(state.pending[sessionId] ?? [])];
	let snapshot: ChatViewSnapshot;
	try {
		snapshot = await invoke<ChatViewSnapshot>("chat_view_snapshot", {
			sessionId,
			epoch: cursor.epoch,
			fromSeq: cursor.nextSeq,
			pendingTexts: submitted.map((prompt) => prompt.text),
		});
	} catch (error) {
		if (watchOwners.get(sessionId) !== owner) return;
		const reason = isNotBound(error);
		if (reason === null) throw error;
		warnRefresh(sessionId, error);
		setState("unavailable", sessionId, reason);
		return;
	}
	// A reply that arrives after the view was closed must not resurrect state.
	if (!state.cursors[sessionId] || watchOwners.get(sessionId) !== owner) return;
	// A snapshot is one publication, not a stream of partial histories. Without
	// this boundary, every replayed entry reprojects and renders the growing list.
	batch(() => {
		if (snapshot.reset) {
			acpTranscript.clear(key);
			if (cursor.epoch !== null && cursor.epoch !== snapshot.epoch) setState("pending", sessionId, []);
		}
		for (const update of snapshot.updates) {
			acpTranscript.applyFrame({
				kind: "event",
				connectionId: "pty",
				generation: 0,
				sequence: 0,
				sessionId: key,
				turnId: null,
				event: { kind: "sessionUpdate", update },
			});
		}
		// Native adapters publish complete user messages. Only new user messages
		// acknowledge a local send, never activity/idle or an assistant reply.
		const users = acpTranscript.entries(key).filter((entry) => entry.kind === "user");
		const pending = state.pending[sessionId] ?? [];
		let after = 0;
		let consumed = 0;
		// CLI sends are ordered: a later receipt also retires older sends that
		// produced no matching user record (for example, a local slash command).
		const comparisons = new Map(
			submitted.map((prompt, index) => [prompt.id, (snapshot.pendingTexts?.[index] ?? prompt.text).trim()]),
		);
		for (const [pendingIndex, prompt] of pending.entries()) {
			const text = comparisons.get(prompt.id);
			if (!text) continue;
			const index = users.findIndex((entry, index) => {
				if (index < Math.max(after, prompt.after)) return false;
				const echo = entry.text.trim();
				if (echo === text) return true;
				if (echo.replace(legacyChildIdlePrefix, "").trimStart() !== text) return false;
				// An eligible later literal send owns this receipt before the legacy fallback.
				return !pending.some(
					(later, laterIndex) =>
						laterIndex > pendingIndex && index >= later.after && comparisons.get(later.id) === echo,
				);
			});
			if (index < 0) continue;
			after = index + 1;
			consumed = pendingIndex + 1;
		}
		if (consumed > 0)
			setState(
				"pending",
				sessionId,
				pending.slice(consumed).map((prompt) => ({ ...prompt, after: Math.max(after, prompt.after) })),
			);
		setState("cursors", sessionId, { epoch: snapshot.epoch, nextSeq: snapshot.nextSeq });
		chatViewStore.clearUnavailable(sessionId);
	});
}

export const chatViewStore = {
	state,

	/** Start feedback only for an open Chat view, without changing terminal state.
	 * The returned rollback cannot cancel a newer submission to the same PTY. */
	beginSubmission(sessionId: string, text?: string): () => void {
		if (!watchOwners.has(sessionId)) return () => {};
		const token = Symbol();
		setState("submissions", sessionId, token);
		const id = `pending-${++nextPendingId}`;
		if (text?.trim()) {
			const after = acpTranscript.entries(chatViewKey(sessionId)).filter((entry) => entry.kind === "user").length;
			setState("pending", sessionId, [...(state.pending[sessionId] ?? []), { id, text, after }]);
		}
		return () => {
			setState("pending", sessionId, (pending = []) => pending.filter((prompt) => prompt.id !== id));
			if (state.submissions[sessionId] === token) chatViewStore.clearSubmission(sessionId);
		};
	},

	clearSubmission(sessionId: string): void {
		setState(
			produce((s) => {
				delete s.submissions[sessionId];
			}),
		);
	},

	/** Refresh the same queue Compose and the idle gate own. Newer reads win. */
	async refreshQueue(sessionId: string): Promise<void> {
		const token = Symbol();
		queueReads.set(sessionId, token);
		const commands = await invoke<QueuedCommand[]>("list_queued_agent_commands", { sessionId });
		if (queueReads.get(sessionId) !== token) return;
		if (!Array.isArray(commands)) throw new Error("Invalid queued command response");
		setState("queued", sessionId, commands);
	},

	/** Idle-send receipts are display-only; queued prompts carry backend ids. */
	entries(sessionId: string): AcpTranscriptEntry[] {
		return [
			...acpTranscript.entries(chatViewKey(sessionId)),
			...(state.queued[sessionId] ?? [])
				.filter((command) => command.kind === "user_command")
				.map(({ id, text, send_now }) => ({
					id: `queue-${id}`,
					kind: "user" as const,
					text,
					pending: true,
					queuedCommandId: id,
					sendNow: send_now,
				})),
			...(state.pending[sessionId] ?? []).map(({ id, text }) => ({ id, kind: "user" as const, text, pending: true })),
		];
	},

	/** Why this terminal's chat view could not be read, or null. */
	unavailableReason(sessionId: string): string | null {
		return state.unavailable[sessionId] ?? null;
	},

	/** Record why a terminal's chat view closed itself, for the banner it leaves behind. */
	markUnavailable(sessionId: string, reason: string): void {
		setState("unavailable", sessionId, reason);
	},

	clearUnavailable(sessionId: string): void {
		setState(
			produce((s) => {
				delete s.unavailable[sessionId];
			}),
		);
	},

	/**
	 * Read what is new and fold it into the terminal's conversation. One read
	 * per terminal at a time: a wake that overlaps a read in flight would read
	 * from the same cursor and apply the same chunk twice, so it only asks for
	 * one more read once the current one settles.
	 */
	async refresh(sessionId: string): Promise<void> {
		const running = inFlight.get(sessionId);
		if (running) {
			running.again = true;
			return;
		}
		const run = { again: false };
		inFlight.set(sessionId, run);
		try {
			do {
				run.again = false;
				await readOnce(sessionId);
			} while (run.again);
		} catch (error) {
			warnRefresh(sessionId, error);
			throw error;
		} finally {
			inFlight.delete(sessionId);
		}
	},

	/** Refresh on every wake for one terminal. Returns the disposer. */
	async watch(sessionId: string, subscribeWake: ChatViewWake = defaultWake): Promise<() => void> {
		const owner = Symbol();
		watchOwners.set(sessionId, owner);
		setState("cursors", sessionId, { epoch: null, nextSeq: 0 });
		const unlisten = await subscribeWake(sessionId, () => {
			if (watchOwners.get(sessionId) === owner) {
				// refresh logs the failure; a later wake/keepalive retries it.
				void chatViewStore.refresh(sessionId).catch(() => {});
			}
		});
		return () => {
			unlisten();
			if (watchOwners.get(sessionId) !== owner) return;
			watchOwners.delete(sessionId);
			setState(
				produce((s) => {
					delete s.cursors[sessionId];
					delete s.submissions[sessionId];
					delete s.pending[sessionId];
					delete s.queued[sessionId];
					queueReads.delete(sessionId);
				}),
			);
			acpTranscript.clear(chatViewKey(sessionId));
		};
	},

	/** Tests only. */
	reset(): void {
		queueReads.clear();
		inFlight.clear();
		watchOwners.clear();
		setState({ cursors: {}, unavailable: {}, submissions: {}, pending: {}, queued: {} });
	},
};
