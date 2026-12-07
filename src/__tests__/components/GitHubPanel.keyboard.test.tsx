import { fireEvent, render } from "@solidjs/testing-library";
import { createSignal, Show } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../mocks/tauri";
import type { BranchPrStatus, GitHubIssue } from "../../types";
import { selectMenuItem } from "../helpers/panelToolbarMenu";

const ISSUES: GitHubIssue[] = [
	{ number: 11, title: "First issue", state: "OPEN", author: "a", url: "", labels: [], comments_count: 0 },
	{ number: 12, title: "Second issue", state: "OPEN", author: "b", url: "", labels: [], comments_count: 0 },
] as unknown as GitHubIssue[];

const PRS: BranchPrStatus[] = [
	{ number: 101, title: "First PR", branch: "feat/one", state: "OPEN" },
	{ number: 102, title: "Second PR", branch: "feat/two", state: "OPEN" },
] as unknown as BranchPrStatus[];

vi.mock("../../stores/github", () => ({
	githubStore: {
		state: { viewerLogin: null, issuesLoading: false, circuitBreakerOpen: false },
		getRepoIssues: () => ISSUES,
		pollIssues: vi.fn(),
		pollRepo: vi.fn(),
		setIssueFilter: vi.fn(),
	},
}));

vi.mock("../../stores/settings", () => ({
	settingsStore: {
		state: { issueFilter: "assigned", prHideDrafts: false, prHideConflicting: false, prHideCiFailing: false },
	},
}));

vi.mock("../../stores/repositories", () => ({
	repositoriesStore: {
		get: () => undefined,
		workspaceIdOnBranch: () => null,
		state: { repositories: {}, repoOrder: [] },
	},
}));

vi.mock("../../stores/repoSettings", () => ({
	repoSettingsStore: { getEffective: () => undefined, getOrCreate: vi.fn(), update: vi.fn() },
}));

vi.mock("../../stores/repoDefaults", () => ({ repoDefaultsStore: { state: { prMergeStrategy: "merge" } } }));
vi.mock("../../stores/mdTabs", () => ({ mdTabsStore: { addGithubOps: vi.fn(), addPrDiff: vi.fn() } }));

// Heavy leaf components — not under test here
// The stub keeps a textarea in place of the real inline reply box.
vi.mock("../../components/IssueDetailPopover/IssueDetailContent", () => ({
	IssueDetailContent: (p: { children?: unknown }) => (
		<>
			<textarea aria-label="Reply" />
			{p.children}
		</>
	),
}));
vi.mock("../../components/PrDetailPopover/PrDetailContent", () => ({
	PrDetailContent: (p: { children?: unknown }) => p.children,
}));
vi.mock("../../components/SmartButtonStrip/SmartButtonStrip", () => ({ SmartButtonStrip: () => null }));

import { GitHubPanel } from "../../components/Sidebar/GitHubPanel";
import { uiStore } from "../../stores/ui";

const baseProps = {
	prs: PRS,
	allPrs: PRS,
	repoPath: "/repo",
	onClose: vi.fn(),
	onCheckout: vi.fn(),
};

/** The panel renders through a Portal, so query the document, not the container. */
const panel = () => document.querySelector(".ghPanel") as HTMLElement;
const rows = () => Array.from(document.querySelectorAll(".ghItemRow"));
const activeRow = () => document.querySelector(".ghItemRowActive");
const rowText = (el: Element | null) => el?.textContent ?? "";

function resetCollapse() {
	for (const id of ["my-prs", "prs", "issues"]) uiStore.setGithubSectionCollapsed(id, false);
}

