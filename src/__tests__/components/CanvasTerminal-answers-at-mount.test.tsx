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

// Catches: the Answers-only view is on at mount, the first refresh finds no frame yet, and
// nothing retries it, so the normal view shows although the toggle is on.
it("opens the Answers-only view when the toggle was already on before the first frame", async () => {
	const terminalId = terminalsStore.add({
		name: "answers at mount",
		sessionId: "answers-at-mount",
		fontSize: 14,
		cwd: "/workspace",
		awaitingInput: null,
	});
	terminalsStore.update(terminalId, { answersOnly: true });
	const view = render(() => <CanvasTerminal sessionId="answers-at-mount" terminalId={terminalId} />);
	try {
		await waitFor(() => expect(sink.current).not.toBeNull());
		vi.useFakeTimers();
		sink.current?.(liveFrame(history));
		// Paint, the 400 ms refresh timer, and the styled-rows answers in between.
		for (let i = 0; i < 40; i++) {
			await vi.advanceTimersByTimeAsync(32);
			answerPending();
		}
		await vi.advanceTimersByTimeAsync(32);
		expect(view.container.querySelector("[data-answers-only]")).not.toBeNull();
	} finally {
		view.unmount();
	}
});
