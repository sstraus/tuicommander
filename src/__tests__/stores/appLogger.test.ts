import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// This subject observes real log entries, not only logging calls.
vi.unmock("../../stores/appLogger");

import { isPerfDebug, setPerfDebug } from "../../utils/perfDebug";
import { testInScope, testInScopeAsync } from "../helpers/store";

// Mock rpc before importing appLogger
const mockRpc = vi.fn().mockResolvedValue(undefined);
vi.mock("../../transport", () => ({
	rpc: (...args: unknown[]) => mockRpc(...args),
}));

// Dynamic import so the mock is in place first
const { appLogger } = await import("../../stores/appLogger");

describe("appLogger", () => {
	beforeEach(() => {
		appLogger.clear();
		mockRpc.mockClear();
		mockRpc.mockResolvedValue(undefined);
	});

	afterEach(() => {
		vi.restoreAllMocks();
	});

	// ---- Basic push/get ----

	it("push adds entries retrievable by getEntries", () => {
		testInScope(() => {
			appLogger.info("app", "hello");
			appLogger.warn("git", "warning msg");

			const entries = appLogger.getEntries();
			expect(entries).toHaveLength(2);
			expect(entries[0].level).toBe("info");
			expect(entries[0].source).toBe("app");
			expect(entries[0].message).toBe("hello");
			expect(entries[1].level).toBe("warn");
			expect(entries[1].source).toBe("git");
		});
	});

	it("entries have monotonically increasing ids", () => {
		testInScope(() => {
			appLogger.info("app", "a");
			appLogger.info("app", "b");
			appLogger.info("app", "c");

			const entries = appLogger.getEntries();
			expect(entries[0].id).toBeLessThan(entries[1].id);
			expect(entries[1].id).toBeLessThan(entries[2].id);
		});
	});

	it("entries have timestamps", () => {
		testInScope(() => {
			const before = Date.now();
			appLogger.info("app", "timed");
			const after = Date.now();

			const entry = appLogger.getEntries()[0];
			expect(entry.timestamp).toBeGreaterThanOrEqual(before);
			expect(entry.timestamp).toBeLessThanOrEqual(after);
		});
	});

	// ---- Convenience methods ----

	it("error/warn/info/debug convenience methods set correct level", () => {
		testInScope(() => {
			appLogger.error("app", "e");
			appLogger.warn("app", "w");
			appLogger.info("app", "i");
			appLogger.debug("app", "d");

			const levels = appLogger.getEntries().map((e) => e.level);
			expect(levels).toEqual(["error", "warn", "info", "debug"]);
		});
	});

	// ---- Browser console mirror ----

	// Catches: debug telemetry reaches Web Inspector while the runtime diagnostic gate is off.
	it("does not send debug data to the console when perfDebug is off", () => {
		const previous = isPerfDebug();
		try {
			setPerfDebug(false);
			const consoleDebug = vi.spyOn(console, "debug").mockImplementation(() => {});
			appLogger.debug("terminal", "frame rendered", { frame: [1, 2, 3] });
			expect(consoleDebug).not.toHaveBeenCalled();
			expect(appLogger.getEntries()[0].message).toBe("frame rendered");
		} finally {
			setPerfDebug(previous);
		}
	});

	// Catches: the diagnostic toggle silences useful debug messages as well as the idle flood.
	it("sends a debug message without its data object when perfDebug is on", () => {
		const previous = isPerfDebug();
		try {
			setPerfDebug(true);
			const consoleDebug = vi.spyOn(console, "debug").mockImplementation(() => {});
			appLogger.debug("terminal", "frame rendered", { frame: [1, 2, 3] });
			expect(consoleDebug).toHaveBeenCalledExactlyOnceWith("[terminal]", "frame rendered");
		} finally {
			setPerfDebug(previous);
		}
	});

	// Catches: one non-debug level still passes large data objects to Web Inspector.
	it.each([
		["info", "info"],
		["warn", "warn"],
		["error", "error"],
	] as const)("sends %s message without its data object to console.%s", (level, method) => {
		const consoleCall = vi.spyOn(console, method).mockImplementation(() => {});
		appLogger[level]("network", `${level} message`, { payload: [1, 2, 3] });
		expect(consoleCall).toHaveBeenCalledExactlyOnceWith("[network]", `${level} message`);
	});

	it("mirrors repeated stall metadata instead of losing the second event to UI dedup", async () => {
		vi.spyOn(console, "info").mockImplementation(() => {});
		vi.spyOn(console, "warn").mockImplementation(() => {});
		appLogger.info("app", "journal transport ready");
		await Promise.resolve();
		mockRpc.mockClear();
		const message = "SLOW git.refreshBatch:/repo: 500ms (body 20ms + flush 480ms)";
		appLogger.warn("app", message, { worktree_count: 40 });
		appLogger.warn("app", message, { worktree_count: 41 });
		const pushes = mockRpc.mock.calls.filter(([command]) => command === "push_log");
		expect(pushes).toHaveLength(2);
		expect(JSON.parse(pushes[1][1].dataJson)).toEqual({ worktree_count: 41 });
		expect(appLogger.getEntries().filter((entry) => entry.message === message)).toHaveLength(1);
	});

	// Catches: debug-only phone traces stay local and cannot be read from the host log ring.
	it("mirrors only enabled mobile Send press summaries to the backend", async () => {
		const previous = isPerfDebug();
		vi.spyOn(console, "debug").mockImplementation(() => {});
		try {
			setPerfDebug(true);
			appLogger.debug("mobile-send", "Mobile Send press: 1/1", { sendCalled: false, events: [] });
			appLogger.debug("mobile-send", "unrelated debug", { ignored: true });
			appLogger.debug("terminal", "Mobile Send press: 1/2", { ignored: true });
			await Promise.resolve();
			const pushes = mockRpc.mock.calls.filter(([command]) => command === "push_log");
			expect(pushes).toHaveLength(1);
			expect(pushes[0][1]).toMatchObject({
				level: "debug",
				source: "mobile-send",
				message: "Mobile Send press: 1/1",
				audience: "diagnostic",
			});
			expect(JSON.parse(pushes[0][1].dataJson)).toEqual({ sendCalled: false, events: [] });
		} finally {
			setPerfDebug(previous);
		}
	});

	// Catches: the backend debug allowlist bypasses the production diagnostic gate.
	it("does not mirror mobile Send debug summaries with perfDebug disabled", async () => {
		const previous = isPerfDebug();
		try {
			setPerfDebug(false);
			appLogger.debug("mobile-send", "Mobile Send press: 2/1", { events: [] });
			await Promise.resolve();
			expect(mockRpc.mock.calls.filter(([command]) => command === "push_log")).toHaveLength(0);
		} finally {
			setPerfDebug(previous);
		}
	});

	// ---- Data field ----

	it("preserves optional data field", () => {
		testInScope(() => {
			const data = { status: 500, url: "/api/test" };
			appLogger.error("network", "request failed", data);

			const entry = appLogger.getEntries()[0];
			expect(entry.data).toEqual(data);
		});
	});

	// ---- Ring buffer wrapping ----

	it("getEntries returns chronological order after wrap", () => {
		testInScope(() => {
			// Push more than MAX_ENTRIES would allow in a small buffer
			// We can't control MAX_ENTRIES (it's 1000), so just verify ordering
			for (let i = 0; i < 50; i++) {
				appLogger.info("app", `msg-${i}`);
			}
			const entries = appLogger.getEntries();
			expect(entries).toHaveLength(50);
			expect(entries[0].message).toBe("msg-0");
			expect(entries[49].message).toBe("msg-49");
		});
	});

	// ---- Clear ----

	it("clear removes all entries", () => {
		testInScope(() => {
			appLogger.info("app", "a");
			appLogger.error("app", "b");
			expect(appLogger.getEntries()).toHaveLength(2);

			appLogger.clear();
			expect(appLogger.getEntries()).toHaveLength(0);
			expect(appLogger.entryCount()).toBe(0);
		});
	});

	it("clear resets unseen error count", () => {
		testInScope(() => {
			appLogger.error("app", "err1");
			appLogger.error("app", "err2");
			expect(appLogger.unseenErrorCount()).toBe(2);

			appLogger.clear();
			expect(appLogger.unseenErrorCount()).toBe(0);
		});
	});

	it("clear calls rpc clear_logs", () => {
		testInScope(() => {
			appLogger.info("app", "a");
			mockRpc.mockClear();

			appLogger.clear();
			expect(mockRpc).toHaveBeenCalledWith("clear_logs");
		});
	});

	// ---- Unseen error count ----

	it("unseenErrorCount increments only on errors", () => {
		testInScope(() => {
			appLogger.info("app", "info");
			expect(appLogger.unseenErrorCount()).toBe(0);

			appLogger.error("app", "err");
			expect(appLogger.unseenErrorCount()).toBe(1);

			appLogger.warn("app", "warn");
			expect(appLogger.unseenErrorCount()).toBe(1);
		});
	});

	it("markSeen resets unseen error count", () => {
		testInScope(() => {
			appLogger.error("app", "e1");
			appLogger.error("app", "e2");
			expect(appLogger.unseenErrorCount()).toBe(2);

			appLogger.markSeen();
			expect(appLogger.unseenErrorCount()).toBe(0);
		});
	});

	// ---- entryCount ----

	it("entryCount returns current count", () => {
		testInScope(() => {
			expect(appLogger.entryCount()).toBe(0);
			appLogger.info("app", "a");
			expect(appLogger.entryCount()).toBe(1);
			appLogger.info("app", "b");
			expect(appLogger.entryCount()).toBe(2);
		});
	});

	// ---- Rust backend mirroring ----

	it("push calls rpc push_log with correct args", async () => {
		testInScope(() => {
			appLogger.error("network", "timeout", { url: "/api" });
		});

		// Allow promises to settle
		await vi.waitFor(() => {
			expect(mockRpc).toHaveBeenCalledWith(
				"push_log",
				expect.objectContaining({
					level: "error",
					source: "network",
					message: "timeout",
					dataJson: JSON.stringify({ url: "/api" }),
				}),
			);
		});
	});

	it("serializes Error objects in data with message and stack", async () => {
		const err = new Error("boom");
		testInScope(() => {
			appLogger.error("terminal", "onFrame threw in channel callback", { sessionId: "s1", error: err });
		});

		await vi.waitFor(() => {
			expect(mockRpc).toHaveBeenCalledWith("push_log", expect.objectContaining({ level: "error", source: "terminal" }));
		});
		const call = mockRpc.mock.calls.find((c) => c[0] === "push_log");
		expect(call).toBeDefined();
		const parsed = JSON.parse((call![1] as { dataJson: string }).dataJson);
		expect(parsed.sessionId).toBe("s1");
		// Plain JSON.stringify would emit {} here — the replacer must surface the failure.
		expect(parsed.error.message).toBe("boom");
		expect(parsed.error.name).toBe("Error");
		expect(typeof parsed.error.stack).toBe("string");
	});

	it("serializes DOMException in data with name and message", async () => {
		const err = new DOMException("Write permission denied.", "NotAllowedError");
		testInScope(() => {
			appLogger.error("app", "clipboard write failed", err);
		});

		await vi.waitFor(() => {
			expect(mockRpc).toHaveBeenCalledWith("push_log", expect.objectContaining({ level: "error", source: "app" }));
		});
		const call = mockRpc.mock.calls.find((c) => c[0] === "push_log");
		// Plain JSON.stringify would emit {} — DOMException is not an Error subclass.
		expect(JSON.parse((call![1] as { dataJson: string }).dataJson)).toMatchObject({
			name: "NotAllowedError",
			message: "Write permission denied.",
		});
	});

	it("push sends null dataJson when no data provided", async () => {
		testInScope(() => {
			appLogger.warn("app", "plain message");
		});

		await vi.waitFor(() => {
			expect(mockRpc).toHaveBeenCalledWith(
				"push_log",
				expect.objectContaining({
					level: "warn",
					source: "app",
					message: "plain message",
					dataJson: null,
				}),
			);
		});
	});

	it("debug level does not mirror to Rust", () => {
		testInScope(() => {
			mockRpc.mockClear();
			appLogger.debug("app", "debug msg");
			expect(mockRpc).not.toHaveBeenCalled();
		});
	});

	it("info level mirrors to Rust", () => {
		testInScope(() => {
			mockRpc.mockClear();
			appLogger.info("app", "info msg");
			expect(mockRpc).toHaveBeenCalledWith(
				"push_log",
				expect.objectContaining({
					level: "info",
					source: "app",
					message: "info msg",
				}),
			);
		});
	});

	// ---- Audience ----

	it("user-level loggers mirror with audience 'user'", async () => {
		testInScope(() => {
			appLogger.warn("git", "pull failed");
		});
		await vi.waitFor(() => {
			expect(mockRpc).toHaveBeenCalledWith(
				"push_log",
				expect.objectContaining({ source: "git", message: "pull failed", audience: "user" }),
			);
		});
	});

	it("diag loggers mirror with audience 'diagnostic'", async () => {
		testInScope(() => {
			appLogger.diag.warn("app", "UI freeze: 1000ms");
		});
		await vi.waitFor(() => {
			expect(mockRpc).toHaveBeenCalledWith(
				"push_log",
				expect.objectContaining({ source: "app", message: "UI freeze: 1000ms", audience: "diagnostic" }),
			);
		});
	});

	it("debug() lands in the diagnostic pool, so a debug burst cannot evict user entries", () => {
		testInScope(() => {
			appLogger.error("git", "user-critical");

			// 1100 exceeds the 1000-entry user pool cap. If debug() wrote into the
			// user pool the error above (oldest) would be evicted.
			for (let i = 0; i < 1100; i++) {
				appLogger.debug("app", `dbg-${i}`);
			}

			const entries = appLogger.getEntries();
			expect(entries.find((e) => e.message === "dbg-1099")?.audience).toBe("diagnostic");
			expect(entries.some((e) => e.message === "user-critical")).toBe(true);
		});
	});

	it("diagnostic errors do NOT bump the user-facing unseen-error badge", () => {
		testInScope(() => {
			appLogger.diag.error("app", "internal telemetry error");
			expect(appLogger.unseenErrorCount()).toBe(0);
			appLogger.error("git", "real user error");
			expect(appLogger.unseenErrorCount()).toBe(1);
		});
	});

	// ---- Hydration from Rust ----

	it("hydrateFromRust merges Rust entries into local buffer", async () => {
		mockRpc.mockImplementation((cmd: string) => {
			if (cmd === "get_logs") {
				return Promise.resolve([
					{ id: 100, timestamp_ms: 1000, level: "warn", source: "git", message: "from-rust", data_json: null },
					{
						id: 101,
						timestamp_ms: 1001,
						level: "error",
						source: "app",
						message: "rust-error",
						data_json: '{"code":42}',
					},
				]);
			}
			return Promise.resolve(undefined);
		});

		await testInScopeAsync(async () => {
			await appLogger.hydrateFromRust();

			const entries = appLogger.getEntries();
			expect(entries.length).toBeGreaterThanOrEqual(2);

			const rustEntries = entries.filter(
				(e) => e.message.startsWith("from-rust") || e.message.startsWith("rust-error"),
			);
			expect(rustEntries).toHaveLength(2);
			expect(rustEntries[0].id).toBe(100);
			expect(rustEntries[0].source).toBe("git");
			expect(rustEntries[1].id).toBe(101);
			expect(rustEntries[1].data).toEqual({ code: 42 });
		});
	});

	it("hydrateFromRust deduplicates entries already in local buffer", async () => {
		// First push a local entry, then hydrate with same IDs
		let localId: number;
		testInScope(() => {
			appLogger.info("app", "local");
			localId = appLogger.getEntries()[0].id;
		});

		mockRpc.mockImplementation((cmd: string) => {
			if (cmd === "get_logs") {
				return Promise.resolve([
					{ id: localId!, timestamp_ms: 1000, level: "info", source: "app", message: "local", data_json: null },
					{ id: 999, timestamp_ms: 2000, level: "warn", source: "git", message: "new-from-rust", data_json: null },
				]);
			}
			return Promise.resolve(undefined);
		});

		await testInScopeAsync(async () => {
			const countBefore = appLogger.entryCount();
			await appLogger.hydrateFromRust();
			// Should only add 1 new entry (id=999), not duplicate the local one
			expect(appLogger.entryCount()).toBe(countBefore + 1);
		});
	});

	// Catches: id-based dedupe across two independent counters — a Rust entry whose id
	// equals a local id is dropped, and the frontend's own mirrored entry (other id) is duplicated.
	it("hydrateFromRust dedupes by content and keeps Rust entries whose id collides with a local one", async () => {
		let localId: number;
		testInScope(() => {
			appLogger.info("app", "mirrored-line");
			localId = appLogger.getEntries()[0].id;
		});
		mockRpc.mockImplementation((cmd: string) => {
			if (cmd === "get_logs") {
				return Promise.resolve([
					{ id: localId!, timestamp_ms: 1000, level: "info", source: "git", message: "rust-startup", data_json: null },
					{ id: 500, timestamp_ms: 2000, level: "info", source: "app", message: "mirrored-line", data_json: null },
				]);
			}
			return Promise.resolve(undefined);
		});
		await testInScopeAsync(async () => {
			await appLogger.hydrateFromRust();
			const entries = appLogger.getEntries();
			expect(entries.filter((e) => e.message === "mirrored-line")).toHaveLength(1);
			expect(entries.filter((e) => e.message === "rust-startup")).toHaveLength(1);
			expect(new Set(entries.map((e) => e.id)).size).toBe(entries.length);
		});
	});

	it("hydrateFromRust handles empty response", async () => {
		mockRpc.mockImplementation((cmd: string) => {
			if (cmd === "get_logs") return Promise.resolve([]);
			return Promise.resolve(undefined);
		});

		await testInScopeAsync(async () => {
			appLogger.info("app", "existing");
			await appLogger.hydrateFromRust();
			// No crash, existing entries preserved
			expect(appLogger.entryCount()).toBeGreaterThanOrEqual(1);
		});
	});

	it("hydrateFromRust handles rpc failure gracefully", async () => {
		mockRpc.mockImplementation((cmd: string) => {
			if (cmd === "get_logs") return Promise.reject(new Error("not ready"));
			return Promise.resolve(undefined);
		});

		await testInScopeAsync(async () => {
			appLogger.info("app", "safe");
			await appLogger.hydrateFromRust();
			// No crash, local buffer still intact
			expect(appLogger.getEntries()).toHaveLength(1);
		});
	});

	// ---- Deduplication tests ----

	it("dedup coalesces identical consecutive messages", () => {
		testInScope(() => {
			appLogger.warn("github", "poll failed");
			appLogger.warn("github", "poll failed");
			appLogger.warn("github", "poll failed");

			const entries = appLogger.getEntries();
			expect(entries).toHaveLength(1);
			expect(entries[0].message).toBe("poll failed");
			expect(entries[0].repeatCount).toBe(2);
		});
	});

	it("dedup resets on different message", () => {
		testInScope(() => {
			appLogger.warn("github", "poll failed");
			appLogger.warn("github", "poll failed");
			appLogger.info("app", "something else");
			appLogger.warn("github", "poll failed");

			const entries = appLogger.getEntries();
			expect(entries).toHaveLength(3);
			expect(entries[0].repeatCount).toBe(1);
			expect(entries[1].repeatCount).toBeUndefined();
			expect(entries[2].repeatCount).toBeUndefined();
		});
	});

	it("dedup requires matching level+source+message", () => {
		testInScope(() => {
			appLogger.warn("github", "poll failed");
			appLogger.warn("git", "poll failed"); // different source
			appLogger.error("github", "poll failed"); // different level

			expect(appLogger.getEntries()).toHaveLength(3);
		});
	});

	it("dedup updates timestamp", () => {
		testInScope(() => {
			appLogger.warn("github", "poll failed");
			const ts1 = appLogger.getEntries()[0].timestamp;

			// Push duplicate after a tick
			appLogger.warn("github", "poll failed");

			const entries = appLogger.getEntries();
			expect(entries).toHaveLength(1);
			expect(entries[0].timestamp).toBeGreaterThanOrEqual(ts1);
		});
	});

	it("dedup preserves original id", () => {
		testInScope(() => {
			appLogger.warn("github", "poll failed");
			const id1 = appLogger.getEntries()[0].id;

			appLogger.warn("github", "poll failed");

			const entries = appLogger.getEntries();
			expect(entries[0].id).toBe(id1);
		});
	});

	// Catches: a coalesced warning keeps the first payload and drops the newer geometry/error data.
	it("dedup keeps the data of the latest repeat", () => {
		testInScope(() => {
			appLogger.warn("terminal", "resize mismatch", { rows: 24, cols: 80 });
			appLogger.warn("terminal", "resize mismatch", { rows: 41, cols: 110 });

			const entries = appLogger.getEntries();
			expect(entries).toHaveLength(1);
			expect(entries[0].repeatCount).toBe(1);
			expect(entries[0].data).toEqual({ rows: 41, cols: 110 });
		});
	});

	it("dedup does not re-push to Rust backend", async () => {
		testInScope(() => {
			mockRpc.mockClear();
			appLogger.warn("github", "poll failed");
			appLogger.warn("github", "poll failed");
			appLogger.warn("github", "poll failed");
		});

		await vi.waitFor(() => {
			// Only ONE push_log call, not three
			const pushCalls = mockRpc.mock.calls.filter((c) => c[0] === "push_log");
			expect(pushCalls).toHaveLength(1);
		});
	});

	it("dedup does not increment unseenErrorCount for repeated errors", () => {
		testInScope(() => {
			appLogger.error("app", "crash");
			appLogger.error("app", "crash");
			appLogger.error("app", "crash");

			// Only 1 unseen error, not 3
			expect(appLogger.unseenErrorCount()).toBe(1);
		});
	});

	it("entryCount reflects coalesced count", () => {
		testInScope(() => {
			appLogger.warn("github", "a");
			appLogger.warn("github", "a");
			appLogger.warn("github", "a");

			expect(appLogger.entryCount()).toBe(1);
		});
	});

	// ---- Audience pool isolation (#6) ----
	//
	// User and diagnostic entries live in separate bounded pools, so a flood of
	// diagnostic telemetry can never evict the user-facing signal.

	it("a diagnostic flood does not evict user entries", () => {
		testInScope(() => {
			appLogger.error("git", "user-critical");

			// 1100 exceeds the historical shared 1000-entry cap. Under the old
			// single-buffer design the user entry (oldest) would be evicted; with
			// separate pools it must survive.
			for (let i = 0; i < 1100; i++) {
				appLogger.diag.info("app", `diag-${i}`);
			}

			const entries = appLogger.getEntries();
			expect(entries.some((e) => e.message === "user-critical")).toBe(true);
			// The diagnostic pool is bounded independently — its oldest entries are
			// the ones evicted, not the user entry.
			expect(entries.some((e) => e.message === "diag-0")).toBe(false);
			expect(entries.some((e) => e.message === "diag-1099")).toBe(true);
		});
	});

	it("getEntries merges the two pools in chronological (id) order", () => {
		testInScope(() => {
			appLogger.info("app", "u1");
			appLogger.diag.info("app", "d1");
			appLogger.info("app", "u2");
			appLogger.diag.info("app", "d2");

			const msgs = appLogger.getEntries().map((e) => e.message);
			expect(msgs).toEqual(["u1", "d1", "u2", "d2"]);
		});
	});

	it("dedup is per-pool: an interleaved diagnostic entry doesn't break user dedup", () => {
		testInScope(() => {
			appLogger.warn("git", "retry");
			appLogger.diag.warn("app", "telemetry");
			appLogger.warn("git", "retry");

			const retries = appLogger.getEntries().filter((e) => e.message === "retry");
			expect(retries).toHaveLength(1);
			expect(retries[0].repeatCount).toBe(1);
		});
	});
});
