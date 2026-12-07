import { render, waitFor } from "@solidjs/testing-library";
import { Show } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const { createSession, resize, close } = vi.hoisted(() => ({
	createSession: vi.fn().mockResolvedValue("duplicate-session"),
	resize: vi.fn().mockResolvedValue(undefined),
	close: vi.fn(),
}));

vi.mock("../../hooks/usePty", () => ({
	usePty: () => ({ createSession, resize, close }),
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
	default: (props: { sessionId: string }) => <div data-terminal-container data-session-id={props.sessionId} />,
}));

import { Terminal } from "../../components/Terminal/Terminal";
import { paneLayoutStore } from "../../stores/paneLayout";
import { terminalsStore } from "../../stores/terminals";

const restore: Array<() => void> = [];
afterEach(() => {
	for (const undo of restore.reverse()) undo();
	restore.length = 0;
	paneLayoutStore.reset();
	paneLayoutStore._testCancelPendingSave();
});

// Catches: the flat view captures null before its split-pane view creates the PTY,
// then removing the split spawns a second session instead of showing the original.
it("removing a split tab reuses the PTY created after its flat view mounted", async () => {
	const width = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
	const height = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
	Object.defineProperty(HTMLElement.prototype, "offsetWidth", { configurable: true, get: () => 800 });
	Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 600 });
	const oldRaf = globalThis.requestAnimationFrame;
	globalThis.requestAnimationFrame = (cb) => {
		cb(0);
		return 1;
	};
	restore.push(() => {
		if (width) Object.defineProperty(HTMLElement.prototype, "offsetWidth", width);
		if (height) Object.defineProperty(HTMLElement.prototype, "offsetHeight", height);
		globalThis.requestAnimationFrame = oldRaf;
	});

	const id = terminalsStore.add({ sessionId: null, cwd: null, name: "shell", fontSize: 13, awaitingInput: null });
	restore.push(() => terminalsStore.remove(id));
	terminalsStore.setActive(id);
	const first = paneLayoutStore.createGroup();
	paneLayoutStore.addTab(first, { id, type: "terminal" });
	const second = paneLayoutStore.split(first, "vertical")!;
	paneLayoutStore.split(second, "horizontal");

	// TerminalArea retains this flat view even while the split owns the tab.
	const flat = render(() => <Terminal id={id} />);
	restore.push(flat.unmount);
	expect(createSession).not.toHaveBeenCalled();

	createSession.mockResolvedValueOnce("original-session");
	const pane = render(() => (
		<Show when={paneLayoutStore.getGroupForTab(id)}>
			<Terminal id={id} paneHosted />
		</Show>
	));
	restore.push(pane.unmount);
	await waitFor(() =>
		expect(pane.container.querySelector("[data-session-id]")?.getAttribute("data-session-id")).toBe("original-session"),
	);
	expect(terminalsStore.get(id)?.sessionId).toBe("original-session");

	// Both context menus call this same split/tab boundary.
	paneLayoutStore.removeTabFromSplit(id);
	await waitFor(() =>
		expect(flat.container.querySelector("[data-session-id]")?.getAttribute("data-session-id")).toBe("original-session"),
	);
	expect(terminalsStore.get(id)?.sessionId).toBe("original-session");
	expect(createSession).toHaveBeenCalledTimes(1);
	expect(resize).toHaveBeenCalledWith("original-session", expect.any(Number), expect.any(Number));
	expect(close).not.toHaveBeenCalled();
	expect(paneLayoutStore.isSplit()).toBe(true);
	expect(paneLayoutStore.getGroupForTab(id)).toBeNull();
});
