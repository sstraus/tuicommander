import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { recordedConfig } from "../../__tests__/fixtures/recordedConfig";

// ---------------------------------------------------------------------------
// Mock external dependencies — we test the REAL signal logic in useSessions,
// only faking the network/event layer it depends on.
// ---------------------------------------------------------------------------

// Keep session-poll assertions scoped to session RPCs; availability uses its own config read.
const { sessionRpc } = vi.hoisted(() => ({ sessionRpc: vi.fn() }));
/** Event handlers the hook registered with `subscribeEvents`. */
const sseHandlers = new Map<string, (payload: unknown) => void>();

vi.mock("../../transport", () => ({
	rpc: (command: string, ...args: unknown[]) =>
		command === "load_config" ? Promise.resolve(recordedConfig()) : sessionRpc(command, ...args),
	isTauri: vi.fn(() => false),
	subscribeEvents: vi.fn((handlers: Record<string, (payload: unknown) => void>) => {
		for (const [event, handler] of Object.entries(handlers)) sseHandlers.set(event, handler);
		return Promise.resolve(() => sseHandlers.clear());
	}),
}));

vi.mock("../../stores/appLogger", () => ({
	appLogger: { warn: vi.fn(), error: vi.fn(), info: vi.fn() },
}));

import { subscribeEvents } from "../../transport";
import type { SessionInfo } from "../useSessions";
import { isAuthError, pollDelayMs, useSessions } from "../useSessions";

const mockRpc = sessionRpc;
const mockSubscribeEvents = vi.mocked(subscribeEvents);

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Build a minimal SessionInfo for test data */
function makeSession(id: string, overrides: Partial<SessionInfo> = {}): SessionInfo {
	return {
		session_id: id,
		cwd: `/tmp/${id}`,
		worktree_path: null,
		worktree_branch: null,
		...overrides,
	};
}

describe("mobile completion visibility", () => {
	it("keeps a pushed and acknowledged mobile receipt when a stale poll finishes", async () => {
		const state = (sequence: number, awaiting_input: boolean) => ({
			awaiting_input,
			rate_limited: false,
			last_activity_ms: sequence,
			completion: { sequence, duration_ms: 500 },
		});
		mockRpc.mockReset().mockResolvedValue([makeSession("agent", { state: state(1, true) })]);
		let hook!: ReturnType<typeof useSessions>;
		const dispose = createRoot((dispose) => {
			hook = useSessions();
			return dispose;
		});
		try {
			await vi.waitFor(() => expect(hook.sessions()).toHaveLength(1));
			const stalePoll = deferred<SessionInfo[]>();
			mockRpc.mockReturnValueOnce(stalePoll.promise);
			hook.refresh();
			sseHandlers.get("session-state-changed")?.({ session_id: "agent", state: state(2, false) });
			expect(hook.sessions()[0].unseen).toBe(true);
			hook.markSeen("agent");
			stalePoll.resolve([makeSession("agent", { state: state(1, true) })]);
			await vi.waitFor(() => expect(hook.refreshing()).toBe(false));
			expect(hook.sessions()[0]).toMatchObject({ state: state(2, false), unseen: false });
		} finally {
			dispose();
		}
	});

	it("tracks backend completion receipts across poll and SSE", async () => {
		// Catches: agent_state invents completions, or acknowledging one sequence hides later work.
		const state = (agent_state: string, sequence?: number) => ({
			awaiting_input: false,
			rate_limited: false,
			last_activity_ms: 1,
			agent_state,
			...(sequence === undefined ? {} : { completion: { sequence, duration_ms: 500 } }),
		});
		mockRpc.mockReset().mockResolvedValue([makeSession("agent", { state: state("completed") })]);
		let hook!: ReturnType<typeof useSessions>;
		const dispose = createRoot((dispose) => {
			hook = useSessions();
			return dispose;
		});
		try {
			await vi.waitFor(() => expect(hook.sessions()).toHaveLength(1));
			expect(hook.sessions()[0].unseen).toBe(false);
			hook.markSeen("agent"); // Opening without a receipt cannot acknowledge a future cycle.
			mockRpc.mockResolvedValue([makeSession("agent", { state: state("idle", 1) })]);
			hook.refresh();
			await vi.waitFor(() => expect(hook.sessions()[0].state?.completion?.sequence).toBe(1));
			expect(hook.sessions()[0].unseen).toBe(true);
			hook.markSeen("agent");
			expect(hook.sessions()[0].unseen).toBe(false);
			const emit = (agentState: string, sequence?: number) =>
				sseHandlers.get("session-state-changed")?.({ session_id: "agent", state: state(agentState, sequence) });
			emit("working", 1);
			expect(hook.sessions()[0].unseen).toBe(false);
			emit("idle", 2);
			expect(hook.sessions()[0].unseen).toBe(true);
			hook.markSeen("agent");
			emit("idle", 2);
			expect(hook.sessions()[0].unseen).toBe(false);
			mockRpc.mockResolvedValue([makeSession("agent", { state: state("idle", 3) })]);
			hook.refresh();
			await vi.waitFor(() => expect(hook.sessions()[0].state?.completion?.sequence).toBe(3));
			expect(hook.sessions()[0].unseen).toBe(true);
			emit("completed");
			expect(hook.sessions()[0].unseen).toBe(false);
		} finally {
			dispose();
		}
	});
});

