import { createRoot } from "solid-js";
import { expect, it } from "vitest";
import { createAutomationsStore } from "../../stores/automations";
import { definition, fakeAdapter, runFixture } from "../automationsFixtures";

for (const deleted of [false, true]) {
	it(`opens a saved run with its full history when the definition is ${deleted ? "deleted" : "current"}`, async () => {
		await createRoot(async (dispose) => {
			const selected = runFixture("selected", definition.id);
			const newer = runFixture("newer", definition.id);
			const store = createAutomationsStore(
				fakeAdapter({
					run: async () => selected,
					list: async () =>
						deleted
							? []
							: [{ definition: { ...definition, name: "Current name" }, next_run_ms: null, last_status: "completed" }],
					history: async (id) => (id === definition.id ? [newer, selected] : []),
				}),
			);
			await store.openRun(selected.id);
			expect(store.openedRun()?.definition.name).toBe("Sentry");
			expect(store.draft()?.name).toBe(deleted ? undefined : "Current name");
			expect(store.runs().map((run) => run.id)).toEqual(["newer", "selected"]);
			await store.loadHistory();
			expect(store.runs().map((run) => run.id)).toEqual(["newer", "selected"]);
			store.select(definition);
			expect(store.openedRun()).toBeUndefined();
			dispose();
		});
	});
}

// Catches a run on page two being pinned before newer history or omitted entirely.
it("opens an older run while loading every history page in backend order", async () => {
	await createRoot(async (dispose) => {
		const history = Array.from({ length: 101 }, (_, index) => ({
			...runFixture(`run-${index}`, definition.id),
			created_ms: 2000 - index,
		}));
		const selected = history[100];
		const store = createAutomationsStore(
			fakeAdapter({
				run: async () => ({ ...selected, stdout: { text: "Whole saved output", truncated: false } }),
				history: async (_id, offset = 0, limit = 50) => history.slice(offset, offset + limit),
			}),
		);
		await store.openRun(selected.id);
		expect(store.runs().map((run) => run.id)).toEqual(history.map((run) => run.id));
		expect(store.runs()[100].stdout.text).toBe("Whole saved output");
		expect(store.openedRun()?.id).toBe("run-100");
		dispose();
	});
});

// Catches refresh replacing a fresh completion row with the originally opened running record.
it("refreshes the opened run status and full saved output with its history", async () => {
	await createRoot(async (dispose) => {
		const current = {
			...runFixture("selected", definition.id),
			status: "running" as const,
			finished_ms: null,
		};
		let completed = false;
		const fullRun = () =>
			completed
				? {
						...current,
						status: "completed" as const,
						finished_ms: 1791568860000,
						updated_ms: 1791568860000,
						stdout: { text: "Complete saved result", truncated: false },
					}
				: current;
		const store = createAutomationsStore(
			fakeAdapter({
				run: async () => structuredClone(fullRun()),
				history: async () => [{ ...fullRun(), stdout: { text: "Excerpt", truncated: true } }],
			}),
		);
		await store.openRun(current.id);
		expect(store.openedRun()?.status).toBe("running");
		completed = true;
		await store.loadHistory();
		for (const run of [store.openedRun(), store.runs()[0]]) {
			expect({ status: run?.status, finished: run?.finished_ms, output: run?.stdout }).toEqual({
				status: "completed",
				finished: 1791568860000,
				output: { text: "Complete saved result", truncated: false },
			});
		}
		expect(store.openedRun()?.id).toBe("selected");
		dispose();
	});
});
