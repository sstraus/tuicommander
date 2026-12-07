import { beforeEach, describe, expect, it, vi } from "vitest";
import type { reconcileActivityOrder as ReconcileFn } from "../../utils/activitySnapshot";

const mockInvoke = vi.fn().mockResolvedValue(undefined);

vi.mock("@tauri-apps/api/core", () => ({
	invoke: mockInvoke,
}));

describe("activitySnapshot", () => {
	let buildActivitySnapshot: typeof import("../../utils/activitySnapshot").buildActivitySnapshot;
	let snapshotToRows: typeof import("../../panelAdapters/activity").snapshotToRows;
	let terminalsStore: typeof import("../../stores/terminals").terminalsStore;
	let globalWorkspaceStore: typeof import("../../stores/globalWorkspace").globalWorkspaceStore;

	beforeEach(async () => {
		vi.resetModules();
		mockInvoke.mockReset().mockResolvedValue(undefined);
		vi.doMock("@tauri-apps/api/core", () => ({ invoke: mockInvoke }));

		const termMod = await import("../../stores/terminals");
		terminalsStore = termMod.terminalsStore;
		const gwMod = await import("../../stores/globalWorkspace");
		globalWorkspaceStore = gwMod.globalWorkspaceStore;
		const snapMod = await import("../../utils/activitySnapshot");
		buildActivitySnapshot = snapMod.buildActivitySnapshot;
		snapshotToRows = (await import("../../panelAdapters/activity")).snapshotToRows;
	});

	it("returns empty terminals array when none exist", () => {
		const snap = buildActivitySnapshot();
		expect(snap.terminals).toEqual([]);
	});

	it("includes all terminal fields in snapshot", () => {
		const id = terminalsStore.add({
			name: "Terminal 1",
			sessionId: "sess1",
			cwd: "/Users/test/project",
			fontSize: 14,
			awaitingInput: null,
			agentType: "claude",
		});
		terminalsStore.update(id, {
			sessionActivity: "busy",
			agentIntent: "Writing tests",
			lastPrompt: "Write tests for panelSync",
		});

		const snap = buildActivitySnapshot();
		expect(snap.terminals).toHaveLength(1);

		const t = snap.terminals[0];
		expect(t.id).toBe(id);
		expect(t.name).toBe("Terminal 1");
		expect(t.activity).toBe("busy");
		expect(t.sessionId).toBe("sess1");
		expect(t.agentType).toBe("claude");
		expect(t.agentIntent).toBe("Writing tests");
		expect(t.currentTask).toBeNull(); // claude agentType suppresses currentTask
		expect(t.lastPrompt).toBe("Write tests for panelSync");
		expect(t.cwd).toBe("/Users/test/project");
		expect(typeof t.isActive).toBe("boolean");
		expect(typeof t.isPromoted).toBe("boolean");
	});

	it("shows currentTask for non-claude agents", () => {
		const id = terminalsStore.add({
			name: "Terminal 2",
			sessionId: "sess2",
			cwd: null,
			fontSize: 14,
			awaitingInput: null,
			agentType: "opencode",
		});
		terminalsStore.update(id, { currentTask: "Running migration" });

		const snap = buildActivitySnapshot();
		expect(snap.terminals[0].currentTask).toBe("Running migration");
	});

	it("reflects isPromoted from globalWorkspaceStore", () => {
		const id = terminalsStore.add({
			name: "Terminal 3",
			sessionId: null,
			cwd: null,
			fontSize: 14,
			awaitingInput: null,
		});
		globalWorkspaceStore.togglePromote(id);

		const snap = buildActivitySnapshot();
		expect(snap.terminals[0].isPromoted).toBe(true);
	});

	it("keeps completed snapshot rows idle-styled despite a stale busy debounce", () => {
		const id = terminalsStore.add({
			name: "Terminal 4",
			sessionId: "sess4",
			cwd: null,
			fontSize: 14,
			awaitingInput: null,
			agentType: "codex",
		});
		terminalsStore.update(id, { shellState: "busy", sessionActivity: "completed" });

		const row = snapshotToRows(buildActivitySnapshot())[0];
		expect(row.status.label).toBe("Completed");
		expect(row.isWorking).toBe(false);
	});

	it("renders an omitted busy session as exited rather than working", () => {
		const row = snapshotToRows({
			terminals: [
				{
					id: "omitted-session",
					name: "Terminal 5",
					project: null,
					activity: "unknown",
					sessionId: null,
					agentType: "claude",
					agentIntent: null,
					currentTask: null,
					lastPrompt: null,
					activeSubTasks: 0,
					cwd: null,
					lastDataAt: null,
					idleSince: null,
					isActive: false,
					isPromoted: false,
					subAgentTag: null,
				},
			],
		})[0];
		expect(row.status.label).toBe("—");
		expect(row.isWorking).toBe(false);
	});
});

