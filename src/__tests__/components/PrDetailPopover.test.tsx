import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { menuItem, selectMenuItem } from "../helpers/panelToolbarMenu";
import { mockInvoke } from "../mocks/tauri";
import "../mocks/tauri";
import { fireEvent, render, waitFor } from "@solidjs/testing-library";
import { agentConfigsStore } from "../../stores/agentConfigs";
import { repoSettingsStore } from "../../stores/repoSettings";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";

const { mockGetBranchPrData, mockGetCheckSummary, mockGetCheckDetails } = vi.hoisted(() => ({
	mockGetBranchPrData: vi.fn<() => unknown>(() => null),
	mockGetCheckSummary: vi.fn<() => unknown>(() => null),
	mockGetCheckDetails: vi.fn<() => unknown[]>(() => []),
}));

vi.mock("../../stores/github", () => ({
	githubStore: {
		getBranchPrData: mockGetBranchPrData,
		getCheckSummary: mockGetCheckSummary,
		getCheckDetails: mockGetCheckDetails,
		loadCheckDetails: vi.fn(() => Promise.resolve()),
		triggerCiHeal: vi.fn(),
		pollRepo: vi.fn(),
		state: { viewerLogin: null },
	},
}));

// The review workflow action has its own tests; its mount-time lookup would consume the
// ordered invoke replies these tests queue for the merge and launch flows.
vi.mock("../../components/PrReviewWorkflow/PrReviewWorkflowAction", () => ({ PrReviewWorkflowAction: () => null }));

import { createSignal, Show } from "solid-js";
import { PrDetailPopover } from "../../components/PrDetailPopover/PrDetailPopover";
import { githubStore } from "../../stores/github";

