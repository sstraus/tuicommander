import { EditorView } from "@codemirror/view";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { registerTauriCommand } from "../../__tests__/mocks/tauri";
import { ComposeControl } from "../../components/shared/ComposeControl";
import { toastsStore } from "../../stores/toasts";
import { HttpRpcError } from "../../transport";
import { CommandInput } from "../components/CommandInput";

let dispose: (() => void) | undefined;
const shellParts: string[][] = [];
beforeEach(() => {
	vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
	shellParts.length = 0;
	registerTauriCommand("write_pty_parts", (args) => {
		shellParts.push(args?.parts as string[]);
	});
});
afterEach(async () => {
	dispose?.();
	document.body.replaceChildren();
	await vi.runOnlyPendingTimersAsync();
	vi.useRealTimers();
});
function editor(host: HTMLElement) {
	return EditorView.findFromDOM(host.querySelector(".cm-editor")!)!;
}
function enter(view: EditorView) {
	view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
}
function send(host: HTMLElement) {
	(host.querySelector('button[aria-label="Send"]') as HTMLButtonElement).click();
}

// Catches accidental Enter submission in either phone terminal view.
it("phone terminal inserts Enter at the cursor and Send delivers the whole draft once", async () => {
	const deliveries: unknown[] = [];
	registerTauriCommand("submit_agent_reply", (args) => {
		if (args?.composerAction === "snapshot")
			return { accepted: true, composer: { revision: 0, known: true, text: "" } };
		deliveries.push({ text: args?.input, action: args?.composerAction });
		return { accepted: true, typed: true };
	});
	const host = document.createElement("div");
	document.body.append(host);
	dispose = render(
		() =>
			createComponent(CommandInput, {
				sessionId: "enter-agent",
				agentType: "claude",
				stateKnown: true,
			}),
		host,
	);
	await vi.advanceTimersByTimeAsync(0);
	const view = editor(host);
	view.dispatch({ changes: { from: 0, insert: "firstsecond" }, selection: { anchor: 5 } });
	enter(view);
	await vi.advanceTimersByTimeAsync(0);
	expect({ draft: view.state.doc.toString(), deliveries }).toEqual({ draft: "first\nsecond", deliveries: [] });
	send(host);
	send(host);
	await vi.advanceTimersByTimeAsync(100);
	expect(deliveries).toEqual([{ text: "first\nsecond", action: "queue" }]);
	expect(view.state.doc.toString()).toBe("");
});

// Catches raw LF reaching readline before the person presses Send.
it.each(["Enter", "paste"])(
	"keeps shell %s newlines local and sends the multiline payload once on Send",
	async (input) => {
		const writes: string[] = [];
		registerTauriCommand("write_pty", (args) => {
			writes.push(args?.data as string);
		});
		registerTauriCommand("get_session_shell_family", () => "posix");
		registerTauriCommand("has_foreground_process", () => null);
		const host = document.createElement("div");
		document.body.append(host);
		dispose = render(
			() => createComponent(CommandInput, { sessionId: "enter-shell", agentType: null, stateKnown: true }),
			host,
		);
		await vi.advanceTimersByTimeAsync(0);
		const view = editor(host);
		view.dispatch({ changes: { from: 0, insert: "first" }, selection: { anchor: 5 } });
		await vi.advanceTimersByTimeAsync(0);
		if (input === "Enter") enter(view);
		view.dispatch({ changes: { from: view.state.doc.length, insert: input === "Enter" ? "second" : "\nsecond" } });
		await vi.advanceTimersByTimeAsync(0);
		expect({ draft: view.state.doc.toString(), executionKeys: writes.filter((text) => /[\r\n]/.test(text)) }).toEqual({
			draft: "first\nsecond",
			executionKeys: [],
		});
		writes.length = 0;
		send(host);
		send(host);
		await vi.advanceTimersByTimeAsync(2000);
		expect(writes).toEqual([]);
		expect(shellParts).toEqual([["\x1b[200~first\nsecond\x1b[201~", "\r"]]);
		expect(view.state.doc.toString()).toBe("");
	},
);