describe("GitHubPanel keyboard navigation", () => {
	beforeEach(() => {
		vi.clearAllMocks();
		resetCollapse();
	});

	afterEach(() => {
		document.body.innerHTML = "";
		uiStore._testCancelPendingSave();
	});

	it("ArrowDown starts at the first row and walks down", () => {
		render(() => <GitHubPanel {...baseProps} />);
		expect(activeRow()).toBeNull();

		fireEvent.keyDown(panel(), { key: "ArrowDown" });
		expect(rowText(activeRow())).toContain("First PR");

		fireEvent.keyDown(panel(), { key: "ArrowDown" });
		expect(rowText(activeRow())).toContain("Second PR");
	});

	it("hides an issue through its row menu and brings it back with Show", () => {
		// Catches: Hide from list missing on issues, hiding another row, or no way back.
		render(() => <GitHubPanel {...baseProps} />);
		const second = rows().find((row) => rowText(row).includes("Second issue")) as HTMLElement;
		fireEvent.click(second);
		selectMenuItem(document.body, "Hide from list");
		expect(rows().some((row) => rowText(row).includes("Second issue"))).toBe(false);
		expect(rows().some((row) => rowText(row).includes("First issue"))).toBe(true);
		const show = Array.from(document.querySelectorAll("button")).find((b) => b.textContent?.trim() === "Show 1");
		fireEvent.click(show as HTMLElement);
		expect(rows().some((row) => rowText(row).includes("Second issue"))).toBe(true);
	});

	// Catches: the PR menu is outside the sidebar panel physically, so the first press can swallow its action.
	it("runs the expanded PR menu action without dismissing the sidebar panel", () => {
		const [open, setOpen] = createSignal(true);
		const onCreateWorktree = vi.fn();
		render(() => (
			<Show when={open()}>
				<GitHubPanel {...baseProps} onClose={() => setOpen(false)} onCreateWorktree={onCreateWorktree} />
			</Show>
		));
		fireEvent.click(rows()[0]);
		selectMenuItem(panel(), "Create worktree from this branch");
		expect(onCreateWorktree).toHaveBeenCalledExactlyOnceWith("feat/one");
		expect(panel()).not.toBeNull();
		fireEvent.pointerDown(document.body);
		expect(panel()).toBeNull();
	});

	it("walks from the last PR into the issues section", () => {
		render(() => <GitHubPanel {...baseProps} />);
		for (let i = 0; i < 3; i++) fireEvent.keyDown(panel(), { key: "ArrowDown" });
		expect(rowText(activeRow())).toContain("First issue");
	});

	it("ArrowUp walks back and stops at the top", () => {
		render(() => <GitHubPanel {...baseProps} />);
		fireEvent.keyDown(panel(), { key: "ArrowDown" });
		fireEvent.keyDown(panel(), { key: "ArrowDown" });
		fireEvent.keyDown(panel(), { key: "ArrowUp" });
		expect(rowText(activeRow())).toContain("First PR");
		// Already at the top — stays put instead of wrapping
		fireEvent.keyDown(panel(), { key: "ArrowUp" });
		expect(rowText(activeRow())).toContain("First PR");
	});

	it("keeps DOM focus on the panel while navigating", () => {
		render(() => <GitHubPanel {...baseProps} />);
		const before = document.activeElement;
		fireEvent.keyDown(panel(), { key: "ArrowDown" });
		fireEvent.keyDown(panel(), { key: "ArrowDown" });
		expect(document.activeElement).toBe(before);
	});

	it("Enter expands the active issue row and collapses it again", () => {
		render(() => <GitHubPanel {...baseProps} />);
		for (let i = 0; i < 3; i++) fireEvent.keyDown(panel(), { key: "ArrowDown" });
		expect(rowText(activeRow())).toContain("First issue");

		fireEvent.keyDown(panel(), { key: "Enter" });
		expect(document.querySelectorAll(".ghItemExpanded")).toHaveLength(1);

		fireEvent.keyDown(panel(), { key: "Enter" });
		expect(document.querySelectorAll(".ghItemExpanded")).toHaveLength(0);
	});

	it("Enter expands the active PR row", () => {
		render(() => <GitHubPanel {...baseProps} />);
		fireEvent.keyDown(panel(), { key: "ArrowDown" });
		fireEvent.keyDown(panel(), { key: "Enter" });
		expect(document.querySelectorAll(".ghItemExpanded")).toHaveLength(1);
	});

	it("Enter does nothing when no row is active", () => {
		render(() => <GitHubPanel {...baseProps} />);
		fireEvent.keyDown(panel(), { key: "Enter" });
		expect(document.querySelectorAll(".ghItemExpanded")).toHaveLength(0);
	});

	it("skips the rows of a collapsed section", () => {
		uiStore.setGithubSectionCollapsed("prs", true);
		render(() => <GitHubPanel {...baseProps} />);
		fireEvent.keyDown(panel(), { key: "ArrowDown" });
		expect(rowText(activeRow())).toContain("First issue");
	});

	it("Escape collapses an expanded issue before closing the panel", () => {
		const onClose = vi.fn();
		render(() => <GitHubPanel {...baseProps} onClose={onClose} />);
		for (let i = 0; i < 3; i++) fireEvent.keyDown(panel(), { key: "ArrowDown" });
		fireEvent.keyDown(panel(), { key: "Enter" });

		fireEvent.keyDown(panel(), { key: "Escape" });
		expect(onClose).not.toHaveBeenCalled();
		expect(document.querySelectorAll(".ghItemExpanded")).toHaveLength(0);

		fireEvent.keyDown(panel(), { key: "Escape" });
		expect(onClose).toHaveBeenCalledOnce();
	});
});