describe("reconcileActivityOrder", () => {
	let reconcileActivityOrder: typeof ReconcileFn;
	beforeEach(async () => {
		vi.resetModules();
		vi.doMock("@tauri-apps/api/core", () => ({ invoke: mockInvoke }));
		reconcileActivityOrder = (await import("../../utils/activitySnapshot")).reconcileActivityOrder;
	});

	const working = (set: Set<string>) => (id: string) => set.has(id);

	it("partitions working-first, idle-second, each in first-seen order", () => {
		const spine: string[] = [];
		const order = reconcileActivityOrder(spine, ["a", "b", "c", "d"], working(new Set(["b", "d"])));
		expect(order).toEqual(["b", "d", "a", "c"]);
	});

	it("keeps a terminal in place while its working state is unchanged", () => {
		const spine: string[] = [];
		const w = new Set(["a", "b"]);
		const first = reconcileActivityOrder(spine, ["a", "b", "c"], working(w));
		// Recompute with the SAME states — order must be identical (no avanti-e-indietro).
		const second = reconcileActivityOrder(spine, ["a", "b", "c"], working(w));
		expect(second).toEqual(first);
	});

	it("moves a terminal only when it crosses the working/idle boundary", () => {
		const spine: string[] = [];
		reconcileActivityOrder(spine, ["a", "b", "c"], working(new Set(["a"])));
		// b flips to working — it joins the working group at its spine position.
		const after = reconcileActivityOrder(spine, ["a", "b", "c"], working(new Set(["a", "b"])));
		expect(after).toEqual(["a", "b", "c"]);
	});

	it("appends newly-seen terminals at the end of their group", () => {
		const spine: string[] = [];
		reconcileActivityOrder(spine, ["a", "b"], working(new Set(["a"])));
		const after = reconcileActivityOrder(spine, ["a", "b", "c"], working(new Set(["a", "c"])));
		// c is new + working → after existing working 'a'; idle 'b' stays last.
		expect(after).toEqual(["a", "c", "b"]);
	});

	it("drops removed terminals while preserving relative order", () => {
		const spine: string[] = [];
		reconcileActivityOrder(spine, ["a", "b", "c"], working(new Set()));
		const after = reconcileActivityOrder(spine, ["a", "c"], working(new Set()));
		expect(after).toEqual(["a", "c"]);
		expect(spine).toEqual(["a", "c"]);
	});
});

describe("displayTask", () => {
	let displayTask: typeof import("../../utils/displayTask").displayTask;

	beforeEach(async () => {
		vi.resetModules();
		displayTask = (await import("../../utils/displayTask")).displayTask;
	});

	it("drops a task that only restates the status badge next to it", () => {
		// "Working / Working" costs a line and carries nothing.
		expect(displayTask("Working", "codex")).toBeNull();
		expect(displayTask("working", "codex")).toBeNull();
		expect(displayTask("  Idle  ", "codex")).toBeNull();
		expect(displayTask("Waiting for input", "codex")).toBeNull();
		expect(displayTask("Rate limited", "codex")).toBeNull();
	});

	it("drops every Claude verb, matching the badge wording or not", () => {
		// Claude cycles decorative spinner words that mean "working" without
		// saying it, so no exact match can catch them.
		expect(displayTask("Undulating", "claude")).toBeNull();
		expect(displayTask("Crunching", "claude")).toBeNull();
		expect(displayTask("Reading files", "claude")).toBeNull();
	});

	it("keeps a real task that merely starts like a status word", () => {
		// The match is exact: this one says something the badge does not.
		expect(displayTask("Waiting for background terminal", "codex")).toBe("Waiting for background terminal");
		expect(displayTask("Working on the parser", "codex")).toBe("Working on the parser");
	});

	it("has nothing to show when the agent reported no task", () => {
		expect(displayTask(null, "codex")).toBeNull();
		expect(displayTask(undefined, "codex")).toBeNull();
		expect(displayTask("", "codex")).toBeNull();
	});

	it("applies the same rule to a session with no known agent", () => {
		expect(displayTask("Working", null)).toBeNull();
		expect(displayTask("Waiting for background terminal", null)).toBe("Waiting for background terminal");
	});
});
