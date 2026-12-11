import { render, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
	release: undefined as undefined | ((unsubscribe: () => void) => void),
	subscribed: vi.fn(),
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
	subscribePty: (...args: unknown[]) => {
		h.subscribed(...args);
		return new Promise<() => void>((resolve) => {
			h.release = resolve;
		});
	},
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => undefined) }));
vi.mock("../../stores/agentConfigs", () => ({
	ensureAgentConfigsForRepo: vi.fn().mockResolvedValue({ getEnvFlags: () => ({}) }),
	agentConfigsForRepo: () => ({ getEnvFlags: () => ({}) }),
}));
vi.mock("../../components/Terminal/CanvasTerminal", () => ({ default: () => <div data-testid="canvas" /> }));

import { Terminal } from "../../components/Terminal/Terminal";
import { terminalsStore } from "../../stores/terminals";

afterEach(() => vi.restoreAllMocks());

describe("Terminal PTY subscription lifetime", () => {
	// Catches: a terminal closed while subscribePty is pending keeping its WebSocket / listeners forever.
	it("releases a subscription that resolves after the terminal was disposed", async () => {
		const id = terminalsStore.add({
			sessionId: "dispose-session",
			cwd: "/Gits/alpha",
			name: "t",
			fontSize: 13,
			awaitingInput: null,
		});
		const view = render(() => <Terminal id={id} cwd="/Gits/alpha" alwaysVisible />);
		await waitFor(() => expect(h.subscribed).toHaveBeenCalled());
		view.unmount();
		const unsubscribe = vi.fn();
		h.release?.(unsubscribe);
		await waitFor(() => expect(unsubscribe).toHaveBeenCalledTimes(1));
		terminalsStore.remove(id);
	});
});