describe("PrDetailPopover", () => {
	const defaultProps = {
		repoPath: "/repo",
		branch: "feature/x",
		onClose: vi.fn(),
	};

	beforeEach(() => {
		vi.useFakeTimers();
		vi.clearAllMocks();
		mockGetBranchPrData.mockReturnValue(null);
		mockGetCheckSummary.mockReturnValue(null);
		mockGetCheckDetails.mockReturnValue([]);
	});

	afterEach(() => {
		vi.restoreAllMocks();
		vi.useRealTimers();
	});

	it.each([
		{ env: {}, expected: "codex --no-alt-screen" },
		{ env: { PROFILE: "work" }, expected: "codex --no-alt-screen" },
	])("launches the PR review agent with the configured screen mode ($expected)", async ({ env, expected }) => {
		vi.useRealTimers();
		mockGetBranchPrData.mockReturnValue({
			number: 42,
			title: "Change",
			state: "OPEN",
			url: "https://github.com/o/r/pull/42",
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
		});
		vi.spyOn(repositoriesStore, "get").mockReturnValue({ workspaces: { feature: { terminals: ["term-1"] } } } as never);
		vi.spyOn(repositoriesStore, "workspaceIdOnBranch").mockReturnValue("feature");
		vi.spyOn(terminalsStore, "get").mockReturnValue({ agentType: "codex" } as never);
		vi.spyOn(agentConfigsStore, "getRunConfigs").mockReturnValue([
			{ name: "Review", command: "codex", args: [], env },
		] as never);
		mockInvoke.mockImplementation(async (command: string) =>
			command === "prepare_agent_launch_args" ? ["--no-alt-screen"] : null,
		);
		const onReview = vi.fn();
		const { getByText } = render(() => <PrDetailPopover {...defaultProps} onReview={onReview} />);
		fireEvent.click(getByText("Review"));
		await waitFor(() => expect(onReview).toHaveBeenCalledWith("/repo", "feature/x", expected));
	});

	// Catches: {branch}/{base_branch} spliced unquoted into the review run-config shell command (review #78).
	it("shell-quotes PR-controlled placeholders in the review run-config command", async () => {
		vi.useRealTimers();
		mockGetBranchPrData.mockReturnValue({
			number: 42,
			title: "Change",
			state: "OPEN",
			url: "https://github.com/o/r/pull/42",
			base_ref_name: "main",
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
		});
		vi.spyOn(repositoriesStore, "get").mockReturnValue({ workspaces: { feature: { terminals: ["term-1"] } } } as never);
		vi.spyOn(repositoriesStore, "workspaceIdOnBranch").mockReturnValue("feature");
		vi.spyOn(terminalsStore, "get").mockReturnValue({ agentType: "codex" } as never);
		vi.spyOn(agentConfigsStore, "getRunConfigs").mockReturnValue([
			{ name: "review", command: "codex", args: ["--branch", "{branch}"], env: {} },
		] as never);
		mockInvoke.mockImplementation(async (command: string, args: Record<string, unknown> = {}) => {
			if (command === "prepare_agent_launch_args") return args.args;
			if (command === "process_prompt_content_shell_safe") {
				const vars = args.variables as Record<string, string>;
				return (args.content as string).replace(/\{(\w+)\}/g, (_m, k: string) => `'${vars[k] ?? ""}'`);
			}
			return null;
		});
		const onReview = vi.fn();
		const { getByText } = render(() => (
			<PrDetailPopover {...defaultProps} branch="x;touch pwned" onReview={onReview} />
		));
		fireEvent.click(getByText("Review"));
		await waitFor(() => expect(onReview).toHaveBeenCalled());
		expect(onReview.mock.calls[0][2]).toBe("codex --branch 'x;touch pwned'");
	});

	// Catches: the sidebar popover exposing only a count with no usable conversation route.
	it.each(["2 unresolved"])("opens the exact PR conversation from %s without a provider", async (label) => {
		vi.useRealTimers();
		mockGetBranchPrData.mockReturnValue({
			branch: "remote/feature",
			number: 42,
			title: "Remote-only change",
			state: "OPEN",
			url: "https://github.com/acme/remote/pull/42",
			unresolved_threads: 2,
			labels: [],
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
		});
		const onClose = vi.fn();
		const { getByRole } = render(() => <PrDetailPopover {...defaultProps} branch="remote/feature" onClose={onClose} />);
		fireEvent.click(getByRole("button", { name: label }));
		await waitFor(() =>
			expect(mockInvoke).toHaveBeenCalledWith("open_default_app", {
				target: "https://github.com/acme/remote/pull/42",
				kind: "url",
			}),
		);
		expect(onClose).toHaveBeenCalledOnce();
	});

	it("renders PR metadata correctly", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Add new feature",
			state: "OPEN",
			url: "https://github.com/org/repo/pull/42",
			additions: 150,
			deletions: 30,
			author: "alice",
			commits: 5,
			checks: { passed: 2, failed: 0, pending: 0, total: 2 },
			check_details: [],
			mergeable: "MERGEABLE",
			merge_state_status: "CLEAN",
			merge_state_label: { label: "Ready to merge", css_class: "clean" },
			review_state_label: null,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const popover = container.querySelector(".popover");
		expect(popover).not.toBeNull();

		// Title and number
		expect(popover!.textContent).toContain("Add new feature");
		expect(popover!.textContent).toContain("#42");

		// State badge
		expect(popover!.textContent).toContain("OPEN");

		// Author
		expect(popover!.textContent).toContain("alice");
	});

	it("shows diff stats with correct signs", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Add feature",
			state: "OPEN",
			url: "https://github.com/org/repo/pull/42",
			additions: 150,
			deletions: 30,
			author: "alice",
			commits: 5,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		expect(container.textContent).toContain("+150");
		expect(container.textContent).toContain("-30");
	});

	it("renders check list items", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Add feature",
			state: "OPEN",
			url: "https://github.com/org/repo/pull/42",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 1, failed: 1, pending: 0, total: 2 },
			check_details: [
				{ context: "build", state: "SUCCESS" },
				{ context: "test", state: "FAILURE" },
			],
		});
		mockGetCheckDetails.mockReturnValue([
			{ context: "build", state: "SUCCESS" },
			{ context: "test", state: "FAILURE" },
		]);

		const { container, getByText } = render(() => <PrDetailPopover {...defaultProps} />);
		// Unfinished checks come first; passed ones wait behind one click.
		expect(container.querySelectorAll(".checkItem")).toHaveLength(1);
		fireEvent.click(getByText("Show 1 passed"));
		const checkItems = container.querySelectorAll(".checkItem");
		expect(checkItems.length).toBe(2);
		expect(checkItems[0].textContent).toContain("test");
		expect(checkItems[1].textContent).toContain("build");
	});

	it("calls onClose on Escape", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 1,
			title: "Test",
			state: "OPEN",
			url: "",
			additions: 0,
			deletions: 0,
			author: "bob",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
		});
		const onClose = vi.fn();
		render(() => <PrDetailPopover {...defaultProps} onClose={onClose} />);

		fireEvent.keyDown(document, { key: "Escape" });
		expect(onClose).toHaveBeenCalledOnce();
	});

	// Catches: outside dismissal requires a full-window backdrop that intercepts sidebar wheel input.
	it("dismisses on an outside pointer press without swallowing sidebar input", () => {
		const onClose = vi.fn();
		const onSidebarPress = vi.fn();
		const { getByRole } = render(() => (
			<>
				<input aria-label="Terminal input" />
				<aside onPointerDown={onSidebarPress}>Repositories</aside>
				<PrDetailPopover {...defaultProps} onClose={onClose} />
			</>
		));
		const input = getByRole("textbox");
		input.focus();
		fireEvent.wheel(getByRole("complementary"), { deltaY: 120 });
		expect(onClose).not.toHaveBeenCalled();
		expect(document.activeElement).toBe(input);
		const event = new PointerEvent("pointerdown", { bubbles: true, cancelable: true });
		getByRole("complementary").dispatchEvent(event);
		expect(onClose).toHaveBeenCalledOnce();
		expect(onSidebarPress).toHaveBeenCalledOnce();
		expect(event.defaultPrevented).toBe(false);
		expect(document.activeElement).toBe(input);
	});

	// Catches: outside dismissal also closes the popover when a user presses one of its controls.
	it("keeps the popover open for an inside pointer press", () => {
		const onClose = vi.fn();
		const { getByText } = render(() => <PrDetailPopover {...defaultProps} onClose={onClose} />);
		fireEvent.pointerDown(getByText(/No PR data available/));
		expect(onClose).not.toHaveBeenCalled();
	});

	// Catches: pointerdown on the portaled menu unmounts the popover before click can enable healing.
	it("toggles auto-heal without dismissing the PR and handles an already failed check", () => {
		const checks = { passed: 7, failed: 1, pending: 0, total: 8 };
		mockGetBranchPrData.mockReturnValue({ number: 42, title: "Change", state: "OPEN", checks });
		mockGetCheckSummary.mockReturnValue(checks);
		repositoriesStore.add({ path: "/repo", displayName: "Test" });
		repositoriesStore.setWorkspace("/repo", "worktree-1", { branchName: "feature/x" });
		try {
			const [open, setOpen] = createSignal(true);
			render(() => (
				<Show when={open()}>
					<PrDetailPopover {...defaultProps} onClose={() => setOpen(false)} />
				</Show>
			));
			selectMenuItem(document.body, "Auto-heal CI: off");
			expect(open()).toBe(true);
			expect(githubStore.triggerCiHeal).toHaveBeenCalledExactlyOnceWith("/repo", "feature/x", 42);
			selectMenuItem(document.body, "Auto-heal CI: on");
			expect(menuItem(document.body, "Auto-heal CI: off")).toBeDefined();
			expect(githubStore.triggerCiHeal).toHaveBeenCalledOnce();
		} finally {
			repositoriesStore.remove("/repo");
			repositoriesStore._testCancelPendingSave();
		}
	});

	// Catches: a removed popover retains an outside listener and closes newer UI on the next press.
	it("removes outside dismissal when unmounted", () => {
		const onClose = vi.fn();
		const { unmount } = render(() => <PrDetailPopover {...defaultProps} onClose={onClose} />);
		unmount();
		fireEvent.pointerDown(document.body);
		expect(onClose).not.toHaveBeenCalled();
	});

	// Catches: the mount-time anchor measurement frame is scheduled without a cancel on unmount.
	it("leaves no frame callback pending after unmount", () => {
		const pending = new Set<number>();
		let nextId = 0;
		vi.spyOn(globalThis, "requestAnimationFrame").mockImplementation(() => {
			pending.add(++nextId);
			return nextId;
		});
		vi.spyOn(globalThis, "cancelAnimationFrame").mockImplementation((id) => {
			pending.delete(id);
		});
		const { unmount } = render(() => <PrDetailPopover {...defaultProps} />);
		expect(pending.size).toBeGreaterThan(0);
		unmount();
		expect(pending.size).toBe(0);
	});

	it("handles no-data gracefully", () => {
		mockGetBranchPrData.mockReturnValue(null);

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const popover = container.querySelector(".popover");
		expect(popover).not.toBeNull();
		expect(popover!.textContent).toContain("No PR data");
	});

	it("shows the diff size in the meta line", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Feature",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 7,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		expect(container.textContent).toContain("+10");
		expect(container.textContent).toContain("-5");
	});

	it("shows CI summary when checks exist", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Feature",
			state: "OPEN",
			url: "",
			additions: 0,
			deletions: 0,
			author: "alice",
			commits: 1,
			checks: { passed: 3, failed: 1, pending: 2, total: 6 },
			check_details: [],
		});
		mockGetCheckSummary.mockReturnValue({ passed: 3, failed: 1, pending: 2, total: 6 });

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		expect(container.textContent).toContain("1 ✗");
		expect(container.textContent).toContain("2 ◌");
		expect(container.textContent).toContain("3 ✓");
	});

	it("shows merge readiness indicator for CLEAN state", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Ready PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 2, failed: 0, pending: 0, total: 2 },
			check_details: [],
			mergeable: "MERGEABLE",
			merge_state_status: "CLEAN",
			merge_state_label: { label: "Ready to merge", css_class: "clean" },
			review_state_label: null,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const badge = container.querySelector(".mergeStateBadge");
		expect(badge).not.toBeNull();
		expect(badge!.textContent).toContain("Ready to merge");
		expect(badge!.classList.contains("clean")).toBe(true);
	});

	it("shows merge readiness indicator for BEHIND state", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Behind PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			mergeable: "MERGEABLE",
			merge_state_status: "BEHIND",
			merge_state_label: { label: "Behind base", css_class: "behind" },
			review_state_label: null,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const badge = container.querySelector(".mergeStateBadge");
		expect(badge).not.toBeNull();
		expect(badge!.textContent).toContain("Behind base");
		expect(badge!.classList.contains("behind")).toBe(true);
	});

	it("shows merge readiness indicator for CONFLICTING state", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Conflict PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			mergeable: "CONFLICTING",
			merge_state_status: "DIRTY",
			merge_state_label: { label: "Conflicts", css_class: "conflicting" },
			review_state_label: null,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const badge = container.querySelector(".mergeStateBadge");
		expect(badge).not.toBeNull();
		expect(badge!.textContent).toContain("Conflicts");
		expect(badge!.classList.contains("conflicting")).toBe(true);
	});

	it("shows merge readiness indicator for BLOCKED state", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Blocked PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 1, pending: 0, total: 1 },
			check_details: [],
			mergeable: "MERGEABLE",
			merge_state_status: "BLOCKED",
			merge_state_label: { label: "Blocked", css_class: "blocked" },
			review_state_label: null,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const badge = container.querySelector(".mergeStateBadge");
		expect(badge).not.toBeNull();
		expect(badge!.textContent).toContain("Blocked");
		expect(badge!.classList.contains("blocked")).toBe(true);
	});

	it("shows review status badge for APPROVED", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Approved PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			review_decision: "APPROVED",
			merge_state_label: null,
			review_state_label: { label: "Approved", css_class: "approved" },
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const badge = container.querySelector(".reviewStateBadge");
		expect(badge).not.toBeNull();
		expect(badge!.textContent).toContain("Approved");
		expect(badge!.classList.contains("approved")).toBe(true);
	});

	it("shows review status badge for CHANGES_REQUESTED", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Changes PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			review_decision: "CHANGES_REQUESTED",
			merge_state_label: null,
			review_state_label: { label: "Changes requested", css_class: "changes-requested" },
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const badge = container.querySelector(".reviewStateBadge");
		expect(badge).not.toBeNull();
		expect(badge!.textContent).toContain("Changes requested");
		expect(badge!.classList.contains("changesRequested")).toBe(true);
	});

	it("shows review status badge for REVIEW_REQUIRED", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Needs review",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			review_decision: "REVIEW_REQUIRED",
			merge_state_label: null,
			review_state_label: { label: "Review required", css_class: "review-required" },
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const badge = container.querySelector(".reviewStateBadge");
		expect(badge).not.toBeNull();
		expect(badge!.textContent).toContain("Review required");
		expect(badge!.classList.contains("reviewRequired")).toBe(true);
	});

	it("does not show review status badge when review_decision is empty", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "No review",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			review_decision: "",
			merge_state_label: null,
			review_state_label: null,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const badge = container.querySelector(".reviewStateBadge");
		expect(badge).toBeNull();
	});

	it("displays PR labels as colored pills", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Labeled PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			labels: [
				{ name: "bug", color: "d73a4a", text_color: "#e5e5e5", background_color: "rgba(215, 58, 74, 0.3)" },
				{ name: "enhancement", color: "a2eeef", text_color: "#1e1e1e", background_color: "rgba(162, 238, 239, 0.3)" },
			],
			is_draft: false,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const labels = container.querySelectorAll(".label");
		expect(labels.length).toBe(2);
		expect(labels[0].textContent).toBe("bug");
		expect(labels[1].textContent).toBe("enhancement");
		// Label should have background color from Rust backend
		const style = (labels[0] as HTMLElement).style;
		expect(style.backgroundColor).toBeTruthy();
	});

	it("applies correct rgba background and text color for dark label (d73a4a)", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Dark label PR",
			state: "OPEN",
			url: "",
			additions: 0,
			deletions: 0,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			labels: [{ name: "bug", color: "d73a4a", text_color: "#e5e5e5", background_color: "rgba(215, 58, 74, 0.3)" }],
			is_draft: false,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const label = container.querySelector(".label") as HTMLElement;
		expect(label).not.toBeNull();
		// Pre-computed by Rust: rgba(215, 58, 74, 0.3)
		expect(label.style.backgroundColor).toBe("rgba(215, 58, 74, 0.3)");
		expect(label.style.borderColor).toBe("#d73a4a");
		// Pre-computed by Rust: dark color => light text (#e5e5e5)
		expect(label.style.color).toBe("#e5e5e5");
	});

	it("applies correct rgba background and text color for light label (a2eeef)", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Light label PR",
			state: "OPEN",
			url: "",
			additions: 0,
			deletions: 0,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			labels: [
				{ name: "enhancement", color: "a2eeef", text_color: "#1e1e1e", background_color: "rgba(162, 238, 239, 0.3)" },
			],
			is_draft: false,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const label = container.querySelector(".label") as HTMLElement;
		expect(label).not.toBeNull();
		// Pre-computed by Rust: rgba(162, 238, 239, 0.3)
		expect(label.style.backgroundColor).toBe("rgba(162, 238, 239, 0.3)");
		expect(label.style.borderColor).toBe("#a2eeef");
		// Pre-computed by Rust: light color => dark text (#1e1e1e)
		expect(label.style.color).toBe("#1e1e1e");
	});

	it("applies correct colors for pure black (000000) and pure white (ffffff)", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "B&W labels PR",
			state: "OPEN",
			url: "",
			additions: 0,
			deletions: 0,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			labels: [
				{ name: "black", color: "000000", text_color: "#e5e5e5", background_color: "rgba(0, 0, 0, 0.3)" },
				{ name: "white", color: "ffffff", text_color: "#1e1e1e", background_color: "rgba(255, 255, 255, 0.3)" },
			],
			is_draft: false,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const labels = container.querySelectorAll(".label") as NodeListOf<HTMLElement>;
		expect(labels.length).toBe(2);
		// Black: pre-computed by Rust, luminance=0 < 128 => light text
		expect(labels[0].style.backgroundColor).toBe("rgba(0, 0, 0, 0.3)");
		expect(labels[0].style.color).toBe("#e5e5e5");
		// White: pre-computed by Rust, luminance=255 > 128 => dark text
		expect(labels[1].style.backgroundColor).toBe("rgba(255, 255, 255, 0.3)");
		expect(labels[1].style.color).toBe("#1e1e1e");
	});

	it("does not show labels section when labels array is empty", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "No labels",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			labels: [],
			is_draft: false,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const labelsContainer = container.querySelector(".labels");
		expect(labelsContainer).toBeNull();
	});

	it("shows Draft text in state badge for draft PRs", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Draft PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			labels: [],
			is_draft: true,
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const stateBadge = container.querySelector(".stateBadge");
		expect(stateBadge).not.toBeNull();
		expect(stateBadge!.textContent).toBe("Draft");
		expect(stateBadge!.classList.contains("draft")).toBe(true);
	});

	it("shows merge direction (head -> base)", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Feature PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			labels: [],
			is_draft: false,
			base_ref_name: "main",
			created_at: "2026-01-15T10:00:00Z",
			updated_at: "2026-01-15T12:00:00Z",
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const mergeDir = container.querySelector(".mergeDirection");
		expect(mergeDir).not.toBeNull();
		expect(mergeDir!.textContent).toContain("feature/x");
		expect(mergeDir!.textContent).toContain("main");
	});

	it("shows the relative update time", () => {
		vi.setSystemTime(new Date("2026-01-15T15:00:00Z"));

		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Timestamped PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			labels: [],
			is_draft: false,
			base_ref_name: "main",
			created_at: "2026-01-15T10:00:00Z",
			updated_at: "2026-01-15T12:00:00Z",
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		expect(container.textContent).toContain("Updated 3h ago");
	});

	it("does not show merge direction when base_ref_name is empty", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "No base",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			labels: [],
			is_draft: false,
			base_ref_name: "",
			created_at: "",
			updated_at: "",
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const mergeDir = container.querySelector(".mergeDirection");
		expect(mergeDir).toBeNull();
	});

	it("shows state badge with MERGED state", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Merged PR",
			state: "MERGED",
			url: "",
			additions: 0,
			deletions: 0,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const stateBadge = container.querySelector(".stateBadge");
		expect(stateBadge).not.toBeNull();
		expect(stateBadge!.textContent).toBe("MERGED");
		expect(stateBadge!.classList.contains("merged")).toBe(true);
	});

	it("shows closed state badge with 'closed' CSS class", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Closed PR",
			state: "CLOSED",
			url: "",
			additions: 0,
			deletions: 0,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const stateBadge = container.querySelector(".stateBadge");
		expect(stateBadge).not.toBeNull();
		expect(stateBadge!.textContent).toBe("CLOSED");
		expect(stateBadge!.classList.contains("closed")).toBe(true);
	});

	it("suppresses merge state badge for MERGED PR", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Merged PR",
			state: "MERGED",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			mergeable: "MERGEABLE",
			merge_state_status: "CLEAN",
			merge_state_label: { label: "Ready to merge", css_class: "clean" },
			review_state_label: { label: "Approved", css_class: "approved" },
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const mergeStateBadge = container.querySelector(".mergeStateBadge");
		const reviewStateBadge = container.querySelector(".reviewStateBadge");
		expect(mergeStateBadge).toBeNull();
		expect(reviewStateBadge).toBeNull();
	});

	it("suppresses merge and review state badges for CLOSED PR", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Closed PR",
			state: "CLOSED",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			mergeable: "CONFLICTING",
			merge_state_status: "DIRTY",
			merge_state_label: { label: "Conflicts", css_class: "conflicting" },
			review_state_label: { label: "Review required", css_class: "review-required" },
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const mergeStateBadge = container.querySelector(".mergeStateBadge");
		const reviewStateBadge = container.querySelector(".reviewStateBadge");
		expect(mergeStateBadge).toBeNull();
		expect(reviewStateBadge).toBeNull();
	});

	it("still shows merge and review badges for OPEN PR", () => {
		mockGetBranchPrData.mockReturnValue({
			branch: "feature/x",
			number: 42,
			title: "Open PR",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 0, failed: 0, pending: 0, total: 0 },
			check_details: [],
			mergeable: "MERGEABLE",
			merge_state_status: "CLEAN",
			merge_state_label: { label: "Ready to merge", css_class: "clean" },
			review_state_label: { label: "Approved", css_class: "approved" },
		});

		const { container } = render(() => <PrDetailPopover {...defaultProps} />);
		const mergeStateBadge = container.querySelector(".mergeStateBadge");
		const reviewStateBadge = container.querySelector(".reviewStateBadge");
		expect(mergeStateBadge).not.toBeNull();
		expect(reviewStateBadge).not.toBeNull();
	});

	describe("405 merge method auto-fallback", () => {
		const mergeablePr = {
			branch: "feature/x",
			number: 42,
			title: "Feature",
			state: "OPEN",
			url: "https://github.com/org/repo/pull/42",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 2, failed: 0, pending: 0, total: 2 },
			check_details: [],
			labels: [],
			is_draft: false,
			base_ref_name: "main",
			head_ref_oid: "abc",
			created_at: "",
			updated_at: "",
			merge_state_label: null,
			review_state_label: null,
			review_decision: "APPROVED",
			mergeable: "MERGEABLE",
			merge_state_status: "CLEAN",
			merge_commit_allowed: true,
			squash_merge_allowed: true,
			rebase_merge_allowed: true,
		};

		beforeEach(() => {
			repoSettingsStore.getOrCreate("/repo", "Repo");
			// The fallback chain starts from a preferred "merge"; the global default is squash.
			repoSettingsStore.update("/repo", { prMergeStrategy: "merge" });
			mockGetBranchPrData.mockReturnValue(mergeablePr);
		});

		it("falls back to squash when merge is rejected with 405", async () => {
			mockInvoke
				.mockResolvedValueOnce({}) // get_pr_action_state, read on mount by the PR action buttons
				.mockRejectedValueOnce(new Error("GitHub merge failed (405): Merge commits are not allowed."))
				.mockResolvedValueOnce("abc123sha");

			const { container } = render(() => <PrDetailPopover {...defaultProps} />);
			const mergeBtn = container.querySelector("[data-testid='pr-merge']") as HTMLButtonElement;
			fireEvent.click(mergeBtn);

			await waitFor(() => {
				expect(mockInvoke).toHaveBeenCalledWith(
					"merge_pr_via_github",
					expect.objectContaining({ mergeMethod: "squash" }),
				);
			});
			// Persists the working method for future merges
			await waitFor(() => expect(repoSettingsStore.getEffective("/repo")?.prMergeStrategy).toBe("squash"));
		});

		it("falls back to rebase when both merge and squash are rejected with 405", async () => {
			mockInvoke
				.mockResolvedValueOnce({}) // get_pr_action_state, read on mount by the PR action buttons
				.mockRejectedValueOnce(new Error("GitHub merge failed (405): Merge commits are not allowed."))
				.mockRejectedValueOnce(new Error("GitHub merge failed (405): Squash merging is not allowed."))
				.mockResolvedValueOnce("abc123sha");

			const { container } = render(() => <PrDetailPopover {...defaultProps} />);
			const mergeBtn = container.querySelector("[data-testid='pr-merge']") as HTMLButtonElement;
			fireEvent.click(mergeBtn);

			await waitFor(() => {
				expect(mockInvoke).toHaveBeenCalledWith(
					"merge_pr_via_github",
					expect.objectContaining({ mergeMethod: "rebase" }),
				);
			});
			await waitFor(() => expect(repoSettingsStore.getEffective("/repo")?.prMergeStrategy).toBe("rebase"));
		});

		it("shows error when all merge methods are rejected", async () => {
			mockInvoke
				.mockResolvedValueOnce({}) // get_pr_action_state, read on mount by the PR action buttons
				.mockRejectedValueOnce(new Error("GitHub merge failed (405): Merge commits are not allowed."))
				.mockRejectedValueOnce(new Error("GitHub merge failed (405): Squash merging is not allowed."))
				.mockRejectedValueOnce(new Error("GitHub merge failed (405): Rebase merging is not allowed."));

			const { container } = render(() => <PrDetailPopover {...defaultProps} />);
			const mergeBtn = container.querySelector("[data-testid='pr-merge']") as HTMLButtonElement;
			fireEvent.click(mergeBtn);

			await waitFor(() => {
				expect(container.textContent).toContain("405");
			});
		});

		it("does not retry on non-405 errors", async () => {
			mockInvoke.mockResolvedValueOnce({}); // get_pr_action_state, read on mount by the PR action buttons
			mockInvoke.mockRejectedValueOnce(new Error("Network error"));

			const { container } = render(() => <PrDetailPopover {...defaultProps} />);
			const mergeBtn = container.querySelector("[data-testid='pr-merge']") as HTMLButtonElement;
			fireEvent.click(mergeBtn);

			await waitFor(() => {
				expect(container.textContent).toContain("Network error");
			});
			// Only one merge call — no retry (other invoke calls may be from store persistence)
			const mergeCalls = mockInvoke.mock.calls.filter((args: unknown[]) => args[0] === "merge_pr_via_github");
			expect(mergeCalls).toHaveLength(1);
		});

		// Catches: a limited merge shows the raw typed payload instead of the reset time.
		it("shows the reset time of a rate_limited merge instead of the raw payload", async () => {
			const payload = {
				kind: "rate_limited",
				bucket: "core",
				retry_at: new Date(2030, 0, 1, 14, 5).getTime(),
				message: "x",
			};
			mockInvoke.mockResolvedValueOnce({}); // get_pr_action_state
			mockInvoke.mockRejectedValueOnce(`rate-limit:${JSON.stringify(payload)}`);

			const { container } = render(() => <PrDetailPopover {...defaultProps} />);
			fireEvent.click(container.querySelector("[data-testid='pr-merge']") as HTMLButtonElement);

			await waitFor(() => expect(container.textContent).toContain("Rate limited · resets 14:05"));
			expect(container.textContent).not.toContain("retry_at");
		});
	});

	describe("post-merge cleanup dialog", () => {
		const mergeablePr = {
			branch: "feature/x",
			number: 42,
			title: "Feature",
			state: "OPEN",
			url: "https://github.com/org/repo/pull/42",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 2, failed: 0, pending: 0, total: 2 },
			check_details: [],
			labels: [],
			is_draft: false,
			base_ref_name: "main",
			head_ref_oid: "abc",
			created_at: "",
			updated_at: "",
			merge_state_label: null,
			review_state_label: null,
			review_decision: "APPROVED",
			mergeable: "MERGEABLE",
			merge_state_status: "CLEAN",
			merge_commit_allowed: true,
			squash_merge_allowed: true,
			rebase_merge_allowed: true,
		};

		beforeEach(() => {
			repoSettingsStore.getOrCreate("/repo", "Repo");
			repoSettingsStore.update("/repo", { prMergeStrategy: null });
			mockGetBranchPrData.mockReturnValue(mergeablePr);
		});

		it("shows cleanup dialog after successful merge", async () => {
			// merge succeeds, then git status returns clean
			mockInvoke
				.mockResolvedValueOnce("sha123") // merge_pr_via_github
				.mockResolvedValueOnce({ stdout: "" }); // run_git_command (git status --porcelain)

			const onClose = vi.fn();
			const { container, getByText } = render(() => <PrDetailPopover {...defaultProps} onClose={onClose} />);
			const mergeBtn = container.querySelector("[data-testid='pr-merge']") as HTMLButtonElement;
			fireEvent.click(mergeBtn);

			await waitFor(() => {
				expect(container.textContent).toContain("Post-merge cleanup");
				expect(container.textContent).toContain("feature/x");
				expect(container.textContent).toContain("main");
			});
			// Catches: the popover's outside listener dismisses its replacement cleanup dialog.
			fireEvent.pointerDown(getByText("Post-merge cleanup"));
			expect(onClose).not.toHaveBeenCalled();
		});

		// Catches: the dialog closing 600 ms after a failed step, so the step error is never seen (review #86).
		it("keeps the cleanup dialog open with the step error after a failed step", async () => {
			mockInvoke.mockImplementation(async (command: string) => {
				if (command === "merge_pr_via_github") return "sha123";
				if (command === "run_git_command") return { stdout: "" };
				if (command === "switch_branch") throw new Error("checkout conflict");
				return null;
			});
			const onClose = vi.fn();
			const { container, getByTestId } = render(() => <PrDetailPopover {...defaultProps} onClose={onClose} />);
			fireEvent.click(container.querySelector("[data-testid='pr-merge']") as HTMLButtonElement);
			await waitFor(() => expect(container.textContent).toContain("Post-merge cleanup"));
			fireEvent.click(getByTestId("execute-btn"));
			await waitFor(() => expect(getByTestId("step-error-switch").textContent).toBe("checkout conflict"));
			await vi.advanceTimersByTimeAsync(2000);
			expect(container.textContent).toContain("Post-merge cleanup");
			expect(getByTestId("step-error-switch").textContent).toBe("checkout conflict");
			expect(onClose).not.toHaveBeenCalled();
		});

		it("calls pollRepo AFTER setCleanupCtx (cleanup dialog is mounted first)", async () => {
			const { githubStore } = await import("../../stores/github");
			const pollSpy = vi.mocked(githubStore.pollRepo);
			pollSpy.mockClear();

			// Track when pollRepo is called relative to DOM update
			let cleanupDialogExistedWhenPollCalled = false;
			let containerRef: HTMLElement | null = null;
			pollSpy.mockImplementation(() => {
				// At the moment pollRepo fires, check if cleanup dialog is in the DOM
				if (containerRef) {
					cleanupDialogExistedWhenPollCalled = containerRef.textContent?.includes("Post-merge cleanup") ?? false;
				}
			});

			mockInvoke
				.mockResolvedValueOnce("sha123") // merge_pr_via_github
				.mockResolvedValueOnce({ stdout: "" }); // run_git_command

			const { container } = render(() => <PrDetailPopover {...defaultProps} />);
			containerRef = container;
			const mergeBtn = container.querySelector("[data-testid='pr-merge']") as HTMLButtonElement;
			fireEvent.click(mergeBtn);

			await waitFor(() => {
				expect(pollSpy).toHaveBeenCalledWith("/repo");
			});
			expect(cleanupDialogExistedWhenPollCalled).toBe(true);
		});
	});

	describe("merge button label reflects effective merge method", () => {
		const makePr = (overrides = {}) => ({
			branch: "feature/x",
			number: 42,
			title: "Feature",
			state: "OPEN",
			url: "",
			additions: 10,
			deletions: 5,
			author: "alice",
			commits: 1,
			checks: { passed: 2, failed: 0, pending: 0, total: 2 },
			check_details: [],
			labels: [],
			is_draft: false,
			base_ref_name: "main",
			head_ref_oid: "abc",
			created_at: "",
			updated_at: "",
			merge_state_label: null,
			review_state_label: null,
			review_decision: "APPROVED",
			mergeable: "MERGEABLE",
			merge_state_status: "CLEAN",
			merge_commit_allowed: true,
			squash_merge_allowed: true,
			rebase_merge_allowed: true,
			...overrides,
		});

		it("shows Merge when preferred method is merge and repo allows it", () => {
			repoSettingsStore.getOrCreate("/repo", "Repo");
			repoSettingsStore.update("/repo", { prMergeStrategy: "merge" });
			mockGetBranchPrData.mockReturnValue(makePr());
			const { container } = render(() => <PrDetailPopover {...defaultProps} />);
			const btn = container.querySelector("[data-testid='pr-merge']");
			expect(btn?.textContent).toBe("Merge");
		});

		it("shows Squash & Merge when only squash is allowed", () => {
			mockGetBranchPrData.mockReturnValue(
				makePr({ merge_commit_allowed: false, squash_merge_allowed: true, rebase_merge_allowed: false }),
			);
			const { container } = render(() => <PrDetailPopover {...defaultProps} />);
			const btn = container.querySelector("[data-testid='pr-merge']");
			expect(btn?.textContent).toBe("Squash & Merge");
		});

		it("shows Rebase & Merge when only rebase is allowed", () => {
			mockGetBranchPrData.mockReturnValue(
				makePr({ merge_commit_allowed: false, squash_merge_allowed: false, rebase_merge_allowed: true }),
			);
			const { container } = render(() => <PrDetailPopover {...defaultProps} />);
			const btn = container.querySelector("[data-testid='pr-merge']");
			expect(btn?.textContent).toBe("Rebase & Merge");
		});
	});
});
