import { render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const { ptyOptions, ptyExits } = vi.hoisted(() => ({
	ptyExits: new Map<string, () => void>(),
	ptyOptions: new Map<
		string,
		Array<{
			onStateChange?: (state: Record<string, unknown>) => void;
			onParsed?: (frame: { type: string; event: unknown }) => void;
		}>
	>(),
}));

vi.mock("../../hooks/usePty", () => ({
	usePty: () => ({
		createSession: vi.fn().mockResolvedValue("fresh-session"),
		resize: vi.fn().mockResolvedValue(undefined),
		sendCommand: vi.fn().mockResolvedValue(undefined),
		close: vi.fn(),
	}),
}));
vi.mock("../../transport", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../transport")>()),
	rpc: vi.fn().mockResolvedValue(undefined),
	subscribePty: (
		sessionId: string,
		_onData: unknown,
		onExit: () => void,
		options: typeof ptyOptions extends Map<string, Array<infer V>> ? V : never,
	) => {
		const listeners = ptyOptions.get(sessionId) ?? [];
		listeners.push(options);
		ptyExits.set(sessionId, onExit);
		ptyOptions.set(sessionId, listeners);
		return Promise.resolve(() => {
			const index = listeners.indexOf(options);
			if (index >= 0) listeners.splice(index, 1);
		});
	},
}));
// The mounted tab reconnects to a live PTY and asks which process runs in the foreground.
vi.mock("@tauri-apps/api/core", () => ({
	invoke: vi.fn(async (cmd: string) => (cmd === "get_session_foreground_process" ? "claude" : undefined)),
}));
vi.mock("../../utils/agentSession", () => ({
	verifyAndBuildResumeCommand: vi.fn(),
}));
vi.mock("../../stores/agentConfigs", () => ({
	ensureAgentConfigsForRepo: vi.fn().mockResolvedValue({ getEnvFlags: () => ({}) }),
	agentConfigsForRepo: () => ({
		getEnvFlags: () => ({}),
		isAutoRetryEnabled: () => true,
		getIntentTabTitle: () => true,
	}),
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
import { keepDraft } from "../../utils/endedTabDrafts";

let mounted: { unmount: () => void } | undefined;
function openIdleAgentTab() {
	const id = terminalsStore.add({
		sessionId: "live-session",
		cwd: "/Gits/alpha",
		repoPath: "/Gits/alpha",
		name: "agent",
		fontSize: 13,
		awaitingInput: null,
	});
	terminalsStore.update(id, {
		agentType: "claude",
		agentSessionId: "agent-uuid",
		tuicSession: "tab-uuid",
		shellState: "idle",
		agentState: "idle",
	});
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
		mounted = render(() => <Terminal id={id} cwd="/Gits/alpha" alwaysVisible />);
	} finally {
		globalThis.requestAnimationFrame = oldRaf;
		if (width) Object.defineProperty(HTMLElement.prototype, "offsetWidth", width);
		if (height) Object.defineProperty(HTMLElement.prototype, "offsetHeight", height);
	}
	return id;
}

// Like the real transport, broadcast to every active subscription.
const emit = (event: Record<string, unknown>) => {
	for (const options of ptyOptions.get("live-session") ?? []) options.onParsed?.({ type: "parsed", event });
};
const snapshot = (shell: "idle" | "busy", activity: "error" | "busy" | "completed", error?: string) => {
	for (const options of ptyOptions.get("live-session") ?? [])
		options.onStateChange?.({
			agent_type: "claude",
			agent_state: shell === "busy" ? "working" : "completed",
			shell_state: shell,
			activity,
			last_error: error,
		});
};

let id: string;
beforeEach(async () => {
	// The dynamic event import can load the external core.js, bypassing the
	// static core module mock. Supply its actual WebView boundary as well.
	vi.stubGlobal("__TAURI_INTERNALS__", {
		transformCallback: () => 0,
		invoke: async (cmd: string) => {
			if (cmd === "plugin:event|listen") return 1;
			if (cmd === "plugin:event|unlisten") return;
			throw new Error(`Unexpected native event command: ${cmd}`);
		},
	});
	vi.stubGlobal("__TAURI_EVENT_PLUGIN_INTERNALS__", { unregisterListener: () => {} });
	// The scenario deliberately reports a provider failure.
	for (const level of ["info", "debug", "warn", "error"] as const)
		vi.spyOn(appLogger, level).mockImplementation(() => {});
	vi.spyOn(appLogger.diag, "info").mockImplementation(() => {});
	ptyOptions.clear();
	localStorage.clear();
	id = openIdleAgentTab();
	// The eager subscription exists before resize/listener setup completes.
	await waitFor(() => expect(ptyOptions.get("live-session")).toHaveLength(1));
	expect(terminalsStore.get(id)?.sessionId).toBe("live-session");
});

afterEach(() => {
	mounted?.unmount();
	terminalsStore.remove(id);
	vi.restoreAllMocks();
	vi.unstubAllGlobals();
});

// Catches: continue input erases the failure even when the harness never resumes.
it("keeps Error when a submitted continue leaves the harness idle", () => {
	emit({
		type: "api-error",
		pattern_name: "claude-transport-error",
		matched_text: "Connection lost mid-response.",
		error_kind: "server",
	});
	snapshot("idle", "error", "Connection lost mid-response.");
	emit({ type: "user-input", content: "continue", line: -1 });
	emit({ type: "shell-state", state: "busy" });
	emit({ type: "shell-state", state: "idle" });
	expect(terminalsStore.get(id)?.sessionActivity).toBe("error");
	snapshot("idle", "error", "Connection lost mid-response.");
	expect(terminalsStore.get(id)?.sessionActivity).toBe("error");
});

// Catches: after an app restart the store binds the open tab to the new PTY of its agent, but
// the tab stays on the old one, whose late exit then ends the new binding.
it("follows the store to the new session of its agent", async () => {
	terminalsStore.update(id, { shellState: "exited", sessionId: null });
	terminalsStore.setSessionId(id, "next-session");
	await waitFor(() => expect(ptyOptions.get("next-session")).toHaveLength(1));
	expect(ptyOptions.get("live-session")).toHaveLength(0);
	ptyExits.get("live-session")?.();
	expect(terminalsStore.get(id)).toMatchObject({ sessionId: "next-session", agentType: "claude" });
	for (const options of ptyOptions.get("next-session") ?? [])
		options.onStateChange?.({ agent_type: "claude", agent_state: "working", shell_state: "busy", activity: "busy" });
	expect(terminalsStore.get(id)?.shellState).toBe("busy");
	expect(ptyOptions.has("fresh-session")).toBe(false);
});

// Catches: an app restart removes the tab, its agent returns in a new one, and the text that
// was typed in Compose but not sent is lost.
it("hands the unsent Compose text to the new tab of the same agent once", () => {
	terminalsStore.get(id)?.ref?.openComposeWithText("not sent yet");
	keepDraft(id);
	mounted?.unmount();
	terminalsStore.remove(id);
	const reopen = () => {
		const tab = openIdleAgentTab();
		const draft = terminalsStore.get(tab)?.ref?.composeDraft?.();
		mounted?.unmount();
		terminalsStore.remove(tab);
		return draft;
	};
	expect(reopen()).toEqual({ text: "not sent yet", open: true });
	expect(reopen()).toEqual({ text: "", open: false });
});
