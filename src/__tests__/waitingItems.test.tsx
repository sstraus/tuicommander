import { readFileSync } from "node:fs";
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { listen } from "@tauri-apps/api/event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ActivityDashboard } from "../components/ActivityDashboard/ActivityDashboard";
import { AgentsSection } from "../components/Sidebar/AgentsSection";
import { activityDashboardStore } from "../stores/activityDashboard";
import { activityStore } from "../stores/activityStore";
import { agentsSection } from "../stores/agentsSection";
import { appLogger } from "../stores/appLogger";
import { storiesUi } from "../stores/storiesUi";
import { toastsStore } from "../stores/toasts";
import { waitingItemsStore } from "../stores/waitingItems";
import { mockInvoke } from "./mocks/tauri";

const manualCheck = {
	id: "story:s1",
	kind: "manual_check",
	title: "Review the layout",
	detail: "Manual checks are waiting in Plans and Stories.",
	options: [],
	project: "/reviewed-project",
	planId: "p1",
	story: { id: "s1", title: "Review the layout", status: "qa" },
};

let snapshot: { items: unknown[]; health: unknown[]; warnings: string[] };

beforeEach(async () => {
	snapshot = { items: [manualCheck], health: [], warnings: [] };
	// A fresh object per read, as over IPC: identical references would not republish.
	mockInvoke.mockImplementation(async (command: string) =>
		command === "boss_attention" ? structuredClone(snapshot) : undefined,
	);
	await activityStore.hydrate();
});

afterEach(() => {
	cleanup();
	agentsSection._testStopTracking();
	activityDashboardStore.close();
	storiesUi.close();
	activityStore.clearAll();
	waitingItemsStore._resetForTest();
	vi.clearAllMocks();
});

const reads = () => mockInvoke.mock.calls.filter(([command]) => command === "boss_attention").length;

function emit(event: string): void {
	for (const [name, handler] of vi.mocked(listen).mock.calls) {
		if (name === event) handler({ event: name, id: 1, payload: {} });
	}
}

/** Deliver the backend invalidation and wait until the reread snapshot is published and synced. */
async function emitChanged(): Promise<void> {
	const before = reads();
	emit("boss-attention-changed");
	await waitFor(() => expect(reads()).toBeGreaterThan(before));
	await waitFor(() => expect(waitingItemsStore.loading()).toBe(false));
}

it("indents the rows of a nested sidebar group beyond the group's indentation level", async () => {
	const style = document.createElement("style");
	style.textContent = readFileSync("src/components/Sidebar/AgentsSection.module.css", "utf8");
	document.head.append(style);
	try {
		render(() => <AgentsSection onShowPrDetail={() => {}} />);
		const row = await screen.findByTestId("agents-waiting-row");
		const section = screen.getByTestId("agents-section-toggle");
		const group = screen.getByTestId("agents-block-needs-you");
		const rows = document.getElementById(group.getAttribute("aria-controls") ?? "");
		expect(rows).toContainElement(row);
		// Happy DOM has no geometry. Use the actual stylesheet's padding for each
		// leading icon: the flat row starts after both the group body and row inset.
		const inset = (element: HTMLElement) => {
			const css = getComputedStyle(element);
			return Number.parseFloat(css.paddingInlineStart || css.paddingLeft || "0");
		};
		expect(inset(group)).toBeGreaterThan(inset(section));
		expect(inset(rows!) + inset(row)).toBeGreaterThan(inset(group));
	} finally {
		style.remove();
	}
});

// Catches: the section is still mounted in the dashboard.
it("attention_section_absent_from_activity_dashboard", async () => {
	snapshot.health = [
		{ sessionId: "w", connectionId: null, name: "worker", kind: "Failed", reason: "The agent reported a failure." },
	];
	render(() => <ActivityDashboard embedded terminals={() => []} />);
	expect(await screen.findByText("Failed · worker")).toBeInTheDocument();
	expect(screen.queryByText("Review the layout")).not.toBeInTheDocument();
	expect(screen.queryByRole("region", { name: /needs|waiting/i })).not.toBeInTheDocument();
	expect(screen.queryByRole("button", { name: "Open Plans and Stories" })).not.toBeInTheDocument();
});

// Catches: the section row does not lead to the item's story in Plans and Stories.
it("section_row_reveals_the_story", async () => {
	render(() => <AgentsSection onShowPrDetail={() => {}} />);
	await fireEvent.click(await screen.findByRole("button", { name: /Review the layout/ }));
	expect(storiesUi.visible()).toBe(true);
	expect(storiesUi.project()).toBe("/reviewed-project");
	expect(storiesUi.takeTarget("/reviewed-project")).toMatchObject({ planId: "p1", storyId: "s1" });
});

