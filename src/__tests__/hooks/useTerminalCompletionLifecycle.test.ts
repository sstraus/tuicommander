import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { mockInvoke, mockListen, mockUnlisten } = vi.hoisted(() => ({
	mockInvoke: vi.fn().mockResolvedValue(undefined),
	mockListen: vi.fn().mockResolvedValue(vi.fn()),
	mockUnlisten: vi.fn(),
}));

vi.mock("../../invoke", () => ({
	invoke: mockInvoke,
	listen: mockListen,
}));

import { applySessionStateEvent } from "../../hooks/useAgentPolling";
import { useTerminalCompletionNotifications } from "../../hooks/useTerminalCompletionNotifications";
import { activityStore } from "../../stores/activityStore";
import { notificationsStore } from "../../stores/notifications";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";

type SystemWakeHandler = (event: { payload: number }) => void;

let nextSession = 0;
const addTerminal = () => {
	const sessionId = `s${++nextSession}`;
	const id = terminalsStore.add({
		sessionId,
		fontSize: 14,
		name: "Claude",
		cwd: "/repo",
		awaitingInput: null,
		agentType: "claude",
	});
	return { id, sessionId };
};

/** One backend `session-state-changed` push carrying completion receipt `sequence`. */
const push = (sessionId: string, sequence: number, muted = false) =>
	applySessionStateEvent({
		session_id: sessionId,
		state: {
			agent_type: "claude",
			agent_state: "idle",
			activity: "idle",
			...(sequence > 0 ? { completion: { sequence, duration_ms: 6_000, muted } } : {}),
		},
	});

const resetStores = () => {
	for (const id of terminalsStore.getIds()) terminalsStore.remove(id);
	for (const path of repositoriesStore.getPaths()) repositoriesStore.remove(path);
	activityStore.clearAll();
};

describe("useTerminalCompletionNotifications", () => {
	let dispose: (() => void) | undefined;
	let systemWakeHandler: SystemWakeHandler | undefined;
	let playCompletion: ReturnType<typeof vi.spyOn>;

	beforeEach(() => {
		vi.useFakeTimers();
		vi.setSystemTime(1_000_000);
		resetStores();
		mockInvoke.mockClear();
		mockListen.mockReset().mockImplementation((event: string, handler: SystemWakeHandler) => {
			if (event === "system-wake") systemWakeHandler = handler;
			return Promise.resolve(mockUnlisten);
		});
		mockUnlisten.mockClear();
		playCompletion = vi.spyOn(notificationsStore, "playCompletion").mockResolvedValue(undefined);
		createRoot((rootDispose) => {
			dispose = rootDispose;
			useTerminalCompletionNotifications();
		});
	});

	afterEach(() => {
		dispose?.();
		dispose = undefined;
		playCompletion.mockRestore();
		resetStores();
		vi.useRealTimers();
	});

	// Catches: a desktop that decides completion itself instead of rendering the receipt.
	it("delivers each new backend receipt once to a background tab", () => {
		const { id, sessionId } = addTerminal();
		terminalsStore.setActive(null);

		push(sessionId, 0);
		push(sessionId, 1);
		push(sessionId, 1);

		expect(playCompletion).toHaveBeenCalledTimes(1);
		expect(playCompletion).toHaveBeenCalledWith(id);
		expect(terminalsStore.get(id)).toMatchObject({ activity: true, unseen: true });
	});

	// Catches: a receipt already held at the first snapshot replayed as a new completion.
	it("treats the first snapshot as the baseline", () => {
		const { sessionId } = addTerminal();
		terminalsStore.setActive(null);

		push(sessionId, 3);

		expect(playCompletion).not.toHaveBeenCalled();
	});

	// Catches: the exit receipt lost because the tab dropped its PTY id first.
	it("delivers the receipt that follows a process exit", () => {
		const { id, sessionId } = addTerminal();
		terminalsStore.setActive(null);
		push(sessionId, 0);

		terminalsStore.update(id, { shellState: "exited", sessionId: null });
		push(sessionId, 1);

		expect(playCompletion).toHaveBeenCalledWith(id);
	});

	// Catches: a muted (orchestrated) receipt that still chimes.
	it("keeps a muted receipt silent", () => {
		const { sessionId } = addTerminal();
		terminalsStore.setActive(null);
		push(sessionId, 0);

		push(sessionId, 1, true);

		expect(playCompletion).not.toHaveBeenCalled();
	});

	it("suppresses completion for the active terminal", () => {
		const { id, sessionId } = addTerminal();
		terminalsStore.setActive(id);
		push(sessionId, 0);

		push(sessionId, 1);

		expect(playCompletion).not.toHaveBeenCalled();
	});

	it("suppresses completions during the system-wake grace window", async () => {
		const { sessionId } = addTerminal();
		terminalsStore.setActive(null);
		push(sessionId, 0);
		await Promise.resolve();
		systemWakeHandler?.({ payload: Date.now() });

		push(sessionId, 1);

		expect(playCompletion).not.toHaveBeenCalled();
	});

	it("unsubscribes from system and session events when disposed", async () => {
		await Promise.resolve();
		const { sessionId } = addTerminal();
		push(sessionId, 0);
		dispose?.();
		dispose = undefined;

		push(sessionId, 1);

		expect(mockUnlisten).toHaveBeenCalledOnce();
		expect(playCompletion).not.toHaveBeenCalled();
	});
});