describe("GitHubPanel keys typed into a reply field", () => {
	beforeEach(() => {
		vi.clearAllMocks();
		resetCollapse();
	});

	afterEach(() => {
		document.body.innerHTML = "";
		uiStore._testCancelPendingSave();
	});

	/** Expand the first issue through the keyboard and type a draft into its reply box. */
	function openDraft(): HTMLTextAreaElement {
		for (let i = 0; i < 3; i++) fireEvent.keyDown(panel(), { key: "ArrowDown" });
		fireEvent.keyDown(panel(), { key: "Enter" });
		const reply = document.querySelector("textarea[aria-label='Reply']") as HTMLTextAreaElement;
		reply.value = "draft reply";
		fireEvent.input(reply);
		return reply;
	}

	// Catches: ArrowUp in the reply moves the row highlight, then Enter activates that row and unmounts the draft.
	it("leaves ArrowUp and Enter to the textarea and keeps the draft", () => {
		render(() => <GitHubPanel {...baseProps} />);
		const reply = openDraft();
		const highlighted = rowText(activeRow());

		const up = fireEvent.keyDown(reply, { key: "ArrowUp" });
		expect(up).toBe(true); // not default-prevented: the caret still moves
		expect(rowText(activeRow())).toBe(highlighted);

		fireEvent.keyDown(reply, { key: "Enter" });
		const kept = document.querySelector("textarea[aria-label='Reply']") as HTMLTextAreaElement | null;
		expect(kept?.value).toBe("draft reply");
	});

	// Catches: Escape in the reply collapses the issue or closes the panel and discards the draft.
	it("leaves Escape to the textarea and keeps the draft", () => {
		const onClose = vi.fn();
		render(() => <GitHubPanel {...baseProps} onClose={onClose} />);
		const reply = openDraft();

		fireEvent.keyDown(reply, { key: "Escape" });
		expect(onClose).not.toHaveBeenCalled();
		expect((document.querySelector("textarea[aria-label='Reply']") as HTMLTextAreaElement | null)?.value).toBe(
			"draft reply",
		);
	});
});

describe("GitHubPanel section collapse persistence", () => {
	beforeEach(() => {
		vi.clearAllMocks();
		resetCollapse();
	});

	afterEach(() => {
		document.body.innerHTML = "";
		uiStore._testCancelPendingSave();
	});

	it("writes the collapsed flag to the ui store when a header is clicked", () => {
		render(() => <GitHubPanel {...baseProps} />);
		const issuesHeader = Array.from(document.querySelectorAll(".ghSectionHeader")).find((h) =>
			h.textContent?.includes("Issues"),
		);
		fireEvent.click(issuesHeader!);
		expect(uiStore.getGithubSectionCollapsed("issues")).toBe(true);
	});

	it("renders the stored collapsed state on mount instead of the default", () => {
		uiStore.setGithubSectionCollapsed("issues", true);
		render(() => <GitHubPanel {...baseProps} />);
		expect(document.body.textContent).not.toContain("First issue");
		// The section header itself is still there to expand again
		expect(document.body.textContent).toContain("Issues");
	});

	it("falls back to the section default when nothing was stored", () => {
		// An empty PR list defaults to collapsed; a populated one defaults to open.
		render(() => <GitHubPanel {...baseProps} />);
		expect(rows().length).toBe(PRS.length + ISSUES.length);
	});
});

describe("GitHubPanel outside dismissal", () => {
	beforeEach(() => {
		vi.clearAllMocks();
		resetCollapse();
	});

	afterEach(() => {
		document.body.innerHTML = "";
		uiStore._testCancelPendingSave();
	});

	// Catches: an invisible fixed inset:0 backdrop swallows the press (and wheel) meant for the sidebar.
	it("closes on an outside pointer press without swallowing it", () => {
		const onSidebarPress = vi.fn();
		render(() => (
			<>
				<aside onPointerDown={onSidebarPress}>Repositories</aside>
				<GitHubPanel {...baseProps} />
			</>
		));
		expect(document.querySelector(".ghPanelOverlay")).toBeNull();
		const event = new PointerEvent("pointerdown", { bubbles: true, cancelable: true });
		document.querySelector("aside")!.dispatchEvent(event);
		expect(baseProps.onClose).toHaveBeenCalledOnce();
		expect(onSidebarPress).toHaveBeenCalledOnce();
		expect(event.defaultPrevented).toBe(false);
	});

	// Catches: pressing inside the panel is treated as an outside press.
	it("stays open for a press inside the panel", () => {
		render(() => <GitHubPanel {...baseProps} />);
		fireEvent.pointerDown(panel());
		expect(baseProps.onClose).not.toHaveBeenCalled();
	});

	// Catches: the badge that toggles the panel counts as outside, so its click re-opens what the press closed.
	it("ignores presses on the toggle trigger", () => {
		render(() => (
			<>
				<button data-gh-panel-trigger>badge</button>
				<GitHubPanel {...baseProps} />
			</>
		));
		fireEvent.pointerDown(document.querySelector("[data-gh-panel-trigger]")!);
		expect(baseProps.onClose).not.toHaveBeenCalled();
	});
});
