import { render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { VisibleIntersectionObserver } from "../helpers/visibleIntersectionObserver";

const { invoke, sink } = vi.hoisted(() => ({
	invoke: vi.fn(),
	sink: { current: null as ((data: ArrayBuffer) => void) | null },
}));
vi.mock("../../components/Terminal/canvasTerminalTransport", async (original) => ({
	...(await original<typeof import("../../components/Terminal/canvasTerminalTransport")>()),
	createTransport: () => ({
		onEvent: vi.fn().mockResolvedValue(undefined),
		subscribe: async (callback: (data: ArrayBuffer) => void) => {
			sink.current = callback;
		},
		resubscribe: vi.fn(),
		unsubscribe: vi.fn(),
		ackFrame: vi.fn(),
		invoke,
	}),
}));

import CanvasTerminal from "../../components/Terminal/CanvasTerminal";
import { ROW_CACHE_CHUNK } from "../../components/Terminal/canvasTerminalScroll";
import { appLogger } from "../../stores/appLogger";
import { terminalsStore } from "../../stores/terminals";
import { isPerfDebug, setPerfDebug } from "../../utils/perfDebug";

const ROWS = 24;
const COLS = 40;
const FIRST_HISTORY = 1000;
/** Rows whose text a test sets; every other row is a numbered filler line. */
const lines = new Map<number, string>();
// Every column holds a glyph, so a repainted row costs COLS fillText calls. Padded to
// COLS code points (one cell each), not UTF-16 units.
const textAt = (abs: number) => {
	const text = lines.get(abs) ?? `${abs}:`;
	return text.padEnd(COLS + text.length - [...text].length, String.fromCharCode(65 + (abs % 26)));
};

// Owned grid wire protocol (live full frame at the tail, styled history range), not an external fixture.
function liveFrame(history: number) {
	const buffer = new ArrayBuffer(26 + ROWS * (4 + COLS * 11));
	const view = new DataView(buffer);
	view.setUint16(0, ROWS, true);
	view.setUint8(6, 1);
	view.setUint32(7, 0, true);
	view.setUint32(11, history, true);
	view.setUint16(18, ROWS, true);
	view.setUint16(20, COLS, true);
	let at = 26;
	for (let i = 0; i < ROWS; i++) {
		view.setUint16(at, i, true);
		view.setUint16(at + 2, COLS, true);
		at += 4;
		for (const char of textAt(history + i)) {
			view.setUint32(at, char.codePointAt(0) ?? 32, true);
			at += 11;
		}
	}
	return buffer;
}

function styledRange(start: number, count: number, history: number) {
	const rows = Array.from({ length: count }, (_, i) => start + i).filter((abs) => abs < history + ROWS);
	const buffer = new ArrayBuffer(12 + rows.length * (6 + COLS * 11));
	const view = new DataView(buffer);
	view.setUint32(0, start, true);
	view.setUint32(4, history, true);
	view.setUint16(8, COLS, true);
	view.setUint16(10, rows.length, true);
	let at = 12;
	for (const abs of rows) {
		view.setUint32(at, abs, true);
		view.setUint16(at + 4, COLS, true);
		at += 6;
		for (const char of textAt(abs)) {
			view.setUint32(at, char.codePointAt(0) ?? 32, true);
			at += 11;
		}
	}
	return buffer;
}

function context(canvas: HTMLCanvasElement) {
	const glyphs: string[] = [];
	const state = {
		canvas,
		measureText: () => ({ width: 8, fontBoundingBoxAscent: 10, fontBoundingBoxDescent: 3 }),
		fillText: (text: string) => {
			glyphs.push(text);
		},
	};
	return {
		glyphs,
		ctx: new Proxy(state, {
			get: (target, key) => Reflect.get(target, key) ?? (() => {}),
		}) as unknown as CanvasRenderingContext2D,
	};
}

let contexts: Map<HTMLCanvasElement, ReturnType<typeof context>>;
let history = FIRST_HISTORY;
/** Styled-row reads the "backend" has not answered yet; answered with its state at answer time. */
let pending: Array<{ start: number; count: number; resolve: (value: ArrayBuffer) => void }>;
let wasPerfDebug = false;

beforeEach(() => {
	contexts = new Map();
	lines.clear();
	pending = [];
	history = FIRST_HISTORY;
	sink.current = null;
	wasPerfDebug = isPerfDebug();
	setPerfDebug(false);
	vi.spyOn(appLogger, "debug").mockImplementation(() => {});
	vi.spyOn(appLogger, "info").mockImplementation(() => {});
	invoke.mockReset().mockImplementation((cmd: string, args: { start: number; count: number }) => {
		if (cmd !== "terminal_styled_rows") return Promise.resolve(null);
		return new Promise<ArrayBuffer>((resolve) => pending.push({ ...args, resolve }));
	});
	Object.defineProperty(document, "fonts", {
		configurable: true,
		value: { load: async () => [], ready: Promise.resolve() },
	});
	vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
		width: 326,
		height: 24 * 16,
		top: 0,
		left: 0,
		right: 326,
		bottom: 24 * 16,
		x: 0,
		y: 0,
		toJSON: () => ({}),
	});
	vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(function (this: HTMLCanvasElement) {
		let output = contexts.get(this);
		if (!output) {
			output = context(this);
			contexts.set(this, output);
		}
		return output.ctx;
	});
	vi.stubGlobal(
		"ResizeObserver",
		class {
			observe() {}
			disconnect() {}
		},
	);
	vi.stubGlobal("IntersectionObserver", VisibleIntersectionObserver);
});

