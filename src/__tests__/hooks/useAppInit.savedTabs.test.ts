import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createBranchSelectionCoordinator } from "../../hooks/git/createBranchSelectionCoordinator";
import { type AppInitDeps, initApp } from "../../hooks/useAppInit";
import { paneLayoutStore } from "../../stores/paneLayout";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import type { SavedTerminal } from "../../types";
import { navigateToTerminal } from "../../utils/navigateToTerminal";
import { testInScope } from "../helpers/store";
import { registerTauriCommand } from "../mocks/tauri";

vi.mock("../../utils/agentSession", () => ({
	verifyAndBuildResumeCommand: async () => "claude --resume x",
	resolveAgentResume: async () => ({ cmd: "claude --resume x", verified: false }),
}));

const REPO = "/Gits/alpha";
const OTHER = "/Gits/beta";

const saved = (name: string, index: number, over: Partial<SavedTerminal> = {}): SavedTerminal => ({
	frontendId: `term-${800 + index}`,
	name,
	cwd: REPO,
	fontSize: 14,
	agentType: "claude",
	agentSessionId: `session-${name}`,
	tuicSession: `tab-${name}`,
	...over,
});

const live = (name: string, cwd = REPO, state: Record<string, unknown> = {}) => ({
	session_id: `pty-${name}`,
	tuic_session: `tab-${name}`,
	cwd,
	display_name: name,
	state: { agent_type: "claude", ...state },
});

