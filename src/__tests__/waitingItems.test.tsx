import { readFileSync } from "node:fs";
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { listen } from "@tauri-apps/api/event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AgentsTab } from "../components/InboxPanel/AgentsTab";
import { AgentsSection } from "../components/Sidebar/AgentsSection";
import { activityStore } from "../stores/activityStore";
import { agentsSection } from "../stores/agentsSection";
import { aiChatRequestNavigation } from "../stores/aiChatRequestNavigation";
import { appLogger } from "../stores/appLogger";
import { inboxStore } from "../stores/inbox";
import { mdTabsStore } from "../stores/mdTabs";
import { storiesUi } from "../stores/storiesUi";
import { toastsStore } from "../stores/toasts";
import { uiStore } from "../stores/ui";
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
		command === "boss_attention" ? structuredClone(snapshot) : command === "automation_action" ? [] : undefined,
	);
	await activityStore.hydrate();
});

afterEach(() => {
	cleanup();
	agentsSection._testStopTracking();
	uiStore._testCancelPendingSave();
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

it("aligns the Inbox entry with the Agents header and indents the waiting rows", async () => {
	const style = document.createElement("style");
	style.textContent = readFileSync("src/components/Sidebar/AgentsSection.module.css", "utf8");
	document.head.append(style);
	try {
		render(() => <AgentsSection onShowPrDetail={() => {}} />);
		const row = await screen.findByTestId("agents-waiting-row");
		const section = screen.getByTestId("agents-section-toggle");
		const group = screen.getByTestId("agents-inbox-entry");
		const rows = screen.getByTestId("agents-needs-you");
		expect(rows).toContainElement(row);
		// Happy DOM has no geometry. Use the actual stylesheet's padding for each
		// leading icon: the flat row starts after both the group body and row inset.
		const inset = (element: HTMLElement) => {
			const css = getComputedStyle(element);
			return Number.parseFloat(css.paddingInlineStart || css.paddingLeft || "0");
		};
		expect(inset(group)).toBe(inset(section));
		expect(inset(rows) + inset(row)).toBeGreaterThan(inset(group));
	} finally {
		style.remove();
	}
});

// Catches: the section row does not lead to the item's story in Plans and Stories.
it("section_row_reveals_the_story", async () => {
	render(() => <AgentsSection onShowPrDetail={() => {}} />);
	await fireEvent.click(await screen.findByRole("button", { name: /Review the layout/ }));
	expect(storiesUi.visible()).toBe(true);
	expect(storiesUi.project()).toBe("/reviewed-project");
	expect(storiesUi.takeTarget("/reviewed-project")).toMatchObject({ planId: "p1", storyId: "s1" });
});

const bot = { id: "bot-1", name: "Archie" };
const botRow = { ...manualCheck, project: "", planId: null, story: null, title: "Archie › Needs you", bot };
const ticket = {
	id: "q1",
	botId: bot.id,
	sessionId: "s",
	question: "Which separator?",
	answer: null,
	delivered: false,
	createdMs: 1,
	answeredMs: null,
};
const acpTarget = { type: "acp", connectionId: "c", sessionId: "s", requestId: "r" };

// Catches: a click on a request of a bot opens nothing, or a click on another row opens a bot.
it.each([
	["a bot request", { ...botRow, id: "bot:1", kind: "bot" }, true],
	[
		"a bot question",
		{ ...botRow, id: "bot-question:1", kind: "question_ticket", target: { type: "question", ticket } },
		true,
	],
	[
		"a delivery permission",
		{
			...botRow,
			id: "bot-question:2",
			project: "/p",
			kind: "question_ticket",
			target: { type: "question", ticket: { ...ticket, delivery: { project: "/p", revision: 1 } } },
		},
		false,
	],
	[
		"a permission of AI Chat",
		{ ...botRow, id: "acp:1", kind: "acp_permission", bot: undefined, target: acpTarget },
		false,
	],
	["a permission of a bot program", { ...botRow, id: "acp:3", kind: "acp_permission", target: acpTarget }, true],
	["a question of a bot program", { ...botRow, id: "acp:2", kind: "acp_question", target: acpTarget }, false],
])("a click on %s opens the right source in the sidebar and the Inbox", async (_name, item, opensBot) => {
	snapshot.items = [item];
	const openBot = vi.spyOn(mdTabsStore, "addBot").mockReturnValue("tab");
	const openChat = vi.spyOn(aiChatRequestNavigation, "open").mockImplementation(() => {});
	try {
		render(() => <AgentsSection onShowPrDetail={() => {}} />);
		const row = await screen.findByTestId("agents-waiting-row");
		const inbox = () => inboxStore.entries().find((entry) => entry.waiting?.id === item.id);
		for (const click of [() => fireEvent.click(row), () => inbox()?.open?.()]) {
			openBot.mockClear();
			openChat.mockClear();
			storiesUi.close();
			await click();
			expect(openBot.mock.calls).toEqual(opensBot ? [["bot-1", "Archie"]] : []);
			expect(openChat).toHaveBeenCalledTimes(!opensBot && item.kind.startsWith("acp") ? 1 : 0);
			expect(storiesUi.visible()).toBe(!opensBot && item.kind === "question_ticket");
		}
	} finally {
		openBot.mockRestore();
		openChat.mockRestore();
	}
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
	render(() => <AgentsTab />);
	expect(await screen.findByText("No active terminals")).toBeInTheDocument();
	expect(screen.queryByText("Agent health is unavailable")).not.toBeInTheDocument();
	failed = true;
	await emitChanged();
	expect(await screen.findByRole("status")).toHaveTextContent("Agent health is unavailable");
	failed = false;
	await fireEvent.click(screen.getByRole("button", { name: "Refresh health" }));
	await waitFor(() => expect(screen.queryByText("Agent health is unavailable")).not.toBeInTheDocument());
});
