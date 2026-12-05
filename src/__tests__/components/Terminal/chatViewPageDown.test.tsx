import { EditorView } from "@codemirror/view";
import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.hoisted(() =>
	vi.fn(async (cmd: string) => {
		if (cmd === "get_session_foreground_process") return "claude";
		if (cmd === "terminal_scroll_info") return [5, 100, 24];
		if (cmd !== "chat_view_snapshot") return undefined;
		return { epoch: 0, nextSeq: 0, reset: true, updates: [], unknownRows: 0, malformedRows: 0 };
	}),
);

vi.mock("../../../hooks/usePty", () => ({
	usePty: () => ({
		createSession: vi.fn().mockResolvedValue("sess-pagedown"),
		resize: vi.fn(),
		close: vi.fn(),
		write: vi.fn().mockResolvedValue(undefined),
		getKittyFlags: vi.fn().mockResolvedValue(0),
	}),
}));
vi.mock("../../../transport", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../../transport")>()),
	rpc: vi.fn(),
	subscribePty: () => Promise.resolve(() => {}),
}));
vi.mock("@tauri-apps/api/core", () => ({
	invoke: vi.fn(async (cmd: string) => (cmd === "get_session_foreground_process" ? "claude" : undefined)),
}));
vi.mock("../../../stores/agentConfigs", () => ({
	ensureAgentConfigsForRepo: vi.fn().mockResolvedValue({ getEnvFlags: () => ({}) }),
	agentConfigsForRepo: () => ({ getEnvFlags: () => ({}) }),
}));
vi.mock("../../../components/Terminal/glyphCache", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../../components/Terminal/glyphCache")>()),
	getSharedMetrics: () => ({ cellWidth: 8, cellHeight: 16 }),
}));
vi.mock("../../../components/Terminal/CanvasTerminal", () => ({
	default: (props: { onRef?: (ref: unknown) => void }) => {
		props.onRef?.({
			focus: () => {},
			refresh: () => {},
			resubscribe: async () => {},
			lostGrid: () => false,
			getSelectionText: () => "",
			searchFind: async () => ({ index: -1, count: 0 }),
			searchNext: () => ({ index: -1, count: 0 }),
			searchPrev: () => ({ index: -1, count: 0 }),
			searchClear: () => {},
			paste: () => {},
			wheel: () => {},
		});
		return <div data-testid="canvas" tabIndex={0} />;
	},
}));
vi.mock("../../../invoke", () => ({
	invoke: invokeMock,
	listen: vi.fn(async () => () => {}),
}));

import { Terminal } from "../../../components/Terminal/Terminal";
import { terminalsStore } from "../../../stores/terminals";

async function mountClaudeTerminal() {
	await import("../../../components/ComposePanel/ComposePanel");
	const id = terminalsStore.add({
		sessionId: "live-session",
		cwd: "/repo",
		repoPath: "/repo",
		name: "claude",
		fontSize: 13,
		awaitingInput: null,
	});
	terminalsStore.update(id, { agentType: "claude", agentSessionId: "uuid" });
	const width = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
	const height = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
	Object.defineProperty(HTMLElement.prototype, "offsetWidth", { configurable: true, get: () => 800 });
	Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 600 });
	const oldRaf = globalThis.requestAnimationFrame;
	globalThis.requestAnimationFrame = (cb) => {
		cb(0);
		return 1;
	};
	try {
		const rendered = render(() => <Terminal id={id} cwd="/repo" alwaysVisible />);
		await rendered.findByTestId("canvas");
		return { id, rendered };
	} finally {
		globalThis.requestAnimationFrame = oldRaf;
		if (width) Object.defineProperty(HTMLElement.prototype, "offsetWidth", width);
		if (height) Object.defineProperty(HTMLElement.prototype, "offsetHeight", height);
	}
}

type Rendered = Awaited<ReturnType<typeof mountClaudeTerminal>>["rendered"];

/** Chat view over a 2000px conversation in a 400px viewport, scrolled up by the user
 *  from the bottom to the top, so the transcript no longer follows new output. */
async function chatTranscript(id: string, rendered: Rendered) {
	terminalsStore.setViewMode(id, "chat");
	const transcript = await rendered.findByLabelText("Chat transcript");
	Object.defineProperty(transcript, "scrollHeight", { configurable: true, get: () => 2000 });
	Object.defineProperty(transcript, "clientHeight", { configurable: true, get: () => 400 });
	transcript.scrollTop = 1600;
	fireEvent.scroll(transcript);
	transcript.scrollTop = 0;
	fireEvent.scroll(transcript);
	return transcript;
}