/**
 * Create a deferred promise we can resolve/reject manually.
 * This lets us control exactly when the RPC completes so we can
 * inspect intermediate signal states.
 */
function deferred<T>() {
	// eslint-disable-next-line @typescript-eslint/no-unused-vars
	let resolve = (_value: T): void => {};
	// eslint-disable-next-line @typescript-eslint/no-unused-vars
	let reject = (_reason: unknown): void => {};
	const promise = new Promise<T>((res, rej) => {
		resolve = res;
		reject = rej;
	});
	return { promise, resolve, reject };
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("useSessions — refreshing signal", () => {
	beforeEach(() => {
		vi.useFakeTimers();
		vi.clearAllMocks();
	});

	afterEach(() => {
		vi.useRealTimers();
	});

	it("refreshing is false initially (before initial fetch resolves)", async () => {
		// The initial fetch is fire-and-forget; refreshing should still be false
		// because only an explicit refresh() sets it to true.
		const d = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(d.promise as Promise<never>);

		let refreshing: () => boolean = () => false;

		const dispose = createRoot((dispose) => {
			const hook = useSessions();
			refreshing = hook.refreshing;
			return dispose;
		});

		expect(refreshing()).toBe(false);

		// Clean up
		d.resolve([]);
		await d.promise;
		dispose();
	});

	it("refresh() sets refreshing to true immediately", async () => {
		// Resolve the initial fetch first so we start from a clean state
		const initialD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(initialD.promise as Promise<never>);

		let refreshing: () => boolean = () => false;
		let refresh: () => void = () => {};

		const dispose = createRoot((dispose) => {
			const hook = useSessions();
			refreshing = hook.refreshing;
			refresh = hook.refresh;
			return dispose;
		});

		// Complete initial fetch
		initialD.resolve([]);
		await initialD.promise;
		expect(refreshing()).toBe(false);

		// Now set up a deferred for the refresh call
		const refreshD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(refreshD.promise as Promise<never>);

		refresh();

		// refreshing should be true synchronously after calling refresh()
		expect(refreshing()).toBe(true);

		// Clean up
		refreshD.resolve([]);
		await refreshD.promise;
		dispose();
	});

	it("refreshing returns to false after successful fetch", async () => {
		const initialD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(initialD.promise as Promise<never>);

		let refreshing: () => boolean = () => false;
		let refresh: () => void = () => {};

		const dispose = createRoot((dispose) => {
			const hook = useSessions();
			refreshing = hook.refreshing;
			refresh = hook.refresh;
			return dispose;
		});

		initialD.resolve([]);
		await initialD.promise;

		const refreshD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(refreshD.promise as Promise<never>);

		refresh();
		expect(refreshing()).toBe(true);

		// Resolve the refresh fetch
		refreshD.resolve([makeSession("s1")]);
		await refreshD.promise;

		// Allow microtasks to flush — the async fetchSessions() needs several
		// ticks: the await inside the try, then the finally block.
		await vi.advanceTimersByTimeAsync(0);

		expect(refreshing()).toBe(false);

		dispose();
	});

	it("refreshing returns to false after failed fetch", async () => {
		const initialD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(initialD.promise as Promise<never>);

		let refreshing: () => boolean = () => false;
		let refresh: () => void = () => {};

		const dispose = createRoot((dispose) => {
			const hook = useSessions();
			refreshing = hook.refreshing;
			refresh = hook.refresh;
			return dispose;
		});

		initialD.resolve([]);
		await initialD.promise;

		const refreshD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(refreshD.promise as Promise<never>);

		refresh();
		expect(refreshing()).toBe(true);

		// Reject the refresh fetch
		refreshD.reject(new Error("network down"));
		await refreshD.promise.catch(() => {}); // swallow rejection

		// Allow microtasks to flush
		await Promise.resolve();

		expect(refreshing()).toBe(false);

		dispose();
	});

	it("sessions are updated after a successful refresh", async () => {
		const initialD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(initialD.promise as Promise<never>);

		let sessions: () => SessionInfo[] = () => [];
		let refresh: () => void = () => {};

		const dispose = createRoot((dispose) => {
			const hook = useSessions();
			sessions = hook.sessions;
			refresh = hook.refresh;
			return dispose;
		});

		initialD.resolve([]);
		await initialD.promise;
		await Promise.resolve();
		expect(sessions()).toEqual([]);

		const refreshD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(refreshD.promise as Promise<never>);

		refresh();

		const newSessions = [makeSession("s1"), makeSession("s2")];
		refreshD.resolve(newSessions);
		await refreshD.promise;
		await Promise.resolve();

		expect(sessions()).toEqual(newSessions);

		dispose();
	});

	it("error is set after a failed refresh and cleared after success", async () => {
		const initialD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(initialD.promise as Promise<never>);

		let error: () => string | null = () => null;
		let refresh: () => void = () => {};

		const dispose = createRoot((dispose) => {
			const hook = useSessions();
			error = hook.error;
			refresh = hook.refresh;
			return dispose;
		});

		initialD.resolve([]);
		await initialD.promise;
		await Promise.resolve();
		expect(error()).toBeNull();

		// Trigger a failed refresh
		const failD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(failD.promise as Promise<never>);
		refresh();

		failD.reject(new Error("server error"));
		await failD.promise.catch(() => {});
		await Promise.resolve();

		expect(error()).toBe("Could not connect to the server.");

		// Trigger a successful refresh — should clear the error
		const successD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(successD.promise as Promise<never>);
		refresh();

		successD.resolve([makeSession("s1")]);
		await successD.promise;
		await Promise.resolve();

		expect(error()).toBeNull();

		dispose();
	});

	it("loading transitions from true to false after initial fetch", async () => {
		const initialD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(initialD.promise as Promise<never>);

		let loading: () => boolean = () => false;

		const dispose = createRoot((dispose) => {
			const hook = useSessions();
			loading = hook.loading;
			return dispose;
		});

		// loading starts true
		expect(loading()).toBe(true);

		initialD.resolve([]);
		await initialD.promise;
		await Promise.resolve();

		// loading is false after initial fetch completes
		expect(loading()).toBe(false);

		dispose();
	});

	it("session-state-changed SSE with activity updates session in-place", async () => {
		const initialD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(initialD.promise as Promise<never>);

		let sessions: () => SessionInfo[] = () => [];

		const dispose = createRoot((dispose) => {
			const hook = useSessions();
			sessions = hook.sessions;
			return dispose;
		});

		initialD.resolve([
			makeSession("s1", {
				state: {
					awaiting_input: false,
					rate_limited: false,
					shell_state: "busy",
					last_activity_ms: Date.now(),
				},
			}),
		]);
		await initialD.promise;
		await Promise.resolve();

		expect(sessions()[0].state?.shell_state).toBe("busy");

		const handler = sseHandlers.get("session-state-changed");
		expect(handler).toBeDefined();

		handler!({
			session_id: "s1",
			state: { activity: "idle", awaiting_input: false, rate_limited: false, last_activity_ms: 2 },
		});

		expect(sessions()[0].state?.activity).toBe("idle");

		dispose();
	});

	it("session-state-changed SSE ignores unknown session IDs", async () => {
		const initialD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValue(initialD.promise as Promise<never>);

		let sessions: () => SessionInfo[] = () => [];

		const dispose = createRoot((dispose) => {
			const hook = useSessions();
			sessions = hook.sessions;
			return dispose;
		});

		initialD.resolve([
			makeSession("s1", {
				state: {
					awaiting_input: false,
					rate_limited: false,
					shell_state: "busy",
					last_activity_ms: Date.now(),
				},
			}),
		]);
		await initialD.promise;
		await Promise.resolve();

		const handler = sseHandlers.get("session-state-changed");
		handler!({
			session_id: "unknown",
			state: { activity: "idle", awaiting_input: false, rate_limited: false, last_activity_ms: 2 },
		});

		expect(sessions()[0].state?.shell_state).toBe("busy");

		dispose();
	});

	it("poll interval triggers fetchSessions periodically", async () => {
		const initialD = deferred<SessionInfo[]>();
		mockRpc.mockReturnValueOnce(initialD.promise as Promise<never>);

		const dispose = createRoot((dispose) => {
			useSessions();
			return dispose;
		});

		// Complete initial fetch
		initialD.resolve([]);
		await initialD.promise;

		// rpc was called once for the initial fetch
		expect(mockRpc).toHaveBeenCalledTimes(1);

		// Set up a resolved promise for the next poll
		mockRpc.mockResolvedValue([] as never);

		// Advance past one poll interval (3000ms)
		await vi.advanceTimersByTimeAsync(3000);

		expect(mockRpc).toHaveBeenCalledTimes(2);

		// Advance another interval
		await vi.advanceTimersByTimeAsync(3000);

		expect(mockRpc).toHaveBeenCalledTimes(3);

		dispose();
	});
});

/** Build a SessionInfo carrying a shell_state, as the server sends it. */
function makeStatefulSession(id: string, shellState: string): SessionInfo {
	return makeSession(id, {
		state: {
			awaiting_input: false,
			rate_limited: false,
			shell_state: shellState,
			last_activity_ms: 1,
		},
	});
}

describe("useSessions — SSE subscription", () => {
	beforeEach(() => {
		vi.useFakeTimers();
		vi.clearAllMocks();
		sseHandlers.clear();
	});

	afterEach(() => {
		vi.useRealTimers();
	});

	it("opens one filtered subscription covering only the events it handles", async () => {
		mockRpc.mockResolvedValue([] as never);

		const dispose = createRoot((d) => {
			useSessions();
			return d;
		});

		try {
			await vi.advanceTimersByTimeAsync(0);

			// `subscribeEvents` derives the `?types=` query from the handler keys, so
			// one call with exactly these keys is what keeps the client from
			// receiving and parsing every event kind the backend publishes.
			expect(mockSubscribeEvents).toHaveBeenCalledTimes(1);
			const handlers = mockSubscribeEvents.mock.calls[0][0];
			expect(Object.keys(handlers).sort()).toEqual([
				"chat-view-changed",
				"session-closed",
				"session-created",
				"session-state-changed",
			]);
		} finally {
			dispose();
		}
	});

	it("session-created and session-closed each trigger a refetch", async () => {
		mockRpc.mockResolvedValue([] as never);

		const dispose = createRoot((d) => {
			useSessions();
			return d;
		});

		await vi.advanceTimersByTimeAsync(0);
		expect(mockRpc).toHaveBeenCalledTimes(1);

		sseHandlers.get("session-created")!({ session_id: "s1", cwd: "/tmp/s1" });
		await vi.advanceTimersByTimeAsync(0);
		expect(mockRpc).toHaveBeenCalledTimes(2);

		sseHandlers.get("session-closed")!({ session_id: "s1" });
		await vi.advanceTimersByTimeAsync(0);
		expect(mockRpc).toHaveBeenCalledTimes(3);

		dispose();
	});
});

describe("useSessions — poll reconciliation", () => {
	beforeEach(() => {
		vi.useFakeTimers();
		vi.clearAllMocks();
	});

	afterEach(() => {
		vi.useRealTimers();
	});

	it("a poll that changes nothing keeps every session object identity", async () => {
		// The server rebuilds each SessionInfo from scratch on every request, so
		// the poll always sees fresh objects with identical content.
		mockRpc.mockImplementation(() => Promise.resolve([makeSession("s1"), makeSession("s2")]) as never);

		let sessions: () => SessionInfo[] = () => [];
		const dispose = createRoot((d) => {
			sessions = useSessions().sessions;
			return d;
		});

		await vi.advanceTimersByTimeAsync(0);
		const first = sessions();
		expect(first).toHaveLength(2);

		await vi.advanceTimersByTimeAsync(3000);

		expect(sessions()[0]).toBe(first[0]);
		expect(sessions()[1]).toBe(first[1]);
		// Nothing changed at all, so even the list identity must survive —
		// otherwise every memo and <For> downstream re-runs 20 times a minute.
		expect(sessions()).toBe(first);

		dispose();
	});

	it("only the session whose payload changed gets a new object", async () => {
		let shellState = "busy";
		mockRpc.mockImplementation(
			() => Promise.resolve([makeStatefulSession("s1", shellState), makeSession("s2")]) as never,
		);

		let sessions: () => SessionInfo[] = () => [];
		const dispose = createRoot((d) => {
			sessions = useSessions().sessions;
			return d;
		});

		await vi.advanceTimersByTimeAsync(0);
		const first = sessions();

		shellState = "idle";
		await vi.advanceTimersByTimeAsync(3000);

		expect(sessions()[0]).not.toBe(first[0]);
		expect(sessions()[0].state?.shell_state).toBe("idle");
		expect(sessions()[1]).toBe(first[1]);

		dispose();
	});

	it("survivors keep identity when a session is added and another removed", async () => {
		let payload = [makeSession("s1"), makeSession("s2")];
		mockRpc.mockImplementation(() => Promise.resolve(payload.map((s) => ({ ...s }))) as never);

		let sessions: () => SessionInfo[] = () => [];
		const dispose = createRoot((d) => {
			sessions = useSessions().sessions;
			return d;
		});

		await vi.advanceTimersByTimeAsync(0);
		const first = sessions();

		payload = [makeSession("s2"), makeSession("s3")];
		await vi.advanceTimersByTimeAsync(3000);

		expect(sessions().map((s) => s.session_id)).toEqual(["s2", "s3"]);
		expect(sessions()[0]).toBe(first[1]);

		dispose();
	});
});

/** Swap `document.visibilityState` and fire the matching event. */
function setVisibility(state: "visible" | "hidden") {
	Object.defineProperty(document, "visibilityState", { value: state, configurable: true });
	document.dispatchEvent(new Event("visibilitychange"));
}

describe("useSessions — visibility gating", () => {
	beforeEach(() => {
		vi.useFakeTimers();
		vi.clearAllMocks();
		setVisibility("visible");
	});

	afterEach(() => {
		vi.useRealTimers();
		setVisibility("visible");
	});

	it("stops polling while the page is hidden", async () => {
		mockRpc.mockResolvedValue([] as never);

		const dispose = createRoot((d) => {
			useSessions();
			return d;
		});

		await vi.advanceTimersByTimeAsync(0);
		expect(mockRpc).toHaveBeenCalledTimes(1); // initial fetch

		setVisibility("hidden");
		await vi.advanceTimersByTimeAsync(30_000); // ten poll intervals

		expect(mockRpc).toHaveBeenCalledTimes(1);

		dispose();
	});

	it("refetches immediately when the page becomes visible again", async () => {
		mockRpc.mockResolvedValue([] as never);

		const dispose = createRoot((d) => {
			useSessions();
			return d;
		});

		try {
			await vi.advanceTimersByTimeAsync(0);
			setVisibility("hidden");
			await vi.advanceTimersByTimeAsync(30_000);
			expect(mockRpc).toHaveBeenCalledTimes(1);

			setVisibility("visible");
			await vi.advanceTimersByTimeAsync(0);

			// Visible again: catch up at once rather than showing stale state for 3s.
			expect(mockRpc).toHaveBeenCalledTimes(2);

			// And resume the regular cadence.
			await vi.advanceTimersByTimeAsync(3000);
			expect(mockRpc).toHaveBeenCalledTimes(3);
		} finally {
			dispose();
		}
	});

	it("does not poll at all when mounted on a hidden page", async () => {
		mockRpc.mockResolvedValue([] as never);
		setVisibility("hidden");

		const dispose = createRoot((d) => {
			useSessions();
			return d;
		});

		await vi.advanceTimersByTimeAsync(0);
		// The initial fetch still runs — a hidden page may become visible at any
		// moment and must not start from an empty list.
		expect(mockRpc).toHaveBeenCalledTimes(1);

		await vi.advanceTimersByTimeAsync(30_000);
		expect(mockRpc).toHaveBeenCalledTimes(1);

		dispose();
	});
});

describe("offline polling", () => {
	beforeEach(() => vi.useFakeTimers());
	afterEach(() => vi.useRealTimers());

	/** Plausible bug: a dead server is polled every 3s forever, draining the phone battery. */
	it("backs off while polls fail and a manual refresh retries at once", async () => {
		mockRpc.mockReset().mockRejectedValue(new Error("offline"));
		let hook!: ReturnType<typeof useSessions>;
		const dispose = createRoot((dispose) => {
			hook = useSessions();
			return dispose;
		});
		await vi.advanceTimersByTimeAsync(0);
		expect(mockRpc).toHaveBeenCalledTimes(1);
		// failure 1 waits 3s, failure 2 waits 6s: the 6s mark polls once, the 9s mark does not
		await vi.advanceTimersByTimeAsync(3000);
		expect(mockRpc).toHaveBeenCalledTimes(2);
		await vi.advanceTimersByTimeAsync(3000);
		expect(mockRpc).toHaveBeenCalledTimes(2);
		await vi.advanceTimersByTimeAsync(3000);
		expect(mockRpc).toHaveBeenCalledTimes(3);
		hook.refresh();
		await vi.advanceTimersByTimeAsync(0);
		expect(mockRpc).toHaveBeenCalledTimes(4);
		dispose();
	});

	/** Plausible bug: 401/403 counted as an outage, so the UI says "retrying" instead of "sign in". */
	it("flags an auth failure and clears it on success", async () => {
		mockRpc.mockReset().mockRejectedValueOnce(Object.assign(new Error("RPC failed: 401"), { status: 401 }));
		let hook!: ReturnType<typeof useSessions>;
		const dispose = createRoot((dispose) => {
			hook = useSessions();
			return dispose;
		});
		await vi.advanceTimersByTimeAsync(0);
		expect(hook.authError()).toBe(true);
		mockRpc.mockResolvedValue([] as never);
		hook.refresh();
		await vi.advanceTimersByTimeAsync(0);
		expect(hook.authError()).toBe(false);
		dispose();
	});

	it("pollDelayMs doubles from 3s and caps at 30s; only 401/403 are auth errors", () => {
		expect([0, 1, 2, 3, 4, 9].map(pollDelayMs)).toEqual([3000, 6000, 12000, 24000, 30000, 30000]);
		expect(isAuthError(Object.assign(new Error("x"), { status: 403 }))).toBe(true);
		expect(isAuthError(Object.assign(new Error("x"), { status: 500 }))).toBe(false);
		expect(isAuthError(new Error("offline"))).toBe(false);
	});
});

// Catches: mobile Chat opens another EventSource or refreshes unrelated PTYs.
describe("shared mobile chat wake", () => {
	it("routes only the watched session through the existing SSE subscription and releases it", async () => {
		mockRpc.mockResolvedValue([] as never);
		mockSubscribeEvents.mockClear();
		let hook!: ReturnType<typeof useSessions>;
		const dispose = createRoot((dispose) => {
			hook = useSessions();
			return dispose;
		});
		const wake = vi.fn();
		const unwatch = await hook.subscribeChatWake("watched", wake);
		expect(mockSubscribeEvents).toHaveBeenCalledTimes(1);
		sseHandlers.get("chat-view-changed")?.({ session_id: "other" });
		expect(wake).not.toHaveBeenCalled();
		sseHandlers.get("chat-view-changed")?.({ session_id: "watched" });
		expect(wake).toHaveBeenCalledTimes(1);
		unwatch();
		sseHandlers.get("chat-view-changed")?.({ session_id: "watched" });
		expect(wake).toHaveBeenCalledTimes(1);
		dispose();
	});
});
