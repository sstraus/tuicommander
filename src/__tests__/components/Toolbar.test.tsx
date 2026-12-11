import { fireEvent, render, waitFor } from "@solidjs/testing-library";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getModifierSymbol } from "../../platform";

// Mock IdeLauncher to avoid Tauri invoke calls from that component
vi.mock("../../components/IdeLauncher", () => ({
	IdeLauncher: (props: Record<string, unknown>) => (
		<div
			data-testid="ide-launcher"
			data-repo-path={(props.repoPath as string) || ""}
			data-cursor-line={props.cursorLine === undefined ? "" : String(props.cursorLine)}
			data-cursor-col={props.cursorCol === undefined ? "" : String(props.cursorCol)}
		/>
	),
}));

// Mock Tauri core (for any transitive imports)
vi.mock("@tauri-apps/api/core", () => ({
	invoke: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("@tauri-apps/api/event", () => ({
	listen: vi.fn().mockResolvedValue(vi.fn()),
	emit: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("@tauri-apps/api/window", () => ({
	getCurrentWindow: vi.fn(() => ({
		listen: vi.fn().mockResolvedValue(vi.fn()),
		setTitle: vi.fn().mockResolvedValue(undefined),
	})),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({
	open: vi.fn().mockResolvedValue(null),
}));
vi.mock("@tauri-apps/plugin-opener", () => ({
	openUrl: vi.fn().mockResolvedValue(undefined),
}));

import { CommandPalette } from "../../components/CommandPalette/CommandPalette";
import { Toolbar } from "../../components/Toolbar/Toolbar";
import { activityStore } from "../../stores/activityStore";
import { commandPaletteStore } from "../../stores/commandPalette";
import { editorTabsStore } from "../../stores/editorTabs";
import { githubStore } from "../../stores/github";
import { prNotificationsStore } from "../../stores/prNotifications";
import { progressStore } from "../../stores/progress";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import { toastsStore } from "../../stores/toasts";
import { uiStore } from "../../stores/ui";
import { makeTerminal } from "../helpers/store";

function setTauriEnv(on: boolean) {
	const global = globalThis as Record<string, unknown>;
	if (on) {
		global.__TAURI_INTERNALS__ = {};
		delete global.__TAURI_SHIM__;
	} else {
		delete global.__TAURI_INTERNALS__;
	}
}

describe("Toolbar", () => {
	beforeEach(() => {
		setTauriEnv(true);
		localStorage.clear();
		commandPaletteStore.close();
		for (const path of repositoriesStore.getPaths()) {
			repositoriesStore.remove(path);
		}
		repositoriesStore.setActive(null);
		uiStore.setSidebarVisible(true);
		prNotificationsStore.clearAll();
		activityStore.clearAll();
		progressStore.resetForTests();
		editorTabsStore.clearAll();
	});

	afterEach(() => {
		for (const toast of [...toastsStore.toasts]) toastsStore.remove(toast.id);
		setTauriEnv(true);
		commandPaletteStore.close();
		prNotificationsStore._testCancelPendingTimers();
		repositoriesStore._testCancelPendingSave();
		uiStore._testCancelPendingSave();
	});

	function addTestNotif(overrides: Partial<Parameters<typeof prNotificationsStore.add>[0]> = {}) {
		prNotificationsStore.add({
			repoPath: "/repo",
			branch: "feature",
			prNumber: 42,
			title: "Test PR",
			type: "ci_failed",
			...overrides,
		});
	}

	function addTestActivityItem(
		overrides: Partial<{ id: string; title: string; subtitle: string; sectionId: string; contentUri: string }> = {},
	) {
		activityStore.addItem({
			id: overrides.id ?? "act-1",
			pluginId: "test",
			sectionId: overrides.sectionId ?? "plan",
			title: overrides.title ?? "Test Item",
			icon: "<svg/>",
			dismissible: true,
			subtitle: overrides.subtitle,
			contentUri: overrides.contentUri,
		});
	}

	it("renders toolbar element", () => {
		const { container } = render(() => <Toolbar />);
		expect(container.querySelector(".toolbar")).not.toBeNull();
	});

	// Catches: history arrows enabled at the ends of the history, or a tooltip that does not name the target terminal.
	it("history arrows are disabled at the ends and their tooltip names the target terminal", () => {
		const first = terminalsStore.add(makeTerminal({ name: "Alpha" }));
		const second = terminalsStore.add(makeTerminal({ name: "Beta" }));
		try {
			terminalsStore.setActive(first);
			terminalsStore.setActive(second);
			const { container } = render(() => <Toolbar />);
			const back = container.querySelector("[data-testid='history-back']") as HTMLButtonElement;
			const forward = container.querySelector("[data-testid='history-forward']") as HTMLButtonElement;
			expect(back.disabled).toBe(false);
			expect(back.title).toContain("Alpha");
			expect(forward.disabled).toBe(true);
			fireEvent.click(back);
			expect(back.disabled).toBe(true);
			expect(forward.disabled).toBe(false);
			expect(forward.title).toContain("Beta");
		} finally {
			terminalsStore.remove(first);
			terminalsStore.remove(second);
		}
	});

	// Catches: the sidebar layout mode readable only through title/tooltip, which touch never shows.
	it("cycles R, C, H without a separate harness button — catches Auto or duplicate H controls", () => {
		const { container } = render(() => <Toolbar />);
		const label = () => container.querySelector("[data-testid='sidebar-density-label']")?.textContent;
		const toggle = container.querySelector("[data-testid='sidebar-density-toggle']") as HTMLElement;
		const richRowGlyph = toggle.querySelector("svg path")?.getAttribute("d");
		for (const [letter, harness] of [
			["R", false],
			["C", false],
			["H", true],
			["R", false],
		] as const) {
			expect(label()).toBe(letter);
			expect(uiStore.state.repoFilterHarnessOnly).toBe(harness);
			if (harness) {
				// Catches: an H-shaped glyph duplicating the visible H label.
				expect(toggle.querySelector("svg path")?.getAttribute("d")).toBe(richRowGlyph);
			}
			fireEvent.click(toggle);
		}
		// The final click leaves compact; restore rich for other toolbar cases.
		uiStore.cycleSidebarDensityMode();
		uiStore.cycleSidebarDensityMode();
		expect(container.querySelector("[data-testid='toolbar-filter-harness']")).toBeNull();
		expect(container.querySelector("button[title*='open terminals']")).not.toBeNull();
	});

	it("renders sidebar toggle button", () => {
		const { container } = render(() => <Toolbar />);
		const toggle = container.querySelector(".sidebarToggle");
		expect(toggle).not.toBeNull();
	});

	it("renders left, center, and right sections", () => {
		const { container } = render(() => <Toolbar />);
		expect(container.querySelector(".left")).not.toBeNull();
		expect(container.querySelector(".center")).not.toBeNull();
		expect(container.querySelector(".right")).not.toBeNull();
	});

	it("browser toolbar button opens, closes, and reopens a focused palette", async () => {
		setTauriEnv(false);
		const actions = [
			{
				id: "search-files",
				label: "Search Files",
				category: "Search",
				keybinding: "",
				execute: vi.fn(),
			},
		];
		const { container } = render(() => (
			<>
				<Toolbar />
				<CommandPalette actions={actions} browserMode />
			</>
		));

		const button = container.querySelector<HTMLButtonElement>('button[aria-controls="command-palette"]');
		expect(button).not.toBeNull();
		expect(button?.type).toBe("button");
		expect(button?.getAttribute("aria-expanded")).toBe("false");

		fireEvent.click(button!);
		await waitFor(() => {
			expect(container.querySelector('[role="dialog"][aria-label="Command palette"]')).not.toBeNull();
			expect(document.activeElement).toBe(container.querySelector('[aria-label="Command palette search"]'));
		});
		expect(button?.getAttribute("aria-expanded")).toBe("true");

		fireEvent.click(container.querySelector<HTMLElement>(".overlayTop")!);
		await waitFor(() => expect(container.querySelector('[role="dialog"]')).toBeNull());
		expect(button?.getAttribute("aria-expanded")).toBe("false");

		fireEvent.click(button!);
		await waitFor(() => {
			expect(container.querySelector('[role="dialog"]')).not.toBeNull();
			expect(document.activeElement).toBe(container.querySelector('[aria-label="Command palette search"]'));
		});
	});

	it("has data-tauri-drag-region attribute", () => {
		const { container } = render(() => <Toolbar />);
		const toolbar = container.querySelector(".toolbar");
		expect(toolbar!.getAttribute("data-tauri-drag-region")).not.toBeNull();
	});

	it("sidebar toggle button click calls uiStore.toggleSidebar", () => {
		const spy = vi.spyOn(uiStore, "toggleSidebar");
		const { container } = render(() => <Toolbar />);
		const toggle = container.querySelector(".sidebarToggle")!;
		fireEvent.click(toggle);
		expect(spy).toHaveBeenCalledOnce();
		spy.mockRestore();
	});

	it("sidebar toggle title reflects sidebar visible state", () => {
		uiStore.setSidebarVisible(true);
		const { container } = render(() => <Toolbar />);
		const toggle = container.querySelector(".sidebarToggle")!;
		expect(toggle.getAttribute("title")).toBe(`Hide Sidebar (${getModifierSymbol()}[)`);
	});

	it("sidebar toggle title when sidebar hidden", () => {
		uiStore.setSidebarVisible(false);
		const { container } = render(() => <Toolbar />);
		const toggle = container.querySelector(".sidebarToggle")!;
		expect(toggle.getAttribute("title")).toBe(`Show Sidebar (${getModifierSymbol()}[)`);
	});

	it("shows branch name when active repo has active branch", () => {
		const repoPath = "/test/repo";
		repositoriesStore.add({ path: repoPath, displayName: "Test Repo" });
		repositoriesStore.setActive(repoPath);
		repositoriesStore.setWorkspace(repoPath, "feature-x", { branchName: "feature-x" });
		repositoriesStore.setActiveWorkspace(repoPath, "feature-x");

		const { container } = render(() => <Toolbar />);
		const branchBtn = container.querySelector(".branch");
		expect(branchBtn).not.toBeNull();
		const branchName = container.querySelector(".branchName");
		expect(branchName!.textContent).toBe("feature-x");
	});

	it("branch button calls onBranchClick when clicked", () => {
		const handleBranchClick = vi.fn();
		const repoPath = "/test/repo";
		repositoriesStore.add({ path: repoPath, displayName: "Test Repo" });
		repositoriesStore.setActive(repoPath);
		repositoriesStore.setWorkspace(repoPath, "main", { branchName: "main" });
		repositoriesStore.setActiveWorkspace(repoPath, "main");

		const { container } = render(() => <Toolbar onBranchClick={handleBranchClick} />);
		const branchBtn = container.querySelector(".branch")!;
		fireEvent.click(branchBtn);
		expect(handleBranchClick).toHaveBeenCalledOnce();
	});

	it("no branch button when no active branch", () => {
		const { container } = render(() => <Toolbar />);
		expect(container.querySelector(".branch")).toBeNull();
	});

	it("no branch button when activeRepoPath but no activeBranch", () => {
		const repoPath = "/test/repo";
		repositoriesStore.add({ path: repoPath, displayName: "Test Repo" });
		repositoriesStore.setActive(repoPath);

		const { container } = render(() => <Toolbar />);
		expect(container.querySelector(".branch")).toBeNull();
	});

	it("no branch button when activeRepoPath and activeBranch not in branches record", () => {
		const repoPath = "/test/repo";
		repositoriesStore.add({ path: repoPath, displayName: "Test Repo" });
		repositoriesStore.setActive(repoPath);
		repositoriesStore.setActiveWorkspace(repoPath, "nonexistent");

		const { container } = render(() => <Toolbar />);
		expect(container.querySelector(".branch")).toBeNull();
	});

	it("branch button has title 'Rename branch'", () => {
		const repoPath = "/test/repo";
		repositoriesStore.add({ path: repoPath, displayName: "Test Repo" });
		repositoriesStore.setActive(repoPath);
		repositoriesStore.setWorkspace(repoPath, "main", { branchName: "main" });
		repositoriesStore.setActiveWorkspace(repoPath, "main");

		const { container } = render(() => <Toolbar />);
		const branchBtn = container.querySelector(".branch")!;
		expect(branchBtn.getAttribute("title")).toBe("Rename branch");
	});

	it("branch button contains branch icon", () => {
		const repoPath = "/test/repo";
		repositoriesStore.add({ path: repoPath, displayName: "Test Repo" });
		repositoriesStore.setActive(repoPath);
		repositoriesStore.setWorkspace(repoPath, "dev", { branchName: "dev" });
		repositoriesStore.setActiveWorkspace(repoPath, "dev");

		const { container } = render(() => <Toolbar />);
		const icon = container.querySelector(".branchIcon");
		expect(icon).not.toBeNull();
		expect(icon!.tagName.toLowerCase()).toBe("svg");
	});

	it("IdeLauncher receives worktreePath from active branch", () => {
		const repoPath = "/test/repo";
		repositoriesStore.add({ path: repoPath, displayName: "Test Repo" });
		repositoriesStore.setActive(repoPath);
		repositoriesStore.setWorkspace(repoPath, "feature", {
			branchName: "feature",
			worktreePath: "/test/repo-worktrees/feature",
		});
		repositoriesStore.setActiveWorkspace(repoPath, "feature");

		const { container } = render(() => <Toolbar repoPath={repoPath} />);
		const launcher = container.querySelector("[data-testid='ide-launcher']")!;
		expect(launcher.getAttribute("data-repo-path")).toBe("/test/repo-worktrees/feature");
	});

	it("IdeLauncher falls back to repoPath when no worktreePath", () => {
		const repoPath = "/test/repo";
		repositoriesStore.add({ path: repoPath, displayName: "Test Repo" });
		repositoriesStore.setActive(repoPath);
		repositoriesStore.setWorkspace(repoPath, "main", {
			branchName: "main",
			worktreePath: null,
		});
		repositoriesStore.setActiveWorkspace(repoPath, "main");

		const { container } = render(() => <Toolbar repoPath={repoPath} />);
		const launcher = container.querySelector("[data-testid='ide-launcher']")!;
		expect(launcher.getAttribute("data-repo-path")).toBe(repoPath);
	});

	it("IdeLauncher receives repoPath when no active branch", () => {
		const repoPath = "/test/repo";

		const { container } = render(() => <Toolbar repoPath={repoPath} />);
		const launcher = container.querySelector("[data-testid='ide-launcher']")!;
		expect(launcher.getAttribute("data-repo-path")).toBe(repoPath);
	});

	it("IdeLauncher receives the active editor tab's cursor position", () => {
		const repoPath = "/test/repo";
		repositoriesStore.add({ path: repoPath, displayName: "Test Repo" });
		repositoriesStore.setActive(repoPath);
		const id = editorTabsStore.add(repoPath, "src/main.ts");
		editorTabsStore.setActive(id);
		editorTabsStore.setCursor(id, 42, 7);

		const { container } = render(() => <Toolbar repoPath={repoPath} />);
		const launcher = container.querySelector("[data-testid='ide-launcher']")!;
		expect(launcher.getAttribute("data-cursor-line")).toBe("42");
		expect(launcher.getAttribute("data-cursor-col")).toBe("7");
	});

	// -------------------------------------------------------------------------
	// Plan button is REMOVED (now plan items go through Activity Center)
	// -------------------------------------------------------------------------
	it("plan button is not rendered (plan moved to Activity Center)", () => {
		const { container } = render(() => <Toolbar />);
		expect(container.querySelector(".plan-button")).toBeNull();
		expect(container.querySelector(".plan-button-group")).toBeNull();
	});

	// -------------------------------------------------------------------------
	// Bell (Activity Center) — PR notifications
	// -------------------------------------------------------------------------
	describe("bell timeline", () => {
		const events = [
			{
				id: "evt:1",
				tsMs: Date.now() - 60_000,
				category: "agents",
				kind: "agent-finished",
				title: "Claude",
				text: "done · Splits resizable",
				detail: "ran 28s",
				repoPath: "/repo",
				link: { kind: "terminal", target: "pty-1" },
			},
			{
				id: "run:r1",
				tsMs: Date.now() - 120_000,
				category: "workflows",
				kind: "workflow-failed",
				title: "Workflow",
				text: 'issue-to-plan · failed at step "review"',
				detail: "run r1 · 4/6 steps · 12m",
				repoPath: "/repo",
				link: { kind: "workflow-run", target: "r1" },
				runId: "r1",
			},
		];

		beforeEach(() => {
			vi.mocked(invoke).mockImplementation(async (command: string) =>
				command === "timeline_list" ? { events } : undefined,
			);
		});

		afterEach(() => {
			vi.mocked(invoke).mockReset().mockResolvedValue(undefined);
		});

		it("bell is always visible even with no notifications", () => {
			const { container } = render(() => <Toolbar />);
			expect(container.querySelector(".bell")).not.toBeNull();
		});

		// Catches: the badge counting history again (PR events, plugin rows, progress), which showed 179.
		it("badge counts neither PR events, activity items nor unread progress", () => {
			activityStore.registerSection({ id: "plan", label: "PLAN", priority: 10, canDismissAll: false });
			addTestNotif();
			addTestActivityItem({ id: "a1" });
			progressStore.presentLive({
				repo_path: "/repo",
				payload: { id: 1, project: "/repo", createdAtMs: Date.now(), type: "done", text: "Finished", ptyId: "pty-1" },
			} as never);
			const { container } = render(() => <Toolbar />);
			expect(container.querySelector(".notifCount")).toBeNull();
		});

		// Catches: opening the popover clearing every badge, or opening an error removing its history.
		it("clears the error badge only when its row is opened, without hiding history", async () => {
			const error = {
				id: "evt:42",
				tsMs: Date.now(),
				category: "system",
				kind: "system-error",
				title: "Disk error",
				text: "Check the disk",
			};
			let pendingErrors = 1;
			vi.mocked(invoke).mockImplementation(async (command, args) => {
				if (command === "timeline_acknowledge" && args && "id" in args && args.id === 42) pendingErrors = 0;
				if (command === "timeline_list") return { events: [...events, error], pendingErrors };
				return undefined;
			});
			const { container, findByRole } = render(() => <Toolbar />);
			await waitFor(() => expect(container.querySelector(".notifCount")?.textContent).toBe("1"));
			fireEvent.click(container.querySelector(".bell")!);
			const row = await findByRole("button", { name: /Disk error/ });
			expect(container.querySelector(".notifCount")?.textContent).toBe("1");
			fireEvent.click(row);
			await waitFor(() => expect(container.querySelector(".notifCount")).toBeNull());
			expect(row).toBeVisible();
		});

		it("clicking the bell toggles the timeline popover", () => {
			const { container } = render(() => <Toolbar />);
			const bell = container.querySelector(".bell")!;
			fireEvent.click(bell);
			expect(container.querySelector(".popover")).not.toBeNull();
			fireEvent.click(bell);
			expect(container.querySelector(".popover")).toBeNull();
		});

		// Catches: the live sections coming back into the bell, duplicating the sidebar.
		it("has no waiting, progress or PR update sections", async () => {
			addTestNotif();
			const { container, findAllByTestId } = render(() => <Toolbar />);
			fireEvent.click(container.querySelector(".bell")!);
			await findAllByTestId("bell-row");
			expect(container.textContent).not.toContain("WAITING ON YOU");
			expect(container.textContent).not.toContain("Terminal Progress");
			expect(container.textContent).not.toContain("PR UPDATES");
			expect(container.querySelector('[data-testid="needs-you"]')).toBeNull();
		});

		// Catches: rows rendered without the backend text, or dismissable history.
		it("renders one line per backend event with no dismiss control", async () => {
			const { container, findAllByTestId } = render(() => <Toolbar />);
			fireEvent.click(container.querySelector(".bell")!);
			const rows = await findAllByTestId("bell-row");
			expect(rows).toHaveLength(2);
			expect(rows[0].textContent).toContain("Claude");
			expect(rows[0].textContent).toContain("done · Splits resizable");
			expect(rows[1].textContent).toContain('failed at step "review"');
			expect(container.querySelector(".popover")?.textContent).not.toContain("Dismiss");
		});

		// Catches: a filter that never reaches the backend, so Workflows shows every row.
		it("asks the backend for the chosen filter, repository scope and search", async () => {
			repositoriesStore.add({ path: "/repo", displayName: "Repo" });
			repositoriesStore.setActive("/repo");
			const { container, findByRole, findAllByTestId } = render(() => <Toolbar />);
			fireEvent.click(container.querySelector(".bell")!);
			await findAllByTestId("bell-row");
			fireEvent.click(await findByRole("tab", { name: "Workflows" }));
			await waitFor(() =>
				expect(invoke).toHaveBeenCalledWith("timeline_list", {
					query: { category: "workflows", repoPath: "/repo" },
				}),
			);
		});

		// Catches: one backend query per keystroke while the user types a search.
		it("sends the search to the backend once, after typing pauses", async () => {
			const { container, findAllByTestId } = render(() => <Toolbar />);
			fireEvent.click(container.querySelector(".bell")!);
			await findAllByTestId("bell-row");
			const input = container.querySelector('input[type="search"]') as HTMLInputElement;
			for (const text of ["d", "do", "don", "done"]) fireEvent.input(input, { target: { value: text } });
			const searches = () =>
				vi
					.mocked(invoke)
					.mock.calls.filter(([cmd, args]) => cmd === "timeline_list" && (args as any)?.query?.query)
					.map(([, args]) => (args as any).query.query);
			expect(searches()).toEqual([]);
			await waitFor(() => expect(searches()).toEqual(["done"]));
		});

		// Catches: the journal losing its only entry point after the static row is removed.
		it("Full journal opens the Progress dialog for the active repository", async () => {
			repositoriesStore.add({ path: "/repo/progress", displayName: "Progress Repo" });
			repositoriesStore.setActive("/repo/progress");
			const { container, findByText } = render(() => <Toolbar />);
			fireEvent.click(container.querySelector(".bell")!);
			fireEvent.click(await findByText(/Full journal/));
			expect(progressStore.dialogVisible()).toBe(true);
			expect(progressStore.requestedProject()).toBe("/repo/progress");
		});
	});

	describe("plan items filtered by active repo", () => {
		beforeEach(() => {
			activityStore.registerSection({ id: "plan", label: "ACTIVE PLAN", priority: 10, canDismissAll: false });
			repositoriesStore.add({ path: "/repo/a", displayName: "Repo A" });
			repositoriesStore.add({ path: "/repo/b", displayName: "Repo B" });
		});

		it("last-item button shows plan from active repo only", () => {
			repositoriesStore.setActive("/repo/b");
			activityStore.addItem({
				id: "p1",
				pluginId: "plan",
				sectionId: "plan",
				title: "Plan A",
				icon: "<svg/>",
				dismissible: true,
				repoPath: "/repo/a",
			});
			activityStore.addItem({
				id: "p2",
				pluginId: "plan",
				sectionId: "plan",
				title: "Plan B",
				icon: "<svg/>",
				dismissible: true,
				repoPath: "/repo/b",
			});

			const { container } = render(() => <Toolbar />);
			const btn = container.querySelector(".lastItemBtn");
			expect(btn?.textContent).toContain("Plan B");
		});

		it("switching active repo updates visible plans", () => {
			repositoriesStore.setActive("/repo/a");
			activityStore.addItem({
				id: "p1",
				pluginId: "plan",
				sectionId: "plan",
				title: "Plan A",
				icon: "<svg/>",
				dismissible: true,
				repoPath: "/repo/a",
			});
			activityStore.addItem({
				id: "p2",
				pluginId: "plan",
				sectionId: "plan",
				title: "Plan B",
				icon: "<svg/>",
				dismissible: true,
				repoPath: "/repo/b",
			});

			const { container } = render(() => <Toolbar />);
			const btn1 = container.querySelector(".lastItemBtn");
			expect(btn1?.textContent).toContain("Plan A");

			repositoriesStore.setActive("/repo/b");
			const btn2 = container.querySelector(".lastItemBtn");
			expect(btn2?.textContent).toContain("Plan B");
		});
	});

	// -------------------------------------------------------------------------
	// Last-item shortcut button
	// -------------------------------------------------------------------------
	describe("last-item shortcut button", () => {
		it("hidden when no items exist", () => {
			const { container } = render(() => <Toolbar />);
			expect(container.querySelector(".lastItemBtn")).toBeNull();
		});

		it("visible when an activity item exists", () => {
			activityStore.registerSection({ id: "plan", label: "PLAN", priority: 10, canDismissAll: false });
			addTestActivityItem({ title: "My Plan" });
			const { container } = render(() => <Toolbar />);
			expect(container.querySelector(".lastItemBtn")).not.toBeNull();
		});

		it("visible when a PR notification exists", () => {
			addTestNotif({ branch: "my-feature" });
			const { container } = render(() => <Toolbar />);
			expect(container.querySelector(".lastItemBtn")).not.toBeNull();
		});

		it("shows activity item title in last-item button", () => {
			activityStore.registerSection({ id: "plan", label: "PLAN", priority: 10, canDismissAll: false });
			addTestActivityItem({ title: "Active Plan" });
			const { container } = render(() => <Toolbar />);
			const btn = container.querySelector(".lastItemBtn");
			expect(btn?.textContent).toContain("Active Plan");
		});

		it("shows PR branch name when PR is the last item", () => {
			addTestNotif({ branch: "hotfix/critical" });
			const { container } = render(() => <Toolbar />);
			const btn = container.querySelector(".lastItemBtn");
			expect(btn?.textContent).toContain("hotfix/critical");
		});
	});

	// The app name used to be position:absolute at left:50% inside .left, so at a
	// narrow sidebar it was painted straight over the right-aligned toggles.
	describe("left region layout", () => {
		// sidebarWidth is module-level state; don't leak a narrow width into later tests.
		afterEach(() => uiStore.setSidebarWidth(300));

		it("keeps the app name in the flex flow, never absolutely positioned", () => {
			const { container } = render(() => <Toolbar />);
			const left = container.querySelector(".left");
			expect(left).not.toBeNull();
			// Spacers on both sides make the name a shrinkable flex item that stays
			// visually centred without being able to overlap the toggles.
			expect(left?.querySelectorAll(".leftSpacer").length).toBe(2);
			const name = left?.querySelector(".appName");
			expect(name).not.toBeNull();
			expect(name?.previousElementSibling?.classList.contains("leftSpacer")).toBe(true);
		});
	});
	describe("ahead/behind count", () => {
		/** Answers `get_github_status` per checkout path, like the Rust command does. */
		function mockCheckoutStatus(byPath: Record<string, { ahead: number; behind: number }>) {
			vi.mocked(invoke).mockImplementation(async (cmd: string, args?: unknown) => {
				if (cmd !== "get_github_status") return undefined;
				const path = (args as { path: string }).path;
				const counts = byPath[path] ?? { ahead: 0, behind: 0 };
				return { has_remote: true, current_branch: "b", ...counts };
			});
		}

		function selectBranch(repoPath: string, branch: string, worktreePath: string | null) {
			repositoriesStore.add({ path: repoPath, displayName: "Repo" });
			repositoriesStore.setActive(repoPath);
			repositoriesStore.setWorkspace(repoPath, branch, { branchName: branch, worktreePath });
			repositoriesStore.setActiveWorkspace(repoPath, branch);
		}

		afterEach(() => {
			vi.mocked(invoke).mockReset();
			vi.mocked(invoke).mockResolvedValue(undefined);
		});

		it("does not show the repo root count next to a worktree branch without upstream", async () => {
			const root = "/ab1/repo";
			// Main checkout is 1004 ahead of origin/main; the worktree branch has no upstream (0/0).
			githubStore.setRemoteStatus(root, { has_remote: true, current_branch: "main", ahead: 1004, behind: 0 });
			mockCheckoutStatus({ "/ab1/repo-wt/feat": { ahead: 0, behind: 0 } });
			selectBranch(root, "feat", "/ab1/repo-wt/feat");

			const { container } = render(() => <Toolbar repoPath={root} />);

			await waitFor(() =>
				expect(vi.mocked(invoke)).toHaveBeenCalledWith("get_github_status", { path: "/ab1/repo-wt/feat" }),
			);
			expect(container.querySelector(".aheadBehind")).toBeNull();
		});

		it("shows the worktree's own count when its branch is ahead of its upstream", async () => {
			const root = "/ab2/repo";
			githubStore.setRemoteStatus(root, { has_remote: true, current_branch: "main", ahead: 1004, behind: 0 });
			mockCheckoutStatus({ "/ab2/repo-wt/feat": { ahead: 3, behind: 2 } });
			selectBranch(root, "feat", "/ab2/repo-wt/feat");

			const { container } = render(() => <Toolbar repoPath={root} />);

			await waitFor(() => expect(container.querySelector(".aheadBehind")?.textContent).toBe(" ↑3 ↓2"));
		});

		it("shows the repo root count for the main checkout", () => {
			const root = "/ab3/repo";
			githubStore.setRemoteStatus(root, { has_remote: true, current_branch: "main", ahead: 5, behind: 0 });
			selectBranch(root, "main", null);

			const { container } = render(() => <Toolbar repoPath={root} />);

			expect(container.querySelector(".aheadBehind")?.textContent).toBe(" ↑5");
		});

		it("shows no count for the main checkout when it is level with its upstream", () => {
			const root = "/ab4/repo";
			githubStore.setRemoteStatus(root, { has_remote: true, current_branch: "main", ahead: 0, behind: 0 });
			selectBranch(root, "main", null);

			const { container } = render(() => <Toolbar repoPath={root} />);

			expect(container.querySelector(".aheadBehind")).toBeNull();
		});
	});
});
