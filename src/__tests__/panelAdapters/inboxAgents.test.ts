import { createRoot } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

// Native event emission can succeed before the receiving WebView has a listener.
// Keep that delivery boundary while exercising the real snapshot producer/receiver.
const wire = vi.hoisted(() => {
	type Listener = (event: { payload: unknown }) => void;
	const listeners = new Map<string, Set<Listener>>();
	return {
		clear: () => listeners.clear(),
		async listen(target: string, event: string, callback: Listener) {
			const key = `${target}:${event}`;
			const callbacks = listeners.get(key) ?? new Set<Listener>();
			callbacks.add(callback);
			listeners.set(key, callbacks);
			return () => callbacks.delete(callback);
		},
		async emitTo(target: string, event: string, payload: unknown) {
			for (const callback of listeners.get(`${target}:${event}`) ?? []) {
				callback({ payload: JSON.parse(JSON.stringify(payload)) });
			}
		},
	};
});

vi.mock("@tauri-apps/api/event", () => ({
	emitTo: wire.emitTo,
	emit: vi.fn().mockResolvedValue(undefined),
	listen: (event: string, callback: (event: { payload: unknown }) => void) => wire.listen("main", event, callback),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
	getCurrentWebviewWindow: () => ({
		listen: (event: string, callback: (event: { payload: unknown }) => void) =>
			wire.listen("panel-inbox", event, callback),
	}),
}));

import type { SessionInfo } from "../../mobile/useSessions";
import { type MainWindowFacts, mainWindowFacts, NO_FACTS, sessionInputs } from "../../panelAdapters/inboxAgents";
import { agentsSection } from "../../stores/agentsSection";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import { createPanelSyncProvider, createPanelSyncReceiver } from "../../utils/panelSync";
import { makeTerminal } from "../helpers/store";

const created: string[] = [];
let dispose: (() => void) | undefined;
let stop: (() => void) | undefined;
afterEach(() => {
	stop?.();
	dispose?.();
	stop = dispose = undefined;
	for (const id of created.splice(0)) terminalsStore.remove(id);
	agentsSection._testStopTracking();
	repositoriesStore._testCancelPendingSave();
	wire.clear();
	vi.useRealTimers();
});

// Recorded 6021499d15 case: main/docked "main 2" for this session, detached "Terminal";
// "Boss tab name" is already present in the backend and masks missing main snapshots.
it("syncs automatic and manual labels after late listener, terminal and session creation, then rename", async () => {
	vi.useFakeTimers();
	vi.setSystemTime(new Date("2026-12-30T07:48:27.842Z"));
	const automaticSession = "89cf1bf2-3f55-4e5b-8f2b-d4b7a4ae335c";
	const manualSession = "af8409e5-6952-4231-92a2-6a6d1dd0ae4d";
	created.push(terminalsStore.add(makeTerminal({ name: "main 2", sessionId: automaticSession })));
	created.push(terminalsStore.add(makeTerminal({ name: "Boss tab name", sessionId: manualSession })));
	const sessions: SessionInfo[] = [
		{ session_id: automaticSession, cwd: null, worktree_path: null, worktree_branch: null },
		{
			session_id: manualSession,
			cwd: null,
			worktree_path: null,
			worktree_branch: null,
			display_name: "Boss tab name",
		},
	];
	const provider = createPanelSyncProvider("inbox", mainWindowFacts, 1000);
	stop = provider.stop;
	provider.start();
	// The initial emit succeeds before the detached document installs its listener.
	await vi.advanceTimersByTimeAsync(0);
	const receiver = createRoot((cleanup) => {
		dispose = cleanup;
		return createPanelSyncReceiver<MainWindowFacts>("inbox");
	});
	const labels = () => sessionInputs(sessions, {}, receiver.state() ?? NO_FACTS).map(({ name }) => name);
	await vi.advanceTimersByTimeAsync(1000);
	expect(labels()).toEqual(["main 2", "Boss tab name"]);

	const late = terminalsStore.add(makeTerminal({ name: "main 3" }));
	created.push(late);
	sessions.push({ session_id: "late-session", cwd: null, worktree_path: null, worktree_branch: null });
	await vi.advanceTimersByTimeAsync(1000);
	expect(labels()).toEqual(["main 2", "Boss tab name", "Terminal"]);
	terminalsStore.update(late, { sessionId: "late-session" });
	await vi.advanceTimersByTimeAsync(1000);
	expect(labels()).toEqual(["main 2", "Boss tab name", "main 3"]);

	terminalsStore.update(late, { name: "Build console" });
	sessions[2].display_name = "Old backend title";
	await vi.advanceTimersByTimeAsync(1000);
	expect(labels()).toEqual(["main 2", "Boss tab name", "Build console"]);
});