/** Page start with the real branch selection: what a reload or an app start shows. */
describe("saved tabs at page start", () => {
	const start = async (sessions: ReturnType<typeof live>[]) => {
		const { handleBranchSelect, restoreTabsBesideLive } = createBranchSelectionCoordinator({
			repo: { getDiffStats: async () => ({ additions: 0, deletions: 0 }) },
			pty: { canSpawn: async () => true },
			setStatusInfo: () => {},
			getDefaultFontSize: () => 14,
		});
		await initApp({
			pty: { listActiveSessions: async () => sessions, close: async () => {} },
			setStatusInfo: () => {},
			handleBranchSelect,
			restoreTabsBesideLive,
			refreshAllBranchStats: () => {},
			getDefaultFontSize: () => 14,
			stores: {
				hydrate: async () => {},
				startPolling: () => {},
				stopPolling: () => {},
				startAutoFetch: () => {},
				startPrNotificationTimer: () => {},
				loadFontFromConfig: () => {},
				startDictationSettingsSync: () => () => {},
				refreshDictationConfig: async () => {},
				startUserActivityListening: () => {},
			},
			applyPlatformClass: () => "macos",
			registerRepo: async () => {},
		} as unknown as AppInitDeps);
	};
	const nameOf = (id: string | null) => terminalsStore.get(id ?? "")?.tuicSession;
	const shown = () => (repositoriesStore.getWorkspace(REPO, "main")?.terminals ?? []).map(nameOf).toSorted();

	const openRepo = (savedTerminals: SavedTerminal[], lastActiveTerminal?: string) => {
		repositoriesStore.add({ path: OTHER, displayName: "beta" });
		repositoriesStore.setWorkspace(OTHER, "main", { worktreePath: OTHER, isMain: true });
		repositoriesStore.add({ path: REPO, displayName: "alpha" });
		repositoriesStore.setWorkspace(REPO, "main", {
			worktreePath: REPO,
			isMain: true,
			savedTerminals,
			lastActiveTerminal,
		});
		repositoriesStore.setActiveWorkspace(REPO, "main");
		repositoriesStore.setActive(REPO);
	};

	beforeEach(() => {
		vi.useFakeTimers();
	});

	afterEach(async () => {
		// The reset saves after a delay: let that write end here, not in the next test.
		paneLayoutStore.reset();
		await vi.runOnlyPendingTimersAsync();
		vi.useRealTimers();
		for (const id of terminalsStore.getIds()) terminalsStore.remove(id);
		for (const path of repositoriesStore.getPaths()) repositoriesStore.remove(path);
	});

	// Catches: one live terminal hides the other saved tabs of the branch after a reload.
	it("shows every saved agent tab beside the live one, once each", async () => {
		openRepo([saved("a", 0), saved("b", 1), saved("c", 2)]);
		await testInScope(async () => {
			await start([live("b")]);
			expect(shown()).toEqual(["tab-a", "tab-b", "tab-c"]);
			expect(nameOf(terminalsStore.state.activeId)).toBe("tab-b");
		});
	});

	// Catches: a suspended tab plus any live session hides the other saved tabs at app start.
	it("shows every saved agent tab beside a suspended one while another repository has a live session", async () => {
		openRepo([saved("a", 0), saved("b", 1, { suspended: true }), saved("c", 2)]);
		await testInScope(async () => {
			await start([live("elsewhere", OTHER)]);
			expect(shown()).toEqual(["tab-a", "tab-b", "tab-c"]);
		});
	});

	// Catches: a page start moves the user to another tab because that one has an error.
	it("keeps the remembered tab active when another tab has an error", async () => {
		openRepo([saved("a", 0), saved("b", 1), saved("c", 2)], "term-801");
		await testInScope(async () => {
			await start([live("a", REPO, { activity: "error" }), live("b")]);
			expect(terminalsStore.get("term-800")?.sessionActivity).toBe("error");
			expect(nameOf(terminalsStore.state.activeId)).toBe("tab-b");
			expect(shown()).toEqual(["tab-a", "tab-b", "tab-c"]);
		});
	});

	// Contract inputs: a branch that is not open, with one live tab of another client and two
	// saved agent tabs; the window shows a split; the agent is opened twice.
	// Catches: opening an agent hides the other saved tabs of its branch, restores one twice,
	// moves the user to another tab, changes the split or starts a saved agent.
	it("shows every saved tab beside an agent that is opened from its row", async () => {
		openRepo([saved("a", 0), saved("b", 1), saved("c", 2)]);
		repositoriesStore.setActiveWorkspace(OTHER, "main");
		repositoriesStore.setActive(OTHER);
		await testInScope(async () => {
			await start([live("elsewhere", OTHER), live("b")]);
			expect(shown()).toEqual(["tab-b"]);
			const [first] = repositoriesStore.getWorkspace(OTHER, "main")?.terminals ?? [];
			const group = paneLayoutStore.createGroup();
			paneLayoutStore.setRoot({ type: "leaf", id: group });
			paneLayoutStore.addTab(group, { id: first, type: "terminal" });
			paneLayoutStore.split(group, "vertical");
			const layout = JSON.stringify(paneLayoutStore.serialize());

			const [agent] = repositoriesStore.getWorkspace(REPO, "main")?.terminals ?? [];
			navigateToTerminal(agent);
			navigateToTerminal(agent);
			await vi.advanceTimersByTimeAsync(100);

			expect(shown()).toEqual(["tab-a", "tab-b", "tab-c"]);
			expect(repositoriesStore.state.activeRepoPath).toBe(REPO);
			expect(nameOf(terminalsStore.state.activeId)).toBe("tab-b");
			expect(paneLayoutStore.isSplit()).toBe(true);
			expect(JSON.stringify(paneLayoutStore.serialize())).toBe(layout);
			const restored = terminalsStore.getIds().map((id) => terminalsStore.get(id)!);
			expect(
				restored
					.filter((tab) => ["tab-a", "tab-c"].includes(tab.tuicSession ?? ""))
					.map((tab) => [tab.sessionId, tab.pendingInitCommand, tab.pendingResumeCommand]),
			).toEqual([
				[null, null, "claude --resume x"],
				[null, null, "claude --resume x"],
			]);
		});
	});

	// Catches: a page start closes a split, or writes the layout that every open client shares.
	it.each([
		["two live tabs", ["a", "b"]],
		["a live tab and a saved one", ["a"]],
	])("keeps the split of %s and does not write the layout", async (_label, running) => {
		openRepo([saved("a", 0), saved("b", 1), saved("c", 2)], "term-800");
		const written: unknown[] = [];
		registerTauriCommand("save_pane_layout", (args) => void written.push(args));
		registerTauriCommand("load_pane_layout", () => ({
			root: {
				type: "branch",
				direction: "horizontal",
				children: [
					{ type: "leaf", id: "left" },
					{ type: "leaf", id: "right" },
				],
				ratios: [0.5, 0.5],
			},
			groups: {
				left: { id: "left", tabs: [{ type: "terminal", id: "term-800" }], activeTabId: "term-800" },
				right: { id: "right", tabs: [{ type: "terminal", id: "term-801" }], activeTabId: "term-801" },
			},
			activeGroupId: "left",
		}));
		await testInScope(async () => {
			await paneLayoutStore.loadFromDisk();
			await start(running.map((name) => live(name)));
			await vi.advanceTimersByTimeAsync(1000);
			const panes = () =>
				Object.values(paneLayoutStore.state.groups).map((group) => group.tabs.map((tab) => nameOf(tab.id)));
			expect(panes()).toEqual([["tab-a"], ["tab-b"]]);
			expect(paneLayoutStore.isSplit()).toBe(true);
			expect(written).toEqual([]);
			expect(nameOf(terminalsStore.state.activeId)).toBe("tab-a");
			expect(shown()).toEqual(["tab-a", "tab-b", "tab-c"]);
		});
	});
});