// Catches a global Enter change accidentally changing desktop submission.
it.each([false, true])("shared chat mobile=%s keeps the correct Enter behavior", async (mobile) => {
	const delivered: string[] = [];
	const host = document.createElement("div");
	document.body.append(host);
	dispose = render(
		() =>
			createComponent(ComposeControl, {
				mobile,
				label: "Chat",
				placeholder: "Chat",
				port: {
					send: (text) => {
						delivered.push(text);
					},
				},
			}),
		host,
	);
	await vi.advanceTimersByTimeAsync(0);
	const view = editor(host);
	view.dispatch({ changes: { from: 0, insert: "chat" }, selection: { anchor: 4 } });
	enter(view);
	await vi.advanceTimersByTimeAsync(0);
	expect({ delivered, draft: view.state.doc.toString() }).toEqual(
		mobile ? { delivered: [], draft: "chat\n" } : { delivered: ["chat"], draft: "" },
	);
});

// Catches mobile Enter bypassing the advertised slash completion menu.
it("phone Enter still selects a slash completion without sending", async () => {
	const delivered: string[] = [];
	const host = document.createElement("div");
	document.body.append(host);
	dispose = render(
		() =>
			createComponent(ComposeControl, {
				mobile: true,
				label: "Chat",
				placeholder: "Chat",
				port: {
					send: (text) => {
						delivered.push(text);
					},
					commands: () => [{ name: "compact", description: "Compact" }],
				},
			}),
		host,
	);
	await vi.advanceTimersByTimeAsync(0);
	const view = editor(host);
	view.dispatch({ changes: { from: 0, insert: "/com" } });
	enter(view);
	await vi.advanceTimersByTimeAsync(0);
	expect({ delivered, draft: view.state.doc.toString() }).toEqual({ delivered: [], draft: "/compact " });
});

