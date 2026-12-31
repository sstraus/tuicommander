/**
 * Replays the messages that the Rust host recorded in `fixtures/phone-wire.json`
 * (`src-tauri/src/mcp_http/phone_contract_tests.rs`) through the shared client code.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { createRoot } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { useSessions as UseSessions } from "../mobile/useSessions";
import { lineText, normalizeLogLine } from "../mobile/utils/logLine";
import type { EventStream } from "../transport/clientPlatform";
import type * as Wire from "../types/phone.gen";

const wire: {
	sessions: Wire.SessionInfo[];
	log_window: Wire.LogWindow;
	log_stream: { request: string; frames: Wire.LogStreamFrame[] }[];
	events: { event: string; data: unknown }[];
} = JSON.parse(readFileSync(resolve(__dirname, "fixtures/phone-wire.json"), "utf8"));

const HOST = "http://host.test";
const SESSION = "phone-sample";

class Socket {
	static opened: Socket[] = [];
	onopen: (() => void) | null = null;
	onmessage: ((event: { data: string }) => void) | null = null;
	onclose: ((event: { code: number }) => void) | null = null;
	onerror: unknown = null;
	close = () => {};
	constructor(readonly url: string) {
		Socket.opened.push(this);
	}
	receive(frames: unknown[]) {
		for (const frame of frames) this.onmessage?.({ data: JSON.stringify(frame) });
	}
}

class Events implements EventStream {
	readyState = 1;
	onopen: ((event: never) => void) | null = null;
	onerror: ((event: never) => void) | null = null;
	private listeners = new Map<string, (event: { data: string }) => void>();
	addEventListener(type: string, listener: (event: { data: string }) => void) {
		this.listeners.set(type, listener);
	}
	close() {}
	receive({ event, data }: { event: string; data: unknown }) {
		this.listeners.get(event)?.({ data: JSON.stringify(data) });
	}
}

/** The request of a recorded connection, without the parameters that select compression. */
function request(url: string) {
	const { pathname, searchParams } = new URL(url, HOST);
	return { pathname, format: searchParams.get("format"), offset: searchParams.get("offset") };
}

let events: Events;

beforeEach(async () => {
	vi.useFakeTimers();
	Socket.opened = [];
	// The test setup defines the desktop bridge. A phone has none, so it uses HTTP and WebSocket.
	vi.stubGlobal("__TAURI_SHIM__", true);
	vi.stubGlobal("WebSocket", Socket);
	events = new Events();
	const { setClientPlatform } = await import("../transport/clientPlatform");
	setClientPlatform({
		baseUrl: () => HOST,
		openEvents: () => events,
		storage: { getItem: () => null, setItem: () => {} },
		onStorageChange: () => {},
	});
});

afterEach(async () => {
	const { setClientPlatform } = await import("../transport/clientPlatform");
	const { browserPlatform } = await import("../transport/browserPlatform");
	setClientPlatform(browserPlatform);
	vi.unstubAllGlobals();
	vi.useRealTimers();
});

// Catches: a lost socket that repeats or skips lines, because the cursor of the
// frame or the `offset` of the request changed on one side only (class of #21, #130).
it("resumes a recorded log stream without repeated or missing lines", async () => {
	const { subscribePty } = await import("../transport");
	const [before, after] = wire.log_stream;
	const lines = wire.log_window.lines.map((line) => lineText(normalizeLogLine(line)));
	const states: unknown[] = [];

	const subscribed = subscribePty(SESSION, vi.fn(), vi.fn(), {
		format: "log",
		logOffset: wire.log_window.total_lines,
		onLogLines: (added) => lines.push(...added.map((line) => lineText(normalizeLogLine(line)))),
		onStateChange: (state) => states.push(state.agent_type),
	});
	expect(request(Socket.opened[0].url)).toEqual(request(before.request));
	Socket.opened[0].onopen?.();
	const unsubscribe = await subscribed;
	Socket.opened[0].receive(before.frames);

	Socket.opened[0].onclose?.({ code: 1006 });
	await vi.advanceTimersByTimeAsync(1_000);
	expect(request(Socket.opened[1].url)).toEqual(request(after.request));
	Socket.opened[1].onopen?.();
	Socket.opened[1].receive(after.frames);

	expect(lines).toEqual(["second", "third", "fourth", "fifth"]);
	expect(states).toEqual(["claude"]);
	unsubscribe();
});

// Catches: a session row or a pushed state whose fields moved, so the phone shows
// no session or no open dialog (class of #105).
it("shows the recorded session and the dialog that a recorded event opens", async () => {
	vi.stubGlobal(
		"fetch",
		vi.fn(async () => new Response(JSON.stringify(wire.sessions), { headers: { "content-type": "application/json" } })),
	);
	const { useSessions } = await import("../mobile/useSessions");
	let dispose = () => {};
	const phone = createRoot((release): ReturnType<typeof UseSessions> => {
		dispose = release;
		return useSessions();
	});
	await vi.advanceTimersByTimeAsync(10);

	const shown = () => {
		const [session] = phone.sessions();
		const { state } = session;
		return {
			id: session.session_id,
			agent: state?.agent_type,
			waits: state?.awaiting_input,
			command: state?.choice_prompt?.command,
			options: state?.choice_prompt?.options.map(({ key, label }) => `${key} ${label}`),
		};
	};
	expect(shown()).toEqual({ id: SESSION, agent: "claude", waits: false, command: undefined, options: undefined });

	for (const event of wire.events) if (event.event === "session-state-changed") events.receive(event);
	expect(shown()).toEqual({
		id: SESSION,
		agent: "claude",
		waits: true,
		command: "make check",
		options: ["1 Yes", "2 No"],
	});

	const wakes = vi.fn();
	phone.subscribeChatWake(SESSION, wakes);
	for (const event of wire.events) if (event.event === "chat-view-changed") events.receive(event);
	expect(wakes).toHaveBeenCalledTimes(1);
	dispose();
});
