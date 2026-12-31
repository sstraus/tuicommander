import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { registerTauriCommand } from "../mocks/tauri";

const { mockRpc, resyncs } = vi.hoisted(() => ({
	mockRpc: vi.fn().mockResolvedValue(undefined),
	resyncs: [] as Array<(reason: "reconnect") => void>,
}));

vi.mock("../../transport", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../transport")>()),
	rpc: mockRpc,
	// The desktop transport never resyncs; keep the callbacks to act as a browser client.
	subscribeEvents: vi.fn(async (_handlers: unknown, options?: { onResync?: (reason: "reconnect") => void }) => {
		if (options?.onResync) resyncs.push(options.onResync);
		return () => {};
	}),
}));

import { listen } from "@tauri-apps/api/event";
import { shouldApplyOscTitle } from "../../components/Terminal/intentTitle";
import { detectAgentForTerminal } from "../../hooks/useAgentPolling";
import { type AppInitDeps, initApp } from "../../hooks/useAppInit";
import { paneLayoutStore } from "../../stores/paneLayout";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import { notifyRemoteConnectionChange, setRemoteBaseUrlLookup } from "../../transportRuntime";
import { takeDraft } from "../../utils/endedTabDrafts";

function createMockDeps(): AppInitDeps {
	return {
		pty: { listActiveSessions: vi.fn().mockResolvedValue([]), close: vi.fn().mockResolvedValue(undefined) },
		setStatusInfo: vi.fn(),
		handleBranchSelect: vi.fn().mockResolvedValue(undefined),
		restoreTabsBesideLive: vi.fn().mockResolvedValue(undefined),
		refreshAllBranchStats: vi.fn(),
		getDefaultFontSize: () => 14,
		stores: {
			hydrate: vi.fn().mockResolvedValue(undefined),
			startPolling: vi.fn(),
			stopPolling: vi.fn(),
			startAutoFetch: vi.fn(),
			startPrNotificationTimer: vi.fn(),
			loadFontFromConfig: vi.fn(),
			startDictationSettingsSync: vi.fn(() => vi.fn()),
			refreshDictationConfig: vi.fn().mockResolvedValue(undefined),
			startUserActivityListening: vi.fn(),
		},
		applyPlatformClass: vi.fn().mockReturnValue("macos"),
		registerRepo: vi.fn().mockResolvedValue(undefined),
	};
}

type Handler = (event: { payload: unknown }) => void;

async function start(deps = createMockDeps()) {
	const handlers = new Map<string, Handler>();
	vi.mocked(listen).mockImplementation(((event: string, h: Handler) => {
		handlers.set(event, h);
		return Promise.resolve(vi.fn());
	}) as unknown as typeof listen);
	await initApp(deps);
	return handlers;
}