function shell(sessionId: string, onRegisterSubmit?: (fn: (intent?: "ctrl") => boolean) => void) {
	const host = document.createElement("div");
	document.body.append(host);
	dispose = render(
		() => createComponent(CommandInput, { sessionId, agentType: null, stateKnown: true, onRegisterSubmit }),
		host,
	);
	return host;
}
// Catches a trimmed newline causing Send to execute the old mirrored line or nothing.
it.each(["\nls", "ls -la\n"])("reconciles shell outer newlines before Send: %j", async (text) => {
	const writes: string[] = [];
	registerTauriCommand("write_pty", (args) => {
		writes.push(args?.data as string);
	});
	const host = shell("outer-newline");
	await vi.advanceTimersByTimeAsync(0);
	const view = editor(host);
	view.dispatch({ changes: { from: 0, insert: text } });
	await vi.advanceTimersByTimeAsync(0);
	expect(writes).toEqual([]);
	send(host);
	await vi.advanceTimersByTimeAsync(2000);
	expect(writes).toEqual([]);
	expect(shellParts).toEqual([[text.trim(), "\r"]]);
});
// Catches a failed Enter resetting the acknowledged baseline and duplicating the next Send.
it.each(["ls"])("retains the native baseline after refused Enter: %j", async (text) => {
	const writes: string[] = [];
	let refused = true;
	registerTauriCommand("write_pty", (args) => {
		const data = args?.data as string;
		writes.push(data);
		if (data === "\r" && refused) throw new HttpRpcError("write_pty", 409, "expected refusal");
	});
	const host = shell("failed-enter");
	await vi.advanceTimersByTimeAsync(0);
	const view = editor(host);
	view.dispatch({ changes: { from: 0, insert: text } });
	await vi.advanceTimersByTimeAsync(0);
	send(host);
	await vi.advanceTimersByTimeAsync(2000);
	expect(view.state.doc.toString()).toBe(text);
	expect(toastsStore.toasts.map((t) => t.title)).toContain("Send failed");
	writes.length = 0;
	refused = false;
	send(host);
	await vi.advanceTimersByTimeAsync(2000);
	expect(writes).toEqual(
		text.includes("\n") ? ["\x7f".repeat(text.length), "\x1b[200~first\nsecond\x1b[201~", "\r"] : ["\r"],
	);
	expect(view.state.doc.toString()).toBe("");
});
// Catches a lost paste acknowledgement causing a second non-idempotent paste automatically.
it("does not retry the multiline shell request after an uncertain acknowledgement", async () => {
	const writes: string[] = [];
	registerTauriCommand("write_pty", (args) => {
		writes.push(args?.data as string);
	});
	registerTauriCommand("write_pty_parts", (args) => {
		shellParts.push(args?.parts as string[]);
		throw new Error("expected lost acknowledgement");
	});
	const host = shell("uncertain-paste");
	await vi.advanceTimersByTimeAsync(0);
	const view = editor(host);
	view.dispatch({ changes: { from: 0, insert: "first\nsecond" } });
	await vi.advanceTimersByTimeAsync(0);
	send(host);
	await vi.advanceTimersByTimeAsync(4000);
	expect({ writes, parts: shellParts, draft: view.state.doc.toString() }).toEqual({
		writes: [],
		parts: [["\x1b[200~first\nsecond\x1b[201~", "\r"]],
		draft: "first\nsecond",
	});
	expect(toastsStore.toasts.map((t) => t.title)).toContain("Send failed");
});
// Catches raw keybar Enter executing a partially mirrored shell draft.
it("keybar Enter and Ctrl+Enter edit a shell draft without executing it", async () => {
	const writes: string[] = [];
	let submit: ((intent?: "ctrl") => boolean) | undefined;
	registerTauriCommand("write_pty", (args) => {
		writes.push(args?.data as string);
	});
	const host = shell("keybar-newline", (fn) => {
		submit = fn;
	});
	await vi.advanceTimersByTimeAsync(0);
	const view = editor(host);
	view.dispatch({ changes: { from: 0, insert: "first" }, selection: { anchor: 5 } });
	await vi.advanceTimersByTimeAsync(0);
	expect(submit?.()).toBe(true);
	expect(submit?.("ctrl")).toBe(true);
	await vi.advanceTimersByTimeAsync(0);
	expect({ writes, draft: view.state.doc.toString() }).toEqual({
		writes: ["first", "\x7f".repeat(5)],
		draft: "first\n\n",
	});
});
// Catches a local restored multiline draft being mistaken for native shell text.
it("reopens a multiline shell draft and reconciles a single-line edit", async () => {
	const writes: string[] = [];
	registerTauriCommand("write_pty", (args) => {
		writes.push(args?.data as string);
	});
	let host = shell("restored-multiline");
	await vi.advanceTimersByTimeAsync(0);
	let view = editor(host);
	view.dispatch({ changes: { from: 0, insert: "first" }, selection: { anchor: 5 } });
	await vi.advanceTimersByTimeAsync(0);
	enter(view);
	view.dispatch({ changes: { from: 6, insert: "second" } });
	await vi.advanceTimersByTimeAsync(0);
	expect(writes).toEqual(["first", "\x7f".repeat(5)]);
	dispose?.();
	host.remove();
	writes.length = 0;
	host = shell("restored-multiline");
	await vi.advanceTimersByTimeAsync(0);
	view = editor(host);
	expect(view.state.doc.toString()).toBe("first\nsecond");
	view.dispatch({ changes: { from: 5, to: view.state.doc.length, insert: "" } });
	await vi.advanceTimersByTimeAsync(0);
	send(host);
	await vi.advanceTimersByTimeAsync(2000);
	expect(writes).toEqual(["first", "\r"]);
});

// Catches navigation dropping a queued native clear and leaving the first line executable.
it("finishes a queued shell clear after the composer is unmounted", async () => {
	const writes: string[] = [];
	let release!: () => void;
	const pending = new Promise<void>((resolve) => {
		release = resolve;
	});
	registerTauriCommand("write_pty", async (args) => {
		const data = args?.data as string;
		writes.push(data);
		if (data === "first") await pending;
	});
	const host = shell("slow-clear");
	await vi.advanceTimersByTimeAsync(0);
	const view = editor(host);
	view.dispatch({ changes: { from: 0, insert: "first" }, selection: { anchor: 5 } });
	enter(view);
	dispose?.();
	host.remove();
	release();
	await vi.advanceTimersByTimeAsync(0);
	expect(writes).toEqual(["first", "\x7f".repeat(5)]);
});
