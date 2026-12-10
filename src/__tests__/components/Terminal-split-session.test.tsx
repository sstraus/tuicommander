import { render, screen, waitFor } from "@solidjs/testing-library";
import { listen } from "@tauri-apps/api/event";
import { Show } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const { createSession, resize, close, listActiveSessions } = vi.hoisted(() => ({
	createSession: vi.fn().mockResolvedValue("duplicate-session"),
	resize: vi.fn().mockResolvedValue(undefined),
	close: vi.fn(),
	listActiveSessions: vi.fn(),
}));

vi.mock("../../hooks/usePty", () => ({
	usePty: () => ({ createSession, resize, close, listActiveSessions }),
}));
vi.mock("../../stores/agentConfigs", () => ({
	ensureAgentConfigsForRepo: vi.fn().mockResolvedValue({ getEnvFlags: () => ({}) }),
	agentConfigsForRepo: () => ({ getEnvFlags: () => ({}) }),
}));
vi.mock("../../components/Terminal/glyphCache", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../components/Terminal/glyphCache")>()),
	getSharedMetrics: () => ({ cellWidth: 8, cellHeight: 16 }),
}));
const { realCanvas } = vi.hoisted(() => ({ realCanvas: { enabled: false } }));
vi.mock("../../components/Terminal/CanvasTerminal", async (original) => {
	const { default: Canvas } = await original<typeof import("../../components/Terminal/CanvasTerminal")>();
	return {
		default: (props: Parameters<typeof Canvas>[0]) =>
			realCanvas.enabled ? <Canvas {...props} /> : <div data-terminal-container data-session-id={props.sessionId} />,
	};
});