async function composeEditor(container: HTMLElement) {
	await waitFor(() => expect(container.querySelector(".cm-editor")).not.toBeNull());
	await new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
	const element = container.querySelector<HTMLElement>(".cm-editor");
	const view = element && EditorView.findFromDOM(element);
	if (!view) throw new Error("Compose CodeMirror view is unavailable");
	return view;
}

const gridScrolls = () =>
	invokeMock.mock.calls.filter(([cmd]) => cmd === "terminal_scroll" || cmd === "terminal_scroll_info");

const pageDown = (init: KeyboardEventInit = {}) =>
	new KeyboardEvent("keydown", { key: "PageDown", bubbles: true, cancelable: true, ...init });

/** Story 3178-0325: in Chat, PageDown jumps to the end of the conversation. */
describe("PageDown in the terminal Chat view", () => {
	beforeEach(() => {
		invokeMock.mockClear();
		for (const id of terminalsStore.getIds()) terminalsStore.remove(id);
	});
	afterEach(async () => {
		cleanup();
		// Real CodeMirror leaves a measurement frame and a 10ms blur timer on destroy.
		await new Promise<void>((resolve) => setImmediate(resolve));
		await new Promise<void>((resolve) => setTimeout(resolve, 20));
	});

	// Catches: PageDown on the focused transcript scrolling one page (native) instead of to the end.
	it("jumps to the bottom from the focused transcript", async () => {
		const { id, rendered } = await mountClaudeTerminal();
		const transcript = await chatTranscript(id, rendered);
		transcript.focus();
		const event = pageDown();
		transcript.dispatchEvent(event);
		expect(transcript.scrollTop).toBe(2000);
		expect(event.defaultPrevented).toBe(true);
		expect(gridScrolls()).toEqual([]);
	});

	// Catches: the Compose editor (focused by default in Chat) eating PageDown as a caret move.
	it("jumps to the bottom from Compose and leaves the draft caret alone", async () => {
		const { id, rendered } = await mountClaudeTerminal();
		const transcript = await chatTranscript(id, rendered);
		const cm = await composeEditor(rendered.container);
		cm.dispatch({ changes: { from: 0, insert: "one\ntwo\nthree" }, selection: { anchor: 0 } });
		cm.contentDOM.focus();
		cm.contentDOM.dispatchEvent(pageDown());
		expect(transcript.scrollTop).toBe(2000);
		expect(cm.state.selection.main.head).toBe(0);
		expect(cm.state.doc.toString()).toBe("one\ntwo\nthree");
	});

	// Catches: the jump scrolling the view but not resuming follow, so new output leaves it behind.
	it("resumes following new output like the jump control", async () => {
		const { id, rendered } = await mountClaudeTerminal();
		const transcript = await chatTranscript(id, rendered);
		transcript.dispatchEvent(pageDown());
		Object.defineProperty(transcript, "scrollHeight", { configurable: true, get: () => 2600 });
		terminalsStore.update(id, { shellState: "busy" });
		await waitFor(() => expect(transcript.scrollTop).toBe(2600));
	});

	// Catches: the chat binding swallowing Shift+PageDown, the app's page-scroll shortcut.
	it("leaves modified PageDown to the shortcut layer", async () => {
		const { id, rendered } = await mountClaudeTerminal();
		const transcript = await chatTranscript(id, rendered);
		const event = pageDown({ shiftKey: true });
		transcript.dispatchEvent(event);
		expect(transcript.scrollTop).toBe(0);
		expect(event.defaultPrevented).toBe(false);
	});

	// Catches: the chat binding leaking into the CLI view, where PageDown belongs to the agent's TUI.
	it("does not touch PageDown in the CLI view", async () => {
		const { rendered } = await mountClaudeTerminal();
		const event = pageDown();
		rendered.getByTestId("canvas").dispatchEvent(event);
		expect(event.defaultPrevented).toBe(false);
		expect(gridScrolls()).toEqual([]);
	});

	// Catches: Cmd+End (scroll-to-bottom) in Chat scrolling the hidden grid instead of the conversation.
	it("routes the scroll-to-bottom action to the transcript in Chat", async () => {
		const { id, rendered } = await mountClaudeTerminal();
		const transcript = await chatTranscript(id, rendered);
		terminalsStore.get(id)?.ref?.scrollToBottom();
		expect(transcript.scrollTop).toBe(2000);
		expect(gridScrolls()).toEqual([]);
	});
});
