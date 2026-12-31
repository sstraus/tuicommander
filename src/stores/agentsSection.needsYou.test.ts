import { afterEach, expect, it, vi } from "vitest";
import { registerTauriCommand } from "../__tests__/mocks/tauri";
import { terminalActivityOf } from "../utils/terminalActivityOf";
import { agentsSection } from "./agentsSection";
import { inboxStore } from "./inbox";
import { terminalsStore } from "./terminals";
import { type WaitingSnapshot, waitingItemsStore } from "./waitingItems";

let release: (() => void) | undefined;
afterEach(() => {
	release?.();
	waitingItemsStore._resetForTest();
	for (const id of terminalsStore.getIds()) terminalsStore.remove(id);
	agentsSection._testStopTracking();
});

// Catches: an open question loses its amber dot and is counted as working as well.
it.each([null, "remote-proof"])(
	"keeps one backend question row through busy, idle and answered states on %s",
	async (connectionId) => {
		let snapshot: WaitingSnapshot = {
			items: [
				{
					id: "declared:busy-root:1",
					kind: "terminal_question",
					title: "Busy question proof",
					detail: "Choose blue or green while I check the results",
					options: [],
					project: "",
					planId: null,
					story: null,
					connectionId,
					target: { type: "terminal", sessionId: "busy-root", entryId: null, sinceMs: 1, parented: false },
				},
			],
			health: [],
			warnings: [],
			fabbrica: { state: "absent", reason: "", console: null },
		};
		registerTauriCommand("boss_attention", () => snapshot);
		terminalsStore.register("question-tab", {
			sessionId: "busy-root",
			fontSize: 14,
			name: "Busy question proof",
			cwd: null,
			awaitingInput: null,
			agentType: "claude",
			connectionId,
		});
		terminalsStore.register("other-tab", {
			sessionId: "busy-root",
			fontSize: 14,
			name: "Other agent",
			cwd: null,
			awaitingInput: null,
			agentType: "claude",
			connectionId: connectionId ? null : "other-connection",
		});
		// Recorded 2.1.6 busy snapshot: shell busy, published activity question.
		terminalsStore.update("question-tab", { sessionActivity: "question", shellState: "busy" });
		terminalsStore.update("other-tab", { sessionActivity: "busy" });
		release = waitingItemsStore.retain();
		await vi.waitFor(() => expect(waitingItemsStore.snapshot()?.items.length).toBe(1));
		const visible = () => {
			const overview = agentsSection.overview();
			return {
				header: inboxStore.needsYouCount(),
				dots: [terminalActivityOf("question-tab"), terminalActivityOf("other-tab")],
				counts: {
					questions: overview.counts.needsYouKinds.questions,
					working: overview.counts.working,
					total: overview.counts.total,
				},
				backendActivity: terminalsStore.get("question-tab")?.sessionActivity,
				group: overview.needsYou.map((item) =>
					item.type === "agent" ? [item.type, item.row.agent.id, item.row.state] : [item.type],
				),
				active: overview.active.map((row) => row.agent.id),
			};
		};
		const busy = visible();
		terminalsStore.update("question-tab", { sessionActivity: "question", shellState: "idle" });
		const idle = visible();
		terminalsStore.update("question-tab", { sessionActivity: "busy", shellState: "busy" });
		snapshot = { ...snapshot, items: [] };
		await waitingItemsStore.refresh();
		const answered = visible();
		expect({ busy, idle, answered }).toEqual({
			busy: {
				header: 1,
				dots: ["question", "busy"],
				counts: { questions: 1, working: 1, total: 2 },
				backendActivity: "question",
				group: [["agent", "question-tab", "waiting"]],
				active: ["other-tab"],
			},
			idle: {
				header: 1,
				dots: ["question", "busy"],
				counts: { questions: 1, working: 1, total: 2 },
				backendActivity: "question",
				group: [["agent", "question-tab", "waiting"]],
				active: ["other-tab"],
			},
			answered: {
				header: 0,
				dots: ["busy", "busy"],
				counts: { questions: 0, working: 2, total: 2 },
				backendActivity: "busy",
				group: [],
				active: ["question-tab", "other-tab"],
			},
		});
	},
);
