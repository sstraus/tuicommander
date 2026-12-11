import "../fixtures/dialogActivityHydration";
import { readFileSync } from "node:fs";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { StoriesDialog } from "../../components/StoriesDialog/StoriesDialog";
import { storiesUi } from "../../stores/storiesUi";
import { uiStore } from "../../stores/ui";
import { nativeBackendStatusReply } from "../fixtures/nativeBackendStatus";

const plans = ["Alpha", "Beta"].map((title) => ({
	id: title,
	title,
	project: "/sizing-fixture",
	source: `${title}.md`,
}));
const stories = [1, 40].map((count, index) => ({
	id: `story-${index}`,
	planId: "Alpha",
	title: `Story ${index}`,
	criteria: Array.from({ length: count }, (_, i) => `Criterion ${i}`),
	checked: Array(count).fill(false),
	dependencies: [],
	priority: 2,
	origin: { type: "native" },
	fileScope: [],
	status: "ready",
	revision: 1,
	claimSession: null,
	abandoned: false,
}));
vi.mock("../../invoke", () => ({
	invoke: vi.fn().mockImplementation(async (command, args) => {
		if (command === "story_capabilities") return { backend: "native", operations: {} };
		if (
			command === "story_action_command" &&
			(args as { action?: { action?: string } })?.action?.action === "backend_status"
		)
			return nativeBackendStatusReply;
		if (args.action.action === "transition_history") return { type: "transitions", value: [] };
		if (args.action.action === "list_notes") return { type: "notes", value: [] };
		if (args.action.action === "list_plans") return { type: "plans", value: plans };
		if (args.action.action === "plan_view")
			return { type: "plan_view", value: { stories, state: "active", wontFixCount: 0, allCancelled: false } };
		return { type: "plan_sources", value: [] };
	}),
}));
vi.mock("../../stores/modalStack", () => ({ registerModal: vi.fn() }));

beforeEach(() => {
	storiesUi.reveal({ project: "/sizing-fixture", planId: "Alpha", storyId: null });
	storiesUi.setVisibility("all");
});
afterEach(() => {
	cleanup();
	uiStore._testCancelPendingSave();
});

it("catches content-derived dialog height when switching between empty stories and a story", async () => {
	const sheet = document.createElement("style");
	sheet.textContent = readFileSync("src/components/StoriesDialog/StoriesDialog.module.css", "utf8");
	document.head.append(sheet);
	try {
		const { getByRole, findByRole } = render(() => <StoriesDialog project="/sizing-fixture" onClose={() => {}} />);
		const dialog = getByRole("dialog");
		const size = () => ({ width: getComputedStyle(dialog).width, height: getComputedStyle(dialog).height });
		const initial = size();
		// Happy DOM has no layout engine: assert the definite sizing contract here;
		// the isolated desktop check measures actual bounding boxes across selections.
		expect(initial.height).not.toBe("");
		expect(initial.height).not.toBe("auto");
		fireEvent.click(await findByRole("button", { name: /Story 1/ }));
		expect(size()).toEqual(initial);
		fireEvent.click(getByRole("button", { name: "Beta" }));
		expect(size()).toEqual(initial);
	} finally {
		sheet.remove();
	}
});

it("widens the right details pane when its divider moves left, without resizing the dialog", async () => {
	const { getByRole, findByRole, unmount } = render(() => (
		<StoriesDialog project="/sizing-fixture" onClose={() => {}} />
	));
	fireEvent.click(await findByRole("button", { name: /Story 1/ }));
	const detail = getByRole("region", { name: "Story details" });
	const divider = getByRole("separator", { name: "Resize story details" });
	const layout = detail.parentElement!;
	Object.defineProperty(layout, "clientWidth", { value: 1000 });
	const width = () => layout.style.getPropertyValue("--story-detail-width");
	Object.defineProperty(detail, "offsetWidth", { get: () => Number.parseInt(width(), 10) || 320 });
	Object.defineProperty(divider, "setPointerCapture", { value: () => {} });

	fireEvent.pointerDown(divider, { pointerId: 1, button: 0, clientX: 680 });
	fireEvent.pointerMove(divider, { pointerId: 1, clientX: 580 });
	expect(width()).toBe("420px");
	fireEvent.pointerMove(divider, { pointerId: 1, clientX: 100 });
	expect(width()).toBe("550px");
	fireEvent(divider, new Event("lostpointercapture"));
	fireEvent.pointerMove(divider, { pointerId: 1, clientX: 600 });
	expect(width()).toBe("550px");
	fireEvent.keyDown(divider, { key: "ArrowRight" });
	expect(width()).toBe("526px");

	// Catches: the width living only in the dialog, so reopening it starts at the default again.
	unmount();
	const reopened = render(() => <StoriesDialog project="/sizing-fixture" onClose={() => {}} />);
	const again = (await reopened.findByRole("region", { name: "Story details" })).parentElement!;
	expect(again.style.getPropertyValue("--story-detail-width")).toBe("526px");
	expect(uiStore.getSplitWidth("stories-detail")).toBe(526);
});

// Catches: the phase selector wrapping below the title or squeezing it to nothing.
it("keeps the phase selector of a list row beside its title on one line", async () => {
	const sheet = document.createElement("style");
	sheet.textContent = readFileSync("src/components/StoriesDialog/StoriesDialog.module.css", "utf8");
	document.head.append(sheet);
	try {
		const { findByLabelText } = render(() => <StoriesDialog project="/sizing-fixture" onClose={() => {}} />);
		const select = await findByLabelText(/Phase for Story 0/);
		const phase = select.closest("label") as HTMLElement;
		const row = phase.parentElement as HTMLElement;
		const rowButton = row.querySelector("button") as HTMLElement;
		// Happy DOM has no layout engine: assert the flex contract that keeps one line.
		expect(getComputedStyle(row).flexWrap).toBe("nowrap");
		expect(getComputedStyle(phase).flexShrink).toBe("0");
		expect(getComputedStyle(rowButton).flexGrow).toBe("1");
	} finally {
		sheet.remove();
	}
});

// Catches: the view switch or the filters drifting back into a column header.
it("keeps the filters and the List/Kanban switch on the Stories bar, New story in the dialog header", async () => {
	const { findByRole, getByRole, getByLabelText } = render(() => (
		<StoriesDialog project="/sizing-fixture" onClose={() => {}} />
	));
	const view = await findByRole("tablist", { name: "Story view" });
	const bar = getByRole("heading", { name: "Stories", level: 3 }).parentElement as HTMLElement;
	expect(bar).toContainElement(view);
	expect(bar).toContainElement(getByLabelText("Status"));
	expect(bar).toContainElement(getByLabelText("Story type"));
	expect(bar).toContainElement(getByLabelText("Archived stories"));
	expect(getByLabelText("Status").compareDocumentPosition(view) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
	const create = getByRole("button", { name: "New story" });
	expect(create.closest("header")).toBe(
		getByRole("heading", { name: "Plans and Stories", level: 2 }).closest("header"),
	);
});
