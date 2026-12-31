import { createSignal, onCleanup } from "solid-js";
import { appLogger } from "../stores/appLogger";
import type { ChatViewWake } from "../stores/chatView";
import { rpc, subscribeEvents } from "../transport";
import type * as Wire from "../types/phone.gen";
import { createVisibilityInterval } from "./utils/visibilityInterval";

/** Fields that every supported host sends. An older host can omit any other field. */
type FromHost<T, Always extends keyof T> = Pick<T, Always> & Partial<T>;

export type SessionState = FromHost<Wire.SessionState, "awaiting_input" | "rate_limited" | "last_activity_ms">;
export type QuestionCard = Wire.QuestionCard;
export type SlashMenuItem = Wire.SlashMenuItem;
export type ChoicePrompt = Wire.ChoicePromptPayload;
export type ChoiceOption = Wire.ChoiceOption;

export type SessionInfo = FromHost<
	Omit<Wire.SessionInfo, "state">,
	"session_id" | "cwd" | "worktree_path" | "worktree_branch"
> & {
	state?: SessionState;
	/** Client only: a completion this phone has not opened yet; derived from `completion`. */
	unseen?: boolean;
};

const POLL_INTERVAL_MS = 3_000;
const MAX_BACKOFF_MS = 30_000;

/** Delay before the next poll after `failures` consecutive failures: 3s doubling up to 30s. */
export function pollDelayMs(failures: number): number {
	return Math.min(POLL_INTERVAL_MS * 2 ** failures, MAX_BACKOFF_MS);
}

/** The server answered but refused this client (`HttpRpcError.status`): sign in again, retrying is pointless. */
export function isAuthError(err: unknown): boolean {
	const status = err instanceof Error ? (err as { status?: number }).status : undefined;
	return status === 401 || status === 403;
}

/**
 * Merge a freshly polled list into the previous one, reusing the previous object
 * for every session whose payload is unchanged.
 *
 * The server rebuilds each `SessionInfo` per request, so a plain `setSessions`
 * hands Solid brand-new objects 20 times a minute. `<For>` maps rows by
 * reference, so every session card — and every memo derived from the list —
 * would be torn down and rebuilt on each poll even when nothing moved.
 *
 * Returns `prev` itself when the two lists are equivalent, so an idle poll is
 * fully inert. Comparison is by serialization: the payload comes from one serde
 * struct, so key order is stable, and a handful of sessions costs microseconds
 * against the DOM work it avoids.
 */
export function reconcileSessions(prev: SessionInfo[], next: SessionInfo[]): SessionInfo[] {
	const byId = new Map(prev.map((s) => [s.session_id, s]));
	let changed = prev.length !== next.length;

	const merged = next.map((incoming, index) => {
		const existing = byId.get(incoming.session_id);
		if (existing && JSON.stringify(existing) === JSON.stringify(incoming)) {
			// Same content, but possibly a different position in the list.
			if (prev[index] !== existing) changed = true;
			return existing;
		}
		changed = true;
		return incoming;
	});

	return changed ? merged : prev;
}

/**
 * Thin hook that polls GET /sessions every 3s while the page is visible, and
 * subscribes to SSE for real-time session create/close events between polls.
 *
 * Returns reactive signals for the session list, loading state, and error.
 */