import { Terminal } from "../../components/Terminal/Terminal";
import { pluginRegistry } from "../../plugins/pluginRegistry";
import { activityStore } from "../../stores/activityStore";
import { paneLayoutStore } from "../../stores/paneLayout";
import { terminalsStore } from "../../stores/terminals";
import { toastsStore } from "../../stores/toasts";
import { installCanvasTerminalFixture } from "../helpers/canvasTerminalFixture";
import { registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

const restore: Array<() => void> = [];
afterEach(() => {
	for (const undo of restore.reverse()) undo();
	restore.length = 0;
	vi.mocked(listen)
		.mockReset()
		.mockResolvedValue(() => {});
	realCanvas.enabled = false;
	vi.restoreAllMocks();
	vi.unstubAllGlobals();
	createSession.mockClear();
	resize.mockClear();
	listActiveSessions.mockReset();
	paneLayoutStore.reset();
	paneLayoutStore._testCancelPendingSave();
});

function sizeTerminal() {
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
}

// Catches: the flat view captures null before its split-pane view creates the PTY,
// then removing the split spawns a second session instead of showing the original.
it("removing a split tab reuses the PTY created after its flat view mounted", async () => {
	sizeTerminal();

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

// Catches: split mounts deliver side effects twice, or replace a live PTY after a transient failure.
it.each(["resize", "clipboard listener"] as const)(
	"delivers split PTY events once and keeps the original session after one failed %s",
	async (failure) => {
		sizeTerminal();
		const sid = "already-running";
		let clipboardAttempts = 0;
		const events = desktopEvents((name) => {
			if (name === `pty-clipboard-store-${sid}` && ++clipboardAttempts === 2 && failure === "clipboard listener") {
				throw new Error("split clipboard listener attach failed");
			}
		});
		const dispatch = vi.spyOn(pluginRegistry, "dispatchStructuredEvent");
		const toast = vi.spyOn(toastsStore, "add");
		restore.push(() => {
			for (const result of toast.mock.results) if (result.type === "return") toastsStore.remove(result.value);
			activityStore._testCancelPendingSave();
		});
		const id = terminalsStore.add({ sessionId: sid, cwd: null, name: "shell", fontSize: 13, awaitingInput: null });
		restore.push(() => terminalsStore.remove(id));
		const flat = render(() => <Terminal id={id} />);
		restore.push(flat.unmount);
		await waitFor(() => expect(events.get(`pty-clipboard-store-${sid}`)?.size).toBe(1));
		const first = paneLayoutStore.createGroup();
		paneLayoutStore.addTab(first, { id, type: "terminal" });
		paneLayoutStore.split(first, "vertical");
		if (failure === "resize") resize.mockRejectedValueOnce(new Error("resize transiently failed"));
		listActiveSessions.mockResolvedValue([{ session_id: sid }]);
		const pane = render(() => <Terminal id={id} paneHosted />);
		restore.push(pane.unmount);
		if (failure === "resize") await waitFor(() => expect(listActiveSessions).toHaveBeenCalled());
		await waitFor(() => expect(events.get(`pty-clipboard-store-${sid}`)?.size).toBe(2));
		if (failure === "clipboard listener") expect(clipboardAttempts).toBe(3);
		expect(resize).toHaveBeenCalledWith(sid, expect.any(Number), expect.any(Number));
		for (const emit of events.get(`pty-parsed-${sid}`) ?? []) emit({ type: "agent-block", action: "start", line: 42 });
		for (const emit of events.get(`pty-clipboard-store-${sid}`) ?? []) emit("clipboard text");
		expect(dispatch).toHaveBeenCalledTimes(1);
		expect(toast.mock.calls.filter(([title]) => title === "Clipboard updated")).toHaveLength(1);
		expect(terminalsStore.get(id)?.activeBlock?.promptLine).toBe(42);
		for (const emit of events.get(`pty-parsed-${sid}`) ?? []) emit({ type: "agent-block", action: "end", line: 43 });
		await waitFor(() => expect(terminalsStore.get(id)?.commandBlocks).toHaveLength(1));
		expect(terminalsStore.get(id)?.sessionId).toBe(sid);
		expect(createSession).not.toHaveBeenCalled();
	},
);

// Register the real desktop subscriptions against a controllable Tauri event boundary.
function desktopEvents(beforeListen?: (name: string) => void) {
	const events = new Map<string, Set<(payload: unknown) => void>>();
	vi.mocked(listen).mockImplementation(async (name, handler) => {
		beforeListen?.(name);
		const event = (payload: unknown) => handler({ event: name, id: 0, payload: payload as never });
		const handlers = events.get(name) ?? new Set<(payload: unknown) => void>();
		events.set(name, handlers);
		handlers.add(event);
		return () => {
			handlers.delete(event);
		};
	});
	restore.push(() => {
		vi.mocked(listen)
			.mockReset()
			.mockResolvedValue(() => {});
	});
	return events;
}

function existingTerminal(sessionId: string) {
	const id = terminalsStore.add({ sessionId, cwd: null, name: "agent", fontSize: 13, awaitingInput: null });
	terminalsStore.update(id, { agentType: "claude" });
	terminalsStore.setActive(id);
	restore.push(() => terminalsStore.remove(id));
	return id;
}

// Catches a hidden flat view keeping a dead PTY binding after its split pane handles EOF.
it("shows a session-ended notice after an agent exits in a split and the tab returns to the flat view", async () => {
	const sid = "exiting-agent";
	const events = desktopEvents();
	const id = existingTerminal(sid);
	const flat = render(() => <Terminal id={id} />);
	restore.push(flat.unmount);
	await waitFor(() => expect(events.get(`pty-clipboard-store-${sid}`)?.size).toBe(1));
	expect(flat.container.querySelector(`[data-session-id="${sid}"]`)).not.toBeNull();
	const first = paneLayoutStore.createGroup();
	paneLayoutStore.addTab(first, { id, type: "terminal" });
	paneLayoutStore.split(first, "vertical");
	const pane = render(() => (
		<Show when={paneLayoutStore.getGroupForTab(id)}>
			<Terminal id={id} paneHosted />
		</Show>
	));
	restore.push(pane.unmount);
	await waitFor(() => expect(events.get(`pty-clipboard-store-${sid}`)?.size).toBe(2));
	expect(screen.queryByTestId("terminal-exited-notice")).toBeNull();
	// Deliver to the owner first so the flat view receives EOF after shared state is cleared.
	for (const handler of [...(events.get(`pty-exit-${sid}`) ?? [])].reverse()) handler(null);
	paneLayoutStore.removeTabFromSplit(id);
	expect(await screen.findByTestId("terminal-exited-notice")).toHaveTextContent("Session ended");
	expect(flat.container.querySelector("[data-session-id]")).toBeNull();
	expect(createSession).not.toHaveBeenCalled();
});

// Catches Terminal registering a second native OSC consumer alongside CanvasTerminal.
it("creates one command block for each of two prompt deliveries", async () => {
	realCanvas.enabled = true;
	installCanvasTerminalFixture({ cellWidth: 8, box: { width: 800, height: 600 } });
	registerTauriCommand("subscribe_terminal_grid", () => 1);
	registerVoidTauriCommands("unsubscribe_terminal_grid", "request_terminal_frame", "set_terminal_visible");
	const sid = "osc-command-blocks";
	const events = desktopEvents();
	const id = existingTerminal(sid);
	const view = render(() => <Terminal id={id} />);
	restore.push(view.unmount);
	await waitFor(() => {
		expect(events.get(`pty-exit-${sid}`)?.size).toBe(1);
		expect(events.get(`pty-osc133-${sid}`)?.size).toBe(1);
	});
	await waitFor(() => expect(events.get(`pty-clipboard-store-${sid}`)?.size).toBe(1));
	for (const line of [10, 20]) {
		for (const [marker, offset] of [
			["A", 0],
			["B", 1],
			["D", 2],
		] as const) {
			for (const handler of events.get(`pty-osc133-${sid}`) ?? []) {
				handler({ marker, line: line + offset, exit_code: 0 });
			}
		}
	}
	await waitFor(() =>
		expect(terminalsStore.get(id)?.commandBlocks.map(({ promptLine, endLine }) => [promptLine, endLine])).toEqual([
			[10, 12],
			[20, 22],
		]),
	);
});

// Catches a disposed canvas resuming after the font await and attaching listeners again.
it("does not subscribe to grid frames after unmounting during font load", async () => {
	realCanvas.enabled = true;
	let finishLoading!: (fonts: unknown[]) => void;
	const fonts = new Promise<unknown[]>((resolve) => {
		finishLoading = resolve;
	});
	const loadFont = vi.fn(() => fonts);
	installCanvasTerminalFixture({ loadFont, cellWidth: 8 });
	const gridSubscribe = vi.fn(() => 1);
	registerTauriCommand("subscribe_terminal_grid", gridSubscribe);
	const sid = "font-load-unmount";
	const events = desktopEvents();
	const id = existingTerminal(sid);
	const view = render(() => <Terminal id={id} />);
	await waitFor(() => expect(loadFont).toHaveBeenCalled());
	expect(events.get(`pty-osc133-${sid}`)?.size).toBe(1);
	const addDocumentListener = vi.spyOn(document, "addEventListener");
	view.unmount();
	addDocumentListener.mockClear();
	finishLoading([]);
	// Cross the font promise continuation and any subsequent subscription microtasks.
	await new Promise<void>((resolve) => setTimeout(resolve, 0));
	expect(events.get(`pty-osc133-${sid}`)?.size).toBe(0);
	expect(addDocumentListener).not.toHaveBeenCalled();
	expect(gridSubscribe).not.toHaveBeenCalled();
});