// Catches: Accept and Decline sending conflicting answers while the first RPC is pending.
it("blocks a second outside-request answer and allows retry after failure", async () => {
	const id = "fabbrica:outside:external";
	snapshot.items = [{ ...manualCheck, id, kind: "outside_request", title: "External request" }];
	let reject!: (error: Error) => void;
	const pending = new Promise((_, fail) => {
		reject = fail;
	});
	mockInvoke.mockImplementation(async (command: string) => {
		if (command === "boss_attention") return structuredClone(snapshot);
		if (command === "answer_outside_request") return pending;
	});
	// The sidebar overview starts a page-lifetime clock on first mount.
	const clock = vi.spyOn(globalThis, "setInterval");
	render(() => <AgentsSection onShowPrDetail={() => {}} />);
	const index = clock.mock.calls.findIndex(([, ms]) => ms === 30_000);
	if (index >= 0) clearInterval(clock.mock.results[index].value);
	clock.mockRestore();
	const accept = await screen.findByRole<HTMLButtonElement>("button", { name: "Accept" });
	const decline = screen.getByRole<HTMLButtonElement>("button", { name: "Decline" });
	const warn = vi.spyOn(appLogger, "warn").mockImplementation(() => {});
	fireEvent.click(accept);
	fireEvent.click(decline);
	expect(accept.disabled && decline.disabled).toBe(true);
	expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === "answer_outside_request")).toEqual([
		["answer_outside_request", { requestId: "external", decision: "accept" }],
	]);
	try {
		reject(new Error("Answer unavailable"));
		await waitFor(() => expect(accept.disabled || decline.disabled).toBe(false));
		expect(warn).toHaveBeenCalledWith("panel", "Could not answer the outside request", expect.any(Error));
		const toast = toastsStore.toasts.find((item) => item.title === "Could not answer the outside request");
		expect(toast).toBeDefined();
		if (toast) toastsStore.remove(toast.id);
	} finally {
		warn.mockRestore();
	}
});

// Catches: a failed refresh leaves old health visible as if it were current.
it("refresh_failure_replaces_cached_health_with_an_explicit_error", async () => {
	let failed = false;
	mockInvoke.mockImplementation(async (command: string) => {
		if (command !== "boss_attention") return;
		if (failed) throw new Error("offline");
		return {
			items: [],
			health: [
				{
					sessionId: "failed-worker",
					connectionId: null,
					name: "worker",
					kind: "Failed",
					reason: "The agent reported a failure.",
				},
			],
			warnings: [],
		};
	});
	render(() => <ActivityDashboard embedded terminals={() => []} />);
	expect(await screen.findByText("Failed · worker")).toBeInTheDocument();
	expect(screen.getByText("Session unavailable")).toBeInTheDocument();
	expect(screen.queryByRole("button", { name: "Continue here" })).not.toBeInTheDocument();
	failed = true;
	await fireEvent.click(screen.getByRole("button", { name: "Refresh health" }));
	expect(await screen.findByRole("alert")).toHaveTextContent("Agent health is unavailable");
	expect(screen.queryByText("Failed · worker")).not.toBeInTheDocument();
});

// Catches: folding Needs you hiding its items with no trace on the label, or the fold
// not reversing.
it("folded_needs_you_keeps_a_per_kind_summary_and_unfolds", async () => {
	render(() => <AgentsSection onShowPrDetail={() => {}} />);
	await screen.findByRole("button", { name: /Review the layout/ });
	const label = screen.getByTestId("agents-block-needs-you");
	expect(label).toHaveAttribute("aria-expanded", "true");
	await fireEvent.click(label);
	expect(label).toHaveAttribute("aria-expanded", "false");
	expect(screen.queryByRole("button", { name: /Review the layout/ })).toBeNull();
	expect(label.querySelector('[title="checks and requests"]')).toHaveTextContent("1");
	await fireEvent.click(label);
	expect(await screen.findByRole("button", { name: /Review the layout/ })).toBeInTheDocument();
});

// Catches: every session-state-changed remounts all rows and rereads every story store.
it("unchanged_snapshot_keeps_row_identity", async () => {
	render(() => <AgentsSection onShowPrDetail={() => {}} />);
	const row = await screen.findByRole("button", { name: /Review the layout/ });
	const item = waitingItemsStore.snapshot()?.items[0];
	await emitChanged();
	expect(screen.getByRole("button", { name: /Review the layout/ })).toBe(row);
	expect(waitingItemsStore.snapshot()?.items[0]).toBe(item);

	const before = reads();
	for (let i = 0; i < 5; i++) emit("session-state-changed");
	await new Promise((resolve) => setTimeout(resolve, 400));
	expect(reads()).toBe(before);

	for (let i = 0; i < 5; i++) emit("boss-attention-changed");
	await waitFor(() => expect(reads()).toBe(before + 1));
	await new Promise((resolve) => setTimeout(resolve, 400));
	expect(reads()).toBe(before + 1);
	expect(screen.getByRole("button", { name: /Review the layout/ })).toBe(row);
});
