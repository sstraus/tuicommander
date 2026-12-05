import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { destroyAgentActivity, initAgentActivity } from "../../features/agentActivity";
import { activityStore } from "../../stores/activityStore";
import { appLogger } from "../../stores/appLogger";
import { statusBarTicker } from "../../stores/statusBarTicker";
import { terminalsStore } from "../../stores/terminals";
import { terminalActivityOf } from "../../utils/terminalActivityOf";
import { isWorkingActivity, terminalActivity } from "../../utils/terminalVisualState";

describe("terminalActivity", () => {
	const agent = { agentType: "claude", awaitingInput: null };

	// Catches: a counter that reads agent_state alone and counts a stalled agent as working.
	it("classifies a stalled working agent as stalled, not working", () => {
		const activity = terminalActivity({ ...agent, agentState: "working", shellState: "busy", stalled: true });
		expect(activity).toBe("stalled");
		expect(isWorkingActivity(activity)).toBe(false);
	});

	// Catches: the pill reading the composer state and calling an agent with running descendants idle.
	it("classifies an idle composer with agent-owned work as working background", () => {
		const activity = terminalActivity({ ...agent, agentState: "working", shellState: "idle", backgroundWork: true });
		expect(activity).toBe("background");
		expect(isWorkingActivity(activity)).toBe(true);
	});

	// Catches: a debounced raw busy overriding the backend's completed snapshot.
	it("ignores the debounced shell busy once the agent has a snapshot", () => {
		expect(terminalActivity({ ...agent, agentState: "completed", shellState: "idle", debouncedBusy: true })).toBe(
			"idle",
		);
	});

	// Catches: a plain shell losing its busy dot because it has no agent snapshot.
	it("keeps the shell path for terminals that run no agent", () => {
		const shell = { agentType: null, agentState: null, awaitingInput: null };
		expect(terminalActivity({ ...shell, shellState: "busy", debouncedBusy: true })).toBe("busy");
		expect(terminalActivity({ ...shell, shellState: "idle" })).toBe("idle");
	});
});

describe("every surface uses the same projection", () => {
	beforeAll(() => activityStore.hydrate());
	const ids: string[] = [];
	const addAgent = (fields: Parameters<typeof terminalsStore.update>[1]) => {
		const id = terminalsStore.add({
			sessionId: `projection-${ids.length}`,
			fontSize: 14,
			name: "t",
			cwd: "/repo",
			awaitingInput: null,
			agentType: "claude",
		});
		terminalsStore.update(id, fields);
		ids.push(id);
		return id;
	};
	beforeEach(() => {
		vi.spyOn(appLogger, "info").mockImplementation(() => {});
		statusBarTicker.clear();
	});
	afterEach(() => {
		destroyAgentActivity();
		for (const id of ids.splice(0)) terminalsStore.remove(id);
		statusBarTicker.clear();
		vi.restoreAllMocks();
	});

	// Catches: surfaces that disagree about working (status bar 5, server 4).
	it("counts the status bar from the shared projection, stalls excluded", () => {
		const stalled = addAgent({ agentState: "working", shellState: "busy", stalled: true });
		const background = addAgent({ agentState: "working", shellState: "idle", backgroundWork: true });
		const done = addAgent({ agentState: "completed", shellState: "idle" });

		initAgentActivity();
		const ticker = statusBarTicker.getAll().find((m) => m.pluginId === "agent-activity")?.text;
		expect(ticker).toBe("1 working · 1 idle");

		expect([stalled, background, done].map(terminalActivityOf)).toEqual(["stalled", "background", "idle"]);
	});
});
