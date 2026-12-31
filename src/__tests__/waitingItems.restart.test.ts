import { afterEach, beforeEach, expect, it, vi } from "vitest";

// Observable result: the bot status that an open browser page holds after an app restart.

type Listener = (event: MessageEvent) => void;
class Source {
	static readonly CLOSED = 2;
	static all: Source[] = [];
	readyState = 0;
	onopen: (() => void) | null = null;
	onerror: (() => void) | null = null;
	private readonly listeners = new Map<string, Listener[]>();
	constructor(readonly url: string) {
		Source.all.push(this);
	}
	addEventListener(type: string, listener: Listener) {
		this.listeners.set(type, [...(this.listeners.get(type) ?? []), listener]);
	}
	close() {
		this.readyState = 2;
	}
	accept() {
		this.readyState = 1;
		this.onopen?.();
	}
	fail(readyState: 0 | 2) {
		this.readyState = readyState;
		this.onerror?.();
	}
	emit(type: string) {
		for (const listener of this.listeners.get(type) ?? []) listener(new MessageEvent(type, { data: "{}" }));
	}
}

let answer: () => Promise<Response>;
const bots = (status: string) => () =>
	Promise.resolve(
		Response.json({
			bots: [{ id: "a", name: "Archie", shortcutIndex: 2, status, detail: null, needsYou: 0, children: [] }],
			items: [],
			health: [],
			warnings: [],
			fabbrica: { state: "absent", console: null },
		}),
	);

beforeEach(() => {
	vi.resetModules();
	vi.useFakeTimers();
	Source.all = [];
	vi.stubGlobal("__TAURI_SHIM__", true);
	vi.stubGlobal("EventSource", Source);
	vi.stubGlobal(
		"fetch",
		vi.fn((url: string) =>
			String(url).endsWith("/agents/attention") ? answer() : Promise.resolve(new Response(null, { status: 204 })),
		),
	);
});
afterEach(() => {
	vi.useRealTimers();
	vi.unstubAllGlobals();
});

for (const [name, readyState, down] of [
	["a refused connection", 0, () => Promise.reject(new TypeError("Failed to fetch"))],
	["a proxy that answers 502", 2, () => Promise.resolve(new Response("down", { status: 502 }))],
] as const) {
	// Catches: an open page that reads the bots once after a restart and then ignores every change.
	it(`follows the bot state after a restart with ${name}`, async () => {
		const { waitingItemsStore } = await import("../stores/waitingItems");
		const status = () => waitingItemsStore.snapshot()?.bots?.[0]?.status;
		answer = bots("idle");
		const release = waitingItemsStore.retain({ health: true });
		await vi.advanceTimersByTimeAsync(10);
		Source.all[0].accept();
		await vi.advanceTimersByTimeAsync(1000);
		expect(status()).toBe("idle");

		answer = down;
		Source.all[0].emit("boss-attention-changed");
		Source.all[0].fail(readyState);
		await vi.advanceTimersByTimeAsync(12_000);
		expect(status()).toBeUndefined();

		answer = bots("error");
		Source.all.at(-1)?.accept();
		await vi.advanceTimersByTimeAsync(1000);
		expect(status()).toBe("error");

		answer = bots("idle");
		Source.all.at(-1)?.emit("boss-attention-changed");
		await vi.advanceTimersByTimeAsync(1000);
		expect(status()).toBe("idle");
		release();
	});
}
