import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { WorkItemLink } from "../../types/workItemLinks";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("../../invoke", () => ({ invoke }));
vi.mock("../../stores/appLogger", () => ({ appLogger: { warn: vi.fn() } }));

import { createWorkItemLinksStore } from "../../stores/workItemLinks";

const link: WorkItemLink = {
	reference: { providerId: "jira", accountId: "me", id: "7" },
	key: "APP-7",
	title: "Fix login",
	url: "https://example.com/APP-7",
	state: null,
};
const listCalls = () => invoke.mock.calls.filter(([command]) => command === "list_workitem_links").length;

beforeEach(() => {
	vi.useFakeTimers();
	invoke.mockReset();
});
afterEach(() => vi.useRealTimers());

// Catches: `loaded = true` set before the request, so one failed first load leaves every link
// missing for the whole session.
it("retries the first load after a failure, no sooner than the retry delay", async () => {
	invoke.mockRejectedValueOnce(new Error("backend not ready"));
	invoke.mockResolvedValue({ "/repo": { "feat/a": link } });
	const store = createWorkItemLinksStore();

	expect(store.get("/repo", "feat/a")).toBeUndefined();
	await vi.advanceTimersByTimeAsync(0);
	expect(listCalls()).toBe(1);

	// A render re-reading links during an outage must not hammer the backend.
	store.get("/repo", "feat/a");
	expect(listCalls()).toBe(1);

	await vi.advanceTimersByTimeAsync(5_000);
	store.get("/repo", "feat/a");
	await vi.advanceTimersByTimeAsync(0);
	expect(listCalls()).toBe(2);
	expect(store.get("/repo", "feat/a")).toEqual(link);
});

it("does not reload after a successful first load", async () => {
	invoke.mockResolvedValue({ "/repo": { "feat/a": link } });
	const store = createWorkItemLinksStore();
	store.get("/repo", "feat/a");
	await vi.advanceTimersByTimeAsync(10_000);
	store.get("/repo", "feat/a");
	expect(listCalls()).toBe(1);
});