export function useSessions(onRecovered?: () => void) {
	const aiChatAvailable = () => true;

	const [sessions, setSessions] = createSignal<SessionInfo[]>([]);
	const [loading, setLoading] = createSignal(true);
	const [refreshing, setRefreshing] = createSignal(false);
	const [error, setError] = createSignal<string | null>(null);
	const [authError, setAuthError] = createSignal(false);
	const seenCompletions = new Map<string, number>();
	const isUnseen = (id: string, state?: SessionState) =>
		state?.completion !== undefined && seenCompletions.get(id) !== state.completion.sequence;
	const chatWakes = new Map<string, Set<() => void>>();
	const subscribeChatWake: ChatViewWake = (id, wake) => {
		const handlers = chatWakes.get(id) ?? new Set<() => void>();
		handlers.add(wake);
		chatWakes.set(id, handlers);
		return () => {
			handlers.delete(wake);
			if (!handlers.size) chatWakes.delete(id);
		};
	};

	let refreshToken = 0;
	let failures = 0;
	let nextAttemptAt = 0;
	let request: AbortController | undefined;
	let statesPushedDuringRequest: Map<string, SessionState> | undefined;
	let disposed = false;
	onCleanup(() => {
		disposed = true;
		request?.abort();
	});

	/** `force` skips the backoff wait: first load, SSE events, manual retry, back online. */
	async function fetchSessions(force = true, retryViews = false) {
		if (disposed || (!force && (request || Date.now() < nextAttemptAt))) return;
		request?.abort();
		const current = new AbortController();
		request = current;
		const pushed = new Map<string, SessionState>();
		statesPushedDuringRequest = pushed;
		const timeout = setTimeout(() => current.abort(), 5_000);
		try {
			const result = await rpc<SessionInfo[]>("list_active_sessions", {}, undefined, current.signal);
			if (disposed || request !== current) return;
			const recovered = error() !== null;
			for (const session of result) {
				// A push received during this request owns the state; the poll still owns list membership.
				const state = pushed.get(session.session_id);
				if (state) session.state = state;
				session.unseen = isUnseen(session.session_id, session.state);
			}
			setSessions((prev) => reconcileSessions(prev, result));
			setError(null);
			setAuthError(false);
			failures = 0;
			if (recovered || retryViews) {
				onRecovered?.();
			}
		} catch (err) {
			if (disposed || request !== current) return;
			const msg = err instanceof Error ? err.message : String(err);
			setError(isAuthError(err) ? "Sign in again to reconnect." : "Could not connect to the server.");
			setAuthError(isAuthError(err));
			nextAttemptAt = Date.now() + pollDelayMs(failures++);
			appLogger.warn("network", `Failed to fetch sessions: ${msg}`);
		} finally {
			clearTimeout(timeout);
			if (request === current) {
				request = undefined;
				statesPushedDuringRequest = undefined;
				if (!disposed) setLoading(false);
			}
			// NOTE: do NOT set refreshing here — refresh() manages its own lifecycle
			// via the refreshToken guard to avoid race conditions with concurrent fetches.
		}
	}

	// Initial fetch
	fetchSessions();

	// Poll every 3s, but only while the page is visible
	createVisibilityInterval(() => void fetchSessions(false), POLL_INTERVAL_MS);

	// A returning connection should not wait out the backoff.
	const onOnline = () => void fetchSessions();
	const onVisible = () => {
		if (document.visibilityState !== "hidden") void fetchSessions();
	};
	window.addEventListener("pageshow", onVisible);
	document.addEventListener("resume", onVisible);
	onCleanup(() => {
		window.removeEventListener("pageshow", onVisible);
		document.removeEventListener("resume", onVisible);
	});
	window.addEventListener("online", onOnline);
	onCleanup(() => window.removeEventListener("online", onOnline));

	// One shared SSE subscription: create/close refresh sessions, state snapshots
	// updates rows.
	//
	// `subscribeEvents` turns these handler keys into the `?types=` query the
	// /events endpoint filters on. Without it the client is sent — and has to
	// JSON-parse — every event kind the backend publishes, the large majority of
	// which the mobile UI has no handler for.
	const unsubscribe = subscribeEvents({
		"chat-view-changed": (payload) => {
			const { session_id } = payload as Wire.ChatViewChangedEvent;
			for (const wake of chatWakes.get(session_id) ?? []) wake();
		},
		"session-created": () => void fetchSessions(),
		"session-closed": () => void fetchSessions(),
		"session-state-changed": (payload) => {
			const { session_id, state } = payload as Wire.SessionStateChangedEvent;
			if (!state || typeof session_id !== "string") return;
			statesPushedDuringRequest?.set(session_id, state);
			const unseen = isUnseen(session_id, state);
			setSessions((prev) =>
				reconcileSessions(
					prev,
					prev.map((s) => (s.session_id === session_id ? { ...s, state, unseen } : s)),
				),
			);
		},
	});

	onCleanup(() => {
		unsubscribe.then((fn) => fn()).catch(() => {});
	});

	/** A working session can be opened before its completion; do not pre-mark that turn. */
	function markSeen(sessionId: string) {
		const completion = sessions().find((session) => session.session_id === sessionId)?.state?.completion;
		if (!completion) return;
		seenCompletions.set(sessionId, completion.sequence);
		setSessions((prev) =>
			prev.map((session) => (session.session_id === sessionId ? { ...session, unseen: false } : session)),
		);
	}

	/** Force an immediate refresh (sets refreshing=true while in-flight) */
	function refresh() {
		const token = ++refreshToken;
		setRefreshing(true);
		fetchSessions(true, true).finally(() => {
			if (refreshToken === token) setRefreshing(false);
		});
	}

	return { aiChatAvailable, sessions, loading, refreshing, error, authError, refresh, markSeen, subscribeChatWake };
}
