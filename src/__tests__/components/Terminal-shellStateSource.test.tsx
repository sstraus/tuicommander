import { render, waitFor } from "@solidjs/testing-library";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { createSession, resize, sendCommand, mockRpc, ptyOptions, mockVerifyResume } = vi.hoisted(() => ({
	createSession: vi.fn().mockResolvedValue("fresh-session"),
	resize: vi.fn().mockResolvedValue(undefined),
	sendCommand: vi.fn().mockResolvedValue(undefined),
	mockRpc: vi.fn(),
	ptyOptions: new Map<
		string,
		{
			onStateChange?: (state: Record<string, unknown>) => void;
			onParsed?: (frame: { type: string; event: unknown }) => void;
		}
	>(),
	mockVerifyResume: vi.fn(),
}));

vi.mock("../../hooks/usePty", () => ({
	usePty: () => ({
		createSession,
		resize,
		sendCommand,
		close: vi.fn(),
	}),
}));
vi.mock("../../transport", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../transport")>()),
	rpc: (...args: unknown[]) => mockRpc(...args),
	subscribePty: (
		sessionId: string,
		_onData: unknown,
		_onExit: unknown,
		options: typeof ptyOptions extends Map<string, infer V> ? V : never,
	) => {
		ptyOptions.set(sessionId, options);
		return Promise.resolve(() => {});
	},
}));
// The mounted tab reconnects to a live PTY; `get_shell_state` returns the raw atom.
const { rawShellState } = vi.hoisted(() => ({
	rawShellState: { value: "busy" as string | null, foreground: "claude" as string | null },
}));
vi.mock("@tauri-apps/api/core", () => ({
	invoke: vi.fn(async (cmd: string) => {
		if (cmd === "get_session_foreground_process") return rawShellState.foreground;
		if (cmd === "get_shell_state") return rawShellState.value;
		return undefined;
	}),
}));
vi.mock("../../utils/agentSession", () => ({
	verifyAndBuildResumeCommand: (...args: unknown[]) => mockVerifyResume(...args),
}));
vi.mock("../../stores/agentConfigs", () => ({
	ensureAgentConfigsForRepo: vi.fn().mockResolvedValue({ getEnvFlags: () => ({}) }),
	agentConfigsForRepo: () => ({ getEnvFlags: () => ({}) }),
}));
vi.mock("../../components/Terminal/glyphCache", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../components/Terminal/glyphCache")>()),
	getSharedMetrics: () => ({ cellWidth: 8, cellHeight: 16 }),
}));
vi.mock("../../components/Terminal/CanvasTerminal", () => ({
	default: () => <div data-testid="canvas" />,
}));

import { Terminal } from "../../components/Terminal/Terminal";
import { appLogger } from "../../stores/appLogger";
import { terminalsStore } from "../../stores/terminals";

const openedTabs: string[] = [];

beforeEach(() => {
	vi.mocked(invoke).mockClear();
	ptyOptions.clear();
	rawShellState.value = "busy";
	rawShellState.foreground = "claude";
	vi.spyOn(appLogger, "info").mockImplementation(() => {});
	vi.spyOn(appLogger, "debug").mockImplementation(() => {});
	vi.spyOn(appLogger.diag, "info").mockImplementation(() => {});
});

afterEach(() => {
	for (const id of openedTabs.splice(0)) terminalsStore.remove(id);
	vi.restoreAllMocks();
});

function mountTab(fields: Parameters<typeof terminalsStore.update>[1]) {
	const id = terminalsStore.add({
		sessionId: "live-session",
		cwd: "/Gits/alpha",
		repoPath: "/Gits/alpha",
		name: "tab",
		fontSize: 13,
		awaitingInput: null,
	});
	openedTabs.push(id);
	terminalsStore.update(id, fields);
	const oldRaf = globalThis.requestAnimationFrame;
	const width = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
	const height = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
	Object.defineProperty(HTMLElement.prototype, "offsetWidth", { configurable: true, get: () => 800 });
	Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 600 });
	globalThis.requestAnimationFrame = (cb) => {
		cb(0);
		return 1;
	};
	try {
		render(() => <Terminal id={id} cwd="/Gits/alpha" alwaysVisible />);
	} finally {
		globalThis.requestAnimationFrame = oldRaf;
		if (width) Object.defineProperty(HTMLElement.prototype, "offsetWidth", width);
		if (height) Object.defineProperty(HTMLElement.prototype, "offsetHeight", height);
	}
	return id;
}

/** `get_shell_state` is the last step of attaching the session listeners. */
async function listenersAttached() {
	await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_shell_state", { sessionId: "live-session" }));
	// Let the remount sync promise settle before asserting on its effect.
	await Promise.resolve();
	await Promise.resolve();
}

const rawShellEvent = (state: string) =>
	ptyOptions.get("live-session")?.onParsed?.({ type: "parsed", event: { type: "shell-state", state } });

describe("shellState source of an agent terminal", () => {
	// Catches: the raw atom on remount overriding the normalized idle snapshot.
	it("keeps the snapshot idle when the remount sync reads a busy atom", async () => {
		const id = mountTab({ agentType: "codex", agentState: "completed", shellState: "idle" });
		await listenersAttached();
		expect(terminalsStore.get(id)?.shellState).toBe("idle");
	});

	// Catches: a raw shell-state busy event overriding the normalized idle snapshot.
	it("keeps the snapshot idle after a raw busy event", async () => {
		const id = mountTab({ agentType: "codex", agentState: "completed", shellState: "idle" });
		await listenersAttached();
		rawShellEvent("busy");
		expect(terminalsStore.get(id)?.shellState).toBe("idle");
		ptyOptions
			.get("live-session")
			?.onStateChange?.({ shell_state: "busy", agent_state: "working", agent_type: "codex" });
		expect(terminalsStore.get(id)?.shellState).toBe("busy");
	});

	// Catches: the gate also silencing a plain shell, whose only state source is the atom.
	it("still follows the raw atom for a terminal that runs no agent", async () => {
		rawShellState.value = "idle";
		rawShellState.foreground = "zsh";
		const id = mountTab({ agentType: null, shellState: "busy" });
		await listenersAttached();
		await waitFor(() => expect(terminalsStore.get(id)?.shellState).toBe("idle"));
		rawShellEvent("busy");
		expect(terminalsStore.get(id)?.shellState).toBe("busy");
	});
});