describe("Rust suspended-session events", () => {
	beforeEach(() => {
		vi.useFakeTimers();
		mockRpc.mockReset().mockResolvedValue(undefined);
		resyncs.length = 0;
		for (const id of terminalsStore.getIds()) terminalsStore.remove(id);
	});
	afterEach(() => {
		vi.restoreAllMocks();
		vi.useRealTimers();
		repositoriesStore._testCancelPendingSave();
		paneLayoutStore._testCancelPendingSave();
	});
	// Catches: EOF removing a remotely suspended tab because its Rust record was ignored.
	it("adopts suspension before the session-closed event", async () => {
		const handlers = await start();
		const id = terminalsStore.add({
			sessionId: "old-pty",
			cwd: "/Gits/alpha",
			name: "shell",
			fontSize: 14,
			awaitingInput: null,
			tuicSession: "peer",
		});
		handlers.get("session-suspended")?.({
			payload: {
				record: {
					tuic_session: "peer",
					session_id: "old-pty",
					cwd: "/Gits/alpha",
					name: "shell",
					agent_type: null,
					agent_session_id: null,
					launch_command: null,
					alias: "al-1",
					pane_slot: null,
					worktree: null,
					reason: "user",
				},
			},
		});
		handlers.get("session-closed")?.({ payload: { session_id: "old-pty" } });
		await vi.advanceTimersByTimeAsync(60_000);
		expect(terminalsStore.get(id)).toMatchObject({ suspended: true, sessionId: null, alias: "al-1" });
	});
	// Catches: a page that stays open while the app restarts keeps the terminals of the old
	// process, or misses the sessions that started while it was not connected.
	it("replaces the terminals of the old process after a reconnect", async () => {
		const deps = createMockDeps();
		await start(deps);
		const add = (tuicSession: string) =>
			terminalsStore.add({
				sessionId: `old-${tuicSession}`,
				cwd: "/Gits/alpha",
				name: tuicSession,
				fontSize: 14,
				awaitingInput: null,
				tuicSession,
			});
		const gone = add("gone");
		const resumed = add("resumed");
		const suspended = add("suspended");
		const list = vi.mocked(deps.pty.listActiveSessions);
		terminalsStore.setActive(gone);
		for (const id of [gone, resumed]) {
			const composeDraft = () => ({ text: `draft of ${id}`, open: true });
			terminalsStore.update(id, { ref: { composeDraft } } as never);
		}
		const live = (id: string, tuic_session: string) => ({
			session_id: id,
			tuic_session,
			cwd: "/Gits/alpha",
			state: { shell_state: "idle" as const },
		});
		list.mockRejectedValueOnce(new Error("502"));
		list.mockResolvedValue([live("new-resumed", "resumed"), live("new-started", "started")]);
		mockRpc.mockImplementation(async (command: string) =>
			command === "suspended_session_action"
				? {
						suspended: { tuic_session: "suspended", session_id: "old-suspended", cwd: "/Gits/alpha", agent_type: null },
					}
				: undefined,
		);
		for (const resync of resyncs) resync("reconnect");
		await vi.advanceTimersByTimeAsync(0);
		// A failed read removes nothing.
		expect(terminalsStore.get(gone)?.sessionId).toBe("old-gone");
		await vi.advanceTimersByTimeAsync(1_000);
		expect(terminalsStore.get(gone)).toBeUndefined();
		expect(terminalsStore.get(resumed)).toMatchObject({ sessionId: "new-resumed", shellState: "idle" });
		expect(terminalsStore.state.activeId).toBe(resumed);
		expect(terminalsStore.get(suspended)).toMatchObject({ suspended: true, sessionId: null });
		expect(terminalsStore.getTerminalForSession("new-started")).toBeTruthy();
		expect(terminalsStore.getIds()).toHaveLength(3);
		// Unsent text waits only for the agent whose tab is gone.
		expect(takeDraft("gone")?.text).toBe(`draft of ${gone}`);
		expect(takeDraft("resumed")).toBeUndefined();
	});
	// Catches: a tab without a record stays open after an agent closes its suspended session.
	it("removes only the suspended tab whose session was closed", async () => {
		const handlers = await start();
		const add = (tuicSession: string, suspended: boolean) =>
			terminalsStore.add({
				sessionId: suspended ? null : `pty-${tuicSession}`,
				cwd: "/Gits/alpha",
				name: "worker",
				fontSize: 14,
				awaitingInput: null,
				tuicSession,
				suspended,
			});
		const closed = add("peer", true);
		const otherSuspended = add("other", true);
		const live = add("live", false);
		for (const session_id of ["peer", "live"]) {
			handlers.get("session-closed")?.({ payload: { session_id, reason: "suspended_closed" } });
		}
		expect(terminalsStore.get(closed)).toBeUndefined();
		expect(terminalsStore.get(otherSuspended)?.suspended).toBe(true);
		expect(terminalsStore.get(live)?.sessionId).toBe("pty-live");
	});
	// Catches: a session closed while this client was away comes back from savedTerminals,
	// or a failed read deletes a tab that can still resume.
	it("restores a saved suspended tab unless its own daemon no longer has the record", async () => {
		const saved = (tuicSession: string) => ({
			frontendId: `term-${tuicSession}`,
			agentType: null,
			tuicSession,
			name: tuicSession,
			cwd: "/away",
			fontSize: 14,
			suspended: true,
		});
		const record = { tuic_session: "kept", session_id: "old", cwd: "/away/local", agent_type: null };
		repositoriesStore.add({ path: "/away/local", displayName: "Local" });
		repositoriesStore.add({ path: "/away/remote", displayName: "Remote", connectionId: "mint" });
		const identities = (path: string) =>
			repositoriesStore.get(path)?.workspaces.main.savedTerminals?.map((tab) => tab.tuicSession);
		const open = () => terminalsStore.getIds().map((id) => terminalsStore.get(id)?.tuicSession);
		const restart = async () => {
			for (const id of terminalsStore.getIds()) terminalsStore.remove(id);
			repositoriesStore.setWorkspace("/away/local", "main", {
				worktreePath: "/away/local",
				savedTerminals: [saved("kept"), saved("closed")],
			});
			repositoriesStore.setWorkspace("/away/remote", "main", {
				worktreePath: "/away/remote",
				savedTerminals: [saved("far")],
			});
			await start();
		};
		let localRead = () => Promise.reject(new Error("unreadable")) as Promise<unknown>;
		mockRpc.mockImplementation((command: string, args: { request?: { action: string } }, connection?: string) => {
			if (command !== "suspended_session_action" || args.request?.action !== "list") return Promise.resolve(undefined);
			return connection ? Promise.resolve({}) : localRead();
		});
		try {
			await restart();
			expect(open()).toEqual(["kept", "closed", "far"]);

			localRead = () => Promise.resolve({ kept: record });
			await restart();
			expect(open()).toEqual(["kept", "far"]);
			expect(identities("/away/local")).toEqual(["kept"]);
			expect(identities("/away/remote")).toEqual(["far"]);

			setRemoteBaseUrlLookup((id) => (id === "mint" ? "http://mint" : undefined));
			notifyRemoteConnectionChange("mint");
			await vi.waitFor(() => expect(open()).toEqual(["kept"]));
			expect(identities("/away/remote")).toEqual([]);
		} finally {
			setRemoteBaseUrlLookup(() => undefined);
			repositoriesStore.remove("/away/local");
			repositoriesStore.remove("/away/remote");
		}
	});
	// Catches: resumed retained tabs remain root tabs when session-created supplies their parent.
	it("adopts the parent when a suspended tab resumes", async () => {
		const handlers = await start();
		const id = terminalsStore.add({
			sessionId: null,
			cwd: "/Gits/alpha",
			name: "worker",
			fontSize: 14,
			awaitingInput: null,
			tuicSession: "peer",
			suspended: true,
		});
		handlers.get("session-created")?.({
			payload: {
				session_id: "resumed-pty",
				tuic_session: "peer",
				cwd: "/Gits/alpha",
				agent_type: "ego",
				display_name: "worker",
				parent_session: "parent",
			},
		});
		expect(terminalsStore.get(id)).toMatchObject({
			sessionId: "resumed-pty",
			suspended: false,
			parentSession: "parent",
		});
	});

	/** The backend names the program in the foreground of the tab's PTY (null: the shell). */
	const runs = (id: string, agentType: string | null) => {
		registerTauriCommand("get_session_foreground_process", () => agentType);
		registerTauriCommand("get_session_leaf_pid", () => null);
		registerTauriCommand("discover_agent_session", () => null);
		return detectAgentForTerminal(id, agentType ? "busy" : "idle");
	};

	// Catches: Resume on a suspended tab, no message, quit: the shell that starts before the
	// agent erases the session id, and discovery does not find an old idle conversation.
	it("keeps the session id of a suspended tab until its agent runs again", async () => {
		const handlers = await start();
		const id = terminalsStore.add({
			sessionId: null,
			cwd: "/Gits/alpha",
			name: "worker",
			fontSize: 14,
			awaitingInput: null,
			tuicSession: "peer",
			suspended: true,
			agentType: "codex",
			agentSessionId: "conversation-1",
		});
		handlers.get("session-created")?.({
			payload: { session_id: "resumed-pty", tuic_session: "peer", cwd: "/Gits/alpha", agent_type: "codex" },
		});
		await runs(id, null);
		await runs(id, "codex");
		expect(terminalsStore.get(id)).toMatchObject({ agentType: "codex", agentSessionId: "conversation-1" });

		// Once the agent ran, its end and another agent forget the conversation.
		await runs(id, null);
		await runs(id, "codex");
		expect(terminalsStore.get(id)?.agentSessionId).toBeNull();
	});

	// Catches: a tab saved with a linked folder stays outside its project after its resume.
	it.each([
		["the event arrives first", null],
		["the resume answers first", "resumed-pty"],
	])("moves a tab with a linked folder to its project when %s", async (_order, sessionId) => {
		repositoriesStore.add({ path: "/Gits/linked", displayName: "Linked" });
		repositoriesStore.setWorkspace("/Gits/linked", "main", { worktreePath: "/Gits/linked" });
		const handlers = await start();
		const id = terminalsStore.add({
			sessionId,
			cwd: "/Gits/link",
			name: "worker",
			fontSize: 14,
			awaitingInput: null,
			tuicSession: "peer",
		});
		handlers.get("session-created")?.({
			payload: { session_id: "resumed-pty", tuic_session: "peer", cwd: "/Gits/linked" },
		});
		expect(terminalsStore.get(id)).toMatchObject({ cwd: "/Gits/linked", repoPath: "/Gits/linked" });
		expect(repositoriesStore.get("/Gits/linked")?.workspaces.main?.terminals).toContain(id);
	});

	// Catches: a tab resumed in another window appears a second time here, its automatic title
	// replaces the chosen name in the backend, and the first tab can resume the conversation again.
	it("adopts the PTY that another window opened for a restored tab", async () => {
		const handlers = await start();
		const id = terminalsStore.add({
			sessionId: null,
			cwd: "/Gits/alpha",
			name: "X one",
			nameIsCustom: true,
			fontSize: 14,
			awaitingInput: null,
			tuicSession: "peer",
			agentType: "codex",
			agentSessionId: "conversation-1",
		});
		terminalsStore.update(id, { resumePending: true, pendingResumeCommand: "codex resume conversation-1" });
		handlers.get("session-created")?.({
			payload: { session_id: "other-window-pty", tuic_session: "peer", cwd: "/Gits/alpha", parent_session: "parent" },
		});

		const tabs = terminalsStore.getIds().map((tab) => terminalsStore.get(tab)!);
		expect(tabs.map((tab) => [tab.id, tab.name, tab.sessionId, tab.parentSession])).toEqual([
			[id, "X one", "other-window-pty", "parent"],
		]);
		expect(shouldApplyOscTitle({ ...tabs[0], intentTabTitle: true })).toBe(false);
		expect(mockRpc.mock.calls.filter(([command]) => command === "set_session_name").map(([, args]) => args)).toEqual([
			{ sessionId: "other-window-pty", name: "X one", isCustom: true },
		]);

		// The other window only looked at the tab: the offer stays. It resumed: the offer is used.
		await runs(id, null);
		expect(terminalsStore.get(id)?.pendingResumeCommand).toBe("codex resume conversation-1");
		await runs(id, "codex");
		expect(terminalsStore.get(id)).toMatchObject({ pendingResumeCommand: null, agentSessionId: "conversation-1" });

		// The other window closes the tab: it ends here too.
		handlers.get("session-closed")?.({ payload: { session_id: "other-window-pty" } });
		await vi.advanceTimersByTimeAsync(60_000);
		expect(terminalsStore.get(id)).toBeUndefined();
	});

	// Catches: this window did not open the branch yet, so the new tab gets an automatic name.
	it("names a tab after its saved record when another window opens it first", async () => {
		repositoriesStore.add({ path: "/away/names", displayName: "Names" });
		repositoriesStore.setWorkspace("/away/names", "main", {
			worktreePath: "/away/names",
			savedTerminals: [
				{
					frontendId: "term-names",
					agentType: "codex",
					tuicSession: "peer",
					name: "X one",
					nameIsCustom: true,
					cwd: "/away/names",
					fontSize: 14,
				},
			],
		});
		try {
			const handlers = await start();
			handlers.get("session-created")?.({
				payload: { session_id: "other-window-pty", tuic_session: "peer", cwd: "/away/names" },
			});
			const tab = terminalsStore.get(terminalsStore.getTerminalForSession("other-window-pty")!);
			expect(tab).toMatchObject({ name: "X one", nameIsCustom: true, nameFromSpawn: false });
		} finally {
			repositoriesStore.remove("/away/names");
		}
	});
});
