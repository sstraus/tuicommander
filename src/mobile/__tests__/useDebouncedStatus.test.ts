import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SessionInfo, SessionState } from "../useSessions";
import { useDebouncedStatus } from "../utils/useDebouncedStatus";

function makeSession(overrides: Partial<SessionState> = {}): SessionInfo {
	return {
		session_id: "test",
		cwd: "/tmp",
		worktree_path: null,
		worktree_branch: null,
		state: {
			awaiting_input: false,
			rate_limited: false,
			activity: "idle",
			last_activity_ms: Date.now(),
			...overrides,
		},
	};
}

describe("useDebouncedStatus", () => {
	beforeEach(() => {
		vi.useFakeTimers();
	});
	afterEach(() => {
		vi.useRealTimers();
	});

	it("returns idle for an idle session", () => {
		let status!: () => string;
		const dispose = createRoot((d) => {
			status = useDebouncedStatus(() => makeSession());
			return d;
		});
		expect(status()).toBe("idle");
		dispose();
	});

	it("returns busy immediately when initialized busy", () => {
		let status!: () => string;
		const dispose = createRoot((d) => {
			status = useDebouncedStatus(() => makeSession({ activity: "busy" }));
			return d;
		});
		expect(status()).toBe("busy");
		dispose();
	});

	it("transitions to busy when signal changes", () => {
		let status!: () => string;
		let set!: (s: SessionInfo) => void;
		const dispose = createRoot((d) => {
			const [session, setSession] = createSignal(makeSession());
			set = setSession;
			status = useDebouncedStatus(session);
			return d;
		});
		expect(status()).toBe("idle");
		set(makeSession({ activity: "busy" }));
		expect(status()).toBe("busy");
		dispose();
	});

	it("holds busy for 2s after transition to idle", () => {
		let status!: () => string;
		let set!: (s: SessionInfo) => void;
		const dispose = createRoot((d) => {
			const [session, setSession] = createSignal(makeSession({ activity: "busy" }));
			set = setSession;
			status = useDebouncedStatus(session);
			return d;
		});
		expect(status()).toBe("busy");

		set(makeSession({ activity: "idle" }));
		expect(status()).toBe("busy"); // Still in hold

		vi.advanceTimersByTime(1500);
		expect(status()).toBe("busy"); // Still holding

		vi.advanceTimersByTime(500);
		expect(status()).toBe("idle"); // Hold expired at 2s

		dispose();
	});

	it("cancels cooldown if busy resumes during hold", () => {
		let status!: () => string;
		let set!: (s: SessionInfo) => void;
		const dispose = createRoot((d) => {
			const [session, setSession] = createSignal(makeSession({ activity: "busy" }));
			set = setSession;
			status = useDebouncedStatus(session);
			return d;
		});

		set(makeSession({ activity: "idle" }));
		expect(status()).toBe("busy");

		vi.advanceTimersByTime(500);
		set(makeSession({ activity: "busy" }));
		expect(status()).toBe("busy");

		vi.advanceTimersByTime(2000);
		expect(status()).toBe("busy"); // Timer was cancelled

		dispose();
	});

	it("question overrides busy hold immediately", () => {
		let status!: () => string;
		let set!: (s: SessionInfo) => void;
		const dispose = createRoot((d) => {
			const [session, setSession] = createSignal(makeSession({ activity: "busy" }));
			set = setSession;
			status = useDebouncedStatus(session);
			return d;
		});

		set(makeSession({ activity: "question" }));
		expect(status()).toBe("question");

		dispose();
	});

	it("error overrides busy hold immediately", () => {
		let status!: () => string;
		let set!: (s: SessionInfo) => void;
		const dispose = createRoot((d) => {
			const [session, setSession] = createSignal(makeSession({ activity: "busy" }));
			set = setSession;
			status = useDebouncedStatus(session);
			return d;
		});

		set(makeSession({ activity: "error" }));
		expect(status()).toBe("error");

		dispose();
	});

	it("stalled agent overrides busy hold immediately", () => {
		let status!: () => string;
		let set!: (s: SessionInfo) => void;
		const dispose = createRoot((d) => {
			const [session, setSession] = createSignal(makeSession({ activity: "busy" }));
			set = setSession;
			status = useDebouncedStatus(session);
			return d;
		});

		set(makeSession({ activity: "stalled", agent_type: "claude" }));
		expect(status()).toBe("stalled");

		dispose();
	});
});
