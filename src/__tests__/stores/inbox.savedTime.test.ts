import { afterEach, expect, it, vi } from "vitest";
import { agentsSection } from "../../stores/agentsSection";
import { inboxStore } from "../../stores/inbox";
import { waitingItemsStore } from "../../stores/waitingItems";
import { mockInvoke } from "../mocks/tauri";

let release: (() => void) | undefined;

afterEach(() => {
	release?.();
	agentsSection._testStopTracking();
	waitingItemsStore._resetForTest();
	vi.useRealTimers();
});

// Catches: the client's first-read time shown as the failure time of a run.
it("keeps the saved failure time of a timed-out run after a later client load", async () => {
	const failedAt = Date.UTC(2026, 11, 26, 14, 0, 5);
	vi.useFakeTimers({ toFake: ["Date"], now: Date.UTC(2026, 11, 26, 22, 1) });
	mockInvoke.mockImplementation(async (command: string) =>
		command === "boss_attention"
			? {
					items: [
						{
							id: "automation:daily",
							kind: "run_timed_out",
							title: "Review › Run timed out",
							detail: "Maximum duration expired; owned session stopped",
							options: [{ id: "retry", label: "Retry" }],
							project: "/project",
							planId: null,
							story: null,
							target: {
								type: "automation",
								automationId: "daily",
								runId: "run-1",
								startedMs: failedAt - 7_200_000,
								sinceMs: failedAt,
								lastSuccessMs: null,
							},
						},
					],
					health: [],
					warnings: [],
				}
			: undefined,
	);
	release = inboxStore.retain();
	await vi.waitFor(() => expect(inboxStore.entries()).toHaveLength(1));
	const [entry] = inboxStore.entries();
	expect([entry.timeMs, entry.observed, entry.status]).toEqual([failedAt, undefined, "run_timed_out"]);
});

// Catches: the page load time shown as the time of interrupted bot work, and an
// item without a source time losing its first-seen time.
it("keeps the saved time of interrupted bot work and the first-seen time of a refusal", async () => {
	const savedAt = Date.UTC(2026, 11, 27, 5, 28, 8);
	const loadedAt = Date.UTC(2026, 11, 27, 5, 30);
	vi.useFakeTimers({ toFake: ["Date"], now: loadedAt });
	const notice = {
		kind: "bot",
		title: "Orchestrator › Needs you",
		detail: "No work has been resumed.",
		options: [],
		project: "",
		planId: null,
		story: null,
	};
	mockInvoke.mockImplementation(async (command: string) =>
		command === "boss_attention"
			? {
					items: [
						{ ...notice, id: "bot:a:interrupted:1413", bot: { id: "a", name: "Orchestrator" }, sinceMs: savedAt },
						{ ...notice, id: "bot:b", bot: { id: "b", name: "Architect" } },
					],
					health: [],
					warnings: [],
				}
			: undefined,
	);
	release = inboxStore.retain();
	await vi.waitFor(() => expect(inboxStore.entries()).toHaveLength(2));
	const [refusal, interruption] = inboxStore.entries();
	expect([interruption.id, interruption.timeMs, interruption.observed]).toEqual([
		"waiting:bot:a:interrupted:1413",
		savedAt,
		undefined,
	]);
	// The wait itself moves the fake clock by its poll interval.
	expect([refusal.id, refusal.timeMs >= loadedAt, refusal.observed]).toEqual(["waiting:bot:b", true, true]);
});