afterEach(async () => {
	// Settle reads still in flight so no promise outlives the test.
	answerPending();
	await Promise.resolve();
	setPerfDebug(wasPerfDebug);
	vi.useRealTimers();
	vi.restoreAllMocks();
	vi.unstubAllGlobals();
});

function answerPending() {
	for (const read of pending.splice(0)) read.resolve(styledRange(read.start, read.count, history));
}

// Catches: each output line that scrolls into history releases the lookback chunk holding it,
// the next paint fetches the same 64 rows again (one `terminal_styled_rows` per frame), and
// every landing forces a clear-and-repaint of the whole grid — so typing stutters while an
// agent streams output, because all that painting shares the main thread with the echo.
it("output streaming at the tail repaints the new rows, not the whole grid, and fetches a chunk once per answer", async () => {
	const terminalId = terminalsStore.add({
		name: "streaming repaint",
		sessionId: "streaming-repaint",
		fontSize: 14,
		cwd: "/workspace",
		awaitingInput: null,
	});
	const view = render(() => <CanvasTerminal sessionId="streaming-repaint" terminalId={terminalId} />);
	try {
		await waitFor(() => expect(sink.current).not.toBeNull());
		vi.useFakeTimers();
		sink.current?.(liveFrame(history));
		await vi.advanceTimersByTimeAsync(32);
		answerPending();
		await vi.advanceTimersByTimeAsync(32);
		const canvas = view.container.querySelector('canvas[tabindex="0"]') as HTMLCanvasElement;
		const base = contexts.get(canvas);
		if (!base) throw new Error("base canvas context missing");
		// The initial paint happened: the whole viewport is on screen.
		expect(base.glyphs.length).toBeGreaterThan(0);

		const FRAMES = 24;
		// The backend answers a styled-rows read after a few frames, as a real IPC round trip
		// behind the VT lock does while output streams.
		const ANSWER_EVERY = 3;
		base.glyphs.length = 0;
		invoke.mockClear();
		for (let frame = 1; frame <= FRAMES; frame++) {
			history += 1;
			sink.current?.(liveFrame(history));
			await vi.advanceTimersByTimeAsync(16);
			if (frame % ANSWER_EVERY === 0) {
				answerPending();
				await vi.advanceTimersByTimeAsync(16);
			}
		}

		// Independent oracle: one line of output exposes one new row of COLS glyphs. A forced
		// whole-grid repaint costs ROWS * COLS. Allow twice the new-row cost per frame.
		expect(base.glyphs.length).toBeLessThanOrEqual(FRAMES * 2 * COLS);
		// The committed rows all live in one chunk; it may be asked for again after each
		// answer, never once per frame while a read of it is still in flight.
		const bottomChunk = Math.floor(FIRST_HISTORY / ROW_CACHE_CHUNK);
		const reads = invoke.mock.calls.filter(
			([cmd, args]) => cmd === "terminal_styled_rows" && args.start === bottomChunk * ROW_CACHE_CHUNK,
		).length;
		expect(reads).toBeLessThanOrEqual(FRAMES / ANSWER_EVERY + 1);
	} finally {
		view.unmount();
		terminalsStore.remove(terminalId);
	}
});

// Catches: a landed lookback chunk that changes which visible rows hold markers no longer
// repaints them once it stops forcing a whole-grid repaint. A fence opened above the
// viewport makes the `💬` below it literal text, so its glyph must appear once the rows
// above are known — and only the rows whose projection changed are repainted.
it("a landed lookback chunk repaints the visible rows whose markers it changes", async () => {
	lines.set(FIRST_HISTORY - 10, "```");
	lines.set(FIRST_HISTORY, "⏺ 💬 answer");
	const terminalId = terminalsStore.add({
		name: "lookback marker",
		sessionId: "lookback-marker",
		fontSize: 14,
		cwd: "/workspace",
		awaitingInput: null,
	});
	const view = render(() => <CanvasTerminal sessionId="lookback-marker" terminalId={terminalId} />);
	try {
		await waitFor(() => expect(sink.current).not.toBeNull());
		vi.useFakeTimers();
		sink.current?.(liveFrame(history));
		await vi.advanceTimersByTimeAsync(32);
		const canvas = view.container.querySelector('canvas[tabindex="0"]') as HTMLCanvasElement;
		const base = contexts.get(canvas);
		if (!base) throw new Error("base canvas context missing");
		// Precondition: with the rows above unknown, the row is an answer and its marker is omitted.
		expect(base.glyphs.includes("w")).toBe(true);
		expect(base.glyphs.some((glyph) => glyph.includes("💬"))).toBe(false);
		base.glyphs.length = 0;
		answerPending();
		await vi.advanceTimersByTimeAsync(32);
		expect(base.glyphs.some((glyph) => glyph.includes("💬"))).toBe(true);
		// One row changed its projection; a whole-grid repaint is ROWS * COLS glyphs.
		expect(base.glyphs.length).toBeLessThanOrEqual(2 * COLS);
	} finally {
		view.unmount();
		terminalsStore.remove(terminalId);
	}
});
